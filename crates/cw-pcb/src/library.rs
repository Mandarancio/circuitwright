//! KiCad's footprint libraries, where they are installed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::board::Footprint;

/// The folders with `.pretty` libraries: what the environment says, as for
/// KiCad itself, then the usual places.
fn folders() -> Vec<PathBuf> {
    let set = ["KICAD10_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR"];
    let usual = [
        "/usr/share/kicad/footprints",
        "/usr/local/share/kicad/footprints",
        "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints",
        "C:\\Program Files\\KiCad\\10.0\\share\\kicad\\footprints",
    ];
    let set = set.iter().filter_map(std::env::var_os).map(PathBuf::from);
    set.chain(usual.iter().map(PathBuf::from)).filter(|folder| folder.is_dir()).collect()
}

/// The footprint `id`, `Package_DIP:DIP-8_W7.62mm`, at the origin and with
/// its pads on no net; or why there is none.
pub fn footprint(id: &str) -> Result<Footprint, String> {
    static KNOWN: Mutex<Option<HashMap<String, Footprint>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_default();
    if let Some(footprint) = known.get(id) {
        return Ok(footprint.clone());
    }
    let plain = |name: &str| !name.is_empty() && !name.contains(['/', '\\']) && name != "..";
    let Some((library, name)) = id.split_once(':').filter(|(a, b)| plain(a) && plain(b)) else {
        return Err(format!("`{id}` is not a footprint of the form `library:name`"));
    };
    let folders = folders();
    if folders.is_empty() {
        return Err("KiCad's footprint libraries are not installed".into());
    }
    let file = format!("{library}.pretty/{name}.kicad_mod");
    let text = folders
        .iter()
        .find_map(|folder| std::fs::read_to_string(folder.join(&file)).ok())
        .ok_or_else(|| format!("there is no footprint `{id}`"))?;
    let footprint = crate::load::footprint(&text)
        .ok_or_else(|| format!("the footprint `{id}` cannot be read"))?;
    known.insert(id.to_string(), footprint.clone());
    Ok(footprint)
}

/// Whether KiCad's footprints are there at all.
pub fn installed() -> bool {
    !folders().is_empty()
}

#[cfg(test)]
mod tests {
    use crate::Layer;

    #[test]
    fn a_footprint_file_gives_its_copper() {
        let text = r#"(footprint "X" (layer "F.Cu")
            (pad "1" thru_hole rect (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask"))
            (pad "2" smd roundrect (at 2 1 90) (size 1 0.5) (layers "F.Cu" "F.Mask"))
            (pad "" smd rect (at 2 1) (size 1 0.5) (layers "F.Paste"))
            (model "${KICAD10_3DMODEL_DIR}/X.step" (offset (xyz 1 2 3)) (rotate (xyz 0 0 90)))
            (model "hidden.step" (hide yes)))"#;
        let footprint = crate::load::footprint(text).unwrap();
        let [model] = footprint.models.as_slice() else { panic!("{:?}", footprint.models) };
        assert_eq!(model.path, "${KICAD10_3DMODEL_DIR}/X.step");
        assert_eq!((model.offset, model.scale), ([1.0, 2.0, 3.0], [1.0; 3]));
        assert_eq!(model.rotate, [0.0, 0.0, 90.0]);
        let pads = footprint.pads;
        assert_eq!(pads.len(), 2, "paste is no copper");
        assert_eq!(pads[0].layers, [Layer::Fcu, Layer::Bcu]);
        assert!(!pads[0].smd && pads[1].smd);
        assert_eq!((pads[1].at, pads[1].rotation), ([2.0, 1.0], 90.0));
    }

    #[test]
    fn a_name_cannot_lead_out_of_the_libraries() {
        assert!(super::footprint("../../etc:passwd").is_err());
        assert!(super::footprint("R_0402").is_err());
    }
}

//! KiCad's footprint libraries, where they are installed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::board::Pad;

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

/// The pads of the footprint `id`, `Package_DIP:DIP-8_W7.62mm`, around its
/// origin and on no net; or why there are none.
pub fn pads(id: &str) -> Result<Vec<Pad>, String> {
    static KNOWN: Mutex<Option<HashMap<String, Vec<Pad>>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_default();
    if let Some(pads) = known.get(id) {
        return Ok(pads.clone());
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
    let pads = crate::load::footprint_pads(&text)
        .ok_or_else(|| format!("the footprint `{id}` cannot be read"))?;
    known.insert(id.to_string(), pads.clone());
    Ok(pads)
}

#[cfg(test)]
mod tests {
    use crate::Layer;

    #[test]
    fn a_footprint_file_gives_its_copper() {
        let text = r#"(footprint "X" (layer "F.Cu")
            (pad "1" thru_hole rect (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask"))
            (pad "2" smd roundrect (at 2 1 90) (size 1 0.5) (layers "F.Cu" "F.Mask"))
            (pad "" smd rect (at 2 1) (size 1 0.5) (layers "F.Paste")))"#;
        let pads = crate::load::footprint_pads(text).unwrap();
        assert_eq!(pads.len(), 2, "paste is no copper");
        assert_eq!(pads[0].layers, [Layer::Fcu, Layer::Bcu]);
        assert!(!pads[0].smd && pads[1].smd);
        assert_eq!((pads[1].at, pads[1].rotation), ([2.0, 1.0], 90.0));
    }

    #[test]
    fn a_name_cannot_lead_out_of_the_libraries() {
        assert!(super::pads("../../etc:passwd").is_err());
        assert!(super::pads("R_0402").is_err());
    }
}

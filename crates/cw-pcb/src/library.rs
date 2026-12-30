//! The footprints of the libraries on this computer: see
//! [`cw_kicad::installed`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use cw_kicad::installed;

use crate::board::Footprint;
use crate::stand_in::StandIn;

type Known = HashMap<String, (Footprint, Option<StandIn>)>;

/// The footprint `id`, `Package_DIP:DIP-8_W7.62mm`, at the origin and with
/// its pads on no net; or why there is none. Where its 3D model is not there
/// it has that of another: see [`stand_in`].
pub fn footprint(id: &str) -> Result<Footprint, String> {
    known(id).map(|known| known.0)
}

/// Whose 3D model the footprint `id` has, when that is not its own.
pub fn stand_in(id: &str) -> Option<StandIn> {
    known(id).ok()?.1
}

fn known(id: &str) -> Result<(Footprint, Option<StandIn>), String> {
    static KNOWN: Mutex<(u64, Option<Known>)> = Mutex::new((0, None));
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = installed::generation();
    if known.0 != now {
        *known = (now, None);
    }
    let known = known.1.get_or_insert_default();
    if let Some(found) = known.get(id) {
        return Ok(found.clone());
    }
    let mut footprint = read(id)?;
    let borrowed = crate::stand_in::find(id, &footprint, |id| read(id).ok());
    let stand_in = borrowed.map(|(models, stand_in)| {
        footprint.models = models;
        stand_in
    });
    known.insert(id.to_string(), (footprint.clone(), stand_in.clone()));
    Ok((footprint, stand_in))
}

/// The text of a footprint's file, and whose library it is from.
pub fn text(id: &str) -> Result<(installed::Origin, String), String> {
    file(id).map(|(origin, _, text)| (origin, text))
}

fn file(id: &str) -> Result<(installed::Origin, PathBuf, String), String> {
    let plain = |name: &&str| !name.contains(['/', '\\']);
    let Some((library, name)) = installed::split_id(id).filter(|(_, name)| plain(name)) else {
        return Err(format!("`{id}` is not a footprint of the form `library:name`"));
    };
    let folders = installed::footprint_folders();
    if folders.is_empty() {
        return Err("KiCad's footprint libraries are not installed".into());
    }
    let read = |library: &str| {
        let file = format!("{library}.pretty/{name}.kicad_mod");
        let mut folders = folders.iter();
        folders.find_map(|(origin, folder)| {
            Some((*origin, folder.clone(), std::fs::read_to_string(folder.join(&file)).ok()?))
        })
    };
    read(library)
        .or_else(|| read(installed::plain_library(library)))
        .ok_or_else(|| format!("there is no footprint `{id}`"))
}

/// Reads a footprint as its file has it.
fn read(id: &str) -> Result<Footprint, String> {
    let (_, folder, text) = file(id)?;
    let mut footprint = crate::load::footprint(&text)
        .ok_or_else(|| format!("the footprint `{id}` cannot be read"))?;
    // The models that were imported are beside the footprints, wherever
    // their maker had them.
    let models = folder.with_file_name("models");
    for model in &mut footprint.models {
        let name = model.path.rsplit(['/', '\\']).next().unwrap_or_default();
        let ours = models.join(name);
        if !name.is_empty() && ours.is_file() {
            model.path = std::path::absolute(&ours).unwrap_or(ours).to_string_lossy().into_owned();
        }
    }
    Ok(footprint)
}

/// Whether KiCad's footprints are there at all.
pub fn installed() -> bool {
    !installed::footprint_folders().is_empty()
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
        assert_eq!(footprint.windows.len(), 1, "it is a window for paste");
        let sides = |pad: &crate::Pad| pad.finish.clone().map(|f| (f.mask, f.paste)).unwrap();
        assert_eq!(sides(&pads[0]), (vec![Layer::Fcu, Layer::Bcu], vec![]));
        assert_eq!(sides(&pads[1]), (vec![Layer::Fcu], vec![]));
        assert_eq!(sides(&footprint.windows[0]), (vec![], vec![Layer::Fcu]));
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

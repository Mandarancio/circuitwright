//! The footprints of the libraries on this computer: see
//! [`cw_kicad::installed`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use cw_kicad::installed;
use cw_kicad::sexpr::{self, Sexp};

use crate::board::Footprint;
use crate::stand_in::StandIn;

/// The usual footprints of the language's own kinds of part, for a computer
/// without KiCad. They are KiCad's own, taken from its libraries by
/// `examples/seed_footprints.rs`; do not edit the file by hand. Those
/// libraries are by the KiCad library team, under CC-BY-SA 4.0 with an
/// exception for the designs that use them
/// (<https://www.kicad.org/libraries/license/>).
const SEEDS: &str = include_str!("seed_footprints.kicad_mod");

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

fn file(id: &str) -> Result<(installed::Origin, Option<PathBuf>, String), String> {
    let plain = |name: &&str| !name.contains(['/', '\\']);
    let Some((library, name)) = installed::split_id(id).filter(|(_, name)| plain(name)) else {
        return Err(format!("`{id}` is not a footprint of the form `library:name`"));
    };
    let folders = installed::footprint_folders();
    let read = |library: &str| {
        let file = format!("{library}.pretty/{name}.kicad_mod");
        let mut folders = folders.iter();
        folders.find_map(|(origin, folder)| {
            Some((*origin, Some(folder.clone()), std::fs::read_to_string(folder.join(&file)).ok()?))
        })
    };
    read(library)
        .or_else(|| read(installed::plain_library(library)))
        .or_else(|| Some((installed::Origin::KiCad, None, seed(id)?)))
        .ok_or_else(|| match installed() {
            true => format!("there is no footprint `{id}`"),
            false => format!("there is no footprint `{id}`: KiCad's libraries are not installed"),
        })
}

/// The text of a footprint that this program brings along.
fn seed(id: &str) -> Option<String> {
    static KNOWN: OnceLock<HashMap<String, String>> = OnceLock::new();
    let known = KNOWN.get_or_init(|| {
        let all = sexpr::parse(SEEDS).unwrap_or_default().into_iter().filter_map(|mut footprint| {
            let Sexp::List(items) = &mut footprint else { return None };
            let Some(Sexp::String(id)) = items.get(1).cloned() else { return None };
            // In a file of its own it has no library.
            items[1] = Sexp::String(id.split_once(':')?.1.to_string());
            Some((id, sexpr::write(&[footprint])))
        });
        all.collect()
    });
    known.get(id).cloned()
}

/// Reads a footprint as its file has it.
fn read(id: &str) -> Result<Footprint, String> {
    let (_, folder, text) = file(id)?;
    let mut footprint = crate::load::footprint(&text)
        .ok_or_else(|| format!("the footprint `{id}` cannot be read"))?;
    // The models that were imported are beside the footprints, wherever
    // their maker had them.
    let models = folder.map(|folder| folder.with_file_name("models"));
    for model in &mut footprint.models {
        let Some(models) = &models else { break };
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
    installed::footprint_folders().iter().any(|(origin, _)| *origin == installed::Origin::KiCad)
}

#[cfg(test)]
mod tests {
    use crate::Layer;

    /// Those that come along are KiCad's, whole.
    #[test]
    fn the_usual_footprints_come_along() {
        for id in ["Resistor_SMD:R_0805_2012Metric", "Package_DIP:DIP-8_W7.62mm", "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical"] {
            let text = super::seed(id).unwrap();
            let ours = crate::load::footprint(&text).unwrap();
            assert!(ours.pads.len() >= 2 && ours.models.len() == 1, "{id}");
            if let Some(theirs) = super::file(id).ok().filter(|file| file.1.is_some()) {
                assert_eq!(ours.pads, crate::load::footprint(&theirs.2).unwrap().pads, "{id}");
            }
        }
        assert!(super::seed("Resistor_SMD:R_9999").is_none());
    }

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

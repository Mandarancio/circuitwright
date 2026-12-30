//! 3D models for footprints whose own is not there.
//!
//! KiCad's footprints name a model each, but half of those files do not
//! exist: most are of packages that differ from another only in what is not
//! seen, as the pad below. A footprint from elsewhere may name none. Such a
//! footprint borrows the model of one of KiCad's that has its pads in the
//! same places, turned to fit. Its name only says where to look.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cw_kicad::installed;

use crate::board::{Footprint, Model, rotated};

/// Whose model a footprint has borrowed.
#[derive(Debug, Clone, PartialEq)]
pub struct StandIn {
    /// The footprint the model is of.
    pub of: String,
    /// Whether that is only alike: of the same size, with another number of
    /// pins.
    pub alike: bool,
}

/// The libraries whose models are of standard packages.
const LIBRARIES: [&str; 7] =
    ["Package_", "Diode_SMD", "Resistor_SMD", "Capacitor_SMD", "Inductor_SMD", "LED_SMD", "Fuse"];

/// How far the middle of a pad may be from that of the other: makers draw
/// pads longer or shorter, the more so for soldering by hand.
const APART: f64 = 0.6;

/// The folders of KiCad's 3D models.
fn folders() -> Vec<PathBuf> {
    let set = ["KICAD10_3DMODEL_DIR", "KICAD_3DMODEL_DIR"].into_iter().filter_map(std::env::var_os);
    let beside = installed::footprint_folders().into_iter().map(|(_, folder)| folder.with_file_name("3dmodels"));
    set.map(PathBuf::from).chain(beside).filter(|folder| folder.is_dir()).collect()
}

/// Whether the file a model names is there. One that is found by a variable
/// of the user's is taken to be.
pub fn there(model: &Model) -> bool {
    let path = model.path.replace('\\', "/");
    let Some((variable, rest)) = path.strip_prefix("${").and_then(|path| path.split_once('}')) else {
        return file(Path::new(&path));
    };
    let rest = rest.trim_start_matches('/');
    if let Some(folder) = std::env::var_os(variable) {
        return file(&Path::new(&folder).join(rest));
    }
    if variable.ends_with("3DMODEL_DIR") || variable == "KISYS3DMOD" {
        return folders().iter().any(|folder| file(&folder.join(rest)));
    }
    if variable.ends_with("3RD_PARTY") {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let versions = ["10.0", "9.0", "8.0"];
        return versions.iter().any(|v| file(&home.join(format!(".local/share/kicad/{v}/3rdparty")).join(rest)));
    }
    variable != "KIPRJMOD"
}

/// Whether there is a file, or the same model in the other form: KiCad takes
/// that in its place.
fn file(path: &Path) -> bool {
    path.is_file() || ["step", "STEP", "stp", "wrl"].iter().any(|ending| path.with_extension(ending).is_file())
}

// -------------------------------------------------------------- the names

/// What kind of package a footprint's name tells of: `QFN` for all without
/// leads, `SOT-23`, `R 0603`. And its number of pins, if it says that.
fn package(name: &str) -> Option<(String, Option<usize>)> {
    let upper = name.to_uppercase();
    let words: Vec<&str> = upper.split(['_', '-', ' ', '(', ')', ',']).filter(|word| !word.is_empty()).collect();
    let leading = |word: &str| -> Option<usize> {
        let digits: String = word.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let after = |at: usize| words.get(at + 1).and_then(|word| leading(word));
    let kinds: [(&str, &[&str]); 7] = [
        ("QFN", &["QFN", "DFN", "QFPN", "SON", "LFCSP", "MLF"]),
        ("QFP", &["QFP"]),
        ("SO", &["SOIC", "SOP"]),
        ("DIP", &["DIP"]),
        ("BGA", &["BGA", "CSP"]),
        ("LGA", &["LGA"]),
        ("LCC", &["PLCC"]),
    ];
    for (at, word) in words.iter().enumerate() {
        // `SOT-23-5`, `TO-252-2`: the first number is of the name.
        if ["SOT", "SOD", "TO", "DO", "SC"].contains(word)
            && let Some(next) = words.get(at + 1).filter(|next| next.starts_with(|c: char| c.is_ascii_digit()))
        {
            return Some((format!("{word}-{next}"), None));
        }
        if ["SMA", "SMB", "SMC", "SMAF", "SMBF"].contains(word) {
            return Some((word.to_string(), None));
        }
        if *word == "SO" {
            return Some(("SO".into(), after(at)));
        }
        // `QFN56` as well.
        let letters = word.trim_end_matches(|c: char| c.is_ascii_digit());
        if let Some(kind) = kinds.iter().find(|kind| kind.1.iter().any(|end| letters.ends_with(end))) {
            return Some((kind.0.into(), leading(&word[letters.len()..]).or_else(|| after(at))));
        }
    }
    // `R_0603_1608Metric`, and `R0603` as EasyEDA has it.
    let size = |text: &str| text.len() == 4 && text.bytes().all(|c| c.is_ascii_digit());
    let first = words.first()?;
    let letters = first.trim_end_matches(|c: char| c.is_ascii_digit());
    let size = match first.len() - letters.len() {
        0 if words.get(2).is_some_and(|word| word.ends_with("METRIC")) => words.get(1).filter(|word| size(word)).copied(),
        4 => Some(&first[letters.len()..]),
        _ => None,
    };
    let known = ["R", "C", "L", "D", "LED", "F", "FUSE"].contains(&letters);
    size.filter(|_| known).map(|size| (format!("{} {size}", letters.trim_end_matches("USE")), None))
}

/// The sides of the body, the shorter first, from `9x9mm` in a footprint's
/// name, or `L9.0-W9.0` as EasyEDA has it.
fn body(name: &str) -> Option<[f64; 2]> {
    let sorted = |a: f64, b: f64| [a.min(b), a.max(b)];
    let (mut long, mut wide) = (None, None);
    for word in name.split(['_', '-']) {
        if let Some((a, b)) = word.strip_suffix("mm").and_then(|word| word.split_once('x'))
            && let (Ok(a), Ok(b)) = (a.parse(), b.parse())
        {
            return Some(sorted(a, b));
        }
        let after = |letter: char| word.strip_prefix(letter).and_then(|rest| rest.parse::<f64>().ok());
        long = long.or(after('L'));
        wide = wide.or(after('W'));
    }
    Some(sorted(long?, wide?))
}

/// How the part is mounted, as far as the name tells: one that lies has not
/// the body of one that stands.
fn mounted(name: &str) -> Vec<&'static str> {
    ["Horizontal", "Vertical", "TabUp", "TabDown"].into_iter().filter(|word| name.contains(word)).collect()
}

// --------------------------------------------------------------- the pads

/// The outer pads of a footprint: the middle of each, by its number.
struct Pads {
    at: BTreeMap<String, [f64; 2]>,
    /// Those much larger than the others: tabs.
    tabs: Vec<String>,
    /// The least from one to another.
    pitch: f64,
    /// From the first row to the last, across and down.
    span: [f64; 2],
}

impl Pads {
    fn of(footprint: &Footprint) -> Option<Self> {
        let area = |pad: &crate::Pad| pad.size[0] * pad.size[1];
        let mut pads: BTreeMap<String, &crate::Pad> = BTreeMap::new();
        for pad in footprint.pads.iter().filter(|pad| !pad.number.is_empty()) {
            // Of several with a number, vias in a pad, the largest.
            let known = pads.entry(pad.number.clone()).or_insert(pad);
            if area(pad) > area(known) {
                *known = pad;
            }
        }
        if pads.len() >= 5 {
            // Without the one below the chip, which is of any size.
            let mut areas: Vec<f64> = pads.values().map(|pad| area(pad)).collect();
            areas.sort_by(f64::total_cmp);
            let usual = areas[areas.len() / 2];
            pads.retain(|_, pad| area(pad) <= 4.0 * usual);
        }
        let mut areas: Vec<f64> = pads.values().map(|pad| area(pad)).collect();
        areas.sort_by(f64::total_cmp);
        let usual = *areas.get(areas.len() / 2)?;
        let tabs = pads.iter().filter(|(_, pad)| area(pad) > 1.8 * usual).map(|(number, _)| number.clone()).collect();
        let at: BTreeMap<String, [f64; 2]> = pads.into_iter().map(|(number, pad)| (number, pad.at)).collect();
        let points: Vec<[f64; 2]> = at.values().copied().collect();
        if points.len() < 2 {
            return None;
        }
        let mut pitch = f64::MAX;
        for (index, a) in points.iter().enumerate() {
            for b in &points[index + 1..] {
                pitch = pitch.min((a[0] - b[0]).hypot(a[1] - b[1]));
            }
        }
        let span = [0, 1].map(|axis| {
            let least = points.iter().map(|point| point[axis]).fold(f64::MAX, f64::min);
            let most = points.iter().map(|point| point[axis]).fold(f64::MIN, f64::max);
            most - least
        });
        Some(Self { at, tabs, pitch, span })
    }

    fn middle(&self) -> [f64; 2] {
        [0, 1].map(|axis| {
            let least = self.at.values().map(|point| point[axis]).fold(f64::MAX, f64::min);
            least + self.span[axis] / 2.0
        })
    }

    /// How `other` fits when it is turned by `angle` and moved: how far its
    /// pads are off at the most, and the move.
    fn fit(&self, other: &Self, angle: f64) -> Option<(f64, [f64; 2])> {
        let pairs: Vec<([f64; 2], [f64; 2])> = self
            .at
            .iter()
            .filter_map(|(number, at)| Some((*at, rotated(*other.at.get(number)?, angle))))
            .collect();
        // Only a tab may have a number that the other does not know.
        let known = |ours: &Self, theirs: &Self| {
            ours.at.keys().all(|number| theirs.at.contains_key(number) || ours.tabs.contains(number))
        };
        let same = known(self, other) && known(other, self);
        if pairs.len() < 2 || !same || (self.pitch - other.pitch).abs() > 0.2 {
            return None;
        }
        let count = pairs.len() as f64;
        let by = [0, 1].map(|axis| pairs.iter().map(|(a, b)| a[axis] - b[axis]).sum::<f64>() / count);
        let off = |(a, b): &([f64; 2], [f64; 2])| (a[0] - b[0] - by[0]).hypot(a[1] - b[1] - by[1]);
        Some((pairs.iter().map(off).fold(0.0, f64::max), by))
    }

    /// How `other`, with another number of pins, lies the same way: by the
    /// size and the corner the first pin is in.
    fn alike(&self, other: &Self, angle: f64) -> Option<(f64, [f64; 2])> {
        let turned = if angle % 180.0 == 0.0 { other.span } else { [other.span[1], other.span[0]] };
        let off = (self.span[0] - turned[0]).abs().max((self.span[1] - turned[1]).abs());
        let (ours, theirs) = (self.middle(), rotated(other.middle(), angle));
        let by = [ours[0] - theirs[0], ours[1] - theirs[1]];
        let first = self.at.get("1")?;
        let other = rotated(*other.at.get("1")?, angle);
        let corner = (first[0] - other[0] - by[0]).hypot(first[1] - other[1] - by[1]);
        // Within a quarter of the side, or it is another corner.
        (corner < self.span[0].max(self.span[1]) / 4.0).then_some((off, by))
    }
}

// ----------------------------------------------------------- the borrowing

/// A footprint of KiCad's whose model is there.
struct Candidate {
    id: String,
    kind: String,
    pins: Option<usize>,
}

/// All of those, by a look at the names of the files.
fn candidates() -> Arc<Vec<Candidate>> {
    static KNOWN: Mutex<Option<(u64, Arc<Vec<Candidate>>)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = installed::generation();
    if let Some((_, found)) = known.as_ref().filter(|known| known.0 == now) {
        return found.clone();
    }
    let mut found: HashMap<String, Candidate> = HashMap::new();
    for library in folders().iter().filter_map(|folder| std::fs::read_dir(folder).ok()).flatten().flatten() {
        let name = library.file_name().to_string_lossy().into_owned();
        let Some(name) = name.strip_suffix(".3dshapes") else { continue };
        if !LIBRARIES.iter().any(|start| name.starts_with(start)) {
            continue;
        }
        for file in std::fs::read_dir(library.path()).into_iter().flatten().flatten() {
            let file = file.path();
            let Some(stem) = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()) else { continue };
            if let Some((kind, pins)) = package(&stem) {
                let id = format!("{name}:{stem}");
                found.insert(id.clone(), Candidate { id, kind, pins });
            }
        }
    }
    let mut found: Vec<Candidate> = found.into_values().collect();
    found.sort_by(|a, b| (a.id.len(), &a.id).cmp(&(b.id.len(), &b.id)));
    let found = Arc::new(found);
    *known = Some((now, found.clone()));
    found
}

/// The word a name begins with, `VQFN` or `SOIC`: what is thin and what is
/// thick differs by it.
fn word(id: &str) -> &str {
    let name = id.split_once(':').map_or(id, |id| id.1);
    name.split(['-', '_']).next().unwrap_or(name)
}

/// The models for `footprint`, which is called `id`, when its own are not
/// there; `read` reads one of KiCad's.
pub(crate) fn find(
    id: &str,
    footprint: &Footprint,
    read: impl Fn(&str) -> Option<Footprint>,
) -> Option<(Vec<Model>, StandIn)> {
    if footprint.models.iter().any(there) {
        return None;
    }
    let (kind, _) = package(id.split_once(':').map_or(id, |id| id.1))?;
    let pads = Pads::of(footprint)?;
    let count = pads.at.len();
    let candidates = candidates();
    let of_kind = || candidates.iter().filter(|other| other.kind == kind && other.id != id && mounted(&other.id) == mounted(id));

    // How much larger or smaller the body of another is, if both tell.
    let size = body(id);
    let larger = |other: &str| {
        let (ours, theirs) = (size?, body(other)?);
        Some((ours[0] - theirs[0]).abs().max((ours[1] - theirs[1]).abs()))
    };
    // How far off it is, the turn, the move and the footprint of the best.
    let mut best: Option<(f64, f64, [f64; 2], String, Footprint)> = None;
    let mut look = |other: &Candidate, alike: bool, worse: f64| {
        let Some(theirs) = read(&other.id).filter(|theirs| theirs.models.iter().any(there)) else { return false };
        let Some(places) = Pads::of(&theirs) else { return false };
        let mut fits: Option<(f64, f64, [f64; 2])> = None;
        for angle in [0.0, 90.0, 180.0, 270.0] {
            let fit = if alike { pads.alike(&places, angle) } else { pads.fit(&places, angle) };
            let Some((off, by)) = fit.filter(|fit| fit.0 <= APART.min(pads.pitch)) else { continue };
            let off = off + worse;
            if fits.is_none_or(|(least, ..)| off < least - 1e-9) {
                fits = Some((off, angle, by));
            }
        }
        let Some((off, angle, by)) = fits else { return false };
        if best.as_ref().is_none_or(|best| off < best.0 - 1e-9) {
            best = Some((off, angle, by, other.id.clone(), theirs));
        }
        true
    };
    let mut fits = false;
    for other in of_kind().filter(|other| other.pins.is_none_or(|pins| pins.abs_diff(count) <= 1)) {
        let larger = larger(&other.id).unwrap_or(0.0);
        if larger > size.map_or(f64::MAX, |size| size[1] / 4.0) {
            continue;
        }
        let word = if word(&other.id) == word(id) { 0.0 } else { 0.02 };
        fits |= look(other, false, word + larger / 10.0);
    }
    // No other has its pads: is there one of its size?
    let alike = !fits;
    if alike && kind == "QFN" && count >= 8 {
        // Nothing of the pins is seen from above: the body is what counts.
        for other in of_kind() {
            let Some(pins) = other.pins.filter(|pins| pins.abs_diff(count) * 2 <= count) else { continue };
            if larger(&other.id).is_some_and(|larger| larger > 0.15) {
                continue;
            }
            look(other, true, pins.abs_diff(count) as f64);
        }
    }
    let (_, angle, by, of, theirs) = best?;
    let models = theirs.models.into_iter().map(|model| turned(model, angle, by)).collect();
    Some((models, StandIn { of, alike }))
}

/// A model turned with its footprint, counter-clockwise as seen from above,
/// and then moved. Its own angles count the other way, and its y goes up.
fn turned(model: Model, angle: f64, by: [f64; 2]) -> Model {
    let [x, y] = rotated([model.offset[0], -model.offset[1]], angle);
    let tidy = |value: f64| (value * 1e4).round() / 1e4 + 0.0;
    Model {
        offset: [tidy(x + by[0]), tidy(-(y + by[1])), model.offset[2]],
        rotate: [model.rotate[0], model.rotate[1], (model.rotate[2] - angle).rem_euclid(360.0)],
        ..model
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library;

    #[test]
    fn a_name_tells_the_package() {
        let told = |name: &str| package(name).map(|(kind, pins)| format!("{kind} {}", pins.unwrap_or(0)));
        for (name, wanted) in [
            ("QFN-60", "QFN 60"),
            ("QFN60", "QFN 60"),
            ("Texas_RGC0064B_VQFN-64-1EP_9x9mm_P0.5mm_EP4.25x4.25mm", "QFN 64"),
            ("LFCSP-16-1EP_3x3mm_P0.5mm", "QFN 16"),
            ("LQFN-56_L7.0-W7.0-P0.4-EP", "QFN 56"),
            ("WSON-8-1EP_2x2mm", "QFN 8"),
            ("LQFP-64_L10.0-W10.0-P0.50-LS12.0-BL", "QFP 64"),
            ("TSSOP-16_4.4x5mm_P0.65mm", "SO 16"),
            ("SO-8_3.9x4.9mm_P1.27mm", "SO 8"),
            ("CERDIP-14_W7.62mm_SideBrazed", "DIP 14"),
            ("SOT-23-5_L3.0-W1.7", "SOT-23 0"),
            ("D_SMA", "SMA 0"),
            ("R_0603_1608Metric_Pad0.98x0.95mm_HandSolder", "R 0603 0"),
            ("C0402", "C 0402 0"),
            ("Fuse_1206_3216Metric", "F 1206 0"),
        ] {
            assert_eq!(told(name).as_deref(), Some(wanted), "{name}");
        }
        for name in ["USB-C_SMD-TYPE-C-31-M-12", "PinHeader_1x04_P2.54mm_Vertical", "ACME1_FP", "Crystal_3225", ""] {
            assert_eq!(told(name), None, "{name}");
        }
    }

    #[test]
    fn a_name_tells_the_size_and_how_it_is_mounted() {
        assert_eq!(body("Package_DFN_QFN:QFN-28-1EP_5x4mm_P0.5mm_EP2.6x3.6mm"), Some([4.0, 5.0]));
        assert_eq!(body("EasyEDA:LQFN-56_L7.0-W7.5-P0.4-EP"), Some([7.0, 7.5]));
        assert_eq!(body("Package_TO_SOT_SMD:SOT-23"), None);
        assert_eq!(mounted("TO-247-5_Horizontal_TabUp"), ["Horizontal", "TabUp"]);
    }

    #[test]
    fn a_body_of_another_size_or_that_stands_is_not_borrowed() {
        if !installed() {
            return;
        }
        let of = |id: &str| library::stand_in(id).map(|found| found.of);
        assert_eq!(of("Package_TO_SOT_THT:TO-247-5_Horizontal_TabUp"), None);
        let found = of("Package_TO_SOT_THT:TO-220F-4_Vertical");
        assert!(found.as_ref().is_none_or(|found| found.contains("TO-220F-4")), "{found:?}");
        // These have no other of their size but for one with more pins.
        let found = of("Package_DFN_QFN:QFN-32-1EP_7x7mm_P0.65mm_EP4.7x4.7mm_ThermalVias").unwrap();
        assert!(found.contains("7x7mm"), "{found}");
        let found = of("Package_DFN_QFN:IDT_QFN-12-1EP_2x2mm_P0.5mm_EP1.1x1.1mm");
        assert!(found.as_ref().is_none_or(|found| found.contains("2x2mm")), "{found:?}");
    }

    /// Four rows of `side` pads, counted from the upper left corner down and
    /// around, turned as a whole.
    fn quad(side: usize, pitch: f64, across: f64, angle: f64) -> Footprint {
        let mut footprint = Footprint::default();
        for index in 0..4 * side {
            let along = (index % side) as f64 * pitch - (side - 1) as f64 * pitch / 2.0;
            let at = rotated([-across / 2.0, along], (index / side) as f64 * 90.0 + angle);
            footprint.pads.push(crate::Pad {
                slot: None,
                round: None,
                own: Vec::new(),
                finish: None,
                number: (index + 1).to_string(),
                smd: true,
                shape: crate::PadShape::Rect,
                at,
                rotation: 0.0,
                size: [0.2, 0.2],
                layers: vec![crate::Layer::Fcu],
                drill: None,
                net: 0,
                footprint: String::new(),
            });
        }
        footprint
    }

    fn installed() -> bool {
        !folders().is_empty() && library::footprint("Package_DFN_QFN:QFN-64-1EP_9x9mm_P0.5mm_EP6x6mm").is_ok()
    }

    #[test]
    fn a_footprint_borrows_the_model_of_one_with_its_pads() {
        if !installed() {
            return;
        }
        let read = |id: &str| library::footprint(id).ok();
        for (angle, turn) in [(0.0, 0.0), (90.0, 270.0), (180.0, 180.0), (270.0, 90.0)] {
            // A little longer pads than KiCad's.
            let mine = quad(16, 0.5, 9.0, angle);
            let (models, of) = find("Mine:QFN-64", &mine, read).unwrap();
            assert!(!of.alike && of.of.contains("QFN-64-1EP_9x9mm_P0.5mm"), "{of:?}");
            assert_eq!((models[0].rotate[2], models[0].offset), (turn, [0.0; 3]));
            assert!(there(&models[0]));
        }
        // Moved from the middle.
        let mut mine = quad(16, 0.5, 9.0, 0.0);
        mine.pads.iter_mut().for_each(|pad| pad.at = [pad.at[0] + 4.0, pad.at[1] + 1.0]);
        assert_eq!(find("Mine:QFN-64", &mine, read).unwrap().0[0].offset, [4.0, -1.0, 0.0]);
        // One of another size has none, nor one that is no such package.
        assert_eq!(find("Mine:QFN-64", &quad(16, 0.5, 20.0, 0.0), read), None);
        assert_eq!(find("Mine:MODULE-64", &mine, read), None);
    }

    #[test]
    fn a_package_no_model_is_of_gets_one_that_looks_like_it() {
        if !installed() {
            return;
        }
        let read = |id: &str| library::footprint(id).ok();
        let (models, of) = find("Mine:QFN-60", &quad(15, 0.4, 7.0, 90.0), read).unwrap();
        assert!(of.alike && of.of.contains("7x7mm"), "{of:?}");
        assert_eq!(models[0].rotate[2], 270.0, "the first pin is where it should be");
        // Leads would be beside their pads.
        assert_eq!(find("Mine:LQFP-60", &quad(15, 0.4, 7.0, 0.0), read), None);
    }

    #[test]
    fn a_library_footprint_has_a_model_that_is_there() {
        if !installed() {
            return;
        }
        // KiCad names a model for it that it does not have.
        let id = "Package_DFN_QFN:Cypress_QFN-56-1EP_8x8mm_P0.5mm_EP6.22x6.22mm_ThermalVias";
        let found = library::footprint(id).unwrap();
        assert!(there(&found.models[0]), "{:?}", found.models);
        assert!(library::stand_in(id).unwrap().of.contains("QFN-56-1EP_8x8mm_P0.5mm"));
        // One with its own keeps that.
        let id = "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm";
        assert_eq!(library::stand_in(id), None);
        assert!(library::footprint(id).unwrap().models[0].path.ends_with("SOIC-8_3.9x4.9mm_P1.27mm.step"));
    }
}

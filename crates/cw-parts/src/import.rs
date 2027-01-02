//! Parts from elsewhere: KiCad files, or a `.zip` of them as makers and
//! part sites give out, copied to a library folder.

use std::io::Read;
use std::path::{Path, PathBuf};

use cw_kicad::installed;

/// The most a file may hold, unpacked: a 3D model can be large.
const MOST: u64 = 100 << 20;

/// What an import brought.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Imported {
    /// The ids of the symbols.
    pub parts: Vec<String>,
    pub footprints: Vec<String>,
    pub models: usize,
}

impl Imported {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.footprints.is_empty()
    }

    /// `2 parts, 1 footprint`.
    pub fn told(&self) -> String {
        let count = |n: usize, what: &str| match n {
            0 => None,
            1 => Some(format!("1 {what}")),
            n => Some(format!("{n} {what}s")),
        };
        let told = [count(self.parts.len(), "part"), count(self.footprints.len(), "footprint"), count(self.models, "3D model")];
        told.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// A file to import: its name without folders, the folder it was in and
/// what is in it.
pub(crate) struct File {
    pub name: String,
    pub folder: String,
    pub bytes: Vec<u8>,
}

fn of_path(path: &Path) -> (String, String) {
    let name = |path: Option<&std::ffi::OsStr>| path.unwrap_or_default().to_string_lossy().into_owned();
    (name(path.file_name()), name(path.parent().and_then(Path::file_name)))
}

/// Copies what is in `paths`, files, `.pretty` folders and archives, to the
/// library folder `into`.
pub fn import(paths: &[PathBuf], into: &Path) -> Result<Imported, String> {
    let mut files = Vec::new();
    for path in paths {
        collect(path, &mut files, 0)?;
    }
    let first = paths.first().map(|path| stem(&of_path(path).0)).unwrap_or_default();
    keep(files, &first, into)
}

/// [`import`] of a file that was downloaded, by its name and what is in it.
pub fn import_bytes(name: &str, bytes: Vec<u8>, into: &Path) -> Result<Imported, String> {
    let mut files = Vec::new();
    add(name, "", bytes, &mut files)?;
    keep(files, &stem(name), into)
}

fn collect(path: &Path, files: &mut Vec<File>, depth: usize) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("Cannot read {}: {error}", path.display());
    if path.is_dir() {
        // Of a folder only what is near, and not all of a disk.
        if depth < 3 {
            for file in std::fs::read_dir(path).map_err(failed)?.flatten() {
                let inner = file.path();
                if inner.is_dir() || wanted(&inner.to_string_lossy()) {
                    collect(&inner, files, depth + 1)?;
                }
            }
        }
        return Ok(());
    }
    if std::fs::metadata(path).map_err(failed)?.len() > MOST {
        return Err(format!("{} is too large to be a part", path.display()));
    }
    let (name, folder) = of_path(path);
    add(&name, &folder, std::fs::read(path).map_err(failed)?, files)
}

const MODELS: [&str; 4] = ["step", "stp", "wrl", "stpz"];

fn ending(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default()
}

fn wanted(name: &str) -> bool {
    let ending = ending(name);
    ["kicad_sym", "kicad_mod"].contains(&ending.as_str()) || MODELS.contains(&ending.as_str())
}

fn add(name: &str, folder: &str, bytes: Vec<u8>, files: &mut Vec<File>) -> Result<(), String> {
    if ending(name) == "zip" || bytes.starts_with(b"PK\x03\x04") && !wanted(name) {
        let bad = |error: zip::result::ZipError| format!("{name} cannot be unpacked: {error}");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(bad)?;
        let mut left = MOST;
        for index in 0..archive.len() {
            let file = archive.by_index(index).map_err(bad)?;
            // Only the last of its path counts, so none leads elsewhere.
            let Ok(path) = file.name().map(|name| name.replace('\\', "/")) else { continue };
            let (inner, folder) = of_path(Path::new(&path));
            if !file.is_file() || !wanted(&inner) || inner.starts_with('.') {
                continue;
            }
            let mut bytes = Vec::new();
            file.take(left + 1).read_to_end(&mut bytes).map_err(|error| format!("{name}: {error}"))?;
            let size = bytes.len() as u64;
            if size > left {
                return Err(format!("{name} is too large to be a part"));
            }
            left -= size;
            files.push(File { name: inner, folder, bytes });
        }
        return Ok(());
    }
    if !wanted(name) {
        return Err(match ending(name).as_str() {
            "lib" | "dcm" | "mod" => format!("{name} is of an old KiCad: open it in KiCad and save it anew"),
            _ => format!("{name} is no KiCad symbol, footprint or .zip of them"),
        });
    }
    files.push(File { name: name.into(), folder: folder.into(), bytes });
    Ok(())
}

/// Whether a file is a symbol or a footprint, or an archive with one.
pub fn holds_parts(path: &Path) -> bool {
    let part = |name: &str| ["kicad_sym", "kicad_mod"].contains(&ending(name).as_str());
    if part(&path.to_string_lossy()) {
        return true;
    }
    let Some(archive) = std::fs::File::open(path).ok().and_then(|file| zip::ZipArchive::new(file).ok()) else {
        return false;
    };
    archive.file_names().flatten().any(|name| part(&name))
}

/// The name of an archive or a file without what a site or a browser put
/// around that of the part: `LIB_`, `ul_`, ` (1)`.
fn plain_name(name: &str) -> &str {
    let name = ["LIB_", "ul_"].iter().find_map(|start| name.strip_prefix(start)).unwrap_or(name);
    let again = name.strip_suffix(')').and_then(|name| name.rsplit_once('('));
    match again {
        Some((name, count)) if !name.is_empty() && count.bytes().all(|c| c.is_ascii_digit()) => name.trim_end(),
        _ => name,
    }
}

/// Whether a library's name says nothing of what is in it. Ultra Librarian
/// calls its symbols by the time, `2025-08-13_07-12-25`, and all its
/// footprints `footprints`.
fn says_nothing(name: &str) -> bool {
    let time = name.len() == 19 && name.bytes().all(|c| c.is_ascii_digit() || b"-_".contains(&c)) && name.contains('_');
    let usual = ["footprints", "symbols", "exports", "export", "kicad", "library", "download", "footprint", "symbol"];
    time || usual.contains(&name.to_lowercase().as_str())
}

/// Whether a STEP model has its height along y, as SnapEDA's have, and not
/// along z: which of the two is more over `footprint` and less below the
/// board.
fn lies(step: &[u8], footprint: &str) -> bool {
    let mut model = Extent::default();
    let text = String::from_utf8_lossy(step);
    for point in text.split("CARTESIAN_POINT").skip(1) {
        // `('name',(1.0,2.0,3.0))`
        let numbers = point.split_once(',').and_then(|(_, rest)| rest.split_once('(')).and_then(|(_, rest)| rest.split_once(')'));
        let numbers: Vec<f64> = numbers.map_or(Vec::new(), |(n, _)| n.split(',').filter_map(|n| n.trim().parse().ok()).collect());
        if let [x, y, z] = numbers[..] {
            // What is a metre away is a direction or a mistake.
            if [x, y, z].iter().all(|n| n.abs() < 1000.0) {
                model.add([x, y, z]);
            }
        }
    }
    let mut drawn = Extent::default();
    for start in ["(at ", "(start ", "(end "] {
        for point in footprint.split(start).skip(1) {
            let mut numbers = point.split([' ', ')']).filter_map(|n| n.parse::<f64>().ok());
            if let (Some(x), Some(y)) = (numbers.next(), numbers.next()) {
                // The y of a footprint goes down.
                drawn.add([x, -y, 0.0]);
            }
        }
    }
    let (Some(model), Some(drawn)) = (model.0, drawn.0) else { return false };
    let apart = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs();
    let [_, y, z] = model;
    let stands = apart(y, drawn[1]) + (-z[0]).max(0.0);
    let lies = apart([-z[1], -z[0]], drawn[1]) + (-y[0]).max(0.0);
    lies < stands
}

/// The least and the most along each axis.
#[derive(Default)]
struct Extent(Option<[[f64; 2]; 3]>);

impl Extent {
    fn add(&mut self, point: [f64; 3]) {
        let all = self.0.get_or_insert(point.map(|n| [n, n]));
        for (range, n) in all.iter_mut().zip(point) {
            *range = [range[0].min(n), range[1].max(n)];
        }
    }
}

/// `footprint` with the 3D model in the file `name`.
fn with_model(footprint: &str, name: &str, lies: bool) -> String {
    let turn = if lies { -90 } else { 0 };
    let end = footprint.trim_end();
    let Some(inner) = end.strip_suffix(')') else { return footprint.into() };
    let name = name.replace(['"', '\\'], "_");
    format!(
        "{inner}  (model \"{name}\"\n    (offset (xyz 0 0 0))\n    (scale (xyz 1 1 1))\n    (rotate (xyz {turn} 0 0))\n  )\n)\n"
    )
}

fn stem(name: &str) -> String {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_string()
}

/// `name` as that of a library, which ids and files can have in them.
fn library_name(name: &str) -> String {
    let safe = |c: char| if c.is_alphanumeric() || "-_.+ ".contains(c) { c } else { '_' };
    let name: String = name.chars().map(safe).collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "Imported".into() } else { name.into() }
}

pub(crate) fn keep(files: Vec<File>, called: &str, into: &Path) -> Result<Imported, String> {
    let called = library_name(plain_name(called));
    let mut done = Imported::default();
    let text = |file: &File| {
        String::from_utf8(file.bytes.clone()).map_err(|_| format!("{} is no text", file.name))
    };
    // All is looked at before anything is written.
    let mut footprints: Vec<(String, String, String)> = Vec::new();
    let mut symbols: Vec<(String, String)> = Vec::new();
    let models: Vec<&File> = files.iter().filter(|file| MODELS.contains(&ending(&file.name).as_str())).collect();
    for file in &files {
        match ending(&file.name).as_str() {
            "kicad_mod" => {
                let text = text(file)?;
                let head = text.trim_start().trim_start_matches('(').trim_start();
                if !head.starts_with("footprint") && !head.starts_with("module") {
                    return Err(format!("{} is no footprint", file.name));
                }
                // The word before KiCad 6.
                let text = match head.strip_prefix("module") {
                    Some(rest) => format!("(footprint{rest}"),
                    None => text,
                };
                let library = file.folder.strip_suffix(".pretty").map_or(called.clone(), library_name);
                // The only model that came along is of the footprint, also
                // when that does not name it.
                let text = match &models[..] {
                    [model] if !text.contains("(model") => {
                        let step = ["step", "stp"].contains(&ending(&model.name).as_str());
                        with_model(&text, &model.name, step && lies(&model.bytes, &text))
                    }
                    _ => text,
                };
                footprints.push((library, stem(&file.name).replace(':', "_"), text));
            }
            "kicad_sym" => {
                let text = text(file)?;
                let mut library = library_name(plain_name(&stem(&file.name)));
                let found = installed::index_symbols(&library, &text);
                if found.is_empty() {
                    return Err(format!("{} has no symbols", file.name));
                }
                if says_nothing(&library) {
                    library = match found.as_slice() {
                        [only] => library_name(only.id.split_once(':').map_or("", |id| id.1)),
                        _ if says_nothing(&called) => "Imported".into(),
                        _ => called.clone(),
                    };
                }
                symbols.push((library, text));
            }
            _ => {}
        }
    }
    if footprints.is_empty() && symbols.is_empty() {
        return Err(match models.is_empty() {
            true => "There is no KiCad symbol or footprint in it".into(),
            false => "There is only a 3D model in it, and no KiCad symbol or footprint. Choose KiCad where you download it".into(),
        });
    }
    for (library, ..) in footprints.iter_mut().filter(|(library, ..)| says_nothing(library)) {
        *library = match symbols.first() {
            Some((of_symbols, _)) => of_symbols.clone(),
            None if says_nothing(&called) => "Imported".into(),
            None => called.clone(),
        };
    }
    let write = |path: PathBuf, bytes: &[u8]| {
        let folder = path.parent().unwrap_or(into);
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&path, bytes))
            .map_err(|error| format!("Cannot write {}: {error}", path.display()))
    };
    for (library, name, text) in &footprints {
        write(into.join(format!("footprints/{library}.pretty/{name}.kicad_mod")), text.as_bytes())?;
        done.footprints.push(format!("{library}:{name}"));
    }
    for (library, mut text) in symbols {
        // The footprint that came along is the one that is meant, whatever
        // library its maker had it in.
        for info in installed::index_symbols(&library, &text) {
            let name = info.footprint.rsplit(':').next().unwrap_or_default();
            let ours = done.footprints.iter().find(|id| id.split_once(':').is_some_and(|id| id.1 == name));
            if let Some(ours) = ours.filter(|ours| **ours != info.footprint) {
                let property = |value: &str| format!("\"Footprint\" \"{value}\"");
                text = text.replace(&property(&info.footprint), &property(ours));
            }
        }
        let found = installed::index_symbols(&library, &text);
        // An only symbol without a footprint has the only one there is.
        if let ([info], [ours]) = (found.as_slice(), done.footprints.as_slice())
            && info.footprint.is_empty()
        {
            text = text.replace("\"Footprint\" \"\"", &format!("\"Footprint\" \"{ours}\""));
        }
        let path = into.join(format!("symbols/{library}.kicad_sym"));
        if let Ok(there) = std::fs::read_to_string(&path) {
            text = installed::merged(&there, &text);
        }
        write(path, text.as_bytes())?;
        done.parts.extend(found.into_iter().map(|info| info.id));
    }
    for file in models {
        write(into.join("models").join(&file.name), &file.bytes)?;
        done.models += 1;
    }
    installed::changed();
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SYMBOL: &str = r#"(kicad_symbol_lib (version 20231120) (generator "x")
        (symbol "ACME1" (property "Reference" "U") (property "Footprint" "ACME1_FP") (property "Description" "It")
            (symbol "ACME1_1_1" (pin input line (at -5.08 0 0) (length 2.54) (name "IN") (number "1"))
                (pin output line (at 5.08 0 180) (length 2.54) (name "OUT") (number "2")))))"#;
    const FOOTPRINT: &str = r#"(module "ACME1_FP" (layer "F.Cu")
        (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")) (pad "2" smd rect (at 3 0) (size 1 1) (layers "F.Cu"))
        (model "ACME1.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))"#;

    /// A folder that may be made the open project, of which there is one: two
    /// tests with a part of the same name would find each other's.
    struct Scratch(PathBuf, #[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
    impl Scratch {
        fn new() -> Self {
            let turn = crate::OPEN_PROJECT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let dir = std::env::temp_dir().join(format!("cw-import-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir, turn)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            archive.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            archive.write_all(text.as_bytes()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn an_archive_of_a_part_site_becomes_a_part_that_can_be_used() {
        let scratch = Scratch::new();
        let archive = zipped(&[
            ("ACME1/KiCad/ACME1.kicad_sym", SYMBOL),
            ("ACME1/KiCad/ACME1_FP.kicad_mod", FOOTPRINT),
            ("ACME1/3D/ACME1.step", "ISO-10303-21;"),
            ("ACME1/how-to.htm", "<html>"),
        ]);
        // As the folder of a project, which makes it known.
        let into = scratch.0.join(installed::PROJECT_FOLDER);
        let done = import_bytes("LIB_ACME1.zip", archive, &into).unwrap();
        assert_eq!(done.parts, ["ACME1:ACME1"]);
        assert_eq!(done.footprints, ["ACME1:ACME1_FP"]);
        assert_eq!(done.told(), "1 part, 1 footprint, 1 3D model");
        installed::use_project(&scratch.0);
        let found = installed::symbol("ACME1:ACME1").unwrap();
        assert_eq!(found.info.footprint, "ACME1:ACME1_FP");
        let footprint = cw_pcb::library::footprint("ACME1:ACME1_FP").unwrap();
        assert_eq!(footprint.pads.len(), 2);
        let model = Path::new(&footprint.models[0].path);
        assert!(model.is_absolute() && model.is_file(), "{model:?}");
    }

    /// A part's footprint without a model, 6 by 30, its length along y.
    const BARE: &str = r#"(footprint "ACME1_FP" (layer "F.Cu") (fp_line (start -3 -15) (end 3 15) (layer "F.SilkS"))
        (pad "1" smd rect (at 0 -14) (size 1 1) (layers "F.Cu")) (pad "2" smd rect (at 0 14) (size 1 1) (layers "F.Cu")))
"#;

    /// Two corners of a body.
    fn step(from: [f64; 3], to: [f64; 3]) -> String {
        let point = |[x, y, z]: [f64; 3]| format!("#1 = CARTESIAN_POINT ( 'NONE', ( {x:?}, {y:?}, {z:?} ) ) ;\n");
        format!("ISO-10303-21;\n{}{}", point(from), point(to))
    }

    #[test]
    fn a_model_that_no_footprint_names_is_that_of_the_only_one() {
        for (from, to, turn) in [
            // SnapEDA's have their height along y.
            ([-3.0, -1.0, -15.0], [3.0, 8.0, 15.0], -90.0),
            ([-3.0, -15.0, -1.0], [3.0, 15.0, 8.0], 0.0),
        ] {
            let scratch = Scratch::new();
            let model = step(from, to);
            let files = [("ACME1.kicad_sym", SYMBOL), ("ACME1_FP.kicad_mod", BARE), ("ACME1.step", model.as_str())];
            let into = scratch.0.join(installed::PROJECT_FOLDER);
            let library = format!("Snap{}", uuid::Uuid::new_v4());
            import_bytes(&format!("{library}.zip"), zipped(&files), &into).unwrap();
            installed::use_project(&scratch.0);
            let footprint = cw_pcb::library::footprint(&format!("{library}:ACME1_FP")).unwrap();
            assert_eq!((footprint.pads.len(), footprint.models.len()), (2, 1));
            assert_eq!(footprint.models[0].rotate, [turn, 0.0, 0.0]);
            assert!(Path::new(&footprint.models[0].path).is_file());
        }
    }

    #[test]
    fn the_libraries_of_ultra_librarian_are_called_by_the_part() {
        let scratch = Scratch::new();
        let archive = zipped(&[
            ("KiCADv6/2025-08-13_07-12-25.kicad_sym", SYMBOL),
            ("KiCADv6/footprints.pretty/ACME1_FP.kicad_mod", BARE),
        ]);
        let done = import_bytes("exports (1).zip", archive, &scratch.0).unwrap();
        assert_eq!((done.parts, done.footprints), (vec!["ACME1:ACME1".into()], vec!["ACME1:ACME1_FP".to_string()]));
        // Without a symbol, by the archive.
        let archive = zipped(&[("KiCADv6/footprints.pretty/ACME1_FP.kicad_mod", BARE)]);
        let done = import_bytes("ul_ACME1(2).zip", archive, &scratch.0).unwrap();
        assert_eq!(done.footprints, ["ACME1:ACME1_FP"]);
        let error = import_bytes("a.zip", zipped(&[("a.stp", "ISO")]), &scratch.0).unwrap_err();
        assert!(error.contains("only a 3D model"), "{error}");
    }

    #[test]
    fn a_library_that_is_there_keeps_its_other_symbols() {
        let scratch = Scratch::new();
        import_bytes("My.kicad_sym", SYMBOL.into(), &scratch.0).unwrap();
        let other = SYMBOL.replace("ACME1", "ACME2");
        import_bytes("My.kicad_sym", other.into(), &scratch.0).unwrap();
        let again = SYMBOL.replace("\"It\"", "\"Newer\"");
        import_bytes("My.kicad_sym", again.into(), &scratch.0).unwrap();
        let text = std::fs::read_to_string(scratch.0.join("symbols/My.kicad_sym")).unwrap();
        let found = installed::index_symbols("My", &text);
        let told: Vec<_> = found.iter().map(|s| (s.id.as_str(), s.description.as_str())).collect();
        assert_eq!(told, [("My:ACME2", "It"), ("My:ACME1", "Newer")]);
    }

    #[test]
    fn what_is_no_part_is_refused_and_writes_nothing() {
        let scratch = Scratch::new();
        for (name, bytes) in [
            ("a.txt", b"hello".to_vec()),
            ("a.zip", zipped(&[("readme.txt", "hello")])),
            ("a.zip", b"PK no zip".to_vec()),
            ("a.kicad_sym", b"(kicad_symbol_lib)".to_vec()),
            ("a.kicad_mod", b"(kicad_pcb)".to_vec()),
            ("a.lib", b"EESchema-LIBRARY".to_vec()),
        ] {
            assert!(import_bytes(name, bytes, &scratch.0).is_err(), "{name}");
        }
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 0);
    }

    #[test]
    fn no_name_in_an_archive_leads_out_of_the_library() {
        let scratch = Scratch::new();
        let into = scratch.0.join("in");
        let archive = zipped(&[("../../../evil.kicad_mod", FOOTPRINT), ("..\\..\\worse.pretty\\b.kicad_mod", FOOTPRINT)]);
        import_bytes("x.zip", archive, &into).unwrap();
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 1);
        assert!(into.join("footprints/x.pretty/evil.kicad_mod").is_file());
    }
}

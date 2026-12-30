//! Stackups of the user's own, each a file `stackups/<name>.toml` in the
//! project or in the user's configuration:
//!
//! ```toml
//! title = "Our maker, 4 layers"
//! layers = ["copper 35um", "prepreg 0.2mm 4.4", "copper 17um", …]
//! etch = "18um"
//! mask = { over_copper = "15um", over_board = "30um", er = 3.8 }
//! ```

use std::path::{Path, PathBuf};

use cw_lang::ast::{BoardItem, Item};
use cw_lang::stackups::{self, StackupFile, plain};
use cw_lang::{Span, units};
use cw_pcb::{Stackup, stackup::Mask};
use serde::{Deserialize, Serialize};

/// What is in a file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contents {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    title: String,
    /// From the top, each as in the code.
    layers: Vec<String>,
    /// How much narrower a track is above than below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mask: Option<MaskContents>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MaskContents {
    over_copper: String,
    over_board: String,
    er: f64,
}

/// A stackup of the user's own.
#[derive(Debug, Clone, PartialEq)]
pub struct Custom {
    pub name: String,
    pub path: PathBuf,
    /// Whether it is the project's, not for all projects.
    pub project: bool,
    /// What it is called for people and what it is, or why it cannot be read.
    pub read: Result<(String, Stackup), String>,
}

/// Those that the project in `root` can use; without one those for all
/// projects.
pub fn all(root: Option<&Path>) -> Vec<Custom> {
    let custom = |file: StackupFile| Custom {
        read: read(&file),
        name: file.name,
        path: file.path,
        project: file.project,
    };
    stackups::all(root).into_iter().map(custom).collect()
}

/// The title and the stackup in a file.
pub fn read(file: &StackupFile) -> Result<(String, Stackup), String> {
    let contents: Contents = toml::from_str(&file.text).map_err(|error| error.message().to_string())?;
    if let Some(odd) = contents.layers.iter().find(|line| line.contains(['{', '}', '#', '\n'])) {
        return Err(format!("`{odd}` is no layer, as `copper 35um` is"));
    }
    // As the code has it, so that both say the same.
    let code = format!("board {{\n    stackup {{\n{}\n    }}\n}}\n", contents.layers.join("\n"));
    let (document, problems, _) = cw_lang::parse(&code);
    if let Some(problem) = problems.first() {
        return Err(format!("in `layers`: {}", problem.message));
    }
    let said = document.items.iter().find_map(|item| match item {
        Item::Board(board) => board.items.iter().find_map(|item| match item {
            BoardItem::Stackup(said) => Some(said),
            _ => None,
        }),
        _ => None,
    });
    let mut problems = Vec::new();
    let found = said.and_then(|said| crate::impedance::stackup(said, &mut problems));
    let Some(mut stackup) = found else {
        return Err(problems.pop().map_or("it has no `layers`".into(), |problem| problem.message));
    };
    let size = |text: &str| {
        let value = units::parse_value(text, Span::new(0, 0)).map(|value| value.length_mm());
        value.filter(|size| (0.0..1.0).contains(size)).ok_or(format!("`{text}` is no thickness, as `15um` is"))
    };
    if let Some(etch) = &contents.etch {
        stackup.etch = size(etch)?;
    }
    if let Some(mask) = &contents.mask {
        if mask.er < 1.0 {
            return Err("the constant of the mask is at least 1".into());
        }
        stackup.mask = Mask { over_copper: size(&mask.over_copper)?, over_board: size(&mask.over_board)?, er: mask.er };
    }
    stackup.name.clone_from(&file.name);
    let title = if contents.title.is_empty() { file.name.clone() } else { contents.title };
    Ok((title, stackup))
}

/// Writes a stackup to `folder` as `name`, and returns it as the code can
/// then use it. One that is there is not replaced.
pub fn save(stackup: &Stackup, name: &str, folder: &Path) -> Result<Stackup, String> {
    let title = name.trim();
    let name = plain(title);
    let sound = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !sound {
        return Err("a name has letters, digits and `_`, and begins with a letter".into());
    }
    let um = |size: f64| format!("{}um", (size * 1e7).round() / 1e4);
    let mut layers = Vec::new();
    for (index, copper) in stackup.copper.iter().enumerate() {
        layers.push(format!("copper {}", um(*copper)));
        layers.extend(stackup.between.get(index).map(|sheet| {
            let kind = if sheet.core { "core" } else { "prepreg" };
            format!("{kind} {} {}", um(sheet.thickness), (sheet.er * 1e4).round() / 1e4)
        }));
    }
    let Mask { over_copper, over_board, er } = stackup.mask;
    let contents = Contents {
        title: title.into(),
        layers,
        etch: (stackup.etch > 0.0).then(|| um(stackup.etch)),
        mask: Some(MaskContents { over_copper: um(over_copper), over_board: um(over_board), er }),
    };
    let text = toml::to_string_pretty(&contents).map_err(|error| error.to_string())?;
    let path = folder.join(format!("{name}.toml"));
    let there = stackups::all(None).into_iter().any(|file| file.path.parent() == Some(folder) && file.name == name);
    if there || path.exists() {
        return Err(format!("there is a `{name}` already: {}", path.display()));
    }
    let cannot = |error: std::io::Error| format!("cannot write {}: {error}", path.display());
    std::fs::create_dir_all(folder).map_err(cannot)?;
    std::fs::write(&path, text).map_err(cannot)?;
    Ok(Stackup { name, ..stackup.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> StackupFile {
        StackupFile { name: "house".into(), path: "house.toml".into(), text: text.into(), project: true }
    }

    #[test]
    fn a_file_is_read_as_the_code_would_be() {
        let text = "title = \"House\"\nlayers = [\"copper 35um\", \"core 1.5mm 4.5\", \"copper 35um\"]\n\
                    etch = \"18um\"\nmask = { over_copper = \"20um\", over_board = \"25um\", er = 3.5 }\n";
        let (title, stackup) = read(&file(text)).unwrap();
        assert_eq!((title.as_str(), stackup.name.as_str()), ("House", "house"));
        assert_eq!((stackup.copper.len(), stackup.between[0].er), (2, 4.5));
        assert!((stackup.etch - 0.018).abs() < 1e-9 && (stackup.mask.over_board - 0.025).abs() < 1e-9);
    }

    #[test]
    fn what_is_wrong_with_a_file_is_told() {
        let said = |text: &str| read(&file(text)).unwrap_err();
        assert!(said("layers = [\"copper 35um\"]").contains("begins and ends with `copper`"));
        assert!(said("layers = [\"brass 35um\"]").contains("in `layers`"));
        assert!(said("layers = []").contains("layers"));
        assert!(said("layres = []").contains("unknown field"));
        assert!(said("layers = [\"copper 35um } }\"]").contains("is no layer"));
        let sound = "layers = [\"copper 35um\", \"core 1.5mm 4.5\", \"copper 35um\"]\n";
        assert!(said(&format!("{sound}etch = \"wide\"")).contains("`wide` is no thickness"));
    }

    #[test]
    fn a_stackup_that_is_saved_is_read_again() {
        let folder = std::env::temp_dir().join(format!("saved-{}", std::process::id())).join("stackups");
        let jlc = cw_pcb::stackup::known("jlc04161h_7628").unwrap().stackup();
        let saved = save(&jlc, "House 4", &folder).unwrap();
        assert_eq!(saved.name, "house_4");
        let text = std::fs::read_to_string(folder.join("house_4.toml")).unwrap();
        let again = read(&StackupFile { name: "house_4".into(), ..file(&text) }).unwrap();
        assert_eq!((again.0.as_str(), &again.1.name), ("House 4", &saved.name));
        assert!(again.1.alike(&jlc) && (again.1.mask.over_board - jlc.mask.over_board).abs() < 1e-6);
        assert!(save(&jlc, "house-4", &folder).unwrap_err().contains("already"));
        assert!(save(&jlc, "../x", &folder).is_err() && save(&jlc, "", &folder).is_err());
        std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    }
}

//! Which language a file is in.

use std::path::Path;
use std::sync::{PoisonError, RwLock};

/// A language with colours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    /// What the settings and a block of Markdown call it.
    pub id: &'static str,
    /// What the user reads.
    pub name: &'static str,
    /// The endings of its files, without the dot.
    pub endings: &'static [&'static str],
    /// Files that are in it whatever their ending.
    pub files: &'static [&'static str],
    /// What else a block of Markdown may call it.
    pub aliases: &'static [&'static str],
    /// What begins a comment up to the end of the line.
    pub comment: &'static str,
}

pub const LANGUAGES: &[Language] = &[
    Language { id: "ecl", name: "Circuit code", endings: &["ecl"], files: &[], aliases: &[], comment: "# " },
    Language { id: "c", name: "C", endings: &["c", "h"], files: &[], aliases: &[], comment: "// " },
    Language {
        id: "cpp",
        name: "C++",
        endings: &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "ino"],
        files: &[],
        aliases: &["c++", "arduino"],
        comment: "// ",
    },
    Language { id: "rust", name: "Rust", endings: &["rs"], files: &[], aliases: &["rs"], comment: "// " },
    Language {
        id: "verilog",
        name: "Verilog",
        endings: &["v", "vh", "sv", "svh"],
        files: &[],
        aliases: &["systemverilog", "sv"],
        comment: "// ",
    },
    Language { id: "vhdl", name: "VHDL", endings: &["vhd", "vhdl"], files: &[], aliases: &[], comment: "-- " },
    Language { id: "cmake", name: "CMake", endings: &["cmake"], files: &["CMakeLists.txt"], aliases: &[], comment: "# " },
    Language { id: "toml", name: "TOML", endings: &["toml"], files: &["Cargo.lock"], aliases: &[], comment: "# " },
];

/// What the settings say of a language: of one that is known here, or of
/// another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    /// In place of the usual ones.
    pub endings: Option<Vec<String>>,
    pub comment: Option<String>,
}

/// The languages by the settings, once these say anything of them.
static CHOSEN: RwLock<(Vec<Choice>, Vec<&'static Language>)> = RwLock::new((Vec::new(), Vec::new()));

/// Takes what the user's settings say.
pub fn choose(choices: Vec<Choice>) {
    let mut chosen = CHOSEN.write().unwrap_or_else(PoisonError::into_inner);
    if chosen.0 == choices {
        return;
    }
    // These stay until the program ends, a few words for each change.
    fn kept(text: &str) -> &'static str {
        Box::leak(text.to_string().into_boxed_str())
    }
    let made = |known: Option<&'static Language>, choice: Option<&Choice>| -> &'static Language {
        let (id, usual) = match (known, choice) {
            (Some(known), None) => return known,
            (Some(known), _) => (known.id, known.clone()),
            (None, choice) => {
                let id = kept(choice.map_or("", |choice| &choice.id));
                (id, Language { id, name: id, endings: &[], files: &[], aliases: &[], comment: "# " })
            }
        };
        let endings = choice.and_then(|choice| choice.endings.as_ref()).map(|endings| {
            let endings = endings.iter().map(|ending| kept(ending.trim_start_matches('.').to_ascii_lowercase().as_str()));
            &*Box::leak(endings.collect::<Vec<_>>().into_boxed_slice())
        });
        let comment = choice.and_then(|choice| choice.comment.as_ref()).map(|comment| kept(&format!("{} ", comment.trim())));
        Box::leak(Box::new(Language { id, endings: endings.unwrap_or(usual.endings), comment: comment.unwrap_or(usual.comment), ..usual }))
    };
    let of = |id: &str| choices.iter().find(|choice| choice.id == id);
    let mut all: Vec<&'static Language> = LANGUAGES.iter().map(|known| made(Some(known), of(known.id))).collect();
    let others = choices.iter().filter(|choice| !LANGUAGES.iter().any(|known| known.id == choice.id));
    all.extend(others.map(|other| made(None, Some(other))));
    *chosen = (choices, all);
}

/// All languages, those of the user too.
pub fn languages() -> Vec<&'static Language> {
    let chosen = CHOSEN.read().unwrap_or_else(PoisonError::into_inner);
    if chosen.1.is_empty() { LANGUAGES.iter().collect() } else { chosen.1.clone() }
}

impl Language {
    /// By its name, or what a block of Markdown calls it.
    pub fn named(name: &str) -> Option<&'static Language> {
        let name = name.to_ascii_lowercase();
        languages().into_iter().find(|language| language.id == name || language.aliases.contains(&name.as_str()))
    }
}

/// The language of a file, by its name alone.
pub fn language_of(path: &Path) -> Option<&'static Language> {
    let name = path.file_name()?.to_str()?;
    let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default().to_ascii_lowercase();
    let all = languages();
    // One that the user has added comes before the usual.
    let by_name = all.iter().find(|language| language.files.contains(&name));
    by_name.or_else(|| all.iter().rev().find(|language| language.endings.contains(&ending.as_str()))).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_adds_languages() {
        let zig = Choice { id: "zig".into(), endings: Some(vec![".ZIG".into()]), comment: Some("//".into()) };
        choose(vec![zig, Choice { id: "toml".into(), endings: Some(vec!["toml".into(), "conf".into()]), comment: None }]);
        let of = |name: &str| language_of(Path::new(name)).map(|language| (language.id, language.comment));
        assert_eq!(of("a/b.zig"), Some(("zig", "// ")));
        assert_eq!(of("a.conf"), Some(("toml", "# ")));
        assert_eq!(of("a.c"), Some(("c", "// ")));
        assert_eq!(languages().len(), LANGUAGES.len() + 1);
        choose(Vec::new());
        assert_eq!(of("a/b.zig"), None);
    }
}

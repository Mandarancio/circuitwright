//! Which language a file is in.

use std::path::Path;

/// A language with colours.
#[derive(Debug, PartialEq, Eq)]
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

impl Language {
    /// By its name, or what a block of Markdown calls it.
    pub fn named(name: &str) -> Option<&'static Language> {
        let name = name.to_ascii_lowercase();
        LANGUAGES.iter().find(|language| language.id == name || language.aliases.contains(&name.as_str()))
    }
}

/// The language of a file, by its name alone.
pub fn language_of(path: &Path) -> Option<&'static Language> {
    let name = path.file_name()?.to_str()?;
    let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default().to_ascii_lowercase();
    let by_name = LANGUAGES.iter().find(|language| language.files.contains(&name));
    by_name.or_else(|| LANGUAGES.iter().find(|language| language.endings.contains(&ending.as_str())))
}

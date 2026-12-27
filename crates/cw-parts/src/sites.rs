//! The sites that give out symbols, footprints and 3D models for KiCad.
//!
//! All of them ask for an account and none has an interface open to other
//! programs, so nothing is fetched from them here: the user's browser goes to
//! the part's page, and what the user downloads there is noticed by a
//! [`Watch`] on the folder of downloads.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::import;

#[derive(Debug, PartialEq)]
pub struct Site {
    pub name: &'static str,
    pub about: &'static str,
    /// The address of a search, up to the words.
    search: &'static str,
}

pub const SITES: [Site; 6] = [
    Site {
        name: "SnapMagic (SnapEDA)",
        about: "Symbols, footprints and 3D models; choose KiCad there",
        search: "https://www.snapeda.com/search/?q=",
    },
    Site {
        name: "Ultra Librarian",
        about: "Symbols, footprints and 3D models; choose KiCad and STEP there",
        search: "https://app.ultralibrarian.com/search?queryText=",
    },
    Site {
        name: "Component Search Engine (SamacSys)",
        about: "Symbols, footprints and 3D models, in one archive for all programs",
        search: "https://componentsearchengine.com/search?term=",
    },
    Site {
        name: "Octopart",
        about: "Prices, and the models of the other sites",
        search: "https://octopart.com/search?q=",
    },
    Site {
        name: "DigiKey",
        about: "A shop; its pages have links to models of the other sites",
        search: "https://www.digikey.com/en/products/result?keywords=",
    },
    Site {
        name: "Mouser",
        about: "A shop; its pages have links to models of SamacSys",
        search: "https://www.mouser.com/c/?q=",
    },
];

impl Site {
    /// The page with what the site has for `words`.
    pub fn page(&self, words: &str) -> String {
        let mut address = self.search.to_string();
        for byte in words.trim().bytes() {
            match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => address.push(byte as char),
                _ => address.push_str(&format!("%{byte:02X}")),
            }
        }
        address
    }
}

/// The folder browsers put their downloads in.
pub fn downloads() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)?;
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let named = std::fs::read_to_string(config.join("user-dirs.dirs")).ok().and_then(|text| named(&text, &home));
    Some(named.unwrap_or_else(|| home.join("Downloads"))).filter(|folder| folder.is_dir())
}

/// `XDG_DOWNLOAD_DIR="$HOME/Downloads"`, which desktops translate.
fn named(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text.lines().find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?;
    let path = line.trim_matches('"');
    Some(match path.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(path),
    })
}

/// Waits for parts to arrive in a folder.
#[derive(Debug)]
pub struct Watch {
    pub folder: PathBuf,
    until: Instant,
    /// What was there before, or has been told of.
    known: HashMap<PathBuf, Option<SystemTime>>,
    /// The sizes of what is new, which grow while it is being written.
    growing: HashMap<PathBuf, u64>,
}

impl Watch {
    /// How long one goes on after the user went to a site.
    const LASTS: Duration = Duration::from_secs(30 * 60);

    pub fn new(folder: PathBuf) -> Self {
        let known = files(&folder).into_iter().map(|(path, time, _)| (path, time)).collect();
        Self { folder, until: Instant::now() + Self::LASTS, known, growing: HashMap::new() }
    }

    pub fn over(&self) -> bool {
        Instant::now() > self.until
    }

    /// The files with parts that have come since the last look. A file is
    /// taken when its size is that of the look before.
    pub fn look(&mut self) -> Vec<PathBuf> {
        let mut arrived = Vec::new();
        for (path, time, size) in files(&self.folder) {
            if self.known.get(&path) == Some(&time) {
                continue;
            }
            if size == 0 || self.growing.insert(path.clone(), size) != Some(size) {
                continue;
            }
            self.growing.remove(&path);
            self.known.insert(path.clone(), time);
            if import::holds_parts(&path) {
                arrived.push(path);
            }
        }
        arrived
    }
}

/// The files that may be of parts in `folder`, with their times and sizes.
fn files(folder: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let endings = ["zip", "kicad_sym", "kicad_mod"];
    let found = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|entry| {
        let path = entry.path();
        let ending = path.extension()?.to_string_lossy().to_lowercase();
        let about = entry.metadata().ok().filter(|about| about.is_file() && endings.contains(&ending.as_str()))?;
        Some((path, about.modified().ok(), about.len()))
    });
    found.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_has_the_words_in_its_address() {
        assert_eq!(SITES[0].page(" LM358 D/R+ "), "https://www.snapeda.com/search/?q=LM358%20D%2FR%2B");
        assert!(SITES.iter().all(|site| site.page("Ω").ends_with("=%CE%A9")));
    }

    #[test]
    fn the_folder_of_downloads_is_the_desktops() {
        let home = Path::new("/home/x");
        let text = "# a\nXDG_DESKTOP_DIR=\"$HOME/D\"\nXDG_DOWNLOAD_DIR=\"$HOME/Scaricati\"\n";
        assert_eq!(named(text, home), Some("/home/x/Scaricati".into()));
        assert_eq!(named("XDG_DOWNLOAD_DIR=\"/data/in\"", home), Some("/data/in".into()));
        assert_eq!(named("", home), None);
    }

    #[test]
    fn a_part_that_arrives_is_told_of_once_and_when_it_is_whole() {
        let folder = std::env::temp_dir().join(format!("cw-watch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let part = "(footprint \"A\" (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\")))";
        std::fs::write(folder.join("old.kicad_mod"), part).unwrap();
        let mut watch = Watch::new(folder.clone());
        assert!(watch.look().is_empty() && watch.look().is_empty() && !watch.over());
        let new = folder.join("new.kicad_mod");
        std::fs::write(&new, &part[..20]).unwrap();
        std::fs::write(folder.join("photos.zip"), "PK").unwrap();
        std::fs::write(folder.join("half.zip.part"), "PK").unwrap();
        assert!(watch.look().is_empty());
        std::fs::write(&new, part).unwrap();
        assert!(watch.look().is_empty(), "it was still growing");
        assert_eq!(watch.look(), [new]);
        assert!(watch.look().is_empty());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

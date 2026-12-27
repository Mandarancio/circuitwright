//! All symbols and footprints, by category and by what is looked for.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cw_kicad::installed::{self, Origin};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sort {
    /// A symbol, which is a part to use.
    Part,
    Footprint,
}

/// Something in the catalogue.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub sort: Sort,
    pub origin: Origin,
    /// `Timer:NE555P`.
    pub id: String,
    /// `Timers`, and what the library adds to that.
    pub group: String,
    pub description: String,
    pub keywords: String,
    pub datasheet: String,
    /// The usual footprint of a part, if it has one.
    pub footprint: String,
    /// The footprints that fit a part.
    pub filters: Vec<String>,
    /// The letter its name begins with: `U`.
    pub reference: String,
    /// The pins of a part, the pads of a footprint.
    pub pins: usize,
    pub model: bool,
    /// The name, then the other words, in small letters.
    words: (String, String),
}

impl Entry {
    /// `NE555P`.
    pub fn name(&self) -> &str {
        self.id.split_once(':').map_or(self.id.as_str(), |(_, name)| name)
    }

    pub fn library(&self) -> &str {
        self.id.split_once(':').map_or("", |(library, _)| library)
    }

    fn settled(mut self) -> Self {
        let rest = format!("{} {} {}", self.keywords, self.description, self.library());
        self.words = (self.name().to_lowercase(), rest.to_lowercase().replace('_', " "));
        self
    }
}

/// What the libraries are about, by how their names begin. The rest are
/// called by the first word of their name.
const GROUPS: [(&str, &str); 48] = [
    ("Device", "Basic parts"),
    ("Resistor", "Resistors"),
    ("Capacitor", "Capacitors"),
    ("Inductor", "Inductors"),
    ("Diode", "Diodes"),
    ("LED", "LEDs"),
    ("Transistor", "Transistors"),
    ("Triac", "Thyristors"),
    ("Thyristor", "Thyristors"),
    ("Amplifier", "Amplifiers"),
    ("Comparator", "Comparators"),
    ("Regulator", "Voltage regulators"),
    ("Reference", "Voltage references"),
    ("Converter", "Power converters"),
    ("Power", "Power management"),
    ("Battery", "Batteries and charging"),
    ("Timer", "Timers and clocks"),
    ("Oscillator", "Timers and clocks"),
    ("Crystal", "Timers and clocks"),
    ("MCU", "Microcontrollers"),
    ("RF", "Radio"),
    ("Espressif", "Radio"),
    ("GPU", "Processors"),
    ("CPU", "Processors"),
    ("DSP", "Processors"),
    ("CPLD", "Programmable logic"),
    ("FPGA", "Programmable logic"),
    ("Memory", "Memory"),
    ("74xx", "Logic"),
    ("74xGxx", "Logic"),
    ("4xxx", "Logic"),
    ("Logic", "Logic"),
    ("Interface", "Interfaces"),
    ("ADC", "Data converters"),
    ("DAC", "Data converters"),
    ("Analog", "Analogue"),
    ("Sensor", "Sensors"),
    ("Connector", "Connectors"),
    ("TerminalBlock", "Connectors"),
    ("Jumper", "Connectors"),
    ("Switch", "Switches and relays"),
    ("Button", "Switches and relays"),
    ("Relay", "Switches and relays"),
    ("Driver", "Drivers"),
    ("Display", "Displays"),
    ("Isolator", "Isolators"),
    ("Mechanical", "Mechanical"),
    ("MountingHole", "Mechanical"),
];

/// The category of a library.
fn group_of(library: &str) -> String {
    if library.starts_with("Analog_ADC") || library.starts_with("Analog_DAC") {
        return "Data converters".into();
    }
    if library.starts_with("Package_") {
        return "Chip packages".into();
    }
    let first = library.split(['_', '-']).next().unwrap_or(library);
    let known = GROUPS.iter().find(|group| group.0 == first);
    known.map_or_else(|| first.to_string(), |group| group.1.to_string())
}

/// What to look for.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub sort: Sort,
    /// The words in the search field.
    pub text: String,
    pub group: Option<String>,
    pub library: Option<String>,
    pub origin: Option<Origin>,
    pub pins: Option<usize>,
    /// Only parts that have a footprint, or footprints with a 3D model.
    pub complete: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            sort: Sort::Part,
            text: String::new(),
            group: None,
            library: None,
            origin: None,
            pins: None,
            complete: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct Catalogue {
    /// By origin, then by name.
    pub entries: Vec<Entry>,
    /// The state of the libraries this is of.
    pub generation: u64,
}

/// A category, with its libraries, and how much is in each.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub count: usize,
    pub libraries: Vec<(String, usize)>,
}

enum Job {
    Symbols(Origin, PathBuf),
    Footprints(Origin, PathBuf),
}

impl Catalogue {
    /// The catalogue of the libraries as they are now, read when they have
    /// changed. The first time takes a second or so.
    pub fn current() -> Arc<Self> {
        static KNOWN: Mutex<Option<Arc<Catalogue>>> = Mutex::new(None);
        let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = installed::generation();
        if let Some(there) = known.as_ref().filter(|there| there.generation == now) {
            return Arc::clone(there);
        }
        let read = Arc::new(Self::read(&installed::symbol_folders(), &installed::footprint_folders(), now));
        *known = Some(Arc::clone(&read));
        read
    }

    /// Reads the libraries in these folders.
    pub fn read(
        symbols: &[(Origin, PathBuf)],
        footprints: &[(Origin, PathBuf)],
        generation: u64,
    ) -> Self {
        let inside = |folders: &[(Origin, PathBuf)], ending: &str| {
            let mut found = Vec::new();
            for (origin, folder) in folders {
                let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
                let files = files.map(|file| file.path());
                let fitting = files.filter(|path| path.extension().is_some_and(|e| e == ending));
                found.extend(fitting.map(|path| (*origin, path)));
            }
            found
        };
        let mut jobs: Vec<Job> = Vec::new();
        jobs.extend(inside(symbols, "kicad_sym").into_iter().map(|(o, path)| Job::Symbols(o, path)));
        jobs.extend(inside(footprints, "pretty").into_iter().map(|(o, path)| Job::Footprints(o, path)));
        let next = AtomicUsize::new(0);
        let found = Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism().map_or(2, usize::from).div_ceil(2).min(8);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let mut own = Vec::new();
                    while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        match job {
                            Job::Symbols(origin, path) => own.extend(symbols_in(*origin, path)),
                            Job::Footprints(origin, path) => own.extend(footprints_in(*origin, path)),
                        }
                    }
                    found.lock().unwrap_or_else(|p| p.into_inner()).append(&mut own);
                });
            }
        });
        let mut entries = found.into_inner().unwrap_or_else(|p| p.into_inner());
        entries.sort_by(|a, b| (a.origin, &a.id, a.sort).cmp(&(b.origin, &b.id, b.sort)));
        // The nearest of those of one name is the one that is used.
        let mut seen = std::collections::HashSet::new();
        entries.retain(|entry| seen.insert((entry.sort, entry.id.clone())));
        Self { entries, generation }
    }

    pub fn get(&self, sort: Sort, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.sort == sort && entry.id == id)
    }

    /// The categories of a sort, by name, those with the user's own first.
    pub fn groups(&self, sort: Sort) -> Vec<Group> {
        let mut groups: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
        for entry in self.entries.iter().filter(|entry| entry.sort == sort) {
            *groups.entry(&entry.group).or_default().entry(entry.library()).or_default() += 1;
        }
        let of = |(name, libraries): (&str, BTreeMap<&str, usize>)| Group {
            name: name.into(),
            count: libraries.values().sum(),
            libraries: libraries.into_iter().map(|(name, count)| (name.into(), count)).collect(),
        };
        let mut groups: Vec<Group> = groups.into_iter().map(of).collect();
        let first = |group: &Group| match group.name.as_str() {
            PROJECT => 0,
            USER => 1,
            "Basic parts" => 2,
            _ => 3,
        };
        groups.sort_by(|a, b| (first(a), a.name.to_lowercase()).cmp(&(first(b), b.name.to_lowercase())));
        groups
    }

    /// What `filter` lets through, the best first.
    pub fn search(&self, filter: &Filter) -> Vec<&Entry> {
        self.find(filter).into_iter().map(|index| &self.entries[index]).collect()
    }

    /// [`Catalogue::search`], as places in [`Catalogue::entries`].
    pub fn find(&self, filter: &Filter) -> Vec<usize> {
        let words: Vec<String> = filter.text.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<(i32, usize)> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let fits = entry.sort == filter.sort
                && filter.group.as_ref().is_none_or(|group| entry.group == *group)
                && filter.library.as_ref().is_none_or(|library| entry.library().eq_ignore_ascii_case(library))
                && filter.origin.is_none_or(|origin| entry.origin == origin)
                && filter.pins.is_none_or(|pins| entry.pins == pins)
                && (!filter.complete
                    || match entry.sort {
                        Sort::Part => !entry.footprint.is_empty(),
                        Sort::Footprint => entry.model,
                    });
            if !fits {
                continue;
            }
            let scores = words.iter().map(|word| score(word, entry));
            if let Some(score) = scores.sum::<Option<i32>>() {
                found.push((score, index));
            }
        }
        // Of equals the shorter name, which is the plainer thing.
        let length = |index: usize| if words.is_empty() { 0 } else { self.entries[index].name().len() };
        found.sort_by_key(|(score, index)| (-score, length(*index), *index));
        found.into_iter().map(|(_, index)| index).collect()
    }

    /// The footprints for a part: its own, then those that its filters let
    /// through and that have a pad for each pin.
    pub fn footprints_for(&self, part: &Entry) -> Vec<&Entry> {
        let fits = |entry: &&Entry| {
            entry.sort == Sort::Footprint
                && entry.id != part.footprint
                // One more is the pad below a chip.
                && (entry.pins == part.pins || entry.pins == part.pins + 1)
                && part.filters.iter().any(|filter| match filter.split_once(':') {
                    Some((library, name)) => {
                        installed::passes(library, entry.library()) && installed::passes(name, entry.name())
                    }
                    None => installed::passes(filter, entry.name()),
                })
        };
        let own = self.get(Sort::Footprint, installed::plain_library(&part.footprint));
        // What is special about a footprint makes its name longer.
        let mut fitting: Vec<&Entry> = self.entries.iter().filter(fits).collect();
        fitting.sort_by_key(|entry| (entry.name().len(), &entry.id));
        own.into_iter().chain(fitting).collect()
    }
}

/// How well a word fits, `None` when it does not at all.
fn score(word: &str, entry: &Entry) -> Option<i32> {
    let (name, rest) = &entry.words;
    if name == word {
        return Some(100);
    }
    if name.starts_with(word) {
        return Some(80);
    }
    if let Some(at) = name.find(word) {
        let begins = !name[..at].ends_with(|c: char| c.is_alphanumeric());
        return Some(if begins { 65 } else { 50 });
    }
    if let Some(at) = rest.find(word) {
        let begins = !rest[..at].ends_with(|c: char| c.is_alphanumeric());
        // A few letters are inside of many words.
        return match (begins, word.len() > 2) {
            (true, _) => Some(40),
            (false, true) => Some(20),
            _ => None,
        };
    }
    spread(word, name)
}

/// The letters in their order with others between them, `lm38` in `lm358`,
/// unless they are strewn over the name.
fn spread(word: &str, name: &str) -> Option<i32> {
    let letters = word.chars().count();
    if letters < 3 {
        return None;
    }
    let mut best: Option<usize> = None;
    let first = word.chars().next()?;
    for (start, _) in name.char_indices().filter(|(_, c)| *c == first) {
        let mut wanted = word.chars().peekable();
        let mut length = 0;
        for c in name[start..].chars() {
            length += 1;
            if wanted.next_if_eq(&c).is_some() && wanted.peek().is_none() {
                best = Some(best.map_or(length, |best| best.min(length)));
                break;
            }
        }
    }
    let gaps = best? - letters;
    (gaps <= letters.div_ceil(2)).then(|| 15 - gaps as i32)
}

pub const PROJECT: &str = "This project";
pub const USER: &str = "My library";

fn group_in(origin: Origin, library: &str) -> String {
    match origin {
        Origin::Project => PROJECT.into(),
        Origin::User => USER.into(),
        Origin::KiCad => group_of(library),
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn symbols_in(origin: Origin, path: &Path) -> Vec<Entry> {
    let library = stem(path);
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let found = installed::index_symbols(&library, &text);
    // The signs of supplies are no parts, nor is what has no pins.
    let parts = found.into_iter().filter(|symbol| !symbol.power && symbol.pins > 0);
    parts
        .map(|symbol| {
            Entry {
                sort: Sort::Part,
                origin,
                group: group_in(origin, &library),
                id: symbol.id,
                description: symbol.description,
                keywords: symbol.keywords,
                datasheet: symbol.datasheet,
                footprint: symbol.footprint,
                filters: symbol.filters,
                reference: symbol.reference,
                pins: symbol.pins,
                model: false,
                words: Default::default(),
            }
            .settled()
        })
        .collect()
}

fn footprints_in(origin: Origin, folder: &Path) -> Vec<Entry> {
    let library = stem(folder);
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path());
    files
        .filter(|path| path.extension().is_some_and(|e| e == "kicad_mod"))
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let found = installed::index_footprint(&format!("{library}:{}", stem(&path)), &text);
            let entry = Entry {
                sort: Sort::Footprint,
                origin,
                group: group_in(origin, &library),
                id: found.id,
                description: found.description,
                keywords: found.tags,
                datasheet: String::new(),
                footprint: String::new(),
                filters: Vec::new(),
                reference: String::new(),
                pins: found.pads,
                model: found.model,
                words: Default::default(),
            };
            Some(entry.settled())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: &str, description: &str, pins: usize) -> Entry {
        Entry {
            sort: Sort::Part,
            origin: Origin::KiCad,
            id: id.into(),
            group: group_of(id.split_once(':').unwrap().0),
            description: description.into(),
            keywords: String::new(),
            datasheet: String::new(),
            footprint: String::new(),
            filters: Vec::new(),
            reference: "U".into(),
            pins,
            model: false,
            words: Default::default(),
        }
        .settled()
    }

    fn some() -> Catalogue {
        let entries = vec![
            part("Amplifier_Operational:LM358", "Dual operational amplifier", 8),
            part("Amplifier_Operational:LM324", "Quad operational amplifier", 14),
            part("Timer:NE555P", "Precision timer, 555 compatible, PDIP-8", 8),
            part("Timer:LMC555xN", "CMOS timer, 555 compatible, PDIP-8", 8),
            part("Regulator_Linear:LM317_TO-220", "Adjustable regulator, 1.5A", 3),
        ];
        Catalogue { entries, generation: 0 }
    }

    fn names(catalogue: &Catalogue, text: &str) -> Vec<String> {
        let filter = Filter { text: text.into(), ..Filter::default() };
        catalogue.search(&filter).into_iter().map(|entry| entry.name().to_string()).collect()
    }

    #[test]
    fn what_is_typed_finds_names_words_and_near_misses() {
        let catalogue = some();
        assert_eq!(names(&catalogue, "lm358"), ["LM358"]);
        assert_eq!(names(&catalogue, "555"), ["NE555P", "LMC555xN"]);
        assert_eq!(names(&catalogue, "dual amplifier"), ["LM358"]);
        assert_eq!(names(&catalogue, "lm38"), ["LM358"], "a letter was left out");
        assert_eq!(names(&catalogue, "timer cmos"), ["LMC555xN"]);
        assert!(names(&catalogue, "zzz").is_empty());
        assert_eq!(names(&catalogue, "").len(), 5);
        // The names that begin so come first.
        assert_eq!(names(&catalogue, "lm")[0], "LM358");
    }

    #[test]
    fn filters_narrow_it_down() {
        let catalogue = some();
        let filter = Filter { pins: Some(8), group: Some("Amplifiers".into()), ..Filter::default() };
        assert_eq!(catalogue.search(&filter).len(), 1);
        let groups = catalogue.groups(Sort::Part);
        let shown: Vec<(&str, usize)> = groups.iter().map(|g| (g.name.as_str(), g.count)).collect();
        assert_eq!(shown, [("Amplifiers", 2), ("Timers and clocks", 2), ("Voltage regulators", 1)]);
    }

    /// The whole of KiCad's libraries: that it is quick, and finds things.
    #[test]
    fn kicads_libraries_make_a_catalogue() {
        if !installed::symbol_folders().iter().any(|(origin, _)| *origin == Origin::KiCad) {
            return;
        }
        let start = std::time::Instant::now();
        let catalogue = Catalogue::current();
        let read = start.elapsed();
        let start = std::time::Instant::now();
        let found = names(&catalogue, "esp32 wroom");
        eprintln!("{} entries in {read:?}, a search in {:?}", catalogue.entries.len(), start.elapsed());
        assert!(found[0].to_lowercase().contains("esp32"), "{:?}", &found[..3.min(found.len())]);
        let timer = catalogue.get(Sort::Part, "Timer:NE555P").unwrap();
        assert!(timer.datasheet.starts_with("http"));
        let fitting = catalogue.footprints_for(timer);
        assert_eq!(fitting[0].id, "Package_DIP:DIP-8_W7.62mm");
        // A library may call its footprints as its package manager does.
        if let Some(module) = catalogue.get(Sort::Part, "Espressif:ESP32-C3-MINI-1") {
            assert_eq!(catalogue.footprints_for(module)[0].library(), "Espressif");
            assert!(cw_pcb::library::footprint(&module.footprint).is_ok());
        }
        // The plain one before the wide, those with long pads and sockets.
        let gate = catalogue.get(Sort::Part, "4xxx:4011").expect("the gate");
        assert_eq!(catalogue.footprints_for(gate)[0].id, "Package_DIP:DIP-14_W7.62mm");
        assert!(fitting.len() > 1 && fitting.iter().all(|f| f.name().starts_with("DIP")));
        // Other tests import parts meanwhile, after which it is read anew.
        let again = Catalogue::current();
        assert_eq!(Arc::ptr_eq(&catalogue, &again), catalogue.generation == again.generation);
        for group in catalogue.groups(Sort::Part) {
            eprintln!("{:6} {}", group.count, group.name);
        }
    }
}

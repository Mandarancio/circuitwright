//! The catalogue as the window has it: what is looked for, what is picked,
//! and what is being made or brought in. [`crate::desk`] draws it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use cw_core::schematic::Schematic;
use cw_kicad::installed::{self, Origin};
use cw_parts::catalogue::Group;
use cw_parts::easyeda::{self, Fetched};
use cw_parts::import::Imported;
use cw_parts::online::{self, Offer};
use cw_parts::sites::{self, Site, Watch};
use cw_parts::{Catalogue, Draft, Entry, Filter, Sort};
use cw_pcb::Board;

use crate::drawing::Drawing;
use crate::suggest::Source;
use crate::view3d::View3d;
use crate::workbench::Workbench;

/// Something that another thread is at.
#[derive(Debug)]
pub struct Job<T>(Receiver<T>);

impl<T: Send + 'static> Job<T> {
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            // The window may be gone by now.
            let _ = sender.send(work());
        });
        Self(receiver)
    }
}

/// Takes what a job has made, once it has.
fn done<T>(job: &mut Option<Job<T>>) -> Option<T> {
    match job.as_ref()?.0.try_recv() {
        Ok(result) => {
            *job = None;
            Some(result)
        }
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            *job = None;
            None
        }
    }
}

/// A part as it will look on the sheet, on the board and in 3D.
#[derive(Debug, Default)]
pub struct Preview {
    /// The code it is of.
    code: String,
    pub sheet: Option<(Schematic, Drawing)>,
    pub board: Option<Board>,
    pub view3d: View3d,
    /// What is wrong with it.
    pub problem: Option<String>,
}

impl Preview {
    /// The part `value`, for a name that begins with `letters`, with the
    /// kinds that `kinds` defines.
    fn of(letters: &str, value: &str, kinds: &str) -> Self {
        let code = format!("{kinds}{letters}1 = {value}\nboard {{\n    place {letters}1 at 0, 0\n}}\n");
        let mut preview = Self { code, ..Self::default() };
        let (document, problems, _) = cw_lang::parse(&preview.code);
        if let Some(problem) = problems.first() {
            preview.problem = Some(problem.message.clone());
            return preview;
        }
        match cw_doc::lower_unrouted(&document) {
            Ok(lowered) => {
                let drawing = Drawing::new(&lowered.schematic, &lowered.library);
                preview.sheet = Some((lowered.schematic, drawing));
                preview.board = lowered.board;
                preview.problem = lowered.warnings.first().map(|warning| warning.message.clone());
                preview.view3d.board_changed();
            }
            Err(error) => preview.problem = Some(error.message),
        }
        preview
    }

    /// A footprint alone.
    fn footprint(id: &str) -> Self {
        let mut preview = Self::default();
        match cw_pcb::library::footprint(id) {
            Ok(footprint) => {
                preview.board =
                    Some(Board { footprints: vec![footprint], thickness: 1.6, ..Board::default() });
                preview.view3d.board_changed();
            }
            Err(error) => preview.problem = Some(error),
        }
        preview
    }

    /// Whether the footprint has a 3D model that is there.
    pub fn has_model(&self) -> bool {
        let footprints = self.board.iter().flat_map(|board| &board.footprints);
        footprints.flat_map(|footprint| &footprint.models).any(cw_pcb::stand_in::there)
    }

    /// What the 3D model is of: said when it is not the footprint's own.
    pub fn model_of(&self) -> String {
        let mut footprints = self.board.iter().flat_map(|board| &board.footprints);
        let Some(stand_in) = footprints.find_map(|footprint| cw_pcb::library::stand_in(&footprint.library_id)) else {
            return "3D".into();
        };
        let name = stand_in.of.split_once(':').map_or(stand_in.of.as_str(), |id| id.1);
        match stand_in.alike {
            true => format!("3D, of a similar package: {name}"),
            false => format!("3D, of the same package: {name}"),
        }
    }
}

/// How the language itself calls a library's most usual symbols.
const KINDS: [(&str, &str); 5] = [
    ("Device:R", "resistor 10k"),
    ("Device:C", "capacitor 100nF"),
    ("Device:L", "inductor 10uH"),
    ("Device:LED", "led"),
    ("Device:D", "diode"),
];

/// What is dragged from the catalogue, or put in the code by a button.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// What a name in the code is given: `"Timer:NE555P"`.
    Value { letters: String, value: String },
    /// A part that has to be defined first.
    Draft { letters: String, draft: Draft },
}

impl Pick {
    pub fn of_entry(entry: &Entry, footprint: &str) -> Self {
        let kind = KINDS.iter().find(|kind| kind.0 == entry.id && entry.origin == Origin::KiCad);
        let mut value = kind.map_or_else(|| format!("\"{}\"", entry.id), |kind| kind.1.to_string());
        let usual = footprint == installed::plain_library(&entry.footprint) || footprint == entry.footprint;
        if !footprint.is_empty() && (!usual || kind.is_some()) {
            value += &format!(" pkg=\"{footprint}\"");
        }
        Pick::Value { letters: letters(&entry.reference), value }
    }

    fn of_draft(draft: &Draft) -> Self {
        let known = draft.symbol.as_deref().and_then(|id| installed::symbol(id).ok());
        let plug = ["Connector", "TerminalBlock"].iter().any(|start| draft.footprint.starts_with(start));
        let letters = match known {
            Some(found) => letters(&found.info.reference),
            None if plug => "J".into(),
            None => "U".into(),
        };
        Pick::Draft { letters, draft: draft.clone() }
    }

    /// What to call it while it is dragged.
    pub fn name(&self) -> &str {
        match self {
            Pick::Value { value, .. } => value.split_once(" pkg=").map_or(value.as_str(), |parts| parts.0).trim_matches('"'),
            Pick::Draft { draft, .. } => &draft.name,
        }
    }

    fn preview(&self) -> Preview {
        match self {
            Pick::Value { letters, value } => Preview::of(letters, value, ""),
            Pick::Draft { letters, draft } => Preview::of(letters, &draft.name, &draft.code()),
        }
    }
}

/// The letters a name in the code can begin with.
fn letters(reference: &str) -> String {
    let letters: String = reference.chars().take_while(char::is_ascii_alphabetic).collect();
    if letters.is_empty() { "U".into() } else { letters }
}

/// What is shown in full.
#[derive(Debug)]
pub enum Subject {
    Entry(Box<Entry>),
    Offer { offer: Box<Offer>, draft: Box<Draft> },
}

#[derive(Debug)]
pub struct Picked {
    pub subject: Subject,
    /// The footprints to choose from, and the one chosen.
    pub footprints: Vec<String>,
    pub footprint: String,
    pub preview: Preview,
}

impl Picked {
    fn entry(catalogue: &Catalogue, entry: &Entry) -> Self {
        let mut footprints = Vec::new();
        let mut footprint = String::new();
        if entry.sort == Sort::Part {
            footprints = catalogue.footprints_for(entry).into_iter().map(|f| f.id.clone()).collect();
            let usual = KINDS.iter().any(|kind| kind.0 == entry.id);
            footprint = match entry.footprint.is_empty() {
                false => installed::plain_library(&entry.footprint).to_string(),
                true if usual => String::new(),
                true => footprints.first().cloned().unwrap_or_default(),
            };
        }
        let mut picked = Self {
            subject: Subject::Entry(Box::new(entry.clone())),
            footprints,
            footprint,
            preview: Preview::default(),
        };
        picked.look();
        picked
    }

    fn offer(catalogue: &Catalogue, offer: &Offer) -> Self {
        let draft = online::draft_of(catalogue, offer);
        let mut picked = Self {
            footprints: Vec::new(),
            footprint: draft.footprint.clone(),
            subject: Subject::Offer { offer: Box::new(offer.clone()), draft: Box::new(draft) },
            preview: Preview::default(),
        };
        picked.look();
        picked
    }

    /// What it puts in the code; a footprint is no part.
    pub fn pick(&self) -> Option<Pick> {
        match &self.subject {
            Subject::Entry(entry) if entry.sort == Sort::Footprint => None,
            Subject::Entry(entry) => Some(Pick::of_entry(entry, &self.footprint)),
            Subject::Offer { draft, .. } => Some(Pick::of_draft(draft)),
        }
    }

    /// Draws it anew, for another footprint.
    pub fn look(&mut self) {
        self.preview = match (self.pick(), &self.subject) {
            (Some(pick), _) => pick.preview(),
            (None, Subject::Entry(entry)) => Preview::footprint(&entry.id),
            _ => Preview::default(),
        };
    }

    pub fn id(&self) -> &str {
        match &self.subject {
            Subject::Entry(entry) => &entry.id,
            Subject::Offer { offer, .. } => &offer.name,
        }
    }
}

/// A part being made in its dialog.
#[derive(Debug)]
pub struct Making {
    pub draft: Draft,
    /// The place in [`cw_parts::draft::FAMILIES`], and the number of pins.
    pub family: usize,
    pub count: usize,
    /// The field for a list of pins, when it is open.
    pub list: Option<String>,
    /// Whether one is put in the code as well.
    pub place: bool,
    pub problem: Option<String>,
    pub preview: Preview,
    /// Whether the name asks for the keyboard.
    pub focus: bool,
}

impl Making {
    /// One to begin with: a chip with eight pins.
    pub fn fresh() -> Self {
        let mut making = Self::new(Draft::default());
        making.repackage(&Catalogue::current());
        making
    }

    pub fn new(draft: Draft) -> Self {
        let count = if draft.pins.is_empty() { 8 } else { draft.pins.len() };
        let mut making = Self {
            family: cw_parts::draft::Family::of(&draft.footprint).unwrap_or(0),
            focus: true,
            count,
            list: None,
            place: true,
            problem: None,
            preview: Preview::default(),
            draft,
        };
        making.look();
        making
    }

    /// Takes the usual package of the family.
    pub fn repackage(&mut self, catalogue: &Catalogue) {
        let family = cw_parts::draft::FAMILIES[self.family];
        if !family.pins.contains(&self.count) {
            self.count = family.pins[0];
        }
        if let Some(usual) = family.footprints(catalogue, self.count).first() {
            self.draft.footprint = usual.id.clone();
        }
        self.draft.with_pins(self.count);
        self.look();
    }

    /// Brings the drawings up to date.
    pub fn look(&mut self) {
        self.problem = None;
        if self.draft.problem().is_some() && self.draft.pins.is_empty() && self.draft.symbol.is_none() {
            self.preview = Preview::default();
            return;
        }
        let mut shown = self.draft.clone();
        if !cw_parts::draft::is_name(&shown.name) {
            shown.name = "part_".into();
        }
        let Pick::Draft { letters, .. } = Pick::of_draft(&shown) else { return };
        let preview = Preview::of(&letters, &shown.name, &shown.code());
        if preview.code != self.preview.code {
            self.preview = preview;
        }
    }

    pub fn pick(&self) -> Pick {
        Pick::of_draft(&self.draft)
    }
}

/// Parts being brought in.
#[derive(Debug, Default)]
pub struct Import {
    pub address: String,
    /// Whether they are for all of the user's projects.
    pub mine: bool,
    pub problem: Option<String>,
    pub job: Option<Job<Result<Imported, String>>>,
    pub picker: Option<Job<Option<Vec<PathBuf>>>>,
}

#[derive(Debug, Default)]
pub struct Shelf {
    pub catalogue: Option<Arc<Catalogue>>,
    reading: Option<Job<Arc<Catalogue>>>,
    pub filter: Filter,
    /// What `found` is the answer to.
    asked: Option<(Filter, u64)>,
    /// Places in the catalogue's entries.
    pub found: Vec<usize>,
    pub groups: Vec<Group>,
    pub picked: Option<Picked>,
    /// Whether the picked one has a dialog.
    pub large: bool,
    /// Whether the search field asks for the keyboard.
    pub focus: bool,
    /// Whether the parts on sale are shown, and what is looked for there.
    pub online: bool,
    pub wish: String,
    pub offers: Option<Vec<Offer>>,
    pub trouble: Option<String>,
    search: Option<Job<Result<Vec<Offer>, String>>>,
    sheet: Option<Job<Option<String>>>,
    /// Whether the licence of EasyEDA is accepted: the settings have it.
    pub easyeda: bool,
    /// Whether that licence is being shown, for the picked part.
    pub licence: bool,
    drawing: Option<Job<(u64, Result<Fetched, String>)>>,
    /// Why the last drawing was not fetched.
    pub undrawn: Option<String>,
    /// The address of a data sheet to open.
    pub open: Option<String>,
    /// A part, by its id in the libraries, whose data sheet is to be fetched
    /// and read for rules.
    pub learn: Option<(String, Source)>,
    /// Whether one is being read.
    pub learning: bool,
    pub making: Option<Making>,
    pub import: Option<Import>,
    /// What the user may be downloading from another site.
    pub watch: Option<Watch>,
    looked: Option<Instant>,
    /// Downloads with parts that have come, to be imported or not.
    pub arrived: Vec<PathBuf>,
}

impl Shelf {
    /// Looks for `words` on another site: gives the page for the browser, and
    /// from now on waits for what is downloaded there.
    pub fn elsewhere(&mut self, site: &Site, words: &str) -> String {
        self.watch = sites::downloads().map(Watch::new);
        self.looked = None;
        site.page(words)
    }

    /// Looks at the downloads, once a second.
    fn receive(&mut self) {
        let Some(watch) = &mut self.watch else { return };
        if self.looked.is_some_and(|looked| looked.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.looked = Some(Instant::now());
        let arrived = watch.look();
        if watch.over() {
            self.watch = None;
        }
        self.arrived.extend(arrived);
    }

    /// Imports the downloads that have come.
    pub fn accept(&mut self, workbench: &Workbench) {
        let paths = std::mem::take(&mut self.arrived);
        // What was gone for is here.
        self.watch = None;
        self.bring(paths, workbench);
    }

    /// Takes in what the other threads have done. Returns whether some are
    /// still at it.
    pub fn poll(&mut self, workbench: &mut Workbench) -> bool {
        if let Some(read) = done(&mut self.reading) {
            self.catalogue = Some(read);
        }
        let current = self.catalogue.as_ref().map(|catalogue| catalogue.generation);
        if self.reading.is_none() && current != Some(installed::generation()) {
            self.reading = Some(Job::start(Catalogue::current));
        }
        if let Some(answer) = done(&mut self.search) {
            match answer {
                Ok(offers) => self.offers = Some(offers),
                Err(error) => self.trouble = Some(error),
            }
        }
        if let Some(address) = done(&mut self.sheet) {
            match address {
                Some(address) => self.open = Some(address),
                None => workbench.message = Some("There is no data sheet for this one".into()),
            }
        }
        self.receive();
        if let Some((lcsc, fetched)) = done(&mut self.drawing) {
            match fetched {
                Ok(fetched) => self.drawn(lcsc, fetched, workbench),
                Err(error) => self.undrawn = Some(error),
            }
        }
        let mut brought = None;
        if let Some(import) = &mut self.import {
            if let Some(Some(paths)) = done(&mut import.picker) {
                let into = folder(workbench, import.mine);
                import.problem = None;
                import.job = Some(Job::start(move || cw_parts::import::import(&paths, &into)));
            }
            match done(&mut import.job) {
                Some(Ok(done)) => brought = Some((done, import.mine)),
                Some(Err(error)) => import.problem = Some(error),
                None => {}
            }
        }
        if let Some((done, mine)) = brought {
            self.import = None;
            workbench.message = Some(format!("Imported {}", done.told()));
            // What it brought is what the user wants to see.
            self.online = false;
            let sort = if done.parts.is_empty() { Sort::Footprint } else { Sort::Part };
            let origin = Some(if mine { Origin::User } else { Origin::Project });
            self.filter = Filter { sort, origin, ..Filter::default() };
            let catalogue = Catalogue::current();
            let first = done.parts.first().or(done.footprints.first());
            if let Some(entry) = first.and_then(|id| catalogue.get(sort, id)) {
                self.picked = Some(Picked::entry(&catalogue, entry));
            }
            self.catalogue = Some(catalogue);
            // The code may have waited for it.
            workbench.refresh();
        }
        self.look();
        let importing = |import: &Import| import.job.is_some() || import.picker.is_some();
        self.reading.is_some()
            || self.search.is_some()
            || self.sheet.is_some()
            || self.drawing.is_some()
            || self.import.as_ref().is_some_and(importing)
    }

    /// Searches, when something else is looked for than before.
    pub fn look(&mut self) {
        let Some(catalogue) = &self.catalogue else { return };
        let ask = (self.filter.clone(), catalogue.generation);
        if self.asked.as_ref() != Some(&ask) {
            self.found = catalogue.find(&self.filter);
            self.groups = catalogue.groups(self.filter.sort);
            self.asked = Some(ask);
        }
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    pub fn finding_sheet(&self) -> bool {
        self.sheet.is_some()
    }

    pub fn show(&mut self, index: usize) {
        if let Some(catalogue) = &self.catalogue
            && let Some(entry) = catalogue.entries.get(index)
            && self.picked.as_ref().is_none_or(|picked| picked.id() != entry.id)
        {
            self.picked = Some(Picked::entry(catalogue, entry));
        }
    }

    pub fn show_offer(&mut self, offer: &Offer) {
        let catalogue = self.catalogue.clone().unwrap_or_else(Catalogue::current);
        self.undrawn = None;
        self.picked = Some(Picked::offer(&catalogue, offer));
    }

    /// The place of the picked one in the list.
    pub fn row(&self) -> Option<usize> {
        let id = self.picked.as_ref()?.id();
        let entries = &self.catalogue.as_ref()?.entries;
        self.found.iter().position(|index| entries[*index].id == id)
    }

    /// Asks the sellers for what is wished.
    pub fn ask_sellers(&mut self) {
        let wish = self.wish.trim().to_string();
        if wish.is_empty() {
            return;
        }
        self.trouble = None;
        self.search = Some(Job::start(move || online::search(&wish)));
    }

    pub fn find_sheet(&mut self, offer: &Offer) {
        let offer = offer.clone();
        self.sheet = Some(Job::start(move || online::datasheet(&offer)));
    }

    pub fn drawing(&self) -> bool {
        self.drawing.is_some()
    }

    /// Fetches the drawings of EasyEDA for the picked part on sale, into the
    /// project; asks for the licence first where that is not accepted.
    pub fn draw(&mut self, workbench: &Workbench) {
        let Some(Picked { subject: Subject::Offer { offer, .. }, .. }) = &self.picked else { return };
        if !self.easyeda {
            self.licence = true;
            return;
        }
        let (lcsc, into) = (offer.lcsc, folder(workbench, false));
        self.undrawn = None;
        self.drawing = Some(Job::start(move || (lcsc, easyeda::fetch(true, lcsc, &into))));
    }

    /// Gives the part on sale the drawings that were fetched for it.
    pub fn drawn(&mut self, lcsc: u64, fetched: Fetched, workbench: &Workbench) {
        if let Some(picked) = &mut self.picked
            && let Subject::Offer { offer, draft } = &mut picked.subject
            && offer.lcsc == lcsc
        {
            // The project may have it with another drawing, which stays.
            if workbench.has_kind(&draft.name) {
                draft.name += "_easyeda";
            }
            draft.symbol = Some(fetched.symbol);
            draft.pins.clear();
            draft.footprint = fetched.footprint.clone();
            picked.footprint = fetched.footprint;
            picked.look();
        }
    }

    /// Imports files that were dropped on the window.
    pub fn bring(&mut self, paths: Vec<PathBuf>, workbench: &Workbench) {
        let into = folder(workbench, false);
        let job = Some(Job::start(move || cw_parts::import::import(&paths, &into)));
        self.import = Some(Import { job, ..Import::default() });
    }

    /// Downloads and imports what the address field names.
    pub fn download(&mut self, workbench: &Workbench) {
        let Some(import) = &mut self.import else { return };
        let into = folder(workbench, import.mine);
        let address = import.address.clone();
        import.problem = None;
        import.job = Some(Job::start(move || {
            let (name, bytes) = online::download(&address)?;
            cw_parts::import::import_bytes(&name, bytes, &into)
        }));
    }

    /// Puts a part in the code. One that still lacks something gets its
    /// dialog.
    pub fn put(&mut self, pick: Pick, workbench: &mut Workbench) -> bool {
        let result = match pick {
            Pick::Value { letters, value } => workbench.add_part(&letters, &value),
            Pick::Draft { letters, draft } => {
                let nameless = draft.symbol.is_none() && draft.pins.iter().all(|pin| pin.name.is_empty());
                let known = workbench.has_kind(&draft.name);
                if !known && (nameless || draft.problem().is_some()) {
                    self.large = false;
                    self.making = Some(Making::new(draft));
                    return false;
                }
                let defined = if known { Ok(()) } else { workbench.add_kind(&draft.name, &draft.code()) };
                defined.and_then(|()| workbench.add_part(&letters, &draft.name))
            }
        };
        let put = result.is_ok();
        if let Err(problem) = result {
            workbench.message = Some(problem);
        }
        put
    }
}

/// Where imported parts are kept.
fn folder(workbench: &Workbench, mine: bool) -> PathBuf {
    match mine {
        true => installed::user_folder(),
        false => workbench.root.join(installed::PROJECT_FOLDER),
    }
}

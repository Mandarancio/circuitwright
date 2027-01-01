//! What is done with a project of circuit code: finding it, checking it,
//! simulating it and making files of it.
//!
//! The application and the command line both do it by this crate, so that
//! they cannot come to different answers. Nothing here draws or prints.

/// The programs become the process of ngspice by an argument of their own:
/// each asks for it before anything else.
pub use cw_cosim::worker;

pub mod behaviours;
pub mod bench;
pub mod firmware;
pub mod carried;
pub mod checks;
pub mod datasheet;
pub mod debug;
pub mod draft;
pub mod edit;
pub mod reuse;
pub mod export;
pub mod find;
pub mod import;
pub mod install;
pub mod kicad;
pub mod live;
pub mod model;
pub mod program;
pub mod reference;
pub mod routes;
pub mod rules;
pub mod settings;
pub mod shape;
pub mod sim;
mod stm32;
pub mod timing;
pub mod toolchain;
pub mod trial;

pub use carried::Carried;
pub use settings::Settings;

use std::path::{Path, PathBuf};

use cw_doc::Lowered;
use cw_lang::project::{self, ProjectFiles};
use cw_lang::{Diagnostic, LineMap, Span};

/// The narrowest track and the smallest pad a common board house makes, in
/// millimetres.
const MIN_TRACK: f64 = 0.1;
const MIN_PAD: f64 = 0.15;

/// A project as it is on disk, with its board routed.
#[derive(Debug)]
pub struct Design {
    pub files: ProjectFiles,
    /// What the code makes; `None` when it has errors.
    pub lowered: Option<Lowered>,
    pub problems: Vec<Diagnostic>,
}

impl Design {
    /// Reads the project that begins with the file `entry`.
    pub fn open(entry: &Path) -> Self {
        let mut design = Self::open_unrouted(entry);
        if let Some(lowered) = &mut design.lowered {
            // Routing adds to the warnings, which are told already.
            let told = lowered.warnings.len();
            routed(lowered, entry);
            design.problems.extend(lowered.warnings.iter().skip(told).cloned());
        }
        design
    }

    /// [`Design::open`] without the board's tracks, which take time.
    pub fn open_unrouted(entry: &Path) -> Self {
        let root = entry.parent().unwrap_or(Path::new("."));
        cw_kicad::installed::use_project(root);
        let files = project::resolve_with(entry, root, &|_| None);
        let (lowered, mut problems) = cw_doc::lower_project(&files);
        problems.extend(lowered.iter().flat_map(firmware::problems));
        Self { files, lowered, problems }
    }

    /// The file, the line and the column of a span, both from 1.
    pub fn place(&self, span: Span) -> (PathBuf, usize, usize) {
        let file = span.file as usize;
        let text = self.files.texts.get(file).map_or("", String::as_str);
        let (line, column) = LineMap::new(text).line_col(span.start);
        (self.files.files.get(file).cloned().unwrap_or_default(), line, column)
    }
}

/// Routes the board of the project that begins with `entry`, or takes the
/// tracks that are kept there.
fn routed(lowered: &mut Lowered, entry: &Path) {
    let Some(board) = &mut lowered.board else { return };
    let (never, file) = (std::sync::atomic::AtomicBool::new(false), routes::file(entry));
    let plan = &lowered.routing.plan;
    let Some((routed, _)) = routes::route(board, plan, None, Some(&file), &never) else { return };
    lowered.warnings.extend(lowered.routing.warnings(board, &routed));
    routed.apply(board);
}

/// The design rules a board breaks, in words.
pub fn violations(board: &cw_pcb::Board) -> Vec<String> {
    let checks = cw_pcb::run_drc(board, MIN_TRACK, MIN_PAD).into_iter();
    checks.flat_map(|check| check.violations).map(|violation| violation.to_string()).collect()
}

//! The board's 3D model: built by KiCad, off the UI thread, whenever the
//! board has changed and somebody is looking.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use elec_view3d::Model;

/// What a model is built from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A `.kicad_pcb` file, exported as it is.
    File(PathBuf),
    /// A board lowered from the DSL. The DSL states no outline, so the
    /// model gets a rectangle around the parts.
    Board(Box<elec_pcb::Board>),
}

/// How long the board has to stay as it is before it is built, so that a
/// burst of typing is one build.
const SETTLE: Duration = Duration::from_millis(350);

/// The model every 3D view shows, and how it is kept up to date.
#[derive(Debug, Default)]
pub struct View3d {
    /// The model, once there is one.
    model: Option<Arc<Model>>,
    /// The model as a `.glb`, for exporting.
    glb: Option<Vec<u8>>,
    /// The build under way.
    job: Option<Receiver<Result<Vec<u8>, String>>>,
    /// When the board last changed, if it has not been built since.
    changed: Option<Instant>,
    /// Why the last build or file gave no model.
    error: Option<String>,
    /// The file shown in place of the board.
    file: Option<String>,
}

impl View3d {
    /// Notes that the board is no longer the one the model shows.
    pub fn board_changed(&mut self) {
        self.changed = Some(Instant::now());
        self.file = None;
    }

    /// Whether the board has changed since it was last built.
    pub fn wanted(&self) -> bool {
        self.changed.is_some()
    }

    /// Takes the model as it is for up to date.
    pub fn settle(&mut self) {
        self.changed = None;
    }

    /// Keeps the model up to date; called every frame a 3D view is on
    /// screen. `source` is the board as it is now. Returns how soon to call
    /// again, when something is still to come.
    pub fn update(&mut self, source: impl FnOnce() -> Option<Source>) -> Option<Duration> {
        if self.poll() {
            return Some(Duration::from_millis(50));
        }
        let waited = self.changed?.elapsed();
        if waited < SETTLE {
            return Some(SETTLE - waited);
        }
        self.changed = None;
        match source() {
            Some(source) => {
                self.build(source);
                Some(Duration::from_millis(50))
            }
            None => {
                self.model = None;
                self.glb = None;
                self.error = None;
                None
            }
        }
    }

    /// Starts building the model of `source` in the background.
    fn build(&mut self, source: Source) {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            // The window may be gone by now.
            let _ = sender.send(export(&source, &std::env::temp_dir()));
        });
        self.job = Some(receiver);
    }

    /// Takes the result of a finished build. Returns whether one is still
    /// under way.
    fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => Err("the 3D build stopped unexpectedly".into()),
        };
        self.job = None;
        // A file opened in the meantime is what the user wants to see.
        if self.file.is_none() {
            match result {
                Ok(glb) => self.load(glb),
                Err(error) => self.error = Some(error),
            }
        }
        false
    }

    /// Shows the model in `glb`; a bad one keeps the model already shown.
    fn load(&mut self, glb: Vec<u8>) {
        match Model::from_glb(&glb) {
            Ok(model) => {
                self.model = Some(Arc::new(model));
                self.glb = Some(glb);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    /// Shows a `.glb` file until the board changes.
    pub fn load_file(&mut self, glb: Vec<u8>, name: String) {
        self.load(glb);
        if self.error.is_none() {
            self.changed = None;
            self.file = Some(name);
        }
    }

    pub fn model(&self) -> Option<&Arc<Model>> {
        self.model.as_ref()
    }

    /// The model as a `.glb`, once there is one.
    pub fn glb(&self) -> Option<&[u8]> {
        self.glb.as_deref()
    }

    /// Whether a build is under way or about to be.
    pub fn updating(&self) -> bool {
        self.job.is_some() || self.changed.is_some()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The name of the file shown in place of the board.
    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }
}

/// Builds the `.glb` of `source`, with `scratch` for temporary files.
fn export(source: &Source, scratch: &Path) -> Result<Vec<u8>, String> {
    let board = match source {
        Source::File(path) => {
            return elec_kicad::glb::export_glb(path).map_err(|error| error.to_string());
        }
        Source::Board(board) => board,
    };
    let bounds = crate::pcb::board_bounds(board);
    if bounds.is_empty() {
        return Err("The board has no parts placed yet.".into());
    }
    let text = elec_pcb::write_board_outlined(
        board,
        [
            bounds.min.x.0 - crate::pcb::BODY_MARGIN,
            bounds.min.y.0 - crate::pcb::BODY_MARGIN,
        ],
        [
            bounds.max.x.0 + crate::pcb::BODY_MARGIN,
            bounds.max.y.0 + crate::pcb::BODY_MARGIN,
        ],
    );
    // A directory of its own: KiCad leaves files next to a board it reads.
    let dir = scratch.join(format!("elecagent-3d-{}", uuid::Uuid::new_v4()));
    let path = dir.join("board.kicad_pcb");
    let glb = std::fs::create_dir(&dir)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|error| format!("cannot write the board: {error}"))
        .and_then(|()| elec_kicad::glb::export_glb(&path).map_err(|error| error.to_string()));
    let _ = std::fs::remove_dir_all(&dir);
    glb
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: &str = include_str!("../../elec-kicad/fixtures/demo_board.kicad_pcb");

    /// Calls `update` until it has nothing more to do.
    fn finish(view: &mut View3d, source: Option<Source>) {
        let start = Instant::now();
        while let Some(wait) = view.update(|| source.clone()) {
            assert!(start.elapsed().as_secs() < 60, "the build never finished");
            std::thread::sleep(wait);
        }
    }

    #[test]
    fn a_failed_build_says_why_and_is_not_tried_again() {
        let mut view = View3d::default();
        view.board_changed();
        finish(&mut view, Some(Source::File("/nonexistent/x.kicad_pcb".into())));
        assert!(view.error().unwrap().contains("kicad-cli"), "{:?}", view.error());
        assert!(!view.updating());
        assert!(view.update(|| panic!("nothing has changed")).is_none());
    }

    #[test]
    fn nothing_is_built_while_the_board_is_still_changing() {
        let mut view = View3d::default();
        view.board_changed();
        assert!(view.update(|| panic!("too soon")).is_some());
        assert!(view.updating());
    }

    #[test]
    fn a_changed_board_is_built_with_an_outline_around_its_parts() {
        if std::process::Command::new("kicad-cli").arg("version").output().is_err() {
            return;
        }
        let mut view = View3d::default();
        view.board_changed();
        let board = elec_pcb::load(DEMO).unwrap();
        finish(&mut view, Some(Source::Board(Box::new(board))));
        assert_eq!(view.error(), None);
        assert!(view.glb().is_some());
        // The parts are 10 mm or more apart: the body spans them, and is a
        // board's 1.6 mm thick rather than a film.
        let model = Arc::clone(view.model().expect("a model"));
        let (min, max) = model.bounds().unwrap();
        let size = max - min;
        assert!(size.x > 10.0 && size.x < 60.0, "{size}");
        assert!(size.y > 1.5 && size.y < 5.0, "{size}");

        // The old model stays until the new one is there.
        view.board_changed();
        assert!(view.updating() && view.model().is_some());
        // And a board that is gone takes its model along.
        finish(&mut view, None);
        assert!(view.model().is_none());
    }

    #[test]
    fn a_bad_glb_is_reported() {
        let mut view = View3d::default();
        view.load_file(b"nope".to_vec(), "x.glb".into());
        assert!(view.error().unwrap().contains("invalid glb"));
        assert!(view.glb().is_none() && view.file().is_none());
    }

    #[test]
    fn a_build_leaves_no_files_behind() {
        let scratch = std::env::temp_dir().join(format!("view3d-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&scratch).unwrap();
        let source = Source::Board(Box::new(elec_pcb::load(DEMO).unwrap()));
        // KiCad writes a .kicad_prl next to the board it reads.
        let _ = export(&source, &scratch);
        let left: Vec<_> = std::fs::read_dir(&scratch).unwrap().flatten().collect();
        std::fs::remove_dir_all(&scratch).unwrap();
        assert!(left.is_empty(), "{left:?}");
    }

    /// KiCad is the judge of where a turned footprint's pads are, and which
    /// way they point.
    #[test]
    fn the_board_model_places_a_turned_pad_where_kicad_does() {
        if std::process::Command::new("kicad-cli").arg("version").output().is_err() {
            return;
        }
        let mut board = elec_pcb::load(DEMO).unwrap();
        board.segments.clear();
        board.vias.clear();
        board.footprints.truncate(1);
        let footprint = &mut board.footprints[0];
        footprint.reference = String::new();
        footprint.at = [100.0, 100.0];
        footprint.rotation = 90.0;
        footprint.pads.truncate(1);
        let pad = &mut footprint.pads[0];
        pad.at = [5.0, 1.0];
        pad.size = [3.0, 1.0];
        pad.rotation = 90.0;
        let centre = footprint.pad_centre(&footprint.pads[0]);

        let glb = export(&Source::Board(Box::new(board)), &std::env::temp_dir()).unwrap();
        let model = Model::from_glb(&glb).unwrap();
        // The pad is the only thing above the board's top face, y up and
        // the board's y along z. The origin is the outline's centre, which
        // is the pad's too: it is the only thing on the board.
        let top = model.bounds().unwrap().1.y;
        let pad: Vec<_> = model
            .triangles
            .iter()
            .flat_map(|t| t.corners)
            .filter(|c| (c.y - top).abs() < 1e-3)
            .collect();
        let span = |axis: fn(&glam::Vec3) -> f32| {
            let (lo, hi) = pad.iter().map(axis).fold((f32::MAX, f32::MIN), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
            (hi - lo, (hi + lo) / 2.0)
        };
        let ((width, x), (height, z)) = (span(|c| c.x), span(|c| c.z));
        assert!((width - 1.0).abs() < 0.05 && (height - 3.0).abs() < 0.05, "{width} x {height}");
        assert!((f64::from(x) - centre[0]).abs() < 0.05, "x {x} against {centre:?}");
        assert!((f64::from(z) - centre[1]).abs() < 0.05, "y {z} against {centre:?}");
    }
}

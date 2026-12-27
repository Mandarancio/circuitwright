//! The autorouter beside the window: it goes on while the user does, and
//! routes only what an edit has changed.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use cw_doc::Routing;
use cw_lang::Diagnostic;
use cw_pcb::{Board, Memory, Routed};

use crate::workbench::same_board;

/// The board of the code, and its tracks once there are any.
#[derive(Debug, Default)]
pub struct Router {
    /// What is routed: the board without tracks, and what to do.
    wanted: Option<(Board, Routing)>,
    done: Option<Routed>,
    /// The last board that was routed to the end.
    before: Option<Arc<Memory>>,
    /// Where the project keeps its tracks.
    file: Option<PathBuf>,
    job: Option<Job>,
}

#[derive(Debug)]
struct Job {
    result: Receiver<Option<(Routed, Memory)>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Router {
    /// Routes `board`, in place of any other. A board that is routed
    /// already, or being so, is not begun anew.
    /// `file` is where the project keeps its tracks.
    pub fn start(&mut self, board: Board, routing: Routing, file: Option<PathBuf>) {
        if self.file != file {
            // Another project.
            self.before = None;
            self.file = file;
        }
        let known = self.wanted.as_ref().is_some_and(|(old, before)| {
            before.plan == routing.plan && same_board(old, &board)
        });
        // The code may have moved, and with it where warnings go.
        self.wanted = Some((board.clone(), routing.clone()));
        if known && (self.done.is_some() || self.job.is_some()) {
            return;
        }
        self.search(self.before.clone());
    }

    /// Routes all of the board anew, for the ways that nets make for each
    /// other when none of them is there yet.
    pub fn anew(&mut self) {
        self.search(Some(Arc::default()));
    }

    fn search(&mut self, before: Option<Arc<Memory>>) {
        let Some((board, routing)) = self.wanted.clone() else { return };
        self.done = None;
        let file = self.file.clone();
        let (sender, result) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job { result, stop: stop.clone() });
        std::thread::spawn(move || {
            let (plan, before) = (&routing.plan, before.as_deref());
            let routed = cw_build::routes::route(&board, plan, before, file.as_deref(), &stop);
            // Nobody waits for it any more when it was stopped.
            let _ = sender.send(routed);
        });
    }

    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    /// The board without its tracks.
    pub fn unrouted(&self) -> Option<&Board> {
        self.wanted.as_ref().map(|wanted| &wanted.0)
    }

    /// The routed board and what there is to tell about it, when it is done
    /// within `patience`.
    pub fn wait(&mut self, patience: Duration) -> Option<(Board, Vec<Diagnostic>)> {
        use std::sync::mpsc::RecvTimeoutError;
        if let Some(job) = &self.job {
            match job.result.recv_timeout(patience) {
                Ok(Some((routed, memory))) => {
                    self.done = Some(routed);
                    self.before = Some(Arc::new(memory));
                }
                Ok(None) => {}
                Err(RecvTimeoutError::Timeout) => return None,
                // The router broke down: the board stays without tracks.
                Err(RecvTimeoutError::Disconnected) => self.done = Some(Routed::default()),
            }
            self.job = None;
        }
        let ((board, routing), routed) = (self.wanted.as_ref()?, self.done.as_ref()?);
        let warnings = routing.warnings(board, routed);
        let mut board = board.clone();
        routed.apply(&mut board);
        Some((board, warnings))
    }
}

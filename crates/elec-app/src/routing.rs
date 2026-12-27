//! The autorouter beside the window: it goes on while the user does.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use elec_doc::Routing;
use elec_lang::Diagnostic;
use elec_pcb::{Board, Routed};

use crate::workbench::same_board;

/// The board of the code, and its tracks once there are any.
#[derive(Debug, Default)]
pub struct Router {
    /// What is routed: the board without tracks, and what to do.
    wanted: Option<(Board, Routing)>,
    done: Option<Routed>,
    job: Option<Job>,
}

#[derive(Debug)]
struct Job {
    result: Receiver<Option<Routed>>,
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
    pub fn start(&mut self, board: Board, routing: Routing) {
        let known = self.wanted.as_ref().is_some_and(|(old, before)| {
            before.plan == routing.plan && same_board(old, &board)
        });
        // The code may have moved, and with it where warnings go.
        self.wanted = Some((board.clone(), routing.clone()));
        if known && (self.done.is_some() || self.job.is_some()) {
            return;
        }
        self.done = None;
        let (sender, result) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job { result, stop: stop.clone() });
        std::thread::spawn(move || {
            let routed = elec_pcb::route(&board, &routing.plan, &stop);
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
                Ok(routed) => self.done = routed,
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

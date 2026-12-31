//! KiCad's checks beside the window, for the Problems view.

use std::path::Path;
use std::time::Instant;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use cw_build::Carried;
use cw_build::checks::{self, Report};
use cw_doc::Lowered;

use crate::workbench::Source;

type Said = Result<Report, String>;

/// The last run, and one that is under way.
#[derive(Debug, Default)]
pub struct KicadChecks {
    /// The run under way, and when it began.
    job: Option<(Receiver<Said>, Instant)>,
    /// Whether a run is to begin once the board is routed.
    pub waiting: bool,
    /// The code that the run is of.
    of: Vec<Source>,
    pub said: Option<Said>,
}

impl KicadChecks {
    /// Has KiCad check the design, whose code is `sources`, and calls `wake`
    /// when it is done.
    pub fn start(&mut self, lowered: Lowered, entry: &Path, sources: &[Source], wake: impl FnOnce() + Send + 'static) {
        (self.of, self.said) = (sources.to_vec(), None);
        let (sender, receiver) = channel();
        self.job = Some((receiver, Instant::now()));
        let (entry, sources) = (entry.to_path_buf(), sources.to_vec());
        std::thread::spawn(move || {
            let texts: Vec<&str> = sources.iter().map(|source| source.text.as_str()).collect();
            let carried = Carried::of(entry.parent().unwrap_or(Path::new(".")));
            let said = carried.and_then(|carried| checks::run(&lowered, &texts, &cw_build::find::name(&entry), &carried));
            // Nobody waits for it any more once the window is closed.
            let _ = sender.send(said);
            wake();
        });
    }

    /// Takes a report as that of the code `sources`.
    #[cfg(test)]
    pub(crate) fn found(&mut self, report: Report, sources: &[Source]) {
        (self.of, self.said) = (sources.to_vec(), Some(Ok(report)));
    }

    /// Says why there is no run of `sources`.
    pub fn refuse(&mut self, why: &str, sources: &[Source]) {
        (self.of, self.said) = (sources.to_vec(), Some(Err(why.into())));
    }

    /// For how many seconds it has been at it, if it is.
    pub fn running(&self) -> Option<u64> {
        Some(self.job.as_ref()?.1.elapsed().as_secs())
    }

    /// Takes what a run says. Returns whether one has just ended.
    pub fn poll(&mut self) -> bool {
        let Some((job, _)) = &self.job else { return false };
        self.said = match job.try_recv() {
            Ok(said) => Some(said),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Some(Err("KiCad's checks broke off".into())),
        };
        self.job = None;
        true
    }

    /// How many errors and warnings the last run found.
    pub fn counts(&self) -> Option<(usize, usize)> {
        let Some(Ok(report)) = &self.said else { return None };
        let errors = report.findings.iter().filter(|finding| finding.severity == cw_lang::Severity::Error).count();
        Some((errors, report.findings.len() - errors))
    }

    /// The last run in a few words.
    pub fn told(&self) -> Option<String> {
        let some = |count: usize, one: &str| format!("{count} {one}{}", if count == 1 { "" } else { "s" });
        Some(match (self.said.as_ref()?, self.counts()) {
            (Err(why), _) => format!("KiCad did not check it: {why}"),
            (Ok(_), Some((errors, warnings))) if errors + warnings > 0 => {
                format!("KiCad finds {} and {}", some(errors, "error"), some(warnings, "warning"))
            }
            _ => "KiCad finds nothing wrong".into(),
        })
    }

    /// Whether what it said is about the code as it is now.
    pub fn current(&self, sources: &[Source]) -> bool {
        self.of == sources
    }
}

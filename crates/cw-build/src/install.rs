//! Installs other programs, when the user has read the commands and said yes:
//! `cw_core::tools::plan` has them. There is no MCP tool for this.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cw_core::tools::Plan;

/// How many lines of what the commands say are kept.
const KEPT: usize = 400;

/// How far it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    /// The commands, and what they say.
    pub lines: Vec<String>,
    /// How it ended, once it has.
    pub done: Option<Result<(), String>>,
}

impl Progress {
    /// Takes in a piece of text. A carriage return writes over the line, as
    /// a terminal does.
    fn hear(&mut self, text: &str, open: &mut bool) {
        for c in text.chars() {
            match c {
                '\n' => *open = false,
                '\r' => {
                    if let (true, Some(last)) = (*open, self.lines.last_mut()) {
                        // Before a line feed it is only its end.
                        last.push('\r');
                    }
                }
                c => {
                    if !*open {
                        self.lines.push(String::new());
                        *open = true;
                    }
                    if let Some(last) = self.lines.last_mut() {
                        if last.ends_with('\r') {
                            last.clear();
                        }
                        last.push(c);
                    }
                }
            }
        }
        let over = self.lines.len().saturating_sub(KEPT);
        self.lines.drain(..over);
    }
}

/// Commands that run on a thread, to their end, whoever still looks.
#[derive(Debug, Clone)]
pub struct Installing(Arc<Mutex<Progress>>);

impl Installing {
    /// `changed` is called when there is something new to see.
    pub fn start(plan: Plan, changed: impl Fn() + Send + Clone + 'static) -> Installing {
        let progress = Arc::new(Mutex::new(Progress::default()));
        let installing = Installing(progress);
        let own = installing.clone();
        std::thread::spawn(move || {
            let mut done = Ok(());
            for (step, line) in plan.steps.iter().zip(plan.lines()) {
                own.state().lines.push(format!("> {line}"));
                changed();
                done = own.step(step, &changed);
                if done.is_err() {
                    break;
                }
            }
            own.state().done = Some(done);
            changed();
        });
        installing
    }

    pub fn state(&self) -> MutexGuard<'_, Progress> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn runs(&self) -> bool {
        self.state().done.is_none()
    }

    fn step(&self, words: &[String], changed: &(impl Fn() + Send + Clone + 'static)) -> Result<(), String> {
        let Some((program, arguments)) = words.split_first() else { return Ok(()) };
        let mut child = Command::new(program)
            .args(arguments)
            // Nobody is there to answer.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("DEBIAN_FRONTEND", "noninteractive")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot run {program}: {error}"))?;
        let pipes: [Option<Box<dyn Read + Send>>; 2] =
            [child.stdout.take().map(|pipe| Box::new(pipe) as _), child.stderr.take().map(|pipe| Box::new(pipe) as _)];
        let listeners = pipes.into_iter().flatten().map(|mut pipe| {
            let (own, changed) = (self.clone(), changed.clone());
            std::thread::spawn(move || {
                let (mut bytes, mut open) = ([0; 4096], false);
                while let Ok(count @ 1..) = pipe.read(&mut bytes) {
                    own.state().hear(&String::from_utf8_lossy(&bytes[..count]), &mut open);
                    changed();
                }
            })
        });
        let listeners: Vec<_> = listeners.collect();
        let status = child.wait().map_err(|error| format!("{program}: {error}"))?;
        for listener in listeners {
            let _ = listener.join();
        }
        match status.code() {
            Some(0) => Ok(()),
            // So says pkexec of a dialog that was closed, or that it could not show.
            Some(126 | 127) if program == "pkexec" => {
                Err("the system did not give the rights for it: no password, or nothing here that asks for one. Run the command in a terminal, with sudo in place of pkexec".into())
            }
            Some(code) => Err(format!("{program} failed with the number {code}: see what it says")),
            None => Err(format!("{program} was stopped")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_written_over_as_in_a_terminal() {
        let (mut progress, mut open) = (Progress::default(), false);
        for text in ["one\r\ntwo 10%\rtwo", " 50%\rtwo 100%\n\nthree"] {
            progress.hear(text, &mut open);
        }
        let lines: Vec<&str> = progress.lines.iter().map(|line| line.trim_end()).collect();
        assert_eq!(lines, ["one", "two 100%", "three"]);
    }

    #[cfg(unix)]
    #[test]
    fn steps_run_until_one_fails() {
        let step = |words: &[&str]| words.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        let steps = vec![step(&["sh", "-c", "echo a; echo b >&2"]), step(&["sh", "-c", "exit 3"]), step(&["sh", "-c", "echo never"])];
        let installing = Installing::start(Plan { steps, by_hand: vec![] }, || {});
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while installing.runs() {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let state = installing.state();
        assert!(state.lines.contains(&"a".into()) && state.lines.contains(&"b".into()), "{:?}", state.lines);
        assert!(!state.lines.contains(&"never".into()));
        assert!(matches!(&state.done, Some(Err(why)) if why.contains("the number 3")), "{:?}", state.done);
    }
}

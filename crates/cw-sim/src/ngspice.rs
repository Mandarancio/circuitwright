//! The ngspice batch runner: write the netlist, run `ngspice -b`, collect
//! the result.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cw_core::tools;

/// The outcome of one ngspice run.
#[derive(Debug, Clone)]
pub struct SimResult {
    /// Whether the run produced a result worth parsing.
    pub ok: bool,
    /// The process's stdout.
    pub stdout: String,
    /// The process's stderr.
    pub stderr: String,
    /// Why the run failed, when it did.
    pub error: Option<String>,
}

/// Run ngspice in batch mode over `netlist` in `workdir`.
///
/// The netlist is written as `circuit.cir` in `workdir`, where the files
/// its analyses write land too. The binary is
/// resolved from `exe` (absolute or on PATH), falling back to the usual
/// install locations. `vendor` is for models in the dialects of PSpice and
/// LTspice, in which most makers publish theirs.
pub fn run(
    netlist: &str,
    workdir: &Path,
    exe: &str,
    limit: Duration,
    vendor: bool,
) -> SimResult {
    if let Some(word) = refused(netlist) {
        return failed(&format!("a model has `{word}`, which could run a program on this computer: that is not simulated"));
    }
    if let Err(e) = std::fs::create_dir_all(workdir) {
        return failed(&format!("cannot create workdir: {e}"));
    }
    let net_path = workdir.join("circuit.cir");
    if let Err(e) = std::fs::write(&net_path, netlist) {
        return failed(&format!("cannot write netlist: {e}"));
    }

    let resolved = resolve(exe);
    let dialect: &[&str] = if vendor { &["-D", "ngbehavior=ltpsa"] } else { &[] };
    let child = Command::new(&resolved)
        .args(dialect)
        .arg("-b")
        .arg(&net_path)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return failed(&format!("ngspice not found or failed to run: {e}")),
    };
    // Both are read while it runs, or it would wait for us with a full pipe.
    let (out, err) = (all_of(child.stdout.take()), all_of(child.stderr.take()));
    let end = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(2)),
            Ok(None) => break Err(format!("ngspice was stopped after {} minutes", limit.as_secs() / 60)),
            Err(e) => break Err(format!("ngspice failed to run: {e}")),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let status = match status {
        Ok(status) => status,
        Err(why) => return SimResult { ok: false, stdout, stderr, error: Some(why) },
    };
    let ok = status.success();
    if ok {
        SimResult {
            ok: true,
            stdout,
            stderr,
            error: None,
        }
    } else {
        let mut error = format!("ngspice exited with {status}");
        if !stderr.is_empty() {
            error.push_str(&format!(": {}", stderr.trim()));
        }
        SimResult {
            ok: false,
            stdout,
            stderr,
            error: Some(error),
        }
    }
}

/// Reads all that a program says, on a thread.
fn all_of(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

fn failed(msg: &str) -> SimResult {
    SimResult {
        ok: false,
        stdout: String::new(),
        stderr: String::new(),
        error: Some(msg.to_string()),
    }
}

/// The program by its path or its name. One named with its version, such as
/// `ngspice-47`, may be here without.
fn resolve(exe: &str) -> PathBuf {
    let plain = exe.strip_prefix("ngspice-").map(|_| "ngspice");
    tools::find(exe).or_else(|| tools::find(plain?)).unwrap_or_else(|| exe.into())
}

/// What a circuit has that would let it do something on this computer. ngspice
/// runs the commands of a `.control`, of which ours is the only one, and has
/// two models that start a program or load a library. The files with models
/// come with projects, and nobody's project is to run commands here.
pub fn refused(deck: &str) -> Option<&'static str> {
    let text = deck.to_ascii_lowercase();
    if text.matches(".control").count() > 1 {
        return Some(".control");
    }
    ["d_process", "d_cosim"].into_iter().find(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_finds_ngspice_on_this_host() {
        // ngspice-47 is installed on the dev host; the resolver must find it.
        let p = resolve("ngspice");
        assert!(p.exists(), "ngspice not resolved: {p:?}");
    }

    /// A model file could bring commands along, or a model that starts a program.
    #[test]
    fn a_circuit_runs_no_commands() {
        let dir = std::env::temp_dir().join(format!("cw-sim-guard-{}", std::process::id()));
        let ours = ".control\nop\n.endc\n.end\n";
        for bad in [".CONTROL\nshell true\n.endc\n", ".model p d_process (process_file=\"/bin/true\")\n", ".model p D_Cosim (simulation=\"./a.so\")\n"] {
            let result = run(&format!("* test\n{bad}{ours}"), &dir, "ngspice", Duration::from_secs(5), false);
            assert!(!result.ok && result.error.as_ref().is_some_and(|why| why.contains("could run a program")), "{result:?}");
            assert!(!dir.exists());
        }
        assert_eq!(refused(&format!("* test\nV1 a 0 1\n{ours}")), None);
    }

    /// One that takes too long is stopped, and has said all until then.
    #[test]
    fn a_run_has_an_end() {
        if tools::find("ngspice").is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cw-sim-limit-{}", std::process::id()));
        let deck = "* test\nV1 a 0 sin(0 1 1e6)\nR1 a 0 1\n.control\ntran 1n 100\n.endc\n.end\n";
        let start = Instant::now();
        let result = run(deck, &dir, "ngspice", Duration::from_millis(600), false);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(result.error.is_some_and(|why| why.contains("was stopped")) && start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn missing_exe_reports_failure() {
        let dir = std::env::temp_dir().join("cw-sim-test-missing");
        let _ = std::fs::remove_dir_all(&dir);
        let result = run("* test\n.end\n", &dir, "definitely-not-ngspice-xyz", Duration::from_secs(5), false);
        assert!(!result.ok);
        assert!(result.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
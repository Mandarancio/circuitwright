//! The ngspice batch runner: write the netlist, run `ngspice -b`, collect
//! the result.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The outcome of one ngspice run.
#[derive(Debug, Clone)]
pub struct SimResult {
    /// Whether the run produced a result worth parsing.
    pub ok: bool,
    /// The process's stdout.
    pub stdout: String,
    /// The process's stderr.
    pub stderr: String,
    /// The `.raw` file the run wrote, when it wrote one.
    pub raw: Option<PathBuf>,
    /// Why the run failed, when it did.
    pub error: Option<String>,
}

/// Run ngspice in batch mode over `netlist` in `workdir`.
///
/// The netlist is written as `circuit.cir` in `workdir`; ngspice writes
/// `circuit.raw` next to it when an analysis produced data. The binary is
/// resolved from `exe` (absolute or on PATH), falling back to the usual
/// install locations.
pub fn run(netlist: &str, workdir: &Path, exe: &str, _timeout_secs: u64) -> SimResult {
    if let Err(e) = std::fs::create_dir_all(workdir) {
        return failed(&format!("cannot create workdir: {e}"));
    }
    let net_path = workdir.join("circuit.cir");
    if let Err(e) = std::fs::write(&net_path, netlist) {
        return failed(&format!("cannot write netlist: {e}"));
    }

    let resolved = resolve(exe);
    let output = Command::new(&resolved)
        .arg("-b")
        .arg(&net_path)
        .current_dir(workdir)
        .output();
    let output = match output {
        Ok(o) => o,
        Err(e) => return failed(&format!("ngspice not found or failed to run: {e}")),
    };

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let raw = workdir.join("circuit.raw");
    // An `op` analysis writes no raw file — its data lands on stdout — so a
    // clean exit is the success condition; the raw is optional.
    let ok = output.status.success();
    if ok {
        SimResult {
            ok: true,
            stdout,
            stderr,
            raw: if raw.exists() { Some(raw) } else { None },
            error: None,
        }
    } else {
        let mut error = format!("ngspice exited with {}", output.status);
        if !stderr.is_empty() {
            error.push_str(&format!(": {}", stderr.trim()));
        }
        SimResult {
            ok: false,
            stdout,
            stderr,
            raw: if raw.exists() { Some(raw) } else { None },
            error: Some(error),
        }
    }
}

fn failed(msg: &str) -> SimResult {
    SimResult {
        ok: false,
        stdout: String::new(),
        stderr: String::new(),
        raw: None,
        error: Some(msg.to_string()),
    }
}

/// Resolve the ngspice executable: absolute path, PATH, or common
/// locations. A versioned name like `ngspice-47` falls back to the
/// unversioned `ngspice`, so the default works on hosts that ship only
/// the plain binary.
fn resolve(exe: &str) -> PathBuf {
    let direct = Path::new(exe);
    if direct.is_absolute() && direct.exists() {
        return direct.to_path_buf();
    }
    let mut candidates: Vec<String> = vec![exe.to_string()];
    // `ngspice-47` -> `ngspice`: keep trying the unversioned name.
    if exe.strip_prefix("ngspice-").is_some() {
        candidates.push("ngspice".to_string());
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in path.split(':') {
            for name in &candidates {
                let candidate = Path::new(dir).join(name);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    for dir in ["/usr/local/bin", "/usr/bin", "~/.local/bin"] {
        for name in &candidates {
            let candidate = Path::new(dir).join(name);
            if candidate.exists() {
                return candidate;
            }
        }
    }
    PathBuf::from(exe)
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

    #[test]
    fn missing_exe_reports_failure() {
        let dir = std::env::temp_dir().join("elec-sim-test-missing");
        let _ = std::fs::remove_dir_all(&dir);
        let result = run("* test\n.end\n", &dir, "definitely-not-ngspice-xyz", 5);
        assert!(!result.ok);
        assert!(result.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
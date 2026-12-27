//! `circuitwright-cli fmt`: the layout of `.ecl` files.

use std::path::{Path, PathBuf};

use cw_lang::format::format;
use serde_json::{Value, json};

use crate::error::CliError;

/// Lays out `files`, or with `check` fails when one of them is not. All are
/// read before any is written.
pub fn fmt(cwd: &Path, check: bool, files: &[PathBuf]) -> Result<Value, CliError> {
    let mut changed = Vec::new();
    for file in files {
        let failed = |error| CliError::new("io_error", format!("cannot read {}: {error}", file.display()));
        let text = std::fs::read_to_string(cwd.join(file)).map_err(failed)?;
        let new = format(&text);
        if new != text {
            changed.push((file, new));
        }
    }
    let names: Vec<String> = changed.iter().map(|(file, _)| file.display().to_string()).collect();
    if check {
        return match names.is_empty() {
            true => Ok(json!({ "changed": names })),
            false => {
                let message = format!("not laid out: {}", names.join(", "));
                Err(CliError::new("not_formatted", message))
            }
        };
    }
    for (file, new) in changed {
        let failed = |error| CliError::new("io_error", format!("cannot write {}: {error}", file.display()));
        std::fs::write(cwd.join(file), new).map_err(failed)?;
    }
    Ok(json!({ "changed": names }))
}

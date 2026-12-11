//! The `apply` command: a change set, from a file or stdin, applied to a sheet.
//!
//! The sheet is written back only once the whole change set applied; a change
//! set that is not valid JSON, or does not apply, leaves the file as it is.

use std::io;
use std::path::{Path, PathBuf};

use elec_core::change::ChangeSet;
use elec_core::command as bus;
use elec_kicad::project as files;
use elec_kicad::sch::{read_schematic, write_schematic};
use serde_json::{Value, json};

use crate::error::CliError;
use crate::project::{describe, resolve};

/// Where `apply` reads the change set from.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeSetSource {
    /// Standard input.
    Stdin,
    /// A JSON file, relative to the current directory.
    File(PathBuf),
}

/// `apply [--sheet <file>] (<file>|-)`: opens the project, applies the change
/// set to the sheet and reports the document it left. The document carries
/// `status` and `command`, filled in by `run`.
pub fn apply(
    cwd: &Path,
    project: Option<&Path>,
    sheet: Option<&Path>,
    source: &ChangeSetSource,
    stdin: &str,
) -> Result<Value, CliError> {
    let text = match source {
        ChangeSetSource::Stdin => stdin.to_string(),
        ChangeSetSource::File(path) => {
            let path = cwd.join(path);
            std::fs::read_to_string(&path).map_err(|error| read_error(&path, error))?
        }
    };
    let change: ChangeSet = serde_json::from_str(&text).map_err(|error| {
        CliError::new(
            "invalid_change_set",
            format!("change set is not valid: {error}"),
        )
    })?;

    let opened = files::open(&resolve(cwd, project)?)?;
    let sheet = match sheet {
        Some(sheet) => opened.dir().join(sheet),
        None => opened.dir().join(&opened.root_schematic),
    };
    let text = std::fs::read_to_string(&sheet).map_err(|error| read_error(&sheet, error))?;
    let mut file = read_schematic(&text).map_err(|error| {
        CliError::new("invalid_schematic", format!("{}: {error}", sheet.display()))
    })?;

    let applied = bus::apply(&mut file.document, &change)?;

    std::fs::write(&sheet, write_schematic(&file)).map_err(|error| write_error(&sheet, error))?;
    Ok(json!({
        "sheet": sheet,
        "document": applied.summary,
        "undo": applied.undo,
        "project": describe(&opened),
    }))
}

fn read_error(path: &Path, error: io::Error) -> CliError {
    CliError::new(
        "io_error",
        format!("cannot read {}: {error}", path.display()),
    )
}

fn write_error(path: &Path, error: io::Error) -> CliError {
    CliError::new(
        "io_error",
        format!("cannot write {}: {error}", path.display()),
    )
}

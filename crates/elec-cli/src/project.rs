//! The `project` and `board` commands.
//!
//! A board is a registration in `.elec/project.toml`; the `.kicad_pcb` file
//! itself is written by the PCB editor, so `board add` never creates one and
//! `board remove` never deletes one. The work goes through the command bus in
//! `elec_core::command`, which the GUI calls too; this module only opens the
//! project, saves it back when it changed and shapes the JSON.

use std::path::{Path, PathBuf};

use elec_core::command as bus;
use elec_core::project::Project;
use elec_kicad::project as files;
use serde_json::{Value, json};

use crate::error::CliError;

/// The `board` subcommands.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardCommand {
    /// Register a board fed by `sheets`.
    Add { name: String, sheets: Vec<String> },
    /// Drop a board's registration.
    Remove { name: String },
    /// Report the boards.
    List,
}

/// `project init <name>`: creates the project and reports its files.
pub fn init(cwd: &Path, name: &str) -> Result<Value, CliError> {
    let path = cwd.join(name);
    let Some(path) = path.to_str() else {
        return Err(CliError::new(
            "invalid_path",
            "the project path is not valid UTF-8",
        ));
    };
    Ok(json!({ "project": describe(&files::init(path)?) }))
}

/// `board add|remove|list` on the project `--project` names, or the one in
/// `cwd`. The document carries `status` and `command`, filled in by `run`.
pub fn board(cwd: &Path, project: Option<&Path>, command: BoardCommand) -> Result<Value, CliError> {
    let mut opened = files::open(&resolve(cwd, project)?)?;
    let mut document = serde_json::Map::new();
    match &command {
        BoardCommand::Add { name, sheets } => {
            let board = bus::add_board(&mut opened, name, sheets.clone())?;
            document.insert("board".into(), json!(board));
        }
        BoardCommand::Remove { name } => {
            let board = bus::remove_board(&mut opened, name)?;
            document.insert("board".into(), json!(board));
        }
        BoardCommand::List => {}
    }
    // `list` changes nothing, so a project KiCad created stays as it is.
    if !matches!(command, BoardCommand::List) {
        files::save(&opened)?;
    }
    document.insert("project".into(), describe(&opened));
    Ok(Value::Object(document))
}

/// The `.kicad_pro` the option names: the file itself, or the one project
/// file in the directory; without the option, the one in `cwd`.
pub(crate) fn resolve(cwd: &Path, project: Option<&Path>) -> Result<PathBuf, CliError> {
    let target = cwd.join(project.unwrap_or_else(|| Path::new("")));
    if target.extension().is_some_and(|ext| ext == "kicad_pro") {
        Ok(target)
    } else {
        Ok(files::find(&target)?)
    }
}

pub(crate) fn describe(project: &Project) -> Value {
    json!({
        "kicad_pro": project.kicad_pro,
        "root_schematic": project.root_schematic,
        "sidecar": project.sidecar_path(),
        "boards": project.boards,
    })
}

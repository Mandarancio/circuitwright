//! The command bus: every project operation as one function.
//!
//! The CLI and the GUI both call these functions, so nothing either of them
//! can do lives in the other. The bus works on a [`Project`] or a schematic
//! document that is already in memory and does no I/O of its own: a caller
//! opens the project, runs the operation and saves it back when it reports a
//! change. Every operation either succeeds whole or leaves its target as it
//! was.

use std::fmt;

use serde::Serialize;

use crate::change::{ApplyError, ChangeSet};
use crate::project::{AddBoardError, Board, Project};
use crate::schematic::{DocumentSummary, Schematic};

/// Registers the board `name`, fed by `sheets`, on `project`.
pub fn add_board<'a>(
    project: &'a mut Project,
    name: &str,
    sheets: Vec<String>,
) -> Result<&'a Board, CommandError> {
    project.add_board(name, sheets).map_err(CommandError::from)
}

/// Unregisters the board `name` from `project` and returns it.
pub fn remove_board(project: &mut Project, name: &str) -> Result<Board, CommandError> {
    project
        .remove_board(name)
        .ok_or_else(|| CommandError::NoBoard(name.to_string()))
}

/// The boards of `project`.
pub fn list_boards(project: &Project) -> &[Board] {
    &project.boards
}

/// What applying a change set did to a document.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Applied {
    /// The document as the change set left it.
    pub summary: DocumentSummary,
    /// The change set that undoes this one.
    pub undo: ChangeSet,
}

/// Applies `change` to `document`; a change set that does not apply leaves
/// the document untouched.
pub fn apply(document: &mut Schematic, change: &ChangeSet) -> Result<Applied, CommandError> {
    let undo = change.apply(document).map_err(CommandError::from)?;
    Ok(Applied {
        summary: document.summary(),
        undo,
    })
}

/// Why a command bus operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// The board cannot be added: duplicate name, or a name that cannot be
    /// a file name.
    AddBoard(AddBoardError),
    /// The project has no board of that name.
    NoBoard(String),
    /// The change set does not apply to the document.
    Apply(ApplyError),
}

impl CommandError {
    /// A short, stable identifier for scripts and the AI assistant.
    pub fn code(&self) -> &'static str {
        match self {
            Self::AddBoard(AddBoardError::DuplicateName) => "duplicate_board",
            Self::AddBoard(AddBoardError::InvalidName) => "invalid_board_name",
            Self::NoBoard(_) => "no_board",
            Self::Apply(ApplyError::NotFound { .. }) => "no_item",
            Self::Apply(ApplyError::AlreadyExists { .. }) => "duplicate_item",
            Self::Apply(ApplyError::IndexOutOfBounds { .. }) => "index_out_of_bounds",
        }
    }
}

impl From<AddBoardError> for CommandError {
    fn from(error: AddBoardError) -> Self {
        Self::AddBoard(error)
    }
}

impl From<ApplyError> for CommandError {
    fn from(error: ApplyError) -> Self {
        Self::Apply(error)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddBoard(AddBoardError::DuplicateName) => {
                write!(f, "a board with this name already exists")
            }
            Self::AddBoard(AddBoardError::InvalidName) => write!(
                f,
                "a board name must be non-empty and free of path separators"
            ),
            Self::NoBoard(name) => write!(f, "no board named `{name}`"),
            Self::Apply(error) => write!(f, "change set does not apply: {error}"),
        }
    }
}

impl std::error::Error for CommandError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::{ChangeSet, Operation};
    use crate::geometry::{Degrees, Millimetres, Point};
    use crate::schematic::{Item, Junction, Text, Wire};
    use serde_json::json;
    use uuid::Uuid;

    fn kicad_pro() -> &'static str {
        "/home/me/robot/robot.kicad_pro"
    }

    fn at(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn document() -> Schematic {
        let mut document = Schematic::new("circuitwright");
        document.items = vec![
            Item::Wire(Wire::new(vec![at(0.0, 0.0), at(2.54, 0.0)])),
            Item::Text(Text::new("Note", at(5.0, 5.0), Degrees(0.0))),
        ];
        document
    }

    #[test]
    fn add_board_registers_it_with_stable_error_codes() {
        let mut project = Project::new(kicad_pro());
        let board = add_board(&mut project, "main", vec!["/".to_string()]).unwrap();
        assert_eq!(board.name, "main");

        let error = add_board(&mut project, "main", vec![]).unwrap_err();
        assert_eq!(error.code(), "duplicate_board");
        let error = add_board(&mut project, "a/b", vec![]).unwrap_err();
        assert_eq!(error.code(), "invalid_board_name");
        assert_eq!(project.boards.len(), 1);
    }

    #[test]
    fn remove_board_unregisters_it_or_reports_no_board() {
        let mut project = Project::new(kicad_pro());
        add_board(&mut project, "main", vec![]).unwrap();

        let board = remove_board(&mut project, "main").unwrap();
        assert_eq!(board.name, "main");
        assert!(list_boards(&project).is_empty());

        let error = remove_board(&mut project, "main").unwrap_err();
        assert_eq!(error, CommandError::NoBoard("main".to_string()));
        assert_eq!(error.code(), "no_board");
        assert_eq!(error.to_string(), "no board named `main`");
    }

    #[test]
    fn list_boards_reports_the_project_boards() {
        let mut project = Project::new(kicad_pro());
        add_board(&mut project, "panel", vec![]).unwrap();
        let names: Vec<&str> = list_boards(&project)
            .iter()
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(names, ["panel"]);
    }

    #[test]
    fn apply_reports_the_summary_and_the_undo() {
        let before = document();
        let mut document = before.clone();
        let change = ChangeSet::new(vec![
            Operation::Remove {
                uuid: document.items[0].uuid(),
            },
            Operation::Add {
                index: 0,
                item: Item::Junction(Junction::new(at(1.0, 1.0))),
            },
        ]);

        let applied = apply(&mut document, &change).unwrap();

        assert_eq!(applied.summary, document.summary());
        assert_eq!(applied.summary.items.wire, 0);
        assert_eq!(applied.summary.items.junction, 1);
        applied.undo.apply(&mut document).unwrap();
        assert_eq!(document, before);
    }

    #[test]
    fn a_rejected_change_set_leaves_the_document_untouched() {
        let before = document();
        let mut document = before.clone();
        let change = ChangeSet::new(vec![
            Operation::Remove {
                uuid: document.items[0].uuid(),
            },
            Operation::Remove {
                uuid: Uuid::new_v4(),
            },
        ]);

        let error = apply(&mut document, &change).unwrap_err();

        assert_eq!(error.code(), "no_item");
        assert!(
            error
                .to_string()
                .starts_with("change set does not apply: no item")
        );
        assert_eq!(document, before);
    }

    #[test]
    fn apply_error_codes_name_the_cause() {
        let mut document = document();
        let item = Item::Junction(Junction::new(at(1.0, 1.0)));
        let codes = [
            (
                ChangeSet::new(vec![Operation::Replace { item: item.clone() }]),
                "no_item",
            ),
            (
                ChangeSet::new(vec![
                    Operation::Add {
                        index: 0,
                        item: item.clone(),
                    },
                    Operation::Add {
                        index: 0,
                        item: item.clone(),
                    },
                ]),
                "duplicate_item",
            ),
            (
                ChangeSet::new(vec![Operation::Add { index: 9, item }]),
                "index_out_of_bounds",
            ),
        ];
        for (change, code) in codes {
            let error = apply(&mut document, &change).unwrap_err();
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn applied_serialises_to_json() {
        let mut document = document();
        let applied = apply(&mut document, &ChangeSet::new(Vec::new())).unwrap();
        let json = serde_json::to_value(&applied).unwrap();
        assert_eq!(json["summary"]["items"]["wire"], json!(1));
        assert_eq!(json["summary"]["items"]["text"], json!(1));
        assert_eq!(json["undo"], json!({ "operations": [] }));
    }
}

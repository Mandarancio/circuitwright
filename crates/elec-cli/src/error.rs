//! What a command reports when it fails.

use std::fmt;

use elec_core::command::CommandError;
use elec_kicad::library::LibraryError;
use elec_kicad::project::ProjectError;

/// Why a command failed.
#[derive(Debug)]
pub struct CliError {
    /// A short, stable identifier for scripts and the AI assistant.
    pub code: &'static str,
    /// What went wrong, for humans.
    pub message: String,
}

impl CliError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<ProjectError> for CliError {
    fn from(error: ProjectError) -> Self {
        Self {
            code: error.code(),
            message: error.to_string(),
        }
    }
}

impl From<LibraryError> for CliError {
    fn from(error: LibraryError) -> Self {
        Self {
            code: "library_error",
            message: error.to_string(),
        }
    }
}

impl From<CommandError> for CliError {
    fn from(error: CommandError) -> Self {
        Self {
            code: error.code(),
            message: error.to_string(),
        }
    }
}

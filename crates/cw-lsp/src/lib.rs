//! What an editor wants to know of `.ecl` code: what a name means, where it
//! is defined and used, what can be written here, and how to rename things.
//!
//! [`Project`] answers that for the files of a design; the application uses
//! it as it is. [`server`] puts it behind the Language Server Protocol, for
//! other editors, as `circuitwright-cli lsp`.

mod complete;
mod describe;
mod focus;
pub mod index;
mod library;
mod project;
mod rename;
pub mod server;

pub use complete::{Completion, Sort};
pub use focus::Focus;
pub use describe::{Entry, Hover};
pub use index::{Index, Kind, Target};
pub use project::{Place, Project, code_files, root_of, same_file};
pub use rename::{Edits, apply, references, renamable, rename};

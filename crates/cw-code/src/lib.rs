//! What the editor knows of the languages that a project has beside `.ecl`:
//! their colours, by Tree-sitter. It knows no window.

pub mod colours;
pub mod language;
pub mod server;

pub use colours::{Colour, colours};
pub use language::{LANGUAGES, Language, language_of, languages};

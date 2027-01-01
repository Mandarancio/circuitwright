//! Talking to a language model about a circuit: the servers it runs on
//! ([`chat`]), what it is told ([`prompt`]), and what is read out of its
//! answer ([`answer`], [`diff`]).
//!
//! Nothing here changes a file. An answer may hold new versions of files;
//! it is for the user to take them.

pub mod answer;
pub mod diff;
pub mod prompt;
mod provider;

pub use provider::{Finish, Heard, Kind, Message, Provider, Role, base64, chat, models, pull};

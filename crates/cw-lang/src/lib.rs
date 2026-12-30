//! `cw-lang`: the circuit DSL for circuitwright.
//!
//! A small declarative language (`.ecl` files) describing circuits and PCBs.
//! Pipeline: [`lexer::lex`] → [`parser::parse`] → [`ast::Document`] +
//! [`diagnostic::Diagnostic`]s. The document model (cw-doc) consumes the
//! AST; the app renders diagnostics inline in the code editor.

pub mod ast;
pub mod diagnostic;
pub mod format;
pub mod lexer;
pub mod parser;
pub mod project;
pub mod span;
pub mod stackups;
pub mod units;

pub use ast::Document;
pub use diagnostic::{Diagnostic, Severity};
pub use span::{LineMap, Span};
pub use parser::parse;

/// Convenience: parse and return diagnostics rendered as "error[LINE:COL]: msg".
pub fn parse_with_positions(src: &str) -> (Document, Vec<String>, LineMap) {
    let (doc, diags, lm) = parse(src);
    let msgs: Vec<String> = diags.iter().map(|d| d.locate(&lm)).collect();
    (doc, msgs, lm)
}
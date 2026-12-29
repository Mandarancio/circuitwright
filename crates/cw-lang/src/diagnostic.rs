//! Diagnostics: span-based errors with optional fix-it hints.

use crate::span::{LineMap, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub span: Span,
    pub message: String,
    pub severity: Severity,
    /// Optional suggested replacement text (fix-it), for IDE integration.
    pub fix: Option<FixIt>,
    /// The rule of the linter that it is of.
    pub rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixIt {
    pub span: Span,
    pub message: String,
    pub replacement: String,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            severity: Severity::Error,
            fix: None,
            rule: None,
        }
    }

    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            severity: Severity::Warning,
            fix: None,
            rule: None,
        }
    }

    pub fn of_rule(mut self, rule: &str) -> Self {
        self.rule = Some(rule.to_string());
        self
    }

    pub fn with_fix(mut self, fix: FixIt) -> Self {
        self.fix = Some(fix);
        self
    }

    /// Render as "error[LINE:COL]: message" (or "warning[...]").
    pub fn locate(&self, lm: &LineMap) -> String {
        let (line, col) = lm.line_col_of(self.span);
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        format!("{sev}[{line}:{col}]: {}", self.message)
    }
}
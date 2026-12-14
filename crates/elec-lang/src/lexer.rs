//! Lexer for the `.ecl` DSL.
//!
//! Hand-written, zero-dependency. Emits [`Token`]s with spans. Whitespace and
//! `#` line comments are skipped; newlines are preserved as [`Token::Newline`]
//! because the grammar uses them as statement separators.

use crate::span::Span;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// Bare identifier: `R1`, `res`, `divider_stage`, `board`...
    Ident { name: String, span: Span },
    /// String literal, unescaped content kept verbatim: `"10k"`, `"divider"`.
    Str { value: String, span: Span },
    /// Number with optional unit suffix: `10`, `2m`, `100nF`, `35um`, `1.5`.
    Number { span: Span },
    /// Assignment `=`.
    Eq,
    /// Chain operator `--`.
    DashDash,
    /// Dot `.` (pin refs: `R1.pin1`).
    Dot,
    /// Comma `,`.
    Comma,
    /// `{`.
    LBrace,
    /// `}`.
    RBrace,
    /// `(`.
    LParen,
    /// `)`.
    RParen,
    /// Statement separator (newline, possibly preceded by indentation).
    Newline,
    /// End of file.
    Eof,
}

impl Token {
    pub fn span(&self) -> Option<Span> {
        match self {
            Token::Ident { span, .. }
            | Token::Str { span, .. }
            | Token::Number { span, .. } => Some(*span),
            Token::Eq | Token::DashDash | Token::Dot | Token::Comma | Token::LBrace
            | Token::RBrace | Token::LParen | Token::RParen | Token::Newline => None,
            Token::Eof => None,
        }
    }

    /// Human-readable name for diagnostics.
    pub fn describe(&self) -> String {
        match self {
            Token::Ident { name, .. } => format!("identifier `{name}`"),
            Token::Str { value, .. } => format!("string `{value}`"),
            Token::Number { .. } => "number".to_string(),
            Token::Eq => "`=`".to_string(),
            Token::DashDash => "`--`".to_string(),
            Token::Dot => "`.`".to_string(),
            Token::Comma => "`,`".to_string(),
            Token::LBrace => "`{{`".to_string(),
            Token::RBrace => "`}}`".to_string(),
            Token::LParen => "`(`".to_string(),
            Token::RParen => "`)`".to_string(),
            Token::Newline => "end of line".to_string(),
            Token::Eof => "end of file".to_string(),
        }
    }
}

/// Lex errors carry their own message + span (no unit knowledge needed here).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    pub span: Span,
    pub message: String,
}

/// Lex `src` into tokens (without trailing Eof? — include Eof as final token)
/// plus any lex errors found so far.
pub fn lex(src: &str) -> (Vec<Token>, Vec<LexError>) {
    let mut tokens = Vec::new();
    let mut errors = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut line_start_of_line = 0usize; // for newline token spans

    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b' ' | b'\t' => i += 1,
            b'\r' => {
                i += 1; // handled with \n
            }
            b'\n' => {
                tokens.push(Token::Newline);
                i += 1;
                line_start_of_line = i;
            }
            b'#' => {
                // line comment
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' => {
                let start = i;
                i += 1;
                let mut value = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        closed = true;
                        i += 1;
                        break;
                    }
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        value.push(bytes[i] as char);
                        value.push(bytes[i + 1] as char);
                        i += 2;
                        continue;
                    }
                    value.push(bytes[i] as char);
                    i += 1;
                }
                let span = Span::new(start, i);
                if !closed {
                    errors.push(LexError {
                        span,
                        message: "unterminated string literal".to_string(),
                    });
                }
                tokens.push(Token::Str { value, span });
            }
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                tokens.push(Token::DashDash);
                i += 2;
            }
            b'=' => {
                tokens.push(Token::Eq);
                i += 1;
            }
            b'.' => {
                tokens.push(Token::Dot);
                i += 1;
            }
            b',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            b'{' => {
                tokens.push(Token::LBrace);
                i += 1;
            }
            b'}' => {
                tokens.push(Token::RBrace);
                i += 1;
            }
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            b'-' if i + 1 < bytes.len() && (bytes[i + 1].is_ascii_digit() || bytes[i + 1] == b'.') => {
                // A leading minus starts a negative number: -0.5, -12k.
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                while i < bytes.len() && (bytes[i].is_ascii_alphabetic()) {
                    i += 1;
                }
                tokens.push(Token::Number {
                    span: Span::new(start, i),
                });
            }
            b'0'..=b'9' => {
                let start = i;
                // number: digits, optional decimal point, optional unit suffix
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                // unit suffix: letters (e.g. k, m, nF, um, meg)
                while i < bytes.len() && (bytes[i].is_ascii_alphabetic()) {
                    i += 1;
                }
                tokens.push(Token::Number {
                    span: Span::new(start, i),
                });
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                {
                    i += 1;
                }
                tokens.push(Token::Ident {
                    name: src[start..i].to_string(),
                    span: Span::new(start, i),
                });
            }
            other => {
                errors.push(LexError {
                    span: Span::new(i, i + 1),
                    message: format!("unexpected character `{}`", other as char),
                });
                i += 1;
            }
        }
    }

    let _ = line_start_of_line;
    tokens.push(Token::Eof);
    (tokens, errors)
}

/// Slice the original source for a span (for tests/diagnostics).
pub fn span_text(src: &str, span: Span) -> &str {
    &src[span.start..span.end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lex_simple_assignment() {
        let (toks, errs) = lex("R1 = res \"10k\"\n");
        assert!(errs.is_empty());
        assert_eq!(
            toks,
            vec![
                Token::Ident {
                    name: "R1".into(),
                    span: Span::new(0, 2)
                },
                Token::Eq,
                Token::Ident {
                    name: "res".into(),
                    span: Span::new(5, 8)
                },
                Token::Str {
                    value: "10k".into(),
                    span: Span::new(9, 14)
                },
                Token::Newline,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn lex_chain_and_pins() {
        let (toks, errs) = lex("VCC -- R1.pin1\nR1.pin2 -- R2.pin1 -- N1");
        assert!(errs.is_empty());
        assert_eq!(toks[0], Token::Ident { name: "VCC".into(), span: Span::new(0, 3) });
        assert_eq!(toks[1], Token::DashDash);
        assert_eq!(toks[2], Token::Ident { name: "R1".into(), span: Span::new(7, 9) });
        assert_eq!(toks[3], Token::Dot);
        assert_eq!(toks[4], Token::Ident { name: "pin1".into(), span: Span::new(10, 14) });
        assert_eq!(toks[5], Token::Newline);
        assert_eq!(toks[6], Token::Ident { name: "R1".into(), span: Span::new(15, 17) });
        assert_eq!(toks.len(), 16); // ... + Eof at end
        assert_eq!(toks[15], Token::Eof);
    }

    #[test]
    fn lex_comments_and_units() {
        let (toks, errs) = lex("# comment\nthickness = 35um  # inline\n");
        assert!(errs.is_empty());
        // comment skipped, but its trailing newline becomes a Newline token
        assert_eq!(toks[0], Token::Newline);
        assert_eq!(toks[1], Token::Ident { name: "thickness".into(), span: Span::new(10, 19) });
        assert_eq!(toks[2], Token::Eq);
        match &toks[3] {
            Token::Number { span } => assert_eq!(crate::span::span_text("# comment\nthickness = 35um  # inline\n", *span), "35um"),
            _ => panic!("expected number"),
        }
    }

    #[test]
    fn lex_unterminated_string() {
        let (toks, errs) = lex("name = \"divider\n");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("unterminated"));
        assert!(!toks.is_empty());
    }

    #[test]
    fn lex_bad_char() {
        let (_toks, errs) = lex("R1 @ res");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains('@'));
    }

    #[test]
    fn lex_braces() {
        let (toks, errs) = lex("project \"divider\" {\n}\n");
        assert!(errs.is_empty());
        assert!(toks.contains(&Token::LBrace));
        assert!(toks.contains(&Token::RBrace));
    }
}
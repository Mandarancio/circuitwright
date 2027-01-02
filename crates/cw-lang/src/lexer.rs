//! Lexer for the `.ecl` DSL.
//!
//! Hand-written, zero-dependency. Emits [`Token`]s with spans. Whitespace and
//! `#` and `//` line comments are skipped; newlines are preserved as [`Token::Newline`]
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
    /// `<`.
    Less,
    /// `>`.
    Greater,
    /// `+-` or `±`, before a tolerance.
    PlusMinus,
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
            Token::Eq | Token::Less | Token::Greater | Token::PlusMinus
            | Token::DashDash | Token::Dot | Token::Comma | Token::LBrace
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
            Token::Less => "`<`".to_string(),
            Token::Greater => "`>`".to_string(),
            Token::PlusMinus => "`+-`".to_string(),
            Token::DashDash => "`--`".to_string(),
            Token::Dot => "`.`".to_string(),
            Token::Comma => "`,`".to_string(),
            Token::LBrace => "`{`".to_string(),
            Token::RBrace => "`}`".to_string(),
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

/// Lex `src` into tokens, `Eof` the last, plus any lex errors found.
pub fn lex(src: &str) -> (Vec<Token>, Vec<LexError>) {
    lex_file(src, 0)
}

/// Brackets within brackets, deeper than which no code is, and the parser would
/// have no room for it.
const DEEPEST: usize = 100;

/// Where the code is nested too deep: there it ends for the parser.
pub(crate) fn too_deep(tokens: &[Token]) -> Option<usize> {
    let mut depth = 0usize;
    tokens.iter().position(|token| {
        match token {
            Token::LBrace | Token::LParen => depth += 1,
            Token::RBrace | Token::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth > DEEPEST
    })
}

/// [`lex`], with the spans in the project's file number `file`.
pub fn lex_file(src: &str, file: u32) -> (Vec<Token>, Vec<LexError>) {
    let mut tokens = Vec::new();
    let mut errors = Vec::new();
    let span = |start, end| Span::new(start, end).in_file(file);
    // The end of the characters from `from` on that `keep` holds for.
    let run = |from: usize, keep: fn(char) -> bool| {
        src[from..].find(|c| !keep(c)).map_or(src.len(), |length| from + length)
    };
    let digit = |c: char| c.is_ascii_digit();
    let mut i = 0usize;

    while let Some(c) = src[i..].chars().next() {
        let rest = &src[i..];
        let second = rest[c.len_utf8()..].chars().next();
        let start = i;
        i += c.len_utf8();
        let token = match c {
            ' ' | '\t' | '\r' => continue,
            '\n' => Token::Newline,
            '#' => {
                i = run(i, |c| c != '\n');
                continue;
            }
            '/' if second == Some('/') => {
                i = run(i, |c| c != '\n');
                continue;
            }
            '"' => {
                // A string ends in its line, closed or not.
                let mut value = String::new();
                let mut closed = false;
                let mut chars = src[i..].chars();
                while let Some(c) = chars.next().filter(|c| *c != '\n') {
                    i += c.len_utf8();
                    if c == '"' {
                        closed = true;
                        break;
                    }
                    value.push(c);
                    if c == '\\'
                        && let Some(escaped) = chars.next()
                    {
                        value.push(escaped);
                        i += escaped.len_utf8();
                    }
                }
                let span = span(start, i);
                if !closed {
                    errors.push(LexError {
                        span,
                        message: "unterminated string literal".to_string(),
                    });
                }
                Token::Str { value, span }
            }
            '-' if second == Some('-') => {
                i += 1;
                Token::DashDash
            }
            '+' if second == Some('-') => {
                i += 1;
                Token::PlusMinus
            }
            '\u{b1}' => Token::PlusMinus,
            '=' => Token::Eq,
            '<' => Token::Less,
            '>' => Token::Greater,
            '.' => Token::Dot,
            ',' => Token::Comma,
            '{' => Token::LBrace,
            '}' => Token::RBrace,
            '(' => Token::LParen,
            ')' => Token::RParen,
            // A number and all that is written to it: `-0.5`, `100nF`,
            // `4k7`, `1e-6`, `5%`, `10kΩ`.
            c if digit(c) || (c == '-' && second.is_some_and(|c| digit(c) || c == '.')) => {
                i = run(i, |c| c.is_ascii_digit() || c == '.');
                let exponent = src[i..].strip_prefix(['e', 'E']).is_some_and(|rest| {
                    rest.strip_prefix(['+', '-']).unwrap_or(rest).starts_with(digit)
                });
                if exponent {
                    i = run(i + 2, |c| c.is_ascii_digit());
                }
                i = run(i, char::is_alphanumeric);
                if src[i..].starts_with('%') {
                    i += 1;
                }
                Token::Number { span: span(start, i) }
            }
            c if c.is_alphabetic() || c == '_' => {
                i = run(i, |c| c.is_alphanumeric() || c == '_');
                Token::Ident { name: src[start..i].to_string(), span: span(start, i) }
            }
            other => {
                errors.push(LexError {
                    span: span(start, i),
                    message: format!("unexpected character `{other}`"),
                });
                continue;
            }
        };
        tokens.push(token);
    }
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
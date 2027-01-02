//! S-expression reader and writer for KiCad files.

/// One node of a parsed file.
#[derive(Debug, Clone, PartialEq)]
pub enum Sexp {
    /// A `( ... )` list, possibly empty.
    List(Vec<Sexp>),
    /// A bare token that is not a number, such as `kicad_sch` or `yes`.
    Symbol(String),
    /// A number, with its optional unit suffix.
    Number(Number),
    /// A quoted string with escapes decoded.
    String(String),
}

/// A numeric token such as `1`, `-2.54mm`, `1e-3` or `~0`.
#[derive(Debug, Clone, PartialEq)]
pub struct Number {
    pub value: f64,
    /// The unit suffix, e.g. `mm`; `None` for a bare number.
    pub unit: Option<String>,
    /// The token exactly as written, so it can be written back unchanged.
    pub text: String,
}

/// A parse failure, located by 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} at line {}, column {}",
            self.message, self.line, self.column
        )
    }
}

impl std::error::Error for ParseError {}

/// Parses a whole document into its top-level expressions.
pub fn parse(input: &str) -> Result<Vec<Sexp>, ParseError> {
    let mut stack: Vec<(usize, Vec<Sexp>)> = Vec::new();
    let mut top: Vec<Sexp> = Vec::new();
    let mut rest = input;
    let mut pos = 0;
    loop {
        let trimmed = rest.trim_start_matches(char::is_whitespace);
        pos += rest.len() - trimmed.len();
        rest = trimmed;
        let Some(&first) = rest.as_bytes().first() else {
            break;
        };
        match first {
            // KiCad's own files go some fifteen deep.
            b'(' if stack.len() >= 500 => return Err(error(input, pos, "too many lists within lists")),
            b'(' => {
                stack.push((pos, std::mem::take(&mut top)));
                pos += 1;
                rest = &rest[1..];
            }
            b')' => {
                let Some((_, parent)) = stack.pop() else {
                    return Err(error(input, pos, "unexpected ')'"));
                };
                let items = std::mem::replace(&mut top, parent);
                top.push(Sexp::List(items));
                pos += 1;
                rest = &rest[1..];
            }
            b'"' => {
                let Some((value, len)) = parse_string(rest) else {
                    return Err(error(input, pos, "unterminated string"));
                };
                top.push(Sexp::String(value));
                pos += len;
                rest = &rest[len..];
            }
            _ => {
                let end = rest.find(is_delimiter).unwrap_or(rest.len());
                top.push(atom(&rest[..end]));
                pos += end;
                rest = &rest[end..];
            }
        }
    }
    if let Some((open, _)) = stack.pop() {
        return Err(error(input, open, "unclosed list"));
    }
    Ok(top)
}

/// Builds an error for the byte offset `pos` in `input`.
fn error(input: &str, pos: usize, message: &str) -> ParseError {
    let before = &input[..pos];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    ParseError {
        message: message.to_owned(),
        line,
        column,
    }
}

/// Classifies a bare token as a number when it has a KiCad number form,
/// otherwise as a symbol.
fn atom(token: &str) -> Sexp {
    parse_number(token).map_or_else(|| Sexp::Symbol(token.to_owned()), Sexp::Number)
}

/// Recognises `[~][sign]digits[.digits][e[sign]digits][unit]`, where the unit
/// is a run of ASCII letters.
fn parse_number(token: &str) -> Option<Number> {
    let digits = token.strip_prefix('~').unwrap_or(token);
    let end = numeric_prefix_len(digits.as_bytes())?;
    let unit = &digits[end..];
    if !unit.is_empty() && !unit.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(Number {
        value: digits[..end].parse().ok()?,
        unit: (!unit.is_empty()).then(|| unit.to_owned()),
        text: token.to_owned(),
    })
}

/// Length of the numeric part at the start of `s`, or `None` if `s` does not
/// start with a number.
fn numeric_prefix_len(s: &[u8]) -> Option<usize> {
    let sign = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let mut i = sign;
    i += digit_count(s, i);
    if i == sign {
        return None;
    }
    if s.get(i) == Some(&b'.') {
        i += 1;
        let fraction = digit_count(s, i);
        if fraction == 0 {
            return None;
        }
        i += fraction;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut exponent = i + 1;
        exponent += usize::from(matches!(s.get(exponent), Some(b'+' | b'-')));
        let count = digit_count(s, exponent);
        if count == 0 {
            return None;
        }
        i = exponent + count;
    }
    Some(i)
}

fn digit_count(s: &[u8], start: usize) -> usize {
    let mut end = start;
    while s.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    end - start
}

/// Whitespace and the characters that end an atom.
fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '"')
}

/// Reads a quoted string starting at `src`, returning the decoded value and
/// the number of bytes it occupies, or `None` when the quote never closes.
fn parse_string(src: &str) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut chars = src.char_indices().skip(1);
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((value, index + 1)),
            '\\' => {
                let (_, escaped) = chars.next()?;
                value.push(match escaped {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                });
            }
            other => value.push(other),
        }
    }
    None
}

/// Writes a document in KiCad's indentation style: one expression per line,
/// tab indentation, a list on a single line when all its children are atoms,
/// and otherwise its leading atoms on the first line, every further child on
/// its own line and the closing parenthesis on a line of its own.
pub fn write(exprs: &[Sexp]) -> String {
    let mut out = String::new();
    for expr in exprs {
        write_at(expr, 0, &mut out);
        out.push('\n');
    }
    out
}

/// Writes `expr` as a line indented by `depth` tabs.
fn write_at(expr: &Sexp, depth: usize, out: &mut String) {
    let Sexp::List(items) = expr else {
        write_inline(expr, out);
        return;
    };
    let split = items.partition_point(|item| !matches!(item, Sexp::List(_)));
    if split == items.len() {
        write_inline(expr, out);
        return;
    }
    out.push('(');
    for (index, item) in items[..split].iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        write_inline(item, out);
    }
    for item in &items[split..] {
        out.push('\n');
        indent(out, depth + 1);
        write_at(item, depth + 1, out);
    }
    out.push('\n');
    indent(out, depth);
    out.push(')');
}

fn indent(out: &mut String, depth: usize) {
    out.extend(std::iter::repeat_n('\t', depth));
}

/// Writes `expr` on a single line.
fn write_inline(expr: &Sexp, out: &mut String) {
    match expr {
        Sexp::List(items) => {
            out.push('(');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(' ');
                }
                write_inline(item, out);
            }
            out.push(')');
        }
        Sexp::Symbol(text) | Sexp::Number(Number { text, .. }) => out.push_str(text),
        Sexp::String(value) => {
            out.push('"');
            for c in value.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    other => out.push(other),
                }
            }
            out.push('"');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses `input` and writes it back.
    fn roundtrip(input: &str) -> String {
        write(&parse(input).unwrap())
    }

    #[test]
    fn an_empty_document_writes_nothing() {
        assert_eq!(write(&[]), "");
    }

    #[test]
    fn top_level_atoms_each_get_a_line_and_keep_their_source_text() {
        assert_eq!(
            roundtrip("kicad_sch\nyes 1\n-2.54mm ~0 1e-3"),
            "kicad_sch\nyes\n1\n-2.54mm\n~0\n1e-3\n"
        );
    }

    #[test]
    fn a_quoted_string_top_level_atom_round_trips() {
        assert_eq!(
            roundtrip(r#""s\"t""#),
            r#""s\"t"
"#
        );
    }

    #[test]
    fn a_list_with_sublists_indents_each_child_with_a_tab() {
        assert_eq!(
            roundtrip(
                r#"(kicad_sch (version 20231120) (lib_symbols (symbol "R" (pin_numbers hide))))"#
            ),
            "(kicad_sch\n\
             \t(version 20231120)\n\
             \t(lib_symbols\n\
             \t\t(symbol \"R\"\n\
             \t\t\t(pin_numbers hide)\n\
             \t\t)\n\
             \t)\n\
             )\n"
        );
    }

    #[test]
    fn leading_atoms_share_the_head_line_and_later_atoms_get_their_own_line() {
        assert_eq!(
            roundtrip(r#"(property "Reference" "R" (at 2.032 0 90) hide)"#),
            "(property \"Reference\" \"R\"\n\
             \t(at 2.032 0 90)\n\
             \thide\n\
             )\n"
        );
    }

    #[test]
    fn whitespace_of_the_input_is_normalised() {
        assert_eq!(roundtrip("( a\n\n  ( b   c ) )\n"), "(a\n\t(b c)\n)\n");
    }

    /// Every file in the crate's `fixtures` directory, in name order.
    fn fixtures() -> Vec<std::path::PathBuf> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        paths
    }

    #[test]
    fn every_fixture_round_trips_token_for_token() {
        let paths = fixtures();
        assert!(!paths.is_empty(), "no fixtures found");
        for path in paths {
            let text = std::fs::read_to_string(&path).unwrap();
            let parsed = parse(&text).unwrap();
            let written = write(&parsed);
            assert_eq!(parse(&written).unwrap(), parsed, "{}", path.display());
            // Whitespace is not a token: flattening the layout loses nothing.
            let flat = text.replace(['\n', '\t'], " ");
            assert_eq!(
                parse(&write(&parse(&flat).unwrap())).unwrap(),
                parsed,
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn fixtures_are_written_in_the_canonical_style_byte_for_byte() {
        for path in fixtures() {
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(write(&parse(&text).unwrap()), text, "{}", path.display());
        }
    }

    #[test]
    fn a_list_of_atoms_is_written_on_one_line() {
        assert_eq!(
            roundtrip(r#"(at 2.032 0 90) () (size 1.27 1.27)"#),
            "(at 2.032 0 90)\n()\n(size 1.27 1.27)\n"
        );
    }

    #[test]
    fn strings_escape_quotes_backslashes_and_control_characters() {
        assert_eq!(
            write(&[Sexp::String("a\"b\\c\nd\te\rf".into())]),
            r#""a\"b\\c\nd\te\rf"
"#
        );
    }

    fn list(items: impl IntoIterator<Item = Sexp>) -> Sexp {
        Sexp::List(items.into_iter().collect())
    }

    fn sym(text: &str) -> Sexp {
        Sexp::Symbol(text.into())
    }

    fn string(value: &str) -> Sexp {
        Sexp::String(value.into())
    }

    #[test]
    fn empty_input_has_no_expressions() {
        assert_eq!(parse("").unwrap(), []);
        assert_eq!(parse(" \n\t\r\n").unwrap(), []);
    }

    #[test]
    fn bare_atoms_are_symbols() {
        assert_eq!(
            parse("kicad_sch yes A/B:C*d").unwrap(),
            [sym("kicad_sch"), sym("yes"), sym("A/B:C*d")]
        );
    }

    #[test]
    fn lists_nest() {
        assert_eq!(
            parse("(a (b c) (d))").unwrap(),
            [list([
                sym("a"),
                list([sym("b"), sym("c")]),
                list([sym("d")])
            ])]
        );
    }

    #[test]
    fn an_empty_list_is_kept() {
        assert_eq!(parse("(a ())").unwrap(), [list([sym("a"), list([])])]);
    }

    #[test]
    fn adjacent_tokens_need_no_whitespace() {
        assert_eq!(
            parse("(a\"b\"(c)d)").unwrap(),
            [list([sym("a"), string("b"), list([sym("c")]), sym("d")])]
        );
    }

    #[test]
    fn quoted_strings_are_decoded() {
        assert_eq!(
            parse(r#"(s "a\"b\\c\nd\te\rf")"#).unwrap(),
            [list([sym("s"), string("a\"b\\c\nd\te\rf")])]
        );
    }

    #[test]
    fn an_unknown_escape_keeps_the_escaped_character() {
        assert_eq!(parse(r#""\q""#).unwrap(), [string("q")]);
    }

    #[test]
    fn non_ascii_text_is_preserved() {
        assert_eq!(
            parse("(名前 \"Ω\")").unwrap(),
            [list([sym("名前"), string("Ω")])]
        );
    }

    #[test]
    fn a_document_holds_several_top_level_expressions() {
        assert_eq!(
            parse("(a)\n  (b) (c)").unwrap(),
            [list([sym("a")]), list([sym("b")]), list([sym("c")])]
        );
    }

    fn number(value: f64, unit: Option<&str>, text: &str) -> Sexp {
        Sexp::Number(Number {
            value,
            unit: unit.map(str::to_owned),
            text: text.into(),
        })
    }

    #[test]
    fn integers_and_decimals_parse_as_numbers() {
        assert_eq!(
            parse("0 -1 42 1.5 -0.25 +7").unwrap(),
            [
                number(0.0, None, "0"),
                number(-1.0, None, "-1"),
                number(42.0, None, "42"),
                number(1.5, None, "1.5"),
                number(-0.25, None, "-0.25"),
                number(7.0, None, "+7"),
            ]
        );
    }

    #[test]
    fn exponents_parse_as_numbers() {
        assert_eq!(
            parse("1e-3 2.5E+2 1e3").unwrap(),
            [
                number(0.001, None, "1e-3"),
                number(250.0, None, "2.5E+2"),
                number(1000.0, None, "1e3"),
            ]
        );
    }

    #[test]
    fn a_unit_suffix_is_kept() {
        assert_eq!(
            parse("1mm -2.54mil 90deg 1.5e2rad").unwrap(),
            [
                number(1.0, Some("mm"), "1mm"),
                number(-2.54, Some("mil"), "-2.54mil"),
                number(90.0, Some("deg"), "90deg"),
                number(150.0, Some("rad"), "1.5e2rad"),
            ]
        );
    }

    #[test]
    fn approx_zero_parses_to_zero() {
        assert_eq!(
            parse("(xyz ~0 ~0 0)").unwrap()[0].clone(),
            list([
                sym("xyz"),
                number(0.0, None, "~0"),
                number(0.0, None, "~0"),
                number(0.0, None, "0")
            ])
        );
    }

    #[test]
    fn tokens_that_are_not_kicad_numbers_are_symbols() {
        let tokens = ["inf", "nan", ".5", "1.", "1e", "1.2.3", "3V3", "e3"];
        for token in tokens {
            assert_eq!(parse(token).unwrap(), [sym(token)], "{token}");
        }
    }

    fn error(message: &str, line: usize, column: usize) -> ParseError {
        ParseError {
            message: message.into(),
            line,
            column,
        }
    }

    #[test]
    fn an_unmatched_closing_paren_is_an_error() {
        assert_eq!(parse("a)"), Err(error("unexpected ')'", 1, 2)));
    }

    #[test]
    fn an_unclosed_list_is_reported_at_its_opening_paren() {
        assert_eq!(parse("x\n  (a (b)"), Err(error("unclosed list", 2, 3)));
        // The innermost unclosed list is reported.
        assert_eq!(parse("(a (b (c)"), Err(error("unclosed list", 1, 4)));
    }

    #[test]
    fn an_unterminated_string_is_reported_at_its_opening_quote() {
        assert_eq!(
            parse("x\n  (s \"abc"),
            Err(error("unterminated string", 2, 6))
        );
    }

    #[test]
    fn columns_count_characters_not_bytes() {
        assert_eq!(parse("(Ω))"), Err(error("unexpected ')'", 1, 4)));
    }

    #[test]
    fn the_error_display_names_line_and_column() {
        let err = parse("(a").unwrap_err();
        assert_eq!(err.to_string(), "unclosed list at line 1, column 1");
    }
}

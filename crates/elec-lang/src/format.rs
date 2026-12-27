//! The layout of `.ecl` code: each line indented by the blocks it is in, no
//! space at the ends of lines, no runs of empty lines. What is within a line
//! stays as it is, for people line things up.

use crate::lexer::{Token, lex};

const INDENT: &str = "    ";

/// `text` laid out. Its meaning is the same: only space around lines changes.
pub fn format(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    // Whether the line goes on with a chain or a list of the last one.
    let mut goes_on = false;
    let mut empty = 0;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            empty += 1;
            continue;
        }
        if empty > 0 && !out.is_empty() && !line.starts_with('}') && !out.ends_with("{\n") {
            out.push('\n');
        }
        empty = 0;
        // Brackets in strings and comments are not among the tokens.
        let (tokens, _) = lex(line);
        let closing =
            tokens.iter().take_while(|t| matches!(t, Token::RBrace | Token::RParen)).count();
        let joined = goes_on || matches!(tokens.first(), Some(Token::DashDash));
        let level = depth.saturating_sub(closing) + usize::from(joined && closing == 0);
        for _ in 0..level {
            out.push_str(INDENT);
        }
        out.push_str(line);
        out.push('\n');
        for token in &tokens {
            match token {
                Token::LBrace | Token::LParen => depth += 1,
                Token::RBrace | Token::RParen => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        // A line that is only a comment does not end a chain.
        if let [.., last, Token::Eof] = tokens.as_slice() {
            goes_on = matches!(last, Token::DashDash | Token::Comma);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_indented_by_their_blocks() {
        let code = "\n\nR1   =  10k   # kept  \n\n\n\ncircuit a {\n\n  input in\n in -- R1 --\n out\n\n}\nboard {\nrules {\nvia 1mm }\n }";
        let wanted = "R1   =  10k   # kept\n\ncircuit a {\n    input in\n    in -- R1 --\n        out\n}\nboard {\n    rules {\n        via 1mm }\n}\n";
        assert_eq!(format(code), wanted);
        assert_eq!(format(wanted), wanted, "once is enough");
    }

    #[test]
    fn brackets_in_strings_and_comments_do_not_count() {
        let code = "D1 = led \"{\"  # {\nR1 = 1k\n";
        assert_eq!(format(code), code);
    }

    #[test]
    fn the_examples_are_laid_out_already() {
        for path in ["blinker/main.ecl", "blinker/chips.ecl", "sensor/main.ecl", "sensor/lib/filters.ecl"] {
            let path = format!("{}/../../examples/{path}", env!("CARGO_MANIFEST_DIR"));
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(format(&text), text, "{path}");
        }
    }

    #[test]
    fn the_meaning_stays() {
        let code = "a -- (R1,\nR2 -- C1\n) --\nb\nR1, R2 =\t1k\nC1 = 1uF\n";
        let plain = |text: &str| -> Vec<String> {
            lex(text).0.iter().map(|token| token.describe()).collect()
        };
        assert_eq!(plain(&format(code)), plain(code));
    }
}

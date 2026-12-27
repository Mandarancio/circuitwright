//! Reading an answer: the text, and the files it has new versions of.

/// A part of an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Text(String),
    Code {
        /// The file this is the whole new text of; none for an example.
        file: Option<String>,
        text: String,
        /// Whether the block has ended.
        closed: bool,
    },
}

/// Takes an answer apart, also one that is still being written.
pub fn pieces(answer: &str) -> Vec<Piece> {
    let answer = without_thoughts(answer);
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut code: Option<(Option<String>, String)> = None;
    for line in answer.split_inclusive('\n') {
        let fence = line.trim().strip_prefix("```");
        code = match (code.take(), fence) {
            (None, Some(head)) => {
                push_text(&mut pieces, &mut text);
                Some((file_in(head), String::new()))
            }
            (None, None) => {
                text += line;
                None
            }
            (Some((file, body)), Some("")) => {
                pieces.push(block(file, body, true));
                None
            }
            (Some((file, body)), _) => Some((file, body + line)),
        };
    }
    push_text(&mut pieces, &mut text);
    if let Some((file, body)) = code {
        pieces.push(block(file, body, false));
    }
    pieces
}

/// The files an answer has new versions of, with their whole text.
pub fn changes(answer: &str) -> Vec<(String, String)> {
    let mut changes: Vec<(String, String)> = Vec::new();
    for piece in pieces(answer) {
        if let Piece::Code { file: Some(file), text, closed: true } = piece {
            // A model that thinks again writes a file twice.
            changes.retain(|change| change.0 != file);
            changes.push((file, text));
        }
    }
    changes
}

/// The answer with the text of files taken out, except for their names: to
/// remind a model of what it said.
pub fn shortened(answer: &str) -> String {
    let mut short = String::new();
    for piece in pieces(answer) {
        if !short.is_empty() {
            short += "\n\n";
        }
        match piece {
            Piece::Text(text) => short += &text,
            Piece::Code { file: Some(file), .. } => {
                short += &format!("(Here was a new version of {file}.)");
            }
            Piece::Code { text, .. } => short += &format!("```ecl\n{text}```"),
        }
    }
    short
}

fn push_text(pieces: &mut Vec<Piece>, text: &mut String) {
    let trimmed = std::mem::take(text).trim().to_owned();
    if !trimmed.is_empty() {
        pieces.push(Piece::Text(trimmed));
    }
}

fn block(file: Option<String>, mut text: String, closed: bool) -> Piece {
    // The name may be in a comment that is the first line.
    let named = || {
        let name = text.lines().next()?.trim().strip_prefix('#')?.trim();
        (name.ends_with(".ecl") && !name.contains(' ')).then(|| name.to_owned())
    };
    let file = file.or_else(named);
    if closed && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    Piece::Code { file, text, closed }
}

/// The file named after a fence, in any of the ways models do that.
fn file_in(head: &str) -> Option<String> {
    head.split(|c: char| c.is_whitespace() || "=\"'`:()[]{},".contains(c))
        .find(|word| word.ends_with(".ecl") && *word != ".ecl")
        .map(str::to_owned)
}

/// The answer without what a model thought aloud before it.
fn without_thoughts(answer: &str) -> &str {
    let Some(thoughts) = answer.trim_start().strip_prefix("<think>") else {
        return answer;
    };
    thoughts.split_once("</think>").map_or("", |parts| parts.1)
}

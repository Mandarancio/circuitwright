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
    /// The model wants a tool used.
    Call { call: Call, closed: bool },
}

/// A tool to be used, as a model asks for it: a block that begins with
/// ```` ```use ```` and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    /// What follows the tool's name.
    pub name: String,
    pub text: String,
}

/// Takes an answer apart, also one that is still being written.
pub fn pieces(answer: &str) -> Vec<Piece> {
    let answer = without_thoughts(answer);
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut code: Option<(&str, String)> = None;
    for line in answer.split_inclusive('\n') {
        let fence = line.trim().strip_prefix("```");
        code = match (code.take(), fence) {
            (None, Some(head)) => {
                push_text(&mut pieces, &mut text);
                Some((head, String::new()))
            }
            (None, None) => {
                text += line;
                None
            }
            (Some((head, body)), Some("")) => {
                pieces.push(block(head, body, true));
                None
            }
            (Some((head, body)), _) => Some((head, body + line)),
        };
    }
    push_text(&mut pieces, &mut text);
    if let Some((head, body)) = code {
        pieces.push(block(head, body, false));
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

/// The tools that an answer asks for.
pub fn calls(answer: &str) -> Vec<Call> {
    let calls = pieces(answer).into_iter();
    calls.filter_map(|piece| if let Piece::Call { call, closed: true } = piece { Some(call) } else { None }).collect()
}

/// The answer up to the last tool it asks for: what comes after is only made
/// up, for the model has not seen yet what comes of that.
pub fn until_calls(answer: &str) -> &str {
    let body = without_thoughts(answer);
    let start = answer.len() - body.len();
    let (mut at, mut end) = (start, None);
    let mut inside = None;
    for line in body.split_inclusive('\n') {
        at += line.len();
        inside = match (inside, line.trim().strip_prefix("```")) {
            (None, Some(head)) => Some(call_in(head).is_some()),
            (Some(call), Some("")) => {
                if call {
                    end = Some(at);
                }
                None
            }
            (inside, _) => inside,
        };
    }
    end.map_or(answer, |end| &answer[..end])
}

/// What a model thought aloud before its answer, where it is in the text.
pub fn thoughts(answer: &str) -> &str {
    let Some(thoughts) = answer.trim_start().strip_prefix("<think>") else { return "" };
    thoughts.split_once("</think>").map_or(thoughts, |parts| parts.0).trim()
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
            Piece::Call { call, .. } => short += &format!("(Here you used {}.)", call.tool),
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

fn call_in(head: &str) -> Option<(String, String)> {
    let mut words = head.trim().strip_prefix("use")?.split([' ', ':']).filter(|word| !word.is_empty());
    head.trim()[3..].starts_with([' ', ':']).then_some(())?;
    Some((words.next()?.to_string(), words.next().unwrap_or_default().to_string()))
}

fn block(head: &str, mut text: String, closed: bool) -> Piece {
    if let Some((tool, name)) = call_in(head) {
        return Piece::Call { call: Call { tool, name, text }, closed };
    }
    let file = file_in(head);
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

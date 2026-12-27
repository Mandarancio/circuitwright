//! What a model is told: the language, the project as it is now, and the
//! talk so far, as much as there is room for.

use crate::Message;
use crate::answer::shortened;

/// The guide to the language, which no model has seen.
const GUIDE: &str = include_str!("../../../docs/language.md");

const RULES: &str = "\
You are the assistant in Circuitwright, a program for designing electronics. The \
user describes circuits in the `.ecl` language, explained below, and sees the \
schematic, the board and the simulation that follow from the code. With each \
question you get the project's files as they are now.

Answer briefly and in the user's language. Say so when you are not sure: a \
wrong value can destroy parts.

When the user wants something changed or made, write the whole new text of \
each file that changes in a block that begins with ```ecl and the name of the \
file, like this:

```ecl main.ecl
VCC = 5V
R1 = 10k
VCC -- R1 -- GND
```

The user sees the difference and takes it or not. So:
- Write the file from its first line to its last. Never leave out lines or put \
a remark such as \"rest unchanged\" in their place: they would be deleted.
- Change only what was asked for, and keep the comments and the order.
- Use only what the guide below explains, and only parts and nets that are \
there or that you add.
- If the file has a `board`, place new parts in it, clear of the others.
- Say in a sentence or two what you changed and why, before the block.

When the user only asks a question, answer in words. For a short example use a \
block without a file name.
";

/// The project as it is now.
#[derive(Debug, Clone, Default)]
pub struct Project {
    /// The files and their text, the one in the editor first.
    pub files: Vec<(String, String)>,
    /// What else is known, under a heading each, the most useful first.
    pub notes: Vec<(String, String)>,
}

/// A question and its answer.
#[derive(Debug, Clone)]
pub struct Exchange {
    pub question: String,
    pub answer: String,
}

/// About how many tokens a text has. Code has shorter ones than prose, so
/// this is on the safe side.
fn tokens(text: &str) -> usize {
    text.len() / 3 + 4
}

/// The messages for `question`, in a context of `context` tokens. What does
/// not fit is left out: the oldest talk, then notes, then files that are not
/// in the editor. An error when even the rest is too much.
pub fn messages(
    project: &Project,
    past: &[Exchange],
    question: &str,
    context: usize,
) -> Result<Vec<Message>, String> {
    let system = format!("{RULES}\n---\n\n{GUIDE}");
    // An answer may be as long as the file it changes, and has to fit too.
    let open = project.files.first();
    let answer = open.map_or(0, |file| tokens(&file.1)).max(context / 8) + 300;
    let fixed = answer + tokens(&system) + tokens(question) + 50;
    let mut room = context.saturating_sub(fixed);
    if let Some((name, text)) = open
        && context < fixed + tokens(text) + 20
    {
        return Err(format!(
            "The model's context of {context} tokens is too small for {name}, which needs \
             about {}. Set a larger one, or split the file.",
            fixed + tokens(text) + 20,
        ));
    }
    let mut take = |text: &str| {
        let size = tokens(text);
        let fits = size <= room;
        if fits {
            room -= size;
        }
        fits
    };

    let mut now = String::from("The project now:\n");
    let mut left_out = Vec::new();
    for (name, text) in &project.files {
        let end = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        let block = format!("\n```ecl {name}\n{text}{end}```\n");
        if take(&block) {
            now += &block;
        } else {
            left_out.push(name.as_str());
        }
    }
    if !left_out.is_empty() {
        now += &format!("\nLeft out for want of room: {}\n", left_out.join(", "));
    }
    for (title, text) in &project.notes {
        let note = format!("\n{title}:\n{}\n", text.trim_end());
        if take(&note) {
            now += &note;
        }
    }

    let mut talk = Vec::new();
    for (age, exchange) in past.iter().rev().enumerate() {
        // The files are in the message anyway, so older versions only take
        // room. The latest may not have been taken, and still be meant.
        let answer = match age {
            0 => exchange.answer.clone(),
            _ => shortened(&exchange.answer),
        };
        let fits = take(&format!("{}{answer}", exchange.question));
        if !fits {
            break;
        }
        talk.push(Message::assistant(answer));
        talk.push(Message::user(exchange.question.clone()));
    }
    talk.reverse();

    let mut messages = vec![Message::system(system)];
    messages.extend(talk);
    messages.push(Message::user(format!("{now}\n---\n\n{question}")));
    Ok(messages)
}

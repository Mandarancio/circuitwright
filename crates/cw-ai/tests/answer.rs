//! What is read out of an answer, and what a model is told.

use cw_ai::answer::{Call, Piece, calls, changes, pieces, shortened, thoughts, until_calls};
use cw_ai::diff::{Line, diff};
use cw_ai::prompt::{Exchange, Project, messages};

#[test]
fn a_block_named_after_a_file_is_a_change_and_others_are_not() {
    let answer = "Like this:\n\n```ecl main.ecl\nR1 = 10k\n```\nor\n```ecl\nR2 = 1k\n```\n";
    assert_eq!(
        pieces(answer),
        [
            Piece::Text("Like this:".into()),
            Piece::Code { file: Some("main.ecl".into()), text: "R1 = 10k\n".into(), closed: true },
            Piece::Text("or".into()),
            Piece::Code { file: None, text: "R2 = 1k\n".into(), closed: true },
        ]
    );
    assert_eq!(changes(answer), [("main.ecl".to_string(), "R1 = 10k\n".to_string())]);
}

#[test]
fn the_name_is_found_however_a_model_writes_it() {
    for head in ["```ecl lib/a.ecl", "```ecl:lib/a.ecl", "```lib/a.ecl", "```ecl title=\"lib/a.ecl\"", "``` ecl `lib/a.ecl`"] {
        assert_eq!(changes(&format!("{head}\nx\n```"))[0].0, "lib/a.ecl", "{head}");
    }
    assert_eq!(changes("```ecl\n# main.ecl\nR1 = 1k\n```")[0].0, "main.ecl");
}

#[test]
fn a_block_that_is_not_finished_is_no_change() {
    assert_eq!(changes("```ecl main.ecl\nR1 = 10k\n"), []);
    assert!(matches!(&pieces("```ecl main.ecl\nR1")[0], Piece::Code { closed: false, .. }));
}

#[test]
fn the_last_version_of_a_file_counts() {
    let answer = "```ecl main.ecl\na\n```\nNo, better:\n```ecl main.ecl\nb\n```";
    assert_eq!(changes(answer), [("main.ecl".to_string(), "b\n".to_string())]);
}

#[test]
fn thoughts_are_not_part_of_the_answer() {
    assert_eq!(pieces("<think>\n```ecl main.ecl\nx\n```\n</think>\nYes."), [Piece::Text("Yes.".into())]);
    assert_eq!(pieces("<think>still at it"), []);
}

#[test]
fn a_block_can_ask_for_a_tool() {
    let call = |tool: &str, name: &str, text: &str| Call { tool: tool.into(), name: name.into(), text: text.into() };
    let answer = "Let me look.\n```use search\nNE555 pdf\n```\n```use propose_rule ne555\nabout = \"x\"\n```\n";
    let made_up = format!("{answer}It says 5 V.\n");
    assert_eq!(calls(&made_up), [call("search", "", "NE555 pdf\n"), call("propose_rule", "ne555", "about = \"x\"\n")]);
    assert_eq!(until_calls(&made_up), answer);
    assert_eq!(shortened("```use search\nx\n```"), "(Here you used search.)");
    // One that is still being written, or is none.
    assert_eq!(calls("```use search\nNE5"), []);
    assert_eq!(calls("```user\nx\n```\n```ecl\nR1 = 1k\n```"), []);
    assert_eq!(calls("<think>\n```use search\nx\n```\n</think>Yes."), []);
    assert_eq!(until_calls("Yes."), "Yes.");
    assert_eq!((thoughts("<think>\nHm\n</think>Yes."), thoughts("<think>Hm"), thoughts("Yes.")), ("Hm", "Hm", ""));
}

#[test]
fn a_diff_has_the_changed_lines_and_a_few_around_them() {
    let old: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    let new = old.replace("line 10\n", "line ten\n");
    let hunks = diff(&old, &new);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].first_line, 8);
    assert_eq!(
        hunks[0].lines,
        [
            Line::Same("line 8".into()),
            Line::Same("line 9".into()),
            Line::Gone("line 10".into()),
            Line::New("line ten".into()),
            Line::Same("line 11".into()),
            Line::Same("line 12".into()),
        ]
    );
    assert!(diff(&old, &old).is_empty());
}

fn project() -> Project {
    Project {
        files: vec![
            ("main.ecl".into(), "R1 = 10k\n".into()),
            ("lib.ecl".into(), "circuit x {}\n".into()),
        ],
        notes: vec![("Problems".into(), "line 1: oh no".into())],
    }
}

#[test]
fn a_model_gets_the_language_the_files_and_the_notes() {
    let messages = messages(&project(), &[], "why?", 16_000).unwrap();
    assert_eq!(messages.len(), 2);
    assert!(messages[0].content.contains("The `.ecl` language"), "the guide");
    let asked = &messages[1].content;
    for part in ["```ecl main.ecl\nR1 = 10k\n```", "lib.ecl", "oh no", "why?"] {
        assert!(asked.contains(part), "{part}\n{asked}");
    }
}

#[test]
fn old_talk_goes_first_when_the_room_is_short() {
    let talk = |n: usize| Exchange { question: format!("question {n}"), answer: "word ".repeat(1500) };
    let past: Vec<Exchange> = (0..8).map(talk).collect();
    // Enough for the guide, however it grows, and for some of the talk.
    let room = messages(&project(), &[], "why?", 60_000).unwrap()[0].content.len() / 3 + 4_500;
    let short = messages(&project(), &past, "why?", room).unwrap();
    let all: String = short.iter().map(|message| message.content.as_str()).collect();
    assert!(all.contains("question 7") && !all.contains("question 0"));
    assert!(all.contains("R1 = 10k"));
    assert!(all.len() < room * 4);
    let long = messages(&project(), &past, "why?", 60_000).unwrap();
    assert_eq!(long.len(), 2 + 16);
}

#[test]
fn a_file_that_does_not_fit_is_said_and_not_cut() {
    let mut project = project();
    project.files[0].1 = "R1 = 10k\n".repeat(20_000);
    let error = messages(&project, &[], "why?", 8_000).unwrap_err();
    assert!(error.contains("main.ecl"), "{error}");
    // One that is not open is left out, and the model knows.
    let mut project = self::project();
    project.files[1].1 = "circuit x {}\n".repeat(20_000);
    let messages = messages(&project, &[], "why?", 8_000).unwrap();
    assert!(messages[1].content.contains("Left out for want of room: lib.ecl"));
}

#[test]
fn a_small_context_gets_less_of_the_guide_before_it_is_refused() {
    let mut project = project();
    let system = |project: &Project, question: &str, context: usize| {
        messages(project, &[], question, context).map(|messages| messages[0].content.clone())
    };
    let whole = system(&project, "why?", 65_536).unwrap();
    assert!(!whole.contains("were left out"));
    let small = system(&project, "why?", 8_192).unwrap();
    assert!(small.len() < whole.len() * 2 / 3 && small.contains("were left out: "));
    assert!(!small.contains("use guide"), "no tools with so little room");
    assert!(system(&project, "why?", 16_384).unwrap().contains("get the section with `use guide`"));
    assert!(system(&project, "How do I make a 50 ohm track?", 8_192).unwrap().contains("### Impedance"));
    // A file that did not fit beside the whole guide.
    project.files[0].1 = "R1 = 10k\n".repeat(700);
    assert!(system(&project, "place it on the board", 8_192).is_ok());
}

#[test]
fn old_versions_of_files_are_not_repeated() {
    let answer = "Here:\n```ecl main.ecl\nR1 = 22k\n```";
    let past = |n: usize| Exchange { question: format!("q{n}"), answer: answer.into() };
    let messages = messages(&project(), &[past(0), past(1)], "why?", 60_000).unwrap();
    assert!(!messages[2].content.contains("22k") && messages[2].content.contains("main.ecl"));
    assert!(messages[4].content.contains("22k"), "the latest is what `it` is about");
}

//! The colours of code: which part of the text is what. What these look like is
//! the window's.

use std::ops::Range;
use std::sync::OnceLock;

use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};
use tree_sitter_language::LanguageFn;

use crate::language::LANGUAGES;

unsafe extern "C" {
    fn tree_sitter_ecl() -> *const ();
}

const ECL: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_ecl) };
const ECL_COLOURS: &str = include_str!("../../../grammars/tree-sitter-ecl/queries/highlights.scm");
const VERILOG_COLOURS: &str = include_str!("../queries/systemverilog.scm");

/// What a piece of code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Colour {
    Comment,
    Keyword,
    /// A word that goes with a keyword: `at`, `within`.
    Word,
    /// What is for the preprocessor, and attributes.
    Directive,
    Text,
    Number,
    Type,
    Function,
    Constant,
    /// A member, or the pin of a part.
    Member,
    Sign,
}

/// What the grammars call the pieces. Of these that is taken which has most of
/// its own name, so that `keyword.return` is a `keyword`.
const NAMES: [(&str, Colour); 29] = [
    ("comment", Colour::Comment),
    ("keyword", Colour::Keyword),
    ("keyword.operator", Colour::Word),
    ("keyword.directive", Colour::Directive),
    ("keyword.import", Colour::Directive),
    ("attribute", Colour::Directive),
    ("string.special", Colour::Directive),
    ("function.macro", Colour::Directive),
    ("string", Colour::Text),
    ("character", Colour::Text),
    ("escape", Colour::Constant),
    ("string.escape", Colour::Constant),
    ("number", Colour::Number),
    ("boolean", Colour::Number),
    ("type", Colour::Type),
    ("module", Colour::Type),
    ("constructor", Colour::Type),
    ("function", Colour::Function),
    ("constant", Colour::Constant),
    ("constant.builtin", Colour::Constant),
    ("variable.builtin", Colour::Constant),
    ("label", Colour::Constant),
    ("property", Colour::Member),
    ("variable.member", Colour::Member),
    ("operator", Colour::Sign),
    ("punctuation", Colour::Sign),
    ("delimiter", Colour::Sign),
    ("type.builtin", Colour::Type),
    ("type.definition", Colour::Function),
];

/// How a language is read, made when it is first needed: that takes some
/// milliseconds.
fn reader(id: &str) -> Option<&'static HighlightConfiguration> {
    static READERS: [OnceLock<Option<HighlightConfiguration>>; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];
    let place = LANGUAGES.iter().position(|language| language.id == id)?;
    let make = || {
        let (language, colours) = match id {
            "ecl" => (ECL, ECL_COLOURS.to_string()),
            "c" => (tree_sitter_c::LANGUAGE, tree_sitter_c::HIGHLIGHT_QUERY.to_string()),
            // That of C++ has only what C does not.
            "cpp" => (tree_sitter_cpp::LANGUAGE, format!("{}\n{}", tree_sitter_c::HIGHLIGHT_QUERY, tree_sitter_cpp::HIGHLIGHT_QUERY)),
            "rust" => (tree_sitter_rust::LANGUAGE, tree_sitter_rust::HIGHLIGHTS_QUERY.to_string()),
            "verilog" => (tree_sitter_systemverilog::LANGUAGE, VERILOG_COLOURS.to_string()),
            "vhdl" => (tree_sitter_vhdl::LANGUAGE, tree_sitter_vhdl::HIGHLIGHTS_QUERY.to_string()),
            "cmake" => (tree_sitter_cmake::LANGUAGE, tree_sitter_cmake::HIGHLIGHTS_QUERY.to_string()),
            "toml" => (tree_sitter_toml_ng::LANGUAGE, tree_sitter_toml_ng::HIGHLIGHTS_QUERY.to_string()),
            _ => return None,
        };
        // Some are written for Neovim. What they say of spelling would stand for
        // the colour, and its patterns are not known here; those used are
        // regular expressions as well.
        let colours = colours.replace("@nospell", "").replace("@spell", "").replace("#lua-match?", "#match?");
        let mut reader = HighlightConfiguration::new(language.into(), id, &colours, "", "").ok()?;
        reader.configure(&NAMES.map(|(name, _)| name));
        Some(reader)
    };
    READERS[place].get_or_init(make).as_ref()
}

/// The pieces of `code` that have a colour, in order and without overlaps. Code
/// with mistakes has colours too. None for a language that is not known.
pub fn colours(language: &str, code: &str) -> Vec<(Range<usize>, Colour)> {
    let Some(reader) = reader(language) else { return Vec::new() };
    let mut highlighter = Highlighter::new();
    let Ok(events) = highlighter.highlight(reader, code.as_bytes(), None, None, |_| None) else { return Vec::new() };
    let (mut pieces, mut within): (Vec<(Range<usize>, Colour)>, Vec<Colour>) = (Vec::new(), Vec::new());
    for event in events {
        match event {
            Ok(HighlightEvent::HighlightStart(highlight)) => within.push(NAMES[highlight.0].1),
            Ok(HighlightEvent::HighlightEnd) => _ = within.pop(),
            Ok(HighlightEvent::Source { start, end }) => {
                let Some(colour) = within.last().copied().filter(|_| start < end) else { continue };
                match pieces.last_mut() {
                    Some((before, same)) if before.end == start && *same == colour => before.end = end,
                    _ => pieces.push((start..end, colour)),
                }
            }
            Err(_) => break,
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each of some words is.
    fn of(language: &str, code: &str, words: &[(&str, Option<Colour>)]) {
        let pieces = colours(language, code);
        for (word, wanted) in words {
            let at = code.find(word).unwrap();
            let found = pieces.iter().find(|(range, _)| range.contains(&at)).map(|(_, colour)| *colour);
            assert_eq!(found, *wanted, "{language}: {word} in {pieces:?}");
        }
    }

    #[test]
    fn each_language_has_its_colours() {
        use Colour::*;
        for language in LANGUAGES {
            assert!(reader(language.id).is_some(), "{}", language.name);
        }
        of("c", "#include <stdio.h>\nint main(void) { return 42; } // yes\n", &[
            ("#include", Some(Keyword)), ("<stdio", Some(Text)), ("int", Some(Type)), ("main", Some(Function)), ("return", Some(Keyword)),
            ("42", Some(Number)), ("// yes", Some(Comment)),
        ]);
        of("cpp", "class Lamp { int x = 1; };\n", &[("class", Some(Keyword)), ("Lamp", Some(Type)), ("1", Some(Number))]);
        of("rust", "fn main() { let a = \"b\"; }\n", &[("fn", Some(Keyword)), ("main", Some(Function)), ("\"b\"", Some(Text))]);
        of("verilog", "module top(input wire clk);\n  always @(posedge clk) x <= 8'hff; // on\nendmodule\n", &[
            ("module", Some(Keyword)), ("input", Some(Keyword)), ("always", Some(Keyword)), ("8'hff", Some(Number)), ("// on", Some(Comment)),
        ]);
        of("vhdl", "entity top is\n  port (clk : in std_logic);\nend entity; -- it\n", &[("entity", Some(Keyword)), ("std_logic", Some(Type)), ("-- it", Some(Comment))]);
        of("cmake", "# first\nproject(lamp C) # it\nif(WIN32)\nendif()\n", &[("project", Some(Function)), ("if(", Some(Keyword)), ("# first", Some(Comment)), ("# it", Some(Comment))]);
        of("toml", "[a]\nb = \"c\" # d\n", &[("\"c\"", Some(Text)), ("# d", Some(Comment)), ("b", Some(Member))]);
    }

    #[test]
    fn circuit_code() {
        use Colour::*;
        let code = "part ne555 {\n    left 2 TRIG\n}\nU1 = ne555 pkg=0603\nV3 -- U1.TRIG\nboard \"b\" {\n    place U1 at 1, 2\n}\n";
        of("ecl", code, &[
            ("part", Some(Keyword)), ("ne555", Some(Function)), ("left", Some(Keyword)), ("2", Some(Number)), ("pkg", Some(Directive)),
            ("TRIG\nboard", Some(Member)), ("V3", None), ("\"b\"", Some(Text)), ("place", Some(Keyword)), ("at", Some(Word)),
        ]);
        // The kind of a part, and a name that is a keyword elsewhere.
        of("ecl", "net = ne555\nR1 = led red\nboard -- net", &[("net", None), ("ne555", Some(Type)), ("led", Some(Type)), ("board", None)]);
        // Half of a line has its colours too.
        of("ecl", "place U1 at\nR1 = \"10k\nrun 5ms", &[("place", Some(Keyword)), ("at", Some(Word)), ("run", Some(Keyword)), ("5ms", Some(Number))]);
    }

    /// It is done again at each letter that is typed.
    #[test]
    fn a_long_file_is_quick() {
        let code = "module a(input wire clk, output reg [7:0] q);\n  always @(posedge clk) q <= q + 8'd1; // on\nendmodule\n".repeat(700);
        colours("verilog", "");
        let begun = std::time::Instant::now();
        assert!(colours("verilog", &code).len() > 10_000);
        eprintln!("2100 lines: {:?}", begun.elapsed());
        assert!(begun.elapsed().as_secs() < 5);
    }

    #[test]
    fn the_language_of_a_file() {
        let of = |path: &str| crate::language_of(path.as_ref()).map(|language| language.id);
        assert_eq!(of("fw/CMakeLists.txt"), Some("cmake"));
        assert_eq!(of("fw/main.c"), Some("c"));
        assert_eq!(of("RTL/TOP.SV"), Some("verilog"));
        assert_eq!(of("notes.txt"), None);
        assert_eq!(crate::Language::named("C++").map(|language| language.id), Some("cpp"));
    }

    /// Our own grammar reads all the code that comes with the program.
    #[test]
    fn the_grammar_reads_the_examples() {
        fn files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() { files(&path, found) } else if path.extension().is_some_and(|ending| ending == "ecl") { found.push(path) }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut found = Vec::new();
        files(&root.join("examples"), &mut found);
        let mut codes: Vec<(String, String)> = found.iter().map(|path| (path.display().to_string(), std::fs::read_to_string(path).unwrap())).collect();
        let guide = std::fs::read_to_string(root.join("docs/language.md")).unwrap();
        codes.extend(guide.split("```ecl\n").skip(1).map(|rest| ("the guide".to_string(), rest.split("```").next().unwrap().to_string())));
        assert!(codes.len() > 30);
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&ECL.into()).unwrap();
        for (name, code) in codes {
            let tree = parser.parse(&code, None).unwrap();
            assert!(!tree.root_node().has_error(), "{name}: {}", tree.root_node().to_sexp());
        }
    }
}

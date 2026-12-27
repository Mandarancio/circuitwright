//! The guide and the example must be right about the language.

use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn every_piece_of_code_in_the_guide_is_read() {
    let guide = std::fs::read_to_string(root().join("docs/language.md")).unwrap();
    let pieces: Vec<&str> =
        guide.split("```ecl\n").skip(1).map(|rest| rest.split("```").next().unwrap()).collect();
    assert!(pieces.len() >= 7);
    for piece in pieces {
        let (_, problems, _) = elec_lang::parse(piece);
        assert!(problems.is_empty(), "{problems:?}\n{piece}");
    }
}

#[test]
fn the_first_and_the_parts_example_lower() {
    let guide = std::fs::read_to_string(root().join("docs/language.md")).unwrap();
    for piece in guide.split("```ecl\n").skip(1).take(2) {
        let (document, _, _) = elec_lang::parse(piece.split("```").next().unwrap());
        elec_doc::lower(&document).unwrap_or_else(|error| panic!("{error}\n{piece}"));
    }
}

#[test]
fn the_example_project_has_no_problems() {
    let dir = root().join("examples/sensor");
    for entry in ["main.ecl", "lib/filters.ecl"] {
        let project = elec_lang::project::resolve(&dir.join(entry), &dir);
        assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
        let lowered = elec_doc::lower(&project.document).unwrap_or_else(|error| panic!("{error}"));
        assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
        if let Some(board) = lowered.board {
            assert_eq!(board.footprints.len(), 9);
            let wrong: Vec<String> = elec_pcb::run_drc(&board, 0.1, 0.15)
                .into_iter()
                .flat_map(|check| check.violations)
                .map(|violation| violation.to_string())
                .collect();
            assert!(wrong.is_empty(), "{wrong:?}");
        }
    }
}

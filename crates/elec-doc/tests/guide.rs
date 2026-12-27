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
fn the_example_projects_have_no_problems() {
    let kicad = elec_pcb::library::pads("Package_DIP:DIP-8_W7.62mm").is_ok();
    for (project, entry, parts) in
        [("sensor", "main.ecl", 9), ("sensor", "lib/filters.ecl", 0), ("blinker", "main.ecl", 8)]
    {
        let dir = root().join("examples").join(project);
        let project = elec_lang::project::resolve(&dir.join(entry), &dir);
        assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
        let lowered = elec_doc::lower(&project.document).unwrap_or_else(|error| panic!("{error}"));
        // The footprints named are KiCad's.
        let told = |w: &&elec_lang::Diagnostic| kicad || !w.message.contains("footprint");
        let warnings: Vec<_> = lowered.warnings.iter().filter(told).collect();
        assert!(warnings.is_empty(), "{warnings:?}");
        let Some(board) = lowered.board else {
            assert_eq!(parts, 0);
            continue;
        };
        assert_eq!(board.footprints.len(), parts);
        assert!(!kicad || elec_pcb::ratsnest(&board).is_empty(), "all is routed");
        let wrong: Vec<String> = elec_pcb::run_drc(&board, 0.1, 0.15)
            .into_iter()
            .flat_map(|check| check.violations)
            .map(|violation| violation.to_string())
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}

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
        let (_, problems, _) = cw_lang::parse(piece);
        assert!(problems.is_empty(), "{problems:?}\n{piece}");
    }
}

/// Those in the other guides too, and the board of the tutorial is sound.
#[test]
fn the_code_in_the_other_guides_is_right() {
    let mut whole = 0;
    for entry in std::fs::read_dir(root().join("docs")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let guide = std::fs::read_to_string(&path).unwrap();
        for piece in guide.split("```ecl\n").skip(1).map(|rest| rest.split("```").next().unwrap()) {
            let (document, problems, _) = cw_lang::parse(piece);
            assert!(problems.is_empty(), "{}: {problems:?}\n{piece}", path.display());
            if path.ends_with("getting-started.md") && piece.contains("VBAT = ") && piece.contains("board {") {
                let lowered = cw_doc::lower(&document).unwrap();
                assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
                assert!(cw_pcb::ratsnest(lowered.board.as_ref().unwrap()).is_empty());
                whole += 1;
            }
        }
    }
    assert_eq!(whole, 1);
}

#[test]
fn the_first_and_the_parts_example_lower() {
    let guide = std::fs::read_to_string(root().join("docs/language.md")).unwrap();
    for piece in guide.split("```ecl\n").skip(1).take(2) {
        let (document, _, _) = cw_lang::parse(piece.split("```").next().unwrap());
        cw_doc::lower(&document).unwrap_or_else(|error| panic!("{error}\n{piece}"));
    }
}

/// Every rule in the guide to them can be read, with the words of its
/// `names.toml`.
#[test]
fn the_rules_in_their_guide_are_read() {
    let guide = std::fs::read_to_string(root().join("docs/rules.md")).unwrap();
    let folder = std::env::temp_dir().join(format!("cw-guide-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(folder.join("rules")).unwrap();
    let pieces: Vec<&str> =
        guide.split("```toml\n").skip(1).map(|piece| piece.split("```").next().unwrap()).collect();
    assert_eq!(pieces.len(), 3);
    for (number, piece) in pieces.iter().enumerate() {
        let name = if piece.starts_with("[interface") { "names".into() } else { format!("rule-{number}") };
        std::fs::write(folder.join("rules").join(format!("{name}.toml")), piece).unwrap();
    }
    let rules = cw_doc::Rules::of(&folder);
    assert!(rules.wrong.is_empty(), "{:?}", rules.wrong);
    assert!(rules.interfaces().any(|name| name == "can"));
    for rule in &cw_doc::Rules::built_in().all {
        let language = std::fs::read_to_string(root().join("docs/language.md")).unwrap();
        assert!(language.contains(&format!("`{}`", rule.name)), "{} is not in the guide", rule.name);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_example_projects_have_no_problems() {
    let kicad = cw_pcb::library::footprint("Package_DIP:DIP-8_W7.62mm").is_ok();
    for (project, entry, has_board) in
        [("sensor", "main.ecl", true), ("button", "main.ecl", false), ("sensor", "lib/filters.ecl", false), ("blinker", "main.ecl", true)]
    {
        let dir = root().join("examples").join(project);
        let project = cw_lang::project::resolve(&dir.join(entry), &dir);
        assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
        let lowered = cw_doc::lower(&project.document).unwrap_or_else(|error| panic!("{error}"));
        // The footprints named are KiCad's.
        let told = |w: &&cw_lang::Diagnostic| kicad || !w.message.contains("footprint");
        let warnings: Vec<_> = lowered.warnings.iter().filter(told).collect();
        assert!(warnings.is_empty(), "{warnings:?}");
        let texts: Vec<&str> = project.texts.iter().map(String::as_str).collect();
        assert_eq!(cw_doc::lint(&lowered, &texts, cw_doc::Rules::built_in()), []);
        let Some(board) = lowered.board else {
            assert!(!has_board);
            continue;
        };
        // Every part is on the board.
        let supply = |id: &str| id.starts_with("elec-seed:power:");
        let on_sheet = |item: &&cw_core::schematic::Item| {
            matches!(item, cw_core::schematic::Item::Symbol(symbol) if !supply(&symbol.lib_id))
        };
        let parts = lowered.schematic.items.iter().filter(on_sheet).count();
        assert_eq!(board.footprints.len(), parts);
        assert!(!kicad || cw_pcb::ratsnest(&board).is_empty(), "all is routed");
        let wrong: Vec<String> = cw_pcb::run_drc(&board, 0.1, 0.15)
            .into_iter()
            .flat_map(|check| check.violations)
            .map(|violation| violation.to_string())
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}

/// The instruments, whose boards take too long to route here: their code has no
/// problems, and only the three parts of the barrier touch both grounds.
#[test]
fn the_instrument_is_isolated() {
    if cw_kicad::installed::symbol("MCU_RaspberryPi:RP2354A").is_err() {
        return;
    }
    let entries = ["daq", "quad"].map(|name| ["main.ecl", "lib/frontend.ecl"].map(|entry| (name, entry)));
    for (name, entry) in entries.into_iter().flatten() {
        let dir = root().join("examples").join(name);
        let project = cw_lang::project::resolve(&dir.join(entry), &dir);
        assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
        let lowered = cw_doc::lower_unrouted(&project.document).unwrap_or_else(|e| panic!("{e}"));
        assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
        let Some(board) = lowered.board else { continue };
        let net = |name: &str| board.nets.iter().find(|net| net.name == name).unwrap().index;
        let (usb, analog) = (net("GND"), net("GNDA"));
        let on = |part: &cw_pcb::Footprint, net| part.pads.iter().any(|pad| pad.net == net);
        let both = board.footprints.iter().filter(|part| on(part, usb) && on(part, analog));
        let mut both: Vec<&str> = both.map(|part| part.reference.as_str()).collect();
        both.sort_unstable();
        assert_eq!(both, ["U4", "U5", "U6"]);
    }
}

#[test]
fn the_guide_names_every_standard_board() {
    let guide = include_str!("../../../docs/language.md");
    for format in cw_pcb::FORMATS {
        // The modules of the DIN rail are given as a range.
        let named = guide.contains(&format!("`{}", format.name));
        assert!(named || ["din_2", "din_3", "din_4", "din_5"].contains(&format.name), "{}", format.name);
    }
}

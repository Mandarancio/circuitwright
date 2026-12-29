//! Rules that are suggested: they do nothing until they are approved.

use std::path::PathBuf;

use cw_build::{Design, rules};

const RULE: &str = "about = \"a chip without a bead\"\nmessage = \"no bead at {pins}\"\n\
    [[pin]]\npart = \"chip\"\nrole = \"supply\"\n[needs]\npart = \"inductor\"\n";

fn project() -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cw-suggest-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let code = "part chip { left 1 A, 2 B\n top 8 VCC\n bottom 4 GND }\nVCC = 5V\nU1 = chip\nC1 = 100nF\n\
                VCC -- U1.VCC\nU1.GND -- GND\nVCC -- C1 -- GND\nU1.A -- U1.B\n";
    std::fs::write(folder.join("main.ecl"), code).unwrap();
    folder.join("main.ecl")
}

fn broken(entry: &std::path::Path) -> Vec<String> {
    let problems = Design::open(entry).problems;
    problems.into_iter().map(|problem| problem.rule.unwrap_or(problem.message)).collect()
}

#[test]
fn a_suggested_rule_waits_for_approval() {
    let entry = project();
    assert_eq!(broken(&entry), [""; 0]);
    let suggestion = rules::propose(&entry, "bead", RULE).unwrap();
    assert!(!suggestion.replaces);
    assert_eq!(broken(&entry), [""; 0], "it is only suggested");

    let waiting = rules::suggestions(&entry, &rules::of(&entry));
    assert_eq!(waiting.len(), 1);
    let design = Design::open(&entry);
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let rule = waiting[0].rule.as_ref().unwrap();
    let would = rules::trial(design.lowered.as_ref().unwrap(), &texts, &rules::of(&entry), rule);
    assert!(would.len() == 1 && would[0].message.contains("no bead at `VCC`"), "{would:?}");

    // Not what the user has not seen.
    assert!(rules::approve(&entry, "bead", Some("something else")).unwrap_err().contains("changed"));
    rules::approve(&entry, "bead", Some(RULE)).unwrap();
    assert_eq!(broken(&entry), ["bead"]);
    assert!(rules::suggestions(&entry, &rules::of(&entry)).is_empty());
    assert!(rules::approve(&entry, "bead", None).is_err(), "it is approved already");

    // Another version replaces it only once that is approved too.
    assert!(rules::propose(&entry, "bead", &RULE.replace("inductor", "capacitor")).unwrap().replaces);
    assert_eq!(broken(&entry), ["bead"]);
    rules::reject(&entry, "bead").unwrap();
    assert_eq!(broken(&entry), ["bead"]);
    std::fs::remove_dir_all(entry.parent().unwrap()).unwrap();
}

#[test]
fn only_a_sound_rule_can_be_suggested_and_only_here() {
    let entry = project();
    let folder = entry.parent().unwrap();
    assert!(rules::propose(&entry, "bead", "about = 3").unwrap_err().contains("line 1"));
    for name in ["../bead", "names", "", "Bead", "a/b", "proposed/x"] {
        assert!(rules::propose(&entry, name, RULE).is_err(), "{name}");
        assert!(rules::approve(&entry, name, None).is_err(), "{name}");
        assert!(rules::reject(&entry, name).is_err(), "{name}");
    }
    assert!(!folder.join("rules").exists());
    #[cfg(unix)]
    {
        let away = folder.with_extension("away");
        std::fs::create_dir(&away).unwrap();
        std::os::unix::fs::symlink(&away, folder.join("rules")).unwrap();
        assert!(rules::propose(&entry, "bead", RULE).unwrap_err().contains("leads out"));
        std::fs::remove_dir_all(&away).unwrap();
    }
    std::fs::remove_dir_all(folder).unwrap();
}

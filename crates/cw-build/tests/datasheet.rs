//! A data sheet read by a stand-in for a language model.

#[path = "../../cw-ai/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use common::{Server, ollama};
use cw_ai::Provider;
use cw_build::{Design, behaviours, datasheet, draft, reference, rules};

const CODE: &str = "part AP2112K { left 1 VIN, 3 EN\n right 5 VOUT\n bottom 2 GND }\nVCC = 5V\nU7 = AP2112K\n\
    VCC -- (U7.VIN, U7.EN)\nU7.GND -- GND\nR1 = 1k\nU7.VOUT -- R1 -- GND\n";

const PAGES: [&str; 3] = [
    "AP2112 600mA LDO regulator with enable",
    "Typical application. An input capacitor of at least 1uF ceramic must be connected from VIN to ground. \
     The output capacitor on VOUT is 2.2uF, a ceramic one placed close to the pin.",
    "Package dimensions and ordering information",
];

/// A PDF with a line of text on each page.
fn pdf(pages: &[&str]) -> Vec<u8> {
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string()];
    let kids: Vec<String> = (0..pages.len()).map(|page| format!("{} 0 R", 4 + 2 * page)).collect();
    objects.push(format!("<< /Type /Pages /Count {} /Kids [{}] >>", pages.len(), kids.join(" ")));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    for (number, page) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 2000 200] /Contents {} 0 R \
             /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * number
        ));
        let text = format!("BT /F1 8 Tf 20 100 Td ({page}) Tj ET");
        objects.push(format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()));
    }
    let mut file = String::from("%PDF-1.4\n");
    let mut places = Vec::new();
    for (number, object) in objects.iter().enumerate() {
        places.push(file.len());
        file += &format!("{} 0 obj\n{object}\nendobj\n", number + 1);
    }
    let start = file.len();
    file += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for place in &places {
        file += &format!("{place:010} 00000 n \n");
    }
    file += &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    file.into_bytes()
}

fn project() -> (PathBuf, PathBuf) {
    let folder = std::env::temp_dir().join(format!("cw-sheet-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("main.ecl"), CODE).unwrap();
    std::fs::write(folder.join("ap2112.pdf"), pdf(&PAGES)).unwrap();
    (folder.join("main.ecl"), folder.join("ap2112.pdf"))
}

fn poppler() -> bool {
    std::process::Command::new("pdftotext").arg("-v").output().is_ok()
}

fn model(server: &Server) -> Provider {
    Provider { url: server.url.clone(), model: "stand-in".into(), ..Provider::default() }
}

fn extract(entry: &Path, file: &Path, server: &Server) -> Result<datasheet::Extracted, String> {
    datasheet::extract(entry, &model(server), file, None, None, &AtomicBool::new(false))
}

const ANSWER: &str = r#"<think>{"rules": "not this"}</think>Here it is:
```json
{"rules": [
 {"pins": ["vin"], "part": "capacitor", "to": "ground", "min": "1 uF", "typ": null, "max": null, "page": 1,
  "quote": "An input capacitor of at least 1uF ceramic must be con-nected from VIN"},
 {"pins": ["VOUT"], "part": "capacitor", "to": "ground", "min": null, "typ": "2.2µF", "max": null, "page": 2,
  "quote": "The output capacitor on VOUT is 2.2uF"},
 {"pins": ["EN"], "part": "resistor", "to": "supply", "min": "100k", "typ": null, "max": null, "page": 2,
  "quote": "EN needs a pull-up resistor of 100k"},
 {"pins": ["BYPASS"], "part": "capacitor", "to": "ground", "page": 2, "quote": "a ceramic one placed close to the pin"},
 {"pins": ["VOUT"], "part": "capacitor", "to": "ground", "min": "47uF", "page": 2,
  "quote": "a ceramic one placed close to the pin"},
 {"pins": ["VIN"], "part": "inductor", "to": "signal", "page": 3, "quote": null}
]}
```"#;

#[test]
fn what_the_text_bears_out_waits_for_approval() {
    if !poppler() {
        return;
    }
    let (entry, file) = project();
    let server = Server::new(vec![ollama(&[ANSWER])]);
    let done = extract(&entry, &file, &server).unwrap();
    assert_eq!(done.chip.reference, "U7", "it is found by the first page");
    assert_eq!(done.proposed, ["ap2112k-vin-capacitor", "ap2112k-vout-capacitor"]);
    let left_out = done.read.left_out.join("\n");
    assert_eq!(done.read.left_out.len(), 4, "{left_out}");
    for why in ["pull-up resistor of 100k” is not in", "no pin `BYPASS`", "47uF is not on page 2", "quotes no sentence"] {
        assert!(left_out.contains(why), "{why}: {left_out}");
    }
    // Only the page that matters goes out, with its drawing.
    assert_eq!((done.read.pages, done.read.pictures), (vec![2], vec![2]));
    let asked = server.asked().join("");
    assert!(asked.contains("VIN, EN, VOUT, GND") && asked.contains("\"images\"") && !asked.contains("Package"));

    let known = rules::of(&entry);
    let waiting = rules::suggestions(&entry, &known);
    let first = waiting[0].rule.as_ref().unwrap();
    assert!(first.why.contains("ap2112.pdf, page 2: “An input capacitor"), "the right page: {}", first.why);
    assert!(waiting[0].text.contains("value = [\"1uF\", \"any\"]"), "{}", waiting[0].text);
    assert!(waiting[1].text.contains("value = [\"1.1uF\", \"4.4uF\"]"), "{}", waiting[1].text);
    let problems = || {
        let all = Design::open_unrouted(&entry).problems.into_iter();
        all.filter_map(|problem| problem.rule).filter(|rule| rule.starts_with("ap2112k")).count()
    };
    assert_eq!(problems(), 0);
    rules::approve(&entry, "ap2112k-vin-capacitor", None).unwrap();
    assert_eq!(problems(), 1);
    std::fs::remove_dir_all(entry.parent().unwrap()).unwrap();
}

#[test]
fn a_model_that_sees_nothing_or_answers_wrongly_gets_another_try() {
    if !poppler() {
        return;
    }
    let (entry, file) = project();
    let blind = (400, r#"{"error": "this model does not support images"}"#.to_string());
    let from_drawing = r#"{"rules": [{"pins": ["VOUT"], "part": "capacitor", "to": "ground", "page": 2, "quote": null}]}"#;
    let server = Server::new(vec![blind, ollama(&["Certainly!"]), ollama(&[from_drawing])]);
    let done = extract(&entry, &file, &server).unwrap();
    // It saw no drawing, so it cannot have read one.
    assert!(done.proposed.is_empty() && done.read.pictures.is_empty(), "{done:?}");
    assert_eq!(server.asked().len(), 3);

    let server = Server::new(vec![ollama(&[from_drawing])]);
    let done = extract(&entry, &file, &server).unwrap();
    assert_eq!(done.proposed.len(), 1);
    assert!(done.read.findings[0].why.contains("which nothing confirms"));

    let server = Server::new(vec![(401, r#"{"error": "no key"}"#.into()), (401, r#"{"error": "no key"}"#.into())]);
    assert!(extract(&entry, &file, &server).unwrap_err().contains("no key"));
    std::fs::remove_dir_all(entry.parent().unwrap()).unwrap();
}

#[test]
fn mistakes_are_told() {
    if !poppler() {
        return;
    }
    let (entry, file) = project();
    assert!(datasheet::pages(&entry).is_err() && datasheet::pages(Path::new("/nothing.pdf")).is_err());
    let pages = datasheet::pages(&file).unwrap();
    assert_eq!(pages.len(), 3);
    let lowered = Design::open_unrouted(&entry).lowered;
    let other = ["Some other chip".to_string()];
    let error = datasheet::chip(lowered.as_ref(), None, &other).unwrap_err();
    assert!(error.contains("AP2112K"), "{error}");
    assert!(datasheet::chip(lowered.as_ref(), Some("u7"), &other).is_ok());
    assert!(datasheet::chip(lowered.as_ref(), Some("U99"), &other).is_err());
    assert_eq!(datasheet::page_numbers("3-5, 9").unwrap(), [3, 4, 5, 9]);
    for wrong in ["", "5-3", "a", "0", "1-99999999"] {
        assert!(datasheet::page_numbers(wrong).is_err(), "{wrong}");
    }
    std::fs::remove_dir_all(entry.parent().unwrap()).unwrap();
}

#[test]
fn a_reference_design_tells_the_same_as_code_and_for_kicad() {
    let (entry, _) = project();
    let folder = entry.parent().unwrap();
    let good = folder.join("good.ecl");
    std::fs::write(&good, format!("{CODE}C1 = 1uF\nVCC -- C1 -- GND\nC2 = 2.2uF\nU7.VOUT -- C2 -- GND\n")).unwrap();
    let learnt = reference::learn(&good, None).unwrap();
    let (names, refused) = datasheet::propose(&entry, &learnt.findings);
    assert!(refused.is_empty() && names.contains(&"ap2112k-vin-capacitor".to_string()), "{names:?} {refused:?}");
    assert!(reference::learn(&good, Some("U1")).is_err());
    assert!(reference::learn(&folder.join("ap2112.pdf"), None).is_err());

    // The same design as KiCad has it.
    let lowered = Design::open_unrouted(&good).lowered.unwrap();
    let sheet = cw_kicad::sch::write_schematic(&cw_build::export::sheet(&lowered, "good"));
    let path = folder.join("good.kicad_sch");
    std::fs::write(&path, sheet).unwrap();
    let files = || std::fs::read_dir(folder).unwrap().count();
    let before = files();
    let kicad = reference::learn(&path, None).unwrap();
    assert_eq!(files(), before, "nothing is written beside a design that is only read");
    let short = |learnt: &reference::Learnt| -> Vec<_> {
        let one = |f: &cw_doc::learn::Finding| (f.pins.clone(), f.part.clone(), f.to.clone(), f.least.clone());
        learnt.findings.iter().map(one).collect()
    };
    assert_eq!(short(&kicad), short(&learnt));
    assert!(short(&kicad).iter().any(|found| found.0 == ["VIN"]), "and not the pin that is held high");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_data_sheet_is_fetched_into_the_project_even_from_a_page_about_it() {
    use cw_parts::web::Reach;
    let (entry, _) = project();
    let folder = entry.parent().unwrap().to_path_buf();
    let sheet = String::from_utf8(pdf(&["A data sheet"])).unwrap();
    let page = r#"<a href="/ds/AP2112.pdf">Data sheet</a>"#.to_string();
    let web = Server::new(vec![(200, page), (200, sheet.clone()), (200, sheet.clone()), (200, format!("{sheet} ")), (200, "<p>no</p>".into())]);
    let address = format!("{}/product", web.url);
    assert!(datasheet::fetch(&entry, &address, None, Reach::Internet).unwrap_err().contains("local network"));
    let first = datasheet::fetch(&entry, &address, None, Reach::Anywhere).unwrap();
    assert_eq!(first, folder.join("datasheets/AP2112.pdf"));
    // The same one again, and another of that name.
    let direct = format!("{}/ds/AP2112.pdf", web.url);
    assert_eq!(datasheet::fetch(&entry, &direct, None, Reach::Anywhere).unwrap(), first);
    let other = datasheet::fetch(&entry, &direct, None, Reach::Anywhere).unwrap();
    assert_eq!(other, folder.join("datasheets/AP2112-2.pdf"));
    let error = datasheet::fetch(&entry, &address, Some("../../x"), Reach::Anywhere).unwrap_err();
    assert!(error.contains("page of the web"), "{error}");
}

/// A sensor whose registers a language model lists, some of them made up.
#[test]
fn a_model_is_drafted_with_what_to_compare() {
    if !poppler() {
        return;
    }
    let (entry, file) = project();
    std::fs::write(&entry, "part TMP102 { left 1 SDA, 2 SCL, 3 ADD0\n right 4 VDD, 5 GND }\nU2 = TMP102\nU2.GND -- GND\n").unwrap();
    let pages = [
        "TMP102 digital temperature sensor",
        "I2C address. With ADD0 at ground the slave address is 1001000. Register map: 0x00 Temperature Register, read only, \
         0x01 Configuration Register, read/write, reset value 60A0h",
        "Package dimensions and ordering information",
    ];
    std::fs::write(&file, pdf(&pages)).unwrap();
    let answer = r#"{"about": "Temperature sensor", "bus": "I2C", "address": "0x48", "pins": {"sda": "SDA", "scl": "scl"},
        "inputs": [{"name": "temperature", "unit": "°C", "min": -40, "max": 125, "start": 25}, {"name": "Bad name", "min": 0, "max": 1}],
        "registers": [
        {"number": "0x00", "about": "Temperature", "bits": 16, "start": null, "read": "floor(temperature / 0.0625) * 16", "page": 1,
         "quote": "0x00 Temperature Register, read only"},
        {"number": 1, "about": "Configuration", "bits": 16, "start": "0x60A0", "write": true, "page": 2, "quote": "0x01 Configuration Register, read/write"},
        {"number": "0x10", "bits": 16, "read": "open(\"/etc/passwd\")", "page": 2, "quote": "0x01 Configuration Register"},
        {"number": "0x03", "bits": 16, "start": "0x4B00", "page": 2, "quote": "0x01 Configuration Register"},
        {"number": "0x0F", "start": "0x33", "page": 2, "quote": "WHO_AM_I register with a fixed value"},
        {"number": "0x05", "bits": 12, "page": 2, "quote": "0x01 Configuration Register"}]}"#;
    let server = Server::new(vec![ollama(&["I see."]), ollama(&[answer])]);
    let done = draft::extract(&entry, &model(&server), &file, None, None, &AtomicBool::new(false)).unwrap();
    let text = &done.draft.text;
    assert_eq!((done.draft.name.as_str(), &done.pages), ("tmp102", &vec![2]));
    assert!(!server.asked().join("").contains("Package dimensions"), "only the page that matters goes out");
    let left_out = done.left_out.join("\n");
    for why in ["“WHO_AM_I register with a fixed value” is not in", "12 bits are not", "`Bad name`", "register 0x10"] {
        assert!(left_out.contains(why), "{why}: {left_out}");
    }
    assert!(text.contains("page 2: “0x00 Temperature Register, read only”") && text.contains("read = "), "{text}");
    assert!(!text.contains("read = \"open"), "{text}");
    let checks = done.draft.checks().join("\n");
    for check in ["the address by how its pins", "start of register 0x03: page 2 does not show 0x4B00", "in bits there, it is 0x02", "register 0x10 is missing", "the formula of register 0x00, with"] {
        assert!(checks.contains(check), "{check}: {checks}");
    }
    assert!(!checks.contains("0x48") && !checks.contains("0x60A0"), "what the page shows needs no look: {checks}");

    // It waits, and nothing uses it until the user says so.
    assert!(entry.with_file_name("models").join("proposed/tmp102.toml").exists());
    let lowered = Design::open_unrouted(&entry).lowered.unwrap();
    assert_eq!(behaviours::lines(&lowered, "tmp102"), ["behaviour U2 \"models/tmp102.toml\""]);
    assert!(behaviours::approve(&entry, "tmp102", Some("another")).is_err());
    behaviours::approve(&entry, "tmp102", Some(text)).unwrap();
    let code = std::fs::read_to_string(&entry).unwrap() + "behaviour U2 \"models/tmp102.toml\"\n";
    std::fs::write(&entry, code).unwrap();
    let design = Design::open_unrouted(&entry);
    assert!(design.problems.iter().all(|problem| !problem.message.contains("toml")), "{:?}", design.problems);
    assert!(behaviours::lines(design.lowered.as_ref().unwrap(), "tmp102").is_empty());

    // Nothing that the text bears out is no model.
    let server = Server::new(vec![ollama(&[r#"{"bus": "i2c", "address": "0x48", "registers": []}"#])]);
    let failed = draft::extract(&entry, &model(&server), &file, None, None, &AtomicBool::new(false));
    assert!(failed.unwrap_err().contains("no registers"));
    std::fs::remove_dir_all(entry.parent().unwrap()).unwrap();
}

//! Makes the symbols this program brings along from those of KiCad's own
//! libraries: `cargo run -p cw-kicad --example seed > <the file>`.
//!
//! KiCad's libraries are under CC-BY-SA 4.0, with an exception for designs
//! that use them; `src/seed_symbols.rs` says so where they are used.

use cw_kicad::sexpr::{Sexp, parse, write};

/// The library and the symbol, and the name it gets here.
const WANTED: [(&str, &str); 15] = [
    ("Device", "R"),
    ("Device", "R_Pack04"),
    ("Device", "C"),
    ("Device", "L"),
    ("Device", "D"),
    ("Device", "D_Schottky"),
    ("Device", "LED"),
    ("Device", "Q_NPN"),
    ("Device", "R_Potentiometer"),
    ("Switch", "SW_Push"),
    ("Switch", "SW_SPST"),
    ("Connector_Generic", "Conn_01x02"),
    ("power", "GND"),
    ("power", "VCC"),
    ("power", "PWR_FLAG"),
];

/// The pins that KiCad numbers by letter; as on a BC547.
const NUMBERS: [(&str, &str); 3] = [("C", "1"), ("B", "2"), ("E", "3")];

fn head(node: &Sexp) -> Option<&str> {
    match node {
        Sexp::List(items) => match items.first() {
            Some(Sexp::Symbol(name)) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// What draws a symbol; its descriptions and default fields stay behind.
fn strip(node: &Sexp, transistor: bool) -> Sexp {
    let Sexp::List(items) = node else { return node.clone() };
    if transistor && head(node) == Some("number") {
        let number = |item: &Sexp| match item {
            Sexp::String(letter) => {
                let known = NUMBERS.iter().find(|known| known.0 == letter);
                Sexp::String(known.map_or(letter.as_str(), |known| known.1).to_string())
            }
            other => other.clone(),
        };
        return Sexp::List(items.iter().map(number).collect());
    }
    let kept = items.iter().filter(|item| !matches!(head(item), Some("property" | "embedded_fonts")));
    Sexp::List(kept.map(|item| strip(item, transistor)).collect())
}

fn main() {
    let folder = std::env::var("KICAD_SYMBOL_DIR").unwrap_or("/usr/share/kicad/symbols".into());
    let word = |text: &str| Sexp::Symbol(text.into());
    let text = |text: &str| Sexp::String(text.into());
    let mut out = vec![word("kicad_symbol_lib")];
    let first = std::fs::read_to_string(format!("{folder}/Device.kicad_sym")).expect("KiCad's symbols");
    let Sexp::List(first) = &parse(&first).expect("a library")[0] else { panic!("a library") };
    out.extend(first.iter().filter(|item| head(item) == Some("version")).cloned());
    out.push(Sexp::List(vec![word("generator"), text("circuitwright")]));
    for (library, name) in WANTED {
        let file = std::fs::read_to_string(format!("{folder}/{library}.kicad_sym")).expect(library);
        let Sexp::List(items) = &parse(&file).expect(library)[0] else { panic!("{library}") };
        let named = |item: &&Sexp| match item {
            Sexp::List(items) => head(item) == Some("symbol") && items.get(1) == Some(&text(name)),
            _ => false,
        };
        out.push(strip(items.iter().find(named).expect(name), name == "Q_NPN"));
    }
    println!("{}", write(&[Sexp::List(out)]));
}

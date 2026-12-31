//! Makes the footprints this program brings along from KiCad's libraries:
//! `cargo run -p cw-pcb --example seed_footprints > <the file>`.
//!
//! KiCad's libraries are under CC-BY-SA 4.0, with an exception for designs
//! that use them; `src/library.rs` says so where they are used.

use cw_kicad::sexpr::{Sexp, parse, write};

/// The kinds of part that have a size of chip.
const CHIPS: [&str; 5] = ["Resistor_SMD:R", "Capacitor_SMD:C", "Inductor_SMD:L", "LED_SMD:LED", "Diode_SMD:D"];
const SIZES: [&str; 5] = ["0402_1005Metric", "0603_1608Metric", "0805_2012Metric", "1206_3216Metric", "1210_3225Metric"];
/// The other usual ones, and those of `examples/blinker`.
const OTHERS: [&str; 11] = [
    "Diode_SMD:D_SOD-123",
    "Resistor_SMD:R_Array_Convex_4x0603",
    "Package_TO_SOT_THT:TO-92_Inline",
    "Button_Switch_THT:SW_PUSH_6mm",
    "Button_Switch_THT:SW_DIP_SPSTx01_Slide_6.7x4.1mm_W7.62mm_P2.54mm_LowProfile",
    "Potentiometer_THT:Potentiometer_Bourns_3296W_Vertical",
    "Package_DIP:DIP-8_W7.62mm",
    "Resistor_THT:R_Axial_DIN0207_L6.3mm_D2.5mm_P7.62mm_Horizontal",
    "Capacitor_THT:CP_Radial_D5.0mm_P2.50mm",
    "Capacitor_THT:C_Disc_D3.0mm_W1.6mm_P2.50mm",
    "LED_THT:LED_D5.0mm",
];

/// Whether something of a footprint is worth keeping.
fn kept(node: &Sexp) -> bool {
    let Sexp::List(items) = node else { return true };
    !matches!(items.first(), Some(Sexp::Symbol(name)) if ["uuid", "embedded_fonts", "tedit"].contains(&name.as_str()))
}

fn strip(node: &Sexp) -> Sexp {
    match node {
        Sexp::List(items) => Sexp::List(items.iter().filter(|item| kept(item)).map(strip).collect()),
        other => other.clone(),
    }
}

fn main() {
    let folder = std::env::var("KICAD_FOOTPRINT_DIR").unwrap_or("/usr/share/kicad/footprints".into());
    let chips = CHIPS.iter().flat_map(|chip| SIZES.iter().map(move |size| format!("{chip}_{size}")));
    let headers = (1..=12).map(|pins| format!("Connector_PinHeader_2.54mm:PinHeader_1x{pins:02}_P2.54mm_Vertical"));
    let mut out = Vec::new();
    for id in chips.chain(headers).chain(OTHERS.map(String::from)) {
        let (library, name) = id.split_once(':').expect("an id");
        let text = std::fs::read_to_string(format!("{folder}/{library}.pretty/{name}.kicad_mod")).expect(&id);
        let mut parsed = parse(&text).expect(&id);
        let Sexp::List(items) = strip(&parsed.remove(0)) else { panic!("{id}") };
        let mut items = items;
        items[1] = Sexp::String(id);
        out.push(Sexp::List(items));
    }
    println!("{}", write(&out));
}

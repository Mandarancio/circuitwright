//! Draws the schematic of a project of code, and each part of it, as SVG:
//! `cargo run -p cw-app --example sheets -- examples/daq/main.ecl <folder>`

use std::fmt::Write as _;
use std::path::Path;

use cw_app::drawing::{Align, Drawing, Ink, Level, Primitive};
use cw_core::geometry::Point;
use cw_core::schematic::{Item, Schematic};
use cw_kicad::sch::LibSymbol;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [entry, folder] = args.as_slice() else { panic!("give a file of code and a folder") };
    let (entry, folder) = (Path::new(entry), Path::new(folder));
    let project = cw_lang::project::resolve(entry, entry.parent().unwrap_or(Path::new(".")));
    let started = std::time::Instant::now();
    let lowered = cw_doc::lower_unrouted(&project.document).unwrap_or_else(|e| panic!("{e}"));
    println!("read and drawn in {:.0?}", started.elapsed());
    std::fs::create_dir_all(folder).expect("a folder to write to");
    let write = |name: &str, schematic: &Schematic, library: &[LibSymbol]| {
        let (text, about) = svg(schematic, library);
        std::fs::write(folder.join(format!("{name}.svg")), text).expect("written");
        println!("{name}: {about}");
    };
    write("whole", &lowered.schematic, &lowered.library);
    for (index, section) in lowered.sections.iter().enumerate() {
        let sheet = cw_doc::draw_section(&project.document, &section.part, &section.parts, &lowered.netlist)
            .unwrap_or_else(|e| panic!("{e}"));
        write(&format!("part-{index}"), &sheet.schematic, &lowered.library);
    }
}

/// The picture, and what there is on it.
fn svg(schematic: &Schematic, library: &[LibSymbol]) -> (String, String) {
    let drawing = Drawing::new(schematic, library);
    let bounds = drawing.bounds();
    let (x, y) = (bounds.min.x.0 - 5.0, bounds.min.y.0 - 5.0);
    let (wide, high) = (bounds.max.x.0 - x + 5.0, bounds.max.y.0 - y + 5.0);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{x} {y} {wide} {high}\" \
         width=\"{:.0}\"><rect x=\"{x}\" y=\"{y}\" width=\"{wide}\" height=\"{high}\" fill=\"white\"/>\n",
        wide * 5.0
    );
    for element in drawing.elements() {
        let ink = match element.ink {
            Ink::Wire | Ink::Junction => "#080",
            Ink::Field => "#066",
            Ink::Label(_) => "#a00",
            _ => "#820",
        };
        for primitive in &element.primitives {
            let fill = |fill: bool| if fill { ink } else { "none" };
            let _ = match primitive {
                Primitive::Path { points, closed, width, .. } => {
                    let points: Vec<String> =
                        points.iter().map(|p| format!("{},{}", p.x.0, p.y.0)).collect();
                    let shape = if *closed { "polygon" } else { "polyline" };
                    writeln!(
                        out,
                        "<{shape} points=\"{}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\"{width}\"/>",
                        points.join(" ")
                    )
                }
                Primitive::Circle { centre, radius, width, fill: inside } => writeln!(
                    out,
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{radius}\" fill=\"{}\" stroke=\"{ink}\" stroke-width=\"{width}\"/>",
                    centre.x.0, centre.y.0, fill(inside.is_some() && element.ink == Ink::Junction)
                ),
                Primitive::Text(text) => {
                    let along = match text.anchor.along {
                        Align::Start => "start",
                        Align::End => "end",
                        _ => "middle",
                    };
                    let drop = match text.anchor.across {
                        Level::Middle => 0.35,
                        Level::Top => 0.8,
                        _ => 0.0,
                    } * text.size;
                    let letters = text.text.replace('&', "&amp;").replace('<', "&lt;");
                    let Point { x, y } = text.at;
                    writeln!(
                        out,
                        "<text transform=\"translate({} {}) rotate({})\" y=\"{drop}\" text-anchor=\"{along}\" \
                         font-family=\"sans-serif\" font-size=\"{}\" fill=\"{ink}\">{letters}</text>",
                        x.0, y.0, -text.angle, text.size * 1.1
                    )
                }
            };
        }
    }
    out += "</svg>\n";
    let wires: Vec<_> = schematic
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Wire(wire) => Some(wire),
            _ => None,
        })
        .collect();
    let legs = wires.iter().flat_map(|wire| wire.points.windows(2));
    let length: f64 = legs.map(|leg| (leg[0].x.0 - leg[1].x.0).hypot(leg[0].y.0 - leg[1].y.0)).sum();
    let labels = schematic.items.iter().filter(|item| matches!(item, Item::Label(_))).count();
    let about = format!(
        "{wide:.0} x {high:.0} mm, {} wires of {length:.0} mm in all, {labels} names and signs",
        wires.len()
    );
    (out, about)
}

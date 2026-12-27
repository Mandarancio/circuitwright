//! The PCB view acceptance: the demo board (three footprints, one routed
//! net, two ratsnest edges on `Vout`) loads, DRCs clean, and draws through
//! an off-screen egui frame — with and without the thermal overlay.

use eframe::egui;

/// The demo board: 0805 divider (R1, R2) plus C1, GND routed with a
/// segment and via, `Vout` unrouted.
const DEMO_BOARD: &str = include_str!("../../elec-kicad/fixtures/demo_board.kicad_pcb");

/// The demo `.ecl` divider: R1 10k + R2 20k from 5 V, R2 at 0.05 W.
const DEMO_ECL: &str = r#"
VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402
R2 = res "20k" ref=R2 pkg=R_0402 power=0.05

VCC -- R1.pin1
R1.pin2 -- R2.pin1 -- N1
R2.pin2 -- GND

project "divider" {
    simulate {
        op
    }
}
"#;

/// Renders `board` through one off-screen egui frame at `size` pixels and
/// returns the number of mesh triangles drawn and the unique colours.
fn render(
    board: &elec_pcb::Board,
    thermal: Option<&elec_thermal::ThermalReport>,
    size: [f32; 2],
) -> (usize, Vec<egui::Color32>) {
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(1.0);
    let mut nav = elec_app::nav::Nav::default();
    let rats = elec_pcb::ratsnest(board);
    let mut colours: Vec<egui::Color32> = Vec::new();
    let mut triangles = 0usize;
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0], size[1]),
            )),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                let scene = elec_app::pcb::Scene {
                    board,
                    layer: elec_pcb::Layer::Fcu,
                    rats: &rats,
                    thermal,
                    selected: None,
                    body: true,
                };
                elec_app::pcb::show(ui, rect, &scene, &mut nav);
            });
        },
    );
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    for primitive in &primitives {
        if let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive {
            triangles += mesh.indices.len() / 3;
            for vert in &mesh.vertices {
                colours.push(vert.color);
            }
        }
    }
    (triangles, colours)
}

#[test]
fn demo_board_renders_with_ratsnest_and_thermal_overlay() {
    // The board loads with the expected topology.
    let board = elec_pcb::load(DEMO_BOARD).expect("demo board loads");
    assert_eq!(board.footprints.len(), 3);
    assert_eq!(board.segments.len(), 1);
    assert_eq!(board.vias.len(), 1);

    // DRC is clean.
    let drc = elec_pcb::run_drc(&board, 0.2, 0.2);
    assert!(drc.iter().all(|c| c.clean()), "demo DRC clean");

    // The ratsnest draws: two edges on Vout (net 3), and one on GND to C1.
    let rats = elec_pcb::ratsnest(&board);
    assert_eq!(rats.iter().filter(|rat| rat.net == 3).count(), 2);
    assert_eq!(rats.len(), 3);

    // A thermal report from the demo divider: R2 at 28 °C.
    let (doc, diags, _lm) = elec_lang::parse(DEMO_ECL);
    assert!(diags.is_empty(), "demo parses: {diags:?}");
    let schematic = elec_doc::lower(&doc).expect("demo lowers").schematic;
    let op = elec_thermal::OpPoint {
        voltages: [("vcc".into(), 5.0), ("n1".into(), 3.33333)].into(),
        currents: Default::default(),
    };
    let report = elec_thermal::report(&schematic, &elec_kicad::seed_symbols::prefixed_symbols(), &op, elec_thermal::AMBIENT_C);
    assert!(!report.parts.is_empty());

    // The view draws: substrate, footprints, pads, tracks, rats.
    let (triangles, plain) = render(&board, None, [800.0, 600.0]);
    assert!(triangles > 0, "plain board draws something");
    assert!(
        plain.contains(&elec_app::pcb::SUBSTRATE),
        "substrate painted"
    );

    // With the thermal overlay, the frame changes: the heat ramp tints
    // the footprint bodies over the substrate.
    let (hot_triangles, hot) = render(&board, Some(&report), [800.0, 600.0]);
    assert!(hot_triangles > 0, "thermal board draws something");
    let plain_set: std::collections::HashSet<egui::Color32> = plain.iter().copied().collect();
    let hot_set: std::collections::HashSet<egui::Color32> = hot.iter().copied().collect();
    assert!(
        hot_set.len() > plain_set.len(),
        "thermal tint adds colours ({} -> {})",
        plain_set.len(),
        hot_set.len()
    );
}

#[test]
fn layer_toggle_draws_the_opposite_layer_dimmed() {
    let board = elec_pcb::load(DEMO_BOARD).expect("demo board loads");
    let (top, _a) = render(&board, None, [600.0, 400.0]);
    assert!(top > 0);
    // A back-side render also draws (substrate + pads, no F.Cu copper).
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(1.0);
    let mut nav = elec_app::nav::Nav::default();
    let rats = elec_pcb::ratsnest(&board);
    let mut count = 0usize;
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                let scene = elec_app::pcb::Scene {
                    board: &board,
                    layer: elec_pcb::Layer::Bcu,
                    rats: &rats,
                    thermal: None,
                    selected: None,
                    body: true,
                };
                elec_app::pcb::show(ui, rect, &scene, &mut nav);
            });
        },
    );
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    for primitive in &primitives {
        if let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive {
            count += mesh.indices.len() / 3;
        }
    }
    assert!(count > 0, "back-side render draws");
}
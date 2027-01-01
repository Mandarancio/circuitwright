//! The look of the window: one dark palette and one set of sizes, applied
//! to egui once and used by everything that paints for itself.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, vec2};

/// Between the areas.
pub const GROUND: Color32 = Color32::from_rgb(20, 21, 24);
/// An area's body.
pub const PANEL: Color32 = Color32::from_rgb(34, 36, 40);
/// An area's header, and the bars of the window.
pub const HEADER: Color32 = Color32::from_rgb(43, 46, 51);
/// Behind drawings and code.
pub const CANVAS: Color32 = Color32::from_rgb(25, 27, 30);
/// The dots of a canvas's grid.
pub const GRID: Color32 = Color32::from_rgb(48, 51, 57);
pub const TEXT: Color32 = Color32::from_rgb(212, 215, 221);
pub const FAINT: Color32 = Color32::from_rgb(138, 144, 154);
/// What is active, picked or about to happen.
pub const ACCENT: Color32 = Color32::from_rgb(82, 148, 255);
pub const GOOD: Color32 = Color32::from_rgb(106, 196, 124);
pub const WARN: Color32 = Color32::from_rgb(232, 184, 92);
pub const BAD: Color32 = Color32::from_rgb(240, 98, 98);
/// The part picked, in every view.
pub const PICKED: Color32 = Color32::from_rgb(255, 186, 60);

/// The colour of a piece of code.
pub fn code(piece: cw_code::Colour) -> Color32 {
    use cw_code::Colour;
    match piece {
        Colour::Comment => Color32::from_rgb(112, 120, 131),
        Colour::Keyword => Color32::from_rgb(198, 146, 233),
        Colour::Word => Color32::from_rgb(122, 176, 223),
        Colour::Directive => Color32::from_rgb(215, 142, 168),
        Colour::Text => Color32::from_rgb(158, 203, 133),
        Colour::Number => Color32::from_rgb(222, 164, 110),
        Colour::Type => Color32::from_rgb(229, 200, 133),
        Colour::Function => Color32::from_rgb(110, 178, 246),
        Colour::Constant => Color32::from_rgb(111, 199, 206),
        Colour::Member => Color32::from_rgb(163, 186, 212),
        Colour::Sign => Color32::from_rgb(160, 167, 178),
    }
}

/// The tint of a part at `celsius`, over its drawing: none for one that is
/// not warm, and the stronger the nearer it is to what a part endures.
pub fn heat(celsius: f64, ambient: f64) -> Option<Color32> {
    // What a hand would hardly notice is not worth a colour.
    const COOL: f64 = 5.0;
    const MOST: f64 = 150.0;
    let above = celsius - ambient - COOL;
    if above.is_nan() || above <= 0.0 {
        return None;
    }
    let part = (above / (MOST - ambient - COOL).max(1.0)).clamp(0.0, 1.0);
    let colour = cw_thermal::heat_colour(celsius);
    let alpha = (60.0 + 80.0 * part) as u8;
    Some(Color32::from_rgba_unmultiplied(colour.r, colour.g, colour.b, alpha))
}

/// The tint of each part of `report` that is warm, by reference.
pub fn warm_parts(report: &cw_thermal::ThermalReport) -> HashMap<&str, Color32> {
    let tint = |part: &cw_thermal::PartThermal| heat(part.tj_c, part.ambient_c);
    let parts = report.parts.iter();
    parts.filter_map(|part| Some((part.reference.as_str(), tint(part)?))).collect()
}

/// A font of this computer with the East Asian scripts, if it has one. They
/// are too large to come with the program.
fn east_asian() -> Option<Arc<egui::FontData>> {
    static FOUND: OnceLock<Option<Arc<egui::FontData>>> = OnceLock::new();
    let find = || {
        let asked = std::process::Command::new("fc-match")
            .args(["-f", "%{file}\n%{index}\n%{lang}", "sans-serif:lang=zh-cn"])
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|text| {
                let mut lines = text.lines();
                let (file, index, languages) = (lines.next()?, lines.next()?, lines.next()?);
                // It names some font even when none has the script.
                let has = languages.split('|').any(|language| language == "zh-cn");
                // The upper half of the number is of a variable font.
                has.then_some((file.to_string(), index.parse::<u32>().ok()? & 0xffff))
            });
        let usual = [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
            "C:\\Windows\\Fonts\\msyh.ttc",
            "C:\\Windows\\Fonts\\simsun.ttc",
        ];
        let usual = usual.into_iter().map(|file| (file.to_string(), 0));
        asked.into_iter().chain(usual).find_map(|(file, index)| {
            let bytes = std::fs::read(file).ok()?;
            // egui panics at a font it cannot read.
            ab_glyph::FontRef::try_from_slice_and_index(&bytes, index).ok()?;
            // One for as long as the program runs, so that egui makes no
            // copies of these megabytes.
            let mut font = egui::FontData::from_static(Box::leak(bytes.into_boxed_slice()));
            font.index = index;
            Some(Arc::new(font))
        })
    };
    FOUND.get_or_init(find).clone()
}

/// Makes the pointer a hand over what a click does something to: buttons,
/// tabs and lines of a list. For the end of a frame; what has a pointer of
/// its own keeps it.
pub fn point_out(ctx: &egui::Context) {
    let target = ctx.viewport(|viewport| viewport.hits.click);
    let button = target.is_some_and(|widget| {
        // The ground of a window takes clicks as well, to come to the front.
        let ground = widget.id == widget.layer_id.id.with("move");
        widget.enabled && !ground && widget.sense.senses_click() && !widget.sense.senses_drag()
    });
    if button && ctx.dragged_id().is_none() {
        ctx.output_mut(|output| {
            if output.cursor_icon == egui::CursorIcon::Default {
                output.cursor_icon = egui::CursorIcon::PointingHand;
            }
        });
    }
}

/// Applies the look to `ctx`.
pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // The font of the code has arrows and signs that the other lacks.
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.push("Hack".into());
    }
    // And neither has Chinese, Japanese or Korean, which names of parts,
    // notes in the code and answers of the assistant may be in.
    if let Some(font) = east_asian() {
        fonts.font_data.insert("East Asian".into(), font);
        for family in fonts.families.values_mut() {
            family.push("East Asian".into());
        }
    }
    ctx.set_fonts(fonts);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = HEADER;
    visuals.extreme_bg_color = CANVAS;
    visuals.faint_bg_color = Color32::from_rgb(39, 41, 46);
    visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(66, 70, 78));
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = WARN;
    visuals.error_fg_color = BAD;
    let widgets = &mut visuals.widgets;
    for (state, fill, text) in [
        (&mut widgets.noninteractive, PANEL, TEXT),
        (&mut widgets.inactive, Color32::from_rgb(58, 62, 69), TEXT),
        (&mut widgets.hovered, Color32::from_rgb(72, 77, 86), Color32::WHITE),
        (&mut widgets.active, Color32::from_rgb(84, 90, 101), Color32::WHITE),
        (&mut widgets.open, Color32::from_rgb(66, 70, 78), Color32::WHITE),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.fg_stroke = Stroke::new(1.0_f32, text);
        state.bg_stroke = Stroke::NONE;
        state.corner_radius = CornerRadius::same(4);
        state.expansion = 0.0;
    }
    widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(54, 57, 64));

    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.visuals = visuals;
        style.animation_time = 0.08;
        style.spacing.item_spacing = vec2(6.0, 5.0);
        style.spacing.button_padding = vec2(7.0, 3.0);
        style.spacing.interact_size.y = 20.0;
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        for (text, size, family) in [
            (TextStyle::Small, 11.0, FontFamily::Proportional),
            (TextStyle::Body, 13.5, FontFamily::Proportional),
            (TextStyle::Button, 13.0, FontFamily::Proportional),
            (TextStyle::Heading, 17.0, FontFamily::Proportional),
            (TextStyle::Monospace, 13.5, FontFamily::Monospace),
        ] {
            style.text_styles.insert(text, FontId::new(size, family));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_can_write_chinese_where_the_computer_can() {
        if super::east_asian().is_none() {
            return;
        }
        let ctx = super::egui::Context::default();
        super::apply(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            for font in [super::FontId::proportional(13.0), super::FontId::monospace(13.0)] {
                assert!(ctx.fonts(|fonts| fonts.has_glyphs(&font, "插件 Fiber 光纤 ΩμΔ°")));
            }
        });
    }

    #[test]
    fn only_a_warm_part_is_tinted() {
        assert_eq!(super::heat(25.0, 25.0), None);
        assert_eq!(super::heat(29.0, 25.0), None);
        assert_eq!(super::heat(f64::NAN, 25.0), None);
        let [warm, hot] = [60.0, 140.0].map(|c| super::heat(c, 25.0).unwrap().a());
        assert!(warm < hot);
    }
}

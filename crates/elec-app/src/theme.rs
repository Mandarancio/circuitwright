//! The look of the window: one dark palette and one set of sizes, applied
//! to egui once and used by everything that paints for itself.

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

/// Applies the look to `ctx`.
pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = HEADER;
    visuals.extreme_bg_color = CANVAS;
    visuals.faint_bg_color = Color32::from_rgb(39, 41, 46);
    visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(66, 70, 78));
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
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
        state.fg_stroke = Stroke::new(1.0, text);
        state.bg_stroke = Stroke::NONE;
        state.corner_radius = CornerRadius::same(4);
        state.expansion = 0.0;
    }
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(54, 57, 64));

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

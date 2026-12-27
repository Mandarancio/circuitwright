//! The window, as eframe runs it: all there is to it is
//! [`cw_app::host`].

use eframe::egui;
use cw_app::host::Host;
use cw_app::theme;

/// The window's size when it opens, in logical pixels.
const SIZE: [f32; 2] = [1440.0, 900.0];
/// The least it can be made.
const MIN_SIZE: [f32; 2] = [640.0, 400.0];

/// The name of the desktop entry, by which a desktop finds the icon.
const APP_ID: &str = "circuitwright";
/// The same icon for desktops that ask the window for it.
const ICON: &[u8] = include_bytes!("../../../assets/desktop/circuitwright.png");

/// Shows `host` in a window until the user quits.
pub fn run(host: Host) -> eframe::Result {
    let title = "Circuitwright";
    let icon = eframe::icon_data::from_png_bytes(ICON).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_app_id(APP_ID)
            .with_icon(icon)
            .with_inner_size(SIZE)
            .with_min_inner_size(MIN_SIZE),
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |creation| {
            theme::apply(&creation.egui_ctx);
            Ok(Box::new(App { host }))
        }),
    )
}

struct App {
    host: Host,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.host.ui(ctx);
    }
}

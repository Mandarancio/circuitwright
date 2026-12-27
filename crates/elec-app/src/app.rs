//! The window, as eframe runs it: all there is to it is
//! [`elec_app::host`].

use eframe::egui;
use elec_app::host::Host;
use elec_app::theme;

/// The window's size when it opens, in logical pixels.
const SIZE: [f32; 2] = [1440.0, 900.0];
/// The least it can be made.
const MIN_SIZE: [f32; 2] = [640.0, 400.0];

/// Shows `host` in a window until the user quits.
pub fn run(host: Host) -> eframe::Result {
    let title = "elecagent";
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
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

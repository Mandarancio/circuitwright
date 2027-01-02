//! The page of the settings for how the firmware of this project is built.

use cw_build::settings::{Build, build_of, whole};
use cw_core::tools;
use eframe::egui::{RichText, Ui};

use super::languages::field;
use crate::settings::Settings;
use crate::workbench::Workbench;

/// Draws it.
pub fn ui(ui: &mut Ui, settings: &mut Settings, workbench: &Workbench) {
    ui.weak("How the firmware of this project is built. An empty field is the usual: CMake or Cargo, with the tools of the page Tools.");
    ui.add_space(8.0);
    if workbench.firmware.is_empty() {
        ui.label("The code of this project has no line  firmware  yet.");
        return;
    }
    let root = whole(&workbench.root);
    let chips = workbench.firmware.iter().map(|(chip, _)| Some(chip.clone())).filter(|_| workbench.firmware.len() > 1);
    let all: Vec<Option<String>> = std::iter::once(None).chain(chips).collect();
    for chip in all {
        let place = settings.builds.iter().position(|build| build.project == root && build.chip == chip);
        let was = place.map(|place| settings.builds[place].clone());
        let mut build = was.clone().unwrap_or(Build { project: root.clone(), chip: chip.clone(), ..Build::default() });
        // What a chip has without words of its own is what the project says.
        let (title, usual) = match &chip {
            Some(chip) => (chip.as_str(), build_of(&settings.builds, &root, "")),
            None if workbench.firmware.len() > 1 => ("All chips", Build::default()),
            None => (workbench.firmware[0].0.as_str(), Build::default()),
        };
        ui.label(RichText::new(title).strong());
        let found = |id: &str| tools::place(id).map_or(String::new(), |place| place.display().to_string());
        let compiler = tools::place(tools::ARM).and_then(|place| Some(place.parent()?.display().to_string())).unwrap_or_default();
        let rows = [
            ("Compiler", &mut build.compiler, usual.compiler.unwrap_or(compiler), "The folder of the compiler, such as  ~/arm-gnu-toolchain-13/bin"),
            ("SDK", &mut build.sdk, usual.sdk.unwrap_or(found(tools::PICO_SDK)), "The folder that the build knows as PICO_SDK_PATH, or that of ESP-IDF"),
            (
                "Options",
                &mut build.options,
                usual.options.unwrap_or_default(),
                "Added to the words for CMake or Cargo: -DPICO_BOARD=pico_w, or --features log",
            ),
            (
                "Command",
                &mut build.command,
                usual.command.unwrap_or("CMake or Cargo".into()),
                "Run in place of these, in the folder of the source: make -C {source} all. {build} and {program} are the other places",
            ),
        ];
        let id = chip.clone().unwrap_or_default();
        ui.push_id(id, |ui| {
            for (name, value, usual, hint) in rows {
                let mut text = value.clone().unwrap_or_default();
                if field(ui, name, &mut text, &usual, hint) {
                    *value = Some(text).filter(|text| !text.trim().is_empty());
                }
            }
        });
        ui.add_space(10.0);
        if was.as_ref() == Some(&build) {
            continue;
        }
        let is_usual = build.compiler.is_none() && build.sdk.is_none() && build.options.is_none() && build.command.is_none();
        match (place, is_usual) {
            (Some(place), true) => _ = settings.builds.remove(place),
            (Some(place), false) => settings.builds[place] = build,
            (None, true) => {}
            (None, false) => settings.builds.push(build),
        }
    }
    ui.weak("This is kept in your settings, not in the project: it names places on this computer.");
}

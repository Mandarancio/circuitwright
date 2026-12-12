//! Named scenes: a shell put in a known state, for scripted rendering.

use std::fmt;

use elec_core::project::Project;

use crate::action::Action;
use crate::key::Key;
use crate::shell::Shell;

/// A scene: a named state of the shell, as `--screenshot <scene>` renders it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scene {
    /// The canvas and the status line, nothing overlaid.
    Normal,
    /// The command palette with an empty query.
    Palette,
    /// The palette filtered to a query, the selection on the best match.
    PaletteQuery,
    /// The help overlay over the schematic.
    Help,
    /// The canvas zoomed in three steps on the sheet and scrolled a little.
    Zoomed,
    /// The canvas after a symbol was moved, showing the changed drawing.
    Edited,
    /// The symbol chooser over the sheet, filtered to a query.
    Chooser,
    /// The symbol chooser over a sheet seeded with the embedded device
    /// library, filtered to a query.
    SeededChooser,
    /// The wire tool with a wire in progress and the pointer preview.
    Wire,
    /// The property editor over the selected symbol, typing a value.
    PropertyEditor,
}

/// The scene that types into the symbol chooser.
const CHOOSER_QUERY: &str = "R";

/// The `Device:R` library symbol embedded in the chooser scene's sheet: a
/// fresh project has an empty library index, so the chooser has nothing to
/// search until one symbol is embedded.
const CHOOSER_LIB: &str = "(symbol \"Device:R\" (pin passive line (at 0 0 0) (length 2.54) (name \"~\" (effects (font (size 1 1)))) (number \"1\" (effects (font (size 1 1))))) (symbol \"R_0_1\" (rectangle (start -1.27 2.54) (end 1.27 -2.54) (stroke (width 0) (type default)) (fill (type none)))))";

/// The scene that types into the palette.
const QUERY: &str = "bo";

impl Scene {
    /// Every scene, in the order their names are listed.
    pub const ALL: &'static [Scene] = &[
        Scene::Normal,
        Scene::Palette,
        Scene::PaletteQuery,
        Scene::Help,
        Scene::Zoomed,
        Scene::Edited,
        Scene::Chooser,
        Scene::Wire,
        Scene::SeededChooser,
        Scene::PropertyEditor,
    ];

    /// How the scene is named on the command line.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Palette => "palette",
            Self::PaletteQuery => "palette-query",
            Self::Help => "help",
            Self::Zoomed => "zoomed",
            Self::Edited => "edited",
            Self::Chooser => "chooser",
            Self::SeededChooser => "seeded-chooser",
            Self::Wire => "wire",
            Self::PropertyEditor => "property-editor",
        }
    }

    /// What the scene shows.
    pub fn description(&self) -> &'static str {
        match self {
            Self::Normal => "the canvas and the status line, nothing overlaid",
            Self::Palette => "the command palette with an empty query",
            Self::PaletteQuery => "the palette filtered to a query",
            Self::Help => "the help overlay over the schematic",
            Self::Zoomed => "the canvas zoomed in three steps and panned",
            Self::Edited => "the canvas after a symbol was moved",
            Self::Chooser => "the symbol chooser over the sheet, filtered to a query",
            Self::SeededChooser => {
                "the symbol chooser over the seeded device library, filtered to a query"
            }
            Self::Wire => "the wire tool with a wire in progress and the pointer preview",
            Self::PropertyEditor => "the property editor over the selected symbol, typing a value",
        }
    }

    /// The scene called `name`, or an error listing the available ones.
    pub fn from_name(name: &str) -> Result<Self, UnknownSceneName> {
        Self::ALL
            .iter()
            .copied()
            .find(|scene| scene.name() == name)
            .ok_or_else(|| UnknownSceneName(name.to_owned()))
    }

    /// The names of every scene, comma-separated.
    pub fn names() -> String {
        Self::ALL
            .iter()
            .map(|scene| scene.name())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Opens `project` into a shell and puts it in this scene, by the same
    /// keys and actions the window would run.
    pub fn open(self, project: Project) -> Shell {
        let mut shell = Shell::new(project);
        // The scene is set on a canvas the window would have reported, so
        // that its keys act on the fitted drawing, not on the home view.
        shell.canvas_seen(crate::shell::HOME_CANVAS);
        match self {
            Self::Normal => {}
            Self::Palette => {
                shell.run(Action::OpenPalette);
            }
            Self::PaletteQuery => {
                shell.run(Action::OpenPalette);
                for c in QUERY.chars() {
                    shell.key(Key::Char(c));
                }
            }
            Self::Help => {
                shell.run(Action::ToggleHelp);
            }
            Self::Zoomed => {
                shell.run(Action::ZoomIn);
                shell.run(Action::ZoomIn);
                shell.run(Action::ZoomIn);
                shell.run(Action::PanRight);
            }
            Self::Edited => {
                // Move the project's first symbol and redraw, so the canvas
                // shows the changed drawing.
                let uuid = shell
                    .sheet()
                    .file
                    .document
                    .items
                    .iter()
                    .find_map(|item| match item {
                        elec_core::schematic::Item::Symbol(symbol) => Some(symbol.uuid),
                        _ => None,
                    });
                if let Some(uuid) = uuid {
                    let changes = elec_core::placement::move_item(
                        &shell.sheet().file.document,
                        uuid,
                        elec_core::geometry::Point {
                            x: elec_core::geometry::Millimetres(120.0),
                            y: elec_core::geometry::Millimetres(60.0),
                        },
                        elec_core::geometry::DEFAULT_GRID,
                    )
                    .expect("the document's first symbol is movable");
                    shell.apply_change(&changes);
                }
            }
            Self::Chooser => {
                // A legacy scene of a fresh project with an empty library
                // index; embed one symbol so the chooser has something to
                // search.
                let sheet = shell.sheet_mut();
                let header = format!(
                    "(kicad_sch (version {}) (generator \"x\") (uuid \"0f6a5b1e-0000-4000-8000-000000000010\") (lib_symbols {CHOOSER_LIB}))",
                    elec_kicad::sch::KICAD10_VERSION
                );
                let mut parsed = elec_kicad::sch::read_schematic(&header)
                    .expect("the embedded library symbol parses");
                sheet.file.lib_symbols.push(parsed.lib_symbols.remove(0));
                shell.run(Action::ChooseSymbol);
                for c in CHOOSER_QUERY.chars() {
                    shell.key(Key::Char(c));
                }
            }

            Self::SeededChooser => {
                // A fresh project carries the seeded device library, so the
                // chooser searches real symbols without any embedding.
                shell.run(Action::ChooseSymbol);
                for c in CHOOSER_QUERY.chars() {
                    shell.key(Key::Char(c));
                }
            }
            Self::Wire => {
                // Start a wire at the viewport centre and extend it by one
                // segment, so the canvas shows a wire in progress and the
                // pointer preview.
                shell.run(Action::StartWire);
                if let Some(points) = shell.wire()
                    && let Some(first) = points.first()
                {
                    let end = elec_core::geometry::Point {
                        x: elec_core::geometry::Millimetres(first.x.0 + 10.0),
                        y: elec_core::geometry::Millimetres(first.y.0 + 10.0),
                    };
                    shell.wire_extend_at(end);
                }
                shell.wire_pointer(Some(elec_core::geometry::Point {
                    x: elec_core::geometry::Millimetres(50.0),
                    y: elec_core::geometry::Millimetres(50.0),
                }));
            }
            Self::PropertyEditor => {
                // Select the document's first symbol and open the editor,
                // then type a value into it.
                let uuid = shell
                    .sheet()
                    .file
                    .document
                    .items
                    .iter()
                    .find_map(|item| match item {
                        elec_core::schematic::Item::Symbol(symbol)
                            if !symbol.properties.is_empty() =>
                        {
                            Some(symbol.uuid)
                        }
                        _ => None,
                    });
                if let Some(uuid) = uuid {
                    shell.select(uuid, false);
                    shell.run(Action::EditProperties);
                    shell.key(Key::Char('v'));
                    for c in "4k7".chars() {
                        shell.key(Key::Char(c));
                    }
                }
            }
        }
        shell
    }
}

/// The error of an unknown scene name: the name and the available scenes.
#[derive(Debug, PartialEq, Eq)]
pub struct UnknownSceneName(String);

impl fmt::Display for UnknownSceneName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unknown scene \"{}\"; available scenes: {}",
            self.0,
            Scene::names()
        )
    }
}

impl std::error::Error for UnknownSceneName {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Mode;

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("elec-app-scene-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project() -> (std::path::PathBuf, Project) {
        let dir = scratch();
        let kicad_pro = dir.join("robot.kicad_pro");
        elec_kicad::project::init(&kicad_pro.to_string_lossy()).unwrap();
        let project = elec_kicad::project::open(&kicad_pro).unwrap();
        (dir, project)
    }

    #[test]
    fn every_scene_is_found_by_its_name() {
        for scene in Scene::ALL {
            assert_eq!(Scene::from_name(scene.name()), Ok(*scene));
            assert!(
                scene
                    .description()
                    .chars()
                    .next()
                    .unwrap()
                    .is_ascii_lowercase()
            );
        }
    }

    #[test]
    fn scene_names_are_distinct_and_listed() {
        let mut names: Vec<_> = Scene::ALL.iter().map(|scene| scene.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Scene::ALL.len());

        let listed = Scene::names();
        for scene in Scene::ALL {
            assert!(listed.contains(scene.name()));
        }
    }

    #[test]
    fn an_unknown_scene_is_an_error_naming_the_available_ones() {
        let error = Scene::from_name("nope").unwrap_err();
        let text = error.to_string();
        assert!(text.contains("nope"), "{text}");
        for scene in Scene::ALL {
            assert!(text.contains(scene.name()), "{text}");
        }
        assert!(Scene::from_name("").is_err());
    }

    #[test]
    fn the_normal_scene_is_the_shell_as_opened() {
        let (dir, project) = project();
        let shell = Scene::Normal.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(shell.mode(), Mode::Normal);
        assert_eq!(shell.status(), "robot: no boards");
    }

    #[test]
    fn the_palette_scenes_show_the_palette() {
        let (dir, project) = project();
        let palette = Scene::Palette.open(project);
        let project = elec_kicad::project::open(&dir.join("robot.kicad_pro")).unwrap();
        let queried = Scene::PaletteQuery.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(palette.mode(), Mode::Palette);
        assert_eq!(palette.palette().query, "");

        assert_eq!(queried.mode(), Mode::Palette);
        assert_eq!(queried.palette().query, QUERY);
        let matches = queried.palette_matches();
        assert!(!matches.is_empty());
        assert!(queried.is_selected(0));
    }

    #[test]
    fn the_zoomed_scene_is_zoomed_in_and_scrolled() {
        let (dir, project) = project();
        let normal = Scene::Normal.open(project);
        let project = elec_kicad::project::open(&dir.join("robot.kicad_pro")).unwrap();
        let zoomed = Scene::Zoomed.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(zoomed.mode(), Mode::Normal);
        assert!(
            zoomed.viewport().scale() > normal.viewport().scale() * 1.9,
            "{} against {}",
            zoomed.viewport().scale(),
            normal.viewport().scale()
        );
        assert!(zoomed.viewport().centre().x.0 > normal.viewport().centre().x.0);
        assert_eq!(
            zoomed.viewport().centre().y.0,
            normal.viewport().centre().y.0
        );
    }

    #[test]
    fn the_help_scene_shows_the_schematic_keys() {
        let (dir, project) = project();
        let shell = Scene::Help.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(shell.mode(), Mode::Help);
        let keys: Vec<_> = shell
            .help()
            .into_iter()
            .map(|entry| entry.description)
            .collect();
        assert!(keys.contains(&"list the project's boards"), "{keys:?}");
    }

    #[test]
    fn the_chooser_scene_shows_the_chooser_filtered_to_a_query() {
        let (dir, project) = project();
        let shell = Scene::Chooser.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(shell.mode(), Mode::SymbolChooser);
        assert_eq!(shell.chooser_query(), CHOOSER_QUERY);
        assert!(
            shell.chooser().contains(&"Device:R".to_string()),
            "chooser holds {:?}",
            shell.chooser()
        );
    }

    #[test]
    fn the_seeded_chooser_scene_searches_the_embedded_devices() {
        let (dir, project) = project();
        let shell = Scene::SeededChooser.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(shell.mode(), Mode::SymbolChooser);
        assert_eq!(shell.chooser_query(), CHOOSER_QUERY);
        assert!(
            shell
                .chooser()
                .iter()
                .any(|id| id == "elec-seed:R" || id == "Device:R"),
            "chooser holds {:?}",
            shell.chooser()
        );
    }

    #[test]
    fn the_wire_scene_shows_a_wire_in_progress() {
        let (dir, project) = project();
        let shell = Scene::Wire.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(shell.mode(), Mode::DrawingWire);
        assert!(shell.wire().is_some());
        assert_eq!(shell.wire().unwrap().len(), 2);
        assert!(shell.wire_pointer_point().is_some());
    }

    #[test]
    fn the_property_editor_scene_types_a_value_into_the_first_symbol() {
        let (dir, _project) = project();
        // The scene's project must hold a symbol with properties, or the
        // editor never opens. Write one into the root sheet.
        {
            let root = dir.join("robot.kicad_sch");
            let text = std::fs::read_to_string(&root).unwrap();
            let mut file = elec_kicad::sch::read_schematic(&text).unwrap();
            let mut symbol = elec_core::schematic::SymbolInstance::new(
                "Device:R",
                elec_core::geometry::Placement {
                    position: elec_core::geometry::Point {
                        x: elec_core::geometry::Millimetres(60.0),
                        y: elec_core::geometry::Millimetres(50.0),
                    },
                    rotation: elec_core::geometry::Degrees(0.0),
                    mirror: None,
                },
            );
            symbol.properties = vec![
                elec_core::schematic::Property {
                    name: "Reference".into(),
                    value: "R1".into(),
                    hidden: false,
                },
                elec_core::schematic::Property {
                    name: "Value".into(),
                    value: "10k".into(),
                    hidden: false,
                },
            ];
            file.document
                .items
                .push(elec_core::schematic::Item::Symbol(symbol));
            std::fs::write(&root, elec_kicad::sch::write_schematic(&file)).unwrap();
        }
        let project = elec_kicad::project::open(&dir.join("robot.kicad_pro")).unwrap();
        let shell = Scene::PropertyEditor.open(project);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(shell.mode(), Mode::EditingProperty);
        let edit = shell.property_edit().expect("the editor is open");
        assert_eq!(edit.text, "4k7", "the scene typed a value");
    }
}

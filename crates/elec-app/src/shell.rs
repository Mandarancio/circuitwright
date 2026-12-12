//! The shell: which mode is active, what each key does in it, the palette,
//! the help overlay, the project and the canvas its root sheet is drawn on.

use elec_core::change::Operation;
use elec_core::command;
use elec_core::geometry::{DEFAULT_GRID, Degrees, Millimetres, Mirror, Placement, Point};
use elec_core::project::Project;
use elec_core::schematic::{Property, Schematic};
use uuid::Uuid;

use crate::action::Action;
use crate::drawing::{Drawing, Element, Hit};
use crate::key::Key;
use crate::keymap::{Context, Keymap};
use crate::palette::Palette;
use crate::sheet::Sheet;
use crate::viewport::{Canvas, PAN_STEP, Viewport, ZOOM_STEP};

/// How far a canvas position may be from a line and still be on it, in
/// points.
pub const HIT_TOLERANCE: f32 = 4.0;
/// The canvas a shell assumes until the window has told it its own: the
/// size of a screenshot.
pub const HOME_CANVAS: Canvas = [1200.0, 800.0];

/// The modes the shell can be in. The active mode decides what keys do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Nothing is overlaid; the keys of the active context ([`Keymap`]).
    #[default]
    Normal,
    /// The command palette is open and takes typing.
    Palette,
    /// The help overlay is shown.
    Help,
    /// The symbol chooser is open: the library symbols matching the query
    /// are listed, the highlighted one is what Enter places.
    SymbolChooser,
    /// A wire is being drawn: the free end follows the pointer until
    /// `Enter` commits it or `Esc` cancels it.
    DrawingWire,
    /// A label is being placed: the name is typed inline and committed with
    /// `Enter`.
    PlacingLabel,
    /// The property editor is open over a symbol: its properties are
    /// listed, one is typed into inline and committed with `Enter`.
    EditingProperty,
}

impl Mode {
    /// How the mode is named in the status line.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Palette => "palette",
            Self::Help => "help",
            Self::SymbolChooser => "symbol chooser",
            Self::DrawingWire => "wire",
            Self::PlacingLabel => "label",
            Self::EditingProperty => "property editor",
        }
    }
}

/// A key and what it does in one mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub key: Key,
    pub action: Action,
    /// What the action does, shown in the help overlay.
    pub description: &'static str,
}

/// The keys of the overlays, which no keymap changes.
///
/// In the palette, any printable character reaches the query as
/// [`Action::PaletteType`] before these are consulted. Normal mode has no
/// fixed keys: its keys are the [`Keymap`]'s.
pub fn overlay_bindings(mode: Mode) -> &'static [Binding] {
    match mode {
        Mode::Normal => &[],
        Mode::Palette => &[
            Binding {
                key: Key::Escape,
                action: Action::Close,
                description: "close the palette",
            },
            Binding {
                key: Key::Backspace,
                action: Action::PaletteBackspace,
                description: "delete a character",
            },
            Binding {
                key: Key::ArrowDown,
                action: Action::PaletteDown,
                description: "next entry",
            },
            Binding {
                key: Key::ArrowUp,
                action: Action::PaletteUp,
                description: "previous entry",
            },
            Binding {
                key: Key::Enter,
                action: Action::PaletteRun,
                description: "run the entry",
            },
        ],
        Mode::Help => &[
            Binding {
                key: Key::Escape,
                action: Action::Close,
                description: "close help",
            },
            Binding {
                key: Key::Char('?'),
                action: Action::ToggleHelp,
                description: "close help",
            },
        ],
        Mode::SymbolChooser => &[
            Binding {
                key: Key::Escape,
                action: Action::Close,
                description: "close the symbol chooser",
            },
            Binding {
                key: Key::Backspace,
                action: Action::PaletteBackspace,
                description: "delete a character",
            },
            Binding {
                key: Key::ArrowDown,
                action: Action::PaletteDown,
                description: "next symbol",
            },
            Binding {
                key: Key::ArrowUp,
                action: Action::PaletteUp,
                description: "previous symbol",
            },
            Binding {
                key: Key::Enter,
                action: Action::PlaceSymbol,
                description: "place the highlighted symbol",
            },
        ],
        Mode::DrawingWire => &[
            Binding {
                key: Key::Enter,
                action: Action::CommitWire,
                description: "commit the wire and keep drawing",
            },
            Binding {
                key: Key::Escape,
                action: Action::CancelWire,
                description: "cancel the wire in progress",
            },
            Binding {
                key: Key::Char('f'),
                action: Action::FinishWire,
                description: "commit the wire and finish",
            },
            Binding {
                key: Key::Char('f'),
                action: Action::FinishWire,
                description: "commit the wire and finish",
            },
        ],
        Mode::PlacingLabel => &[
            Binding {
                key: Key::Enter,
                action: Action::CommitLabel,
                description: "commit the label",
            },
            Binding {
                key: Key::Escape,
                action: Action::CancelLabel,
                description: "cancel the label",
            },
        ],
        Mode::EditingProperty => &[
            Binding {
                key: Key::Enter,
                action: Action::PropertyCommit,
                description: "commit the property",
            },
            Binding {
                key: Key::Escape,
                action: Action::PropertyCancel,
                description: "cancel the property edit",
            },
            Binding {
                key: Key::ArrowDown,
                action: Action::PropertyNext,
                description: "next property",
            },
            Binding {
                key: Key::ArrowUp,
                action: Action::PropertyPrev,
                description: "previous property",
            },
            Binding {
                key: Key::Char('v'),
                action: Action::PropertyEditValue,
                description: "edit the property's value",
            },
            Binding {
                key: Key::Char('V'),
                action: Action::PropertyEditName,
                description: "edit the property's name",
            },
        ],
    }
}

/// A line of the help overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpEntry {
    /// How the key is written, e.g. `Ctrl+K`.
    pub key: String,
    /// What it does.
    pub description: &'static str,
}

/// The application state behind the window.
#[derive(Debug)]
pub struct Shell {
    project: Project,
    /// The project's root sheet, as its file holds it.
    sheet: Sheet,
    /// The sheet drawn: what the canvas paints and hit-tests.
    drawing: Drawing,
    /// Which part of the sheet the canvas shows.
    viewport: Viewport,
    /// The canvas's size, in points.
    canvas: Canvas,
    /// Whether the drawing is still to be fitted to the canvas, which waits
    /// for the window to report the canvas's size.
    fit_pending: bool,
    keymap: Keymap,
    context: Context,
    mode: Mode,
    /// The mode the help overlay describes: the one that was active when
    /// help opened.
    help_for: Mode,
    palette: Palette,
    /// The undo and redo stacks of the root sheet's document.
    history: elec_core::history::History,
    /// The selected items, as a set of UUIDs. Empty until something is
    /// selected.
    selection: elec_core::selection::Selection,
    /// The query typed into the symbol chooser, and its entries: the library
    /// symbols whose identifier fuzzy-matches the query. The chooser is empty
    /// when it is closed.
    chooser_query: String,
    chooser: Vec<String>,
    chooser_index: usize,
    /// The points of the wire being drawn, first to free end; `None` when no
    /// wire is in progress.
    wire: Option<Vec<elec_core::geometry::Point>>,
    /// The pointer's snapped position while a wire is being drawn, for the
    /// preview line; `None` when the pointer is outside the canvas.
    wire_pointer: Option<elec_core::geometry::Point>,
    /// The label being placed: its kind and the text typed so far; `None`
    /// when no label is in progress.
    label: Option<(elec_core::schematic::LabelKind, String)>,
    /// The position where the label is being placed, snapped to the grid.
    label_at: Option<elec_core::geometry::Point>,
    /// The property editor's state; `None` when it is closed.
    property: Option<PropertyEdit>,
    /// When the shell last saved itself, in Unix seconds; `None` before the
    /// first save.
    last_autosave: Option<u64>,
    /// The autosave offered at open, when one was newer than the sheet on
    /// disk.
    pending_recovery: Option<crate::autosave::Recovery>,
    /// The one-line status, shown at the bottom of the window.
    status: String,
    quit: bool,
}

impl Shell {
    /// A shell in normal mode showing `project`: its root sheet fitted to
    /// the canvas, with the built-in keys and the schematic context active.
    pub fn new(project: Project) -> Self {
        let mut status = format!(
            "{}: {}",
            project
                .kicad_pro
                .file_stem()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default(),
            boards_summary(&project)
        );
        let sheet = Sheet::load(&project);
        if let Some(error) = &sheet.error {
            status.push_str(&format!("; cannot read {}: {error}", file_name(&project)));
        }
        let drawing = Drawing::new(&sheet.file.document, &sheet.file.lib_symbols);
        // An autosave newer than the sheet on disk is offered for recovery.
        let sheet_mtime = std::fs::metadata(&project.root_schematic)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let pending_recovery = crate::autosave::load(&project)
            .ok()
            .flatten()
            .filter(|recovery| crate::autosave::is_newer(recovery, sheet_mtime));
        if pending_recovery.is_some() {
            status.push_str("; autosave available: Esc to open the palette");
        }
        Self {
            project,
            sheet,
            drawing,
            viewport: Viewport::default(),
            canvas: HOME_CANVAS,
            fit_pending: true,
            keymap: Keymap::default(),
            context: Context::default(),
            mode: Mode::Normal,
            help_for: Mode::Normal,
            palette: Palette::default(),
            history: elec_core::history::History::new(),
            selection: elec_core::selection::Selection::new(),
            chooser_query: String::new(),
            chooser: Vec::new(),
            chooser_index: 0,
            wire: None,
            wire_pointer: None,
            label: None,
            label_at: None,
            property: None,
            last_autosave: None,
            pending_recovery,
            status,
            quit: false,
        }
    }

    /// The same shell with `keymap` deciding what the keys of normal mode do.
    pub fn with_keymap(mut self, keymap: Keymap) -> Self {
        self.keymap = keymap;
        self
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The project's root sheet, as its file holds it.
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    /// The project's root sheet, mutably, as its file holds it.
    pub fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    /// The sheet as it is drawn: what the canvas paints and hit-tests.
    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    /// The undo and redo stacks of the root sheet's document.
    pub fn history(&self) -> &elec_core::history::History {
        &self.history
    }

    /// The autosave offered at open, when the shell opened onto one.
    pub fn pending_recovery(&self) -> Option<&crate::autosave::Recovery> {
        self.pending_recovery.as_ref()
    }

    /// Takes up the offered autosave: the sheet becomes the autosaved one,
    /// the offer is gone, and the canvas redraws.
    pub fn recover(&mut self) {
        let Some(recovery) = self.pending_recovery.take() else {
            return;
        };
        self.sheet = crate::sheet::Sheet {
            file: recovery.file,
            error: None,
        };
        self.drawing = Drawing::new(&self.sheet.file.document, &self.sheet.file.lib_symbols);
        self.history = elec_core::history::History::new();
        self.selection.clear();
        self.fit_pending = true;
        self.status = "recovered from autosave".to_string();
    }

    /// Drops the offered autosave: the sheet on disk is kept.
    pub fn discard_recovery(&mut self) {
        self.pending_recovery = None;
    }

    /// Saves the shell's sheet into the project's autosave directory, when
    /// at least [`crate::autosave::AUTOSAVE_SECS`] have passed since the
    /// last save, or none has been made yet. The time is the caller's, so a
    /// test can drive it.
    ///
    /// Returns whether a save was written. A failure to write is kept in
    /// the status line: the editor keeps working without an autosave.
    pub fn autosave_tick(&mut self, now: u64) -> bool {
        let due = match self.last_autosave {
            Some(last) => now.saturating_sub(last) >= crate::autosave::AUTOSAVE_SECS,
            None => true,
        };
        if !due {
            return false;
        }
        match crate::autosave::save(&self.project, &self.sheet.file, now) {
            Ok(()) => {
                self.last_autosave = Some(now);
                true
            }
            Err(error) => {
                self.status = format!("autosave failed: {error}");
                false
            }
        }
    }

    /// The selected items, by UUID, in no particular order.
    pub fn selection(&self) -> &elec_core::selection::Selection {
        &self.selection
    }

    /// Selects one item; `extend` keeps what is already selected, as `Shift`
    /// does.
    pub fn select(&mut self, item: uuid::Uuid, extend: bool) {
        if extend {
            self.selection.add(item);
        } else {
            self.selection.set_all([item]);
        }
    }

    /// Selects every item whose element's bounds intersect `bounds`.
    /// `extend` keeps what is already selected, as `Shift` does.
    pub fn box_select(&mut self, bounds: crate::viewport::Bounds, extend: bool) {
        if !extend {
            self.selection.clear();
        }
        for element in self.drawing.elements() {
            if bounds.intersects(element.bounds) {
                self.selection.add(element.item);
            }
        }
    }

    /// Selects every item on the sheet.
    pub fn select_all(&mut self) {
        self.selection.clear();
        for element in self.drawing.elements() {
            self.selection.add(element.item);
        }
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Applies `change` to the root sheet's document through the command
    /// bus, records its inverse for undo, and redraws the sheet.
    pub fn apply_change(&mut self, change: &elec_core::change::ChangeSet) {
        match self.history.apply(&mut self.sheet.file.document, change) {
            Ok(_) => self.redraw(),
            Err(error) => self.status = format!("edit failed: {error}"),
        }
    }

    /// Which part of the sheet the canvas shows.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// The canvas's size, in points.
    pub fn canvas(&self) -> Canvas {
        self.canvas
    }

    /// Tells the shell the size of the canvas it is drawn on, in points.
    ///
    /// A shell opens with its drawing still to be fitted, which needs the
    /// size: the first call fits it; later calls only let later fits and
    /// pans measure in the right canvas.
    pub fn canvas_seen(&mut self, canvas: Canvas) {
        self.canvas = canvas;
        if self.fit_pending {
            self.fit_pending = false;
            self.zoom_to_fit();
        }
    }

    /// Shows the whole drawing in the canvas.
    pub fn zoom_to_fit(&mut self) {
        self.viewport.fit(self.drawing.bounds(), self.canvas);
    }

    /// Rebuilds the drawing from the sheet's document, as an edit leaves
    /// it.
    fn redraw(&mut self) {
        self.drawing = Drawing::new(&self.sheet.file.document, &self.sheet.file.lib_symbols);
    }

    /// Zooms by `factor`, keeping the sheet point under the canvas position
    /// `anchor` where it is.
    pub fn zoom(&mut self, factor: f32, anchor: Canvas) {
        self.viewport.zoom(factor, anchor, self.canvas);
    }

    /// Moves the drawing by `delta` canvas points, as a drag of the mouse
    /// does.
    pub fn pan(&mut self, delta: Canvas) {
        self.viewport.pan(delta);
    }

    /// Zooms by `steps` turns of the wheel, a positive number zooming in,
    /// about the canvas position `anchor`: the sheet point under the pointer
    /// stays under it. Returns whether the scale changed.
    pub fn wheel(&mut self, steps: f32, anchor: Canvas) -> bool {
        self.viewport
            .zoom(ZOOM_STEP.powf(steps), anchor, self.canvas)
    }

    /// The elements in view on the canvas, in painting order; those outside
    /// it are left out.
    pub fn visible(&self) -> impl Iterator<Item = &Element> {
        self.drawing.visible(self.viewport.visible(self.canvas))
    }

    /// What is drawn at the canvas position `position`, in points from the
    /// canvas's top left corner: the topmost thing there.
    pub fn hit(&self, position: Canvas) -> Option<Hit> {
        let at = self.viewport.to_document(position, self.canvas);
        let tolerance = f64::from(HIT_TOLERANCE / self.viewport.scale());
        self.drawing.hit(at, tolerance)
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The context whose keys normal mode uses.
    pub fn context(&self) -> Context {
        self.context
    }

    /// Moves the attention to `context`: normal mode now uses its keys.
    pub fn set_context(&mut self, context: Context) {
        self.context = context;
    }

    /// The symbol chooser's entries: the library symbols matching the
    /// query, as their library identifiers, in match order. The chooser is
    /// empty while it is closed.
    pub fn chooser(&self) -> &[String] {
        &self.chooser
    }

    /// The index the chooser's highlight is on.
    pub fn chooser_index(&self) -> usize {
        self.chooser_index
    }

    /// The query typed into the symbol chooser.
    pub fn chooser_query(&self) -> &str {
        &self.chooser_query
    }

    /// Opens the symbol chooser over the sheet: every library symbol of the
    /// sheet, fuzzy-matched against the query, with the best match
    /// highlighted. The keys of the chooser are those of [`overlay_bindings`]
    /// under [`Mode::SymbolChooser`]: up and down walk, Enter places,
    /// Escape closes.
    pub fn open_symbol_chooser(&mut self) {
        self.chooser_query.clear();
        self.refresh_chooser();
        self.mode = Mode::SymbolChooser;
        self.status = "symbol chooser: type to filter, Enter places, Esc closes".to_string();
    }

    /// Rebuilds the chooser's entries from the sheet's library symbols,
    /// keeping the query, best match first, and clamps the highlight onto
    /// the new entries.
    pub fn refresh_chooser(&mut self) {
        let query = self.chooser_query.to_lowercase();
        let mut matches: Vec<(i64, String)> = self
            .sheet
            .file
            .lib_symbols
            .iter()
            .map(|symbol| symbol.lib_id.clone())
            .filter_map(|lib_id| {
                crate::palette::fuzzy_score(&query, &lib_id).map(|score| (score, lib_id))
            })
            .collect();
        matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        self.chooser = matches.into_iter().map(|(_, lib_id)| lib_id).collect();
        if self.chooser_index >= self.chooser.len() {
            self.chooser_index = self.chooser.len().saturating_sub(1);
        }
    }

    /// Types a character into the chooser's query and refreshes it.
    pub fn chooser_type(&mut self, c: char) {
        self.chooser_query.push(c);
        self.chooser_index = 0;
        self.refresh_chooser();
    }

    /// Deletes the last character of the chooser's query and refreshes it.
    pub fn chooser_backspace(&mut self) {
        self.chooser_query.pop();
        self.chooser_index = 0;
        self.refresh_chooser();
    }

    /// Closes the symbol chooser, keeping nothing of it.
    pub fn close_symbol_chooser(&mut self) {
        self.chooser.clear();
        self.chooser_query.clear();
        self.chooser_index = 0;
        if self.mode == Mode::SymbolChooser {
            self.mode = Mode::Normal;
            self.status = "chooser closed".to_string();
        }
    }

    /// Places a new instance of the highlighted library symbol of the chooser
    /// at the sheet's origin, with a fresh reference designator, and closes
    /// the chooser. A chooser with no entries reports that in the status line.
    pub fn place_symbol(&mut self) {
        let Some(lib_id) = self.chooser.get(self.chooser_index).cloned() else {
            self.status = "nothing to place".to_string();
            self.close_symbol_chooser();
            return;
        };
        let at = DEFAULT_GRID.snap(Point {
            x: Millimetres(0.0),
            y: Millimetres(0.0),
        });
        let mut symbol = elec_core::schematic::SymbolInstance::new(
            &lib_id,
            Placement {
                position: at,
                ..Placement::default()
            },
        );
        symbol.properties.push(Property {
            name: "Reference".to_string(),
            value: next_reference(&self.sheet.file.document, &lib_id),
            hidden: false,
        });
        self.apply_change(&elec_core::placement::place(
            &self.sheet.file.document,
            &symbol,
        ));
        self.status = format!("placed {lib_id}");
        self.close_symbol_chooser();
    }

    /// Starts a wire at the centre of the viewport, snapped to the grid.
    fn start_wire(&mut self) {
        let centre = self.viewport.centre();
        let snapped = DEFAULT_GRID.snap(centre);
        self.wire = Some(vec![snapped]);
        self.wire_pointer = None;
        self.mode = Mode::DrawingWire;
        self.status = "drawing wire".to_string();
    }

    /// Appends a point to the wire being drawn, snapped to the grid. Called
    /// by the view when the user clicks while in `DrawingWire` mode.
    pub fn wire_extend_at(&mut self, point: Point) {
        let snapped = DEFAULT_GRID.snap(point);
        if let Some(wire) = &mut self.wire
            && wire.last() != Some(&snapped)
        {
            wire.push(snapped);
        }
    }

    /// Starts a wire at `point`, snapped to the grid, and enters drawing
    /// mode. Called by the view when the user clicks to start a wire.
    pub fn wire_start_at(&mut self, point: Point) {
        let snapped = DEFAULT_GRID.snap(point);
        self.wire = Some(vec![snapped]);
        self.wire_pointer = None;
        self.mode = Mode::DrawingWire;
        self.status = "drawing wire".to_string();
    }

    /// Updates the pointer's snapped position for the preview line. Called
    /// by the view when the mouse moves while in `DrawingWire` mode.
    pub fn wire_pointer(&mut self, point: Option<Point>) {
        self.wire_pointer = point.map(|p| DEFAULT_GRID.snap(p));
    }

    /// The points of the wire being drawn, if any.
    pub fn wire(&self) -> Option<&[Point]> {
        self.wire.as_deref()
    }

    /// The pointer's snapped position for the preview, if any.
    pub fn wire_pointer_point(&self) -> Option<Point> {
        self.wire_pointer
    }

    /// Commits the wire being drawn: writes it to the document, adds
    /// junctions where it overlaps other wires, and either keeps drawing
    /// (starting a new wire from the last point) or finishes (returning to
    /// normal mode).
    fn commit_wire(&mut self, keep_drawing: bool) {
        let Some(points) = self.wire.take() else {
            self.mode = Mode::Normal;
            return;
        };
        if points.len() < 2 {
            self.wire_pointer = None;
            self.mode = if keep_drawing {
                Mode::DrawingWire
            } else {
                Mode::Normal
            };
            self.status = "wire cancelled".to_string();
            return;
        }

        // Write the wire to the document, then add junctions at the
        // endpoints that overlap other wires.
        let mut changes = elec_core::change::ChangeSet::new(Vec::new());
        let base = self.sheet.file.document.items.len();
        changes.operations.push(Operation::Add {
            index: base,
            item: elec_core::schematic::Item::Wire(elec_core::schematic::Wire::new(points.clone())),
        });

        // Collect the junction positions to add: endpoints of the new wire
        // that lie on another wire's segment or coincide with another
        // wire's endpoint, and no junction already sits there.
        let mut junction_points: Vec<Point> = Vec::new();
        for &endpoint in &[points.first(), points.last()] {
            if let Some(&endpoint) = endpoint {
                for item in &self.sheet.file.document.items {
                    let elec_core::schematic::Item::Wire(other) = item else {
                        continue;
                    };
                    if other.points.first() == Some(&endpoint)
                        || other.points.last() == Some(&endpoint)
                    {
                        push_unique(&mut junction_points, endpoint);
                        continue;
                    }
                    for pair in other.points.windows(2) {
                        if point_on_segment(endpoint, pair[0], pair[1]) {
                            push_unique(&mut junction_points, endpoint);
                            break;
                        }
                    }
                }
            }
        }
        // Skip points where a junction already exists.
        junction_points.retain(|at| {
            !self
                .sheet
                .file
                .document
                .items
                .iter()
                .any(|item| matches!(item, elec_core::schematic::Item::Junction(j) if j.at == *at))
        });
        for (i, at) in junction_points.into_iter().enumerate() {
            changes.operations.push(Operation::Add {
                index: base + 1 + i,
                item: elec_core::schematic::Item::Junction(elec_core::schematic::Junction::new(at)),
            });
        }

        self.apply_change(&changes);
        self.status = "wire committed".to_string();

        if keep_drawing {
            self.wire = Some(vec![*points.last().unwrap()]);
            self.wire_pointer = None;
            self.mode = Mode::DrawingWire;
        } else {
            self.wire_pointer = None;
            self.mode = Mode::Normal;
        }
    }

    /// Cancels the wire being drawn and returns to normal mode.
    fn cancel_wire(&mut self) {
        self.wire = None;
        self.wire_pointer = None;
        self.mode = Mode::Normal;
        self.status = "wire cancelled".to_string();
    }

    /// Starts placing a label of the given kind at the viewport centre.
    fn start_label(&mut self, kind: elec_core::schematic::LabelKind) {
        let centre = if self.drawing.bounds().is_empty() {
            elec_core::geometry::Point::default()
        } else {
            self.drawing.bounds().centre()
        };
        let snapped = elec_core::geometry::DEFAULT_GRID.snap(centre);
        self.label = Some((kind, String::new()));
        self.label_at = Some(snapped);
        self.mode = Mode::PlacingLabel;
        self.status = "typing label name".to_string();
    }

    /// Commits the label being placed and returns to normal mode.
    fn commit_label(&mut self) {
        let Some((kind, text)) = self.label.take() else {
            return;
        };
        let Some(at) = self.label_at.take() else {
            self.mode = Mode::Normal;
            return;
        };

        let label = elec_core::schematic::Label {
            uuid: uuid::Uuid::new_v4(),
            kind,
            at,
            text: text.clone(),
            rotation: elec_core::geometry::Degrees(0.0),
            scope: String::new(),
        };
        let op = elec_core::change::Operation::Add {
            index: self.sheet.file.document.items.len(),
            item: elec_core::schematic::Item::Label(label),
        };
        let change = elec_core::change::ChangeSet::new(vec![op]);
        self.apply_change(&change);
        self.mode = Mode::Normal;
        self.status = format!("label '{}' committed", text);
    }

    /// Cancels the label being placed and returns to normal mode.
    fn cancel_label(&mut self) {
        self.label = None;
        self.label_at = None;
        self.mode = Mode::Normal;
        self.status = "label cancelled".to_string();
    }

    /// Types a character into the label being placed.
    fn label_type(&mut self, c: char) {
        if let Some((_, text)) = &mut self.label {
            text.push(c);
        }
    }

    /// Removes the last character of the label being placed.
    fn label_backspace(&mut self) {
        if let Some((_, text)) = &mut self.label {
            text.pop();
        }
    }

    /// The symbol the property editor is open on, if it is open.
    pub fn property_edit(&self) -> Option<&PropertyEdit> {
        self.property.as_ref()
    }

    /// Opens the property editor over the first selected symbol, listing
    /// its properties, the first under the cursor. With no symbol selected,
    /// or a selection of no symbols, the status line says so and nothing
    /// opens.
    fn open_property_editor(&mut self) {
        let uuid = match self.selection.items().copied().next() {
            Some(uuid) => uuid,
            None => {
                self.status = "select a symbol to edit its properties".to_string();
                return;
            }
        };
        let symbol = match self.sheet.file.document.find(uuid) {
            Some(elec_core::schematic::ItemRef::Item(elec_core::schematic::Item::Symbol(
                symbol,
            ))) => symbol.clone(),
            _ => {
                self.status = "select a symbol to edit its properties".to_string();
                return;
            }
        };
        if symbol.properties.is_empty() {
            self.status = format!("{} has no properties", symbol.lib_id);
            return;
        }
        self.property = Some(PropertyEdit {
            symbol_uuid: uuid,
            index: 0,
            text: String::new(),
            field: PropertyField::Value,
            typing: false,
        });
        self.mode = Mode::EditingProperty;
        self.status =
            "property editor: v edits the value, V the name, Enter commits, Esc closes".to_string();
    }

    /// Closes the property editor without committing anything.
    fn close_property_editor(&mut self) {
        self.property = None;
        if self.mode == Mode::EditingProperty {
            self.mode = Mode::Normal;
            self.status = "property editor closed".to_string();
        }
    }

    /// Moves the cursor to the next property, wrapping at the end, and
    /// leaves typing if in progress.
    fn property_next(&mut self) {
        if let Some(edit) = &mut self.property
            && edit.typing
        {
            edit.typing = false;
            edit.text.clear();
        }
        let Some(symbol) = self.property_symbol().cloned() else {
            return;
        };
        if let Some(edit) = &mut self.property {
            edit.index = (edit.index + 1) % symbol.properties.len();
            self.status = format!(
                "property {}/{}: {}",
                edit.index + 1,
                symbol.properties.len(),
                symbol.properties[edit.index].name
            );
        }
    }

    /// Moves the cursor to the previous property, wrapping at the start,
    /// and leaves typing if in progress.
    fn property_prev(&mut self) {
        if let Some(edit) = &mut self.property
            && edit.typing
        {
            edit.typing = false;
            edit.text.clear();
        }
        let Some(symbol) = self.property_symbol().cloned() else {
            return;
        };
        if let Some(edit) = &mut self.property {
            edit.index = if edit.index == 0 {
                symbol.properties.len() - 1
            } else {
                edit.index - 1
            };
            self.status = format!(
                "property {}/{}: {}",
                edit.index + 1,
                symbol.properties.len(),
                symbol.properties[edit.index].name
            );
        }
    }

    /// Starts typing the value of the property under the cursor.
    fn property_edit_value(&mut self) {
        self.property_typing(PropertyField::Value);
    }

    /// Starts typing the name of the property under the cursor.
    fn property_edit_name(&mut self) {
        self.property_typing(PropertyField::Name);
    }

    fn property_typing(&mut self, field: PropertyField) {
        if let Some(edit) = &mut self.property {
            edit.field = field;
            edit.text.clear();
            edit.typing = true;
        }
    }

    /// Commits the typed text over the property under the cursor, as one
    /// change set; a field it empties is left as it is.
    fn property_commit(&mut self) {
        let Some(edit) = self.property.take() else {
            return;
        };
        if edit.typing && !edit.text.is_empty() {
            // Read the symbol from the document using the uuid from edit,
            // since self.property is already None after the take().
            let symbol = self.property_symbol_for(edit.symbol_uuid);
            if let Some(symbol) = symbol {
                let mut updated = symbol.clone();
                match edit.field {
                    PropertyField::Value => updated.properties[edit.index].value = edit.text,
                    PropertyField::Name => updated.properties[edit.index].name = edit.text,
                }
                let change = elec_core::change::ChangeSet::new(vec![
                    elec_core::change::Operation::Replace {
                        item: elec_core::schematic::Item::Symbol(updated),
                    },
                ]);
                self.apply_change(&change);
                self.status = "property committed".to_string();
            }
        } else {
            self.status = "property unchanged".to_string();
        }
        // Keep the editor open on the next property when it committed.
        if let Some(symbol) = self.property_symbol_for(edit.symbol_uuid) {
            self.property = Some(PropertyEdit {
                symbol_uuid: edit.symbol_uuid,
                index: edit.index.min(symbol.properties.len().saturating_sub(1)),
                text: String::new(),
                field: edit.field,
                typing: false,
            });
        } else {
            self.property = None;
            self.mode = Mode::Normal;
        }
    }

    /// Cancels the typed text without committing it, then closes the editor.
    fn property_cancel(&mut self) {
        if self.property.is_none() {
            return;
        }
        self.close_property_editor();
    }

    /// Types a character into the field being typed.
    fn property_type(&mut self, c: char) {
        if let Some(edit) = &mut self.property
            && edit.typing
        {
            edit.text.push(c);
        }
    }

    /// Deletes the last character of the field being typed.
    fn property_backspace(&mut self) {
        if let Some(edit) = &mut self.property
            && edit.typing
        {
            edit.text.pop();
        }
    }

    /// The symbol the editor is open on, read from the document.
    fn property_symbol(&self) -> Option<&elec_core::schematic::SymbolInstance> {
        let uuid = self.property.as_ref()?.symbol_uuid;
        self.property_symbol_for(uuid)
    }

    fn property_symbol_for(
        &self,
        uuid: uuid::Uuid,
    ) -> Option<&elec_core::schematic::SymbolInstance> {
        match self.sheet.file.document.find(uuid) {
            Some(elec_core::schematic::ItemRef::Item(elec_core::schematic::Item::Symbol(
                symbol,
            ))) => Some(symbol),
            _ => None,
        }
    }

    /// Moves the highlighted entry of the chooser down, wrapping at the end.
    pub fn chooser_down(&mut self) {
        if self.chooser.is_empty() {
            return;
        }
        self.chooser_index = (self.chooser_index + 1) % self.chooser.len();
    }

    /// Moves the highlighted entry of the chooser up, wrapping at the start.
    pub fn chooser_up(&mut self) {
        if self.chooser.is_empty() {
            return;
        }
        self.chooser_index = if self.chooser_index == 0 {
            self.chooser.len() - 1
        } else {
            self.chooser_index - 1
        };
    }

    /// The keys that work in `mode`: the overlay's own, or in normal mode
    /// the active context's keys from the keymap.
    pub fn bindings(&self, mode: Mode) -> Vec<Binding> {
        match mode {
            Mode::Normal => self.keymap.bindings(self.context),
            Mode::Palette
            | Mode::Help
            | Mode::SymbolChooser
            | Mode::DrawingWire
            | Mode::PlacingLabel
            | Mode::EditingProperty => overlay_bindings(mode).to_vec(),
        }
    }

    /// The text of the status line.
    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// The palette's matching entries with their labels, best first.
    pub fn palette_matches(&self) -> Vec<(Action, &'static str, &'static str)> {
        self.palette
            .matches()
            .into_iter()
            .map(|index| {
                let (action, label, description) = Action::palette_entries()[index];
                (action, label, description)
            })
            .collect()
    }

    /// Whether the palette selection is on the entry at `position` of
    /// [`Shell::palette_matches`].
    pub fn is_selected(&self, position: usize) -> bool {
        self.palette.selected == position
    }

    /// The help overlay's lines: the keys of the mode that was active when
    /// help opened, and of help itself.
    pub fn help(&self) -> Vec<HelpEntry> {
        self.bindings(self.help_for)
            .into_iter()
            .chain(overlay_bindings(Mode::Help).iter().copied())
            .map(|b| HelpEntry {
                key: b.key.label(),
                description: b.description,
            })
            .collect()
    }

    /// Whether the last action asked the application to quit.
    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// Feeds a key press to the active mode and returns the action it ran.
    ///
    /// `None` when the key does nothing in the active mode.
    pub fn key(&mut self, key: Key) -> Option<Action> {
        let action = match self.mode {
            Mode::Palette | Mode::SymbolChooser => match key {
                Key::Char(c) => Some(Action::PaletteType(c)),
                _ => self.bound(key),
            },
            // Every typed character goes to the field; `v` and `V` are the
            // command keys while the editor is not typing, so they follow
            // the overlay's bindings.
            Mode::EditingProperty => {
                let typing = self.property.as_ref().map(|p| p.typing).unwrap_or(false);
                match key {
                    Key::Char('v') | Key::Char('V') if !typing => self.bound(key),
                    Key::Char(c) => Some(Action::PropertyType(c)),
                    _ => self.bound(key),
                }
            }
            _ => self.bound(key),
        }?;
        self.run(action);
        Some(action)
    }

    /// Runs an action, whether a key or the palette asked for it.
    pub fn run(&mut self, action: Action) {
        match action {
            Action::OpenPalette => {
                self.palette.reset();
                self.palette.open = true;
                self.mode = Mode::Palette;
            }
            Action::ToggleHelp => {
                if self.mode == Mode::Help {
                    self.mode = self.help_for;
                } else {
                    self.help_for = self.mode;
                    self.mode = Mode::Help;
                }
            }
            Action::Close => match self.mode {
                Mode::Palette => self.close_palette(),
                Mode::Help => self.mode = self.help_for,
                Mode::SymbolChooser => self.close_symbol_chooser(),
                Mode::Normal => {}
                Mode::DrawingWire => self.cancel_wire(),
                Mode::PlacingLabel => self.cancel_label(),
                Mode::EditingProperty => self.close_property_editor(),
            },
            Action::PaletteType(c) => match self.mode {
                Mode::SymbolChooser => self.chooser_type(c),
                _ => self.palette.type_char(c),
            },
            Action::PaletteBackspace => match self.mode {
                Mode::SymbolChooser => self.chooser_backspace(),
                _ => self.palette.backspace(),
            },
            Action::PaletteDown => match self.mode {
                Mode::SymbolChooser => self.chooser_down(),
                _ => self.palette.down(),
            },
            Action::PaletteUp => match self.mode {
                Mode::SymbolChooser => self.chooser_up(),
                _ => self.palette.up(),
            },
            Action::PaletteRun => {
                if let Some(action) = self.palette.selection() {
                    self.close_palette();
                    self.run(action);
                }
            }
            Action::ShowBoards => {
                self.status = boards_summary(&self.project);
            }
            // the drawing moves the other way: scrolling left shows what
            // lies to the left
            Action::PanLeft => self.viewport.pan_by([PAN_STEP, 0.0], self.canvas),
            Action::PanDown => self.viewport.pan_by([0.0, -PAN_STEP], self.canvas),
            Action::PanUp => self.viewport.pan_by([0.0, PAN_STEP], self.canvas),
            Action::PanRight => self.viewport.pan_by([-PAN_STEP, 0.0], self.canvas),
            Action::ZoomIn => {
                self.viewport.zoom_step(true, self.canvas);
            }
            Action::ZoomOut => {
                self.viewport.zoom_step(false, self.canvas);
            }
            Action::ZoomFit => self.zoom_to_fit(),
            Action::Undo => {
                self.history.undo(&mut self.sheet.file.document);
                self.redraw();
            }
            Action::Redo => {
                self.history.redo(&mut self.sheet.file.document);
                self.redraw();
            }
            Action::Quit => self.quit = true,
            Action::SelectAll => self.select_all(),
            Action::ClearSelection => self.clear_selection(),
            Action::Recover => self.recover(),
            Action::DiscardRecovery => self.discard_recovery(),
            Action::BoxSelectStart => {
                // The view drives box selection with the pointer; a key
                // binding alone only clears, the box having no start.
                self.clear_selection();
            }
            Action::BoxSelectEnd => {}
            Action::NudgeLeft => self.nudge(DEFAULT_GRID.0.0, [1.0, 0.0]),
            Action::NudgeRight => self.nudge(DEFAULT_GRID.0.0, [-1.0, 0.0]),
            Action::NudgeUp => self.nudge(DEFAULT_GRID.0.0, [0.0, 1.0]),
            Action::NudgeDown => self.nudge(DEFAULT_GRID.0.0, [0.0, -1.0]),
            Action::Duplicate => self.duplicate_selection(),
            Action::DeleteSelection => self.delete_selection(),
            Action::RotateSelected => self.rotate_selection(90.0),
            Action::RotateSelectedBack => self.rotate_selection(-90.0),
            Action::MirrorSelectedX => self.mirror_selection(Mirror::X),
            Action::MirrorSelectedY => self.mirror_selection(Mirror::Y),
            Action::ChooseSymbol => self.open_symbol_chooser(),
            Action::PlaceSymbol => self.place_symbol(),
            Action::StartWire => self.start_wire(),
            Action::CommitWire => self.commit_wire(true),
            Action::FinishWire => self.commit_wire(false),
            Action::CancelWire => self.cancel_wire(),
            Action::MoveWireEnd => {}
            Action::StartLocalLabel => self.start_label(elec_core::schematic::LabelKind::Local),
            Action::StartGlobalLabel => self.start_label(elec_core::schematic::LabelKind::Global),
            Action::StartPowerLabel => self.start_label(elec_core::schematic::LabelKind::Power),
            Action::CommitLabel => self.commit_label(),
            Action::CancelLabel => self.cancel_label(),
            Action::LabelType(c) => self.label_type(c),
            Action::LabelBackspace => self.label_backspace(),
            Action::EditProperties => self.open_property_editor(),
            Action::PropertyNext => self.property_next(),
            Action::PropertyPrev => self.property_prev(),
            Action::PropertyEditValue => self.property_edit_value(),
            Action::PropertyEditName => self.property_edit_name(),
            Action::PropertyCommit => self.property_commit(),
            Action::PropertyCancel => self.property_cancel(),
            Action::PropertyType(c) => self.property_type(c),
            Action::PropertyBackspace => self.property_backspace(),
        }
    }

    /// The action `key` is bound to in the active mode.
    fn bound(&self, key: Key) -> Option<Action> {
        match self.mode {
            // The keymap decides, the context over `global`.
            Mode::Normal => self.keymap.get(self.context, key),
            Mode::Palette
            | Mode::Help
            | Mode::SymbolChooser
            | Mode::DrawingWire
            | Mode::PlacingLabel
            | Mode::EditingProperty => overlay_bindings(self.mode)
                .iter()
                .find(|b| b.key == key)
                .map(|b| b.action),
        }
    }

    fn close_palette(&mut self) {
        self.palette.open = false;
        self.mode = Mode::Normal;
    }

    /// Moves every selected item by `step` in the direction `direction`:
    /// one change set for the whole selection, so undo takes the whole
    /// move back at once. An empty selection does nothing.
    fn nudge(&mut self, step: f64, direction: [f64; 2]) {
        if step == 0.0 || self.selection.is_empty() {
            return;
        }
        let offset = Point {
            x: Millimetres(direction[0] * step),
            y: Millimetres(direction[1] * step),
        };
        let mut changes = elec_core::change::ChangeSet::new(Vec::new());
        for uuid in self.selection.items().copied().collect::<Vec<_>>() {
            match elec_core::placement::nudge(&self.sheet.file.document, uuid, offset, DEFAULT_GRID)
            {
                Ok(change) => changes.operations.extend(change.operations),
                Err(error) => self.status = format!("cannot move the selection: {error}"),
            }
        }
        if !changes.operations.is_empty() {
            self.apply_change(&changes);
            self.status = format!("moved the selection by {step} mm");
        }
    }

    /// Copies every selected item, offset by one grid step, as one change
    /// set; the copies join the selection. An empty selection does nothing.
    fn duplicate_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let step = DEFAULT_GRID.0.0;
        let offset = Point {
            x: Millimetres(step),
            y: Millimetres(step),
        };
        let mut changes = elec_core::change::ChangeSet::new(Vec::new());
        let mut placed: Vec<Uuid> = Vec::new();
        for uuid in self.selection.items().copied().collect::<Vec<_>>() {
            match elec_core::placement::duplicate(&self.sheet.file.document, uuid, offset) {
                Ok(change) => {
                    if let Some(Operation::Add { item, .. }) = change.operations.first() {
                        placed.push(item.uuid());
                    }
                    changes.operations.extend(change.operations);
                }
                Err(error) => self.status = format!("cannot duplicate the selection: {error}"),
            }
        }
        if !changes.operations.is_empty() {
            self.apply_change(&changes);
            self.selection.set_all(placed);
            self.status = "duplicated the selection".to_string();
        }
    }

    /// Deletes every selected item as one change set, leaving the selection
    /// empty. An empty selection does nothing.
    fn delete_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let mut changes = elec_core::change::ChangeSet::new(Vec::new());
        for uuid in self.selection.items().copied().collect::<Vec<_>>() {
            match elec_core::placement::delete(&self.sheet.file.document, uuid) {
                Ok(change) => changes.operations.extend(change.operations),
                Err(error) => self.status = format!("cannot delete the selection: {error}"),
            }
        }
        if !changes.operations.is_empty() {
            self.apply_change(&changes);
            self.clear_selection();
            self.status = "deleted the selection".to_string();
        }
    }

    /// Rotates every selected item a quarter turn about the centre of the
    /// selection, as one change set. An empty selection does nothing.
    fn rotate_selection(&mut self, degrees: f64) {
        if self.selection.is_empty() {
            return;
        }
        let anchor = self.selection_anchor();
        let mut changes = elec_core::change::ChangeSet::new(Vec::new());
        for uuid in self.selection.items().copied().collect::<Vec<_>>() {
            match elec_core::placement::rotate(
                &self.sheet.file.document,
                uuid,
                anchor,
                Degrees(degrees),
            ) {
                Ok(change) => changes.operations.extend(change.operations),
                Err(error) => self.status = format!("cannot rotate the selection: {error}"),
            }
        }
        if !changes.operations.is_empty() {
            self.apply_change(&changes);
            self.status = format!("rotated the selection {degrees}°");
        }
    }

    /// Mirrors every selected item about `axis`, as one change set. An empty
    /// selection does nothing.
    fn mirror_selection(&mut self, axis: Mirror) {
        if self.selection.is_empty() {
            return;
        }
        let mut changes = elec_core::change::ChangeSet::new(Vec::new());
        for uuid in self.selection.items().copied().collect::<Vec<_>>() {
            match elec_core::placement::mirror(&self.sheet.file.document, uuid, axis) {
                Ok(change) => changes.operations.extend(change.operations),
                Err(error) => self.status = format!("cannot mirror the selection: {error}"),
            }
        }
        if !changes.operations.is_empty() {
            self.apply_change(&changes);
            self.status = format!("mirrored the selection about {axis:?}");
        }
    }

    /// The centre of the selected items, as the document point their element
    /// bounds average to; an empty selection centres on the origin.
    fn selection_anchor(&self) -> Point {
        let mut sum = (0.0, 0.0);
        let mut count = 0usize;
        for element in self.drawing.elements() {
            if self.selection.contains(element.item) {
                sum.0 += element.bounds.centre().x.0;
                sum.1 += element.bounds.centre().y.0;
                count += 1;
            }
        }
        if count == 0 {
            return Point {
                x: Millimetres(0.0),
                y: Millimetres(0.0),
            };
        }
        Point {
            x: Millimetres(sum.0 / count as f64),
            y: Millimetres(sum.1 / count as f64),
        }
    }
}

/// The file name of `project`'s root schematic.
fn file_name(project: &Project) -> String {
    project
        .root_schematic
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The boards of `project` as one status line.
fn boards_summary(project: &Project) -> String {
    let boards = command::list_boards(project);
    if boards.is_empty() {
        return "no boards".to_string();
    }
    let names: Vec<&str> = boards.iter().map(|b| b.name.as_str()).collect();
    format!("boards: {}", names.join(", "))
}

/// The next reference designator for a symbol of `lib_id`: the prefix of its
/// library identifier, then a number one past the highest already used, so
/// `Device:R` over R1, R2 and R5 gives `R6`.
fn next_reference(document: &Schematic, lib_id: &str) -> String {
    let prefix = lib_id.rsplit(':').next().unwrap_or(lib_id).to_string();
    let mut highest = 0u32;
    for item in &document.items {
        if let elec_core::schematic::Item::Symbol(symbol) = item {
            for property in &symbol.properties {
                if property.name == "Reference" {
                    let rest = property.value.strip_prefix(&prefix);
                    if let Some(number) = rest.and_then(|r| r.parse::<u32>().ok()) {
                        highest = highest.max(number);
                    }
                }
            }
        }
    }
    format!("{prefix}{}", highest + 1)
}

/// Pushes `point` onto `vec` unless it is already present.
fn push_unique(vec: &mut Vec<Point>, point: Point) {
    if !vec.contains(&point) {
        vec.push(point);
    }
}

/// Whether `point` lies on the segment from `a` to `b`. The segment is
/// axis-aligned (horizontal or vertical), so the check is a simple
/// coordinate comparison.
fn point_on_segment(point: Point, a: Point, b: Point) -> bool {
    if a.x == b.x {
        // Vertical segment.
        point.x == a.x && point.y.0 >= a.y.0.min(b.y.0) && point.y.0 <= a.y.0.max(b.y.0)
    } else if a.y == b.y {
        // Horizontal segment.
        point.y == a.y && point.x.0 >= a.x.0.min(b.x.0) && point.x.0 <= a.x.0.max(b.x.0)
    } else {
        false
    }
}

/// Which field of a property the editor types into: its value or its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PropertyField {
    /// The property's value.
    #[default]
    Value,
    /// The property's name.
    Name,
}

/// The property editor's state: the symbol it lists, the property the
/// cursor is on, the text being typed, the field being typed into, and
/// whether typing is in progress.
#[derive(Clone, Debug)]
pub struct PropertyEdit {
    /// The symbol being edited.
    pub symbol_uuid: uuid::Uuid,
    /// The property the cursor is on, as an index into the symbol's
    /// properties.
    pub index: usize,
    /// The text being typed into the field.
    pub text: String,
    /// Which field the typed text goes to.
    pub field: PropertyField,
    /// Whether typing is in progress.
    pub typing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::Part;
    use elec_core::geometry::{Millimetres, Point};

    fn fresh() -> Shell {
        Shell::new(Project::new("/home/me/robot/robot.kicad_pro"))
    }

    fn press(shell: &mut Shell, keys: &[Key]) -> Vec<Action> {
        keys.iter().filter_map(|key| shell.key(*key)).collect()
    }

    fn point(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    #[test]
    fn a_new_shell_is_in_normal_mode() {
        let shell = fresh();
        assert_eq!(shell.mode(), Mode::Normal);
        assert_eq!(shell.status(), "robot: no boards");
        assert!(!shell.palette().open);
        assert!(!shell.wants_quit());
    }

    #[test]
    fn ctrl_k_opens_the_palette_and_escape_closes_it() {
        let mut shell = fresh();
        assert_eq!(shell.key(Key::Ctrl('k')), Some(Action::OpenPalette));
        assert_eq!(shell.mode(), Mode::Palette);
        assert!(shell.palette().open);

        assert_eq!(shell.key(Key::Escape), Some(Action::Close));
        assert_eq!(shell.mode(), Mode::Normal);
        assert!(!shell.palette().open);
    }

    #[test]
    fn help_lists_the_keys_of_the_mode_it_was_opened_from() {
        let mut shell = fresh();
        shell.key(Key::Char('?'));
        assert_eq!(shell.mode(), Mode::Help);
        let keys: Vec<String> = shell.help().into_iter().map(|e| e.key).collect();
        // The schematic context's canvas and edit keys, then global: `:`,
        // `?`, `q`, Ctrl+K, Ctrl+Q.
        assert_eq!(
            keys,
            [
                "+", "-", "=", "E", "R", "U", "W", "a", "b", "d", "e", "f", "h", "j", "k", "l",
                "m", "p", "r", "u", "w", "x", "Ctrl+E", "Ctrl+G", "Ctrl+L", "Ctrl+N", "Ctrl+P",
                "Ctrl+S", "Ctrl+Y", "Enter", "Esc", "↑", "↓", "←", "→", ":", "?", "q", "Ctrl+K",
                "Ctrl+Q", "Esc", "?"
            ]
        );

        shell.key(Key::Escape);
        assert_eq!(shell.mode(), Mode::Normal);

        // In the palette every character, `?` included, goes to the query.
        shell.key(Key::Ctrl('k'));
        assert_eq!(shell.key(Key::Char('?')), Some(Action::PaletteType('?')));
        assert_eq!(shell.mode(), Mode::Palette);
        assert_eq!(shell.palette().query, "?");
    }

    #[test]
    fn typing_filters_the_palette_and_enter_runs_the_selection() {
        let mut project = Project::new("/home/me/robot/robot.kicad_pro");
        elec_core::command::add_board(&mut project, "main", vec![]).unwrap();
        elec_core::command::add_board(&mut project, "panel", vec![]).unwrap();
        let mut shell = Shell::new(project);
        assert_eq!(shell.status(), "robot: boards: main, panel");

        shell.key(Key::Ctrl('k'));
        assert_eq!(shell.palette_matches().len(), 9);
        assert_eq!(
            press(
                &mut shell,
                &[Key::Char('b'), Key::Char('r'), Key::Char('d')]
            ),
            [
                Action::PaletteType('b'),
                Action::PaletteType('r'),
                Action::PaletteType('d')
            ]
        );
        let matches = shell.palette_matches();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].1, "Boards");

        assert_eq!(shell.key(Key::Enter), Some(Action::PaletteRun));
        assert_eq!(shell.mode(), Mode::Normal);
        assert_eq!(shell.status(), "boards: main, panel");
    }

    #[test]
    fn enter_with_no_match_runs_nothing() {
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        press(&mut shell, &[Key::Char('z'), Key::Char('z')]);
        assert_eq!(shell.palette_matches().len(), 0);
        assert_eq!(shell.key(Key::Enter), Some(Action::PaletteRun));
        assert_eq!(shell.mode(), Mode::Palette, "the palette stays open");
    }

    #[test]
    fn a_palette_entry_can_close_the_palette_or_the_application() {
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        press(
            &mut shell,
            &[
                Key::Char('h'),
                Key::Char('e'),
                Key::Char('l'),
                Key::Char('p'),
            ],
        );
        assert_eq!(shell.palette().selection(), Some(Action::ToggleHelp));
        shell.key(Key::Enter);
        assert_eq!(shell.mode(), Mode::Help);
        let keys: Vec<String> = shell.help().into_iter().map(|e| e.key).collect();
        assert!(
            keys.contains(&"Ctrl+K".to_string()),
            "help describes normal mode, the mode the palette left"
        );

        shell.key(Key::Escape);
        shell.key(Key::Ctrl('k'));
        // Select all, then Quit.
        for _ in 0..8 {
            shell.key(Key::ArrowDown);
        }
        shell.key(Key::Enter);
        assert!(shell.wants_quit());
    }

    #[test]
    fn the_arrow_keys_move_the_selection() {
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        assert_eq!(
            press(&mut shell, &[Key::ArrowDown, Key::ArrowDown, Key::ArrowUp]),
            [Action::PaletteDown, Action::PaletteDown, Action::PaletteUp]
        );
        assert!(shell.is_selected(1));
    }

    #[test]
    fn backspace_edits_the_query() {
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        press(&mut shell, &[Key::Char('b'), Key::Char('x')]);
        assert_eq!(shell.palette_matches().len(), 0);
        assert_eq!(shell.key(Key::Backspace), Some(Action::PaletteBackspace));
        assert_eq!(shell.palette_matches().len(), 1);
    }

    #[test]
    fn every_binding_dispatches_its_action_and_does_it() {
        let mut shell = fresh();
        assert_eq!(
            shell.key(Key::Enter),
            Some(Action::PlaceSymbol),
            "Enter places the highlighted symbol of the chooser; with the chooser\n            // closed it places nothing"
        );

        // Normal mode.
        assert_eq!(shell.key(Key::Ctrl('q')), Some(Action::Quit));
        assert!(shell.wants_quit());

        // Help mode.
        {
            let under = Mode::Normal;
            let mut shell = fresh();
            shell.key(Key::Char('?'));
            assert_eq!(shell.mode(), Mode::Help);
            assert_eq!(shell.key(Key::Char('?')), Some(Action::ToggleHelp));
            assert_eq!(shell.mode(), under);
            shell.key(Key::Char('?'));
            assert_eq!(shell.key(Key::Escape), Some(Action::Close));
            assert_eq!(shell.mode(), under);
        }

        // Palette mode: every bound key runs its action.
        let opened = fresh().bindings(Mode::Palette);
        for binding in opened {
            let mut shell = fresh();
            shell.key(Key::Ctrl('k'));
            assert_eq!(
                shell.key(binding.key),
                Some(binding.action),
                "{}",
                binding.key
            );
            assert_ne!(shell.mode(), Mode::Help, "{}", binding.key);
        }
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        shell.key(Key::Escape);
        assert_eq!(shell.mode(), Mode::Normal, "Escape closes the palette");

        // Palette typing is not a binding but is documented in help.
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        assert_eq!(shell.key(Key::Char('b')), Some(Action::PaletteType('b')));
        assert_eq!(shell.palette().query, "b");
    }

    #[test]
    fn every_palette_entry_is_reachable_by_typing_its_label() {
        let mut shell = fresh();
        shell.key(Key::Ctrl('k'));
        for (action, label, _) in Action::palette_entries() {
            let mut shell = fresh();
            shell.key(Key::Ctrl('k'));
            for c in label.chars() {
                shell.key(Key::Char(c));
            }
            assert_eq!(shell.palette().selection(), Some(*action), "{label}");
        }
    }

    fn divider_project() -> (std::path::PathBuf, Project) {
        let dir = std::env::temp_dir().join(format!("elec-shell-canvas-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("robot.kicad_sch"),
            include_str!("../../elec-kicad/fixtures/kicad-10/divider.kicad_sch"),
        )
        .unwrap();
        let kicad_pro = dir.join("robot.kicad_pro");
        std::fs::write(&kicad_pro, "{}").unwrap();
        let project = Project::new(kicad_pro);
        (dir, project)
    }

    #[test]
    fn a_shell_shows_the_root_sheet_and_fits_it_once_the_canvas_is_known() {
        let (dir, project) = divider_project();
        let mut shell = Shell::new(project);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(shell.status(), "robot: no boards");
        assert_eq!(shell.sheet().file.document.items.len(), 8);
        // every item once, and a symbol's body, its shown non-empty fields
        // and two pins each
        assert_eq!(shell.drawing().elements().len(), 6 + 2 * 5);
        // Until the window reports its canvas, the sheet is shown from home.
        assert_eq!(shell.viewport(), Viewport::default());
        shell.canvas_seen([1200.0, 776.0]);
        let view = shell.viewport();
        assert!(view.scale() > 4.0, "fitted: {}", view.scale());
        let bounds = shell.drawing().bounds();
        assert!(view.visible([1200.0, 776.0]).contains(bounds.min));
        assert!(view.visible([1200.0, 776.0]).contains(bounds.max));
        // a later canvas does not undo a zoom
        let before = shell.viewport();
        shell.canvas_seen([800.0, 600.0]);
        assert_eq!(shell.viewport(), before);
        assert_eq!(shell.canvas(), [800.0, 600.0]);
    }

    #[test]
    fn a_sheet_that_cannot_be_read_is_reported_and_shown_empty() {
        let dir = std::env::temp_dir().join(format!("elec-shell-bad-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("robot.kicad_sch"), "(kicad_sch (version 1))").unwrap();
        let shell = Shell::new(Project::new(dir.join("robot.kicad_pro")));
        std::fs::remove_dir_all(&dir).unwrap();
        let status = shell.status();
        assert!(
            status.starts_with("robot: no boards; cannot read robot.kicad_sch: "),
            "{status}"
        );
        assert!(status.contains("1"), "{status}");
        assert!(shell.drawing().elements().is_empty());
    }

    /// A shell over the divider fixture, its drawing fitted to a
    /// 1200×800 canvas.
    fn fitted() -> Shell {
        let (dir, project) = divider_project();
        let mut shell = Shell::new(project);
        std::fs::remove_dir_all(&dir).unwrap();
        shell.canvas_seen([1200.0, 800.0]);
        shell
    }

    #[test]
    fn the_canvas_keys_scroll_by_a_fifth_and_zoom_by_a_step() {
        let home = fitted().viewport();

        // Each scroll moves the centre a fifth of the canvas that way, so
        // that the drawing moves the other way; nothing else changes.
        for (key, action, dx, dy) in [
            (Key::Char('h'), Action::PanLeft, -1.0, 0.0),
            (Key::ArrowLeft, Action::PanLeft, -1.0, 0.0),
            (Key::Char('l'), Action::PanRight, 1.0, 0.0),
            (Key::ArrowRight, Action::PanRight, 1.0, 0.0),
            (Key::Char('k'), Action::PanUp, 0.0, -1.0),
            (Key::ArrowUp, Action::PanUp, 0.0, -1.0),
            (Key::Char('j'), Action::PanDown, 0.0, 1.0),
            (Key::ArrowDown, Action::PanDown, 0.0, 1.0),
        ] {
            let mut shell = fitted();
            assert_eq!(shell.key(key), Some(action), "{key}");
            let view = shell.viewport();
            let millimetres = |points: f32| f64::from(points * PAN_STEP / view.scale());
            assert!(
                (view.centre().x.0 - home.centre().x.0 - dx * millimetres(1200.0)).abs() < 1e-6,
                "{key}: {:?}",
                view.centre()
            );
            assert!(
                (view.centre().y.0 - home.centre().y.0 - dy * millimetres(800.0)).abs() < 1e-6,
                "{key}: {:?}",
                view.centre()
            );
            assert_eq!(view.scale(), home.scale(), "{key}");
        }

        // A zoom step scales about the centre of the canvas, and its
        // opposite undoes it.
        let mut shell = fitted();
        assert_eq!(shell.key(Key::Char('+')), Some(Action::ZoomIn));
        let zoomed = shell.viewport();
        assert!((zoomed.scale() - home.scale() * 1.25).abs() < 1e-4);
        assert_eq!(zoomed.centre(), home.centre());
        assert_eq!(shell.key(Key::Char('-')), Some(Action::ZoomOut));
        assert!((shell.viewport().scale() - home.scale()).abs() < 1e-4);

        // Fitting shows the whole drawing again after a zoom and a scroll.
        shell.key(Key::Char('='));
        shell.key(Key::Char('j'));
        assert_ne!(shell.viewport(), home);
        assert_eq!(shell.key(Key::Char('f')), Some(Action::ZoomFit));
        assert_eq!(shell.viewport(), home);
    }

    #[test]
    fn a_hit_on_the_canvas_names_the_topmost_item_and_its_pin() {
        let shell = fitted();
        let view = shell.viewport();
        let canvas = |x: f64, y: f64| view.to_canvas(point(x, y), [1200.0, 800.0]);
        let first_pin = shell
            .drawing()
            .elements()
            .iter()
            .find(|e| e.part == Part::Pin("1".to_owned()))
            .expect("R1's pin 1");

        // R1's pin 1 is at (50.8, 54.61): the canvas position it is drawn
        // at hits the pin, naming its symbol.
        assert_eq!(
            shell.hit(canvas(50.8, 54.7)),
            Some(Hit {
                item: first_pin.item,
                part: Part::Pin("1".to_owned())
            })
        );
        // the junction at (50.8, 73.66) is over the wires that meet there
        let hit = shell.hit(canvas(50.8, 73.66)).expect("the junction");
        assert_eq!(hit.part, Part::Item);
        assert_ne!(hit.item, first_pin.item);
        // a wire beside the junction
        assert_eq!(
            shell.hit(canvas(60.0, 73.66)).expect("the wire").part,
            Part::Item
        );
        // empty sheet
        assert_eq!(shell.hit(canvas(0.0, 0.0)), None);
        // The tolerance is in points: 3 points off the wire is still on it,
        // 6 are not.
        let [x, y] = canvas(60.0, 73.66);
        assert!(shell.hit([x, y + 3.0]).is_some());
        assert!(shell.hit([x, y + 6.0]).is_none());
    }

    #[test]
    fn the_wheel_zooms_by_a_step_a_turn_under_the_pointer_and_a_drag_pans() {
        let mut shell = fitted();
        let home = shell.viewport();
        // The pointer over the junction at (50.8, 73.66).
        let anchor = home.to_canvas(point(50.8, 73.66), [1200.0, 800.0]);

        // One turn in is one zoom step, about the pointer: the sheet point
        // under it stays there.
        assert!(shell.wheel(1.0, anchor));
        let zoomed = shell.viewport();
        assert!((zoomed.scale() - home.scale() * ZOOM_STEP).abs() < 1e-4);
        let under = zoomed.to_canvas(point(50.8, 73.66), [1200.0, 800.0]);
        assert!((under[0] - anchor[0]).abs() < 1e-3 && (under[1] - anchor[1]).abs() < 1e-3);
        assert!(shell.hit(under).is_some());

        // A half turn out is half a step out; a whole one undoes the first.
        assert!(shell.wheel(-0.5, anchor));
        assert!((shell.viewport().scale() * ZOOM_STEP.sqrt() - zoomed.scale()).abs() < 1e-4);
        assert!(shell.wheel(-0.5, anchor));
        assert!((shell.viewport().scale() - home.scale()).abs() < 1e-4);

        // No turn is no zoom; the ends of the range stop it.
        assert!(!shell.wheel(0.0, anchor));
        while shell.wheel(1.0, anchor) {}
        assert_eq!(shell.viewport().scale(), crate::viewport::SCALE_RANGE.1);

        // A drag of the mouse moves the drawing with it.
        let before = shell.viewport();
        shell.pan([30.0, -12.0]);
        let per_point = 1.0 / f64::from(before.scale());
        assert!(
            (shell.viewport().centre().x.0 - before.centre().x.0 + 30.0 * per_point).abs() < 1e-6
        );
        assert!(
            (shell.viewport().centre().y.0 - before.centre().y.0 - 12.0 * per_point).abs() < 1e-6
        );
    }

    #[test]
    fn only_the_elements_on_the_canvas_are_in_view() {
        let mut shell = fitted();
        let all = shell.drawing().elements().len();
        assert!(shell.visible().count() > 0);
        assert!(shell.visible().count() <= all);

        // Fitted, everything drawn is on the canvas.
        shell.run(Action::ZoomFit);
        assert_eq!(shell.visible().count(), all);
        // Zoomed in on the middle of the sheet, the drawing's far corners
        // are off the canvas: fewer elements are in view, the fewer the
        // closer the zoom.
        shell.key(Key::Char('+'));
        let once = shell.visible().count();
        assert!(once < all, "{once} of {all}");
        shell.key(Key::Char('+'));
        assert!(shell.visible().count() <= once);
        // Scrolled far away, nothing is.
        for _ in 0..40 {
            shell.key(Key::Char('l'));
        }
        assert_eq!(shell.visible().count(), 0);
    }

    #[test]
    fn zooming_by_hand_keeps_the_sheet_point_under_the_anchor_still() {
        let mut shell = fitted();
        let before = shell.viewport();
        shell.zoom(2.0, [300.0, 200.0]);
        let under = before.to_document([300.0, 200.0], [1200.0, 800.0]);
        let after = shell.viewport();
        let moved = after.to_canvas(under, [1200.0, 800.0]);
        assert!((moved[0] - 300.0).abs() < 1e-3 && (moved[1] - 200.0).abs() < 1e-3);
        // a drag of the mouse moves the drawing with it
        shell.pan([40.0, -10.0]);
        let per_point = 1.0 / f64::from(after.scale());
        assert!(
            (shell.viewport().centre().x.0 - after.centre().x.0 + 40.0 * per_point).abs() < 1e-6
        );
        assert!(
            (shell.viewport().centre().y.0 - after.centre().y.0 - 10.0 * per_point).abs() < 1e-6
        );
    }

    #[test]
    fn a_status_shows_the_boards_after_a_change() {
        let mut shell = fresh();
        assert_eq!(shell.status(), "robot: no boards");
        elec_core::command::add_board(&mut shell.project, "main", vec![]).unwrap();
        shell.run(Action::ShowBoards);
        assert_eq!(shell.status(), "boards: main");
    }

    #[test]
    fn a_key_from_the_keymap_dispatches_its_action() {
        let keymap = Keymap::parse(
            r#"[global]
"x" = "app.quit"
[plotter]
"b" = "help.toggle"
"#,
        )
        .unwrap();
        let mut shell = fresh().with_keymap(keymap);
        assert_eq!(
            shell.context(),
            Context::Schematic,
            "the schematic is what the shell shows first"
        );
        assert_eq!(
            shell.key(Key::Char('b')),
            None,
            "the file replaced the defaults"
        );
        assert_eq!(shell.key(Key::Char('?')), None);
        assert_eq!(shell.key(Key::Ctrl('k')), None);

        assert_eq!(shell.key(Key::Char('x')), Some(Action::Quit));
        assert!(shell.wants_quit());

        shell.set_context(Context::Plotter);
        assert_eq!(shell.context(), Context::Plotter);
        assert_eq!(shell.key(Key::Char('b')), Some(Action::ToggleHelp));
        assert_eq!(shell.mode(), Mode::Help);
        let keys: Vec<String> = shell.help().into_iter().map(|e| e.key).collect();
        assert_eq!(
            keys,
            ["b", "x", "Esc", "?"],
            "help shows the plotter keys, then the global ones"
        );
    }

    #[test]
    fn a_keymap_loaded_from_a_file_drives_the_shell() {
        let dir = std::env::temp_dir().join(format!("elec-shell-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keymap.toml");
        std::fs::write(&path, "[global]\n\"z\" = \"project.show_boards\"\n").unwrap();
        let keymap = Keymap::load_from(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let mut shell = fresh().with_keymap(keymap);
        elec_core::command::add_board(&mut shell.project, "main", vec![]).unwrap();
        assert_eq!(shell.key(Key::Char('z')), Some(Action::ShowBoards));
        assert_eq!(shell.status(), "boards: main");
    }

    #[test]
    fn recovery_restores_the_autosaved_document() {
        let dir = std::env::temp_dir().join(format!("elec-shell-recover-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = elec_core::project::Project::new(
            dir.join("robot.kicad_pro").to_string_lossy().into_owned(),
        );

        // An autosave with one symbol, and a sheet on disk without one.
        let mut file = crate::sheet::Sheet::empty();
        file.file
            .document
            .items
            .push(elec_core::schematic::Item::Symbol(
                elec_core::schematic::SymbolInstance::new(
                    "Device:R",
                    elec_core::geometry::Placement {
                        position: point(0.0, 0.0),
                        rotation: elec_core::geometry::Degrees(0.0),
                        mirror: None,
                    },
                ),
            ));
        crate::autosave::save(&project, &file.file, 500).unwrap();

        // Opening the project offers the autosave for recovery.
        let mut shell = Shell::new(project);
        assert!(
            shell.pending_recovery().is_some(),
            "an autosave was offered"
        );

        // Recovery restores the autosaved document over the empty disk sheet.
        shell.recover();
        assert_eq!(shell.sheet().file.document.items.len(), 1);
        assert_eq!(shell.status(), "recovered from autosave");
        assert!(shell.pending_recovery().is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! How the window is divided: workspaces, each a tree of areas, each area
//! showing one view.
//!
//! Any area can be split, closed, swapped, docked to a side of another or
//! given another view, so the user shapes the window as they like. This is
//! data and geometry only; [`crate::desk`] draws it and turns the mouse
//! into calls here.
//!
//! A layout is read from the project (`.elec/layout.toml`), else from the
//! user's own default (`~/.config/circuitwright/layout.toml`), else it is
//! [`Layout::factory`].

use std::path::{Path, PathBuf};

use eframe::egui::{Pos2, Rect, pos2};
use serde::{Deserialize, Serialize};

/// The room between two areas, in points.
pub const GAP: f32 = 4.0;
/// The least width or height a dragged border leaves an area.
pub const MIN_SIDE: f32 = 90.0;
/// The range a split's ratio is kept in, whatever a file says.
const RATIO: std::ops::RangeInclusive<f32> = 0.05..=0.95;

/// What an area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    Files,
    Editor,
    Schematic,
    Pcb,
    #[serde(rename = "3d")]
    View3d,
    Plots,
    Thermal,
    Tests,
    /// The firmware as it runs.
    Live,
    Problems,
    /// The catalogue of the libraries.
    Parts,
    /// The talk with a language model.
    Assistant,
    /// The KiCad schematic editor.
    Sheet,
}

impl View {
    /// Every view, as the view menu lists them.
    pub const ALL: [View; 13] = [
        View::Editor,
        View::Schematic,
        View::Pcb,
        View::View3d,
        View::Plots,
        View::Thermal,
        View::Tests,
        View::Live,
        View::Problems,
        View::Parts,
        View::Assistant,
        View::Files,
        View::Sheet,
    ];

    pub fn name(self) -> &'static str {
        match self {
            View::Files => "Files",
            View::Editor => "Code",
            View::Schematic => "Schematic",
            View::Pcb => "PCB",
            View::View3d => "3D",
            View::Plots => "Sim Results",
            View::Thermal => "Thermal",
            View::Tests => "Tests",
            View::Live => "Live",
            View::Problems => "Problems",
            View::Parts => "Parts",
            View::Assistant => "Assistant",
            View::Sheet => "KiCad Sheet",
        }
    }
}

/// An area's identity: it keeps what the area shows (pan, zoom, camera)
/// with the area while it moves around. Not stored in files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AreaId(pub u64);

/// Which way a split divides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Axis {
    /// Side by side.
    Columns,
    /// One above the other.
    Rows,
}

/// A side of an area another can dock to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// A part of a workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Node {
    Area {
        #[serde(skip)]
        id: AreaId,
        view: View,
    },
    Split {
        axis: Axis,
        /// The first part's share of the room.
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

impl Node {
    fn area(view: View) -> Self {
        Node::Area { id: AreaId::default(), view }
    }

    fn split(axis: Axis, ratio: f32, first: Node, second: Node) -> Self {
        Node::Split { axis, ratio, first: Box::new(first), second: Box::new(second) }
    }

    /// The areas, first to last.
    pub fn areas(&self) -> Vec<(AreaId, View)> {
        match self {
            Node::Area { id, view } => vec![(*id, *view)],
            Node::Split { first, second, .. } => {
                let mut areas = first.areas();
                areas.extend(second.areas());
                areas
            }
        }
    }

    fn find(&mut self, wanted: AreaId) -> Option<&mut Node> {
        match self {
            Node::Area { id, .. } => (*id == wanted).then_some(self),
            Node::Split { first, second, .. } => {
                first.find(wanted).or_else(|| second.find(wanted))
            }
        }
    }

    /// Takes the area out; its sibling gets the room. `false` when it is
    /// not below this node.
    fn remove(&mut self, wanted: AreaId) -> bool {
        let Node::Split { first, second, .. } = self else {
            return false;
        };
        let is = |node: &Node| matches!(node, Node::Area { id, .. } if *id == wanted);
        let kept = if is(first) {
            second
        } else if is(second) {
            first
        } else {
            return first.remove(wanted) || second.remove(wanted);
        };
        *self = std::mem::replace(kept, Node::area(View::Editor));
        true
    }

    fn joinable(&self, a: AreaId, b: AreaId) -> bool {
        let Node::Split { first, second, .. } = self else {
            return false;
        };
        match (&**first, &**second) {
            (Node::Area { id: one, .. }, Node::Area { id: two, .. }) => {
                (*one, *two) == (a, b) || (*one, *two) == (b, a)
            }
            _ => first.joinable(a, b) || second.joinable(a, b),
        }
    }

    /// Gives every area an id of its own and every ratio a sane value.
    fn settle(&mut self, next: &mut u64) {
        match self {
            Node::Area { id, .. } => {
                *id = AreaId(*next);
                *next += 1;
            }
            Node::Split { ratio, first, second, .. } => {
                *ratio = sane(*ratio);
                first.settle(next);
                second.settle(next);
            }
        }
    }

    fn place(&self, rect: Rect, path: &mut Vec<bool>, placed: &mut Placed) {
        let (axis, ratio, first, second) = match self {
            Node::Area { id, view } => {
                placed.areas.push((*id, *view, rect));
                return;
            }
            Node::Split { axis, ratio, first, second } => (*axis, *ratio, first, second),
        };
        let (mut one, mut two, mut border) = (rect, rect, rect);
        match axis {
            Axis::Columns => {
                let x = (rect.left() + rect.width() * ratio - GAP / 2.0).round();
                one.max.x = x;
                (border.min.x, border.max.x) = (x, x + GAP);
                two.min.x = x + GAP;
            }
            Axis::Rows => {
                let y = (rect.top() + rect.height() * ratio - GAP / 2.0).round();
                one.max.y = y;
                (border.min.y, border.max.y) = (y, y + GAP);
                two.min.y = y + GAP;
            }
        }
        placed.borders.push(Border { path: path.clone(), axis, rect: border, within: rect });
        path.push(false);
        first.place(one, path, placed);
        path.pop();
        path.push(true);
        second.place(two, path, placed);
        path.pop();
    }
}

fn sane(ratio: f32) -> f32 {
    if ratio.is_finite() { ratio.clamp(*RATIO.start(), *RATIO.end()) } else { 0.5 }
}

/// Where everything of a workspace is on the screen.
#[derive(Debug, Clone, Default)]
pub struct Placed {
    pub areas: Vec<(AreaId, View, Rect)>,
    pub borders: Vec<Border>,
}

/// The gap between the two parts of a split.
#[derive(Debug, Clone, PartialEq)]
pub struct Border {
    /// The way from the root: `false` for a first part, `true` for a second.
    path: Vec<bool>,
    pub axis: Axis,
    pub rect: Rect,
    /// The room the split divides.
    within: Rect,
}

/// What a workspace is for, of those that only a project with a program needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    /// Writing and building programs.
    Firmware,
    /// The circuit with its programs as they run.
    Live,
}

/// A named arrangement of areas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<Purpose>,
    pub root: Node,
    /// The area that has the whole window for now.
    #[serde(skip)]
    pub maximized: Option<AreaId>,
}

/// All of the window's arrangements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// The workspace shown.
    pub active: usize,
    /// Whether it got the workspaces for programs, so that one that the user
    /// deleted does not come back.
    #[serde(default)]
    has_programs: bool,
    pub workspaces: Vec<Workspace>,
    /// Whether the project has a program, and so those workspaces are shown.
    #[serde(skip)]
    programs: bool,
    #[serde(skip)]
    next_id: u64,
}

/// The files a layout is kept in.
#[derive(Debug, Clone)]
pub struct Files {
    pub project: PathBuf,
    pub user: PathBuf,
}

impl Files {
    /// The files for the project in `root`.
    pub fn of(root: &Path) -> Self {
        Self {
            project: root.join(cw_core::project::SIDECAR_DIR).join("layout.toml"),
            user: crate::settings::Settings::default_path().with_file_name("layout.toml"),
        }
    }
}

impl Layout {
    /// A layout from its parts, checked and with ids given out.
    fn settled(active: usize, workspaces: Vec<Workspace>) -> Self {
        let mut layout = Self { active, has_programs: false, workspaces, programs: false, next_id: 0 };
        layout.active = active.min(layout.workspaces.len().saturating_sub(1));
        for workspace in &mut layout.workspaces {
            workspace.root.settle(&mut layout.next_id);
        }
        layout
    }

    /// One workspace of one area.
    pub fn single(view: View) -> Self {
        Self::settled(0, vec![workspace("Main", Node::area(view))])
    }

    /// The layout the application comes with. `kicad` adds a workspace
    /// for the project's KiCad sheet.
    pub fn factory(kicad: bool) -> Self {
        use Axis::{Columns, Rows};
        use View::*;
        let area = Node::area;
        let split = Node::split;
        let mut workspaces = vec![
            workspace(
                "Design",
                split(
                    Columns,
                    0.13,
                    area(Files),
                    split(
                        Columns,
                        0.42,
                        split(Rows, 0.8, area(Editor), area(Problems)),
                        split(
                            Rows,
                            0.55,
                            area(Schematic),
                            split(Columns, 0.5, area(Pcb), area(View3d)),
                        ),
                    ),
                ),
            ),
            workspace(
                "Parts",
                split(
                    Columns,
                    0.64,
                    area(Parts),
                    split(Rows, 0.6, area(Schematic), area(Editor)),
                ),
            ),
            workspace(
                "Board",
                split(
                    Columns,
                    0.3,
                    area(Editor),
                    split(Columns, 0.55, area(Pcb), area(View3d)),
                ),
            ),
            workspace(
                "Simulate",
                split(
                    Columns,
                    0.35,
                    split(Rows, 0.6, area(Editor), area(Schematic)),
                    split(
                        Rows,
                        0.65,
                        area(Plots),
                        split(Columns, 0.5, area(Thermal), area(Tests)),
                    ),
                ),
            ),
            workspace(
                "Assist",
                split(
                    Columns,
                    0.36,
                    area(Editor),
                    split(Columns, 0.45, area(Schematic), area(Assistant)),
                ),
            ),
        ];
        if kicad {
            workspaces.push(workspace("KiCad", split(Columns, 0.15, area(Files), area(Sheet))));
        }
        Self::settled(0, workspaces)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("a layout is always valid TOML")
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        let layout: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        if layout.workspaces.is_empty() {
            return Err("it has no workspaces".into());
        }
        let has_programs = layout.has_programs;
        Ok(Self { has_programs, programs: has_programs, ..Self::settled(layout.active, layout.workspaces) })
    }

    /// The first of `files` that holds a layout, or the factory's, and
    /// what was wrong with a file passed over.
    pub fn load(files: &Files, kicad: bool) -> (Self, Option<String>) {
        let mut problem = None;
        for path in [&files.project, &files.user] {
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            match Self::from_toml(&text) {
                Ok(layout) => return (layout, problem),
                Err(error) => problem = Some(format!("{} ignored: {error}", path.display())),
            }
        }
        (Self::factory(kicad), problem)
    }

    /// Writes the layout, creating the directory it goes in.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml())
    }

    /// Shows the workspaces for programs, or not. A layout that never had them
    /// gets them, before the one for the assistant.
    pub fn show_programs(&mut self, programs: bool) {
        self.programs = programs;
        if programs && !self.has_programs {
            self.has_programs = true;
            let at = self.workspaces.iter().position(|w| w.name == "Assist").unwrap_or(self.workspaces.len());
            let new = programs_workspaces().map(|mut new| {
                new.root.settle(&mut self.next_id);
                new.name = self.free_name(&new.name);
                new
            });
            if self.active >= at {
                self.active += new.len();
            }
            self.workspaces.splice(at..at, new);
        }
        let shown = self.shown();
        if !shown.contains(&self.active) {
            self.active = shown.first().copied().unwrap_or(0);
        }
    }

    /// The workspaces that the project needs, by their index.
    pub fn shown(&self) -> Vec<usize> {
        (0..self.workspaces.len()).filter(|index| self.programs || self.workspaces[*index].purpose.is_none()).collect()
    }

    /// Shows the next workspace, or the one before.
    pub fn step(&mut self, forward: bool) {
        let shown = self.shown();
        if let Some(at) = shown.iter().position(|index| *index == self.active) {
            let step = if forward { 1 } else { shown.len() - 1 };
            self.active = shown[(at + step) % shown.len()];
        }
    }

    /// Goes to where the programs run. Returns whether there is such a
    /// workspace; the user may have deleted it.
    pub fn go_live(&mut self) -> bool {
        let live = self.shown().into_iter().find(|index| self.workspaces[*index].purpose == Some(Purpose::Live));
        self.active = live.unwrap_or(self.active);
        live.is_some()
    }

    /// `name`, or that with a number when there is such a workspace.
    fn free_name(&self, name: &str) -> String {
        let free = |name: &String| self.workspaces.iter().all(|w| w.name != *name);
        let numbered = (2..).map(|n| format!("{name} {n}"));
        std::iter::once(name.to_string()).chain(numbered).find(free).expect("some number is free")
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.active]
    }

    /// The areas of the workspace shown, first to last.
    pub fn areas(&self) -> Vec<(AreaId, View)> {
        self.workspace().root.areas()
    }

    pub fn view(&self, id: AreaId) -> Option<View> {
        self.areas().into_iter().find(|area| area.0 == id).map(|area| area.1)
    }

    pub fn set_view(&mut self, id: AreaId, new: View) {
        if let Some(Node::Area { view, .. }) = self.workspace_mut().root.find(id) {
            *view = new;
        }
    }

    /// Divides an area in two, both showing what it showed, and returns
    /// the new second one.
    pub fn split(&mut self, id: AreaId, axis: Axis, ratio: f32) -> Option<AreaId> {
        let new = AreaId(self.next_id);
        let workspace = self.workspace_mut();
        let node = workspace.root.find(id)?;
        let Node::Area { view, .. } = *node else {
            return None;
        };
        *node = Node::split(axis, sane(ratio), node.clone(), Node::Area { id: new, view });
        workspace.maximized = None;
        self.next_id += 1;
        Some(new)
    }

    /// Closes an area. The last one stays: `false`.
    pub fn close(&mut self, id: AreaId) -> bool {
        let workspace = self.workspace_mut();
        if workspace.maximized == Some(id) {
            workspace.maximized = None;
        }
        workspace.root.remove(id)
    }

    /// Puts each of two areas where the other was.
    pub fn swap(&mut self, a: AreaId, b: AreaId) {
        let root = &mut self.workspace_mut().root;
        let (Some(one), Some(two)) = (root.find(a).cloned(), root.find(b).cloned()) else {
            return;
        };
        // `a`'s place holds `b` only after `b`'s own place has been found.
        if a != b {
            const NOBODY: AreaId = AreaId(u64::MAX);
            *root.find(a).expect("found above") = Node::Area { id: NOBODY, view: View::Editor };
            *root.find(b).expect("found above") = one;
            *root.find(NOBODY).expect("just put there") = two;
        }
    }

    /// Moves an area to a `side` of `target`, taking half its room.
    pub fn dock(&mut self, id: AreaId, target: AreaId, side: Side) -> bool {
        let workspace = self.workspace_mut();
        if id == target || workspace.root.find(target).is_none() {
            return false;
        }
        let Some(moved) = workspace.root.find(id).cloned() else {
            return false;
        };
        workspace.root.remove(id);
        let node = workspace.root.find(target).expect("only `id` was taken out");
        let axis = match side {
            Side::Left | Side::Right => Axis::Columns,
            Side::Top | Side::Bottom => Axis::Rows,
        };
        let (first, second) = match side {
            Side::Left | Side::Top => (moved, node.clone()),
            Side::Right | Side::Bottom => (node.clone(), moved),
        };
        *node = Node::split(axis, 0.5, first, second);
        workspace.maximized = None;
        true
    }

    /// Whether the two areas are the halves of one split, so that one can
    /// take the other's room.
    pub fn can_join(&self, a: AreaId, b: AreaId) -> bool {
        self.workspace().root.joinable(a, b)
    }

    pub fn toggle_maximized(&mut self, id: AreaId) {
        let workspace = self.workspace_mut();
        workspace.maximized = match workspace.maximized {
            Some(_) => None,
            None => Some(id),
        };
    }

    /// Where the areas of the workspace shown go in `rect`.
    pub fn place(&self, rect: Rect) -> Placed {
        let workspace = self.workspace();
        if let Some(area) = workspace
            .maximized
            .and_then(|id| self.areas().into_iter().find(|area| area.0 == id))
        {
            return Placed { areas: vec![(area.0, area.1, rect)], borders: Vec::new() };
        }
        let mut placed = Placed::default();
        workspace.root.place(rect, &mut Vec::new(), &mut placed);
        placed
    }

    /// Moves a border to `pointer`, short of crushing what is next to it.
    pub fn drag_border(&mut self, border: &Border, pointer: Pos2) {
        let (at, start, length) = match border.axis {
            Axis::Columns => (pointer.x, border.within.left(), border.within.width()),
            Axis::Rows => (pointer.y, border.within.top(), border.within.height()),
        };
        let margin = (MIN_SIDE / length.max(1.0)).min(0.5);
        self.set_ratio(border, ((at - start) / length.max(1.0)).clamp(margin, 1.0 - margin));
    }

    /// Makes both sides of a border the same size.
    pub fn even_out(&mut self, border: &Border) {
        self.set_ratio(border, 0.5);
    }

    fn set_ratio(&mut self, border: &Border, new: f32) {
        let mut node = &mut self.workspace_mut().root;
        for second_part in &border.path {
            let Node::Split { first, second, .. } = node else {
                return;
            };
            node = if *second_part { second } else { first };
        }
        if let Node::Split { ratio, .. } = node {
            *ratio = sane(new);
        }
    }

    /// Adds a copy of workspace `index` after it and shows it.
    pub fn duplicate_workspace(&mut self, index: usize) {
        let Some(mut copy) = self.workspaces.get(index).cloned() else {
            return;
        };
        copy.root.settle(&mut self.next_id);
        copy.maximized = None;
        copy.name = self.free_name(&copy.name);
        // The copy is the user's own.
        copy.purpose = None;
        self.workspaces.insert(index + 1, copy);
        self.active = index + 1;
    }

    /// Removes a workspace. The last one stays: `false`.
    pub fn remove_workspace(&mut self, index: usize) -> bool {
        if self.workspaces.len() < 2 || index >= self.workspaces.len() {
            return false;
        }
        self.workspaces.remove(index);
        if self.active > index || self.active == self.workspaces.len() {
            self.active -= 1;
        }
        true
    }

    /// Makes sure `view` is on screen: in the workspace shown, else by
    /// showing one that has it, else by adding it to the one shown.
    pub fn reveal(&mut self, view: View) {
        let has = |w: &Workspace| w.root.areas().iter().any(|area| area.1 == view);
        if !has(self.workspace()) {
            if let Some(index) = self.shown().into_iter().find(|index| has(&self.workspaces[*index])) {
                self.active = index;
            } else {
                // The biggest area has the most room to give.
                let window = Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 1000.0));
                self.workspace_mut().maximized = None;
                let biggest = self
                    .place(window)
                    .areas
                    .into_iter()
                    .max_by(|a, b| a.2.area().total_cmp(&b.2.area()));
                if let Some((id, _, rect)) = biggest {
                    let axis =
                        if rect.width() > rect.height() { Axis::Columns } else { Axis::Rows };
                    if let Some(new) = self.split(id, axis, 0.5) {
                        self.set_view(new, view);
                    }
                }
            }
        }
        let shown = self.workspace().maximized.and_then(|id| self.view(id));
        if shown.is_some_and(|shown| shown != view) {
            self.workspace_mut().maximized = None;
        }
    }
}

fn workspace(name: &str, root: Node) -> Workspace {
    Workspace { name: name.into(), purpose: None, root, maximized: None }
}

/// Those that a project with a program gets.
fn programs_workspaces() -> [Workspace; 2] {
    use Axis::{Columns, Rows};
    use View::*;
    let area = Node::area;
    let split = Node::split;
    let code = split(Rows, 0.78, area(Editor), area(Problems));
    let circuit = split(Rows, 0.5, area(Schematic), area(Live));
    let firmware = split(Columns, 0.14, area(Files), split(Columns, 0.56, code, circuit));
    let live = split(Columns, 0.46, split(Rows, 0.55, area(Schematic), area(View3d)), area(Live));
    [
        Workspace { purpose: Some(Purpose::Firmware), ..workspace("Firmware", firmware) },
        Workspace { purpose: Some(Purpose::Live), ..workspace("Live", live) },
    ]
}

#[cfg(test)]
mod tests;

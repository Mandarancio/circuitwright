//! Where someone has put things on the sheets: the `sheet` blocks of the code.

use std::collections::BTreeMap;

use cw_lang::ast::{Document, Ident, Item, SheetItem, SheetOf};
use cw_lang::units::Value;
use cw_lang::{Diagnostic, Span};

use crate::elaborate::{Elaborator, End, Named};
use crate::section::Subsheet;

/// What to say of a sheet whose parts cannot be where the code puts them.
pub const ON_TOP: &str =
    "parts are on top of each other here, which would join their nets: the sheet is drawn without these places";

/// Where a part is on its sheet, in steps of the pins' grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Put {
    pub at: (i32, i32),
    /// Quarter turns, counter-clockwise.
    pub turns: i32,
    /// Whether left and right change places, once it is turned.
    pub mirrored: bool,
}

impl Put {
    /// Where a symbol is.
    pub fn of(at: &cw_core::geometry::Placement) -> Self {
        use cw_core::geometry::Mirror;
        let cell = |mm: f64| (mm / crate::symbol::GRID).round() as i32;
        let turns = (at.rotation.0 / 90.0).round() as i32;
        // Upside down is half a turn more.
        let more = if at.mirror == Some(Mirror::X) { 2 } else { 0 };
        Self {
            at: (cell(at.position.x.0), cell(at.position.y.0)),
            turns: (turns + more).rem_euclid(4),
            mirrored: at.mirror.is_some(),
        }
    }
}

/// How a net is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way {
    /// Wires for what is near, names for what is far.
    #[default]
    Usual,
    Tags,
    Wires,
}

/// What is said of one sheet.
#[derive(Debug, Default)]
pub(crate) struct Layout {
    /// By the part's index.
    pub parts: BTreeMap<usize, Put>,
    /// Each net by something on it.
    pub nets: Vec<(End, Way)>,
    /// The first block that is about it.
    pub span: Option<Span>,
}

/// All that is said, by the sheet.
pub(crate) struct Layouts(Vec<(Option<Subsheet>, Layout)>);

impl Layouts {
    /// Names that are not there become warnings of the circuit.
    pub fn new(document: &Document, circuit: &mut Elaborator) -> Self {
        let mut all: Vec<(Option<Subsheet>, Layout)> = Vec::new();
        let mut unknown: Vec<&Ident> = Vec::new();
        let mut warnings = Vec::new();
        for item in &document.items {
            let Item::Sheet(block) = item else { continue };
            let of = match &block.of {
                SheetOf::Whole => None,
                SheetOf::File { number: Some(number), .. } => Some(Subsheet::File(*number)),
                SheetOf::File { name, span, .. } => {
                    let message = format!("the project has no file `{name}`");
                    warnings.push(Diagnostic::warning(*span, message));
                    continue;
                }
                SheetOf::Use(name) => match circuit.known_as(&name.name) {
                    Some(Named::Instance(scope)) => Some(Subsheet::Use(circuit.prefix(scope).to_string())),
                    _ => {
                        unknown.push(name);
                        continue;
                    }
                },
            };
            let at = all.iter().position(|sheet| sheet.0 == of).unwrap_or_else(|| {
                all.push((of, Layout { span: Some(block.span), ..Layout::default() }));
                all.len() - 1
            });
            let layout = &mut all[at].1;
            for item in &block.items {
                let (nets, way) = match item {
                    SheetItem::Place(place) => {
                        let Some(Named::Part(part)) = circuit.known_as(&place.part.name) else {
                            unknown.push(&place.part);
                            continue;
                        };
                        let cell = |value: &Value| value.scaled().round() as i32;
                        let turns = place.rot.as_ref().map_or(0.0, Value::scaled) / 90.0;
                        let put = Put {
                            at: (cell(&place.at[0]), cell(&place.at[1])),
                            turns: (turns.round() as i32).rem_euclid(4),
                            mirrored: place.mirrored,
                        };
                        layout.parts.insert(part, put);
                        continue;
                    }
                    SheetItem::Tag(nets, _) => (nets, Way::Tags),
                    SheetItem::Wire(nets, _) => (nets, Way::Wires),
                };
                for net in nets {
                    match circuit.known_as(&net.name) {
                        Some(Named::Node(node)) => {
                            let end = circuit.end_on(node).cloned();
                            layout.nets.extend(end.map(|end| (end, way)));
                        }
                        _ => unknown.push(net),
                    }
                }
            }
        }
        for name in unknown {
            let hint = crate::elaborate::did_you_mean(&name.name, circuit.sheet_names());
            warnings.push(Diagnostic::warning(name.span, format!("there is no `{}`{hint}", name.name)));
        }
        circuit.warnings.append(&mut warnings);
        Self(all)
    }

    /// What is said of a sheet; `None` for that of the whole circuit.
    pub fn of(self, sheet: Option<&Subsheet>) -> Layout {
        let mut all = self.0.into_iter();
        all.find(|one| one.0.as_ref() == sheet).map(|one| one.1).unwrap_or_default()
    }
}

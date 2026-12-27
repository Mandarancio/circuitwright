//! From a place in the code to the parts, the pins and the nets it is about.

use std::collections::BTreeSet;

use cw_doc::{Meanings, Thing};

use crate::index::{Kind, Made, Target};
use crate::project::Project;

/// What to show for a place in the code.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Focus {
    /// By reference.
    pub parts: BTreeSet<String>,
    /// By the part's reference and the pin's number.
    pub pins: BTreeSet<(String, String)>,
    /// By the names in the schematic's netlist.
    pub nets: BTreeSet<String>,
}

impl Focus {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.pins.is_empty() && self.nets.is_empty()
    }
}

impl Project {
    /// What the name at `offset` is on the sheet, or the wire that a `--`
    /// there is. `references` are those of all parts.
    pub fn focus(
        &self,
        file: u32,
        offset: usize,
        meanings: &Meanings,
        references: &[String],
    ) -> Focus {
        let mut focus = Focus::default();
        let Some(used) = self.index.at(file, offset) else {
            focus.nets.extend(meanings.wires_at(file, offset).map(String::from));
            return focus;
        };
        // `U1` of `U1.OUT`.
        let owner = self.index.uses.iter().find(|other| {
            other.span.file == file
                && other.span.end + 1 == used.span.start
                && self.text(file).as_bytes().get(other.span.end) == Some(&b'.')
        });
        let owner = owner.and_then(|owner| match owner.target {
            Target::Symbol(symbol) => Some(symbol),
            _ => None,
        });
        let begin = |prefix: &str| -> Vec<String> {
            references.iter().filter(|name| name.starts_with(prefix)).cloned().collect()
        };
        let symbols = &self.index.symbols;
        // The parts drawn as the kind `kind`.
        let of_kind = |kind: usize| -> Vec<Thing> {
            let parts = (0..symbols.len()).filter(|s| symbols[*s].made == Made::OfKind(kind));
            parts.flat_map(|part| self.drawn_as(part, None, meanings)).collect()
        };
        let pins = |things: Vec<Thing>, number: &str| -> Vec<(String, String)> {
            let part = |thing| match thing {
                Thing::Part(reference) => Some((reference, number.to_string())),
                _ => None,
            };
            things.into_iter().filter_map(part).collect()
        };
        let symbol = match &used.target {
            Target::Symbol(symbol) => *symbol,
            Target::Pin(part, number) => {
                focus.pins.extend(pins(self.drawn_as(*part, None, meanings), number));
                return focus;
            }
            Target::Kind(_) => return focus,
        };
        let known = &symbols[symbol];
        let things = match known.kind {
            Kind::Param | Kind::Module => Vec::new(),
            Kind::PartKind => of_kind(symbol),
            Kind::Circuit => {
                let circuit = known.def.map(|def| (def.file, known.name.clone()));
                let uses = meanings.uses(&circuit).into_iter();
                uses.map(|prefix| Thing::Instance(prefix.to_string())).collect()
            }
            Kind::Pin => {
                let Some(kind) = known.within else { return focus };
                let Made::Pins(all) = &symbols[kind].made else { return focus };
                let things = match owner {
                    Some(part) => self.drawn_as(part, None, meanings),
                    None => of_kind(kind),
                };
                for pin in all.iter().filter(|pin| pin.2 == symbol) {
                    focus.pins.extend(pins(things.clone(), &pin.0));
                }
                return focus;
            }
            _ => self.drawn_as(symbol, owner, meanings),
        };
        for thing in things {
            match thing {
                Thing::Part(reference) => _ = focus.parts.insert(reference),
                Thing::Net(name) => _ = focus.nets.insert(name),
                Thing::Instance(prefix) => focus.parts.extend(begin(&prefix)),
            }
        }
        focus
    }

    /// What a symbol is on the sheet; only within the instance `owner`, when
    /// it is told by that.
    fn drawn_as(&self, symbol: usize, owner: Option<usize>, meanings: &Meanings) -> Vec<Thing> {
        let known = &self.index.symbols[symbol];
        // Supplies are everywhere.
        let supply = matches!(known.kind, Kind::Supply | Kind::Ground);
        let circuit = known.within.filter(|_| !supply).and_then(|circuit| {
            let circuit = &self.index.symbols[circuit];
            Some((circuit.def?.file, circuit.name.clone()))
        });
        let inside = owner.map(|owner| format!("{}_", self.index.symbols[owner].name));
        let all = meanings.of(&circuit, &known.name).iter();
        all.filter(|(prefix, _)| {
            inside.as_ref().is_none_or(|inside| {
                prefix == inside || prefix.ends_with(&format!("_{inside}"))
            })
        })
        .map(|(_, thing)| thing.clone())
        .collect()
    }
}

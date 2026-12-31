//! What the names in the code became on the sheet: the way from a place in
//! the code to what is drawn.

use std::collections::HashMap;

use cw_lang::ast::Ident;
use cw_lang::span::Span;

/// A thing on the sheet.
#[derive(Debug, Clone, PartialEq)]
pub enum Thing {
    /// A part, by its reference.
    Part(String),
    /// A net, by the name the schematic's netlist gives it.
    Net(String),
    /// A circuit in use, by what the references in it begin with: `F1_`.
    Instance(String),
}

/// The name of a circuit where it is written, with its file; `None` for the
/// sheet itself.
pub type Circuit = Option<(u32, String)>;

/// What every name of the code is on the sheet. A name in a circuit is as
/// many things as the circuit is in use.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Meanings {
    /// With each thing, what references and names around it begin with.
    pub(crate) things: HashMap<(Circuit, String), Vec<(String, Thing)>>,
    /// The nets that `--` joins, by the place between two things.
    pub(crate) wires: Vec<(Span, String)>,
    /// The interfaces that the code states, each with a net as it is written
    /// and as the schematic calls it; `None` when that has no pins.
    pub(crate) interfaces: Vec<(Ident, Ident, Option<String>)>,
}

impl Meanings {
    /// What `name` of `circuit` is, wherever that is in use, with what the
    /// references there begin with.
    pub fn of(&self, circuit: &Circuit, name: &str) -> &[(String, Thing)] {
        self.things.get(&(circuit.clone(), name.to_string())).map_or(&[], Vec::as_slice)
    }

    /// What the code of the sheet can call a net by, which the netlist calls
    /// `net`: a name of its own, or else a pin on it. `paths` has the names
    /// of the parts.
    pub fn name_of(
        &self,
        net: &str,
        netlist: &cw_netlist::Netlist,
        paths: &std::collections::BTreeMap<String, String>,
    ) -> Option<String> {
        let is = |thing: &(String, Thing)| matches!(&thing.1, Thing::Net(name) if name == net);
        let sheet = self.things.iter().filter(|(key, all)| key.0.is_none() && all.iter().any(is));
        let mut names: Vec<&String> = sheet.map(|(key, _)| &key.1).collect();
        // The one it goes by first, then the shortest.
        names.sort_by_key(|name| (name.as_str() != net, name.len(), name.as_str()));
        if let Some(name) = names.first() {
            return Some(name.to_string());
        }
        let found = netlist.nets.iter().find(|one| one.name == net)?;
        found.pins.iter().find_map(|pin| {
            let symbol = netlist.symbols.iter().find(|symbol| symbol.uuid == pin.symbol)?;
            let part = crate::lower::symbol_reference(symbol)?;
            Some(format!("{}.{}", paths.get(&part)?, pin.number))
        })
    }

    /// What the references in each use of a circuit begin with.
    pub fn uses(&self, circuit: &Circuit) -> Vec<&str> {
        let inside = self.things.iter().filter(|(key, _)| key.0 == *circuit);
        let mut uses: Vec<&str> = inside.flat_map(|(_, all)| all).map(|one| one.0.as_str()).collect();
        uses.sort_unstable();
        uses.dedup();
        uses
    }

    /// Every net that a connection makes, with its place, in the order of the
    /// code.
    pub fn wires(&self) -> impl Iterator<Item = (&str, Span)> {
        self.wires.iter().map(|(span, net)| (net.as_str(), *span))
    }

    /// The nets a connection makes at a place between two of its members.
    pub fn wires_at(&self, file: u32, offset: usize) -> impl Iterator<Item = &str> {
        let on = move |span: &Span| span.file == file && span.start <= offset && offset <= span.end;
        // Of a group within a chain, the inner connection.
        let least = self.wires.iter().filter(|w| on(&w.0)).map(|w| w.0.len()).min();
        let here = self.wires.iter().filter(move |w| on(&w.0) && Some(w.0.len()) == least);
        here.map(|wire| wire.1.as_str())
    }
}

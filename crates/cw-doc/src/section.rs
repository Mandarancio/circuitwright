//! Parts of the circuit, to look at by themselves: what one file places, or
//! one use of a circuit.

use std::collections::{BTreeSet, HashMap};

use cw_core::schematic::Schematic;
use cw_lang::ast;
use cw_netlist::Netlist;

use crate::arrange::arrange;
use crate::elaborate::Elaborator;
use crate::layout::Layouts;
use crate::lower::{LowerError, draw, symbol_reference};

/// Which part of the circuit something is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subsheet {
    /// What a file places, by the file's number.
    File(u32),
    /// A circuit in use, by what the references in it begin with: `F1_`.
    Use(String),
}

/// A part of the circuit with a sheet of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub part: Subsheet,
    /// What to call it: `F1 (lowpass)`. Empty for a file.
    pub name: String,
    /// How deep it is: 0 for a file, 1 for a circuit used in that.
    pub depth: usize,
    /// The references of the parts in it, those in circuits included.
    pub parts: Vec<String>,
}

/// A part of the circuit, drawn.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub schematic: Schematic,
    /// Its nets, by the names they have in the whole circuit.
    pub netlist: Netlist,
    /// Whether its parts are where the code puts them.
    pub put: bool,
}

/// Draws only the `parts` of a circuit, by their references. A net that goes
/// on elsewhere ends in a label: its name, or else a pin that it goes to.
/// `whole` has the nets of the whole circuit.
pub fn draw_section(
    document: &ast::Document,
    section: &Subsheet,
    parts: &[String],
    whole: &Netlist,
) -> Result<Sheet, LowerError> {
    let mut circuit = Elaborator::new(document)?;
    let layout = Layouts::new(document, &mut circuit).of(Some(section));
    let wanted: BTreeSet<&str> = parts.iter().map(String::as_str).collect();
    let drawing = draw(&circuit, &layout, |part| wanted.contains(part.reference.as_str()));
    let (schematic, put) = arrange(drawing, &circuit.library);
    let mut netlist = cw_netlist::resolve(&schematic, &circuit.library);
    let names: HashMap<(String, &str), &str> = pins(whole)
        .flat_map(|(net, pins)| pins.into_iter().map(move |pin| (pin, whole.nets[net].name.as_str())))
        .collect();
    let called: Vec<Option<String>> = pins(&netlist)
        .map(|(_, pins)| pins.iter().find_map(|pin| names.get(pin)).map(|name| name.to_string()))
        .collect();
    for (net, name) in netlist.nets.iter_mut().zip(called) {
        net.name = name.unwrap_or_else(|| net.name.clone());
    }
    Ok(Sheet { schematic, netlist, put })
}

/// The pins of each net, by the reference of their part and their number.
fn pins(netlist: &Netlist) -> impl Iterator<Item = (usize, Vec<(String, &str)>)> {
    let symbols = netlist.symbols.iter();
    let references: HashMap<uuid::Uuid, String> =
        symbols.filter_map(|symbol| Some((symbol.uuid, symbol_reference(symbol)?))).collect();
    netlist.nets.iter().enumerate().map(move |(index, net)| {
        let known = net.pins.iter().filter_map(|pin| {
            Some((references.get(&pin.symbol)?.clone(), pin.number.as_str()))
        });
        (index, known.collect())
    })
}

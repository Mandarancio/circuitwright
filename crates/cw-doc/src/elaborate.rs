//! What a document means: its parts, its supplies and its nets.
//!
//! Every circuit instance and every module is a [`Scope`] of names. A name
//! is looked up in its own scope; circuits, parameters and modules also in
//! the scopes around the place they are written in. Supplies are known
//! everywhere, for a circuit to use `VCC` and `GND` without ports.
//!
//! A net is a set of joined nodes. Names, ports and pins are nodes, and
//! every `--` joins two.

use std::collections::HashMap;

use cw_lang::ast::{
    self, CircuitDef, Connect, ImportNames, Item, NetDecl, ParamValue, PartDef, PinDirection, Prop,
    Side, Term, ValueExpr,
};
use cw_kicad::sch::LibSymbol;
use cw_lang::diagnostic::Diagnostic;
use cw_lang::span::Span;
use cw_lang::units::{BaseUnit, Value};

use crate::meaning::{Circuit, Meanings, Thing};
use crate::lower::LowerError;
use crate::section::{Section, Subsheet};
use crate::models::{self, Kind, Library, Used};
use crate::{library, symbol};

/// Instances inside one another, and parameters set to parameters, deeper
/// than which something refers to itself.
const DEPTH: usize = 32;

/// A part to place.
#[derive(Debug)]
pub(crate) struct Part {
    /// Its reference: `R1`, or `U1_R1` for one inside `U1`.
    pub reference: String,
    /// The library symbol: `elec-seed:R`.
    pub symbol: String,
    pub value: Option<String>,
    pub props: Vec<(String, String)>,
    pub model: Option<Model>,
    /// Whether it is to be soldered on: not with `fitted=no`.
    pub fitted: bool,
    pub span: Span,
    /// The scope it is in.
    pub scope: usize,
}

/// How a part is simulated.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    /// `SUBCKT`, or a device such as `NPN`.
    pub device: String,
    pub name: String,
    /// The numbers of the part's pins with the model's connections they
    /// are, in the order SPICE wants them.
    pub pins: Vec<(String, String)>,
}

/// A supply or a ground to place.
#[derive(Debug)]
pub(crate) struct Rail {
    /// The name of its net.
    pub net: String,
    /// `None` for ground, and for a supply that does not say.
    pub volts: Option<f64>,
    pub ground: bool,
    pub span: Option<Span>,
    node: usize,
}

/// What a wire can end on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
    /// A pin of a part, by the part's index and the pin's number.
    Pin(usize, String),
    Rail(usize),
}

/// What is joined.
#[derive(Debug, Default)]
pub(crate) struct Net {
    pub ends: Vec<End>,
    /// The names to show, the best first; none for a net with a supply that
    /// nothing else names.
    pub names: Vec<String>,
}

/// The names of one circuit instance, one module or the sheet itself.
#[derive(Debug, Default)]
struct Scope<'a> {
    /// Before the names of what is in it: `U1_`.
    prefix: String,
    /// The circuit it is an instance of.
    circuit: Circuit,
    definition: Option<&'a CircuitDef>,
    /// The scope around the place this one's code is written in.
    around: Option<usize>,
    /// The scope it is used in, and the name it has there.
    placed: Option<(usize, &'a ast::Ident)>,
    circuits: HashMap<String, (&'a CircuitDef, usize)>,
    params: HashMap<String, (&'a ParamValue, usize)>,
    /// The kinds of part defined here.
    chips: HashMap<String, Chip>,
    /// The model files imported here: their paths and their numbers.
    libraries: Vec<(String, usize)>,
    modules: HashMap<String, usize>,
    parts: HashMap<String, usize>,
    instances: HashMap<String, usize>,
    aliases: HashMap<String, &'a ast::Ident>,
    /// Ports and nets.
    nodes: HashMap<String, usize>,
}

/// A kind of part the design defines.
#[derive(Debug, Clone)]
struct Chip {
    /// What the sheet calls it, for a part without a value.
    name: Option<String>,
    /// Its symbol's `lib_id`.
    symbol: String,
    footprint: Option<String>,
    model: Option<ast::ModelRef>,
    /// The scope it is defined in, whose models it can use.
    scope: Option<usize>,
}

/// What a name or a path stands for.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Named {
    Part(usize),
    Node(usize),
    Instance(usize),
}

/// The nodes a chain enters something by, and those it leaves it by.
struct Through {
    enter: Vec<usize>,
    leave: Vec<usize>,
}

/// A name used as a net, to tell typing errors from nets.
struct Use {
    name: String,
    node: usize,
    span: Span,
}

/// An input of an instance, to be told of when nothing is connected to it.
struct Input {
    prefix: String,
    port: String,
    node: usize,
    span: Span,
}

type Result<T> = std::result::Result<T, LowerError>;

fn fail<T>(span: Span, message: impl Into<String>) -> Result<T> {
    Err(LowerError { span, message: message.into() })
}

pub(crate) struct Elaborator<'a> {
    scopes: Vec<Scope<'a>>,
    /// The symbols of all parts there can be.
    pub library: Vec<LibSymbol>,
    /// The model files.
    libraries: Vec<Library>,
    pub models: Used,
    pub parts: Vec<Part>,
    pub rails: Vec<Rail>,
    /// The supplies by every name they have.
    rail_names: HashMap<String, usize>,
    /// Each node's parent in its net, itself for the net's root.
    joined: Vec<usize>,
    /// The name of a node, and whether it is one of the sheet's own.
    names: Vec<(usize, String, bool)>,
    ends: Vec<(usize, End)>,
    /// The nodes of the pins used, by the part's index and the number.
    pins: HashMap<(usize, String), usize>,
    /// What is yet to be connected, once everything is placed: the values
    /// given to instances' ports, and the scopes' own connections.
    given: Vec<(&'a Prop, usize, usize)>,
    contents: Vec<(&'a [Item], usize)>,
    uses: Vec<Use>,
    /// The parts a chain ran through, or ended on, without naming a pin.
    entered: Vec<(usize, Span)>,
    inputs: Vec<Input>,
    /// What is between two members of a chain, and the node they meet in.
    wires: Vec<(Span, usize)>,
    /// The nets that the code says are of an interface.
    interfaces: Vec<(ast::Ident, ast::Ident, usize)>,
    pub warnings: Vec<Diagnostic>,
}

/// The sheet's own scope.
const SHEET: usize = 0;

impl<'a> Elaborator<'a> {
    pub fn new(document: &'a ast::Document) -> Result<Self> {
        let mut this = Self {
            scopes: vec![Scope::default()],
            library: library().to_vec(),
            libraries: Vec::new(),
            models: Used::default(),
            parts: Vec::new(),
            rails: Vec::new(),
            rail_names: HashMap::new(),
            joined: Vec::new(),
            names: Vec::new(),
            ends: Vec::new(),
            pins: HashMap::new(),
            given: Vec::new(),
            contents: Vec::new(),
            uses: Vec::new(),
            entered: Vec::new(),
            inputs: Vec::new(),
            wires: Vec::new(),
            interfaces: Vec::new(),
            warnings: Vec::new(),
        };
        this.define(&document.items, SHEET)?;
        this.place(&document.items, SHEET, 0)?;
        for (given, inner, scope) in std::mem::take(&mut this.given) {
            this.give(given, inner, scope)?;
        }
        for (items, scope) in std::mem::take(&mut this.contents) {
            for item in items {
                match item {
                    Item::NetDecl(decl) => this.net_decl(decl, scope)?,
                    Item::Connect(connect) => this.connect(connect, scope)?,
                    Item::Interface(interface) => this.interface(interface, scope)?,
                    _ => {}
                }
            }
        }
        for part in 0..this.parts.len() {
            this.join_stacked(part);
        }
        this.check();
        Ok(this)
    }

    // ------------------------------------------------------------ scopes

    /// Places the parts of a scope, those of its instances included.
    fn place(&mut self, items: &'a [Item], scope: usize, depth: usize) -> Result<()> {
        self.contents.push((items, scope));
        for item in items {
            if let Item::Assign(assign) = item {
                self.assign(assign, items, scope, depth)?;
            }
        }
        Ok(())
    }

    /// The circuits, parameters and modules of a scope.
    fn define(&mut self, items: &'a [Item], scope: usize) -> Result<()> {
        for item in items {
            match item {
                Item::Circuit(circuit) => {
                    self.is_new(&circuit.name, scope)?;
                    let name = circuit.name.name.clone();
                    self.scopes[scope].circuits.insert(name, (circuit, scope));
                }
                Item::Part(part) => {
                    self.is_new(&part.name, scope)?;
                    let chip = self.chip(part, scope)?;
                    self.scopes[scope].chips.insert(part.name.name.clone(), chip);
                }
                Item::Models(file) => {
                    let library = Library::parse(&file.text);
                    if library.models.is_empty() {
                        let message = format!("there is no SPICE model in {}", file.path);
                        self.warnings.push(Diagnostic::warning(file.span, message));
                    }
                    for other in &library.includes {
                        let message = format!(
                            "{} includes {other}, which is not read by itself: import it too",
                            file.path
                        );
                        self.warnings.push(Diagnostic::warning(file.span, message));
                    }
                    let number = self.libraries.len();
                    self.libraries.push(library);
                    self.scopes[scope].libraries.push((file.path.clone(), number));
                }
                Item::Param(param) => {
                    self.is_new(&param.name, scope)?;
                    let name = param.name.name.clone();
                    self.scopes[scope].params.insert(name, (&param.value, scope));
                }
                Item::Module(module) => {
                    let inner = self.scopes.len();
                    self.scopes.push(Scope::default());
                    self.define(&module.items, inner)?;
                    match &module.names {
                        ImportNames::As(name) => {
                            self.is_new(name, scope)?;
                            self.scopes[scope].modules.insert(name.name.clone(), inner);
                        }
                        ImportNames::Only(names) => {
                            for name in names {
                                self.is_new(name, scope)?;
                                self.take_out(name, inner, scope)?;
                            }
                        }
                        ImportNames::All => {}
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Draws a kind of part.
    fn chip(&mut self, part: &PartDef, scope: usize) -> Result<Chip> {
        if let Some((id, span)) = &part.symbol {
            if let Some(pin) = part.pins.first() {
                return fail(pin.span, "the symbol has its own pins: leave these out");
            }
            let chip = self.library_chip(id, *span)?;
            return Ok(Chip {
                name: Some(part.name.name.clone()),
                footprint: part.footprint.clone().or(chip.footprint),
                model: part.model.clone(),
                scope: Some(scope),
                ..chip
            });
        }
        if part.pins.is_empty() {
            return fail(part.name.span, format!("the part `{}` has no pins", part.name.name));
        }
        for (index, pin) in part.pins.iter().enumerate() {
            if part.pins[..index].iter().any(|other| other.number == pin.number) {
                return fail(pin.span, format!("there is already a pin `{}`", pin.number));
            }
        }
        // Pins without a side go down the left and up the right.
        let open = part.pins.iter().filter(|pin| pin.side.is_none()).count();
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut rest = Vec::new();
        for pin in &part.pins {
            let name = pin.name.clone().unwrap_or_else(|| "~".into());
            let drawn = |side| (pin.number.clone(), name.clone(), side);
            match pin.side {
                Some(side) => rest.push(drawn(side)),
                None if left.len() < open.div_ceil(2) => left.push(drawn(Side::Left)),
                None => right.push(drawn(Side::Right)),
            }
        }
        right.reverse();
        let pins: Vec<symbol::Pin> = left.into_iter().chain(right).chain(rest).collect();
        // Files may each have a part of this name.
        let name = &part.name.name;
        let mut symbol = symbol::boxed(&format!("elec-part:{name}"), &pins);
        let mut count = 1;
        while let Some(other) = self.library.iter().find(|other| other.lib_id == symbol.lib_id) {
            if *other == symbol {
                break;
            }
            count += 1;
            symbol.lib_id = format!("elec-part:{name}_{count}");
        }
        let chip = Chip {
            name: Some(name.clone()),
            symbol: symbol.lib_id.clone(),
            footprint: part.footprint.clone(),
            model: part.model.clone(),
            scope: Some(scope),
        };
        self.with_symbol(symbol);
        Ok(chip)
    }

    /// A part as a library has it: `Timer:NE555P`.
    fn library_chip(&mut self, id: &str, span: Span) -> Result<Chip> {
        let found = cw_kicad::installed::symbol(id)
            .map_err(|why| LowerError { span, message: why })?;
        if found.info.power || found.symbol.pins.is_empty() {
            let message = match found.info.power {
                true => "is the sign of a supply, which is written `VCC = 5V`",
                false => "has no pins to connect",
            };
            return fail(span, format!("`{id}` {message}"));
        }
        let mut symbol = found.symbol;
        if !cw_kicad::installed::on_grid(&symbol) {
            symbol = symbol::redrawn(&symbol);
        }
        self.with_symbol(symbol);
        Ok(Chip {
            name: id.split_once(':').map(|(_, name)| name.to_string()),
            symbol: id.to_string(),
            footprint: Some(found.info.footprint).filter(|footprint| footprint.contains(':')),
            model: None,
            scope: None,
        })
    }

    fn with_symbol(&mut self, symbol: LibSymbol) {
        if !self.library.iter().any(|other| other.lib_id == symbol.lib_id) {
            self.library.push(symbol);
        }
    }

    /// `import name from …`
    fn take_out(&mut self, name: &ast::Ident, module: usize, scope: usize) -> Result<()> {
        let from = &self.scopes[module];
        if let Some(circuit) = from.circuits.get(&name.name).copied() {
            self.scopes[scope].circuits.insert(name.name.clone(), circuit);
        } else if let Some(param) = from.params.get(&name.name).copied() {
            self.scopes[scope].params.insert(name.name.clone(), param);
        } else if let Some(chip) = from.chips.get(&name.name).cloned() {
            self.scopes[scope].chips.insert(name.name.clone(), chip);
        } else {
            let known: Vec<String> = from.gives().cloned().collect();
            let hint = did_you_mean(&name.name, known);
            return fail(name.span, format!("the file has no circuit, part or param `{}`{hint}", name.name));
        }
        Ok(())
    }

    /// Refuses a name its scope already has.
    fn is_new(&self, name: &ast::Ident, scope: usize) -> Result<()> {
        let names = &self.scopes[scope];
        let key = name.name.as_str();
        let taken = names.circuits.contains_key(key)
            || names.params.contains_key(key)
            || names.chips.contains_key(key)
            || names.modules.contains_key(key)
            || names.parts.contains_key(key)
            || names.instances.contains_key(key)
            || names.aliases.contains_key(key);
        match taken {
            true => fail(name.span, format!("`{key}` is already the name of something else")),
            false => Ok(()),
        }
    }

    /// Looks `path` up in `scope` and the scopes around it: `find` gets the
    /// scope and the last step of the path.
    fn look_up<T>(
        &self,
        path: &str,
        scope: usize,
        find: impl Fn(&Scope<'a>, &str) -> Option<T>,
    ) -> Option<T> {
        let (modules, name) = path.rsplit_once('.').unwrap_or(("", path));
        let mut at = Some(scope);
        while let Some(index) = at {
            let inner = modules.split('.').filter(|step| !step.is_empty()).try_fold(
                index,
                |scope, step| self.scopes[scope].modules.get(step).copied(),
            );
            if let Some(found) = inner.and_then(|inner| find(&self.scopes[inner], name)) {
                return Some(found);
            }
            at = self.scopes[index].around;
        }
        None
    }

    fn circuit(&self, path: &str, scope: usize) -> Option<(&'a CircuitDef, usize)> {
        self.look_up(path, scope, |scope, name| scope.circuits.get(name).copied())
    }

    fn param(&self, path: &str, scope: usize) -> Option<(&'a ParamValue, usize)> {
        self.look_up(path, scope, |scope, name| scope.params.get(name).copied())
    }

    fn chip_named(&self, path: &str, scope: usize) -> Option<Chip> {
        self.look_up(path, scope, |scope, name| scope.chips.get(name).cloned())
    }

    /// A value with the parameter it names put in its place.
    fn value(&self, value: &'a ParamValue, scope: usize, span: Span) -> Result<&'a ParamValue> {
        let (mut value, mut scope) = (value, scope);
        for _ in 0..DEPTH {
            let ParamValue::Word(word) = value else { return Ok(value) };
            let Some(param) = self.param(word, scope) else { return Ok(value) };
            (value, scope) = param;
        }
        fail(span, "this parameter is set to itself")
    }

    /// The circuits, parts and parameters that can be used in `scope`, as paths.
    fn known(&self, scope: usize) -> Vec<String> {
        let mut known = Vec::new();
        let mut at = Some(scope);
        while let Some(index) = at {
            let here = &self.scopes[index];
            known.extend(here.gives().cloned());
            for (module, inner) in &here.modules {
                let names = self.scopes[*inner].gives();
                known.extend(names.map(|name| format!("{module}.{name}")));
            }
            at = here.around;
        }
        known
    }

    // ------------------------------------------------------- assignments

    fn assign(
        &mut self,
        assign: &'a ast::Assign,
        items: &'a [Item],
        scope: usize,
        depth: usize,
    ) -> Result<()> {
        let name = &assign.name;
        match &assign.value {
            ValueExpr::Value { value, props, .. } => self.told_by_value(assign, value, props, scope),
            ValueExpr::Part { kind, value, label, props, .. } => {
                if ["supply", "rail"].contains(&kind.name.as_str()) {
                    let label = label.as_ref().map(|label| self.value(label, scope, kind.span));
                    let volts = match (value, label.transpose()?) {
                        (Some(value), _) | (None, Some(ParamValue::Num(value))) => value,
                        _ => return fail(kind.span, format!("say its voltage: `{} = 5V`", name.name)),
                    };
                    return self.supply(name, &name.name, Some(volts), assign.span, scope);
                }
                let chip = match kind.name.contains(':') {
                    true => Some(self.library_chip(&kind.name, kind.span)?),
                    false => self.chip_named(&kind.name, scope),
                };
                let seeded = || Some(Chip::seeded(symbol_of(&kind.name)?));
                let Some(mut chip) = chip.or_else(seeded) else {
                    return self.unknown_kind(kind, scope);
                };
                let value = match (value, label) {
                    (Some(value), _) => Some(PartValue::Number(value)),
                    (None, Some(label)) => {
                        Some(PartValue::of(self.value(label, scope, kind.span)?))
                    }
                    (None, None) => None,
                };
                // `connector 4` is told by how many pins it has.
                if let (CONNECTOR, Some(PartValue::Number(pins))) = (chip.symbol.as_str(), &value) {
                    let count = pins.scaled();
                    if pins.base.is_some() || count.fract() != 0.0 || !(1.0..=200.0).contains(&count) {
                        let message = "say how many pins the connector has, as in `connector 4`";
                        return fail(kind.span, message);
                    }
                    if count != 2.0 {
                        chip.symbol = format!("elec-seed:Conn_01x{count:02}");
                        self.with_symbol(symbol::connector(&chip.symbol, count as usize));
                    }
                    return self.part(assign, chip, None, props, scope);
                }
                self.part(assign, chip, value, props, scope)
            }
            ValueExpr::Call { name: call, args, .. } => match call.name.as_str() {
                "gnd" | "ground" => self.ground_named(name, assign.span, scope),
                "rail" | "supply" => {
                    let net = args.iter().find_map(|arg| match arg {
                        ParamValue::Str(net) => Some(net.as_str()),
                        _ => None,
                    });
                    let volts = args.iter().find_map(|arg| match arg {
                        ParamValue::Num(volts) => Some(volts),
                        _ => None,
                    });
                    self.supply(name, net.unwrap_or(&name.name), volts, assign.span, scope)
                }
                _ => self.unknown_kind(call, scope),
            },
            ValueExpr::Instance { circuit, args, .. } => {
                self.instance(name, circuit, args, scope, depth)
            }
            ValueExpr::Ref { name: target, .. } => {
                if self.circuit(&target.name, scope).is_some() {
                    return self.instance(name, target, &[], scope, depth);
                }
                if let Some((value, inside)) = self.param(&target.name, scope) {
                    let value = self.value(value, inside, target.span)?;
                    return self.told_by_value(assign, value, &[], scope);
                }
                if ["gnd", "ground", "GND"].contains(&target.name.as_str()) {
                    return self.ground_named(name, assign.span, scope);
                }
                if ["supply", "rail"].contains(&target.name.as_str()) {
                    return fail(target.span, format!("say its voltage: `{} = 5V`", name.name));
                }
                if let Some(chip) = self.chip_named(&target.name, scope) {
                    return self.part(assign, chip, None, &[], scope);
                }
                if let Some(symbol) = symbol_of(&target.name)
                    && !assigned(items, &target.name)
                {
                    return self.part(assign, Chip::seeded(symbol), None, &[], scope);
                }
                self.alias(name, target, items, scope)
            }
        }
    }

    /// Another name for something: `out = N1`.
    fn alias(
        &mut self,
        name: &'a ast::Ident,
        target: &'a ast::Ident,
        items: &'a [Item],
        scope: usize,
    ) -> Result<()> {
        let first = target.name.split('.').next().unwrap_or_default();
        // The rest of a path is looked at once the alias is used.
        let known = assigned(items, first)
            || used_as_net(items, first)
            || self.scopes[scope].nodes.contains_key(first)
            || self.rail_names.contains_key(first);
        if !known || name.name == target.name {
            return self.unknown_kind(target, scope);
        }
        self.is_new(name, scope)?;
        self.scopes[scope].aliases.insert(name.name.clone(), target);
        Ok(())
    }

    /// `R1 = 10k`: a voltage is a supply; any other unit, or else the name,
    /// tells the kind of part.
    fn told_by_value(
        &mut self,
        assign: &'a ast::Assign,
        value: &'a ParamValue,
        props: &'a [Prop],
        scope: usize,
    ) -> Result<()> {
        let name = &assign.name;
        let ParamValue::Num(number) = value else {
            let (ParamValue::Str(text) | ParamValue::Word(text)) = value else { unreachable!() };
            let example = format!("`{} = led {text}`", name.name);
            return fail(assign.value.span(), format!("say what kind of part this is, as in {example}"));
        };
        let numbered = name.name.strip_prefix(['R', 'C', 'L']);
        let by_name = match numbered.is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())) {
            true => symbol_of(&name.name[..1]),
            false => None,
        };
        let symbol = match (number.base, by_name) {
            (Some(BaseUnit::Volt), None) => {
                return self.supply(name, &name.name, Some(number), assign.span, scope);
            }
            (_, Some(symbol)) => symbol,
            (Some(BaseUnit::Ohm), _) => "elec-seed:R".into(),
            (Some(BaseUnit::Farad), _) => "elec-seed:C".into(),
            (Some(BaseUnit::Henry), _) => "elec-seed:L".into(),
            _ => {
                let (name, text) = (&name.name, &number.text);
                let message = format!("say what `{name}` is, as in `{name} = resistor {text}`");
                return fail(assign.value.span(), message);
            }
        };
        let chip = Chip::seeded(symbol);
        self.part(assign, chip, Some(PartValue::Number(number)), props, scope)
    }

    fn part(
        &mut self,
        assign: &'a ast::Assign,
        chip: Chip,
        value: Option<PartValue<'a>>,
        props: &'a [Prop],
        scope: usize,
    ) -> Result<()> {
        let name = &assign.name;
        self.is_new(name, scope)?;
        let measured = match chip.symbol.as_str() {
            "elec-seed:R" | "elec-seed:R_Potentiometer" => Some(("resistance", "10k", BaseUnit::Ohm)),
            "elec-seed:C" => Some(("capacitance", "100nF", BaseUnit::Farad)),
            "elec-seed:L" => Some(("inductance", "10uH", BaseUnit::Henry)),
            _ => None,
        };
        if let (Some((quantity, example, unit)), Some(value)) = (measured, &value) {
            let right = match value {
                PartValue::Number(value) => value.base.is_none_or(|base| base == unit),
                PartValue::Text(text) => text.is_empty(),
            };
            if !right {
                let text = value.text();
                let hint = did_you_mean(text, self.known(scope));
                let message = match hint.is_empty() {
                    true => format!("`{text}` is not the {quantity} of `{}`, as `{example}` is", name.name),
                    false => format!("`{text}` is not a param{hint}"),
                };
                return fail(assign.value.span(), message);
            }
        }
        let mut fields = Vec::new();
        let mut given = None;
        let mut fitted = true;
        for prop in props {
            let value = plain(self.value(&prop.value, scope, prop.span)?);
            if prop.name.name == "model" {
                given = Some(value);
            } else if prop.name.name == "fitted" {
                match value.as_str() {
                    "no" => fitted = false,
                    "yes" => {}
                    _ => return fail(prop.span, format!("a part is `fitted=no` or `fitted=yes`, not `{value}`")),
                }
            } else if prop.name.name != "ref" {
                fields.push((prop.name.name.clone(), value));
            } else if value != name.name {
                let message = format!("a part is called by its name, here `{}`", name.name);
                self.warnings.push(Diagnostic::warning(prop.span, message));
            }
        }
        let text = value.as_ref().map(PartValue::text);
        let model = self.model(&chip, text, given.as_deref(), scope, assign.span);
        if let Some(footprint) = chip.footprint
            && !fields.iter().any(|field| field.0 == "pkg")
        {
            fields.push(("pkg".into(), footprint));
        }
        let reference = format!("{}{}", self.scopes[scope].prefix, name.name);
        if self.parts.iter().any(|part| part.reference == reference) {
            return fail(name.span, format!("there is already a part `{reference}`"));
        }
        self.scopes[scope].parts.insert(name.name.clone(), self.parts.len());
        self.parts.push(Part {
            reference,
            symbol: chip.symbol,
            value: value
                .map(|value| value.text().to_string())
                .filter(|text| !text.is_empty())
                .or(chip.name),
            props: fields,
            model,
            fitted,
            span: assign.span,
            scope,
        });
        Ok(())
    }

    /// Library symbols put pins that belong together, such as several `GND`,
    /// at one point of the sheet: to use one of them is to use them all.
    fn join_stacked(&mut self, part: usize) {
        let id = &self.parts[part].symbol;
        let Some(lib) = self.library.iter().find(|lib| lib.lib_id == *id) else { return };
        for stack in symbol::stacks(lib) {
            if !stack.iter().any(|pin| self.pins.contains_key(&(part, pin.clone()))) {
                continue;
            }
            let first = self.pin(part, &stack[0]);
            for other in &stack[1..] {
                let other = self.pin(part, other);
                self.join(first, other);
            }
        }
    }

    // ------------------------------------------------------------ models

    /// The model files a part can use, the nearest first: those around the
    /// definition of its kind, those around itself, then the sheet's.
    fn libraries_for(&self, chip: &Chip, scope: usize) -> Vec<(String, usize)> {
        let mut found: Vec<(String, usize)> = Vec::new();
        for start in [chip.scope, Some(scope), Some(SHEET)] {
            let mut at = start;
            while let Some(index) = at {
                for library in &self.scopes[index].libraries {
                    if !found.contains(library) {
                        found.push(library.clone());
                    }
                }
                at = self.scopes[index].around;
            }
        }
        found
    }

    /// The model of a part: the one it is `given`, else the one its value
    /// names, else the one its kind states or is called like. One that is
    /// wanted but does not fit is a warning: the rest of the design stands.
    fn model(
        &mut self,
        chip: &Chip,
        value: Option<&str>,
        given: Option<&str>,
        scope: usize,
        span: Span,
    ) -> Option<Model> {
        let libraries = self.libraries_for(chip, scope);
        let find = |name: &str| {
            let there = |library: &&(String, usize)| self.libraries[library.1].find(name).is_some();
            libraries.iter().find(there).map(|library| (library.1, name.to_string()))
        };
        let stated = chip.model.as_ref();
        // A resistor's value is no name.
        let passive = ["elec-seed:R", "elec-seed:C", "elec-seed:L"].contains(&chip.symbol.as_str());
        let by_value = value.filter(|_| !passive).and_then(find);
        let found = if let Some(name) = given {
            find(name).ok_or_else(|| (span, self.no_model(name, &libraries)))
        } else if let Some(found) = by_value {
            Ok(found)
        } else if let Some(stated) = stated {
            let own = || {
                let file = stated.file.as_ref()?;
                libraries.iter().find(|library| library.0 == *file)
            };
            match (&stated.name, own()) {
                (Some(name), Some(file)) if self.libraries[file.1].find(name).is_some() => {
                    Ok((file.1, name.clone()))
                }
                (Some(name), _) => find(name).ok_or_else(|| self.no_model(name, &libraries)),
                (None, Some(file)) => {
                    let library = &self.libraries[file.1];
                    let named = chip.name.as_deref().and_then(|name| library.find(name));
                    match (named, library.models.as_slice()) {
                        (Some(model), _) | (None, [model]) => Ok((file.1, model.name.clone())),
                        // That there is none has been told.
                        (None, []) => return None,
                        (None, several) => {
                            let names = several.iter().take(8).map(|model| model.name.as_str());
                            let names = names.collect::<Vec<_>>().join(", ");
                            Err(format!("say which model of {} it is: {names}", file.0))
                        }
                    }
                }
                (None, None) => return None,
            }
            .map_err(|message| (stated.span, message))
        } else {
            Ok(chip.name.as_deref().and_then(find)?)
        };
        let fitted = found.and_then(|(library, name)| {
            let model = self.fit(chip, library, &name);
            // About the statement in the part's definition, if there is one.
            let at = stated.map_or(span, |stated| stated.span);
            model.map(|model| (library, model)).map_err(|message| (at, message))
        });
        match fitted {
            Ok((library, model)) => {
                for name in self.models.take(&model.name, library, &self.libraries) {
                    let message = format!("there are two models `{name}`: the first is used for all");
                    self.warn_once(span, message);
                }
                Some(model)
            }
            Err((span, message)) => {
                self.warn_once(span, message);
                None
            }
        }
    }

    fn warn_once(&mut self, span: Span, message: String) {
        // Ten parts of one kind have one problem.
        if self.warnings.iter().all(|warning| warning.message != message) {
            self.warnings.push(Diagnostic::warning(span, message));
        }
    }

    fn no_model(&self, name: &str, libraries: &[(String, usize)]) -> String {
        let models = libraries.iter().flat_map(|library| &self.libraries[library.1].models);
        let hint = did_you_mean(name, models.map(|model| model.name.clone()).collect());
        format!("there is no model `{name}` in the files imported{hint}")
    }

    /// Puts the pins of a part to the connections of a model.
    fn fit(&self, chip: &Chip, library: usize, name: &str) -> std::result::Result<Model, String> {
        let model = self.libraries[library].find(name).expect("it was found there");
        let name = &model.name;
        let symbol = self.library.iter().find(|symbol| symbol.lib_id == chip.symbol);
        let symbol_pins = symbol.iter().flat_map(|symbol| &symbol.pins);
        let pins: Vec<(String, String)> =
            symbol_pins.map(|pin| (pin.number.clone(), pin.name.clone())).collect();
        let (device, mut connections) = match &model.kind {
            Kind::Circuit(connections) => ("SUBCKT".to_string(), connections.clone()),
            Kind::Device(device) => match models::device_connections(device) {
                Some(names) => (device.clone(), names.iter().map(|n| n.to_string()).collect()),
                None => return Err(format!("the model `{name}` is a {device}, which is no part")),
            },
        };
        let told = chip.model.as_ref().map(|model| model.pins.as_slice()).unwrap_or_default();
        let count = connections.len();
        let found = if !told.is_empty() {
            // The bulk of a transistor may be a pin too.
            if told.len() == 4 && ["NMOS", "PMOS"].contains(&device.as_str()) {
                connections.push("B".into());
            }
            if told.len() != connections.len() {
                let names = connections.join(", ");
                let (given, name) = (told.len(), &model.name);
                return Err(format!(
                    "the model `{name}` has {count} connections ({names}), but {given} pins are given"
                ));
            }
            let mut found = Vec::new();
            for wanted in told {
                let pin = pins
                    .iter()
                    .find(|pin| pin.0.eq_ignore_ascii_case(wanted))
                    .or_else(|| pins.iter().find(|pin| pin.1.eq_ignore_ascii_case(wanted)));
                match pin {
                    Some(pin) => found.push(pin.0.clone()),
                    None => return Err(format!("the part has no pin `{wanted}` for its model")),
                }
            }
            Some(found)
        } else {
            // A diode or a transistor of the language's own is wired as
            // SPICE does it, whatever the model calls its connections.
            let usual = match chip.symbol.as_str() {
                "elec-seed:LED" | "elec-seed:D" | "elec-seed:D_Schottky" if count == 2 => Some(["2", "1"].as_slice()),
                "elec-seed:Q_NPN" if count == 3 => Some(["1", "2", "3"].as_slice()),
                _ => None,
            };
            let usual = || usual.map(|pins| pins.iter().map(|pin| pin.to_string()).collect());
            models::matched(&connections, &pins).or_else(usual)
        };
        let Some(found) = found else {
            let names = connections.join(", ");
            return Err(format!(
                "the model `{name}` has the connections {names}: say which pins they are, \
                 as in `model {name} (1, 2, …)`"
            ));
        };
        let pins = found.into_iter().zip(connections).collect();
        Ok(Model { device, name: name.clone(), pins })
    }

    fn unknown_kind(&self, kind: &ast::Ident, scope: usize) -> Result<()> {
        let mut known = self.known(scope);
        known.extend(KINDS.iter().map(|kind| kind.0.to_string()));
        known.extend(["supply", "ground"].map(String::from));
        let hint = did_you_mean(&kind.name, known);
        fail(kind.span, format!("unknown part kind `{}`{hint}", kind.name))
    }

    // ---------------------------------------------------------- supplies

    fn supply(
        &mut self,
        name: &'a ast::Ident,
        net: &str,
        volts: Option<&Value>,
        span: Span,
        scope: usize,
    ) -> Result<()> {
        if let Some(unit) = volts.and_then(|volts| volts.base).filter(|unit| *unit != BaseUnit::Volt) {
            return fail(name.span, format!("a supply is told in volts, not in {unit:?}s"));
        }
        self.is_new(name, scope)?;
        let volts = volts.map(Value::scaled);
        if let Some(rail) = self.rail_names.get(&name.name).or_else(|| self.rail_names.get(net)) {
            // The files of a project may each state the supplies they use.
            let known = &self.rails[*rail];
            if known.ground || known.volts != volts || known.net != net {
                return fail(name.span, format!("there is already another supply `{}`", known.net));
            }
            return Ok(());
        }
        let node = self.node();
        let index = self.rails.len();
        self.rail_names.insert(name.name.clone(), index);
        self.rail_names.insert(net.to_string(), index);
        self.ends.push((node, End::Rail(index)));
        self.rails.push(Rail { net: net.to_string(), volts, ground: false, span: Some(span), node });
        Ok(())
    }

    /// The ground, which is there once something uses it.
    fn ground(&mut self) -> usize {
        if let Some(rail) = self.rail_names.get("GND") {
            return *rail;
        }
        let node = self.node();
        let index = self.rails.len();
        self.rail_names.insert("GND".into(), index);
        self.ends.push((node, End::Rail(index)));
        self.rails.push(Rail { net: "GND".into(), volts: None, ground: true, span: None, node });
        index
    }

    fn ground_named(&mut self, name: &'a ast::Ident, span: Span, scope: usize) -> Result<()> {
        self.is_new(name, scope)?;
        let ground = self.ground();
        if self.rail_names.get(&name.name).is_some_and(|rail| *rail != ground) {
            return fail(name.span, format!("there is already a supply `{}`", name.name));
        }
        self.rails[ground].span.get_or_insert(span);
        self.rail_names.insert(name.name.clone(), ground);
        Ok(())
    }

    // --------------------------------------------------------- instances

    /// Places a circuit's parts in a scope of their own.
    fn instance(
        &mut self,
        name: &'a ast::Ident,
        circuit: &ast::Ident,
        given: &'a [Prop],
        scope: usize,
        depth: usize,
    ) -> Result<()> {
        self.is_new(name, scope)?;
        let Some((definition, written_in)) = self.circuit(&circuit.name, scope) else {
            let mut known = self.known(scope);
            known.retain(|name| self.circuit(name, scope).is_some());
            let hint = did_you_mean(&circuit.name, known);
            return fail(circuit.span, format!("unknown circuit `{}`{hint}", circuit.name));
        };
        if depth >= DEPTH {
            return fail(circuit.span, format!("the circuit `{}` contains itself", circuit.name));
        }
        let prefix = format!("{}{}_", self.scopes[scope].prefix, name.name);
        let inner = self.scopes.len();
        self.scopes.push(Scope {
            prefix: prefix.clone(),
            circuit: Some((definition.name.span.file, definition.name.name.clone())),
            definition: Some(definition),
            around: Some(written_in),
            placed: Some((scope, name)),
            ..Scope::default()
        });
        self.scopes[scope].instances.insert(name.name.clone(), inner);
        for pin in &definition.pins {
            let port = pin.name.name.clone();
            let node = self.net(&port, inner);
            if pin.direction == PinDirection::Input {
                self.inputs.push(Input { prefix: prefix.clone(), port, node, span: name.span });
            }
        }
        self.define(&definition.body, inner)?;
        // A given parameter takes the place of its default, for the parts
        // that use it; a port is connected later.
        for prop in given {
            let key = &prop.name.name;
            if definition.pins.iter().any(|pin| pin.name.name == *key) {
                self.given.push((prop, inner, scope));
            } else if self.scopes[inner].params.contains_key(key) {
                self.scopes[inner].params.insert(key.clone(), (&prop.value, scope));
            } else {
                let ports = definition.pins.iter().map(|pin| pin.name.name.clone());
                let known = ports.chain(self.scopes[inner].params.keys().cloned()).collect();
                let hint = did_you_mean(key, known);
                let message = format!("`{}` has no port or param `{key}`{hint}", circuit.name);
                return fail(prop.name.span, message);
            }
        }
        self.place(&definition.body, inner, depth + 1)
    }

    /// `in = VCC`: connects a port to something outside.
    fn give(&mut self, given: &'a Prop, inner: usize, scope: usize) -> Result<()> {
        let port = self.net(&given.name.name, inner);
        let ParamValue::Word(path) = &given.value else {
            let message = format!("`{}` is a port: connect it to a net", given.name.name);
            return fail(given.span, message);
        };
        let node = self.single(path, scope, given.span)?;
        self.join(port, node);
        self.no_short(given.span)
    }

    // ------------------------------------------------------------- nodes

    fn node(&mut self) -> usize {
        self.joined.push(self.joined.len());
        self.joined.len() - 1
    }

    fn root(&self, mut node: usize) -> usize {
        while self.joined[node] != node {
            node = self.joined[node];
        }
        node
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.joined[a.max(b)] = a.min(b);
    }

    /// The node of the net or port `name` of a scope.
    fn net(&mut self, name: &str, scope: usize) -> usize {
        if let Some(node) = self.scopes[scope].nodes.get(name) {
            return *node;
        }
        let node = self.node();
        self.scopes[scope].nodes.insert(name.to_string(), node);
        let shown = format!("{}{name}", self.scopes[scope].prefix);
        self.names.push((node, shown, scope == SHEET));
        node
    }

    /// The node of a pin, by the pin's number.
    fn pin(&mut self, part: usize, number: &str) -> usize {
        let key = (part, number.to_string());
        if let Some(node) = self.pins.get(&key) {
            return *node;
        }
        let node = self.node();
        self.pins.insert(key, node);
        self.ends.push((node, End::Pin(part, number.to_string())));
        node
    }

    /// What `path` stands for in `scope`. A lone name that is nothing else
    /// is a net, new or not.
    fn find(&mut self, path: &str, scope: usize, span: Span) -> Result<Named> {
        self.find_at(path, scope, span, 0)
    }

    fn find_at(&mut self, path: &str, scope: usize, span: Span, depth: usize) -> Result<Named> {
        let (first, mut rest) = split(path);
        let here = &self.scopes[scope];
        let mut found = if let Some(target) = here.aliases.get(first).copied() {
            if depth >= DEPTH {
                return fail(span, format!("`{first}` is another name for itself"));
            }
            self.find_at(&target.name, scope, target.span, depth + 1)?
        } else if let Some(named) = here.own(first) {
            named
        } else if ["GND", "gnd"].contains(&first) && !self.rail_names.contains_key(first) {
            let ground = self.ground();
            Named::Node(self.rails[ground].node)
        } else if let Some(rail) = self.rail_names.get(first) {
            Named::Node(self.rails[*rail].node)
        } else if rest.is_none() {
            Named::Node(self.net(first, scope))
        } else {
            let known = here.parts.keys().chain(here.instances.keys()).cloned().collect();
            // Only the name, where the span is the path's own.
            let own = span.len() == path.len();
            let end = if own { span.start + first.len() } else { span.end };
            let message = format!("unknown name `{first}`{}", did_you_mean(first, known));
            return fail(Span { end, ..span }, message);
        };
        let mut owner = first.to_string();
        while let Some(path) = rest {
            let step;
            (step, rest) = split(path);
            found = match found {
                Named::Part(part) => Named::Node(self.pin_named(part, &owner, step, span)?),
                Named::Instance(inner) => {
                    let Some(named) = self.scopes[inner].own(step) else {
                        let inside = &self.scopes[inner];
                        let known = [
                            inside.nodes.keys().collect::<Vec<_>>(),
                            inside.parts.keys().collect(),
                            inside.instances.keys().collect(),
                        ];
                        let known = known.into_iter().flatten().cloned().collect();
                        let hint = did_you_mean(step, known);
                        return fail(span, format!("`{owner}` has no port or part `{step}`{hint}"));
                    };
                    named
                }
                Named::Node(_) => return fail(span, format!("`{owner}` is a net: it has no `{step}`")),
            };
            owner = format!("{owner}.{step}");
        }
        Ok(found)
    }

    /// The node of the pin called `name`: `1`, `pin1`, `B` or `base`.
    fn pin_named(&mut self, part: usize, owner: &str, name: &str, span: Span) -> Result<usize> {
        let pins = self.pins_of(part);
        let found: Vec<&String> =
            pin_called(&pins, name).into_iter().map(|pin| &pins[pin].0).collect();
        let Some((first, others)) = found.split_first() else {
            let message = format!("`{owner}` has no pin `{name}`, only {}", pin_list(owner, &pins));
            return fail(span, message);
        };
        // A chip has several pins `GND`, which belong together.
        let node = self.pin(part, first);
        for other in others {
            let other = self.pin(part, other);
            self.join(node, other);
        }
        Ok(node)
    }

    /// The one node of something that is not to be run through.
    fn single(&mut self, path: &str, scope: usize, span: Span) -> Result<usize> {
        match self.find(path, scope, span)? {
            Named::Node(node) => Ok(node),
            Named::Part(part) => {
                let pins = pin_list(path, &self.pins_of(part));
                fail(span, format!("say which pin of `{path}`: {pins}"))
            }
            Named::Instance(inner) => fail(span, self.which_port(path, inner)),
        }
    }

    fn which_port(&self, path: &str, inner: usize) -> String {
        let mut ports: Vec<String> =
            self.scopes[inner].nodes.keys().map(|port| format!("`{path}.{port}`")).collect();
        ports.sort();
        format!("say which port of `{path}`: {}", ports.join(", "))
    }

    /// The numbers and the names of a part's pins, by number.
    pub(crate) fn pins_of(&self, part: usize) -> Vec<(String, String)> {
        let id = &self.parts[part].symbol;
        let symbol = self.library.iter().find(|symbol| symbol.lib_id == *id);
        symbol.map(symbol_pins).unwrap_or_default()
    }

    // ------------------------------------------------------- connections

    fn net_decl(&mut self, decl: &'a NetDecl, scope: usize) -> Result<()> {
        let net = self.single(&decl.name.name, scope, decl.name.span)?;
        for term in &decl.terms {
            let node = match term {
                Term::Net(_) | Term::Pin { .. } => {
                    let path = path_of(term).unwrap_or_default();
                    self.single(&path, scope, term.span())?
                }
                _ => {
                    let through = self.through(term, scope, false)?;
                    *through.enter.first().unwrap_or(&net)
                }
            };
            self.join(net, node);
        }
        self.no_short(decl.span)
    }

    fn interface(&mut self, interface: &'a ast::Interface, scope: usize) -> Result<()> {
        for net in &interface.nets {
            let node = self.single(&net.name, scope, net.span)?;
            self.interfaces.push((interface.name.clone(), net.clone(), node));
        }
        Ok(())
    }

    fn connect(&mut self, connect: &'a Connect, scope: usize) -> Result<()> {
        self.chain(&connect.chain, scope)?;
        self.no_short(connect.span)
    }

    /// Joins what is next to each other in a chain, and tells what is
    /// before its first and after its last member.
    fn chain(&mut self, chain: &'a [Term], scope: usize) -> Result<Through> {
        let mut whole: Option<Through> = None;
        for (index, term) in chain.iter().enumerate() {
            let inside = index > 0 && index + 1 < chain.len();
            let next = self.through(term, scope, inside)?;
            whole = Some(match whole {
                None => next,
                Some(before) => {
                    let met: Vec<usize> = before.leave.iter().chain(&next.enter).copied().collect();
                    for pair in met.windows(2) {
                        self.join(pair[0], pair[1]);
                    }
                    if let Some(node) = met.first() {
                        let end = term.span().start;
                        self.wires.push((Span { start: chain[index - 1].span().end, end, ..term.span() }, *node));
                    }
                    Through { enter: before.enter, leave: next.leave }
                }
            });
        }
        Ok(whole.unwrap_or(Through { enter: Vec::new(), leave: Vec::new() }))
    }

    /// How a chain goes through `term`; `inside` it, and not at its end.
    fn through(&mut self, term: &'a Term, scope: usize, inside: bool) -> Result<Through> {
        let at = |node| Through { enter: vec![node], leave: vec![node] };
        let span = term.span();
        match term {
            Term::Call { name, .. } if ["gnd", "ground"].contains(&name.name.as_str()) => {
                let ground = self.ground();
                Ok(at(self.rails[ground].node))
            }
            Term::Call { name, .. } => {
                let message = "is not something to connect; give it a name first, as in `VCC = 5V`";
                fail(span, format!("`{}()` {message}", name.name))
            }
            Term::Group { branches, .. } => {
                let mut group = Through { enter: Vec::new(), leave: Vec::new() };
                for branch in branches {
                    let through = self.chain(branch, scope)?;
                    if inside && through.enter == through.leave {
                        let message = "only parts can be side by side in the middle of a chain: \
                                       a net would bridge them";
                        return fail(branch[0].span(), message);
                    }
                    group.enter.extend(through.enter);
                    group.leave.extend(through.leave);
                }
                Ok(group)
            }
            Term::Net(_) | Term::Pin { .. } => {
                let path = path_of(term).unwrap_or_default();
                match self.find(&path, scope, span)? {
                    Named::Node(node) => {
                        let net = self.scopes[scope].nodes.contains_key(&path);
                        if net && !self.inputs.iter().any(|input| input.node == node) {
                            self.uses.push(Use { name: path, node, span });
                        }
                        Ok(at(node))
                    }
                    Named::Instance(inner) => fail(span, self.which_port(&path, inner)),
                    Named::Part(part) => {
                        let pins = self.pins_of(part);
                        let [first, second] = pins.as_slice() else {
                            let pins = pin_list(&path, &pins);
                            return fail(span, format!("say which pin of `{path}`: {pins}"));
                        };
                        let (first, second) = match enters_by(second) {
                            1 => (second, first),
                            _ => (first, second),
                        };
                        self.entered.push((part, span));
                        let enter = vec![self.pin(part, &first.0)];
                        Ok(Through { enter, leave: vec![self.pin(part, &second.0)] })
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ checks

    fn no_short(&self, span: Span) -> Result<()> {
        for (index, rail) in self.rails.iter().enumerate() {
            let same = |other: &&Rail| self.root(other.node) == self.root(rail.node);
            if let Some(other) = self.rails[..index].iter().find(same) {
                return fail(span, format!("this shorts `{}` to `{}`", other.net, rail.net));
            }
        }
        Ok(())
    }

    /// Notes what is allowed, but hardly meant.
    fn check(&mut self) {
        let mut ends: HashMap<usize, Vec<&End>> = HashMap::new();
        for (node, end) in &self.ends {
            ends.entry(self.root(*node)).or_default().push(end);
        }
        let mut names: HashMap<usize, Vec<&str>> = HashMap::new();
        for (node, name, _) in &self.names {
            names.entry(self.root(*node)).or_default().push(name);
        }
        let count = |node: usize| ends.get(&self.root(node)).map_or(0, Vec::len);
        let named = |node: usize| names.contains_key(&self.root(node));
        let mut found: Vec<(Span, String)> = Vec::new();

        for (index, used) in self.uses.iter().enumerate() {
            let again = self.uses[..index].iter().any(|other| other.node == used.node);
            if !again && count(used.node) < 2 {
                let others = self.uses.iter().filter(|other| count(other.node) > 1);
                let hint = did_you_mean(&used.name, others.map(|o| o.name.clone()).collect());
                let message = format!("nothing else is connected to `{}`{hint}", used.name);
                found.push((used.span, message));
            }
        }
        let mut told = Vec::new();
        for (part, span) in &self.entered {
            if told.contains(part) {
                continue;
            }
            told.push(*part);
            let reference = &self.parts[*part].reference;
            let pins = self.pins_of(*part);
            let pins: Vec<(&str, usize)> = pins
                .iter()
                .map(|pin| (pin.0.as_str(), self.pins[&(*part, pin.0.clone())]))
                .collect();
            if self.root(pins[0].1) == self.root(pins[1].1) {
                found.push((*span, format!("both ends of `{reference}` are on the same net")));
            } else if let Some((pin, _)) =
                pins.iter().find(|(_, node)| count(*node) < 2 && !named(*node))
            {
                let message = format!("pin {pin} of `{reference}` is connected to nothing");
                found.push((*span, message));
            }
        }
        for input in &self.inputs {
            let root = self.root(input.node);
            let outside = |end: &&&End| match end {
                End::Pin(part, _) => !self.parts[*part].reference.starts_with(&input.prefix),
                End::Rail(_) => true,
            };
            let named = names[&root].iter().any(|name| !name.starts_with(&input.prefix));
            if !named && !ends.get(&root).is_some_and(|ends| ends.iter().any(|e| outside(&e))) {
                let instance = input.prefix.trim_end_matches('_');
                let message = format!("the input `{}` of `{instance}` is not connected", input.port);
                found.push((input.span, message));
            }
        }
        let warnings = found.into_iter().map(|(span, message)| Diagnostic::warning(span, message));
        self.warnings.extend(warnings.collect::<Vec<_>>());
    }

    // ------------------------------------------------------------ result

    /// The nets with anything on them, in the order the code has them.
    pub fn nets(&self) -> Vec<Net> {
        let mut nets: Vec<(usize, Net)> = Vec::new();
        let mut slot: HashMap<usize, usize> = HashMap::new();
        // Supplies first; then as things were connected.
        let rails = |end: &&(usize, End)| matches!(end.1, End::Rail(_));
        let ends = self.ends.iter().filter(rails).chain(self.ends.iter().filter(|e| !rails(e)));
        for (node, end) in ends {
            let root = self.root(*node);
            let index = *slot.entry(root).or_insert_with(|| {
                nets.push((root, Net::default()));
                nets.len() - 1
            });
            nets[index].1.ends.push(end.clone());
        }
        let own = |name: &str| self.names.iter().any(|(_, other, own)| *own && other == name);
        for (root, net) in &mut nets {
            let on = |name: &&(usize, String, bool)| self.root(name.0) == *root;
            let supplied = net.ends.iter().any(|end| matches!(end, End::Rail(_)));
            net.names = self.names.iter().filter(on).filter(|n| n.2).map(|n| n.1.clone()).collect();
            if net.names.is_empty() && !supplied {
                let inner = self.names.iter().filter(on).map(|name| name.1.clone());
                net.names = inner.filter(|name| !own(name)).take(1).collect();
            }
        }
        // Ground last, as it is drawn.
        let ground = |end: &End| matches!(end, End::Rail(rail) if self.rails[*rail].ground);
        nets.sort_by_key(|(_, net)| net.ends.iter().any(ground));
        nets.into_iter().map(|(_, net)| net).collect()
    }

    /// The sheet by its files, and in each the circuits used there, with
    /// what is in them. Files that place no part are left out.
    pub fn sections(&self) -> Vec<Section> {
        // The uses around a scope, the outermost first, itself the last.
        let uses = |scope: usize| {
            let mut uses = Vec::new();
            let mut at = scope;
            while let Some((outer, _)) = self.scopes[at].placed {
                uses.insert(0, at);
                at = outer;
            }
            uses
        };
        let mut files: Vec<(u32, Vec<Section>)> = Vec::new();
        let mut file = |number: u32| match files.iter().position(|file| file.0 == number) {
            Some(at) => at,
            None => {
                let part = Section { part: Subsheet::File(number), name: String::new(), depth: 0, parts: Vec::new() };
                files.push((number, vec![part]));
                files.len() - 1
            }
        };
        let mut found: Vec<(usize, Vec<usize>, String)> = Vec::new();
        for part in &self.parts {
            let uses = uses(part.scope);
            let outermost = uses.first().and_then(|scope| self.scopes[*scope].placed);
            let number = outermost.map_or(part.span.file, |(_, name)| name.span.file);
            found.push((file(number), uses, part.reference.clone()));
        }
        for (file, uses, reference) in found {
            let sections = &mut files[file].1;
            sections[0].parts.push(reference.clone());
            let mut above = 0;
            for (depth, scope) in uses.into_iter().enumerate() {
                let here = &self.scopes[scope];
                let this = Subsheet::Use(here.prefix.clone());
                let at = sections.iter().position(|section| section.part == this).unwrap_or_else(|| {
                    // After all that is in the one around it.
                    let inside = sections[above + 1..].iter().take_while(|s| s.depth > depth).count();
                    let name = here.placed.map_or("", |(_, name)| &name.name);
                    let circuit = here.circuit.as_ref().map_or("", |circuit| &circuit.1);
                    let name = format!("{name} ({circuit})");
                    let section = Section { part: this, name, depth: depth + 1, parts: Vec::new() };
                    sections.insert(above + 1 + inside, section);
                    above + 1 + inside
                });
                sections[at].parts.push(reference.clone());
                above = at;
            }
        }
        files.sort_by_key(|file| file.0);
        files.into_iter().flat_map(|file| file.1).collect()
    }

    /// What the code calls each part, by its reference.
    pub fn paths(&self) -> std::collections::BTreeMap<String, String> {
        let path = |part: &Part, index: usize| {
            let name = self.scopes[part.scope].parts.iter().find(|named| *named.1 == index)?.0;
            let path = if part.scope == SHEET { name.clone() } else { format!("{}.{name}", self.path(part.scope)) };
            Some((part.reference.clone(), path))
        };
        self.parts.iter().enumerate().filter_map(|(index, part)| path(part, index)).collect()
    }

    /// What the code calls a circuit in use.
    pub fn path(&self, scope: usize) -> String {
        let mut names = Vec::new();
        let mut at = scope;
        while let Some((outer, name)) = self.scopes[at].placed {
            names.insert(0, name.name.as_str());
            at = outer;
        }
        names.join(".")
    }

    /// The circuits in use, those in others after them.
    pub fn uses(&self) -> Vec<usize> {
        (0..self.scopes.len()).filter(|scope| self.scopes[*scope].placed.is_some()).collect()
    }

    /// The circuit that a scope is a use of.
    pub fn definition(&self, scope: usize) -> Option<&'a CircuitDef> {
        self.scopes[scope].definition
    }

    /// The path on the sheet of what a circuit in use calls `path`.
    pub fn seen_outside(&self, path: &str, scope: usize) -> Option<String> {
        let here = &self.scopes[scope];
        let mut path = path.to_string();
        for _ in 0..DEPTH {
            let (first, rest) = split(&path);
            let Some(target) = here.aliases.get(first) else { break };
            path = rest.map_or(target.name.clone(), |rest| format!("{}.{rest}", target.name));
        }
        let first = split(&path).0;
        if here.own(first).is_some() {
            return Some(format!("{}.{path}", self.path(scope)));
        }
        (["GND", "gnd"].contains(&first) || self.rail_names.contains_key(first)).then_some(path)
    }

    /// What may have been meant by a name that a circuit in use has not.
    pub fn suggest_within(&self, name: &str, scope: usize) -> String {
        let here = &self.scopes[scope];
        let known = here.parts.keys().chain(here.instances.keys()).chain(here.nodes.keys());
        did_you_mean(name, known.cloned().collect())
    }

    /// What the references in a circuit in use begin with.
    pub fn prefix(&self, scope: usize) -> &str {
        &self.scopes[scope].prefix
    }

    /// What `path` stands for on the sheet, if it is anything.
    pub fn known_as(&mut self, path: &str) -> Option<Named> {
        let (first, rest) = split(path);
        let sheet = &self.scopes[SHEET];
        let known = rest.is_some()
            || first == "GND"
            || sheet.aliases.contains_key(first)
            || sheet.own(first).is_some()
            || self.rail_names.contains_key(first);
        known.then(|| self.find(path, SHEET, Span::new(0, 0)).ok())?
    }

    /// The parts in a circuit in use, those of the circuits in it included.
    pub fn parts_in(&self, scope: usize) -> Vec<usize> {
        let mut parts: Vec<usize> = self.scopes[scope].parts.values().copied().collect();
        for inner in self.scopes[scope].instances.values() {
            parts.extend(self.parts_in(*inner));
        }
        parts
    }

    /// Something connected to `node`.
    pub fn end_on(&self, node: usize) -> Option<&End> {
        let root = self.root(node);
        self.ends.iter().find(|end| self.root(end.0) == root).map(|end| &end.1)
    }

    /// What every name became, given the net of each pin on the sheet, by the
    /// part's index and the pin's number.
    pub fn meanings(&mut self, nets: &HashMap<(usize, &str), &str>) -> Meanings {
        let mut roots: HashMap<usize, String> = HashMap::new();
        for (node, end) in &self.ends {
            let net = match end {
                End::Rail(rail) => Some(self.rails[*rail].net.as_str()),
                End::Pin(part, number) => nets.get(&(*part, number.as_str())).copied(),
            };
            if let Some(net) = net {
                roots.entry(self.root(*node)).or_insert_with(|| net.to_string());
            }
        }
        let mut meanings = Meanings::default();
        for scope in 0..self.scopes.len() {
            let here = &self.scopes[scope];
            let (circuit, prefix) = (here.circuit.clone(), here.prefix.clone());
            let aliases: Vec<(String, String)> =
                here.aliases.iter().map(|(name, target)| (name.clone(), target.name.clone())).collect();
            let own = [&here.parts, &here.instances, &here.nodes].map(|names| names.keys().cloned());
            let own: Vec<String> = own.into_iter().flatten().collect();
            let mut named: Vec<(String, Named)> =
                own.into_iter().filter_map(|name| Some((name.clone(), here.own(&name)?))).collect();
            for (name, target) in aliases {
                named.extend(self.find(&target, scope, Span::new(0, 0)).ok().map(|is| (name, is)));
            }
            if scope == SHEET {
                let rails = self.rail_names.iter();
                named.extend(rails.map(|(name, rail)| (name.clone(), Named::Node(self.rails[*rail].node))));
            }
            for (name, is) in named {
                let thing = match is {
                    Named::Part(part) => Some(Thing::Part(self.parts[part].reference.clone())),
                    Named::Instance(inner) => Some(Thing::Instance(self.scopes[inner].prefix.clone())),
                    Named::Node(node) => roots.get(&self.root(node)).cloned().map(Thing::Net),
                };
                let all = meanings.things.entry((circuit.clone(), name)).or_default();
                all.extend(thing.map(|thing| (prefix.clone(), thing)));
            }
        }
        let wires = self.wires.iter();
        let net = |node: &usize| roots.get(&self.root(*node)).cloned();
        meanings.wires = wires.filter_map(|(span, node)| Some((*span, net(node)?))).collect();
        let interfaces = self.interfaces.iter();
        meanings.interfaces =
            interfaces.map(|(name, said, node)| (name.clone(), said.clone(), net(node))).collect();
        meanings
    }

    /// The names on the sheet, for suggestions.
    pub fn sheet_names(&self) -> Vec<String> {
        let sheet = &self.scopes[SHEET];
        let mut names: Vec<String> = sheet
            .parts
            .keys()
            .chain(sheet.nodes.keys())
            .chain(sheet.aliases.keys())
            .chain(self.rail_names.keys())
            .cloned()
            .collect();
        for (instance, inner) in &sheet.instances {
            let inner = &self.scopes[*inner];
            let inside = inner.parts.keys().chain(inner.nodes.keys());
            names.extend(inside.map(|name| format!("{instance}.{name}")));
        }
        names
    }
}

impl Chip {
    /// A kind of part the language has by itself.
    fn seeded(symbol: String) -> Self {
        Self { name: None, symbol, footprint: None, model: None, scope: None }
    }
}

impl Scope<'_> {
    /// What other files can use of this one.
    fn gives(&self) -> impl Iterator<Item = &String> {
        self.circuits.keys().chain(self.params.keys()).chain(self.chips.keys())
    }

    /// A part, an instance or a net of this scope.
    fn own(&self, name: &str) -> Option<Named> {
        let part = self.parts.get(name).map(|part| Named::Part(*part));
        let instance = || self.instances.get(name).map(|inner| Named::Instance(*inner));
        part.or_else(instance).or_else(|| self.nodes.get(name).map(|node| Named::Node(*node)))
    }
}

/// A part's value: a quantity, or a name such as `red`.
enum PartValue<'a> {
    Number(&'a Value),
    Text(&'a str),
}

impl<'a> PartValue<'a> {
    fn of(value: &'a ParamValue) -> Self {
        match value {
            ParamValue::Num(value) => Self::Number(value),
            ParamValue::Str(text) | ParamValue::Word(text) => Self::Text(text),
        }
    }

    fn text(&self) -> &'a str {
        match self {
            Self::Number(value) => &value.text,
            Self::Text(text) => text,
        }
    }
}

/// The kinds of part, by the words for them, and their symbols. The first
/// word for a symbol is the one the code is written back with.
const KINDS: [(&str, &str); 27] = [
    ("resistor", "R"),
    ("res", "R"),
    ("r", "R"),
    ("capacitor", "C"),
    ("cap", "C"),
    ("c", "C"),
    ("inductor", "L"),
    ("ind", "L"),
    ("l", "L"),
    ("led", "LED"),
    ("d", "LED"),
    ("diode", "D"),
    ("schottky", "D_Schottky"),
    ("d_schottky", "D_Schottky"),
    ("npn", "Q_NPN"),
    ("transistor", "Q_NPN"),
    ("q", "Q_NPN"),
    ("q_npn", "Q_NPN"),
    ("connector", "Conn_01x02"),
    ("header", "Conn_01x02"),
    ("conn_01x02", "Conn_01x02"),
    ("resistor_pack", "R_Pack04"),
    ("r_pack04", "R_Pack04"),
    ("button", "SW_Push"),
    ("switch", "SW_SPST"),
    ("potentiometer", "R_Potentiometer"),
    ("pot", "R_Potentiometer"),
];

/// The symbol of a connector that does not say how many pins it has.
const CONNECTOR: &str = "elec-seed:Conn_01x02";

fn symbol_of(kind: &str) -> Option<String> {
    let known = KINDS.iter().find(|known| known.0.eq_ignore_ascii_case(kind))?;
    Some(format!("elec-seed:{}", known.1))
}

/// The words for the kinds of part the language has, one for each kind.
pub fn kinds() -> impl Iterator<Item = &'static str> {
    let first = |index: usize| KINDS[..index].iter().all(|kind| kind.1 != KINDS[index].1);
    (0..KINDS.len()).filter(move |index| first(*index)).map(|index| KINDS[index].0)
}

/// A pin's name without KiCad's sign for a line above it: `~{RESET}`.
fn plain_name(name: &str) -> String {
    match name.contains("~{") {
        true => name.replace("~{", "").replace('}', ""),
        false => name.to_string(),
    }
}

/// The numbers and names of a symbol's pins, by number.
pub fn symbol_pins(symbol: &LibSymbol) -> Vec<(String, String)> {
    let pins = symbol.pins.iter();
    let mut pins: Vec<_> = pins.map(|pin| (pin.number.clone(), plain_name(&pin.name))).collect();
    pins.sort_by_cached_key(|pin| symbol::number_key(&pin.0));
    pins
}

/// Which of two pins a chain enters a part by: current goes through a diode
/// from its anode.
pub fn enters_by(second: &(String, String)) -> usize {
    usize::from(second.1 == "A")
}

/// The numbers and names of the pins of a kind the language has, or of a
/// library symbol, `Timer:NE555P`; `count` is that of `connector 4`.
pub fn kind_pins(kind: &str, count: Option<usize>) -> Option<Vec<(String, String)>> {
    if kind.contains(':') {
        let found = cw_kicad::installed::symbol(kind).ok()?;
        let pins = found.symbol.pins.iter();
        let mut pins: Vec<_> = pins.map(|pin| (pin.number.clone(), plain_name(&pin.name))).collect();
        pins.sort_by_cached_key(|pin| symbol::number_key(&pin.0));
        return Some(pins);
    }
    let id = symbol_of(kind)?;
    if let (CONNECTOR, Some(count)) = (id.as_str(), count) {
        return Some((1..=count.min(200)).map(|n| (n.to_string(), n.to_string())).collect());
    }
    let symbol = library().iter().find(|symbol| symbol.lib_id == id)?;
    let mut pins: Vec<_> =
        symbol.pins.iter().map(|pin| (pin.number.clone(), pin.name.clone())).collect();
    pins.sort_by_cached_key(|pin| symbol::number_key(&pin.0));
    Some(pins)
}

/// Which of `pins`, by number and name, the code means by `name`: `1`,
/// `pin1`, `B` or `base`. Several when a chip has pins of one name.
pub fn pin_called(pins: &[(String, String)], name: &str) -> Vec<usize> {
    let lower = name.to_lowercase();
    let short = match lower.as_str() {
        "anode" => "a",
        "cathode" => "k",
        "base" => "b",
        "collector" => "c",
        "emitter" => "e",
        other => other,
    };
    let number = lower.strip_prefix("pin").unwrap_or(&lower);
    if let Some(pin) = pins.iter().position(|pin| pin.0.eq_ignore_ascii_case(number)) {
        return vec![pin];
    }
    let called = |other: &str| {
        let same = (0..pins.len()).filter(|pin| pins[*pin].1.eq_ignore_ascii_case(other));
        same.collect::<Vec<_>>()
    };
    let found = called(name);
    let found = if found.is_empty() { called(short) } else { found };
    if !found.is_empty() {
        return found;
    }
    // One of the names of a pin with several: `TXD0/IO1`.
    let among = |pin: &usize| pins[*pin].1.split('/').any(|part| part.eq_ignore_ascii_case(name));
    (0..pins.len()).filter(among).take(1).collect()
}

/// The word for the parts drawn as `symbol`.
pub(crate) fn kind_of(symbol: &str) -> Option<&'static str> {
    KINDS.iter().find(|known| known.1 == symbol).map(|known| known.0)
}

/// The pins of `owner` as they are written, by name where they have one.
fn pin_list(owner: &str, pins: &[(String, String)]) -> String {
    let written = |(number, name): &(String, String)| match name.as_str() {
        name if name.contains(|c: char| !c.is_alphanumeric() && c != '_') || name.is_empty() => {
            format!("`{owner}.{number}`")
        }
        name => format!("`{owner}.{name}`"),
    };
    pins.iter().map(written).collect::<Vec<_>>().join(", ")
}

fn plain(value: &ParamValue) -> String {
    match value {
        ParamValue::Num(value) => value.text.clone(),
        ParamValue::Str(text) | ParamValue::Word(text) => text.clone(),
    }
}

fn split(path: &str) -> (&str, Option<&str>) {
    path.split_once('.').map_or((path, None), |(first, rest)| (first, Some(rest)))
}

fn path_of(term: &Term) -> Option<String> {
    match term {
        Term::Net(name) => Some(name.name.clone()),
        Term::Pin { owner, pin, .. } => Some(format!("{}.{}", owner.name, pin.name)),
        _ => None,
    }
}

/// Whether `items` give `name` to something.
fn assigned(items: &[Item], name: &str) -> bool {
    items.iter().any(|item| matches!(item, Item::Assign(assign) if assign.name.name == name))
}

/// Whether `items` connect a net `name`.
fn used_as_net(items: &[Item], name: &str) -> bool {
    fn within(term: &Term, name: &str) -> bool {
        match term {
            Term::Net(net) => net.name == name,
            Term::Group { branches, .. } => branches.iter().flatten().any(|term| within(term, name)),
            _ => false,
        }
    }
    items.iter().any(|item| match item {
        Item::Connect(connect) => connect.chain.iter().any(|term| within(term, name)),
        Item::NetDecl(decl) => decl.name.name == name,
        _ => false,
    })
}

/// `; did you mean …?` with the one of `known` that is most like `name`.
pub(crate) fn did_you_mean(name: &str, mut known: Vec<String>) -> String {
    known.sort();
    let inside = format!(".{name}");
    let close = known
        .iter()
        .filter(|other| *other != name)
        .map(|other| (if other.ends_with(&inside) { 0 } else { distance(name, other) }, other))
        .min();
    match close {
        Some((far, other)) if far <= (name.chars().count() / 3).clamp(1, 3) => {
            format!("; did you mean `{other}`?")
        }
        _ => String::new(),
    }
}

/// How many letters to add, take away or replace to get from `a` to `b`;
/// two that changed places count as one.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let apart: Vec<usize> = (0..a.len().min(b.len())).filter(|i| a[*i] != b[*i]).collect();
    if let ([i, j], true) = (apart.as_slice(), a.len() == b.len())
        && (a[*i], a[*j]) == (b[*j], b[*i])
    {
        return 1;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.iter().enumerate() {
        let mut diagonal = i;
        row[0] = i + 1;
        for (j, to) in b.iter().enumerate() {
            let replaced = diagonal + usize::from(from != to);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

//! What every name in a project's code stands for.
//!
//! [`cw_doc`] elaborates a design: a circuit used twice is there twice.
//! For someone who edits the code it is there once, where it is written, so
//! this follows the same rules of names over the code as it is, and goes on
//! where that would stop at an error.
//!
//! Names are looked up as `cw_doc::elaborate` does it: parts, nets and
//! instances in their own circuit; circuits, kinds of part, params and
//! modules also around it; supplies everywhere.

use std::collections::HashMap;

use cw_lang::ast::{
    Assign, BoardItem, CircuitDef, ImportNames, Item, NetDecl, ParamValue, PartDef, PinDirection,
    ProjectItem, Prop, SheetItem, SheetOf, SimBlock, Spot, Term, ValueExpr,
};
use cw_lang::lexer::{Token, lex_file};
use cw_lang::project::ProjectFiles;
use cw_lang::units::{BaseUnit, Value};
use cw_lang::Span;

/// Names for names and params set to params, deeper than which something
/// refers to itself.
const DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Part,
    Supply,
    Ground,
    Net,
    Port(PinDirection),
    /// A circuit in use: `F1 = lowpass { … }`.
    Instance,
    /// Another name for something.
    Alias,
    Circuit,
    /// `part ne555 { … }`.
    PartKind,
    /// A pin of a [`Kind::PartKind`].
    Pin,
    Param,
    /// `import … as filters`.
    Module,
}

/// What there is to know of a symbol besides its name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Made {
    Plain,
    /// A part of a kind the language has, with the pins of a connector.
    Builtin(String, Option<usize>),
    /// A part of a kind the design defines, by its symbol.
    OfKind(usize),
    /// An instance, by its circuit's symbol.
    Of(usize),
    Module(usize),
    Alias(String, usize),
    Param(ParamValue, usize),
    /// The kind's pins: number, name and symbol.
    Pins(Vec<(String, String, usize)>),
    /// The kind is a symbol of a library.
    Library(String),
}

#[derive(Debug, Clone)]
pub struct Symbol {
    pub name: String,
    pub kind: Kind,
    /// Its name where it is defined; for a net where it is first used.
    /// `None` for the ground nobody declared.
    pub def: Option<Span>,
    /// The statement that defines it.
    pub code: Option<Span>,
    pub(crate) made: Made,
    /// The circuit, by its symbol, that it is in.
    pub within: Option<usize>,
}

/// What a name in the code means.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Symbol(usize),
    /// A pin of a part of the language's own kinds, by the part and number.
    Pin(usize, String),
    /// A kind the language has.
    Kind(String),
}

/// A name in the code.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub span: Span,
    pub target: Target,
    /// Whether this is where it is defined.
    pub definition: bool,
}

/// The names of a circuit, a module or the sheet.
#[derive(Debug, Default)]
pub(crate) struct Scope {
    pub around: Option<usize>,
    /// The circuit's symbol; `None` for a sheet.
    pub circuit: Option<usize>,
    /// The files with the items of a sheet.
    files: Vec<u32>,
    /// Parts, instances, ports, nets and other names for them.
    pub things: HashMap<String, usize>,
    /// Circuits, kinds of part, params and modules.
    pub defs: HashMap<String, usize>,
}

/// A block without a name to refer to, for the outline.
#[derive(Debug, Clone)]
pub struct Block {
    pub word: &'static str,
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Default)]
pub struct Index {
    pub symbols: Vec<Symbol>,
    /// By file and place.
    pub uses: Vec<Use>,
    pub blocks: Vec<Block>,
    pub(crate) scopes: Vec<Scope>,
    /// The scope of each circuit.
    circuits: HashMap<usize, usize>,
    pub(crate) rails: HashMap<String, usize>,
    /// The parts that have a place on the board.
    pub(crate) placed: Vec<(usize, String)>,
    by_def: HashMap<(u32, usize), usize>,
    /// The names that are being followed just now.
    followed: std::cell::RefCell<Vec<usize>>,
}

struct Builder<'a> {
    index: Index,
    texts: &'a [String],
    bodies: Vec<(&'a [Item], usize)>,
    /// Whether names are noted down, or only nets found.
    marking: bool,
}

/// The sheet's scope.
pub(crate) const SHEET: usize = 0;

impl Index {
    pub fn new(project: &ProjectFiles) -> Self {
        let mut index = Index { scopes: vec![Scope::default()], ..Index::default() };
        index.symbols.push(Symbol {
            name: "GND".into(),
            kind: Kind::Ground,
            def: None,
            code: None,
            made: Made::Plain,
            within: None,
        });
        index.rails = [("GND".into(), 0), ("gnd".into(), 0)].into();
        let texts = &project.texts;
        let mut builder = Builder { index, texts, bodies: Vec::new(), marking: true };
        builder.define(&project.document.items, SHEET);
        let bodies = std::mem::take(&mut builder.bodies);
        for (items, scope) in &bodies {
            for item in *items {
                if let Item::Assign(assign) = item {
                    builder.declare(assign, items, *scope);
                }
            }
        }
        // A net inside a circuit may be used before the circuit is read.
        for marking in [false, true] {
            builder.marking = marking;
            for (items, scope) in &bodies {
                for item in *items {
                    builder.item(item, items, *scope);
                }
            }
        }
        let mut index = builder.index;
        // A file that is imported twice is read twice.
        index.uses.sort_by_key(|used| (used.span.file, used.span.start, !used.definition));
        index.uses.dedup_by_key(|used| (used.span.file, used.span.start));
        index
    }

    /// The name at `offset`, or right before it.
    pub fn at(&self, file: u32, offset: usize) -> Option<&Use> {
        let on = |used: &&Use| {
            used.span.file == file && used.span.start <= offset && offset <= used.span.end
        };
        // Of two that touch, the one that begins here.
        self.uses.iter().rfind(on)
    }

    /// All uses of what `target` is, its definition included.
    pub fn uses_of(&self, target: &Target) -> Vec<&Use> {
        self.uses.iter().filter(|used| used.target == *target).collect()
    }

    /// The scope of the circuit whose name is at `start` in a file, or
    /// moved from there; without a circuit that of the file's sheet.
    pub(crate) fn scope_in(&self, file: u32, circuit: Option<(&str, usize)>) -> usize {
        let sheet = || (0..self.scopes.len()).find(|s| self.scopes[*s].files.contains(&file));
        let named = circuit.and_then(|(name, start)| {
            let known = self.circuits.iter().filter_map(|(symbol, scope)| {
                let symbol = &self.symbols[*symbol];
                let def = symbol.def.filter(|def| def.file == file && symbol.name == name)?;
                Some((def.start.abs_diff(start), *scope))
            });
            known.min()
        });
        named.map(|found| found.1).or_else(sheet).unwrap_or(SHEET)
    }

    // ------------------------------------------------------------ names

    /// The part, net, instance or supply `name` in a scope.
    pub(crate) fn thing(&self, name: &str, scope: usize) -> Option<usize> {
        self.scopes[scope].things.get(name).or_else(|| self.rails.get(name)).copied()
    }

    /// The symbols along a path to a circuit, a kind of part, a param or a
    /// module.
    pub(crate) fn defined(&self, path: &[&str], scope: usize) -> Option<Vec<usize>> {
        let (last, modules) = path.split_last()?;
        let mut at = Some(scope);
        while let Some(index) = at {
            let mut inner = Some(index);
            let mut found = Vec::new();
            for step in modules {
                let module = inner.and_then(|inner| self.scopes[inner].defs.get(*step)).copied();
                inner = module.and_then(|module| match self.symbols[module].made {
                    Made::Module(scope) => Some(scope),
                    _ => None,
                });
                found.extend(module);
            }
            if let Some(symbol) = inner.and_then(|inner| self.scopes[inner].defs.get(*last)) {
                found.push(*symbol);
                return Some(found);
            }
            at = self.scopes[index].around;
        }
        None
    }

    /// What another name is a name for.
    pub(crate) fn follow(&self, symbol: usize) -> Option<usize> {
        // `J1 = J1.1` is a name for itself, and so may several be together.
        if self.followed.borrow().contains(&symbol) {
            return None;
        }
        self.followed.borrow_mut().push(symbol);
        let found = self.follow_on(symbol);
        self.followed.borrow_mut().pop();
        found
    }

    fn follow_on(&self, mut symbol: usize) -> Option<usize> {
        for _ in 0..DEPTH {
            let Made::Alias(path, scope) = &self.symbols[symbol].made else { return Some(symbol) };
            let mut steps = path.split('.');
            let mut at = Target::Symbol(self.thing(steps.next()?, *scope)?);
            for step in steps {
                let Target::Symbol(owner) = at else { return None };
                at = self.member(owner, step)?;
            }
            let Target::Symbol(next) = at else { return None };
            symbol = next;
        }
        None
    }

    /// The scope of what is in an instance.
    pub(crate) fn inside(&self, instance: usize) -> Option<usize> {
        match self.symbols[self.follow(instance)?].made {
            Made::Of(circuit) => self.circuits.get(&circuit).copied(),
            _ => None,
        }
    }

    pub(crate) fn scope_of(&self, circuit: usize) -> Option<usize> {
        self.circuits.get(&circuit).copied()
    }

    /// The numbers and the names of a part's pins.
    pub(crate) fn pins(&self, part: usize) -> Option<Vec<(String, String)>> {
        match &self.symbols[self.follow(part)?].made {
            Made::Builtin(kind, count) => cw_doc::kind_pins(kind, *count),
            Made::OfKind(kind) => match &self.symbols[*kind].made {
                Made::Pins(pins) => {
                    Some(pins.iter().map(|pin| (pin.0.clone(), pin.1.clone())).collect())
                }
                Made::Library(id) => cw_doc::kind_pins(id, None),
                _ => None,
            },
            _ => None,
        }
    }

    /// `step` in `owner.step`: a pin, a port or something inside.
    pub(crate) fn member(&self, owner: usize, step: &str) -> Option<Target> {
        let owner = self.follow(owner)?;
        if let Some(inner) = self.inside(owner) {
            return self.scopes[inner].things.get(step).copied().map(Target::Symbol);
        }
        let pins = self.pins(owner)?;
        let pin = *cw_doc::pin_called(&pins, step).first()?;
        if let Made::OfKind(kind) = self.symbols[owner].made
            && let Made::Pins(symbols) = &self.symbols[kind].made
        {
            return Some(Target::Symbol(symbols[pin].2));
        }
        Some(Target::Pin(owner, pins[pin].0.clone()))
    }

    /// The number a value is, through params.
    fn number(&self, value: &ParamValue, scope: usize) -> Option<Value> {
        let (mut value, mut scope) = (value.clone(), scope);
        for _ in 0..DEPTH {
            match &value {
                ParamValue::Num(number) => return Some(number.clone()),
                ParamValue::Word(path) => {
                    let steps: Vec<&str> = path.split('.').collect();
                    let param = *self.defined(&steps, scope)?.last()?;
                    let Made::Param(next, inside) = &self.symbols[param].made else { return None };
                    (value, scope) = (next.clone(), *inside);
                }
                ParamValue::Str(_) => return None,
            }
        }
        None
    }
}

fn span_of(item: &Item) -> Span {
    match item {
        Item::Import(item) => item.span,
        Item::Module(item) => item.span,
        Item::Models(item) => item.span,
        Item::Param(item) => item.span,
        Item::Simulate(item) => item.span,
        Item::Project(item) => item.span,
        Item::Board(item) => item.span,
        Item::Circuit(item) => item.span,
        Item::Part(item) => item.span,
        Item::NetDecl(item) => item.span,
        Item::Interface(item) => item.span,
        Item::Sheet(item) => item.span,
        Item::Test(item) => item.span,
        Item::Firmware(item) => item.span,
        Item::Fpga(item) => item.span,
        Item::Behaviour(item) => item.span,
        Item::Assign(item) => item.span,
        Item::Connect(item) => item.span,
    }
}

impl<'a> Builder<'a> {
    // ------------------------------------------------------ definitions

    /// A symbol, which is there already when its file is read again.
    fn symbol(&mut self, name: &str, kind: Kind, def: Span, code: Span, scope: usize) -> usize {
        let index = &mut self.index;
        let next = index.symbols.len();
        let symbol = *index.by_def.entry((def.file, def.start)).or_insert(next);
        if symbol == next {
            index.symbols.push(Symbol {
                name: name.into(),
                kind,
                def: Some(def),
                code: Some(code),
                made: Made::Plain,
                within: index.scopes[scope].circuit,
            });
        }
        symbol
    }

    fn mark(&mut self, span: Span, target: Target, definition: bool) {
        if self.marking {
            self.index.uses.push(Use { span, target, definition });
        }
    }

    /// Circuits, kinds of part, params and modules, before anything that
    /// uses them.
    fn define(&mut self, items: &'a [Item], scope: usize) {
        self.bodies.push((items, scope));
        for item in items {
            let file = span_of(item).file;
            if !self.index.scopes[scope].files.contains(&file) {
                self.index.scopes[scope].files.push(file);
            }
            match item {
                Item::Circuit(circuit) => self.circuit(circuit, scope),
                Item::Part(part) => self.part_kind(part, scope),
                Item::Param(param) => {
                    let name = &param.name;
                    let symbol = self.symbol(&name.name, Kind::Param, name.span, param.span, scope);
                    self.index.symbols[symbol].made = Made::Param(param.value.clone(), scope);
                    self.index.scopes[scope].defs.insert(name.name.clone(), symbol);
                    self.mark(name.span, Target::Symbol(symbol), true);
                }
                Item::Module(module) => {
                    let inner = self.index.scopes.len();
                    self.index.scopes.push(Scope::default());
                    self.define(&module.items, inner);
                    match &module.names {
                        ImportNames::As(name) => {
                            let kind = Kind::Module;
                            let symbol =
                                self.symbol(&name.name, kind, name.span, module.span, scope);
                            self.index.symbols[symbol].made = Made::Module(inner);
                            self.index.scopes[scope].defs.insert(name.name.clone(), symbol);
                            self.mark(name.span, Target::Symbol(symbol), true);
                        }
                        ImportNames::Only(names) => {
                            for name in names {
                                let found = self.index.scopes[inner].defs.get(&name.name).copied();
                                if let Some(symbol) = found {
                                    self.index.scopes[scope].defs.insert(name.name.clone(), symbol);
                                    self.mark(name.span, Target::Symbol(symbol), false);
                                }
                            }
                        }
                        ImportNames::All => {}
                    }
                }
                _ => {}
            }
        }
        // A circuit's scope is found by its span.
        if self.index.scopes[scope].circuit.is_some() {
            self.index.scopes[scope].files.clear();
        }
    }

    fn circuit(&mut self, circuit: &'a CircuitDef, scope: usize) {
        let name = &circuit.name;
        let symbol = self.symbol(&name.name, Kind::Circuit, name.span, circuit.span, scope);
        self.index.scopes[scope].defs.insert(name.name.clone(), symbol);
        self.mark(name.span, Target::Symbol(symbol), true);
        let inner = self.index.scopes.len();
        let new = Scope { around: Some(scope), circuit: Some(symbol), ..Scope::default() };
        self.index.scopes.push(new);
        self.index.circuits.insert(symbol, inner);
        for pin in &circuit.pins {
            let name = &pin.name;
            let kind = Kind::Port(pin.direction);
            let port = self.symbol(&name.name, kind, name.span, pin.span, inner);
            self.index.scopes[inner].things.insert(name.name.clone(), port);
            self.mark(name.span, Target::Symbol(port), true);
        }
        self.define(&circuit.body, inner);
    }

    fn part_kind(&mut self, part: &'a PartDef, scope: usize) {
        let name = &part.name;
        let symbol = self.symbol(&name.name, Kind::PartKind, name.span, part.span, scope);
        self.index.scopes[scope].defs.insert(name.name.clone(), symbol);
        self.mark(name.span, Target::Symbol(symbol), true);
        let mut pins: Vec<(String, String, usize)> = Vec::new();
        for pin in &part.pins {
            // The name is the last word, in quotes or not.
            let words = self.words(pin.span, true);
            let Some((_, at)) = words.last().cloned() else { continue };
            let shown = pin.name.clone().unwrap_or_else(|| pin.number.clone());
            // Pins of one name are reached together, so they are one here.
            let same = pins.iter().find(|other| pin.name.is_some() && other.1 == shown);
            let known = same.map(|other| other.2);
            let pin_symbol = known.unwrap_or_else(|| {
                let made = self.symbol(&shown, Kind::Pin, at, pin.span, scope);
                self.index.symbols[made].within = Some(symbol);
                made
            });
            self.mark(at, Target::Symbol(pin_symbol), true);
            pins.push((pin.number.clone(), pin.name.clone().unwrap_or_default(), pin_symbol));
        }
        if let Some(model) = &part.model {
            // `model "x.lib" X (3, 2, 1)`: only what is in the brackets.
            let text = &self.text(model.span);
            let open = text.rfind('(').map(|open| model.span.start + open);
            let told = open.map(|open| self.words(Span { start: open, ..model.span }, true));
            for (word, span) in told.unwrap_or_default() {
                let same = |pin: &&(String, String, usize)| {
                    pin.0.eq_ignore_ascii_case(&word) || pin.1.eq_ignore_ascii_case(&word)
                };
                if let Some(pin) = pins.iter().find(same) {
                    self.mark(span, Target::Symbol(pin.2), false);
                }
            }
        }
        self.index.symbols[symbol].made = match &part.symbol {
            Some((id, _)) => Made::Library(id.clone()),
            None => Made::Pins(pins),
        };
    }

    /// The part, supply or instance an assignment makes.
    fn declare(&mut self, assign: &'a Assign, items: &'a [Item], scope: usize) {
        let name = &assign.name;
        let (kind, made) = self.classify(assign, items, scope);
        let supply = matches!(kind, Kind::Supply | Kind::Ground);
        // The files of a project may each state the supplies they use.
        let known = self.index.rails.get(&name.name).copied().filter(|_| supply);
        let symbol = match known {
            Some(symbol) => {
                let there = &mut self.index.symbols[symbol];
                there.def.get_or_insert(name.span);
                there.code.get_or_insert(assign.span);
                symbol
            }
            None => self.symbol(&name.name, kind, name.span, assign.span, scope),
        };
        self.mark(name.span, Target::Symbol(symbol), true);
        if !supply {
            self.index.symbols[symbol].made = made;
            self.index.scopes[scope].things.insert(name.name.clone(), symbol);
            return;
        }
        self.index.rails.insert(name.name.clone(), symbol);
        // `V5 = rail("USB", 5V)`: the net has a name of its own.
        if let ValueExpr::Call { args, .. } = &assign.value
            && let Some(ParamValue::Str(net)) = args.first()
        {
            self.index.rails.entry(net.clone()).or_insert(symbol);
        }
    }

    fn classify(&self, assign: &Assign, items: &[Item], scope: usize) -> (Kind, Made) {
        let part = |made| (Kind::Part, made);
        let supply = |name: &str| ["supply", "rail"].contains(&name);
        let ground = |name: &str| ["gnd", "ground", "GND"].contains(&name);
        match &assign.value {
            ValueExpr::Value { value, .. } => self.told_by(assign, value, scope),
            ValueExpr::Part { kind, .. } if supply(&kind.name) => (Kind::Supply, Made::Plain),
            ValueExpr::Part { kind, value, .. } => {
                let steps: Vec<&str> = kind.name.split('.').collect();
                if let Some(found) = self.index.defined(&steps, scope) {
                    return part(Made::OfKind(found[found.len() - 1]));
                }
                let count = value.as_ref().filter(|value| value.base.is_none());
                let count = count.map(|value| value.scaled() as usize);
                part(Made::Builtin(kind.name.clone(), count))
            }
            ValueExpr::Call { name, .. } if ground(&name.name) => (Kind::Ground, Made::Plain),
            ValueExpr::Call { name, .. } if supply(&name.name) => (Kind::Supply, Made::Plain),
            ValueExpr::Call { .. } => part(Made::Plain),
            ValueExpr::Instance { circuit, .. } => {
                let steps: Vec<&str> = circuit.name.split('.').collect();
                let found = self.index.defined(&steps, scope);
                let made = found.map_or(Made::Plain, |found| Made::Of(found[found.len() - 1]));
                (Kind::Instance, made)
            }
            ValueExpr::Ref { name, .. } => {
                let steps: Vec<&str> = name.name.split('.').collect();
                let found = self.index.defined(&steps, scope).and_then(|found| found.last().copied());
                if let Some(symbol) = found {
                    return match self.index.symbols[symbol].kind {
                        Kind::Circuit => (Kind::Instance, Made::Of(symbol)),
                        Kind::PartKind => part(Made::OfKind(symbol)),
                        _ => {
                            let value = ParamValue::Word(name.name.clone());
                            self.told_by(assign, &value, scope)
                        }
                    };
                }
                if ground(&name.name) {
                    return (Kind::Ground, Made::Plain);
                }
                let given = |item: &Item| {
                    matches!(item, Item::Assign(other) if other.name.name == name.name)
                };
                if cw_doc::kind_pins(&name.name, None).is_some() && !items.iter().any(given) {
                    return part(Made::Builtin(name.name.clone(), None));
                }
                (Kind::Alias, Made::Alias(name.name.clone(), scope))
            }
        }
    }

    /// `R1 = 10k`: by the unit, or else by the name.
    fn told_by(&self, assign: &Assign, value: &ParamValue, scope: usize) -> (Kind, Made) {
        let name = &assign.name.name;
        let number = name.strip_prefix(['R', 'C', 'L']);
        let numbered = number.is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()));
        let base = self.index.number(value, scope).and_then(|value| value.base);
        let kind = match (base, if numbered { &name[..1] } else { "" }) {
            (Some(BaseUnit::Volt), _) if !numbered => return (Kind::Supply, Made::Plain),
            (_, "R") => "resistor",
            (_, "C") => "capacitor",
            (_, "L") => "inductor",
            (Some(BaseUnit::Ohm), _) => "resistor",
            (Some(BaseUnit::Farad), _) => "capacitor",
            (Some(BaseUnit::Henry), _) => "inductor",
            _ => return (Kind::Part, Made::Plain),
        };
        (Kind::Part, Made::Builtin(kind.into(), None))
    }

    // ------------------------------------------------------------- uses

    fn text(&self, span: Span) -> String {
        let text = self.texts.get(span.file as usize).map_or("", String::as_str);
        text.get(span.start..span.end).unwrap_or_default().to_string()
    }

    /// The words in a span: names and numbers, and with `quoted` what is in
    /// quotes, without them.
    fn words(&self, span: Span, quoted: bool) -> Vec<(String, Span)> {
        let text = self.text(span);
        let (tokens, _) = lex_file(&text, span.file);
        let at = |found: Span| Span {
            start: span.start + found.start,
            end: span.start + found.end,
            file: span.file,
        };
        tokens
            .into_iter()
            .filter_map(|token| match token {
                Token::Ident { name, span } => Some((name, at(span))),
                Token::Number { span } => Some((text[span.start..span.end].into(), at(span))),
                Token::Str { value, span } if quoted && span.len() == value.len() + 2 => {
                    Some((value, at(Span { start: span.start + 1, end: span.end - 1, ..span })))
                }
                _ => None,
            })
            .collect()
    }

    /// A path to something connected. A name on its own that is nothing else
    /// is a net, where one can be made.
    fn path(&mut self, span: Span, scope: usize, new: bool) {
        let words = self.words(span, false);
        self.steps(&words, scope, new);
    }

    fn steps(&mut self, words: &[(String, Span)], scope: usize, new: bool) {
        let Some(((first, at), rest)) = words.split_first() else { return };
        let known = self.index.thing(first, scope);
        let symbol = match known {
            Some(symbol) => symbol,
            None if new && rest.is_empty() => {
                let symbol = self.symbol(first, Kind::Net, *at, *at, scope);
                self.index.scopes[scope].things.insert(first.clone(), symbol);
                symbol
            }
            None => return,
        };
        let first_use = self.index.symbols[symbol].def == Some(*at);
        self.mark(*at, Target::Symbol(symbol), first_use);
        let mut owner = Target::Symbol(symbol);
        for (step, at) in rest {
            let Target::Symbol(symbol) = owner else { return };
            let Some(next) = self.index.member(symbol, step) else { return };
            self.mark(*at, next.clone(), false);
            owner = next;
        }
    }

    /// A path to a circuit, a kind or a param. Returns whether it is one.
    fn defined(&mut self, words: &[(String, Span)], scope: usize) -> bool {
        let steps: Vec<&str> = words.iter().map(|word| word.0.as_str()).collect();
        let Some(found) = self.index.defined(&steps, scope) else { return false };
        for (symbol, (_, span)) in found.into_iter().zip(words) {
            self.mark(*span, Target::Symbol(symbol), false);
        }
        true
    }

    fn kind(&mut self, span: Span, scope: usize) {
        let words = self.words(span, false);
        if !self.defined(&words, scope)
            && let [(word, span)] = words.as_slice()
            && cw_doc::kind_pins(word, None).is_some()
        {
            self.mark(*span, Target::Kind(word.to_lowercase()), false);
        }
    }

    /// The value of a property, a param or a part, which may be a param.
    fn value(&mut self, value: &ParamValue, from: usize, span: Span, scope: usize) {
        if matches!(value, ParamValue::Word(_)) {
            let words = self.words(Span { start: from, ..span }, false);
            self.defined(&words, scope);
        }
    }

    fn props(&mut self, props: &[Prop], scope: usize) {
        for prop in props {
            self.value(&prop.value, prop.name.span.end, prop.span, scope);
        }
    }

    fn item(&mut self, item: &'a Item, items: &'a [Item], scope: usize) {
        match item {
            Item::Assign(assign) => self.assign(assign, items, scope),
            Item::Connect(connect) => {
                for term in &connect.chain {
                    self.term(term, scope);
                }
            }
            Item::Interface(interface) => {
                for net in &interface.nets {
                    self.path(net.span, scope, true);
                }
            }
            Item::Sheet(sheet) => {
                if let SheetOf::Use(name) = &sheet.of {
                    self.path(name.span, scope, false);
                }
                for item in &sheet.items {
                    match item {
                        SheetItem::Place(place) => self.path(place.part.span, scope, false),
                        SheetItem::Tag(nets, _) | SheetItem::Wire(nets, _) => {
                            nets.iter().for_each(|net| self.path(net.span, scope, false));
                        }
                    }
                }
            }
            Item::NetDecl(NetDecl { name, terms, span }) => {
                self.path(name.span, scope, true);
                if let Some(symbol) = self.index.thing(&name.name, scope)
                    && self.index.symbols[symbol].kind == Kind::Net
                {
                    // This says more than the first use.
                    self.index.symbols[symbol].def = Some(name.span);
                    self.index.symbols[symbol].code = Some(*span);
                    self.mark(name.span, Target::Symbol(symbol), true);
                }
                for term in terms {
                    self.term(term, scope);
                }
            }
            Item::Param(param) => {
                self.value(&param.value, param.name.span.end, param.span, scope);
            }
            Item::Simulate(sim) => self.simulate(sim),
            Item::Project(project) => {
                for ProjectItem::Sim(sim) in &project.body {
                    self.simulate(sim);
                }
            }
            Item::Firmware(firmware) => self.path(firmware.part.span, scope, false),
            Item::Behaviour(behaviour) => self.path(behaviour.part.span, scope, false),
            Item::Fpga(fpga) => {
                self.path(fpga.part.span, scope, false);
                for port in &fpga.ports {
                    self.path(port.net.span, scope, false);
                }
            }
            Item::Test(test) => {
                if self.marking {
                    let (name, span) = (test.name.clone(), test.span);
                    self.index.blocks.push(Block { word: "test", name, span });
                }
                for (_, span, _) in test.names() {
                    self.path(span, scope, false);
                }
            }
            Item::Board(board) => {
                if self.marking {
                    let (name, span) = (board.name.clone(), board.span);
                    self.index.blocks.push(Block { word: "board", name, span });
                }
                for item in &board.items {
                    match item {
                        BoardItem::Place(place) => {
                            self.path(place.part.span, scope, false);
                            self.index.placed.push((scope, place.part.name.clone()));
                        }
                        BoardItem::Route(route) => {
                            for entry in &route.entries {
                                self.path(entry.net.span, scope, false);
                            }
                            // Those of one line are the same for each net.
                            for (i, entry) in route.entries.iter().enumerate() {
                                if i == 0 || route.entries[i - 1].near != entry.near {
                                    entry.near.iter().for_each(|part| self.path(part.span, scope, false));
                                }
                            }
                        }
                        BoardItem::Track(track) => {
                            let pins = track.corners.iter().filter_map(|corner| match &corner.at {
                                Spot::Pin(pin) => Some(pin),
                                Spot::Point(_) => None,
                            });
                            track.net.iter().chain(pins).for_each(|name| self.path(name.span, scope, false));
                        }
                        BoardItem::Label(label) => self.path(label.part.span, scope, false),
                        BoardItem::Via(via) => self.path(via.net.span, scope, false),
                        BoardItem::Plane(plane) => {
                            for net in &plane.nets {
                                self.path(net.span, scope, false);
                            }
                        }
                        BoardItem::Pair(pair) => {
                            for net in &pair.nets {
                                self.path(net.span, scope, false);
                            }
                        }
                        BoardItem::Match(group) => {
                            for net in &group.nets {
                                self.path(net.span, scope, false);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Item::Circuit(_)
            | Item::Part(_)
            | Item::Module(_)
            | Item::Models(_)
            | Item::Import(_) => {}
        }
    }

    fn simulate(&mut self, sim: &SimBlock) {
        if self.marking {
            let block = Block { word: "simulate", name: String::new(), span: sim.span };
            self.index.blocks.push(block);
        }
        for net in &sim.analog {
            self.path(net.span, 0, false);
        }
        for analysis in &sim.analyses {
            // `dc VCC 0V to 5V`: the words that are supplies.
            for (word, span) in self.words(analysis.span, false).into_iter().skip(1) {
                if let Some(rail) = self.index.rails.get(&word).copied() {
                    self.mark(span, Target::Symbol(rail), false);
                }
            }
        }
    }

    fn term(&mut self, term: &Term, scope: usize) {
        match term {
            Term::Net(_) | Term::Pin { .. } => self.path(term.span(), scope, true),
            Term::Call { .. } => {}
            Term::Group { branches, .. } => {
                for term in branches.iter().flatten() {
                    self.term(term, scope);
                }
            }
        }
    }

    fn assign(&mut self, assign: &'a Assign, items: &'a [Item], scope: usize) {
        match &assign.value {
            ValueExpr::Value { value, props, span } => {
                let end = props.first().map_or(span.end, |prop| prop.span.start);
                self.value(value, span.start, Span { end, ..*span }, scope);
                self.props(props, scope);
            }
            ValueExpr::Part { kind, label, props, span, .. } => {
                self.kind(kind.span, scope);
                if let Some(label) = label {
                    let end = props.first().map_or(span.end, |prop| prop.span.start);
                    self.value(label, kind.span.end, Span { end, ..*span }, scope);
                }
                self.props(props, scope);
            }
            ValueExpr::Call { .. } => {}
            ValueExpr::Instance { circuit, args, .. } => {
                let words = self.words(circuit.span, false);
                self.defined(&words, scope);
                let steps: Vec<&str> = circuit.name.split('.').collect();
                let circuit = self.index.defined(&steps, scope).and_then(|f| f.last().copied());
                let inner = circuit.and_then(|circuit| self.index.scope_of(circuit));
                for arg in args {
                    let name = &arg.name;
                    let inner = inner.map(|inner| &self.index.scopes[inner]);
                    let port = inner.and_then(|inner| inner.things.get(&name.name)).copied();
                    let param = inner.and_then(|inner| inner.defs.get(&name.name)).copied();
                    if let Some(symbol) = port.or(param) {
                        self.mark(name.span, Target::Symbol(symbol), false);
                    }
                    if port.is_none() {
                        self.value(&arg.value, name.span.end, arg.span, scope);
                    } else if matches!(arg.value, ParamValue::Word(_)) {
                        self.path(Span { start: name.span.end, ..arg.span }, scope, true);
                    }
                }
            }
            ValueExpr::Ref { name, .. } => {
                let (kind, _) = self.classify(assign, items, scope);
                if kind == Kind::Alias {
                    self.path(name.span, scope, false);
                } else {
                    self.kind(name.span, scope);
                }
            }
        }
    }
}

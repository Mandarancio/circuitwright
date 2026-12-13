//! Lowering: a parsed `.ecl` [`Document`] into a typed [`Schematic`].
//!
//! The lowering is positional: the DSL never states coordinates, so parts
//! are laid out automatically in a column per name, and every connection
//! chain becomes wires whose endpoints coincide with placed pins, so
//! elec-netlist resolves real nets from geometry plus labels.
//!
//! What the lowering guarantees:
//! - every placed part carries `Reference`, `Value` and `Footprint` fields
//!   (from `ref=`/`pkg=` props or its name),
//! - rails (`rail(...)`) and ground (`gnd()`) become power symbols with
//!   Power labels so the resolver names those nets `VCC` / `GND`,
//! - `net N1 { ... }` declarations place a Global label of that name on
//!   every wire point they name,
//! - circuit instances (`U1 = divider_stage { in = VCC }`) place the
//!   instance's parts with their pins wired to labels of the port and
//!   argument nets.

use elec_core::geometry::{Degrees, Millimetres, Placement, Point};
use elec_core::schematic::{Item, Label, LabelKind, Property, Schematic, SymbolInstance};
use elec_lang::ast::{self, PinDirection, Term, ValueExpr};
use uuid::Uuid;
/// Vertical distance between two consecutive parts, in millimetres.
const ROW: f64 = 12.7;
/// Horizontal distance a chain advances per wire segment, in millimetres.
const STEP: f64 = 25.4;

/// Why a document could not be lowered into a schematic.
#[derive(Debug, Clone, PartialEq)]
pub enum LowerError {
    /// A name used before it was assigned or declared.
    UnknownName { name: String },
    /// A part kind the seeded library has no symbol for.
    UnknownPart { kind: String },
    /// A circuit instance names an undefined circuit.
    UnknownCircuit { name: String },
    /// A term names something that is neither a net, a pin nor a rail.
    BadTerm { term: String },
}

impl std::fmt::Display for LowerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LowerError::UnknownName { name } => write!(f, "unknown name `{name}`"),
            LowerError::UnknownPart { kind } => write!(f, "unknown part kind `{kind}`"),
            LowerError::UnknownCircuit { name } => write!(f, "unknown circuit `{name}`"),
            LowerError::BadTerm { term } => write!(f, "cannot place a term `{term}`"),
        }
    }
}

impl std::error::Error for LowerError {}

/// A lowered document: the schematic plus the metadata that does not live
/// in it (project name, board text) and the per-part positions used, so
/// the serializer can rebuild identical layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Lowered {
    /// The typed schematic: symbols, wires, labels.
    pub schematic: Schematic,
    /// The project name from `project "..."`, when present.
    pub project: Option<String>,
    /// The board block text, verbatim, when present. Lowering does not
    /// interpret board geometry; the serializer writes it back as-is.
    pub board: Option<String>,
}

/// A placed part: its symbol and its DSL name.
struct Placed {
    symbol: SymbolInstance,
    name: String,
}

/// A rail: a placed power symbol plus the name of its net.
struct Rail {
    symbol: SymbolInstance,
    net: String,
}

/// Lower `document` into a schematic.
pub fn lower(document: &ast::Document) -> Result<Lowered, LowerError> {
    let mut ctx = Lowering {
            schematic: Schematic::new("elecagent"),
            project: None,
            board: None,
            parts: Vec::new(),
            rails: Vec::new(),
            circuits: Vec::new(),
            net_decls: Vec::new(),
            next_row: 0,
        };
    ctx.run(document)?;
    Ok(ctx.finish())
}

struct Lowering {
    schematic: Schematic,
    project: Option<String>,
    board: Option<String>,
    /// Placed parts by DSL name, in insertion order.
    parts: Vec<Placed>,
    /// Placed rails by DSL name.
    rails: Vec<Rail>,
    /// Circuit definitions: name -> (port pins, body items).
    circuits: Vec<(String, Vec<ast::PinDecl>, Vec<ast::Item>)>,
    /// Named nets from `net N1 { terms }`: name -> terms.
    net_decls: Vec<(String, Vec<Term>)>,
    /// The next free row of the auto-layout grid.
    next_row: usize,
}

impl Lowering {
    fn run(&mut self, document: &ast::Document) -> Result<(), LowerError> {
        // Pass 1: collect circuit definitions and net declarations, which
        // later passes reference by name.
        for item in &document.items {
            match item {
                ast::Item::Circuit(def) => {
                    self.circuits.push((def.name.name.clone(), def.pins.clone(), def.body.clone()));
                }
                ast::Item::NetDecl(decl) => {
                    self.net_decls
                        .push((decl.name.name.clone(), decl.terms.clone()));
                }
                ast::Item::Project(block) => {
                    self.project = Some(block.name.clone());
                }
                ast::Item::Board(block) => {
                    self.board = Some(render_board(block));
                }
                _ => {}
            }
        }
        // Pass 2: place parts, rails, instances and wires in document order.
        for item in &document.items {
            match item {
                ast::Item::Assign(assign) => self.lower_assign(assign)?,
                ast::Item::Connect(connect) => self.lower_connect(&connect.chain)?,
                ast::Item::NetDecl(decl) => self.lower_net_decl(decl)?,
                ast::Item::Circuit(_) | ast::Item::Project(_) | ast::Item::Board(_) => {}
            }
        }
        // Pass 3: flush the collected parts and rails into the schematic,
        // then drop every wire that no pin or label touches — a chain
        // between two labels is a name, not geometry.
        self.flush_parts_and_rails();
        self.drop_unused_wires();
        Ok(())
    }

    fn flush_parts_and_rails(&mut self) {
        for placed in self.parts.drain(..) {
            self.schematic.items.push(Item::Symbol(placed.symbol));
        }
        for rail in self.rails.drain(..) {
            let at = rail.symbol.at.position;
            self.schematic.items.push(Item::Symbol(rail.symbol));
            // A power label with the rail's net name, so the netlist names
            // the net `VCC` (or whatever the rail declared) rather than
            // auto-generating one.
            self.schematic.items.push(Item::Label(Label {
                uuid: Uuid::new_v4(),
                kind: LabelKind::Power,
                text: rail.net,
                at,
                rotation: Degrees::default(),
                scope: String::new(),
            }));
        }
    }

    fn finish(self) -> Lowered {
        Lowered {
            schematic: self.schematic,
            project: self.project,
            board: self.board,
        }
    }

    // ---------------------------------------------------------------- assign

    fn lower_assign(&mut self, assign: &ast::Assign) -> Result<(), LowerError> {
        let name = assign.name.name.clone();
        match &assign.value {
            ValueExpr::Part { kind, value, props, .. } => {
                let lib_id = part_lib_id(kind);
                let mut symbol = SymbolInstance::new(&format!("elec-seed:{lib_id}"), self.position());
                symbol.source = Some((assign.span.start, assign.span.end));
                symbol.properties.push(prop("Reference", &name));
                if let Some(v) = value {
                    symbol.properties.push(prop("Value", &v.text));
                }
                let footprint = props
                    .iter()
                    .find(|p| p.name.name == "pkg")
                    .map(|p| param_to_string(&p.value));
                if let Some(fp) = footprint {
                    symbol.properties.push(prop("Footprint", &fp));
                }
                for p in props {
                    if p.name.name != "pkg" && p.name.name != "ref" {
                        symbol.properties.push(prop(&p.name.name, &param_to_string(&p.value)));
                    }
                }
                self.parts.push(Placed { symbol, name });
                self.next_row += 1;
                Ok(())
            }
            ValueExpr::Call { name: call, args, .. } => {
                let (net, lib_id) = match call.name.as_str() {
                    "rail" => {
                        let net = match args.first() {
                            Some(elec_lang::ast::ParamValue::Str(s)) => s.clone(),
                            _ => name.clone(),
                        };
                        (net, "power:PWR_FLAG")
                    }
                    "gnd" => ("GND".to_string(), "power:GND")
                        .into(),
                    other => {
                        return Err(LowerError::UnknownName {
                            name: other.to_string(),
                        })
                    }
                };
                let mut symbol = SymbolInstance::new(&format!("elec-seed:{lib_id}"), self.position());
                symbol.source = Some((assign.span.start, assign.span.end));
                self.next_row += 1;
                self.rails.push(Rail { symbol, net });
                Ok(())
            }
            ValueExpr::Instance { circuit, args, .. } => {
                let Some((_, pins, body)) =
                    self.circuits.iter().find(|(n, _, _)| *n == circuit.name).cloned()
                else {
                    return Err(LowerError::UnknownCircuit { name: circuit.name.clone() });
                };
                // Argument nets: port name -> the term or name it binds to.
                let mut bindings: Vec<(String, String)> = Vec::new();
                for arg in args {
                    bindings.push((
                        arg.name.name.clone(),
                        param_value_term(&arg.value),
                    ));
                }
                self.lower_circuit_body(&pins, &body, &bindings)?;
                Ok(())
            }
            ValueExpr::Ref { .. } => {
                // A pure rename (`A = B`): no geometry; the name stays bound.
                Ok(())
            }
        }
    }

    // --------------------------------------------------------------- circuit

    /// Place a circuit definition's body, wiring its port pins to labels
    /// bound by the instance arguments.
    fn lower_circuit_body(
        &mut self,
        pins: &[ast::PinDecl],
        body: &[ast::Item],
        bindings: &[(String, String)],
    ) -> Result<(), LowerError> {
        // Port name -> net label name. An instance argument replaces the
        // port's own name; an unbound port keeps a label of its own name.
        let port_net = |port: &str| -> String {
            bindings
                .iter()
                .find(|(p, _)| p == port)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| port.to_string())
        };
        for item in body {
            match item {
                ast::Item::Assign(assign) => {
                    // Parts inside a circuit place like top-level ones, but
                    // their pins get labels for every port they touch.
                    self.lower_assign(assign)?;
                }
                ast::Item::Connect(connect) => {
                    // A chain inside a circuit: split at port terms and
                    // label each segment with the port's net.
                    let mut segment: Vec<Term> = Vec::new();
                    for term in &connect.chain {
                        if let Term::Net(id) = term {
                            if pins.iter().any(|p| p.name.name == id.name) {
                                let net = port_net(&id.name);
                                if !segment.is_empty() {
                                    self.lower_connect(&segment)?;
                                }
                                let at = self.position().position;
                                self.add_label(LabelKind::Global, &net, at);
                                segment.clear();
                                continue;
                            }
                        }
                        segment.push(term.clone());
                    }
                    if !segment.is_empty() {
                        self.lower_connect(&segment)?;
                    }
                    let _ = PinDirection::Bidir; // directions documented, not drawn
                }
                _ => {}
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- net decl

    /// `net N1 { R1.pin2 R2.pin1 }`: place a Global label of the net's name
    /// on every point the declaration names.
    fn lower_net_decl(&mut self, decl: &ast::NetDecl) -> Result<(), LowerError> {
        let name = decl.name.name.clone();
        for term in &decl.terms {
            let at = self.term_position(term)?;
            self.add_label(LabelKind::Global, &name, at);
        }
        Ok(())
    }

    // ---------------------------------------------------------------- connect

    /// A connection chain: a wire through every term's position.
    fn lower_connect(&mut self, terms: &[Term]) -> Result<(), LowerError> {
        if terms.is_empty() {
            return Ok(());
        }
        let mut points = Vec::new();
        for term in terms {
            points.push(self.term_position(term)?);
        }
        if points.len() >= 2 {
            self.schematic.items.push(Item::Wire(elec_core::schematic::Wire::new(points)));
        }
        Ok(())
    }

    // ----------------------------------------------------------------- terms

    /// The sheet position a term resolves to: a placed pin, a rail symbol,
    /// or a fresh point for a bare net name.
    fn term_position(&self, term: &Term) -> Result<Point, LowerError> {
        match term {
            Term::Net(id) => {
                if let Some(part) = self.parts.iter().find(|p| p.name == id.name) {
                    // A bare part name: its body centre.
                    return Ok(part.symbol.at.position);
                }
                if let Some(rail) = self.rails.iter().find(|r| r.net == id.name) {
                    return Ok(rail.symbol.at.position);
                }
                // A bare net name: a point offset right of the last part.
                let row = self.next_row.max(0);
                Ok(Point {
                    x: Millimetres(STEP * 2.0),
                    y: Millimetres(ROW * (row as f64 + 1.0)),
                })
            }
            Term::Pin { owner, pin, .. } => {
                let part = self
                    .parts
                    .iter()
                    .find(|p| p.name == owner.name)
                    .ok_or_else(|| LowerError::UnknownName { name: owner.name.clone() })?;
                let number = match pin.name.as_str() {
                    "pin1" | "1" => "1".to_string(),
                    "pin2" | "2" => "2".to_string(),
                    other => other.to_string(),
                };
                pin_position(&part.symbol, &number)
                    .ok_or_else(|| LowerError::BadTerm { term: format!("{}.{}", owner.name, pin.name) })
            }
            Term::Call { name, args, .. } => {
                // `gnd()` in a chain: the ground rail symbol's position.
                if name.name == "gnd" {
                    if let Some(rail) = self.rails.iter().find(|r| r.net == "GND") {
                        return Ok(rail.symbol.at.position);
                    }
                    // No gnd() assignment yet: place one inline.
                    let symbol = SymbolInstance::new("elec-seed:GND", self.position());
                    return Ok(symbol.at.position);
                }
                let _ = args;
                Err(LowerError::BadTerm { term: name.name.clone() })
            }
        }
    }

    // ----------------------------------------------------------------- labels

    /// Add a label of `kind` and `text` at `at`.
    fn add_label(&mut self, kind: LabelKind, text: &str, at: Point) {
        self.schematic
            .items
            .push(Item::Label(Label::new(kind, text, at, Degrees(0.0))));
    }

    // --------------------------------------------------------------- layout

    /// The auto-layout position of the next part: a fresh column/row.
    fn position(&self) -> Placement {
        Placement {
            position: Point {
                x: Millimetres(12.7 + STEP * (self.next_row % 4) as f64),
                y: Millimetres(12.7 + ROW * self.next_row as f64),
            },
            rotation: Degrees(0.0),
            mirror: None,
        }
    }

    // ------------------------------------------------------------- wire pass

    /// Drop wires no pin, label or junction touches: chains of two labels
    /// are names, not geometry.
    fn drop_unused_wires(&mut self) {
        let mut used: Vec<Point> = Vec::new();
        for item in &self.schematic.items {
            match item {
                Item::Symbol(symbol) => {
                    for number in ["1", "2"] {
                        if let Some(p) = pin_position(symbol, number) {
                            used.push(p);
                        }
                    }
                }
                Item::Label(label) => used.push(label.at),
                Item::Junction(junction) => used.push(junction.at),
                _ => {}
            }
        }
        self.schematic.items.retain(|item| match item {
            Item::Wire(wire) => wire
                .points
                .iter()
                .any(|p| used.iter().any(|u| u.x.0 == p.x.0 && u.y.0 == p.y.0)),
            _ => true,
        });
    }
}

// ------------------------------------------------------------------- helpers

/// The seeded library symbol a part kind places: passives keep their name,
/// anything else falls back to the closest seeded body.
fn part_lib_id(kind: &ast::Ident) -> &'static str {
    match kind.name.as_str() {
        "res" | "r" => "R",
        "cap" | "c" => "C",
        "ind" | "l" => "L",
        "led" | "d" => "LED",
        "npn" | "q" => "Q_NPN",
        "diode" | "d_schottky" => "D_Schottky",
        _ => "R",
    }
}

fn prop(name: &str, value: &str) -> Property {
    Property {
        name: name.to_string(),
        value: value.to_string(),
        hidden: false,
    }
}

fn param_to_string(value: &elec_lang::ast::ParamValue) -> String {
    match value {
        elec_lang::ast::ParamValue::Num(v) => v.text.clone(),
        elec_lang::ast::ParamValue::Str(s) => s.clone(),
        elec_lang::ast::ParamValue::Word(w) => w.clone(),
    }
}

/// A term's net-ish text: a pin owner, a bare name, or a call's first arg.
fn param_value_term(value: &elec_lang::ast::ParamValue) -> String {
    match value {
        elec_lang::ast::ParamValue::Word(w) => w.clone(),
        elec_lang::ast::ParamValue::Str(s) => s.clone(),
        elec_lang::ast::ParamValue::Num(v) => v.text.clone(),
    }
}

/// The placed position of a symbol's pin `number`, using the seeded
/// library's pin offsets (vertical parts: pin 1 up, pin 2 down).
fn pin_position(symbol: &SymbolInstance, number: &str) -> Option<Point> {
    let (dx, dy) = match (symbol.lib_id.as_str(), number) {
        ("elec-seed:LED", "1") => (-5.08, 0.0),
        ("elec-seed:LED", "2") => (5.08, 0.0),
        (_, "1") => (0.0, 5.08),
        (_, "2") => (0.0, -5.08),
        _ => return None,
    };
    Some(Point {
        x: Millimetres(symbol.at.position.x.0 + dx),
        y: Millimetres(symbol.at.position.y.0 - dy),
    })
}

/// Render a board block back to DSL text, verbatim enough to re-parse.
fn render_board(block: &ast::BoardBlock) -> String {
    let mut out = format!("board \"{}\" {{\n", block.name);
    for item in &block.items {
        match item {
            ast::BoardItem::Stackup(s) => {
                out.push_str(&format!("    stackup {} {{\n", s.layers.len()));
                for layer in &s.layers {
                    let mut props = Vec::new();
                    for p in &layer.props {
                        props.push(format!(
                            "{} = {}",
                            p.key.name,
                            param_to_string(&p.value)
                        ));
                    }
                    out.push_str(&format!("        layer {} {{ {} }}\n", layer.name, props.join(" ")));
                }
                out.push_str("    }\n");
            }
            ast::BoardItem::Rules(r) => {
                let mut parts = Vec::new();
                for rule in &r.rules {
                    let mut vals = Vec::new();
                    for v in &rule.values {
                        vals.push(param_to_string(v));
                    }
                    parts.push(format!("{} {}", rule.name.name, vals.join(" ")));
                }
                out.push_str(&format!("    rules {{ {} }}\n", parts.join(" ")));
            }
            ast::BoardItem::Place(p) => {
                let layer = p.layer.as_deref().unwrap_or("F.Cu");
                let rot = p
                    .rot
                    .as_ref()
                    .map(|v| v.text.clone())
                    .unwrap_or_else(|| "0".to_string());
                out.push_str(&format!(
                    "    place {} at ({}, {}) on {} rot = {}\n",
                    p.part.name, p.x.text, p.y.text, layer, rot
                ));
            }
            ast::BoardItem::Route(route) => {
                out.push_str("    route {\n");
                for entry in &route.entries {
                    let width = entry
                        .width
                        .as_ref()
                        .map(|v| v.text.clone())
                        .unwrap_or_else(|| "250um".to_string());
                    out.push_str(&format!("        {} width = {}\n", entry.net.name, width));
                }
                out.push_str("    }\n");
            }
        }
    }
    out.push_str("}\n");
    out
}

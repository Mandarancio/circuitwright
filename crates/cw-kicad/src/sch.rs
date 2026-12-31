//! Reader and writer for KiCad 10 schematic files (`.kicad_sch`).

use std::borrow::Cow;
use crate::sexpr::{Number, ParseError, Sexp};
use cw_core::geometry::{Degrees, Millimetres, Mirror, Placement, Point, Size};
use cw_core::schematic::{
    Bus, BusEntry, Item, Junction, Label, LabelKind, NoConnect, PinInstance, Property, Schematic,
    Sheet, SheetPin, SheetPinDirection, SymbolInstance, SymbolInstanceRef, Text, Wire,
    is_ground,
};
use uuid::Uuid;

/// The `(version ...)` value KiCad 10 writes in `.kicad_sch` files.
///
/// Read from `fixtures/kicad-10/divider.kicad_sch`, a file saved by the
/// installed kicad-cli 10.0.8 with `kicad-cli sch upgrade`; never guessed.
pub const KICAD10_VERSION: u32 = 20260306;

/// The format of the files with symbols.
const LIBRARY_VERSION: u32 = 20241209;

/// A library symbol embedded in a schematic's `lib_symbols`.
#[derive(Debug, Clone, PartialEq)]
pub struct LibSymbol {
    /// Library identifier, such as `Device:R`.
    pub lib_id: String,
    /// `Some` when this is a power symbol, with the scope of the net it names.
    pub power: Option<PowerScope>,
    /// The drawing of its body: every graphic of every unit, in file order.
    pub graphics: Vec<Graphic>,
    pub pins: Vec<LibPin>,
    /// Whether the pins' numbers are drawn beside them.
    pub pin_numbers: bool,
    /// Whether the pins' names are drawn inside the body.
    pub pin_names: bool,
    /// How far in from the body's edge a pin name starts.
    pub pin_name_offset: Millimetres,
}

/// One graphic of a library symbol's body, in library coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Graphic {
    pub shape: Shape,
    pub fill: Fill,
    /// Unit the graphic belongs to; 0 for those shared by every unit.
    pub unit: u32,
    /// Body style the graphic belongs to; 0 for those of every style.
    pub body_style: u32,
}

/// The outline of a library symbol's body, in library coordinates, where
/// `y` grows upwards: a placed symbol draws it with `y` negated.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A rectangle from one corner to its opposite.
    Rectangle {
        start: Point,
        end: Point,
    },
    /// A line through the points: two make a segment, one a dot.
    Polyline(Vec<Point>),
    Circle {
        centre: Point,
        radius: Millimetres,
    },
    /// An arc through its start, a point on it and its end.
    Arc {
        start: Point,
        mid: Point,
        end: Point,
    },
    /// A cubic Bézier from `start` to `end`, bending towards `control_a`
    /// and `control_b`.
    Bezier {
        start: Point,
        control_a: Point,
        control_b: Point,
        end: Point,
    },
}

/// Whether, and how, a closed graphic is painted inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    None,
    /// With the outline's colour.
    Outline,
    /// With the body's background colour.
    Background,
}

/// The scope of the net a power symbol names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerScope {
    /// Joins nets across the whole design; KiCad writes `(power global)`.
    Global,
    /// Joins nets within its own sheet only; KiCad writes `(power local)`.
    Local,
}

/// The electrical type of a library pin, as KiCad writes it after `pin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinType {
    Input,
    Output,
    Bidirectional,
    TriState,
    Passive,
    Free,
    Unspecified,
    PowerIn,
    PowerOut,
    OpenCollector,
    OpenEmitter,
    NoConnect,
}

impl PinType {
    /// The word KiCad writes for the type.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Bidirectional => "bidirectional",
            Self::TriState => "tri_state",
            Self::Passive => "passive",
            Self::Free => "free",
            Self::Unspecified => "unspecified",
            Self::PowerIn => "power_in",
            Self::PowerOut => "power_out",
            Self::OpenCollector => "open_collector",
            Self::OpenEmitter => "open_emitter",
            Self::NoConnect => "no_connect",
        }
    }

    /// The type a written word names; `None` for any other word.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "input" => Self::Input,
            "output" => Self::Output,
            "bidirectional" => Self::Bidirectional,
            "tri_state" => Self::TriState,
            "passive" => Self::Passive,
            "free" => Self::Free,
            "unspecified" => Self::Unspecified,
            "power_in" => Self::PowerIn,
            "power_out" => Self::PowerOut,
            "open_collector" => Self::OpenCollector,
            "open_emitter" => Self::OpenEmitter,
            "no_connect" => Self::NoConnect,
            _ => return None,
        })
    }
}

/// A pin of a library symbol, in library coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct LibPin {
    pub number: String,
    pub name: String,
    pub pin_type: PinType,
    pub at: Placement,
    pub length: Millimetres,
    /// Unit the pin belongs to; 0 for pins shared by every unit.
    pub unit: u32,
    pub body_style: u32,
}

/// The contents of one `.kicad_sch` file.
#[derive(Debug, Clone, PartialEq)]
pub struct SchematicFile {
    pub document: Schematic,
    pub lib_symbols: Vec<LibSymbol>,
    /// For each power label, the references its power symbol carries under
    /// every sheet path that instantiates this file, in file order.
    pub power_references: Vec<PowerReferences>,
}

/// The references of one power symbol, which a file placed more than once
/// carries once per sheet path; KiCad reports annotation errors without them.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerReferences {
    /// The UUID of the label the power symbol was read as.
    pub label: Uuid,
    pub instances: Vec<SymbolInstanceRef>,
}

/// Why a schematic could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    Parse(ParseError),
    /// No top-level `(kicad_sch ...)` expression.
    NotASchematic,
    /// A file of a format version other than [`KICAD10_VERSION`].
    UnsupportedVersion(u32),
    /// A required `(name ...)` child is absent.
    Missing(&'static str),
    /// A child whose value could not be used.
    Invalid {
        what: &'static str,
        value: String,
    },
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(error) => write!(f, "{error}"),
            Self::NotASchematic => {
                write!(f, "not a KiCad schematic: no (kicad_sch ...) expression")
            }
            Self::UnsupportedVersion(found) => write!(
                f,
                "unsupported KiCad schematic format version {found} (expected {KICAD10_VERSION})"
            ),
            Self::Missing(name) => write!(f, "missing ({name})"),
            Self::Invalid { what, value } => write!(f, "invalid {what}: `{value}`"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<ParseError> for ReadError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

/// Reads a KiCad 10 schematic: one sheet of a design.
///
/// The items of a further sheet, such as the file a [`Sheet`] names, are read
/// with a call of their own. A placed power symbol is read as a label of kind
/// [`LabelKind::Power`] whose text is the symbol's `Value`, the way KiCad
/// names the net; its `#PWR` references are kept in [`SchematicFile::power_references`].
/// Constructs the model has no item for, such as netclass flags, title blocks
/// and the page numbers in `sheet_instances`, are skipped.
pub fn read_schematic(input: &str) -> Result<SchematicFile, ReadError> {
    let exprs = crate::sexpr::parse(input)?;
    let root = exprs
        .iter()
        .find(|expr| head(expr) == Some("kicad_sch"))
        .map(items)
        .ok_or(ReadError::NotASchematic)?;

    let version = count(child(root, "version")?, "version")?;
    if version != KICAD10_VERSION {
        return Err(ReadError::UnsupportedVersion(version));
    }
    let uuid = uuid_of(root)?;
    let generator = text(child(root, "generator")?, 1)?;
    let document = Schematic {
        uuid,
        version,
        generator: generator.to_owned(),
        items: Vec::new(),
    };
    let mut file = SchematicFile {
        document,
        lib_symbols: Vec::new(),
        power_references: Vec::new(),
    };

    // Library symbols first: they decide which placed symbols are power
    // symbols, wherever they appear in the file.
    if let Some(libs) = root.iter().find(|node| head(node) == Some("lib_symbols")) {
        file.lib_symbols = lib_symbols(items(libs))?;
    }

    for node in root {
        let list = items(node);
        let item = match head(node) {
            Some("symbol") => {
                let instance = symbol(list)?;
                if is_power_symbol(&file.lib_symbols, &instance.lib_id) {
                    file.power_references.push(PowerReferences {
                        label: instance.uuid,
                        instances: instance.instances.clone(),
                    });
                }
                placed_symbol(&file.lib_symbols, instance)?
            }
            Some("wire") => Item::Wire(wire(list)?),
            Some("bus") => Item::Bus(bus(list)?),
            Some("bus_entry") => Item::BusEntry(bus_entry(list)?),
            Some("junction") => Item::Junction(junction(list)?),
            Some("no_connect") => Item::NoConnect(no_connect(list)?),
            Some("label") => Item::Label(label(list, LabelKind::Local)?),
            Some("global_label") => Item::Label(label(list, LabelKind::Global)?),
            Some("hierarchical_label") => Item::Label(label(list, LabelKind::Hierarchical)?),
            Some("sheet") => Item::Sheet(sheet(list)?),
            Some("text") => Item::Text(text_item(list)?),
            _ => continue,
        };
        file.document.items.push(item);
    }
    Ok(file)
}

/// Writes a KiCad 10 schematic: the inverse of [`read_schematic`].
///
/// The `(version)` and `(generator)` fields are the document's own, so a new
/// document must carry [`KICAD10_VERSION`] to be a KiCad 10 file. Items are
/// written in document order, each with the syntax kicad-cli 10.0.8 writes.
/// What the model does not keep is written in a fixed form: field positions,
/// font effects and label shapes (`input` for a global one, KiCad's own
/// default, whose flag points to the wire, else `passive`). A label of kind
/// [`LabelKind::Power`] is written as the power symbol KiCad expects: library
/// symbol `power:<text>`, one pin `1` whose UUID is the label's with its top
/// bit flipped, and the references in [`SchematicFile::power_references`] or,
/// for a label without any, reference `#PWR0n` numbered in document order
/// under the sheet's own path. When the file's
/// library has no such power symbol, a minimal global one is written too.
pub fn write_schematic(file: &SchematicFile) -> String {
    let doc = &file.document;
    let mut libs = file.lib_symbols.clone();
    for item in &doc.items {
        if let Item::Label(label) = item
            && label.kind == LabelKind::Power
            && !libs
                .iter()
                .any(|lib| lib.lib_id == power_lib_id(&label.text))
        {
            libs.push(power_lib_symbol(&label.text));
        }
    }
    let mut root = vec![
        sym("kicad_sch"),
        list([sym("version"), whole(doc.version)]),
        list([sym("generator"), string(&doc.generator)]),
        list([sym("uuid"), string(&doc.uuid.to_string())]),
        list([sym("paper"), string(paper(doc))]),
        list(
            [sym("lib_symbols")]
                .into_iter()
                .chain(libs.iter().map(lib_symbol_node)),
        ),
    ];
    let mut power = 0;
    for item in &doc.items {
        for part in segments(item).iter() {
            root.push(item_node(part, file, &mut power));
        }
    }
    root.push(list([
        sym("sheet_instances"),
        list([sym("path"), string("/"), list([sym("page"), string("1")])]),
    ]));
    crate::sexpr::write(&[Sexp::List(root)])
}

/// The smallest sheet of paper that everything is on. What is far to the
/// right or below is still in the file.
fn paper(doc: &Schematic) -> &'static str {
    /// Room for the frame, and for what a symbol is wide.
    const EDGE: f64 = 20.0;
    let points = doc.items.iter().flat_map(|item| match item {
        Item::Symbol(symbol) => vec![symbol.at.position],
        Item::Wire(wire) => wire.points.clone(),
        Item::Label(label) => vec![label.at],
        _ => Vec::new(),
    });
    let far = points.fold((0.0, 0.0), |far: (f64, f64), at| (far.0.max(at.x.0), far.1.max(at.y.0)));
    [("A4", 297.0, 210.0), ("A3", 420.0, 297.0), ("A2", 594.0, 420.0), ("A1", 841.0, 594.0)]
        .iter()
        .find(|paper| far.0 + EDGE <= paper.1 && far.1 + EDGE <= paper.2)
        .map_or(if far == (0.0, 0.0) { "A4" } else { "A0" }, |paper| paper.0)
}

/// `item` as KiCad takes it: its wires and buses go from one point to one
/// other, and a file with a bent one does not load. The first segment keeps
/// the UUID, and the others get ones made from it.
fn segments(item: &Item) -> Cow<'_, [Item]> {
    let (id, points) = match item {
        Item::Wire(wire) if wire.points.len() > 2 => (wire.uuid, &wire.points),
        Item::Bus(bus) if bus.points.len() > 2 => (bus.uuid, &bus.points),
        _ => return Cow::Borrowed(std::slice::from_ref(item)),
    };
    let segment = |(index, ends): (usize, &[Point])| {
        let mut part = item.clone();
        let next = Uuid::from_u128(id.as_u128() ^ ((index as u128) << 64));
        match &mut part {
            Item::Wire(wire) => (wire.uuid, wire.points) = (next, ends.to_vec()),
            Item::Bus(bus) => (bus.uuid, bus.points) = (next, ends.to_vec()),
            _ => {}
        }
        part
    };
    points.windows(2).enumerate().map(segment).collect()
}

/// The library identifier of the power symbol naming `net`.
fn power_lib_id(net: &str) -> String {
    format!("power:{net}")
}

/// A global power symbol whose only pin, `1`, sits at the origin.
fn power_lib_symbol(net: &str) -> LibSymbol {
    LibSymbol {
        lib_id: power_lib_id(net),
        power: Some(PowerScope::Global),
        graphics: Vec::new(),
        pins: vec![LibPin {
            number: "1".into(),
            name: String::new(),
            // only a power-in pin lets KiCad name the net after the symbol
            pin_type: PinType::PowerIn,
            at: Placement {
                position: Point {
                    x: Millimetres(0.0),
                    y: Millimetres(0.0),
                },
                rotation: Degrees(0.0),
                mirror: None,
            },
            length: Millimetres(0.0),
            unit: 1,
            body_style: 1,
        }],
        pin_numbers: false,
        pin_names: false,
        pin_name_offset: Millimetres(0.0),
    }
}

/// A power label as the symbol KiCad saves it as.
fn power_symbol_node(file: &SchematicFile, label: &Label, number: usize) -> Sexp {
    let instances = file
        .power_references
        .iter()
        .find(|refs| refs.label == label.uuid)
        .map(|refs| refs.instances.clone())
        .filter(|instances| !instances.is_empty())
        .unwrap_or_else(|| {
            vec![SymbolInstanceRef {
                project: String::new(),
                path: format!("/{}", file.document.uuid),
                reference: format!("#PWR{number:02}"),
                unit: 1,
            }]
        });
    // the reference under the first path is the one the symbol's field shows
    let reference = instances[0].reference.clone();
    let mut node = vec![
        sym("symbol"),
        list([sym("lib_id"), string(&power_lib_id(&label.text))]),
        at_node(label.at.x, label.at.y, label.rotation),
    ];
    node.extend(symbol_flags(1, 1, true, true, false));
    node.push(uuid(label.uuid));
    node.push(named_property("Reference", &reference, true));
    // the name goes at the far end of the symbol, a ground's below it
    let far = if is_ground(&label.text) { 3.81 } else { -3.81 };
    // Beside one that lies there is the whole name between.
    let quarter = (label.rotation.0 / 90.0).round() as i32;
    let beside = far + f64::signum(far) * 0.5 * label.text.chars().count() as f64;
    let (x, y, angle) = match quarter.rem_euclid(4) {
        0 => (0.0, far, 0.0),
        1 => (beside, 0.0, 90.0),
        2 => (0.0, -far, 0.0),
        _ => (-beside, 0.0, 90.0),
    };
    let name_at = (Millimetres(label.at.x.0 + x), Millimetres(label.at.y.0 + y));
    node.push(list([
        sym("property"),
        string("Value"),
        string(&label.text),
        at_node(name_at.0, name_at.1, Degrees(angle)),
        effects(),
    ]));
    node.push(list([
        sym("pin"),
        string("1"),
        uuid(power_pin_uuid(label.uuid)),
    ]));
    node.push(instances_node(&instances));
    list(node)
}

/// The UUID of the one pin of the power symbol a label became. Derived, so
/// writing twice gives the same file; the top bit of a random v4 UUID is
/// free, and version and variant are left as they are.
fn power_pin_uuid(label: Uuid) -> Uuid {
    Uuid::from_u128(label.as_u128() ^ 0x8000_0000_0000_0000_0000_0000_0000_0000)
}

fn symbol_node(symbol: &SymbolInstance, lib: Option<&LibSymbol>) -> Sexp {
    let mut node = vec![
        sym("symbol"),
        list([sym("lib_id"), string(&symbol.lib_id)]),
        at_node(
            symbol.at.position.x,
            symbol.at.position.y,
            symbol.at.rotation,
        ),
    ];
    if let Some(mirror) = symbol.at.mirror {
        node.push(list([
            sym("mirror"),
            sym(match mirror {
                Mirror::X => "x",
                Mirror::Y => "y",
            }),
        ]));
    }
    node.extend(symbol_flags(
        symbol.unit,
        symbol.body_style,
        symbol.in_bom,
        symbol.on_board,
        symbol.dnp,
    ));
    node.push(uuid(symbol.uuid));
    for property in &symbol.properties {
        node.push(property_node(property, symbol, lib));
    }
    for pin in &symbol.pins {
        node.push(list([sym("pin"), string(&pin.number), uuid(pin.uuid)]));
    }
    if !symbol.instances.is_empty() {
        node.push(instances_node(&symbol.instances));
    }
    list(node)
}

/// A `(name yes|no)` flag.
fn yes_no(name: &str, value: bool) -> Sexp {
    list([sym(name), sym(if value { "yes" } else { "no" })])
}

/// `(unit n) (body_style n)` and the flags every symbol in a KiCad 10 file
/// carries, `exclude_from_sim` being the one the model does not keep.
fn symbol_flags(unit: u32, body_style: u32, in_bom: bool, on_board: bool, dnp: bool) -> [Sexp; 6] {
    [
        list([sym("unit"), whole(unit)]),
        list([sym("body_style"), whole(body_style)]),
        yes_no("exclude_from_sim", false),
        yes_no("in_bom", in_bom),
        yes_no("on_board", on_board),
        yes_no("dnp", dnp),
    ]
}

/// `(instances (project "P" (path "/x" (reference "R") (unit 1)) ...))`,
/// grouping the references of one project as KiCad writes them.
fn instances_node(instances: &[SymbolInstanceRef]) -> Sexp {
    let mut projects: Vec<Sexp> = Vec::new();
    for instance in instances {
        let path = list([
            sym("path"),
            string(&instance.path),
            list([sym("reference"), string(&instance.reference)]),
            list([sym("unit"), whole(instance.unit)]),
        ]);
        match projects.last_mut() {
            Some(Sexp::List(project))
                if project.first() == Some(&sym("project"))
                    && project.get(1) == Some(&string(&instance.project)) =>
            {
                project.push(path)
            }
            _ => projects.push(list([sym("project"), string(&instance.project), path])),
        }
    }
    list([sym("instances")].into_iter().chain(projects))
}

/// A field of a placed symbol. The document does not say where fields are:
/// the reference and the value go beside a part with pins above and below,
/// and over and under any other.
fn property_node(property: &Property, symbol: &SymbolInstance, lib: Option<&LibSymbol>) -> Sexp {
    let side = match property.name.as_str() {
        "Reference" => -1.0,
        "Value" => 1.0,
        _ => 0.0,
    };
    let at = symbol.at.position;
    let quarters = (symbol.at.rotation.0 / 90.0).round() as i32;
    let turned = quarters % 2 != 0;
    let pins = lib.map_or(&[][..], |lib| lib.pins.as_slice());
    // Whether a pin's line is upright on the sheet.
    let upright = |pin: &&LibPin| ((pin.at.rotation.0 / 90.0).round() as i32 % 2 != 0) != turned;
    // How far the body reaches up or down.
    let body = lib.map(|lib| LibSymbol { pins: Vec::new(), ..lib.clone() });
    let body = body.and_then(|body| crate::installed::extent(&body)).map_or(2.54, |(min, max)| {
        let axis = usize::from(!turned);
        min[axis].abs().max(max[axis].abs())
    });
    let over = side * (body + 1.27);
    let past = pins.iter().filter(upright).map(|pin| pin.at.position.x.0).reduce(f64::max);
    let (x, y) = match past {
        _ if side == 0.0 => (0.0, 0.0),
        Some(_) if pins.iter().all(|pin| upright(&pin)) && pins.len() <= 2 => {
            (3.81, side * 1.27)
        }
        // Past the pins above and below.
        Some(past) if quarters == 0 && symbol.at.mirror.is_none() => (past + 1.27, over),
        _ => (0.0, over),
    };
    // The text of a symbol on its side is turned with it, so turned back.
    let angle = Degrees(if turned { 90.0 } else { 0.0 });
    let mut node = vec![
        sym("property"),
        string(&property.name),
        string(&property.value),
        at_node(Millimetres(at.x.0 + x), Millimetres(at.y.0 + y), angle),
    ];
    if property.hidden {
        node.push(list([sym("hide"), sym("yes")]));
    }
    node.push(match x > 0.0 {
        true => aligned(if turned { "right" } else { "left" }),
        false => effects(),
    });
    list(node)
}

/// `(property "Name" "Value" (at 0 0 0) [(hide yes)] (effects ...))`, the
/// field placed at the origin.
fn named_property(name: &str, value: &str, hidden: bool) -> Sexp {
    let mut node = vec![
        sym("property"),
        string(name),
        string(value),
        at_node(Millimetres(0.0), Millimetres(0.0), Degrees(0.0)),
    ];
    if hidden {
        node.push(list([sym("hide"), sym("yes")]));
    }
    node.push(effects());
    list(node)
}

/// A library file with these symbols, whose ids are only names, each with the
/// letter its parts are counted by.
pub fn write_library(symbols: &[(LibSymbol, String)]) -> String {
    let mut root = vec![
        sym("kicad_symbol_lib"),
        list([sym("version"), whole(LIBRARY_VERSION)]),
        list([sym("generator"), string("circuitwright")]),
    ];
    for (symbol, letter) in symbols {
        let Sexp::List(mut node) = lib_symbol_node(symbol) else { continue };
        let fields = [("Reference", letter.as_str(), false), ("Value", &symbol.lib_id, false)];
        let fields = fields.into_iter().chain([("Footprint", "", true), ("Datasheet", "", true)]);
        // Before what is drawn.
        let first = node.iter().position(|part| matches!(part, Sexp::List(part) if part[0] == sym("on_board")));
        let first = first.map_or(node.len(), |at| at + 1);
        node.splice(first..first, fields.map(|(name, value, hidden)| named_property(name, value, hidden)));
        root.push(Sexp::List(node));
    }
    crate::sexpr::write(&[Sexp::List(root)])
}

fn lib_symbol_node(lib: &LibSymbol) -> Sexp {
    // `Device:R` is the symbol `R`; its pins for unit 1, style 1 are in `R_1_1`.
    let name = lib
        .lib_id
        .rsplit(':')
        .next()
        .unwrap_or(&lib.lib_id)
        .to_owned();
    let mut node = vec![sym("symbol"), string(&lib.lib_id)];
    if lib.power.is_some() {
        node.push(list([
            sym("power"),
            sym(match lib.power {
                Some(PowerScope::Local) => "local",
                _ => "global",
            }),
        ]));
    }
    if !lib.pin_numbers {
        node.push(list([sym("pin_numbers"), list([sym("hide"), sym("yes")])]));
    }
    let mut names = vec![
        sym("pin_names"),
        list([sym("offset"), num(lib.pin_name_offset.0)]),
    ];
    if !lib.pin_names {
        names.push(list([sym("hide"), sym("yes")]));
    }
    node.push(list(names));
    node.push(list([sym("exclude_from_sim"), sym("no")]));
    node.push(list([sym("in_bom"), sym("yes")]));
    node.push(list([sym("on_board"), sym("yes")]));
    // the graphics and the pins of one unit and body style go in one
    // sub-symbol, graphics first, in the order the pairs first appear
    let mut groups: Vec<(u32, u32, Vec<Sexp>)> = Vec::new();
    for graphic in &lib.graphics {
        sub_symbol(
            &mut groups,
            graphic.unit,
            graphic.body_style,
            graphic_node(graphic),
        );
    }
    for pin in &lib.pins {
        let node = list([
            sym("pin"),
            sym(pin.pin_type.as_str()),
            sym("line"),
            at_node(pin.at.position.x, pin.at.position.y, pin.at.rotation),
            list([sym("length"), num(pin.length.0)]),
            list([sym("name"), string(&pin.name), effects()]),
            list([sym("number"), string(&pin.number), effects()]),
        ]);
        sub_symbol(&mut groups, pin.unit, pin.body_style, node);
    }
    for (unit, style, children) in groups {
        if unit == 0 && style == 0 {
            node.extend(children);
        } else {
            node.push(list(
                [sym("symbol"), string(&format!("{name}_{unit}_{style}"))]
                    .into_iter()
                    .chain(children),
            ));
        }
    }
    list(node)
}

/// Adds `node` to the children of the sub-symbol of `(unit, style)`, the
/// sub-symbols in the order the pairs first appear.
fn sub_symbol(groups: &mut Vec<(u32, u32, Vec<Sexp>)>, unit: u32, style: u32, node: Sexp) {
    match groups
        .iter_mut()
        .find(|(u, s, _)| *u == unit && *s == style)
    {
        Some((_, _, nodes)) => nodes.push(node),
        None => groups.push((unit, style, vec![node])),
    }
}

/// A graphic of a library symbol's body, as KiCad 10 writes it, with the
/// default stroke.
fn graphic_node(graphic: &Graphic) -> Sexp {
    let (head, geometry) = match &graphic.shape {
        Shape::Rectangle { start, end } => {
            ("rectangle", vec![xy("start", *start), xy("end", *end)])
        }
        Shape::Polyline(points) => ("polyline", vec![pts(points)]),
        Shape::Circle { centre, radius } => (
            "circle",
            vec![xy("center", *centre), list([sym("radius"), num(radius.0)])],
        ),
        Shape::Arc { start, mid, end } => (
            "arc",
            vec![xy("start", *start), xy("mid", *mid), xy("end", *end)],
        ),
        Shape::Bezier {
            start,
            control_a,
            control_b,
            end,
        } => ("bezier", vec![pts(&[*start, *control_a, *control_b, *end])]),
    };
    list(
        [sym(head)]
            .into_iter()
            .chain(geometry)
            .chain([stroke(), fill(&graphic.fill)]),
    )
}

/// `(name x y)`, a named point of a graphic.
fn xy(name: &str, point: Point) -> Sexp {
    list([sym(name), num(point.x.0), num(point.y.0)])
}

/// The `(fill ...)` of a graphic.
fn fill(fill: &Fill) -> Sexp {
    list([
        sym("fill"),
        list([
            sym("type"),
            sym(match fill {
                Fill::None => "none",
                Fill::Outline => "outline",
                Fill::Background => "background",
            }),
        ]),
    ])
}

/// One item as a node. `power` counts the power labels written so far, for
/// their `#PWR0n` references.
fn item_node(item: &Item, file: &SchematicFile, power: &mut usize) -> Sexp {
    match item {
        Item::Symbol(symbol) => {
            let lib = file.lib_symbols.iter().find(|lib| lib.lib_id == symbol.lib_id);
            symbol_node(symbol, lib)
        }
        Item::Label(label) => match label.kind {
            LabelKind::Power => {
                *power += 1;
                power_symbol_node(file, label, *power)
            }
            LabelKind::Local => label_node(label, "label"),
            LabelKind::Global => label_node(label, "global_label"),
            LabelKind::Hierarchical => label_node(label, "hierarchical_label"),
        },
        Item::Text(text) => list([
            sym("text"),
            string(&text.text),
            list([sym("exclude_from_sim"), sym("no")]),
            at_node(text.at.x, text.at.y, text.rotation),
            effects(),
            uuid(text.uuid),
        ]),
        Item::Junction(junction) => list([
            sym("junction"),
            at_point(junction.at),
            list([sym("diameter"), whole(0)]),
            list([sym("color"), whole(0), whole(0), whole(0), whole(0)]),
            uuid(junction.uuid),
        ]),
        Item::NoConnect(no_connect) => list([
            sym("no_connect"),
            at_point(no_connect.at),
            uuid(no_connect.uuid),
        ]),
        Item::Wire(wire) => list(
            [sym("wire")]
                .into_iter()
                .chain(pts_node(&wire.points))
                .chain([stroke(), uuid(wire.uuid)]),
        ),
        Item::Bus(bus) => list(
            [sym("bus")]
                .into_iter()
                .chain(pts_node(&bus.points))
                .chain([stroke(), uuid(bus.uuid)]),
        ),
        Item::BusEntry(entry) => list([
            sym("bus_entry"),
            at_point(entry.at),
            size(entry.size),
            stroke(),
            uuid(entry.uuid),
        ]),
        Item::Sheet(sheet) => sheet_node(sheet),
    }
}

/// A label as a `(head ...)` node; every head but `label` carries a shape.
fn label_node(label: &Label, head: &str) -> Sexp {
    let mut node = vec![sym(head)];
    node.push(string(&label.text));
    match label.kind {
        LabelKind::Global => node.push(list([sym("shape"), sym("input")])),
        LabelKind::Hierarchical => node.push(list([sym("shape"), sym("passive")])),
        LabelKind::Local | LabelKind::Power => {}
    }
    node.push(at_node(label.at.x, label.at.y, label.rotation));
    // It reads away from its point, and never upside down.
    let quarter = (label.rotation.0 / 90.0).round() as i32;
    node.push(aligned(if quarter.rem_euclid(4) < 2 { "left" } else { "right" }));
    node.push(uuid(label.uuid));
    list(node)
}

fn sheet_node(sheet: &Sheet) -> Sexp {
    let mut node = vec![
        sym("sheet"),
        at_point(sheet.at),
        size(sheet.size),
        list([sym("exclude_from_sim"), sym("no")]),
        list([sym("in_bom"), sym("yes")]),
        list([sym("on_board"), sym("yes")]),
        list([sym("dnp"), sym("no")]),
        list([
            sym("stroke"),
            list([sym("width"), num(0.1524)]),
            list([sym("type"), sym("solid")]),
        ]),
        list([
            sym("fill"),
            list([sym("color"), whole(0), whole(0), whole(0), whole(0)]),
        ]),
        uuid(sheet.uuid),
        list([
            sym("property"),
            string("Sheetname"),
            string(&sheet.name),
            at_node(sheet.at.x, sheet.at.y, Degrees(0.0)),
            effects(),
        ]),
        list([
            sym("property"),
            string("Sheetfile"),
            string(&sheet.file),
            at_node(sheet.at.x, sheet.at.y, Degrees(0.0)),
            effects(),
        ]),
    ];
    for pin in &sheet.pins {
        node.push(list([
            sym("pin"),
            string(&pin.name),
            sym(match pin.direction {
                SheetPinDirection::Input => "input",
                SheetPinDirection::Output => "output",
                SheetPinDirection::Bidirectional => "bidirectional",
                SheetPinDirection::TriState => "tri_state",
                SheetPinDirection::Passive => "passive",
                // not written by KiCad 10 and refused when read back
                SheetPinDirection::Free | SheetPinDirection::Unspecified => "passive",
            }),
            at_node(pin.at.x, pin.at.y, pin.rotation),
            uuid(pin.uuid),
            effects(),
        ]));
    }
    list(node)
}

/// `(pts (xy x y) ...)` of a wire or bus, as its only child of that name.
fn pts_node(points: &[Point]) -> Vec<Sexp> {
    vec![pts(points)]
}

/// The `(pts ...)` node itself.
fn pts(points: &[Point]) -> Sexp {
    list(
        [sym("pts")].into_iter().chain(
            points
                .iter()
                .map(|point| list([sym("xy"), num(point.x.0), num(point.y.0)])),
        ),
    )
}

/// `(at x y)`, the position of the items that have no rotation: junctions,
/// no-connects, bus entries and sheets. KiCad refuses to load a file where
/// these carry a third value.
fn at_point(point: Point) -> Sexp {
    list([sym("at"), num(point.x.0), num(point.y.0)])
}

fn at_node(x: Millimetres, y: Millimetres, rotation: Degrees) -> Sexp {
    list([sym("at"), num(x.0), num(y.0), num(rotation.0)])
}

fn size(size: Size) -> Sexp {
    list([sym("size"), num(size.width.0), num(size.height.0)])
}

fn stroke() -> Sexp {
    list([
        sym("stroke"),
        list([sym("width"), whole(0)]),
        list([sym("type"), sym("default")]),
    ])
}

/// The font every field and text is written with.
fn effects() -> Sexp {
    list([sym("effects"), font()])
}

/// Like [`effects`], for a text that starts or ends at its point.
fn aligned(side: &str) -> Sexp {
    list([sym("effects"), font(), list([sym("justify"), sym(side)])])
}

fn font() -> Sexp {
    list([sym("font"), list([sym("size"), num(1.27), num(1.27)])])
}

fn uuid(uuid: Uuid) -> Sexp {
    list([sym("uuid"), string(&uuid.to_string())])
}

fn list(items: impl IntoIterator<Item = Sexp>) -> Sexp {
    Sexp::List(items.into_iter().collect())
}

fn sym(text: &str) -> Sexp {
    Sexp::Symbol(text.to_owned())
}

fn string(value: &str) -> Sexp {
    Sexp::String(value.to_owned())
}

/// A whole number, written without a fraction.
fn whole(value: u32) -> Sexp {
    num(f64::from(value))
}

/// A number written to KiCad's precision of a nanometre, trailing zeros
/// dropped, so no value ever grows the long float tail KiCad's lexer refuses.
fn num(value: f64) -> Sexp {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text.is_empty() || text == "-0" {
        "0"
    } else {
        text
    };
    Sexp::Number(Number {
        value: text.parse().unwrap_or(value),
        unit: None,
        text: text.to_owned(),
    })
}

/// The children of a list node; an atom has none.
pub(crate) fn items(node: &Sexp) -> &[Sexp] {
    match node {
        Sexp::List(items) => items,
        _ => &[],
    }
}

/// The head symbol of a list node, such as `wire` in `(wire ...)`.
pub(crate) fn head(node: &Sexp) -> Option<&str> {
    items(node).first().and_then(atom)
}

/// The text of a symbol or string node.
fn atom(node: &Sexp) -> Option<&str> {
    match node {
        Sexp::Symbol(text) | Sexp::String(text) => Some(text),
        Sexp::List(_) | Sexp::Number(_) => None,
    }
}

/// The first `(name ...)` child of a list node.
fn child<'a>(node: &'a [Sexp], name: &'static str) -> Result<&'a [Sexp], ReadError> {
    node.iter()
        .find(|node| head(node) == Some(name))
        .map(items)
        .ok_or(ReadError::Missing(name))
}

/// The text of `list[index]`.
pub(crate) fn text(list: &[Sexp], index: usize) -> Result<&str, ReadError> {
    list.get(index)
        .and_then(atom)
        .ok_or_else(|| ReadError::Invalid {
            what: "text",
            value: list
                .get(index)
                .map_or_else(|| "nothing".to_owned(), |node| format!("{node:?}")),
        })
}

/// The number `list[index]`.
pub(crate) fn number(list: &[Sexp], index: usize) -> Result<f64, ReadError> {
    match list.get(index) {
        Some(Sexp::Number(Number { value, .. })) => Ok(*value),
        other => Err(ReadError::Invalid {
            what: "number",
            value: other.map_or_else(|| "nothing".to_owned(), |node| format!("{node:?}")),
        }),
    }
}

/// The number `list[index]`, as a plain `f64` for callers outside this
/// module that have no `ReadError` to return.
pub fn pub_number(list: &[Sexp], index: usize) -> Result<f64, ReadError> {
    number(list, index)
}

/// The whole number at `list[1]`, for versions, units and styles.
fn count(list: &[Sexp], what: &'static str) -> Result<u32, ReadError> {
    let value = number(list, 1)?;
    if value >= 0.0 && value.fract() == 0.0 && value <= f64::from(u32::MAX) {
        Ok(value as u32)
    } else {
        Err(ReadError::Invalid {
            what,
            value: list[1..]
                .iter()
                .filter_map(atom_or_number_text)
                .collect::<Vec<_>>()
                .join(" "),
        })
    }
}

fn atom_or_number_text(node: &Sexp) -> Option<&str> {
    match node {
        Sexp::Number(Number { text, .. }) => Some(text),
        other => atom(other),
    }
}

/// The value of an optional `(name yes|no)` child; `None` when absent.
fn flag(node: &[Sexp], name: &str) -> Option<bool> {
    node.iter()
        .find(|node| head(node) == Some(name))
        .map(|flag| text(items(flag), 1) == Ok("yes"))
}

/// The `(uuid "...")` of a list node.
fn uuid_of(node: &[Sexp]) -> Result<Uuid, ReadError> {
    let value = text(child(node, "uuid")?, 1)?;
    Uuid::parse_str(value).map_err(|_| ReadError::Invalid {
        what: "uuid",
        value: value.to_owned(),
    })
}

/// Reads `(at x y [rotation])` followed by an optional `(mirror x|y)`.
fn placement(node: &[Sexp]) -> Result<Placement, ReadError> {
    let at = child(node, "at")?;
    let rotation = if at.len() > 3 { number(at, 3)? } else { 0.0 };
    let mirror = match child(node, "mirror") {
        Ok(mirror) => Some(match text(mirror, 1)? {
            "x" => Mirror::X,
            "y" => Mirror::Y,
            other => {
                return Err(ReadError::Invalid {
                    what: "mirror",
                    value: other.to_owned(),
                });
            }
        }),
        Err(ReadError::Missing("mirror")) => None,
        Err(error) => return Err(error),
    };
    Ok(Placement {
        position: point(at)?,
        rotation: Degrees(rotation),
        mirror,
    })
}

/// The `x y` of an `(at x y ...)` or `(xy x y)` list.
fn point(at: &[Sexp]) -> Result<Point, ReadError> {
    Ok(Point {
        x: Millimetres(number(at, 1)?),
        y: Millimetres(number(at, 2)?),
    })
}

/// The optional `(name n)` child as a number, `default` when absent.
fn optional_number(node: &[Sexp], name: &'static str, default: f64) -> Result<f64, ReadError> {
    match child(node, name) {
        Ok(found) => number(found, 1),
        Err(ReadError::Missing(_)) => Ok(default),
        Err(error) => Err(error),
    }
}

/// The optional `(name n)` child as a whole number, `default` when absent.
fn optional_count(node: &[Sexp], name: &'static str, default: u32) -> Result<u32, ReadError> {
    match child(node, name) {
        Ok(found) => count(found, name),
        Err(ReadError::Missing(_)) => Ok(default),
        Err(error) => Err(error),
    }
}

fn lib_symbols(node: &[Sexp]) -> Result<Vec<LibSymbol>, ReadError> {
    node.iter()
        .filter(|node| head(node) == Some("symbol"))
        .map(|node| lib_symbol(items(node), 0, 0))
        .collect()
}

/// Reads a `(symbol "NAME" ...)` in `lib_symbols`. Sub-symbols named
/// `NAME_<unit>_<style>` carry the pins of that unit and body style.
fn lib_symbol(node: &[Sexp], unit: u32, body_style: u32) -> Result<LibSymbol, ReadError> {
    let name = text(node, 1)?;
    let power = node
        .iter()
        .find(|node| head(node) == Some("power"))
        .map(|flag| power_scope(items(flag)))
        .transpose()?;
    let mut pins = Vec::new();
    let mut graphics = Vec::new();
    for child_node in node {
        match head(child_node) {
            Some("pin") => pins.push(lib_pin(items(child_node), unit, body_style)?),
            Some("symbol") => {
                let sub = items(child_node);
                let (unit, body_style) = sub_symbol_suffix(text(sub, 1)?);
                let sub = lib_symbol(sub, unit, body_style)?;
                graphics.extend(sub.graphics);
                pins.extend(sub.pins);
            }
            Some("rectangle" | "polyline" | "circle" | "arc" | "bezier") => {
                graphics.push(read_graphic(child_node, unit, body_style)?);
            }
            _ => {}
        }
    }
    // `(pin_numbers (hide yes))` and `(pin_names (offset n) [(hide yes)])`
    // are optional; a symbol without them draws both
    let hidden = |name: &'static str| -> Result<bool, ReadError> {
        match child(node, name) {
            Ok(found) => Ok(flag(found, "hide") == Some(true)),
            Err(ReadError::Missing(_)) => Ok(false),
            Err(error) => Err(error),
        }
    };
    let pin_name_offset = match child(node, "pin_names") {
        Ok(names) => optional_number(names, "offset", 0.0)?,
        Err(ReadError::Missing(_)) => 0.0,
        Err(error) => return Err(error),
    };
    Ok(LibSymbol {
        lib_id: name.to_owned(),
        power,
        graphics,
        pins,
        pin_numbers: !hidden("pin_numbers")?,
        pin_names: !hidden("pin_names")?,
        pin_name_offset: Millimetres(pin_name_offset),
    })
}

/// A `(rectangle ...)`, `(polyline ...)`, `(circle ...)`, `(arc ...)` or
/// `(bezier ...)` of a library symbol's body, in the unit and body style of
/// the sub-symbol holding it.
fn read_graphic(whole: &Sexp, unit: u32, body_style: u32) -> Result<Graphic, ReadError> {
    let node = items(whole);
    let point_at = |name: &'static str| child(node, name).and_then(point);
    let shape = match head(whole) {
        Some("rectangle") => Shape::Rectangle {
            start: point_at("start")?,
            end: point_at("end")?,
        },
        Some("polyline") => Shape::Polyline(polyline(node)?),
        Some("circle") => Shape::Circle {
            centre: point_at("center")?,
            radius: Millimetres(number(child(node, "radius")?, 1)?),
        },
        Some("arc") => Shape::Arc {
            start: point_at("start")?,
            mid: point_at("mid")?,
            end: point_at("end")?,
        },
        Some("bezier") => {
            let points = polyline(node)?;
            let [start, control_a, control_b, end] = points[..] else {
                return Err(ReadError::Invalid {
                    what: "bezier points",
                    value: format!("{} points", points.len()),
                });
            };
            Shape::Bezier {
                start,
                control_a,
                control_b,
                end,
            }
        }
        _ => unreachable!("only called for the five graphic heads"),
    };
    let fill = match child(node, "fill").map(|fill| child(fill, "type")) {
        Ok(kind) => match text(kind?, 1)? {
            "none" => Fill::None,
            "outline" => Fill::Outline,
            // KiCad 10 also fills with a set colour; the model keeps one fill
            "background" | "color" => Fill::Background,
            other => {
                return Err(ReadError::Invalid {
                    what: "fill type",
                    value: other.to_owned(),
                });
            }
        },
        Err(ReadError::Missing(_)) => Fill::None,
        Err(error) => return Err(error),
    };
    Ok(Graphic {
        shape,
        fill,
        unit,
        body_style,
    })
}

/// The scope in a `(power ...)` flag. A bare `(power)`, as older files write
/// it, is global: KiCad 10 reads it so and saves `(power global)`.
fn power_scope(flag: &[Sexp]) -> Result<PowerScope, ReadError> {
    if flag.len() < 2 {
        return Ok(PowerScope::Global);
    }
    match text(flag, 1)? {
        "global" => Ok(PowerScope::Global),
        "local" => Ok(PowerScope::Local),
        other => Err(ReadError::Invalid {
            what: "power",
            value: other.to_owned(),
        }),
    }
}

/// The `_unit_style` suffix of a unit sub-symbol name; `(0, 0)` when absent.
pub(crate) fn sub_symbol_suffix(name: &str) -> (u32, u32) {
    let parts: Vec<&str> = name.rsplitn(3, '_').collect();
    match parts.as_slice() {
        [style, unit, _] => (unit.parse().unwrap_or(0), style.parse().unwrap_or(0)),
        _ => (0, 0),
    }
}

fn lib_pin(node: &[Sexp], unit: u32, body_style: u32) -> Result<LibPin, ReadError> {
    let number_text = text(child(node, "number")?, 1)?.to_owned();
    let name = match child(node, "name") {
        Ok(name) => text(name, 1)?,
        Err(ReadError::Missing(_)) => "",
        Err(error) => return Err(error),
    };
    let length = match child(node, "length") {
        Ok(length) => Millimetres(number(length, 1)?),
        Err(ReadError::Missing(_)) => Millimetres(0.0),
        Err(error) => return Err(error),
    };
    let pin_type = PinType::parse(text(node, 1)?).ok_or_else(|| ReadError::Invalid {
        what: "pin type",
        value: text(node, 1).unwrap_or("").to_owned(),
    })?;
    Ok(LibPin {
        number: number_text,
        name: name.to_owned(),
        pin_type,
        at: placement(node)?,
        length,
        unit,
        body_style,
    })
}

/// The `(property "Name" "Value" ...)` children of a node.
fn properties(node: &[Sexp]) -> Result<Vec<Property>, ReadError> {
    node.iter()
        .filter(|node| head(node) == Some("property"))
        .map(|node| {
            let prop = items(node);
            Ok(Property {
                name: text(prop, 1)?.to_owned(),
                value: text(prop, 2)?.to_owned(),
                hidden: flag(prop, "hide") == Some(true),
            })
        })
        .collect()
}

fn symbol(node: &[Sexp]) -> Result<SymbolInstance, ReadError> {
    Ok(SymbolInstance {
        uuid: uuid_of(node)?,
        lib_id: text(child(node, "lib_id")?, 1)?.to_owned(),
        at: placement(node)?,
        unit: optional_count(node, "unit", 1)?,
        body_style: optional_count(node, "body_style", 1)?,
        in_bom: flag(node, "in_bom") == Some(true),
        on_board: flag(node, "on_board") == Some(true),
        dnp: flag(node, "dnp") == Some(true),
        properties: properties(node)?,
        pins: node
            .iter()
            .filter(|node| head(node) == Some("pin"))
            .map(|node| {
                let pin = items(node);
                Ok(PinInstance {
                    uuid: uuid_of(pin)?,
                    number: text(pin, 1)?.to_owned(),
                })
            })
            .collect::<Result<_, ReadError>>()?,
        instances: node
            .iter()
            .filter(|node| head(node) == Some("instances"))
            .map(items)
            .flat_map(|instances| instances.iter())
            .filter(|node| head(node) == Some("project"))
            .map(|project| {
                let project = items(project);
                let name = text(project, 1)?;
                project
                    .iter()
                    .filter(|node| head(node) == Some("path"))
                    .map(|node| {
                        let path = items(node);
                        Ok(SymbolInstanceRef {
                            project: name.to_owned(),
                            path: text(path, 1)?.to_owned(),
                            reference: text(child(path, "reference")?, 1)?.to_owned(),
                            unit: optional_count(path, "unit", 1)?,
                        })
                    })
                    .collect::<Result<Vec<_>, ReadError>>()
            })
            .collect::<Result<Vec<Vec<_>>, ReadError>>()?
            .into_iter()
            .flatten()
            .collect(),
        source: None,
    })
}

/// Whether the library symbol `lib_id` names is a power symbol, which gives
/// its net a name. `PWR_FLAG` is marked as one too, but only says that its net
/// is fed: taken for a name, it would join all the nets that have one.
fn is_power_symbol(lib_symbols: &[LibSymbol], lib_id: &str) -> bool {
    lib_symbols
        .iter()
        .filter(|lib| lib.lib_id == lib_id && lib.power.is_some())
        .any(|lib| !lib.pins.iter().any(|pin| pin.pin_type == PinType::PowerOut))
}

/// A placed symbol as a document item. A power symbol is a label naming its
/// net, placed where the symbol's pin is; any other symbol stays a symbol.
fn placed_symbol(lib_symbols: &[LibSymbol], instance: SymbolInstance) -> Result<Item, ReadError> {
    if !is_power_symbol(lib_symbols, &instance.lib_id) {
        return Ok(Item::Symbol(instance));
    }
    let value = instance
        .properties
        .iter()
        .find(|property| property.name == "Value")
        .map(|property| property.value.as_str())
        .ok_or(ReadError::Missing("Value"))?;
    Ok(Item::Label(Label {
        uuid: instance.uuid,
        kind: LabelKind::Power,
        text: value.to_owned(),
        at: instance.at.position,
        rotation: instance.at.rotation,
        scope: String::new(),
    }))
}

/// The points of the `(pts (xy x y) ...)` child of `node`; wires, buses and
/// the polylines of library symbols share the form.
fn polyline(node: &[Sexp]) -> Result<Vec<Point>, ReadError> {
    let mut points = Vec::new();
    for xy in child(node, "pts")? {
        if head(xy) == Some("xy") {
            points.push(point(items(xy))?);
        }
    }
    Ok(points)
}

fn wire(node: &[Sexp]) -> Result<Wire, ReadError> {
    Ok(Wire {
        uuid: uuid_of(node)?,
        points: polyline(node)?,
    })
}

fn bus(node: &[Sexp]) -> Result<Bus, ReadError> {
    Ok(Bus {
        uuid: uuid_of(node)?,
        points: polyline(node)?,
    })
}

fn bus_entry(node: &[Sexp]) -> Result<BusEntry, ReadError> {
    let size = child(node, "size")?;
    Ok(BusEntry {
        uuid: uuid_of(node)?,
        at: point(child(node, "at")?)?,
        size: Size {
            width: Millimetres(number(size, 1)?),
            height: Millimetres(number(size, 2)?),
        },
    })
}

/// A `(label ...)`, `(global_label ...)` or `(hierarchical_label ...)`.
fn label(node: &[Sexp], kind: LabelKind) -> Result<Label, ReadError> {
    let at = child(node, "at")?;
    Ok(Label {
        uuid: uuid_of(node)?,
        kind,
        text: text(node, 1)?.to_owned(),
        at: point(at)?,
        rotation: Degrees(rotation(at)?),
        scope: String::new(),
    })
}

fn sheet(node: &[Sexp]) -> Result<Sheet, ReadError> {
    let size = child(node, "size")?;
    Ok(Sheet {
        uuid: uuid_of(node)?,
        name: sheet_property(node, "Sheetname")?.to_owned(),
        file: sheet_property(node, "Sheetfile")?.to_owned(),
        at: point(child(node, "at")?)?,
        size: Size {
            width: Millimetres(number(size, 1)?),
            height: Millimetres(number(size, 2)?),
        },
        pins: node
            .iter()
            .filter(|node| head(node) == Some("pin"))
            .map(|node| sheet_pin(items(node)))
            .collect::<Result<_, ReadError>>()?,
    })
}

/// The value of the sheet's `(property "Sheetname" "...")` or
/// `(property "Sheetfile" "...")` child called `name`.
fn sheet_property<'a>(node: &'a [Sexp], name: &'static str) -> Result<&'a str, ReadError> {
    node.iter()
        .filter(|node| head(node) == Some("property"))
        .map(items)
        .find(|property| text(property, 1) == Ok(name))
        .map(|property| text(property, 2))
        .transpose()?
        .ok_or(ReadError::Missing(name))
}

/// A `(pin "NAME" direction (at x y rotation) ...)` child of a sheet.
fn sheet_pin(node: &[Sexp]) -> Result<SheetPin, ReadError> {
    let at = child(node, "at")?;
    Ok(SheetPin {
        uuid: uuid_of(node)?,
        name: text(node, 1)?.to_owned(),
        at: point(at)?,
        rotation: Degrees(rotation(at)?),
        direction: match text(node, 2)? {
            "input" => SheetPinDirection::Input,
            "output" => SheetPinDirection::Output,
            "bidirectional" => SheetPinDirection::Bidirectional,
            "tri_state" => SheetPinDirection::TriState,
            "passive" => SheetPinDirection::Passive,
            other => {
                return Err(ReadError::Invalid {
                    what: "sheet pin direction",
                    value: other.to_owned(),
                });
            }
        },
    })
}

fn junction(node: &[Sexp]) -> Result<Junction, ReadError> {
    Ok(Junction {
        uuid: uuid_of(node)?,
        at: point(child(node, "at")?)?,
    })
}

fn no_connect(node: &[Sexp]) -> Result<NoConnect, ReadError> {
    Ok(NoConnect {
        uuid: uuid_of(node)?,
        at: point(child(node, "at")?)?,
    })
}

fn text_item(node: &[Sexp]) -> Result<Text, ReadError> {
    let at = child(node, "at")?;
    Ok(Text {
        uuid: uuid_of(node)?,
        text: text(node, 1)?.to_owned(),
        at: point(at)?,
        rotation: Degrees(rotation(at)?),
    })
}

/// The rotation of an `(at x y [rotation])` list; upright when absent.
fn rotation(at: &[Sexp]) -> Result<f64, ReadError> {
    if at.len() > 3 { number(at, 3) } else { Ok(0.0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::Sexp;
    use cw_core::geometry::{Degrees, Millimetres, Mirror};
    use cw_core::schematic::{Item, Sheet, SymbolInstance};
    use std::path::PathBuf;

    /// A file under the crate's `fixtures/` directory, relative to it.
    fn fixture(path: &str) -> String {
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
    }

    fn kicad10() -> String {
        fixture("fixtures/kicad-10/divider.kicad_sch")
    }

    #[test]
    fn the_expected_version_is_the_one_kicad_10_wrote() {
        let parsed = crate::sexpr::parse(&kicad10()).unwrap();
        let root = &parsed[0];
        let Sexp::List(items) = root else {
            panic!("root is a list")
        };
        let version = items
            .iter()
            .find_map(|item| match item {
                Sexp::List(items) if items[0] == Sexp::Symbol("version".into()) => Some(&items[1]),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            version,
            &Sexp::Number(crate::sexpr::Number {
                value: 20260306.0,
                unit: None,
                text: "20260306".into()
            })
        );
        assert_eq!(KICAD10_VERSION, 20260306);
    }

    #[test]
    fn reads_the_kicad_10_fixture() {
        let file = read_schematic(&kicad10()).unwrap();
        let doc = &file.document;
        assert_eq!(doc.version, KICAD10_VERSION);
        assert_eq!(doc.generator, "eeschema");
        assert_eq!(
            doc.uuid,
            uuid::Uuid::parse_str("0f6a5b1e-0000-4000-8000-000000000010").unwrap()
        );

        // lib_symbols
        assert_eq!(file.lib_symbols.len(), 1);
        let lib = &file.lib_symbols[0];
        assert_eq!(lib.lib_id, "Device:R");
        assert_eq!(lib.pins.len(), 2);
        assert_eq!(lib.pins[0].number, "1");
        assert_eq!(lib.pins[0].name, "");
        assert_eq!(lib.pins[0].at.position, point(0.0, 3.81));
        assert_eq!(lib.pins[0].at.rotation, Degrees(270.0));
        assert_eq!(lib.pins[0].at.mirror, None);
        assert_eq!(lib.pins[0].length, Millimetres(1.27));
        assert_eq!((lib.pins[0].unit, lib.pins[0].body_style), (1, 1));
        assert_eq!(lib.pins[1].number, "2");

        // items in file order: text, junction, no_connect, wire x3, symbol x2
        let kinds: Vec<&str> = doc.items.iter().map(kind).collect();
        assert_eq!(
            kinds,
            [
                "text",
                "junction",
                "no_connect",
                "wire",
                "wire",
                "wire",
                "symbol",
                "symbol"
            ]
        );

        let Item::Text(text) = &doc.items[0] else {
            panic!("text")
        };
        assert_eq!(text.text, "Vout = Vin * R2 / (R1 + R2)");
        assert_eq!(text.at, point(76.2, 63.5));
        assert_eq!(text.rotation, Degrees(0.0));
        assert_eq!(text.uuid, id("000000000025"));

        let Item::Junction(junction) = &doc.items[1] else {
            panic!("junction")
        };
        assert_eq!(junction.at, point(50.8, 73.66));
        assert_eq!(junction.uuid, id("000000000020"));

        let Item::NoConnect(nc) = &doc.items[2] else {
            panic!("no_connect")
        };
        assert_eq!(nc.at, point(63.5, 63.5));
        assert_eq!(nc.uuid, id("000000000021"));

        let Item::Wire(wire) = &doc.items[3] else {
            panic!("wire")
        };
        assert_eq!(wire.points, [point(50.8, 63.5), point(50.8, 73.66)]);
        assert_eq!(wire.uuid, id("000000000022"));

        let Item::Wire(wire) = &doc.items[5] else {
            panic!("wire")
        };
        assert_eq!(wire.points, [point(50.8, 73.66), point(50.8, 83.82)]);
    }

    #[test]
    fn reads_symbol_instances() {
        let file = read_schematic(&kicad10()).unwrap();
        let symbols: Vec<&SymbolInstance> = file
            .document
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Symbol(symbol) => Some(symbol),
                _ => None,
            })
            .collect();
        assert_eq!(symbols.len(), 2);

        let r1 = symbols[0];
        assert_eq!(r1.uuid, id("000000000026"));
        assert_eq!(r1.lib_id, "Device:R");
        assert_eq!(r1.at.position, point(50.8, 58.42));
        assert_eq!(r1.at.rotation, Degrees(0.0));
        assert_eq!(r1.at.mirror, None);
        assert_eq!((r1.unit, r1.body_style), (1, 1));
        assert!(r1.in_bom && r1.on_board && !r1.dnp);
        assert_eq!(
            r1.properties
                .iter()
                .map(|p| (p.name.as_str(), p.value.as_str(), p.hidden))
                .collect::<Vec<_>>(),
            [
                ("Reference", "R1", false),
                ("Value", "10k", false),
                ("Footprint", "Resistor_SMD:R_0805_2012Metric", true),
                ("Datasheet", "", false),
                ("Description", "", false),
            ]
        );
        assert_eq!(
            r1.pins
                .iter()
                .map(|p| (p.number.as_str(), p.uuid))
                .collect::<Vec<_>>(),
            [("1", id("000000000027")), ("2", id("000000000028"))]
        );
        assert_eq!(r1.instances.len(), 1);
        assert_eq!(r1.instances[0].project, "");
        assert_eq!(
            r1.instances[0].path,
            "/0f6a5b1e-0000-4000-8000-000000000010"
        );
        assert_eq!(
            (r1.instances[0].reference.as_str(), r1.instances[0].unit),
            ("R1", 1)
        );

        let r2 = symbols[1];
        assert_eq!(r2.at.mirror, Some(Mirror::X));
        assert_eq!(r2.properties[0].value, "R2");
        assert_eq!(r2.instances[0].reference, "R2");
    }

    #[test]
    fn files_of_another_version_are_rejected_naming_the_version() {
        let err = read_schematic(&fixture("fixtures/resistor.kicad_sch")).unwrap_err();
        assert_eq!(err, ReadError::UnsupportedVersion(20231120));
        let message = err.to_string();
        assert!(message.contains("20231120"), "{message}");
        assert!(message.contains(&KICAD10_VERSION.to_string()), "{message}");
    }

    #[test]
    fn a_version_that_is_not_a_whole_number_is_invalid() {
        let err = read_schematic("(kicad_sch (version 20260306.5))").unwrap_err();
        assert_eq!(
            err,
            ReadError::Invalid {
                what: "version",
                value: "20260306.5".into()
            }
        );
    }

    #[test]
    fn a_file_without_a_kicad_sch_root_is_not_a_schematic() {
        assert_eq!(
            read_schematic("(kicad_pcb (version 3))").unwrap_err(),
            ReadError::NotASchematic
        );
        assert_eq!(read_schematic("").unwrap_err(), ReadError::NotASchematic);
        assert_eq!(
            read_schematic("kicad_sch").unwrap_err(),
            ReadError::NotASchematic
        );
    }

    #[test]
    fn syntax_errors_are_reported() {
        assert_eq!(
            read_schematic("(kicad_sch (version").unwrap_err(),
            ReadError::Parse(crate::sexpr::parse("(kicad_sch (version").unwrap_err())
        );
    }

    #[test]
    fn a_missing_required_field_is_an_error() {
        let err = read_schematic("(kicad_sch (version 20260306))").unwrap_err();
        assert_eq!(err, ReadError::Missing("uuid"));
        assert_eq!(err.to_string(), "missing (uuid)");
        assert!(
            read_schematic("(kicad_sch (version 20260306) (uuid \"x\"))").unwrap_err()
                == ReadError::Invalid {
                    what: "uuid",
                    value: "x".into()
                }
        );
        assert!(
            read_schematic(
                "(kicad_sch (version 20260306) (uuid \"0f6a5b1e-0000-4000-8000-000000000010\"))"
            )
            .unwrap_err()
                == ReadError::Missing("generator")
        );
    }

    #[test]
    fn an_item_with_a_bad_coordinate_is_an_error() {
        let err = read_schematic(&header(
            "(junction (at 1 x) (uuid \"0f6a5b1e-0000-4000-8000-000000000020\"))",
        ))
        .unwrap_err();
        assert_eq!(
            err,
            ReadError::Invalid {
                what: "number",
                value: "Symbol(\"x\")".into()
            }
        );
    }

    #[test]
    fn constructs_the_model_has_no_item_for_are_skipped() {
        let file = read_schematic(&header(
            "(netclass_flag \"Default\" (at 1 2 0) (shape round) (uuid \"0f6a5b1e-0000-4000-8000-000000000030\"))\
             (paper \"A4\") (title_block (title \"t\"))\
             (sheet_instances (path \"/\" (page \"1\")))",
        ))
        .unwrap();
        assert!(file.document.items.is_empty());
    }

    #[test]
    fn an_empty_sheet_reads() {
        let file = read_schematic(&header("")).unwrap();
        assert!(file.document.items.is_empty());
        assert!(file.lib_symbols.is_empty());
    }

    #[test]
    fn a_text_without_rotation_is_upright() {
        let file = read_schematic(&header(
            "(text \"hi\" (at 1 2) (uuid \"0f6a5b1e-0000-4000-8000-000000000025\"))",
        ))
        .unwrap();
        let Item::Text(text) = &file.document.items[0] else {
            panic!("text")
        };
        assert_eq!(text.rotation, Degrees(0.0));
    }

    // ---- labels, buses and power symbols ---------------------------------

    /// The flat fixture, saved by kicad-cli 10.0.8: every kind of label, a bus,
    /// a bus entry and two power symbols.
    fn labels_fixture() -> String {
        fixture("fixtures/kicad-10/labels.kicad_sch")
    }

    /// Every label of `doc`: kind, text, position, rotation and UUID.
    fn labels(doc: &Schematic) -> Vec<(LabelKind, &str, Point, Degrees, Uuid)> {
        doc.items
            .iter()
            .filter_map(|item| match item {
                Item::Label(label) => Some((
                    label.kind,
                    label.text.as_str(),
                    label.at,
                    label.rotation,
                    label.uuid,
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_the_flat_labels_fixture() {
        let file = read_schematic(&labels_fixture()).unwrap();
        let doc = &file.document;
        assert_eq!(doc.uuid, id("000000000200"));

        // in file order, which is the order KiCad saves item kinds in
        let kinds: Vec<&str> = doc.items.iter().map(kind).collect();
        assert_eq!(
            kinds,
            [
                "text",
                "bus_entry",
                "wire",
                "wire",
                "wire",
                "wire",
                "wire",
                "wire",
                "wire",
                "bus",
                "label",
                "label",
                "label",
                "label",
                "label",
                "label",
                "label",
                "symbol",
                "symbol",
            ]
        );

        assert_eq!(
            labels(doc),
            [
                (
                    LabelKind::Local,
                    "MID",
                    point(50.8, 68.58),
                    Degrees(0.0),
                    id("000000000210")
                ),
                (
                    LabelKind::Local,
                    "D0",
                    point(81.28, 63.5),
                    Degrees(0.0),
                    id("000000000211")
                ),
                (
                    LabelKind::Global,
                    "VIN",
                    point(30.48, 58.42),
                    Degrees(180.0),
                    id("000000000212")
                ),
                (
                    LabelKind::Global,
                    "D[0..7]",
                    point(76.2, 73.66),
                    Degrees(180.0),
                    id("000000000213")
                ),
                (
                    LabelKind::Hierarchical,
                    "VDD",
                    point(63.5, 50.8),
                    Degrees(0.0),
                    id("000000000214")
                ),
                // the two power symbols, named by their Value field
                (
                    LabelKind::Power,
                    "+5V",
                    point(30.48, 45.72),
                    Degrees(0.0),
                    id("000000000240")
                ),
                (
                    LabelKind::Power,
                    "GND",
                    point(50.8, 81.28),
                    Degrees(0.0),
                    id("000000000242")
                ),
            ]
        );

        let Item::Bus(bus) = &doc.items[9] else {
            panic!("bus")
        };
        assert_eq!(bus.points, [point(88.9, 50.8), point(88.9, 73.66)]);
        assert_eq!(bus.uuid, id("000000000220"));

        let Item::BusEntry(entry) = &doc.items[1] else {
            panic!("bus entry")
        };
        assert_eq!(entry.at, point(87.63, 63.5));
        assert_eq!(entry.size, size(1.27, 1.27));
        assert_eq!(entry.uuid, id("000000000221"));

        // only the resistors are left as symbols
        let positions: Vec<Point> = doc
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Symbol(symbol) => Some(symbol.at.position),
                _ => None,
            })
            .collect();
        assert_eq!(positions, [point(50.8, 62.23), point(50.8, 73.66)]);

        assert_eq!(
            file.lib_symbols
                .iter()
                .map(|lib| (lib.lib_id.as_str(), lib.power))
                .collect::<Vec<_>>(),
            [
                ("Device:R", None),
                ("power:+5V", Some(PowerScope::Global)),
                ("power:GND", Some(PowerScope::Global)),
            ]
        );
        assert_uuids_are_distinct(doc);
    }

    #[test]
    fn each_label_node_name_is_its_kind() {
        let file = read_schematic(&header(
            "(label \"L\" (at 1 2 0) (uuid \"0f6a5b1e-0000-4000-8000-000000000030\"))\
             (global_label \"G\" (shape input) (at 3 4 90) (uuid \"0f6a5b1e-0000-4000-8000-000000000031\"))\
             (hierarchical_label \"H\" (shape output) (at 5 6 270) (uuid \"0f6a5b1e-0000-4000-8000-000000000032\"))",
        ))
        .unwrap();
        let found: Vec<(LabelKind, &str, Degrees)> = labels(&file.document)
            .into_iter()
            .map(|(kind, text, _, rotation, _)| (kind, text, rotation))
            .collect();
        assert_eq!(
            found,
            [
                (LabelKind::Local, "L", Degrees(0.0)),
                (LabelKind::Global, "G", Degrees(90.0)),
                (LabelKind::Hierarchical, "H", Degrees(270.0)),
            ]
        );
    }

    #[test]
    fn a_label_without_rotation_is_upright() {
        let file = read_schematic(&header(
            "(label \"L\" (at 1 2) (uuid \"0f6a5b1e-0000-4000-8000-000000000030\"))",
        ))
        .unwrap();
        assert_eq!(labels(&file.document)[0].3, Degrees(0.0));
    }

    #[test]
    fn a_label_without_a_position_is_an_error() {
        assert_eq!(
            read_schematic(&header(
                "(label \"L\" (uuid \"0f6a5b1e-0000-4000-8000-000000000030\"))"
            ))
            .unwrap_err(),
            ReadError::Missing("at")
        );
    }

    /// A library with one symbol whose only content is the `power` flag given.
    fn power_lib(lib_id: &str, power: &str) -> String {
        format!("(lib_symbols (symbol \"{lib_id}\" {power}))")
    }

    /// A placed symbol with a reference and a `Value`, and nothing else.
    fn placed(lib_id: &str, value: &str, at: &str, uuid: &str) -> String {
        format!(
            "(symbol (lib_id \"{lib_id}\") (at {at}) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid \"{uuid}\")\
             (property \"Reference\" \"#PWR01\" (at 0 0 0) (hide yes))\
             (property \"Value\" \"{value}\" (at 0 0 0)))"
        )
    }

    const POWER_SYMBOL: &str = "(symbol (lib_id \"power:GND\") (at 10 20 180) (unit 1) (in_bom yes) (on_board yes) (dnp no)\
         (uuid \"0f6a5b1e-0000-4000-8000-000000000040\")\
         (property \"Reference\" \"#PWR01\" (at 0 0 0) (hide yes))\
         (property \"Value\" \"GND\" (at 0 0 0))\
         (pin \"1\" (uuid \"0f6a5b1e-0000-4000-8000-000000000041\")))";

    #[test]
    fn a_power_flag_names_no_net() {
        let pin = "(symbol \"PWR_FLAG_0_0\" (pin power_out line (at 0 0 90) (length 0) (name \"\") (number \"1\")))";
        let library = power_lib("power:PWR_FLAG", &format!("(power global) {pin}"));
        let flag = POWER_SYMBOL.replace("power:GND", "power:PWR_FLAG");
        let file = read_schematic(&header(&format!("{library} {flag}"))).unwrap();
        assert!(labels(&file.document).is_empty());
        assert_eq!(file.document.items.len(), 1, "it is there as a symbol");
    }

    #[test]
    fn a_power_symbol_is_a_power_label_naming_its_value() {
        let file = read_schematic(&header(&format!(
            "{} {POWER_SYMBOL}",
            power_lib("power:GND", "(power global)")
        )))
        .unwrap();
        // one item, not two: the symbol's UUID now belongs to the label
        assert_eq!(
            labels(&file.document),
            [(
                LabelKind::Power,
                "GND",
                point(10.0, 20.0),
                Degrees(180.0),
                id("000000000040")
            )]
        );
    }

    #[test]
    fn a_local_power_symbol_is_a_power_label_too() {
        let file = read_schematic(&header(&format!(
            "{} {POWER_SYMBOL}",
            power_lib("power:GND", "(power local)")
        )))
        .unwrap();
        assert_eq!(labels(&file.document)[0].0, LabelKind::Power);
        assert_eq!(file.lib_symbols[0].power, Some(PowerScope::Local));
    }

    #[test]
    fn a_bare_power_flag_is_global() {
        let file = read_schematic(&header(&power_lib("power:GND", "(power)"))).unwrap();
        assert_eq!(file.lib_symbols[0].power, Some(PowerScope::Global));
    }

    #[test]
    fn an_unknown_power_scope_is_invalid() {
        assert_eq!(
            read_schematic(&header(&power_lib("power:X", "(power galactic)"))).unwrap_err(),
            ReadError::Invalid {
                what: "power",
                value: "galactic".into()
            }
        );
    }

    #[test]
    fn the_power_flag_counts_wherever_lib_symbols_appear() {
        let file = read_schematic(&header(&format!(
            "{POWER_SYMBOL} {}",
            power_lib("power:GND", "(power global)")
        )))
        .unwrap();
        assert_eq!(labels(&file.document).len(), 1);
        assert!(
            file.document
                .items
                .iter()
                .all(|item| matches!(item, Item::Label(_)))
        );
    }

    #[test]
    fn a_symbol_that_is_not_a_power_symbol_stays_a_symbol() {
        let file = read_schematic(&header(&format!(
            "{} {} {}",
            power_lib("Device:R", "(in_bom yes)"),
            placed(
                "Device:R",
                "1k",
                "1 2 0",
                "0f6a5b1e-0000-4000-8000-000000000040"
            ),
            // no library symbol embedded: not known to be a power symbol
            placed(
                "power:GND",
                "GND",
                "3 4 0",
                "0f6a5b1e-0000-4000-8000-000000000041"
            )
        )))
        .unwrap();
        assert_eq!(labels(&file.document), []);
        assert_eq!(
            file.document.items.iter().map(kind).collect::<Vec<_>>(),
            ["symbol", "symbol"]
        );
    }

    #[test]
    fn a_power_symbol_without_a_value_is_an_error() {
        let err = read_schematic(&header(&format!(
            "{} {}",
            power_lib("power:GND", "(power global)"),
            // a reference field only: nothing names the net
            "(symbol (lib_id \"power:GND\") (at 1 2 0) (unit 1) (in_bom yes) (on_board yes) (dnp no)\
             (uuid \"0f6a5b1e-0000-4000-8000-000000000040\")\
             (property \"Reference\" \"#PWR01\" (at 0 0 0) (hide yes)))"
        )))
        .unwrap_err();
        assert_eq!(err, ReadError::Missing("Value"));
        assert_eq!(err.to_string(), "missing (Value)");
    }

    #[test]
    fn a_bus_and_a_bus_entry_are_read() {
        let file = read_schematic(&header(
            "(bus (pts (xy 1 2) (xy 3 4) (xy 3 6)) (stroke (width 0) (type default)) (uuid \"0f6a5b1e-0000-4000-8000-000000000032\"))\
             (bus_entry (at 5 6) (size 1.27 -1.27) (uuid \"0f6a5b1e-0000-4000-8000-000000000033\"))",
        ))
        .unwrap();
        let Item::Bus(bus) = &file.document.items[0] else {
            panic!("bus")
        };
        assert_eq!(
            bus.points,
            [point(1.0, 2.0), point(3.0, 4.0), point(3.0, 6.0)]
        );
        assert_eq!(bus.uuid, id("000000000032"));

        let Item::BusEntry(entry) = &file.document.items[1] else {
            panic!("bus entry")
        };
        assert_eq!(entry.at, point(5.0, 6.0));
        assert_eq!(entry.size, size(1.27, -1.27));
        assert_eq!(entry.uuid, id("000000000033"));

        assert_eq!(
            read_schematic(&header(
                "(bus (uuid \"0f6a5b1e-0000-4000-8000-000000000032\"))"
            ))
            .unwrap_err(),
            ReadError::Missing("pts")
        );
    }

    // ---- sheets ---------------------------------------------------------

    /// A sheet at the origin with the pins given as `(name, direction)`.
    fn sheet_node(pins: &[(&str, &str)]) -> String {
        let pins = pins
            .iter()
            .enumerate()
            .map(|(index, (name, direction))| {
                format!(
                    "(pin \"{name}\" {direction} (at {} 5 180) (uuid \"0f6a5b1e-0000-4000-8000-00000000004{index}\"))",
                    10 + index
                )
            })
            .collect::<String>();
        format!(
            "(sheet (at 1 2) (size 30.48 20.32) (stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0))\
             (uuid \"0f6a5b1e-0000-4000-8000-000000000031\")\
             (property \"Sheetname\" \"amp\" (at 1 0 0) (effects (font (size 1.27 1.27)) (justify left bottom)))\
             (property \"Sheetfile\" \"amp.kicad_sch\" (at 1 23 0) (effects (font (size 1.27 1.27)) (justify left top)))\
             (instances (project \"\" (path \"/\" (page \"2\")))) {pins})"
        )
    }

    #[test]
    fn a_sheet_is_read_with_its_name_file_and_size() {
        let file = read_schematic(&header(&sheet_node(&[]))).unwrap();
        let Item::Sheet(sheet) = &file.document.items[0] else {
            panic!("sheet")
        };
        assert_eq!(sheet.uuid, id("000000000031"));
        assert_eq!(sheet.name, "amp");
        assert_eq!(sheet.file, "amp.kicad_sch");
        assert_eq!(sheet.at, point(1.0, 2.0));
        assert_eq!(sheet.size, size(30.48, 20.32));
        assert!(sheet.pins.is_empty());
    }

    #[test]
    fn sheet_pins_are_read_with_every_direction_kicad_10_writes() {
        let file = read_schematic(&header(&sheet_node(&[
            ("A", "input"),
            ("B", "output"),
            ("C", "bidirectional"),
            ("D", "tri_state"),
            ("E", "passive"),
        ])))
        .unwrap();
        let Item::Sheet(sheet) = &file.document.items[0] else {
            panic!("sheet")
        };
        let found: Vec<(&str, Point, SheetPinDirection, Uuid)> = sheet
            .pins
            .iter()
            .map(|pin| (pin.name.as_str(), pin.at, pin.direction, pin.uuid))
            .collect();
        assert_eq!(
            found,
            [
                (
                    "A",
                    point(10.0, 5.0),
                    SheetPinDirection::Input,
                    id("000000000040")
                ),
                (
                    "B",
                    point(11.0, 5.0),
                    SheetPinDirection::Output,
                    id("000000000041")
                ),
                (
                    "C",
                    point(12.0, 5.0),
                    SheetPinDirection::Bidirectional,
                    id("000000000042")
                ),
                (
                    "D",
                    point(13.0, 5.0),
                    SheetPinDirection::TriState,
                    id("000000000043")
                ),
                (
                    "E",
                    point(14.0, 5.0),
                    SheetPinDirection::Passive,
                    id("000000000044")
                ),
            ]
        );
    }

    #[test]
    fn a_sheet_pin_direction_kicad_10_refuses_is_invalid() {
        for direction in ["free", "unspecified", "bidi"] {
            let err = read_schematic(&header(&sheet_node(&[("A", direction)]))).unwrap_err();
            assert_eq!(
                err,
                ReadError::Invalid {
                    what: "sheet pin direction",
                    value: direction.into()
                },
                "{direction}"
            );
            assert_eq!(
                err.to_string(),
                format!("invalid sheet pin direction: `{direction}`")
            );
        }
    }

    #[test]
    fn a_sheet_without_a_name_or_a_file_is_an_error() {
        let without_file = sheet_node(&[]).replace(
            "(property \"Sheetfile\" \"amp.kicad_sch\" (at 1 23 0) (effects (font (size 1.27 1.27)) (justify left top)))",
            "",
        );
        assert_eq!(
            read_schematic(&header(&without_file)).unwrap_err(),
            ReadError::Missing("Sheetfile")
        );
        let without_name = sheet_node(&[]).replace(
            "(property \"Sheetname\" \"amp\" (at 1 0 0) (effects (font (size 1.27 1.27)) (justify left bottom)))",
            "",
        );
        assert_eq!(
            read_schematic(&header(&without_name)).unwrap_err(),
            ReadError::Missing("Sheetname")
        );
    }

    /// The two-level fixture: a root that places `child.kicad_sch` twice.
    fn hierarchy_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/kicad-10/hier")
    }

    fn sheets(doc: &Schematic) -> Vec<&Sheet> {
        doc.items
            .iter()
            .filter_map(|item| match item {
                Item::Sheet(sheet) => Some(sheet),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_a_two_level_hierarchy() {
        let dir = hierarchy_dir();
        let root =
            read_schematic(&std::fs::read_to_string(dir.join("root.kicad_sch")).unwrap()).unwrap();
        assert_eq!(root.document.uuid, id("000000000300"));
        assert!(root.lib_symbols.is_empty());
        assert_eq!(
            root.document.items.iter().map(kind).collect::<Vec<_>>(),
            [
                "wire", "wire", "wire", "wire", "wire", "label", "label", "sheet", "sheet"
            ]
        );

        // the root shows one label and two instances of the same sheet
        assert_eq!(
            labels(&root.document)
                .into_iter()
                .map(|(kind, text, _, _, _)| (kind, text))
                .collect::<Vec<_>>(),
            [(LabelKind::Local, "DRV"), (LabelKind::Global, "OUT")]
        );
        let placed = sheets(&root.document);
        assert_eq!(placed.len(), 2);
        assert_eq!(placed[0].name, "amp_a");
        assert_eq!(placed[0].file, "child.kicad_sch");
        assert_eq!(placed[0].at, point(20.32, 20.32));
        assert_eq!(placed[0].size, size(30.48, 20.32));
        assert_eq!(placed[0].uuid, id("000000000301"));
        assert_eq!(placed[1].name, "amp_b");
        assert_eq!(placed[1].file, "child.kicad_sch");
        assert_eq!(placed[1].at, point(80.01, 20.32));
        assert_ne!(placed[0].uuid, placed[1].uuid);

        let pins = |sheet: &Sheet| -> Vec<(String, Point, SheetPinDirection)> {
            sheet
                .pins
                .iter()
                .map(|pin| (pin.name.clone(), pin.at, pin.direction))
                .collect()
        };
        let pin = |name: &str, x: f64, y: f64, direction| (name.to_owned(), point(x, y), direction);
        assert_eq!(
            pins(placed[0]),
            [
                pin("VIN", 20.32, 25.4, SheetPinDirection::Input),
                pin("VOUT", 50.8, 30.48, SheetPinDirection::Output),
            ]
        );
        assert_eq!(
            pins(placed[1]),
            [
                pin("VIN", 80.01, 25.4, SheetPinDirection::Input),
                pin("VOUT", 110.49, 30.48, SheetPinDirection::Output),
            ]
        );

        // the sheet below, read from the file the sheet names beside the root
        let child_text = std::fs::read_to_string(dir.join(&placed[0].file)).unwrap();
        let child = read_schematic(&child_text).unwrap();
        assert_eq!(child.document.uuid, id("000000000303"));
        // KiCad saves the power symbol after the other symbols, so its label is last
        assert_eq!(
            child.document.items.iter().map(kind).collect::<Vec<_>>(),
            [
                "wire", "wire", "wire", "wire", "wire", "label", "label", "label", "symbol",
                "symbol", "label"
            ]
        );
        assert_eq!(
            labels(&child.document),
            [
                (
                    LabelKind::Local,
                    "N1",
                    point(30.48, 26.67),
                    Degrees(0.0),
                    id("0000000003a0")
                ),
                (
                    LabelKind::Hierarchical,
                    "VIN",
                    point(20.32, 26.67),
                    Degrees(180.0),
                    id("0000000003a1")
                ),
                (
                    LabelKind::Hierarchical,
                    "VOUT",
                    point(50.8, 30.48),
                    Degrees(0.0),
                    id("0000000003a2")
                ),
                (
                    LabelKind::Power,
                    "GND",
                    point(66.04, 43.18),
                    Degrees(0.0),
                    id("0000000003d0")
                ),
            ]
        );

        // what the root sees as pins, the sheet below declares as hierarchical labels
        let mut pin_names: Vec<&str> = placed[0].pins.iter().map(|pin| pin.name.as_str()).collect();
        pin_names.sort_unstable();
        let mut label_names: Vec<&str> = labels(&child.document)
            .into_iter()
            .filter(|(kind, _, _, _, _)| *kind == LabelKind::Hierarchical)
            .map(|(_, text, _, _, _)| text)
            .collect();
        label_names.sort_unstable();
        assert_eq!(pin_names, ["VIN", "VOUT"]);
        assert_eq!(pin_names, label_names);

        // every symbol below has a reference under each instance of the sheet
        let under = |sheet: &str| format!("/{}/{}", id("000000000300"), id(sheet));
        let references: Vec<Vec<(String, String)>> = child
            .document
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Symbol(symbol) => Some(
                    symbol
                        .instances
                        .iter()
                        .map(|instance| (instance.path.clone(), instance.reference.clone()))
                        .collect(),
                ),
                _ => None,
            })
            .collect();
        assert_eq!(
            references,
            [
                [
                    (under("000000000301"), "R1".to_owned()),
                    (under("000000000302"), "R3".to_owned()),
                ],
                [
                    (under("000000000301"), "R2".to_owned()),
                    (under("000000000302"), "R4".to_owned()),
                ],
            ]
        );

        // KiCad identifies items by UUID: within a file, every one is distinct
        assert_uuids_are_distinct(&root.document);
        assert_uuids_are_distinct(&child.document);
    }

    /// Every UUID a document holds: its items, and the pins of its sheets and
    /// symbols.
    fn uuids(doc: &Schematic) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = doc.items.iter().map(Item::uuid).collect();
        for item in &doc.items {
            match item {
                Item::Sheet(sheet) => ids.extend(sheet.pins.iter().map(|pin| pin.uuid)),
                Item::Symbol(symbol) => ids.extend(symbol.pins.iter().map(|pin| pin.uuid)),
                _ => {}
            }
        }
        ids
    }

    fn assert_uuids_are_distinct(doc: &Schematic) {
        let ids = uuids(doc);
        let unique: std::collections::BTreeSet<Uuid> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "a UUID is used twice");
    }

    fn size(width: f64, height: f64) -> Size {
        Size {
            width: Millimetres(width),
            height: Millimetres(height),
        }
    }

    /// A library pin with every effect omitted except the ones the reader needs.
    fn lib_pin(kind: &str, number: &str, name: &str) -> String {
        format!(
            "(pin {kind} line (at 0 0 0) (length 2.54) \
             (name \"{name}\" (effects (font (size 1 1)))) \
             (number \"{number}\" (effects (font (size 1 1)))))"
        )
    }

    #[test]
    fn lib_symbol_pins_are_read_from_unit_sub_symbols_and_directly() {
        let file = read_schematic(&header(&format!(
            "(lib_symbols (symbol \"A:B\" {} (symbol \"B_0_1\" {} (symbol \"B_2_1\" {}))))",
            lib_pin("input", "3", "CLK"),
            lib_pin("passive", "1", "~"),
            lib_pin("passive", "2", "p")
        )))
        .unwrap();
        assert_eq!(file.lib_symbols.len(), 1);
        let pins = &file.lib_symbols[0].pins;
        let summary: Vec<_> = pins
            .iter()
            .map(|p| (p.number.as_str(), p.name.as_str(), p.unit, p.body_style))
            .collect();
        assert_eq!(
            summary,
            [("3", "CLK", 0, 0), ("1", "~", 0, 1), ("2", "p", 2, 1)]
        );
    }

    // ---- writer ---------------------------------------------------------

    /// Every KiCad 10 fixture, relative to `fixtures/`.
    const KICAD10_FIXTURES: [&str; 4] = [
        "kicad-10/divider.kicad_sch",
        "kicad-10/labels.kicad_sch",
        "kicad-10/hier/root.kicad_sch",
        "kicad-10/hier/child.kicad_sch",
    ];

    #[test]
    fn every_kicad_10_fixture_round_trips_through_the_writer() {
        for path in KICAD10_FIXTURES {
            let text = fixture(&format!("fixtures/{path}"));
            let first = read_schematic(&text).unwrap();
            let written = write_schematic(&first);
            let second = read_schematic(&written)
                .unwrap_or_else(|error| panic!("{path}: {error}\n{written}"));
            assert_eq!(second, first, "{path}");
            // writing the re-read document gives the same text again
            assert_eq!(write_schematic(&second), written, "{path}");
        }
    }

    #[test]
    fn a_written_file_keeps_the_version_and_the_generator() {
        let file = read_schematic(&kicad10()).unwrap();
        assert!(write_schematic(&file).starts_with(
            "(kicad_sch\n\t(version 20260306)\n\t(generator \"eeschema\")\n\
                 \t(uuid \"0f6a5b1e-0000-4000-8000-000000000010\")\n"
        ));
        let mut other = read_schematic(&kicad10()).unwrap();
        other.document.generator = "circuitwright".into();
        other.document.version = 7;
        assert!(
            write_schematic(&other)
                .starts_with("(kicad_sch\n\t(version 7)\n\t(generator \"circuitwright\")\n")
        );
    }

    /// The children of the `kicad_sch` root of a written file.
    fn roots(text: &str) -> Vec<Sexp> {
        items(&crate::sexpr::parse(text).unwrap()[0]).to_vec()
    }

    /// The `(name ...)` children of a list node, in file order.
    fn lists<'a>(node: &'a [Sexp], name: &str) -> Vec<&'a [Sexp]> {
        node.iter()
            .filter(|node| head(node) == Some(name))
            .map(items)
            .collect()
    }

    #[test]
    fn a_power_label_is_written_as_a_power_symbol() {
        let file = read_schematic(&labels_fixture()).unwrap();
        let written = write_schematic(&file);
        let root = roots(&written);
        let symbols = lists(&root, "symbol");
        assert_eq!(symbols.len(), 4);

        // the power symbols come where their labels are in the document
        let gnd = &symbols[1];
        assert_eq!(text(child(gnd, "lib_id").unwrap(), 1), Ok("power:GND"));
        let at = child(gnd, "at").unwrap();
        assert_eq!(
            (number(at, 1), number(at, 2), number(at, 3)),
            (Ok(50.8), Ok(81.28), Ok(0.0))
        );
        assert_eq!(
            text(child(gnd, "uuid").unwrap(), 1).unwrap(),
            id("000000000242").to_string()
        );
        let fields = |node: &[Sexp]| -> Vec<(String, String, Option<bool>)> {
            lists(node, "property")
                .into_iter()
                .map(|p| {
                    (
                        text(p, 1).unwrap().to_owned(),
                        text(p, 2).unwrap().to_owned(),
                        flag(p, "hide"),
                    )
                })
                .collect()
        };
        assert_eq!(
            fields(gnd),
            [
                ("Reference".to_owned(), "#PWR02".to_owned(), Some(true)),
                ("Value".to_owned(), "GND".to_owned(), None),
            ]
        );
        let pins = lists(gnd, "pin");
        assert_eq!(pins.len(), 1);
        assert_eq!(text(pins[0], 1), Ok("1"));
        let pin_uuid = text(child(pins[0], "uuid").unwrap(), 1).unwrap();
        assert_eq!(
            pin_uuid.parse::<Uuid>().unwrap(),
            power_pin_uuid(id("000000000242"))
        );
        assert_ne!(pin_uuid, id("000000000242").to_string());
        let instances = child(gnd, "instances").unwrap();
        let project = &lists(instances, "project")[0];
        assert_eq!(text(project, 1), Ok(""));
        let path = &lists(project, "path")[0];
        assert_eq!(text(path, 1), Ok("/0f6a5b1e-0000-4000-8000-000000000200"));
        assert_eq!(text(child(path, "reference").unwrap(), 1), Ok("#PWR02"));

        // +5V is the first power label in the document, so it is #PWR01
        assert_eq!(fields(symbols[0])[0].1, "#PWR01");
        // the resistors keep their fields
        assert_eq!(
            fields(symbols[3])[0],
            ("Reference".to_owned(), "R2".to_owned(), None)
        );
    }

    #[test]
    fn a_power_label_without_a_library_symbol_gets_one() {
        let mut doc = Schematic::new("circuitwright");
        doc.version = KICAD10_VERSION;
        let label = Label::new(LabelKind::Power, "+3V3", point(1.0, 2.0), Degrees(90.0));
        doc.items.push(Item::Label(label.clone()));
        let file = SchematicFile {
            document: doc,
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        };
        let written = write_schematic(&file);
        let reread = read_schematic(&written).unwrap();
        assert_eq!(reread.document, file.document);
        // the document is equal, and the library gained what makes it a power label
        assert_eq!(
            reread
                .lib_symbols
                .iter()
                .map(|lib| (lib.lib_id.as_str(), lib.power))
                .collect::<Vec<_>>(),
            [("power:+3V3", Some(PowerScope::Global))]
        );
        assert_eq!(reread.lib_symbols[0].pins.len(), 1);
        assert_eq!(reread.lib_symbols[0].pins[0].number, "1");
        // a label of any other kind needs no library symbol
        let mut doc = Schematic::new("circuitwright");
        doc.items.push(Item::Label(Label::new(
            LabelKind::Global,
            "+3V3",
            point(1.0, 2.0),
            Degrees(0.0),
        )));
        let root = roots(&write_schematic(&SchematicFile {
            document: doc,
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        }));
        assert!(lists(lists(&root, "lib_symbols")[0], "symbol").is_empty());
    }

    #[test]
    fn the_fixtures_library_symbols_carry_their_graphics() {
        let file = read_schematic(&kicad10()).unwrap();
        let lib = &file.lib_symbols[0];
        assert_eq!(
            lib.graphics,
            [Graphic {
                shape: Shape::Rectangle {
                    start: point(-1.016, -2.54),
                    end: point(1.016, 2.54),
                },
                fill: Fill::None,
                unit: 0,
                body_style: 1,
            }]
        );
        // `Device:R` hides its pin numbers; its pin names are empty anyway
        assert!(!lib.pin_numbers);
        assert!(lib.pin_names);
        assert_eq!(lib.pin_name_offset, Millimetres(0.0));

        // A power symbol hides both, and draws its sign with polylines
        let file = read_schematic(&labels_fixture()).unwrap();
        let gnd = file
            .lib_symbols
            .iter()
            .find(|lib| lib.lib_id == "power:GND")
            .unwrap();
        assert!(!gnd.pin_numbers);
        assert!(!gnd.pin_names);
        let Shape::Polyline(points) = &gnd.graphics[0].shape else {
            panic!("the earth symbol is a polyline: {:?}", gnd.graphics);
        };
        assert_eq!(points[0], point(0.0, 0.0));
        assert_eq!(points[3], point(0.0, -2.54));
        assert_eq!((gnd.graphics[0].unit, gnd.graphics[0].body_style), (0, 1));
    }

    #[test]
    fn every_graphic_kind_is_read_in_its_unit_and_written_back() {
        let library = r#"(lib_symbols
            (symbol "Demo:U"
              (pin_names (offset 1.016) (hide yes))
              (symbol "U_0_1"
                (circle (center 1 2) (radius 3) (stroke (width 0) (type default)) (fill (type background)))
                (arc (start 0 0) (mid 1 1) (end 2 0) (stroke (width 0) (type default)) (fill (type outline)))
                (bezier (pts (xy 0 0) (xy 1 1) (xy 2 1) (xy 3 0)) (stroke (width 0) (type default)) (fill (type none)))
              )
              (symbol "U_2_1"
                (polyline (pts (xy 5 5) (xy 6 6)) (stroke (width 0) (type default)) (fill (type none)))
                (pin input line (at 0 0 0) (length 1) (name "A") (number "1")))
              )
            )"#;
        let file = read_schematic(&header(library)).unwrap();
        let lib = &file.lib_symbols[0];
        let graphics: Vec<(&Shape, Fill, u32, u32)> = lib
            .graphics
            .iter()
            .map(|g| (&g.shape, g.fill, g.unit, g.body_style))
            .collect();
        assert_eq!(
            graphics,
            [
                (
                    &Shape::Circle {
                        centre: point(1.0, 2.0),
                        radius: Millimetres(3.0),
                    },
                    Fill::Background,
                    0,
                    1
                ),
                (
                    &Shape::Arc {
                        start: point(0.0, 0.0),
                        mid: point(1.0, 1.0),
                        end: point(2.0, 0.0),
                    },
                    Fill::Outline,
                    0,
                    1
                ),
                (
                    &Shape::Bezier {
                        start: point(0.0, 0.0),
                        control_a: point(1.0, 1.0),
                        control_b: point(2.0, 1.0),
                        end: point(3.0, 0.0),
                    },
                    Fill::None,
                    0,
                    1
                ),
                (
                    &Shape::Polyline(vec![point(5.0, 5.0), point(6.0, 6.0)]),
                    Fill::None,
                    2,
                    1
                ),
            ]
        );
        assert!(!lib.pin_names);
        assert_eq!(lib.pin_name_offset, Millimetres(1.016));
        assert!(lib.pin_numbers);
        assert_eq!((lib.pins[0].unit, lib.pins[0].body_style), (2, 1));

        // written back: the graphics sit in their unit's sub-symbol, and the
        // file reads the same again
        let written = write_schematic(&file);
        let root = roots(&written);
        let subs = lists(lists(&root, "lib_symbols")[0], "symbol");
        assert_eq!(subs.len(), 1, "{written}");
        let top = subs[0];
        let subs = lists(top, "symbol");
        assert_eq!(subs.len(), 2, "{written}");
        assert_eq!(text(subs[0], 1), Ok("U_0_1"));
        let common = lists(subs[0], "circle").len() + lists(subs[0], "arc").len();
        assert_eq!(common, 2);
        let unit = subs[1];
        assert_eq!(text(unit, 1), Ok("U_2_1"));
        assert_eq!(lists(unit, "polyline").len(), 1);
        assert_eq!(lists(unit, "pin").len(), 1);
        let names = child(top, "pin_names").unwrap();
        assert_eq!(flag(names, "hide"), Some(true));
        assert_eq!(number(child(names, "offset").unwrap(), 1), Ok(1.016));
        assert_eq!(read_schematic(&written).unwrap(), file);
    }

    #[test]
    fn a_bad_graphic_is_an_error_naming_what_is_wrong() {
        for (graphic, error) in [
            (
                "(polyline (pts (xy nope 1)))",
                ReadError::Invalid {
                    what: "number",
                    value: "Symbol(\"nope\")".to_owned(),
                },
            ),
            (
                "(arc (start 0 0) (mid 1 1) (end 2 0) (fill (type spray)))",
                ReadError::Invalid {
                    what: "fill type",
                    value: "spray".to_owned(),
                },
            ),
            (
                "(bezier (pts (xy 0 0) (xy 1 1)) (fill (type none)))",
                ReadError::Invalid {
                    what: "bezier points",
                    value: "2 points".to_owned(),
                },
            ),
        ] {
            let text = header(&format!(
                "(lib_symbols (symbol \"Demo:X\" (symbol \"X_0_1\" {graphic})))"
            ));
            assert_eq!(read_schematic(&text).unwrap_err(), error, "{graphic}");
        }
    }

    #[test]
    fn every_label_kind_is_written_under_its_own_node_name() {
        let mut doc = Schematic::new("circuitwright");
        doc.version = KICAD10_VERSION;
        for kind in [LabelKind::Local, LabelKind::Global, LabelKind::Hierarchical] {
            doc.items.push(Item::Label(Label::new(
                kind,
                "V{r \\ out}",
                point(1.0, 2.0),
                Degrees(270.0),
            )));
        }
        let root = roots(&write_schematic(&SchematicFile {
            document: doc,
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        }));
        let names = ["label", "global_label", "hierarchical_label"];
        for (name, node) in names.iter().zip(&root[6..9]) {
            assert_eq!(head(node), Some(*name), "{node:?}");
            assert_eq!(text(items(node), 1), Ok("V{r \\ out}"));
            let shape = lists(items(node), "shape");
            assert_eq!(shape.len(), usize::from(*name != "label"), "{name}");
            let at = child(items(node), "at").unwrap();
            assert_eq!(
                (number(at, 1), number(at, 2), number(at, 3)),
                (Ok(1.0), Ok(2.0), Ok(270.0))
            );
        }
    }

    #[test]
    fn a_mirrored_symbol_keeps_its_mirror_and_its_flags() {
        let file = read_schematic(&kicad10()).unwrap();
        let mut r2 = match &file.document.items[7] {
            Item::Symbol(symbol) => symbol.clone(),
            _ => panic!("eighth item is R2"),
        };
        r2.at.mirror = Some(Mirror::Y);
        r2.in_bom = false;
        r2.dnp = true;
        r2.unit = 2;
        r2.body_style = 3;
        let mut doc = file.document.clone();
        doc.items[7] = Item::Symbol(r2);
        let root = roots(&write_schematic(&SchematicFile {
            document: doc,
            lib_symbols: file.lib_symbols.clone(),
            power_references: Vec::new(),
        }));
        let node = &lists(&root, "symbol")[1];
        let mut children = node.iter().map(head).collect::<Vec<_>>();
        children.dedup();
        assert_eq!(
            children[2..7],
            [
                Some("at"),
                Some("mirror"),
                Some("unit"),
                Some("body_style"),
                Some("exclude_from_sim")
            ]
        );
        assert_eq!(text(child(node, "mirror").unwrap(), 1), Ok("y"));
        assert_eq!(text(child(node, "in_bom").unwrap(), 1), Ok("no"));
        assert_eq!(text(child(node, "dnp").unwrap(), 1), Ok("yes"));
        assert_eq!(count(child(node, "unit").unwrap(), "unit"), Ok(2));
        assert_eq!(
            count(child(node, "body_style").unwrap(), "body_style"),
            Ok(3)
        );
        // the unmirrored R1 has no mirror node at all
        assert!(child(lists(&root, "symbol")[0], "mirror").is_err());
    }

    #[test]
    fn the_references_of_one_project_share_a_project_node() {
        let mut doc = Schematic::new("circuitwright");
        doc.version = KICAD10_VERSION;
        let mut symbol = SymbolInstance::new(
            "Device:R",
            Placement {
                position: point(0.0, 0.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        );
        for (project, path, reference) in [
            ("a", "/1", "R1"),
            ("a", "/2", "R2"),
            ("b", "/1", "R9"),
            ("a", "/3", "R3"),
        ] {
            symbol.instances.push(SymbolInstanceRef {
                project: project.into(),
                path: path.into(),
                reference: reference.into(),
                unit: 1,
            });
        }
        // a symbol without instances is written without an instances node
        symbol.properties.push(Property {
            name: "Reference".into(),
            value: "R1".into(),
            hidden: false,
        });
        doc.items.push(Item::Symbol(symbol));
        let mut bare = SymbolInstance::new(
            "Device:R",
            Placement {
                position: point(0.0, 0.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        );
        bare.properties.push(Property {
            name: "Reference".into(),
            value: "R2".into(),
            hidden: false,
        });
        doc.items.push(Item::Symbol(bare));
        let root = roots(&write_schematic(&SchematicFile {
            document: doc,
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        }));
        let symbols = lists(&root, "symbol");
        let projects = lists(child(symbols[0], "instances").unwrap(), "project");
        let summary = |project: &[Sexp]| {
            (
                text(project, 1).unwrap().to_owned(),
                lists(project, "path")
                    .into_iter()
                    .map(|path| {
                        (
                            text(path, 1).unwrap().to_owned(),
                            text(child(path, "reference").unwrap(), 1)
                                .unwrap()
                                .to_owned(),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            projects
                .iter()
                .map(|project| summary(project))
                .collect::<Vec<_>>(),
            [
                (
                    "a".to_owned(),
                    vec![
                        ("/1".to_owned(), "R1".to_owned()),
                        ("/2".to_owned(), "R2".to_owned())
                    ]
                ),
                ("b".to_owned(), vec![("/1".to_owned(), "R9".to_owned())]),
                ("a".to_owned(), vec![("/3".to_owned(), "R3".to_owned())]),
            ]
        );
        assert!(child(symbols[1], "instances").is_err());
    }

    #[test]
    fn numbers_are_written_to_kicad_s_precision_without_a_float_tail() {
        let mut doc = Schematic::new("circuitwright");
        doc.version = KICAD10_VERSION;
        doc.items.push(Item::Wire(Wire::new(vec![
            Point {
                x: Millimetres(0.1 + 0.2),
                y: Millimetres(1.0 / 3.0),
            },
            Point {
                x: Millimetres(50.8),
                y: Millimetres(-2.0),
            },
        ])));
        let written = write_schematic(&SchematicFile {
            document: doc,
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        });
        assert!(
            written.contains("\t\t\t(xy 0.3 0.333333)\n\t\t\t(xy 50.8 -2)\n"),
            "{written}"
        );
        assert!(!written.contains("0000004"), "{written}");
    }

    #[test]
    fn a_bent_wire_is_written_as_straight_ones() {
        let at = |x: f64, y: f64| Point { x: Millimetres(x), y: Millimetres(y) };
        let mut doc = Schematic::new("circuitwright");
        doc.version = KICAD10_VERSION;
        let wire = Wire::new(vec![at(0.0, 0.0), at(5.0, 0.0), at(5.0, 5.0), at(9.0, 5.0)]);
        let first = wire.uuid;
        doc.items.push(Item::Wire(wire));
        let file =
            SchematicFile { document: doc, lib_symbols: Vec::new(), power_references: Vec::new() };
        let back = read_schematic(&write_schematic(&file)).unwrap().document;
        let wires: Vec<&Wire> = back
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Wire(wire) => Some(wire),
                _ => None,
            })
            .collect();
        assert_eq!(wires.len(), 3);
        assert!(wires.iter().all(|wire| wire.points.len() == 2));
        assert_eq!(wires[0].uuid, first);
        assert_eq!(wires[0].points[1], wires[1].points[0]);
        assert!(wires[1].uuid != first && wires[1].uuid != wires[2].uuid);
    }

    #[test]
    fn a_written_sheet_has_its_properties_and_pins() {
        let file = read_schematic(&fixture("fixtures/kicad-10/hier/root.kicad_sch")).unwrap();
        let root = roots(&write_schematic(&file));
        let sheet = &lists(&root, "sheet")[1];
        let at = child(sheet, "at").unwrap();
        assert_eq!((number(at, 1), number(at, 2)), (Ok(80.01), Ok(20.32)));
        let size = child(sheet, "size").unwrap();
        assert_eq!((number(size, 1), number(size, 2)), (Ok(30.48), Ok(20.32)));
        let properties = lists(sheet, "property");
        assert_eq!(text(properties[0], 2), Ok("amp_b"));
        assert_eq!(text(properties[1], 2), Ok("child.kicad_sch"));
        let pins = lists(sheet, "pin");
        assert_eq!(
            pins.iter()
                .map(|pin| (text(pin, 1).unwrap(), text(pin, 2).unwrap()))
                .collect::<Vec<_>>(),
            [("VIN", "input"), ("VOUT", "output")]
        );
        // the items are written in document order, between the library and the page
        let names: Vec<&str> = root.iter().filter_map(head).collect();
        assert_eq!(
            names[..5],
            ["version", "generator", "uuid", "paper", "lib_symbols"]
        );
        assert_eq!(names[names.len() - 1], "sheet_instances");
    }

    /// A net of a kicad-cli netlist: its name and its sorted `(ref, pin)` nodes.
    type Net = (String, Vec<(String, String)>);

    /// The nets of a kicad-cli netlist, sorted by name.
    fn nets(netlist: &str) -> Vec<Net> {
        let root = roots(netlist);
        let mut nets: Vec<Net> = lists(lists(&root, "nets")[0], "net")
            .into_iter()
            .map(|net| {
                let mut nodes: Vec<(String, String)> = lists(net, "node")
                    .into_iter()
                    .map(|node| {
                        (
                            text(child(node, "ref").unwrap(), 1).unwrap().to_owned(),
                            text(child(node, "pin").unwrap(), 1).unwrap().to_owned(),
                        )
                    })
                    .collect();
                nodes.sort();
                (
                    text(child(net, "name").unwrap(), 1).unwrap().to_owned(),
                    nodes,
                )
            })
            .collect();
        nets.sort();
        nets
    }

    /// The nets of the file `base/rel` as `kicad-cli sch export netlist`
    /// reports them: `Err` with kicad-cli's complaint when it rejects the
    /// file, `None` where kicad-cli is not installed.
    fn kicad_cli_nets(base: &std::path::Path, rel: &str) -> Option<Result<Vec<Net>, String>> {
        let out = base.join("out.net");
        let output = cw_core::tools::command(cw_core::tools::KICAD)
            .args(["sch", "export", "netlist", "--format", "kicadsexpr", "-o"])
            .arg(&out)
            .arg(base.join(rel))
            .output()
            .ok()?;
        if !output.status.success() {
            return Some(Err(String::from_utf8_lossy(&output.stderr).into_owned()));
        }
        Some(Ok(nets(&std::fs::read_to_string(out).unwrap())))
    }

    #[test]
    fn kicad_cli_exports_the_same_nets_from_the_written_fixtures() {
        let dir = std::env::temp_dir().join(format!("cw-kicad-{}", Uuid::new_v4()));
        let original = dir.join("original");
        let written = dir.join("written");
        std::fs::create_dir_all(original.join("kicad-10/hier")).unwrap();
        std::fs::create_dir_all(written.join("kicad-10/hier")).unwrap();
        for path in KICAD10_FIXTURES {
            let text = fixture(&format!("fixtures/{path}"));
            std::fs::write(original.join(path), &text).unwrap();
            std::fs::write(
                written.join(path),
                write_schematic(&read_schematic(&text).unwrap()),
            )
            .unwrap();
        }
        for path in KICAD10_FIXTURES {
            // the installed kicad-cli is the ground truth; where it is
            // missing this test says nothing, so make that visible
            let Some(expected) = kicad_cli_nets(&original, path) else {
                eprintln!("kicad-cli is not installed: skipping");
                return;
            };
            let expected = expected.unwrap_or_else(|complaint| panic!("{path}: {complaint}"));
            let found = kicad_cli_nets(&written, path)
                .unwrap()
                .unwrap_or_else(|complaint| {
                    panic!(
                        "written {path}: {complaint}\n{}",
                        std::fs::read_to_string(written.join(path)).unwrap()
                    )
                });
            assert_eq!(found, expected, "{path}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn header(items: &str) -> String {
        format!(
            "(kicad_sch (version 20260306) (generator \"eeschema\") (uuid \"0f6a5b1e-0000-4000-8000-000000000010\") {items})"
        )
    }

    fn point(x: f64, y: f64) -> cw_core::geometry::Point {
        cw_core::geometry::Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn id(suffix: &str) -> uuid::Uuid {
        uuid::Uuid::parse_str(&format!("0f6a5b1e-0000-4000-8000-{suffix}")).unwrap()
    }

    fn kind(item: &Item) -> &'static str {
        match item {
            Item::Symbol(_) => "symbol",
            Item::Wire(_) => "wire",
            Item::Junction(_) => "junction",
            Item::Label(_) => "label",
            Item::Sheet(_) => "sheet",
            Item::Bus(_) => "bus",
            Item::BusEntry(_) => "bus_entry",
            Item::NoConnect(_) => "no_connect",
            Item::Text(_) => "text",
        }
    }
}

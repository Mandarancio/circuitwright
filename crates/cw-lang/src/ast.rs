//! AST for the `.ecl` circuit DSL.
//!
//! One `Document` is the root: a list of top-level items (project, board,
//! circuit definitions, net declarations, assignments, connection chains).
//! The document model (cw-doc) will consume this AST.

use crate::span::Span;
use crate::units::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub items: Vec<Item>,
    /// The text of KiCad's design rules beside the entry file.
    pub kicad_rules: Option<String>,
}

/// The file of KiCad's design rules, in KiCad's own language.
pub const KICAD_RULES: &str = "kicad.kicad_dru";

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Import(Import),
    /// A file imported by name, in place of its `Import` once resolved.
    Module(Module),
    /// A file of SPICE models, in place of its `Import` once resolved.
    Models(ModelFile),
    /// `param pull = 10k`.
    Param(Param),
    /// `simulate { … }` outside a project block.
    Simulate(SimBlock),
    Project(ProjectBlock),
    Board(BoardBlock),
    Circuit(CircuitDef),
    Part(PartDef),
    NetDecl(NetDecl),
    /// `interface i2c data, clock`.
    Interface(Interface),
    /// `sheet { place U1 at 20, 10 }`.
    Sheet(SheetBlock),
    Test(TestBlock),
    /// `firmware U3 "build/app.elf"`.
    Firmware(Firmware),
    /// `fpga U5 { … }`.
    Fpga(Fpga),
    Behaviour(Behaviour),
    Assign(Assign),
    Connect(Connect),
}

// ---------------------------------------------------------------- import

/// `import …`: another file of the same project. The path is relative to
/// the importing file, or to the project.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    pub path: String,
    pub names: ImportNames,
    pub span: Span,
}

/// What an import brings in.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportNames {
    /// `import "power.ecl"`: all of it, as if it were written here.
    All,
    /// `import "filters.ecl" as filters`: its circuits and parameters, as
    /// `filters.lowpass`.
    As(Ident),
    /// `import lowpass, highpass from "filters.ecl"`: these.
    Only(Vec<Ident>),
}

/// A file imported by name. Only its circuits and parameters can be used:
/// parts, nets and tests of its own are not part of the design.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub names: ImportNames,
    pub items: Vec<Item>,
    pub span: Span,
}

/// `import "parts.lib"`: a file of SPICE models. Parts whose value or kind
/// is the name of a model in it use that.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelFile {
    /// The path as the code has it.
    pub path: String,
    pub text: std::sync::Arc<str>,
    pub span: Span,
}

/// Whether an import is of SPICE models, going by the file's name.
pub fn is_model_file(path: &str) -> bool {
    const KNOWN: [&str; 16] = [
        "lib", "mod", "model", "models", "mdl", "sub", "subckt", "cir", "ckt", "sp", "spi",
        "spice", "inc", "dio", "bjt", "mos",
    ];
    let extension = path.rsplit_once('.').map(|(_, extension)| extension.to_lowercase());
    extension.is_some_and(|extension| KNOWN.contains(&extension.as_str()))
}

/// `firmware U3 "build/app.elf"`: the program that a chip runs, as an ELF, HEX
/// or UF2 file.
#[derive(Debug, Clone, PartialEq)]
pub struct Firmware {
    pub part: Ident,
    /// The path as the code has it, and where that is.
    pub path: String,
    pub place: Span,
    /// Where the file is, once the project is resolved.
    pub file: std::path::PathBuf,
    /// Of the chip, in hertz, when it is not the program that sets it.
    pub clock: Option<Value>,
    pub span: Span,
}

/// `behaviour U8 "models/tmp.toml"`: how a chip answers on its bus, by a model
/// in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Behaviour {
    pub part: Ident,
    /// The path as the code has it, and where that is.
    pub path: String,
    pub place: Span,
    /// Where the file is, once the project is resolved.
    pub file: std::path::PathBuf,
    pub span: Span,
}

/// `fpga U5 { … }`: the design that an FPGA has, and its ports by the nets
/// of the board.
#[derive(Debug, Clone, PartialEq)]
pub struct Fpga {
    pub part: Ident,
    pub top: Option<Ident>,
    pub sources: Vec<Source>,
    pub ports: Vec<FpgaPort>,
    pub span: Span,
}

/// `source "rtl/top.v"`.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub path: String,
    /// Where the file is, once the project is resolved.
    pub file: std::path::PathBuf,
    pub span: Span,
}

/// `port led = LED1 pull up drive 8mA`, or `clock clk = CLK12 12MHz`.
#[derive(Debug, Clone, PartialEq)]
pub struct FpgaPort {
    /// As the design has it: `led`, or `d[3]`.
    pub name: Ident,
    pub net: Ident,
    pub pull: Option<Pull>,
    pub drive: Option<Value>,
    /// How fast the clock is that comes in there.
    pub clock: Option<Value>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pull {
    Up,
    Down,
}

/// `param pull = 10k`: a value by name. In a circuit it is the default,
/// which `U1 = stage { pull = 1k }` replaces.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: Ident,
    pub value: ParamValue,
    pub span: Span,
}

// ---------------------------------------------------------------- test

/// A `test` block: steps by a common name, done one after the other.
///
/// ```text
/// test "divider" {
///     value R1 = 10k
///     voltage out = 2.5V +- 5%
/// }
/// test "a bouncing button counts once" {
///     press SW1 bounce 5ms
///     level out = high within 30ms
///     count out rising = 1
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct TestBlock {
    pub name: String,
    pub steps: Vec<Step>,
    /// `repeat 20`: with as many seeds.
    pub repeat: Option<u32>,
    /// `seed 7`: what is random is as with this number.
    pub seed: Option<u32>,
    pub span: Span,
}

impl TestBlock {
    /// The nets and parts it names, and whether each is a net.
    pub fn names(&self) -> Vec<(&str, Span, bool)> {
        fn of_check<'a>(check: &'a Check, names: &mut Vec<(&'a str, Span, bool)>) {
            let net = check.kind.is_of_net();
            names.push((check.target.as_str(), check.place, net));
            names.extend(check.second.iter().map(|(name, _)| (name.name.as_str(), name.span, net)));
        }
        fn of_action<'a>(action: &'a Action, names: &mut Vec<(&'a str, Span, bool)>) {
            match &action.kind {
                ActionKind::Run(_) => {}
                ActionKind::Drive { net, .. } => names.push((&net.name, net.span, true)),
                ActionKind::Contact { part, .. }
                | ActionKind::Set { part, .. }
                | ActionKind::Send { part, .. }
                | ActionKind::Open(part)
                | ActionKind::Short(part) => names.push((&part.name, part.span, false)),
            }
        }
        let mut names = Vec::new();
        for step in &self.steps {
            match step {
                Step::Check(check) => of_check(check, &mut names),
                Step::Act(action) => of_action(action, &mut names),
                Step::Await(event) => {
                    of_check(&event.check, &mut names);
                    event.actions.iter().for_each(|action| of_action(action, &mut names));
                }
            }
        }
        names
    }

    pub fn checks(&self) -> impl Iterator<Item = &Check> {
        self.steps.iter().filter_map(|step| match step {
            Step::Check(check) => Some(check),
            Step::Act(_) | Step::Await(_) => None,
        })
    }

    pub fn actions(&self) -> impl Iterator<Item = &Action> {
        self.steps.iter().flat_map(|step| match step {
            Step::Act(action) => std::slice::from_ref(action),
            Step::Await(event) => &event.actions,
            Step::Check(_) => &[],
        })
    }

    /// Whether time passes in it or something is done to the circuit: else
    /// it looks at the operating point.
    pub fn is_timed(&self) -> bool {
        self.actions().next().is_some()
            || self.checks().any(|check| check.when != When::Now || check.kind.needs_time() || check.kind == TestKind::Level)
    }
}

/// One line of a `test` block.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Check(Check),
    Act(Action),
    /// `when console U3 contains "ready" { press SW1 }`.
    Await(Event),
}

/// What is done as soon as something is so, while the test goes on.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// A `console`, a `bus` or a `level`.
    pub check: Check,
    pub actions: Vec<Action>,
    pub span: Span,
}

/// What a test does to the circuit.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub kind: ActionKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActionKind {
    /// `run 50ms`: time passes.
    Run(Value),
    /// `press SW1 bounce 5ms`, or `release`: the contact is closed or not,
    /// and chatters for that long.
    Contact { part: Ident, closed: bool, bounce: Option<Value> },
    /// `set RV1 30%`, or `set R5 2k`; `set U8 temperature 30C` for what a
    /// model measures.
    Set { part: Ident, input: Option<Ident>, value: Value },
    /// `drive in sine 1kHz 2V`.
    Drive { net: Ident, wave: Wave },
    /// `send U3 "speed 50"`: a line to its serial port.
    Send { part: Ident, text: String },
    /// `open R4`: no current through it from now on.
    Open(Ident),
    /// `short C2`: its two ends are joined from now on.
    Short(Ident),
}

/// A signal on a net.
#[derive(Debug, Clone, PartialEq)]
pub enum Wave {
    /// `4V`.
    Level(Value),
    /// `pwm 25kHz 40% 3.3V`; `square 1kHz 5V` is one of half the time.
    Pwm { frequency: Value, duty: f64, high: Value },
    /// `sine 1kHz 2V offset 1V`, by its amplitude.
    Sine { frequency: Value, amplitude: Value, offset: Option<Value> },
    /// `pulse 5V to 4V for 10ms`, and back.
    Pulse { from: Value, to: Value, length: Value },
    /// `ramp 0V to 5V for 10ms`, where it stays.
    Ramp { from: Value, to: Value, length: Value },
    /// `file "in.csv"`: a time in seconds and a voltage in each line. The
    /// text is there once the project is resolved.
    File { path: String, text: Option<std::sync::Arc<str>>, span: Span },
}

/// `voltage out = 3.3V +- 1%`, and the like.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub kind: TestKind,
    /// The part, net or pin, as written.
    pub target: String,
    /// Where that is.
    pub place: Span,
    /// `count out rising`: the edges it is about.
    pub edge: Option<Edge>,
    /// `delay in rising to out falling`: what comes second.
    pub second: Option<(Ident, Edge)>,
    /// `at 1.5V`: the voltage between low and high.
    pub threshold: Option<Value>,
    /// For a `level`, 1 is high and 0 low.
    pub comparison: Comparison,
    pub expected: Value,
    /// `console U3 contains "ready"`: that text.
    pub text: Option<String>,
    /// How far off is still right; `None` when the code does not say.
    pub tolerance: Option<Tolerance>,
    pub when: When,
    pub span: Span,
}

/// When a check counts.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    /// At this moment.
    Now,
    /// `within 30ms`: at some time in it.
    Within(Value),
    /// `for 10ms`: all of that time.
    For(Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    Rising,
    Falling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    Below,
    Above,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tolerance {
    /// A fraction of the expected value: `+- 5%`, `tolerance = 0.05`.
    Relative(f64),
    /// In the unit of the value: `+- 10mV`.
    Absolute(f64),
}

/// What a test checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestKind {
    /// `voltage <net>`, or `node <net>`: its voltage at the operating point.
    Node,
    /// `value <part>`: a part's `Value` property.
    Value,
    /// `current <part>`: the current through a part.
    Current,
    /// `power <part>`: what it turns into heat.
    Power,
    /// `temperature <part>`: once it has settled, with that power.
    Temperature,
    /// `level <net> = high`.
    Level,
    /// `frequency <net>`.
    Frequency,
    /// `duty <net>`: the part of the time that it is high.
    Duty,
    /// `count <net> rising`: how many edges.
    Count,
    /// `delay <net> rising to <net> falling`.
    Delay,
    /// `console <part> contains "text"`: what its firmware has said.
    Console,
    /// `bus <part> contains "read 48: 32 00"`: what went over its bus.
    Bus,
    /// `running <part>`: its firmware has not crashed.
    Running,
}

impl TestKind {
    /// The words for them, the older ones last.
    pub const WORDS: [(&'static str, TestKind); 14] = [
        ("voltage", TestKind::Node),
        ("current", TestKind::Current),
        ("value", TestKind::Value),
        ("power", TestKind::Power),
        ("temperature", TestKind::Temperature),
        ("level", TestKind::Level),
        ("frequency", TestKind::Frequency),
        ("duty", TestKind::Duty),
        ("count", TestKind::Count),
        ("delay", TestKind::Delay),
        ("console", TestKind::Console),
        ("bus", TestKind::Bus),
        ("running", TestKind::Running),
        ("node", TestKind::Node),
    ];

    pub fn word(self) -> &'static str {
        Self::WORDS.iter().find(|word| word.1 == self).map_or("", |word| word.0)
    }

    /// Whether it is about a net, not a part.
    pub fn is_of_net(self) -> bool {
        use TestKind::*;
        matches!(self, Node | Level | Frequency | Duty | Count | Delay)
    }

    /// Whether it says nothing about one moment.
    pub fn needs_time(self) -> bool {
        matches!(self, Self::Frequency | Self::Duty | Self::Count | Self::Delay | Self::Console | Self::Bus | Self::Running)
    }

    /// The unit it is told in.
    pub fn unit(self) -> &'static str {
        match self {
            Self::Node | Self::Level => "V",
            Self::Current => "A",
            Self::Power => "W",
            Self::Temperature => "°C",
            Self::Frequency => "Hz",
            Self::Delay => "s",
            Self::Value | Self::Duty | Self::Count | Self::Console | Self::Bus | Self::Running => "",
        }
    }
}

// ---------------------------------------------------------------- project

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectBlock {
    pub name: String,
    pub name_span: Span,
    pub body: Vec<ProjectItem>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectItem {
    Sim(SimBlock),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimBlock {
    pub analyses: Vec<Analysis>,
    /// `analog filtered`: the nets that ngspice works out while firmware runs.
    pub analog: Vec<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub kind: Ident, // dc, ac, tran, op, noise, sp, temp
    pub params: Vec<AnalysisParam>,
    pub span: Span,
}

/// A parameter inside an analysis block: `key [ = ] value...`.
/// Handles both `t0 = 0` and positional `dec 10 1 10meg`.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisParam {
    pub key: Ident,
    pub values: Vec<ParamValue>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    Num(Value),
    Str(String),
    Word(String), // bare identifier like `dec` or a net/rail name
}

// ---------------------------------------------------------------- board

#[derive(Debug, Clone, PartialEq)]
pub struct BoardBlock {
    pub name: String,
    pub name_span: Span,
    pub items: Vec<BoardItem>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BoardItem {
    Stackup(Stackup),
    Rules(Rules),
    Place(Box<Place>),
    Route(Route),
    Layers(Layers),
    Plane(Plane),
    Keepout(Keepout),
    Area(Area),
    Pair(Pair),
    Match(Match),
    Shape(Shape),
    Holes(Holes),
    Track(Track),
    Via(Via),
    Text(BoardText),
    Label(PartLabel),
}

/// `text "v1.2" at 10, 5 on bottom rotated 90 size 1.5`, on the silkscreen.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardText {
    pub text: String,
    pub at: [Value; 2],
    pub layer: Option<Ident>,
    pub rot: Option<Value>,
    /// How high its letters are.
    pub size: Option<Value>,
    pub span: Span,
}

/// `label R1 at 0, -2 rotated 90 size 0.8`: where the name of a part is on
/// the silkscreen, from the part. `label R1 off` leaves it out.
#[derive(Debug, Clone, PartialEq)]
pub struct PartLabel {
    pub part: Ident,
    pub shown: bool,
    pub at: Option<[Value; 2]>,
    pub rot: Option<Value>,
    pub size: Option<Value>,
    pub span: Span,
}

/// `layers 4`, or `layers auto` for as few as the tracks need.
#[derive(Debug, Clone, PartialEq)]
pub struct Layers {
    /// `None` for `auto`.
    pub count: Option<Value>,
    pub span: Span,
}

/// `plane GND on inner1`; without a layer it is where planes usually are.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub nets: Vec<Ident>,
    pub layer: Option<Ident>,
    /// The corners of the region it fills, if not all of the board.
    pub within: Option<Vec<[Value; 2]>>,
    pub span: Span,
}

/// `keepout 40, 0 to 60, 12`, or `keepout planes 40, 0 to 60, 12 on top`: an
/// area without copper.
#[derive(Debug, Clone, PartialEq)]
pub struct Keepout {
    /// What may not be there, of `tracks`, `vias` and `planes`; empty for all.
    pub what: Vec<Ident>,
    pub within: Vec<[Value; 2]>,
    /// The layers it is on; empty for all.
    pub layers: Vec<Ident>,
    pub span: Span,
}

/// `area HV 40, 0 to 60, 12 on top clearance 0.6mm`: a part of the board with
/// a name, for a `route` and for the distance between nets in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub name: Ident,
    pub within: Vec<[Value; 2]>,
    /// The layers it is on; empty for all.
    pub layers: Vec<Ident>,
    pub clearance: Option<Value>,
    pub span: Span,
}

/// How large the board is: `size 100, 80`, `format eurocard` or
/// `outline 0, 0 to 50, 0 to 50, 30`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub kind: ShapeKind,
    /// Where its top left is; at 0, 0 when it does not say.
    pub at: Option<[Value; 2]>,
    pub rot: Option<Value>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShapeKind {
    Size { size: [Value; 2], corner: Option<Value> },
    Format { name: Ident, length: Option<Value> },
    Outline(Vec<[Value; 2]>),
}

/// Mounting holes: `hole 5, 5 m3`, or `holes m3 inset 4` for one in each
/// corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Holes {
    /// Where, for a single one.
    pub at: Option<[Value; 2]>,
    pub size: HoleSize,
    pub inset: Option<Value>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HoleSize {
    /// By the screw that goes through: `m3`.
    Screw(Ident),
    /// By its diameter.
    Wide(Value),
}

/// `pair USB_P, USB_N 90ohm` or `pair USB_P, USB_N 0.2mm gap 0.15mm`: two
/// nets side by side.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub nets: [Ident; 2],
    /// The impedance between the two, which gives the width.
    pub ohms: Option<Value>,
    pub width: Option<Value>,
    pub gap: Option<Value>,
    /// What both keep from other nets, and the class they are in.
    pub clearance: Option<Value>,
    pub class: Option<Ident>,
    /// The router leaves them alone.
    pub off: bool,
    pub span: Span,
}

/// `match CLK, D0, D1 within 0.5mm`: nets that are to be equally long.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub nets: Vec<Ident>,
    pub within: Option<Value>,
    pub span: Span,
}

/// `track R1.2 to 15, 8 on bottom to C1.1 width 0.5mm`: copper laid by hand.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The net; `None` when a pin it goes to tells.
    pub net: Option<Ident>,
    pub corners: Vec<Corner>,
    pub width: Option<Value>,
    pub span: Span,
}

/// A corner of a track.
#[derive(Debug, Clone, PartialEq)]
pub struct Corner {
    pub at: Spot,
    /// The layer from here on. Where it changes there is a via.
    pub layer: Option<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    Point([Value; 2]),
    /// The middle of a pin's pad.
    Pin(Ident),
}

/// `via GND at 10, 5`, or `via GND at 10, 5 0.8mm 0.4mm`
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    pub net: Ident,
    pub at: [Value; 2],
    /// Its size and its drill, where they are not those of the rules.
    pub size: Option<[Value; 2]>,
    pub span: Span,
}

/// `stackup jlc04161h_7628`, or `stackup { copper 35um prepreg 0.2mm 4.4 … }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stackup {
    /// That of a maker, or the user's own.
    pub name: Option<Ident>,
    /// The file it is in, when it is the user's own.
    pub file: Option<crate::stackups::StackupFile>,
    /// Copper and what is between it, from the top.
    pub sheets: Vec<StackSheet>,
    /// How many layers of copper, where it says so.
    pub count: Option<Value>,
    pub layers: Vec<Layer>,
    pub span: Span,
}

/// `prepreg 0.21mm 4.4`: its thickness and its dielectric constant.
#[derive(Debug, Clone, PartialEq)]
pub struct StackSheet {
    /// `copper`, `prepreg` or `core`.
    pub kind: Ident,
    pub thickness: Value,
    pub er: Option<Value>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub name_span: Span,
    pub props: Vec<LayerProp>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerProp {
    pub key: Ident,
    pub value: ParamValue,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    pub rules: Vec<Rule>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub name: Ident,
    pub values: Vec<ParamValue>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub part: Ident,
    pub x: Value,
    pub y: Value,
    pub layer: Option<String>,
    pub rot: Option<Value>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub entries: Vec<RouteEntry>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RouteEntry {
    /// A net, a part for all of its nets, or `power` or `all`.
    pub net: Ident,
    pub width: Option<Value>,
    /// `route RF 50ohm`: the impedance, which gives the width.
    pub ohms: Option<Value>,
    /// What it keeps from other nets, and the class of nets it is in.
    pub clearance: Option<Value>,
    pub class: Option<Ident>,
    /// `route SDA off`: the router leaves it alone.
    pub off: bool,
    /// The parts and areas the width is for, where it is not for all of the
    /// way.
    pub near: Vec<Ident>,
    pub span: Span,
}

// ---------------------------------------------------------------- sheet

/// Where things are on the schematic, as far as someone has put them there.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetBlock {
    pub of: SheetOf,
    pub items: Vec<SheetItem>,
    pub span: Span,
}

/// The sheet that a `sheet` block is about.
#[derive(Debug, Clone, PartialEq)]
pub enum SheetOf {
    /// The whole circuit.
    Whole,
    /// What a file places, `sheet "power.ecl"`; its number once the project
    /// is resolved, if there is such a file.
    File { name: String, number: Option<u32>, span: Span },
    /// A circuit in use, `sheet F1`.
    Use(Ident),
}

#[derive(Debug, Clone, PartialEq)]
pub enum SheetItem {
    Place(Box<SheetPlace>),
    /// `tag out`: the net's name at each pin, in place of wires.
    Tag(Vec<Ident>, Span),
    /// `wire out`: wires, however far it is.
    Wire(Vec<Ident>, Span),
}

/// `place U1 at 20, 10 rotated 90 mirrored`, in steps of the pins' grid.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetPlace {
    pub part: Ident,
    pub at: [Value; 2],
    pub rot: Option<Value>,
    pub mirrored: bool,
    pub span: Span,
}

// ---------------------------------------------------------------- circuit

#[derive(Debug, Clone, PartialEq)]
pub struct CircuitDef {
    pub name: Ident,
    pub pins: Vec<PinDecl>,
    pub body: Vec<Item>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PinDecl {
    pub direction: PinDirection,
    pub name: Ident,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinDirection {
    Input,
    Output,
    Bidir,
}

/// `part ne555 { … }`: a kind of part, by its pins.
#[derive(Debug, Clone, PartialEq)]
pub struct PartDef {
    pub name: Ident,
    pub pins: Vec<PartPin>,
    /// The library symbol it is, in place of pins: `Timer:NE555P`.
    pub symbol: Option<(String, Span)>,
    /// KiCad's name of its footprint, `Package_DIP:DIP-8_W7.62mm`.
    pub footprint: Option<String>,
    pub model: Option<ModelRef>,
    pub span: Span,
}

/// `model "lm358.lib" LM358 (3, 2, 8, 4, 1)`: how a part is simulated. All
/// but the file or the name may be left out.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelRef {
    /// The file, which the code around the part imports.
    pub file: Option<String>,
    pub name: Option<String>,
    /// The part's pins, by number or name, in the order of the model's
    /// connections.
    pub pins: Vec<String>,
    pub span: Span,
}

/// `8 VCC`: a pin's number and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct PartPin {
    pub number: String,
    pub name: Option<String>,
    /// Where it is on the symbol; `None` when the code leaves that open.
    pub side: Option<Side>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// `interface i2c data, clock`: what nets are for, which the linter's rules
/// go by.
#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub name: Ident,
    pub nets: Vec<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetDecl {
    pub name: Ident,
    pub terms: Vec<Term>,
    pub span: Span,
}

// ---------------------------------------------------------------- assignments & connections

#[derive(Debug, Clone, PartialEq)]
pub struct Assign {
    pub name: Ident,
    pub value: ValueExpr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueExpr {
    /// `10k pkg=R_0402`: the kind follows from the unit or the name.
    Value {
        value: ParamValue,
        props: Vec<Prop>,
        span: Span,
    },
    /// `resistor 10k pkg=R_0402`: part instantiation.
    Part {
        kind: Ident,
        value: Option<Value>,
        /// A value that is not a number: `led red`, `resistor pull`.
        label: Option<ParamValue>,
        props: Vec<Prop>,
        span: Span,
    },
    /// `rail("VCC", 5V)` / `gnd()` — builtin call.
    Call {
        name: Ident,
        args: Vec<ParamValue>,
        span: Span,
    },
    /// `divider_stage { in = VCC }` — sub-circuit instantiation. The
    /// circuit may be one of a module: `filters.lowpass`.
    Instance {
        circuit: Ident,
        args: Vec<Prop>,
        span: Span,
    },
    /// `X = Y`: a kind of part, a circuit, a parameter, or another name
    /// for `Y`.
    Ref {
        name: Ident,
        span: Span,
    },
}

impl ValueExpr {
    /// Span of the whole expression.
    pub fn span(&self) -> Span {
        match self {
            ValueExpr::Value { span, .. }
            | ValueExpr::Part { span, .. }
            | ValueExpr::Call { span, .. }
            | ValueExpr::Instance { span, .. }
            | ValueExpr::Ref { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    pub name: Ident,
    pub value: ParamValue,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Connect {
    pub chain: Vec<Term>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    /// Bare net/rail/pin-owner reference: `N1`, `VCC`.
    Net(Ident),
    /// Pin reference: `R1.1`, `R1.pin1` or `Q1.B`; or a port, `U1.out`.
    /// The owner may be inside others: `U1.R1`.
    Pin { owner: Ident, pin: Ident, span: Span },
    /// Call term in a chain: `gnd()`, `rail("VCC", 5V)`.
    Call { name: Ident, args: Vec<ParamValue>, span: Span },
    /// Side by side: `(R2, C1)`, or `(R1 -- C1, C2)`.
    Group { branches: Vec<Vec<Term>>, span: Span },
}

impl Term {
    pub fn span(&self) -> Span {
        match self {
            Term::Net(id) => id.span,
            Term::Pin { span, .. } | Term::Call { span, .. } | Term::Group { span, .. } => *span,
        }
    }
}
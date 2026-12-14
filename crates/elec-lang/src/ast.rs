//! AST for the `.ecl` circuit DSL.
//!
//! One `Document` is the root: a list of top-level items (project, board,
//! circuit definitions, net declarations, assignments, connection chains).
//! The document model (elec-doc) will consume this AST.

use crate::span::Span;
use crate::units::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Import(Import),
    Project(ProjectBlock),
    Board(BoardBlock),
    Circuit(CircuitDef),
    NetDecl(NetDecl),
    Test(TestBlock),
    Assign(Assign),
    Connect(Connect),
}

// ---------------------------------------------------------------- import

/// `import "path.ecl"`: another file of the same project, whose items are
/// lowered into this document's scope. The path is relative to the
/// importing file.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    pub path: String,
    pub span: Span,
}

// ---------------------------------------------------------------- test

/// A `test` block: a named check over the design.
///
/// ```text
/// test "divider output" { node Vout = 2.5 tolerance = 0.1 }
/// test "R1 value" { value R1 = 10k }
/// test "supply current" { current Vs = 0.1 }
/// ```
///
/// A `node` check runs against the op-point simulation result; a `value`
/// check is a static constraint on a part's `Value` property; a `current`
/// check is the branch current of a part.
#[derive(Debug, Clone, PartialEq)]
pub struct TestBlock {
    pub name: String,
    pub kind: TestKind,
    pub target: String,
    pub expected: Value,
    /// Relative tolerance, as a fraction (0.1 = 10%). `None` = exact.
    pub tolerance: Option<f64>,
    pub span: Span,
}

/// What a test checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestKind {
    /// `node <net> = <value>`: a node's op-point voltage.
    Node,
    /// `value <part> = <value>`: a part's `Value` property.
    Value,
    /// `current <part> = <value>`: the current through a part.
    Current,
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
    Place(Place),
    Route(Route),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stackup {
    pub layers: Vec<Layer>,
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
    pub net: Ident,
    pub width: Option<Value>,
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
    /// `res "10k" ref=R1 pkg=R_0402` — part instantiation.
    Part {
        kind: Ident,
        value: Option<Value>,
        props: Vec<Prop>,
        span: Span,
    },
    /// `rail("VCC", 5V)` / `gnd()` — builtin call.
    Call {
        name: Ident,
        args: Vec<ParamValue>,
        span: Span,
    },
    /// `divider_stage { in = VCC }` — sub-circuit instantiation.
    Instance {
        circuit: Ident,
        args: Vec<Prop>,
        span: Span,
    },
    /// `X = Y` — reference to another name.
    Ref {
        name: Ident,
        span: Span,
    },
}

impl ValueExpr {
    /// Span of the whole expression.
    pub fn span(&self) -> Span {
        match self {
            ValueExpr::Part { span, .. }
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
    /// Pin reference: `R1.pin1` or `R1.pinNAME`.
    Pin { owner: Ident, pin: Ident, span: Span },
    /// Call term in a chain: `gnd()`, `rail("VCC", 5V)`.
    Call { name: Ident, args: Vec<ParamValue>, span: Span },
}
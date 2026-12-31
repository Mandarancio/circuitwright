//! Circuits placed on the board as a whole.
//!
//! The `board` in a circuit is its layout: where its parts, tracks and texts
//! are from a place of its own. `place A1 at 20, 10` puts all of that for one
//! use of the circuit there. Here such lines become those for the single
//! parts, in the names of the sheet, so that nothing after this knows of
//! circuits.

use std::collections::BTreeSet;

use cw_lang::ast::{self, BoardItem, Ident};
use cw_lang::units::Value;
use cw_lang::{Diagnostic, Span};
use cw_pcb::{Layer, rotated};

use crate::elaborate::{Elaborator, Named};
use crate::lower::{layer_name, side};

/// A circuit in use, as something to put on the board.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// What the code calls it: `A1`, or `A1.F2`.
    pub path: String,
    /// The name of the circuit.
    pub circuit: String,
    /// Where that is written.
    pub written: Span,
    /// The references of its parts, those of the circuits in it included.
    pub parts: Vec<String>,
    /// Whether the circuit has a layout.
    pub laid_out: bool,
    /// Where the board has it, if the code places it as a whole.
    pub put: Option<Spot>,
}

/// Where a block is.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub at: [f64; 2],
    pub rotation: f64,
    pub side: Layer,
    /// The line that says so. What the block has on the board has this place
    /// in the code too.
    pub span: Span,
    /// The references of the parts that are where the layout has them: not
    /// those that have a line of their own.
    pub parts: Vec<String>,
}

/// From a circuit's own places to those of the board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shift {
    pub at: [f64; 2],
    pub rotation: f64,
    /// Whether it is on the bottom, where left and right change places.
    pub flipped: bool,
}

impl Shift {
    pub fn point(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [x, y] = self.way([x, y]);
        // To the nanometre, as KiCad has it.
        [self.at[0] + x, self.at[1] + y].map(|value| (value * 1e6).round() / 1e6)
    }

    /// The place in the circuit that is at `at` on the board.
    pub fn back(&self, at: [f64; 2]) -> [f64; 2] {
        let [x, y] = rotated([at[0] - self.at[0], at[1] - self.at[1]], -self.rotation);
        [if self.flipped { -x } else { x }, y].map(|value| (value * 1e6).round() / 1e6)
    }

    fn way(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        rotated([if self.flipped { -x } else { x }, y], self.rotation)
    }

    pub fn turn(&self, rotation: f64) -> f64 {
        let own = if self.flipped { -rotation } else { rotation };
        (own + self.rotation).rem_euclid(360.0)
    }

    pub fn turn_back(&self, rotation: f64) -> f64 {
        let own = rotation - self.rotation;
        (if self.flipped { -own } else { own }).rem_euclid(360.0)
    }

    pub fn side(&self, layer: Layer) -> Layer {
        match (self.flipped, layer) {
            (true, Layer::Fcu) => Layer::Bcu,
            (true, Layer::Bcu) => Layer::Fcu,
            (_, layer) => layer,
        }
    }

    /// The shift of something that is placed within what this one moves.
    fn within(&self, inner: Self) -> Self {
        Self {
            at: self.point(inner.at),
            rotation: self.turn(inner.rotation),
            flipped: self.flipped != inner.flipped,
        }
    }

    fn of(place: &ast::Place) -> Self {
        Self {
            at: [place.x.length_mm(), place.y.length_mm()],
            rotation: place.rot.as_ref().map_or(0.0, Value::scaled),
            flipped: place.layer.as_deref().and_then(side) == Some(Layer::Bcu),
        }
    }
}

fn number(value: f64, span: Span) -> Value {
    Value { magnitude: value, prefix: None, base: None, text: value.to_string(), span }
}

/// The items of a whole board.
struct Unfold<'a, 'c> {
    circuit: &'a mut Elaborator<'c>,
    warnings: &'a mut Vec<Diagnostic>,
    /// What has a line of its own on the board: parts, and circuits in use.
    parts: BTreeSet<usize>,
    scopes: BTreeSet<usize>,
    /// What has a place, and what is routed.
    placed: Vec<BoardItem>,
    routed: Vec<BoardItem>,
    /// The parts that the layouts have put somewhere.
    put: Vec<usize>,
}

/// Puts what the layouts of the circuits in use say among the `items` of the
/// board.
pub(crate) fn unfold(
    items: Vec<BoardItem>,
    circuit: &mut Elaborator,
    warnings: &mut Vec<Diagnostic>,
) -> (Vec<BoardItem>, Vec<Block>) {
    let mut blocks: Vec<(usize, Block)> = Vec::new();
    for scope in circuit.uses() {
        let Some(definition) = circuit.definition(scope) else { continue };
        let laid_out = layout(definition).any(|item| matches!(item, BoardItem::Place(_)));
        let mut parts = circuit.parts_in(scope);
        parts.sort_unstable();
        let block = Block {
            path: circuit.path(scope),
            circuit: definition.name.name.clone(),
            written: definition.span,
            parts: parts.into_iter().map(|part| circuit.parts[part].reference.clone()).collect(),
            laid_out,
            put: None,
        };
        blocks.push((scope, block));
    }
    let mut parts = BTreeSet::new();
    let mut scopes = BTreeSet::new();
    let mut whole: Vec<(usize, Box<ast::Place>)> = Vec::new();
    let mut rest = Vec::new();
    for item in items {
        let named = match &item {
            BoardItem::Place(place) => circuit.known_as(&place.part.name),
            _ => None,
        };
        match (item, named) {
            (BoardItem::Place(place), Some(Named::Instance(scope))) => {
                scopes.insert(scope);
                whole.push((scope, place));
            }
            (item, named) => {
                if let Some(Named::Part(part)) = named {
                    parts.insert(part);
                }
                rest.push(item);
            }
        }
    }

    let before = warnings.len();
    let mut this =
        Unfold { circuit, warnings, parts, scopes, placed: Vec::new(), routed: Vec::new(), put: Vec::new() };
    for (scope, place) in whole {
        let shift = Shift::of(&place);
        let block = blocks.iter_mut().find(|block| block.0 == scope).map(|block| &mut block.1);
        let Some(block) = block else { continue };
        if block.put.is_some() {
            let message = format!("`{}` is placed already: this is left out", block.path);
            this.warnings.push(Diagnostic::warning(place.span, message));
            continue;
        }
        if !block.laid_out {
            let message = format!(
                "the circuit `{0}` has no layout: say where its parts are in a `board {{ … }}` in \
                 `circuit {0}`, or place them one by one, as `{1}.…`",
                block.circuit, block.path
            );
            this.warnings.push(Diagnostic::warning(place.span, message));
            continue;
        }
        this.put.clear();
        this.place(scope, shift, place.span);
        let parts = this.put.iter().map(|part| this.circuit.parts[*part].reference.clone()).collect();
        let side = if shift.flipped { Layer::Bcu } else { Layer::Fcu };
        block.put = Some(Spot { at: shift.at, rotation: shift.rotation, side, span: place.span, parts });
    }
    for (scope, _) in &blocks {
        this.route(*scope);
    }
    let Unfold { placed, routed, .. } = this;
    // What is wrong with a circuit is said once, not for each use.
    let mut said: Vec<Diagnostic> = Vec::new();
    for warning in warnings.drain(before..) {
        if !said.contains(&warning) {
            said.push(warning);
        }
    }
    warnings.extend(said);

    // The first width of a net counts: what the board says of one net is
    // before what its circuit does, and that before what is said of all.
    let mut all = Vec::new();
    let mut routed = Some(routed);
    for item in rest {
        let BoardItem::Route(route) = item else {
            all.push(item);
            continue;
        };
        let general = |entry: &ast::RouteEntry| ["all", "power"].contains(&entry.net.name.as_str());
        let at = route.entries.iter().position(general).filter(|_| routed.is_some());
        let Some(at) = at else {
            all.push(BoardItem::Route(route));
            continue;
        };
        let mut first = route;
        let last = ast::Route { entries: first.entries.split_off(at), span: first.span };
        all.push(BoardItem::Route(first));
        all.extend(routed.take().into_iter().flatten());
        all.push(BoardItem::Route(last));
    }
    all.extend(routed.into_iter().flatten());
    all.extend(placed);
    (all, blocks.into_iter().map(|block| block.1).collect())
}

/// What a circuit says of its layout.
fn layout(circuit: &ast::CircuitDef) -> impl Iterator<Item = &BoardItem> {
    let boards = circuit.body.iter().filter_map(|item| match item {
        ast::Item::Board(board) => Some(&board.items),
        _ => None,
    });
    boards.flatten()
}

impl Unfold<'_, '_> {
    /// The name on the sheet of something in a circuit in use.
    fn name(&mut self, name: &Ident, scope: usize) -> Option<Ident> {
        let known = self.circuit.seen_outside(&name.name, scope);
        if known.is_none() {
            let hint = self.circuit.suggest_within(&name.name, scope);
            let message = format!("there is no `{}` in this circuit{hint}", name.name);
            self.warnings.push(Diagnostic::warning(name.span, message));
        }
        known.map(|known| Ident { name: known, span: name.span })
    }

    fn names(&mut self, names: &[Ident], scope: usize) -> Option<Vec<Ident>> {
        let names: Vec<Ident> = names.iter().filter_map(|name| self.name(name, scope)).collect();
        (!names.is_empty()).then_some(names)
    }

    /// Puts all that has a place in a circuit on the board.
    fn place(&mut self, scope: usize, shift: Shift, span: Span) {
        let Some(definition) = self.circuit.definition(scope) else { return };
        let point = |at: &[Value; 2]| {
            let to = shift.point(at.each_ref().map(Value::length_mm));
            [number(to[0], at[0].span), number(to[1], at[1].span)]
        };
        let turn = |rot: &Option<Value>| Some(number(shift.turn(rot.as_ref().map_or(0.0, Value::scaled)), span));
        // A name there is none of stays, to be told of.
        let layer = |name: &str| side(name).map_or(name.to_string(), |layer| layer_name(shift.side(layer)));
        let layer_of = |name: &Option<Ident>| {
            name.as_ref().map(|name| Ident { name: layer(&name.name), span: name.span })
        };
        for item in layout(definition) {
            let done = match item {
                BoardItem::Place(place) => {
                    let Some(part) = self.name(&place.part, scope) else { continue };
                    let inner = shift.within(Shift::of(place));
                    match self.circuit.known_as(&part.name) {
                        Some(Named::Instance(inside)) => {
                            if self.scopes.contains(&inside) {
                                continue;
                            }
                            let has = self.circuit.definition(inside).is_some_and(|inside| {
                                layout(inside).any(|item| matches!(item, BoardItem::Place(_)))
                            });
                            if !has {
                                let message = format!("the circuit of `{}` has no layout", place.part.name);
                                self.warnings.push(Diagnostic::warning(place.span, message));
                            }
                            self.place(inside, inner, span);
                            continue;
                        }
                        Some(Named::Part(number)) => {
                            if self.parts.contains(&number) {
                                continue;
                            }
                            self.put.push(number);
                        }
                        _ => {
                            let message = format!("`{}` is a net, not a part", place.part.name);
                            self.warnings.push(Diagnostic::warning(place.part.span, message));
                            continue;
                        }
                    }
                    let said = place.layer.as_deref().unwrap_or("top");
                    BoardItem::Place(Box::new(ast::Place {
                        part,
                        x: number(inner.at[0], place.x.span),
                        y: number(inner.at[1], place.y.span),
                        layer: Some(layer(said)),
                        rot: Some(number(inner.rotation, span)),
                        span,
                    }))
                }
                BoardItem::Track(track) => {
                    let net = match &track.net {
                        Some(net) => match self.name(net, scope) {
                            Some(net) => Some(net),
                            None => continue,
                        },
                        None => None,
                    };
                    // From the side its circuit has it on.
                    let mut starts = track.corners.first().is_some_and(|corner| {
                        corner.layer.is_none() && matches!(corner.at, ast::Spot::Point(_)) && shift.flipped
                    });
                    let mut corners = Vec::new();
                    for corner in &track.corners {
                        let at = match &corner.at {
                            ast::Spot::Point(at) => ast::Spot::Point(point(at)),
                            ast::Spot::Pin(pin) => match self.name(pin, scope) {
                                Some(pin) => ast::Spot::Pin(pin),
                                None => break,
                            },
                        };
                        let mut on = layer_of(&corner.layer);
                        if std::mem::take(&mut starts) {
                            on = Some(Ident { name: "bottom".into(), span: corner.span });
                        }
                        corners.push(ast::Corner { at, layer: on, span: corner.span });
                    }
                    if corners.len() < track.corners.len() {
                        continue;
                    }
                    BoardItem::Track(ast::Track { net, corners, width: track.width.clone(), span })
                }
                BoardItem::Via(via) => {
                    let Some(net) = self.name(&via.net, scope) else { continue };
                    BoardItem::Via(ast::Via { net, at: point(&via.at), size: via.size.clone(), span })
                }
                BoardItem::Text(text) => {
                    let on = layer_of(&text.layer).or(shift.flipped.then(|| Ident { name: "bottom".into(), span }));
                    BoardItem::Text(ast::BoardText {
                        at: point(&text.at),
                        layer: on,
                        rot: turn(&text.rot),
                        span,
                        ..text.clone()
                    })
                }
                BoardItem::Label(label) => {
                    let Some(part) = self.name(&label.part, scope) else { continue };
                    let at = label.at.as_ref().map(|at| {
                        let by = shift.way(at.each_ref().map(Value::length_mm));
                        [number(by[0], at[0].span), number(by[1], at[1].span)]
                    });
                    BoardItem::Label(ast::PartLabel { part, at, rot: turn(&label.rot), span, ..label.clone() })
                }
                BoardItem::Plane(plane) => {
                    let Some(nets) = self.names(&plane.nets, scope) else { continue };
                    let within = plane.within.as_ref().map(|corners| whole(corners).iter().map(&point).collect());
                    BoardItem::Plane(ast::Plane { nets, layer: layer_of(&plane.layer), within, span })
                }
                BoardItem::Keepout(area) => BoardItem::Keepout(ast::Keepout {
                    what: area.what.clone(),
                    within: whole(&area.within).iter().map(&point).collect(),
                    layers: area.layers.iter().filter_map(|layer| layer_of(&Some(layer.clone()))).collect(),
                    span,
                }),
                BoardItem::Area(area) => BoardItem::Area(ast::Area {
                    name: within_use(&area.name, &self.circuit.path(scope)),
                    within: whole(&area.within).iter().map(&point).collect(),
                    layers: area.layers.iter().filter_map(|layer| layer_of(&Some(layer.clone()))).collect(),
                    clearance: area.clearance.clone(),
                    span,
                }),
                BoardItem::Holes(holes) if holes.at.is_some() => {
                    BoardItem::Holes(ast::Holes { at: holes.at.as_ref().map(&point), span, ..holes.clone() })
                }
                BoardItem::Route(_) | BoardItem::Pair(_) | BoardItem::Match(_) => continue,
                BoardItem::Shape(ast::Shape { span, .. })
                | BoardItem::Holes(ast::Holes { span, .. })
                | BoardItem::Layers(ast::Layers { span, .. })
                | BoardItem::Rules(ast::Rules { span, .. })
                | BoardItem::Stackup(ast::Stackup { span, .. }) => {
                    let message = "this is about the whole board, not about a circuit: write it in \
                                   the `board` outside of the circuit";
                    self.warnings.push(Diagnostic::warning(*span, message.to_string()));
                    continue;
                }
            };
            self.placed.push(done);
        }
    }

    /// Adds what a circuit says of how its nets are routed, which holds
    /// wherever its parts are.
    fn route(&mut self, scope: usize) {
        let Some(definition) = self.circuit.definition(scope) else { return };
        let path = self.circuit.path(scope);
        for item in layout(definition) {
            let done = match item {
                BoardItem::Route(route) => {
                    let mut entries = Vec::new();
                    for entry in &route.entries {
                        let net = match entry.net.name.as_str() {
                            // All that there is here.
                            "all" => Some(Ident { name: path.clone(), span: entry.net.span }),
                            _ => self.name(&entry.net, scope),
                        };
                        let own = |name: &Ident| {
                            layout(definition).any(|item| matches!(item, BoardItem::Area(area) if area.name.name == name.name))
                        };
                        let mut near = Vec::new();
                        for place in &entry.near {
                            match own(place) {
                                true => near.push(within_use(place, &path)),
                                false => near.extend(self.name(place, scope)),
                            }
                        }
                        if let Some(net) = net.filter(|_| near.len() == entry.near.len()) {
                            entries.push(ast::RouteEntry { net, near, ..entry.clone() });
                        }
                    }
                    BoardItem::Route(ast::Route { entries, span: route.span })
                }
                BoardItem::Pair(pair) => {
                    let nets = pair.nets.each_ref().map(|net| self.name(net, scope));
                    let [Some(first), Some(second)] = nets else { continue };
                    BoardItem::Pair(ast::Pair { nets: [first, second], ..pair.clone() })
                }
                BoardItem::Match(group) => {
                    let Some(nets) = self.names(&group.nets, scope) else { continue };
                    BoardItem::Match(ast::Match { nets, ..group.clone() })
                }
                _ => continue,
            };
            self.routed.push(done);
        }
    }
}
/// What an area of a circuit is called on the board.
fn within_use(name: &Ident, path: &str) -> Ident {
    Ident { name: format!("{path}.{}", name.name), span: name.span }
}

/// All corners of a region: turned, a rectangle is no longer told by two.
fn whole(corners: &[[Value; 2]]) -> Vec<[Value; 2]> {
    match corners {
        [a, b] => {
            vec![a.clone(), [b[0].clone(), a[1].clone()], b.clone(), [a[0].clone(), b[1].clone()]]
        }
        _ => corners.to_vec(),
    }
}


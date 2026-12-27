//! Runs wires over the grid of a sheet, around what is there.

use super::{Area, Cell, Pose, Shape, WAYS, add, distance, times};

/// What a step costs beyond its length, in tenths of one: following a wire
/// of the same net is nearly free, so that nets branch rather than run
/// side by side.
const STEP: i32 = 10;
const FOLLOW: i32 = 2;
const TURN: i32 = 25;
const CROSS: i32 = 40;
const TEXT: i32 = 60;

/// A net's wires through a cell: the net, and a bit for each way they leave.
type Through = Option<(usize, u8)>;

/// Who may end or pass at a cell where wires end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    None,
    /// The end of a wire of this net, or of none.
    Of(Option<usize>),
}

/// The states to go on from, the one of the least estimate first and of
/// those the latest, which is the furthest. Estimates are small numbers, so
/// there is a stack for each: a heap takes most of the time of a long wire.
struct Queue {
    first: i32,
    /// No stack before this one has anything.
    at: usize,
    stacks: Vec<Vec<(i32, u32)>>,
}

impl Queue {
    /// For estimates of `first` and up.
    fn from(first: i32) -> Self {
        Self { first, at: 0, stacks: Vec::new() }
    }

    fn push(&mut self, estimate: i32, cost: i32, state: usize) {
        let stack = (estimate - self.first).max(0) as usize;
        if stack >= self.stacks.len() {
            self.stacks.resize_with(stack + 1, Vec::new);
        }
        self.stacks[stack].push((cost, state as u32));
        self.at = self.at.min(stack);
    }

    /// The cost and the state.
    fn pop(&mut self) -> Option<(i32, usize)> {
        while self.at < self.stacks.len() {
            if let Some((cost, state)) = self.stacks[self.at].pop() {
                return Some((cost, state as usize));
            }
            self.at += 1;
        }
        None
    }
}

/// Runs wires over the grid. What it knows of each cell is kept in rows:
/// this runs on every key typed.
pub(super) struct Router {
    /// The first cell.
    origin: Cell,
    width: i32,
    height: i32,
    /// The bodies of the parts.
    solid: Vec<bool>,
    /// The text on the sheet, better avoided.
    text: Vec<bool>,
    terminals: Vec<Terminal>,
    /// The wires so far. Two nets at most: they cross square.
    wires: Vec<[Through; 2]>,
    /// The least cost known to be at a cell going a way, for the search
    /// numbered `search`, and the state before.
    best: Vec<(u32, i32, u32)>,
    search: u32,
}

/// All that is drawn of the parts, from corner to corner.
pub(super) fn sheet(shape: &Shape, placed: &[(usize, Cell)]) -> Area {
    let areas = shape.parts.iter().zip(placed).filter(|(part, _)| part.sign.is_none());
    let areas = areas.flat_map(|(part, (pose, at))| {
        let pose = &part.poses[*pose];
        let pins = pose.pins.iter().map(|pin| Area::new(pin.0, pin.0));
        pins.chain(pose.bodies.iter().chain(&pose.text).copied()).map(|area| area.at(*at))
    });
    areas.reduce(Area::with).unwrap_or(Area::new((0, 0), (0, 0)))
}

impl Router {
    /// For a sheet with parts in `area`, and `margin` around them.
    pub fn new(area: Area, margin: i32) -> Self {
        let area = area.grown(margin);
        let (width, height) = (area.wide() + 1, area.high() + 1);
        let count = (width * height) as usize;
        Self {
            origin: area.from,
            width,
            height,
            solid: vec![false; count],
            text: vec![false; count],
            terminals: vec![Terminal::None; count],
            wires: vec![[None; 2]; count],
            best: vec![(0, 0, 0); 4 * count],
            search: 0,
        }
    }

    fn index(&self, (x, y): Cell) -> Option<usize> {
        let (x, y) = (x - self.origin.0, y - self.origin.1);
        let inside = x >= 0 && y >= 0 && x < self.width && y < self.height;
        inside.then(|| (y * self.width + x) as usize)
    }

    fn cell(&self, index: usize) -> Cell {
        let index = index as i32;
        (self.origin.0 + index % self.width, self.origin.1 + index / self.width)
    }

    fn each(&self, area: Area) -> impl Iterator<Item = Option<usize>> + '_ {
        let rows = area.from.1..=area.to.1;
        rows.flat_map(move |y| (area.from.0..=area.to.0).map(move |x| self.index((x, y))))
    }

    /// Puts a part where wires must not go: its body and its pins' lines.
    pub fn part(&mut self, pose: &Pose, at: Cell) {
        let bodies: Vec<Area> = pose.bodies.iter().map(|body| body.at(at)).collect();
        for body in &bodies {
            self.fill(*body);
        }
        for (pin, way) in &pose.pins {
            let pin = add(*pin, at);
            let within = |cell: Cell| bodies.iter().any(|body| body.has(cell));
            if within(pin) {
                // Drawn within the box: a way out, by its line's.
                let out = (0..).map(|step| add(pin, times(*way, step)));
                let out: Vec<Cell> = out.take_while(|cell| within(*cell)).collect();
                for cell in out {
                    if let Some(index) = self.index(cell) {
                        self.solid[index] = false;
                    }
                }
                continue;
            }
            let line = (1..12).map(|step| add(pin, times(*way, -step)));
            let line: Vec<Cell> = line.take_while(|cell| !within(*cell)).collect();
            // One that leads nowhere has no line.
            if line.len() < 11 {
                line.into_iter().for_each(|cell| self.fill(Area::new(cell, cell)));
            }
        }
        for text in &pose.text {
            let cells: Vec<usize> = self.each(text.at(at)).flatten().collect();
            cells.into_iter().for_each(|index| self.text[index] = true);
        }
    }

    /// Lets nothing more go through an area.
    pub fn fill(&mut self, area: Area) {
        let cells: Vec<usize> = self.each(area).flatten().collect();
        for index in cells {
            if self.terminals[index] == Terminal::None {
                self.solid[index] = true;
            }
        }
    }

    /// Puts a name in an area, going `way` from its net. It is as high as the
    /// pins of a chip are apart: nothing is written in the rows next to it.
    pub fn write(&mut self, area: Area, way: Cell) {
        self.fill(area);
        let side = (way.1.abs(), way.0.abs());
        for side in [side, times(side, -1)] {
            let cells: Vec<usize> = self.each(area.at(side)).flatten().collect();
            cells.into_iter().for_each(|index| self.text[index] = true);
        }
    }

    /// Lets wires of `net` alone end at a cell.
    pub fn terminal(&mut self, at: Cell, net: Option<usize>) {
        if let Some(index) = self.index(at) {
            self.solid[index] = false;
            self.terminals[index] = Terminal::Of(net);
        }
    }

    /// Whether there is nothing at a cell, neither drawn nor written.
    pub fn empty(&self, at: Cell) -> bool {
        self.room(Area::new(at, at))
    }

    /// Whether there is nothing in an area.
    pub fn room(&self, area: Area) -> bool {
        self.each(area).all(|index| {
            index.is_some_and(|index| {
                !self.solid[index]
                    && !self.text[index]
                    && self.terminals[index] == Terminal::None
                    && self.wires[index] == [None; 2]
            })
        })
    }

    /// How many wires of other nets a path crosses.
    pub fn crossings(&self, path: &[Cell], net: usize) -> usize {
        let other = |cell: &&Cell| {
            let wires = self.index(**cell).map(|index| self.wires[index]);
            wires.iter().flatten().flatten().any(|wire| wire.0 != net)
        };
        path.iter().filter(other).count()
    }

    /// The corner of all there is.
    pub fn corner(&self) -> Cell {
        let used = self.used();
        let first = |of: fn(Cell) -> i32| used.iter().map(|cell| of(*cell)).min().unwrap_or(0);
        (first(|cell| cell.0), first(|cell| cell.1))
    }

    /// The last row with anything.
    pub fn bottom(&self) -> i32 {
        self.used().iter().map(|cell| cell.1).max().unwrap_or(0)
    }

    fn used(&self) -> Vec<Cell> {
        let used = |index: &usize| {
            self.solid[*index]
                || self.text[*index]
                || self.terminals[*index] != Terminal::None
                || self.wires[*index] != [None; 2]
        };
        (0..self.solid.len()).filter(used).map(|index| self.cell(index)).collect()
    }

    /// What going through a cell costs a wire of `net` that comes in by
    /// `way` and leaves by `next`; `None` when it must not.
    fn cost(&self, at: usize, way: usize, next: usize, net: usize) -> Option<i32> {
        let mut cost = if way == next { 0 } else { TURN };
        for (other, ways) in self.wires[at].iter().flatten() {
            if *other == net {
                continue;
            }
            // Another net is only crossed, straight and square.
            let across = if WAYS[way].1 == 0 { 0b1010 } else { 0b0101 };
            if way != next || *ways != across {
                return None;
            }
            cost += CROSS;
        }
        Some(cost)
    }

    fn open(&self, at: usize, net: usize) -> bool {
        !self.solid[at]
            && match self.terminals[at] {
                Terminal::None => true,
                Terminal::Of(there) => there == Some(net),
            }
    }

    /// The best way for a wire of `net`: all its cells.
    pub fn route(&mut self, from: Cell, to: Cell, net: usize) -> Option<Vec<Cell>> {
        if from == to {
            return Some(vec![from]);
        }
        let (start, goal) = (self.index(from)?, self.index(to)?);
        self.search += 1;
        // The least a step can cost, for the estimate never to be too high:
        // only a net with wires already has any to follow.
        let step = if self.wires.iter().any(|w| w.iter().flatten().any(|w| w.0 == net)) {
            FOLLOW
        } else {
            STEP
        };
        // One that is not straight ahead takes a turn as well.
        let least = |at: Cell| {
            let turn = if at.0 != to.0 && at.1 != to.1 { TURN } else { 0 };
            distance(at, to) * step + turn
        };
        // A state is a cell and the way it was come to.
        let mut queue = Queue::from(least(from));
        for way in 0..4 {
            let state = 4 * start + way;
            self.best[state] = (self.search, 0, u32::MAX);
            queue.push(least(from), 0, state);
        }
        let mut end = None;
        while let Some((cost, state)) = queue.pop() {
            if self.best[state].1 < cost {
                continue;
            }
            let (at, way) = (state / 4, state % 4);
            if at == goal {
                end = Some(state);
                break;
            }
            let here = self.cell(at);
            for (next, step) in WAYS.iter().enumerate() {
                if next == (way + 2) % 4 {
                    continue;
                }
                let through = if at == start { Some(0) } else { self.cost(at, way, next, net) };
                let Some(through) = through else { continue };
                let there = (here.0 + step.0, here.1 + step.1);
                let Some(index) = self.index(there).filter(|index| self.open(*index, net)) else {
                    continue;
                };
                let follows = self.wires[at]
                    .iter()
                    .flatten()
                    .any(|(other, ways)| *other == net && ways & (1 << next) != 0);
                let text = if self.text[index] { TEXT } else { 0 };
                let cost = cost + through + if follows { FOLLOW } else { STEP + text };
                let state_there = 4 * index + next;
                let known = self.best[state_there];
                if known.0 != self.search || cost < known.1 {
                    self.best[state_there] = (self.search, cost, state as u32);
                    queue.push(cost + least(there), cost, state_there);
                }
            }
        }
        let mut state = end? as u32;
        let mut path = Vec::new();
        while state != u32::MAX {
            path.push(self.cell(state as usize / 4));
            state = self.best[state as usize].2;
        }
        path.reverse();
        Some(path)
    }

    pub fn keep(&mut self, path: &[Cell], net: usize) {
        for pair in path.windows(2) {
            let step = (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1);
            let way = WAYS.iter().position(|way| *way == step).expect("one cell on");
            for (at, way) in [(pair[0], way), (pair[1], (way + 2) % 4)] {
                let Some(index) = self.index(at) else { continue };
                let here = &mut self.wires[index];
                let slot = here.iter().position(|w| w.is_some_and(|w| w.0 == net));
                let slot = slot.or_else(|| here.iter().position(Option::is_none));
                if let Some(slot) = slot {
                    here[slot] = Some((net, here[slot].map_or(0, |w| w.1) | 1 << way));
                }
            }
        }
    }

    /// Where three or more ways of a net meet, a pin being one.
    pub fn junctions(&self) -> Vec<Cell> {
        let met = |index: &usize| {
            let pin = u32::from(self.terminals[*index] != Terminal::None);
            self.wires[*index].iter().flatten().any(|(_, ways)| ways.count_ones() + pin >= 3)
        };
        (0..self.wires.len()).filter(met).map(|index| self.cell(index)).collect()
    }
}

/// The ends and the turns of a path.
pub(super) fn corners(path: &[Cell]) -> Vec<Cell> {
    let straight = |a: Cell, b: Cell, c: Cell| (a.0 == b.0 && b.0 == c.0) || (a.1 == b.1 && b.1 == c.1);
    let last = path.len().saturating_sub(1);
    (0..path.len())
        .filter(|i| *i == 0 || *i == last || !straight(path[i - 1], path[*i], path[i + 1]))
        .map(|i| path[i])
        .collect()
}

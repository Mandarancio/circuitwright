//! Where the parts go. Each chip gets the small parts that hang on it
//! around it, and what is between two supplies in rows below. Parts with no
//! chip hang in chains from their supply. These blocks are then put side by
//! side, near those they are joined with.

use std::collections::{BTreeMap, HashSet, VecDeque};

use super::{Area, Cell, Flag, Part, Pose, Shape, Sign, add, distance, slant, times};
use cw_core::schematic::LabelKind;

/// The chains side by side before the next go in another row.
const COLUMNS: usize = 12;
/// How wide a row of capacitors under a chip may be, at least.
const SHELF: i32 = 90;

/// Some parts that are placed together.
#[derive(Debug, Clone)]
struct Block {
    /// Each with its pose and its place, from the block's own origin.
    parts: Vec<(usize, usize, Cell)>,
    area: Area,
}

/// The nets as the parts see them.
struct Map<'a> {
    shape: &'a Shape,
    /// The net of each pin of each part.
    on: Vec<Vec<Option<usize>>>,
    /// The pins on each net: the part and the pin.
    pins: Vec<Vec<(usize, usize)>>,
}

/// The pose and the place of each part, and the block it is in.
pub(super) fn place(shape: &Shape, spread: i32) -> (Vec<(usize, Cell)>, Vec<usize>) {
    let map = Map::new(shape);
    let mut blocks = map.blocks(spread);
    let at = map.beside(&blocks, spread);
    let mut placed = vec![(0, (0, 0)); shape.parts.len()];
    let mut block = vec![usize::MAX; shape.parts.len()];
    for (index, (own, by)) in blocks.iter_mut().zip(at).enumerate() {
        for (part, pose, at) in &own.parts {
            placed[*part] = (*pose, add(*at, by));
            block[*part] = index;
        }
    }
    (placed, block)
}

impl<'a> Map<'a> {
    fn new(shape: &'a Shape) -> Self {
        let mut on: Vec<Vec<Option<usize>>> =
            shape.parts.iter().map(|part| vec![None; part.pins.len()]).collect();
        let mut pins = vec![Vec::new(); shape.nets.len()];
        for (net, stated) in shape.nets.iter().enumerate() {
            for (part, number) in &stated.pins {
                let cells = &shape.parts[*part].poses[0].pins;
                let Some(pin) = shape.parts[*part].pins.iter().position(|pin| pin == number) else {
                    continue;
                };
                // Those at one point are one.
                for (other, cell) in cells.iter().enumerate() {
                    if cell.0 == cells[pin].0 {
                        on[*part][other] = Some(net);
                    }
                }
                let known = |other: &(usize, usize)| {
                    other.0 == *part && cells[other.1].0 == cells[pin].0
                };
                if !pins[net].iter().any(known) {
                    pins[net].push((*part, pin));
                }
            }
        }
        Self { shape, on, pins }
    }

    fn part(&self, part: usize) -> &'a Part {
        &self.shape.parts[part]
    }

    /// The sign of the supply a net is of.
    fn sign(&self, net: usize) -> Option<&'a Sign> {
        self.shape.signs[net].as_ref()
    }

    /// The nets of a part that are no supply's.
    fn signals(&self, part: usize) -> impl Iterator<Item = usize> + '_ {
        let nets = self.on[part].iter().flatten().copied();
        nets.filter(|net| self.sign(*net).is_none() && self.pins[*net].len() > 1)
    }

    /// Whether other parts go around it.
    fn is_chip(&self, part: usize) -> bool {
        let cells: HashSet<Cell> = self.part(part).poses[0].pins.iter().map(|pin| pin.0).collect();
        cells.len() > 2
    }

    // ----- blocks -----------------------------------------------------------

    fn blocks(&self, spread: i32) -> Vec<Block> {
        let count = self.shape.parts.len();
        let parts = || (0..count).filter(|part| self.part(*part).sign.is_none());
        let chips: Vec<usize> = parts().filter(|part| self.is_chip(*part)).collect();
        // Each small part to the chip it is the fewest steps from.
        let mut owner: Vec<Option<usize>> = vec![None; count];
        let mut around: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        chips.iter().for_each(|chip| owner[*chip] = Some(*chip));
        let mut queue: VecDeque<usize> = chips.iter().copied().collect();
        while let Some(part) = queue.pop_front() {
            for net in self.signals(part) {
                for (other, _) in &self.pins[net] {
                    if owner[*other].is_none() {
                        owner[*other] = owner[part];
                        around.entry(owner[part].unwrap_or(part)).or_default().push(*other);
                        queue.push_back(*other);
                    }
                }
            }
        }
        // What is only between supplies: to a chip that is fed by them.
        let mut rows: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        // Or else to those of the same file that are between the same.
        type Between = (Option<u32>, Vec<Option<usize>>);
        let mut loose: BTreeMap<Between, Vec<usize>> = BTreeMap::new();
        for part in parts().filter(|part| owner[*part].is_none()).collect::<Vec<_>>() {
            if self.signals(part).next().is_some() {
                continue;
            }
            let nets: Vec<usize> = self.on[part].iter().flatten().copied().collect();
            let fits = |chip: &&usize| {
                self.part(**chip).file == self.part(part).file
                    && !nets.is_empty()
                    && nets.iter().all(|net| self.on[**chip].contains(&Some(*net)))
            };
            // The code has it next to its chip, mostly after it.
            let near = |chip: &&usize| {
                let after = part > **chip;
                (part.abs_diff(**chip) * if after { 1 } else { 2 }, !after)
            };
            match chips.iter().filter(fits).min_by_key(near) {
                Some(chip) => rows.entry(*chip).or_default().push(part),
                None => {
                    let mut nets = self.on[part].clone();
                    nets.sort_unstable();
                    loose.entry((self.part(part).file, nets)).or_default().push(part);
                }
            }
        }
        let mut blocks: Vec<Block> = Vec::new();
        for chip in &chips {
            let own = around.remove(chip).unwrap_or_default();
            let mut block = self.around(*chip, &own, spread);
            self.shelve(&mut block, rows.remove(chip).unwrap_or_default());
            blocks.push(block);
        }
        // Chains with no chip.
        let mut seen: HashSet<usize> = HashSet::new();
        for start in parts() {
            if owner[start].is_some() || self.signals(start).next().is_none() || !seen.insert(start) {
                continue;
            }
            let mut chain = vec![start];
            let mut next = 0;
            while let Some(part) = chain.get(next).copied() {
                next += 1;
                for net in self.signals(part) {
                    let others = self.pins[net].iter().map(|pin| pin.0);
                    chain.extend(others.filter(|other| seen.insert(*other)));
                }
            }
            chain.sort_unstable();
            blocks.push(self.hang(&chain, spread));
        }
        for parts in loose.into_values() {
            let mut block = Block { parts: Vec::new(), area: Area::new((0, 0), (0, 0)) };
            self.shelve(&mut block, parts);
            blocks.push(block);
        }
        // In the order of the code.
        blocks.sort_by_key(|block| block.parts.iter().map(|part| part.0).min());
        blocks
    }

    /// The cells to keep free beside a pin, for what is put there: a sign,
    /// a name or the start of a wire.
    fn beside_pin(&self, part: usize, pin: usize, pose: &Pose, named: bool) -> Option<Area> {
        let (at, way) = pose.pins[pin];
        let net = self.on[part][pin]?;
        let nets = &self.shape.nets[net];
        let area = match self.sign(net) {
            Some(sign) => Flag::Sign(sign).area(way),
            None if named => {
                let name = nets.names.first().unwrap_or(&nets.spare);
                Flag::Name(name, LabelKind::Global).area(way)
            }
            None => Area::new(way, times(way, 2)),
        };
        Some(area.at(at))
    }

    /// All the cells a part needs, from its position.
    fn room(&self, part: usize, pose: &Pose, named: impl Fn(usize) -> bool) -> Vec<Area> {
        let bodies = pose.bodies.iter().map(|body| body.grown(1));
        let pins = pose.pins.iter().enumerate().flat_map(|(pin, (at, _))| {
            let named = self.on[part][pin].is_some_and(&named);
            let beside = self.beside_pin(part, pin, pose, named);
            [Some(Area::new(*at, *at)), beside].into_iter().flatten()
        });
        bodies.chain(pose.text.iter().copied()).chain(pins).collect()
    }

    /// How badly the supplies' signs would go at a part's pins.
    fn slants(&self, part: usize, pose: &Pose) -> i32 {
        let pins = pose.pins.iter().zip(&self.on[part]);
        pins.filter_map(|(pin, net)| Some(slant(self.sign((*net)?)?.low, pin.1))).sum()
    }

    /// A chip with its small parts around it, each where its wires are the
    /// shortest.
    fn around(&self, chip: usize, small: &[usize], spread: i32) -> Block {
        /// How far from a pin a part is tried.
        const REACH: i32 = 44;
        let inside: HashSet<usize> = small.iter().copied().chain([chip]).collect();
        let leaves = |net: usize| {
            self.sign(net).is_none()
                && (self.pins[net].len() == 1
                    || self.pins[net].iter().any(|pin| !inside.contains(&pin.0)))
        };
        let mut block = Block { parts: vec![(chip, 0, (0, 0))], area: Area::new((0, 0), (0, 0)) };
        let mut taken = self.room(chip, &self.part(chip).poses[0], leaves);
        for part in small {
            // The pins it could be joined with.
            let mut joins: Vec<(usize, Cell, Cell)> = Vec::new();
            for (pin, net) in self.on[*part].iter().enumerate() {
                let Some(net) = net.filter(|net| self.sign(*net).is_none()) else { continue };
                for (other, pose, at) in &block.parts {
                    for (cell, on) in self.part(*other).poses[*pose].pins.iter().zip(&self.on[*other]) {
                        if *on == Some(net) {
                            joins.push((pin, add(*at, cell.0), cell.1));
                        }
                    }
                }
            }
            let mut best: Option<(i32, usize, Cell)> = None;
            for (index, pose) in self.part(*part).poses.iter().enumerate() {
                let room = self.room(*part, pose, |_| false);
                let fixed = 2 * self.slants(*part, pose) + i32::from(index > 0);
                for (pin, from, way) in &joins {
                    let aside = (way.1, way.0);
                    for ahead in 0..REACH {
                        for off in (0..=REACH).flat_map(|off| [off, -off]) {
                            // No pin of it is nearer than this.
                            let least = fixed + ahead + off.abs();
                            if best.as_ref().is_some_and(|best| best.0 <= least) {
                                break;
                            }
                            let to = add(*from, add(times(*way, ahead), times(aside, off)));
                            let at = add(to, times(pose.pins[*pin].0, -1));
                            let cost = fixed + self.wires(pose, at, &joins);
                            if best.as_ref().is_some_and(|best| best.0 <= cost) {
                                continue;
                            }
                            let gap = spread - 1;
                            let free = |area: &Area| {
                                let area = area.at(at).grown(gap);
                                !taken.iter().any(|other| other.meets(&area))
                            };
                            if room.iter().all(free) {
                                best = Some((cost, index, at));
                            }
                        }
                    }
                }
            }
            let (pose, at) = match best {
                Some((_, pose, at)) => (pose, at),
                // Below all the others, then.
                None => {
                    let low = taken.iter().map(|area| area.to.1).max().unwrap_or(0);
                    (0, (0, low + 10))
                }
            };
            let room = self.room(*part, &self.part(*part).poses[pose], leaves);
            taken.extend(room.into_iter().map(|area| area.at(at)));
            block.parts.push((*part, pose, at));
        }
        block.area = taken.into_iter().reduce(Area::with).unwrap_or(block.area);
        block
    }

    /// What the wires of a part at `at` cost: their length, their turns and
    /// setting out the wrong way.
    fn wires(&self, pose: &Pose, at: Cell, joins: &[(usize, Cell, Cell)]) -> i32 {
        let mut least: Vec<Option<i32>> = vec![None; pose.pins.len()];
        for (pin, from, way) in joins {
            let (cell, out) = pose.pins[*pin];
            let to = add(at, cell);
            let along = (to.0 - from.0, to.1 - from.1);
            let ahead = along.0 * way.0 + along.1 * way.1;
            let back = -(along.0 * out.0 + along.1 * out.1);
            let turn = if along.0 != 0 && along.1 != 0 { 3 } else { 0 };
            let wrong = if ahead < 0 { 20 } else { 0 } + if back < 0 { 10 } else { 0 };
            let cost = distance(*from, to) + turn + wrong;
            least[*pin] = Some(least[*pin].map_or(cost, |least: i32| least.min(cost)));
        }
        least.into_iter().flatten().sum()
    }

    /// Puts parts that are between supplies in rows under a block, those of
    /// the same supplies next to each other.
    fn shelve(&self, block: &mut Block, mut parts: Vec<usize>) {
        if parts.is_empty() {
            return;
        }
        parts.sort_by_key(|part| {
            let mut nets = self.on[*part].clone();
            nets.sort_unstable();
            (nets, *part)
        });
        let new = block.parts.is_empty();
        let left = block.area.from.0;
        let right = left + block.area.wide().max(SHELF);
        let mut top = if new { 0 } else { block.area.to.1 + 3 };
        let mut x = left;
        let mut row: Vec<(usize, usize, Cell)> = Vec::new();
        let mut low = top;
        let mut area = (!new).then_some(block.area);
        for part in parts {
            let poses = &self.part(part).poses;
            let pose = (0..poses.len()).min_by_key(|pose| (self.slants(part, &poses[*pose]), *pose));
            let pose = pose.unwrap_or(0);
            let room = self.room(part, &poses[pose], |_| false);
            let Some(own) = room.into_iter().reduce(Area::with) else { continue };
            if x > left && x + own.wide() > right {
                (x, top) = (left, low + 3);
                row.clear();
            }
            // In line with those before it, by its middle.
            let y = row.first().map_or(top - own.from.1, |first| first.2.1);
            let at = (x - own.from.0, y);
            row.push((part, pose, at));
            block.parts.push((part, pose, at));
            let own = own.at(at);
            low = low.max(own.to.1);
            x = own.to.0 + 2;
            area = Some(area.map_or(own, |area| area.with(own)));
        }
        block.area = area.unwrap_or(block.area);
    }

    // ----- chains -----------------------------------------------------------

    /// Hangs parts in chains from their supply: a part's rank is how many
    /// parts it is from there. A chain stays in its column; what is parallel
    /// to it goes to the right.
    fn hang(&self, parts: &[usize], spread: i32) -> Block {
        let pin_below = |part: usize, pin: usize| self.part(part).poses[0].pins[pin].0.1 > 0;
        let turns = |part: usize| self.part(part).poses.len() > 2;
        let fed = |part: usize, low: bool| {
            self.on[part].iter().position(|net| {
                net.and_then(|net| self.sign(net)).is_some_and(|sign| sign.low == low)
            })
        };
        let mut rank: BTreeMap<usize, usize> = BTreeMap::new();
        let mut parent: BTreeMap<usize, usize> = BTreeMap::new();
        let mut over: HashSet<usize> = HashSet::new();
        let mut order = Vec::new();
        let mut seen: HashSet<usize> = HashSet::new();
        let supplied = parts.iter().filter(|part| fed(**part, false).is_some());
        // Then what no supply feeds, from what is not on the ground.
        let others = parts.iter().filter(|part| fed(**part, true).is_none()).chain(parts);
        for start in supplied.chain(others).copied() {
            if rank.contains_key(&start) {
                continue;
            }
            rank.insert(start, 0);
            let wrong = match (fed(start, false), fed(start, true)) {
                (Some(pin), _) => pin_below(start, pin),
                (None, Some(pin)) => !pin_below(start, pin),
                _ => false,
            };
            if wrong && turns(start) {
                over.insert(start);
            }
            let mut queue = VecDeque::from([start]);
            while let Some(part) = queue.pop_front() {
                order.push(part);
                for net in self.signals(part) {
                    if !seen.insert(net) {
                        continue;
                    }
                    for (next, pin) in &self.pins[net] {
                        if rank.contains_key(next) {
                            continue;
                        }
                        rank.insert(*next, rank[&part] + 1);
                        parent.insert(*next, part);
                        if turns(*next) && pin_below(*next, *pin) {
                            over.insert(*next);
                        }
                        queue.push_back(*next);
                    }
                }
            }
        }
        let ranks = rank.values().max().map_or(0, |rank| rank + 1);
        let mut slots: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        let mut row = 0;
        for level in 0..ranks {
            let mut taken: HashSet<usize> = HashSet::new();
            let mut rows = 1;
            for part in order.iter().copied().filter(|part| rank[part] == level) {
                let wanted = parent.get(&part).map_or(0, |parent| slots[parent].0);
                let slot = (wanted..).find(|slot| !taken.contains(slot)).unwrap_or(wanted);
                taken.insert(slot);
                slots.insert(part, (slot % COLUMNS, row + slot / COLUMNS));
                rows = rows.max(slot / COLUMNS + 1);
            }
            row += rows;
        }
        // Each column as wide and each row as high as the largest in it.
        let pose = |part: usize| usize::from(over.contains(&part));
        let room = |part: usize| {
            let areas = self.room(part, &self.part(part).poses[pose(part)], |_| false);
            areas.into_iter().reduce(Area::with).unwrap_or(Area::new((0, 0), (0, 0)))
        };
        let along = |slot: fn(&(usize, usize)) -> usize, from: fn(&Area) -> i32, to: fn(&Area) -> i32| {
            let mut sizes: BTreeMap<usize, (i32, i32)> = BTreeMap::new();
            for (part, at) in &slots {
                let area = room(*part);
                let size = sizes.entry(slot(at)).or_default();
                *size = (size.0.max(-from(&area)), size.1.max(to(&area)));
            }
            let mut next = 0;
            let place = sizes.into_iter().map(move |(slot, (before, after))| {
                let at = next + before;
                next = at + after + 1 + 2 * spread;
                (slot, at)
            });
            place.collect::<BTreeMap<usize, i32>>()
        };
        let across = along(|slot| slot.0, |area| area.from.0, |area| area.to.0);
        let down = along(|slot| slot.1, |area| area.from.1, |area| area.to.1);
        let placed = parts.iter().map(|part| {
            let (column, row) = slots[part];
            (*part, pose(*part), (across[&column], down[&row]))
        });
        let placed: Vec<(usize, usize, Cell)> = placed.collect();
        let areas = placed.iter().map(|(part, _, at)| room(*part).at(*at));
        let area = areas.reduce(Area::with).unwrap_or(Area::new((0, 0), (0, 0)));
        Block { parts: placed, area }
    }

    // ----- the sheet --------------------------------------------------------

    /// Where each block goes: one after the other, each beside one that is
    /// there, where it is near what it is joined with and the sheet stays
    /// small.
    fn beside(&self, blocks: &[Block], spread: i32) -> Vec<Cell> {
        let gap = 2 + 2 * spread;
        let mut within: Vec<Option<usize>> = vec![None; self.shape.parts.len()];
        for (index, block) in blocks.iter().enumerate() {
            block.parts.iter().for_each(|part| within[part.0] = Some(index));
        }
        // The nets between blocks, with the pins that each block has on them.
        type Pins = Vec<(Cell, Cell)>;
        let mut between: Vec<BTreeMap<usize, Pins>> = Vec::new();
        for (net, pins) in self.pins.iter().enumerate() {
            if self.sign(net).is_some() {
                continue;
            }
            let mut of: BTreeMap<usize, Pins> = BTreeMap::new();
            for (part, pin) in pins {
                let Some(index) = within[*part] else { continue };
                let place = blocks[index].parts.iter().find(|place| place.0 == *part);
                let Some((_, pose, at)) = place else { continue };
                let (cell, way) = self.part(*part).poses[*pose].pins[*pin];
                of.entry(index).or_default().push((add(*at, cell), way));
            }
            if of.len() > 1 {
                between.push(of);
            }
        }
        let file = |block: usize| self.part(blocks[block].parts[0].0).file;
        let mut placed: Vec<Option<Cell>> = vec![None; blocks.len()];
        let links = |block: usize, placed: &[Option<Cell>]| {
            let there = |net: &&BTreeMap<usize, Pins>| {
                net.contains_key(&block)
                    && net.keys().any(|other| *other != block && placed[*other].is_some())
            };
            between.iter().filter(there).count()
        };
        let mut last: Option<usize> = None;
        for _ in 0..blocks.len() {
            let left = (0..blocks.len()).filter(|block| placed[*block].is_none());
            // The one with the most to do with those there; first of all the
            // one that has the most to do with any.
            let next = left.max_by_key(|block| {
                let all = between.iter().filter(|net| net.contains_key(block)).count();
                let links = links(*block, &placed);
                let same = last.is_some_and(|last| file(last) == file(*block));
                (links, same, all, std::cmp::Reverse(*block))
            });
            let Some(next) = next else { break };
            let area = blocks[next].area;
            let there: Vec<(usize, Cell, Area)> = placed
                .iter()
                .enumerate()
                .filter_map(|(index, at)| Some((index, (*at)?, blocks[index].area.at((*at)?))))
                .collect();
            let all = there.iter().map(|other| other.2).reduce(Area::with);
            // The pins it has on nets with those there, and theirs.
            let joins: Vec<(i32, &Pins, Pins)> = between
                .iter()
                .filter_map(|net| {
                    let own = net.get(&next)?;
                    let theirs = net.iter().filter_map(|(index, pins)| Some((placed[*index]?, pins)));
                    let theirs: Pins = theirs
                        .flat_map(|(by, pins)| pins.iter().map(move |pin| (add(pin.0, by), pin.1)))
                        .collect();
                    let weight = if net.len() == 2 { 2 } else { 1 };
                    (!theirs.is_empty()).then_some((weight, own, theirs))
                })
                .collect();
            let mut best: Option<(i32, Cell)> = None;
            let mut spots: Vec<Cell> = Vec::new();
            for (_, _, other) in &there {
                let (left, right) =
                    (other.from.0 - gap - area.to.0, other.to.0 + gap - area.from.0);
                let (above, below) =
                    (other.from.1 - gap - area.to.1, other.to.1 + gap - area.from.1);
                let mut rows = vec![other.from.1 - area.from.1, other.to.1 - area.to.1];
                let mut columns = vec![other.from.0 - area.from.0, other.to.0 - area.to.0];
                // In line with a pin, for a straight wire.
                for (_, own, theirs) in joins.iter().take(24) {
                    for (own, theirs) in own.iter().take(4).zip(theirs.iter().take(4)) {
                        rows.push(theirs.0.1 - own.0.1);
                        columns.push(theirs.0.0 - own.0.0);
                    }
                }
                spots.extend(rows.into_iter().flat_map(|y| [(left, y), (right, y)]));
                spots.extend(columns.into_iter().flat_map(|x| [(x, above), (x, below)]));
            }
            if there.is_empty() {
                spots.push((0, 0));
            }
            for at in spots {
                let own = area.at(at);
                if there.iter().any(|other| other.2.grown(gap - 1).meets(&own)) {
                    continue;
                }
                let mut cost = 0;
                for (weight, own, theirs) in &joins {
                    let far = own.iter().flat_map(|(own, way)| {
                        let own = add(*own, at);
                        theirs.iter().map(move |(cell, out)| {
                            let along = (cell.0 - own.0, cell.1 - own.1);
                            let away = along.0 * way.0 + along.1 * way.1 < 0;
                            let back = along.0 * out.0 + along.1 * out.1 > 0;
                            distance(own, *cell) + 12 * (i32::from(away) + i32::from(back))
                        })
                    });
                    // Beyond that it has a name, however far.
                    cost += weight * far.min().unwrap_or(0).min(120);
                }
                let kin = there.iter().filter(|other| file(other.0) == file(next)).map(|other| {
                    let apart = |a: (i32, i32), b: (i32, i32)| (a.0 - b.1).max(b.0 - a.1).max(0);
                    apart((own.from.0, own.to.0), (other.2.from.0, other.2.to.0))
                        + apart((own.from.1, own.to.1), (other.2.from.1, other.2.to.1))
                });
                cost += 2 * kin.min().unwrap_or(0);
                let whole = all.map_or(own, |all| all.with(own));
                // As wide as a sheet of paper on its side.
                let (wide, high) = (whole.wide(), whole.high() * 3 / 2);
                cost += 3 * wide.max(high) + (wide + high) / 2;
                if best.as_ref().is_none_or(|best| cost < best.0) {
                    best = Some((cost, at));
                }
            }
            placed[next] = Some(best.map_or((0, 0), |best| best.1));
            last = Some(next);
        }
        placed.into_iter().map(|at| at.unwrap_or((0, 0))).collect()
    }
}

//! Symbols and simple footprints made from a list of pins, for the parts
//! that no library has: those a design defines, and connectors.

use cw_core::geometry::{Degrees, Millimetres, Placement, Point};
use cw_kicad::sch::{Fill, Graphic, LibPin, LibSymbol, PinType, Shape};
use cw_lang::ast::Side;

/// The schematic's grid, 50 mil, which every pin must be on.
pub(crate) const GRID: f64 = 1.27;

/// A pin to draw: its number, its name and its side of the box.
pub(crate) type Pin = (String, String, Side);

/// A box with the pins around it, those of a side in their order: down on
/// the left and right, to the right at the top and bottom.
pub(crate) fn boxed(lib_id: &str, pins: &[Pin]) -> LibSymbol {
    let on = |side: Side| pins.iter().filter(move |pin| pin.2 == side).collect::<Vec<_>>();
    let longest = |side: Side| {
        let names = pins.iter().filter(|pin| pin.2 == side).map(|pin| pin.1.chars().count());
        names.max().unwrap_or(0) as i32
    };
    let count = |a: Side, b: Side| on(a).len().max(on(b).len()) as i32;
    // Half the box, in cells: room for the names, which are about a cell a
    // letter, without those at the top meeting those at the sides.
    let above = longest(Side::Top).max(longest(Side::Bottom));
    let wide = ((longest(Side::Left) + longest(Side::Right)) / 2 + 2)
        .max(count(Side::Top, Side::Bottom) + 1)
        .max(4);
    let high = (count(Side::Left, Side::Right) + 1 + above).max(3);

    let at = |x: i32, y: i32| Point {
        x: Millimetres(f64::from(x) * GRID),
        y: Millimetres(f64::from(y) * GRID),
    };
    let mut drawn = Vec::new();
    for (side, rotation) in
        [(Side::Left, 0.0), (Side::Right, 180.0), (Side::Top, 270.0), (Side::Bottom, 90.0)]
    {
        let here = on(side);
        for (index, (number, name, _)) in here.iter().enumerate() {
            // Two cells apart, around the middle.
            let along = 2 * index as i32 - (here.len() as i32 - 1);
            let position = match side {
                Side::Left => at(-wide - 2, -along),
                Side::Right => at(wide + 2, -along),
                Side::Top => at(along, high + 2),
                _ => at(along, -high - 2),
            };
            drawn.push(LibPin {
                number: number.clone(),
                name: name.clone(),
                pin_type: PinType::Passive,
                at: Placement { position, rotation: Degrees(rotation), mirror: None },
                length: Millimetres(2.0 * GRID),
                unit: 0,
                body_style: 0,
            });
        }
    }
    LibSymbol {
        lib_id: lib_id.to_string(),
        power: None,
        graphics: vec![Graphic {
            shape: Shape::Rectangle { start: at(-wide, high), end: at(wide, -high) },
            fill: Fill::Background,
            unit: 0,
            body_style: 0,
        }],
        pins: drawn,
        pin_numbers: true,
        pin_names: true,
        pin_name_offset: Millimetres(0.508),
    }
}

/// A connector with `count` pins in a row, drawn as KiCad's: a narrow box
/// with the end of each contact in it.
pub(crate) fn connector(lib_id: &str, count: usize) -> LibSymbol {
    let pins: Vec<Pin> =
        (1..=count).map(|pin| (pin.to_string(), "~".into(), Side::Left)).collect();
    let mut symbol = boxed(lib_id, &pins);
    let at = |x: f64, y: f64| Point { x: Millimetres(x), y: Millimetres(y) };
    let high = count as f64 * GRID;
    let body = |start, end, fill| Graphic {
        shape: Shape::Rectangle { start, end },
        fill,
        unit: 0,
        body_style: 0,
    };
    symbol.graphics = vec![body(at(-GRID, high), at(GRID, -high), Fill::Background)];
    for pin in &mut symbol.pins {
        pin.at.position.x = Millimetres(-4.0 * GRID);
        pin.length = Millimetres(3.0 * GRID);
        let y = pin.at.position.y.0;
        symbol.graphics.push(body(at(-GRID, y + 0.127), at(0.0, y - 0.127), Fill::None));
    }
    symbol
}

/// Whether a symbol is from a library, neither made here nor one of the
/// language's own.
pub(crate) fn from_library(symbol: &LibSymbol) -> bool {
    !symbol.lib_id.starts_with("elec-")
}

/// A symbol whose pins are off the grid, drawn as a box with the same pins.
pub(crate) fn redrawn(symbol: &LibSymbol) -> LibSymbol {
    let pins = symbol.pins.iter().map(|pin| {
        let side = match (pin.at.rotation.0.round() as i64).rem_euclid(360) {
            0 => Side::Left,
            180 => Side::Right,
            270 => Side::Top,
            _ => Side::Bottom,
        };
        (pin.number.clone(), pin.name.clone(), side)
    });
    boxed(&symbol.lib_id, &pins.collect::<Vec<_>>())
}

/// The numbers of the pins that are at the same point, for each such point.
pub(crate) fn stacks(symbol: &LibSymbol) -> Vec<Vec<String>> {
    let mut places: Vec<((i64, i64), Vec<String>)> = Vec::new();
    for pin in &symbol.pins {
        let key = |v: f64| (v * 1000.0).round() as i64;
        let at = (key(pin.at.position.x.0), key(pin.at.position.y.0));
        match places.iter_mut().find(|place| place.0 == at) {
            Some(place) => place.1.push(pin.number.clone()),
            None => places.push((at, vec![pin.number.clone()])),
        }
    }
    places.into_iter().map(|place| place.1).filter(|pins| pins.len() > 1).collect()
}

/// Half the width and the height of the box of a symbol made here or of a
/// library, in cells; `None` for the small ones of the language, which are
/// not filled.
pub(crate) fn box_of(symbol: &LibSymbol) -> Option<(i32, i32)> {
    if from_library(symbol) {
        let (min, max) = cw_kicad::installed::extent(symbol)?;
        // The ends of the pins are outside.
        let half = |axis: usize| {
            let far = min[axis].abs().max(max[axis].abs());
            ((far / GRID).ceil() as i32 - 2).max(1)
        };
        return Some((half(0), half(1)));
    }
    let Graphic { shape: Shape::Rectangle { end, .. }, fill: Fill::Background, .. } =
        symbol.graphics.first()?
    else {
        return None;
    };
    let cells = |v: f64| (v.abs() / GRID).round() as i32;
    Some((cells(end.x.0), cells(end.y.0)))
}

/// Whether the pins of a symbol are to its left and right, as a diode's.
pub(crate) fn lies(symbol: &LibSymbol) -> bool {
    (box_of(symbol).is_none() || from_library(symbol))
        && symbol.pins.len() == 2
        && symbol.pins.iter().all(|pin| pin.at.position.y.0 == 0.0 && pin.at.position.x.0 != 0.0)
}

/// Where the pads go when there is no footprint, in the order of
/// `symbol.pins`: in a row for a connector, else in two rows, counted
/// around as on a chip. `None` for what has two pins and no box.
pub(crate) fn pads(symbol: &LibSymbol) -> Option<Vec<[f64; 2]>> {
    const PITCH: f64 = 2.54;
    const ROWS: f64 = 7.62;
    let count = symbol.pins.len();
    let connector = box_of(symbol).is_some();
    if !connector && count < 3 {
        return None;
    }
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|pin| number_key(&symbol.pins[*pin].number));
    let single = connector && symbol.pins.iter().all(|pin| pin.at.position.x.0 < 0.0);
    let down = if single { count } else { count.div_ceil(2) };
    let mut places = vec![[0.0; 2]; count];
    for (index, pin) in order.into_iter().enumerate() {
        let from_middle = |row: usize| (row as f64 - (down as f64 - 1.0) / 2.0) * PITCH;
        places[pin] = match (single, index < down) {
            (true, _) => [0.0, from_middle(index)],
            (false, true) => [-ROWS / 2.0, from_middle(index)],
            (false, false) => [ROWS / 2.0, from_middle(2 * down - 1 - index)],
        };
    }
    Some(places)
}

/// Pin numbers as people order them: 2 before 10, then `A1`.
pub(crate) fn number_key(number: &str) -> (u32, String) {
    (number.parse().unwrap_or(u32::MAX), number.to_string())
}

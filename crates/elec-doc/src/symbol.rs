//! Symbols and simple footprints made from a list of pins, for the parts
//! that no library has: those a design defines, and connectors.

use elec_core::geometry::{Degrees, Millimetres, Placement, Point};
use elec_kicad::sch::{Fill, Graphic, LibPin, LibSymbol, PinType, Shape};
use elec_lang::ast::Side;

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

/// A connector with `count` pins in a row.
pub(crate) fn connector(lib_id: &str, count: usize) -> LibSymbol {
    let pins: Vec<Pin> =
        (1..=count).map(|pin| (pin.to_string(), "~".into(), Side::Left)).collect();
    boxed(lib_id, &pins)
}

/// Four resistors in one part: pin 1 to 8, 2 to 7, 3 to 6 and 4 to 5.
pub(crate) fn resistor_pack(lib_id: &str) -> LibSymbol {
    let pin = |pin: usize, side| (pin.to_string(), "~".to_string(), side);
    let left = (1..=4).map(|number| pin(number, Side::Left));
    let right = (5..=8).rev().map(|number| pin(number, Side::Right));
    boxed(lib_id, &left.chain(right).collect::<Vec<_>>())
}

/// Half the width and the height of the box of a symbol made here, in
/// cells; `None` for the small ones of the library.
pub(crate) fn box_of(symbol: &LibSymbol) -> Option<(i32, i32)> {
    let [Graphic { shape: Shape::Rectangle { end, .. }, .. }] = symbol.graphics.as_slice() else {
        return None;
    };
    let cells = |v: f64| (v.abs() / GRID).round() as i32;
    Some((cells(end.x.0), cells(end.y.0))).filter(|size| size.0 >= 4)
}

/// Where the pads go when there is no footprint, in the order of
/// `symbol.pins`: in a row for a connector, else in two rows, counted
/// around as on a chip. `None` for the small symbols.
pub(crate) fn pads(symbol: &LibSymbol) -> Option<Vec<[f64; 2]>> {
    const PITCH: f64 = 2.54;
    const ROWS: f64 = 7.62;
    box_of(symbol)?;
    let count = symbol.pins.len();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|pin| number_key(&symbol.pins[*pin].number));
    let single = symbol.pins.iter().all(|pin| pin.at.position.x.0 < 0.0);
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

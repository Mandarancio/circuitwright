//! The schematic as a drawing: lines, shapes and text in document
//! millimetres, in the order the canvas paints them, each tagged with the
//! item it came from.
//!
//! [`Drawing::new`] turns a document and its library symbols into elements
//! once. The canvas then paints the elements in view every frame, and a
//! position on the sheet is answered by [`Drawing::hit`] without a toolkit.
//! Nothing here knows about egui, so every rule of what is drawn where, and
//! of what a click lands on, is tested in millimetres.

use cw_core::geometry::{Degrees, Millimetres, Mirror, Placement, Point};
use cw_core::schematic::{Item, Label, LabelKind, Property, Schematic, Sheet, is_ground};
use cw_kicad::sch::{Fill, Graphic, LibPin, LibSymbol, Shape};
use uuid::Uuid;

use crate::viewport::Bounds;

/// The height of text on a sheet, in millimetres: KiCad's default.
pub const TEXT_SIZE: f64 = 1.27;
/// The width of a wire, in millimetres.
pub const WIRE_WIDTH: f64 = 0.1524;
/// The width of a bus, thicker than a wire.
pub const BUS_WIDTH: f64 = 0.254;
/// The width of the lines of a symbol's body, its pins and an outline.
pub const SYMBOL_WIDTH: f64 = 0.1524;
/// The radius of a junction's dot.
pub const JUNCTION_RADIUS: f64 = 0.9144;
/// Half the length of the arms of a no-connect cross.
pub const NO_CONNECT_ARM: f64 = 0.762;
/// The space between a text box and what it sits beside.
pub const TEXT_GAP: f64 = 0.381;

/// How far the tip of a label's flag is from its body.
const FLAG_TIP: f64 = 0.889;

/// How wide a character of text is, as a share of its height: an estimate,
/// for extents and hit tests.
const CHARACTER_WIDTH: f64 = 0.65;
/// How tall a line of text is, as a multiple of its height.
const LINE_HEIGHT: f64 = 1.4;

/// What an element is drawn for, which decides its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Wire,
    Bus,
    Symbol,
    Pin,
    /// A field of a symbol, such as its reference.
    Field,
    Junction,
    NoConnect,
    Label(LabelKind),
    Sheet,
    Text,
}

/// Which part of an item an element belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// The item as a whole.
    Item,
    /// A pin of the item, by its number or, on a sheet, its name.
    Pin(String),
}

/// Where along the reading direction the anchor of a text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// At the start of the text, which runs on from it.
    Start,
    /// In the middle of the text.
    Middle,
    /// At the end of the text, which runs up to it.
    End,
}

/// Where across the reading direction the anchor of a text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// On the top edge of the text, which hangs below it.
    Top,
    /// On the middle line of the text.
    Middle,
    /// On the bottom edge of the text, which rises above it.
    Bottom,
}

/// How a text box sits on its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    pub along: Align,
    pub across: Level,
}

impl Anchor {
    /// Text running on from its anchor, centred on its line.
    pub const START: Self = Self {
        along: Align::Start,
        across: Level::Middle,
    };
    /// Text ending at its anchor, centred on its line.
    pub const END: Self = Self {
        along: Align::End,
        across: Level::Middle,
    };
    /// Text centred above its anchor.
    pub const ABOVE: Self = Self {
        along: Align::Middle,
        across: Level::Bottom,
    };
    /// Text centred below its anchor.
    pub const BELOW: Self = Self {
        along: Align::Middle,
        across: Level::Top,
    };

    /// The share of the text's width between its anchor and its start.
    pub fn along(self) -> f64 {
        match self.along {
            Align::Start => 0.0,
            Align::Middle => 0.5,
            Align::End => 1.0,
        }
    }

    /// The share of the text's height between its anchor and its top.
    pub fn across(self) -> f64 {
        match self.across {
            Level::Top => 0.0,
            Level::Middle => 0.5,
            Level::Bottom => 1.0,
        }
    }
}

/// One line of text on the sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    /// The anchor, in millimetres.
    pub at: Point,
    /// The reading direction, in degrees counter-clockwise on the sheet: 0
    /// reads rightwards, 90 upwards.
    pub angle: f64,
    pub anchor: Anchor,
    /// The height of the characters, in millimetres.
    pub size: f64,
}

impl Text {
    /// The text's width and height, in millimetres, estimated from its
    /// characters.
    pub fn extent(&self) -> Xy {
        Xy(
            self.text.chars().count() as f64 * self.size * CHARACTER_WIDTH,
            self.size * LINE_HEIGHT,
        )
    }

    /// The corners of the text's box, clockwise from the top left.
    pub fn corners(&self) -> [Xy; 4] {
        let extent = self.extent();
        let top_left = xy(self.at) + self.corner(extent.0, extent.1);
        let read = self.reading();
        let down = Xy(-read.1, read.0);
        [
            top_left,
            top_left + read * extent.0,
            top_left + read * extent.0 + down * extent.1,
            top_left + down * extent.1,
        ]
    }

    /// The way the text reads on the sheet, as a unit vector: a quarter turn
    /// counter-clockwise from the way it runs down.
    pub fn reading(&self) -> Xy {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        Xy(cos, -sin)
    }

    /// Where the top left corner of a box holding the text, `width` by
    /// `height`, sits relative to its anchor.
    pub fn corner(&self, width: f64, height: f64) -> Xy {
        let read = self.reading();
        let down = Xy(-read.1, read.0);
        read * (-self.anchor.along() * width) + down * (-self.anchor.across() * height)
    }
}

/// Something to draw, in document millimetres.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    /// A line through `points`, closed into an outline when `closed` is
    /// set, `width` millimetres wide and painted inside when `fill` is set.
    Path {
        points: Vec<Point>,
        closed: bool,
        width: f64,
        fill: Option<Fill>,
    },
    Circle {
        centre: Point,
        radius: f64,
        width: f64,
        fill: Option<Fill>,
    },
    Text(Text),
}

/// What a click on the sheet landed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The item clicked, by UUID.
    pub item: Uuid,
    /// The part of it under the point: its pin when the point is on one.
    pub part: Part,
}

/// One thing to draw as a whole, an item or a pin of one: what it is drawn
/// for, the extent that culls it and the shapes that say what is on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub item: Uuid,
    pub part: Part,
    pub ink: Ink,
    /// The element's extent, line widths included.
    pub bounds: Bounds,
    pub primitives: Vec<Primitive>,
}

/// The layer an element is painted on: sheets lie under symbols, which lie
/// under wires, which lie under their junctions, which lie under pins,
/// labels and text. Within a layer the document's order decides.
fn layer(ink: Ink) -> u8 {
    match ink {
        Ink::Sheet => 0,
        Ink::Symbol | Ink::Field => 1,
        Ink::Wire | Ink::Bus => 2,
        Ink::Junction | Ink::NoConnect => 3,
        Ink::Pin | Ink::Label(_) | Ink::Text => 4,
    }
}

/// The schematic as drawn: its elements in painting order, later ones over
/// earlier ones.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    elements: Vec<Element>,
    bounds: Bounds,
}

impl Drawing {
    /// Draws `document`, its symbols taken from `library`, the library
    /// symbols embedded in its file. A symbol the library lacks is drawn as
    /// an empty box, so that its reference still shows.
    pub fn new(document: &Schematic, library: &[LibSymbol]) -> Self {
        let mut drawing = Self {
            elements: Vec::new(),
            bounds: Bounds::EMPTY,
        };
        // A power symbol the library lacks is drawn by its label's sign.
        let signs: Vec<Point> = document
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Label(label) if label.kind == LabelKind::Power => Some(label.at),
                _ => None,
            })
            .collect();
        for item in &document.items {
            match item {
                Item::Sheet(sheet) => drawing.sheet(sheet),
                Item::Symbol(symbol)
                    if symbol.properties.iter().all(|property| property.hidden)
                        && signs.contains(&symbol.at.position) => {}
                Item::Symbol(symbol) => {
                    let fields: Vec<Property> = symbol
                        .properties
                        .iter()
                        .filter(|property| !property.hidden && !property.value.is_empty())
                        .cloned()
                        .collect();
                    let placed = Placed {
                        item: symbol.uuid,
                        lib: library
                            .iter()
                            .find(|lib| lib.lib_id == symbol.lib_id)
                            .map(|lib| (lib, symbol.unit, symbol.body_style)),
                        at: symbol.at,
                        fields: &fields,
                    };
                    drawing.placed(&placed);
                    if symbol.dnp {
                        drawing.crossed(&placed);
                    }
                }
                Item::Wire(wire) => drawing.path(
                    wire.uuid,
                    Ink::Wire,
                    wire.points.iter().copied(),
                    WIRE_WIDTH,
                ),
                Item::Bus(bus) => {
                    drawing.path(bus.uuid, Ink::Bus, bus.points.iter().copied(), BUS_WIDTH)
                }
                Item::BusEntry(entry) => {
                    let mut element = drawing.begin(entry.uuid, Part::Item, Ink::Wire);
                    element.line(
                        xy(entry.at),
                        xy(entry.at) + Xy(entry.size.width.0, entry.size.height.0),
                        WIRE_WIDTH,
                    );
                    drawing.push(element);
                }
                Item::Junction(junction) => {
                    let mut element = drawing.begin(junction.uuid, Part::Item, Ink::Junction);
                    element.circle(xy(junction.at), JUNCTION_RADIUS, 0.0, Some(Fill::Outline));
                    drawing.push(element);
                }
                Item::NoConnect(no_connect) => {
                    let mut element = drawing.begin(no_connect.uuid, Part::Item, Ink::NoConnect);
                    let at = xy(no_connect.at);
                    let arm = Xy(NO_CONNECT_ARM, NO_CONNECT_ARM);
                    element.line(at - arm, at + arm, SYMBOL_WIDTH);
                    element.line(at + Xy(-arm.0, arm.1), at + Xy(arm.0, -arm.1), SYMBOL_WIDTH);
                    drawing.push(element);
                }
                Item::Label(label) => drawing.label(label, library),
                Item::Text(text) => {
                    let (angle, along) = reading(text.rotation);
                    let mut element = drawing.begin(text.uuid, Part::Item, Ink::Text);
                    element.text(
                        &text.text,
                        xy(text.at),
                        angle,
                        Anchor {
                            along,
                            across: Level::Middle,
                        },
                        TEXT_SIZE,
                    );
                    drawing.push(element);
                }
            }
        }
        // a stable sort: each layer keeps the document's order
        drawing.elements.sort_by_key(|element| layer(element.ink));
        drawing
    }

    /// Every element, in painting order.
    pub fn elements(&self) -> &[Element] {
        &self.elements
    }

    /// The extent of everything drawn; empty for an empty sheet.
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    /// The elements overlapping `view`, in painting order.
    pub fn visible(&self, view: Bounds) -> impl Iterator<Item = &Element> {
        self.elements
            .iter()
            .filter(move |element| element.bounds.intersects(view))
    }

    /// What is at `at`: the topmost element on that point, one drawn later
    /// over one drawn earlier, with `tolerance` millimetres of give so that
    /// a click only has to be near a line.
    pub fn hit(&self, at: Point, tolerance: f64) -> Option<Hit> {
        let point = xy(at);
        self.elements
            .iter()
            .filter(|element| element.bounds.inflated(tolerance).contains(at))
            .filter(|element| element.contains(point, tolerance))
            .map(|element| Hit {
                item: element.item,
                part: element.part.clone(),
            })
            .next_back()
    }

    fn begin(&self, item: Uuid, part: Part, ink: Ink) -> Element {
        Element {
            item,
            part,
            ink,
            bounds: Bounds::EMPTY,
            primitives: Vec::new(),
        }
    }

    fn push(&mut self, element: Element) {
        self.bounds = self.bounds.union(element.bounds);
        self.elements.push(element);
    }

    /// A wire or a bus through `points`.
    fn path(&mut self, item: Uuid, ink: Ink, points: impl IntoIterator<Item = Point>, width: f64) {
        let mut element = self.begin(item, Part::Item, ink);
        element.path(points, false, width, None);
        self.push(element);
    }

    /// A hierarchical sheet: its outline, its name, its file and its pins.
    fn sheet(&mut self, sheet: &Sheet) {
        let mut element = self.begin(sheet.uuid, Part::Item, Ink::Sheet);
        let at = xy(sheet.at);
        let size = Xy(sheet.size.width.0, sheet.size.height.0);
        element.path(
            [at, at + Xy(size.0, 0.0), at + size, at + Xy(0.0, size.1)].map(Xy::point),
            true,
            SYMBOL_WIDTH,
            None,
        );
        element.text(
            &sheet.name,
            at + Xy(size.0 / 2.0, -TEXT_GAP),
            0.0,
            Anchor::ABOVE,
            TEXT_SIZE,
        );
        element.text(
            &sheet.file,
            at + Xy(size.0 / 2.0, size.1 + TEXT_GAP),
            0.0,
            Anchor::BELOW,
            TEXT_SIZE,
        );
        self.push(element);
        for pin in &sheet.pins {
            let mut element = self.begin(sheet.uuid, Part::Pin(pin.name.clone()), Ink::Pin);
            let at = xy(pin.at);
            // the pin's text orientation names the sheet edge it sits on,
            // from where a line runs into the sheet and its name follows
            let (inward, align) = match turn(pin.rotation) {
                0 => (Xy(-1.0, 0.0), Align::End),
                90 => (Xy(0.0, 1.0), Align::Start),
                180 => (Xy(1.0, 0.0), Align::Start),
                _ => (Xy(0.0, -1.0), Align::End),
            };
            element.line(at, at + inward * 2.54, SYMBOL_WIDTH);
            element.text(
                &pin.name,
                at + inward * (2.54 + TEXT_GAP),
                if turn(pin.rotation).is_multiple_of(180) {
                    0.0
                } else {
                    90.0
                },
                Anchor {
                    along: align,
                    across: Level::Middle,
                },
                TEXT_SIZE,
            );
            self.push(element);
        }
    }

    /// A net label: its text, the outline its kind draws around it and, for
    /// power, the sign of its symbol.
    fn label(&mut self, label: &Label, library: &[LibSymbol]) {
        if label.kind == LabelKind::Power {
            let lib_id = format!("power:{}", label.text);
            let Some(lib) = library.iter().find(|lib| lib.lib_id == lib_id) else {
                return self.sign(label);
            };
            let fields = [Property {
                name: "Value".to_owned(),
                value: label.text.clone(),
                hidden: false,
            }];
            let placed = Placed {
                item: label.uuid,
                lib: Some((lib, 1, 1)),
                at: Placement {
                    position: label.at,
                    rotation: label.rotation,
                    mirror: None,
                },
                fields: &fields,
            };
            return self.placed(&placed);
        }
        let (angle, along) = reading(label.rotation);
        let at = xy(label.at);
        // an outlined label keeps the tip of its outline on the anchor
        let outset = if label.kind == LabelKind::Local {
            Xy::ZERO
        } else {
            Xy(angle.to_radians().cos(), -angle.to_radians().sin())
                * (FLAG_TIP + TEXT_GAP)
                * if along == Align::Start { 1.0 } else { -1.0 }
        };
        let text = Text {
            text: label.text.clone(),
            at: (at + outset).point(),
            angle,
            anchor: Anchor {
                along,
                across: Level::Middle,
            },
            size: TEXT_SIZE,
        };
        let mut element = self.begin(label.uuid, Part::Item, Ink::Label(label.kind));
        if label.kind != LabelKind::Local {
            // a flag that points to what it names, as KiCad draws an input
            let mut points = outline(&text.corners(), TEXT_GAP).to_vec();
            points.insert(if along == Align::Start { 0 } else { 2 }, at);
            element.path(points.into_iter().map(Xy::point), true, SYMBOL_WIDTH, None);
        }
        element.primitive(Primitive::Text(text));
        self.push(element);
    }

    /// The sign of a power label the library has no symbol for: the
    /// triangle of ground below its point, or the arrow of a supply above it,
    /// as KiCad draws `GND` and `VCC`.
    fn sign(&mut self, label: &Label) {
        let at = xy(label.at);
        let placement =
            Placement { position: label.at, rotation: label.rotation, mirror: None };
        let transform = Transform::new(placement);
        let from = |x: f64, y: f64| at + transform.turn(Xy(x, y));
        let mut element = self.begin(label.uuid, Part::Item, Ink::Symbol);
        let far = if is_ground(&label.text) {
            let points = [(0.0, 1.27), (1.27, 1.27), (0.0, 2.54), (-1.27, 1.27), (0.0, 1.27)];
            let points = points.map(|(x, y)| from(x, y).point());
            element.path([at.point()].into_iter().chain(points), false, SYMBOL_WIDTH, None);
            2.54 + TEXT_GAP
        } else {
            element.line(at, from(0.0, -2.54), SYMBOL_WIDTH);
            let head = [(-0.762, -1.27), (0.0, -2.54), (0.762, -1.27)];
            element.path(head.map(|(x, y)| from(x, y).point()), false, SYMBOL_WIDTH, None);
            -2.54 - TEXT_GAP
        };
        // The name is past the sign and never turned.
        let name_at = from(0.0, far);
        let away = name_at - at;
        let anchor = if away.0.abs() > away.1.abs() {
            Anchor {
                along: if away.0 > 0.0 { Align::Start } else { Align::End },
                across: Level::Middle,
            }
        } else if away.1 > 0.0 {
            Anchor::BELOW
        } else {
            Anchor::ABOVE
        };
        self.push(element);
        let mut name = self.begin(label.uuid, Part::Item, Ink::Field);
        name.text(&label.text, name_at, 0.0, anchor, TEXT_SIZE);
        self.push(name);
    }

    /// A placed library symbol: its body, its fields, then its pins, so that
    /// a point on a pin hits the pin and not what it overlaps.
    /// Crosses out a part that is not to be fitted.
    fn crossed(&mut self, placed: &Placed<'_>) {
        let Some((lib, unit, _)) = placed.lib else { return };
        let transform = Transform::new(placed.at);
        let mut body = self.begin(placed.item, Part::Item, Ink::NoConnect);
        for graphic in lib.graphics.iter().filter(|g| g.unit == 0 || g.unit == unit) {
            body.graphic(graphic, &transform);
        }
        if body.bounds.is_empty() {
            return;
        }
        let (min, max) = (xy(body.bounds.min), xy(body.bounds.max));
        let mut cross = self.begin(placed.item, Part::Item, Ink::NoConnect);
        cross.line(min, max, SYMBOL_WIDTH);
        cross.line(Xy(min.0, max.1), Xy(max.0, min.1), SYMBOL_WIDTH);
        self.push(cross);
    }

    fn placed(&mut self, placed: &Placed<'_>) {
        let mut body = self.begin(placed.item, Part::Item, Ink::Symbol);
        let transform = Transform::new(placed.at);
        let Some((lib, unit, body_style)) = placed.lib else {
            // a symbol the file's library does not describe: an empty body
            let centre = xy(placed.at.position);
            let half = Xy(2.54, 2.54);
            body.path(
                [
                    centre + Xy(-half.0, -half.1),
                    centre + Xy(half.0, -half.1),
                    centre + half,
                    centre + Xy(-half.0, half.1),
                ]
                .map(Xy::point),
                true,
                SYMBOL_WIDTH,
                None,
            );
            self.push(body.clone());
            self.fields(placed, &body);
            return;
        };
        let shows = |member_unit: u32, member_style: u32| {
            (member_unit == 0 || member_unit == unit)
                && (member_style == 0 || member_style == body_style)
        };
        for graphic in lib.graphics.iter().filter(|g| shows(g.unit, g.body_style)) {
            body.graphic(graphic, &transform);
        }
        self.push(body.clone());
        self.fields(placed, &body);
        for pin in lib
            .pins
            .iter()
            .filter(|pin| shows(pin.unit, pin.body_style))
        {
            let mut element = self.begin(placed.item, Part::Pin(pin.number.clone()), Ink::Pin);
            element.pin(pin, lib, &transform);
            self.push(element);
        }
    }

    /// The visible fields of a symbol beside its body: the reference above
    /// it and the other fields below it; a power symbol is named on the far
    /// side of its sign.
    fn fields(&mut self, placed: &Placed<'_>, body: &Element) {
        let extent = if body.bounds.is_empty() {
            Bounds::around(placed.at.position, 2.54, 2.54)
        } else {
            body.bounds
        };
        let x = 0.5 * (extent.min.x.0 + extent.max.x.0);
        let is_power = placed.lib.is_some_and(|(lib, ..)| lib.power.is_some());
        // A power symbol's one field is its name, put on the side of its
        // sign that is away from the pin.
        let name_away = is_power && extent.centre().y.0 < placed.at.position.y.0;
        // Pins above and below only, as on an upright resistor: the fields
        // go to the right, where no wire runs through them, as KiCad has
        // them.
        let transform = Transform::new(placed.at);
        let upright = !is_power
            && placed.lib.is_some_and(|(lib, ..)| {
                !lib.pins.is_empty()
                    && lib.pins.iter().all(|pin| {
                        let direction = transform.direction(pin.at.rotation);
                        direction.1.abs() > direction.0.abs()
                    })
            });
        if upright {
            let line = TEXT_SIZE * LINE_HEIGHT;
            let first = extent.centre().y.0 - 0.5 * (placed.fields.len() as f64 - 1.0) * line;
            for (index, field) in placed.fields.iter().enumerate() {
                let at = Xy(extent.max.x.0 + TEXT_GAP, first + index as f64 * line);
                let mut element = self.begin(placed.item, Part::Item, Ink::Field);
                element.text(&field.value, at, 0.0, Anchor::START, TEXT_SIZE);
                self.push(element);
            }
            return;
        }
        // Past the pins above and below, where a box has such.
        let pins = placed.lib.iter().flat_map(|(lib, ..)| &lib.pins).filter(|pin| {
            let direction = transform.direction(pin.at.rotation);
            !is_power && direction.1.abs() > direction.0.abs()
        });
        let past = pins.map(|pin| transform.place(pin.at.position).0).reduce(f64::max);
        for (index, field) in placed.fields.iter().enumerate() {
            // The reference leads, above the body; the rest follow below it.
            let (anchor, y) = if index == 0 {
                (Anchor::ABOVE, extent.min.y.0 - TEXT_GAP)
            } else {
                (
                    Anchor::BELOW,
                    extent.max.y.0 + TEXT_GAP + (index - 1) as f64 * TEXT_SIZE * LINE_HEIGHT,
                )
            };
            let (anchor, y) = if !is_power {
                (anchor, y)
            } else if name_away {
                (Anchor::ABOVE, extent.min.y.0 - TEXT_GAP)
            } else {
                (Anchor::BELOW, extent.max.y.0 + TEXT_GAP)
            };
            let (anchor, x) = match past {
                Some(past) => (Anchor { along: Align::Start, ..anchor }, past + 2.0 * TEXT_GAP),
                None => (anchor, x),
            };
            let mut element = self.begin(placed.item, Part::Item, Ink::Field);
            element.text(&field.value, Xy(x, y), 0.0, anchor, TEXT_SIZE);
            self.push(element);
        }
    }
}

/// A symbol instance to place, with the library symbol that draws it.
struct Placed<'a> {
    item: Uuid,
    /// The library symbol, and the unit and body style the instance shows.
    lib: Option<(&'a LibSymbol, u32, u32)>,
    at: Placement,
    /// The fields to draw, those the symbol does not hide.
    fields: &'a [Property],
}

/// A point or a vector of the sheet, in millimetres, `y` growing downwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xy(pub f64, pub f64);

impl Xy {
    /// The origin, and the vector that adds nothing.
    pub const ZERO: Self = Self(0.0, 0.0);

    /// The vector's length, in millimetres.
    pub fn length(self) -> f64 {
        self.0.hypot(self.1)
    }

    fn length_squared(self) -> f64 {
        self.0 * self.0 + self.1 * self.1
    }

    /// The same place as a document point.
    pub fn point(self) -> Point {
        Point {
            x: Millimetres(self.0),
            y: Millimetres(self.1),
        }
    }
}

impl std::ops::Add for Xy {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0, self.1 + other.1)
    }
}

impl std::ops::Sub for Xy {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self(self.0 - other.0, self.1 - other.1)
    }
}

impl std::ops::Mul<f64> for Xy {
    type Output = Self;

    fn mul(self, factor: f64) -> Self {
        Self(self.0 * factor, self.1 * factor)
    }
}

impl std::ops::Neg for Xy {
    type Output = Self;

    fn neg(self) -> Self {
        Self(-self.0, -self.1)
    }
}

fn xy(point: Point) -> Xy {
    Xy(point.x.0, point.y.0)
}

/// Where the points of a library symbol land on the sheet.
///
/// A library symbol is drawn with `y` growing upwards and is turned by the
/// placement's rotation, counter-clockwise on the sheet, and then mirrored,
/// as KiCad places symbols.
struct Transform {
    at: Xy,
    mirror: Option<Mirror>,
    radians: f64,
}

impl Transform {
    fn new(placement: Placement) -> Self {
        Self {
            at: xy(placement.position),
            mirror: placement.mirror,
            radians: placement.rotation.0.to_radians(),
        }
    }

    /// The sheet point of the library point `p`.
    fn place(&self, p: Point) -> Xy {
        self.at + self.turn(Xy(p.x.0, -p.y.0))
    }

    /// The sheet direction of a library direction, given in degrees
    /// counter-clockwise with `y` growing upwards: a unit vector.
    fn direction(&self, degrees: Degrees) -> Xy {
        let radians = degrees.0.to_radians();
        self.turn(Xy(radians.cos(), -radians.sin()))
    }

    /// A library vector, with `y` already turned to grow downwards, turned
    /// by the placement's rotation and then mirrored.
    fn turn(&self, vector: Xy) -> Xy {
        let (sin, cos) = self.radians.sin_cos();
        let turned = Xy(
            vector.0 * cos + vector.1 * sin,
            -vector.0 * sin + vector.1 * cos,
        );
        match self.mirror {
            Some(Mirror::X) => Xy(turned.0, -turned.1),
            Some(Mirror::Y) => Xy(-turned.0, turned.1),
            None => turned,
        }
    }
}

/// How a text the file gives at `rotation` reads, and where it sits on its
/// anchor. A text never reads upside down: one turned past vertical is
/// drawn the other way, ending at its anchor.
fn reading(rotation: Degrees) -> (f64, Align) {
    match turn(rotation) {
        0 => (0.0, Align::Start),
        90 => (90.0, Align::Start),
        180 => (0.0, Align::End),
        _ => (90.0, Align::End),
    }
}

/// The quarter turn nearest to a rotation: 0, 90, 180 or 270.
fn turn(rotation: Degrees) -> u32 {
    let degrees = rotation.0.rem_euclid(360.0);
    (((degrees + 45.0) / 90.0).floor() as u32 * 90) % 360
}

/// The outline around a text box of `corners`, `gap` outside it, clockwise
/// from its top left.
fn outline(corners: &[Xy; 4], gap: f64) -> [Xy; 4] {
    let [top_left, top_right, bottom_right, bottom_left] = *corners;
    let (read, down) = (top_right - top_left, bottom_left - top_left);
    // the box's own axes, so that the outline follows a turned text
    let (read, down) = (read * (1.0 / read.length()), down * (1.0 / down.length()));
    let (half_width, half_height) = (
        (top_right - top_left).length() / 2.0 + gap,
        (bottom_left - top_left).length() / 2.0 + gap,
    );
    let centre = (top_left + bottom_right) * 0.5;
    let corner =
        |side: f64, line: f64| centre + read * (side * half_width) + down * (line * half_height);
    [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ]
}

impl Element {
    /// Adds `primitive`, growing the element's extent to hold it.
    fn primitive(&mut self, primitive: Primitive) {
        let mut bounds = Bounds::EMPTY;
        let give = match &primitive {
            Primitive::Path { points, width, .. } => {
                for point in points {
                    bounds.extend(*point);
                }
                width / 2.0
            }
            Primitive::Circle {
                centre,
                radius,
                width,
                ..
            } => {
                bounds.extend(*centre);
                radius + width / 2.0
            }
            Primitive::Text(text) => {
                for corner in text.corners() {
                    bounds.extend(corner.point());
                }
                0.0
            }
        };
        self.bounds = self.bounds.union(bounds.inflated(give));
        self.primitives.push(primitive);
    }

    fn path(
        &mut self,
        points: impl IntoIterator<Item = Point>,
        closed: bool,
        width: f64,
        fill: Option<Fill>,
    ) {
        self.primitive(Primitive::Path {
            points: points.into_iter().collect(),
            closed,
            width,
            fill,
        });
    }

    fn line(&mut self, from: Xy, to: Xy, width: f64) {
        self.path([from.point(), to.point()], false, width, None);
    }

    fn circle(&mut self, centre: Xy, radius: f64, width: f64, fill: Option<Fill>) {
        self.primitive(Primitive::Circle {
            centre: centre.point(),
            radius,
            width,
            fill,
        });
    }

    /// Text at `at`, one line per line of it, the lines following each other
    /// downwards in the text's own frame.
    fn text(&mut self, text: &str, at: Xy, angle: f64, anchor: Anchor, size: f64) {
        let (sin, cos) = angle.to_radians().sin_cos();
        let down = Xy(sin, cos);
        for (line, piece) in text.split('\n').enumerate() {
            self.primitive(Primitive::Text(Text {
                text: piece.to_owned(),
                at: (at + down * (line as f64 * size * LINE_HEIGHT)).point(),
                angle,
                anchor,
                size,
            }));
        }
    }

    /// A graphic of a library symbol's body, placed.
    fn graphic(&mut self, graphic: &Graphic, transform: &Transform) {
        let fill = paint(graphic.fill);
        let line = SYMBOL_WIDTH;
        match &graphic.shape {
            Shape::Rectangle { start, end } => {
                let (start, end) = (xy(*start), xy(*end));
                let corners = [start, Xy(end.0, start.1), end, Xy(start.0, end.1)]
                    .map(|corner| transform.place(corner.point()).point());
                self.path(corners, true, line, fill);
            }
            Shape::Polyline(points) => {
                let closed = fill.is_some() && points.len() > 2;
                self.path(
                    points.iter().map(|p| transform.place(*p).point()),
                    closed,
                    line,
                    closed.then_some(graphic.fill).and_then(paint),
                );
            }
            Shape::Circle { centre, radius } => {
                self.circle(transform.place(*centre), radius.0, line, fill);
            }
            Shape::Arc { start, mid, end } => self.path(
                arc(
                    transform.place(*start),
                    transform.place(*mid),
                    transform.place(*end),
                )
                .into_iter()
                .map(Xy::point),
                false,
                line,
                fill,
            ),
            Shape::Bezier {
                start,
                control_a,
                control_b,
                end,
            } => self.path(
                bezier(
                    transform.place(*start),
                    transform.place(*control_a),
                    transform.place(*control_b),
                    transform.place(*end),
                )
                .into_iter()
                .map(Xy::point),
                false,
                line,
                None,
            ),
        }
    }

    /// A pin of a library symbol, placed: its line, its number beside it and
    /// its name inside the body, each when the symbol shows them.
    fn pin(&mut self, pin: &LibPin, lib: &LibSymbol, transform: &Transform) {
        let tip = transform.place(pin.at.position);
        // The pin's direction, snapped to its axis: the sine of a half turn
        // is not exactly nought, and a slant of 1e-16 must not tip the rule
        // that says which way the name reads.
        let direction = transform.direction(pin.at.rotation);
        let along = if direction.0.abs() >= direction.1.abs() {
            Xy(direction.0.signum(), 0.0)
        } else {
            Xy(0.0, direction.1.signum())
        };
        let root = tip + along * pin.length.0;
        self.line(tip, root, SYMBOL_WIDTH);
        // Text beside a pin reads along the pin when that reads rightwards
        // or upwards, and against it otherwise, so that it never reads
        // upside down: `read` is the way it reads.
        let read = if along.0 > 0.0 || along.1 < 0.0 {
            along
        } else {
            -along
        };
        let angle = if along.0.abs() >= along.1.abs() {
            0.0
        } else {
            90.0
        };
        if lib.pin_numbers {
            self.text(
                &pin.number,
                tip + along * (0.5 * pin.length.0),
                angle,
                Anchor {
                    along: Align::Middle,
                    across: Level::Bottom,
                },
                TEXT_SIZE,
            );
        }
        if lib.pin_names && !pin.name.is_empty() {
            // `~{RESET}` is active when it is low.
            let name = pin.name.replace("~{", "~").replace('}', "");
            self.text(
                if pin.name.contains("~{") { &name } else { &pin.name },
                root + along * lib.pin_name_offset.0,
                angle,
                Anchor {
                    along: if read == along {
                        Align::Start
                    } else {
                        Align::End
                    },
                    across: Level::Middle,
                },
                TEXT_SIZE,
            );
        }
    }

    /// Whether `point` is on the element, within `tolerance` millimetres of
    /// a line.
    fn contains(&self, point: Xy, tolerance: f64) -> bool {
        self.primitives.iter().any(|primitive| match primitive {
            Primitive::Path {
                points,
                closed,
                width,
                ..
            } => {
                let points: Vec<Xy> = points.iter().map(|p| xy(*p)).collect();
                // an outline is a body: a point inside it is on it
                near(&points, *closed, point, tolerance + width / 2.0)
                    || (*closed && inside(&points, point))
            }
            Primitive::Circle {
                centre,
                radius,
                width,
                ..
            } => (xy(*centre) - point).length() <= radius + width / 2.0 + tolerance,
            Primitive::Text(text) => inside(&text.corners(), point),
        })
    }
}

/// Whether a library fill paints inside, as the fill of a primitive.
fn paint(fill: Fill) -> Option<Fill> {
    match fill {
        Fill::None => None,
        fill => Some(fill),
    }
}

/// Whether `point` is within `reach` of the line through `points`.
fn near(points: &[Xy], closed: bool, point: Xy, reach: f64) -> bool {
    let Some(first) = points.first() else {
        return false;
    };
    if points.len() == 1 {
        return (*first - point).length() <= reach;
    }
    let mut segments = points
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .chain(closed.then(|| (points[points.len() - 1], points[0])));
    segments.any(|(a, b)| distance(a, b, point) <= reach)
}

/// The distance from `point` to the segment `a`-`b`.
fn distance(a: Xy, b: Xy, point: Xy) -> f64 {
    let span = b - a;
    let length = span.length();
    if length == 0.0 {
        return (a - point).length();
    }
    let along =
        (((point - a).0 * span.0 + (point - a).1 * span.1) / (length * length)).clamp(0.0, 1.0);
    (a + span * along - point).length()
}

/// Whether `point` is inside the polygon `corners`.
fn inside(corners: &[Xy], point: Xy) -> bool {
    let mut inner = false;
    for (index, a) in corners.iter().enumerate() {
        let b = &corners[(index + 1) % corners.len()];
        // whether the edge crosses the ray running right from the point
        if (a.1 > point.1) != (b.1 > point.1) {
            let crossing = a.0 + (point.1 - a.1) / (b.1 - a.1) * (b.0 - a.0);
            if point.0 < crossing {
                inner = !inner;
            }
        }
    }
    inner
}

/// Points along the arc through `start`, `mid` and `end`, from the start to
/// the end; a straight line when the three line up.
fn arc(start: Xy, mid: Xy, end: Xy) -> Vec<Xy> {
    let (a, b) = (mid - start, end - start);
    let determinant = 2.0 * (a.0 * b.1 - a.1 * b.0);
    if determinant.abs() < 1e-9 {
        return vec![start, end];
    }
    let (a2, b2) = (a.length_squared(), b.length_squared());
    // the circumcentre: the point as far from the start as from the end and
    // the middle, which is `u` out of the start with `2u·a = |a|²` and
    // `2u·b = |b|²`
    let centre = start + Xy(a2 * b.1 - b2 * a.1, a.0 * b2 - b.0 * a2) * (1.0 / determinant);
    let radius = (start - centre).length();
    let angle = |p: Xy| (p - centre).1.atan2((p - centre).0);
    let (from, through, to) = (angle(start), angle(mid), angle(end));
    let full = std::f64::consts::TAU;
    // the sweep from the start to the end, the way round through the middle
    let mut sweep = (to - from).rem_euclid(full);
    if (through - from).rem_euclid(full) > sweep {
        sweep -= full;
    }
    let steps = ((sweep.abs() / full) * 64.0).ceil().max(2.0) as usize;
    (0..=steps)
        .map(|step| {
            let at = from + sweep * (step as f64 / steps as f64);
            centre + Xy(radius * at.cos(), radius * at.sin())
        })
        .collect()
}

/// Points along the cubic Bézier from `a` to `d`, bending towards `b` and
/// `c`.
fn bezier(a: Xy, b: Xy, c: Xy, d: Xy) -> Vec<Xy> {
    const STEPS: usize = 24;
    (0..=STEPS)
        .map(|step| {
            let t = step as f64 / STEPS as f64;
            let u = 1.0 - t;
            a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::geometry::Size;
    use cw_core::schematic::{
        Bus, BusEntry, Junction, NoConnect, SheetPin, SheetPinDirection, SymbolInstance,
        Text as Note, Wire,
    };
    use cw_kicad::sch::{PinType, PowerScope};

    fn point(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn placement(x: f64, y: f64, rotation: f64, mirror: Option<Mirror>) -> Placement {
        Placement {
            position: point(x, y),
            rotation: Degrees(rotation),
            mirror,
        }
    }

    fn lib_pin(number: &str, name: &str, at: (f64, f64, f64), length: f64) -> LibPin {
        LibPin {
            number: number.to_owned(),
            name: name.to_owned(),
            pin_type: PinType::Passive,
            at: placement(at.0, at.1, at.2, None),
            length: Millimetres(length),
            unit: 1,
            body_style: 1,
        }
    }

    fn graphic(shape: Shape, unit: u32, body_style: u32) -> Graphic {
        Graphic {
            shape,
            fill: Fill::None,
            unit,
            body_style,
        }
    }

    /// `Device:R`: a rectangle with a pin above and one below, numbers
    /// hidden; a second unit with a circle of its own.
    fn resistor() -> LibSymbol {
        LibSymbol {
            lib_id: "Device:R".to_owned(),
            power: None,
            graphics: vec![
                graphic(
                    Shape::Rectangle {
                        start: point(-1.016, -2.54),
                        end: point(1.016, 2.54),
                    },
                    0,
                    1,
                ),
                graphic(
                    Shape::Circle {
                        centre: point(0.0, 0.0),
                        radius: Millimetres(0.5),
                    },
                    2,
                    1,
                ),
            ],
            pins: vec![
                lib_pin("1", "", (0.0, 3.81, 270.0), 1.27),
                lib_pin("2", "", (0.0, -3.81, 90.0), 1.27),
            ],
            pin_numbers: false,
            pin_names: true,
            pin_name_offset: Millimetres(0.508),
        }
    }

    /// A chip: two pins with names and numbers, a body of two units.
    fn chip() -> LibSymbol {
        LibSymbol {
            lib_id: "Demo:Chip".to_owned(),
            power: None,
            graphics: vec![graphic(
                Shape::Rectangle {
                    start: point(-5.08, -2.54),
                    end: point(5.08, 2.54),
                },
                0,
                0,
            )],
            pins: vec![
                lib_pin("1", "IN", (-7.62, 0.0, 0.0), 2.54),
                lib_pin("2", "OUT", (7.62, 0.0, 180.0), 2.54),
                lib_pin("3", "UP", (0.0, 5.08, 270.0), 2.54),
                lib_pin("4", "DOWN", (0.0, -5.08, 90.0), 2.54),
            ],
            pin_numbers: true,
            pin_names: true,
            pin_name_offset: Millimetres(0.508),
        }
    }

    /// The elements of the placed symbol `lib` in a document, by part.
    fn placed_elements(symbol: &SymbolInstance, lib: &LibSymbol) -> Vec<Element> {
        let mut document = Schematic::new("circuitwright");
        document.items.push(Item::Symbol(symbol.clone()));
        Drawing::new(&document, std::slice::from_ref(lib))
            .elements
            .to_vec()
    }

    fn symbol(lib_id: &str, at: Placement, properties: &[(&str, &str)]) -> SymbolInstance {
        let mut symbol = SymbolInstance::new(lib_id, at);
        for (name, value) in properties {
            symbol.properties.push(Property {
                name: (*name).to_owned(),
                value: (*value).to_owned(),
                hidden: false,
            });
        }
        symbol
    }

    /// The points of the first line of `element`, as sheet coordinates.
    fn path(element: &Element) -> Vec<(f64, f64)> {
        element
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Path { points, .. } => Some(
                    points
                        .iter()
                        .map(|p| ((p.x.0 * 1e6).round() / 1e6, (p.y.0 * 1e6).round() / 1e6))
                        .collect(),
                ),
                Primitive::Circle { centre, .. } => Some(vec![(centre.x.0, centre.y.0)]),
                Primitive::Text(_) => None,
            })
            .unwrap_or_else(|| panic!("nothing drawn: {element:?}"))
    }

    /// The first text of `element`.
    fn text(element: &Element) -> Text {
        element
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Text(text) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text: {element:?}"))
    }

    /// Half the width of a line: how far an element's extent reaches past
    /// what it draws.
    const HALF_LINE: f64 = SYMBOL_WIDTH / 2.0;

    /// Whether two sheet points are the same, to within rounding.
    fn near(a: Point, b: Point) -> bool {
        (a.x.0 - b.x.0).abs() < 1e-9 && (a.y.0 - b.y.0).abs() < 1e-9
    }

    /// Asserts that `text` sits at (`x`, `y`).
    fn sits(text: &Text, x: f64, y: f64) {
        assert!(near(text.at, point(x, y)), "{} at {:?}", text.text, text.at);
    }

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    /// The element of `elements` drawing the pin `number`.
    fn pin<'a>(elements: &'a [Element], number: &str) -> &'a Element {
        elements
            .iter()
            .find(|e| e.part == Part::Pin(number.to_owned()))
            .unwrap_or_else(|| panic!("no pin {number}: {elements:?}"))
    }

    #[test]
    fn a_placed_symbol_draws_its_body_pins_and_fields_like_kicad() {
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 0.0, None),
            &[("Reference", "R1"), ("Value", "10k")],
        );
        let elements = placed_elements(&r, &resistor());
        let inks: Vec<Ink> = elements.iter().map(|e| e.ink).collect();
        assert_eq!(
            inks,
            [Ink::Symbol, Ink::Field, Ink::Field, Ink::Pin, Ink::Pin]
        );
        assert!(elements.iter().all(|e| e.item == r.uuid));

        // The body is the library's rectangle, its y turned to grow downwards.
        let body = &elements[0];
        assert_eq!(body.ink, Ink::Symbol);
        assert_eq!(body.part, Part::Item);
        let corners = path(body);
        assert_eq!(corners.len(), 4);
        assert!(corners.iter().any(|c| close(*c, (49.784, 55.88))));
        assert!(corners.iter().any(|c| close(*c, (51.816, 60.96))));
        // only the graphics of the unit placed: no circle, which is unit 2's
        assert_eq!(body.primitives.len(), 1);

        // Pin 1 sits above the body, where the library has it with y up, and
        // runs from its tip towards the body.
        assert_eq!(path(pin(&elements, "1")), [(50.8, 54.61), (50.8, 55.88)]);
        assert_eq!(path(pin(&elements, "2")), [(50.8, 62.23), (50.8, 60.96)]);
        // numbers are hidden; names are empty: the pins are lines only
        assert_eq!(pin(&elements, "1").primitives.len(), 1);

        // The reference and the value are beside the body, one over the
        // other: the pins and their wires are above and below it.
        let fields: Vec<Text> = elements
            .iter()
            .filter(|e| e.ink == Ink::Field)
            .map(text)
            .collect();
        assert_eq!(
            fields.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
            ["R1", "10k"]
        );
        for field in &fields {
            assert_eq!(field.anchor, Anchor::START);
            assert!(field.at.x.0 > 51.816, "right of the body");
        }
        assert!(fields[0].at.y.0 < 58.42 && fields[1].at.y.0 > 58.42);

        // Hidden fields are not drawn.
        let mut hidden = r.clone();
        hidden.properties[1].hidden = true;
        let elements = placed_elements(&hidden, &resistor());
        assert_eq!(elements.iter().filter(|e| e.ink == Ink::Field).count(), 1);
    }

    #[test]
    fn the_fields_of_a_box_keep_clear_of_the_pins_above_and_below() {
        let mut lib = resistor();
        let mut side = lib.pins[0].clone();
        side.number = "3".into();
        side.at.rotation = Degrees(0.0);
        lib.pins.push(side);
        let fields = [("Reference", "U1"), ("Value", "ne555")];
        let chip = symbol("Device:R", placement(50.8, 58.42, 0.0, None), &fields);
        let elements = placed_elements(&chip, &lib);
        let fields: Vec<_> = elements.iter().filter(|e| e.ink == Ink::Field).collect();
        assert_eq!(fields.len(), 2);
        assert!(fields.iter().all(|field| field.bounds.min.x.0 > 50.8), "right of the pins");
    }

    #[test]
    fn a_symbol_is_turned_counter_clockwise_and_mirrored_after_the_turn() {
        let lib = resistor();
        // a quarter turn counter-clockwise: what was above moves to the left
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 90.0, None),
            &[("Reference", "R1")],
        );
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(46.99, 58.42), (48.26, 58.42)]);
        assert_eq!(path(pin(&elements, "2")), [(54.61, 58.42), (53.34, 58.42)]);
        // the field follows the body, which is now wider than tall
        assert_eq!(elements[1].ink, Ink::Field);
        sits(
            &text(&elements[1]),
            50.8,
            58.42 - 1.016 - HALF_LINE - TEXT_GAP,
        );

        // half a turn: pin 1 is below, pointing up
        let r = symbol("Device:R", placement(50.8, 58.42, 180.0, None), &[]);
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(50.8, 62.23), (50.8, 60.96)]);

        // a quarter turn clockwise
        let r = symbol("Device:R", placement(50.8, 58.42, 270.0, None), &[]);
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(54.61, 58.42), (53.34, 58.42)]);

        // mirrored about x: top and bottom swap
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 0.0, Some(Mirror::X)),
            &[],
        );
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(50.8, 62.23), (50.8, 60.96)]);

        // mirrored about x after a quarter turn: a top-bottom flip leaves a
        // horizontal resistor where it is, pin 1 still on the left
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 90.0, Some(Mirror::X)),
            &[],
        );
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(46.99, 58.42), (48.26, 58.42)]);
        // mirrored about y after a quarter turn: left and right swap
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 90.0, Some(Mirror::Y)),
            &[],
        );
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(54.61, 58.42), (53.34, 58.42)]);

        // mirrored about y: left and right swap
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 0.0, Some(Mirror::Y)),
            &[],
        );
        let elements = placed_elements(&r, &lib);
        assert_eq!(path(pin(&elements, "1")), [(50.8, 54.61), (50.8, 55.88)]);
    }

    #[test]
    fn pin_names_and_numbers_read_along_their_pin_and_never_upside_down() {
        let mut shown = chip();
        shown.pin_numbers = true;
        let at = placement(100.0, 100.0, 0.0, None);
        let elements = placed_elements(&symbol("Demo:Chip", at, &[]), &shown);
        let parts: Vec<&Element> = ["1", "2", "3", "4"]
            .iter()
            .map(|n| pin(&elements, n))
            .collect();

        // the lines: each from its tip towards the body
        assert_eq!(path(parts[0]), [(92.38, 100.0), (94.92, 100.0)]);
        assert_eq!(path(parts[1]), [(107.62, 100.0), (105.08, 100.0)]);
        assert_eq!(path(parts[2]), [(100.0, 94.92), (100.0, 97.46)]);
        assert_eq!(path(parts[3]), [(100.0, 105.08), (100.0, 102.54)]);

        // The number sits over the middle of its pin; the name starts inside
        // the body and reads rightwards, or upwards, whichever way the pin
        // lets it.
        let names = |element: &Element| -> Vec<Text> {
            element
                .primitives
                .iter()
                .filter_map(|p| match p {
                    Primitive::Text(text) => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        let left = names(parts[0]);
        assert_eq!(
            left.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
            ["1", "IN"]
        );
        sits(&left[0], 93.65, 100.0);
        assert_eq!(left[0].anchor.across, Level::Bottom);
        sits(&left[1], 95.428, 100.0);
        assert_eq!(left[1].anchor.along, Align::Start);
        assert_eq!(left[1].angle, 0.0);

        // the pin on the right points left: its text is turned round to
        // keep reading rightwards, so it ends at the body's edge
        let right = names(parts[1]);
        assert_eq!(right[0].angle, 0.0);
        sits(&right[1], 104.572, 100.0);
        assert_eq!(right[1].anchor.along, Align::End);

        // vertical pins read upwards
        let up = names(parts[2]);
        assert_eq!(up[0].angle, 90.0);
        // The one on top points down: its name rises to the body's edge.
        sits(&up[1], 100.0, 97.968);
        assert_eq!(up[1].anchor.along, Align::End);
        // The one below points up: its name sets off from the body's edge.
        let down = names(parts[3]);
        assert_eq!(down[0].angle, 90.0);
        sits(&down[1], 100.0, 102.032);
        assert_eq!(down[1].anchor.along, Align::Start);

        // what the symbol hides is not drawn: its pins are bare lines
        let mut hidden = chip();
        hidden.pin_numbers = false;
        hidden.pin_names = false;
        let elements = placed_elements(&symbol("Demo:Chip", at, &[]), &hidden);
        let pins: Vec<&Element> = elements.iter().filter(|e| e.ink == Ink::Pin).collect();
        assert_eq!(pins.len(), 4);
        assert!(pins.iter().all(|pin| pin.primitives.len() == 1));
    }

    #[test]
    fn only_the_graphics_and_pins_of_the_unit_and_body_style_placed_are_drawn() {
        // a line shared by every body style, a circle of unit 2, body style 1
        let mut lib = resistor();
        lib.graphics.push(graphic(
            Shape::Polyline(vec![point(-5.0, 0.0), point(5.0, 0.0)]),
            1,
            0,
        ));
        let count = |unit: u32, body_style: u32| {
            let mut instance = symbol("Device:R", placement(0.0, 0.0, 0.0, None), &[]);
            instance.unit = unit;
            instance.body_style = body_style;
            let elements = placed_elements(&instance, &lib);
            let body = elements.iter().find(|e| e.ink == Ink::Symbol).unwrap();
            (
                body.primitives.len(),
                elements.iter().filter(|e| e.ink == Ink::Pin).count(),
            )
        };
        // unit 1, style 1: everything but the circle, which is unit 2's
        assert_eq!(count(1, 1), (2, 2));
        // unit 2: the circle is its own, the line is unit 1's, and so are the pins
        assert_eq!(count(2, 1), (2, 0));
        // unit 3 has nothing of its own beyond what every unit shares
        assert_eq!(count(3, 1), (1, 0));
        // body style 2: only the graphics of every style; the pins are style 1's
        assert_eq!(count(1, 2), (1, 0));
    }

    #[test]
    fn a_symbol_without_a_library_symbol_is_an_empty_box() {
        let r = symbol(
            "No:Such",
            placement(10.0, 20.0, 0.0, None),
            &[("Reference", "U9")],
        );
        let elements = placed_elements(&r, &resistor());
        let corners = path(&elements[0]);
        assert_eq!(corners.len(), 4);
        assert!(corners.iter().any(|c| close(*c, (7.46, 17.46))));
        assert!(corners.iter().any(|c| close(*c, (12.54, 22.54))));
        assert_eq!(text(&elements[1]).text, "U9");
    }

    #[test]
    fn a_power_label_draws_the_sign_of_its_symbol_and_its_name_beyond_it() {
        let lib = LibSymbol {
            lib_id: "power:GND".to_owned(),
            power: Some(PowerScope::Global),
            graphics: vec![graphic(
                Shape::Polyline(vec![point(0.0, 0.0), point(0.0, -2.54), point(1.27, -2.54)]),
                0,
                1,
            )],
            pins: vec![lib_pin("1", "", (0.0, 0.0, 270.0), 0.0)],
            pin_numbers: false,
            pin_names: false,
            pin_name_offset: Millimetres(0.0),
        };
        let mut document = Schematic::new("circuitwright");
        let label = Label::new(LabelKind::Power, "GND", point(50.8, 81.28), Degrees(0.0));
        document.items.push(Item::Label(label.clone()));
        let drawing = Drawing::new(&document, &[lib]);
        assert!(drawing.elements().iter().all(|e| e.item == label.uuid));

        // the sign hangs below the pin, as the library draws it with y up
        assert_eq!(
            path(&drawing.elements()[0]),
            [(50.8, 81.28), (50.8, 83.82), (52.07, 83.82)]
        );
        // the name is below the sign: the side away from the pin
        let name = text(&drawing.elements()[1]);
        assert_eq!(name.text, "GND");
        assert_eq!(name.anchor, Anchor::BELOW);
        // centred under the sign, which reaches to the right of the pin
        sits(
            &name,
            drawing.elements()[0].bounds.centre().x.0,
            83.82 + HALF_LINE + TEXT_GAP,
        );
        // the zero-length pin is still there to hit, over the sign
        assert_eq!(drawing.elements()[2].part, Part::Pin("1".to_owned()));
        assert_eq!(
            drawing.hit(point(50.8, 81.28), 0.0),
            Some(Hit {
                item: label.uuid,
                part: Part::Pin("1".to_owned())
            })
        );

        // a power symbol whose sign rises above its pin is named above it
        let above = LibSymbol {
            lib_id: "power:+5V".to_owned(),
            power: Some(PowerScope::Global),
            graphics: vec![graphic(
                Shape::Polyline(vec![point(0.0, 0.0), point(0.0, 2.54)]),
                0,
                1,
            )],
            pins: Vec::new(),
            pin_numbers: false,
            pin_names: false,
            pin_name_offset: Millimetres(0.0),
        };
        let mut document = Schematic::new("circuitwright");
        document.items.push(Item::Label(Label::new(
            LabelKind::Power,
            "+5V",
            point(10.0, 10.0),
            Degrees(0.0),
        )));
        let drawing = Drawing::new(&document, &[above]);
        let name = text(&drawing.elements()[1]);
        assert_eq!(name.anchor, Anchor::ABOVE);
        sits(&name, 10.0, 7.46 - HALF_LINE - TEXT_GAP);

        // without a symbol to draw: a plain sign, and still the name
        let mut document = Schematic::new("circuitwright");
        document.items.push(Item::Label(Label::new(
            LabelKind::Power,
            "VDD",
            point(0.0, 0.0),
            Degrees(0.0),
        )));
        let drawing = Drawing::new(&document, &[]);
        assert_eq!(drawing.elements().len(), 2);
        let sign = drawing.elements()[0].bounds;
        assert!(sign.min.y.0 < -1.0 && sign.max.y.0 < 0.5, "a supply rises: {sign:?}");
        assert_eq!(text(&drawing.elements()[1]).text, "VDD");
    }

    #[test]
    fn labels_read_from_their_anchor_and_are_never_upside_down() {
        let mut document = Schematic::new("circuitwright");
        for (index, rotation) in [0.0, 90.0, 180.0, 270.0].into_iter().enumerate() {
            document.items.push(Item::Label(Label::new(
                LabelKind::Local,
                "NET",
                point(index as f64 * 10.0, 0.0),
                Degrees(rotation),
            )));
        }
        let drawing = Drawing::new(&document, &[]);
        let texts: Vec<Text> = drawing.elements().iter().map(text).collect();
        assert_eq!(texts[0].angle, 0.0);
        assert_eq!(
            texts[0].anchor.along,
            Align::Start,
            "rightwards from the anchor"
        );
        assert_eq!(texts[1].angle, 90.0);
        assert_eq!(
            texts[1].anchor.along,
            Align::Start,
            "upwards from the anchor"
        );
        assert_eq!(texts[2].angle, 0.0);
        assert_eq!(texts[2].anchor.along, Align::End, "ending at the anchor");
        assert_eq!(texts[3].angle, 90.0);
        assert_eq!(texts[3].anchor.along, Align::End, "rising to the anchor");

        // A global and a hierarchical label are outlined, a local one is not.
        for kind in [LabelKind::Local, LabelKind::Global, LabelKind::Hierarchical] {
            let mut document = Schematic::new("circuitwright");
            document.items.push(Item::Label(Label::new(
                kind,
                "DATA",
                point(0.0, 0.0),
                Degrees(0.0),
            )));
            let drawing = Drawing::new(&document, &[]);
            let element = &drawing.elements()[0];
            assert_eq!(element.ink, Ink::Label(kind));
            assert_eq!(
                element.primitives.len(),
                if kind == LabelKind::Local { 1 } else { 2 }
            );
        }

        // The flag has its tip at the label's point and its body past it.
        for (degrees, way) in [(0.0, (1.0, 0.0)), (90.0, (0.0, -1.0)), (180.0, (-1.0, 0.0)), (270.0, (0.0, 1.0))] {
            let mut document = Schematic::new("circuitwright");
            let label = Label::new(LabelKind::Global, "DATA", point(0.0, 0.0), Degrees(degrees));
            document.items.push(Item::Label(label));
            let drawing = Drawing::new(&document, &[]);
            let Primitive::Path { points, closed: true, .. } = &drawing.elements()[0].primitives[0] else {
                panic!("no outline")
            };
            let mut far: Vec<f64> = points.iter().map(|p| p.x.0 * way.0 + p.y.0 * way.1).collect();
            far.sort_by(f64::total_cmp);
            assert_eq!(far.len(), 5);
            assert!(far[0].abs() < 1e-9 && (far[1] - FLAG_TIP).abs() < 1e-9, "{degrees}: {far:?}");
            assert!((far[2] - far[1]).abs() < 1e-9 && far[3] > 3.0, "{degrees}: {far:?}");
        }
    }

    #[test]
    fn wires_buses_junctions_crosses_and_text_are_drawn_as_themselves() {
        let mut document = Schematic::new("circuitwright");
        let (wire, bus, entry) = (
            Wire::new(vec![point(0.0, 0.0), point(2.54, 0.0), point(2.54, 2.54)]),
            Bus::new(vec![point(0.0, 20.0), point(10.0, 20.0)]),
            BusEntry::new(
                point(5.0, 20.0),
                Size {
                    width: Millimetres(1.27),
                    height: Millimetres(-1.27),
                },
            ),
        );
        let (junction, cross) = (
            Junction::new(point(2.54, 0.0)),
            NoConnect::new(point(5.08, 5.08)),
        );
        document.items = vec![
            Item::Wire(wire.clone()),
            Item::Junction(junction.clone()),
            Item::NoConnect(cross.clone()),
            Item::Text(Note::new("Two\nlines", point(10.0, 10.0), Degrees(0.0))),
            Item::Bus(bus.clone()),
            Item::BusEntry(entry.clone()),
            // a wire drawn after a junction in the file still lies under it
            Item::Junction(Junction::new(point(2.54, 2.54))),
        ];
        let drawing = Drawing::new(&document, &[]);
        let element = |item: &Item| {
            drawing
                .elements()
                .iter()
                .find(|e| e.item == item.uuid())
                .unwrap_or_else(|| panic!("nothing drawn for {item:?}"))
        };
        assert_eq!(drawing.elements().len(), 7);
        // In painting order: wires, buses and entries, then what sits on
        // them, whatever the file's order.
        let order: Vec<Uuid> = drawing.elements().iter().map(|e| e.item).collect();
        assert_eq!(
            order,
            [
                wire.uuid,
                bus.uuid,
                entry.uuid,
                junction.uuid,
                cross.uuid,
                // the junction that came later in the file, then the text
                document.items[6].uuid(),
                document.items[3].uuid(),
            ]
        );

        let Primitive::Path {
            width,
            fill,
            closed,
            ..
        } = &element(&Item::Wire(wire.clone())).primitives[0]
        else {
            panic!("a wire is a path");
        };
        assert_eq!(element(&Item::Wire(wire.clone())).ink, Ink::Wire);
        assert_eq!((*width, *fill, *closed), (WIRE_WIDTH, None, false));
        let Primitive::Circle { radius, fill, .. } =
            &element(&Item::Junction(junction.clone())).primitives[0]
        else {
            panic!("a junction is a dot");
        };
        assert_eq!((*radius, *fill), (JUNCTION_RADIUS, Some(Fill::Outline)));
        let cross_element = element(&Item::NoConnect(cross.clone()));
        assert_eq!(cross_element.ink, Ink::NoConnect);
        assert_eq!(path(cross_element), [(4.318, 4.318), (5.842, 5.842)]);
        assert_eq!(cross_element.primitives.len(), 2, "a cross of two lines");
        // two lines of text, the second below the first
        let lines: Vec<Text> = element(&document.items[3])
            .primitives
            .iter()
            .map(|p| match p {
                Primitive::Text(text) => text.clone(),
                other => panic!("text: {other:?}"),
            })
            .collect();
        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["Two", "lines"]
        );
        assert!((lines[1].at.y.0 - lines[0].at.y.0 - TEXT_SIZE * LINE_HEIGHT).abs() < 1e-9);
        assert_eq!(element(&Item::Bus(bus.clone())).ink, Ink::Bus);
        assert_eq!(
            path(element(&Item::BusEntry(entry.clone()))),
            [(5.0, 20.0), (6.27, 18.73)]
        );

        // The drawing's extent holds everything drawn.
        let bounds = drawing.bounds();
        assert!(bounds.contains(point(0.0, 0.0)) && bounds.contains(point(10.0, 20.0)));
        assert!(bounds.contains(point(5.0, 5.08)) && bounds.contains(point(10.0, 11.0)));
    }

    #[test]
    fn a_sheet_is_a_box_with_its_name_and_its_pins() {
        let mut sheet = Sheet::new(
            "power",
            "power.kicad_sch",
            point(20.0, 30.0),
            Size {
                width: Millimetres(20.0),
                height: Millimetres(10.0),
            },
        );
        sheet.pins = vec![
            SheetPin::new("VIN", point(40.0, 35.0), SheetPinDirection::Input),
            SheetPin::rotated(
                "VOUT",
                point(30.0, 40.0),
                Degrees(270.0),
                SheetPinDirection::Output,
            ),
        ];
        let mut document = Schematic::new("circuitwright");
        document.items.push(Item::Sheet(sheet));
        let drawing = Drawing::new(&document, &[]);
        let elements = drawing.elements();
        assert_eq!(elements.len(), 3);
        assert_eq!(elements[0].ink, Ink::Sheet);
        assert_eq!(
            path(&elements[0]),
            [(20.0, 30.0), (40.0, 30.0), (40.0, 40.0), (20.0, 40.0)]
        );
        let texts: Vec<&str> = elements[0]
            .primitives
            .iter()
            .filter_map(|p| match p {
                Primitive::Text(text) => Some(text.text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["power", "power.kicad_sch"]);

        // a pin on the right edge runs into the sheet, its name ending there
        let right = &elements[1];
        assert_eq!(right.part, Part::Pin("VIN".to_owned()));
        assert_eq!(path(right), [(40.0, 35.0), (37.46, 35.0)]);
        let Primitive::Text(name) = &right.primitives[1] else {
            panic!("{right:?}");
        };
        assert_eq!(
            (name.text.as_str(), name.angle, name.anchor.along),
            ("VIN", 0.0, Align::End)
        );

        // one on the bottom edge reads upwards, ending at the inner end
        let bottom = &elements[2];
        assert_eq!(path(bottom), [(30.0, 40.0), (30.0, 37.46)]);
        let Primitive::Text(name) = &bottom.primitives[1] else {
            panic!("{bottom:?}");
        };
        assert_eq!((name.angle, name.anchor.along), (90.0, Align::End));
    }

    #[test]
    fn a_hit_is_the_topmost_thing_at_the_point_and_names_the_pin() {
        let mut document = Schematic::new("circuitwright");
        let r = symbol(
            "Device:R",
            placement(50.8, 58.42, 0.0, None),
            &[("Reference", "R1")],
        );
        let over = Wire::new(vec![point(40.0, 58.42), point(60.0, 58.42)]);
        let later = Junction::new(point(50.8, 58.42));
        document.items = vec![
            Item::Symbol(r.clone()),
            Item::Wire(over.clone()),
            Item::Junction(later.clone()),
        ];
        let drawing = Drawing::new(&document, &[resistor()]);
        let hit = |x: f64, y: f64| drawing.hit(point(x, y), 0.0);

        // A pin is hit rather than the body or the field it overlaps; a
        // point inside the body, beside a pin's line, is the body's.
        assert_eq!(
            hit(50.8, 55.0),
            Some(Hit {
                item: r.uuid,
                part: Part::Pin("1".to_owned())
            })
        );
        assert_eq!(
            hit(49.95, 60.0),
            Some(Hit {
                item: r.uuid,
                part: Part::Item
            })
        );

        // The wire is drawn over the body: on it, the wire wins.
        assert_eq!(
            hit(49.0, 58.42),
            Some(Hit {
                item: over.uuid,
                part: Part::Item
            })
        );
        // The junction is drawn over both.
        assert_eq!(
            hit(50.8, 58.42),
            Some(Hit {
                item: later.uuid,
                part: Part::Item
            })
        );
        // The field is hit on its text, beside the body and off the wire.
        assert_eq!(
            hit(53.0, 57.9),
            Some(Hit {
                item: r.uuid,
                part: Part::Item
            })
        );

        // Nothing is where nothing is drawn, with or without a tolerance.
        assert_eq!(hit(0.0, 0.0), None);
        assert_eq!(drawing.hit(point(0.0, 0.0), 1.0), None);

        // With a tolerance, a near miss on a wire is a hit; a further one
        // is not. 0.1 mm above the wire, which is WIRE_WIDTH wide.
        assert_eq!(drawing.hit(point(45.0, 58.28), 0.0), None);
        assert_eq!(
            drawing.hit(point(45.0, 58.28), 0.2),
            Some(Hit {
                item: over.uuid,
                part: Part::Item
            })
        );
    }

    #[test]
    fn an_arc_runs_through_its_three_points() {
        // a half circle from (1, 0) over the top to (-1, 0)
        let points = arc(Xy(1.0, 0.0), Xy(0.0, -1.0), Xy(-1.0, 0.0));
        assert!(points.iter().any(|p| (*p - Xy(0.0, -1.0)).length() < 1e-6));
        assert!(points.iter().all(|p| (p.length() - 1.0).abs() < 1e-6));
        assert_eq!(points.len(), 33);
        assert!((points[0] - Xy(1.0, 0.0)).length() < 1e-6);
        assert!((points[32] - Xy(-1.0, 0.0)).length() < 1e-6);

        // the other way round: under the bottom
        let points = arc(Xy(1.0, 0.0), Xy(0.0, 1.0), Xy(-1.0, 0.0));
        assert!(points.iter().any(|p| (*p - Xy(0.0, 1.0)).length() < 1e-6));
        assert!(!points.iter().any(|p| p.1 < -1e-6));

        // three points on a line: a straight line
        assert_eq!(
            arc(Xy(0.0, 0.0), Xy(1.0, 0.0), Xy(2.0, 0.0)),
            [Xy(0.0, 0.0), Xy(2.0, 0.0)]
        );
    }

    #[test]
    fn a_text_box_sits_on_its_anchor_the_way_it_reads() {
        let text = |angle: f64, anchor: Anchor| Text {
            text: "abcd".to_owned(),
            at: point(10.0, 20.0),
            angle,
            anchor,
            size: 1.0,
        };
        let is_close = |a: Xy, b: Xy| (a - b).length() < 1e-6;
        // Four characters of size 1: a box as wide as 2.6 and as tall as a line.
        let (width, height) = (4.0 * CHARACTER_WIDTH, LINE_HEIGHT);
        let corners = text(0.0, Anchor::START).corners();
        assert!(is_close(corners[0], Xy(10.0, 20.0 - height / 2.0)));
        assert!(is_close(corners[1], Xy(10.0 + width, 20.0 - height / 2.0)));
        assert!(is_close(corners[2], Xy(10.0 + width, 20.0 + height / 2.0)));

        let corners = text(0.0, Anchor::ABOVE).corners();
        assert!(is_close(corners[2], Xy(10.0 + width / 2.0, 20.0)));

        // reading upwards: the box rises from the anchor, as wide as it goes
        let corners = text(90.0, Anchor::START).corners();
        assert!(is_close(corners[0], Xy(10.0 - height / 2.0, 20.0)));
        assert!(is_close(corners[1], Xy(10.0 - height / 2.0, 20.0 - width)));
        assert!(is_close(corners[3], Xy(10.0 + height / 2.0, 20.0)));
    }

    #[test]
    fn only_what_is_in_view_is_drawn() {
        let mut document = Schematic::new("circuitwright");
        document.items = vec![
            Item::Wire(Wire::new(vec![point(0.0, 0.0), point(10.0, 0.0)])),
            Item::Wire(Wire::new(vec![point(100.0, 100.0), point(110.0, 100.0)])),
            // straddling the view's right edge
            Item::Wire(Wire::new(vec![point(45.0, 10.0), point(60.0, 10.0)])),
        ];
        let drawing = Drawing::new(&document, &[]);
        let view = Bounds::spanning(point(0.0, 0.0), point(50.0, 50.0));
        let in_view: Vec<(f64, f64)> = drawing
            .visible(view)
            .map(|element| {
                let Primitive::Path { points, .. } = &element.primitives[0] else {
                    panic!()
                };
                (points[0].x.0, points[0].y.0)
            })
            .collect();
        assert_eq!(in_view, [(0.0, 0.0), (45.0, 10.0)]);
        assert_eq!(
            drawing
                .visible(Bounds::around(point(105.0, 100.0), 1.0, 1.0))
                .count(),
            1
        );
        assert_eq!(
            drawing
                .visible(Bounds::around(point(105.0, 0.0), 1.0, 1.0))
                .count(),
            0
        );
    }

    #[test]
    fn an_empty_sheet_draws_nothing() {
        let drawing = Drawing::new(&Schematic::new("circuitwright"), &[]);
        assert!(drawing.elements().is_empty());
        assert!(drawing.bounds().is_empty());
        assert_eq!(drawing.hit(point(0.0, 0.0), 5.0), None);
    }
}

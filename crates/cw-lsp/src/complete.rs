//! What can be written at a place in the code.
//!
//! The code there is seldom whole, so this goes by the words before the
//! place, and by the names of the last version that could be read.

use std::path::Path;

use cw_lang::ast::is_model_file;
use cw_lang::lexer::{Token, lex};

use crate::index::{Kind, Made, SHEET};
use crate::library;
use crate::project::{Project, clean, same_file};

/// What a completion is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Name(Kind),
    /// A kind of part of the language.
    Builtin,
    Keyword,
    Property,
    File,
    /// A symbol or a footprint of a library. These are found by more than
    /// how they are called, so what is typed may not be in the label.
    Library,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub label: String,
    pub sort: Sort,
    /// A few words about it.
    pub detail: String,
}

/// The words of the language, where they can be, and what they say.
const WORDS: &[(&str, &str, &str)] = &[
    ("sheet", "circuit", "a block to use several times: `circuit lowpass { … }`"),
    ("sheet", "part", "a kind of part, by its pins: `part ne555 { left 2 TRIG … }`"),
    ("sheet", "param", "a value by name: `param r = 1k`"),
    ("sheet", "import", "another file: `import \"power.ecl\"`"),
    ("sheet", "net", "a net by its pins: `net out { R1.2 R2.1 }`"),
    ("sheet", "firmware", "the program of a chip, for the tests and to run live: `firmware U3 \"build/app.elf\"`"),
    ("firmware", "clock", "how fast an AVR runs, or the crystal of an STM32 is, if none is drawn: `firmware U3 \"app.elf\" clock 8MHz`"),
    ("sheet", "behaviour", "how a chip answers on its bus, by a model: `behaviour U8 \"models/tmp.toml\"`"),
    ("sheet", "fpga", "the design of an FPGA, with its ports by net: `fpga U5 { port led = LED1 }`"),
    ("fpga", "source", "a file of the design: `source \"rtl/top.v\"`"),
    ("fpga", "top", "the module that has the ports: `top blinky`"),
    ("fpga", "port", "a port by its net, which gives the pin: `port led = LED1 drive 8mA`"),
    ("fpga", "clock", "a port where a clock comes in: `clock clk = CLK12 12MHz`"),
    ("in fpga", "pull", "a resistor in the chip: `port sda = SDA pull up`"),
    ("in fpga", "drive", "how much current an output gives: `port led = LED1 drive 8mA`"),
    ("in fpga", "up", "to the supply: `pull up`"),
    ("in fpga", "down", "to ground: `pull down`"),
    ("sheet", "interface", "what nets are for, which the linter goes by: `interface i2c data, clock`"),
    ("sheet", "simulate", "what to simulate: `simulate { op }`"),
    ("sheet", "test", "what has to be true: `test \"x\" { voltage out = 3.3V }`"),
    ("sheet", "board", "where the parts are and what is routed"),
    ("sheet", "sheet", "where parts are on the schematic: `sheet { place U1 at 20, 10 }`"),
    ("circuit", "input", "a port that has to be connected: `input in`"),
    ("circuit", "board", "its layout, for `place A1 at 10, 10` to put all of it on the board"),
    ("circuit", "output", "a port: `output out`"),
    ("circuit", "bidir", "a port for both directions"),
    ("circuit", "interface", "what nets are for, which the linter goes by: `interface i2c data, clock`"),
    ("circuit", "param", "a value an instance can replace: `param r = 1k`"),
    ("board", "place", "puts a part somewhere, in mm: `place R1 at 10, 5`"),
    ("board", "route", "lays the tracks of nets: `route VCC, GND 0.5mm`, `route RF 50ohm`"),
    ("board", "track", "a track laid by hand: `track R1.2 to 15, 8 on bottom to C1.1 width 0.5mm`"),
    ("board", "via", "a via laid by hand: `via GND at 10, 5`"),
    ("board", "text", "on the silkscreen: `text \"v1.2\" at 10, 5 size 1.5`"),
    ("board", "label", "where a part's name is on the silkscreen, from the part: `label R1 at 0, -2`"),
    ("board", "plane", "fills a layer with a net: `plane GND on inner1`"),
    ("board", "keepout", "an area without copper: `keepout 40, 0 to 60, 12`, or `keepout planes 40, 0 to 60, 12 on top`"),
    ("board", "area", "a part of the board with a name: `area HV 40, 0 to 60, 12 clearance 0.6mm`, for `route all 0.4mm at HV` too"),
    ("board", "size", "how large the board is, in mm: `size 100, 80 corner 3`"),
    ("board", "format", "a standard board or case: `format din_4`"),
    ("board", "outline", "the board's edge by its corners: `outline 0, 0 to 50, 0 to 50, 30`"),
    ("board", "hole", "a mounting hole: `hole 5, 5 m3`"),
    ("board", "holes", "a mounting hole in each corner: `holes m3 inset 4`"),
    ("board", "pair", "two nets side by side: `pair P, N 90ohm`, or `pair P, N 0.2mm gap 0.15mm`"),
    ("board", "stackup", "what the board is made of: `stackup jlc04161h_7628`, or `stackup { copper 35um … }`"),
    ("board", "match", "makes nets equally long: `match D0, D1 within 0.3mm`"),
    ("board", "layers", "how many layers of copper: `layers 4`, or `layers auto` for as few as do"),
    ("board", "rules", "what the copper has to keep to"),
    ("in sheet", "place", "puts a part on the sheet, in steps of the grid: `place U1 at 20, 10`"),
    ("in sheet", "tag", "a net's name at each pin, in place of wires: `tag out`"),
    ("in sheet", "wire", "wires for a net, however far it is: `wire out`"),
    ("rules", "clearance", "the least gap between two nets"),
    ("rules", "track_width", "for a route without a width"),
    ("rules", "via", "its size and its drill: `via 0.6mm 0.3mm`"),
    ("stackup", "copper", "a layer of copper: `copper 35um`"),
    ("stackup", "prepreg", "between two layers, its thickness and dielectric constant: `prepreg 0.21mm 4.4`"),
    ("stackup", "core", "between two layers, its thickness and dielectric constant: `core 1.065mm 4.6`"),
    ("simulate", "op", "the resting point; the tests need it"),
    ("simulate", "ac", "over frequency: `ac 1Hz to 1MHz points 20`"),
    ("simulate", "tran", "over time: `tran 10ms step 1us`"),
    ("simulate", "analog", "nets that ngspice works out while firmware runs, for its ADC: `analog filtered`"),
    ("simulate", "dc", "over a supply's voltage: `dc VCC 0V to 5V step 100mV`"),
    ("test", "voltage", "of a net: `voltage out = 3.3V +- 1%`"),
    ("test", "current", "through a part: `current D1 < 20mA`"),
    ("test", "value", "of a part: `value R1 = 10k`"),
    ("test", "power", "what a part turns into heat, the mean of the last `run`: `power Q1 < 200mW`"),
    ("test", "temperature", "of a part at that power, by its ThetaJA: `temperature Q1 < 80C`"),
    ("test", "level", "of a digital net: `level EN = high within 10ms`"),
    ("test", "frequency", "of a net: `frequency out = 1kHz +- 1%`"),
    ("test", "duty", "the part of the time that a net is high: `duty out = 40% +- 2%`"),
    ("test", "count", "the edges of a net since the last count: `count EN rising = 1`"),
    ("test", "delay", "between two edges: `delay in rising to out rising < 1ms`"),
    ("test", "console", "what the firmware has said since the last such check: `console U3 contains \"ready\" within 1s`"),
    ("test", "bus", "what went over I2C or SPI since the last such check: `bus U2 contains \"read 48: 32 00\"`"),
    ("test", "running", "that the firmware has not crashed: `running U3`"),
    ("test", "send", "a line to the serial port of a chip: `send U3 \"speed 50\"`"),
    ("test", "when", "does something once the firmware does: `when console U3 contains \"ready\" { press SW1 }`"),
    ("test", "run", "lets time pass: `run 50ms`"),
    ("test", "press", "closes a button or a switch: `press SW1 bounce 5ms`"),
    ("test", "release", "opens a button or a switch: `release SW1`"),
    ("test", "set", "turns a potentiometer or changes a resistor: `set RV1 30%`, `set R4 2k`, `set U8 temperature 30C`"),
    ("test", "drive", "puts a signal on a net: `drive in pwm 1kHz 40% 3.3V`"),
    ("test", "open", "breaks a part with two pins: `open R4`"),
    ("test", "short", "bridges a part with two pins: `short C2`"),
    ("test", "repeat", "runs with as many seeds: `repeat 20`"),
    ("test", "seed", "the first seed of what is left to chance: `seed 7`"),
    ("in test", "rising", "an edge from low to high"),
    ("in test", "falling", "an edge from high to low"),
    ("in test", "high", "above 70 % of the supply"),
    ("in test", "low", "below 30 % of the supply"),
    ("in test", "for", "all of that time: `voltage out < 3.4V for 10ms`"),
    ("in test", "contains", "a text that the firmware has said: `console U3 contains \"ready\"`"),
    ("in test", "bounce", "how long the contact chatters: `press SW1 bounce 5ms`"),
    ("signal", "pwm", "frequency, duty and height: `pwm 1kHz 40% 3.3V`"),
    ("signal", "square", "frequency and height: `square 1kHz 3.3V`"),
    ("signal", "sine", "frequency and amplitude: `sine 1kHz 1V offset 2.5V`"),
    ("signal", "pulse", "`pulse 5V to 4V for 10ms`, and back"),
    ("signal", "ramp", "`ramp 0V to 5V for 10ms`"),
    ("signal", "file", "a time and a voltage a line: `file \"wave.csv\"`"),
    ("part", "left", "pins on the left: `left 2 TRIG, 6 THRES`"),
    ("part", "right", "pins on the right"),
    ("part", "top", "pins at the top"),
    ("part", "bottom", "pins at the bottom"),
    ("part", "pins", "pins anywhere: `pins 1 OUT, 2 IN`"),
    ("part", "symbol", "a library's drawing and pins: `symbol \"Timer:NE555P\"`"),
    ("part", "footprint", "KiCad's name of it: `footprint \"Package_DIP:DIP-8_W7.62mm\"`"),
    ("part", "model", "how it is simulated: `model \"lm358.lib\" LM358 (3, 2, 8, 4, 1)`"),
    ("on board", "at", "the position, in mm: `at 10, 5`; for a width, the parts it is for"),
    ("on board", "width", "how wide a track is: `width 0.5mm`"),
    ("on board", "on", "the layer: `on bottom`"),
    ("on board", "rotated", "the angle, in degrees: `rotated 90`"),
    ("on board", "mirrored", "seen from behind: `mirrored`"),
    ("on board", "size", "how high the letters are, in mm: `size 1.5`"),
    ("on board", "off", "leaves it out: `route SDA off`, `label R1 off`"),
    ("on board", "clearance", "what a net, or all in an area, keeps from other nets: `clearance 0.6mm`"),
    ("on board", "class", "the class of nets it is in, as KiCad's rules call it: `class HV`"),
    ("on board", "gap", "what is between the tracks of a pair"),
    ("on board", "within", "how much lengths may differ, the region of a plane, or in a test how long it may take"),
    ("on board", "to", "the next corner: `0, 0 to 50, 30`"),
    ("on board", "corner", "what the corners are rounded by: `corner 3`"),
    ("on board", "length", "how long a board is that can have any length"),
    ("on board", "inset", "how far the holes are from the edges: `inset 4`"),
];

/// What a word of the language says.
pub(crate) fn word(word: &str) -> Option<&'static str> {
    WORDS.iter().find(|known| known.1 == word).map(|known| known.2)
}

const KEPT_OUT: [&str; 3] = ["tracks", "vias", "planes"];
const LAYERS: [&str; 4] = ["top", "inner1", "inner2", "bottom"];

/// The block the place is in, by its first word; `with` for the braces of an
/// instance, whose circuit is the path.
#[derive(Debug, Clone, PartialEq)]
struct Block {
    word: String,
    circuit: Vec<String>,
    /// The name after the word, and where it is.
    name: Option<(String, usize)>,
}

fn is_letter(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The names in a path: `F1.out` is two.
fn path_of(tokens: &[Token], text: &str) -> Vec<String> {
    let mut path = Vec::new();
    for pair in tokens.rchunks(2) {
        let [step, Token::Dot] = pair else { break };
        match step {
            Token::Ident { name, .. } => path.push(name.clone()),
            Token::Number { span } => path.push(text[span.start..span.end].to_string()),
            _ => break,
        }
    }
    path.reverse();
    path
}

impl Project {
    /// What can be written at `offset` of a file, whose text may be newer
    /// than the project. Also returns where the word there begins.
    pub fn complete(&self, file: u32, text: &str, offset: usize) -> (usize, Vec<Completion>) {
        let offset = offset.min(text.len());
        let start = text[..offset].rfind(|c| !is_letter(c)).map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
        let before = &text[..start];
        let line_start = before.rfind('\n').map_or(0, |end| end + 1);
        // In quotes there are only files, in comments nothing.
        let (line_tokens, errors) = lex(&before[line_start..]);
        if let Some(open) = errors.iter().find(|error| error.message.starts_with("unterminated")) {
            let quote = line_start + open.span.start + 1;
            let import = matches!(line_tokens.first(), Some(Token::Ident { name, .. }) if name == "import")
                || matches!(line_tokens.first(), Some(Token::Ident { name, .. }) if name == "model");
            if import {
                return (quote, self.importable(file));
            }
            let line = &text[line_start..quote - 1];
            let found = library::quoted(line).map(|kind| {
                library::completions(kind, text.get(quote..offset).unwrap_or_default(), line)
            });
            return (quote, found.unwrap_or_default());
        }
        if in_comment(&before[line_start..]) {
            return (start, Vec::new());
        }
        // The word being written may be a number, which nothing completes.
        if text[start..offset].starts_with(|c: char| c.is_ascii_digit()) && !before.ends_with('.') {
            return (start, Vec::new());
        }

        let (tokens, _) = lex(before);
        let (blocks, line) = blocks(&tokens[..tokens.len() - 1], before);
        let circuit = blocks.iter().rev().find(|block| block.word == "circuit");
        let named = circuit.and_then(|block| block.name.as_ref());
        let scope = self.index.scope_in(file, named.map(|(name, at)| (name.as_str(), *at)));
        let mut found = self.fitting(blocks.last(), line, before, scope);
        // The word itself is a name as well, for being there.
        let typed = &text[start..offset];
        if matches!(line, [Token::Ident { name, .. }, Token::Eq] if name != "param")
            && blocks.last().is_none_or(|block| block.word == "circuit")
        {
            found.extend(library::named(typed));
        }
        let own = |c: &Completion| c.label == typed && matches!(c.sort, Sort::Name(Kind::Net));
        found.retain(|completion| !own(completion));
        // Those of a library are in the order they fit already.
        found.sort_by_cached_key(|c| match c.sort {
            Sort::Library => (rank(c.sort), String::new()),
            sort => (rank(sort), c.label.to_lowercase()),
        });
        found.dedup_by(|a, b| a.label == b.label);
        (start, found)
    }

    fn fitting(
        &self,
        block: Option<&Block>,
        line: &[Token],
        text: &str,
        scope: usize,
    ) -> Vec<Completion> {
        let word = block.map_or("", |block| block.word.as_str());
        if matches!(line.last(), Some(Token::Dot)) {
            return self.members(&path_of(line, text), scope);
        }
        let first = match line.first() {
            Some(Token::Ident { name, .. }) => name.as_str(),
            _ => "",
        };
        let last = line.last();
        let listed = matches!(last, Some(Token::Comma)) || line.len() == 1;
        match word {
            "" | "circuit" => self.statement(line, first, scope, word == "circuit"),
            "with" => self.given(block.expect("it has a word"), line, scope),
            "net" => self.things(scope),
            "board" if line.is_empty() => words("board"),
            "board" | "route" => {
                if matches!(last, Some(Token::Ident { name, .. }) if name == "on") {
                    return LAYERS.iter().map(|layer| keyword(layer, "a layer")).collect();
                }
                match first {
                    "place" if line.len() == 1 => self.unplaced(scope),
                    "place" => {
                        let has = |word: &str| line.iter().any(|token| {
                            matches!(token, Token::Ident { name, .. } if name == word)
                        });
                        let mut known = words("on board");
                        known.retain(|word| match word.label.as_str() {
                            "at" => !has("at"),
                            "on" | "rotated" => has("at") && !has(&word.label),
                            _ => false,
                        });
                        known
                    }
                    "layers" if line.len() == 1 => vec![keyword("auto", "as few as the tracks need")],
                    "stackup" if line.len() == 1 => {
                        let root = self.files.files.first().and_then(|entry| entry.parent());
                        let own = cw_doc::stackups::all(root).into_iter().map(|own| {
                            let title = own.read.map_or_else(|why| format!("cannot be read: {why}"), |read| read.0);
                            keyword(&own.name, &title)
                        });
                        let mut all: Vec<Completion> = own.collect();
                        for known in cw_pcb::STACKUPS {
                            if all.iter().all(|own| own.label != known.name) {
                                all.push(keyword(known.name, known.title));
                            }
                        }
                        all
                    }
                    "layers" | "rules" | "stackup" => Vec::new(),
                    "keepout" => match last {
                        Some(Token::Number { .. }) => {
                            words("on board").into_iter().filter(|word| ["to", "on"].contains(&word.label.as_str())).collect()
                        }
                        Some(Token::Comma) | None => KEPT_OUT.map(|word| keyword(word, "what may not be there")).to_vec(),
                        Some(_) if line.len() == 1 => KEPT_OUT.map(|word| keyword(word, "what may not be there")).to_vec(),
                        Some(_) => Vec::new(),
                    },
                    // After the width: `route all 0.15mm at U3`.
                    "route" | "pair" | "area" if matches!(last, Some(Token::Number { .. })) => {
                        let known: &[&str] = match first {
                            "route" => &["clearance", "class", "at", "off"],
                            "pair" => &["gap", "clearance", "class", "off"],
                            _ => &["to", "on", "clearance"],
                        };
                        words("on board").into_iter().filter(|word| known.contains(&word.label.as_str())).collect()
                    }
                    "area" => Vec::new(),
                    "route" if line.iter().any(|t| matches!(t, Token::Ident { name, .. } if name == "at")) => {
                        self.things(scope)
                    }
                    "track" if line.len() == 1 || matches!(last, Some(Token::Ident { name, .. }) if name == "to") => {
                        self.things(scope)
                    }
                    "label" if line.len() == 1 => self.all_parts(scope),
                    "text" | "label" => {
                        let known: &[&str] = match first {
                            "text" => &["at", "on", "rotated", "size"],
                            _ => &["at", "rotated", "size", "off"],
                        };
                        let said = |word: &str| line.iter().any(|token| {
                            matches!(token, Token::Ident { name, .. } if name == word)
                        });
                        let mut words = words("on board");
                        words.retain(|w| known.contains(&w.label.as_str()) && !said(&w.label));
                        words
                    }
                    "via" if line.len() == 2 => {
                        words("on board").into_iter().filter(|word| word.label == "at").collect()
                    }
                    "track" => {
                        let known = ["to", "on", "width"];
                        words("on board").into_iter().filter(|w| known.contains(&w.label.as_str())).collect()
                    }
                    "format" if line.len() == 1 => {
                        cw_pcb::FORMATS.iter().map(|format| keyword(format.name, format.title)).collect()
                    }
                    "hole" | "holes" if line.len() == if first == "hole" { 4 } else { 1 } => {
                        let screws = cw_pcb::format::SCREWS.iter();
                        screws.map(|(name, size)| keyword(name, &format!("a hole of {size} mm"))).collect()
                    }
                    "size" | "format" | "outline" | "holes" | "hole" => {
                        let known: &[&str] = match first {
                            _ if line.len() == 1 => &[],
                            "size" => &["corner", "at"],
                            "format" => &["rotated", "at", "length"],
                            "outline" => &["to"],
                            "holes" => &["inset"],
                            _ => &[],
                        };
                        let after = matches!(last, Some(Token::Ident { .. } | Token::Number { .. }));
                        words("on board").into_iter().filter(|w| after && known.contains(&w.label.as_str())).collect()
                    }
                    _ if listed || line.is_empty() => {
                        let mut nets = self.things(scope);
                        if first == "route" {
                            nets.push(keyword("power", "the supplies, and what feeds a chip"));
                            nets.push(keyword("all", "every net that is left"));
                        }
                        nets
                    }
                    _ => {
                        let wanted = match first {
                            "plane" => "on",
                            "pair" => "gap",
                            "match" => "within",
                            _ => return Vec::new(),
                        };
                        // Where a plane is: its layer, then its region.
                        let region = first == "plane" && matches!(last, Some(Token::Ident { .. }));
                        let on = line.iter().any(|t| matches!(t, Token::Ident { name, .. } if name == "on"));
                        words("on board")
                            .into_iter()
                            .filter(|word| {
                                word.label == wanted && !(first == "plane" && on)
                                    || region && word.label == "within"
                            })
                            .collect()
                    }
                }
            }
            "sheet" if line.is_empty() => words("in sheet"),
            "sheet" => match first {
                "place" if line.len() == 1 => self.all_parts(SHEET),
                "place" => {
                    let has = |word: &str| line.iter().any(|token| {
                        matches!(token, Token::Ident { name, .. } if name == word)
                    });
                    let mut known = words("on board");
                    known.retain(|word| match word.label.as_str() {
                        "at" => !has("at"),
                        "rotated" | "mirrored" => has("at") && !has(&word.label),
                        _ => false,
                    });
                    known
                }
                _ if listed => self.things(scope),
                _ => Vec::new(),
            },
            "simulate" if line.is_empty() => words("simulate"),
            "simulate" if first == "dc" && line.len() == 1 => {
                let mut supplies = self.things(scope);
                supplies.retain(|net| net.sort == Sort::Name(Kind::Supply));
                supplies
            }
            "test" if line.is_empty() => words("test"),
            "fpga" if line.is_empty() => words("fpga"),
            "fpga" => match last {
                Some(Token::Eq) => self.things(scope),
                Some(Token::Ident { name, .. }) if name == "pull" => {
                    words("in fpga").into_iter().filter(|word| ["up", "down"].contains(&word.label.as_str())).collect()
                }
                _ if first == "port" && line.len() > 3 => {
                    words("in fpga").into_iter().filter(|word| ["pull", "drive"].contains(&word.label.as_str())).collect()
                }
                _ => Vec::new(),
            },
            "when" if line.is_empty() => {
                const DONE: [&str; 7] = ["press", "release", "set", "drive", "open", "short", "send"];
                words("test").into_iter().filter(|word| DONE.contains(&word.label.as_str())).collect()
            }
            "test" | "when" if line.len() == 1 => match first {
                "when" => words("test").into_iter().filter(|word| ["console", "bus", "level"].contains(&word.label.as_str())).collect(),
                "voltage" | "node" | "level" | "frequency" | "duty" | "count" | "delay" | "drive" => self.things(scope),
                "run" | "repeat" | "seed" => Vec::new(),
                _ => self.all_parts(SHEET),
            },
            "test" | "when" => {
                // What comes after `when` is as in a line of its own.
                let (first, line) = match (first, line.get(1)) {
                    ("when", Some(Token::Ident { name, .. })) => (name.as_str(), &line[1..]),
                    _ => (first, line),
                };
                let said = |word: &str| matches!(last, Some(Token::Ident { name, .. }) if name == word);
                let some = |group: &str, wanted: &[&str]| {
                    let mut known = words(group);
                    known.retain(|word| wanted.contains(&word.label.as_str()));
                    known
                };
                let after_number = matches!(last, Some(Token::Number { .. })) || said("high") || said("low");
                match first {
                    "level" if line.len() == 1 => self.things(scope),
                    "console" | "bus" if line.len() == 1 => self.all_parts(SHEET),
                    "console" | "bus" if line.len() == 2 => some("in test", &["contains"]),
                    "console" | "bus" if matches!(last, Some(Token::Str { .. })) => some("on board", &["within"]),
                    "drive" if line.len() == 2 => words("signal"),
                    "press" | "release" if line.len() == 2 => some("in test", &["bounce"]),
                    "delay" if said("to") => self.things(scope),
                    "count" | "delay" if line.len() == 2 || line.len() == 5 => some("in test", &["rising", "falling"]),
                    "delay" if line.len() == 3 => some("on board", &["to"]),
                    "level" if matches!(last, Some(Token::Eq)) => some("in test", &["high", "low"]),
                    "voltage" | "current" | "level" | "frequency" | "duty" if after_number => {
                        let mut known = some("on board", &["within"]);
                        known.extend(some("in test", &["for"]));
                        known
                    }
                    _ => Vec::new(),
                }
            }
            "part" | "rules" | "stackup" if line.is_empty() => words(word),
            _ => Vec::new(),
        }
    }

    /// In a line of a sheet or a circuit.
    fn statement(
        &self,
        line: &[Token],
        first: &str,
        scope: usize,
        circuit: bool,
    ) -> Vec<Completion> {
        let Some(last) = line.last() else {
            let mut known = self.things(scope);
            if circuit {
                known.extend(words("circuit"));
            }
            known.extend(words("sheet"));
            return known;
        };
        let given = line.iter().position(|token| *token == Token::Eq);
        let declares = |word: &str| first == word && !matches!(line.get(1), Some(Token::Eq));
        match given {
            Some(at) if at + 1 == line.len() => {
                if declares("param") {
                    return self.defs(scope, &[Kind::Param, Kind::Module]);
                }
                let mut known =
                    self.defs(scope, &[Kind::Circuit, Kind::PartKind, Kind::Param, Kind::Module]);
                known.extend(cw_doc::kinds().map(|kind| {
                    let pins = cw_doc::kind_pins(kind, None).map_or(0, |pins| pins.len());
                    let detail = format!("a kind of part with {pins} pins");
                    Completion { label: kind.into(), sort: Sort::Builtin, detail }
                }));
                known
            }
            Some(_) if *last == Token::Eq => self.defs(scope, &[Kind::Param, Kind::Module]),
            // `R1 = resistor `: a param, or a property.
            Some(_) if !matches!(last, Token::RBrace | Token::RParen | Token::Comma) => {
                let mut known = vec![
                    property("pkg", "its package: `pkg=0603`, or a footprint of KiCad, `pkg=\"Library:Name\"`"),
                    property("fitted", "`fitted=no` for a part that has its place on the board, but is not soldered on"),
                    property("model", "its SPICE model, from a file that is imported"),
                ];
                known.extend(self.defs(scope, &[Kind::Param]));
                known
            }
            Some(_) => Vec::new(),
            None => match last {
                Token::DashDash | Token::LParen | Token::Comma => self.things(scope),
                Token::Str { .. } if first == "import" && line.len() == 2 => {
                    vec![keyword("as", "to use what is in it by this name")]
                }
                Token::Ident { .. } if first == "import" && line.len() > 1 => {
                    vec![keyword("from", "the file it is in")]
                }
                _ => Vec::new(),
            },
        }
    }

    /// Between the braces of an instance.
    fn given(&self, block: &Block, line: &[Token], scope: usize) -> Vec<Completion> {
        let path: Vec<&str> = block.circuit.iter().map(String::as_str).collect();
        let circuit = self.index.defined(&path, scope).and_then(|found| found.last().copied());
        let Some(circuit) = circuit else { return Vec::new() };
        // Several may be in a line: `{ in = a, r = 1k }`.
        let since = line.iter().rposition(|token| *token == Token::Comma).map_or(0, |at| at + 1);
        let ports = self.ports(circuit);
        match &line[since..] {
            [] => {
                let taken = |name: &str| line.iter().any(|token| {
                    matches!(token, Token::Ident { name: other, .. } if other == name)
                });
                let known = ports.into_iter().map(|(port, line)| self.named(port, line));
                known.filter(|port| !taken(&port.label)).collect()
            }
            [Token::Ident { name, .. }, Token::Eq] => {
                let port = ports.iter().find(|port| self.index.symbols[port.0].name == *name);
                match port.map(|port| self.index.symbols[port.0].kind) {
                    Some(Kind::Param) => self.defs(scope, &[Kind::Param, Kind::Module]),
                    _ => self.things(scope),
                }
            }
            _ => Vec::new(),
        }
    }

    fn named(&self, symbol: usize, detail: String) -> Completion {
        let known = &self.index.symbols[symbol];
        Completion { label: known.name.clone(), sort: Sort::Name(known.kind), detail }
    }

    /// A symbol under the name it has here.
    fn called(&self, name: &str, symbol: usize) -> Completion {
        let known = &self.index.symbols[symbol];
        let detail = match known.kind {
            Kind::Part | Kind::Supply | Kind::Instance | Kind::Param | Kind::Alias => {
                let code = known.code.map(|code| self.slice(code)).unwrap_or_default();
                let value = code.split_once('=').map_or("", |parts| parts.1.trim());
                value.lines().next().unwrap_or_default().to_string()
            }
            kind => kind.name().to_string(),
        };
        Completion { label: name.into(), sort: Sort::Name(known.kind), detail }
    }

    /// Everything that can be connected in a scope.
    fn things(&self, scope: usize) -> Vec<Completion> {
        let own = self.index.scopes[scope].things.iter();
        let mut known: Vec<Completion> = own.map(|(name, s)| self.called(name, *s)).collect();
        let rails = self.index.rails.iter().filter(|(name, _)| *name != "gnd");
        known.extend(rails.map(|(name, symbol)| self.called(name, *symbol)));
        known
    }

    fn defs(&self, scope: usize, kinds: &[Kind]) -> Vec<Completion> {
        let mut known = Vec::new();
        let mut at = Some(scope);
        while let Some(index) = at {
            let here = self.index.scopes[index].defs.iter();
            let fitting = here.filter(|(_, s)| kinds.contains(&self.index.symbols[**s].kind));
            known.extend(fitting.map(|(name, symbol)| self.called(name, *symbol)));
            at = self.index.scopes[index].around;
        }
        known
    }

    /// What can come after `path.`
    fn members(&self, path: &[String], scope: usize) -> Vec<Completion> {
        let steps: Vec<&str> = path.iter().map(String::as_str).collect();
        let Some((first, rest)) = steps.split_first() else { return Vec::new() };
        if let Some(thing) = self.index.thing(first, scope) {
            let mut owner = thing;
            for step in rest {
                match self.index.member(owner, step) {
                    Some(crate::Target::Symbol(next)) => owner = next,
                    _ => return Vec::new(),
                }
            }
            if let Some(inner) = self.index.inside(owner) {
                let things = self.index.scopes[inner].things.iter();
                return things.map(|(name, symbol)| self.called(name, *symbol)).collect();
            }
            let pins = self.index.pins(owner).unwrap_or_default();
            let plain = |name: &&str| !name.is_empty() && name.chars().all(is_letter);
            return pins
                .into_iter()
                // Of `TXD0/IO1` either name does.
                .map(|(number, name)| match name.split('/').find(plain).map(str::to_string) {
                    Some(one) if one != number => {
                        let all = if one == name { String::new() } else { format!(", {name}") };
                        (one, format!("pin {number}{all}"))
                    }
                    _ => (number, if name == "~" { "pin".into() } else { format!("pin {name}") }),
                })
                .map(|(label, detail)| Completion { label, sort: Sort::Name(Kind::Pin), detail })
                .collect();
        }
        let Some(found) = self.index.defined(&steps, scope) else { return Vec::new() };
        match found.last().map(|symbol| &self.index.symbols[*symbol].made) {
            Some(Made::Module(inner)) => {
                let defs = self.index.scopes[*inner].defs.iter();
                defs.map(|(name, symbol)| self.called(name, *symbol)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The parts of the design, or of a circuit, by their paths, those in
    /// circuits in use too.
    fn all_parts(&self, scope: usize) -> Vec<Completion> {
        let mut parts = Vec::new();
        self.parts_in(scope, "", 0, &mut parts);
        parts
    }

    /// The parts that a board does not place, and the circuits in use that
    /// have a layout.
    fn unplaced(&self, scope: usize) -> Vec<Completion> {
        let mut parts = self.all_parts(scope);
        for (name, symbol) in &self.index.scopes[scope].things {
            let laid_out = |inner| self.index.placed.iter().any(|placed| placed.0 == inner);
            if self.index.symbols[*symbol].kind == Kind::Instance && self.index.inside(*symbol).is_some_and(laid_out) {
                parts.push(self.called(name, *symbol));
            }
        }
        let placed = |name: &str| self.index.placed.iter().any(|placed| placed.0 == scope && placed.1 == name);
        parts.retain(|part| {
            // With all of its circuit, or by itself.
            let mut around = part.label.match_indices('.').map(|(at, _)| &part.label[..at]);
            !placed(&part.label) && !around.any(placed)
        });
        parts
    }

    fn parts_in(&self, scope: usize, prefix: &str, depth: usize, parts: &mut Vec<Completion>) {
        for (name, symbol) in &self.index.scopes[scope].things {
            let path = format!("{prefix}{name}");
            match self.index.symbols[*symbol].kind {
                Kind::Part => parts.push(self.called(&path, *symbol)),
                Kind::Instance if depth < 4 => {
                    if let Some(inner) = self.index.inside(*symbol) {
                        self.parts_in(inner, &format!("{path}."), depth + 1, parts);
                    }
                }
                _ => {}
            }
        }
    }

    /// The files an import can name, from the file it is in.
    fn importable(&self, file: u32) -> Vec<Completion> {
        let Some(from) = self.files.files.get(file as usize) else { return Vec::new() };
        let from = clean(from);
        let folder = from.parent().unwrap_or(Path::new("."));
        let mut found = Vec::new();
        let mut folders = vec![folder.to_path_buf()];
        for _ in 0..3 {
            for inner in std::mem::take(&mut folders) {
                for path in std::fs::read_dir(inner).into_iter().flatten().flatten() {
                    let path = path.path();
                    let hidden = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
                    if hidden || same_file(&path, &from) || found.len() > 200 {
                        continue;
                    }
                    if path.is_dir() {
                        folders.push(path);
                        continue;
                    }
                    let name = path.strip_prefix(folder).unwrap_or(&path);
                    let name = name.to_string_lossy().replace('\\', "/");
                    let detail = match name.ends_with(".ecl") {
                        true => "code",
                        false if is_model_file(&name) => "SPICE models",
                        false => continue,
                    };
                    found.push(Completion { label: name, sort: Sort::File, detail: detail.into() });
                }
            }
        }
        found.sort_by(|a, b| a.label.cmp(&b.label));
        found
    }
}

fn rank(sort: Sort) -> u8 {
    match sort {
        Sort::Name(Kind::Port(_) | Kind::Pin) => 0,
        Sort::Name(_) => 1,
        Sort::Property => 2,
        Sort::Builtin => 3,
        Sort::Keyword => 4,
        Sort::File => 5,
        Sort::Library => 6,
    }
}

fn keyword(word: &str, detail: &str) -> Completion {
    Completion { label: word.into(), sort: Sort::Keyword, detail: detail.into() }
}

fn property(word: &str, detail: &str) -> Completion {
    Completion { label: word.into(), sort: Sort::Property, detail: detail.into() }
}

fn words(place: &str) -> Vec<Completion> {
    let here = WORDS.iter().filter(|word| word.0 == place);
    here.map(|word| keyword(word.1, word.2)).collect()
}

/// Whether a line's end is in a comment.
fn in_comment(line: &str) -> bool {
    let mut quoted = false;
    let mut last = ' ';
    for c in line.chars() {
        match c {
            '"' if last != '\\' => quoted = !quoted,
            '#' if !quoted => return true,
            '/' if !quoted && last == '/' => return true,
            _ => {}
        }
        last = c;
    }
    false
}

/// The blocks the end of the code is in, and the statement it is in, as far
/// as that goes.
fn blocks<'a>(tokens: &'a [Token], text: &str) -> (Vec<Block>, &'a [Token]) {
    let mut blocks = Vec::new();
    let mut begin = 0;
    let mut brackets = 0;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::LBrace => {
                let line = &tokens[begin..at];
                // The brace may be in the line after its word.
                let given = line.iter().rposition(|token| *token == Token::Eq);
                let block = match given {
                    Some(given) => {
                        let mut path = line[given + 1..].to_vec();
                        path.push(Token::Dot);
                        Block { word: "with".into(), circuit: path_of(&path, text), name: None }
                    }
                    None => {
                        let mut names = line.iter().filter_map(|token| match token {
                            Token::Ident { name, span } => Some((name.clone(), span.start)),
                            _ => None,
                        });
                        let word = names.next().map(|word| word.0).unwrap_or_default();
                        Block { word, circuit: Vec::new(), name: names.next() }
                    }
                };
                blocks.push(block);
                begin = at + 1;
                brackets = 0;
            }
            Token::RBrace => {
                blocks.pop();
                begin = at + 1;
                brackets = 0;
            }
            Token::LParen => brackets += 1,
            Token::RParen => brackets = (brackets - 1).max(0),
            Token::Newline => {
                let before = at.checked_sub(1).map(|before| &tokens[before]);
                let goes_on = brackets > 0
                    || matches!(before, Some(Token::DashDash | Token::Comma))
                    || matches!(tokens.get(at + 1), Some(Token::DashDash | Token::LBrace));
                // An empty line ends whatever was left open.
                if !goes_on || matches!(before, Some(Token::Newline)) {
                    begin = at + 1;
                    brackets = 0;
                }
            }
            _ => {}
        }
    }
    let mut line = &tokens[begin..];
    while let [Token::Newline, rest @ ..] = line {
        line = rest;
    }
    // One that goes on in the next line.
    while let [rest @ .., Token::Newline] = line {
        line = rest;
    }
    (blocks, line)
}

//! What runs the program of a chip.

use crate::image::{Family, Image};

/// Simulated time in picoseconds since the start.
pub type Time = u64;

pub const SECOND: Time = 1_000_000_000_000;

pub fn seconds(time: Time) -> f64 {
    time as f64 / SECOND as f64
}

pub fn time(seconds: f64) -> Time {
    (seconds * SECOND as f64).round() as Time
}

/// A bit for each pin of a chip.
pub type Bits = u128;

/// What a chip does with its pins. Bit `n` is the pin that the firmware calls
/// `n`: GPIO `n`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pins {
    /// The pins that it drives, and those of them that it drives high.
    pub driven: Bits,
    pub high: Bits,
    /// The pins with a pull-up or a pull-down of its own.
    pub up: Bits,
    pub down: Bits,
}

impl Pins {
    /// The same, but those of `mask` as in `new`.
    pub fn with(self, mask: Bits, new: Pins) -> Pins {
        let of = |old: Bits, new: Bits| old & !mask | new & mask;
        Pins { driven: of(self.driven, new.driven), high: of(self.high, new.high), up: of(self.up, new.up), down: of(self.down, new.down) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    Running,
    /// It waits for an interrupt.
    Asleep,
    /// It has run into a fault, or has given up.
    Stopped(String),
}

/// Runs the program of one chip. It stays in the thread that made it.
pub trait Engine {
    /// How long it has run.
    fn now(&self) -> Time;

    /// The pins that its last inputs have changed at once, as the device on a
    /// bus does: that is no work of its program, which may be ahead by then.
    fn answered(&mut self) -> Bits {
        0
    }

    /// How far all that it does to its pins is known. An emulator goes in steps,
    /// and what a bus does within one comes out afterwards, one by one.
    fn reached(&self) -> Time {
        self.now()
    }

    /// When the pins became what they are.
    fn since(&self) -> Time {
        self.now()
    }

    /// As the RUN or RESET pin does. The time goes on.
    fn reset(&mut self);

    /// Lets time pass without the chip, which is held in reset.
    fn skip(&mut self, until: Time);

    /// Runs until the pins have changed, but not past `until` by more than an
    /// instruction or two. It also returns when it is about to look at a wire,
    /// for the others to come that far first.
    fn run(&mut self, until: Time) -> Result<(), String>;

    fn pins(&self) -> Pins;

    /// The levels from outside since `at`, of the pins in `mask`; the others
    /// float. That may be a little before or after its own time.
    fn set_inputs(&mut self, at: Time, mask: Bits, level: Bits);

    /// The pins with something on them. What serial ports do on the others
    /// need not be made into levels.
    fn wire(&mut self, _pins: Bits) {}

    /// Where it has the voltage at a pin from, if it ever looks at that: an
    /// analog input. `full` is the volts that such an input has at most.
    fn probe(&mut self, _gpio: u8, _probe: crate::analog::Probe, _full: f64) {}

    /// Whether it has no time of its own: it only answers, at once, to what
    /// its inputs do.
    fn reacts(&self) -> bool {
        false
    }

    /// Whether it sees its inputs all the time, as a design does at each
    /// clock. It must then not run ahead of who makes them. A processor may:
    /// it stops before it looks at a wire.
    fn watches(&self) -> bool {
        false
    }

    /// How long it may take until its program has set up its pins.
    fn sets_up(&self) -> Time {
        SECOND / 50
    }

    /// The transfers on its buses since the last call, a line for each.
    fn passed(&mut self) -> String {
        String::new()
    }

    /// What the program has said since the last call, on each of its serial
    /// ports.
    fn said(&mut self) -> Vec<(u8, Vec<u8>)>;

    /// Bytes on the wire to its serial port.
    fn send(&mut self, bytes: &[u8]);

    fn condition(&self) -> Condition;

    /// What the program uses that its emulator does not have, told once.
    fn missing(&mut self) -> Option<String> {
        None
    }

    /// That the program has crashed and begun anew by itself, told once.
    fn crashed(&mut self) -> Option<String> {
        None
    }

    /// For a debugger to look into the chip, where that can be done.
    fn inspect(&mut self) -> Option<&mut dyn crate::debug::Inspect> {
        None
    }

    /// Gives what a model measures a value. False: it measures no such thing.
    fn feel(&mut self, _input: &str, _value: f64) -> bool {
        false
    }
}

/// The engine for a program.
pub fn engine_for(image: &Image) -> Result<Box<dyn Engine>, String> {
    Ok(match image.family {
        Family::Rp2350 => Box::new(crate::rp::Rp::rp2350(image)?),
        Family::Rp2040 => Box::new(crate::rp::Rp::rp2040(image)?),
        // `avr::Board` has which one it is, and its clock.
        Family::Esp => return Err("this program is for an ESP32, and nothing says which".into()),
        Family::Stm32 => return Err("this program is for an STM32, and nothing says which".into()),
        Family::Avr => return Err("this program is for an AVR, and nothing says which".into()),
    })
}

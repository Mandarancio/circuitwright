//! The RP2040 and the RP2350, by picoem.

use rp2350_emu::PinState;

use crate::engine::{Condition, Engine, Pins, SECOND, Time};
use crate::image::Image;
use crate::serial::{Hearer, Sender};

/// The clocks between two looks at the pins while a core is awake.
const QUANTUM: u32 = 64;
const FLASH: u32 = 0x1000_0000;
/// The largest flash that the chips take.
const FLASH_SIZE: usize = 16 << 20;
/// Where the SDK has the program after the RP2040's second boot stage.
const VECTORS: u32 = 0x100;
/// The number of that exception.
const HARD_FAULT: u32 = 3;
/// `bkpt`, where the SDK ends after a panic and at a fault.
const BKPT: u16 = 0xBE;

enum Chip {
    A(Box<rp2350_emu::Emulator>),
    B(Box<rp2040_emu::Emulator>),
}

/// The same call to either chip.
macro_rules! both {
    ($chip:expr, $e:ident => $call:expr) => {
        match $chip {
            Chip::A($e) => $call,
            Chip::B($e) => $call,
        }
    };
}

pub struct Rp {
    chip: Chip,
    now: Time,
    /// What is left of the last picosecond, in parts of the clock's rate.
    rest: u64,
    pins: Pins,
    inputs: (u64, u64),
    /// The pins with something on them.
    wired: u64,
    ports: [(Sender, Hearer); 2],
}

impl Rp {
    pub fn rp2350(image: &Image) -> Result<Rp, String> {
        let builder = rp2350_emu::EmulatorBuilder::new(Default::default()).step_quantum(QUANTUM);
        let mut chip = builder.build().map_err(|error| error.to_string())?;
        chip.load_bootrom(rp2350_emu::BOOTROM);
        chip.attach_flash(size_for(image)?);
        for (address, bytes) in &image.parts {
            chip.program_flash(address - FLASH, bytes);
        }
        Ok(Rp::new(Chip::A(Box::new(chip))))
    }

    pub fn rp2040(image: &Image) -> Result<Rp, String> {
        let builder = rp2040_emu::EmulatorBuilder::new(Default::default()).step_quantum(QUANTUM);
        let mut chip = builder.build().map_err(|error| error.to_string())?;
        chip.load_bootrom(rp2040_emu::BOOTROM);
        let mut flash = vec![0xff; size_for(image)?];
        for (address, bytes) in &image.parts {
            let at = (address - FLASH) as usize;
            flash[at..at + bytes.len()].copy_from_slice(bytes);
        }
        chip.load_flash(&flash);
        Ok(Rp::new(Chip::B(Box::new(chip))))
    }

    fn new(mut chip: Chip) -> Rp {
        both!(&mut chip, e => (0..2).for_each(|port| e.uart_listen(port)));
        let mut new = Rp { chip, now: 0, rest: 0, pins: Pins::default(), inputs: (0, 0), wired: 0, ports: Default::default() };
        new.reset();
        new
    }

    /// The time of a bit on a serial port, if it is on.
    fn bit(&mut self, port: usize) -> Option<Time> {
        SECOND.checked_div(both!(&mut self.chip, e => e.uart_baud(port)))
    }

    /// The pins as they are seen from outside: the emulators have only the
    /// level at rest of a serial port.
    fn look(&self) -> Pins {
        let mut pins = both!(&self.chip, e => seen(e.pins()));
        for (port, _) in self.ports.iter().enumerate().filter(|(_, (sender, _))| sender.low) {
            pins.high &= !both!(&self.chip, e => e.uart_pins(port)).0;
        }
        pins
    }

    /// What the serial ports do until now.
    fn talk(&mut self) {
        for port in 0..2 {
            let begun = both!(&mut self.chip, e => e.uart_take_begun(port));
            if !begun.is_empty() && both!(&self.chip, e => e.uart_pins(port)).0 & self.wired != 0 {
                let frame = both!(&mut self.chip, e => e.uart_frame(port));
                if let Some(bit) = self.bit(port) {
                    begun.iter().for_each(|byte| self.ports[port].0.send(*byte, frame, bit, self.now));
                }
            }
            let (sender, hearer) = &mut self.ports[port];
            sender.pass(self.now);
            while let Some(byte) = hearer.pass(self.now) {
                both!(&mut self.chip, e => e.uart_receive(port, byte));
            }
        }
    }
}

/// As much flash as the program needs, and at least that of a Pico 2: the
/// boot ROM and the SDK ask how much there is.
fn size_for(image: &Image) -> Result<usize, String> {
    let end = image.parts.iter().map(|(address, bytes)| (address - FLASH) as usize + bytes.len()).max().unwrap_or(0);
    match end.max(4 << 20).next_power_of_two() {
        size if size <= FLASH_SIZE => Ok(size),
        _ => Err("the program does not fit into 16 MB of flash".into()),
    }
}

fn seen(pins: PinState) -> Pins {
    Pins { driven: pins.driven, high: pins.high, up: pins.pull_up, down: pins.pull_down }
}

impl Engine for Rp {
    fn now(&self) -> Time {
        self.now
    }

    fn reset(&mut self) {
        match &mut self.chip {
            Chip::A(e) => e.reset(),
            Chip::B(e) => {
                e.reset();
                // Its boot ROM asks the flash for things that are not modelled.
                e.direct_boot_from_flash(VECTORS);
            }
        }
        let (mask, level) = self.inputs;
        both!(&mut self.chip, e => e.gpio_wire(mask, level));
        self.ports = Default::default();
        self.pins = self.look();
    }

    fn skip(&mut self, until: Time) {
        self.now = self.now.max(until);
    }

    fn run(&mut self, until: Time) -> Result<(), String> {
        while self.now < until {
            self.talk();
            let pins = self.look();
            if pins != self.pins {
                self.pins = pins;
                break;
            }
            let events = self.ports.iter().flat_map(|(sender, hearer)| [sender.next(), hearer.next()]).flatten();
            let until = events.fold(until, Time::min);
            let (before, rate) = both!(&self.chip, e => (e.cycles(), u64::from(e.sys_clk_hz().max(1))));
            let clocks = (u128::from(until - self.now) * u128::from(rate)).div_ceil(u128::from(SECOND)) as u64;
            let after = match &mut self.chip {
                Chip::A(e) => e.step_to(before + clocks).map_err(|error| error.to_string())?,
                Chip::B(e) => e.step_to(before + clocks).map_err(|error| error.to_string())?,
            };
            // A watchdog that bites sets the clock back.
            let passed = after.checked_sub(before).unwrap_or(QUANTUM.into()).max(1);
            let time = u128::from(passed) * u128::from(SECOND) + u128::from(self.rest);
            self.now += (time / u128::from(rate)) as u64;
            self.rest = (time % u128::from(rate)) as u64;
        }
        self.talk();
        self.pins = self.look();
        Ok(())
    }

    fn pins(&self) -> Pins {
        self.pins
    }

    fn set_inputs(&mut self, at: Time, mask: u64, level: u64) {
        self.inputs = (mask, level);
        both!(&mut self.chip, e => e.gpio_wire(mask, level));
        for port in 0..2 {
            // A wire that nothing holds is at rest.
            let hears = both!(&self.chip, e => e.uart_pins(port)).1 & mask;
            if hears == 0 {
                continue;
            }
            let Some(bit) = self.bit(port) else { continue };
            let frame = both!(&mut self.chip, e => e.uart_frame(port));
            self.ports[port].1.level(level & hears == hears, at, frame, bit);
        }
    }

    fn wire(&mut self, pins: u64) {
        self.wired = pins;
    }

    fn patience(&mut self) -> Time {
        let bits = (0..2).filter_map(|port| {
            let (sends, hears) = both!(&self.chip, e => e.uart_pins(port));
            if (sends | hears) & self.wired == 0 { None } else { self.bit(port) }
        });
        bits.min().map_or(Time::MAX, |bit| bit / 4)
    }

    fn said(&mut self) -> Vec<(u8, Vec<u8>)> {
        let heard = (0..2).map(|port| (port as u8, both!(&mut self.chip, e => e.uart_take_heard(port))));
        heard.filter(|(_, bytes)| !bytes.is_empty()).collect()
    }

    fn send(&mut self, bytes: &[u8]) {
        // The second port only when it is the one in use.
        let port = usize::from(both!(&mut self.chip, e => e.uart_baud(0) == 0 && e.uart_baud(1) != 0));
        both!(&mut self.chip, e => e.uart_arrive(port, bytes));
    }

    fn condition(&self) -> Condition {
        let (halted, pc, sp, exception) = match &self.chip {
            Chip::A(e) => {
                let core = e.core(0);
                (core.is_halted() && !core.is_wfi_waiting(), core.regs.pc(), core.regs.sp(), core.regs.ipsr())
            }
            Chip::B(e) => (e.core(0).is_halted(), e.core(0).regs.pc(), e.core(0).regs.sp(), e.core(0).regs.ipsr()),
        };
        let peek = |address: u32| both!(&self.chip, e => e.peek(address & !3));
        let is_breakpoint = |address: u32| (peek(address) >> (8 * (address & 2)) & 0xffff) as u16 >> 8 == BKPT;
        const PANIC: &str = "a breakpoint, as after a panic";
        // Where it was is on the stack.
        let from = peek(sp.wrapping_add(24));
        if exception == HARD_FAULT {
            // The RP2040 takes a breakpoint for a fault.
            let why = if is_breakpoint(from) { PANIC } else { "a hard fault" };
            return Condition::Stopped(format!("{why}, at {from:#010x}"));
        }
        if halted && (is_breakpoint(pc) || is_breakpoint(pc.wrapping_sub(2))) {
            return Condition::Stopped(format!("{PANIC}, at {pc:#010x}"));
        }
        match both!(&self.chip, e => e.is_asleep()) {
            true => Condition::Asleep,
            false => Condition::Running,
        }
    }
}

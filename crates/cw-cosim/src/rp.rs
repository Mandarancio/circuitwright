//! The RP2040 and the RP2350, by picoem.

use std::collections::BTreeMap;

use rp2350_emu::{I2cOrder, I2cReply, I2cServed, PinState, SpiPins, UsbPlug};

use crate::debug::{Arch, Inspect, Stops};
use crate::analog::Probe;
use crate::engine::{Bits, Condition, Engine, Pins, SECOND, Time};
use crate::image::Image;
use crate::serial::{Hearer, Sender};
use crate::talk::Talk;
use crate::usb::{Cable, Echo};
use crate::wires::{Heard, I2c, I2cDevice, Served, Spi, SpiDevice};

/// The clocks between two looks at the pins while a core is awake.
const QUANTUM: u32 = 64;
/// How far it may be ahead of an edge and still go on by a step to see it: so
/// one that comes at many a microsecond does not drive it away from the others.
const TO_SEE: Time = 20_000_000;
const FLASH: u32 = 0x1000_0000;
/// After as long without a word on SPI a transfer is over: 100 µs.
const PAUSE: Time = 100_000_000;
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

/// The number of the USB port, after those of the UARTs.
const USB: u8 = 2;
/// So much later than over USB a UART may say the same: 5 ms.
const UART_LATE: Time = SECOND / 200;

pub struct Rp {
    chip: Chip,
    now: Time,
    /// What is left of the last picosecond, in parts of the clock's rate.
    rest: u64,
    pins: Pins,
    inputs: (u64, u64),
    /// Whether these are newer than its last step.
    unseen: bool,
    /// Whether it is held in reset.
    held: bool,
    /// The pins with something on them.
    wired: u64,
    ports: [(Sender, Hearer); 2],
    i2c: [I2c; 2],
    spi: [Spi; 2],
    /// The same where the program is the device.
    i2c_devices: [I2cDevice; 2],
    spi_devices: [SpiDevice; 2],
    /// Whether an SPI is a device, and then whether it drives its output.
    is_device: [Option<bool>; 2],
    /// The pins that it has changed by answering.
    answered: Bits,
    /// What the device has taken and has no room for yet.
    pending: [Option<u8>; 2],
    /// The others have come as far as this, and it can look at a wire.
    waited: bool,
    /// What goes over I2C and SPI, and what is on its way there.
    talks: [Talk; 4],
    orders: [Option<I2cOrder>; 2],
    words: [u32; 2],
    /// When the last word on SPI was over, and what the program had on its
    /// pins then: by one of them it selects the device.
    swapped: Time,
    selects: u32,
    /// When the pins became what they are.
    since: Time,
    /// The voltage at each pin, and that of a full analog input.
    probes: BTreeMap<u8, Probe>,
    full: f64,
    /// The channel that is measured, since when.
    measures: Option<(Time, u32)>,
    /// The USB port, where a computer listens.
    cable: Cable,
    echo: Echo,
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
        both!(&mut chip, e => e.wire_buses());
        let mut new = Rp {
            chip,
            now: 0,
            rest: 0,
            pins: Pins::default(),
            inputs: (0, 0),
            unseen: false,
            held: false,
            wired: 0,
            ports: Default::default(),
            i2c: Default::default(),
            spi: Default::default(),
            i2c_devices: Default::default(),
            spi_devices: Default::default(),
            is_device: [None; 2],
            answered: 0,
            pending: [None; 2],
            waited: false,
            talks: Default::default(),
            orders: [None; 2],
            words: [0; 2],
            swapped: 0,
            selects: 0,
            since: 0,
            probes: BTreeMap::new(),
            full: 3.3,
            measures: None,
            cable: Cable::default(),
            echo: Echo::default(),
        };
        new.reset();
        new
    }

    /// The time of a bit on a serial port, if it is on.
    fn bit(&mut self, port: usize) -> Option<Time> {
        SECOND.checked_div(both!(&mut self.chip, e => e.uart_baud(port)))
    }

    /// The pins as they are seen from outside: the emulators have only the
    /// level at rest of a serial port, and nothing of the other buses.
    fn look(&self) -> Pins {
        let mut pins = both!(&self.chip, e => seen(e.pins()));
        let mut drive = |of: u64, high: bool| {
            let of = Bits::from(of);
            pins.driven |= of;
            pins.high = if high { pins.high | of } else { pins.high & !of };
            pins.up &= !of;
            pins.down &= !of;
        };
        for n in 0..2 {
            if self.ports[n].0.low {
                drive(both!(&self.chip, e => e.uart_pins(n)).0, false);
            }
            let (data, clock) = both!(&self.chip, e => e.i2c_pins(n));
            if self.i2c[n].data_low || self.i2c_devices[n].data_low {
                drive(data, false);
            }
            if self.i2c[n].clock_low || self.i2c_devices[n].clock_low {
                drive(clock, false);
            }
            let (spi, is) = (both!(&self.chip, e => e.spi_pins(n)), &self.spi[n]);
            if let Some(answers) = self.is_device[n] {
                if answers && self.spi_devices[n].is_selected() {
                    drive(spi.tx, self.spi_devices[n].out);
                }
            } else if spi != SpiPins::default() {
                drive(spi.clock, is.clock);
                drive(spi.tx, is.out);
                drive(spi.select, !is.selects);
            }
        }
        pins
    }

    /// Whether all of these pins are high.
    fn is_high(&self, of: u64) -> bool {
        let (mask, level) = self.inputs;
        let pulls = both!(&self.chip, e => e.pins()).pull_up;
        (mask & level | !mask & pulls) & of == of
    }

    /// Takes what the program has for its buses, from this time on.
    fn take(&mut self, now: Time) {
        if let Some(channel) = both!(&mut self.chip, e => e.adc_order()) {
            self.measures = Some((now, channel));
        }
        for n in 0..2 {
            let begun = both!(&mut self.chip, e => e.uart_take_begun(n));
            if !begun.is_empty() && both!(&self.chip, e => e.uart_pins(n)).0 & self.wired != 0 {
                let frame = both!(&mut self.chip, e => e.uart_frame(n));
                if let Some(bit) = self.bit(n) {
                    begun.iter().for_each(|byte| self.ports[n].0.send(*byte, frame, bit, now));
                }
            }
            if let Some(order) = both!(&mut self.chip, e => e.i2c_order(n)) {
                let hz = both!(&mut self.chip, e => e.i2c_hz(n));
                self.i2c[n].begin(order, hz, now);
                self.orders[n] = Some(order);
            }
            if self.is_device[n].is_none() && !self.spi[n].is_busy() && both!(&self.chip, e => e.spi_pins(n)) != SpiPins::default() {
                let frame = both!(&mut self.chip, e => e.spi_frame(n));
                match both!(&mut self.chip, e => e.spi_order(n)) {
                    Some(word) => {
                        self.spi[n].begin(word, frame, now);
                        self.words[n] = word;
                    }
                    None => self.spi[n].rest(frame),
                }
            }
        }
    }

    /// What happens next on the buses: when, whether it looks at a wire, and
    /// where.
    fn next(&self) -> Option<(Time, bool, Bus)> {
        let of = |n: usize| {
            let (sender, hearer) = &self.ports[n];
            [
                sender.next().map(|at| (at, false, Bus::Sends(n))),
                hearer.next().map(|at| (at, true, Bus::Hears(n))),
                self.i2c[n].next().map(|(at, looks)| (at, looks, Bus::I2c(n))),
                self.spi[n].next().map(|(at, looks)| (at, looks, Bus::Spi(n))),
            ]
        };
        let measures = self.measures.map(|(at, _)| (at, true, Bus::Adc));
        of(0).into_iter().chain(of(1)).flatten().chain(measures).min_by_key(|(at, _, _)| *at)
    }

    /// Does what is due on the buses. Says whether the others are to hear of
    /// it, or to come this far, before it goes on.
    fn talk(&mut self, until: Time) -> bool {
        self.serve();
        self.take(self.now);
        // The program selects a device on SPI by a pin of its own.
        let selects = both!(&self.chip, e => e.bus.sio.gpio_out);
        if std::mem::replace(&mut self.selects, selects) != selects {
            self.talks[2..].iter_mut().for_each(Talk::end);
        }
        if self.has_changed(self.now) {
            return true;
        }
        loop {
            let due = self.next().filter(|(at, _, _)| *at <= self.now.min(until));
            let Some((at, looks, bus)) = due else { return false };
            if looks && !std::mem::replace(&mut self.waited, true) {
                return true;
            }
            self.waited = false;
            match bus {
                Bus::Adc => {
                    if let Some((at, channel)) = self.measures.take() {
                        let sample = self.measure(channel, at);
                        both!(&mut self.chip, e => e.adc_done(sample));
                    }
                }
                Bus::Sends(n) => self.ports[n].0.pass(at),
                Bus::Hears(n) => {
                    if let Some(byte) = self.ports[n].1.pass(at) {
                        both!(&mut self.chip, e => e.uart_receive(n, byte));
                    }
                }
                Bus::I2c(n) => {
                    let (data, clock) = both!(&self.chip, e => e.i2c_pins(n));
                    let (data, clock) = (self.is_high(data), self.is_high(clock));
                    if let Some(reply) = self.i2c[n].step(data, clock) {
                        both!(&mut self.chip, e => e.i2c_done(n, reply));
                        self.tell(n, reply);
                        self.take(at);
                    }
                }
                Bus::Spi(n) => {
                    let input = both!(&self.chip, e => e.spi_pins(n)).rx;
                    let input = input != 0 && self.is_high(input);
                    if let Some(word) = self.spi[n].step(input) {
                        both!(&mut self.chip, e => e.spi_done(n, word));
                        let bits = both!(&mut self.chip, e => e.spi_frame(n)).bits;
                        self.talks[2 + n].swap(self.words[n], word, bits.into());
                        self.swapped = at;
                        self.take(at);
                    }
                }
            }
            if self.has_changed(at) {
                return true;
            }
        }
    }

    /// The buses on which the program is the device: what the wires tell it, and
    /// what it has for them by now.
    fn serve(&mut self) {
        for n in 0..2 {
            let Some(address) = both!(&mut self.chip, e => e.i2c_device(n)) else {
                if self.i2c_devices[n].is_in_use() {
                    self.i2c_devices[n].let_go();
                }
                continue;
            };
            let (data, clock) = both!(&self.chip, e => e.i2c_pins(n));
            if data & self.wired == 0 || clock & self.wired == 0 {
                continue;
            }
            let (data, clock) = (self.is_high(data), self.is_high(clock));
            let (device, talk) = (&mut self.i2c_devices[n], &mut self.talks[n]);
            let heard = device.level(data, clock);
            let mut served = |what: I2cServed| both!(&mut self.chip, e => e.i2c_serve(n, what));
            match heard {
                Some(Heard::Start) => {
                    talk.end();
                    served(I2cServed::Start);
                }
                Some(Heard::Address { address: called, read }) => {
                    device.acknowledge(called == address);
                    if called == address {
                        talk.begin(address, read);
                        served(I2cServed::Called { read });
                    }
                }
                Some(Heard::Byte(byte)) => {
                    talk.byte(byte);
                    device.acknowledge(true);
                    self.pending[n] = Some(byte);
                }
                Some(Heard::Refused) => served(I2cServed::Ended),
                Some(Heard::Stop) => {
                    talk.end();
                    served(I2cServed::Stop);
                }
                Some(Heard::Waits) | None => {}
            }
            if !device.waits {
                continue;
            }
            if device.sends() {
                if let Some(byte) = both!(&mut self.chip, e => e.i2c_byte_to_serve(n)) {
                    talk.byte(byte);
                    device.go(byte);
                }
            } else {
                self.pending[n] = self.pending[n].filter(|byte| !both!(&mut self.chip, e => e.i2c_served_byte(n, *byte)));
                if self.pending[n].is_none() {
                    device.go(0);
                }
            }
        }
        for n in 0..2 {
            self.is_device[n] = both!(&mut self.chip, e => e.spi_device(n));
            if self.is_device[n].is_none() {
                continue;
            }
            let (pins, frame, next) = both!(&mut self.chip, e => (e.spi_pins(n), e.spi_frame(n), e.spi_word_to_serve(n)));
            let selected = pins.select != 0 && self.inputs.0 & pins.select != 0 && !self.is_high(pins.select);
            let (clock, input) = (self.is_high(pins.clock), pins.rx != 0 && self.is_high(pins.rx));
            let was_selected = self.spi_devices[n].is_selected();
            self.spi_devices[n].once = true;
            match self.spi_devices[n].level(selected, clock, input, frame, next) {
                Served::Nothing => {}
                Served::Begins => {
                    self.words[n] = next;
                    both!(&mut self.chip, e => e.spi_serve(n));
                }
                Served::Word(word) => {
                    both!(&mut self.chip, e => e.spi_done(n, word));
                    self.talks[2 + n].swap(word, self.words[n], frame.bits.into());
                    self.swapped = self.now;
                }
            }
            if was_selected && !selected {
                self.talks[2 + n].end();
            }
        }
    }

    /// What the converter makes of a channel: 12 bits.
    fn measure(&self, channel: u32, at: Time) -> u16 {
        // The larger package of the RP2350 has its inputs elsewhere, and more.
        let (first, inputs) = if self.wired >> 30 != 0 { (40, 8) } else { (26, 4) };
        let volts = match self.probes.get(&(first + channel as u8)) {
            // The chip's own temperature, 27 °C.
            _ if channel == inputs => 0.706,
            Some(probe) if channel < inputs => probe.at(at),
            _ => 0.0,
        };
        (volts / self.full * 4096.0).clamp(0.0, 4095.0) as u16
    }

    /// Notes how an order for I2C went.
    fn tell(&mut self, n: usize, reply: I2cReply) {
        let (talk, Some(order)) = (&mut self.talks[n], self.orders[n].take()) else { return };
        if let Some(address) = order.start {
            talk.begin(address, order.read);
        }
        match reply {
            I2cReply::Taken => talk.byte(order.byte),
            I2cReply::Byte(byte) => talk.byte(byte),
            I2cReply::Nobody => talk.add("no answer"),
            I2cReply::Refused => {
                talk.byte(order.byte);
                talk.add("refused");
            }
            I2cReply::Lost => talk.add("the data line stays low"),
        }
        if order.stop || !matches!(reply, I2cReply::Taken | I2cReply::Byte(_)) {
            talk.end();
        }
    }

    /// Lets the emulator go on to a time, or by its smallest step.
    fn step(&mut self, until: Time) -> Result<(), String> {
        self.unseen = false;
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
        Ok(())
    }

    fn has_changed(&mut self, at: Time) -> bool {
        let pins = self.look();
        let changed = pins != self.pins;
        if changed {
            (self.pins, self.since) = (pins, at);
        }
        changed
    }
}

/// Something on a bus: sending or hearing at a serial port, or a step of a
/// controller.
#[derive(Clone, Copy)]
enum Bus {
    Sends(usize),
    Hears(usize),
    I2c(usize),
    Spi(usize),
    /// The analog converter looks at its input.
    Adc,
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
    let [driven, high, up, down] = [pins.driven, pins.high, pins.pull_up, pins.pull_down].map(Bits::from);
    Pins { driven, high, up, down }
}

impl Inspect for Rp {
    fn arch(&self) -> Arch {
        Arch::CortexM { floats: matches!(self.chip, Chip::A(_)) }
    }

    fn cores(&self) -> usize {
        2
    }

    fn registers(&mut self, core: usize) -> Result<Vec<u8>, String> {
        let mut all: Vec<u8> = both!(&self.chip, e => {
            let regs = &e.core(core).regs;
            let stacks = if regs.active_sp_is_psp() { [regs.msp, regs.r[13]] } else { [regs.r[13], regs.psp] };
            regs.r.iter().chain([&regs.xpsr]).chain(&stacks).flat_map(|word| word.to_le_bytes()).collect()
        });
        if let Chip::A(e) = &self.chip {
            let regs = &e.core(core).regs;
            all.extend(regs.s.iter().flat_map(|float| float.to_bits().to_le_bytes()));
            all.extend(regs.fpscr.to_le_bytes());
        }
        Ok(all)
    }

    fn set_registers(&mut self, core: usize, all: &[u8]) -> Result<(), String> {
        let words: Vec<u32> = all.as_chunks::<4>().0.iter().map(|bytes| u32::from_le_bytes(*bytes)).collect();
        if words.len() != self.arch().registers().iter().sum::<usize>() / 4 {
            return Err("these are not all registers".into());
        }
        both!(&mut self.chip, e => {
            let regs = &mut e.core_mut(core).regs;
            regs.r.copy_from_slice(&words[..16]);
            regs.r[15] &= !1;
            (regs.xpsr, regs.msp, regs.psp) = (words[16], words[17], words[18]);
            regs.sync_sp_to_banked();
        });
        if let Chip::A(e) = &mut self.chip {
            let regs = &mut e.core_mut(core).regs;
            regs.s.iter_mut().zip(&words[19..]).for_each(|(float, bits)| *float = f32::from_bits(*bits));
            regs.fpscr = words[51];
        }
        Ok(())
    }

    fn read(&mut self, at: u32, length: usize) -> Result<Vec<u8>, String> {
        let byte = |at: u32| both!(&self.chip, e => e.peek(at & !3)).to_le_bytes()[(at & 3) as usize];
        Ok((0..length as u32).map_while(|n| at.checked_add(n)).map(byte).collect())
    }

    fn write(&mut self, at: u32, bytes: &[u8]) -> Result<(), String> {
        for (at, byte) in (at..).zip(bytes) {
            let mut word = both!(&self.chip, e => e.peek(at & !3)).to_le_bytes();
            word[(at & 3) as usize] = *byte;
            both!(&mut self.chip, e => e.poke(at & !3, u32::from_le_bytes(word)));
        }
        Ok(())
    }

    fn stops(&mut self, stops: &Stops) -> Result<(), String> {
        let mut frozen = [false; 2];
        if let Some(core) = stops.step.filter(|_| stops.alone) {
            // One that waits is woken by time, which needs the other to go on.
            let waits = match &self.chip {
                Chip::A(e) => e.core(core).is_wfe_waiting() || e.core(core).is_wfi_waiting(),
                Chip::B(e) => e.bus.wfe_waiting[core],
            };
            frozen[1 - core] = !waits;
        }
        both!(&mut self.chip, e => {
            (e.stops.at, e.stops.step, e.stops.frozen, e.stops.hit) = (stops.at.clone(), stops.step, frozen, None);
        });
        Ok(())
    }

    fn hit(&self) -> Option<usize> {
        both!(&self.chip, e => e.stops.hit)
    }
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
        *self.cable.port() = Default::default();
        self.echo = Echo::default();
        let computer = Box::new(self.cable.computer());
        both!(&mut self.chip, e => e.plug_usb(Some(UsbPlug::Host(computer))));
        (self.ports, self.i2c, self.spi) = Default::default();
        (self.i2c_devices, self.spi_devices, self.is_device, self.pending) = Default::default();
        self.waited = false;
        self.measures = None;
        self.talks.iter_mut().for_each(Talk::end);
        self.orders = [None; 2];
        (self.pins, self.since) = (self.look(), self.now);
    }

    fn skip(&mut self, until: Time) {
        (self.held, self.unseen) = (true, false);
        self.now = self.now.max(until);
    }

    fn run(&mut self, until: Time) -> Result<(), String> {
        self.held = false;
        loop {
            if self.talk(until) {
                return Ok(());
            }
            if self.now >= until {
                return Ok(());
            }
            self.step(self.next().map_or(until, |(at, _, _)| at.min(until)))?;
            if self.hit().is_some() {
                return Ok(());
            }
        }
    }

    fn passed(&mut self) -> String {
        if self.now > self.swapped + PAUSE {
            self.talks[2..].iter_mut().for_each(Talk::end);
        }
        self.talks.iter_mut().map(Talk::take).collect()
    }

    fn answered(&mut self) -> Bits {
        std::mem::take(&mut self.answered)
    }

    fn reached(&self) -> Time {
        self.next().map_or(self.now, |(at, _, _)| at.min(self.now))
    }

    fn since(&self) -> Time {
        self.since
    }

    fn pins(&self) -> Pins {
        self.pins
    }

    fn set_inputs(&mut self, at: Time, mask: Bits, level: Bits) {
        // Theirs are fewer than 64.
        let (mask, level) = (mask as u64, level as u64);
        // Of a pulse whose edges come one right after the other it is to see
        // both. An error shows again when it goes on.
        let theirs = ((mask ^ self.inputs.0) | (level ^ self.inputs.1)) & !(self.pins.driven as u64);
        if theirs != 0 && !self.held && std::mem::replace(&mut self.unseen, true) && self.now < at + TO_SEE {
            let _ = self.step(self.now + 1);
            self.unseen = true;
        }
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
        // As a device it answers at this time, and not when its clock is.
        let devices = [0, 1].map(|n| both!(&mut self.chip, e => (e.i2c_device(n).is_some(), e.spi_device(n).is_some())));
        let mut mine = 0;
        for (n, (i2c, spi)) in devices.into_iter().enumerate() {
            let (data, clock) = both!(&self.chip, e => e.i2c_pins(n));
            mine |= if i2c { data | clock } else { 0 } | if spi { both!(&self.chip, e => e.spi_pins(n)).tx } else { 0 };
        }
        if mine & self.wired != 0 && !self.held {
            self.serve();
            let pins = self.pins.with(mine.into(), self.look());
            if pins != self.pins {
                self.pins = pins;
                self.answered |= Bits::from(mine);
            }
        }
    }

    fn probe(&mut self, gpio: u8, probe: Probe, full: f64) {
        self.probes.insert(gpio, probe);
        self.full = full;
    }

    fn wire(&mut self, pins: Bits) {
        self.wired = pins as u64;
    }

    fn said(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut heard: Vec<(u8, Vec<u8>)> =
            (0..2).map(|port| (port as u8, both!(&mut self.chip, e => e.uart_take_heard(port)))).collect();
        heard.iter().for_each(|(_, bytes)| self.echo.uart(bytes));
        let usb = std::mem::take(&mut self.cable.port().heard);
        heard.push((USB, self.echo.usb(&usb, self.now, UART_LATE)));
        heard.retain(|(_, bytes)| !bytes.is_empty());
        heard
    }

    fn send(&mut self, bytes: &[u8]) {
        let bauds = both!(&mut self.chip, e => [e.uart_baud(0), e.uart_baud(1)]);
        let mut usb = self.cable.port();
        if usb.is_open || bauds == [0, 0] {
            usb.sends.extend(bytes);
            return;
        }
        drop(usb);
        // The second port only when it is the one in use.
        let port = usize::from(bauds[0] == 0);
        both!(&mut self.chip, e => e.uart_arrive(port, bytes));
    }

    fn inspect(&mut self) -> Option<&mut dyn Inspect> {
        Some(self)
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

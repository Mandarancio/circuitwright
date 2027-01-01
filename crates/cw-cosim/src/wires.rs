//! The controllers of I2C and SPI as levels on their wires. The emulators know
//! only bytes; here each becomes the steps that the wires take, one after the
//! other, and what is read is what the wire has at that moment.

use std::collections::VecDeque;

use rp2350_emu::{I2cOrder, I2cReply, SpiFrame};

use crate::engine::{SECOND, Time};

/// What a controller does at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Data(bool),
    Clock(bool),
    /// Waits for as long as a device holds the clock low.
    Rise,
    /// Takes a bit.
    Take,
    /// Looks whether its own high is there: if not, the bus is another's.
    Check,
    /// Looks for the acknowledge, after an address or a byte.
    Acknowledge { address: bool },
    /// The same for a controller that goes on by itself: its program decides.
    Hear,
    Done,
}

/// What a controller does whose program goes byte by byte, as an AVR's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Part {
    Start,
    /// An address is a byte too.
    Send(u8),
    Read { acknowledge: bool },
    /// The eight bits of that alone, and then the ninth, for a program that
    /// reads on or not only as it has the byte.
    Listen,
    Answer { acknowledge: bool },
    Stop,
}

/// A controller of I2C.
#[derive(Default)]
pub(crate) struct I2c {
    steps: VecDeque<(Time, Step)>,
    /// When the step before was.
    at: Time,
    quarter: Time,
    read: bool,
    bits: u8,
    refused: Option<I2cReply>,
    /// The wires that it holds low.
    pub data_low: bool,
    pub clock_low: bool,
}

impl I2c {
    pub fn begin(&mut self, order: I2cOrder, hz: u64, now: Time) {
        let quarter = SECOND / hz.max(1) / 4;
        (self.at, self.quarter, self.read, self.refused) = (self.at.max(now), quarter, order.read, None);
        if let Some(address) = order.start {
            self.start();
            self.send(address << 1 | u8::from(order.read));
            self.add(&[(1, Step::Data(true)), (1, Step::Clock(true)), (0, Step::Rise)]);
            self.add(&[(1, Step::Acknowledge { address: true }), (1, Step::Clock(false))]);
        }
        if order.read {
            self.take(order.more);
        } else {
            self.send(order.byte);
            self.add(&[(1, Step::Data(true)), (1, Step::Clock(true)), (0, Step::Rise)]);
            self.add(&[(1, Step::Acknowledge { address: false }), (1, Step::Clock(false))]);
        }
        if order.stop {
            self.stop();
        }
        self.add(&[(0, Step::Done)]);
    }

    /// Does one part of a transfer, and keeps the clock low after it unless
    /// that was the stop. The reply tells the byte, or whether what was sent is
    /// taken.
    pub fn part(&mut self, part: Part, hz: u64, now: Time) {
        let quarter = SECOND / hz.max(1) / 4;
        (self.at, self.quarter, self.refused) = (self.at.max(now), quarter, None);
        self.read = matches!(part, Part::Read { .. } | Part::Listen);
        match part {
            Part::Start => self.start(),
            Part::Send(byte) => {
                self.send(byte);
                self.add(&[(1, Step::Data(true)), (1, Step::Clock(true)), (0, Step::Rise), (1, Step::Hear), (1, Step::Clock(false))]);
            }
            Part::Read { acknowledge } => self.take(acknowledge),
            Part::Listen => self.listen(),
            Part::Answer { acknowledge } => self.answer(acknowledge),
            Part::Stop => self.stop(),
        }
        self.add(&[(0, Step::Done)]);
    }

    /// The program decides only now whether the byte that is being read is
    /// acknowledged.
    pub fn acknowledge(&mut self, yes: bool) {
        // After the last bit there is one step more on the data line.
        if self.read && let Some((_, Step::Data(high))) = self.steps.iter_mut().rev().find(|(_, step)| matches!(step, Step::Data(_))) {
            *high = !yes;
        }
    }

    /// When all that it has to do is done, if nobody holds the clock.
    pub fn end(&self) -> Option<Time> {
        (!self.steps.is_empty()).then(|| self.at + self.steps.iter().map(|(after, _)| after).sum::<Time>())
    }

    /// From the middle of a transfer it is a repeated start.
    fn start(&mut self) {
        self.add(&[(1, Step::Data(true)), (1, Step::Clock(true)), (0, Step::Rise), (1, Step::Data(false)), (1, Step::Clock(false))]);
    }

    fn take(&mut self, acknowledge: bool) {
        self.listen();
        self.answer(acknowledge);
    }

    fn listen(&mut self) {
        self.add(&[(1, Step::Data(true))]);
        for bit in 0..8 {
            self.add(&[(u8::from(bit > 0), Step::Clock(true)), (0, Step::Rise), (1, Step::Take), (1, Step::Clock(false))]);
            self.add(if bit < 7 { &[(1, Step::Data(true))] } else { &[] });
        }
    }

    fn answer(&mut self, acknowledge: bool) {
        self.add(&[(1, Step::Data(!acknowledge)), (1, Step::Clock(true)), (0, Step::Rise), (2, Step::Clock(false))]);
    }

    fn add(&mut self, steps: &[(u8, Step)]) {
        self.steps.extend(steps.iter().map(|(quarters, step)| (self.quarter * Time::from(*quarters), *step)));
    }

    fn send(&mut self, byte: u8) {
        for bit in (0..8).rev() {
            let high = byte >> bit & 1 == 1;
            self.add(&[(1, Step::Data(high)), (1, Step::Clock(true)), (0, Step::Rise)]);
            self.add(if high { &[(1, Step::Check), (1, Step::Clock(false))] } else { &[(2, Step::Clock(false))] });
        }
    }

    fn stop(&mut self) {
        self.add(&[(1, Step::Data(false)), (1, Step::Clock(true)), (0, Step::Rise), (1, Step::Data(true)), (1, Step::Data(true))]);
    }

    /// When it does something next, and whether it looks at a wire then.
    pub fn next(&self) -> Option<(Time, bool)> {
        let (after, step) = self.steps.front()?;
        Some((self.at + after, matches!(step, Step::Rise | Step::Take | Step::Check | Step::Hear | Step::Acknowledge { .. })))
    }

    /// Does it. The wires have these levels now.
    pub fn step(&mut self, data: bool, clock: bool) -> Option<I2cReply> {
        let (after, step) = self.steps.pop_front()?;
        self.at += after;
        match step {
            Step::Data(high) => self.data_low = !high,
            Step::Clock(high) => self.clock_low = !high,
            Step::Rise if !clock => self.steps.push_front((self.quarter.max(1), Step::Rise)),
            Step::Rise => {}
            Step::Take => self.bits = self.bits << 1 | u8::from(data),
            Step::Check if !data => {
                self.steps.clear();
                (self.data_low, self.clock_low) = (false, false);
                return Some(I2cReply::Lost);
            }
            Step::Check => {}
            Step::Acknowledge { address } if data => {
                self.refused = Some(if address { I2cReply::Nobody } else { I2cReply::Refused });
                self.steps.clear();
                self.add(&[(1, Step::Clock(false))]);
                self.stop();
                self.add(&[(0, Step::Done)]);
            }
            Step::Hear if data => self.refused = Some(I2cReply::Refused),
            Step::Acknowledge { .. } | Step::Hear => {}
            Step::Done => {
                let good = if self.read { I2cReply::Byte(self.bits) } else { I2cReply::Taken };
                return Some(self.refused.take().unwrap_or(good));
            }
        }
        None
    }
}

/// A controller of SPI.
#[derive(Default)]
pub(crate) struct Spi {
    /// The word that goes out, and that which comes in.
    word: Option<(u32, u32)>,
    frame: Option<SpiFrame>,
    /// Which half of which bit comes next.
    half: u32,
    start: Time,
    free: Time,
    pub clock: bool,
    pub out: bool,
    pub selects: bool,
}

impl Spi {
    pub fn is_busy(&self) -> bool {
        self.word.is_some()
    }

    pub fn begin(&mut self, word: u32, frame: SpiFrame, now: Time) {
        (self.word, self.frame) = (Some((word, 0)), Some(frame));
        (self.half, self.start) = (0, self.free.max(now));
        self.selects = true;
    }

    /// There is nothing to send.
    pub fn rest(&mut self, frame: SpiFrame) {
        (self.clock, self.selects) = (frame.rests_high, false);
    }

    /// When the word is through.
    pub fn end(&self) -> Option<Time> {
        let frame = self.frame.filter(|_| self.word.is_some())?;
        Some(self.start + (u128::from(frame.bits) * u128::from(SECOND) / u128::from(frame.hz.max(1))) as Time)
    }

    fn time(&self) -> Time {
        let hz = self.frame.map_or(1, |frame| frame.hz).max(1);
        self.start + (u128::from(self.half / 2) * u128::from(SECOND) / u128::from(2 * hz)) as Time
    }

    /// When it does something next, and whether it looks at a wire then.
    pub fn next(&self) -> Option<(Time, bool)> {
        // An even step puts the bit and the clock on the wires, or takes a
        // bit just before the edge that the odd one makes.
        let frame = self.frame.filter(|_| self.word.is_some())?;
        let is_end = self.half == u32::from(frame.bits) * 4;
        Some((self.time(), !is_end && self.half % 4 == 2))
    }

    /// Does it. Gives the word that has come in at the end.
    pub fn step(&mut self, input: bool) -> Option<u32> {
        let (frame, (word, taken)) = (self.frame?, self.word?);
        let bits = u32::from(frame.bits);
        let (bit, part) = (self.half / 4, self.half % 4);
        if self.half == bits * 4 {
            self.free = self.time();
            self.word = None;
            self.clock = frame.rests_high;
            // It lets go between words, unless they are taken at the second
            // edge.
            self.selects = frame.second_edge;
            return Some(taken);
        }
        match part {
            0 => {
                self.out = word >> (bits - 1 - bit) & 1 == 1;
                self.clock = frame.rests_high != frame.second_edge;
            }
            2 => self.word = Some((word, taken << 1 | u32::from(input))),
            3 => self.clock = frame.rests_high == frame.second_edge,
            _ => {}
        }
        // Between the two halves there is only the edge.
        self.half += if part == 0 { 2 } else { 1 };
        None
    }
}

/// What a device on I2C hears of the controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Heard {
    /// A start, or a repeated one. What follows it is an address.
    Start,
    /// An address, 7 bits, or later a byte: does it [`I2cDevice::acknowledge`]?
    Address { address: u8, read: bool },
    Byte(u8),
    /// The clock is held until the device lets it [`I2cDevice::go`], in a read
    /// with the next byte.
    Waits,
    /// The controller does not want another byte.
    Refused,
    Stop,
}

/// An I2C that is the device: it hears the wires and holds them low.
#[derive(Debug, Default)]
pub(crate) struct I2cDevice {
    /// The levels as they were.
    data: bool,
    clock: bool,
    /// Whether it takes part in the transfer.
    joins: bool,
    /// The first byte after a start is an address.
    is_address: bool,
    read: bool,
    /// How many edges of the clock this byte has had, and its bits.
    rises: u8,
    bits: u8,
    acknowledges: bool,
    /// What it sends.
    byte: u8,
    pub waits: bool,
    pub data_low: bool,
    pub clock_low: bool,
}

impl I2cDevice {
    /// The wires have these levels now.
    pub fn level(&mut self, data: bool, clock: bool) -> Option<Heard> {
        let (was_data, was_clock) = (std::mem::replace(&mut self.data, data), std::mem::replace(&mut self.clock, clock));
        match (was_clock, clock) {
            (true, true) if was_data && !data => {
                self.let_go();
                (self.joins, self.is_address) = (true, true);
                Some(Heard::Start)
            }
            (true, true) if !was_data && data => {
                self.let_go();
                Some(Heard::Stop)
            }
            (false, true) if self.joins => self.rise(data),
            (true, false) if self.joins => self.fall(),
            _ => None,
        }
    }

    fn rise(&mut self, data: bool) -> Option<Heard> {
        self.rises += 1;
        if self.rises <= 8 {
            self.bits = self.bits << 1 | u8::from(data);
        } else if self.sends() && data {
            // The ninth is the controller's word on what it has read.
            self.let_go();
            return Some(Heard::Refused);
        }
        None
    }

    fn fall(&mut self) -> Option<Heard> {
        match self.rises {
            0 => None,
            8 if self.sends() => {
                self.data_low = false;
                None
            }
            8 => Some(match self.is_address {
                true => Heard::Address { address: self.bits >> 1, read: self.bits & 1 == 1 },
                false => Heard::Byte(self.bits),
            }),
            9 if !self.sends() && !self.acknowledges => {
                self.let_go();
                None
            }
            9 => {
                if self.is_address {
                    (self.is_address, self.read) = (false, self.bits & 1 == 1);
                }
                (self.rises, self.bits) = (0, 0);
                (self.data_low, self.clock_low, self.waits) = (false, true, true);
                Some(Heard::Waits)
            }
            _ => {
                if self.sends() {
                    self.data_low = self.byte >> (7 - self.rises) & 1 == 0;
                }
                None
            }
        }
    }

    /// Whether the byte on the wires is its own.
    pub fn sends(&self) -> bool {
        self.read && !self.is_address
    }

    /// It answers to the address, or takes the byte.
    pub fn acknowledge(&mut self, yes: bool) {
        (self.acknowledges, self.data_low) = (yes, yes);
    }

    /// Lets the clock go on, in a read with this byte.
    pub fn go(&mut self, byte: u8) {
        (self.waits, self.clock_low, self.byte) = (false, false, byte);
        self.data_low = self.sends() && byte & 0x80 == 0;
    }

    pub fn is_in_use(&self) -> bool {
        self.joins || self.data_low || self.clock_low
    }

    /// It takes no part until the next start.
    pub fn let_go(&mut self) {
        *self = I2cDevice { data: self.data, clock: self.clock, ..Default::default() };
    }
}

/// An SPI that is the device.
#[derive(Debug, Default)]
pub(crate) struct SpiDevice {
    selected: bool,
    clock: bool,
    /// The word on its way out, and how much of that which comes in is there.
    word: Option<u32>,
    taken: u32,
    bits: u8,
    /// It takes one word for each time that it is selected, where bits are
    /// taken at the first edge: so is the PL022 of the RP2040 and RP2350.
    pub once: bool,
    is_over: bool,
    /// What its output has, while it is selected.
    pub out: bool,
}

/// What came of a level at the pins of an SPI that is the device.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Served {
    Nothing,
    /// The word that was `next` is on its way.
    Begins,
    /// It is through, and this one has come in.
    Word(u32),
}

impl SpiDevice {
    pub fn is_selected(&self) -> bool {
        self.selected
    }

    /// The wires have these levels now. `next` is the word to send next.
    pub fn level(&mut self, selected: bool, clock: bool, input: bool, frame: SpiFrame, next: u32) -> Served {
        let was_clock = std::mem::replace(&mut self.clock, clock);
        if !std::mem::replace(&mut self.selected, selected) && selected {
            (self.word, self.taken, self.bits, self.is_over) = (None, 0, 0, false);
        }
        let top = |word: u32, bit: u8| word >> (frame.bits - 1 - bit) & 1 == 1;
        if !selected {
            return Served::Nothing;
        }
        // The first bit is out before the clock moves, if that takes it then.
        if self.bits == 0 && self.word.is_none() && !frame.second_edge && clock == frame.rests_high {
            self.out = top(next, 0);
        }
        if was_clock == clock || (self.once && self.is_over && !frame.second_edge) {
            return Served::Nothing;
        }
        let is_first = clock != frame.rests_high;
        if is_first == frame.second_edge {
            // The edge at which the next bit goes out.
            if self.bits == 0 {
                if !frame.second_edge {
                    return Served::Nothing;
                }
                self.word = Some(next);
            }
            if let Some(word) = self.word.filter(|_| self.bits < frame.bits) {
                self.out = top(word, self.bits);
            }
            return if self.bits == 0 { Served::Begins } else { Served::Nothing };
        }
        let begins = self.word.is_none();
        self.word.get_or_insert(next);
        self.taken = self.taken << 1 | u32::from(input);
        self.bits += 1;
        if self.bits < frame.bits {
            return if begins { Served::Begins } else { Served::Nothing };
        }
        let taken = std::mem::take(&mut self.taken);
        (self.word, self.bits, self.is_over) = (None, 0, true);
        Served::Word(taken)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels of clock and data after each step until it is done.
    fn play(i2c: &mut I2c, data: impl Fn(usize) -> bool) -> (Vec<(Time, bool, bool)>, I2cReply) {
        let (mut seen, mut looks) = (Vec::new(), 0);
        loop {
            let (at, _) = i2c.next().unwrap();
            let is_look = matches!(i2c.steps[0].1, Step::Take | Step::Acknowledge { .. });
            let wire = if i2c.steps[0].1 == Step::Check { true } else { data(looks) };
            let reply = i2c.step(wire, !i2c.clock_low);
            looks += usize::from(is_look);
            let now = (at, !i2c.clock_low, !i2c.data_low);
            if seen.last().is_none_or(|(_, clock, data)| (*clock, *data) != (now.1, now.2)) {
                seen.push(now);
            }
            if let Some(reply) = reply {
                return (seen, reply);
            }
        }
    }

    /// The bits at each rise of the clock.
    fn bits(seen: &[(Time, bool, bool)]) -> String {
        let rises = seen.windows(2).filter(|pair| !pair[0].1 && pair[1].1);
        rises.map(|pair| if pair[1].2 { '1' } else { '0' }).collect()
    }

    #[test]
    fn an_address_and_a_byte_on_the_wires() {
        let mut i2c = I2c::default();
        let order = I2cOrder { start: Some(0x48), read: false, byte: 0xA5, stop: true, more: false };
        i2c.begin(order, 100_000, 0);
        let (seen, reply) = play(&mut i2c, |_| false);
        assert_eq!(reply, I2cReply::Taken);
        // The ninth bit of each is the device's, the last is the stop.
        assert_eq!(bits(&seen), "100100001101001011" .to_owned() + "0");
        let rises: Vec<Time> = seen.windows(2).filter(|pair| !pair[0].1 && pair[1].1).map(|pair| pair[1].0).collect();
        assert_eq!(rises[1] - rises[0], SECOND / 100_000);
        // Nobody there: it stops after the address.
        i2c.begin(order, 100_000, 0);
        let (seen, reply) = play(&mut i2c, |_| true);
        assert_eq!((bits(&seen).len(), reply), (10, I2cReply::Nobody));
        assert!(!i2c.data_low && !i2c.clock_low);
        i2c.begin(order, 100_000, 0);
        assert_eq!(play(&mut i2c, |look| look == 1).1, I2cReply::Refused);
    }

    /// As `an_address_and_a_byte_on_the_wires`, by parts.
    #[test]
    fn a_transfer_by_its_parts() {
        let mut i2c = I2c::default();
        let (mut all, mut replies) = (String::new(), Vec::new());
        for (part, level) in [(Part::Start, false), (Part::Send(0x90), false), (Part::Send(0xA5), true), (Part::Stop, false)] {
            i2c.part(part, 100_000, 0);
            let end = i2c.end().unwrap();
            let (seen, reply) = play(&mut i2c, |_| level);
            assert_eq!(i2c.at, end);
            assert_eq!(i2c.clock_low, part != Part::Stop, "{part:?}");
            // The clock has been low since the part before.
            let first = if all.is_empty() { None } else { Some((0, false, true)) };
            all += &bits(&first.into_iter().chain(seen).collect::<Vec<_>>());
            replies.push(reply);
        }
        assert_eq!(all, "100100001101001011".to_owned() + "0");
        assert_eq!(replies, [I2cReply::Taken, I2cReply::Taken, I2cReply::Refused, I2cReply::Taken]);
        assert!(!i2c.data_low && !i2c.clock_low);
    }

    #[test]
    fn an_acknowledge_is_decided_late() {
        for (first, late) in [(true, false), (false, true)] {
            let mut i2c = I2c::default();
            i2c.part(Part::Read { acknowledge: first }, 100_000, 0);
            (0..20).for_each(|_| assert_eq!(i2c.step(true, true), None));
            i2c.acknowledge(late);
            let (seen, reply) = play(&mut i2c, |_| true);
            assert_eq!((reply, bits(&seen).ends_with('1')), (I2cReply::Byte(0xff), !late));
        }
    }

    #[test]
    fn a_line_that_stays_low_loses_the_bus() {
        let mut i2c = I2c::default();
        i2c.begin(I2cOrder { start: Some(0x48), read: false, byte: 0, stop: true, more: false }, 100_000, 0);
        let reply = loop {
            if let Some(reply) = i2c.step(false, !i2c.clock_low) {
                break reply;
            }
        };
        assert_eq!(reply, I2cReply::Lost);
        assert!(!i2c.data_low && !i2c.clock_low && i2c.next().is_none());
    }

    #[test]
    fn a_byte_that_is_read() {
        let mut i2c = I2c::default();
        i2c.begin(I2cOrder { start: Some(0x48), read: true, byte: 0, stop: false, more: true }, 400_000, 0);
        // After the address and its acknowledge 0x35 comes.
        let (seen, reply) = play(&mut i2c, |look| (1..=8).contains(&look) && 0x35 >> (8 - look) & 1 == 1);
        assert_eq!(reply, I2cReply::Byte(0x35));
        assert!(bits(&seen).ends_with('0'), "it wants more: {}", bits(&seen));
        assert!(i2c.clock_low, "and keeps the bus");
        i2c.begin(I2cOrder { start: None, read: true, byte: 0, stop: true, more: false }, 400_000, 0);
        let (seen, _) = play(&mut i2c, |_| true);
        assert_eq!(bits(&seen).chars().rev().nth(1), Some('1'), "the last is not acknowledged");
    }

    #[test]
    fn words_go_out_and_come_in() {
        for (rests_high, second_edge) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut spi = Spi::default();
            let frame = SpiFrame { bits: 8, rests_high, second_edge, hz: 1_000_000 };
            spi.rest(frame);
            spi.begin(0xC5, frame, 0);
            // What it reads is what it sends. The device takes a bit at one
            // edge of the clock.
            let (mut heard, mut end, mut clocks) = (0u32, 0, 0);
            let word = loop {
                let before = spi.clock;
                (end, _) = spi.next().unwrap_or((end, false));
                let word = spi.step(spi.out);
                if before != spi.clock {
                    clocks += 1;
                    if spi.clock == (rests_high == second_edge) {
                        heard = heard << 1 | u32::from(spi.out);
                    }
                }
                if let Some(word) = word {
                    break word;
                }
            };
            assert_eq!((word, heard, clocks, end), (0xC5, 0xC5, 16, 8 * SECOND / 1_000_000), "{frame:?}");
            assert_eq!(spi.clock, rests_high);
        }
    }

    /// Two words from a controller that keeps the device selected, in each
    /// mode. One that wants to be selected anew for each word misses the
    /// second where bits are taken at the first edge.
    #[test]
    fn words_reach_a_device() {
        for (mode, once) in [(0, false), (0, true), (1, true), (2, false), (3, true)] {
            let frame = SpiFrame { bits: 8, rests_high: mode >> 1 == 1, second_edge: mode & 1 == 1, hz: 1_000_000 };
            let (mut spi, mut device) = (Spi::default(), SpiDevice { once, clock: frame.rests_high, ..Default::default() });
            spi.rest(frame);
            let mut words = VecDeque::from([0x93, 0x2d]);
            let (mut came, mut back) = (Vec::new(), Vec::new());
            device.level(true, frame.rests_high, false, frame, words[0]);
            for word in [0x35, 0xca] {
                spi.begin(word, frame, 0);
                while spi.is_busy() {
                    back.extend(spi.step(device.out));
                    match device.level(true, spi.clock, spi.out, frame, words.front().copied().unwrap_or(0)) {
                        Served::Begins => drop(words.pop_front()),
                        Served::Word(word) => came.push(word),
                        Served::Nothing => {}
                    }
                }
            }
            if once && mode == 0 {
                assert_eq!((came, back[0]), (vec![0x35], 0x93));
            } else {
                assert_eq!((came, back), (vec![0x35, 0xca], vec![0x93, 0x2d]), "mode {mode}");
            }
        }
    }
}

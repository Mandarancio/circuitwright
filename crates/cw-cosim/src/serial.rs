//! Bytes of a serial port as levels on its wires, and back. The emulators know
//! only bytes; on the board another chip, or a trace, has the wire.

use std::collections::VecDeque;

use rp2350_emu::UartFrame;

use crate::engine::Time;

/// The levels that a byte has on the wire, a bit's time each.
fn levels(byte: u8, frame: UartFrame) -> Vec<bool> {
    let data = (0..frame.data).map(|bit| byte >> bit & 1 == 1);
    let parity = frame.even.map(|even| parity(byte, frame.data, even));
    let stops = std::iter::repeat_n(true, frame.stops.into());
    std::iter::once(false).chain(data).chain(parity).chain(stops).collect()
}

fn parity(byte: u8, data: u8, even: bool) -> bool {
    let ones = (u32::from(byte) & ((1 << data) - 1)).count_ones();
    (ones % 2 == 1) == even
}

/// The wire that a port sends on.
#[derive(Default)]
pub(crate) struct Sender {
    edges: VecDeque<(Time, bool)>,
    /// When the last stop bit ends.
    free: Time,
    pub low: bool,
}

impl Sender {
    /// A byte begins now, or once the one before is through.
    pub fn send(&mut self, byte: u8, frame: UartFrame, bit: Time, now: Time) {
        let mut at = self.free.max(now);
        let mut before = true;
        for level in levels(byte, frame) {
            if level != before {
                self.edges.push_back((at, level));
                before = level;
            }
            at += bit;
        }
        if !before {
            self.edges.push_back((at, true));
        }
        self.free = at;
    }

    /// When the wire changes next.
    pub fn next(&self) -> Option<Time> {
        self.edges.front().map(|(at, _)| *at)
    }

    /// The time has come to `now`.
    pub fn pass(&mut self, now: Time) {
        while let Some((_, level)) = self.edges.pop_front_if(|(at, _)| *at <= now) {
            self.low = !level;
        }
    }
}

/// The wire that a port hears. A byte is read when its stop bit is nearly
/// over, for another chip may tell an edge a little after its time.
pub(crate) struct Hearer {
    high: bool,
    /// Since the start of the byte that comes in.
    edges: Vec<(Time, bool)>,
    /// What it looks like, and how long a bit takes.
    coming: Option<(UartFrame, Time)>,
}

impl Default for Hearer {
    fn default() -> Hearer {
        Hearer { high: true, edges: Vec::new(), coming: None }
    }
}

impl Hearer {
    /// The wire has this level since `at`.
    pub fn level(&mut self, high: bool, at: Time, frame: UartFrame, bit: Time) {
        if high == self.high {
            return;
        }
        self.high = high;
        if self.coming.is_none() && !high {
            self.coming = Some((frame, bit));
            self.edges.clear();
        }
        if self.coming.is_some() {
            self.edges.push((at, high));
        }
    }

    /// When the byte that comes in can be read.
    pub fn next(&self) -> Option<Time> {
        let (frame, bit) = self.coming?;
        Some(self.edges[0].0 + bit * u64::from(frame.bits() - frame.stops) + bit * 4 / 5)
    }

    /// The byte that has come in by `now`. One that is broken is lost.
    pub fn pass(&mut self, now: Time) -> Option<u8> {
        while self.next().is_some_and(|at| at <= now) {
            let (frame, bit) = self.coming.take()?;
            let edges = std::mem::take(&mut self.edges);
            let middle = |index: u8| edges[0].0 + bit * u64::from(index) + bit / 2;
            let at = |index: u8| edges.iter().rev().find(|(at, _)| *at <= middle(index)).is_some_and(|(_, high)| *high);
            let byte = (0..frame.data).fold(0, |byte, index| byte | u8::from(at(1 + index)) << index);
            let checked = frame.even.is_none_or(|even| at(1 + frame.data) == parity(byte, frame.data, even));
            let stop = frame.bits() - frame.stops;
            let is_whole = !at(0) && checked && at(stop);
            // The next one may have begun.
            self.high = at(stop);
            for (at, high) in edges.iter().filter(|(at, _)| *at > middle(stop)) {
                self.level(*high, *at, frame, bit);
            }
            if is_whole {
                return Some(byte);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: UartFrame = UartFrame { data: 8, even: None, stops: 1 };

    /// What the other end reads, whose bits take `theirs`.
    fn heard(bytes: &[u8], frame: UartFrame, bit: Time, theirs: Time) -> Vec<u8> {
        let (mut sender, mut hearer) = (Sender::default(), Hearer::default());
        bytes.iter().for_each(|byte| sender.send(*byte, frame, bit, 1000));
        let mut heard = Vec::new();
        while let Some(at) = sender.next().into_iter().chain(hearer.next()).min() {
            heard.extend(hearer.pass(at));
            sender.pass(at);
            hearer.level(!sender.low, at, frame, theirs);
        }
        heard
    }

    #[test]
    fn a_byte_on_the_wire() {
        let mut sender = Sender::default();
        sender.send(0b0000_0101, PLAIN, 10, 100);
        let edges: Vec<_> = sender.edges.iter().copied().collect();
        assert_eq!(edges, [(100, false), (110, true), (120, false), (130, true), (140, false), (190, true)]);
        assert_eq!(sender.free, 200);
    }

    #[test]
    fn what_is_sent_is_heard() {
        let all: Vec<u8> = (0..=255).collect();
        for even in [None, Some(true), Some(false)] {
            for stops in [1, 2] {
                let frame = UartFrame { data: 8, even, stops };
                assert_eq!(heard(&all, frame, 1000, 1000), all, "{frame:?}");
                assert_eq!(heard(&all, frame, 1000, 1030), all, "3 % slow: {frame:?}");
            }
        }
        let low: Vec<u8> = (0..128).collect();
        assert_eq!(heard(&low, UartFrame { data: 7, even: Some(true), stops: 1 }, 1000, 1000), low);
    }

    #[test]
    fn another_speed_is_not_understood() {
        let text = b"hello, world";
        assert_ne!(heard(text, PLAIN, 1000, 2000), text);
        // A short dip is no start bit, and a wire that stays low is no byte.
        let mut hearer = Hearer::default();
        hearer.level(false, 0, PLAIN, 1000);
        hearer.level(true, 100, PLAIN, 1000);
        assert_eq!(hearer.pass(20_000), None);
        hearer.level(false, 30_000, PLAIN, 1000);
        assert_eq!((hearer.pass(90_000), hearer.next()), (None, None));
    }
}

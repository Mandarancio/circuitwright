//! A computer at the USB port of a chip, as far as the console needs one: it
//! finds the serial port that `pico_enable_stdio_usb` makes of the chip,
//! opens it, and passes what goes over it. Other devices it leaves alone.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rp2350_emu::{UsbHost, UsbPacket, UsbReply};

/// The address that the device gets.
const ADDRESS: u8 = 1;
/// The most in one packet.
const PACKET: usize = 64;
/// From the pull-up to the reset, in µs. A real computer takes 100 ms.
const SETTLE: u32 = 1_000;
/// Between two looks at a port that has nothing to say, in µs.
const REST: u32 = 250;
/// So often a device may not answer before all begins anew.
const PATIENCE: u32 = 100;
/// 115200 baud, 8 bits, no parity: not that it mattered, but 1200 baud sends
/// a chip into its boot loader.
const CODING: [u8; 7] = [0x00, 0xC2, 0x01, 0x00, 0, 0, 8];

/// What goes over the port.
#[derive(Default)]
pub struct Port {
    pub heard: Vec<u8>,
    pub sends: VecDeque<u8>,
    /// The program sees a terminal there.
    pub is_open: bool,
}

#[derive(Clone, Default)]
pub struct Cable(Arc<Mutex<Port>>);

impl Cable {
    pub fn port(&self) -> MutexGuard<'_, Port> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The computer at the other end.
    pub fn computer(&self) -> Computer {
        Computer { cable: self.clone(), ..Computer::default() }
    }
}

/// The steps from a new device to an open port, each a control transfer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Step {
    #[default]
    Reset,
    Address,
    Describe,
    Configure,
    Code,
    Open,
    /// The port is open.
    Talk,
    /// This device is nothing for us.
    Leave,
}

/// Where a control transfer is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Stage {
    #[default]
    Setup,
    Data,
    Status,
}

#[derive(Default)]
pub struct Computer {
    cable: Cable,
    step: Step,
    stage: Stage,
    /// Wait for so long before the next packet.
    pause: u32,
    /// How often nothing came back.
    missed: u32,
    /// What the control transfer has brought, and whether its next packet,
    /// and that of each direction of the port, is DATA1.
    brought: Vec<u8>,
    data1: bool,
    in1: bool,
    out1: bool,
    /// The interface that is the port, and its endpoints.
    interface: u8,
    input: u8,
    output: u8,
    configuration: u8,
    /// What is in the packet that is on its way.
    sent: usize,
    /// The last packet was for the device: now it has its turn.
    wrote: bool,
}

/// The configuration, the interface and the endpoints of a serial port, IN
/// and OUT, out of what a device says of itself.
fn serial(said: &[u8]) -> Option<(u8, u8, u8, u8)> {
    let configuration = *said.get(5)?;
    let (mut port, mut input, mut output, mut is_data) = (None, None, None, false);
    let mut rest = said;
    while let Some(length) = rest.first().map(|length| usize::from(*length)).filter(|length| *length >= 2) {
        let Some(one) = rest.get(..length) else { break };
        match one {
            // An interface for the control of a modem, and the one with its data.
            [_, 4, number, _, _, 2, 2, ..] if port.is_none() => port = Some(*number),
            [_, 4, _, _, _, class, ..] => is_data = *class == 10 && port.is_some(),
            [_, 5, address, kind, ..] if is_data && kind & 3 == 2 => {
                let end = if address & 0x80 != 0 { &mut input } else { &mut output };
                end.get_or_insert(address & 0xF);
            }
            _ => {}
        }
        rest = &rest[length..];
    }
    Some((configuration, port?, input?, output?))
}

impl Computer {
    fn request(&self) -> [u8; 8] {
        let most = 1024u16.to_le_bytes();
        match self.step {
            Step::Address => [0, 5, ADDRESS, 0, 0, 0, 0, 0],
            Step::Describe => [0x80, 6, 0, 2, 0, 0, most[0], most[1]],
            Step::Configure => [0, 9, self.configuration, 0, 0, 0, 0, 0],
            Step::Code => [0x21, 0x20, 0, 0, self.interface, 0, CODING.len() as u8, 0],
            // A terminal is there, and is ready.
            _ => [0x21, 0x22, 3, 0, self.interface, 0, 0, 0],
        }
    }

    fn address(&self) -> u8 {
        if self.step == Step::Address { 0 } else { ADDRESS }
    }

    /// The transfer is over.
    fn done(&mut self) {
        self.stage = Stage::Setup;
        self.step = match self.step {
            Step::Address => {
                // The time that a device has to take it.
                self.pause = 2_000;
                Step::Describe
            }
            Step::Describe => match serial(&self.brought) {
                Some(found) => {
                    (self.configuration, self.interface, self.input, self.output) = found;
                    Step::Configure
                }
                None => Step::Leave,
            },
            Step::Configure => {
                (self.in1, self.out1) = (false, false);
                Step::Code
            }
            Step::Code => Step::Open,
            _ => {
                self.cable.port().is_open = true;
                Step::Talk
            }
        };
    }

    fn control(&mut self, reply: UsbReply) {
        match (self.stage, reply) {
            (_, UsbReply::Nak) => {}
            (_, UsbReply::Stall) => match self.step {
                // It needs not know of bauds.
                Step::Code | Step::Open => self.done(),
                _ => self.step = Step::Leave,
            },
            (Stage::Setup, _) => {
                self.brought.clear();
                self.data1 = true;
                self.stage = if matches!(self.step, Step::Describe | Step::Code) { Stage::Data } else { Stage::Status };
            }
            (Stage::Data, UsbReply::Data(data1, data)) => {
                // One that it says again was not acknowledged in time.
                if data1 != self.data1 {
                    return;
                }
                self.data1 = !data1;
                self.brought.extend(&data);
                let whole = self.brought.get(2..4).map_or(0, |size| usize::from(u16::from_le_bytes([size[0], size[1]])));
                if data.len() < PACKET || self.brought.len() >= whole {
                    self.stage = Stage::Status;
                }
            }
            (Stage::Data, _) => self.stage = Stage::Status,
            (Stage::Status, _) => self.done(),
        }
    }

    fn talk(&mut self, reply: UsbReply) {
        match reply {
            UsbReply::Ack => {
                self.cable.port().sends.drain(..self.sent);
                self.out1 = !self.out1;
            }
            UsbReply::Data(data1, data) if data1 == self.in1 => {
                self.in1 = !data1;
                self.cable.port().heard.extend(data);
            }
            _ if !self.wrote => self.pause = REST,
            _ => {}
        }
    }
}

impl UsbHost for Computer {
    fn attached(&mut self, there: bool) {
        *self = self.cable.computer();
        self.pause = SETTLE;
        let mut port = self.cable.port();
        port.is_open = false;
        if !there {
            port.sends.clear();
        }
    }

    fn next(&mut self) -> UsbPacket {
        match std::mem::take(&mut self.pause) {
            0 => {}
            pause => return UsbPacket::Wait(pause),
        }
        let address = self.address();
        match (self.step, self.stage) {
            (Step::Reset, _) => {
                self.step = Step::Address;
                UsbPacket::Reset
            }
            (Step::Leave, _) => UsbPacket::Wait(1_000_000),
            (Step::Talk, _) => {
                let port = self.cable.port();
                self.sent = port.sends.len().min(PACKET);
                self.wrote = !self.wrote && self.sent > 0;
                match self.wrote {
                    true => UsbPacket::Out(address, self.output, self.out1, port.sends.iter().take(self.sent).copied().collect()),
                    false => UsbPacket::In(address, self.input),
                }
            }
            (_, Stage::Setup) => UsbPacket::Setup(address, self.request()),
            (Step::Describe, Stage::Data) => UsbPacket::In(address, 0),
            (_, Stage::Data) => UsbPacket::Out(address, 0, true, CODING.into()),
            (Step::Describe, Stage::Status) => UsbPacket::Out(address, 0, true, Vec::new()),
            (_, Stage::Status) => UsbPacket::In(address, 0),
        }
    }

    fn reply(&mut self, reply: UsbReply) {
        if reply == UsbReply::Nothing {
            self.missed += 1;
            self.pause = 1_000;
            if self.missed > PATIENCE {
                self.attached(true);
            }
            return;
        }
        self.missed = 0;
        match self.step {
            Step::Talk => self.talk(reply),
            _ => self.control(reply),
        }
    }
}

/// A program may print on a UART and over USB, each the same. What came over
/// USB is told only where the UART has not said it.
#[derive(Default)]
pub struct Echo {
    /// The lines of the UARTs, the last one not yet over.
    lines: VecDeque<Vec<u8>>,
    has_uart: bool,
    /// What came over USB and is not told yet, and since when.
    held: Vec<u8>,
    since: u64,
}

impl Echo {
    /// So many lines are remembered.
    const LINES: usize = 64;

    pub fn uart(&mut self, bytes: &[u8]) {
        self.has_uart |= !bytes.is_empty();
        for byte in bytes {
            if self.lines.is_empty() || self.lines.back().is_some_and(|line| line.ends_with(b"\n")) {
                self.lines.push_back(Vec::new());
            }
            self.lines.back_mut().unwrap_or(&mut Vec::new()).push(*byte);
        }
        let old = self.lines.len().saturating_sub(Self::LINES);
        self.lines.drain(..old);
    }

    /// Takes what came over USB, and gives what of it is to be told. A UART is
    /// slower: what it may still say is held back for `wait`.
    pub fn usb(&mut self, bytes: &[u8], now: u64, wait: u64) -> Vec<u8> {
        if !bytes.is_empty() {
            self.held.extend(bytes);
            self.since = now;
        }
        if !self.has_uart {
            return std::mem::take(&mut self.held);
        }
        let mut told = Vec::new();
        while !self.held.is_empty() {
            let end = self.held.iter().position(|byte| *byte == b'\n').map_or(self.held.len(), |at| at + 1);
            let line = &self.held[..end];
            let is_over = line.ends_with(b"\n");
            match self.lines.iter().position(|known| known.ends_with(line)) {
                Some(at) if is_over => _ = self.lines.remove(at),
                // The rest of this line is still to come.
                Some(_) if now < self.since + wait => break,
                Some(_) => {}
                None if now < self.since + wait => break,
                None => told.extend(line),
            }
            self.held.drain(..end);
        }
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_serial_port_is_found_in_what_a_device_says() {
        let mut said = vec![9, 2, 75, 0, 2, 1, 0, 0x80, 125];
        said.extend([8, 11, 0, 2, 2, 2, 0, 0, 9, 4, 0, 0, 1, 2, 2, 0, 4, 5, 0x24, 0, 0x20, 1]);
        said.extend([7, 5, 0x81, 3, 8, 0, 16, 9, 4, 1, 0, 2, 10, 0, 0, 0]);
        said.extend([7, 5, 0x02, 2, 64, 0, 0, 7, 5, 0x82, 2, 64, 0, 0]);
        assert_eq!(serial(&said), Some((1, 0, 2, 2)));
        // A keyboard has none, and neither has half of it.
        assert_eq!(serial(&[9, 2, 34, 0, 1, 1, 0, 0xA0, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0]), None);
        assert_eq!(serial(&said[..60]), None);
        assert_eq!(serial(&[]), None);
    }

    #[test]
    fn what_a_uart_says_too_is_told_once() {
        let mut echo = Echo::default();
        assert_eq!(echo.usb(b"alone\n", 0, 5), b"alone\n");
        // The UART is at work on it still.
        echo.uart(b"one\r\ntw");
        assert_eq!(echo.usb(b"one\r\ntwo\r\n", 10, 5), b"");
        echo.uart(b"o\r\n");
        assert_eq!(echo.usb(b"", 12, 5), b"");
        assert_eq!(echo.usb(b"only here\r\n", 20, 5), b"");
        assert_eq!(echo.usb(b"", 25, 5), b"only here\r\n");
        // Said twice, and a question without the end of a line.
        echo.uart(b"again\nagain\n> ");
        assert_eq!(echo.usb(b"again\nagain\n> ", 30, 5), b"");
        assert_eq!(echo.usb(b"", 40, 5), b"");
    }
}

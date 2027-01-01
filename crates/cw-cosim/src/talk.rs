//! What goes over a bus, as text: a line for each transfer, for the checks and
//! the window.
//!
//! `write 48: 00`, `read 48: 32 00`, `read 49: no answer` on I2C, and on SPI
//! `90 00 -> 00 5a`, what goes to the device and what comes from it.

use std::fmt::Write;

#[derive(Debug, Default)]
pub(crate) struct Talk {
    /// The transfers that are over.
    text: String,
    /// The one that goes on.
    line: String,
    /// On SPI, what the device says meanwhile.
    back: String,
}

impl Talk {
    /// A transfer on I2C begins; one that goes on ends by that.
    pub fn begin(&mut self, address: u8, read: bool) {
        self.end();
        self.line = format!("{} {address:02x}:", if read { "read" } else { "write" });
    }

    /// A byte, or something else to tell of the transfer.
    pub fn add(&mut self, what: impl std::fmt::Display) {
        // Of a transfer whose beginning was not seen there is no line.
        if !self.line.is_empty() {
            let _ = write!(self.line, " {what}");
        }
    }

    pub fn byte(&mut self, byte: u8) {
        self.add(format_args!("{byte:02x}"));
    }

    /// A word there and one back, on SPI.
    pub fn swap(&mut self, there: u32, back: u32, bits: u32) {
        let width = bits.div_ceil(4) as usize;
        for (line, word) in [(&mut self.line, there), (&mut self.back, back)] {
            let space = if line.is_empty() { "" } else { " " };
            let _ = write!(line, "{space}{word:0width$x}");
        }
    }

    pub fn goes_on(&self) -> bool {
        !self.line.is_empty()
    }

    pub fn end(&mut self) {
        if !self.line.is_empty() {
            self.text += &std::mem::take(&mut self.line);
            if !self.back.is_empty() {
                self.text += " -> ";
                self.text += &std::mem::take(&mut self.back);
            }
            self.text.push('\n');
        }
    }

    /// The transfers that are over since the last call.
    pub fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}

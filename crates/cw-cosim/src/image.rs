//! Reads a finished firmware: ELF, Intel HEX or UF2.

use std::path::Path;

/// The chips that a program can be told to be for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Rp2040,
    Rp2350,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::Rp2040 => "RP2040",
            Family::Rp2350 => "RP2350",
        }
    }
}

/// What a program puts into the flash, by the address it has there.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub parts: Vec<(u32, Vec<u8>)>,
    pub family: Family,
}

/// Where the chips have their flash.
const FLASH: std::ops::Range<u32> = 0x1000_0000..0x2000_0000;
/// Begins the block that tells the RP2350's boot ROM about a program.
const BLOCK: [u8; 4] = [0xd3, 0xde, 0xff, 0xff];

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn half(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

impl Image {
    pub fn read(path: &Path) -> Result<Image, String> {
        let data = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Image::parse(&data).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Goes by the content, whatever the file is called.
    pub fn parse(data: &[u8]) -> Result<Image, String> {
        let (parts, told) = if data.starts_with(b"\x7fELF") {
            (elf(data)?, None)
        } else if word(data, 0) == Some(UF2) {
            uf2(data)?
        } else if data.first() == Some(&b':') {
            (hex(data)?, None)
        } else {
            return Err("this is no ELF, HEX or UF2 file".into());
        };
        let start = parts.iter().map(|part| part.0).min();
        let start = start.ok_or("nothing in it goes into the flash; a program that runs from RAM does not work here")?;
        let found = |(at, bytes): &(u32, Vec<u8>)| {
            let first = &bytes[..bytes.len().min(4096usize.saturating_sub((at - start) as usize))];
            first.windows(4).any(|four| four == BLOCK)
        };
        let family = told.unwrap_or(if parts.iter().any(found) { Family::Rp2350 } else { Family::Rp2040 });
        Ok(Image { parts, family })
    }
}

fn elf(data: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, String> {
    const SHORT: &str = "the ELF file is cut off";
    if data.get(4) != Some(&1) {
        return Err("this ELF file is for a 64-bit machine".into());
    }
    match half(data, 18).ok_or(SHORT)? {
        40 => {}
        243 => return Err("this program is for the chip's RISC-V cores; only the Arm ones are simulated".into()),
        _ => return Err("this ELF file is not for an Arm chip".into()),
    }
    let table = word(data, 28).ok_or(SHORT)? as usize;
    let size = half(data, 42).ok_or(SHORT)? as usize;
    let mut parts = Vec::new();
    for index in 0..half(data, 44).ok_or(SHORT)? as usize {
        let at = |field: usize| word(data, table + index * size + field).ok_or(SHORT);
        let (kind, offset, address, length) = (at(0)?, at(4)? as usize, at(12)?, at(16)? as usize);
        // What is in RAM from the start is only room for variables.
        if kind == 1 && length > 0 && FLASH.contains(&address) {
            let end = offset.checked_add(length).ok_or(SHORT)?;
            parts.push((address, data.get(offset..end).ok_or(SHORT)?.to_vec()));
        }
    }
    Ok(parts)
}

const UF2: u32 = 0x0A32_4655;

type Parts = (Vec<(u32, Vec<u8>)>, Option<Family>);

fn uf2(data: &[u8]) -> Result<Parts, String> {
    let mut parts = Vec::new();
    let mut family = None;
    for (index, block) in data.chunks(512).enumerate() {
        let get = |at| word(block, at).unwrap_or(0);
        if get(0) != UF2 || get(4) != 0x9E5D_5157 || get(508) != 0x0AB1_6F30 {
            return Err(format!("block {} of the UF2 file is damaged", index + 1));
        }
        let (flags, address, size) = (get(8), get(12), get(16) as usize);
        if flags & 1 != 0 || !FLASH.contains(&address) {
            continue;
        }
        if flags & 0x2000 != 0 {
            family = match get(28) {
                0xe48b_ff56 => Some(Family::Rp2040),
                0xe48b_ff59 => Some(Family::Rp2350),
                0xe48b_ff5a => return Err("this program is for the chip's RISC-V cores; only the Arm ones are simulated".into()),
                // A block for all chips, which picotool puts before the others.
                0xe48b_ff57 => continue,
                _ => return Err("this UF2 file is for another chip".into()),
            };
        }
        parts.push((address, block[32..32 + size.min(476)].to_vec()));
    }
    Ok((parts, family))
}

fn hex(data: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, String> {
    let text = std::str::from_utf8(data).map_err(|_| "the HEX file is no text")?;
    let mut parts: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut base = 0u32;
    for (index, line) in text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty()) {
        let wrong = || format!("line {} of the HEX file is damaged", index + 1);
        let digits = line.trim().strip_prefix(':').ok_or_else(wrong)?;
        let bytes: Option<Vec<u8>> =
            (0..digits.len()).step_by(2).map(|at| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok()).collect();
        let bytes = bytes.filter(|bytes| bytes.len() >= 5 && bytes.len() == bytes[0] as usize + 5).ok_or_else(wrong)?;
        if bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0 {
            return Err(wrong());
        }
        let content = &bytes[4..bytes.len() - 1];
        let number = content.iter().take(2).fold(0u32, |number, byte| number << 8 | u32::from(*byte));
        match bytes[3] {
            0 => {
                let address = base.wrapping_add(u32::from(bytes[1]) << 8 | u32::from(bytes[2]));
                match parts.last_mut() {
                    Some((at, last)) if *at + last.len() as u32 == address => last.extend(content),
                    _ => parts.push((address, content.to_vec())),
                }
            }
            1 => break,
            2 => base = number << 4,
            4 => base = number << 16,
            _ => {}
        }
    }
    parts.retain(|part| FLASH.contains(&part.0));
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn firmware(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/firmware/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn an_elf_tells_its_chip() {
        for (name, family) in [("rp2040/blink.elf", Family::Rp2040), ("rp2350/blink.elf", Family::Rp2350)] {
            let image = Image::parse(&firmware(name)).unwrap();
            assert_eq!(image.family, family);
            assert_eq!(image.parts[0].0, 0x1000_0000);
        }
    }

    /// The same program in the other formats is the same.
    #[test]
    fn hex_and_uf2_say_the_same() {
        let image = Image::parse(&firmware("rp2350/blink.elf")).unwrap();
        let (address, bytes) = &image.parts[0];
        let mut text = String::from(":020000041000EA\n");
        for (index, chunk) in bytes.chunks(16).enumerate() {
            let at = index * 16;
            let mut line = vec![chunk.len() as u8, (at >> 8) as u8, at as u8, 0];
            line.extend(chunk);
            line.push(line.iter().fold(0u8, |sum, byte| sum.wrapping_sub(*byte)));
            text += &format!(":{}\n", line.iter().map(|byte| format!("{byte:02X}")).collect::<String>());
        }
        text += ":00000001FF\n";
        let read = Image::parse(text.as_bytes()).unwrap();
        assert_eq!((read.family, &read.parts), (Family::Rp2350, &vec![(*address, bytes.clone())]));
        assert!(Image::parse(text.replacen("10", "11", 2).as_bytes()).is_err());

        let mut file = Vec::new();
        for (index, chunk) in bytes.chunks(256).enumerate() {
            let head = [UF2, 0x9E5D_5157, 0x2000, address + index as u32 * 256, 256, index as u32, 1, 0xe48b_ff59];
            let mut block: Vec<u8> = head.iter().flat_map(|word| word.to_le_bytes()).collect();
            block.extend(chunk);
            block.resize(508, 0);
            block.extend(0x0AB1_6F30u32.to_le_bytes());
            file.extend(block);
        }
        let read = Image::parse(&file).unwrap();
        assert_eq!(read.family, Family::Rp2350);
        let joined: Vec<u8> = read.parts.iter().flat_map(|part| part.1.clone()).collect();
        assert_eq!(joined[..bytes.len()], bytes[..]);
    }

    #[test]
    fn what_is_no_program_is_told() {
        assert!(Image::parse(b"hello").unwrap_err().contains("no ELF"));
        assert!(Image::parse(b"\x7fELF\x01").unwrap_err().contains("cut off"));
    }
}

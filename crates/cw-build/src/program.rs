//! What kind of project a design is: electronics only, or with the program
//! of a chip in it; and how it becomes the other. The code alone says which,
//! by its lines `firmware` and `fpga`.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use cw_cosim::{Family, Micro, avr, esp};
use cw_doc::Lowered;
use cw_doc::fpga::{self, Format};
use cw_lang::ast::{ActionKind, Document, Item, Step, TestBlock, TestKind};

use crate::edit::Editor;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Electronics,
    /// With a program for one of its chips at least.
    Mixed,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Electronics => "electronics",
            Kind::Mixed => "mixed",
        }
    }
}

/// What a chip takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Takes {
    Firmware(Family),
    /// The program of this AVR or STM32.
    Micro(Micro),
    /// The design of an FPGA; without a format we cannot write its pins.
    Gateware { family: &'static str, format: Option<Format> },
}

/// A chip that takes a program.
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    pub reference: String,
    /// What the code calls it.
    pub name: String,
    pub takes: Takes,
    /// Whether the code has a program for it.
    pub programmed: bool,
}

impl Chip {
    pub fn family(&self) -> &'static str {
        match self.takes {
            Takes::Firmware(family) => family.name(),
            Takes::Micro(chip) => chip.name(),
            Takes::Gateware { family, .. } => family,
        }
    }

    /// Whether we can do something with a program for it.
    pub fn is_supported(&self) -> bool {
        !matches!(self.takes, Takes::Gateware { format: None, .. })
    }
}

/// The microcontroller that a symbol is, by the names it goes by.
fn micro(lib_id: &str, value: &str) -> Option<Family> {
    let names = format!("{} {value}", lib_id.rsplit(':').next().unwrap_or_default()).to_uppercase();
    let words: Vec<&str> = names.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let begins = |start: &str| words.iter().any(|word| word.starts_with(start));
    let second = words.windows(2).any(|pair| pair[0] == "PICO" && matches!(pair[1], "2" | "2W"));
    match () {
        () if begins("RP2040") => Some(Family::Rp2040),
        () if begins("RP235") || second || words.iter().any(|word| matches!(*word, "PICO2" | "PICO2W")) => Some(Family::Rp2350),
        () if words.iter().any(|word| matches!(*word, "PICO" | "PICOW")) => Some(Family::Rp2040),
        () => None,
    }
}

/// The number of a pin such as `GPIO26/ADC0`.
fn gpio(name: &str) -> Option<u8> {
    let rest = name.strip_prefix("GPIO").or_else(|| name.strip_prefix("GP"))?;
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The chips of a design that take a program, in the order of the names.
pub fn chips(lowered: &Lowered) -> Vec<Chip> {
    let chip = |symbol: &cw_core::schematic::SymbolInstance| {
        let value = symbol.properties.iter().find(|property| property.name == "Value");
        let value = value.map_or("", |value| value.value.as_str());
        let reference = cw_thermal::reference_of(symbol);
        let firmware = || {
            let family = micro(&symbol.lib_id, value)?;
            // A connector may have such a name too.
            let kind = lowered.library.iter().find(|kind| kind.lib_id == symbol.lib_id)?;
            let count = kind.pins.iter().filter(|pin| gpio(&pin.name).is_some()).count();
            (count >= 4).then_some(Takes::Firmware(family))
        };
        let gateware = || fpga::family(&symbol.lib_id, value).map(|(family, format)| Takes::Gateware { family, format });
        let own = || {
            let chip = crate::firmware::micro(&lowered.netlist, &reference)?;
            let kind = lowered.library.iter().find(|kind| kind.lib_id == symbol.lib_id)?;
            (kind.pins.iter().filter(|pin| chip.pin(&pin.name).is_some()).count() >= 4).then_some(Takes::Micro(chip))
        };
        let takes = firmware().or_else(own).or_else(gateware)?;
        let programmed = lowered.firmware.iter().any(|program| program.reference == reference)
            || lowered.fpgas.iter().any(|design| design.reference == reference);
        let name = lowered.paths.get(&reference).cloned().unwrap_or_else(|| reference.clone());
        Some(Chip { reference, name, takes, programmed })
    };
    let mut chips: Vec<Chip> = lowered.netlist.symbols.iter().filter_map(chip).collect();
    chips.sort_by(|a, b| a.name.cmp(&b.name));
    chips.dedup_by(|a, b| a.reference == b.reference);
    chips
}

pub fn kind(lowered: &Lowered) -> Kind {
    match lowered.firmware.is_empty() && lowered.fpgas.is_empty() {
        true => Kind::Electronics,
        false => Kind::Mixed,
    }
}

/// What gives a chip a program.
#[derive(Debug, Clone, PartialEq)]
pub struct Added {
    /// What the code gets.
    pub code: String,
    /// The files to start from, by their paths in the project.
    pub files: Vec<(PathBuf, String)>,
    /// What to do next.
    pub told: String,
}

/// Gives `chip` a program: the one in the file `have`, or else one to start
/// from, which knows the nets on its pins. `root` is the folder of the first
/// file of the code.
pub fn add(lowered: &Lowered, chip: &Chip, root: &Path, have: Option<&Path>) -> Result<Added, String> {
    if chip.programmed {
        return Err(format!("`{}` has a program already", chip.name));
    }
    let same = |other: &Chip| std::mem::discriminant(&other.takes) == std::mem::discriminant(&chip.takes);
    let alone = chips(lowered).iter().filter(|other| same(other)).count() == 1;
    let folder = |name: &str| match alone {
        true => PathBuf::from(name),
        false => Path::new(name).join(chip.reference.to_lowercase()),
    };
    let mut added = match chip.takes {
        Takes::Firmware(family) => firmware(lowered, chip, family, folder("firmware"), root, have)?,
        Takes::Micro(kind) => match (have, kind) {
            (Some(have), _) => existing(lowered, chip, kind, root, have)?,
            (None, Micro::Avr(kind)) => avr_firmware(lowered, chip, kind, folder("firmware"), root),
            (None, Micro::Esp(kind)) => sketch(lowered, chip, kind, folder("firmware"), root),
            (None, Micro::Stm32(kind)) => crate::stm32::firmware(lowered, chip, kind, folder("firmware"), root),
        },
        Takes::Gateware { family, format: None } => {
            return Err(format!("{family} is not supported, only {}", fpga::SUPPORTED));
        }
        Takes::Gateware { format: Some(format), .. } => gateware(lowered, chip, format, folder("gateware"), root, have),
    };
    // What is there is the user's.
    added.files.retain(|(file, _)| !root.join(file).exists());
    Ok(added)
}

/// A path as the code writes it.
pub(crate) fn written(path: &Path, root: &Path) -> String {
    let path = path.strip_prefix(root).unwrap_or(path);
    path.to_string_lossy().replace('\\', "/")
}

fn firmware(
    lowered: &Lowered,
    chip: &Chip,
    family: Family,
    folder: PathBuf,
    root: &Path,
    have: Option<&Path>,
) -> Result<Added, String> {
    let line = |path: &str| format!("firmware {} \"{path}\"", chip.name);
    if let Some(have) = have {
        let image = cw_cosim::Image::read(have)?;
        if image.family != family {
            let (file, theirs) = (have.display(), image.family.name());
            return Err(format!("{file} is for an {theirs}, and `{}` is an {}", chip.name, family.name()));
        }
        let told = format!("{} runs {}", chip.name, have.display());
        return Ok(Added { code: line(&written(have, root)), files: Vec::new(), told });
    }
    let pins = pins(lowered, chip, &gpio);
    let board = if family == Family::Rp2040 { "pico" } else { "pico2" };
    // The usual serial port, unless the board has something else there.
    let serial = !pins.iter().any(|(_, net, pin)| *pin < 2 && !net.to_uppercase().contains(['T', 'R']));
    let mut header = format!("// The pins of {} by the nets of the board. Written once, by Circuitwright.\n#pragma once\n\n", chip.name);
    for (word, net, pin) in &pins {
        // Writing into a string cannot fail.
        _ = writeln!(header, "#define {word} {pin}  // {net}");
    }
    let main = "#include <stdio.h>\n#include \"pico/stdlib.h\"\n#include \"pins.h\"\n\nint main() {\n    \
                stdio_init_all();\n    printf(\"ready\\n\");\n    while (true) {\n        sleep_ms(100);\n    }\n}\n";
    let build = format!(
        "# With the Pico SDK 2: export PICO_SDK_PATH=…, then in this folder\n#   cmake -B build && cmake --build build\n\
         cmake_minimum_required(VERSION 3.13)\nset(PICO_BOARD {board} CACHE STRING \"\")\n\
         include($ENV{{PICO_SDK_PATH}}/pico_sdk_init.cmake)\nproject(app C CXX ASM)\npico_sdk_init()\n\
         add_executable(app main.c)\ntarget_link_libraries(app pico_stdlib)\n\
         # The console, on GPIO0 and GPIO1.{}\npico_enable_stdio_uart(app {})\n",
        if serial { "" } else { " The board has something else there: choose other pins." },
        u8::from(serial),
    );
    let shown = written(&folder, root);
    Ok(Added {
        code: line(&format!("{shown}/build/app.elf")),
        files: vec![(folder.join("main.c"), main.into()), (folder.join("pins.h"), header), (folder.join("CMakeLists.txt"), build)],
        told: format!("Build {shown} with the Pico SDK; then {} runs it, live and in the tests", chip.name),
    })
}

/// What an AVR needs after its file, when nothing says how fast it runs: as it
/// is new, unless the board says otherwise; and then the code does.
fn stated(lowered: &Lowered, chip: &Chip, kind: Micro) -> &'static str {
    let is_known = crate::firmware::clock(lowered, &lowered.netlist, &chip.reference, kind).is_some();
    if is_known || matches!(kind, Micro::Stm32(_) | Micro::Esp(_)) { "" } else { " clock 1MHz" }
}

/// A program that is there already, for an AVR or an STM32.
fn existing(lowered: &Lowered, chip: &Chip, kind: Micro, root: &Path, have: &Path) -> Result<Added, String> {
    let image = cw_cosim::Image::read(have)?;
    if !crate::firmware::fits(&image, kind) {
        let (file, theirs) = (have.display(), image.device.as_deref().unwrap_or(image.family.name()));
        return Err(format!("{file} is for an {theirs}, and `{}` is an {}", chip.name, kind.name()));
    }
    let code = format!("firmware {} \"{}\"{}", chip.name, written(have, root), stated(lowered, chip, kind));
    Ok(Added { code, files: Vec::new(), told: format!("{} runs {}", chip.name, have.display()) })
}

/// The same for an AVR, with avr-gcc and avr-libc alone.
fn avr_firmware(lowered: &Lowered, chip: &Chip, kind: avr::Chip, folder: PathBuf, root: &Path) -> Added {
    let clock = crate::firmware::clock(lowered, &lowered.netlist, &chip.reference, Micro::Avr(kind));
    let console = kind.console();
    let all = pins(lowered, chip, &|name: &str| kind.pin(name).map(|(bit, _)| bit).filter(|bit| *bit < 96));
    let mut header = format!("// The pins of {} by the nets of the board. Written once, by Circuitwright.\n#pragma once\n\n", chip.name);
    for (word, net, bit) in &all {
        let (port, bit) = ((b'A' + bit / 8 + u8::from(bit / 8 > 7)) as char, bit % 8);
        // Writing into a string cannot fail.
        _ = writeln!(header, "// {net}, P{port}{bit}\n#define {word} {bit}\n#define {word}_DDR DDR{port}\n#define {word}_PORT PORT{port}\n#define {word}_IN PIN{port}\n");
    }
    // Unless the board has something else on the serial port.
    let free = console.is_some_and(|(_, serial)| !all.iter().any(|(_, net, bit)| serial.contains(bit) && !net.to_uppercase().contains(['T', 'R'])));
    let uart = console.map_or("", |(uart, _)| uart);
    let say = format!(
        "#define BAUD 9600\n#include <util/setbaud.h>\n\nstatic void begin(void) {{\n    UBRR{uart}H = UBRRH_VALUE;\n    UBRR{uart}L = UBRRL_VALUE;\n\
         #if USE_2X\n    UCSR{uart}A |= 1 << U2X{uart};\n#endif\n    UCSR{uart}B = 1 << RXEN{uart} | 1 << TXEN{uart};\n}}\n\n\
         static void say(const char *text) {{\n    for (; *text; text++) {{\n        while (!(UCSR{uart}A & 1 << UDRE{uart})) {{\n        }}\n        \
         UDR{uart} = *text;\n    }}\n}}\n\n"
    );
    let main = format!(
        "#include <avr/io.h>\n#include <util/delay.h>\n#include \"pins.h\"\n\n{}int main(void) {{\n{}    while (1) {{\n        _delay_ms(100);\n    }}\n}}\n",
        if free { say.as_str() } else { "" },
        if free { "    begin();\n    say(\"ready\\n\");\n" } else { "" },
    );
    let build = format!(
        "# With avr-gcc and avr-libc, in this folder:\n#   cmake -B build && cmake --build build\n\
         cmake_minimum_required(VERSION 3.13)\nset(CMAKE_SYSTEM_NAME Generic)\nset(CMAKE_C_COMPILER avr-gcc)\n\
         set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)\nproject(app C)\n\
         # The clock is what the board has: a program cannot change it.\n\
         add_compile_options(-mmcu={} -DF_CPU={:.0}UL -Os -Wall)\nadd_link_options(-mmcu={0})\n\
         add_executable(app main.c)\nset_target_properties(app PROPERTIES SUFFIX .elf)\n",
        kind.mcu(),
        clock.unwrap_or(avr::AS_NEW),
    );
    let shown = written(&folder, root);
    Added {
        code: format!("firmware {} \"{shown}/build/app.elf\"{}", chip.name, stated(lowered, chip, Micro::Avr(kind))),
        files: vec![(folder.join("main.c"), main), (folder.join("pins.h"), header), (folder.join("CMakeLists.txt"), build)],
        told: format!("Build {shown} with avr-gcc; then {} runs it, live and in the tests", chip.name),
    }
}

/// The same for an ESP32: a sketch for Arduino, which wants it called as its
/// folder, and a file that tells the board.
fn sketch(lowered: &Lowered, chip: &Chip, kind: esp::Chip, folder: PathBuf, root: &Path) -> Added {
    let all = pins(lowered, chip, &|name: &str| kind.pin(name).map(|(number, _)| number));
    let mut header = format!("// The pins of {} by the nets of the board. Written once, by Circuitwright.\n#pragma once\n\n", chip.name);
    for (word, net, pin) in &all {
        // Writing into a string cannot fail.
        _ = writeln!(header, "#define {word} {pin}  // {net}");
    }
    // Unless the board has something else on the serial port.
    let free = kind.console().is_some_and(|(sends, hears)| {
        !all.iter().any(|(_, net, pin)| [sends, hears].contains(pin) && !net.to_uppercase().contains(['T', 'R']))
    });
    let say = if free { "    Serial.begin(115200);\n    Serial.println(\"ready\");\n" } else { "" };
    let main = format!("#include \"pins.h\"\n\nvoid setup() {{\n{say}}}\n\nvoid loop() {{\n    delay(100);\n}}\n");
    let board = format!("# The board, for Arduino. In this folder:\n#   arduino-cli compile --output-dir build\ndefault_fqbn: esp32:esp32:{}\n", kind.device());
    let shown = written(&folder, root);
    let name = format!("{}.ino", folder.file_name().unwrap_or_default().to_string_lossy());
    Added {
        code: format!("firmware {} \"{shown}/build/{name}.merged.bin\"", chip.name),
        files: vec![(folder.join(name), main), (folder.join("pins.h"), header), (folder.join("sketch.yaml"), board)],
        told: format!("Build {shown} with Arduino; then {} runs it, live and in the tests", chip.name),
    }
}

/// The GPIOs that are on nets with a name: a word for each, the net and the
/// number.
pub(crate) fn pins(lowered: &Lowered, chip: &Chip, number: &dyn Fn(&str) -> Option<u8>) -> Vec<(String, String, u8)> {
    let symbol = lowered.netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == chip.reference);
    let Some(symbol) = symbol else { return Vec::new() };
    let Some(kind) = lowered.library.iter().find(|kind| kind.lib_id == symbol.lib_id) else { return Vec::new() };
    let mut pins: Vec<(String, String, u8)> = Vec::new();
    for net in lowered.netlist.nets.iter().filter(|net| fpga::is_named(&net.name)) {
        for pin in net.pins.iter().filter(|pin| pin.symbol == symbol.uuid) {
            let name = kind.pins.iter().find(|known| known.number == pin.number);
            if let Some(number) = name.and_then(|pin| number(&pin.name)) {
                pins.push((format!("PIN_{}", word(&net.name).to_uppercase()), net.name.clone(), number));
            }
        }
    }
    pins.sort_by_key(|pin| pin.2);
    // Two GPIOs on a net, or names that are the same once they are words.
    let words: Vec<String> = pins.iter().map(|pin| pin.0.clone()).collect();
    for pin in &mut pins {
        if words.iter().filter(|word| **word == pin.0).count() > 1 {
            pin.0 += &format!("_{}", pin.2);
        }
    }
    pins
}

/// The name of a net as a name in C or Verilog.
fn word(net: &str) -> String {
    let word: String = net.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if word.starts_with(|c: char| c.is_ascii_digit()) { format!("_{word}") } else { word }
}

fn gateware(lowered: &Lowered, chip: &Chip, format: Format, folder: PathBuf, root: &Path, have: Option<&Path>) -> Added {
    let (nets, unnamed) = fpga::free_nets(lowered, &chip.reference);
    let mut ports: Vec<(String, String)> = Vec::new();
    for net in nets {
        // Small letters, so that it is no word of Verilog but by chance.
        let mut port = word(&net).to_lowercase();
        if RESERVED.contains(&port.as_str()) || ports.iter().any(|other| other.0 == port) {
            port += &format!("_{}", ports.len());
        }
        ports.push((port, net));
    }
    let source = have.map_or_else(|| folder.join("top.v"), Path::to_path_buf);
    let mut code = format!("fpga {} {{\n    source \"{}\"\n", chip.name, written(&source, root));
    if have.is_none() {
        code += "    top top\n";
    }
    for (port, net) in &ports {
        _ = writeln!(code, "    port {port} = {net}");
    }
    code += "}";
    let pins = format!("build/{}.{}", chip.reference, format.extension());
    let list: Vec<String> = ports.iter().map(|(port, net)| format!("    input wire {port}  // {net}")).collect();
    // The comma goes before the comment.
    let last = list.len().saturating_sub(1);
    let list: Vec<String> =
        list.iter().enumerate().map(|(at, line)| if at < last { line.replacen("  //", ",  //", 1) } else { line.clone() }).collect();
    let top = format!(
        "// The design of {}. All ports are inputs, so that nothing drives the board\n// yet: make those outputs that this is to drive. \
         Their pins are in\n// {pins}, which Circuitwright writes when it builds.\nmodule top (\n{}\n);\nendmodule\n",
        chip.name,
        list.join("\n"),
    );
    let files = if have.is_some() { Vec::new() } else { vec![(source, top)] };
    let mut told = format!("Build writes the pins of {} to {pins}", chip.name);
    if unnamed > 0 {
        told += &format!(". {unnamed} of its nets have no name, and no port: name them in the code");
    }
    Added { code, files, told }
}

/// The words of Verilog that a net is likely to be called.
const RESERVED: [&str; 12] =
    ["input", "output", "inout", "wire", "reg", "event", "strong", "weak", "signed", "small", "large", "time"];

/// Takes the program of a chip out of the code; its files stay. Gives how
/// many tests still name it.
pub fn remove(editor: &mut Editor, document: &Document, chip: &Chip) -> usize {
    let is_it = |name: &str| name == chip.name || name == chip.reference;
    let mut tests = 0;
    for item in &document.items {
        match item {
            Item::Firmware(firmware) if is_it(&firmware.part.name) => editor.delete(firmware.span),
            Item::Fpga(fpga) if is_it(&fpga.part.name) => editor.delete(fpga.span),
            Item::Test(test) if needs(test, &is_it) => tests += 1,
            _ => {}
        }
    }
    tests
}

/// Whether a test asks for something of a program.
fn needs(test: &TestBlock, is_it: &dyn Fn(&str) -> bool) -> bool {
    let check = |check: &cw_lang::ast::Check| matches!(check.kind, TestKind::Console | TestKind::Bus | TestKind::Running) && is_it(&check.target);
    let action = |action: &cw_lang::ast::Action| matches!(&action.kind, ActionKind::Send { part, .. } if is_it(&part.name));
    test.steps.iter().any(|step| match step {
        Step::Check(one) => check(one),
        Step::Act(one) => action(one),
        Step::Await(event) => check(&event.check) || event.actions.iter().any(action),
    })
}

/// Writes the files to start from, never over one that is there.
pub fn write(root: &Path, files: &[(PathBuf, String)]) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    for (file, text) in files {
        let path = root.join(file);
        let failed = |error: std::io::Error| format!("Cannot write {}: {error}", path.display());
        std::fs::create_dir_all(path.parent().unwrap_or(root)).map_err(failed)?;
        let mut new = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(failed)?;
        std::io::Write::write_all(&mut new, text.as_bytes()).map_err(failed)?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_is_known_by_its_names() {
        let old = ["MCU_RaspberryPi:RP2040", "MCU_Module:RaspberryPi_Pico", "MCU_Module:RaspberryPi_Pico_W", "elec-part:pico"];
        assert!(old.iter().all(|id| micro(id, "") == Some(Family::Rp2040)));
        let new = ["MCU_RaspberryPi:RP2354A", "elec-part:pico2", "X:RaspberryPi_Pico_2", "X:RaspberryPi_Pico_2_W"];
        assert!(new.iter().all(|id| micro(id, "") == Some(Family::Rp2350)));
        assert_eq!(micro("elec-part:mcu", "RP2350A"), Some(Family::Rp2350));
        assert_eq!(micro("Connector:Molex_PicoBlade", "picofarad"), None);
        assert_eq!(["GPIO26/ADC0", "GPIO4", "GP7", "GPOUT", "SWD"].map(gpio), [Some(26), Some(4), Some(7), None, None]);
    }

    #[test]
    fn a_net_becomes_a_word() {
        assert_eq!(["led", "USB-D+", "3V3"].map(word), ["led", "USB_D_", "_3V3"]);
    }
}

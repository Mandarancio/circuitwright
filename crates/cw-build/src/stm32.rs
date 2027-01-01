//! A program for an STM32 to start from. It needs the Arm compiler alone: a
//! start, the few registers that it uses, and the pins by the nets of the
//! board. Most go on with ST's drivers, in a project of STM32CubeMX.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use cw_cosim::stm32;
use cw_doc::Lowered;

use crate::program::{Added, Chip, pins, written};

/// Where a family has what the program uses.
struct Family {
    core: &'static str,
    /// Of its own oscillator, which it starts with.
    hertz: u32,
    gpio: u32,
    /// The register that switches the ports on, and the bit of port A.
    ports: (u32, u8),
    /// For the first two serial ports: where each is, and its switch.
    uarts: [(u32, u32, u8); 2],
    /// The status, the speed, the control and the data of a serial port.
    registers: [u32; 4],
    /// What turns it on, for sending.
    begin: u32,
}

const USART2: u32 = 0x4000_4400;
const OLD: [u32; 4] = [0, 8, 12, 4];
const NEW: [u32; 4] = [0x1c, 12, 0, 0x28];

fn family(name: &str) -> Family {
    let rcc = 0x4002_1000;
    match name {
        "f0" => Family {
            core: "cortex-m0",
            hertz: 8_000_000,
            gpio: 0x4800_0000,
            ports: (rcc + 0x14, 17),
            uarts: [(0x4001_3800, rcc + 0x18, 14), (USART2, rcc + 0x1c, 17)],
            registers: NEW,
            begin: 1 | 1 << 3,
        },
        "f1" => Family {
            core: "cortex-m3",
            hertz: 8_000_000,
            gpio: 0x4001_0800,
            ports: (rcc + 0x18, 2),
            uarts: [(0x4001_3800, rcc + 0x18, 14), (USART2, rcc + 0x1c, 17)],
            registers: OLD,
            begin: 1 << 13 | 1 << 3,
        },
        "f4" => Family {
            core: "cortex-m4",
            hertz: 16_000_000,
            gpio: 0x4002_0000,
            ports: (0x4002_3830, 0),
            uarts: [(0x4001_1000, 0x4002_3844, 4), (USART2, 0x4002_3840, 17)],
            registers: OLD,
            begin: 1 << 13 | 1 << 3,
        },
        "l0" => Family {
            core: "cortex-m0plus",
            hertz: 2_097_000,
            gpio: 0x5000_0000,
            ports: (rcc + 0x2c, 0),
            uarts: [(0x4001_3800, rcc + 0x34, 14), (USART2, rcc + 0x38, 17)],
            registers: NEW,
            begin: 1 | 1 << 3,
        },
        "l4" => Family {
            core: "cortex-m4",
            hertz: 4_000_000,
            gpio: 0x4800_0000,
            ports: (rcc + 0x4c, 0),
            uarts: [(0x4001_3800, rcc + 0x60, 14), (USART2, rcc + 0x58, 17)],
            registers: NEW,
            begin: 1 | 1 << 3,
        },
        "g4" => Family {
            core: "cortex-m4",
            hertz: 16_000_000,
            gpio: 0x4800_0000,
            ports: (rcc + 0x4c, 0),
            uarts: [(0x4001_3800, rcc + 0x60, 14), (USART2, rcc + 0x58, 17)],
            registers: NEW,
            begin: 1 | 1 << 3,
        },
        "h7" => Family {
            core: "cortex-m7",
            hertz: 64_000_000,
            gpio: 0x5802_0000,
            ports: (0x5802_44e0, 0),
            uarts: [(0x4001_1000, 0x5802_44f0, 4), (USART2, 0x5802_44e8, 17)],
            registers: NEW,
            begin: 1 | 1 << 3,
        },
        _ => Family {
            core: "cortex-m0plus",
            hertz: 16_000_000,
            gpio: 0x5000_0000,
            ports: (rcc + 0x34, 0),
            uarts: [(0x4001_3800, rcc + 0x40, 14), (USART2, rcc + 0x3c, 17)],
            registers: NEW,
            begin: 1 | 1 << 3,
        },
    }
}

const START: &str = "// What the chip does before main: its table of interrupts, and the variables.
extern unsigned from_flash, data_begin, data_end, bss_begin, bss_end, stack_top;
int main(void);

void start(void) {
    const unsigned *from = &from_flash;
    for (unsigned *to = &data_begin; to < &data_end;) {
        *to++ = *from++;
    }
    for (unsigned *to = &bss_begin; to < &bss_end;) {
        *to++ = 0;
    }
    main();
    while (1) {
    }
}

static void stuck(void) {
    while (1) {
    }
}

// Those of the chip's parts come after these 16, in the order of its manual.
__attribute__((section(\".vectors\"), used)) static void *const vectors[] = {
    &stack_top, start, stuck, stuck, stuck, stuck, stuck, 0, 0, 0, 0, stuck, stuck, 0, stuck, stuck,
};
";

/// The registers for the pins, which an F1 has in its own way.
fn header(chip: &str, of: &Family, is_f1: bool) -> String {
    let (enable, first) = of.ports;
    let mut text = format!(
        "// The registers of an {chip} that main.c uses. Its manual has all of them, and\n// so have ST's own headers.\n#pragma once\n\n\
         #define REG(at) (*(volatile unsigned *)(at))\n#define PORT(port) ({:#010x}u + 0x400u * (port))\n\n",
        of.gpio
    );
    let output = match is_f1 {
        true => "    volatile unsigned *how = &REG(PORT(port) + 4 * (pin / 8));\n    *how = (*how & ~(15u << pin % 8 * 4)) | 2u << pin % 8 * 4;\n",
        false => "    REG(PORT(port)) = (REG(PORT(port)) & ~(3u << 2 * pin)) | 1u << 2 * pin;\n",
    };
    let input = match is_f1 {
        true => {
            "    volatile unsigned *how = &REG(PORT(port) + 4 * (pin / 8));\n    *how = (*how & ~(15u << pin % 8 * 4)) | 8u << pin % 8 * 4;\n    \
             REG(PORT(port) + 0x10) = 1u << pin;\n"
        }
        false => {
            "    REG(PORT(port)) &= ~(3u << 2 * pin);\n    REG(PORT(port) + 0x0c) = (REG(PORT(port) + 0x0c) & ~(3u << 2 * pin)) | 1u << 2 * pin;\n"
        }
    };
    _ = write!(
        text,
        "// A pin is its port, from 0 for A, and its number, as pins.h has them.\nstatic inline void output(unsigned port, unsigned pin) {{\n    \
         REG({enable:#010x}) |= 1u << ({first} + port);\n{output}}}\n\n\
         // With its pull-up.\nstatic inline void input(unsigned port, unsigned pin) {{\n    REG({enable:#010x}) |= 1u << ({first} + port);\n{input}}}\n\n\
         static inline void set(unsigned port, unsigned pin, int high) {{\n    REG(PORT(port) + {set}) = 1u << (high ? pin : pin + 16);\n}}\n\n\
         static inline int is_high(unsigned port, unsigned pin) {{\n    return REG(PORT(port) + {seen}) >> pin & 1;\n}}\n",
        set = if is_f1 { "0x10" } else { "0x18" },
        seen = if is_f1 { "0x08" } else { "0x10" },
    );
    text
}

/// The serial port that sends on `pin`.
fn serial(of: &Family, is_f1: bool, (unit, pin, function): (u8, u8, u8)) -> String {
    let (at, enable, bit) = of.uarts[usize::from(unit) - 1];
    let [status, speed, control, data] = of.registers;
    let (port, number) = (pin / 16, u32::from(pin % 16));
    let (ports, first) = of.ports;
    let gpio = of.gpio + 0x400 * u32::from(port);
    let pin_to_it = match is_f1 {
        true => {
            let how = gpio + 4 * (number / 8);
            format!("    REG({how:#010x}) = (REG({how:#010x}) & ~(15u << {0})) | 10u << {0};\n", number % 8 * 4)
        }
        false => format!(
            "    REG({:#010x}) |= {function}u << {};\n    REG({gpio:#010x}) = (REG({gpio:#010x}) & ~(3u << {two})) | 2u << {two};\n",
            gpio + 0x20 + 4 * (number / 8),
            number % 8 * 4,
            two = 2 * number
        ),
    };
    format!(
        "// The console: USART{unit} at 115200 baud, on P{}{number}.\nstatic void begin(void) {{\n    REG({ports:#010x}) |= 1u << {};\n    \
         REG({enable:#010x}) |= 1u << {bit};\n{pin_to_it}    REG({:#010x}) = {};\n    REG({:#010x}) = {:#x};\n}}\n\n\
         static void say(const char *text) {{\n    for (; *text; text++) {{\n        while (!(REG({:#010x}) & 1u << 7)) {{\n        }}\n        \
         REG({:#010x}) = *text;\n    }}\n}}\n\n",
        (b'A' + port) as char,
        first + port,
        at + speed,
        (of.hertz + 57_600) / 115_200,
        at + control,
        of.begin,
        at + status,
        at + data,
    )
}

/// A program for `chip`, which knows the nets on its pins.
pub(crate) fn firmware(lowered: &Lowered, chip: &Chip, kind: stm32::Chip, folder: PathBuf, root: &Path) -> Added {
    let (of, is_f1, (flash, ram)) = (family(kind.family()), kind.family() == "f1", kind.sizes());
    let number = |name: &str| kind.pin(name).map(|(pin, _)| pin);
    let named = pins(lowered, chip, &number);
    let mut words = format!("// The pins of {} by the nets of the board. Written once, by Circuitwright.\n#pragma once\n\n", chip.name);
    for (word, net, pin) in &named {
        // Writing into a string cannot fail.
        _ = writeln!(words, "#define {word} {}, {}  // {net}, P{}{1}", pin / 16, pin % 16, (b'A' + pin / 16) as char);
    }
    // On a pin that this package has, and for which the board has nothing else.
    let symbol = lowered.netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == chip.reference);
    let drawn = symbol.and_then(|symbol| lowered.library.iter().find(|kind| kind.lib_id == symbol.lib_id));
    let has = |pin: u8| drawn.is_some_and(|drawn| drawn.pins.iter().any(|known| number(&known.name) == Some(pin)));
    let net = |pin: u8| named.iter().find(|(_, _, known)| *known == pin).map(|(_, net, _)| net.to_uppercase());
    let consoles: Vec<_> = kind.consoles().into_iter().filter(|(_, pin, _)| has(*pin)).collect();
    let wired = consoles.iter().find(|(_, pin, _)| net(*pin).is_some_and(|net| net.contains("TX")));
    let console = wired.or_else(|| consoles.iter().find(|(_, pin, _)| net(*pin).is_none()));
    let main = format!(
        "#include \"chip.h\"\n#include \"pins.h\"\n\n{}int main(void) {{\n{}    // For example, with a net called lamp: output(PIN_LAMP); set(PIN_LAMP, 1);\n    \
         while (1) {{\n    }}\n}}\n",
        console.map_or(String::new(), |console| serial(&of, is_f1, *console)),
        if console.is_some() { "    begin();\n    say(\"ready\\n\");\n" } else { "" },
    );
    let layout = format!(
        "/* The memory of an {} with {flash} KB of flash. */\nENTRY(start)\nMEMORY {{\n    FLASH (rx) : ORIGIN = 0x08000000, LENGTH = {flash}K\n    \
         RAM (rwx) : ORIGIN = 0x20000000, LENGTH = {ram}K\n}}\nstack_top = ORIGIN(RAM) + LENGTH(RAM);\nSECTIONS {{\n    \
         .text : {{ KEEP(*(.vectors)) *(.text*) *(.rodata*) . = ALIGN(4); }} > FLASH\n    from_flash = LOADADDR(.data);\n    \
         .data : {{ data_begin = .; *(.data*) . = ALIGN(4); data_end = .; }} > RAM AT > FLASH\n    \
         .bss (NOLOAD) : {{ bss_begin = .; *(.bss*) *(COMMON) . = ALIGN(4); bss_end = .; }} > RAM\n}}\n",
        kind.name()
    );
    let build = format!(
        "# With arm-none-eabi-gcc, in this folder:\n#   cmake -B build && cmake --build build\n\
         cmake_minimum_required(VERSION 3.13)\nset(CMAKE_SYSTEM_NAME Generic)\nset(CMAKE_C_COMPILER arm-none-eabi-gcc)\n\
         set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)\nproject(app C)\n\
         # As the chip starts: {} MHz, by its own oscillator.\n\
         add_compile_options(-mcpu={} -mthumb -Os -Wall -ffreestanding -fno-tree-loop-distribute-patterns)\n\
         add_link_options(-mcpu={1} -mthumb -nostartfiles -nostdlib -T ${{CMAKE_SOURCE_DIR}}/chip.ld)\n\
         add_executable(app main.c start.c)\ntarget_link_libraries(app gcc)\nset_target_properties(app PROPERTIES SUFFIX .elf)\n",
        of.hertz / 1_000_000,
        of.core,
    );
    let shown = written(&folder, root);
    let files = [
        ("main.c", main),
        ("pins.h", words),
        ("chip.h", header(kind.name(), &of, is_f1)),
        ("start.c", START.to_string()),
        ("chip.ld", layout),
        ("CMakeLists.txt", build),
    ];
    Added {
        code: format!("firmware {} \"{shown}/build/app.elf\"", chip.name),
        files: files.into_iter().map(|(name, text)| (folder.join(name), text)).collect(),
        told: format!("Build {shown} with the Arm compiler; then {} runs it, live and in the tests", chip.name),
    }
}

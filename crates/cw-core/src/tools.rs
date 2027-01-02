//! The other programs that ours calls: where each is, whether it is there,
//! and how it is installed. The user's settings say where those are that are
//! not found by themselves.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{PoisonError, RwLock};

/// What there is of one tool.
#[derive(Debug, PartialEq)]
pub struct Tool {
    /// As in the settings.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is called for.
    pub purpose: &'static str,
    /// The program, or a file within the folder when it is one.
    pub program: &'static str,
    /// Whether it is a folder, not a program.
    pub is_folder: bool,
    /// The oldest version that will do.
    pub least: Option<(u32, u32)>,
    pub site: &'static str,
    /// By the manager of packages, the words after its command.
    packages: &'static [(&'static str, &'static str)],
}

const fn program(id: &'static str, name: &'static str, purpose: &'static str, program: &'static str) -> Tool {
    Tool { id, name, purpose, program, is_folder: false, least: None, site: "", packages: &[] }
}

pub const NGSPICE: &str = "ngspice";
pub const KICAD: &str = "kicad";
pub const POPPLER: &str = "poppler";
pub const VERILATOR: &str = "verilator";
pub const GHDL: &str = "ghdl";
pub const YOSYS: &str = "yosys";
pub const NEXTPNR_ICE40: &str = "nextpnr-ice40";
pub const NEXTPNR_ECP5: &str = "nextpnr-ecp5";
/// That of Cologne Chip's GateMate and of Gowin.
pub const NEXTPNR_HIMBAECHEL: &str = "nextpnr-himbaechel";
/// The same program, built for AMD's 7 series.
pub const OPENXC7: &str = "openxc7";
pub const MAKE: &str = "make";
pub const COMPILER: &str = "cxx";
pub const CMAKE: &str = "cmake";
pub const ARM: &str = "arm";
pub const PICO_SDK: &str = "pico-sdk";
pub const AVR: &str = "avr";
pub const SIMAVR: &str = "simavr";
pub const RENODE: &str = "renode";
pub const ESP_EMU: &str = "esp-emu";
pub const ARDUINO: &str = "arduino-cli";
pub const ARDUINO_ESP32: &str = "arduino-esp32";
pub const ESP_IDF: &str = "esp-idf";
pub const OLLAMA: &str = "ollama";
pub const CARGO: &str = "cargo";
pub const CLANGD: &str = "clangd";
pub const RUST_ANALYZER: &str = "rust-analyzer";
pub const VERIBLE: &str = "verible";
pub const VHDL_LS: &str = "vhdl-ls";

pub const TOOLS: [Tool; 28] = [
    Tool {
        site: "https://ngspice.sourceforge.io/download.html",
        packages: &[("pacman", "ngspice"), ("apt", "ngspice"), ("dnf", "ngspice"), ("zypper", "ngspice"), ("brew", "ngspice")],
        ..program(NGSPICE, "ngspice", "Simulates circuits, and runs their tests", "ngspice")
    },
    Tool {
        least: Some((10, 0)),
        site: "https://www.kicad.org/download/",
        packages: &[
            ("pacman", "kicad kicad-library kicad-library-3d"),
            ("apt", "kicad"),
            ("dnf", "kicad kicad-packages3d"),
            ("zypper", "kicad"),
            ("brew", "--cask kicad"),
            ("winget", "KiCad.KiCad"),
        ],
        ..program(KICAD, "KiCad 10", "Its libraries of parts, Gerbers, the 3D view, and its own checks", "kicad-cli")
    },
    Tool {
        site: "https://poppler.freedesktop.org/",
        packages: &[("pacman", "poppler"), ("apt", "poppler-utils"), ("dnf", "poppler-utils"), ("zypper", "poppler-tools"), ("brew", "poppler")],
        ..program(POPPLER, "Poppler", "Reads data sheets", "pdftotext")
    },
    Tool {
        least: Some((5, 0)),
        site: "https://verilator.org/guide/latest/install.html",
        packages: &[("pacman", "verilator"), ("apt", "verilator"), ("dnf", "verilator"), ("zypper", "verilator"), ("brew", "verilator")],
        ..program(VERILATOR, "Verilator", "Makes a program of an FPGA's design in Verilog, to run it on the circuit", "verilator")
    },
    Tool {
        least: Some((3, 0)),
        site: "https://github.com/ghdl/ghdl/releases",
        packages: &[("apt", "ghdl"), ("dnf", "ghdl"), ("brew", "--cask ghdl")],
        ..program(GHDL, "GHDL", "Reads an FPGA's design in VHDL", "ghdl")
    },
    Tool {
        site: "https://github.com/YosysHQ/oss-cad-suite-build/releases",
        packages: &[("pacman", "yosys"), ("apt", "yosys"), ("dnf", "yosys"), ("zypper", "yosys"), ("brew", "yosys")],
        ..program(YOSYS, "Yosys", "Makes logic cells of an FPGA's design, for its timing", "yosys")
    },
    Tool {
        site: "https://github.com/YosysHQ/oss-cad-suite-build/releases",
        packages: &[("apt", "nextpnr-ice40"), ("dnf", "nextpnr")],
        ..program(NEXTPNR_ICE40, "nextpnr for iCE40", "Finds how fast a design is on Lattice's iCE40", "nextpnr-ice40")
    },
    Tool {
        site: "https://github.com/YosysHQ/oss-cad-suite-build/releases",
        packages: &[("apt", "nextpnr-ecp5"), ("dnf", "nextpnr")],
        ..program(NEXTPNR_ECP5, "nextpnr for ECP5", "Finds how fast a design is on Lattice's ECP5", "nextpnr-ecp5")
    },
    Tool {
        site: "https://github.com/YosysHQ/oss-cad-suite-build/releases",
        ..program(NEXTPNR_HIMBAECHEL, "nextpnr for GateMate and Gowin", "Finds how fast a design is on Cologne Chip's GateMate and on Gowin's FPGAs", "nextpnr-himbaechel")
    },
    Tool {
        site: "https://github.com/openXC7/toolchain-nix",
        ..program(OPENXC7, "openXC7", "Finds how fast a design is on AMD's 7 series: a nextpnr-himbaechel built for these", "nextpnr-himbaechel")
    },
    Tool {
        site: "https://www.gnu.org/software/make/",
        packages: &[("pacman", "make"), ("apt", "make"), ("dnf", "make"), ("zypper", "make"), ("brew", "make")],
        ..program(MAKE, "make", "Builds what Verilator writes", "make")
    },
    Tool {
        site: "https://gcc.gnu.org/",
        packages: &[("pacman", "gcc"), ("apt", "g++"), ("dnf", "gcc-c++"), ("zypper", "gcc-c++"), ("brew", "gcc")],
        ..program(COMPILER, "C++ compiler", "Compiles what Verilator writes", "c++")
    },
    Tool {
        site: "https://cmake.org/download/",
        packages: &[("pacman", "cmake"), ("apt", "cmake"), ("dnf", "cmake"), ("zypper", "cmake"), ("brew", "cmake"), ("winget", "Kitware.CMake")],
        ..program(CMAKE, "CMake", "Builds firmware", "cmake")
    },
    Tool {
        site: "https://developer.arm.com/downloads/-/arm-gnu-toolchain-downloads",
        packages: &[
            ("pacman", "arm-none-eabi-gcc arm-none-eabi-newlib"),
            ("apt", "gcc-arm-none-eabi libnewlib-arm-none-eabi libstdc++-arm-none-eabi-newlib"),
            ("dnf", "arm-none-eabi-gcc-cs arm-none-eabi-gcc-cs-c++ arm-none-eabi-newlib"),
            ("brew", "--cask gcc-arm-embedded"),
            ("winget", "Arm.GnuArmEmbeddedToolchain"),
        ],
        ..program(ARM, "Arm GNU toolchain", "Compiles firmware for the RP2040, the RP2350 and STM32 chips", "arm-none-eabi-gcc")
    },
    Tool {
        is_folder: true,
        least: Some((2, 0)),
        site: "https://github.com/raspberrypi/pico-sdk",
        packages: &[],
        ..program(PICO_SDK, "Pico SDK", "The library that firmware for the RP2040 and the RP2350 is built with", "pico_sdk_init.cmake")
    },
    Tool {
        site: "https://www.nongnu.org/avr-libc/",
        packages: &[
            ("pacman", "avr-gcc avr-libc"),
            ("apt", "gcc-avr avr-libc"),
            ("dnf", "avr-gcc avr-gcc-c++ avr-libc"),
        ],
        ..program(AVR, "AVR compiler", "Compiles firmware for the ATmega chips", "avr-gcc")
    },
    Tool {
        is_folder: true,
        site: "https://github.com/buserror/simavr",
        // What it is made with: the packages of simavr itself are of 1.6,
        // which is too old.
        packages: &[("pacman", "libelf"), ("apt", "libelf-dev"), ("dnf", "elfutils-libelf-devel"), ("zypper", "libelf-devel")],
        ..program(SIMAVR, "simavr", "Runs the programs of ATmega chips", "simavr/sim/sim_avr.h")
    },
    Tool {
        least: Some((1, 17)),
        site: "https://github.com/renode/renode/releases/latest",
        packages: &[],
        ..program(RENODE, "Renode", "Runs the programs of STM32 chips", "renode")
    },
    Tool {
        least: Some((1, 7)),
        site: "https://github.com/espressif/esp-emulator/releases/latest",
        packages: &[],
        ..program(ESP_EMU, "esp-emu", "Runs the programs of ESP32 chips", "esp-emu")
    },
    Tool {
        least: Some((1, 0)),
        site: "https://arduino.github.io/arduino-cli/latest/installation/",
        packages: &[("pacman", "arduino-cli"), ("brew", "arduino-cli")],
        ..program(ARDUINO, "Arduino CLI", "Builds sketches, as those for ESP32 chips", "arduino-cli")
    },
    Tool {
        is_folder: true,
        least: Some((3, 0)),
        site: "https://docs.espressif.com/projects/arduino-esp32/en/latest/installing.html",
        packages: &[],
        ..program(ARDUINO_ESP32, "Arduino for ESP32", "Espressif's package for Arduino, with the compilers for its chips", "platform.txt")
    },
    Tool {
        is_folder: true,
        least: Some((5, 2)),
        site: "https://docs.espressif.com/projects/esp-idf/en/stable/esp32/get-started/",
        packages: &[],
        ..program(ESP_IDF, "ESP-IDF", "Espressif's own library and tools, for projects that are made with them", "tools/idf.py")
    },
    Tool {
        site: "https://ollama.com/download",
        packages: &[("pacman", "ollama"), ("dnf", "ollama"), ("brew", "ollama"), ("winget", "Ollama.Ollama")],
        ..program(OLLAMA, "Ollama", "Runs language models on this computer, for the assistant", "ollama")
    },
    Tool {
        site: "https://rustup.rs/",
        packages: &[("pacman", "rustup"), ("apt", "rustup"), ("dnf", "rustup"), ("brew", "rustup"), ("winget", "Rustlang.Rustup")],
        ..program(CARGO, "Cargo", "Builds firmware in Rust", "cargo")
    },
    Tool {
        least: Some((14, 0)),
        site: "https://clangd.llvm.org/installation",
        packages: &[("pacman", "clang"), ("apt", "clangd"), ("dnf", "clang-tools-extra"), ("winget", "LLVM.LLVM")],
        ..program(CLANGD, "clangd", "Knows C and C++, for the editor", "clangd")
    },
    Tool {
        site: "https://rust-analyzer.github.io/book/installation.html",
        packages: &[("pacman", "rust-analyzer"), ("dnf", "rust-analyzer"), ("brew", "rust-analyzer")],
        ..program(RUST_ANALYZER, "rust-analyzer", "Knows Rust, for the editor", "rust-analyzer")
    },
    Tool {
        site: "https://github.com/chipsalliance/verible/releases",
        ..program(VERIBLE, "Verible", "Knows Verilog and SystemVerilog, for the editor", "verible-verilog-ls")
    },
    Tool {
        site: "https://github.com/VHDL-LS/rust_hdl/releases",
        ..program(VHDL_LS, "VHDL language server", "Knows VHDL, for the editor", "vhdl_ls")
    },
];

/// What tools are for, each a guide to set them up by.
#[derive(Debug, PartialEq)]
pub struct Goal {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub tools: &'static [&'static str],
    /// Those of them of which one will do.
    pub either: &'static [&'static str],
    /// What to do once they are there.
    pub then: &'static str,
}

pub const GOALS: [Goal; 14] = [
    Goal {
        id: "simulation",
        name: "Simulation",
        about: "Voltages, curves, heat and tests of a circuit",
        tools: &[NGSPICE],
        either: &[],
        then: "Run simulates the circuit and its tests.",
    },
    Goal {
        id: "kicad",
        name: "KiCad",
        about: "All parts and footprints, Gerbers and the 3D view",
        tools: &[KICAD],
        either: &[],
        then: "The Parts view has KiCad's libraries, and \u{201c}Check with KiCad\u{201d} runs its checks.",
    },
    Goal {
        id: "firmware",
        name: "Firmware",
        about: "Building programs for the RP2040 and the RP2350",
        tools: &[CMAKE, ARM, PICO_SDK],
        either: &[],
        then: "The Live view builds the firmware of the project and runs it on the circuit.",
    },
    Goal {
        id: "avr",
        name: "AVR firmware",
        about: "Programs for the ATmega chips and the Arduino Uno",
        tools: &[CMAKE, AVR, MAKE, COMPILER, SIMAVR],
        either: &[],
        then: "The Live view and the tests run the program that a firmware line names.",
    },
    Goal {
        id: "stm32",
        name: "STM32 firmware",
        about: "Programs for ST's F0, F1, F4 and G0 chips",
        tools: &[CMAKE, ARM, RENODE],
        either: &[],
        then: "The Live view and the tests run the program that a firmware line names.",
    },
    Goal {
        id: "esp32",
        name: "ESP32 firmware",
        about: "Programs for Espressif's ESP32 chips",
        tools: &[ESP_EMU, ARDUINO, ARDUINO_ESP32],
        either: &[],
        then: "The Live view and the tests run the program that a firmware line names: the merged image, which Arduino builds of a sketch.",
    },
    Goal {
        id: "esp-idf",
        name: "ESP32 firmware with ESP-IDF",
        about: "Projects of ESP-IDF, in place of a sketch for Arduino",
        tools: &[ESP_EMU, ESP_IDF],
        either: &[],
        then: "Build makes the project and its merged image. Install ESP-IDF as its site says, with the tools for your chip: that is several gigabytes.",
    },
    Goal {
        id: "rust",
        name: "Rust firmware",
        about: "Building programs in Rust for the Picos and STM32 chips",
        tools: &[CARGO],
        either: &[],
        then: "Rust needs a library for each kind of chip, once:  rustup target add thumbv6m-none-eabi  for the RP2040. The Live view builds the project and runs it.",
    },
    Goal {
        id: "fpga",
        name: "FPGA designs",
        about: "Running a design in Verilog on the circuit",
        tools: &[VERILATOR, MAKE, COMPILER],
        either: &[],
        then: "The Live view and the tests run the design that an fpga block names.",
    },
    Goal {
        id: "vhdl",
        name: "FPGA designs in VHDL",
        about: "Running a design in VHDL on the circuit",
        tools: &[GHDL, VERILATOR, MAKE, COMPILER],
        either: &[],
        then: "GHDL makes Verilog of a design in VHDL, and the rest is as for one in Verilog.",
    },
    Goal {
        id: "timing",
        name: "FPGA timing",
        about: "Whether a design is fast enough on its FPGA",
        tools: &[VERILATOR, YOSYS, NEXTPNR_ICE40, NEXTPNR_ECP5, NEXTPNR_HIMBAECHEL, OPENXC7],
        either: &[NEXTPNR_ICE40, NEXTPNR_ECP5, NEXTPNR_HIMBAECHEL, OPENXC7],
        then: "\u{201c}Check the timing of the FPGA\u{201d} tells the fastest clock. Of the nextpnr only the one for your FPGA is needed.",
    },
    Goal {
        id: "languages",
        name: "Help with the code",
        about: "Completion, errors and definitions in C, Rust, Verilog and VHDL",
        tools: &[CLANGD, RUST_ANALYZER, VERIBLE, VHDL_LS],
        either: &[CLANGD, RUST_ANALYZER, VERIBLE, VHDL_LS],
        then: "The editor asks them by itself. You need only those for the languages that you write; Settings, Languages has them all.",
    },
    Goal {
        id: "datasheets",
        name: "Data sheets",
        about: "Reading rules and parts from a PDF",
        tools: &[POPPLER],
        either: &[],
        then: "The Parts view learns rules from a part's data sheet, and the assistant reads them.",
    },
    Goal {
        id: "assistant",
        name: "Assistant",
        about: "A language model on this computer, to ask and to help",
        tools: &[OLLAMA],
        either: &[],
        then: "Now it needs a model, which the settings of the Assistant view fetch. A server elsewhere needs no Ollama: give its address there.",
    },
];

impl Goal {
    /// Its tools that are still to be had, when `is_there` tells of those
    /// that are there.
    pub fn missing(&self, is_there: impl Fn(&str) -> bool) -> Vec<&'static str> {
        let has_one = self.either.iter().any(|id| is_there(id));
        self.tools.iter().copied().filter(|id| !(is_there(id) || has_one && self.either.contains(id))).collect()
    }
}

pub fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.id == id)
}

/// Where the user says that tools are.
static CHOSEN: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// Takes the places from the user's settings, by the ids of the tools.
pub fn choose(places: BTreeMap<String, String>) {
    *CHOSEN.write().unwrap_or_else(PoisonError::into_inner) = places;
}

fn chosen(id: &str) -> Option<String> {
    let chosen = CHOSEN.read().unwrap_or_else(PoisonError::into_inner);
    chosen.get(id).map(|place| place.trim().to_string()).filter(|place| !place.is_empty())
}

/// Whether the user says where a tool is.
pub fn is_chosen(id: &str) -> bool {
    chosen(id).is_some()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

pub fn expand(place: &str) -> PathBuf {
    match (place.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(place),
    }
}

/// A program by its name, where the system looks and where installers put
/// them: a window started from a menu may not have the shell's `PATH`.
fn on_path(name: &str) -> Option<PathBuf> {
    all_on_path(name).next()
}

fn all_on_path(name: &str) -> impl Iterator<Item = PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    folders.extend(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].map(PathBuf::from));
    folders.extend(home().map(|home| home.join(".local/bin")));
    // As its guide unpacks it.
    folders.extend(home().map(|home| home.join("renode")).filter(|_| name == "renode"));
    folders.extend(home().map(|home| home.join("esp-emu")).filter(|_| name == "esp-emu"));
    folders.extend(home().map(|home| home.join("arduino-cli")).filter(|_| name == "arduino-cli"));
    if name == "yosys" || name.starts_with("nextpnr-") {
        folders.push("/opt/oss-cad-suite/bin".into());
        folders.extend(home().map(|home| home.join("oss-cad-suite/bin")));
    }
    folders.push("/Applications/KiCad/KiCad.app/Contents/MacOS".into());
    folders.push("C:\\Program Files\\KiCad\\10.0\\bin".into());
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    // Not one in the folder that we happen to be in.
    let mut seen = std::collections::BTreeSet::new();
    folders.into_iter().filter(|folder| folder.is_absolute()).map(move |folder| folder.join(&file)).filter(move |file| file.is_file() && seen.insert(file.clone()))
}

/// Where an installed simavr has its headers, within its folder.
const INSTALLED: &str = "include/simavr/sim_avr.h";

/// Whether the folder of a tool is this one.
fn is_folder_of(tool: &Tool, place: &Path) -> bool {
    // Before 1.8 it has no switch for all pull-ups, and its converter tells less.
    let is_new = || std::fs::read_to_string(place.join("include/simavr/avr_ioport.h")).is_ok_and(|text| text.contains("pud"));
    place.join(tool.program).is_file() || tool.id == SIMAVR && place.join(INSTALLED).is_file() && is_new()
}

/// The folder of a tool that is one, where it usually is.
fn usual_folder(tool: &Tool) -> Option<PathBuf> {
    let home = home()?;
    if tool.id == SIMAVR {
        let named = std::env::var_os("SIMAVR_PATH").map(PathBuf::from);
        let places = [home.join("simavr"), "/usr".into(), "/usr/local".into(), "/opt/homebrew".into()];
        return named.into_iter().chain(places).find(|place| is_folder_of(tool, place));
    }
    if tool.id == ARDUINO_ESP32 {
        let named = std::env::var_os("ARDUINO_DIRECTORIES_DATA").map(PathBuf::from);
        let windows = std::env::var_os("LOCALAPPDATA").map(|folder| Path::new(&folder).join("Arduino15"));
        let places = named.into_iter().chain([home.join(".arduino15"), home.join("Library/Arduino15")]).chain(windows);
        // Each version has a folder of its own.
        return places.into_iter().find_map(|place| {
            let all = std::fs::read_dir(place.join("packages/esp32/hardware/esp32")).ok()?;
            all.flatten().map(|entry| entry.path()).filter(|place| is_folder_of(tool, place)).max()
        });
    }
    if tool.id == ESP_IDF {
        let named = std::env::var_os("IDF_PATH").map(PathBuf::from);
        // Its installer has a folder for each version, the latest last.
        let within = |folder: PathBuf| {
            let mut all: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path().join("esp-idf")).collect();
            all.sort();
            all.into_iter().rev()
        };
        let places = named.into_iter().chain([home.join("esp/esp-idf"), home.join("esp-idf")]);
        return places.chain(within(home.join(".espressif"))).chain(within(home.join("esp"))).find(|place| is_folder_of(tool, place));
    }
    let mut places: Vec<PathBuf> = std::env::var_os("PICO_SDK_PATH").map(PathBuf::from).into_iter().collect();
    places.extend([home.join("pico-sdk"), home.join("pico/pico-sdk"), "/usr/share/pico-sdk".into(), "/opt/pico-sdk".into()]);
    // As the extension for VS Code has them, the latest last.
    let mut others: Vec<PathBuf> =
        std::fs::read_dir(home.join(".pico-sdk/sdk")).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    others.sort();
    places.extend(others.pop());
    places.into_iter().find(|place| place.join(tool.program).is_file())
}

/// Where a tool is, or none when it is not found.
pub fn place(id: &str) -> Option<PathBuf> {
    let tool = tool(id)?;
    match (chosen(id), tool.is_folder) {
        (Some(place), true) => Some(expand(&place)).filter(|place| is_folder_of(tool, place)),
        (Some(place), false) if place.contains(['/', '\\']) => {
            let place = expand(&place);
            // The folder that it is in will do as well.
            let within = place.join(format!("{}{}", tool.program, std::env::consts::EXE_SUFFIX));
            [place, within].into_iter().find(|place| place.is_file())
        }
        // One named with its version, `ngspice-47`, may be here without.
        (Some(name), false) => {
            let is_versioned = name.strip_prefix(tool.program).is_some_and(|rest| rest.starts_with('-'));
            on_path(&name).or_else(|| on_path(tool.program).filter(|_| is_versioned))
        }
        (None, true) => usual_folder(tool),
        (None, false) if tool.program == HIMBAECHEL => several(id).into_iter().next(),
        (None, false) => on_path(tool.program),
    }
}

const HIMBAECHEL: &str = "nextpnr-himbaechel";

/// All of the kind of nextpnr that there are, of which each is built for some
/// makers alone: that of the settings, or else first the one that openXC7 has.
fn several(id: &str) -> Vec<PathBuf> {
    if is_chosen(id) {
        return place(id).into_iter().collect();
    }
    let own = home().map(|home| home.join("openxc7/bin").join(format!("{HIMBAECHEL}{}", std::env::consts::EXE_SUFFIX)));
    let (first, last) = if id == OPENXC7 { (own, None) } else { (None, own) };
    let (first, last) = [first, last].map(|one| one.filter(|file| file.is_file())).into();
    let mut all: Vec<PathBuf> = first.into_iter().collect();
    all.extend(all_on_path(HIMBAECHEL));
    all.extend(last);
    let mut seen = std::collections::BTreeSet::new();
    all.retain(|file| seen.insert(file.clone()));
    all
}

/// What keeps a program from starting, when it is that a library of the
/// system is missing or of another version.
fn lacks_library(text: &str) -> Option<String> {
    let line = text.lines().find(|line| line.contains("error while loading shared libraries") || line.contains("Library not loaded"))?;
    let what = line.split("libraries: ").nth(1).unwrap_or(line);
    Some(format!("it does not start, for the system has changed since it was built: {}", what.trim()))
}

/// The nextpnr for the FPGAs of a `maker`, `xilinx`, `gatemate` or `gowin`, by
/// the tool's id: the first that starts and knows these. Else why not.
pub fn himbaechel(id: &str, maker: &str) -> Result<PathBuf, String> {
    let name = tool(id).map_or(id, |tool| tool.name);
    let mut why = None;
    for place in several(id) {
        let done = Command::new(&place).arg("--list-uarch").stdin(Stdio::null()).output();
        let text = done.map(|done| [done.stdout, done.stderr].concat()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        if text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word == maker) {
            return Ok(place);
        }
        let told = lacks_library(&text).unwrap_or_else(|| "it is built for other FPGAs".into());
        why = why.or(Some(format!("{}: {told}", place.display())));
    }
    Err(match why {
        Some(why) => format!("{name}, which the timing of an FPGA needs, does not run: {why}. See Settings, Tools"),
        None => format!("{name}, which the timing of an FPGA needs, is not found: see Settings, Tools"),
    })
}

/// A program that the settings name, by its path or as it is called.
pub fn find(name: &str) -> Option<PathBuf> {
    match name.contains(['/', '\\']) {
        true => Some(expand(name)).filter(|place| place.is_file()),
        false => on_path(name),
    }
}

/// What to call a tool by. One that is not found keeps its name, for the
/// caller to fail as it always has.
pub fn program_of(id: &str) -> PathBuf {
    place(id).unwrap_or_else(|| chosen(id).or(tool(id).map(|tool| tool.program.to_string())).unwrap_or_default().into())
}

pub fn command(id: &str) -> Command {
    Command::new(program_of(id))
}

/// Another program of the same tool, from the same folder: `pdftoppm`.
pub fn sibling(id: &str, name: &str) -> Command {
    let beside = place(id).map(|place| place.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
    Command::new(beside.filter(|file| file.is_file()).unwrap_or_else(|| name.into()))
}

/// The files that ngspice's library may be, the likeliest first. It comes with
/// KiCad, and with ngspice itself on some systems.
pub fn ngspice_library() -> Vec<PathBuf> {
    if let Some(own) = std::env::var_os("CIRCUITWRIGHT_LIBNGSPICE") {
        return vec![own.into()];
    }
    let names: &[&str] = if cfg!(windows) {
        &["ngspice.dll", "libngspice-0.dll"]
    } else if cfg!(target_os = "macos") {
        &["libngspice.0.dylib", "libngspice.dylib"]
    } else {
        &["libngspice.so.0", "libngspice.so"]
    };
    let programs = [NGSPICE, KICAD].into_iter().filter_map(place);
    let folders = programs.flat_map(|program| {
        let beside = program.parent().map(Path::to_path_buf).unwrap_or_default();
        [beside.join("../lib"), beside.join("../PlugIns/sim"), beside]
    });
    let near: Vec<PathBuf> = folders.flat_map(|folder| names.iter().map(move |name| folder.join(name))).filter(|file| file.is_file()).collect();
    // By its name alone the system finds it.
    near.into_iter().chain(names.iter().map(PathBuf::from)).collect()
}

/// How to get that library.
pub const NO_LIBRARY: &str = "nets marked `analog` need ngspice's library, libngspice: it comes with KiCad and with ngspice on Arch, \
    and is the package libngspice0 on Debian and Ubuntu, and libngspice on Fedora";

/// How it stands with a tool.
#[derive(Debug, Clone, PartialEq)]
pub enum Standing {
    /// Where it is, and its version, when it tells one.
    There { place: PathBuf, version: Option<String> },
    /// It is there, but does not do, and why.
    Unfit { place: PathBuf, why: String },
    Missing,
    /// It is not where the settings say.
    Astray(String),
}

impl Standing {
    pub fn is_there(&self) -> bool {
        matches!(self, Standing::There { .. })
    }
}

/// The first number with a dot in it: `ngspice-44.2`, `Verilator 5.054 2026`.
fn version_in(text: &str) -> Option<String> {
    let words = text.split(|c: char| !c.is_ascii_digit() && c != '.').map(|word| word.trim_matches('.'));
    let (mut dotted, mut whole) = (None, None);
    for word in words.filter(|word| !word.is_empty()) {
        if word.contains('.') {
            dotted = dotted.or(Some(word));
        } else {
            whole = whole.or(Some(word));
        }
    }
    dotted.or(whole).map(str::to_string)
}

fn version_of(tool: &Tool, place: &Path) -> Result<Option<String>, String> {
    if tool.id == SIMAVR {
        return Ok(None);
    }
    if tool.id == ARDUINO_ESP32 {
        let text = std::fs::read_to_string(place.join(tool.program)).unwrap_or_default();
        return Ok(text.lines().find_map(|line| line.strip_prefix("version=")).map(|version| version.trim().to_string()));
    }
    if tool.is_folder {
        let (file, called, last) = match tool.id {
            ESP_IDF => ("tools/cmake/version.cmake", "IDF", "PATCH"),
            _ => ("pico_sdk_version.cmake", "PICO_SDK", "REVISION"),
        };
        let text = std::fs::read_to_string(place.join(file)).unwrap_or_default();
        let part = |name: &str| {
            let rest = text.split(&format!("set({called}_VERSION_{name} ")).nth(1)?;
            Some(rest.split(')').next()?.trim().to_string())
        };
        let parts: Option<Vec<String>> = ["MAJOR", "MINOR", last].into_iter().map(part).collect();
        return Ok(parts.map(|parts| parts.join(".")));
    }
    let word = match tool.id {
        KICAD => "version",
        POPPLER => "-v",
        _ => "--version",
    };
    let done = Command::new(place).arg(word).stdin(Stdio::null()).output().map_err(|error| format!("it does not start: {error}"))?;
    // That of rustup is there before the program itself.
    if tool.id == RUST_ANALYZER && !done.status.success() {
        return Err("rustup has not installed it yet: rustup component add rust-analyzer".into());
    }
    let text = [done.stdout, done.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    if let Some(why) = lacks_library(&text) {
        return Err(why);
    }
    // Its line with a number, not a frame of asterisks.
    Ok(text.lines().take(6).find_map(version_in))
}

/// Whether the source of simavr has been made, in a folder named after the
/// kind of computer.
fn is_simavr_built(place: &Path) -> bool {
    let made = std::fs::read_dir(place.join("simavr")).into_iter().flatten().flatten();
    made.map(|entry| entry.path().join("libsimavr.a")).any(|library| library.is_file())
}

/// Looks for a tool and asks for its version, which takes a moment.
pub fn look(tool: &Tool) -> Standing {
    let Some(place) = place(tool.id) else {
        return chosen(tool.id).map_or(Standing::Missing, Standing::Astray);
    };
    let place = match tool.id {
        // Not one that is there but does not start, if another does.
        NEXTPNR_HIMBAECHEL => himbaechel(tool.id, "gowin").unwrap_or(place),
        OPENXC7 => himbaechel(tool.id, "xilinx").unwrap_or(place),
        _ => place,
    };
    let version = match version_of(tool, &place) {
        Ok(version) => version,
        Err(why) => return Standing::Unfit { place, why },
    };
    if tool.id == OPENXC7 && himbaechel(tool.id, "xilinx").is_err() {
        return Standing::Unfit { place, why: "it is built for other FPGAs than those of AMD".into() };
    }
    if let (Some(least), Some(version)) = (tool.least, &version) {
        let mut parts = version.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
        let is = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        if is < least {
            let why = format!("version {version} is too old: {}.{} or later is needed", least.0, least.1);
            return Standing::Unfit { place, why };
        }
    }
    // Without its other repositories only a part of it builds.
    if tool.id == SIMAVR && !place.join(INSTALLED).is_file() && !is_simavr_built(&place) {
        let why = format!("it is not built yet: make -C {}/simavr RELEASE=1", place.display());
        return Standing::Unfit { place, why };
    }
    if tool.id == PICO_SDK && !place.join("lib/tinyusb/src").is_dir() {
        let why = format!("without its submodules, USB does not build: git -C {} submodule update --init", place.display());
        return Standing::Unfit { place, why };
    }
    Standing::There { place, version }
}

/// A manager of packages, and how it installs.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Manager {
    name: &'static str,
    /// For the user to type.
    typed: &'static str,
    /// Without any question, for there is no terminal to answer in.
    silent: &'static [&'static str],
    /// Whether it needs the rights of the administrator.
    root: bool,
}

const MANAGERS: [Manager; 6] = [
    Manager { name: "pacman", typed: "sudo pacman -S", silent: &["pacman", "-S", "--needed", "--noconfirm"], root: true },
    Manager { name: "apt", typed: "sudo apt install", silent: &["apt-get", "install", "-y"], root: true },
    Manager { name: "dnf", typed: "sudo dnf install", silent: &["dnf", "install", "-y"], root: true },
    Manager { name: "zypper", typed: "sudo zypper install", silent: &["zypper", "--non-interactive", "install"], root: true },
    Manager { name: "brew", typed: "brew install", silent: &["brew", "install"], root: false },
    Manager {
        name: "winget",
        typed: "winget install",
        silent: &["winget", "install", "--accept-package-agreements", "--accept-source-agreements"],
        root: false,
    },
];

/// The one of this system.
fn manager() -> Option<Manager> {
    let is_mac = cfg!(target_os = "macos");
    MANAGERS.into_iter().filter(|manager| !is_mac || manager.name == "brew").find(|manager| on_path(manager.name).is_some())
}

/// Where the Pico SDK is from, and the version that is fetched.
const SDK_SITE: &str = "https://github.com/raspberrypi/pico-sdk";
const SDK_VERSION: &str = "2.3.1";
/// The same for simavr, where the system has no package of it.
const SIMAVR_SITE: &str = "https://github.com/buserror/simavr";
const SIMAVR_VERSION: &str = "v1.8";

/// Renode as it comes ready for Linux, with all that it needs. Only some
/// systems have a package, and none of their own. For the others its page has
/// an installer.
fn renode_file() -> Option<String> {
    let kind = match std::env::consts::ARCH {
        "x86_64" => "",
        "aarch64" => "-arm64",
        _ => return None,
    };
    let file = format!("https://github.com/renode/renode/releases/download/v1.17.1/renode-1.17.1.linux{kind}-portable.tar.gz");
    cfg!(target_os = "linux").then_some(file)
}

/// Espressif's emulator, ready as well.
fn esp_emu_file() -> Option<String> {
    let kind = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        _ => return None,
    };
    Some(format!("https://github.com/espressif/esp-emulator/releases/download/v1.7.0/esp-emu-1.7.0-{kind}.tar.gz"))
}

/// Arduino's own, for a Linux that has no package of it.
fn arduino_file() -> Option<String> {
    let kind = match std::env::consts::ARCH {
        "x86_64" => "64bit",
        "aarch64" => "ARM64",
        _ => return None,
    };
    let file = format!("https://github.com/arduino/arduino-cli/releases/download/v1.6.1/arduino-cli_1.6.1_Linux_{kind}.tar.gz");
    cfg!(target_os = "linux").then_some(file)
}

/// Where Arduino finds Espressif's package.
const ESP32_INDEX: &str = "https://espressif.github.io/arduino-esp32/package_esp32_index.json";

/// A program that is fetched ready: its file, the folder in the user's home,
/// and how many folders there are around it in the archive.
fn ready(id: &str) -> Option<(String, &'static str, usize)> {
    match id {
        RENODE => Some((renode_file()?, "renode", 1)),
        ESP_EMU => Some((esp_emu_file()?, "esp-emu", 1)),
        ARDUINO => Some((arduino_file()?, "arduino-cli", 0)),
        _ => None,
    }
}

/// Fetches and unpacks such a file into a new folder.
fn ready_steps(file: &str, folder: &Path, around: usize) -> [Vec<String>; 2] {
    let (archive, folder) = (folder.join("archive.tar.gz").display().to_string(), folder.display().to_string());
    let step = |words: &[&str]| words.iter().map(|word| word.to_string()).collect();
    [
        step(&["curl", "-fL", "--create-dirs", "-o", &archive, file]),
        step(&["tar", "-xzf", &archive, "-C", &folder, &format!("--strip-components={around}")]),
    ]
}

fn packages(tool: &Tool, manager: Option<Manager>) -> Option<&'static str> {
    Some(tool.packages.iter().find(|(known, _)| Some(*known) == manager.map(|manager| manager.name))?.1)
}

fn command_with(tool: &Tool, manager: Option<Manager>) -> Option<String> {
    if tool.id == PICO_SDK {
        return Some(format!("git clone --branch {SDK_VERSION} --recurse-submodules {SDK_SITE} ~/pico-sdk"));
    }
    if tool.id == SIMAVR {
        return Some(format!("git clone --branch {SIMAVR_VERSION} {SIMAVR_SITE} ~/simavr && make -C ~/simavr/simavr RELEASE=1"));
    }
    if tool.id == ARDUINO_ESP32 {
        return Some(format!("arduino-cli core install esp32:esp32 --additional-urls {ESP32_INDEX}"));
    }
    if let Some(names) = packages(tool, manager) {
        return Some(format!("{} {names}", manager?.typed));
    }
    let (file, name, around) = ready(tool.id)?;
    Some(format!("mkdir ~/{name} && curl -fL {file} | tar -xz -C ~/{name} --strip-components={around}"))
}

/// What installs several tools at once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// Programs with their arguments, one after the other.
    pub steps: Vec<Vec<String>>,
    /// Those that it has no command for, by their ids.
    pub by_hand: Vec<&'static str>,
}

/// The commands that install tools on this system. Those of the system's
/// manager of packages ask for the password by the system's own dialog.
pub fn plan(ids: &[&str]) -> Plan {
    let source = |id: &str, name: &str| {
        ids.contains(&id).then(|| {
            // One that is there only lacks what it is made of.
            let there = place(id);
            let free = home().map(|home| home.join(name)).filter(|folder| !folder.exists());
            (there, free)
        })
    };
    let sources = (source(PICO_SDK, "pico-sdk"), source(SIMAVR, "simavr"));
    let can_ask = on_path("pkexec").is_some();
    let mut plan = plan_with(ids, manager(), can_ask, on_path("git").is_some(), sources);
    let can = ["curl", "tar"].iter().all(|name| on_path(name).is_some());
    // By now a package has Arduino's program, or it is fetched below.
    let mut arduino = Some("arduino-cli".to_string());
    for tool in ids.iter().filter_map(|id| tool(id)).filter(|tool| READY.contains(&tool.id) && packages(tool, usable(manager(), can_ask)).is_none()) {
        let fetched = ready(tool.id).filter(|_| can).and_then(|(file, name, around)| {
            let folder = home().map(|home| home.join(name)).filter(|folder| !folder.exists())?;
            Some((ready_steps(&file, &folder, around), folder))
        });
        if tool.id == ARDUINO {
            arduino = fetched.as_ref().map(|(_, folder)| folder.join("arduino-cli").display().to_string());
        }
        match fetched {
            Some((steps, _)) => plan.steps.extend(steps),
            None => plan.by_hand.push(tool.id),
        }
    }
    if ids.contains(&ARDUINO_ESP32) {
        let arduino = place(ARDUINO).map(|place| place.display().to_string()).or(arduino.filter(|_| ids.contains(&ARDUINO)));
        match arduino {
            Some(program) => plan.steps.push([&program, "core", "install", "esp32:esp32", "--additional-urls", ESP32_INDEX].map(str::to_string).to_vec()),
            None => plan.by_hand.push(ARDUINO_ESP32),
        }
    }
    plan
}

/// Those that `ready` may have.
const READY: [&str; 3] = [RENODE, ESP_EMU, ARDUINO];

/// One that needs the administrator only where the system can ask for them.
fn usable(manager: Option<Manager>, can_ask: bool) -> Option<Manager> {
    manager.filter(|manager| !manager.root || can_ask)
}

/// For what is fetched as its source: where it is, and a folder that it may go
/// to.
type Source = Option<(Option<PathBuf>, Option<PathBuf>)>;

/// The sources are those of the Pico SDK and of simavr.
fn plan_with(ids: &[&str], manager: Option<Manager>, can_ask: bool, has_git: bool, (sdk, simavr): (Source, Source)) -> Plan {
    let mut plan = Plan::default();
    let manager = usable(manager, can_ask);
    let mut words: Vec<&str> = Vec::new();
    for tool in ids.iter().filter_map(|id| tool(id)).filter(|tool| tool.id != PICO_SDK) {
        match packages(tool, manager) {
            Some(names) => words.extend(names.split(' ')),
            // These have steps of their own, which follow.
            None if [SIMAVR, ARDUINO_ESP32].contains(&tool.id) || READY.contains(&tool.id) => {}
            None => plan.by_hand.push(tool.id),
        }
    }
    if (sdk.is_some() || simavr.is_some()) && !has_git {
        words.push(if manager.is_some_and(|manager| manager.name == "winget") { "Git.Git" } else { "git" });
    }
    let mut step = |words: &[&str]| plan.steps.push(words.iter().map(|word| word.to_string()).collect());
    if let Some(manager) = manager {
        // A cask of Homebrew's is a command of its own.
        let casks = words.iter().position(|word| *word == "--cask").unwrap_or(words.len());
        let (mut plain, mut special) = (words[..casks].to_vec(), Vec::new());
        let mut rest = words[casks..].iter();
        while let Some(word) = rest.next() {
            match (*word == "--cask", rest.as_slice().first()) {
                (true, Some(name)) => {
                    special.push(*name);
                    rest.next();
                }
                _ => plain.push(word),
            }
        }
        let mut once = std::collections::BTreeSet::new();
        plain.retain(|word| once.insert(*word));
        let root: &[&str] = if manager.root { &["pkexec"] } else { &[] };
        if !plain.is_empty() {
            step(&[root, manager.silent, &plain].concat());
        }
        if !special.is_empty() {
            step(&[manager.silent, &["--cask"], &special].concat());
        }
    }
    match sdk {
        None => {}
        Some((Some(place), _)) => {
            let place = place.display().to_string();
            step(&["git", "-C", &place, "submodule", "update", "--init", "--depth", "1"]);
        }
        Some((None, Some(folder))) if has_git || manager.is_some() => {
            let folder = folder.display().to_string();
            step(&["git", "clone", "--branch", SDK_VERSION, "--depth", "1", "--recurse-submodules", "--shallow-submodules", SDK_SITE, &folder]);
        }
        Some(_) => plan.by_hand.push(PICO_SDK),
    }
    // It is made with the compiler for AVRs, which the steps before install.
    let mut step = |words: &[&str]| plan.steps.push(words.iter().map(|word| word.to_string()).collect());
    let made = |folder: &Path| folder.join("simavr").display().to_string();
    match simavr {
        None => {}
        Some((Some(place), _)) => step(&["make", "-C", &made(&place), "RELEASE=1"]),
        Some((None, Some(folder))) if has_git || manager.is_some() => {
            let to = folder.display().to_string();
            step(&["git", "clone", "--branch", SIMAVR_VERSION, "--depth", "1", SIMAVR_SITE, &to]);
            step(&["make", "-C", &made(&folder), "RELEASE=1"]);
        }
        Some(_) => plan.by_hand.push(SIMAVR),
    }
    plan
}

impl Plan {
    /// The commands as one reads them.
    pub fn lines(&self) -> Vec<String> {
        let quoted = |word: &String| if word.contains(' ') { format!("\"{word}\"") } else { word.clone() };
        self.steps.iter().map(|step| step.iter().map(quoted).collect::<Vec<_>>().join(" ")).collect()
    }
}

/// The guide to what a message says is missing.
pub fn goal_of(message: &str) -> Option<&'static str> {
    let lacks = ["see Settings, Tools", "See Settings, Tools", "not found", "No such file"].iter().any(|word| message.contains(word));
    // The first that fits: what needs more goes first.
    let words = [
        ("the timing of an FPGA", "timing"),
        ("Renode", "stm32"),
        ("ESP-IDF", "esp-idf"),
        ("esp-emu", "esp32"),
        ("Arduino", "esp32"),
        ("AVR", "avr"),
        ("avr-gcc", "avr"),
        ("GHDL", "vhdl"),
        ("Verilator", "fpga"),
        ("firmware in Rust", "rust"),
        ("to build firmware", "firmware"),
        ("to build this firmware", "firmware"),
        ("ngspice", "simulation"),
        ("kicad-cli", "kicad"),
        ("pdftotext", "datasheets"),
        ("pdftoppm", "datasheets"),
    ];
    words.iter().find(|(word, _)| lacks && message.contains(word)).map(|(_, goal)| *goal)
}

/// The command that installs a tool on this system, for the user to run.
pub fn install(tool: &Tool) -> Option<String> {
    command_with(tool, manager())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read() {
        assert_eq!(version_in("** ngspice-47 : Circuit level simulation program"), Some("47".into()));
        assert_eq!(version_in("Verilator 5.054 2026-11-01 rev v5.054"), Some("5.054".into()));
        assert_eq!(version_in("arm-none-eabi-gcc (Arch Repository) 14.2.0"), Some("14.2.0".into()));
        assert_eq!(version_in("******"), None);
    }

    #[test]
    fn a_library_that_is_gone_is_told() {
        let text = "nextpnr: error while loading shared libraries: libboost_thread.so.1.92.0: cannot open shared object file: No such file or directory";
        assert!(lacks_library(text).unwrap().ends_with("built: libboost_thread.so.1.92.0: cannot open shared object file: No such file or directory"));
        assert_eq!(lacks_library("nextpnr-0.11"), None);
        assert_eq!(goal_of("openXC7, which the timing of an FPGA needs, does not run: x. See Settings, Tools"), Some("timing"));
    }

    #[test]
    fn goals_name_tools_that_there_are() {
        for goal in &GOALS {
            assert!(goal.tools.iter().all(|id| tool(id).is_some()), "{}", goal.name);
        }
        assert!(TOOLS.iter().all(|tool| GOALS.iter().any(|goal| goal.tools.contains(&tool.id))));
        assert!(TOOLS.iter().all(|tool| tool.site.starts_with("https://")));
    }

    #[test]
    fn the_command_is_that_of_the_system() {
        let verilator = tool(VERILATOR).unwrap();
        let by = |name: &str| MANAGERS.into_iter().find(|manager| manager.name == name);
        assert_eq!(command_with(verilator, by("apt")).unwrap(), "sudo apt install verilator");
        assert_eq!(command_with(verilator, by("winget")), None);
        assert!(command_with(tool(PICO_SDK).unwrap(), None).unwrap().starts_with("git clone"));
    }

    #[test]
    fn the_esp32_has_its_steps() {
        let plan = plan(&[ESP_EMU, ARDUINO, ARDUINO_ESP32]);
        // All of it is told, either as a step or as something to do by hand.
        let told = |id: &str, word: &str| plan.by_hand.contains(&id) || plan.lines().iter().any(|line| line.contains(word));
        assert!(told(ESP_EMU, "esp-emulator/releases") && told(ARDUINO, "arduino-cli") && told(ARDUINO_ESP32, "core install esp32:esp32"), "{plan:?}");
        let steps = ready_steps("https://a.b/c.tar.gz", Path::new("/home/a/arduino-cli"), 0);
        assert_eq!(steps[1].join(" "), "tar -xzf /home/a/arduino-cli/archive.tar.gz -C /home/a/arduino-cli --strip-components=0");
        let there = "esp-emu, which runs the programs of ESP32 chips, is not found: see Settings, Tools";
        assert_eq!(goal_of(there), Some("esp32"));
    }

    #[test]
    fn simavr_is_made_of_its_source() {
        let by = |name: &str| MANAGERS.into_iter().find(|manager| manager.name == name);
        let avr = [AVR, MAKE, COMPILER, SIMAVR];
        let free = || (None, Some((None, Some(PathBuf::from("/home/a/simavr")))));
        let plan = plan_with(&avr, by("apt"), true, true, free());
        assert!(plan.lines()[0].contains("gcc-avr avr-libc") && plan.lines()[0].ends_with("libelf-dev"), "{plan:?}");
        assert_eq!(plan.lines()[1..], [
            "git clone --branch v1.8 --depth 1 https://github.com/buserror/simavr /home/a/simavr",
            "make -C /home/a/simavr/simavr RELEASE=1",
        ]);
        let there = (None, Some((Some("/home/a/simavr".into()), None)));
        assert_eq!(plan_with(&[SIMAVR], None, true, true, there).lines(), ["make -C /home/a/simavr/simavr RELEASE=1"]);
        assert_eq!(plan_with(&[SIMAVR], None, true, true, (None, Some((None, None)))).by_hand, [SIMAVR]);
    }

    #[test]
    fn renode_is_unpacked_into_a_folder_of_its_own() {
        let steps = ready_steps("https://a/b.tar.gz", Path::new("/home/a/renode"), 1);
        assert_eq!(Plan { steps: steps.into(), by_hand: vec![] }.lines(), [
            "curl -fL --create-dirs -o /home/a/renode/archive.tar.gz https://a/b.tar.gz",
            "tar -xzf /home/a/renode/archive.tar.gz -C /home/a/renode --strip-components=1",
        ]);
        assert_eq!(goal_of("Renode, which runs the programs of STM32 chips, is not found: see Settings, Tools"), Some("stm32"));
    }

    #[test]
    fn several_tools_are_installed_at_once() {
        let by = |name: &str| MANAGERS.into_iter().find(|manager| manager.name == name);
        let firmware = [CMAKE, ARM, PICO_SDK];
        let free = || (Some((None, Some(PathBuf::from("/home/a b/pico-sdk")))), None);
        let plan = plan_with(&firmware, by("apt"), true, false, free());
        assert_eq!(
            plan.lines(),
            [
                "pkexec apt-get install -y cmake gcc-arm-none-eabi libnewlib-arm-none-eabi libstdc++-arm-none-eabi-newlib git",
                "git clone --branch 2.3.1 --depth 1 --recurse-submodules --shallow-submodules https://github.com/raspberrypi/pico-sdk \"/home/a b/pico-sdk\"",
            ]
        );
        assert!(plan.by_hand.is_empty());
        // One package for two, and a cask beside a formula.
        assert_eq!(plan_with(&[NEXTPNR_ICE40, NEXTPNR_ECP5], by("dnf"), true, true, (None, None)).lines(), ["pkexec dnf install -y nextpnr"]);
        assert_eq!(plan_with(&[GHDL, VERILATOR, KICAD], by("brew"), false, true, (None, None)).lines(), ["brew install verilator", "brew install --cask ghdl kicad"]);
        // Nobody to ask for the password, no package, and no free folder.
        assert_eq!(plan_with(&[CMAKE], by("pacman"), false, true, (None, None)), Plan { steps: vec![], by_hand: vec![CMAKE] });
        assert_eq!(plan_with(&[GHDL], by("pacman"), true, true, (None, None)).by_hand, [GHDL]);
        assert_eq!(plan_with(&[PICO_SDK], None, false, true, (Some((None, None)), None)).by_hand, [PICO_SDK]);
        let there = (Some((Some("/opt/pico-sdk".into()), None)), None);
        assert!(plan_with(&[PICO_SDK], None, false, true, there).lines()[0].starts_with("git -C /opt/pico-sdk submodule"));
    }

    #[test]
    fn a_message_leads_to_its_guide() {
        assert_eq!(goal_of("ngspice not found or failed to run: No such file or directory (os error 2)"), Some("simulation"));
        assert_eq!(goal_of("kicad-cli not found on PATH: x"), Some("kicad"));
        assert_eq!(goal_of("ngspice: timestep too small"), None);
    }

    /// All that changes the choice for the whole program is in this one test.
    #[test]
    fn a_tool_is_where_the_user_says() {
        let folder = std::env::temp_dir().join(format!("cw-tools-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("lib/tinyusb/src")).unwrap();
        std::fs::write(folder.join("pico_sdk_init.cmake"), "").unwrap();
        let version = |major: u32| {
            let text = format!("set(PICO_SDK_VERSION_MAJOR {major})\nset(PICO_SDK_VERSION_MINOR 1)\nset(PICO_SDK_VERSION_REVISION 0)\n");
            std::fs::write(folder.join("pico_sdk_version.cmake"), text).unwrap();
        };
        let say = |id: &str, place: String| choose([(id.to_string(), place)].into());
        let sdk = tool(PICO_SDK).unwrap();

        version(2);
        say(PICO_SDK, folder.display().to_string());
        assert_eq!(look(sdk), Standing::There { place: folder.clone(), version: Some("2.1.0".into()) });
        version(1);
        assert!(matches!(look(sdk), Standing::Unfit { why, .. } if why.contains("too old")));
        say(PICO_SDK, "/no/such/place".into());
        assert_eq!(look(sdk), Standing::Astray("/no/such/place".into()));

        // A program by its folder, and one that is not there.
        let make = folder.join(format!("make{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&make, "").unwrap();
        say(MAKE, folder.display().to_string());
        assert_eq!(place(MAKE), Some(make));
        say(MAKE, "make-99".into());
        assert_eq!(place(MAKE), on_path("make"));
        say(MAKE, "/no/such/make".into());
        assert_eq!((place(MAKE), program_of(MAKE)), (None, "/no/such/make".into()));
        choose(BTreeMap::new());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

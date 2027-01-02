# Installation

Circuitwright runs on Linux on x86-64.

## The AppImage

Download it from the [latest release](https://github.com/Mandarancio/circuitwright/releases/latest),
make it executable and start it:

```sh
chmod +x Circuitwright-*-x86_64.AppImage
./Circuitwright-*-x86_64.AppImage                      # the application
./Circuitwright-*-x86_64.AppImage examples/blinker     # with a project
./Circuitwright-*-x86_64.AppImage cli --help           # the command line
```

If it says that FUSE is missing, install `libfuse2`, or start it with
`APPIMAGE_EXTRACT_AND_RUN=1` before the command.

Where the guides say `circuitwright-cli`, write the AppImage's name and `cli`.

## From source

You need [Git](https://git-scm.com) and a recent stable [Rust](https://rustup.rs).

```sh
git clone https://github.com/Mandarancio/circuitwright
cd circuitwright
cargo xtask install
```

This installs `circuitwright` and `circuitwright-cli`, their short names `cw` and
`cw-cli`, and an entry in your menu. To update, run `git pull` and the last line again.

## The other programs

The `blinker` example works without any of them. **File > Set up tools…**, also on the first dialog, asks what you want to do,
shows what is missing, and the commands that install it. **Install** runs them, with your system's own question for the password; or go
tool by tool and run them yourself. Each guide ends with a trial, which builds and runs something small. **Settings > Tools** lists all
of them with their versions; there you say where one is that is not found. `circuitwright-cli tools` tells the same, and
`circuitwright-cli tools try firmware` does the trial.

What they are for:

| Program | Needed for |
|---|---|
| [KiCad 10](https://www.kicad.org/download/) with its libraries | parts of the libraries and most footprints, the 3D view, Gerbers, KiCad's checks, import |
| [ngspice](https://ngspice.sourceforge.io) | simulation, tests and heat |
| ngspice as a library, `libngspice` | firmware that reads `analog` nets |
| [Poppler](https://poppler.freedesktop.org) | rules out of data sheets |
| [Verilator](https://verilator.org) 5, make and a C++ compiler | running an FPGA's design on the circuit |
| [Cargo](https://rustup.rs) | [firmware in Rust](firmware.md#in-rust) |
| [clangd](https://clangd.llvm.org/installation), [rust-analyzer](https://rust-analyzer.github.io/book/installation.html), [Verible](https://github.com/chipsalliance/verible/releases), [vhdl_ls](https://github.com/VHDL-LS/rust_hdl/releases) | [completion and errors](editors.md#other-languages) in C, Rust, Verilog and VHDL |
| [Ollama](https://ollama.com) | the assistant, with a model on this computer |
| [GHDL](https://github.com/ghdl/ghdl/releases) 3 | an FPGA's design in VHDL |
| [Yosys and nextpnr](https://github.com/YosysHQ/oss-cad-suite-build/releases) for your FPGA: `nextpnr-ice40`, `nextpnr-ecp5`, or `nextpnr-himbaechel` for the GateMate and Gowin; [openXC7](#the-timing-of-amds-fpgas) for AMD | the timing of an FPGA's design |
| CMake, the [Arm GNU toolchain](https://developer.arm.com/downloads/-/arm-gnu-toolchain-downloads) and the [Pico SDK](https://github.com/raspberrypi/pico-sdk) 2 | building firmware; running it needs none |
| [avr-gcc with avr-libc](https://www.nongnu.org/avr-libc/) | building firmware for the ATmega chips |
| [simavr](https://github.com/buserror/simavr) 1.8 and a C++ compiler | running that firmware on the circuit |
| [Renode](https://renode.io) 1.17 | running the firmware of STM32 chips on the circuit |
| [esp-emu](https://github.com/espressif/esp-emulator/releases) 1.7 | running the firmware of [ESP32 chips](#for-esp32) on the circuit |
| [Arduino CLI](https://arduino.github.io/arduino-cli/latest/installation/) 1 and Espressif's [package](https://docs.espressif.com/projects/arduino-esp32/en/latest/installing.html) for it | building firmware for ESP32 chips |
| [ESP-IDF](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/get-started/) 5.2 | building projects that are made with it |
| GDB for the chip: `arm-none-eabi-gdb`, `avr-gdb` or `gdb-multiarch`; that of an ESP32 comes with Arduino's package | [looking into firmware](firmware.md#look-into-the-program) that runs on the circuit |

On Ubuntu:

```sh
sudo add-apt-repository ppa:kicad/kicad-10.0-releases
sudo apt update
sudo apt install --install-recommends kicad ngspice libngspice0 poppler-utils
```

On Arch Linux:

```sh
sudo pacman -S kicad kicad-library kicad-library-3d ngspice poppler
```

### For firmware

CMake, the Arm toolchain and the Pico SDK, on Ubuntu and on Arch Linux:

```sh
sudo apt install cmake gcc-arm-none-eabi libnewlib-arm-none-eabi libstdc++-arm-none-eabi-newlib git
sudo pacman -S cmake arm-none-eabi-gcc arm-none-eabi-newlib git
```

No system has a package of the Pico SDK. Fetch it into your home folder, where it is found by itself:

```sh
git clone --branch 2.3.1 --depth 1 --recurse-submodules --shallow-submodules https://github.com/raspberrypi/pico-sdk ~/pico-sdk
```

Anywhere else, set `PICO_SDK_PATH` to it, or name it in **Settings > Tools**. If a guide says that it is without its submodules, run
`git -C ~/pico-sdk submodule update --init`.

### For AVRs

avr-gcc builds programs for an ATmega, and [simavr](https://github.com/buserror/simavr) runs them on the circuit. The packages of simavr are
too old, so make version 1.8 in your home folder, which takes some seconds:

```sh
sudo apt install cmake gcc-avr avr-libc make g++ libelf-dev git
sudo pacman -S cmake avr-gcc avr-libc make gcc libelf git
git clone --branch v1.8 --depth 1 https://github.com/buserror/simavr ~/simavr
make -C ~/simavr/simavr RELEASE=1
```

Anywhere else, set `SIMAVR_PATH` to it, or name it in **Settings > Tools**.

### For STM32

The Arm compiler builds programs for an STM32, and [Renode](https://renode.io) 1.17 or later runs them on the circuit. Its portable build for
Linux has all that it needs, in a folder of 200 MB:

```sh
sudo apt install cmake gcc-arm-none-eabi libnewlib-arm-none-eabi
sudo pacman -S cmake arm-none-eabi-gcc arm-none-eabi-newlib
mkdir ~/renode
curl -fL https://github.com/renode/renode/releases/download/v1.17.1/renode-1.17.1.linux-portable.tar.gz | tar -xz -C ~/renode --strip-components=1
```

For macOS and Windows [its page](https://github.com/renode/renode/releases/latest) has installers. Anywhere else, name it in **Settings > Tools**.

### For ESP32

Arduino with Espressif's package builds programs for an ESP32, and [esp-emu](https://github.com/espressif/esp-emulator) 1.7 or later runs them on the circuit. The
package has the compilers for all the chips and takes some gigabytes:

```sh
sudo pacman -S arduino-cli
arduino-cli core install esp32:esp32 --additional-urls https://espressif.github.io/arduino-esp32/package_esp32_index.json
mkdir ~/esp-emu
curl -fL https://github.com/espressif/esp-emulator/releases/download/v1.7.0/esp-emu-1.7.0-x86_64-unknown-linux-gnu.tar.gz | tar -xz -C ~/esp-emu --strip-components=1
```

Other systems get `arduino-cli` from [its page](https://arduino.github.io/arduino-cli/latest/installation/); in `~/arduino-cli` it is found. There is no esp-emu for
Windows. Anywhere else, name them in **Settings > Tools**.

For projects of ESP-IDF install [ESP-IDF](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/get-started/) 5.2 or later with the tools for your chip. It is found in
`~/esp/esp-idf`, where its own installer puts it, and where `IDF_PATH` says.

### For FPGA designs

Verilator 5 with make and a C++ compiler runs them:

```sh
sudo apt install verilator make g++
sudo pacman -S verilator make gcc
```

Ubuntu 24.04 has Verilator 5.020, which cannot run a design with `inout` ports on the board; all else works. Ubuntu 22.04 has version 4,
which is too old: build it as [its page](https://verilator.org/guide/latest/install.html) says.

Designs in VHDL need GHDL too (`sudo apt install ghdl`; for Arch from its page). The timing needs Yosys and nextpnr:

```sh
sudo apt install yosys nextpnr-ice40 nextpnr-ecp5
```

Arch has Yosys as a package, and nextpnr in the AUR. Or unpack the
[OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build/releases), which has all of these and is found in `/opt/oss-cad-suite` and `~/oss-cad-suite`; for another folder say in **Settings > Tools** where each is.
Its `nextpnr-himbaechel` is for the GateMate and Gowin.

#### The timing of AMD's FPGAs

[openXC7](https://github.com/openXC7) is a `nextpnr-himbaechel` built for AMD's 7 series, with the data of the chips from Project X-Ray. It is found in
`~/openxc7/bin`, and on the path. The data of a chip are a file such as `chipdb-xc7z020.bin`, for which it looks in `chipdb` beside its folder `bin`, or where
it was built to look. An XC7A35T needs those of the XC7A50T, `chipdb-xc7a50t.bin`.

A nextpnr that you have built stops with "it does not start, for the system has changed since it was built" when an update of the system replaced a library, often Boost:
build or install it again. Where there are several, the first that starts and knows your FPGA is used.

### The libraries

On Arch Linux the library of ngspice comes with it. Where it is not found, set `CIRCUITWRIGHT_LIBNGSPICE` to its file.

Start KiCad once, so that it sets up its list of libraries.

## Where things are kept

| Place | What |
|---|---|
| `~/.config/circuitwright/` | settings, your layout of the window, latest projects, your own stackups |
| `~/.local/share/circuitwright/library/` | parts that you import for all projects |
| `~/.cache/circuitwright/` | FPGA designs that were compiled to run, and what calls simavr and Renode; you can delete it |
| `.elec/` in a project | the layout of its window and its routed tracks; you can delete it |

Next: [your first board](getting-started.md).

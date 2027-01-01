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
shows what is missing, and gives the command that installs it. It installs nothing by itself. **Settings > Tools** lists all of them
with their versions; there you say where one is that is not found. `circuitwright-cli tools` tells the same.

What they are for:

| Program | Needed for |
|---|---|
| [KiCad 10](https://www.kicad.org/download/) with its libraries | parts of the libraries and most footprints, the 3D view, Gerbers, KiCad's checks, import |
| [ngspice](https://ngspice.sourceforge.io) | simulation, tests and heat |
| ngspice as a library, `libngspice` | firmware that reads `analog` nets |
| [Poppler](https://poppler.freedesktop.org) | rules out of data sheets |
| [Verilator](https://verilator.org) 5, make and a C++ compiler | running an FPGA's design on the circuit |
| [GHDL](https://github.com/ghdl/ghdl/releases) 3 | an FPGA's design in VHDL |
| [Yosys and nextpnr](https://github.com/YosysHQ/oss-cad-suite-build/releases) for your FPGA, `nextpnr-ice40` or `nextpnr-ecp5` | the timing of an FPGA's design |
| CMake, the [Arm GNU toolchain](https://developer.arm.com/downloads/-/arm-gnu-toolchain-downloads) and the [Pico SDK](https://github.com/raspberrypi/pico-sdk) 2 | building firmware; running it needs none |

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

On Arch Linux the library comes with ngspice. Where it is not found, set `CIRCUITWRIGHT_LIBNGSPICE` to its file.

Start KiCad once, so that it sets up its list of libraries.

## Where things are kept

| Place | What |
|---|---|
| `~/.config/circuitwright/` | settings, your layout of the window, latest projects, your own stackups |
| `~/.local/share/circuitwright/library/` | parts that you import for all projects |
| `~/.cache/circuitwright/` | FPGA designs that were compiled to run; you can delete it |
| `.elec/` in a project | the layout of its window and its routed tracks; you can delete it |

Next: [your first board](getting-started.md).

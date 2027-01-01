# Circuitwright

**Write a circuit as code, and see its schematic, board and simulation as you type.**

[Web page](https://mandarancio.github.io/circuitwright/) ·
[Download](https://github.com/Mandarancio/circuitwright/releases/latest) ·
[Documentation](#documentation)

[![A button's circuit, test and board from an empty project, then a microcontroller and an FPGA that run on their circuit, and Edit mode on a larger board](docs/images/showcase.webp)](docs/video/showcase.mp4)

[The whole video](docs/video/showcase.mp4) (3:35, captions, no sound) goes from the first
line of a project to firmware and an FPGA's design that run on their circuit, and to
KiCad's checks.

```ecl
VCC = 5V
R1 = 10k
R2 = 20k
C1 = 100nF

VCC -- R1 -- out -- (R2, C1) -- GND

simulate {
    op
    ac 1Hz to 1MHz points 20
}

test "divider" {
    voltage out = 3.33V +- 1%
}

board {
    size 20, 10
    place R1 at 5, 5
    place R2 at 10, 5
    place C1 at 15, 5
    plane GND
    route all 0.25mm
}
```

Circuitwright is a free desktop application with a command line, for Linux. It reads and
writes KiCad 10 projects. [All features](docs/features.md)

> **Status:** version 0.1, in active development. The language and the file
> formats may still change. Check a board in KiCad before you have it made.

## Install

Download the AppImage from the
[latest release](https://github.com/Mandarancio/circuitwright/releases/latest), for Linux
on x86-64, and start it:

```sh
chmod +x Circuitwright-*-x86_64.AppImage
./Circuitwright-*-x86_64.AppImage             # the application
./Circuitwright-*-x86_64.AppImage cli --help  # the command line
```

Or build it, with a recent stable [Rust](https://rustup.rs), from the root of this
repository:

```sh
cargo xtask install
```

This installs `circuitwright` (the application, `cw` for short) and `circuitwright-cli`
(`cw-cli`), and adds the application to your menu.

Install [KiCad 10](https://www.kicad.org/download) with its libraries for the parts in
them, the 3D view and Gerbers, and [ngspice](https://ngspice.sourceforge.io) for
simulation. The first example does without KiCad.
[More on the installation](docs/installation.md)

## First steps

Open an example, a 555 timer that blinks an LED:

```sh
circuitwright examples/blinker
```

Or start a project of your own, here without a window:

```sh
circuitwright-cli new my-board
circuitwright-cli --project my-board check    # errors, design rules, missing tracks
circuitwright-cli --project my-board sim      # simulate
circuitwright-cli --project my-board export   # a KiCad project to go on with
```

To start from a KiCad project, choose **Import from KiCad…** in the welcome dialog.

## Documentation

All of it is also in the [wiki](https://github.com/Mandarancio/circuitwright/wiki).

- [Your first board](docs/getting-started.md), step by step
- Tutorials: [firmware on the board](docs/tutorial-firmware.md), [an FPGA design on the board](docs/tutorial-fpga.md)
- [The window](docs/application.md), its views and keys
- [Designing a board](docs/boards.md)
- [Simulation, tests and heat](docs/simulation.md)
- [Firmware on the board](docs/firmware.md), and the designs of FPGAs
- [Parts and libraries](docs/parts.md)
- [Working with KiCad](docs/kicad.md)
- [Problems and answers](docs/troubleshooting.md)
- [The `.ecl` language](docs/language.md)
- [Features](docs/features.md) and [examples](docs/examples.md)
- [The command line](docs/cli.md), also for CI
- [The linter's rules](docs/rules.md), and how to write your own
- [Models of sensors](docs/models.md) that answer firmware on I2C and SPI
- [Other editors](docs/editors.md): Emacs, Neovim and Helix
- [AI assistants](docs/assistants.md), with an MCP server and a skill
- [Development](docs/development.md): build, test and release

## Licence

Circuitwright is free software under the [GNU General Public License](LICENSE),
version 3 or, at your option, any later version. It comes without any warranty.

The built-in symbols (`crates/cw-kicad/src/seed_symbols.kicad_sym`) and footprints
(`crates/cw-pcb/src/seed_footprints.kicad_mod`) are from KiCad's libraries and keep
[their own licence](https://www.kicad.org/libraries/license/), CC BY-SA 4.0 with
an exception for designs that use them.

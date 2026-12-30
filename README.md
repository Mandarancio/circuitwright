# Circuitwright

Circuitwright is an open-source workbench for electronics. You describe a
circuit as code, and the schematic, the board, the simulation and the heat map
follow from it as you type. The files it writes open in KiCad 10.

It is a desktop application written in Rust, with a command line for scripts
and CI and a language server for other editors.

![The window with the code of a 555 blinker beside its schematic, PCB and 3D view](docs/images/design.png)

## See it at work

[![From an empty project to four inputs on a board, then the whole instrument with its stackup, Edit mode and 3D view](docs/images/showcase.webp)](docs/video/showcase.mp4)

[The whole video](docs/video/showcase.mp4) (4:25, with captions and no sound)
goes from the first line of a new project to the files for the maker. The board
at its end is [`examples/quad`](examples/quad).

> **Status:** version 0.1, in active development. The language and the file
> formats may still change. Check a board in KiCad before you have it made.

## What it looks like in code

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

There are no coordinates for the schematic: parts are placed and wired for you.
Supplies are signs at the pins, and a net that goes far has its name at each end
instead of a long wire. Click a name, and dashed lines show where it goes on.
[The language guide](docs/language.md) has the rest.

## Features

- **Circuit code:** reusable circuits with parameters, modules over several
  files, your own parts, and tests of voltages, currents and values.
- **Views side by side:** code, schematic, PCB, 3D, plots, thermal and more, in
  areas that you split and arrange. A part picked in one, or in the
  code, is lit in the others, which move to it. The schematic shows the whole
  circuit, one file, or one circuit in use.
- **Board:** standard sizes for DIN rail cases, enclosures and add-on boards,
  mounting holes, planes, more than two layers, and an autorouter for all nets
  together, with differential pairs and equal lengths, around the tracks that you
  lay by hand. After an edit only what changed is routed again.
- **Edit** in the PCB and the schematic view: move and turn parts, lay tracks,
  pairs, vias and planes, connect pins. Each change is written into the code.
- **Reuse:** lay a circuit out once and place it as a whole, turned or on the
  other side, as often as you need it.
- **Impedance:** `pair D_P, D_N 90ohm` or `route RF 50ohm`. The widths follow from
  the stackup, one of JLCPCB's or OSH Park's or your own, kept as a file.
- **Simulation:** operating point, AC, transient and DC sweeps with ngspice,
  using the SPICE models of the makers, and an estimate of the heat on the board.
- **Parts:** search in the KiCad libraries you have and among the parts of
  JLCPCB and LCSC; import from SnapMagic, Ultra Librarian and SamacSys.
- **Editing:** completion, renaming and go to definition, with the keys of Vim
  or Helix if you like. The [language server](docs/editors.md) brings the same
  names and errors to Emacs, Neovim and Helix.
- **Assistant:** optional, with a local model through Ollama or any server that
  speaks OpenAI's protocol. It changes your code only when you accept.

The curves, heat and tests of a simulation:

![The Simulate workspace with the curves of the blinker](docs/images/simulate.png)

The parts in KiCad's libraries, with symbol, footprint and 3D model:

![The Parts workspace with a search for the NE555](docs/images/parts.png)

## Install

You need a recent stable [Rust](https://rustup.rs) (edition 2024) and, for some
features:

| Program | Needed for |
|---|---|
| [KiCad 10](https://www.kicad.org) and its libraries | library parts, real footprints, the 3D view, Gerbers |
| [ngspice](https://ngspice.sourceforge.io) | simulation, tests and heat |

From the root of this repository:

```sh
cargo xtask install
```

This installs `circuitwright` (the application, `cw` for short) and
`circuitwright-cli` (`cw-cli`) where cargo puts programs, usually
`~/.cargo/bin`. On Linux it also adds Circuitwright to your application menu and
makes it known for `.ecl` files.

## First steps

Open an example, a 555 timer that blinks an LED:

```sh
circuitwright examples/blinker
```

Or start a project and work on it without a window:

```sh
circuitwright-cli new my-board
circuitwright-cli --project my-board check    # errors, design rules, missing tracks
circuitwright-cli --project my-board sim      # simulate
circuitwright-cli --project my-board test     # run the tests in the code
circuitwright-cli --project my-board build    # KiCad files, netlist, list of parts
circuitwright-cli --project my-board export   # a KiCad project to go on with
```

To start from a KiCad project, choose **Import from KiCad…** in the welcome dialog,
or run `circuitwright-cli import amp.kicad_pro amp-ecl`. It takes over the
circuit, the board and its tracks, and leaves the KiCad project as it is.

`build --gerbers` adds the files for a board maker. Every command prints JSON;
see [the command line guide](docs/cli.md).

[`examples/sensor`](examples/sensor) shows a design split over several files.

[`examples/daq`](examples/daq) is a whole instrument: an RP2354A on USB-C with a
PMOD connector, and two inputs and two outputs of ±10 V at 16 bits behind an
isolation barrier. It needs KiCad's libraries, and routing its 90 parts takes
some seconds the first time. It is an example, and has not been built.

[`examples/quad`](examples/quad) is the same with four inputs, the board of the
video. The input is laid out once, in `lib/frontend.ecl`, and placed four times,
and the USB pairs are 90 ohm on a maker's stackup. It has not been built either.

![The board of the daq example, and its 3D view](docs/images/daq.png)

## Documentation

- [The `.ecl` language](docs/language.md)
- [The command line](docs/cli.md)
- [The linter's rules](docs/rules.md), and how to write your own
- [Using other editors](docs/editors.md)
- [Using AI assistants](docs/assistants.md), with an MCP server and a skill

## Development

```sh
cargo run -p cw-app -- examples/blinker    # run the application from source
cargo xtask                                # format check, clippy and all tests
cargo test -p cw-doc                       # the tests of one crate
```

Install KiCad and ngspice before you run the tests. Without `kicad-cli`, those
that compare with KiCad pass without checking anything.

| Where | What |
|---|---|
| `crates/cw-lang`, `cw-doc` | the language, and how code becomes a schematic and a board |
| `crates/cw-core`, `cw-netlist`, `cw-kicad` | the schematic, its nets, KiCad's files |
| `crates/cw-pcb`, `cw-view3d` | the board, routing and planes; the 3D view |
| `crates/cw-sim`, `cw-thermal` | ngspice and heat |
| `crates/cw-parts`, `cw-ai`, `cw-lsp` | the parts catalogue, the assistant, the language server |
| `crates/cw-build`, `cw-app`, `cw-cli` | what both programs share, and the programs |
| `emacs/ecl-mode` | the Emacs mode for `.ecl` |
| `python/` | an older, separate toolkit for circuits in Python |

[CLAUDE.md](CLAUDE.md) describes the architecture in detail.

## Licence

Circuitwright is free software under the [GNU General Public License](LICENSE),
version 3 or, at your option, any later version. It comes without any warranty.

The built-in symbols in `crates/cw-kicad/src/seed_symbols.kicad_sym` are from
KiCad's libraries and keep
[their own licence](https://www.kicad.org/libraries/license/), CC BY-SA 4.0 with
an exception for designs that use them.

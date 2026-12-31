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

The `blinker` example works without any of them. Install what you need:

| Program | Needed for |
|---|---|
| [KiCad 10](https://www.kicad.org/download/) with its libraries | parts of the libraries and most footprints, the 3D view, Gerbers, KiCad's checks, import |
| [ngspice](https://ngspice.sourceforge.io) | simulation, tests and heat |
| [Poppler](https://poppler.freedesktop.org) | rules out of data sheets |

On Ubuntu:

```sh
sudo add-apt-repository ppa:kicad/kicad-10.0-releases
sudo apt update
sudo apt install --install-recommends kicad ngspice poppler-utils
```

On Arch Linux:

```sh
sudo pacman -S kicad kicad-library kicad-library-3d ngspice poppler
```

Start KiCad once, so that it sets up its list of libraries.

## Where things are kept

| Place | What |
|---|---|
| `~/.config/circuitwright/` | settings, your layout of the window, latest projects, your own stackups |
| `~/.local/share/circuitwright/library/` | parts that you import for all projects |
| `.elec/` in a project | the layout of its window and its routed tracks; you can delete it |

Next: [your first board](getting-started.md).

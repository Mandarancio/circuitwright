# The `circuitwright-cli` command

`circuitwright-cli` does without a window what the application does: it uses the same code
and the same settings. Each command prints one JSON document, on stdout when it
succeeds and on stderr when it fails.

`cargo xtask install` installs it with the application. Their short names are
`cw-cli` and `cw`.

| Exit code | Meaning |
|---|---|
| 0 | It worked. |
| 1 | It failed; the document has a `code` and a `message`. |
| 2 | The command line was wrong. |

`--project` comes before the command and names a folder, a `.ecl` file or a
`.kicad_pro` file. Without it, the project is that of the current folder. A
folder of code begins with its `main.ecl`.

## Circuit code

```sh
circuitwright-cli new blinker                      # a folder with a circuit to start from
circuitwright-cli new lamp --firmware              # the same with a program: a lamp on a Raspberry Pi Pico
circuitwright-cli --project lamp program           # electronics only or mixed, and which chips take a program
circuitwright-cli --project lamp program add U1    # give a chip one; `--file app.elf` for one you have
circuitwright-cli --project lamp program remove U1 # take it out of the code
circuitwright-cli --project lamp program build     # builds the firmware, which runs commands of the project
circuitwright-cli --project lamp program debug     # runs the programs with a port for GDB at each chip, until you stop it
circuitwright-cli --project lamp program timing    # the fastest clock of an FPGA's design, against the one asked for
circuitwright-cli --project blinker check          # errors, design rules, missing tracks
circuitwright-cli --project blinker check --strict --kicad   # and KiCad's own checks
circuitwright-cli --project blinker sim            # operating point, curves, heat, tests
circuitwright-cli --project blinker sim --csv out  # and the curves as tables in out/
circuitwright-cli --project blinker test           # only the tests; exit code 1 if one fails
circuitwright-cli tools try firmware               # build and run something small, to see that the tools for it work
circuitwright-cli --project blinker build          # files for other tools in blinker/build/
circuitwright-cli --project blinker export         # a KiCad project in blinker/kicad/
circuitwright-cli import amp/amp.kicad_pro amp-ecl # a project of code from one of KiCad
circuitwright-cli fmt --check blinker/main.ecl     # whether the code is laid out
circuitwright-cli guide                            # the guide to the language, in Markdown
circuitwright-cli formats                          # standard boards and cases, with their sizes
circuitwright-cli stackups                         # the makers' stackups, the project's and your own
```

- `kind` is `electronics` or `mixed`, and `chips` has those that take a program: `programmed` tells whether the code has one,
  `supported` whether we can do something with it. `program add` writes [files to start from](firmware.md), over none that
  is there; `next` says what to do then. `build` writes the pins of an FPGA beside the other files.
- `check` fails with `problems` when the code has errors, and with
  `design_rules` when the board breaks its rules. Connections that have no track
  yet are counted in `board.unrouted`, and are no failure without `--strict`, which
  fails with `unrouted`. `board.layers` is
  how many layers of copper it has. `board.outline_in_code` is false when the code gives no size: the edge is then only a guess.
- `check --kicad` also has KiCad check the schematic (ERC), the board (DRC) and
  whether the two agree. `kicad.findings` has what it finds, with the lines of the code it is
  about in `places`. Errors fail with `kicad_rules`; warnings do not. It needs
  `kicad-cli`, from KiCad 10. See [KiCad's checks](#kicads-checks).
- The tracks of a board that takes a while are kept in `.elec/routes`, and only
  what has changed is routed again. Delete the file to route all of it anew.
- `sim` lists the parts it left out for want of a model in `left_out`.
- `test` also fails when a test could not be run. A `note` tells with what seed a test failed, or that a temperature is a guess.
- `build` writes a KiCad schematic (`.kicad_sch`) and board (`.kicad_pcb`), the
  netlist (`.net`) and the list of parts (`.csv`). `--out <dir>` names another
  folder, `--gerbers` adds what a maker needs (Gerbers of the copper, solder
  mask, paste, legend and edge, and the drill file), and `--glb` a 3D model;
  those two need `kicad-cli`. Files of the same name are replaced. Nothing is written when the
  code has errors.

## To and from KiCad

`build` writes files to look at or to make the board from, and replaces them each
time. `export` writes a project to go on with in KiCad: the schematic, the board
with its tracks, the design rules and net classes, and libraries of the
symbols, footprints and 3D models that KiCad has not. It goes to `kicad/`, or to
`--out <dir>`. What was changed in KiCad since is replaced only with `--force`.

`import <KiCad project> <folder>` makes a new folder of code, and changes nothing
in the KiCad project. It needs `kicad-cli`, from KiCad 10.

- Each sheet becomes a file, and the board `board.ecl`, with the parts,
  tracks, vias and planes where they were. Symbols and footprints of the
  project's own go to `library/`.
- Names that the language does not take are changed: `USB_D+` becomes `USB_DP`.
- The nets are compared with KiCad's before anything is kept.
- `differences` lists what could not be taken over, such as areas to keep free of
  parts; the beginning of `main.ecl` has the same list. The drawing of the
  schematic is made anew.
- A sheet that is used several times becomes a file for each use.

- The net classes become `route` and `pair` lines with their `class`. On a board that has
  its tracks they end with `off`, so that the router adds nothing.
- The design rules (`.kicad_dru`), the severities and the exclusions come along, as told below.

In the application both are in the File menu, and the import in the welcome dialog.

## KiCad's checks

`check --kicad`, or **Check with KiCad** in the Problems view, goes by two files
beside `main.ecl`, both optional. An import makes them, and `export` passes them on.
For a project that you already have, **File > Checks and KiCad rules…** takes them from a
`.kicad_pro` or `.kicad_dru`. The same dialog makes connections without a track count as
errors in the application, as `check --strict` does here.

- `kicad.kicad_dru`: design rules in KiCad's own language. The autorouter also
  goes by the simple ones: see [the language guide](language.md).
- `kicad.toml`: how much each check counts, and findings that are meant to be so:

```toml
[board]                      # `error`, `warning` or `ignore`
silk_overlap = "ignore"

[schematic]
pin_to_pin = "error"

[[excluded]]
check = "courtyards_overlap"
of = ["J1", "U3"]            # the parts and nets that it is about
why = "The shield goes over the connector"
```

`# allow: courtyards_overlap` on the line of a part does the same as an exclusion. KiCad
knows its exclusions by the exact place on the board, so `export` does not write
them: in KiCad itself such findings show again.

`kicad.open_pins` counts pins without a connection, which the linter's own rule
`unconnected` looks at.

## In CI

To check a project on each change:

```sh
circuitwright-cli --project board check --strict --kicad
circuitwright-cli --project board test
```

The first fails on errors, broken rules, connections without a track and what KiCad
takes for an error. Leave `--kicad` out where KiCad 10 is not installed. As a job on GitHub:

```yaml
jobs:
  board:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v6
      - run: |
          sudo add-apt-repository --yes ppa:kicad/kicad-10.0-releases
          sudo apt-get update
          sudo apt-get install --yes kicad ngspice
      - run: cargo install --locked --git https://github.com/Mandarancio/circuitwright cw-cli
      - run: circuitwright-cli --project board check --strict --kicad
      - run: circuitwright-cli --project board test
```

## Rules of the linter

```sh
circuitwright-cli --project blinker rule list      # those in force, and those suggested
circuitwright-cli --project blinker rule show decoupling
circuitwright-cli rule guide                       # how one is written, in Markdown
circuitwright-cli --project blinker rule propose usb-cc cc.toml   # - reads stdin
circuitwright-cli --project blinker rule learn eval.kicad_pro     # from a design that works
circuitwright-cli --project blinker rule extract ne555.pdf        # from a data sheet, or https://…
circuitwright-cli --project blinker datasheet ne555.pdf           # only its pages that matter
circuitwright-cli --project blinker rule approve usb-cc
circuitwright-cli --project blinker rule reject usb-cc
```

A suggested rule does nothing until it is approved. `would_warn` has what it
would say about the project now. `rule extract` sends pages to the language model
of the assistant's settings, and tells where in `sent_to`; `left_out` has what the
model said that the text does not bear out. [Rules of the linter](rules.md) has the rest.


## Models of chips

```sh
circuitwright-cli --project thermostat model list               # those in use, and those suggested
circuitwright-cli --project thermostat model guide              # how one is written
circuitwright-cli --project thermostat model propose tmp102 tmp102.toml
circuitwright-cli --project thermostat model extract tmp102.pdf --part U2   # from a data sheet, or https://…
circuitwright-cli --project thermostat model approve tmp102     # or reject
```

[A model](models.md) lets a sensor on I2C or SPI answer the firmware. A suggested one does nothing until you approve it; `check`
lists what to compare with the data sheet first, and `model approve` says which line to add to the code. `model extract` sends
pages to the language model of the Assistant's settings, as `rule extract` does.

## Parts

```sh
circuitwright-cli part search dual opamp           # in the libraries on this computer
circuitwright-cli part search soic-8 --footprints
circuitwright-cli part show Timer:NE555P           # pins, data sheet, footprints that fit
circuitwright-cli part online ldo 3.3v             # parts on sale, with symbol and footprint
circuitwright-cli --project blinker part fetch C7593   # its drawings, from EasyEDA
circuitwright-cli part sites LM358                 # pages of SnapMagic, Ultra Librarian, SamacSys, …
circuitwright-cli --project blinker part import ~/Downloads/LIB_X.zip
circuitwright-cli part import --mine https://github.com/a/b/blob/main/X.kicad_sym
```

- The libraries are KiCad's, the user's own
  (`~/.local/share/circuitwright/library`, or `$CIRCUITWRIGHT_LIBRARY`) and the
  project's folder `library`. Each has `symbols/`, `footprints/` and `models/`.
- `model_of` names another footprint whose 3D model is shown for this one,
  because its own is not on this computer: one with the same pads, or for
  packages without leads one of the same size.
- `import` takes `.kicad_sym` and `.kicad_mod` files, folders and `.zip`
  archives. Without `--mine` the parts go to the project. A symbol of the same
  library and name is replaced.
- `sites` prints addresses and sends nothing. These sites want an account and
  a browser: download the part there for KiCad, with its 3D model, and give the
  `.zip` to `import`. That knows the archives of SnapMagic (SnapEDA), Ultra
  Librarian and SamacSys: it names their libraries by the part, and gives the
  3D model to a footprint that does not name it. Each site has its own terms.
- `online` sends the words to jlcsearch.tscircuit.com, which lists the parts of
  JLCPCB and LCSC. `symbol` is what the libraries here have for the part, going
  by its number: compare its pins with the data sheet.
- `fetch` copies the symbol, footprint and 3D model of EasyEDA's library, by the
  number at LCSC. These are copyright JLCEDA/EasyEDA, whose licence allows
  commercial designs only within EasyEDA. The command fails with `licence`, and
  prints the terms, until you accept them: in the application under `Settings`,
  or with `easyeda = true` in the settings. The number is sent to easyeda.com.

## Either kind of project

`netlist [--format json|sexpr]`, `nets` and `components` read the circuit from
code or from a KiCad schematic. Where a folder has both, they read the KiCad
one; name the `.ecl` file to get the other.

## KiCad projects

`circuitwright-cli --help` lists the commands that make and change KiCad projects.

## Settings

`sim` and `test` read `~/.config/circuitwright/settings.toml`, which the
application's Settings dialog (Ctrl+,) writes:

```toml
ngspice_path = "ngspice"   # the simulator, not under [tools]
ambient_c = 25.0           # the temperature around the board
code_size = 13.5           # for the window only, as are the next ones
scale = 1.0
save_before_build = false  # true: unsaved files are saved without asking
easyeda = false            # true: the licence of EasyEDA's library is accepted

[tools]                    # where programs are that are not found: see `tools`
verilator = "/opt/verilator/bin/verilator"
pico-sdk = "~/pico-sdk"

[keys]                     # only those that differ from the usual ones
rename = "F6"
save-all = "Ctrl+Alt+S"
simulate = ""              # no key
```

---
name: circuitwright
description: Use when designing, changing, simulating or reviewing electronics written as circuit code (.ecl files) with Circuitwright - schematics, boards, parts, SPICE tests, KiCad export - or when the user asks for a new circuit or board and works with Circuitwright.
---

# Circuit design with Circuitwright

A design is code: `.ecl` files, beginning with `main.ecl`. The schematic, the
routed board, the simulation and the KiCad files all follow from it. Change the
code, never the files in `build/`.

## Tools

Use the MCP server `circuitwright` when it is there, else the command line. Both
answer with the same JSON.

| To | MCP tool | Command |
|---|---|---|
| learn the language | `language_guide` | `circuitwright-cli guide` |
| start a project | `new_project` | `circuitwright-cli new <name>` |
| find errors, route, check rules | `check` | `circuitwright-cli --project <dir> check` |
| have KiCad check it too | `check` with `kicad`, `strict` | `… check --kicad --strict` |
| run the tests | `test` | `… test` |
| simulate | `simulate` | `… sim` |
| see what is connected | `nets`, `components` | `… nets`, `… components` |
| see the linter's rules | `rules` | `… rule list` |
| suggest a rule | `rule_guide`, `propose_rule` | `circuitwright-cli rule guide`, `… rule propose <name> <file>` |
| read a data sheet | `read_datasheet` | `… datasheet <file.pdf> [--part U3]` |
| suggest how a chip answers on its bus | `model_guide`, `read_datasheet`, `propose_model` | `circuitwright-cli model guide`, `… model propose <name> <file>` |
| rules from a reference design | `learn_rules` | `… rule learn <design> [--part U3]` |
| find a part or footprint | `search_parts` | `circuitwright-cli part search <words> [--footprints]` |
| see its pins and footprints | `show_part` | `circuitwright-cli part show <Lib:Name>` |
| find a part on sale | `search_online` | `circuitwright-cli part online <words>` |
| bring one into the project | `import_part`, `fetch_part` | `circuitwright-cli part import <file>`, `… part fetch <C number>` |
| list standard boards and cases | `board_formats` | `circuitwright-cli formats` |
| list stackups, the user's own too | `stackups` | `circuitwright-cli stackups` |
| lay out the code | `format_code` | `circuitwright-cli fmt <file.ecl>` |
| write KiCad files, Gerbers | `build` | `… build [--gerbers] [--glb]` |
| start from a KiCad project | `import_kicad` | `circuitwright-cli import <file.kicad_pro> <new folder>` |
| go on in KiCad | `export_kicad` | `… export` |

Edit files with your own tools; `read_code` and `write_code` are for when you
have none.

## How to work

1. **Read the language guide first**, each session. Do not guess at syntax.
2. **Settle what matters**: supply, currents, signal ranges, connectors, size or
   case. Ask only for what changes the design; state what you assume.
3. **Look up every part.** Search, then show it, and take its pin names from the
   answer. Names and pin numbers from memory are often wrong.
4. **Write a stage at a time** and `check` after each. Fix errors before going
   on. Large designs: a file for each stage, imported by `main.ecl`, with
   circuits for what repeats.
5. **State what must hold as `test` blocks**, such as supplies, dividers and
   currents, and run them.
6. **Do the board last**: outline, connectors at the edges, chips, then the small
   parts around them. `check` again.
7. **Report** what passed with its numbers, and what was not checked.

## The circuit

- Follow the data sheet for capacitors, pull-ups, unused inputs and enable pins.
  Where you do not have it, say so rather than make up a value.
- 100 nF at each supply pin, and more at each regulator, by its data sheet.
- Protect what leaves the board: ESD on data lines, a fuse or limit on power.
- Each LED needs its resistor. Check the heat of linear regulators:
  (Vin - Vout) × I.
- The usual sizes of parts are fine; give `pkg=` where it matters.

## The board

- Always write the outline: `size`, `format` or `outline`. Without it the edge
  is only a guess (`outline_in_code` is false).
- Put a decoupling capacitor next to its pin, and the pads of a `pair` side by
  side at both ends.
- Use `plane GND`; with four layers put it on `inner1`. Separate grounds get a
  plane each with `within`, and a gap under the isolator.
- Use as few layers as do: two, or `layers auto`, which takes four only when the
  tracks need them (`layers` in the result of `check`). Say `layers 4` where the
  design needs whole planes, and tell the user why.
- Widths by task: `route power 0.5mm`, `route U2 0.8mm` for all nets of a part,
  `route all 0.15mm at U3` around a chip with fine pins, then `route all`.
- Lay by hand only what matters, such as a switching loop or a sense line:
  `track U1.SW to 12, 8 to L1.1 width 1mm`. The rest is routed around it.
- `unrouted` above 0: give the parts there more room, turn one, or add layers.
  Do not only make the rules finer.
- `route GND` is not needed with a plane.

## The simulation

- Parts in `left_out` have no model and are not simulated: what they would drive
  reads 0 V. Never call such a net verified.
- When something says that a program is missing, `tools` (`… tools`) tells the command that installs it: give that to the user.
- A project is electronics only or mixed. `programs` (`… program`) tells which chips take a program, and `add_program`
  (`… program add U1`) gives one: the line in the code, and files to start from. Convert a project only when the user wants that.
  For an FPGA (iCE40, ECP5, AMD 7 series, GateMate, Gowin) it adds an `fpga` block, from which `build` writes the pins.
- `fpga_timing` (`… program timing`) tells the fastest clock of an FPGA's design. Run it when the design or its clock changes; without
  the tools it says which is missing.
- `circuitwright-cli … program debug` (no MCP tool, for it goes on until it is stopped) lets GDB look into the firmware on the circuit: start it in
  the background, take the line for GDB from its JSON, and call that with `-batch -ex …`. End it afterwards.
- `firmware U1 "build/app.elf"` runs the program of an RP2040, an RP2350, an ATmega, an STM32 or an ESP32 (for that the merged image, `build/app.ino.merged.bin`). `clock 8MHz` after the file tells the clock of an ATmega or an STM32 that has no crystal. It runs in the tests: `console U1 contains "ready" within 1s`,
  `send U1 "text"`, `running U1`. Build the file first; `test` tells in `warnings` what the pins and the board disagree on.
- `simulate { analog filtered }` has ngspice work out that net while the firmware runs, so that its ADC reads the real voltage of a
  filter. Without it the ADC sees a net without its capacitors.
- `behaviour U2 "models/tmp102.toml"` lets a sensor on I2C or SPI answer the firmware: a file with its bus, what it measures and
  its registers, from the data sheet. `set U2 temperature 18C` in a test sets what it measures,
  and `bus U2 contains "read 48: 12 00"` checks the bytes. See `docs/models.md`.
- A test with steps runs over time: `run 10ms`, `press SW1 bounce 3ms`, `drive in pwm 1kHz 40% 3.3V`,
  `set R4 2k`, `open R2`, then `level`, `count`, `duty`, `power` or `temperature`. Test what the circuit has
  to do, and the worst case, not only the voltages at rest. See the guide.
- `temperature` needs the part's `ThetaJA` from its data sheet; a `note` says when it is a guess.
- Models come from the maker's `.lib` file by `import`. A model that you write
  yourself must say that it is a simple one, and take its currents from its own
  pins, not from node 0.

## Before you say it is done

- `check` is `ok`, with no `problems`, no `violations` and `unrouted` 0. With
  KiCad 10 installed, run it with `kicad` and `strict` too, and mend what it finds. A problem
  with a `rule` is the linter's: mend the circuit, or, only where it is meant, add
  `# allow: <rule>` and the reason to the part's line.
- Where a data sheet asks for something that the linter does not check and that
  will matter again, suggest a rule with its source in `why`. Only the user
  approves it, so quote the page and the sentence: never run `rule approve` or write to `rules/` yourself.
- `test` passes, and you have read `left_out`.
- Say plainly that the design is not built or measured, and that pins,
  footprints and ratings need a look at the data sheets before it is ordered.
- `search_online` and part imports send words or numbers to other sites, and
  EasyEDA's licence is for the user to accept. Do not order anything.

# Features

- **Circuit code:** reusable circuits with parameters, modules over several
  files, your own parts, and tests of voltages, currents and values,
  also over time: press a button, drive a net, break a part, and check levels, edges and heat.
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
- **Rules:** widths and clearances by net, by class of nets and by area of the
  board; the simple rules of a `.kicad_dru` file count for the autorouter as well.
- **Checks:** a linter for the circuit with [rules of your own](rules.md), design rules,
  and KiCad's own electrical and board checks, each problem with its line in the code.
- **KiCad 10:** import a project with its board, tracks and net classes; export one
  to go on with there.
- **Simulation:** operating point, AC, transient and DC sweeps with ngspice,
  using the SPICE models of the makers, and an estimate of the heat on the board.
- **Firmware:** the program of an RP2040, an RP2350, an ATmega, an Arduino Uno, an STM32 or an ESP32 runs on the circuit, [live](firmware.md) with
  glowing LEDs, buttons to press and its console, and in tests, and [GDB](firmware.md#look-into-the-program) stops it with the whole board. Its ADC reads the [voltages of ngspice](firmware.md#nets-that-are-analog).
- **Models of sensors:** a chip on I2C or SPI answers by [a small file](models.md) with its registers. What it measures
  has a slider, and tests set it. A language model can draft it from the data sheet, for you to compare and approve.
- **Electronics only, or both:** a project can begin as either and become the other. A chip that takes
  a program is found, and gets one to start from that knows the pins of your board.
- **FPGAs:** ports by net, and the file of pins for Lattice's iCE40 and ECP5, AMD's 7 series, the GateMate and Gowin. A design in Verilog or VHDL [runs on the circuit](firmware.md#fpgas),
  live and in tests, also beside a microcontroller.
- **Builds:** firmware in C by CMake, in Rust by Cargo, or [by a command of yours](firmware.md#other-ways-to-build). What the
  compiler finds wrong leads to its line.
- **Tools:** a list of the other programs in the settings, and guides that lead to what is missing.
- **Parts:** search in the KiCad libraries you have and among the parts of
  JLCPCB and LCSC; import from SnapMagic, Ultra Librarian and SamacSys.
- **Editing:** completion, renaming and go to definition, with the keys of Vim
  or Helix if you like. The [language server](editors.md) brings the same
  names and errors to Emacs, Neovim and Helix. In C, C++, Rust, Verilog and VHDL the editor has the same by
  [their own language servers](editors.md#other-languages).
- **Assistant:** optional, with a local model through Ollama or any server that
  speaks OpenAI's protocol. It changes your code only when you accept.

The curves, heat and tests of a simulation:

![The Simulate workspace with the curves of the blinker](images/simulate.png)

The parts in KiCad's libraries, with symbol, footprint and 3D model:

![The Parts workspace with a search for the NE555](images/parts.png)

## What it needs

The language, the schematic, the board, the autorouter and the `blinker` example
work without other programs.

| Program | Needed for |
|---|---|
| [KiCad 10](https://www.kicad.org) and its libraries | library parts and their footprints, the 3D view, Gerbers, KiCad's checks, import |
| [ngspice](https://ngspice.sourceforge.io) | simulation, tests and heat |
| [Poppler](https://poppler.freedesktop.org) | reading data sheets |

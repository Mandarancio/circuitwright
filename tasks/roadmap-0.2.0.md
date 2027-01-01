# Roadmap for 0.2.0: firmware on the board, before the board is made

The goal is `spec-cosim.md`: run the real firmware against the circuit, and test both together.
This says in which order, what "done" means, and what the spike of 31 December 2026 found.
Commits carry the number of the milestone, as before.

## What 0.2.0 is

A developer points the code at an ELF file for an RP2040 or RP2350, presses Run, sees the LEDs and the
console, presses the buttons, and has tests of it in CI. Firmware reads modelled sensors, and analog
nets that ngspice solves.

Proposed for 0.3.0, so that 0.2.0 gets out: running FPGA designs (Verilator, GHDL, nextpnr), AVR and STM32,
and buttons to click in the 3D view. FPGA constraints are the last milestone here and may move there too.

## What the spike found

picoem at commit `26bbbbf`, firmware built with the Pico SDK for `pico2` and `pico`, release build, on one core of a Ryzen AI 9
HX 370. "1×" is as fast as the real chip.

| Firmware | RP2350 | RP2040 |
|---|---|---|
| computing all the time | 0.49× | 1.08× |
| GPIO toggled every 10 and 30 µs | 0.64× | 1.53× |
| mostly asleep (`sleep_ms`) | 3.2 to 3.6× | does not run, see below |
| computing, pins looked at every 8 cycles, not 64 | 0.26× | 0.71× |
| computing, every single cycle | 0.06× | 0.17× |

| With ngspice as a library, on an RC filter fed by the RP2350's pin | Speed | Mean of the filter against the pin's duty |
|---|---|---|
| ngspice at its own steps, 10 µs at most | 0.59× | 0.8 % off |
| ngspice at its own steps, 1 µs at most | 0.32× | 1.7 % off |
| ngspice stops at each edge of the pin | 0.44× | 0.03 % off |

What works: the unmodified ELF boots, on the RP2350 through its real boot ROM; the console; a button; the period of the toggled pin
is 40.00 µs, as it should be. ngspice asks our code for the level of a source at each step, and lets
us set the step, so it can follow the firmware without any change to ngspice.

What does not, though the spec counts on it:

- **PWM does not reach the pins.** Only GPIO and PIO do. With PWM on GPIO 15 no edge was seen. By the source, UART, SPI and I2C
  do not reach them either; they are only seen as bytes.
- **The ADC has no input.** It returns a made-up pattern.
- **I2C has no other side.** No address answers, and the SDK's `i2c_write_blocking` then hangs for good, where
  a real chip returns an error.
- **SPI takes a device only on the RP2350**, byte by byte, by its chip select.
- **The RP2040 stands still when it sleeps**: its clock stops, so `sleep_ms` never ends. It also needs the B2 boot ROM and a start past it.

So a chip on the RP2350 is not "mostly glue code": the peripherals need work, in picoem itself.

## Decisions

| Question of the spec | Answer |
|---|---|
| Is picoem fast enough? | Yes for what is mostly asleep, as most firmware is; a busy RP2350 runs at about half speed. The window shows the speed |
| Depend on picoem or keep a fork? | A fork, pinned to a commit: the gaps above are inside it. Offer the changes upstream |
| How long is the window? | 64 cycles inside the engine. An edge has its time to that: 0.4 µs. Shorter only while something needs it |
| How do the buses run? | As bytes, inside the engine's step, so that a model answers in time. Pins show the bus only for traces |
| Script language | Rhai: Rust only, no file or network access unless given, limits on work and memory. Only when register maps do not do |
| Build the firmware? | No, load a finished file |
| ESP32 early? | No |

## Milestones

### R14: tests over time

Needs no emulator, and firmware tests use the same steps later.

- [x] A `test` as a list of steps: `run`, `press`, `release` with `bounce`, `set`, `drive`, `open`, `short`
- [x] Checks: `voltage`, `current`, `power`, `level`, `frequency`, `duty`, `count`, `delay`, with `within`, `for` and `settled`
- [x] `temperature` of a part from its mean power; a warning when its `ThetaJA` is not given, and skipped, with the reason, when its power is not known
- [x] The kinds `button`, `switch` and `potentiometer`, with symbol, footprint and simulation
- [x] A seed for each random thing, printed on failure; `repeat 20`
- [x] The tests of today keep their meaning. Guide, completion, `ecl-mode`, Tests view, `circuitwright-cli test`

Done when a debounce filter of a resistor and a capacitor passes a test with a bouncing button, and a transistor's temperature is
checked at two loads. How: ngspice runs once per test for as long as its steps last, with sources and switches that follow them, and the
checks read the curves. No library yet.

### R15: firmware on the RP2350 and RP2040

- [x] The fork of picoem: PWM on the pins, the RP2040's clock while it sleeps, an I2C that answers and refuses as the chip does
- [x] Skip the time while both cores sleep
- [x] The crate `cw-cosim`: the trait `Engine`, time, the resolved nets with pull-ups from the circuit, conflicts and floating inputs
- [x] `firmware U3 "build/app.elf"`: ELF, HEX and UF2; which GPIO is which pin of the package
- [x] Live: runs on a thread of its own, with stop and the speed beside Run, and reset in its view. It needs no word in the code: a project
  with `firmware` has the button
- [x] LEDs that glow and buttons to press in the schematic; the console, which also sends; traces of nets
- [x] The file built anew is loaded anew
- [x] Checks and steps `console`, `send`, `running`, and `when`
- [x] The test programs blink, button, UART echo and PWM, for both chips, with their source, run in CI
- [x] USB serial for the console, for projects that print only there: RP2350 and RP2040

Done when an example with a light and a button runs from the window, and passes a test with a bouncing button there and in
`circuitwright-cli test`.

### Kinds of project (asked for on 31 December 2026)

- [x] A project is electronics only or mixed, by its code alone; the bar at the bottom, `check` and `program` say which
- [x] Chips that take a program are found, and the project is converted in the window, the command line and by MCP, and back
- [x] A new project of either kind

### R16: models of other chips

- [x] `behaviour U8 "models/tmp.toml"`: registers, inputs with a slider, I2C and SPI
- [x] SPI on the RP2040 too
- [x] `bus` checks, and a trace of the bytes
- [x] Formulas in Rhai for what is in a register, with limits on work and memory
- [x] Scripts for what registers cannot say, such as commands or a measurement that takes time
- [x] Drafts from a data sheet, in `models/proposed`, for the user alone to approve, as with rules
- [x] The test programs I2C read and SPI read

Done when firmware reads a modelled sensor while the user moves its slider.

### R17: firmware and analog together

- [x] ngspice as a library, stopping at each edge. It keeps one circuit per process, so it runs in a process of its own, where a crash
  does not take the window down either
- [x] `analog` nets; the voltage of an ADC input in the fork of picoem; the test program ADC read
- [x] `volts(…)` in models
- [x] `temperature` of a part that firmware drives, by its power over several periods
- [x] The library in the AppImage's guide, in CI and in the message when it is missing

Open: digital inputs see an `analog` net up to 50 µs late, a `sine` that a test drives goes there in steps, and a long Live run keeps all
of ngspice's curve in memory.

Done when firmware measures the filter of the `daq` input within 1 % of plain ngspice, and a test checks the temperature of a part driven
by PWM.

### R18: pin files for FPGAs

- [x] The block `fpga`, with ports by net (made with the kinds of project)
- [x] PCF and LPF; what a format cannot say is told
- [x] A port without a pin and a used pin without a port are told
- [x] The rule `fpga-bank`, where the banks are known

Done when an iCE40 example's file is accepted by nextpnr.

### Release

- [x] An example with firmware, its source and its built file
- [x] The guide "Firmware on the board", for the wiki too, and the features and web page
- [x] A new video, which also ends the old name "Plots"
- [ ] Tag `v0.2.0` once the tests on GitHub pass

## Risks

- **Two engines on a fast bus**, such as an RP2350 and an FPGA: at 8 cycles a step the RP2350 runs at a quarter of its speed. Not in 0.2.0.
- **picoem's timing** is its own claim, apart from the one period measured here. Tests should allow for some microseconds.
- **USB serial**: many projects print over USB, not over a UART. Done: the fork of picoem has USB on both chips, and `cw-cosim/src/usb.rs`
  is the computer at the other end.
- **The boot ROMs** go into our program. The RP2350's is under BSD 3; of the RP2040's some files are excepted from that, by the `NOTICE` of picoem: settle this before a release with it.
- **CI is slower than a laptop**: tests of firmware should need less than a second of the chip's time.

## Left from before

Still open in `rebuild-plan.md`, and not part of this goal: a small local language model, pairs drawn over several layers, and
`layers auto` beyond four. (Areas free of copper that library footprints bring along: done.)

# Roadmap 0.3.0

Goes on from `roadmap-0.2.0.md`, with what was left out there so that 0.2.0 gets out. R16 and R17 of that are still open and
come first in a release.

## First: fixes

- [x] FPGA simulation with Verilator 5.020, which Ubuntu 24.04 has: it does without `--pins-inout-enables`, and only a design with an
  `inout` port on the board needs a newer one, which is told
- [x] Verilator in the tests on GitHub, so that those of FPGAs no longer skip
- [x] When a curve crosses a threshold is worked out between the samples: with ngspice 42 a test read 4.008 ms, not 3.9 ms (`69671ce`)
- [x] Build uses the old file when there are unsaved edits, without a warning (the dialog for it is in R28)

## Kept in the roadmap of 0.2.0

- Models of sensors and chips over I2C and SPI: R16
- ADC inputs, with ngspice and firmware running together: R17
- The rule `fpga-bank`: R18

## R19: FPGA designs run

- [x] Verilog and SystemVerilog by Verilator, in a process of their own
- [x] Ports on the nets, both ways and with pulls; clocks by themselves or from another chip
- [x] In timed tests and live, with `$display` on the console; a change to a source is loaded anew
- [x] An FPGA and a microcontroller on the same nets
- [x] Designs that could change the computer are refused
- [x] An example with an iCE40, its source and its tests: `examples/dice`
- [x] VHDL, by GHDL
- [x] Models of the makers' primitives: `SB_PLL40_CORE`, `SB_RGBA_DRV`, `SB_IO` and five more of the iCE40
- [x] More than 64 ports: up to 128

## R20: does it meet its timing

- [x] nextpnr for the iCE40 and the ECP5, from the block `fpga` and our file of pins
- [x] The rule `fpga-timing`: the clock reached against the clock asked for; "no timing check for this FPGA" for others
- [x] The rule `fpga-clock`

## R21: tools

- [x] All other programs in one list, with their places in the settings
- [x] Guides for simulation, KiCad, firmware, FPGA designs and data sheets
- [x] Firmware is built from the Live view and by `program build`
- [x] `tools` on the command line and for assistants
- [x] A guide to the assistant's model, like the others
- [x] The guides as a full wizard: they install after one confirmation, set the paths, then check each tool
- [x] The wizard fetches the Pico SDK, for which no package manager has an entry
- [x] It ends with a real trial: build and run the lamp's firmware, and a small FPGA design
- [x] It is offered on the first start, and wherever a missing tool stops something. The Live view does so already
- [x] The language servers of R27 in it
- [x] The steps for Verilator, the Arm toolchain and the Pico SDK on the installation page, which only lists them now
- [x] Tutorial: firmware on the board, from an empty project to a passing test (also the guide that the release of 0.2.0 asks for)
- [x] Tutorial: an FPGA design on the board

## R22: AVR

- [x] simavr as a process of its own, for its licence is GPL 3.0
- [x] A chip is offered only when it passes the fixed programs: blink, button, UART echo, I2C read, SPI read, ADC read
- [x] The clock from the code, a crystal or the board, a program to start from, and a guide for avr-gcc and simavr
- The ATtiny chips and the ATmega328PB: see R30

## R23: STM32

- [x] Renode as a process of its own, by a socket of ours: its processor, with our own parts at the pins, for its timers, clocks and buses are not exact enough
- [x] The same fixed programs, built with ST's own drivers, by asking, by interrupts and by DMA: the F0, F1, F4 and G0 chips
- [x] A crystal or `clock` for the clock, a program to start from, projects of STM32CubeMX, and a guide for the Arm compiler and Renode
- [ ] Later: USB, CAN and the RTC
- The L0, L4, G4 and H7 chips: see R29

## R24: the 3D view

- [x] Lights glow there while the design runs live
- [x] A click presses a button

## R25: debugging firmware

GDB on the simulated board.

- [x] Breakpoints, step, registers, memory and variables, by a local GDB port
- [x] The whole board pauses when the firmware stops
- [x] Both cores as GDB threads
- [x] A ready launch file for VS Code, and a guide
- [ ] Later: stop on an event of the circuit, such as a net going high

## R26: several chips on one board

- [x] Two microcontrollers, or a microcontroller and an FPGA, run together and act on each other's pins
- [x] Serial (UART) between chips, a microcontroller that talks to an FPGA included: the bytes are levels on the wire
- [x] SPI and I2C between chips, a microcontroller that talks to an FPGA included. A microcontroller can itself be the device: each of those that we run
- [x] The Live view and the console clearly apart by chip, with start, stop and reset for each
- [x] Tests of the talk between chips, such as the bytes on a bus (with the `bus` checks of R16)
- [ ] Each chip on a processor core of its own, if two busy chips prove too slow
  - Measured: a second of a program that never sleeps takes 1.1 s on an RP2040 and 1.9 s on an RP2350, and twice that for two of them; one that sleeps takes some milliseconds. Chips that are wired have to agree every 1 to 10 µs, so that threads would gain little there. For later
- [x] An example with a microcontroller and an FPGA, with both sources and a test of both (`examples/wave`)

## R27: languages in the editor

- [x] Tree-sitter colours for C, C++, Rust, Verilog, VHDL, CMake and TOML, in place of today's Rust colours for all
- [x] A Tree-sitter grammar for `.ecl`, which other editors can use too
- [x] Language servers for completion, live errors, go to definition and rename
  - [x] The usual ones: clangd for C and C++, rust-analyzer for Rust, and one each for Verilog and VHDL
  - [x] clangd gets the `compile_commands.json` of the build
- [x] A page of the settings for languages: server, arguments, file types and formatter, with usual ones that work and a way to add a language

## R28: building programs

- [x] Unsaved edits before a build
  - [x] A dialog that names the unsaved files: "Save and build" (the usual one), "Build the saved version" or "Cancel"
  - [x] A checkbox "Always save before building", which can be changed later in the settings
  - [x] The same before a live run or the tests, where they use the saved files
  - [x] A key for "build and run"
- [x] Errors of the compiler in the Problems view, with a click to the line
- [x] Settings for the environment of a build: compiler, path of the SDK and command, for each project or chip
- [x] Firmware in Rust, built with Cargo
- [x] Ask before running a build or a server's command that comes with someone else's project

## R29: more STM32s

Each family is offered only when it passes the same fixed programs as the others, built with ST's drivers.

- [x] L4 and G4: close to the G0 in their parts, with another converter and other DMA
- [x] L0
- [x] H7 with one core, H723 to H753: its clocks, memories, SPI and DMA are of their own kind
- [x] Programs that keep something in their flash, on each family
- [ ] Later: the H7 with two cores, H7A3, L010, L4+; injected conversions, ADC3 of an L4, a G4 and an H723, SPI4 on, I2C4, TIM20; what the caches of an H7 do to DMA

## R30: more AVRs

- [x] ATmega328PB, with the second one of each of its buses
- [x] ATtiny25/45/85, 24/44/84 and 2313/4313, which lead I2C and SPI by their USI; that is ours, for simavr's does not know of open drains
- [ ] Later: an ATtiny as the device on a bus

## Asked for on the way

- [x] Workspaces **Firmware** and **Live** for projects with a program; starting the program goes to **Live**

## R31: ESP32

By [esp-emu](https://github.com/espressif/esp-emulator), Espressif's own emulator: Apache 2.0, a ready program for Linux and macOS, nine chips from the
ESP32 to the S31, unchanged firmware of ESP-IDF, Arduino and esp-hal. It lets another program hold its clock and tells each edge of
a pin with its time. Tried with 1.7.0 on an ESP32-C3, held in steps of 10 µs: about 25 µs for each step. The forks of QEMU (Espressif's, and that of
PICSimLab, which Velxio uses) are GPL, have fewer parts and no such clock.

What the trial showed, to be kept in mind:

- It tells a pin that is let go as high. The direction and the pulls come from the registers over its port for GDB. Ask before a grant of
  time: then it costs nothing, while a chip that stands still answers only after 10 ms.
- `--gdb-halt` holds it at its first instruction until we are there, so nothing is missed.
- The port for GDB listens on all interfaces, for one caller. Be the first there, before the chip runs.
- By default the firmware reaches the user's network. Give it `restrict=yes`, and for names an address that leads nowhere, for that alone is let through.
- It can outlive who started it: end it ourselves. Keep `ESP_EMU_DISABLE_AUTOUPDATES=1`.
- I2C, SPI and UART come as bytes, as from simavr; the levels are made here. While a device has not answered, its time stands still.
- `--console usb-jtag` leaves UART0 to us, with the time of each byte. All of it goes over one connection, and a second registration replaces the first: that
  is how claims follow the pins that the program chooses.
- It answers on its port for GDB only when it is granted 1 µs or more, and not at all while a transfer waits. So the registers of SPI are those of the step before.
- SPI goes to a claim whose pin the program drives low, and to none when two are. So we claim one pad of its flash alone, made a GPIO and driven low from outside,
  and the real select is a level on the nets. That works for a select by the program and by the controller.
- It runs by itself until it has heard of us, so it is reset right after: from there each run is the same.
- On the ESP32 a select by a pin of the program reaches no claim. Routing the controller's own select (`CS0`) to the pad of the flash does, on all chips.
- The ESP32's driver reads the last byte on I2C by a request of its own, as others do from the 32nd on. So whether a byte is refused is known only later.
- The ESP32 has the pulls of its RTC pins elsewhere (`RTC_IO`), and the older ones run their bus at the crystal's 40 MHz until the bootloader is through.
- It has no third serial port, and on the ESP32 it keeps what the ROM says to itself.
- It gives one serial port to each connection, so there are two. Both hold the clock, and both register while it stands at one place: what each grants
  counts from there, and only who has granted least is told of a stop.
- Its bus and its port for GDB are two connections: on a busy computer it may see what we grant before what we ask. Then a transfer may begin with our question
  unanswered, and each waits for the other. So what it owes is kept in order (`owed`), and waited for only a moment.
- With `--console usb-jtag` its own input and output are the console at the USB port, written before it tells that it stands still.
- What is asked at its port for GDB just after `c` is answered one grant late, and a stop in the midst of a grant says nothing on the bus. The next stop
  there still counts from the end of that grant.
- It tells the registers of every Xtensa in the order of the S3; the GDB of the ESP32 and that of the S2 each have another.
- As the device on SPI it is handed a whole transfer and answers it at once. What it will send is read from its memory when the first bit is due: by the list of its DMA, or
  from its buffer. After a use with DMA the emulator does not go back to the buffer.
- It gives up when a read has no answer for 5 s. Never wait for it to stand still after writing to it, unless all was written at once: the program may have begun a transfer.
- `EnDrive` low and high is the reset; the emulator's time then starts at 0 again.

- [x] The engine: clock, pins, pulls and the serial port, for the ESP32-C3
- [x] I2C, SPI and ADC on the nets
- [x] The second serial port, and the console at the USB port of the chip
- [x] Being a device on SPI, but for the ESP32 and S2, which the emulator does not have as such
- [ ] Later: being a device on I2C, when the emulator has it. Until then the user is told
- [x] The fixed program, built with Arduino
- [x] The ESP32, S2, S3, C5, C6 and H2, each passing the same program
- [x] The console over USB of the S2 and of an S3 with TinyUSB, and a crash of the program told, which fails the check `running`
- [x] The selects of SPI beside the first, which ESP-IDF gives to the second device on a bus
- [x] The tools with their guide, a sketch to start from, and building it with Arduino
- [x] Building a project of ESP-IDF, and its merged image, without a command in the settings
- [x] GDB for the user

## R32: FPGAs of AMD Xilinx, Cologne Chip and Gowin

By the open tools: openXC7 and Project X-Ray for the 7 series, Project Peppercorn for the GateMate, Project Apicula for Gowin. Each with Yosys and nextpnr.

- [x] The files of pins: XDC, CCF and CST, with pulls, drive and clocks as far as each has words for them
- [x] Which pins are free, which take a clock, and which supply feeds the bank of each
- [x] The timing check, tried on a Zynq 7020, a GateMate A1, a GW1NR-9C and a GW2A-18C
- [x] Models of the makers' cells, such as PLLs, that designs name
- [x] The tools in the settings, with their guide, and the docs
- [ ] Later: bitstreams and loading them, `CC_PLL_ADV`, serialisers and fast pins, multipliers and memories of the chips by name, the GW5A's `PLLA`, and a guide that builds openXC7

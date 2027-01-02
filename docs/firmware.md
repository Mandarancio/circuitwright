# Firmware on the board

The program of an RP2040, an RP2350 or an ATmega, and the Verilog or VHDL of an FPGA, run on the circuit before the board is made: lights glow, buttons
are heard, sensors answer, and tests try it all again after each change.

![A thermostat that runs live](images/firmware.png)

To see it, open [`examples/lamp`](examples.md) and press `Shift+F5`, then the button in the schematic. The source of its program is in
its folder `firmware`.

The tutorials begin with an empty project: [firmware](tutorial-firmware.md) and [an FPGA design](tutorial-fpga.md).

## The program

Name the file that your own tools build, an ELF, HEX or UF2:

```ecl
firmware U1 "firmware/lamp.elf"
```

### On an AVR or an Arduino

The programs of these AVRs run too, on the chip alone or on an Arduino Uno or classic Nano: ATmega8, 16, 32, 48, 88, 128, 164, 168,
324, 328, 328PB, 644, 1280, 1284, 2560 and 32U4, and ATtiny24, 25, 44, 45, 84, 85, 2313 and 4313, each with the letters P, A and V as well. An ELF or HEX file from avr-gcc or from
**Sketch > Export Compiled Binary** of the Arduino IDE will do.

```ecl
firmware U1 "firmware/build/app.elf" clock 8MHz
```

A program for an AVR cannot tell how fast its chip runs: that is in the fuses, or the crystal. So `clock` says it. Leave it out where a crystal
with its frequency as value is on `XTAL1`, and on an Arduino, which has 16 MHz. With neither the chip runs as it is new, at 1 MHz, and a
warning says so.

It needs [simavr 1.8](installation.md#for-avrs) and a C++ compiler. simavr runs as a program of its own; your computer compiles what
calls it once, at the first run.

- The serial ports, I2C and SPI are real levels on the nets, with the timing of the chip, as with the others. The chip is the one that asks.
- The ADC reads the nets against `AVCC`, `AREF` or the chip's own reference, as the program chooses. It samples when the program starts it,
  not at the event of a timer.
- The timers, their PWM outputs, pin interrupts, sleep and the watchdog are those of simavr.
- The USB of an ATmega32U4 is not there: its console is the serial port. The newer AVRs, such as the
  ATmega4809 and the ATtiny1614, do not run.
- An ATtiny has the USI in place of I2C and SPI. The program can lead either bus with it, as Arduino's libraries for these chips do. Only the
  ATtiny2313 and 4313 have a serial port: with the others nothing comes to the console, so check their nets.

### On an STM32

The programs of many of ST's chips with an Arm core run too, with their interrupts and DMA. An ELF or HEX file of STM32CubeMX and
CubeIDE, of PlatformIO or of your own compiler will do:

- **F0**: STM32F030, F031, F042, F051, F070, F071, F072 and F091
- **F1**: STM32F103
- **F4**: STM32F401, F405, F407, F411, F415, F417 and F446
- **G0**: STM32G030, G031, G041, G050, G051, G061, G070, G071, G081, G0B0, G0B1 and G0C1
- **G4**: STM32G431, G441, G471, G473, G474, G483, G484, G491 and G4A1
- **H7**: STM32H723, H725, H730, H733, H735, H742, H743, H750 and H753
- **L0**: STM32L011 to L083, but not the L010
- **L4**: STM32L412 to L4A6

The chip is known by its whole name, as in KiCad's symbols or as the value: `STM32F103C8T6`, whose last letters tell its flash.

```ecl
firmware U1 "firmware/build/app.elf"
```

If the program starts an external clock, put the crystal with its frequency as value on `OSC_IN`, or say `clock 8MHz` after the file.
Without either the chip stops there, and the message says why.

It needs [Renode](installation.md#for-stm32), an emulator of whole boards, which runs as a program of its own. It takes two or three seconds to
start. From it are the processor and its interrupts; the parts at the pins are ours.

- The clock is the one that the program sets up. Serial ports, I2C and SPI are real levels on the nets, with the speeds of their registers.
  The chip is the one that asks.
- The ADC reads the nets against `VDDA` or `VREF+`. It knows the chip's own temperature, of 25 °C, and its own reference.
- The timers count, interrupt, make PWM and measure what comes in at their pins. DMA serves the serial ports, I2C, SPI and the ADC.
- A program that writes or goes to where nothing is stops, and the message says where.
- **Not there:** USB, CAN, the RTC, the DAC, and a start from a bootloader, where the program begins elsewhere in the
  flash. A part that is not there reads as 0, and a program that waits for it waits forever.
- The DMA of an H7 does not reach the memory at `0x20000000`, as on the chip: the message says so when a program tries. What a cache holds back
  from DMA does not show here.
- How long an instruction takes is an average. Count on the timers for exact times, as on the chip.

A project of STM32CubeMX for CMake is built by **Build** as it is: put it beside the code, and name the ELF file, which has the
name of the project, in its folder `build`: `firmware U1 "blinky/build/blinky.elf"`.

## A project with a program

A project is electronics only until its code has such a line, or [the design of an FPGA](#fpgas); the bar at the
bottom says which it is. When a chip that takes a program is found, an RP2040, an RP2350, a Raspberry Pi Pico, an ATmega, an Arduino Uno or an STM32, the **Live** view
offers to convert the project:

- **Add firmware** adds the line and a folder `firmware` for the Pico SDK, avr-gcc, the Arm compiler or Arduino, with a program to start from and `pins.h`, which has the
  pins by the names of their nets. It writes over nothing. `pins.h` is written once: change it when you move a net.
- **Use a file…** takes a program that you have.
- **Programs**, **Remove its program** makes it electronics only again. The files stay; tests that need the program fail.

A new project can begin with both, too. On the command line this is [`program`](cli.md#circuit-code).

## Live

**Live** beside Run, or `Shift+F5`, starts it and goes to the workspace **Live**:

- Lights glow in the schematic and on the board of the 3D view, in the colour that their value names: `D1 = led "green"`. A press on a
  button there, or on its name in the view, closes it for as long as you hold the mouse; a switch stays, and so does a button
  pressed with `Shift`.
- The console shows what the chip prints on its serial port, and sends it a line. What a program prints over USB (`pico_enable_stdio_usb`) is there too, as if a computer had the port open; what it prints on a UART as well is shown once.
- Chips can talk over serial wires, two microcontrollers as well as a microcontroller and an FPGA. The bytes are real levels on the
  net, at the speed that the program sets, so that a wrong speed or a broken wire shows as on the bench. The same goes for I2C
  and SPI, where the microcontroller asks and an FPGA answers.
- A sensor or a converter answers on I2C or SPI by [a model](models.md), which the line `behaviour` names. What it measures has a slider.
  A tab beside the console, **U2 bus**, lists the bytes of each transfer.
- With several chips, each has its own console, with **Stop**, **Start** and **Reset** for it alone: the others go on. A chip that is
  stopped is held in reset, and its pins do nothing. **Side by side** shows all consoles at once.
- **Traces** draws the voltage of nets. A net picked in the schematic has a button of its own there.
- **Build** builds the firmware, where its `CMakeLists.txt` or its sketch is beside it or in one of the two folders above; [Rust](#in-rust) and
  other builds work as well. It needs CMake, the Arm toolchain and the Pico SDK, or avr-gcc: [**Set up tools…**](installation.md#the-other-programs) leads to them. `Ctrl+F5` builds
  and runs. A build reads the disk: with unsaved files it asks whether to save them first, or always does if you tell it so. So do
  a live run and the tests for the design of an FPGA.
- Choose how fast it runs, or pause it. The number beside it is how fast it does run: the computer may not keep up with a
  program that never sleeps.
- When the file is built anew, the new program starts by itself. After a change to the circuit, start it again.

- What the compiler finds wrong is in the Problems view, where a click goes to the line, and marked in the code.

Building runs commands that the project brings along. For a project that you did not make here, the first build asks whether you
trust it. `Settings` → `Languages` lists those that you do.

## Other ways to build

`Settings` → `Build` has for this project, and for each of its chips, what is not as usual:

- **Compiler** and **SDK**, for a project that needs other versions than the rest. `PICO_SDK_PATH` is set to this SDK.
- **Options**, which are added to the words for CMake or Cargo: `-DPICO_BOARD=pico_w`.
- **Command**, which is run in place of these, in the folder of the source: `make -C {source} all`. `{build}` and `{program}` are the
  other places.

They name places on your computer, so they are kept in your own settings, not in the project, and `circuitwright-cli program build`
goes by them too:

```toml
[[builds]]
project = "/home/ada/boards/lamp"
chip = "U3"                      # without it, all chips
sdk = "~/pico-sdk-1.5"
```

### In Rust

Name the program where Cargo puts it, and **Build** calls Cargo:

```ecl
firmware U1 "firmware/target/thumbv6m-none-eabi/release/lamp"
```

`debug` in place of `release` builds that one. A path beside the source, `firmware/lamp.elf`, gets a copy of the release. The project
is one as [rp-hal](https://github.com/rp-rs/rp-hal) or [stm32-rs](https://github.com/stm32-rs) describe it, with its
`.cargo/config.toml` and `memory.x`. Rust needs a library for each kind of chip once, and the build tells which if it is missing:

```sh
rustup target add thumbv6m-none-eabi
```

## Look into the program

GDB looks into a program that runs on the circuit as it does into one on the real chip: breakpoints, steps, variables, registers
and memory. **Debug** in the head of the Live view opens a port for each chip with firmware, `127.0.0.1:3333` for the first and the
next ones after it. Only programs on your own computer can reach it, and only while Debug is on.

- **Copy the command** gives the line that starts GDB, such as
  `arm-none-eabi-gdb "build/app.elf" -ex "target remote 127.0.0.1:3333"`. AVRs need `avr-gdb`; `gdb-multiarch`, or a `gdb` that is
  built for all chips, knows both. An ESP32 has Espressif's own, which Arduino brings along and which is found there, and the line names
  the `.elf` beside the image that runs.
- **Set up VS Code** writes `.vscode/launch.json` into the project, for Microsoft's C/C++ extension: then **Run and Debug** has an
  entry for each chip. What else is in the file stays.
- While GDB has stopped one chip, **the whole board stands still**: no time passes for the other chips, the nets and the sensors,
  so nothing is missed between two steps.
- The two cores of an RP2040, an RP2350, an ESP32 or an ESP32-S3 are two threads, `info threads`. A step moves the one that you are on.
- `monitor reset` resets the board and stays at the start. After `detach` the program runs on.
- On an ESP32, S2 or S3 a breakpoint at a function stops before its arguments are in place: step once, or stop at a line inside it.
- While an ESP32 waits for a device on I2C or SPI it cannot be looked into, so Ctrl+C takes effect after that transfer.
- When the program is built anew, GDB is let go, for it knows the old one. Connect again.

Build with `-g`, and best with `-Og`: a program without what a debugger wants shows only addresses. Breakpoints may be as many as
you like (500 on an AVR or an STM32). `watch total` stops where a variable is
written with another value; the program runs slowly until then, for it is stepped. A step into a wait for an
interrupt ends when that comes.

Without the window, this does the same until you stop it:

```sh
circuitwright-cli --project lamp program debug
```

## In tests

The same program runs in tests, in the window and with `circuitwright-cli test`:

```ecl
test "a press lights the lamp" {
    console U1 contains "ready" within 1s
    press SW1 bounce 3ms
    console U1 contains "lamp dim" within 50ms
}
```

The steps and checks are in the [guide to the language](language.md#firmware).

## What the chip sees

For the chip a net is high, low or floating at once, without the time that a capacitor takes. In a test, ngspice then simulates
the circuit with what the pins did. The ADC reads such a net too: a divider is right, a filter is not.

### Nets that are analog

Name the nets whose real voltage the program needs, such as the filter before an ADC input:

```ecl
simulate {
    analog filtered
}
```

ngspice then goes along with the program, in tests and live, and the ADC of the chip reads what it has at that very
moment. It simulates only what is around these nets, so a fast bus elsewhere costs nothing. An input that is no ADC sees such a net
change up to 50 µs late.

It takes time at each edge of a pin there: for one second of a PWM of 10 kHz about half a second more, for one of 100 kHz more than
three. This needs
[ngspice as a library](installation.md).

`temperature` and `power` of a part that firmware drives go by its mean power over the last `run`. Let that be several periods of
a PWM.

## On an ESP32

The ESP32, S2, S3, C3, C5, C6 and H2 run by [esp-emu](installation.md#the-other-programs), Espressif's own emulator, with the program as it goes on the
board. Name the merged image, which has the bootloader and the partitions too:

```ecl
firmware U1 "build/blink.ino.merged.bin"
```

**Add firmware** writes a sketch for Arduino, with `pins.h` and a `sketch.yaml` that names the board, and **Build** makes the image of it. It does so with a sketch of
your own too: one that is called as its folder, with the image in its folder `build`. When it has no `sketch.yaml`, say the board in **Settings > Build**, in the
options: `--fqbn esp32:esp32:esp32c3`. Arduino itself makes the image with **Sketch > Export Compiled Binary**. **Build** makes a project of ESP-IDF too, when
the code names an image in its folder `build`, such as `build/merged-binary.bin`: that is `idf.py build` and `idf.py merge-bin`, for the chip of its `sdkconfig`. For others there is
`esptool merge-bin`. The ELF file is not enough.

- The pins, their pulls and open drains, PWM, two serial ports, I2C, SPI with a select of the program or of the controller, and the first converter are on the nets.
  Chips with two controllers of I2C or SPI have both.
- It begins some 40 to 80 ms after the start: the chip reads its program out of the flash first. What the boot ROM says is on the console, but not on the ESP32.
- The console at the chip's own USB port works on the S3, C3, C5, C6 and H2 (`USB CDC On Boot` in Arduino, `USB-Serial/JTAG` in ESP-IDF). What you type goes to
  the port that the program spoke on last. On the S2, and on an S3 whose program has TinyUSB, it is the serial port of TinyUSB (`USBCDC` in Arduino); of other USB devices the program may be there is nothing.
- It hears a change at a pin up to 10 µs late.
- When the program changes the speed or the mode of SPI less than 10 µs before a transfer, that one still goes as before.
- Of the selects that an SPI controller gives by itself, the first three work: on the ESP32, which has fewer pads to spare, four of both controllers together,
  on the S2 and S3 five. A select that the program gives by a pin always works.
- As the device on SPI, another chip asks it: the S3, C3, C5, C6 and H2 with the driver `spi_slave` of ESP-IDF. The ESP32 and the S2 cannot be that here, and none can be the
  device on I2C, for the emulator lacks it. The Live view and the tests say so when a program tries.
- If you stop another chip in the debugger while an ESP32 waits for its answer on I2C or SPI, its emulator gives up after 5 s. Start the circuit again then.
- When the program crashes, ESP-IDF prints why and starts it again. The Live view says so once, and the check `running` of a test fails.
- Wi-Fi and Bluetooth lead nowhere: a program on the circuit does not get at your network.
- The emulator opens a port for GDB that other computers of your network can reach. It serves one at a time, which is
  Circuitwright from the start, so others get no answer. A firewall closes it altogether.
- The third serial port of the ESP32 and the S3, and the DACs are still to come. So are the C2, C61 and P4.

## FPGAs

For Lattice's iCE40 and ECP5, AMD's 7 series, Cologne Chip's GateMate and Gowin's FPGAs the Live view has **Add a design**. It adds a block [`fpga`](language.md#fpga) with a port for
each named net on the chip, and a Verilog module with these ports. **Build** then writes the file of pins, for nextpnr and the
maker's own tools: move a net to another pin, and the file follows. Other FPGAs are found, but no file of pins is written for them.

| FPGA | Files | The part's whole name, as symbol or value |
| --- | --- | --- |
| Lattice iCE40 | `.pcf` | `ICE40UP5K-SG48` |
| Lattice ECP5 | `.lpf` | `LFE5U-25F-6BG256C` |
| AMD Artix-7, Kintex-7, Spartan-7 and Zynq-7000 | `.xdc` | `XC7A35T-1CSG324C`, or `XC7A35T-CSG324` as in KiCad's library |
| Cologne Chip GateMate | `.ccf` and `.sdc` | `CCGM1A1` |
| Gowin GW1N, GW2A and GW5A | `.cst` and `.sdc` | `GW1NR-LV9QN88PC6/I5` |

KiCad has no symbols of Gowin's FPGAs, nor of a Zynq: [define the part](language.md#your-own-parts), with the number and the maker's name of each pin. A pin of a
GateMate needs its maker's name, `IO_SB_A8`, for the file has that in place of the number.

The design runs on the circuit as firmware does, live and in tests, and beside a microcontroller on the same nets. It needs
[Verilator](installation.md#the-other-programs), and runs Verilog and SystemVerilog. For VHDL it also needs
[GHDL](installation.md#the-other-programs), which makes Verilog of it; what `report` and `assert` say is left out, and in a design
of both languages the top is in VHDL. The Verilator of Ubuntu 24.04 is too old for `inout` ports on the board; all else runs with it.

- A `clock` with its frequency runs by itself, for no oscillator is simulated. Where another chip with a program is on its
  net, the clock is what that chip does.
- What `$display` prints is on the console, and in tests for `console U5 contains …`. `running U5` fails after `$finish`.
- `level`, `when` and all other steps work as with firmware.
- A microcontroller hears the first change on a wire from an FPGA up to 10 µs late after a quiet time, and the next ones within 1 µs.
- Outputs change with the clock, without the delays of the chip: see below for whether the design is fast enough.
- These cells of an iCE40 run: `SB_PLL40_CORE` and `SB_PLL40_PAD` with `FEEDBACK_PATH` "SIMPLE", which lock after 50 µs, `SB_HFOSC`,
  `SB_LFOSC`, `SB_RGBA_DRV`, `SB_IO`, `SB_IO_OD`, `SB_GB` and `SB_SPRAM256KA`. A light is lit or not, whatever its current.
  The pull-up of an `SB_IO` is not seen: write `port … pull up`.
- And these of the others: `MMCME2_BASE`, `MMCME2_ADV`, `PLLE2_BASE`, `PLLE2_ADV`, `IBUF`, `IBUFG`, `OBUF`, `OBUFT`, `IOBUF`, `BUFG`, `BUFH` and `BUFGCE` of
  AMD; `CC_PLL`, `CC_USR_RSTN`, `CC_IBUF`, `CC_OBUF`, `CC_TOBUF`, `CC_IOBUF` and `CC_BUFG` of the GateMate; `rPLL`, `PLLVR`, `OSC`, `OSCH`, `OSCZ`, `OSCO`, `IBUF`,
  `OBUF`, `TBUF`, `IOBUF` and `BUFG` of Gowin. AMD's PLLs lock after 100 µs, the others after 50. A phase or a speed that the design changes
  while it runs is refused, and an output of AMD's that is divided by 1 stands still. Put all other cells behind `` `ifndef VERILATOR ``.
- A design can have 128 ports on the board.
- A design runs as a program on your computer. One that calls `$system`, `$c`, DPI, or writes files is refused.

The first run takes some seconds to compile. The result is kept in `~/.cache/circuitwright/gateware`, which you can delete.

### Is it fast enough

**Timing** in the Live view, or `circuitwright-cli program timing`, puts the design on the chip, with your pins, and tells the fastest
clock and how much of the chip is used: `U5: clk runs at up to 24 MHz, 12 MHz asked for (2210 of 5280 ICESTORM_LC)`. A clock that is
slower than its line `clock … 12MHz` asks is a warning there, `fpga-timing`, which `# allow: fpga-timing` on that line silences.

It needs [Yosys and nextpnr](installation.md#the-other-programs), and the whole name of the chip with its package, as in the table above.

- Only ways from one edge of a clock to the next are judged, not those from a pin or to one.
- Yosys makes the multipliers of an iCE40, an AMD and a Gowin of logic cells here. nextpnr does not know how long one of the chip's own takes, such as an
  `SB_MAC16` without a clock: a design that names one gets a warning that its timing is not known.
- An AMD is taken as one of the slowest speed, `-1`, whatever its name says, for nextpnr knows no other. Of a Gowin with two revisions of one name
  it is the later one, such as the GW1NR-9C.
- Your own build may place the cells in another way, and be some percent faster or slower.
- What is behind `` `ifdef VERILATOR `` is left out here, and `SYNTHESIS` is set.

A clock comes in best on a pin that is made for it, such as `IOT_46b_G0`. The rule `fpga-clock` warns of others.

## What is not there yet

- Other microcontrollers than the RP2040, the RP2350, [these AVRs](#on-an-avr-or-an-arduino), [these STM32s](#on-an-stm32) and [these ESP32s](#on-an-esp32).
- Of USB there is only the serial port: a keyboard, a drive or a device of your own finds no computer that knows it.
- The second core, PIO and DMA are those of the emulator, [picoem](https://github.com/Mandarancio/picoem), and not part of our tests. Its
  timing is good to some microseconds.

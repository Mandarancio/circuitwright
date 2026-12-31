# Circuitwright firmware and FPGA simulation spec

31 Dec 2026. The plan made from it, with what was measured since, is `roadmap-0.2.0.md`.

Circuitwright will run real firmware and FPGA designs against the circuit, by wrapping existing open-source simulators behind one pin interface.

## Scope

The goal is to answer “does my firmware work on this board?” before the board is made. A developer builds firmware as usual, points the circuit code at the file, and presses Run.

In scope:

- Unmodified firmware (ELF, HEX or UF2) on a small set of chips
- Verilog and VHDL designs on an FPGA part
- Pins, UART, SPI, I2C, PWM and ADC inputs
- Analog nets that the user marks, solved by ngspice
- Live LEDs, buttons and potentiometers in the schematic and 3D views
- FPGA pin constraints written from the board

Out of scope:

- Writing our own CPU emulators
- Wi-Fi and Bluetooth
- Post-route FPGA simulation with real delays, which is too slow to be interactive
- Signal integrity and power use of the running firmware

## Architecture

A coordinator owns time and nets, and every simulator is a plug-in behind the same interface.

*Diagram: Every simulator plugs into one pin interface (simulation architecture · three kinds of engine, one coordinator)*

+ Firmware engines · Run the real binary picoem, simavr, Renode
+ FPGA engines · Run Verilog or VHDL · Verilator, GHDL
+ Behaviour models · ADCs, sensors, memories · Register map + short script
+ Coordinator: one clock, one pin interface (highlighted) · Resolves digital nets: strong, weak, pulled or floating · Steps every engine through the same short time window
+ ngspice, for marked analog nets only · Takes pin levels as voltage sources · Returns voltages to ADC inputs
+ Circuitwright views · Show LEDs, traces and the serial console · Send button and potentiometer changes back
+ The .ecl project supplies the netlist that says which pin is on which net
+ Firmware engines ↔ Coordinator: one clock, one pin interface
+ FPGA engines ↔ Coordinator: one clock, one pin interface
+ Behaviour models ↔ Coordinator: one clock, one pin interface
+ Coordinator: one clock, one pin interface ↔ ngspice, for marked analog nets only
+ Coordinator: one clock, one pin interface ↔ Circuitwright views

Most nets stay digital, which keeps the simulation fast. Only the nets a user marks as analog go through ngspice.

This would be a new crate, `cw-cosim`. It uses the netlist from `cw-netlist` and the SPICE output of `cw-sim`. One change to `cw-sim` is needed: today it starts `ngspice -b` for a whole run, and live simulation needs ngspice as a shared library that can be stepped.

## The engine interface

An engine does four things: load a program, advance to a given time, report what its pins did, and accept new pin values. Adding a chip should be mostly glue code behind this trait (a sketch, not final):

```rust
/// Simulated time in picoseconds since reset.
pub type Time = u64;

pub enum Drive { Strong, Weak, PullUp, PullDown, Floating }

pub struct PinChange { pub at: Time, pub pin: PinId, pub high: bool, pub drive: Drive }

pub trait Engine {
    /// Pins by the number they have on the package, and what each can do.
    fn pins(&self) -> &[PinInfo];
    fn load(&mut self, program: &Path) -> Result<(), EngineError>;
    fn reset(&mut self);

    /// Runs up to `until`, with `inputs` applied at their times.
    /// Appends what the pins did to `out`.
    fn advance(&mut self, until: Time, inputs: &[PinChange],
               out: &mut Vec<PinChange>) -> Result<(), EngineError>;

    /// The voltage an ADC input will read from now on.
    fn set_analog(&mut self, pin: PinId, volts: f64);

    /// Text for the console: UART or USB serial.
    fn console(&mut self) -> Option<&mut dyn Console>;
}
```

### Time

All engines advance through the same short window, then exchange pin changes.

1. Every engine advances to the end of the window with the inputs known so far.
2. The coordinator resolves each digital net and queues the changes for the other engines.
3. If an analog net is involved, ngspice solves the same window from the pin levels just recorded.
4. New voltages reach the ADC inputs at the start of the next window.

A signal between two engines can therefore arrive up to one window late. SPI needs the reply within half a clock period, so **a chip on a fast bus cannot simply wait for the next window**. Two answers are planned:

- Behaviour models run inside the window of the chip that talks to them, so they answer on the same clock edge.
- Two full engines on one bus use a window shorter than half a bit, and run slower.

### Nets

A digital net takes the strongest level on it. Resistors to a supply count as pull-ups, read from the circuit. Two strong outputs that disagree are reported as a conflict with both pin names, and an undriven input as floating.

### Processes

Engines written in Rust or C run in the same process. Renode, GHDL and QEMU run as separate programs over a socket or pipe. That keeps their runtimes and licences apart from Circuitwright, and a crash there does not take the window down.

## Engines

Start with picoem: it covers the RP2354A on the example boards, it is a Rust library, and it already has calls to run a number of cycles and to set pins from outside.

| Order | Chips | Engine | Licence | What to know |
| --- | --- | --- | --- | --- |
| 1 | RP2350, RP2354, RP2040 | [picoem](https://github.com/xrip/picoem) | MIT or Apache 2.0 | Models GPIO, UART, SPI, I2C, PWM, ADC, DMA and PIO. A personal project with no promise of maintenance; the debugger is a stub |
| 2 | ATmega and ATtiny | [simavr](https://github.com/buserror/simavr) | GPL 3.0 | C library with timers, UART, SPI, I2C, ADC and a working GDB server |
| 3 | STM32, Nordic and others | [Renode](https://github.com/renode/renode) | MIT | Separate program. Its [control library](https://renode.readthedocs.io/en/latest/api-description/external-control.html) offers run-for, GPIO and ADC calls. Coverage differs by chip |
| Later | ESP32 family | [Espressif QEMU](https://docs.zephyrproject.org/latest/boards/espressif/common/qemu.html) | To check | Zephyr’s guide lists application GPIO, SPI, I2C, ADC and Wi-Fi as not emulated |

[rp2040js](https://github.com/wokwi/rp2040js) (MIT) is a fallback for the RP2040, but it is JavaScript and does not cover the RP2350.

For the ESP32, [Velxio](https://developer.espressif.com/blog/2026/07/velxio-browser-based-esp32-simulation/) reports working GPIO, ADC, PWM, I2C and SPI on its own QEMU build. Its core is under AGPL 3.0, so it is worth studying before starting from Espressif’s version.

A chip is offered in the menu only when its engine passes a fixed set of test programs: blink, button, UART echo, I2C read, SPI read and ADC read.

## Behaviour models

A behaviour model says how a chip answers on its pins, not how it works inside. It is a plain file in the project’s `models` folder, in the same style as the linter’s rules.

Most sensors are a register map plus a few rules, so the common case needs no script:

```toml
# models/tmp_example.toml (an invented temperature sensor)
about = "I2C temperature sensor, 16 bits"
source = "data sheet, page 12, table 5"

[i2c]
address = 0x48
sda = "SDA"
scl = "SCL"

[input.temperature]          # a slider in the window
unit = "C"
range = [-40, 125]
start = 25

[register.0x00]
about = "temperature"
bits = 16
read = "temperature / 0.0078125"
```

What a table cannot say goes in a short script. This invented 12-bit SPI converter reads a voltage and shifts it out:

```text
on select {
    let code = clamp(volts("IN") / volts("VREF") * 4096, 0, 4095);
    spi.reply(code, 12);
}
```

- **Buses:** I2C, SPI, UART and parallel are built in. The script sees bytes or words, not clock edges.
- **Limits:** a script can read and drive only its own pins. It has no access to files or the network, because models will be shared.
- **Analog side:** `volts(…)` asks ngspice when the net is marked analog. Otherwise it uses the supply or slider value.

### Models from a data sheet

The existing data sheet reader can draft a model from the register tables. The same safeguards as for rules apply: a draft waits in `models/proposed`, each register quotes its page, and only the user approves it. A model should also come with a small test, since a wrong register map looks just like a firmware bug.

## FPGA

The board decides which signal is on which pin, so Circuitwright writes the constraint file instead of the user copying pin numbers by hand.

### Three levels of support

| Level | Needs | Works for | Gives |
| --- | --- | --- | --- |
| Constraints | Nothing extra | Any FPGA with a known pinout and a supported format | The pin file for the maker’s tool |
| Behaviour | Verilator or GHDL | Any design without vendor-only blocks | The design running against the board |
| Timing | Yosys and nextpnr | Families that [nextpnr](https://github.com/YosysHQ/nextpnr) supports | The highest clock, compared with the one asked for |

Where timing is not available, the window says “no timing check for this FPGA” and the rest works.

- **Behaviour:** [Verilator](https://github.com/verilator/verilator) compiles Verilog and SystemVerilog to C++. [GHDL](https://github.com/ghdl/ghdl) runs VHDL. Neither says whether the design meets timing.
- **Analog and FPGA together:** ngspice can [load Verilog blocks itself](https://ngspice.sourceforge.io/extras.html) since version 42, and VHDL since 44. That is useful for a test without a window, but the live path uses our own interface, so that an FPGA and a microcontroller can share a net.
- **Timing:** nextpnr writes a JSON report with the achieved and the requested clock. Stable support covers iCE40, ECP5, Nexus, Gowin and GateMate, among others. Xilinx 7-series, Cyclone V and MachXO are marked experimental.

### One way to write constraints

The user states only what the board cannot tell. This is a proposal for the language:

```text
fpga U5 {
    source "rtl/top.v"
    top blinky
    clock clk 12MHz

    port clk  = CLK12              # by net: the pin follows the board
    port led  = LED1 drive 8mA
    port sda  = SDA pull up
    port d[0..7] = D0..D7
}
```

`port led = LED1` finds the pin of U5 that is on net `LED1`. Move the net to another pin, and the constraint file follows.

| Format | Family | One pin |
| --- | --- | --- |
| PCF | Lattice iCE40 | `set_io led 39` |
| LPF | Lattice ECP5 | `LOCATE COMP "led" SITE "E16";` |
| CST | Gowin | `IO_LOC "led" 10;` |
| XDC | AMD Xilinx | `set_property PACKAGE_PIN H17 [get_ports led]` |
| QSF | Intel | `set_location_assignment PIN_A8 -to led` |

Formats do not all have the same settings. When one cannot express a setting, the export says so instead of dropping it silently.

### Checks only a joint tool can make

These become linter rules, with `# allow:` as usual:

- `fpga-bank`: a port’s IO voltage differs from the supply on its bank
- `fpga-clock`: a clock enters on a pin that is not made for clocks
- `fpga-port`: a port has no pin, or a used pin has no port
- `fpga-timing`: the requested clock is higher than nextpnr reaches
- `pin-conflict`: firmware or FPGA drives a net that another output drives

## In the code and in the window

A project says what runs on each chip, what is analog, and what a test expects. All of this syntax is proposed:

```text
firmware U3 "build/app.elf"
behaviour U8 "models/adc.toml"

simulate {
    live
    analog sensor_out, filtered     # these nets go through ngspice
}

test "button turns the light on" {
    run 100ms
    press SW1
    level led_on = high within 10ms
    console U3 contains "ready"
}
```

The same test runs in the window and with `circuitwright-cli test`, so firmware and board can be checked together in CI.

### Live controls

| Part | In the schematic and 3D views |
| --- | --- |
| LED | Glows. Brightness follows the current through ngspice, or the PWM duty on a digital net |
| Button, switch | Click to press; a key can hold it down |
| Potentiometer | Drag to turn, which changes the resistance |
| Sensor model | One slider for each input it declares |
| UART, USB serial | A console that can also send |
| Any net | A live trace, analog or digital |

The 3D view already knows the triangles of each part by its reference, and can recolour parts. Two things are missing: finding the part under the mouse, and a colour that changes without rebuilding the model. KiCad’s LED models may be one solid piece, so the first version tints the whole part.

The window shows the speed next to the Run button, such as “0.4× real time”. A simulation that falls behind slows down visibly and never skips.

## Tests across electronics, heat and firmware

One test can act on the board, let time pass, and check voltages, temperatures and firmware behaviour together. Today a test checks only `voltage` and `current` at the resting point, and the `value` of a part. Heat is already estimated at that same point, but no test can use it.

A test becomes a list of steps, run in order. All of this syntax is proposed:

```text
test "a bouncing button counts once" {
    run 100ms                               # let the firmware start
    press SW1 bounce 5ms
    level led_on = high within 30ms
    release SW1 bounce 5ms
    run 50ms
    count led_on rising = 1                 # one press, one reaction
}

test "the fan driver at half speed" {
    send U3 "speed 50"
    frequency fan_pwm = 25kHz +- 2% within 20ms
    duty fan_pwm = 50% +- 1%
    voltage fan_supply > 11.5V for 10ms     # holds the whole time
    temperature Q1 < 80C settled
}
```

### Actions

| Step | What it does |
| --- | --- |
| `run 50ms` | Lets time pass |
| `press SW1`, `release SW1` | Moves a switch. `bounce 5ms` makes the contact chatter for that long |
| `set RV1 30%`, `set U8.temperature 40C` | Turns a potentiometer, or changes the input of a sensor model |
| `drive sensor_in sine 1kHz 2V` | Puts a signal on a net: `pwm`, `square`, `sine`, `pulse`, `ramp`, or a CSV file |
| `drive VCC pulse 5V to 4V for 10ms` | Makes a supply dip, to see whether the firmware recovers |
| `send U3 "speed 50"` | Sends text to the serial console |
| `open R4`, `short C2` | Breaks a part, to see what happens then |

Bounce is random but repeatable: each test has a seed, which a failure prints. `repeat 20` runs the test with 20 different seeds, because a debounce bug may show in only a few of them.

### Checks

| Side | Checks |
| --- | --- |
| Electronics | `voltage`, `current`, `power` |
| Heat | `temperature` of a part |
| Signals | `level`, `frequency`, `duty`, `count` of edges, `delay` between two edges |
| Firmware and FPGA | `console U3 contains`, `bus spi1 sends`, `running U3` (no crash or reset) |

Each check can say when it counts:

- `within 30ms`: becomes true in that time
- `for 10ms`: stays true for all of that time
- `settled`: at the steady state
- nothing: true at this moment

`when` starts a step on an event instead of a time, such as `when U3 console contains "ready" { press SW1 }`.

### Heat and firmware together

Firmware changes a signal in microseconds and a part warms up in seconds, so the two cannot run at the same step.

1. **First version:** average the power of each part over several PWM periods, then compute the settled temperature with the estimate that exists today.
2. **Later:** give each part a heat capacity, for warm-up curves and checks such as `temperature Q1 < 80C for 60s`.
3. **Later still:** feed the temperature back, `link TS1.temperature = Q1`, to test that firmware reduces the power when a part gets hot.

A heat check must be honest about what it knows:

- The estimate uses 60 °C/W for a part whose thermal resistance is not listed. A check on such a part gives a warning, not a plain pass.
- A part without a SPICE model has no known power, so its check is skipped and reported as skipped.
- An emulator does not know how much current a chip draws. The code has to state it, `power U3 = 150mW`.
- Neighbouring parts and copper area are not counted yet.

### What to build first

Tests over time and `temperature` checks need only today’s ngspice and heat estimate. They can come before any emulator, and the firmware checks then use the same steps.

## Milestones

Tests over time and `temperature` checks can start at once, since they need no emulator. Each milestone below is useful alone, and the first one tests the biggest risk, which is speed.

1. **Spike:** picoem runs a blink program and prints pin changes. Done when its speed is measured on `a small test` firmware, with and without ngspice.
2. **Digital simulation:** the coordinator, nets, console, LEDs and buttons for the RP2040 and RP2350. Done when a blink-and-button example runs from the window and passes a test with a bouncing button.
3. **Behaviour models:** register maps, I2C and SPI. Done when firmware reads a modelled sensor whose slider the user moves.
4. **Mixed simulation:** ngspice as a library, analog nets and ADC inputs. Done when firmware measures the filter of the `daq` input within 1% of the plain ngspice result, and a test checks the temperature of a part driven by firmware PWM.
5. **FPGA constraints:** the `fpga` block, PCF and LPF export, and the bank check. This does not depend on the others and can come earlier.
6. **FPGA simulation and timing:** Verilator, then nextpnr’s report, then GHDL.
7. **More chips:** simavr for AVR, then Renode for STM32.
8. **3D interaction:** glowing LEDs and clickable buttons on the board.

## Open questions

- [ ] How fast is picoem on a normal laptop? Its speed has not been measured for this spec.
- [ ] Depend on picoem directly, or keep a fork? Its author promises no maintenance.
- [ ] Which script language? Rhai and Lua both embed in Rust and can be locked down.
- [ ] Where does the bank and clock-pin data come from? KiCad symbols may not have all of it, and makers publish pinout tables in different formats.
- [ ] Should Circuitwright build the firmware, or only load a finished file? Loading only is simpler and works with every toolchain.
- [ ] Is the ESP32 worth doing early? It is popular, but the open emulation is the weakest.

## Sources

- [picoem](https://github.com/xrip/picoem) and its [RP2350 crate](https://github.com/xrip/picoem/tree/main/crates/rp2350-emu): chips, peripherals, licence and status
- [simavr](https://github.com/buserror/simavr) and [rp2040js](https://github.com/wokwi/rp2040js): chips and licences
- [Renode](https://github.com/renode/renode) and its [external control library](https://renode.readthedocs.io/en/latest/api-description/external-control.html)
- [Zephyr on Espressif QEMU](https://docs.zephyrproject.org/latest/boards/espressif/common/qemu.html) and [Velxio on the Espressif developer blog](https://developer.espressif.com/blog/2026/07/velxio-browser-based-esp32-simulation/)
- [Verilator](https://github.com/verilator/verilator), [GHDL](https://github.com/ghdl/ghdl) and [ngspice co-simulation](https://ngspice.sourceforge.io/extras.html)
- [nextpnr](https://github.com/YosysHQ/nextpnr), its [constraint formats](https://github.com/YosysHQ/nextpnr/blob/master/docs/constraints.md) and [report format](https://github.com/YosysHQ/nextpnr/blob/master/docs/report.md)
- The XDC and QSF examples are from general knowledge and need checking against AMD’s and Intel’s manuals

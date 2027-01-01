# Simulation, tests and heat

Circuitwright simulates with [ngspice](https://ngspice.sourceforge.io). Press **Run** or `F5`, or use
`circuitwright-cli --project <folder> sim`.

![Curves, heat and tests](images/simulate.png)

## What to compute

```ecl
simulate {
    op                              # voltages and currents at rest
    ac 1Hz to 1MHz points 20        # over the frequency
    tran 10ms step 1us              # over time
    dc VCC 0V to 5V step 100mV      # over a supply
}
```

The curves are in **Sim Results**. `sim --csv <folder>` writes them as tables.

## Tests

```ecl
test "supply" {
    voltage out = 3.3V +- 2%
    voltage enable > 2V
    current D1 < 20mA
}
```

Such a test looks at the resting point. `circuitwright-cli test` ends with exit
code 1 if one fails, which is what a [CI job](cli.md#in-ci) needs.

### Tests over time

A test can also do something to the circuit and look at what comes of it. Its lines are steps, done one after the other:

```ecl
test "a press counts once" {
    run 100ms                       # time passes
    level clean = high
    press SW1 bounce 3ms            # the contact chatters for 3 ms
    level clean = low within 20ms
    count clean falling = 1
    repeat 20
}
```

- `press`, `release`, `set`, `drive`, `open` and `short` do something. `run` lets time pass, and so do `within` and
  `for`, always for the whole time that they name.
- A contact bounces by chance, by a seed. `repeat 20` tries 20 of them, and a test that fails names the first seed
  that did: `seed 7, 3 of 20 runs failed`. Write `seed 7` and take out `repeat` to look at only that one.
- `frequency`, `duty`, `power` and `temperature` look at the last stretch of time, from the step before it on.
- `drive` on a supply takes its place. On another net it goes through 50 mΩ, so it wins over what else is there.
- `open` and `short` break a part with two pins, to see what the circuit does then.

**Plot** beside a result in the Tests view opens the curves of that test: the nets and parts that it names, and others
under **More nets**. The time that the check looked at is shaded, and its limit is dashed. If one of several runs failed, it is
that one. **Around the check** shows only that time.

`temperature` is an estimate: the surroundings, plus the mean power times the part's `ThetaJA`, once it has settled. Give
the part the `ThetaJA` of its data sheet, or the result says that it is a guess. It does not know the copper around the part.

[`examples/button`](examples.md) has such tests. All steps and checks are in the [guide to the language](language.md#tests).

## Firmware

The program of an RP2040 or RP2350 runs on the circuit before the board is made. Name the file that your own tools build,
an ELF, HEX or UF2:

```ecl
firmware U1 "firmware/lamp.elf"
```

A project is electronics only until its code has such a line, or [the design of an FPGA](#fpgas); the bar at the
bottom says which it is. When a chip that takes a program is found, an RP2040, an RP2350 or a Raspberry Pi Pico, the **Live** view
offers to convert the project:

- **Add firmware** adds the line and a folder `firmware` for the Pico SDK, with a program to start from and `pins.h`, which has the
  pins by the names of their nets. It writes over nothing. `pins.h` is written once: change it when you move a net.
- **Use a file…** takes a program that you have.
- **Programs**, **Remove its program** makes it electronics only again. The files stay; tests that need the program fail.

A new project can begin with both, too. On the command line this is [`program`](cli.md#circuit-code).

**Live** beside Run, or `Shift+F5`, starts it and opens the Live view:

- Lights glow in the schematic. A press on a button there, or on its name in the view, closes it for as long as you hold the
  mouse; a switch stays, and so does a button pressed with `Shift`.
- The console shows what the chip prints on its serial port, and sends it a line. What a program prints only over USB is not shown.
- Chips can talk over serial wires, two microcontrollers as well as a microcontroller and an FPGA. The bytes are real levels on the
  net, at the speed that the program sets, so that a wrong speed or a broken wire shows as on the bench. The same goes for I2C
  and SPI, where the microcontroller asks and an FPGA answers.
- A sensor or a converter answers on I2C or SPI by [a model](models.md), which the line `behaviour` names. What it measures has a slider.
  A tab beside the console, **U2 bus**, lists the bytes of each transfer.
- **Traces** draws the voltage of nets. A net picked in the schematic has a button of its own there.
- **Build** builds the firmware, where its `CMakeLists.txt` is beside it or in one of the two folders above. It needs CMake, the Arm
  toolchain and the Pico SDK: [**Set up tools…**](installation.md#the-other-programs) leads to them. `Ctrl+F5` builds
  and runs. A build reads the disk: with unsaved files it asks whether to save them first, or always does if you tell it so. So do
  a live run and the tests for the design of an FPGA.
- Choose how fast it runs, or pause it. The number beside it is how fast it does run: the computer may not keep up with a
  program that never sleeps.
- When the file is built anew, the new program starts by itself. After a change to the circuit, start it again.

The same program runs in tests, in the window and with `circuitwright-cli test`:

```ecl
test "a press lights the lamp" {
    console U1 contains "ready" within 1s
    press SW1 bounce 3ms
    console U1 contains "lamp dim" within 50ms
}
```

For the chip a net is high, low or floating at once, without the time that a capacitor takes. In a test, ngspice then simulates
the circuit with what the pins did. The ADC reads such a net too: a divider is right, a filter is not.

### Nets that are analog

Name the nets whose real voltage the program needs, such as the filter before an ADC input:

```ecl
simulate {
    analog filtered
}
```

ngspice then goes along with the program, in tests and live, and the ADC of an RP2040 or RP2350 reads what it has at that very
moment. It simulates only what is around these nets, so a fast bus elsewhere costs nothing. An input that is no ADC sees such a net
change up to 50 µs late.

It takes time at each edge of a pin there: for one second of a PWM of 10 kHz about half a second more, for one of 100 kHz more than
three. This needs
[ngspice as a library](installation.md).

`temperature` and `power` of a part that firmware drives go by its mean power over the last `run`. Let that be several periods of
a PWM.

[`examples/lamp`](examples.md) is such a project, with the source of its program. The steps and checks are in the
[guide to the language](language.md#firmware).

## FPGAs

For Lattice's iCE40 and ECP5 the Live view has **Add a design**. It adds a block [`fpga`](language.md#fpga) with a port for
each named net on the chip, and a Verilog module with these ports. **Build** then writes the file of pins, PCF or LPF, for nextpnr:
move a net to another pin, and the file follows. Other FPGAs are found, but no file of pins is written for them yet.

The design runs on the circuit as firmware does, live and in tests, and beside a microcontroller on the same nets. It needs
[Verilator](installation.md#the-other-programs), and runs Verilog and SystemVerilog, not VHDL. The Verilator of Ubuntu 24.04 is
too old for `inout` ports on the board; all else runs with it.

- A `clock` with its frequency runs by itself, for no oscillator is simulated. Where another chip with a program is on its
  net, the clock is what that chip does.
- What `$display` prints is on the console, and in tests for `console U5 contains …`. `running U5` fails after `$finish`.
- `level`, `when` and all other steps work as with firmware.
- Outputs change with the clock, without the delays of the chip. Whether the design is fast enough only the tools of the maker say.
- The primitives of a maker, such as `SB_PLL40_CORE`, are not known: put them behind `` `ifndef VERILATOR ``.
- A design runs as a program on your computer. One that calls `$system`, `$c`, DPI, or writes files is refused.

The first run takes some seconds to compile. The result is kept in `~/.cache/circuitwright/gateware`, which you can delete.

## Models

Resistors, capacitors, inductors, diodes and LEDs are simulated in a simple form without a model. Every other part
needs one, or it is left out; the results name those that were.

1. Get the SPICE model of the part from its maker, usually a `.lib` or `.cir` file.
2. Put it in the project and import it: `import "models/opa2277.lib"`.
3. A part takes the model that its value or kind names. Else name it: `U1 = amp model=LM358`.

Models written for PSpice and LTspice work; encrypted ones do not. See
[Simulation models](language.md#simulation-models).

## Heat

**Thermal** estimates the temperature of each part from its power at rest. It takes 60 °C per watt for every
part, unless you give the value of its data sheet:

```ecl
U1 = "Regulator_Linear:AMS1117-3.3" ThetaJA=90
```

Set the temperature around the board in the settings. It is a rough guide: it does not know your copper areas, airflow
or case.

## If it does not work

- *Left out, having no model*: import a model for the part.
- *Not converging* or *singular matrix*: a net has no path to `GND` for direct current. A large resistor to
  ground, such as `10M`, often helps.
- The result is not what you expect: check the units. `1M` is one million, `1m` a thousandth.

# The `.ecl` language

An `.ecl` file says which parts there are and what is connected. The rest follows.

```ecl
VCC = 5V
R1 = 10k
R2 = 20k
C1 = 100nF

VCC -- R1 -- out -- (R2, C1) -- GND
```

A statement ends with its line. `#` and `//` begin a comment.

## Parts

```ecl
R1 = 10k                        # the kind follows from the name…
Cload = 1uF                     # …or from the unit
R2, R3, R4 = 4k7                # several alike parts
D1 = led red                    # else, say the kind first
R5 = resistor 10k pkg=0402      # further properties are name=value
```

The kinds are `resistor`, `capacitor`, `inductor`, `led`, `diode`,
`schottky`, `npn`, `button`, `switch`, `potentiometer`, `connector` and
`resistor_pack`, or `res`, `cap`, `ind` and `pot`. Pin 2 of a potentiometer is its wiper.
`connector 4` has four pins; without a number it has two.

Values are written as engineers write them: `10k`, `4k7`, `2R2`, `1M`, `100nF`,
`10µH`, `1e-6`, `5%`. A capital `M` is mega and a small `m` is milli.

## Parts of the libraries

Any symbol of KiCad's libraries is a part, by its name in quotes:

```ecl
VCC = 5V
U1 = "Timer:NE555P"
U2 = "Amplifier_Operational:LM358" pkg="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
Y1 = "Device:Crystal" 16MHz

VCC -- (U1.VCC, U1.RST, U2.8)
(U1.GND, U2.4) -- GND
```

It has the pins, the drawing and the usual footprint of the library. A pin with
several names, `TXD0/IO1`, goes by any of them. The project's folder `library/`
and the user's own libraries are searched too.

## Your own parts

A part no library has is defined by its pins:

```ecl
part ne555 {
    left   2 TRIG, 6 THRES, 5 CONT, 4 RESET
    right  3 OUT, 7 DISCH
    top    8 VCC
    bottom 1 GND
    footprint "Package_DIP:DIP-8_W7.62mm"
}

U1 = ne555
VCC -- (U1.VCC, U1.RESET)
```

Each pin has its number and, if you like, a name. The sides are where the pins
are on the symbol; `pins 1 OUT, 2 IN, …` leaves that open. A name with other characters than
letters, digits and `_` goes in quotes, `3 "IN+"`, and its pin is used by number.
`U1.GND` is all pins of that name.

In place of its pins a part can name a library's symbol:

```ecl
part timer {
    symbol "Timer:NE555P"
    footprint "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
}
```

Without a `footprint` the board shows simple pads. A single part may have another:
`U1 = ne555 pkg="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"`.

The built-in kinds have a usual package: 0805 for resistors, capacitors,
inductors and LEDs, SOD-123 for diodes, TO-92 for transistors and a pin header
for connectors. A size is enough for another chip, `R1 = 10k pkg=0603`, and any
footprint can be named in full: `pkg="Resistor_THT:R_Axial_DIN0207_L6.3mm_D2.5mm_P7.62mm_Horizontal"`.

`R2 = 10k fitted=no` is a part that is not soldered on: it has its pads on the
board, but is not in the parts list, the simulation or the 3D view.

## The linter

What looks like a mistake is a warning with the name of its rule:

- `decoupling`: a chip without a capacitor within 10 mm of a supply pin
- `unconnected`: an input or a supply pin on nothing
- `outputs`: outputs of several parts on one net
- `pull-up`: an open-collector output without a pull-up
- `i2c-pull-up`: the same for an I2C line
- `usb-esd`: USB data at a connector without ESD protection
- `crystal-load`: a crystal without a capacitor to ground on each side
- `fpga-bank`: a pin of an FPGA on a net with another voltage than its bank
- `fpga-clock`: a clock of an FPGA's design on a pin that is not made for clocks

If it is meant, say so on the part's line or above it:
`U6 = converter   # allow: unconnected  open is on`. The rules of KiCad's own checks
are silenced the same way, by KiCad's names: `# allow: courtyards_overlap`. Nets are known by names such
as `SDA`; for another, `interface i2c data, clock` says it.

## Simulation models

A SPICE file from the maker of a part tells how it behaves. Import it, and parts
use the models in it by their name:

```ecl
import "models/diodes.lib"

D1 = diode 1N4148
Q1 = npn BC547
```

A part takes the model that its value names, or else the one that is called like
its kind: `part ne555 { … }` uses a model `ne555`. To say it yourself, name the
model for one part, `U1 = amp model=LM358`, or in the part's definition:

```ecl
part amp {
    left   3 "IN+", 2 "IN-"
    right  1 OUT
    top    8 VCC
    bottom 4 VEE
    model "models/lm358.lib" LM358 (3, 2, 8, 4, 1)
}
```

The file needs no import then. The name may be left out when the file has only
one model or one called like the part, and the file when it is imported. The
brackets give the part's pins, by number or name, in the order of the model's
connections. They may be left out when the names or numbers are the same on both
sides; a warning tells when they are not.

`.subckt` and `.model` blocks for diodes, bipolar transistors, MOSFETs and JFETs
work, also as written for PSpice and LTspice; encrypted models do not. A file
that includes another needs that imported too.

Without a model, resistors, capacitors, inductors, diodes and LEDs are simulated
in a simple form. Other parts are left out.

## Supplies

`VCC = 5V` is a supply. `GND` is always there. Both are known in every circuit,
without a port. To give the net another name than the code uses, write
`V5 = rail("USB", 5V)`. A connection that shorts two supplies is an error.

## Connections

`--` connects.

```ecl
VCC -- R1 -- out -- R2 -- GND   # through the parts, from one end to the other
out -- (R3, C1) -- GND          # side by side
out -- (R4 -- C2, C3) -- GND    # a branch may be a chain
VCC -- R5 -- D1 -- GND          # a diode conducts along the chain
Q1.C -- R6.2                    # by pin: number, name, `anode`, `base`, …
```

A chain enters a part with two pins by pin 1 and leaves it by pin 2, and enters
a diode by its anode. For a part with more pins, say which one: `Q1.B`.

A name that is no part, such as `out`, is a net. The same name is the same net
everywhere in its circuit. `net out { R1.2  R2.1 }` lists a net's pins instead.
A chain may go on in the next line.

## Circuits

A circuit is a block to use several times. Its parts and nets are its own.

```ecl
circuit lowpass {
    input in
    output out
    param r = 1k
    param c = 100nF

    R1 = r
    C1 = c
    in -- R1 -- out -- C1 -- GND
}

F1 = lowpass { in = sensor }
F2 = lowpass { in = F1.out, r = 10k }

F2.out -- R9 -- GND
```

Ports (`input`, `output`, `bidir`) are connected in the braces or later, as
`F1.out`. A `param` is a default that the braces can replace; outside of a
circuit it names a value for the whole file. `F1.R1` is the part inside. On the
schematic and on the board it is called `F1_R1`.

Lay a circuit out once, in a `board` of its own, and place each use as a whole:

```ecl
circuit front {
    input in
    output out
    R1 = 1k
    C1 = 100nF
    in -- R1 -- out -- C1 -- GND
    board {
        place R1 at 0, 0
        place C1 at 3, 0 rotated 90
        track R1.2 to C1.1
    }
}
A1, A2, A3 = front { in = VCC }
board {
    place A1 at 10, 10
    place A2 at 30, 10 rotated 90
    place A3 at 30, 20 on bottom
    place A3.C1 at 36, 20     # by itself
}
```

Positions there are from where the use is placed. Tracks, vias, planes `within`
a region, texts and labels go along; `route` and `pair` are for the nets of each
use. Size, layers and `rules` belong to the outer board.

## Several files

A path is relative to the file it is in, or else to the project's folder. `.ecl`
may be left out. A project begins with `main.ecl`.

| | |
|---|---|
| `import "power.ecl"` | The file becomes part of this sheet, as if it were written here. Use it to split a large design. |
| `import "lib/filters.ecl" as filters` | A module. Its circuits, parts and params are used as `filters.lowpass`. |
| `import lowpass, highpass from "lib/filters.ecl"` | Only these, without a prefix. |

A module gives its circuits, its `part` definitions and its params, and nothing
else, so it can carry parts, supplies and tests to try its circuits on. Files that
import each other in a circle are an error.

## Simulation

```ecl
simulate {
    op                              # the resting point; the tests need it
    ac 1Hz to 1MHz points 20        # points per decade
    tran 10ms step 1us
    dc VCC 0V to 5V step 100mV
    analog sense, filtered          # firmware reads their real voltage
}
```

## Tests

```ecl
test "divider" {
    voltage out = 3.33V +- 1%
    voltage F1.out > 1V
    current D1 < 20mA
    value R1 = 10k
}
```

`+-` (or `±`) takes a percentage or an amount, such as `10mV`. Without one, what
is measured may be 1% off, and a value or a count must be exact.

In a test with steps time passes:

```ecl
test "a press switches it on" {
    run 50ms
    press SW1 bounce 5ms            # and release SW1
    level EN = high within 20ms     # or voltage, current, …
    voltage out < 3.4V for 10ms     # all of that time
    count EN rising = 1             # since the last count
    delay key falling to EN rising < 15ms
    set R4 2k                       # a potentiometer: set RV1 30%; a model: set U2 temperature 30C
    run 20ms
    frequency out = 1kHz +- 1%      # over the last `run`; duty, power
    temperature Q1 < 80C
    open R2                         # or: short C2
    repeat 20                       # bouncing 20 ways; or seed 7
}
```

`drive in` takes a voltage, `pwm 1kHz 40% 3.3V`, `square 1kHz 3.3V`,
`sine 1kHz 1V offset 2.5V`, `pulse 5V to 4V for 10ms`, `ramp 0V to 5V for 1ms` or
`file "wave.csv"`, a time and a voltage a line. High is above 70% and low below 30%
of the supply, or say `at 1.5V` after the net. `temperature` is the settled one, by
the part's `ThetaJA` in °C/W: `Q1 = npn BC817 ThetaJA=300`. A part without a model
needs `power=150mW`.

## Firmware

The program of an RP2040, an RP2350, an ATmega, an STM32 or an ESP32 runs on the circuit, unchanged, before the
board is made: an ELF, HEX or UF2 file that your own tools have built.

```ecl
firmware U3 "build/app.elf"

test "it starts and listens" {
    when level EN = high { press SW1 bounce 3ms }
    console U3 contains "ready" within 1s
    send U3 "speed 50"              # a line to its serial port
    console U3 contains "ok" within 20ms
    running U3                      # it has not crashed
}
```

An ATmega without a crystal needs its clock: `firmware U3 "build/app.elf" clock 8MHz`. On an STM32 that is the frequency of its crystal. For an ESP32 name the merged image, `firmware U4 "build/app.ino.merged.bin"`.

Its pins are found by their names, `GPIO14` or `PB5`. All other steps and
checks work as well: what the pins do is part of the simulation. Each `console`
looks at what came after the text that the last one found. `when` waits for a
`console`, a `bus` or a `level` while the test goes on, and then does what is in its block.
The chip sees its nets without the time that a capacitor takes. For those after
`analog` in `simulate`, ngspice goes along, and its ADC reads what they have.

A sensor on its I2C or SPI answers by a model, a file with its registers:

```ecl
behaviour U2 "models/tmp102.toml"
```

`set U2 temperature 18C` in a test then sets what it measures, and
`bus U2 contains "read 48: 12 00"` looks at what went over its bus, as `console` does
at what was said. [How to write a model](models.md).

## FPGA

The board decides which signal is on which pin, so the code names the ports of an
FPGA's design by their nets, and `build` writes the file of pins from that:

```ecl
fpga U5 {
    source "rtl/top.v"              # Verilog or VHDL, any number of files
    top blinky
    clock clk = CLK12 12MHz         # a port where a clock comes in
    port led = LED1 drive 8mA
    port sda = SDA pull up
    port "d[0]" = D0                # one of several bits, in quotes
}
```

It is a PCF file for Lattice's iCE40, `build/U5.pcf`, an LPF file for the ECP5, an XDC file for AMD's 7 series (XC7A, XC7K, XC7S, XC7Z),
a CCF file for Cologne Chip's GateMate and a CST file for Gowin; the last two have their clocks in `build/U5.sdc`. The levels of AMD's
and Gowin's pins go by the voltage of their bank, so wire its supply (`VCCO_35`, `VCCIO1`) and give that a voltage. A design in Verilog or VHDL runs on the circuit, live and in timed
tests, with `level`, `console` for its `$display` and `running`; it needs Verilator, and GHDL for VHDL. The checks tell of a
port without a pin, of a used pin without a port, and of what the format cannot say.
`circuitwright-cli program timing` tells whether the design reaches its clock, with the warning `fpga-timing`.
The pins `RGB0` to `RGB2` of an iCE40UP only pull down: drive them with `SB_RGBA_DRV`
or `SB_IO_OD` in the design.

## Board

```ecl
board {
    place R1 at 10, 5
    place F1.R1 at 20, 5 on bottom rotated 90
    route VCC, GND 0.5mm
    route all 0.25mm
}
```

Positions are in millimetres, angles in degrees.

`route` lays tracks, with vias where they change sides. For a net named
twice the first width counts, so `all` can come last for the rest. A connection
that has no way is a warning: give the parts around it more room.

A width can be for more than single nets, and for only a part of the way:

```ecl
board {
    route all 0.15mm at U3    # within 2 mm of the pads of U3
    route U2 0.8mm            # all nets of a part, or of a circuit in use
    route U3.VOUT 0.6mm       # the net of a pin
    route power 0.4mm         # the supplies, and what feeds a chip
    route all 0.2mm
}
```

Elsewhere than `at` that part, the next line that names the net counts.

A net can keep more distance from others, and be in a class of nets. An `area` is a
part of the board with a name, for a width and for a distance of its own:

```ecl
board {
    route HV 0.5mm clearance 0.6mm class HV
    pair CAN_P, CAN_N 0.25mm gap 0.2mm clearance 0.3mm class CAN
    area fine 20, 10 to 32, 22 on top clearance 0.12mm
    route all 0.12mm at fine
    route all 0.2mm
    route SENSE 0.3mm class HV off   # for tracks by hand: the router lays none
}
```

Of two nets the larger clearance counts, but in an area only that of the area. A
clearance of a net below that of the `rules` has no effect. The class is what KiCad's
rules call the nets by; names with spaces go in quotes, as `class "High voltage"`. KiCad
gets the classes and the areas with `export`.

If the project has KiCad design rules, in `kicad.kicad_dru` beside `main.ecl`, the
router goes by those on `clearance` and `track_width`, for a net class, a net
(`A.NetName`) or an area (`A.intersectsArea`). A warning lists the rules that it does not
understand, which only `check --kicad` tests.

What the copper has to keep to is in `rules`. These are the values without it:

```ecl
board {
    rules {
        clearance   0.2mm
        track_width 0.2mm         # for a route without a width
        via         0.6mm 0.3mm   # its size and its drill
    }
}
```

### Tracks laid by hand

```ecl
board {
    track R1.2 to 15, 8 to C1.1
    track U1.OUT to 20, 6 on bottom to 28, 6 on top to R4.1 width 0.5mm
    track GND 10, 5 to 14, 5
    via GND at 12, 9
    via GND at 14, 9 0.8mm 0.4mm   # with a size and a drill of its own
}
```

`track` goes in straight lines from one place to the next: a pin, for the middle
of its pad, or `x, y`. `on` a layer counts from that place on, with a via there
where the layer changes; a track begins on the layer of its pad, or else on the
`top`. The net is that of the pins; without any it comes first. Without a `width`
it is as wide as the net's `route`. A `via` line where a track changes layers gives
that via its size.

The autorouter leaves such copper as it is and joins the rest of the net to it if
the net has a `route`. The nets of a `pair` begun by hand are finished as single tracks.
`route SDA off` keeps the router away from a net.

### Texts and places

```ecl
board {
    text "v1.2" at 10, 5 rotated 90 size 1.5
    label R1 at 0, -2 size 0.8      # its name
    label C1 off
}
sheet {                # the schematic, in steps of 1.27 mm
    place R1 at 20, 10 rotated 90 mirrored
    tag out            # no wires
    wire SDA
}
```

**Edit** in the views writes all this. `sheet "power.ecl"` is a file's sheet,
`sheet F1` that of a circuit in use.

### Size and mounting

```ecl
board {
    size 80, 50 corner 3      # width, height, and how round the corners are
    holes m3                  # a hole for a screw in each corner
}
```

State the size of a board that is to be made: without one its edge is a
rectangle around the parts, which moves with them. Its corner at the top
left is `0, 0`, unless `at x, y` follows the size. `holes` has 4 mm from the
edges to the middle of the holes with `inset 4`; `hole 20, 5 m3` makes one, and
`hole 20, 5 3.2mm` one of any size. The screws are `m2`, `m2.5`, `m3` and `m4`.
Holes are called `H1`, `H2`, … on the board. Tracks and planes keep 0.5 mm from
the edge, and a warning tells of pads that are not on the board.

`format` takes a standard board instead of a size, with its holes if it has any:

```ecl
board {
    format din_4 rotated 90
}
```

- DIN rail cases: `din_1` to `din_6`, `din_9` and `din_12`, by their modules of
  17.5 mm; `din_um72 length 120` for a profile that is cut to length.
- Hammond cases: `hammond_1455c801`, `hammond_1455c1201`, `hammond_1455j1201`,
  `hammond_1455j1601`, `hammond_1455k1201`, `hammond_1455k1601`,
  `hammond_1455l1201`, `hammond_1455l1601`, `hammond_1455n1201`,
  `hammond_1455n1601`, `hammond_1593k`.
- Racks: `eurocard`.
- Add-on boards: `raspberry_pi_hat`, `raspberry_pi_uhat`, `arduino_uno`,
  `arduino_mega`, `arduino_nano`, `beaglebone_cape`, `launchpad_40`.

Compare the size with the drawing of the case. Any other shape is given by its
corners: `outline 0, 0 to 50, 0 to 50, 30 to 0, 20`.

### Layers and planes

```ecl
board {
    layers 4
    plane GND
    plane VCC on inner2
}
```

A board has two layers unless `layers` says more, always an even number. With
`layers auto` it has two if all tracks find a way there, or else four. Tracks are
put on inner layers only when the outer ones do not do, and a warning tells of
unused layers. The layers are called `top`, `inner1`, `inner2`, …
and `bottom`; KiCad's `F.Cu`, `In1.Cu` and `B.Cu` work too. Vias go through all of them.

`plane` fills a layer with the copper of a net, around everything else there.
Without `on` it is on the first free layer inside the board, or else on the
bottom. The net needs no `route`: its pads go down to the plane by a via. No
tracks of other nets are put on an inner layer with a plane; on an outer one they are.

A layer can have several planes, each `within` a part of the board, such as one
ground for each side of an isolated circuit:

```ecl
board {
    layers 4
    plane GND  on inner1 within 0, 0 to 48, 50
    plane GNDA on inner1 within 52, 0 to 100, 50
}
```

Two points are the corners of a rectangle, more are those of any shape. One
plane may lie inside another, but not overlap it partly.

`keepout` keeps an area free of copper, such as the one under an antenna:

```ecl
board {
    keepout 40, 0 to 60, 12                  # no tracks, vias or planes, on any layer
    keepout planes 0, 0 to 8, 8 on inner1    # only `tracks`, `vias` or `planes`
}
```

Its corners are given like those of a plane. Pads may be there. Areas that a
footprint of KiCad keeps free, as under the antenna of a module, count by
themselves.

### Pairs and equal lengths

```ecl
board {
    pair USB_P, USB_N 0.2mm gap 0.15mm
    route CLK, D0, D1 0.2mm
    match CLK, D0, D1 within 0.3mm
}
```

`pair` runs two nets side by side: the width of each track, then what is between
them. Without these the `rules` count. The two change layers together, and the
shorter one is lengthened, to within 0.1 mm. Put the pads of the two next to
each other at both ends, or a warning says that the pair is not side by side all
the way. KiCad's check complains about a gap below 0.2 mm until its rules allow it.

`match` makes nets as long as the longest of them, with meanders where there is
room; without `within` they may differ by 0.5 mm. The height of vias does not
count. A pair in it is lengthened as one. A net that stays too short is a warning.

### Impedance

```ecl
board {
    stackup jlc04161h_7628
    plane GND on inner1
    plane GND on inner2
    pair USB_P, USB_N 90ohm   # between the two; `gap 0.2mm` can follow
    route RF 50ohm
}
```

The width follows from the `stackup`, which also gives the number of layers, and
from the plane on the next layer, which has to be under all of the net. The net
stays on layers with such a plane. The stackups are `fr4_2`, `jlc04161h_7628`,
`_3313`, `_2116`, `_1080`, `jlc06161h_` with the same endings, `oshpark_2`,
`oshpark_4` and `oshpark_6`. Any other is written from the top, with thickness
and dielectric constant:

```ecl
board {
    stackup {
        copper 35um
        core 1.5mm 4.5
        copper 35um
    }
}
```

One to use again is a file, `stackups/house_4.toml` in the project, or in
`~/.config/circuitwright/stackups/` for all projects. `stackup house_4` then names
it. The project's file goes before the user's, and that before a maker's:

```toml
title = "Our maker, 4 layers"
layers = ["copper 35um", "prepreg 0.2mm 4.4", "copper 17um", "core 1.1mm 4.6",
          "copper 17um", "prepreg 0.2mm 4.4", "copper 35um"]
etch = "18um"    # how much narrower a track is above than below; can be left out
mask = { over_copper = "15um", over_board = "30um", er = 3.8 }    # so can this
```

## Older forms

These mean the same and keep working: `res "10k"`, `VCC = rail("VCC", 5V)`,
`GND = gnd()`, `R1.pin1`, `analysis ac 20 1 1meg` in a `project` block,
`node out = 2.5 tolerance = 0.1`, and `place R1 at (10, 5) on B.Cu rot = 90`.

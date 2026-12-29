# The `.ecl` language

An `.ecl` file says which parts there are and what is connected. The schematic,
the board and the simulation follow from it.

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
`schottky`, `npn`, `connector` and `resistor_pack`; short forms such as `res`, `cap` and `ind` work
too. `connector 4` has four pins; without a number it has two.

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
several names, `TXD0/IO1`, goes by any of them. The libraries must be installed;
those in the project's folder `library/` and the user's own are found too.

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
are on the symbol. `pins 1 OUT, 2 IN, …` leaves that open: the pins then go down
the left and up the right, as on a chip. A name with other characters than
letters, digits and `_` goes in quotes, `3 "IN+"`, and its pin is used by number.
Pins of the same name are reached together: `U1.GND` is all of them.

In place of its pins a part can name a library's symbol:

```ecl
part timer {
    symbol "Timer:NE555P"
    footprint "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
}
```

A `footprint` is one of KiCad's libraries, which must be installed. Without one
the board shows simple pads. A single part may have another, as in
`U1 = ne555 pkg="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"`.

The built-in kinds have a usual package: 0805 for resistors, capacitors,
inductors and LEDs, SOD-123 for diodes, TO-92 for transistors and a pin header
for connectors. A size is enough for another chip, `R1 = 10k pkg=0603`, and any
footprint can be named in full: `pkg="Resistor_THT:R_Axial_DIN0207_L6.3mm_D2.5mm_P7.62mm_Horizontal"`.

## The linter

What looks like a mistake is a warning with the name of its rule:

- `decoupling`: a chip without a capacitor within 10 mm of a supply pin
- `unconnected`: an input or a supply pin on nothing
- `outputs`: outputs of several parts on one net
- `pull-up`: an open-collector output without a pull-up
- `i2c-pull-up`: the same for an I2C line
- `usb-esd`: USB data at a connector without ESD protection
- `crystal-load`: a crystal without a capacitor to ground on each side

If it is meant, say so on the part's line or on one of its own above:
`U6 = converter   # allow: unconnected  open is on`. Nets are known by names such
as `SDA`; for another, `interface i2c data, clock` says it. `docs/rules.md` tells
how a project adds rules.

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
connections. They may be left out when the names or the numbers are the same on
both sides; if that does not tell, you get a warning with the model's
connections to put in order.

Model files end in `.lib`, `.mod`, `.sub`, `.cir` or the like. `.subckt` and
`.model` blocks for diodes, bipolar transistors, MOSFETs and JFETs work, also as
written for PSpice and LTspice. Encrypted models do not. A file that includes
another needs that imported too.

Without a model, resistors, capacitors, inductors, diodes and LEDs are simulated
in a simple form. Other parts are left out, and the results name them.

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
A chain may go on in the next line, before or after a `--`.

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

## Several files

A path is relative to the file it is in, or else to the project's folder. `.ecl`
may be left out. A project begins with `main.ecl`.

| | |
|---|---|
| `import "power.ecl"` | The file becomes part of this sheet, as if it were written here. Use it to split a large design. |
| `import "lib/filters.ecl" as filters` | A module. Its circuits, parts and params are used as `filters.lowpass`. |
| `import lowpass, highpass from "lib/filters.ecl"` | Only these, without a prefix. |

A module gives its circuits, its `part` definitions and its params, and nothing
else: what it places, its supplies, tests and simulations stay out of the design. So a module can carry a
bench to try its circuits on. Modules may import others. Files that import each
other in a circle are an error.

In the window, a file that the project imports is edited with the whole project
in view. A file that nothing imports is shown as a circuit of its own.

## Simulation

```ecl
simulate {
    op                              # the resting point; the tests need it
    ac 1Hz to 1MHz points 20        # points per decade
    tran 10ms step 1us
    dc VCC 0V to 5V step 100mV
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

`+-` (or `±`) takes a percentage or an amount, such as `10mV`. Without one, a
voltage or a current may be 1% off, and a value must be exact.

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

`route` lays tracks on all layers of the board, with vias where they change
sides. The nets are routed together: one makes room for another. For a net named
twice the first width counts, so `all` can come last for the rest. A wide track
gets narrower where it enters a small pad. A connection that has no way is a
warning, and is left as a ratsnest line: give the parts around it more room.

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

What is `at` a part does not count as the width of the net: elsewhere that is
the next one that names it. Of two for one place the first counts.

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
}
```

`track` goes in straight lines from one place to the next: a pin, for the middle
of its pad, or `x, y`. `on` a layer counts from that place on, with a via there
where the layer changes; a track begins on the layer of its pad, or else on the
`top`. The net is that of the pins; without any it comes first. Without a `width`
it is as wide as the net's `route`.

The autorouter leaves such copper as it is, goes around it, and joins the rest of
the net to it if the net has a `route`. A warning tells of a track that is too
near to something else. The PCB view has the position of the mouse in its corner.
The nets of a `pair` that are begun by hand are finished as single tracks.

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

Compare the size with the drawing of the case before you have a board made. Any
other shape is given by its corners: `outline 0, 0 to 50, 0 to 50, 30 to 0, 20`.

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
layers that nothing is on. The layers are called `top`, `inner1`, `inner2`, …
and `bottom`; KiCad's `F.Cu`, `In1.Cu` and `B.Cu` work too. Vias go through all of them.

`plane` fills a layer with the copper of a net, around everything else there.
Without `on` it is on the first free layer inside the board, or else on the
bottom. The net needs no `route`: its pads go down to the plane by a via, and those that go through the board join it by four spokes,
so that they can be soldered. No tracks of other nets are put on an inner layer
with a plane. On an outer one they are, though as few as can be; where they cut
the plane in pieces, these are joined by tracks.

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
plane may lie inside another, which leaves room for it, but not overlap it
partly. Tracks can cross what is free between the planes.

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
each other at both ends; where they are not, a warning says that the pair is not
side by side all the way. The width and gap are yours to choose: the impedance
they give is not worked out. KiCad applies its own clearance of 0.2 mm to an
exported board, so its check complains about a smaller gap until the project's
rules allow it.

`match` makes nets as long as the longest of them, with meanders where there is
room; without `within` they may differ by 0.5 mm. What counts is all the track
of a net, without the height of its vias. Both nets of a pair can be in it: the
pair is lengthened as one. A net that stays too short is a warning.

## Older forms

These mean the same and keep working: `res "10k"`, `VCC = rail("VCC", 5V)`,
`GND = gnd()`, `R1.pin1`, `analysis ac 20 1 1meg` in a `project` block,
`node out = 2.5 tolerance = 0.1`, and `place R1 at (10, 5) on B.Cu rot = 90`.

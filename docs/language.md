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
R5 = resistor 10k pkg=R_0402    # further properties are name=value
```

The kinds are `resistor`, `capacitor`, `inductor`, `led`, `diode`, `npn`,
`connector` and `resistor_pack`; short forms such as `res`, `cap` and `ind` work
too. A `resistor_pack` can not be wired up yet, as its symbol has all pins of a
side in one place.

Values are written as engineers write them: `10k`, `4k7`, `2R2`, `1M`, `100nF`,
`10µH`, `1e-6`, `5%`. A capital `M` is mega and a small `m` is milli.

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
| `import "lib/filters.ecl" as filters` | A module. Its circuits and params are used as `filters.lowpass`. |
| `import lowpass, highpass from "lib/filters.ecl"` | Only these, without a prefix. |

A module gives its circuits and params, and nothing else: its own parts,
supplies, tests and simulations stay out of the design. So a module can carry a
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

Positions are in millimetres, angles in degrees. What finds no way clear of the
other nets is left as a ratsnest line.

`rules` and `stackup` blocks are read, but have no effect yet.

## Older forms

These mean the same and keep working: `res "10k"`, `VCC = rail("VCC", 5V)`,
`GND = gnd()`, `R1.pin1`, `analysis ac 20 1 1meg` in a `project` block,
`node out = 2.5 tolerance = 0.1`, and `place R1 at (10, 5) on B.Cu rot = 90`.

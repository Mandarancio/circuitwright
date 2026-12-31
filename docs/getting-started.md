# Your first board

We make a small board that tells a microcontroller the voltage of a 12 V battery,
from the first line to the files for the board maker. It takes about twenty minutes.
You need [Circuitwright](installation.md), ngspice for step 3, and KiCad 10 for the 3D view and steps 5
and 6.

![The finished project: code, schematic, board and 3D view](images/start.png)

## 1. A new project

Start `circuitwright` and choose **New project**. Give it the name `battery`. It opens with a
small circuit to start from. Delete all of it.

## 2. The circuit

Write the parts, one to a line. The kind follows from the name or the value:

```ecl
VBAT = 12V
J1 = connector 2                 # the battery
J2 = connector 2                 # to the microcontroller
R1 = 30k
R2 = 10k
C1 = 100nF
R3 = 4k7
D1 = led green
```

Then connect them. `--` goes through a part from one end to the other, and brackets put
parts side by side:

```ecl
J1.1 -- VBAT
J1.2 -- GND
VBAT -- R1 -- sense -- (R2, C1) -- GND
VBAT -- R3 -- D1 -- GND
J2.1 -- sense
J2.2 -- GND
```

`sense` is a net, because no part has that name. The schematic draws itself as you type. Click
a part in it, and the code and the other views show the same part.

Mistakes are listed in **Problems**, each with its line. Try it: write `R9` in place of `R3` in a
connection.

## 3. Simulation and a test

A `simulate` block says what to compute, and a `test` what must be true:

```ecl
simulate {
    op                           # at rest; tests need it
    ac 1Hz to 100kHz points 20   # how the filter behaves
}

test "the output suits a 3.3 V input" {
    voltage sense = 3V +- 2%
    current D1 < 5mA
}
```

Press **Run**. In the **Simulate** workspace you see the curves, the heat of each
part and the tests. Change `R1` to `10k` and run again: the first test fails, for 6 V would
be too much for the microcontroller. A click on it leads to its line.

## 4. The board

```ecl
board {
    size 30, 20 corner 2
    place J1 at 4, 8
    place J2 at 26, 8
    place R1 at 12, 6
    place R2 at 18, 6 rotated 90
    place C1 at 21, 6 rotated 90
    place R3 at 10, 14
    place D1 at 16, 14
    plane GND
    route VBAT 0.5mm
    route all 0.25mm
}
```

Places are in millimetres from the corner at the top left. The autorouter lays the tracks
at once, and again after each change. `plane GND` fills the bottom with copper, which every pin
on `GND` goes to.

You can also do this with the mouse: press **Edit** in the PCB view and drag a part. The
line in the code changes with it.

## 5. Checks

Press **Check with KiCad** in **Problems**. Warnings of silkscreen are only
about the print on the board; errors have to be mended. The command line does the same:

```sh
circuitwright-cli --project battery check --strict --kicad
```

## 6. Files for the board maker

Choose **File > Export Gerbers**, or:

```sh
circuitwright-cli --project battery build --gerbers
```

The Gerbers and the drill file are in `battery/build/gerbers`, the list of parts is
`battery/build/battery.csv`. Look at the Gerbers in a viewer before you order. To go on in KiCad instead, choose
**File > Export as KiCad project**.

## The whole file

```ecl
# Reports a battery of up to 12 V to a microcontroller, and shows that it is on.

VBAT = 12V
J1 = connector 2                 # the battery
J2 = connector 2                 # to the microcontroller
R1 = 30k
R2 = 10k
C1 = 100nF
R3 = 4k7
D1 = led green

J1.1 -- VBAT
J1.2 -- GND
VBAT -- R1 -- sense -- (R2, C1) -- GND
VBAT -- R3 -- D1 -- GND
J2.1 -- sense
J2.2 -- GND

simulate {
    op
    ac 1Hz to 100kHz points 20
}

test "the output suits a 3.3 V input" {
    voltage sense = 3V +- 2%
    current D1 < 5mA
}

board {
    size 30, 20 corner 2
    place J1 at 4, 8
    place J2 at 26, 8
    place R1 at 12, 6
    place R2 at 18, 6 rotated 90
    place C1 at 21, 6 rotated 90
    place R3 at 10, 14
    place D1 at 16, 14
    plane GND
    route VBAT 0.5mm
    route all 0.25mm
}
```

## Go on

- [The window](application.md): views, workspaces and keys
- [Designing a board](boards.md): tracks by hand, layers, impedance
- [The `.ecl` language](language.md), complete
- [Examples](examples.md) of whole instruments

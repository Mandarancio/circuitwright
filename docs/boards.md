# Designing a board

How to do the usual things. The [language guide](language.md#board) has every detail.

## Start with the size and the places

```ecl
board {
    size 60, 40 corner 3
    holes m3
    place U1 at 30, 20
    place C1 at 26, 17 rotated 90
    place J1 at 4, 20 rotated 270
}
```

Put the connectors first, then the chips, then each decoupling capacitor next to its supply pin: the linter warns
when one is more than 10 mm away. A `format` takes the size of a standard case in place of `size`;
**Size** in the PCB view lists them.

## Let the autorouter work

```ecl
board {
    plane GND
    route power 0.5mm
    route all 0.2mm
}
```

The first line that names a net counts, so put `all` last. If a connection finds no way, give the
parts more room, turn one of them, or add layers with `layers 4`. `layers auto` takes four only when two
do not do. After an edit only what changed is routed again; **Reroute** starts anew.

## Lay the important tracks yourself

Use the tools of **Edit** in the PCB view, or write them:

```ecl
board {
    track U1.8 to C1.1 width 0.5mm
    via GND at 28, 24
    route SENSE off
}
```

The router leaves them as they are and joins the rest. `off` keeps it away from a net altogether.

## Supplies, high voltage and tight places

```ecl
board {
    route HV 0.5mm clearance 1.5mm
    route all 0.15mm at U1
    area fine 20, 10 to 32, 22 clearance 0.12mm
    keepout 50, 0 to 60, 12
    route all 0.2mm
}
```

- `clearance` keeps a net away from the others. How much a voltage needs depends on the standard that your
  product has to meet; look it up there.
- `at U1` is for the surroundings of a chip whose pins are close together.
- `area … clearance` allows less, or asks for more, in one part of the board.
- `keepout` keeps copper away, such as from under an antenna. What a footprint of KiCad keeps free needs no line.

## USB, CAN and other pairs

```ecl
board {
    stackup jlc04161h_7628
    plane GND on inner1
    plane GND on inner2
    pair USB_P, USB_N 90ohm
    route RF 50ohm
    match CLK, D0, D1 within 0.3mm
}
```

With a stackup the width follows from the impedance. Choose the stackup that your board maker offers; you can add
its own as a file. See [Impedance](language.md#impedance).

## Isolation

Give each side a ground of its own and a plane that ends at the barrier:

```ecl
board {
    layers 4
    plane GND  on inner1 within 0, 0 to 48, 50
    plane GNDA on inner1 within 52, 0 to 100, 50
    keepout 48, 0 to 52, 50
}
```

The [`daq` example](examples.md) does this.

## The same circuit several times

Lay a circuit out once, in a `board` block of its own, and place it as a whole as often as you
need it. See [Circuits](language.md#circuits); the [`quad` example](examples.md) has one input four times.

## Before you order

1. `circuitwright-cli --project board check --strict --kicad` ends with `"status": "ok"`.
2. Compare the footprints with the data sheets, above all of connectors and of parts from the internet.
3. Look at the Gerbers in a viewer, and at the board in KiCad.
4. Make sure that the tracks, holes and layers are within what your maker can do. Put its limits in `rules`.
5. Order a few first. Circuitwright is young, and no example of it has been built yet.

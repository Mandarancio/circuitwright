# Simulation, tests and heat

For a board whose chips have a program, see [Firmware on the board](firmware.md).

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

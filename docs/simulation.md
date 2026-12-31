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

Tests look at the resting point, so the `simulate` block needs `op`. `circuitwright-cli test` ends with exit
code 1 if one fails, which is what a [CI job](cli.md#in-ci) needs.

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

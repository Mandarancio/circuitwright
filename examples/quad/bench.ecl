# What the instrument does at rest, right after power-up: the supplies stand,
# and both outputs are at zero. The digital parts have no models and draw
# nothing; lib/power.lib says how simple the others are.

simulate {
    op
}

test "the digital side has its supplies" {
    voltage v5 = 5V +- 2%
    voltage v3 = 3.3V +- 2%
}

test "the converter supplies the analog side" {
    voltage a15p = 15V +- 2%
    voltage a15n = -15V +- 2%
    voltage a5 = 5V +- 2%
    voltage GNDA = 0V +- 1mV
}

test "the outputs start at zero" {
    voltage vref = 2.5V +- 5mV
    voltage OUT.out_a = 0V +- 10mV
    voltage OUT.out_b = 0V +- 10mV
}

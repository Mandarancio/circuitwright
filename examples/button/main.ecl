# A button that does not bounce, and a transistor that drives a load.
# Its tests press the button and change the load while time passes.

import "bjt.lib"

VCC = 5V

# The button, with a filter that hides its bouncing.
SW1 = button
R1 = 10k
R2 = 1k
C1 = 1uF

VCC -- R1 -- key -- SW1 -- GND
key -- R2 -- clean -- C1 -- GND

# The switch for the load. ThetaJA is of the SOT-23 on a small board.
J1 = connector
Q1 = npn BC817 ThetaJA=300
R3 = 1k
R4 = 47

J1.1 -- control -- R3 -- Q1.B
J1.2 -- GND
VCC -- R4 -- load -- Q1.C
Q1.E -- GND

test "a press counts once" {
    run 100ms
    level clean = high
    press SW1 bounce 3ms
    level clean = low within 20ms
    count clean falling = 1
    repeat 20
}

test "the switch stays cool" {
    drive control 5V
    run 1ms
    voltage load < 300mV
    temperature Q1 < 60C
    set R4 15
    run 1ms
    temperature Q1 < 100C
}

test "dimmed by half" {
    drive control pwm 1kHz 50% 5V
    run 10ms
    duty load = 50% +- 2%
    power R4 = 250mW +- 10%
}

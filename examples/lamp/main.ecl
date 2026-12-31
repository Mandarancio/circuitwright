# A lamp on a Raspberry Pi Pico: a button turns it on, dims it and turns it
# off. The tests run the real firmware, firmware/lamp.elf, on this circuit.

part pico {
    left   1 GPIO0, 2 GPIO1, 3 GND, 4 GPIO2, 5 GPIO3, 6 GPIO4, 7 GPIO5, 8 GND, 9 GPIO6, 10 GPIO7,
           11 GPIO8, 12 GPIO9, 13 GND, 14 GPIO10, 15 GPIO11, 16 GPIO12, 17 GPIO13, 18 GND, 19 GPIO14, 20 GPIO15
    right  40 VBUS, 39 VSYS, 38 GND, 37 "3V3_EN", 36 "3V3", 35 ADC_VREF, 34 GPIO28, 33 AGND, 32 GPIO27, 31 GPIO26,
           30 RUN, 29 GPIO22, 28 GND, 27 GPIO21, 26 GPIO20, 25 GPIO19, 24 GPIO18, 23 GND, 22 GPIO17, 21 GPIO16
    footprint "Module:RaspberryPi_Pico_Common_THT"
}

U1 = pico
firmware U1 "firmware/lamp.elf"

# The lamp, with about 2 mA.
R1 = 680
D1 = led
U1.GPIO15 -- lamp -- R1 -- D1.A
D1.K -- GND

# The firmware pulls the button up and hides its bouncing.
SW1 = button
U1.GPIO14 -- key -- SW1 -- GND

# Starts the firmware anew.
SW2 = button
U1.RUN -- SW2 -- GND
U1.GND -- GND

test "a press turns the lamp on" {
    run 50ms
    console U1 contains "lamp off"
    level lamp = low
    press SW1 bounce 5ms
    level lamp = high within 40ms
    run 20ms
    duty lamp = 20% +- 1%
    release SW1 bounce 5ms
    run 40ms
    console U1 contains "lamp dim"
    count lamp rising > 50
    running U1
    repeat 10
}

test "it listens to the serial port" {
    when console U1 contains "ready" { send U1 "on" }
    console U1 contains "lamp on" within 50ms
    level lamp = high for 10ms
    current D1 = 2mA +- 40%
    send U1 "bright"
    console U1 contains "off, dim or on?" within 20ms
}

board "lamp" {
    size 56, 56 at 2, 2
    place U1 at 8, 6
    place D1 at 48, 14
    place R1 at 40, 14
    place SW1 at 44, 28
    place SW2 at 44, 44
    plane GND
    route all 0.3mm
}

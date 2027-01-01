# A thermostat on a Raspberry Pi Pico. The sensor is a model, models/tmp102.toml,
# so the tests make it warm and cold for the real firmware, firmware/thermostat.elf.

part pico {
    left   1 GPIO0, 2 GPIO1, 3 GND, 4 GPIO2, 5 GPIO3, 6 GPIO4, 7 GPIO5, 8 GND, 9 GPIO6, 10 GPIO7,
           11 GPIO8, 12 GPIO9, 13 GND, 14 GPIO10, 15 GPIO11, 16 GPIO12, 17 GPIO13, 18 GND, 19 GPIO14, 20 GPIO15
    right  40 VBUS, 39 VSYS, 38 GND, 37 "3V3_EN", 36 "3V3", 35 ADC_VREF, 34 GPIO28, 33 AGND, 32 GPIO27, 31 GPIO26,
           30 RUN, 29 GPIO22, 28 GND, 27 GPIO21, 26 GPIO20, 25 GPIO19, 24 GPIO18, 23 GND, 22 GPIO17, 21 GPIO16
    footprint "Module:RaspberryPi_Pico_Common_THT"
}

part tmp102 {
    left   1 SCL, 6 SDA, 3 ALERT
    right  4 VDD, 5 ADD0, 2 GND
    footprint "Package_TO_SOT_SMD:SOT-563"
}

U1 = pico
firmware U1 "firmware/thermostat.elf"
U1.GND -- GND

U2 = tmp102
behaviour U2 "models/tmp102.toml"
V3 = 3.3V
U1.3V3 -- V3
V3 -- U2.VDD -- C1 -- GND
C1 = 100nF
U2.GND -- GND
U2.ADD0 -- GND

# The bus needs its pull-ups: without them the firmware finds no sensor.
R1, R2 = 4.7k
V3 -- R1 -- sda
V3 -- R2 -- scl
U1.GPIO4 -- sda -- U2.SDA
U1.GPIO5 -- scl -- U2.SCL

# A light stands for the heater.
R3 = 680
D1 = led
U1.GPIO15 -- heater -- R3 -- D1.A
D1.K -- GND

test "it heats when it is cold" {
    console U1 contains "25.0 C, heater off" within 500ms
    level heater = low
    set U2 temperature 18C
    level heater = high within 150ms
    console U1 contains "18.0 C, heater on" within 50ms
    bus U2 contains "read 48: 12 00"          # 18 C, as sixteenths in the upper 12 bits
    set U2 temperature 21C
    level heater = high for 200ms
    set U2 temperature -10.5C
    console U1 contains "-10.5 C, heater on" within 150ms
    set U2 temperature 23C
    level heater = low within 150ms
    running U1
}

test "a broken wire switches it off" {
    set U2 temperature 10C
    level heater = high within 500ms
    open R1
    level heater = low within 300ms
    bus U1 contains "the data line stays low"
    running U1
}

board "thermostat" {
    size 60, 56 at 2, 2
    place U1 at 8, 6
    place U2 at 42, 14
    place C1 at 47, 14
    place R1 at 42, 20
    place R2 at 46, 20
    place R3 at 42, 40
    place D1 at 50, 40
    plane GND
    rules {
        clearance 0.15mm        # as between the pads of U2
    }
    route all 0.25mm
}

# A sensor input with a two-stage filter and a power light.
# The design is spread over three files; `main.ecl` is where it begins.

import "power.ecl"                    # the same sheet, in another file
import "lib/filters.ecl" as filters   # a module: circuits to use by name

J1 = connector

J1.1 -- sensor
J1.2 -- GND

F1 = filters.second_order { in = sensor }
R1 = 1M

F1.out -- signal -- R1 -- GND

simulate {
    op
}

test "power light" {
    current D1 < 20mA
    current D1 > 1mA
}

board "sensor" {
    size 42, 29 at 2, 7
    place J1 at 5, 15
    place F1.A.R1 at 15, 10
    place F1.A.C1 at 20, 20
    place F1.B.R1 at 25, 10
    place F1.B.C1 at 30, 20
    place R1 at 38, 15
    place R2 at 15, 32 rotated 90
    place D1 at 30, 32
    place C1 at 40, 32
    route all 0.3mm
}

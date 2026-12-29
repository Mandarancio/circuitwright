# A light that blinks about once a second.

import ne555 from "chips.ecl"
import "models.lib"

param axial = "Resistor_THT:R_Axial_DIN0207_L6.3mm_D2.5mm_P7.62mm_Horizontal"

VCC = 5V
J1 = connector pkg="Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical"
U1 = ne555
R1 = 10k pkg=axial
R2 = 47k pkg=axial
R3 = 470 pkg=axial
C1 = 10uF pkg="Capacitor_THT:CP_Radial_D5.0mm_P2.50mm"
C2 = 10nF pkg="Capacitor_THT:C_Disc_D3.0mm_W1.6mm_P2.50mm"
C3 = 100nF pkg="Capacitor_THT:C_Disc_D3.0mm_W1.6mm_P2.50mm"
D1 = led red pkg="LED_THT:LED_D5.0mm"

# The rate: 1.4 / ((R1 + 2 R2) C1) = 1.4 Hz

J1.1 -- VCC
J1.2 -- GND

VCC -- (U1.VCC, U1.RESET)
VCC -- C3 -- GND                 # next to the chip
VCC -- R1 -- U1.DISCH -- R2 -- timing -- C1 -- GND
timing -- (U1.TRIG, U1.THRES)
U1.CONT -- C2 -- GND
U1.OUT -- light -- R3 -- D1 -- GND
U1.GND -- GND

simulate {
    tran 3s
}

board "blinker" {
    size 40, 28 at 0.5, 5
    place J1 at 6, 22 rotated 270
    place U1 at 20, 14
    place R1 at 30, 8
    place R2 at 32, 12 rotated 270
    place R3 at 20, 8 rotated 180
    place C1 at 14, 18 rotated 90
    place C2 at 14, 30 rotated 180
    place C3 at 25, 10
    place D1 at 4, 14 rotated 90
    plane GND
    route all 0.3mm
}

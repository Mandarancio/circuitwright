# What is between the converters and the screw terminals. The bench at the end
# tries it: circuitwright-cli --project examples/daq/lib/frontend.ecl test

import "opa2277.lib"

# An input: SMA connector, protection and a 160 kHz filter. 100 ohm before the
# 1 Mohm of the ADC takes 0.01 %. It is laid out once, for every use.
circuit input_channel {
    output out
    bidir gnd

    J1 = "Connector:Conn_Coaxial" pkg="Connector_Coaxial:SMA_Samtec_SMA-J-P-H-ST-EM1_EdgeMount"
    D1 = "Device:D_TVS" SMAJ12CA pkg="Diode_SMD:D_SMA"
    R1 = 100 pkg=0603
    C1 = 10nF pkg=0603

    J1.1 -- in -- R1 -- out -- C1 -- gnd
    in -- D1.1
    (D1.2, J1.2) -- gnd

    board {
        place J1 at 0, 0
        place D1 at -11, 0
        place R1 at -17, 0
        place C1 at -20.4, 0 rotated 90
    }
}

# From 0..2.5 V to ±10 V, twice. With Rf = 30k, Rr = 7.5k to the reference and
# Rg = 10k to ground:
#   out = in * (1 + Rf/Rr + Rf/Rg) - ref * Rf/Rr = 8 in - 4 * 2.5 V
# The resistors set the accuracy: take 0.1 % and 25 ppm/K.
circuit bipolar_output {
    input a, b, ref
    output out_a, out_b
    bidir vp, vn, gnd

    U1 = "Amplifier_Operational:OPA2277" pkg="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm" model=OPA2277
    C1, C2 = 100nF pkg=0603
    vp -- U1.8
    vn -- U1.4
    vp -- C1 -- gnd
    vn -- C2 -- gnd

    R1, R5 = 30k pkg=0603
    R2, R6 = 7k5 pkg=0603
    R3, R7 = 10k pkg=0603
    R4, R8 = 100 pkg=0603
    D1, D2 = "Device:D_TVS" SMAJ12CA pkg="Diode_SMD:D_SMA"

    a -- U1.3
    ref -- R2 -- inv_a -- R3 -- gnd
    U1.1 -- R1 -- inv_a -- U1.2
    U1.1 -- R4 -- out_a -- D1.1
    D1.2 -- gnd

    b -- U1.5
    ref -- R6 -- inv_b -- R7 -- gnd
    U1.7 -- R5 -- inv_b -- U1.6
    U1.7 -- R8 -- out_b -- D2.1
    D2.2 -- gnd
}

# ---- Bench
VP = 15V
VN = -15V
VREF = 2.5V
MID = 1.25V

Ends = bipolar_output { a = VREF, b = GND, ref = VREF, vp = VP, vn = VN, gnd = GND, out_a = highest, out_b = lowest }
Rest = bipolar_output { a = MID, b = MID, ref = VREF, vp = VP, vn = VN, gnd = GND, out_a = rest_a, out_b = rest_b }

simulate {
    op
}

test "the outputs reach both ends" {
    voltage highest = 10V +- 10mV
    voltage lowest = -10V +- 10mV
}

test "after power-up the outputs are at zero" {
    voltage rest_a = 0V +- 5mV
    voltage rest_b = 0V +- 5mV
}

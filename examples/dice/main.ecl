# An electronic dice with an iCE40 FPGA: hold the button, let go, and it rolls
# to a stop. The tests run the real design, gateware/dice.v, on this circuit.
# It needs KiCad's libraries, and Verilator for the design. It is an example,
# and has not been built.

# 5 V in, 3.3 V for the pins and 1.2 V for the inside of the FPGA.
V5 = 5V
J1 = connector 2
J1.1 -- V5
J1.2 -- GND
U2 = "Regulator_Linear:AP2112K-3.3"
U3 = "Regulator_Linear:AP2112K-1.2"
C1, C2, C3 = 1uF
V5 -- (U2.VIN, U2.EN)
V5 -- C1 -- GND
U2.VOUT -- v3 -- C2 -- GND
v3 -- (U3.VIN, U3.EN)
U3.VOUT -- v12 -- C3 -- GND
(U2.GND, U3.GND) -- GND

U1 = "FPGA_Lattice:ICE40UP5K-SG48ITR"
U1.VCC -- v12
(U1.VCCIO_0, U1.VCCIO_2, U1.SPI_VCCIO1, U1.VPP_2V5) -- v3
U1.GND -- GND
C4, C5 = 100nF pkg=0402
C6, C7, C8 = 100nF pkg=0402
v12 -- (C4, C5) -- GND
v3 -- (C6, C7, C8) -- GND

# The supply of the PLL goes through a filter, used or not.
R6 = 100 pkg=0402
C11 = 10uF
C12 = 100nF pkg=0402
v12 -- R6 -- vpll -- U1.VCCPLL
vpll -- (C11, C12) -- GND

# The clock.
Y1 = "Oscillator:ASE-xxxMHz"
C9 = 100nF pkg=0402
v3 -- (Y1.Vdd, Y1.EN)
v3 -- C9 -- GND
Y1.GND -- GND
Y1.OUT -- CLK12 -- U1.IOT_46b_G0

# The FPGA forgets its design without power, and loads it from this flash.
# J2 is for the programmer, which holds the FPGA in reset meanwhile.
U4 = "Memory_Flash:W25Q32JVSS"
C10 = 100nF pkg=0402
v3 -- U4.VCC
v3 -- C10 -- GND
U4.GND -- GND
R1, R2, R3, R4, R5 = 10k pkg=0402
U1.IOB_35b_SPI_SS -- flash_cs -- U4.1
U1.IOB_34a_SPI_SCK -- flash_clk -- U4.6
U1.IOB_32a_SPI_SO -- flash_in -- U4.5
U1.IOB_33b_SPI_SI -- flash_out -- U4.2
v3 -- R1 -- flash_cs
v3 -- R2 -- U4.3
v3 -- R3 -- U4.7
v3 -- R4 -- creset -- U1.CRESET
v3 -- R5 -- cdone -- U1.CDONE
J2 = connector 8
J2.1 -- v3
J2.2 -- flash_cs
J2.3 -- flash_clk
J2.4 -- flash_in
J2.5 -- flash_out
J2.6 -- creset
J2.7 -- cdone
J2.8 -- GND

# Seven dots on four pins, about 1.4 mA each.
D1, D2, D3, D4, D5, D6, D7 = led red
R11, R12, R13, R14, R15, R16, R17 = 1k pkg=0402
U1.IOB_6a -- middle -- R11 -- D1 -- GND
U1.IOB_9b -- falling -- R12 -- D2 -- GND
falling -- R13 -- D3 -- GND
U1.IOB_8a -- rising -- R14 -- D4 -- GND
rising -- R15 -- D5 -- GND
U1.IOB_13b -- sides -- R16 -- D6 -- GND
sides -- R17 -- D7 -- GND

SW1 = button
U1.IOT_48b -- key -- SW1 -- GND

fpga U1 {
    source "gateware/dice.v"
    top dice
    clock clk = CLK12 12MHz
    port key_n = key pull up
    port middle = middle
    port falling = falling
    port rising = rising
    port sides = sides
}

test "it starts with a six" {
    run 10ms
    level middle = low
    level falling = high
    level rising = high
    level sides = high
    current D6 = 1.4mA +- 30%
}

test "it rolls to a stop" {
    run 10ms
    press SW1 bounce 3ms
    run 60ms
    count middle rising > 100
    release SW1 bounce 3ms
    console U1 contains "rolled" within 300ms
    running U1
    repeat 5
}

test "a short click of noise does not roll it" {
    run 5ms
    press SW1
    run 2ms
    release SW1
    run 20ms
    level sides = high for 10ms
}

board "dice" {
    size 60, 50 corner 3
    holes m3
    layers auto
    plane GND
    rules {
        clearance   0.15mm
        track_width 0.2mm
        via         0.5mm 0.25mm
    }

    # Power, along the left edge.
    place J1 at 4.4, 14 rotated 90
    place C1 at 10, 12 rotated 90
    place U2 at 14, 12
    place C2 at 18.5, 12 rotated 90
    place U3 at 14, 20
    place C3 at 18.5, 20 rotated 90

    # The FPGA with its clock and its flash.
    place U1 at 26, 26
    via GND at 26, 26
    via GND at 24.5, 24.5
    via GND at 27.5, 24.5
    via GND at 24.5, 27.5
    via GND at 27.5, 27.5
    place C4 at 20.4, 24 rotated 90
    place C5 at 31.6, 24 rotated 90
    place C6 at 20.4, 28 rotated 90
    place C7 at 26, 32.4
    place C8 at 31.6, 28 rotated 90
    place Y1 at 27, 16
    place C9 at 23.4, 16 rotated 90
    place U4 at 13, 32
    place C10 at 6.4, 28 rotated 90
    place R1 at 18, 38
    place R2 at 6.4, 32 rotated 90
    place R3 at 13, 37.4
    place R4 at 22, 38
    place R5 at 26, 38
    place J2 at 26, 45 rotated 90
    place SW1 at 47, 36
    place R6 at 34, 20
    place C12 at 34, 22
    place C11 at 36, 27 rotated 90

    # The dots of the dice, 7 mm apart.
    place D2 at 40, 10
    place D6 at 40, 17
    place D4 at 40, 24
    place D1 at 47, 17
    place D5 at 54, 10
    place D7 at 54, 17
    place D3 at 54, 24
    place R12 at 40, 12.5
    place R16 at 40, 19.5
    place R14 at 40, 26.5
    place R11 at 47, 19.5
    place R15 at 54, 12.5
    place R17 at 54, 19.5
    place R13 at 54, 26.5

    route V5, v3, v12 0.4mm
    route all 0.2mm
}

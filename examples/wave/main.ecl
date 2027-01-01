# A wave generator: a Raspberry Pi Pico takes commands, such as "sine 1000", and
# an iCE40 FPGA makes the wave, on a ladder of resistors. The tests run both, the
# real firmware and the real Verilog, and look at the voltage at the output.
# It needs KiCad's libraries, and Verilator for the design. It is an example, and
# has not been built.

part pico {
    left   1 GPIO0, 2 GPIO1, 3 GND, 4 GPIO2, 5 GPIO3, 6 GPIO4, 7 GPIO5, 8 GND, 9 GPIO6, 10 GPIO7,
        11 GPIO8, 12 GPIO9, 13 GND, 14 GPIO10, 15 GPIO11, 16 GPIO12, 17 GPIO13, 18 GND, 19 GPIO14, 20 GPIO15
    right  40 VBUS, 39 VSYS, 38 GND, 37 "3V3_EN", 36 "3V3", 35 ADC_VREF, 34 GPIO28, 33 AGND, 32 GPIO27, 31 GPIO26,
        30 RUN, 29 GPIO22, 28 GND, 27 GPIO21, 26 GPIO20, 25 GPIO19, 24 GPIO18, 23 GND, 22 GPIO17, 21 GPIO16
    footprint "Module:RaspberryPi_Pico_Common_THT"
}

# The Pico feeds the rest: 5 V from its USB, and 3.3 V. The inside of the FPGA
# has 1.2 V.
V5 = 5V
V3 = 3.3V
U1 = pico
firmware U1 "firmware/wave.elf"
U1.VBUS -- V5
U1.3V3 -- V3
U1.GND -- GND
U3 = "Regulator_Linear:AP2112K-1.2"
C1, C2 = 1uF
V3 -- (U3.VIN, U3.EN)
V3 -- C1 -- GND
U3.VOUT -- v12 -- C2 -- GND
U3.GND -- GND

U2 = "FPGA_Lattice:ICE40UP5K-SG48ITR"
U2.VCC -- v12
(U2.VCCIO_0, U2.VCCIO_2, U2.SPI_VCCIO1, U2.VPP_2V5) -- V3
U2.GND -- GND
C3, C4 = 100nF pkg=0402
C5, C6, C7 = 100nF pkg=0402
v12 -- (C3, C4) -- GND
V3 -- (C5, C6, C7) -- GND

# The supply of the PLL goes through a filter, used or not.
R1 = 100 pkg=0402
C8 = 10uF
C9 = 100nF pkg=0402
v12 -- R1 -- vpll -- U2.VCCPLL
vpll -- (C8, C9) -- GND

# The clock.
Y1 = "Oscillator:ASE-xxxMHz"
C10 = 100nF pkg=0402
V3 -- (Y1.Vdd, Y1.EN)
V3 -- C10 -- GND
Y1.GND -- GND
Y1.OUT -- CLK12 -- U2.IOT_46b_G0

# The FPGA forgets its design without power, and loads it from this flash.
# J2 is for the programmer, which holds the FPGA in reset meanwhile.
U4 = "Memory_Flash:W25Q32JVSS"
C11 = 100nF pkg=0402
V3 -- U4.VCC
V3 -- C11 -- GND
U4.GND -- GND
R2, R3, R4, R5, R6 = 10k pkg=0402
U2.IOB_35b_SPI_SS -- flash_cs -- U4.1
U2.IOB_34a_SPI_SCK -- flash_clk -- U4.6
U2.IOB_32a_SPI_SO -- flash_in -- U4.5
U2.IOB_33b_SPI_SI -- flash_out -- U4.2
V3 -- R2 -- flash_cs
V3 -- R3 -- U4.3
V3 -- R4 -- U4.7
V3 -- R5 -- creset -- U2.CRESET
V3 -- R6 -- cdone -- U2.CDONE
J2 = connector 8
J2.1 -- V3
J2.2 -- flash_cs
J2.3 -- flash_clk
J2.4 -- flash_in
J2.5 -- flash_out
J2.6 -- creset
J2.7 -- cdone
J2.8 -- GND

# The Pico asks, the FPGA answers. R7 keeps the edges of the answer soft.
U1.GPIO6 -- sck -- U2.IOT_41a
U1.GPIO5 -- cs -- U2.IOT_38b
U1.GPIO7 -- mosi -- U2.IOT_39a
R7 = 33 pkg=0402
U2.IOT_36b -- R7 -- miso -- U1.GPIO4

# The next shape.
SW1 = button
U1.GPIO14 -- key -- SW1 -- GND

# Lit while there is a wave.
R8 = 1k pkg=0402
D1 = led green
U2.IOT_48b -- on -- R8 -- D1 -- GND

# Eight pins and a ladder of resistors: each pin counts twice as much as the one
# before it.
R10, R11, R12, R13, R14, R15, R16, R17, R18 = 20k tolerance=0.1% pkg=0402
R21, R22, R23, R24, R25, R26, R27 = 10k tolerance=0.1% pkg=0402
GND -- R18 -- s0 -- R21 -- s1 -- R22 -- s2 -- R23 -- s3 -- R24 -- s4 -- R25 -- s5 -- R26 -- s6 -- R27 -- ladder
U2.IOB_22a -- d0 -- R10 -- s0
U2.IOB_20a -- d1 -- R11 -- s1
U2.IOB_18a -- d2 -- R12 -- s2
U2.IOB_16a -- d3 -- R13 -- s3
U2.IOB_13b -- d4 -- R14 -- s4
U2.IOB_8a -- d5 -- R15 -- s5
U2.IOB_9b -- d6 -- R16 -- s6
U2.IOB_6a -- d7 -- R17 -- ladder

# With the 10k of the ladder a filter at 16 kHz, which takes the steps away.
# The amplifier then drives the output, 0 to 3.3 V behind 50 ohm.
part mcp6001 {
    left   3 INP, 4 INN
    right  1 OUT
    top    5 VDD
    bottom 2 VSS
    footprint "Package_TO_SOT_SMD:SOT-23-5"
    model "models/mcp6001.lib"
}
U5 = mcp6001
C12 = 1nF pkg=0402
C13 = 100nF pkg=0402
R9 = 49.9 pkg=0603
ladder -- C12 -- GND
ladder -- U5.INP
U5.OUT -- (U5.INN, R9.1)
V5 -- U5.VDD
V5 -- C13 -- GND
U5.VSS -- GND
J1 = "Connector:Conn_Coaxial" pkg="Connector_Coaxial:SMA_Amphenol_901-144_Vertical"
R9.2 -- wave -- J1.1
J1.2 -- GND

fpga U2 {
    source "gateware/wave.v"
    top wave
    clock clk = CLK12 12MHz
    port sck = sck
    port cs_n = cs
    port mosi = mosi
    port miso = U2.IOT_36b
    port "dac[0]" = d0
    port "dac[1]" = d1
    port "dac[2]" = d2
    port "dac[3]" = d3
    port "dac[4]" = d4
    port "dac[5]" = d5
    port "dac[6]" = d6
    port "dac[7]" = d7
    port on = on
}

test "a command makes a sine" {
    when console U1 contains "ready" { send U1 "sine 1000" }
    console U1 contains "sine, 1000 Hz" within 50ms
    bus U1 contains "01 05 1e b8"             # the shape, and 1000 Hz as steps of a 24-bit counter
    run 2ms
    run 10ms
    frequency wave = 1kHz +- 1%
    level wave = high within 1ms
    level wave = low within 1ms
    voltage wave > -0.05V for 3ms
    voltage wave < 3.35V for 3ms
    level on = high
    running U1
    running U2
}

test "the button goes to the next shape" {
    console U1 contains "ready" within 50ms
    voltage wave = 0V +- 50mV
    press SW1 bounce 3ms
    console U1 contains "sine, 1000 Hz" within 20ms
    release SW1 bounce 3ms
    run 20ms
    press SW1 bounce 3ms
    console U1 contains "triangle, 1000 Hz" within 20ms
    release SW1 bounce 3ms
    run 20ms
    send U1 "square 500"
    console U1 contains "square, 500 Hz" within 20ms
    run 2ms
    run 10ms
    frequency wave = 500Hz +- 1%
    duty wave = 50% +- 2%
}

test "a broken wire is told" {
    open R7
    console U1 contains "ready" within 50ms
    send U1 "sine 1000"
    console U1 contains "no answer from the FPGA" within 50ms
}

board "wave" {
    size 116, 62 corner 3
    holes m3
    layers auto
    plane GND
    rules {
        clearance   0.15mm
        track_width 0.2mm
        via         0.5mm 0.25mm
    }

    # The output, along the top left.
    place J1 at 10, 18
    place R9 at 19, 18
    place U5 at 26, 18 rotated 180
    place C13 at 26, 14
    place C12 at 31.5, 18 rotated 90

    # The ladder, from the pin that counts most down to the one that counts least.
    place R17 at 41, 18
    place R16 at 41, 21
    place R15 at 41, 24
    place R14 at 41, 27
    place R13 at 41, 30
    place R12 at 41, 33
    place R11 at 41, 36
    place R10 at 41, 39
    place R27 at 37, 19.5 rotated 90
    place R26 at 37, 22.5 rotated 90
    place R25 at 37, 25.5 rotated 90
    place R24 at 37, 28.5 rotated 90
    place R23 at 37, 31.5 rotated 90
    place R22 at 37, 34.5 rotated 90
    place R21 at 37, 37.5 rotated 90
    place R18 at 37, 40.5 rotated 90

    # The FPGA with its clock and its flash.
    place U2 at 56, 28
    via GND at 56, 28
    via GND at 54.5, 26.5
    via GND at 57.5, 26.5
    via GND at 54.5, 29.5
    via GND at 57.5, 29.5
    place C3 at 50.4, 26 rotated 90
    place C4 at 61.6, 26 rotated 90
    place C5 at 50.4, 30 rotated 90
    place C6 at 57.5, 34.4
    place C7 at 61.6, 31.5 rotated 90
    place Y1 at 57, 18
    place C10 at 53.4, 18 rotated 90
    place U4 at 54, 42
    place C11 at 60, 40 rotated 90
    place R2 at 47.6, 40 rotated 90
    place R3 at 47.6, 44 rotated 90
    place R4 at 60, 44 rotated 90
    place R5 at 65, 40
    place R6 at 65, 42
    place J2 at 47, 54 rotated 90
    place R1 at 64, 21
    place C9 at 64, 23
    place C8 at 68, 23 rotated 90

    # 1.2 V for it.
    place U3 at 65, 11
    place C1 at 69.5, 11 rotated 90
    place C2 at 60.5, 11 rotated 90

    # The Pico, with its USB at the top edge.
    place U1 at 84, 6
    place R7 at 66, 32
    place R8 at 69, 17
    place D1 at 74, 17
    place SW1 at 73, 50

    route V5, V3, v12 0.4mm
    route all 0.2mm
}

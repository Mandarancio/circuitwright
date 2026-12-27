# The board. The barrier runs down its middle, at x = 50: only U4, U5 and U6
# cross it. Each side has a ground plane of its own, which stops 2.7 mm before
# the middle, so the copper of the two stays over 5 mm apart.

board "daq" {
    size 100, 62 corner 3
    holes m3
    layers auto     # two are enough
    plane GND within 0, 0 to 47.3, 62
    plane GNDA within 52.7, 0 to 100, 62
    rules {
        clearance   0.15mm
        track_width 0.2mm
        via         0.5mm 0.25mm
    }

    # USB and 3.3 V
    place J1 at 24, 3 rotated 180
    place R1 at 18, 11 rotated 90
    place R2 at 30, 11 rotated 90
    place U1 at 24, 14 rotated 90
    place R3 at 23.6, 19.5 rotated 90
    place R4 at 24.8, 19.5 rotated 90
    place F1 at 36, 6
    place U2 at 36, 14
    place C1 at 32, 14 rotated 90
    place C2 at 40, 14 rotated 90

    # RP2354A
    place U3 at 24, 30
    place C17 at 26, 23.6 rotated 90
    place L1 at 28.8, 23
    place C19 at 32, 23 rotated 90
    place R5 at 30.6, 25.2
    place C18 at 33.4, 25.2
    place C16 at 22.4, 23.6 rotated 90
    place C15 at 30.6, 27
    place C21 at 30.6, 28.6
    place C14 at 30.6, 30.2
    place C10 at 17.8, 26.2
    place C20 at 17.8, 28.8
    place C11 at 17.8, 31.4
    place C12 at 20.6, 37 rotated 90
    place C13 at 27.4, 37 rotated 90
    place Y1 at 23.6, 42
    place R6 at 25, 38.4 rotated 90
    place C22 at 20.2, 42 rotated 90
    place C23 at 27, 42 rotated 90
    place R7 at 20, 22.6 rotated 90
    place SW1 at 13, 18
    place SW2 at 32, 41
    place R8 at 32, 37.6
    place J3 at 13, 47 rotated 90
    place R9 at 17.4, 40 rotated 90
    place D1 at 13, 42

    # PMOD, at the left edge
    place J2 at 5, 24
    place RN1 at 11.4, 28
    place RN2 at 11.4, 34
    place C24 at 11, 23

    # The barrier
    place U4 at 50, 21
    place U5 at 50, 36
    place U6 at 41.1, 51 rotated 90
    place C30 at 42.4, 16 rotated 90
    place C31 at 42.4, 31 rotated 90
    place C32 at 57.4, 16 rotated 90
    place C33 at 57.4, 31 rotated 90
    place C34 at 36, 47 rotated 90

    # Analog supplies
    place C35 at 57, 43.4
    place C36 at 65.4, 55
    place FB1 at 62.4, 43.4
    place FB2 at 70.4, 55
    place C37 at 67.4, 44.4
    place C38 at 75.4, 55
    place U7 at 66, 50
    place C39 at 71.6, 50

    # Inputs
    place U8 at 67, 20 rotated 180
    place C40 at 72.5, 20.5
    place C41 at 61.4, 20 rotated 90
    place C42 at 59, 26
    place C43 at 73.5, 23
    place C44 at 73.5, 25.5
    place C45 at 74, 28.5
    place IN1.R1 at 79, 14
    place IN1.C1 at 75.6, 14 rotated 90
    place IN1.D1 at 85, 14
    place J4 at 97, 14 rotated 0
    place IN2.R1 at 79, 23
    place IN2.C1 at 77, 19 rotated 90
    place IN2.D1 at 85, 23
    place J5 at 97, 23 rotated 0

    # Outputs
    place U9 at 65, 36 rotated 180
    place C46 at 70.4, 32.6
    place C47 at 70.4, 40
    place C48 at 65, 31
    place OUT.U1 at 79, 39
    place OUT.C1 at 84, 36 rotated 90
    place OUT.C2 at 75, 44
    place OUT.R1 at 79, 34.4
    place OUT.R2 at 73.4, 34.4
    place OUT.R3 at 73.4, 36.2
    place OUT.R4 at 83.8, 32.4
    place OUT.D1 at 87.3, 35 rotated 90
    place J6 at 97, 36 rotated 0
    place OUT.R5 at 85, 40.4
    place OUT.R6 at 79, 43.6
    place OUT.R7 at 79, 45.4
    place OUT.R8 at 83.8, 46
    place OUT.D2 at 87.3, 45 rotated 90
    place J7 at 97, 46 rotated 0

    route VBUS, v5 0.6mm
    route usb_p, usb_n, mcu_dp, mcu_dm 0.2mm
    route v3, a5, a15p, a15n, raw_p, raw_n 0.3mm
    route v1v1 0.3mm
    route all 0.15mm
}

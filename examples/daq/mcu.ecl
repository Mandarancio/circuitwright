# The RP2354A, whose flash is inside, with a PMOD connector.
# The values are those of Raspberry Pi's "Hardware design with RP2350".

import pmod_host from "lib/parts.ecl"

U3 = "MCU_RaspberryPi:RP2354A"   # allow: power_pin_not_driven  VREG_AVDD is fed through R5

v3 -- (U3.IOVDD, U3.QSPI_IOVDD, U3.USB_OTP_VDD, U3.ADC_AVDD, U3.VREG_VIN)
(U3.GND, U3.VREG_PGND) -- GND
C10, C11, C12, C13, C14, C15, C16 = 100nF pkg=0402
v3 -- (C10, C11, C12, C13, C14, C15, C16) -- GND

# The core's 1.1 V, from the regulator in the chip. L1 has a polarity: its dot
# is on the side that the hardware guide shows.
L1 = 3.3uH pkg="Inductor_SMD:L_Abracon_AOTA-B201610S"
R5 = 33 pkg=0402
C17, C18, C19 = 4.7uF pkg=0402
C20, C21 = 100nF pkg=0402
v3 -- C17 -- GND
v3 -- R5 -- vreg_a -- C18 -- GND
vreg_a -- U3.VREG_AVDD
U3.VREG_LX -- L1 -- v1v1
v1v1 -- (U3.VREG_FB, U3.DVDD)
v1v1 -- (C19, C20, C21) -- GND

U3.USB_DP -- mcu_dp
U3.USB_DM -- mcu_dm

Y1 = "Device:Crystal_GND24" 12MHz pkg="Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm"
R6 = 1k pkg=0402
C22, C23 = 15pF pkg=0402
U3.XIN -- xin -- Y1.1
U3.XOUT -- R6 -- xout -- Y1.3
xin -- C22 -- GND
xout -- C23 -- GND
(Y1.2, Y1.4) -- GND

# BOOT held while RUN is pressed starts the USB loader.
SW1, SW2 = "Switch:SW_Push" pkg="Button_Switch_SMD:SW_SPST_B3U-1000P"
R7 = 1k pkg=0402
R8 = 10k pkg=0402
U3.QSPI_SS -- R7 -- SW1.1
SW1.2 -- GND
v3 -- R8 -- run -- U3.RUN
run -- SW2.1
SW2.2 -- GND

J3 = connector 3
J3.1 -- U3.SWCLK
J3.2 -- GND
J3.3 -- U3.SWDIO

D1 = led green pkg=0603
R9 = 1k pkg=0402
U3.GPIO15 -- R9 -- D1 -- GND

# PMOD, wired as a type 2A port: SPI1 on the upper row, four more pins on the
# lower one. The resistors guard the pins when a module drives them too.
J2 = pmod_host
RN1, RN2 = resistor_pack 220
U3.GPIO10 -- RN1.8
U3.GPIO8 -- RN1.7
U3.GPIO11 -- RN1.6
U3.GPIO9 -- RN1.5
RN1.1 -- J2.IO4     # clock
RN1.2 -- J2.IO3     # data in
RN1.3 -- J2.IO2     # data out
RN1.4 -- J2.IO1     # chip select
U3.GPIO7 -- RN2.8
U3.GPIO6 -- RN2.7
U3.GPIO5 -- RN2.6
U3.GPIO4 -- RN2.5
RN2.1 -- J2.IO8
RN2.2 -- J2.IO7
RN2.3 -- J2.IO6
RN2.4 -- J2.IO5
C24 = 10uF
v3 -- J2.VCC
v3 -- C24 -- GND
J2.GND -- GND

# SPI0 and two control lines go to the isolators.
U3.GPIO20 -- miso
U3.GPIO21 -- cs_adc
U3.GPIO22 -- sclk
U3.GPIO23 -- mosi
U3.GPIO24 -- cs_dac
U3.GPIO25 -- ldac
U3.GPIO19 -- nreset

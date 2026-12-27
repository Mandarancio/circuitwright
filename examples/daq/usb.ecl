# USB-C: power and data, and the supply of the digital side.

VBUS = 5V

J1 = "Connector:USB_C_Receptacle_USB2.0_16P" pkg="Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal"
F1 = "Device:Polyfuse" 750mA model=FUSE_750MA pkg="Fuse:Fuse_1812_4532Metric"
U1 = "Power_Protection:USBLC6-2SC6"

(J1.A4, J1.A9, J1.B4, J1.B9) -- VBUS
(J1.A1, J1.A12, J1.B1, J1.B12, J1.SH) -- GND

# 5.1k on each CC pin asks a USB-C source for its 5 V.
R1, R2 = 5k1 pkg=0402
J1.CC1 -- R1 -- GND
J1.CC2 -- R2 -- GND

# The plug fits both ways, so each data line has two pins. They pass the
# protection, then the 27 ohm that the RP2354 wants.
R3, R4 = 27 pkg=0402
(J1.A6, J1.B6) -- usb_p -- (U1.1, U1.6)
(J1.A7, J1.B7) -- usb_n -- (U1.3, U1.4)
usb_p -- R3 -- mcu_dp
usb_n -- R4 -- mcu_dm
U1.5 -- VBUS
U1.2 -- GND

# After the fuse: 5 V for the converter of the analog side, and 3.3 V.
U2 = "Regulator_Linear:AP2112K-3.3" model=AP2112K_33
C1, C2 = 10uF
VBUS -- F1.1
F1.2 -- v5 -- (U2.VIN, U2.EN)
v5 -- C1 -- GND
U2.VOUT -- v3 -- C2 -- GND
U2.GND -- GND

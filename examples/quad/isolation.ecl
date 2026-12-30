# The barrier. Only these three parts touch both grounds.

# When the USB side has no power, the outputs of the ..ED types are high: no
# converter is selected and none is in reset.
U4 = "Isolator:Si8640ED-B-IS"
U5 = "Isolator:Si8641ED-B-IS"
C30, C31, C32, C33 = 100nF pkg=0603

v3 -- (U4.VDD1, U5.VDD1, U5.EN1)
(U4.GND1, U5.GND1) -- GND
v3 -- (C30, C31) -- GND
a5 -- (U4.VDD2, U5.VDD2, U4.EN2, U5.EN2)
(U4.GND2, U5.GND2) -- GNDA
a5 -- (C32, C33) -- GNDA

cs_dac -- U4.A1
mosi -- U4.A2
sclk -- U4.A3
cs_adc -- U4.A4
U4.B1 -- a_cs_dac
U4.B2 -- a_mosi
U4.B3 -- a_sclk
U4.B4 -- a_cs_adc

ldac -- U5.A1
nreset -- U5.A2
GND -- U5.A3            # not used
miso -- U5.A4           # this one comes back
U5.B1 -- a_ldac
U5.B2 -- a_nreset
a_miso -- U5.B4

# ±15 V from the 5 V of USB, 2 W and 1.6 kV. Its remote pin stays open: on.
# Pins with a + or - in their name go by number: 2 +Vin, 1 -Vin, 6 +Vout,
# 7 Com, 8 -Vout.
U6 = "Converter_DCDC_Isolated:TEC2-1223WI" model=TEC2_1223WI   # allow: unconnected
C34 = 10uF pkg=1206
C35, C36 = 4.7uF pkg=1206
v5 -- U6.2
v5 -- C34 -- GND
U6.1 -- GND
U6.7 -- GNDA
U6.6 -- raw_p -- C35 -- GNDA
U6.8 -- raw_n -- C36 -- GNDA

# Beads and more capacitors against the converter's ripple.
FB1, FB2 = "Device:FerriteBead" 600 model=BEAD_600R pkg="Inductor_SMD:L_0805_2012Metric"
C37, C38 = 4.7uF pkg=1206
raw_p -- FB1.1
FB1.2 -- a15p -- C37 -- GNDA
raw_n -- FB2.1
FB2.2 -- a15n -- C38 -- GNDA

# 5 V for the converters and the isolators, some 25 mA: 0.25 W in U7.
U7 = "Regulator_Linear:L78L05_SOT89" model=L78L05
C39 = 10uF
a15p -- U7.IN
U7.GND -- GNDA
U7.OUT -- a5 -- C39 -- GNDA

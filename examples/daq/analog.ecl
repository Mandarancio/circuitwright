# Two inputs and two outputs of ±10 V.

import "lib/frontend.ecl" as frontend

# ---- Inputs: ADS8684, range ±10.24 V by its own reference.
# It needs no ±15 V: 1 Mohm at each input, up to ±20 V without harm.
U8 = "Analog_ADC:ADS8684"
a5 -- (U8.AVDD, U8.DVDD)
(U8.AGND, U8.DGND, U8.REFGND, U8.AUX_GND, U8.AUX_IN) -- GNDA
C40, C41 = 1uF pkg=0603
C42, C43 = 10uF
a5 -- (C40, C41, C42) -- GNDA
U8.REFSEL -- GNDA                      # low: the reference inside
U8.DAISY -- GNDA                       # a single device
C44 = 1uF pkg=0603
C45 = 22uF pkg=1210
U8.REFIO -- C43 -- GNDA
U8.REFCAP -- (C44, C45) -- GNDA

U8.SDI -- a_mosi
U8.SCLK -- a_sclk
U8.CS -- a_cs_adc
U8.SDO -- a_miso
U8.2 -- a_nreset                       # RST/PD

J4, J5 = "Connector:Screw_Terminal_01x02" pkg="TerminalBlock_Phoenix:TerminalBlock_Phoenix_PT-1,5-2-3.5-H_1x02_P3.50mm_Horizontal"
IN1 = frontend.input_filter { in = J4.1, out = U8.AIN_0P, gnd = GNDA }
IN2 = frontend.input_filter { in = J5.1, out = U8.AIN_1P, gnd = GNDA }
(J4.2, J5.2, U8.AIN_0GND, U8.AIN_1GND) -- GNDA
(U8.AIN_2P, U8.AIN_2GND, U8.AIN_3P, U8.AIN_3GND) -- GNDA

# ---- Outputs: AD5689R, 0 to 2.5 V, then an amplifier.
U9 = "Analog_DAC:AD5689RxRUZ" model=AD5689R_RESET
a5 -- (U9.VDD, U9.VLOGIC)
U9.GND -- GNDA
U9.GAIN -- GNDA                        # low: 0 V to the reference
U9.RSTSEL -- a5                        # high: starts in the middle, at 0 V
C46, C47 = 100nF pkg=0603
C48 = 10uF
a5 -- (C46, C48) -- GNDA
U9.VREF -- vref -- C47 -- GNDA

U9.SDIN -- a_mosi
U9.SCLK -- a_sclk
U9.SYNC -- a_cs_dac
U9.LDAC -- a_ldac
U9.RESET -- a_nreset

J6, J7 = "Connector:Screw_Terminal_01x02" pkg="TerminalBlock_Phoenix:TerminalBlock_Phoenix_PT-1,5-2-3.5-H_1x02_P3.50mm_Horizontal"
OUT = frontend.bipolar_output {
    a = U9.VOUTA, b = U9.VOUTB, ref = vref
    vp = a15p, vn = a15n, gnd = GNDA
    out_a = J6.1, out_b = J7.1
}
(J6.2, J7.2) -- GNDA

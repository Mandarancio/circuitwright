# A USB instrument: four inputs and two outputs of ±10 V, 16 bits each, whose
# analog side is isolated from the computer.
#
#   USB-C ── RP2354A ──┬── SPI ──║ isolators ║──┬── ADC ── 4 inputs
#                      └── PMOD  ║           ║  └── DAC ── 2 outputs
#              5 V ──────────────║ converter ║── ±15 V, 5 V
#
# GND is the ground of the USB side and GNDA that of the analog side. Nothing
# but U4, U5 and U6 joins the two.

import "usb.ecl"        # connector, protection, 3.3 V
import "mcu.ecl"        # RP2354A, PMOD, debugging
import "isolation.ecl"  # the barrier, and the analog supplies
import "analog.ecl"     # ADC and DAC with their connectors
import "board.ecl"      # where everything is
import "bench.ecl"      # simulation and tests
import "lib/power.lib"  # simple models of the supplies, for those

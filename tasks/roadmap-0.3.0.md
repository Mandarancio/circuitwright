# Roadmap 0.3.0

Goes on from `roadmap-0.2.0.md`, with what was left out there so that 0.2.0 gets out. R16 and R17 of that are still open and
come first in a release.

## R19: FPGA designs run

- [x] Verilog and SystemVerilog by Verilator, in a process of their own
- [x] Ports on the nets, both ways and with pulls; clocks by themselves or from another chip
- [x] In timed tests and live, with `$display` on the console; a change to a source is loaded anew
- [x] An FPGA and a microcontroller on the same nets
- [x] Designs that could change the computer are refused
- [ ] An example with an iCE40, its source and its tests
- [ ] VHDL, by GHDL
- [ ] Models of the makers' primitives: `SB_PLL40_CORE`, `SB_RGBA_DRV`, `SB_IO`
- [ ] More than 64 ports

## R20: does it meet its timing

- [ ] nextpnr for the iCE40 and the ECP5, from the block `fpga` and our file of pins
- [ ] The rule `fpga-timing`: the clock reached against the clock asked for; "no timing check for this FPGA" for others
- [ ] The rules `fpga-clock` and `fpga-bank`

## R21: tools

- [x] All other programs in one list, with their places in the settings
- [x] Guides for simulation, KiCad, firmware, FPGA designs and data sheets
- [x] Firmware is built from the Live view and by `program build`
- [x] `tools` on the command line and for assistants
- [ ] A guide to the assistant's model, like the others

## R22: AVR

- [ ] simavr as a process of its own, for its licence is GPL 3.0
- [ ] A chip is offered only when it passes the fixed programs: blink, button, UART echo, I2C read, SPI read, ADC read

## R23: STM32

- [ ] Renode as a process of its own, by its socket
- [ ] The same fixed programs

## R24: the 3D view

- [ ] Lights glow there while the design runs live
- [ ] A click presses a button

# Examples

[`examples/blinker`](../examples/blinker) is a 555 timer that blinks an LED, with a
simulation. It works without KiCad.

[`examples/sensor`](../examples/sensor) shows a design split over several files.

[`examples/button`](../examples/button) has a button with a filter and a transistor with
a load, and [tests over time](simulation.md#tests-over-time) that press the one and change the other.

[`examples/lamp`](../examples/lamp) is a lamp and a button on a Raspberry Pi Pico, with [the
program](firmware.md) that dims it. Run it live, or let its tests press the button.

[`examples/thermostat`](../examples/thermostat) reads a temperature sensor over I2C and switches a heater. The
sensor is [a model](models.md): move its slider in the Live view, or let the tests make it cold.

[`examples/dice`](../examples/dice) is an electronic dice with an iCE40 FPGA, its flash and its clock. Hold the button
in the Live view and let go: [the Verilog of the FPGA](firmware.md#fpgas) runs, and the seven lights roll to a stop. It needs
KiCad's libraries and Verilator, and has not been built.

[`examples/wave`](../examples/wave) is a wave generator with a microcontroller and an FPGA. Write `sine 1000` in the
console of the Live view: [the program](firmware.md) of a Raspberry Pi Pico tells an iCE40 over SPI, which makes the wave on
a ladder of resistors, and the tests measure it behind a filter and an amplifier. Both sources are there. It needs KiCad's libraries and
Verilator, and has not been built.

[`examples/daq`](../examples/daq) is a whole instrument: an RP2354A on USB-C with a
PMOD connector, and two inputs and two outputs of ±10 V at 16 bits behind an
isolation barrier. It needs KiCad's libraries, and routing its 90 parts takes
some seconds the first time. It is an example, and has not been built.

[`examples/quad`](../examples/quad) is the same with four inputs, the large board
of the video. The input is laid out once, in `lib/frontend.ecl`, and placed four times,
and the USB pairs are 90 ohm on a maker's stackup. It has not been built either.

![The board of the daq example, and its 3D view](images/daq.png)

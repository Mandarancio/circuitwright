# Tutorial: an FPGA design on the board

A button that switches a lamp, by an iCE40 and a little Verilog, from an empty project to a passing test and the file of pins for your
build. It takes about twenty minutes, and nothing has to be on your desk.

## 1. The tools

**File > Set up tools…**, then **FPGA designs**. The guide shows what is missing and the commands that install it: Verilator, make
and a C++ compiler. **Install** runs them, and **Try it** at the end runs a small design. Do the same for **Simulation**, **KiCad**, whose
libraries have the chip, and **FPGA timing** if you want step 6.

## 2. The circuit

**File > Open or create a project… > New project**, "Electronics only". Replace what is in `main.ecl`:

```ecl
V3 = 3.3V
V1 = 1.2V

U1 = "FPGA_Lattice:ICE40UP5K-SG48ITR"   # allow: unconnected
V3 -- (U1.VCCIO_0, U1.VCCIO_2, U1.SPI_VCCIO1, U1.VPP_2V5)
V1 -- (U1.VCC, U1.VCCPLL)
U1.GND -- GND
C1, C2, C3 = 100nF
V3 -- (C1, C2) -- GND
V1 -- C3 -- GND

# 12 MHz, on a pin that is made for clocks.
part oscillator { left 1 EN, 2 GND
                  right 3 OUT, 4 VDD }
Y1 = oscillator
V3 -- (Y1.VDD, Y1.EN)
Y1.GND -- GND
Y1.OUT -- clk -- U1.IOT_46b_G0

# The lamp, with about 2 mA.
R1 = 680
D1 = led
U1.IOB_0a -- lamp -- R1 -- D1.A
D1.K -- GND

# The key, which pulls to ground.
R2 = 10k
SW1 = button
V3 -- R2 -- key -- SW1 -- GND
key -- U1.IOB_2a
```

A board to be made needs more, such as the reset of the FPGA and its flash. The comment behind `U1` silences the warning that
says so. Leave it out to see it.

## 3. A design for the chip

Open the **Live** view. It has found the iCE40 and offers **Add a design**. Press it. The project now has a file `gateware/top.v` and this in
the code, with a port for each named net:

```text
fpga U1 {
    source "gateware/top.v"
    top top
    port clk = clk
    port key = key
    port lamp = lamp
}
```

The oscillator is not simulated, so say what comes from it. Replace the line of `clk`:

```text
    clock clk = clk 12MHz
```

## 4. First the test

Add it at the end of `main.ecl`:

```ecl
test "each press switches the lamp" {
    level lamp = low
    press SW1 bounce 3ms
    level lamp = high within 20ms
    console U1 contains "lamp 1"
    current D1 = 2mA +- 40%
    release SW1 bounce 3ms
    run 20ms
    press SW1 bounce 3ms
    level lamp = low within 20ms
    repeat 5
}
```

A real button bounces: it opens and closes some times before it stays. `bounce 3ms` does that, in another way each time.

## 5. The design

Write this in `gateware/top.v`:

```verilog
module top(
    input wire clk,
    input wire key,
    output reg lamp
);
    // The key is of no clock: two registers bring it to ours.
    reg [1:0] seen = 0;
    reg down = 0;
    reg [15:0] other = 0;
    initial lamp = 0;

    always @(posedge clk) begin
        seen <= {seen[0], !key};
        // It counts once it has been the other way for 5 ms.
        if (seen[1] == down) begin
            other <= 0;
        end else if (other == 60000) begin
            other <= 0;
            down <= seen[1];
            if (seen[1]) begin
                lamp <= !lamp;
                $display("lamp %0d", !lamp);
            end
        end else begin
            other <= other + 1;
        end
    end
endmodule
```

Press **Run**: the **Tests** view says that all checks pass. Open **plot** beside one to see the bounces on `key`, and `lamp` that
follows once. With `other == 60` in place of 60000 some bounces count as presses, and the test fails.

`Shift+F5` runs the design live: press `SW1` in the schematic, and `D1` lights up. Save the file, and the new design is loaded.

## 6. To the chip

**Timing** in the Live view says whether the design is fast enough for its 12 MHz, here with much to spare.

**Build** writes `build/U1.pcf`, which has the pin of each port. It is what your own build needs beside the source:

```sh
yosys -p "synth_ice40 -device u -top top -json top.json" gateware/top.v
nextpnr-ice40 --up5k --package sg48 --pcf build/U1.pcf --json top.json --asc top.asc
icepack top.asc top.bin
```

Move a net to another pin in the code, and the file follows.

## Next

- [FPGAs](firmware.md#fpgas) has the rest: VHDL, the cells of the iCE40, a microcontroller beside the FPGA.
- The example `wave` has both on one board, and `dice` a design with its board.

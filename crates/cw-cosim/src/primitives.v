// What the cells of Lattice's iCE40 do, as far as a board sees it, for designs
// that name them. Our own models, after the maker's documents: FPGA-TN-02052
// (PLL), FPGA-TN-02008 (oscillators), FPGA-TN-1288 (LED driver) and the
// "iCE Technology Library". Verilator takes a module from here only when the
// design has none of that name.
`timescale 1ps/1ps
`default_nettype none
// What a pin that is left open has. An old Verilator has no such values: there
// the pins that need one are taken as on.
`ifdef CW_OLD
`define OPEN
`else
`define OPEN = 1'b1
`endif

// The heart of all PLLs: it takes the length of a period from all those since
// it began, so that its edges stay with those of its reference.
module cw_pll #(
    parameter real FACTOR = 1.0,
    // How much later than the reference, and how long it is high, in parts of
    // a period of its own.
    parameter real PHASE = 0.0,
    parameter real DUTY = 0.5,
    // The longest it may take to lock, in picoseconds: 50 us.
    parameter real LOCK = 50.0e6
) (
    input wire ref_clk, input wire run, input wire bypass,
    output wire clk, output wire half, output reg lock
);
    reg fast = 0, slow = 0;
    real first = 0.0, last = 0.0, period = 0.0, count = 0.0, edges = 0.0, began = 0.0, next = 0.0;
    reg seen = 0;
    initial lock = 0;

    always @(posedge ref_clk) begin
        if (!run || !seen || (period > 0.0 && $realtime - last > 3.0 * period)) begin
            seen = run;
            first = $realtime;
            began = $realtime;
            count = 0.0;
            edges = 0.0;
            period = 0.0;
            lock = 0;
        end else begin
            count = count + 1.0;
            period = ($realtime - first) / count;
            if (!lock && $realtime - began >= LOCK) lock = 1;
        end
        last = $realtime;
    end

    always @(negedge run) begin
        lock = 0;
        seen = 0;
    end

    always begin
        wait (lock && run);
        // The rising edge that comes next, counted in halves of a period from
        // the first of the reference.
        edges = 2.0 * ($floor(($realtime - first) * FACTOR / period - PHASE) + 1.0);
        while (lock && run && $realtime - last < 3.0 * period) begin
            next = first + ($floor(edges / 2.0) + (fast ? DUTY : 0.0) + PHASE) * period / FACTOR;
            if (next > $realtime) #(next - $realtime);
            fast = ~fast;
            if (fast) slow = ~slow;
            edges = edges + 1.0;
        end
        fast = 0;
        slow = 0;
        lock = 0;
        seen = 0;
    end
    assign clk = bypass ? ref_clk : fast;
    assign half = bypass ? ref_clk : slow;
endmodule

module SB_PLL40_CORE #(
    parameter FEEDBACK_PATH = "SIMPLE",
    parameter DELAY_ADJUSTMENT_MODE_FEEDBACK = "FIXED",
    parameter DELAY_ADJUSTMENT_MODE_RELATIVE = "FIXED",
    parameter SHIFTREG_DIV_MODE = 1'b0,
    parameter FDA_FEEDBACK = 4'b0000,
    parameter FDA_RELATIVE = 4'b0000,
    parameter PLLOUT_SELECT = "GENCLK",
    parameter [3:0] DIVR = 4'b0000,
    parameter [6:0] DIVF = 7'b0000000,
    parameter [2:0] DIVQ = 3'b000,
    parameter [2:0] FILTER_RANGE = 3'b000,
    parameter ENABLE_ICEGATE = 1'b0,
    parameter TEST_MODE = 1'b0,
    parameter EXTERNAL_DIVIDE_FACTOR = 1
) (
    input wire REFERENCECLK,
    output wire PLLOUTCORE, output wire PLLOUTGLOBAL,
    input wire EXTFEEDBACK, input wire [7:0] DYNAMICDELAY,
    output wire LOCK,
    input wire BYPASS, input wire RESETB, input wire LATCHINPUTVALUE,
    output wire SDO, input wire SDI, input wire SCLK
);
    generate
        if (FEEDBACK_PATH != "SIMPLE")
            $error("only FEEDBACK_PATH \"SIMPLE\" of a PLL runs here");
        if (PLLOUT_SELECT != "GENCLK" && PLLOUT_SELECT != "GENCLK_HALF")
            $error("only PLLOUT_SELECT \"GENCLK\" and \"GENCLK_HALF\" of a PLL run here");
    endgenerate
    localparam real FACTOR = (DIVF + 1.0) / ((DIVR + 1.0) * (1 << DIVQ));
    wire clk, half;
    cw_pll #(.FACTOR(FACTOR)) pll (
        .ref_clk(REFERENCECLK), .run(RESETB), .bypass(BYPASS), .clk(clk), .half(half), .lock(LOCK));
    assign PLLOUTCORE = PLLOUT_SELECT == "GENCLK" ? clk : half;
    assign PLLOUTGLOBAL = PLLOUTCORE;
    assign SDO = 1'b0;
endmodule

module SB_PLL40_PAD #(
    parameter FEEDBACK_PATH = "SIMPLE",
    parameter DELAY_ADJUSTMENT_MODE_FEEDBACK = "FIXED",
    parameter DELAY_ADJUSTMENT_MODE_RELATIVE = "FIXED",
    parameter SHIFTREG_DIV_MODE = 1'b0,
    parameter FDA_FEEDBACK = 4'b0000,
    parameter FDA_RELATIVE = 4'b0000,
    parameter PLLOUT_SELECT = "GENCLK",
    parameter [3:0] DIVR = 4'b0000,
    parameter [6:0] DIVF = 7'b0000000,
    parameter [2:0] DIVQ = 3'b000,
    parameter [2:0] FILTER_RANGE = 3'b000,
    parameter ENABLE_ICEGATE = 1'b0,
    parameter TEST_MODE = 1'b0,
    parameter EXTERNAL_DIVIDE_FACTOR = 1
) (
    input wire PACKAGEPIN,
    output wire PLLOUTCORE, output wire PLLOUTGLOBAL,
    input wire EXTFEEDBACK, input wire [7:0] DYNAMICDELAY,
    output wire LOCK,
    input wire BYPASS, input wire RESETB, input wire LATCHINPUTVALUE,
    output wire SDO, input wire SDI, input wire SCLK
);
    SB_PLL40_CORE #(
        .FEEDBACK_PATH(FEEDBACK_PATH), .PLLOUT_SELECT(PLLOUT_SELECT), .DIVR(DIVR), .DIVF(DIVF), .DIVQ(DIVQ)
    ) core (
        .REFERENCECLK(PACKAGEPIN), .PLLOUTCORE(PLLOUTCORE), .PLLOUTGLOBAL(PLLOUTGLOBAL), .EXTFEEDBACK(EXTFEEDBACK),
        .DYNAMICDELAY(DYNAMICDELAY), .LOCK(LOCK), .BYPASS(BYPASS), .RESETB(RESETB), .LATCHINPUTVALUE(LATCHINPUTVALUE),
        .SDO(SDO), .SDI(SDI), .SCLK(SCLK));
endmodule

// 48 MHz, divided by 1, 2, 4 or 8; it begins 100 us after its supply.
module SB_HFOSC #(
    parameter TRIM_EN = "0b0",
    parameter CLKHF_DIV = "0b00"
) (
    input wire CLKHFPU, input wire CLKHFEN, output wire CLKHF,
    input wire TRIM0, input wire TRIM1, input wire TRIM2, input wire TRIM3, input wire TRIM4,
    input wire TRIM5, input wire TRIM6, input wire TRIM7, input wire TRIM8, input wire TRIM9
);
    localparam integer DIV = CLKHF_DIV == "0b11" ? 8 : CLKHF_DIV == "0b10" ? 4 : CLKHF_DIV == "0b01" ? 2 : 1;
    reg clk = 0;
    real start = 0.0, edges = 0.0;
    always begin
        wait (CLKHFPU);
        #100000000;
        start = $realtime;
        edges = 0.0;
        while (CLKHFPU) begin
            edges = edges + 1.0;
            #(start + edges * DIV * 1.0e6 / 96.0 - $realtime);
            clk = ~clk;
        end
        clk = 0;
    end
    assign CLKHF = clk & CLKHFEN;
endmodule

// 10 kHz.
module SB_LFOSC (input wire CLKLFPU, input wire CLKLFEN, output wire CLKLF);
    reg clk = 0;
    always begin
        wait (CLKLFPU);
        #50000000;
        clk = ~clk & CLKLFPU;
    end
    assign CLKLF = clk & CLKLFEN;
endmodule

// Each output pulls its light to ground. Off it is high, for a light on the
// supply the same as open.
module SB_RGBA_DRV #(
    parameter CURRENT_MODE = "0b0",
    parameter RGB0_CURRENT = "0b000000",
    parameter RGB1_CURRENT = "0b000000",
    parameter RGB2_CURRENT = "0b000000"
) (
    input wire CURREN, input wire RGBLEDEN, input wire RGB0PWM, input wire RGB1PWM, input wire RGB2PWM,
    output wire RGB0, output wire RGB1, output wire RGB2
);
    wire on = CURREN & RGBLEDEN;
    assign RGB0 = ~(on & RGB0PWM & (RGB0_CURRENT != "0b000000"));
    assign RGB1 = ~(on & RGB1PWM & (RGB1_CURRENT != "0b000000"));
    assign RGB2 = ~(on & RGB2PWM & (RGB2_CURRENT != "0b000000"));
endmodule

module SB_IO #(
    parameter [5:0] PIN_TYPE = 6'b000000,
    parameter [0:0] PULLUP = 1'b0,
    parameter [0:0] NEG_TRIGGER = 1'b0,
    parameter IO_STANDARD = "SB_LVCMOS"
) (
    inout wire PACKAGE_PIN,
    // An enable that nothing is on is on.
    input wire LATCH_INPUT_VALUE, input wire CLOCK_ENABLE `OPEN, input wire INPUT_CLK, input wire OUTPUT_CLK,
    input wire OUTPUT_ENABLE, input wire D_OUT_0, input wire D_OUT_1,
    output wire D_IN_0, output wire D_IN_1
);
`ifdef CW_OLD
    wire enable = 1'b1;
`else
    wire enable = CLOCK_ENABLE;
`endif
    wire in_clk = INPUT_CLK ^ NEG_TRIGGER, out_clk = OUTPUT_CLK ^ NEG_TRIGGER;
    reg in_0 = 0, in_1 = 0, out_0 = 0, out_1 = 0, out_en = 0, held = 0;
    always @(posedge in_clk) if (enable) in_0 <= PACKAGE_PIN;
    always @(negedge in_clk) if (enable) in_1 <= PACKAGE_PIN;
    always @(posedge out_clk) if (enable) begin
        out_0 <= D_OUT_0;
        out_en <= OUTPUT_ENABLE;
    end
    always @(negedge out_clk) if (enable) out_1 <= D_OUT_1;

    // verilator lint_off LATCH
    always_latch if (!LATCH_INPUT_VALUE) held = PIN_TYPE[0] ? PACKAGE_PIN : in_0;
    // verilator lint_on LATCH
    assign D_IN_0 = PIN_TYPE[1] ? held : PIN_TYPE[0] ? PACKAGE_PIN : in_0;
    assign D_IN_1 = in_1;

    wire out = PIN_TYPE[3]
        ? (PIN_TYPE[2] ? ~out_0 : D_OUT_0)
        : (PIN_TYPE[2] ? out_0 : (out_clk ? out_0 : out_1));
    wire drive = PIN_TYPE[5] ? (PIN_TYPE[4] ? out_en : OUTPUT_ENABLE) : PIN_TYPE[4];
    // One that only listens may be on an `input` of the design.
    generate
        if (PIN_TYPE[5:4] != 2'b00) assign PACKAGE_PIN = drive ? out : 1'bz;
    endgenerate
endmodule

// The pins of an UltraPlus for lights, which only pull down.
module SB_IO_OD #(
    parameter [5:0] PIN_TYPE = 6'b000000,
    parameter [0:0] NEG_TRIGGER = 1'b0
) (
    inout wire PACKAGEPIN,
    input wire LATCHINPUTVALUE, input wire CLOCKENABLE `OPEN, input wire INPUTCLK, input wire OUTPUTCLK,
    input wire OUTPUTENABLE, input wire DOUT1, input wire DOUT0,
    output wire DIN1, output wire DIN0
);
    wire pin;
    SB_IO #(.PIN_TYPE({2'b01, PIN_TYPE[3:0]}), .NEG_TRIGGER(NEG_TRIGGER)) out (
        .PACKAGE_PIN(pin), .LATCH_INPUT_VALUE(1'b0), .CLOCK_ENABLE(CLOCKENABLE), .INPUT_CLK(1'b0), .OUTPUT_CLK(OUTPUTCLK),
        .OUTPUT_ENABLE(1'b1), .D_OUT_0(DOUT0), .D_OUT_1(DOUT1), .D_IN_0(), .D_IN_1());
    SB_IO #(.PIN_TYPE({4'b0000, PIN_TYPE[1:0]}), .NEG_TRIGGER(NEG_TRIGGER)) in (
        .PACKAGE_PIN(PACKAGEPIN), .LATCH_INPUT_VALUE(LATCHINPUTVALUE), .CLOCK_ENABLE(CLOCKENABLE), .INPUT_CLK(INPUTCLK),
        .OUTPUT_CLK(1'b0), .OUTPUT_ENABLE(1'b0), .D_OUT_0(1'b0), .D_OUT_1(1'b0), .D_IN_0(DIN0), .D_IN_1(DIN1));
    reg enabled = 0;
    always @(posedge OUTPUTCLK) enabled <= OUTPUTENABLE;
    wire drive = PIN_TYPE[5] ? (PIN_TYPE[4] ? enabled : OUTPUTENABLE) : PIN_TYPE[4];
    generate
        if (PIN_TYPE[5:4] != 2'b00) assign PACKAGEPIN = drive && !pin ? 1'b0 : 1'bz;
    endgenerate
endmodule

module SB_GB (input wire USER_SIGNAL_TO_GLOBAL_BUFFER, output wire GLOBAL_BUFFER_OUTPUT);
    assign GLOBAL_BUFFER_OUTPUT = USER_SIGNAL_TO_GLOBAL_BUFFER;
endmodule

// 16384 words of 16 bits.
module SB_SPRAM256KA (
    input wire [13:0] ADDRESS, input wire [15:0] DATAIN, input wire [3:0] MASKWREN,
    input wire WREN, input wire CHIPSELECT, input wire CLOCK,
    input wire STANDBY, input wire SLEEP, input wire POWEROFF `OPEN,
    output reg [15:0] DATAOUT
);
    reg [15:0] memory [0:16383];
    wire [15:0] mask = {{4{MASKWREN[3]}}, {4{MASKWREN[2]}}, {4{MASKWREN[1]}}, {4{MASKWREN[0]}}};
`ifdef CW_OLD
    wire off = 1'b0;
`else
    wire off = !POWEROFF;
`endif
    always @(posedge CLOCK) begin
        if (SLEEP || off) DATAOUT <= 0;
        else if (CHIPSELECT && !STANDBY) begin
            if (WREN) memory[ADDRESS] <= memory[ADDRESS] & ~mask | DATAIN & mask;
            else DATAOUT <= memory[ADDRESS];
        end
    end
endmodule
`default_nettype wire

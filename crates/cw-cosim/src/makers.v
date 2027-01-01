// What the cells of AMD's 7 series, of Cologne Chip's GateMate and of Gowin do,
// as far as a board sees it, for designs that name them. Our own models, after
// the makers' documents: UG472 and UG953 (AMD), UG1001 (Cologne Chip), UG286
// and DS117 (Gowin). primitives.v has those of Lattice, and the heart of all
// PLLs. Verilator takes a module from here only when the design has none of
// that name.
`timescale 1ps/1ps
`default_nettype none

// Buffers. Where AMD and Gowin have one of the same name, this has the pins of
// both: AMD's T and Gowin's OEN each let the pin go, and one left open is low.
module IBUF #(
    parameter IOSTANDARD = "DEFAULT", parameter IBUF_LOW_PWR = "TRUE"
) (input wire I, output wire O);
    assign O = I;
endmodule
module IBUFG #(
    parameter IOSTANDARD = "DEFAULT", parameter IBUF_LOW_PWR = "TRUE"
) (input wire I, output wire O);
    assign O = I;
endmodule
module OBUF #(
    parameter IOSTANDARD = "DEFAULT", parameter DRIVE = 12, parameter SLEW = "SLOW"
) (input wire I, output wire O);
    assign O = I;
endmodule
module OBUFT #(
    parameter IOSTANDARD = "DEFAULT", parameter DRIVE = 12, parameter SLEW = "SLOW"
) (input wire I, input wire T, output wire O);
    assign O = T ? 1'bz : I;
endmodule
module TBUF (input wire I, input wire OEN, output wire O);
    assign O = OEN ? 1'bz : I;
endmodule
module IOBUF #(
    parameter IOSTANDARD = "DEFAULT", parameter IBUF_LOW_PWR = "TRUE", parameter DRIVE = 12, parameter SLEW = "SLOW"
) (inout wire IO, output wire O, input wire I, input wire T, input wire OEN);
    assign IO = T | OEN ? 1'bz : I;
    assign O = IO;
endmodule
module BUFG (input wire I, output wire O);
    assign O = I;
endmodule
module BUFH (input wire I, output wire O);
    assign O = I;
endmodule
module BUFGCE (input wire I, input wire CE, output wire O);
    reg on = 0;
    always @(I or CE) if (!I) on = CE;
    assign O = I & on;
endmodule

// The outputs of AMD's PLLs, each by a PLL of its own for the same reference.
// One that is not divided would be faster than any net of the chip takes: that
// is how those look that are not used.
module cw_xilinx_out #(
    parameter real MULT = 1.0, parameter real DIV = 1.0, parameter real PHASE = 0.0, parameter real DUTY = 0.5
) (input wire ref_clk, input wire run, output wire clk, output wire lock);
    generate
        if (DIV > 1.0) begin : on
            wire half;
            cw_pll #(.FACTOR(MULT / DIV), .PHASE(PHASE / 360.0), .DUTY(DUTY), .LOCK(100.0e6)) pll (
                .ref_clk(ref_clk), .run(run), .bypass(1'b0), .clk(clk), .half(half), .lock(lock));
        end else begin : off
            assign clk = 1'b0;
            assign lock = 1'b1;
        end
    endgenerate
endmodule

module MMCME2_ADV #(
    parameter BANDWIDTH = "OPTIMIZED", parameter COMPENSATION = "ZHOLD", parameter STARTUP_WAIT = "FALSE",
    parameter real CLKFBOUT_MULT_F = 5.0, parameter real CLKFBOUT_PHASE = 0.0,
    parameter real CLKIN1_PERIOD = 0.0, parameter real CLKIN2_PERIOD = 0.0, parameter integer DIVCLK_DIVIDE = 1,
    parameter real REF_JITTER1 = 0.01, parameter real REF_JITTER2 = 0.01,
    parameter real CLKOUT0_DIVIDE_F = 1.0, parameter real CLKOUT0_PHASE = 0.0, parameter real CLKOUT0_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT1_DIVIDE = 1, parameter real CLKOUT1_PHASE = 0.0, parameter real CLKOUT1_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT2_DIVIDE = 1, parameter real CLKOUT2_PHASE = 0.0, parameter real CLKOUT2_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT3_DIVIDE = 1, parameter real CLKOUT3_PHASE = 0.0, parameter real CLKOUT3_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT4_DIVIDE = 1, parameter real CLKOUT4_PHASE = 0.0, parameter real CLKOUT4_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT5_DIVIDE = 1, parameter real CLKOUT5_PHASE = 0.0, parameter real CLKOUT5_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT6_DIVIDE = 1, parameter real CLKOUT6_PHASE = 0.0, parameter real CLKOUT6_DUTY_CYCLE = 0.5,
    parameter CLKOUT4_CASCADE = "FALSE",
    parameter CLKFBOUT_USE_FINE_PS = "FALSE", parameter CLKOUT0_USE_FINE_PS = "FALSE", parameter CLKOUT1_USE_FINE_PS = "FALSE",
    parameter CLKOUT2_USE_FINE_PS = "FALSE", parameter CLKOUT3_USE_FINE_PS = "FALSE", parameter CLKOUT4_USE_FINE_PS = "FALSE",
    parameter CLKOUT5_USE_FINE_PS = "FALSE", parameter CLKOUT6_USE_FINE_PS = "FALSE"
) (
    output wire CLKFBOUT, output wire CLKFBOUTB, output wire CLKFBSTOPPED, output wire CLKINSTOPPED,
    output wire CLKOUT0, output wire CLKOUT0B, output wire CLKOUT1, output wire CLKOUT1B, output wire CLKOUT2, output wire CLKOUT2B,
    output wire CLKOUT3, output wire CLKOUT3B, output wire CLKOUT4, output wire CLKOUT5, output wire CLKOUT6,
    output wire [15:0] DO, output wire DRDY, output wire LOCKED, output wire PSDONE,
    input wire CLKFBIN, input wire CLKIN1, input wire CLKIN2, input wire CLKINSEL,
    input wire [6:0] DADDR, input wire DCLK, input wire DEN, input wire [15:0] DI, input wire DWE,
    input wire PSCLK, input wire PSEN, input wire PSINCDEC, input wire PWRDWN, input wire RST
);
    generate
        if (CLKOUT4_CASCADE != "FALSE") $error("CLKOUT4_CASCADE of an MMCM does not run here");
        if (CLKOUT0_USE_FINE_PS != "FALSE" || CLKOUT1_USE_FINE_PS != "FALSE" || CLKOUT2_USE_FINE_PS != "FALSE")
            $error("the phases of an MMCM that the design shifts do not run here");
    endgenerate
    localparam real MULT = CLKFBOUT_MULT_F / DIVCLK_DIVIDE;
    wire run = ~(RST | PWRDWN);
    wire [6:0] lock;
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT0_DIVIDE_F), .PHASE(CLKOUT0_PHASE), .DUTY(CLKOUT0_DUTY_CYCLE)) o0 (CLKIN1, run, CLKOUT0, lock[0]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT1_DIVIDE), .PHASE(CLKOUT1_PHASE), .DUTY(CLKOUT1_DUTY_CYCLE)) o1 (CLKIN1, run, CLKOUT1, lock[1]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT2_DIVIDE), .PHASE(CLKOUT2_PHASE), .DUTY(CLKOUT2_DUTY_CYCLE)) o2 (CLKIN1, run, CLKOUT2, lock[2]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT3_DIVIDE), .PHASE(CLKOUT3_PHASE), .DUTY(CLKOUT3_DUTY_CYCLE)) o3 (CLKIN1, run, CLKOUT3, lock[3]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT4_DIVIDE), .PHASE(CLKOUT4_PHASE), .DUTY(CLKOUT4_DUTY_CYCLE)) o4 (CLKIN1, run, CLKOUT4, lock[4]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT5_DIVIDE), .PHASE(CLKOUT5_PHASE), .DUTY(CLKOUT5_DUTY_CYCLE)) o5 (CLKIN1, run, CLKOUT5, lock[5]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT6_DIVIDE), .PHASE(CLKOUT6_PHASE), .DUTY(CLKOUT6_DUTY_CYCLE)) o6 (CLKIN1, run, CLKOUT6, lock[6]);
    assign {CLKOUT0B, CLKOUT1B, CLKOUT2B, CLKOUT3B} = ~{CLKOUT0, CLKOUT1, CLKOUT2, CLKOUT3};
    assign LOCKED = run & (&lock);
    assign {CLKFBOUT, CLKFBOUTB} = {CLKIN1, ~CLKIN1};
    assign {CLKFBSTOPPED, CLKINSTOPPED, DRDY, PSDONE, DO} = 20'd0;
endmodule

module MMCME2_BASE #(
    parameter BANDWIDTH = "OPTIMIZED", parameter STARTUP_WAIT = "FALSE",
    parameter real CLKFBOUT_MULT_F = 5.0, parameter real CLKFBOUT_PHASE = 0.0,
    parameter real CLKIN1_PERIOD = 0.0, parameter integer DIVCLK_DIVIDE = 1, parameter real REF_JITTER1 = 0.01,
    parameter real CLKOUT0_DIVIDE_F = 1.0, parameter real CLKOUT0_PHASE = 0.0, parameter real CLKOUT0_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT1_DIVIDE = 1, parameter real CLKOUT1_PHASE = 0.0, parameter real CLKOUT1_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT2_DIVIDE = 1, parameter real CLKOUT2_PHASE = 0.0, parameter real CLKOUT2_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT3_DIVIDE = 1, parameter real CLKOUT3_PHASE = 0.0, parameter real CLKOUT3_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT4_DIVIDE = 1, parameter real CLKOUT4_PHASE = 0.0, parameter real CLKOUT4_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT5_DIVIDE = 1, parameter real CLKOUT5_PHASE = 0.0, parameter real CLKOUT5_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT6_DIVIDE = 1, parameter real CLKOUT6_PHASE = 0.0, parameter real CLKOUT6_DUTY_CYCLE = 0.5,
    parameter CLKOUT4_CASCADE = "FALSE"
) (
    output wire CLKFBOUT, output wire CLKFBOUTB,
    output wire CLKOUT0, output wire CLKOUT0B, output wire CLKOUT1, output wire CLKOUT1B, output wire CLKOUT2, output wire CLKOUT2B,
    output wire CLKOUT3, output wire CLKOUT3B, output wire CLKOUT4, output wire CLKOUT5, output wire CLKOUT6,
    output wire LOCKED, input wire CLKFBIN, input wire CLKIN1, input wire PWRDWN, input wire RST
);
    MMCME2_ADV #(
        .CLKFBOUT_MULT_F(CLKFBOUT_MULT_F), .DIVCLK_DIVIDE(DIVCLK_DIVIDE), .CLKOUT4_CASCADE(CLKOUT4_CASCADE),
        .CLKOUT0_DIVIDE_F(CLKOUT0_DIVIDE_F), .CLKOUT0_PHASE(CLKOUT0_PHASE), .CLKOUT0_DUTY_CYCLE(CLKOUT0_DUTY_CYCLE),
        .CLKOUT1_DIVIDE(CLKOUT1_DIVIDE), .CLKOUT1_PHASE(CLKOUT1_PHASE), .CLKOUT1_DUTY_CYCLE(CLKOUT1_DUTY_CYCLE),
        .CLKOUT2_DIVIDE(CLKOUT2_DIVIDE), .CLKOUT2_PHASE(CLKOUT2_PHASE), .CLKOUT2_DUTY_CYCLE(CLKOUT2_DUTY_CYCLE),
        .CLKOUT3_DIVIDE(CLKOUT3_DIVIDE), .CLKOUT3_PHASE(CLKOUT3_PHASE), .CLKOUT3_DUTY_CYCLE(CLKOUT3_DUTY_CYCLE),
        .CLKOUT4_DIVIDE(CLKOUT4_DIVIDE), .CLKOUT4_PHASE(CLKOUT4_PHASE), .CLKOUT4_DUTY_CYCLE(CLKOUT4_DUTY_CYCLE),
        .CLKOUT5_DIVIDE(CLKOUT5_DIVIDE), .CLKOUT5_PHASE(CLKOUT5_PHASE), .CLKOUT5_DUTY_CYCLE(CLKOUT5_DUTY_CYCLE),
        .CLKOUT6_DIVIDE(CLKOUT6_DIVIDE), .CLKOUT6_PHASE(CLKOUT6_PHASE), .CLKOUT6_DUTY_CYCLE(CLKOUT6_DUTY_CYCLE)
    ) mmcm (
        .CLKFBOUT(CLKFBOUT), .CLKFBOUTB(CLKFBOUTB), .CLKOUT0(CLKOUT0), .CLKOUT0B(CLKOUT0B), .CLKOUT1(CLKOUT1), .CLKOUT1B(CLKOUT1B),
        .CLKOUT2(CLKOUT2), .CLKOUT2B(CLKOUT2B), .CLKOUT3(CLKOUT3), .CLKOUT3B(CLKOUT3B), .CLKOUT4(CLKOUT4), .CLKOUT5(CLKOUT5),
        .CLKOUT6(CLKOUT6), .LOCKED(LOCKED), .CLKFBIN(CLKFBIN), .CLKIN1(CLKIN1), .PWRDWN(PWRDWN), .RST(RST));
endmodule

module PLLE2_ADV #(
    parameter BANDWIDTH = "OPTIMIZED", parameter COMPENSATION = "ZHOLD", parameter STARTUP_WAIT = "FALSE",
    parameter integer CLKFBOUT_MULT = 5, parameter real CLKFBOUT_PHASE = 0.0,
    parameter real CLKIN1_PERIOD = 0.0, parameter real CLKIN2_PERIOD = 0.0, parameter integer DIVCLK_DIVIDE = 1,
    parameter real REF_JITTER1 = 0.01, parameter real REF_JITTER2 = 0.01,
    parameter integer CLKOUT0_DIVIDE = 1, parameter real CLKOUT0_PHASE = 0.0, parameter real CLKOUT0_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT1_DIVIDE = 1, parameter real CLKOUT1_PHASE = 0.0, parameter real CLKOUT1_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT2_DIVIDE = 1, parameter real CLKOUT2_PHASE = 0.0, parameter real CLKOUT2_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT3_DIVIDE = 1, parameter real CLKOUT3_PHASE = 0.0, parameter real CLKOUT3_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT4_DIVIDE = 1, parameter real CLKOUT4_PHASE = 0.0, parameter real CLKOUT4_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT5_DIVIDE = 1, parameter real CLKOUT5_PHASE = 0.0, parameter real CLKOUT5_DUTY_CYCLE = 0.5
) (
    output wire CLKFBOUT, output wire CLKOUT0, output wire CLKOUT1, output wire CLKOUT2, output wire CLKOUT3, output wire CLKOUT4,
    output wire CLKOUT5, output wire [15:0] DO, output wire DRDY, output wire LOCKED,
    input wire CLKFBIN, input wire CLKIN1, input wire CLKIN2, input wire CLKINSEL,
    input wire [6:0] DADDR, input wire DCLK, input wire DEN, input wire [15:0] DI, input wire DWE, input wire PWRDWN, input wire RST
);
    localparam real MULT = 1.0 * CLKFBOUT_MULT / DIVCLK_DIVIDE;
    wire run = ~(RST | PWRDWN);
    wire [5:0] lock;
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT0_DIVIDE), .PHASE(CLKOUT0_PHASE), .DUTY(CLKOUT0_DUTY_CYCLE)) o0 (CLKIN1, run, CLKOUT0, lock[0]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT1_DIVIDE), .PHASE(CLKOUT1_PHASE), .DUTY(CLKOUT1_DUTY_CYCLE)) o1 (CLKIN1, run, CLKOUT1, lock[1]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT2_DIVIDE), .PHASE(CLKOUT2_PHASE), .DUTY(CLKOUT2_DUTY_CYCLE)) o2 (CLKIN1, run, CLKOUT2, lock[2]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT3_DIVIDE), .PHASE(CLKOUT3_PHASE), .DUTY(CLKOUT3_DUTY_CYCLE)) o3 (CLKIN1, run, CLKOUT3, lock[3]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT4_DIVIDE), .PHASE(CLKOUT4_PHASE), .DUTY(CLKOUT4_DUTY_CYCLE)) o4 (CLKIN1, run, CLKOUT4, lock[4]);
    cw_xilinx_out #(.MULT(MULT), .DIV(CLKOUT5_DIVIDE), .PHASE(CLKOUT5_PHASE), .DUTY(CLKOUT5_DUTY_CYCLE)) o5 (CLKIN1, run, CLKOUT5, lock[5]);
    assign LOCKED = run & (&lock);
    assign CLKFBOUT = CLKIN1;
    assign {DRDY, DO} = 17'd0;
endmodule

module PLLE2_BASE #(
    parameter BANDWIDTH = "OPTIMIZED", parameter STARTUP_WAIT = "FALSE",
    parameter integer CLKFBOUT_MULT = 5, parameter real CLKFBOUT_PHASE = 0.0,
    parameter real CLKIN1_PERIOD = 0.0, parameter integer DIVCLK_DIVIDE = 1, parameter real REF_JITTER1 = 0.01,
    parameter integer CLKOUT0_DIVIDE = 1, parameter real CLKOUT0_PHASE = 0.0, parameter real CLKOUT0_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT1_DIVIDE = 1, parameter real CLKOUT1_PHASE = 0.0, parameter real CLKOUT1_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT2_DIVIDE = 1, parameter real CLKOUT2_PHASE = 0.0, parameter real CLKOUT2_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT3_DIVIDE = 1, parameter real CLKOUT3_PHASE = 0.0, parameter real CLKOUT3_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT4_DIVIDE = 1, parameter real CLKOUT4_PHASE = 0.0, parameter real CLKOUT4_DUTY_CYCLE = 0.5,
    parameter integer CLKOUT5_DIVIDE = 1, parameter real CLKOUT5_PHASE = 0.0, parameter real CLKOUT5_DUTY_CYCLE = 0.5
) (
    output wire CLKFBOUT, output wire CLKOUT0, output wire CLKOUT1, output wire CLKOUT2, output wire CLKOUT3, output wire CLKOUT4,
    output wire CLKOUT5, output wire LOCKED, input wire CLKFBIN, input wire CLKIN1, input wire PWRDWN, input wire RST
);
    PLLE2_ADV #(
        .CLKFBOUT_MULT(CLKFBOUT_MULT), .DIVCLK_DIVIDE(DIVCLK_DIVIDE),
        .CLKOUT0_DIVIDE(CLKOUT0_DIVIDE), .CLKOUT0_PHASE(CLKOUT0_PHASE), .CLKOUT0_DUTY_CYCLE(CLKOUT0_DUTY_CYCLE),
        .CLKOUT1_DIVIDE(CLKOUT1_DIVIDE), .CLKOUT1_PHASE(CLKOUT1_PHASE), .CLKOUT1_DUTY_CYCLE(CLKOUT1_DUTY_CYCLE),
        .CLKOUT2_DIVIDE(CLKOUT2_DIVIDE), .CLKOUT2_PHASE(CLKOUT2_PHASE), .CLKOUT2_DUTY_CYCLE(CLKOUT2_DUTY_CYCLE),
        .CLKOUT3_DIVIDE(CLKOUT3_DIVIDE), .CLKOUT3_PHASE(CLKOUT3_PHASE), .CLKOUT3_DUTY_CYCLE(CLKOUT3_DUTY_CYCLE),
        .CLKOUT4_DIVIDE(CLKOUT4_DIVIDE), .CLKOUT4_PHASE(CLKOUT4_PHASE), .CLKOUT4_DUTY_CYCLE(CLKOUT4_DUTY_CYCLE),
        .CLKOUT5_DIVIDE(CLKOUT5_DIVIDE), .CLKOUT5_PHASE(CLKOUT5_PHASE), .CLKOUT5_DUTY_CYCLE(CLKOUT5_DUTY_CYCLE)
    ) pll (
        .CLKFBOUT(CLKFBOUT), .CLKOUT0(CLKOUT0), .CLKOUT1(CLKOUT1), .CLKOUT2(CLKOUT2), .CLKOUT3(CLKOUT3), .CLKOUT4(CLKOUT4),
        .CLKOUT5(CLKOUT5), .LOCKED(LOCKED), .CLKFBIN(CLKFBIN), .CLKIN1(CLKIN1), .PWRDWN(PWRDWN), .RST(RST));
endmodule

// The GateMate's.
module CC_IBUF #(
    parameter PIN_NAME = "UNPLACED", parameter V_IO = "UNDEFINED", parameter PULLUP = 0, parameter PULLDOWN = 0, parameter KEEPER = 0,
    parameter SCHMITT_TRIGGER = 0, parameter DELAY_IBF = 0, parameter FF_IBF = 0
) (input wire I, output wire Y);
    assign Y = I;
endmodule
module CC_OBUF #(
    parameter PIN_NAME = "UNPLACED", parameter V_IO = "UNDEFINED", parameter DRIVE = "UNDEFINED", parameter SLEW = "UNDEFINED",
    parameter DELAY_OBF = 0, parameter FF_OBF = 0
) (input wire A, output wire O);
    assign O = A;
endmodule
module CC_TOBUF #(
    parameter PIN_NAME = "UNPLACED", parameter V_IO = "UNDEFINED", parameter DRIVE = "UNDEFINED", parameter SLEW = "UNDEFINED",
    parameter PULLUP = 0, parameter PULLDOWN = 0, parameter KEEPER = 0, parameter DELAY_OBF = 0, parameter FF_OBF = 0
) (input wire A, input wire T, output wire O);
    assign O = T ? 1'bz : A;
endmodule
module CC_IOBUF #(
    parameter PIN_NAME = "UNPLACED", parameter V_IO = "UNDEFINED", parameter DRIVE = "UNDEFINED", parameter SLEW = "UNDEFINED",
    parameter PULLUP = 0, parameter PULLDOWN = 0, parameter KEEPER = 0, parameter SCHMITT_TRIGGER = 0,
    parameter DELAY_IBF = 0, parameter DELAY_OBF = 0, parameter FF_IBF = 0, parameter FF_OBF = 0
) (input wire A, input wire T, output wire Y, inout wire IO);
    assign IO = T ? 1'bz : A;
    assign Y = IO;
endmodule
module CC_BUFG (input wire I, output wire O);
    assign O = I;
endmodule
// Low until the chip has its design, which here it has 1 us after the start.
module CC_USR_RSTN (output reg USR_RSTN);
    initial begin
        USR_RSTN = 0;
        #1000000 USR_RSTN = 1;
    end
endmodule

// The speeds are text in older designs, "50.0", and numbers in newer ones.
module CC_PLL #(
    parameter REF_CLK = "", parameter OUT_CLK = "", parameter PERF_MD = "", parameter LOCK_REQ = 1,
    parameter CLK270_DOUB = 0, parameter CLK180_DOUB = 0, parameter LOW_JITTER = 1,
    parameter CI_FILTER_CONST = 2, parameter CP_FILTER_CONST = 4
) (
    input wire CLK_REF, input wire CLK_FEEDBACK, input wire USR_CLK_REF, input wire USR_LOCKED_STDY_RST,
    output reg USR_PLL_LOCKED_STDY, output wire USR_PLL_LOCKED,
    output wire CLK270, output wire CLK180, output wire CLK90, output wire CLK0, output wire CLK_REF_OUT
);
    function automatic real number(input [255:0] text);
        real value, place;
        integer at;
        reg [7:0] c;
        reg after;
        begin
            value = 0.0;
            place = 1.0;
            after = 0;
            for (at = 31; at >= 0; at = at - 1) begin
                c = text[8 * at +: 8];
                if (c == ".") after = 1;
                else if (c >= "0" && c <= "9") begin
                    value = value * 10.0 + $itor(c - "0");
                    if (after) place = place * 10.0;
                end
            end
            number = value / place;
        end
    endfunction
    wire ref_clk = CLK_REF | USR_CLK_REF;
    wire [3:0] clk;
    genvar n;
    generate
        for (n = 0; n < 4; n = n + 1) begin : out
            localparam integer TIMES = (n == 2 && CLK180_DOUB != 0) || (n == 3 && CLK270_DOUB != 0) ? 2 : 1;
            localparam real TURN = TIMES == 2 ? 0.0 : n / 4.0;
            wire half, lock;
            if ($typename(REF_CLK) == "real") begin : by_number
                cw_pll #(.FACTOR(TIMES * OUT_CLK / REF_CLK), .PHASE(TURN)) pll (
                    .ref_clk(ref_clk), .run(1'b1), .bypass(1'b0), .clk(clk[n]), .half(half), .lock(lock));
            end else if (REF_CLK * 0 - 1 < 0) begin : by_whole_number
                cw_pll #(.FACTOR(1.0 * TIMES * OUT_CLK / REF_CLK), .PHASE(TURN)) pll (
                    .ref_clk(ref_clk), .run(1'b1), .bypass(1'b0), .clk(clk[n]), .half(half), .lock(lock));
            end else begin : by_text
                cw_pll #(.FACTOR(TIMES * number(OUT_CLK) / number(REF_CLK)), .PHASE(TURN)) pll (
                    .ref_clk(ref_clk), .run(1'b1), .bypass(1'b0), .clk(clk[n]), .half(half), .lock(lock));
            end
        end
    endgenerate
    assign {CLK270, CLK180, CLK90, CLK0} = clk;
    assign USR_PLL_LOCKED = out[0].lock;
    assign CLK_REF_OUT = ref_clk;
    initial USR_PLL_LOCKED_STDY = 0;
    always @(posedge USR_PLL_LOCKED or posedge USR_LOCKED_STDY_RST)
        if (USR_LOCKED_STDY_RST) USR_PLL_LOCKED_STDY <= 0;
        else USR_PLL_LOCKED_STDY <= 1;
endmodule

// Gowin's.
module rPLL #(
    parameter FCLKIN = "100.0", parameter DEVICE = "GW1N-1",
    parameter DYN_IDIV_SEL = "false", parameter integer IDIV_SEL = 0, parameter DYN_FBDIV_SEL = "false", parameter integer FBDIV_SEL = 0,
    parameter DYN_ODIV_SEL = "false", parameter integer ODIV_SEL = 8, parameter PSDA_SEL = "0000", parameter DYN_DA_EN = "false",
    parameter DUTYDA_SEL = "1000", parameter CLKOUT_FT_DIR = 1'b1, parameter CLKOUTP_FT_DIR = 1'b1,
    parameter integer CLKOUT_DLY_STEP = 0, parameter integer CLKOUTP_DLY_STEP = 0, parameter CLKFB_SEL = "internal",
    parameter CLKOUT_BYPASS = "false", parameter CLKOUTP_BYPASS = "false", parameter CLKOUTD_BYPASS = "false",
    parameter integer DYN_SDIV_SEL = 2, parameter CLKOUTD_SRC = "CLKOUT", parameter CLKOUTD3_SRC = "CLKOUT"
) (
    output wire CLKOUT, output wire CLKOUTP, output wire CLKOUTD, output wire CLKOUTD3, output wire LOCK,
    input wire CLKIN, input wire CLKFB, input wire [5:0] FBDSEL, input wire [5:0] IDSEL, input wire [5:0] ODSEL,
    input wire [3:0] DUTYDA, input wire [3:0] PSDA, input wire [3:0] FDLY, input wire RESET, input wire RESET_P
);
    generate
        if (DYN_IDIV_SEL != "false" || DYN_FBDIV_SEL != "false" || DYN_ODIV_SEL != "false" || DYN_DA_EN != "false")
            $error("a PLL whose numbers the design changes does not run here");
        if (CLKFB_SEL != "internal")
            $error("only CLKFB_SEL \"internal\" of a PLL runs here");
    endgenerate
    localparam real FACTOR = (FBDIV_SEL + 1.0) / (IDIV_SEL + 1.0);
    localparam [31:0] PHASES = PSDA_SEL;
    // In sixteenths of a turn, as text of zeros and ones.
    localparam real PHASE = (8.0 * PHASES[24] + 4.0 * PHASES[16] + 2.0 * PHASES[8] + 1.0 * PHASES[0]) / 16.0;
    wire run = ~(RESET | RESET_P);
    wire straight, turned, divided, third;
    wire [3:0] half, lock;
    cw_pll #(.FACTOR(FACTOR)) pll (.ref_clk(CLKIN), .run(run), .bypass(1'b0), .clk(straight), .half(half[0]), .lock(lock[0]));
    generate
        // Most designs leave these open, and each costs time.
        if (PHASE == 0.0) assign {turned, lock[1]} = {straight, 1'b1};
        else cw_pll #(.FACTOR(FACTOR), .PHASE(PHASE)) p (.ref_clk(CLKIN), .run(run), .bypass(1'b0), .clk(turned), .half(half[1]), .lock(lock[1]));
    endgenerate
    cw_pll #(.FACTOR(FACTOR / DYN_SDIV_SEL), .PHASE(CLKOUTD_SRC == "CLKOUTP" ? PHASE / DYN_SDIV_SEL : 0.0)) d (
        .ref_clk(CLKIN), .run(run), .bypass(1'b0), .clk(divided), .half(half[2]), .lock(lock[2]));
    cw_pll #(.FACTOR(FACTOR / 3.0), .PHASE(CLKOUTD3_SRC == "CLKOUTP" ? PHASE / 3.0 : 0.0)) d3 (
        .ref_clk(CLKIN), .run(run), .bypass(1'b0), .clk(third), .half(half[3]), .lock(lock[3]));
    assign CLKOUT = CLKOUT_BYPASS == "true" ? CLKIN : straight;
    assign CLKOUTP = CLKOUTP_BYPASS == "true" ? CLKIN : turned;
    assign CLKOUTD = CLKOUTD_BYPASS == "true" ? CLKIN : divided;
    assign CLKOUTD3 = third;
    assign LOCK = lock[0];
endmodule

// That of the GW1NS-4, which has a switch too.
module PLLVR #(
    parameter FCLKIN = "100.0", parameter DEVICE = "GW1NS-4",
    parameter DYN_IDIV_SEL = "false", parameter integer IDIV_SEL = 0, parameter DYN_FBDIV_SEL = "false", parameter integer FBDIV_SEL = 0,
    parameter DYN_ODIV_SEL = "false", parameter integer ODIV_SEL = 8, parameter PSDA_SEL = "0000", parameter DYN_DA_EN = "false",
    parameter DUTYDA_SEL = "1000", parameter CLKOUT_FT_DIR = 1'b1, parameter CLKOUTP_FT_DIR = 1'b1,
    parameter integer CLKOUT_DLY_STEP = 0, parameter integer CLKOUTP_DLY_STEP = 0, parameter CLKFB_SEL = "internal",
    parameter CLKOUT_BYPASS = "false", parameter CLKOUTP_BYPASS = "false", parameter CLKOUTD_BYPASS = "false",
    parameter integer DYN_SDIV_SEL = 2, parameter CLKOUTD_SRC = "CLKOUT", parameter CLKOUTD3_SRC = "CLKOUT"
) (
    output wire CLKOUT, output wire CLKOUTP, output wire CLKOUTD, output wire CLKOUTD3, output wire LOCK,
    input wire CLKIN, input wire CLKFB, input wire [5:0] FBDSEL, input wire [5:0] IDSEL, input wire [5:0] ODSEL,
    input wire [3:0] DUTYDA, input wire [3:0] PSDA, input wire [3:0] FDLY, input wire RESET, input wire RESET_P, input wire VREN
);
    rPLL #(
        .IDIV_SEL(IDIV_SEL), .FBDIV_SEL(FBDIV_SEL), .DYN_IDIV_SEL(DYN_IDIV_SEL), .DYN_FBDIV_SEL(DYN_FBDIV_SEL), .DYN_ODIV_SEL(DYN_ODIV_SEL),
        .PSDA_SEL(PSDA_SEL), .DYN_DA_EN(DYN_DA_EN), .CLKFB_SEL(CLKFB_SEL), .CLKOUT_BYPASS(CLKOUT_BYPASS), .CLKOUTP_BYPASS(CLKOUTP_BYPASS),
        .CLKOUTD_BYPASS(CLKOUTD_BYPASS), .DYN_SDIV_SEL(DYN_SDIV_SEL), .CLKOUTD_SRC(CLKOUTD_SRC), .CLKOUTD3_SRC(CLKOUTD3_SRC)
    ) pll (
        .CLKOUT(CLKOUT), .CLKOUTP(CLKOUTP), .CLKOUTD(CLKOUTD), .CLKOUTD3(CLKOUTD3), .LOCK(LOCK), .CLKIN(CLKIN), .CLKFB(CLKFB),
        .FBDSEL(FBDSEL), .IDSEL(IDSEL), .ODSEL(ODSEL), .DUTYDA(DUTYDA), .PSDA(PSDA), .FDLY(FDLY), .RESET(RESET | ~VREN), .RESET_P(RESET_P));
endmodule

// The oscillators of the chips, here without the 5 % that they may be off.
module cw_osc #(parameter real MHZ = 250.0, parameter integer DIV = 100) (input wire on, output reg clk);
    real start = 0.0, edges = 0.0;
    initial clk = 0;
    always begin
        wait (on);
        start = $realtime;
        edges = 0.0;
        while (on) begin
            edges = edges + 1.0;
            #(start + edges * DIV * 0.5e6 / MHZ - $realtime);
            clk = ~clk;
        end
        clk = 0;
    end
endmodule
module OSC #(parameter integer FREQ_DIV = 100, parameter DEVICE = "GW1N-4") (output wire OSCOUT);
    localparam IS_4 = DEVICE == "GW1N-4" || DEVICE == "GW1NR-4" || DEVICE == "GW1N-4B" || DEVICE == "GW1NR-4B" || DEVICE == "GW1NRF-4B";
    cw_osc #(.MHZ(IS_4 ? 210.0 : 250.0), .DIV(FREQ_DIV)) osc (.on(1'b1), .clk(OSCOUT));
endmodule
module OSCH #(parameter integer FREQ_DIV = 96) (output wire OSCOUT);
    cw_osc #(.MHZ(240.0), .DIV(FREQ_DIV)) osc (.on(1'b1), .clk(OSCOUT));
endmodule
module OSCZ #(parameter integer FREQ_DIV = 100) (input wire OSCEN, output wire OSCOUT);
    cw_osc #(.MHZ(250.0), .DIV(FREQ_DIV)) osc (.on(OSCEN), .clk(OSCOUT));
endmodule
module OSCO #(parameter integer FREQ_DIV = 100, parameter REGULATOR_EN = 1'b0) (input wire OSCEN, output wire OSCOUT);
    cw_osc #(.MHZ(250.0), .DIV(FREQ_DIV)) osc (.on(OSCEN), .clk(OSCOUT));
endmodule

// The cells of three makers, as their own tools would take them.
module amd (input wire clk, output wire fast, output wire late, output wire lock, inout wire sda, input wire pull);
    wire back, fast_in, late_in, clk_in, unused;
    IBUF in (.I(clk), .O(clk_in));
    // 100 MHz * 10 / 100 and a quarter of a turn later, high for a quarter.
    MMCME2_BASE #(
        .CLKIN1_PERIOD(10.0), .CLKFBOUT_MULT_F(10.0), .CLKOUT0_DIVIDE_F(100.0),
        .CLKOUT1_DIVIDE(100), .CLKOUT1_PHASE(90.0), .CLKOUT1_DUTY_CYCLE(0.25)
    ) mmcm (
        .CLKIN1(clk_in), .CLKFBIN(back), .CLKFBOUT(back), .CLKOUT0(fast_in), .CLKOUT1(late_in), .LOCKED(lock), .RST(1'b0), .PWRDWN(1'b0));
    BUFG buffer (.I(fast_in), .O(fast));
    assign late = late_in;
    IOBUF pad (.IO(sda), .O(unused), .I(1'b0), .T(~pull));
endmodule

module gatemate (input wire clk, output wire fast, output wire late, output wire lock, output reg begun);
    wire ready;
    CC_USR_RSTN start (.USR_RSTN(ready));
    CC_PLL #(.REF_CLK("10.0"), .OUT_CLK("12.5")) pll (
        .CLK_REF(clk), .CLK_FEEDBACK(1'b0), .USR_CLK_REF(1'b0), .USR_LOCKED_STDY_RST(1'b0), .CLK0(fast), .CLK90(late), .USR_PLL_LOCKED(lock));
    always @(posedge clk or negedge ready) begun <= ready;
endmodule

module gatemate_new (input wire clk, output wire fast, output wire twice);
    CC_PLL #(.REF_CLK(10.0), .OUT_CLK(2.5), .CLK180_DOUB(1)) pll (
        .CLK_REF(clk), .CLK_FEEDBACK(1'b0), .USR_CLK_REF(1'b0), .USR_LOCKED_STDY_RST(1'b0), .CLK0(fast), .CLK180(twice));
endmodule

module gowin (input wire clk, output wire fast, output wire late, output wire half, output wire third, output wire own);
    // 27 MHz * 5 / 9.
    rPLL #(.FCLKIN("27"), .IDIV_SEL(8), .FBDIV_SEL(4), .ODIV_SEL(32), .PSDA_SEL("0100"), .DYN_SDIV_SEL(2)) pll (
        .CLKIN(clk), .CLKFB(1'b0), .FBDSEL(6'd0), .IDSEL(6'd0), .ODSEL(6'd0), .DUTYDA(4'd0), .PSDA(4'd0), .FDLY(4'd0),
        .RESET(1'b0), .RESET_P(1'b0), .CLKOUT(fast), .CLKOUTP(late), .CLKOUTD(half), .CLKOUTD3(third), .LOCK());
    OSC #(.FREQ_DIV(100), .DEVICE("GW1NR-9C")) osc (.OSCOUT(own));
endmodule

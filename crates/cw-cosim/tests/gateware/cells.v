// The cells of an iCE40, by name. CLOCK_ENABLE and the like are left open.
module cells(input wire clk, output wire fast, output wire slow, output wire lock, output wire red, output wire own,
             input wire key, output wire heard, inout wire sda, output wire kept, inout wire lamp);
    SB_PLL40_CORE #(.FEEDBACK_PATH("SIMPLE"), .DIVR(4'd0), .DIVF(7'd63), .DIVQ(3'd5), .FILTER_RANGE(3'd1)) pll (
        .REFERENCECLK(clk), .PLLOUTCORE(fast), .LOCK(lock), .RESETB(1'b1), .BYPASS(1'b0));
    SB_HFOSC #(.CLKHF_DIV("0b11")) osc (.CLKHFPU(1'b1), .CLKHFEN(1'b1), .CLKHF(own));
    SB_LFOSC low (.CLKLFPU(1'b1), .CLKLFEN(1'b1), .CLKLF(slow));
    SB_RGBA_DRV #(.CURRENT_MODE("0b1"), .RGB0_CURRENT("0b000011")) rgb (
        .CURREN(1'b1), .RGBLEDEN(1'b1), .RGB0PWM(key), .RGB1PWM(1'b0), .RGB2PWM(1'b0), .RGB0(red));
    // A registered input, and a pin that only pulls down.
    SB_IO #(.PIN_TYPE(6'b000000)) in (.PACKAGE_PIN(key), .INPUT_CLK(clk), .D_IN_0(heard));
    SB_IO #(.PIN_TYPE(6'b101001)) wire_ (.PACKAGE_PIN(sda), .OUTPUT_ENABLE(!key), .D_OUT_0(1'b0));
    // Lit by pulling down, and never high.
    SB_IO_OD #(.PIN_TYPE(6'b011001)) od (.PACKAGEPIN(lamp), .DOUT0(key));
    reg [13:0] n = 0;
    wire [15:0] word;
    always @(posedge clk) n <= n + 1;
    SB_SPRAM256KA ram (.ADDRESS(14'd5), .DATAIN(16'h1234), .MASKWREN(4'b0011), .WREN(n == 3), .CHIPSELECT(1'b1),
        .CLOCK(clk), .STANDBY(1'b0), .SLEEP(1'b0), .POWEROFF(1'b1), .DATAOUT(word));
    assign kept = word[7:0] == 8'h34;
endmodule

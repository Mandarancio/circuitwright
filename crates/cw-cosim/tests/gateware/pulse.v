// A short low pulse, 15 clocks of 48 MHz, each 21 ms.
module pulse (input wire clk, output reg out_n);
    reg [19:0] n = 0;
    initial out_n = 1;
    always @(posedge clk) begin
        n <= n == 1_007_999 ? 0 : n + 1;
        out_n <= n < 1_007_985;
    end
endmodule

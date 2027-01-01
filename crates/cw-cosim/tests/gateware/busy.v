// An output that changes each half microsecond, whatever the others do.
module busy (input wire clk, input wire cs, output reg beat);
    reg [4:0] n = 0;
    initial beat = 0;
    always @(posedge clk) begin
        n <= n == 23 ? 0 : n + 1;
        if (n == 0) beat <= !beat;
    end
endmodule

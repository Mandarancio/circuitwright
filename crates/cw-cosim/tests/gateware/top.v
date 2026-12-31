// A counter with a light, a key, two wires that only pull down, and a loop.
module top (
    input wire clk,
    input wire key,
    output wire led,
    inout wire sda,
    output wire [3:0] d,
    output wire inverted
);
    reg [15:0] n = 0;
    always @(posedge clk) begin
        n <= n + 1;
        if (n == 5) $display("five");
        if (n == 60000) $finish;
    end
    assign led = n[3];
    assign sda = n[7] ? 1'b0 : 1'bz;
    assign d = n[7:4];
    assign inverted = !key;
endmodule

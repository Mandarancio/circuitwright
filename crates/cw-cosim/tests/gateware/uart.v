// A serial port at 115200 baud: what comes in goes out, one higher.
module uart (
    input wire clk,
    input wire rx,
    output reg tx
);
    localparam BIT = 104;  // 12 MHz / 115200
    initial tx = 1;

    reg [1:0] seen = 3;
    reg [7:0] in = 0, wait_in = 0;
    reg [3:0] left_in = 0;
    reg [9:0] out = 0;
    reg [7:0] wait_out = 0;
    reg [3:0] left_out = 0;

    always @(posedge clk) begin
        seen <= {seen[0], rx};
        if (left_in == 0) begin
            if (!seen[1]) begin
                left_in <= 9;
                wait_in <= BIT + BIT / 2;
            end
        end else if (wait_in != 0) wait_in <= wait_in - 1;
        else begin
            wait_in <= BIT - 1;
            left_in <= left_in - 1;
            if (left_in > 1) in <= {seen[1], in[7:1]};
            else begin
                out <= {1'b1, in + 8'd1, 1'b0};
                left_out <= 10;
                wait_out <= 0;
            end
        end

        if (left_out != 0) begin
            if (wait_out != 0) wait_out <= wait_out - 1;
            else begin
                tx <= out[0];
                out <= out >> 1;
                left_out <= left_out - 1;
                wait_out <= BIT - 1;
            end
        end
    end
endmodule

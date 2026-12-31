// A device on SPI, mode 0: register 0x10 can be written, 0x20 has 0x12 and
// 0x21 one more than 0x10. The top bit of the first byte says read.
module spi (
    input wire clk,
    input wire cs,
    input wire sck,
    input wire mosi,
    output reg miso
);
    reg [2:0] clock = 0, selected = 7;
    reg [1:0] data = 0;
    reg [7:0] in = 0, out = 0, kept = 0;
    reg [6:0] at = 0;
    reg [2:0] bit_at = 0;
    reg is_read = 0, first = 1;
    initial miso = 0;

    wire [7:0] byte_in = {in[6:0], data[1]};
    wire [6:0] next = first ? byte_in[6:0] : at + 7'd1;
    wire [7:0] value = next == 7'h10 ? kept : next == 7'h20 ? 8'h12 : next == 7'h21 ? kept + 8'd1 : 8'hFF;

    always @(posedge clk) begin
        clock <= {clock[1:0], sck};
        selected <= {selected[1:0], cs};
        data <= {data[0], mosi};
        if (selected[1]) begin
            bit_at <= 0;
            first <= 1;
            out <= 0;
        end else if (clock[2:1] == 2'b01) begin
            in <= byte_in;
            bit_at <= bit_at + 1;
            if (bit_at == 7) begin
                first <= 0;
                at <= next;
                out <= value;
                if (first) is_read <= byte_in[7];
                else if (!is_read && at == 7'h10) kept <= byte_in;
                if (first) at <= byte_in[6:0];
            end
        end else if (clock[2:1] == 2'b10) begin
            miso <= out[7];
            out <= out << 1;
        end
    end
endmodule

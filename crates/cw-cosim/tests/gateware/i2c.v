// A device on I2C at 0x48, which says 0x12 and 0x34 to whoever reads.
module i2c (
    input wire clk,
    input wire scl,
    inout wire sda
);
    reg [2:0] c = 7, d = 7;
    reg low = 0, mine = 0, is_read = 0, first = 1, active = 0, second = 0;
    reg [3:0] count = 0;
    reg [7:0] in = 0, out = 0;
    assign sda = low ? 1'b0 : 1'bz;

    always @(posedge clk) begin
        c <= {c[1:0], scl};
        d <= {d[1:0], sda};
        if (c[2:1] == 2'b11 && d[2:1] == 2'b10) begin  // start
            {active, first, count, low, mine, second} <= {1'b1, 1'b1, 4'd0, 1'b0, 1'b0, 1'b0};
        end else if (c[2:1] == 2'b11 && d[2:1] == 2'b01) begin  // stop
            {active, low} <= 2'b00;
        end else if (active && c[2:1] == 2'b01) begin
            if (count < 8) in <= {in[6:0], d[1]};
            else if (!first && is_read && d[1]) mine <= 0;  // enough
            count <= count + 1;
        end else if (active && c[2:1] == 2'b10) begin
            low <= 0;
            if (count == 8) begin
                if (first && in[7:1] == 7'h48) {mine, is_read, low} <= {1'b1, in[0], 1'b1};
                else if (mine && !first && !is_read) low <= 1;
            end else if (count == 9) begin
                count <= 0;
                first <= 0;
                if (mine && is_read) begin
                    low <= 1;  // both begin with a 0
                    out <= second ? 8'h68 : 8'h24;  // the bits after the first
                    second <= !second;
                end
            end else if (mine && is_read && !first && count != 0) begin
                low <= !out[7];
                out <= out << 1;
            end
        end
    end
endmodule

// The wave of a wave generator, for an iCE40: a counter goes round once in each
// period, and a table or a little logic makes the shape of it. Eight pins and a
// ladder of resistors turn that into a voltage, 50,000 times a second.
module wave (
    input  wire       clk,       // 12 MHz
    input  wire       sck,       // SPI, mode 0, up to 2 MHz
    input  wire       cs_n,
    input  wire       mosi,
    output wire       miso,
    output reg  [7:0] dac,
    output wire       on
);
    localparam OFF = 0, SINE = 1, TRIANGLE = 2, SQUARE = 3;

    // The wires of the microcontroller, brought to our clock.
    reg [2:0] sck_was = 0;
    reg [1:0] cs_was = 2'b11, mosi_was = 0;
    always @(posedge clk) begin
        sck_was  <= {sck_was[1:0], sck};
        cs_was   <= {cs_was[0], cs_n};
        mosi_was <= {mosi_was[0], mosi};
    end
    wire rises  = sck_was[2:1] == 2'b01;
    wire falls  = sck_was[2:1] == 2'b10;
    wire chosen = !cs_was[1];

    // Four bytes come in, the shape and the step, and our name goes out.
    reg [31:0] in = 0, out = 0;
    reg [5:0]  bits = 0;
    reg [1:0]  shape = OFF;
    reg [23:0] step = 0;
    always @(posedge clk) begin
        if (!chosen) begin
            // Only a whole message counts.
            if (bits == 32) begin
                shape <= in[25:24];
                step  <= in[23:0];
            end
            bits <= 0;
            out  <= {"W", 8'd1, 16'd0};
        end else begin
            if (rises) begin
                in <= {in[30:0], mosi_was[1]};
                if (bits != 63) bits <= bits + 1;
            end
            if (falls) out <= {out[30:0], 1'b0};
        end
    end
    assign miso = out[31];
    assign on   = shape != OFF;

    // Where the wave is in its period, at each sample.
    reg [7:0]  ticks = 0;
    reg [23:0] phase = 0;
    wire sample = ticks == 239;
    always @(posedge clk) begin
        ticks <= sample ? 0 : ticks + 1;
        if (!on) phase <= 0;
        else if (sample) phase <= phase + step;
    end

    // A quarter of a sine; the other three are its mirror images.
    wire [4:0] place = phase[22] ? ~phase[21:17] : phase[21:17];
    reg  [6:0] quarter;
    always @(*) case (place)
        0: quarter = 3;      1: quarter = 9;      2: quarter = 15;     3: quarter = 21;
        4: quarter = 27;     5: quarter = 34;     6: quarter = 39;     7: quarter = 45;
        8: quarter = 51;     9: quarter = 57;     10: quarter = 62;    11: quarter = 68;
        12: quarter = 73;    13: quarter = 78;    14: quarter = 83;    15: quarter = 87;
        16: quarter = 92;    17: quarter = 96;    18: quarter = 100;   19: quarter = 104;
        20: quarter = 107;   21: quarter = 110;   22: quarter = 113;   23: quarter = 116;
        24: quarter = 118;   25: quarter = 121;   26: quarter = 122;   27: quarter = 124;
        28: quarter = 125;   29: quarter = 126;   30: quarter = 127;   31: quarter = 127;
    endcase

    always @(posedge clk) if (sample) case (shape)
        SINE:     dac <= phase[23] ? 8'd127 - {1'b0, quarter} : 8'd128 + {1'b0, quarter};
        TRIANGLE: dac <= phase[23] ? ~phase[22:15] : phase[22:15];
        SQUARE:   dac <= {8{!phase[23]}};
        default:  dac <= 0;
    endcase
endmodule

// An electronic dice for an iCE40.
//
// While the button is held the dice turns 20,000 times a second, far too fast
// to choose. Let go, it rolls on, slower and slower, and comes to rest.
//
// A dice has seven dots, and four wires are enough for them: the one in the
// middle, two diagonals, and the pair at the sides.
module dice (
    input  wire clk,       // 12 MHz
    input  wire key_n,     // the button, low when it is pressed
    output wire middle,
    output wire falling,   // top left and bottom right
    output wire rising,    // bottom left and top right
    output wire sides
);
    localparam MS = 12_000;
    localparam FAST = 600;

    // The button: two flip-flops for the clock, then 5 ms without a change.
    reg [1:0] key = 2'b11;
    reg pressed = 0;
    reg [15:0] same = 0;
    always @(posedge clk) begin
        key <= {key[0], key_n};
        if (pressed == !key[1]) same <= 0;
        else if (same == 5 * MS - 1) begin
            pressed <= !key[1];
            same <= 0;
        end else same <= same + 1;
    end

    // After the button the dice turns five times more, with 8, 16, 32 and 64 ms
    // from one to the next.
    reg [2:0] face = 6;
    reg [2:0] turns = 0;
    reg [20:0] wait_for = 0;
    wire [2:0] next = face == 6 ? 1 : face + 1;
    always @(posedge clk) begin
        if (pressed) begin
            turns <= 5;
            if (wait_for != 0) wait_for <= wait_for - 1;
            else begin
                face <= next;
                wait_for <= FAST - 1;
            end
        end else if (turns != 0) begin
            if (wait_for != 0) wait_for <= wait_for - 1;
            else begin
                face <= next;
                turns <= turns - 1;
                wait_for <= (4 * MS << (6 - turns)) - 1;
`ifdef VERILATOR
                if (turns == 1) $display("rolled %0d", next);
`endif
            end
        end
    end

    assign middle  = face[0];
    assign falling = face != 1;
    assign rising  = face >= 4;
    assign sides   = face == 6;
endmodule

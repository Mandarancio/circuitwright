// The `.ecl` language of Circuitwright, for editors: colours, blocks and names.
// It takes more than the compiler does, which knows what each word may have
// after it (crates/cw-lang); here a line is an assignment, a connection or a
// command. `docs/language.md` is the guide to the language.

const list = (item, separator) => seq(item, repeat(seq(separator, item)));

module.exports = grammar({
  name: 'ecl',

  // A line ends its statement, so it is no white space.
  extras: $ => [/[ \t\r]/, $.comment],

  word: $ => $.identifier,

  rules: {
    source_file: $ => seq(optional($._statement), repeat(seq('\n', optional($._statement)))),

    _statement: $ => choice($.assignment, $.connection, $.pins, $.command),

    // `R1, R2 = 10k pkg=0603`, `U1 = ne555 { … }`
    assignment: $ => seq(
      field('name', list($.identifier, ',')),
      '=',
      repeat($._value),
      optional($.block),
    ),

    _value: $ => choice($.property, $._term, $.tolerance),

    property: $ => seq(field('name', $.identifier), '=', $._term),

    // `VCC -- R1 -- out -- (R2, C1) -- GND`
    connection: $ => seq($._node, repeat1(seq('--', $._node))),

    _node: $ => choice($.identifier, $.pin, $.number, $.string, $.group),

    // `net out { R1.2 R2.1 }`
    pins: $ => repeat1($.pin),

    // `place U1 at 10, 5 rotated 90`, `board "x" { … }`
    command: $ => prec.right(seq(
      field('word', $.identifier),
      optional(seq($._term, repeat(choice($._term, $.operator, $._comma, $.tolerance)))),
      optional($.block),
    )),

    // What follows it may be on the next line.
    _comma: _ => prec.right(seq(',', repeat('\n'))),

    block: $ => seq(
      '{',
      optional($._statement),
      repeat(seq(choice('\n', ','), optional($._statement))),
      '}',
    ),

    _term: $ => choice($.identifier, $.pin, $.number, $.string, $.group),

    group: $ => seq('(', repeat(choice($._term, ',', '--', '\n')), ')'),

    // `U1.VCC`, `F1.R1.2`
    pin: $ => prec.left(seq(
      field('part', $.identifier),
      repeat1(seq(token.immediate('.'), field('pin', choice($.identifier, $.number, $.string)))),
    )),

    tolerance: $ => seq(choice('+-', '±'), $.number),

    operator: _ => choice('=', '<', '>'),

    // With all that is written to it: `4k7`, `100nF`, `5%`, `1e-6`, `-0.5`.
    number: _ => token(/-?(\d|-\.\d)[\d.]*([eE][+-]?\d+)?[\p{L}\p{N}]*%?/),

    // It ends with its line, closed or not.
    string: _ => token(/"([^"\\\n]|\\.)*"?/),

    identifier: _ => /[\p{L}_][\p{L}\p{N}_]*/,

    comment: _ => token(choice(/#[^\n]*/, /\/\/[^\n]*/)),
  },
});

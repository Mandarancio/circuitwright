; Colours of the `.ecl` language. The last pattern that fits has its way.

(comment) @comment
(string) @string
(number) @number
[ "--" "=" ] @operator
(operator) @operator
(tolerance) @number
[ "," ] @punctuation.delimiter
[ "(" ")" "{" "}" ] @punctuation.bracket

; The pin of a part is fainter than the part.
(pin pin: (identifier) @property)
(pin pin: (number) @property)

(property name: (identifier) @attribute)

; What a part is made of: `R1 = resistor 10k`, `U1 = ne555`.
(assignment "=" . (identifier) @type)
(assignment "=" . (pin) @type)

; The first word of a line says what it does.
(command word: (identifier) @keyword)

; Words within a line.
((command (identifier) @keyword.operator)
  (#any-of? @keyword.operator "as" "at" "on" "to" "within" "width" "rotated" "mirrored" "size" "corner" "gap" "off"
    "clearance" "class" "length" "inset" "from" "step" "points" "for" "contains" "rising" "falling" "high" "low"
    "bounce" "drive" "pull" "up" "down" "clock" "offset" "then" "with" "priority"))

; What is defined has its own colour.
(command word: (identifier) @keyword . (identifier) @type.definition
  (#any-of? @keyword "circuit" "part"))

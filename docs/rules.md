# Rules of the linter

The linter's rules are plain files. The built-in ones are in
[`crates/cw-doc/rules`](../crates/cw-doc/rules); a project has its own in the
folder `rules` beside its `main.ecl`. All is done on your computer: nothing is
sent, and nothing is collected.

A rule is a TOML file, and the file's name is the rule's: small letters, digits
and `-`. This is `rules/usb-cc.toml`:

```toml
about = "a USB-C socket that asks for no power"
why = "A source gives its 5 V only when it finds 5.1k at a CC pin (USB Type-C specification)."
message = "no 5.1k resistor from {pins} to ground: a USB-C source stays off"

[[pin]]
part = "connector"
name = ["CC1", "CC2"]

[needs]
part = "resistor"
to = "ground"
value = ["4.9k", "5.3k"]
```

- `about` says what the rule warns of, and `why` the reason or the source.
- `message` is what the user reads. `{pins}` are the pins it is about; the part's
  name comes before it.

It warns, and never holds back anything. `# allow: usb-cc` on the part's line
silences it there.

## Which pins: `[[pin]]`

All that is stated has to fit. Of several `[[pin]]`, one has to.

| Key | What it is |
|---|---|
| `part` | the kind of part: `chip` (any with a supply pin that is no connector), `resistor`, `capacitor`, `inductor`, `diode`, `crystal`, `connector`, `protection` |
| `symbol` | the symbol, `Sensor:BME280` or `BME280`; for a `part` of the code its name |
| `role` | `supply`, `ground`, `input`, `output`, `open-collector`: what the symbol says the pin is |
| `name` | the pin's name or number |
| `net` | the net's name |
| `interface` | what the net is for: `i2c`, `usb` |
| `on` | the kind of net: `signal`, `supply`, `ground` |

Each is one text or several, `["SDA", "SCL"]`, of which one has to fit. In all of
them `!` before a word leaves it out, `"!chip"`. In `symbol`, `name` and `net`,
`*` is any text and `?` one letter; capitals make no difference.

## What of them: one of four

**`[needs]`**: a part has to be on the same net.

| Key | What it is |
|---|---|
| `part`, `symbol` | which part, as above |
| `to` | where another of its pins goes: `supply`, `ground`, `signal` (neither), or that of the pin's own part, `own supply`, `own ground` |
| `value` | the least and the most: `["1k", "10k"]`, or `["1uF", "any"]` |
| `within` | how far away it may be on the board, in mm. Each part then needs one of its own |
| `through` | kinds of parts with two pins that it may be behind, such as `"resistor"` |

**`connected = true`**: the pin has to be connected to something.

**`one_per_net = true`**: only one part may have such a pin on a net.

**`bank_voltage = true`**: what is on the net of an FPGA's pin has the voltage that feeds the pin's bank. It is known for the iCE40, AMD's 7 series
and the GateMate by the names of the pins, and for others from KiCad's symbols.

**`clock_pin = true`**: a `clock` of an FPGA's design comes in on a pin whose name tells that it is for clocks, such as `IOT_46b_G0`, if
any pin of the chip has such a name.

`per = "net"` warns once for a net, at the first part, and not at each part on it.

## A built-in rule for this project only

A file of the same name replaces the built-in rule: copy it and change it, such
as the 10 mm in `decoupling.toml`. To do without it:

```toml
about = "the supply pins are measured by hand"
off = true
```

## Other words: `names.toml`

`rules/names.toml` adds interfaces and kinds of parts, or more names for those
there are:

```toml
[interface.can]
about = "The two lines of a CAN bus"
pin = ["CANH", "CANL"]
net = ["CAN_H", "CAN_L"]

[kind.protection]
symbol = ["*:PESD*"]
```

Where neither the pin nor the net has such a name, the code can say it:
`interface can bus_a, bus_b`.

## Suggested rules

Rules need not be written by hand. Those that come from the ways below wait in
`rules/proposed` and do nothing until you approve them, in the application's
list of problems, which shows what each would warn of now, or with
`circuitwright-cli rule approve <name>`.

### From a reference design

**Parts > Rules from a data sheet or reference design…**, or:

```sh
circuitwright-cli --project board rule learn ~/designs/eval.kicad_pro --part U3
```

The design is a KiCad project or sheet, or `.ecl` code, that is known to be good. Each chip's pins are to have what they have there: capacitors, pull-ups,
series resistors, crystals, protection. Values may be from half to double. No
language model takes part. Of a supply that several chips share, the design does
not tell which capacitor is whose, so approve with care. With KiCad
10 installed, designs of older versions are read too, over all their sheets; it
works on a copy. Without it only KiCad 10 files are, each sheet by itself.

### From a data sheet

The same menu takes a PDF, and so does:

```sh
circuitwright-cli --project board rule extract ap2112.pdf --part U2 --pages 3-5,9
```

Give an address instead of a file, and the PDF is fetched to the project's folder
`datasheets` first. In the catalogue **Learn rules** does so with the data sheet
of the part shown.

The language model of the assistant's settings reads it, so the pages go to where
that runs. It needs `poppler` (`pdftotext`, `pdftoppm`). Without `--part` it is the
chip of the project that the first pages name, or in the application the one that
is picked. Without `--pages` the program takes those that tell most about parts
around the chip, and names in `skipped` those there was no room for.

What the model says is checked before it waits for you:

- the pins have to be the chip's;
- the sentence it quotes has to be in the data sheet, and the values on that page.

The rest is in `left_out`, with the reason. The sentence and its page are in the
rule's `why`. That a sentence is there does not mean it was understood: read it
before you approve. A reference design that is only a drawing in the PDF goes to
the model as a picture, if it can see. Nothing can check what it reads from that,
and the rule says so.

### By an AI assistant

The assistant in the application finds data sheets itself, on the web too, takes
the rules out of them and writes rules you ask for.

Through the [MCP server](assistants.md) an assistant reads the data sheet itself
(`read_datasheet`), learns from a design (`learn_rules`) and suggests rules
(`propose_rule`).

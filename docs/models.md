# Models of chips on a bus

Firmware that reads a sensor needs a sensor that answers. A model says how a chip answers on I2C or SPI: which registers it has
and what is in them. The bytes are real levels on the nets of the circuit, so a missing pull-up, two swapped wires or a wrong
address shows as on the bench.

```ecl
behaviour U2 "models/tmp102.toml"
```

It runs with [firmware](firmware.md) or the design of an FPGA, live and in tests:

- The **Live** view has a slider for each thing that the model measures.
- In a test, `set U2 temperature 18C` sets it, and it stays so until the next `set`.

[`examples/thermostat`](examples.md) has a model, firmware that reads it, and tests that make it warm and cold.

## The file

```toml
about = "Temperature sensor, 12 bits, I2C"
source = "TI, TMP102 data sheet"

[i2c]
address = 0x48

[input.temperature]
unit = "°C"
range = [-40, 125]
start = 25

[register.0x00]
bits = 16
read = "floor(temperature / 0.0625) * 16"

[register.0x01]
bits = 16
write = true
start = 0x60A0
```

Take the numbers from the data sheet, and say in `source` which one it was.

| In | Key | |
|---|---|---|
| `[i2c]` | `address` | of 7 bits, without the bit for reading |
| | `sda`, `scl` | the pins, if they are not called `SDA` and `SCL` |
| `[input.NAME]` | `range`, `start` | from where to where it goes, and what it is at first |
| | `unit` | for the slider |
| `[register.0x00]` | `bits` | 8, 16, 24 or 32; 8 if it is not there |
| | `read` | a formula for what is in it, or else it is `start` or what was written |
| | `write = true` | the firmware can write it |
| | `low_first = true` | its lowest byte comes first |

Registers of 8 bits follow each other: whoever reads on gets the next one. When all of a chip's registers are wider, each number is
a whole register, and reading on gives the same one again.

A formula has the inputs by their names, `register(0x01)` for what is in another register, `clamp(value, low, high)`, and
the usual `floor`, `round`, `sqrt`, `exp`, `ln`, `if … { … } else { … }`, `&`, `|` and `<<`. Write numbers that you divide by with a point: `4.0`.
A negative number becomes its two's complement in the width of the register. A formula reads no files and runs only for a moment.

## From a data sheet

A language model can write the first draft:

- In the window: pick the chip, then **Parts**, **Model of a chip from its data sheet…**. It uses the model of the
  [Assistant](assistants.md), which gets the text of the pages with the registers.
- On the command line: `circuitwright-cli model extract tmp102.pdf --part U2`.
- The Assistant does it when you ask, and so can an assistant over [MCP](assistants.md).

The draft waits in `models/proposed` and does nothing. Of what the language model says, only registers are taken whose quote
is in the data sheet, and the quote is above each one. What the pages do not show plainly has a line `# Check: …`; every formula
has one, for a program cannot tell whether it is right. Compare these, then **Approve** the draft in **Problems**: that puts it in
`models` and adds the line `behaviour` to the code. Only you can approve it; an assistant cannot.

## SPI

```toml
[spi]
select = "CS"
clock = "SCK"
in = "SDI"
out = "SDO"
mode = 0

[register.0x75]
start = 0x68
```

The pins are those of the chip, by their names in its symbol. The first byte is the number of the register, with the bit `read_bit`,
0x80 unless you say so, set to read. `other_bits` are bits of that byte that are not of the number.

A converter that only shifts out what it measures has no registers but a `reply` of so many `bits`:

```toml
[spi]
select = "CS"
clock = "SCK"
out = "DO"
reply = "floor(clamp(input, 0.0, 3.3) / 3.3 * 4095.0)"
bits = 16

[input.input]
unit = "V"
range = [0, 3.3]
start = 1.0
```

## Scripts

Some chips have no registers, but take commands. Others need time for a measurement, or have a memory. For these a model has a
`script`: functions in [Rhai](https://rhai.rs/book), which the bus calls. This one is a sensor that is asked with the command
24 00, measures for 15 ms, and answers with a sum behind each value:

```toml
about = "Temperature sensor with commands, I2C"
source = "Sensirion, SHT3x-DIS data sheet"
script = '''
const TAKES = 15.0;

fn start() { this.due = -1.0; }
fn write(bytes) {
    if bytes == [0x24, 0x00] { this.due = now() + TAKES; }
}
fn ready(reading) { !reading || this.due >= 0.0 && now() >= this.due }
fn read() {
    let steps = ((temperature + 45.0) / 175.0 * 65535.0).to_int();
    let bytes = [steps >> 8, steps & 0xFF];
    bytes + [crc8(bytes, 0x31, 0xFF)]
}
'''

[i2c]
address = 0x44

[input.temperature]
unit = "°C"
range = [-40, 125]
start = 25
```

Write `script` before the first `[…]`. Only the functions that the chip needs have to be there:

| Function | On | Called |
|---|---|---|
| `start()` | both | once, before all others |
| `write(bytes)` | I2C | with all that the microcontroller has sent, at the end of the transfer |
| `read()` | I2C | when it begins to read: gives the list of bytes. What is read beyond its end is FF |
| `ready(reading)` | I2C | at the chip's address: `false` if the chip does not answer now |
| `select()`, `deselect()` | SPI | when the select line goes low, and high |
| `bit(value)`, `byte(value)` | SPI | after each bit, and each byte, that the chip has heard |
| `written(number, value)` | both | for a chip with registers: after the firmware has written one of them |

In them, and in the formulas of registers, you can use:

| | |
|---|---|
| `this.name` | what the chip remembers, under a name of your own |
| `now()` | the time in milliseconds, with fractions |
| the inputs by name, `volts("AIN0")` | what it measures |
| `register(0x01)`, `register(0x01, value)` | what is in a register; puts something there |
| `send(value, bits)` | on SPI: these bits go out next, the highest first. The first one at the next edge |
| `crc8(bytes, polynomial, start)` | the sum that many sensors send with their bytes |

A converter on SPI hears which input it is to measure, and answers within the same transfer:

```toml
about = "Two of the eight inputs of a 12-bit converter, SPI"
source = "Microchip, MCP3208 data sheet"
script = '''
fn select() { this.bits = -1; this.channel = 0; }
fn bit(value) {
    if this.bits < 0 {
        // It waits for the start bit.
        if value == 1 { this.bits = 0; }
        return;
    }
    this.bits += 1;
    this.channel = this.channel << 1 | value;
    if this.bits == 4 {
        let input = switch this.channel & 7 { 0 => volts("CH0"), 1 => volts("CH1"), _ => 0.0 };
        // Two bits pass before the value.
        send((clamp(input / 3.3, 0.0, 1.0) * 4095.0).to_int(), 14);
    }
}
'''

[spi]
select = "CS"
clock = "CLK"
in = "DIN"
out = "DOUT"
```

Good to know:

- A function of your own that uses `this` is called as `this.busy()`.
- `==` binds tighter than `&`: write `(value & 3) == 1`.
- Outside of the functions there can only be a `const`.
- A chip has either registers, perhaps with `written`, or a script that hears all that goes over the bus.
- A script reads no files and knows no `while`; one that takes too long is stopped. What goes wrong in it is told once, with the
  line of the script, in the **Live** view and as a warning of the test.

## What went over the bus

A test can look at the bytes, and in the **Live** view each chip on a bus has a tab beside the console, **U2 bus**, with a line for each
transfer:

```ecl
test "it asks for the temperature" {
    bus U2 contains "write 48: 00" within 100ms
    bus U2 contains "read 48: 12 00"
}
```

| Line | |
|---|---|
| `write 48: 00` | the microcontroller has sent the byte 00 to the address 48 |
| `read 48: 12 00` | it has got two bytes from there |
| `read 49: no answer` | nobody has that address |
| `write 48: 00 7f refused` | the device did not acknowledge the last byte |
| `write 48: the data line stays low` | there is no pull-up, or something holds the line |
| `90 00 -> 00 5a` | on SPI: what went to the device, and what came from it meanwhile |

All numbers are hexadecimal. Like `console`, each `bus` looks at what came after the text that the last one found, and `when` can wait
for it. Name the device with a model, which has the transfers that are for it, or the microcontroller, which has all that it asks
for. An FPGA has none: name the chip at the other end.

## What a model does not do

- It never holds the clock line of I2C. A measurement takes its time only with a [script](#scripts).
- A voltage in the circuit it knows by `volts("AIN0")` alone, with the name of the pin. It is right for a net with a capacitor only
  when the net is [`analog`](firmware.md#nets-that-are-analog).
- The microcontroller is the one that asks. An RP2040 or RP2350 that itself is the device on the bus is not simulated.
- A mistake in the file, or a pin that the chip does not have, is told at the line `behaviour`.

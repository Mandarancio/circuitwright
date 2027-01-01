# Tutorial: firmware on the board

From an empty project to a button that switches a lamp, with the real firmware tested on the real circuit. It takes about twenty minutes.
Nothing has to be on your desk: the chip, the button and the lamp are simulated.

## 1. The tools

**File > Set up tools…**, then **Firmware**. The guide shows what is missing and the commands that install it: CMake, the Arm toolchain and
the Pico SDK. **Install** runs them, and **Try it** at the end builds the firmware of a small lamp and runs it. Do the same for
**Simulation** and **KiCad**, whose libraries have the Raspberry Pi Pico.

## 2. The circuit

**File > Open or create a project… > New project**, "Electronics only". Replace what is in `main.ecl`:

```ecl
U1 = "MCU_Module:RaspberryPi_Pico"
U1.GND -- GND

# The lamp, with about 2 mA.
R1 = 680
D1 = led
U1.GPIO15 -- lamp -- R1 -- D1.A
D1.K -- GND

# The firmware pulls the key up.
SW1 = button
U1.GPIO14 -- key -- SW1 -- GND
```

The schematic follows as you type. `lamp` and `key` are names of nets; the firmware will use them too. A warning says that `VSYS` is on
nothing: here the Pico has its power from USB, so add `# allow: unconnected` to the end of its line.

## 3. A program for the chip

Open the **Live** view. It has found the Pico and offers **Add firmware**. Press it. The project now has:

- the line `firmware U1 "firmware/build/app.elf"` in the code: the program that runs on `U1`
- `firmware/pins.h`, with `PIN_LAMP` and `PIN_KEY`, from the names of the nets
- `firmware/main.c`, which says `ready` and does nothing else, and its `CMakeLists.txt`

## 4. First the test

Say what the board is to do, before it does. Add this at the end of `main.ecl`:

```ecl
test "each press switches the lamp" {
    console U1 contains "ready" within 1s
    level lamp = low
    press SW1 bounce 3ms
    level lamp = high within 50ms
    current D1 = 2mA +- 40%
    release SW1 bounce 3ms
    run 50ms
    press SW1 bounce 3ms
    level lamp = low within 50ms
    repeat 10
}
```

A real button bounces: it opens and closes some times before it stays. `bounce 3ms` does that, in another way each of the ten times.

## 5. The program

Open `firmware/main.c` and write:

```c
#include <stdio.h>
#include "pico/stdlib.h"
#include "pins.h"

int main() {
    stdio_init_all();
    gpio_init(PIN_LAMP);
    gpio_set_dir(PIN_LAMP, GPIO_OUT);
    gpio_init(PIN_KEY);
    gpio_pull_up(PIN_KEY);
    printf("ready\n");

    bool before = false;
    while (true) {
        bool pressed = !gpio_get(PIN_KEY);
        if (pressed && !before) {
            gpio_xor_mask(1u << PIN_LAMP);
            printf("lamp %s\n", gpio_get_out_level(PIN_LAMP) ? "on" : "off");
        }
        before = pressed;
        // Longer than it bounces.
        sleep_ms(10);
    }
}
```

**Build** in the Live view, or `Ctrl+Shift+B`, builds it. The first time takes a minute, for the SDK is built too.

Press **Run**: the **Tests** view says that all checks pass. Open **plot** beside one to see the bounces on `key`, and `lamp` that
follows once.

To see the test fail, set the pause to `sleep_ms(1)`, build, and run again. Now the program takes some bounces for presses, and the
test tells at which try, and when.

## 6. By hand

`Shift+F5` runs the program live. Press `SW1` in the schematic: `D1` lights up, and the console says `lamp on`. Change the program and press
`Ctrl+F5`: it is built and starts anew on the same circuit.

## Next

- `circuitwright-cli test` runs the same test without a window, for instance [in CI](cli.md).
- [Firmware on the board](firmware.md) has the rest: USB, I2C and SPI, analog inputs, several chips.
- The board: [your first board](getting-started.md) goes on from here.

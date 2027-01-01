// The commands of a wave generator, on a Raspberry Pi Pico: "sine 1000" on the
// serial port, or the button for the next shape. The FPGA makes the wave. It
// gets four bytes over SPI, the shape and how far to go on at each sample, and
// answers with its name.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "hardware/spi.h"
#include "pico/stdlib.h"

enum { ANSWER = 4, SELECT = 5, CLOCK = 6, DATA = 7, KEY = 14 };
enum { RATE = 50000, LOWEST = 1, HIGHEST = 5000 };

static const char *const SHAPES[] = {"off", "sine", "triangle", "square"};
enum { COUNT = sizeof SHAPES / sizeof *SHAPES };

static int shape = 0, hertz = 1000;

static void send(void) {
    uint32_t step = ((uint64_t)hertz << 24) / RATE;
    uint8_t out[4] = {shape, step >> 16, step >> 8, step}, in[4];
    gpio_put(SELECT, 0);
    spi_write_read_blocking(spi0, out, in, 4);
    gpio_put(SELECT, 1);
    if (in[0] != 'W' || in[1] != 1) printf("no answer from the FPGA\n");
    else if (shape) printf("%s, %d Hz\n", SHAPES[shape], hertz);
    else printf("off\n");
}

static void command(char *line) {
    char *name = strtok(line, " "), *number = strtok(NULL, " ");
    if (!name) return;
    int wanted = 0;
    while (wanted < COUNT && strcmp(name, SHAPES[wanted])) wanted++;
    int to = number ? atoi(number) : hertz;
    if (wanted == COUNT) printf("off, sine, triangle or square?\n");
    else if (to < LOWEST || to > HIGHEST) printf("from %d to %d Hz\n", LOWEST, HIGHEST);
    else {
        shape = wanted;
        hertz = to;
        send();
    }
}

int main() {
    stdio_init_all();
    spi_init(spi0, 1000000);
    gpio_set_function(ANSWER, GPIO_FUNC_SPI);
    gpio_set_function(CLOCK, GPIO_FUNC_SPI);
    gpio_set_function(DATA, GPIO_FUNC_SPI);
    gpio_init(SELECT);
    gpio_put(SELECT, 1);
    gpio_set_dir(SELECT, GPIO_OUT);
    gpio_init(KEY);
    gpio_pull_up(KEY);
    printf("ready\n");

    char line[32];
    unsigned length = 0;
    int same = 0;
    bool pressed = false;
    while (true) {
        int got;
        while ((got = getchar_timeout_us(0)) >= 0) {
            if (got == '\n' || got == '\r') {
                line[length] = 0;
                length = 0;
                command(line);
            } else if (length < sizeof line - 1) line[length++] = got;
        }
        // The button counts after 5 ms without a change.
        same = gpio_get(KEY) == pressed ? same + 1 : 0;
        if (same >= 5) {
            pressed = !pressed;
            same = 0;
            if (pressed) {
                shape = (shape + 1) % COUNT;
                send();
            }
        }
        sleep_ms(1);
    }
}

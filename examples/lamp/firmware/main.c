// A lamp with a button, on a Raspberry Pi Pico.
//
// A press turns the lamp on GPIO15 on, dims it, and turns it off again. The
// button on GPIO14 pulls to ground, against the chip's own pull-up, and it
// bounces. Over the serial port "off", "dim" and "on" do the same.
#include <stdio.h>
#include <string.h>
#include "hardware/clocks.h"
#include "hardware/pwm.h"
#include "pico/stdlib.h"

enum { BUTTON = 14, LAMP = 15, TOP = 999 };

static const struct { const char *name; uint16_t level; } modes[] = {
    {"off", 0}, {"dim", 200}, {"on", TOP + 1},
};
static int mode;

static void set(int to) {
    mode = to;
    pwm_set_gpio_level(LAMP, modes[to].level);
    printf("lamp %s\n", modes[to].name);
}

// The button counts once it has been the same for 10 ms.
static bool pressed(void) {
    static bool settled, before;
    static int same;
    bool now = !gpio_get(BUTTON);
    same = now == before ? same + 1 : 0;
    before = now;
    if (same < 10 || now == settled) return false;
    settled = now;
    return now;
}

static void listen(void) {
    static char line[16];
    static unsigned length;
    int key = getchar_timeout_us(0);
    if (key < 0) return;
    if (key != '\n' && key != '\r') {
        if (length < sizeof line - 1) line[length++] = (char)key;
        return;
    }
    line[length] = 0;
    length = 0;
    for (int i = 0; i < 3; i++) {
        if (strcmp(line, modes[i].name) == 0) {
            set(i);
            return;
        }
    }
    if (line[0]) printf("off, dim or on?\n");
}

int main() {
    stdio_init_all();
    gpio_init(BUTTON);
    gpio_pull_up(BUTTON);
    gpio_set_function(LAMP, GPIO_FUNC_PWM);
    pwm_config config = pwm_get_default_config();
    // 1 kHz.
    pwm_config_set_clkdiv(&config, clock_get_hz(clk_sys) / 1e6f);
    pwm_config_set_wrap(&config, TOP);
    pwm_init(pwm_gpio_to_slice_num(LAMP), &config, true);
    printf("ready\n");
    set(0);
    while (true) {
        if (pressed()) set((mode + 1) % 3);
        listen();
        sleep_ms(1);
    }
}

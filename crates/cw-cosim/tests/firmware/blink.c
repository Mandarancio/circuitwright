// A light on GPIO25, on and off every 100 ms. The chip sleeps in between.
#include "pico/stdlib.h"

int main() {
    gpio_init(25);
    gpio_set_dir(25, GPIO_OUT);
    while (true) {
        gpio_xor_mask(1u << 25);
        sleep_ms(100);
    }
}

// Goes wrong when told to: "p" for a panic, "f" for a hard fault.
#include <stdio.h>
#include "pico/stdlib.h"

int main() {
    stdio_init_all();
    puts("ready");
    while (true) {
        int key = getchar_timeout_us(1000);
        if (key == 'p') panic("out of paper");
        if (key == 'f') *(volatile uint32_t *)0xF0000001 = 1;
    }
}

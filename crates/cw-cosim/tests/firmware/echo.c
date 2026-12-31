// What arrives on UART0 goes back in capitals.
#include <ctype.h>
#include <stdio.h>
#include "pico/stdlib.h"

int main() {
    stdio_init_all();
    printf("ready\n");
    while (true) {
        int c = getchar_timeout_us(1000000);
        if (c >= 0) putchar_raw(toupper(c));
    }
}

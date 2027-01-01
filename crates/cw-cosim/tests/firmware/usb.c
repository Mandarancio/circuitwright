// Prints over USB, and answers each line in capitals. `both` is the same
// program with a UART as well.
#include <ctype.h>
#include <stdio.h>
#include "pico/stdio_usb.h"
#include "pico/stdlib.h"

int main() {
    stdio_init_all();
    while (!stdio_usb_connected()) sleep_ms(1);
    printf("ready\n");
    for (int i = 0; i < 3; i++) {
        printf("line %d of a text that is longer than one packet of 64 bytes, by some words\n", i);
        sleep_ms(2);
    }
    while (true) {
        int c = getchar();
        putchar(toupper(c));
        if (c == '\n' || c == '\r') printf("heard\n");
    }
}

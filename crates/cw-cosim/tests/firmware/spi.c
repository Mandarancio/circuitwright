// A chip on SPI0, GPIO16 to 19: writes its register 0x10, and reads that and
// the two bytes from 0x20 on. In mode 0, and then the same in mode 3.
#include <stdio.h>
#include "hardware/spi.h"
#include "hardware/sync.h"
#include "pico/stdlib.h"

static void transfer(const uint8_t *out, uint8_t *in, size_t length) {
    gpio_put(17, 0);
    spi_write_read_blocking(spi0, out, in, length);
    gpio_put(17, 1);
    sleep_us(5);
}

int main() {
    stdio_init_all();
    gpio_init(17);
    gpio_put(17, 1);
    gpio_set_dir(17, GPIO_OUT);
    spi_init(spi0, 4000000);
    for (int pin = 16; pin < 20; pin++) if (pin != 17) gpio_set_function(pin, GPIO_FUNC_SPI);
    for (int mode = 0; mode < 4; mode += 3) {
        spi_set_format(spi0, 8, mode >> 1, mode & 1, SPI_MSB_FIRST);
        uint8_t in[3];
        transfer((uint8_t[]){0x10, 0x5A + mode}, in, 2);
        transfer((uint8_t[]){0x90, 0}, in, 2);
        printf("mode %d: %02x", mode, in[1]);
        transfer((uint8_t[]){0xA0, 0, 0}, in, 3);
        printf(" %02x%02x\n", in[1], in[2]);
    }
    while (true) __wfi();
}

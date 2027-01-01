// Talks to device.c, another microcontroller that is the device on I2C0 and on
// SPI0: writes into its memory and reads that, and swaps words with it.
#include <stdio.h>
#include "hardware/i2c.h"
#include "hardware/spi.h"
#include "pico/stdlib.h"

static void read_at(uint8_t place, size_t length) {
    uint8_t in[4] = {0};
    int sent = i2c_write_blocking(i2c0, 0x42, &place, 1, true);
    int read = i2c_read_blocking(i2c0, 0x42, in, length, false);
    printf("at %d: %d %d", place, sent, read);
    for (size_t n = 0; n < length; n++) printf(" %02x", in[n]);
    printf("\n");
}

int main() {
    stdio_init_all();
    i2c_init(i2c0, 400000);
    for (int pin = 4; pin < 6; pin++) {
        gpio_set_function(pin, GPIO_FUNC_I2C);
        gpio_pull_up(pin);
    }
    gpio_init(17);
    gpio_put(17, 1);
    gpio_set_dir(17, GPIO_OUT);
    spi_init(spi0, 250000);
    spi_set_format(spi0, 8, 1, 1, SPI_MSB_FIRST);
    for (int pin = 16; pin < 20; pin++) if (pin != 17) gpio_set_function(pin, GPIO_FUNC_SPI);
    // Until the other is ready.
    sleep_ms(10);
    uint8_t byte;
    printf("nobody: %d\n", i2c_read_blocking(i2c0, 0x43, &byte, 1, false) < 0);
    i2c_write_blocking(i2c0, 0x42, (uint8_t[]){3, 0x11, 0xee, 0x42}, 4, false);
    read_at(3, 3);
    read_at(8, 3);
    read_at(4, 1);
    uint8_t in[4];
    gpio_put(17, 0);
    spi_write_read_blocking(spi0, (uint8_t[]){0x10, 0x7f, 0x00, 0xfe}, in, 4);
    gpio_put(17, 1);
    printf("swapped %02x %02x %02x %02x\n", in[0], in[1], in[2], in[3]);
    // With time for a device that answers by its program.
    gpio_put(17, 0);
    for (int n = 0; n < 4; n++) {
        sleep_us(50);
        spi_write_read_blocking(spi0, (uint8_t[]){0x10, 0x7f, 0x00, 0xfe} + n, in + n, 1);
    }
    gpio_put(17, 1);
    printf("slowly %02x %02x %02x %02x\n", in[0], in[1], in[2], in[3]);
    while (true) sleep_ms(100);
}

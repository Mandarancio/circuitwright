// The device that ask.c talks to: on I2C0 at 0x42, GPIO4 and 5, a memory whose
// place is written first, and on SPI0, GPIO16 to 19, in mode 3, each word that
// has come plus one.
#include <stdio.h>
#include "hardware/i2c.h"
#include "hardware/spi.h"
#include "pico/i2c_slave.h"
#include "pico/stdlib.h"

static uint8_t memory[16] = {[8] = 0x80, 0x01, 0xff};
static volatile uint8_t place, count;
static volatile bool is_placed, is_over;

static void serve(i2c_inst_t *i2c, i2c_slave_event_t event) {
    switch (event) {
    case I2C_SLAVE_RECEIVE:
        if (is_placed) {
            memory[place++ % 16] = i2c_read_byte_raw(i2c);
            count++;
        } else {
            place = i2c_read_byte_raw(i2c);
            is_placed = true;
        }
        break;
    case I2C_SLAVE_REQUEST:
        i2c_write_byte_raw(i2c, memory[place++ % 16]);
        break;
    case I2C_SLAVE_FINISH:
        is_placed = false;
        if (count > 0) is_over = true;
        count = 0;
        break;
    }
}

int main() {
    stdio_init_all();
    i2c_init(i2c0, 400000);
    for (int pin = 4; pin < 6; pin++) {
        gpio_set_function(pin, GPIO_FUNC_I2C);
        gpio_pull_up(pin);
    }
    i2c_slave_init(i2c0, 0x42, serve);
    spi_init(spi0, 1000000);
    spi_set_slave(spi0, true);
    spi_set_format(spi0, 8, 1, 1, SPI_MSB_FIRST);
    for (int pin = 16; pin < 20; pin++) gpio_set_function(pin, GPIO_FUNC_SPI);
    spi_get_hw(spi0)->dr = 0xa5;
    while (true) {
        if (spi_is_readable(spi0)) spi_get_hw(spi0)->dr = (spi_get_hw(spi0)->dr + 1) & 0xff;
        if (is_over) {
            is_over = false;
            printf("got %02x%02x%02x\n", memory[3], memory[4], memory[5]);
        }
    }
}

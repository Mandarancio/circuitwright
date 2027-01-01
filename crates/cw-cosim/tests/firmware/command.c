// Asks a sensor at 0x44 of I2C0, GPIO4 and 5, for a measurement, and tries to
// read it until it is done.
#include <stdio.h>
#include "hardware/i2c.h"
#include "hardware/sync.h"
#include "pico/stdlib.h"

int main() {
    stdio_init_all();
    i2c_init(i2c0, 400000);
    gpio_set_function(4, GPIO_FUNC_I2C);
    gpio_set_function(5, GPIO_FUNC_I2C);
    gpio_pull_up(4);
    gpio_pull_up(5);
    uint8_t measure[2] = {0x24, 0x00}, got[6];
    int sent = i2c_write_blocking(i2c0, 0x44, measure, 2, false);
    absolute_time_t begun = get_absolute_time();
    while (i2c_read_blocking(i2c0, 0x44, got, 6, false) != 6) sleep_ms(1);
    int ms = absolute_time_diff_us(begun, get_absolute_time()) / 1000;
    printf("sent %d, after %d ms: %02x%02x %02x\n", sent, ms, got[0], got[1], got[2]);
    while (true) __wfi();
}

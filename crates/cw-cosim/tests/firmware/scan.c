// Who is on the bus of I2C0, GPIO4 and 5? Then two bytes of whoever is at 0x48.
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
    for (int address = 8; address < 0x78; address++) {
        uint8_t byte;
        if (i2c_read_blocking(i2c0, address, &byte, 1, false) == 1) printf("found %02x\n", address);
    }
    uint8_t reg = 0, got[2];
    int sent = i2c_write_blocking(i2c0, 0x48, &reg, 1, true);
    int read = i2c_read_blocking(i2c0, 0x48, got, 2, false);
    printf("sent %d read %d\n", sent, read);
    if (read == 2) printf("%02x%02x\n", got[0], got[1]);
    while (true) __wfi();
}

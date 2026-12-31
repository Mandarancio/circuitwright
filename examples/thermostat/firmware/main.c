// A thermostat on a Raspberry Pi Pico: reads a TMP102 ten times a second and
// switches the heater on GPIO15 on below 20 degrees and off above 22.
#include <stdio.h>
#include "hardware/i2c.h"
#include "pico/stdlib.h"

enum { SDA = 4, SCL = 5, HEATER = 15, SENSOR = 0x48 };

// In sixteenths of a degree. False: the sensor does not answer.
static bool measure(int *sixteenths) {
    uint8_t reg = 0, got[2];
    if (i2c_write_blocking(i2c0, SENSOR, &reg, 1, true) != 1) return false;
    if (i2c_read_blocking(i2c0, SENSOR, got, 2, false) != 2) return false;
    *sixteenths = (int16_t)(got[0] << 8 | got[1]) >> 4;
    return true;
}

int main() {
    stdio_init_all();
    gpio_init(HEATER);
    gpio_set_dir(HEATER, GPIO_OUT);
    i2c_init(i2c0, 100000);
    gpio_set_function(SDA, GPIO_FUNC_I2C);
    gpio_set_function(SCL, GPIO_FUNC_I2C);
    printf("ready\n");
    bool heats = false;
    int last = 1 << 16;
    while (true) {
        int now;
        if (!measure(&now)) {
            // Better cold than on fire.
            heats = false;
            if (last != 1 << 17) printf("no sensor\n");
            last = 1 << 17;
        } else {
            if (now < 20 * 16) heats = true;
            if (now > 22 * 16) heats = false;
            if (now != last) printf("%.1f C, heater %s\n", now / 16.0, heats ? "on" : "off");
            last = now;
        }
        gpio_put(HEATER, heats);
        sleep_ms(100);
    }
}

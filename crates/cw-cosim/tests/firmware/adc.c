// A filter on a PWM, read back: says what the converter has at GPIO26, as it
// is asked for one by one and as it runs free at 1 kHz. Then it holds the
// filter at half the supply by what it reads.
#include <stdio.h>
#include "hardware/adc.h"
#include "hardware/clocks.h"
#include "hardware/pwm.h"
#include "pico/stdlib.h"

int main() {
    stdio_init_all();
    adc_init();
    adc_gpio_init(26);
    adc_select_input(0);
    gpio_set_function(2, GPIO_FUNC_PWM);
    uint slice = pwm_gpio_to_slice_num(2);
    pwm_set_clkdiv(slice, clock_get_hz(clk_sys) / 1e7f);
    pwm_set_wrap(slice, 999);  // 10 kHz
    pwm_set_gpio_level(2, 250);
    pwm_set_enabled(slice, true);
    printf("first %d\n", adc_read());
    sleep_ms(20);
    printf("quarter %d\n", adc_read());
    adc_set_clkdiv(48000 - 1);
    adc_fifo_setup(true, false, 1, false, false);
    uint64_t start = time_us_64();
    adc_run(true);
    uint sum = 0;
    for (int i = 0; i < 10; i++) sum += adc_fifo_get_blocking();
    adc_run(false);
    printf("mean %u in %u us\n", sum / 10, (uint)(time_us_64() - start));
    adc_fifo_setup(false, false, 0, false, false);
    adc_fifo_drain();
    int level = 250;
    for (int i = 0; i < 200; i++) {
        int error = 2048 - adc_read();
        level += error / 64 + (error > 0) - (error < 0);
        pwm_set_gpio_level(2, level);
        sleep_us(500);
    }
    printf("held %d by %d\n", adc_read(), level);
    adc_set_temp_sensor_enabled(true);
    adc_select_input(4);
    printf("inside %d\n", adc_read());
    while (true) tight_loop_contents();
}

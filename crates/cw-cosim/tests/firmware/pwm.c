// 1 kHz on GPIO15, a quarter of the time high; the same inverted on GPIO14.
#include "hardware/clocks.h"
#include "hardware/pwm.h"
#include "hardware/sync.h"
#include "pico/stdlib.h"

int main() {
    gpio_set_function(14, GPIO_FUNC_PWM);
    gpio_set_function(15, GPIO_FUNC_PWM);
    uint slice = pwm_gpio_to_slice_num(15);
    pwm_config config = pwm_get_default_config();
    pwm_config_set_clkdiv(&config, clock_get_hz(clk_sys) / 1e6f);
    pwm_config_set_wrap(&config, 999);
    pwm_config_set_output_polarity(&config, true, false);
    pwm_init(slice, &config, true);
    pwm_set_both_levels(slice, 250, 250);
    while (true) __wfi();
}

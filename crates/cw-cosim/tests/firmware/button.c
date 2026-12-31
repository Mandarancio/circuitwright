// A button on GPIO14 to ground, with the chip's own pull-up, by interrupt.
// Each press turns the light on GPIO25 over. Edges within 20 ms of the last
// one are the contact that bounces.
#include <stdio.h>
#include "hardware/sync.h"
#include "pico/stdlib.h"

static volatile uint32_t presses;
static uint64_t last;

static void edge(uint pin, uint32_t events) {
    uint64_t now = time_us_64();
    bool settled = now - last > 20000;
    last = now;
    if (settled && (events & GPIO_IRQ_EDGE_FALL)) {
        presses++;
        gpio_xor_mask(1u << 25);
    }
}

int main() {
    stdio_init_all();
    gpio_init(25);
    gpio_set_dir(25, GPIO_OUT);
    gpio_init(14);
    gpio_pull_up(14);
    gpio_set_irq_enabled_with_callback(14, GPIO_IRQ_EDGE_FALL | GPIO_IRQ_EDGE_RISE, true, edge);
    printf("ready\n");
    uint32_t told = 0;
    while (true) {
        __wfi();
        while (told != presses) printf("press %u\n", (unsigned)++told);
    }
}

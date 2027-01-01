// What tests/debug.rs looks into with a debugger: a function that is called
// over and over, variables, and on a Pico the second core at work.
#ifdef PICO_ON_DEVICE
#include "pico/multicore.h"
#include "pico/stdlib.h"
#endif

struct point {
    int x, y;
};

volatile int total;
volatile unsigned turns;
volatile struct point place = {3, 4};

__attribute__((noinline)) int add(int step) {
    total += step;
    return total;
}

__attribute__((noinline)) void turn(void) {
    turns++;
}

static void other(void) {
    while (1) {
        turn();
    }
}

int main(void) {
#ifdef PICO_ON_DEVICE
    multicore_launch_core1(other);
#else
    (void)other;
#endif
    for (int step = 1;; step++) {
        place.x = add(step);
        for (volatile int wait = 0; wait < 50; wait++) {
        }
    }
}

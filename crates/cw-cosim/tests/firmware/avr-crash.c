/* Goes to where there is no program any more. */
#include <avr/io.h>

int main(void) {
    DDRD = 1 << 7;
    PORTD = 1 << 7;
    ((void (*)(void))0x3fff)();
}

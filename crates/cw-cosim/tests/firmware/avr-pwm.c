/* As analogWrite of an Arduino: a quarter of the time high, by a timer alone. */
#include <avr/io.h>

int main(void) {
    DDRD = 1 << 6;
    OCR0A = 63;
    TCCR0A = 1 << COM0A1 | 1 << WGM01 | 1 << WGM00;
    TCCR0B = 1 << CS01 | 1 << CS00;
    while (1) {}
}

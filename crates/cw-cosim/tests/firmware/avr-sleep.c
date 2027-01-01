/* Sleeps until the button is pressed, and toggles the light each time. */
#include <avr/interrupt.h>
#include <avr/io.h>
#include <avr/sleep.h>

ISR(PCINT2_vect) {
    if (!(PIND & 1 << 5)) PORTD ^= 1 << 7;
}

int main(void) {
    DDRD = 1 << 7;
    PORTD = 1 << 5;
    PCICR = 1 << PCIE2;
    PCMSK2 = 1 << PCINT21;
    set_sleep_mode(SLEEP_MODE_PWR_DOWN);
    sei();
    while (1) sleep_mode();
}

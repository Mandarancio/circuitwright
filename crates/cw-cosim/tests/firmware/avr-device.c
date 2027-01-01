/* The device that ask.c talks to, as device.c, on an AVR: on I2C at 0x42 a
   memory whose place is written first, and on SPI, in mode 3, each word that has
   come plus one. That may be too late for a controller that leaves no pause,
   which then gets its own word again. */
#include <avr/interrupt.h>
#include <avr/io.h>
#ifdef __AVR_ATmega328PB__
#define TWCR TWCR0
#define TWSR TWSR0
#define TWBR TWBR0
#define TWDR TWDR0
#define TWAR TWAR0
#define SPCR SPCR0
#define SPSR SPSR0
#define SPDR SPDR0
#undef TWI_vect
#define TWI_vect TWI0_vect
#undef SPI_STC_vect
#define SPI_STC_vect SPI0_STC_vect
#endif

#if defined(UCSR0A)
#define STATUS UCSR0A
#define CONTROL UCSR0B
#define RATE UBRR0L
#define DATA UDR0
#elif defined(UCSR1A)
#define STATUS UCSR1A
#define CONTROL UCSR1B
#define RATE UBRR1L
#define DATA UDR1
#else
#define STATUS UCSRA
#define CONTROL UCSRB
#define RATE UBRRL
#define DATA UDR
#endif
/* MISO. */
#if defined(__AVR_ATmega8__) || defined(__AVR_ATmega48P__) || defined(__AVR_ATmega88P__) || defined(__AVR_ATmega168P__) || defined(__AVR_ATmega328P__) || defined(__AVR_ATmega328PB__)
enum { OUT = 4 };
#elif defined(PORTF)
enum { OUT = 3 };
#else
enum { OUT = 6 };
#endif
enum { TX = 3, FREE = 5 };

static volatile uint8_t memory[16] = {[8] = 0x80, 0x01, 0xff};
static volatile uint8_t place, count, is_placed, is_over;

ISR(TWI_vect) {
    switch (TWSR & 0xf8) {
    case 0x80:
        if (is_placed) {
            memory[place++ % 16] = TWDR;
            count++;
        } else {
            place = TWDR;
            is_placed = 1;
        }
        break;
    case 0xa8:
    case 0xb8:
        TWDR = memory[place++ % 16];
        break;
    case 0xa0:
        is_placed = 0;
        if (count) is_over = 1;
        count = 0;
        break;
    }
    TWCR = 1 << TWINT | 1 << TWEA | 1 << TWEN | 1 << TWIE;
}

ISR(SPI_STC_vect) { SPDR = SPDR + 1; }

static void say(char c) {
    while (!(STATUS & 1 << FREE)) {}
    DATA = c;
}

static void hex(uint8_t byte) {
    say("0123456789abcdef"[byte >> 4]);
    say("0123456789abcdef"[byte & 15]);
}

int main(void) {
    RATE = 12;
    CONTROL = 1 << TX;
    TWAR = 0x42 << 1;
    TWCR = 1 << TWEA | 1 << TWEN | 1 << TWIE;
    DDRB |= 1 << OUT;
    SPCR = 1 << SPE | 1 << SPIE | 1 << CPOL | 1 << CPHA;
    SPDR = 0xa5;
    sei();
    for (;;) {
        if (is_over) {
            is_over = 0;
            for (const char* all = "got "; *all; all++) say(*all);
            for (uint8_t at = 3; at < 6; at++) hex(memory[at]);
            say('\n');
        }
    }
}

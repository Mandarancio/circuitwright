/* What an AVR has to do right before it is offered: a light that blinks by a
   timer's interrupt, a button, an echo over the serial port by interrupt, and
   on a letter a reading over I2C, SPI or of the analog converter.
   It is built for each chip, with a clock of 8 MHz. */
#include <avr/interrupt.h>
#include <avr/io.h>
#if defined(__AVR_ATmega328PB__) && defined(SECOND)
/* The other of each of its buses. */
#define TWCR TWCR1
#define TWSR TWSR1
#define TWBR TWBR1
#define TWDR TWDR1
#define SPCR SPCR1
#define SPSR SPSR1
#define SPDR SPDR1
#define STATUS UCSR1A
#define CONTROL UCSR1B
#define RATE UBRR1L
#define DATA UDR1
#define HEARD USART1_RX_vect
#elif defined(__AVR_ATmega328PB__)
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

/* The older ones and those with several ports call things differently. */
#if defined(STATUS)
#elif defined(UCSR0A)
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
#if defined(HEARD)
#elif defined(USART_RX_vect)
#define HEARD USART_RX_vect
#elif defined(USART0_RX_vect)
#define HEARD USART0_RX_vect
#elif defined(USART1_RX_vect)
#define HEARD USART1_RX_vect
#else
#define HEARD USART_RXC_vect
#endif
#ifndef TIMSK1
#define TIMSK1 TIMSK
#endif
/* SS, MOSI and SCK. */
#ifdef SECOND
enum { SELECT = 2, OUT = 3, CHANNEL = 2 };
#define BUS PORTE
#define BUS_DDR DDRE
#else
enum { CHANNEL = 0 };
#define BUS PORTB
#define BUS_DDR DDRB
#endif
#if defined(SECOND)
#elif defined(__AVR_ATmega8__) || defined(__AVR_ATmega48P__) || defined(__AVR_ATmega88P__) || defined(__AVR_ATmega168P__) || defined(__AVR_ATmega328P__) || defined(__AVR_ATmega328PB__)
enum { SELECT = 2, OUT = 3, CLOCK = 5 };
#elif defined(PORTF)
enum { SELECT = 0, OUT = 2, CLOCK = 1 };
#else
enum { SELECT = 4, OUT = 5, CLOCK = 7 };
#endif
enum { BLINK = 4, KEY = 5, LIGHT = 7, HEARS = 7, RX = 4, TX = 3, FREE = 5 };

static volatile char heard;

ISR(TIMER1_COMPA_vect) { PORTD ^= 1 << BLINK; }

ISR(HEARD) { heard = DATA; }

static void say(char c) {
    while (!(STATUS & 1 << FREE)) {}
    DATA = c;
}

static void text(const char* all) {
    while (*all) say(*all++);
}

static void hex(uint8_t byte) {
    say("0123456789abcdef"[byte >> 4]);
    say("0123456789abcdef"[byte & 15]);
}

/* One step on I2C; gives the state after it. */
static uint8_t step(uint8_t what) {
    TWCR = 1 << TWINT | 1 << TWEN | what;
    while (!(TWCR & 1 << TWINT)) {}
    return TWSR & 0xf8;
}

static uint8_t send(uint8_t byte) {
    TWDR = byte;
    return step(0);
}

static void stop(void) {
    TWCR = 1 << TWINT | 1 << TWEN | 1 << TWSTO;
    while (TWCR & 1 << TWSTO) {}
}

static void temperature(void) {
    TWBR = 32;
    step(1 << TWSTA);
    hex(send(0x49 << 1));
    stop();
    step(1 << TWSTA);
    send(0x48 << 1);
    send(0);
    hex(step(1 << TWSTA));
    send(0x48 << 1 | 1);
    step(1 << TWEA);
    hex(TWDR);
    step(0);
    hex(TWDR);
    stop();
}

static uint8_t swap(uint8_t byte) {
    SPDR = byte;
    while (!(SPSR & 1 << SPIF)) {}
    return SPDR;
}

static void registers(void) {
    SPCR = 1 << SPE | 1 << MSTR | 1 << SPR0;
    BUS &= ~(1 << SELECT);
    swap(0x10);
    swap(0x5a);
    BUS |= 1 << SELECT;
    BUS &= ~(1 << SELECT);
    swap(0xa0);
    hex(swap(0));
    hex(swap(0));
    BUS |= 1 << SELECT;
}

static void volts(void) {
    ADMUX = 1 << REFS0 | CHANNEL;
    ADCSRA = 1 << ADEN | 1 << ADSC | 6;
    while (ADCSRA & 1 << ADSC) {}
    uint16_t seen = ADC;
    hex(seen >> 8);
    hex(seen);
}

int main(void) {
    DDRD = 1 << BLINK | 1 << LIGHT;
    BUS |= 1 << SELECT;
    BUS_DDR |= 1 << SELECT | 1 << OUT;
#ifdef SECOND
    DDRC |= 1 << 1;
#else
    DDRB |= 1 << CLOCK;
#endif
    PORTD = 1 << KEY;
    /* Every 10 ms: a clock of 1 MHz up to 9999. */
    OCR1A = 9999;
    TCCR1B = 1 << WGM12 | 1 << CS11;
    TIMSK1 |= 1 << OCIE1A;
    RATE = 12;
    CONTROL = 1 << HEARS | 1 << RX | 1 << TX;
    sei();
    text("ready\n");
    while (1) {
        if (PIND & 1 << KEY) PORTD &= ~(1 << LIGHT);
        else PORTD |= 1 << LIGHT;
        char now = heard;
        if (!now) continue;
        heard = 0;
        if (now == 't') temperature();
        else if (now == 's') registers();
        else if (now == 'v') volts();
        else say(now);
        if (now == 't' || now == 's' || now == 'v') say('\n');
    }
}

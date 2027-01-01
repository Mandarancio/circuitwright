/* The same for the small AVRs, whose USI the program has to lead itself. Most
   have no serial port, so what they have read they write to a register of the
   device. Built three times for each chip, with a clock of 8 MHz: PINS for
   lights and a button, TWI and SPI for the two buses. */
#define F_CPU 8000000UL
#include <avr/interrupt.h>
#include <avr/io.h>
#include <util/delay.h>

#if defined(__AVR_ATtiny25__) || defined(__AVR_ATtiny45__) || defined(__AVR_ATtiny85__)
#define PORT PORTB
#define DDR DDRB
#define PIN PINB
enum { DATA = 0, OUT = 1, CLOCK = 2, SELECT = 3, ANALOG = 2, BLINK = 4, KEY = 3, LIGHT = 1 };
#elif defined(__AVR_ATtiny24__) || defined(__AVR_ATtiny44__) || defined(__AVR_ATtiny84__)
#define PORT PORTA
#define DDR DDRA
#define PIN PINA
#define TIMSK TIMSK0
#define TIMER0_COMPA_vect TIM0_COMPA_vect
enum { DATA = 6, OUT = 5, CLOCK = 4, SELECT = 3, ANALOG = 0, BLINK = 1, KEY = 2, LIGHT = 7 };
#else
#define PORT PORTB
#define DDR DDRB
#define PIN PINB
#define HAS_SERIAL
enum { DATA = 5, OUT = 6, CLOCK = 7, SELECT = 0, BLINK = 1, KEY = 2, LIGHT = 3 };
#endif

#ifdef PINS
#ifdef HAS_SERIAL
static volatile char heard;
ISR(USART_RX_vect) { heard = UDR; }

static void say(char c) {
    while (!(UCSRA & 1 << UDRE)) {}
    UDR = c;
}
#endif

ISR(TIMER0_COMPA_vect) {
    static uint8_t thousandths;
    if (++thousandths < 10) return;
    thousandths = 0;
    PORT ^= 1 << BLINK;
}

int main(void) {
    DDR = 1 << BLINK | 1 << LIGHT;
    PORT = 1 << KEY;
    /* Every 1 ms: a clock of 125 kHz up to 124. */
    OCR0A = 124;
    TCCR0A = 1 << WGM01;
    TCCR0B = 1 << CS01 | 1 << CS00;
    TIMSK |= 1 << OCIE0A;
#ifdef HAS_SERIAL
    UBRRL = 12;
    UCSRB = 1 << RXCIE | 1 << RXEN | 1 << TXEN;
    for (const char* all = "ready\n"; *all; all++) say(*all);
#endif
    sei();
    for (;;) {
        if (PIN & 1 << KEY) PORT &= ~(1 << LIGHT);
        else PORT |= 1 << LIGHT;
#ifdef HAS_SERIAL
        if (heard) say(heard);
        heard = 0;
#endif
    }
}
#endif

#ifdef TWI
/* As in Microchip's AVR310. */
static uint8_t clock_out(uint8_t bits) {
    USISR = 1 << USISIF | 1 << USIOIF | 1 << USIPF | (16 - 2 * bits);
    do {
        _delay_us(5);
        USICR = 1 << USIWM1 | 1 << USICS1 | 1 << USICLK | 1 << USITC;
        while (!(PIN & 1 << CLOCK)) {}
        _delay_us(4);
        USICR = 1 << USIWM1 | 1 << USICS1 | 1 << USICLK | 1 << USITC;
    } while (!(USISR & 1 << USIOIF));
    _delay_us(5);
    const uint8_t came = USIDR;
    USIDR = 0xff;
    DDR |= 1 << DATA;
    return came;
}

static void start(void) {
    PORT |= 1 << CLOCK;
    while (!(PIN & 1 << CLOCK)) {}
    _delay_us(5);
    PORT &= ~(1 << DATA);
    _delay_us(4);
    PORT &= ~(1 << CLOCK);
    PORT |= 1 << DATA;
}

static void stop(void) {
    PORT &= ~(1 << DATA);
    PORT |= 1 << CLOCK;
    while (!(PIN & 1 << CLOCK)) {}
    _delay_us(4);
    PORT |= 1 << DATA;
    _delay_us(5);
}

/* Gives 1 if nobody has answered. */
static uint8_t send(uint8_t byte) {
    USIDR = byte;
    clock_out(8);
    DDR &= ~(1 << DATA);
    return clock_out(1) & 1;
}

static uint8_t receive(uint8_t is_last) {
    DDR &= ~(1 << DATA);
    const uint8_t came = clock_out(8);
    USIDR = is_last ? 0xff : 0;
    clock_out(1);
    return came;
}

static void note(uint8_t at, uint8_t value) {
    start();
    send(0x48 << 1);
    send(at);
    send(value);
    stop();
}

int main(void) {
    PORT |= 1 << DATA | 1 << CLOCK;
    DDR |= 1 << DATA | 1 << CLOCK;
    USIDR = 0xff;
    USICR = 1 << USIWM1 | 1 << USICS1 | 1 << USICLK;
    start();
    const uint8_t nobody = send(0x49 << 1);
    stop();
    start();
    send(0x48 << 1);
    send(0);
    start();
    send(0x48 << 1 | 1);
    const uint8_t high = receive(0), low = receive(1);
    stop();
    note(0x10, nobody);
    note(0x11, high);
    note(0x12, low);
    for (;;) {}
}
#endif

#ifdef SPI
static uint8_t swap(uint8_t byte) {
    USIDR = byte;
    USISR = 1 << USIOIF;
    do USICR = 1 << USIWM0 | 1 << USICS1 | 1 << USICLK | 1 << USITC;
    while (!(USISR & 1 << USIOIF));
    return USIDR;
}

/* By strobes alone, as quick as it goes. */
static uint8_t quick(uint8_t byte) {
    const uint8_t low = 1 << USIWM0 | 1 << USITC, high = 1 << USIWM0 | 1 << USITC | 1 << USICLK;
    USIDR = byte;
    for (uint8_t n = 0; n < 8; n++) {
        USICR = low;
        USICR = high;
    }
    return USIDR;
}

static void note(uint8_t at, uint8_t value) {
    PORT &= ~(1 << SELECT);
    swap(at);
    swap(value);
    PORT |= 1 << SELECT;
}

int main(void) {
    PORT |= 1 << SELECT;
    DDR |= 1 << SELECT | 1 << OUT | 1 << CLOCK;
    note(0x10, 0x5a);
    PORT &= ~(1 << SELECT);
    swap(0xa0);
    const uint8_t one = swap(0), two = quick(0);
    PORT |= 1 << SELECT;
    note(0x11, one);
    note(0x12, two);
#ifdef ADMUX
    ADMUX = ANALOG;
    ADCSRA = 1 << ADEN | 1 << ADSC | 6;
    while (ADCSRA & 1 << ADSC) {}
    const uint16_t seen = ADC;
    note(0x13, seen >> 8);
    note(0x14, seen);
#endif
    for (;;) {}
}
#endif

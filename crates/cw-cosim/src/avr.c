// Runs the program of an AVR for Circuitwright, by simavr, and speaks to it
// over stdin and stdout. All numbers are little-endian, all times in
// picoseconds. What goes over a bus is told byte by byte: the other side
// makes levels of it and says when it is through, and what came back.
//
// The arguments are the chip, its clock in hertz, and the millivolts at VCC,
// AVCC and AREF. The flash comes first on stdin, after its length.
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "sim_avr.h"
#include "sim_core.h"
#include "avr_adc.h"
#include "avr_ioport.h"
#include "avr_spi.h"
#include "avr_twi.h"
#include "avr_uart.h"
#include "avr_usi.h"
#include "avr_watchdog.h"

#define UARTS 4
#define PARTS 2
#define PORTS 12
#define SECOND 1000000000000ULL

typedef unsigned __int128 Bits;

// Something that one side tells the other.
typedef struct __attribute__((packed)) {
    uint8_t what, unit;
    uint16_t value;
    uint32_t more;
} Word;

// How a bus is set up. `cycles` is the time of a bit, none when it is off.
typedef struct __attribute__((packed)) {
    uint32_t cycles;
    uint8_t flags, bits;
    uint16_t unused;
} Bus;

typedef struct {
    avr_twi_t* of;
    // What is on the wires: 'S', 'W', 'R' or 'P', or nothing.
    uint8_t busy, status;
    uint8_t reads, acknowledges, holds;
    // As a device: whether another one has called it, and waits for it.
    uint8_t serves, waits;
    // What it is to hear once the program is through with what was before.
    char later;
    int value;
} Twi;

static avr_t* avr;
static avr_ioport_t* ports[PORTS];
static avr_uart_t* uarts[UARTS];
static avr_spi_t* spis[PARTS];
static uint8_t spi_busy[PARTS];
static Twi twis[PARTS];
static avr_adc_t* adc;
static int32_t volts[2];
static void (*core_reset)(avr_t*);

static uint64_t hertz, base;
static Bits driven, high, up;
static int dirty, stop;
static Word words[64];
static int count;
static char trouble[200];

static void usi_look(void);
static void usi_pins(Bits* is_driven, Bits* is_high, Bits* is_up);

static uint64_t now(void) { return base + (uint64_t)((Bits)avr->cycle * SECOND / hertz); }

// The instruction that is being done is the last one for now.
static void halt(void) {
    stop = 1;
    avr->run_cycle_count = 1;
}

static void tell(char what, int unit, int value, uint32_t more) {
    if (count < 64) words[count++] = (Word){(uint8_t)what, (uint8_t)unit, (uint16_t)value, more};
    halt();
}

static void look(void) {
    Bits is_driven = 0, is_high = 0, is_up = 0;
    usi_look();
    for (int n = 0; n < PORTS; n++) {
        const avr_ioport_t* port = ports[n];
        if (!port) continue;
        const uint8_t out = avr->data[port->r_ddr], level = avr->data[port->r_port];
        is_driven |= (Bits)out << (8 * n);
        is_high |= (Bits)(out & level) << (8 * n);
        if (!port->pud.reg || !avr_regbit_get(avr, port->pud)) is_up |= (Bits)(uint8_t)(~out & level) << (8 * n);
    }
    usi_pins(&is_driven, &is_high, &is_up);
    if (is_driven != driven || is_high != high || is_up != up) stop = 1;
    driven = is_driven, high = is_high, up = is_up;
    dirty = 0;
}

static void on_port(struct avr_irq_t* irq, uint32_t value, void* param) {
    dirty = 1;
    avr->run_cycle_count = 1;
}

// UART

// The older chips have the frame and the upper bits of the rate at one place,
// and the highest bit of what is written tells which it is.
static uint8_t frame = 0x86, upper;

static int is_shared(const avr_uart_t* p) { return p->r_ucsrc && p->ubrrh.reg == p->r_ucsrc; }

static void uart_frame(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    if (v & 0x80) frame = v;
    else upper = v & 15;
    avr->data[addr] = frame;
}

static Bus uart_bus(const avr_uart_t* p) {
    const int sends = avr_regbit_get(avr, p->txen), hears = avr_regbit_get(avr, p->rxen);
    if (!sends && !hears) return (Bus){0};
    static const int data[] = {5, 6, 7, 8, 8, 8, 8, 9};
    const int old = is_shared(p), set = old ? frame : avr->data[p->r_ucsrc], parity = set >> 4 & 3;
    const uint32_t rate = avr_regbit_get(avr, p->ubrrl) | (old ? upper : avr_regbit_get(avr, p->ubrrh)) << 8;
    return (Bus){(rate + 1) * (avr_regbit_get(avr, p->u2x) ? 8 : 16),
        (uint8_t)(sends | hears << 1 | (parity > 1) << 2 | (parity == 3) << 3 | (set >> 3 & 1) << 4),
        (uint8_t)data[(set >> 1 & 3) | avr_regbit_get(avr, p->ucsz2) << 2]};
}

static uint32_t uart_time(const avr_uart_t* p) {
    const Bus bus = uart_bus(p);
    return bus.cycles * (1 + bus.bits + (bus.flags >> 2 & 1) + (bus.flags & 16 ? 2 : 1));
}

static void on_send(struct avr_irq_t* irq, uint32_t value, void* param) {
    const int n = (int)(intptr_t)param;
    // simavr counts a bit too much.
    uarts[n]->cycles_per_byte = uart_time(uarts[n]);
    tell('U', n, value & 0xff, 0);
}

static void hear(avr_uart_t* p, uint8_t byte) {
    // It is through already, and not only begun.
    p->cycles_per_byte = 1;
    avr_raise_irq(p->io.irq + UART_IRQ_INPUT, byte);
    p->cycles_per_byte = uart_time(p);
}

// SPI. simavr's own is through at once, whatever the wires say.

static Bus spi_bus(const avr_spi_t* p) {
    if (!avr_regbit_get(avr, p->spe)) return (Bus){0};
    static const uint8_t slow[] = {4, 16, 64, 128};
    const uint8_t control = avr->data[p->r_spcr];
    const uint32_t cycles = slow[control & 3] >> (avr_regbit_get(avr, p->spr[2]) ? 1 : 0);
    if (!avr_regbit_get(avr, p->mstr)) return (Bus){4, (uint8_t)(16 | (control >> 3 & 1) << 1 | (control >> 2 & 1) << 2 | (control >> 5 & 1) << 3), 8};
    // At rest high, taken at the second edge, the last bit first.
    return (Bus){cycles, (uint8_t)(1 | (control >> 3 & 1) << 1 | (control >> 2 & 1) << 2 | (control >> 5 & 1) << 3), 8};
}

static void spi_write(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    const int n = (int)(intptr_t)param;
    avr_spi_t* p = spis[n];
    if (spi_busy[n]) {
        avr->data[p->r_spsr] |= 1 << 6;
        return;
    }
    avr_regbit_clear(avr, p->spi.raised);
    if (!spi_bus(p).cycles) {
        avr_core_watch_write(avr, addr, v);
        return;
    }
    avr->data[p->r_spsr] &= (uint8_t)~(1 << 6);
    if (!avr_regbit_get(avr, p->mstr)) {
        tell('Y', n, v, 1);
        return;
    }
    spi_busy[n] = 1;
    tell('X', n, v, 0);
}

static void spi_done(int n, uint8_t byte) {
    if (!spis[n] || (!spi_busy[n] && avr_regbit_get(avr, spis[n]->mstr))) return;
    spi_busy[n] = 0;
    avr->data[spis[n]->r_spdr] = byte;
    avr_raise_interrupt(avr, &spis[n]->spi);
}

// I2C, by the states of the data sheet.

static void twi_state(Twi* twi, uint8_t status) {
    twi->status = status;
    uint8_t* at = &avr->data[twi->of->r_twsr];
    *at = (uint8_t)((*at & 3) | status);
}

static void twi_serve(int n, char what, int value);

static void twi_act(int n) {
    Twi* twi = &twis[n];
    avr_twi_t* p = twi->of;
    if (twi->busy || !avr_regbit_get(avr, p->twen) || avr_regbit_get(avr, p->twi.raised)) return;
    if (twi->later) {
        const char what = twi->later;
        twi->later = 0;
        twi_serve(n, what, twi->value);
        return;
    }
    const uint8_t data = avr->data[p->r_twdr];
    int value = 0;
    if (avr_regbit_get(avr, p->twsto)) {
        if (!twi->holds) {
            avr_regbit_clear(avr, p->twsto);
            twi_state(twi, 0xf8);
            twi_act(n);
            return;
        }
        twi->busy = 'P';
    } else if (avr_regbit_get(avr, p->twsta)) {
        twi->busy = 'S';
    } else {
        switch (twi->status) {
            case 0x08: case 0x10:
                twi->reads = data & 1;
                // fall through
            case 0x18: case 0x20: case 0x28: case 0x30:
                twi->busy = 'W';
                value = data;
                break;
            case 0x40: case 0x50:
                twi->busy = 'R';
                value = twi->acknowledges = avr_regbit_get(avr, p->twea);
                break;
            // As a device it lets the clock go, in a read with a byte.
            case 0x60: case 0x80: case 0xa8: case 0xb8:
                if (twi->waits) {
                    twi->waits = 0;
                    twi->acknowledges = avr_regbit_get(avr, p->twea);
                    tell('D', n, data, 'G');
                }
                return;
            default:
                return;
        }
    }
    tell('T', n, value, twi->busy);
}

static void twi_control(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    const int n = (int)(intptr_t)param;
    avr_twi_t* p = twis[n].of;
    const uint8_t flag = (uint8_t)(1 << p->twi.raised.bit);
    if (v & flag) {
        avr_clear_interrupt(avr, &p->twi);
        avr_regbit_clear(avr, p->twi.raised);
    }
    avr_core_watch_write(avr, addr, (uint8_t)((v & ~flag) | (avr->data[addr] & flag)));
    if (!avr_regbit_get(avr, p->twen)) {
        const int was_on = twis[n].busy || twis[n].holds || twis[n].serves;
        twis[n].busy = twis[n].holds = twis[n].serves = twis[n].waits = twis[n].later = 0;
        twi_state(&twis[n], 0xf8);
        if (was_on) tell('T', n, 0, 'X');
        halt();
        return;
    }
    dirty = 1;
    twi_act(n);
}

// Its upper bits are the state, which a program cannot change.
static void twi_prescale(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    avr->data[addr] = (uint8_t)((v & 3) | twis[(int)(intptr_t)param].status);
}

// 0: done and acknowledged; 1: not acknowledged; 2: the bus is another's.
static void twi_done(int n, int result, uint8_t byte) {
    Twi* twi = &twis[n];
    avr_twi_t* p = twi->of;
    const uint8_t was = twi->busy;
    twi->busy = 0;
    if (!p || !was) return;
    if (was == 'P') {
        twi->holds = 0;
        avr_regbit_clear(avr, p->twsto);
        twi_state(twi, 0xf8);
        twi_act(n);
        return;
    }
    if (result == 2) {
        twi->holds = 0;
        twi_state(twi, 0x38);
    } else if (was == 'S') {
        twi_state(twi, twi->holds ? 0x10 : 0x08);
        twi->holds = 1;
    } else if (was == 'R') {
        avr->data[p->r_twdr] = byte;
        twi_state(twi, twi->acknowledges ? 0x50 : 0x58);
    } else if (twi->status == 0x08 || twi->status == 0x10) {
        twi_state(twi, (uint8_t)((twi->reads ? 0x40 : 0x18) + (result ? 8 : 0)));
    } else {
        twi_state(twi, result ? 0x30 : 0x28);
    }
    avr_raise_interrupt(avr, &p->twi);
}

// As a device: 'C' it is called, for a read if `value` is odd, 'B' a byte has
// come, 'L' the last one that it takes, 'K' the controller has taken one, 'N'
// that was the last, 'P' a stop, or a start anew.
static void twi_serve(int n, char what, int value) {
    Twi* twi = &twis[n];
    avr_twi_t* p = twi->of;
    if (!p || !avr_regbit_get(avr, p->twen)) return;
    if (avr_regbit_get(avr, p->twi.raised)) {
        twi->later = what, twi->value = value;
        return;
    }
    uint8_t status;
    switch (what) {
        case 'C':
            twi->serves = (uint8_t)(1 + (value & 1));
            status = value & 1 ? 0xa8 : 0x60;
            break;
        case 'B': case 'L':
            avr->data[p->r_twdr] = (uint8_t)value;
            status = what == 'B' ? 0x80 : 0x88;
            break;
        case 'K':
            // It has said that there is no more: ones go out from now on.
            status = twi->acknowledges ? 0xb8 : 0xc8;
            if (!twi->acknowledges) tell('D', n, 0, 'L');
            break;
        case 'N': status = 0xc0; break;
        default:
            if (twi->serves != 1) return;
            status = 0xa0;
    }
    twi->waits = status == 0x60 || status == 0x80 || status == 0xa8 || status == 0xb8;
    if (!twi->waits) twi->serves = 0;
    twi_state(twi, status);
    avr_raise_interrupt(avr, &p->twi);
}

// The USI of the small ones, which is half of a bus: it shifts, counts and
// toggles the clock, and the program does the rest. simavr's own does not know
// of open drains nor of the register that the clock toggles in, so this is
// ours, by the levels at the pins.
static avr_usi_t *usi, of_usi;
// The levels from outside, those at its two inputs when last looked at, and
// what its output is held at.
static Bits outside;
static uint8_t usi_clock = 1, usi_data = 1, usi_out;

static int usi_get(avr_regbit_t bit) { return avr_regbit_get(avr, bit); }

static int usi_pin(avr_regbit_t pin) {
    for (int n = 0; n < PORTS; n++) if (ports[n] && ports[n]->r_port == pin.reg) return 8 * n + pin.bit;
    return 0;
}

static int usi_is_out(avr_regbit_t pin) { return avr->data[ports[usi_pin(pin) / 8]->r_ddr] >> pin.bit & 1; }

// Whether it keeps the clock low: after a start, or also once it is full.
static int usi_holds(void) {
    const int mode = usi_get(of_usi.usiwm);
    return mode > 1 && !usi_clock && (usi_get(of_usi.usi_start.raised) || (mode == 3 && usi_get(of_usi.usi_ovf.raised)));
}

static int usi_level(avr_regbit_t pin, int is_clock) {
    const int there = (int)(outside >> usi_pin(pin) & 1);
    if (!usi_is_out(pin)) return there;
    const int own = avr->data[pin.reg] >> pin.bit & 1;
    if (usi_get(of_usi.usiwm) < 2) return own;
    return own && (is_clock || usi_out) && there;
}

static void usi_count(void) {
    uint8_t* at = &avr->data[of_usi.r_usisr];
    const int next = (*at & 15) + 1;
    *at = (uint8_t)((*at & 0xf0) | (next & 15));
    if (next < 16) return;
    if (of_usi.r_usibr) avr->data[of_usi.r_usibr] = avr->data[of_usi.r_usidr];
    avr_raise_interrupt(avr, &usi->usi_ovf);
}

static void usi_shift(void) { avr->data[of_usi.r_usidr] = (uint8_t)(avr->data[of_usi.r_usidr] << 1 | usi_data); }

// The output follows the register but while the clock is at its active level.
static void usi_follow(void) {
    const int source = usi_get(of_usi.usics);
    if (source < 2 || usi_clock == (source == 3)) usi_out = avr->data[of_usi.r_usidr] >> 7;
}

static void usi_look(void) {
    if (!usi) return;
    const int source = usi_get(of_usi.usics), mode = usi_get(of_usi.usiwm);
    const int clock = usi_level(of_usi.pin_usck, 1);
    if (clock != usi_clock) {
        usi_clock = (uint8_t)clock;
        if (source > 1) {
            if (clock == (source == 2)) usi_shift();
            if (!usi_get(of_usi.usiclk)) usi_count();
        }
        usi_follow();
    }
    const int data = usi_level(of_usi.pin_di, 0);
    if (data != usi_data) {
        usi_data = (uint8_t)data;
        if (mode > 1 && usi_clock) {
            if (data) avr->data[of_usi.r_usisr] |= (uint8_t)(1 << of_usi.usipf.bit);
            else avr_raise_interrupt(avr, &usi->usi_start);
        }
    }
}

// What of it is at the pins.
static void usi_pins(Bits* is_driven, Bits* is_high, Bits* is_up) {
    const int mode = usi ? usi_get(of_usi.usiwm) : 0;
    if (mode == 1) {
        const Bits out = (Bits)1 << usi_pin(of_usi.pin_do) & *is_driven;
        *is_high = usi_out ? *is_high | out : *is_high & ~out;
    }
    if (mode < 2) return;
    const Bits data = (Bits)1 << usi_pin(of_usi.pin_di) & *is_driven, clock = (Bits)1 << usi_pin(of_usi.pin_usck) & *is_driven;
    // It only ever pulls them low.
    if (usi_out) *is_driven &= ~(data & *is_high);
    if (!usi_holds()) *is_driven &= ~(clock & *is_high);
    *is_high &= ~(data | clock);
}

static void usi_data_write(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    avr->data[addr] = v;
    usi_follow();
    on_port(0, 0, 0);
}

static void usi_status_write(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    const avr_regbit_t start = of_usi.usi_start.raised, full = of_usi.usi_ovf.raised;
    if (v >> start.bit & 1) avr_clear_interrupt(avr, &usi->usi_start);
    if (v >> full.bit & 1) avr_clear_interrupt(avr, &usi->usi_ovf);
    // Its flags go off where a one is written.
    const uint8_t flags = (uint8_t)(1 << start.bit | 1 << full.bit | 1 << of_usi.usipf.bit);
    avr->data[addr] = (uint8_t)((avr->data[addr] & flags & ~v) | (v & 15));
    on_port(0, 0, 0);
}

static void usi_control_write(avr_t* of, avr_io_addr_t addr, uint8_t v, void* param) {
    const int is_strobe = v >> of_usi.usiclk.bit & 1, toggles = v >> of_usi.usitc.bit & 1;
    avr->data[addr] = (uint8_t)(v & ~(1 << of_usi.usitc.bit));
    const int source = usi_get(of_usi.usics);
    usi_follow();
    if (toggles) {
        avr->data[of_usi.pin_usck.reg] ^= (uint8_t)(1 << of_usi.pin_usck.bit);
        // Here the strobe chooses what is counted.
        if (source > 1 && is_strobe) usi_count();
    }
    if (is_strobe && !source) {
        usi_shift();
        usi_count();
        usi_follow();
    }
    usi_look();
    on_port(0, 0, 0);
}

static uint8_t usi_control_read(avr_t* of, avr_io_addr_t addr, void* param) {
    return (uint8_t)(avr->data[addr] & ~(1 << of_usi.usiclk.bit));
}

static uint8_t usi_status_read(avr_t* of, avr_io_addr_t addr, void* param) {
    const int differs = usi_get(of_usi.usiwm) > 1 && usi_is_out(of_usi.pin_di) && usi_out != usi_data;
    return (uint8_t)(avr->data[addr] | differs << of_usi.usidc.bit);
}

static void usi_timer(struct avr_irq_t* irq, uint32_t value, void* param) {
    if (usi_get(of_usi.usics) != 1) return;
    usi_shift();
    usi_count();
    usi_follow();
    on_port(0, 0, 0);
}

// The analog converter. simavr asks when it takes the sample, and tells the
// result some cycles later: until then the volts come from the board.

static void on_sample(struct avr_irq_t* irq, uint32_t value, void* param) {
    union { avr_adc_mux_t mux; uint32_t v; } e = {.v = value};
    if (e.mux.kind == ADC_MUX_SINGLE || e.mux.kind == ADC_MUX_DIFF) {
        tell('A', e.mux.kind == ADC_MUX_DIFF, e.mux.src, e.mux.diff);
    }
}

static void sampled(void) {
    const avr_adc_mux_t mux = adc->muxmode[adc->current_muxi];
    double full = adc->ref_values[adc->current_refi];
    if (full == ADC_VREF_VCC) full = avr->vcc;
    else if (full == ADC_VREF_AREF) full = avr->aref;
    else if (full == ADC_VREF_AVCC) full = avr->avcc;
    full *= 1000;
    if (full <= 0) return;
    double seen, least = 0, most = 1023;
    if (mux.kind == ADC_MUX_DIFF) {
        seen = ((double)volts[0] - volts[1]) * (mux.gain ? mux.gain : 1) / full;
        if (adc->current_extras.negate) seen = -seen;
        // Those without a bit for it always tell the sign.
        if (!adc->bin.reg || adc->current_extras.bipolar) least = -512, most = 511, seen *= 512;
        else seen *= 1024;
    } else {
        seen = volts[0] / full * 1024;
    }
    seen = seen < least ? least : seen > most ? most : seen;
    const int whole = (int)(seen < 0 ? seen - 0.999999 : seen);
    adc->result = (uint16_t)((whole & 0x3ff) << (adc->current_extras.adjust ? 6 : 0));
}

static void on_reset(avr_t* of) {
    // simavr begins to count anew, and the time goes on.
    base = now();
    avr->cycle = 0;
    if (core_reset) core_reset(of);
    frame = 0x86, upper = 0;
    usi_clock = usi_data = 1, usi_out = 0;
    memset(spi_busy, 0, sizeof spi_busy);
    for (int n = 0; n < PARTS; n++) {
        twis[n].busy = twis[n].holds = twis[n].serves = twis[n].waits = twis[n].later = 0;
        if (twis[n].of) twi_state(&twis[n], 0xf8);
    }
    dirty = 1;
    tell('Z', 0, 0, 0);
}

static void no_sleep(avr_t* of, avr_cycle_count_t how_long) {}

static void on_log(avr_t* of, const int level, const char* format, va_list all) {
    if (level <= LOG_ERROR && !trouble[0]) vsnprintf(trouble, sizeof trouble, format, all);
}

static avr_cycle_count_t on_time(avr_t* of, avr_cycle_count_t when, void* param) { return 0; }

static int unit_of(char name) { return name >= '0' && name <= '9' ? name - '0' : 0; }

static void wire(void) {
    for (avr_io_t* io = avr->io_port; io; io = io->next) {
        if (!strcmp(io->kind, "port")) {
            avr_ioport_t* port = (avr_ioport_t*)io;
            // There is no port I.
            const int n = port->name - 'A' - (port->name > 'I');
            if (n < 0 || n >= PORTS) continue;
            ports[n] = port;
            avr_irq_register_notify(io->irq + IOPORT_IRQ_REG_PORT, on_port, 0);
            avr_irq_register_notify(io->irq + IOPORT_IRQ_DIRECTION_ALL, on_port, 0);
            avr_irq_register_notify(io->irq + IOPORT_IRQ_PIN_ALL, on_port, 0);
        } else if (!strcmp(io->kind, "uart")) {
            avr_uart_t* p = (avr_uart_t*)io;
            const int n = unit_of(p->name);
            if (n >= UARTS) continue;
            uarts[n] = p;
            p->flags = 0;
            if (is_shared(p)) avr->io[AVR_DATA_TO_IO(p->r_ucsrc)].w.c = uart_frame;
            avr_irq_register_notify(io->irq + UART_IRQ_OUTPUT, on_send, (void*)(intptr_t)n);
        } else if (!strcmp(io->kind, "spi")) {
            avr_spi_t* p = (avr_spi_t*)io;
            const int n = unit_of(p->name);
            if (n >= PARTS) continue;
            spis[n] = p;
            avr->io[AVR_DATA_TO_IO(p->r_spdr)].w.c = spi_write;
            avr->io[AVR_DATA_TO_IO(p->r_spdr)].w.param = (void*)(intptr_t)n;
        } else if (!strcmp(io->kind, "twi")) {
            avr_twi_t* p = (avr_twi_t*)io;
            const int n = unit_of(p->name);
            if (n >= PARTS) continue;
            twis[n].of = p;
            avr->io[AVR_DATA_TO_IO(p->r_twcr)].w.c = twi_control;
            avr->io[AVR_DATA_TO_IO(p->r_twcr)].w.param = (void*)(intptr_t)n;
            avr->io[AVR_DATA_TO_IO(p->r_twsr)].w.c = twi_prescale;
            avr->io[AVR_DATA_TO_IO(p->r_twsr)].w.param = (void*)(intptr_t)n;
        } else if (!strcmp(io->kind, "usi")) {
            usi = (avr_usi_t*)io;
            of_usi = *usi;
            // So that its own does nothing.
            usi->usiwm.mask = usi->usics.mask = 0;
            avr->io[AVR_DATA_TO_IO(usi->r_usidr)].w.c = usi_data_write;
            avr->io[AVR_DATA_TO_IO(usi->r_usisr)].w.c = usi_status_write;
            avr->io[AVR_DATA_TO_IO(usi->r_usisr)].r.c = usi_status_read;
            avr->io[AVR_DATA_TO_IO(usi->r_usicr)].w.c = usi_control_write;
            avr->io[AVR_DATA_TO_IO(usi->r_usicr)].r.c = usi_control_read;
            avr_irq_register_notify(io->irq + USI_IRQ_TIM0_COMP, usi_timer, 0);
        } else if (!strcmp(io->kind, "watchdog")) {
            // Where it has no interrupt of its own, the second reset trips
            // over these.
            avr_irq_t* irq = ((avr_watchdog_t*)io)->watchdog.irq;
            for (int n = 0; n < AVR_INT_IRQ_COUNT; n++) if (!irq[n].pool) irq[n].pool = &avr->irq_pool;
        } else if (!strcmp(io->kind, "adc")) {
            adc = (avr_adc_t*)io;
            avr_irq_register_notify(io->irq + ADC_IRQ_OUT_TRIGGER, on_sample, 0);
        }
    }
}

static void set(Bits level) {
    outside = level;
    for (int n = 0; n < PORTS; n++) {
        avr_ioport_t* port = ports[n];
        if (!port) continue;
        const uint8_t to = (uint8_t)(level >> (8 * n));
        // Or else it takes an input with a pull-up for high at each write to
        // the port, whatever is on it.
        port->external.pull_mask = 0xff;
        port->external.pull_value = to;
        // What the chip drives itself it reads from its own register.
        const uint8_t of = (uint8_t)((to ^ avr->data[port->r_pin]) & ~avr->data[port->r_ddr]);
        for (int bit = 0; bit < 8; bit++) {
            if (of >> bit & 1) avr_raise_irq(port->io.irq + bit, to >> bit & 1);
        }
    }
}

// For a debugger: where the program stops, whether it does so after one
// instruction, and whether it has come there.
static uint32_t breaks[500];
static int breaking, stepping, hit;

static int is_break(uint32_t pc) {
    for (int n = 0; n < breaking; n++) if (breaks[n] == pc) return 1;
    return 0;
}

static void run(uint64_t until) {
    avr_cycle_timer_cancel(avr, on_time, 0);
    const uint64_t wanted = until <= base ? 0 : (uint64_t)(((Bits)(until - base) * hertz + SECOND - 1) / SECOND);
    if (wanted <= avr->cycle) return;
    // So that it does not sleep for longer.
    avr_cycle_timer_register(avr, wanted - avr->cycle, on_time, 0);
    while (avr->cycle < wanted && !stop) {
        if (breaking && avr->state == cpu_Running && is_break(avr->pc)) {
            hit = 1;
            break;
        }
        const int slept = avr->state == cpu_Sleeping;
        const int state = avr_run(avr);
        if (dirty) look();
        if (state == cpu_Done || state == cpu_Crashed) {
            avr->cycle = wanted;
            break;
        }
        if (stepping && !slept) {
            hit = 1;
            break;
        }
    }
    avr_cycle_timer_cancel(avr, on_time, 0);
}

typedef struct __attribute__((packed)) {
    uint8_t what;
    uint64_t until;
    Bits level;
    uint8_t count;
} Order;

// The same as one tells it: of a bit in trillionths of a second. Where the
// pins are `avr.rs` knows.
typedef struct __attribute__((packed)) {
    uint32_t bit;
    uint8_t flags, bits, unused[6];
} Told;

static Told told(Bus bus) { return (Told){(uint32_t)((Bits)bus.cycles * SECOND / hertz), bus.flags, bus.bits}; }

typedef struct __attribute__((packed)) {
    uint64_t now;
    Bits driven, high, up, down;
    // With room for what other chips have.
    // As many as remote.rs reads: an answer that is too short has both sides wait.
    Told uart[9], spi[3], twi[3];
    uint32_t pc;
    // Of the processor, as simavr has them.
    uint8_t state, count, length;
} Answer;

// What a debugger asks, by the order's letter, its number and its words.
static void inside(FILE* out, char what, uint64_t number, const uint8_t* more) {
    uint8_t answer[1024];
    uint32_t length = 0, at = (uint32_t)number, wanted = (uint32_t)(number >> 32);
    const uint32_t ram = 0x800000, flash = avr->flashend + 1, end = ram + avr->ramend + 1;
    if (wanted > sizeof answer) wanted = sizeof answer;
    switch (what) {
        case 'G':
            memcpy(answer, avr->data, 32);
            answer[32] = 0;
            for (int bit = 0; bit < 8; bit++) answer[32] |= (uint8_t)((avr->sreg[bit] != 0) << bit);
            answer[33] = avr->data[R_SPL];
            answer[34] = avr->data[R_SPH];
            for (int n = 0; n < 4; n++) answer[35 + n] = (uint8_t)(avr->pc >> (8 * n));
            length = 39;
            break;
        case 'P':
            memcpy(avr->data, more, 32);
            for (int bit = 0; bit < 8; bit++) avr->sreg[bit] = more[32] >> bit & 1;
            avr->data[R_SPL] = more[33];
            avr->data[R_SPH] = more[34];
            avr->pc = ((uint32_t)more[35] | (uint32_t)more[36] << 8 | (uint32_t)more[37] << 16) & ~1u;
            break;
        case 'm':
            for (; length < wanted; length++, at++) {
                if (at < flash) answer[length] = avr->flash[at];
                else if (at >= ram && at < end) answer[length] = avr->data[at - ram];
                else break;
            }
            break;
        case 'M':
            for (uint32_t n = 0; n < wanted; n++, at++) {
                if (at < flash) avr->flash[at] = more[n];
                else if (at >= ram && at < end) avr->data[at - ram] = more[n];
            }
            break;
        case 'b':
            breaking = at > 500 ? 500 : (int)at;
            stepping = (int)(number >> 32 & 1);
            memcpy(breaks, more, sizeof *breaks * (size_t)breaking);
            break;
    }
    fwrite(&length, sizeof length, 1, out);
    fwrite(answer, 1, length, out);
    fflush(out);
}

int main(int arguments, char** argument) {
    FILE* const out = fdopen(dup(1), "wb");
    // simavr prints here and there.
    if (!out || !freopen("/dev/null", "w", stdout) || arguments < 6) return 1;
    avr_global_logger_set(on_log);
    avr = avr_make_mcu_by_name(argument[1]);
    if (!avr) return 2;
    hertz = strtoull(argument[2], 0, 10);
    avr_init(avr);
    avr->frequency = (uint32_t)hertz;
    avr->vcc = (uint32_t)atoi(argument[3]);
    avr->avcc = (uint32_t)atoi(argument[4]);
    avr->aref = (uint32_t)atoi(argument[5]);
    avr->sleep = no_sleep;
    avr->log = LOG_ERROR;
    uint32_t length;
    if (fread(&length, sizeof length, 1, stdin) != 1 || length > avr->flashend + 1) return 3;
    if (fread(avr->flash, 1, length, stdin) != length) return 3;
    avr->codeend = length;
    wire();
    core_reset = avr->reset;
    avr->reset = on_reset;
    avr_reset(avr);
    look();
    Order order;
    while (fread(&order, sizeof order, 1, stdin) == 1) {
        Word heard[256];
        if (fread(heard, sizeof *heard, order.count, stdin) != order.count) break;
        if (strchr("GPmMb", order.what)) {
            inside(out, (char)order.what, order.until, (const uint8_t*)heard);
            continue;
        }
        stop = count = hit = 0;
        if (order.what == 'z') {
            trouble[0] = 0;
            avr_reset(avr);
            stop = count = 0;
        }
        set(order.level);
        if (usi) look();
        for (int n = 0; n < order.count; n++) {
            const Word* word = &heard[n];
            switch (word->what) {
                case 'u': if (word->unit < UARTS && uarts[word->unit]) hear(uarts[word->unit], (uint8_t)word->value); break;
                case 'x': if (word->unit < PARTS) spi_done(word->unit, (uint8_t)word->value); break;
                // As a device: a word is on its way, or was given up.
                case 'y': if (word->unit < PARTS) spi_busy[word->unit] = word->value != 1; break;
                case 't': if (word->unit < PARTS) twi_done(word->unit, word->value, (uint8_t)word->more); break;
                case 'd': if (word->unit < PARTS) twi_serve(word->unit, (char)word->more, word->value); break;
                case 'a':
                    volts[word->unit & 1] = (int32_t)word->more;
                    // The second one comes first.
                    if (!word->unit && adc) sampled();
                    break;
            }
        }
        if (order.what == 'r') {
            if (!stop) run(order.until);
        } else if (order.until > now()) {
            base += order.until - now();
        }
        look();
        Answer answer = {.now = now(), .driven = driven, .high = high, .up = up, .pc = avr->pc, .state = hit ? 9 : (uint8_t)avr->state,
            .count = (uint8_t)count, .length = (uint8_t)strlen(trouble)};
        for (int n = 0; n < UARTS; n++) if (uarts[n]) answer.uart[n] = told(uart_bus(uarts[n]));
        for (int n = 0; n < PARTS; n++) {
            if (spis[n]) answer.spi[n] = told(spi_bus(spis[n]));
            if (twis[n].of && avr_regbit_get(avr, twis[n].of->twen)) {
                const uint32_t rate = avr->data[twis[n].of->r_twbr];
                const int answers = avr_regbit_get(avr, twis[n].of->twea);
                answer.twi[n] = told((Bus){16 + (rate * 2 << (2 * (avr->data[twis[n].of->r_twsr] & 3))), (uint8_t)(1 | answers << 1),
                    (uint8_t)(avr->data[twis[n].of->r_twar] >> 1)});
            }
        }
        fwrite(&answer, sizeof answer, 1, out);
        fwrite(words, sizeof *words, (size_t)count, out);
        fwrite(trouble, 1, answer.length, out);
        if (fflush(out)) break;
    }
    _exit(0);
}

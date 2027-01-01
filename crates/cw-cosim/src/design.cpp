// Runs the design of an FPGA for Circuitwright, which writes the four parts
// marked with @ and speaks to this over stdin and stdout. All numbers are
// little-endian, all times in picoseconds.
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <vector>
#include "Vdesign.h"
#include "verilated.h"

// How long an output takes, so that a loop through the board takes time too.
static const uint64_t DELAY = 1000;

struct Clock {
    int port;
    double half;
    uint64_t edges;
    uint64_t next() const { return (uint64_t)std::llround(half * (double)(edges + 1)); }
};

static std::unique_ptr<VerilatedContext> context;
static std::unique_ptr<Vdesign> top;
static std::vector<Clock> clocks;
// The bits of the ports.
typedef unsigned __int128 Bits;
static Bits level, driven, high;
static uint64_t now;
// How many of the units of the design a picosecond has.
static uint64_t units = 1;

template <class T> static Bits bit(const T& port, int at) { return (uint64_t)port >> at & 1; }
template <std::size_t N> static Bits bit(const VlWide<N>& port, int at) { return port[at / 32] >> (at % 32) & 1; }
template <class T> static void put(T& port, int at, uint64_t to) {
    port = (T)(((uint64_t)port & ~(1ULL << at)) | to << at);
}
template <std::size_t N> static void put(VlWide<N>& port, int at, uint64_t to) {
    port[at / 32] = (port[at / 32] & ~(1U << (at % 32))) | (uint32_t)to << (at % 32);
}

static void set(int port, uint64_t to) {
    switch (port) {
@set
    }
}

static void look() {
    driven = high = 0;
@look
}

static void begin() {
    context.reset(new VerilatedContext);
    top.reset(new Vdesign(context.get(), "top"));
    for (int finer = context->timeprecision(); finer < -12; finer++) units *= 10;
    for (int port = 0; port < 128; port++) set(port, (uint64_t)(level >> port & 1));
    for (const Clock& clock : clocks) set(clock.port, clock.edges & 1);
    top->eval();
}

static void run(uint64_t until) {
    const Bits was_driven = driven, was_high = high;
    context->time(now * units);
    top->eval();
    look();
    if (driven != was_driven || high != was_high) {
        now += DELAY;
        return;
    }
    while (now < until && !context->gotFinish()) {
        uint64_t next = until + 1;
        for (const Clock& clock : clocks) next = std::min(next, clock.next());
        // What the design does by itself, as the clock of a PLL.
        if (top->eventsPending()) next = std::min(next, (top->nextTimeSlot() + units - 1) / units);
        if (next > until) break;
        now = std::max(now, next);
        context->time(now * units);
        for (Clock& clock : clocks) {
            if (clock.next() <= next) {
                clock.edges++;
                set(clock.port, clock.edges & 1);
            }
        }
        top->eval();
        look();
        if (driven != was_driven || high != was_high) return;
    }
    if (!context->gotFinish()) now = std::max(now, until);
}

// The clocks go on while nothing runs.
static void skip(uint64_t until) {
    now = std::max(now, until);
    for (Clock& clock : clocks) {
        clock.edges = std::max(clock.edges, (uint64_t)((double)now / clock.half));
    }
}

int main(int count, char** words) {
    FILE* const out = fdopen(dup(1), "wb");
    // What the design prints goes with the answers.
    char* text = nullptr;
    size_t length = 0;
    stdout = open_memstream(&text, &length);
    if (!out || !stdout) return 1;
    for (int at = 1; at + 1 < count; at += 2) clocks.push_back({atoi(words[at]), atof(words[at + 1]), 0});
    begin();
    struct __attribute__((packed)) { uint8_t what; uint64_t until; Bits level; } ask;
    while (fread(&ask, sizeof ask, 1, stdin) == 1) {
        if (ask.what == 'r') {
            const Bits to = ask.level, changed = to ^ level;
            for (int half = 0; half < 128; half += 64) {
                for (uint64_t left = (uint64_t)(changed >> half); left; left &= left - 1) {
                    const int port = half + __builtin_ctzll(left);
                    set(port, (uint64_t)(to >> port & 1));
                }
            }
            level = to;
            run(ask.until);
        } else {
            skip(ask.until);
        }
        fflush(stdout);
        struct __attribute__((packed)) { uint64_t now; Bits driven, high; uint8_t done; uint32_t length; } answer = {
            now, driven, high, (uint8_t)context->gotFinish(), (uint32_t)std::min<size_t>(length, 1 << 16)};
        fwrite(&answer, sizeof answer, 1, out);
        fwrite(text, 1, answer.length, out);
        if (fflush(out)) break;
        rewind(stdout);
        length = 0;
    }
    // Without the end of the design, which may have more to print.
    _exit(0);
}

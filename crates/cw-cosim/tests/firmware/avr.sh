#!/bin/sh
# Builds the program of AVRs for each chip, with avr-gcc and avr-libc, and puts
# it into the folder avr, without what a debugger wants.
set -e
cd "$(dirname "$0")"
mkdir -p avr
for chip in atmega8 atmega48p atmega88p atmega168p atmega328p atmega16 atmega32 atmega164p atmega324p atmega644p atmega1284p \
    atmega128 atmega1280 atmega2560 atmega32u4 atmega328pb; do
    avr-gcc -mmcu=$chip -DF_CPU=8000000UL -Os -Wall -o avr/$chip.elf avr.c
    avr-strip avr/$chip.elf
    avr-gcc -mmcu=$chip -DF_CPU=8000000UL -Os -Wall -o avr/device-$chip.elf avr-device.c
    avr-strip avr/device-$chip.elf
done
avr-gcc -mmcu=atmega328pb -DSECOND -DF_CPU=8000000UL -Os -Wall -o avr/second-atmega328pb.elf avr.c
avr-strip avr/second-atmega328pb.elf
for chip in attiny25 attiny45 attiny85 attiny24 attiny44 attiny84 attiny2313 attiny4313; do
    for program in PINS TWI SPI; do
        to=avr/$(echo $program | tr A-Z a-z)-$chip.elf
        avr-gcc -mmcu=$chip -D$program -Os -Wall -o "$to" avr-tiny.c
        avr-strip "$to"
    done
done
avr-gcc -mmcu=atmega328p -Og -g -ffile-prefix-map="$PWD"=. -o avr/debug.elf debug.c
for program in pwm sleep crash; do
    avr-gcc -mmcu=atmega328p -DF_CPU=16000000UL -Os -Wall -o avr/$program.elf avr-$program.c
    avr-strip avr/$program.elf
done

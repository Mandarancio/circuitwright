#!/bin/sh
# Builds the programs for both chips with the Pico SDK 2 (PICO_SDK_PATH) and
# puts them beside their sources, without what a debugger wants.
set -e
cd "$(dirname "$0")"
work=$(mktemp -d)
for chip in rp2040 rp2350; do
    test $chip = rp2040 && board=pico || board=pico2
    cmake -S . -B "$work/$chip" -DPICO_BOARD=$board -DCMAKE_BUILD_TYPE=Release -DPICO_NO_PICOTOOL=1
    cmake --build "$work/$chip" -j 8
    mkdir -p $chip
    for program in "$work/$chip"/*.elf; do
        name=$(basename "$program" .elf)
        if test $name = debug; then
            cp "$program" "$chip/$name.elf"
        else
            arm-none-eabi-strip -o "$chip/$name.elf" "$program"
        fi
    done
done
echo "built in $work"

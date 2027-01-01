#!/bin/sh
# Builds the program of the ESP32s with arduino-cli and Espressif's package of
# 3.3, and keeps what goes into the flash: esp.sh <a folder for the build>
set -e
here=$(cd "$(dirname "$0")" && pwd)
build=${1:?a folder for the build}
for chip in ${CHIPS:-c3 esp32 s2 s3 c5 c6 h2}; do
    name=esp32${chip#esp32}
    # Without the places of this computer.
    map="-ffile-prefix-map=$HOME=/home -fmacro-prefix-map=$HOME=/home"
    arduino-cli compile --fqbn "esp32:esp32:$name" --build-path "$build/$chip" \
        --build-property "compiler.c.extra_flags=$map" --build-property "compiler.cpp.extra_flags=$map" \
        --build-property "compiler.S.extra_flags=$map" "$here/esp"
    # The end of the flash is empty.
    python3 -I -c 'import sys; open(sys.argv[2], "wb").write(open(sys.argv[1], "rb").read().rstrip(b"\xff"))' \
        "$build/$chip/esp.ino.merged.bin" "$here/esp/$chip.bin"
done

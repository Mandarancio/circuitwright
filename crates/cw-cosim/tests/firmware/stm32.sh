#!/bin/sh
# Builds the programs of the STM32s, one for each group of chips, with
# arm-none-eabi-gcc and ST's drivers, and puts them into the folder stm32,
# without what a debugger wants. CUBE is a folder with ST's packages from
# GitHub, which have a BSD or Apache licence: for each family f0, f1, f4 and g0
# stm32<family>xx_hal_driver as <family>-hal and cmsis_device_<family> as
# <family>-dev, and ST's cmsis_core as core/CMSIS/Core.
set -e
cd "$(dirname "$0")"
mkdir -p stm32
build() {
    family=$1 chip=$2 core=$3 flash=$4 ram=$5 source=$6 to=$7
    upper=$(echo "$family" | tr a-z A-Z)
    work=$CUBE/conf
    mkdir -p "$work"
    cp "$CUBE/$family-hal/Inc/stm32${family}xx_hal_conf_template.h" "$work/stm32${family}xx_hal_conf.h"
    drivers=
    # Not each has all of these.
    case "$source" in stm32.c | stm32-device.c) drivers=$(ls "$CUBE/$family-hal/Src/"*.c | grep -E 'hal(_(rcc|gpio|dma|uart|i2c|spi|adc|tim|cortex|flash|pwr)(_ex)?)?\.c$') ;; esac
    size=-Os
    [ "$source" = debug.c ] && size="-Og -g -ffile-prefix-map=$PWD=. -ffile-prefix-map=$CUBE=cube"
    arm-none-eabi-gcc -mcpu=$core -mthumb $size -Wall -ffunction-sections -fdata-sections -Wl,--gc-sections \
        --specs=nano.specs --specs=nosys.specs -Wl,--no-warn-rwx-segments \
        -DUSE_HAL_DRIVER -DSTM32$upper -DHSE_VALUE=8000000U -D$chip -I"$work" -I"$CUBE/$family-hal/Inc" -I"$CUBE/$family-dev/Include" \
        -I"$CUBE/core/CMSIS/Core/Include" -Wl,--defsym=FLASH_SIZE=${flash}K -Wl,--defsym=RAM_SIZE=${ram}K -T stm32.ld \
        "$CUBE/$family-dev/Source/Templates/gcc/startup_$(echo "$chip" | tr A-Z a-z).s" \
        "$CUBE/$family-dev/Source/Templates/system_stm32${family}xx.c" $drivers "$source" -lc -lnosys -o "stm32/$to.elf"
    [ "$source" = debug.c ] || arm-none-eabi-strip "stm32/$to.elf"
}
build f0 STM32F030x8 cortex-m0 64 8 stm32.c f030c8 &
build f0 STM32F031x6 cortex-m0 32 4 stm32.c f031k6 &
build f0 STM32F042x6 cortex-m0 32 6 stm32.c f042k6 &
build f0 STM32F072xB cortex-m0 128 16 stm32.c f072cb &
build f0 STM32F091xC cortex-m0 256 32 stm32.c f091rc &
build f1 STM32F103xB cortex-m3 64 20 stm32.c f103c8 &
build f1 STM32F103xE cortex-m3 512 64 stm32.c f103ve &
build f4 STM32F401xC cortex-m4 256 64 stm32.c f401cc &
wait
build f4 STM32F407xx cortex-m4 512 128 stm32.c f407ve &
build f4 STM32F411xE cortex-m4 512 128 stm32.c f411ce &
build f4 STM32F446xx cortex-m4 512 128 stm32.c f446re &
build g0 STM32G031xx cortex-m0plus 64 8 stm32.c g031k8 &
build g0 STM32G071xx cortex-m0plus 128 36 stm32.c g071rb &
build g0 STM32G0B1xx cortex-m0plus 512 144 stm32.c g0b1re &
wait
build f0 STM32F030x8 cortex-m0 64 8 stm32-sleep.c sleep-f0 &
build f1 STM32F103xB cortex-m3 64 20 stm32-sleep.c sleep-f1 &
build f4 STM32F401xC cortex-m4 256 64 stm32-sleep.c sleep-f4 &
build g0 STM32G031xx cortex-m0plus 64 8 stm32-sleep.c sleep-g0 &
build f1 STM32F103xB cortex-m3 64 20 stm32-crash.c crash-f1 &
build f0 STM32F030x8 cortex-m0 64 8 stm32-crash.c crash-f0 &
build f4 STM32F401xC cortex-m4 256 64 debug.c debug-f4 &
build f0 STM32F030x8 cortex-m0 64 8 debug.c debug-f0 &
wait
build f0 STM32F072xB cortex-m0 128 16 stm32-device.c device-f0 &
build f1 STM32F103xB cortex-m3 64 20 stm32-device.c device-f1 &
build f4 STM32F401xC cortex-m4 256 64 stm32-device.c device-f4 &
build g0 STM32G071xx cortex-m0plus 128 36 stm32-device.c device-g0 &
wait

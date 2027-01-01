#!/bin/sh
# Builds the programs of the STM32s, one for each group of chips, with
# arm-none-eabi-gcc and ST's drivers, and puts them into the folder stm32,
# without what a debugger wants. CUBE is a folder with ST's packages from
# GitHub, which have a BSD or Apache licence: for each family f0, f1, f4, g0, g4,
# h7, l0 and l4
# stm32<family>xx_hal_driver as <family>-hal and cmsis_device_<family> as
# <family>-dev, and ST's cmsis_core as core/CMSIS/Core.
set -e
cd "$(dirname "$0")"
mkdir -p stm32
build() {
    family=$1 chip=$2 core=$3 flash=$4 ram=$5 source=$6 to=$7
    upper=$(echo "$family" | tr a-z A-Z)
    # Each its own, for they are built at the same time.
    work=$CUBE/conf/$to
    mkdir -p "$work"
    cp "$CUBE/$family-hal/Inc/stm32${family}xx_hal_conf_template.h" "$work/stm32${family}xx_hal_conf.h"
    drivers=
    # Not each has all of these.
    case "$source" in stm32.c | stm32-device.c | stm32-flash.c) drivers=$(ls "$CUBE/$family-hal/Src/"*.c | grep -E 'hal(_(rcc|gpio|dma|uart|i2c|spi|adc|tim|cortex|flash|pwr)(_ex)?)?\.c$') ;; esac
    size=-Os
    # Of an H7 the memory that DMA reaches too.
    at=0x20000000
    [ "$family" = h7 ] && [ "$to" != unreached-h7 ] && at=0x24000000
    [ "$source" = debug.c ] && size="-Og -g -ffile-prefix-map=$PWD=. -ffile-prefix-map=$CUBE=cube"
    arm-none-eabi-gcc -mcpu=$core -mthumb $size -Wall -ffunction-sections -fdata-sections -Wl,--gc-sections \
        --specs=nano.specs --specs=nosys.specs -Wl,--no-warn-rwx-segments \
        -DUSE_HAL_DRIVER -DSTM32$upper -DHSE_VALUE=8000000U -D$chip -I"$work" -I"$CUBE/$family-hal/Inc" -I"$CUBE/$family-dev/Include" \
        -I"$CUBE/core/CMSIS/Core/Include" -Wl,--defsym=FLASH_SIZE=${flash}K -Wl,--defsym=RAM_SIZE=${ram}K -Wl,--defsym=RAM_AT=$at -T stm32.ld \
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
build l0 STM32L031xx cortex-m0plus 32 8 stm32.c l031k6 &
build l0 STM32L053xx cortex-m0plus 64 8 stm32.c l053r8 &
build l0 STM32L073xx cortex-m0plus 192 20 stm32.c l073rz &
build l4 STM32L412xx cortex-m4 128 40 stm32.c l412kb &
build l4 STM32L432xx cortex-m4 256 64 stm32.c l432kc &
build l4 STM32L452xx cortex-m4 512 160 stm32.c l452re &
build l4 STM32L476xx cortex-m4 1024 96 stm32.c l476rg &
build l4 STM32L496xx cortex-m4 1024 320 stm32.c l496rg &
wait
build g4 STM32G431xx cortex-m4 128 32 stm32.c g431kb &
build g4 STM32G474xx cortex-m4 512 128 stm32.c g474re &
build g4 STM32G491xx cortex-m4 512 112 stm32.c g491re &
build l0 STM32L031xx cortex-m0plus 32 8 stm32-sleep.c sleep-l0 &
build l4 STM32L432xx cortex-m4 256 64 stm32-sleep.c sleep-l4 &
build g4 STM32G431xx cortex-m4 128 32 stm32-sleep.c sleep-g4 &
build l0 STM32L053xx cortex-m0plus 64 8 stm32-device.c device-l0 &
build l4 STM32L476xx cortex-m4 1024 96 stm32-device.c device-l4 &
build g4 STM32G474xx cortex-m4 512 128 stm32-device.c device-g4 &
wait
build h7 STM32H743xx cortex-m7 2048 384 stm32.c h743zi &
build h7 STM32H723xx cortex-m7 1024 128 stm32.c h723zg &
build h7 STM32H750xx cortex-m7 128 384 stm32.c h750vb &
build h7 STM32H743xx cortex-m7 2048 384 stm32-sleep.c sleep-h7 &
build h7 STM32H743xx cortex-m7 2048 384 stm32-device.c device-h7 &
wait
build h7 STM32H743xx cortex-m7 2048 128 stm32.c unreached-h7 &
build f0 STM32F030x8 cortex-m0 64 8 stm32-flash.c flash-f0 &
build f1 STM32F103xB cortex-m3 64 20 stm32-flash.c flash-f1 &
build f4 STM32F401xC cortex-m4 256 64 stm32-flash.c flash-f4 &
build g0 STM32G071xx cortex-m0plus 128 36 stm32-flash.c flash-g0 &
wait
build l0 STM32L053xx cortex-m0plus 64 8 stm32-flash.c flash-l0 &
build l4 STM32L476xx cortex-m4 1024 96 stm32-flash.c flash-l4 &
build g4 STM32G474xx cortex-m4 512 128 stm32-flash.c flash-g4 &
build h7 STM32H743xx cortex-m7 2048 384 stm32-flash.c flash-h7 &
wait

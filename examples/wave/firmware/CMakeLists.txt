# With the Pico SDK 2: export PICO_SDK_PATH=…, then
#   cmake -B build && cmake --build build && cp build/wave.elf .
cmake_minimum_required(VERSION 3.13)
include($ENV{PICO_SDK_PATH}/pico_sdk_init.cmake)
project(wave C CXX ASM)
pico_sdk_init()
add_executable(wave main.c)
target_link_libraries(wave pico_stdlib hardware_spi)
pico_enable_stdio_uart(wave 1)

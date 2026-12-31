# With the Pico SDK 2: export PICO_SDK_PATH=…, then
#   cmake -B build && cmake --build build && cp build/lamp.elf .
cmake_minimum_required(VERSION 3.13)
include($ENV{PICO_SDK_PATH}/pico_sdk_init.cmake)
project(lamp C CXX ASM)
pico_sdk_init()
add_executable(lamp main.c)
target_link_libraries(lamp pico_stdlib hardware_pwm)
pico_enable_stdio_uart(lamp 1)

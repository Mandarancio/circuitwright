# With the Pico SDK 2: export PICO_SDK_PATH=…, then
#   cmake -B build && cmake --build build && cp build/thermostat.elf .
cmake_minimum_required(VERSION 3.13)
include($ENV{PICO_SDK_PATH}/pico_sdk_init.cmake)
project(thermostat C CXX ASM)
pico_sdk_init()
add_executable(thermostat main.c)
target_link_libraries(thermostat pico_stdlib hardware_i2c)
pico_enable_stdio_uart(thermostat 1)

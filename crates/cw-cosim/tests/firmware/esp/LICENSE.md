# What is in these programs

These are built from `esp.ino` by `../esp.sh`, one for each chip, with the package 3.3.0 of
[arduino-esp32](https://github.com/espressif/arduino-esp32). Besides our own code it has parts of:

- the Arduino core for the ESP32 and its libraries `SPI` and `Wire`: LGPL 2.1 or later, whose source is at that address, tag 3.3.0
- [ESP-IDF](https://github.com/espressif/esp-idf) 5.5 with its bootloader: Apache License 2.0, Espressif Systems (Shanghai) CO LTD
- [FreeRTOS](https://github.com/FreeRTOS/FreeRTOS-Kernel): MIT, Amazon.com, Inc.
- newlib and the runtime of GCC: their own free licences, the latter with the GCC Runtime Library Exception

With `esp.ino`, `esp.sh` and the source of these it can be built again and linked with other versions of them.
They are here only for the tests and are no part of the program that is released.

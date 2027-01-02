// The fixed program of the ESP32s, by Arduino: each thing at the pins once, by
// the letter that comes on the serial port. `esp.sh` builds it.
#include <HWCDC.h>
#include <SPI.h>
#include <Wire.h>
#include <driver/spi_master.h>
#include <driver/spi_slave.h>

// Each has its own pins, some above 31.
#if CONFIG_IDF_TARGET_ESP32
enum { LED = 4, KEY = 13, SENSE = 34, DATA = 21, CLOCK = 22, OUT = 23, BACK = 19, BEAT = 18, SELECT = 27, DIM = 33 };
#elif CONFIG_IDF_TARGET_ESP32S2 || CONFIG_IDF_TARGET_ESP32S3
enum { LED = 4, KEY = 5, SENSE = 3, DATA = 8, CLOCK = 9, OUT = 11, BACK = 13, BEAT = 12, SELECT = 38, DIM = 40 };
#elif CONFIG_IDF_TARGET_ESP32C5
enum { LED = 4, KEY = 5, SENSE = 3, DATA = 0, CLOCK = 1, OUT = 8, BACK = 9, BEAT = 10, SELECT = 6, DIM = 7 };
#elif CONFIG_IDF_TARGET_ESP32C6
enum { LED = 4, KEY = 5, SENSE = 3, DATA = 6, CLOCK = 7, OUT = 19, BACK = 20, BEAT = 21, SELECT = 18, DIM = 10 };
#elif CONFIG_IDF_TARGET_ESP32H2
enum { LED = 4, KEY = 5, SENSE = 3, DATA = 12, CLOCK = 22, OUT = 25, BACK = 11, BEAT = 10, SELECT = 0, DIM = 2 };
#else
enum { LED = 4, KEY = 5, SENSE = 3, DATA = 6, CLOCK = 7, OUT = 10, BACK = 1, BEAT = 0, SELECT = 8, DIM = 9 };
#endif

// The second serial port is on two other pins, which the board joins. The C3
// has only one more: it hears at the key.
#if CONFIG_IDF_TARGET_ESP32
enum { TALK = 25, HEAR = 26 };
#elif CONFIG_IDF_TARGET_ESP32S2 || CONFIG_IDF_TARGET_ESP32S3
enum { TALK = 17, HEAR = 18 };
#elif CONFIG_IDF_TARGET_ESP32C5
enum { TALK = 23, HEAR = 24 };
#elif CONFIG_IDF_TARGET_ESP32C6
enum { TALK = 22, HEAR = 23 };
#elif CONFIG_IDF_TARGET_ESP32H2
enum { TALK = 1, HEAR = 14 };
#else
enum { TALK = 2, HEAR = KEY };
#endif

#if SOC_USB_SERIAL_JTAG_SUPPORTED
static HWCDC usb;
#elif CONFIG_IDF_TARGET_ESP32S2
#include <USB.h>
#include <USBCDC.h>
static USBCDC usb;
#endif

static volatile int presses = 0;
static void IRAM_ATTR pressed() { presses++; }

void setup() {
    Serial.begin(115200);
    pinMode(LED, OUTPUT);
    pinMode(KEY, INPUT_PULLUP);
    attachInterrupt(KEY, pressed, FALLING);
    Wire.begin(DATA, CLOCK, 100000);
    SPI.begin(BEAT, BACK, OUT);
    pinMode(SELECT, OUTPUT);
    digitalWrite(SELECT, HIGH);
    // A quarter of the time, by the timer alone.
    ledcAttach(DIM, 1000, 8);
    ledcWrite(DIM, 64);
    Serial.println("ready");
}

static void thermometer() {
    Wire.beginTransmission(0x48);
    Wire.write(0x00);
    int found = Wire.endTransmission(false);
    int count = Wire.requestFrom(0x48, 2);
    int first = Wire.read(), second = Wire.read();
    Wire.beginTransmission(0x21);
    int nobody = Wire.endTransmission();
    Serial.printf("i2c %d %d %d, nobody %d\n", found, count, (first << 8 | second) / 128, nobody);
}

static uint8_t registers(uint8_t address, uint8_t value) {
    SPI.beginTransaction(SPISettings(1000000, MSBFIRST, SPI_MODE0));
    digitalWrite(SELECT, LOW);
    SPI.transfer(address);
    uint8_t back = SPI.transfer(value);
    digitalWrite(SELECT, HIGH);
    SPI.endTransaction();
    return back;
}

static spi_bus_config_t the_bus() {
    spi_bus_config_t bus = {};
    bus.mosi_io_num = OUT;
    bus.miso_io_num = BACK;
    bus.sclk_io_num = BEAT;
    bus.quadwp_io_num = bus.quadhd_io_num = -1;
    return bus;
}

// Two devices on one bus, each with a select that the controller gives by
// itself, as programs of ESP-IDF have them. At the first one nobody is.
static void two_devices() {
    SPI.end();
    spi_bus_config_t bus = the_bus();
    int wrong = spi_bus_initialize(SPI2_HOST, &bus, SPI_DMA_CH_AUTO);
    spi_device_interface_config_t device = {};
    device.clock_speed_hz = 1000000;
    device.queue_size = 1;
    spi_device_handle_t devices[2];
    uint8_t back[2] = {};
    int selects[2] = {LED, SELECT};
    for (int n = 0; n < 2; n++) {
        device.spics_io_num = selects[n];
        wrong |= spi_bus_add_device(SPI2_HOST, &device, &devices[n]);
    }
    for (int n = 0; n < 2; n++) {
        spi_transaction_t swap = {};
        swap.flags = SPI_TRANS_USE_TXDATA | SPI_TRANS_USE_RXDATA;
        swap.length = 16;
        swap.tx_data[0] = 0xA0;
        wrong |= spi_device_polling_transmit(devices[n], &swap);
        back[n] = swap.rx_data[1];
    }
    for (int n = 0; n < 2; n++) spi_bus_remove_device(devices[n]);
    spi_bus_free(SPI2_HOST);
    Serial.printf("two %d %02x %02x\n", wrong, back[0], back[1]);
}

// The device on SPI, in mode 3, for two transfers.
static void device(spi_dma_chan_t lists) {
    WORD_ALIGNED_ATTR DMA_ATTR static uint8_t out[2][4], in[2][4];
    SPI.end();
    spi_bus_config_t bus = the_bus();
    spi_slave_interface_config_t device = {};
    device.spics_io_num = SELECT;
    device.queue_size = 2;
    device.mode = 3;
    int wrong = spi_slave_initialize(SPI2_HOST, &bus, &device, lists);
    spi_slave_transaction_t swaps[2] = {};
    for (int n = 0; n < 2; n++) {
        const uint8_t bytes[4] = {(uint8_t)(0xa5 + n), 0x11, 0x80, 0x01};
        memcpy(out[n], bytes, 4);
        memset(in[n], 0, 4);
        swaps[n].length = 32;
        swaps[n].tx_buffer = out[n];
        swaps[n].rx_buffer = in[n];
        wrong |= spi_slave_queue_trans(SPI2_HOST, &swaps[n], 0);
    }
    Serial.printf("device %d\n", wrong);
    for (int n = 0; n < 2; n++) {
        spi_slave_transaction_t *done;
        wrong = spi_slave_get_trans_result(SPI2_HOST, &done, pdMS_TO_TICKS(100));
        Serial.printf("got %d %d: %02x %02x %02x %02x\n", wrong, (int)swaps[n].trans_len, in[n][0], in[n][1], in[n][2], in[n][3]);
    }
    spi_slave_free(SPI2_HOST);
}

void loop() {
    while (!Serial.available()) {
        digitalWrite(LED, HIGH);
        delayMicroseconds(200);
        digitalWrite(LED, LOW);
        delayMicroseconds(300);
    }
    switch (Serial.read()) {
    case 'i': thermometer(); break;
    case 's': {
        int start = registers(0xA0, 0);
        registers(0x10, 0x41);
        Serial.printf("spi %02x %02x\n", start, registers(0xA1, 0));
        break;
    }
    case 'h': {
        // The controller selects by itself, and sends all at once.
        SPI.end();
        SPI.begin(BEAT, BACK, OUT, SELECT);
        SPI.setHwCs(true);
        SPI.beginTransaction(SPISettings(2000000, MSBFIRST, SPI_MODE0));
        uint8_t bytes[2] = {0xA0, 0};
        SPI.transferBytes(bytes, bytes, 2);
        SPI.endTransaction();
        Serial.printf("selects %02x\n", bytes[1]);
        break;
    }
    case 'l': {
        // The last bit first: the same bytes, turned round.
        SPI.beginTransaction(SPISettings(1000000, LSBFIRST, SPI_MODE0));
        digitalWrite(SELECT, LOW);
        SPI.transfer(0x05);
        uint8_t back = SPI.transfer(0);
        digitalWrite(SELECT, HIGH);
        SPI.endTransaction();
        Serial.printf("turned %02x\n", back);
        break;
    }
    case 'm': two_devices(); break;
    case 'c': abort();
    case 'w': Wire.end(); Serial.printf("answers %d\n", Wire.begin((uint8_t)0x42, DATA, CLOCK, 100000)); break;
    case 'd': device(SPI_DMA_CH_AUTO); break;
    case 'e': device(SPI_DMA_DISABLED); break;
    case 'a': Serial.printf("mv %d\n", (int)analogReadMilliVolts(SENSE)); break;
    case 'k': Serial.printf("key %d pressed %d\n", digitalRead(KEY), presses); break;
    case 'u': {
        // What goes out comes back by the wire on the board.
        Serial1.begin(57600, SERIAL_8N1, HEAR, TALK);
        delay(1);
        Serial1.print("loop");
        delay(3);
        char back[8] = {};
        for (int n = 0; n < 7 && Serial1.available(); n++) back[n] = Serial1.read();
        Serial1.end();
        Serial.printf("second %s\n", back);
        break;
    }
#if SOC_USB_SERIAL_JTAG_SUPPORTED || CONFIG_IDF_TARGET_ESP32S2
    case 'j': {
        // The console at the USB port of the chip itself.
        usb.begin();
#if CONFIG_IDF_TARGET_ESP32S2
        // By TinyUSB, for which a computer has to open it.
        USB.begin();
        unsigned long patience = millis() + 2000;
        while (!usb && millis() < patience) delay(1);
#endif
        usb.println("by usb");
        unsigned long end = millis() + 20;
        while (!usb.available() && millis() < end) delay(1);
        Serial.printf("heard %c\n", usb.available() ? usb.read() : '-');
        break;
    }
#endif
    case 'f': pinMode(LED, INPUT); delay(1); Serial.println("free"); delay(5); pinMode(LED, OUTPUT); break;
    }
}

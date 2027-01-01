// The fixed program of the ESP32s, by Arduino: each thing at the pins once, by
// the letter that comes on the serial port. `esp.sh` builds it.
#include <HWCDC.h>
#include <SPI.h>
#include <Wire.h>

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
#if SOC_USB_SERIAL_JTAG_SUPPORTED
    case 'j': {
        // The console at the USB port of the chip itself.
        usb.begin();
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

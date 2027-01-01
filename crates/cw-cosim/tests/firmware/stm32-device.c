/* The device that ask.c talks to, as device.c, on an STM32 and with ST's
   drivers: on I2C at 0x42 a memory whose place is written first, by the calls
   that listen, and on SPI, in mode 3, each word that has come plus one. The
   pins and the clock are those of stm32.c. */
#define main reading
#define DEVICE
#include "stm32.c"
#undef main

static uint8_t memory[17] = {[8] = 0x80, 0x01, 0xff};
static uint8_t place, next;
static volatile uint8_t count, is_placed, is_over;

void HAL_I2C_AddrCallback(I2C_HandleTypeDef* bus, uint8_t way, uint16_t address) {
    (void)address;
    if (way == I2C_DIRECTION_TRANSMIT) {
        is_placed = 0;
        HAL_I2C_Slave_Seq_Receive_IT(bus, &place, 1, I2C_FIRST_FRAME);
    } else {
        next = memory[place++ % 16];
        HAL_I2C_Slave_Seq_Transmit_IT(bus, &next, 1, I2C_NEXT_FRAME);
    }
}

void HAL_I2C_SlaveRxCpltCallback(I2C_HandleTypeDef* bus) {
    if (is_placed) place++, count++;
    is_placed = 1;
    HAL_I2C_Slave_Seq_Receive_IT(bus, &memory[place % 16], 1, I2C_NEXT_FRAME);
}

void HAL_I2C_SlaveTxCpltCallback(I2C_HandleTypeDef* bus) {
    next = memory[place++ % 16];
    HAL_I2C_Slave_Seq_Transmit_IT(bus, &next, 1, I2C_NEXT_FRAME);
}

static void over(I2C_HandleTypeDef* bus) {
    if (count) is_over = 1;
    count = 0;
    HAL_I2C_EnableListen_IT(bus);
}

void HAL_I2C_ListenCpltCallback(I2C_HandleTypeDef* bus) { over(bus); }
void HAL_I2C_ErrorCallback(I2C_HandleTypeDef* bus) { over(bus); }

#if defined(STM32H7)
#define OUT SPI1->TXDR
void SPI1_IRQHandler(void) {
    if (SPI1->SR & SPI_SR_RXP) *(volatile uint8_t*)&SPI1->TXDR = *(volatile uint8_t*)&SPI1->RXDR + 1;
}
#else
#define OUT SPI1->DR
#define SPI_IT_RXP SPI_IT_RXNE
void SPI1_IRQHandler(void) {
    volatile uint8_t* const data = (volatile uint8_t*)&SPI1->DR;
    if (SPI1->SR & SPI_SR_RXNE) *data = *data + 1;
}
#endif

int main(void) {
    HAL_Init();
    clocks();
    parts();
    HAL_TIM_Base_Stop_IT(&blink);

    must(HAL_I2C_DeInit(&i2c));
    i2c.Init.OwnAddress1 = 0x42 << 1;
    must(HAL_I2C_Init(&i2c));
    must(HAL_I2C_EnableListen_IT(&i2c));

#if defined(STM32F1)
    pins(GPIOA, GPIO_PIN_4 | GPIO_PIN_5 | GPIO_PIN_7, GPIO_MODE_INPUT, GPIO_NOPULL, 0);
    pins(GPIOA, GPIO_PIN_6, GPIO_MODE_AF_PP, GPIO_NOPULL, 0);
#else
    pins(GPIOA, GPIO_PIN_4, GPIO_MODE_AF_PP, GPIO_NOPULL, THREE_WIRES);
#endif
    spi.Init.Mode = SPI_MODE_SLAVE;
    spi.Init.NSS = SPI_NSS_HARD_INPUT;
    spi.Init.CLKPolarity = SPI_POLARITY_HIGH;
    spi.Init.CLKPhase = SPI_PHASE_2EDGE;
    must(HAL_SPI_Init(&spi));
    __HAL_SPI_ENABLE(&spi);
    __HAL_SPI_ENABLE_IT(&spi, SPI_IT_RXP);
    HAL_NVIC_EnableIRQ(SPI1_IRQn);
    *(volatile uint8_t*)&OUT = 0xa5;

    while (1) {
        if (is_over) {
            is_over = 0;
            text("got ");
            hex(&memory[3], 3);
            text("\n");
        }
    }
}

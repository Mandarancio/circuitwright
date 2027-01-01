/* What an STM32 has to do right before its family is offered, with the drivers
   of ST as people use them: a light that blinks by a timer's interrupt, a
   button, an echo over the serial port, and on a letter a reading over I2C,
   SPI or of the analog converter, once by asking and once by interrupts and
   DMA. Its clock is a crystal of 8 MHz and the PLL.
   The same pins do on each of them: PA9 and PA10 are the serial port, PB6 and
   PB7 I2C, PA5 to PA7 SPI with PA4 as its select, PA0 the analog input, PB0
   blinks, PB1 is a light, PB4 a dimmed one, and PB5 a button. Where a chip has
   something else there: the clock of I2C is PB8 on a G4 and an H7, and the dimmed light
   PB3 on the L4 that have no TIM3. PA2 is the low-power serial port, and PB6 on an H7. */
#if defined(STM32F0)
#include "stm32f0xx_hal.h"
#elif defined(STM32F1)
#include "stm32f1xx_hal.h"
#elif defined(STM32F4)
#include "stm32f4xx_hal.h"
#elif defined(STM32L0)
#include "stm32l0xx_hal.h"
#elif defined(STM32L4)
#include "stm32l4xx_hal.h"
#elif defined(STM32G4)
#include "stm32g4xx_hal.h"
#elif defined(STM32H7)
#include "stm32h7xx_hal.h"
#else
#include "stm32g0xx_hal.h"
#endif

/* The families whose parts are made alike. */
#if defined(STM32L4) || defined(STM32G4)
#define WIDE
#endif
#if defined(STM32L031xx)
#define SERIAL_PORT USART2
#define SERIAL_IRQ USART2_IRQn
#define USART1_IRQHandler USART2_IRQHandler
#else
#define SERIAL_PORT USART1
#define SERIAL_IRQ USART1_IRQn
#endif

UART_HandleTypeDef uart, low;
I2C_HandleTypeDef i2c;
SPI_HandleTypeDef spi;
ADC_HandleTypeDef adc, other;
TIM_HandleTypeDef blink, dimmer;
DMA_HandleTypeDef uart_out, i2c_in, spi_in, spi_out, adc_in;

static volatile uint8_t heard, done;
static uint8_t letter;

void SysTick_Handler(void) { HAL_IncTick(); }
void USART1_IRQHandler(void) { HAL_UART_IRQHandler(&uart); }
static void all_dma(void) {
    HAL_DMA_IRQHandler(&uart_out);
    HAL_DMA_IRQHandler(&i2c_in);
    HAL_DMA_IRQHandler(&spi_in);
    HAL_DMA_IRQHandler(&spi_out);
    HAL_DMA_IRQHandler(&adc_in);
}

#if defined(STM32G0B1xx) || defined(STM32G0B0xx)
#define BLINKS TIM3_TIM4_IRQn
void TIM3_TIM4_IRQHandler(void) { HAL_TIM_IRQHandler(&blink); }
#elif defined(STM32L0)
#define BLINKS TIM22_IRQn
#define TIMER TIM22
void TIM22_IRQHandler(void) { HAL_TIM_IRQHandler(&blink); }
#elif defined(STM32L4) && !defined(TIM3)
#define BLINKS TIM2_IRQn
#define TIMER TIM2
#define DIMMED GPIO_PIN_3
#define DIMMER TIM_CHANNEL_2
void TIM2_IRQHandler(void) { HAL_TIM_IRQHandler(&blink); }
#else
#define BLINKS TIM3_IRQn
void TIM3_IRQHandler(void) { HAL_TIM_IRQHandler(&blink); }
#endif

#if !defined(TIMER)
#define TIMER TIM3
#endif
#if !defined(DIMMED)
#define DIMMED GPIO_PIN_4
#define DIMMER TIM_CHANNEL_1
#endif
#if defined(STM32G4) || defined(STM32H7)
#define TWO_WIRE_PINS (GPIO_PIN_8 | GPIO_PIN_7)
#else
#define TWO_WIRE_PINS (GPIO_PIN_6 | GPIO_PIN_7)
#endif

#if defined(STM32F0) || defined(STM32G0) || defined(STM32L0)
void I2C1_IRQHandler(void) {
    if (i2c.Instance->ISR & (I2C_FLAG_BERR | I2C_FLAG_ARLO | I2C_FLAG_OVR)) HAL_I2C_ER_IRQHandler(&i2c);
    else HAL_I2C_EV_IRQHandler(&i2c);
}
static const IRQn_Type buses[] = {I2C1_IRQn};
#else
void I2C1_EV_IRQHandler(void) { HAL_I2C_EV_IRQHandler(&i2c); }
void I2C1_ER_IRQHandler(void) { HAL_I2C_ER_IRQHandler(&i2c); }
static const IRQn_Type buses[] = {I2C1_EV_IRQn, I2C1_ER_IRQn};
#endif

#if defined(STM32H7) && !defined(DEVICE)
/* The end of a transfer is told by SPI itself. */
void SPI1_IRQHandler(void) { HAL_SPI_IRQHandler(&spi); }
#endif

/* Where the DMA of each part is. */
#if defined(STM32F4) || defined(STM32H7)
#if defined(STM32H7)
#define ADC_IN DMA2_Stream0, DMA_REQUEST_ADC1
#define SPI_IN DMA2_Stream2, DMA_REQUEST_SPI1_RX
#define SPI_OUT DMA2_Stream3, DMA_REQUEST_SPI1_TX
#define UART_OUT DMA2_Stream7, DMA_REQUEST_USART1_TX
#define I2C_IN DMA1_Stream0, DMA_REQUEST_I2C1_RX
#else
#define ADC_IN DMA2_Stream0, DMA_CHANNEL_0
#define SPI_IN DMA2_Stream2, DMA_CHANNEL_3
#define SPI_OUT DMA2_Stream3, DMA_CHANNEL_3
#define UART_OUT DMA2_Stream7, DMA_CHANNEL_4
#define I2C_IN DMA1_Stream0, DMA_CHANNEL_1
#endif
static const IRQn_Type channels[] = {DMA2_Stream0_IRQn, DMA2_Stream2_IRQn, DMA2_Stream3_IRQn, DMA2_Stream7_IRQn, DMA1_Stream0_IRQn};
void DMA2_Stream0_IRQHandler(void) { all_dma(); }
void DMA2_Stream2_IRQHandler(void) { all_dma(); }
void DMA2_Stream3_IRQHandler(void) { all_dma(); }
void DMA2_Stream7_IRQHandler(void) { all_dma(); }
void DMA1_Stream0_IRQHandler(void) { all_dma(); }
typedef DMA_Stream_TypeDef Channel;
#elif defined(STM32F1) || defined(WIDE)
#if defined(STM32L4)
#define ADC_IN DMA1_Channel1, DMA_REQUEST_0
#define SPI_IN DMA1_Channel2, DMA_REQUEST_1
#define SPI_OUT DMA1_Channel3, DMA_REQUEST_1
#define UART_OUT DMA1_Channel4, DMA_REQUEST_2
#define I2C_IN DMA1_Channel7, DMA_REQUEST_3
#elif defined(STM32G4)
/* One of them on the second controller. */
#define ADC_IN DMA1_Channel1, DMA_REQUEST_ADC1
#define SPI_IN DMA1_Channel2, DMA_REQUEST_SPI1_RX
#define SPI_OUT DMA1_Channel3, DMA_REQUEST_SPI1_TX
#define UART_OUT DMA1_Channel4, DMA_REQUEST_USART1_TX
#define I2C_IN DMA2_Channel6, DMA_REQUEST_I2C1_RX
#define LAST DMA2_Channel6_IRQn
void DMA2_Channel6_IRQHandler(void) { all_dma(); }
#else
#define ADC_IN DMA1_Channel1, 0
#define SPI_IN DMA1_Channel2, 0
#define SPI_OUT DMA1_Channel3, 0
#define UART_OUT DMA1_Channel4, 0
#define I2C_IN DMA1_Channel7, 0
#endif
#if !defined(LAST)
#define LAST DMA1_Channel7_IRQn
void DMA1_Channel7_IRQHandler(void) { all_dma(); }
#endif
static const IRQn_Type channels[] = {DMA1_Channel1_IRQn, DMA1_Channel2_IRQn, DMA1_Channel3_IRQn, DMA1_Channel4_IRQn, LAST};
void DMA1_Channel1_IRQHandler(void) { all_dma(); }
void DMA1_Channel2_IRQHandler(void) { all_dma(); }
void DMA1_Channel3_IRQHandler(void) { all_dma(); }
void DMA1_Channel4_IRQHandler(void) { all_dma(); }
typedef DMA_Channel_TypeDef Channel;
#elif defined(STM32L0)
#define ADC_IN DMA1_Channel1, DMA_REQUEST_0
#define SPI_IN DMA1_Channel2, DMA_REQUEST_1
#define SPI_OUT DMA1_Channel3, DMA_REQUEST_1
#if defined(STM32L031xx)
#define UART_OUT DMA1_Channel4, DMA_REQUEST_4
#else
#define UART_OUT DMA1_Channel4, DMA_REQUEST_3
#endif
#define I2C_IN DMA1_Channel7, DMA_REQUEST_6
static const IRQn_Type channels[] = {DMA1_Channel1_IRQn, DMA1_Channel2_3_IRQn, DMA1_Channel4_5_6_7_IRQn};
void DMA1_Channel1_IRQHandler(void) { all_dma(); }
void DMA1_Channel2_3_IRQHandler(void) { all_dma(); }
void DMA1_Channel4_5_6_7_IRQHandler(void) { all_dma(); }
typedef DMA_Channel_TypeDef Channel;
#elif defined(STM32G0)
#define ADC_IN DMA1_Channel1, DMA_REQUEST_ADC1
#define SPI_IN DMA1_Channel2, DMA_REQUEST_SPI1_RX
#define SPI_OUT DMA1_Channel3, DMA_REQUEST_SPI1_TX
#define UART_OUT DMA1_Channel4, DMA_REQUEST_USART1_TX
#define I2C_IN DMA1_Channel5, DMA_REQUEST_I2C1_RX
#if defined(STM32G0B1xx)
#define LAST DMA1_Ch4_7_DMA2_Ch1_5_DMAMUX1_OVR_IRQn
void DMA1_Ch4_7_DMA2_Ch1_5_DMAMUX1_OVR_IRQHandler(void) { all_dma(); }
#elif defined(STM32G031xx)
#define LAST DMA1_Ch4_5_DMAMUX1_OVR_IRQn
void DMA1_Ch4_5_DMAMUX1_OVR_IRQHandler(void) { all_dma(); }
#else
#define LAST DMA1_Ch4_7_DMAMUX1_OVR_IRQn
void DMA1_Ch4_7_DMAMUX1_OVR_IRQHandler(void) { all_dma(); }
#endif
static const IRQn_Type channels[] = {DMA1_Channel1_IRQn, DMA1_Channel2_3_IRQn, LAST};
void DMA1_Channel1_IRQHandler(void) { all_dma(); }
void DMA1_Channel2_3_IRQHandler(void) { all_dma(); }
typedef DMA_Channel_TypeDef Channel;
#else
/* SPI and I2C have the same ones, and take turns. */
#define ADC_IN DMA1_Channel1, 0
#define SPI_IN DMA1_Channel2, 0
#define SPI_OUT DMA1_Channel3, 0
#define UART_OUT DMA1_Channel4, 0
#define I2C_IN DMA1_Channel3, 0
#define SHARED
#if defined(STM32F091xC)
#define FEW DMA1_Ch1_IRQn, DMA1_Ch2_3_DMA2_Ch1_2_IRQn, DMA1_Ch4_7_DMA2_Ch3_5_IRQn
void DMA1_Ch1_IRQHandler(void) { all_dma(); }
void DMA1_Ch2_3_DMA2_Ch1_2_IRQHandler(void) { all_dma(); }
void DMA1_Ch4_7_DMA2_Ch3_5_IRQHandler(void) { all_dma(); }
#elif defined(STM32F072xB)
#define FEW DMA1_Channel1_IRQn, DMA1_Channel2_3_IRQn, DMA1_Channel4_5_6_7_IRQn
void DMA1_Channel1_IRQHandler(void) { all_dma(); }
void DMA1_Channel2_3_IRQHandler(void) { all_dma(); }
void DMA1_Channel4_5_6_7_IRQHandler(void) { all_dma(); }
#else
#define FEW DMA1_Channel1_IRQn, DMA1_Channel2_3_IRQn, DMA1_Channel4_5_IRQn
void DMA1_Channel1_IRQHandler(void) { all_dma(); }
void DMA1_Channel2_3_IRQHandler(void) { all_dma(); }
void DMA1_Channel4_5_IRQHandler(void) { all_dma(); }
#endif
static const IRQn_Type channels[] = {FEW};
typedef DMA_Channel_TypeDef Channel;
#endif

void HAL_TIM_PeriodElapsedCallback(TIM_HandleTypeDef* timer) {
    if (timer == &blink) HAL_GPIO_TogglePin(GPIOB, GPIO_PIN_0);
}

void HAL_UART_RxCpltCallback(UART_HandleTypeDef* port) {
    heard = letter;
    HAL_UART_Receive_IT(port, &letter, 1);
}

void HAL_I2C_MemRxCpltCallback(I2C_HandleTypeDef* bus) { (void)bus; done = 1; }
void HAL_SPI_TxRxCpltCallback(SPI_HandleTypeDef* bus) { (void)bus; done = 1; }
void HAL_ADC_ConvCpltCallback(ADC_HandleTypeDef* of) { (void)of; done = 1; }

static void fail(void) {
    while (1) {}
}

static void must(HAL_StatusTypeDef status) {
    if (status != HAL_OK) fail();
}

static void until_done(void) {
    while (!done) {}
    done = 0;
}

static void text(const char* all) {
    uint16_t length = 0;
    while (all[length]) length++;
    must(HAL_UART_Transmit(&uart, (const uint8_t*)all, length, 100));
}

static void hex(const uint8_t* bytes, int count) {
    for (int n = 0; n < count; n++) {
        const char two[] = {"0123456789abcdef"[bytes[n] >> 4], "0123456789abcdef"[bytes[n] & 15], 0};
        text(two);
    }
}

static void clocks(void) {
    RCC_OscInitTypeDef from = {0};
    RCC_ClkInitTypeDef to = {0};
    from.OscillatorType = RCC_OSCILLATORTYPE_HSE;
    from.HSEState = RCC_HSE_ON;
    from.PLL.PLLState = RCC_PLL_ON;
    from.PLL.PLLSource = RCC_PLLSOURCE_HSE;
    to.ClockType = RCC_CLOCKTYPE_HCLK | RCC_CLOCKTYPE_SYSCLK | RCC_CLOCKTYPE_PCLK1;
    to.SYSCLKSource = RCC_SYSCLKSOURCE_PLLCLK;
    to.AHBCLKDivider = RCC_SYSCLK_DIV1;
    to.APB1CLKDivider = RCC_HCLK_DIV1;
#if defined(STM32F0)
    from.PLL.PLLMUL = RCC_PLL_MUL6;
    from.PLL.PREDIV = RCC_PREDIV_DIV1;
    const uint32_t latency = FLASH_LATENCY_1;
#elif defined(STM32F1)
    from.HSEPredivValue = RCC_HSE_PREDIV_DIV1;
    from.PLL.PLLMUL = RCC_PLL_MUL9;
    to.ClockType |= RCC_CLOCKTYPE_PCLK2;
    to.APB1CLKDivider = RCC_HCLK_DIV2;
    to.APB2CLKDivider = RCC_HCLK_DIV1;
    const uint32_t latency = FLASH_LATENCY_2;
    __HAL_RCC_AFIO_CLK_ENABLE();
    /* PB4 is a pin of the debugger otherwise. */
    __HAL_AFIO_REMAP_SWJ_NOJTAG();
#elif defined(STM32F4)
    __HAL_RCC_PWR_CLK_ENABLE();
    __HAL_PWR_VOLTAGESCALING_CONFIG(PWR_REGULATOR_VOLTAGE_SCALE2);
    from.PLL.PLLM = 8;
    from.PLL.PLLN = 336;
    from.PLL.PLLP = RCC_PLLP_DIV4;
    from.PLL.PLLQ = 7;
#if defined(RCC_PLLR_SYSCLK_SUPPORT) || defined(STM32F446xx)
    from.PLL.PLLR = 2;
#endif
    to.ClockType |= RCC_CLOCKTYPE_PCLK2;
    to.APB1CLKDivider = RCC_HCLK_DIV2;
    to.APB2CLKDivider = RCC_HCLK_DIV1;
    const uint32_t latency = FLASH_LATENCY_2;
#elif defined(STM32H7)
    must(HAL_PWREx_ConfigSupply(PWR_LDO_SUPPLY));
    __HAL_PWR_VOLTAGESCALING_CONFIG(PWR_REGULATOR_VOLTAGE_SCALE1);
    while (!__HAL_PWR_GET_FLAG(PWR_FLAG_VOSRDY)) {}
    /* 400 MHz for the processor and 200 for its buses. */
    from.PLL.PLLM = 1;
    from.PLL.PLLN = 100;
    from.PLL.PLLP = 2;
    from.PLL.PLLQ = 4;
    from.PLL.PLLR = 2;
    from.PLL.PLLRGE = RCC_PLL1VCIRANGE_3;
    from.PLL.PLLVCOSEL = RCC_PLL1VCOWIDE;
    to.ClockType |= RCC_CLOCKTYPE_PCLK2 | RCC_CLOCKTYPE_D1PCLK1 | RCC_CLOCKTYPE_D3PCLK1;
    to.AHBCLKDivider = RCC_HCLK_DIV2;
    to.APB1CLKDivider = RCC_APB1_DIV2;
    to.APB2CLKDivider = RCC_APB2_DIV2;
    to.APB3CLKDivider = RCC_APB3_DIV2;
    to.APB4CLKDivider = RCC_APB4_DIV2;
    const uint32_t latency = FLASH_LATENCY_2;
#elif defined(STM32L0)
    __HAL_RCC_PWR_CLK_ENABLE();
    __HAL_PWR_VOLTAGESCALING_CONFIG(PWR_REGULATOR_VOLTAGE_SCALE1);
    from.PLL.PLLMUL = RCC_PLL_MUL12;
    from.PLL.PLLDIV = RCC_PLL_DIV3;
    to.ClockType |= RCC_CLOCKTYPE_PCLK2;
    const uint32_t latency = FLASH_LATENCY_1;
#elif defined(WIDE)
    __HAL_RCC_PWR_CLK_ENABLE();
#if defined(STM32L4)
    must(HAL_PWREx_ControlVoltageScaling(PWR_REGULATOR_VOLTAGE_SCALE1));
    from.PLL.PLLM = 1;
    from.PLL.PLLN = 20;
#if defined(RCC_PLLP_SUPPORT)
    from.PLL.PLLP = RCC_PLLP_DIV7;
#endif
#else
    must(HAL_PWREx_ControlVoltageScaling(PWR_REGULATOR_VOLTAGE_SCALE1_BOOST));
    from.PLL.PLLM = RCC_PLLM_DIV2;
    from.PLL.PLLN = 85;
    from.PLL.PLLP = RCC_PLLP_DIV2;
#endif
    from.PLL.PLLQ = RCC_PLLQ_DIV2;
    from.PLL.PLLR = RCC_PLLR_DIV2;
    to.ClockType |= RCC_CLOCKTYPE_PCLK2;
    const uint32_t latency = FLASH_LATENCY_4;
#else
    must(HAL_PWREx_ControlVoltageScaling(PWR_REGULATOR_VOLTAGE_SCALE1));
    from.PLL.PLLM = RCC_PLLM_DIV1;
    from.PLL.PLLN = 16;
    from.PLL.PLLP = RCC_PLLP_DIV2;
#if defined(RCC_PLLQ_SUPPORT)
    from.PLL.PLLQ = RCC_PLLQ_DIV2;
#endif
    from.PLL.PLLR = RCC_PLLR_DIV2;
    const uint32_t latency = FLASH_LATENCY_2;
#endif
    must(HAL_RCC_OscConfig(&from));
    must(HAL_RCC_ClockConfig(&to, latency));
#if defined(STM32F1)
    RCC_PeriphCLKInitTypeDef slower = {.PeriphClockSelection = RCC_PERIPHCLK_ADC, .AdcClockSelection = RCC_ADCPCLK2_DIV6};
    must(HAL_RCCEx_PeriphCLKConfig(&slower));
#endif
}

static void pins(GPIO_TypeDef* port, uint32_t which, uint32_t mode, uint32_t pull, uint32_t function) {
    GPIO_InitTypeDef how = {.Pin = which, .Mode = mode, .Pull = pull, .Speed = GPIO_SPEED_FREQ_HIGH};
#if !defined(STM32F1)
    how.Alternate = function;
#else
    (void)function;
#endif
    HAL_GPIO_Init(port, &how);
}

static void dma(DMA_HandleTypeDef* of, Channel* channel, uint32_t request, uint32_t way, int is_wide) {
    of->Instance = channel;
#if defined(STM32F4)
    of->Init.Channel = request;
#elif defined(STM32G0) || defined(STM32L0) || defined(WIDE) || defined(STM32H7)
    of->Init.Request = request;
#else
    (void)request;
#endif
    of->Init.Direction = way;
    of->Init.PeriphInc = DMA_PINC_DISABLE;
    of->Init.MemInc = DMA_MINC_ENABLE;
    of->Init.PeriphDataAlignment = is_wide ? DMA_PDATAALIGN_HALFWORD : DMA_PDATAALIGN_BYTE;
    of->Init.MemDataAlignment = is_wide ? DMA_MDATAALIGN_HALFWORD : DMA_MDATAALIGN_BYTE;
    of->Init.Mode = DMA_NORMAL;
    of->Init.Priority = DMA_PRIORITY_LOW;
    must(HAL_DMA_Init(of));
}

/* The functions of the pins. */
#if defined(STM32F0)
enum { SERIAL = 1, TWO_WIRES = 1, THREE_WIRES = 0, DIMS = 1 };
#elif defined(STM32F4)
enum { SERIAL = 7, TWO_WIRES = 4, THREE_WIRES = 5, DIMS = 2 };
#elif defined(STM32L0)
enum { SERIAL = 4, TWO_WIRES = 1, THREE_WIRES = 0, DIMS = 4, LOW = 6 };
#elif defined(STM32G4)
enum { SERIAL = 7, TWO_WIRES = 4, THREE_WIRES = 5, DIMS = 2, LOW = 12 };
#elif defined(STM32H7)
enum { SERIAL = 7, TWO_WIRES = 4, THREE_WIRES = 5, DIMS = 2, LOW = 8 };
#elif defined(STM32L4) && defined(TIM3)
enum { SERIAL = 7, TWO_WIRES = 4, THREE_WIRES = 5, DIMS = 2, LOW = 8 };
#elif defined(STM32L4)
enum { SERIAL = 7, TWO_WIRES = 4, THREE_WIRES = 5, DIMS = 1, LOW = 8 };
#else
enum { SERIAL = 1, TWO_WIRES = 6, THREE_WIRES = 0, DIMS = 1 };
#endif

/* The clock of the timers, in MHz: on APB1, and twice that if it is slower. */
static uint32_t timers(void) {
    const uint32_t clock = HAL_RCC_GetPCLK1Freq();
    return (clock == HAL_RCC_GetHCLKFreq() ? clock : 2 * clock) / 1000000;
}

static void parts(void) {
    __HAL_RCC_GPIOA_CLK_ENABLE();
    __HAL_RCC_GPIOB_CLK_ENABLE();
#if defined(STM32L031xx)
    __HAL_RCC_USART2_CLK_ENABLE();
#else
    __HAL_RCC_USART1_CLK_ENABLE();
#endif
    __HAL_RCC_I2C1_CLK_ENABLE();
    __HAL_RCC_SPI1_CLK_ENABLE();
#if defined(STM32L0)
    __HAL_RCC_TIM22_CLK_ENABLE();
#elif defined(STM32L4) && !defined(TIM3)
    __HAL_RCC_TIM2_CLK_ENABLE();
#else
    __HAL_RCC_TIM3_CLK_ENABLE();
#endif
#if defined(STM32H7)
    __HAL_RCC_ADC12_CLK_ENABLE();
#elif defined(STM32G4)
    __HAL_RCC_ADC12_CLK_ENABLE();
    __HAL_RCC_DMAMUX1_CLK_ENABLE();
    __HAL_RCC_DMA2_CLK_ENABLE();
#elif defined(STM32G0) || defined(STM32L4)
    __HAL_RCC_ADC_CLK_ENABLE();
#else
    __HAL_RCC_ADC1_CLK_ENABLE();
#endif
    __HAL_RCC_DMA1_CLK_ENABLE();
#if defined(STM32F4) || defined(STM32H7)
    __HAL_RCC_DMA2_CLK_ENABLE();
#endif
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_SET);
    pins(GPIOA, GPIO_PIN_4, GPIO_MODE_OUTPUT_PP, GPIO_NOPULL, 0);
    pins(GPIOB, GPIO_PIN_0 | GPIO_PIN_1, GPIO_MODE_OUTPUT_PP, GPIO_NOPULL, 0);
    pins(GPIOB, GPIO_PIN_5, GPIO_MODE_INPUT, GPIO_PULLUP, 0);
    pins(GPIOA, GPIO_PIN_0, GPIO_MODE_ANALOG, GPIO_NOPULL, 0);
    pins(GPIOA, GPIO_PIN_9, GPIO_MODE_AF_PP, GPIO_NOPULL, SERIAL);
#if defined(STM32F1)
    pins(GPIOA, GPIO_PIN_10, GPIO_MODE_INPUT, GPIO_PULLUP, 0);
    pins(GPIOA, GPIO_PIN_6, GPIO_MODE_INPUT, GPIO_NOPULL, 0);
    pins(GPIOA, GPIO_PIN_5 | GPIO_PIN_7, GPIO_MODE_AF_PP, GPIO_NOPULL, 0);
    __HAL_AFIO_REMAP_TIM3_PARTIAL();
#else
    pins(GPIOA, GPIO_PIN_10, GPIO_MODE_AF_PP, GPIO_PULLUP, SERIAL);
    pins(GPIOA, GPIO_PIN_5 | GPIO_PIN_6 | GPIO_PIN_7, GPIO_MODE_AF_PP, GPIO_NOPULL, THREE_WIRES);
#endif
    pins(GPIOB, TWO_WIRE_PINS, GPIO_MODE_AF_OD, GPIO_NOPULL, TWO_WIRES);
    pins(GPIOB, DIMMED, GPIO_MODE_AF_PP, GPIO_NOPULL, DIMS);

    /* A tick is a microsecond: every 10 ms it is over. */
    blink.Instance = TIMER;
    blink.Init.Prescaler = timers() - 1;
    blink.Init.CounterMode = TIM_COUNTERMODE_UP;
    blink.Init.Period = 9999;
    must(HAL_TIM_PWM_Init(&blink));
    TIM_OC_InitTypeDef dimmed = {.OCMode = TIM_OCMODE_PWM1, .Pulse = 2500, .OCPolarity = TIM_OCPOLARITY_HIGH};
    must(HAL_TIM_PWM_ConfigChannel(&blink, &dimmed, DIMMER));
    must(HAL_TIM_PWM_Start(&blink, DIMMER));
    __HAL_TIM_CLEAR_FLAG(&blink, TIM_FLAG_UPDATE);
    must(HAL_TIM_Base_Start_IT(&blink));

    uart.Instance = SERIAL_PORT;
    uart.Init.BaudRate = 115200;
    uart.Init.WordLength = UART_WORDLENGTH_8B;
    uart.Init.StopBits = UART_STOPBITS_1;
    uart.Init.Parity = UART_PARITY_NONE;
    uart.Init.Mode = UART_MODE_TX_RX;
    must(HAL_UART_Init(&uart));

    i2c.Instance = I2C1;
#if defined(STM32F0)
    /* ST's values for 100 kHz of a clock of 8 MHz. */
    i2c.Init.Timing = 0x10420F13;
#elif defined(STM32G0)
    /* And of 64 MHz. */
    i2c.Init.Timing = 0x10B17DB5;
#elif defined(STM32L0)
    /* Of 32, of 80, of 170 and of 100 MHz. */
    i2c.Init.Timing = 0x00707CBB;
#elif defined(STM32L4)
    i2c.Init.Timing = 0x10909CEC;
#elif defined(STM32G4)
    i2c.Init.Timing = 0x40B285C2;
#elif defined(STM32H7)
    i2c.Init.Timing = 0x10C0ECFF;
#else
    i2c.Init.ClockSpeed = 100000;
    i2c.Init.DutyCycle = I2C_DUTYCYCLE_2;
#endif
    i2c.Init.AddressingMode = I2C_ADDRESSINGMODE_7BIT;
    must(HAL_I2C_Init(&i2c));

    spi.Instance = SPI1;
    spi.Init.Mode = SPI_MODE_MASTER;
    spi.Init.Direction = SPI_DIRECTION_2LINES;
    spi.Init.DataSize = SPI_DATASIZE_8BIT;
    spi.Init.NSS = SPI_NSS_SOFT;
    spi.Init.BaudRatePrescaler = SPI_BAUDRATEPRESCALER_64;
    spi.Init.FirstBit = SPI_FIRSTBIT_MSB;
    must(HAL_SPI_Init(&spi));

    adc.Instance = ADC1;
#if !defined(STM32F1)
    adc.Init.ClockPrescaler = ADC_CLOCK_SYNC_PCLK_DIV4;
    adc.Init.Resolution = ADC_RESOLUTION_12B;
    adc.Init.EOCSelection = ADC_EOC_SINGLE_CONV;
    adc.Init.ExternalTrigConvEdge = ADC_EXTERNALTRIGCONVEDGE_NONE;
#endif
#if !defined(STM32H7)
    adc.Init.DataAlign = ADC_DATAALIGN_RIGHT;
#endif
    adc.Init.ExternalTrigConv = ADC_SOFTWARE_START;
#if defined(STM32H7)
    adc.Init.NbrOfConversion = 1;
    adc.Init.ConversionDataManagement = ADC_CONVERSIONDATA_DR;
#elif defined(STM32L0)
    adc.Init.SamplingTime = ADC_SAMPLETIME_79CYCLES_5;
#elif defined(STM32F1) || defined(STM32F4) || defined(WIDE)
    adc.Init.NbrOfConversion = 1;
#elif defined(STM32G0)
    adc.Init.NbrOfConversion = 1;
    adc.Init.SamplingTimeCommon1 = ADC_SAMPLETIME_79CYCLES_5;
#endif
    must(HAL_ADC_Init(&adc));
    ADC_ChannelConfTypeDef channel = {.Channel = ADC_CHANNEL_0};
#if defined(STM32L4)
    channel.Channel = ADC_CHANNEL_5;
#elif defined(STM32G4)
    channel.Channel = ADC_CHANNEL_1;
#elif defined(STM32H7)
    channel.Channel = ADC_CHANNEL_16;
#endif
#if defined(STM32F0)
    channel.Rank = ADC_RANK_CHANNEL_NUMBER;
    channel.SamplingTime = ADC_SAMPLETIME_71CYCLES_5;
#elif defined(STM32F1)
    channel.Rank = ADC_REGULAR_RANK_1;
    channel.SamplingTime = ADC_SAMPLETIME_71CYCLES_5;
#elif defined(STM32F4)
    channel.Rank = 1;
    channel.SamplingTime = ADC_SAMPLETIME_84CYCLES;
#elif defined(STM32L0)
    channel.Rank = ADC_RANK_CHANNEL_NUMBER;
#elif defined(WIDE) || defined(STM32H7)
    channel.Rank = ADC_REGULAR_RANK_1;
#if defined(STM32H7)
    channel.SamplingTime = ADC_SAMPLETIME_64CYCLES_5;
#else
    channel.SamplingTime = ADC_SAMPLETIME_92CYCLES_5;
#endif
    channel.SingleDiff = ADC_SINGLE_ENDED;
    channel.OffsetNumber = ADC_OFFSET_NONE;
#else
    channel.Rank = ADC_REGULAR_RANK_1;
    channel.SamplingTime = ADC_SAMPLINGTIME_COMMON_1;
#endif
    must(HAL_ADC_ConfigChannel(&adc, &channel));
#if defined(STM32L0) || defined(WIDE)
    must(HAL_ADCEx_Calibration_Start(&adc, ADC_SINGLE_ENDED));
#elif defined(STM32H7)
    must(HAL_ADCEx_Calibration_Start(&adc, ADC_CALIB_OFFSET, ADC_SINGLE_ENDED));
#elif !defined(STM32F4)
    must(HAL_ADCEx_Calibration_Start(&adc));
#endif
#if defined(WIDE) && defined(ADC2)
    /* The second one measures the same pin. */
    other = adc;
    other.Instance = ADC2;
    other.State = HAL_ADC_STATE_RESET;
    must(HAL_ADC_Init(&other));
    must(HAL_ADC_ConfigChannel(&other, &channel));
    must(HAL_ADCEx_Calibration_Start(&other, ADC_SINGLE_ENDED));
#endif
#if defined(STM32L0) || defined(WIDE) || defined(STM32H7)
    __HAL_RCC_LPUART1_CLK_ENABLE();
#if defined(STM32H7)
#define LOW_PIN GPIOB, GPIO_PIN_6
#else
#define LOW_PIN GPIOA, GPIO_PIN_2
#endif
    pins(LOW_PIN, GPIO_MODE_AF_PP, GPIO_NOPULL, LOW);
    low = uart;
    low.Instance = LPUART1;
    low.gState = HAL_UART_STATE_RESET;
    low.Init.BaudRate = 57600;
    low.Init.Mode = UART_MODE_TX;
    must(HAL_UART_Init(&low));
#endif

#if defined(SHARED)
    /* The USART's is at the second place of its two. */
    __HAL_RCC_SYSCFG_CLK_ENABLE();
#if !defined(STM32F091xC)
    SYSCFG->CFGR1 |= SYSCFG_CFGR1_USART1TX_DMA_RMP;
#else
    __HAL_DMA1_REMAP(HAL_DMA1_CH4_USART1_TX);
    __HAL_DMA1_REMAP(HAL_DMA1_CH1_ADC);
    __HAL_DMA1_REMAP(HAL_DMA1_CH2_SPI1_RX);
#endif
#endif
    dma(&uart_out, UART_OUT, DMA_MEMORY_TO_PERIPH, 0);
    dma(&adc_in, ADC_IN, DMA_PERIPH_TO_MEMORY, 1);
    __HAL_LINKDMA(&uart, hdmatx, uart_out);
    __HAL_LINKDMA(&adc, DMA_Handle, adc_in);
    for (unsigned n = 0; n < sizeof channels / sizeof *channels; n++) HAL_NVIC_EnableIRQ(channels[n]);
    for (unsigned n = 0; n < sizeof buses / sizeof *buses; n++) HAL_NVIC_EnableIRQ(buses[n]);
    HAL_NVIC_EnableIRQ(BLINKS);
    HAL_NVIC_EnableIRQ(SERIAL_IRQ);
#if defined(STM32H7)
    HAL_NVIC_EnableIRQ(SPI1_IRQn);
#endif
}

static void temperature(void) {
    uint8_t seen[2] = {0};
    const uint8_t nobody = HAL_I2C_IsDeviceReady(&i2c, 0x49 << 1, 1, 10) != HAL_OK;
    hex(&nobody, 1);
    must(HAL_I2C_Mem_Read(&i2c, 0x48 << 1, 0, I2C_MEMADD_SIZE_8BIT, seen, 2, 100));
    hex(seen, 2);
    must(HAL_I2C_Mem_Read_IT(&i2c, 0x48 << 1, 0, I2C_MEMADD_SIZE_8BIT, seen, 1));
    until_done();
    hex(seen, 1);
#if defined(SHARED) && defined(STM32F091xC)
    __HAL_DMA1_REMAP(HAL_DMA1_CH3_I2C1_RX);
#endif
    dma(&i2c_in, I2C_IN, DMA_PERIPH_TO_MEMORY, 0);
    __HAL_LINKDMA(&i2c, hdmarx, i2c_in);
    must(HAL_I2C_Mem_Read_DMA(&i2c, 0x48 << 1, 0, I2C_MEMADD_SIZE_8BIT, seen, 2));
    until_done();
    hex(seen, 2);
    while (HAL_I2C_GetState(&i2c) != HAL_I2C_STATE_READY) {}
    HAL_DMA_DeInit(&i2c_in);
}

static void registers(void) {
    const uint8_t write[] = {0x10, 0x5a}, read[] = {0xa0, 0, 0};
    uint8_t seen[3];
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_RESET);
    must(HAL_SPI_Transmit(&spi, write, 2, 100));
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_SET);
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_RESET);
    must(HAL_SPI_TransmitReceive(&spi, read, seen, 3, 100));
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_SET);
    hex(seen + 1, 2);
#if defined(SHARED) && defined(STM32F091xC)
    __HAL_DMA1_REMAP(HAL_DMA1_CH3_SPI1_TX);
#endif
    dma(&spi_in, SPI_IN, DMA_PERIPH_TO_MEMORY, 0);
    dma(&spi_out, SPI_OUT, DMA_MEMORY_TO_PERIPH, 0);
    __HAL_LINKDMA(&spi, hdmarx, spi_in);
    __HAL_LINKDMA(&spi, hdmatx, spi_out);
    seen[1] = seen[2] = 0;
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_RESET);
    must(HAL_SPI_TransmitReceive_DMA(&spi, (uint8_t*)read, seen, 3));
    until_done();
    HAL_GPIO_WritePin(GPIOA, GPIO_PIN_4, GPIO_PIN_SET);
    hex(seen + 1, 2);
    HAL_DMA_DeInit(&spi_in);
    HAL_DMA_DeInit(&spi_out);
}

static void volts(void) {
    must(HAL_ADC_Start(&adc));
    must(HAL_ADC_PollForConversion(&adc, 10));
    uint16_t seen = (uint16_t)HAL_ADC_GetValue(&adc);
    HAL_ADC_Stop(&adc);
    const uint8_t first[] = {(uint8_t)(seen >> 8), (uint8_t)seen};
    hex(first, 2);
    static uint32_t by_dma;
    by_dma = 0;
#if defined(STM32H7)
    /* It refuses to be asked with this set. */
    adc.Init.ConversionDataManagement = ADC_CONVERSIONDATA_DMA_ONESHOT;
#endif
    must(HAL_ADC_Start_DMA(&adc, &by_dma, 1));
    until_done();
    HAL_ADC_Stop_DMA(&adc);
    const uint8_t second[] = {(uint8_t)(by_dma >> 8), (uint8_t)by_dma};
    hex(second, 2);
}

#if defined(WIDE) && defined(ADC2)
/* Both at the same time. */
static void both(void) {
    must(HAL_ADC_Start(&adc));
    must(HAL_ADC_Start(&other));
    must(HAL_ADC_PollForConversion(&adc, 10));
    must(HAL_ADC_PollForConversion(&other, 10));
    const uint32_t seen[] = {HAL_ADC_GetValue(&adc), HAL_ADC_GetValue(&other)};
    HAL_ADC_Stop(&adc);
    HAL_ADC_Stop(&other);
    const uint8_t all[] = {(uint8_t)(seen[0] >> 8), (uint8_t)seen[0], (uint8_t)(seen[1] >> 8), (uint8_t)seen[1]};
    hex(all, 4);
}
#endif

int main(void) {
#if defined(STM32H7)
    /* The one for data goes off again: with it on, DMA needs more care. */
    SCB_EnableICache();
    SCB_EnableDCache();
    SCB_DisableDCache();
#endif
    HAL_Init();
    clocks();
    parts();
    text("ready\n");
    must(HAL_UART_Receive_IT(&uart, &letter, 1));
    while (1) {
        HAL_GPIO_WritePin(GPIOB, GPIO_PIN_1, HAL_GPIO_ReadPin(GPIOB, GPIO_PIN_5) ? GPIO_PIN_RESET : GPIO_PIN_SET);
        const uint8_t now = heard;
        if (!now) continue;
        heard = 0;
        if (now == 't') temperature();
        else if (now == 's') registers();
        else if (now == 'v') volts();
#if defined(WIDE) && defined(ADC2)
        else if (now == 'w') both();
#endif
#if defined(STM32L0) || defined(WIDE) || defined(STM32H7)
        else if (now == 'l') must(HAL_UART_Transmit(&low, (const uint8_t*)"low", 3, 100));
#endif
        else if (now == 'd') {
            static const uint8_t by_dma[] = "by DMA";
            must(HAL_UART_Transmit_DMA(&uart, by_dma, 6));
            while (HAL_UART_GetState(&uart) & 1) {}
        } else {
            text((const char[]){(char)now, 0});
            continue;
        }
        text("\n");
    }
}

/* Sleeps until the button at PB5 is pressed, and toggles the light at PB1 each
   time: with registers alone, by the clock that the chip starts with. */
#if defined(STM32F4)
#include "stm32f4xx.h"
#define HANDLER EXTI9_5_IRQHandler
#define NUMBER EXTI9_5_IRQn
#elif defined(STM32F1)
#include "stm32f1xx.h"
#define HANDLER EXTI9_5_IRQHandler
#define NUMBER EXTI9_5_IRQn
#elif defined(STM32F0)
#include "stm32f0xx.h"
#define HANDLER EXTI4_15_IRQHandler
#define NUMBER EXTI4_15_IRQn
#else
#include "stm32g0xx.h"
#define HANDLER EXTI4_15_IRQHandler
#define NUMBER EXTI4_15_IRQn
#endif

void HANDLER(void) {
#if defined(STM32G0)
    EXTI->FPR1 = 1 << 5;
#else
    EXTI->PR = 1 << 5;
#endif
    GPIOB->ODR ^= 1 << 1;
}

int main(void) {
#if defined(STM32F1)
    RCC->APB2ENR |= RCC_APB2ENR_IOPBEN | RCC_APB2ENR_AFIOEN;
    GPIOB->CRL = (GPIOB->CRL & ~0x00f000f0u) | 0x00800020u;
    GPIOB->BSRR = 1 << 5;
    AFIO->EXTICR[1] = 0x10;
#else
#if defined(STM32F4)
    RCC->AHB1ENR |= RCC_AHB1ENR_GPIOBEN;
    RCC->APB2ENR |= RCC_APB2ENR_SYSCFGEN;
    SYSCFG->EXTICR[1] = 0x10;
#elif defined(STM32F0)
    RCC->AHBENR |= RCC_AHBENR_GPIOBEN;
    RCC->APB2ENR |= RCC_APB2ENR_SYSCFGEN;
    SYSCFG->EXTICR[1] = 0x10;
#else
    RCC->IOPENR |= RCC_IOPENR_GPIOBEN;
    EXTI->EXTICR[1] = 0x100;
#endif
    GPIOB->MODER = (GPIOB->MODER & ~0xc0cu) | 0x4;
    GPIOB->PUPDR |= 1 << 10;
#endif
    /* The pull-up takes a moment. */
    for (volatile int n = 0; n < 50; n++) {}
#if defined(STM32G0)
    EXTI->IMR1 |= 1 << 5;
    EXTI->FTSR1 |= 1 << 5;
#else
    EXTI->IMR |= 1 << 5;
    EXTI->FTSR |= 1 << 5;
#endif
    NVIC_EnableIRQ(NUMBER);
    while (1) __WFI();
}

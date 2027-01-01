/* Keeps something in its own flash, with ST's drivers: clears the last page,
   writes to it, clears it again and writes something else. The light at PB1
   goes on when each time there was what there should be. */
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

extern const char flash_end[];
#if defined(STM32F4) || defined(STM32H7)
#define PAGE 0x20000u
#else
#define PAGE FLASH_PAGE_SIZE
#endif
#define LAST ((uint32_t)flash_end - PAGE)
/* An L0 clears its flash to zeros. */
#if defined(STM32L0)
#define CLEAR 0u
#else
#define CLEAR 0xffffffffu
#endif

void SysTick_Handler(void) { HAL_IncTick(); }

static uint32_t at(uint32_t place) { return *(volatile uint32_t*)(LAST + place); }

static int clear(void) {
    uint32_t wrong = 0;
    FLASH_EraseInitTypeDef what = {0};
#if defined(STM32F4)
    what.TypeErase = FLASH_TYPEERASE_SECTORS;
    what.Sector = FLASH_SECTOR_5;
    what.NbSectors = 1;
    what.VoltageRange = FLASH_VOLTAGE_RANGE_3;
#elif defined(STM32H7)
    /* The last of the second bank. */
    what.TypeErase = FLASH_TYPEERASE_SECTORS;
    what.Banks = FLASH_BANK_2;
    what.Sector = FLASH_SECTOR_7;
    what.NbSectors = 1;
    what.VoltageRange = FLASH_VOLTAGE_RANGE_3;
#else
    what.TypeErase = FLASH_TYPEERASE_PAGES;
    what.NbPages = 1;
#if defined(STM32L4) || defined(STM32G4)
    what.Banks = FLASH_BANK_2;
    what.Page = (LAST - FLASH_BASE) / PAGE - 128 * (FLASH_BANK_SIZE / 0x40000u);
#elif defined(STM32G0)
    what.Banks = FLASH_BANK_1;
    what.Page = (LAST - FLASH_BASE) / PAGE;
#else
    what.PageAddress = LAST;
#endif
#endif
    return HAL_FLASHEx_Erase(&what, &wrong) == HAL_OK && at(0) == CLEAR && at(4) == CLEAR && at(PAGE - 4) == CLEAR;
}

static int keep(uint32_t first, uint32_t second) {
#if defined(STM32H7)
    static uint32_t all[8];
    all[0] = first, all[1] = second;
    const int done = HAL_FLASH_Program(FLASH_TYPEPROGRAM_FLASHWORD, LAST, (uint32_t)all) == HAL_OK;
#elif defined(STM32L4) || defined(STM32G4) || defined(STM32G0)
    const int done = HAL_FLASH_Program(FLASH_TYPEPROGRAM_DOUBLEWORD, LAST, (uint64_t)second << 32 | first) == HAL_OK;
#else
    const int done = HAL_FLASH_Program(FLASH_TYPEPROGRAM_WORD, LAST, first) == HAL_OK
        && HAL_FLASH_Program(FLASH_TYPEPROGRAM_WORD, LAST + 4, second) == HAL_OK;
#endif
    return done && at(0) == first && at(4) == second;
}

int main(void) {
    HAL_Init();
    __HAL_RCC_GPIOB_CLK_ENABLE();
    GPIO_InitTypeDef light = {.Pin = GPIO_PIN_1, .Mode = GPIO_MODE_OUTPUT_PP, .Speed = GPIO_SPEED_FREQ_LOW};
    HAL_GPIO_Init(GPIOB, &light);
    const int is_open = HAL_FLASH_Unlock() == HAL_OK;
    if (is_open && clear() && keep(0x12345678, 0x9abcdef0) && clear() && keep(7, 0) && HAL_FLASH_Lock() == HAL_OK)
        HAL_GPIO_WritePin(GPIOB, GPIO_PIN_1, GPIO_PIN_SET);
    while (1) {}
}

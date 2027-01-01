/* Writes to where nothing is, or goes there. */
int main(void) {
#if defined(STM32F1)
    ((void (*)(void))0x20010001)();
#else
    *(volatile unsigned*)0xf0000000 = 1;
#endif
    while (1) {}
}

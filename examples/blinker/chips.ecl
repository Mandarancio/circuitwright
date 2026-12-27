# Parts of our own. `main.ecl` takes from here what it needs.

part ne555 {
    left   2 TRIG, 6 THRES, 5 CONT, 4 RESET
    right  3 OUT, 7 DISCH
    top    8 VCC
    bottom 1 GND
    footprint "Package_DIP:DIP-8_W7.62mm"
    model "models.lib"
}

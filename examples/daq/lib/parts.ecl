# Parts of our own.

# The socket of a PMOD host. KiCad counts the pads of the 2x6 socket to and fro
# from one end; Digilent counts along the rows from the other, so pin 1 of the
# PMOD is pad 11 and its 3.3 V, pins 6 and 12, are pads 1 and 2.
part pmod_host {
    left  11 IO1, 9 IO2, 7 IO3, 5 IO4, 3 GND, 1 VCC
    right 12 IO5, 10 IO6, 8 IO7, 6 IO8, 4 GND, 2 VCC
    footprint "Connector_PinSocket_2.54mm:PinSocket_2x06_P2.54mm_Horizontal"
}

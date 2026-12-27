# RC filters.

circuit lowpass {
    input in
    output out
    param r = 1k
    param c = 100nF     # 1.6 kHz with 1k

    R1 = r
    C1 = c

    in -- R1 -- out -- C1 -- GND
}

# The second stage is ten times the first one's impedance, not to load it.
circuit second_order {
    input in
    output out

    A = lowpass { in = in }
    B = lowpass { in = A.out, out = out, r = 10k, c = 10nF }
}

# A bench to try the filters on. A file that imports this one as a module
# gets the circuits only.
VCC = 1V
Bench = second_order { in = VCC }

simulate {
    ac 1Hz to 1MHz
}

# Parts and libraries

![The Parts view with a search for a timer](images/parts.png)

## Find a part

Open **Parts** (`Ctrl+P`) and search by a name or by what the part does. It searches KiCad's libraries, your own and
those of the project. **Add to the code** puts the part into the open file; you can also drag it onto the schematic.

On the command line:

```sh
circuitwright-cli part search buck converter
circuitwright-cli part show "Timer:NE555P"
```

In the code, a part of a library is its name in quotes:

```ecl
U1 = "Timer:NE555P" pkg="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"
```

## A part that you do not have

- **From a part site:** SnapMagic, Ultra Librarian and SamacSys need an account of your own there. Circuitwright opens
  their page in your browser, notices the download and offers to import it.
- **From files:** **Parts > Import parts…** takes KiCad's `.kicad_sym` and `.kicad_mod` files, or a `.zip` of them.
- **On sale:** **On sale** searches the parts of JLCPCB and LCSC. Their drawings come from EasyEDA's library, whose
  licence you accept first in the settings. Read it: it allows commercial designs only within EasyEDA.
- **By hand:** **Parts > New part…** makes one with a standard package. Or write it:

```ecl
part sensor {
    left   1 VDD, 2 SDA, 3 SCL
    right  4 GND, 5 INT
    footprint "Package_TO_SOT_SMD:SOT-23-5"
}
```

Compare each symbol and footprint from the internet with the data sheet. Mistakes in them are common.

## Where parts are kept

Imported parts go to the `library/` folder of the project, which belongs in version control with the code, or to your own
library for all projects.

## Rules for a part

The linter can know what a chip needs, such as a pull-up on its reset pin. **Parts > Rules from a data sheet or
reference design…** suggests such rules from a PDF or a design that works. They do nothing until you approve
them in **Problems**. See [Rules of the linter](rules.md).

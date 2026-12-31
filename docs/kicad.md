# Working with KiCad

Circuitwright reads and writes KiCad 10 projects. Each direction needs KiCad 10 on your computer.

## From KiCad to code

Choose **Import from KiCad…** in the welcome dialog or **File > Import a KiCad project…**, or:

```sh
circuitwright-cli import amp/amp.kicad_pro amp-ecl
```

You get a new folder with a file for each sheet and `board.ecl` with the parts, tracks, vias and planes where they were.
Your KiCad project stays as it is. The nets are compared with KiCad's before anything is kept.
What could not be taken over is listed at the beginning of `main.ecl`: read that first. The drawing of the schematic is made anew.

## From code to KiCad

| | `export` | `build` |
|---|---|---|
| For | going on with the design in KiCad | looking at it, and making the board |
| Menu | **File > Export as KiCad project** | **File > Build KiCad files, netlist and parts list** |
| Folder | `kicad/` | `build/` |
| Files changed in KiCad | are kept, unless you say `--force` | are replaced |

Changes made in KiCad do not come back by themselves. Import the project again, into a new folder.

## KiCad's checks

**Check with KiCad** in **Problems**, or `check --kicad`, runs KiCad's electrical and design rule checks and
compares the board with the schematic. Each finding leads to its line in the code. If one is meant to be so, add its name to the line:

```ecl
J1 = connector 4   # allow: courtyards_overlap  the shield goes over it
```

## KiCad's rules

A `.kicad_dru` file of design rules and the severities of KiCad's checks belong to the project. **File > Checks and
KiCad rules…** shows them and imports those of another project. The autorouter follows the rules on clearance and track width, and a warning
names the ones it does not understand. The files are described in [KiCad's checks](cli.md#kicads-checks).

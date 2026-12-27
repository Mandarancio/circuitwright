# Retarget: open-source EDA product (2026-12-12)

Decision: abandon atopile (registry behind auth, CLI in maintenance mode,
not open). Build **circuitwright** as a truly open-source, editor-integrated EDA
product: Python core + Emacs plugin, orchestrating only open tools.

## Product shape

```
Editor (Emacs plugin, later: Helix/VSCode/LSP)
        │  commands, keymaps, dashboard, AI diffs
        ▼
circuitwright Python core  (this repo: python/circuitwright/)
        │
        ├── circuit model      netlist IR (nodes, parts, params, nets)
        ├── parts              local library + open sourcing (see below)
        ├── exporters          KiCad 10 .kicad_sch/.kicad_pcb writer (sexpr)
        ├── sim                ngspice netlist gen, run, raw parse, gnuplot
        ├── thermal            RC junction-to-ambient + XSPICE hook
        ├── mech               FreeCAD MCP client, STEP/DXF handling
        └── viz                kicad-cli SVG/3D-PDF/GLB renders
```

## Backend choices (all open source, all verified installed)

| Concern | Choice | Status |
|---|---|---|
| EDA file format | KiCad 10 s-expressions (text, fully open) | kicad-cli 10.0.8 installed |
| Schematic write | own sexpr writer (cw-kicad Rust work reusable) | verified kicad-cli renders our output (US-025/027) |
| PCB | kicad-cli export (svg/3dpdf/glb/gerbers), pcbnew IPC later | installed |
| Simulation | ngspice (installed) + XSPICE; Xyce optional (not installed) | ngspice-47 |
| Plotting | gnuplot (installed) | ok |
| Thermal | RC model now; Elmer FEM/ccx optional later (not installed) | ok |
| Mechanical | FreeCAD via MCP (`freecadcmd` + MCP server) | installed |
| Horizon EDA | optional alternate exporter (GPLv3, python module); NOT a dependency | not installed |

Why KiCad as the canonical output and not Horizon: KiCad 10 is the only
toolchain here with a complete CLI (schematic/PCB export, 3D, gerbers, DRC,
ERC) and stable text formats. Horizon is kept as a stretch alternate backend.

## Circuit description: Python, not a custom DSL

atopile's value was "circuit as code". Replacement is plain Python
(function-based composition), which is:
- open source, zero registry, zero lock-in
- directly editable in any editor, AI-friendly (diffs are Python)
- testable with pytest

```python
from circuitwright import Circuit, Part, Net, rail

@Circuit
def led_driver():
    vcc = rail("3V3")
    r1 = Part("resistor", R="10kohm", package="R0402")
    d1 = Part("led", part="SK6805-EC20")
    vcc >> r1 >> d1.anode
    d1.cathode >> Net("GND")
```

The existing Rust `cw-netlist` (1.6k LOC) flattening/naming logic and
`cw-kicad` (5.7k LOC) sexpr machinery are ported to Python where useful;
the Python core is the product, Rust crates become a reference.

## Parts sourcing (the "import from the web" story)

Open data only:
1. **jlcparts SQLite dataset** (yaqwsx/jlcparts, MIT) — ~100k LCSC catalog
   snapshot with parametric search; refreshable from published releases.
2. **Live LCSC search** via wmsc.lcsc.com (unofficial, rate-limited) for
   stock/price/datasheet lookups of specific part numbers.
3. **Local library first**: `<project>/parts/` with .kicad_sym/.kicad_mod/
   .step — same layout atopile used, so led_badge's 21 parts import as-is.
4. Digi-Key/Mouser APIs are NOT used (proprietary ToS, keys). jlcparts +
   LCSC covers the open-source-fabrication path (JLCPCB assembly).

Part record: `{mpn, manufacturer, lcsc_id, package, params, symbol, footprint,
step3d, datasheet_url}`; importer writes KiCad symbol/footprint refs.

## Simulation pipeline

- `.ato`-style circuit → SPICE netlist (same converter idea as
  `atopile--ato-to-spice`, now from the Python IR).
- ngspice batch run, raw-file parse → gnuplot PNG, or embed in Emacs.
- Known quirk (memory): diode stacks / ±40kV ramps need
  `.options gmin=1e-9 reltol=1e-3 vntol=1e-4 abstol=1e-9 method=trap`.
- Electro-thermal: Rθja estimate per part (datasheet-derived field in the
  local library), optional XSPICE electro-thermal models later.

## Editor integration

Phase 1: Emacs package `circuitwright-emacs` (replaces atopile-emacs; same
keymap conventions: SPC o menu in helix-space-map, C-c local keys).
Phase 2: the Python core exposes a CLI (`circuitwright build|sim|bom|render|part`)
so ANY editor (Helix via LSP/egils, VSCode, Neovim) can drive it; the Emacs
plugin is then just a client of that CLI. This is the "single product,
modern editor" story: one core, thin editor shells.

## Milestones

- M1  [x] Python core: IR + KiCad schematic writer + kicad-cli render loop
      (proved: write a schematic from Python, kicad-cli exports SVG).
- M2  [x] Emacs plugin v2 on the Python CLI: open/build/view/sim/BOM.
- M3  [x] Parts: jlcparts import + LCSC live lookup + local library import
      (`circuitwright parts import-jlcparts|import-local|search`).
- M4  [x] ngspice sim + plotting + thermal estimate wired through the IR.
- M5  [ ] FreeCAD MCP mech integration + 3D render (kicad-cli 3dpdf/glb).
- M6  [ ] PCB placement/routing assist + DRC loop; gerber export.
- M7  [ ] AI bridge (existing OpenAI/Anthropic client) on the Python core.

## Non-goals

- No proprietary cloud, no auth walls (the atopile failure mode).
- No custom GUI; editors are the GUI.
- No reimplementation of KiCad's PCB editor; we generate and drive it.
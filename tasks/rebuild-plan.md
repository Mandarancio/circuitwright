# elecagent Rebuild Plan

Branch: `rebuild`. Product: a single Rust application — an EDA workbench with
a side-by-side **code | view** layout, file-tree sidebar, and AI chat sidebar.
Everything open-source; KiCad 10 is the canonical interchange format.

## 1. Product shape

```
┌────────────┬─────────────────────────────┬──────────────┐
│            │  code editor  │  schematic   │              │
│  file /    │  (DSL source) │  / PCB / 3D  │  AI chat     │
│  project   ├───────────────┤  (view pane │              │
│  tree      │  netlist /    │   with tabs) │              │
│            │  simulation   │              │              │
│  (left)    │  plots        │              │  (right)     │
└────────────┴─────────────────────────────┴──────────────┘
```

- **Left sidebar**: file/project tree, open files, project settings, parts
  library browser, simulation runs list.
- **Center**: split view. Left half = DSL editor (syntax-highlighted,
  live-error underlines). Right half = interactive view (schematic canvas /
  PCB canvas / 3D viewer / plot pane) with tabs. The split ratio is
  user-draggable; either half can be maximized.
- **Right sidebar**: AI chat (ask, propose-edit-as-diff, explain netlist,
  generate circuit stubs). Local models (Ollama) or OpenAI-compatible
  endpoints; no cloud dependency required.

## 2. Architecture

### 2.1 Workspace layout (cargo workspace)

```
crates/
  elec-lang/      NEW  DSL: lexer, parser, AST, formatter, LSP-free diagnostics
  elec-doc/       NEW  Document model: Schematic/PCB/Project as a single
                       undoable document (evolve elec-core)
  elec-sch/       RENAME elec-kicad  (sexpr read/write, ERC, library)
  elec-pcb/       GROW from stub: zones, tracks, vias, DRC, gerber output
  elec-sim/       GROW: ngspice driver, raw parser, analysis runner
  elec-plot/      NEW  Plot widget data (x/y series, markers, cursors, axis)
  elec-thermal/   NEW  Thermal model (existing python sim.thermal_estimate port)
  elec-view3d/    NEW  3D viewer: load .step/.glb via egui + custom mesh render
                       or egui_glow, orbit/pan/zoom
  elec-ai/        GROW: chat client (OpenAI-compatible + Ollama), diff proposal
  elec-app/       THE application (egui), restructured around the layout above
  elec-cli/       headless CLI: build/sim/bom/thermal/render/gerber/view
elec-python/      EXISTING python core — stays as scripting/automation layer,
                  eventually deprecated once DSL covers its features
```

Dependency direction: `elec-app` → all crates; `elec-lang` → `elec-doc`;
`elec-doc` → geometry/selection/history only. No cycles.

### 2.2 Reuse map (what survives from the current code)

| Current crate | Fate |
|---|---|
| `elec-core` (3.5k LOC: Schematic, History, Selection, Placement) | → `elec-doc`, becomes the single source of truth for both editor and view |
| `elec-kicad` (5.8k LOC: sexpr, sch read/write, ERC, seed symbols) | → `elec-sch`, unchanged API |
| `elec-netlist` (1.7k LOC: netlist extraction, sheet flattening) | → folded into `elec-doc`/`elec-sch` |
| `elec-pcb`, `elec-sim`, `elec-ai` (stubs) | rewritten/grown |
| `elec-app` view.rs canvas (~1000 LOC egui interactive canvas) | reused as the view pane's schematic tab |
| `python/elecagent` | stays for batch/CI use; the app never shells out to it except `kicad-cli` for 3D/SVG export |

## 3. The DSL

A small, declarative, indentation-optional language (`.ecl` files). Goals:
readable, diffable, one construct per concept, no semicolon noise, designed
for IDE support (diagnostics with spans, completions, hover).

### 3.1 Syntax sketch

```electric
# divider.ecl — component instantiation + connections

project "divider" {
    board   board.stackup: 2-layer FR4
    simulate {
        analysis  dc
        analysis  transient  { t0 = 0  t1 = 2m  steps = 1000 }
        analysis  ac         { dec  10  1  10meg }
    }
}

# power rails are first-class
VCC = rail("VCC", 5V)
GND = gnd()

R1  = res  "10k"  ref=R1  pkg=R_0402
R2  = res  "20k"  ref=R2  pkg=R_0402
D1  = led  "LED-0805"  ref=D1  vf=2.0V  if=10mA

# connections: chain notation, nets inferred
VCC -- R1.pin1
R1.pin2 -- R2.pin1 -- N1
R2.pin2 -- GND

# or explicit net declaration
net N1 { R1.pin2  R2.pin1 }

# sub-circuits
circuit divider_stage {
    input  in
    output out
    R1 = res "10k"
    R2 = res "20k"
    in  -- R1.pin1
    R1.pin2 -- R2.pin1 -- out
    R2.pin2 -- gnd()
}

U1 = divider_stage { in = VCC }
```

PCB section (same file or separate `.ecl`):

```electric
board "divider" {
    stackup 2 {
        layer F.Cu    { thickness = 35um  dielectric = prepreg }
        layer In1.Cu  { thickness = 18um }
        layer B.Cu    { thickness = 35um }
    }
    rules {
        trace_width  min = 150um  default = 250um
        clearance    min = 150um
        via          { drill = 300um  pad = 600um }
    }
}

place R1 at (10, 10) on F.Cu  rot=0
place R2 at (20, 10) on F.Cu  rot=0
route {
    VCC  width = 500um
    N1   width = 250um
    GND  width = 500um
}
```

### 3.2 Semantics

- **Instantiation**: `name = kind "value" key=value...` — kind resolves to a
  symbol library part; value parses with units (`10k`, `100nF`, `5V`, `35um`).
- **Connections**: `a -- b -- c` chains create/join nets; `rail()`/`gnd()`
  are built-ins; pin refs via `.pinN` or `.pinNAME`.
- **Hierarchy**: `circuit` blocks are reusable sub-circuits; instantiation
  maps pins positionally or by name.
- **Simulation blocks** live inside `project`/`board` and map directly to
  ngspice analyses (`op`, `dc`, `ac`, `tran`, `noise`, `sp`, `temp`).
- **Everything is a document**: the parser produces an AST; the app applies
  it to `elec-doc` (the same document the interactive canvas edits). Editing
  in the view pane re-serializes to the DSL (round-trip), so code and view
  are two projections of one state — never two copies.

### 3.3 Implementation

`elec-lang` crate:
- Hand-written lexer + Pratt parser (~2-3k LOC, no codegen dependencies).
- Diagnostics: span-based errors with "expected X, found Y" + fix-its where
  obvious (e.g. unknown pin → suggest nearest).
- Formatter (`elec fmt`): canonical formatting for diffs.
- No external parser frameworks — keeps the build simple and the error
  messages ours.

## 4. Analysis & simulation

### 4.1 SPICE (ngspice)

`elec-sim` grows into a real module:
- Netlist emission from `elec-doc` (reuse existing `circuit_to_spice` logic,
  ported from `python/elecagent/sim.py` — LED/diode model refs, convergence
  options `gmin=1e-9 reltol=1e-3 vntol=1e-4 abstol=1e-9 method=trap`).
- `.control` blocks generated per analysis; run `ngspice -b`; parse `.raw`
  into typed `Series` (voltage/current/power/frequency sweeps).
- **Plot pane** (`elec-plot`): egui line plot widget — multiple series,
  axis autoscale, logarithmic y, cursors with value readout, marker lines
  (e.g. -3dB point), export PNG/SVG. Replaces the current "dump tail to
  buffer" approach; plots render *inside* the app as a tab of the view pane.

### 4.2 Thermal

`elec-thermal` crate (port of `thermal_estimate`):
- Per-part power dissipation: an explicit `Power` property on a part wins
  (the demo's `power=0.05`); else the op point's branch current `|V·I|`;
  else, for a resistor, ΔV²/R from its `Value` (ngspice `print all` prints
  no resistor branch currents). Junction temp via θJA with user/library
  override (`ThetaJA` property).
- **Graphical output**: heatmap tint over every symbol on the schematic
  canvas (per-part colour ramp, same `heat_colour` the table's swatches
  use — the two surfaces can never disagree) + a Thermal tab table sorted
  hottest-first with heat swatches and warning colours above 85 °C. The
  PCB-view overlay lands with R7 when the view exists.

### 4.3 3D viewer (`elec-view3d`)

- Load STEP (via `stepik`/custom tessellation) or glTF/GLB of the board.
- Orbit/pan/zoom controls, wireframe/shaded toggle, board outline overlay.
- Export path: `kicad-cli pcb export 3d` (glb) as primary source; render
  fallbacks for boards without 3D models.

## 5. AI chat (right sidebar)

`elec-ai` grows:
- Providers: Ollama (local, default), OpenAI-compatible endpoint; configured
  via settings UI, not env vars only.
- Chat modes: **ask** (explain netlist/analysis), **propose** (generate a
  diff to the current `.ecl` buffer, shown as an inline diff the user
  accepts/rejects — never auto-applied), **generate** (circuit stub from a
  text description).
- Context builder: current document AST + netlist + last analysis results,
  trimmed to token budget.

## 6. The application (`elec-app` rebuild)

egui/eframe app. Layout as a 3-column dock:

- **Left panel** (`file tree`): project root, file list with icons, open
  files highlighted; context menu (new/open/rename/delete); parts library
  browser tab; simulation runs list (click → re-open plot).
- **Center split** (`code | view`):
  - Code side: egui `CodeEditor` (egui_extras) with DSL syntax
    highlighting, live diagnostics (gutter markers from `elec-lang`),
    completion on `.`/`=` (pins, kinds, params), go-to-definition within
    the file.
  - View side: tab bar — Schematic / PCB / 3D / Plots / Netlist. Schematic
    tab reuses the existing interactive canvas (select, move, wire-draw,
    property edit, undo/redo). PCB tab: pad/track rendering, layer toggle,
    ratsnest lines, DRC markers. Plot tab: analysis plots with cursors.
- **Right panel** (`ai chat`): message list, input box, provider picker,
  diff-proposal cards with accept/reject.
- **Keybindings** (modal, vim-like like the user's helix setup): normal /
  insert in editor, command palette (`:`), leader key for panels,
  `space f f` file, `space s` simulation menu, `space v` view tabs.
- **Status bar**: document path, cursor pos, analysis status, DRC status.
- Settings: ngspice path, ai provider/url, theme, split ratio persistence.

## 7. Milestones

| # | Deliverable | Acceptance |
|---|---|---|
| R1 | `elec-lang`: lexer+parser+AST for circuit DSL, unit tests | parses §3.1 sketch; error spans on bad input |
| R2 | `elec-doc` merge: DSL AST → Schematic document; round-trip serializer | `ecl` → doc → `.kicad_sch` via elec-sch; doc edits re-serialize to `ecl` |
| R3 | App shell: 3-column layout, file tree, code editor with highlighting+diagnostics | open a project, edit DSL, see errors inline |
| R4 | Schematic tab live: DSL buffer drives canvas; canvas edits write back to DSL | split view stays in sync both directions |
| R5 | Sim pipeline: ngspice op/dc/ac/tran from DSL `simulate` block; plot pane | divider op = 3.33V plotted; AC bode plot with cursors ✅ |
| R6 | Thermal: power→temp table + PCB heatmap overlay ✅ | R2 in demo at 28°C, heatmap colors match |
| R7 | PCB: zones/tracks/vias model + DRC + gerber export via kicad-cli | demo board routes, DRC clean, gerbers zip |
| R8 | 3D viewer: glb load, orbit, export | demo board renders in 3D |
| R9 | AI chat: Ollama ask/propose-diff with accept/reject | "propose: add decoupling cap" produces reviewable diff |
| R10 | Polish: keybindings, settings persistence, CLI parity (`elec build/sim/...`) | CLI and app share one core |

## 8. Non-goals (for now)

- REPL in-app (DSL files are the interface; `elec run` covers scripting).
- Multi-user/collab, version-control integration beyond plain git.
- Windows/macOS packaging (Linux first).
- Proprietary part APIs (jlcparts SQLite + LCSC unofficial only).

## 9. Immediate next steps

1. `cargo new crates/elec-lang` — lexer for the DSL (tokens: ident, number
   with units, string, `--`, `.`, `{ }`, `=`, newlines-as-separators).
2. Parser skeleton + AST types matching §3.1.
3. First test: parse `divider.ecl` from §3.1 into a typed AST.
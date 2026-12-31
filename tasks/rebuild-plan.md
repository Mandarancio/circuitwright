# circuitwright Rebuild Plan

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
- **Center**: Blender-like **viewport manager** (§6.5). A tree of
  user-created panes — text editor (syntax-highlighted DSL, LSP-powered),
  schematic canvas, PCB canvas, 3D viewer, simulation plots, thermal, netlist
  — that the user splits/joins/resizes and arranges freely; per-project
  layout presets. Default: editor left, schematic right, draggable ratio.

- **Right sidebar**: AI chat (ask, propose-edit-as-diff, explain netlist,
  generate circuit stubs). Local models (Ollama) or OpenAI-compatible
  endpoints; no cloud dependency required.

Language server: the DSL has a proper LSP (`cw-lsp`, §3.4) —
cross-references, completion, hover, rename — usable both embedded in the
app and standalone (`circuitwright-cli lsp`) from any LSP editor.

## 2. Architecture

### 2.1 Workspace layout (cargo workspace)

```
crates/
  cw-lang/      NEW  DSL: lexer, parser, AST, formatter, diagnostics
  cw-doc/       NEW  Document model: Schematic/PCB/Project as a single
                       undoable document (evolve cw-core)
  cw-sch/       RENAME cw-kicad  (sexpr read/write, ERC, library)
  cw-pcb/       GROW from stub: zones, tracks, vias, DRC, gerber output
  cw-sim/       GROW: ngspice driver, raw parser, analysis runner
  cw-plot/      NEW  Plot widget data (x/y series, markers, cursors, axis)
  cw-thermal/   NEW  Thermal model (existing python sim.thermal_estimate port)
  cw-view3d/    NEW  3D viewer: load .step/.glb via egui + custom mesh render
                       or egui_glow, orbit/pan/zoom
  cw-ai/        GROW: chat client (OpenAI-compatible + Ollama), diff proposal
  cw-app/       THE application (egui), restructured around the layout above
  cw-cli/       headless CLI: build/sim/bom/thermal/render/gerber/view
  cw-lsp/       NEW  LSP server for the DSL (lsp-server): cross-refs,
                       completion, hover, diagnostics, rename — runs both
                       standalone (`circuitwright-cli lsp`) and embedded in cw-app
cw-python/      EXISTING python core — stays as scripting/automation layer,
                  eventually deprecated once DSL covers its features
```

Dependency direction: `cw-app` → all crates; `cw-lang` → `cw-doc`;
`cw-doc` → geometry/selection/history only. No cycles.

### 2.2 Reuse map (what survives from the current code)

| Current crate | Fate |
|---|---|
| `cw-core` (3.5k LOC: Schematic, History, Selection, Placement) | → `cw-doc`, becomes the single source of truth for both editor and view |
| `cw-kicad` (5.8k LOC: sexpr, sch read/write, ERC, seed symbols) | → `cw-sch`, unchanged API |
| `cw-netlist` (1.7k LOC: netlist extraction, sheet flattening) | → folded into `cw-doc`/`cw-sch` |
| `cw-pcb`, `cw-sim`, `cw-ai` (stubs) | rewritten/grown |
| `cw-app` view.rs canvas (~1000 LOC egui interactive canvas) | reused as the view pane's schematic tab |
| `python/circuitwright` | stays for batch/CI use; the app never shells out to it except `kicad-cli` for 3D/SVG export |

## 3. The DSL

A small, declarative, indentation-optional language (`.ecl` files). Goals:
readable, diffable, one construct per concept, no semicolon noise, designed
for IDE support (diagnostics with spans, completions, hover — served by the
`cw-lsp` server, §3.4).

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
  it to `cw-doc` (the same document the interactive canvas edits). Editing
  in the view pane re-serializes to the DSL (round-trip), so code and view
  are two projections of one state — never two copies.

### 3.3 Implementation

`cw-lang` crate:
- Hand-written lexer + Pratt parser (~2-3k LOC, no codegen dependencies).
- Diagnostics: span-based errors with "expected X, found Y" + fix-its where
  obvious (e.g. unknown pin → suggest nearest).
- Formatter (`circuitwright-cli fmt`): canonical formatting for diffs.
- No external parser frameworks — keeps the build simple and the error
  messages ours.

### 3.4 LSP (`cw-lsp`)

A proper language server for the DSL, built on `lsp-server` (not `tower-lsp`: nothing here needs an async runtime; the Rust LSP
server library), decoupled from the app so it runs both **standalone** and
**integrated**:

- **Standalone**: `circuitwright-cli lsp` binary — speaks LSP over stdio (and later TCP)
  for any editor (Emacs eglot, Neovim, VS Code via a shim). One server
  process per workspace root.
- **Integrated**: `cw-app` embeds the same server core in-process (no
  stdio round-trip); the editor pane talks to it directly.
- **Cross-references**: `textDocument/definition` (go to the definition of
  a part, net, or circuit), `textDocument/references` (find all uses),
  `textDocument/documentHighlight` (highlight all occurrences of the symbol
  under the cursor).
- **Completion**: `textDocument/completion` — kinds (`res`, `cap`, `led`,
  …), net names, pin names, param names (`vf=`, `if=`, `pkg=`, `power=`),
  and circuit/sub-circuit names; context-aware (after `.` suggest pins,
  after `=` suggest params).
- **Hover**: `textDocument/hover` — part value, pin net, simulation block
  summary, thermal estimate at the cursor.
- **Diagnostics**: push diagnostics on edit (span-based errors from
  `cw-lang`, plus semantic ones — unknown pin, duplicate ref, net
  conflict).
- **Symbol outline**: `textDocument/documentSymbol` — project/board
  hierarchy, parts, nets, circuits.
- **Rename**: `textDocument/rename` — rename a part/net/circuit and update
  all references in the file (and across files in the project).
- **Formatting**: `textDocument/formatting` — delegates to `circuitwright-cli fmt`.
- **Implementation**: `cw-lang` gains a semantic index (symbol table:
  parts, nets, circuits, pins) built from the AST. The LSP server is a thin
  adapter over that index + `cw-doc` lowering. No new parser — the same
  parser the app uses.

## 4. Analysis & simulation

### 4.1 SPICE (ngspice)

`cw-sim` grows into a real module:
- Netlist emission from `cw-doc` (reuse existing `circuit_to_spice` logic,
  ported from `python/circuitwright/sim.py` — LED/diode model refs, convergence
  options `gmin=1e-9 reltol=1e-3 vntol=1e-4 abstol=1e-9 method=trap`).
- `.control` blocks generated per analysis; run `ngspice -b`; parse `.raw`
  into typed `Series` (voltage/current/power/frequency sweeps).
- **Plot pane** (`cw-plot`): egui line plot widget — multiple series,
  axis autoscale, logarithmic y, cursors with value readout, marker lines
  (e.g. -3dB point), export PNG/SVG. Replaces the current "dump tail to
  buffer" approach; plots render *inside* the app as a tab of the view pane.

### 4.2 Thermal

`cw-thermal` crate (port of `thermal_estimate`):
- Per-part power dissipation: an explicit `Power` property on a part wins
  (the demo's `power=0.05`); else the op point's branch current `|V·I|`;
  else, for a resistor, ΔV²/R from its `Value` (ngspice `print all` prints
  no resistor branch currents). Junction temp via θJA with user/library
  override (`ThetaJA` property).
- **Graphical output**: heatmap tint over every symbol on the schematic
  canvas (per-part colour ramp, same `heat_colour` the table's swatches
  use — the two surfaces can never disagree) + a Thermal tab table sorted
  hottest-first with heat swatches and warning colours above 85 °C. The
  PCB-view overlay landed with R7 (footprint bodies tinted with the shared
  ramp, under the pads).

### 4.3 3D viewer (`cw-view3d`)

- Load STEP (via `stepik`/custom tessellation) or glTF/GLB of the board.
- Orbit/pan/zoom controls, wireframe/shaded toggle, board outline overlay.
- Export path: `kicad-cli pcb export 3d` (glb) as primary source; render
  fallbacks for boards without 3D models.

## 5. AI chat (right sidebar)

`cw-ai` grows:
- Providers: Ollama (local, default), OpenAI-compatible endpoint; configured
  via settings UI, not env vars only.
- Chat modes: **ask** (explain netlist/analysis), **propose** (generate a
  diff to the current `.ecl` buffer, shown as an inline diff the user
  accepts/rejects — never auto-applied), **generate** (circuit stub from a
  text description).
- Context builder: current document AST + netlist + last analysis results,
  trimmed to token budget.

## 6. The application (`cw-app` rebuild)

egui/eframe app. Layout as a 3-column dock:

- **Left panel** (`file tree`): project root, file list with icons, open
  files highlighted; context menu (new/open/rename/delete); parts library
  browser tab; simulation runs list (click → re-open plot).
- **Center area** (viewport manager — see §6.5): the center is NOT a fixed
  "editor | view" split. It is a tree of user-arranged viewports
  (Blender-like split/join/resize, §6.5). The default layout is two panes:
  - **Code pane** (`text-editor` viewport): egui `CodeEditor`
    (egui_extras) with DSL syntax highlighting, live diagnostics (gutter
    markers from `cw-lang`), and LSP-driven completion (pins, kinds,
    params, nets), go-to-definition, hover, and rename (§3.4).
  - **View pane**: a `schematic` viewport by default, reusing the existing
    interactive canvas (select, move, wire-draw, property edit, undo/redo).
    The user can add/swap view kinds — `pcb`, `3d`, `simulation`,
    `thermal`, `netlist`, `ai-chat`, `console` — from a picker.
- **Right panel** (`ai chat`): message list, input box, provider picker,
  diff-proposal cards with accept/reject.
- **Keybindings** (modal, vim-like like the user's helix setup): normal /
  insert in editor, command palette (`:`), leader key for panels,
  `space f f` file, `space s` simulation menu, `space v` view tabs.
- **Status bar**: document path, cursor pos, analysis status, DRC status.
- Settings: ngspice path, ai provider/url, theme, split ratio persistence.

### 6.5 Viewport system (Blender-like)

A **viewport** is a user-arranged pane that shows one visualisation. The
center area is not a fixed "editor | view" split but a **viewport manager**
the user shapes freely, Blender-style:

- **View types** (each a viewport "kind"): `text-editor` (DSL source),
  `schematic` (canvas), `pcb` (board), `3d` (glb viewer), `simulation`
  (plots/analysis results), `thermal` (power→temp table + heatmap),
  `netlist`, `ai-chat`, `file-tree`, `console` (build/log output).
- **Create / edit / remove views**: the user adds a viewport (split
  horizontally or vertically), removes one (close), and chooses its kind
  from a picker. Views are **arranged in a tree** (Blender-style
  `split`/`join`/`resize`), not a flat tab row.
- **Per-view content**: each viewport holds its own state — the text
  editor keeps its buffer + cursor, the schematic keeps its zoom/pan/
  selection, the 3D viewer keeps its camera, the simulation view keeps its
  plot selection. Switching a view's kind resets that state (or keeps it if
  compatible).
- **Layout persistence**: the viewport tree (which views exist, their
  sizes, their kinds, their positions) is saved per-project and restored on
  open. Presets: "default" (editor | schematic), "sim" (editor | plot),
  "debug" (editor | schematic | console).
- **Linked vs unlinked**: by default every viewport sees the **same
  document** (the DSL buffer drives all views). A viewport can be
  **detached** to show a different document/sheet (e.g. two schematics side
  by side) or a different revision (git history view).
- **Keybindings**: `space v n` new viewport (then pick kind), `space v x`
  close viewport, `space v <1..9>` switch focus, `space v <arrow>` resize,
  `space v s` split, `space v j` join. Matches the leader-key scheme in
  §6.
- **Implementation**: `cw-app` gains a `ViewManager` holding a
  `ViewportTree` (enum: `Leaf(Viewport)` | `Split { direction, ratio,
  children }`), rendered recursively in the center panel. Each `Viewport`
  is `{ id, kind, state }`. The existing `workbench` state (schematic,
  sim, plot) becomes per-viewport state keyed by view id. This replaces the
  current fixed 2-pane split and the tab bar.

## 7. Milestones

| # | Deliverable | Acceptance |
|---|---|---|
| R1 | `cw-lang`: lexer+parser+AST for circuit DSL, unit tests ✅ | parses §3.1 sketch; error spans on bad input |
| R2 | `cw-doc` merge: DSL AST → Schematic document; round-trip serializer ✅ | `ecl` → doc → `.kicad_sch` via cw-sch; doc edits re-serialize to `ecl` |
| R3 | App shell: 3-column layout, file tree, code editor with highlighting+diagnostics ✅ | open a project, edit DSL, see errors inline |
| R4 | Schematic tab live: DSL buffer drives canvas; canvas edits write back to DSL | split view stays in sync both directions |
| R5 | Sim pipeline: ngspice op/dc/ac/tran from DSL `simulate` block; plot pane | divider op = 3.33V plotted; AC bode plot with cursors ✅ |
| R6 | Thermal: power→temp table + PCB heatmap overlay ✅ | R2 in demo at 28°C, heatmap colors match |
| R7 | PCB model: `cw-pcb` Board/Pad/Track/Via/Zone + DRC + ratsnest + app PCB view (layers, ratsnest, thermal overlay) ✅ | demo board DRC clean, board renders with overlay |
| R8 | PCB lowering: `board{}` DSL blocks → `cw_pcb::Board` (option 1); gerber export via kicad-cli ✅ | `.ecl` board block lowers + renders + DRCs clean; gerbers zip |
| R9 | 3D viewer: glb load, orbit, export ✅ | demo board renders in 3D |
| R10 | AI chat: Ollama ask/propose-diff with accept/reject ✅ | "propose: add decoupling cap" produces reviewable diff |
| R11 | LSP: `cw-lsp` server — cross-refs, completion, hover, diagnostics, rename; standalone (`circuitwright-cli lsp`) + embedded in app ✅ | eglot in Emacs gets completions + go-to-def on a `.ecl` file |
| R12 | Viewport system: Blender-like view manager — create/edit/remove views, pick kind, persist layout ✅ | user splits center into 3 panes (editor + schematic + plot), closes one, reopens it |
| R13 | Polish: keybindings, settings persistence, CLI parity (`circuitwright-cli build/sim/...`) ✅ | CLI and app share one core |

## 8. Non-goals (for now)

- REPL in-app (DSL files are the interface; `circuitwright-cli run` covers scripting).
- Multi-user/collab, version-control integration beyond plain git.
- Windows/macOS packaging (Linux first).
- Proprietary part APIs (jlcparts SQLite + LCSC unofficial only).

## 9. Immediate next steps

1. ✅ `cargo new crates/cw-lang` — lexer for the DSL (tokens: ident, number
   with units, string, `--`, `.`, `{ }`, `=`, newlines-as-separators).
2. ✅ Parser skeleton + AST types matching §3.1.
3. ✅ First test: parse `divider.ecl` from §3.1 into a typed AST.

## 10. Roadmap

What comes after R13, in no fixed order but for the last part.

- [ ] Circuit linter, shown as warnings in the LSP
    - [x] General rules based on pin roles, such as a decoupling cap near every power pin
    - [x] Interface tags and rules: I2C pull-ups, USB-C ESD protection, crystal load caps
    - [x] MCP feature so a user's own LLM can suggest rules, with user approval
    - [x] Rules stored as plain files in the repo, with no server and no data collection by default
    - [x] Rules from a data sheet (PDF) or a reference design, for the user to approve
    - [x] Learn rules from the data sheet of a part in the catalogue, fetched by itself
    - [x] Tools for the assistant: the web, data sheets, rules, parts, prices, simulation; its reasoning to unfold
    - [ ] Try a small local LLM with a tight prompt and JSON output, before any fine-tuning
- [x] Hybrid routing: draw a trace by hand and the tool generates the code
- [x] Edit mode of the PCB and the schematic view, which writes the code
    - [x] Take a pin off its net in the schematic
    - [ ] Draw a pair over several layers
- [x] Controlled impedance
    - [x] Stackup editor with real fab stackups, such as JLC's standard ones
    - [x] Stackups of the user's own as files, for a project or for all
    - [x] One-line impedance rules per net, such as 90 ohm differential for USB
    - [x] Autorouter respects the calculated width and spacing
- [x] A circuit laid out once and placed as a whole, as often as it is used
- [x] Import of a KiCad project, and export of one to go on with in KiCad
    - [x] Areas free of copper (`keepout`) and parts not to be fitted (`fitted=no`)
    - [ ] Areas free of copper that a library footprint brings along, as antennas do
- [x] A video that shows a project from the first line to the Gerbers
- [x] Check the autorouter is not hardwired to 4 layers, so 6 can come later:
  `layers 6` works; `layers auto` still stops at 4

### Next, in this order

KiCad rules and checks:

- [x] Run KiCad's own electrical and board checks from `check`, and link each problem back to the code
- [x] Keep the project's `.kicad_dru` rule file on import, and pass it along on export
- [x] Import all KiCad net classes as `route` and `pair` lines, with severities and exclusions
- [x] Teach the autorouter the simple rules: clearance and width by net or area. Report any rule it does not understand

Then first steps and release:

- [x] Clear first run without KiCad: make the blinker example work, or show one "install KiCad 10 first" message
- [x] Add a strict option to `check` that fails on unrouted connections, and use it in the CI example (`docs/cli.md`)
- [ ] Tag a release with an AppImage to download (the script and the workflow are there; the tag is not)
- [x] Automatic GitHub build and tests with KiCad 10 and ngspice
- [x] Shorten the README: a one-line pitch, the video, install and first steps
- [x] Move the feature list and detailed documentation to separate pages
- [ ] Create a web page for the project (it is in `site/`; GitHub Pages has to be switched on)

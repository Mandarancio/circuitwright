# Features: implemented, missing, and possible

## Current target: Emacs plugin (`emacs/atopile-emacs/`)

The active development target is an Emacs package that integrates atopile (`ato`) for
hardware description, ngspice for simulation, and FreeCAD MCP for mechanical integration.

| Feature | Status | Key bindings / commands |
|---|---|---|
| Major mode for `.ato` files | Implemented | `atopile-mode`, auto-mode-alist |
| Project discovery + config | Implemented | `atopile-project-open`, YAML parser |
| `ato build/view/inspect/install` | Implemented | `C-c C-c` (build), `C-c C-v` (view), `C-c C-i` (inspect), `C-c C-n` (install) |
| Target switching | Implemented | `atopile-switch-target` |
| AI bridge (OpenAI + Anthropic) | Implemented | `atopile-ai-ask`, `atopile-ai-propose-edit` |
| SPICE netlist generation | Implemented | `atopile-spice-generate` (from `.ato` source) |
| SPICE execution + plotting | Implemented | `atopile-spice-run`, gnuplot raw-file plotting |
| Electro-thermal analysis | Implemented | `atopile-thermal-run` (RC estimate or XSPICE) |
| 3D visualization | Implemented | `atopile-3d-render` / `atopile-3d-pdf` / `atopile-3d-glb` (kicad-cli 3D PDF / GLB export, opened via system viewer) |
| FreeCAD MCP client | Implemented | `atopile-freecad-connect`, `atopile-freecad-command` |
| Dashboard | Implemented | `atopile-dashboard` |
| Unit tests (ERT) | 12/12 passing | `atopile-emacs-test.el` |

### Installation

Add to your Emacs init:
```elisp
(add-to-list 'load-path "/path/to/circuitwright/emacs/atopile-emacs")
(require 'atopile-emacs)
```

### Configuration

- `atopile-executable` — path to `ato` binary (default: "ato")
- `atopile-ngspice-executable` — path to `ngspice` (default: "ngspice")
- `atopile-ai-url` / `atopile-ai-provider` / `atopile-ai-api-key` — AI endpoint (nil = disabled)
- `atopile-freecad-mcp-url` — FreeCAD MCP server URL (nil = disabled)
- `atopile-gnuplot-program` — gnuplot binary for plotting
- `atopile-output-directory` — output dir (default: ".atopile-emacs")

The original Rust/egui application described in the PRD and remaining feature tables
below is preserved as historical design context but is no longer the delivery target.

A gap analysis of circuitwright against the PRD (`tasks/prd-circuitwright.md`, 100 user stories
across 5 phases) and against the staged pipeline model of [cuprio.dev](https://cuprio.dev/).
Story numbers and pass status are in `tasks/prd.json`; the table below is derived from it.

## Implemented since the first gap analysis

The Tier-1 and Tier-2 batches are now passing; the "Missing" entries below that no longer
hold are struck through here:

- **US-018/US-019** — done: selection model (`Selection`, hit-test, box-select, select-all),
  edit keys (Ctrl+N/E/S/Y nudge, `e` duplicate, `x` delete, `m` mirror, `w`/`W` rotate,
  `p` opens the symbol chooser, Enter places), and the chooser (fuzzy-search over the
  sheet's embedded library index).
- **US-021** net naming — done.
- **US-030** selection — done.
- **US-032** ERC wrapper — done.
- **US-036** autosave — done.
- **US-035** undo/redo — done (earlier).

## Implemented (stories passing, `passes: true`)

| Phase | Stories | Capability |
|---|---|---|
| 0 Foundations | US-001…US-015, US-016, US-017 | Workspace + `xtask` gates, s-expr parser/writer, schematic model, change sets with invert + proptest, KiCad 10 reader/writer (symbols, graphics, labels, sheets, buses), project/sidecar model, CLI skeleton, command bus, egui shell, keymap, off-screen screenshots, library tables, **canvas rendering (US-016)**, **placement operations (US-017)**, **undo/redo (US-035)** |
| 1 Schematic | US-020 | **Connectivity resolver** — union-find over quantized points; wires, junctions, placed library pins (rotated/mirrored) join; endpoint-on-wire merges; crossing wires stay separate; lone pins reported unconnected |

Note: US-035 (undo/redo) sits in a later phase but was completed early because it only
needed the change-set machinery (US-005) and the shell (US-012); it does not depend on
US-018.

## Missing (stories not passing)

### Phase 1 — Schematic editor (the bulk of the work)
- **US-022** wire tool — draw/extend wires from the keyboard with snapping.
- **US-023** label tools — place labels, text, bus entries.
- **US-024** netlist parity tests — compare `cw-netlist` output against KiCad's own
  netlist for fixture schematics.
- **US-025/US-027** hierarchical flattening and hierarchical netlist parity.
- **US-026** sheet editing — create/destroy sheets, sheet pins, navigation.
- **US-028** annotation — renumber reference designators.
- **US-029** property editor — edit symbol fields/properties.
- **US-031** keyboard navigation (US-030 selection is done).
- **US-033** ERC markers on the canvas (US-032 ERC wrapper is done).
- **US-034** netlist export command.

### Phase 2 — Simulation
- **US-037…US-052** — entire crate `cw-sim` is a stub: Simulator trait + ngspice
  runtime loading, SPICE mapping fields, netlist generation, analyses (OP/DC/transient,
  AC/noise, pole-zero/transfer/sensitivity), probes + probe list panel, plot view,
  cursors/measurements, trace math/FFT, plot export, test file format, test runner,
  PDF test report.

### Phase 3 — AI assistant
- **US-053…US-072** — `cw-ai` is a stub: provider trait + OpenAI-compatible and
  Anthropic providers, `circuitwright-cli ai check`, read tools, propose-change tool, proposal review
  panel, review editing + auto-apply, component selection assistant, place suggested
  component, sub-circuit assistant, validation assistant, component sources (KiCad
  official, SnapEDA, Ultra Librarian, Digi-Key), web import into project library,
  AI test proposal, image import command/proposal.

### Phase 4 — PCB
- **US-073…US-098** — `cw-pcb` is a stub: KiCad 10 PCB reader (footprints, copper,
  zones, rules), writer, canvas, change operations, board sync, footprint chooser/
  recommendation, track geometry/clearance checking, interactive routing, routing
  edits, deterministic placer, placement proposal review, stackup/impedance (closed-form
  v1 + plugin interface), differential-pair route proposal, impedance report, DRC
  wrapper + markers, panelisation generator + regeneration/check, fab export.

### Phase 5 — Polish
- **US-099/US-100** — keyboard coverage audit; documentation and packaging.

## Cuprio-inspired additions

cuprio.dev (a web-based EDA with a staged pipeline: Spec → Plan → Schematic →
Placement → Routing → Checks → Release → Case → Simulate → Firmware) has features the
PRD does not yet cover. Each is a candidate story; the closest PRD story is noted.

### 1. Staged pipeline with gates
cuprio makes every stage (spec, plan, schematic, placement, routing, checks, release,
case, simulate, firmware) an explicit gate with a pass/fail state. circuitwright's command
bus already models every mutation as a change set; the missing piece is a **pipeline
state machine** that tracks which stage a project is in and gates transitions on the
previous stage's checks. Closest story: none — new.

### 2. MCP wrapper over the command bus
cuprio exposes its tooling through an MCP (Model Context Protocol) server so AI agents
can drive it. circuitwright's command bus is already a clean JSON-callable surface (the AI
tools in US-057 are JSON Schema descriptions of it). An **MCP wrapper that maps bus
commands to MCP tools** would make the harness usable from any MCP client, including
the AI assistant itself. Closest story: US-056 (`circuitwright-cli ai check`) — extend it.

### 3. Via and trace ampacity checks
cuprio's Checks stage includes current-carrying capacity warnings on vias and traces.
This belongs in cw-pcb (US-082 track geometry / US-092 DRC) as a **thermal/ampacity
rule** on trace width vs. current and via current capacity, using IPC-2152-style
closed-form rules. Closest story: US-082, US-092.

### 4. Pricing sources
cuprio shows component pricing (from Digi-Key/Mouser/etc.) in the BOM. The PRD already
lists Digi-Key as a component source (US-069) but has no price field. Add a
**`price` + `stock` field to the component record** and surface it in the BOM export
(US-097) and the review panel. Closest story: US-069, US-097.

### 5. Case generation
cuprio's Case stage generates an enclosure from the board outline and component
heights. Out of scope for a keyboard EDA harness, but a **board-outline → STEP/STL
export** with component height envelopes is a natural cw-pcb follow-up.
Closest story: none — new.

### 6. Foreign EDA import
cuprio imports from foreign EDA tools. circuitwright is KiCad-native; the useful inverse is
a **KiCad-import compatibility layer**: read Altium/OrCAD/Eagle netlists and suggest
symbol/footprint equivalences into the project library. Closest story: US-066 (web
import) — reuse the library-import machinery.

### 7. Multi-physics / SPICE coupling
cuprio simulates thermal and mechanical behavior alongside SPICE. The PRD's sim scope
(US-037…US-052) is SPICE-only. A **coupled-domain simulator** (electro-thermal, e.g.
junction temperature from power dissipation) is a plausible Phase 2 extension behind
the same Simulator trait. Closest story: US-037 (trait design) — keep it open-ended.

## Suggested next stories (in order)

1. **US-022…US-024** — wire tool, labels, netlist parity tests: completes a usable
   schematic editor.
2. **US-026** — sheet editing: the hierarchical pipeline the PRD's Phase 1 needs.
3. **US-031** — keyboard navigation: completes the selection story.
4. **US-099** — keyboard coverage audit early, so gaps surface before the UI grows.
# PRD: circuitwright — AI-assisted, keyboard-driven EDA harness

## Overview

circuitwright is a native Rust desktop application (egui) for designing, simulating, validating and producing electronics. It stores projects in KiCad 10 file formats, so the KiCad ecosystem (symbol/footprint libraries, kicad-cli) is reused rather than rebuilt. An AI assistant, reachable through any OpenAI-compatible or Anthropic endpoint, acts on the project through the same headless command API that the GUI uses. Every AI edit is a reviewable change set the user applies or rejects.

> **Retarget (2026-12-12):** The active development target is now an **Emacs plugin**
> (`emacs/atopile-emacs/`) that integrates atopile (`ato`), ngspice, and FreeCAD MCP
> rather than the Rust/egui application described below. The Emacs package provides
> major-mode for `.ato` files, project management, AI bridge (OpenAI-compatible and
> Anthropic), SPICE generation + execution, electro-thermal analysis, 3D visualization
> via SVG/FreeCAD, and a dashboard. The original Rust architecture, crates, and user
> stories below are preserved as historical design context but are no longer the
> delivery target. See `emacs/atopile-emacs/atopile-emacs.el` for the current
> implementation and `emacs/atopile-emacs/atopile-emacs-test.el` for ERT tests.

## Goals

- Draw a hierarchical schematic entirely from the keyboard and save it as a valid KiCad 10 `.kicad_sch`.
- Simulate with ngspice, probe nets, plot waveforms, and define pass/fail tests for a circuit.
- Lay out one or more PCBs per project (or none), and export fabrication packages.
- Have AI propose components, sub-circuits, tests, placement and routing as diffs, never silently editing.
- Import components from the web into a project-local library when they are missing locally.
- Convert a hand sketch or schematic photo into a proposed schematic diff.

## Quality Gates

These commands must pass for every user story:
- `cargo xtask fmt`
- `cargo xtask clippy`
- `cargo xtask test`

For UI stories, also include:
- Command-layer integration test covers the action each keybinding dispatches to
- cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene

## Architecture and Decisions

Architecture:
- Cargo workspace. Crates: cw-core (model, change sets, command bus), cw-kicad (s-expressions, file I/O, library tables, kicad-cli wrapper), cw-netlist (connectivity, flattening), cw-sim (Simulator trait, ngspice, plot data, tests), cw-pcb (placement, routing geometry, panelisation), cw-ai (providers, tools, proposals, component sources), cw-cli (binary `circuitwright`), cw-app (binary `circuitwright`, egui), xtask (gate runner).
- The GUI is a thin layer over the same command bus as the CLI. AI tools are JSON Schema descriptions of that bus.
- Every document mutation, from GUI, CLI or AI, is a ChangeSet applied through the command bus. AI-originated change sets are never applied without user approval, except in categories the user enabled for auto-apply (off by default).
- Project layout: `<name>.kicad_pro`, root `<name>.kicad_sch`, zero or more `<name>-<board>.kicad_pcb`, sidecar `.elec/` (tests/, sim/, ai/, autosave/).
- User config lives in `~/.config/circuitwright/` (keymap.toml, ai.toml).
Decisions already made (do not re-open):
- File format is KiCad 10. The installed kicad-cli is 10.0.8. The exact `(version ...)` value is read from a fixture saved by KiCad 10.0.8, never guessed.
- GUI framework is egui (eframe/wgpu). Keymap is vim-like single keys, user-remappable, defined as data per context.
- Simulation backend is ngspice loaded at runtime from libngspice.so behind a Simulator trait.
- AI access is provider-agnostic: OpenAI-compatible and Anthropic endpoints, including local servers. Provider tests run against a local HTTP fixture server, never a live API.
- AI autonomy: propose, then reviewable diff, then apply.
- Component sources: KiCad official libraries plus SnapEDA, Ultra Librarian and Digi-Key, all pluggable behind a ComponentSource trait. Imported components carry licence metadata; sources without a licence are refused.
- Impedance: closed-form formulas for v1, replaceable through an ImpedanceSolver trait.
- Reports: interactive plotter plus a printable PDF test report.
- Interactive routing is walkaround with violation highlighting; no push-and-shove router.
- Target platform for packaging is Linux; code must not assume Linux beyond library loading paths.
- The project describes itself as KiCad-compatible and does not use the KiCad trademark.
- Quality gates: cargo xtask fmt, cargo xtask clippy, cargo xtask test. No TypeScript anywhere.

## User Stories

### Phase 0 — Foundations

#### US-001: Workspace and gate runner
**Description:** As a developer, I want a Cargo workspace and a single gate command so that every story is verified the same way.

**Acceptance Criteria:**
- [ ] Cargo workspace contains crates cw-core, cw-kicad, cw-netlist, cw-sim, cw-pcb, cw-ai, cw-cli, cw-app and xtask
- [ ] `cargo xtask fmt|clippy|test` exist and exit non-zero on failure
- [ ] Each crate has at least one test and the workspace builds without warnings
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** none

#### US-002: S-expression parser
**Description:** As a developer, I want an s-expression parser so that KiCad files can be read.

**Acceptance Criteria:**
- [ ] Parser handles atoms, quoted strings with escapes and nested lists
- [ ] KiCad number forms (`1mm`, `~0`, `1e-3`) parse to values without loss
- [ ] Malformed input returns an error with line and column
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-001

#### US-003: S-expression writer
**Description:** As a developer, I want an s-expression writer so that KiCad files can be written back.

**Acceptance Criteria:**
- [ ] Writer emits KiCad's indentation style
- [ ] Round-trip test: parse then write each fixture reproduces it token-for-token
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-002

#### US-004: Schematic document model
**Description:** As a user, I want schematics held in a typed model so that every tool works on the same data.

**Acceptance Criteria:**
- [ ] Typed structs for schematic items (symbol instances, wires, junctions, labels, sheets, sheet pins, buses, no-connects, text) with a stable UUID each
- [ ] Positions are typed quantities (mm, degrees) rather than bare floats
- [ ] Equality and JSON serialization derived for the whole document
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-001

#### US-005: Change sets
**Description:** As a user, I want every edit to be an undoable change so that nothing I or the AI does is destructive.

**Acceptance Criteria:**
- [ ] A ChangeSet holds typed operations and can be applied, inverted and serialized to JSON
- [ ] Applying a change set then its inverse restores an equal document
- [ ] Property test: apply followed by inverse is identity on random change sets
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-004

#### US-006: KiCad 10 schematic reader: symbols and graphics
**Description:** As a user, I want to open existing KiCad 10 schematics so that I can continue old work.

**Acceptance Criteria:**
- [ ] Parses lib_symbols, symbol instances, wires, junctions, no-connects and text from a KiCad 10 `.kicad_sch`
- [ ] The expected KiCad 10 `(version ...)` value is taken from a fixture saved by KiCad 10.0.8, not guessed
- [ ] Files of another version are rejected with an error naming the version found
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-003, US-004

#### US-007: KiCad 10 schematic reader: labels, sheets and buses
**Description:** As a user, I want all schematic constructs read so that nothing is lost when opening a file.

**Acceptance Criteria:**
- [ ] Parses local, global, hierarchical and power labels, sheets, sheet pins and buses
- [ ] Fixture test covers a flat sheet and a two-level hierarchical sheet
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-006

#### US-008: KiCad 10 schematic writer
**Description:** As a user, I want to save schematics that KiCad 10 opens without repair prompts.

**Acceptance Criteria:**
- [ ] Reads, writes and re-reads every fixture with an equal document model
- [ ] Written files keep the KiCad 10 `(version)` and `(generator)` fields
- [ ] `kicad-cli sch export netlist` succeeds on a written file
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-007

#### US-009: Project and sidecar model
**Description:** As a user, I want a project to contain any number of PCBs, including none, so that schematic-only work is valid.

**Acceptance Criteria:**
- [ ] `cw-core` models a project: `.kicad_pro` path, root schematic, a sidecar `.elec/` directory, and a list of boards each naming the schematic sheets that feed it
- [ ] A project with zero boards is valid
- [ ] Sidecar files round-trip through TOML
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-004

#### US-010: CLI skeleton and project commands
**Description:** As a user, I want a headless `circuitwright` binary so that projects can be created without the GUI.

**Acceptance Criteria:**
- [ ] `circuitwright-cli project init <name>` creates `<name>.kicad_pro`, root `<name>.kicad_sch` and `.elec/`
- [ ] `circuitwright-cli board add|remove|list` work; removing the last board leaves a valid project
- [ ] Output is JSON; errors exit non-zero with a structured message
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-009

#### US-011: Command bus and apply command
**Description:** As an AI agent and as a test harness, I want every project operation behind one command bus so that the GUI is not required.

**Acceptance Criteria:**
- [ ] A command bus in `cw-core` exposes every project operation as a function that the CLI and GUI both call
- [ ] `circuitwright-cli apply` applies a change set from a file or stdin and prints the resulting document summary as JSON
- [ ] An invalid change set is rejected without touching the document
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-010, US-005

#### US-012: egui application shell
**Description:** As a user, I want a keyboard-driven shell with a command palette and a help overlay so that I never need the mouse for commands.

**Acceptance Criteria:**
- [ ] Shell has a canvas area, status line, command palette (`Ctrl+K`) and context help (`?`) listing keys for the active mode
- [ ] Palette lists actions by fuzzy match and runs on `Enter`
- [ ] A command-layer integration test opens the project passed on the command line and runs a palette action
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
**Depends on:** US-001

#### US-013: Keymap file and vim-like defaults
**Description:** As a user, I want vim-like single-key bindings that I can remap so that the editor feels familiar.

**Acceptance Criteria:**
- [ ] Keymap loads from `~/.config/circuitwright/keymap.toml`; a missing file falls back to built-in vim-like single-key defaults
- [ ] Keymap is data: contexts (`global`, `schematic`, `pcb`, `plotter`) map keys to action IDs
- [ ] Tests fail on unbound action IDs and on duplicate keys within one context
- [ ] Command-layer test: a key from the file dispatches its action
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
**Depends on:** US-012

#### US-014: Off-screen screenshot mode
**Description:** As a developer, I want scripted rendering of named scenes so that UI stories can be verified.

**Acceptance Criteria:**
- [ ] `cargo run -p cw-app -- --screenshot <scene> --out <png>` renders a named scene and exits 0
- [ ] Unknown scene names fail with a list of available scenes
- [ ] A smoke test renders one scene to a temp PNG and checks it is a valid non-empty image
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
**Depends on:** US-012

#### US-015: Library tables and symbol index
**Description:** As a user, I want KiCad symbol libraries indexed so that parts can be found by name.

**Acceptance Criteria:**
- [ ] Reads global and project KiCad symbol library tables
- [ ] Index exposes symbols with their pins and footprint filters
- [ ] Command-layer test looks up a symbol by `library:nickname`
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-003

#### US-016: Schematic canvas rendering
**Description:** As a user, I want to see the schematic so that I can edit it.

**Acceptance Criteria:**
- [ ] Canvas draws symbol outlines, pin names and numbers, wires, junctions and labels from the loaded document
- [ ] Pan and zoom work with keyboard and wheel; items outside the viewport are culled
- [ ] Hit test returns the topmost item at a canvas position
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-006, US-014

#### US-017: Placement operations
**Description:** As a user, I want place, move, rotate, mirror and delete as change sets so that edits are undoable.

**Acceptance Criteria:**
- [ ] Place, move, rotate and mirror exist as change-set builders in `cw-core`
- [ ] Movement snaps to the grid; rotation is in 90 degree steps
- [ ] Each builder returns exactly one change set
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-005, US-006

#### US-018: Place, move, rotate, mirror, delete keys
**Description:** As a user, I want to place and arrange components from the keyboard so that I can draw quickly.

**Acceptance Criteria:**
- [ ] `p` place, `m` move, `r` rotate, `x` mirror, `d` delete, `Esc` cancel
- [ ] After a move the symbol's pins are drawn at their new positions
- [ ] Command-layer test: rotate a placed symbol and check its rotation in the document
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-017, US-016, US-013

#### US-019: Symbol chooser
**Description:** As a user, I want to pick symbols by typing a name so that placing parts is fast.

**Acceptance Criteria:**
- [ ] Chooser opens on `p`, fuzzy-searches the index, previews the symbol and inserts on `Enter`
- [ ] `Esc` closes without placing
- [ ] Command-layer test: choose `Device:R` and confirm one resistor instance exists
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-015, US-018

### Phase 1 — Schematic editor

#### US-020: Connectivity resolver
**Description:** As a user, I want wires and pins joined into nets so that connectivity is known.

**Acceptance Criteria:**
- [ ] Resolver joins pins, wire endpoints and junctions into nets
- [ ] A wire ending on another wire forms a junction in the same net
- [ ] Wires that cross without a junction stay in different nets
- [ ] Unconnected items are reported as unconnected
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-007

#### US-021: Net naming
**Description:** As a user, I want nets named the way KiCad names them so that results are comparable.

**Acceptance Criteria:**
- [ ] Net names follow KiCad priority: global, power, local, then auto-generated
- [ ] Test: a net with a local label and one with a power label get the expected names
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-020

#### US-022: Wire tool
**Description:** As a user, I want to draw wires from the keyboard so that nets form correctly.

**Acceptance Criteria:**
- [ ] `w` starts a wire; arrow keys or pointer move the end; `Enter` commits; `Esc` cancels
- [ ] Segments are orthogonal; committing a wire onto another wire creates a junction
- [ ] Command-layer test: wire two pins and confirm they share a net
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-018, US-020

#### US-023: Label tools
**Description:** As a user, I want to name nets with labels so that connectivity and simulation stay readable.

**Acceptance Criteria:**
- [ ] `l` local label, `L` global label, `P` power label; the name is typed inline and committed with `Enter`
- [ ] Labels persist in the saved `.kicad_sch` and are read back
- [ ] Command-layer test: place each label kind and read the file back
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-022, US-021

#### US-024: Netlist parity tests
**Description:** As a developer, I want the resolver checked against KiCad so that connectivity is trusted.

**Acceptance Criteria:**
- [ ] For every fixture, `kicad-cli sch export netlist` and the resolver produce the same pin groups per net
- [ ] Fixture set includes wires with junctions, labels and crossing wires
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-021, US-008

#### US-025: Hierarchical flattening
**Description:** As a user, I want sheets instantiated under their instance path so that hierarchy is handled correctly.

**Acceptance Criteria:**
- [ ] A sheet used N times yields N instances with distinct instance paths
- [ ] Sheet pins connect parent labels to child nets
- [ ] Recursive or missing sheet files are reported as errors
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-021

#### US-026: Sheet editing
**Description:** As a user, I want to create and navigate sheets so that designs stay modular.

**Acceptance Criteria:**
- [ ] `S` creates a sheet, sheet pins can be placed, `Enter` enters a sheet, `Backspace` leaves it
- [ ] The status line shows the current sheet path as a breadcrumb
- [ ] Command-layer test: create a sheet, enter it and leave it
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-022, US-025

#### US-027: Hierarchical netlist parity
**Description:** As a developer, I want hierarchy checked against KiCad so that flattening is trusted.

**Acceptance Criteria:**
- [ ] Flattened netlist of a two-level fixture with a multi-instanced sheet matches the `kicad-cli` netlist pin groups
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-025, US-024

#### US-028: Annotation
**Description:** As a user, I want references assigned automatically so that the design is complete.

**Acceptance Criteria:**
- [ ] `circuitwright-cli annotate` assigns unique references and leaves existing references unchanged
- [ ] Test: annotating twice changes nothing the second time
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-025

#### US-029: Property editor
**Description:** As a user, I want to edit reference, value, footprint and part-number fields so that the design is complete.

**Acceptance Criteria:**
- [ ] `e` opens the editor for the selected item with all fields editable (reference, value, footprint, MPN, custom fields)
- [ ] Commit puts the edit on the undo stack as one change set
- [ ] Command-layer test: change the value field and read it back
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-018

#### US-030: Selection model
**Description:** As a user, I want to select items so that I can edit them together.

**Acceptance Criteria:**
- [ ] Single select, box select (`v`), select all of a type, extend with `Shift`
- [ ] Selection is a set of item UUIDs exposed to the command layer
- [ ] Command-layer test: box select over two symbols returns both
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-016

#### US-031: Keyboard navigation
**Description:** As a user, I want to move between items without a mouse so that editing stays fast.

**Acceptance Criteria:**
- [ ] `Tab`/`Backtab` cycle items by proximity from the cursor
- [ ] Go-to by reference or net name is available from the palette and centres the canvas on the hit
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-030, US-013

#### US-032: `kicad-cli sch erc` wrapper
**Description:** As a developer, I want ERC results as data so that the GUI and AI can use them.

**Acceptance Criteria:**
- [ ] Runs `kicad-cli sch erc --format json` on a saved file and parses severity, type, description and position
- [ ] Test: a known-bad fixture reports the expected violations
- [ ] A missing `kicad-cli` binary yields a clear error naming the dependency
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-008

#### US-033: ERC markers
**Description:** As a user, I want electrical rule checks shown on the canvas so that I catch mistakes early.

**Acceptance Criteria:**
- [ ] ERC runs from the palette and on save; markers appear on the schematic
- [ ] Severity filter (error, warning); `n`/`N` cycle markers; a panel lists messages
- [ ] Command-layer test: markers from the wrapper map to canvas positions
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-032, US-031

#### US-034: Netlist export command
**Description:** As a user, I want a flattened netlist so that simulation and PCB sync have one source of truth.

**Acceptance Criteria:**
- [ ] `circuitwright-cli netlist` writes a KiCad netlist and a JSON netlist (components with pins per net)
- [ ] `circuitwright-cli nets` and `circuitwright-cli components` print them as JSON
- [ ] The JSON netlist matches the parity fixtures
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-027

#### US-035: Undo and redo
**Description:** As a user, I want undo and redo so that I don't lose work.

**Acceptance Criteria:**
- [ ] `u` undo, `U` redo
- [ ] Test: 100 random change sets undo to the original document
- [ ] Redo is cleared by a new edit
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-018

#### US-036: Autosave and recovery
**Description:** As a user, I want crash recovery so that I don't lose work.

**Acceptance Criteria:**
- [ ] Autosave every 60 s to `.elec/autosave/`
- [ ] Reopening a project with a newer autosave offers recovery in the palette
- [ ] Test: recovery restores the autosaved document
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-035

### Phase 2 — Simulation

#### US-037: Simulator trait and waveform types
**Description:** As a developer, I want a simulator abstraction so that other engines can be added later.

**Acceptance Criteria:**
- [ ] `Simulator` trait: load netlist, run analyses, read vectors, abort
- [ ] Waveform types hold real and complex vectors with their scale and units
- [ ] Analysis parameter types exist for OP, DC, AC, TRAN, NOISE, PZ, TF and sensitivity
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-001

#### US-038: ngspice backend
**Description:** As a user, I want circuits simulated with ngspice so that results are trustworthy.

**Acceptance Criteria:**
- [ ] `NgspiceBackend` loads `libngspice.so` at runtime and reports a clear error naming the missing library
- [ ] Callbacks are registered so console output and progress are received on every call
- [ ] Test: RC divider operating point matches the analytical result within 0.1%
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-037

#### US-039: SPICE mapping fields
**Description:** As a user, I want to attach SPICE models to symbols so that real parts simulate.

**Acceptance Criteria:**
- [ ] Per-symbol SPICE prefix, model name, pin order map and model include files are read, written and editable
- [ ] Include search paths are stored per project in `.elec/sim/`
- [ ] Test: fields survive a save and reload
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-006

#### US-040: SPICE netlist generator
**Description:** As a user, I want a SPICE netlist generated from the schematic so that I can simulate it.

**Acceptance Criteria:**
- [ ] Emits one line per component with mapped nodes plus `.include`/`.lib` lines for models
- [ ] Test: diode with external model file gives forward current matching the diode equation within 2% at one bias point
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-039, US-038

#### US-041: OP, DC and transient analyses
**Description:** As a user, I want operating point, DC sweep and transient analyses so that I can characterise a circuit.

**Acceptance Criteria:**
- [ ] Each analysis has a typed parameter set and an `.elec/sim/` config file
- [ ] Test: RC step response matches V(t) = V0(1 - exp(-t/RC)) within 1%
- [ ] Aborting a running analysis returns within one second
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-038, US-040

#### US-042: AC and noise analyses
**Description:** As a user, I want AC and noise analyses so that I can check frequency behaviour.

**Acceptance Criteria:**
- [ ] AC sweep supports decade, octave and linear steps on lin or log axes
- [ ] Test: RC cutoff frequency matches 1/(2*pi*R*C) within 1%
- [ ] Noise analysis returns input and output noise spectra
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-041

#### US-043: Pole-zero, transfer function and sensitivity analyses
**Description:** As a user, I want small-signal analyses so that I can characterise stability and sensitivity.

**Acceptance Criteria:**
- [ ] Pole-zero returns poles and zeros as complex values
- [ ] Transfer function returns DC gain and input/output impedance at the operating point
- [ ] Test: RC low-pass pole matches -1/(RC) within 1%
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-041

#### US-044: Probes
**Description:** As a user, I want to mark nets and pins as probes so that I choose what is recorded.

**Acceptance Criteria:**
- [ ] A probe can be toggled on the net or pin under the cursor from the keyboard
- [ ] Probes show as markers on the schematic and persist in `.elec/sim/probes.toml` per sheet instance path
- [ ] Command-layer test: toggle a probe, reload, confirm it is still there
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-023, US-020

#### US-045: Probe list panel
**Description:** As a user, I want a list of probes so that I can review and remove them.

**Acceptance Criteria:**
- [ ] Panel lists probes by net name; `d` removes; `Enter` centres the canvas on the probe
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-044

#### US-046: Plot view
**Description:** As a user, I want a keyboard-driven plot view so that I can inspect waveforms.

**Acceptance Criteria:**
- [ ] Multi-trace plot with lin/log axes, grid and legend
- [ ] Traces can be hidden and renamed from the keyboard
- [ ] Scales are chosen from the data with SI prefixes
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-037, US-013

#### US-047: Cursors and measurements
**Description:** As a user, I want cursors and measurements so that I can read values.

**Acceptance Criteria:**
- [ ] `c` toggles cursors; readout shows delta and each cursor's value
- [ ] Measurements per trace: min, max, peak-to-peak, mean, frequency
- [ ] Test: frequency measurement on a synthetic sine is within 0.5%
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-046

#### US-048: Trace math and FFT
**Description:** As a user, I want derived traces and spectra so that I can analyse results.

**Acceptance Criteria:**
- [ ] `m` defines a trace from an expression over existing traces
- [ ] FFT view computes the spectrum of a selected transient trace
- [ ] Test: FFT of a synthetic sine peaks at its frequency bin
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-047

#### US-049: Plot export
**Description:** As a user, I want to export plots so that I can share results.

**Acceptance Criteria:**
- [ ] CSV export writes time or frequency and each visible trace
- [ ] PNG export writes the plot as shown
- [ ] Test: CSV export of a known trace re-reads with equal values
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-046

#### US-050: Test file format
**Description:** As a user, I want to define tests as assertions on measurements so that a design is validated objectively.

**Acceptance Criteria:**
- [ ] YAML in `.elec/tests/`: name, analysis, measurement, assertion (range, ratio, monotonic, settle time)
- [ ] Assertion evaluation is a pure function from waveforms to pass/fail plus measured value
- [ ] Test: each assertion kind passes and fails on constructed waveforms
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-037

#### US-051: Test runner
**Description:** As a user, I want to run tests and see pass/fail so that I know whether the circuit is valid.

**Acceptance Criteria:**
- [ ] `circuitwright-cli test run [name]` and `t` in the GUI run tests and report pass/fail per test
- [ ] Report includes measured value, expected range and failing expression
- [ ] Test: a deliberately failing assertion reports failure
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-050, US-041

#### US-052: PDF test report
**Description:** As a user, I want a printable report so that validation can be shared.

**Acceptance Criteria:**
- [ ] `circuitwright-cli test report <pdf>` writes a PDF with one section per test: setup, pass/fail, measured values and the plot
- [ ] The report can also be produced from the GUI test panel
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-051, US-049

### Phase 3 — AI assistant

#### US-053: AI provider trait and configuration
**Description:** As a user, I want to configure any OpenAI-compatible or Anthropic endpoint, including a local server, so that I control model and cost.

**Acceptance Criteria:**
- [ ] `~/.config/circuitwright/ai.toml` defines providers (kind, base URL, model); secrets come from environment variables or a named command
- [ ] Provider trait covers chat, tool calls and image input
- [ ] Config parse errors name the offending key
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-001

#### US-054: OpenAI-compatible provider
**Description:** As a user, I want OpenAI-compatible endpoints supported so that local servers work.

**Acceptance Criteria:**
- [ ] Implements chat, tool calls and image input against a local HTTP fixture server
- [ ] Tests cover plain reply, tool-call request, tool-result round trip and HTTP error
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-053

#### US-055: Anthropic provider
**Description:** As a user, I want Anthropic endpoints supported so that I can choose the model.

**Acceptance Criteria:**
- [ ] Implements chat, tool calls and image input against a local HTTP fixture server
- [ ] Tests cover plain reply, tool-call request, tool-result round trip and HTTP error
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-053

#### US-056: `circuitwright-cli ai check`
**Description:** As a user, I want to verify my AI configuration so that failures are obvious.

**Acceptance Criteria:**
- [ ] `circuitwright-cli ai check` verifies connectivity and reports tool-calling and vision support per configured provider
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-054, US-055

#### US-057: Read tools
**Description:** As an AI assistant, I need read tools so that I can understand the project.

**Acceptance Criteria:**
- [ ] Tools: project summary, sheets, components, nets, ERC markers, test and simulation results
- [ ] Each tool calls the command bus and returns JSON
- [ ] Tool catalog is exported as JSON Schema for both providers
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-056, US-032, US-034, US-051

#### US-058: Propose-change tool
**Description:** As an AI assistant, I need a propose-change tool so that I can suggest edits.

**Acceptance Criteria:**
- [ ] Write tool emits a ChangeSet JSON validated against a published schema; invalid sets are rejected without touching the document
- [ ] Valid proposals are stored with the conversation turn that produced them
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-057, US-005

#### US-059: Proposal review panel
**Description:** As a user, I want to see AI edits as a diff before they apply so that I stay in control.

**Acceptance Criteria:**
- [ ] Panel lists added, changed and removed items and highlights them on the canvas
- [ ] `y` applies (one undo step), `n` rejects
- [ ] Command-layer test: apply then undo restores the document
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-058, US-035

#### US-060: Review editing and auto-apply
**Description:** As a user, I want to edit a proposal and to auto-apply low-risk categories so that review fits my trust level.

**Acceptance Criteria:**
- [ ] `e` opens the change set as editable JSON; invalid edits are rejected with reasons
- [ ] Per-category auto-apply switches exist in settings and are off by default
- [ ] Test: an enabled category applies without review; a disabled one does not
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-059

#### US-061: Component selection assistant
**Description:** As a user, I want AI to suggest parts from requirements so that selection is faster.

**Acceptance Criteria:**
- [ ] From a requirements prompt the assistant searches the local index and returns ranked candidates with reasons
- [ ] A candidate is always a real `library:nickname` from the index; unknown names are dropped
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-057

#### US-062: Place suggested component
**Description:** As a user, I want to place a suggested part in one step so that selection flows into the schematic.

**Acceptance Criteria:**
- [ ] Choosing a candidate produces a placement proposal in the review panel
- [ ] Command-layer test: accept places the symbol
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-061, US-059

#### US-063: Sub-circuit assistant
**Description:** As a user, I want AI to draft a sub-circuit so that I start from a sensible block.

**Acceptance Criteria:**
- [ ] A prompt yields a placed and wired block as one proposal
- [ ] Connectivity check runs on the proposal before it is shown; unconnected pins other than those requested are listed
- [ ] Command-layer test on a prompt fixture: accepting yields zero unexpected unconnected pins
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-059

#### US-064: Validation assistant
**Description:** As a user, I want AI to explain ERC, simulation and test failures and propose fixes so that debugging is quicker.

**Acceptance Criteria:**
- [ ] Selecting a marker or failed test sends it to the assistant with its context
- [ ] Reply can include a fix as a proposal
- [ ] Conversation is appended to `.elec/ai/notes.md`
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-059, US-033, US-051

#### US-065: `ComponentSource` trait and KiCad official source
**Description:** As a user, I want component sources behind one interface so that more can be added.

**Acceptance Criteria:**
- [ ] Trait: search, fetch (symbol, linked footprint, 3D model), licence
- [ ] KiCad official libraries adapter fetches from the configured library URL and is verified against recorded HTTP fixtures
- [ ] Sources without a licence are refused
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-057

#### US-066: Web import into project library
**Description:** As a user, I want missing components fetched from the web into my project library so that I don't leave the harness.

**Acceptance Criteria:**
- [ ] Approved import writes symbol, footprint and 3D model to `<project>/library/` and registers them in the project library table
- [ ] Metadata records source URL, licence and date
- [ ] Import requires user approval; fixture tests cover success, not-found and licence-missing
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-065, US-015

#### US-067: SnapEDA source adapter
**Description:** As a user, I want SnapEDA searchable so that more parts are available.

**Acceptance Criteria:**
- [ ] Implements search and fetch for the source, verified against recorded HTTP fixtures
- [ ] Missing credentials produce an error naming the required setting
- [ ] The source's licensing terms are shown in the import approval step
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-066

#### US-068: Ultra Librarian source adapter
**Description:** As a user, I want Ultra Librarian searchable so that more parts are available.

**Acceptance Criteria:**
- [ ] Implements search and fetch for the source, verified against recorded HTTP fixtures
- [ ] Missing credentials produce an error naming the required setting
- [ ] The source's licensing terms are shown in the import approval step
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-066

#### US-069: Digi-Key source adapter
**Description:** As a user, I want Digi-Key searchable so that more parts are available.

**Acceptance Criteria:**
- [ ] Implements search and fetch for the source, verified against recorded HTTP fixtures
- [ ] Missing credentials produce an error naming the required setting
- [ ] The source's licensing terms are shown in the import approval step
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-066

#### US-070: AI test proposal
**Description:** As a user, I want AI to propose tests from the schematic so that validation covers what I forgot.

**Acceptance Criteria:**
- [ ] From sheet and intent text the assistant writes tests in the `.elec/tests/` YAML format
- [ ] Proposed tests run immediately; results and YAML show in the review panel
- [ ] Accepting writes the files; rejecting leaves `.elec/tests/` unchanged
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-051, US-057, US-059

#### US-071: Image import command
**Description:** As a user, I want to import a hand sketch or photo of a schematic so that it becomes an editable design.

**Acceptance Criteria:**
- [ ] `circuitwright-cli import image <file>` sends the image to a vision-capable model and returns components and connections as JSON
- [ ] Without a vision model the command fails naming the requirement
- [ ] Fixture test parses a canned model reply into components and connections
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-056

#### US-072: Image import proposal
**Description:** As a user, I want to review an imported sketch against the image so that I can fix what the model got wrong.

**Acceptance Criteria:**
- [ ] Matched components map to library symbols; unmatched ones appear as placeholders listed for resolution
- [ ] Canvas shows the proposal beside the source image with matching orientation
- [ ] Command-layer test: accepting adds the matched symbols
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-071, US-059

### Phase 4 — PCB

#### US-073: KiCad 10 PCB reader: footprints and copper
**Description:** As a user, I want to open existing KiCad 10 boards so that I can continue old work.

**Acceptance Criteria:**
- [ ] Parses footprints, pads, tracks, vias, layers and the board outline from a KiCad 10 `.kicad_pcb`
- [ ] Version handling follows the schematic reader; the fixture board is generated with the installed `pcbnew` Python module (10.0.8)
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-003, US-004

#### US-074: KiCad 10 PCB reader: zones and rules
**Description:** As a user, I want all board constructs read so that nothing is lost when opening a file.

**Acceptance Criteria:**
- [ ] Parses zones (filled polygons and fill settings), blind and buried vias, and board design rules
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-073

#### US-075: KiCad 10 PCB writer
**Description:** As a user, I want to save boards that KiCad 10 opens without repair prompts.

**Acceptance Criteria:**
- [ ] Round-trip test on a board with zones and blind vias gives an equal document
- [ ] `kicad-cli pcb export gerbers` succeeds on a written board
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-074

#### US-076: PCB canvas
**Description:** As a user, I want to see and navigate the board so that I can lay it out.

**Acceptance Criteria:**
- [ ] Canvas with pan/zoom draws pads, tracks, vias, zones and outline per layer
- [ ] Layer visibility toggles and a layer panel; items can be highlighted
- [ ] Hit test returns the topmost item on visible layers
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-075, US-014

#### US-077: PCB change operations
**Description:** As a user, I want board edits as change sets so that they are undoable.

**Acceptance Criteria:**
- [ ] Move, rotate, flip and delete footprint, and add/delete track and via, are change-set builders
- [ ] Property test: apply plus inverse restores the board
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-075, US-005

#### US-078: Board sync from netlist
**Description:** As a user, I want each board updated from the schematic so that nets and footprints match.

**Acceptance Criteria:**
- [ ] Sync adds, removes and rewires footprints per the annotated netlist, keeping existing placement
- [ ] Test: renaming a net propagates; removing a component removes its footprint
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-077, US-034

#### US-079: Board sync command and sheet assignment
**Description:** As a user, I want to choose which sheets go to each board so that multi-board projects work.

**Acceptance Criteria:**
- [ ] `circuitwright-cli board sync <board>` works; a board takes only the sheets assigned to it in the sidecar
- [ ] New footprints are placed in an import area
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-078, US-010

#### US-080: Footprint chooser
**Description:** As a user, I want help choosing a footprint when a symbol allows several so that I pick the right package.

**Acceptance Criteria:**
- [ ] Symbols without a footprint or with several candidates open a chooser listing candidates from the symbol's footprint filters
- [ ] Each candidate shows package, height and pad count
- [ ] Choosing assigns the footprint field; `circuitwright-cli board sync` adds the footprint
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-076, US-015

#### US-081: Footprint recommendation
**Description:** As a user, I want a ranked footprint recommendation with reasons so that package choice is faster.

**Acceptance Criteria:**
- [ ] From user constraints the assistant ranks candidates with reasons, shown in the chooser
- [ ] Accepting a recommendation assigns the footprint and syncs to every board
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-080, US-057, US-079

#### US-082: Track geometry and clearance checking
**Description:** As a developer, I want clearance checks as pure functions so that routing and AI can call them.

**Acceptance Criteria:**
- [ ] Pure functions compute segment/segment, segment/pad and via/pad distances
- [ ] Clearance check compares against board design rules per layer and net class
- [ ] Tests cover violating and non-violating geometries
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-077

#### US-083: Interactive routing
**Description:** As a user, I want to route tracks from the keyboard so that layout doesn't require a mouse.

**Acceptance Criteria:**
- [ ] `q` routes from the pad or track under the cursor, `v` places a via, `Space` toggles the layer
- [ ] Violations are drawn in the error colour while routing
- [ ] Routed tracks persist after save and reload
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-082, US-076

#### US-084: Routing edits
**Description:** As a user, I want to remove tracks so that I can redo a route.

**Acceptance Criteria:**
- [ ] `d` deletes the track under the cursor; `D` rip-ups the whole net
- [ ] Command-layer test: rip-up removes all tracks and vias of one net and no others
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-083

#### US-085: Deterministic placer: grouping and keep-outs
**Description:** As a user, I want components grouped by net affinity so that routing is short.

**Acceptance Criteria:**
- [ ] Placer groups components by net affinity and respects keep-out areas and the board outline
- [ ] Placer is a pure function of the board and returns a change set
- [ ] Test: total net length on a fixture is lower than that of the imported layout
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-078

#### US-086: Placer: connectors and decoupling
**Description:** As a user, I want connectors at edges and decoupling capacitors near their ICs so that the floorplan is sensible.

**Acceptance Criteria:**
- [ ] Connectors are placed along board edges; decoupling capacitors within a configurable distance of their IC power pins
- [ ] Tests assert both rules on a fixture
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-085

#### US-087: Placement proposal review
**Description:** As a user, I want AI to propose component placement so that I start from a sensible floorplan.

**Acceptance Criteria:**
- [ ] Deterministic placement and AI-supplied constraints both produce a proposal in the review panel
- [ ] Applying a placement is one change set and fully undoable
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-086, US-059

#### US-088: Stackup and closed-form impedance
**Description:** As a user, I want trace width and gap for my stackup so that controlled-impedance nets are right.

**Acceptance Criteria:**
- [ ] Stackup (layers, dielectric thickness, Er, copper) and target impedance stored per board in the sidecar
- [ ] Computes width for single-ended and width/gap for differential lines from closed-form formulas
- [ ] Tests: microstrip and stripline results match IPC-2141 reference values within 5%
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-075

#### US-089: Impedance plugin interface
**Description:** As a user, I want to swap in a field solver so that RF work can use better models.

**Acceptance Criteria:**
- [ ] An `ImpedanceSolver` trait lets an external field-solver adapter replace the closed-form formulas
- [ ] The solver in use is recorded in the board sidecar
- [ ] Test: a stub solver is selected by configuration
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-088

#### US-090: Differential-pair route proposal
**Description:** As a user, I want help routing differential pairs so that high-speed sections are correct.

**Acceptance Criteria:**
- [ ] Selecting a pair and asking for a route produces a length-matched geometry proposal at the computed width/gap
- [ ] Proposal is checked by the clearance functions before it is shown
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-089, US-082

#### US-091: Route impedance report
**Description:** As a user, I want length mismatch and impedance per route so that I know a pair is acceptable.

**Acceptance Criteria:**
- [ ] Per-route length mismatch and computed impedance are reported
- [ ] Routes exceeding the configured mismatch tolerance are flagged
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-090

#### US-092: `kicad-cli pcb drc` wrapper
**Description:** As a developer, I want DRC results as data so that the GUI and AI can use them.

**Acceptance Criteria:**
- [ ] Runs `kicad-cli pcb drc --format json --severity-all` and parses type, severity, description and position
- [ ] Test: fixture with a clearance violation reports it
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-075

#### US-093: DRC markers
**Description:** As a user, I want design rule violations shown on the board so that it is manufacturable.

**Acceptance Criteria:**
- [ ] DRC runs from the palette and on save; violations appear as markers; `n`/`N` cycle them
- [ ] A violation can be sent to the validation assistant
- [ ] Command-layer test: violations map to canvas positions
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
- [ ] Command-layer integration test covers the action each keybinding dispatches to
- [ ] cargo run -p cw-app -- --screenshot <scene> --out <png> renders the changed scene
**Depends on:** US-092, US-031, US-064

#### US-094: Panelisation generator
**Description:** As a user, I want to build a panel from a board so that small boards can be assembled in batches.

**Acceptance Criteria:**
- [ ] Generates a separate panel `.kicad_pcb` from columns, rows, spacing and separation method (V-cut or mouse bites)
- [ ] Original board file is unchanged
- [ ] Test: a 2x2 panel contains four copies at the expected offsets
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-077

#### US-095: Panel regeneration and check
**Description:** As a user, I want the panel kept in step with the board so that I can iterate.

**Acceptance Criteria:**
- [ ] `circuitwright-cli panel regenerate` rebuilds the panel from the current board
- [ ] Panel DRC reports no violations beyond the original board's
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-094, US-092

#### US-096: `kicad-cli pcb export` wrapper
**Description:** As a developer, I want production outputs as wrapped commands so that export is reliable.

**Acceptance Criteria:**
- [ ] Exports Gerbers, drill files, IPC-D-356 netlist, component positions and STEP for a board
- [ ] Each failing `kicad-cli` step returns an error naming the command and exit code
- [ ] Test: a written board exports all five outputs
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-075

#### US-097: BOM and pick-and-place
**Description:** As a user, I want a BOM and placement files so that assembly can be ordered.

**Acceptance Criteria:**
- [ ] BOM CSV from schematic fields with configurable grouping; pick-and-place CSV per board side
- [ ] Test: a fixture with two identical resistors groups to one BOM line with quantity 2 when grouped by value and footprint
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-034

#### US-098: `circuitwright-cli export fab`
**Description:** As a user, I want a fabrication package so that I can order boards.

**Acceptance Criteria:**
- [ ] Writes `exports/<board>-<timestamp>/` with a ZIP, layer list and stackup summary
- [ ] Exits non-zero if any export step fails
- [ ] Test: export of a fixture board produces the ZIP and both summary files
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-096, US-097, US-088

### Phase 5 — Completion

#### US-099: Keyboard coverage audit
**Description:** As a user, I want every action reachable by key so that the mouse is optional.

**Acceptance Criteria:**
- [ ] Test enumerates every action ID and fails on any unbound in its context unless listed as palette-only
- [ ] Help overlay lists every binding of the active context
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-013, US-093, US-072, US-045

#### US-100: Documentation and packaging
**Description:** As a new user, I want a README, keymap reference and a build recipe so that I can install and learn the tool.

**Acceptance Criteria:**
- [ ] README covers build, dependencies (`kicad-cli`, `libngspice`), AI configuration and a guided first project
- [ ] Keymap reference generated from the default keymap file
- [ ] PKGBUILD builds and installs `circuitwright` and `circuitwright` binaries
- [ ] cargo xtask fmt passes
- [ ] cargo xtask clippy passes
- [ ] cargo xtask test passes
**Depends on:** US-098, US-099

## Functional Requirements

- FR-1: The system must store schematics and boards in KiCad 10 file formats and keep its own data in `.elec/` sidecar files inside the project directory.
- FR-2: The system must apply every document mutation, from GUI, CLI or AI, as a `ChangeSet` through the command bus.
- FR-3: The system must never apply an AI-originated change set without user approval, except in categories the user has enabled for auto-apply.
- FR-4: The system must provide a command palette and a configurable vim-like keymap for every context.
- FR-5: The system must support hierarchical schematics with recursive sheet instances.
- FR-6: The system must run simulations through ngspice (`libngspice`) behind a `Simulator` trait.
- FR-7: The system must support OP, DC, AC, transient, noise, pole-zero, transfer function and sensitivity analyses.
- FR-8: The system must let users define tests as assertions on simulation measurements and report pass/fail, on screen and as a PDF report.
- FR-9: The system must let a project contain zero or more PCBs, each tied to selected schematic sheets.
- FR-10: The system must route tracks with live clearance checking and support differential-pair and controlled-impedance geometry proposals.
- FR-11: The system must compute impedance from closed-form formulas, replaceable through an impedance-solver plugin.
- FR-12: The system must generate panelised boards and fabrication packages through `kicad-cli`.
- FR-13: The system must support OpenAI-compatible and Anthropic endpoints, including local servers.
- FR-14: The system must import symbols, footprints and 3D models from pluggable web sources (KiCad official, SnapEDA, Ultra Librarian, Digi-Key) and record licence metadata.
- FR-15: The system must convert sketch or schematic images into proposed schematics when a vision-capable model is configured.
- FR-16: The system must expose all project operations through a headless CLI with JSON output.

## Non-Goals

- Own Gerber, ODB++ or STEP exporter; `kicad-cli` is the production path.
- A push-and-shove interactive router; interactive routing is walkaround with violation highlighting.
- Guaranteed 100% completion from AI auto-routing.
- 3D mechanical CAD or enclosure design.
- Firmware, HDL or multi-board system simulation.
- Cloud sync, accounts and real-time collaboration.
- SPICE model extraction or creation from datasheets.
- Windows and macOS packaging in this PRD.
- A web or TypeScript UI.

## Technical Considerations

- **Workspace layout:** `cw-core` (model, change sets, command bus), `cw-kicad` (s-expressions, file I/O, library tables, `kicad-cli` wrapper), `cw-netlist` (connectivity, flattening), `cw-sim` (simulator trait, ngspice, plot data, tests), `cw-pcb` (placement, routing geometry, panelisation), `cw-ai` (providers, tools, proposals, component sources), `cw-cli` (binary `circuitwright`), `cw-app` (binary `circuitwright`, egui), `xtask`.
- **Headless core:** the GUI is a thin layer over the same command bus as the CLI. AI tools are JSON Schema descriptions of that bus.
- **KiCad version:** files are written in KiCad 10 format and verified against the installed `kicad-cli` 10.0.8.
- **ngspice:** loaded at runtime with `libloading`; callbacks must be registered so output and progress are received on every call [INFERENCE: confirm the callback mechanism against the ngspice 47 header].
- **GUI:** egui/eframe on wgpu; canvas rendering through `egui::Painter` with per-item hit testing. Large documents need per-sheet viewport culling [INFERENCE: to measure].
- **AI providers:** chat, tool calls and image input behind one trait; wire-format tests run against a local HTTP fixture server, never a live API.
- **Component sources:** each source is an adapter behind the `ComponentSource` trait; every adapter is verified against recorded HTTP fixtures.
- **Determinism:** the placer and the impedance calculations are pure functions with tests; AI only supplies parameters and constraints.
- **Licensing:** imported components carry their licence; sources without one are refused.

## Success Metrics

- A two-level hierarchical design is drawn, annotated, ERC-clean and exported to netlist using keys only.
- RC divider and RC step-response tests match analytical results within the stated tolerances.
- Each AI feature produces a proposal that applies and undoes cleanly.
- A board is placed, routed, DRC-clean and exported to a fabrication ZIP.
- All quality gates pass on every story.

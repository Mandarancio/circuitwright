# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Circuitwright is an open-source EDA workbench: a Rust/egui desktop app with circuit code (the `.ecl` DSL) beside live schematic, PCB, simulation and thermal views. KiCad 10 files are the interchange format.

## Which docs to trust

- `tasks/roadmap-0.2.0.md` is the plan for the next release (R14–R18: tests over time, then firmware and FPGAs with the circuit), made from `tasks/spec-cosim.md`. Tick what is done there. R14 is built; the syntax of the rest is proposed.
- `tasks/rebuild-plan.md` is the plan up to 0.1.0 (milestones R1–R13; commits are prefixed with the milestone). It describes the target, not only what exists: `cw-plot` is not built, and the crate renames/merges in its reuse map were not done.
- `docs/language.md` is the guide to the `.ecl` language, and `examples/` has projects of several files. `cw-doc/tests/guide.rs` checks both; change them with the language.
- `docs/cli.md` is the guide to the `circuitwright-cli` command.
- `docs/assistants.md` is the guide to the MCP server and the skill in `skills/circuitwright`.
- `docs/rules.md` is the guide to the linter's rule files.
- `docs/editors.md` is the guide to the language server in Emacs, Neovim and Helix.
- `docs/features.md` lists the features and `docs/development.md` tells how to build, test and release.
- The other guides in `docs/` are for users, and so is the wiki, which `docs/wiki.py` writes from them: a new guide needs a line in its `PAGES`.
- `tasks/retarget-opensource-eda.md` and `tasks/prd*` predate the rebuild. Their statements that Emacs or Python is the delivery target are superseded.

## Commands

```sh
cargo xtask                                         # fmt check, clippy -D warnings, tests; stops at first failure
cargo xtask install                                 # both programs, cw and cw-cli, and the menu entry (assets/desktop)
cargo xtask test                                    # a single gate: fmt | clippy | test
cargo test -p cw-doc                                # one crate
cargo test -p cw-app --test pcb_view                # one integration test file
cargo test -p cw-netlist <name_substring>           # one test

cargo run -p cw-app -- [<dir|.ecl|.kicad_pro>]      # GUI (binary `circuitwright`)
cargo run -p cw-app -- --screenshot <scene> --out <png> <dir|.kicad_pro>
cargo run -p cw-cli -- --project <dir> netlist      # headless CLI (binary `circuitwright-cli`)
cargo run -p cw-cli -- --project <dir|.ecl> check|sim|test|build|export
cargo run -p cw-cli -- --project <dir> check --strict --kicad   # and KiCad's ERC and DRC
sh assets/appimage/build.sh                         # the AppImage; needs appimagetool
cargo run -p cw-cli -- import <.kicad_pro> <folder>  # code from a KiCad project
cargo run -p cw-cli -- fmt [--check] <file.ecl>...  # layout of the code
cargo run -p cw-cli -- part search <words>          # the catalogue; also show, online, import
cargo run -p cw-cli -- --project <dir> rule list      # the linter's rules; also show, propose, approve
cargo run -p cw-cli -- lsp                          # language server on stdio
```

`--screenshot` renders off-screen without a display, but needs a `.kicad_pro`; it does not work on a pure `.ecl` project. Without an argument the GUI opens on the welcome dialog and writes nothing; a directory *named* that has no project gets a starter `main.ecl`.

Python toolkit (from `python/`): `python -m circuitwright.cli --help`

Emacs tests (from `emacs/circuitwright-emacs/`; same pattern for `atopile-emacs`):
`emacs -Q --batch -L . -l circuitwright-emacs-test.el -f ert-run-tests-batch-and-exit`

`emacs/ecl-mode` is the mode for `.ecl`, whose test runs eglot on the real server; it skips that without one:
`CIRCUITWRIGHT_CLI=<target>/debug/circuitwright-cli emacs -Q --batch -L . -l ecl-mode-test.el -f ert-run-tests-batch-and-exit`

### External tools

- `poppler` (`pdftotext`, `pdftoppm`): data sheets. Tests that read a PDF return early without it.
- `kicad-cli` (KiCad 10): ERC, Gerber export, the 3D view's model and netlist parity. Tests comparing against it silently return early when it is missing, so a green run without it does not prove KiCad compatibility.
- `ngspice`: simulation. `cw-app/tests/thermal.rs` runs it for real and fails without it; `CIRCUITWRIGHT_NGSPICE` overrides the binary there.

## Architecture

### Data flow

```
.ecl text ─ cw-lang ─► AST ─ cw-doc::lower ─► Schematic (cw-core) ─► cw-netlist ─► cw-sim (ngspice) ─► cw-thermal
                                      └─────────► Board (cw-pcb) ─► DRC, ratsnest, .kicad_pcb ─► Gerbers (kicad-cli)
.kicad_sch ◄─ cw-kicad ─► Schematic
```

- `cw_core::schematic::Schematic` is the hub: the DSL and KiCad files both become one, and every tool reads it.
- **Connectivity is geometric.** `Schematic` stores wires, labels and pins at coordinates, not nets. `cw-netlist` derives nets from coincident points and labels. Labels of one name join what they are on. The DSL has no coordinates, so `cw-doc/src/arrange.rs` draws the sheet from `Drawing` (the symbols and the nets to join): `arrange/place.rs` puts small parts around their chip and the chips side by side, `arrange/router.rs` runs the short wires, and every piece of a net that no wire joins gets the net's name, or its sign for a supply (`Net::feeds`: also a named net that feeds chips). An unnamed net in pieces is called by a pin, `U3.GPIO4`. A wire that touches a foreign pin, or runs along a foreign wire, shorts two nets for every tool downstream; `arrange` therefore compares the drawn nets with those the code states. Look at a change with `cargo run -p cw-app --example sheets -- examples/daq/main.ecl <folder>`, which writes every sheet as SVG. Take pin positions from `cw_netlist::pin_at`, never from hard-coded offsets.
- `cw_doc::serialize` writes a `Schematic` back to `.ecl`. It preserves connectivity, not layout.
- `cw-doc/src/elaborate.rs` gives the code its meaning before anything is drawn: it unfolds circuits (`F1.R1` becomes the part `F1_R1`), decides what each name is and collects the nets. `lower.rs` draws the result. A new built-in kind needs an entry in its `KINDS` and a symbol in `cw_kicad::seed_symbols`. Kinds that a design defines (`part … { }`) and `connector N` get symbols and simple pads from `symbol.rs`.
- A lowered schematic is only complete with `Lowered::library`, which has the design's own symbols. Resolve, draw, simulate and serialise with that, not with `seed_symbols::prefixed_symbols()`: a symbol that is missing there has no pins, so its nets silently come apart.
- The built-in symbols are KiCad's: `cargo run -p cw-kicad --example seed` writes `seed_symbols.kicad_sym` from the installed libraries. Do not edit that file.
- `cw_kicad::installed` knows the library folders: KiCad's, the user's own and the `library/` of the open project (`use_project`). It indexes a file without parsing it and reads one symbol at a time (`symbol(id)`), with several units side by side and every pin on the grid. After writing to a library call `installed::changed()`: all caches go by its `generation()`.
- `"Lib:Name"` in the code is a part of kind `Lib:Name`; `kind_pins` takes such ids too. Pins at one point of a library symbol are one: `join_stacked` in `elaborate.rs` joins them, or `compare` in `lower.rs` would refuse the drawing. `cw-doc/tests/library.rs` lowers a sample of all installed symbols.
- `cw-parts` is the catalogue: `catalogue.rs` (all of KiCad's libraries in about half a second in a background thread, categories, search, footprints that fit), `draft.rs` (a new part as `part … { }` code), `import.rs` (files and `.zip` into a library folder), `online.rs` (the search of JLCPCB's parts, for facts), `easyeda.rs` (EasyEDA's symbols, footprints and 3D models as KiCad files, whose licence the user accepts first: `Settings::easyeda`; keep its credit in the files and by each use). The window's state is `cw-app/src/parts.rs`, drawn by `desk/shelf.rs`; new parts go to the project's `parts.ecl` (`Workbench::add_kind`, `add_part`). Completion is in `cw-lsp/src/library.rs`, the command line in `cw-cli/src/part.rs`.
- `cw-parts/src/sites.rs` has the pages of the part sites (SnapMagic, Ultra Librarian, SamacSys, …). They need the user's account, so nothing is fetched from them: the browser opens, and `Watch` notices what lands in the folder of downloads (`Shelf::receive`), which is imported only when the user says so. What is odd in each site's archives is handled in `import.rs`.
- `cw-doc/src/package.rs` has the usual footprint of each built-in kind and the short sizes (`pkg=0603`). `cw_pcb::library::footprint` reads pads and 3D models from the installed KiCad libraries (`pkg="lib:name"`). Without them only the usual ones are there and other parts get simple pads, so tests that need real pads return early.
- Half of KiCad's footprints name a 3D model that is not installed. `cw_pcb::stand_in` gives such a footprint, and any with none, the model of a standard package with the same pads, turned to fit; `library::stand_in(id)` tells whose. `Footprint::models` from `library::footprint` is already the borrowed one.
- `cw_pcb::autoroute` (`route.rs`) routes all nets together on a grid, by negotiation (PathFinder), and measures clearances on the real pad shapes. `cw_doc::lower` routes too; `lower_unrouted` leaves it to the caller, which is what the window does (`cw-app/src/routing.rs`), because a large board takes seconds. `tests/route.rs` measures the gaps on the finished board: keep that independent of the router.
- `cw_pcb::route` does a whole `Plan` in a fixed order: pairs (`route/pair.rs`), all other nets, equal lengths (`route/tune.rs`), then planes. Planes are the board's `zones`, several to a layer (`plane … within`; of two that overlap the one of higher `priority` keeps the copper; ask `Board::plane_at`); `plane.rs` computes the copper itself (`Zone::fill`), which the ratsnest, `least_gap`, the PCB view and the `.kicad_pcb` all use. After adding copper to a board with zones, call `pour_all` again.
- Tracks laid by hand (`track`, `via` in the code) are put on the board by `cw-doc/src/track.rs`, before it is routed: `Board::segments` of an unrouted board is what is laid by hand, and `Routed` has only what the router adds. The router joins to it at places along each track (`Goal::track`).
- A `board` inside a `circuit` is that circuit's layout. `cw-doc/src/block.rs` unfolds `place A1 at …` of a use into the items of the outer board, whose spans are all that of this one line; `Lowered::blocks` has the uses, `Shift` turns places in and out. `cw_build::reuse` writes such a layout from what is placed by hand.
- Impedance: `cw_pcb::stackup` has the makers' stackups (their sources are in the file) and what a board is made of; `cw_pcb::impedance` solves the field around a track in two dimensions, and its tests compare it with exact solutions: keep these. `cw-doc/src/impedance.rs` turns `50ohm` and `90ohm` into widths by layer (`Order::on`, `Pair::on`) from the planes next to the net; what it found is in `Routing::impedances`.
- Stackups of the user's own are TOML files, `stackups/` in the project and in `~/.config/circuitwright`: `cw-lang/src/stackups.rs` finds them (`resolve` puts the file in `ast::Stackup::file`), `cw-doc/src/stackups.rs` reads and writes them.
- `Board::keepouts` are areas without tracks, vias or planes (`keepout`). The router, the planes, the DRC and the memory of routes each heed them; ask `Board::bare_at`, `Keepout::bars_track` and `bars_via`. Those within library footprints are not read. `Board::unfitted` has the parts with `fitted=no`, which are `dnp` in the schematic.
- Inner layers are used only when the outer ones do not do (`depths` in `route.rs`). `layers auto` is `Plan::wider`: the layers and planes the board gets when two do not do, which `Routed::apply` then puts on it. A width for the surroundings of a part (`route … at U3`) is a `Plan::near`.
- `cw_pcb::memory` keeps the copper of each net by a number made of its pads and of what the plan asks, not by its name, which is new at each lowering. `reroute` lays again what still fits and routes the rest. `cw_build::routes` keeps it in the project's `.elec/routes`; app and CLI both route through that. When the router would make something else of the same board, raise `memory::VERSION`.
- `Lowered::sections` are the parts of the circuit with a sheet of their own (`cw-doc/src/section.rs`): each file, and each circuit in use. `draw_section` draws one, with the net names of the whole circuit in its netlist. The window keeps the drawn ones in `Workbench::sheet`.
- `Board::layers` is the copper from the top, empty for two layers: read it with `Board::copper()`. A via names only its two ends; ask `Via::on(layer)`.
- `cw_lang::project::resolve` reads a file and its imports into one `Document`. A plain `import` merges the file; `import … as` and `import … from` make an `Item::Module`, which gives only circuits and params. `Span::file` is an index into `ProjectFiles::files`; never use a span's offsets on a text without checking its file.
- Write quantities for ngspice with `units::Value::spice`: ngspice reads `1M` as milli and does not know `4k7`.
- The 3D view builds a `.glb` with `kicad-cli` on a background thread (`cw-app/src/view3d.rs`) after each change to the board. `cw-view3d` draws it with a software depth-buffer rasteriser, because egui has no depth test. `Board::outline` is the board's edge, empty when the code states none; `cw_pcb::body` then gives a rectangle around the parts. The standard boards are in `cw_pcb::format::FORMATS`; a new one also goes in `docs/language.md`, which a test checks.
- SPICE models: a model file becomes an `Item::Models`; `cw-doc/src/models.rs` reads it and `elaborate.rs` picks the model of each part and matches its pins. The choice travels as hidden `Sim.*` fields, and `Lowered::models` has the text of only the models used. Simulate with `spice::emit_with` and that text, or every such part is left out. With models, ngspice runs with `ngbehavior=ltpsa`, for vendors' files are in PSpice's and LTspice's dialects.
- ngspice knows nodes as `n1`, `n2`, …; only `cw_sim::spice::Emitted` can map them back to nets. Read an operating point with `Emitted::op_point`, not `parse_op`.
- `cw-ai` talks to a language model over HTTP (Ollama's protocol and OpenAI's) and knows nothing of the window. It sends `docs/language.md` to the model with every question, so that guide is part of the product: keep it short and right. `prompt.rs` sends the basics, the sections that the question or the code has words of (`TOPICS`), and others while the guide takes less than a quarter of the context; a new heading needs an entry there, and the tool `guide` gets the rest. `cw-app/src/assistant.rs` is the talk itself: it describes the project, tries a proposed file with `Workbench::check`, sends it back at most twice when it has errors, and puts it in the editor (`Workbench::replace`, unsaved) only when the user accepts. Tests use the stand-in server in `cw-ai/tests/common`; no test needs a model.
- The assistant's tools are blocks in its answer (```` ```use search ````), so that any model can use them: `cw_ai::answer::calls` reads them, `cw_ai::prompt` explains them (`TOOLS`, only with room for results), `cw-app/src/tools.rs` does them on a thread, and the results are the next question (`Origin::Tools`). None may change the project beyond `datasheets/` and `rules/proposed`. It fetches only addresses that the user, the project or a result named, for one that a model makes up could carry the project away: keep that check. `cw_parts::web` fetches and searches, never in the user's own network (`Reach::Anywhere` is for tests).
- `cw-lsp` knows what names in the code mean. `index.rs` follows the name rules of `elaborate.rs` over the code as written, not unfolded, and goes on where that stops at an error: change the two together. Completion words are in `complete.rs` (`WORDS`), so a new keyword needs an entry there. `rename` tries its edits on a copy and refuses when any name then means something else. `server.rs` is the protocol for other editors (synchronous, on `lsp-server`); the app calls `cw_lsp::Project` directly (`Workbench::names`, `desk/helper.rs`).
- `cw-build` is what the app and the CLI both do with a project of code: find its first file (`find`), read, lower and route it (`Design`), change the board's size in the code (`shape`), simulate and test it (`sim::run_all`), write its files (`export`), and the user's settings (`settings`). Put such an operation there, not in a front end. `cw-cli/src/code.rs` only shapes the JSON.
- `cw_build::export::sheet` turns a lowered schematic into one that KiCad loads; `lowered.schematic` itself is not. KiCad refuses a sheet with a wire of more than two points or a second colon in a library id, and says only "Failed to load schematic". `cw-build/tests/kicad.rs` compares our nets, names included, with KiCad's.
- `cw_build::kicad` writes a KiCad project to go on with (`export`, the folder `kicad`), apart from `build`: each footprint anew from its library, KiCad's own net names (`kicad_nets`), design rules in the `.kicad_pro`, and the project's own library. It keeps sums of its files in `.circuitwright` and replaces none that KiCad changed. `tests/project.rs` has KiCad check the result against its schematic (DRC with parity) and reads it back: keep that clean. The hidden `Supply` of a power flag carries a supply's voltage to the import.
- `cw_build::checks` has KiCad check a design (`check --kicad`, the Problems view): it writes the project to a temporary folder, gives each thing an id, and finds the lines of the code by those ids. `cw_build::Carried` is what a project has for KiCad alone, `kicad.kicad_dru` and `kicad.toml`; import fills it (`import/rules.rs`) and export passes it on, and `Carried::import` takes the rules of another project (Settings, Checks). In the window use `Workbench::check_with_kicad`; the first file is `Workbench::first_file`, for `entry` is `None` while that file is the open one.
- The distance between two nets is `Board::clearance(nets, line, layer, usual)`: by the nets (`Board::spacing`, from `clearance` in the code), the pairs (`coupled`) and the areas (`areas`). The router, the planes, the DRC, tracks by hand and the memory of routes all go by it; never compare with `Rules::clearance` alone. `cw-doc/src/dru.rs` puts the simple rules of the `.kicad_dru` (in `Document::kicad_rules`) on the plan and tells of the others.
- `cw_pcb::library::footprint` falls back to `seed_footprints.kicad_mod`, the usual footprints and those of `examples/blinker`, so that these work without KiCad. `cargo run -p cw-pcb --example seed_footprints` writes it; do not edit it. For the others one warning says to install KiCad.
- `cw_build::import` makes code of a KiCad project: `import/circuit.rs` from the netlist that `kicad-cli` writes of a copy, `import/board.rs` from the board, `import/library.rs` for symbols and footprints that are not in KiCad's libraries. It works in a hidden folder beside the target and renames it once the nets agree with KiCad's; it never writes to the source. `tests/import.rs` also takes real projects, by `CW_KICAD_PROJECTS=a.kicad_pro:b.kicad_pro`; never put names or contents of such in the repo.
- Pads have the shape that they are made in: `Pad::round` (corners) and `Pad::own` (polygons of a custom pad). The checks measure with `line_to_copper`, the router with `line_to_pad`, which takes round corners as square. KiCad mirrors a part on the bottom in y and we in x: `cw_pcb::write::as_kicad` turns one into the other.
- The linter is `cw-doc/src/lint.rs`: what rules can ask of the nets of a `Lowered`, by the role of each pin. The rules themselves are TOML files, read by `cw-doc/src/rules.rs`: the built-in ones in `cw-doc/rules/` (`BUILT_IN` lists them, `names.toml` has the kinds of parts and the interfaces), a project's own in its folder `rules`. `docs/rules.md` is the guide to them, which a test checks and the MCP server hands out. `lower_project` adds what the linter finds; the window, which lowers by itself, calls `cw_doc::lint` too. `Diagnostic::rule` names the rule, which `# allow: <rule>` in the code silences; `interface i2c a, b` says what nets are for. A new rule also goes in `docs/language.md`, and must say nothing about `examples/`.
- Rules out of files: `cw-doc/src/learn.rs` has the `Finding`, what a pin has or needs, which writes itself as a rule, and finds them in a circuit; `cw-build/src/reference.rs` reads the design (KiCad or code), `cw-build/src/datasheet.rs` a PDF, by poppler and the assistant's model. `believe` there drops what the text does not bear out: keep that check, and a rule read from a drawing marked as such. Its tests make their own PDF and use the stand-in server.
- Rules that a language model suggests wait in `rules/proposed` (`cw_build::rules`), where the linter does not look. Only the user approves them, in the Problems view or with `rule approve`: never add an MCP tool for that.
- `cw_lang::format` indents by blocks and changes nothing within a line.
- DSL `test` blocks are evaluated by `cw-doc/src/tests.rs`. That is product code, not the crate's unit tests.
- A test in which time passes (`TestBlock::is_timed`) is `cw_build::bench`'s: it lays the steps on a time line before anything runs, makes of them a `cw_sim::stimulus::Stimulus`, which `spice::emit_over_time` turns into sources and switches, runs ngspice once for each test and seed, and judges the curves with `cw_doc::tests::verdict`. The outcomes keep the order of all checks, by which the window finds their lines (`place`). `Run::test_plots` has the curves for the Tests view, thinned, of the first seed that failed a check. An `Outcome::note` tells the seed, the time, or that a temperature is a guess. `cw-build/tests/bench.rs` compares with exact solutions: keep that. A new step or check also goes in `WORDS` of `complete.rs`, `ecl-mode` and `docs/language.md`.

### cw-app: state and window

- `Workbench` (`workbench.rs`) is all the state of a code project: buffer, unsaved drafts, diagnostics, and the schematic, board, 3D and simulation state. Every edit calls `refresh`, which brings the views up to date; on errors they keep the last sound version, while warnings do not hold them back. The document is that of the *entry* file: while a file that the entry imports is open, the views show the whole project (`Workbench::resolve`). Files changed on disk are picked up by `check_disk`.
- `Layout` (`layout/`) is the Blender-like tree of areas in workspaces, without egui. It is stored in the project's `.elec/layout.toml`, starting from the user's default in `~/.config/circuitwright/layout.toml`, or else from `Layout::factory`.
- `Desk` (`desk/`) is the window: it draws the layout and turns the mouse, keys and menus into calls on the two above. A new view is a `View` variant plus its arms in `desk/views.rs`; a new action is a `Command`, whose usual key is `Command::shortcut()`. The key in force is in `desk/keys.rs`, which the user's settings change: take it from `Keys` (`Keys::hint` for tooltips), and never write a key into a text. `desk/tests.rs` drives it with synthetic events and no display. 
- The settings are in `~/.config/circuitwright/settings.toml`, beside the layout. `Desk::follow_settings` applies and writes `Desk::settings` each time it changes, so the dialog (`desk/preferences.rs`) only edits them.
- What the cursor in the code is on is pointed out in all views: `cw_lsp::Project::focus` finds the parts, pins and nets with `Lowered::meanings` (`cw-doc/src/meaning.rs`), and `highlight.rs` turns them into what each view lights. A part picked in a view goes the same way (`Workbench::lit`), and so does a net clicked in the schematic (`select_net`), whose pieces `Highlight::ties` joins with dashed lines.
- The schematic, the PCB and the 3D view move to the part picked (`Settings::follow`): `Workbench::aim` is what the user picked last and a number that changes with each pick, so that a refresh or opening a project moves nothing. `Follow` in `desk/views.rs` compares that number and holds a view still after a click in it, for a double click to find the part again; `Nav::follow` and `Viewer::follow` go there until the user moves the view, and zoom only with `Settings::follow_zoom`, leaving `SHEET_ROOM` or `BOARD_ROOM` in view.
- Edit mode (`edit/board.rs`, `edit/sheet.rs`) changes no board or schematic: what the mouse does becomes a change to the text through `Workbench::edit_code` and `cw_build::edit::Editor`, which replaces or adds single lines by the spans of the AST, and is taken back when the code then has errors. The views have an undo of their own (`undo_edit`). `Lowered::hand` tells which copper and texts of the board are in the code, by their numbers; `Lowered::paths` what the code calls each part. A track of the router becomes code when it is changed, and a deleted one also needs `route … off`, or it would come back.
- `sheet` blocks (`cw-doc/src/layout.rs`) put parts on the schematic. The automatic layout is first made as if there were none, so that moving one part leaves the others where they are.
- `modal/` is Vim's and Helix's editing without egui: keys in, text and selection out, with `Act` for what the program is to do. Its tests are tables of text, keys and result. `desk/modes.rs` takes the events before the text field does; what is typed in insert mode is the field's own.
- `desk/rich.rs` draws Markdown, for the assistant's answers and the hovers.
- `Host` (`host.rs`) is what `app.rs` runs in eframe: the `Desk` of the open project, the `Welcome` dialog (`welcome.rs`), or that over the desk. It changes projects by building a new `Desk`, and keeps the latest ones in `~/.config/circuitwright/recent.toml` (`recent.rs`).
- `Shell` (`shell.rs`, drawn by `view.rs`) is the older modal, keyboard-driven KiCad schematic editor, shown in the `Sheet` view. It exists only when the project has a `.kicad_pro`. It takes plain `key::Key` values and knows nothing about egui (`tests/shell.rs`); `render.rs` draws it off-screen to PNG.

### Editing and the CLI

- Schematic edits are `ChangeSet`s (`cw-core/src/change.rs`): applying one returns its inverse, which is how undo works, and a change set that does not apply leaves the document untouched.
- `cw-core/src/command.rs` is the command bus shared by CLI and GUI. It does no I/O; callers load and save. Put new project operations there rather than in one front end.
- `circuitwright-cli` prints exactly one JSON document: the result on stdout, or an error object on stderr (`lsp` and `mcp` excepted, whose stdout is the protocol). Exit code 1 is a failed command, 2 is a usage error.
- `cw-cli/src/mcp.rs` serves the commands as MCP tools: each is a command line run in the process, so a new tool is an entry in `TOOLS` and a line in `Tool::command`. Nothing a tool calls may print to stdout. A new tool or command also goes in `skills/circuitwright/SKILL.md` and `docs/assistants.md`.
- KiCad project metadata (such as registered boards) lives in the `.elec/project.toml` sidecar beside the `.kicad_pro`.

### Outside the Rust workspace

`python/circuitwright` is a separate circuit-as-Python toolkit with its own KiCad writer and simulation code, kept for scripting and CI; it shares no code with the crates. `emacs/circuitwright-emacs` drives that toolkit, and `emacs/atopile-emacs` targets atopile, which the project has abandoned.

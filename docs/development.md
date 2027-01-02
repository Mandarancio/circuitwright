# Development

```sh
cargo run -p cw-app -- examples/blinker    # run the application from source
cargo xtask clippy                         # lints; a warning is an error
cargo xtask test                           # all tests
cargo test -p cw-doc                       # the tests of one crate
```

Install KiCad and ngspice, also as a library (`libngspice0`), before you run the tests. Without `kicad-cli`, those
that compare with KiCad pass without checking anything.

| Where | What |
|---|---|
| `crates/cw-lang`, `cw-doc` | the language, and how code becomes a schematic and a board |
| `crates/cw-core`, `cw-netlist`, `cw-kicad` | the schematic, its nets, KiCad's files |
| `crates/cw-pcb`, `cw-view3d` | the board, routing and planes; the 3D view |
| `crates/cw-sim`, `cw-thermal` | ngspice and heat |
| `crates/cw-parts`, `cw-ai`, `cw-lsp` | the parts catalogue, the assistant, the language server |
| `crates/cw-build`, `cw-app`, `cw-cli` | what both programs share, and the programs |
| `emacs/ecl-mode` | the Emacs mode for `.ecl` |
| `python/` | an older, separate toolkit for circuits in Python |

[CLAUDE.md](../CLAUDE.md) describes the architecture in detail.

## Colours of code

`grammars/tree-sitter-ecl` is the Tree-sitter grammar of `.ecl`, for the application and for other editors. After a change
of `grammar.js` write its parser anew and test it, with the command `tree-sitter`:

```sh
cd grammars/tree-sitter-ecl
tree-sitter generate && tree-sitter test
```

`src/parser.c` is kept in the repository, so that building needs no more than a C compiler. A test in `crates/cw-code`
reads all examples and the guide to the language with it.

## On GitHub

`.github/workflows/check.yml` runs clippy and all tests on each push to `main` and
each pull request, with KiCad 10, ngspice and Poppler installed. It also checks the
`blinker` example on a machine without KiCad.

`audit.yml` looks each week, and when `Cargo.lock` changes, whether a crate that we use has a known hole.

## A release

1. Set `version` in `Cargo.toml` under `[workspace.package]`, run `cargo check` for the
   `Cargo.lock`, and commit.
2. Tag it and push the tag: `git tag v0.1.0 && git push origin v0.1.0`.

`.github/workflows/release.yml` then builds the AppImage, tries it on the `blinker`, and
makes the release. Started by hand it only builds. On your own computer
`sh assets/appimage/build.sh` does the same, with
[appimagetool](https://github.com/AppImage/appimagetool).

## The wiki

It is written from the guides in `docs/` by `docs/wiki.py`, which
`.github/workflows/wiki.yml` runs after each change to them. Change the guides, not the wiki. A
new guide needs a line in `PAGES` there.

## The web page

It is `site/index.html`. `.github/workflows/pages.yml` puts it on GitHub Pages with the
pictures and the video from `docs/`.

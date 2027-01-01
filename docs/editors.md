# `.ecl` in your own editor

`circuitwright-cli lsp` is a language server for circuit code. Any editor that speaks the
Language Server Protocol gets from it:

- completion of parts, nets, pins, ports, kinds and keywords;
- the parts and footprints of the libraries, in quotes: after `U1 = "`,
  `symbol "`, `footprint "` and `pkg="`. They are found by name and by what they
  do, `"dual opamp`, and the footprints that fit the part come first. Three
  letters without a quote, `U1 = ne5`, find them as well;
- the definition and all uses of a name, across files;
- renaming in every file of the project. A name that would change what the
  circuit means, for instance join two nets, is refused;
- what a name is: a part with its nets, a circuit with its ports, a library part
  with its pins, footprint and data sheet;
- errors and warnings as you type, those of the linter with the name of their rule;
- the outline of a file and its formatting.

The application's own editor has the same: `Ctrl+.` completes, `F12` (or
`Ctrl` and a click) goes to the definition, `Shift+F12` finds the uses, `F2`
renames and `Ctrl+Shift+I` formats. `Ctrl+E` opens a file of the project by some
letters of its name, and `Ctrl+Shift+E` lists the files that were open, the last
one first: `Enter` goes back to it.

C, C++, Rust, Verilog, VHDL, CMake and TOML have their colours too, and the same keys work in them when the language
server of that language is installed: see [other languages](#other-languages).

With `Settings` → `General` → `Editing` it has the modes and the keys of Vim or
of Helix. The line below the code shows the mode and what is typed of a command.

- Vim: motions with counts, `f` `t` `%` `{` `}` `*` and `/`; `d` `c` `y` `>` `<`
  `gc` `gu` `gU` with a motion or an object (`iw`, `i"`, `a(`, `ip`); `v` and `V`;
  `p` `r` `J` `~` `o` `u` `Ctrl+R` and `.`; `:s/a/b/g`, `:%s/a/b/g` and `:12`.
  There are no macros, marks, named registers or block selection.
- Helix: selections first, with `w` `e` `b` `x` `%` `f` `t` `v` `mi(` `ma"` and
  `g` with `g` `e` `h` `l` `s`; then `d` `c` `y` `p` `R` `r` `>` `<` `J` `u` `U`
  `.` and `Ctrl+C` for a comment. There is one cursor only.
- Files: `Space` `f` and `Space` `b` in Helix, `:e` and `:ls` in both.
- Both: `gd` for the definition, `gr` for the uses, `:w` `:wa` `:q` `:wq` and
  `:fmt`. What is yanked goes to the system's clipboard too; `Ctrl+V` pastes that.

A click on a part in the schematic, the PCB or the 3D view shows its place in the
code; a double click puts the cursor there to write.

The window's own keys, such as `Ctrl+B` to build and `Ctrl+W` to close an area,
come first. They can be changed under `Settings` → `Keys`.

## Other languages

For firmware and FPGA designs the application's editor asks the language servers that you may know from other
editors. They are programs of their own. `File` → `Set up tools…` → `Help with the code` installs those that your system
has packages of, and tells where to get the others:

| Language | Server | Note |
|---|---|---|
| C, C++ | [clangd](https://clangd.llvm.org/installation) | Build the firmware once: then it knows the headers of the SDK |
| Rust | [rust-analyzer](https://rust-analyzer.github.io/book/installation.html) | Runs build scripts of the project, so you are asked first |
| Verilog | [Verible](https://github.com/chipsalliance/verible/releases) | Has no completion of its own: the words of the file are offered |
| VHDL | [vhdl_ls](https://github.com/VHDL-LS/rust_hdl/releases) | Without a `vhdl_ls.toml` it gets all VHDL files of the project |

Errors are marked as you type, and are in the Problems view with a click to the line. A new name goes into all files,
unsaved; it is refused when the server has not read the whole project yet, or the name is of a library.

`Settings` → `Languages` has for each language the server, its arguments, the file types and a formatter: a command that
reads the code and writes it in order, such as `clang-format --assume-filename={file}`. `Add a language` takes any
server that speaks the protocol. In `settings.toml` this is:

```toml
[languages.zig]
server = "zls"
files = ["zig"]
comment = "//"

[languages.verilog]
args = ["--ruleset=default"]
```

A server is only ever started from these settings. A project cannot name one.

## Your editor

Put `circuitwright-cli` on your path first: `cargo xtask install`.

A project is the folder with a `main.ecl` nearest to the file.

### Emacs

Needs Emacs 29 or later.

```elisp
(add-to-list 'load-path "…/circuitwright/emacs/ecl-mode")
(require 'ecl-mode)
(add-hook 'ecl-mode-hook #'eglot-ensure)
```

`M-.` goes to a definition, `M-?` finds uses, `C-M-i` completes, and
`M-x eglot-rename` and `M-x eglot-format-buffer` do the rest.

### Neovim

Needs Neovim 0.11 or later.

```lua
vim.filetype.add({ extension = { ecl = "ecl" } })
vim.lsp.config("circuitwright", {
  cmd = { "circuitwright-cli", "lsp" },
  filetypes = { "ecl" },
  root_markers = { "main.ecl", ".git" },
})
vim.lsp.enable("circuitwright")
```

For colours there is a grammar for Tree-sitter, in `grammars/tree-sitter-ecl` of this repository. Build it once, and
Neovim finds it in its own folders:

```sh
cd circuitwright/grammars/tree-sitter-ecl
mkdir -p ~/.config/nvim/parser ~/.config/nvim/queries/ecl
tree-sitter build -o ~/.config/nvim/parser/ecl.so
cp queries/highlights.scm ~/.config/nvim/queries/ecl/
```

```lua
vim.api.nvim_create_autocmd("FileType", { pattern = "ecl", callback = function() vim.treesitter.start() end })
```

### Helix

In `languages.toml`:

```toml
[language-server.circuitwright]
command = "circuitwright-cli"
args = ["lsp"]

[[language]]
name = "ecl"
scope = "source.ecl"
file-types = ["ecl"]
comment-token = "#"
indent = { tab-width = 4, unit = "    " }
roots = ["main.ecl"]
language-servers = ["circuitwright"]

[[grammar]]
name = "ecl"
source = { path = "…/circuitwright/grammars/tree-sitter-ecl" }
```

Then `hx --grammar build` builds the grammar for the colours, whose rules go in
`~/.config/helix/runtime/queries/ecl/highlights.scm`: copy `queries/highlights.scm` of the grammar there.

## Formatting in scripts

`circuitwright-cli fmt main.ecl` lays files out by their blocks and leaves the spaces
within a line alone. `circuitwright-cli fmt --check main.ecl` changes nothing and fails
when a file is not laid out.

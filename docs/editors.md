# `.ecl` in your own editor

`elec lsp` is a language server for circuit code. Any editor that speaks the
Language Server Protocol gets from it:

- completion of parts, nets, pins, ports, kinds and keywords;
- the definition and all uses of a name, across files;
- renaming in every file of the project. A name that would change what the
  circuit means, for instance join two nets, is refused;
- what a name is: a part with its nets, a circuit with its ports;
- errors and warnings as you type;
- the outline of a file and its formatting.

The application's own editor has the same: `Ctrl+.` completes, `F12` (or
`Ctrl` and a click) goes to the definition, `Shift+F12` finds the uses, `F2`
renames and `Ctrl+Shift+I` formats.

Put `elec` on your path first: `cargo install --path crates/elec-cli`.

A project is the folder with a `main.ecl` nearest to the file.

## Emacs

Needs Emacs 29 or later.

```elisp
(add-to-list 'load-path "…/elecagent/emacs/ecl-mode")
(require 'ecl-mode)
(add-hook 'ecl-mode-hook #'eglot-ensure)
```

`M-.` goes to a definition, `M-?` finds uses, `C-M-i` completes, and
`M-x eglot-rename` and `M-x eglot-format-buffer` do the rest.

## Neovim

Needs Neovim 0.11 or later.

```lua
vim.filetype.add({ extension = { ecl = "ecl" } })
vim.lsp.config("elec", {
  cmd = { "elec", "lsp" },
  filetypes = { "ecl" },
  root_markers = { "main.ecl", ".git" },
})
vim.lsp.enable("elec")
```

## Helix

In `languages.toml`:

```toml
[language-server.elec]
command = "elec"
args = ["lsp"]

[[language]]
name = "ecl"
scope = "source.ecl"
file-types = ["ecl"]
comment-token = "#"
indent = { tab-width = 4, unit = "    " }
roots = ["main.ecl"]
language-servers = ["elec"]
```

## Formatting in scripts

`elec fmt main.ecl` lays files out by their blocks and leaves the spaces
within a line alone. `elec fmt --check main.ecl` changes nothing and fails
when a file is not laid out.

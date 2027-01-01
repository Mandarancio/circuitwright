# Circuitwright for AI assistants

An assistant such as Claude can write circuit code, check it, simulate it and
export it. There are two parts, and each works without the other:

- the **MCP server**, `circuitwright-cli mcp`, gives it the tools;
- the **skill**, [`skills/circuitwright`](../skills/circuitwright/SKILL.md), tells
  it how to work with them.

This is apart from the assistant in the application's own window.

## The server

Install the programs with `cargo xtask install`. Then, for Claude Code:

```sh
claude mcp add --scope user circuitwright -- circuitwright-cli mcp
```

Other programs that speak the Model Context Protocol take it as JSON. If they do
not find the program, give its whole path, from `which circuitwright-cli`:

```json
{
  "mcpServers": {
    "circuitwright": { "command": "circuitwright-cli", "args": ["mcp"] }
  }
}
```

| Tools | What they do |
|---|---|
| `language_guide`, `board_formats`, `stackups` | the language, the standard boards, and what boards are made of |
| `new_project`, `read_code`, `write_code`, `format_code` | the code |
| `check`, `test`, `simulate`, `nets`, `components` | what is right and wrong with it |
| `tools` | the other programs, such as ngspice and Verilator: which are there, and how to install the rest |
| `programs`, `add_program`, `remove_program` | [firmware and FPGA designs](firmware.md): which chips take one, and making the project mixed or electronics only |
| `fpga_timing` | whether an FPGA's design [is fast enough](firmware.md#is-it-fast-enough), by Yosys and nextpnr |
| `rules`, `rule_guide`, `propose_rule` | the linter's rules, and new ones to suggest |
| `models`, `model_guide`, `propose_model` | [models of chips](models.md) on I2C and SPI, and new ones to suggest |
| `read_datasheet`, `learn_rules` | what to suggest, from a PDF or a reference design |
| `build` | the files for KiCad and for the board maker |
| `import_kicad`, `export_kicad` | a project from KiCad, and one to go on with there |
| `search_parts`, `show_part` | the libraries on this computer |
| `search_online`, `import_part`, `fetch_part` | parts from elsewhere |

Each answers with the JSON of the [command](cli.md) that does the same.

- `write_code` writes only `.ecl` files, and only within the project's folder.
- `propose_model` suggests the [model of a chip](models.md), which only you can approve, too.
- `propose_rule` and `learn_rules` suggest [rules of the linter](rules.md) for the
  project. Each waits in `rules/proposed` and does nothing until you
  approve it: in the application's list of problems, which shows what it would
  warn of, or with `circuitwright-cli rule approve <name>`. The server has no tool
  to approve. An assistant that can also run commands or write files by itself
  could do it that way: its own permissions are what prevents that.
- `build` and `import_part` replace files of the same name. `export_kicad` leaves
  alone what was changed in KiCad, and `import_kicad` only makes a new folder. `check` keeps the
  board's tracks in the project's `.elec`. With `strict` it fails on connections without a
  track, and with `kicad` KiCad 10 checks the design as well.
- Only the last row goes to the network. `search_online` sends the words of the
  search; `fetch_part` works only after you have accepted EasyEDA's licence in
  the settings.
- The server runs as you and can read any project that you can. Let the
  assistant ask before it writes, if you want to see each change.

## The skill

For Claude Code, copy it to your own skills, or to `.claude/skills` in a project:

```sh
mkdir -p ~/.claude/skills
cp -r skills/circuitwright ~/.claude/skills/
```

It is a plain Markdown file, so other assistants can take it as instructions. It
works with the command line too, when there is no server.

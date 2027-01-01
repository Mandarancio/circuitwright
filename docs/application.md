# The window

## Views and workspaces

The window is divided into areas. Each shows a view, which you choose from the menu at the left of its
header.

| View | Shows |
|---|---|
| Code | the open file, with completion and errors |
| Schematic | the whole circuit, one file, or one circuit in use |
| PCB | the board, its layers and the connections without a track |
| 3D | the board with its parts; needs KiCad |
| Sim Results | the curves of the simulation |
| Thermal | the power and temperature of each part |
| Tests | which tests pass; a click leads to the code |
| Live | the [firmware](firmware.md) as it runs: buttons, lights, console and traces |
| Problems | errors, the linter, broken design rules and what KiCad finds |
| Parts | the catalogue: see [Parts and libraries](parts.md) |
| Assistant | a language model: see [below](#the-assistant) |
| Files | the files of the project |
| KiCad Sheet | an editor for the schematic of a KiCad project, only there if the project has one |

Change the areas with the mouse:

- Drag the border between two to resize them.
- Drag a header to the middle of another area to swap the two, or to its side to dock there.
- Drag a corner into the area to split it, or over its neighbour to join them.

**Design**, **Parts**, **Board**, **Simulate** and **Assist** are workspaces, each with areas of
its own. `+` makes a new one; the right mouse button on one renames, moves or deletes
it. The project remembers all this. **Layout > Save layout as my default** takes it for new projects.

A project with a [program](firmware.md) has two more: **Firmware**, to write and build it with the files, the code, the circuit and
the console in view, and **Live**, with the circuit and the board in use as it runs. **Live** beside Run, or `Shift+F5`, goes there.
One that you delete stays away.

A part that you pick in one view is lit in the others, which move to it. You can turn that off in the
settings, under **Follow**.

## Editing with the mouse

**Edit** in the header of the schematic and the PCB lets you change them. Every change is
written into the code, so there is nothing else to save. In a view, `Ctrl+Z` takes back the last
change made there, and `Ctrl+Shift+Z` makes it again.

| Key, PCB | Tool |
|---|---|
| `S` | pick and drag: parts, texts, names, corners of tracks and planes |
| `X` | lay a track |
| `D` | lay a pair of tracks |
| `V` | put a via; while laying a track, go through the board |
| `P` | fill a region with a net |
| `K` | keep a region free of copper |
| `T` | write on the silkscreen |
| `R`, `F` | turn the part, or put it on the other side |

| Key, schematic | Tool |
|---|---|
| `S` | pick and drag |
| `W` | connect two pins, or a pin and a net |
| `T` | name the net of a pin, or draw it with tags |
| `D` | take a pin off its net |
| `R`, `M` | turn or mirror the part |

`Enter` ends what you draw, `Backspace` takes back its last corner, `Escape` gives it up, and
`Delete` removes what is picked.

## Keys

These are the usual ones. Change them in **File > Settings…**, under **Keys**.

| Key | Does |
|---|---|
| `Ctrl+K` | find any command by its name |
| `F5` | run the simulation and the tests |
| `Shift+F5` | run the firmware live, or stop it |
| `Ctrl+F5` | build the firmware and run it live |
| `Ctrl+Shift+B` | build the firmware |
| `Ctrl+O`, `Ctrl+N` | open or create a project; make a new file |
| `Ctrl+E`, `Ctrl+Shift+E` | open a file of the project; switch to a recent one |
| `Ctrl+S`, `Ctrl+Shift+S` | save; save all |
| `Ctrl+B` | write the KiCad files, the netlist and the parts list |
| `Ctrl+.` | complete the word |
| `F12`, `Shift+F12` | go to the definition; find all uses |
| `F2` | rename, in all files |
| `Ctrl+Shift+I` | format the code |
| `Ctrl+P`, `Ctrl+I` | show the parts; show the assistant |
| `Ctrl+Shift+F` | show everything in the view |
| `Ctrl+\`, `Ctrl+Shift+\` | split the area to the right; down |
| `Ctrl+Space`, `Ctrl+W` | maximize the area or restore it; close it |
| `Ctrl+PageDown`, `Ctrl+PageUp` | next and previous workspace |
| `Ctrl+,` | settings |

The code editor can have the keys of Vim or Helix: **Settings > General > Editing**. To use your own editor
instead, see [Other editors](editors.md).

## The assistant

It is optional, and off until you choose a model in its view:

- **Ollama** runs a model on your own computer. **File > Set up tools… > Assistant** installs [Ollama](https://ollama.com). **Find
  models** then lists what it has, with buttons that fetch one by what your computer has room for, and **Try it** asks it a small question.
- **OpenAI-compatible** is any other server that speaks that protocol, such as LM Studio, llama.cpp or a
  service on the internet. With one that is not on your computer, your code and questions are sent there; the view
  names the host.

It explains the circuit, looks for mistakes and proposes changes. You see each change as a
comparison, and nothing in your code changes until you accept it. It can search the web and fetch data
sheets only if you allow that.

To let another assistant, such as Claude Code, work on your project, see
[AI assistants](assistants.md).

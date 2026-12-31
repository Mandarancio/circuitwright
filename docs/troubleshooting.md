# Problems and answers

## "install KiCad 10 first"

The design uses parts or footprints of KiCad's libraries, and they are not there. [Install KiCad 10](installation.md#the-other-programs)
with its libraries. An older KiCad does not do.

## The 3D view stays empty

It needs `kicad-cli`, which comes with KiCad 10. Try `kicad-cli version` in a terminal. Parts without a model of their own are shown with that
of a similar package, or not at all.

## The views do not follow the code

While the code has an error, they show the last version without one. The error is in **Problems**.

## Two nets became one

The same name is the same net everywhere in its circuit. Look for a name that you used twice, and for a chain that
goes through a part you did not mean.

## A connection finds no way

Give the parts more room, use thinner tracks, or more layers. See [Designing a board](boards.md#let-the-autorouter-work). Until then it is a warning; with
`--strict`, or **Strict check** in the settings, an error.

## A design rule says that something is too near

Move the part or the track. If your maker allows less, say so in `rules`, or with an `area` for one place.

## The simulation leaves out a part

It has no model. See [Models](simulation.md#models).

## A warning is wrong for my circuit

Put the rule's name on the line: `# allow: decoupling  the module has its own`. For a whole project, see
[Rules of the linter](rules.md#a-built-in-rule-for-this-project-only).

## KiCad finds many silkscreen warnings

They are about the print on the board, not its function. Move the names in **Edit**, or set `silk_overlap = "ignore"` in
[`kicad.toml`](cli.md#kicads-checks).

## The window has lost an area, or looks odd

**Layout > Reset layout to factory default**.

## The AppImage does not start

See [Installation](installation.md#the-appimage). Start it from a terminal to see what it says.

## Is it safe for a real product?

It is version 0.1, without any warranty. Check a design in KiCad and with your own eyes before you have it made.

If your problem is not here, [open an issue](https://github.com/Mandarancio/circuitwright/issues) with the version, what you did, and a
small `.ecl` file that shows it.

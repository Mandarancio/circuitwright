#!/usr/bin/env python3
"""Writes the pages of the GitHub wiki from the guides in this folder.

    python3 docs/wiki.py <folder of the wiki>

The guides are the source: `.github/workflows/wiki.yml` runs this after each
change to them, so a change made in the wiki itself does not stay.
"""

import re
import sys
from pathlib import Path

REPO = "https://github.com/Mandarancio/circuitwright"
RAW = "https://raw.githubusercontent.com/Mandarancio/circuitwright/main"
DOCS = Path(__file__).resolve().parent

# The guides in the order of the sidebar: file, page, what it is for.
PAGES = {
    "Begin": [
        ("installation.md", "Installation", "the AppImage, from source, and the programs it works with"),
        ("getting-started.md", "Your first board", "from the first line to the Gerbers"),
        ("tutorial-firmware.md", "Tutorial: firmware", "a button and a lamp on a Raspberry Pi Pico, tested"),
        ("tutorial-fpga.md", "Tutorial: an FPGA design", "the same by an iCE40 and a little Verilog"),
        ("examples.md", "Examples", "seven projects to open and take apart"),
        ("features.md", "Features", "all it does, in short"),
    ],
    "Design": [
        ("application.md", "The window", "views, workspaces, editing with the mouse, keys"),
        ("boards.md", "Designing a board", "tracks, planes, areas, pairs, isolation"),
        ("simulation.md", "Simulation and tests", "ngspice, models, tests and heat"),
        ("firmware.md", "Firmware on the board", "programs and FPGA designs that run on the circuit"),
        ("parts.md", "Parts and libraries", "find a part, import one, make one"),
        ("kicad.md", "Working with KiCad", "import, export, checks and rules"),
        ("troubleshooting.md", "Problems and answers", "when something does not work"),
    ],
    "Reference": [
        ("language.md", "The ecl language", "all of the language"),
        ("cli.md", "The command line", "each command, and checks in CI"),
        ("rules.md", "Rules of the linter", "the built-in ones, and your own"),
        ("models.md", "Models of chips", "sensors that answer firmware on I2C and SPI"),
        ("editors.md", "Other editors", "Emacs, Neovim and Helix"),
        ("assistants.md", "AI assistants", "the MCP server and the skill"),
        ("development.md", "Development", "build, test and release Circuitwright"),
    ],
}
NAMES = {file: name.replace(" ", "-") for group in PAGES.values() for file, name, _ in group}


def link(match):
    target = match.group(1)
    if re.match(r"[a-z]+:|#", target):
        return match.group(0)
    path, _, anchor = target.partition("#")
    if path in NAMES:
        return f"]({REPO}/wiki/{NAMES[path]}{'#' + anchor if anchor else ''})"
    if path.startswith("images/"):
        return f"]({RAW}/docs/{path})"
    full = (DOCS / path).resolve()
    if not full.exists():
        sys.exit(f"docs: there is no {target}")
    kind = "tree" if full.is_dir() else "blob"
    return f"]({REPO}/{kind}/main/{full.relative_to(DOCS.parent)})"


def page(file):
    text = (DOCS / file).read_text()
    # The wiki shows the name of the page above it.
    text = re.sub(r"\A# .*\n+", "", text)
    parts = re.split(r"(^```.*?^```$)", text, flags=re.S | re.M)
    parts[::2] = [re.sub(r"\]\(([^)\s]+)\)", link, part) for part in parts[::2]]
    return "".join(parts)


def main():
    out = Path(sys.argv[1])
    left = {path.name for path in DOCS.glob("*.md")} - set(NAMES)
    if left:
        sys.exit(f"docs/wiki.py does not know of {', '.join(sorted(left))}")
    for file, name in NAMES.items():
        source = f"\n\n---\n[Improve this page]({REPO}/edit/main/docs/{file}): it is written from `docs/{file}`.\n"
        (out / f"{name}.md").write_text(page(file).rstrip() + source)
    home = [
        "Circuitwright is a free desktop application for Linux. You write a circuit as code, and see its "
        "schematic, board and simulation as you type. It reads and writes KiCad 10 projects.\n",
        f"![A project with its code, schematic, board and 3D view]({RAW}/docs/images/start.png)\n",
        f"New here? [Install it]({REPO}/wiki/Installation), then make "
        f"[your first board]({REPO}/wiki/Your-first-board).\n",
    ]
    side = [f"**[Home]({REPO}/wiki)**\n"]
    for group, pages in PAGES.items():
        home.append(f"## {group}\n")
        side.append(f"**{group}**\n")
        for file, name, what in pages:
            home.append(f"- [{name}]({REPO}/wiki/{NAMES[file]}): {what}")
            side.append(f"- [{name}]({REPO}/wiki/{NAMES[file]})")
        home.append("")
        side.append("")
    (out / "Home.md").write_text("\n".join(home))
    (out / "_Sidebar.md").write_text("\n".join(side))
    (out / "_Footer.md").write_text(
        f"[Web page](https://mandarancio.github.io/circuitwright/) · [Download]({REPO}/releases/latest) · "
        f"[Report a problem]({REPO}/issues)\n"
    )


main()

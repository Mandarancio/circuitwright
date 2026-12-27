"""KiCad 10 s-expression writer: .kicad_sch generation.

Mirrors the structure kicad-cli/kicad 10 expect (fixture:
crates/cw-kicad/fixtures/kicad-10/divider.kicad_sch, version 20260306).
Pure stdlib; output is plain text so it is diffable and version-controllable.
"""
from __future__ import annotations

import uuid
from dataclasses import dataclass
from typing import Any

from circuitwright.core import Circuit, Part, Port, Net, Connection

KICAD10_VERSION = 20260306

# grid placement: column x, row y, in KiCad grid units (50 mil = 1.27mm)
_COL_STEP = 15.24  # 30 grid units
_ROW_STEP = 12.7   # 25 grid units
_ORIGIN = (25.4, 25.4)


# --------------------------------------------------------------------------
# sexpr primitives
# --------------------------------------------------------------------------

def _esc(s: str) -> str:
    return s.replace("\\", "\\\\").replace('"', '\\"')


def sym(name: str) -> str:
    return name


def sexpr(head: str, *args: Any, indent: int = 0) -> str:
    """Render one s-expression; nested sexprs as strings are emitted verbatim."""
    pad = "\t" * indent
    parts = [head]
    for a in args:
        if isinstance(a, str):
            if a.startswith("(") or a.startswith("["):
                parts.append(a)  # pre-rendered sub-expression
            else:
                parts.append(f'"{_esc(a)}"')
        elif isinstance(a, (int, float)) and not isinstance(a, bool):
            parts.append(f"{a:g}" if isinstance(a, float) else str(a))
        elif isinstance(a, (list, tuple)):
            parts.append(_render_list(a))
        elif a is None:
            continue
        else:
            parts.append(str(a))
    return pad + "(" + " ".join(parts) + ")"


def _render_list(items: tuple) -> str:
    out = ["("]
    first = True
    for a in items:
        if isinstance(a, str):
            s = a
        elif a is None:
            continue
        else:
            s = str(a)
        if not first:
            out.append(" ")
        first = False
        out.append(s)
    out.append(")")
    return "".join(out)


def uuid4() -> str:
    return str(uuid.uuid4())


def _props_block(pairs: list[tuple[str, str]], at: tuple[float, float, float],
                 hide: bool = False) -> str:
    lines = []
    for name, value in pairs:
        hide_str = "\n\t\t\t(hide yes)" if hide else ""
        lines.append(
            f'(property "{name}" "{_esc(value)}"\n'
            f'\t\t(at {at[0]:g} {at[1]:g} {at[2]:g})'
            f"{hide_str}\n"
            f"\t\t(effects\n\t\t\t(font\n\t\t\t\t(size 1.27 1.27)\n\t\t\t)\n\t\t)\n"
            f"\t)"
        )
    return "\n".join(lines)


# --------------------------------------------------------------------------
# Library symbol definitions (emitted inline in lib_symbols)
# --------------------------------------------------------------------------

_TWO_PIN_RECT = {
    "resistor": "R", "capacitor": "C", "inductor": "L",
}


def _two_pin_lib_symbol(lib_name: str, desc: str, pin1_name: str,
                        pin2_name: str) -> str:
    """A vertical two-terminal part: pin1 top, pin2 bottom."""
    return f"""(symbol "{lib_name}"
\t\t\t(pin_numbers
\t\t\t\t(hide yes)
\t\t\t)
\t\t\t(pin_names
\t\t\t\t(offset 0)
\t\t\t)
\t\t\t(exclude_from_sim no)
\t\t\t(in_bom yes)
\t\t\t(on_board yes)
\t\t\t(property "Reference" "{_esc(lib_name.split(":")[-1])}"
\t\t\t\t(at 2.032 0 90)
\t\t\t\t(effects (font (size 1.27 1.27)))
\t\t\t)
\t\t\t(property "Value" "{_esc(lib_name.split(":")[-1])}"
\t\t\t\t(at 0 0 90)
\t\t\t\t(effects (font (size 1.27 1.27)))
\t\t\t)
\t\t\t(property "Description" "{_esc(desc)}"
\t\t\t\t(at 0 0 0)
\t\t\t\t(hide yes)
\t\t\t\t(effects (font (size 1.27 1.27)))
\t\t\t)
\t\t\t(symbol "{_esc(lib_name.split(":")[-1])}_0_1"
\t\t\t\t(rectangle
\t\t\t\t\t(start -1.016 -2.54)
\t\t\t\t\t(end 1.016 2.54)
\t\t\t\t\t(stroke (width 0.254) (type default))
\t\t\t\t\t(fill (type none))
\t\t\t\t)
\t\t\t)
\t\t\t(symbol "{_esc(lib_name.split(":")[-1])}_1_1"
\t\t\t\t(pin passive line
\t\t\t\t\t(at 0 3.81 270)
\t\t\t\t\t(length 1.27)
\t\t\t\t\t(name "{_esc(pin1_name)}" (effects (font (size 1.27 1.27))))
\t\t\t\t\t(number "1" (effects (font (size 1.27 1.27))))
\t\t\t\t)
\t\t\t\t(pin passive line
\t\t\t\t\t(at 0 -3.81 90)
\t\t\t\t\t(length 1.27)
\t\t\t\t\t(name "{_esc(pin2_name)}" (effects (font (size 1.27 1.27))))
\t\t\t\t\t(number "2" (effects (font (size 1.27 1.27))))
\t\t\t\t)
\t\t\t)
\t\t\t(embedded_fonts no)
\t\t)"""


def _generic_lib_symbol(lib_name: str, desc: str, pin_names: list[tuple[str, str]]) -> str:
    """Generic n-pin symbol: pins spread vertically on the left side."""
    short = lib_name.split(":")[-1]
    n = len(pin_names)
    step = 7.62
    pins_lines = []
    for i, (pname, num) in enumerate(pin_names):
        y = (n - 1) * step / 2 - i * step
        pins_lines.append(
            f'\t\t\t\t(pin passive line\n'
            f'\t\t\t\t\t(at -5.08 {y:.4g} 0)\n'
            f'\t\t\t\t\t(length 5.08)\n'
            f'\t\t\t\t\t(name "{_esc(pname)}" (effects (font (size 1.27 1.27))))\n'
            f'\t\t\t\t\t(number "{_esc(num)}" (effects (font (size 1.27 1.27))))\n'
            f'\t\t\t\t)'
        )
    body_rect = (
        f'\t\t\t\t(rectangle\n'
        f'\t\t\t\t\t(start {-n*step/2 - 2.54:.4g} {-2.54:.4g})\n'
        f'\t\t\t\t\t(end {n*step/2 + 2.54:.4g} {2.54:.4g})\n'
        f'\t\t\t\t\t(stroke (width 0.254) (type default))\n'
        f'\t\t\t\t\t(fill (type none))\n'
        f'\t\t\t\t)'
    )
    return f"""(symbol "{lib_name}"
\t\t\t(pin_numbers
\t\t\t\t(hide yes)
\t\t\t)
\t\t\t(pin_names
\t\t\t\t(offset 0)
\t\t\t)
\t\t\t(exclude_from_sim no)
\t\t\t(in_bom yes)
\t\t\t(on_board yes)
\t\t\t(property "Reference" "{_esc(short)}"
\t\t\t\t(at 2.032 0 90)
\t\t\t\t(effects (font (size 1.27 1.27)))
\t\t\t)
\t\t\t(property "Value" "{_esc(short)}"
\t\t\t\t(at 0 0 90)
\t\t\t\t(effects (font (size 1.27 1.27)))
\t\t\t)
\t\t\t(property "Description" "{_esc(desc)}"
\t\t\t\t(at 0 0 0)
\t\t\t\t(hide yes)
\t\t\t\t(effects (font (size 1.27 1.27)))
\t\t\t)
\t\t\t(symbol "{_esc(short)}_0_1"
{body_rect}
\t\t\t)
\t\t\t(symbol "{_esc(short)}_1_1"
{chr(10).join(pins_lines)}
\t\t\t)
\t\t\t(embedded_fonts no)
\t\t)"""


# --------------------------------------------------------------------------
# Schematic writer
# --------------------------------------------------------------------------

def _lib_symbol_for(part: Part) -> tuple[str, str]:
    """Return (lib_id, desc) for a part kind."""
    kind = part.kind
    if kind in _TWO_PIN_RECT:
        return f"Device:{kind.title()}", {"resistor": "Resistor",
                                          "capacitor": "Capacitor",
                                          "inductor": "Inductor"}[kind]
    if kind == "led":
        return "Device:LED", "LED"
    if kind == "diode":
        return "Device:D", "Diode"
    if kind == "transistor":
        return "Device:Q_NPN_BCE", "NPN transistor"
    return f"circuitwright:{kind.title()}", kind.title()


def _pin_names_for(part: Part, lib_id: str) -> list[tuple[str, str]]:
    """Pin name/number pairs for a part; two-pin parts are implicit."""
    if lib_id.startswith("Device:R") or lib_id.startswith("Device:C") \
            or lib_id.startswith("Device:L"):
        return [("1", "1"), ("2", "2")]
    if lib_id == "Device:LED":
        return [("K", "1"), ("A", "2")]
    if lib_id == "Device:D":
        return [("K", "1"), ("A", "2")]
    # generic: use declared ports in order
    return [(name, str(i + 1)) for i, name in enumerate(part.ports)]


def write_schematic(circuit: Circuit, path: str, paper: str = "A4",
                    title: str | None = None) -> str:
    """Write `circuit` to `path` as a KiCad 10 .kicad_sch. Returns the path."""
    doc_uuid = uuid4()
    title = title or circuit.name

    lib_defs: dict[str, str] = {}
    placed: list[str] = []
    wire_lines: list[str] = []

    # auto-layout: parts placed on a grid, column-major
    for idx, part in enumerate(circuit.parts):
        col = idx % 8
        row = idx // 8
        x = _ORIGIN[0] + col * _COL_STEP
        y = _ORIGIN[1] + row * _ROW_STEP
        lib_id, desc = _lib_symbol_for(part)
        lib_defs.setdefault(lib_id, _render_lib(lib_id, desc, part))
        placed.append(_render_placed_symbol(part, lib_id, x, y, doc_uuid))

    lib_section = "\n".join(f"\t\t{d}" for d in lib_defs.values())
    body = "\n".join(placed)

    content = f"""(kicad_sch
\t(version {KICAD10_VERSION})
\t(generator "circuitwright")
\t(generator_version "10.0")
\t(uuid "{doc_uuid}")
\t(paper "{paper}")
\t(title_block
\t\t(title "{_esc(title)}")
\t\t(date "2026-12-12")
\t\t(rev "A")
\t)
\t(lib_symbols
{lib_section}
\t)
{body}
)
"""
    with open(path, "w") as f:
        f.write(content)
    return path


def _render_lib(lib_id: str, desc: str, part: Part) -> str:
    if lib_id.startswith("Device:"):
        if lib_id in ("Device:R", "Device:Capacitor", "Device:Inductor"):
            p1, p2 = ("1", "1"), ("2", "2")
            return _two_pin_lib_symbol(lib_id, desc, "1", "2")
        if lib_id == "Device:LED":
            return _two_pin_lib_symbol(lib_id, desc, "K", "A")
        if lib_id == "Device:D":
            return _two_pin_lib_symbol(lib_id, desc, "K", "A")
        if lib_id == "Device:Q_NPN_BCE":
            return _generic_lib_symbol(lib_id, desc,
                                       [("B", "1"), ("E", "2"), ("C", "3")])
        return _generic_lib_symbol(lib_id, desc,
                                   [(p, str(i + 1)) for i, p in enumerate(part.ports)])
    return _generic_lib_symbol(lib_id, desc,
                               [(p, str(i + 1)) for i, p in enumerate(part.ports)])


def _render_placed_symbol(part: Part, lib_id: str, x: float, y: float,
                          doc_uuid: str) -> str:
    sym_uuid = uuid4()
    value = part.params.get("value") or part.params.get(part.kind) or part.designator
    props = [
        ("Reference", part.designator),
        ("Value", str(value)),
        ("Footprint", part.package),
        ("Datasheet", ""),
        ("Description", part.kind),
    ]
    prop_lines = []
    for name, val in props:
        hide = "\n\t\t\t(hide yes)" if name in ("Footprint", "Datasheet", "Description") else ""
        prop_lines.append(
            f'\t\t(property "{name}" "{_esc(str(val))}"\n'
            f'\t\t\t(at {x + 2.032:g} {y + (1.27 if name == "Reference" else -1.27):g} 0)'
            f"{hide}\n"
            f'\t\t\t(effects (font (size 1.27 1.27)))\n'
            f'\t\t)'
        )
    pins = _pin_names_for(part, lib_id)
    pin_lines = []
    pin_uuids = []
    for pname, num in pins:
        pu = uuid4()
        pin_uuids.append(pu)
        pin_lines.append(f'\t\t(pin "{_esc(pname)}"\n\t\t\t(uuid "{pu}")\n\t\t)')
    return f"""(symbol
\t\t(lib_id "{lib_id}")
\t\t(at {x:g} {y:g} 0)
\t\t(unit 1)
\t\t(body_style 1)
\t\t(exclude_from_sim no)
\t\t(in_bom yes)
\t\t(on_board yes)
\t\t(in_pos_files yes)
\t\t(dnp no)
\t\t(uuid "{sym_uuid}")
{chr(10).join(prop_lines)}
{chr(10).join(pin_lines)}
\t\t(instances
\t\t\t(project ""
\t\t\t\t(path "/{doc_uuid}"
\t\t\t\t\t(reference "{_esc(part.designator)}")
\t\t\t\t\t(unit 1)
\t\t\t\t)
\t\t\t)
\t\t)
\t)"""


def write_bom(circuit: Circuit, path: str) -> str:
    """CSV BOM export."""
    import csv
    rows = circuit.bom()
    fields = ["designator", "kind", "mpn", "lcsc_id", "package"]
    extra = sorted({k for r in rows for k in r} - set(fields))
    with open(path, "w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fields + extra, extrasaction="ignore")
        w.writeheader()
        for r in rows:
            w.writerow(r)
    return path
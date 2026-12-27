"""circuitwright CLI: build / sim / bom / render / view / part / thermal / parts.

Usage:
    circuitwright build <circuit.py>      -> out/<name>.kicad_sch + bom.csv
    circuitwright sim <circuit.py>        -> SPICE netlist + ngspice result
    circuitwright bom <circuit.py>        -> CSV BOM to stdout
    circuitwright render <circuit.py>     -> kicad-cli SVG render
    circuitwright view <circuit.py>       -> interactive schematic viewer (circuitwright)
    circuitwright thermal <circuit.py>    -> steady-state junction temps
    circuitwright part <query>            -> search local + jlcparts (+ LCSC)
    circuitwright parts import-jlcparts   -> download jlcparts SQLite dataset
    circuitwright parts import-local <dir>-> index a local parts/ tree
    circuitwright parts search <query>    -> JSON part search
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import os
import sys

from circuitwright import kicad, parts, sim
from circuitwright.core import Circuit


def _load_circuit(path: str) -> Circuit:
    """Load a circuit module: any module defining `circuit = Circuit(...)`
    or a function `main()` returning one, or a module-level Circuit instance
    is also accepted as the attribute `circuit`."""
    spec = importlib.util.spec_from_file_location("circuitwright_circuit", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    c = getattr(mod, "circuit", None)
    if isinstance(c, Circuit):
        return c
    if callable(getattr(mod, "main", None)):
        result = mod.main()
        if isinstance(result, Circuit):
            return result
    raise SystemExit(f"{path}: no `circuit` attribute or `main()` returning Circuit")


def _out_dir(path: str) -> str:
    d = os.path.join(os.path.dirname(os.path.abspath(path)) or ".", "out")
    os.makedirs(d, exist_ok=True)
    return d


def cmd_build(args: argparse.Namespace) -> int:
    c = _load_circuit(args.circuit)
    out = _out_dir(args.circuit)
    sch = os.path.join(out, f"{c.name}.kicad_sch")
    bom = os.path.join(out, f"{c.name}.csv")
    kicad.write_schematic(c, sch)
    kicad.write_bom(c, bom)
    print(json.dumps({"ok": True, "schematic": sch, "bom": bom,
                      "parts": len(c.parts), "nets": sorted(c.netlist())}))
    return 0


def cmd_view(args: argparse.Namespace) -> int:
    """Create a KiCad project from the circuit and open it in circuitwright."""
    c = _load_circuit(args.circuit)
    import subprocess
    import tempfile
    import uuid

    # Create a project directory alongside the circuit file
    circuit_dir = os.path.dirname(os.path.abspath(args.circuit)) or "."
    project_name = c.name
    project_dir = os.path.join(circuit_dir, f"{project_name}.kicad_project")
    os.makedirs(project_dir, exist_ok=True)
    elec_dir = os.path.join(project_dir, ".elec")
    os.makedirs(elec_dir, exist_ok=True)

    # Write .kicad_pro
    kicad_pro = os.path.join(project_dir, f"{project_name}.kicad_pro")
    sheet_uuid = str(uuid.uuid4())
    pro_content = json.dumps({
        "board": {},
        "libraries": {},
        "meta": {
            "filename": f"{project_name}.kicad_pro",
            "version": 3
        },
        "sheets": [[sheet_uuid, "Root"]],
        "text_variables": {}
    }, indent=2)
    with open(kicad_pro, "w") as f:
        f.write(pro_content)

    # Write .elec/project.toml
    sch_path = os.path.join(project_dir, f"{project_name}.kicad_sch")
    kicad.write_schematic(c, sch_path)
    sidecar = os.path.join(elec_dir, "project.toml")
    with open(sidecar, "w") as f:
        f.write(f'root_schematic = "{sch_path}"\n')
        f.write("boards = []\n")

    # Find circuitwright binary
    circuitwright_program = _find_circuitwright_program()
    if not circuitwright_program:
        print(json.dumps({"ok": False, "error": "circuitwright binary not found. "
                      "Build with: cargo build -p cw-app --release"}))
        return 1

    # Launch it
    try:
        proc = subprocess.Popen([circuitwright_program, project_dir])
        print(json.dumps({"ok": True, "project": project_dir,
                          "pid": proc.pid}))
        return 0
    except Exception as e:
        print(json.dumps({"ok": False, "error": str(e)}))
        return 1


def _find_circuitwright_program() -> str | None:
    """Find the circuitwright binary in common locations."""
    import shutil

    # Try PATH first
    path = shutil.which("circuitwright")
    if path:
        return path

    # Try cargo target directory (cli.py is in python/circuitwright/, so go up 3)
    repo_root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    home = os.path.expanduser("~")
    candidates = [
        os.path.join(repo_root, "target", "debug", "circuitwright"),
        os.path.join(repo_root, "target", "release", "circuitwright"),
        os.path.join(home, ".local/share/cargo/target/debug/circuitwright"),
        os.path.join(home, ".local/share/cargo/target/release/circuitwright"),
        # Handle literal ~ in path (cargo config quirk)
        os.path.join(home, "~/.local/share/cargo/target/debug/circuitwright"),
        os.path.join(home, "~/.local/share/cargo/target/release/circuitwright"),
    ]
    for candidate in candidates:
        if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
            return candidate

    return None


def cmd_sim(args: argparse.Namespace) -> int:
    c = _load_circuit(args.circuit)
    out = _out_dir(args.circuit)
    netlist = sim.circuit_to_spice(c)
    cir = os.path.join(out, f"{c.name}.cir")
    with open(cir, "w") as f:
        f.write(netlist)
    result = sim.run_ngspice(netlist, out, analysis=args.analysis,
                             executable=args.ngspice)
    print(json.dumps({
        "ok": result.ok, "netlist": cir,
        "raw": result.raw_path, "error": result.error,
        "stdout_tail": result.stdout[-2000:],
        "stderr_tail": result.stderr[-2000:],
    }, indent=2))
    return 0 if result.ok else 1


def cmd_bom(args: argparse.Namespace) -> int:
    c = _load_circuit(args.circuit)
    import csv
    import io
    buf = io.StringIO()
    rows = c.bom()
    if rows:
        fields = list(rows[0].keys())
        w = csv.DictWriter(buf, fieldnames=fields, extrasaction="ignore")
        w.writeheader()
        w.writerows(rows)
    print(buf.getvalue())
    return 0


def cmd_render(args: argparse.Namespace) -> int:
    c = _load_circuit(args.circuit)
    out = _out_dir(args.circuit)
    sch = os.path.join(out, f"{c.name}.kicad_sch")
    kicad.write_schematic(c, sch)
    import subprocess
    proc = subprocess.run(
        ["kicad-cli", "sch", "export", "svg", "--output", out, sch],
        capture_output=True, text=True, timeout=120)
    svg = os.path.join(out, f"{c.name}.svg")
    print(json.dumps({"ok": proc.returncode == 0, "svg": svg if os.path.exists(svg) else None,
                      "stderr": proc.stderr[-1000:]}))
    return 0 if proc.returncode == 0 else 1


def cmd_part(args: argparse.Namespace) -> int:
    """Search local library + jlcparts (+ optional LCSC live)."""
    results = parts.search(args.query, root=args.root, live=args.live)
    print(json.dumps(
        {k: [p.to_dict() for p in v] for k, v in results.items()},
        indent=2, default=str))
    return 0


def cmd_parts_import_jlcparts(args: argparse.Namespace) -> int:
    """Download the jlcparts SQLite dataset."""
    dest = parts.import_jlcparts(dest=args.dest, url=args.url)
    print(json.dumps({"ok": True, "db": dest}))
    return 0


def cmd_parts_import_local(args: argparse.Namespace) -> int:
    """Index a local parts/ tree and report what was found."""
    found = parts.scan_local_library(args.directory)
    print(json.dumps({"ok": True, "count": len(found),
                      "parts": [p.to_dict() for p in found]},
                     indent=2, default=str))
    return 0


def cmd_parts_search(args: argparse.Namespace) -> int:
    """JSON part search across local + jlcparts (+ LCSC live)."""
    results = parts.search(args.query, root=args.root, live=args.live)
    print(json.dumps(
        {k: [p.to_dict() for p in v] for k, v in results.items()},
        indent=2, default=str))
    return 0


def cmd_thermal(args: argparse.Namespace) -> int:
    c = _load_circuit(args.circuit)
    results = []
    for part in c.parts:
        p = float(part.params.get("power", 0.0) or 0.0)
        rth = float(part.params.get("r_th_ja", 60.0))
        t = sim.thermal_estimate(p, rth, args.ambient)
        t.part = part.designator
        results.append({"designator": t.part, "power_w": t.power_w,
                        "r_th_ja": t.r_th_ja, "t_junction_c": t.t_junction_c})
    print(json.dumps(results, indent=2))
    return 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="circuitwright",
                                description="Open-source circuit-as-code toolkit")
    sub = p.add_subparsers(dest="cmd", required=True)

    b = sub.add_parser("build", help="write .kicad_sch + BOM")
    b.add_argument("circuit")
    b.set_defaults(func=cmd_build)

    s = sub.add_parser("sim", help="SPICE + ngspice run")
    s.add_argument("circuit")
    s.add_argument("--analysis", default="op")
    s.add_argument("--ngspice", default="ngspice")
    s.set_defaults(func=cmd_sim)

    bo = sub.add_parser("bom", help="CSV BOM to stdout")
    bo.add_argument("circuit")
    bo.set_defaults(func=cmd_bom)

    r = sub.add_parser("render", help="kicad-cli SVG render")
    r.add_argument("circuit")
    r.set_defaults(func=cmd_render)

    v = sub.add_parser("view", help="interactive schematic viewer (circuitwright)")
    v.add_argument("circuit")
    v.set_defaults(func=cmd_view)

    pa = sub.add_parser("part", help="search parts (local + jlcparts + LCSC)")
    pa.add_argument("query")
    pa.add_argument("--root", default=".", help="project root with parts/")
    pa.add_argument("--live", action="store_true", help="include LCSC live search")
    pa.set_defaults(func=cmd_part)

    pg = sub.add_parser("parts", help="parts sourcing management")
    psub = pg.add_subparsers(dest="parts_cmd", required=True)
    pij = psub.add_parser("import-jlcparts", help="download jlcparts SQLite")
    pij.add_argument("--dest", default=None)
    pij.add_argument("--url", default=None)
    pij.set_defaults(func=cmd_parts_import_jlcparts)
    pil = psub.add_parser("import-local", help="index a local parts/ tree")
    pil.add_argument("directory")
    pil.set_defaults(func=cmd_parts_import_local)
    ps = psub.add_parser("search", help="JSON part search")
    ps.add_argument("query")
    ps.add_argument("--root", default=".")
    ps.add_argument("--live", action="store_true")
    ps.set_defaults(func=cmd_parts_search)

    t = sub.add_parser("thermal", help="steady-state junction temps")
    t.add_argument("circuit")
    t.add_argument("--ambient", type=float, default=25.0)
    t.set_defaults(func=cmd_thermal)

    args = p.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
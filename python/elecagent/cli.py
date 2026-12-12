"""elecagent CLI: build / sim / bom / render / part / thermal / parts.

Usage:
    elecagent build <circuit.py>      -> out/<name>.kicad_sch + bom.csv
    elecagent sim <circuit.py>        -> SPICE netlist + ngspice result
    elecagent bom <circuit.py>        -> CSV BOM to stdout
    elecagent render <circuit.py>     -> kicad-cli SVG render
    elecagent thermal <circuit.py>    -> steady-state junction temps
    elecagent part <query>            -> search local + jlcparts (+ LCSC)
    elecagent parts import-jlcparts   -> download jlcparts SQLite dataset
    elecagent parts import-local <dir>-> index a local parts/ tree
    elecagent parts search <query>    -> JSON part search
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import os
import sys

from elecagent import kicad, parts, sim
from elecagent.core import Circuit


def _load_circuit(path: str) -> Circuit:
    """Load a circuit module: any module defining `circuit = Circuit(...)`
    or a function `main()` returning one, or a module-level Circuit instance
    is also accepted as the attribute `circuit`."""
    spec = importlib.util.spec_from_file_location("elecagent_circuit", path)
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
    p = argparse.ArgumentParser(prog="elecagent",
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
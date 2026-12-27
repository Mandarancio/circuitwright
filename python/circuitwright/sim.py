"""SPICE generation + ngspice runner + gnuplot plotting.

Converts a `Circuit` IR into a SPICE netlist (series chain of R/C/L between
two rails), runs ngspice batch, parses raw files, and plots with gnuplot.
"""
from __future__ import annotations

import re
import subprocess
import shutil
import os
from dataclasses import dataclass, field
from typing import Any

from circuitwright.core import Circuit, Part, Net, Port, Connection

# Known quirk (led_badge diode stacks): steep ramps / ideal diodes need these
DEFAULT_SPICE_OPTIONS = (
    ".options gmin=1e-9 reltol=1e-3 vntol=1e-4 abstol=1e-9 method=trap"
)


@dataclass
class SimResult:
    ok: bool
    stdout: str
    stderr: str
    raw_path: str | None = None
    plot_paths: list[str] = field(default_factory=list)
    error: str = ""


# --------------------------------------------------------------------------
# Circuit -> SPICE
# --------------------------------------------------------------------------

def _value_str(part: Part) -> str:
    """Parameter string for a part: R=..., C=..., or mpn.

    LEDs/diodes have no passive value; they emit a model reference instead
    (handled in circuit_to_spice), so return a sentinel here.
    """
    if part.kind in ("led", "diode"):
        return "__model__"  # circuit_to_spice replaces with model name
    for k in ("R", "C", "L", "value", "v", "voltage", "v_f"):
        if k in part.params:
            return str(part.params[k])
    if part.mpn:
        return part.mpn
    raise ValueError(f"part {part.designator} has no value parameter")


def circuit_to_spice(circuit: Circuit) -> str:
    """Emit a SPICE netlist for the circuit.

    Handles the common topologies:
    - series chain: rail - [R/C/L]* - gnd  (voltage divider, RC filter)
    - LED + series resistor from a rail to gnd
    """
    lines = [f"* circuitwright {circuit.name}", DEFAULT_SPICE_OPTIONS]
    nets = circuit.netlist()

    # map net names -> node names; GND is node 0
    node_map: dict[str, str] = {"GND": "0"}
    node_counter = 1

    def node_for(name: str) -> str:
        nonlocal node_counter
        if name not in node_map:
            node_map[name] = f"n{node_counter}"
            node_counter += 1
        return node_map[name]

    # collect series parts per implicit/implicit net chain
    # Build adjacency: part -> (pin_a_net, pin_b_net) via netlist entries
    part_nets: dict[str, list[tuple[str, str]]] = {}
    for net_name, endpoints in nets.items():
        for ep in endpoints:
            if "." in ep:
                desig, pin = ep.split(".", 1)
                part_nets.setdefault(desig, []).append((net_name, pin))
            elif ep in node_map or ep == "GND":
                pass  # rail
            else:
                part_nets.setdefault(ep, []).append((net_name, "?"))

    # emit each part as a device line
    emitted = set()
    for part in circuit.parts:
        d = part.designator
        kind = part.kind
        val = _value_str(part)
        pin_nets = part_nets.get(d, [])
        if len(pin_nets) >= 2:
            a, b = pin_nets[0][0], pin_nets[1][0]
            na, nb = node_for(a), node_for(b)
            if kind == "resistor":
                lines.append(f"R{d[1:]} {na} {nb} {val}")
            elif kind == "capacitor":
                lines.append(f"C{d[1:]} {na} {nb} {val}")
            elif kind == "inductor":
                lines.append(f"L{d[1:]} {na} {nb} {val}")
            elif kind in ("led", "diode"):
                model = "D" if kind == "diode" else "DLED"
                lines.append(f"D{d[1:]} {na} {nb} {model}")
            else:
                lines.append(f"X{d[1:]} {na} {nb} SUBCKT_{kind}")
            emitted.add(d)
        else:
            # single-connected: still emit with a floating node so BOM matches
            na = node_for(pin_nets[0][0]) if pin_nets else f"n{node_counter}"
            if kind == "resistor":
                lines.append(f"R{d[1:]} {na} 0 {val}")
            else:
                lines.append(f"* {d} ({kind}) unconnected")
            emitted.add(d)

    # power sources: any rail named V* or VCC/VDD gets a source to GND
    for net_name in node_map:
        if re.match(r"^V\d+$", net_name) or net_name in ("VCC", "VDD"):
            na = node_for(net_name)
            lines.append(f"V_{net_name} {na} 0 DC 5")

    # diode/LED models
    if any(p.kind in ("led", "diode") for p in circuit.parts):
        lines.append(".model DLED D (IS=1e-15 RS=1)")

    # ngspice batch mode requires .control/.print lines
    lines.append(".control")
    lines.append("op")
    lines.append("print all")
    lines.append("quit")
    lines.append(".endc")
    lines.append(".end")
    return "\n".join(lines) + "\n"


# --------------------------------------------------------------------------
# ngspice runner
# --------------------------------------------------------------------------

def _resolve(exe: str, extra: list[str] | None = None) -> str:
    """Resolve executable: absolute, PATH, or common locations."""
    if os.path.isabs(exe) and os.path.exists(exe):
        return exe
    found = shutil.which(exe)
    if found:
        return found
    for d in (extra or []) + ["~/.local/bin", "/usr/local/bin", "/usr/bin"]:
        p = os.path.expanduser(os.path.join(d, exe))
        if os.path.exists(p):
            return p
    return exe


def run_ngspice(netlist: str, workdir: str, analysis: str = "op",
                executable: str = "ngspice", timeout: int = 120) -> SimResult:
    """Write netlist, run ngspice batch, return result.

    `analysis`: "op" (operating point), "dc <src> <start> <stop> <step>",
    "tran <step> <stop>", "ac <dec> <start> <stop>".
    """
    os.makedirs(workdir, exist_ok=True)
    net_path = os.path.join(workdir, "circuit.cir")
    with open(net_path, "w") as f:
        f.write(netlist)

    cmd = [_resolve(executable, ["~/.local/bin"]), "-b", net_path]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True,
                              timeout=timeout, cwd=workdir)
    except FileNotFoundError as e:
        return SimResult(False, "", "", error=f"ngspice not found: {e}")
    except subprocess.TimeoutExpired:
        return SimResult(False, "", "", error=f"ngspice timeout after {timeout}s")

    raw = os.path.join(workdir, "circuit.raw")
    ok = proc.returncode == 0 and "No such device" not in proc.stderr
    return SimResult(ok, proc.stdout, proc.stderr,
                     raw if os.path.exists(raw) else None)


def parse_raw(raw_path: str) -> dict[str, Any]:
    """Parse ngspice binary/raw ASCII header for available variables.

    Returns {"variables": [...], "points": n}.  Binary raws are header-parsed
    only (plotting is delegated to gnuplot which handles raw natively).
    """
    if not os.path.exists(raw_path):
        return {"variables": [], "points": 0}
    with open(raw_path, "rb") as f:
        head = f.read(4096)
    text = head.decode("latin-1")
    variables = re.findall(r"<([A-Za-z_][\w.]*)>", text)
    m = re.search(r"no\. points:\s*(\d+)", text)
    points = int(m.group(1)) if m else 0
    return {"variables": variables, "points": points}


# --------------------------------------------------------------------------
# gnuplot plotting
# --------------------------------------------------------------------------

def plot_raw(raw_path: str, out_png: str, variable: str = "vout",
             executable: str = "gnuplot", title: str = "") -> str | None:
    """Plot a variable from an ngspice raw file to PNG via gnuplot."""
    gp = _resolve(executable)
    if not title:
        title = os.path.basename(raw_path)
    script = f"""set terminal png size 800 500
set output "{out_png}"
set title "{title}"
set xlabel "sweep"
set grid
plot "{raw_path}" using 1:2 title "{variable}" with lines
"""
    spath = out_png + ".gp"
    with open(spath, "w") as f:
        f.write(script)
    proc = subprocess.run([gp, spath], capture_output=True, text=True, timeout=60)
    if proc.returncode != 0:
        return None
    return out_png


# --------------------------------------------------------------------------
# Thermal estimate (RC junction-to-ambient)
# --------------------------------------------------------------------------

@dataclass
class ThermalResult:
    part: str
    power_w: float
    r_th_ja: float
    t_ambient_c: float
    t_junction_c: float
    ok: bool = True
    error: str = ""


def thermal_estimate(power_w: float, r_th_ja: float = 60.0,
                     t_ambient_c: float = 25.0) -> ThermalResult:
    """Steady-state junction temperature: Tj = Ta + P * Rth_ja."""
    return ThermalResult("est", power_w, r_th_ja, t_ambient_c,
                         t_ambient_c + power_w * r_th_ja)
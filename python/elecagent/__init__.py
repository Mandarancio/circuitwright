"""elecagent — open-source circuit-as-code toolkit.

Circuit model (IR) + KiCad 10 s-expression writer + kicad-cli render loop.

Usage:
    from elecagent import Circuit, Part, Net, rail
    from elecagent.kicad import write_schematic

    c = Circuit("divider")
    vcc = rail("VCC")
    r1 = Part("R", R="10k", package="R0402")
    r2 = Part("R", R="4k7", package="R0402")
    vcc >> r1 >> ("node",) >> r2 >> Net("GND")
    write_schematic(c, "out/divider.kicad_sch")
"""
from elecagent.core import Circuit, Part, Net, rail, Port, Connection
from elecagent import kicad

__all__ = [
    "Circuit", "Part", "Net", "rail", "Port", "Connection", "kicad",
    "__version__",
]

__version__ = "0.1.0"
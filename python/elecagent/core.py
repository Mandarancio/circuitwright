"""Circuit intermediate representation: parts, nets, ports, connections.

Design rules (mirroring the atopile model we are replacing, minus the DSL):
- A `Circuit` owns parts, nets, and connections.
- `Part` has a designator (auto-assigned), a library name, parameters, and
  named ports.  Ports are connected with `>>` (signal flows into the next
  thing) and `~` (bidirectional attach, same as atopile's `~`).
- `Net` is a named electrical node; `rail()` makes a power net.
- Connections record endpoint pairs; netlist flattening resolves them into
  per-net pin lists (the job elec-netlist used to do in Rust).
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Iterable


# --------------------------------------------------------------------------
# Endpoints
# --------------------------------------------------------------------------

@dataclass(frozen=True)
class Port:
    """A named terminal on a part (pin, pad, or bus member)."""

    part: "Part"
    name: str

    def __str__(self) -> str:  # pragma: no cover - debug aid
        return f"{self.part.designator}.{self.name}"


class Net:
    """A named electrical node.  Instances with the same name are equal."""

    _registry: dict[str, "Net"] = {}

    def __new__(cls, name: str) -> "Net":
        if not name:
            raise ValueError("net name must be non-empty")
        existing = cls._registry.get(name)
        if existing is not None:
            return existing
        obj = super().__new__(cls)
        obj.name = name
        cls._registry[name] = obj
        return obj

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Net) and other.name == self.name

    def __hash__(self) -> int:
        return hash(("net", self.name))

    def __repr__(self) -> str:  # pragma: no cover
        return f"Net({self.name!r})"

    def __rshift__(self, other: Any) -> "Connection":
        return Connection(self, other)

    def __lshift__(self, other: Any) -> "Connection":
        return Connection(other, self)

    def __rrshift__(self, other: Any) -> "Connection":  # pragma: no cover
        return Connection(other, self)


def rail(name: str) -> Net:
    """Create (or fetch) a power rail net."""
    return Net(name)


@dataclass(frozen=True)
class Connection:
    """One directed attachment between two endpoints."""

    src: Any
    dst: Any

    def __rshift__(self, other: Any) -> "Connection":
        # chaining: a >> b >> c means (a->b) then (b->c)
        return Connection(self.dst, other)

    def __lshift__(self, other: Any) -> "Connection":  # pragma: no cover
        return Connection(other, self.src)


# --------------------------------------------------------------------------
# Parts
# --------------------------------------------------------------------------

_PREFIX_COUNTERS: dict[str, int] = {}


def _auto_designator(prefix: str) -> str:
    _PREFIX_COUNTERS[prefix] = _PREFIX_COUNTERS.get(prefix, 0) + 1
    return f"{prefix}{_PREFIX_COUNTERS[prefix]}"


@dataclass
class Part:
    """A component instance in a circuit.

    `kind` is a library category (e.g. "resistor", "ic", "connector").
    Parameters (`R`, `C`, `v_out`, ...) carry the electrical values.
    """

    kind: str
    designator: str = ""
    package: str = ""
    mpn: str = ""
    lcsc_id: str = ""
    params: dict[str, Any] = field(default_factory=dict)
    ports: dict[str, Port] = field(default_factory=dict)

    def __post_init__(self) -> None:
        if not self.designator:
            self.designator = _auto_designator(self.prefix)
        # default pins for common kinds
        default_pins = _DEFAULT_PINS.get(self.kind)
        if default_pins:
            for p in default_pins:
                self.port(p)

    @property
    def prefix(self) -> str:
        return _KIND_PREFIX.get(self.kind, self.kind[:1].upper() or "X")

    def port(self, name: str) -> Port:
        """Get or create a port on this part."""
        p = self.ports.get(name)
        if p is None:
            p = Port(self, name)
            self.ports[name] = p
        return p

    def __getattr__(self, name: str) -> Any:
        # `r1.anode` is shorthand for r1.port("anode") for known pin names
        if name.startswith("_") or name in ("kind", "designator", "package",
                                            "mpn", "lcsc_id", "params", "ports"):
            raise AttributeError(name)
        return self.port(name)

    def __rshift__(self, other: Any) -> Connection:
        return Connection(self, other)

    def __lshift__(self, other: Any) -> Connection:  # pragma: no cover
        return Connection(other, self)

    def __repr__(self) -> str:  # pragma: no cover
        return f"Part({self.designator!r}, kind={self.kind!r})"


_KIND_PREFIX = {
    "resistor": "R", "capacitor": "C", "inductor": "L", "led": "D",
    "diode": "D", "ic": "U", "connector": "J", "switch": "SW",
    "transistor": "Q", "crystal": "Y", "fuse": "F", "board": "BB",
}

_DEFAULT_PINS = {
    "resistor": ("p", "n"),
    "capacitor": ("p", "n"),
    "inductor": ("p", "n"),
    "led": ("anode", "cathode"),
    "diode": ("anode", "cathode"),
    "transistor": ("base", "collector", "emitter"),
}


# --------------------------------------------------------------------------
# Circuit
# --------------------------------------------------------------------------

@dataclass
class Circuit:
    """A design: parts + nets + connections, plus project metadata."""

    name: str
    parts: list[Part] = field(default_factory=list)
    nets: list[Net] = field(default_factory=list)
    connections: list[Connection] = field(default_factory=list)

    def __init__(self, name: str) -> None:
        self.name = name
        self.parts = []
        self.nets = []
        self.connections = []

    # -- construction ------------------------------------------------------

    def add(self, part: Part) -> Part:
        self.parts.append(part)
        return part

    def connect(self, *endpoints: Any) -> None:
        """Record connections between endpoints (a >> b chain or list).

        Any Part appearing on either side is registered on the circuit."""
        conns = _flatten_chain(endpoints)
        self.connections.extend(conns)
        for conn in conns:
            for ep in (conn.src, conn.dst):
                if isinstance(ep, Part):
                    if ep not in self.parts:
                        self.parts.append(ep)
                elif isinstance(ep, Port):
                    p = ep.part
                    if p not in self.parts:
                        self.parts.append(p)
                elif isinstance(ep, Net):
                    if ep.name not in {n.name for n in self.nets}:
                        self.nets.append(ep)

    # -- netlist ------------------------------------------------------------

    def netlist(self) -> dict[str, list[str]]:
        """Resolve connections into {net_name: [endpoint_str, ...]}.

        Untouched endpoints stay in implicit nets keyed by their string form.
        Named nets (Net/rail) collect every endpoint attached to them.
        """
        nets: dict[str, set[str]] = {}

        def add(net: str, endpoint: str) -> None:
            nets.setdefault(net, set()).add(endpoint)

        for conn in self.connections:
            a = _endpoint_str(conn.src)
            b = _endpoint_str(conn.dst)
            net_a = _net_of(conn.src)
            net_b = _net_of(conn.dst)
            if net_a and net_b:
                # both sides know a net: merge into one net under its name
                target = net_a if net_a == net_b else min(net_a, net_b)
                add(target, a)
                add(target, b)
            elif net_a:
                add(net_a, a)
                add(net_a, b)
            elif net_b:
                add(net_b, a)
                add(net_b, b)
            else:
                # implicit net shared between the two endpoints
                add(f"{a}--{b}", a)
                add(f"{a}--{b}", b)
        return {k: sorted(v) for k, v in nets.items()}

    # -- export --------------------------------------------------------------

    def bom(self) -> list[dict[str, Any]]:
        """Bill of materials: one row per part."""
        rows = []
        for p in self.parts:
            rows.append({
                "designator": p.designator,
                "kind": p.kind,
                "mpn": p.mpn,
                "lcsc_id": p.lcsc_id,
                "package": p.package,
                **p.params,
            })
        return rows


def _net_of(endpoint: Any) -> str | None:
    if isinstance(endpoint, Net):
        return endpoint.name
    return None


def _endpoint_str(endpoint: Any) -> str:
    if isinstance(endpoint, Net):
        return endpoint.name
    if isinstance(endpoint, Port):
        return str(endpoint)
    if isinstance(endpoint, Part):
        return endpoint.designator
    if isinstance(endpoint, str):
        return endpoint
    return repr(endpoint)


def _flatten_chain(endpoints: Iterable[Any]) -> list[Connection]:
    """Turn (a, b, c, ...) into [(a,b), (b,c), ...] when they chain."""
    items = list(endpoints)
    conns: list[Connection] = []
    for i in range(len(items) - 1):
        a, b = items[i], items[i + 1]
        if isinstance(a, Connection) or isinstance(b, Connection):
            # already connection objects: splice
            if isinstance(a, Connection):
                conns.append(a)
                if a.dst is not b:
                    conns.append(Connection(a.dst, b))
                continue
            if isinstance(b, Connection):
                conns.append(Connection(a, b.src))
                conns.append(b)
                continue
        conns.append(Connection(a, b))
    return conns
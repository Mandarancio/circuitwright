"""circuitwright.parts — open parts sourcing: local library, jlcparts, LCSC.

Open-source-only part sourcing (no Digi-Key/Mouser/proprietary APIs):

* **local library** — ``<project>/parts/<name>/`` containing
  ``*.kicad_sym``, ``*.kicad_mod`` and optional ``*.step``.  This is the
  same layout atopile used, so existing libraries import as-is.
* **jlcparts** — the ``yaqwsx/jlcparts`` MIT dataset: a ~100k LCSC catalog
  snapshot in SQLite with parametric search.  Refreshable from published
  releases; imported locally with :func:`import_jlcparts`.
* **LCSC live** — unofficial ``wmsc.lcsc.com`` search for stock/price/
  datasheet lookups of a specific part number.  Rate-limited, no key.

Part record (the importer normalizes to this dict):

    {mpn, manufacturer, lcsc_id, package, params, symbol, footprint,
     step3d, datasheet_url}
"""
from __future__ import annotations

import json
import os
import sqlite3
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from typing import Any

DEFAULT_DB_DIR = os.path.expanduser("~/.local/share/circuitwright")
DEFAULT_DB = os.path.join(DEFAULT_DB_DIR, "jlcparts.sqlite")

# jlcparts publishes release tarballs; the canonical index is the GitHub
# releases feed.  Override with JLC_PARTS_URL.
JLC_PARTS_RELEASES = ("https://api.github.com/repos/yaqwsx/jlcparts/releases/latest",)
JLC_PARTS_FALLBACK = "https://github.com/yaqwsx/jlcparts/releases/download/v20240101/jlcparts.sqlite"

LCSC_SEARCH = "https://wmsc.lcsc.com/ftw/v1/search/keyword/%s.json"
LCSC_DATASHEET = "https://www.lcsc.com/datasheet/lcsc_datasheet_{lcsc_id}.html"


@dataclass
class Part:
    """Normalized part record."""
    mpn: str
    manufacturer: str = ""
    lcsc_id: str = ""
    package: str = ""
    params: dict[str, Any] = field(default_factory=dict)
    symbol: str = ""
    footprint: str = ""
    step3d: str = ""
    datasheet_url: str = ""

    def to_dict(self) -> dict[str, Any]:
        return {
            "mpn": self.mpn, "manufacturer": self.manufacturer,
            "lcsc_id": self.lcsc_id, "package": self.package,
            "params": self.params, "symbol": self.symbol,
            "footprint": self.footprint, "step3d": self.step3d,
            "datasheet_url": self.datasheet_url,
        }


def _db_path(db: str | None = None) -> str:
    return db or os.environ.get("JLC_PARTS_DB") or DEFAULT_DB


def jlcparts_db_present(db: str | None = None) -> bool:
    """True if a jlcparts SQLite dataset is available locally."""
    return os.path.exists(_db_path(db))


# --------------------------------------------------------------------------
# local library
# --------------------------------------------------------------------------

def scan_local_library(root: str) -> list[Part]:
    """Scan ``<root>/parts/<name>/`` for KiCad symbol/footprint/step files.

    Returns one Part per directory whose name matches the layout.  The
    directory name is used as the MPN; KiCad file basenames become the
    symbol/footprint references.
    """
    parts_dir = os.path.join(root, "parts")
    out: list[Part] = []
    if not os.path.isdir(parts_dir):
        return out
    for entry in sorted(os.listdir(parts_dir)):
        d = os.path.join(parts_dir, entry)
        if not os.path.isdir(d):
            continue
        p = Part(mpn=entry)
        for f in sorted(os.listdir(d)):
            low = f.lower()
            full = os.path.join(d, f)
            if low.endswith(".kicad_sym"):
                p.symbol = full
            elif low.endswith(".kicad_mod"):
                p.footprint = full
            elif low.endswith(".step") or low.endswith(".stp"):
                p.step3d = full
        out.append(p)
    return out


def import_local_part(root: str, name: str) -> Part | None:
    """Return the local part named `name`, or None if not present."""
    for p in scan_local_library(root):
        if p.mpn.lower() == name.lower():
            return p
    return None


# --------------------------------------------------------------------------
# jlcparts SQLite
# --------------------------------------------------------------------------

def _jlcparts_schema(cur: sqlite3.Cursor) -> dict[str, str]:
    """Map jlcparts columns to our Part fields by best-effort name match."""
    cur.execute("SELECT name FROM sqlite_master WHERE type='table' LIMIT 1")
    row = cur.fetchone()
    if not row:
        return {}
    table = row[0]
    cur.execute(f"PRAGMA table_info({table})")
    cols = {r[1].lower(): r[1] for r in cur.fetchall()}
    mapping: dict[str, str] = {}
    for want, keys in (
        ("mpn", ("mpn", "part_number", "name", "product_name")),
        ("manufacturer", ("manufacturer", "brand", "mfr")),
        ("lcsc_id", ("lcsc_id", "lcsc", "product_id", "sku")),
        ("package", ("package", "pkg", "footprint_name")),
    ):
        for k in keys:
            if k in cols:
                mapping[want] = cols[k]
                break
    return mapping


def search_jlcparts(query: str, limit: int = 20, db: str | None = None) -> list[Part]:
    """Parametric/substring search over a local jlcparts SQLite dataset."""
    path = _db_path(db)
    if not os.path.exists(path):
        raise FileNotFoundError(
            f"jlcparts dataset not found at {path}; run `circuitwright parts import-jlcparts`")
    con = sqlite3.connect(path)
    try:
        cur = con.cursor()
        mapping = _jlcparts_schema(cur)
        cur.execute("SELECT name FROM sqlite_master WHERE type='table' LIMIT 1")
        table = cur.fetchone()[0]
        if mapping:
            cols = ", ".join(mapping.values())
            col = mapping.get("mpn") or list(mapping.values())[0]
            sql = f"SELECT {cols} FROM {table} WHERE {col} LIKE ? LIMIT ?"
        else:
            sql = f"SELECT * FROM {table} WHERE 1=1 LIMIT ?"
        cur.execute(sql, (f"%{query}%", limit))
        names = [d[0] for d in cur.description]
        out: list[Part] = []
        for row in cur.fetchall():
            rec = dict(zip(names, row))
            out.append(Part(
                mpn=str(rec.get(mapping.get("mpn", ""), "") or ""),
                manufacturer=str(rec.get(mapping.get("manufacturer", ""), "") or ""),
                lcsc_id=str(rec.get(mapping.get("lcsc_id", ""), "") or ""),
                package=str(rec.get(mapping.get("package", ""), "") or ""),
            ))
        return out
    finally:
        con.close()


def import_jlcparts(dest: str | None = None, url: str | None = None) -> str:
    """Download the jlcparts SQLite dataset into the local data dir.

    Tries the GitHub latest-release API, then a pinned fallback.  Returns
    the destination path.
    """
    dest = dest or DEFAULT_DB
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    candidates = [url] if url else list(JLC_PARTS_RELEASES) + [JLC_PARTS_FALLBACK]
    last_err: Exception | None = None
    for candidate in candidates:
        if not candidate:
            continue
        try:
            # Resolve GitHub API redirect to the asset URL.
            if "api.github.com" in candidate:
                with urllib.request.urlopen(candidate, timeout=30) as r:
                    meta = json.load(r)
                asset = next(
                    (a["browser_download_url"] for a in meta.get("assets", [])
                     if a["name"].endswith(".sqlite")), None)
                if not asset:
                    raise RuntimeError("no .sqlite asset in latest release")
                candidate = asset
            urllib.request.urlretrieve(candidate, dest)  # noqa: S310
            return dest
        except Exception as e:  # pragma: no cover - network dependent
            last_err = e
    raise RuntimeError(f"could not download jlcparts: {last_err}")


# --------------------------------------------------------------------------
# LCSC live search (unofficial)
# --------------------------------------------------------------------------

def lcsc_search(query: str, limit: int = 10) -> list[Part]:
    """Unofficial LCSC keyword search.  Returns normalized Part records.

    Network-dependent; raises on failure.  Rate-limited by LCSC — use
    sparingly.
    """
    url = LCSC_SEARCH % urllib.parse.quote(query)
    req = urllib.request.Request(url, headers={"User-Agent": "circuitwright/0.1"})
    with urllib.request.urlopen(req, timeout=30) as r:
        data = json.load(r)
    out: list[Part] = []
    for item in (data.get("data") or data.get("result") or [])[:limit]:
        if isinstance(item, dict):
            out.append(Part(
                mpn=str(item.get("productModel", "") or item.get("name", "")),
                manufacturer=str(item.get("brandName", "") or item.get("brand", "")),
                lcsc_id=str(item.get("productId", "") or item.get("lcsc_id", "")),
                package=str(item.get("package", "") or item.get("封装", "")),
                datasheet_url=LCSC_DATASHEET.format(
                    lcsc_id=item.get("productId", "")),
            ))
    return out


# --------------------------------------------------------------------------
# unified search
# --------------------------------------------------------------------------

def search(query: str, root: str = ".", db: str | None = None,
           live: bool = False) -> dict[str, list[Part]]:
    """Search local library + jlcparts (+ optional LCSC live)."""
    results: dict[str, list[Part]] = {"local": [], "jlcparts": [], "lcsc": []}
    for p in scan_local_library(root):
        if query.lower() in p.mpn.lower():
            results["local"].append(p)
    if jlcparts_db_present(db):
        try:
            results["jlcparts"] = search_jlcparts(query, db=db)
        except sqlite3.Error:
            pass
    if live:
        try:
            results["lcsc"] = lcsc_search(query)
        except Exception:
            pass
    return results
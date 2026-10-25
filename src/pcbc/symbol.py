"""Read pin names and pad numbers from a .kicad_sym.

The symbol is the name → pad map. Footprints only have pad numbers.
"""

from __future__ import annotations

import math
import re
from pathlib import Path

from .model import Pin
from .sexp import matching_paren

_PIN_NAME = re.compile(r'\(name\s+"([^"]*)"')
_PIN_NUM = re.compile(r'\(number\s+"([^"]*)"')
_PIN_TYPE = re.compile(r"\(pin\s+(\S+)")
_PIN_AT = re.compile(r"\(at\s+([0-9.+-]+)\s+([0-9.+-]+)(?:\s+([0-9.+-]+))?\)")
_PIN_LEN = re.compile(r"\(length\s+([0-9.+-]+)\)")
_SYM_NAME = re.compile(r'\(symbol\s+"([^"]+)"')

_OPTIONAL_NAMES = frozenset({"NC", "DNC"})
_OPTIONAL_TYPES = frozenset({"no_connect"})

_RECT = re.compile(
    r"\(rectangle\s*\(\s*start\s+([0-9.+-]+)\s+([0-9.+-]+)\)\s*\(\s*end\s+([0-9.+-]+)\s+([0-9.+-]+)\)",
    re.S,
)
_XY = re.compile(r"\(xy\s+([0-9.+-]+)\s+([0-9.+-]+)\)")
_CENTER = re.compile(r"\(center\s+([0-9.+-]+)\s+([0-9.+-]+)\)")
_RADIUS = re.compile(r"\(radius\s+([0-9.+-]+)\)")
_ARC_PT = re.compile(r"\((?:start|mid|end)\s+([0-9.+-]+)\s+([0-9.+-]+)\)")
_HIDE_NAMES = re.compile(r"\(pin_names\b[^)]*\bhide\s+yes", re.S)
_HIDE_NUMS = re.compile(r"\(pin_numbers\b[^)]*\bhide\s+yes", re.S)
_PROP_NAME = re.compile(r'\(property\s+"([^"]+)"')
_CHAR_W = 1.27 * 0.8
_FONT_H = 1.27


def parse_symbol_pins(path: Path) -> dict[str, Pin]:
    return _pins_from_text(Path(path).read_text())


def _pins_from_text(text: str) -> dict[str, Pin]:
    grouped: dict[str, list[str]] = {}
    etypes: dict[str, str] = {}
    start = 0
    while True:
        j = text.find("(pin ", start)
        if j < 0:
            break
        end = matching_paren(text, j)
        block = text[j : end + 1]
        start = end + 1
        nm = _PIN_NAME.search(block)
        num = _PIN_NUM.search(block)
        if not num:
            continue
        name = (nm.group(1) if nm else "").strip() or num.group(1)
        if name == "~":
            name = num.group(1)
        if num.group(1) not in grouped.setdefault(name, []):  # a De Morgan body style draws the same pin again
            grouped[name].append(num.group(1))
        tp = _PIN_TYPE.search(block)
        if name not in etypes and tp:
            etypes[name] = tp.group(1)
    pins: dict[str, Pin] = {}
    for name, pads in grouped.items():
        etype = etypes.get(name, "unspecified")
        optional = name.upper() in _OPTIONAL_NAMES or etype in _OPTIONAL_TYPES
        pins[name] = Pin(name=name, pads=tuple(pads), optional=optional, etype=etype)
    return pins


_UNIT_NAME = re.compile(r'\(symbol\s+"[^"]+_(\d+)_\d+"')


def symbol_units(text: str) -> int:
    """How many units the main symbol has (sub-symbols NAME_<unit>_<style>; unit 0 is what every unit shares).
    A dual op-amp has two (three when its supply pins are a unit of their own, as KiCad's library draws them)."""
    _name, block = extract_main_symbol(text)
    units = {int(m.group(1)) for m in _UNIT_NAME.finditer(block)} - {0}
    return max(len(units), 1)


def unit_letter(unit: int) -> str:
    """The letter KiCad shows after the reference for `unit` (1 -> A, 26 -> Z, 27 -> AA): what `schematic.core.py`
    writes after the colon to name one unit (``"U1:B"``)."""
    out = ""
    n = int(unit)
    while n > 0:
        n, r = divmod(n - 1, 26)
        out = chr(ord("A") + r) + out
    return out


def sub_symbols(block: str) -> tuple[str, list[tuple[int, int, str]]]:
    """The main symbol `block` split into its header (the block with every sub-symbol cut out: the properties) and its
    sub-symbols as (unit, body style, text). Unit 0 is drawn on every unit, body style 0 in both styles."""
    head: list[str] = []
    subs: list[tuple[int, int, str]] = []
    first = block.find("(symbol ")
    i = block.find("(symbol ", first + 1)
    last = 0
    while i >= 0:
        end = matching_paren(block, i)
        m = re.match(r'\(symbol\s+"[^"]*_(\d+)_(\d+)"', block[i:])
        if m:
            subs.append((int(m.group(1)), int(m.group(2)), block[i : end + 1]))
            head.append(block[last:i])
            last = end + 1
        i = block.find("(symbol ", end + 1)
    head.append(block[last:])
    return "".join(head), subs


def unit_text(text: str, unit: int) -> str:
    """The main symbol as unit `unit` draws it: its properties, the unit's own sub-symbols and the shared ones (unit 0),
    body style 1 only (the De Morgan alternate is not drawn)."""
    _name, block = extract_main_symbol(text)
    head, subs = sub_symbols(block)
    keep = [t for u, s, t in subs if u in (0, unit) and s in (0, 1)]
    body = head.rstrip()
    return body[:-1] + "\n".join(keep) + ")"


def unit_pins(text: str) -> dict[int, list[str]]:
    """unit -> the pin numbers it draws, for a symbol of more than one unit (empty for one unit). A pin of unit 0 is
    drawn on every unit and is listed under each; body style 2 (De Morgan) is not drawn."""
    if symbol_units(text) < 2:
        return {}
    _name, block = extract_main_symbol(text)
    _head, subs = sub_symbols(block)
    shared = [p["number"] for u, s, t in subs if u == 0 and s in (0, 1) for p in _pins_geom(t)]
    out: dict[int, list[str]] = {}
    for u, s, t in sorted(subs, key=lambda x: (x[0], x[1])):
        if u == 0 or s not in (0, 1):
            continue
        out.setdefault(u, [])
        for p in _pins_geom(t):
            if p["number"] not in out[u]:
                out[u].append(p["number"])
    for u in out:
        out[u] = list(dict.fromkeys(out[u] + shared))
    return out


def extract_main_symbol(text: str) -> tuple[str, str]:
    j = text.find("(symbol ")
    if j < 0:
        raise ValueError("no symbol in library")
    end = matching_paren(text, j)
    block = text[j : end + 1]
    nm = _SYM_NAME.search(block)
    return (nm.group(1) if nm else "SYM"), block


def parse_symbol_pins_geom(path: Path) -> list[dict]:
    return _pins_geom(Path(path).read_text())


def _pins_geom(text: str) -> list[dict]:
    pins: list[dict] = []
    start = 0
    while True:
        j = text.find("(pin ", start)
        if j < 0:
            break
        end = matching_paren(text, j)
        block = text[j : end + 1]
        start = end + 1
        num = _PIN_NUM.search(block)
        at = _PIN_AT.search(block)
        if not num or not at:
            continue
        nm = _PIN_NAME.search(block)
        ln = _PIN_LEN.search(block)
        tp = _PIN_TYPE.search(block)
        pins.append(
            {
                "name": nm.group(1) if nm else num.group(1),
                "number": num.group(1),
                "x": float(at.group(1)),
                "y": float(at.group(2)),
                "rot": float(at.group(3) or 0),
                "length": float(ln.group(1) if ln else 2.54),
                "type": tp.group(1) if tp else "unspecified",
            }
        )
    return pins


def _text_half_w(s: str) -> float:
    return max(len(s), 1) * _CHAR_W / 2.0


def parse_symbol_layout(text: str) -> dict:
    """Visual AABB + visible Reference/Value offsets from a .kicad_sym.

    Does not rewrite the symbol. Used so SchPlace collision matches what KiCad draws.
    """
    _name, block = extract_main_symbol(text)
    xs: list[float] = []
    ys: list[float] = []

    def add(x: float, y: float, hx: float = 0.0, hy: float = 0.0) -> None:
        xs.extend((x - hx, x + hx))
        ys.extend((y - hy, y + hy))

    for m in _RECT.finditer(block):
        x0, y0, x1, y1 = (float(m.group(i)) for i in range(1, 5))
        xs.extend((x0, x1))
        ys.extend((y0, y1))
    for m in _XY.finditer(block):
        add(float(m.group(1)), float(m.group(2)))
    for m in _CENTER.finditer(block):
        cx, cy = float(m.group(1)), float(m.group(2))
        rm = _RADIUS.search(block[m.start() : m.start() + 160])
        r = float(rm.group(1)) if rm else 0.4
        add(cx, cy, r, r)
    for m in _ARC_PT.finditer(block):
        add(float(m.group(1)), float(m.group(2)))

    pad = 0.8
    core_bbox = (
        (min(xs) - pad, min(ys) - pad, max(xs) + pad, max(ys) + pad)
        if xs
        else None
    )

    hide_names = _HIDE_NAMES.search(block) is not None
    hide_nums = _HIDE_NUMS.search(block) is not None
    pins = _pins_geom(block)
    for p in pins:
        x, y, rot, length = p["x"], p["y"], p["rot"], p["length"]
        add(x, y)
        rad = math.radians(rot)
        # Pin `at` is the electrical end; `rot` points toward the body.
        bx = x + length * math.cos(rad)
        by = y + length * math.sin(rad)
        add(bx, by)
        if not hide_names:
            tw = _text_half_w(str(p["name"]))
            add((x + bx) / 2.0, (y + by) / 2.0, tw, _FONT_H / 2.0)
        if not hide_nums:
            # KiCad draws the number along the pin, between its end and the body.
            tw = _text_half_w(str(p["number"]))
            add((x + bx) / 2.0, (y + by) / 2.0, tw, _FONT_H / 2.0)

    if not xs:
        xs, ys = [-2.54, 2.54], [-2.54, 2.54]
    body_bbox = (min(xs) - pad, min(ys) - pad, max(xs) + pad, max(ys) + pad)

    props: dict[str, tuple[float, float]] = {}
    start = 0
    while True:
        j = block.find("(property", start)
        if j < 0:
            break
        k = matching_paren(block, j)
        chunk = block[j : k + 1]
        start = k + 1
        nm = _PROP_NAME.search(chunk)
        if not nm or nm.group(1) not in ("Reference", "Value"):
            continue
        if re.search(r"\bhide\b", chunk):
            continue
        at = _PIN_AT.search(chunk)
        if not at:
            continue
        px, py = float(at.group(1)), float(at.group(2))
        props[nm.group(1)] = (px, py)
        vm = re.search(r'\(property\s+"[^"]+"\s+"([^"]*)"', chunk)
        label = vm.group(1) if vm else nm.group(1)
        tw = _text_half_w(label)
        add(px, py, tw, _FONT_H / 2.0 + 0.4)

    bbox = (min(xs) - pad, min(ys) - pad, max(xs) + pad, max(ys) + pad)
    return {
        "bbox": bbox,
        "body_bbox": body_bbox,
        "core_bbox": core_bbox or body_bbox,
        "prop_ref": props.get("Reference", (bbox[2] + 1.5, 1.27)),
        "prop_val": props.get("Value", (bbox[2] + 1.5, -1.27)),
        "pins": pins,
    }


def unit_pin_names(text: str, pins: dict[str, Pin] | None = None) -> dict[str, tuple[str, ...]]:
    """unit letter -> the pin names (as `parse_symbol_pins` names them: what board.py binds) that unit draws, for a
    symbol of more than one unit; empty for one unit. A name drawn on several units is listed under each."""
    by_unit = unit_pins(text)
    if not by_unit:
        return {}
    if pins is None:
        pins = _pins_from_text(text)
    name_of = {pad: name for name, pin in pins.items() for pad in pin.pads}
    return {unit_letter(u): tuple(dict.fromkeys(name_of[n] for n in nums if n in name_of)) for u, nums in sorted(by_unit.items())}


def split_names(text: str) -> list[tuple[str, list[str]]]:
    """Pin names of a symbol of more than one unit that two units draw on different pads, a pin of unit 0 aside:
    (name, ["A:3", "B:5"]). board.py binds a pin by its name, so those pads would be one node."""
    by_unit = unit_pins(text)
    if not by_unit:
        return []
    _name, block = extract_main_symbol(text)
    _head, subs = sub_symbols(block)
    shared = {p["number"] for u, s, t in subs if u == 0 for p in _pins_geom(t)}
    seen: dict[str, dict[int, set[str]]] = {}
    etype: dict[str, str] = {}
    for u, s, t in subs:
        if u == 0 or s not in (0, 1):
            continue
        for p in _pins_geom(t):
            if p["number"] in shared:
                continue
            name = (p["name"] or "").strip() or p["number"]
            name = p["number"] if name == "~" else name
            seen.setdefault(name, {}).setdefault(u, set()).add(p["number"])
            etype.setdefault(name, p["type"])
    out = []
    for name, units in seen.items():
        if len(units) < 2 or etype.get(name) in ("power_in", "power_out"):
            continue
        if len({frozenset(v) for v in units.values()}) == 1:
            continue  # the same pads on every unit: one pin drawn twice
        out.append((name, [f"{unit_letter(u)}:{'/'.join(sorted(v, key=_num_key))}" for u, v in sorted(units.items())]))
    return out


def _num_key(num: str) -> tuple:
    m = re.match(r"([A-Za-z]*)(\d+)(.*)", num)
    return (m.group(1), int(m.group(2)), m.group(3)) if m else (num, 0, "")

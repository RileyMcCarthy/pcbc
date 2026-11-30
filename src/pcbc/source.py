"""Parts from LCSC / EasyEDA, or any .kicad_sym + .kicad_mod: search, fetch, score.

`pcbc search` asks the public jlcsearch API. `pcbc fetch C…` runs easyeda2kicad,
upgrades the files to the current KiCad format with kicad-cli, splits them into
`components/<Mfr>/<MPN>/` next to a generated `part.py`, and scores them.
`pcbc score` measures any part the same way, wherever its files came from, so
two candidate libraries for one chip can be compared before `load()`-ing one.

The score is what pcbc needs from a library, not taste: pin numbers that are the
footprint's pads, pins on the 1.27 mm grid with room for their numbers, named and
typed pins (ERC), one unit, a courtyard and a body outline, a 3D model.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

from .geom import _graphics_bbox, _iter_tagged, _pads_bbox, box_size_mm
from .symbol import _CHAR_W, _pins_geom, extract_main_symbol, parse_symbol_layout, split_names, sub_symbols, symbol_units, unit_pin_names, unit_text

JLCSEARCH = "https://jlcsearch.tscircuit.com/api/search"
USER_AGENT = "pcbc/0.1 (+https://github.com/RileyMcCarthy/pcbc)"
GRID = 1.27

_PROP = re.compile(r'\(property\s+"([^"]+)"\s+"([^"]*)"', re.S)
_PAD_NUM = re.compile(r'\(pad\s+"?([^"\s)]*)"?')
_PAD_SIZE = re.compile(r"\(size\s+([0-9.+-]+)\s+([0-9.+-]+)\)")
_MODEL = re.compile(r'\(model\s+"([^"]+)"')
_UUID_LINE = re.compile(r'^[ \t]*\(uuid\s+"[^"]*"\)[ \t]*\n', re.M)
_BODY = re.compile(r"L(\d+(?:\.\d+)?)-W(\d+(?:\.\d+)?)")

# ki_keywords (EasyEDA's category) → reference prefix. First match wins.
_PREFIX = (
    ("R", ("resistor",)),
    ("C", ("capacitor",)),
    ("L", ("inductor", "ferrite", "choke")),
    ("J", ("connector", "usb", "header", "socket", "terminal", "jack", "receptacle")),
    ("Q", ("mosfet", "transistor", "bjt", "jfet", "igbt")),
    ("D", ("diode", "tvs", "esd", "led", "rectifier", "schottky", "zener")),
    ("Y", ("crystal", "oscillator", "resonator")),
    ("SW", ("switch", "tactile", "button")),
    ("F", ("fuse",)),
    ("BT", ("battery",)),
    ("AE", ("antenna",)),
)

GOOD = 90
USABLE = 70


# ---------------------------------------------------------------- search


def search_lcsc(query: str, limit: int = 10, opener=None) -> list[dict]:
    """LCSC / JLC parts for a query. `opener` stands in for urlopen in tests."""
    url = JLCSEARCH + "?" + urllib.parse.urlencode({"q": query, "limit": int(limit)})
    open_fn = opener or urllib.request.urlopen
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with open_fn(req, timeout=20) as resp:
            raw = resp.read()
    except urllib.error.URLError as e:
        raise RuntimeError(f"LCSC search failed: {e}") from e
    data = json.loads(raw.decode() if isinstance(raw, (bytes, bytearray)) else raw)
    hits: list[dict] = []
    for row in data.get("components") or []:
        n = str(row.get("lcsc") or "")
        hits.append(
            {
                "lcsc": n if n.upper().startswith("C") else f"C{n}",
                "mpn": str(row.get("mfr") or ""),
                "package": str(row.get("package") or ""),
                "description": str(row.get("description") or ""),
                "stock": int(row.get("stock") or 0),
                "price_usd": float(row["price"]) if row.get("price") is not None else None,
                "basic": bool(row.get("is_basic")),
                "preferred": bool(row.get("is_preferred")),
            }
        )
    return hits


def format_hits(hits: list[dict]) -> str:
    if not hits:
        return "no parts"
    lines = [f"{'LCSC':<9} {'MPN':<24} {'package':<14} {'stock':>7} {'USD':>7}  note"]
    for h in hits:
        price = f"{h['price_usd']:.4f}" if h["price_usd"] is not None else "-"
        note = "basic" if h["basic"] else ("preferred" if h["preferred"] else "extended")
        lines.append(f"{h['lcsc']:<9} {h['mpn'][:24]:<24} {h['package'][:14]:<14} {h['stock']:>7} {price:>7}  {note}")
    return "\n".join(lines)


# ---------------------------------------------------------------- fetch


def find_easyeda2kicad() -> str | None:
    found = shutil.which("easyeda2kicad")
    if found:
        return found
    sibling = Path(sys.executable).parent / "easyeda2kicad"
    return str(sibling) if sibling.exists() else None


def _kicad_cli() -> Path | None:
    from .fab import kicad_cli

    cli = kicad_cli()
    if cli.exists() or shutil.which(str(cli)):
        return cli
    return None


def slug(text: str) -> str:
    """ASCII directory name: 'TI(德州仪器)' → 'TI', 'Bosch(博世)' → 'Bosch'."""
    text = re.sub(r"\([^)]*\)", "", text)
    text = re.sub(r"[^A-Za-z0-9._+-]+", "_", text.strip()).strip("_")
    return text or "unknown"


def guess_prefix(category: str) -> str:
    c = category.lower()
    for prefix, words in _PREFIX:
        if any(w in c for w in words):
            return prefix
    return "U"


def symbol_props(text: str) -> dict[str, str]:
    _name, block = extract_main_symbol(text)
    return dict(_PROP.findall(block))


def _cli_failure(what: str, run: subprocess.CompletedProcess) -> str:
    tail = (run.stderr or run.stdout or "").strip().splitlines()
    return f"kicad-cli {what} exited {run.returncode}" + (f": {tail[-1][-200:]}" if tail else "")


def upgrade_symbol(src: Path, dst: Path, cli: Path | None) -> str | None:
    """kicad-cli sym upgrade → dst. None when upgraded; else why not (and dst is a plain copy of src).

    The upgrade writes into a fresh directory and the result is copied over dst: `kicad-cli sym upgrade -o`
    refuses an output that exists ("Output path must not conflict with existing path", exit 4, `--force`
    or not), so a fetch into a part directory that already holds the symbol (restoring a gitignored STEP)
    put easyeda2kicad's KiCad 5 symbol over the committed one and blamed a missing kicad-cli."""
    if cli is None:
        shutil.copyfile(src, dst)
        return "kicad-cli not found"
    with tempfile.TemporaryDirectory() as td:
        out = Path(td) / dst.name
        run = subprocess.run([str(cli), "sym", "upgrade", "--force", "-o", str(out), str(src)], capture_output=True, text=True)
        if run.returncode == 0 and out.exists():
            shutil.copyfile(out, dst)
            return None
    shutil.copyfile(src, dst)
    return _cli_failure("sym upgrade", run)


def upgrade_footprint(src: Path, dst: Path, cli: Path | None) -> str | None:
    """kicad-cli fp upgrade → dst, minus the random uuids it sprinkles (KiCad regrows them). None when
    upgraded; else why not (and dst is a plain copy of src)."""
    if cli is None:
        shutil.copyfile(src, dst)
        return "kicad-cli not found"
    with tempfile.TemporaryDirectory() as td:
        out = Path(td) / "up.pretty"
        run = subprocess.run([str(cli), "fp", "upgrade", "--force", "-o", str(out), str(src.parent)], capture_output=True, text=True)
        made = out / src.name
        if run.returncode == 0 and made.exists():
            dst.write_text(_UUID_LINE.sub("", made.read_text()))
            return None
    shutil.copyfile(src, dst)
    return _cli_failure("fp upgrade", run)


_PAD_BLOCK_HEAD = re.compile(r'\(pad\s+""\s+thru_hole\b')
_DRILL = re.compile(r"\(drill\s+([0-9.]+)\)")


def repair_footprint(text: str) -> tuple[str, list[str]]:
    """Fixes a fetched land can take without judgement. Returns (text, notes)."""
    notes: list[str] = []
    out: list[str] = []
    pos = 0
    n = 0
    for pad in _iter_tagged(text, "pad"):
        j = text.find(pad, pos)
        out.append(text[pos:j])
        fixed = pad
        if _PAD_BLOCK_HEAD.match(pad):
            sz = _PAD_SIZE.search(pad)
            dr = _DRILL.search(pad)
            if sz and dr and float(dr.group(1)) + 1e-6 >= min(float(sz.group(1)), float(sz.group(2))):
                fixed = _PAD_BLOCK_HEAD.sub('(pad "" np_thru_hole', pad, count=1)
                n += 1
        out.append(fixed)
        pos = j + len(pad)
    out.append(text[pos:])
    if n:
        notes.append(f"{n} unnumbered plated hole(s) with no annular ring made np_thru_hole (mounting holes; KiCad DRC rejects a ring of 0)")
    return "".join(out), notes


def _relink_model(mod_text: str, model_name: str | None) -> str:
    """Point `(model …)` at a file beside the footprint; seed resolves it from the part dir."""
    if model_name is None:
        return mod_text
    return _MODEL.sub(f'(model "{model_name}"', mod_text, count=1)


_OFFSET = re.compile(r"(\(offset\s*\(xyz\s+)[-0-9.eE+]+\s+[-0-9.eE+]+\s+[-0-9.eE+]+(\s*\))")


def _set_model_offset(mod_text: str, offset: tuple[float, float, float]) -> str:
    """The first `(model …)` block's `(offset (xyz …))` set to `offset` (`model3d.model_offset`)."""
    j = mod_text.find("(model ")
    if j < 0:
        return mod_text
    xyz = " ".join(f"{v:g}" for v in offset)
    return mod_text[:j] + _OFFSET.sub(lambda m: f"{m.group(1)}{xyz}{m.group(2)}", mod_text[j:], count=1)


def _placed_model(mod_text: str, model: Path, placed: Path | None, cli: Path | None) -> tuple[str, str | None]:
    """(`mod_text` with its model's offset measured, a finding or None). easyeda2kicad writes a zero
    offset and bakes EasyEDA's placement into the `.wrl` only (`model3d`); the offset that puts the kept
    model where EasyEDA puts it is measured by KiCad against that `.wrl`."""
    from .model3d import model_offset, model_rotate

    if placed is None:
        return mod_text, f"3D model offset not measured: easyeda2kicad wrote no .wrl, so EasyEDA's placement of {model.name} is unknown; the offset stays (0 0 0)"
    if cli is None:
        return mod_text, f"3D model offset not measured: kicad-cli not found; {model.name} keeps easyeda2kicad's offset (0 0 0)"
    offset, why = model_offset(model, placed, model_rotate(mod_text), cli)
    if offset is None:
        return mod_text, f"3D model offset not measured: {why}; {model.name} keeps easyeda2kicad's offset (0 0 0)"
    return _set_model_offset(mod_text, offset), None


def fetch_lcsc(
    lcsc_id: str,
    into: Path,
    *,
    force: bool = False,
    easyeda2kicad: str | None = None,
    kicad_cli: Path | None = None,
) -> dict:
    """easyeda2kicad → upgrade → components/<Mfr>/<MPN>/{part.py, sym, mod, step} → score."""
    lcsc_id = lcsc_id.strip().upper()
    if not lcsc_id.startswith("C"):
        lcsc_id = "C" + lcsc_id
    exe = easyeda2kicad or find_easyeda2kicad()
    if not exe:
        raise RuntimeError("easyeda2kicad is not installed: pip install easyeda2kicad")
    cli = kicad_cli if kicad_cli is not None else _kicad_cli()
    with tempfile.TemporaryDirectory() as td:
        prefix = Path(td) / "e"
        cmd = [exe, "--full", "--lcsc_id", lcsc_id, "--output", str(prefix.with_suffix(".kicad_sym")), "--overwrite"]
        run = subprocess.run(cmd, capture_output=True, text=True)
        sym_src = prefix.with_suffix(".kicad_sym")
        mods = sorted(Path(str(prefix) + ".pretty").glob("*.kicad_mod")) if Path(str(prefix) + ".pretty").is_dir() else []
        if run.returncode != 0 or not sym_src.exists() or not mods:
            raise RuntimeError(f"easyeda2kicad gave no symbol+footprint for {lcsc_id}: {(run.stderr or run.stdout).strip()[-400:]}")
        mod_src = mods[0]
        shapes = Path(str(prefix) + ".3dshapes")
        step = next(iter(sorted(shapes.glob("*.step"))), None) if shapes.is_dir() else None
        wrl = next(iter(sorted(shapes.glob("*.wrl"))), None) if shapes.is_dir() else None

        props = symbol_props(sym_src.read_text())
        mpn = props.get("MPN") or props.get("Value") or lcsc_id
        mfr = props.get("Manufacturer") or "unknown"
        category = props.get("ki_keywords") or props.get("ki_description") or ""
        dest = Path(into) / slug(mfr) / slug(mpn)
        dest.mkdir(parents=True, exist_ok=True)
        sym_name = f"{slug(mpn)}.kicad_sym"
        mod_name = mod_src.name
        sym_failed = upgrade_symbol(sym_src, dest / sym_name, cli)
        mod_failed = upgrade_footprint(mod_src, dest / mod_name, cli)
        # One model, STEP first (KiCad renders it; the .wrl is a legacy duplicate and 3D files are big).
        model_name = None
        src3d = step or wrl
        if src3d is not None:
            model_name = mod_src.stem + src3d.suffix
            shutil.copyfile(src3d, dest / model_name)
        mod_path = dest / mod_name
        repaired, repairs = repair_footprint(mod_path.read_text())
        placed_note = None
        if src3d is not None and "(model " in repaired:
            repaired, placed_note = _placed_model(repaired, src3d, wrl, cli)
        mod_path.write_text(_relink_model(repaired, model_name))

    report = score_part(dest, symbol=sym_name, footprint=mod_name)
    for note in repairs:
        report["findings"].append(("info", f"repaired: {note}"))
    if placed_note:
        report["findings"].append(("warn", placed_note))
    part_py = dest / "part.py"
    wrote = False
    if force or not part_py.exists():
        part_py.write_text(
            part_py_text(
                mpn=mpn,
                manufacturer=slug(mfr).replace("_", " "),
                lcsc=lcsc_id,
                category=category,
                symbol=sym_name,
                footprint=mod_name,
                mod_text=mod_path.read_text(),
                pins=_pins_geom(extract_main_symbol((dest / sym_name).read_text())[1]),
                report=report,
                units=unit_pin_names((dest / sym_name).read_text()),
            )
        )
        wrote = True
    for kind, name, why in (("symbol", sym_name, sym_failed), ("footprint", mod_name, mod_failed)):
        if why:
            report["findings"].append(("warn", f"{kind} {name} kept in easyeda2kicad's KiCad 5 format: {why}"))
    return {
        "lcsc": lcsc_id,
        "dir": str(dest),
        "part_py": str(part_py),
        "wrote_part_py": wrote,
        "symbol": sym_name,
        "footprint": mod_name,
        "model": model_name,
        "score": report,
    }


def part_py_text(
    *,
    mpn: str,
    manufacturer: str,
    lcsc: str,
    category: str,
    symbol: str,
    footprint: str,
    mod_text: str,
    pins: list[dict],
    report: dict,
    units: dict[str, tuple[str, ...]] | None = None,
) -> str:
    prefix = guess_prefix(category)
    kind = "th" if "(attr through_hole" in mod_text or ("thru_hole" in mod_text and " smd " not in mod_text) else "ic"
    outline = body_box(mod_text)
    body = f"    body_mm=({outline[0]:.2f}, {outline[1]:.2f}),\n" if outline else ""
    # Pin names as the .kicad_sym spells them: what board.py binds. Numbers in brackets.
    by_name: dict[str, list[str]] = {}
    for p in sorted(pins, key=lambda p: _pin_sort_key(p["number"])):
        name = p["name"] if p["name"] not in ("", "~") else p["number"]
        by_name.setdefault(name, []).append(p["number"])
    items = [f"{n}({','.join(nums)})" for n, nums in by_name.items()]
    pin_lines: list[str] = []
    line = "# Pins:"
    for it in items:
        if len(line) + len(it) + 1 > 96:
            pin_lines.append(line)
            line = "#      "
        line += " " + it
    pin_lines.append(line)
    # A symbol of more than one unit: the sheet draws each unit as its own symbol, and schematic.core.py names one as
    # REF:UNIT (docs/schematic-layout.md §3.7).
    for letter, names in (units or {}).items():
        pin_lines.append(f"# Unit {letter} (REF:{letter} in schematic.core.py): {' '.join(names)}")
    cat = f"# {_comment(category)}. " if category else "# "
    head = f"{cat}Fetched from LCSC {_comment(lcsc)} by pcbc fetch; library quality {report['grade']} ({report['score']}/100).\n"
    kind_line = '    kind="th",\n' if kind == "th" else ""
    # Every string here came from the fetched files (EasyEDA's MPN, maker, category, file names), and `load()` runs
    # part.py: each is written as a string literal and each comment as one line, so no fetched text is ever code.
    return (
        "from pcbc import Component\n\n"
        + head
        + "\n".join(_comment(ln) for ln in pin_lines)
        + "\n"
        + "part = Component(\n"
        + f"    name={_lit(mpn)},\n"
        + f"    prefix={_lit(prefix)},\n"
        + f"    mpn={_lit(mpn)},\n"
        + f"    manufacturer={_lit(manufacturer)},\n"
        + f"    lcsc={_lit(lcsc)},\n"
        + f"    footprint={_lit(footprint)},\n"
        + f"    symbol={_lit(symbol)},\n"
        + kind_line
        + body
        + ")\n"
    )


def _lit(text: str) -> str:
    """`text` as a Python string literal (a JSON string is one): a quote or a newline in fetched text stays text."""
    return json.dumps(str(text), ensure_ascii=False)


def _comment(text: str) -> str:
    """`text` on one line: a control character (a newline) in fetched text would end the comment and start code."""
    return re.sub(r"[\x00-\x1f\x7f]", " ", str(text))


def _pin_sort_key(num: str) -> tuple:
    m = re.match(r"([A-Za-z]*)(\d+)(.*)", num)
    if m:
        return (m.group(1), int(m.group(2)), m.group(3))
    return (num, 0, "")


# ---------------------------------------------------------------- score


def score_symbol(text: str) -> dict:
    """Findings (severity, message) and pin facts for one .kicad_sym."""
    findings: list[tuple[str, str]] = []
    try:
        _name, block = extract_main_symbol(text)
    except ValueError:
        return {"findings": [("fail", "no symbol in the library")], "pins": [], "penalty": 100}
    pins = _pins_geom(block)
    penalty = 0

    def add(sev: str, pts: int, msg: str) -> None:
        nonlocal penalty
        findings.append((sev, msg))
        penalty += pts

    units = symbol_units(text)
    # A symbol of more than one unit draws each unit as its own symbol (docs/schematic-layout.md §3.7): its pins are
    # judged unit by unit (pins of unit A and unit B may share a spot, each on its own symbol), and the De Morgan body
    # style is not drawn. `groups` is the pins each drawn symbol carries.
    groups = [pins]
    if units > 1:
        _head, subs = sub_symbols(block)
        pins = [p for u, st, t in subs if st in (0, 1) for p in _pins_geom(t)]
        groups = [_pins_geom(unit_text(text, u)) for u in sorted({u for u, _s, _t in subs} - {0})]
        for name, where in split_names(text):
            add("fail", 30, f"pin name {name!r} is on {len(where)} units with different pads ({', '.join(where)}); board.py binds a pin by its name, so those pads would be one node")
    if not pins:
        add("fail", 100, "no pins")
        return {"findings": findings, "pins": [], "penalty": penalty}

    nums = [p["number"] for p in pins]
    dups = sorted({n for n in nums if nums.count(n) > 1}, key=_pin_sort_key)
    if dups and "(duplicate_pin_numbers_are_jumpers yes)" not in block:
        add("fail", 30, f"pin numbers repeat: {', '.join(dups[:6])}; a pad can carry one pin")

    off = [p["number"] for p in pins if _off_grid(p["x"]) or _off_grid(p["y"])]
    if off:
        add("fail", 30, f"pin ends off the {GRID} mm grid: {_some(off)}; wires cannot meet them")

    stacked = []
    for group in groups:
        ends: dict[tuple[float, float], list[str]] = {}
        for p in group:
            ends.setdefault((round(p["x"], 2), round(p["y"], 2)), []).append(p["number"])
        stacked += [v for v in ends.values() if len(v) > 1 and v not in stacked]
    if stacked:
        add("fail", 30, f"pins drawn on top of each other: {_some(['/'.join(v) for v in stacked])}")

    wide = [p["number"] for p in pins if len(p["number"]) * _CHAR_W > p["length"] + 0.5]
    if wide:
        add("warn", 15, f"pin numbers {_some(wide)} are wider than their {pins[0]['length']:g} mm pins and print into the body; lengthen the pins or hide numbers")

    close = list(dict.fromkeys(c for group in groups for c in _too_close(group)))
    if close:
        add("warn", 10, f"pins closer than 2.54 mm on one edge: {_some(close)}; names collide and labels have no room")

    unnamed = [p["number"] for p in pins if p["name"] in ("", "~") or p["name"] == p["number"]]
    if unnamed and len(pins) > 2 and not _is_connector(text):
        add("warn", 10, f"pins without names: {_some(unnamed)}; board.py binds pins by name")

    types = [p["type"] for p in pins]
    unspec = types.count("unspecified")
    if unspec == len(pins):
        add("warn", 10, "every pin is 'unspecified': ERC cannot check directions or power")
    elif unspec:
        add("info", 3, f"{unspec} of {len(pins)} pins are 'unspecified' (ERC skips them)")

    layout = parse_symbol_layout(text)
    if layout.get("core_bbox") is None:
        add("warn", 10, "no body outline: only pins are drawn")

    if units > 1:  # the largest unit is the largest symbol drawn
        layout = max((parse_symbol_layout(unit_text(text, u)) for u in range(1, units + 1)), key=lambda lay: box_size_mm(lay["bbox"]))
    bw, bh = box_size_mm(layout["bbox"])
    if max(bw, bh) > 120:
        add("info", 0, f"large symbol ({bw:.0f} × {bh:.0f} mm)")

    lengths = sorted({p["length"] for p in pins})
    if len(lengths) > 1:
        add("info", 2, f"mixed pin lengths {', '.join(f'{v:g}' for v in lengths)}")

    return {"findings": findings, "pins": pins, "penalty": penalty, "units": units, "size_mm": (round(bw, 2), round(bh, 2))}


def _is_connector(text: str) -> bool:
    """A header's pins are its numbers; that is their name."""
    try:
        cat = (symbol_props(text).get("ki_keywords") or "").lower()
    except ValueError:
        return False
    return any(w in cat for w in ("connector", "header", "socket", "terminal"))


def score_footprint(text: str) -> dict:
    findings: list[tuple[str, str]] = []
    penalty = 0

    def add(sev: str, pts: int, msg: str) -> None:
        nonlocal penalty
        findings.append((sev, msg))
        penalty += pts

    legacy = text.lstrip().startswith("(module")
    if legacy:
        add("fail", 30, "KiCad 5 '(module' format: pcbc build cannot place it; kicad-cli fp upgrade (pcbc fetch does this)")
    pads: list[str] = []
    zero: list[str] = []
    smd = th = 0
    for pad in _iter_tagged(text, "pad"):
        m = _PAD_NUM.match(pad)
        num = m.group(1) if m else ""
        pads.append(num)
        sz = _PAD_SIZE.search(pad)
        if sz and (float(sz.group(1)) <= 0 or float(sz.group(2)) <= 0):
            zero.append(num)
        if " smd " in pad[:40]:
            smd += 1
        elif "thru_hole" in pad[:40]:
            th += 1
    if not pads:
        add("fail", 100, "no pads")
        return {"findings": findings, "pads": [], "penalty": penalty, "legacy": legacy}
    if zero:
        add("fail", 20, f"pads with no size: {_some(zero)}")
    touching = _touching_pads(text)
    if touching:
        add("fail", 40, f"pads of different numbers touch or sit closer than 0.1 mm: {_some(touching)}; the land shorts them")
    else:
        tight = _touching_pads(text, floor=0.127)
        if tight:
            add("warn", 3, f"pads closer than JLC's 0.127 mm two-layer spacing: {_some(tight)}; the fab may query it")
    ringless = 0
    for pad in _iter_tagged(text, "pad"):
        if _PAD_BLOCK_HEAD.match(pad):
            sz = _PAD_SIZE.search(pad)
            dr = _DRILL.search(pad)
            if sz and dr and float(dr.group(1)) + 1e-6 >= min(float(sz.group(1)), float(sz.group(2))):
                ringless += 1
    if ringless:
        add("fail", 20, f"{ringless} plated hole(s) with no annular ring: KiCad DRC rejects them; mounting holes want np_thru_hole (pcbc fetch repairs this)")
    if _graphics_bbox(text, "CrtYd") is None:
        add("warn", 10, "no courtyard: placement cannot keep parts apart")
    if _graphics_bbox(text, ".Fab") is None:
        add("info", 3, "no fabrication outline (EasyEDA draws the body on the courtyard)")
    crt = _graphics_bbox(text, "CrtYd")
    pb = _pads_bbox(text)
    if crt is not None and pb is not None:
        out = max(crt[0] - pb[0], crt[1] - pb[1], pb[2] - crt[2], pb[3] - crt[3])
        if out > 0.05:
            add("info", 2, f"pads reach {out:.2f} mm outside the courtyard (EasyEDA draws the body, not the land); pcbc keeps parts off the pads anyway")
    if "SilkS" not in text:
        add("info", 5, "no silkscreen")
    if not _MODEL.search(text):
        add("info", 5, "no 3D model")
    if "(attr " not in text:
        add("info", 5, "no smd/through_hole attribute")
    return {
        "findings": findings,
        "pads": pads,
        "penalty": penalty,
        "legacy": legacy,
        "smd": smd,
        "th": th,
        "body_mm": body_box(text),
    }


_PAD_AT_RE = re.compile(r"\(at\s+([0-9.+-]+)\s+([0-9.+-]+)(?:\s+([0-9.+-]+))?\)")


def _touching_pads(text: str, floor: float = 0.1) -> list[str]:
    """Pairs of pads (different numbers) whose copper is closer than the fab floor. Axis-aligned; rotated pads use their AABB."""
    import itertools
    import math

    from .css import rotate_local_bounds

    boxes: list[tuple[str, tuple[float, float, float, float]]] = []
    for pad in _iter_tagged(text, "pad"):
        m = _PAD_NUM.match(pad)
        at = _PAD_AT_RE.search(pad)
        sz = _PAD_SIZE.search(pad)
        if not m or not m.group(1) or not at or not sz:
            continue
        w, h = float(sz.group(1)) / 2, float(sz.group(2)) / 2
        x0, y0, x1, y1 = rotate_local_bounds(-w, -h, w, h, float(at.group(3) or 0))
        x, y = float(at.group(1)), float(at.group(2))
        boxes.append((m.group(1), (x + x0, y + y0, x + x1, y + y1)))
    out: list[str] = []
    for (na, a), (nb, b) in itertools.combinations(boxes, 2):
        if na == nb:
            continue
        dx = max(b[0] - a[2], a[0] - b[2], 0.0)
        dy = max(b[1] - a[3], a[1] - b[3], 0.0)
        if math.hypot(dx, dy) < floor - 1e-9:
            out.append(f"{na}/{nb}")
    return out


def body_box(text: str) -> tuple[float, float] | None:
    """Body size from the fab outline, else the courtyard (what EasyEDA draws the body on)."""
    for layer in (".Fab", "CrtYd"):
        box = _graphics_bbox(text, layer)
        if box is not None:
            w, h = box_size_mm(box)
            if w and h:
                return (round(w, 2), round(h, 2))
    return None


def score_part(path: Path, *, symbol: str | None = None, footprint: str | None = None) -> dict:
    """Score a part dir (or part.py / .kicad_sym); cross-check symbol pins against footprint pads."""
    path = Path(path)
    if path.is_file() and path.suffix == ".py":
        path = path.parent
    if path.is_file():
        pkg = path.parent
        symbol = symbol or (path.name if path.suffix == ".kicad_sym" else None)
        footprint = footprint or (path.name if path.suffix == ".kicad_mod" else None)
    else:
        pkg = path
    sym_path = _pick(pkg, symbol, "*.kicad_sym")
    mod_path = _pick(pkg, footprint, "*.kicad_mod")
    findings: list[tuple[str, str]] = []
    penalty = 0
    sym_pins: list[dict] = []
    pads: list[str] = []
    if sym_path is None:
        findings.append(("fail", f"no .kicad_sym in {pkg}"))
        penalty += 100
    else:
        s = score_symbol(sym_path.read_text())
        findings += s["findings"]
        penalty += s["penalty"]
        sym_pins = s["pins"]
    if mod_path is None:
        findings.append(("fail", f"no .kicad_mod in {pkg}"))
        penalty += 100
    else:
        f = score_footprint(mod_path.read_text())
        findings += f["findings"]
        penalty += f["penalty"]
        pads = f["pads"]
    if sym_pins and pads:
        pad_set = {p for p in pads if p}
        pin_set = {p["number"] for p in sym_pins}
        missing = sorted(pin_set - pad_set, key=_pin_sort_key)
        if missing:
            findings.append(("fail", f"symbol pins with no pad in the footprint: {_some(missing)}; the netlist would drop them"))
            penalty += 40
        extra = sorted(pad_set - pin_set, key=_pin_sort_key)
        if extra:
            findings.append(("warn", f"footprint pads with no symbol pin: {_some(extra)}; a thermal pad? pcbc leaves them unconnected"))
            penalty += 10
    part_py = pkg / "part.py"
    if part_py.exists():
        m = re.search(r"body_mm\s*=\s*\(\s*([0-9.]+)\s*,\s*([0-9.]+)\s*\)", part_py.read_text())
        outline = body_box(mod_path.read_text()) if mod_path is not None else None
        if m and outline:
            fw, fh = outline
            bw, bh = float(m.group(1)), float(m.group(2))
            tol = 0.6
            same = (abs(fw - bw) <= tol and abs(fh - bh) <= tol) or (abs(fw - bh) <= tol and abs(fh - bw) <= tol)
            if not same:
                findings.append(("warn", f"part.py body_mm ({bw:g} x {bh:g}) is not the footprint's outline ({fw:g} x {fh:g}); wrong land or wrong datasheet"))
                penalty += 10
    score = max(0, 100 - penalty)
    grade = "good" if score >= GOOD else ("usable" if score >= USABLE else "bad")
    order = {"fail": 0, "warn": 1, "info": 2}
    findings.sort(key=lambda f: (order.get(f[0], 3), f[1]))
    return {
        "dir": str(pkg),
        "symbol": sym_path.name if sym_path else None,
        "footprint": mod_path.name if mod_path else None,
        "pins": len(sym_pins),
        "pads": len(pads),
        "score": score,
        "grade": grade,
        "findings": findings,
    }


def format_score(report: dict) -> str:
    head = f"{report['dir']}: {report['grade']} ({report['score']}/100), {report['pins']} pins / {report['pads']} pads"
    lines = [head]
    for sev, msg in report["findings"]:
        lines.append(f"  {sev:<4} {msg}")
    return "\n".join(lines)


def _pick(pkg: Path, name: str | None, pattern: str) -> Path | None:
    if name:
        p = pkg / name
        return p if p.exists() else None
    found = sorted(pkg.glob(pattern))
    return found[0] if len(found) == 1 else None


def _off_grid(v: float) -> bool:
    return abs(v / GRID - round(v / GRID)) > 1e-3


def _some(items: list[str], n: int = 6) -> str:
    return ", ".join(items[:n]) + (", ..." if len(items) > n else "")


def _too_close(pins: list[dict]) -> list[str]:
    """Pairs on one edge (same rot, same line) nearer than 2.54 mm."""
    out: list[str] = []
    by_edge: dict[tuple[float, float], list[dict]] = {}
    for p in pins:
        # Horizontal pins (rot 0/180) sit on a vertical edge: same x, spread along y.
        key = (p["rot"] % 360, round(p["y"] if p["rot"] % 180 == 90 else p["x"], 2))
        by_edge.setdefault(key, []).append(p)
    for (rot, _), group in by_edge.items():
        axis = "x" if rot % 180 == 90 else "y"
        group = sorted(group, key=lambda p: p[axis])
        for a, b in zip(group, group[1:]):
            if 0 < abs(b[axis] - a[axis]) < 2.54 - 1e-6:
                out.append(f"{a['number']}/{b['number']}")
    return out

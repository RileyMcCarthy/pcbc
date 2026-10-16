"""The schematic sheet cut into crops a phone can read with no JavaScript: the static review page's schematic.

The static page (review.render_static_html) shows the sheet as one picture the width of the screen. On a 375 px phone
that is 343 CSS px for node's 304 mm sheet, so its 1.27 mm text is 1.4 CSS px tall: unreadable until the reader
pinches to 6x and pans. The page runs no script, so it cannot zoom for the reader. It carries the whole sheet as an
overview, with the crops marked on it, and then the sheet again in crops, each drawn the width of the phone at a
scale where the sheet's smallest text is TEXT_PX tall.

- **Scale.** A crop is `PHONE_PX * h / TEXT_PX` mm wide, `h` being the smallest text height on the sheet (KiCad's
  SVG gives each text a `font-size` of 4/3 of its height: 1.6933 for KiCad's 1.27 mm). A sheet no wider than that
  is readable whole and is not cut.
- **Every text whole in one crop.** Neighbouring crops overlap by the longest text's extent (plus a margin), so any
  text shorter than the overlap lies wholly inside at least one crop. A text longer than half a crop cannot be
  guaranteed (none on the example sheets is); `cut` reports such texts as `long_texts`.
- **Small pictures.** A crop carries only the drawing elements that reach into it (a stroked text is one element), so
  the crops together are not the sheet times their number. An element whose extent pcbc cannot read (a transform it
  does not know) goes into every crop.
- **Empty crops are left out.** Their cells stay unlabelled on the overview.
"""

from __future__ import annotations

import math
import re
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field

__all__ = ["PHONE_PX", "TEXT_PX", "TILE_ASPECT", "Cut", "SheetText", "cut", "sheet_texts"]

PHONE_PX = 341.0
"""The width a crop is drawn at on a 375 px phone: 16 px of padding either side and a 1 px border."""
TEXT_PX = 8.0
"""The height, in CSS px on that phone, the sheet's smallest text gets in a crop (a 1.27 mm text is a capital letter's
height; 8 px is about an 11 px font's capitals)."""
TILE_ASPECT = 1.25
"""A crop's height over its width: a crop is one screen of a phone held upright."""
FONT_TO_HEIGHT = 0.75
"""KiCad's SVG plotter writes a text's `font-size` as 4/3 of its height (1.6933 for 1.27 mm; measured on the example
sheets' stroked glyphs, a capital spans 1.27 mm)."""

_SVG = "http://www.w3.org/2000/svg"
for _prefix, _uri in (("", _SVG), ("xlink", "http://www.w3.org/1999/xlink"), ("inkscape", "http://www.inkscape.org/namespaces/inkscape")):
    ET.register_namespace(_prefix, _uri)

Box = tuple[float, float, float, float]  # x0, y0, x1, y1 in sheet mm
_NUM = re.compile(r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?")
_CMD = re.compile(r"[MmLlHhVvCcSsQqTtAaZz]")
_IDENTITY = re.compile(r"^\s*translate\(\s*0[\s,]+0\s*\)\s*scale\(\s*1[\s,]+1\s*\)\s*$")


@dataclass(frozen=True)
class SheetText:
    text: str
    box: Box
    height_mm: float


@dataclass
class Cut:
    overview: str
    """The whole sheet with every crop's cell outlined and labelled."""
    tiles: list[tuple[str, str, Box]] = field(default_factory=list)
    """(label, SVG, box) of each crop that draws something, row by row (A1, A2, ..., B1, ...)."""
    tile_mm: tuple[float, float] = (0.0, 0.0)
    overlap_mm: tuple[float, float] = (0.0, 0.0)
    text_mm: float = 0.0
    """The smallest text height on the sheet."""
    long_texts: list[str] = field(default_factory=list)


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _path_box(d: str) -> Box | None:
    """The extent of a path's `d`: every point it passes, an arc widened by its radius."""
    xs: list[float] = []
    ys: list[float] = []
    x = y = 0.0
    tokens = re.findall(r"[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?", d)
    i, cmd = 0, None
    while i < len(tokens):
        t = tokens[i]
        if _CMD.fullmatch(t):
            cmd = t
            i += 1
            if cmd in "Zz":
                continue
            continue
        if cmd is None:
            return None
        rel = cmd.islower()
        c = cmd.upper()
        n = {"M": 2, "L": 2, "T": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "A": 7}.get(c)
        if n is None or i + n > len(tokens):
            return None
        try:
            v = [float(tokens[i + k]) for k in range(n)]
        except ValueError:
            return None
        i += n
        if c == "H":
            x = x + v[0] if rel else v[0]
        elif c == "V":
            y = y + v[0] if rel else v[0]
        elif c == "A":
            r = max(abs(v[0]), abs(v[1]))
            nx, ny = (x + v[5], y + v[6]) if rel else (v[5], v[6])
            xs += [x - r, x + r, nx - r, nx + r]
            ys += [y - r, y + r, ny - r, ny + r]
            x, y = nx, ny
        else:
            pts = [(v[k], v[k + 1]) for k in range(0, n, 2)]
            for px, py in pts:
                xs.append(x + px if rel else px)
                ys.append(y + py if rel else py)
            x, y = xs[-1], ys[-1]
        xs.append(x)
        ys.append(y)
        if c == "M":
            cmd = "l" if rel else "L"
    if not xs:
        return None
    return (min(xs), min(ys), max(xs), max(ys))


def _union(boxes) -> Box | None:
    boxes = [b for b in boxes if b is not None]
    if not boxes:
        return None
    return (min(b[0] for b in boxes), min(b[1] for b in boxes), max(b[2] for b in boxes), max(b[3] for b in boxes))


def _f(e: ET.Element, name: str) -> float:
    return float(e.get(name) or 0.0)


_EVERYWHERE = "everywhere"


def _extent(e: ET.Element) -> Box | str | None:
    """The sheet area an element draws on: a box, `_EVERYWHERE` when pcbc cannot tell, None when it draws nothing."""
    tag = _local(e.tag)
    if tag in ("title", "desc", "metadata", "defs", "style"):
        return None
    tf = e.get("transform")
    if tf and tag != "text" and not _IDENTITY.match(tf):
        return _EVERYWHERE
    if tag == "g":
        parts = [_extent(c) for c in e]
        if any(p == _EVERYWHERE for p in parts):
            return _EVERYWHERE
        return _union(parts)
    if tag == "path":
        return _path_box(e.get("d") or "") or _EVERYWHERE
    if tag == "circle":
        cx, cy, r = _f(e, "cx"), _f(e, "cy"), _f(e, "r")
        return (cx - r, cy - r, cx + r, cy + r)
    if tag == "ellipse":
        cx, cy, rx, ry = _f(e, "cx"), _f(e, "cy"), _f(e, "rx"), _f(e, "ry")
        return (cx - rx, cy - ry, cx + rx, cy + ry)
    if tag == "rect":
        x, y, w, h = _f(e, "x"), _f(e, "y"), _f(e, "width"), _f(e, "height")
        return (min(x, x + w), min(y, y + h), max(x, x + w), max(y, y + h))
    if tag == "line":
        return (min(_f(e, "x1"), _f(e, "x2")), min(_f(e, "y1"), _f(e, "y2")), max(_f(e, "x1"), _f(e, "x2")), max(_f(e, "y1"), _f(e, "y2")))
    if tag in ("polyline", "polygon"):
        v = [float(n) for n in _NUM.findall(e.get("points") or "")]
        if len(v) < 2:
            return None
        return (min(v[0::2]), min(v[1::2]), max(v[0::2]), max(v[1::2]))
    if tag == "text":
        # KiCad's searchable copy of a stroked text (opacity 0). Turned or not, it lies within its length of its anchor.
        x, y = _f(e, "x"), _f(e, "y")
        r = _f(e, "textLength") + _f(e, "font-size")
        return (x - r, y - r, x + r, y + r)
    return _EVERYWHERE


def _is_unit(e: ET.Element) -> bool:
    """An element kept or dropped whole: a leaf, or a stroked text (KiCad's `<g class="stroked-text">`)."""
    return len(e) == 0 or (_local(e.tag) == "g" and "stroked-text" in (e.get("class") or ""))


def _root_and_view(svg: str) -> tuple[ET.Element, Box]:
    root = ET.fromstring(re.sub(r"^\s*<\?xml[^>]*\?>\s*(<!DOCTYPE[^>]*>)?", "", svg.lstrip("﻿"), flags=re.S))
    vb = [float(n) for n in _NUM.findall(root.get("viewBox") or "")]
    if len(vb) != 4:
        raise ValueError("the sheet SVG has no viewBox")
    return root, (vb[0], vb[1], vb[0] + vb[2], vb[1] + vb[3])


def sheet_texts(svg: str) -> list[SheetText]:
    """Every text the sheet draws: its string (KiCad's `<desc>`), the box of its strokes, and its height (from the
    searchable `<text>` KiCad writes just before it, inside a `<g transform="rotate(...)">` when the text is turned)."""
    root, _ = _root_and_view(svg)
    out: list[SheetText] = []

    def walk(e: ET.Element) -> None:
        last_size = None
        for c in e:
            tag = _local(c.tag)
            if tag == "text":
                last_size = float(c.get("font-size") or 0.0) or None
            elif tag == "g" and "stroked-text" in (c.get("class") or ""):
                box = _union(_path_box(p.get("d") or "") for p in c.iter() if _local(p.tag) == "path")
                desc = next((d.text or "" for d in c if _local(d.tag) == "desc"), "")
                if box is not None:
                    out.append(SheetText(desc, box, (last_size or 0.0) * FONT_TO_HEIGHT))
                last_size = None
            elif len(c):
                # A turned text's searchable copy sits in its own `<g transform="rotate(...)">` before its strokes.
                inner = [x for x in c.iter() if _local(x.tag) == "text"]
                if inner and not any("stroked-text" in (x.get("class") or "") for x in c.iter()):
                    last_size = float(inner[-1].get("font-size") or 0.0) or None
                else:
                    walk(c)

    walk(root)
    return out


def _compact(root: ET.Element) -> None:
    """Each stroked text's segments as one path: KiCad writes every stroke of a glyph as its own
    `<path d="Ma b\nLc d\n" />`, about 40 bytes a segment, and a sheet is mostly text. Joined into one path, a segment
    that starts where the last one ended continues it (`L`), any other starts a new subpath (`M`); with KiCad's round
    caps and joins that draws the same strokes."""
    for g in root.iter():
        if _local(g.tag) != "g" or "stroked-text" not in (g.get("class") or ""):
            continue
        paths = [c for c in g if _local(c.tag) == "path"]
        if len(paths) < 2 or any(set(c.attrib) - {"d"} for c in paths):
            continue
        parts: list[str] = []
        end = None
        ok = True
        for c in paths:
            m = re.fullmatch(r"\s*M\s*([-0-9.eE+]+)[\s,]+([-0-9.eE+]+)\s*L\s*([-0-9.eE+]+)[\s,]+([-0-9.eE+]+)\s*", c.get("d") or "")
            if not m:
                ok = False
                break
            a, b = (m.group(1), m.group(2)), (m.group(3), m.group(4))
            parts.append(f"{b[0]} {b[1]}" if a == end else f"M{a[0]} {a[1]}L{b[0]} {b[1]}")
            end = b
        if not ok:
            continue
        first = paths[0]
        for c in paths[1:]:
            g.remove(c)
        first.set("d", " ".join(parts))
        first.tail = "\n"


def _filtered(e: ET.Element, box: Box, extents: dict[int, Box | str | None]) -> tuple[ET.Element | None, bool]:
    """(a copy of `e` holding only what reaches into `box`, whether it draws anything there). Kept leaves are shared,
    not copied; a group that draws nothing in `box` is (None, False)."""
    if _is_unit(e):
        ext = extents[id(e)]
        if ext is None:
            return (e if _local(e.tag) in ("title", "desc") else None), False
        if ext == _EVERYWHERE:
            return e, True
        x0, y0, x1, y1 = ext
        hit = x1 >= box[0] and x0 <= box[2] and y1 >= box[1] and y0 <= box[3]
        return (e, True) if hit else (None, False)
    kept, draws = [], False
    for c in e:
        k, d = _filtered(c, box, extents)
        if k is not None:
            kept.append(k)
            draws = draws or d
    if not draws:
        return None, False
    new = ET.Element(e.tag, dict(e.attrib))
    new.text, new.tail = e.text, e.tail
    new.extend(kept)
    return new, True


def _spans(lo: float, hi: float, size: float, overlap: float) -> list[tuple[float, float]]:
    """Intervals of `size` covering [lo, hi], neighbours overlapping by at least `overlap`, evenly spread."""
    length = hi - lo
    if length <= size:
        return [(lo, hi)]
    n = math.ceil((length - overlap) / (size - overlap))
    step = (length - size) / (n - 1)
    return [(lo + i * step, lo + i * step + size) for i in range(n)]


def _label(row: int, col: int) -> str:
    letters = ""
    row += 1
    while row:
        row, rem = divmod(row - 1, 26)
        letters = chr(65 + rem) + letters
    return f"{letters}{col + 1}"


def _set_view(svg_root: ET.Element, box: Box, px_per_mm: float = 10.0) -> None:
    w, h = box[2] - box[0], box[3] - box[1]
    svg_root.set("viewBox", f"{box[0]:.3f} {box[1]:.3f} {w:.3f} {h:.3f}")
    svg_root.set("width", f"{w * px_per_mm:.0f}px")
    svg_root.set("height", f"{h * px_per_mm:.0f}px")


def _text(root: ET.Element) -> str:
    return ET.tostring(root, encoding="unicode")


def cut(svg: str, *, phone_px: float = PHONE_PX, text_px: float = TEXT_PX, aspect: float = TILE_ASPECT) -> Cut:
    """The overview and the crops of a KiCad schematic SVG (see the module's docstring)."""
    root, view = _root_and_view(svg)
    texts = sheet_texts(svg)
    _compact(root)
    heights = [t.height_mm for t in texts if t.height_mm > 0]
    text_mm = min(heights) if heights else 1.27
    tile_w = phone_px * text_mm / text_px
    tile_h = tile_w * aspect
    vw, vh = view[2] - view[0], view[3] - view[1]
    if vw <= tile_w:
        # Drawn the width of the phone, the whole sheet is already at least this scale.
        return Cut(overview=svg, tiles=[], tile_mm=(vw, vh), overlap_mm=(0.0, 0.0), text_mm=text_mm)
    longest_x = max((t.box[2] - t.box[0] for t in texts), default=0.0) + 1.0
    longest_y = max((t.box[3] - t.box[1] for t in texts), default=0.0) + 1.0
    ox, oy = min(longest_x, tile_w / 2), min(longest_y, tile_h / 2)
    long_texts = [t.text for t in texts if t.box[2] - t.box[0] > ox or t.box[3] - t.box[1] > oy]
    cols = _spans(view[0], view[2], tile_w, ox)
    rows = _spans(view[1], view[3], tile_h, oy)

    extents: dict[int, Box | str | None] = {}

    def measure(e: ET.Element) -> None:
        if _is_unit(e):
            extents[id(e)] = _extent(e)
        else:
            for c in e:
                measure(c)

    measure(root)

    tiles: list[tuple[str, str, Box]] = []
    cells: list[tuple[str, Box]] = []

    def mids(spans: list[tuple[float, float]]) -> list[float]:
        return [(spans[i][1] + spans[i + 1][0]) / 2 for i in range(len(spans) - 1)]

    xm, ym = mids(cols), mids(rows)
    for r, (y0, y1) in enumerate(rows):
        for c, (x0, x1) in enumerate(cols):
            box = (x0, y0, x1, y1)
            picked = [_filtered(ch, box, extents) for ch in root]
            if not any(d for _, d in picked):
                continue
            kids = [k for k, _ in picked if k is not None]
            label = _label(r, c)
            tile = ET.Element(root.tag, dict(root.attrib))
            tile.text = root.text
            tile.extend(kids)
            _set_view(tile, box)
            tiles.append((label, _text(tile), box))
            cells.append((label, (xm[c - 1] if c else view[0], ym[r - 1] if r else view[1], xm[c] if c < len(xm) else view[2], ym[r] if r < len(ym) else view[3])))

    # The overview: the sheet with each crop's cell (the part of the sheet that crop is the nearest for) outlined and
    # labelled, the label about 12 CSS px tall and the line about 1.5 px wide on the phone.
    mm_per_px = vw / phone_px
    stroke, size = 1.5 * mm_per_px, 12.0 * mm_per_px
    marks = ET.SubElement(root, f"{{{_SVG}}}g", {"fill": "none", "stroke": "#c0631a", "stroke-width": f"{stroke:.3f}", "stroke-opacity": "0.55"})
    for label, (x0, y0, x1, y1) in cells:
        ET.SubElement(marks, f"{{{_SVG}}}rect", {"x": f"{x0:.3f}", "y": f"{y0:.3f}", "width": f"{x1 - x0:.3f}", "height": f"{y1 - y0:.3f}"})
        t = ET.SubElement(marks, f"{{{_SVG}}}text", {
            "x": f"{x0 + size * 0.3:.3f}", "y": f"{y0 + size * 1.05:.3f}", "font-size": f"{size:.3f}", "font-family": "sans-serif",
            "font-weight": "bold", "fill": "#c0631a", "fill-opacity": "1", "stroke": "#f4f0e4", "stroke-width": f"{size * 0.18:.3f}",
            "stroke-opacity": "1", "paint-order": "stroke",
        })
        t.text = label
    return Cut(overview=_text(root), tiles=tiles, tile_mm=(tile_w, tile_h), overlap_mm=(ox, oy), text_mm=text_mm, long_texts=long_texts)

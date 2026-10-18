"""`pcbc tool show`: a PNG of the session scene, drawn from the scene items alone (no KiCad).

Every `route_scene.Item` is a `route_geom.Shape` (a hull plus a radius), drawn as such: the board edge,
copper coloured **by net** (one colour per net, listed in a legend and in the result; the named net bright,
the rest faded), F.Cu filled and the other layers outlined, keepouts hatched, every part's reference at its
pose, ratsnest lines for the named net's open links, the last failure's or `blockers`' items outlined and
numbered as in their JSON, and a 1 mm grid with labelled coordinates so a waypoint can be read off the
picture. The picture helps a judgement; no fact depends on it (`docs/direction.md` §7).
"""

from __future__ import annotations

import math
from pathlib import Path

LAYER_RGB = {"F.Cu": (200, 52, 52), "B.Cu": (52, 92, 210), "In1.Cu": (40, 160, 70), "In2.Cu": (190, 150, 30)}


def _rgb(layer: str, bright: bool) -> tuple:
    c = LAYER_RGB.get(layer, (140, 140, 140))
    if bright:
        return c
    return tuple(int(v * 0.35 + 255 * 0.65) for v in c)


def net_rgb(nets) -> dict:
    """One colour per net, spread round the hue circle in name order (a no-net item is grey)."""
    import colorsys

    names = sorted({n for n in nets if n})
    out = {}
    for k, n in enumerate(names):
        h = (k * 0.61803398875) % 1.0  # the golden-angle step keeps neighbours in name order apart
        r, g, b = colorsys.hsv_to_rgb(h, 0.75, 0.85)
        out[n] = (int(r * 255), int(g * 255), int(b * 255))
    return out


def _fade(c: tuple, bright: bool) -> tuple:
    return c if bright else tuple(int(v * 0.4 + 255 * 0.6) for v in c)


def _region(ctx, what: str):
    """(box, the net named or None, the link's two ends or None)."""
    sc = ctx.scene
    if what.count(",") == 3 and ":" not in what:
        x0, y0, x1, y1 = (float(v) for v in what.split(","))
        return (min(x0, x1), min(y0, y1), max(x0, x1), max(y0, y1)), None, None
    net = what.split(":", 1)[0].split("#", 1)[0]
    ends = None
    if ":" in what or "#" in what:
        from .tool import resolve_links

        v, links = resolve_links(ctx, what)
        i, j, _lk = links[0]
        ends = (v.terms[i].item.at(), v.terms[j].item.at())
        pts = list(ends)
    else:
        pts = [it.at() for it in sc.pads_of(net)]
    if not pts:
        b = sc.outline
        return b, net, ends
    xs, ys = [p[0] for p in pts], [p[1] for p in pts]
    return (min(xs) - 3.0, min(ys) - 3.0, max(xs) + 3.0, max(ys) + 3.0), net, ends


def draw(ctx, what: str, *, layers=None, px: int = 40, out: Path) -> dict:
    from PIL import Image, ImageDraw

    from .tool import _net_view, open_list

    sc = ctx.scene
    box, net, ends = _region(ctx, what)
    x0, y0, x1, y1 = box
    ox = sc.outline
    x0, y0, x1, y1 = max(x0, ox[0] - 1.0), max(y0, ox[1] - 1.0), min(x1, ox[2] + 1.0), min(y1, ox[3] + 1.0)
    pad_px = 30
    W = int((x1 - x0) * px) + 2 * pad_px
    H = int((y1 - y0) * px) + 2 * pad_px
    scale = min(1.0, 4000.0 / max(W, H))
    px = px * scale
    W, H = int((x1 - x0) * px) + 2 * pad_px, int((y1 - y0) * px) + 2 * pad_px + 20
    img = Image.new("RGB", (W, H), (255, 255, 255))
    d = ImageDraw.Draw(img, "RGBA")

    def P(p):
        return (pad_px + (p[0] - x0) * px, pad_px + (p[1] - y0) * px)

    # grid
    step = 1.0 if (x1 - x0) <= 40 else 5.0
    gx = math.floor(x0)
    while gx <= x1:
        a, b = P((gx, y0)), P((gx, y1))
        d.line([a, b], fill=(225, 225, 225) if gx % 5 else (195, 195, 195), width=1)
        d.text((a[0] + 1, 2), f"{gx:g}", fill=(120, 120, 120))
        gx += step
    gy = math.floor(y0)
    while gy <= y1:
        a, b = P((x0, gy)), P((x1, gy))
        d.line([a, b], fill=(225, 225, 225) if gy % 5 else (195, 195, 195), width=1)
        d.text((2, a[1] + 1), f"{gy:g}", fill=(120, 120, 120))
        gy += step
    # the routing outline (the board edge inset by the edge clearance)
    d.rectangle([P((ox[0], ox[1])), P((ox[2], ox[3]))], outline=(30, 30, 30), width=2)
    want = tuple(layers) if layers else tuple(sc.layers)
    order = list(reversed([L for L in sc.layers if L in want]))

    def shape(sh, fill, outline=None, width=1):
        if sh is None:
            return
        pts = [P(p) for p in sh.pts]
        r = sh.r * px
        if len(pts) >= 3:
            d.polygon(pts, fill=fill, outline=outline)
        for k in range(len(pts)):
            a, b = pts[k], pts[(k + 1) % len(pts)]
            if len(pts) == 1:
                break
            if r > 0:
                d.line([a, b], fill=fill, width=max(1, int(2 * r)))
            if len(pts) == 2:
                break
        for p in pts:
            if r > 0:
                d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=fill)
            elif len(pts) == 1:
                d.ellipse([p[0] - 1, p[1] - 1, p[0] + 1, p[1] + 1], fill=fill)

    colour = net_rgb(it.net for it in sc.items if it.kind in ("pad", "track", "via"))
    drawn: set = set()

    def outline_shape(sh, col, width=2):
        """A shape's outline only (a B.Cu or inner-layer piece): its hull plus radius, stroked."""
        pts = [P(p) for p in sh.pts]
        r = sh.r * px
        if len(pts) == 1:
            p = pts[0]
            d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], outline=col, width=width)
            return
        if len(pts) == 2 and r > 0:
            (ax, ay), (bx, by) = pts
            ln = math.hypot(bx - ax, by - ay) or 1.0
            nx, ny = -(by - ay) / ln * r, (bx - ax) / ln * r
            d.line([(ax + nx, ay + ny), (bx + nx, by + ny)], fill=col, width=width)
            d.line([(ax - nx, ay - ny), (bx - nx, by - ny)], fill=col, width=width)
            for p in pts:
                d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], outline=col, width=width)
            return
        d.polygon(pts, outline=col)

    for L in order:
        top = L == "F.Cu"
        for it in sc.items:
            if L not in it.layers or it.copper is None:
                continue
            b = it.box()
            if b[2] < x0 or b[0] > x1 or b[3] < y0 or b[1] > y1:
                continue
            bright = (net is not None and it.net == net) or net is None
            base = colour.get(it.net, (150, 150, 150))
            if it.kind in ("pad", "track", "via") and it.net:
                drawn.add(it.net)
            if it.kind == "pad":
                col = _fade(base, bright)
                if top or len(it.layers) > 1:
                    shape(it.copper, col + (255,))
                else:
                    outline_shape(it.copper, col + (255,))
            elif it.kind in ("track", "via"):
                h = ctx.handles.get(it.id, "")
                col = _fade(base, bright) + (235 if h.startswith("t") else 190,)
                if top or it.kind == "via":
                    shape(it.copper, col)
                else:
                    outline_shape(it.copper, col)
                if it.kind == "via" and it.hole is not None:
                    shape(it.hole, (255, 255, 255, 255))
            elif it.kind == "keepout":
                pts = [P(p) for p in it.copper.pts]
                if len(pts) >= 3:
                    d.polygon(pts, outline=(120, 0, 120))
                    bx = [min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts)]
                    k = bx[0]
                    while k < bx[2]:
                        d.line([(k, bx[1]), (min(bx[2], k + (bx[3] - bx[1])), bx[3])], fill=(150, 60, 150, 120))
                        k += 8
    # ratsnest of the named net's open links
    if net is not None:
        try:
            v = _net_view(ctx, net)
            for i, j, _lk in open_list(v):
                d.line([P(v.terms[i].item.at()), P(v.terms[j].item.at())], fill=(240, 160, 0, 255), width=2)
        except Exception:  # noqa: BLE001 - a picture never blocks a call
            pass
    if ends:
        for p in ends:
            q = P(p)
            d.ellipse([q[0] - 6, q[1] - 6, q[0] + 6, q[1] + 6], outline=(0, 160, 0), width=3)
    last = ctx.st.last or {}
    if last.get("net") == net or net is None:
        for k, row in enumerate(last.get("items") or ()):
            bx = row[:4]
            a, b = P((bx[0], bx[1])), P((bx[2], bx[3]))
            d.rectangle([a, b], outline=(0, 0, 0), width=2)
            d.text((a[0] + 2, a[1] + 2), str(k + 1), fill=(0, 0, 0))
        for pc in last.get("ideal") or ():
            if pc["kind"] == "seg":
                d.line([P(pc["a"]), P(pc["b"])], fill=(0, 170, 0, 200), width=max(1, int(pc["w"] * px)))
    # every part's reference at its pose (the footprint's origin), over the copper
    refs = []
    for pose in ctx.st.poses:
        x, y = pose.at
        if x0 <= x <= x1 and y0 <= y <= y1:
            q = P((x, y))
            d.text((q[0] + 3, q[1] - 12), pose.ref, fill=(0, 0, 0))
            d.ellipse([q[0] - 2, q[1] - 2, q[0] + 2, q[1] + 2], fill=(0, 0, 0))
            refs.append(pose.ref)
    # the legend: each net drawn, in its colour
    lx, ly = pad_px, H - pad_px + 6
    d.text((lx, ly), f"{ctx.st.name}: {what}  ({px:.0f} px/mm; F.Cu filled, other layers outlined; tool copper darker; ratsnest orange; numbered boxes: the last failure's or blockers' items)", fill=(0, 0, 0))
    legend = sorted(drawn)
    x = lx
    for n in legend:
        if x > W - 80:
            break
        d.rectangle([x, ly + 13, x + 9, ly + 22], fill=colour[n])
        d.text((x + 12, ly + 12), n, fill=(0, 0, 0))
        x += 18 + 7 * len(n)
    out = Path(out)
    out.parent.mkdir(parents=True, exist_ok=True)
    img.save(out)
    return {"png": str(out), "refs": sorted(refs), "nets": {n: "#%02x%02x%02x" % colour[n] for n in legend}}

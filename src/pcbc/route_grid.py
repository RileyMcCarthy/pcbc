"""The grid rules (owner, 2026-10-17), as one judge shared by the router and the emitted-board gate: two for copper
below, and every footprint origin on the 0.05 mm placement grid in 90 degree steps (`pcb_place.pose_grid_failures`).

1. **Every track segment is exactly 0, 45 or 90 degrees**, decided on integer nanometres (`off_axis`): a
   segment whose two deltas are neither zero nor equal in size is off-angle, however small the tilt. The
   router builds its copper from `route_geom.octile_path` and quantised lattice points, so its own copper
   is exact by construction; this is the check that construction holds on the board KiCad saved.
2. **A track enters a pad straight, along one of the pad's axes, through the pad's centre** (`entry_breach`):
   the part of a segment's centreline that lies inside a pad of its own net runs along the pad's x or y axis
   on the line through the pad's centre. Any jog is outside the pad. The centre is the pad item's
   (`route_scene.Item.at`, the centre of its box), the same point the router starts a pad's link from.

Pure functions of points and shapes: nothing here reads a board or a scene beyond what it is handed.
"""

from __future__ import annotations

import math
from typing import Iterable, Sequence

from .route_geom import Pt, Shape, _within, aabb, hull_dist2

ENTRY_EPS_MM = 1e-4
"""How much centreline inside a pad counts as entering it: a tenth of a micron. A corner placed exactly on a
pad's edge leaves its next leg with a zero-length overlap that the bisection in `_within` reports as a few
femtometres; that is not an entry."""

AXIS_TOL_NM = 1
"""How far (nm) a segment's line may pass from the pad's centre and still run through it: the pad centre is a
box midpoint quantised to the nanometre (`Item.at`), so one nanometre either way is the same point."""


def _nm(v: float) -> int:
    return int(round(v * 1e6))


def off_axis(a: Pt, b: Pt) -> bool:
    """Is the segment a -> b neither horizontal, vertical nor exactly diagonal, on integer nanometres?
    A zero-length segment has no angle and is not off-axis here (the emit refuses one elsewhere)."""
    dx, dy = _nm(b[0]) - _nm(a[0]), _nm(b[1]) - _nm(a[1])
    return not (dx == 0 or dy == 0 or abs(dx) == abs(dy))


def off_degrees(a: Pt, b: Pt) -> float:
    """How far the segment is from the nearest multiple of 45 degrees, for the error text."""
    ang = math.degrees(math.atan2(b[1] - a[1], b[0] - a[0])) % 45.0
    return min(ang, 45.0 - ang)


def inside(shape: Shape, p: Pt) -> bool:
    """Is the point inside (or on) the copper shape?"""
    return hull_dist2((p,), shape.pts) <= shape.r * shape.r + 1e-12


def _overlaps(box, a: Pt, b: Pt) -> bool:
    return not (max(a[0], b[0]) < box[0] or min(a[0], b[0]) > box[2] or max(a[1], b[1]) < box[1] or min(a[1], b[1]) > box[3])


def in_pad_mm(a: Pt, b: Pt, shape: Shape) -> float:
    """How many mm of the centreline a -> b lie inside `shape`."""
    if not _overlaps(aabb(shape), a, b):
        return 0.0
    iv = _within(a, b, shape, 0.0)
    if iv is None:
        return 0.0
    return (iv[1] - iv[0]) * math.dist(a, b)


def on_axis_through(a: Pt, b: Pt, centre: Pt, rot: float = 0.0) -> bool:
    """Does the line a -> b run along one of the pad's two axes (the pad turned by `rot` degrees) and through
    `centre`? Exact on nanometres for a pad turned by a multiple of 90 degrees."""
    ax, ay, bx, by, cx, cy = (_nm(v) for v in (a[0], a[1], b[0], b[1], centre[0], centre[1]))
    dx, dy = bx - ax, by - ay
    if dx == 0 and dy == 0:
        return True
    r = round(rot) % 90 if abs(rot - round(rot)) < 1e-9 else None
    if r == 0:
        if dy == 0:
            return abs(ay - cy) <= AXIS_TOL_NM
        if dx == 0:
            return abs(ax - cx) <= AXIS_TOL_NM
        return False
    # A pad turned by some other angle: its axes in floating point, its centre within the tolerance.
    th = math.radians(rot)
    L = math.hypot(dx, dy)
    for ux, uy in ((math.cos(th), math.sin(th)), (-math.sin(th), math.cos(th))):
        if abs(dx * uy - dy * ux) / L > 1e-9:
            continue
        if abs((cx - ax) * dy - (cy - ay) * dx) / L <= AXIS_TOL_NM:
            return True
    return False


def entry_pads(items: Iterable) -> tuple:
    """The pad items whose entries the rule judges: every pad primitive except one lying wholly inside another
    primitive of the same pad (same owner, same `(pad ...)` block). A USB-C shield pad is written as its copper
    polygon plus a 5 um anchor square at the pad's origin, inside the polygon; a stub through the polygon's
    centre passes 0.14 um beside the anchor's (c3_usb's J1.B1A12, 2026-10-17), and the anchor is not a pad
    anyone enters."""
    items = tuple(it for it in items if it.copper is not None)
    out = []
    for it in items:
        box = aabb(it.copper)
        inner = False
        for o in items:
            if o is it or o.owner != it.owner or getattr(o, "block", 0) != getattr(it, "block", 0):
                continue
            ob = aabb(o.copper)
            if ob[0] <= box[0] and ob[1] <= box[1] and ob[2] >= box[2] and ob[3] >= box[3] and (ob[2] - ob[0]) * (ob[3] - ob[1]) > (box[2] - box[0]) * (box[3] - box[1]):
                if all(inside(o.copper, q) for q in it.copper.pts):
                    inner = True
                    break
        if not inner:
            out.append(it)
    return tuple(out)


def entry_breach(pts: Sequence[Pt], pads: Iterable) -> tuple[int, object] | None:
    """The first (leg index, pad item) where the polyline `pts` enters a pad of `pads` (items of its own net
    and layer: `.copper` a `Shape`, `.at()` the centre) other than straight along a pad axis through the pad's
    centre; None when every entry is straight."""
    pads = tuple(pads)
    for k, (a, b) in enumerate(zip(pts, pts[1:])):
        if a == b:
            continue
        for it in pads:
            if it.copper is None:
                continue
            if in_pad_mm(a, b, it.copper) <= ENTRY_EPS_MM:
                continue
            if not on_axis_through(a, b, it.at()):
                return k, it
    return None


def entry_breaches(pts: Sequence[Pt], pads: Iterable) -> int:
    """How many legs of `pts` enter some pad of `pads` off its axes (the relaxer's comparison)."""
    pads = tuple(pads)
    n = 0
    for a, b in zip(pts, pts[1:]):
        if a == b:
            continue
        for it in pads:
            if it.copper is not None and in_pad_mm(a, b, it.copper) > ENTRY_EPS_MM and not on_axis_through(a, b, it.at()):
                n += 1
                break
    return n


def board_grid_failures(text: str, where_of=None, specs=()) -> list[str]:
    """The grid rules asked of an emitted board: one failure per footprint whose origin is off the 0.05 mm placement
    grid or turned off 90 degree steps (naming its `Place()` line when `specs` has one), and one per segment, naming its
    `layout.gen.py` (or `layout.core.py`) line when `where_of(uuid)` knows it, with the measured angle or the pad
    entered."""
    from .ampacity import board_pad_geoms
    from .gen import decompile
    from .pcb_place import pose_grid_failures
    from .route_scene import pad_items

    back = decompile(text)
    out: list[str] = [f"footprint {f}" if not f.startswith("layout.") else f for f in pose_grid_failures(back.poses, specs)]
    items = pad_items(board_pad_geoms(text), ("F.Cu", "B.Cu", "In1.Cu", "In2.Cu"))
    by_net: dict[str, list] = {}
    for it in items:
        if it.net:
            by_net.setdefault(it.net, []).append(it)
    for c in back.copper:
        if c.kind != "seg" or c.a is None or c.b is None:
            continue
        name = (where_of(c.uuid) if where_of else None) or f"segment {c.uuid}"
        got = seg_grid_failure(name, c.net, c.layer, c.a, c.b, by_net.get(c.net or "", ()))
        if got is not None:
            out.append(got)
    return out


def seg_grid_failure(name: str, net, layer: str, a: Pt, b: Pt, net_pads: Iterable) -> str | None:
    """The grid rules' failure of one track segment `a -> b` of `net` on `layer`, named `name`, or None: off 0/45/90
    degrees, or entering one of `net_pads` (the pad items of its net, any layer) other than straight along a pad axis
    through its centre. The one judge `board_grid_failures` asks of every segment of an emitted board and `pcbc tool`
    asks of the copper a call lays (`tool._judge`), so a call accepts no segment the build's gate fails."""
    what = f"{name}: Seg({net!r}, ({a[0]!r}, {a[1]!r}), ({b[0]!r}, {b[1]!r})) on {layer}"
    if off_axis(a, b):
        return f"{what} runs at {off_degrees(a, b):.3f} deg off the nearest multiple of 45 (dx {_nm(b[0]) - _nm(a[0])} nm, dy {_nm(b[1]) - _nm(a[1])} nm); every track segment is 0, 45 or 90 deg"
    mine = entry_pads(it for it in net_pads if layer in it.layers)
    got = entry_breach((a, b), mine)
    if got is None:
        return None
    it = got[1]
    cx, cy = it.at()
    return (
        f"{what} enters pad {it.owner} (centre ({cx!r}, {cy!r})) with {in_pad_mm(a, b, it.copper):.4f} mm of centreline inside it, "
        f"not along the pad's x or y axis through its centre; a track enters a pad straight through its centre and jogs outside it"
    )


def snap_octilinear(pts: Sequence[Pt]) -> tuple[Pt, ...]:
    """A polyline whose legs are octilinear up to rounding (an offset re-intersected in floating point, a cut
    interpolated along a diagonal) made exactly octilinear on nanometres: the first point kept, each later
    point re-projected onto the ray from the previous one along its leg's nearest 0/45/90 direction. Each point
    moves by at most a nanometre or so and no error accumulates, since every point is projected from its own
    computed position. A leg that rounds to nothing is dropped."""
    if not pts:
        return ()
    out = [(_nm(pts[0][0]), _nm(pts[0][1]))]
    for p in pts[1:]:
        px, py = _nm(p[0]), _nm(p[1])
        qx, qy = out[-1]
        dx, dy = px - qx, py - qy
        if dx == 0 and dy == 0:
            continue
        k = round(math.atan2(dy, dx) / (math.pi / 4)) % 8
        sx, sy = ((1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1))[k]
        if sx and sy:
            t = round((dx * sx + dy * sy) / 2)
            nxt = (qx + sx * t, qy + sy * t)
        elif sx:
            nxt = (px, qy)
        else:
            nxt = (qx, py)
        if nxt != out[-1]:
            out.append(nxt)
    return tuple((x / 1e6 if x else 0.0, y / 1e6 if y else 0.0) for x, y in out)

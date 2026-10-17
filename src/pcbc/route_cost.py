"""The native router: a cost field made only of derived numbers, searched on an octilinear lattice.

Started from the cost-field spike (`docs/direction.md` §5). The objective of every path is the net's
own cost, in millimetres of its own copper:

    cost(path) = length_mm
               + sum over corners of  pitch_mm * tan(theta / 2)        [the bend term]
               + vias * via_mm                                          [the layer term]

    pitch_mm = width_mm + clearance_mm                                  (both `constraints.Derived`)
    via_mm   = per_change * pi * (via_diameter / 2 + clearance)^2 / pitch_mm

The bend term is exact geometry: two octilinear paths offset by `pitch` differ in length at a corner of
turn theta by exactly `pitch * tan(theta/2)`, so a corner costs the copper it forces on the next track
in the same channel. The three octilinear turns use the exact values tan 22.5 = sqrt(2) - 1,
tan 45 = 1, tan 67.5 = sqrt(2) + 1 (`math.sqrt` is correctly rounded on every IEEE platform; `math.tan`
is not guaranteed to be), so two machines price a corner identically.

**`route_scene.blocked` is the only legality judge**, on every stub, every pulled run and every via;
the lattice (`Slack`) is a proposal. On top of `blocked`, a router run obeys three rules the scene
leaves to its callers: it may not run **along** a fanout lane (`lane_overrun`), a
via may not sit in a lane (`via_in_lane`) nor in an SMD pad of its own net (fab refuses via-in-pad on
a passive), and a via may not merge its antipad with a neighbour's in a plane it does not join
(`antipad_clash`).

Determinism: no wall clock, no randomness; the A* heap is ordered by `(f, g, seq)` with a monotonic
`seq`; the search budget is a count of node expansions; every coordinate goes through
`route_geom.q` once.
"""

from __future__ import annotations

import heapq
import math
from dataclasses import dataclass, field

from .route_emit import seg_piece, via_piece
from .route_geom import MICRO_MM, aabb, clears, clip_len_in_box, far_apart, hull_dist2, is_octilinear, octile_path, pts_box, qp, via_shape
from .route_grid import entry_breach, entry_pads, inside as _inside_shape
from .route_scene import _MAX_NEED, antipad_clash, blocked

DIRS = ((1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1))
SQ2 = math.sqrt(2.0)
TAN_HALF = {0: 0.0, 1: SQ2 - 1.0, 2: 1.0, 3: SQ2 + 1.0}
"""tan(theta/2) for an octilinear turn of k * 45 degrees, exactly (k = 4 is a U-turn: refused)."""
UTURN = 1e6
NECK_STEP_MM = 0.1
"""The pad neck's length is tried in these steps past the pad's edge, shortest first, up to
`constraints.PAD_NECK_MAX_MM` (decision 1)."""
BUDGET = 200000
"""Node expansions one A* search may make before it gives up (a count, never seconds)."""


REFUSED = {
    "spacing_w": "Constraint.spacing_w (3W/5W) says how far from an aggressor is preferred, but nothing compiles what a millimetre of encroachment is worth in millimetres of copper. Not priced.",
    "keep_away": "KeepAway.mm is a hard distance already inside ClearanceTable.between: a bound, not a cost.",
    "pair.skew_mm": "A budget on |len(DP)-len(DN)| with no compiled exchange rate against copper. Reported, not priced.",
    "pair.uncoupled_mm": "A budget on uncoupled run with no compiled price per millimetre. Reported, not priced.",
    "loop_mm2": "An area budget on a loop of two nets: not a property of one path's cost.",
    "reference / z_se / z_diff": "Reaches geometry as width_mm and gap_mm, which are priced; leaving the reference plane has no compiled price.",
    "airwire_max_mm": "A placement budget by its own docstring, never a routing cost.",
    "length_max_mm": "A bound KiCad checks (a length rule, severity warning); the router reports it, it does not price it.",
}


@dataclass(frozen=True)
class NetCost:
    """The compiled requirements of one net, as the terms of its cost and the bounds on its search."""

    net: str
    width_mm: float
    clearance_mm: float
    layers: tuple[str, ...]
    via_allowed: bool
    via_count_max: int | None
    via_dia: float
    via_drill: float
    via_per_change: int
    length_max_mm: float | None
    pair_partner: str | None = None
    pair_gap_mm: float | None = None
    pair_width_mm: float | None = None
    pair_skew_mm: float | None = None
    pair_uncoupled_mm: float | None = None
    prov: dict = field(default_factory=dict, compare=False)
    layer_widths: tuple[tuple[str, float], ...] = ()
    """The width per layer when it differs by layer (a current over a plane on one layer and none on
    the other, `docs/net-path-physics.md` §2); `()` when every layer has `width_mm`. Read through
    `width_on`: every router read of a width is the searched layer's (§4.2)."""
    link: str = field(default="", compare=False)
    """The `Link.key` this cost is for, or `""` for the net's own (off-path) links."""
    group: object = field(default=None, compare=False)
    """The `constraints.ViaGroup` a layer change of this link places (§4.3), or None for one via."""
    keep_away: tuple = field(default=(), compare=False)
    """The link's keep-aways (`constraints.KeepAway`), the net's plus its path's."""
    rule: object = field(default=None, compare=False)
    """The junction rule (`route_scene.JunctionRule`) a same-net item is judged by on a net whose paths
    carry a field or kind (§3.2), or None: same-net copper is never an obstacle."""

    def width_on(self, layer: str | None) -> float:
        if layer is not None:
            for lay, w in self.layer_widths:
                if lay == layer:
                    return w
        return self.width_mm

    def pitch_on(self, layer: str | None) -> float:
        return self.width_on(layer) + self.clearance_mm

    def turn_on(self, k: int, layer: str | None) -> float:
        if k >= 4:
            return UTURN
        return self.pitch_on(layer) * TAN_HALF[k]

    def bend_on(self, theta_deg: float, layer: str | None) -> float:
        if theta_deg <= 0.5:
            return 0.0
        k = theta_deg / 45.0
        if abs(k - round(k)) < 1e-6:
            return self.turn_on(int(round(k)), layer)
        if theta_deg >= 179.0:
            return UTURN
        return self.pitch_on(layer) * math.tan(math.radians(theta_deg) / 2.0)

    def via_mm_on(self, layer: str | None) -> float:
        """The layer term of one change: one via (or, with a group, `count` of them) displacing the
        channel copper of the layer it leaves."""
        if not self.via_allowed:
            return math.inf
        r = self.via_dia / 2.0 + self.clearance_mm
        n = self.group.count if self.group is not None else self.via_per_change
        return n * math.pi * r * r / self.pitch_on(layer)

    @property
    def pitch_mm(self) -> float:
        return self.width_mm + self.clearance_mm

    @property
    def via_mm(self) -> float:
        if not self.via_allowed:
            return math.inf
        r = self.via_dia / 2.0 + self.clearance_mm
        return self.via_per_change * math.pi * r * r / self.pitch_mm

    def turn_mm(self, k: int) -> float:
        """The bend term of a turn of k * 45 degrees (k in 0..4)."""
        if k >= 4:
            return UTURN
        return self.pitch_mm * TAN_HALF[k]

    def bend_mm(self, theta_deg: float) -> float:
        """The bend term of any turn, for a run that is not on the lattice (a pulled path is octilinear,
        so this lands on an exact `TAN_HALF` value; anything else is priced by the same identity)."""
        if theta_deg <= 0.5:
            return 0.0
        k = theta_deg / 45.0
        if abs(k - round(k)) < 1e-6:
            return self.turn_mm(int(round(k)))
        if theta_deg >= 179.0:
            return UTURN
        return self.pitch_mm * math.tan(math.radians(theta_deg) / 2.0)


def net_cost(cs, net: str) -> NetCost:
    """`NetCost` from the compiled constraint of `net`, or the Default class when no `NetReq` names it
    (KiCad gives such a net the Default net class and `ClearanceTable` falls back to it the same way)."""
    c = cs.by_net(net)
    if c is None:
        d = next(k for k in cs.classes if k.name == "Default")
        return NetCost(
            net=net, width_mm=d.track_width_mm, clearance_mm=d.clearance_mm, layers=tuple(cs.stackup.copper_layers()),
            via_allowed=True, via_count_max=None, via_dia=d.via_diameter_mm, via_drill=d.via_drill_mm, via_per_change=1,
            length_max_mm=None,
            prov={"width_mm": f"{d.track_width_mm} mm (class Default; no NetReq names {net})", "clearance_mm": f"{d.clearance_mm} mm (class Default)"},
        )
    return NetCost(
        net=net,
        width_mm=c.width_mm.value,
        clearance_mm=c.clearance_mm.value,
        layers=tuple(c.layers),
        via_allowed=c.via.allowed,
        via_count_max=c.via.count_max,
        via_dia=c.via.diameter_mm,
        via_drill=c.via.drill_mm,
        via_per_change=c.via.per_change,
        length_max_mm=c.length_max_mm.value if c.length_max_mm else None,
        pair_partner=c.pair.partner if c.pair else None,
        pair_gap_mm=c.pair.gap_mm.value if c.pair else None,
        pair_width_mm=c.pair.width_mm.value if c.pair else None,
        pair_skew_mm=c.pair.skew_mm.value if c.pair else None,
        pair_uncoupled_mm=c.pair.uncoupled_mm.value if c.pair else None,
        prov={"width_mm": c.width_mm.line(), "clearance_mm": c.clearance_mm.line(), "layers": f"{c.layers} (Constraint.layers)"},
        # A net carries no current of its own (docs/physics-subjects.md PR 3): one width, no via group;
        # a path's link brings its own through `link_nc`.
        keep_away=tuple(c.keep_away),
    )


def _layer_widths(base: float, widths) -> tuple[tuple[str, float], ...]:
    """`()` when every layer has `base` (so a net or a field-less link compares equal to today's)."""
    got = tuple((lay, d.value) for lay, d in widths)
    return got if any(abs(w - base) > 1e-12 for _lay, w in got) else ()


def link_cost(cs, net: str, pad_a: str, pad_b: str) -> NetCost:
    """The cost of one link (`docs/net-path-physics.md` §4.2): the link's width per layer, layers, vias
    allowed, via size (KD 13 of `docs/physics-subjects.md`), via group and keep-aways when `pad_a`-`pad_b`
    is a declared link of a path, else the net's (`net_cost`). Clearance and the via budget are the
    net's. A field-less link is `==` its net's cost."""
    base = net_cost(cs, net)
    if cs is None or not hasattr(cs, "link"):
        return base
    lk = cs.link(net, pad_a, pad_b)
    if lk is None:
        return base
    return link_nc(base, lk)


def link_nc(base: NetCost, lk) -> NetCost:
    """`base` (the net's) with `lk`'s numbers."""
    from dataclasses import replace as _replace

    first = lk.layers[0] if lk.layers else None
    w0 = lk.width_on(first) if first else base.width_mm
    prov = dict(base.prov)
    prov["link"] = f"{lk.key} ({lk.source})"
    if lk.layers_src:
        prov["layers"] = f"{lk.layers} ({lk.layers_src})"
    if lk.vias_src:
        prov["vias"] = lk.vias_src
    return _replace(
        base,
        width_mm=w0,
        layer_widths=_layer_widths(w0, lk.width),
        layers=tuple(lk.layers),
        via_allowed=lk.via.allowed,
        via_count_max=lk.via.count_max,
        via_dia=lk.via.diameter_mm,  # KD 13: a current link's own via size (docs/physics-subjects.md)
        via_drill=lk.via.drill_mm,
        via_per_change=lk.via.per_change,
        link=lk.key,
        group=lk.group,
        keep_away=tuple(lk.keep_away),
        prov=prov,
    )


# --- geometry helpers ------------------------------------------------------------------------------


def path_mm(pts) -> float:
    return math.fsum(math.dist(a, b) for a, b in zip(pts, pts[1:]))


def _dir8(a, b) -> int:
    dx, dy = b[0] - a[0], b[1] - a[1]
    sx = 0 if abs(dx) < 1e-9 else (1 if dx > 0 else -1)
    sy = 0 if abs(dy) < 1e-9 else (1 if dy > 0 else -1)
    try:
        return DIRS.index((sx, sy))
    except ValueError:
        return -1


def _turn_k(d0: int, d1: int) -> int:
    if d0 < 0 or d1 < 0:
        return 0
    k = abs(d0 - d1) % 8
    return min(k, 8 - k)


def _ang(a, b, c) -> float:
    v1 = (b[0] - a[0], b[1] - a[1])
    v2 = (c[0] - b[0], c[1] - b[1])
    l1, l2 = math.hypot(*v1), math.hypot(*v2)
    if l1 < 1e-12 or l2 < 1e-12:
        return 0.0
    cs = max(-1.0, min(1.0, (v1[0] * v2[0] + v1[1] * v2[1]) / (l1 * l2)))
    return math.degrees(math.acos(cs))


def short_legs(pts) -> int:
    """Legs under `MICRO_MM` — pcbc's own `track_segment_length (min 0.2mm)` rule: a bound on the
    search, never a term in the objective."""
    return sum(1 for a, b in zip(pts, pts[1:]) if 0.0 < math.dist(a, b) < MICRO_MM)


def run_cost(pts, nc: NetCost, layer: str | None = None) -> float:
    """Length plus the bend term at the searched layer's pitch (`NetCost.width_on`)."""
    c = path_mm(pts)
    for i in range(1, len(pts) - 1):
        c += nc.bend_on(_ang(pts[i - 1], pts[i], pts[i + 1]), layer)
    return c


def _sharp(pts) -> bool:
    """Does the polyline turn by more than 90 degrees anywhere (a doubling back)?"""
    return any(_ang(pts[i - 1], pts[i], pts[i + 1]) > 90.5 for i in range(1, len(pts) - 1))


def _dedup(pts):
    out = []
    for p in pts:
        p = qp(p)
        if not out or out[-1] != p:
            out.append(p)
    return tuple(out)


def _straight(pts):
    """Drop a vertex that is not a corner."""
    if len(pts) < 3:
        return tuple(pts)
    out = [pts[0]]
    for i in range(1, len(pts) - 1):
        if _ang(pts[i - 1], pts[i], pts[i + 1]) > 0.5:
            out.append(pts[i])
    out.append(pts[-1])
    return _dedup(out)


# --- the clearance slack field ---------------------------------------------------------------------


class Slack:
    """`at(p)` = min over items of (distance from p to the item - what this net owes it): a track of
    width w may have its centreline at p iff `at(p) >= w/2`. A point query, 1-Lipschitz in p, which is
    what makes a lattice usable; never the arbiter (`blocked` is)."""

    def __init__(self, scene, net: str, layer: str, ignore: frozenset[int] = frozenset(), rule=None):
        self.scene = scene
        self.net = net
        self.layer = layer
        self.ignore = ignore
        self.rule = rule  # route_scene.JunctionRule: a foreign same-net item is priced at the net's clearance
        self.pad = scene._max_r + _MAX_NEED
        self.h2c = scene.table.hole_to_copper()
        self._need: dict[str, float] = {}
        self._parts: dict[int, list] = {}  # item id -> its copper wholly outside the rule's pads

    def need(self, other: str) -> float:
        v = self._need.get(other)
        if v is None:
            v = self.scene.table.between(self.net, other)[0]  # a keep-away is net to net (physics-subjects PR 7)
            self._need[other] = v
        return v

    def _foreign_parts(self, i: int, it) -> list:
        got = self._parts.get(i)
        if got is None:
            from .route_geom import _deep_parts

            if it.copper is None:
                got = []
            elif it.kind == "track" and len(it.copper.pts) == 2:
                got = _deep_parts(("track", it.copper.pts[0], it.copper.pts[-1], round(2 * it.copper.r, 6)), it.copper, self.rule.allowed, self.rule.clearance)
            elif it.kind == "via":
                got = _deep_parts(("via", it.at(), round(2 * it.copper.r, 6)), it.copper, self.rule.allowed, self.rule.clearance)
            else:
                got = [it.copper]
            self._parts[i] = got
        return got

    def nearest(self, x: float, y: float) -> tuple[float, int]:
        """`at`'s answer and the item that sets it (-1 for the board edge): what holds this point, for
        a failure that has to name it."""
        best, who = math.inf, -1
        p = ((x, y),)
        rule = self.rule
        inside = rule.in_allowed((x, y)) if rule is not None else True
        for i in self.scene.query(self.layer, (x, y, x, y), self.pad):
            if i in self.ignore:
                continue
            it = self.scene.items[i]
            if it.kind in ("lane", "edge") or self.layer not in it.layers:
                continue
            same = bool(self.net) and it.net == self.net
            if same and not inside and rule.foreign(it):
                for sh in self._foreign_parts(i, it):
                    d = math.sqrt(hull_dist2(p, sh.pts)) - sh.r - rule.clearance
                    if d < best:
                        best, who = d, i
                continue
            if it.copper is not None and not same:
                d = math.sqrt(hull_dist2(p, it.copper.pts)) - it.copper.r - self.need(it.net)
                if d < best:
                    best, who = d, i
            if it.hole is not None and not same:
                d = math.sqrt(hull_dist2(p, it.hole.pts)) - it.hole.r - self.h2c
                if d < best:
                    best, who = d, i
        o = self.scene.outline
        for d in (x - o[0], y - o[1], o[2] - x, o[3] - y):
            if d < best:
                best, who = d, -1
        return best, who

    def ok(self, x: float, y: float, half: float) -> bool:
        """`at(x, y) >= half`, the same verdict, without the distances that cannot decide it: an item whose
        point box is farther than `half` + its radius + what it is owed (`route_geom.far_apart`) cannot be
        the one that brings `at` under `half`, and the first one that does ends the question."""
        p = ((x, y),)
        pb = (x, y, x, y)
        rule = self.rule
        inside = rule.in_allowed((x, y)) if rule is not None else True
        for i in self.scene.query(self.layer, pb, self.pad):
            if i in self.ignore:
                continue
            it = self.scene.items[i]
            if it.kind in ("lane", "edge") or self.layer not in it.layers:
                continue
            same = bool(self.net) and it.net == self.net
            if same and not inside and rule.foreign(it):
                for sh in self._foreign_parts(i, it):
                    if far_apart(pb, pts_box(sh), half + sh.r + rule.clearance):
                        continue
                    if math.sqrt(hull_dist2(p, sh.pts)) - sh.r - rule.clearance < half:
                        return False
                continue
            if it.copper is not None and not same:
                need = self.need(it.net)
                sh = it.copper
                if not far_apart(pb, pts_box(sh), half + sh.r + need) and math.sqrt(hull_dist2(p, sh.pts)) - sh.r - need < half:
                    return False
            if it.hole is not None and not same:
                sh = it.hole
                if not far_apart(pb, pts_box(sh), half + sh.r + self.h2c) and math.sqrt(hull_dist2(p, sh.pts)) - sh.r - self.h2c < half:
                    return False
        o = self.scene.outline
        for d in (x - o[0], y - o[1], o[2] - x, o[3] - y):
            if d < half:
                return False
        return True

    def at(self, x: float, y: float) -> float:
        best = math.inf
        p = ((x, y),)
        rule = self.rule
        inside = rule.in_allowed((x, y)) if rule is not None else True
        for i in self.scene.query(self.layer, (x, y, x, y), self.pad):
            if i in self.ignore:
                continue
            it = self.scene.items[i]
            if it.kind in ("lane", "edge") or self.layer not in it.layers:
                continue
            same = bool(self.net) and it.net == self.net
            if same and not inside and rule.foreign(it):
                # §3.2: foreign same-net copper is an obstacle at the net's clearance, outside the pads
                # where contact is legal; the exact judge is `JunctionRule.clashes`. Only its copper that
                # lies wholly outside those pads (`route_geom._deep_parts`): a wide track ending in a
                # station pad reaches past the pad with its round end, and that end is not a junction
                # outside it (refutation round 2: a sense tap could not leave a pad a 2.276 mm rail ends in).
                for sh in self._foreign_parts(i, it):
                    d = math.sqrt(hull_dist2(p, sh.pts)) - sh.r - rule.clearance
                    if d < best:
                        best = d
                continue
            if it.copper is not None and not same:
                d = math.sqrt(hull_dist2(p, it.copper.pts)) - it.copper.r - self.need(it.net)
                if d < best:
                    best = d
            if it.hole is not None and not same:
                d = math.sqrt(hull_dist2(p, it.hole.pts)) - it.hole.r - self.h2c
                if d < best:
                    best = d
        o = self.scene.outline
        for d in (x - o[0], y - o[1], o[2] - x, o[3] - y):
            if d < best:
                best = d
        return best


def own_entry_pads(scene, net: str, layer: str) -> tuple:
    """`route_grid.entry_pads` of the net's pads on `layer`, kept on the scene (pads never change in a scene)."""
    if not net:
        return ()
    memo = scene.__dict__.setdefault("_own_entry_pads", {})
    got = memo.get((net, layer))
    if got is None:
        got = memo[(net, layer)] = entry_pads(it for it in scene.pads_of(net) if layer in it.layers)
    return got


def own_pad_cells(scene, lat, net: str, layer: str) -> frozenset:
    """The lattice cells whose point lies inside the copper of a pad of `net` on `layer`: no lattice move
    stands in a pad of its own net (the grid rule on pads; `Router.cell_free`). Kept on the scene per
    (net, layer, lattice), since pads never change while a scene routes."""
    if not net:
        return frozenset()
    memo = scene.__dict__.setdefault("_own_pad_cells", {})
    key = (net, layer, lat.step, lat.x0, lat.y0, lat.nx, lat.ny)
    got = memo.get(key)
    if got is not None:
        return got
    cells = set()
    for it in scene.pads_of(net):
        if layer not in it.layers or it.copper is None:
            continue
        x0, y0, x1, y1 = aabb(it.copper)
        for ix in range(max(0, math.ceil((x0 - lat.x0) / lat.step - 1e-9)), min(lat.nx - 1, math.floor((x1 - lat.x0) / lat.step + 1e-9)) + 1):
            for iy in range(max(0, math.ceil((y0 - lat.y0) / lat.step - 1e-9)), min(lat.ny - 1, math.floor((y1 - lat.y0) / lat.step + 1e-9)) + 1):
                if _inside_shape(it.copper, lat.pt(ix, iy)):
                    cells.add((ix, iy))
    got = memo[key] = frozenset(cells)
    return got


@dataclass
class Lattice:
    step: float
    x0: float
    y0: float
    nx: int
    ny: int

    def pt(self, ix: int, iy: int):
        return qp((self.x0 + ix * self.step, self.y0 + iy * self.step))

    def cell(self, p) -> tuple[int, int]:
        return (int(round((p[0] - self.x0) / self.step)), int(round((p[1] - self.y0) / self.step)))

    def near(self, p, rings: int = 3):
        ix, iy = self.cell(p)
        out = []
        for dy in range(-rings, rings + 1):
            for dx in range(-rings, rings + 1):
                jx, jy = ix + dx, iy + dy
                if 0 <= jx < self.nx and 0 <= jy < self.ny:
                    out.append((jx, jy))
        out.sort(key=lambda c: (math.dist(p, self.pt(*c)), c))
        return out


def lattice_step(stack) -> float:
    """The router's lattice pitch: the fab's own finest track pitch, `track_min + clearance_min` (two
    `Stackup` numbers). A board constant, not a per-net knob, and not `Scene.grid` (the patterns'
    candidate step, which stays what it was)."""
    return round(stack.track_min + stack.clearance_min, 6)


# --- verdicts kept across links -------------------------------------------------------------------


class Verdicts:
    """Lattice-cell and via verdicts kept across the routers of one scene (`Scene.verdicts`), so a net's
    second link does not judge again the cells its first link already judged (the waist board,
    2026-10-16: the per-link caches were thrown away 247 times; on node half the cell and via verdicts
    were repeats across links).

    A verdict is a pure function of the scene near its point, of the net's numbers (the table's key)
    and of `Scene._max_r` (the query pad). Copper is only ever added mid-route, so when `Scene.add`
    writes an item every verdict whose query could have returned it is dropped — every point within
    the table's radius of the item's box, the radius being the query pad plus one index cell, which is
    how far `Scene.query` can reach — and a change of `_max_r` drops everything. Two kinds of item
    cannot change a verdict of the net's own tables, so they drop nothing: copper of the net itself for
    a cell (`Slack.ok` skips its own net when there is no junction rule, and a shared table never has
    one), and copper of the net with no hole for a via (`route_scene._pair_clashes` judges a same-net
    item by its hole alone, rule 3; `antipad_clash` asks only of holes). That is what makes the tables
    last: every item a net's links add is the net's own. Only one net's tables are kept at a time
    (`focus`): a net is routed once, and the tables of every net would not fit."""

    BUCKET_MM = 2.0

    def __init__(self, max_r: float):
        self.max_r = max_r
        self.net: str | None = None
        self.tables: dict = {}  # key -> (radius, {bucket: {point key: verdict}})

    def focus(self, net: str) -> None:
        if net != self.net:
            self.net = net
            self.tables = {}

    def table(self, key, radius: float) -> dict:
        got = self.tables.get(key)
        if got is None:
            got = (radius, {})
            self.tables[key] = got
        return got[1]

    @classmethod
    def bucket(cls, p) -> tuple[int, int]:
        return (math.floor(p[0] / cls.BUCKET_MM), math.floor(p[1] / cls.BUCKET_MM))

    def added(self, scene, items) -> None:
        if scene._max_r != self.max_r:
            scene.verdicts = None
            return
        B = self.BUCKET_MM
        for it in items:
            x0, y0, x1, y1 = it.box()
            own = bool(self.net) and it.net == self.net
            for key, (radius, buckets) in self.tables.items():
                if not buckets:
                    continue
                if own and (key[0] == "cell" or it.hole is None):
                    continue
                i0, i1 = math.floor((x0 - radius) / B), math.floor((x1 + radius) / B)
                j0, j1 = math.floor((y0 - radius) / B), math.floor((y1 + radius) / B)
                if (i1 - i0 + 1) * (j1 - j0 + 1) > len(buckets):
                    for k in [k for k in buckets if i0 <= k[0] <= i1 and j0 <= k[1] <= j1]:
                        del buckets[k]
                else:
                    for i in range(i0, i1 + 1):
                        for j in range(j0, j1 + 1):
                            buckets.pop((i, j), None)


SHARE_VERDICTS = True
"""Keep verdicts across links (`Verdicts`). A switch only so a test can route with and without and compare
the copper: the answers must be the same either way."""


def shared_verdicts(scene, net: str):
    """The scene's `Verdicts`, focused on `net` (made when there is none)."""
    v = scene.verdicts
    if v is None:
        v = Verdicts(scene._max_r)
        scene.verdicts = v
    v.focus(net)
    return v


# --- the router --------------------------------------------------------------------------------------


@dataclass(frozen=True)
class GroupPlan:
    """One placed via group (§4.3): the line from `p1` (where the arriving run on `layer_from` ends) to
    `pn` (where the leaving run on `layer_to` starts), its barrels, and the landing both layers lay over
    every barrel."""

    layer_from: str
    layer_to: str
    p1: tuple[float, float]
    pn: tuple[float, float]
    barrels: tuple[tuple[float, float], ...]
    landing_mm: float
    pitch_mm: float
    worst_a: float
    cell: tuple[int, int]
    gd: int
    cost: float


class Router:
    """One net's router over the live scene. `link(a, b)` returns a list of `(layer, pts)` runs joined
    by vias at their shared ends, or None."""

    def __init__(self, scene, nc: NetCost, layers, *, ignore=frozenset(), exempt=frozenset(), vias_left: int | None = None, budget: int | None = None):
        self.scene = scene
        self.nc = nc
        self.layers = tuple(layers)
        self.step = lattice_step(scene.stack)
        o = scene.outline
        self.lat = Lattice(self.step, o[0], o[1], max(2, int((o[2] - o[0]) / self.step) + 1), max(2, int((o[3] - o[1]) / self.step) + 1))
        self.ignore = frozenset(ignore)
        self.exempt = frozenset(exempt)
        self.slack = {L: Slack(scene, nc.net, L, self.ignore, nc.rule) for L in self.layers}
        self.free: dict[str, dict] = {L: {} for L in self.layers}
        self.via_ok: dict = {}
        self.banned: set = set()
        cap = 4 if nc.via_count_max is None else nc.via_count_max
        if vias_left is not None:
            cap = min(cap, vias_left)
        self.via_cap = cap if nc.via_allowed else 0
        self.budget = BUDGET if budget is None else budget
        self.calls = 0
        self.expanded = 0
        self.lanes = [(it.owner.split(" ")[0], aabb(it.copper), min(aabb(it.copper)[2] - aabb(it.copper)[0], aabb(it.copper)[3] - aabb(it.copper)[1])) for it in scene.items if it.kind == "lane" and it.copper is not None]
        self.smd = [it for it in scene.items if it.kind == "pad" and it.net == nc.net and it.hole is None and it.copper is not None]
        # The grid rule on pads (owner, 2026-10-17): copper enters a pad of its own net straight, along a pad
        # axis through the pad's centre, and jogs outside it. `legal` refuses any other entry
        # (`route_grid.entry_breach`), and the lattice has no cell inside a pad of the net (`own_pad_cells`):
        # a pad is reached only by the axis stubs `_ends` builds, never by a lattice move across it.
        self.own_pads = {L: own_entry_pads(scene, nc.net, L) for L in self.layers}
        self.pad_cells = {L: own_pad_cells(scene, self.lat, nc.net, L) for L in self.layers}
        self.last_hits: dict[int, int] = {}
        # A layer change carrying a current places its via group (§4.3): a flow-through line, laid as
        # one macro move of the search. One barrel holds it otherwise, as before.
        grp = nc.group
        self.group = grp if (grp is not None and getattr(grp, "count", 1) > 1 and nc.via_allowed) else None
        self._gplans: dict = {}
        self.groups: list = []  # per boundary between consecutive runs of the last `link`: a GroupPlan or None
        self.junction = nc.rule  # route_scene.JunctionRule or None (§3.2)
        # Decision 1, the pad neck: {frozenset of a stub's two ends: its width}. A path's link may leave (or
        # reach) a pad narrower than its width at no more than the pad's own width across the exit, for at
        # most `constraints.PAD_NECK_MAX_MM` from the pad's edge, and then runs at full width (`_neck_ends`).
        self.necks: dict = {}
        self.allow_neck = False  # set by `link` for its second search only: a neck is a compromise, used only when no full-width route exists
        # Verdicts shared with the other links of this net (`Verdicts`): only for a router whose answers
        # depend on nothing but the scene and the net's numbers — no junction rule (it is the link's own),
        # no ignored items.
        self._cells_kept: dict = {}
        self._vias_kept = None
        if SHARE_VERDICTS and nc.rule is None and not self.ignore:
            from .route_scene import ANTIPAD_QUERY_MM, CELL_MM

            ver = shared_verdicts(scene, nc.net)
            reach = scene._max_r + _MAX_NEED + CELL_MM  # `Slack.pad` and one index cell: as far as `Scene.query` looks
            self._cells_kept = {L: ver.table(("cell", L, self.nc.width_on(L)), reach) for L in self.layers}
            anti = [
                2 * max(z.pad_clearance, scene.table.between(z.net, nc.net)[0]) + z.min_thickness + nc.via_dia + ANTIPAD_QUERY_MM
                for z in scene.zone_rules
                if z.net != nc.net and z.layer in scene.layers and z.min_thickness > 0.0
            ]
            self._vias_kept = ver.table(("via", nc.via_dia, nc.via_drill, self.exempt, tuple(scene.zone_rules)), max([nc.via_dia / 2.0 + reach, *(a + CELL_MM for a in anti)]))

    # -- legality --------------------------------------------------------------------------------

    def cell_free(self, L, ix, iy) -> bool:
        f = self.free[L]
        v = f.get((ix, iy))
        if v is None and (ix, iy) in self.pad_cells[L]:
            v = f[(ix, iy)] = False
        if v is None:
            p = self.lat.pt(ix, iy)
            kept = self._cells_kept.get(L)
            if kept is not None:
                b = Verdicts.bucket(p)
                got = kept.get(b)
                v = got.get((ix, iy)) if got is not None else None
            if v is None:
                v = self.slack[L].ok(p[0], p[1], self.nc.width_on(L) / 2.0)
                if kept is not None:
                    kept.setdefault(b, {})[(ix, iy)] = v
            f[(ix, iy)] = v
        return v

    def _lane_ok(self, a, b, L=None, w=None) -> bool:
        w = self.nc.width_on(L) if w is None else w
        for ref, box, span in self.lanes:
            if ref in self.exempt:
                continue
            if clip_len_in_box(a, b, box) > span + w + 2 * self.scene.grid:
                return False
        return True

    def legal(self, L, pts, ignore=frozenset(), width=None) -> bool:
        ignore = ignore | self.ignore
        self.calls += 1
        w = self.nc.width_on(L) if width is None else width
        ps = [seg_piece(self.nc.net, "route", L, a, b, self.necks.get(frozenset((qp(a), qp(b))), w)) for a, b in zip(pts, pts[1:]) if qp(a) != qp(b)]
        if not ps:
            return True
        for p in ps:
            if not self._lane_ok(p.a, p.b, L, p.w):
                return False
        if any(not is_octilinear((p.a, p.b)) for p in ps):
            return False  # the grid rule: every segment 0, 45 or 90 degrees, exactly
        pads = self.own_pads.get(L)
        if pads and any(entry_breach((p.a, p.b), pads) is not None for p in ps):
            return False  # the grid rule: a pad of the net is entered along its axis through its centre
        if self._stations() and self._meets_own(L, ps, ignore):
            return False
        hit = blocked(self.scene, ps, self.nc.net, ignore=ignore)
        if hit is not None:
            self.last_hits[hit.item.id] = self.last_hits.get(hit.item.id, 0) + 1
            return False
        if self.junction is not None:
            hit = self.junction.clashes(self.scene, ps, ignore=ignore)
            if hit is not None:
                self.last_hits[hit] = self.last_hits.get(hit, 0) + 1
                return False
        return True

    def via_legal(self, at) -> bool:
        at = qp(at)
        v = self.via_ok.get(at)
        if v is not None:
            return v
        kept = self._vias_kept
        got = None
        if kept is not None:
            b = Verdicts.bucket(at)
            row = kept.get(b)
            got = row.get(at) if row is not None else None
        if got is None:
            got = self._via_legal(at)
            if kept is not None:
                kept.setdefault(b, {})[at] = got
        v, hit = got
        if hit is not None:
            # What blocked it is counted once per router, kept verdict or not, as the router's own
            # cache always counted it (`last_hits` names a failed link's blockers).
            self.last_hits[hit] = self.last_hits.get(hit, 0) + 1
        self.via_ok[at] = v
        return v

    def _via_legal(self, at) -> tuple[bool, int | None]:
        """(the verdict, the id of the item `blocked` names when that is what refuses it)."""
        nc = self.nc
        p = via_piece(nc.net, "route", at, nc.via_dia, nc.via_drill)
        hit = blocked(self.scene, [p], nc.net, ignore=self.ignore)
        if hit is not None:
            return False, hit.item.id
        ring = via_shape(at, nc.via_dia)
        floor = self.scene.stack.clearance_min
        for it in self.smd:
            if not clears(ring, it.copper, floor):
                return False, None  # a via in (or against) an SMD pad of its own net: fab refuses via-in-pad
        for ref, box, _span in self.lanes:
            if ref in self.exempt:
                continue
            x0, y0, x1, y1 = box
            r = nc.via_dia / 2.0
            if at[0] + r > x0 and at[0] - r < x1 and at[1] + r > y0 and at[1] - r < y1:
                return False, None
        if antipad_clash(self.scene, at, nc.via_dia, nc.net, ignore=self.ignore) is not None:
            return False, None
        if self.junction is not None and self.junction.clashes(self.scene, [p], ignore=self.ignore) is not None:
            return False, None
        return True, None

    # -- the via group (§4.3) ----------------------------------------------------------------------

    def group_plan(self, ix, iy, L, L2, gd):
        """The flow-through line of the link's group starting at cell (ix, iy) along direction `gd`:
        a `GroupPlan` whose first barrel is on the lattice and whose last barrel is the lattice cell the
        search continues from on `L2`, or None when it does not fit. The barrel pitch is at least the
        compiled one (the line is stretched to land on the lattice), and the count is re-asked of the
        lumped model at the pitch the line really has, so the worst barrel stays within its rating."""
        key = (ix, iy, L, L2, gd)
        if key in self._gplans:
            return self._gplans[key]
        plan = self._group_plan(ix, iy, L, L2, gd)
        self._gplans[key] = plan
        return plan

    def _group_plan(self, ix, iy, L, L2, gd):
        from .stackup import via_group

        g = self.group
        nc = self.nc
        dx, dy = DIRS[gd]
        unit = self.step * (SQ2 if dx and dy else 1.0)
        stack = self.scene.stack
        landing = max(g.landing_mm, nc.width_on(L), nc.width_on(L2))
        n = g.count
        for _ in range(4):
            k = max(1, math.ceil((n - 1) * g.pitch_mm / unit - 1e-9))
            span = k * unit
            pitch = span / (n - 1)
            # Round 3: the landings run on L and L2; their copper is the thinnest of the two (`Stackup.landing_oz`).
            got, worst = via_group(g.amps, g.drill_mm, stack.via_plating_mm, g.temp_rise_c, pitch, landing, board_mm=stack.board_mm, copper_oz=stack.landing_oz((L, L2)))
            if got <= n:
                break
            n = got
        jx, jy = ix + k * dx, iy + k * dy
        if not (0 <= jx < self.lat.nx and 0 <= jy < self.lat.ny):
            return None
        p1 = self.lat.pt(ix, iy)
        pn = self.lat.pt(jx, jy)
        barrels = tuple(qp((p1[0] + (pn[0] - p1[0]) * i / (n - 1), p1[1] + (pn[1] - p1[1]) * i / (n - 1))) for i in range(n))
        for b in barrels:
            if not self.via_legal(b):
                return None
        if not self.legal(L, (p1, pn), width=landing) or not self.legal(L2, (p1, pn), width=landing):
            return None
        cost = n * self.nc.via_mm_on(L) / max(1, g.count) * 1.0 + 2.0 * math.dist(p1, pn)
        return GroupPlan(L, L2, p1, pn, barrels, round(landing, 6), round(math.dist(p1, pn) / (n - 1), 6), worst, (jx, jy), gd, cost)


    # -- search ------------------------------------------------------------------------------------

    def _h(self, goal_cells, ix, iy, L) -> float:
        best = math.inf
        for (jx, jy) in goal_cells.get(L) or goal_cells.get("*", ()):
            dx, dy = abs(ix - jx), abs(iy - jy)
            d = (max(dx, dy) - min(dx, dy) + SQ2 * min(dx, dy)) * self.step
            if d < best:
                best = d
        return 0.0 if best is math.inf else best

    def astar(self, a, b, *, la=None, lb=None, pa=None, pb=None):
        lat, nc = self.lat, self.nc
        entries = self._ends(a, la, pa)
        exits = self._ends(b, lb, pb)
        if not entries or not exits:
            return None
        goal = exits
        goal_cells: dict = {}
        for (jx, jy, L) in sorted(goal):
            goal_cells.setdefault(L, []).append((jx, jy))
        allg = sorted({c for v in goal_cells.values() for c in v})
        goal_cells["*"] = allg
        hmemo: dict = {}

        def h(ix, iy, L) -> float:
            # `_h` is a pure function of the cell for this search's goals; a cell is pushed once per
            # (arrival direction, via count), so its value is kept (the waist board: 22 % of the CPU).
            k = (ix, iy, L)
            v = hmemo.get(k)
            if v is None:
                v = self._h(goal_cells, ix, iy, L)
                hmemo[k] = v
            return v
        pq: list = []
        seen: dict = {}
        seq = 0
        for key in sorted(entries):
            ix, iy, L = key
            pts, c, d0 = entries[key]
            st = (ix, iy, L, d0, 0)
            if c < seen.get(st, math.inf):
                seen[st] = c
                heapq.heappush(pq, (c + h(ix, iy, L), c, seq, st, None))
                seq += 1
        came: dict = {}
        n = 0
        # The loop's constants, computed once with the same expressions the loop used to evaluate per
        # move (so every cost is the same float): the step per direction, the turn cost per (layer,
        # arriving direction + 1, leaving direction) — an entry stub may arrive with no direction (-1).
        steps = [self.step * SQ2 if (dx and dy) else self.step for dx, dy in DIRS]
        turns = {L: [[nc.turn_on(_turn_k(d0, di), L) for di in range(8)] for d0 in range(-1, 8)] for L in self.layers}
        banned, free, cell_free = self.banned, self.free, self.cell_free
        nx, ny = lat.nx, lat.ny
        while pq:
            f, c, _s, st, par = heapq.heappop(pq)
            if st in came:
                continue
            if seen.get(st, math.inf) < c - 1e-12:
                continue
            came[st] = par
            ix, iy, L, d0, nv = st
            if (ix, iy, L) in goal:
                self.expanded += n
                return self._rebuild(came, st, entries, goal)
            n += 1
            if n > self.budget:
                self.expanded += n
                return None
            turn = turns[L][d0 + 1]
            fL = free[L]
            for di, (dx, dy) in enumerate(DIRS):
                jx, jy = ix + dx, iy + dy
                if not (0 <= jx < nx and 0 <= jy < ny):
                    continue
                if (L, jx, jy) in banned:
                    continue
                v = fL.get((jx, jy))
                if not (cell_free(L, jx, jy) if v is None else v):
                    continue
                nc2 = c + steps[di] + turn[di]
                ns = (jx, jy, L, di, nv)
                if nc2 < seen.get(ns, math.inf) - 1e-12:
                    seen[ns] = nc2
                    heapq.heappush(pq, (nc2 + h(jx, jy, L), nc2, seq, ns, st))
                    seq += 1
            if nv < self.via_cap:
                for L2 in self.layers:
                    if L2 == L:
                        continue
                    if self.group is not None:
                        # The group is one move: the search continues on L2 from its last barrel.
                        for gd in range(8):
                            plan = self.group_plan(ix, iy, L, L2, gd)
                            if plan is None:
                                continue
                            jx, jy = plan.cell
                            if (L2, jx, jy) in self.banned or not self.cell_free(L2, jx, jy):
                                continue
                            nc2 = c + plan.cost
                            ns = (jx, jy, L2, gd, nv + 1)
                            if nc2 < seen.get(ns, math.inf) - 1e-12:
                                seen[ns] = nc2
                                heapq.heappush(pq, (nc2 + h(jx, jy, L2), nc2, seq, ns, st))
                                seq += 1
                        continue
                    if not self.cell_free(L2, ix, iy):
                        continue
                    if not self.via_legal(lat.pt(ix, iy)):
                        continue
                    nc2 = c + nc.via_mm_on(L)
                    ns = (ix, iy, L2, d0, nv + 1)
                    if nc2 < seen.get(ns, math.inf) - 1e-12:
                        seen[ns] = nc2
                        heapq.heappush(pq, (nc2 + h(ix, iy, L2), nc2, seq, ns, st))
                        seq += 1
        self.expanded += n
        return None

    def _ends(self, p, only=None, pad=None):
        """An off-lattice terminal -> the lattice cells it reaches by a legal stub, with its cost.

        Two kinds of stub: straight from the terminal to a lattice cell within three rings, and — when
        the terminal is a pad (`pad`, its scene item) — out through one of the pad's own exits
        (`route_scene.pad_exits`: straight out of the pad, past its neighbours' clearance) and on to a
        cell within two rings of the exit. A fine-pitch connector's pad has no free cell within three
        rings of its centre; it has an exit (docs/native-plan.md, critique #21)."""
        from .route_scene import pad_exits

        out = {}
        for L in (self.layers if only is None else tuple(x for x in self.layers if x in only)):
            got = 0
            if pad is not None and L in pad.layers:
                # A pad is left along one of its axes through its centre, and turns only outside it (the
                # grid rule on pads): the stubs from its centre straight out past its edge, then on to a cell.
                self._axis_ends(p, pad, L, out)
            for (ix, iy) in (() if pad is not None and L in pad.layers else self.lat.near(p, rings=3)):
                if got >= 6:
                    break
                if (L, ix, iy) in self.banned or not self.cell_free(L, ix, iy):
                    continue
                c = self.lat.pt(ix, iy)
                if qp(c) == qp(p):
                    pts, d0 = (qp(p),), -1
                else:
                    pts = octile_path(qp(p), c)
                    if not self.legal(L, pts):
                        continue
                    d0 = _dir8(pts[-2], pts[-1])
                out[(ix, iy, L)] = (pts, run_cost(pts, self.nc, L) if len(pts) > 1 else 0.0, d0)
                got += 1
            if pad is None or L not in pad.layers:
                continue
            taken = self._taken_sides(pad, *qp(p), L)
            for ex in (x for x in pad_exits(self.scene, pad, self.nc.width_on(L), L) if x.side not in taken):
                stub = (qp(p), ex.at) if qp(p) != ex.at else (ex.at,)
                for (ix, iy) in self.lat.near(ex.at, rings=2)[:6]:
                    if (ix, iy, L) in out or (L, ix, iy) in self.banned or not self.cell_free(L, ix, iy):
                        continue
                    c = self.lat.pt(ix, iy)
                    pts = _dedup(list(stub) + ([] if qp(c) == ex.at else list(octile_path(ex.at, c))))
                    if len(pts) < 2 or not self.legal(L, pts):
                        continue
                    out[(ix, iy, L)] = (pts, run_cost(pts, self.nc, L), _dir8(pts[-2], pts[-1]))
            self._neck_ends(p, pad, L, out)
        return out

    AXIS_STUB_STEPS = 4
    """How many points along each axis of a pad, past its edge at half-lattice steps, a stub may turn at."""

    def _meets_own(self, L, ps, ignore) -> bool:
        """On a net with a declared `Path`: does this candidate touch the net's own track copper anywhere but at the
        centre of one of this link's two terminal pads? Copper of a Path's net meets itself only in a station pad,
        or the station hangs off its feed (`route_verify.chain_order`); a second link that crossed the first
        outside the pad was the DS2 Addon's VDDA at C4.1 (r2-grid). Off-path nets are not asked."""
        from .route_geom import gap, track_shape

        terms = set(getattr(self, "_term_pads", {}) or ())
        for p in ps:
            shape = track_shape(p.a, p.b, p.w)
            box = aabb(shape)
            for i in self.scene.query(L, box, 0.0):
                if i in ignore:
                    continue
                it = self.scene.items[i]
                if it.kind != "track" or it.net != self.nc.net or L not in it.layers or it.copper is None:
                    continue
                if gap(shape, it.copper) > 0.0:
                    continue
                ends = {qp(x) for x in it.copper.pts}
                if (qp(p.a) in terms and qp(p.a) in ends) or (qp(p.b) in terms and qp(p.b) in ends):
                    continue
                return True
        return False

    def _sides_ok(self, L, pts) -> bool:
        """Does the run leave each station pad it starts or ends at by a side no earlier link of the net took
        (`_taken_sides`)? The pull and the tidy may not fold a stub back onto a taken side."""
        from .route_scene import _SIDE_ORDER, _SIDES

        for end, nxt in ((pts[0], pts[1]), (pts[-1], pts[-2])) if len(pts) >= 2 else ():
            pad = getattr(self, "_term_pads", {}).get(qp(end))
            if pad is None:
                continue
            taken = self._taken_sides(pad, end[0], end[1], L)
            if not taken:
                continue
            dx, dy = nxt[0] - end[0], nxt[1] - end[1]
            for side in taken:
                sx, sy = _SIDES[side]
                if (sx and abs(dy) < 1e-9 and dx * sx > 0) or (sy and abs(dx) < 1e-9 and dy * sy > 0):
                    return False
        return True

    def _taken_sides(self, pad, cx, cy, L) -> frozenset:
        """For a station pad of a declared `Path` of this net: the axis directions out of its centre that a track of
        the net already runs along on `L` (an earlier link's stub). A second link leaving by the same side would
        share that stub, the overlap merge (`route_native.merge_overlaps`) would put the junction where they part,
        outside the pad, and the station would hang off its feed (`route_verify.chain_order`; the DS2 Addon's VDDA
        at C4.1, r2-grid). The second link leaves by another side, so the two meet inside the pad. Empty for any
        other pad, and when no side is left (the caller then offers them all)."""
        from .route_scene import _SIDE_ORDER, _SIDES

        if pad is None or pad.owner not in self._stations():
            return frozenset()
        c = (int(round(cx * 1e6)), int(round(cy * 1e6)))
        taken = set()
        for i in self.scene.query(L, (cx, cy, cx, cy), 0.001):
            it = self.scene.items[i]
            if it.kind != "track" or it.net != self.nc.net or L not in it.layers or it.copper is None or len(it.copper.pts) != 2:
                continue
            a, b = ((int(round(x * 1e6)), int(round(y * 1e6))) for x, y in it.copper.pts)
            for u, v in ((a, b), (b, a)):
                if u != c:
                    continue
                dx, dy = v[0] - u[0], v[1] - u[1]
                for side in _SIDE_ORDER:
                    sx, sy = _SIDES[side]
                    if (sx and dy == 0 and dx * sx > 0) or (sy and dx == 0 and dy * sy > 0):
                        taken.add(side)
        return frozenset(taken) if len(taken) < len(_SIDE_ORDER) else frozenset()

    def _stations(self) -> frozenset:
        """Every station pad of every declared `Path` of this net."""
        got = getattr(self, "_station_set", None)
        if got is None:
            cs = getattr(self.scene, "cs", None)
            c = cs.by_net(self.nc.net) if cs is not None and hasattr(cs, "by_net") else None
            got = frozenset(pid for ps in (getattr(c, "paths", None) or ()) for st in ps.stations for pid in st)
            self._station_set = got
        return got

    def _axis_ends(self, p, pad, L, out) -> None:
        """The stubs out of a pad along its four axis directions: straight from the centre to a point on the axis at
        or past the pad's edge (the copper's own box), then on to a lattice cell. The turn is outside the pad by
        construction and `legal` (with `route_grid.entry_breach`) is the judge.

        Two kinds, in this order. First the two-leg stubs: the straight run goes exactly as far as puts the cell on
        a 45 degree line (or on the axis itself) from the turn, so the stub is one straight leg and one diagonal and
        no leg is under `MICRO_MM` (the min-leg rule, which the dev tidy used to meet by joining vertices at
        whatever angle they made); at most six per side. Then the turn at the edge (and half lattice steps past it)
        with the octile path on to a nearby cell, kept for a cell when it is cheaper than the first kind's stub
        there; its short leg is the tidy's to spend. Measured on the three boards (r2-grid wip6 -> wip8), the first
        kind took KiCad's `track_segment_length` warnings from 4/4/9 to 2/1/4 on buck/c3_usb/node."""
        from .route_scene import _SIDE_ORDER, _SIDES

        # What refuses these stubs is not what blocked the search: a stuck pad's error names what holds the cells
        # around it (`route_native._escape_blockers`, the refuters' buck33), so the stubs' refusals are not counted.
        hits = dict(self.last_hits)
        try:
            self._axis_stubs(p, pad, L, out)
        finally:
            self.last_hits = hits

    def _axis_stubs(self, p, pad, L, out) -> None:
        from .route_scene import _SIDE_ORDER, _SIDES

        cx, cy = qp(p)
        x0, y0, x1, y1 = aabb(pad.copper)
        rings = 3
        taken = self._taken_sides(pad, cx, cy, L)
        for side in (sd for sd in _SIDE_ORDER if sd not in taken):
            dx, dy = _SIDES[side]
            edge = max((x1 - cx) if dx > 0 else (cx - x0) if dx < 0 else (y1 - cy) if dy > 0 else (cy - y0), 0.0)
            reached = 0
            e0 = qp((cx + dx * edge, cy + dy * edge))
            for (ix, iy) in self.lat.near(e0, rings=rings + 1):
                if (ix, iy, L) in out or (L, ix, iy) in self.banned or not self.cell_free(L, ix, iy):
                    continue
                c = self.lat.pt(ix, iy)
                along = (c[0] - cx) * dx + (c[1] - cy) * dy  # how far out the cell is, along the axis
                across = abs((c[0] - cx) * dy - (c[1] - cy) * dx)  # how far off the axis line
                s = along - across  # the turn that puts the cell on a 45 degree line from it
                if s < edge - 1e-9:
                    continue
                e = qp((cx + dx * s, cy + dy * s))
                pts = _dedup([(cx, cy), e, c])
                if len(pts) < 2 or not is_octilinear(pts) or short_legs(pts) or _sharp(pts):
                    continue
                if not self.legal(L, pts):
                    continue
                out[(ix, iy, L)] = (pts, run_cost(pts, self.nc, L), _dir8(pts[-2], pts[-1]))
                reached += 1
                if reached >= 6:
                    break
            for j in range(self.AXIS_STUB_STEPS):
                s = edge + j * self.step / 2.0
                e = qp((cx + dx * s, cy + dy * s))
                for (ix, iy) in self.lat.near(e, rings=1)[:4]:
                    if (L, ix, iy) in self.banned or not self.cell_free(L, ix, iy):
                        continue
                    c = self.lat.pt(ix, iy)
                    for diag in (True, False):
                        tail = [] if c == e else list(octile_path(e, c, diagonal_first=diag))
                        pts = _straight(_dedup([(cx, cy), e, *tail]))
                        if len(pts) < 2 or _sharp(pts):
                            continue
                        cost = run_cost(pts, self.nc, L)
                        had = out.get((ix, iy, L))
                        if had is not None and had[1] <= cost:
                            break
                        if not self.legal(L, pts):
                            continue
                        out[(ix, iy, L)] = (pts, cost, _dir8(pts[-2], pts[-1]))
                        break

    def _neck_ends(self, p, pad, L, out) -> None:
        """Decision 1: the stubs out of a pad narrower than this link's width on `L`, each a neck at the pad's
        own width across that exit for at most `PAD_NECK_MAX_MM` past the pad's edge, then full width to a
        lattice cell. Only on a path's link (`NetCost.link`), only on a side where the pad is narrower than the
        link, shortest neck first; a cell a full-width stub already reaches keeps that stub."""
        from .constraints import PAD_NECK_MAX_MM
        from .route_scene import _SIDE_ORDER, _SIDES

        if not self.nc.link or not self.allow_neck:
            return
        w = self.nc.width_on(L)
        box = pad.box()
        cx, cy = qp(p)
        for side in _SIDE_ORDER:
            dx, dy = _SIDES[side]
            across = (box[3] - box[1]) if dx else (box[2] - box[0])
            if across >= w - 1e-9:
                continue
            wn = math.floor(across * 1e4 + 1e-6) / 1e4
            half = (box[2] - box[0]) / 2.0 if dx else (box[3] - box[1]) / 2.0
            for k in range(1, int(round(PAD_NECK_MAX_MM / NECK_STEP_MM)) + 1):
                e = round(k * NECK_STEP_MM, 4)
                end = qp((cx + dx * (half + e), cy + dy * (half + e)))
                key = frozenset(((cx, cy), end))
                self.necks[key] = wn
                if not self.legal(L, ((cx, cy), end)):
                    del self.necks[key]
                    continue
                for (ix, iy) in self.lat.near(end, rings=2)[:6]:
                    if (ix, iy, L) in out or (L, ix, iy) in self.banned or not self.cell_free(L, ix, iy):
                        continue
                    c = self.lat.pt(ix, iy)
                    tail = [] if qp(c) == end else list(octile_path(end, c))
                    pts = _dedup([(cx, cy), end, *tail])
                    if len(pts) < 2 or (len(pts) > 2 and not self.legal(L, pts[1:])):
                        continue
                    out[(ix, iy, L)] = (pts, run_cost(pts, self.nc, L), _dir8(pts[-2], pts[-1]))

    def _rebuild(self, came, st, entries, goal):
        chain = []
        cur = st
        while cur is not None:
            chain.append(cur)
            cur = came[cur]
        chain.reverse()
        head = entries[(chain[0][0], chain[0][1], chain[0][2])][0]
        tail = goal[(chain[-1][0], chain[-1][1], chain[-1][2])][0]
        runs = []
        plans = []
        cur_layer = chain[0][2]
        pts = list(head)
        for a, b in zip(chain, chain[1:]):
            p = self.lat.pt(b[0], b[1])
            if b[2] != a[2]:
                runs.append((cur_layer, pts))
                cur_layer = b[2]
                if (a[0], a[1]) != (b[0], b[1]):
                    plans.append(self._gplans[(a[0], a[1], a[2], b[2], b[3])])
                    pts = [p]
                else:
                    plans.append(None)
                    pts = [self.lat.pt(a[0], a[1])]
            elif not pts or pts[-1] != p:
                pts.append(p)
        for p in reversed(tail):
            if not pts or pts[-1] != p:
                pts.append(p)
        runs.append((cur_layer, pts))
        if any(pl is not None for pl in plans):
            # A group's two runs are kept even when one is a single point: the group's landing is the copper.
            self._last_plans = plans
            return [(L, _dedup(ps)) for L, ps in runs]
        self._last_plans = []
        return [(L, _dedup(ps)) for L, ps in runs if len(_dedup(ps)) >= 2]

    # -- the pull ----------------------------------------------------------------------------------

    def pull(self, L, pts, *, rounds=60):
        """String-pull against `NetCost`: replace the inside of the run by the octile path between two of
        its vertices when that is cheaper and legal; never spend the min-leg rule for cost."""
        pts = _straight(_dedup(pts))
        best = run_cost(pts, self.nc, L)
        nshort = short_legs(pts)
        for _ in range(rounds):
            moved = False
            n = len(pts)
            for i in range(0, n - 2):
                for j in range(n - 1, i + 1, -1):
                    for diag in (True, False):
                        if qp(pts[i]) == qp(pts[j]):
                            continue
                        mid = octile_path(qp(pts[i]), qp(pts[j]), diagonal_first=diag)
                        cand = _straight(_dedup(list(pts[:i]) + list(mid) + list(pts[j + 1 :])))
                        if cand == pts or short_legs(cand) > nshort:
                            continue
                        cc = run_cost(cand, self.nc, L)
                        if cc < best - 1e-9 and self._sides_ok(L, cand) and self.legal(L, cand):
                            pts, best, nshort, moved = cand, cc, short_legs(cand), True
                            break
                    if moved:
                        break
                if moved:
                    break
            if not moved:
                break
        return self.tidy(L, pts)

    def tidy(self, L, pts):
        """Spend cost, if it must, to satisfy the min-leg rule: a bound outranks the objective."""
        for _ in range(24):
            n = short_legs(pts)
            if n == 0 or len(pts) < 3:
                return pts
            moved = False
            # A window of one to three interior vertices dropped and the two vertices either side joined by an
            # octile path, never by a straight line at whatever angle they make (the grid rule: every segment 0,
            # 45 or 90 degrees). One vertex first, as before; a short leg between two corners needs both gone.
            for span in (1, 2, 3):
                for i in range(1, len(pts) - span):
                    a, b = qp(pts[i - 1]), qp(pts[i + span])
                    for diag in (True, False):
                        mid = octile_path(a, b, diagonal_first=diag) if a != b else (a,)
                        cand = _straight(_dedup(list(pts[: i - 1]) + list(mid) + list(pts[i + span + 1 :])))
                        if len(cand) < 2 or short_legs(cand) >= n or not is_octilinear(cand):
                            continue
                        if self._sides_ok(L, cand) and self.legal(L, cand):
                            pts, moved = cand, True
                            break
                    if moved:
                        break
                if moved:
                    break
            if not moved:
                return pts
        return pts

    # -- one link ----------------------------------------------------------------------------------

    def link(self, a, b, *, la=None, lb=None, pa=None, pb=None):
        """Route a -> b: the two direct octile paths first, else the lattice, then the pull. `pa`/`pb`
        are the terminals' pad items when they are pads (their exits are stubs too)."""
        best = None
        self.groups = []
        self.neck_facts: list[str] = []
        # The station pads this link leaves or reaches, by centre: their taken sides hold for the pull too.
        self._term_pads = {qp(x): pad for x, pad in ((a, pa), (b, pb)) if pad is not None}
        both = tuple(L for L in self.layers if (la is None or L in la) and (lb is None or L in lb))
        hits = dict(self.last_hits)
        if qp(a) != qp(b):
            for L in both:
                for c, pts in self._direct(a, b, pa, pb, L):
                    if best is not None and c >= best[0]:
                        break
                    if short_legs(pts) == 0 and self.legal(L, pts):
                        best = (c, [(L, pts)])
                        break
        if best is not None:
            return best[1]
        # The direct paths are tried before the search and are not it: a failed link names what blocked the search
        # (more direct candidates are tried than on dev, one per pair of axis exits, and their refusals are not that).
        self.last_hits = hits
        got = self._search(a, b, la=la, lb=lb, pa=pa, pb=pb)
        if got is None and self.nc.link and (pa is not None or pb is not None) and self._narrow_pad(pa, pb):
            # Decision 1: only when no full-width route exists does the link leave (or reach) a pad narrower
            # than its width through a pad neck. A fresh search: the first one's banned cells were judged at full width.
            self.allow_neck = True
            self.banned = set()
            got = self._search(a, b, la=la, lb=lb, pa=pa, pb=pb)
            if got is None:
                self.neck_facts = [f for x, pad in ((a, pa), (b, pb)) if pad is not None for f in self._neck_short(x, pad)]
        return got

    def _direct(self, a, b, pa, pb, L):
        """The single-layer paths straight from a to b, cheapest first, as (cost, pts): the octile paths between
        them, and for a pad end its four axis exits (centre to the pad's edge along an axis, the turn outside the
        pad, the grid rule on pads) joined by an octile path. `legal` still judges each."""

        def exits(p, pad):
            p = qp(p)
            if pad is None or L not in pad.layers or pad.copper is None:
                return [(p,)]
            from .route_scene import _SIDE_ORDER, _SIDES

            x0, y0, x1, y1 = aabb(pad.copper)
            out = []
            taken = self._taken_sides(pad, p[0], p[1], L)
            for side in (sd for sd in _SIDE_ORDER if sd not in taken):
                dx, dy = _SIDES[side]
                edge = (x1 - p[0]) if dx > 0 else (p[0] - x0) if dx < 0 else (y1 - p[1]) if dy > 0 else (p[1] - y0)
                out.append((p, qp((p[0] + dx * max(edge, 0.0), p[1] + dy * max(edge, 0.0)))))
            return out

        seen = set()
        got = []
        for h in exits(a, pa):
            for t in exits(b, pb):
                ha, tb = h[-1], t[-1]
                mids = [()] if ha == tb else [octile_path(ha, tb, diagonal_first=d) for d in (True, False)]
                for mid in mids:
                    pts = _straight(_dedup([*h, *mid, *reversed(t)]))
                    if len(pts) < 2 or pts in seen or _sharp(pts) or not is_octilinear(pts):
                        continue
                    seen.add(pts)
                    got.append((run_cost(pts, self.nc, L), pts))
        got.sort(key=lambda cp: (cp[0], cp[1]))
        return got

    NECK_PROBE_MM = 5.0
    """How far past a pad's edge `_neck_short` looks for the first room full-width copper has: a measurement for
    the error only; the neck itself stays at most `PAD_NECK_MAX_MM`."""

    def _neck_short(self, p, pad) -> list[str]:
        """Postfix B13 (refutation neck r2): when the neck search found no route, and on every exit of `pad` that is
        narrower than the link the room for full-width copper (plus clearance) first opens past `PAD_NECK_MAX_MM`, the
        neck limit is what stops the link: one fact per such pad, with the distance at which each exit first has room
        (QFN-16 pin 10 at 3 A: 0.25 mm across, room first 1.3 mm past its edge, against the 1 mm limit). Empty when
        some exit has room within the limit (the neck was not what stopped it)."""
        from .constraints import PAD_NECK_MAX_MM
        from .route_scene import _SIDE_ORDER, _SIDES

        out: list[str] = []
        cx, cy = qp(p)
        box = pad.box()
        for L in self.layers:
            if L not in pad.layers:
                continue
            w = self.nc.width_on(L)
            firsts: list[tuple[str, float, float | None]] = []
            for side in _SIDE_ORDER:
                dx, dy = _SIDES[side]
                across = (box[3] - box[1]) if dx else (box[2] - box[0])
                if across >= w - 1e-9:
                    firsts = []
                    break  # a full-width exit: not a neck question on this layer
                wn = math.floor(across * 1e4 + 1e-6) / 1e4
                half = (box[2] - box[0]) / 2.0 if dx else (box[3] - box[1]) / 2.0
                first = None
                for k in range(1, int(round(self.NECK_PROBE_MM / NECK_STEP_MM)) + 1):
                    e = round(k * NECK_STEP_MM, 4)
                    end = qp((cx + dx * (half + e), cy + dy * (half + e)))
                    key = frozenset(((cx, cy), end))
                    had = key in self.necks
                    old = self.necks.get(key)
                    self.necks[key] = wn
                    try:
                        ok = self.legal(L, ((cx, cy), end)) and any(
                            self.cell_free(L, ix, iy) and self.legal(L, _dedup([end, *([] if qp(self.lat.pt(ix, iy)) == end else list(octile_path(end, self.lat.pt(ix, iy))))]) or [end])
                            for (ix, iy) in self.lat.near(end, rings=2)[:6]
                        )
                    finally:
                        if had:
                            self.necks[key] = old
                        else:
                            del self.necks[key]
                    if ok:
                        first = e
                        break
                if first is not None and first <= PAD_NECK_MAX_MM + 1e-9:
                    firsts = []
                    break  # this exit has room within the limit
                firsts.append((side, wn, first))
            if firsts:
                each = "; ".join(
                    f"{side} {wn:g} mm across, room {'first ' + format(first, 'g') + ' mm past its edge' if first is not None else 'nowhere within ' + format(self.NECK_PROBE_MM, 'g') + ' mm'}"
                    for side, wn, first in firsts
                )
                out.append(
                    f"{pad.owner} is narrower than the link's {w:g} mm on {L} on every exit, and a pad neck may run at most "
                    f"{PAD_NECK_MAX_MM:g} mm past the pad's edge before full width (direction.md §5b); full width plus "
                    f"{self.nc.rule.clearance if self.nc.rule is not None else 0:g} mm clearance has room: {each}"
                )
        return out

    def _narrow_pad(self, pa, pb) -> bool:
        """Is either terminal a pad narrower than this link's width on some layer, on some axis?"""
        for pad in (pa, pb):
            if pad is None:
                continue
            box = pad.box()
            for L in self.layers:
                if L in pad.layers and min(box[2] - box[0], box[3] - box[1]) < self.nc.width_on(L) - 1e-9:
                    return True
        return False

    def _search(self, a, b, *, la=None, lb=None, pa=None, pb=None):
        for _attempt in range(6):
            runs = self.astar(a, b, la=la, lb=lb, pa=pa, pb=pb)
            if runs is None:
                return None
            out = []
            ok = True
            plans = list(getattr(self, "_last_plans", []) or [])
            for L, pts in runs:
                if len(pts) < 2:
                    out.append((L, tuple(pts)))
                    continue
                pulled = self.pull(L, pts)
                if not self.legal(L, pulled):
                    ok = False
                    for (x, y) in pulled:
                        ix, iy = self.lat.cell((x, y))
                        self.banned.add((L, ix, iy))
                    break
                out.append((L, tuple(pulled)))
            if ok:
                self.groups = plans
                return out
        return None

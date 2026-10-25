"""The loop inductance of a routed board's current loops, measured (no gate yet): every declared `Loop()` and every
decoupling capacitor's loop, in nH, from the copper the board has (`docs/direction.md` §0.4c).

This replaces nothing yet. `DECAP_MM` and the loop-area budgets (`docs/audit-numbers.md` #25, #27, #55, #56) become
`L <= budget` once a rail declares its ripple and transient current (the budget is ripple / (di/dt)); that input does
not exist, so this module only measures, and a later step gates.

How a loop becomes conductors (`inductance.Bar`), per step of its stations (a `Loop()`'s `steps`; a decap loop is
IC supply pad -> cap supply pad -> cap ground pad -> IC ground pad):

- **a net step** is the shortest route through that net's copper between the two pads (tracks, arcs as two chords,
  vias, the pads' own copper), on the layers on the loop's side of its reference plane. A via of the plane's net goes
  down to the plane, and the plane carries the return (image theory, `inductance` item 5). A route through its own
  net's plane on the far side of the reference plane (a 4-layer board's 3V3 plane under its GND plane) goes down a via
  to the reference plane's surface, crosses the plate pair (`inductance.cavity_pair` between the two vias) and comes
  back up another.
- **a part step** is a straight bar between the two pad centres on the pad layer, as wide as the narrower pad across
  that line: the closure through the part. The part's own inductance (a capacitor's ESL, an IC's package) is its
  datasheet's, not the board's, and is not included.

The number is an **upper bound** on the high-frequency loop inductance under the plane's idealisation, for two reasons
that both only lower the true value: (1) each net step takes one route, and parallel copper lets the current divide;
(2) each conductor carries a uniform current, and at high frequency it crowds to the edges. At the inductive limit the
current takes the distribution of least magnetic energy (Kirchhoff's laws with pure inductances are the stationarity
conditions of 1/2 I^T L I under current conservation, and L is positive definite), so any admissible distribution -
one route, uniform current - stores at least as much: L_true <= L_measured. A budget check on it is conservative.

A loop gets a fact instead of a number when a closed form does not hold: no copper joins two stations on the loop's
side of its plane (a route through the plane's own layer, or below it, crosses the mirror), the stations sit on two
sides of a plane, more than `DISPLACED_MAX` of the ideal return current would flow where the plane has no copper, or
more than `DISPLACED_MAX` of a plate pair's field lies where either plate has none. The facts name where.
"""

from __future__ import annotations

import heapq
import math
from dataclasses import dataclass, field

from .inductance import Bar, OutOfRange, cavity_pair, loop_inductance

DISPLACED_MAX = 0.05
"""The image model's stated limit on the plane: at most this fraction of the ideal return current (the surface current
a perfect, unbounded plane would carry under the loop's tracks) may fall where the plane has no copper; the same limit
holds a plate pair's field. A screen, not an error bound: the ideal distribution is the energy minimum, so a small
displacement costs at second order, but a slot across the return path makes the current detour and can cost more than
its share suggests. It counts area and not direction, so it errs towards withholding. Past it the number is withheld
(a fact naming the nearest uncovered point), and openEMS is the tool that answers."""

LORENTZ_REACH = 5.0
"""How far either side of a track the return current is sampled, in heights above the plane: within 5 h lies
(2/pi) atan(5) = 87 % of a line current's image current; the tails beyond are left out of both the covered and the
total share alike."""

_TOUCH = 1e-3  # mm: two copper ends this close are one point (pcbc writes copper on a 1e-4 mm grid)

ANTIPAD_MM = 0.3
"""Where a via (or a through-hole pad) of another net passes through a plane, the plane has an antipad: a round hole of
the land's radius plus the zone's clearance (0.18 mm on pcbc's planes). The coverage checks count a disc of the land's
radius plus this as copper: a small round hole perturbs the field only near itself (its effect falls with the cube of
its size), and it is not a gap the return current must go around the way a slot or an edge is. Slots, voids and edges
still count."""


@dataclass(frozen=True)
class LoopMeasure:
    """One loop's inductance (nH), or the fact that stands in for it."""

    name: str  # "Loop line 52" or "decap C_MCU_HF"
    stations: tuple[str, ...]  # pad ids, in the loop's order
    nh: float | None
    fact: str = ""
    reference: str = ""  # "GND plane on B.Cu, 1.5475 mm under F.Cu's centre", or "no plane"
    conductors: int = 0
    vias: int = 0
    copper_mm: float = 0.0
    parallel: tuple[str, ...] = ()  # the net steps whose copper offers more than the route taken
    displaced: float | None = None  # the share of the ideal return current over no plane copper
    line: int | None = None
    by_step: tuple[tuple[str, float], ...] = ()  # (step, its conductors' rows of the sum, nH): where the inductance sits

    def text(self) -> str:
        head = f"{self.name}: {' -> '.join(self.stations)}"
        if self.nh is None:
            return f"{head}: no number: {self.fact}"
        par = f"; parallel copper on {', '.join(self.parallel)}" if self.parallel else ""
        disp = f"; {self.displaced * 100:.1f}% of the return over no plane copper" if self.displaced is not None else ""
        steps = ", ".join(f"{s} {v:.3f}" for s, v in self.by_step)
        return (
            f"{head}: at most {self.nh:.3f} nH ({steps}; {self.reference}; {self.conductors} conductors, {self.vias} via{'s' if self.vias != 1 else ''}, "
            f"{self.copper_mm:.2f} mm of copper{par}{disp})"
        )

    def to_dict(self) -> dict:
        return {
            "name": self.name,
            "stations": list(self.stations),
            "nh": None if self.nh is None else round(self.nh, 4),
            "fact": self.fact,
            "reference": self.reference,
            "conductors": self.conductors,
            "vias": self.vias,
            "copper_mm": round(self.copper_mm, 3),
            "parallel": list(self.parallel),
            "displaced": None if self.displaced is None else round(self.displaced, 4),
            "line": self.line,
            "by_step": [[s, round(v, 4)] for s, v in self.by_step],
            "text": self.text(),
        }


# ---------------------------------------------------------------------------------------------------------------------
# The board as this module reads it
# ---------------------------------------------------------------------------------------------------------------------


@dataclass
class _Board:
    stackup: object
    copper: list
    pads: dict  # pad id -> [PadGeom]
    planes: tuple  # (net, layer) of every filled zone
    zones: tuple
    depth: dict  # copper layer -> (top depth, bottom depth) from the board's top surface, mm
    nets: dict = field(default_factory=dict)  # net -> _Graph, per (net, side) key, built on demand
    edge_index: dict = field(default_factory=dict)  # (net, layer) -> _PolyIndex

    @classmethod
    def read(cls, text: str, stackup) -> "_Board":
        """The board text as KiCad wrote it: its copper (`gen.decompile`), its pads (`ampacity.board_pad_geoms`) and
        its filled zones (`route_verify.zones`; a plane is a zone KiCad filled)."""
        from .ampacity import board_pad_geoms
        from .gen import decompile
        from .route_verify import zones

        copper = [x for x in decompile(text, unique=False).copper if x.kind in ("seg", "arc", "via") and x.net]
        return cls.of(stackup, copper, board_pad_geoms(text, layers=stackup.copper_layers()), zones(text))

    @classmethod
    def of(cls, stackup, copper, pad_geoms, zones) -> "_Board":
        """From parts: `model.Copper` tracks, arcs and vias, `pads.PadGeom`s, `route_verify.Zone`s."""
        from .stackup import Copper as CuLayer

        pads: dict[str, list] = {}
        for g in pad_geoms:
            if g.num:
                pads.setdefault(f"{g.ref}.{g.num}", []).append(g)
        depth: dict[str, tuple[float, float]] = {}
        z = 0.0
        for m in stackup.stack:
            if isinstance(m, CuLayer):
                depth[m.layer] = (z, z + m.thickness_mm)
            z += m.thickness_mm
        planes = tuple(sorted({(zn.net, zn.layer) for zn in zones if zn.polys and zn.net}))
        return cls(stackup, list(copper), pads, planes, tuple(zones), depth)

    def centre(self, layer: str) -> float:
        t, b = self.depth[layer]
        return (t + b) / 2.0


@dataclass(frozen=True)
class _Side:
    """The half of the board a loop lives in: its reference plane (or none) and how high each allowed layer is."""

    plane: tuple[str, str] | None  # (net, layer)
    height: dict  # allowed copper layer -> centre height above the plane's facing surface (or above the board's bottom)
    words: str
    cavity: dict = field(default_factory=dict)  # net -> (layer, height): a plane of that net facing the reference plane
    # across the next dielectric, beyond it (node: 3V3 on In2.Cu, 1.065 mm under GND on In1.Cu)

    def z(self, layer: str) -> float:
        return self.height[layer]


def _side(board: _Board, layer: str) -> _Side:
    st = board.stackup
    found = st.height_to_reference(layer, board.planes, two_layer_pour=False)
    if found is None:
        bottom = max(b for _t, b in board.depth.values())
        h = {lay: round(bottom - board.centre(lay), 6) for lay in board.depth}
        return _Side(None, h, f"no plane above or below {layer}: free space")
    _h, ref = found
    net = next(n for n, lay in board.planes if lay == ref)
    top, bot = board.depth[ref]
    below = top > board.centre(layer)
    surface = top if below else bot
    h = {}
    for lay in board.depth:
        if lay == ref:
            continue
        v = surface - board.centre(lay) if below else board.centre(lay) - surface
        if v > 0:
            h[lay] = round(v, 6)
    cavity = {}
    beyond = st.plane_below(ref) if below else st.plane_above(ref)
    for n, lay in board.planes:
        if lay == beyond and n != net:
            cavity[n] = (lay, st.dielectric_between(ref, lay)[0])
    return _Side((net, ref), h, f"{net} plane on {ref}, {h[layer]:g} mm {'under' if below else 'over'} {layer}'s centre", cavity)


# ---------------------------------------------------------------------------------------------------------------------
# A net's copper as a graph on one side of a plane
# ---------------------------------------------------------------------------------------------------------------------

PLANE = ("PLANE", 0.0, 0.0)
CAVITY = ("CAVITY", 0.0, 0.0)


@dataclass
class _Graph:
    nodes: list = field(default_factory=list)  # (layer, x, y)
    adj: dict = field(default_factory=dict)  # i -> [(j, edge_id)]
    edges: list = field(default_factory=list)  # (i, j, kind, data, length)
    pad_node: dict = field(default_factory=dict)  # (pad id, layer) -> node
    _key: dict = field(default_factory=dict)

    def node(self, layer: str, x: float, y: float) -> int:
        k = (layer, round(x, 4), round(y, 4))
        got = self._key.get(k)
        if got is None:
            got = self._key[k] = len(self.nodes)
            self.nodes.append((layer, x, y))
            self.adj[got] = []
        return got

    def edge(self, i: int, j: int, kind: str, data, length: float) -> None:
        if i == j:
            return
        e = len(self.edges)
        self.edges.append((i, j, kind, data, length))
        self.adj[i].append((j, e))
        self.adj[j].append((i, e))


def _seg_dist(p, a, b) -> tuple[float, float]:
    """(distance from p to segment ab, the parameter of the closest point)."""
    dx, dy = b[0] - a[0], b[1] - a[1]
    L2 = dx * dx + dy * dy
    t = 0.0 if L2 == 0 else max(0.0, min(1.0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / L2))
    return math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy), t


def _pad_inside(g, layer: str, p) -> bool:
    from .route_verify import _inside

    return layer in g.cu_layers and any(_inside(s, p) for s in g.copper)


def _layers_between(stackup, a: str, b: str) -> list[str]:
    names = stackup.copper_layers()
    i, j = sorted((names.index(a), names.index(b)))
    return list(names[i : j + 1])


def _graph(board: _Board, net: str, side: _Side) -> _Graph:
    key = (net, side.plane, tuple(sorted(side.height)))
    got = board.nets.get(key)
    if got is not None:
        return got
    G = _Graph()
    allowed = side.height
    st = board.stackup
    plane_net = side.plane[0] if side.plane else None
    segs = []  # (layer, a, b, w)
    for x in board.copper:
        if x.net != net:
            continue
        if x.kind == "seg" and x.layer in allowed:
            segs.append((x.layer, tuple(x.a), tuple(x.b), float(x.width)))
        elif x.kind == "arc" and x.layer in allowed:
            segs.append((x.layer, tuple(x.a), tuple(x.mid), float(x.width)))
            segs.append((x.layer, tuple(x.mid), tuple(x.b), float(x.width)))
    vias = []  # (at, size, drill, layers spanned)
    for x in board.copper:
        if x.net == net and x.kind == "via":
            span = _layers_between(st, *(x.layers or ("F.Cu", "B.Cu")))
            vias.append((tuple(x.at), float(x.size or 0.0), float(x.drill or 0.0), span))
    pads = [(pid, g) for pid, gs in sorted(board.pads.items()) for g in gs if g.net == net]
    # split points on each segment: its own ends plus every other end that lands inside its copper
    cuts: list[list[tuple[float, tuple]]] = [[(0.0, s[1]), (1.0, s[2])] for s in segs]
    ends = [(s[0], p, s[3]) for s in segs for p in (s[1], s[2])]
    ends += [(lay, v[0], 0.0) for v in vias for lay in v[3] if lay in allowed]
    for k, (lay, a, b, w) in enumerate(segs):
        x0, y0, x1, y1 = min(a[0], b[0]) - w, min(a[1], b[1]) - w, max(a[0], b[0]) + w, max(a[1], b[1]) + w
        for lay2, p, _w2 in ends:
            if lay2 != lay or p == a or p == b or not (x0 <= p[0] <= x1 and y0 <= p[1] <= y1):
                continue
            d, t = _seg_dist(p, a, b)
            if d <= w / 2.0 and 0.0 < t < 1.0:
                cuts[k].append((t, (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))))
        # a track that runs through a pad (its ends outside it) joins it where it passes nearest the pad's centre
        for _pid, g in pads:
            if lay not in g.cu_layers:
                continue
            d, t = _seg_dist(g.at, a, b)
            q = (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))
            if 0.0 < t < 1.0 and q != a and q != b and _pad_inside(g, lay, q):
                cuts[k].append((t, q))
    for k, (lay, a, b, w) in enumerate(segs):
        pts = sorted(set(cuts[k]))
        for (t0, p0), (t1, p1) in zip(pts, pts[1:]):
            if math.dist(p0, p1) > 0.0:
                G.edge(G.node(lay, *p0), G.node(lay, *p1), "seg", (lay, p0, p1, w), math.dist(p0, p1))
    # contacts: two copper points on one layer that touch are one node (an end inside another track's copper was cut
    # into that track above; ends a hair apart are joined here)
    by_layer: dict[str, list[int]] = {}
    for i, (lay, x, y) in enumerate(G.nodes):
        by_layer.setdefault(lay, []).append(i)
    seg_on: dict[str, list[tuple[int, int, float, tuple]]] = {}
    for i, j, kind, data, _l in G.edges:
        if kind == "seg":
            (_lay, a, b, w) = data
            box = (min(a[0], b[0]) - w, min(a[1], b[1]) - w, max(a[0], b[0]) + w, max(a[1], b[1]) + w)
            seg_on.setdefault(data[0], []).append((i, j, w, box))
    for lay, ids in by_layer.items():
        for n1 in ids:
            p = G.nodes[n1][1:]
            for i, j, w, box in seg_on.get(lay, ()):
                if n1 in (i, j) or not (box[0] <= p[0] <= box[2] and box[1] <= p[1] <= box[3]):
                    continue
                d, t = _seg_dist(p, G.nodes[i][1:], G.nodes[j][1:])
                if d <= max(_TOUCH, w / 2.0) and (t in (0.0, 1.0)):
                    m = i if t == 0.0 else j
                    G.edge(n1, m, "contact", (lay, p, G.nodes[m][1:], w), d)
    # vias: a node per allowed layer it spans, joined to what touches its land, and a barrel between allowed layers
    for at, size, drill, span in vias:
        here = [lay for lay in span if lay in allowed]
        vn = {lay: G.node(lay, *at) for lay in here}
        for lay in here:
            for n1 in by_layer.get(lay, ()):
                d = math.dist(G.nodes[n1][1:], at)
                if n1 != vn[lay] and d <= max(_TOUCH, size / 2.0):
                    G.edge(n1, vn[lay], "contact", (lay, G.nodes[n1][1:], at, size), d)
        r = drill / 2.0 + st.via_plating_mm / 2.0
        for la, lb in zip(here, here[1:]):
            G.edge(vn[la], vn[lb], "via", (at, la, lb, r), abs(side.z(la) - side.z(lb)))
        if plane_net == net and side.plane[1] in span and here:
            top = min(here, key=lambda lay: side.z(lay))  # the allowed layer nearest the plane
            G.edge(vn[top], G.node(*PLANE), "via", (at, top, None, r), side.z(top))
        if net in side.cavity and side.cavity[net][0] in span and side.plane[1] in span and here:
            # through the reference plane's antipad to this net's own plane beyond it: above the reference plane the
            # barrel is a conductor like any via; in the plate pair it is `_cavity_nh`'s
            top = min(here, key=lambda lay: side.z(lay))
            G.edge(vn[top], G.node(*CAVITY), "cvia", (at, top, r, size), side.z(top) + side.cavity[net][1])
    # pads: a node at the centre on each allowed layer, joined by a stub to every copper point inside it
    by_layer = {}
    for i, (lay, _x, _y) in enumerate(G.nodes):
        by_layer.setdefault(lay, []).append(i)
    from .route_geom import aabb

    for pid, g in pads:
        boxes = [aabb(sh) for sh in g.copper]
        if not boxes:
            continue
        bx = (min(b[0] for b in boxes), min(b[1] for b in boxes), max(b[2] for b in boxes), max(b[3] for b in boxes))
        for lay in sorted(g.cu_layers):
            if lay not in allowed:
                continue
            pn = G.node(lay, *g.at)
            G.pad_node[(pid, lay)] = pn
            for n1 in by_layer.get(lay, ()):
                q = G.nodes[n1][1:]
                if n1 == pn or not (bx[0] <= q[0] <= bx[2] and bx[1] <= q[1] <= bx[3]):
                    continue
                if _pad_inside(g, lay, q):
                    G.edge(n1, pn, "pad", (lay, q, tuple(g.at), pid), math.dist(q, g.at))
        if g.hole is not None and plane_net == net and side.plane[1] in g.cu_layers:
            here = [lay for lay in sorted(g.cu_layers) if lay in allowed]
            if here:
                top = min(here, key=lambda lay: side.z(lay))
                G.edge(G.pad_node[(pid, top)], G.node(*PLANE), "via", (tuple(g.at), top, None, g.hole.r), side.z(top))
    board.nets[key] = G
    return G


def _route(G: _Graph, src: int, dst: int, banned: frozenset = frozenset()) -> list[int] | None:
    """The shortest route (by copper length) from node src to node dst, as edge ids; None when there is none."""
    dist = {src: 0.0}
    prev: dict[int, int] = {}
    heap = [(0.0, src)]
    while heap:
        d, n = heapq.heappop(heap)
        if n == dst:
            break
        if d > dist.get(n, math.inf):
            continue
        for m, e in G.adj[n]:
            if e in banned:
                continue
            nd = d + G.edges[e][4]
            if nd < dist.get(m, math.inf) - 1e-12:
                dist[m] = nd
                prev[m] = e
                heapq.heappush(heap, (nd, m))
    if dst not in dist:
        return None
    out = []
    n = dst
    while n != src:
        e = prev[n]
        out.append(e)
        i, j = G.edges[e][0], G.edges[e][1]
        n = i if j == n else j
    return out[::-1]


# ---------------------------------------------------------------------------------------------------------------------
# Stations to conductors
# ---------------------------------------------------------------------------------------------------------------------


def _pad(board: _Board, pid: str, near=None):
    gs = board.pads.get(pid) or []
    if not gs:
        return None
    if near is None or len(gs) == 1:
        return gs[0]
    return min(gs, key=lambda g: math.dist(g.at, near))


def _across(g, u) -> float:
    """The pad's copper extent across the direction u (a unit 2-D vector)."""
    n = (-u[1], u[0])
    lo, hi = math.inf, -math.inf
    for s in g.copper:
        for p in s.pts:
            v = (p[0] - g.at[0]) * n[0] + (p[1] - g.at[1]) * n[1]
            lo, hi = min(lo, v - s.r), max(hi, v + s.r)
    return hi - lo if hi > lo else 0.0


@dataclass
class _Chain:
    """Conductors in order with the step each came from."""

    bars: list = field(default_factory=list)
    steps: list = field(default_factory=list)
    vias: int = 0
    cavities: list = field(default_factory=list)  # (step, net, via in (at, r), via out (at, r), plate gap)


def _add(ch: _Chain, bar: Bar, step: str) -> None:
    """Append a conductor, merged into the last one when it continues it in a straight line with the same section."""
    if ch.bars:
        last = ch.bars[-1]
        if (
            last.kind == bar.kind == "bar"
            and abs(last.w - bar.w) < 1e-9
            and abs(last.t - bar.t) < 1e-9
            and math.dist(last.b, bar.a) < 1e-9
            and abs(last.unit[0] * bar.unit[1] - last.unit[1] * bar.unit[0]) < 1e-9
            and last.unit[0] * bar.unit[0] + last.unit[1] * bar.unit[1] > 0
            and ch.steps[-1] == step
        ):
            ch.bars[-1] = Bar(last.a, bar.b, last.w, last.t, "bar", last.label)
            return
    ch.bars.append(bar)
    ch.steps.append(step)


def _net_step(board: _Board, side: _Side, net: str, pa, pb, layer: str, ch: _Chain, step: str) -> tuple[str | None, bool]:
    """Append the route of net `net` from pad pa to pad pb; (a fact when there is none, whether other copper joins them)."""
    G = _graph(board, net, side)
    a = G.pad_node.get((f"{pa.ref}.{pa.num}", layer))
    b = G.pad_node.get((f"{pb.ref}.{pb.num}", layer))
    if a is None or b is None:
        return f"{pa.ref}.{pa.num} or {pb.ref}.{pb.num} is not on {layer}", False
    path = _route(G, a, b)
    if path is None:
        where = f"on {', '.join(sorted(side.height))}" + (f" or through the {side.plane[0]} plane" if side.plane and side.plane[0] == net else "")
        return f"no copper of {net} joins {pa.ref}.{pa.num} to {pb.ref}.{pb.num} {where} (a route through {side.plane[1] if side.plane else 'another layer'} or beyond it is outside the model)", False
    t_of = {lay: board.stackup.copper_t(lay) for lay in side.height}
    cur = a
    entry = None
    for e in path:
        i, j, kind, data, length = G.edges[e]
        nxt = j if i == cur else i
        p, q = G.nodes[cur], G.nodes[nxt]
        if kind in ("seg", "pad", "contact") and length > 0.0:
            # a contact is copper that overlaps (an end inside another track's end or a via's land): the narrower
            # copper's width carries it
            lay = p[0]
            if kind in ("seg", "contact"):
                w = data[3]
            else:  # a stub inside a pad: as wide as the pad across it
                w = _across(_pad(board, data[3], data[2]), _unit(p[1:], q[1:])) or 0.1
            z = side.z(lay)
            _add(ch, Bar((p[1], p[2], z), (q[1], q[2], z), w, t_of[lay], "bar", f"{net} {kind} on {lay}"), step)
        elif kind == "via":
            at, la, lb, r = data
            za = side.z(p[0]) if p[0] != "PLANE" else 0.0
            zb = side.z(q[0]) if q[0] != "PLANE" else 0.0
            if abs(za - zb) > 0.0:
                _add(ch, Bar((at[0], at[1], za), (at[0], at[1], zb), r, 0.0, "tube", f"{net} via at ({at[0]:g},{at[1]:g})"), step)
                ch.vias += 1
        elif kind == "cvia":
            at, top, r, size = data
            zt = side.z(top)
            down = q[0] == "CAVITY"
            _add(ch, Bar((at[0], at[1], zt if down else 0.0), (at[0], at[1], 0.0 if down else zt), r, 0.0, "tube", f"{net} via at ({at[0]:g},{at[1]:g})"), step)
            ch.vias += 1
            if down:
                entry = (at, r, size)
            else:
                ch.cavities.append((step, net, entry, (at, r, size), side.cavity[net][1]))
        cur = nxt
    # another route between the two pads once this one's conductors are removed
    banned = frozenset(e for e in path if G.edges[e][2] in ("seg", "via", "pad"))
    other = _route(G, a, b, banned) is not None
    return None, other


def _unit(p, q):
    d = math.dist(p, q)
    return ((q[0] - p[0]) / d, (q[1] - p[1]) / d) if d else (1.0, 0.0)


def _part_step(board: _Board, side: _Side, pa, pb, layer: str, ch: _Chain, step: str) -> str | None:
    if math.dist(pa.at, pb.at) == 0.0:
        return f"{pa.ref}.{pa.num} and {pb.ref}.{pb.num} share a centre"
    u = _unit(pa.at, pb.at)
    w = min(x for x in (_across(pa, u), _across(pb, u)) if x > 0) if any(x > 0 for x in (_across(pa, u), _across(pb, u))) else 0.1
    z = side.z(layer)
    t = board.stackup.copper_t(layer)
    _add(ch, Bar((pa.at[0], pa.at[1], z), (pb.at[0], pb.at[1], z), w, t, "bar", f"{pa.ref} body"), step)
    return None


# ---------------------------------------------------------------------------------------------------------------------
# The plane under the loop
# ---------------------------------------------------------------------------------------------------------------------


class _PolyIndex:
    """Even-odd point-in-polygon over a zone's filled islands, its edges bucketed by row so a query reads a few."""

    def __init__(self, polys, row: float = 0.25):
        self.row = row
        self.rows: dict[int, list[tuple[float, float, float, float]]] = {}
        for poly in polys:
            n = len(poly)
            for k in range(n):
                (x0, y0), (x1, y1) = poly[k], poly[(k + 1) % n]
                if y0 == y1:
                    continue
                lo, hi = min(y0, y1), max(y0, y1)
                for r in range(math.floor(lo / row), math.floor(hi / row) + 1):
                    self.rows.setdefault(r, []).append((x0, y0, x1, y1))

    def inside(self, x: float, y: float) -> bool:
        c = False
        for x0, y0, x1, y1 in self.rows.get(math.floor(y / self.row), ()):
            if (y0 > y) != (y1 > y) and x < x0 + (y - y0) / (y1 - y0) * (x1 - x0):
                c = not c
        return c


def _displaced(board: _Board, side: _Side, bars) -> tuple[float, tuple | None]:
    """The share of the ideal return current that falls where the plane has no copper: under each horizontal conductor
    at height h, a line current's image current per unit length is (1/pi) h / (h^2 + x^2) at lateral distance x; it is
    sampled at equal-current offsets x = h tan(theta), theta uniform within `LORENTZ_REACH` heights, every h/2 along.
    Also the uncovered sample nearest its conductor: (x, y, lateral mm, the conductor's label), or None. An antipad
    counts as copper (`ANTIPAD_MM`)."""
    idx = _plane_index(board, *side.plane)
    holes = _antipads(board, *side.plane)
    th = math.atan(LORENTZ_REACH)
    n_across = 12
    offs = [math.tan(-th + (k + 0.5) * 2 * th / n_across) for k in range(n_across)]
    total = miss = 0.0
    worst = None
    for b in bars:
        if b.kind != "bar":
            continue
        h = b.a[2]
        L = b.length
        n_along = max(2, int(math.ceil(L / (h / 2.0))))
        u = b.unit
        nx, ny = -u[1], u[0]
        wgt = L / n_along / n_across
        for i in range(n_along):
            s = (i + 0.5) * L / n_along
            cx, cy = b.a[0] + u[0] * s, b.a[1] + u[1] * s
            for o in offs:
                total += wgt
                x, y = cx + nx * o * h, cy + ny * o * h
                if not idx.inside(x, y) and not holes.inside(x, y):
                    miss += wgt
                    if worst is None or abs(o * h) < worst[2]:
                        worst = (round(x, 3), round(y, 3), round(abs(o * h), 3), b.label)
    return (miss / total if total else 0.0), worst


class _Discs:
    """Discs (centre, radius) bucketed on a 1 mm grid: is a point inside any?"""

    def __init__(self, discs):
        self.cells: dict[tuple[int, int], list] = {}
        for (x, y), r in discs:
            for i in range(math.floor(x - r), math.floor(x + r) + 1):
                for j in range(math.floor(y - r), math.floor(y + r) + 1):
                    self.cells.setdefault((i, j), []).append((x, y, r))

    def inside(self, x: float, y: float) -> bool:
        return any(math.hypot(x - cx, y - cy) < r for cx, cy, r in self.cells.get((math.floor(x), math.floor(y)), ()))


def _antipads(board: _Board, net: str, layer: str) -> _Discs:
    """The antipads of the plane `net` pours on `layer`: every via and through-hole pad of another net that passes
    through `layer`, as a disc of its land's radius plus `ANTIPAD_MM`."""
    key = ("antipads", net, layer)
    got = board.edge_index.get(key)
    if got is None:
        discs = []
        for x in board.copper:
            if x.kind == "via" and x.net != net and layer in _layers_between(board.stackup, *(x.layers or ("F.Cu", "B.Cu"))):
                discs.append((tuple(x.at), float(x.size or 0.0) / 2.0 + ANTIPAD_MM))
        for gs in board.pads.values():
            for g in gs:
                if g.hole is not None and g.net != net and layer in g.cu_layers:
                    from .route_geom import aabb

                    bx = [aabb(sh) for sh in g.copper] or [aabb(g.hole)]
                    rad = max(max(b[2] - b[0], b[3] - b[1]) for b in bx) / 2.0
                    discs.append((tuple(g.at), rad + ANTIPAD_MM))
        got = board.edge_index[key] = _Discs(discs)
    return got


def _plane_index(board: _Board, net: str, layer: str) -> _PolyIndex:
    idx = board.edge_index.get((net, layer))
    if idx is None:
        polys = [p for z in board.zones if z.net == net and z.layer == layer for p in z.polys]
        idx = board.edge_index[(net, layer)] = _PolyIndex(polys)
    return idx


def _cavity_displaced(board: _Board, side: _Side, net: str, a, ra: float, b, rb: float) -> tuple[float, tuple | None]:
    """The share of the plate pair's field energy between two vias that lies where either plate has no copper: the field
    is the two-wire line's, energy density proportional to |1/(p - a) - 1/(p - b)|^2 (p, a, b as complex numbers),
    sampled on a grid of s/8 reaching 1.5 s past the pair. Inside a barrel the field is zero (the points are left out);
    an antipad counts as copper (`ANTIPAD_MM`)."""
    ref = _plane_index(board, *side.plane)
    own = _plane_index(board, net, side.cavity[net][0])
    ref_holes = _antipads(board, *side.plane)
    own_holes = _antipads(board, net, side.cavity[net][0])
    sep = math.dist(a, b)
    cell = sep / 8.0
    x0, x1 = min(a[0], b[0]) - 1.5 * sep, max(a[0], b[0]) + 1.5 * sep
    y0, y1 = min(a[1], b[1]) - 1.5 * sep, max(a[1], b[1]) + 1.5 * sep
    za, zb = complex(*a), complex(*b)
    total = miss = 0.0
    worst = None
    nx, ny = int(math.ceil((x1 - x0) / cell)), int(math.ceil((y1 - y0) / cell))
    for i in range(nx):
        for j in range(ny):
            p = complex(x0 + (i + 0.5) * cell, y0 + (j + 0.5) * cell)
            if abs(p - za) < ra or abs(p - zb) < rb:
                continue
            wgt = abs(1 / (p - za) - 1 / (p - zb)) ** 2
            total += wgt
            x, y = p.real, p.imag
            if not ((ref.inside(x, y) or ref_holes.inside(x, y)) and (own.inside(x, y) or own_holes.inside(x, y))):
                miss += wgt
                if worst is None or wgt > worst[2]:
                    worst = (round(p.real, 3), round(p.imag, 3), wgt)
    return (miss / total if total else 0.0), worst


# ---------------------------------------------------------------------------------------------------------------------
# Loops
# ---------------------------------------------------------------------------------------------------------------------


def measure(board: _Board, name: str, stations, steps, *, line: int | None = None) -> LoopMeasure:
    """One loop: `stations` are pad ids in order, `steps[i]` ("net X" or "part R") joins station i to station i + 1.
    A closed form asked outside its range anywhere on the way is the loop's fact."""
    try:
        return _measure(board, name, tuple(stations), tuple(steps), line)
    except OutOfRange as e:
        return LoopMeasure(name, tuple(stations), None, str(e), line=line)


def _measure(board: _Board, name: str, stations, steps, line) -> LoopMeasure:
    pads = []
    prev = None
    for pid in stations:
        g = _pad(board, pid, prev.at if prev is not None else None)
        if g is None:
            return LoopMeasure(name, stations, None, f"{pid} is not a pad of the board", line=line)
        pads.append(g)
        prev = g
    first = pads[0]
    bare = next((g for g in pads if not g.cu_layers), None)
    if bare is not None:
        return LoopMeasure(name, stations, None, f"{bare.ref}.{bare.num} has no copper layer", line=line)
    home = "F.Cu" if "F.Cu" in first.cu_layers else sorted(first.cu_layers)[0]
    side = _side(board, home)
    for g in pads:
        if not (g.cu_layers & set(side.height)):
            return LoopMeasure(name, stations, None, f"{g.ref}.{g.num} is on {', '.join(sorted(g.cu_layers))}, the other side of {side.words}; one image plane cannot model it", side.words, line=line)
    ch = _Chain()
    parallel = []
    n = len(stations)
    for k in range(n):
        pa, pb = pads[k], pads[(k + 1) % n]
        lay = home if home in pa.cu_layers and home in pb.cu_layers else sorted((pa.cu_layers & pb.cu_layers & set(side.height)) or {home})[0]
        kind, _, what = steps[k].partition(" ")
        if kind == "net":
            fact, other = _net_step(board, side, what, pa, pb, lay, ch, steps[k])
            if fact:
                return LoopMeasure(name, stations, None, fact, side.words, line=line)
            if other:
                parallel.append(what)
        else:
            fact = _part_step(board, side, pa, pb, lay, ch, steps[k])
            if fact:
                return LoopMeasure(name, stations, None, fact, side.words, line=line)
    bars = ch.bars  # broken only where a route enters and leaves the plane (`loop_inductance` closes it by images)
    disp = None
    if side.plane is not None:
        disp, worst = _displaced(board, side, bars)
        if disp > DISPLACED_MAX:
            near = f"; the nearest such point is ({worst[0]:g},{worst[1]:g}), {worst[2]:g} mm beside the {worst[3]}" if worst else ""
            return LoopMeasure(
                name, stations, None,
                f"{disp * 100:.1f}% of the ideal return current under the loop falls where the {side.plane[0]} plane on {side.plane[1]} has no copper "
                f"(the image model holds to {DISPLACED_MAX * 100:g}%){near}",
                side.words, len(bars), ch.vias, sum(b.length for b in bars), tuple(parallel), disp, line,
            )
    cav_nh = 0.0
    cav_terms: dict[str, float] = {}
    for st, net, (a, ra, sa), (b, rb, sb), gap in ch.cavities:
        frac, worst = _cavity_displaced(board, side, net, a, ra, b, rb)
        if frac > DISPLACED_MAX:
            near = f"; the nearest such point is ({worst[0]:g},{worst[1]:g})" if worst else ""
            return LoopMeasure(
                name, stations, None,
                f"{frac * 100:.1f}% of the field between the {net} vias at ({a[0]:g},{a[1]:g}) and ({b[0]:g},{b[1]:g}) lies where the "
                f"{side.plane[0]} plane on {side.plane[1]} or the {net} plane on {side.cavity[net][0]} has no copper "
                f"(the plate-pair formula holds to {DISPLACED_MAX * 100:g}%){near}",
                side.words, len(bars), ch.vias, sum(c.length for c in bars), tuple(parallel), disp, line,
            )
        v = cavity_pair(math.dist(a, b), ra, rb, gap)
        cav_nh += v
        cav_terms[st] = cav_terms.get(st, 0.0) + v
    try:
        res = loop_inductance(bars, plane=side.plane is not None, tol=1e-6)
    except OutOfRange as e:
        return LoopMeasure(name, stations, None, str(e), side.words, len(bars), ch.vias, line=line)
    by: dict[str, float] = dict(cav_terms)
    for st, r in zip(ch.steps, res.rows):
        by[st] = by.get(st, 0.0) + r
    words = side.words
    if ch.cavities:
        words += "; " + ", ".join(f"{net} plane on {side.cavity[net][0]} {gap:g} mm beyond it (plate pair {cavity_pair(math.dist(a, b), ra, rb, gap):.3f} nH)" for _st, net, (a, ra, _sa), (b, rb, _sb), gap in ch.cavities)
    return LoopMeasure(
        name, stations, res.nh + cav_nh, "", words, len(bars), ch.vias, sum(c.length for c in bars), tuple(parallel), disp, line,
        tuple((st, by[st]) for st in dict.fromkeys(steps) if st in by),
    )


def decap_loops(design, board: _Board, skip=()) -> list[tuple[str, tuple[str, ...], tuple[str, ...]]]:
    """The decoupling loops `route_checks.check_loops` guesses, read off the routed board: each two-pad capacitor between
    a `Power()` net and a `Ground()` net, the nearest IC pad on its power net (an IC: a part with more than two pads),
    and that IC's ground pad nearest the capacitor's ground pad. (cap, stations, steps), stations in loop order."""
    power = {n for n, net in design.nets.items() if getattr(net, "kind", "") == "power"}
    ground = {n for n, net in design.nets.items() if getattr(net, "kind", "") == "ground"}
    by_ref: dict[str, list] = {}
    for pid, gs in board.pads.items():
        for g in gs:
            by_ref.setdefault(g.ref, []).append(g)
    ics = sorted(r for r, gs in by_ref.items() if len({g.num for g in gs}) > 2)
    out = []
    for ref in sorted(by_ref):
        gs = by_ref[ref]
        if not ref.startswith("C") or len({g.num for g in gs}) != 2 or ref in skip:
            continue
        pnet = next((g.net for g in sorted(gs, key=lambda g: g.num) if g.net in power), None)
        gnet = next((g.net for g in sorted(gs, key=lambda g: g.num) if g.net in ground), None)
        if pnet is None or gnet is None:
            continue
        cp = next(g for g in gs if g.net == pnet)
        cg = next(g for g in gs if g.net == gnet)
        best = None
        for ic in ics:
            for g in by_ref[ic]:
                if g.net == pnet:
                    d = math.dist(g.at, cp.at)
                    if best is None or (d, ic, g.num) < best[:3]:
                        best = (d, ic, g.num, g)
        if best is None:
            continue
        _d, ic, _num, ip = best
        igs = [g for g in by_ref[ic] if g.net == gnet]
        if not igs:
            continue
        ig = min(igs, key=lambda g: (math.dist(g.at, cg.at), g.num))
        stations = (f"{ic}.{ip.num}", f"{ref}.{cp.num}", f"{ref}.{cg.num}", f"{ic}.{ig.num}")
        out.append((ref, stations, (f"net {pnet}", f"part {ref}", f"net {gnet}", f"part {ic}")))
    return out


def measure_loops(text: str, design, cs, *, board: _Board | None = None) -> list[LoopMeasure]:
    """Every declared `Loop()` and every decap loop no `Loop()` names, measured on the board text (or on `board`, a
    `_Board` already read): the function the build's report calls (`build.text_gates`, `loop_inductance`). Measurement
    only: nothing here fails a build."""
    if cs is None:
        return []
    if board is None:
        board = _Board.read(text, cs.stackup)
    out = []
    named: set[str] = set()
    for lp in getattr(cs, "loops", ()):
        named.update(lp.parts)
        out.append(measure(board, f"Loop line {lp.line}", lp.pads, lp.steps, line=lp.line))
    for cap, stations, steps in decap_loops(design, board, skip=named):
        out.append(measure(board, f"decap {cap}", stations, steps))
    return out


def loop_lines(rows) -> list[str]:
    return [r.text() for r in rows]

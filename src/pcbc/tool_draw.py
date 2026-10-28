"""`pcbc tool draw`: the router the AI uses (owner, 2026-10-24, `docs/direction.md` §0.4b; `docs/ai-tools.md` §17).

    pcbc tool draw B NET --pts "x,y;x,y@B.Cu;..." [--pts ...] [--layer L] [--width W] [--link NET:A->B]
                         [--vias-max N] [--via-size D] [--via-drill d] [--dry]
    pcbc tool draw B --pair P,N --pts "x,y;..." [--layer L] [--dry]

The AI gives polylines; draw puts them on the grid rules (`docs/direction.md` §5d) as a guide. It never refuses a
point for where it is; it reports every point it moved, and by how much, and every corner it put in, as facts:

1. **Points.** A point inside a pad of the net (on a layer the copper uses there) goes to the pad's centre; one inside a
   via of the net, to the via's centre; any other point to the nearest point of the 0.05 mm grid
   (`pcb_place.PLACE_GRID_MM`). Integer nanometres throughout, so the copper is exact.
2. **Legs.** Every leg is made exactly 0, 45 or 90 degrees, and a leg out of or into a pad of the net runs along a pad
   axis through the pad's centre with its jog outside the pad (`route_grid.entry_breach`, the judge's own rule): draw
   puts in the corner (or, at a pad, an axis stub out past the pad's copper and a corner) whose turns are gentlest.
   Where every such corner would leave a leg under the 0.2 mm minimum segment (`route_geom.MICRO_MM`), a point that is
   not a pad's or a via's centre moves onto the nearest 0/45/90 ray from the point before it instead.
3. **Layer changes.** `x,y@L` changes the copper's layer to L at that point, and draw places the net's via there, or the
   link's via group when its physics has one (`ViaGroup`: a flow-through line along the leg leaving the point, else back
   along the leg arriving; its count re-asked of the lumped model at the pitch it gets, as the router does).

Owner, 2026-10-24 (`docs/direction.md` §0.4b): draw fixes the geometry and reports what it changed; it does not leave
fixable geometry for the commit to refuse (`docs/ai-tools.md` §17.7). So, after the steps above:

4. **45 degree turns** (`cut_corners`): every turn of 90 degrees or more on one layer (KiCad's `track_angle`, `dru.py`:
   135 degrees or more between segments) is cut into 45 degree turns, the smallest legal cut with no leg under 0.2 mm;
   where a pad's stub leaves no room, the leg beyond the corner moves out parallel to itself. A layer change with a via
   group at such a corner is cut too, the change at the cut's end on the leg its group lies along.
5. **A via out of a pad** (`move_changes`): a via, or a barrel of a group, in or against an SMD pad of its net (fab
   refuses via-in-pad) moves along the leg that keeps the pad joined to the nearest legal spot. At a through-hole pad on
   both layers the pad is the layer change: no via.
6. **The pad neck** (`neck_legs`, decision 1, §5b): a leg into a station pad narrower than the link, not legal at full
   width, runs at the pad's width for the shortest legal step past its edge (at most 1 mm), then at full width.

`--pair P,N` draws a Pair as one object (`cmd_draw_pair`): the polyline is the centreline, the halves its offsets at the
compiled pitch (`route_pair`'s model), each joined to its pads by `join_paths`.

The copper is then judged as `route`'s copper is (`tool._judge`: every clearance rule, the grid rules, the link's junction
rule, the path gates), against the via budget (`via_budget.left`, as `route` spends it), and refused only for what the
snapped copper itself breaks. The width and the vias may only tighten the compiled physics (`tool.narrow`). The result
lists the net's open links before and after, as `route` does.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, replace

from .pcb_place import PLACE_GRID_MM
from .route_geom import MICRO_MM

GRID_NM = int(round(PLACE_GRID_MM * 1e6))
MICRO_NM = int(round(MICRO_MM * 1e6))
DIRS = ((1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1))
AXES = ((1, 0), (0, 1), (-1, 0), (0, -1))


def _nm(v: float) -> int:
    return int(round(float(v) * 1e6))


def _mm(n: int) -> float:
    return n / 1e6 if n else 0.0


def _ptmm(p) -> tuple[float, float]:
    return (_mm(p[0]), _mm(p[1]))


def _grid(n: int) -> int:
    return int(round(n / GRID_NM)) * GRID_NM


def _on_grid(p) -> bool:
    return p[0] % GRID_NM == 0 and p[1] % GRID_NM == 0


def _dir(a, b):
    """The unit 0/45/90 direction of a -> b, or None (zero length, or off 0/45/90)."""
    dx, dy = b[0] - a[0], b[1] - a[1]
    if dx == 0 and dy == 0:
        return None
    if dx == 0 or dy == 0 or abs(dx) == abs(dy):
        return ((dx > 0) - (dx < 0), (dy > 0) - (dy < 0))
    return None


def _near_dir(a, b):
    """The 0/45/90 direction nearest a -> b (for scoring a corner's turn against a leg not yet made)."""
    dx, dy = b[0] - a[0], b[1] - a[1]
    if dx == 0 and dy == 0:
        return None
    return DIRS[round(math.atan2(dy, dx) / (math.pi / 4)) % 8]


def _turn(d1, d2) -> int:
    """The turn between two 0/45/90 directions, in 45 degree steps (0 straight on, 4 back)."""
    if d1 is None or d2 is None:
        return 0
    d = abs(DIRS.index(d1) - DIRS.index(d2)) % 8
    return min(d, 8 - d)


def _len(a, b) -> float:
    return math.hypot(b[0] - a[0], b[1] - a[1])


def _fmt(p) -> str:
    return f"({_mm(p[0]):g},{_mm(p[1]):g})"


@dataclass
class Vertex:
    """One vertex of a polyline as draw lays it: where it is (nm), the layer the copper arrives and leaves on (they
    differ at a layer change: the via), what it is snapped to (`pad`/`via`: a centre, fixed; `tee`: a tee's point, fixed;
    `grid`; `corner`: put in by draw), and the AI's own point and its number in the polyline (0 for a corner)."""

    at: tuple[int, int]
    layer_in: str
    layer_out: str
    kind: str = "grid"
    owner: str = ""
    pad: object = None
    given: tuple | None = None
    index: int = 0
    why: str = ""

    @property
    def fixed(self) -> bool:
        return self.kind in ("pad", "via", "tee")

    @property
    def via(self) -> bool:
        return self.layer_in != self.layer_out


# --- parsing ------------------------------------------------------------------------------------------


def parse_pts(specs: list[str]) -> list[tuple[str | None, list[tuple[tuple[float, float], str | None]]]]:
    """`--pts` (repeatable, `|` between polylines) -> [(the polyline's start layer or None, [((x, y), layer or None)])].
    A polyline may start `L:` (its start layer). Raises ValueError with the text it cannot read."""
    out = []
    for spec in specs:
        for poly in spec.split("|"):
            poly = poly.strip()
            if not poly:
                continue
            start = None
            head = poly.split(";", 1)[0]
            if ":" in head:
                start, poly = (x.strip() for x in poly.split(":", 1))
            pts = []
            for tok in poly.split(";"):
                tok = tok.strip()
                if not tok:
                    continue
                lay = None
                if "@" in tok:
                    tok, lay = (x.strip() for x in tok.split("@", 1))
                try:
                    x, y = (float(v) for v in tok.split(","))
                except ValueError:
                    raise ValueError(f"--pts: {tok!r} is not x,y[@L]") from None
                if not (math.isfinite(x) and math.isfinite(y)):
                    raise ValueError(f"--pts: {tok!r} is not a finite point")
                pts.append(((x, y), lay or None))
            if pts:
                out.append((start, pts))
    return out


# --- pads and stubs -----------------------------------------------------------------------------------


def _pad_on(v: Vertex, layer: str):
    return v.pad if (v.kind == "pad" and v.pad is not None and layer in v.pad.layers) else None


def _breach(a, b, pad) -> bool:
    """Does the leg a -> b enter (or leave) `pad` other than along a pad axis through its centre (`route_grid`)?"""
    from .route_grid import ENTRY_EPS_MM, in_pad_mm, on_axis_through

    if pad is None or a == b:
        return False
    A, B = _ptmm(a), _ptmm(b)
    return in_pad_mm(A, B, pad.copper) > ENTRY_EPS_MM and not on_axis_through(A, B, pad.at())


def _centre(pad) -> tuple[int, int]:
    c = pad.at()
    return (_nm(c[0]), _nm(c[1]))


def _extent(pad, d) -> int:
    """How far the pad's copper reaches from its centre along the axis `d` (nm)."""
    c = pad.at()
    sh = pad.copper
    return _nm(max((p[0] - c[0]) * d[0] + (p[1] - c[1]) * d[1] for p in sh.pts) + sh.r)


def stub(pad, toward) -> tuple[int, int]:
    """Where a leg out of (or into) `pad` turns: along the pad axis nearest the way to `toward` (a tie: the axis the pad
    is longer on, so the copper leaves by a short side), past the pad's copper by a grid step and at least the minimum
    segment from the centre, on a grid line across the axis."""
    c = _centre(pad)
    vx, vy = toward[0] - c[0], toward[1] - c[1]
    d = min(AXES, key=lambda e: (-(vx * e[0] + vy * e[1]), -_extent(pad, e), AXES.index(e)))
    t = max(_extent(pad, d) + GRID_NM, MICRO_NM)
    s = d[0] or d[1]
    along = (c[0] if d[0] else c[1]) + s * t
    g = (math.ceil(along / GRID_NM) if s > 0 else math.floor(along / GRID_NM)) * GRID_NM
    return (g, c[1]) if d[0] else (c[0], g)


def _octile(a, b, diagonal_first: bool = True) -> list[tuple[int, int]]:
    """The corner of the two-leg 0/45/90 path a -> b ([] when a -> b is 0/45/90 already)."""
    dx, dy = b[0] - a[0], b[1] - a[1]
    if dx == 0 or dy == 0 or abs(dx) == abs(dy):
        return []
    run = min(abs(dx), abs(dy))
    sx, sy = (1 if dx > 0 else -1), (1 if dy > 0 else -1)
    if diagonal_first:
        return [(a[0] + sx * run, a[1] + sy * run)]
    return [(b[0] - sx * run, b[1] - sy * run)]


def candidates(P, Q, pP, pQ) -> list[list[tuple[int, int]]]:
    """The corner sequences that join P to Q in 0/45/90 legs, in draw's order of preference; `pP`/`pQ` the pad the leg
    leaves or enters (its first or last leg must run along a pad axis through the centre, the jog outside the pad)."""
    out: list[list] = []
    if pP is None and pQ is None:
        out += [_octile(P, Q, True), _octile(P, Q, False)]
    elif pP is None:
        out.append(_octile(P, Q, True))  # its last leg is straight, on an axis through Q's centre
        S = stub(pQ, P)
        out += [_octile(P, S, True) + [S], _octile(P, S, False) + [S]]
        out += [[(P[0], Q[1])], [(Q[0], P[1])]]
    elif pQ is None:
        out.append(_octile(P, Q, False))  # its first leg is straight, on an axis through P's centre
        S = stub(pP, Q)
        out += [[S] + _octile(S, Q, True), [S] + _octile(S, Q, False)]
        out += [[(P[0], Q[1])], [(Q[0], P[1])]]
    else:
        dx, dy = Q[0] - P[0], Q[1] - P[1]
        ax, ay = abs(dx), abs(dy)
        sx, sy = (dx > 0) - (dx < 0), (dy > 0) - (dy < 0)
        if ax and ay and ax != ay:
            # a Z: out along the longer axis, the diagonal, in along the same axis
            a1 = abs(ax - ay) // 2
            if ax > ay:
                c1 = (P[0] + sx * a1, P[1])
                out.append([c1, (c1[0] + sx * ay, Q[1])])
            else:
                c1 = (P[0], P[1] + sy * a1)
                out.append([c1, (Q[0], c1[1] + sy * ax)])
        SP, SQ = stub(pP, Q), stub(pQ, P)
        out += [[SP] + _octile(SP, SQ, True) + [SQ], [SP] + _octile(SP, SQ, False) + [SQ]]
        out += [[(P[0], Q[1])], [(Q[0], P[1])]]
    return out


def _dedupe(pts: list) -> list:
    out = []
    for p in pts:
        if not out or out[-1] != p:
            out.append(p)
    return out


def _score(P, cs, Q, pP, pQ, d_in, d_next, order: int) -> tuple:
    """A candidate's rank: legal (every leg 0/45/90, no pad entered off its axes, no turn back), then no leg under the
    minimum segment, then the gentlest turns (at P, at each corner, at Q), then fewest corners, then draw's order."""
    pts = _dedupe([P, *cs, Q])
    dirs = [_dir(a, b) for a, b in zip(pts, pts[1:])]
    bad = any(d is None for d in dirs) or any(_breach(a, b, pP) or _breach(a, b, pQ) for a, b in zip(pts, pts[1:]))
    turns = [_turn(d1, d2) for d1, d2 in zip(dirs, dirs[1:])] if not bad else [4]
    bad = bad or any(t >= 3 for t in turns)
    micro = any(_len(a, b) < MICRO_NM for a, b in zip(pts, pts[1:]))
    ends = ([_turn(d_in, dirs[0])] if (d_in and not bad) else []) + ([_turn(dirs[-1], d_next)] if (d_next and not bad) else [])
    return (bad, micro, max(turns + ends, default=0), sum(turns + ends), len(pts), order)


def project(P, Q, pP):
    """Q moved onto the nearest 0/45/90 ray from P (only P's pad axes when P is a pad's centre), on the grid along the ray
    when P is on the grid; None when no ray leaves P toward Q."""
    best = None
    for d in AXES if pP is not None else DIRS:
        if d[0] and d[1]:
            t = ((Q[0] - P[0]) * d[0] + (Q[1] - P[1]) * d[1]) / 2
            t = int(round(t / GRID_NM)) * GRID_NM if _on_grid(P) else int(round(t))
            C = (P[0] + d[0] * t, P[1] + d[1] * t)
        elif d[0]:
            t = (Q[0] - P[0]) * d[0]
            C = (Q[0], P[1])
        else:
            t = (Q[1] - P[1]) * d[1]
            C = (P[0], Q[1])
        if t <= 0:
            continue
        key = (_len(C, Q), DIRS.index(d))
        if best is None or key < best[0]:
            best = (key, C)
    return None if best is None else best[1]


LINES = ((1, 0), (0, 1), (1, 1), (1, -1))


def _meet(O, d1, Q, d2):
    """Where the ray O + t*d1 (t > 0) meets the line through Q along d2, on whole nanometres; None when they are parallel,
    the ray points away, or the meeting point is half a nanometre off (two diagonals)."""
    det = d1[1] * d2[0] - d1[0] * d2[1]
    if det == 0:
        return None
    rx, ry = Q[0] - O[0], Q[1] - O[1]
    num = ry * d2[0] - rx * d2[1]
    if num % det:
        return None
    t = num // det
    if t <= 0:
        return None
    return (O[0] + d1[0] * t, O[1] + d1[1] * t)


def back_step(O, P, Q, pO, pQ):
    """P (an AI point, between O and a fixed Q) moved along the leg O -> P to where a 0/45/90 leg reaches Q (along one of
    Q's pad axes when Q is a pad's centre), nearest P, so neither leg is under the minimum segment and the turn at P is
    no sharper than 90 degrees; None when there is no such point. A pad centre off the grid is reached this way without a
    sub-grid jog (a 0.05 mm grid point beside a 2.54 mm header pin's line)."""
    d1 = _dir(O, P)
    if d1 is None:
        return None
    best = None
    for d2 in AXES[:2] if pQ is not None else LINES:
        C = _meet(O, d1, Q, d2)
        if C is None or C == Q or C == O:
            continue
        dq = _dir(C, Q)
        if dq is None or _turn(d1, dq) >= 3 or _len(O, C) < MICRO_NM or _len(C, Q) < MICRO_NM:
            continue
        if _breach(C, Q, pQ) or _breach(O, C, pO):
            continue
        key = (_len(C, P), C)
        if best is None or key < best[0]:
            best = (key, C)
    return None if best is None else best[1]


def _leg_text(P, Q, pP, pQ) -> str:
    from .route_grid import off_degrees

    if _dir(P, Q) is None:
        return f"ran {off_degrees(_ptmm(P), _ptmm(Q)):.3f} deg off 0/45/90"
    if _breach(P, Q, pP):
        return f"left pad {pP.owner.split('@')[0]} off its axes"
    return f"entered pad {pQ.owner.split('@')[0]} off its axes"


def straighten(verts: list[Vertex], poly: int) -> tuple[list[Vertex], list[str], list[dict]]:
    """Every leg of one polyline made 0/45/90, with straight pad entries (the module doc, step 2). Returns (the vertices,
    the facts, the corner rows)."""
    facts: list[str] = []
    rows: list[dict] = []
    out = [verts[0]]
    for k in range(1, len(verts)):
        P, Q = out[-1], verts[k]
        L = P.layer_out
        pP, pQ = _pad_on(P, L), _pad_on(Q, L)
        if _dir(P.at, Q.at) is not None and not _breach(P.at, Q.at, pP) and not _breach(P.at, Q.at, pQ):
            out.append(Q)
            continue
        d_in = _dir(out[-2].at, P.at) if (len(out) > 1 and not P.via) else None  # past a via the copper is on another layer
        d_next = _near_dir(Q.at, verts[k + 1].at) if k + 1 < len(verts) else None
        cands = candidates(P.at, Q.at, pP, pQ)
        ranked = sorted((_score(P.at, c, Q.at, pP, pQ, d_in, d_next, n), n) for n, c in enumerate(cands))
        best = cands[ranked[0][1]] if ranked else []
        best_score = ranked[0][0] if ranked else (True, True)
        why = _leg_text(P.at, Q.at, pP, pQ)
        if not Q.fixed and (best_score[0] or best_score[1]):
            C = project(P.at, Q.at, pP)
            if C is not None and not _breach(P.at, C, pP):
                # the move is stated with the point's others (`_moves`), from where the AI gave it
                Q = replace(Q, at=C, why=f"{Q.why}, then onto the 0/45/90 ray from {_fmt(P.at)}: the leg from there to {_fmt(Q.at)} {why}, and a corner on it would leave a leg under {MICRO_MM:g} mm")
                out.append(Q)
                continue
        if Q.fixed and (best_score[0] or best_score[1]) and P.kind == "grid" and P.index and len(out) > 1:
            O = out[-2]
            C = back_step(O.at, P.at, Q.at, _pad_on(O, O.layer_out), pQ)
            if C is not None:
                out[-1] = replace(P, at=C, why=f"{P.why}, then along the leg from {_fmt(O.at)} to where a 0/45/90 leg reaches {Q.owner or _fmt(Q.at)}: the leg from {_fmt(P.at)} {why}, and a corner on it would leave a leg under {MICRO_MM:g} mm")
                out.append(Q)
                continue
        corners = [c for c in _dedupe([P.at, *best, Q.at])[1:-1]]
        for c in corners:
            out.append(Vertex(c, L, L, "corner"))
        rows.append({"polyline": poly, "from": list(_ptmm(P.at)), "to": list(_ptmm(Q.at)), "corners": [list(_ptmm(c)) for c in corners], "why": why})
        facts.append(f"polyline {poly}: the leg from {_fmt(P.at)} to {_fmt(Q.at)} {why}; corner{'s' if len(corners) != 1 else ''} at {', '.join(_fmt(c) for c in corners)} make{'' if len(corners) != 1 else 's'} every leg 0/45/90"
                     + (" with straight pad entries" if (pP is not None or pQ is not None) else "")
                     + (" (no corner keeps every rule: the judge has the last word)" if best_score[0] else ""))
        out.append(Q)
    return out, facts, rows


def merge_same(verts: list[Vertex]) -> list[Vertex]:
    """Consecutive vertices at one point become one: it arrives on the first's layer and leaves on the last's (so a
    point given twice with a layer change is that change), and keeps a centre it was snapped to."""
    out: list[Vertex] = []
    for v in verts:
        if out and out[-1].at == v.at:
            u = out[-1]
            keep = u if u.fixed or not v.fixed else v
            out[-1] = replace(keep, layer_in=u.layer_in, layer_out=v.layer_out, given=u.given or v.given, index=u.index or v.index)
            continue
        out.append(v)
    return out


def simplify(verts: list[Vertex]) -> list[Vertex]:
    """Merge consecutive vertices at one point, and drop a vertex that lies straight on between its neighbours (not a
    layer change, nor a pad's or a via's centre): the same copper in fewer segments."""
    out = merge_same(verts)
    k = 1
    while k < len(out) - 1:
        a, b, c = out[k - 1], out[k], out[k + 1]
        if not b.via and not b.fixed and _dir(a.at, b.at) is not None and _dir(a.at, b.at) == _dir(b.at, c.at):
            del out[k]
            continue
        k += 1
    return out


# --- what one piece breaks ------------------------------------------------------------------------------


def _clash_text(c, handles) -> str:
    return f"{c.rule} against {handles.get(c.item.id) or c.item.label()} at ({c.at[0]:.4g},{c.at[1]:.4g}): {c.have:g} mm of {c.need:g} mm ({c.why})"


def seg_bad(sc, handles, net: str, L: str, a, b, w: float, rule=None) -> str | None:
    """The first rule the segment a -> b (nm) of `net` on L at width w breaks on the scene `sc`, or None: a clearance of
    `route_scene.clashes` (the mask rule is advisory), the grid rules (`route_grid.seg_grid_failure`), the junction rule.
    The judge `tool._judge` asks the same of every piece; draw asks it of one piece while it chooses a geometry."""
    from .route_emit import seg_piece
    from .route_grid import seg_grid_failure
    from .route_scene import ADVISORY, clashes

    if a == b:
        return None
    p = seg_piece(net, "route", L, _ptmm(a), _ptmm(b), round(w, 6), owner=net)
    for c in clashes(sc, [p], net):
        if c.rule not in ADVISORY:
            return _clash_text(c, handles)
    g = seg_grid_failure("the segment", net, L, p.a, p.b, [it for it in sc.items if it.kind == "pad" and it.net == net])
    if g is not None:
        return g
    if rule is not None:
        hit = rule.clashes(sc, [p])
        if hit is not None:
            it = sc.items[hit]
            return f"the junction rule: the copper meets {it.label()} ({handles.get(it.id) or it.kind}) outside its station pads at {rule.clearance:g} mm"
    return None


def via_bad(sc, handles, net: str, at, size: float, rule=None) -> tuple[str | None, object]:
    """(why a via of `net` at `at` (nm) is not legal, the pad of its net it sits in or against or None), or (None,
    None). The router's `via_legal` (`route_cost.Router._via_legal`): a clearance (`blocked`), an SMD pad of its own net
    nearer than the board's clearance floor (fab refuses via-in-pad), an antipad that would merge with a neighbour's in a
    plane, the junction rule."""
    from .route_emit import via_piece
    from .route_geom import clears, via_shape
    from .route_scene import antipad_clash, blocked

    at_mm = _ptmm(at)
    ring = via_shape(at_mm, size)
    floor = sc.stack.clearance_min
    for it in sc.items:
        if it.kind == "pad" and it.net == net and it.hole is None and it.copper is not None and not clears(ring, it.copper, floor):
            return f"in or against pad {it.owner.split('@')[0]} (fab refuses a via in an SMD pad of its own net: {floor:g} mm from it at least)", it
    p = via_piece(net, "route", at_mm, size, size / 2.0, owner=net)
    hit = blocked(sc, [p], net)
    if hit is not None:
        return _clash_text(hit, handles), None
    ap = antipad_clash(sc, at_mm, size, net)
    if ap is not None:
        return f"its antipad: {_clash_text(ap, handles)}", None
    if rule is not None and rule.clashes(sc, [p]) is not None:
        return "the junction rule: it meets its net outside its station pads", None
    return None, None


# --- 45 degree turns (item 3: KiCad's track_angle, dru.py pcbc_geometry_angles) -------------------------

TRACK_ANGLE_MIN = 135
"""`dru.py`'s `pcbc_geometry_angles`, KiCad's `track_angle (min 135)`: two connected segments meet at 135 degrees or
more, so a turn is at most 45 degrees (one step of `DIRS`)."""


def _between(d1, d2) -> list:
    """The 0/45/90 directions strictly between d1 and d2, turning the short way (k - 1 of them for a turn of k steps)."""
    i, j = DIRS.index(d1), DIRS.index(d2)
    k = (j - i) % 8
    step, n = (1, k) if k < 4 else (-1, 8 - k)
    return [DIRS[(i + step * m) % 8] for m in range(1, n)]


def cut_corner(C, d1, d2, s: int):
    """The corner at C (arriving along d1, leaving along d2) cut into turns of 45 degrees: one leg per direction between
    d1 and d2, each `s` direction-units long (s nm along an axis, s nm in each coordinate on a diagonal). Returns (the
    cut's points from the one on the arriving leg to the one on the leaving leg, a, b): a and b are how many
    direction-units back along d1 and on along d2 its ends are. None when the cut has no whole-nanometre solution."""
    es = _between(d1, d2)
    if not es:
        return None
    sx, sy = s * sum(e[0] for e in es), s * sum(e[1] for e in es)
    det = d1[0] * d2[1] - d1[1] * d2[0]
    if det == 0:
        return None
    an, bn = sx * d2[1] - sy * d2[0], d1[0] * sy - d1[1] * sx
    if an % det or bn % det:
        return None
    a, b = an // det, bn // det
    if a <= 0 or b <= 0:
        return None
    pts = [(C[0] - a * d1[0], C[1] - a * d1[1])]
    for e in es:
        pts.append((pts[-1][0] + s * e[0], pts[-1][1] + s * e[1]))
    if pts[-1] != (C[0] + b * d2[0], C[1] + b * d2[1]):
        return None
    return pts, a, b


def _units(a, b) -> int:
    """The length of the 0/45/90 leg a -> b in direction-units (nm along an axis, nm per coordinate on a diagonal)."""
    return max(abs(b[0] - a[0]), abs(b[1] - a[1]))


def _ulen(d) -> float:
    return math.sqrt(2.0) if (d[0] and d[1]) else 1.0


def cut_candidates(prev, C, nxt, slack: int = 0):
    """Every cut of the corner prev -> C -> nxt that stays on its two legs, as (micro, s, points): cut legs of `s` from
    one grid step up, while the cut's ends stay strictly inside the legs; `micro` when a leg of the result is under the
    0.2 mm minimum segment (plus `slack` nm: a pair's inner half is shorter than its centreline by the pitch times
    tan 22.5 degrees on a leg between two 45 degree turns). In draw's order: no micro leg first, then the smallest cut
    (the least change to the copper)."""
    d1, d2 = _dir(prev, C), _dir(C, nxt)
    t_in, t_out = _units(prev, C), _units(C, nxt)
    es = _between(d1, d2)
    out = []
    s = GRID_NM
    while True:
        got = cut_corner(C, d1, d2, s)
        if got is not None:
            pts, a, b = got
            if a >= t_in or b >= t_out:
                break
            legs = [(t_in - a) * _ulen(d1), (t_out - b) * _ulen(d2)] + [s * _ulen(e) for e in es]
            out.append((any(x < MICRO_NM + slack - 0.5 for x in legs), s, pts))
        s += GRID_NM
        if s > 400 * GRID_NM:
            break
    return sorted(out, key=lambda r: (r[0], r[1]))


def cut_group_change(out: list[Vertex], k: int, bad_cut, change_rank) -> tuple[list[Vertex], int, tuple, str] | None:
    """A layer change with a via group at a corner of 90 degrees or more: the group's landing runs along one leg, so on
    the other leg's layer the landing and that leg meet at the corner (KiCad's track_angle item). The corner is cut as
    any other, and the layer change goes to the cut's end on the leg its group lies along: the last cut point (the group
    along the leaving leg, the cut on the arriving layer) or the first (the group back along the arriving leg, the cut on
    the leaving layer). `change_rank(seq, i)`: 0 legal where it is, 1 its line fits but it is not legal there (a pad:
    `move_changes` moves it), 2 its line fits along no leg. Returns (the vertices, the change's index, the cut, the
    side) for the best (rank, then the cut's order), or None when no cut lets the line fit."""
    v = out[k]
    best = None
    for micro, s, pts in cut_candidates(out[k - 1].at, v.at, out[k + 1].at):
        for side in ("last", "first"):
            if side == "last":
                L = v.layer_in
                mid = [Vertex(p, L, L, "corner", why="a cut corner") for p in pts[:-1]] + [replace(v, at=pts[-1], kind="corner", pad=None, why="a cut corner, its layer change")]
                i = k + len(pts) - 1
            else:
                L = v.layer_out
                mid = [replace(v, at=pts[0], kind="corner", pad=None, why="a cut corner, its layer change")] + [Vertex(p, L, L, "corner", why="a cut corner") for p in pts[1:]]
                i = k
            if bad_cut(L, pts) is not None:
                continue
            seq = out[:k] + mid + out[k + 1:]
            r = change_rank(seq, i)
            if r < 2 and (best is None or (r, micro) < best[0]):
                best = ((r, micro), seq, i, (micro, s, pts), side)
            if r == 0 and not micro:
                return seq, i, (micro, s, pts), side
    return None if best is None else best[1:]


def cut_corners(poly: list[Vertex], n_poly: int, bad_cut, change_rank=None, slack: int = 0) -> tuple[list[Vertex], list[dict], list[str], str | None]:
    """Every turn of one polyline sharper than `TRACK_ANGLE_MIN` allows (90 degrees or more between two legs on one
    layer, at a vertex that is not a pad's or a via's centre, nor a layer change by a single via, whose legs are on two
    layers) cut into 45 degree turns, the cut `bad_cut(layer, points)` says is legal (None) chosen in `cut_candidates`'
    order; a layer change with a via group (`change_rank` given) by `cut_group_change`. Returns (the vertices, rows,
    facts, a refusal when no cut of some corner is legal)."""
    rows: list[dict] = []
    facts: list[str] = []
    out = list(poly)
    k = 1

    def best_cut(seq, k):
        first = None
        for micro, s, pts in cut_candidates(seq[k - 1].at, seq[k].at, seq[k + 1].at, slack):
            why = bad_cut(seq[k].layer_in, pts)
            if why is None:
                return (micro, s, pts), first
            first = first or (pts, why)
        return None, first

    while k < len(out) - 1:
        prev, v, nxt = out[k - 1], out[k], out[k + 1]
        d1, d2 = _dir(prev.at, v.at), _dir(v.at, nxt.at)
        if (v.via and change_rank is None) or v.fixed or d1 is None or d2 is None or _turn(d1, d2) < 2 or _turn(d1, d2) == 4:
            k += 1
            continue
        deg = 45 * _turn(d1, d2)
        if v.via:
            got = cut_group_change(out, k, bad_cut, change_rank)
            if got is None:
                k += 1  # no cut lets its group's line fit: the group's own fact says so where it is placed
                continue
            seq, i, (micro, s, pts), side = got
            out = seq
            rows.append({"polyline": n_poly, "at": list(_ptmm(v.at)), "turn_deg": deg, "cut": [list(_ptmm(p)) for p in pts], "micro": micro, "layer_change": list(_ptmm(seq[i].at))})
            facts.append(f"polyline {n_poly}: the layer change at {_fmt(v.at)} turned {deg} degrees, and its via group's landing would meet the "
                         f"{'arriving' if side == 'last' else 'leaving'} leg there (KiCad's track_angle: {TRACK_ANGLE_MIN} or more between segments, dru.py); "
                         f"cut into {len(pts)} turns of 45 degrees at {', '.join(_fmt(p) for p in pts)}, the layer change at {_fmt(seq[i].at)}, "
                         f"its group along the {'leaving' if side == 'last' else 'arriving'} leg" + (f" (it leaves a leg under {MICRO_MM:g} mm)" if micro else ""))
            k += len(pts)
            continue
        chosen, first_why = best_cut(out, k)
        shift = ""
        if chosen is None or chosen[0]:
            # No cut without a leg under the minimum segment fits between the corner and a centre (a pad's stub is as
            # long as the pad and a grid step): the leg on the corner's other side moves out, a grid step at a time up
            # to 0.5 mm, parallel to itself, so the stub grows and the cut fits; the leg beyond it takes up the move.
            for steps in range(1, 11):
                got = None
                for side, (j, dd) in (("out", (k + 1, d1)), ("in", (k - 1, (-d2[0], -d2[1])))):
                    if not (0 < j < len(out) - 1) or out[j].fixed or out[j].via:
                        continue
                    nb = out[j]
                    dv = (dd[0] * steps * GRID_NM, dd[1] * steps * GRID_NM)
                    seq = list(out)
                    seq[k] = replace(v, at=(v.at[0] + dv[0], v.at[1] + dv[1]))
                    seq[j] = replace(nb, at=(nb.at[0] + dv[0], nb.at[1] + dv[1]), why=(nb.why + "; " if nb.why else "") + "moved with the leg a cut corner needed room for")
                    lo, hi = (k - 1, j + 1) if side == "out" else (j - 1, k + 1)
                    if any(_dir(seq[i].at, seq[i + 1].at) is None for i in range(lo, hi)):
                        continue
                    if any(bad_cut(seq[i].layer_out, [seq[i].at, seq[i + 1].at]) for i in range(lo, hi)):
                        continue
                    c, _f = best_cut(seq, k)
                    if c is not None and not c[0]:
                        got = (seq, c, side, nb, dv, j)
                        break
                if got is not None:
                    seq, chosen, side, nb, dv, j = got
                    shift = (f"; the leg {'from it to' if side == 'out' else 'to it from'} {_fmt(nb.at)} moved {math.hypot(*dv) / 1e6:g} mm parallel to itself "
                             f"(the corner to {_fmt(seq[k].at)}, {_fmt(nb.at)} to {_fmt(seq[j].at)}), so the cut has no leg under {MICRO_MM:g} mm")
                    out = seq
                    break
        if chosen is None:
            tried = f": the smallest, {' -> '.join(_fmt(p) for p in first_why[0])}, {first_why[1]}" if first_why else ": its legs are too short for any cut"
            return out, rows, facts, (f"polyline {n_poly}: the corner at {_fmt(v.at)} turns {deg} degrees, sharper than KiCad's track_angle rule allows "
                                      f"(dru.py pcbc_geometry_angles: {TRACK_ANGLE_MIN} degrees or more between two segments), and no cut of it into 45 degree turns is legal{tried}")
        micro, s, pts = chosen
        out[k:k + 1] = [Vertex(p, v.layer_in, v.layer_in, "corner", why="a cut corner") for p in pts]
        rows.append({"polyline": n_poly, "at": list(_ptmm(v.at)), "turn_deg": deg, "cut": [list(_ptmm(p)) for p in pts], "micro": micro, **({"shift": shift[2:]} if shift else {})})
        facts.append(f"polyline {n_poly}: the corner at {_fmt(v.at)} turned {deg} degrees (KiCad's track_angle: {TRACK_ANGLE_MIN} or more between segments, dru.py); "
                     f"cut into {len(pts)} turns of 45 degrees at {', '.join(_fmt(p) for p in pts)}"
                     + (f" (it leaves a leg under {MICRO_MM:g} mm: no longer cut is legal)" if micro else "") + shift)
        k += len(pts)
    return out, rows, facts, None


# --- the via group --------------------------------------------------------------------------------------


def group_line(at, d, g, lnc, la: str, lb: str, stack):
    """A via group's flow-through line from `at` along the 0/45/90 direction `d` (`route_cost.Router._group_plan`'s
    model, off the lattice): the barrel count re-asked of the lumped model (`stackup.via_group`) at the pitch the line
    gets (the compiled pitch, stretched to whole nanometres), the landing the wider of the group's and both layers'
    widths. Returns (the far end, the barrels, the landing width, the pitch, the count)."""
    from .route_geom import qp
    from .stackup import via_group

    landing = max(g.landing_mm, lnc.width_on(la), lnc.width_on(lb))
    n = g.count
    diag = bool(d[0] and d[1])
    for _ in range(4):
        s = math.ceil((n - 1) * g.pitch_mm * 1e6 / (math.sqrt(2.0) if diag else 1.0) - 1e-6)
        far = (at[0] + d[0] * s, at[1] + d[1] * s)
        pitch = _len(at, far) / 1e6 / (n - 1)
        got, _worst = via_group(g.amps, g.drill_mm, stack.via_plating_mm, g.temp_rise_c, pitch, landing, board_mm=stack.board_mm, copper_oz=stack.landing_oz((la, lb)))
        if got <= n:
            break
        n = got
    barrels = tuple(qp((_mm(at[0]) + (_mm(far[0]) - _mm(at[0])) * i / (n - 1), _mm(at[1]) + (_mm(far[1]) - _mm(at[1])) * i / (n - 1))) for i in range(n))
    return far, barrels, round(landing, 6), round(pitch, 6), n


def legs_of(poly: list[Vertex]) -> list[list]:
    """A polyline's legs, [a, b, layer] (nm), in order: the copper it lays before vias, groups and necks."""
    return [[p.at, q.at, p.layer_out] for p, q in zip(poly, poly[1:])]


def change_group(legs: list[list], k: int, vx: Vertex, group, lnc, stack) -> tuple[dict | None, list[str]]:
    """The via group of the layer change at vertex k: its flow-through line (`group_line`) along the leg leaving it, or
    back along the leg arriving when the leaving one is shorter than the line; the leg it lies on is cut back to the
    line's far end in `legs`. Returns (the group: p1, pn, barrels, landing, pitch, count, layers; []) or (None, the legs'
    lengths) when neither leg holds the line."""
    out_leg = legs[k] if k < len(legs) else None
    in_leg = legs[k - 1] if k > 0 else None
    span = (group.count - 1) * group.pitch_mm * 1e6
    if out_leg is not None and _dir(out_leg[0], out_leg[1]) is not None and _len(out_leg[0], out_leg[1]) + 1 >= span:
        far, barrels, landing, pitch, n = group_line(vx.at, _dir(out_leg[0], out_leg[1]), group, lnc, vx.layer_in, vx.layer_out, stack)
        out_leg[0] = far
        return {"p1": vx.at, "pn": far, "barrels": barrels, "landing": landing, "pitch": pitch, "count": n, "layers": (vx.layer_in, vx.layer_out)}, []
    if in_leg is not None and _dir(in_leg[1], in_leg[0]) is not None and _len(in_leg[0], in_leg[1]) + 1 >= span:
        far, barrels, landing, pitch, n = group_line(vx.at, _dir(in_leg[1], in_leg[0]), group, lnc, vx.layer_out, vx.layer_in, stack)
        in_leg[1] = far
        return {"p1": far, "pn": vx.at, "barrels": tuple(reversed(barrels)), "landing": landing, "pitch": pitch, "count": n, "layers": (vx.layer_in, vx.layer_out)}, []
    return None, [f"{_len(x[0], x[1]) / 1e6:.4f} mm" for x in (in_leg, out_leg) if x is not None]


def th_join(vx: Vertex) -> bool:
    """A layer change at the centre of a through-hole pad of the net that is on both layers: the pad's own barrel joins
    the layers, so no via is placed (as the router reaches such a pad on either layer)."""
    p = vx.pad
    return vx.via and vx.kind == "pad" and p is not None and p.hole is not None and vx.layer_in in p.layers and vx.layer_out in p.layers


def change_bad(sc, handles, net: str, poly: list[Vertex], k: int, group, lnc, size: float) -> tuple[str | None, object]:
    """(why the layer change at vertex k of `poly` is not legal where it is: its via, or a barrel or landing of its group;
    the pad of the net it sits in or against, or None), or (None, None)."""
    vx = poly[k]
    if th_join(vx):
        return None, None
    if group is None:
        return via_bad(sc, handles, net, vx.at, size, lnc.rule)
    doc, lens = change_group([list(x) for x in legs_of(poly)], k, vx, group, lnc, sc.stack)
    if doc is None:
        return f"its via group's line ({group.count} barrels at {group.pitch_mm:g} mm pitch) lies along neither leg ({' and '.join(lens) or 'none'})", None
    for b in doc["barrels"]:
        why, pad = via_bad(sc, handles, net, (_nm(b[0]), _nm(b[1])), size, lnc.rule)
        if why is not None:
            return f"its barrel at ({b[0]:g},{b[1]:g}) is {why}" if pad is not None else f"its barrel at ({b[0]:g},{b[1]:g}): {why}", pad
    for lay in doc["layers"]:
        why = seg_bad(sc, handles, net, lay, doc["p1"], doc["pn"], doc["landing"], lnc.rule)
        if why is not None:
            return f"its landing on {lay}: {why}", None
    return None, None


def _moved(poly: list[Vertex], k: int, side: str, V) -> tuple[list[Vertex], int]:
    """The polyline with the layer change at vertex k moved to V along the leg leaving it (`side` "out": the copper runs
    on the arriving layer to V) or arriving (`"in"`: the copper runs on the leaving layer from V); (it, V's index)."""
    vx = poly[k]
    out = list(poly)
    if side == "out":
        nb = poly[k + 1]
        out[k] = replace(vx, layer_out=vx.layer_in)
        if V == nb.at:
            out[k + 1] = replace(nb, layer_in=vx.layer_in)
            return out, k + 1
        out.insert(k + 1, Vertex(V, vx.layer_in, vx.layer_out, "corner", why="a via moved out of a pad"))
        return out, k + 1
    nb = poly[k - 1]
    out[k] = replace(vx, layer_in=vx.layer_out)
    if V == nb.at:
        out[k - 1] = replace(nb, layer_out=vx.layer_out)
        return out, k - 1
    out.insert(k, Vertex(V, vx.layer_in, vx.layer_out, "corner", why="a via moved out of a pad"))
    return out, k


def move_changes(poly: list[Vertex], n_poly: int, sc, handles, net: str, group, lnc, size: float) -> tuple[list[Vertex], list[dict], list[str], str | None]:
    """Item 2: every layer change of one polyline whose via (or a barrel of its group) lies in or against an SMD pad of its
    net, which fab refuses, moved along a leg to the nearest spot where all of it is legal (`change_bad`), a grid step
    at a time: along the leg leaving it (its copper runs on the arriving layer to the new spot) or back along the leg
    arriving (on the leaving layer from it). At a pad's centre only the leg that keeps the pad joined: the leaving leg
    when the pad is on the arriving layer, the arriving leg when it is on the leaving layer. Returns (the vertices,
    rows, facts, a refusal when no spot is legal)."""
    rows: list[dict] = []
    facts: list[str] = []
    k = 0
    while k < len(poly):
        vx = poly[k]
        if not vx.via or th_join(vx):
            k += 1
            continue
        why, pad = change_bad(sc, handles, net, poly, k, group, lnc, size)
        if pad is None:
            k += 1  # legal, or illegal for what no move along its legs is asked to fix: the judge says it
            continue
        on = vx.pad.layers if (vx.kind == "pad" and vx.pad is not None) else None
        opts = []
        if k + 1 < len(poly) and (on is None or vx.layer_in in on):
            opts.append(("out", poly[k + 1]))
        if k > 0 and (on is None or vx.layer_out in on):
            opts.append(("in", poly[k - 1]))
        cands = []
        for side, nb in opts:
            d = _dir(vx.at, nb.at)
            if d is None:
                continue
            total = _units(vx.at, nb.at)
            for j in range(1, -(-total // GRID_NM)):
                V = (vx.at[0] + d[0] * j * GRID_NM, vx.at[1] + d[1] * j * GRID_NM)
                cands.append((0 < _len(V, nb.at) < MICRO_NM, _len(vx.at, V), side != "out", side, V, nb))
            if not nb.fixed and not nb.via:
                cands.append((False, _len(vx.at, nb.at), side != "out", side, nb.at, nb))
        cands.sort(key=lambda c: c[:3])  # a spot that leaves no leg under the minimum segment first, then the nearest
        done = None
        for _m, dist, _o, side, V, nb in cands:
            trial, kk = _moved(poly, k, side, V)
            if change_bad(sc, handles, net, trial, kk, group, lnc, size)[0] is None:
                done = (trial, kk, side, V, nb, dist, _m)
                break
        what = "its via group" if group is not None else "its via"
        if done is None:
            return poly, rows, facts, (f"polyline {n_poly}: the layer change at {_fmt(vx.at)} places {what} {why}, and no spot along "
                                       + ("its legs" if len(opts) > 1 else "the leg that keeps the pad joined" if opts else "a leg (the polyline has none)") + " is legal")
        trial, kk, side, V, nb, dist, micro = done
        own = pad.owner.split("@")[0]
        L = vx.layer_in if side == "out" else vx.layer_out
        rows.append({"polyline": n_poly, "from": list(_ptmm(vx.at)), "to": list(_ptmm(V)), "moved_mm": round(dist / 1e6, 6), "pad": own, "along": "leaving" if side == "out" else "arriving", "layer": L})
        facts.append(f"polyline {n_poly}: the layer change at {_fmt(vx.at)} put {what} {why}; moved {dist / 1e6:g} mm "
                     + ("along the leg leaving it" if side == "out" else "back along the leg arriving") + f" (toward {_fmt(nb.at)}), to {_fmt(V)}, "
                     + (f"the nearest spot where it is legal (it leaves a leg under {MICRO_MM:g} mm: no spot that does not is legal)" if micro else f"the nearest spot where it is legal and leaves no leg under {MICRO_MM:g} mm")
                     + f"; the {L} copper runs " + ("on to it" if side == "out" else f"from it to {_fmt(vx.at)}"))
        poly = trial
        k = kk + 1
    return poly, rows, facts, None


# --- the pad neck (item 1: decision 1, docs/direction.md §5b) --------------------------------------------


def neck_legs(poly: list[Vertex], legs: list[list], n_poly: int, lk, lnc, sc, handles, net: str) -> tuple[dict, list[dict], list[str]]:
    """Decision 1, as the router applies it (`route_cost.Router._neck_ends`): where a leg of a path's link leaves or enters
    one of the link's station pads narrower (across the leg) than the link's width on its layer, and the leg at full
    width is not legal (`seg_bad`), the leg runs at the pad's own width (floored to 0.1 um) from the pad's centre for
    the shortest whole `NECK_STEP_MM` past the pad's edge, at most `constraints.PAD_NECK_MAX_MM`, that makes it legal,
    and on at full width; or, when the leg is no longer than that and goes on into more copper (the next leg, a via),
    the whole leg is the neck. Returns ({leg index: [(a, b, width), ...]}, rows, facts) for the legs it necks."""
    from .constraints import PAD_NECK_MAX_MM
    from .route_cost import NECK_STEP_MM

    out: dict = {}
    rows: list[dict] = []
    facts: list[str] = []
    if lk is None:
        return out, rows, facts
    stations = set(tuple(lk.a) + tuple(lk.b))
    for j, (a_, b_, L) in enumerate(legs):
        w = lnc.width_on(L)
        for end in (0, 1):
            v = poly[j] if end == 0 else poly[j + 1]
            pad = _pad_on(v, L)
            C, far = (a_, b_) if end == 0 else (b_, a_)
            if j in out or pad is None or v.owner not in stations or C != v.at:
                continue
            d = _dir(C, far)
            if d is None or (d[0] and d[1]):
                continue
            across = _extent(pad, (d[1], d[0])) + _extent(pad, (-d[1], -d[0]))
            if across >= _nm(w) - 1:
                continue
            full = seg_bad(sc, handles, net, L, a_, b_, w, lnc.rule)
            if full is None:
                continue
            wn = math.floor(across / 1e6 * 1e4 + 1e-6) / 1e4
            ext = _extent(pad, d)
            total = _units(C, far)
            k_far = j + 1 if end == 0 else j
            goes_on = 0 < k_far < len(poly) - 1 or poly[k_far].via
            got = None
            for i in range(1, int(round(PAD_NECK_MAX_MM / NECK_STEP_MM)) + 1):
                t = ext + _nm(i * NECK_STEP_MM)
                if t >= total:
                    if total - ext > _nm(PAD_NECK_MAX_MM) or not goes_on:
                        break
                    if seg_bad(sc, handles, net, L, C, far, wn, lnc.rule) is None:
                        got = (far, total - ext, None)
                    break
                S = (C[0] + d[0] * t, C[1] + d[1] * t)
                if total - t < MICRO_NM:
                    continue
                if seg_bad(sc, handles, net, L, C, S, wn, lnc.rule) is None and seg_bad(sc, handles, net, L, S, far, w, lnc.rule) is None:
                    got = (S, t - ext, S)
                    break
            if got is None:
                continue
            S, past, split = got
            parts = [(C, S, wn)] + ([(S, far, w)] if split is not None else [])
            out[j] = parts if end == 0 else [(q, p, ww) for p, q, ww in reversed(parts)]
            into = "full-width copper" if (split is not None or not poly[k_far].via) else ("a via group" if lnc.group is not None and getattr(lnc.group, "count", 1) > 1 else "a via")
            own = v.owner
            rows.append({"polyline": n_poly, "pad": own, "layer": L, "width_mm": wn, "across_mm": round(across / 1e6, 4), "length_mm": round(past / 1e6, 4), "into": into, "link_width_mm": round(w, 6), "at": list(_ptmm(C)), "to": list(_ptmm(S))})
            facts.append(f"polyline {n_poly}: neck at {own} on {L}: {wn:g} mm wide ({own} is {across / 1e6:g} mm across) for {past / 1e6:g} mm past its edge, into {into} "
                         f"(decision 1, at most {PAD_NECK_MAX_MM:g} mm); at the link's {w:g} mm the leg {'out of' if end == 0 else 'into'} {own} is not legal: {full}")
    return out, rows, facts


# --- the call -------------------------------------------------------------------------------------------


def _link_named(cs, net: str, spec: str):
    """`--link NET:A->B` -> the path `Link` (a station link either way round, or a lead's key `A~B`), or a Refused."""
    from .tool import Refused

    if ":" not in spec or "->" not in spec:
        raise Refused([f"--link {spec!r}: a link is NET:A->B"])
    lnet, rest = spec.split(":", 1)
    if lnet != net:
        raise Refused([f"--link {spec}: its net is {lnet}, and this call draws {net}"])
    a, b = (x.strip() for x in rest.split("->", 1))
    lk = None
    if hasattr(cs, "link"):
        lk = cs.link(net, a, b) or cs.link(net, b, a) or cs.link_by_key(f"{a}~{b}") or cs.link_by_key(f"{b}~{a}")
    if lk is None:
        have = [f"{x.key} ({x.source})" for x in (cs.links_of(net) if hasattr(cs, "links_of") else ())]
        raise Refused([f"--link {spec}: not a link of {net}'s Paths" + (f" (its links: {', '.join(have[:12])})" if have else f" ({net} declares no Path)")])
    return lk


def _anchor(sc, net: str, p_mm, layers: set):
    """What a point given inside copper of its net snaps to: a pad's centre (a pad of the net on one of `layers`,
    `route_grid.entry_pads`), else a via's centre, else None (the grid)."""
    from .route_grid import entry_pads, inside

    pads = entry_pads(it for it in sc.items if it.kind == "pad" and it.net == net and (it.layers & layers))
    hit = sorted((math.dist(it.at(), p_mm), it.owner, k) for k, it in enumerate(pads) if inside(it.copper, p_mm))
    if hit:
        it = pads[hit[0][2]]
        return "pad", _centre(it), it.owner.split("@")[0], it
    vias = [it for it in sc.items if it.kind == "via" and it.net == net and it.copper is not None and inside(it.copper, p_mm)]
    if vias:
        it = min(vias, key=lambda x: (math.dist(x.at(), p_mm), x.id))
        c = it.at()
        return "via", (_nm(c[0]), _nm(c[1])), f"the {net} via at ({c[0]:g},{c[1]:g})", None
    return None


def _vertices(sc, net: str, polys, start: str) -> list[list[Vertex]]:
    """The AI's polylines as vertices, each point snapped (the module doc, step 1): its `why` says onto what."""
    out = []
    for n_poly, (first, pts) in enumerate(polys, 1):
        cur = first or start
        verts = []
        for k, (p, lay) in enumerate(pts, 1):
            lin = cur
            lout = lay or cur
            cur = lout
            got = _anchor(sc, net, p, {lin, lout})
            if got is not None:
                kind, at, owner, pad = got
                onto = f"onto pad {owner}'s centre" if kind == "pad" else f"onto {owner}'s centre"
            else:
                kind, at, owner, pad = "grid", (_grid(_nm(p[0])), _grid(_nm(p[1]))), "", None
                onto = f"onto the {PLACE_GRID_MM:g} mm grid"
            verts.append(Vertex(at, lin, lout, kind, owner, pad, p, k, onto))
        out.append(verts)
    return out


def _moves(n_poly: int, verts: list[Vertex], final: dict) -> tuple[list[str], list[dict]]:
    """Every AI point of a polyline (`verts`, as snapped) that is not where it was given, where it went in the laid
    polyline (`final`, by point number) and how far, and why."""
    facts, rows = [], []
    for v in verts:
        if v.given is None or not v.index:
            continue
        at = final.get(v.index, v)
        d = math.dist(v.given, _ptmm(at.at))
        if d < 5e-7:
            continue
        rows.append({"polyline": n_poly, "point": v.index, "given": [v.given[0], v.given[1]], "to": list(_ptmm(at.at)), "moved_mm": round(d, 6), "onto": at.why})
        facts.append(f"polyline {n_poly} point {v.index} ({v.given[0]:g},{v.given[1]:g}) moved {d:.4f} mm to {_fmt(at.at)}: {at.why}")
    return facts, rows


def _tee_link(cs, net: str, verts):
    """(the link, why) a call draws when one of its ends is a pad of a tee and the other is not a pad: the lead of a
    multi-pad end station's pad, or the trunk whose far station holds that pad (§1.2); None when it names neither, or
    more than one."""
    tees = cs.tees(net) if hasattr(cs, "tees") else {}
    if not tees:
        return None
    A, B = verts[0][0], verts[-1][-1]
    found = []
    for P, Q in ((A, B), (B, A)):
        if P.kind != "pad" or Q.kind == "pad":
            continue
        for station, leads in tees.items():
            found += [(x, f"the call's end pad {P.owner}, a pad of the tee station {'/'.join(station)}: its lead") for x in leads if P.owner in x.a]
            for t in cs.trunks(net, station):
                far = t.b if t.a == station else t.a
                if P.owner in far:
                    found.append((t, f"the call's end pad {P.owner}, the far station of {'/'.join(station)}'s trunk"))
    keys = {lk.key for lk, _w in found}
    return found[0] if len(keys) == 1 else None


def tee_station(cs, net: str, lk):
    """The multi-pad end station whose tee `lk` is a lead or a trunk of, or None."""
    if lk is None or not hasattr(cs, "tees"):
        return None
    tees = cs.tees(net)
    if lk.lead:
        return lk.tee if lk.tee in tees else None
    return next((s for s in (lk.a, lk.b) if s in tees), None)


def tee_side(lk, station, verts) -> int | None:
    """Which end of the call is its tee point: -1 (the last point) or 0 (the first): the end that is not the lead's own
    pad (a lead), or not a pad of the far station (a trunk). None when both ends are such pads or neither is, or when that
    end is in a pad of the tee's station (a trunk drawn from a station pad: the junction rule refuses it as it stands)."""
    own = set(lk.a) if lk.lead else set(lk.b if lk.a == station else lk.a)
    A, B = verts[0][0], verts[-1][-1]
    a_own = A.kind == "pad" and A.owner in own
    b_own = B.kind == "pad" and B.owner in own
    side = -1 if (a_own and not b_own) else 0 if (b_own and not a_own) else None
    T = verts[side][side] if side is not None else None
    if T is not None and T.kind == "pad" and T.owner in station:
        return None  # the tee end in a station pad: no tee point (a trunk meets its station only at one, §5b)
    return side


def tee_end(sc, cs, net: str, station, vx: Vertex) -> Vertex:
    """The call's tee end as draw holds it (a fixed vertex, `tee`): the tee's point on the board when it has one
    (`route_scene.tee_points`), else the nearest end of a lead's or the trunk's track of this tee laid before, when the
    call's point is within the tee's region of it, else the point as snapped. A via's or a pad's centre stays."""
    from .route_scene import tee_points

    if vx.kind != "grid":
        return vx
    st = tuple(station)
    keys = {x.key for x in cs.tees(net)[st]} | {t.key for t in cs.trunks(net, st)}
    _f, (_pt, r) = tee_facts(sc, cs, net, station, vx.at, "")
    have = tee_points(sc, cs, net).get(st)
    p = _ptmm(vx.at)
    if have is not None:
        ends = [(tuple(have[0]), "the tee's point on the board")]
    else:
        ends = [(tuple(q), f"the end of the {it.link} track {handle}") for it in sc.items if it.kind == "track" and it.net == net and it.link in keys and it.copper is not None and len(it.copper.pts) == 2
                for handle in [f"({it.copper.pts[0][0]:g},{it.copper.pts[0][1]:g})-({it.copper.pts[1][0]:g},{it.copper.pts[1][1]:g})"] for q in it.copper.pts]
    near = sorted((math.dist(p, q), q, what) for q, what in ends if math.dist(p, q) <= r + 1e-9)
    if near:
        _d, q, what = near[0]
        return replace(vx, at=(_nm(q[0]), _nm(q[1])), kind="tee", why=f"onto {what} at ({q[0]:g},{q[1]:g}), within {r:g} mm (the tee's region): a tee has one point")
    return replace(vx, kind="tee", why=f"{vx.why}, held there as the tee's point")


def tee_facts(sc, cs, net: str, station, pt_nm, kind: str) -> tuple[list[str], tuple]:
    """(the facts that refuse a tee point at `pt_nm` for `station`, (the point in mm, its region radius)): the point
    within the station's span of every pad (`constraints.tee_bound`, the build's `tee_far` rule), and the one point the
    tee already has on the board (`route_scene.tee_points`: where a lead's and a trunk's tracks, or two leads', end
    together), if any."""
    from .constraints import tee_bound, tee_radius
    from .route_scene import tee_points

    pt = _ptmm(pt_nm)
    name = "/".join(station)
    pads: dict = {}
    for it in sc.items:  # a pad's first item, as the router's tee takes it (a pad of several shapes has an item each)
        if it.kind == "pad" and it.net == net and it.owner.split("@")[0] in station:
            pads.setdefault(it.owner.split("@")[0], it.at())
    facts = []
    bound = tee_bound(list(pads.values()))
    for pid, at in sorted(pads.items()):
        d = math.dist(pt, at)
        if d > bound + 1e-6:
            facts.append(f"the {kind}'s tee end ({pt[0]:g},{pt[1]:g}) is {d:.4f} mm from pad {pid}, farther than {bound:g} mm, the span of {name} (the bound a tee point sits within, constraints.tee_bound)")
    have = tee_points(sc, cs, net).get(tuple(station))
    if have is not None and math.dist(have[0], pt) > 1e-6:
        facts.append(f"the tee of {name} has its point at ({have[0][0]:g},{have[0][1]:g}) on the board (where its leads' or a lead's and the trunk's tracks end together, route_scene.tee_points); this {kind} ends at ({pt[0]:g},{pt[1]:g})")
    c = cs.by_net(net)
    clr = c.clearance_mm.value if c is not None else 0.0
    w = max([x.widest() for x in cs.tees(net)[tuple(station)]] + [t.widest() for t in cs.trunks(net, tuple(station))])
    return facts, (pt, tee_radius(clr, w))


def cmd_draw(ctx, a) -> dict:
    from .route_emit import seg_piece, via_piece
    from .route_native import GROUP_REASON, _through_net, link_physics
    from .route_scene import junction_rule, tee_points
    from .tool import Entry, Refused, _budget_doc, _judge, _lengths, _net_view, _open_counts, _physics_doc, _scene, _spec, merge_net, narrow, open_list, piece_doc, preview_current
    from .via_budget import left as via_left

    if getattr(a, "pair", None):
        return cmd_draw_pair(ctx, a)
    if not a.net:
        raise Refused(["draw: name the net to draw (or --pair NETP,NETN for a pair's centreline)"])
    st = ctx.st
    sc = ctx.scene
    cs = st.job.constraints
    net = a.net
    if net not in {it.net for it in sc.items if it.kind == "pad" and it.net}:
        raise Refused([f"{net!r} is not a net with a pad on this board"])
    try:
        polys = parse_pts(a.pts)
    except ValueError as exc:
        raise Refused([str(exc)])
    if not polys:
        raise Refused(["--pts: no points"])
    v = _net_view(ctx, net)
    lk = _link_named(cs, net, a.link) if a.link else None
    lnc, llayers = link_physics(sc, cs, net, v.nc, v.layers, lk, v.fielded)
    start = a.layer or (llayers[0] if llayers else "F.Cu")
    verts = _vertices(sc, net, polys, start)
    link_from = "--link" if lk is not None else None
    if lk is None and hasattr(cs, "link"):
        # A call whose first and last points are the two stations of one of the net's links draws that link: its physics.
        A, B = verts[0][0], verts[-1][-1]
        if A.kind == "pad" and B.kind == "pad" and A.owner != B.owner:
            lk = cs.link(net, A.owner, B.owner) or cs.link(net, B.owner, A.owner)
            if lk is not None:
                link_from = f"the call's end pads {A.owner} and {B.owner}"
                lnc, llayers = link_physics(sc, cs, net, v.nc, v.layers, lk, v.fielded)
    if lk is None:
        got = _tee_link(cs, net, verts)
        if got is not None:
            lk, link_from = got
            lnc, llayers = link_physics(sc, cs, net, v.nc, v.layers, lk, v.fielded)
    # A lead or a trunk of a multi-pad end station's tee (§1.2): its tee point is the call's end away from its own pad
    # (a lead) or from its far station (a trunk), and its junction rule allows exactly the merge inside that tee's region.
    station = tee_station(cs, net, lk)
    side = tee_side(lk, station, verts) if station is not None else None
    tee_doc = None
    if station is not None and side is not None:
        kind = "lead" if lk.lead else "trunk"
        verts[side][side] = tee_end(sc, cs, net, station, verts[side][side])
        tf, tee_at = tee_facts(sc, cs, net, station, verts[side][side].at, kind)
        if tf:
            raise Refused(tf)
        lnc = replace(lnc, rule=junction_rule(sc, cs, net, lk, lnc, tees={**tee_points(sc, cs, net), tuple(station): tee_at}))
        tee_doc = {"station": "/".join(station), "as": kind, "point": list(tee_at[0]), "region_mm": tee_at[1]}
    used = sorted({x for poly in verts for vx in poly for x in (vx.layer_in, vx.layer_out)})
    lnc, _ll, facts = narrow(lnc, llayers, lk, layers=used, width=a.width, vias_max=a.vias_max)
    if facts:
        raise Refused([f.replace("--layers ", "--layer/@L ") for f in facts])
    size = a.via_size if a.via_size is not None else lnc.via_dia
    drill = a.via_drill if a.via_drill is not None else lnc.via_drill
    if size < lnc.via_dia - 1e-9 or drill < lnc.via_drill - 1e-9:
        raise Refused([f"--via-size {size:g} / --via-drill {drill:g}: smaller than {net}'s via of {lnc.via_dia:g}/{lnc.via_drill:g} mm ({lnc.prov.get('via') or 'its class'})"])

    snapped: list[str] = []
    moved: list[dict] = []
    corner_rows: list[dict] = []
    lines: list[list[Vertex]] = []
    for n_poly, poly in enumerate(verts, 1):
        given = {vx.index: vx for vx in poly}
        poly = merge_same(poly)
        poly, f_c, r_c = straighten(poly, n_poly)
        final = {vx.index: vx for vx in poly if vx.index}
        f_m, r_m = _moves(n_poly, list(given.values()), final)
        snapped += f_m + f_c
        moved += r_m
        corner_rows += r_c
        lines.append(simplify(poly))

    # Item 3: every turn of 90 degrees or more cut into 45 degree turns, the cut that stays legal (KiCad's track_angle).
    def bad_cut(L, pts):
        return next((w for w in (seg_bad(sc, ctx.handles, net, L, p, q, lnc.width_on(L), lnc.rule) for p, q in zip(pts, pts[1:])) if w), None)

    group = lnc.group if (lnc.group is not None and getattr(lnc.group, "count", 1) > 1 and lnc.via_allowed) else None

    def change_rank(seq, i):
        why, pad = change_bad(sc, ctx.handles, net, seq, i, group, lnc, size)
        return 0 if why is None else (1 if pad is not None else (2 if "lies along neither leg" in why else 1))

    chamfers: list[dict] = []

    def cut_all() -> str | None:
        nonlocal snapped, chamfers
        for i, poly in enumerate(lines):
            poly, r_x, f_x, fail = cut_corners(poly, i + 1, bad_cut, change_rank if group is not None else None)
            if fail:
                return fail
            lines[i] = poly
            chamfers += r_x
            snapped += f_x
        return None

    fail = cut_all()
    if fail:
        return {"ok": False, "call": f"t{st.calls}", "net": net, "snapped": snapped, "facts": [fail]}

    joins = [(i, vx) for i, poly in enumerate(lines) for vx in poly if th_join(vx)]
    for i, vx in joins:
        snapped.append(f"polyline {i + 1}: the layer change at {_fmt(vx.at)} is inside pad {vx.owner}, a through-hole pad of {net} on {vx.layer_in} and {vx.layer_out}: "
                       "its barrel joins the layers, so no via is placed")
    if any(vx.via and not th_join(vx) for poly in lines for vx in poly) and not lnc.via_allowed:
        at = next(vx.at for poly in lines for vx in poly if vx.via and not th_join(vx))
        raise Refused([f"a layer change at {_fmt(at)}: {net}'s copper here allows no via ({lnc.prov.get('vias') or (lk.vias_src if lk is not None and lk.vias_src else '') or 'its Path or preset'})"])
    key = lk.key if (lk is not None and (v.fielded or _through_net(cs, net))) else ""

    # Item 2: a via (or a barrel of a group) in or against an SMD pad of the net moves along its leg out of the pad.
    vias_moved: list[dict] = []
    for i, poly in enumerate(lines):
        poly, r_v, f_v, fail = move_changes(poly, i + 1, sc, ctx.handles, net, group, lnc, size)
        if fail:
            return {"ok": False, "call": f"t{st.calls}", "net": net, "snapped": snapped, "facts": [fail]}
        lines[i] = poly
        vias_moved += r_v
        snapped += f_v
    if vias_moved:
        # A via moved off a corner leaves the corner on one layer: cut as any other.
        fail = cut_all()
        if fail:
            return {"ok": False, "call": f"t{st.calls}", "net": net, "snapped": snapped, "facts": [fail]}

    if tee_doc is not None and _ptmm(lines[side][side].at) != tuple(tee_doc["point"]):
        # the tee end moved (a grid point put on a ray): the region is where the copper ends
        tf, tee_at = tee_facts(sc, cs, net, station, lines[side][side].at, tee_doc["as"])
        if tf:
            return {"ok": False, "call": f"t{st.calls}", "net": net, "snapped": snapped, "facts": tf}
        lnc = replace(lnc, rule=junction_rule(sc, cs, net, lk, lnc, tees={**tee_points(sc, cs, net), tuple(station): tee_at}))
        tee_doc = {**tee_doc, "point": list(tee_at[0])}

    pieces = []
    groups_doc = []
    necks: list[dict] = []
    for i, poly in enumerate(lines):
        legs = legs_of(poly)
        extra = []
        for k, vx in enumerate(poly):
            if not vx.via or th_join(vx):
                continue
            if group is None:
                extra.append(via_piece(net, "route", _ptmm(vx.at), size, drill, owner=net, link=key))
                continue
            g, lens = change_group(legs, k, vx, group, lnc, sc.stack)
            if g is None:
                span = (group.count - 1) * group.pitch_mm * 1e6
                return {"ok": False, "call": f"t{st.calls}", "net": net, "snapped": snapped,
                        "facts": [f"the layer change at {_fmt(vx.at)} places {net}'s via group ({group.count} barrels at {group.pitch_mm:g} mm pitch: a {span / 1e6:.4f} mm flow-through line, {lk.source if lk is not None else 'its link'}) along a leg of the polyline, and the legs there are {' and '.join(lens) or 'none'}"]}
            for lay in g["layers"]:
                extra.append(seg_piece(net, GROUP_REASON, lay, _ptmm(g["p1"]), _ptmm(g["pn"]), g["landing"], owner=net, link=key))
            for b in g["barrels"]:
                extra.append(via_piece(net, GROUP_REASON, b, size, drill, owner=net, link=key))
            groups_doc.append({"at": list(_ptmm(vx.at)), "barrels": [list(b) for b in g["barrels"]], "pitch_mm": g["pitch"], "landing_mm": g["landing"], "count": g["count"], "line": [list(_ptmm(g["p1"])), list(_ptmm(g["pn"]))]})
        # Item 1: a leg into a station pad narrower than the link, not legal at full width, leaves it through a neck.
        narrowed, r_n, f_n = neck_legs(poly, legs, i + 1, lk, lnc, sc, ctx.handles, net)
        necks += r_n
        snapped += f_n
        for j, (p, q, lay) in enumerate(legs):
            for pa, pb, w in narrowed.get(j, [(p, q, lnc.width_on(lay))]):
                if pa != pb:
                    pieces.append(seg_piece(net, "route", lay, _ptmm(pa), _ptmm(pb), round(w, 6), owner=net, link=key))
        pieces += extra

    n = st.calls
    if not pieces:
        raise Refused(["--pts: the polylines lay no copper (each is one point with no layer change, or all its points snapped onto one)"])
    vias = sum(1 for p in pieces if p.kind == "via")
    left, vb, spent = via_left(sc, cs, net, lk, lnc.via_count_max)
    budget = _budget_doc(vb, spent, left)
    v_open = _net_view(ctx, net)
    before = [_spec(v_open, i, j) for i, j, _lk in open_list(v_open)]
    open_before = _open_counts(sc).get(net, 0)
    doc = {"call": f"t{n}", "net": net, "link": (lk.key if lk is not None else None), "link_from": link_from, "path": (lk.source if lk is not None else None),
           "physics": _physics_doc(lnc, tuple(used), lk, cs), "snapped": snapped, "moved": moved, "corners": corner_rows,
           "chamfers": chamfers, "vias_moved": vias_moved, "necks": necks,
           "polylines": [[[*_ptmm(vx.at), vx.layer_in] + ([vx.layer_out] if vx.via else []) for vx in poly] for poly in lines],
           "vias": vias, "via_budget": budget, **({"via_groups": groups_doc} if groups_doc else {}), **({"tee": tee_doc} if tee_doc else {})}
    if left is not None and vias > left:
        at = ", ".join(f"({x:g},{y:g})" for x, y in spent)
        room = (vb.max - len(spent)) if vb is not None else None
        if a.vias_max is not None and (room is None or a.vias_max < room):
            whose = f"--vias-max {a.vias_max}"
        elif vb is not None:
            whose = vb.what()
        else:
            whose = f"the link's {lnc.via_count_max} ({lnc.prov.get('vias') or (lk.source if lk is not None else 'its Path')})"
        return {**doc, "ok": False, "pieces": [piece_doc(p) for p in pieces],
                "facts": [f"the call lays {vias} via{'s' if vias != 1 else ''} on {net} and {left} {'is' if left == 1 else 'are'} left of {whose}" + (f": {len(spent)} already count against it, at {at}" if (spent and whose != f"--vias-max {a.vias_max}") else "")]}
    bad, notes = _judge(ctx, pieces, lnc)
    # The judge has no via-in-pad rule (the router's `via_legal` does, and fab refuses one): a via draw could not move out
    # of a pad (`move_changes` refused it) never reaches here; this holds any other.
    bad += [f"piece {k + 1} (via at ({p.a[0]:g},{p.a[1]:g})): {why}" for k, p in enumerate(pieces) if p.kind == "via"
            for why, pad in [via_bad(sc, ctx.handles, net, (_nm(p.a[0]), _nm(p.a[1])), p.w, None)] if pad is not None]
    if bad:
        return {**doc, "ok": False, "pieces": [piece_doc(p) for p in pieces], "notes": notes,
                "fact": "the snapped copper is not legal on the session board", "clashes": bad, "facts": ["the snapped copper is not legal on the session board", *bad],
                "open_before": open_before, "open_after": open_before}
    hs = []
    merged: list = []
    if not a.dry:
        label = f"draw {net}" + (f" {lk.key}" if lk is not None else "")
        for k, p in enumerate(pieces, 1):
            h = f"t{n}.{k}"
            st.entries.append(Entry(h, "t", p, n, label))
            hs.append(h)
        st.touched.add(net)
        ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
        merged = merge_net(ctx, net)
        if merged:
            ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    after_sc = ctx.scene
    if a.dry:
        after_sc = ctx.scene.fork()
        after_sc.add(after_sc.item_of(p) for p in pieces)
    v2 = _net_view(ctx, net) if not a.dry else None
    after = [_spec(v2, i, j) for i, j, _lk in open_list(v2)] if v2 is not None else None
    open_after = _open_counts(after_sc).get(net, 0)
    out = {**doc, "ok": True, "dry": bool(a.dry), "pieces": [piece_doc(p, h) for p, h in zip(pieces, hs or [""] * len(pieces))],
           "length_mm": _lengths(pieces), "notes": notes, "open_before": open_before, "open_after": open_after, "open_links_before": before,
           **({"open_links_after": after, "closed": [x for x in before if x not in after]} if after is not None else {}),
           **({"merged": merged} if merged else {}), "preview_current": preview_current(ctx)}
    return out


# --- a pair as one object (item 4: `route_pair`'s model, drawn) ------------------------------------------


def join_paths(pad, C, Q, d_next) -> list[list]:
    """The ways from the centre C of `pad` to Q (nm) in 0/45/90 legs that leave the pad straight, in draw's order: legal
    for the grid rules (every leg 0/45/90, the pad left along an axis through its centre, no turn back), then no leg
    under the minimum segment, then the gentlest turns (onto the half's first leg `d_next` included), then the shortest.
    The candidates: the two octile corners, and an axis stub out of each side of the pad (one to eight grid steps past
    its copper) followed by either octile corner."""
    cands = [_octile(C, Q, True), _octile(C, Q, False)]
    for ax in AXES:
        ext = _extent(pad, ax)
        for extra in range(1, 9):
            t = ext + extra * GRID_NM
            S = (C[0] + ax[0] * t, C[1] + ax[1] * t)
            cands += [[S] + _octile(S, Q, True), [S] + _octile(S, Q, False)]
    ranked = []
    for n, cs in enumerate(cands):
        pts = _dedupe([C, *cs, Q])
        dirs = [_dir(a, b) for a, b in zip(pts, pts[1:])]
        bad = any(d is None for d in dirs) or any(_breach(a, b, pad) for a, b in zip(pts, pts[1:]))
        turns = [_turn(d1, d2) for d1, d2 in zip(dirs, dirs[1:])] + ([_turn(dirs[-1], d_next)] if (d_next and not bad) else []) if not bad else [4]
        bad = bad or any(t >= 3 for t in turns)
        micro = any(_len(a, b) < MICRO_NM for a, b in zip(pts, pts[1:]))
        ranked.append(((bad, micro, max(turns, default=0), sum(turns), sum(_len(a, b) for a, b in zip(pts, pts[1:])), n), pts))
    ranked.sort(key=lambda r: r[0])
    seen, out = set(), []
    for key, pts in ranked:
        if key[0]:
            break
        t = tuple(pts)
        if t not in seen:
            seen.add(t)
            out.append(pts)
    return out


def _station_pad(sc, net: str, L: str, p):
    """The pad of `net` on L nearest the point p (nm): the station a half of the pair joins at that end."""
    from .route_grid import entry_pads

    pads = entry_pads(it for it in sc.items if it.kind == "pad" and it.net == net and L in it.layers)
    return min(pads, key=lambda it: (math.dist(it.at(), _ptmm(p)), it.owner), default=None)


def cmd_draw_pair(ctx, a) -> dict:
    """`pcbc tool draw B --pair P,N --pts "x,y;..."`: the polyline is the pair's centreline. It is snapped and made
    0/45/90 as any polyline (each move a fact), its turns cut to 45 degrees where both halves stay legal, and the two
    halves are its offsets at the compiled pitch (`route_pair.pair_pitch`: the pair width plus the larger of the
    compiled gap and the clearance between the two nets), so they run parallel and coupled by construction. Each half
    is cut back where it meets the board near a station (`route_pair._trim`, a step at a time) and joined to its net's
    pad nearest that end of the centreline by `join_paths` (the pad left straight, judged on the board with the partner
    half), its turns cut to 45 degrees. One layer and no vias, as `route_pair`. Both halves are judged by `route`'s
    judge (`tool._judge`) on the session board with the other half, and laid as locks of their nets."""
    from .route_cost import net_cost
    from .route_emit import seg_piece
    from .route_native import route_layers
    from .route_pair import PAIR_REACH_MM, TRIM_STEP_MM, _trim, offset, pair_pitch
    from .tool import Entry, Refused, _judge, _lengths, _net_view, _open_counts, _scene, _spec, merge_net, open_list, piece_doc, preview_current

    st = ctx.st
    sc = ctx.scene
    cs = st.job.constraints
    names = [x.strip() for x in str(a.pair).split(",") if x.strip()]
    if len(names) != 2:
        raise Refused([f"--pair {a.pair!r}: a pair is NETP,NETN"])
    P, N = names
    if a.net and a.net not in names:
        raise Refused([f"--pair {P},{N}: the net {a.net} is neither half"])
    ncp, ncn = net_cost(cs, P), net_cost(cs, N)
    if ncp.pair_partner != N:
        raise Refused([f"--pair {P},{N}: board.py declares no Pair of {P} and {N}" + (f" ({P}'s partner is {ncp.pair_partner})" if ncp.pair_partner else "")])
    for opt, what in (("width", "--width"), ("link", "--link"), ("vias_max", "--vias-max"), ("via_size", "--via-size"), ("via_drill", "--via-drill")):
        if getattr(a, opt, None) is not None:
            raise Refused([f"{what}: a pair is drawn at its compiled width and gap on one layer with no via (route_pair); {what} does not apply"])
    try:
        polys = parse_pts(a.pts)
    except ValueError as exc:
        raise Refused([str(exc)])
    if len(polys) != 1:
        raise Refused([f"--pair: the pair's centreline is one polyline ({len(polys)} given)"])
    first, pts = polys[0]
    if any(lay for _p, lay in pts):
        raise Refused(["--pair: a pair is drawn on one layer: a via in a pair is two vias and a change of reference, which nothing prices (route_pair); give the centreline's layer with --layer or L:x,y;..."])
    layers = tuple(L for L in route_layers(sc, ncp) if L in route_layers(sc, ncn))
    L = first or a.layer or (layers[0] if layers else "F.Cu")
    if L not in layers:
        raise Refused([f"--layer {L}: not a layer both halves may use ({', '.join(layers)})"])
    width = ncp.pair_width_mm or ncp.width_mm
    pitch = pair_pitch(sc, ncp, ncn)
    gap = round(pitch - width, 6)

    # The centreline: snapped and straightened as any polyline (it is not copper: no pad's centre snaps it).
    verts = [Vertex((_grid(_nm(p[0])), _grid(_nm(p[1]))), L, L, "grid", "", None, p, k, f"onto the {PLACE_GRID_MM:g} mm grid") for k, (p, _l) in enumerate(pts, 1)]
    given = {vx.index: vx for vx in verts}
    line = merge_same(verts)
    line, snapped, corner_rows = straighten(line, 1)
    f_m, moved = _moves(1, list(given.values()), {vx.index: vx for vx in line if vx.index})
    snapped = f_m + snapped
    line = simplify(line)
    if len(line) < 2:
        raise Refused(["--pair: the centreline has no length once its points are snapped"])

    def halves_of(pts_nm):
        mm = [_ptmm(p) for p in pts_nm]
        return offset(mm, +pitch / 2.0), offset(mm, -pitch / 2.0)

    def bad_centre(_L, cut):
        # A cut of the centreline is legal when both halves' copper there is (each judged against the board).
        h1, h2 = halves_of(cut)
        for net, h in ((P, h1), (N, h2)):
            for x, y in zip(h, h[1:]):
                why = seg_bad(sc, ctx.handles, net, L, (_nm(x[0]), _nm(x[1])), (_nm(y[0]), _nm(y[1])), width)
                if why is not None:
                    return why
        return None

    line, chamfers, f_x, fail = cut_corners(line, 1, bad_centre, slack=_nm(pitch * math.tan(math.pi / 8)))
    snapped += f_x
    if fail:
        return {"ok": False, "call": f"t{st.calls}", "pair": [P, N], "snapped": snapped, "facts": [fail]}
    centre = [vx.at for vx in line]
    h1, h2 = halves_of(centre)
    c0, c1 = centre[0], centre[-1]
    pa, na, pb, nb = _station_pad(sc, P, L, c0), _station_pad(sc, N, L, c0), _station_pad(sc, P, L, c1), _station_pad(sc, N, L, c1)
    if None in (pa, na, pb, nb) or pa is pb or na is nb:
        raise Refused([f"--pair: the centreline's two ends are not near two pads of each half on {L} (the pads nearest its start and its end must differ)"])
    d = lambda p, it: math.dist(p, it.at())  # noqa: E731
    hP, hN = (h1, h2) if d(h1[0], pa) + d(h2[0], na) <= d(h2[0], pa) + d(h1[0], na) else (h2, h1)
    facts_x: list[str] = []
    if d(hP[-1], pb) + d(hN[-1], nb) > d(hN[-1], pb) + d(hP[-1], nb) + 1e-9:
        facts_x.append(f"the halves would cross to land: at the centreline's end {P}'s half is nearer {nb.owner.split('@')[0]} ({N}) than {pb.owner.split('@')[0]}; a twist needs a via swap, which a pair drawn as one object does not lay (route_pair)")

    # Each half cut back where it meets the board near a station, then joined to its pads; further back a step at a
    # time when a join finds no legal way (route_pair's own loop, `_land`).
    why_last = ""
    got = None
    for extra in tuple(round(k * 2 * TRIM_STEP_MM, 6) for k in range(int(PAIR_REACH_MM / (2 * TRIM_STEP_MM)) + 1)):
        fork = sc.fork()
        mids = {}
        for net, h in ((P, hP), (N, hN)):
            mid = _trim(fork, h, net, L, width, PAIR_REACH_MM + 1.0, extra)
            if not mid:
                why_last = f"the {net} half is blocked along its middle (it meets the board more than {PAIR_REACH_MM + 1.0:g} mm from a station)"
                break
            fork.add(fork.item_of(x) for x in mid)
            mids[net] = [(_nm(x.a[0]), _nm(x.a[1])) for x in mid] + [(_nm(mid[-1].b[0]), _nm(mid[-1].b[1]))]
        if len(mids) < 2:
            break
        lines: dict = {}
        for net, ta, tb in ((P, pa, pb), (N, na, nb)):
            m = mids[net]
            seq = None
            ends = []
            for pad, Q, nxt in ((ta, m[0], m[1]), (tb, m[-1], m[-2])):
                C = _centre(pad)
                way = None
                for cand in join_paths(pad, C, Q, _dir(Q, nxt))[:40]:
                    if all(seg_bad(fork, ctx.handles, net, L, x, y, width) is None for x, y in zip(cand, cand[1:])):
                        way = cand
                        break
                if way is None:
                    why_last = f"{pad.owner.split('@')[0]} cannot join the {net} half at {_fmt(Q)} (no way out of it along its axes is legal)"
                    break
                ends.append(way)
            if len(ends) < 2:
                break
            pts_all = ends[0][:-1] + m + list(reversed(ends[1]))[1:]
            seq = [Vertex(p, L, L, "corner") for p in _dedupe(pts_all)]
            seq[0] = replace(seq[0], kind="pad", pad=ta, owner=ta.owner.split("@")[0])
            seq[-1] = replace(seq[-1], kind="pad", pad=tb, owner=tb.owner.split("@")[0])
            seq = simplify(seq)

            def bad_half(_L, cut, net=net):
                return next((w for w in (seg_bad(fork, ctx.handles, net, L, x, y, width) for x, y in zip(cut, cut[1:])) if w), None)

            seq, r_x, f_x, fail = cut_corners(seq, 1, bad_half)
            if fail:
                why_last = f"the {net} half: " + fail.split(": ", 1)[1]
                break
            lines[net] = (seq, r_x, [f.replace("polyline 1", f"the {net} half") for f in f_x])
            fork.add(fork.item_of(seg_piece(net, "route", L, _ptmm(x.at), _ptmm(y.at), width, owner=net)) for x, y in zip(seq, seq[1:]) if x.at != y.at)
        if len(lines) == 2:
            got = (extra, mids, lines)
            break
    if got is None:
        return {"ok": False, "call": f"t{st.calls}", "pair": [P, N], "snapped": snapped,
                "facts": [f"the pair {P}/{N} does not land on its pads from this centreline: {why_last or 'no layer'}", *facts_x]}
    extra, mids, lines = got
    pieces: dict = {}
    for net in (P, N):
        seq = lines[net][0]
        pieces[net] = [seg_piece(net, "route", L, _ptmm(x.at), _ptmm(y.at), round(width, 6), owner=net) for x, y in zip(seq, seq[1:]) if x.at != y.at]
        snapped += lines[net][2]
        chamfers += lines[net][1]
    coupled = round(min(sum(_len(x, y) for x, y in zip(m, m[1:])) for m in mids.values()) / 1e6, 4)
    doc = {"call": f"t{st.calls}", "pair": [P, N], "layer": L, "width_mm": width, "gap_mm": gap, "pitch_mm": pitch, "coupled_mm": coupled, "trim_extra_mm": extra,
           "stations": {P: [pa.owner.split("@")[0], pb.owner.split("@")[0]], N: [na.owner.split("@")[0], nb.owner.split("@")[0]]},
           "centreline": [list(_ptmm(p)) for p in centre], "snapped": snapped, "moved": moved, "corners": corner_rows, "chamfers": chamfers,
           "halves": {net: [list(_ptmm(x.at)) for x in lines[net][0]] for net in (P, N)}, "vias": 0}
    bad_all: list[str] = []
    notes: list[str] = []
    keep = ctx.scene
    try:
        for net, other, nc in ((P, N, ncp), (N, P, ncn)):
            fork = keep.fork()
            fork.add(fork.item_of(x) for x in pieces[other])
            ctx.scene = fork
            bad, nt = _judge(ctx, pieces[net], replace(nc, rule=None))
            bad_all += [f"{net}: {b}" for b in bad]
            notes += nt
    finally:
        ctx.scene = keep
    views = {net: _net_view(ctx, net) for net in (P, N)}
    before = {net: [_spec(v, i, j) for i, j, _lk in open_list(v)] for net, v in views.items()}
    open_before = {net: _open_counts(sc).get(net, 0) for net in (P, N)}
    if bad_all:
        return {**doc, "ok": False, "pieces": [piece_doc(x) for net in (P, N) for x in pieces[net]], "notes": notes,
                "fact": "the snapped pair is not legal on the session board", "clashes": bad_all, "facts": ["the snapped pair is not legal on the session board", *bad_all, *facts_x],
                "open_before": open_before, "open_after": open_before}
    hs: list[str] = []
    merged: list = []
    n = st.calls
    allp = [x for net in (P, N) for x in pieces[net]]
    if not a.dry:
        for k, x in enumerate(allp, 1):
            h = f"t{n}.{k}"
            st.entries.append(Entry(h, "t", x, n, f"draw --pair {P},{N}"))
            hs.append(h)
        st.touched.update({P, N})
        ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
        merged = merge_net(ctx, P) + merge_net(ctx, N)
        if merged:
            ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    after_sc = ctx.scene
    if a.dry:
        after_sc = ctx.scene.fork()
        after_sc.add(after_sc.item_of(x) for x in allp)
    after = {net: [_spec(v, i, j) for i, j, _lk in open_list(v)] for net, v in ((net, _net_view(ctx, net)) for net in (P, N))} if not a.dry else None
    out = {**doc, "ok": True, "dry": bool(a.dry), "pieces": [piece_doc(x, h) for x, h in zip(allp, hs or [""] * len(allp))],
           "length_mm": {net: _lengths(pieces[net]) for net in (P, N)}, "notes": notes,
           "open_before": open_before, "open_after": {net: _open_counts(after_sc).get(net, 0) for net in (P, N)}, "open_links_before": before,
           **({"open_links_after": after, "closed": [x for net in (P, N) for x in before[net] if x not in after[net]]} if after is not None else {}),
           **({"merged": merged} if merged else {}), "preview_current": preview_current(ctx)}
    return out

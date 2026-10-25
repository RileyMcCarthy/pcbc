"""`pcbc tool draw`: the router the AI uses (owner, 2026-10-24, `docs/direction.md` §0.4b; `docs/ai-tools.md` §17).

    pcbc tool draw B NET --pts "x,y;x,y@B.Cu;..." [--pts ...] [--layer L] [--width W] [--link NET:A->B]
                         [--vias-max N] [--via-size D] [--via-drill d] [--dry]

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
    differ at a layer change: the via), what it is snapped to (`pad`/`via`: a centre, fixed; `grid`; `corner`: put in by
    draw), and the AI's own point and its number in the polyline (0 for a corner)."""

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
        return self.kind in ("pad", "via")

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


def cmd_draw(ctx, a) -> dict:
    from .route_emit import seg_piece, via_piece
    from .route_native import GROUP_REASON, _through_net, link_physics
    from .tool import Entry, Refused, _budget_doc, _judge, _lengths, _net_view, _open_counts, _physics_doc, _scene, _spec, merge_net, narrow, open_list, piece_doc, preview_current
    from .via_budget import left as via_left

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

    if any(vx.via for poly in lines for vx in poly) and not lnc.via_allowed:
        at = next(vx.at for poly in lines for vx in poly if vx.via)
        raise Refused([f"a layer change at {_fmt(at)}: {net}'s copper here allows no via ({lnc.prov.get('vias') or (lk.vias_src if lk is not None and lk.vias_src else '') or 'its Path or preset'})"])
    key = lk.key if (lk is not None and (v.fielded or _through_net(cs, net))) else ""
    group = lnc.group if (lnc.group is not None and getattr(lnc.group, "count", 1) > 1) else None
    pieces = []
    groups_doc = []
    for poly in lines:
        legs = [[p.at, q.at, p.layer_out] for p, q in zip(poly, poly[1:])]
        extra = []
        for k, vx in enumerate(poly):
            if not vx.via:
                continue
            if group is None:
                extra.append(via_piece(net, "route", _ptmm(vx.at), size, drill, owner=net, link=key))
                continue
            out_leg = legs[k] if k < len(legs) else None
            in_leg = legs[k - 1] if k > 0 else None
            span = (group.count - 1) * group.pitch_mm * 1e6
            if out_leg is not None and _len(out_leg[0], out_leg[1]) + 1 >= span:
                d = _dir(out_leg[0], out_leg[1])
                far, barrels, landing, pitch, n = group_line(vx.at, d, group, lnc, vx.layer_in, vx.layer_out, sc.stack)
                p1, pn = vx.at, far
                out_leg[0] = far
            elif in_leg is not None and _len(in_leg[0], in_leg[1]) + 1 >= span:
                d = _dir(in_leg[1], in_leg[0])
                far, barrels, landing, pitch, n = group_line(vx.at, d, group, lnc, vx.layer_out, vx.layer_in, sc.stack)
                p1, pn = far, vx.at
                in_leg[1] = far
                barrels = tuple(reversed(barrels))
            else:
                lens = [f"{_len(x[0], x[1]) / 1e6:.4f} mm" for x in (in_leg, out_leg) if x is not None]
                return {"ok": False, "call": f"t{st.calls}", "net": net, "snapped": snapped,
                        "facts": [f"the layer change at {_fmt(vx.at)} places {net}'s via group ({group.count} barrels at {group.pitch_mm:g} mm pitch: a {span / 1e6:.4f} mm flow-through line, {lk.source if lk is not None else 'its link'}) along a leg of the polyline, and the legs there are {' and '.join(lens) or 'none'}"]}
            for lay in (vx.layer_in, vx.layer_out):
                extra.append(seg_piece(net, GROUP_REASON, lay, _ptmm(p1), _ptmm(pn), landing, owner=net, link=key))
            for b in barrels:
                extra.append(via_piece(net, GROUP_REASON, b, size, drill, owner=net, link=key))
            groups_doc.append({"at": list(_ptmm(vx.at)), "barrels": [list(b) for b in barrels], "pitch_mm": pitch, "landing_mm": landing, "count": n, "line": [list(_ptmm(p1)), list(_ptmm(pn))]})
        for p, q, lay in legs:
            if p != q:
                pieces.append(seg_piece(net, "route", lay, _ptmm(p), _ptmm(q), round(lnc.width_on(lay), 6), owner=net, link=key))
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
           "polylines": [[[*_ptmm(vx.at), vx.layer_in] + ([vx.layer_out] if vx.via else []) for vx in poly] for poly in lines],
           "vias": vias, "via_budget": budget, **({"via_groups": groups_doc} if groups_doc else {})}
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

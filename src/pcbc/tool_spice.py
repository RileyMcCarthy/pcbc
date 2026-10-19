"""Bench B1 of `docs/spice-stage.md` (a Path's DC current), on the last build's board (`pcbc tool spice` on the
`ai-tools` branch, whose module this is, bb28607; here it is called as `bench_b1(board, out=...)`).

Each `Path(amps=)` net's as-built copper becomes a resistor network: a segment is rho L / (w t) at its layer's
copper thickness, a via is its plated barrel between consecutive copper layers, a pad is one node (with the part
of any track whose centreline lies inside its copper: only copper outside a pad is charged, the same for every lead). The
declared current enters at the first station and leaves at each drawing station (the last, for a number);
`ngspice -b` solves the operating point, and every segment and barrel is judged at its solved current
against the rating of the same functions that sized it: `stackup.current_width_mm` (without the pcbc floor)
at the path's temperature rise, with the plane credit the design assumed for that layer
(`constraints._reference_for` over `ConstraintSet.planes`), and `stackup.via_amps`.

A multi-pad station (USB-C `J1.VBUS` is the pads `A4B9` and `B4A9`) is one node off the board: each of its pads is
joined to it by `STATION_OHMS`, so the current enters (or leaves) through every pad the copper reaches and the
solved share of each pad is reported (`station_pads`). That is the model's assumption, said in every row it
touches: the part, or what mates with it, joins the station's pads. A pad the copper does not reach carries
nothing in it. Where the station is a tee (`docs/net-path-physics.md` §1.2, owner 2026-10-18), each pad's lead was
sized for an even split of the station's current, an assumption the compiler states (`Link.share`): the row's `tee`
puts each pad's solved share beside the share its lead was sized for, and every piece of a lead is judged at its
solved current like any other piece.

What this trial bench does not do, said in every verdict it touches: a net with a pour is `not checked`
(the pour mesh is not built); the plane credit is the design's, not read off the board under each piece;
the off-path "carries none" rule is not judged (a core line carries no role group).
"""

from __future__ import annotations

import json
import math
import shutil
import subprocess
from pathlib import Path

RHO = 1.72e-8  # ohm m at 20 C (stackup.RHO_CU_OHM_M)
STATION_OHMS = 1e-6
"""Each pad of a multi-pad station to the station's node off the board: small against any copper (a 0.4 mm x 1 mm
1 oz track is about 1.2 mOhm), so the shares are the copper's, and never zero, so each pad's share is a current."""
NGSPICE = "/opt/homebrew/bin/ngspice"


class _UF:
    def __init__(self):
        self.p: dict = {}

    def find(self, x):
        self.p.setdefault(x, x)
        while self.p[x] != x:
            self.p[x] = self.p[self.p[x]]
            x = self.p[x]
        return x

    def union(self, a, b):
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            self.p[max(ra, rb, key=str)] = min(ra, rb, key=str)


def _proj(p, a, b) -> tuple[float, float]:
    """(t in [0, 1] along a->b of the point nearest p, its distance)."""
    ax, ay = a
    dx, dy = b[0] - ax, b[1] - ay
    L2 = dx * dx + dy * dy
    t = 0.0 if L2 == 0 else max(0.0, min(1.0, ((p[0] - ax) * dx + (p[1] - ay) * dy) / L2))
    q = (ax + t * dx, ay + t * dy)
    return t, math.dist(p, q)


def _in_pad(pt, pad, layer, slack: float) -> bool:
    from .route_geom import hull_dist2

    if layer not in pad.cu_layers:
        return False
    return any(math.sqrt(hull_dist2((pt,), sh.pts)) <= sh.r + slack + 1e-6 for sh in pad.copper)


def _span(a, b, sh) -> tuple[float, float] | None:
    """(t0, t1) along a->b of the part of the centreline inside the copper `sh` (`hull(pts) + disc(r)`, convex, so
    the part is one interval), or None when the centreline does not enter it. Its distance to the shape is convex in
    t: golden section finds the nearest point, bisection each edge, to 1e-9 of the segment."""
    from .route_geom import hull_dist2

    def f(t):
        q = (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))
        return math.sqrt(hull_dist2((q,), sh.pts)) - sh.r

    if math.sqrt(hull_dist2((tuple(a), tuple(b)), sh.pts)) > sh.r + 1e-6:
        return None
    g = (math.sqrt(5.0) - 1.0) / 2.0
    lo, hi = 0.0, 1.0
    for _ in range(64):
        m1, m2 = hi - g * (hi - lo), lo + g * (hi - lo)
        if f(m1) <= f(m2):
            hi = m2
        else:
            lo = m1
    tm = (lo + hi) / 2.0
    if f(tm) > 1e-6:
        return None

    def edge(out_t, in_t):
        if f(out_t) <= 1e-6:
            return out_t
        for _ in range(48):
            mid = (out_t + in_t) / 2.0
            if f(mid) <= 1e-6:
                in_t = mid
            else:
                out_t = mid
        return in_t

    t0, t1 = edge(0.0, tm), edge(1.0, tm)
    return (t0, t1) if t1 - t0 > 1e-9 else None


def network(segs, vias, pads, stack):
    """(resistors [(node a, node b, ohms, what)], the pad node of each pad id) for one net's copper.
    `segs`: [(id, layer, a, b, w)]; `vias`: [(id, at, size, drill, layers)]; `pads`: PadGeoms of the net.

    A pad is one node, and so is every track's copper inside it: where a segment's centreline lies within a pad's
    copper, that part of the segment is the pad, and only the part outside is charged, from the pad's edge (round 3b,
    2026-10-19). One rule for every track, so the two leads of a tee are judged alike; before, a segment with both
    ends within half its width of the pad was the pad whole (outside part too) and one with an end farther out was
    charged whole (inside part too), and the split followed how the router cut the lead, not its copper. A track
    whose centreline does not enter the pad but whose edge touches it (a via: whose barrel's land does) is joined at
    its end (or where it passes nearest the pad's centre) and charged whole, unless the copper there already reaches
    the pad by a track whose centreline enters it, which then carries the current from the pad's edge."""
    uf = _UF()
    cuts: dict[str, set] = {s[0]: {0.0, 1.0} for s in segs}
    inside: dict[str, list] = {s[0]: [] for s in segs}
    entering: dict[str, set] = {}  # pad id: the segments whose centreline enters its copper
    touch: list = []  # (node, pad id): copper that touches a pad without its centreline entering it
    joins: list = []

    def seg_node(sid, t):
        return ("s", sid, round(t, 9))

    pad_node = {}
    for p in pads:
        pad_node[f"{p.ref}.{p.num}"] = ("p", p.ref, p.num)
    # segment against segment, via and pad
    for i, (sid, L, a, b, w) in enumerate(segs):
        for p in pads:
            if L in p.cu_layers:
                spans = [sp for sp in (_span(a, b, sh) for sh in p.copper) if sp is not None]
                if spans:
                    for t0, t1 in spans:
                        t0, t1 = round(t0, 9), round(t1, 9)
                        cuts[sid].update((t0, t1))
                        joins += [(seg_node(sid, t0), pad_node[f"{p.ref}.{p.num}"]), (seg_node(sid, t1), pad_node[f"{p.ref}.{p.num}"])]
                        inside[sid].append((t0, t1))
                        entering.setdefault(f"{p.ref}.{p.num}", set()).add(sid)
                    continue
            hit = False
            for t, e in ((0.0, a), (1.0, b)):
                if _in_pad(e, p, L, w / 2.0):
                    touch.append((seg_node(sid, t), f"{p.ref}.{p.num}"))
                    hit = True
            if not hit and L in p.cu_layers:
                # the segment passes over the pad without ending in it: joined where it is nearest the pad's centre
                t, _dd = _proj(p.at, a, b)
                if _in_pad((a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])), p, L, w / 2.0):
                    cuts[sid].add(round(t, 9))
                    touch.append((seg_node(sid, t), f"{p.ref}.{p.num}"))
        for vid, at, size, _drill, layers in vias:
            if L not in layers:
                continue
            t, dd = _proj(at, a, b)
            if dd <= w / 2.0 + size / 2.0 + 1e-6:
                cuts[sid].add(round(t, 9))
                joins.append((seg_node(sid, t), ("v", vid, L)))
        for j in range(i + 1, len(segs)):
            sj, Lj, aj, bj, wj = segs[j]
            if Lj != L:
                continue
            reach = (w + wj) / 2.0 + 1e-6
            made = False
            for t, e in ((0.0, a), (1.0, b)):
                tt, dd = _proj(e, aj, bj)
                if dd <= reach:
                    cuts[sj].add(round(tt, 9))
                    joins.append((seg_node(sid, t), seg_node(sj, tt)))
                    made = True
            for tt, e in ((0.0, aj), (1.0, bj)):
                t, dd = _proj(e, a, b)
                if dd <= reach:
                    cuts[sid].add(round(t, 9))
                    joins.append((seg_node(sj, tt), seg_node(sid, t)))
                    made = True
            if not made:
                x = _cross(a, b, aj, bj)
                if x is not None:
                    cuts[sid].add(round(x[0], 9))
                    cuts[sj].add(round(x[1], 9))
                    joins.append((seg_node(sid, x[0]), seg_node(sj, x[1])))
    for vid, at, size, _drill, layers in vias:
        for p in pads:
            for L in layers:
                if _in_pad(at, p, L, 0.0):
                    joins.append((("v", vid, L), pad_node[f"{p.ref}.{p.num}"]))  # in the pad: the pad
                elif _in_pad(at, p, L, size / 2.0):
                    touch.append((("v", vid, L), f"{p.ref}.{p.num}"))
        for vid2, at2, size2, _d2, layers2 in vias:
            if vid2 <= vid or math.dist(at, at2) > (size + size2) / 2.0 + 1e-6:
                continue
            for L in set(layers) & set(layers2):
                joins.append((("v", vid, L), ("v", vid2, L)))
    # A touch is a join only where the copper does not already reach the pad by a track whose centreline enters it:
    # otherwise the touch would short the entering track's part outside the pad (the tee fixture's B4A9 lead: its first
    # segment ends 0.18 mm past the pad's edge, and the next one, starting there, touches the pad with its round end).
    partners: dict = {}
    for x, y in joins:
        if x[0] == "s" and y[0] in ("s", "v"):
            partners.setdefault(y, set()).add(x[1])
        if y[0] == "s" and x[0] in ("s", "v"):
            partners.setdefault(x, set()).add(y[1])
    for node, pid in touch:
        if not (partners.get(node, set()) & entering.get(pid, set())):
            joins.append((node, pad_node[pid]))
    for x, y in joins:
        uf.union(x, y)
    res = []
    for sid, L, a, b, w in segs:
        ts = sorted(cuts[sid])
        t_mm = stack.copper_t(L)
        for t0, t1 in zip(ts, ts[1:]):
            ln = math.dist(a, b) * (t1 - t0)
            if ln <= 1e-9 or any(s0 - 1e-9 <= t0 and t1 <= s1 + 1e-9 for s0, s1 in inside[sid]):
                uf.union(seg_node(sid, t0), seg_node(sid, t1))
                continue
            res.append((seg_node(sid, t0), seg_node(sid, t1), RHO * ln * 1e-3 / (w * 1e-3 * t_mm * 1e-3), ("seg", sid)))
    order = list(stack.copper_layers())
    z = {}
    acc = 0.0
    for m in stack.stack:
        if getattr(m, "layer", None) in order:
            z[m.layer] = acc + m.thickness_mm / 2.0
        acc += m.thickness_mm
    plating = stack.via_plating_mm
    for vid, at, size, drill, layers in vias:
        span = [L for L in order if order.index(layers[0]) <= order.index(L) <= order.index(layers[-1])]
        r = drill / 2.0
        area = math.pi * ((r + plating) ** 2 - r * r) * 1e-6
        for L0, L1 in zip(span, span[1:]):
            res.append((("v", vid, L0), ("v", vid, L1), RHO * abs(z[L1] - z[L0]) * 1e-3 / area, ("via", vid)))
    out = []
    for x, y, ohm, what in res:
        fx, fy = uf.find(x), uf.find(y)
        if fx != fy:
            out.append((fx, fy, ohm, what))
    return out, {k: uf.find(v) for k, v in pad_node.items()}


def station_nodes(stations, written, node_of) -> tuple[list, list]:
    """(each station's node, the ties): a station whose pads the copper makes one node is that node; a multi-pad
    station whose pads are apart is a node off the board, `("station", name)`, tied to each pad's node (`ties`:
    `(station node, pad node, pad id)`, each `STATION_OHMS`), so the current enters through every pad. None for a
    station with no pad on the board."""
    nodes: list = []
    ties: list = []
    for k, stn in enumerate(stations):
        got = [(p, node_of[p]) for p in stn if p in node_of]
        if not got:
            nodes.append(None)
            continue
        if len({n for _p, n in got}) == 1:
            nodes.append(got[0][1])
            continue
        node = ("station", written[k])
        ties += [(node, n, pid) for pid, n in got]
        nodes.append(node)
    return nodes, ties


def _cross(a, b, c, d):
    """(t along a-b, u along c-d) where the two centrelines cross, or None."""
    r = (b[0] - a[0], b[1] - a[1])
    s = (d[0] - c[0], d[1] - c[1])
    den = r[0] * s[1] - r[1] * s[0]
    if abs(den) < 1e-12:
        return None
    t = ((c[0] - a[0]) * s[1] - (c[1] - a[1]) * s[0]) / den
    u = ((c[0] - a[0]) * r[1] - (c[1] - a[1]) * r[0]) / den
    if 0.0 <= t <= 1.0 and 0.0 <= u <= 1.0:
        return t, u
    return None


def solve(res, sources, ref, work: Path) -> dict:
    """ngspice -b `.op` over the resistors; {node: volts}. `sources` [(node into, node out, amps)]."""
    names: dict = {ref: "0"}

    def nm(x):
        if x not in names:
            names[x] = f"n{len(names)}"
        return names[x]

    lines = ["* pcbc tool spice: bench B1", ".options klu"]
    for k, (x, y, ohm, _w) in enumerate(res):
        lines.append(f"R{k} {nm(x)} {nm(y)} {ohm:.12g}")
    for k, (into, out, amps) in enumerate(sources):
        lines.append(f"I{k} {nm(out)} {nm(into)} {amps:.12g}")
    # One `print v(node)` per node, each a `v(nK) = value` line: `print all` names its one vector `all` when the
    # circuit has a single node (trial 1: node's 1 A LOAD was read as 0 A, 0 mV).
    out_txt = work / "out.txt"
    lines += [".control", "set numdgt=15", "op", *(f"print v({n}) >> {out_txt}" for n in sorted(set(names.values()) - {"0"}, key=lambda x: int(x[1:]))), "quit", ".endc", ".end"]
    work.mkdir(parents=True, exist_ok=True)
    deck = work / "deck.cir"
    deck.write_text("\n".join(lines) + "\n")
    (work / "deck.map").write_text(json.dumps({v: str(k) for k, v in names.items()}, indent=0))
    if (work / "out.txt").exists():
        (work / "out.txt").unlink()
    run = subprocess.run([NGSPICE if Path(NGSPICE).exists() else (shutil.which("ngspice") or "ngspice"), "-b", str(deck)], capture_output=True, text=True, timeout=120)
    if not (work / "out.txt").exists():
        raise RuntimeError(f"ngspice wrote no operating point ({run.stderr.strip()[-300:] or run.stdout.strip()[-300:]})")
    volts = {"0": 0.0}
    for line in (work / "out.txt").read_text().splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            k = k.strip()
            if k.startswith("v(") and k.endswith(")"):
                k = k[2:-1]
            volts[k] = float(v)
    inv = {v: k for k, v in names.items()}
    missing = sorted(set(names.values()) - set(volts), key=lambda x: int(x[1:]) if x[1:].isdigit() else 0)
    if missing:
        raise RuntimeError(f"ngspice printed no voltage for node(s) {', '.join(missing[:6])}")
    return {inv[k]: v for k, v in volts.items() if k in inv}


def bench_b1(board: Path, *, nets=None, out: Path, unstamped: bool = False) -> dict:
    from .build import INPUTS, stale_reason
    from .compile import compile_design
    from .constraints import _reference_for
    from .gen import decompile
    from .language import load_board, load_layout
    from .layout_emit import uuid_of
    from .layout_job import board_pads
    from .project import layout_dir
    from .stackup import current_width_mm, get_stackup, via_amps

    board = Path(board).resolve()
    design = load_board(board)
    layout = layout_dir(board)
    pcb = layout / "routed" / "layout.kicad_pcb"
    note = ""
    if not (layout / INPUTS).exists():
        if not unstamped or not pcb.exists():
            return {"ok": False, "facts": [f"not checked: {pcb} has no route stamp (the last build did not finish; bench B1 runs on a board the build verified; --unstamped runs it on the emitted board anyway)"]}
        note = "the board has no route stamp (the last build did not finish): these numbers are of the emitted board, which no build verified"
    else:
        cur, why = stale_reason(layout, board, design)
        if cur not in ("route", "fab"):
            return {"ok": False, "facts": [f"not checked: the routed board is stale ({why})"]}
    text = pcb.read_text()
    back = decompile(text)
    pads, _layers = board_pads(design, text)
    job = compile_design(design)
    cs = job.constraints
    stack = get_stackup(job.stackup)
    # every object's line: the core file's, or the gen file's
    where = {}
    gen = layout / "routed" / "layout.gen.py"
    n0 = len(design.copper)
    load_layout(gen, design, source="gen")
    for c in design.copper:
        if c.where:
            where[c.uuid or uuid_of(c, board.stem)] = c.where
            where.setdefault(uuid_of(c, board.stem), c.where)
    design.copper = design.copper[:n0]
    rows, facts = [], []
    paths = [p for c in (cs.constraints if cs is not None else ()) for p in (c.paths or ()) if p.amps is not None]
    for ps in paths:
        if nets and ps.net not in nets:
            continue
        head = f"{ps.net}: Path line {ps.line} ({ps.amps:g} A, {' -> '.join(ps.written)})"
        if any(c.kind == "pour" and c.net == ps.net and not c.keepout for c in back.copper):
            rows.append({"path": head, "verdict": "not checked: the net has a pour; the pour mesh of bench B1 is not built in this trial"})
            continue
        segs = [(c.uuid, c.layer, tuple(c.a), tuple(c.b), float(c.width)) for c in back.copper if c.kind == "seg" and c.net == ps.net]
        vias = [(c.uuid, tuple(c.at), float(c.size), float(c.drill), tuple(c.layers or ("F.Cu", "B.Cu"))) for c in back.copper if c.kind == "via" and c.net == ps.net]
        mine = [p for p in pads if p.net == ps.net and p.copper]
        res, node_of = network(segs, vias, mine, stack)
        st_nodes, ties = station_nodes(ps.stations, ps.written, node_of)
        miss = ["/".join(stn) for stn, n in zip(ps.stations, st_nodes) if n is None]
        if miss:
            rows.append({"path": head, "verdict": f"not checked: station {', '.join(miss)} has no pad on the board"})
            continue
        res = res + [(st, pn, STATION_OHMS, ("station", pid)) for st, pn, pid in ties]
        # the component that holds the first station
        adj: dict = {}
        for x, y, _o, _w in res:
            adj.setdefault(x, set()).add(y)
            adj.setdefault(y, set()).add(x)
        seen = {st_nodes[0]}
        todo = [st_nodes[0]]
        while todo:
            x = todo.pop()
            for y in adj.get(x, ()):
                if y not in seen:
                    seen.add(y)
                    todo.append(y)
        apart = [ps.written[k] for k, n in enumerate(st_nodes) if n not in seen]
        if apart:
            rows.append({"path": head, "verdict": f"fail: no copper joins {ps.written[0]} to {', '.join(apart)}"})
            facts.append(f"spice: {head}: no copper joins {ps.written[0]} to {', '.join(apart)}")
            continue
        res = [r for r in res if r[0] in seen]
        if ps.draws:
            by = {w: a for w, a in ps.draws}
            sources = [(st_nodes[0], st_nodes[k], by[w]) for k, w in enumerate(ps.written) if w in by and k > 0]
        else:
            sources = [(st_nodes[0], st_nodes[-1], ps.amps)]
        work = Path(out) / f"{ps.net}-line{ps.line}"
        try:
            v = solve(res, sources, st_nodes[-1], work)
        except (RuntimeError, OSError, subprocess.TimeoutExpired) as exc:
            rows.append({"path": head, "verdict": f"not checked: {exc}"})
            continue
        dt = next((lk.current.temp_rise_c for lk in ps.links if lk.current is not None), 10.0)
        flow: dict = {}
        pad_share: dict = {}
        for x, y, ohm, what in res:
            i = abs(v.get(x, 0.0) - v.get(y, 0.0)) / ohm
            if what[0] == "station":
                pad_share[what[1]] = round(i, 4)
                continue
            flow[what] = max(flow.get(what, 0.0), i)
        bad, worst = [], []
        for (kind, uid), i in sorted(flow.items(), key=lambda kv: -kv[1]):
            line = where.get(uid, uid)
            if kind == "seg":
                c = next(s for s in segs if s[0] == uid)
                ref = _reference_for(stack, c[1], cs.planes)
                need = current_width_mm(i, dt, stack, ref[0] if ref else None, c[1]).value if i > 1e-9 else 0.0
                row = {"piece": line, "kind": "seg", "layer": c[1], "w_mm": c[4], "amps": round(i, 4), "needs_mm": round(need, 4), "plane": ref[2] if ref else "no plane"}
                if c[4] + 1e-6 < need:
                    bad.append(row)
            else:
                c = next(s for s in vias if s[0] == uid)
                rating = via_amps(c[3], stack.via_plating_mm, dt)
                row = {"piece": line, "kind": "via", "drill_mm": c[3], "amps": round(i, 4), "rating_a": rating}
                if i > rating + 1e-9:
                    bad.append(row)
            worst.append(row)
        drop = max(abs(v.get(n, 0.0)) for n in st_nodes)
        verdict = "pass" if not bad else "fail"
        row = {"path": head, "verdict": verdict, "temp_rise_c": dt, "drop_mv": round(drop * 1000, 3), "over": bad, "pieces": worst[:12], "deck": str(work / "deck.cir"),
               "limits": "plane credit is the design's per layer; off-path carries-none not judged"}
        if ties:
            row["station_pads"] = {pid: pad_share.get(pid, 0.0) for _st, _pn, pid in ties}
            row["limits"] += "; a multi-pad station's pads are one node off the board (the part or its mate joins them), each pad's share solved"
            leads = {x.a[0]: x for x in cs.links_of(ps.net) if x.lead}
            tee = {}
            for _st, _pn, pid in ties:
                lk = leads.get(pid)
                if lk is None or lk.current is None:
                    continue
                got = pad_share.get(pid, 0.0)
                tee[pid] = {"solved_a": got, "sized_a": round(lk.current.amps, 4), "lead": lk.key, "ratio": round(got / lk.current.amps, 4) if lk.current.amps else None}
            if tee:
                row["tee"] = tee
                row["share"] = next(x.share for x in leads.values() if x.a[0] in tee)
                for pid, t in tee.items():
                    if t["solved_a"] > t["sized_a"] + 1e-6:
                        row.setdefault("notes", []).append(
                            f"{pid} carries {t['solved_a']:.3f} A, more than the {t['sized_a']:g} A its lead {t['lead']} was sized for "
                            f"({row['share']}); its pieces are judged at the solved current above"
                        )
        rows.append(row)
        for b in bad:
            if b["kind"] == "seg":
                facts.append(f"spice: {head}: {b['piece']} {b['w_mm']:g} mm on {b['layer']} carries {b['amps']:.3f} A, where current_width_mm gives {b['needs_mm']:.3f} mm at {dt:g} C ({b['plane']})")
            else:
                facts.append(f"spice: {head}: {b['piece']} drill {b['drill_mm']:g} mm carries {b['amps']:.3f} A; via_amps rates one barrel {b['rating_a']:g} A at {dt:g} C")
    return {"ok": not facts, "bench": "B1", "paths": rows, "facts": facts, **({"note": note} if note else {})}


def solve_py(res, sources, ref) -> dict:
    """The operating point `solve` asks ngspice for, in pure Python: nodal analysis by Gaussian elimination with
    partial pivoting over the nodes the resistors join, `ref` at 0 V. `sources` [(node into, node out, amps)], as
    `solve`. For the router's check of a tee (`tee_solve`), which runs per tee point tried and may not wait on a
    subprocess; bench B1 keeps ngspice. Every node must reach `ref` through the resistors."""
    nodes = sorted({x for r in res for x in r[:2]} - {ref}, key=repr)
    idx = {n: k for k, n in enumerate(nodes)}
    n = len(nodes)
    g = [[0.0] * n for _ in range(n)]
    rhs = [0.0] * n
    for x, y, ohm, _w in res:
        c = 1.0 / ohm
        if x in idx:
            g[idx[x]][idx[x]] += c
        if y in idx:
            g[idx[y]][idx[y]] += c
        if x in idx and y in idx:
            g[idx[x]][idx[y]] -= c
            g[idx[y]][idx[x]] -= c
    for into, out, amps in sources:
        if into in idx:
            rhs[idx[into]] += amps
        if out in idx:
            rhs[idx[out]] -= amps
    for col in range(n):
        piv = max(range(col, n), key=lambda r: abs(g[r][col]))
        if abs(g[piv][col]) < 1e-30:
            raise RuntimeError(f"no DC solution: node {nodes[col]!r} reaches no reference")
        if piv != col:
            g[col], g[piv] = g[piv], g[col]
            rhs[col], rhs[piv] = rhs[piv], rhs[col]
        for r in range(col + 1, n):
            f = g[r][col] / g[col][col]
            if f:
                row, top = g[r], g[col]
                for k in range(col, n):
                    row[k] -= f * top[k]
                rhs[r] -= f * rhs[col]
    v = [0.0] * n
    for r in range(n - 1, -1, -1):
        v[r] = (rhs[r] - sum(g[r][k] * v[k] for k in range(r + 1, n))) / g[r][r]
    return {**{nd: v[idx[nd]] for nd in nodes}, ref: 0.0}


class _Pad:
    """A scene pad item as `network` reads a pad (`ref`, `num`, `cu_layers`, `copper`, `at`)."""

    def __init__(self, owner: str, items):
        self.ref, _, self.num = owner.partition(".")
        self.cu_layers = frozenset().union(*(it.layers for it in items))
        self.copper = tuple(it.copper for it in items if it.copper is not None)
        self.at = items[0].at()


def tee_solve(pieces, pad_items, station: tuple[str, ...], far: str, amps: float, stack) -> dict:
    """Bench B1's model of one tee (`docs/net-path-physics.md` §1.2, round 3): the tee's copper (`pieces`, its leads and
    trunk) as resistors, the station's pads joined off the board by `STATION_OHMS` (the part, or its mate, joins them),
    `amps` into the station and out at the far station's pad `far`. `{"pads": {pad: solved A}, "pieces": [(piece,
    solved A)]}`: what each lead really carries. The even split the leads were sized for is the planning assumption;
    this is the copper's answer."""
    by: dict[str, list] = {}
    for it in pad_items:
        by.setdefault(it.owner.split("@")[0], []).append(it)
    pads = [_Pad(o, its) for o, its in sorted(by.items()) if o in station or o == far]
    segs, vias, of = [], [], {}
    for k, pc in enumerate(pieces):
        if pc.kind == "seg":
            segs.append((f"s{k}", pc.layer, tuple(pc.a), tuple(pc.b), float(pc.w)))
        else:
            vias.append((f"v{k}", tuple(pc.a), float(pc.w), float(pc.drill or 0.0), tuple(stack.copper_layers())))
        of[f"s{k}" if pc.kind == "seg" else f"v{k}"] = pc
    res, node_of = network(segs, vias, pads, stack)
    if far not in node_of or any(p not in node_of for p in station):
        return {"pads": {}, "pieces": [], "why": "the tee's copper reaches no pad of the far station or of the station"}
    st = ("station",)
    res = res + [(st, node_of[p], STATION_OHMS, ("station", p)) for p in station]
    v = solve_py(res, [(st, node_of[far], amps)], node_of[far])
    pads_a: dict = {}
    flow: dict = {}
    for x, y, ohm, what in res:
        i = abs(v.get(x, 0.0) - v.get(y, 0.0)) / ohm
        if what[0] == "station":
            pads_a[what[1]] = i
        else:
            flow[what[1]] = max(flow.get(what[1], 0.0), i)
    return {"pads": pads_a, "pieces": [(of[k], i) for k, i in sorted(flow.items())]}


def station_shares(text: str, pads, ps, stack) -> tuple[dict, str]:
    """`station_flows` without the pieces."""
    got, why = station_flows(text, pads, ps, stack)
    return got.get("pads", {}), why


def station_flows(text: str, pads, ps, stack) -> tuple[dict, str]:
    """({pad: solved A} for each pad of a multi-pad station of Path `ps` on the emitted board `text`, why not) — bench B1's
    model (`network`, the station's pads joined off the board by `STATION_OHMS`, the Path's current in at its first
    station and out at its last), solved in pure Python (`solve_py`). The ampacity gate walks each tee lead at its pad's
    solved current, not at the even split it was sized for (round 3, 2026-10-18). `pads` are the board's `PadGeom`s."""
    from .gen import decompile

    back = decompile(text)
    segs = [(c.uuid or c.id, c.layer, tuple(c.a), tuple(c.b), float(c.width)) for c in back.copper if c.kind == "seg" and c.net == ps.net]
    vias = [(c.uuid or c.id, tuple(c.at), float(c.size), float(c.drill), tuple(c.layers or ("F.Cu", "B.Cu"))) for c in back.copper if c.kind == "via" and c.net == ps.net]
    mine = [p for p in pads if p.net == ps.net and p.copper]
    res, node_of = network(segs, vias, mine, stack)
    st_nodes, ties = station_nodes(ps.stations, ps.written, node_of)
    if not ties:
        return {}, "no multi-pad station of the path has pads apart"
    if any(n is None for n in st_nodes):
        return {}, "a station of the path has no pad on the board"
    res = res + [(st, pn, STATION_OHMS, ("station", pid)) for st, pn, pid in ties]
    adj: dict = {}
    for x, y, _o, _w in res:
        adj.setdefault(x, set()).add(y)
        adj.setdefault(y, set()).add(x)
    seen, todo = {st_nodes[0]}, [st_nodes[0]]
    while todo:
        x = todo.pop()
        for y in adj.get(x, ()):
            if y not in seen:
                seen.add(y)
                todo.append(y)
    if any(n not in seen for n in st_nodes):
        return {}, "no copper joins the path's stations"
    res = [r for r in res if r[0] in seen]
    if ps.draws:
        return {}, "a draws-Path's shares are not solved here"
    v = solve_py(res, [(st_nodes[0], st_nodes[-1], float(ps.amps))], st_nodes[-1])
    flows: dict = {}
    for x, y, ohm, what in res:
        if what[0] != "station":
            flows[what[1]] = max(flows.get(what[1], 0.0), abs(v.get(x, 0.0) - v.get(y, 0.0)) / ohm)
    pads_a = {what[1]: abs(v.get(x, 0.0) - v.get(y, 0.0)) / ohm for x, y, ohm, what in res if what[0] == "station"}
    return {"pads": pads_a, "flows": flows}, ""


def tee_lead_fails(text: str, doc, cs, pads) -> tuple[list[str], dict]:
    """(a fact per piece of a tee's lead rated under the current bench B1's model solves through it, {lead key: {pad,
    solved A, sized A}}) on the emitted board (round 3, 2026-10-18: the even split is only the planning assumption, and a
    lead whose copper is rated under what it carries is refused). A lead's pieces are those its role group names
    (`layout_job.roles_doc`); each full-width segment is judged by `stackup.current_width_mm` at the lead's temperature
    rise over the plane the design assumed for its layer, each via by `stackup.via_amps`; a pad neck is the neck
    rule's (decision 1)."""
    from .constraints import _reference_for
    from .gen import decompile
    from .stackup import current_width_mm, via_amps

    fails: list[str] = []
    rows: dict = {}
    if cs is None:
        return fails, rows
    stack = cs.stackup
    back = None
    for c in cs.constraints:
        tees = cs.tees(c.net) if hasattr(cs, "tees") else {}
        if not tees:
            continue
        for ps in c.paths:
            if ps.amps is None or ps.draws or not any(st in tees for st in ps.stations):
                continue
            try:
                got, why = station_flows(text, pads, ps, stack)
            except RuntimeError as exc:
                got, why = {}, str(exc)
            if not got:
                for st in (s_ for s_ in ps.stations if s_ in tees):
                    for ld in tees[st]:
                        rows[ld.key] = {"pad": ld.a[0], "solved_a": None, "sized_a": ld.current.amps if ld.current else None, "why": why}
                continue
            if back is None:
                back = {(x.uuid or x.id): x for x in decompile(text).copper}
            owner = {i["uuid"]: i["owner"] for i in doc.items} if doc is not None else {}
            for st in (s_ for s_ in ps.stations if s_ in tees):
                for ld in tees[st]:
                    if ld.current is None:
                        continue
                    pid = ld.a[0]
                    solved = got["pads"].get(pid, 0.0)
                    rows[ld.key] = {"pad": pid, "solved_a": round(solved, 4), "sized_a": ld.current.amps, "share": ld.share}
                    dt = ld.current.temp_rise_c
                    for uid, i in sorted(got["flows"].items()):
                        if owner.get(uid) != ld.key or uid not in back:
                            continue
                        x = back[uid]
                        if x.kind == "seg":
                            if (x.width or 0.0) + 1e-9 < ld.width_on(x.layer):
                                continue  # a pad neck: the neck rule's (decision 1)
                            ref = _reference_for(stack, x.layer, cs.planes)
                            need = current_width_mm(i, dt, stack, ref[0] if ref else None, x.layer).value if i > 1e-9 else 0.0
                            if (x.width or 0.0) + 1e-6 < need:
                                fails.append(
                                    f"{ps.net}: {pid}'s lead {ld.key} carries {solved:.4f} A (bench B1's model; sized for {ld.current.amps:g} A, {ld.share}): "
                                    f"its {x.width:g} mm on {x.layer} from ({x.a[0]:g},{x.a[1]:g}) to ({x.b[0]:g},{x.b[1]:g}) carries {i:.4f} A, where "
                                    f"current_width_mm gives {need:.4f} mm at {dt:g} C ({ref[2] if ref else 'no plane'})"
                                )
                        elif x.kind == "via":
                            rating = via_amps(x.drill or 0.0, stack.via_plating_mm, dt)
                            if i > rating + 1e-9:
                                fails.append(
                                    f"{ps.net}: {pid}'s lead {ld.key} carries {solved:.4f} A (bench B1's model; sized for {ld.current.amps:g} A, {ld.share}): "
                                    f"its via at ({x.at[0]:g},{x.at[1]:g}), drill {x.drill:g} mm, carries {i:.4f} A, where via_amps rates one barrel {rating:g} A at {dt:g} C"
                                )
    return fails, rows

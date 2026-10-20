"""The router's speed-ups change no answer (2026-10-16, the waist board's profile: `via_legal` 41 % of the
CPU, the per-goal heuristic 22 %, the legality caches thrown away every link).

Each shortcut is pinned against the computation it replaces, on the same inputs:

- `route_geom.far_apart` (a box bound) never changes a `clears` verdict, on shapes either side of the line;
- `Slack.ok` is `Slack.at(...) >= half`, point for point, on a routed board;
- `route_scene.clashes` with its box reject reports exactly what it reports without it;
- `Scene.query`'s kept answers see copper added after them;
- `route_cost.Verdicts`, the verdicts kept across links, are dropped where new foreign copper (or a
  hole of the net's own) could change them, are kept where the net's own copper cannot, and replay
  what blocked a via into the next router's `last_hits`;
- buck routes to the same pieces and the same failures with the kept verdicts and without.
"""

from __future__ import annotations

import random
from pathlib import Path

import pytest

from pcbc import route_cost, route_scene
from pcbc.language import load_board
from pcbc.place_native import place
from pcbc.route_cost import Router, Slack, net_cost
from pcbc.route_emit import seg_piece, via_piece
from pcbc.route_geom import EPS_MM, Shape, circle_shape, clears, far_apart, hull, hull_dist2, pts_box, qp, rect_shape, track_shape
from pcbc.route_native import route_stage

ROOT = Path(__file__).resolve().parent.parent
BUCK = ROOT / "tests" / "fixtures" / "declared" / "buck" / "buck.py"


@pytest.fixture(scope="module")
def buck_routed(tmp_path_factory):
    design = load_board(BUCK)
    pl = place(design, name="buck", base=tmp_path_factory.mktemp("buck"))
    out = route_stage(design, pl.job, pl, name="buck")
    return design, pl, out


def _pieces(out):
    return [(p.kind, p.net, p.reason, p.layer, p.a, p.b, p.w, p.drill, p.owner, p.link) for p in out.pieces]


def _fails(out):
    return [(f.net, f.a, f.b, f.why, tuple(f.blockers)) for f in out.failed]


# --- the box bound ------------------------------------------------------------------------------------


def _random_shape(rng: random.Random, cx: float, cy: float) -> Shape:
    kind = rng.randrange(4)
    if kind == 0:
        return circle_shape(cx, cy, rng.uniform(0.2, 1.2))
    if kind == 1:
        a = (cx, cy)
        b = (cx + rng.uniform(-2, 2), cy + rng.uniform(-2, 2))
        return track_shape(qp(a), qp(b), rng.uniform(0.1, 0.6))
    if kind == 2:
        return rect_shape(cx, cy, rng.uniform(0.2, 2.0), rng.uniform(0.2, 2.0), rng.choice((0.0, 30.0, 45.0, 90.0)))
    pts = [qp((cx + rng.uniform(-1, 1), cy + rng.uniform(-1, 1))) for _ in range(6)]
    return Shape(hull(pts), rng.uniform(0.0, 0.3))


def test_the_box_bound_never_changes_a_clears_verdict():
    """`clears` answers from two boxes only when they are `need` + radii + `EPS_MM` + 1 nm apart. Measured on
    20 000 random pairs placed so that about half sit within 0.05 mm of the line: every verdict is the one the
    exact hull distance gives, and the bound decides a share of them (it must decide some, or it is dead code)."""
    rng = random.Random(20261016)
    decided = 0
    for _ in range(20000):
        a = _random_shape(rng, 10.0, 10.0)
        b = _random_shape(rng, 10.0 + rng.uniform(-4, 4), 10.0 + rng.uniform(-4, 4))
        need = rng.choice((0.1, 0.15, 0.2, 0.254, 0.5))
        lo, hi = sorted((a.r, b.r))
        want = need + lo + hi + EPS_MM
        exact = hull_dist2(a.pts, b.pts) >= want * want
        assert clears(a, b, need) == exact, (a, b, need)
        if far_apart(pts_box(a), pts_box(b), want):
            assert exact, (a, b, need)
            decided += 1
    assert 2000 < decided < 19000, decided


def test_the_box_bound_holds_at_the_line():
    """Two points exactly `want` apart, on an axis and on a diagonal: the box bound must not claim them
    (it needs `want` + 1 nm), whatever the exact path then says."""
    for (dx, dy) in ((1.0, 0.0), (0.6, 0.8)):
        want = 1.0
        a = (0.0, 0.0, 0.0, 0.0)
        b = (dx, dy, dx, dy)
        assert not far_apart(a, b, want)
        assert far_apart(a, (dx * 1.000001, dy * 1.000001, dx * 1.000001, dy * 1.000001), want)


# --- the slack test -------------------------------------------------------------------------------------


def test_slack_ok_is_at_against_half_on_every_sampled_cell(buck_routed):
    """`Slack.ok(x, y, half)` is `Slack.at(x, y) >= half` on buck's routed scene: every third lattice point of
    each layer, three track half-widths, every net's slack that has copper on the board."""
    design, pl, out = buck_routed
    sc = out.scene
    r = Router(sc, net_cost(sc.cs, "GND"), sc.layers)
    lat = r.lat
    differ = []
    checked = 0
    for net in ("GND", "SW", "5V"):
        for L in sc.layers:
            sl = Slack(sc, net, L)
            for ix in range(0, lat.nx, 3):
                for iy in range(0, lat.ny, 3):
                    x, y = lat.pt(ix, iy)
                    at = sl.at(x, y)
                    for half in (0.1, 0.127, 0.25):
                        checked += 1
                        if sl.ok(x, y, half) != (at >= half):
                            differ.append((net, L, x, y, half, at))
    assert not differ, differ[:5]
    assert checked > 20000, checked


# --- the clash reject -----------------------------------------------------------------------------------


def test_clashes_report_the_same_with_and_without_the_box_reject(buck_routed, monkeypatch):
    """`route_scene.clashes` skips an item whose box is farther than the largest of its rules. On buck's
    routed scene, 3 000 random tracks and vias of random nets: the clash list (item, rule, numbers) is the
    one the unfiltered loop reports, and some of them clash (the comparison is not of empty lists)."""
    design, pl, out = buck_routed
    sc = out.scene
    rng = random.Random(7)
    x0, y0, x1, y1 = sc.outline
    nets = sorted({it.net for it in sc.items if it.net})
    cases = []
    for _ in range(3000):
        net = rng.choice(nets)
        a = qp((rng.uniform(x0, x1), rng.uniform(y0, y1)))
        if rng.random() < 0.5:
            b = qp((a[0] + rng.uniform(-3, 3), a[1] + rng.uniform(-3, 3)))
            if b == a:
                continue
            cases.append((net, [seg_piece(net, "t", rng.choice(sc.layers), a, b, rng.choice((0.15, 0.25, 0.5)))]))
        else:
            cases.append((net, [via_piece(net, "t", a, 0.6, 0.3)]))
    fast = [route_scene.clashes(sc, ps, net) for net, ps in cases]
    monkeypatch.setattr(route_scene, "far_apart", lambda *a, **k: False)
    slow = [route_scene.clashes(sc, ps, net) for net, ps in cases]
    assert fast == slow
    assert sum(1 for c in slow if c) > 300, sum(1 for c in slow if c)


# --- the query cache ------------------------------------------------------------------------------------


def test_a_kept_query_answer_sees_copper_added_after_it(buck_routed):
    design, pl, out = buck_routed
    sc = out.scene.fork()
    x0, y0, x1, y1 = sc.outline
    at = qp(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
    box = (at[0], at[1], at[0], at[1])
    before = sc.query("F.Cu", box, 0.5)
    assert sc.query("F.Cu", box, 0.5) is before  # kept
    (new,) = sc.add([sc.item_of(seg_piece("GND", "t", "F.Cu", at, qp((at[0] + 0.5, at[1])), 0.2))])
    after = sc.query("F.Cu", box, 0.5)
    assert new.id in after and new.id not in before


# --- verdicts kept across links -------------------------------------------------------------------------


def _free_spot(r: Router, L: str):
    """A lattice cell of `r` that is free on `L` and where a via is legal, near the board's middle."""
    lat = r.lat
    cx, cy = lat.nx // 2, lat.ny // 2
    for d in range(0, max(lat.nx, lat.ny)):
        for ix in range(cx - d, cx + d + 1):
            for iy in (cy - d, cy + d):
                if 0 <= ix < lat.nx and 0 <= iy < lat.ny and r.cell_free(L, ix, iy) and r.via_legal(lat.pt(ix, iy)):
                    return ix, iy
    raise AssertionError("no free spot")


@pytest.mark.parametrize("filled", [False, True], ids=["few-buckets", "board-wide"])
def test_kept_verdicts_are_dropped_under_foreign_copper_and_kept_under_the_nets_own(buck_routed, monkeypatch, filled):
    """A router of `5V` judges a cell free and a via legal; a later router of `5V` asks again. After `5V`'s own
    track is laid over the spot the verdicts are still the kept ones (no new judgement: its own copper is
    not its obstacle); after `5V`'s own via is set beside it the via verdict is judged again (a hole is,
    rule 3); after a `GND` track is laid over the spot both are judged again and both are now refused, as
    a router that keeps nothing says. `board-wide`: the tables first hold verdicts over the whole board, so
    the drop walks the buckets around the new copper rather than the table's keys (`Verdicts.added`)."""
    design, pl, out = buck_routed
    sc = out.scene.fork()
    nc = net_cost(sc.cs, "5V")
    L = "F.Cu"
    r1 = Router(sc, nc, sc.layers)
    ix, iy = _free_spot(r1, L)
    p = r1.lat.pt(ix, iy)
    if filled:
        for jx in range(0, r1.lat.nx, 4):
            for jy in range(0, r1.lat.ny, 4):
                for LL in sc.layers:
                    r1.cell_free(LL, jx, jy)
                r1.via_legal(r1.lat.pt(jx, jy))
        assert len(sc.verdicts.tables[("cell", L, nc.width_on(L))][1]) > 60
    calls = {"ok": 0, "via": 0}
    ok, vl = Slack.ok, Router._via_legal

    def count_ok(self, *a):
        calls["ok"] += 1
        return ok(self, *a)

    def count_via(self, *a):
        calls["via"] += 1
        return vl(self, *a)

    monkeypatch.setattr(Slack, "ok", count_ok)
    monkeypatch.setattr(Router, "_via_legal", count_via)

    sc.add([sc.item_of(seg_piece("5V", "t", L, qp((p[0] - 1.0, p[1])), qp((p[0] + 1.0, p[1])), 0.25))])
    r2 = Router(sc, nc, sc.layers)
    assert r2.cell_free(L, ix, iy) and r2.via_legal(p)
    assert calls == {"ok": 0, "via": 0}, calls

    sc.add([sc.item_of(via_piece("5V", "t", qp((p[0] + 0.5, p[1])), 0.6, 0.3))])
    r3 = Router(sc, nc, sc.layers)
    assert r3.cell_free(L, ix, iy)
    assert calls["ok"] == 0, calls
    assert r3.via_legal(p) is False and calls["via"] == 1, calls  # 0.5 mm from a 0.3 mm hole: hole_to_hole

    sc.add([sc.item_of(seg_piece("GND", "t", L, qp((p[0], p[1] - 1.0)), qp((p[0], p[1] + 1.0)), 0.25))])
    r4 = Router(sc, nc, sc.layers)
    q = qp((p[0], p[1]))
    got = (r4.cell_free(L, ix, iy), r4.via_legal(r4.lat.pt(ix, iy)))
    monkeypatch.setattr(route_cost, "SHARE_VERDICTS", False)
    fresh = Router(sc, nc, sc.layers)
    assert got == (fresh.cell_free(L, ix, iy), fresh.via_legal(q)) == (False, False)


def test_a_kept_via_verdict_still_names_what_blocked_it(buck_routed):
    """`last_hits` names a failed link's blockers. A via verdict taken from the kept table counts its blocker in
    the asking router exactly as judging it there would have."""
    design, pl, out = buck_routed
    sc = out.scene.fork()
    nc = net_cost(sc.cs, "5V")
    r1 = Router(sc, nc, sc.layers)
    gnd = next(it for it in sc.items if it.kind == "pad" and it.net == "GND")
    at = gnd.at()
    assert r1.via_legal(at) is False and r1.last_hits, r1.last_hits
    r2 = Router(sc, nc, sc.layers)
    assert (at in r2.via_ok) is False
    assert r2.via_legal(at) is False
    assert r2.last_hits == r1.last_hits


def test_buck_routes_the_same_with_and_without_kept_verdicts(buck_routed, monkeypatch, tmp_path):
    """The whole stage, twice: verdicts kept across links and judged afresh per link give the same pieces in the
    same order and the same failures with the same blockers."""
    design, pl, out = buck_routed
    monkeypatch.setattr(route_cost, "SHARE_VERDICTS", False)
    d2 = load_board(BUCK)
    pl2 = place(d2, name="buck", base=tmp_path)
    plain = route_stage(d2, pl2.job, pl2, name="buck")
    assert _pieces(out) == _pieces(plain)
    assert _fails(out) == _fails(plain)
    assert out.links == plain.links


def _finished_digest(out) -> str:
    import hashlib
    import json

    rows = [list(map(str, r)) for r in _pieces(out) if r[1] not in set(out.unrouted)]
    return hashlib.sha256(json.dumps(rows).encode()).hexdigest()


BUCK_FINISHED = "4b45954e7e62bfa622beb3ffdb90c352ea103d2a8ab9b71bce2656e5188f7157"
"""sha256 of buck's in-memory route, every piece of every finished net in order (`_finished_digest`), measured
on dev 7a71641 before any speed-up (layout.gen.py there b6e08c08...) and unchanged by them. A change to the
search's arithmetic (its heuristic, its turn costs) moves it. Re-measured 2026-10-17 for the grid rules
(direction.md §5d: octile tidy, axis stubs into pads, the 0.05 mm placement grid); dev's was b3ff7979...bd8. Re-measured
2026-10-18 for r3-grid (every origin on the grid, the sub-grid jog); r2's was 238ae220...5319."""


def test_buck_finished_copper_is_the_copper_dev_routed(buck_routed):
    design, pl, out = buck_routed
    assert _finished_digest(out) == BUCK_FINISHED


BUCK_SEARCHES = "205d2dfee04f3b6264c03e0ce5a72bb9de5dc878bf2f41d5f02f603927749445"
"""sha256 of every A* search buck's route makes — the net, the router's expansion count after it, and the raw
runs it returns before the pull — measured on dev 7a71641 before any speed-up and unchanged by them. The pull
smooths most arithmetic slips away (a diagonal priced as a straight step leaves the finished copper as it
was); the raw search and its expansion count do not. Re-measured 2026-10-17 for the grid rules: 9 searches, not
11 (dev's digest was 3df70e4e...a23b). Re-measured 2026-10-18 for r3-grid: 12 searches (r2's 9, f5499564...0535)."""


def test_buck_searches_expand_and_return_what_dev_did(monkeypatch, tmp_path):
    import hashlib
    import json

    got = []
    plain = Router.astar

    def astar(self, *a, **k):
        r = plain(self, *a, **k)
        got.append([self.nc.net, self.expanded, None if r is None else [[L, [list(p) for p in pts]] for L, pts in r]])
        return r

    monkeypatch.setattr(Router, "astar", astar)
    d = load_board(BUCK)
    pl = place(d, name="buck", base=tmp_path)
    # One routing in the plain order (round 4: `route_stage` routes an open board again with its open nets first; buck
    # leaves VIN open, and its three promotion rounds search 33 more times).
    from pcbc.route_native import _route_stage_once

    _route_stage_once(d, pl.job, pl, name="buck")
    assert len(got) == 12
    assert hashlib.sha256(json.dumps(got).encode()).hexdigest() == BUCK_SEARCHES

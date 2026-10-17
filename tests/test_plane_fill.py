"""An owned plane joins only the copper its fill reaches (`route_scene.plane_fill`, 2026-10-17).

`owned_planes` used to join every item of a net with copper on its plane layer, whatever the pour's
outline: a GND pour over the west half of `tests/fixtures/plane_th`'s In1.Cu put J2.2 (at x 39.6..41.3,
the pour stops at 25) in the plane's group, the router laid no link to it, and KiCad found GND open, which
the build then blamed on the author's Pour line. A rule area across a board-wide plane did the same. Both
built clean before 9fcc550, so it was a regression (the second refutation round, `refute2-router`).

Now the plane's fill is modelled as KiCad pours it — the pour's outline and the board edge, rule areas that
forbid pours, antipads round every foreign item, necks under `min_thickness` deleted — and an item joins
the island that touches it. The fixtures: the full plane (one island, every header ground on it), the
partial pour (J2.2 on no island, so the router links it) and the keepout split (two islands, J1.2 + J3.2
and C1's tap + J2.2, one link between them). KiCad's own fill and connectivity are the judge.
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path

import pytest

from pcbc.language import load_board
from pcbc.place_native import place
from pcbc.route_geom import via_shape
from pcbc.route_native import _net_groups, open_links, route_stage
from pcbc.route_scene import Item, PourCut, ZoneRule, components, owned_planes, plane_fill

ROOT = Path(__file__).resolve().parent.parent
FIX = ROOT / "tests" / "fixtures" / "plane_th"
PLANE = 'Board(layers=4, stackup="jlcpcb_4l_1oz", planes=[("GND", "In1.Cu")])'
NO_PLANE = 'Board(layers=4, stackup="jlcpcb_4l_1oz")'
WEST_POUR = 'Pour("GND", layer="In1.Cu", points=[(0.5, 0.5), (25.0, 0.5), (25.0, 35.5), (0.5, 35.5)], connect="solid", clearance=0.2, min_thickness=0.2)\n'
SPLIT = 'Pour(None, layer="In1.Cu", points=[(24.0, -1.0), (26.0, -1.0), (26.0, 37.0), (24.0, 37.0)], keepout={"tracks": "not_allowed", "vias": "not_allowed", "pads": "allowed", "copperpour": "not_allowed", "footprints": "allowed"})\n'
KICAD = shutil.which("kicad-cli") is not None or bool(os.environ.get("PCBC_REQUIRE_KICAD")) or Path("/Applications/KiCad/KiCad.app").exists()


def _variant(tmp: Path, mode: str) -> Path:
    dst = tmp / "plane_th"
    shutil.copytree(FIX, dst, ignore=shutil.ignore_patterns("layout"))
    b, core = dst / "plane_th.py", dst / "layout.core.py"
    if mode == "partial":
        b.write_text(b.read_text().replace(PLANE, NO_PLANE))
        core.write_text(core.read_text() + WEST_POUR)
    elif mode == "keepout":
        core.write_text(core.read_text() + SPLIT)
    return b


def _route(board: Path):
    from pcbc.layout_emit import stamp
    from pcbc.layout_job import load_core

    design = load_board(board)
    pl = place(design, name=board.stem, base=board.parent / "layout")
    assert not pl.error, pl.error
    raw, _gr = load_core(design, board, pl, name=board.stem)
    core_cu = stamp(design, raw, outline=pl.job.outline)
    return route_stage(design, pl.job, pl, name=board.stem, core_cu=core_cu)


def _pad(sc, owner: str) -> Item:
    return next(it for it in sc.items if it.kind == "pad" and it.owner == owner and "In1.Cu" in it.layers)


def _island(fill, sc, owner: str) -> frozenset:
    return fill.islands_of(_pad(sc, owner).copper)


def test_the_full_plane_is_one_island_on_every_ground_header_pad(tmp_path):
    out = _route(_variant(tmp_path, "full"))
    sc = out.scene
    fill = plane_fill(sc, "GND", "In1.Cu")
    assert fill is not None and fill.islands() == 1
    got = {o: _island(fill, sc, o) for o in ("J1.2", "J2.2", "J3.2")}
    assert len(set(got.values())) == 1 and all(got.values()), got
    assert not [p for p in out.pieces if p.net == "GND" and p.reason == "route"]


def test_a_partial_pour_joins_only_the_pads_it_reaches_and_the_router_links_the_rest(tmp_path):
    out = _route(_variant(tmp_path, "partial"))
    sc = out.scene
    assert owned_planes(sc, "GND") == frozenset({"In1.Cu"})
    fill = plane_fill(sc, "GND", "In1.Cu")
    assert _island(fill, sc, "J2.2") == frozenset(), "the west-half pour stops at x=25 and J2.2 is at x 39.6..41.3"
    assert _island(fill, sc, "J1.2") and _island(fill, sc, "J1.2") == _island(fill, sc, "J3.2")
    # the router laid GND copper to J2.2 (measured: 2 links, J2.2 and the tap's island), and its count of open links is 0
    from pcbc.route_geom import gap

    j2 = _pad(sc, "J2.2")
    to_j2 = [it for it in sc.items if it.net == "GND" and it.kind in ("track", "via") and it.reason == "route" and it.layers & j2.layers and gap(it.copper, j2.copper) <= 0.0]
    assert to_j2, "no routed GND copper reaches J2.2"
    assert out.links["GND"] == [2, 2], out.links.get("GND")
    assert out.stats["open_links"].get("GND", 0) == 0
    assert "GND" not in out.unrouted


def test_a_rule_area_across_the_plane_makes_two_islands_and_one_link_joins_them(tmp_path):
    out = _route(_variant(tmp_path, "keepout"))
    sc = out.scene
    assert any(c.owner.startswith("layout.core.py") for c in sc.pour_cuts), sc.pour_cuts
    fill = plane_fill(sc, "GND", "In1.Cu")
    west, east = _island(fill, sc, "J1.2"), _island(fill, sc, "J2.2")
    assert west and east and west != east and west == _island(fill, sc, "J3.2")
    assert fill.islands() == 2
    assert out.links["GND"] == [1, 1], out.links.get("GND")
    assert out.stats["open_links"].get("GND", 0) == 0


def test_components_and_the_routers_groups_follow_the_islands(tmp_path):
    """On the pre-route state of the keepout split (the plane's rule added by hand), `components`, the
    router's `_net_groups` and `open_links` all see two GND groups, not one."""
    out = _route(_variant(tmp_path, "full"))
    sc = out.scene.fork()
    cut = PourCut(frozenset({"In1.Cu"}), ((24.0, -1.0), (26.0, -1.0), (26.0, 37.0), (24.0, 37.0)), 0.0, "test split")
    sc.pour_cuts = (cut,)
    # a GND via in each half: the plane welds each to its own island, and a via does not weld the halves
    sc.add([Item(0, "via", "GND", frozenset(sc.layers), via_shape(at, 0.6), via_shape(at, 0.3), None, f"GND via at {at}") for at in ((10.0, 18.0), (45.0, 18.0))])
    groups = components(sc, "GND")
    j = {o: next(i for i, g in enumerate(groups) if o in g) for o in ("J1.2", "J2.2", "J3.2")}
    assert j["J1.2"] == j["J3.2"] != j["J2.2"], groups
    pads, _vias = _net_groups(sc, "GND")
    by = {owner: g for (owner, _b), g in pads.items()}
    assert by["J1.2"] == by["J3.2"] != by["J2.2"], by
    assert open_links(sc)["GND"] >= 1


def test_a_neck_thinner_than_min_thickness_splits_the_fill(tmp_path):
    """A column of foreign vias across the board leaves one gap; KiCad deletes a neck under `min_thickness`, so
    the model must too. The zone's `min_thickness` is set to 0.5 mm (so the cell's own half-diagonal, 0.07 mm,
    cannot stand in for it) and the gap, antipad to antipad, just under it and then twice it: one island
    becomes two only in the first case."""
    out = _route(_variant(tmp_path, "full"))
    base = out.scene
    (z,) = [z for z in base.zone_rules if z.net == "GND" and z.layer == "In1.Cu"]
    clear = max(z.pad_clearance, base.table.between("GND", "A")[0])
    dia, x = 0.6, 25.0
    reach = dia / 2.0 + clear  # the antipad's radius

    def wall(gap: float) -> int:
        sc = base.fork()
        sc.zone_rules = tuple(replace_min(r, 0.5) for r in sc.zone_rules)
        # a column of vias at x=25 whose antipads overlap, with one opening at y=18 `gap` wide antipad to antipad
        step = 1.8 * reach
        ys, y = [], 18.0 - reach - gap / 2.0
        while y > base.outline[1] - reach:
            ys.append(y)
            y -= step
        y = 18.0 + reach + gap / 2.0
        while y < base.outline[3] + reach:
            ys.append(y)
            y += step
        sc.add([Item(0, "via", "A", frozenset(sc.layers), via_shape((x, v), dia), via_shape((x, v), 0.3), None, f"wall via {k}") for k, v in enumerate(ys)])
        return plane_fill(sc, "GND", "In1.Cu").islands()

    assert wall(0.45) == 2
    assert wall(1.0) == 1


def replace_min(r: ZoneRule, m: float) -> ZoneRule:
    from dataclasses import replace

    return replace(r, min_thickness=m) if r.net == "GND" else r


def test_a_core_pour_rule_area_reaches_the_fill_model_and_a_router_wall():
    from pcbc.model import Copper
    from pcbc.route_native import core_pour_cuts, zone_rules_of

    class _Sc:
        layers = ("F.Cu", "In1.Cu", "In2.Cu", "B.Cu")

    pts = ((24.0, -1.0), (26.0, -1.0), (26.0, 37.0), (24.0, 37.0))
    pour_only = Copper("pour", "", None, layer="In1.Cu", points=pts, keepout={"tracks": "allowed", "vias": "allowed", "pads": "allowed", "copperpour": "not_allowed", "footprints": "allowed"})
    tracks_only = Copper("pour", "", None, layer="In1.Cu", points=pts, keepout={"tracks": "not_allowed", "vias": "allowed", "pads": "allowed", "copperpour": "allowed", "footprints": "allowed"})
    (cut,) = core_pour_cuts([pour_only, tracks_only], _Sc())
    assert cut.layers == frozenset({"In1.Cu"}) and cut.pts == pts and cut.clearance == 0.0
    (rule,) = zone_rules_of([Copper("pour", "", "GND", layer="In1.Cu", points=pts, connect="solid", clearance=0.2, min_thickness=0.2, thermal_gap=0.3)])
    assert rule.points == pts and rule.thermal_gap == 0.3


# --- KiCad: its own fill and connectivity agree ---------------------------------------------------------


def _filled(text: str, net: str, layer: str):
    from pcbc.route_verify import zones

    return [p for z in zones(text) if z.net == net and z.layer == layer for p in z.polys]


def _kicad_islands(text: str, sc, owners) -> dict:
    """{owner: the KiCad filled polygons (islands) of GND on In1.Cu that hold copper of that pad}."""
    from pcbc.route_scene import _pt_shape_d
    from pcbc.route_verify import _in_poly

    polys = _filled(text, "GND", "In1.Cu")
    out = {}
    for o in owners:
        it = _pad(sc, o)
        x0, y0, x1, y1 = it.box()
        pts = [(x0 + i * 0.02, y0 + j * 0.02) for i in range(int((x1 - x0) / 0.02) + 1) for j in range(int((y1 - y0) / 0.02) + 1)]
        pts = [p for p in pts if _pt_shape_d(p[0], p[1], it.copper) < -0.01 and (it.hole is None or _pt_shape_d(p[0], p[1], it.hole) > 0.01)]
        out[o] = frozenset(k for k, poly in enumerate(polys) if any(_in_poly(poly, p) for p in pts))
    return out


@pytest.mark.skipif(not KICAD, reason="KiCad 10 is the arbiter")
@pytest.mark.parametrize("mode", ["full", "partial", "keepout"])
def test_kicad_fills_the_islands_the_model_predicts_and_finds_ground_connected(tmp_path, mode):
    from pcbc.build import build_job

    board = _variant(tmp_path, mode)
    result = build_job(board, upto="route", force=True)
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    # the keepout split is the author's own cut: D.5 names it (two islands), and that is the build's only error
    # KiCad's DRC counts are reported whichever way the route stage stops (refute2-router: the plane gate's
    # early return gave `drc: null`)
    assert result.get("drc") is not None and result["drc"]["unconnected"] == 0, result.get("drc")
    if mode == "keepout":
        assert "is 2 islands" in str(result.get("error")), result.get("error")
        assert "KiCad DRC on the emitted board" in result["error"], result["error"]
    else:
        assert result.get("error") is None, result.get("error")
    assert route["open_links"]["router"] == route["open_links"]["kicad"] == {}, route["open_links"]
    assert "GND" not in (route.get("unconnected_nets") or [])
    text = (board.parent / "layout" / "plane_th" / "routed" / "layout.kicad_pcb").read_text()
    out = _route(board)
    owners = ("J1.2", "J2.2", "J3.2")
    fill = plane_fill(out.scene, "GND", "In1.Cu")
    model = {o: _island(fill, out.scene, o) for o in owners}
    kicad = _kicad_islands(text, out.scene, owners)

    assert {o for o in owners if not model[o]} == {o for o in owners if not kicad[o]}, (model, kicad)
    for a in owners:
        for b in owners:
            if model[a] and model[b]:
                assert (model[a] == model[b]) == (kicad[a] == kicad[b]), (a, b, model, kicad)
    assert len(_filled(text, "GND", "In1.Cu")) == {"full": 1, "partial": 1, "keepout": 2}[mode]


def test_a_thermal_gap_reaches_a_pad_by_spokes_and_never_a_via(monkeypatch):
    """Under a thermal connection the fill stops `thermal_gap` short of a pad and spokes cross it, so a pad
    joins an island that comes within the gap; a via (and a track) is welded solid and joins only copper that
    touches it. A synthetic fill: one copper cell 0.3 mm from a pad and from a via of the same size."""
    import pcbc.route_scene as rs
    from pcbc.route_geom import circle_shape

    nx = ny = 40
    label = [-1] * (nx * ny)
    label[20 + 20 * nx] = 0  # the cell centred at (2.05, 2.05)
    fill = rs.PlaneFill(net="GND", layer="In1.Cu", cell=0.1, x0=0.0, y0=0.0, nx=nx, ny=ny, label=tuple(label), reach=0.5)
    pad = Item(0, "pad", "GND", frozenset({"In1.Cu"}), circle_shape(2.05, 1.45, 0.5), None, None, "P.1")
    via = Item(1, "via", "GND", frozenset({"In1.Cu"}), circle_shape(2.05, 1.45, 0.5), None, None, "a via")
    assert fill.islands_of(pad.copper) == frozenset({0})
    assert fill.islands_of(pad.copper, 0.0) == frozenset()
    # A cell in the corner of a round pad's box is not on the pad: 0.136 mm of air from its copper.
    corner = circle_shape(1.6, 1.6, 1.0)  # box 1.1..2.1; the copper cell's centre (2.05, 2.05) is inside the box grown by half a cell
    assert fill.islands_of(corner, 0.0) == frozenset()
    assert fill.islands_of(circle_shape(1.7, 1.7, 1.0), 0.0) == frozenset({0})  # its copper overlaps the cell
    monkeypatch.setattr(rs, "plane_fill", lambda scene, net, layer: fill)
    got = rs.plane_islands_of(None, "GND", [pad, via], ["In1.Cu"])
    assert got == [(0, ("In1.Cu", 0))], got

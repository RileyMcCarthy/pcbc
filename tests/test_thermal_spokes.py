"""A thermal pad joins its pour only by the spokes KiCad 10 fills (`route_scene.pad_spokes`, 2026-10-20).

The plane-join model counted a pad under a thermal connection joined when the fill came within the thermal gap
of it in any direction. KiCad does not join by distance: it knocks the pad out by the gap and lays four spokes,
45 degrees off the axes on a round pad, each kept only where its tip lands in the fill. The fourth refutation
round's fixture (r4 journal, refute:router) was `tests/fixtures/plane_th` with its plane replaced by a thermal GND
pour on In1.Cu whose only reach east is a 1 mm strip ending at J2.2: the router reported GND routed, KiCad found
J2.2 open (its 45-degree spokes miss a 1 mm strip), and the build blamed the Pour line. It predates r4 (dev
3d14217 fails the same way).

The variants here change only that strip (`y0..y1`, ending at `x`) round J2.2, a 1.7 mm round pad at
(40.45, 7.4) with a 0.5 mm gap and 0.5 mm spokes, so its spoke tips are 1.455 mm out on the diagonals. KiCad's
verdict on each, measured on the emitted board with pcbnew 10.0.6 and `kicad-cli pcb drc --refill-zones`
(verify/r5-router/probe-spokes-1.txt):

- `strip` (6.9..7.9 to 40, the refuter's) and `through` (6.9..7.9 to 45): no spoke lands, J2.2 unconnected;
- `edge` (6.45..7.9 to 40): the north-west tip is 0.079 mm outside the strip's edge, so no spoke lands and J2.2 is
  unconnected, though the strip's copper comes within 0.1 mm of the tip;
- `one` (6.0..7.9 to 40): one spoke, connected but `starved_thermal` (min spoke count 2, actual 1);
- `isolated` (6.0..7.9 to 45): one spoke on the pour and one on the strip's far end, which the relief cuts off
  and only J2.2 reaches: `starved_thermal`, "1 spokes connected to isolated island";
- `four` (6.0..8.8 to 45): four spokes, two on the pour, clean.

The model is sound, not exact, on the safe side: with the strip's edge at 6.30 KiCad lands the north-west spoke
(its tip 0.071 mm inside the edge: `starved_thermal`, actual 1) where `pad_spokes` asks for half `min_thickness`
of fill round the tip and lands none. Both leave J2.2 to the router.
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path

import pytest

from pcbc.route_geom import Shape, hull
from pcbc.route_scene import Item, plane_fill, plane_islands_of, pad_spokes

from test_plane_fill import _route

ROOT = Path(__file__).resolve().parent.parent
FIX = ROOT / "tests" / "fixtures" / "plane_th"
PLANE = 'Board(layers=4, stackup="jlcpcb_4l_1oz", planes=[("GND", "In1.Cu")])'
NO_PLANE = 'Board(layers=4, stackup="jlcpcb_4l_1oz")'
KICAD = shutil.which("kicad-cli") is not None or bool(os.environ.get("PCBC_REQUIRE_KICAD")) or Path("/Applications/KiCad/KiCad.app").exists()

STRIPS = {
    "strip": (6.9, 7.9, 40.0),
    "through": (6.9, 7.9, 45.0),
    "edge": (6.45, 7.9, 40.0),
    "one": (6.0, 7.9, 40.0),
    "isolated": (6.0, 7.9, 45.0),
    "four": (6.0, 8.8, 45.0),
}
# (spokes that land, spokes that count toward MIN_SPOKES, does the pour join J2.2)
LANDS = {"edge": (0, 0, False), "strip": (0, 0, False), "through": (0, 0, False), "one": (1, 1, False), "isolated": (2, 1, False), "four": (4, 2, True)}


def _variant(tmp: Path, name: str) -> Path:
    y0, y1, x = STRIPS[name]
    dst = tmp / "plane_th"
    shutil.copytree(FIX, dst, ignore=shutil.ignore_patterns("layout"))
    b, core = dst / "plane_th.py", dst / "layout.core.py"
    b.write_text(b.read_text().replace(PLANE, NO_PLANE))
    pts = [(0.5, 0.5), (25.0, 0.5), (25.0, y0), (x, y0), (x, y1), (25.0, y1), (25.0, 35.5), (0.5, 35.5)]
    core.write_text(core.read_text() + f'Pour("GND", layer="In1.Cu", points={pts!r}, connect="thermal", clearance=0.2, min_thickness=0.2)\n')
    return b


def _j2(sc) -> int:
    return next(i for i, it in enumerate(sc.items) if it.kind == "pad" and it.owner == "J2.2" and "In1.Cu" in it.layers)


def _gnd(sc):
    return [it for it in sc.items if it.net == "GND" and it.kind in ("pad", "track", "via")]


def _joined(sc, owner: str) -> bool:
    mine = _gnd(sc)
    return any(mine[i].owner == owner and mine[i].kind == "pad" for i, _isl in plane_islands_of(sc, "GND", mine, ["In1.Cu"]))


def _spokes(sc):
    rules = [z for z in sc.zone_rules if z.net == "GND" and z.layer == "In1.Cu"]
    return pad_spokes(sc, plane_fill(sc, "GND", "In1.Cu"), sc.items[_j2(sc)], rules)


@pytest.mark.parametrize("name", sorted(STRIPS))
def test_a_thermal_pad_joins_only_by_the_spokes_kicad_lands(tmp_path, name):
    out = _route(_variant(tmp_path, name))
    sc = out.scene
    j2 = sc.items[_j2(sc)]
    assert j2.relief is not None and j2.relief.circular and j2.relief.angle == 45.0
    sp = _spokes(sc)
    landed, counted, joined = LANDS[name]
    assert len(sp) == 4 and sum(1 for s in sp if s) == landed, sp
    assert _joined(sc, "J2.2") is joined
    # the west pads sit in the pour's body, 1.7 mm round with every spoke on copper
    assert _joined(sc, "J1.2") and _joined(sc, "J3.2")
    # where the pour does not join J2.2 the router lays it a link, and its count of open links is 0
    assert out.links["GND"] == ([1, 1] if joined else [2, 2]), out.links.get("GND")
    assert out.stats["open_links"].get("GND", 0) == 0
    if name == "isolated":
        fill = plane_fill(sc, "GND", "In1.Cu")
        assert fill.islands() == 2, "the relief ring cuts the strip's far end off the pour"


def test_a_foreign_track_across_a_spoke_trims_it_and_starves_the_pad(tmp_path):
    """`four`, with a 0.05 mm track of net B across J2.2's north-west spoke 1.1 mm from the pad's centre (0.24 mm
    off the pad's copper, 0.34 mm short of the spoke's tip): KiCad trims the spoke by the track's clearance and the
    pad is left one spoke on the pour, `starved_thermal` (pcbnew 10.0.6 on the emitted `four` board with that track
    added, verify/r5-router/probe-spokes-1.txt: "2 spokes connected to isolated island"). The tip still lands; the
    spoke's body is what the track cuts."""
    out = _route(_variant(tmp_path, "four"))
    sc = out.scene.fork()
    a, b = (39.778, 6.516), (39.566, 6.728)
    sc.add([Item(0, "track", "B", frozenset({"In1.Cu"}), Shape(hull((a, b)), 0.025), None, None, "a track across the spoke")])
    sp = _spokes(sc)
    assert sum(1 for s in sp if s) == 3, sp
    assert not _joined(sc, "J2.2")


def test_a_via_in_a_thermal_pour_is_welded_solid(tmp_path):
    """KiCad 10 gives a via in a thermal pour no relief (pcbnew 10.0.6: a GND via added to the `strip` board, the
    refilled fill holds every point 0.31..0.9 mm from its centre), so a via joins any island its copper touches,
    and two vias are the other members a spoke's island needs."""
    from pcbc.route_geom import via_shape

    out = _route(_variant(tmp_path, "strip"))
    sc = out.scene.fork()
    sc.add([Item(0, "via", "GND", frozenset(sc.layers), via_shape((10.0, 18.0), 0.6), via_shape((10.0, 18.0), 0.3), None, "a GND via in the pour")])
    mine = _gnd(sc)
    got = {mine[i].owner for i, _isl in plane_islands_of(sc, "GND", mine, ["In1.Cu"])}
    assert "a GND via in the pour" in got


# --- KiCad: its own fill and DRC agree ------------------------------------------------------------------


@pytest.mark.skipif(not KICAD, reason="KiCad 10 is the arbiter")
@pytest.mark.parametrize("name", ["strip", "one", "four"])
def test_kicad_connects_every_thermal_pad_the_router_left_to_the_pour(tmp_path, name):
    from pcbc.build import build_job

    board = _variant(tmp_path, name)
    result = build_job(board, upto="route", force=True)
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert result.get("drc") is not None and result["drc"]["unconnected"] == 0, result.get("drc")
    assert route["open_links"]["router"] == route["open_links"]["kicad"] == {}, route["open_links"]
    starved = result["drc"]["errors"].get("starved_thermal", 0)
    # one spoke is KiCad's own error whoever joins the pad; the router's link keeps it connected
    assert starved == (1 if name == "one" else 0), result["drc"]
    if name == "strip":
        assert result.get("error") is None, result.get("error")
    if name == "one":
        assert "starved_thermal" in result["error"] and "PTH pad 2 [GND] of J2" in result["error"], result["error"]


def test_a_spoke_tip_inside_another_pads_relief_does_not_land(tmp_path):
    """`four`, with a 0.6 mm round GND through-hole pad 0.75 mm west of J2.2's north-west spoke tip: the tip lies in
    that pad's relief ring (0.3 + 0.5 mm), which the fill keeps clear, and none of that pad's 45-degree spokes runs
    through it. KiCad (pcbnew 10.0.6, the pad added to the emitted `four` board as TP9, verify/r5-router/
    probe-spokes-1.txt) fails J2.2 `starved_thermal` with "2 spokes connected to isolated island": the north-west
    spoke no longer counts."""
    from pcbc.pads import Relief
    from pcbc.route_geom import circle_shape

    out = _route(_variant(tmp_path, "four"))
    sc = out.scene.fork()
    at = (38.671, 6.371)
    sc.add([Item(0, "pad", "GND", frozenset(sc.layers), circle_shape(at[0], at[1], 0.6), circle_shape(at[0], at[1], 0.3), None, "TP9.1", relief=Relief(at, 0.3, 0.3, 0.0, True, 45.0, True))])
    sp = _spokes(sc)
    assert sum(1 for s in sp if s) == 3, sp
    assert not _joined(sc, "J2.2")


R5B = {
    # a 0.6 mm thermal tongue from the north reaching J2.2's centre: no 45-degree spoke tip lands on 0.6 mm of copper
    "tongue": [(0.5, 0.5), (40.75, 0.5), (40.75, 7.4), (40.15, 7.4), (40.15, 2.0), (25.0, 2.0), (25.0, 35.5), (0.5, 35.5)],
    # a 0.6 mm strip from the west ending 0.3 mm short of J2.2's copper, inside its 0.5 mm thermal gap
    "gap": [(0.5, 0.5), (25.0, 0.5), (25.0, 7.1), (39.3, 7.1), (39.3, 7.7), (25.0, 7.7), (25.0, 35.5), (0.5, 35.5)],
}


@pytest.mark.skipif(not KICAD, reason="KiCad 10 is the arbiter")
@pytest.mark.parametrize("name", sorted(R5B))
def test_the_r5b_tongue_and_strip_in_the_gap_leave_j2_to_the_router_as_kicad_does(tmp_path, name):
    """r5b refute (dev-next 8a6d1cc, without this model): on these two pours the router counted J2.2 joined (the fill
    within the thermal gap, or over the pad) and KiCad left it unconnected, so the build stopped with router {} against
    KiCad {'GND': 1} and blamed the Pour line. KiCad lands none of J2.2's spokes on either; the router now lays J2.2 its
    own link and KiCad agrees: no unconnected item, router and KiCad open links both {}."""
    from pcbc.build import build_job

    dst = tmp_path / "plane_th"
    shutil.copytree(FIX, dst, ignore=shutil.ignore_patterns("layout"))
    b, core = dst / "plane_th.py", dst / "layout.core.py"
    b.write_text(b.read_text().replace(PLANE, NO_PLANE))
    core.write_text(core.read_text() + f'Pour("GND", layer="In1.Cu", points={R5B[name]!r}, connect="thermal", clearance=0.2, min_thickness=0.2)\n')
    result = build_job(b, upto="route", force=True)
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert result.get("error") is None, result.get("error")
    assert result["drc"]["unconnected"] == 0 and route["open_links"]["router"] == route["open_links"]["kicad"] == {}, (result["drc"], route["open_links"])
    assert route["links"]["GND"] == [2, 2], route["links"]

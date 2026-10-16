"""Through-hole pads of a net that owns a plane layer are joined by the plane (2026-10-16).

The waist board laid about 26 DGND tracks between through-hole pads that the In2.Cu DGND plane already
joins (an 84.8 mm run on B.Cu among them), and DGND then blocked 9 of its 26 failed links. The fixture
(`tests/fixtures/plane_th`) is four layers with GND poured on In1.Cu alone: three JST XH headers with pin 2
on GND, far apart, and a 0603 capacitor whose GND pad the tap pattern welds to the plane.

- In memory: GND is one component before the router runs (`route_scene.components`, the router's own
  grouping `route_native._net_groups` too), so the router lays no GND copper at all.
- The same board on two layers (GND poured on B.Cu, a layer signals share): the pour does not own its
  layer and the router still links the header grounds — the rule is about an owned plane, not any pour.
- Built and judged by KiCad: GND has no unconnected item, the router's count of open links is KiCad's, and
  KiCad's own fill of In1.Cu touches every GND header pad (measured on the filled polygons, not assumed).
"""

from __future__ import annotations

import math
import os
import re
import shutil
from pathlib import Path

import pytest

from pcbc.language import load_board
from pcbc.place_native import place
from pcbc.route_native import _net_groups, route_stage
from pcbc.route_scene import components, owned_planes

ROOT = Path(__file__).resolve().parent.parent
FIX = ROOT / "tests" / "fixtures" / "plane_th"
GND_TH = ("J1.2", "J2.2", "J3.2")


def _copy(tmp: Path, edit=None) -> Path:
    dst = tmp / "plane_th"
    shutil.copytree(FIX, dst)
    if edit is not None:
        b = dst / "plane_th.py"
        b.write_text(edit(b.read_text()))
    return dst / "plane_th.py"


def _route(board: Path, core: bool = False):
    design = load_board(board)
    pl = place(design, name=board.stem, base=board.parent / "layout")
    assert not pl.error, pl.error
    core_cu = []
    if core:
        from pcbc.layout_emit import stamp
        from pcbc.layout_job import load_core

        raw, _gr = load_core(design, board, pl, name=board.stem)
        core_cu = stamp(design, raw, outline=pl.job.outline)
    return design, pl, route_stage(design, pl.job, pl, name=board.stem, core_cu=core_cu)


def test_th_pads_on_an_owned_plane_are_joined_and_the_router_lays_no_ground(tmp_path):
    design, pl, out = _route(_copy(tmp_path))
    sc = out.scene
    assert owned_planes(sc, "GND") == frozenset({"In1.Cu"})
    assert owned_planes(sc, "A") == frozenset()
    groups = components(sc, "GND")
    assert len(groups) == 1 and set(GND_TH) | {"C1.2"} <= set(groups[0]), groups
    pads, _vias = _net_groups(sc, "GND")
    assert len({g for (owner, _b), g in pads.items()}) == 1, pads
    assert "GND" not in out.order, out.order
    assert not [p for p in out.pieces if p.net == "GND" and p.reason == "route"], [p for p in out.pieces if p.net == "GND"]
    assert out.stats["open_links"].get("GND", 0) == 0


def test_the_router_groups_th_pads_with_the_plane_when_another_reason_routes_the_net(tmp_path):
    """A free end of a locked GND track puts GND on the router's list (`route_native.route_nets`), so the
    router's own grouping is asked: the three header grounds are one component with the plane, and no link
    joins two of them."""
    board = _copy(tmp_path)
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + 'Seg(net="GND", layer="F.Cu", a=(15.0, 20.0), b=(18.0, 20.0), width=0.25)\n')
    design, pl, out = _route(board, core=True)
    assert "GND" in out.order, out.order
    # The links GND needed: the lock's two free ends to the one component the plane makes of every pad
    # (as many as the lock has free ends); with the header grounds apart it would need two more.
    done, need = out.links["GND"]
    assert need == 2 and done == 2, out.links["GND"]
    assert "GND" not in out.unrouted


def test_a_pour_on_a_shared_layer_owns_nothing_and_the_router_links_the_th_pads(tmp_path):
    def two_layers(text: str) -> str:
        return text.replace('Board(layers=4, stackup="jlcpcb_4l_1oz", planes=[("GND", "In1.Cu")])', 'Board(layers=2, stackup="jlcpcb_2l_1oz")')

    design, pl, out = _route(_copy(tmp_path, two_layers))
    sc = out.scene
    assert sc.plane_of.get("GND") == "B.Cu"
    assert owned_planes(sc, "GND") == frozenset()
    assert "GND" in out.order
    assert [p for p in out.pieces if p.net == "GND" and p.reason == "route"]


# --- KiCad: the fill really joins them ------------------------------------------------------------------


def _filled_polygons(text: str, net: str, layer: str) -> list[list[tuple[float, float]]]:
    polys = []
    for zm in re.finditer(r"\(zone\b", text):
        depth, i = 0, zm.start()
        while True:
            c = text[i]
            depth += c == "("
            depth -= c == ")"
            i += 1
            if depth == 0:
                break
        z = text[zm.start():i]
        if f'(net_name "{net}")' not in z and not re.search(rf'\(net "{re.escape(net)}"\)', z):
            continue
        for fm in re.finditer(r'\(filled_polygon\s*\(layer "([^"]+)"\)\s*\(pts(.*?)\)\s*\)', z, re.S):
            if fm.group(1) != layer:
                continue
            pts = [(float(x), float(y)) for x, y in re.findall(r"\(xy ([-\d.]+) ([-\d.]+)\)", fm.group(2))]
            polys.append(pts)
    return polys


def _inside(p, poly) -> bool:
    x, y = p
    n = len(poly)
    ok = False
    for i in range(n):
        (x0, y0), (x1, y1) = poly[i], poly[(i + 1) % n]
        if (y0 > y) != (y1 > y) and x < x0 + (y - y0) * (x1 - x0) / (y1 - y0):
            ok = not ok
    return ok


@pytest.mark.skipif(shutil.which("kicad-cli") is None and not os.environ.get("PCBC_REQUIRE_KICAD") and not Path("/Applications/KiCad/KiCad.app").exists(), reason="KiCad 10 is the arbiter")
def test_kicad_finds_the_plane_joins_every_ground_header_pad(tmp_path):
    from conftest import routed_result

    board = _copy(tmp_path)
    out, result = routed_result("plane_th", board)
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert "GND" not in (route.get("unconnected_nets") or []), route.get("unconnected_nets")
    assert route["open_links"]["router"] == route["open_links"]["kicad"], route["open_links"]
    assert "GND" not in route["open_links"]["kicad"]
    text = out.read_text()
    polys = _filled_polygons(text, "GND", "In1.Cu")
    assert polys, "KiCad filled no GND polygon on In1.Cu"
    # The fill reaches each header pad: a point just outside the pad's copper ring, on its four sides, is
    # inside a filled GND polygon on at least one side (solid connection: the fill meets the barrel's land).
    design = load_board(board)
    pl = place(design, name="plane_th", base=tmp_path / "p")
    from pcbc.route_scene import build_scene

    scene = build_scene(design, pl.job, pl.job.constraints, pl.feet)
    for owner in GND_TH:
        pad = next(it for it in scene.items if it.kind == "pad" and it.owner == owner and "In1.Cu" in it.layers)
        x0, y0, x1, y1 = pad.box()
        cx, cy = (x0 + x1) / 2.0, (y0 + y1) / 2.0
        probes = [(x1 + 0.05, cy), (x0 - 0.05, cy), (cx, y1 + 0.05), (cx, y0 - 0.05)]
        assert any(_inside(p, poly) for p in probes for poly in polys), (owner, probes)


def test_a_pour_that_joins_no_pad_or_shares_its_layer_owns_nothing(tmp_path):
    """`owned_planes` on the fixture's scene with its In1.Cu rule changed: `connect="none"` joins no pad, and a
    second net's pour on the same layer means the layer is not GND's alone. Either way the header grounds are
    three components again."""
    from dataclasses import replace

    from pcbc.route_scene import ZoneRule

    design, pl, out = _route(_copy(tmp_path))
    sc = out.scene.fork()
    (z,) = [z for z in sc.zone_rules if z.net == "GND"]
    sc.zone_rules = (replace(z, connect="none"),)
    assert owned_planes(sc, "GND") == frozenset()
    sc.zone_rules = (z, ZoneRule(net="3V3", layer="In1.Cu", pad_clearance=0.18, min_thickness=0.1))
    assert owned_planes(sc, "GND") == frozenset()
    sc.zone_rules = (replace(z, connect="thermal"),)
    assert owned_planes(sc, "GND") == frozenset({"In1.Cu"})


def test_a_core_pour_that_joins_no_pad_says_so_to_the_router():
    """`route_native.zone_rules_of` carries a pour's `connect` into its `ZoneRule`, so a core `Pour` written
    `connect="none"` is not taken for a plane that joins the pads inside it."""
    from pcbc.model import Copper
    from pcbc.route_native import zone_rules_of

    pts = ((0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0))
    rules = zone_rules_of([Copper("pour", "", "GND", layer="In1.Cu", points=pts, connect=c, clearance=0.2, min_thickness=0.1) for c in ("none", "solid", "thermal")])
    assert [z.connect for z in rules] == ["none", "solid", "thermal"]

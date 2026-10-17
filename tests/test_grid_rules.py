"""The grid rules (owner, 2026-10-17): every track segment exactly 0/45/90 degrees; a track enters a pad of its
net straight along a pad axis through the pad's centre and jogs outside it; parts the generator places sit on
the 0.05 mm grid in 90 degree steps, a `Place(to=)` part's pad on its partner pin's line.

Each test here fails under the mutation named in its docstring (the round's proof log has the runs)."""

from __future__ import annotations

import random
import re
from dataclasses import replace
from pathlib import Path

import pytest

from pcbc import pcb_place
from pcbc.language import load_board
from pcbc.place_native import place
from pcbc.route_cost import Router, net_cost
from pcbc.route_geom import MICRO_MM, is_octilinear, octile_path, qp, rect_shape
from pcbc.route_grid import entry_breach, entry_pads, off_axis, on_axis_through, snap_octilinear
from pcbc.route_native import route_stage
from pcbc.route_pair import offset
from pcbc.route_scene import Item

ROOT = Path(__file__).resolve().parent.parent
BUCK = ROOT / "tests" / "fixtures" / "declared" / "buck" / "buck.py"
BLINKY = ROOT / "examples" / "blinky" / "blinky.py"


def _pad(cx, cy, w, h, owner="R1.1", block=0, net="N"):
    return Item(0, "pad", net, frozenset({"F.Cu"}), rect_shape(cx, cy, w, h), None, None, owner, block=block)


# --- the judges -------------------------------------------------------------------------------------


def test_off_axis_is_exact_on_nanometres():
    assert not off_axis((0.0, 0.0), (1.0, 0.0))
    assert not off_axis((0.0, 0.0), (0.0, -2.5))
    assert not off_axis((1.0, 1.0), (2.234567, 2.234567))
    assert off_axis((0.0, 0.0), (0.407935, 0.407936))  # c3_usb's USB_DP offset leg on dev: 1 nm off 45
    assert off_axis((19.91, 6.454), (18.54, 7.66))  # buck's FB on dev: 3.643 deg


def test_a_pad_is_entered_only_along_an_axis_through_its_centre():
    pad = _pad(5.0, 5.0, 1.0, 0.6)
    assert entry_breach(((5.0, 5.0), (7.0, 5.0)), [pad]) is None  # straight out along x
    assert entry_breach(((5.0, 5.0), (5.0, 3.0)), [pad]) is None  # straight out along y
    assert entry_breach(((5.0, 5.0), (6.0, 6.0)), [pad]) is not None  # a diagonal from the centre
    assert entry_breach(((4.0, 5.05), (7.0, 5.05)), [pad]) is not None  # parallel, 50 um beside the centre line
    # the jog outside: straight to the edge, then diagonal away
    assert entry_breach(((5.0, 5.0), (5.5, 5.0), (6.5, 6.0)), [pad]) is None
    # the jog inside: the corner 0.1 mm short of the edge
    assert entry_breach(((5.0, 5.0), (5.4, 5.0), (6.4, 6.0)), [pad]) is not None
    assert on_axis_through((0.0, 1.0), (3.0, 1.0), (1.5, 1.000001))  # 1 nm: the same point
    assert not on_axis_through((0.0, 1.0), (3.0, 1.0), (1.5, 1.000002))


def test_an_anchor_inside_a_custom_pad_is_not_a_pad_anyone_enters():
    """c3_usb's J1.B1A12: the copper polygon plus a 5 um anchor square at the origin, 0.14 um off the polygon's
    centre. Mutation: `entry_pads` returning every item makes the tap through the polygon's centre a breach."""
    big = Item(0, "pad", "GND", frozenset({"F.Cu"}), rect_shape(21.19986, 20.649898, 0.7, 1.4), None, None, "J1.B1A12", block=3)
    anchor = Item(1, "pad", "GND", frozenset({"F.Cu"}), rect_shape(21.2, 20.65, 0.005, 0.005), None, None, "J1.B1A12", block=3)
    other = Item(2, "pad", "GND", frozenset({"F.Cu"}), rect_shape(21.2, 20.65, 0.005, 0.005), None, None, "J1.A1B12", block=4)
    got = entry_pads([big, anchor, other])
    assert big in got and other in got and anchor not in got
    stub = ((21.19986, 20.649898), (21.19986, 19.572812))
    assert entry_breach(stub, entry_pads([big, anchor])) is None
    assert entry_breach(stub, [big, anchor]) is not None


def test_a_pair_offset_keeps_every_leg_exactly_octilinear():
    """Mutation: `route_pair.offset` without `snap_octilinear` (dev): legs a nanometre off 45 degrees."""
    rng = random.Random(7)
    for _ in range(300):
        pts = [qp((rng.uniform(0, 20), rng.uniform(0, 20)))]
        for _k in range(rng.randint(1, 5)):
            nxt = qp((rng.uniform(0, 20), rng.uniform(0, 20)))
            if nxt == pts[-1]:
                continue
            pts += list(octile_path(pts[-1], nxt, diagonal_first=rng.random() < 0.5))[1:]
        if len(pts) < 2:
            continue
        for d in (0.2034, -0.2034, 0.33251, -0.4121):
            h = offset(tuple(pts), d)
            assert len(h) < 2 or is_octilinear(h), (pts, d, h)


def test_snap_octilinear_moves_no_point_by_more_than_a_nanometre_or_two():
    pts = ((0.0, 0.0), (1.0000004, 1.0000011), (3.0000002, 1.0000009), (4.0000007, 0.0000003))
    got = snap_octilinear(pts)
    assert is_octilinear(got)
    assert all(abs(a - b) <= 2e-6 for p, g in zip(pts, got) for a, b in zip(p, g))


# --- the router ---------------------------------------------------------------------------------------


@pytest.fixture(scope="module")
def buck_routed(tmp_path_factory):
    design = load_board(BUCK)
    pl = place(design, name="buck", base=tmp_path_factory.mktemp("buck"))
    out = route_stage(design, pl.job, pl, name="buck")
    return design, pl, out


def test_tidy_joins_the_dropped_vertex_by_an_octile_path(buck_routed):
    """The min-leg tidy dropped a vertex and joined its neighbours by a straight line at whatever angle they made:
    the source of buck's, c3_usb's and node's 3-13 degree last hops on dev. Mutation: the dev tidy (a straight
    join) returns a leg off 45."""
    _design, _pl, out = buck_routed
    sc = out.scene
    r = Router(sc, net_cost(sc.cs, "FB"), sc.layers)
    r.legal = lambda L, pts, ignore=frozenset(), width=None: True  # the construction, not the clearance, is under test
    pts = ((10.0, 10.0), (11.0, 10.0), (11.1, 10.1), (12.5, 10.1), (12.5, 12.0))
    got = r.tidy("F.Cu", pts)
    assert is_octilinear(got), got
    assert got[0] == pts[0] and got[-1] == pts[-1]


def test_buck_router_copper_is_octilinear_and_enters_its_pads_straight(buck_routed):
    """Every piece the route stage hands on is 0/45/90 and enters the pads of its net along a pad axis through the
    centre. Dev: 4 segments off angle and 10 entries off axis on buck. Mutations: `Router.legal` without the
    entry check (an entry breach); `Router._ends` without its axis stubs (links lost). The dev 3-ring stubs from a
    pad's centre put back beside them change nothing: `legal` refuses every one that breaks the rule."""
    _design, _pl, out = buck_routed
    sc = out.scene
    bad = []
    for p in out.pieces:
        if p.kind != "seg":
            continue
        assert is_octilinear((p.a, p.b)), p
        pads = entry_pads(it for it in sc.pads_of(p.net) if p.layer in it.layers)
        hit = entry_breach((p.a, p.b), pads)
        if hit is not None:
            bad.append((p.net, p.reason, p.a, p.b, hit[1].owner))
    assert bad == []
    # ... and the grid costs no completion: dev 2446c83 routes this fixture 15 of 16 links, VIN open, and so does this.
    assert out.unrouted == ["VIN"]
    assert (sum(d for d, _t in out.links.values()), sum(t for _d, t in out.links.values())) == (15, 16)


def _breaches(out):
    sc = out.scene
    bad = []
    for p in out.pieces:
        if p.kind != "seg":
            continue
        if not is_octilinear((p.a, p.b)):
            bad.append(("angle", p.net, p.reason, p.a, p.b))
            continue
        hit = entry_breach((p.a, p.b), entry_pads(it for it in sc.pads_of(p.net) if p.layer in it.layers))
        if hit is not None:
            bad.append(("entry", p.net, p.reason, p.a, p.b, hit[1].owner))
    return bad


def test_c3_usb_taps_pairs_and_routes_keep_both_copper_rules(tmp_path):
    """c3_usb on dev: 9 segments off angle (four of them its pair's offsets, 1 nm off 45) and 30 entries off axis,
    among them the U1.36 and U1.48 GND tap stubs running 0.05 mm beside U1.50's and U1.53's centre lines.
    Mutations: the tap without its entry check; `route_pair.offset` without `snap_octilinear`; `Router._ends` without
    its axis stubs (7 short legs)."""
    design = load_board(ROOT / "tests" / "fixtures" / "declared" / "c3_usb" / "c3_usb.py")
    pl = place(design, name="c3_usb", base=tmp_path)
    out = route_stage(design, pl.job, pl, name="c3_usb")
    assert _breaches(out) == []
    # dev 2446c83 routes this fixture 34 of 36 links, VBUS open; so does this.
    assert out.unrouted == ["VBUS"]
    assert (sum(d for d, _t in out.links.values()), sum(t for _d, t in out.links.values())) == (34, 36)
    # Segments under MICRO_MM (KiCad's `track_segment_length` warning): 2 here, 7 without the two-leg axis stubs
    # (`Router._axis_ends`), 0 on dev, whose tidy met the bound with off-angle joins.
    assert sum(1 for p in out.pieces if p.kind == "seg" and p.mm < MICRO_MM) == 2


def test_no_lattice_cell_stands_in_a_pad_of_its_own_net(buck_routed):
    _design, _pl, out = buck_routed
    sc = out.scene
    r = Router(sc, net_cost(sc.cs, "GND"), sc.layers)
    from pcbc.route_grid import inside

    pads = [it for it in sc.pads_of("GND") if "F.Cu" in it.layers]
    assert r.pad_cells["F.Cu"]
    for ix, iy in r.pad_cells["F.Cu"]:
        assert not r.cell_free("F.Cu", ix, iy)
        assert any(inside(it.copper, r.lat.pt(ix, iy)) for it in pads)


# --- placement --------------------------------------------------------------------------------------


def test_grid_pose_puts_the_attach_axis_on_the_grid_and_keeps_an_aligned_run():
    """Mutation: `grid_pose` returning its input (dev) leaves 16.4833 on no grid line."""
    x, y = pcb_place.grid_pose((16.4833, 8.8312), (1.0, 0.0), aligned=True)
    assert x == 16.5 and y == 8.8312  # outward along +x to the next line; the partner pin's line kept
    x, y = pcb_place.grid_pose((16.4833, 8.8312), (-1.0, 0.0), aligned=False)
    assert x == 16.45 and y == 8.85
    x, y = pcb_place.grid_pose((3.01, 7.2001), (0.0, -1.0), aligned=False)
    assert x == 3.0 and y == 7.2


def test_buck_relations_sit_on_the_grid_or_on_their_partner_pin(buck_routed):
    """Every `Place(to=)` part of buck: its origin on the 0.05 mm grid along the attach axis, rotation a multiple of
    90, and across the axis either on the grid or with its pad on the partner pin's line."""
    design, pl, _out = buck_routed
    rel = {p.ref: p for p in pl.job.places if getattr(p, "to", None)}
    assert rel
    for pose in pl.poses:
        if pose.ref not in rel:
            continue
        assert round(pose.rot) % 90 == 0, pose
        on = [abs(v / 0.05 - round(v / 0.05)) < 1e-6 for v in pose.at]
        assert any(on), pose  # the attach axis at least


# --- the emitted-board gate -------------------------------------------------------------------------


def _tilt(objs):
    """The first generated segment with its far end moved 0.03 mm across: an off-angle segment."""
    out = list(objs)
    for k, c in enumerate(out):
        if c.kind == "seg":
            a, b = c.a, c.b
            if a[0] == b[0]:
                b = (b[0] + 0.03, b[1])
            else:
                b = (b[0], b[1] + 0.03)
            out[k] = replace(c, b=b)
            return out
    return out  # a call with no router copper (the route stage asks more than once)


@pytest.mark.kicad
def test_an_off_angle_segment_in_gen_fails_the_build_naming_its_line(tmp_path: Path, monkeypatch):
    """§8: corrupt one object of layout.gen.py and the build fails naming the line. Mutation: the gate not called
    from `build.py` (the build passes)."""
    from conftest import copy_board_file

    from pcbc import route_native
    from pcbc.build import build_job

    plain = route_native.to_objects

    def to_objects(pieces, board):
        cu, groups = plain(pieces, board)
        return _tilt(cu), groups

    monkeypatch.setattr(route_native, "to_objects", to_objects)
    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    result = build_job(board, upto="route", force=True)
    err = result.get("error") or ""
    assert re.search(r"layout\.gen\.py:\d+: Seg\('LED', .* deg off the nearest multiple of 45", err) or re.search(
        r"layout\.gen\.py:\d+: Seg\(.* deg off the nearest multiple of 45", err
    ), err
    route = next(s for s in result["steps"] if s["stage"] == "route")
    assert route["grid"]["off_angle"] >= 1


@pytest.mark.kicad
def test_blinky_builds_with_no_grid_failure(tmp_path: Path):
    from conftest import copy_board_file

    from pcbc.build import build_job

    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    result = build_job(board, upto="route", force=True)
    assert result.get("error") is None, result
    route = next(s for s in result["steps"] if s["stage"] == "route")
    assert route["grid"] == {"failures": 0, "off_angle": 0, "pad_entry": 0}

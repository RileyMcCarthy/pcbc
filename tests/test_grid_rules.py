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
    # dev 2446c83 routes this fixture 34 of 36 links, VBUS open; so did r3-grid. Round 4 (2026-10-19, router-r3's tee merged
    # where r3-grid and parts-r3 meet, verify/r4-router/grid-c3_usb.txt): 37 of 38, VBUS a tee, CC2 open (J1.B5 ->
    # R_CC2.1; the promotion rounds do no better and the net order is kept).
    assert out.unrouted == ["CC2"]
    assert (sum(d for d, _t in out.links.values()), sum(t for _d, t in out.links.values())) == (37, 38)
    # Segments under MICRO_MM (KiCad's `track_segment_length` warning): 2 on r2, 0 on dev, whose tidy met the bound with
    # off-angle joins. 9 since r3-grid (2026-10-18): with every origin on the 0.05 mm grid a Place(to=) part's pad sits up
    # to half a step off its partner pin's line, and a straight run between two pads entered along their axes jogs by
    # that much outside them: 0.0141, 0.0141, 0.0177, 0.0283, 0.0283 mm diagonals (BOOT, EN, 3V3 x3), plus USB_DN's
    # 0.0453, 0.0599, 0.068 and USB_DP's 0.1754 mm legs. 12 in round 4 (the tee and the routed VBUS; grid-c3_usb.txt):
    # 3V3 0.0283, 0.0283, 0.0354; BOOT 0.0141; EN 0.0141 x2; USB_DN 0.0599, 0.1929; USB_DP 0.078, 0.082, 0.1669; VBUS 0.0283.
    assert sum(1 for p in out.pieces if p.kind == "seg" and p.mm < MICRO_MM) == 12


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


def test_grid_pose_puts_the_attach_axis_outward_and_the_cross_axis_on_the_grid():
    """r3: the origin is always on the grid, a straight run's line included (the grid is a gate; r2 kept an aligned
    run's off-grid line). Mutations: `grid_pose` returning its input (dev) leaves 16.4833 on no grid line; r2's
    aligned branch keeps y = 8.8312."""
    x, y = pcb_place.grid_pose((16.4833, 8.8312), (1.0, 0.0))
    assert (x, y) == (16.5, 8.85)  # outward along +x to the next line; across, the nearest
    x, y = pcb_place.grid_pose((16.4833, 8.8312), (-1.0, 0.0))
    assert (x, y) == (16.45, 8.85)
    x, y = pcb_place.grid_pose((3.01, 7.2001), (0.0, -1.0))
    assert (x, y) == (3.0, 7.2)
    x, y = pcb_place.grid_pose((3.01, 7.2001), (0.0, 1.0))
    assert (x, y) == (3.0, 7.25)


def test_on_grid_nm_is_exact_on_nanometres():
    """Mutation: a float modulo (`v % 0.05`) calls 0.15 and 12.7 off the grid."""
    for v in (0.0, 0.05, 0.15, 12.7, -3.35, 56.6, 1e3):
        assert pcb_place.on_grid_nm(v), v
    for v in (0.0001, 8.93, 12.396, 18.8875, -0.025, 0.049999):
        assert not pcb_place.on_grid_nm(v), v


def test_pose_grid_failures_names_the_place_line_and_the_nearest_grid_origin():
    """Mutations: `on_grid_nm` always True (no failure); the 90 degree test dropped (the 45 deg pose passes)."""
    from pcbc.model import PlaceSpec, Pose

    specs = [PlaceSpec(ref="R1", line=3), PlaceSpec(ref="D1", line=4)]
    poses = [Pose("R1", (8.93, 12.5), 0.0, "F.Cu", True), Pose("D1", (11.55, 12.5), 180.0, "F.Cu", False), Pose("FID1", (9.0, 15.8), 0.0, "F.Cu", False), Pose("U9", (1.0, 1.0), 45.0, "F.Cu", False)]
    got = pcb_place.pose_grid_failures(poses, specs)
    assert len(got) == 2, got
    assert got[0].startswith("layout.core.py:3: Place('R1') puts R1's origin at (8.93, 12.5), off the 0.05 mm placement grid"), got[0]
    assert "nearest origin on it is (8.95, 12.5), +0.02 mm in x and +0 mm in y" in got[0], got[0]
    assert got[1].startswith("U9 turns U9 45 deg, which is no multiple of 90"), got[1]


def test_a_css_box_resolves_onto_the_grid_away_from_its_written_side():
    """§5d: `left=8` puts the courtyard's left edge at 8 and the origin on the next grid line right of where that
    leaves it (the box keeps at least 8); `right=` the next one left; a centred box the nearest line; an `edge=` part
    steps inward. Mutations: `css_grid` returning its input (dev, r2); the left/right direction swapped (the box
    crosses its written line); the inward edge snap turned outward."""
    from pcbc.model import PlaceSpec

    css = pcb_place.css_grid
    assert css((8.93, 12.5), PlaceSpec(ref="R1", position="absolute", left=8, top=12.03)) == (8.95, 12.5)
    assert css((16.46, 8.81), PlaceSpec(ref="U1", position="absolute", left=15, top=8)) == (16.5, 8.85)
    assert css((35.07, 6.47), PlaceSpec(ref="R3", position="absolute", right=4, top=6)) == (35.05, 6.5)
    assert css((20.18, 11.46), PlaceSpec(ref="R", position="absolute", left=5, bottom=2)) == (20.2, 11.45)
    assert css((20.18, 11.46), PlaceSpec(ref="R", position="absolute", margin_left="auto", margin_right="auto", left=0, right=0, top=1)) == (20.2, 11.5)
    assert css((1.234, 7.31), PlaceSpec(ref="J", edge="left")) == (1.25, 7.3)
    assert css((44.987, 7.31), PlaceSpec(ref="J", edge="right")) == (44.95, 7.3)
    assert css((12.34, 1.01), PlaceSpec(ref="J", edge="top")) == (12.35, 1.05)
    assert css((12.34, 23.12), PlaceSpec(ref="J", edge="bottom")) == (12.35, 23.1)
    assert css((13.77, 23.12), PlaceSpec(ref="J", edge="bottom", left=12)) == (13.8, 23.1)
    assert css((13.77, 23.12), PlaceSpec(ref="J", edge="bottom", right=8)) == (13.75, 23.1)


def test_an_origin_the_line_writes_is_kept_as_written():
    """`at=` and `from_box="origin"` write the origin itself: a lock, never moved (the gate names it instead).
    Mutation: `css_grid` snapping those too."""
    from pcbc.model import PlaceSpec

    assert pcb_place.css_grid((33.97, 11.7), PlaceSpec(ref="U2", at=(33.97, 11.7))) == (33.97, 11.7)
    assert pcb_place.css_grid((8.93, 12.5), PlaceSpec(ref="R1", position="absolute", from_box="origin", left=8.93, top=12.5)) == (8.93, 12.5)


def test_fiducial_spots_stand_on_the_grid_inward():
    """Mutation: the inward snap dropped from `fiducial_spots` (a 25.43 mm board puts FID at y=21.43)."""
    spots = pcb_place.fiducial_spots((0.0, 0.0, 47.03, 25.43), [])
    assert len(spots) == 3
    for _ref, x, y in spots:
        assert pcb_place.on_grid_nm(x) and pcb_place.on_grid_nm(y), spots
    assert spots[0][1:] == (43.0, 4.0) and spots[1][1:] == (43.0, 21.4)


def test_every_buck_part_sits_on_the_grid_in_90_degree_steps(buck_routed):
    """Every pose of the declared buck (relations, edge parts, the anchor, fiducials): origin on the 0.05 mm grid on
    integer nanometres, rotation a multiple of 90, and the placement refuses nothing for the grid. Mutations: the
    snap in `edge_grid` or in `grid_pose` dropped (an origin off the grid)."""
    _design, pl, _out = buck_routed
    assert pl.grid_errors == []
    for pose in pl.poses:
        assert round(pose.rot) % 90 == 0, pose
        assert pcb_place.on_grid_nm(pose.at[0]) and pcb_place.on_grid_nm(pose.at[1]), pose


def test_a_derived_board_puts_every_part_on_the_grid(tmp_path):
    """blinky has no Outline(): its fiducials and its relation are the derived placement's (B.2). Mutation: the inward
    snap dropped from `outline._fiducials` (FID at x=9.02)."""
    from conftest import copy_board_file

    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    pl = place(load_board(board), name="blinky", base=tmp_path)
    assert pl.error is None and pl.grid_errors == [], (pl.error, pl.grid_errors)
    assert {p.ref for p in pl.poses} >= {"R1", "D1", "FID1", "FID2", "FID3"}
    for pose in pl.poses:
        assert pcb_place.on_grid_nm(pose.at[0]) and pcb_place.on_grid_nm(pose.at[1]), pose


@pytest.mark.parametrize("name", ["c3_usb", "node"])
def test_derived_edge_groups_dock_on_the_grid(tmp_path, name):
    """Derived outlines: an edge part (c3_usb's and node's J1 at the bottom, node's J_LOAD at the right) is shaped,
    docked and moved to the fixed line with its group; every origin stays on the grid. Mutations: `outline.move`
    moving by the raw distance (node's J_LOAD group at x=52.9565, r3-grid mutations); the edge part shaped off the
    grid (J1 at y=23.12)."""
    import shutil

    from conftest import copy_board_file

    src = ROOT / "examples" / name / f"{name}.py"
    board = tmp_path / f"{name}.py"
    copy_board_file(board, src)
    if (src.parent / "components").is_dir():
        shutil.copytree(src.parent / "components", tmp_path / "components", dirs_exist_ok=True)  # copy_board_file copies it too (parts-r3)
    pl = place(load_board(board), name=name, base=tmp_path)
    assert pl.error is None and pl.grid_errors == [], (pl.error, pl.grid_errors)
    assert "J1" in {p.ref for p in pl.poses}
    for pose in pl.poses:
        assert pcb_place.on_grid_nm(pose.at[0]) and pcb_place.on_grid_nm(pose.at[1]), pose


@pytest.mark.kicad
def test_an_off_grid_lock_fails_the_place_stage_naming_its_line(tmp_path: Path):
    """§7b: a Place() that writes an origin off the grid (`at=`) is that line's fact, and the place stage
    refuses it (the place-only board still written for `--upto place`). Mutation: `grid_errors` not set by `place`
    (the build goes on)."""
    from conftest import copy_board_file

    from pcbc.build import build_job

    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    core = tmp_path / "layout.core.py"
    text = core.read_text()
    assert 'Place("R1", position="absolute", left=8, top=12.03,' in text
    core.write_text(text.replace('Place("R1", position="absolute", left=8, top=12.03,', 'Place("R1", at=(8.93, 12.5),'))
    result = build_job(board, upto="place", force=True)
    err = result.get("error") or ""
    assert err.startswith("placement grid: layout.core.py:3: Place('R1') puts R1's origin at (8.93, 12.5), off the 0.05 mm placement grid"), err
    assert "(8.95, 12.5)" in err
    assert (tmp_path / "layout" / "blinky" / "placed" / "layout.kicad_pcb").exists()


def test_the_board_gate_names_an_off_grid_footprint():
    """The routed-board judge reads every footprint origin from the board text, not from the placement. Mutation:
    `board_grid_failures` not asking `pose_grid_failures` (nothing named)."""
    from pcbc.model import PlaceSpec
    from pcbc.route_grid import board_grid_failures

    text = (
        '(kicad_pcb (version 20240108) (generator "pcbc")\n'
        '  (footprint "R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 8.93 12.5)\n'
        '    (property "Reference" "R1" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000002")))\n'
        '  (footprint "R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000003") (at 9.05 12.5 90)\n'
        '    (property "Reference" "R2" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000004")))\n'
        ")\n"
    )
    got = board_grid_failures(text, specs=[PlaceSpec(ref="R1", line=7)])
    assert len(got) == 1 and got[0].startswith("layout.core.py:7: Place('R1') puts R1's origin at (8.93, 12.5)"), got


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
    assert route["grid"] == {"failures": 0, "origin": 0, "off_angle": 0, "pad_entry": 0}


# --- r3: what the grid moved, kept physical ----------------------------------------------------------


def _c3_placed(tmp_path):
    import shutil

    from conftest import copy_board_file

    src = ROOT / "examples" / "c3_usb" / "c3_usb.py"
    board = tmp_path / "c3_usb.py"
    copy_board_file(board, src)
    shutil.copytree(src.parent / "components", tmp_path / "components", dirs_exist_ok=True)  # copy_board_file copies it too (parts-r3)
    design = load_board(board)
    return design, place(design, name="c3_usb", base=tmp_path)


def test_an_escape_where_copper_is_laid_is_left_out_and_said(tmp_path):
    """The fanout wrote its stub and via without asking what was down: on the DS2 Addon, R10 a grid step over put
    nRESET's hop through U1.4's GND escape, a short (r3-grid after1). An escape that clashes with laid copper of
    another net is left out, with a note naming what holds it. Mutation: the `laid` check dropped from
    `fanout_pieces` (the escape is written over the track)."""
    from pcbc.fanout import fanout_pieces
    from pcbc.route_emit import seg_piece
    from pcbc.route_scene import build_scene

    design, pl = _c3_placed(tmp_path)
    scene = build_scene(design, pl.job, pl.job.constraints, pl.feet)
    fan, notes = fanout_pieces(design, pl.job, "c3_usb", scene)
    assert notes and not any(n.get("skipped") for n in notes)
    n0 = next(n for n in notes if n["net"] != "GND")
    vx, vy = n0["via"]
    scene2 = build_scene(design, pl.job, pl.job.constraints, pl.feet)
    scene2.add([scene2.item_of(seg_piece("GND", "hop", "F.Cu", (vx - 1.0, vy), (vx + 1.0, vy), 0.2, owner="X.1"))])
    fan2, notes2 = fanout_pieces(design, pl.job, "c3_usb", scene2)
    gone = [n for n in notes2 if n.get("skipped")]
    assert [(n["ref"], n["pad"]) for n in gone] == [(n0["ref"], n0["pad"])], gone
    assert gone[0]["skipped"].startswith("GND track of X.1 at "), gone
    owner = f"{n0['ref']}.{n0['pad']}"
    assert not [p for p in fan2 if p.owner == owner] and len(fan2) == len(fan) - 2


def test_a_path_through_a_one_pad_station_keeps_its_links_apart():
    """`Constraint.through_paths` and the rule it gives a field-less path: each link's foreign copper is the path's
    other links, contact allowed only inside its own station pads (no dilation), and a spanning-tree link of the net
    is held to the stations of every such path. Mutations: `through_paths` empty (no rule: the DS2 Addon's VDDA
    hangs C4.1 off its feed, R-X4); the rule's margin back at the net's clearance; `foreign_off` False for a path link
    (c3_usb's J1.A6 -> U3.1 joins the USB_DP pair trunk short of U3.1: `test_route_verify_chains` reads a spur)."""
    from pcbc.compile import compile_design
    from pcbc.route_cost import net_cost
    from pcbc.route_scene import build_scene, junction_rule

    from conftest import ds2_dir

    ds2 = ds2_dir()
    if not (ds2 / "ds2_addon.py").exists():
        pytest.skip("the DS2 Addon is not checked out here")
    design = load_board(ds2 / "ds2_addon.py")
    job = compile_design(design)
    cs = job.constraints
    c = cs.by_net("VDDA")
    assert not c.fielded() and [p.stations for p in c.through_paths()] == [(("J2.1",), ("C4.1",), ("U1.12",))]
    pl = place(design, name="ds2_addon", base=ds2 / "layout")
    scene = build_scene(design, pl.job, pl.job.constraints, pl.feet)
    nc = net_cost(cs, "VDDA")
    for key, other in (("J2.1~C4.1", "C4.1~U1.12"), ("C4.1~U1.12", "J2.1~C4.1")):
        r = junction_rule(scene, cs, "VDDA", cs.link_by_key(key), nc)
        assert r is not None and r.foreign_links == frozenset({other}) and r.clearance == 0.0 and len(r.allowed) == 2, r
        assert r.foreign_off, "a path link keeps off the net's unstamped copper (a pair trunk) outside its stations"
    tree = junction_rule(scene, cs, "VDDA", None, nc)
    assert tree is not None and tree.foreign_links == frozenset({"J2.1~C4.1", "C4.1~U1.12"}) and len(tree.allowed) == 3
    assert not tree.foreign_off
    # A net with no such path is untouched.
    assert junction_rule(scene, cs, "AIN3", None, nc) is None


def test_the_min_leg_rule_forgives_one_sub_grid_jog_and_nothing_else():
    """A pad on the 0.05 mm grid stands up to half a step off a 2.54 mm header pin's line; the straight run between them
    jogs by that much (DS2 Addon: J2.4 at x=1.29, R7.1 at x=1.3). Mutations: `short_legs_beyond_jog` forgiving nothing
    (the DS2 Addon's A1, REFP and UART_TX hops are refused); forgiving any short leg."""
    from pcbc.route_cost import short_legs
    from pcbc.route_geom import legs_ok

    run = ((1.29, 12.7), (1.29, 14.1514), (1.3, 14.1614), (1.3, 14.9375))  # A1 as the hop writes it
    assert legs_ok(run) and short_legs(run) == 0
    assert not legs_ok(((0.0, 0.0), (0.06, 0.06), (0.06, 5.0)))  # the jog as the first leg
    assert not legs_ok(((0.0, 0.0), (0.0, 5.0), (0.06, 5.06), (0.06, 9.0)))  # 0.06 across: over one grid step
    assert not legs_ok(((0.0, 0.0), (0.0, 5.0), (0.0, 5.1), (0.02, 5.12), (0.02, 9.0)))  # a straight short leg
    two = ((0.0, 0.0), (0.0, 5.0), (0.02, 5.02), (0.02, 9.0), (0.04, 9.02), (0.04, 12.0))
    assert not legs_ok(two) and short_legs(two) == 1  # one forgiven, the second is not


def test_a_pair_members_paths_take_no_through_station_rule(tmp_path):
    """c3_usb's USB_DP (J1.A6 -> U3.1 -> U1.27) has a one-pad middle station and no field, and is a pair member: the pair
    is routed as one object (`route_pairs`), so its paths are not `through_paths` (r3-grid measured its joins `held`
    with and without the rule). Mutation: the pair exclusion dropped (USB_DP's path is a through path)."""
    from pcbc.compile import compile_design

    design, _pl = _c3_placed(tmp_path)
    cs = compile_design(design).constraints
    dp = cs.by_net("USB_DP")
    assert dp.pair is not None or dp.autoroute == "diff_pair"
    assert any(len(p.stations) >= 3 for p in dp.paths) and dp.through_paths() == ()

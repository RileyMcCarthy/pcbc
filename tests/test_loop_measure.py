"""The loop measurement (`pcbc.loop_measure`): a board's decap loops and declared `Loop()`s turned into conductors and
summed by `pcbc.inductance`, or a stated fact where the closed forms do not hold.

The boards here are built from parts (`_Board.of`), so a test runs in milliseconds and needs no KiCad: a 4-layer stack
(JLC04161H-7628, GND poured on In1.Cu 0.2104 mm under F.Cu), an IC U1 with its 3V3 pad at (0, 0) and its GND pad at
(0, -1), a capacitor C1 4 mm away, and a GND via beside each GND pad. Each test names the mutation of
`src/pcbc/loop_measure.py` it fails under (`tools/mutate_inductance.py` applies them). The routed example boards are
measured by `test_routed_boards_measure_every_decap_loop` (KiCad, marked).
"""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest

from pcbc import loop_measure as lm
from pcbc.inductance import Bar, loop_inductance
from pcbc.model import Copper
from pcbc.pads import PadGeom
from pcbc.route_geom import rect_shape
from pcbc.route_verify import Zone
from pcbc.stackup import get_stackup

ST = get_stackup("jlcpcb_4l_1oz")
H = 0.2104 + 0.035 / 2  # F.Cu's centre over In1.Cu's top surface
T = 0.035
R_VIA = 0.2 / 2 + 0.018 / 2
DESIGN = SimpleNamespace(nets={"3V3": SimpleNamespace(kind="power"), "GND": SimpleNamespace(kind="ground"), "SIG": SimpleNamespace(kind="")})
PAD_W, PAD_H = 0.5, 0.6  # a pad 0.5 wide (x) and 0.6 tall (y)


def _pad(ref, num, net, at, layers=("F.Cu",)):
    return PadGeom(ref=ref, num=num, net=net, kind="smd", shape="rect", at=at, rot=0.0, copper=(rect_shape(at[0], at[1], PAD_W, PAD_H),),
                   hole=None, cu_layers=frozenset(layers), mask_layers=frozenset(), mask_margin=0.0)


def _seg(net, a, b, w=0.2, layer="F.Cu"):
    return Copper("seg", "", net, layer=layer, a=a, b=b, width=w)


def _via(net, at):
    return Copper("via", "", net, layer=None, at=at, size=0.45, drill=0.2, layers=("F.Cu", "B.Cu"))


PADS = [
    _pad("U1", "1", "3V3", (0.0, 0.0)), _pad("U1", "2", "GND", (0.0, -1.0)), _pad("U1", "3", "SIG", (0.0, 1.0)),
    _pad("C1", "1", "3V3", (4.0, 0.0)), _pad("C1", "2", "GND", (4.0, -1.0)),
]
GND = [_seg("GND", (4.0, -1.0), (4.8, -1.0)), _via("GND", (4.8, -1.0)), _seg("GND", (0.0, -1.0), (-0.8, -1.0)), _via("GND", (-0.8, -1.0))]
SQUARE = ((-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0))


def _board(supply, *, plane=SQUARE, pads=PADS):
    return lm._Board.of(ST, list(supply) + GND, pads, [Zone("GND", "In1.Cu", (plane,))])


def _expected(supply_pts):
    """The same loop built by hand from the module's conductor model: the 3V3 route, C1's body (as wide as its pads
    across it: 0.5), the GND stub, the via to the plane, the plane, the other via, the stub, U1's body."""
    bars = [Bar((a[0], a[1], H), (b[0], b[1], H), 0.2, T) for a, b in zip(supply_pts, supply_pts[1:])]
    bars += [
        Bar((4.0, 0.0, H), (4.0, -1.0, H), PAD_W, T),
        Bar((4.0, -1.0, H), (4.8, -1.0, H), 0.2, T),
        Bar((4.8, -1.0, H), (4.8, -1.0, 0.0), R_VIA, kind="tube"),
        Bar((-0.8, -1.0, 0.0), (-0.8, -1.0, H), R_VIA, kind="tube"),
        Bar((-0.8, -1.0, H), (0.0, -1.0, H), 0.2, T),
        Bar((0.0, -1.0, H), (0.0, 0.0, H), PAD_W, T),
    ]
    return loop_inductance(bars, plane=True).nh


def _decap(board):
    (got,) = [lm.measure(board, f"decap {c}", st, steps) for c, st, steps in lm.decap_loops(DESIGN, board)]
    return got


def test_a_decap_loop_is_its_route_the_parts_and_the_plane():
    """The measured loop is the hand-built one to the last digit: the shortest 3V3 route, C1, the GND via down, the
    plane, the other GND via up, U1. Stations in the guessed loop's order, one route per net, no parallel copper.
    Mutations: the via-to-plane edge not added (`plane_net == net` -> False: a fact, no number); `_route` ignoring
    its banned edges (every net step reports parallel copper)."""
    got = _decap(_board([_seg("3V3", (0.0, 0.0), (4.0, 0.0))]))
    assert got.stations == ("U1.1", "C1.1", "C1.2", "U1.2") and got.fact == "", got
    assert got.nh == pytest.approx(_expected([(0.0, 0.0), (4.0, 0.0)]), rel=1e-12)
    assert (got.vias, got.conductors, got.parallel, got.displaced) == (2, 7, (), 0.0), got
    assert got.reference == "GND plane on In1.Cu, 0.2279 mm under F.Cu's centre"
    assert [s for s, _v in got.by_step] == ["net 3V3", "part C1", "net GND", "part U1"]
    assert sum(v for _s, v in got.by_step) == pytest.approx(got.nh, rel=1e-12)
    assert 1.0 < got.nh < 3.0 and got.text().startswith("decap C1: U1.1 -> C1.1 -> C1.2 -> U1.2: at most ")


def test_a_short_jog_is_copper_not_a_free_hop():
    """A 45-degree jog of 0.028 mm, shorter than the track's half width (the router writes these, e.g. c3_usb's U1.3):
    its two ends touch, and the contact between them is copper of the jog's length, so the route keeps the jog.
    Mutation: a contact's length set to 0 (the route skips the jog and the chain opens: a fact, no number)."""
    pts = [(0.0, 0.0), (2.0, 0.0), (2.02, 0.02), (4.0, 0.02), (4.0, 0.0)]
    supply = [_seg("3V3", a, b) for a, b in zip(pts, pts[1:])]
    got = _decap(_board(supply))
    assert got.fact == "" and got.nh == pytest.approx(_expected(pts), rel=1e-9), got


def test_parallel_copper_is_named_and_the_number_stays_an_upper_bound():
    """A second 3V3 route (around through y = 0.5): the shortest route is measured, and the step is named as having
    parallel copper (parallel routes only lower the true inductance). Mutation: the second search not run (`other`
    always False)."""
    supply = [_seg("3V3", (0.0, 0.0), (4.0, 0.0))] + [_seg("3V3", a, b) for a, b in (((0.0, 0.0), (0.0, 0.5)), ((0.0, 0.5), (4.0, 0.5)), ((4.0, 0.5), (4.0, 0.0)))]
    pads = [p for p in PADS if p.id != "U1.3"] + [_pad("U1", "3", "SIG", (-1.0, 2.0))]
    got = _decap(_board(supply, pads=pads))
    assert got.parallel == ("3V3",) and got.nh == pytest.approx(_expected([(0.0, 0.0), (4.0, 0.0)]), rel=1e-12), got


def test_a_plane_that_does_not_reach_under_the_loop_withholds_the_number():
    """The GND pour only from x = 2 rightwards: about half the ideal return current under the loop has no copper, past
    `DISPLACED_MAX`, so the image model is not used and the fact says how much. Mutation: the displaced check
    removed (a number is printed)."""
    half = ((2.0, -20.0), (20.0, -20.0), (20.0, 20.0), (2.0, 20.0))
    got = _decap(_board([_seg("3V3", (0.0, 0.0), (4.0, 0.0))], plane=half))
    assert got.nh is None and got.displaced is not None and got.displaced > 0.3, got
    assert "falls where the GND plane on In1.Cu has no copper (the image model holds to 5%)" in got.fact


def test_a_route_through_another_layer_is_outside_the_model():
    """3V3 joined only through B.Cu (under the GND plane): no route on the loop's side of its plane, a fact.
    Mutation: every copper layer allowed (`allowed = side.height` -> all layers): the route crosses the mirror."""
    supply = [_via("3V3", (0.5, 0.0)), _seg("3V3", (0.5, 0.0), (3.5, 0.0), layer="B.Cu"), _via("3V3", (3.5, 0.0)),
              _seg("3V3", (0.0, 0.0), (0.5, 0.0)), _seg("3V3", (3.5, 0.0), (4.0, 0.0))]
    got = _decap(_board(supply))
    assert got.nh is None and got.fact.startswith("no copper of 3V3 joins U1.1 to C1.1 on F.Cu"), got


def test_a_declared_loop_names_its_parts_out_of_the_guess():
    """`measure_loops` measures each `Loop()` by its own stations and steps and skips the guessed loop of the parts it
    names. Mutation: `named` not filled (the decap loop of C1 measured a second time)."""
    lp = SimpleNamespace(pads=("C1.1", "U1.1", "U1.2", "C1.2"), steps=("net 3V3", "part U1", "net GND", "part C1"), line=7, parts=("C1", "U1"))
    cs = SimpleNamespace(loops=(lp,), stackup=ST)
    board = _board([_seg("3V3", (0.0, 0.0), (4.0, 0.0))])
    rows = lm.measure_loops("", DESIGN, cs, board=board)
    assert [r.name for r in rows] == ["Loop line 7"], rows
    assert rows[0].nh == pytest.approx(_expected([(0.0, 0.0), (4.0, 0.0)]), rel=1e-12) and rows[0].line == 7


def test_a_station_on_the_far_side_of_the_plane_is_a_fact():
    """C1 on B.Cu (referenced to In2.Cu, the other side of the board's planes): one image plane cannot hold both.
    Mutation: the side check removed (the route search then finds no pad node and says so instead)."""
    pads = [p for p in PADS if not p.id.startswith("C1")] + [_pad("C1", "1", "3V3", (4.0, 0.0), ("B.Cu",)), _pad("C1", "2", "GND", (4.0, -1.0), ("B.Cu",))]
    got = _decap(_board([_seg("3V3", (0.0, 0.0), (4.0, 0.0))], pads=pads))
    assert got.nh is None and "the other side of GND plane on In1.Cu" in got.fact, got


def test_a_track_that_runs_through_both_pads_joins_them():
    """A 3V3 track from (-1, 0) to (5, 0) whose ends are outside both pads (the router writes these: node's U2.5): it
    joins each pad where it passes nearest the centre, and the route is the 4 mm between them.
    Mutation: the pass-through cut removed (a fact: no copper joins the pads)."""
    got = _decap(_board([_seg("3V3", (-1.0, 0.0), (5.0, 0.0))]))
    assert got.fact == "" and got.nh == pytest.approx(_expected([(0.0, 0.0), (4.0, 0.0)]), rel=1e-12), got


def _keyhole(holes, half=0.35):
    """SQUARE with a square hole of half-side `half` round each point, joined to the outline by a zero-width seam (the
    way KiCad writes a filled zone): the antipads the GND plane has where the 3V3 vias pass through it."""
    pts = [(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)]
    for x, y in sorted(holes, reverse=True):
        pts += [(-20.0, y), (x - half, y), (x - half, y + half), (x + half, y + half), (x + half, y - half), (x - half, y - half), (x - half, y), (-20.0, y)]
    return tuple(pts)


def _cavity_board(plane2):
    """The 4-layer board with 3V3 poured on In2.Cu and no 3V3 track: each 3V3 pad drops a via to the 3V3 plane, through
    an antipad in the GND plane."""
    supply = [_seg("3V3", (0.0, 0.0), (0.0, 0.6)), _via("3V3", (0.0, 0.6)), _seg("3V3", (4.0, 0.0), (4.0, 0.6)), _via("3V3", (4.0, 0.6))]
    zones = [Zone("GND", "In1.Cu", (_keyhole([(0.0, 0.6), (4.0, 0.6)]),)), Zone("3V3", "In2.Cu", (plane2,))]
    return lm._Board.of(ST, supply + GND, PADS, zones)


def test_a_route_through_its_own_plane_beyond_the_reference_adds_the_plate_pair():
    """3V3 reaches C1 only through the 3V3 plane on In2.Cu, 1.065 mm under the GND plane: the loop is the part above
    In1.Cu by images (the 3V3 vias down to In1's surface) plus the two 3V3 vias across the In1-In2 plate pair
    (`inductance.cavity_pair`, 4 mm apart). The GND plane's antipads round the 3V3 vias count as copper.
    Mutations: the plate-pair term left out of the total; antipads not counted (the holes then read as a gap in the
    plates and the number is withheld)."""
    from pcbc.inductance import cavity_pair

    got = _decap(_cavity_board(SQUARE))
    pads_above = [
        Bar((0.0, 0.0, H), (0.0, 0.6, H), 0.2, T), Bar((0.0, 0.6, H), (0.0, 0.6, 0.0), R_VIA, kind="tube"),
        Bar((4.0, 0.6, 0.0), (4.0, 0.6, H), R_VIA, kind="tube"), Bar((4.0, 0.6, H), (4.0, 0.0, H), 0.2, T),
        Bar((4.0, 0.0, H), (4.0, -1.0, H), PAD_W, T), Bar((4.0, -1.0, H), (4.8, -1.0, H), 0.2, T),
        Bar((4.8, -1.0, H), (4.8, -1.0, 0.0), R_VIA, kind="tube"), Bar((-0.8, -1.0, 0.0), (-0.8, -1.0, H), R_VIA, kind="tube"),
        Bar((-0.8, -1.0, H), (0.0, -1.0, H), 0.2, T), Bar((0.0, -1.0, H), (0.0, 0.0, H), PAD_W, T),
    ]
    want = loop_inductance(pads_above, plane=True).nh + cavity_pair(4.0, R_VIA, R_VIA, 1.065)
    assert got.fact == "" and got.nh == pytest.approx(want, rel=1e-12), got
    assert got.vias == 4 and "3V3 plane on In2.Cu 1.065 mm beyond it (plate pair" in got.reference


def test_a_plate_pair_that_does_not_reach_between_the_vias_withholds_the_number():
    """The 3V3 plane on In2.Cu only around the first via: the plates do not carry the current between the
    vias, so no number, and the fact names the share and the vias. Mutation: the plate coverage check removed."""
    islands = ((-1.0, -0.4), (1.0, -0.4), (1.0, 1.6), (-1.0, 1.6))
    got = _decap(_cavity_board(islands))
    assert got.nh is None and "of the field between the 3V3 vias at (0,0.6) and (4,0.6) lies where" in got.fact, got


@pytest.mark.kicad
@pytest.mark.parametrize("name", ["c3_usb", "node"])
def test_routed_boards_measure_every_decap_loop(name):
    """Each decap loop of the routed example gets a row: a number (an upper bound, in nH) or a fact. Measured
    2026-10-25: node, 8 numbers (1.50-3.07 nH; four of them through the 3V3 plate pair); c3_usb, 6 facts (each
    loop's GND pour on B.Cu is cut by B.Cu tracks or ends within 5 h of it). Time, CPU, cold caches, best of five on a
    machine at load 95 on 8 cores: node 0.12 s to read the board + 0.075 s for its 8 loops (2-21 ms each, the first per
    net building its graph); c3_usb 0.06 s + 0.013 s (0.036 s with every loop summed, the coverage limit lifted)."""
    from conftest import routed_board

    from pcbc.constraints import compile_constraints
    from pcbc.language import load_board

    src = Path(__file__).resolve().parent.parent / "examples" / name / f"{name}.py"
    pcb = routed_board(name, src)
    design = load_board(src)
    rows = lm.measure_loops(pcb.read_text(), design, compile_constraints(design))
    assert len(rows) >= 6 and all((r.nh is None) != (r.fact == "") for r in rows), [r.text() for r in rows]
    assert all(r.nh is None or 0.2 < r.nh < 20.0 for r in rows), [r.text() for r in rows]

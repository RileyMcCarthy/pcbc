"""An open link names what is really in the way, by measurement (`route_native.lift_blockers`, 2026-10-20).

The fourth refutation round (r4 journal, refute:router) found the open-link facts naming the copper the search met
first, not the copper that closes the link: c3_usb's `EN` named only `3V3` where a 4.54 mm F.Cu route is blocked only
by a `USB_DN` track, and node's `USB_DN` blamed `FID3_mask` and `USB_DP` where only lifting `VBUS` opens a route. A
blocker is now what, lifted alone, opens a route the router itself accepts, searched again on the board as written.

Here on `tests/fixtures/plane_th` (routed whole, then `A`'s copper taken up): a ring of 3V3 track on F.Cu round
`R1.1`, an SMD pad on F.Cu with no room for a via inside the ring, closes `J1.1 -> R1.1`; a long `B` track lies along
the corridor between the two ends and closes nothing. The whole-board cases are in `tests/test_promotion.py`.
"""

from __future__ import annotations

import shutil
from pathlib import Path

from pcbc.route_geom import track_shape
from pcbc.route_scene import Item

ROOT = Path(__file__).resolve().parent.parent
FIX = ROOT / "tests" / "fixtures" / "plane_th"

RING = ((21.9, 5.9), (23.45, 5.9), (23.45, 7.6), (21.9, 7.6))
DECOY = ((10.0, 8.0), (20.5, 8.0))


def _setup(tmp_path: Path, ring: bool = True):
    from pcbc.language import load_board
    from pcbc.layout_emit import stamp
    from pcbc.layout_job import load_core
    from pcbc.place_native import place
    from pcbc import route_native as rn

    work = tmp_path / "plane_th"
    shutil.copytree(FIX, work, ignore=shutil.ignore_patterns("layout"))
    board = work / "plane_th.py"
    design = load_board(board)
    pl = place(design, name="plane_th", base=work / "layout")
    raw, _gr = load_core(design, board, pl, name="plane_th")
    core_cu = stamp(design, raw, outline=pl.job.outline)
    out = rn.route_stage(design, pl.job, pl, name="plane_th", core_cu=core_cu)
    assert not out.failed and out.links["A"] == [1, 1]
    sc = out.final.fork()
    sc.retire([it.id for it in sc.items if it.net == "A" and it.kind in ("track", "via")])
    walls = []
    if ring:
        walls += [Item(0, "track", "3V3", frozenset({"F.Cu"}), track_shape(RING[k], RING[(k + 1) % 4], 0.2), None, None, f"ring {k}", reason="route") for k in range(4)]
    walls.append(Item(0, "track", "B", frozenset({"F.Cu"}), track_shape(DECOY[0], DECOY[1], 0.2), None, None, "decoy", reason="route"))
    sc.add(walls)
    nc = rn.net_cost(pl.job.constraints, "A")
    layers = rn.route_layers(sc, nc)
    pad = {o: next(it for it in sc.items if it.kind == "pad" and it.owner == o) for o in ("J1.1", "R1.1")}
    f = rn.Failed(
        "A", "J1.1", "R1.1", pad["J1.1"].at(), pad["R1.1"].at(), layers, [], "", ("J1", "R1"), ("pad", "pad"), (("J1.1",), ("R1.1",)), nc=nc,
        corridor="The cells between the two ends are held by B [B] at 0.18 mm (class Default)",
        term_layers=tuple(tuple(L for L in layers if L in pad[o].layers) for o in ("J1.1", "R1.1")), vias_left=None if nc.via_count_max is None else nc.via_count_max,
    )
    fake = rn.RouteOut(failed=[f], links={"A": [0, 1]}, scene=sc, final=sc)
    return design, pl, fake


def test_the_copper_whose_lifting_opens_a_route_is_named_and_the_decoy_is_not(tmp_path):
    from pcbc import route_native as rn

    design, pl, out = _setup(tmp_path)
    rn.lift_blockers(design, out)
    lift = out.failed[0].lift
    assert lift is not None and not lift.open_as_written
    assert "3V3's copper" in lift.lifted and "B's copper" in lift.lifted, lift.lifted
    assert [o.unit for o in lift.opened] == ["3V3's copper"], lift.opened
    (o,) = lift.opened
    # the ring's one side the opened route crosses: the west side, between R1.1 and J1.1, by where it is
    assert len(o.names) == 1 and o.names[0].startswith("3V3 track (route, written before this net, its NetReq board.py:29) from "), o.names
    assert "(21.9,5.9)" in o.names[0] and "(21.9,7.6)" in o.names[0], o.names
    assert o.layers == ("F.Cu",) and o.vias == 0 and 14.0 < o.length_mm < 16.0, o
    text = rn.move_lines(design, pl.job, out)[0]
    way = next(ln for ln in text.splitlines() if ln.strip().startswith("In the way:"))
    assert "3V3 track" in way and "decoy" not in way and "B track" not in way, text
    assert "1 of the 2 units lifted opens a route; lifting B's copper alone opens none." in text, text
    # what holds the lattice is not the blame once a measurement names what closes the link
    assert "The cells between the two ends are held" not in text, text


def test_a_link_the_written_board_already_routes_is_said_and_nothing_is_lifted(tmp_path):
    from pcbc import route_native as rn

    design, pl, out = _setup(tmp_path, ring=False)
    rn.lift_blockers(design, out)
    lift = out.failed[0].lift
    assert lift is not None and lift.open_as_written and lift.lifted == () and lift.opened == ()
    text = rn.move_lines(design, pl.job, out)[0]
    assert "In the way: no copper: the board as written has a " in text and " mm route on F.Cu for this link at these numbers, found on a 0.1778 mm lattice" in text, text
    assert lift.written is not None and lift.written.layers == ("F.Cu",) and lift.written_step == 0.1778, lift

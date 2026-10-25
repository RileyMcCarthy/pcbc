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


def test_every_object_whose_lifting_opens_a_route_is_named_and_the_decoy_is_not(tmp_path):
    """Each side of the 3V3 ring, lifted alone, opens a route to R1.1 (r5b: every object whose removal opens a legal route
    is named, not the sides one route of the whole net crosses); the decoy B track and the other objects by the flood's
    edge are lifted and open none."""
    from pcbc import route_native as rn

    design, pl, out = _setup(tmp_path)
    rn.lift_blockers(design, out)
    lift = out.failed[0].lift
    assert lift is not None and not lift.open_as_written and lift.units == () and not lift.spent
    sides = {f"from ({RING[k][0]:g},{RING[k][1]:g}) to ({RING[(k + 1) % 4][0]:g},{RING[(k + 1) % 4][1]:g})" for k in range(4)}
    sides = {x if x in str([o.unit for o in lift.opened]) else x.replace("from (", "to (", 1) for x in sides}
    assert len(lift.opened) == 4 and all(o.kind == "object" and o.unit.startswith("3V3 track (route, written before this net, its NetReq board.py:29) ") for o in lift.opened), lift.opened
    assert {o.unit.split(") ", 1)[1] for o in lift.opened} == {
        "from (21.9,5.9) to (23.45,5.9)", "from (23.45,5.9) to (23.45,7.6)", "from (21.9,7.6) to (23.45,7.6)", "from (21.9,5.9) to (21.9,7.6)"}, lift.opened
    decoy = "B track (route, written before this net, a net with no NetReq line) from (10,8) to (20.5,8)"
    assert decoy in lift.lifted and decoy not in {o.unit for o in lift.opened}, lift.lifted
    west = next(o for o in lift.opened if o.unit.endswith("from (21.9,5.9) to (21.9,7.6)"))
    assert west.layers == ("F.Cu",) and west.vias == 0 and 14.0 < west.length_mm < 16.0, west
    text = rn.move_lines(design, pl.job, out)[0]
    way = next(ln for ln in text.splitlines() if ln.strip().startswith("In the way:"))
    assert way.count("3V3 track") == 4 and "decoy" not in way and "B track" not in way, text
    assert f"lifted one at a time ({len(lift.lifted)} objects): 4 open a route; lifting " in text and decoy in text, text
    # what holds the lattice is not the blame once a measurement names what closes the link
    assert "The cells between the two ends are held" not in text, text


WALLS = {"N": ((38.0, 5.0), (45.5, 5.5)), "S": ((38.0, 9.5), (45.5, 10.0)), "W": ((38.0, 5.0), (38.5, 10.0)), "E": ((45.0, 5.0), (45.5, 10.0))}
"""r5b refute's `box`: four rule areas round J2 (pads at (40.45, 7.4) and (42.95, 7.4)) on every layer, each 0.5 mm thick.
On the whole build (dev-next 8a6d1cc) B's fact named WALL_N and WALL_S, GND's WALL_S alone, and dropping any one wall
routed both nets."""


def test_every_wall_of_a_box_is_named_since_lifting_any_one_opens_the_link(tmp_path):
    from pcbc import route_native as rn
    from pcbc.route_geom import Shape, hull

    design, pl, out = _setup(tmp_path, ring=False)
    sc = out.final
    sc.add([Item(0, "keepout", "", frozenset(sc.layers), Shape(hull(((x0, y0), (x1, y0), (x1, y1), (x0, y1))), 0.0), None, None, f"layout.core.py:{7 + k} (rule area 'WALL_{w}')", reason="core")
            for k, (w, ((x0, y0), (x1, y1))) in enumerate(WALLS.items())])
    nc = rn.net_cost(pl.job.constraints, "B")
    layers = rn.route_layers(sc, nc)
    pad = {o: next(it for it in sc.items if it.kind == "pad" and it.owner == o) for o in ("J2.1", "R1.2")}
    sc.retire([it.id for it in sc.items if it.net == "B" and it.kind in ("track", "via")])
    f = rn.Failed("B", "J2.1", "R1.2", pad["J2.1"].at(), pad["R1.2"].at(), layers, [], "", ("J2", "R1"), ("pad", "pad"), (("J2.1",), ("R1.2",)), nc=nc,
                  term_layers=tuple(tuple(L for L in layers if L in pad[o].layers) for o in ("J2.1", "R1.2")), vias_left=None if nc.via_count_max is None else nc.via_count_max)
    out = rn.RouteOut(failed=[f], links={"B": [0, 1]}, scene=sc, final=sc)
    rn.lift_blockers(design, out)
    lift = out.failed[0].lift
    assert {o.unit for o in lift.opened} == {f"layout.core.py:{7 + k} (rule area 'WALL_{w}')" for k, w in enumerate(WALLS)} and len(lift.opened) == 4, lift
    assert all(o.kind == "object" for o in lift.opened) and not lift.spent, lift
    # Measured: each opens a F.Cu route on the router's own 0.1778 mm lattice (the build of r5b's `box` names the same
    # four, at the same lengths). E's runs round the box: with the straight estimate the search ran out of its budget in
    # the box's mouth, and the flood's distances (`_hfield`) lead it out.
    assert {o.unit.split("'")[1]: (o.step, o.length_mm, o.layers) for o in lift.opened} == {
        "WALL_N": (0.1778, 20.7, ("F.Cu",)), "WALL_S": (0.1778, 21.41, ("F.Cu",)), "WALL_W": (0.1778, 19.38, ("F.Cu",)), "WALL_E": (0.1778, 26.85, ("F.Cu",))}, lift.opened
    text = rn.move_lines(design, pl.job, out)[0]
    way = next(ln for ln in text.splitlines() if ln.strip().startswith("In the way:"))
    assert all(f"WALL_{w}" in way for w in WALLS) and "J2.1 pad" not in way, text


def test_a_link_the_written_board_already_routes_is_said_and_nothing_is_lifted(tmp_path):
    from pcbc import route_native as rn

    design, pl, out = _setup(tmp_path, ring=False)
    rn.lift_blockers(design, out)
    lift = out.failed[0].lift
    assert lift is not None and lift.open_as_written and lift.lifted == () and lift.opened == ()
    text = rn.move_lines(design, pl.job, out)[0]
    assert "In the way: no copper: the board as written has a" in text and " mm route on F.Cu for this link at these numbers, found on a 0.1778 mm lattice" in text, text
    assert lift.written is not None and lift.written.layers == ("F.Cu",) and lift.written_step == 0.1778, lift


def test_an_unproven_lift_says_what_the_flood_does_not_count_and_which_budget_stopped_it():
    """buck's VIN: SW's copper lifted whole, the flood joins the ends through a single via where VIN's two-via group has
    no room, and its search stops at the unit's budget. The fact said "the two ends are joined with it lifted" and blamed
    the link's whole pool; the flood counts neither the bends, the via count nor a group's room, and a unit's search stops
    at `LIFT_FIRST_BUDGET` a lattice."""
    from pcbc import route_native as rn

    f = rn.Failed("VIN", "C_IN2.1", "C_IN1.1", (0, 0), (1, 1), ("F.Cu",), [], "", (), ("pad", "pad"), (("C_IN2.1",), ("C_IN1.1",)))
    lift = rn.Lift(("an object",), (), steps=(0.254, 0.1), budget=rn.LIFT_POOL, spent=("SW's copper",), units=("SW's copper",))
    text = rn._lift_words(f, lift, "0.254 mm and 0.1 mm", "")
    assert "joined with it lifted" not in text, text
    assert (
        "(for SW's copper unproven: with it lifted the lattice joins the two ends when neither the bends, the via count nor a via group's room "
        f"is counted, and the search for a route within the link's rules stopped at its budget: {rn.LIFT_FIRST_BUDGET} cells a lattice for a unit, "
        f"the router's {rn.BUDGET} and {rn.MEASURE_BUDGET} on 0.1 mm for an object, {rn.LIFT_POOL} for the link's measurement in all)"
    ) in text, text

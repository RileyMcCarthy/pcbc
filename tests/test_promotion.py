"""Round 4 (2026-10-19): the router on the 0.05 mm grid placement (r3-grid met parts-r3 on dev-next).

At the USB-C connector of c3_usb and node `CC2`, `VBUS` and the USB pair compete for the same few exits, and the net
order decides who loses. Five things the router does about it, each measured on copies of the shipped boards (never
`examples/` itself) and each with a mutation that fails its test (`verify/r4-router/mut-*.log`):

- `route_stage` routes the board again with the nets left open laid first (`PROMOTE_ROUNDS`, `promotion_order`) and keeps
  the round with the fewest open links;
- a link never takes the last way out of a pad of a net routed after it (`route_nets.seals`, `last_rooms`);
- the spanning tree never joins two components holding stations of one path with a station between its ends, a pair
  member's included (`bridges`): an open link is said, not laid as a spur past the station (R-X4);
- a pair's halves carry their path link's key while the board is routed, and the through rule counts contact inside a
  station pad by the order check's own floor (`JunctionRule.region`), so a single link at a shared station keeps off the
  pair's copper outside the pad;
- a pair linked as two nets (a member laid first) keeps its pads' exits, every exit of the other member's pads.
"""

from __future__ import annotations

import shutil
from pathlib import Path

import pytest

from pcbc import route_native as rn
from pcbc.language import load_board
from pcbc.place_native import place

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ROOT / "examples"

pytestmark = pytest.mark.kicad  # whole-board routes, minutes each: run where the board suites run


def _copy(tmp_path: Path, name: str, src: Path | None = None) -> Path:
    work = tmp_path / name
    shutil.copytree(src or (EXAMPLES / name), work, ignore=shutil.ignore_patterns("layout"))
    return work / f"{name}.py"


def _placed(board: Path):
    design = load_board(board)
    pl = place(design, name=board.stem, base=board.parent / "layout" / board.stem / "routed")
    assert not pl.error, pl.error
    return design, pl


def _once(board: Path, first: tuple = ()):
    design, pl = _placed(board)
    return rn._route_stage_once(design, pl.job, pl, name=board.stem, first=first)


def _fails(out) -> list[tuple[str, str, str]]:
    return [(f.net, f.a, f.b) for f in out.failed]


def test_promotion_order_lays_pair_members_first_then_the_shortest_open_link():
    """The rule `route_stage` orders a round's first nets by, on the measured case: node and c3_usb route every
    connector link with `USB_DP`, `CC2`, `VBUS` laid first in that order (verify/r4-router/order-experiments)."""
    got = rn.promotion_order({"VBUS", "CC2", "USB_DP"}, frozenset({"USB_DP", "USB_DN"}), {"CC2": 2.6, "VBUS": 4.8, "USB_DP": 40.0})
    assert got == ("USB_DP", "CC2", "VBUS"), got
    # A net with no measured link sorts after every measured one of its group; ties by name.
    assert rn.promotion_order({"B", "A", "C"}, frozenset(), {"C": 1.0}) == ("C", "A", "B")


def test_c3_usb_routes_cc2_when_usb_dp_is_laid_first_and_r_cc2_keeps_its_way_out(tmp_path):
    """c3_usb with `USB_DP` and `CC2` laid first. `USB_DP`'s `U3.1 -> U1.27` leaves `U3.1` east, past `R_CC2.1`, and its
    first route ran south and east round the pad and closed its last exits; it is searched again with the pad's exit
    toward `J1.B5` kept with its via site, and `CC2` routes. Measured 2026-10-19: with the guard the round leaves `EN`'s
    `R_EN.2 -> U1.8` alone open (`3V3` and `USB_DN` wall the EN group in, which no exit test sees); without it
    `CC2`'s `J1.B5 -> R_CC2.1` is open."""
    out = _once(_copy(tmp_path, "c3_usb"), first=("USB_DP", "CC2"))
    assert "CC2" not in out.unrouted, _fails(out)
    # USB_DN's connector pads keep every exit they have while the split pair's USB_DP is laid, and the note says exits.
    assert "USB_DP: J1.A6 -> U3.1 found no route clear of the exits kept for J1.A7, J1.B7 (each kept for its own net, routed later), and was laid within its clearance" in out.notes, [n for n in out.notes if "kept" in n]
    assert out.stats.get("seal_retries", 0) >= 1, out.stats.get("seal_retries")
    assert _fails(out) == [("EN", "R_EN.2", "U1.8")], _fails(out)


def test_route_stage_keeps_the_round_with_the_fewest_open_links_and_records_every_round(tmp_path):
    """c3_usb: the net order leaves `CC2` and `USB_DP` open; laid first (`USB_DP`, then `CC2`) they route and `EN` is
    left open, one link. Later rounds lay `EN`, then `3V3`, first too and do no better; round 1 is the board."""
    design, pl = _placed(_copy(tmp_path, "c3_usb"))
    out = rn.route_stage(design, pl.job, pl, name="c3_usb")
    rounds = out.stats["promotions"]["rounds"]
    assert [(r["first"], r["open"], r["unrouted"]) for r in rounds[:2]] == [
        ([], 2, ["CC2", "USB_DP"]),
        (["USB_DP", "CC2"], 1, ["EN"]),
    ], rounds
    assert out.stats["promotions"]["kept"] == 1 and out.unrouted == ["EN"], (out.stats["promotions"], out.unrouted)
    assert any(n.startswith("route: round 0 (the net order) left 2 link(s) open; round 1 (USB_DP, CC2 first) left 1") for n in out.notes), out.notes


def test_the_spanning_tree_never_feeds_past_a_through_station(tmp_path):
    """node in the net order: `USB_DP`'s `U3.6 -> U1.27` does not route. Until round 4 the spanning tree then joined
    `J1.B6` and `U1.27` through `U3.1` (the ESD's other I/O1 pad, on no path), and the build failed R-X4 on a spur the
    router laid ("the copper joins J1.B6 to U1.27 without crossing U3.6's pad"). Now the link stays open, with its facts."""
    out = _once(_copy(tmp_path, "node"))
    assert ("USB_DP", "U3.6", "U1.27") in _fails(out), _fails(out)
    assert "USB_DP" in out.unrouted, out.unrouted


def test_declared_node_feeds_usb_dp_through_u3_6(tmp_path):
    """Declared node: the pair's `U3.6 -> U1.27` half is laid as a pair and `J1.B6 -> U3.6` singly. The single link used
    to meet the pair's half 0.18 mm off `U3.6`'s pad, inside the through rule's region (the net's clearance) and outside
    the order check's (`stackup.clearance_min`), so `U3.6` hung off the feed. Every link routes, every chain holds."""
    from pcbc.build import build_job
    from conftest import declared_examples

    result = build_job(_copy(tmp_path, "node", declared_examples() / "node"), upto="route", force=True)
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert not result.get("unrouted"), result.get("error")
    assert route["chains"]["fails"] == [] and route["chains"]["checked"]["USB_DP"] == "held", route["chains"]


def test_a_pair_linked_as_two_nets_keeps_the_other_members_exits(tmp_path):
    """node with `USB_DP` and `VBUS` laid first: `USB_DN`'s `J1.A7` sits between `USB_DP`'s two connector pads, and the
    first `USB_DP` sealed it between its feed to `U3.6` and its `J1.A6 -> J1.B6` jumper (`J1.A7 -> U3.4` open). With
    every exit of `USB_DN`'s pads kept, `J1.A7 -> U3.4` routes; `U3.4 -> U1.26` is left open, the pair's two members
    crossing each other twice against the usb_hs preset's two vias each (with four, every link routes:
    verify/r4-router/oexp-vias-*.txt)."""
    out = _once(_copy(tmp_path, "node"), first=("USB_DP", "VBUS"))
    assert _fails(out) == [("USB_DN", "U3.4", "U1.26")], _fails(out)


def _lifted(board: Path, first: tuple):
    """The round `route_stage` keeps on the board, with its open links measured (`lift_blockers`) and stated."""
    design, pl = _placed(board)
    out = rn._route_stage_once(design, pl.job, pl, name=board.stem, first=first)
    rn.lift_blockers(design, out)
    return out, rn.move_lines(design, pl.job, out)


def test_c3_usb_en_names_every_object_whose_lifting_opens_a_route(tmp_path):
    """Round 5 (r4 refute:router): c3_usb's `EN` fact named only `3V3`, while a KiCad-clean F.Cu route is blocked only by
    a `USB_DN` track. r5b: every object whose lifting alone opens a route is named, each found by flooding the cells
    R_EN.2 reaches and lifting every object that alone holds one next to them or lies by either end (130 here).
    Measured on the kept round's board: the USB_DN track at x 17.572 opens a 5.84 mm F.Cu route only the 0.1 mm lattice
    finds (it runs at y 12.8, between U1.12 and U1.11: verify/r5-router/fine-c3.out, KiCad-clean); the 3V3 track at
    x 19.35 opens a 12.68 mm route with 2 vias on the router's 0.254 mm lattice; C_EN.2 and the 3V3 via at (19.35, 11.73)
    each open a 22.97 mm route with 2 vias on 0.1 mm; the LED track and the other 3V3 tracks are lifted and open none."""
    out, lines = _lifted(_copy(tmp_path, "c3_usb"), ("USB_DP", "CC2"))
    (f,) = out.failed
    assert (f.net, f.a, f.b) == ("EN", "R_EN.2", "U1.8")
    got = {o.unit: (o.step, o.length_mm, o.layers, o.vias) for o in f.lift.opened}
    dn = "USB_DN track (route, written before this net, a net with no NetReq line) from (17.572,2.84) to (17.572,14.778)"
    v33 = "3V3 track (route, written before this net, its NetReq board.py:207) from (19.35,11.73) to (19.35,14.016)"
    assert got == {
        dn: (0.1, 5.84, ("F.Cu",), 0),
        v33: (0.254, 12.68, ("F.Cu", "B.Cu"), 2),
        "C_EN.2 pad [GND] — C_EN is placed by layout.core.py:20 Place('C_EN')": (0.1, 22.97, ("F.Cu", "B.Cu"), 2),
        "3V3 via (route, written before this net, its NetReq board.py:207) at (19.35,11.73)": (0.1, 22.97, ("F.Cu", "B.Cu"), 2),
    }, f.lift.opened
    assert all(o.kind == "object" for o in f.lift.opened) and f.lift.units == () and not f.lift.spent, f.lift
    assert "LED track (route, written before this net, its NetReq board.py:211) from (9.952,13.254) to (20.112,13.254)" in f.lift.lifted, f.lift.lifted
    text = next(m for m in lines if m.startswith("EN: R_EN.2"))
    way = next(ln for ln in text.splitlines() if ln.strip().startswith("In the way:"))
    assert dn in way and v33 in way and "LED track" not in way, text


def test_node_usb_dn_has_a_route_on_the_board_as_written_that_the_lattice_misses(tmp_path):
    """Round 5 (r4 refute:router): node's `USB_DN` fact blamed `FID3_mask` and `USB_DP` (lifting either opens nothing).
    Measured on the kept round's board: nothing needs lifting. The router's 0.1778 mm lattice finds no route for
    `U3.4 -> U1.26`, and a 0.1 mm lattice finds a 63.37 mm F.Cu route on the board as written, which KiCad's DRC accepts
    (added to the emitted board: 0 unconnected, no error; verify/r5-router/nodedrc/). The fact says so, and blames no
    copper."""
    out, lines = _lifted(_copy(tmp_path, "node"), ("USB_DP", "VBUS"))
    (f,) = out.failed
    assert (f.net, f.a, f.b) == ("USB_DN", "U3.4", "U1.26")
    assert f.lift.open_as_written and f.lift.written_step == 0.1 and f.lift.written.layers == ("F.Cu",) and f.lift.written.vias == 0, f.lift
    assert f.lift.written.length_mm == 63.37, f.lift.written
    text = next(m for m in lines if m.startswith("USB_DN: U3.4"))
    head, way = text.splitlines()[0], next(ln for ln in text.splitlines() if ln.strip().startswith("In the way:"))
    assert "FID3_mask" not in head and "held by" not in head, text
    assert way.startswith("  In the way: no copper: the board as written has a") and "which the router's 0.1778 mm lattice does not find" in way, text

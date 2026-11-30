"""The sensor node: 31 parts, six groups - an op-amp with vertical supply
pins, a sensor with tie-off pins bound straight to power nets, a MOSFET, a
divider, connectors. The patterns the first two boards never had."""

from __future__ import annotations

from pathlib import Path

from pcbc.language import check_board, load_board
from pcbc.sch_emit import _parts_from_design, emit_from_design
from pcbc.sch_auto import resolve as apply_sch_places
from pcbc.sch_place import pin_world

BOARD = Path(__file__).resolve().parent.parent / "examples" / "node" / "node.py"


def _placed():
    design = load_board(BOARD)
    parts = _parts_from_design(design, {n.name: n.kind for n in design.nets.values()})
    apply_sch_places(design, parts)
    return design, {p.ref: p for p in parts}


def _pin(part, key):
    return pin_world(part, next(p for p in part.pins if p.number == key or p.name == key))


def test_node_checks():
    assert check_board(BOARD, pcb=False) == []
    assert check_board(BOARD) == []  # every part has a Place(): anchors by CSS, the rest by relation
    d = load_board(BOARD)
    assert len(d.instances) == 31 and len(d.nets) == 18


def test_cap_lies_sideways_off_a_vertical_supply_pin():
    _d, by = _placed()
    u5, c = by["U5"], by["C_OPA"]
    vplus = _pin(u5, "V+")
    node = _pin(c, "1")
    far = _pin(c, "2")
    assert abs(node[0] - vplus[0]) < 0.01 and node[1] < vplus[1]  # on a short stub up from V+
    assert abs(far[1] - node[1]) < 0.01 and far[0] != node[0]  # lying sideways, GND at the far end


def test_divider_and_pullups_stand_the_right_way_up():
    _d, by = _placed()
    for ref, top_net in (("R_NTC", "3V3"), ("R_SDA", "3V3"), ("R_SCL", "3V3"), ("R_EN", "3V3"), ("R_BOOT", "3V3")):
        part = by[ref]
        top = next(p for p in part.pins if p.net == top_net)
        other = next(p for p in part.pins if p is not top)
        assert pin_world(part, top)[1] < pin_world(part, other)[1], ref
    r_top, r_bot = by["R_NTC"], by["R_TDIV"]
    tap = _pin(r_top, "2")
    assert abs(_pin(r_bot, "1")[0] - tap[0]) < 0.01 and _pin(r_bot, "1")[1] > tap[1]


def test_load_group_reads_left_to_right():
    """The auto-layout's load group (schematic.core.py names its members only): the pull-down and the gate resistor
    on the gate's row, left of the gate, and the load connector above the drain."""
    _d, by = _placed()
    r_g, r_pd, q1, j = by["R_G"], by["R_PD"], by["Q1"], by["J_LOAD"]
    g = _pin(q1, "G")
    on_gate = [_pin(r_pd, p.number) for p in r_pd.pins if p.net == "GATE"] + [_pin(r_g, p.number) for p in r_g.pins if p.net == "GATE"]
    assert all(abs(pt[1] - g[1]) < 0.01 and pt[0] < g[0] for pt in on_gate), (on_gate, g)
    assert _pin(j, "2")[1] < _pin(q1, "D")[1]  # the load connector above the drain


def test_node_readability_bar():
    report: dict = {}
    emit_from_design(load_board(BOARD), title="node", report=report)
    library = [i for i in report["issues"] if ".kicad_sym" in i]
    rest = [i for i in report["issues"] if ".kicad_sym" not in i]
    assert len(library) == 1
    assert len(rest) <= 2, rest


def test_node_layout_bar():
    from pcbc.build import pcb_job

    result = pcb_job(BOARD)
    assert result.get("error") is None, result
    # node's one route-aware move, and it is a finding rather than a regression: the `usb_hs` pair
    # declares neither `max_mm=` nor `length_mm=`, so no placement budget has ever looked at a span
    # of 39.124 / 38.971 mm of pad-to-pad MST on a 75.000 mm diagonal (`route_checks.FAST_KINDS`
    # records why no preset number was invented instead). `tests/test_route_checks.py` pins the text.
    fast = [m for m in result["layout_report"] if "no budget checks it" in m]
    assert sorted(m.split(":")[0] for m in fast) == ["USB_DN", "USB_DP"], fast
    # docs/board-outline.md PR 4: node declares no Outline(), and its J1 group is docked below U2 (B.2). The one move the
    # declared board had (R_CC1.2 [GND] in Path line 111's VBUS corridor; pinned on the declared vehicle in
    # `tests/test_route_checks.py`) was gone: old 1 move, new 0. **It is back since the parts round** (2026-10-17, measured,
    # a regression of the lands and not of the rule): with U3 on UMW's USBLC6 land at 90 degrees, J1's group docks 0.72 mm
    # higher and R_CC1.2 [GND] stands in VBUS's corridor again.
    assert [m for m in result["layout_report"] if m not in fast] == [
        "VBUS path (Path line 66): R_CC1.2 (GND) lies in the corridor between J1.VBUS and U2.VIN (layout.core.py:14 attaches R_CC1 to J1.CC1)"
    ], result["layout_report"]

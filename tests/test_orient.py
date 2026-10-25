"""Orientation marks on the front silkscreen (docs/direction.md §4c): which parts need one, which pad it names, the
library's kept when it is good and generated where it is missing, a library mark that names another pin left out,
a required part with no legal spot a fact that fails the build, and the emitted board judged again."""

from __future__ import annotations

import math
import re
import shutil
from pathlib import Path

import pytest

from pcbc.orient import AIM_MM, DOT_MIN, MARGIN_MM, check_text, dist, ink_of, need, part_of, plan, prim_ink, box_ink
from pcbc.pads import PadSpec
from pcbc.silk import pad_box, silk_part, silk_plan
from pcbc.stackup import get_stackup, silk_limits

LIMITS = silk_limits(get_stackup("jlcpcb_2l_1oz"))
EXAMPLES = Path(__file__).resolve().parent.parent / "examples"
LAYERS = '"F.Cu" "F.Paste" "F.Mask"'


def _pad(num: str, x: float, y: float, w: float, h: float, *, kind: str = "smd", shape: str = "rect", mask: float = 0.0) -> PadSpec:
    layers = LAYERS if kind == "smd" else '"*.Cu" "*.Mask"'
    return PadSpec(num, kind, shape, x, y, 0.0, w, h, layers=layers, mask_margin=mask)


def _led_pads():
    """KiCad's LED_0603: pad 1 (the cathode) on the left."""
    return [_pad("1", -0.7875, 0.0, 0.875, 0.95), _pad("2", 0.7875, 0.0, 0.875, 0.95)]


def _sot23_6():
    xs = (-0.95, 0.0, 0.95)
    return [_pad(str(i + 1), xs[i], 1.2, 0.6, 0.7) for i in range(3)] + [_pad(str(6 - i), xs[i], -1.2, 0.6, 0.7) for i in range(3)]


def _op(ref, at, pads, *, pins, body, kind="ic", prefix="U", symmetric=None):
    op = part_of(ref, at, pads, body=body, pins=pins, kind=kind, prefix=prefix, symmetric=symmetric)
    op["layer"] = "F.Cu"
    return op


LED_PINS = {"K": ("1",), "A": ("2",)}
IC_PINS = {"GND": ("1",), "SW": ("2",), "VIN": ("3",), "FB": ("4",), "EN": ("5",), "BOOT": ("6",)}


# ------------------------------------------------------------------ G1: which parts need a mark, and where


def test_an_led_needs_a_cathode_bar_at_its_k_pin():
    n = need(_op("D1", (0, 0, 0), _led_pads(), pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"))
    assert (n["need"], n["shape"], n["pad"], n["pin"]) == ("required", "bar", "1", "K")
    assert n["wrong"] == [(180, [("1", "K", "2", "A"), ("2", "A", "1", "K")])]


def test_the_cathode_is_found_by_its_pin_name_not_by_pad_1():
    n = need(_op("D2", (0, 0, 0), _led_pads(), pins={"A": ("1",), "K": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"))
    assert (n["shape"], n["pad"]) == ("bar", "2")


def test_a_resistor_and_a_plain_header_need_none_but_a_keyed_housing_does():
    r = _op("R1", (0, 0, 0), _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="R")
    assert need(r)["need"] == "none"
    hdr = [_pad(str(i + 1), -2.54 + 2.54 * i, 0.0, 1.7, 1.7, kind="thru_hole", shape="circle") for i in range(3)]
    plain = _op("J1", (0, 0, 0), hdr, pins={str(i + 1): (str(i + 1),) for i in range(3)}, body=(-3.81, -1.27, 3.81, 1.27), kind="th", prefix="J")
    assert need(plain)["need"] == "none"
    # The same pads in a housing deeper on one side (JST XH): turned, it is not the same part.
    keyed = _op("J2", (0, 0, 0), hdr, pins={str(i + 1): (str(i + 1),) for i in range(3)}, body=(-4.9, -3.4, 4.9, 2.4), kind="th", prefix="J")
    n = need(keyed)
    assert (n["need"], n["shape"], n["pad"]) == ("required", "dot", "1")


def _hdr(n: int, *, rows: int = 1):
    """A 2.54 mm pin header's through-hole pads, `rows` x `n`, numbered as KiCad's (row by row across)."""
    return [_pad(str(r + rows * i + 1), 2.54 * r, 2.54 * i, 1.7, 1.7, kind="thru_hole", shape="circle") for i in range(n) for r in range(rows)]


P_PINS = {f"P{i}": (str(i),) for i in range(1, 7)}  # an EasyEDA header symbol's names (the waist board's J_UART)
PLAIN_BODY = (-1.27, -1.27, 1.27, 13.97)  # KiCad's PinHeader_1x06_P2.54mm_Vertical F.Fab box, centred on its pads


def test_a_plain_header_whose_pins_are_named_p1_is_its_own_turned_self_only_by_its_declaration():
    """Round 5: the waist board's J_UART (pins P1..P6) was flagged; the physical header is the same part turned, which
    part.py declares and G1 measures (pads fit turned 180 degrees, the body box maps onto itself)."""
    hdr = _hdr(6)
    n = need(_op("J1", (0, 0, 0), hdr, pins=P_PINS, body=PLAIN_BODY, kind="th", prefix="J"))
    assert n["need"] == "required" and n["wrong"][0][0] == 180 and n["held"] == [] and n["declared"] is None
    n = need(_op("J1", (0, 0, 0), hdr, pins=P_PINS, body=PLAIN_BODY, kind="th", prefix="J", symmetric=(90, 180, 270)))
    assert (n["need"], n["wrong"], n["false"], n["same"]) == ("none", [], [], [180]), n
    assert [d for d, _m in n["held"]] == [180] and n["held"][0][1][0] == ("1", "P1", "6", "P6")


def test_a_box_header_declared_keyed_needs_a_mark_though_its_body_box_maps_onto_itself():
    """KiCad's IDC-Header_2x05_P2.54mm_Vertical: its F.Fab box (-3.18, -5.1)-(5.72, 15.26) is centred on its pads, so the
    box alone finds it its turned self; its key is a notch no box shows, so part.py declares it keyed (`symmetric=False`)."""
    hdr = _hdr(5, rows=2)
    pins = {str(i): (str(i),) for i in range(1, 11)}
    box = (-3.18, -5.1, 5.72, 15.26)
    assert need(_op("J1", (0, 0, 0), hdr, pins=pins, body=box, kind="th", prefix="J"))["need"] == "none"
    n = need(_op("J1", (0, 0, 0), hdr, pins=pins, body=box, kind="th", prefix="J", symmetric=()))
    assert (n["need"], n["shape"], n["pad"], n["false"]) == ("required", "dot", "1", []), n


def test_a_keyed_housing_declared_symmetric_stays_flagged_with_the_fact():
    """A JST PH's body is deeper on one side: a declaration that it is its own turned self is measured false."""
    pads = [_pad("1", 0.0, 0.0, 1.2, 1.7, kind="thru_hole"), _pad("2", 2.0, 0.0, 1.2, 1.7, kind="thru_hole")]
    body = (-2.36, -2.11, 3.95, 2.8)  # KiCad's JST_PH_B2B-PH-K_1x02 F.Fab box
    n = need(_op("J2", (0, 0, 0), pads, pins={"P1": ("1",), "P2": ("2",)}, body=body, kind="th", prefix="J", symmetric=(90, 180, 270)))
    assert n["need"] == "required" and n["held"] == [] and n["false"] == [
        "its part.py declares it its own turned self (symmetric=True), but turned 180 degrees its body box (-2.36, -2.11)-(3.95, 2.8) mm "
        "lands at (-1.95, -2.8)-(4.36, 2.11) mm, not on itself"
    ], n


@pytest.mark.parametrize(
    "pins, kind, prefix, why",
    [
        ({"K": ("1",), "A": ("2",)}, "generic", "U", "its pin K is a cathode"),
        ({"+": ("2",), "-": ("1",)}, "generic", "C", "its pin + is the +"),
        ({"1": ("1",), "2": ("2",)}, "generic", "D", "it is a diode (prefix D)"),
        ({"1": ("1",), "2": ("2",)}, "led", "LED", "it is a diode (kind led)"),
    ],
)
def test_a_polarised_part_declared_symmetric_is_a_fact_and_keeps_its_mark(pins, kind, prefix, why):
    n = need(_op("X1", (0, 0, 0), _led_pads(), pins=pins, body=(-0.8, -0.4, 0.8, 0.4), kind=kind, prefix=prefix, symmetric=(180,)))
    assert n["need"] == "required" and n["false"] == [f"its part.py declares it its own turned self (symmetric=(180,)), but {why}"], n


def test_a_square_four_pad_switch_is_its_own_turned_self_only_at_the_turns_declared():
    """Its pin 1's two pads join inside it, as do pin 2's: turned 180 degrees it is the same switch, turned 90 a pad of
    pin 1 sits on pin 2's land. `symmetric=(180,)` says so; the 90-degree turns stay wrong."""
    sw = [_pad("1", -3.0, -3.0, 1.0, 1.0), _pad("1", 3.0, -3.0, 1.0, 1.0), _pad("2", -3.0, 3.0, 1.0, 1.0), _pad("2", 3.0, 3.0, 1.0, 1.0)]
    pins = {"P1": ("1",), "P2": ("2",)}
    body = (-3.0, -3.0, 3.0, 3.0)
    n = need(_op("SW1", (0, 0, 0), sw, pins=pins, body=body, kind="ic", prefix="SW", symmetric=(180,)))
    assert n["fits"] == [90, 180, 270] and n["same"] == [180] and [d for d, _m in n["wrong"]] == [90, 270] and n["need"] == "required", n
    # Each pad once: a pin's two pads sharing a number land as one pad does.
    assert n["held"] == [(180, [("1", "P1", "2", "P2"), ("2", "P2", "1", "P1")])], n["held"]
    assert need(_op("SW1", (0, 0, 0), sw, pins=pins, body=body, kind="ic", prefix="SW", symmetric=(90, 180, 270)))["need"] == "none"


def test_part_kw_carries_the_declaration_every_caller_judges_g1_by():
    from types import SimpleNamespace

    from pcbc.model import Pin
    from pcbc.orient import part_kw

    part = SimpleNamespace(pins={k: Pin(k, v) for k, v in P_PINS.items()}, kind="th", prefix="J", symmetric=(90, 180, 270))
    kw = part_kw(SimpleNamespace(part=part))
    assert kw["symmetric"] == (90, 180, 270)
    assert need(_op("J1", (0, 0, 0), _hdr(6), body=PLAIN_BODY, **kw))["need"] == "none"


def test_an_ic_whose_pads_fit_turned_needs_a_dot_one_that_fits_one_way_gets_an_optional_one():
    ic = _op("U1", (0, 0, 0), _sot23_6(), pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8))
    n = need(ic)
    assert (n["need"], n["shape"], n["pad"]) == ("required", "dot", "1") and n["wrong"][0][0] == 180
    sot3 = [_pad("1", -0.95, 1.1, 0.6, 0.7), _pad("2", 0.95, 1.1, 0.6, 0.7), _pad("3", 0.0, -1.1, 0.6, 0.7)]
    q = _op("Q1", (0, 0, 0), sot3, pins={"G": ("1",), "S": ("2",), "D": ("3",)}, body=(-1.45, -0.65, 1.45, 0.65), prefix="Q")
    assert need(q)["need"] == "optional"
    # A connector whose pads fit one way only needs none (the USB-C).
    j = _op("J1", (0, 0, 0), sot3, pins={"A": ("1",), "B": ("2",), "C": ("3",)}, body=(-1.45, -0.65, 1.45, 0.65), prefix="J")
    assert need(j)["need"] == "none"


ESP32_C3_MINI = Path(__file__).resolve().parent.parent / "components/ESPRESSIF/ESP32-C3-MINI-1-N4/WIFIM-SMD_ESP32-C3-MINI-1.kicad_mod"
ESP32_GND = ("1", "2", "11", "14", "36", "37", "38", "39", "40", "41", "42", "43", "44", "45", "46", "47", "48", "49", "50", "51", "52", "53")


def test_the_esp32_c3_minis_land_fits_turned_180_degrees_so_it_needs_a_pin_1_dot():
    """refute r3 (marks): G1 called the fetched ESP32-C3-MINI-1 land (C2838502) "fits one way only", so U1 of c3_usb and
    node got no mark. Turned 180 degrees every one of its 61 lands sits on a land: the perimeter rows on each other, the
    corner pegs on each other, and the chamfered pin-1 ground land (a 1.45 mm square outline stroked 0.1 mm, 1.55 mm of
    copper) on the plain 1.45 mm ground land opposite. The module's terminal is the outline, so pad 1 (GND) then sits on
    pad 25: the part needs its pin-1 dot."""
    from pcbc.orient import body_box, fit
    from pcbc.pads import pad_specs

    text = ESP32_C3_MINI.read_text()
    specs = list(pad_specs(text))
    pins = {"GND": ESP32_GND, **{f"P{i}": (str(i),) for i in range(1, 54) if str(i) not in ESP32_GND}}
    op = _op("U1", (0, 0, 0), specs, pins=pins, body=body_box(text))
    chamfered = [i for i, p in enumerate(op["pads"]) if p["shape"] == "custom"]
    assert len(chamfered) == 1 and op["pads"][chamfered[0]]["w"] == pytest.approx(1.55, abs=1e-4)
    assert (op["pads"][chamfered[0]]["fw"], op["pads"][chamfered[0]]["fh"]) == pytest.approx((1.45, 1.45), abs=1e-4)
    assert [fit(op["pads"], d) is not None for d in (90, 180, 270)] == [False, True, False]
    onto = dict(fit(op["pads"], 180))[chamfered[0]]
    assert (op["pads"][onto]["num"], op["pads"][onto]["shape"], op["pads"][onto]["w"]) == ("49", "rect", 1.45)
    n = need(op)
    assert (n["need"], n["shape"], n["pad"], n["pin"]) == ("required", "dot", "1", "GND")
    assert [d for d, _moved in n["wrong"]] == [180] and ("1", "GND", "25", "P25") in n["wrong"][0][1]


# ------------------------------------------------------------------ the plan


def _plan(*parts_and_silk, board=(0.0, 0.0, 30.0, 30.0)):
    """`silk_plan` over (op, library world shapes) pairs, as the place stage runs it."""
    parts = []
    for op, shapes in parts_and_silk:
        pads = [b for b in (pad_box(sp, op["at"]) for sp in op["_specs"]) if b is not None]
        parts.append(silk_part(op["ref"], op["at"], op["body"], shapes, pads, orient=op))
    return silk_plan(parts, board, LIMITS)


def _with(op, specs):
    op["_specs"] = specs
    return op


def _circle(cx, cy, r, w=0.3, fill=False, uid="c"):
    import math

    pts = tuple((cx + r * math.cos(2 * math.pi * k / 32), cy + r * math.sin(2 * math.pi * k / 32)) for k in range(32))
    return {"tag": "fp_circle", "index": 0, "width": w, "fill": fill, "pts": pts, "closed": True, "span": (0, 0), "uuid": uid}


def test_an_led_gets_one_cathode_bar_past_its_cathode_clear_of_every_opening():
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 0.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    decisions, report = _plan((op, []))
    assert report["orient_errors"] == []
    (m,) = report["orient_marks"]
    assert (m["ref"], m["pad"], m["shape"], m["prim"]["kind"]) == ("D1", "1", "bar", "gr_poly") and m["prim"]["fill"] is True
    ink = prim_ink(m["prim"])
    xs = [p[0] for p in ink["pts"]]
    cathode, anode = (pad_box(sp, op["at"]) for sp in specs)
    # Past the cathode's outer end (left), across the pad's whole width, clear of both openings.
    assert max(xs) + ink["hw"] < cathode[0]
    assert dist(ink, box_ink(cathode)) >= LIMITS["clearance_mm"] - 1e-6
    assert dist(ink, box_ink(anode)) - dist(ink, box_ink(cathode)) >= MARGIN_MM
    ys = [p[1] for p in ink["pts"]]
    assert min(ys) - ink["hw"] <= cathode[1] and max(ys) + ink["hw"] >= cathode[3]
    assert [r["verdict"] for r in report["orient"]] == ["generated"]


def test_a_good_library_dot_is_kept_and_nothing_is_generated():
    specs = _sot23_6()
    # EasyEDA's outside dot: past pin 1 along the row, 0.15 mm from its pad.
    lib = _circle(-0.95 - 0.3 - 0.15 - 0.3, 1.2, 0.15, w=0.3)  # the footprint's own frame
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    _dec, report = _plan((op, [lib]))
    assert report["orient_marks"] == [] and [r["verdict"] for r in report["orient"]] == ["kept"], report["orient"]


def test_a_mark_under_the_body_is_not_the_parts_mark():
    """G4: a dot under the package by pin 1 is hidden once the part is placed; it stays printed (it names pin 1) but a
    visible one is generated."""
    specs = _sot23_6()
    lib = _circle(-0.95, 0.45, 0.15, w=0.3)
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    decisions, report = _plan((op, [lib]))
    assert decisions["U1"]["trim"].get(0, {}).get("pieces") != [] and [r["verdict"] for r in report["orient"]] == ["generated"], report["orient"]
    ink = prim_ink(report["orient_marks"][0]["prim"])
    body = (10.0 - 1.45, 10.0 - 0.8, 10.0 + 1.45, 10.0 + 0.8)
    assert dist(ink, box_ink(body)) >= 0.0


def test_a_dot_on_the_axis_between_the_rows_names_no_pin_and_is_left_out():
    """G5, ambiguity 9: a dot past the end of the part on the axis between its rows is as near pin 6 as pin 1. A dot says
    only "the pin nearest me", so one that names no pin is not printed (the fact says so: node's BME280 vent dot, ds2's
    under-body dimple dot), and a dot that names pin 1 is generated."""
    specs = _sot23_6()
    lib = _circle(-1.95, 0.0, 0.15, w=0.3)
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    decisions, report = _plan((op, [lib]))
    assert decisions["U1"]["trim"][0]["pieces"] == [] and [r["verdict"] for r in report["orient"]] == ["generated"], report["orient"]
    fact = next(n for n in report["notes"] if "silkscreen mark not printed" in n)
    assert fact == "U1: silkscreen mark not printed: the library's circle 0.60 mm across (line 0.3 mm) mark names no pin: pads 1 and 6 are 0.80 and 0.80 mm from it (G5: 0.2 mm nearer one)", fact


def test_a_library_mark_naming_another_pin_is_left_out_with_its_fact_and_a_dot_is_generated_at_pin_1():
    """node's BME280: the library's only outside dot sits at pad 5's corner."""
    specs = _sot23_6()
    lib = _circle(0.95 + 0.3 + 0.15 + 0.3, -1.2, 0.15, w=0.3, uid="bad")  # beside pad 4, the footprint's own frame
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    decisions, report = _plan((op, [lib]))
    assert decisions["U1"]["trim"][0]["pieces"] == []
    fact = next(n for n in report["notes"] if "silkscreen mark not printed" in n)
    assert fact.startswith("U1: silkscreen mark not printed: the library's circle 0.60 mm across (line 0.3 mm) mark is nearest pad 4") and "pin 1 is pad 1" in fact
    (m,) = report["orient_marks"]
    assert m["pad"] == "1"
    ink = prim_ink(m["prim"])
    pads = {sp.num: pad_box(sp, op["at"]) for sp in specs}
    d = sorted((dist(ink, box_ink(b)), num) for num, b in pads.items())
    assert d[0][1] == "1" and d[1][0] - d[0][0] >= MARGIN_MM - 1e-9
    assert 2 * ink["disc"][2] >= DOT_MIN - 1e-9


def test_no_legal_spot_is_a_fact_naming_the_part_the_pad_and_what_blocked_every_spot():
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 0.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    # A neighbour's pads hard against the cathode end, and the board edge 0.3 mm beyond them.
    wall = [_pad(str(i + 1), 0.0, -1.0 + 0.5 * i, 0.4, 0.4) for i in range(5)]
    nb = _with(_op("R9", (8.55, 10.0, 0.0), wall, pins={str(i + 1): (str(i + 1),) for i in range(5)}, body=None, kind="generic", prefix="R"), wall)
    _dec, report = _plan((op, []), (nb, []), board=(8.05, 0.0, 30.0, 30.0))
    (err,) = report["orient_errors"]
    assert err.startswith("D1: no orientation mark: its pads fit turned 180 degrees pad 1 (K) lands on pad 2 (A)")
    assert "so the fab needs a cathode bar at pad 1 (K)" in err and "R9." in err and "spots" in err
    assert "should" not in err and "try" not in err  # docs/direction.md §7b: facts, no proposal
    assert report["orient_marks"] == []


def test_a_core_drawing_that_is_a_good_mark_is_the_parts_mark():
    specs = _sot23_6()
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    core = _circle(10.0 - 0.95 - 0.3 - 0.2 - 0.25, 10.0 + 1.2, 0.175, w=0.15, fill=True, uid="core")
    core["bbox"] = (core["pts"][16][0] - 0.075, 10.0 + 1.2 - 0.25, core["pts"][0][0] + 0.075, 10.0 + 1.2 + 0.25)
    parts = [silk_part("U1", op["at"], op["body"], [], [pad_box(sp, op["at"]) for sp in specs], orient=op)]
    _dec, report = silk_plan(parts, (0.0, 0.0, 30.0, 30.0), LIMITS, [("layout.core.py:3", core)])
    assert report["orient_marks"] == [] and report["orient"][0]["mark"].startswith("layout.core.py:3")


def test_a_core_drawing_naming_another_pin_fails():
    specs = _sot23_6()
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    core = _circle(10.0 + 0.95 + 0.3 + 0.2 + 0.25, 10.0 - 1.2, 0.175, w=0.15, fill=True, uid="core")
    core["bbox"] = (0, 0, 0, 0)
    parts = [silk_part("U1", op["at"], op["body"], [], [pad_box(sp, op["at"]) for sp in specs], orient=op)]
    _dec, report = silk_plan(parts, (0.0, 0.0, 30.0, 30.0), LIMITS, [("layout.core.py:7", core)])
    assert any(e.startswith("layout.core.py:7: a ") and "is nearest its pad 4" in e for e in report["orient_errors"]), report["orient_errors"]


def test_the_plan_reads_no_board_text_and_is_deterministic():
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 90.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    a = _plan((op, []))[1]["orient_marks"]
    b = _plan((op, []))[1]["orient_marks"]
    assert a == b and len(a) == 1
    # Turned 90 degrees, the bar turns with the part: past the cathode, which now sits below... or above the anode.
    ink = prim_ink(a[0]["prim"])
    cath = pad_box(specs[0], op["at"])
    assert dist(ink, box_ink(cath)) < dist(ink, box_ink(pad_box(specs[1], op["at"])))


# ------------------------------------------------------------------ the examples, placed


def _place(tmp_path: Path, name: str):
    from pcbc.language import load_board
    from pcbc.place_native import place

    dst = tmp_path / name
    shutil.copytree(EXAMPLES / name, dst, ignore=shutil.ignore_patterns("layout"))
    design = load_board(dst / f"{name}.py")
    return design, place(design, name=name)


def test_node_bme280_gets_its_pin_1_dot_and_loses_the_librarys_pad_5_dot(tmp_path: Path):
    from pcbc.place_native import emitted_text

    design, pl = _place(tmp_path, "node")
    assert pl.error is None, pl.error
    marks = {g.f["uuid"]: g for g in pl.marks}
    u4 = [g for g in pl.marks if g.kind == "gr_circle" and _owner(pl, g) == ("U4", "1")]
    assert len(u4) == 1, [(g.kind, _owner(pl, g)) for g in marks.values()]
    u4 = [n for n in pl.notes if n.startswith("U4: silkscreen mark not printed: the library's circle")]
    # The library's only outside dot (at pad 5's corner) and the 0.60 mm vent dot on the pin 4/5 edge both sit nearer a
    # pull-up's pad than any of U4's: each names another part's pin, so neither prints (refute:fab 2026-10-08).
    assert any("0.21 mm across" in n and "U4.5" in n and "R_SCL" in n and "another part's pin" in n for n in u4), u4
    assert any("0.60 mm across" in n and "R_SDA" in n and "another part's pin" in n for n in u4), u4
    # The emitted (place-only) board judged again: every part that needs a mark has one, none names another pin.
    got = check_text(emitted_text(design, pl, name="node"), design, LIMITS, board=pl.job.outline)
    assert got["fails"] == [], got["fails"]
    verdicts = {r["ref"]: (r["need"], r["verdict"]) for r in got["rows"]}
    for ref in ("D1", "U3", "U4", "J_LOAD"):
        assert verdicts[ref] == ("required", "printed"), (ref, got["rows"])
    # The fetched ESP32-C3-MINI land (C2838502) fits turned 180 degrees, so its pin-1 dot is required, and printed: the
    # generated 0.40 mm dot 0.325 mm from pad 1's opening, U1 nearer it than any other part by 0.201 mm (U1's distance its
    # body's edge, pad 1 being under the body; C_MCU_HF.2's opening 0.201 mm away), measured 2026-10-19 on dev-next 4a4f429.
    assert verdicts["U1"] == ("required", "printed"), got["rows"]
    u1 = next(r for r in got["rows"] if r["ref"] == "U1")
    assert u1["pad"] == "1" and u1["mark"].startswith("board drawing") and "filled circle 0.40 mm" in u1["mark"], u1
    # U2's (AP2112K, C51118) library dot is an fp_arc closed by its stroke: a dot, read against every pad. It prints
    # nearer C_VBUS.1 than U2's pin 1, so it is left out, not kept as U2's mark (refute r3, parts-ds2).
    u2 = [n for n in pl.notes if n.startswith("U2: silkscreen mark not printed: the library's closed arc")]
    assert len(u2) == 1 and "nearer C_VBUS.1 (" in u2[0] and "it names another part's pin" in u2[0], [n for n in pl.notes if n.startswith("U2")]
    assert verdicts["U2"] == ("optional", "none"), got["rows"]
    assert not any(n.startswith("U1: no pin-1 dot printed") for n in pl.notes), [n for n in pl.notes if n.startswith("U1")]


def _owner(pl, g):
    """The (part, pad) nearest a generated mark."""
    from pcbc.orient import prim_ink as pi
    from pcbc.silk import pad_box as pb

    prim = {"kind": g.kind, **g.f}
    ink = pi(prim)
    best = None
    for pf in pl.feet:
        at = (pf.at[0], pf.at[1], pf.rot)
        for sp in pf.lib.pads:
            b = pb(sp, at)
            if b is None or not sp.num:
                continue
            d = dist(ink, box_ink(b))
            if best is None or d < best[0]:
                best = (d, pf.ref, sp.num)
    return best[1:]


@pytest.mark.parametrize("name, need_marks", [("blinky", {"D1"}), ("buck", {"J_IN", "J_OUT", "U1"}), ("c3_usb", {"D1", "U1", "U3"})])
def test_every_required_part_of_the_examples_is_marked_on_the_placed_board(tmp_path: Path, name: str, need_marks: set):
    from pcbc.place_native import emitted_text

    design, pl = _place(tmp_path, name)
    assert pl.error is None, pl.error
    got = check_text(emitted_text(design, pl, name=name), design, LIMITS, board=pl.job.outline)
    assert got["fails"] == [], got["fails"]
    required = {r["ref"] for r in got["rows"] if r["need"] == "required"}
    assert required == need_marks and all(r["verdict"] == "printed" for r in got["rows"] if r["need"] == "required"), got["rows"]


# ------------------------------------------------------------------ the emitted board, judged (mutations)


@pytest.fixture(scope="module")
def blinky_built(tmp_path_factory):
    from pcbc.build import build_job

    work = tmp_path_factory.mktemp("orient_blinky")
    dst = work / "blinky"
    shutil.copytree(EXAMPLES / "blinky", dst, ignore=shutil.ignore_patterns("layout"))
    res = build_job(dst / "blinky.py", force=True)
    return dst, res


@pytest.mark.kicad
def test_the_generated_bar_is_a_gen_line_and_the_built_board_passes_the_gate(blinky_built):
    dst, res = blinky_built
    route = next(s for s in res["steps"] if s.get("stage") == "route")
    assert route["orientation"]["fails"] == [] and route["orientation"]["rows"][0]["ref"] == "D1"
    assert route["orientation"]["silk_mask"] == []
    gen = (dst / "layout" / "blinky" / "routed" / "layout.gen.py").read_text()
    lines = [ln for ln in gen.splitlines() if ln.startswith("Poly(") and 'layer="F.SilkS"' in ln]
    assert len(lines) == 1 and "fill=True" in lines[0]
    notes = (dst / "layout" / "blinky" / "fab" / "FAB_NOTES.md").read_text()
    assert "### Orientation marks" in notes and "- D1: orientation marked (required)" in notes
    assert "- All silkscreen ink, marks and text, is the fab's clearance or more from every mask opening" in notes


@pytest.mark.kicad
def test_fab_registers_blinkys_led_on_jlcs_footprint(blinky_built):
    """docs/direction.md §4c/§4d: the CPL gives each part's rotation in JLC's own footprint's frame. blinky's LED is the
    KT-0603R LCSC/EasyEDA pair (C2286), so its footprint is JLC's own and its rotation is KiCad's, registered when
    board.py loaded. R1, its own turned self, keeps KiCad's rotation, with the fact in the notes."""
    dst, res = blinky_built
    assert res.get("error") is None, res.get("error")
    notes = (dst / "layout" / "blinky" / "fab" / "FAB_NOTES.md").read_text()
    assert "## Placement (CPL)" in notes
    assert "- D1 (C2286): rotation 90, KiCad's: the board footprint is JLC's own for C2286 (its LCSC Part)" in notes, notes
    assert "- R1 (C21190): CPL rotation not registered: no JLC footprint for C21190 on disk" in notes and "turned 180 degrees the part is itself" in notes
    assert any(line.startswith("D1,") for line in (dst / "layout" / "blinky" / "fab" / "cpl.csv").read_text().splitlines())


@pytest.mark.kicad
def test_a_mark_moved_to_the_anode_or_deleted_fails_the_emitted_board_check(blinky_built):
    from pcbc.language import load_board

    dst, res = blinky_built
    text = (dst / "layout" / "blinky" / "routed" / "layout.kicad_pcb").read_text()
    design = load_board(dst / "blinky.py")
    assert check_text(text, design, LIMITS)["fails"] == []
    j = text.index("(gr_poly")
    end = j
    depth = 0
    for k in range(j, len(text)):
        depth += {"(": 1, ")": -1}.get(text[k], 0)
        if depth == 0:
            end = k + 1
            break
    poly = text[j:end]
    gone = check_text(text[:j] + text[end:], design, LIMITS)["fails"]
    assert len(gone) == 1 and gone[0].startswith("D1: no orientation mark printed: no cathode mark at pad 2"), gone
    # Mirrored about the part's centre along its pads' axis (D1 sits at 90 degrees: the axis is y): the same bar, past
    # the anode.
    from pcbc.sexp import board_footprint_spans, footprint_at, footprint_reference

    cx, cy, rot = next(footprint_at(text[a:b]) for a, b in board_footprint_spans(text) if footprint_reference(text[a:b]) == "D1")
    if round(rot) % 180 == 90:
        moved = re.sub(r"\(xy ([-0-9.]+) ([-0-9.]+)\)", lambda q: f"(xy {q.group(1)} {2 * cy - float(q.group(2)):.4f})", poly)
    else:
        moved = re.sub(r"\(xy ([-0-9.]+) ([-0-9.]+)\)", lambda q: f"(xy {2 * cx - float(q.group(1)):.4f} {q.group(2)})", poly)
    assert moved != poly
    fails = check_text(text[:j] + moved + text[end:], design, LIMITS)["fails"]
    assert any("is nearest its pad 1" in f for f in fails), fails


@pytest.mark.kicad
def test_a_core_mark_naming_the_anode_fails_the_build(tmp_path: Path):
    from pcbc.build import build_job

    dst = tmp_path / "blinky"
    shutil.copytree(EXAMPLES / "blinky", dst, ignore=shutil.ignore_patterns("layout"))
    from pcbc.sexp import board_footprint_spans, footprint_reference
    from pcbc.silk import drawings

    def d1_silk(board: Path) -> list:
        t = board.read_text()
        return next(drawings(t[a:b], "F.SilkS") for a, b in board_footprint_spans(t) if footprint_reference(t[a:b]) == "D1")

    first = build_job(dst / "blinky.py", upto="route", force=True)
    assert first.get("error") is None, first.get("error")
    gen = (dst / "layout" / "blinky" / "routed" / "layout.gen.py").read_text()
    generated = d1_silk(dst / "layout" / "blinky" / "routed" / "layout.kicad_pcb")
    line = next(ln for ln in gen.splitlines() if ln.startswith("Poly(") and 'layer="F.SilkS"' in ln)
    # The gen line copied verbatim into layout.core.py is a lock: the build keeps it and generates no other.
    core = dst / "layout.core.py"
    core.write_text(core.read_text() + "\n" + line + "\n")
    again = build_job(dst / "blinky.py", upto="route", force=True)
    assert again.get("error") is None, again.get("error")
    gen2 = (dst / "layout" / "blinky" / "routed" / "layout.gen.py").read_text()
    assert not [ln for ln in gen2.splitlines() if ln.startswith("Poly(") and 'layer="F.SilkS"' in ln]
    # Locked, the bar keeps the board it was generated on: the bar sits 0.90 mm past pad 2, clear of KT-0603R's
    # chamfered box (§4c, round 3), so the library's outline prints on both boards, the same strokes.
    assert generated and d1_silk(dst / "layout" / "blinky" / "routed" / "layout.kicad_pcb") == generated
    # The same line moved past the anode names the wrong pin: refused, naming the line. D1 sits at 90 degrees, so its
    # pads' axis is y.
    pts = [tuple(map(float, p)) for p in re.findall(r"\(([-0-9.]+), ([-0-9.]+)\)", line.split("width=")[0])]
    cy = sum(p[1] for p in pts) / len(pts)
    d1 = next(ln for ln in gen.splitlines() if ln.startswith('Place("D1"'))
    assert "rot=90.0" in d1, d1
    py = float(re.search(r"at=\([-0-9.]+, ([-0-9.]+)\)", d1).group(1))
    flipped = re.sub(r"\(([-0-9.]+), ([-0-9.]+)\)", lambda q: f"({q.group(1)}, {2 * py - float(q.group(2)):.4f})", line.split("width=")[0]) + "width=" + line.split("width=", 1)[1]
    assert abs(2 * py - cy - cy) > 1.0
    core.write_text(core.read_text().replace(line, flipped))
    bad = build_job(dst / "blinky.py", upto="route", force=True)
    assert not bad.get("ok")
    assert "orientation: layout.core.py:" in bad["error"] and "of D1 is nearest its pad 1" in bad["error"], bad["error"]


@pytest.mark.kicad
def test_the_route_gate_judges_the_emitted_board_not_the_plan(tmp_path: Path, monkeypatch):
    """An emitter that loses the generated mark (the plan believed it placed) is caught on the emitted board."""
    import pcbc.place_native as pn
    from pcbc.build import build_job

    dst = tmp_path / "blinky"
    shutil.copytree(EXAMPLES / "blinky", dst, ignore=shutil.ignore_patterns("layout"))
    monkeypatch.setattr(pn, "mark_graphics", lambda marks, name: [])
    res = build_job(dst / "blinky.py", upto="route", force=True)
    assert not res.get("ok")
    assert res["error"].startswith("a part's orientation is not marked on the silkscreen: D1: no orientation mark printed: no cathode mark at pad 2"), res["error"]


# ------------------------------------------------------------------ round 2: G2-G5 on a layout.core.py mark, each rule by itself


def _dot(cx: float, cy: float, D: float):
    """A filled board dot `D` across (a `layout.core.py` Circle on F.SilkS, 0.15 mm stroke), as a world silk shape."""
    import math

    from pcbc.orient import graphic_shape

    r = D / 2 - 0.075
    pts = tuple((cx + r * math.cos(2 * math.pi * k / 32), cy + r * math.sin(2 * math.pi * k / 32)) for k in range(32))
    return graphic_shape("fp_circle", pts, 0.15, True)


def _u1_with_core(core, board=(0.0, 0.0, 30.0, 30.0), extra=()):
    """U1 (SOT-23-6 at 10, 10: pad 1's opening x 8.75-9.35, y 10.85-11.55) with one layout.core.py drawing."""
    specs = _sot23_6()
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    parts = [silk_part("U1", op["at"], op["body"], [], [pad_box(sp, op["at"]) for sp in specs], orient=op)]
    for o in extra:
        parts.append(silk_part(o["ref"], o["at"], o["body"], [], [pad_box(sp, o["at"]) for sp in o["_specs"]], orient=o))
    return silk_plan(parts, board, LIMITS, [("layout.core.py:3", core)])[1]


def test_a_good_core_dot_0_2_mm_past_pin_1_is_the_parts_mark():
    report = _u1_with_core(_dot(8.75 - 0.2 - 0.25, 11.2, 0.5))
    assert report["orient_errors"] == [] and report["orient_marks"] == []
    assert report["orient"][0]["verdict"] == "kept" and report["orient"][0]["mark"].startswith("layout.core.py:3")


@pytest.mark.parametrize(
    "where, rule",
    [
        # 0.05 mm from pad 1's opening: G3, the fab's clearance to a mask opening.
        ((8.75 - 0.05 - 0.25, 11.2, 0.5, (0.0, 0.0, 30.0, 30.0)), "0.05 mm from U1.1's opening (G3: 0.15 mm)"),
        # 0.36 mm across: G2 (0.40 mm), which a 0.30 mm floor would let by.
        ((8.75 - 0.2 - 0.18, 11.2, 0.36, (0.0, 0.0, 30.0, 30.0)), "0.36 mm across (G2: 0.15 mm strokes, 0.4 mm across)"),
        # inside the board edge by less than the fab's clearance: G3.
        ((8.75 - 0.2 - 0.25, 11.2, 0.5, (8.0, 0.0, 30.0, 30.0)), "within 0.15 mm of the board edge (G3)"),
        # 1.5 mm from pad 1: G5's reach (1.0 mm), which a 3.0 mm reach would let by.
        ((8.75 - 1.5 - 0.25, 11.2, 0.5, (0.0, 0.0, 30.0, 30.0)), "1.50 mm from U1.1's opening (G5: 1 mm)"),
    ],
)
def test_a_core_mark_that_names_pin_1_but_breaks_a_rule_fails_naming_the_rule_and_nothing_is_generated(where, rule):
    """refute-rules 2026-10-08: such a line was ignored in silence — a second mark generated beside it, or an id clash. Now
    the build fails on the rule the line breaks, and no mark is generated next to it."""
    cx, cy, D, board = where
    report = _u1_with_core(_dot(cx, cy, D), board=board)
    (err,) = report["orient_errors"]
    assert err.startswith("layout.core.py:3: a filled circle") and "mark of U1 at pad 1 (pin 1) breaks" in err and rule in err, err
    assert report["orient_marks"] == [] and report["orient"][0]["verdict"] == "failed"


def _xh(ref, at):
    from pcbc.pads import pad_specs

    mod = (EXAMPLES / "buck" / "components" / "JST" / "B2B-XH-A" / "CONN-TH_B2B-XH-A-LF-SN.kicad_mod").read_text()
    from pcbc.orient import body_box

    specs = list(pad_specs(mod))
    return _with(_op(ref, at, specs, pins={"1": ("1",), "2": ("2",)}, body=body_box(mod), kind="th", prefix="J"), specs)


def test_a_mark_by_a_housing_belongs_to_it_however_far_its_pad_is():
    """A JST XH's pins sit under its housing, so its mark is read from the housing's edge (G5). A dot 0.43 mm off the
    housing's corner is 3.65 mm from pad 1's opening and 1.9 mm from a resistor's: it is the XH's (refute-rules: a 3 mm
    reach made a moved, locked J_IN dot no one's, and a second dot was generated or the ids clashed)."""
    j = _xh("J9", (20.0, 20.0, 0.0))
    r = _with(_op("R9", (24.275, 13.3, 0.0), _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="R"), _led_pads())
    parts = [silk_part(o["ref"], o["at"], o["body"], [], [pad_box(sp, o["at"]) for sp in o["_specs"]], orient=o) for o in (j, r)]
    dot = _dot(24.275, 16.025, 0.7)
    report = silk_plan(parts, (0.0, 0.0, 40.0, 40.0), LIMITS, [("layout.core.py:9", dot)])[1]
    assert report["orient_errors"] == [] and report["orient_marks"] == [], (report["orient_errors"], report["orient_marks"])
    (row,) = report["orient"]
    assert row["ref"] == "J9" and row["verdict"] == "kept" and row["mark"].startswith("layout.core.py:9"), row
    # Measured: the dot's own pad is far; it is the housing it sits by.
    ink = prim_ink({"kind": "gr_circle", "center": (24.275, 16.025), "end": (24.275 + 0.275, 16.025), "width": 0.15})
    assert dist(ink, box_ink(pad_box(j["_specs"][0], j["at"]))) > 3.0


def test_a_dot_by_a_resistor_is_not_an_leds_mark():
    """refute-rules 2026-10-08: a 0.40 mm core dot 0.33 mm from R1's pad and 1.6 mm from D1 was judged D1's mark naming its
    anode and failed the build with a false fact. It is R1's silk (R1 takes no mark): no error, and D1 gets its bar."""
    led = _with(_op("D1", (10.0, 10.0, 0.0), _led_pads(), pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), _led_pads())
    r1 = _with(_op("R1", (13.0, 10.0, 0.0), _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="R"), _led_pads())
    parts = [silk_part(o["ref"], o["at"], o["body"], [], [pad_box(sp, o["at"]) for sp in o["_specs"]], orient=o) for o in (led, r1)]
    report = silk_plan(parts, (0.0, 0.0, 30.0, 30.0), LIMITS, [("layout.core.py:5", _dot(13.0, 9.125, 0.4))])[1]
    assert report["orient_errors"] == [], report["orient_errors"]
    (m,) = report["orient_marks"]
    assert (m["ref"], m["pad"], m["shape"]) == ("D1", "1", "bar")


def test_a_library_dot_nearer_another_parts_pad_is_left_out_and_the_generated_dot_names_its_own_pin():
    """refute:fab 2026-10-08: dots that sat nearer a resistor's pad than their own pin 1. A dot says "the pin nearest me",
    read against every pad on the board."""
    specs = _sot23_6()
    lib = _circle(-0.95 - 0.3 - 0.15 - 0.3, 1.2, 0.15, w=0.3)  # EasyEDA's outside dot, 0.15 mm past pad 1
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    r9 = _with(_op("R9", (7.325, 11.2, 90.0), _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="R"), _led_pads())
    decisions, report = _plan((op, [lib]), (r9, []))
    assert decisions["U1"]["trim"][0]["pieces"] == []
    fact = next(n for n in report["notes"] if n.startswith("U1: silkscreen mark not printed"))
    assert "mark names no part: R9.1 (" in fact and "as near as U1's nearest pad, U1.1 (" in fact and fact.endswith("(G5)"), fact
    (m,) = report["orient_marks"]
    ink = prim_ink(m["prim"])
    every = sorted((dist(ink, box_ink(pad_box(sp, o["at"]))), o["ref"], sp.num) for o in (op, r9) for sp in o["_specs"])
    assert every[0][1:] == ("U1", "1") and every[1][0] - every[0][0] >= MARGIN_MM - 1e-9, every[:3]


def _lib_drawing(sexpr: str) -> dict:
    """One library F.SilkS drawing as `silk.drawings` reads it from a footprint's text."""
    from pcbc.silk import drawings

    (d,) = drawings(f'(footprint "X"\n{sexpr}\n)', "F.SilkS")
    return d


def _ngon(cx, cy, r, n, w, fill):
    xy = " ".join(f"(xy {cx + r * math.cos(2 * math.pi * k / n):.5f} {cy + r * math.sin(2 * math.pi * k / n):.5f})" for k in range(n))
    return f'(fp_poly (pts {xy}) (stroke (width {w}) (type solid)) (fill {"yes" if fill else "no"}) (layer "F.SilkS"))'


_CX, _CY = -0.95 - 0.3 - 0.15 - 0.3, 1.2  # EasyEDA's outside dot spot past pad 1 (the test above), the footprint's frame
_ARC_GAP = (_CX + 0.15 * math.cos(math.radians(91.1)), _CY + 0.15 * math.sin(math.radians(91.1)))
DOT_SHAPES = {
    "circle": f'(fp_circle (center {_CX} {_CY}) (end {_CX + 0.15} {_CY}) (stroke (width 0.3) (type solid)) (fill no) (layer "F.SilkS"))',
    # C51118 (AP2112K) draws its pin-1 dot so: an arc whose end sits 0.0025 mm off its start, its mid across the circle.
    "closed arc": f'(fp_arc (start {_ARC_GAP[0]:.6f} {_ARC_GAP[1]:.6f}) (mid {_CX} {_CY - 0.15}) (end {_CX} {_CY + 0.15}) (stroke (width 0.3) (type solid)) (layer "F.SilkS"))',
    # KiCad's 360-degree arc: the end on the start (`CalcArcCenter`: the centre halfway to the mid).
    "360 arc": f'(fp_arc (start {_CX} {_CY + 0.15}) (mid {_CX} {_CY - 0.15}) (end {_CX} {_CY + 0.15}) (stroke (width 0.3) (type solid)) (layer "F.SilkS"))',
    "round polygon": _ngon(_CX, _CY, 0.15, 16, 0.3, False),
    # Unstroked, as EasyEDA fills a region (the silk pass widens it to the fab's line and moves it clear of R9's pad).
    "filled round polygon": _ngon(_CX, _CY, 0.3, 24, 0.0, True),
}


@pytest.mark.parametrize("shape", sorted(DOT_SHAPES))
def test_a_library_dot_drawn_as_any_shape_is_read_against_every_pad(shape: str):
    """refute r3 (parts-ds2): node U2's (AP2112K, C51118) pin-1 dot is an `fp_arc` whose end sits on its start, so it was
    read as a directional mark, against the parts that take a mark only, and kept as U2's mark though it sat nearer
    C_VBUS.1 than U2's pin 1. A dot is a dot whatever the library draws it with: the same spot as the circle test above,
    drawn as a circle, a closed arc, KiCad's 360-degree arc, a round polygon and a filled one, is left out alike."""
    specs = _sot23_6()
    lib = _lib_drawing(DOT_SHAPES[shape])
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    r9 = _with(_op("R9", (7.325, 11.2, 90.0), _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="R"), _led_pads())
    decisions, report = _plan((op, [lib]), (r9, []))
    assert decisions["U1"]["trim"][0]["pieces"] == [], (shape, decisions["U1"]["trim"])
    fact = next((n for n in report["notes"] if n.startswith("U1: silkscreen mark not printed")), None)
    assert fact is not None and "mark names no part: R9." in fact and "as near as U1's nearest pad, U1.1 (" in fact, (shape, report["notes"])
    assert [r["verdict"] for r in report["orient"] if r["ref"] == "U1"] == ["generated"], report["orient"]
    # With R9 away the same drawing names pad 1 and is kept: only where it sits decides, not what draws it.
    _dec, alone = _plan((op, [lib]))
    assert [r["verdict"] for r in alone["orient"]] == ["kept"] and alone["orient_marks"] == [], (shape, alone["orient"])


@pytest.mark.parametrize("by, kept", [("U2", False), ("R9", True)])
def test_a_library_triangle_is_read_against_the_parts_that_take_a_mark(by: str, kept: bool):
    """A library mark that is not a dot goes through the same ownership rule: a directional one — U1's triangle pointing
    at its pin 1, 0.35 mm from it — read against every part that takes a mark (§4c). With another IC's pad 0.25 mm from
    its base it names that part's pin and is left out; the same pad a resistor's (which takes no mark), it is U1's."""
    specs = _sot23_6()
    tri = _lib_drawing('(fp_poly (pts (xy -2.15 1.0) (xy -1.65 1.2) (xy -2.15 1.4)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))')
    op = _with(_op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), specs)
    pins = IC_PINS if by == "U2" else {str(i): (str(i),) for i in range(1, 7)}
    other = _with(_op(by, (6.30, 12.4, 0.0), _sot23_6(), pins=pins, body=(-1.45, -0.8, 1.45, 0.8), prefix=by[0]), _sot23_6())
    decisions, report = _plan((op, [tri]), (other, []))
    u1 = [r for r in report["orient"] if r["ref"] == "U1"]
    if kept:
        assert decisions["U1"]["trim"].get(0, {}).get("pieces") != [] and [r["verdict"] for r in u1] == ["kept"], (decisions["U1"]["trim"], u1)
        return
    assert decisions["U1"]["trim"][0]["pieces"] == [], decisions["U1"]["trim"]
    fact = next((n for n in report["notes"] if n.startswith("U1: silkscreen mark not printed")), None)
    assert fact is not None and "filled polygon" in fact and "nearer U2.4 (0.25 mm) than U1's nearest pad, U1.1 (0.35 mm)" in fact, report["notes"]
    assert [r["verdict"] for r in u1] == ["generated"], u1


def test_a_library_triangle_of_a_part_that_takes_no_mark_is_read_against_its_own_pads_too():
    """A part that takes no mark (a connector whose pads fit one way only) keeps its library triangle 0.35 mm from its
    pad 1 when the nearest IC's pad is 0.6 mm from it: its own part counts among the parts it is read against."""
    sot3 = [_pad("1", -0.95, 1.1, 0.6, 0.7), _pad("2", 0.95, 1.1, 0.6, 0.7), _pad("3", 0.0, -1.1, 0.6, 0.7)]
    tri = _lib_drawing('(fp_poly (pts (xy -2.15 0.9) (xy -1.65 1.1) (xy -2.15 1.3)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))')
    j = _with(_op("J1", (10.0, 10.0, 0.0), sot3, pins={"A": ("1",), "B": ("2",), "C": ("3",)}, body=(-1.45, -0.65, 1.45, 0.65), prefix="J"), sot3)
    assert need(j)["need"] == "none"
    u2 = _with(_op("U2", (5.95, 12.3, 0.0), _sot23_6(), pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8)), _sot23_6())
    decisions, report = _plan((j, [tri]), (u2, []))
    assert not [n for n in report["notes"] if n.startswith("J1:")], report["notes"]
    assert decisions["J1"]["trim"].get(0, {}).get("pieces") != [], decisions["J1"]["trim"]


def _sot_block(ref: str, at, silk: str = "") -> str:
    pads = "".join(
        f'\t\t(pad "{sp.num}" smd rect (at {sp.x} {sp.y} {at[2]:g}) (size {sp.w} {sp.h}) (layers "F.Cu" "F.Paste" "F.Mask"))\n' for sp in _sot23_6()
    )
    return (
        f'\t(footprint "X"\n\t\t(layer "F.Cu")\n\t\t(at {at[0]} {at[1]} {at[2]:g})\n\t\t(property "Reference" "{ref}" (at 0 0 0) (layer "F.Fab"))\n'
        f'\t\t(fp_rect (start -1.45 -0.8) (end 1.45 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))\n{silk}{pads}\t)\n'
    )


@pytest.mark.parametrize("by, kept", [("U2", False), ("R9", True)])
def test_fabs_reading_of_a_left_out_triangle_states_the_same_fact(by: str, kept: bool):
    """Fab reads a library mark the place stage left out off the board it sends (`library_mark_reason`), and states the
    fact the place stage measured: U1's triangle by U2's pad names U2's pin; by a resistor's (no mark of its own) it
    names no other part, so its absence is not that fact."""
    from types import SimpleNamespace as NS

    from pcbc.orient import library_mark_reason

    tri = _lib_drawing('(fp_poly (pts (xy -2.15 1.0) (xy -1.65 1.2) (xy -2.15 1.4)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))')
    pins = IC_PINS if by == "U2" else {str(i): (str(i),) for i in range(1, 7)}
    text = "(kicad_pcb\n" + _sot_block("U1", (10.0, 10.0, 0.0)) + _sot_block(by, (6.30, 12.4, 0.0)) + ")\n"

    def inst(ref, pins, prefix):
        return NS(ref=ref, part=NS(pins={k: NS(pads=v) for k, v in pins.items()}, kind="ic", prefix=prefix))

    design = NS(instances=[inst("U1", IC_PINS, "U"), inst(by, pins, by[0])])
    feet = [NS(ref=r, lib=NS(pads=_sot23_6(), body=(-1.45, -0.8, 1.45, 0.8))) for r in ("U1", by)]
    got = library_mark_reason(design, feet, LIMITS, text)("U1", tri)
    if kept:
        assert got is None, got
    else:
        assert got is not None and got.startswith("U1: silkscreen mark not printed: the library's filled polygon"), got
        assert "nearer U2.4 (0.25 mm) than U1's nearest pad, U1.1 (0.35 mm): it names another part's pin (G5)" in got, got


def test_kicads_360_degree_arc_is_the_whole_circle():
    """KiCad draws an arc whose end is its start as the whole circle, its centre halfway between start and mid; read as
    the three points it was (a line across), its ink was the diameter alone."""
    d = _lib_drawing(DOT_SHAPES["360 arc"])
    xs, ys = [p[0] for p in d["pts"]], [p[1] for p in d["pts"]]
    assert max(xs) - min(xs) == pytest.approx(0.30, abs=0.01) and max(ys) - min(ys) == pytest.approx(0.30, abs=0.01), d["pts"]
    assert ink_of(d)["disc"] == pytest.approx((_CX, _CY, 0.30), abs=0.01)


def test_c51118s_arc_dot_is_a_disc_and_its_triangle_like_shapes_are_not():
    """The AP2112K pair's own library file: its pin-1 dot (an `fp_arc` closed by its stroke) is a 0.49 mm disc; its
    outline lines are not marks, a square, a triangle and an open arc are not dots."""
    from pcbc.orient import _is_dot
    from pcbc.silk import drawings

    mod = EXAMPLES / "node" / "components" / "DIODES" / "AP2112K-3.3TRG1" / "SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod"
    arcs = [d for d in drawings(mod.read_text(), "F.SilkS") if d["tag"] == "fp_arc"]
    assert len(arcs) == 1 and _is_dot(arcs[0])
    cx, cy, R = ink_of(arcs[0])["disc"]
    assert (round(cx, 2), round(cy, 2), round(2 * R, 2)) == (-1.78, 1.4, 0.49)
    square = _lib_drawing('(fp_poly (pts (xy 0 0) (xy 0.5 0) (xy 0.5 0.5) (xy 0 0.5)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))')
    tri = _lib_drawing('(fp_poly (pts (xy 0 0) (xy 0.5 0.25) (xy 0 0.5)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))')
    notch = _lib_drawing('(fp_arc (start -0.5 0) (mid 0 0.5) (end 0.5 0) (stroke (width 0.15) (type solid)) (layer "F.SilkS"))')
    # Eight corners, not on one circle: a bar with its sides' midpoints.
    bar = _lib_drawing(
        '(fp_poly (pts (xy -0.5 -0.15) (xy 0 -0.15) (xy 0.5 -0.15) (xy 0.5 0) (xy 0.5 0.15) (xy 0 0.15) (xy -0.5 0.15) (xy -0.5 0))'
        ' (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))'
    )
    assert not any(_is_dot(s) for s in (square, tri, notch, bar))


def test_a_dot_is_read_against_every_pad_but_a_chevron_only_against_the_parts_that_take_a_mark():
    """An ESP32 module's pin-1 chevron points at its pin; a decoupling capacitor 0.05 mm nearer it is not its pin 1. A
    dot in the same spot says nothing but "nearest me", and is refused."""
    from pcbc.orient import Scene, judge, need, poly_ink

    specs = _sot23_6()
    op = _op("U1", (10.0, 10.0, 0.0), specs, pins=IC_PINS, body=(-1.45, -0.8, 1.45, 0.8))
    c9 = [(("C9", "1"), (6.985, 10.85, 7.685, 11.55))]
    pads = [("U1", q["num"], q["box"]) for q in op["pads"]] + [(r, n, b) for (r, n), b in c9]
    sc = Scene(pads, [("U1", ((8.55, 9.2), (11.45, 9.2), (11.45, 10.8), (8.55, 10.8)))], [], (0, 0, 30, 30), LIMITS)
    sc.marked = {"U1"}
    n = need(op)
    tri = poly_ink(((7.9, 10.95), (7.9, 11.45), (8.52, 11.2)), 0.06)  # apex 0.17 mm from pad 1; C9 0.155 mm from its base
    dotk = prim_ink({"kind": "gr_circle", "center": (8.2, 11.2), "end": (8.2 + 0.225, 11.2), "width": 0.15})
    assert judge(tri, op, n, sc)["ok"], judge(tri, op, n, sc)["why"]
    j = judge(dotk, op, n, sc)
    assert not j["ok"] and any("C9.1" in w and "nearer its own part than any other part's pad" in w for w in j["why"]), j["why"]


def test_a_diode_by_its_prefix_needs_a_mark_whatever_its_pins_are_called():
    d = _op("D5", (0, 0, 0), _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="D")
    assert need(d)["need"] == "required"


def test_a_polarised_capacitor_gets_a_plus_at_its_plus_pad():
    specs = _led_pads()
    op = _with(_op("C7", (10.0, 10.0, 0.0), specs, pins={"+": ("2",), "-": ("1",)}, body=(-0.8, -0.4, 0.8, 0.4), kind="generic", prefix="C"), specs)
    n = need(op)
    assert (n["need"], n["shape"], n["pad"]) == ("required", "plus", "2")
    _dec, report = _plan((op, []))
    (m,) = report["orient_marks"]
    assert m["shape"] == "plus" and m["prim"]["kind"] == "gr_poly" and len(m["prim"]["pts"]) == 12
    ink = prim_ink(m["prim"])
    d = {sp.num: dist(ink, box_ink(pad_box(sp, op["at"]))) for sp in specs}
    assert d["2"] + MARGIN_MM <= d["1"] + 1e-9, d


def test_a_part_on_the_back_is_noted_not_judged():
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 0.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    op["layer"] = "B.Cu"
    _dec, report = _plan((op, []))
    assert report["orient_marks"] == [] and report["orient_errors"] == [] and report["orient"] == []
    assert "D1: orientation mark not judged: the part is on the back, and pcbc prints no back silkscreen" in report["notes"]


def test_a_generated_mark_keeps_0_2_mm_from_every_opening_where_there_is_room():
    """G3: AIM_MM (0.20) first, the fab's 0.15 only where no spot keeps 0.20."""
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 0.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    _dec, report = _plan((op, []))
    (row,) = report["orient"]
    assert row["clearance"] == 0.2
    ink = prim_ink(report["orient_marks"][0]["prim"])
    assert min(dist(ink, box_ink(pad_box(sp, op["at"]))) for sp in specs) >= 0.2 - 1e-6


# ------------------------------------------------------------------ round 2: silkscreen to mask, all of it


def test_every_silkscreen_drawing_and_text_is_held_to_the_fabs_clearance_from_mask_openings():
    """KiCad's DRC flags silk on a mask opening only where they overlap; JLC's 0.15 mm is this gate's (refute-rules)."""
    from pcbc.orient import graphic_shape, silk_mask

    pad = ("R1", "1", (10.0, 10.0, 11.0, 11.0))

    def scene(line_y=None, text=None):
        printed = []
        if line_y is not None:
            printed.append(("layout.core.py:4", None, graphic_shape("fp_line", ((9.0, line_y), (12.0, line_y)), 0.15, False)))
        return {"pads": [pad], "printed": printed, "texts": [] if text is None else [("R1's reference \"R1\"", text)]}

    assert silk_mask(scene(11.0 + 0.075 + 0.15), LIMITS) == []
    (f,) = silk_mask(scene(11.0 + 0.075 + 0.10), LIMITS)
    assert f == "layout.core.py:4: 0.100 mm from R1.1's mask opening (the fab's silk clearance 0.15 mm)", f
    (g,) = silk_mask(scene(text=(11.05, 10.2, 12.0, 10.8)), LIMITS)
    assert g.startswith("R1's reference \"R1\": 0.050 mm from R1.1's mask opening"), g
    # A pad's own mask margin widens its opening.
    assert silk_mask(scene(11.0 + 0.075 + 0.16), LIMITS, mask_extra=0.05) != []


@pytest.mark.kicad
def test_a_silk_line_nearer_a_pad_than_0_15_mm_fails_the_emitted_board(blinky_built):
    from pcbc.language import load_board
    from pcbc.sexp import board_footprint_spans, footprint_reference
    from pcbc.pads import pad_specs

    dst, _res = blinky_built
    text = (dst / "layout" / "blinky" / "routed" / "layout.kicad_pcb").read_text()
    design = load_board(dst / "blinky.py")
    assert check_text(text, design, LIMITS)["silk_mask"] == []
    r1 = next(text[a:b] for a, b in board_footprint_spans(text) if footprint_reference(text[a:b]) == "R1")
    from pcbc.sexp import footprint_at

    at = footprint_at(r1)
    box = pad_box(pad_specs(r1)[0], at, board_angle=True)
    y = box[3] + 0.075 + 0.10
    line = f'\t(gr_line\n\t\t(start {box[0]:.4f} {y:.4f})\n\t\t(end {box[2]:.4f} {y:.4f})\n\t\t(stroke\n\t\t\t(width 0.15)\n\t\t\t(type solid)\n\t\t)\n\t\t(layer "F.SilkS")\n\t\t(uuid "00000000-0000-4000-8000-0000000000aa")\n\t)\n'
    k = text.rindex(")")
    got = check_text(text[:k] + line + text[k:], design, LIMITS)["silk_mask"]
    assert len(got) == 1 and "0.100 mm from R1.1's mask opening" in got[0], got


# ------------------------------------------------------------------ round 2: the build refuses a required part with no legal spot


def _noroom(tmp_path: Path) -> Path:
    """blinky with R1 stood hard against D1's cathode end (refute-rules b/noroom): no spot for D1's bar."""
    dst = tmp_path / "blinky"
    shutil.copytree(EXAMPLES / "blinky", dst, ignore=shutil.ignore_patterns("layout"))
    (dst / "layout.core.py").write_text(
        'Place("D1", at=(11.55, 12.5), rot=180, locked=True, reason="LED")\n'  # 11.54 before r3-grid: an at= is on the 0.05 mm grid
        'Place("R1", at=(13.5, 12.5), rot=90, locked=True, reason="resistor against the LED\'s cathode end")\n'
    )
    return dst / "blinky.py"


@pytest.mark.kicad
def test_the_place_stage_refuses_a_required_part_with_no_legal_spot(tmp_path: Path):
    from pcbc.build import build_job

    res = build_job(_noroom(tmp_path), upto="place", force=True)
    assert res.get("error", "").startswith("orientation: D1: no orientation mark: its pads fit turned 180 degrees pad 1 (A) lands on pad 2 (K)"), res.get("error")
    # Even with KT-0603R's own outline out of the way (it yields only to a mark that then fits), R1's pad blocks every spot:
    # 3 widths x 18 gaps (0.15-1.00 mm, the near edge) x 9 offsets.
    assert "D1's own outline yielding: of 486 spots, 486 cross a pad opening (R1.1)" in res["error"], res["error"]


def test_the_layout_job_refuses_a_required_part_with_no_legal_spot(tmp_path: Path):
    from pcbc.build import pcb_job

    res = pcb_job(_noroom(tmp_path))
    assert (res.get("error") or "").startswith("orientation: D1: no orientation mark"), res.get("error")


@pytest.mark.kicad
def test_buck_j_ins_generated_dot_locked_and_moved_stays_its_mark(tmp_path: Path):
    """refute-rules 2026-10-08 (b/bucklock): J_IN's generated dot copied into layout.core.py and moved 0.2 mm sat 3 mm
    from its pad, outside a 3 mm ownership reach: a second dot was generated and the full build failed on an id clash.
    Measured by the housing's edge it is J_IN's: kept, and nothing is generated beside it."""
    from pcbc.build import build_job

    dst = tmp_path / "buck"
    shutil.copytree(EXAMPLES / "buck", dst, ignore=shutil.ignore_patterns("layout"))
    first = build_job(dst / "buck.py", upto="place", force=True)
    assert first.get("error") is None, first.get("error")
    gen = (dst / "layout" / "buck" / "placed" / "layout.gen.py").read_text()
    from pcbc.sexp import stable_uuid

    uid = stable_uuid("buck", "orient", "J_IN", "1")
    line = next(ln for ln in gen.splitlines() if ln.startswith("Circle(") and uid in ln)
    x, y = map(float, re.match(r"Circle\(\(([-0-9.]+), ([-0-9.]+)\)", line).groups())
    moved = line.replace(f"(({x:g}, {y:g})", f"(({x:g}, {y + 0.2:g})").replace(f", {y:g}), width", f", {y + 0.2:g}), width")
    assert moved != line and "Circle((" in moved
    core = dst / "layout.core.py"
    core.write_text(core.read_text() + "\n" + moved + "\n")
    again = build_job(dst / "buck.py", upto="place", force=True)
    assert again.get("error") is None, again.get("error")
    gen2 = (dst / "layout" / "buck" / "placed" / "layout.gen.py").read_text()
    assert uid not in gen2 and sum(ln.startswith("Circle(") and 'layer="F.SilkS"' in ln for ln in gen2.splitlines()) == 2
    place = next(s for s in again["steps"] if s.get("stage") == "place")
    rows = [ln for ln in (place.get("applied") or {}).get("orientation", []) if ln.startswith("J_IN")]
    assert rows and rows[0].startswith("J_IN: orientation mark kept (required): layout.core.py:"), rows


def _r1_pad_line(text: str, gap: float):
    """(y, x0, x1) of a 0.15 mm silk line `gap` mm below R1's pad 1 opening on a board text."""
    from pcbc.pads import pad_specs
    from pcbc.sexp import board_footprint_spans, footprint_at, footprint_reference

    r1 = next(text[a:b] for a, b in board_footprint_spans(text) if footprint_reference(text[a:b]) == "R1")
    box = pad_box(pad_specs(r1)[0], footprint_at(r1), board_angle=True)
    return box[3] + 0.075 + gap, box[0], box[2]


@pytest.mark.kicad
def test_the_route_gate_refuses_a_core_silk_line_nearer_a_pad_than_the_fab_prints(tmp_path: Path, blinky_built):
    """KiCad's DRC passes a silk line 0.10 mm from a mask opening (it flags only an overlap); the route gate does not."""
    from pcbc.build import build_job

    src, _res = blinky_built
    y, x0, x1 = _r1_pad_line((src / "layout" / "blinky" / "routed" / "layout.kicad_pcb").read_text(), 0.10)
    dst = tmp_path / "blinky"
    shutil.copytree(EXAMPLES / "blinky", dst, ignore=shutil.ignore_patterns("layout"))
    core = dst / "layout.core.py"
    core.write_text(core.read_text() + f'\nLine(({x0:.4f}, {y:.4f}), ({x1:.4f}, {y:.4f}), width=0.15, layer="F.SilkS", uuid="00000000-0000-4000-8000-0000000000ab")\n')
    res = build_job(dst / "blinky.py", upto="route", force=True)
    assert (res.get("error") or "").startswith("the silkscreen is nearer a pad's mask opening than the fab prints: "), res.get("error")
    assert "0.100 mm from R1.1's mask opening (the fab's silk clearance 0.15 mm)" in res["error"]


@pytest.mark.kicad
def test_fab_measures_the_silkscreen_to_mask_on_the_board_it_sends(tmp_path: Path, blinky_built):
    """The fab board is the routed board plus fiducials, so fab measures it again (an inserted fiducial's opening too)."""
    from pcbc.compile import compile_design
    from pcbc.fab import fab_job
    from pcbc.language import load_board

    src, _res = blinky_built
    routed = src / "layout" / "blinky" / "routed" / "layout.kicad_pcb"
    text = routed.read_text()
    y, x0, x1 = _r1_pad_line(text, 0.10)
    line = f'\t(gr_line\n\t\t(start {x0:.4f} {y:.4f})\n\t\t(end {x1:.4f} {y:.4f})\n\t\t(stroke\n\t\t\t(width 0.15)\n\t\t\t(type solid)\n\t\t)\n\t\t(layer "F.SilkS")\n\t\t(uuid "00000000-0000-4000-8000-0000000000ac")\n\t)\n'
    work = tmp_path / "routed"
    work.mkdir()
    k = text.rindex(")")
    (work / "layout.kicad_pcb").write_text(text[:k] + line + text[k:])
    design = load_board(src / "blinky.py")
    res = fab_job(compile_design(design), work / "layout.kicad_pcb", out_dir=tmp_path / "fab", design=design)
    assert (res.get("error") or "").startswith("the silkscreen is nearer a pad's mask opening than the fab prints: board drawing"), res.get("error")


def test_an_optional_dot_with_no_spot_nearer_its_pin_than_any_other_pad_is_not_generated():
    """refute:fab 2026-10-08: node Q1's and U5's optional dots sat nearer a resistor's pad than their pin 1. Q1's pin 1
    boxed in by three resistors and its own body: every spot clear of the openings is as near a resistor's pad, so no
    dot is printed, and the note says what blocked each spot."""
    sot3 = [_pad("1", -0.95, 1.1, 0.6, 0.7), _pad("2", 0.95, 1.1, 0.6, 0.7), _pad("3", 0.0, -1.1, 0.6, 0.7)]
    q = _with(_op("Q1", (10.0, 10.0, 0.0), sot3, pins={"G": ("1",), "S": ("2",), "D": ("3",)}, body=(-1.45, -0.65, 1.45, 0.65), prefix="Q"), sot3)

    def r(ref, at):
        return _with(_op(ref, at, _led_pads(), pins={"1": ("1",), "2": ("2",)}, body=None, kind="generic", prefix="R"), _led_pads())

    _dec, report = _plan((q, []), (r("R7", (9.05, 12.2, 0.0)), []), (r("R8", (8.0, 11.1, 90.0)), []), (r("R9", (10.12, 11.1, 90.0)), []))
    assert report["orient_marks"] == [] and report["orient_errors"] == [] and report["orient"][0]["verdict"] == "none"
    (note,) = [n for n in report["notes"] if n.startswith("Q1:")]
    assert note.startswith("Q1: no pin-1 dot printed (its pads fit one way only, so none is required): no spot names pad 1: of ") and "are as near another pad (R" in note, note


# ------------------------------------------------------------------ round 2: every marked part's package in the 3D view

KICAD_MODELS = Path("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels")
NO_MODEL = {"ESP32-C6-MINI-1.kicad_mod"}  # KiCad's footprint names RF_Module.3dshapes/ESP32-C6-MINI-1.step, which KiCad does not ship


def _footprints():
    from pcbc.footprints import SHARE as share
    return sorted([*EXAMPLES.glob("*/components/*/*/*.kicad_mod"), *share.glob("*.kicad_mod")])


def test_every_example_and_bundled_footprint_names_a_3d_model():
    """refute:assembly 2026-10-08: nine of the seventeen marked parts (KiCad's LEDs, SOT-23s, the ESP32) had no body in
    the review's 3D view — their footprints' models had been stripped. Each names KiCad's own again."""
    bare = [f.name for f in _footprints() if "(model " not in f.read_text() and f.name not in NO_MODEL]
    assert bare == [], bare


@pytest.mark.skipif(not KICAD_MODELS.is_dir(), reason="KiCad's 3dmodels directory is not installed here")
def test_every_kicad_library_model_a_footprint_names_is_on_disk():
    missing = []
    for f in _footprints():
        for m in re.findall(r'\(model "\$\{KICAD10_3DMODEL_DIR\}/([^"]+)"', f.read_text()):
            if not (KICAD_MODELS / m).exists():
                missing.append((f.name, m))
    assert [m for m in missing if m[0] not in NO_MODEL] == [], missing
    assert {m[0] for m in missing} <= NO_MODEL


def test_the_route_stages_layout_job_refuses_a_placement_with_no_legal_spot(tmp_path: Path):
    """The route stage places again (`layout_job`): a placement whose required mark has no spot is refused there too,
    before any routing."""
    from pcbc.language import load_board
    from pcbc.layout_job import layout_job

    board = _noroom(tmp_path)
    res = layout_job(load_board(board), out=tmp_path / "out" / "layout.kicad_pcb", board=board)
    assert (res.get("error") or "").startswith("orientation: D1: no orientation mark"), res.get("error")


def test_a_board_drawing_far_from_every_part_is_no_parts_mark():
    """A 1 mm arc 5 mm from U1 (round 2's full suite: a hand-written core arc 22 mm from blinky's LED was judged the LED's
    mark and failed the build). Beyond OWN_MM from every part a drawing is decoration: no error, and U1's own mark is
    generated."""
    from pcbc.orient import graphic_shape
    from pcbc.silk import _arc_points

    arc = graphic_shape("fp_arc", tuple(_arc_points((3.0, 11.2), (3.5, 11.7), (4.0, 11.2))), 0.15, False)
    report = _u1_with_core(arc)
    assert report["orient_errors"] == [] and [r["verdict"] for r in report["orient"]] == ["generated"], report["orient_errors"]


# ------------------------------------------------------------------ a part's own outline yields to its required mark


def _kt0603r():
    """EasyEDA's land for C2286 (KT-0603R): A on pad 1 (right), K on pad 2 (left), 0.8 mm square pads."""
    return [_pad("1", 0.75, 0.0, 0.8, 0.8), _pad("2", -0.75, 0.0, 0.8, 0.8)]


# Its F.SilkS lines as `examples/blinky/components/KENTO/KT-0603R/LED-SMD_L1.6-W0.8-R-RD.kicad_mod` draws them
# (0.25 mm strokes): the box 0.3 mm off the pads with the cathode end chamfered, and the glyph between the pads.
KT_OUTLINE = (
    ((-1.7, -0.4), (-1.7, 0.4)),
    ((-1.7, 0.4), (-1.4, 0.7)),
    ((-1.4, -0.7), (-1.7, -0.4)),
    ((-1.4, 0.7), (-0.3, 0.7)),
    ((-0.3, -0.7), (-1.4, -0.7)),
    ((0.09, -0.4), (0.09, 0.38)),
    ((0.09, 0.0), (-0.12, 0.0)),
    ((0.2, -0.7), (1.47, -0.7)),
    ((1.47, -0.7), (1.47, 0.7)),
    ((1.47, 0.7), (0.2, 0.7)),
)
KT_PINS = {"A": ("1",), "K": ("2",)}


def _lines(segs, w=0.25, first=0):
    """Library `F.SilkS` lines in the footprint's own frame (`silk.drawings`' form)."""
    return [{"tag": "fp_line", "index": first + i, "width": w, "fill": False, "pts": (a, b), "closed": False, "span": (0, 0), "uuid": f"l{first + i}"} for i, (a, b) in enumerate(segs)]


def _kt(at=(10.0, 10.0, 0.0)):
    specs = _kt0603r()
    return _with(_op("D1", at, specs, pins=KT_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)


@pytest.mark.parametrize("rot", [0.0, 90.0, 180.0, 270.0])
def test_kt0603rs_bar_goes_past_its_chamfered_box_and_the_box_prints(rot):
    # parts-r2's D1 blocker ("of 351 spots, 351 cross other silk"): the bar's FAR edge was held within GAP_MM, so no
    # bar fitted past EasyEDA's box 0.3 mm off the pads. G5 measures the mark's nearest ink (`judge`), as for a dot: a
    # 0.30 mm bar 0.90 mm past pad 2's opening clears the box by AIM_MM, and the library's outline prints as drawn.
    op = _kt((10.0, 10.0, rot))
    decisions, report = _plan((op, _lines(KT_OUTLINE)))
    assert report["orient_errors"] == []
    (m,) = report["orient_marks"]
    assert (m["ref"], m["pad"], m["shape"]) == ("D1", "2", "bar")
    ink = prim_ink(m["prim"])
    cathode, anode = (pad_box(sp, op["at"]) for sp in reversed(op["_specs"]))
    assert abs(dist(ink, box_ink(cathode)) - 0.90) < 1e-6
    assert dist(ink, box_ink(anode)) - dist(ink, box_ink(cathode)) >= MARGIN_MM
    outline = [ink_of(_world_line(w, op["at"])) for w in _lines(KT_OUTLINE)]
    assert min(dist(ink, w) for w in outline) >= AIM_MM - 1e-6
    (row,) = report["orient"]
    assert row["verdict"] == "generated" and row["clearance"] == AIM_MM and "yielded" not in row
    trim = decisions["D1"]["trim"]
    assert not any(t.get("yielded") for t in trim.values()), trim
    assert all(trim.get(i) is None for i in (0, 3, 4, 7, 8, 9)), trim  # the box's ends and sides print whole
    assert not any("outline cut" in n for n in report["notes"])


def _world_line(line, at):
    from pcbc.silk import _world

    return _world(line, at)


# A box no bar fits past within GAP_MM: KT-0603R's pads, 0.5 mm strokes 0.425-0.925 mm off pad 2's outer end (its
# inner edge leaves no 0.20 mm bar 0.15 mm clear of both, its outer edge no spot within 1.0 mm), the sides 1.0 mm off
# the axis.
THICK_BOX = (
    ((-1.825, -1.0), (-1.825, 1.0)),
    ((-1.825, 1.0), (1.825, 1.0)),
    ((1.825, 1.0), (1.825, -1.0)),
    ((1.825, -1.0), (-1.825, -1.0)),
)


@pytest.mark.parametrize("rot", [0.0, 90.0, 180.0, 270.0])
def test_an_outline_that_leaves_the_bar_no_spot_is_cut_where_the_bar_goes(rot):
    # The lead's rule (round 3): the part's own outline yields where its mark must go. The bar is generated as if the
    # box were not there; the box is then cut clear of it (`silk._trim`, the cut a layout.core.py line makes) and the
    # rest of it prints: only the cathode end goes, the sides and the anode end stay.
    op = _kt((10.0, 10.0, rot))
    decisions, report = _plan((op, _lines(THICK_BOX, w=0.5)))
    assert report["orient_errors"] == []
    (m,) = report["orient_marks"]
    assert (m["ref"], m["pad"], m["shape"]) == ("D1", "2", "bar")
    (row,) = report["orient"]
    assert row["verdict"] == "generated" and row["yielded"] == 1, row
    trim = decisions["D1"]["trim"]
    assert trim[0]["pieces"] == [] and trim[0]["yielded"], trim
    assert all(trim.get(i) is None for i in (1, 2, 3)), trim
    (note,) = [n for n in report["notes"] if n.startswith("D1: library outline cut where its mark goes")]
    assert "1 of its outline strokes are cut 0.15 mm clear of the generated 0.30 x 1.00 mm filled polygon" in note.replace("1.00 x 0.30", "0.30 x 1.00"), note
    assert "own library outline is cut where it goes (1 strokes)" in report["orient_lines"][0]
    # What prints clears the bar by the fab's clearance.
    ink = prim_ink(m["prim"])
    from pcbc.silk import _printed

    part = silk_part(op["ref"], op["at"], op["body"], _lines(THICK_BOX, w=0.5), [], orient=op)
    printed = [w for s in part["silk"] for w in _printed(part, s, trim.get(s["index"]))]
    assert printed and min(dist(ink, ink_of(w)) for w in printed) >= LIMITS["clearance_mm"] - 1e-6


def test_an_outline_with_room_for_the_bar_outside_it_is_kept():
    # KiCad's LED_0603 bracket (closed at the cathode, 0.735 mm off the axis): a bar fits past it, so it stays.
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 0.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    bracket = (((0.8, -0.735), (-1.485, -0.735)), ((-1.485, -0.735), (-1.485, 0.735)), ((-1.485, 0.735), (0.8, 0.735)))
    decisions, report = _plan((op, _lines(bracket, w=0.12)))
    assert report["orient_errors"] == [] and [r["verdict"] for r in report["orient"]] == ["generated"]
    assert "yielded" not in report["orient"][0]
    assert not any(t.get("yielded") for t in decisions["D1"]["trim"].values())
    assert not any("outline not printed" in n for n in report["notes"])


def test_another_parts_outline_never_yields():
    # The same LED with no silk of its own, and a neighbour's (a resistor's) box drawn where its bar would go.
    op = _kt()
    wall = [_pad("1", 0.0, -3.0, 0.4, 0.4), _pad("2", 0.0, 3.0, 0.4, 0.4)]
    nb = _with(_op("R9", (8.0, 10.0, 0.0), wall, pins={"1": ("1",), "2": ("2",)}, body=None, kind="generic", prefix="R"), wall)
    # R9's frame, x 7.9-8.7 on the board in 0.15 mm strokes 0.05 mm apart: every bar within 1.0 mm of pad 2 (x 8.85) is
    # on it or under 0.15 mm from it.
    box = _lines(tuple(((x, -0.7), (x, 0.7)) for x in (-0.1, 0.1, 0.3, 0.5, 0.7)), w=0.15)
    _dec, report = _plan((op, []), (nb, box))
    (err,) = report["orient_errors"]
    assert err.startswith("D1: no orientation mark") and "cross other silk (R9's library silk)" in err
    assert "own outline yielding" not in err


def test_an_outline_in_the_way_of_an_optional_dot_does_not_yield():
    # An IC whose pads fit one way only takes a pin-1 dot where there is room; its own 0.5 mm box drawn 0.75 mm off
    # every pad, and a stroke between pins 1 and 2, leave no spot (inside, 0.5 mm free; outside, 1.15 mm from pad 1),
    # and the box stays (no mark is required).
    sot3 = [_pad("1", -0.95, 1.1, 0.6, 0.7), _pad("2", 0.95, 1.1, 0.6, 0.7), _pad("3", 0.0, -1.1, 0.6, 0.7)]
    q = _with(_op("Q1", (10.0, 10.0, 0.0), sot3, pins={"G": ("1",), "S": ("2",), "D": ("3",)}, body=(-1.45, -0.65, 1.45, 0.65), prefix="Q"), sot3)
    x0, y0, x1, y1 = -1.25 - 0.75, -1.45 - 0.75, 1.25 + 0.75, 1.45 + 0.75
    box = (((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0)), ((0.0, 0.75), (0.0, 1.45)))
    decisions, report = _plan((q, _lines(box, w=0.5)))
    assert report["orient_errors"] == [] and report["orient_marks"] == []
    assert [r["verdict"] for r in report["orient"]] == ["none"]
    assert not any(t.get("yielded") for t in decisions["Q1"]["trim"].values())
    assert any(n.startswith("Q1: no pin-1 dot printed") for n in report["notes"])


def _plan_core(op, shapes, core, *more):
    pads = [b for b in (pad_box(sp, op["at"]) for sp in op["_specs"]) if b is not None]
    extra = [("layout.core.py:3", core)] + [(f"layout.core.py:{4 + k}", m) for k, m in enumerate(more)]
    return silk_plan([silk_part(op["ref"], op["at"], op["body"], shapes, pads, orient=op)], (0.0, 0.0, 30.0, 30.0), LIMITS, extra)


def _core_of(prim):
    """A generated mark copied into layout.core.py (a lock), as a world silk shape."""
    from pcbc.orient import graphic_shape

    return graphic_shape("fp_poly", prim["pts"], prim["width"], True)


def test_the_generated_bar_locked_into_layout_core_makes_the_same_board():
    # The gen line copied into layout.core.py is a lock: the same bar is the part's mark, and the box it was generated
    # over is cut clear of it by the cut every board drawing makes (`silk._trim`), which is the cut the yield made, so
    # the locked board prints what the generated one did and nothing else is generated.
    _dec, report = _plan((_kt(), _lines(THICK_BOX, w=0.5)))
    (m,) = report["orient_marks"]
    decisions, again = _plan_core(_kt(), _lines(THICK_BOX, w=0.5), _core_of(m["prim"]))
    assert again["orient_errors"] == [] and again["orient_marks"] == []
    (row,) = again["orient"]
    assert row["verdict"] == "kept" and row["mark"].startswith("layout.core.py:3") and "yielded" not in row, row
    strip = lambda t: {k: {f: v for f, v in e.items() if f != "yielded"} for k, e in t.items()}  # noqa: E731
    assert strip(decisions["D1"]["trim"]) == strip(_dec["D1"]["trim"]), (decisions["D1"]["trim"], _dec["D1"]["trim"])


def test_a_core_bar_over_an_outline_with_room_past_it_does_not_make_it_yield():
    # KiCad's bracket leaves a bar a spot past it, so a core bar drawn over the bracket's cathode stroke cuts the bracket
    # where it crosses (`silk._trim`, as any board drawing does) and nothing more: the rest of the bracket prints.
    specs = _led_pads()
    op = _with(_op("D1", (10.0, 10.0, 0.0), specs, pins=LED_PINS, body=(-0.8, -0.4, 0.8, 0.4), kind="led", prefix="D"), specs)
    bracket = (((0.8, -0.735), (-1.485, -0.735)), ((-1.485, -0.735), (-1.485, 0.735)), ((-1.485, 0.735), (0.8, 0.735)))
    core = _core_of({"pts": ((8.35, 9.5), (8.5, 9.5), (8.5, 10.5), (8.35, 10.5)), "width": 0.15})
    decisions, report = _plan_core(op, _lines(bracket, w=0.12), core)
    assert report["orient_errors"] == [] and report["orient_marks"] == []
    (row,) = report["orient"]
    assert row["verdict"] == "kept" and "yielded" not in row
    trim = decisions["D1"]["trim"]
    assert not any(t.get("yielded") for t in trim.values())
    assert trim[1]["pieces"] == [] and trim[0]["pieces"] and trim[2]["pieces"], trim
    assert not any("outline not printed" in n for n in report["notes"])


def test_a_core_mark_clear_of_the_outline_leaves_it_whole():
    # A layout.core.py dot past KT-0603R's chamfered end, 0.15 mm clear of the outline and within 1 mm of pad 2: the
    # part's mark, and the outline it never touched stays as the library draws it.
    op = _kt()
    x = 7.82  # the dot x 7.62-8.02: 0.83 mm past pad 2's opening (x 8.85), 0.155 mm off the cathode stroke's ink (8.175)
    core = _dot(x, 10.0, 0.40)
    decisions, report = _plan_core(op, _lines(KT_OUTLINE), core)
    assert report["orient_errors"] == [] and report["orient_marks"] == []
    (row,) = report["orient"]
    assert row["verdict"] == "kept" and row["mark"].startswith("layout.core.py:3") and "yielded" not in row, row
    assert abs(row["gap"] - 0.83) < 1e-6, row
    assert not any(t.get("yielded") for t in decisions["D1"]["trim"].values())
    assert not any("outline not printed" in n for n in report["notes"])


def test_a_core_mark_clear_of_the_outline_leaves_it_be_when_another_core_line_cuts_it():
    # The same dot, and a layout.core.py line (no mark) across the outline's anode end, which cuts that stroke as any
    # board drawing does: the outline yields only to a mark that cut it, so the rest of it stays.
    from pcbc.orient import graphic_shape

    op = _kt()
    line = graphic_shape("fp_line", ((11.0, 10.4), (11.0, 11.4)), 0.15, False)
    decisions, report = _plan_core(op, _lines(KT_OUTLINE), _dot(7.82, 10.0, 0.40), line)
    assert report["orient_errors"] == []
    (row,) = report["orient"]
    assert row["verdict"] == "kept" and "yielded" not in row, row
    trim = decisions["D1"]["trim"]
    assert trim[9]["pieces"] and not any(t.get("yielded") for t in trim.values()), trim
    assert trim.get(0) is None, "the cathode stroke prints whole"


def test_the_parts_own_marks_do_not_yield_with_its_outline():
    # A library dot under pad 2 (the cathode) too small to be the mark (0.35 mm, G2) is no outline: it stays printed
    # while the outline is cut where the generated bar goes (the box's sides 1.4 mm off the axis, clear of the dot).
    op = _kt()
    box = tuple(((x0, 1.4 * y0), (x1, 1.4 * y1)) for (x0, y0), (x1, y1) in THICK_BOX)
    dot = _circle(-0.75, -0.8, 0.1, w=0.15, uid="d")
    dot["index"] = len(box)
    decisions, report = _plan((op, _lines(box, w=0.5) + [dot]))
    assert report["orient_errors"] == [] and [r["verdict"] for r in report["orient"]] == ["generated"]
    assert report["orient"][0]["yielded"] == 1
    trim = decisions["D1"]["trim"]
    # The cathode end is cut where the bar goes, and only there: its two ends print.
    assert trim[0]["yielded"] and len(trim[0]["pieces"]) == 2 and all(abs(a[1]) > 0.9 and abs(b[1]) > 0.9 for a, b in trim[0]["pieces"]), trim
    assert not (trim.get(len(box)) or {}).get("yielded") and (trim.get(len(box)) or {}).get("pieces") != [], trim.get(len(box))

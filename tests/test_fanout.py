"""Escapes for closed pad rows are pcbc's own copper, from the stackup's numbers, locked."""

from __future__ import annotations

import math
import shutil
from pathlib import Path

import pytest

from pcbc.build import pcb_job
from pcbc.compile import compile_design
from boardtext import fanout_copper
from pcbc.language import load_board
from pcbc.stackup import get_stackup

from conftest import write_split

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"


def _fanned(tmp_path: Path, board: str):
    shutil.copytree(EXAMPLES / board, tmp_path / board)
    result = pcb_job(tmp_path / board / f"{board}.py")
    assert result.get("error") is None, result
    design = load_board(tmp_path / board / f"{board}.py")
    job = compile_design(design)
    placed = Path(result["placed"])
    text = placed.read_text()
    out, notes = fanout_copper(design, job, text, "t")
    return design, job, placed, text, out, notes


def test_closed_rows_get_staggered_escape_vias_and_pairs_keep_their_pads(tmp_path: Path):
    """c3_usb: the USB-C's 0.5 mm pads, the LDO's and the ESD diode's SOT-23 rows are closed; the
    ESP32 module (0.8 mm pads, 0.4 mm gaps) is not. The USB pair keeps its pads bare.
    KRT's qfn_fanout staggered neighbouring vias by copper clearance alone (holes 0.42 mm apart
    on a 0.65 mm row; JLC wants 0.5) and hunted past the decaps with 3.5 mm stubs when the
    second row did not fit: the DS2 Addon failed KiCad's clearance check on the stub."""
    design, job, placed, text, out, notes = _fanned(tmp_path, "c3_usb")
    # J1 stands on an edge: no escapes. U3 is UMW's USBLC6 land (C2687116, docs/direction.md §4d): 0.532 mm pads at
    # 0.95 mm leave 0.418 mm between them, past the 0.381 mm a track needs (`pass_mm`), so its rows are open (KiCad's
    # SOT-23-6, 0.6 mm pads, left 0.35 and closed them).
    assert {n["ref"] for n in notes} == {"U2"}, notes
    assert not any(n["net"] in ("USB_DP", "USB_DN") for n in notes)
    stack = get_stackup(job.stackup)
    vias = [n["via"] for n in notes]
    for i, a in enumerate(vias):
        for b in vias[i + 1 :]:
            assert math.dist(a, b) >= stack.via_drill + stack.hole_to_hole - 1e-6, (a, b)
    assert out.count("\n\t(via") == text.count("\n\t(via") + len(notes)
    assert out.count("\n\t(segment") == text.count("\n\t(segment") + len(notes)
    assert out.count("(locked yes)") >= 2 * len(notes)
    grid = 0.05 if job.layers <= 2 else 0.1
    for x, y in vias:  # on KRT's grid along the escape, so the router's terminals are on-grid
        assert abs(round(x / grid) * grid - x) < 1e-6 or abs(round(y / grid) * grid - y) < 1e-6, (x, y)
    again, _ = fanout_copper(design, job, text, "t")
    assert again == out  # deterministic


def test_a_board_without_closed_rows_is_left_alone(tmp_path: Path):
    _design, _job, _placed, text, out, notes = _fanned(tmp_path, "blinky")
    assert notes == [] and out == text


@pytest.mark.kicad
def test_kicad_finds_no_copper_error_in_the_fanned_board(tmp_path: Path):
    """The stubs and vias clear every pad and each other by the board's own rules, hole-to-hole
    included (an error in pcbc's project, a warning in KiCad's defaults)."""
    from pcbc.fab import copper_drc_errors
    from pcbc.netcheck import kicad_drc
    from pcbc.project import copy_with_siblings

    _design, _job, placed, _text, out, notes = _fanned(tmp_path, "c3_usb")
    fan = tmp_path / "fan" / "layout.kicad_pcb"
    copy_with_siblings(placed, fan)
    fan.write_text(out)
    doc = kicad_drc(fan, refill=False)
    errors = copper_drc_errors(doc)
    assert errors == [], errors[:3]
    assert not [v for v in doc.get("violations", []) if v.get("type") == "hole_to_hole"]
    assert notes


def test_every_escape_stub_is_axis_aligned(tmp_path: Path):
    """R2 S1: the escape via's across-coordinate used to be snapped to KRT's grid while the pad's
    was not, so every stub left its pad at up to a degree off square (14 of them across c3_usb,
    node and ds2, and with them most of pcbc's own contribution to the copper bar's off-45 count).
    Pattern copper does not need to sit on the router's grid: it is locked, so KRT reads it as an
    obstacle and never has to land on it."""
    from pcbc.copper_bar import off_45, segments

    for name in ("c3_usb",):  # the only example with escapes now that edge-placed parts are out
        design, job, placed, text, out, notes = _fanned(tmp_path / name, name)
        assert notes, name
        stubs = [s for s in segments(out) if s["locked"]]
        assert len(stubs) == len(notes), (name, len(stubs), len(notes))
        assert [s for s in stubs if off_45(s)] == [], f"{name}: every escape stub is 0/45/90"
        for s in stubs:
            (x1, y1), (x2, y2) = s["start"], s["end"]
            assert abs(x1 - x2) < 1e-9 or abs(y1 - y2) < 1e-9, f"{name}: a stub leaves its pad square"


def test_a_part_on_a_board_edge_gets_no_escape_vias(tmp_path: Path):
    """A connector standing on an edge is the board's entry: the parts it feeds are placed around
    it and its pads already face inward, so an escape via buys nothing and costs room in front of
    it. Measured when the USB-C's shield pads stopped reading as 5 um dots: escaping them cost
    c3_usb 8 vias and 16.6 mm and pushed the USB pair's detour from 1.81 to 2.04. An IC's supply
    pins still get theirs (without those, c3_usb and ds2 do not route at all)."""
    _design, job, _placed, _text, _out, notes = _fanned(tmp_path / "c3", "c3_usb")
    edge = {p.ref for p in job.places if p.edge or p.overhang}
    assert "J1" in edge, "c3_usb's USB-C is placed on an edge"
    assert edge & {n["ref"] for n in notes} == set(), f"no escape via on an edge-placed part: {sorted({n['ref'] for n in notes})}"
    assert {n["ref"] for n in notes} == {"U2"}, "the LDO's supply pins keep theirs (the ESD diode's rows are open since its EasyEDA land)"

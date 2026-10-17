"""docs/direction.md §4d: a part whose orientation matters is the LCSC/EasyEDA symbol and footprint pair, and every part
with an LCSC number registers against JLC's footprint when board.py loads; `pcbc check` fails on the facts before
anything is placed, and fab composes the registration stored on the part with where the board put it."""

from __future__ import annotations

import shutil
from pathlib import Path

import pytest

from conftest import write_split

REPO = Path(__file__).resolve().parent.parent
KENTO = REPO / "components" / "KENTO" / "KT-0603R"  # `pcbc fetch C2286`: the LED's LCSC/EasyEDA pair
JST = REPO / "examples" / "buck" / "components" / "JST" / "B2B-XH-A"  # `pcbc fetch C158012`

HEAD = 'from pcbc import *\nVCC = Power("VCC"); GND = Ground("GND"); LED = Net("LED")\n'
TAIL = 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPlace("R1", at=(5, 5))\nPlace("D1", at=(10, 5))\n'
LED_GENERIC = 'Led("D1", "red", package="0603", mpn="KT-0603R", lcsc="C2286", manufacturer="Kento", a=LED, k=GND)\n'
LED_FETCHED = 'load("components/KENTO/KT-0603R")("D1", A=LED, K=GND)\n'


def _board(tmp_path: Path, led: str, r1: str = 'Resistor("R1", "1k", package="0402", mpn="R", lcsc="C21190", p1=VCC, p2=LED)\n') -> Path:
    if "KENTO" in led:
        shutil.copytree(KENTO, tmp_path / "components" / "KENTO" / "KT-0603R", dirs_exist_ok=True)
    board = tmp_path / "b.py"
    write_split(board, HEAD + r1 + led + TAIL)
    return board


def _check(board: Path) -> list[str]:
    from pcbc.language import check_board

    return check_board(board)


def test_an_led_on_kicads_land_fails_check_with_the_facts(tmp_path: Path):
    fails = _check(_board(tmp_path, LED_GENERIC))
    assert fails == [
        "D1 (C2286): its orientation matters (§4c G1: its pads fit turned 180 degrees with pad 1 (K) on pad 2 (A), pad 2 (A) "
        "on pad 1 (K)), and it is not the LCSC/EasyEDA symbol and footprint pair for C2286: its footprint "
        "LED_0603_1608Metric.kicad_mod records no LCSC Part; its pins are written by pcbc (Led()), not a symbol"
    ], fails


def test_the_check_stops_the_build_before_anything_is_placed(tmp_path: Path):
    from pcbc.build import build_job

    res = build_job(_board(tmp_path, LED_GENERIC), upto="place", force=True)
    assert [s["stage"] for s in res["steps"]] == ["check"], res["steps"]
    assert res["error"].startswith("D1 (C2286): its orientation matters"), res["error"]
    assert not (tmp_path / "layout" / "b" / "placed").exists()


def test_the_fetched_pair_passes_and_registers_as_jlcs_own(tmp_path: Path):
    from pcbc.language import load_board

    board = _board(tmp_path, LED_FETCHED)
    assert _check(board) == []
    d1 = next(i for i in load_board(board).instances if i.ref == "D1")
    rec = d1.part.record
    assert rec.need == "required" and rec.footprint_lcsc == rec.symbol_lcsc == "C2286" and rec.facts == ()
    assert rec.registration["theta"] == 0 and rec.registration["evidence"] == "the board footprint is JLC's own for C2286 (its LCSC Part)"


def test_a_pair_fetched_for_another_number_is_not_the_parts_pair(tmp_path: Path):
    board = _board(tmp_path, LED_FETCHED)
    part_py = tmp_path / "components" / "KENTO" / "KT-0603R" / "part.py"
    part_py.write_text(part_py.read_text().replace('lcsc="C2286"', 'lcsc="C99999"'))
    fails = _check(board)
    assert any(
        f.startswith("D1 (C99999): its orientation matters")
        and f.endswith("it is not the LCSC/EasyEDA symbol and footprint pair for C99999: its footprint LED-SMD_L1.6-W0.8-R-RD.kicad_mod records LCSC Part C2286; its symbol KT-0603R.kicad_sym records LCSC Part C2286")
        for f in fails
    ), fails


def test_a_part_whose_orientation_matters_needs_an_lcsc_number(tmp_path: Path):
    board = _board(tmp_path, LED_FETCHED)
    part_py = tmp_path / "components" / "KENTO" / "KT-0603R" / "part.py"
    part_py.write_text(part_py.read_text().replace('    lcsc="C2286",\n', ""))
    fails = [f for f in _check(board) if f.startswith("D1")]
    assert any(f.startswith("D1 (KT-0603R): its orientation matters") and f.endswith("and it has no LCSC number, so it is not an LCSC/EasyEDA symbol and footprint pair") for f in fails), fails


def test_a_keyed_connector_matters_by_its_body():
    """orient's G1 reads the body: the JST XH housing is deeper on one side, so turned 180 degrees it is not itself and
    its orientation matters — the same need the silk pass marks (the old CPL pass read no body and said it did not)."""
    from pcbc.circuit import load_part
    from pcbc.parts import record

    rec = record(load_part(JST), {})
    assert rec.need == "required" and rec.why.startswith("its orientation matters (§4c G1: its pads fit turned 180 degrees"), rec


R0805_JLC = """(footprint "R0805"
\t(layer "F.Cu")
\t(property "LCSC Part" "C99998")
\t(pad "1" smd rect (at -0.95 0) (size 1.0 1.25) (layers "F.Cu" "F.Paste" "F.Mask"))
\t(pad "2" smd rect (at 0.95 0) (size 1.0 1.25) (layers "F.Cu" "F.Paste" "F.Mask"))
)
"""
R0402_JLC = R0805_JLC.replace("-0.95 0", "-0.48 0").replace("0.95 0)", "0.48 0)").replace("1.0 1.25", "0.56 0.62")


def _passive(tmp_path: Path, jlc: str | None) -> Path:
    if jlc is not None:
        d = tmp_path / "components" / "JLC" / "R"
        d.mkdir(parents=True)
        (d / "R.kicad_mod").write_text(jlc)
    board = tmp_path / "b.py"
    write_split(board, HEAD + 'Resistor("R1", "1k", package="0402", mpn="R", lcsc="C99998", p1=VCC, p2=GND)\n' + 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPlace("R1", at=(5, 5))\n')
    return board


def test_a_passive_whose_jlc_land_does_not_register_fails(tmp_path: Path):
    """A 0402 land for a part whose JLC footprint is an 0805: no quarter turn lands its terminals on the pads."""
    fails = _check(_passive(tmp_path, R0805_JLC))
    assert fails == [
        "R1 (C99998): CPL rotation not registered against JLC's footprint R.kicad_mod: JLC's pads land on the board "
        "footprint's at no quarter turn (the nearest, 0 degrees, puts pad 1 0.17 mm off its pad)"
    ], fails


def test_a_passive_on_jlcs_land_registers_unturned(tmp_path: Path):
    from pcbc.language import load_board

    board = _passive(tmp_path, R0402_JLC)
    assert _check(board) == []
    reg = load_board(board).instances[0].part.record.registration
    assert reg["theta"] == 0 and reg["fact"] is None and "lands pad for pad turned 0 degrees" in reg["evidence"], reg


def test_a_part_that_is_its_own_turned_self_and_lands_at_two_turns_is_registered_unturned(tmp_path: Path):
    """Pads that share one number (a shield, a jumper) land turned 0 and 180 degrees alike. For a part whose orientation
    does not matter either landing is the same part, so it registers at the unturned one; for one whose orientation
    matters it is a fact that fails."""
    from pcbc.cpl import registration
    from pcbc.pads import PadSpec

    same = [PadSpec("1", "smd", "rect", x, 0.0, 0.0, 0.8, 0.8, layers='"F.Cu" "F.Paste" "F.Mask"') for x in (-0.8, 0.8)]
    jlc = tmp_path / "J.kicad_mod"
    jlc.write_text('(footprint "J"\n\t(property "LCSC Part" "C1")\n' + "".join(f'\t(pad "1" smd rect (at {x} 0) (size 0.8 0.8) (layers "F.Cu" "F.Paste" "F.Mask"))\n' for x in (-0.8, 0.8)) + ")\n")
    lib = {"C1": {"mod": [jlc], "sym": []}}
    got = registration("JP1", "C1", same, own=None, pins={}, need="none", shape=None, library=lib)
    assert got["theta"] == 0 and got["fact"] is None and "lands pad for pad at 0 and 180 degrees alike" in got["evidence"], got
    got = registration("JP1", "C1", same, own=None, pins={}, need="required", shape="dot", library=lib)
    assert got["theta"] is None and got["fails"] and "at 0 and 180 degrees alike, so its zero is not told apart" in got["fact"], got


def test_a_passive_with_no_jlc_land_is_a_fact_that_does_not_fail(tmp_path: Path):
    from pcbc.language import load_board

    board = _passive(tmp_path, None)
    assert _check(board) == []
    reg = load_board(board).instances[0].part.record.registration
    assert not reg["fails"] and reg["fact"].startswith("{ref} (C99998): CPL rotation not registered: no JLC footprint for C99998 on disk"), reg


def test_every_part_carries_its_record_once_loaded(tmp_path: Path):
    from pcbc.language import load_board

    design = load_board(_board(tmp_path, LED_FETCHED))
    assert all(i.part.record is not None for i in design.instances)


FAB_BOARD = """(kicad_pcb
\t(footprint "pcbc:LED-SMD_L1.6-W0.8-R-RD"
\t\t(layer "F.Cu")
\t\t(at 10 20 90)
\t\t(property "Reference" "D1")
\t\t(property "LCSC" "C2286")
\t\t(pad "1" smd rect (at 0.75 0 90) (size 0.8 0.8) (layers "F.Cu" "F.Paste" "F.Mask"))
\t\t(pad "2" smd rect (at -0.75 0 90) (size 0.8 0.8) (layers "F.Cu" "F.Paste" "F.Mask"))
\t)
)
"""


def test_fab_composes_the_stored_registration_and_registers_nothing(tmp_path: Path, monkeypatch):
    """`cpl.stored_rows` is fab's CPL: the turn and shift stored when board.py loaded, composed with the board's pose.
    Nothing about JLC's footprint is read there: with the registration machinery broken, fab's rows are the same."""
    from dataclasses import replace

    import pcbc.cpl as cpl
    from pcbc.language import load_board

    design = load_board(_board(tmp_path, LED_FETCHED))
    d1 = next(i for i in design.instances if i.ref == "D1")
    d1.part.record = replace(d1.part.record, registration={**d1.part.record.registration, "theta": 90, "t": (1.0, 0.0)})

    def broken(*_a, **_k):
        raise AssertionError("fab registered a part")

    for name in ("register", "registration", "jlc_library", "library_roots"):
        monkeypatch.setattr(cpl, name, broken)
    (row,) = cpl.stored_rows(FAB_BOARD, design)
    # (1, 0) in the footprint's frame turned 90 degrees as KiCad turns a footprint: (0, -1) on the board.
    assert row["ref"] == "D1" and row["theta"] == 90 and row["jlc"] == (10.0, 19.0, 180.0) and row["fact"] is None, row


def test_fab_fails_a_part_with_no_stored_record(tmp_path: Path):
    from pcbc.cpl import stored_rows
    from pcbc.language import load_board

    design = load_board(_board(tmp_path, LED_FETCHED))
    for i in design.instances:
        i.part.record = None
    (row,) = stored_rows(FAB_BOARD, design)
    assert row["fails"] and row["fact"] == "D1 (C2286): CPL rotation not registered: its part was not registered when board.py loaded"


def test_fab_fails_a_part_whose_board_footprint_is_not_the_one_registered(tmp_path: Path):
    """The stored turn is the registered footprint's: a board that carries another footprint for the part (KiCad's
    LED_0603 where board.py loaded KT-0603R's EasyEDA land) gets no rotation from it, and the row fails with the fact."""
    from pcbc.cpl import stored_rows
    from pcbc.language import load_board

    design = load_board(_board(tmp_path, LED_FETCHED))
    (row,) = stored_rows(FAB_BOARD.replace("pcbc:LED-SMD_L1.6-W0.8-R-RD", "pcbc:LED_0603_1608Metric"), design)
    assert row["fails"] and row["jlc"] == (10.0, 20.0, 90.0) and row["theta"] is None
    assert row["fact"] == "D1 (C2286): CPL rotation not registered: the board's footprint is LED_0603_1608Metric, and the one registered when board.py loaded is LED-SMD_L1.6-W0.8-R-RD"
    (ok,) = stored_rows(FAB_BOARD, design)
    assert not ok["fails"] and ok["fact"] is None


def test_pcbc_check_prints_the_fact(tmp_path: Path, capsys):
    from pcbc.cli import main

    assert main(["check", str(_board(tmp_path, LED_GENERIC))]) == 1
    err = capsys.readouterr().err
    assert "D1 (C2286): its orientation matters" in err and "records no LCSC Part" in err

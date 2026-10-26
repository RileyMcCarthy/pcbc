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


# ------------------------------------------------------------------ round 5: a part's own turned self, declared in part.py


def _header_part(root: Path, *, body: tuple[float, float, float, float] | None = (-1.27, -1.27, 1.27, 6.35), symmetric: str | None = None, lcsc: str = "C42431790", silk: str = "") -> Path:
    """A 1x3 2.54 mm pin header as `pcbc fetch` writes one: an EasyEDA symbol naming its pins P1..P3, a KiCad land, and
    a part.py that declares `symmetric=` when given (the waist board's J_UART, three pins). `body=None` draws no F.Fab
    and no F.CrtYd (no body box); `silk` adds footprint lines."""
    d = root / "components" / "HDR" / "H3"
    d.mkdir(parents=True)
    pins = "".join(
        f'\t\t\t(pin passive line (at -5.08 {2.54 * (1 - i):g} 0) (length 2.54) (name "P{i + 1}" (effects (font (size 1.27 1.27)))) (number "{i + 1}" (effects (font (size 1.27 1.27)))))\n'
        for i in range(3)
    )
    (d / "H3.kicad_sym").write_text(
        '(kicad_symbol_lib\n\t(version 20251024)\n\t(generator "test")\n\t(symbol "H3"\n\t\t(property "Reference" "J" (at 0 0 0) (effects (font (size 1.27 1.27))))\n'
        '\t\t(property "Value" "H3" (at 0 0 0) (effects (font (size 1.27 1.27))))\n\t\t(symbol "H3_0_1" (rectangle (start -2.54 3.81) (end 2.54 -3.81) (stroke (width 0.254) (type default)) (fill (type background))))\n'
        f'\t\t(symbol "H3_1_1"\n{pins}\t\t)\n\t)\n)\n'
    )
    pads = "".join(f'\t(pad "{i + 1}" thru_hole circle (at 0 {2.54 * i:g}) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask"))\n' for i in range(3))
    boxes = ""
    if body is not None:
        x0, y0, x1, y1 = body
        boxes = (
            f'\t(fp_rect (start {x0:g} {y0:g}) (end {x1:g} {y1:g}) (stroke (width 0.1) (type solid)) (fill no) (layer "F.Fab"))\n'
            f'\t(fp_rect (start {x0 - 0.5:g} {y0 - 0.5:g}) (end {x1 + 0.5:g} {y1 + 0.5:g}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))\n'
        )
    (d / "H3.kicad_mod").write_text(
        '(footprint "H3"\n\t(layer "F.Cu")\n'
        '\t(property "Reference" "REF**" (at 0 -2.5 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))\n'
        '\t(property "Value" "H3" (at 0 8 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))\n'
        f"{boxes}{silk}{pads})\n"
    )
    decl = f"    symmetric={symmetric},\n" if symmetric is not None else ""
    (d / "part.py").write_text(
        "from pcbc import Component\n\npart = Component(\n    name='H3',\n    prefix='J',\n    mpn='H3',\n"
        f"    lcsc='{lcsc}',\n    footprint='H3.kicad_mod',\n    symbol='H3.kicad_sym',\n    kind='th',\n{decl})\n"
    )
    return d


def _header_board(tmp_path: Path, **kw) -> Path:
    _header_part(tmp_path, **kw)
    board = tmp_path / "b.py"
    write_split(board, 'from pcbc import *\nVCC = Power("VCC"); GND = Ground("GND"); S = Net("S")\nH3 = load("components/HDR/H3")\nH3("J1", P1=VCC, P2=S, P3=GND)\n'
                'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPlace("J1", at=(5, 5))\n')
    return board


def test_a_header_whose_pins_are_named_p1_matters_until_part_py_declares_it_symmetric(tmp_path: Path):
    """Round 5: on the waist board `pcbc check` failed J_SWD, J_UART and J_SALEAE (EasyEDA symbols name their pins P1..Pn)
    as orientation-sensitive and not their LCSC pair. The header turned is the same header: part.py declares it, G1
    measures it, and the check passes with the fact in its notes."""
    from pcbc.language import check_board

    fails = _check(_header_board(tmp_path))
    assert len(fails) == 2 and fails[0].startswith(
        "J1 (C42431790): its orientation matters (§4c G1: its pads fit turned 180 degrees with pad 1 (P1) on pad 3 (P3), pad 3 (P3) on pad 1 (P1))"
    ) and fails[1].startswith("J1 (C42431790): CPL rotation not registered: no JLC footprint for C42431790 on disk"), fails
    shutil.rmtree(tmp_path / "components")
    board = _header_board(tmp_path, symmetric="True")
    notes: list[str] = []
    assert check_board(board, notes=notes) == []
    assert (
        "J1 (C42431790): its own turned self by its part.py declaration (symmetric=True), measured: turned 180 degrees its pads fit "
        "with pad 1 (P1) on pad 3 (P3), pad 3 (P3) on pad 1 (P1), and its body box maps onto itself; so no orientation mark (§4c G1)"
    ) in notes, notes


def test_a_declared_header_with_no_jlc_land_keeps_kicads_rotation_with_gs_measured_turns(tmp_path: Path):
    from pcbc.language import load_board

    rec = next(i for i in load_board(_header_board(tmp_path, symmetric="True")).instances if i.ref == "J1").part.record
    assert rec.need == "none" and not rec.registration["fails"], rec
    assert rec.registration["fact"].endswith(
        "KiCad's rotation is written: turned 180 degrees the part is itself, and turned 90 no terminal lands on a pad (§4c G1)"
    ), rec.registration


def test_a_keyed_housing_declared_symmetric_fails_check_with_the_measurement(tmp_path: Path):
    fails = _check(_header_board(tmp_path, body=(-1.27, -2.5, 1.27, 6.35), symmetric="True"))
    assert (
        "J1 (C42431790): its part.py declares it its own turned self (symmetric=True), but turned 180 degrees its body box "
        "(-1.27, -2.5)-(1.27, 6.35) mm lands at (-1.27, -1.27)-(1.27, 7.58) mm, not on itself (§4c G1)"
    ) in fails, fails
    assert any(f.startswith("J1 (C42431790): its orientation matters") for f in fails), fails


def test_a_declaration_on_a_footprint_with_no_body_box_fails_check_with_the_fact(tmp_path: Path):
    """r5b refute: a keyed housing drawn on F.SilkS alone (no F.Fab, no F.CrtYd: `orient.body_box` None) declared
    symmetric=True was exempt, with the note "its body box maps onto itself" — a box nothing measured. The declaration
    is measured, not trusted (§4c G1): with no body box it fails the part, and no held note is written."""
    from pcbc.language import check_board
    from pcbc.orient import body_box

    key = '\t(fp_rect (start -1.5 -2.5) (end 1.5 6.6) (stroke (width 0.12) (type solid)) (fill no) (layer "F.SilkS"))\n'
    board = _header_board(tmp_path, body=None, symmetric="True", silk=key)
    assert body_box((tmp_path / "components" / "HDR" / "H3" / "H3.kicad_mod").read_text()) is None
    notes: list[str] = []
    fails = check_board(board, notes=notes)
    assert (
        "J1 (C42431790): its part.py declares it its own turned self (symmetric=True), but its footprint draws no body box "
        "(no F.Fab and no F.CrtYd drawing), so nothing measures its body turned 180 degrees (§4c G1)"
    ) in fails, fails
    assert any(f.startswith("J1 (C42431790): its orientation matters (§4c G1: its pads fit turned 180 degrees") for f in fails), fails
    assert not any("maps onto itself" in n for n in notes), notes
    # The same part undeclared is judged by its pin names as before (P1..P3 name no pad number: it matters).
    shutil.rmtree(tmp_path / "components")
    fails = _check(_header_board(tmp_path, body=None, silk=key))
    assert not any("declares" in f for f in fails) and any(f.startswith("J1 (C42431790): its orientation matters") for f in fails), fails


def test_a_box_header_declared_keyed_matters_though_its_pins_are_named_by_number(tmp_path: Path):
    """`symmetric=False` overrides the inference from pins named by their numbers (a box header's key is no body box)."""
    d = _header_part(tmp_path, symmetric="False")
    (d / "H3.kicad_sym").write_text((d / "H3.kicad_sym").read_text().replace('(name "P', '(name "'))
    board = tmp_path / "b.py"
    write_split(board, 'from pcbc import *\nVCC = Power("VCC"); GND = Ground("GND"); S = Net("S")\nH3 = load("components/HDR/H3")\nH3("J1", **{"1": VCC, "2": S, "3": GND})\n'
                'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPlace("J1", at=(5, 5))\n')
    fails = _check(board)
    assert any(f.startswith("J1 (C42431790): its orientation matters (§4c G1: its pads fit turned 180 degrees with pad 1 (1) on pad 3 (3)") for f in fails), fails
    (d / "part.py").write_text((d / "part.py").read_text().replace("    symmetric=False,\n", ""))
    assert _check(board) == []


@pytest.mark.parametrize("bad", ["'yes'", "(45,)", "(180.0,)", "1"])
def test_a_declaration_that_is_no_turn_is_refused_naming_it(tmp_path: Path, bad: str):
    from pcbc.circuit import load_part

    d = _header_part(tmp_path, symmetric=bad)
    with pytest.raises(ValueError, match=r"part\.py H3: symmetric=.* is not True, False or turns of 90, 180, 270 degrees"):
        load_part(d)


# ------------------------------------------------------------------ owner, 2026-10-26: refuse symmetric on non-interchangeable parts


RULE = (
    " — a part is declared its own turned self only where every pin a turn moves lands on an interchangeable pin, "
    "each typed passive or unspecified and named by its number alone (§4c G1)"
)


def _declared(tmp_path: Path, *, names=("P1", "P2", "P3"), types=("passive",) * 3, symmetric="True", prefix="J", kind="th") -> Path:
    """`_header_part`'s three-pad land with the symbol's pin names and types replaced (pin i on pad i; a name of None
    leaves pad i without a pin) and part.py's prefix and kind."""
    d = _header_part(tmp_path, symmetric=symmetric)
    sym = d / "H3.kicad_sym"
    text = sym.read_text()
    for i in range(3):
        old = f'\t\t\t(pin passive line (at -5.08 {2.54 * (1 - i):g} 0) (length 2.54) (name "P{i + 1}" (effects (font (size 1.27 1.27)))) (number "{i + 1}" (effects (font (size 1.27 1.27)))))\n'
        new = "" if names[i] is None else old.replace("pin passive", f"pin {types[i]}").replace(f'(name "P{i + 1}"', f'(name "{names[i]}"')
        assert old in text
        text = text.replace(old, new)
    sym.write_text(text)
    part = d / "part.py"
    part.write_text(part.read_text().replace("prefix='J'", f"prefix='{prefix}'").replace("kind='th'", f"kind='{kind}'"))
    return d


@pytest.mark.parametrize(
    "names, types, symmetric",
    [
        (("P1", "P2", "P3"), ("passive",) * 3, "True"),  # the waist board's J_UART: EasyEDA's P1..Pn, passive
        (("1", "2", "3"), ("passive",) * 3, "(180,)"),  # KiCad's Conn_01x03: named by number
        (("Pin_1", "Pin_2", "Pin_3"), ("unspecified",) * 3, "True"),
        (("VCC", "S", "GND"), ("power_in", "input", "power_in"), "False"),  # keyed: never refused
    ],
)
def test_a_declaration_on_interchangeable_pins_loads(tmp_path: Path, names, types, symmetric):
    from pcbc.circuit import load_part

    part = load_part(_declared(tmp_path, names=names, types=types, symmetric=symmetric))
    assert part.symmetric == {"True": (90, 180, 270), "(180,)": (180,), "False": ()}[symmetric]


@pytest.mark.parametrize(
    "names, types, prefix, kind, why",
    [
        (
            ("VCC", "S", "GND"), ("passive",) * 3, "J", "th",
            "turned 180 degrees pin VCC (pad 1, passive) lands on pin GND (pad 3, passive), pin GND (pad 3, passive) lands on pin VCC (pad 1, passive)",
        ),
        (
            ("1", "2", "3"), ("power_in", "input", "power_in"), "U", "ic",
            "turned 180 degrees pin 1 (pad 1, power_in) lands on pin 3 (pad 3, power_in), pin 3 (pad 3, power_in) lands on pin 1 (pad 1, power_in)",
        ),
        (
            ("P1", "P2", "P3"), ("passive", "passive", "output"), "J", "th",
            "turned 180 degrees pin P1 (pad 1, passive) lands on pin P3 (pad 3, output), pin P3 (pad 3, output) lands on pin P1 (pad 1, passive)",
        ),
        (
            ("P1", "P2", None), ("passive",) * 3, "J", "th",
            "turned 180 degrees pin P1 (pad 1, passive) lands on pad 3 (no pin), pad 3 (no pin) lands on pin P1 (pad 1, passive)",
        ),
        (
            ("1", "2", "3"), ("passive",) * 3, "D", "th",
            "it is a diode (prefix D)",
        ),
        (("1", "2", "3"), ("passive",) * 3, "J", "led", "it is a diode (kind led)"),
        (
            ("+", "2", "-"), ("passive",) * 3, "J", "th",
            "its pin + is the +; turned 180 degrees pin + (pad 1, passive) lands on pin - (pad 3, passive), pin - (pad 3, passive) lands on pin + (pad 1, passive)",
        ),
        (
            ("K", "2", "A"), ("passive",) * 3, "J", "th",
            "its pin K is a cathode; turned 180 degrees pin K (pad 1, passive) lands on pin A (pad 3, passive), pin A (pad 3, passive) lands on pin K (pad 1, passive)",
        ),
    ],
)
def test_a_declaration_on_pins_that_differ_is_a_load_error_naming_them(tmp_path: Path, names, types, prefix, kind, why):
    """Owner, 2026-10-26: "refuse symmetric on non-interchangeable parts". A turn that lands a pin on a pin of another
    function (a name of its own, a type other than passive), on a pad no pin has, or a diode or cathode at all, is
    refused when part.py loads, the pins named (§7b)."""
    from pcbc.circuit import load_part

    d = _declared(tmp_path, names=names, types=types, prefix=prefix, kind=kind)
    with pytest.raises(ValueError) as exc:
        load_part(d)
    assert str(exc.value) == f"part.py H3 ({d / 'part.py'}): symmetric=True is refused: {why}{RULE}"


def test_a_board_loading_a_part_declared_over_pins_that_differ_fails_to_load(tmp_path: Path):
    from pcbc.language import load_board

    _declared(tmp_path, names=("VCC", "S", "GND"), types=("power_in", "input", "power_in"), prefix="U", kind="ic")
    board = tmp_path / "b.py"
    write_split(board, 'from pcbc import *\nVCC = Power("VCC"); GND = Ground("GND"); S = Net("S")\nH3 = load("components/HDR/H3")\nH3("U1", VCC=VCC, S=S, GND=GND)\n'
                'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPlace("U1", at=(5, 5))\n')
    with pytest.raises(ValueError, match=r"symmetric=True is refused: turned 180 degrees pin VCC \(pad 1, power_in\) lands on pin GND \(pad 3, power_in\)"):
        load_board(board)


def test_the_place_stage_generates_no_mark_for_a_declared_header(tmp_path: Path):
    """The silk pass judges G1 on the same declaration the check does (`orient.part_kw`): a header declared its own turned
    self gets no pin-1 dot. (Read without the declaration, the place stage generated one: a filled F.SilkS circle.)"""
    from pcbc.build import build_job

    res = build_job(_header_board(tmp_path, symmetric="True", lcsc=""), upto="place", force=True)
    assert res["error"] is None and [s["stage"] for s in res["steps"]] == ["check", "sch", "place"], res
    gen = (tmp_path / "layout" / "b" / "placed" / "layout.gen.py").read_text()
    assert not [ln for ln in gen.splitlines() if 'layer="F.SilkS"' in ln], gen


@pytest.mark.parametrize(
    "same, fits, words",
    [
        ([180], [180], "turned 180 degrees the part is itself, and turned 90 no terminal lands on a pad"),
        ([90, 180, 270], [90, 180, 270], "turned 90 and 180 and 270 degrees the part is itself"),  # a 2x2 header declared symmetric=True
        ([], [], "no quarter turn of its pads lands a pin on another pin's pad"),
    ],
)
def test_the_cpl_note_of_a_part_whose_orientation_does_not_matter_says_the_turns_g1_measured(tmp_path: Path, same, fits, words):
    from pcbc.cpl import registration

    got = registration("J1", "C1", [], own=None, pins={}, need="none", shape=None, library={}, same=same, fits=fits)
    assert not got["fails"] and got["fact"].endswith(f"KiCad's rotation is written: {words} (§4c G1)"), got

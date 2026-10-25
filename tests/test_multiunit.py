"""Parts whose symbol has more than one unit (docs/schematic-layout.md §3.7): a dual op-amp loads, each unit is drawn as
its own sheet symbol with the part's one reference, KiCad reads exactly board.py's netlist from the sheet and its ERC is
clean, the BOM and CPL count the part once, `pcbc score` accepts it, and `schematic.core.py` names a unit as REF:UNIT.

The fixture (`tests/fixtures/multiunit/`) is three dual op-amps, one per way a library draws two units: U1 is the
TLV9062IDR as `pcbc fetch C398355` wrote it for the waist board (copied read-only from the waist trial, supply pins on
unit A); U2 has its supply pins as a unit of their own (unit C, KiCad's TL072 way); U3 has them on unit 0, shared by
both units. Each test names the mutation that kills it.
"""

from __future__ import annotations

import re
import shutil
from pathlib import Path

import pytest

from pcbc.circuit import load_part
from pcbc.language import check_board, load_board
from pcbc.sch_emit import _parts_from_design, emit_from_design
from pcbc.source import score_part, score_symbol
from pcbc.symbol import unit_letter

FIX = Path(__file__).resolve().parent / "fixtures" / "multiunit"
COMP = FIX / "components"
TLV = COMP / "TI" / "TLV9062IDR"


def _copy(tmp_path: Path, sch: str | None = None) -> Path:
    dst = tmp_path / "opamps"
    shutil.copytree(FIX, dst, ignore=shutil.ignore_patterns("layout", "__pycache__"))
    if sch is not None:
        (dst / "schematic.core.py").write_text(sch)
    return dst / "opamps.py"


def _symbols(sch: str) -> list[tuple[str, int, str, list[str]]]:
    """(lib_id, unit, Reference, pin numbers) of every placed part symbol in a sheet's text."""
    out = []
    for block in re.findall(r"\n\t\(symbol\n\t\t\(lib_id .*?\n\t\)", sch, re.S):
        lib = re.search(r'\(lib_id "([^"]+)"\)', block).group(1)
        unit = int(re.search(r"\(unit (\d+)\)", block).group(1))
        ref = re.search(r'\(property "Reference" "([^"]+)"', block).group(1)
        pins = re.findall(r'\(pin "([^"]+)"', block)
        out.append((lib, unit, ref, pins))
    return out


# ------------------------------------------------------------------------------------------------ load


def test_unit_letters_are_kicads():
    """Mutation: unit_letter off by one (1 -> B) or no carry past Z."""
    assert [unit_letter(u) for u in (1, 2, 3, 26, 27, 28, 52, 53)] == ["A", "B", "C", "Z", "AA", "AB", "AZ", "BA"]


def test_each_unit_lists_the_pins_it_draws_a_shared_pin_under_every_unit():
    """Mutation: drop `part.units =` from load_part, or drop unit 0's pins from each unit (unit_pins `shared`)."""
    assert load_part(TLV).units == {"A": ("OUTA", "INA-", "INA+", "VEE/GND", "VCC"), "B": ("INB+", "INB-", "OUTB")}
    assert load_part(COMP / "test" / "DUALPWR").units == {"A": ("OUTA", "INA-", "INA+"), "B": ("OUTB", "INB-", "INB+"), "C": ("V+", "V-")}
    assert load_part(COMP / "test" / "DUALSHARED").units == {"A": ("OUTA", "INA-", "INA+", "V+", "V-"), "B": ("OUTB", "INB-", "INB+", "V+", "V-")}


def test_a_one_unit_symbol_has_no_units():
    """Mutation: unit_pins returns {1: [...]} for a one-unit symbol (every part would be drawn as units)."""
    ldo = Path(__file__).resolve().parent / "fixtures" / "ldo"
    assert load_part(ldo).units == {}


def test_a_de_morgan_body_style_is_not_a_second_pin():
    """A symbol's alternate body style draws every pin again: the pad is listed once. Mutation: drop the dedupe in
    `_pins_from_text`."""
    from pcbc.symbol import _pins_from_text

    text = (TLV / "TLV9062IDR.kicad_sym").read_text()
    i = text.index('(symbol "TLV9062IDR_2_1"')
    from pcbc.sexp import matching_paren

    block = text[i : matching_paren(text, i) + 1]
    alt = block.replace('"TLV9062IDR_2_1"', '"TLV9062IDR_2_2"', 1)
    pins = _pins_from_text(text[:i] + block + "\n" + alt + text[i + len(block) :])
    assert pins["OUTB"].pads == ("7",)


# ------------------------------------------------------------------------------------------------ score / fetch


def test_score_accepts_the_fetched_dual_op_amp():
    """The waist board's TLV9062 scored 22/100 with two fails ('2 units', 'pins drawn on top of each other: 1/7, 2/6,
    3/5', which are pins of different units). Mutation: restore the units fail, or judge stacked pins over all units."""
    rep = score_part(TLV)
    assert [m for sev, m in rep["findings"] if sev == "fail"] == [], rep["findings"]
    assert rep["grade"] == "good"
    for d in ("DUALPWR", "DUALSHARED"):
        assert [m for sev, m in score_part(COMP / "test" / d)["findings"] if sev == "fail"] == []


def test_two_pins_of_one_unit_on_top_of_each_other_still_fail():
    """Judged unit by unit, a unit's own stacked pins are still a fail. Mutation: drop the stacked check for units."""
    text = (TLV / "TLV9062IDR.kicad_sym").read_text()
    # Move INB+ (pin 5, at -7.62 -2.54) onto INB- (pin 6, at -7.62 2.54), both on unit B.
    bad = text.replace("(at -7.62 -2.54 0)\n\t\t\t\t(length 5.08)\n\t\t\t\t(name \"INB+\"", "(at -7.62 2.54 0)\n\t\t\t\t(length 5.08)\n\t\t\t\t(name \"INB+\"")
    assert bad != text
    fails = [m for sev, m in score_symbol(bad)["findings"] if sev == "fail"]
    assert any("on top of each other" in m and ("5/6" in m or "6/5" in m) for m in fails), fails


def test_a_pin_name_two_units_draw_on_different_pads_fails():
    """KiCad's own TL072 names both units' inputs '+' and '-': bound by name, pads 3 and 5 would be one node. Mutation:
    drop `split_names` from score_symbol."""
    text = (COMP / "test" / "DUALPWR" / "DUALPWR.kicad_sym").read_text()
    bad = text.replace('"INA+"', '"+"').replace('"INB+"', '"+"')
    fails = [m for sev, m in score_symbol(bad)["findings"] if sev == "fail"]
    assert any("pin name '+'" in m and "A:3" in m and "B:5" in m for m in fails), fails
    # Supply pins every unit draws (unit 0) are one pin, not a split name.
    assert not [m for sev, m in score_symbol((COMP / "test" / "DUALSHARED" / "DUALSHARED.kicad_sym").read_text())["findings"] if "pin name" in m]


def test_fetch_writes_the_units_into_part_py():
    """Mutation: drop the `# Unit` lines from part_py_text."""
    from pcbc.source import _pins_geom, extract_main_symbol, part_py_text
    from pcbc.symbol import unit_pin_names

    sym = (TLV / "TLV9062IDR.kicad_sym").read_text()
    text = part_py_text(
        mpn="TLV9062IDR", manufacturer="TI", lcsc="C398355", category="Operational Amplifier", symbol="TLV9062IDR.kicad_sym",
        footprint="SOIC-8_L5.0-W4.0-P1.27-LS6.0-BL.kicad_mod", mod_text=(TLV / "SOIC-8_L5.0-W4.0-P1.27-LS6.0-BL.kicad_mod").read_text(),
        pins=_pins_geom(extract_main_symbol(sym)[1]), report={"grade": "good", "score": 92}, units=unit_pin_names(sym),
    )
    assert "# Unit A (REF:A in schematic.core.py): OUTA INA- INA+ VEE/GND VCC\n" in text
    assert "# Unit B (REF:B in schematic.core.py): INB+ INB- OUTB\n" in text
    compile(text, "part.py", "exec")


@pytest.mark.kicad
def test_fetch_of_the_dual_op_amp_writes_a_good_part_that_loads(tmp_path: Path):
    """`pcbc fetch C398355` end to end, easyeda2kicad stood in by a script writing the files it wrote for the waist
    board: the part scores good (it was bad, 22/100), its part.py lists each unit, and it loads with both units.
    Mutation: restore the units fail (the grade is bad)."""
    import stat

    from pcbc.source import fetch_lcsc

    sym = (TLV / "TLV9062IDR.kicad_sym").read_text()
    mod = (TLV / "SOIC-8_L5.0-W4.0-P1.27-LS6.0-BL.kicad_mod").read_text()
    fake = tmp_path / "easyeda2kicad"
    fake.write_text(
        "#!/usr/bin/env python3\nimport sys, pathlib\n"
        "out = pathlib.Path(sys.argv[sys.argv.index('--output') + 1])\n"
        f"out.write_text({sym!r})\n"
        "pretty = out.with_name(out.stem + '.pretty'); pretty.mkdir()\n"
        f"(pretty / 'SOIC-8_L5.0-W4.0-P1.27-LS6.0-BL.kicad_mod').write_text({mod!r})\n"
    )
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    r = fetch_lcsc("C398355", tmp_path / "components", easyeda2kicad=str(fake))
    assert r["score"]["grade"] == "good" and not [m for s, m in r["score"]["findings"] if s == "fail"], r["score"]
    text = Path(r["part_py"]).read_text()
    assert "library quality good" in text and "# Unit B (REF:B in schematic.core.py): INB+ INB- OUTB\n" in text, text
    assert load_part(Path(r["dir"])).units == load_part(TLV).units


# ------------------------------------------------------------------------------------------------ load + check


def test_the_board_checks_clean_and_each_op_amp_registers_once(tmp_path: Path):
    """check_board (pcb included: §4d registration) passes; before, each TLV9062 failed '2 units'. Mutation: restore
    the units fail."""
    board = _copy(tmp_path)
    assert check_board(board) == []
    d = load_board(board)
    for inst in d.instances:
        if inst.ref.startswith("U"):
            assert inst.part.record is not None and not getattr(inst.part.record, "fails", None), inst.ref


# ------------------------------------------------------------------------------------------------ the sheet


def test_each_unit_is_its_own_symbol_with_the_parts_reference(tmp_path: Path):
    """Mutation: emit `unit=1` for every unit, put the key ('U1:B') in the Reference field, or give a unit another
    unit's pins."""
    sch = emit_from_design(load_board(_copy(tmp_path)), title="opamps")
    got = sorted((ref, unit, lib, sorted(pins, key=int)) for lib, unit, ref, pins in _symbols(sch) if ref.startswith("U"))
    assert got == [
        ("U1", 1, "TLV9062IDR", ["1", "2", "3", "4", "8"]),
        ("U1", 2, "TLV9062IDR", ["5", "6", "7"]),
        ("U2", 1, "DUALPWR", ["1", "2", "3"]),
        ("U2", 2, "DUALPWR", ["5", "6", "7"]),
        ("U2", 3, "DUALPWR", ["4", "8"]),
        ("U3", 1, "DUALSHARED", ["1", "2", "3", "4", "8"]),
        ("U3", 2, "DUALSHARED", ["4", "5", "6", "7", "8"]),
    ]
    # The library symbol is written once, with every unit.
    assert sch.count('\t\t(symbol "TLV9062IDR"\n') == 1 and '(symbol "TLV9062IDR_2_1"' in sch


def test_a_unit_carries_only_its_own_drawing():
    """A unit's box is its own sub-symbol's: unit C of DUALPWR (the supply pins) is narrower than an op-amp unit.
    Mutation: lay a unit out from the whole symbol (parse_symbol_layout(raw_text))."""
    d = load_board(FIX / "opamps.py")
    by = {p.ref: p for p in _parts_from_design(d)}
    assert {"U2:A", "U2:B", "U2:C", "U1:A", "U1:B", "U3:A", "U3:B"} <= set(by)
    a, c = by["U2:A"].core_bbox, by["U2:C"].core_bbox
    assert (c[2] - c[0]) < (a[2] - a[0]) - 5
    assert by["U2:C"].shown == "U2C" and by["U2:C"].refdes == "U2" and by["U2:C"].unit == 3


def test_a_supply_unit_is_laid_out_with_its_parts_other_units(tmp_path: Path):
    """U2's supply unit hangs in U2's region, not in whichever IC region its rails pick. Mutation: drop the
    power-unit home in sch_auto._infer."""
    rep: dict = {}
    emit_from_design(load_board(_copy(tmp_path)), title="opamps", report=rep)
    region = {m: r.name for r in rep["_layout"].regions for m in r.members}
    assert region["U2:C"] in (region["U2:A"], region["U2:B"]), region


def test_a_path_station_on_a_unit_puts_its_part_with_that_unit(tmp_path: Path):
    """`Path("V3V3", "C3.1", "U3.V+")` names C3 as U3's decoupling: the sheet puts C3 in the region of the unit that
    draws V+ (U3:A), where without the Path the rail takes it to U1:A's. Mutation: map no Path station to its unit
    (`sch_auto._infer`'s `unit_pad`), and the station names U3, which no sheet symbol is."""
    board = _copy(tmp_path)

    def regions(text: str) -> dict:
        board.write_text(text)
        rep: dict = {}
        emit_from_design(load_board(board), title="opamps", report=rep)
        return {m: r.name for r in rep["_layout"].regions for m in r.members}

    plain = board.read_text()
    region = regions(plain)
    assert region["C3"] == region["U1:A"], region
    region = regions(plain + 'Path("V3V3", "C3.1", "U3.V+")\n')
    assert region["C3"] == region["U3:A"], region


@pytest.mark.kicad
def test_kicad_reads_board_pys_netlist_and_erc_is_clean(tmp_path: Path):
    """kicad-cli merges the units of one reference into one component: its netlist is board.py's, pin for pin, and its
    ERC has no error. Mutation: wire a shared pin on one unit only, or draw no supply unit (ERC: power pins missing)."""
    from pcbc.netcheck import check_erc, check_schematic

    board = _copy(tmp_path)
    sch = tmp_path / "opamps.kicad_sch"
    d = load_board(board)
    sch.write_text(emit_from_design(d, title="opamps"))
    assert check_schematic(d, sch) == []
    assert check_erc(sch)["errors"] == []


@pytest.mark.kicad
def test_kicad_draws_each_units_reference_as_the_layout_models_it(tmp_path: Path):
    """KiCad draws unit B of U1 as `U1B`; the layout's text box for it holds the same string, so the readability model
    matches every Reference to KiCad's own box and the sheet's hard numbers are 0. Mutation: model a unit's Reference
    as its key (`U1:A`, `sch_score._text_of`), and every unit's name goes unmatched."""
    from pcbc.netcheck import sheet_svg
    from pcbc.sch_score import kicad_vector, svg_texts, with_svg

    rep: dict = {}
    sch = tmp_path / "opamps.kicad_sch"
    sch.write_text(emit_from_design(load_board(_copy(tmp_path)), title="opamps", report=rep))
    svg = sheet_svg(sch)
    assert {"U1A", "U1B", "U2A", "U2B", "U2C", "U3A", "U3B"} <= {s for s, _box in svg_texts(svg)}
    refs = [o for o in rep["_sheet"].occupants if o.kind == "ref"]
    _occ, matched, unmatched = with_svg(refs, rep["_parts"], svg)
    assert (matched, unmatched) == (len(refs), 0) and len(refs) == 12  # seven units, two resistors, three capacitors
    assert kicad_vector(sch, rep, svg=svg)["hard"] == 0


# ------------------------------------------------------------------------------------------------ BOM / CPL


def test_the_bom_and_cpl_count_each_op_amp_once(tmp_path: Path):
    """Mutation: a footprint per unit (the BOM would list U1 twice)."""
    from conftest import placed_board

    from pcbc.cpl import stored_rows
    from pcbc.fab import jlc_bom

    board = _copy(tmp_path)
    text = placed_board("opamps", board).read_text()
    rows, missing = jlc_bom(text, {})
    tlv = [r for r in rows if r["LCSC Part #"] == "C398355"]
    assert [r["Designator"] for r in tlv] == ["U1,U2,U3"] and not missing
    cpl = [r for r in stored_rows(text, load_board(board)) if str(r.get("Designator", r.get("ref", ""))).startswith("U")]
    assert len(cpl) == 3, cpl


# ------------------------------------------------------------------------------------------------ schematic.core.py


@pytest.mark.parametrize(
    "line, want",
    [
        ('SchPlace("U2", below="U1:A")', "U2 is drawn as 3 symbols (U2:A, U2:B, U2:C); a SchPlace names one, as REF:UNIT"),
        ('SchPlace("U2:D", below="U1:A")', "U2 has units A, B, C, and no unit D"),
        ('SchPlace("R1:A", below="U1:A")', "R1 is one symbol (its part has one unit), and 'R1:A' names unit A"),
        ('SchPlace("U2:C", below="U2")', "U2 is drawn as 3 symbols (U2:A, U2:B, U2:C); below= names one"),
        ('SchText("U1", "Reference", at=(0, 5))', "U1 is drawn as 2 symbols (U1:A, U1:B); a SchText names one"),
        ('SchPlace("R1", to="U1:A.OUTB")', "unit A of U1 does not draw pin OUTB; unit B does"),
        ('SchLabel("OUT2", pin="U1:A.OUTB", side="right", stub=2.54)', "unit A of U1 does not draw pin OUTB; unit B does"),
        ('SchPlace("U1:A", to="R1.1", pin="OUTB")', "pin='OUTB': unit A of U1 does not draw pin OUTB; unit B does"),
        ('SchRegion("b", members=("U2", "R1"))\nSchRegion("a", members=("U2:A", "U2:B", "U2:C"))', "members names U2, and every unit of U2 is a member of another region by name (U2:A in SchRegion('a') at line 2"),
    ],
)
def test_a_unit_named_wrong_is_a_fact_naming_its_line(tmp_path: Path, line: str, want: str):
    """Mutation: drop the unit checks from sch_core.check_facts (the line would be laid out against no symbol)."""
    with pytest.raises(ValueError) as exc:
        load_board(_copy(tmp_path, sch=line + "\n"))
    assert "schematic.core.py:1:" in str(exc.value) and want in str(exc.value), str(exc.value)


def test_a_pin_named_on_the_part_finds_its_unit(tmp_path: Path):
    """``to="U1.OUTB"`` is pin OUTB of U1, which unit B draws: the line hangs R1 off U1:B. Mutation: drop
    `canonicalize` (the attach names U1, and no sheet symbol is U1)."""
    d = load_board(_copy(tmp_path, sch='SchPlace("R1", to="U1.OUTB")\nSchRegion("amp", members=("U1", "R1", "R2"))\n'))
    assert d.sch_places[0].to == "U1:B.OUTB"
    assert d.sch_regions[0].members == ("U1:A", "U1:B", "R1", "R2")
    rep: dict = {}
    emit_from_design(d, title="opamps", report=rep)
    region = {m: r.name for r in rep["_layout"].regions for m in r.members}
    assert region["U1:A"] == region["U1:B"] == region["R1"] == "amp"


def test_a_unit_named_in_one_region_leaves_the_rest_of_the_part_to_another(tmp_path: Path):
    """``members=("U2",)`` beside ``members=("U2:C",)``: the part's other units. Mutation: expand the bare reference to
    every unit (U2:C would be in two regions, refused)."""
    d = load_board(_copy(tmp_path, sch='SchRegion("amps", members=("U2",))\nSchRegion("supply", members=("U2:C",))\n'))
    assert [r.members for r in d.sch_regions] == [("U2:A", "U2:B"), ("U2:C",)]


def test_a_unit_lock_places_that_unit(tmp_path: Path):
    """``SchPlace("U2:C", below="U2:B")`` puts the supply unit under unit B. Mutation: key unit parts by the part's
    reference (both units would be one sheet part)."""
    rep: dict = {}
    d = load_board(_copy(tmp_path, sch='SchPlace("U2:C", below="U2:B")\n'))
    emit_from_design(d, title="opamps", report=rep)
    by = {p["ref"]: p for p in rep["parts"]}
    assert by["U2:C"]["y"] > by["U2:B"]["y"] and abs(by["U2:C"]["x"] - by["U2:B"]["x"]) < 15, (by["U2:B"], by["U2:C"])


def test_every_gen_line_pasted_into_the_core_gives_the_same_sheet(tmp_path: Path):
    """gen writes units as REF:UNIT and pins as REF:UNIT.PIN; read back as locks they are the sheet again (the fixed
    point of docs/schematic-layout.md §4). Mutation: gen writing a unit's lines under the part's reference."""
    from pcbc.sch_gen import gen_text

    board = _copy(tmp_path)
    rep: dict = {}
    first = emit_from_design(load_board(board), title="opamps", report=rep)
    lines = [ln for ln in gen_text(load_board(board), rep, "opamps").split("# The sheet, primitive by primitive")[0].splitlines() if ln.startswith("Sch")]
    assert any(ln.startswith('SchPlace("U2:C"') for ln in lines) and any('pin="U1:B.' in ln for ln in lines)
    (board.parent / "schematic.core.py").write_text("\n".join(lines) + "\n")
    assert emit_from_design(load_board(board), title="opamps") == first

"""docs/schematic-layout.md §3.3, §4: SETS of gen lines and '# auto:' attach lines pasted into schematic.core.py are a
fixed point, and the item-4 sheet facts of refute:sheet / refute:lock (2026-10-09).

Each test fails when the behaviour it pins is removed (the mutation that kills it is named in its docstring).
"""

from __future__ import annotations

import itertools
import shutil
from pathlib import Path

import pytest

from pcbc.language import load_board
from pcbc.sch_emit import _parts_from_design, emit_from_design
from pcbc.sch_gen import gen_text

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ROOT / "examples"


def _copy(tmp_path: Path, name: str, core: bool = True) -> Path:
    dst = tmp_path / name
    shutil.copytree(EXAMPLES / name, dst, ignore=shutil.ignore_patterns("layout"))
    board = dst / f"{name}.py"
    assert not board.is_symlink()
    if not core and (dst / "schematic.core.py").exists():
        (dst / "schematic.core.py").unlink()
    return board


def _ds2_copy(tmp_path: Path, core: bool = True) -> Path:
    from conftest import ds2_dir

    src = ds2_dir()
    if not (src / "ds2_addon.py").exists():
        pytest.skip("the DS2 Addon is not checked out here")
    dst = tmp_path / "ds2"
    shutil.copytree(src, dst, ignore=shutil.ignore_patterns("layout"))
    if not core and (dst / "schematic.core.py").exists():
        (dst / "schematic.core.py").unlink()
    return dst / "ds2_addon.py"


def _emit(board: Path) -> tuple[str, dict]:
    rep: dict = {}
    return emit_from_design(load_board(board), title="x", report=rep), rep


def _gen(board: Path, rep: dict) -> list[str]:
    return [ln for ln in gen_text(load_board(board), rep, "x").split("# The sheet, primitive by primitive")[0].splitlines() if ln.startswith("Sch")]


def _body(line: str) -> str:
    return line.split("  #")[0]


def _attach(line: str) -> str | None:
    c = line.split("  # ", 1)[1] if "  # " in line else ""
    return c[len("auto: "):] if c.startswith("auto: SchPlace(") else None


def _key(line: str) -> tuple:
    import ast

    call = ast.parse(_body(line).strip()).body[0].value
    f = call.func.id
    a = [ast.literal_eval(x) for x in call.args]
    kw = {k.arg: ast.literal_eval(k.value) for k in call.keywords}
    if f == "SchSheet":
        return (f,)
    if f in ("SchPlace", "SchRegion", "SchNet"):
        return (f, a[0])
    if f == "SchText":
        return (f, a[0], a[1])
    return (f, a[0], kw.get("pin"))


def _paste(core: Path, lines: list[str]) -> None:
    """Lines pasted as an author locks what he sees: over the line with the same key, in its place; a new key at the end."""
    new = {_key(ln): _body(ln) for ln in lines}
    old = core.read_text().splitlines() if core.exists() else []
    out, used = [], set()
    for ln in old:
        k = _key(ln) if ln.startswith("Sch") else None
        if k in new:
            if k not in used:
                out.append(new[k])
                used.add(k)
            continue
        out.append(ln)
    core.write_text("\n".join(out + [new[k] for k in new if k not in used]) + "\n")


# ------------------------------------------------------------------ inferred region lines


def _regions(board: Path, core_text: str | None):
    from pcbc import sch_auto

    if core_text is not None:
        (board.parent / "schematic.core.py").write_text(core_text)
    elif (board.parent / "schematic.core.py").exists():
        (board.parent / "schematic.core.py").unlink()
    d = load_board(board)
    kinds = {n.name: n.kind for n in d.nets.values()}
    parts = _parts_from_design(d, kinds)
    regs = sch_auto.infer_regions(d, parts, kinds)
    sch_auto._grid(regs, {p.ref: p for p in parts}, kinds)
    return sorted((r.name, tuple(r.members), tuple(r.anchors), r.hub, r.regulator, r.row, r.col, r.side) for r in regs)


@pytest.mark.parametrize("name", ["ds2", "node", "c3_usb"])
def test_any_set_of_inferred_region_lines_infers_the_other_regions_as_before(tmp_path: Path, name: str):
    """refute:lock (blocker, 2026-10-09): four of DS2's inferred region lines pasted together left two undeclared
    regions, inferred over the rest alone; the hub cut no longer split them, they merged and five parts went off the
    paper. A region line named `auto-...` with the members the auto-layout infers for it is that inferred region
    (`sch_auto.infer_regions`), so every subset of them gives every region its members, anchors, hub flag and grid
    cell as with none. Mutation: `neutral = set()` in infer_regions."""
    board = _ds2_copy(tmp_path, core=False) if name == "ds2" else _copy(tmp_path, name, core=False)
    _sheet, rep = _emit(board)
    lines = [_body(ln) for ln in _gen(board, rep) if ln.startswith('SchRegion("auto-')]
    assert len(lines) >= 3
    base = _regions(board, None)
    for k in range(1, len(lines) + 1):
        for pick in itertools.combinations(lines, k):
            assert _regions(board, "\n".join(pick) + "\n") == base, pick


@pytest.mark.parametrize("name", ["ds2"])
def test_four_inferred_region_lines_pasted_together_give_the_same_sheet(tmp_path: Path, name: str):
    """The refuter's case itself, drawn: DS2 with no core, gen's auto-J3, auto-J1, auto-J4 and auto-J5 lines pasted into
    an empty core (it was hard 7, parts off the paper)."""
    board = _ds2_copy(tmp_path, core=False)
    first, rep = _emit(board)
    gen = _gen(board, rep)
    picked = [ln for ln in gen if ln.startswith(('SchRegion("auto-J3"', 'SchRegion("auto-J1"', 'SchRegion("auto-J4"', 'SchRegion("auto-J5"'))]
    assert len(picked) == 4
    _paste(board.parent / "schematic.core.py", picked)
    again, rep2 = _emit(board)
    assert rep2["readability"]["hard"] == 0, rep2["readability"]["detail"]
    assert again == first


# ------------------------------------------------------------------ '# auto:' attach lines


@pytest.mark.parametrize("core", [True, False])
def test_every_attach_comment_alone_and_all_together_changes_nothing(tmp_path: Path, core: bool):
    """gen's header: "A '# auto:' comment is itself a core line (an attach lock instead of a pose)". refute:lock (major,
    2026-10-09): 76 of 147 such lines changed the sheet and 8 failed the build (buck's R_FB_TOP: wire 5V through the 5V
    symbol), because a core attach line was placed before every auto spec. A line equal to the auto-layout's own spec is
    met (`sch_auto.met_attaches`) and the part is placed in its turn. Mutation: met_attaches returns (design, {})."""
    board = _copy(tmp_path, "buck", core=core)
    first, rep = _emit(board)
    attach = [a for a in (_attach(ln) for ln in _gen(board, rep)) if a]
    assert len(attach) >= 10
    core_file = board.parent / "schematic.core.py"
    keep = core_file.read_text() if core_file.exists() else ""
    for line in attach + ["ALL"]:
        core_file.write_text(keep)
        _paste(core_file, attach if line == "ALL" else [line])
        again, rep2 = _emit(board)
        assert rep2["readability"]["hard"] == 0, (line, rep2["readability"]["detail"])
        assert again == first, line
    assert set(rep2["_layout"].met) == {_key(a)[1] for a in attach}


def test_an_attach_line_whose_side_the_placer_does_not_give_is_the_lock_it_says(tmp_path: Path):
    """A `beside` spec's side is the placer's choice on each pass. gen's line with the side it chose is met and changes
    nothing; a line naming another side is a lock, and the part stands on that side (`sch_emit._settle` forces it).
    Mutation: the `wrong` check in _settle removed (the line is then met and ignored)."""
    board = _copy(tmp_path, "buck", core=False)
    first, rep = _emit(board)
    line = next(a for a in (_attach(ln) for ln in _gen(board, rep)) if a and a.startswith('SchPlace("C_IN2"'))
    assert 'side="left"' in line, line
    core_file = board.parent / "schematic.core.py"
    _paste(core_file, [line])
    same, _r = _emit(board)
    assert same == first
    other = line.replace('side="left"', 'side="right"')
    core_file.write_text(other + "\n")
    moved, rep3 = _emit(board)
    assert moved != first
    spec = rep3["_layout"].specs["C_IN2"]
    assert (spec.source, spec.side, spec.line) == ("core", "right", 1)
    assert "C_IN2" not in rep3["_layout"].met


# ------------------------------------------------------------------ poses over their attach lines, with others


def test_a_pose_over_its_attach_line_with_a_pose_of_a_part_placed_after_it_changes_nothing(tmp_path: Path):
    """refute:lock (blocker, 2026-10-09): node's C_MCU pose pasted over its attach line `to="U1.3V3"` with R_LED's pose
    moved SW_RST and C_EN; on c3_usb the same with C_EN's pose moved six parts. Both differ from the sheet laid out
    without them; only C_MCU's explains the other (`sch_emit._causal_poses`), and applied alone it makes C_EN's come
    out as locked. Mutation: `_causal_poses` returns `now` (every differing pose applied at once)."""
    board = _copy(tmp_path, "c3_usb")
    first, rep = _emit(board)
    gen = _gen(board, rep)
    picked = [ln for ln in gen if ln.startswith(('SchPlace("C_MCU", at=', 'SchPlace("C_EN", at='))]
    assert len(picked) == 2
    _paste(board.parent / "schematic.core.py", picked)
    again, rep2 = _emit(board)
    assert rep2["readability"]["hard"] == 0
    assert again == first
    assert rep2["_applied_poses"] == {"C_MCU": next(i for i, ln in enumerate((board.parent / "schematic.core.py").read_text().splitlines(), 1) if ln.startswith('SchPlace("C_MCU"'))}


# ------------------------------------------------------------------ the paper


def test_the_paper_is_a_lock_of_a_drawn_value_met_when_the_extent_picks_it(tmp_path: Path):
    """gen writes `SchSheet(paper=...)`; a paper lock fixed for every pass of the layout loop changes how the passes rank
    (parts off a smaller paper). It is laid out without the lock and met when the extent picks the same paper.
    Mutation: the SchSheet entry dropped from `sch_gen.lock_bodies`."""
    from pcbc.sch_emit import relaxed
    from pcbc.sch_gen import lock_bodies

    board = _copy(tmp_path, "c3_usb")
    first, rep = _emit(board)
    sheet_line = next(ln for ln in _gen(board, rep) if ln.startswith("SchSheet("))
    _paste(board.parent / "schematic.core.py", [sheet_line])
    d = load_board(board)
    locks = lock_bodies(d, _parts_from_design(d, {n.name: n.kind for n in d.nets.values()}))
    assert [(stage, key) for stage, key, _b, _s in locks if key == ("SchSheet",)] == [(0, ("SchSheet",))]
    assert relaxed(d, locks, set()).sch_sheet.paper is None and d.sch_sheet.paper == rep["readability"]["paper"]
    again, _rep2 = _emit(board)
    assert again == first


# ------------------------------------------------------------------ junction dots (refute:sheet, minor)


def test_a_t_whose_third_arm_is_a_power_symbol_pin_gets_a_dot():
    """refute:sheet (2026-10-09): every T of two wire ends and a part pin had a dot, every T whose third arm was a power
    symbol's pin had none (buck (77.47, 34.29): the GND symbol on the PWR_FLAG-to-U1.1 wire). A power symbol's pin is a
    symbol pin like a part's (`_Sheet.hat_pins`). Mutation: `junction_points` back to `n >= 3 or (on_pin and n >= 2)`."""
    from pcbc.sch_emit import _Sheet, junction_points, wire_overlaps

    sheet = _Sheet([])
    sheet.add([(0.0, 0.0), (5.08, 0.0)], "GND")
    sheet.add([(5.08, 0.0), (10.16, 0.0)], "GND")
    assert junction_points(sheet) == []
    sheet.hat_pins.append((5.08, 0.0, "hat:GND:X.1"))
    assert junction_points(sheet) == [(5.08, 0.0)]
    assert wire_overlaps(sheet, []) == []  # three ways meet there: no stray dot
    _text, rep = _emit(EXAMPLES / "buck" / "buck.py")
    assert (77.47, 34.29) in [(round(x, 2), round(y, 2)) for x, y in junction_points(rep["_sheet"])]


# ------------------------------------------------------------------ names cut off from their part (refute:sheet, minor)


def test_cut_off_finds_a_wire_between_a_text_and_its_body():
    from pcbc.sch_emit import cut_off

    body = (289.56, 36.8, 297.18, 39.4)  # DS2's R4
    below = (291.0, 40.9, 295.7, 42.4)  # its Reference under the ADC_DRDY wire at y 40.64
    wire = (299.72, 40.64, 289.56, 40.64, "ADC_DRDY")
    assert cut_off([wire], below, body) == wire
    assert cut_off([wire], (291.0, 33.0, 295.7, 34.6), body) is None  # above: nothing between
    assert cut_off([(299.72, 45.0, 289.56, 45.0, "X")], below, body) is None  # the wire beyond the text


def test_ambiguous_names_counts_a_name_cut_off_from_its_part_by_a_wire():
    """refute:sheet: DS2's R4 Reference sat under the ADC_DRDY wire ("R4 47R | R5 47R") and ambiguous_names said 0,
    because the text was still nearest R4's body. A wire drawn between a name and its body counts the part.
    Mutation: the cut_off branch in sch_score.score removed."""
    from pcbc.sch_place import body_aabb
    from pcbc.sch_score import score

    _text, rep = _emit(EXAMPLES / "blinky" / "blinky.py")
    sheet, parts = rep["_sheet"], rep["_parts"]
    before = score(sheet, parts, rep, paper="A4")
    part = next(p for p in parts if p.ref == "R1")
    ref = next(o for o in sheet.occupants if o.owner == "R1" and o.kind == "ref")
    x0, y0, x1, y1 = body_aabb(part)
    bx0, by0, bx1, by1 = ref.box
    if bx0 >= x1:  # the name right of the body: a vertical wire between
        mx = (x1 + bx0) / 2.0
        sheet.segs.append((mx, min(y0, by0) - 1, mx, max(y1, by1) + 1, "ZZ"))
    elif bx1 <= x0:
        mx = (bx1 + x0) / 2.0
        sheet.segs.append((mx, min(y0, by0) - 1, mx, max(y1, by1) + 1, "ZZ"))
    elif by0 >= y1:
        my = (y1 + by0) / 2.0
        sheet.segs.append((min(x0, bx0) - 1, my, max(x1, bx1) + 1, my, "ZZ"))
    else:
        my = (by1 + y0) / 2.0
        sheet.segs.append((min(x0, bx0) - 1, my, max(x1, bx1) + 1, my, "ZZ"))
    after = score(sheet, parts, rep, paper="A4")
    assert after["ambiguous_names"] == before["ambiguous_names"] + 1, after["_ambiguous"]
    assert any("runs between R1 and its" in a for a in after["_ambiguous"])


def test_a_two_pin_name_is_placed_and_repaired_clear_of_wires_between_it_and_its_body():
    """buck's R_EN Reference and Value were drawn beyond the 5V wire, beside R_FB_TOP. A cut spot gives way to a clean
    one, and a name with none is a lint fact the layout loop repairs by pushing the part and the wire's owner.
    Mutation: the cut-off block in `_lint` removed (R_EN's name stays beyond the wire)."""
    from pcbc.sch_emit import cut_off
    from pcbc.sch_place import body_aabb

    _text, rep = _emit(EXAMPLES / "buck" / "buck.py")
    sheet = rep["_sheet"]
    parts = {p.ref: p for p in rep["_parts"]}
    for o in sheet.occupants:
        if o.kind in ("ref", "value") and o.owner in ("R_EN",):
            assert cut_off(sheet.segs, o.box, body_aabb(parts[o.owner])) is None, (o.owner, o.kind, o.box)
    assert not any("is cut off from" in i for i in rep["issues"])


# ------------------------------------------------------------------ one fact once; the lock a real move applies


def test_a_label_over_both_boxes_of_a_two_pin_symbol_is_one_collision(tmp_path: Path):
    """refute:lock (minor): buck's L1 posed onto U1's SW label reported `symbol L1 overlaps label SW at U1.2` twice (a
    two-pin symbol is drawn as its core and its body with the pins). Mutation: the `once` dedupe in sch_score removed."""
    board = _copy(tmp_path, "buck", core=False)
    _first, rep = _emit(board)
    region = next(ln for ln in _gen(board, rep) if ln.startswith("SchRegion("))
    (board.parent / "schematic.core.py").write_text(_body(region) + '\nSchPlace("L1", at=(5.08, 20.32), rotate=270, mirror=None)\n')
    _text, rep2 = _emit(board)
    facts = rep2["readability"]["detail"]["text_collisions"]
    assert len(facts) == len(set(facts)) == rep2["readability"]["text_collisions"], facts


def test_a_hard_finding_on_a_sheet_that_applies_locks_names_them(tmp_path: Path):
    """refute:lock (minor): buck's L1 locked near C_BOOT failed on `wire FB runs through 5V symbol at C_OUT2`, naming
    neither L1 nor its line. The error names every lock the sheet applies and the hard count without them.
    Mutation: `_applied_locks_fact` returns ""."""
    from pcbc.build import _applied_locks_fact

    board = _copy(tmp_path, "buck", core=False)
    _first, rep = _emit(board)
    region = next(ln for ln in _gen(board, rep) if ln.startswith("SchRegion("))
    (board.parent / "schematic.core.py").write_text(_body(region) + '\nSchPlace("L1", at=(5.08, 20.32), rotate=270, mirror=None)\n')
    _text, rep2 = _emit(board)
    assert rep2["readability"]["hard"] > 0
    fact = _applied_locks_fact(rep2)
    assert "schematic.core.py:2 (SchPlace('L1'))" in fact and "laid out without them it has 0 hard findings" in fact, fact
    assert _applied_locks_fact({}) == ""


# ------------------------------------------------------------------ node: 28 labels (item 5)


@pytest.mark.parametrize("core", [True, False])
def test_node_joins_the_led_and_the_boot_pins_by_wire(tmp_path: Path, core: bool):
    """Target (2026-10-09): node drew 29 labels against 28 by hand, because the switch under the EN node reached down
    across IO10's run to R_LED (or, with R_LED inside it, R_BOOT's). Of two parts that would take the same spot at a
    node the shorter takes it (C_EN under the node, SW_RST beside it, as the hand sheet hangs them), and both runs are
    wires. Mutation: `_span(by[m])` dropped from the hanger order in `sch_auto.region_specs`."""
    board = _copy(tmp_path, "node", core=core)
    _text, rep = _emit(board)
    labels = [o for o in rep["_sheet"].occupants if o.kind == "label"]
    assert rep["readability"]["labels"] <= 28
    assert sum(1 for o in labels if o.net == "LED") <= 1 and sum(1 for o in labels if o.net == "BOOT") <= 1
    assert rep["readability"]["hard"] == 0


def test_a_region_moved_down_past_a_locked_origin_never_lands_on_another_region(tmp_path: Path):
    """node with U1's pose 20.32 mm left of gen's: the mcu frame widens, the packed analog region moved down past it
    and onto the load region (20 hard findings, region frames overlapping). A packed frame moves past every frame it
    lands on, locked or packed (`sch_auto._pack`). Mutation: the `settled` list back to the locked frames only."""
    board = _copy(tmp_path, "node")
    _first, rep = _emit(board)
    gen = _gen(board, rep)
    reg = _body(next(ln for ln in gen if ln.startswith('SchRegion("mcu"')))
    pose = _body(next(ln for ln in gen if ln.startswith('SchPlace("U1"')))
    x = float(pose.split("at=(")[1].split(",")[0])
    pose = pose.replace(f"at=({pose.split('at=(')[1].split(',')[0]},", f"at=({x - 20.32:g},")
    _paste(board.parent / "schematic.core.py", [reg, pose])
    _text, rep2 = _emit(board)
    assert rep2["readability"]["region_frames"] == 0 and rep2["readability"]["hard"] == 0, rep2["readability"]["detail"]


def test_a_pose_tried_alone_that_explains_no_other_is_taken_back(tmp_path: Path):
    """node's C_BME pose pasted over its attach line `to="U4.VDD", gap=15.24` with R_SCL's pose: both differ from the
    sheet laid out without them, and placement alone picked R_SCL (pinned, it pushed the auto-placed C_BME onto its
    pose). Laid out, R_SCL made C_BME come out as locked no more than before, so it is taken back and C_BME is tried:
    then R_SCL comes out as locked (`sch_emit._settle`'s trials). Mutation: `back = set()` in _settle."""
    board = _copy(tmp_path, "node")
    first, rep = _emit(board)
    gen = _gen(board, rep)
    picked = [ln for ln in gen if ln.startswith(('SchPlace("C_BME", at=', 'SchPlace("R_SCL", at='))]
    assert len(picked) == 2
    _paste(board.parent / "schematic.core.py", picked)
    again, rep2 = _emit(board)
    assert again == first
    assert set(rep2["_applied_poses"]) == {"C_BME"}


# ------------------------------------------------------------------ file order (refute:sch-locks 2026-10-16)


def _core_with(core: Path, pose: str, above: str | None) -> None:
    """The core with `pose` in place of the line of the same key, written directly above the first line starting with
    `above` (None: in the replaced line's place)."""
    k = _key(pose)
    lines = [ln for ln in core.read_text().splitlines() if not (ln.startswith("Sch") and _key(ln) == k)]
    if above is None:
        old = core.read_text().splitlines()
        i = next(i for i, ln in enumerate(old) if ln.startswith("Sch") and _key(ln) == k)
        lines = old[:i] + [_body(pose)] + old[i + 1 :]
    else:
        i = next(i for i, ln in enumerate(lines) if ln.startswith(above))
        lines = lines[:i] + [_body(pose)] + lines[i:]
    core.write_text("\n".join(lines) + "\n")


@pytest.mark.parametrize("name", ["node", "c3_usb"])
@pytest.mark.parametrize("above", [None, 'SchPlace("C_MCU"', "SchRegion("])
def test_a_pose_changes_nothing_wherever_its_line_stands_in_the_file(tmp_path: Path, name: str, above: str | None):
    """refute:sch-locks (2026-10-16): C_MCU_HF's gen pose written over its attach line holds, but written above C_MCU's
    attach line (or at the top of the file) it was placed before C_MCU, explained off U1.3V3, and moved eight objects
    (exit 0, hard 0). The invariant: any set of gen lines in any order is a fixed point. A posed part is placed once
    every core-attached member it shares a net other than ground with is placed (`sch_auto._place_region`'s
    `wait_for`). Mutation: `wait_for = {}`."""
    board = _copy(tmp_path, name)
    first, rep = _emit(board)
    pose = next(ln for ln in _gen(board, rep) if ln.startswith('SchPlace("C_MCU_HF", at='))
    _core_with(board.parent / "schematic.core.py", pose, above)
    again, rep2 = _emit(board)
    assert rep2["readability"]["hard"] == 0, rep2["readability"]["detail"]
    assert again == first


def test_two_unedited_gen_lines_pasted_together_are_accepted_and_change_nothing(tmp_path: Path):
    """refute:sch-locks (2026-10-16), the ddmin core of a failing set: node's C_MCU_HF pose at the top of the core with
    gen's `SchPower("3V3", pin="R_EN.1", ...)` line at the bottom was refused (hard 1). Mutation: `wait_for = {}`."""
    board = _copy(tmp_path, "node")
    first, rep = _emit(board)
    gen = _gen(board, rep)
    pose = next(ln for ln in gen if ln.startswith('SchPlace("C_MCU_HF", at='))
    power = next(ln for ln in gen if ln.startswith('SchPower("3V3", pin="R_EN.1"'))
    core = board.parent / "schematic.core.py"
    _core_with(core, pose, "SchRegion(")
    core.write_text(core.read_text() + _body(power) + "\n")
    again, rep2 = _emit(board)
    assert rep2["readability"]["hard"] == 0, rep2["readability"]["detail"]
    assert again == first


@pytest.mark.parametrize(
    "name,core,line,want",
    [
        ("node", True, 'SchPlace("R_SDA", to="U4.SCK")', "SchPlace('R_SDA'): no pin of R_SDA is on net 'SCL' like U4.SCK (have 1=3V3, 2=SDA)"),
        ("node", False, 'SchPlace("R_SDA", to="U4.SCK")', "SchPlace('R_SDA'): no pin of R_SDA is on net 'SCL' like U4.SCK (have 1=3V3, 2=SDA)"),
        ("c3_usb", True, 'SchPlace("R_EN", to="U1.IO9")', "SchPlace('R_EN'): no pin of R_EN is on net 'BOOT' like U1.IO9 (have 1=3V3, 2=EN)"),
    ],
)
def test_an_attach_to_a_pin_of_a_net_the_part_is_not_on_is_refused_naming_its_line(tmp_path: Path, name: str, core: bool, line: str, want: str):
    """refute:sch-locks (2026-10-16): such a line crashed the layout with an AttributeError (`region_specs` stacked the
    next hanger at that node along a pin the line's part does not have on the net). docs/direction.md §7b: it is a
    fact naming the line. Mutation: `first_at` records every core `to=` line again."""
    from pcbc.language import check_board

    board = _copy(tmp_path, name, core=core)
    path = board.parent / "schematic.core.py"
    old = path.read_text() if path.exists() else ""
    path.write_text(old + line + "\n")
    n = len((old + line).splitlines())
    fails = check_board(board, pcb=False)
    assert fails == [f"schematic: schematic.core.py:{n}: {want}, and no pin= names the pin to hang there"]


@pytest.mark.parametrize(
    "line,want",
    [
        # pin= naming a pin of another net: R_SDA.2 is SDA, U4.SCK is SCL.
        ('SchPlace("R_SDA", to="U4.SCK", pin="2")', "SchPlace('R_SDA'): to='U4.SCK' is on net SCL, and pin='2' names R_SDA.2, which is on net SDA; the hanging pin and its target are on one net (R_SDA's pins: 1=3V3, 2=SDA)"),
        ('SchPlace("R_EN", to="U1.IO9", pin="2")', "SchPlace('R_EN'): to='U1.IO9' is on net BOOT, and pin='2' names R_EN.2, which is on net EN; the hanging pin and its target are on one net (R_EN's pins: 1=3V3, 2=EN)"),
        # A no-connect target, with pin=, without it, and as along=.
        ('SchPlace("R_LED", to="U1.IO2", pin="1")', "SchPlace('R_LED'): to='U1.IO2' names U1.IO2, a pin on no net (a no-connect); a part hangs at a pin of a net it has a pin on (R_LED's pins: 1=LED, 2=LED_A)"),
        ('SchPlace("R_LED", to="U1.IO2")', "SchPlace('R_LED'): to='U1.IO2' names U1.IO2, a pin on no net (a no-connect); a part hangs at a pin of a net it has a pin on (R_LED's pins: 1=LED, 2=LED_A)"),
        ('SchPlace("R_LED", along="U1.IO2", side="bottom")', "SchPlace('R_LED'): along='U1.IO2' names U1.IO2, a pin on no net (a no-connect); a part hangs at a pin of a net it has a pin on (R_LED's pins: 1=LED, 2=LED_A)"),
    ],
)
def test_an_attach_whose_relation_no_pose_meets_is_refused_naming_its_line(tmp_path: Path, line: str, want: str):
    """refute2:sch (2026-10-17): `pin=` naming a pin of another net, or a `to=`/`along=` target on no net, was accepted:
    the part hung elsewhere (R_SDA off the SDA wire at U4.SDI) and gen tagged that pose `# locked:` with the line, though
    the relation it states (the hanging pin on the target's net) was not met. docs/direction.md §7b: a fact naming the
    line, the nets and the part's pins. Mutation: `_refuse_unmet_relation` returns at once (every case is accepted)."""
    from pcbc.language import check_board

    board = _copy(tmp_path, "node")
    path = board.parent / "schematic.core.py"
    old = path.read_text()
    path.write_text(old + line + "\n")
    n = len((old + line).splitlines())
    fails = check_board(board, pcb=False)
    assert fails == [f"schematic: schematic.core.py:{n}: {want}"]


@pytest.mark.parametrize("pwr_at", [(217.17, 62.23), (236.22, 81.28)])
def test_two_locked_region_origins_whose_frames_overlap_are_refused_naming_both_lines(tmp_path: Path, pwr_at: tuple):
    """refute:sch-locks (2026-10-16): node's pwr and mcu regions both locked at (217.17, 62.23) were drawn one over the
    other, VBUS's wires met GND's, and `pcbc sch` failed as a netlist mismatch naming no line of schematic.core.py.
    Two locked origins whose frames overlap are a fact naming both lines, the origins and the overlap
    (`sch_emit._refuse_locked_frames`); one locked a little off the other is refused the same way. Mutation: the
    `_refuse_locked_frames(best)` call removed (the stacked sheet is then emitted)."""
    board = _copy(tmp_path, "node")
    core = board.parent / "schematic.core.py"
    lines = core.read_text().splitlines()
    i = next(i for i, ln in enumerate(lines) if ln.startswith('SchRegion("pwr"'))
    j = next(i for i, ln in enumerate(lines) if ln.startswith('SchRegion("mcu"'))
    lines[i] = lines[i][:-1] + f", at={pwr_at!r})"
    lines[j] = lines[j][:-1] + ", at=(217.17, 62.23))"
    core.write_text("\n".join(lines) + "\n")
    with pytest.raises(ValueError) as exc:
        _emit(board)
    msg = str(exc.value)
    assert msg.startswith(
        f"schematic.core.py:{i + 1} and schematic.core.py:{j + 1}: SchRegion('pwr') is locked at ({pwr_at[0]}, {pwr_at[1]}) "
        "and SchRegion('mcu') at (217.17, 62.23), and their frames overlap by "
    ), msg
    assert ": pwr (" in msg and ", mcu (" in msg


def test_two_locked_region_origins_apart_are_drawn(tmp_path: Path):
    """Every region line of node's gen pasted (every origin locked where the layout put it) changes nothing: the
    refusal above is about frames that overlap, not about two locked origins."""
    board = _copy(tmp_path, "node")
    first, rep = _emit(board)
    regs = [ln for ln in _gen(board, rep) if ln.startswith("SchRegion(")]
    assert len(regs) == 6
    _paste(board.parent / "schematic.core.py", regs)
    again, rep2 = _emit(board)
    assert again == first


# ------------------------------------------------------------------ names across a rail (refute:sch-locks 2026-10-16)


def test_cut_off_counts_a_wire_on_the_edge_of_the_body_box():
    """A two-pin part's box runs to its pin ends, so a rail through a pin end lies on the box's edge. refute:sch-locks
    (2026-10-16, from KiCad's SVG): node-auto's C_3V3_HF named above the 3V3 rail that runs through its top pin end, and
    DS2's C12 named left of the AIN3 wire that drops into its left pin end; cut_off needed the wire strictly inside and
    found neither. Mutation: `_between` strict at the body's edge."""
    from pcbc.sch_emit import cut_off

    body = (297.92, 30.48, 301.52, 35.56)  # node-auto's C_3V3_HF, pin end to pin end
    name = (302.47, 28.52, 311.18, 29.91)  # its Reference as KiCad drew it
    rail = (299.72, 30.48, 312.42, 30.48, "3V3")
    assert cut_off([rail], name, body) == rail
    assert cut_off([rail], (302.47, 31.5, 311.18, 32.9), body) is None  # beside the body: the rail is not between
    c12 = (39.37, 115.04, 44.45, 118.64)
    drop = (39.37, 106.68, 39.37, 116.84, "AIN3")
    assert cut_off([drop], (35.01, 116.0, 38.22, 117.3), c12) == drop
    assert cut_off([(30.0, 106.68, 30.0, 120.0, "X")], (35.01, 116.0, 38.22, 117.3), c12) is None  # beyond the text


def test_ambiguous_names_counts_a_value_nearer_another_body_than_its_own():
    """refute:sch-locks (2026-10-16): node-auto's C_MCU_HF printed its Value 0.69 mm over C_BME and 11.2 mm from its own
    body; the nearest-other-body test read only References. Mutation: the test limited to `o.kind == "ref"` again."""
    from pcbc.sch_place import body_aabb
    from pcbc.sch_score import score

    _text, rep = _emit(EXAMPLES / "blinky" / "blinky.py")
    sheet, parts = rep["_sheet"], rep["_parts"]
    before = score(sheet, parts, rep, paper="A4")
    assert not any("R1's Value" in a for a in before["_ambiguous"])
    other = next(p for p in parts if p.ref != "R1")
    ox0, oy0, ox1, oy1 = body_aabb(other)
    val = next(o for o in sheet.occupants if o.owner == "R1" and o.kind == "value")
    w, h = val.box[2] - val.box[0], val.box[3] - val.box[1]
    val.box = (ox1 + 0.2, oy0, ox1 + 0.2 + w, oy0 + h)
    after = score(sheet, parts, rep, paper="A4")
    assert any(a.startswith(f"R1's Value is 0.20 mm from {other.ref} and ") for a in after["_ambiguous"]), after["_ambiguous"]


def _between_any(segs, text, body) -> list:
    """Independent of `cut_off`: the wires that cross the gap between a name's box and its part's body box, edges of the
    body box included (a horizontal wire with y in the vertical gap and x over the overlap of the two boxes' spans, or
    the vertical counterpart)."""
    tx0, ty0, tx1, ty1 = text
    bx0, by0, bx1, by1 = body
    out = []
    for x0, y0, x1, y1, net in segs:
        if abs(y0 - y1) < 1e-6:
            gap = (ty1, by0) if ty1 <= by0 else (by1, ty0) if ty0 >= by1 else None
            span = (max(tx0, bx0), min(tx1, bx1))
            if span[0] > span[1]:
                span = (min(tx1, bx1), max(tx0, bx0))
            if gap and gap[0] < y0 <= gap[1] + 1e-6 if ty1 <= by0 else gap and gap[0] - 1e-6 <= y0 < gap[1]:
                if min(x0, x1) <= span[1] and max(x0, x1) >= span[0]:
                    out.append((x0, y0, x1, y1, net))
        elif abs(x0 - x1) < 1e-6:
            gap = (tx1, bx0) if tx1 <= bx0 else (bx1, tx0) if tx0 >= bx1 else None
            span = (max(ty0, by0), min(ty1, by1))
            if span[0] > span[1]:
                span = (min(ty1, by1), max(ty0, by0))
            if gap and gap[0] < x0 <= gap[1] + 1e-6 if tx1 <= bx0 else gap and gap[0] - 1e-6 <= x0 < gap[1]:
                if min(y0, y1) <= span[1] and max(y0, y1) >= span[0]:
                    out.append((x0, y0, x1, y1, net))
    return out


@pytest.mark.parametrize("name,refs", [("node", ("C_3V3_HF", "C_MCU_HF")), ("c3_usb", ("C_3V3_HF",))])
def test_the_hf_caps_on_the_auto_sheets_are_named_on_their_own_side_of_the_rail(tmp_path: Path, name: str, refs: tuple):
    """refute:sch-locks (2026-10-16): with no core, node's C_3V3_HF and C_MCU_HF (c3_usb's C_3V3_HF) were named above
    the 3V3 rail that runs through their top pin ends, the Value printed over the next cap. A spot with a wire between
    the name and the body gives way to a clean one (`_place_passive_text`), which needs `cut_off` to see a wire on the
    body box's edge. Checked here by an independent comparator, and each name nearer its own body than any other.
    Mutation: `_between` strict at the body's edge."""
    from pcbc.sch_place import body_aabb
    from pcbc.sch_score import _gap

    board = _copy(tmp_path, name, core=False)
    _text, rep = _emit(board)
    sheet, parts = rep["_sheet"], rep["_parts"]
    bodies = {p.ref: body_aabb(p) for p in parts}
    for ref in refs:
        for o in [o for o in sheet.occupants if o.owner == ref and o.kind in ("ref", "value")]:
            assert _between_any(sheet.segs, o.box, bodies[ref]) == [], (ref, o.kind, o.box)
            own = _gap(o.box, bodies[ref])
            # No other body nearer by more than the score's 0.5 mm (C_MCU_HF's Reference ends 0.56 mm from C_BME's box
            # and 0.80 mm from its own: side by side, not across a rail).
            assert all(_gap(o.box, b) + 0.5 >= own for r, b in bodies.items() if r != ref), (ref, o.kind)


def test_two_supply_pins_at_the_power_wire_limit_are_wired():
    """A supply net is wired only by one straight run of at most 15.24 mm. Two pins 15.24 mm apart are
    15.240000000000009 apart in floats (302.26 - 287.02), and `d <= limit` left them to a power symbol each: node-auto's
    3V3 caps, pushed one grid step apart so their names clear the rail, lost the rail (4 extra symbols). Mutation:
    `d <= limit` without `_EPS` in `_annotate`."""
    from pcbc.sch_emit import Part, PinDef, _annotate

    def cap(ref: str, x: float) -> Part:
        box = (-1.016, -2.54, 1.016, 2.54)
        return Part(
            ref, "Device:C", ref, "c",
            [PinDef("1", "1", 0.0, 3.81, 270, "3V3"), PinDef("2", "2", 0.0, -3.81, 90, "GND")],
            x=x, y=33.02, core_bbox=box, body_bbox=box, bbox=box, hw=1.016, hh=2.54,
        )

    a, b = cap("C1", 287.02), cap("C2", 302.26)
    assert b.x - a.x > 15.24
    drawn, lint = _annotate([a, b], {"3V3": "power", "GND": "ground"}, {}, 25.4)
    sheet = lint["_sheet"]
    rail = [s for s in sheet.segs if s[4] == "3V3" and abs(s[1] - 29.21) < 1e-6 and abs(s[3] - 29.21) < 1e-6]
    assert [(min(s[0], s[2]), max(s[0], s[2])) for s in rail] == [(287.02, 302.26)], sheet.segs


def test_two_poses_whose_hangers_hang_off_each_other_are_placed(tmp_path: Path):
    """The round's own harness (sets, seed 13) broke the first form of `wait_for`: node-auto's C_3V3_HF and C_BME
    poses with gen's attach lines for C_MCU (along C_3V3_HF.1) and C_OPA (along C_BME.1) — C_3V3_HF waited for C_OPA,
    which waits for C_BME, which waited for C_MCU, which waits for C_3V3_HF, and check_board refused the core as
    "SchPlace waits on a part that is never placed". A part whose attach chain runs through a posed part is not waited
    for. Mutation: `_after_a_pose` returns False."""
    from pcbc.language import check_board

    board = _copy(tmp_path, "node", core=False)
    first, rep = _emit(board)
    gen = _gen(board, rep)
    picks = [ln for ln in gen if ln.startswith(('SchRegion("auto-U2"', 'SchPlace("C_3V3_HF", at=', 'SchPlace("C_BME", at='))]
    picks += [a for a in (_attach(ln) for ln in gen) if a and a.startswith(('SchPlace("C_MCU",', 'SchPlace("C_OPA",'))]
    assert len(picks) == 5, picks
    _paste(board.parent / "schematic.core.py", picks)
    assert check_board(board, pcb=False) == []
    again, rep2 = _emit(board)
    assert rep2["readability"]["hard"] == 0, rep2["readability"]["detail"]
    assert again == first


def test_a_lock_in_one_region_leaves_the_other_regions_as_they_were(tmp_path: Path):
    """refute2:sch (2026-10-17): c3_usb's core plus `SchPlace("R_EN", to="U1.3V3")` above C_MCU's line (R_EN.1 is 3V3,
    so the relation is met) failed on `wire VBUS runs through GND symbol at U2`: the lock is in region mcu, but a hard
    finding on a 3V3 wire there sent every part on net 3V3 to the repair loop, pwr's C_VBUS and C_3V3 among them, and
    they came out wrong way up. A wire's finding now involves the parts that wire piece joins (`sch_score._joined_by`):
    the sheet has no hard finding and every part outside mcu keeps its base pose. Mutation: `_joined_by` returns its
    `fallback` (every part on the net) - hard 1 again, C_VBUS and C_3V3 move."""
    def poses(board):
        _sheet, rep = _emit(board)
        lay = rep["_layout"]
        origin = {r.name: r.origin for r in lay.regions}
        return rep, {
            p["ref"]: (lay.region_of[p["ref"]].name, round(p["x"] - origin[lay.region_of[p["ref"]].name][0], 2),
                       round(p["y"] - origin[lay.region_of[p["ref"]].name][1], 2), p["rot"], p["mirror"])
            for p in rep["parts"]
        }

    base_rep, base = poses(_copy(tmp_path / "a", "c3_usb"))
    board = _copy(tmp_path / "b", "c3_usb")
    core = board.parent / "schematic.core.py"
    lines = core.read_text().splitlines()
    i = next(i for i, ln in enumerate(lines) if ln.startswith('SchPlace("C_MCU"'))
    lines.insert(i, 'SchPlace("R_EN", to="U1.3V3")')
    core.write_text("\n".join(lines) + "\n")
    rep, got = poses(board)
    assert base_rep["readability"]["hard"] == 0
    assert rep["readability"]["hard"] == 0, rep["readability"]["detail"]
    moved = sorted(r for r in base if base[r] != got[r])
    assert moved and all(base[r][0] == "mcu" for r in moved), moved


def test_a_hard_finding_from_an_attach_lock_names_its_line(tmp_path: Path):
    """refute2:sch (2026-10-17): a hard finding caused by an attach lock (`to=`/`along=`/`gap=`) never named its
    schematic.core.py line: `build._applied_locks_fact` names only locks of drawn values. node's C_BME line written with
    gap=0 puts U4's 3V3 and GND symbols over each other; the refusal now names that line, measured by laying the sheet
    out without it (`sch_emit.relation_causes`: a line is named when its absence takes a finding off the sheet; the count
    alone can stay, node without the line has another). Mutation: `relation_causes` returns None (the fact is empty)."""
    from pcbc.build import _relation_locks_fact

    board = _copy(tmp_path, "node")
    core = board.parent / "schematic.core.py"
    lines = core.read_text().splitlines()
    n = next(i for i, ln in enumerate(lines) if ln.startswith('SchPlace("C_BME"')) + 1
    lines[n - 1] = 'SchPlace("C_BME", to="U4.VDD", gap=0)'
    core.write_text("\n".join(lines) + "\n")
    _sheet, rep = _emit(board)
    assert rep["readability"]["detail"] == {"wire_through_text": ["wire GND runs through 3V3 symbol at U4"]}
    fact = _relation_locks_fact(load_board(board), rep)
    assert fact == (
        f'; the findings come from the lock at schematic.core.py:{n} (SchPlace("C_BME", to="U4.VDD", gap=0)): '
        "without it 1 of the 1 hard finding pcbc's text boxes give is gone (that sheet has 1 hard finding)"
    )


DS2_OWNER_REGIONS = """\
SchRegion("inputs", title="Inputs", col=0, members=("J2", "J5", "J4", "R6", "R7", "C7", "C8", "C9", "R8", "R9", "C10", "C11", "C12", "R1", "R2", "C1", "C2", "C3"))
SchRegion("adc", title="ADC", col=1, members=("U1", "C4", "C5", "C6", "R10", "R3", "R4", "R5"))
SchRegion("edge", title="EdgeBoard", col=2, members=("J1", "J3"))
"""


def test_ds2_with_the_owners_regions_and_no_other_line_is_readable(tmp_path: Path):
    """refute2:sch (2026-10-17): the owner's DS2 core puts R3, R4 and R5 in region adc (the suite's DS2_SCH_CORE has them
    in edge). With his three SchRegion lines alone the sheet failed on `wire 3V3 runs through VDDA symbol at U1`: U1's
    3V3 and VDDA symbols on DVDD and AVDD (adjacent pins) had no clean spot between R5, hung down off GPIO2/DRDY 12.7 mm
    out, and the AIN labels below, and the repair loop moved nothing (U1 is not movable). A boxed-in power symbol now
    involves the hangers of its part within `sch_score.HAT_ROOM`. Mutation: HAT_ROOM = 0 (no hanger is involved) - hard 1."""
    board = _ds2_copy(tmp_path)
    (board.parent / "schematic.core.py").write_text(DS2_OWNER_REGIONS)
    _sheet, rep = _emit(board)
    assert rep["readability"]["hard"] == 0, rep["readability"]["detail"]


# The owner's DS2 schematic.core.py as he migrated it (2026-10-10), verbatim: the lines below are his line numbers.
DS2_OWNER_CORE = """\
# Schematic: groups in order, parts hung off pins. The tool stacks the
# headers, picks a free side, and fits each box.
SchRegion("inputs", title="Inputs", col=0, members=("J2", "J5", "J4", "R6", "R7", "C7", "C8", "C9", "R8", "R9", "C10", "C11", "C12", "R1", "R2", "C1", "C2", "C3"))
SchPlace("J2", mirror="y")
SchPlace("J5", below="J2", mirror="y")
SchPlace("J4", below="J5", mirror="y")
SchPlace("R6", to="J2.3")
SchPlace("R7", to="J2.4")
SchPlace("C7", to="R6.2")
SchPlace("C8", to="R6.2")
SchPlace("C9", to="R7.2")
SchPlace("R8", to="J5.1")
SchPlace("R9", to="J5.2")
SchPlace("C10", to="R8.2")
SchPlace("C11", to="R8.2")
SchPlace("C12", to="R9.2")
SchPlace("R1", to="J4.1")
SchPlace("R2", to="J4.2")
SchPlace("C1", to="R1.2")
SchPlace("C2", to="R1.2")
SchPlace("C3", to="R2.2")

SchRegion("adc", title="ADC", col=1, members=("U1", "C4", "C5", "C6", "R10", "R3", "R4", "R5"))
SchPlace("U1")
SchPlace("C5", to="U1.DVDD")
SchPlace("C6", along="C5.1", side="bottom")
SchPlace("C4", to="U1.AVDD")
SchPlace("R10", to="U1.~{RESET}")
SchPlace("R3", to="U1.RX")
SchPlace("R4", to="U1.TX")
SchPlace("R5", to="U1.GPIO2/~{DRDY}")

SchRegion("edge", title="EdgeBoard", col=2, members=("J1", "J3"))
SchPlace("J1", mirror="y")
SchPlace("J3", below="J1", mirror="y")

# The path is longer than the 25.4 mm sheet default, so these three are one wire each.
SchNet("AIN3", wire_mm=220)
SchNet("ADC_DRDY", wire_mm=40)
SchNet("UART_TX", wire_mm=120)
"""


def test_the_owners_ds2_core_stops_only_on_its_ain3_wire_and_names_that_line(tmp_path: Path):
    """The owner's DS2 core stopped at sch with 5 hard findings, naming :25 `SchPlace("C5", to="U1.DVDD")`, :27
    `SchPlace("C4", to="U1.AVDD")` and :38 `SchNet("AIN3", wire_mm=220)` (refute2:sch 2026-10-17). :25 and :27 are met now
    (C4, C5, C6, R5 and R4 nest down off U1's right side, `sch_auto._place_region`): one finding is left, AIN3's wire
    into U1.6 through the VSS symbol of U1.5 (AVSS) one pin above, and the refusal names :38 alone (round 4, ds2-r4:
    pcbc's boxes hard 1, measured `verify/r4-ds2/`). Mutation: no SchNet line is tried (`limits_of = []`) - nothing named."""
    from pcbc.build import _relation_locks_fact

    board = _ds2_copy(tmp_path)
    (board.parent / "schematic.core.py").write_text(DS2_OWNER_CORE)
    _sheet, rep = _emit(board)
    assert rep["readability"]["detail"] == {"wire_through_text": ["wire AIN3 runs through VSS symbol at U1"]}, rep["readability"]["detail"]
    fact = _relation_locks_fact(load_board(board), rep)
    assert fact == (
        '; the findings come from the lock at schematic.core.py:38 (SchNet("AIN3", wire_mm=220)): '
        "without it 1 of the 1 hard finding pcbc's text boxes give is gone (that sheet has 0 hard findings)"
    ), fact


@pytest.mark.kicad
def test_the_owners_ds2_refusal_names_only_the_lines_kicads_drawing_confirms(tmp_path: Path):
    """Round 3: the build's refusal on the owner's unedited DS2 core named :4 `SchPlace("J2", mirror="y")` and :15
    `SchPlace("C11", to="R8.2")` beside :25, :27 and :38, lines KiCad's drawing does not confirm. A screened line is named
    only when the sheet laid out without it, drawn and scored by KiCad as the gate scores it, has lost one of the gated
    findings with no more hard findings. Round 4 (ds2-r4): KiCad's drawing of his core has 1 hard finding (it had 5), the
    AIN3 wire through U1.5's VSS symbol, and only :38 is named, with what every spot of that symbol meets
    (`sch_emit._hat_blocked_fact`): its wire is the lock, and the symbol cannot stand clear of it (measured
    `verify/r4-ds2/`). Mutation: every screened line confirmed (KiCad unasked) - more lines named; the spots fact dropped
    (`hat_blocked` empty) - the fact loses its parenthesis."""
    from pcbc.build import _kicad_findings, _relation_locks_fact

    board = _ds2_copy(tmp_path)
    (board.parent / "schematic.core.py").write_text(DS2_OWNER_CORE)
    design = load_board(board)
    _sheet, rep = _emit(board)
    hard, gated = _kicad_findings(design, "ds2_addon")
    assert (hard, gated) == (1, ["wire_through_text: wire AIN3 runs through VSS symbol at U1"]), gated
    fact = _relation_locks_fact(design, rep, gated, name="ds2_addon")
    named = sorted(int(n) for n in __import__("re").findall(r"schematic\.core\.py:(\d+) \(", fact))
    assert named == [38], fact
    assert fact.startswith(
        '; the findings come from the lock at schematic.core.py:38 (SchNet("AIN3", wire_mm=220)): laid out without it, '
        "KiCad's drawing of that sheet has 0 hard findings, and this one is gone: wire_through_text: wire AIN3 runs through "
        "VSS symbol at U1 (each of the 17 spots for the VSS symbol on U1.5 (AVSS) touches something; the spots meet "
    ), fact
    assert "wire AIN3 (6)" in fact, fact


def _ds2_owner_sheet(tmp_path: Path, blank: tuple = ()) -> tuple[dict, dict, object]:
    """The owner's DS2 core with the given lines blanked (every other line keeps its number): the report, the parts by
    ref and the drawn sheet."""
    board = _ds2_copy(tmp_path)
    lines = DS2_OWNER_CORE.split("\n")
    for n in blank:
        lines[n - 1] = ""
    (board.parent / "schematic.core.py").write_text("\n".join(lines))
    _sheet, rep = _emit(board)
    return rep, {p.ref: p for p in rep["_parts"]}, rep["_sheet"]


def test_the_owners_ds2_core_without_its_ain3_wire_lays_out_his_locks_readably(tmp_path: Path):
    """The owner's DS2 core with only :38 `SchNet("AIN3", wire_mm=220)` blanked: hard 0 (round 4, ds2-r4; before, :25 and
    :27 had to go too: `verify/r2-sch/ds2.md`). His locks C4 to U1.AVDD (pin 12) and C5 to U1.DVDD (pin 13), with R3, R4 and
    R5 hung off pins 16, 15 and 14 of the same side, are met as an engineer draws them:
    - a nest: C4 nearest, then C5 with C6 beside it, then R5 and R4, each hanging down past the pins below it, and R3 up
      off the top pin (`sch_auto._place_region` orders it, `sch_place._apply_attach` keeps the outer ones' first pose and
      clear of the inner ones' names, and a series resistor with nest neighbours hangs instead of lying in line);
    - U1.DVDD wired to C5.1 although 3V3 is a supply and they are farther apart than the 15.24 mm power limit (his line
      hangs C5 there; the symbol U1.13 would carry has no spot between pins 14 and 12);
    - C4 standing far enough out that VDDA's symbol and flag turn down on its wire past the AIN labels
      (`sch_place._symbol_room`): C5's 3V3 wire runs over C4's pin, one pin up.
    Mutations, each failing here: no nest order (`nest_waits` False), the second cap flips as before (`under` ignored),
    no room for an inner hanger's name (C4's name cut off by its VDDA wire, R5's beside R4: ambiguous names 2 -> 4), the
    pull ignores that room (2 -> 3), crowded series resistors lie in line, the supply attach not wired, no symbol room, no far flag spots, the outer
    hanger's first pose kept only 12.7 mm, nest members flipped by the loop (`verify/r4-ds2/mutations-*.txt`)."""
    rep, by, sheet = _ds2_owner_sheet(tmp_path, blank=(38,))
    assert rep["readability"]["hard"] == 0, rep["readability"]["detail"]
    # Each nest hanger's name reads as its own (measured round 4: C6's Value beside C5 is C6 hung `along` C5, and R6 is
    # in the inputs region).
    assert rep["readability"]["_ambiguous"] == ["C6's Value is 1.51 mm from C5 and 3.64 mm from C6", "R6's Value is 1.09 mm from R7 and 1.90 mm from R6"], rep["readability"]["_ambiguous"]
    from pcbc.sch_place import body_aabb, pin_world

    def pin(ref, num):
        return pin_world(by[ref], next(p for p in by[ref].pins if p.number == num))

    def hangs_down(ref, net):
        p = next(q for q in by[ref].pins if q.net == net)
        _x, y = pin_world(by[ref], p)
        return y < (body_aabb(by[ref])[1] + body_aabb(by[ref])[3]) / 2.0

    for ref, net in (("C4", "VDDA"), ("C5", "3V3"), ("C6", "3V3"), ("R5", "ADC_DRDY"), ("R4", "ADC_TX")):
        assert hangs_down(ref, net), ref
    assert not hangs_down("R3", "ADC_RX")
    xs = [by[r].x for r in ("C4", "C5", "C6", "R5", "R4")]
    assert xs == sorted(xs) and len(set(xs)) == 5, xs
    # U1.DVDD (pin 13) and C5's 3V3 pin are joined by one straight 3V3 wire.
    (ux, uy), (cx, cy) = pin("U1", "13"), pin("C5", next(p.number for p in by["C5"].pins if p.net == "3V3"))
    assert abs(uy - cy) < 1e-6 and cx - ux > 15.24
    assert any(s[4] == "3V3" and abs(s[1] - uy) < 1e-6 and abs(s[3] - uy) < 1e-6 and min(s[0], s[2]) <= ux + 1e-6 and max(s[0], s[2]) >= cx - 1e-6 for s in sheet.segs), [s for s in sheet.segs if s[4] == "3V3"]
    # VDDA's symbol and flag stand on U1.AVDD's wire, not at J2.
    vdda = [o for o in sheet.occupants if o.kind == "hat" and o.net == "VDDA"]
    assert sorted(o.owner for o in vdda) == ["J2", "U1", "U1"], [(o.owner, o.box) for o in vdda]


@pytest.mark.parametrize("refs", [("C4",), ("C5",), ("C4", "C5"), ("C4", "C5", "C6", "R5", "R4", "R3")])
def test_the_owners_ds2_nest_poses_pasted_from_gen_change_nothing(tmp_path: Path, refs: tuple):
    """The fixed point (owner via the lead, 2026-10-03/10-08) on the owner's DS2 core without :38: gen's poses of the nest's
    hangers pasted over their lines leave the sheet byte-identical. A nest counts a core pose standing on the line out of
    a pin as that pin's hanger (`sch_auto._place_region`'s `rel`), places it in the nest's order, explains it as the nest
    hangs it, and wires it as the line did. Mutations (measured `verify/r4-ds2/`): a nest counted from `to=` lines
    only - C4's pose pasted gives hard 5, C5's hard 2; the pose explained without the nest's pins (`crowd`) - C5's pose
    moves C6, R5, R4, J1 and J3."""
    board = _ds2_copy(tmp_path)
    lines = DS2_OWNER_CORE.split("\n")
    lines[37] = ""
    core = board.parent / "schematic.core.py"
    core.write_text("\n".join(lines))
    first, rep = _emit(board)
    gen = gen_text(load_board(board), rep, "x").splitlines()
    picked = [next(ln for ln in gen if ln.startswith(f'SchPlace("{r}", at=')).split("  #")[0] for r in refs]
    _paste(core, picked)
    again, rep2 = _emit(board)
    assert rep2["readability"]["hard"] == 0, rep2["readability"]["detail"]
    assert again == first


def test_the_owners_ds2_core_without_the_three_named_lines_is_readable(tmp_path: Path):
    """refute2:sch (2026-10-17): with schematic.core.py:25, :27 and :38 of the owner's core blanked (the lines the refusal
    names), the sheet still failed on `wire 3V3 runs through VDDA symbol at U1`: R5, hung down off GPIO2/DRDY, boxed in
    U1's 3V3 and VDDA symbols (adjacent pins), and flipping it, the loop's first repair, stood it in the same spot. The
    hangers that box in a power symbol are now pushed out along their attach (`sch_score.PUSH`), not flipped. Mutation:
    the PUSH group repaired like any other (flip first) - hard 1."""
    board = _ds2_copy(tmp_path)
    lines = DS2_OWNER_CORE.split("\n")
    for n in (25, 27, 38):
        lines[n - 1] = ""
    (board.parent / "schematic.core.py").write_text("\n".join(lines))
    _sheet, rep = _emit(board)
    assert rep["readability"]["hard"] == 0, rep["readability"]["detail"]

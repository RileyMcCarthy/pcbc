"""Audit A1: what KiCad 10's custom rules and `kicad-cli pcb drc` actually check (docs/kicad-kat.md).

Each test runs known-answer boards from `tests/fixtures/kicad_kat/` (written by its `make_kat.py`, plain
s-expressions, nothing from pcbc's emitter) through `kicad-cli pcb drc --format json` and pins exactly what
KiCad reports: a passing and a failing board per capability, and the cases where KiCad says nothing although
the board breaks the rule. Measured with kicad-cli 10.0.6. Before pcbc moves a custom check onto a KiCad
rule (docs/audit.md C), the rule's verdict here says whether, and in what form, it can carry it.

The KiCad-backed tests are marked `kicad` (run with PCBC_REQUIRE_KICAD=1) and skip without a KiCad 10
`kicad-cli`. All cases run once per session, in parallel (`kicad_kat_run.run_all`).
"""

from __future__ import annotations

import filecmp
import re
import shutil
import subprocess
from pathlib import Path

import pytest

from kicad_kat_run import FIXTURES, Run, kicad_version, make_kat, run_all

E, W = "error", "warning"


# -- the fixtures are the generator's output ---------------------------------------------------------


def test_the_checked_in_boards_are_make_kat_output(tmp_path: Path):
    """Every case directory under tests/fixtures/kicad_kat/ is what `make_kat.py` writes, byte for byte, and
    there is no directory it does not write: a hand edit to a board would change a verdict without the
    generator (or docs/kicad-kat.md) knowing."""
    make_kat.write(tmp_path)
    names = set(make_kat.cases())
    on_disk = {p.name for p in FIXTURES.iterdir() if p.is_dir() and p.name != "__pycache__"}
    assert on_disk == names
    for name in sorted(names):
        cmp = filecmp.dircmp(tmp_path / name, FIXTURES / name)
        assert not cmp.left_only and not cmp.right_only and not cmp.diff_files, (name, cmp.left_only, cmp.right_only, cmp.diff_files)
        _match, mismatch, errors = filecmp.cmpfiles(tmp_path / name, FIXTURES / name, cmp.common_files, shallow=False)
        assert not mismatch and not errors, (name, mismatch, errors)


# -- running KiCad -----------------------------------------------------------------------------------


def _cli() -> str | None:
    from pcbc.fab import kicad_cli

    cli = kicad_cli()
    return str(cli) if (cli.exists() or shutil.which(str(cli))) else None


@pytest.fixture(scope="session")
def kat(tmp_path_factory) -> dict[str, list[Run]]:
    cli = _cli()
    if cli is None:
        pytest.skip("kicad-cli not found")
    version = kicad_version(cli)
    if not version.startswith("10."):
        pytest.skip(f"the known answers are KiCad 10's; kicad-cli is {version!r}")
    return run_all(cli, tmp_path_factory.mktemp("kicad_kat"))


@pytest.fixture(scope="session")
def version(kat) -> tuple[int, ...]:
    """kicad-cli's version as numbers, (10, 0, 8). Where an answer changed between KiCad releases the test pins each
    measured release's: 10.0.6 (macOS, 2026-10-24) and 10.0.8 (the ubuntu runner, 2026-11-30); 10.0.7 was not
    measured and is held to neither."""
    return tuple(int(x) for x in re.findall(r"\d+", kicad_version(_cli()))[:3])


def one(kat: dict[str, list[Run]], name: str) -> Run:
    runs = kat[name]
    assert len(runs) == 1, name
    run = runs[0]
    assert run.doc, f"{name}: kicad-cli wrote no JSON: {run.stderr[-400:]}"
    return run


def hits(kat, name: str) -> list[tuple]:
    """(severity, type, rule, actual) of every violation; the case's other reports must be empty."""
    run = one(kat, name)
    assert not run.unconnected, (name, run.unconnected)
    assert not run.parity, (name, run.parity)
    return run.short()


def items(kat, name: str) -> list[tuple[str, ...]]:
    """The items each violation names. For the length checks (length, skew, via_count) KiCad names some item
    of the net, and which one changes between runs; compare those by `nets`."""
    return [h.items for h in one(kat, name).violations]


def nets(item_descriptions: tuple[str, ...]) -> set[str]:
    return {d.split("[", 1)[1].split("]", 1)[0] for d in item_descriptions if "[" in d}


# -- 1. length scoped by fromTo --------------------------------------------------------------------------


@pytest.mark.kicad
def test_1_fromto_length_measures_the_pad_to_pad_path_on_a_tree(kat):
    """`length` with `A.fromTo('U1-1','U2-1')` sums the copper on the path between the two pads: 30 mm on a
    straight track; through a tee the branch hanging off is left out (30 mm of a 38 mm net), and a path that
    turns at the tee is the two legs it uses (15 + 8 = 23 mm); a path may run through a third pad (U1 to U3
    through U2's pad: 30 mm). The pad is named `<ref>-<number>`; the `R1-Pad1` form KiCad's own syntax help
    shows selects nothing, in silence."""
    assert hits(kat, "len_ft_straight_fail") == [(E, "length_out_of_range", "len_ft", "30.0000 mm")]
    assert hits(kat, "len_ft_straight_pass") == []
    assert hits(kat, "len_ft_pad_name_form") == [], "'U1-Pad1' matches no pad: the rule never applies"
    assert hits(kat, "len_ft_tee_through_fail") == [(E, "length_out_of_range", "len_ft", "30.0000 mm")]
    assert hits(kat, "len_ft_tee_through_pass") == []
    assert hits(kat, "len_ft_tee_turn_fail") == [(E, "length_out_of_range", "len_ft", "23.0000 mm")]
    assert hits(kat, "len_ft_tee_turn_pass") == []
    assert hits(kat, "len_ft_chain") == [(E, "length_out_of_range", "len_ft", "30.0000 mm")]


@pytest.mark.kicad
def test_1_fromto_length_goes_silent_when_an_end_is_reached_through_a_pour(kat):
    """U2-1 sits in a SIG pour and the track from U1-1 stops inside it: `fromTo` finds no path, the rule
    never applies, and a 22 mm link passes a 1 mm budget with no message. Run the track on to the pad and the
    path is found (30 mm). A `memberOfGroup` scope sums the group's copper instead and does see the 22 mm."""
    assert hits(kat, "len_ft_pour_end") == []
    assert hits(kat, "len_ft_pour_track_to_pad") == [(E, "length_out_of_range", "len_ft", "30.0000 mm")]
    assert hits(kat, "len_grp_pour_end") == [(E, "length_out_of_range", "len_grp", "22.0000 mm")]


@pytest.mark.kicad
def test_1_length_on_a_group_sums_the_groups_copper(kat):
    """`length` with `A.memberOfGroup('pcbc:path:U1.1')` on a tee whose U1-U2 link is the group: 30 mm, the
    branch (in no group) left out, as fromTo does."""
    assert hits(kat, "len_grp_tee") == [(E, "length_out_of_range", "len_grp", "30.0000 mm")]


@pytest.mark.kicad
def test_1_fromto_length_on_a_loop_is_not_a_path_length(kat):
    """Two routes between U1-1 and U2-1 (30 mm straight, 40 mm round): the same file reports 30 mm on one run
    and 35 mm on another (the straight track plus one 5 mm leg of the detour), never 40. On a net with a loop
    fromTo's length is neither path's and changes between runs."""
    seen = set()
    for run in kat["len_ft_ring"]:
        assert run.short()[0][:3] == (E, "length_out_of_range", "len_ft")
        assert len(run.short()) == 1
        seen.add(run.short()[0][3])
    assert seen <= {"30.0000 mm", "35.0000 mm"}, seen


# -- 2. track_width and clearance scoped by fromTo and memberOfGroup ----------------------------------


@pytest.mark.kicad
def test_2_fromto_scopes_neither_track_width_nor_clearance(kat, version):
    """KiCad 10.0.6: `A.fromTo(...)` in a `track_width` or `clearance` condition is never true: the board breaks
    both rules on the U1-U2 path (the net-scoped controls fire) and neither scoped rule reports anything, with or
    without a fromTo length rule in the same file. fromTo was evaluated only by the length checks (length, skew,
    via_count); `assertion` ignored it too (test_3_assertion_on_layer).

    KiCad 10.0.8: fromTo scopes both, to the path's copper. The U1-U2 path's two tracks (0.2 and 0.25 mm) fail
    the width rule and the 8 mm branch hanging off it does not; of the two HV tracks only HV1, beside the path,
    is a clearance hit (12 of 12 runs on the runner). The test name is 10.0.6's."""
    assert hits(kat, "w_net") == [(E, "track_width", "w", "0.2000 mm"), (E, "track_width", "w", "0.2000 mm"), (E, "track_width", "w", "0.2500 mm")]
    assert hits(kat, "c_net") == [(E, "clearance", "c", "0.5000 mm"), (E, "clearance", "c", "0.5000 mm")]
    if version <= (10, 0, 6):
        assert hits(kat, "w_ft") == []
        assert hits(kat, "w_ft_with_length") == []
        assert hits(kat, "c_ft") == []
    elif version >= (10, 0, 8):
        assert hits(kat, "w_ft") == [(E, "track_width", "w", "0.2000 mm"), (E, "track_width", "w", "0.2500 mm")]
        assert items(kat, "w_ft") == [("Track [SIG] on F.Cu, length 15.0000 mm",)] * 2, "the path's two tracks, not the branch"
        assert hits(kat, "w_ft_with_length") == hits(kat, "w_ft")
        assert hits(kat, "c_ft") == [(E, "clearance", "c", "0.5000 mm")]
        assert items(kat, "c_ft") == [("Track [HV1] on F.Cu, length 8.0000 mm", "Track [SIG] on F.Cu, length 15.0000 mm")]


@pytest.mark.kicad
def test_2_member_of_group_scopes_track_width_and_clearance_and_ungrouped_copper_is_uncovered(kat):
    """`A.memberOfGroup('pcbc:path:U1.1')` (and the wildcard 'pcbc:path:*') scopes `track_width` and
    `clearance` to the group's copper: both tracks of the link fail (min 0.4 mm), the 0.2 mm branch in no
    group does not, and of two HV tracks 0.5 mm away only the one beside the grouped link is a clearance
    hit. Copper in no group is judged by the net class alone."""
    assert hits(kat, "w_grp_fail") == [(E, "track_width", "w", "0.2000 mm"), (E, "track_width", "w", "0.2500 mm")]
    assert items(kat, "w_grp_fail") == [("Track [SIG] on F.Cu, length 15.0000 mm",)] * 2
    assert hits(kat, "w_grp_wildcard") == hits(kat, "w_grp_fail")
    assert hits(kat, "w_grp_pass") == [], "the ungrouped 0.2 mm branch is not covered by the group's rule"
    assert hits(kat, "c_grp_fail") == [(E, "clearance", "c", "0.5000 mm")]
    assert items(kat, "c_grp_fail") == [("Track [HV1] on F.Cu, length 8.0000 mm", "Track [SIG] on F.Cu, length 15.0000 mm")]
    assert hits(kat, "c_grp_pass") == [], "HV2 at 0.5 mm from the ungrouped branch is not covered"


# -- 3. assertion ------------------------------------------------------------------------------------------


@pytest.mark.kicad
def test_3_assertion_on_layer(kat, version):
    """`(constraint assertion "A.Layer == 'F.Cu'")` on tracks flags the one on B.Cu. On every item of the net
    it also flags the via (a via's Layer is not F.Cu); the two through-hole pads pass. Scoped to a link by
    `memberOfGroup` it works (the group's B.Cu track). Scoped by `fromTo` it is silent on KiCad 10.0.6; on 10.0.8
    it flags the path's B.Cu track and its via, as on every item of the net (15 of 16 runs on the runner,
    2026-11-30; once it flagged nothing, so either is accepted there)."""
    assert hits(kat, "as_layer_fail") == [(E, "assertion_failure", "lay", None)]
    assert items(kat, "as_layer_fail") == [("Track [SIG] on B.Cu, length 15.0000 mm",)]
    assert hits(kat, "as_layer_pass") == []
    assert items(kat, "as_layer_every_item") == [("Track [SIG] on B.Cu, length 15.0000 mm",), ("Via [SIG] on F.Cu - B.Cu",)]
    assert hits(kat, "as_layer_group") == [(E, "assertion_failure", "lay", None)]
    assert items(kat, "as_layer_group") == [("Track [SIG] on B.Cu, length 15.0000 mm",)]
    fromto = hits(kat, "as_layer_fromto")
    if version <= (10, 0, 6):
        assert fromto == [], "fromTo never selects anything for an assertion"
    elif version >= (10, 0, 8):
        assert fromto in ([], [(E, "assertion_failure", "lay", None)] * 2), fromto
        if fromto:
            assert items(kat, "as_layer_fromto") == [("Track [SIG] on B.Cu, length 15.0000 mm",), ("Via [SIG] on F.Cu - B.Cu",)]


@pytest.mark.kicad
def test_3_assertion_on_footprint_orientation(kat):
    """`A.Orientation == 0 || == 90 || == 180 || == -90` on footprints flags only the part at 45 degrees.
    KiCad compares the orientation normalised to (-180, 180]: parts written at 270 and -180 read as -90 and
    180, so a rule naming 270 or -180 fails both. There is no modulo: `A.Orientation % 90 == 0` fails every
    part, 0 degrees included."""
    assert hits(kat, "as_orient_fail") == [(E, "assertion_failure", "ori", None)]
    assert items(kat, "as_orient_fail") == [("Footprint U3",)]
    assert hits(kat, "as_orient_pass") == []
    assert items(kat, "as_orient_normalised") == [("Footprint U1",), ("Footprint U2",)]
    assert items(kat, "as_orient_modulo") == [("Footprint U1",), ("Footprint U2",)]


@pytest.mark.kicad
def test_3_assertion_does_arithmetic_on_properties(kat):
    """Subtraction, multiplication and comparison of `A.Start_X`, `A.End_X`, `A.Start_Y`, `A.End_Y` work, so a
    0/45/90 rule is one assertion: horizontal, vertical, or |dx|*|dx| == |dy|*|dy|. It flags only the track at
    26.6 degrees. Coordinates are in KiCad's internal unit (nm): `== 10mm` matches the 10 mm horizontal track,
    a bare `== 10` matches nothing."""
    assert hits(kat, "as_arith_fail") == [(E, "assertion_failure", "ar", None)]
    assert items(kat, "as_arith_fail") == [("Track [O] on F.Cu, length 6.7082 mm",)]
    assert hits(kat, "as_arith_pass") == []
    assert sorted(i[0].split()[1] for i in items(kat, "as_arith_units")) == ["[D]", "[O]", "[V]"], "H's dx is exactly 10mm"
    assert sorted(i[0].split()[1] for i in items(kat, "as_arith_bare_number")) == ["[D]", "[H]", "[O]", "[V]"]


# -- 4. via_dangling -------------------------------------------------------------------------------------


@pytest.mark.kicad
def test_4_via_dangling_catches_the_floating_via_cases(kat):
    """`(constraint via_dangling)` at `(severity error)` flags, as an error: a via welded to nothing, a via
    joined on F.Cu only, a GND via inside the hole the pours keep around another net's pad (also an
    unconnected item, the net having other copper), and a stitch via in a pour on one layer only. Without the
    rule KiCad's built-in check reports the same via as a warning. The description names no rule."""
    assert hits(kat, "vd_alone") == [(E, "via_dangling", None, None)]
    assert hits(kat, "vd_alone_default") == [(W, "via_dangling", None, None)]
    assert hits(kat, "vd_one_layer") == [(E, "via_dangling", None, None)]
    hole = one(kat, "vd_pour_hole")
    assert hole.short() == [(E, "via_dangling", None, None)]
    assert [h.items for h in hole.unconnected] == [("Via [GND] on F.Cu - B.Cu", "Zone [GND] on F.Cu, priority 0")]
    assert hits(kat, "vd_pour_one_layer") == [(E, "via_dangling", None, None)]


@pytest.mark.kicad
def test_4_via_dangling_passes_a_via_joined_on_both_layers_even_to_nothing(kat):
    """A via joined on both layers passes, in tracks or in pours; so does a via joined on both layers to two
    stubs that go nowhere (only the stubs' `track_dangling` warnings): "joined" means touching copper on each
    layer, not reaching anything."""
    assert hits(kat, "vd_both") == []
    assert hits(kat, "vd_pour_ok") == []
    assert hits(kat, "vd_stubs") == [(W, "track_dangling", None, None), (W, "track_dangling", None, None)]


# -- 5. diff pairs and skew ------------------------------------------------------------------------------


@pytest.mark.kicad
def test_5_a_split_pair_is_uncoupled_only_when_the_gap_rule_has_a_max(kat):
    """D_N leaves D_P for 26 mm, 2 mm away. With `diff_pair_gap (min 0.15mm) (max 0.25mm)` the excursion is a
    gap violation (reported twice) and uncoupled (31.66 mm = the 26 mm run + its two 2.83 mm diagonals). With
    `(min)` only, or `(min) (opt)` as dru.py writes today, the parallel run counts as coupled at any distance:
    nothing reported at 2 mm, and at 8 mm only the diagonals (22.63 mm) are uncoupled."""
    assert hits(kat, "dp_coupled") == []
    assert hits(kat, "dp_split_max") == [
        (E, "diff_pair_gap_out_of_range", "gap", "2.2000 mm"),
        (E, "diff_pair_gap_out_of_range", "gap", "2.2000 mm"),
        (E, "diff_pair_uncoupled_length_too_long", "unc", "31.6569 mm"),
    ]
    assert hits(kat, "dp_split_nomax") == []
    assert hits(kat, "dp_split_pcbc_form") == []
    assert hits(kat, "dp_wide_nomax") == [(E, "diff_pair_uncoupled_length_too_long", "unc", "22.6274 mm")]


@pytest.mark.kicad
def test_5_skew_on_a_three_net_bus(kat):
    """`skew (max 2mm)` over B0, B1, B2 (20, 21, 25 mm) flags each net more than 2 mm shorter than the longest:
    B0 (-5) and B1 (-4). Scoped by fromTo it compares the paths (A0's U1-U2 is 20 mm of a 25 mm net)."""
    assert hits(kat, "skew_fail") == [(E, "skew_out_of_range", "sk", "-4.0000 mm"), (E, "skew_out_of_range", "sk", "-5.0000 mm")]
    assert [nets(i) for i in items(kat, "skew_fail")] == [{"B1"}, {"B0"}]
    assert hits(kat, "skew_pass") == []
    assert hits(kat, "skew_ft") == [(E, "skew_out_of_range", "sk", "-5.0000 mm")]


# -- 6. silk to mask ------------------------------------------------------------------------------------


@pytest.mark.kicad
def test_6_silk_clearance_to_pads_works_with_b_type_pad_not_with_a_mask_layer_condition(kat):
    """Silk lines at -0.05 (overlap), 0.05, 0.10 and 0.15 mm from four pads. KiCad alone flags only the overlap
    (warning). `silk_clearance (min X)` with `B.Layer == 'F.Mask'` never matches (still only the overlap, no
    rule named); with `B.Type == 'Pad'` it holds the min: 0.05 flags the overlap, 0.10 adds the 0.05 line,
    0.15 the 0.10 line (equal passes). The rule's severity is taken (error at 0.10)."""
    assert hits(kat, "sm_none") == [(W, "silk_over_copper", None, None)]
    assert hits(kat, "sm_mask_layer") == [(W, "silk_over_copper", None, None)]
    assert hits(kat, "sm_pad_005") == [(W, "silk_over_copper", "sm", "0.0000 mm")]
    assert hits(kat, "sm_pad_010") == [(E, "silk_over_copper", "sm", "0.0000 mm"), (E, "silk_over_copper", "sm", "0.0500 mm")]
    assert hits(kat, "sm_pad_015") == [(W, "silk_over_copper", "sm", f"{d:.4f} mm") for d in (0.0, 0.05, 0.10)]


@pytest.mark.kicad
def test_6_silk_clearance_measures_to_the_copper_not_the_mask_opening(kat):
    """The same pads given a 0.10 mm solder mask expansion (their mask openings 0.10 mm larger: the 0.05 line
    now sits inside the opening): KiCad reports the same distances as without it, to the pad's copper, and
    with no rule still flags only the overlap. A mask opening drawn as an F.Mask graphic is not checked at
    all, overlap included."""
    assert hits(kat, "sm_mask_margin") == [(W, "silk_over_copper", "sm", "0.0000 mm"), (W, "silk_over_copper", "sm", "0.0500 mm")]
    assert hits(kat, "sm_mask_margin_none") == [(W, "silk_over_copper", None, None)]
    assert hits(kat, "sm_graphic_mask") == []


# -- 7. physical_clearance on same-net copper ------------------------------------------------------------


@pytest.mark.kicad
def test_7_same_net_physical_clearance_floods_every_joint(kat):
    """`physical_clearance (min 0.1mm)` SIG to SIG reports every pair of touching items at 0.0000 mm (12 on a
    net with no sliver: pad entries, a corner, a tee, a via on both layers), as type `clearance`. A real
    0.05 mm same-net slot is there (two hits at 0.0500 mm) but among 20 joints at 0.0000 mm."""
    joints = hits(kat, "pc_joints")
    assert len(joints) == 12 and set(joints) == {(E, "clearance", "pc", "0.0000 mm")}
    slot = one(kat, "pc_slot").short()
    assert slot.count((E, "clearance", "pc", "0.0500 mm")) == 2
    assert slot.count((E, "clearance", "pc", "0.0000 mm")) == 20
    assert slot.count((W, "track_dangling", None, None)) == 1, "the slot's free finger"
    assert len(slot) == 23


# -- 8. via_count ------------------------------------------------------------------------------------------


@pytest.mark.kicad
def test_8_via_count_per_net_and_per_fromto(kat):
    """`via_count (max N)` counts a net's vias (3), and scoped by fromTo the vias on the path: U1-U2 2, U1-U3
    through the tee 3, U2-U3 1 (max 0 flags it)."""
    assert hits(kat, "vc_net_fail") == [(E, "too_many_vias", "vc", "3")]
    assert hits(kat, "vc_net_pass") == []
    assert hits(kat, "vc_ft12_fail") == [(E, "too_many_vias", "vc", "2")]
    assert hits(kat, "vc_ft12_pass") == []
    assert hits(kat, "vc_ft13_fail") == [(E, "too_many_vias", "vc", "3")]
    assert hits(kat, "vc_ft23_fail") == [(E, "too_many_vias", "vc", "1")]


# -- 9. --schematic-parity ----------------------------------------------------------------------------------


@pytest.mark.kicad
def test_9_schematic_parity_finds_a_pad_on_the_wrong_net(kat):
    """`--schematic-parity` reports R2's pad 1 on OTHER where the schematic says SIG, as a `net_conflict`
    *warning*, with or without the footprints' `(path)` to their symbols (it falls back to the reference).
    `--exit-code-violations` exits 5 under `--severity-all`, but under `--severity-error` the warning is
    filtered out of the JSON and the exit is 0, unless the project raises `net_conflict` to error."""
    ok = one(kat, "parity_ok")
    assert ok.violations == [] and ok.parity == [] and ok.unconnected == []
    loud, quiet = kat["parity_net"]
    assert [(h.severity, h.type, h.description, h.items) for h in loud.parity] == [
        (W, "net_conflict", "Pad net (OTHER) doesn't match net given by schematic (SIG)", ("Pad 1 [OTHER] of R2 on F.Cu",))
    ]
    assert loud.returncode == 5
    assert quiet.parity == [] and quiet.returncode == 0, "a parity warning passes a --severity-error gate"
    raised = one(kat, "parity_net_error")
    assert [(h.severity, h.type) for h in raised.parity] == [(E, "net_conflict")] and raised.returncode == 5
    assert [(h.severity, h.type, h.items) for h in one(kat, "parity_unlinked_net").parity] == [(W, "net_conflict", ("Pad 1 [OTHER] of R2 on F.Cu",))]


@pytest.mark.kicad
def test_9_schematic_parity_finds_missing_extra_and_netless_parts(kat):
    """A symbol with no footprint (R3), a footprint with no symbol (R4) and a pad with no net where the
    schematic has one (R1 pad 2) are each a parity warning; a `board_only` footprint (a fiducial) is not."""
    parts = one(kat, "parity_parts")
    assert [(h.severity, h.type, h.description, h.items) for h in parts.parity] == [
        (W, "extra_footprint", "Extra footprint", ("Footprint R4",)),
        (W, "missing_footprint", "Missing footprint R3 (kat)", ()),
        (W, "net_conflict", "Pad missing net given by schematic (GND)", ("Pad 2 [<no net>] of R1 on F.Cu",)),
    ]
    board_only = one(kat, "parity_board_only")
    assert board_only.parity == [] and board_only.violations == []


@pytest.mark.kicad
def test_9_pcbc_blinky_is_not_parity_clean_today(tmp_path: Path):
    """pcbc's own blinky (its sheet and placed board, a correct board) under `--schematic-parity`: 7 warnings,
    none of them a real difference. The sheet's symbols carry no Footprint (footprint_symbol_mismatch for D1
    and R1), its local label LED names the net `/LED` against the board's `LED` (net_conflict, while VCC and
    GND, from power symbols, agree), and the fiducials are footprints the sheet lacks (extra_footprint; KiCad
    skips a `board_only` one). These three are what R1 (`docs/audit-checks.md`) needs from the emitter before
    parity can replace the regex netlist comparison; this pin changes when they are done."""
    cli = _cli()
    if cli is None or not kicad_version(cli).startswith("10."):
        pytest.skip("needs KiCad 10's kicad-cli")
    from pcbc.build import build_job

    src = Path(__file__).resolve().parent.parent / "examples" / "blinky"
    work = tmp_path / "blinky"
    shutil.copytree(src, work, ignore=shutil.ignore_patterns("layout"))
    result = build_job(work / "blinky.py", upto="place", force=True)
    assert result.get("error") is None, result.get("error")
    out = work / "layout" / "blinky"
    probe = tmp_path / "probe"
    probe.mkdir()
    for ext in ("kicad_pcb", "kicad_pro", "kicad_dru"):
        shutil.copy(out / "placed" / f"layout.{ext}", probe / f"layout.{ext}")
    shutil.copy(out / "schematic.kicad_sch", probe / "layout.kicad_sch")
    proc = subprocess.run([cli, "pcb", "drc", "--format", "json", "--severity-all", "--schematic-parity", "-o", str(probe / "drc.json"), str(probe / "layout.kicad_pcb")], capture_output=True, text=True)
    from kicad_kat_run import hit
    import json

    doc = json.loads((probe / "drc.json").read_text())
    got = sorted((h.type, h.items) for h in (hit(v) for v in doc.get("schematic_parity") or []))
    assert got == [
        ("extra_footprint", ("Footprint FID1",)),
        ("extra_footprint", ("Footprint FID2",)),
        ("extra_footprint", ("Footprint FID3",)),
        ("footprint_symbol_mismatch", ("Footprint D1",)),
        ("footprint_symbol_mismatch", ("Footprint R1",)),
        ("net_conflict", ("Pad 1 [LED] of D1 on F.Cu",)),
        ("net_conflict", ("Pad 2 [LED] of R1 on F.Cu",)),
    ], (got, proc.stderr[-300:])
    assert {v["description"] for v in doc["schematic_parity"] if v["type"] == "net_conflict"} == {"Pad net (LED) doesn't match net given by schematic (/LED)"}


# -- 10. severity -----------------------------------------------------------------------------------------


@pytest.mark.kicad
def test_10_rule_severity_reaches_the_json_and_the_exit_code(kat):
    """One length violation under each severity clause, run with `--exit-code-violations` under
    `--severity-all` and under `--severity-error`. No clause and `(severity error)` are errors: exit 5 both
    ways. `(severity warning)` is a warning: exit 5 under --severity-all (warnings count there), 0 and an
    empty list under --severity-error. `(severity ignore)` is never reported. `(severity exclusion)` is
    reported as an *error* under --severity-all and dropped by --severity-error (exit 0): not a way to fail."""
    expect = {
        "sev_default": ((E, 5), (E, 5)),
        "sev_error": ((E, 5), (E, 5)),
        "sev_warning": ((W, 5), (None, 0)),
        "sev_ignore": ((None, 0), (None, 0)),
        "sev_exclusion": ((E, 5), (None, 0)),
    }
    for name, want in expect.items():
        got = []
        for run in kat[name]:
            sev = [h[0] for h in run.short()]
            assert len(sev) <= 1, (name, run.flags, sev)
            got.append((sev[0] if sev else None, run.returncode))
        assert tuple(got) == want, (name, got)
    assert [r.flags for r in kat["sev_default"]] == [make_kat.EXIT_ALL, make_kat.EXIT_ERR]

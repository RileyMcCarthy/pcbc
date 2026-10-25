"""The KiCad 10 known-answer boards of `docs/kicad-kat.md` (audit A1), one directory per case.

Each case is the smallest board that asks `kicad-cli pcb drc` one question: a board, the `.kicad_dru`
under test, the project (KiCad's defaults, library checks off), a schematic where parity is asked, and
the `kicad-cli` invocations to run. `tests/test_kicad_kat.py` runs them and pins KiCad's answers.

    python tests/fixtures/kicad_kat/make_kat.py            # rewrite the checked-in cases beside this file
    python tests/fixtures/kicad_kat/make_kat.py OUT [CASE]  # write them (or some) elsewhere, to open in KiCad

The checked-in files are this script's output byte for byte (a test holds them to it).
"""

from __future__ import annotations

import sys
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from kat import Board, Pad, dru, project, schematic, symbol_uuid, uid  # noqa: E402

HERE = Path(__file__).resolve().parent

ALL = ("--severity-all",)
EXIT_ALL = ("--severity-all", "--exit-code-violations")
EXIT_ERR = ("--severity-error", "--exit-code-violations")
REFILL = ("--severity-all", "--refill-zones")
PARITY = ("--severity-all", "--schematic-parity")


@dataclass
class Case:
    name: str
    question: str
    board: Board
    rules: list = field(default_factory=list)
    pro: dict = field(default_factory=dict)
    sch: str | None = None
    runs: tuple[tuple[str, ...], ...] = (ALL,)

    def files(self) -> dict[str, str]:
        out = {
            f"{self.name}.kicad_pcb": self.board.text(),
            f"{self.name}.kicad_pro": project(self.name, **self.pro),
            f"{self.name}.kicad_dru": dru(self.rules),
        }
        if self.sch is not None:
            out[f"{self.name}.kicad_sch"] = self.sch
        return out


# -- boards ----------------------------------------------------------------------------------------


def two(case: str) -> Board:
    """U1-1 and U2-1 on SIG joined by one 30 mm track."""
    b = Board(case)
    b.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG")])
    b.track([(5, 10), (35, 10)], "SIG")
    return b


def tee(case: str, widths=(0.25, 0.25, 0.25), group: str | None = None, hv: tuple[float, float] | None = None) -> Board:
    """SIG as a T: a = U1-1 to the tee (20,10), 15 mm; b = the tee to U2-1, 15 mm; c = the tee to U3-1,
    8 mm. `group` puts a and b (the U1-U2 link) in a group of that name; c is in no group. `hv` puts a
    track of net HV1 beside b and one of HV2 beside c, at the given edge gaps (dangling, by design)."""
    b = Board(case)
    b.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U3", 20, 18, [Pad("1", 0, 0, "SIG")])
    a = b.track([(5, 10), (20, 10)], "SIG", w=widths[0], tag="a")
    bb = b.track([(20, 10), (35, 10)], "SIG", w=widths[1], tag="b")
    b.track([(20, 10), (20, 18)], "SIG", w=widths[2], tag="c")
    if group:
        b.group(group, a + bb)
    if hv:
        g1, g2 = hv
        y = 10 - 0.25 - g1  # both tracks 0.25 wide: centre distance = gap + 0.25
        b.track([(25, y), (33, y)], "HV1", tag="hv1")
        x = 20 + 0.25 + g2
        b.track([(x, 12), (x, 16)], "HV2", tag="hv2")
    return b


def chain(case: str) -> Board:
    """U1-1, U2-1, U3-1 in a row on SIG, 15 mm apart: the U1-U3 path runs through U2's pad."""
    b = Board(case)
    for i, x in enumerate((5, 20, 35)):
        b.footprint(f"U{i + 1}", x, 10, [Pad("1", 0, 0, "SIG")])
    b.track([(5, 10), (20, 10)], "SIG", tag="a")
    b.track([(20, 10), (35, 10)], "SIG", tag="b")
    return b


def pour_end(case: str, to_pad: bool, group: str | None = None) -> Board:
    """U2-1 sits in a SIG pour (F.Cu, x 25..39); the track from U1-1 stops 2 mm inside the pour (22 mm) or
    runs on to U2-1 (30 mm)."""
    b = Board(case)
    b.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG")])
    b.zone("SIG", "F.Cu", [(25, 4), (39, 4), (39, 16), (25, 16)])
    segs = b.track([(5, 10), (35, 10) if to_pad else (27, 10)], "SIG")
    if group:
        b.group(group, segs)
    return b


def ring(case: str) -> Board:
    """Two paths from U1-1 to U2-1: a straight 30 mm track and a 40 mm detour (5 + 30 + 5)."""
    b = Board(case)
    b.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG")])
    b.track([(5, 10), (35, 10)], "SIG", tag="a")
    b.track([(5, 10), (5, 15), (35, 15), (35, 10)], "SIG", tag="b")
    return b


def layers(case: str, mixed: bool, group: str | None = None) -> Board:
    """Through-hole U1-1 and U2-1 on SIG; the link runs on F.Cu, or (mixed) F.Cu then B.Cu through a via.
    `group` puts the two tracks (not the via) in a group of that name."""
    b = Board(case)
    b.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG", layer="TH")])
    b.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG", layer="TH")])
    a = b.track([(5, 10), (20, 10)], "SIG", tag="a")
    bb = b.track([(20, 10), (35, 10)], "SIG", tag="b", layer="B.Cu" if mixed else "F.Cu")
    if mixed:
        b.via(20, 10, "SIG")
    if group:
        b.group(group, a + bb)
    return b


def turned(case: str, rots: list[float]) -> Board:
    """Netless two-pad parts U1.. at the given rotations, as written in the file."""
    b = Board(case)
    for i, r in enumerate(rots):
        b.footprint(f"U{i + 1}", 6 + 7 * i, 10, [Pad("1", -1, 0, None), Pad("2", 1, 0, None)], rot=r)
    return b


def angles(case: str, off_axis: bool) -> Board:
    """One track per net, pad to pad: H horizontal 10 mm from x=3, V vertical from x=3, D at 45 degrees,
    and (off_axis) O at atan(3/6) = 26.6 degrees."""
    b = Board(case)
    rows = [("J1", "H", (3, 3), (13, 3)), ("J2", "V", (3, 8), (3, 18)), ("J3", "D", (10, 6), (15, 11))]
    if off_axis:
        rows.append(("J4", "O", (20, 6), (26, 9)))
    for ref, net, (x0, y0), (x1, y1) in rows:
        b.footprint(ref, x0, y0, [Pad("1", 0, 0, net), Pad("2", x1 - x0, y1 - y0, net)])
        b.track([(x0, y0), (x1, y1)], net)
    return b


def gnd_pours(case: str, *, hole_via: bool = False) -> Board:
    """GND pours (clearance 1.0 mm) over the board with a GND pad U2-1, a through-hole SIG pad U1-1 (2 x 2 mm)
    joined on B.Cu to U9-1, and a stitch via at (30,5). `hole_via` adds a GND via 0.5 mm from U1-1's edge:
    inside the 1.0 mm hole the pours keep around U1-1, so no pour reaches it."""
    b = Board(case)
    b.footprint("U1", 20, 10, [Pad("1", 0, 0, "SIG", w=2, h=2, layer="TH")])
    b.footprint("U9", 36, 16, [Pad("1", 0, 0, "SIG", layer="TH")])
    b.track([(20, 10), (36, 16)], "SIG", layer="B.Cu")
    b.footprint("U2", 5, 5, [Pad("1", 0, 0, "GND")])
    for layer in ("F.Cu", "B.Cu"):
        b.zone("GND", layer, [(1, 1), (39, 1), (39, 19), (1, 19)], clearance=1.0)
    b.via(30, 5, "GND", size=0.4, drill=0.2, tag="stitch")
    if hole_via:
        b.via(21.5, 10, "GND", size=0.4, drill=0.2, tag="hole")
    return b


def pair(case: str, split: float | None) -> Board:
    """D_P and D_N, 50 mm, 0.25 mm wide at a 0.2 mm gap, pad to pad. `split`: D_N leaves at x=15 at 45
    degrees, runs `split` mm further away, and comes back at x=45."""
    b = Board(case, width=60)
    s = 0.25
    for ref, x in (("U1", 5), ("U2", 55)):
        b.footprint(ref, x, 5, [Pad("1", 0, 0, "D_P", w=s, h=s), Pad("2", 0, 0.45, "D_N", w=s, h=s)])
    b.track([(5, 5), (55, 5)], "D_P")
    y = 5.45
    if split is None:
        b.track([(5, y), (55, y)], "D_N")
    else:
        d = split
        b.track([(5, y), (15, y), (15 + d, y + d), (45 - d, y + d), (45, y), (55, y)], "D_N")
    return b


def bus(case: str, lengths: list[float]) -> Board:
    """Nets B0, B1, B2: one pad-to-pad track each, of the given lengths."""
    b = Board(case, height=20)
    for i, length in enumerate(lengths):
        y = 5 + 5 * i
        b.footprint(f"U{i + 1}", 5, y, [Pad("1", 0, 0, f"B{i}")])
        b.footprint(f"V{i + 1}", 5 + length, y, [Pad("1", 0, 0, f"B{i}")])
        b.track([(5, y), (5 + length, y)], f"B{i}")
    return b


def bus_ft(case: str) -> Board:
    """A0: U1-1 to U2-1 20 mm, then 5 mm on to U5-1; A1: U3-1 to U4-1 25 mm."""
    b = Board(case, height=20)
    b.footprint("U1", 5, 5, [Pad("1", 0, 0, "A0")])
    b.footprint("U2", 25, 5, [Pad("1", 0, 0, "A0")])
    b.footprint("U5", 30, 5, [Pad("1", 0, 0, "A0")])
    b.track([(5, 5), (25, 5)], "A0", tag="a")
    b.track([(25, 5), (30, 5)], "A0", tag="beyond")
    b.footprint("U3", 5, 15, [Pad("1", 0, 0, "A1")])
    b.footprint("U4", 30, 15, [Pad("1", 0, 0, "A1")])
    b.track([(5, 15), (30, 15)], "A1")
    return b


SILK_GAPS = (-0.05, 0.05, 0.10, 0.15)


def silk(case: str, *, mask_margin: float | None = None, graphic_mask: bool = False) -> Board:
    """Four 1 x 1 mm netless pads U1..U4 with a 0.15 mm silk line beside each, its edge at -0.05 (overlap),
    0.05, 0.10 and 0.15 mm from the pad's copper. `mask_margin` gives each pad that solder mask expansion;
    `graphic_mask` replaces the pads by 1 x 1 mm F.Mask rectangles (mask openings with no copper)."""
    b = Board(case)
    for i, d in enumerate(SILK_GAPS):
        x = 6 + 8 * i
        xs = x + 0.5 + d + 0.075
        if graphic_mask:
            b.graphic_rect(x - 0.5, 9.5, x + 0.5, 10.5, "F.Mask", tag=str(i))
        else:
            b.footprint(f"U{i + 1}", x, 10, [Pad("1", 0, 0, None, mask_margin=mask_margin)])
        b.graphic_line(xs, 9, xs, 11, "F.SilkS", w=0.15, tag=str(i))
    return b


def joints(case: str, slot: bool) -> Board:
    """SIG with every kind of joint: pad to track (U1-1, U3-1, U2-1 through hole), a 45-degree corner, a tee
    at (20,10), a via at (30,10) joined on F.Cu and on B.Cu (to U5-1). `slot`: a same-net slot, two tracks
    0.05 mm apart edge to edge, joined at one end."""
    b = Board(case)
    b.footprint("U1", 5, 5, [Pad("1", 0, 0, "SIG")])
    b.footprint("U2", 35, 5, [Pad("1", 0, 0, "SIG", layer="TH")])
    b.footprint("U3", 20, 15, [Pad("1", 0, 0, "SIG")])
    b.footprint("U5", 30, 16, [Pad("1", 0, 0, "SIG", layer="B")])
    b.track([(5, 5), (15, 5), (20, 10)], "SIG", tag="l")
    b.track([(20, 10), (30, 10)], "SIG", tag="t1")
    b.track([(20, 10), (20, 15)], "SIG", tag="t2")
    b.track([(30, 10), (35, 5)], "SIG", tag="r")
    b.via(30, 10, "SIG")
    b.track([(30, 10), (30, 16)], "SIG", layer="B.Cu", tag="bv")
    if slot:
        b.footprint("U4", 5, 17, [Pad("1", 0, 0, "SIG")])
        b.track([(5, 17), (12, 17)], "SIG", tag="s1")
        b.track([(12, 17), (12, 17.3), (6, 17.3)], "SIG", tag="s2")  # 0.3 apart centre to centre, 0.05 edge to edge
        b.track([(15, 5), (15, 17), (12, 17)], "SIG", tag="s3")
    return b


def vias(case: str) -> Board:
    """SIG: U1-1 (F) to U2-1 (F) through vias at x=12 and x=20 (the run between them on B.Cu), and a branch
    from (25,10) through a third via at (25,14) to U3-1 on B.Cu. Paths: U1-U2 2 vias, U1-U3 3, U2-U3 1."""
    b = Board(case)
    b.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG")])
    b.footprint("U3", 25, 18, [Pad("1", 0, 0, "SIG", layer="B")])
    b.track([(5, 10), (12, 10)], "SIG", tag="a")
    b.via(12, 10, "SIG")
    b.track([(12, 10), (20, 10)], "SIG", layer="B.Cu", tag="b")
    b.via(20, 10, "SIG")
    b.track([(20, 10), (25, 10)], "SIG", tag="c")
    b.track([(25, 10), (35, 10)], "SIG", tag="d")
    b.track([(25, 10), (25, 14)], "SIG", tag="e")
    b.via(25, 14, "SIG")
    b.track([(25, 14), (25, 18)], "SIG", layer="B.Cu", tag="f")
    return b


def parity_board(case: str, *, r2_pin1: str = "SIG", link: bool = True) -> tuple[Board, str]:
    """Schematic: R1 and R2, pin 1 on SIG and pin 2 on GND (global labels). Board: the same two parts, linked
    to their symbols by path (unless `link` is False), R2's pad 1 on `r2_pin1`."""
    b = Board(case)
    sch = schematic(case, [("R1", 50.8, 50.8, "SIG", "GND"), ("R2", 76.2, 50.8, "SIG", "GND")])
    for i, ref in enumerate(("R1", "R2")):
        n1 = r2_pin1 if ref == "R2" else "SIG"
        b.footprint(ref, 10 + 15 * i, 10, [Pad("1", 0, -1.5, n1), Pad("2", 0, 1.5, "GND")], path=f"/{symbol_uuid(case, ref)}" if link else None)
    if r2_pin1 == "SIG":
        b.track([(10, 8.5), (25, 8.5)], "SIG")
    b.track([(10, 11.5), (25, 11.5)], "GND")
    return b, sch


# -- rules -----------------------------------------------------------------------------------------


def length(name: str, mx: float, cond: str, *sev: str) -> tuple:
    return (name, f"(constraint length (max {mx:g}mm))", cond, *sev)


FT12 = "A.fromTo('U1-1','U2-1')"
FT13 = "A.fromTo('U1-1','U3-1')"
FT23 = "A.fromTo('U2-1','U3-1')"
GROUP = "pcbc:path:U1.1"
VIA_DANGLING = ("vd", "(constraint via_dangling)", "A.Type == 'Via'", "error")
ORIENT_90 = "A.Orientation == 0 || A.Orientation == 90 || A.Orientation == 180 || A.Orientation == -90"
OCTILINEAR = (
    "A.End_X == A.Start_X || A.End_Y == A.Start_Y || "
    "(A.End_X - A.Start_X) * (A.End_X - A.Start_X) == (A.End_Y - A.Start_Y) * (A.End_Y - A.Start_Y)"
)
PAIR_PRO = {"classes": [{"name": "Default", "clearance": 0.1, "track_width": 0.25, "via_diameter": 0.6, "via_drill": 0.3}]}
DANGLING_OFF = {"severities": {"track_dangling": "ignore"}}


def gap_rule(spec: str) -> tuple:
    return ("gap", f"(constraint diff_pair_gap {spec})", "A.inDiffPair('D')")


UNCOUPLED = ("unc", "(constraint diff_pair_uncoupled (max 12mm))", "A.inDiffPair('D')")


def silk_rule(mn: str, cond: str, *sev: str) -> tuple:
    return ("sm", f"(constraint silk_clearance (min {mn}))", cond, *sev)


SILK_PAD = "A.Layer == 'F.SilkS' && B.Type == 'Pad'"
SILK_MASK = "A.Layer == 'F.SilkS' && B.Layer == 'F.Mask'"


# -- the cases -------------------------------------------------------------------------------------


def cases() -> dict[str, Case]:
    out: list[Case] = []

    def add(name: str, question: str, board, *args, **kw):
        """`board` is a Board, or a builder called as `board(name, *args)`."""
        out.append(Case(name, question, board if isinstance(board, Board) else board(name, *args), **kw))

    # 1. length scoped by fromTo
    add("len_ft_straight_fail", "fromTo length on one straight track, over budget", two, rules=[length("len_ft", 20, FT12)])
    add("len_ft_straight_pass", "fromTo length on one straight track, in budget", two, rules=[length("len_ft", 40, FT12)])
    add("len_ft_pad_name_form", "fromTo written 'U1-Pad1' (the form KiCad's own syntax help shows)", two, rules=[length("len_ft", 20, "A.fromTo('U1-Pad1','U2-Pad1')")])
    add("len_ft_tee_through_fail", "fromTo U1-U2 straight through a tee, the branch to U3 hanging off", tee, rules=[length("len_ft", 29, FT12)])
    add("len_ft_tee_through_pass", "same, budget above the path's 30 mm", tee, rules=[length("len_ft", 31, FT12)])
    add("len_ft_tee_turn_fail", "fromTo U1-U3, the path turning at the tee", tee, rules=[length("len_ft", 22, FT13)])
    add("len_ft_tee_turn_pass", "same, budget above the path's 23 mm", tee, rules=[length("len_ft", 24, FT13)])
    add("len_ft_chain", "fromTo U1-U3 through U2's pad", chain, rules=[length("len_ft", 29, FT12.replace("U2", "U3"))])
    add("len_ft_pour_end", "fromTo U1-U2 where U2 is reached through a pour", pour_end, False, rules=[length("len_ft", 1, FT12)], runs=(REFILL,))
    add("len_ft_pour_track_to_pad", "fromTo U1-U2 where the track runs through the pour onto U2", pour_end, True, rules=[length("len_ft", 29, FT12)], runs=(REFILL,))
    add("len_grp_pour_end", "length on a pcbc: group where U2 is reached through a pour", pour_end, False, GROUP, rules=[length("len_grp", 1, f"A.memberOfGroup('{GROUP}')")], runs=(REFILL,))
    add("len_grp_tee", "length on a pcbc: group holding the U1-U2 link of a tee", tee, (0.25, 0.25, 0.25), GROUP, rules=[length("len_grp", 29, f"A.memberOfGroup('{GROUP}')")])
    add("len_ft_ring", "fromTo U1-U2 with two paths between them (30 and 40 mm), run three times", ring, rules=[length("len_ft", 1, FT12)], runs=(ALL, ALL, ALL))

    # 2. track_width and clearance scoped by fromTo and memberOfGroup
    narrow = (0.25, 0.2, 0.2)
    width = lambda cond: [("w", "(constraint track_width (min 0.4mm))", cond)]  # noqa: E731
    add("w_net", "track_width (min 0.4) on the whole net: the control", tee, narrow, rules=width("A.NetName == 'SIG'"))
    add("w_ft", "track_width (min 0.4) scoped by fromTo U1-U2", tee, narrow, rules=width(FT12))
    add("w_ft_with_length", "the same, with a fromTo length rule (in budget) in the file", tee, narrow, rules=width(FT12) + [length("len_ft", 100, FT12)])
    add("w_grp_fail", "track_width (min 0.4) scoped by memberOfGroup; the branch is in no group", tee, narrow, GROUP, rules=width(f"A.memberOfGroup('{GROUP}')"))
    add("w_grp_wildcard", "same, the group named with a wildcard 'pcbc:path:*'", tee, narrow, GROUP, rules=width("A.memberOfGroup('pcbc:path:*')"))
    add("w_grp_pass", "the group's tracks 0.5 mm; the ungrouped branch stays 0.2 mm", tee, (0.5, 0.5, 0.2), GROUP, rules=width(f"A.memberOfGroup('{GROUP}')"))
    clear = lambda cond: [("c", "(constraint clearance (min 1mm))", cond)]  # noqa: E731
    add("c_net", "clearance (min 1) SIG to HV*: the control (HV1 beside the link, HV2 beside the branch, 0.5 mm)", tee, (0.25,) * 3, None, (0.5, 0.5), rules=clear("A.NetName == 'SIG' && B.NetName == 'HV*'"), pro=DANGLING_OFF)
    add("c_ft", "clearance (min 1) scoped by fromTo U1-U2", tee, (0.25,) * 3, None, (0.5, 0.5), rules=clear(f"{FT12} && B.NetName == 'HV*'"), pro=DANGLING_OFF)
    add("c_grp_fail", "clearance (min 1) scoped by memberOfGroup", tee, (0.25,) * 3, GROUP, (0.5, 0.5), rules=clear(f"A.memberOfGroup('{GROUP}') && B.NetName == 'HV*'"), pro=DANGLING_OFF)
    add("c_grp_pass", "HV1 moved 1.25 mm from the grouped link; HV2 still 0.5 mm from the ungrouped branch", tee, (0.25,) * 3, GROUP, (1.25, 0.5), rules=clear(f"A.memberOfGroup('{GROUP}') && B.NetName == 'HV*'"), pro=DANGLING_OFF)

    # 3. assertion
    on_f = ("lay", "(constraint assertion \"A.Layer == 'F.Cu'\")", "A.Type == 'Track'")
    add("as_layer_fail", "assertion A.Layer == 'F.Cu' on tracks, one on B.Cu", layers, True, rules=[on_f])
    add("as_layer_pass", "same, every track on F.Cu", layers, False, rules=[on_f])
    add("as_layer_every_item", "the same assertion on every SIG item: pads, the via, tracks", layers, True, rules=[("lay", on_f[1], "A.NetName == 'SIG'")])
    add("as_layer_group", "the same assertion scoped by memberOfGroup (the two tracks are the group)", layers, True, GROUP, rules=[("lay", on_f[1], f"A.Type == 'Track' && A.memberOfGroup('{GROUP}')")])
    add("as_layer_fromto", "the same assertion scoped by fromTo U1-U2", layers, True, rules=[("lay", on_f[1], FT12)])
    orient = lambda expr: [("ori", f'(constraint assertion "{expr}")', "A.Type == 'Footprint'")]  # noqa: E731
    add("as_orient_fail", "assertion: rotation in 90-degree steps; U3 at 45", turned, [0, 90, 45, 270, 180], rules=orient(ORIENT_90))
    add("as_orient_pass", "same, no part at 45", turned, [0, 90, 270, 180], rules=orient(ORIENT_90))
    add("as_orient_normalised", "parts written at 270 and -180, asserted as written", turned, [270, -180], rules=orient("A.Orientation == 270 || A.Orientation == -180"))
    add("as_orient_modulo", "A.Orientation % 90 == 0 on parts at 0 and 90", turned, [0, 90], rules=orient("A.Orientation % 90 == 0"))
    seg = lambda expr: [("ar", f'(constraint assertion "{expr}")', "A.Type == 'Track'")]  # noqa: E731
    add("as_arith_fail", "0/45/90 by arithmetic on End/Start, one track at 26.6 degrees", angles, True, rules=seg(OCTILINEAR))
    add("as_arith_pass", "same, only H, V and 45-degree tracks", angles, False, rules=seg(OCTILINEAR))
    add("as_arith_units", "A.End_X - A.Start_X == 10mm", angles, True, rules=seg("A.End_X - A.Start_X == 10mm"))
    add("as_arith_bare_number", "A.End_X - A.Start_X == 10 (no unit)", angles, True, rules=seg("A.End_X - A.Start_X == 10"))

    # 4. via_dangling
    alone = Board("vd_alone")
    alone.via(20, 10, "GND")
    add("vd_alone", "a via welded to nothing, via_dangling at error", alone, rules=[VIA_DANGLING])
    alone_default = Board("vd_alone_default")
    alone_default.via(20, 10, "GND")
    add("vd_alone_default", "the same via with no rule (KiCad's built-in check)", alone_default)
    one = Board("vd_one_layer")
    one.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    one.track([(5, 10), (20, 10)], "SIG")
    one.via(20, 10, "SIG")
    add("vd_one_layer", "a via joined on F.Cu only", one, rules=[VIA_DANGLING])
    both = Board("vd_both")
    both.footprint("U1", 5, 10, [Pad("1", 0, 0, "SIG")])
    both.footprint("U2", 35, 10, [Pad("1", 0, 0, "SIG", layer="B")])
    both.track([(5, 10), (20, 10)], "SIG")
    both.track([(20, 10), (35, 10)], "SIG", layer="B.Cu")
    both.via(20, 10, "SIG")
    add("vd_both", "a via joined on both layers", both, rules=[VIA_DANGLING])
    stubs = Board("vd_stubs")
    stubs.track([(20, 10), (24, 10)], "STUB", tag="f")
    stubs.track([(20, 10), (16, 10)], "STUB", layer="B.Cu", tag="b")
    stubs.via(20, 10, "STUB")
    add("vd_stubs", "a via joined on both layers to stubs that go nowhere", stubs, rules=[VIA_DANGLING])
    add("vd_pour_ok", "a stitch via in GND pours on both layers", gnd_pours, rules=[VIA_DANGLING], runs=(REFILL,))
    add("vd_pour_hole", "a GND via inside the hole the pours keep around another net's pad", partial(gnd_pours, hole_via=True), rules=[VIA_DANGLING], runs=(REFILL,))
    one_pour = Board("vd_pour_one_layer")
    one_pour.footprint("U2", 5, 5, [Pad("1", 0, 0, "GND")])
    one_pour.zone("GND", "F.Cu", [(1, 1), (39, 1), (39, 19), (1, 19)])
    one_pour.via(30, 10, "GND", size=0.4, drill=0.2)
    add("vd_pour_one_layer", "a stitch via in a pour on F.Cu only", one_pour, rules=[VIA_DANGLING], runs=(REFILL,))

    # 5. diff pairs and skew
    add("dp_coupled", "a pair coupled pad to pad at 0.2 mm, gap (min 0.15) (max 0.25)", pair, None, rules=[gap_rule("(min 0.15mm) (max 0.25mm)"), UNCOUPLED], pro=PAIR_PRO)
    add("dp_split_max", "the pair splits 2 mm apart for 26 mm; gap with a (max)", pair, 2, rules=[gap_rule("(min 0.15mm) (max 0.25mm)"), UNCOUPLED], pro=PAIR_PRO)
    add("dp_split_nomax", "the same split; gap with (min) only", pair, 2, rules=[gap_rule("(min 0.15mm)"), UNCOUPLED], pro=PAIR_PRO)
    add("dp_split_pcbc_form", "the same split; gap (min) (opt), the form dru.py writes today", pair, 2, rules=[gap_rule("(min 0.15mm) (opt 0.2mm)"), UNCOUPLED], pro=PAIR_PRO)
    add("dp_wide_nomax", "the pair splits 8 mm apart for 14 mm; gap with (min) only", pair, 8, rules=[gap_rule("(min 0.15mm)"), UNCOUPLED], pro=PAIR_PRO)
    skew3 = "A.NetName == 'B0' || A.NetName == 'B1' || A.NetName == 'B2'"
    add("skew_fail", "skew (max 2) on a 3-net bus of 20, 21, 25 mm", bus, [20, 21, 25], rules=[("sk", "(constraint skew (max 2mm))", skew3)])
    add("skew_pass", "skew (max 2) on 20, 21, 21.5 mm", bus, [20, 21, 21.5], rules=[("sk", "(constraint skew (max 2mm))", skew3)])
    add("skew_ft", "skew (max 2) between fromTo U1-U2 (20 mm of a 25 mm net) and U3-U4 (25 mm)", bus_ft, rules=[("sk", "(constraint skew (max 2mm))", "A.fromTo('U1-1','U2-1') || A.fromTo('U3-1','U4-1')")])

    # 6. silk to mask
    add("sm_none", "silk at -0.05/0.05/0.10/0.15 mm from pads, no rule", silk)
    add("sm_mask_layer", "silk_clearance (min 0.10) with B.Layer == 'F.Mask'", silk, rules=[silk_rule("0.1mm", SILK_MASK)])
    add("sm_pad_005", "silk_clearance (min 0.05) with B.Type == 'Pad'", silk, rules=[silk_rule("0.05mm", SILK_PAD)])
    add("sm_pad_010", "silk_clearance (min 0.10) with B.Type == 'Pad', severity error", silk, rules=[silk_rule("0.1mm", SILK_PAD, "error")])
    add("sm_pad_015", "silk_clearance (min 0.15) with B.Type == 'Pad'", silk, rules=[silk_rule("0.15mm", SILK_PAD)])
    add("sm_mask_margin", "the pads given a 0.10 mm mask expansion; silk_clearance (min 0.10) with B.Type == 'Pad'", partial(silk, mask_margin=0.1), rules=[silk_rule("0.1mm", SILK_PAD)])
    add("sm_mask_margin_none", "the pads given a 0.10 mm mask expansion, no rule", partial(silk, mask_margin=0.1))
    add("sm_graphic_mask", "F.Mask rectangles (no copper) in place of the pads; silk_clearance (min 0.10), no condition", partial(silk, graphic_mask=True), rules=[silk_rule("0.1mm", "")])

    # 7. physical_clearance on same-net copper
    phys = [("pc", "(constraint physical_clearance (min 0.1mm))", "A.NetName == 'SIG' && B.NetName == 'SIG'")]
    add("pc_joints", "physical_clearance (min 0.1) SIG to SIG on a net with joints and no sliver", joints, False, rules=phys)
    add("pc_slot", "the same net with a 0.05 mm same-net slot", joints, True, rules=phys)

    # 8. via_count
    vc = lambda mx, cond: [("vc", f"(constraint via_count (max {mx}))", cond)]  # noqa: E731
    add("vc_net_fail", "via_count (max 2) on SIG (3 vias)", vias, rules=vc(2, "A.NetName == 'SIG'"))
    add("vc_net_pass", "via_count (max 3) on SIG", vias, rules=vc(3, "A.NetName == 'SIG'"))
    add("vc_ft12_fail", "via_count (max 1) on fromTo U1-U2 (2 vias)", vias, rules=vc(1, FT12))
    add("vc_ft12_pass", "via_count (max 2) on fromTo U1-U2", vias, rules=vc(2, FT12))
    add("vc_ft13_fail", "via_count (max 2) on fromTo U1-U3 through the tee (3 vias)", vias, rules=vc(2, FT13))
    add("vc_ft23_fail", "via_count (max 0) on fromTo U2-U3 (1 via)", vias, rules=vc(0, FT23))

    # 9. --schematic-parity
    for name, kw, pro, runs, q in (
        ("parity_ok", {}, {}, (PARITY,), "board and schematic agree"),
        ("parity_net", {"r2_pin1": "OTHER"}, {}, (PARITY + ("--exit-code-violations",), ("--severity-error", "--schematic-parity", "--exit-code-violations")), "R2's pad 1 on OTHER where the schematic says SIG"),
        ("parity_net_error", {"r2_pin1": "OTHER"}, {"severities": {"net_conflict": "error"}}, (("--severity-error", "--schematic-parity", "--exit-code-violations"),), "the same, net_conflict raised to error in the project"),
        ("parity_unlinked_net", {"r2_pin1": "OTHER", "link": False}, {}, (PARITY,), "the same, the footprints carrying no (path) to their symbols"),
    ):
        b, sch = parity_board(name, **kw)
        add(name, q, b, sch=sch, pro=pro, runs=runs)
    parts = Board("parity_parts")
    parts.footprint("R1", 10, 10, [Pad("1", 0, -1.5, "SIG"), Pad("2", 0, 1.5, None)], path=f"/{symbol_uuid('parity_parts', 'R1')}")
    parts.footprint("R2", 25, 10, [Pad("1", 0, -1.5, "SIG"), Pad("2", 0, 1.5, "GND")], path=f"/{symbol_uuid('parity_parts', 'R2')}")
    parts.footprint("R4", 35, 10, [Pad("1", 0, -1.5, "SIG"), Pad("2", 0, 1.5, "GND")], path=f"/{uid('parity_parts', 'no symbol')}")
    parts.track([(10, 8.5), (25, 8.5)], "SIG")
    parts.track([(25, 8.5), (35, 8.5)], "SIG")
    parts.track([(25, 11.5), (35, 11.5)], "GND")
    parts_sch = schematic("parity_parts", [("R1", 50.8, 50.8, "SIG", "GND"), ("R2", 76.2, 50.8, "SIG", "GND"), ("R3", 101.6, 50.8, "SIG", "GND")])
    add("parity_parts", "R3 in the schematic only, R4 on the board only, R1's pad 2 with no net", parts, sch=parts_sch, runs=(PARITY,))
    bo = Board("parity_board_only")
    bo.footprint("R1", 10, 10, [Pad("1", 0, -1.5, "SIG"), Pad("2", 0, 1.5, "GND")], path=f"/{symbol_uuid('parity_board_only', 'R1')}")
    bo.footprint("FID1", 30, 10, [Pad("1", 0, 0, None)], attr="smd board_only exclude_from_bom exclude_from_pos_files")
    add("parity_board_only", "a board-only footprint (a fiducial) beside a part the schematic has", bo, sch=schematic("parity_board_only", [("R1", 50.8, 50.8, "SIG", "GND")]), runs=(PARITY,))

    # 10. severity
    for sev in ("default", "error", "warning", "ignore", "exclusion"):
        add(f"sev_{sev}", f"length (max 20) on a 30 mm net, (severity {sev})" if sev != "default" else "length (max 20) on a 30 mm net, no severity clause", two,
            rules=[length("len", 20, "A.NetName == 'SIG'", *(() if sev == "default" else (sev,)))], runs=(EXIT_ALL, EXIT_ERR))

    named = {c.name: c for c in out}
    assert len(named) == len(out), "two cases share a name"
    for c in out:
        assert c.board.case == c.name, (c.name, c.board.case)
    return named


def write(root: Path, names: list[str] | None = None) -> list[Path]:
    """Write each case (or `names`) to `root/<case>/`; returns the files written."""
    written = []
    for name, case in cases().items():
        if names and name not in names:
            continue
        d = root / name
        d.mkdir(parents=True, exist_ok=True)
        for fname, text in case.files().items():
            (d / fname).write_text(text)
            written.append(d / fname)
    return written


if __name__ == "__main__":
    out_root = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE
    print(f"{len(write(out_root, sys.argv[2:] or None))} files under {out_root}")

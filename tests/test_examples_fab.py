"""Every example board goes from board.py to a JLC package — natively placed and routed, judged by
KiCad, fabbed — or, where the native router (N0) cannot finish it yet, to an `unrouted:` refusal whose
moves are exactly KiCad's open nets, with no package.

**Every number below is a native recording** (2026-09-25, `pcbc build` of a copy of each board with
the tree of this commit; `scratchpad/native/record.py` re-measures all of them in one run). The old
router's ledger (KRT, 2026-09-19..24) is kept in `tests/fixtures/native/krt_baseline.json` with its
command; nothing here compares against it, because the two routers draw different copper for the
same board and a ceiling recorded for one says nothing about the other. The complete boards' tables are
pinned **at the measured value**, not under a ceiling, because the board is a function of this repo, so
a number that moves either way is a routing change somebody should read: the bar, every per-net detour,
KiCad's warnings item by item, every via in any pad, the courtyard vias and same-net slots by what they
are, the routed millimetres and the switch-node copper. The one tolerance left is the pour's area
(`PLANES`, 0.05 mm2: KiCad's fill), and the bottleneck floors (`BOTTLENECK`, empty on both boards).
Until 2026-10-19 this sentence said "zero margin" while the bar, the detours and the same-net count
were `<=` ceilings well above the build (buck's `angles` 8 against 4 built, `segments` up to micro + 5,
+0.05 on every detour) and KiCad's warnings and the total via-in-pad were not pinned at all: the tools
refuter (round 3, verify/r3-refute-tools/harness-buck.log) made each of those worse on a real build and
the test passed 12 times out of 12.

Tables are recorded for the boards the native router finishes (blinky, buck). c3_usb and node are
left with `VBUS` unrouted at their USB-C connector J1 (the dense-connector case `docs/direction.md`
§5 names as where locks earn their keep); for them this file asserts the refusal, not a ledger.
`RETURNS` and `PARALLEL` cover all five, because `test_route_verify_stitch.py` reads the emitted
boards whether or not they are finished.
"""

from __future__ import annotations

import re
import shutil
from pathlib import Path

import pytest

from pcbc.build import build_job
from pcbc.compile import compile_design
from pcbc.language import load_board
from pcbc.netcheck import check_copper

from conftest import vehicle_examples  # noqa: E402
from conftest import write_split
from conftest import copy_board_file

EXAMPLES = vehicle_examples()  # buck is the pre-migration board here: conftest.vehicle_examples
COMPLETE = ("blinky", "buck")
UNFINISHED = ("c3_usb", "node")
UNFINISHED_NET = {
    # The net each unfinished example leaves open, and whether any generated copper of it was laid (kept since the
    # merge of planes-r2, 2026-10-18: an unfinished net keeps its routed links); `(None, gate)` for one that routes every
    # link and stops at the route stage's gates, on the gate its error starts with. Since round 3 (2026-10-18,
    # `verify/r3-router/t6-decl-*.json`) both route every link (node's U3.5 and c3_usb's R_CC2.1 keep their one way out)
    # and stop on the USB pair's coupling, as both boards' pair did beside their open links before.
    # Measured 2026-10-18 since the tee (docs/net-path-physics.md "The tee"; verify/tee/tests/run6-kicad.log): c3_usb's
    # VBUS is finished and CC2 is open (its hop refuses to close J1.B4A9's one exit, and the router finds no way from
    # J1.B5), with nothing of CC2 laid; node's VBUS lays its tee and stays open on the off-path link U2.3 -> U3.5.
    # Both were VBUS (2026-09-25 to 2026-10-17).
    # Round 4 (2026-10-19, verify/r4-router/boards-m10), where r3-grid and parts-r3 meet: c3_usb leaves CC2 open (J1.B5 ->
    # R_CC2.1, nothing of it laid) and no promotion round does better; node routes every link (the plain order).
    "c3_usb": ("CC2", False),
    "node": (None, "a differential pair is not coupled: pair USB_DN/USB_DP"),
}

BAR = {
    # Ceilings on the copper bar of the emitted board (`copper_bar` totals), native router. `vias` is
    # `vias_leftover`: copper no `pcbc:` group names, which natively is none (the router's copper is
    # `pcbc:route:<net>`), so it is 0 and the router's vias are counted, exactly, in `VIAS_PATTERN`.
    # `angles` is KiCad's `track_angle` warning count; buck's fell 20 -> 4 against the old router's
    # board (the native router prices a corner by the copper it forces on the next track and pulls its
    # path taut against that price; `route_cost`).
    #
    # Re-recorded 2026-09-25 for the native router, and **two of buck's ceilings rose**, said here
    # because the refuters found them raised in silence: `off45` 0 -> **3** (three legs off the 45-degree
    # grid; which pieces, and why, has not been measured) and
    # `detour` 2.51 -> **2.59** (`EN`, see DETOURS). `vias` 1 -> 0, `micro` 7 -> 1 and `angles`
    # 20 -> 4 fell. Measured by `scratchpad/native/record.py` (a native build of a copy of each board).
    #
    # **Exact since 2026-10-19** (round 3b, verify/r3b-tools/measure-*.log, a build of a copy of each board
    # on tools-r3): every key is the build's value and a value that moves either way fails. `segments` is
    # KiCad's own `track_segment_length` count of the staircases `micro` counts (was a `micro + 5` ceiling).
    # buck's were ceilings above the build: `off45` 3 -> **2** built, `micro` 1 -> **0**, `angles`
    # 8 -> **0**, `segments` <= 6 -> **0**; `detour` is now the worst net and its value, `EN` 2.84.
    #
    # Re-measured 2026-10-19 on tools-r4 (tools-r3 merged onto dev-next 4a4f429: r3-grid's grid rules and parts-r3's
    # lands; verify/r4-tools/fab/show-*.txt): blinky's LED detour 1.03 -> **1.04**; buck `off45` 2 -> **0** (a build
    # error since the grid rules), `micro` 0 -> **3** and `segments` 0 -> **3** (dev-next's "the jog leaves a leg under
    # 0.2 mm" above, KiCad's three track_segment_length items: two on 5V at C_OUT1, BOOT's 0.0283 mm sub-grid jog),
    # `angles` 0 -> **4** (VIN's and FB's 90 degree corners, two items each), worst detour `EN` 2.84 -> **2.92**.
    "blinky": {"vias": 0, "off45": 0, "micro": 0, "segments": 0, "detour": ("LED", 1.04), "angles": 0},
    "buck": {"vias": 0, "off45": 0, "micro": 3, "segments": 3, "detour": ("EN", 2.92), "angles": 4},
}
# **Re-recorded 2026-10-02 for docs/physics-subjects.md O2 (b)**: the vehicle buck declares no current (three plain
# NetReqs), so no net has a via group, no spine and no power row. `detour` 2.59 -> **2.84** (`EN`, measured by
# `scratchpad/subjects-build/kfix/fab_metrics.py buck`; the ceiling rose and is said here); the others fell or held.
# **Re-recorded 2026-09-30 for docs/net-path-physics.md PR 9 on the vehicle buck** (the board as it shipped,
# `conftest.vehicle_examples`): VIN's own links now change layer through flow-through 3-via groups (the
# count from `via_barrel`, judged at the worst barrel) and run 1.09 mm on B.Cu, where they were three lone
# 0.4 mm vias (0.871 A each) at 0.781 mm. VIN's worst path rises 0.871 -> 1.999 A (no longer under its
# 2 A) and the stitch carrier stops looking for rungs (group barrels are not lone vias). The price,
# recorded rather than hidden: VIN's routed length 32.489 -> 53.765 mm (detour 1.53 -> 2.53), the
# `track_angle` count 4 -> 8, one more pcbc via under a courtyard (2 -> 3), the GND pour 903.64 -> 914.46 mm2.

"""`detour` is the worst per-net ratio of routed length to the shortest possible (`copper_bar`); buck's
2.59 is `EN`, which leaves `U1` round the `FB` and `SW` copper routed before it on F.Cu."""

PLANES = {
    # The filled pour's area, mm2 (KiCad 10.0.6). blinky's is the old router's to the last digit: its
    # only copper is the patterns' and the pour fields are the ones every shipped plane carried
    # (`route_native.plane_pours`). buck's is 31.95 mm2 smaller: the router takes B.Cu for its layer
    # changes where the old router kept to F.Cu.
    "blinky": {("GND", "B.Cu"): 942.54},
    "buck": {("GND", "B.Cu"): 921.39},  # 921.86 -> 922.0 mm2 2026-10-17, the grid rules' copper (direction.md §5d); 921.39 since r3-grid
}

TAP_NECKED = {"blinky": 0, "buck": 0}  # docs/physics-subjects.md O2 (b), re-measured 2026-10-02: the vehicle declares no current
"""Tap stubs the tap pattern necks to a pad's across dimension (a `track_width` hit each), unchanged."""

COURTYARD = {
    "blinky": [],
    # By what each one is (via, reason, owner net, courtyard), not by count (2026-10-19, round 3b: the same
    # via re-attributed to SW under L1 passed the count). Measured on tools-r3, verify/r3b-tools.
    "buck": [((16.81, 8.682), "route", "EN", "U1")],
}
"""pcbc's own vias inside another part's courtyard (`copper_bar.vias_in_courtyard`): buck's one is a
router via (`route`) of `EN` under `U1`'s courtyard, where the old router placed none. A warning-grade census,
not a rule: the courtyard is an assembly keep-out and KiCad's DRC checks copper, not this."""

DETOURS = {
    "blinky": {"LED": 1.04},
    # Re-measured 2026-10-17 for the grid rules (direction.md §5d): 5V 1.05 -> 1.11, EN 2.84 -> 3.01, FB 1.0 -> 1.09,
    # GND 0.49 -> 0.5, SW 1.56 -> 1.57 (straight pad entries and the 0.05 mm placement grid); BOOT and VIN held.
    # Re-measured 2026-10-18 (r3-grid, every origin on the 0.05 mm grid): SW 1.57 -> 1.64, the one net past its +0.05 band:
    # C_BOOT stands 0.06 mm right and 0.05 mm down (on the grid), its SW pad 0.03 mm off U1.SW's column with U1.BOOT
    # between, and C_BOOT.2 -> U1.SW goes round the BOOT pin. 5V 1.12, FB 1.1, VIN 1.23, EN 2.92, BOOT 0.56: in their bands.
    "buck": {"5V": 1.12, "BOOT": 1.01, "EN": 2.92, "FB": 1.1, "GND": 0.5, "SW": 1.64, "VIN": 1.23},
}
"""Exact since 2026-10-19 (round 3b): each net's detour is the build's, where it was a +0.05 band over the pin (a
pattern could push every net to its pin + 0.049 and pass). Re-measured on tools-r4 (dev-next's grid and lands): blinky
LED 1.03 -> 1.04; buck 5V 1.11 -> 1.12, BOOT 1.0 -> 1.01, EN 3.01 -> 2.92, FB 1.09 -> 1.1, VIN 1.21 -> 1.23."""

ROUTED_MM = {"blinky": 24.1, "buck": 94.9}
"""`copper_bar.totals.routed_mm`, exact (2026-10-19, round 3b: buck's 94.9 x 1.5 passed with nothing pinning it).
Re-measured on tools-r4: blinky 23.3 -> 24.1 (LED is the router's 1.04 mm track, the KT-0603R land), buck 91.1 -> 94.9."""

SWITCH_COPPER = {
    "blinky": [],
    "buck": ["SW: switch-node copper 2.3 mm2 (F.Cu 2.3 mm2), 0 vias, 14.297 mm of track; pads excluded"],  # 2.2 mm2, 13.527 mm on tools-r3
}
"""The build's `switch_copper` lines (never a gate in the build), pinned here as the sentence the build prints
(2026-10-19, round 3b: SW's area x4 passed). Measured on tools-r3, verify/r3b-tools."""

WARNINGS = {
    # Every KiCad DRC warning on the emitted board, by its identity (`netcheck._item`: severity, type, and each item
    # it names by KiCad's description and position), as `pcbc tool commit` compares them (`tool.judge`, ai-tools
    # round 6). A count per type cannot see a swap (two `track_angle` gone and two `courtyards_overlap` come, or one
    # corner gone and another drawn, at the same count) and nothing pinned the warnings at all until 2026-10-19
    # (round 3b; the tools refuter's `m_drc_new_warnings` and `m_drc_swap` passed). Measured on tools-r3
    # (verify/r3b-tools/measure-*.log). Both boards carry KiCad's `lib_footprint_issues`, one per footprint
    # (the parts are the project's own `components/`, not a KiCad library). The canary's `length_out_of_range` is not
    # here: it fires on purpose, and on the same board KiCad names different objects for it from run to run (blinky:
    # the two LED tracks once, the two LED pads the next; verify/r3b-tools/harness-blinky-try2.log). `CANARY` pins it
    # by its measure, as `tool.MEASURED_TYPES` leaves it to its count.
    # Re-measured on tools-r4 (dev-next 4a4f429: every origin on the 0.05 mm grid, D1 the KT-0603R land), 2026-10-19,
    # verify/r4-tools/fab/show-*.txt: the footprints at their grid origins, and buck's corners and short legs, which
    # BAR counts (`angles` 4, `segments` 3), by identity.
    "blinky": sorted([
        "warning:lib_footprint_issues | Footprint D1 @ (31.200,12.500)",
        "warning:lib_footprint_issues | Footprint R1 @ (8.950,12.500)",
    ]),
    "buck": sorted([
        "warning:lib_footprint_issues | Footprint U1 @ (16.500,8.850)",
        "warning:lib_footprint_issues | Footprint C_OUT2 @ (29.150,16.300)",
        "warning:lib_footprint_issues | Footprint C_BOOT @ (16.050,6.500)",
        "warning:lib_footprint_issues | Footprint R_EN @ (18.250,6.450)",
        "warning:lib_footprint_issues | Footprint J_OUT @ (36.300,13.000)",
        "warning:lib_footprint_issues | Footprint R_FB_TOP @ (19.100,7.700)",
        "warning:lib_footprint_issues | Footprint R_FB_BOT @ (20.450,6.450)",
        "warning:lib_footprint_issues | Footprint C_IN1 @ (16.500,11.750)",
        "warning:lib_footprint_issues | Footprint C_OUT1 @ (29.150,14.050)",
        "warning:lib_footprint_issues | Footprint L1 @ (22.900,14.050)",
        "warning:lib_footprint_issues | Footprint J_IN @ (3.700,12.000)",
        "warning:lib_footprint_issues | Footprint C_IN2 @ (19.900,9.500)",
        "warning:track_angle | Track [VIN] on F.Cu, length 0.4384 mm @ (18.390,9.500) | Track [VIN] on F.Cu, length 0.7340 mm @ (18.950,9.500)",
        "warning:track_angle | Track [VIN] on F.Cu, length 0.4384 mm @ (18.390,9.500) | Track [VIN] on F.Cu, length 0.7340 mm @ (18.950,9.500)",
        "warning:track_angle | Track [FB] on F.Cu, length 0.2770 mm @ (18.867,7.253) | Track [FB] on F.Cu, length 0.4470 mm @ (18.590,7.253)",
        "warning:track_angle | Track [FB] on F.Cu, length 0.2770 mm @ (18.867,7.253) | Track [FB] on F.Cu, length 0.4470 mm @ (18.590,7.253)",
        "warning:track_segment_length | Track [5V] on F.Cu, length 0.1720 mm @ (28.748,14.098)",
        "warning:track_segment_length | Track [BOOT] on F.Cu, length 0.0283 mm @ (15.570,6.810)",
        "warning:track_segment_length | Track [5V] on F.Cu, length 0.0679 mm @ (28.700,14.050)",
    ]),
}

CANARY = {
    # KiCad's one `pcbc_canary` item (the rule file parses), by its type and its own sentence without the objects it
    # names: the canary net's routed length. Measured on tools-r3, 2026-10-19 (round 3b).
    # Re-measured on tools-r4: blinky 22.4930 -> 23.3346 mm, buck 24.1249 -> 25.5889 mm (dev-next's 5V, 25.589 in PATH_MM).
    "blinky": "length_out_of_range: Track length out of range (rule 'pcbc_canary' max length 0.0010 mm; actual 23.3346 mm)",
    "buck": "length_out_of_range: Track length out of range (rule 'pcbc_canary' max length 0.0010 mm; actual 25.5889 mm)",
}

DRC_WARNINGS = {"blinky": 2, "buck": 12}
"""The build's `drc_warnings`, exact: `WARNINGS` less what `netcheck.check_copper` leaves out of it (KiCad's
`track_angle` and `track_segment_length`, which are `BAR`'s `angles` and `segments`, and the warnings of pcbc's own
rules, here the canary's `length_out_of_range`): the `lib_footprint_issues`, one per footprint. Measured on
tools-r3, 2026-10-19 (round 3b)."""

VIA_IN_PAD = {"blinky": 0, "buck": 0}
"""Every via touching any pad (`fab.via_in_pad`, the build's `thermal.via_in_pad`), exact: the blocker count only
sees passives and MP pegs, and a via on an IC pin is accepted by fab as filled and capped, which is a fab cost the
person ordering pays. Neither board declares a `Thermal()` land, so every such via would be a router's or a tap's.
Pinned 2026-10-19 (round 3b: 0 -> 3 passed)."""

PASSIVE_PADS = {"blinky": 4, "buck": 18}

VIAS_PATTERN = {
    # Exact per reason. `route` is the native router's own layer changes.
    "blinky": {"tap": 1},
    "buck": {"route": 5, "tap": 6},  # docs/physics-subjects.md O2 (b), re-measured 2026-10-02: the vehicle declares no current
}

REFUSED = {
    "blinky": {},
    # `stitch: 3` is new: the router puts `VIN`'s layer changes on single 0.4 mm-drill vias (the old router
    # kept VIN on F.Cu), a 2 A rail needs three barrels per change, and the parallel carrier finds no
    # site for a rung at any of the three (two would sit in a pad, one against copper).
    "buck": {"hop": 2},  # docs/physics-subjects.md O2 (b), re-measured 2026-10-02: the vehicle declares no current; the spine is deleted (O4)
}

SPINE_REFUSED = {
    "blinky": [],
    "buck": [],  # the spine pattern is deleted (docs/physics-subjects.md O4)
}

TAP_REFUSED = {"blinky": [], "buck": []}

STITCH_REFUSED = {
    "blinky": [],
    "buck": [],
}

RUNGS = {"blinky": [], "buck": []}

OWNS = {
    # (segments, vias) per `pcbc:` role on the emitted board.
    "blinky": {"hop": (5, 0), "tap": (1, 1)},  # 3 -> 5 hop segments 2026-10-17: the relaxer's pulls of the LED hop enter a pad off its axis and are refused (direction.md §5d)
    "buck": {"route": (61, 5), "tap": (6, 6)},  # 39 -> 58 route segments 2026-10-17: every pad entry is an axis stub plus its jog (direction.md §5d); 61 since r3-grid (every origin on the 0.05 mm grid)
}

SOFT = {
    "blinky": {"width_power": 0},
    # buck 8 -> 1: the router draws every net at its class width; the one hit is the tap stub
    # `TAP_NECKED` names.
    "buck": {"width_power": 0},  # docs/physics-subjects.md O2 (b), re-measured 2026-10-02: the vehicle declares no current (no per-layer class rule since PR 3)
}

SPINE_LINKS = {
    "blinky": {},
    "buck": {},  # the spine is deleted (O4)
}

SPINE_NETS = {
    "blinky": {},
    "buck": {},  # the spine is deleted (O4)
}

BOTTLENECK = {
    # (what the worst pad-to-pad path carries, mm under class width). buck's `VIN`: 1.21 A through a
    # necked track on the old router's board; natively 0.871 A through one 0.4 mm-drill via (every track at
    # class width, 0 mm under it). Still short of its declared 2 A either way: `UNDER`.
    "blinky": {},
    "buck": {},  # O2 (b): the vehicle declares no current, so no Path has an ampacity row
}
UNDER = {"blinky": [], "buck": []}
"""Re-recorded 2026-10-01 (refutation round 1, defect 1): buck's `GND` declares 2 A and is poured; its pads
reach the pour through single vias rated under 2 A, which version 1 does not size, so its row says
`not rated: pour` (never `ok`) and the build prints it with the power moves."""

SAME_NET = {
    "blinky": [],
    # Re-measured on tools-r4: none on buck (verify/r4-tools/fab/show-buck.txt); tools-r3's slot, a 0.16 mm VIN track
    # (17.41,9.96)-(17.91,9.46) 0.1109 mm from U1.3, is not on dev-next's board.
    "buck": [],
}
"""Re-recorded 2026-09-25 for the native router: buck 0 -> **1**, a new same-net clearance slot (two
pieces of one net closer than `clearance_min` with no copper between them) that the old router's board
did not have. **Pinned by what it is since 2026-10-19** (round 3b; it was a `<=` count, so a second slot
on a board with none, or a different slot in place of this one, passed): a 0.16 mm VIN track
(17.41,9.96)-(17.91,9.46) 0.1109 mm from U1.3, the pad it serves (`route_verify.same_net_slots`)."""

LEFTOVER = {
    # (the spine's millimetres, the rest's) on each spined net; natively the rest is the router's own
    # `route` copper, which the bar counts as pattern copper, so the second number is 0.
    "blinky": {},
    "buck": {"5V": (25.589, 0.0), "VIN": (26.279, 0.0)},  # 5V 24.125 -> 25.483, VIN 25.69 -> 25.74 mm 2026-10-17: the grid rules' axis stubs (direction.md §5d); 25.589 / 26.279 since r3-grid
}

RETURNS = {
    # Every via on a net carrying `Constraint.reference`, (net, at, verdict, nearest reference-net via
    # mm), on the five emitted boards. c3_usb has two `USB_DP` vias of the single-net joins at `U3`, both `lost` (two
    # layers, one pour on B.Cu: a via onto B.Cu leaves the reference); node, since the parts round's lands, two `USB_DN`
    # vias by `U3`, both `net_change`.
    "blinky": (),
    "buck": (),
    # Re-measured 2026-10-18 (r3-grid): four, all `lost`. USB_DN's join at U3 changes layer twice since the grid rules
    # (grid-r2's straight pad entries: its build carries the same two USB_DN vias), and USB_DP's two moved with J1 and U3
    # on the 0.05 mm grid. Were USB_DP (19.604, 21.382) 2.8041 and (21.89, 20.366) 1.646 (2026-10-16).
    "c3_usb": (
        # Re-measured 2026-10-16 (integrate, verify/integrate/measure-repin.log): (21.89, 20.366), 1.646 mm to the GND
        # via at (23.1999, 21.3628); was (20.874, 20.366), 1.96. 106876f anchors a Place(to=) on the pads of the pin it
        # names, which moves C_3V3, C_VBUS, C_VBUS_HF, J1, U3, R_CC1 and R_CC2, and with U3 its USB_DP join.
        # Round 3 (2026-10-18, verify/r3-router: the USB_DP route moves with CC2 routed and VBUS's tee): (23.16, 19.604),
        # 0.9674 mm to the GND via at (23.1, 18.6385), inside RETURN_MM and `lost` all the same (decided before a distance).
        # Round 4 (2026-10-19, verify/r4-router/stitch-values-m10.txt), router-r3 where r3-grid and parts-r3 meet: two,
        # both USB_DP's single joins, (20.112, 23.668) 3.8594 mm and (21.128, 19.858) 1.008 mm from a GND via; USB_DN
        # changes layer nowhere.
        ("USB_DP", (20.112, 23.668), "lost", 3.8594),
        ("USB_DP", (21.128, 19.858), "lost", 1.008),
    ),
    # Restored 2026-10-19 (r3b-integrate): the r3-grid/parts-r3 merge (531efd1) dropped node's row. Measured where they
    # meet (verify/r3b-integrate, the declared node built on e1a577a): parts-r3's two USB_DN vias by U3, net_change both,
    # on the 0.05 mm grid (parts-r3 alone: (28.9258, 33.3708) 2.346 and (30.1704, 35.86) 3.0914).
    "node": (
        ("USB_DN", (28.748, 33.5486), "net_change", 2.4033),
        ("USB_DN", (29.637, 35.86), "net_change", 2.3507),
    ),
    "ds2": (),
}

PARALLEL = {
    # Every parallel-via group on an unpoured path link that carries a declared current, (anchor, barrels, barrels
    # needed), five boards. Re-measured 2026-10-02 (docs/physics-subjects.md PR 3): a net carries no current, so only a
    # current Path's links are counted. The vehicle buck, blinky and ds2 declare none; node's VBUS is unrouted and
    # its LOAD changes no layer; c3_usb's 3V3 (0.5 A, Path line 268) changes layer twice through one 0.4 mm barrel.
    "blinky": {},
    "buck": {},
    # Round 3 (2026-10-18, verify/r3-router): VBUS finishes on both vehicles. c3_usb's 0.5 A VBUS changes layer five
    # times through one 0.4 mm barrel each (the leads' and the trunk's); node's 1 A trunk through a 2-via group, each
    # 0.5 A lead through one barrel.
    # Round 4 (2026-10-19, verify/r4-router/stitch-values-m10.txt), where r3-grid and parts-r3 meet: c3_usb's 3V3 vias
    # moved and its VBUS trunk changes layer once (three barrels before); node's trunk group stands at (25.9032, 34.082).
    "c3_usb": {
        "3V3": (((10.206, 12.492), 1, 1), ((35.098, 10.714), 1, 1)),
        "VBUS": (((17.826, 21.128), 1, 1), ((25.446, 11.73), 1, 1), ((21.89, 21.128), 1, 1)),
    },
    "node": {"VBUS": (((27.859, 36.2156), 1, 1), ((25.9032, 34.082), 2, 2), ((32.1262, 36.2156), 1, 1))},
    "ds2": {},
}

THERMAL = {
    # (want, got, in pad, in plane, pitch, theta C/W, rise C, verdict); neither complete board declares one.
    "blinky": {},
    "buck": {},
}

UNFINISHED_PLANES = {
    # {plane: (islands, filled mm2)} on the emitted board of each unfinished example, measured 2026-09-25
    # (KiCad 10.0.6; `scratchpad/native/fix2/measure_r.py`). node's are its two inner planes, the only
    # four-layer pours in this repo: the plane gate (`build._plane_gate`) is asked of them on every
    # build even though the board stops at `VBUS`, and this is the only place that answer is held
    # (the second refutation round, major 4: inner-layer island blindness passed the suite).
    # c3_usb: 1026.35 since the tee (2026-10-18; verify/tee/tests/run7.log): VBUS is finished, its leads and trunk run on
    # B.Cu through the pour; 1053.27 from 106876f (2026-10-16); 1070.36 before VBUS and 3V3 became Paths. node: 2511.73 /
    # 2539.11 with the tee and planes-r2 merged (2026-10-18, verify/r3-router/merge-decl-node.pin.json): the unfinished
    # VBUS keeps its five routed links, tee included, and their inner-layer vias cut both planes; 2516.29 / 2543.67 with
    # the tee alone; 2517.18 / 2544.56 before.
    # Round 3 (2026-10-18, verify/r3-router/t6-decl-*.json): c3_usb 1023.17 (CC2 routes, and the exits kept for single-exit
    # pads move other copper), node 2510.84 / 2538.22 (VBUS finishes: U3.5's branch and via).
    # Round 4 (2026-10-19, verify/r4-router/boards-m10): c3_usb 1025.3 (CC2 open, VBUS a tee), node 2509.95 / 2537.33,
    # router-r3 where r3-grid and parts-r3 meet.
    "c3_usb": {"GND B.Cu": (1, 1025.3)},
    "node": {"3V3 In2.Cu": (1, 2509.95), "GND In1.Cu": (1, 2537.33)},  # GND 2545.0 before physics-subjects PR 3-8 (re-measured 2026-10-02)
}

OVERLAPS = {
    # (net, what `route_native.merge_overlaps` did) per resolved overlap on each unfinished example,
    # measured 2026-09-26 (`scratchpad/native/fix3/acc/table.json`). c3_usb: USB_DP's 3.695 mm run along
    # itself and USB_DN's 0.926 mm fold (its turn is joined by other copper, so no tail is cut) are
    # dropped. node: USB_DP's fold at (32.232,32.665) is dropped with the container's tail (nothing else
    # is at the turn), and GND's second tap stub is cut back to the first tap's via.
    # c3_usb: two more USB_DP drops since the tee (2026-10-18; verify/tee/tests): the pair routes round J1.B4A9's kept
    # exit. EN's since physics-subjects PR 3 (re-measured 2026-10-02). node's VBUS since 2026-10-16: the unfinished net
    # keeps the links that routed, and one of its runs laid along its own copper is dropped by the merge (with the tee too,
    # verify/r3-router/merge-decl-node.pin.json).
    # Round 4 (2026-10-19, verify/r4-router/boards-m10): where r3-grid and parts-r3 meet, and a tee's two leads merged
    # where B4A9's ran 0.254 mm along A4B9's into the tee point (the third VBUS drop on c3_usb).
    "c3_usb": [("3V3", "dropped"), ("GND", "dropped"), ("USB_DN", "dropped"), ("USB_DN", "dropped"), ("USB_DP", "dropped"), ("USB_DP", "dropped"), ("VBUS", "dropped"), ("VBUS", "dropped"), ("VBUS", "dropped")],
    "node": [("GND", "dropped"), ("USB_DN", "dropped"), ("USB_DN", "dropped"), ("USB_DP", "dropped"), ("USB_DP", "dropped"), ("VBUS", "dropped")],
}

UNFINISHED_SWEPT = {
    # (kind, net, reason, owner) of what `route_native.prune_dangling` removed from each unfinished example, sorted.
    # c3_usb since the tee (2026-10-18, verify/tee/tests/run8.log): VBUS is finished, and U3.5's fanout escape (a via and
    # its stub) is left joined on one layer once the off-path branch reaches U3.5 another way.
    # Round 4 (2026-10-19, boards-m10): nothing on either.
    "c3_usb": [],
    "node": [],
}

UNFINISHED_OPEN = {
    # {net: open links} on each unfinished example, the router's count and KiCad's: none on either since round 3
    # (2026-10-18, verify/r3-router/t6-decl-*.json); CC2's one and VBUS's one with the tee and planes-r2; VBUS's six on
    # both until 2026-10-16, two until the tee.
    # Round 4 (2026-10-19, boards-m10): c3_usb's CC2, one link, on both counts.
    "c3_usb": {"CC2": 1},
    "node": {},
}

UNFINISHED_THERMAL = {
    # The `Thermal("U1.49")` array on each unfinished example's emitted board, as `THERMAL` above: 9 barrels
    # on c3_usb (two layers, one per block at the land's 1.97 mm block pitch) and 12 on node (four layers, the
    # pitch derived from the 3V3 plane's antipads), both `served`, both wholly inside the land.
    "c3_usb": {"U1.49": (9, 9, 9, 9, 1.97, 25.68, 8.99, "served")},  # 1.97: EasyEDA's land sets its blocks 1.97 and 1.98 mm apart (KiCad's 1.975)
    "node": {"U1.49": (12, 12, 12, 12, 0.850101, 27.85, 9.75, "served")},
}


@pytest.mark.kicad
@pytest.mark.parametrize("name", COMPLETE)
def test_example_builds_to_fab(tmp_path: Path, name: str):
    src = EXAMPLES / name
    board = tmp_path / f"{name}.py"
    copy_board_file(board, src / f"{name}.py")
    if (src / "components").exists():
        shutil.copytree(src / "components", tmp_path / "components", dirs_exist_ok=True)  # blinky's two parts carry no 3D models
    result = build_job(board, upto="fab", force=True)
    assert result.get("error") is None, result.get("error")
    # The copper bar, recorded when the plan last changed: a change that makes copper uglier
    # (more vias, more staircases, a longer detour) fails here, as schematic readability does.
    route = next(st for st in result["steps"] if st["stage"] == "route")
    # The build never ships a dangling track or via of its own (fourth review, C4; critique #1): the
    # route stage removes what KiCad would call dangling before it becomes an object
    # (`route_native.prune_dangling`), and KiCad's own count on the emitted board is zero.
    assert not [k for k in route["drc_by_type"] if k.endswith(("track_dangling", "via_dangling"))], (name, route["drc_by_type"])
    # And what that sweep removed, exactly (the second refutation round, major 7): nothing on either
    # complete board. Every piece pcbc wrote here is joined on both sides; a removal would be a note
    # (`prune: removed ...`) and would move this list.
    assert route["route_stats"]["dangling_removed"] == [], (name, route["route_stats"]["dangling_removed"])
    assert not [n for n in route["notes"] if n.startswith("prune:")], name
    totals = route["copper_bar"]["totals"]
    bar = BAR[name]
    # Exact, every key (round 3b): a value that falls is a re-pin somebody reads, as one that rises is.
    for key, got in (("vias", totals["vias_leftover"]), ("off45", totals["off45"]), ("micro", totals["micro"])):
        assert got == bar[key], (name, key, got, bar[key], route["copper_bar"]["lines"])
    assert totals["vias_pattern"] == VIAS_PATTERN[name], (name, totals["vias_pattern"], VIAS_PATTERN[name], "D.4: exact, not a ceiling")
    assert tuple(totals["worst_detour"]) == bar["detour"], (name, totals["worst_detour"], bar["detour"], route["copper_bar"]["lines"])
    assert route["geometry"]["segments"] == bar["segments"], (name, route["geometry"], bar["segments"], "BAR: KiCad's own count of the staircases")
    # pcbc's own 135-degree corner rule (finding 5), exact like the rest of the bar.
    assert route["geometry"]["angles"] == bar["angles"], (name, route["geometry"], bar["angles"], "BAR: `track_angle`, pcbc's own geometry rule")
    # Per net and exact, so a pattern cannot move one net's detour unrecorded (finding 16; round 3b).
    assert totals["detours"] == DETOURS[name], (name, totals["detours"], DETOURS[name], "DETOURS: exact per net; a net that appears or disappears is a routing change nobody recorded")
    assert totals["routed_mm"] == ROUTED_MM[name], (name, totals["routed_mm"], ROUTED_MM[name], "ROUTED_MM: the copper's length, exact")
    courtyard = [(tuple(v["via"]), v["reason"], v["owner"], v["courtyard"]) for v in totals["vias_in_courtyard"]]
    assert courtyard == COURTYARD[name], (name, totals["vias_in_courtyard"], "COURTYARD: a pattern via under another part's keep-out, by what it is")
    # KiCad's warnings on the build record (round 3b): by type and in total, exactly the identities `WARNINGS` pins
    # (those are asked of the board itself below, item by item) and the canary's one item. A new warning type, or one
    # type swapped for another at the same total, fails here.
    from collections import Counter

    want_types = Counter(w.split(" | ")[0] for w in WARNINGS[name]) + Counter({"warning:" + CANARY[name].split(":")[0]: 1})
    assert route["drc_by_type"] == dict(sorted(want_types.items())), (name, route["drc_by_type"], "WARNINGS + CANARY: KiCad's DRC items by type")
    assert route["drc_warnings"] == DRC_WARNINGS[name], (name, route["drc_warnings"], DRC_WARNINGS[name], "DRC_WARNINGS: the build's own warning count")
    assert route["switch_copper"] == SWITCH_COPPER[name], (name, route["switch_copper"])
    assert (route.get("core_drc_notes") or []) == [], (name, route.get("core_drc_notes"), "a DRC item on a core line of a complete example is a change nobody recorded")
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert route["router"] == "native" and not route.get("unrouted") and route["copper"] == "verified", route
    # R2 C.6 and D.4: the refusals are exact, nothing pcbc wrote is hard-refused, and the copper the
    # patterns own is what the census says it is. A pattern that stops claiming a net fails here.
    assert route["refused"] == REFUSED[name], (name, route["refused"], route["pattern_moves"])
    assert not any(r["hard"] for r in route["refusals"]), route["refusals"]
    assert [(r["what"], r["rule"]) for r in route["refusals"] if r["pattern"] == "tap"] == TAP_REFUSED[name], (name, route["refusals"])
    assert [(r["what"], r["rule"]) for r in route["refusals"] if r["pattern"] == "spine"] == SPINE_REFUSED[name], (name, route["refusals"])
    assert [(r["what"], r["rule"]) for r in route["refusals"] if r["pattern"] == "stitch"] == STITCH_REFUSED[name], (name, route["refusals"])
    # `docs/stitch-plan.md` S4: every rung pcbc wrote, and whether it is joined to the anchor it is
    # supposed to be parallel to, on **both** layers its barrel spans. `fails` is the only fatal
    # thing in `build._barrel_gate` and it is empty on every board: a rail that is still short is a
    # printed move, a rung that is not a rung is a pcbc bug.
    barrel = route["parallel"]
    assert [(r["net"], tuple(r["at"]), tuple(r["anchor"]), r["mm"], r["joined"]) for r in barrel["rungs"]] == [
        (n, tuple(a), tuple(b), mm, j) for n, a, b, mm, j in RUNGS[name]
    ], (name, barrel["rungs"])
    assert barrel["fails"] == [], (name, barrel["fails"])
    assert all(r["joined"] == r["spans"] for r in barrel["rungs"]), (name, barrel["rungs"])
    # And the copper is where the census says it is: a rung is one via and two links, so the stitch
    # millimetres on the bar are exactly the two link segments and nothing counts them as route.
    stitch_mm = {n: r["stitch_mm"] for n, r in route["copper_bar"]["nets"].items() if r.get("stitch_mm")}
    assert stitch_mm == {}, (name, stitch_mm)
    # B.4's own rule, asked of the built board — and asked so that it **can** fail, which it could
    # not before the S7 review (findings 1, 7, 12, 20). The gate is handed the copper pcbc wrote, off
    # the sidecar: a hop, a spine trunk or a backbone link narrower than its class is a bug a pattern
    # committed, and the two reasons R-I3 exempts (`tap`, `fanout`) are the pad necks `TAP_NECKED`
    # already counts. The probe below shows it firing.
    from pcbc.ampacity import power_bottlenecks
    from pcbc.copper import power_ampacity_failures
    from pcbc.fab import _owned_copper, board_roles

    job = compile_design(load_board(board))
    routed_pcb = tmp_path / "layout" / name / "routed" / "layout.kicad_pcb"
    routed = routed_pcb.read_text()
    owned_cu = _owned_copper(board_roles(routed))  # off the board's own `pcbc:` groups, as fab reads it
    assert power_ampacity_failures(job, routed, owned=owned_cu) == [], name
    # And the honest whole-net number beside it: what the worst pad-to-pad path carries, vias
    # included. A ledger — `carries` must not fall and `under_mm` must not rise.
    from pcbc.fab import _via_groups

    bottleneck = power_bottlenecks(job, routed, groups=_via_groups(board_roles(routed)))  # the router's via groups, as fab reads them
    necked = [(n, r, 0.1) for n, r, _w, *_rest in owned_cu if r not in ("tap", "fanout") and n in bottleneck]
    assert bool(power_ampacity_failures(job, routed, owned=necked)) == bool(necked), (name, necked[:2], "a gate that cannot fail is not a gate")
    got = {n: (r["carries"], r["under_mm"]) for n, r in bottleneck.items() if not r["zoned"]}
    assert sorted(got) == sorted(BOTTLENECK[name]), (name, sorted(got), "a power net that appears or disappears here is a change nobody recorded")
    for net, (carries, under) in sorted(BOTTLENECK[name].items()):
        assert got[net][0] >= carries - 1e-9 and got[net][1] <= under + 1e-9, (name, net, got[net], (carries, under), "BOTTLENECK: a floor that rises and a ceiling that falls")
    assert sorted(n for n, r in bottleneck.items() if r["verdict"] not in ("ok",)) == UNDER[name], (name, {n: r["verdict"] for n, r in bottleneck.items()})
    # And the same shortfall in the **build's own output**, which is the half that was missing: the
    # measurement lived in `fab/report.json` and `FAB_NOTES.md` while `pcbc build` printed
    # `copper: verified`, `error: null` and exited 0 on three boards with a rail under its declared
    # current. One move per `UNDER` net, in the fab step and at the top of the result.
    fab_step = next(s for s in result["steps"] if s.get("stage") == "fab")
    assert [m.split(":")[0] for m in fab_step["power"]] == UNDER[name], (name, fab_step["power"])
    assert result.get("power", []) == fab_step["power"], (name, result.get("power"))
    assert ("power" in result) == bool(UNDER[name]), (name, "a board with nothing to say says nothing")
    if name == "buck":
        # And the author who wants the stop gets it, on the same board and the same copper:
        # `--strict-power` (`PCBC_STRICT_POWER=1`) turns every one of those moves into the fab
        # gate's error. Re-run of the fab stage alone, on the board the build already routed.
        import os

        from pcbc.fab import fab_job

        was = os.environ.get("PCBC_STRICT_POWER")
        os.environ["PCBC_STRICT_POWER"] = "1"
        try:
            strict = fab_job(job, routed_pcb, out_dir=tmp_path / "strict", design=load_board(board))
        finally:
            os.environ.pop("PCBC_STRICT_POWER", None) if was is None else os.environ.update({"PCBC_STRICT_POWER": was})
        if fab_step["power"]:
            assert strict["error"] == "power: " + "; ".join(fab_step["power"]), strict["error"]
        else:
            assert strict["error"] is None, strict["error"]
        # The ledger is written whenever a Path declares a current (docs/physics-subjects.md O2 (b): the vehicle declares none).
        assert ("## Power, end to end" in (tmp_path / "strict" / "FAB_NOTES.md").read_text()) == bool(BOTTLENECK[name]), "the ledger is the Paths' rows"
        # Verbatim, because every clause of it was wrong once. The **coordinate** and not the pad
        # pair: `C_IN1.1->R_EN.1` is an alphabetical tie member — `R_EN` is a 100 k enable pull-up
        # drawing 0.12 mA — while the 2 A path is `J_IN.1->U1.3`, so "move those two parts closer"
        # named two parts not on the rail. **No pour clause**: buck is two layers, where
        # `route.krt_plan` reads `planes=` not at all, so that edit would have poured no copper and
        # marked `VIN` zoned, silencing this very line. And an **edit to the NetReq that exists**:
        # a second `NetReq("VIN", ...)` is refused twice over before the board is drawn.
        #
        # Re-recorded 2026-09-21 for slice 1. Two numbers in the sentence move and neither is the
        # verdict: the narrowest **position** 13.75,9.075 -> **13.8,9.175**, because the relaxer
        # rewrote the leftover run that neck is on and the narrowest point of the new run is a
        # different point of the same track; and the under-width length 19.394 -> **19.12 mm**, the
        # same run being shorter. The width (0.3905), the current (1.21 A), the class (0.781) and
        # the path (`C_IN1.1->R_EN.1`) are byte-identical, which is the point — the relaxer changes
        # no width and re-orders no net, so the rail is as short of its declaration as it was.
        # Natively the rail is short by its **vias**, not its width: every VIN track is at its 0.781 mm
        # class, and the router's layer changes are single 0.4 mm-drill barrels (0.871 A each) where 2 A
        # needs three (`vias_per_change`); the stitch carrier found no site for a rung (`STITCH_REFUSED`).
        # Re-recorded 2026-09-30 (docs/net-path-physics.md PR 9): VIN's layer changes are 3-via flow-through
        # groups now, so the rail carries 1.999 A of its 2 A on the curve and no power move is printed.
        # Re-recorded 2026-10-01 (refutation round 1, defect 1): the one line is GND's pour vias, not rated.
        # Re-recorded 2026-10-02 (docs/physics-subjects.md O2 (b)): the vehicle declares no current, so nothing is printed.
        assert fab_step["power"] == [], fab_step["power"]
    # `docs/stitch-plan.md` S6 and section 6 row 4: the array measured where it was placed, and the
    # two things the gate is allowed to fail on. `via_in_pad` **grows** by exactly the array — that is
    # the point of the technique — and `via_in_pad_blockers` does not grow at all, which is the half
    # that keeps `Thermal()` from ever naming a passive. `fab.via_in_pad_blockers` has a zero diff in
    # this slice and this is what holds it.
    thermal = route["thermal"]
    got = {
        r["pad"]: (r["want"], r["got"], r["in_pad"], r["in_plane"], r["pitch_mm"], r["theta_c_per_w"], r["rise_c"], r["verdict"])
        for r in thermal["arrays"]
    }
    assert got == THERMAL[name], (name, thermal["arrays"])
    assert thermal["fails"] == [], (name, thermal["fails"])
    assert thermal["blockers"] == 0, (name, "a via inside a passive's pad fails the fab gate at any via fill")
    # And every via in any pad, counted (round 3b): a router or tap via on an IC pin is not a blocker but is a
    # filled-and-capped via the order pays for.
    assert thermal["via_in_pad"] == VIA_IN_PAD[name], (name, thermal, VIA_IN_PAD[name], "VIA_IN_PAD: every via touching a pad, exact")
    assert thermal["via_in_pad_ours"] == thermal["via_in_pad_inside"] == sum(v[1] for v in THERMAL[name].values()), (
        name, thermal, "pcbc's own via-in-pad detector must find every via pcbc deliberately put in a pad, wholly inside it"
    )
    if THERMAL[name]:
        notes = (tmp_path / "layout" / name / "fab" / "FAB_NOTES.md").read_text()
        assert "## Thermal vias (via-in-pad, deliberate)" in notes, name
        assert "Epoxy Filled & Capped (IPC-4761 Type VII)" in notes, (
            name, "the array is unassemblable tented, and only the person ordering can make the fill true"
        )
        assert "The passive rule is unchanged and unrelaxed" in notes, name
    else:
        # And a board with no `Thermal()` orders no paid via fill (the third refutation round, A5d: with
        # the empty-list guard mutated away every board printed the Type VII order, and nothing failed).
        notes = (tmp_path / "layout" / name / "fab" / "FAB_NOTES.md").read_text()
        assert "## Thermal vias" not in notes and "IPC-4761 Type VII)** for these barrels" not in notes, (name, "a board with no thermal land orders no filled vias")
    # Same-net copper laid over itself (`route_native.merge_overlaps`): none is handed on.
    assert route["route_stats"]["overlap_mm"] == 0.0, (name, route["route_stats"]["overlaps_merged"])
    # `docs/router-plan.md` R-E1 and `docs/stitch-plan.md` section 8 item 1, S8: the plane lattice.
    # **Every board here writes none, and for a structural reason rather than a tuned bound** — not one
    # of the five pours a single net on two facing layers, which is section 2(l)'s measurement re-taken
    # after S8 made the router read `planes=` on both stackups (four boards `(('GND','B.Cu'),)`, node
    # `(('GND','In1.Cu'),('3V3','In2.Cu'))`, two pours of two *different* nets). The gate runs on every
    # board anyway, because the sentence it prints is what says so. `tests/test_planes.py` owns the
    # board that does get a lattice.
    assert route["planes_stitched"]["lattices"] == [], (name, route["planes_stitched"])
    assert route["planes_stitched"]["fails"] == [], (name, route["planes_stitched"]["fails"])
    assert route["planes_stitched"]["lines"] == ["planes: pcbc wrote no plane-stitch copper on this board"], name
    assert "plane" not in route["copper_bar"]["totals"]["vias_pattern"], (name, "no facing pair, no lattice")
    owns = {r: (v["segments"], v["vias"]) for r, v in route["copper_bar"]["totals"]["by_reason"].items() if r != "leftover"}
    assert owns == OWNS[name], (name, owns, route["copper_bar"]["lines"])
    # Per net, so a net recorded as spined that writes no copper fails here rather than in a table
    # (findings 5, 8, 15, 17). Both halves come off the build, not off a hand-copied row.
    spine_nets = {n: (v["segments"], v["mm"]) for n, v in (route["pattern_nets"].get("spine") or {}).items()}
    assert spine_nets == SPINE_NETS[name], (name, spine_nets, "D.4's census, one key deeper")
    links = {n: tuple(v) for n, v in (route["pattern_links"].get("spine") or {}).items()}
    assert links == {n: tuple(v) for n, v in SPINE_LINKS[name].items()}, (name, links, "links made, counted off the copper")
    assert all(n in spine_nets or made == 0 for n, (made, _need, _cov) in SPINE_LINKS[name].items()), (name, "a spine with no copper joins nothing")
    # The leftover's own half of the trade (finding 10).
    bar_nets = route["copper_bar"]["nets"]
    left = {n: (bar_nets[n]["pattern_mm"], bar_nets[n]["leftover_mm"]) for n in LEFTOVER[name]}
    assert left == LEFTOVER[name], (name, left, "LEFTOVER: what the spine wrote, and what KRT still had to")
    # The one clearance question nobody asks (finding 16), as a ceiling.
    slots = [(s["net"], s["layer"], s["a"], s["b"], s["gap"]) for s in route["same_net_slots"]]
    assert slots == SAME_NET[name], (name, route["same_net_slots"], SAME_NET[name], "SAME_NET: exact, by the two pieces")
    from pcbc.layout_job import roles_doc

    final = (tmp_path / "layout" / name / "routed" / "layout.kicad_pcb").read_text()
    doc = roles_doc(final)
    assert bool(doc.items) == bool(owns), (name, len(doc.items), owns)
    assert all(i["uuid"] in final for i in doc.items), "D.4: a piece is traceable from its role group into the board it is in"
    # The second review's M1 and M3: nothing writes or reads a sidecar (fab's gate reads the board's
    # own `pcbc:` groups); the fab board keeps every Python uuid, so its role groups do not dangle and
    # it decompiles back to the very bytes of `layout.gen.py`.
    from pcbc.gen import assign_ids, decompile, gen_source

    assert not list((tmp_path / "layout" / name / "routed").glob("copper*.json"))
    fab_text = (tmp_path / "layout" / name / "fab" / "layout.kicad_pcb").read_text()
    assert fab_text.count("\n\t(group") == final.count("\n\t(group")
    back = decompile(fab_text)
    assign_ids(back.copper, set(), back.graphics)
    from pcbc.compile import compile_design as _compile
    from pcbc.gen import outline_header
    from pcbc.language import load_board as _load

    job = _compile(_load(board))  # the header's outline line is the board's (docs/board-outline.md B.4)
    head = outline_header(job.outline_source, job.outline_line)
    assert gen_source(back.poses, back.copper, board=name, graphics=back.graphics, outline=head) == (tmp_path / "layout" / name / "routed" / "layout.gen.py").read_text()
    place = next(s for s in result["steps"] if s.get("stage") == "place")
    # F.1's `usb_hs` budget line, the same carve-out `test_pcb_place._relations` makes and for the
    # same reason: `PRESETS` gives a fast kind no `airwire_mm`, so a board declaring `usb_hs` with
    # neither `max_mm=` nor `length_mm=` gets a move carrying its measured span. c3_usb and node are
    # both such boards. Asserting those two lines are the **only** report keeps a third move failing
    # here rather than hiding behind a relaxed assertion.
    fast = sorted(m.split(":")[0] for m in place["layout"] if "no budget checks it" in m)
    assert fast == (["USB_DN", "USB_DP"] if name in ("c3_usb", "node") else []), (name, place["layout"])
    assert [m for m in place["layout"] if "no budget checks it" not in m] == [], place["layout"]
    fab = tmp_path / "layout" / name / "fab"
    assert (fab / "bom.csv").exists() and (fab / "cpl.csv").exists()
    assert any((fab / "gerbers").glob("*")), "no gerbers"
    assert "filled_polygon" in routed, "the gate judged unfilled pours"
    # D.5, asked of the arbiter's own answer after the gate refilled: every plane is still ONE island,
    # still filled, still the area it was, and every tap via lands inside its own net's plane.
    from pcbc.route_emit import via_piece
    from pcbc.route_verify import plane_area, plane_checks, plane_islands

    # The via's real size, off the sidecar. It used to be handed 0.0 here — the key carries no
    # diameter — which is why `plane_checks` could only ever test the centre (finding 12).
    vias = [via_piece(i["net"], i["reason"], tuple(i["key"][1]), float(i["w"]), float(i["drill"]), owner=i["owner"]) for i in doc.items if i["key"][0] == "via"]
    assert plane_checks(routed, vias) == [], (name, "D.5: a tap via outside its own plane welds nothing")
    assert plane_islands(routed) == {k: 1 for k in PLANES[name]}, (name, plane_islands(routed), "D.5: one island per plane, and a plane that lost its fill is a missing key")
    area = plane_area(routed)
    assert set(area) == set(PLANES[name]) and all(abs(area[k] - PLANES[name][k]) <= 0.05 for k in PLANES[name]), (name, area, PLANES[name], "D.5: a fragment the fill deleted moves the area, never the island count (finding 9)")
    # And the same two questions asked inside `pcbc build`, so they run on a user's board and not
    # only here (finding 11).
    assert route["planes"]["fails"] == [] and route["planes"]["islands"] == {f"{n} {L}": 1 for n, L in PLANES[name]}, (name, route["planes"])
    # R-X4's **V** half, same wiring: every declared `Path()` on this board read off the emitted copper
    # (`route_verify.chain_order` via `build._chain_gate`); the verdicts are pinned in
    # `test_route_verify_chains.py`. Neither complete board declares one.
    declared = {ch.net for ch in load_board(board).paths}
    assert set(route["chains"]["checked"]) == declared, (name, route["chains"], declared)
    assert route["chains"]["fails"] == [], (name, route["chains"]["fails"], "R-X4: a declared order pcbc routes must be in the copper")
    # `docs/stitch-plan.md` S1's two counts, asked inside `pcbc build` and not only in the suite —
    # finding 11's lesson applied *before* the feature that needs them exists. The **numbers** are
    # pinned against the checked-in routed boards in `test_route_verify_stitch.py` (a coordinate is a
    # property of the copper KRT chose on the run that wrote the file); what is asserted here is that
    # they ran and that every verdict is one the classifier admits.
    #
    # The return count is report-only **by construction**: it has no `fails` key at all, so there is
    # no path by which it stops a build, which is why that slice could ship it on all five boards at
    # once. The barrel gate grew one in S4 and it is the narrowest fatal thing in the feature — a rung
    # pcbc wrote that is not joined to the anchor it is supposed to be parallel to, which is copper
    # doing the opposite of what `ampacity._via_clusters` will report about it. A rail that is still
    # short stays a printed move (`RUNGS`, `STITCH_REFUSED`).
    #
    # S5 added the **C** to the gate (`rules`): the same classification made from `board.py` with no
    # PCB file, which is the half that can reach an author before the router runs. `mispredicted` is
    # the claim that the two agree, and it must be empty — a rule that says `lost` from the stackup
    # and a finished board that says otherwise means one of the two is reading the wrong pours.
    assert set(route["returns"]) == {"watched", "vias", "verdicts", "rules", "mispredicted", "lines"} and "fails" not in route["returns"], (name, route["returns"])
    assert set(route["parallel"]) == {"rungs", "groups", "short", "fails", "lines"}, (name, route["parallel"])
    assert set(route["returns"]["verdicts"]) <= {"served", "far", "none", "net_change", "lost"}, (name, route["returns"]["verdicts"])
    assert len(route["returns"]["vias"]) == sum(route["returns"]["verdicts"].values()), (name, route["returns"])
    assert {r["verdict"] for r in route["returns"]["rules"]} <= {"lost", "net_change", "kept", "pinned"}, (name, route["returns"]["rules"])
    assert [r["net"] for r in route["returns"]["rules"]] == route["returns"]["watched"], (name, "one rule per watched net, in net order")
    assert route["returns"]["mispredicted"] == [], (name, route["returns"]["mispredicted"], "the C predicts the V: a verdict computed from board.py alone is the verdict the finished board carries")
    from pcbc.fab import board_pads, mask_flashes, passive_refs, via_in_pad, via_in_pad_blockers
    from boardtext import append_items, via as via_text

    design = load_board(board)
    assert via_in_pad_blockers(via_in_pad(routed), design) == [], (name, via_in_pad(routed), "a via inside a passive's pad wicks the joint; the fab stage refuses the board")
    assert len(via_in_pad(routed)) == VIA_IN_PAD[name], (name, via_in_pad(routed), "VIA_IN_PAD: the board's own count is the build record's")
    # Measured rather than assumed (finding 1): drop a via dead-centre in every passive pad and the
    # guard must name every one. The regex this used to rest on needed a digit straight after the
    # letter, so it saw `C1` and `R1` and not `C_VBUS`, `R_FB_BOT` or `R_CC1` — which is every passive
    # on buck, c3_usb and node, and the assertion above could not tell "no via in a passive's pad"
    # from "no ref this regex recognises".
    mine = [g for g in board_pads(routed) if g.ref in passive_refs(design)]
    probe = append_items(routed, [via_text(g.at[0], g.at[1], 0.35, 0.2, g.net, f"probe{i:04d}") for i, g in enumerate(mine)])
    assert len(mine) == PASSIVE_PADS[name], (name, len(mine), "PASSIVE_PADS: every SMD pad of every part whose declared prefix is a passive's")
    assert len(via_in_pad_blockers(via_in_pad(probe), design)) == len(mine), (name, "the fab's hard stop must fire on every one of them")
    # Finding 3: the tenting is pcbc's own fact now (`Stackup.via_tenting`, written by `seed`), and
    # the mask Gerber is where it is read back — a tap's ring sits at exactly `clearance_min` from
    # the pad it welds, so an open barrel and the pad share one mask opening.
    assert "(tenting\n\t\t\t(front yes)\n\t\t\t(back yes)" in routed, (name, "the board must declare its own via tenting, not inherit KiCad's default")
    flashes = {(round(x, 3), round(y, 3)) for g in ("F_Mask.gts", "B_Mask.gbs") for x, y in mask_flashes((fab / "gerbers" / f"layout-{g}").read_text())}
    tapped = {(round(i["key"][1][0], 3), round(i["key"][1][1], 3)) for i in doc.items if i["key"][0] == "via"}
    assert not (tapped & flashes), (name, sorted(tapped & flashes), "a pattern via with a mask aperture is an untented barrel beside a pad's own opening")
    # The soft rules (E, H.3) beside the bar: warnings KiCad raised from pcbc's own soft rules, pinned per example.
    gate = check_copper(design, routed_pcb, refill=False)
    assert gate["canary"], "the canary rule must fire on every board with copper"
    # KiCad's warnings item by item, as `pcbc tool commit` compares them (round 3b): the same per-type count with a
    # different item (a corner gone here and drawn there, a footprint moved) fails, as a new item does.
    canary = [it for it in gate["items"] if "rule 'pcbc_canary'" in it["text"]]
    assert [it["text"].split(" [")[0] for it in canary] == [CANARY[name]], (name, [it["text"] for it in canary], "CANARY: one item, its measure")
    got_warn = sorted(it["identity"] for it in gate["items"] if it["severity"] == "warning" and it not in canary)
    assert got_warn == WARNINGS[name], (name, sorted(set(got_warn) ^ set(WARNINGS[name])), "WARNINGS: KiCad's DRC warnings by identity")
    assert not [it for it in gate["items"] if it["severity"] not in ("warning",)], (name, [it["text"] for it in gate["items"] if it["severity"] != "warning"])
    assert gate["by_type"] == route["drc_by_type"], (name, gate["by_type"], route["drc_by_type"], "the board re-judged is the board the build judged")
    assert gate["soft"] == SOFT[name], (name, gate["soft"], gate["rules"])
    # Whose necked copper each `track_width` warning is (finding 14). A `track_width` hit names the
    # segment by its position and its length; a tap stub is one of ours when both match a tap segment
    # in its role group. The count is pinned, so a pattern that necks more of its own copper below the
    # class it declared fails here instead of hiding inside a total.
    import math as _m

    tap_mm = {id(i): round(_m.dist(i["key"][2], i["key"][3]), 3) for i in doc.items if i["key"][0] == "seg"}
    stubs = {(round(i["key"][2][0], 3), round(i["key"][2][1], 3), tap_mm[id(i)]) for i in doc.items if i["key"][0] == "seg" and i["reason"] == "tap"}
    stubs |= {(round(i["key"][3][0], 3), round(i["key"][3][1], 3), tap_mm[id(i)]) for i in doc.items if i["key"][0] == "seg" and i["reason"] == "tap"}
    necked = [h for h in gate["width_hits"] if (round(h["at"][0], 3), round(h["at"][1], 3), round(h["mm"], 3)) in stubs]
    assert len(necked) == TAP_NECKED[name], (name, necked, TAP_NECKED[name], "TAP_NECKED: `tap._width` necks to the pad's across dimension and the width rule has no exemption")
    # And pcbc says so itself, once per necked stub, rather than leaving it to a DRC warning nobody
    # attributed (finding 7).
    assert sum(1 for n in route["notes"] if n.startswith("style: tap ") and "necks to" in n) == TAP_NECKED[name], (name, [n for n in route["notes"] if "necks to" in n])


@pytest.mark.kicad
@pytest.mark.parametrize("name", UNFINISHED)
def test_an_unfinished_example_is_a_move_and_never_a_package(tmp_path: Path, name: str):
    """N0's row for the boards the native router does not finish (docs/native-plan.md §5): the error
    starts `unrouted:`, one move per failed link naming what is in the way by its `board.py` line and
    a problem file for each, KiCad's open nets are exactly the router's, **0 DRC errors** on the
    emitted board, no traceback, no `fab/` and no route stamp. Measured 2026-09-25: `VBUS` on both,
    at the USB-C connector J1; since 2026-10-18 (the tee) `UNFINISHED_NET`."""
    import json

    src = EXAMPLES / name
    board = tmp_path / f"{name}.py"
    copy_board_file(board, src / f"{name}.py")
    shutil.copytree(src / "components", tmp_path / "components", dirs_exist_ok=True)
    result = build_job(board, upto="fab", force=True)
    err = str(result.get("error"))
    open_net, gate = UNFINISHED_NET[name]
    if open_net is None:
        assert err.startswith(gate) and "Traceback" not in err and not result.get("unrouted") and not result.get("ok"), err
    else:
        assert err.startswith(f"unrouted: {open_net}") and "Traceback" not in err, err
        assert result["unrouted"] == [open_net] and not result.get("ok"), result.get("unrouted")
    route = next(s for s in result["steps"] if s["stage"] == "route")
    assert set(route["unconnected_nets"]) == set(result.get("unrouted") or ()), (route["unconnected_nets"], result.get("unrouted"))
    assert not [k for k in route["drc_by_type"] if k.startswith("error:")], route["drc_by_type"]
    assert not [k for k in route["drc_by_type"] if k.endswith(("track_dangling", "via_dangling"))], route["drc_by_type"]
    layout = tmp_path / "layout" / name
    assert not (layout / "fab").exists() and not (layout / "inputs.json").exists()
    assert result["plan"][-1] == "fab" and [s["stage"] for s in result["steps"]][-1] == "route", "fab never ran"
    # An unfinished net keeps the links that routed (2026-10-16), and one closing line says how many are open
    # and that the rest are on the board (the refuters' D1: 13 `Seg`s of VBUS once stood in c3_usb's
    # layout.gen.py with no line saying so). A path link's failure says "did not route at <width>"
    # (docs/physics-subjects.md PR 3: VBUS is a Path now).
    moves = result.get("moves") or []
    links = [m for m in moves if "cannot reach" in m or " did not route at " in m]
    tail = [m for m in moves if m not in links]
    if open_net is not None:
        assert len(tail) == 1 and tail[0].startswith(f"{open_net}: unfinished: {len(links)} link") and "that routed are in layout.gen.py" in tail[0], tail
    else:
        assert moves == [], moves
    assert route["open_links"]["kicad"] == UNFINISHED_OPEN[name], route["open_links"]
    # One move per missing link (the refuters counted three moves for node's two).
    assert len(links) == sum(t - d for d, t in route["links"].values()), (len(links), route["links"])
    for move in links:
        way = next(ln for ln in move.splitlines() if ln.strip().startswith("In the way:"))
        # Each blocker named by the line that put it there: a board.py or layout.core.py line number,
        # never "has no Place()" for a part that has one (the refuters: "J1 pad at 32.9,38.7" was
        # read as ref "J1 pad at 32").
        for blocker in way.split(":", 1)[1].split(";"):
            # ... or the net's own path copper the router laid earlier (the junction rule holds it: no line wrote it),
            # or no copper at all: the board as written routes the link on a finer lattice (`route_native.lift_blockers`).
            assert re.search(r"(board|layout\.core)\.py:\d+|a net with no NetReq line|laid earlier|a path's copper meets the rest of its net|board edge \[no net\]|^ no copper: the board as written has an? ", blocker), (blocker, move)
        assert "has no Place()" not in way, way
        f = move.split("Problem file: ")[1].split("/")[-1].strip()
        doc = json.loads((layout / "routed" / "unrouted" / f).read_text())
        assert doc["net"] == open_net and doc["scene_near"], doc
    # The gates still run on the emitted board when it stops before fab (docs/native-plan.md, item 10),
    # so what they say is pinned here too (the second refutation round, major 4). The planes: every
    # plane one island at its recorded area, from the gate inside `pcbc build` and from the board.
    from pcbc.route_verify import plane_area, plane_islands

    routed = (layout / "routed" / "layout.kicad_pcb").read_text()
    want = UNFINISHED_PLANES[name]
    assert route["planes"]["fails"] == [], route["planes"]["fails"]
    assert route["planes"]["islands"] == {k: v[0] for k, v in want.items()}, route["planes"]["islands"]
    assert all(abs(route["planes"]["area_mm2"][k] - v[1]) <= 0.05 for k, v in want.items()) and set(route["planes"]["area_mm2"]) == set(want), route["planes"]["area_mm2"]
    assert {f"{n} {L}": k for (n, L), k in plane_islands(routed).items()} == {k: v[0] for k, v in want.items()}
    assert {f"{n} {L}": round(a, 2) for (n, L), a in plane_area(routed).items()}.keys() == want.keys()
    # The thermal array's verdicts, and the two numbers the gate may fail on.
    thermal = route["thermal"]
    got = {r["pad"]: (r["want"], r["got"], r["in_pad"], r["in_plane"], r["pitch_mm"], r["theta_c_per_w"], r["rise_c"], r["verdict"]) for r in thermal["arrays"]}
    assert got == UNFINISHED_THERMAL[name], (name, thermal["arrays"])
    assert thermal["fails"] == [] and thermal["blockers"] == 0, thermal
    assert thermal["via_in_pad_ours"] == thermal["via_in_pad_inside"] == sum(v[1] for v in UNFINISHED_THERMAL[name].values()), thermal
    # What the dangling sweep removed (major 7; ds2's five are in test_patterns). Since 2026-10-16 an unfinished net's
    # copper is kept, so the sweep, not the drop of the whole net, is what takes an escape that joins nothing.
    swept = sorted((r["kind"], r["net"], r["reason"], r["owner"]) for r in route["route_stats"]["dangling_removed"])
    assert swept == UNFINISHED_SWEPT[name], route["route_stats"]["dangling_removed"]
    # Same-net copper laid over itself: what `route_native.merge_overlaps` resolved, and 0 mm left (the
    # third refutation round measured c3_usb 4.622 mm over 2 pairs — USB_DP along itself, USB_DN folded
    # back — and node 0.974 mm, GND's two overlapping taps and a USB_DP fold; `fix3/acc/table.md`).
    assert route["route_stats"]["overlap_mm"] == 0.0, route["route_stats"]["overlaps_merged"]
    done = sorted((r["net"], "folded" if "folded" in r else "dropped" if "dropped" in r else "trimmed") for r in route["route_stats"]["overlaps_merged"])
    assert done == OVERLAPS[name], route["route_stats"]["overlaps_merged"]
    # The router's open links against KiCad's, net by net: the open net's, one per open-link error, and nothing else
    # anywhere. Six VBUS links on both boards until 2026-10-16, when the unfinished net began to keep the links that routed.
    want_open = UNFINISHED_OPEN[name]
    assert route["open_links"] == {"router": want_open, "kicad": want_open} and len(links) == sum(want_open.values()), (route["open_links"], len(links))
    if name == "node":
        # And the gate can fail on an inner plane: a 3V3 track laid across In1.Cu, edge to edge, and
        # KiCad's refill cuts the GND plane in two. `_plane_gate` must say so; a plane reader blind to
        # the inner layers would find nothing here.
        from boardtext import append_items, segment
        from pcbc.build import _plane_gate
        from pcbc.netcheck import kicad_drc

        w_mm, h_mm = compile_design(load_board(board)).board_size_mm
        cut = layout / "routed" / "cut.kicad_pcb"
        cut.write_text(append_items(routed, [segment(0.0, h_mm / 2.0 + 0.3, w_mm, h_mm / 2.0 + 0.3, 1.0, "In1.Cu", "3V3", "cut-1", locked=False)]))
        for ext in (".kicad_pro", ".kicad_dru"):
            shutil.copy((layout / "routed" / "layout").with_suffix(ext), cut.with_suffix(ext))
        kicad_drc(cut, refill=True)  # refills and saves
        gate = _plane_gate(cut.read_text(), None)
        assert gate["islands"]["GND In1.Cu"] >= 2 and any(f.startswith("the GND plane on In1.Cu is ") for f in gate["fails"]), gate


# ---------------------------------------------------------------------------------------------
# The migrated example (docs/net-path-physics.md §5, PR 10). `examples/buck` carries its sense/load
# split on Paths now; the rest of this file measures the pipeline on the board as it shipped
# (`conftest.vehicle_examples`). What the migrated board's emitted copper actually carries is held
# here, against what §5 says it should.
# ---------------------------------------------------------------------------------------------


@pytest.mark.kicad
def test_migrated_buck_carries_its_paths_and_names_the_switch_pinch():
    """Measured 2026-09-30. §5 says: the trunk `L1.2 -> C_OUT1.1 -> J_OUT.1` at 0.781 mm on F.Cu (1.09 on
    B.Cu) with a 3-via group at any change; the feedback tap at 0.2 mm on F.Cu, no vias, leaving the rail
    inside C_OUT1.1; SW's `U1.SW -> L1.1` at 0.781 mm on F.Cu.

    Re-measured 2026-10-02 after docs/physics-subjects.md PR 3 (the net carries no current; VIN's 1.36 A is its Path's,
    and junction rule 2 holds VIN's copper apart, O5): SW now routes (on F.Cu at 0.781 mm), an off-path branch is the
    0.16 mm class floor, and VIN is the net left open, with the error that says so (§10.1's prediction). Since
    2026-10-16 an unfinished net keeps the links that routed: VIN's J_IN.1 -> C_IN2.1 and its other links ship,
    and C_IN2.1 -> C_IN1.1 is the one link KiCad counts open."""
    from conftest import routed_result
    from pcbc.fab import board_roles
    from pcbc.layout_job import roles_doc
    from pcbc.route_verify import path_copper_failures, path_junctions

    # The migrated buck with the placement it was measured on: its declared outline (tests/fixtures/declared/buck, PR 4 of
    # docs/board-outline.md). The example itself derives its outline now; its routed board is the build's, reported.
    board = Path(__file__).resolve().parent / "fixtures" / "declared" / "buck" / "buck.py"
    out, result = routed_result("buck_declared", board)
    err = result.get("error") or ""
    # Re-measured 2026-10-17 (the grid rules, direction.md §5d): the open link was J_IN.1 -> C_IN2.1 on r2. Re-measured
    # 2026-10-18 (r3-grid: every origin on the 0.05 mm grid, U1 and the caps among them): J_IN.1 -> C_IN2.1 routes and
    # C_IN2.1 -> C_IN1.1 is the open link again, as on dev; still one VIN link of four, held by the junction rule.
    assert err.startswith(
        "unrouted: VIN\nVIN: C_IN2.1 (18.95,9.5) -> C_IN1.1 (17.95,11.5) (Path line 53) did not route at 0.459 mm on F.Cu, 0.541 mm on B.Cu + 0.2 mm clearance: "
        "no layer change has room for its 2-via group (flow-through, 1.3 mm pitch, 1.3 mm landing at 0.541 mm on both layers) and no single-layer route was found."
    ), err
    # Postfix B6: U1.3 is U1.VIN, the last station of the same Path, not off-path copper.
    assert "U1.3 [VIN, station U1.VIN of Path line 53, not an end of this link]" in err and "U1.3 [VIN, off-path copper]" not in err, err
    # Round 5 (`route_native.lift_blockers`): nothing is in the way. Searched again on the board as written, a 0.1 mm
    # lattice finds an 11.17 mm F.Cu route for the link that the router's 0.254 mm lattice does not, and KiCad's DRC
    # accepts it added to the emitted board (0 unconnected, no error: verify/r5-router/dbuck/drc). What held the
    # router's lattice is still said, as a fact about that lattice.
    assert "In the way: no copper: the board as written has an 11.17 mm route on F.Cu for this link at these numbers, found on a 0.1 mm lattice, which the router's 0.254 mm lattice does not find." in err, err
    # Postfix B7: R-X4 is not reported for the unfinished VIN: it would blame VIN's order, and the unrouted line
    # names the link that failed, C_IN2.1 -> C_IN1.1.
    assert "not fed in its order" not in err, err
    text = out.read_text()
    design = load_board(board)
    cs = compile_design(design).constraints
    route = next(st for st in result["steps"] if st["stage"] == "route")
    assert route["junctions"] == [] and path_junctions(text, design, cs) == [], "both junction rules hold on the emitted copper"
    roles = roles_doc(text)
    by_owner: dict[str, list] = {}
    for i in roles.items:
        by_owner.setdefault(str(i["owner"]), []).append(i)
    tap = by_owner["C_OUT1.1~R_FB_TOP.1"]
    assert {(i["key"][0], i["w"]) for i in tap} == {("seg", 0.2)} and {i["key"][1] for i in tap} == {"F.Cu"}, tap
    c_out1 = next(p for p in __import__("pcbc.ampacity", fromlist=["board_pad_geoms"]).board_pad_geoms(text) if p.id == "C_OUT1.1")
    ends = [tuple(i["key"][k]) for i in tap for k in (2, 3)]
    assert any(abs(e[0] - c_out1.at[0]) < 1e-3 and abs(e[1] - c_out1.at[1]) < 1e-3 for e in ends), "the tap leaves the rail inside C_OUT1.1"
    for key in ("L1.2~C_OUT1.1", "C_OUT1.1~J_OUT.1", "U1.2~L1.1"):
        for i in by_owner[key]:
            assert i["key"][0] == "seg" and i["w"] == {"F.Cu": 0.781, "B.Cu": 1.09}[i["key"][1]], (key, i)
    assert {i["w"] for i in by_owner["5V"] if i["key"][0] == "seg"} == {0.16}, "C_OUT2.1's off-path branch at the class floor (PR 3)"
    assert path_copper_failures(compile_design(design), board_roles(text)) == [], "every path's width, vias, layers and groups hold"
    assert any(i["net"] == "VIN" for i in roles.items), "VIN is unfinished and keeps the links that routed"
    assert route["open_links"]["kicad"] == {"VIN": 1} == route["open_links"]["router"], route["open_links"]

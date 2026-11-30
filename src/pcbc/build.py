"""check → sch → place → route → fab, native: no board file is an intermediate. No Zener."""

from __future__ import annotations

import time
from pathlib import Path

from .circuit import check_design
from .compile import CompiledJob, compile_design
from .fab import fab_job
from .language import load_board
from .netcheck import KicadMissing, check_copper, check_erc, check_schematic, kicad_drc
from .project import layout_dir
from .trace import drift as trace_drift
from .trace import sha as _trace_sha
from .trace import tracing

STAGES = ("check", "sch", "place", "route", "fab")


def _plane_gate(routed_text: str, doc, design=None) -> dict:
    """D.5, run in the product: every tap via inside its own plane, joined by its stub to the pad it
    was placed for, and every plane still one island.

    The islands are reported as `{(net, layer): count}` with their filled **area**, because the count
    alone cannot see a fragment the fill deleted (`route_verify.plane_area`, finding 9). The area is
    a number to read and to pin, never a pass/fail here: what a plane is *worth* is the board's, and
    only a recorded baseline (`test_examples_fab.py::PLANES`) can say whether a given mm2 is right.

    The stub: a tap is a via and the track from its pad to it, and `pcbc:tap:<owner>` names the
    pad. A via 12 mm from that pad, inside the plane, passed the ring check while welding a pad it
    was never placed for (the second review's m6); with `design` given, the via must be joined to
    its owner pad by tracks and vias alone (`layout_check.copper_graph` without the pours).
    """
    from .route_emit import via_piece
    from .route_verify import plane_area, plane_checks, plane_islands

    pieces = []
    for i in (doc.items if doc is not None else []):
        if i.get("key", [""])[0] != "via":
            continue
        pieces.append(via_piece(i["net"], i["reason"], tuple(i["key"][1]), float(i.get("w") or 0.0), float(i.get("drill") or 0.0), owner=i.get("owner", "")))
    islands = plane_islands(routed_text)
    fails = plane_checks(routed_text, pieces)
    fails += [f"the {net} plane on {layer} is {n} islands, so a fragment has been cut off it (D.5)" for (net, layer), n in sorted(islands.items()) if n > 1]
    if design is not None:
        fails += tap_stubs(routed_text, doc, design)
    return {
        "islands": {f"{net} {layer}": n for (net, layer), n in sorted(islands.items())},
        "area_mm2": {f"{net} {layer}": a for (net, layer), a in sorted(plane_area(routed_text).items())},
        "fails": fails,
    }


def tap_stubs(routed_text: str, doc, design) -> list[str]:
    """Every `pcbc:tap:<REF.PAD>` via joined to that pad by tracks and vias (no pour): the stub the
    tap pattern wrote. One sentence per via that is not."""
    from .gen import decompile
    from .layout_check import copper_graph
    from .layout_job import board_pads

    taps = [i for i in (doc.items if doc is not None else []) if i.get("reason") == "tap" and i.get("key", [""])[0] == "via" and i.get("owner")]
    if not taps:
        return []
    board = decompile(routed_text)
    pads, layers = board_pads(design, routed_text)
    nodes, find = copper_graph(board.copper, pads, layers, pours=False)
    by_uuid = {n[3].uuid: k for k, n in enumerate(nodes) if hasattr(n[3], "uuid") and getattr(n[3], "uuid", None)}
    # A pad number names every primitive of the pad: KiCad lets a footprint repeat a number (node's
    # U1.49 is nine copper rectangles), and the tap is joined to the pad when it reaches any of them.
    by_pad: dict[str, list[int]] = {}
    for k, n in enumerate(nodes):
        if hasattr(n[3], "ref") and hasattr(n[3], "num"):
            by_pad.setdefault(f"{n[3].ref}.{n[3].num}", []).append(k)
    out = []
    for i in taps:
        v, pad = by_uuid.get(i.get("uuid")), by_pad.get(str(i["owner"]))
        if v is None or not pad:
            out.append(f"tap {i['net']}: the via for {i['owner']} at ({i['key'][1][0]:g},{i['key'][1][1]:g}) or that pad is not on the board")
            continue
        if find(v) not in {find(k) for k in pad}:
            out.append(f"tap {i['net']}: the via at ({i['key'][1][0]:g},{i['key'][1][1]:g}) is not joined to {i['owner']} by any track: it is not that pad's tap (D.5)")
    return out


def _chain_gate(routed_text: str, design) -> dict:
    """R-X4's verify half, run in the product: every declared `Path()`'s order, read off the copper.

    The gate the chain pattern's hard refusal was standing in for. Until this function the pattern
    refused a link it could not write and **nothing** read the finished board to ask whether the
    order the author declared had survived in it: `docs/router-plan.md` line 202 tags R-X4 "**P**
    (chain), **V**" and only the P existed (`docs/r2-measurements.md`, S6). Wired the way `_plane_gate`
    is — one parse of a file already on disk, in the route step, with a move for its error.

    **Fatal for every declared chain.** Until the native router a chain on a pair net was the old
    router's copper and only reported (c3_usb's and node's `USB_DN` shipped with `U3.3`/`U3.4` hanging
    off the feed, measured 2026-09-20). The native router links a declared chain station to station
    before any other link of the net (`route_native.net_links`), so every chain is pcbc's copper and
    a violated order is pcbc's fault: it fails the build.
    """
    from .compile import compile_design
    from .route_verify import chain_order

    job = compile_design(design)
    rows = chain_order(routed_text, design, job.constraints) if job.constraints is not None else ()
    bad = [r for r in rows if r.verdict in ("spur", "open")]
    return {
        "checked": {r.net: r.verdict for r in rows},
        # Fatal for every declared chain: the native router links a chain station to station
        # (`route_native.net_links`), pair nets included, so every copper a chain names is pcbc's.
        "fails": [f"{r.net} path {' -> '.join(r.stations)} ({r.where}): {r.detail} (R-X4)" + (f". {r.move}" if r.move else "") for r in bad],
        "notes": [f"{r.net} path ({r.where}): {r.detail}" for r in rows if r.verdict in ("poured", "unresolved")],
    }


def _pair_gate(routed_text: str, design) -> dict:
    """Every differential pair's coupling, measured on the emitted board (`route_verify.pair_coupling`),
    **fatal when its uncoupled length exceeds `PairSpec.uncoupled_mm`** (docs/native-plan.md, critique
    #2): a pair routed as two nets passes every KiCad pair rule by ceasing to be a pair, so the build
    measures it itself. Skew is reported beside it and not gated: a pair net's extra pads (a USB-C
    connector's flip side) add length to one half that no coupling could remove."""
    from .compile import compile_design
    from .route_verify import pair_coupling

    cs = compile_design(design).constraints
    rows = pair_coupling(routed_text, cs) if cs is not None else ()
    return {
        "pairs": {f"{r.a}/{r.b}": {"len": [r.len_a, r.len_b], "coupled": [r.coupled_a, r.coupled_b], "uncoupled": r.uncoupled, "skew": r.skew} for r in rows},
        "lines": [r.line() for r in rows],
        "fails": [
            f"{r.line()}"
            for r in rows
            if not r.ok
        ],
    }


def _return_gate(routed_text: str, design) -> dict:
    """R-Z4's **V**, run in the product and **never fatal** (`docs/stitch-plan.md` §6 row 5, S1).

    Every via on a net carrying `Constraint.reference`, classified by what its layer change does to
    the return current. Wired the way `_plane_gate` and `_chain_gate` are — one parse of a file
    already on disk, in the route step — and deliberately without a `fails` key, because there is
    nothing here a build should stop on: the verdict on all eleven vias of the two boards that have
    any is settled by the **stackup**, and the edits that change it (`Board(planes=...)` on node,
    `NetReq(layers=...)` on c3_usb) are board decisions rather than routing faults. S1 owns counting
    them, so that the placer `docs/stitch-plan.md` §8 refuses to build is refused against a measured
    population and not an assumed one.

    **S5 added the other half and it is the valuable one.** `constraints.return_rules` is the same
    classification made from `board.py` **before any copper exists** — R-Z4's missing **C** — and this
    gate now carries it (`rules`) beside the vias, prints its moves, and records whether the finished
    board agreed (`mispredicted`, empty on every board measured 2026-09-21). A via that has already
    been routed is expensive news; a sentence in `pcbc check --constraints` saying this pair must not
    change layers costs nothing and arrives before the router runs.
    """
    from .compile import compile_design
    from .constraints import return_rules
    from .route_verify import referenced_nets, return_lines, return_vias

    job = compile_design(design)
    cs = job.constraints
    watched = referenced_nets(cs) if cs is not None else ()
    rows = return_vias(routed_text, cs) if cs is not None else ()
    rules = return_rules(cs) if cs is not None else ()
    verdicts: dict[str, int] = {}
    for r in rows:
        verdicts[r.verdict] = verdicts.get(r.verdict, 0) + 1
    # S5's own claim, checked here rather than argued: the **C** predicts the **V**. A rule computed
    # from `board.py` with no PCB file says `lost` or `net_change` for a net, and every via the router
    # then put on that net must carry that same verdict; a `kept` net's vias can only be a distance
    # question (`served`/`far`/`none`), and a `pinned` net should carry no via at all. Measured
    # 2026-09-21 on the checked-in routed boards, it holds on all eleven: node's seven `net_change`
    # against a `net_change` rule, c3_usb's four `lost` against a `lost` rule. Reported, never fatal —
    # the two readings can honestly differ, because the rule reads the pours the board *will* have and
    # `return_vias` reads the zones KiCad actually filled (blinky's routed board has no zone at all).
    admits = {"lost": {"lost"}, "net_change": {"net_change"}, "kept": {"served", "far", "none"}, "pinned": set()}
    by_rule = {r.net: r for r in rules}
    missed = [
        f"{r.net} via at ({r.at[0]:g},{r.at[1]:g}) is {r.verdict}, and the compiler said {by_rule[r.net].verdict} from board.py alone"
        for r in rows
        if r.net in by_rule and r.verdict not in admits[by_rule[r.net].verdict]
    ]
    return {
        "watched": list(watched),
        "vias": [r.to_dict() for r in rows],
        "verdicts": dict(sorted(verdicts.items())),
        "rules": [r.to_dict() for r in rules],
        "mispredicted": missed,
        "lines": return_lines(rows, watched) + [r.line() for r in rules],
    }


def _bridge_gate(routed_text: str, design) -> dict:
    """Technique 6's verify half, run in the product: what joins each pair of `Ground()` nets.

    Wired the way `_plane_gate` and `_chain_gate` are — one parse of a file already on disk, in the
    route step, with a move for its error — and **fatal for `multi` alone**
    (`docs/stitch-plan.md` §6 row 6). The reasoning behind that one-verdict list is worth keeping:

    - `multi` is fatal because it is the only thing here KiCad cannot see. To KiCad two declared nets
      joined by two separate 0R parts are two nets and two parts; there is no violation to report,
      and the board ships with a ground loop nobody wrote down. pcbc owns the single-point check
      precisely because it is the half `fab.copper_drc_errors` structurally cannot make.
    - `open` is **not** fatal, and not out of leniency: a tie whose pad no copper reaches is a KiCad
      unconnected item, so `netcheck.check_copper` already stops that build two lines above this one.
      A second fatal gate for it would only change which sentence the author reads.
    - `none` is not fatal because the DS2 Addon ships that way and builds green today; failing it
      here would stop a board on a defect its author has not been told about, which is H.3's
      promotion procedure and `--strict-power`'s precedent. The move is printed, exit 0.

    Nothing here writes copper, and `netcheck.py` has a zero diff in the slice that added it.
    """
    from .compile import compile_design
    from .route_verify import bridge_lines, bridge_ties

    job = compile_design(design)
    rows = bridge_ties(routed_text, design, job.constraints) if job.constraints is not None else ()
    return {
        "ties": [r.to_dict() for r in rows],
        "verdicts": {f"{r.a}|{r.b}": r.verdict for r in rows},
        "fails": [f"{r.a} and {r.b} are tied at more than one point: {r.why}" + (f". {r.move}" if r.move else "") for r in rows if r.verdict == "multi"],
        "notes": [r.line() for r in rows if r.verdict != "tied"],
        "lines": bridge_lines(rows),
    }


def _barrel_gate(routed_text: str, doc, design) -> dict:
    """Technique 1's two halves on the finished board: what the rails have, and what pcbc wrote.

    S1 shipped this as `_parallel_gate`, a census with nothing to check; S4 gives it a rung and the
    one question that can fail. Wired the way `_plane_gate` is — one parse of a file already on
    disk, in the route step, off the sidecar KiCad has already refilled and saved around.

    **Fatal for exactly one thing: a rung that is not joined to its anchor.**
    `ampacity._via_clusters` counts proximity with no connectivity test, so an unjoined twin makes
    pcbc's own measurement report twice the ampacity of a board carrying no more current — and
    nothing else on the board can see it. KiCad's unconnected-items check is pad to pad, so a via on
    a named net welded to nothing passes DRC; `netcheck.check_copper` reads pad bindings inside
    footprint blocks and never a segment or a via; `verify_copper` asks about clearance, angle and
    size. That is copper pcbc itself wrote doing the opposite of what pcbc reports, which is the
    definition of a bug this tool should stop a build on.

    **Not fatal: a rail that is still short.** `via_parallelism`'s census is a measurement of the
    board, and a rail short a barrel after this stage is short because the pattern **refused** —
    every site on the ring blocked by copper the router put there — and the refusal is already
    printed as a move with its blockers. Stopping the build there would stop a board that builds
    today on a fault whose repair the tool has just been unable to make, which is C.6's argument and
    `--strict-power`'s precedent; `ampacity.power_moves` says the same thing once more in the fab
    step. The one exception is the case that would be a tool bug rather than a board fact: **every**
    spec on a net succeeded, pcbc wrote every rung its own arithmetic asked for, and the finished
    board still reads that rail's bottleneck as a single barrel under its declared current. Then the
    copper went in and the measurement did not move, and one of the two is wrong.

    Measured 2026-09-21: node writes one rung, is joined to its anchor on both layers it spans, and
    two of its three `VBUS` groups refused — so the rail's own verdict is a note here and a move in
    the fab step, and `fails` is empty. The other four boards write no rung at all.
    """
    from .compile import compile_design
    from .route_emit import seg_piece, via_piece
    from .route_verify import parallel_joined, parallel_joined_lines, parallel_lines, via_parallelism

    job = compile_design(design)
    pieces = []
    for i in (doc.items if doc is not None else []):
        if i.get("reason") != "stitch":
            continue
        key = i.get("key") or [""]
        if key[0] == "via":
            pieces.append(via_piece(i["net"], i["reason"], tuple(key[1]), float(i.get("w") or 0.0), float(i.get("drill") or 0.0), owner=i.get("owner", "")))
        elif key[0] == "seg":
            pieces.append(seg_piece(i["net"], i["reason"], key[1], tuple(key[2]), tuple(key[3]), float(i.get("w") or 0.0), owner=i.get("owner", "")))
    rungs = parallel_joined(routed_text, pieces)
    rows = via_parallelism(routed_text, job.constraints) if job.constraints is not None else ()
    # Which nets pcbc set out to stitch and finished: a stitch refusal names the net it was on, so a
    # net with copper here and no refusal is one where every spec was served.
    refused = {r.get("net") for r in (doc.refusals if doc is not None else []) if r.get("pattern") == "stitch"}
    served = {r.net for r in rungs} - refused
    fails = [f"pcbc wrote a parallel via that is not parallel: {r.line()} (a pcbc defect: pcbc wrote this copper)" for r in rungs if not r.ok]
    stalled = []
    if job.constraints is not None and served:
        from .ampacity import CURVE_EPS, power_bottlenecks

        for net, row in sorted(power_bottlenecks(job, routed_text).items()):
            if net not in served or row["zoned"]:
                continue
            carries = row["carries"] or 0.0
            if row["kind"] == "via" and carries + 1e-9 < row["amps"] * (1.0 - CURVE_EPS):
                stalled.append(
                    f"{net}: pcbc placed every rung vias_per_change asked for and the worst path still carries "
                    f"{carries:g} A of {row['amps']:g} A through one barrel at {row['at_mm']} — the copper went in "
                    f"and the measurement did not move, so one of the two is wrong"
                )
    return {
        "rungs": [r.to_dict() for r in rungs],
        "groups": [r.to_dict() for r in rows],
        "short": [r.to_dict() for r in rows if r.add],
        "fails": fails + stalled,
        "lines": parallel_joined_lines(rungs) + parallel_lines(rows),
    }


def _guard_gate(routed_text: str, doc) -> dict:
    """Technique 3's verify half on the finished board: is the shield actually ground?

    Wired the way `_plane_gate`, `_barrel_gate` and `_thermal_gate` are — one parse of a file already
    on disk, in the route step, off the sidecar KiCad has already refilled and saved around.

    **Fatal for one thing, and it is the one nothing else on this board can see.** A guard is `GND`
    copper that is only `GND` because a stitch via ties it to the pour. Take the via away and what is
    left is a track on a named net, welded to nothing — and KiCad's unconnected-items check is pad to
    pad, `netcheck.check_copper` reads pad bindings inside footprint blocks and never a segment,
    `verify_copper` asks about clearance, angle and size, and `copper_bar` counts its millimetres like
    any other copper. It would pass every gate pcbc has and shield nothing. `docs/stitch-plan.md`
    section 6 row 3 names the exact trap: blinky's routed board has **zero** `(zone ...)` blocks, so a
    guard there would put sixteen vias into a pour that was never written and not one line of output
    would say so.

    **Not fatal: a shield that is short.** `Guard()` is a target under R-S3 — B.6 makes it the pattern
    that may apply partially — so a run with 21.4 mm of shield where 32.4 mm was possible is one
    `style:` note carrying its `Coverage`, and the stretches it lost are `Place()` decisions rather
    than routing faults. Measured on `tests/fixtures/guard/guard.py`: the pattern drops a stretch that
    got no via *before* writing it, precisely so this gate never has one to fail on, and the two
    numbers agree by construction rather than by luck.

    The four example boards declare no `Guard()`, so `rows` is empty on every one of them and this
    returns the sentence that says so.
    """
    from .route_emit import seg_piece, via_piece
    from .route_verify import guard_cover, guard_lines

    pieces = []
    for i in (doc.items if doc is not None else []):
        if i.get("reason") != "guard":
            continue
        key = i.get("key") or [""]
        if key[0] == "via":
            pieces.append(via_piece(i["net"], i["reason"], tuple(key[1]), float(i.get("w") or 0.0), float(i.get("drill") or 0.0), owner=i.get("owner", "")))
        elif key[0] == "seg":
            pieces.append(seg_piece(i["net"], i["reason"], key[1], tuple(key[2]), tuple(key[3]), float(i.get("w") or 0.0), owner=i.get("owner", "")))
    rows = guard_cover(routed_text, pieces)
    fails = [
        f"pcbc wrote a guard that is not ground: {r.line()} (a pcbc defect: pcbc wrote this copper)"
        for r in rows
        if not r.ok
    ]
    return {
        "guards": [r.to_dict() for r in rows],
        "cover": {r.net: r.mm for r in rows},
        "fails": fails,
        "lines": guard_lines(rows),
    }


def _stitch_gate(routed_text: str, doc) -> dict:
    """Technique 2's verify half on the finished board: does the lattice land in **both** pours?

    Wired the way `_plane_gate`, `_barrel_gate`, `_thermal_gate` and `_guard_gate` are — one parse of
    a file already on disk, in the route step, off the sidecar KiCad has already refilled and saved
    around.

    **Fatal for one thing, and it is the one nothing else on this board can see.** A lattice barrel
    exists to tie two pours of one net together; a barrel whose ring is inside the front pour and
    inside a clearance hole in the back one ties one plane to nothing, and it still reads as connected
    everywhere else — KiCad's unconnected-items check is pad to pad, `netcheck.check_copper` reads pad
    bindings inside footprint blocks and never a via, `verify_copper` asks about clearance, angle and
    size, and `copper_bar` counts it like any other via. That is pcbc's own copper doing the opposite
    of what pcbc reports, which is the definition of a bug a build should stop on, and it is the same
    sentence `_guard_gate` makes about a shield welded to nothing.

    **Not fatal: a lattice that is short.** R-E1 asks for a pitch and `patterns.stitch._plane_specs`
    makes the whole candidate list the `need`, so a site lost to the copper already on the board is a
    coarser stitch and not a failure (R-S3's target half). What it costs is stated in the pattern's
    one `style:` note, in the unit the pitch was derived in — the highest edge the surviving lattice
    is still a lambda/20 stitch for.

    **And not fatal: the pour area.** A lattice takes plane copper by construction, about
    `pi*(dia/2 + clearance)^2` per via per crossed plane, and what a plane is worth is the board's.
    `_plane_gate` already fails a build on a plane that split into islands; the mm2 is reported here
    and pinned in `test_examples_fab.py::PLANES`, so a flood shows up as a moved number with its
    arithmetic rather than as a gate nobody can tune.

    Every board in this repo writes no lattice at all — none of the five pours one net on two facing
    layers — so this returns the sentence that says so on all of them.
    """
    from .route_emit import via_piece
    from .route_verify import plane_stitch, plane_stitch_lines

    pieces = []
    for i in (doc.items if doc is not None else []):
        key = i.get("key") or [""]
        if i.get("reason") != "plane" or key[0] != "via":
            continue
        pieces.append(via_piece(i["net"], i["reason"], tuple(key[1]), float(i.get("w") or 0.0), float(i.get("drill") or 0.0), owner=i.get("owner", "")))
    rows = plane_stitch(routed_text, pieces)
    fails = [
        f"pcbc wrote a plane stitch that stitches one plane: {r.line()} (a pcbc defect: pcbc wrote this copper)"
        for r in rows
        if not r.ok
    ]
    return {
        "lattices": [r.to_dict() for r in rows],
        "welded": {r.net: r.welded for r in rows},
        "fails": fails,
        "lines": plane_stitch_lines(rows),
    }


def _thermal_gate(routed_text: str, doc, design, notes=()) -> dict:
    """Technique 4's verify half on the finished board: is the array where pcbc believes it is?

    Wired the way `_plane_gate` and `_barrel_gate` are — one parse of a file already on disk, in the
    route step, off the sidecar KiCad has already refilled and saved around.

    **Fatal for two things, and both of them are pcbc contradicting itself rather than a board fact.**

    - A barrel pcbc placed under a land whose ring is **not** inside one primitive of that land, or
      not inside its net's zone on the plane layer. A via beside the pad still reads as connected —
      KiCad's unconnected-items check is pad to pad, `netcheck.check_copper` never sees a via, and
      `verify_copper` asks about clearance, angle and size — and it moves none of the heat the array
      was placed for. That is the silent failure `docs/stitch-plan.md` section 6 row 4 exists for.
    - `fab.via_in_pad_blockers` **growing**. A thermal array is via-in-pad by definition, so the
      board's blocker list is the one number that says whether the statement let a pad through that
      the fab cannot assemble. It is compared against the blockers of the same board with pcbc's own
      array vias taken out: the array may add via-in-pad **hits**, and it may not add a single
      blocker. `via_in_pad_blockers` has a zero diff in this slice and this is what keeps it honest.

    **Fatal, and a board move: a pad of the land with no barrel** (`ThermalArray.bare`). A land drawn
    as several pads — the ESP32-C3-MINI's nine `49`s — moves no heat through the board under a pad
    with none, however many its neighbours carry; the pattern gives every pad one before any gets a
    second (`patterns.stitch.run`), so a bare pad is one whose every site was blocked, and the
    failure quotes the pattern's note naming the blocker and the edit that moves it (the third
    refutation round: at 0.35 W three of nine pads were bare and the gate said "served").

    **Fatal: a land with no barrel at all** (`ThermalArray.verdict == "none"`). A `Thermal()` budget is a fact
    about the land; with nothing under it the land moves no heat through the board, whatever the reason (every
    site blocked, or an `Omit('thermal', PAD)` lock). Before, it was reported as a line and failed nothing.

    **Not fatal: an array that is short.** `Thermal()` is a target under R-S3, so a land with nine
    sites and room for eight is eight barrels and one `style:` note carrying the rise it actually
    leaves. Stopping a build there would stop it on a fact about how much room the land had, which is
    a `Place()` decision and not a routing fault.
    """
    from .compile import compile_design
    from .fab import via_in_pad, via_in_pad_blockers
    from .route_verify import thermal_lines, thermal_pieces, thermal_rows

    job = compile_design(design)
    cs = job.constraints
    pieces = thermal_pieces(doc)
    rows = thermal_rows(routed_text, cs, doc)
    fails = [
        f"pcbc put a thermal via where it is not a thermal via: {r.line()}. "
        f"{r.got - r.in_pad} of {r.got} are outside the land and {r.got - r.in_plane} outside the plane — "
        f"this is a pcbc bug, not a board move"
        for r in rows
        if r.verdict == "adrift"
    ]
    from .patterns.stitch import BARE

    for r in rows:
        if r.verdict == "none":
            # A land with a Thermal() budget and no barrel at all moves no heat through the board: a fact, as a bare
            # pad of a land is (ai-tools trial 5's checker, T1node: `Omit('thermal', 'U1.49')` left 0 of 12 barrels,
            # 116.97 C against a 10 C budget, and no gate said so). `bare` is never set here: `got == 0` is `none`.
            said = [n for n in notes if n.startswith(f"thermal {r.pad}:")]
            fails.append(f"{r.line()}: none of its {r.blocks} pad(s) carries a barrel" + (" — " + " ".join(said) if said else ""))
            continue
        if r.verdict != "bare":
            continue
        said = [n for n in notes if n.startswith(f"thermal {r.pad}: {BARE}")]
        where = ", ".join(f"({x:g},{y:g})" for x, y in r.bare)
        fails.append(f"{r.line()}: {len(r.bare)} of its {r.blocks} pads carry no barrel ({where})" + (" — " + " ".join(said) if said else ""))
    # The blocker list with and without the array, so "it did not grow" is a measurement rather than
    # a hope. `via_in_pad` is keyed on the via's coordinate, which is what the sidecar has.
    mine = {(round(p.a[0], 4), round(p.a[1], 4)) for p in pieces}
    hits = via_in_pad(routed_text)
    blockers = via_in_pad_blockers(hits, design)
    ours = [h for h in hits if (round(h["via"][0], 4), round(h["via"][1], 4)) in mine]
    theirs = via_in_pad_blockers([h for h in hits if h not in ours], design)
    grown = [h for h in blockers if h not in theirs]
    fails += [
        f"a thermal via is inside {h['pad']}, which the fab cannot assemble at any via fill "
        f"(fab.via_in_pad_blockers). Thermal() must never name a passive or a mounting peg"
        for h in grown
    ]
    return {
        "arrays": [r.to_dict() for r in rows],
        "verdicts": {r.pad: r.verdict for r in rows},
        "via_in_pad": len(hits),
        "via_in_pad_ours": len(ours),
        "via_in_pad_inside": sum(1 for h in ours if h.get("inside")),
        "blockers": len(blockers),
        "fails": fails,
        "lines": thermal_lines(rows),
    }


BOTTLENECK_RANK = {"ok": 0, "not rated: pour": 0, "under floor": 1, "under current": 2, "open": 3}
"""`ampacity.power_bottlenecks`' verdicts, best first: a commit may not move a rail down (fab's ledger, which
`test_examples_fab` pins per board as a number that must not get worse)."""


def fab_gates(final_text: str, design, cs_, *, roots=()) -> tuple[dict, list[tuple[str, list[str]]]]:
    """The fab stage's gates that read the emitted board's text and nothing fab writes, run on the route stage's board
    so a board with nets open is judged by them too (ai-tools round 6's checker, A1buck: `via 11.21,22.23 --net GND`
    in C_OUT2.2 was committed with ok:true; fab refuses that via, and fab never runs while a net is open). Each is the
    function fab runs, on the same text: `via_in_pad_blockers` (a via inside or over a passive's or a mounting peg's
    pad), `vias_on_no_via_nets` (E22), `power_ampacity_failures` with `path_copper_failures` (pcbc's own copper at its
    declared current, the pad necks), and the CPL's rotation (`cpl.stored_rows`: each part's registration as stored
    when board.py loaded, docs/direction.md §4d; `roots` is no longer read, the parts round having moved the lookup of
    JLC's footprint to load).
    Recorded with fab's measurement `power_bottlenecks` (what each declared rail's copper carries), which is a
    ledger, not a gate. Returns (the record, `(head, fails)` per gate as `text_gates` gives them)."""
    from .compile import compile_design
    from .cpl import stored_rows
    from .fab import _owned_copper, _sense_copper, _shield_copper, _via_groups, blocker_line, via_in_pad, via_in_pad_blockers

    job = compile_design(design)
    rec: dict = {}
    hits = via_in_pad(final_text)
    rec["via_in_pad_blockers"] = [blocker_line(b) for b in via_in_pad_blockers(hits, design)]
    from .copper import power_ampacity_failures, vias_on_no_via_nets

    rec["no_via"] = vias_on_no_via_nets(job, final_text)
    amp: list[str] = []
    rec["bottleneck"] = {}
    if cs_ is not None:
        from .ampacity import power_bottlenecks
        from .route_verify import gate_roles, pad_necks, path_copper_failures

        try:
            roles = gate_roles(final_text, cs_)
        except ValueError:
            roles = None
        if roles is not None:
            necks = pad_necks(final_text, cs_, roles)
            amp = sorted(set(power_ampacity_failures(job, final_text, owned=_owned_copper(roles), necks=necks) + path_copper_failures(job, roles)))
            got = power_bottlenecks(job, final_text, redundant=_shield_copper(roles), groups=_via_groups(roles), sense_copper=_sense_copper(roles, job), necks=frozenset(n["key"] for n in necks[0]))
            rec["bottleneck"] = {k: {"carries": r.get("carries"), "amps": r.get("amps"), "verdict": r.get("verdict"), "where": r.get("where"), "at_mm": r.get("at_mm")} for k, r in sorted(got.items())}
    rec["ampacity"] = amp
    rows = stored_rows(final_text, design)
    rec["cpl_fails"] = [r["fact"] for r in rows if r["fails"]]
    fails = [
        ("via-in-pad on passives/mounting pegs, which JLC Standard assembly cannot take: ", rec["via_in_pad_blockers"]),
        ("a via on a link whose Path allows none: ", rec["no_via"]),
        ("copper cannot carry its declared current (fab's ampacity gate): ", rec["ampacity"]),
        ("the placement file cannot give JLC's rotation: ", rec["cpl_fails"]),
    ]
    return rec, fails


def text_gates(final_text: str, design, doc, cs_, *, notes=(), unrouted=(), planes_fails=(), roots=()) -> tuple[dict, list[tuple[str, list[str]]]]:
    """The route stage's gates on an emitted board's text (no KiCad): (their records, keyed as the route
    step carries them; `(head, fails)` per gate, in the order the build reports them). One function, so the
    build and `pcbc tool check` judge a board alike. `doc` is `layout_job.roles_doc` of the text; `cs_` the
    compiled constraints (or None); `unrouted` the nets whose open links the chain gate leaves to the
    unrouted error; `planes_fails` the plane gate's (it needs KiCad's fill, so the caller runs it)."""
    e: dict = {}
    e["chains"] = _chain_gate(final_text, design)
    e["pairs"] = _pair_gate(final_text, design)
    e["returns"] = _return_gate(final_text, design)
    e["parallel"] = _barrel_gate(final_text, doc, design)
    e["thermal"] = _thermal_gate(final_text, doc, design, notes)
    e["guards"] = _guard_gate(final_text, doc)
    e["planes_stitched"] = _stitch_gate(final_text, doc)
    e["bridges"] = _bridge_gate(final_text, design)
    # docs/net-path-physics.md §3.2/§4.6: the junction rules measured on the emitted board, at
    # the net's clearance, on pcbc's copper and on copper no role group owns (a core line's).
    # Fatal since refutation round 2: a sense tap a core line joins to the rail mid-trace built ok.
    from .route_verify import path_junctions

    e["junctions"] = path_junctions(final_text, design, cs_) if cs_ is not None else []
    from .route_verify import junction_lines, switch_copper, switch_copper_lines

    # Decision 2: a switch node's copper area, measured on the emitted board and reported (never a gate).
    e["switch_copper"] = switch_copper_lines(switch_copper(final_text, cs_)) if cs_ is not None else []
    # Decision 1: every pad neck on the emitted board, listed; a narrow link piece that is not one is
    # listed here and fails the fab ampacity gate (`copper.power_ampacity_failures`).
    from .route_verify import gate_roles, neck_lines, neck_refusal_lines, pad_necks

    if cs_ is not None:
        _nk, _bad = pad_necks(final_text, cs_, gate_roles(final_text, cs_))
        e["necks"] = neck_lines(_nk)
        e["neck_refusals"] = neck_refusal_lines(_bad)
    # docs/physics-subjects.md PR 5: a Path's length budget, against the copper its links own.
    from .route_verify import path_length_lines, path_lengths

    e["path_lengths"] = path_lengths(final_text, cs_)
    # docs/physics-subjects.md PR 8: each station's joint to its pour, against the station's draw.
    from .route_verify import pour_joint_lines, pour_joints

    e["pour_joints"] = pour_joints(final_text, cs_)
    # docs/ai-tools.md §9.2: a via budget, counted as the router and `pcbc tool` spend it (`via_budget`): every via
    # on the copper it bounds, core and generated alike. Fatal (trial 1: node shipped 4 USB_DN vias of 2).
    from .via_budget import over_budget, over_budget_lines

    e["via_budgets"] = over_budget(final_text, cs_) if cs_ is not None else []
    # docs/direction.md §4c: every part whose orientation matters carries one good mark, measured on the
    # emitted board (its footprints' silk and the board's own drawings), and no mark names another pin.
    from .orient import check_text as orient_check
    from .stackup import get_stackup, silk_limits

    e["orientation"] = orient_check(final_text, design, silk_limits(get_stackup(compile_design(design).stackup)))
    # Round 3 (2026-10-18): each tee lead at the current bench B1's model solves through it on this board, not at
    # the even split it was sized for; a lead whose copper is rated under that current is refused.
    # ngspice solves the split (`docs/audit.md` A2); a split it did not solve is a failure of its own, never a pass.
    from .ampacity import board_pad_geoms
    from .tool_spice import tee_lead_fails, unjudged_lines

    lead_fails, lead_rows = tee_lead_fails(final_text, doc, cs_, board_pad_geoms(final_text))
    e["tee_leads"] = {"fails": lead_fails, "leads": lead_rows, "unjudged": unjudged_lines(lead_rows)}

    gate_fails = [
        ("a path's copper meets its net outside its stations: ", junction_lines(e["junctions"])),
        # Postfix B7: R-X4 on an unrouted net would blame its order for the link that is open rather than
        # name that link; the unrouted error states each open link of that net.
        ("a declared path is not fed in its order: ", [f for f in e["chains"]["fails"] if f.split(" ", 1)[0] not in unrouted]),
        ("a differential pair is not coupled: ", e["pairs"]["fails"]),
        ("two grounds are tied at more than one point: ", e["bridges"]["fails"]),
        ("a parallel via is not parallel: ", e["parallel"]["fails"]),
        ("a thermal land is not served: ", e["thermal"]["fails"]),
        ("a guard is not welded to its pour: ", e["guards"]["fails"]),
        ("a plane stitch does not tie both planes: ", e["planes_stitched"]["fails"]),
        ("a path is longer than its length_mm: ", path_length_lines(e["path_lengths"])),
        ("a joint to a pour carries less than its station draws: ", pour_joint_lines(e["pour_joints"])),
        ("a via budget is exceeded: ", over_budget_lines(e["via_budgets"])),
        ("a part's orientation is not marked on the silkscreen: ", e["orientation"]["fails"]),
        # KiCad's DRC flags silk on a mask opening only where they overlap; the fab's clearance is measured here.
        ("the silkscreen is nearer a pad's mask opening than the fab prints: ", e["orientation"]["silk_mask"]),
        ("the planes the taps weld to: ", list(planes_fails)),
        ("a tee's lead carries more than its copper is rated for: ", e["tee_leads"]["fails"]),
        ("a tee's leads were not judged, ngspice did not solve their split: ", e["tee_leads"]["unjudged"]),
    ]
    e["fab"], fab_fails = fab_gates(final_text, design, cs_, roots=roots)
    return e, gate_fails + fab_fails


def emitted_copper_bar(entry: dict, final_text: str, doc) -> dict:
    """The copper census (`copper_bar`) of the **emitted** board, with each piece's reason and owner
    read off its `pcbc:` role group (`roles_doc`). Copper in no group is `leftover` (a core line's)."""
    from .copper_bar import bar_key, copper_bar
    from .route_verify import bridge_ties

    reasons: dict = {}
    owners: dict = {}
    for i in doc.items:
        k = i["key"]
        key = bar_key("seg", k[1], tuple(k[2]), tuple(k[3]), k[4]) if k[0] == "seg" else bar_key("via", tuple(k[1]))
        reasons[key] = i["reason"]
        owners[key] = i["owner"]
    design = entry.pop("_design", None)
    ties = {}
    if design is not None:
        job = compile_design(design)
        if job.constraints is not None:
            ties = {f"{t.a}|{t.b}": t.tie or t.verdict for t in bridge_ties(final_text, design, job.constraints, coupling=False)}
    now = copper_bar(final_text, reasons, owners, ties)
    out = {**entry, "copper_bar": now}
    out["leftover"] = now["totals"]["by_reason"].get("leftover", {})
    return out


def non_layout_diff(placed_text: str, emitted_text: str) -> list[str]:
    """Every top-level node that is not a layout object — a footprint (its pads included), the
    header, layers, setup, nets — compared between the placed board (`place_native`, footprints posed
    from `board.py`, no layout objects) and the emitted one, with uuids masked (the two files order their
    layout objects differently). Emit is a transcription of the layout objects and may change nothing
    else; a pad or a setting that differs is refused (the second review's m5). Both texts must be in
    the same writer's form: pcbc's emit against the in-memory placed board (`layout_job`), or KiCad's
    save of the emitted board against KiCad's save of the placed board (`_placed_as_kicad_saves`).
    Measured 2026-09-25: 0 differences on all five boards either way."""
    from collections import Counter

    from .layout_prims import HEADS
    from .sexp import Q, parse_tree

    skip = set(HEADS) | {"segment", "arc", "via", "zone"}

    def canon(node):
        if isinstance(node, list):
            kids = [canon(x) for x in node[1:] if not (isinstance(x, list) and x and x[0] in ("uuid", "filled_polygon", "render_cache"))]
            return (str(node[0]), tuple(sorted(map(repr, kids))))
        if isinstance(node, Q):
            return ("Q", str(node))
        try:
            return ("n", float(node))
        except ValueError:
            return ("a", str(node))

    def nodes(text: str) -> Counter:
        out: Counter = Counter()
        for n in parse_tree(text)[1:]:
            if isinstance(n, list) and n and n[0] not in skip:
                out[repr(canon(n))] += 1
        return out

    a, b = nodes(placed_text), nodes(emitted_text)
    if a == b:
        return []
    out = []
    for key, n in (a - b).items():
        head = key[2:].split("'", 1)[0]
        out.append(f"the placed board has {n} ({head}) node(s) the emitted board lacks")
    for key, n in (b - a).items():
        head = key[2:].split("'", 1)[0]
        out.append(f"the emitted board has {n} ({head}) node(s) the placed board lacks")
    return out


def _placed_as_kicad_saves(placed_text: str) -> str:
    """The placed board as KiCad's refill-and-save writes it, for comparing with the emitted board after
    the same save (KiCad rewrites footprints in its own form, so pcbc's text and KiCad's never compare
    directly). Written to a temporary directory after the emit, read once, never a build output."""
    import tempfile

    with tempfile.TemporaryDirectory() as td:
        f = Path(td) / "placed.kicad_pcb"
        f.write_text(placed_text)
        kicad_drc(f, refill=True)
        return f.read_text()


def rules_summary(job: CompiledJob) -> dict:
    """What `job.dru` holds, for the one report line `constraints.py` cannot print itself (it sits
    below `dru.py`, so it never sees the rules): every rule pcbc wrote, how many are errors, how many
    are warnings (the soft kinds of R1, the two geometry rules and the canary: none fails the gate),
    and the net the canary rule watches."""
    cs = job.constraints
    return {
        "written": len(job.dru),
        "error": sum(1 for r in job.dru if r.severity == "error"),
        "soft": sum(1 for r in job.dru if r.severity == "warning"),
        "canary_net": cs.canary_net if cs is not None else None,
    }


def rules_line(summary: dict) -> str:
    canary = f"canary on net {summary['canary_net']}" if summary.get("canary_net") else "no canary (no net has two pads)"
    return f"rules: {summary['written']} written ({summary['error']} error, {summary['soft']} soft), {canary}"


def constraint_lines(job: CompiledJob) -> list[str]:
    """`pcbc check --constraints`: one number per line with its source (`cs.lines`, sorted by net,
    ending in the class summary), then the rules line."""
    cs = job.constraints
    if cs is None:
        return []
    return list(cs.lines) + [rules_line(rules_summary(job))]


INPUTS = "inputs.json"


def _sha(path: Path) -> str | None:
    import hashlib

    path = Path(path)
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None


def part_files(design) -> list[Path]:
    """Every file a `load_board` read besides `board.py` itself: each part's `part.py`, the `.kicad_sym`
    its pin map comes from, and the `.kicad_mod` the seed instantiates (`footprints.footprint_path`)."""
    from .footprints import footprint_path

    out: list[Path] = []
    seen: set[str] = set()
    for inst in design.instances:
        part = inst.part
        origin = getattr(part, "origin", None)
        cands = []
        if origin:
            cands.append(Path(origin) / "part.py")
            if part.symbol:
                cands.append(Path(origin) / part.symbol)
        try:
            cands.append(Path(footprint_path(part)))
        except (FileNotFoundError, ValueError, TypeError):
            pass
        for c in cands:
            key = str(c)
            if key not in seen and c.is_file():
                seen.add(key)
                out.append(c)
    return out


def _inputs(board: Path, design=None) -> dict:
    """The source files a build reads, by content: `board.py`, `layout.core.py` beside it, and every
    part file the board loads (`part_files`). `design` is the loaded board; loaded here when absent."""
    board = Path(board)
    if design is None:
        design = load_board(board)
    import os

    root = board.parent.resolve()
    parts = {}
    for f in part_files(design):
        f = Path(f).resolve()
        key = os.path.relpath(f, root) if str(f).startswith(str(root) + os.sep) else str(f)
        parts[key] = _sha(f)
    # The modules `board.py` imported from its own directory (`language._local_modules`): a second
    # source file the build reads, hashed like the part files (third review T2).
    modules = {m: _sha(root / m) for m in (getattr(design, "modules", None) or ())}
    # M2: every file loading `board.py` was seen to open (`language.load_board` traces it), by content.
    reads = dict(sorted((getattr(design, "reads", None) or {}).items()))
    # The same for `layout.core.py`'s own load (docs/board-outline.md A.2): the place and route stamps carry
    # it, the schematic's does not, so a core edit is stale from place and never from sch.
    core_reads = dict(sorted((getattr(design, "core_reads", None) or {}).items()))
    return {"board": _sha(board), "core": _sha(board.parent / "layout.core.py"), "parts": dict(sorted(parts.items())), "modules": dict(sorted(modules.items())), "reads": reads, "core_reads": core_reads}


def _write_stamp(path: Path, doc: dict) -> None:
    import json

    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(json.dumps(doc, sort_keys=True) + "\n")


def _read_stamp(path: Path) -> dict | None:
    import json

    try:
        got = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return None
    return got if isinstance(got, dict) else None


def _sidecars(pcb: Path) -> dict[str, str | None]:
    """The sidecars beside a board the build wrote, by content: `{file name: sha}`. `kicad-cli pcb drc`
    reads the `.kicad_pro` and `.kicad_dru`, and KiCad writes a `.kicad_prl` beside a board it saves;
    every one is build output and is stamped (C1)."""
    from .project import sidecar_files

    return {name: _sha(p) for name, p in sorted(sidecar_files(pcb).items())}


SCH_INPUTS = "schematic.inputs.json"


def _stamp_sch(layout: Path, board: Path, design, traced: dict | None = None, out_dir: Path | None = None) -> None:
    """`layout/<name>/schematic.inputs.json`: the schematic's own record, written **only by the sch
    stage** when it has drawn `schematic.kicad_sch` and KiCad has read it: the `board.py`, module and
    part-file hashes it was drawn from and the schematic's own hash. Until the fifth review the
    schematic's hash rode in the placed board's record, written by `_stamp_place` for whatever file
    was on disk — so `pcbc pcb` (check, seed, place, no sch stage) then `pcbc build` vouched for a
    schematic that did not exist, or for yesterday's that contradicted the BOM, and the build said ok.
    `out_dir` is where the stage wrote them and where the stamp goes: the staging root (`staging.FileStage`),
    which moves the stamp into `layout/<name>/` after the files it names."""
    now = _inputs(board, design)
    layout = Path(out_dir) if out_dir is not None else layout
    _write_stamp(
        layout / SCH_INPUTS,
        {
            "board": now["board"],
            "parts": now["parts"],
            "modules": now["modules"],
            "reads": now["reads"],
            "sch_core": _sch_core_record(board, design),
            "sch": _sha(layout / "schematic.kicad_sch"),
            "gen": _sha(layout / "schematic.gen.py"),
            "traced": traced,
        },
    )


SCH_CORE = "schematic.core.py"


def _sch_core_record(board: Path, design) -> dict:
    """`schematic.core.py`'s sha (None when there is none) and what its load opened (`design.sch_core`): the
    schematic stamp's own record of it. No other stamp holds it (docs/schematic-layout.md §1.1)."""
    rec = getattr(design, "sch_core", None) or {}
    return {"sha": _sha(Path(board).parent / SCH_CORE), "reads": dict(sorted((rec.get("reads") or {}).items()))}


def sch_reason(layout: Path, board: Path, design=None) -> str | None:
    """Why the sheet must be drawn again when nothing on the board side changed, or None: the sch stage is a side
    branch of the ladder (docs/schematic-layout.md §1.1). `schematic.core.py` edited, added or deleted, a file its
    load opened changed, or `schematic.kicad_sch` not the bytes the sch stage wrote: the sch stage reruns and the
    placed, routed and fab outputs stay as they are."""
    sch = _read_stamp(layout / SCH_INPUTS)
    if sch is None:
        return "the schematic has no record of what it was drawn from (the sch stage has not run on this board, or its last run was refused)"
    was = sch.get("sch_core")
    if not isinstance(was, dict):
        return "the schematic has no record of schematic.core.py: it was drawn by an older pcbc"
    if was.get("sha") != _sha(Path(board).parent / SCH_CORE):
        return f"{SCH_CORE} changed since the schematic was drawn ({'deleted' if was.get('sha') and not (Path(board).parent / SCH_CORE).exists() else 'added' if not was.get('sha') else 'edited'})"
    why = _load_drift({"reads": was.get("reads") or {}}, board, "schematic was drawn", what=SCH_CORE)
    if why:
        return why
    if sch.get("sch") != _sha(layout / "schematic.kicad_sch"):
        return f"schematic.kicad_sch is not the file the sch stage wrote (edited or deleted): {NEVER_EDITED}"
    if sch.get("gen") != _sha(layout / "schematic.gen.py"):
        return f"schematic.gen.py is not the file the sch stage wrote (edited or deleted): {NEVER_EDITED}"
    return None


# The sch stage's record of its own refusal (r5 review, refute r4 sch-marks-review): the fact it refused with and the
# sources it refused, by content. Written only by a stage that refused, beside the sheet it refused, and moved to
# `.prev/sch/` by the next sch stage that returns (it is in `SCH_OWNS`), so it lies in `layout/<name>/` exactly while
# the sheet's last run there was refused. Without it a review after a refused sch stage knew only that no board was
# stamped fresh, and sent the owner back to the build that had just refused ("run pcbc build first").
SCH_REFUSED = "schematic.refused.json"


def _sch_sources(board: Path, design) -> dict:
    """What a sch stage refusal is a fact about: board.py, its modules and part files, schematic.core.py and pcbc's own
    code, by content. The same sources, the same sheet and the same refusal."""
    from .trace import code_sha

    now = _inputs(board, design)
    return {"board": now["board"], "parts": now["parts"], "modules": now["modules"], "sch_core": _sha(Path(board).parent / SCH_CORE), "pcbc": code_sha()}


def _record_sch_refusal(out_dir: Path, board: Path, design, err: str) -> None:
    _write_stamp(Path(out_dir) / SCH_REFUSED, {"stage": "sch", "error": err, **_sch_sources(board, design)})


_SCH_SOURCE_WORDS = {"board": "board.py", "parts": "a part file", "modules": "a module board.py imports", "sch_core": SCH_CORE, "pcbc": "pcbc itself"}


def sch_refusal(layout: Path, board: Path, design=None) -> dict | None:
    """The sch stage's last refusal in `layout`, or None when its last run there did not refuse: `{"error": the fact it
    refused with, "changed": what of its sources has changed since, in words ([] when nothing has, so the build stops
    at the same refusal)}`."""
    rec = _read_stamp(Path(layout) / SCH_REFUSED)
    if rec is None or not isinstance(rec.get("error"), str):
        return None
    now = _sch_sources(board, design if design is not None else load_board(Path(board)))
    changed = [w for k, w in _SCH_SOURCE_WORDS.items() if rec.get(k) != now[k]]
    return {"error": rec["error"], "changed": changed}


# The files the sch stage replaces in `layout/<name>/` (`staging.FileStage`): its two outputs, and the schematic's
# sidecars, which are not the sch stage's to keep — `kicad-cli sch erc` reads a `schematic.kicad_pro` beside the sheet
# (its ERC severities), and one lying there steered the ERC gate while nothing wrote, removed or stamped it (sixth
# review). The sheet is drawn and judged in a staging root with nothing beside it, and a stray goes to `.prev/sch/`
# with the outputs it stood beside when the stage's result is swapped in.
SCH_OWNS = ("schematic.kicad_sch", "schematic.gen.py", "schematic.kicad_pro", "schematic.kicad_prl", SCH_REFUSED)


def _sch_neighbours(traced: dict | None, layout: Path, board: Path, owns: tuple[str, ...]) -> None:
    """The files that will lie beside the sheet in `layout/<name>/` once it is swapped in, by content, as inputs of
    the directory `kicad-cli` was handed (`trace`'s `dirs`): the staged root had nothing beside the sheet, and its
    record, written as the canonical directory, must not call the canonical neighbours new (a top-level
    `layout.kicad_pro` an older pcbc left would make the sheet stale on every build), nor miss one that changes later."""
    import os

    from .trace import STAMP_NAMES, _key, sha

    if not isinstance(traced, dict):
        return
    d = (traced.get("dirs") or {}).get(_key(str(layout), os.path.realpath(str(Path(board).parent))))
    if not isinstance(d, dict):
        return
    outs = set(d.get("outputs") or ())
    ins = d.setdefault("inputs", {})
    for p in sorted(Path(layout).iterdir()):
        if p.is_file() and p.name not in STAMP_NAMES and p.name not in outs and p.name not in owns:
            ins[p.name] = sha(str(p))
    d["inputs"] = dict(sorted(ins.items()))


def sch_stage(design, board: Path, layout: Path, *, name: str) -> tuple[dict, str | None]:
    """The sch stage, one writer for `pcbc build` and `pcbc sch`: draw `schematic.kicad_sch`, have
    KiCad read its netlist and run ERC, and stamp it (`_stamp_sch`) only when both pass. Returns
    (the step record, the error or None).

    Staged (`staging.FileStage`, 2026-10-18): the sheet, gen and stamp are written under a staging root and replace
    the canonical ones only when the stage returns — passed or refused; the ones they replace go to `.prev/sch/`. A
    stage killed or crashing leaves the last sheet, gen and stamp exactly as they were."""
    from .staging import FileStage

    with FileStage(layout, name="sch", owns=SCH_OWNS, record=SCH_INPUTS) as st:
        step, err = _sch_stage(design, board, layout, st, name=name)
        st.keep(step)
        err = st.fix(err)
        if err:
            # The refusal, with what it refused, swapped in with the sheet it refused (`SCH_REFUSED`).
            _record_sch_refusal(st.dir, board, design, err)
    return step, err


def _sch_stage(design, board: Path, layout: Path, st, *, name: str) -> tuple[dict, str | None]:
    sch = st.dir / "schematic.kicad_sch"
    report: dict = {}
    with tracing("sch", Path(board).parent) as seen:
        from .sch_emit import emit_from_design
        from .sch_gen import GEN_FILE, gen_text
        from .sch_prims import decompile, gen_lines, load_gen, sheet_text
        from .sch_score import invariant_errors, kicad_vector, line as vector_line

        try:
            emit_from_design(design, title=name, report=report)
        except ValueError as exc:
            return {"stage": "sch", "error": str(exc)}, f"schematic: {exc}"
        # The sheet is emitted from gen objects (docs/schematic-layout.md PR 6): gen is written, its primitive lines are
        # loaded back from the file, and `sheet_text`, the one writer, draws the sheet from what was loaded.
        gen = st.dir / GEN_FILE
        gen.write_text(gen_text(design, report, name))
        loaded = load_gen(gen.read_text())
        sch.write_text(sheet_text(report["_header"], loaded))
        # Lossless both ways: the emitted sheet decompiles to the very lines gen holds.
        back = gen_lines(decompile(sch.read_text())[1])
        held = gen_lines(loaded)
        if back != held:
            i = next((k for k, (a, b) in enumerate(zip(back, held)) if a != b), min(len(back), len(held)))
            return {"stage": "sch", "error": "sheet round trip"}, (
                f"schematic generator bug: schematic.kicad_sch does not decompile to schematic.gen.py's primitives "
                f"(primitive {i + 1}: gen {held[i] if i < len(held) else 'nothing'!r}, sheet {back[i] if i < len(back) else 'nothing'!r})"
            )
        step: dict = {"stage": "sch", "sch": str(sch), "readability": report.get("issues", []), "notes": report.get("notes", [])}

        # The two numbers the generator makes 0 by construction (docs/schematic-layout.md §2.6): a failure is a
        # generator bug, stated as the facts it is.
        broken = invariant_errors(report["_sheet"], report["_parts"])
        if broken:
            return step, "schematic generator invariant broken: " + "; ".join(broken[:6])
        step["vector"] = {k: v for k, v in report["readability"].items() if k != "detail" and not k.startswith("_")}
        try:
            fails = check_schematic(design, sch)
            step["netlist"] = "verified" if not fails else fails
            erc = check_erc(sch)
            step["erc"] = "clean" if not erc["errors"] else erc["errors"]
            step["erc_warnings"] = erc["warnings"]
            # The scored text collisions come from KiCad's own drawing of the sheet (§2.6), once per build.
            vec = kicad_vector(sch, report)
            step["vector"] = {k: v for k, v in vec.items() if k != "detail" and not k.startswith("_")}
            step["vector_detail"] = vec.get("detail", {})
        except KicadMissing as exc:
            vec = report["readability"]
            step["vector_detail"] = vec.get("detail", {})
            fails = []
            erc = {"errors": []}
            step["netlist"] = step["erc"] = f"unchecked: {exc}"
        except (RuntimeError, ValueError) as exc:
            # KiCad could not read the sheet pcbc drew (a net name it cannot hold got past the load
            # check): a refusal naming what KiCad said, never a traceback out of the build.
            return step, f"KiCad could not read the schematic pcbc drew: {str(exc)[-400:]}"
        _name_locked_off_paper(step, report)
        # Every resolved object, as schematic.core.py lines (docs/schematic-layout.md §4): written whether or not the sheet
        # passes, so a failing sheet's objects can be locked; stamped only with a sheet that passes.
        # The header now carries KiCad's vector; the primitive lines are the ones the sheet was emitted from.
        gen.write_text(gen_text(design, report, name, vector_line(step["vector"])))
        step["gen"] = str(gen)
        if fails:
            return step, "schematic netlist differs from board.py: " + "; ".join(fails)
        if erc["errors"]:
            return step, "schematic fails KiCad ERC: " + "; ".join(erc["errors"])
        if step["vector"].get("hard"):
            # §2.6 / PR 5: a hard readability number above 0 is a build error, on every sheet, stated as facts.
            facts = [f"{k}: {m}" for k, ms in (step.get("vector_detail") or {}).items() for m in ms]
            return step, f"schematic is not readable ({step['vector']['hard']} hard finding{'s' if step['vector']['hard'] != 1 else ''}): " + "; ".join(facts) + _applied_locks_fact(report) + _relation_locks_fact(design, report, facts, name=name)
    traced = st.fix(seen.record())
    _sch_neighbours(traced, layout, board, SCH_OWNS)
    _stamp_sch(layout, board, design, traced=traced, out_dir=st.dir)
    return step, None


def _applied_locks_fact(report: dict) -> str:
    """The locks of schematic.core.py the sheet applies (those that differ from the sheet laid out without them), and
    the hard count of that sheet: a finding a real move raises names the move even when it names another part
    (refute:lock 2026-10-09: buck's L1 locked near C_BOOT failed on `wire FB runs through 5V symbol at C_OUT2`)."""
    from .sch_core import SCH_CORE_FILE

    applied = report.get("_applied_locks") or []
    if not applied:
        return ""
    lines = ", ".join(f"{SCH_CORE_FILE}:{n} ({label})" for n, label in applied)
    n = int(report.get("_relaxed_hard") or 0)
    return f"; this sheet applies the locks at {lines}, which differ from the sheet laid out without them; laid out without them it has {n} hard finding{'s' if n != 1 else ''} (pcbc's text boxes)"


def _kicad_findings(design, name: str) -> tuple[int, list[str]]:
    """The hard count and hard findings of `design`'s sheet as the sch stage gates them: drawn the build's way (gen
    written, loaded back, `sheet_text`) into a temp directory and scored on KiCad's own SVG (`sch_score.kicad_vector`)."""
    import tempfile

    from .sch_emit import emit_from_design
    from .sch_gen import GEN_FILE, gen_text
    from .sch_prims import load_gen, sheet_text
    from .sch_score import kicad_vector

    rep: dict = {}
    emit_from_design(design, title=name, report=rep)
    with tempfile.TemporaryDirectory(prefix="pcbc-sch-without-") as td:
        gen = Path(td) / GEN_FILE
        gen.write_text(gen_text(design, rep, name))
        sch = Path(td) / "schematic.kicad_sch"
        sch.write_text(sheet_text(rep["_header"], load_gen(gen.read_text())))
        vec = kicad_vector(sch, rep)
    return int(vec.get("hard") or 0), [f"{k}: {m}" for k, ms in (vec.get("detail") or {}).items() for m in ms]


def _relation_locks_fact(design, report: dict, gated: list[str] | None = None, *, name: str = "") -> str:
    """The locks of schematic.core.py the hard findings come from: a relation line (an attach `to=`/`along=`/`below=` the
    auto-layout would not write, a region anchor's rotation or mirror) or a `SchNet` wire limit of a net a finding names,
    each one that, left out, takes one of the findings off the sheet (`sch_emit.relation_causes`). refute2:sch
    2026-10-17: c3_usb's core plus `SchPlace("R_EN", to="U1.3V3")` failed on `wire VBUS runs through GND symbol at U2`
    and named no line of the file.

    `gated`: the findings the build stopped on (KiCad's text boxes, `sch_score.kicad_vector`). Given, a line pcbc's text
    boxes name is named only when the sheet laid out without it, drawn and scored by KiCad the same way, has lost one
    of `gated` and has no more hard findings, and the fact says which of them it lost (round 3: the owner's DS2 named
    :4 `SchPlace("J2", mirror="y")` and :15 `SchPlace("C11", to="R8.2")`, which pcbc's boxes credited with a finding
    each while KiCad's drawing without either line has the same five)."""
    import copy
    import re

    from .sch_core import SCH_CORE_FILE
    from .sch_emit import relation_causes

    vec = report.get("readability") or {}
    facts = [f for ms in (vec.get("detail") or {}).values() for f in ms]
    nets = {m.group(1) for f in facts for m in [re.match(r"wire (\S+) ", f)] if m}
    found = relation_causes(design, facts, vec.get("_involved"), nets)
    if not found:
        return ""

    if gated is not None:
        gated_set = set(gated)
        by_line = {x.line: x for x in list(design.sch_places) + list(design.sch_nets) if getattr(x, "line", 0)}

        def kicad_without(lines) -> tuple[int, list[str]]:
            drop = {id(by_line[n]) for n in lines if n in by_line}
            run = copy.copy(design)
            run.sch_places = [x for x in design.sch_places if id(x) not in drop]
            run.sch_nets = [x for x in design.sch_nets if id(x) not in drop]
            try:
                hard, got = _kicad_findings(run, name)
            except ValueError:
                return -1, []
            return hard, [f for f in gated if f not in set(got)]

        blocked = report.get("hat_blocked") or {}

        def why(f: str) -> str:
            """A finding through a power symbol with no clean spot, with what each of its spots meets (`sch_emit._place_hat`)."""
            m = re.search(r"runs through (\S+ symbol at \S+)$", f)
            return f"{f} ({blocked[m.group(1)]})" if m and m.group(1) in blocked else f

        def lost_words(hard: int, gone: list[str]) -> str:
            return (f"laid out without it, KiCad's drawing of that sheet has {hard} hard finding{'s' if hard != 1 else ''}, "
                    f"and {'this one is' if len(gone) == 1 else 'these are'} gone: " + "; ".join(why(g) for g in gone))

        lines = [n for n, _f, _h, _g in found["lines"]]
        if found.get("together"):
            hard, gone = kicad_without(lines)
            if not gone or not 0 <= hard <= len(gated_set):
                return f"; laid out without the locks at {', '.join(f'{SCH_CORE_FILE}:{n}' for n in lines)} together, KiCad's drawing keeps every one of these findings"
            named = ", ".join(f"{SCH_CORE_FILE}:{n} ({form})" for n, form, _h, _g in found["lines"])
            return (f"; laid out without the locks at {named} together, KiCad's drawing of that sheet has {hard} hard finding{'s' if hard != 1 else ''}, "
                    f"and {'this one is' if len(gone) == 1 else 'these are'} gone: " + "; ".join(gone) + "; without any one of them alone none goes")
        parts, kept = [], []
        for n, form, _h, _g in found["lines"]:
            hard, gone = kicad_without([n])
            if gone and 0 <= hard <= len(gated_set):
                parts.append(f"{SCH_CORE_FILE}:{n} ({form}): {lost_words(hard, gone)}")
            else:
                kept.append(n)
        if not parts:
            return f"; laid out without each of the locks at {', '.join(f'{SCH_CORE_FILE}:{n}' for n in kept)} alone, KiCad's drawing keeps every one of these findings"
        return "; the findings come from the lock" + ("s" if len(parts) > 1 else "") + " at " + "; ".join(parts)

    def said(n: int, gone: int) -> str:
        of = found["of"]
        return (f"{gone} of the {of} hard finding{'s' if of != 1 else ''} pcbc's text boxes give {'is' if gone == 1 else 'are'} gone "
                f"(that sheet has {n} hard finding{'s' if n != 1 else ''})")

    if found.get("together"):
        lines = ", ".join(f"{SCH_CORE_FILE}:{n} ({form})" for n, form, _h, _g in found["lines"])
        _n, _f, h, g = found["lines"][0]
        return f"; laid out without the locks at {lines} together ({said(h, g)}), and without any one of them alone none goes"
    parts = [f"{SCH_CORE_FILE}:{n} ({form}): without it {said(h, g)}" for n, form, h, g in found["lines"]]
    return "; the findings come from the lock" + ("s" if len(parts) > 1 else "") + " at " + "; ".join(parts)


def _name_locked_off_paper(step: dict, report: dict) -> None:
    """A part posed by a `schematic.core.py` line that lands off the paper is that line's fact (docs/schematic-layout.md
    §5: the line, the paper and the distance outside); the score names the part, the paper and the distance."""
    from .sch_core import SCH_CORE_FILE

    lines = (step.get("vector_detail") or {}).get("parts_off_paper")
    posed = report.get("_applied_poses") or {}
    if lines:
        out = []
        for m in lines:
            ref = m.split("'s body", 1)[0]
            if ref in posed:
                m = f"{SCH_CORE_FILE}:{posed[ref]}: the at= of {ref}'s SchPlace puts it there: {m}"
            out.append(m)
        step["vector_detail"]["parts_off_paper"] = out
    layout = report.get("_layout")
    region_of = {m: r.name for r in layout.regions for m in r.members} if layout is not None else {}
    _name_applied_poses(step, posed, region_of)


def _name_applied_poses(step: dict, posed: dict, region_of: dict | None = None) -> None:
    """Every other hard finding and readability line that names a part posed by an applied `schematic.core.py` lock
    (one that differs from the layout without it: `sch_emit._settle`) names that line too (refute:split 2026-10-08: U1's
    gen pose copied over its anchor put U1 on R_EN and R_BOOT, and none of the 17 overlap facts named the line)."""
    import re

    from .sch_core import SCH_CORE_FILE

    if not posed:
        return

    region_of = region_of or {}

    def named(m: str) -> str:
        refs = [r for r in sorted(posed) if re.search(rf"(?<![\w.]){re.escape(r)}(?![\w])", m)]
        # A region's frame is drawn round its members: a finding that names the region names its posed members.
        regs = sorted({region_of[r] for r in posed if r in region_of and re.search(rf"\bregion {re.escape(region_of[r])}\b", m)})
        if m.startswith(f"{SCH_CORE_FILE}:") or not (refs or regs):
            return m
        facts = [f"{r} is posed by {SCH_CORE_FILE}:{posed[r]}" for r in refs]
        facts += [f"region {g} holds {r}, posed by {SCH_CORE_FILE}:{posed[r]}" for g in regs for r in sorted(posed) if region_of.get(r) == g and r not in refs]
        return m + " (" + "; ".join(facts) + ")"

    detail = step.get("vector_detail") or {}
    for k, ms in detail.items():
        detail[k] = [named(m) for m in ms]
    if isinstance(step.get("readability"), list):
        step["readability"] = [named(m) for m in step["readability"]]


def _stamp_place(layout: Path, board: Path, design, traced: dict | None = None, placed_dir: Path | None = None) -> None:
    """`layout/<name>/placed/inputs.json`, written only when the place stage **emitted** its board
    (`--upto place`, `pcbc pcb`): the hashes of `board.py`, its local modules and part files, of the
    place-only board and its `layout.gen.py`, and of the sidecars beside it. No later stage reads
    these files (the route stage places again, in memory); the stamp is so that a hand edit of the
    place-only board is stale, never reviewed as the build's."""
    now = _inputs(board, design)
    pdir = Path(placed_dir) if placed_dir is not None else layout / "placed"
    placed = pdir / "layout.kicad_pcb"
    _write_stamp(
        pdir / INPUTS,
        {
            "board": now["board"],
            "parts": now["parts"],
            "modules": now["modules"],
            "reads": now["reads"],
            "core": now["core"],
            "core_reads": now["core_reads"],
            "placed": _sha(placed),
            "gen": _sha(pdir / "layout.gen.py"),
            "sidecars": _sidecars(placed),
            "traced": traced,
        },
    )


def _stamp(layout: Path, board: Path, design=None, traced: dict | None = None, outline: dict | None = None,
           routed_dir: Path | None = None, out: Path | None = None) -> None:
    """`layout/<name>/inputs.json`: what the route stage consumed (`board.py`, `layout.core.py`, the
    part files, the local modules) and what it wrote (`layout.gen.py`, the emitted board after the
    copper gate's save and uuid pinning, and the sidecars beside it), by content, and what it was
    seen to read and run (`traced`, which carries the hash of pcbc's own code). A plain build compares
    every one of these."""
    now = _inputs(board, design)
    # `routed_dir`/`out`: the staged `routed/` and the stamp's place in the staging root (`Stage.record_path`), which
    # the commit moves in right after the directory it describes.
    routed = Path(routed_dir) if routed_dir is not None else layout / "routed"
    now["gen"] = _sha(routed / "layout.gen.py")
    now["routed"] = _sha(routed / "layout.kicad_pcb")
    now["sidecars"] = _sidecars(routed / "layout.kicad_pcb")
    now["traced"] = traced
    if outline:
        # The outline the route stage drew (O on a derived board): later stages read it here and on Edge.Cuts (B.4).
        now["outline"] = {"source": outline.get("source"), "rect": outline.get("rect")}
    _write_stamp(Path(out) if out is not None else layout / INPUTS, now)


def _sidecar_drift(pcb: Path, was: dict | None) -> str | None:
    """The first sidecar beside `pcb` that is not the bytes the stamp recorded, or None."""
    if not isinstance(was, dict):
        return "?"
    now = _sidecars(pcb)
    for name in sorted(set(was) | set(now)):
        if was.get(name) != now.get(name):
            return name
    return None


EMITTED = "emitted.json"


def _write_emitted(routed_dir: Path) -> None:
    """`routed/emitted.json`: the gen file and the board the route stage left, by content, written for every
    route that emitted one — finished or not. It is not a stamp (only `inputs.json` says a route is done);
    it is what review checks the gen file it shows against when the route stopped unfinished and wrote
    no stamp (2026-10-17)."""
    gen, pcb = Path(routed_dir) / "layout.gen.py", Path(routed_dir) / "layout.kicad_pcb"
    if gen.exists() or pcb.exists():
        _write_stamp(Path(routed_dir) / EMITTED, {"gen": _sha(gen), "routed": _sha(pcb)})


def _retire_fab_after_route(layout: Path, *, finished: bool, fab_follows: bool) -> None:
    """After a route is swapped in: the fab package goes to `.prev/fab` unless it may stand. It stands when the route
    finished and either this build's fab stage follows (that stage replaces it whole when it returns, and a fab killed
    or crashing leaves it as it was, stamp and all) or its stamp names the board just swapped in (it is still this
    board's package). A route refused or stopped unfinished retires it always: nothing of the last build stays where a
    plain build would call it done."""
    from .staging import retire

    if finished and fab_follows:
        return
    if finished:
        stamp = _read_stamp(layout / "fab" / INPUTS)
        if stamp is not None and stamp.get("routed") is not None and stamp.get("routed") == _sha(layout / "routed" / "layout.kicad_pcb"):
            return
    retire(layout / "fab")


def _unstamp(layout: Path) -> None:
    if (layout / INPUTS).exists():
        (layout / INPUTS).unlink()


def fab_outputs(layout: Path, fab_dir: Path | None = None) -> dict[str, str | None]:
    """Every file under `layout/<name>/fab/` but the stamp itself, by content, keyed by its path
    relative to `fab/`: the fab board, the Gerbers, the drill files and their maps, the BOM, the CPL,
    the DRC report, the notes and the report."""
    fab = Path(fab_dir) if fab_dir is not None else layout / "fab"
    if not fab.is_dir():
        return {}
    # Only the stamp itself, by its path: a file named `inputs.json` anywhere else under `fab/` is a
    # file in the package and is stamped like any other (fifth review: `fab/gerbers/inputs.json` shipped
    # unstamped).
    return {p.relative_to(fab).as_posix(): _sha(p) for p in sorted(fab.rglob("*")) if p.is_file() and p.relative_to(fab).as_posix() != INPUTS}


def _stamp_fab(layout: Path, traced: dict | None = None, fab_dir: Path | None = None) -> None:
    """`layout/<name>/fab/inputs.json`: the routed board the fab package was made from and every file
    the fab stage wrote (`fab_outputs`), by content, written when it succeeds. A fab board narrowed by
    hand, a deleted Gerber or drill file, is stale from fab, never "skipped: fab, ok" (third review
    A4/T4)."""
    fab = Path(fab_dir) if fab_dir is not None else layout / "fab"
    _write_stamp(fab / INPUTS, {"routed": _sha(layout / "routed" / "layout.kicad_pcb"), "outputs": fab_outputs(layout, fab), "traced": traced})


NEVER_EDITED = "it is build output, never edited"


def _load_drift(stamp: dict, board: Path, since: str, key: str = "reads", what: str = "board.py") -> str | None:
    """The first file loading `board.py` was seen to open (M2: `design.reads`) whose bytes are not the
    ones a stage's stamp recorded, as a stale reason; a stamp with no such record is an older pcbc's.
    Recorded files are re-hashed; the set is not compared, because a module Python has cached is not
    opened twice in one process, and a new input can only come from an edit to a recorded one. With
    `key="core_reads"`, the same for `layout.core.py`'s load."""
    reads = stamp.get(key)
    if not isinstance(reads, dict):
        return f"the {since} has no record of the files loading {what} read: it was made by an older pcbc"
    root = Path(board).resolve().parent
    for name, was in sorted(reads.items()):
        path = Path(name) if Path(name).is_absolute() else root / name
        if _trace_sha(str(path)) != was:
            return f"{name} changed since the {since} (a file loading {what} opened; {'deleted' if not path.exists() else 'edited'})"
    return None


def _core_drift(stamp: dict, board: Path, since: str) -> str | None:
    return _load_drift(stamp, board, since, key="core_reads", what="layout.core.py")


def _changed(was: dict | None, now: dict) -> list[str]:
    was = was or {}
    return sorted(k for k in set(was) | set(now) if was.get(k) != now.get(k))


def stale_reason(layout: Path, board: Path, design=None) -> tuple[str | None, str | None]:
    """(the last stage whose outputs are on disk **and were made from the sources on disk now, and
    are the bytes that stage wrote**, why the later ones are not).

    Every output a build writes is stamped by content in a record beside it, and any mismatch is
    stale **from the stage that wrote the file**, so exactly that stage and the later ones run again:

    - `schematic.inputs.json` (the sch stage): the sources it was drawn from and the schematic's
      bytes. Missing, drawn from another `board.py`, edited or deleted: stale from check (None).
    - `placed/inputs.json` (the place stage, only when it emitted — `--upto place`, `pcbc pcb`): the
      sources, the place-only board, its gen file and sidecars. Different: stale from sch.
    - `inputs.json` (the route stage): the sources, `layout.core.py`, and what the route wrote
      (`layout.gen.py`, the emitted board, its sidecars), with pcbc's own code hash in `traced`.
      Different: stale from place. The route stage reads no earlier stage's board (it places again,
      in memory), so the placed record is not asked of it.
    - `fab/inputs.json` (the fab stage): the emitted board and every file under `fab/`. Different:
      stale from route.
    """
    current = None
    if (layout / "fab" / INPUTS).exists():
        current = "fab"
    if current is None and (layout / "routed" / "layout.kicad_pcb").exists():
        current = "route"
    if current is None and (layout / "placed" / "layout.kicad_pcb").exists():
        current = "place"
    if current is None and (layout / SCH_INPUTS).exists():
        current = "sch"
    if board is None or current is None:
        return current, None
    now = _inputs(board, design)
    root = Path(board).resolve().parent
    sch = _read_stamp(layout / SCH_INPUTS)
    # The sch stage is a side branch (docs/schematic-layout.md §1.1): what only the sheet reads (schematic.core.py,
    # the sheet's own bytes) is `sch_reason`'s and redraws the sheet alone. What the board side reads too —
    # board.py, its modules, its part files, pcbc's own code — is stale from check, as it always was.
    if sch is None:
        other = _read_stamp(layout / INPUTS) or _read_stamp(layout / "placed" / INPUTS)
        if current == "sch" or other is None or other.get("board") != now["board"] or other.get("parts") != now["parts"] or (other.get("modules") or {}) != now["modules"]:
            return None, "the schematic has no record of the board.py it was drawn from (the sch stage has not run on this board, or its last run was refused; `pcbc pcb` places without drawing it)"
    else:
        if sch.get("board") != now["board"] or sch.get("parts") != now["parts"] or (sch.get("modules") or {}) != now["modules"]:
            return None, "board.py, a module it imports or a part file changed since the schematic was drawn"
        why = _load_drift(sch, board, "schematic was drawn") or trace_drift(sch.get("traced"), root, "sch")
        if why:
            return None, why
    if current == "sch":
        return current, None
    if current == "place":
        placed = _read_stamp(layout / "placed" / INPUTS)
        placed_pcb = layout / "placed" / "layout.kicad_pcb"
        if placed is None:
            return "sch", "the placed board has no record of the board.py it was placed from"
        if placed.get("board") != now["board"]:
            return "sch", "board.py changed since the board was placed"
        if placed.get("core") != now["core"]:
            return "sch", "layout.core.py changed since the board was placed"
        if placed.get("parts") != now["parts"]:
            return "sch", f"a part file changed since the board was placed ({', '.join(_changed(placed.get('parts'), now['parts'])[:3])})"
        if (placed.get("modules") or {}) != now["modules"]:
            return "sch", f"a module board.py imports changed since the board was placed ({', '.join(_changed(placed.get('modules'), now['modules'])[:3])})"
        if placed.get("placed") != _sha(placed_pcb):
            return "sch", f"placed/layout.kicad_pcb is not the board the place stage wrote (edited or deleted): {NEVER_EDITED}"
        if placed.get("gen") != _sha(layout / "placed" / "layout.gen.py"):
            return "sch", f"placed/layout.gen.py is not the file the place stage wrote (edited or deleted): {NEVER_EDITED}"
        drift = _sidecar_drift(placed_pcb, placed.get("sidecars"))
        if drift:
            return "sch", f"placed/{drift} is not the file the place stage wrote (edited or deleted): {NEVER_EDITED}"
        why = _load_drift(placed, board, "board was placed") or _core_drift(placed, board, "board was placed") or trace_drift(placed.get("traced"), root, "place")
        if why:
            return "sch", why
        return current, None
    stamp = _read_stamp(layout / INPUTS)
    routed = layout / "routed"
    why = None
    if stamp is None:
        why = "the routed board has no record of what it was routed from"
    elif stamp.get("core") != now["core"]:
        why = "layout.core.py changed since the route"
    elif stamp.get("board") != now["board"] or stamp.get("parts") != now["parts"] or (stamp.get("modules") or {}) != now["modules"]:
        why = "board.py, a module it imports or a part file changed since the route"
    elif stamp.get("gen") != _sha(routed / "layout.gen.py"):
        why = f"layout.gen.py is not the file the route wrote (edited or deleted): {NEVER_EDITED}"
    elif stamp.get("routed") != _sha(routed / "layout.kicad_pcb"):
        why = f"routed/layout.kicad_pcb is not the board the gates judged (edited or deleted since the route): {NEVER_EDITED}"
    elif "sidecars" not in stamp:
        why = "the routed board has no record of its sidecars: it was routed by an older pcbc"
    else:
        drift = _sidecar_drift(routed / "layout.kicad_pcb", stamp.get("sidecars"))
        if drift:
            why = f"routed/{drift} is not the file the route stage wrote (edited or deleted): {NEVER_EDITED}"
        else:
            why = _load_drift(stamp, board, "route") or _core_drift(stamp, board, "route") or trace_drift(stamp.get("traced"), root, "route")
    if why:
        return "place", why
    if current == "fab":
        stamp = _read_stamp(layout / "fab" / INPUTS)
        if stamp is None or "outputs" not in stamp:
            return "route", "the fab package has no record of what it was made from"
        if stamp.get("routed") != _sha(layout / "routed" / "layout.kicad_pcb"):
            return "route", "the routed board changed since the fab package was made"
        now_out = fab_outputs(layout)
        was = stamp["outputs"]
        moved = sorted(k for k in set(was) | set(now_out) if was.get(k) != now_out.get(k))
        if moved:
            return "route", f"fab/{moved[0]} is not the file the fab stage wrote (edited or deleted{', and ' + str(len(moved) - 1) + ' more' if len(moved) > 1 else ''}): {NEVER_EDITED}"
        why = trace_drift(stamp.get("traced"), root, "fab")
        if why:
            return "route", why
    return current, None


def _done(layout: Path, board: Path | None = None, design=None) -> str | None:
    """`stale_reason`'s stage alone."""
    return stale_reason(layout, board, design)[0]


def planned(current: str | None, *, upto: str, force: bool) -> list[str]:
    end = STAGES.index(upto)
    if force or current is None:
        start = 0
    else:
        start = STAGES.index(current) + 1 if current in STAGES else 0
    if start > end:
        return []
    return list(STAGES[start : end + 1])


def _core_pour_blame(objs, fails: list[str]) -> str:
    """The core `Pour` lines a failed plane gate is judging, named, with the move: a gate that fails on
    a net and layer a core line locked is about that line (fifth review: a minimal core GND pour on
    c3_usb was refused as "the via ... has 7/17 of its ring inside the GND plane" naming no line)."""
    if not objs:
        return ""
    text = " ".join(fails)
    hits = []
    for c in objs.get("copper", ()):
        if c.source != "core" or c.kind != "pour" or c.keepout is not None or not c.net:
            continue
        lays = c.layers or ((c.layer,) if c.layer else ())
        if c.net in text and any(la in text for la in lays):
            hits.append(f"{c.where or c.id} (Pour {c.net!r} on {', '.join(lays)})")
    if not hits:
        return ""
    return f" — this is the plane {', '.join(hits)} locks: the gate judges the locked pour as written, and its outline or fields are not the ones the build draws"


def _place_outline(placement) -> dict | None:
    """The place stage's outline record (B.4): the declared one, or the placement-only fit of a derived board."""
    from .outline import line

    job = placement.job
    if placement.error or job.outline is None:
        return None
    if job.derived is None:
        return {"source": "declared", "rect": list(job.outline), "line": line(None, job.outline, {}, source="declared", decl_line=job.outline_line)}
    d = job.derived
    return {"source": "derived", "rect": list(d.fit), "R": list(d.R), "sides": d.sides, "line": line(d, d.fit, d.sides, placement_only=True), "A": d.A, "m": d.m}


def place_stage(design, board: Path, layout: Path, *, name: str, emit: bool, out_dir: Path | None = None) -> tuple[dict, object, str | None]:
    """The place stage: `place_native.place` in memory, the place-only board checked in memory. With
    `emit` (`--upto place`, `pcbc pcb`) it is also **emitted** — `placed/layout.gen.py` and
    `placed/layout.kicad_pcb`, written by the same `emit_board` the route stage uses — and stamped; no
    later stage reads them. `out_dir` is where they are written: the staged `placed/` (`staging.Stage`),
    which the caller swaps in when this returns. Nothing here removes the canonical `placed/`: a full
    build leaves it standing until its route is swapped in (2026-10-17: the waist board's build 29 removed
    it at the start and was killed hours later with nothing). Returns (the step record, the placement,
    the error or None)."""
    from .check import check_text
    from .place_native import emitted_text, place

    placed_dir = Path(out_dir) if out_dir is not None else layout / "placed"
    placement = place(design, name=name, base=layout / "routed")
    step: dict = {
        "stage": "place",
        "outline": _place_outline(placement),
        "layout": placement.report,
        "notes": placement.notes,
        "poses": {p.ref: {"at": list(p.at), "rot": p.rot} for p in placement.poses},
        "applied": placement.applied,
        "error": placement.error,
    }
    if placement.error:
        return step, placement, placement.error
    text = emitted_text(design, placement, name=name)
    fails = check_text(placement.job, text)
    step["check"] = fails
    if fails:
        step["error"] = "check: " + "; ".join(fails)
        return step, placement, step["error"]
    if emit:
        from . import trace
        from .gen import assign_ids, write_gen
        from .layout_emit import stamp
        from .project import write_sidecars

        placed_dir.mkdir(parents=True, exist_ok=True)
        copper = stamp(design, placement.copper)
        graphics = [*placement.graphics, *placement.marks]
        assign_ids(copper, set(), graphics)
        from .gen import outline_header

        write_gen(placed_dir / "layout.gen.py", placement.poses, copper, board=name, graphics=graphics, outline=outline_header(placement.job.outline_source, placement.job.outline_line))
        pcb = placed_dir / "layout.kicad_pcb"
        from .layout_emit import emit_board

        trace.mark("emit")
        write_sidecars(design, placement.job, pcb, name=name)
        pcb.write_text(emit_board(placement.text, placement.poses, copper, graphics, design=design, board=name))
        step["pcb"] = str(pcb)
        step["gen"] = str(placed_dir / "layout.gen.py")
    if placement.refusal:
        # docs/direction.md §4c: a part whose orientation matters with no mark the fab can read; §5d: a part off the 0.05 mm
        # grid. The place-only board is still written (`--upto place`, `pcbc pcb`: the facts name what is on it), never
        # stamped.
        step["error"] = placement.refusal
        return step, placement, step["error"]
    return step, placement, None


def pcb_job(board: Path) -> dict:
    """The copper inner loop: check, place, emit the place-only board; the layout report as moves. No
    schematic, no routing."""
    from . import progress
    from .pcb_place import validate

    progress.note("place")
    board = Path(board).resolve()
    design = load_board(board)
    layout = layout_dir(board)
    name = board.stem
    result: dict = {"board": str(board), "layout": str(layout), "error": None}
    check_notes: list[str] = []
    fails = check_design(design, pcb=True, notes=check_notes) + validate(design)
    result["check"] = fails
    result["check_notes"] = check_notes
    if fails:
        result["error"] = "; ".join(fails)
        return result
    job = compile_design(design)
    result["constraints"] = job.constraints.to_dict() if job.constraints is not None else None
    result["rules"] = rules_summary(job)
    from .staging import Stage

    # Staged (`staging.Stage`): the last good `placed/` stays until this placement is written whole.
    with Stage(layout / "placed") as st:
        st.keep(result)
        with tracing("place", board.parent) as place_seen:
            step, _placement, err = place_stage(design, board, layout, name=name, emit=True, out_dir=st.dir)
        st.keep(step)
        if not err:
            st.fix_files()
            _stamp_place(layout, board, design, traced=st.fix(place_seen.record()), placed_dir=st.dir)
    result["placed"] = str(layout / "placed" / "layout.kicad_pcb")
    result["layout_report"] = step.get("layout", [])
    result["layout_notes"] = step.get("notes", [])
    result["poses"] = step.get("poses", {})
    result["applied"] = step.get("applied")
    result["outline"] = step.get("outline")
    if err:
        result["error"] = err
    return result


def _dangling_core_move(text_: str, kind: str, lines, ends) -> str:
    """KiCad's `track_dangling` / `via_dangling` on a core line, worded from the route stage's own
    record of that line's free ends (`route_native.core_end_states`), never from the absence of a note:

    - `unfinished`: the net is unfinished and this end is one of its missing links — a consequence of
      the net's errors, not a fault of the line;
    - `nothing`: a spur — nothing is left for the end to join, and KiCad calls an open end dangling;
    - `failed`: the router searched and found no path (its note is quoted);
    - `joined` / `lost` / no record: the stage says it joined the end (or found it joined), and KiCad
      finds it open: a pcbc bug, not a board move."""
    mine = [e for e in ends if e.get("line") in lines]
    what = "core via" if kind == "via_dangling" else "core track"
    states = {e["state"] for e in mine}
    if "unfinished" in states:
        nets = sorted({e["net"] for e in mine if e["state"] == "unfinished"})
        at = "; ".join(e["owner"] for e in mine if e["state"] == "unfinished")
        return f"{text_} — this {what}'s free end ({at}) is one of the links the unfinished net {', '.join(nets)} still misses (the errors above); the line is not at fault"
    if "failed" in states:
        said = "; ".join(e["why"] for e in mine if e["state"] == "failed")
        return f"{text_} — the router could not join this {what}'s free end ({said})"
    if "nothing" in states:
        spur = [e for e in mine if e["state"] == "nothing"]
        at = "; ".join(f"({e['at'][0]:g},{e['at'][1]:g})" for e in spur)
        net = spur[0]["net"]
        return (
            f"{text_} — a spur: this {what}'s free end at {at} has nothing left to join (every {net} pad and via it could reach "
            f"is already joined by the lock's own copper), and KiCad calls an open end dangling"
        )
    if "lost" in states:
        return f"{text_} — the route stage joined this {what}'s free end and a later step (relax or prune) left it open (a pcbc defect)"
    if mine:
        return f"{text_} — the route stage records this {what}'s free end joined and KiCad finds it open (a pcbc defect)"
    return f"{text_} — the route stage found no free end on this {what} (every end touched copper of its net) and KiCad finds one open (a pcbc defect)"


def drc_counts(by_type: dict) -> dict:
    """KiCad's DRC on the emitted board as counts: {"errors": {type: n}, "warnings": {type: n}, "unconnected": n}
    (`netcheck._by_type`'s keys are `severity:type`, and `unconnected` for the ratsnest)."""
    out: dict = {"errors": {}, "warnings": {}, "unconnected": int(by_type.get("unconnected") or 0)}
    for k, n in sorted(by_type.items()):
        sev, _, kind = k.partition(":")
        if sev == "error":
            out["errors"][kind] = n
        elif sev == "warning":
            out["warnings"][kind] = n
    return out


def drc_line(c: dict) -> str:
    """`drc_counts` as one sentence for the build's error."""
    errs = ", ".join(f"{n} {k}" for k, n in c["errors"].items()) or "none"
    warn = sum(c["warnings"].values())
    return f"KiCad DRC on the emitted board (every routed link of every net, the open nets' included): errors {errs}; {c['unconnected']} unconnected item(s); {warn} warning(s)"


def _unconnected_nets(gate: dict) -> list[str]:
    return list(gate.get("unconnected_nets") or [])


def _refused_at_load(board: Path, msg: str, *, clear: bool = False) -> dict:
    """The build's result when loading `board.py` (or its `layout.core.py`) refuses: the refusal with its line. The
    review pages are of a board this source no longer builds, so they go to `.prev/review/` (`staging.retire_review`;
    r5b refute: they still said "fresh through fab"), and the result says so; with `clear` (a refused layout.core.py)
    the place, route and fab outputs go to `.prev/` too (`_clear_built`)."""
    from .staging import retire_review

    layout = layout_dir(board)
    out = {"board": str(board), "layout": str(layout), "plan": [], "steps": [{"stage": "check", "fails": [msg]}], "error": msg}
    prev = retire_review(layout)
    if prev is not None:
        out["review_retired"] = str(prev)
    if clear:
        _clear_built(layout)
    return out


def _clear_built(layout: Path) -> None:
    """The place, route and fab outputs and their stamps: what a refused source must not leave standing.
    Each is moved to `.prev/` (`staging.retire`), the fallback, never deleted."""
    from .staging import retire

    retire(layout / "routed", record=layout / INPUTS)
    for sub in ("placed", "fab"):
        retire(layout / sub)


class _Clock:
    """CPU and wall time per build stage (2026-10-16: the waist board's builds ran 1-12 h and nothing recorded
    where). `start(name)` closes the stage before it; `close` stamps every step of the result with its own
    numbers: `cpu_s` (this process), `wall_s`, `child_cpu_s` (kicad-cli and every other subprocess)."""

    def __init__(self) -> None:
        self.rows: dict[str, list[float]] = {}
        self.cur: str | None = None
        self.at = self._now()

    @staticmethod
    def _now() -> tuple[float, float, float]:
        import os

        t = os.times()
        return (time.process_time(), time.monotonic(), t.children_user + t.children_system)

    def start(self, name: str | None) -> None:
        from . import progress

        now = self._now()
        if self.cur is not None:
            row = self.rows.setdefault(self.cur, [0.0, 0.0, 0.0])
            for k in range(3):
                row[k] += now[k] - self.at[k]
        self.cur, self.at = name, now
        if name is not None:
            progress.note(name)

    def close(self, result: dict) -> dict:
        self.start(None)
        rec = {k: {"cpu_s": round(v[0], 3), "wall_s": round(v[1], 3), "child_cpu_s": round(v[2], 3)} for k, v in self.rows.items()}
        for step in result.get("steps") or ():
            st = step.get("stage")
            mine = [k for k in rec if k == st or k.startswith(f"{st}:")]
            if mine:
                step["time"] = {k: rec[k] for k in mine}
        result["time"] = {
            "cpu_s": round(sum(v[0] for v in self.rows.values()), 3),
            "wall_s": round(sum(v[1] for v in self.rows.values()), 3),
            "child_cpu_s": round(sum(v[2] for v in self.rows.values()), 3),
        }
        return result


def route_verdict(design, routed: Path, step: dict, entry: dict, *, name: str, objs=None, placed_text=None, clock=None, complete: bool = False) -> dict:
    """The route stage's verdict on the board `layout_job` emitted at `routed`: KiCad's fill and DRC (`check_copper`:
    the netlist against board.py's, DRC items by type, unconnected items by net), the emitted board against the layout
    Python it was written from, the router's open links against KiCad's, the plane gate (D.5) on the filled board,
    the copper census and every text gate (`text_gates`: path physics, thermal lands, pour joints, ...). One function,
    so the build and `pcbc tool commit` judge a board alike (docs/ai-tools.md §13: the commit's verdict is the build's).

    `step` is `layout_job`'s record, `entry` the route step being written (updated, and returned as `out["entry"]`).
    Returns {"entry", "error" (the build's error, or None); with nets open "unrouted", "errors", "moves", "drc"; and
    "gate_fails" [(head, fails)] and "copper_fails" (KiCad's and the build's own checks) once the gates ran}. With
    `complete` every gate runs even where the build stops at the plane gate's error (the tool compares them all); the
    error is the same."""
    from .layout_job import roles_doc

    mark = clock.start if clock is not None else (lambda _name: None)
    out: dict = {"error": None}

    def done(e: dict) -> dict:
        out["entry"] = e
        return out

    unrouted = sorted(step.get("unrouted") or [])
    core_where = {}
    if objs is not None:
        from .layout_emit import uuid_of

        core_where = {uuid_of(o, name): o.where for o in [*objs["copper"], *objs["graphics"]] if o.source == "core" and o.where}
    try:
        # M3: the gates judge the fixed point of KiCad's fill — one fill here, then the refill
        # `check_copper` makes — so fab's refill of the board it is handed comes back vertex for
        # vertex, and fab compares it exactly (`fab.fab_board_diff`).
        mark("route:kicad gate")
        kicad_drc(routed, refill=True)
        gate = check_copper(design, routed)
        # "verified" is KiCad's word and only this line may write it: DRC and the netlist on the
        # emitted board. `layout_check` (run inside `layout_job`) is a property check and never is.
        entry["drc_warnings"] = gate["drc_warnings"]
        entry["drc_by_type"] = gate.get("by_type")
        # KiCad's DRC counts are a fact of every build that reached the arbiter, whichever way it
        # then stops (the second refutation round: a plane split by a rule area and a net KiCad
        # found open that the router called routed both returned with no counts).
        out["drc"] = drc_counts(entry["drc_by_type"] or {})
        entry["geometry"] = gate.get("geometry")
        entry["soft"] = gate.get("soft")
        entry["rules"] = gate.get("rules")
        from .sexp import pin_all_uuids

        # KiCad's save invented ids. Every layout object keeps the uuid its Python object says;
        # the rest — pads, fields — are re-pinned by position.
        mine = frozenset(step.get("copper_uuids") or ())
        routed.write_text(pin_all_uuids(routed.read_text(), name, "routed", keep=mine))
        fails = list(gate["fails"])
        # The emitted board, as KiCad saved it, must still be the Python it was written from,
        # field for field: without this a line of `layout.gen.py` could change between emit and
        # the Gerbers and the build would call the result verified.
        if objs is not None:
            from .gen import decompile
            from .layout_job import diff_objects

            back = decompile(routed.read_text())
            ids = {uuid_of(o, name): o.id for o in [*objs["copper"], *objs["graphics"]]}
            for o in [*back.copper, *back.graphics]:
                o.id = ids.get(o.uuid, o.uuid)
            for g in back.graphics:
                if "members" in g.f:
                    g.f["members"] = tuple(ids.get(m, m) for m in g.f["members"])
            from dataclasses import replace as _replace

            from .layout_emit import own_uuids
            from .model import Graphic

            want = [_replace(c, uuid=uuid_of(c, name)) for c in objs["copper"]] + [Graphic(g.kind, g.id, own_uuids(g, name), g.source, g.comment, g.where) for g in objs["graphics"]]
            drift = diff_objects(want, [*back.copper, *back.graphics], what="the board KiCad saved")
            drift += diff_objects(objs["poses"], back.poses, what="the board KiCad saved (pose)")
            if drift:
                fails.append("the emitted board is not the layout Python it was written from: " + "; ".join(drift[:6]))
        # The grid rules (owner, 2026-10-17), asked of the board KiCad saved: every footprint origin on the 0.05 mm
        # grid in 90 deg steps, every track segment exactly 0, 45 or 90 degrees, and every entry into a pad of the
        # segment's net straight along a pad axis through the pad's centre. One failure per footprint or segment,
        # naming its line (`route_grid.board_grid_failures`), open nets or not.
        from .route_grid import board_grid_failures

        where_by_uuid = {uuid_of(o, name): o.where for o in (objs or {}).get("copper", ()) if o.where} if objs is not None else {}
        grid_fails = board_grid_failures(routed.read_text(), where_of=where_by_uuid.get, specs=getattr(design, "places", ()))
        entry["grid"] = {
            "failures": len(grid_fails),
            "origin": sum(1 for f in grid_fails if "placement grid" in f or "no multiple of 90" in f),
            "off_angle": sum(1 for f in grid_fails if " deg off " in f),
            "pad_entry": sum(1 for f in grid_fails if " enters pad " in f),
        }
        fails += grid_fails
        if placed_text is not None:
            # ... and nothing but the layout objects: every footprint and pad, the setup, the
            # layers and the nets as KiCad saved the placed board (the second review's m5).
            moved_nodes = non_layout_diff(_placed_as_kicad_saves(placed_text), routed.read_text())
            if moved_nodes:
                fails.append("the emitted board differs from the placed board outside the layout objects (a footprint, a pad, a board setting): " + "; ".join(moved_nodes[:4]))
        item_lines: dict[int, list[str]] = {}
        if core_where:
            # A failure on an object a core line wrote names that line (KiCad reports the uuid).
            # KiCad reports an item inside a rule area by the item alone, so a core rule area is
            # named by where the item is.
            from .layout_check import _inside
            from .layout_prims import flat_points

            areas = [c for c in objs["copper"] if c.source == "core" and c.kind == "pour" and c.keepout is not None and c.where]
            by_uuid = {uuid_of(c, name): c for c in objs["copper"]}

            def samples(c) -> list:
                if c.kind == "via" and c.at:
                    return [c.at]
                pts = [p for p in (c.a, c.mid, c.b) if p is not None]
                out = []
                for (x0, y0), (x1, y1) in zip(pts, pts[1:]):
                    n = max(1, int(((x1 - x0) ** 2 + (y1 - y0) ** 2) ** 0.5 / 0.05))
                    out += [(x0 + (x1 - x0) * k / n, y0 + (y1 - y0) * k / n) for k in range(n + 1)]
                return out or list(item.get("pos") or ())

            open_ends: list[str] = []
            for item in gate.get("fail_items") or ():
                lines = {core_where[u] for u in item["uuids"] if u in core_where}
                if lines and item.get("type") == "unconnected" and item.get("net") in unrouted:
                    # docs/direction.md §7b: KiCad's ratsnest line of a net the router left open is that
                    # link's "not routed" fact (its error is above, and the router's count of open links
                    # is held to KiCad's below), not a fault of the locked line it happens to end on.
                    open_ends.append(
                        f"{', '.join(sorted(lines))}: {item['text']} — an end of an open link of the unfinished net "
                        f"{item['net']} (the errors above); the line is not at fault"
                    )
                    continue
                if item.get("type") == "items_not_allowed":
                    hit = [by_uuid[u] for u in item["uuids"] if u in by_uuid]
                    lines |= {f"{a.where} (rule area{' ' + repr(a.name) if a.name else ''})" for a in areas for c in hit if any(_inside(pt, flat_points(a.points)) for pt in samples(c))}
                if lines:
                    fails.append(f"{', '.join(sorted(lines))}: {item['text']}")
            # Every other DRC item KiCad reported on a core object — a warning included — names
            # the line as a note; a core via or track that KiCad finds dangling joins nothing,
            # and that is a finding with a move.
            core_notes: list[str] = []
            for k, item in enumerate(gate.get("items") or ()):
                lines = {core_where[u] for u in item["uuids"] if u in core_where}
                item_lines[k] = sorted(lines)
                if item.get("severity") == "error":
                    continue  # already a failure above, with its line
                if not lines:
                    continue
                text_ = f"{', '.join(sorted(lines))}: {item['text']}"
                if item.get("type") in ("via_dangling", "track_dangling"):
                    fails.append(_dangling_core_move(text_, item.get("type"), lines, (step.get("route_stats") or {}).get("core_ends") or ()))
                else:
                    core_notes.append(text_)
            entry["core_drc_notes"] = open_ends + core_notes
        # Every DRC item KiCad reported, by what it is (`netcheck._item`'s identity: severity, type, the items it
        # names by description and position) and the core lines whose objects it names: what a commit compares item by
        # item, so a new item on its own lines is not hidden by one that went elsewhere (ai-tools round 6's checker,
        # S1buck: track_angle 2 before and after, the two at 97 degrees on generated SW copper gone and two new
        # 90 degree corners on the commit's EN lines). Kept beside the build record (`out`), not in it.
        out["drc_items"] = [{"id": item.get("identity") or item["text"], "severity": item.get("severity"), "type": item.get("type"), "lines": item_lines.get(k, []), "text": item["text"]} for k, item in enumerate(gate.get("items") or ())]
        # The router's open nets against KiCad's: a net KiCad calls open that the router called
        # done is a router bug, never a move (docs/native-plan.md §3.6). The unconnected items
        # of the nets the router reported are the moves already in hand, not a second failure.
        kicad_open = _unconnected_nets(gate)
        entry["unconnected_nets"] = kicad_open
        surprise = sorted(set(kicad_open) - set(unrouted))
        if surprise:
            # A core line on such a net is the author's copper the router had to route around
            # or to: name it first (the refuters: a stranded lock was blamed on the router alone).
            held = sorted({o.where for o in (objs or {}).get("copper", ()) if o.source == "core" and o.where and o.net in surprise})
            if held:
                fails.append(f"KiCad reports {', '.join(surprise)} unconnected and the router reported them routed; core lines on them: {', '.join(held)}")
            else:
                fails.append(f"KiCad reports {', '.join(surprise)} unconnected and the router reported them routed, with no core line on them (a pcbc router defect)")
        # ... and count for count: the router's own open links per net on the copper it handed
        # on (`route_native.open_links`, per pad block, as KiCad's ratsnest counts), against
        # KiCad's unconnected items per net. Equal on every net, routed or not, or the router's
        # model of connectivity is not KiCad's (the third refutation round: nine pad-`49` blocks
        # counted as one terminal).
        claim = {n: k for n, k in ((step.get("route_stats") or {}).get("open_links") or {}).items() if k}
        counted = dict(gate.get("unconnected_by_net") or {})
        entry["open_links"] = {"router": dict(sorted(claim.items())), "kicad": counted}
        differ = sorted(n for n in set(claim) | set(counted) if claim.get(n, 0) != counted.get(n, 0) and n not in surprise)
        if differ:
            fails.append(
                "the router's count of open links is not KiCad's: "
                + "; ".join(f"{n}: the router's copper leaves {claim.get(n, 0)}, KiCad counts {counted.get(n, 0)}" for n in differ)
                + " — the router's model of what joins what is not KiCad's: this is a pcbc bug, not a board move"
            )
        if unrouted:
            fails = [f for f in fails if not (gate.get("unconnected") and f.startswith(f"{gate['unconnected']} unconnected item"))]
            # The canary is a length rule on one net: when the router left that net open there is
            # no track for it to measure, and its silence says nothing about the rule file.
            canary = (compile_design(design).constraints or None) and compile_design(design).constraints.canary_net
            if canary in unrouted:
                fails = [f for f in fails if "the canary rule did not fire" not in f]
                entry["canary"] = f"not measured: the canary net {canary} is unrouted"
            entry["router_open_kicad_closed"] = sorted(set(unrouted) - set(kicad_open))
        gate = {**gate, "ok": not fails, "fails": fails}
        entry["copper"] = ("verified" if gate["ok"] else gate["fails"]) if not unrouted else (gate["fails"] or f"not verified: {len(unrouted)} net(s) unrouted")
        # The pieces pcbc wrote, and their roles, read off the emitted board's groups with the
        # geometry the board has.
        doc = roles_doc(routed.read_text(), step.get("refusals") or ())
        # D.5 on the board the arbiter itself refilled and saved.
        entry["planes"] = _plane_gate(routed.read_text(), doc, design)
        if entry["planes"]["fails"] and not unrouted:
            # With nets open the plane failure joins the other gates' findings below (`also`), so the
            # board's DRC counts are still reported beside the open links.
            out["error"] = "the planes the taps weld to: " + "; ".join(entry["planes"]["fails"]) + _core_pour_blame(objs, entry["planes"]["fails"]) + "\n" + drc_line(out["drc"])
            if not complete:
                return done(entry)
    except KicadMissing as exc:
        # KiCad is the arbiter: the router needs no KiCad and the board is emitted, but nothing
        # judged it, so the route stage is not done (no stamp) and nothing is called verified.
        entry["copper"] = f"unchecked: {exc}"
        out["error"] = f"kicad-cli is missing ({exc}): the emitted board was written and nothing judged it; install KiCad 10 and rebuild"
        out["kicad_missing"] = True
        return done(entry)
    final_text = routed.read_text()
    mark("route:gates")
    entry["_design"] = design
    entry = emitted_copper_bar(entry, final_text, doc)
    # Finding 16's census, asked of the emitted board (it was asked of the router's text).
    from .route_verify import same_net_slots

    cs_ = compile_design(design).constraints
    entry["same_net_slots"] = same_net_slots(final_text, cs_.stackup.clearance_min) if cs_ is not None else []
    # The board's own `components/` (as fab finds it, the first directory above the board that has one): the CPL gate's
    # JLC footprints.
    roots = [p / "components" for p in Path(routed).resolve().parents if (p / "components").is_dir()][:1]
    gates, gate_fails = text_gates(final_text, design, doc, cs_, notes=step.get("notes") or (), unrouted=unrouted, planes_fails=entry["planes"]["fails"], roots=roots)
    entry.update(gates)
    # docs/direction.md §0.4c: each declared Loop() and each decap loop's inductance on the emitted, filled board: an
    # upper bound in nH, or the fact that stands in for it (`loop_measure`). Measured, never a gate: the budget it will
    # be held to (a rail's ripple over its di/dt) has no input in board.py yet.
    from .loop_measure import measure_loops

    entry["loop_inductance"] = [r.to_dict() for r in measure_loops(final_text, design, cs_)]
    out["gate_fails"] = [(head, list(fl)) for head, fl in gate_fails]
    out["copper_fails"] = list(gate.get("fails") or [])
    if out["error"]:
        return done(entry)  # the plane gate's, kept (a `complete` verdict ran every gate after it)
    if not unrouted:
        for head, fl in gate_fails:
            if fl:
                out["error"] = head + "; ".join(fl)
                return done(entry)
    if unrouted:
        # Every gate ran on what was emitted (P0); the board is not finished, so there is no
        # stamp and no fab. The gates that would have failed are reported beside the moves.
        also = [head + "; ".join(fl) for head, fl in gate_fails if fl] + [f for f in gate.get("fails") or []]
        out["unrouted"] = unrouted
        # `errors` is the name (docs/direction.md §7b); `moves` is kept, the same list, for the
        # tools and tests that read the older key.
        out["errors"] = out["moves"] = step.get("moves") or []
        # KiCad's DRC ran on the emitted board all the same: its counts are a fact of this build,
        # reported with the open links (fab still refuses the board: no stamp, no package).
        out["drc"] = drc_counts(entry.get("drc_by_type") or {})
        out["error"] = (
            "unrouted: " + "; ".join(unrouted) + "\n" + "\n".join(step.get("moves") or [])
            + "\n" + drc_line(out["drc"])
            + ("".join(f"\n  also: {a}" for a in also) if also else "")
        )
        return done(entry)
    if not gate["ok"]:
        out["error"] = "copper is not board.py's netlist, or fails KiCad DRC: " + "; ".join(gate["fails"]) + "\n" + drc_line(out["drc"])
    return done(entry)


def build_job(
    board: Path,
    *,
    upto: str = "fab",
    force: bool = False,
) -> dict:
    """See `_build_job`; this records each stage's CPU and wall time on its step (`_Clock`)."""
    clock = _Clock()
    try:
        result = _build_job(board, upto=upto, force=force, clock=clock)
    finally:
        clock.start(None)
    return clock.close(result)


def _build_job(
    board: Path,
    *,
    upto: str = "fab",
    force: bool = False,
    clock: _Clock,
) -> dict:
    clock.start("load")
    board = Path(board).resolve()
    if upto not in STAGES:
        raise ValueError(f"upto must be one of {STAGES}")
    try:
        design = load_board(board)
    except ValueError as exc:
        # A board.py line refused at load (a net name KiCad cannot hold, ...): a refusal, returned with
        # its line like every other, never a traceback out of the build.
        from .language import _at_board_line

        msg = _at_board_line(exc, Path(board).resolve())
        # A refused layout.core.py leaves nothing of the last build standing where a plain build would call it done
        # (fourth review, finding 9): the core file now runs with board.py (docs/board-outline.md A.2), so its
        # refusal comes here, before the route stage that used to clear these (`_refused_at_load`, `clear`).
        return _refused_at_load(board, msg, clear="layout.core.py" in msg)
    except TypeError as exc:
        # A keyword a constructor does not take (`NetReq(amps=)`, docs/physics-subjects.md E1): the same
        # statement `pcbc check` prints, with its line.
        from .language import _explain_type_error

        msg = _explain_type_error(exc, Path(board).resolve())
        if msg is None:
            raise
        return _refused_at_load(board, msg)
    layout = layout_dir(board)
    name = board.stem
    root = board.parent
    current, why = (None, None) if force else stale_reason(layout, board, design)
    plan = planned(current, upto=upto, force=force)
    # The sch stage is a side branch (docs/schematic-layout.md §1.1): a sheet-only change redraws the sheet and
    # leaves the placed, routed and fab outputs as they are.
    sch_why = None if force or "sch" in plan or upto == "check" else sch_reason(layout, board, design)
    if sch_why:
        plan = ["sch", *plan]
        why = "; ".join(w for w in (sch_why, why) if w)
    result: dict = {
        "board": str(board),
        "layout": str(layout),
        "plan": plan,
        "steps": [],
        "error": None,
    }
    if why:
        result["stale"] = why
    if not plan:
        result["ok"] = True
        result["skipped"] = current
        return result

    if "check" in plan:
        clock.start("check")
        from .pcb_place import validate

        check_notes: list[str] = []
        # `validate`: a Place(to=) naming a part or pin the board does not have is a check failure with its line,
        # before placement turns it into an unrelated pad-gap error (refuter round, 2026-10-02).
        fails = check_design(design, notes=check_notes) + validate(design)
        # Findings that are moves and not failures (`check_design`'s `notes`): today, two `Ground()`
        # nets with nothing tying them. Printed with an exit code of 0 — see `check_design`.
        step = {"stage": "check", "fails": fails, "notes": check_notes}
        if not fails:
            try:
                step["constraints"] = constraint_lines(compile_design(design))
            except ValueError as exc:
                # A line `compile_design` refuses (a Region whose size nothing determines): a check failure with
                # its facts, never a traceback out of the build (refuter round, 2026-10-02).
                fails.append(str(exc))
        result["steps"].append(step)
        if fails:
            result["error"] = "; ".join(fails)
            return result

    if "sch" in plan:
        clock.start("sch")
        step, err = sch_stage(design, board, layout, name=name)
        result["steps"].append(step)
        if err:
            result["error"] = err
            return result

    from .staging import Stage

    placement = None
    if "place" in plan:
        clock.start("place")
        if upto == "place":
            # `--upto place` emits `placed/`, staged (`staging.Stage`): the last good one stays until this one
            # is written whole. The route stage's own record goes when it is swapped in: a board routed from
            # an earlier placement must not be mistaken for this one.
            from .staging import Stage

            with Stage(layout / "placed") as st:
                st.keep(result)
                st.then(lambda: _unstamp(layout))
                with tracing("place", root) as place_seen:
                    step, placement, err = place_stage(design, board, layout, name=name, emit=True, out_dir=st.dir)
                st.keep(step)
                result["steps"].append(step)
                if step.get("outline"):
                    result["outline"] = step["outline"]
                if err:
                    result["error"] = err
                    return result
                st.fix_files()
                _stamp_place(layout, board, design, traced=st.fix(place_seen.record()), placed_dir=st.dir)
        else:
            # A full build writes no place-only board (the route stage places again, in memory) and
            # touches no stage output here: they are replaced when the route is swapped in.
            with tracing("place", root) as place_seen:
                step, placement, err = place_stage(design, board, layout, name=name, emit=False)
            result["steps"].append(step)
            if err:
                result["error"] = err
                return result

    routed = layout / "routed" / "layout.kicad_pcb"
    if "route" in plan:
        clock.start("route")
        # M2: everything the route stage opens, runs and reads from the environment — the core file's
        # helpers and data files, the part files, pcbc's own code — is stamped as it was seen (`trace`).
        with tracing("route", root) as route_seen, Stage(layout / "routed", record=layout / INPUTS) as st:
            # Staged (`staging.Stage`): the route writes `routed/` under a staging root, and it replaces the
            # canonical one only when this stage returns — finished, refused or unfinished. The `routed/` it
            # replaces moves to `.prev/` with its stamp, and the place-only board and (see below) the fab package
            # made from the older board go there with it, so a route that fails leaves nothing of the last build
            # where a plain `pcbc build` would call it done (`_done`), and a build that is killed or crashes
            # leaves the last result, stamp and all, exactly as it was (2026-10-17: waist build 29).
            from .staging import retire

            st.keep(result)
            st.last(lambda: _write_emitted(st.dir))
            # The fab package made from the route this one replaces: retired with it, unless this route finished and
            # the package is still this board's, or this build's own fab stage follows to replace it (refute2:infra
            # 2026-10-18: retired here, a full build killed or crashing in fab left no fab/ at all, with the old
            # package, still the routed board's, under .prev/). Left standing, its stamp names the board it was made
            # from, so it is stale from route the moment that is not the routed board (`stale_reason`).
            finished: list[bool] = []
            st.then(lambda: (_retire_fab_after_route(layout, finished=bool(finished), fab_follows="fab" in plan), retire(layout / "placed")))
            routed = st.dir / "layout.kicad_pcb"
            # The route stage is `layout_job`: place (again, in memory, when this run did not), route,
            # write `layout.gen.py`, emit. Every gate from here down reads that emitted board, which is
            # also what fab reads.
            from .layout_job import layout_job

            try:
                step = layout_job(design, out=routed, board=board, name=name, placement=placement, base=layout / "routed")
            except ValueError as exc:
                # Every refusal is returned, never raised (fifth review, C3).
                step = {"pcb": str(routed), "error": f"the route stage stopped: {exc}"}
            objs = step.pop("layout_objects", None)
            placed_text = step.pop("placed_text", None)
            entry = {"stage": "route", **step}
            entry.pop("copper_uuids", None)
            if step.get("outline"):
                # docs/board-outline.md B.4: the outline, what set each side, in Outline()'s terms.
                result["outline"] = step["outline"]
            if step.get("gen"):
                result["gen"] = step["gen"]  # `layout.gen.py`, in the build directory beside the routed board
            if step.get("error"):
                result["steps"].append(entry)
                result["error"] = step["error"]
                return result
            out = route_verdict(design, routed, step, entry, name=name, objs=objs, placed_text=placed_text, clock=clock)
            result["steps"].append(out["entry"])
            for k in ("unrouted", "errors", "moves", "drc"):
                if k in out:
                    result[k] = out[k]
            if out["error"]:
                result["error"] = out["error"]
                return result
            # The stamp lies outside `routed/`: written from the staged files into the staging root just before the
            # swap, with every staged path written as its canonical one, and moved in right after the directory
            # (`Stage.record_path`; refute2:infra 2026-10-18: written after the swap, a kill in the 3 ms between left
            # a finished route unstamped, and review called it unfinished).
            traced = st.fix(route_seen.record())
            finished.append(True)
            st.last(lambda: _stamp(layout, board, design, traced=traced, outline=step.get("outline"), routed_dir=st.dir, out=st.record_path()))

    routed = layout / "routed" / "layout.kicad_pcb"
    if "fab" in plan:
        clock.start("fab")
        if not routed.exists():
            result["error"] = "fab needs the routed board (layout/<name>/routed/layout.kicad_pcb); run the route stage"
            return result
        job = compile_design(design)
        # Staged (`staging.Stage`): the package is written whole under a staging root, stamped there when
        # this fab succeeds (the stamp records every file under `fab/`), and swapped in when the stage
        # returns; the package it replaces goes to `.prev/fab`. A killed fab leaves the last one standing.
        from .staging import Stage

        with Stage(layout / "fab") as st:
            st.keep(result)
            with tracing("fab", root) as fab_seen:
                step = fab_job(job, routed, out_dir=st.dir, design=design, report_root=layout)
            st.keep(step)
            # `power` is a move, not a gate (`ampacity.power_moves`); `--strict-power` makes it stop the build.
            moves = step.get("power_moves") or []
            result["steps"].append(
                {"stage": "fab", "fab": step.get("fab"), "power": moves, "error": step.get("error")}
            )
            if moves:
                result["power"] = moves
            if step.get("error"):
                result["error"] = step["error"]
                return result
            st.fix_files()
            _stamp_fab(layout, traced=st.fix(fab_seen.record()), fab_dir=st.dir)

    result["ok"] = True
    return result

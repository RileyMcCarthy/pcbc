"""The tee of a multi-pad station (owner, 2026-10-18: "go with the tee for the VBUS jumper"; `docs/net-path-physics.md`
§1.2, §3.2, §4.2, §4.6).

A Path end station naming several pads of one pin is joined by a tee: each pad has a lead sized for its share of the
station's current (an even split, the assumption every record of it says), the leads merge into one trunk sized for
the full current at one tee point within the station's span of every pad, and the junction rule allows that merge and
nothing else for the station. These tests run on `tests/fixtures/tee` (the HRO TYPE-C-31-M-12 and a 1206 load, 2 A:
each lead 1 A at the 0.4 mm floor, the trunk 2 A at 0.781 mm over the B.Cu pour), on its blocked twin, and on the
example boards where the rule changed what the compiler and the patterns say. Each pins a rule that a mutation of it
breaks (`verify/tee/mut/`).
"""

from __future__ import annotations

import math
import shutil
from pathlib import Path

import pytest

from conftest import edit_board
from pcbc.constraints import compile_constraints, tee_bound, tee_radius
from pcbc.language import load_board

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "tests" / "fixtures" / "tee"
EXAMPLES = ROOT / "examples"
LEADS = ("J1.A4B9~J1.VBUS", "J1.B4A9~J1.VBUS")
TRUNK = "J1.A4B9~R1.1"


def _board(tmp_path: Path, edits=(), core_edits=()) -> Path:
    """The fixture copied with the connector's part directory beside it (as `tests/fixtures/thermal` is)."""
    tmp_path.mkdir(parents=True, exist_ok=True)
    out = tmp_path / "tee.py"
    out.write_text((FIXTURE / "tee.py").read_text())
    core = (FIXTURE / "layout.core.py").read_text()
    for a, b in core_edits:
        assert a in core, a
        core = core.replace(a, b)
    (tmp_path / "layout.core.py").write_text(core)
    dst = tmp_path / "components" / "HRO"
    if not dst.exists():
        shutil.copytree(EXAMPLES / "c3_usb" / "components" / "HRO", dst)
    edit_board(out, edits, every=True)
    return out


def _route(board: Path):
    """The build's own route stage (placement, `layout.core.py`, the adoption passes), without KiCad."""
    from pcbc.layout_emit import stamp
    from pcbc.layout_job import core_path, load_core, route_in_passes
    from pcbc.place_native import place

    design = load_board(board)
    pl = place(design, name=board.stem, base=board.parent / "layout" / board.stem / "routed")
    assert not pl.error, pl.error
    core_cu: list = []
    if core_path(board).exists():
        raw, _gr = load_core(design, board, pl, name=board.stem)
        core_cu = stamp(design, raw) if raw else []
        design.copper = [c for c in design.copper if c.source != "core"] + core_cu
    got, _produced, _groups, _passes = route_in_passes(design, pl.job, pl, name=board.stem, core_cu=core_cu)
    return design, pl.job, got


# --- the compiled record ---------------------------------------------------------------------------------


def test_a_two_pad_station_compiles_to_two_leads_at_their_share_and_a_full_trunk(tmp_path: Path):
    """J1.VBUS is pads A4B9 and B4A9. Each has a lead at 1 A, half the station's 2 A (the even split, said in the
    record), at that share's width; the trunk to R1.1 carries 2 A at 2 A's width; no link joins the two pads."""
    cs = compile_constraints(load_board(_board(tmp_path)))
    assert cs.refusals == ()
    leads = [lk for lk in cs.links_of("VBUS") if lk.lead]
    assert [(x.key, x.a, x.b, x.tee, x.current.amps, x.amps_written) for x in leads] == [
        ("J1.A4B9~J1.VBUS", ("J1.A4B9",), (), ("J1.A4B9", "J1.B4A9"), 1.0, True),
        ("J1.B4A9~J1.VBUS", ("J1.B4A9",), (), ("J1.A4B9", "J1.B4A9"), 1.0, True),
    ]
    assert leads[0].share == (
        "J1.VBUS's 2 A split evenly over its 2 pads (J1.A4B9, J1.B4A9), 1 A per lead: an assumption, since the board "
        "files do not say how the mate divides the current between the pads"
    )
    assert all(x.source == f"Path line 26 (station J1.VBUS, lead {x.a[0]})" for x in leads)
    trunk = cs.link_by_key(TRUNK)
    assert trunk is not None and not trunk.lead and trunk.current.amps == 2 and trunk.a == ("J1.A4B9", "J1.B4A9")
    assert dict((L, d.value) for L, d in leads[0].width) == {"F.Cu": 0.4, "B.Cu": 0.4}, "1 A: the 0.4 mm pcbc floor"
    assert dict((L, d.value) for L, d in trunk.width) == {"F.Cu": 0.781, "B.Cu": 1.09}, "2 A over the B.Cu pour, and 2 A with no plane"
    assert leads[0].group is not None and leads[0].group.count == 2, "1 A is over one 0.4 mm barrel's 0.871 A: a 2-via group"
    assert trunk.group is not None and trunk.group.count == 3, "2 A needs a 3-via group"
    assert cs.link("VBUS", "J1.A4B9", "J1.B4A9") is None, "no lead runs pad to pad"
    assert cs.tees("VBUS") == {("J1.A4B9", "J1.B4A9"): tuple(leads)}
    assert cs.trunks("VBUS", ("J1.A4B9", "J1.B4A9")) == (trunk,)
    line = next(x for x in cs.lines if x.startswith("VBUS: path J1.VBUS -> R1.1"))
    assert "J1.VBUS's tee: a lead from each pad, J1.VBUS's 2 A split evenly over its 2 pads (J1.A4B9, J1.B4A9), 1 A per lead: an assumption" in line, line
    assert "the leads meet the trunk to R1.1, sized for the full current, only at one tee point within the station's span" in line, line
    assert "joined" not in line and "join " not in line, line


def test_the_tee_numbers_are_derived():
    """The region: two 0.4 mm tracks leaving the point at 45 degrees clear by 0.2 mm at (0.2 + 0.4) / (2 sin 22.5)
    = 0.784 mm from it, so the region (dilated by 0.2 like every junction region) is 0.584 mm; the bound is the
    station's span, J1.VBUS's two pad centres 4.8 mm apart."""
    assert tee_radius(0.2, 0.4) == round(0.6 / (2 * math.sin(math.radians(22.5))) - 0.2, 4) == 0.5839
    assert tee_radius(0.2, 1.09) == 1.4855
    assert tee_bound([(12.6, 12.44), (17.4, 12.44)]) == 4.8
    assert tee_bound([(0.0, 0.0), (3.0, 4.0), (1.0, 0.0)]) == 5.0, "the largest of the three distances"


# --- the router ----------------------------------------------------------------------------------------


def test_the_fixture_routes_its_tee_as_one_object(tmp_path: Path):
    """VBUS routes: each lead is its own link's copper at 0.4 mm from its pad to one tee point, the trunk leaves that
    point at 0.781 mm for R1.1, the point lies within the 4.7998 mm span of both pads (3.2834 and 2.3656 mm since
    r3-grid met parts-r3, round 4, 2026-10-19, verify/r4-router/tee-fixture.txt: J1's pads on the 0.05 mm grid; 3.2879
    and 2.3718 mm since round 3b, 2026-10-19, `verify/r3b-router/b1-fix-tee.json`, when bench B1's model charged both leads from their
    pad's edge; 2.4225 and 3.2306 mm in round 3; 4.3238 and 2.4891 mm before the router judged each lead at its
    solved current), and no lead and the trunk meet anywhere else (they share exactly that one end)."""
    design, job, got = _route(_board(tmp_path))
    assert got.unrouted == [], (got.unrouted, [f.why for f in got.failed])
    (tee,) = got.stats["tees"]
    assert tee["station"] == "J1.VBUS" and tee["leads"] == list(LEADS) and tee["trunk"] == TRUNK
    assert tee["bound_mm"] == 4.7998 and all(d <= tee["bound_mm"] for d in tee["from_pads_mm"].values()), tee
    assert tee["from_pads_mm"] == {"J1.A4B9": 3.2834, "J1.B4A9": 2.3656}, tee
    pt = tuple(tee["point"])
    vb = [p for p in got.pieces if p.net == "VBUS"]
    by = {k: [p for p in vb if p.link == k] for k in (*LEADS, TRUNK)}
    assert {round(p.w, 4) for k in LEADS for p in by[k] if p.kind == "seg"} == {0.4}
    assert {round(p.w, 4) for p in by[TRUNK] if p.kind == "seg"} == {0.781}
    for k in LEADS:
        assert any(pt in (tuple(p.a), tuple(p.b)) for p in by[k] if p.kind == "seg"), (k, "a lead ends at the tee point")
    assert any(pt in (tuple(p.a), tuple(p.b)) for p in by[TRUNK] if p.kind == "seg"), "the trunk starts at the tee point"
    ends = lambda k: {tuple(e) for p in by[k] if p.kind == "seg" for e in (p.a, p.b)}  # noqa: E731
    assert ends(LEADS[0]) & ends(TRUNK) == {pt} and ends(LEADS[1]) & ends(TRUNK) == {pt}


def test_the_router_refuses_a_tee_whose_lead_is_rated_under_its_solved_current(tmp_path: Path, monkeypatch):
    """Round 3 (2026-10-18): the even split is the plan; the copper decides. The cheapest tee point on the fixture,
    (16.302, 10.206), 2.49 mm from B4A9 (the one the tee build laid), gives B4A9's lead 1.3936 A by bench B1's model
    (`tool_spice.tee_solve`), and its 0.4 mm on F.Cu needs 0.475 mm at that current over the B.Cu pour: the router
    refuses it and lays the tee at (15.54, 10.968), which splits 0.7911 / 1.2089 A, within each lead's rating (1.2089 A
    needs under 0.4 mm there). Round 3b (2026-10-19): bench B1's model charges both leads from their pad's edge; in
    round 3 it shorted the part of B4A9's first segment past the edge and charged A4B9's inside the pad, gave this
    point 1.2482 A and refused it, and laid (14.524, 10.968) at a "solved" 0.9908 / 1.0092 A that the copper does not
    do (its leads, 3.178 and 4.002 mm with 0.70 mm of each inside its pad, split 1.1426 / 0.8574 A). Round 4 (2026-10-19,
    verify/r4-router/tee-fixture.txt), J1's pads on the 0.05 mm grid: the same point is refused at 1.3792 A (0.468 mm
    needed) and the tee laid at (15.54, 10.968) splits 0.8137 / 1.1863 A. Since audit A2 (2026-10-24) each split is
    ngspice's: the configured program (here a shim that logs each run) ran once for each tee point laid and judged, at
    least the refused one and the one laid."""
    from test_ngspice import _runs, _shim

    log = _shim(tmp_path, monkeypatch)
    design, job, got = _route(_board(tmp_path))
    assert got.unrouted == [], (got.unrouted, [f.why for f in got.failed])
    (tee,) = got.stats["tees"]
    assert tuple(tee["point"]) == (15.54, 10.968) and tee["solved_a"] == {"J1.A4B9": 0.8137, "J1.B4A9": 1.1863}, tee
    runs = _runs(log)
    assert len(runs) >= 1 + len(tee["refused"]) and all(r.endswith(" -n -b -r out.raw deck.cir") for r in runs), runs
    refused = {tuple(r["point"]): r for r in tee["refused"]}
    assert set(refused) == {(16.302, 10.206)}, list(refused)
    r = refused[(16.302, 10.206)]
    assert r["solved_a"] == {"J1.A4B9": 0.6208, "J1.B4A9": 1.3792}, r
    assert any(
        f.startswith("J1.B4A9's lead J1.B4A9~J1.VBUS carries 1.3792 A (sized for 1 A, J1.VBUS's 2 A split evenly")
        and "its 0.4 mm on F.Cu" in f and "carries 1.3792 A, where current_width_mm gives 0.4680 mm at 10 C (the B.Cu pour)" in f
        for f in r["facts"]
    ), r["facts"]


def test_when_every_tee_is_rated_under_its_split_the_route_error_says_which_lead(tmp_path: Path, monkeypatch):
    """With every tee point refused for its split (here: each lead judged against a 4x current, `tee_solve` scaled), VBUS
    is unrouted and the error names the lead, its piece, the solved and the sized current: facts, no proposal (§7b)."""
    import pcbc.tool_spice as ts
    from pcbc.route_native import move_lines

    real = ts.tee_solve

    def heavy(pieces, pad_items, station, far, amps, stack):
        got = real(pieces, pad_items, station, far, amps, stack)
        return {"pads": {k: 4 * v for k, v in got["pads"].items()}, "pieces": [(p, 4 * i) for p, i in got["pieces"]]}

    monkeypatch.setattr(ts, "tee_solve", heavy)
    design, job, got = _route(_board(tmp_path))
    assert got.unrouted == ["VBUS"], got.unrouted
    text = "\n".join(move_lines(design, job, got))
    assert "none laid a tee whose leads' copper is rated for the current it carries (bench B1's model" in text, text
    assert "lead J1.B4A9~J1.VBUS carries" in text or "lead J1.A4B9~J1.VBUS carries" in text, text
    assert "where current_width_mm gives" in text and "sized for 1 A" in text, text


def test_without_ngspice_the_route_stops_on_that_fact(tmp_path: Path, monkeypatch):
    """Audit A2 (2026-10-24): the router judges each tee it lays at the split ngspice solves, and nothing else solves it.
    With `PCBC_NGSPICE` naming no program the route stage stops on that fact (`layout_job`'s route boundary), not on an
    internal error and not on a split some other solver gave."""
    from pcbc.layout_job import layout_job

    board = _board(tmp_path)
    monkeypatch.setenv("PCBC_NGSPICE", str(tmp_path / "no-ngspice"))
    got = layout_job(load_board(board), out=tmp_path / "out" / "layout.kicad_pcb", board=board)
    assert got["error"] == (
        f"a tee's split was not solved by ngspice while the router laid it: PCBC_NGSPICE is '{tmp_path / 'no-ngspice'}', which is not "
        "an executable file; ngspice solves every current split the build judges, and no other solver stands in for it"
    ), got["error"]


def test_a_station_whose_pad_cannot_lead_out_fails_naming_what_blocks(tmp_path: Path):
    """A keepout over J1.B4A9's only way out (north, on F.Cu) leaves its lead nowhere to go: VBUS is unrouted and
    the error names the lead, its share and the keepout that holds every cell beside the pad."""
    board = _board(tmp_path, core_edits=[(
        'Place("R1", position="absolute", right=6, top=5, reason="the load")',
        'Place("R1", position="absolute", right=6, top=5, reason="the load")\n'
        'Keepout("BLOCK", position="absolute", left=16.85, top=8.0, width=1.1, height=3.6)',
    )])
    design, job, got = _route(board)
    assert got.unrouted == ["VBUS"], got.unrouted
    from pcbc.route_native import move_lines

    text = "\n".join(move_lines(design, job, got))
    assert "J1.B4A9" in text and "lead J1.B4A9" in text, text
    assert "J1.B4A9 has no exit for 0.4 mm copper: up on F.Cu by keepout BLOCK (a Keepout or rule area of layout.core.py)" in text, text
    assert "right on F.Cu by J1.B1A12 pad [GND]" in text and "left on F.Cu by J1.B5 pad [CC2]" in text, text
    assert "1 A per lead: an assumption" in text, text
    assert "no layer change has room" not in text, "no search left the pad, so no via group was tried"


def test_the_tee_rule_keeps_the_leads_and_trunk_apart_but_at_the_point(tmp_path: Path):
    """The router's junction rule (§3.2): a trunk's legal contact is its far station's pad and the tee's region,
    and the tee station's pads are foreign to it; a lead's is its own pad and the region; off-path copper of the net
    meets neither the station's pads nor the region."""
    from pcbc.route_cost import link_nc, net_cost
    from pcbc.route_scene import junction_rule

    board = _board(tmp_path)
    design, job, got = _route(board)
    assert got.unrouted == [] and len(got.stats.get("tees", ())) == 1, (got.unrouted, [f.why for f in got.failed])
    scene = got.scene
    cs = job.constraints
    nc = net_cost(cs, "VBUS")
    trunk = cs.link_by_key(TRUNK)
    lead = cs.link_by_key(LEADS[0])
    t = junction_rule(scene, cs, "VBUS", trunk, link_nc(nc, trunk))
    assert {"J1.A4B9", "J1.B4A9"} <= t.foreign_pads and set(LEADS) <= t.foreign_links
    (tee,) = got.stats["tees"]
    pt = tuple(tee["point"])
    assert t.in_allowed(pt) and not t.in_allowed((pt[0] + tee["region_mm"] + 0.25, pt[1])), "the region is the point's disc"
    ld = junction_rule(scene, cs, "VBUS", lead, link_nc(nc, lead))
    assert "J1.B4A9" in ld.foreign_pads and "J1.A4B9" not in ld.foreign_pads and TRUNK in ld.foreign_links and ld.in_allowed(pt)
    off = junction_rule(scene, cs, "VBUS", None, nc)
    assert {"J1.A4B9", "J1.B4A9"} <= off.foreign_pads and not off.in_allowed(pt), "nothing else meets the station"


# --- the hop and the router keep a current pad's last exit ----------------------------------------------


def test_a_hop_leaves_a_current_pads_only_exit_and_the_router_keeps_it_until_its_net(tmp_path: Path):
    """c3_usb: CC2's hop from J1.B5 to R_CC2.1 crossed J1.B4A9's one exit (measured 2026-10-18), so the hop now
    refuses (`hop.exit_rooms`), and the router keeps that exit and a place for its lead's via (`exit_keepouts`)
    while the pairs and the nets before VBUS route, then retires it. Since round 3 the router keeps every pad's one
    way out, not only a current station pad's: on this scene (before the patterns) also `R_CC1.1` and `R_CC2.1`, each
    by the only one of its three exits that reaches a via site (`verify/r3-router`)."""
    from pcbc.patterns import PatternCtx
    from pcbc.patterns.hop import exit_rooms
    from pcbc.route_native import exit_keepouts

    import sys

    sys.path.insert(0, str(ROOT / "tests"))
    from test_patterns import _scene

    scene, design, job, _t = _scene("c3_usb")
    ctx = PatternCtx(scene=scene, design=design, job=job, cs=job.constraints, board="c3_usb", stage="pre")
    rooms = {pid: rs for pid, _net, _src, rs in exit_rooms(ctx, "CC2")}
    assert len(rooms["J1.B4A9"]) == 1 and len(rooms["J1.A4B9"]) == 1, "each lead pad leaves north only"
    (L, a, b, w, site), = rooms["J1.B4A9"]
    assert L == "F.Cu" and w == 0.4 and site is not None and site[1] == 0.8, rooms["J1.B4A9"]
    kept = exit_keepouts(scene, job.constraints)
    owners = {it.owner for it in kept}
    assert any("J1.B4A9" in o for o in owners) and any("J1.A4B9" in o for o in owners), owners
    # Where r3-grid and parts-r3 meet (round 4, 2026-10-19, verify/r4-router/kept-c3_usb.txt) `R_CC2.1` has two exits that
    # reach a via site and is kept by none, and `U3.6`'s one such exit is kept for USB_DP; `R_CC1.1` as before.
    assert {it.kind for it in kept} == {"track", "via"} and {it.net for it in kept} == {"VBUS", "CC1", "USB_DP"}, {it.net for it in kept}
    assert {o for o in owners if "VBUS" not in o} == {
        "the one exit of R_CC1.1, kept for CC1 (pad)",
        "the one exit of U3.6, kept for USB_DP (pad)",
    }, owners
    # Before round 3 only the current Path's station pads were kept.
    assert {it.net for it in exit_keepouts(scene, job.constraints, nets=frozenset({"VBUS"}))} == {"VBUS"}


def test_a_retired_item_is_out_of_every_question(tmp_path: Path):
    """`Scene.retire`: the item keeps its id, has no layers or copper, and no query or kind scan finds it."""
    from pcbc.route_native import exit_keepouts

    import sys

    sys.path.insert(0, str(ROOT / "tests"))
    from test_patterns import _scene

    scene, design, job, _t = _scene("c3_usb")
    added = scene.add(exit_keepouts(scene, job.constraints))
    ids = [it.id for it in added]
    box = added[0].box()
    assert any(i in ids for i in scene.query("F.Cu", box, 0.0))
    scene.retire(ids)
    assert not any(i in ids for i in scene.query("F.Cu", box, 0.0) if scene.items[i].layers)
    assert all(scene.items[i].kind == "retired" and scene.items[i].copper is None for i in ids)


# --- the emitted board -----------------------------------------------------------------------------------


@pytest.fixture(scope="module")
def built(tmp_path_factory):
    """The fixture built to fab (KiCad DRC, every gate). Measured 2026-10-18: ok."""
    if not shutil.which("kicad-cli") and not Path("/Applications/KiCad/KiCad.app").exists():
        pytest.skip("kicad-cli")
    from pcbc.build import build_job

    board = _board(tmp_path_factory.mktemp("tee"))
    result = build_job(board, upto="fab", force=True)
    return board, result


@pytest.mark.kicad
def test_the_fixture_reaches_fab_with_its_tee_and_every_gate_holds(built):
    board, result = built
    assert result["error"] is None and result.get("ok"), result["error"]
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert route["junctions"] == [], route["junctions"]
    assert route["chains"]["checked"]["VBUS"] == "held", route["chains"]
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    from pcbc.layout_job import roles_doc

    w = {}
    for i in roles_doc(text).items:
        if i["net"] == "VBUS" and i["key"][0] == "seg":
            w.setdefault(i["owner"], set()).add(round(float(i["w"]), 4))
    assert w == {LEADS[0]: {0.4}, LEADS[1]: {0.4}, TRUNK: {0.781}}, w


@pytest.mark.kicad
def test_the_emitted_tee_is_the_one_the_router_solved_and_its_leads_are_judged_there(built):
    """The tee is held as laid through the relaxer (round 3): the emitted board's split, solved by the route gate
    (`tool_spice.tee_lead_fails`), is the router's own, 0.8137 / 1.1863 A (round 4, J1 on the grid; 0.7911 / 1.2089 A in
    round 3b), and no lead piece fails. Pulled taut (before
    round 3) B4A9's lead folded back along its trunk for 0.9 mm and carried 1.2202 A."""
    board, result = built
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    (tee,) = route["route_stats"]["tees"]
    leads = route["tee_leads"]
    assert leads["fails"] == [], leads["fails"]
    assert {v["pad"]: v["solved_a"] for v in leads["leads"].values()} == tee["solved_a"] == {"J1.A4B9": 0.8137, "J1.B4A9": 1.1863}, (leads, tee)


@pytest.mark.kicad
def test_the_route_gate_fails_a_lead_rated_under_its_solved_current(built):
    """`tool_spice.tee_lead_fails` on the emitted fixture: as built, nothing. With A4B9's lead narrowed to 0.1 mm on all
    three of its pieces (its resistance four times), the copper sends more of the 2 A through B4A9, whose 0.4 mm lead
    was sized for 1 A: each of B4A9's full-width pieces fails at the current that flows through it, named with the
    solved and the sized current (the narrowed pieces are the neck rule's, `route_verify.pad_necks`, which refuses them)."""
    from pcbc.ampacity import board_pad_geoms
    from pcbc.compile import compile_design
    from pcbc.layout_job import roles_doc
    from pcbc.tool_spice import tee_lead_fails

    board, _result = built
    cs = compile_design(load_board(board)).constraints
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    fails, rows = tee_lead_fails(text, roles_doc(text), cs, board_pad_geoms(text))
    assert fails == [] and rows["J1.B4A9~J1.VBUS"]["solved_a"] == 1.1863, (fails, rows)
    bad = text
    # A4B9's lead as the router lays it on the grid placement (round 4, verify/r4-router/tee-fixture.txt).
    for a, b in (("12.600089 12.430064", "12.600089 11.621911"), ("12.600089 11.621911", "13.254 10.968"), ("13.254 10.968", "15.54 10.968")):
        seg = f"(start {a})\n\t\t(end {b})\n\t\t(width 0.4)"
        bad = _mutated(bad, seg, seg.replace("(width 0.4)", "(width 0.1)"))
    fails, rows = tee_lead_fails(bad, roles_doc(bad), cs, board_pad_geoms(bad))
    assert rows["J1.B4A9~J1.VBUS"]["solved_a"] > 1.4, rows
    assert fails and all(f.startswith("VBUS: J1.B4A9's lead J1.B4A9~J1.VBUS carries ") and "(bench B1's model; sized for 1 A" in f for f in fails), fails
    assert any("its 0.4 mm on F.Cu from (16.81,10.968) to (15.54,10.968)" in f and "where current_width_mm gives" in f for f in fails), fails


@pytest.mark.kicad
def test_the_route_gate_solves_with_ngspice_and_an_unsolved_split_is_its_own_failure(built, tmp_path: Path, monkeypatch):
    """Audit A2 (2026-10-24): `tee_lead_fails` on the emitted fixture runs the configured ngspice (a shim that logs each
    run: one run, VBUS's one tee path) and each row says who solved it. With no ngspice it passes nothing silently: no
    lead is judged, each lead's row says why (`unjudged`), and the route gate fails on those facts under their own head
    (`build.text_gates`); the ampacity walk's lead rows say "not solved" with the same fact."""
    from test_ngspice import _runs, _shim

    from pcbc.ampacity import board_pad_geoms, power_bottlenecks
    from pcbc.build import text_gates
    from pcbc.compile import compile_design
    from pcbc.layout_job import roles_doc
    from pcbc.tool_spice import tee_lead_fails, unjudged_lines

    board, _result = built
    design = load_board(board)
    job = compile_design(design)
    cs = job.constraints
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    log = _shim(tmp_path, monkeypatch)
    fails, rows = tee_lead_fails(text, roles_doc(text), cs, board_pad_geoms(text))
    assert fails == [] and len(_runs(log)) == 1, (fails, _runs(log))
    assert {r["solved_a"] for r in rows.values()} == {0.8137, 1.1863} and all(r["solver"].startswith("ngspice-") for r in rows.values()), rows
    assert unjudged_lines(rows) == []
    missing = tmp_path / "no-ngspice"
    monkeypatch.setenv("PCBC_NGSPICE", str(missing))
    fact = f"PCBC_NGSPICE is '{missing}', which is not an executable file; ngspice solves every current split the build judges, and no other solver stands in for it"
    fails, rows = tee_lead_fails(text, roles_doc(text), cs, board_pad_geoms(text))
    assert fails == [] and all(r["solved_a"] is None for r in rows.values()), rows
    assert unjudged_lines(rows) == [
        f"VBUS: J1.A4B9's lead J1.A4B9~J1.VBUS (Path line 26) was not judged: {fact}",
        f"VBUS: J1.B4A9's lead J1.B4A9~J1.VBUS (Path line 26) was not judged: {fact}",
    ], unjudged_lines(rows)
    _gates, gate_fails = text_gates(text, design, roles_doc(text), cs)
    heads = dict(gate_fails)
    assert heads["a tee's leads were not judged, ngspice did not solve their split: "] == unjudged_lines(rows), heads
    lead = power_bottlenecks(job, text)["VBUS (Path line 26, lead J1.B4A9)"]
    assert lead["solved"] == f"not solved: ngspice did not solve it ({fact}); walked at the share", lead["solved"]


def _mutated(text: str, old: str, new: str) -> str:
    assert text.count(old) == 1, (old, text.count(old))
    return text.replace(old, new)


@pytest.mark.kicad
def test_the_emitted_tee_check_fails_a_lead_that_meets_the_trunk_off_the_point(built):
    """`route_verify.path_junctions` on the emitted fixture: as built, no row; with lead J1.B4A9's last segment
    moved so it ends on the trunk 3 mm past the tee point (the region is 1.4855 mm, at the trunk's 1.09 mm on B.Cu),
    the row names the tee rule, the trunk and the point. The coordinates are the round-3b tee (2026-10-19)."""
    from pcbc.compile import compile_design
    from pcbc.route_verify import junction_lines, path_junctions

    board, _result = built
    design = load_board(board)
    cs = compile_design(design).constraints
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    assert path_junctions(text, design, cs) == []
    # the trunk runs (15.54,10.968) -> (20.2575,6.13); 3 mm along it is (17.6344,8.8201)
    bad = _mutated(text, "(start 16.81 10.968)\n\t\t(end 15.54 10.968)", "(start 16.81 10.968)\n\t\t(end 17.6344 8.8201)")
    rows = path_junctions(bad, design, cs)
    assert any(r["rule"] == "tee" for r in rows), rows
    lines = junction_lines(rows)
    assert any("outside J1.VBUS's tee region" in x for x in lines), lines


@pytest.mark.kicad
def test_the_emitted_tee_check_fails_a_tee_point_beyond_the_span(built):
    """The tee point is where a lead and the trunk end together; moved 6 mm north (both leads' last ends and the
    trunk's start with it), it is farther than the station's span from both pads (4.8 mm between the emitted pad
    centres): rule `tee_far`."""
    from pcbc.compile import compile_design
    from pcbc.route_verify import junction_lines, path_junctions

    board, _result = built
    design = load_board(board)
    cs = compile_design(design).constraints
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    assert text.count("15.54 10.968") == 3, "both leads' last ends and the trunk's start"
    bad = text.replace("15.54 10.968", "15.54 4.968")
    rows = path_junctions(bad, design, cs)
    far = [r for r in rows if r["rule"] == "tee_far"]
    assert {r["touched"] for r in far} == {"pad J1.A4B9", "pad J1.B4A9"}, rows
    assert any("farther than 4.8 mm (the station's span)" in x for x in junction_lines(far)), junction_lines(far)


@pytest.mark.kicad
def test_the_tees_station_is_one_station_for_the_feed_order(built):
    """`chain_order`: J1.VBUS's pads both reach R1.1 and neither is a stop the feed passes: `held`. Judged as three
    one-pad stations (the reading before the tee) it is a `spur` — B4A9 hangs off a feed that runs A4B9 -> R1.1."""
    from pcbc.compile import compile_design
    from pcbc.route_verify import _judge, chain_order

    board, _result = built
    design = load_board(board)
    cs = compile_design(design).constraints
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    (row,) = [r for r in chain_order(text, design, cs) if r.net == "VBUS"]
    assert row.verdict == "held", row
    from pcbc.ampacity import board_pad_geoms

    pads = {p.id: p for p in board_pad_geoms(text) if p.net == "VBUS"}
    ch = next(p for p in design.paths if p.net == "VBUS")
    flat = _judge(text, ch, ("J1.A4B9", "J1.B4A9", "R1.1"), pads, "chain", "Path line 26", cs.stackup.clearance_min)
    assert flat.verdict == "spur", flat


@pytest.mark.kicad
def test_the_ampacity_walk_takes_each_lead_at_its_solved_current_and_the_trunk_at_the_whole(built):
    """`power_bottlenecks`: a row per lead at the current bench B1's model solves for its pad on the emitted board
    (round 4, 2026-10-19, J1 on the grid: 0.8137 and 1.1863 A; 0.7911 and 1.2089 A in round 3b; the 1 A share each was
    sized for is said in the row beside it) and the
    Path's row at 2 A with the leads' copper rated unbounded. Without the lead copper given (`leads=`), the 2 A row's
    best path runs through a 0.4 mm lead and is under current."""
    from pcbc.compile import compile_design
    from pcbc.fab import _lead_copper
    from pcbc.ampacity import power_bottlenecks
    from pcbc.route_verify import gate_roles

    board, _result = built
    design = load_board(board)
    job = compile_design(design)
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    roles = gate_roles(text, job.constraints)
    rows = power_bottlenecks(job, text, leads=_lead_copper(roles, job))
    main = rows["VBUS (Path line 26)"]
    a = rows["VBUS (Path line 26, lead J1.A4B9)"]
    b = rows["VBUS (Path line 26, lead J1.B4A9)"]
    assert main["amps"] == 2 and a["amps"] == 0.8137 and b["amps"] == 1.1863, (a["amps"], b["amps"])
    assert a["sized_a"] == b["sized_a"] == 1.0 and b["solved"] == "1.1863 A solved (bench B1's model)", b
    assert "1 A per lead: an assumption" in a["share"]
    assert main["verdict"] == "ok" and a["verdict"] == "ok" and b["verdict"] == "ok", (main, a, b)
    blind = power_bottlenecks(job, text)["VBUS (Path line 26)"]
    assert blind["verdict"] != "ok" and blind["carries"] < 2, blind


@pytest.mark.kicad
def test_bench_b1_reports_each_pads_share_against_the_share_its_lead_was_sized_for(built, tmp_path: Path):
    """SPICE bench B1 (`tool_spice`): the station is one node off the board, so the copper sets each pad's share.
    Since round 3 (2026-10-18) the router judges each tee it lays at its solved split and refused the tee point 2.49 mm
    from B4A9 (B1 solved 1.3936 A through B4A9 there, which its 0.4 mm lead does not carry: 0.475 mm needed); the tee
    it lays (round 4, J1 on the grid), 3.28 mm from A4B9 and 2.37 mm from B4A9, solves 0.8137 and 1.1863 A (0.7911 and
    1.2089 A in round 3b) against the 1 A each lead
    was sized for: the even split does not hold, the row says so, and the leads carry it. The router, the route gate and
    the bench solve with one solver, ngspice (`tool_spice.solve`; audit A2, 2026-10-24: the router's pure-Python
    `solve_py` is gone), so they agree, and the row says who solved it."""
    from pcbc.tool_spice import bench_b1

    board, _result = built
    got = bench_b1(board, out=tmp_path / "spice")
    (row,) = got["paths"]
    assert row["station_pads"] == {"J1.A4B9": 0.8137, "J1.B4A9": 1.1863}, row["station_pads"]
    assert "tee" in row, "each pad's solved share beside the share its lead was sized for"
    assert row["tee"]["J1.B4A9"] == {"solved_a": 1.1863, "sized_a": 1.0, "lead": "J1.B4A9~J1.VBUS", "ratio": 1.1863}, row["tee"]
    assert "1 A per lead: an assumption" in row["share"]
    assert any("J1.B4A9 carries 1.186 A, more than the 1 A its lead J1.B4A9~J1.VBUS was sized for" in n for n in row["notes"]), row.get("notes")
    assert row["verdict"] == "pass" and row["over"] == [], row["over"]
    assert row["solver"].startswith("ngspice-"), row["solver"]


# --- the example boards ------------------------------------------------------------------------------------


def _example(tmp_path: Path, name: str) -> Path:
    work = tmp_path / name
    shutil.copytree(EXAMPLES / name, work, ignore=shutil.ignore_patterns("layout"))
    return work / f"{name}.py"


def test_c3_usb_routes_vbus_as_a_tee(tmp_path: Path):
    """c3_usb (0.5 A): VBUS is finished. Each lead drops to B.Cu beside its pad through one 0.8/0.4 via and both meet
    at one tee point on B.Cu, 4.731 and 2.1319 mm from the pads (within the 4.7998 mm span); the trunk runs 0.4 mm to
    U2.1 through three vias. Measured
    2026-10-18 (`verify/tee/boards/c3_usb.log`; `verify/r3-router/exr-c3_usb.out`). CC2 routes too since round 3: the
    router keeps R_CC2.1's one way out (east, the only exit with a via site), and VBUS's solved split is 0.1037 /
    0.3963 A (round 3b, both leads charged from their pad's edge; 0.1242 / 0.3758 in round 3) against the 0.25 A each
    lead was sized for (B4A9 1.585x its share), both within the 0.4 mm lead's
    rating. Before round 3 CC2 was left unrouted: its hop refuses (it took J1.B4A9's one exit) and the lead's via then
    sat on J1.B5's north exit.

    Round 4 (2026-10-19, verify/r4-router/boards-m9), where r3-grid and parts-r3 meet: in the net order `CC2` and
    `USB_DP` are left open, and the round that lays `USB_DP` and `CC2` first is the board (`route_stage`); it leaves
    `EN`'s `R_EN.2 -> U1.8` open, the EN group walled in by `USB_DN` and `3V3`. The tee point is (19.858, 20.874) on
    B.Cu, 4.6444 and 1.6656 mm from the pads, and the split 0.1108 / 0.3892 A."""
    design, job, got = _route(_example(tmp_path, "c3_usb"))
    assert got.unrouted == ["EN"] and [(f.a, f.b) for f in got.failed] == [("R_EN.2", "U1.8")], (got.unrouted, [f.why for f in got.failed])
    (tee,) = got.stats["tees"]
    assert tee["layer"] == "B.Cu" and tee["from_pads_mm"] == {"J1.A4B9": 4.6444, "J1.B4A9": 1.6656} and tee["bound_mm"] == 4.7998, tee
    assert tee["solved_a"] == {"J1.A4B9": 0.1108, "J1.B4A9": 0.3892} and tee["refused"] == [], tee
    vb = [p for p in got.pieces if p.net == "VBUS" and p.link]
    assert {(p.link, round(p.w, 4)) for p in vb if p.kind == "seg"} == {("J1.A4B9~J1.VBUS", 0.4), ("J1.B4A9~J1.VBUS", 0.4), ("J1.A4B9~U2.1", 0.4)}
    # The trunk changes layer once since round 4 (three vias before): one each lead's, one the trunk's.
    assert sorted((p.link, p.w, p.drill) for p in vb if p.kind == "via") == [("J1.A4B9~J1.VBUS", 0.8, 0.4), ("J1.A4B9~U2.1", 0.8, 0.4), ("J1.B4A9~J1.VBUS", 0.8, 0.4)]


def test_node_lays_its_tee_and_its_off_path_pad_keeps_a_way_to_join(tmp_path: Path):
    """node (1 A): the tee is laid (each lead 0.5 A through one via to B.Cu, the tee point on B.Cu 2.2754 and 3.1822 mm
    from the pads, the 1 A trunk north to U2.1 through a 2-via group) and, since round 3 (2026-10-18), VBUS finishes:
    U3.5, the ESD's VBUS pin, on no Path, keeps its one exit (west) and a via site from the nets routed before VBUS
    (`docs/net-path-physics.md` §3.2, "Where an off-path pad joins"), and its off-path link reaches a
    legal join. Until round 3 it did not: `U2.3 -> U3.5` failed on dev 3d14217 and on the tee
    (`verify/tee/baseline/node.log`, `verify/tee/boards/node.log`). The pair's `U3.6 -> U1.27` found no route that keeps
    clear of the exits kept for J1.A4B9 and U3.5 and was laid within their clearance (a kept exit is a preference),
    and the route stage says so; U3.5
    still leaves by its kept room. Measured: `verify/r3-router/exr-node.out`.

    Round 4 (2026-10-19, verify/r4-router/boards-m9), where r3-grid and parts-r3 meet: the net order leaves `USB_DP` and
    `VBUS` open, and the round that lays them first is the board (`route_stage`). The tee point is (27.6812, 35.86) on
    B.Cu, 2.6525 and 3.4663 mm from the pads, split 0.5925 / 0.4075 A; `USB_DN`'s `U3.4 -> U1.26` is left open (the
    pair's members cross twice against the usb_hs preset's two vias each, `test_promotion`), and it is `USB_DP`'s
    `U3.1 -> U3.6` that is laid within J1.B4A9's kept exit."""
    design, job, got = _route(_example(tmp_path, "node"))
    (tee,) = got.stats["tees"]
    assert tee["layer"] == "B.Cu" and tee["from_pads_mm"] == {"J1.A4B9": 2.6525, "J1.B4A9": 3.4663}, tee
    assert tee["solved_a"] == {"J1.A4B9": 0.5925, "J1.B4A9": 0.4075}, tee  # round 4 (0.526 / 0.474 in round 3b, 0.5242 / 0.4758 in round 3)
    assert got.unrouted == ["USB_DN"] and [(f.a, f.b) for f in got.failed] == [("U3.4", "U1.26")], (got.unrouted, [f.why for f in got.failed])
    assert "USB_DP: U3.1 -> U3.6 found no route clear of the one exit kept for J1.B4A9 (each kept for its own net, routed later), and was laid within its clearance" in got.notes, [n for n in got.notes if "kept" in n]
    # U3.5 leaves by the exit kept for it: west on F.Cu, the room `exit_keepouts` kept (its stub and via site). Until
    # round 4 to a via; since (verify/r4-router/boards-m9) its off-path link runs on F.Cu to U2.3, VBUS's other off-path pad.
    u35 = next(it for it in got.scene.items if it.kind == "pad" and it.owner == "U3.5")
    off = [p for p in got.pieces if p.net == "VBUS" and not p.link]
    assert any(p.kind == "seg" and p.layer == "F.Cu" and min(math.dist(p.a, u35.at()), math.dist(p.b, u35.at())) < 0.8 for p in off), [(p.kind, p.a) for p in off]
    assert not any(p.kind == "via" and math.dist(p.a, u35.at()) < 1.5 for p in off), [(p.kind, p.a) for p in off]


# --- bench B1's model of a pad (round 3b, 2026-10-19) -----------------------------------------------------


def _pad_item(owner: str, cx: float, cy: float, w: float = 0.6, h: float = 1.3):
    """A scene pad item as `tool_spice.tee_solve` reads one: J1's VBUS pad size, F.Cu only, a rect (its edge exact)."""
    from types import SimpleNamespace

    from pcbc.route_geom import rect_shape

    return SimpleNamespace(owner=owner, layers=frozenset({"F.Cu"}), copper=rect_shape(cx, cy, w, h), at=lambda: (cx, cy))


def _seg(a, b, link: str, w: float = 0.4):
    from types import SimpleNamespace

    return SimpleNamespace(kind="seg", layer="F.Cu", a=a, b=b, w=w, drill=None, link=link)


def _ohm_mm(stack, w: float = 0.4) -> float:
    """Ohms per mm of `w` mm track on F.Cu, as `tool_spice.network` charges it."""
    from pcbc.tool_spice import RHO

    return RHO * 1e-3 / (w * 1e-3 * stack.copper_t("F.Cu") * 1e-3)


def test_bench_b1_charges_both_leads_of_a_tee_from_their_pads_edge():
    """Refuted 2026-10-19 (router refuter, round 3): `tool_spice.network` made a segment with both ends within half its
    width of the pad the pad whole (the fixture's B4A9 lead: 0.882 mm, 0.18 mm of it past the edge) and charged a
    segment with an end farther out whole (A4B9's: 1.1 mm, 0.65 mm of it inside), so the solved split followed how the
    router cut each lead, not its copper. Two mirror-image leads, drawn differently (A: pad centre -> 0.15 mm past the
    edge -> on; B: pad centre -> on in one segment), must split 2 A evenly, and each lead's resistance is its copper
    outside the pad: (2 - 0.65) + |(x,-2) -> (5,-3)| mm. A segment whose round end only touches the pad (A's second,
    starting 0.15 mm past the edge) is not joined to it there, since A's first segment already carries the current
    from the edge."""
    from pcbc.stackup import get_stackup
    from pcbc.tool_spice import network, tee_solve

    stack = get_stackup("jlcpcb_2l_1oz")
    pads = [_pad_item("J1.A4B9", 0.0, 0.0), _pad_item("J1.B4A9", 10.0, 0.0), _pad_item("R1.1", 5.0, -8.0)]
    pt = (5.0, -3.0)
    lead_a = [_seg((0.0, 0.0), (0.0, -0.8), LEADS[0]), _seg((0.0, -0.8), (0.0, -2.0), LEADS[0]), _seg((0.0, -2.0), pt, LEADS[0])]
    lead_b = [_seg((10.0, 0.0), (10.0, -2.0), LEADS[1]), _seg((10.0, -2.0), pt, LEADS[1])]
    trunk = [_seg(pt, (5.0, -8.0), TRUNK, 0.781)]
    got = tee_solve(lead_a + lead_b + trunk, pads, ("J1.A4B9", "J1.B4A9"), "R1.1", 2.0, stack)
    assert abs(got["pads"]["J1.A4B9"] - 1.0) < 1e-9 and abs(got["pads"]["J1.B4A9"] - 1.0) < 1e-9, got["pads"]
    from pcbc.tool_spice import _Pad

    want = ((2.0 - 0.65) + math.dist((0.0, -2.0), pt)) * _ohm_mm(stack)
    for lead, pid in ((lead_a, "J1.A4B9"), (lead_b, "J1.B4A9")):
        segs = [(f"s{k}", s_.layer, s_.a, s_.b, s_.w) for k, s_ in enumerate(lead)]
        res, node_of = network(segs, [], [_Pad(pid, [pads[0 if pid == "J1.A4B9" else 1]])], stack)
        assert len({x for r in res for x in r[:2]}) == len(res) + 1, ("a chain", res)
        assert abs(sum(r[2] for r in res) - want) < 1e-5 * want, (pid, sum(r[2] for r in res), want)
        assert node_of[pid] in {x for r in res for x in r[:2]}, (pid, "the lead starts at its pad")


def test_bench_b1_joins_copper_that_only_touches_a_pad_and_a_via_in_it():
    """What the in-pad rule keeps: a track whose centreline never enters the pad but whose edge reaches it (it ends
    0.15 mm past the edge, inside its 0.2 mm half width) is joined at its end and charged whole, 1.15 mm; a via whose
    centre is in the pad is the pad, and so is one that meets a track where the track is inside the pad. A via that
    only touches the pad (its centre 0.3 mm past the edge, inside its
    0.4 mm land) reached by a track from the pad's centre is not the pad: the 0.3 mm of track outside the pad carries
    the current to it."""
    from pcbc.stackup import get_stackup
    from pcbc.tool_spice import _Pad, network

    stack = get_stackup("jlcpcb_2l_1oz")
    pad = _Pad("J1.A4B9", [_pad_item("J1.A4B9", 0.0, 0.0)])
    res, node_of = network([("s0", "F.Cu", (0.0, -0.8), (0.0, -1.95), 0.4)], [], [pad], stack)
    assert len(res) == 1 and node_of["J1.A4B9"] in res[0][:2], (res, "joined where it touches")
    assert abs(res[0][2] - 1.15 * _ohm_mm(stack)) < 1e-6 * res[0][2], res
    vias = [("v0", (0.0, -0.3), 0.8, 0.4, ("F.Cu", "B.Cu"))]
    res, node_of = network([], vias, [pad], stack)
    assert node_of["J1.A4B9"] in {x for r in res if r[3] == ("via", "v0") for x in r[:2]}, (res, node_of, "the via's F.Cu end is the pad")
    # A via beside the pad (centre 0.25 mm past its side) on a track whose part inside the pad is the pad: the via meets
    # that part, so it is the pad too, though its own touch is not a join (the track enters the pad).
    vias = [("v0", (0.55, -0.3), 0.8, 0.4, ("F.Cu", "B.Cu"))]
    res, node_of = network([("s0", "F.Cu", (0.0, 0.0), (0.0, -2.0), 0.4)], vias, [pad], stack)
    assert node_of["J1.A4B9"] in {x for r in res if r[3] == ("via", "v0") for x in r[:2]}, (res, node_of)
    assert [round(r[2] / _ohm_mm(stack), 5) for r in res if r[3] == ("seg", "s0")] == [1.35], res
    vias = [("v0", (0.0, -0.95), 0.8, 0.4, ("F.Cu", "B.Cu"))]
    res, node_of = network([("s0", "F.Cu", (0.0, 0.0), (0.0, -0.95), 0.4)], vias, [pad], stack)
    seg = [r for r in res if r[3] == ("seg", "s0")]
    assert len(seg) == 1 and abs(seg[0][2] - 0.3 * _ohm_mm(stack)) < 1e-5 * seg[0][2], (seg, "0.3 mm outside the pad, to the via")
    assert node_of["J1.A4B9"] in seg[0][:2]


# --- the readers of a station's pads ----------------------------------------------------------------------


def _placed(board: Path):
    from pcbc.place_native import place

    design = load_board(board)
    pl = place(design, name=board.stem, base=board.parent / "layout" / board.stem / "routed")
    assert not pl.error, pl.error
    return design, pl


def test_a_tee_pad_is_judged_for_its_leads_width_before_copper(tmp_path: Path):
    """`route_checks.check_station_escapes` and `pcb_place.path_ends` read a tee station's pads at their lead's
    width, 0.4 mm, not the trunk's: J1's VBUS pads have a 0.4 mm way out and no 1.09 mm one (the B1A12 pad is
    0.1 mm away), so judged at the trunk's width both would be reported closed."""
    from pcbc.pcb_place import path_ends
    from pcbc.route_checks import build_ctx, check_station_escapes

    design, pl = _placed(_board(tmp_path))
    ends = {(num, lk.key) for num, _p, lk in path_ends(pl.job)["J1"]}
    assert ends == {("A4B9", LEADS[0]), ("B4A9", LEADS[1])}, ends
    ctx = build_ctx(design, pl.job, pl.feet)
    assert check_station_escapes(ctx) == [], check_station_escapes(ctx)


def test_tee_points_lie_within_the_span_and_clear_of_the_net(tmp_path: Path):
    """`route_native._tee_points` on the fixture's scene: every candidate within 4.7998 mm of both pad centres, free
    for the trunk's width, and at least the region's radius plus the clearance from every VBUS copper already there
    (the station's pads included); each layer's best in turn."""
    from pcbc.constraints import tee_bound, tee_radius
    from pcbc.route_cost import link_nc, net_cost
    from pcbc.route_geom import hull_dist2
    from pcbc.route_native import _tee_points, route_layers
    from pcbc.route_scene import build_scene  # noqa: F401

    design, job, got = _route(_board(tmp_path))
    scene = got.scene
    cs = job.constraints
    trunk = cs.link_by_key(TRUNK)
    nc = link_nc(net_cost(cs, "VBUS"), trunk)
    pads = [it for it in scene.items if it.kind == "pad" and it.owner in ("J1.A4B9", "J1.B4A9")]
    centres = [p.at() for p in pads]
    bound = tee_bound(centres)
    keep = tee_radius(0.2, 1.09) + 0.2
    pts = _tee_points(scene, nc, route_layers(scene, nc), centres, bound, (20.2575, 6.13), keep=keep)
    assert pts and {L for _e, L, _p in pts[:2]} == {"F.Cu", "B.Cu"}, pts[:2]
    for _e, _L, pt in pts:
        assert all(math.dist(pt, c) <= bound + 1e-6 for c in centres), pt
        assert all(hull_dist2((pt,), p.copper.pts) > (p.copper.r + keep) ** 2 for p in pads), pt


def test_copper_no_role_group_owns_is_given_to_the_tees_leads_and_trunk(built):
    """`route_verify.core_link_items` (a `layout.core.py` line's copper, judged like the router's): on the emitted
    fixture with its VBUS role groups taken away, each piece is given back to the link that laid it: a lead's to its
    own pad's lead, the trunk's (on every pad's way to R1.1) to the trunk."""
    import re

    from pcbc.compile import compile_design
    from pcbc.layout_job import roles_doc
    from pcbc.route_verify import core_link_items

    board, _result = built
    design = load_board(board)
    cs = compile_design(design).constraints
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    want = {}
    for i in roles_doc(text).items:
        if i["net"] == "VBUS" and i["key"][0] == "seg":
            want[str(i["uuid"])] = i["owner"]
    bare = re.sub(r'\(group "pcbc:route:(J1\.A4B9~J1\.VBUS|J1\.B4A9~J1\.VBUS|J1\.A4B9~R1\.1)".*?\n\t\)\n', "", text, flags=re.S)
    assert bare != text
    got = {}
    for i in core_link_items(bare, cs, owned_uuids=set()):
        if i["net"] == "VBUS" and i["key"][0] == "seg" and str(i["uuid"]) in want:
            got.setdefault(str(i["uuid"]), set()).add(i["owner"])
    assert got == {u: {o} for u, o in want.items()}, (got, want)


def test_a_paths_length_counts_its_trunk_and_its_longest_lead(built, tmp_path: Path):
    """`route_verify.path_lengths`: a station is reached through one lead, so a tee Path's routed length is its trunk
    plus its longest lead (5.2717 mm, J1.A4B9's), not every lead."""
    from pcbc.route_verify import path_lengths

    board, _result = built
    text = (board.parent / "layout" / "tee" / "routed" / "layout.kicad_pcb").read_text()
    copy = _board(tmp_path / "len", edits=[("amps=AMPS)", "amps=AMPS, length_mm=100)")])
    cs = compile_constraints(load_board(copy))
    (row,) = path_lengths(text, cs)
    from pcbc.layout_job import roles_doc

    mm = {}
    for i in roles_doc(text).items:
        if i["key"][0] == "seg" and i["net"] == "VBUS":
            mm[i["owner"]] = mm.get(i["owner"], 0.0) + math.dist(i["key"][2], i["key"][3])
    assert row["routed_mm"] == round(mm[TRUNK] + max(mm[LEADS[0]], mm[LEADS[1]]), 3), (row, mm)


def test_kruskal_never_takes_a_tee_stations_pads(tmp_path: Path):
    """`route_native.net_links` on c3_usb's VBUS: the off-path pads (U3.5, U2.3, the caps) are paired with each other
    and with U2.1, never with J1.A4B9 or J1.B4A9 (nothing else of the net meets the tee's station)."""
    import sys

    sys.path.insert(0, str(ROOT / "tests"))
    from test_patterns import _scene
    from pcbc.route_native import net_links

    scene, design, job, _t = _scene("c3_usb")
    terms, links, _uf = net_links(design, scene, "VBUS", (), job.constraints)
    station = {"J1.A4B9", "J1.B4A9"}
    kruskal = [(terms[i].owner, terms[j].owner) for i, j, lk in links if lk is None]
    assert kruskal and not [x for x in kruskal if station & set(x)], kruskal
    assert [(terms[i].owner, terms[j].owner, lk.key) for i, j, lk in links if lk is not None] == [("J1.B4A9", "U2.1", "J1.A4B9~U2.1")]


@pytest.mark.kicad
def test_node_routes_every_link_and_its_pair_is_fed_through_the_esd(tmp_path: Path):
    """node built to the route stage (round 3, 2026-10-18): every link routes, the router's open links and KiCad's are
    none, and `USB_DP`'s feed passes through `U3.6`. Once `U3.5`'s exit was kept, the pair's `U3.6 -> U1.27` ran back
    along `J1.B6 -> U3.6` and `chain_order` found `U3.6` a spur ("the copper joins J1.B6 to U1.27 without crossing
    U3.6's pad"); a link of a path with no field is now laid "through, not past" (`route_native.through_rule`). The
    build still stops, on the pair's coupling, as dev's did (`verify/r3-router/t6-node.json`).

    Round 4 (2026-10-19, verify/r4-router/boards-m9), where r3-grid and parts-r3 meet: one link is open, `USB_DN`'s
    `U3.4 -> U1.26` (the usb_hs preset's two vias each against a pair whose members cross twice; with four every link
    routes, verify/r4-router/oexp-vias-*.txt); the router and KiCad count it alike, `USB_DP` and `VBUS` hold, and the
    build stops on the open link."""
    from pcbc.build import build_job

    result = build_job(_example(tmp_path, "node"), upto="route", force=True)
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    assert result.get("unrouted") == ["USB_DN"] and route["open_links"] == {"router": {"USB_DN": 1}, "kicad": {"USB_DN": 1}}, (result.get("unrouted"), route["open_links"])
    assert route["chains"]["checked"]["USB_DP"] == "held" and route["chains"]["checked"]["VBUS"] == "held", route["chains"]
    assert route["tee_leads"]["fails"] == [] and not [k for k in route["drc_by_type"] if k.startswith("error:")], route["drc_by_type"]
    assert str(result["error"]).startswith("unrouted: USB_DN\nUSB_DN: U3.4 "), result["error"]


def test_buck_keeps_only_other_nets_pads_by_a_via_and_they_bind_no_ordinary_link(tmp_path: Path):
    """Round 3 (2026-10-18): on buck (examples), before the pairs, the router keeps the one way out of four pads of nets
    with no current, `R_EN.2`, `U1.5` (EN) and `R_FB_TOP.2`, `U1.4` (FB), each the only exit of its pad that reaches a
    via site; it keeps no station pad of VIN or SW and no off-path pad of theirs, which keep one exit only (with the via
    test on them `U1.2`, `U1.3`, `C_IN2.1`, `R_EN.1` and `C_BOOT.2` were kept too, and buck's SW, 5V and VIN copper
    moved: `verify/r3-router/compare-*buck*`). And the four bind only the pairs and the tees, so buck routes as before
    round 3: VIN leaves the one link it left open (`J_IN.1 -> C_IN2.1` until r3-grid met parts-r3, `C_IN2.1 -> C_IN1.1`
    since)."""
    from pcbc.place_native import place
    from pcbc import route_native as rn

    work = _example(tmp_path, "buck")
    design = load_board(work)
    pl = place(design, name="buck", base=work.parent / "layout" / "probe")
    seen: list = []
    real = rn.exit_keepouts

    def spy(scene, cs, nets=None, **kw):
        got = real(scene, cs, nets=nets, **kw)
        seen.extend(sorted({it.owner for it in got}))
        return got

    rn_mod = rn
    try:
        rn_mod.exit_keepouts = spy
        # One routing in the plain order (round 4: `route_stage` routes an open board again with its open nets first,
        # and each round keeps its own exits).
        out = rn._route_stage_once(design, pl.job, pl, name="buck")
    finally:
        rn_mod.exit_keepouts = real
    assert seen == [
        "the one exit of R_EN.2, kept for EN (pad)",
        "the one exit of R_FB_TOP.2, kept for FB (pad)",
        "the one exit of U1.4, kept for FB (pad)",
        "the one exit of U1.5, kept for EN (pad)",
    ], seen
    # The open link is `C_IN2.1 -> C_IN1.1` where r3-grid and parts-r3 meet, as dev-next's buck build states it
    # (verify/r3b-integrate/table.txt; round 4, verify/r4-router/boards-m7b): `J_IN.1 -> C_IN2.1` routes there.
    assert out.unrouted == ["VIN"] and [(f.a, f.b) for f in out.failed] == [("C_IN2.1", "C_IN1.1")], [(f.a, f.b, f.why[:80]) for f in out.failed]

"""`pcbc tool draw` and the router trial's switches (docs/ai-tools.md §17, audit D12), on scratch copies of the examples.

Fast (no KiCad): blinky and buck opened `--from core`. Marked `kicad`: the commit and the build after it.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path

import pytest

from pcbc.tool import run, session_dir

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"


def _copy(name: str, dst: Path) -> Path:
    """A scratch copy of `examples/<name>` without its build output (never the example itself)."""
    shutil.copytree(EXAMPLES / name, dst / name, ignore=shutil.ignore_patterns("layout"))
    return dst / name / f"{name}.py"


def _ok(argv):
    code, res = run(argv)
    assert code == 0 and res.get("ok", True), res
    return res


def _session(board):
    from pcbc.tool import _ctx

    return _ctx(board)


def _grid_facts(board, pieces):
    """The build's own grid judge (`route_grid.seg_grid_failure`) on the segments a call laid."""
    from pcbc.route_grid import seg_grid_failure

    ctx = _session(board)
    out = []
    for p in pieces:
        if p["kind"] == "seg":
            pads = [it for it in ctx.scene.items if it.kind == "pad" and it.net == p["net"]]
            got = seg_grid_failure("x", p["net"], p["layer"], tuple(p["a"]), tuple(p["b"]), pads)
            if got:
                out.append(got)
    return out


LED_UP = "10.53,12.52;10.5,12.0;10.17,11.67;9.46,12.0;9.46,12.5"
"""blinky's LED drawn over the top of its pads (D1.1 at (10.5,12.5), R1.2 at (9.46,12.5)): the first point beside D1.1's
centre, the third off the 0.05 mm grid, the leg from it to the fourth 18 degrees off 45, the fourth 0.01 mm beside
R1.2's axis (R1.2's centre is off the grid)."""


def test_draw_snaps_an_off_angle_point_and_reports_it(tmp_path):
    """Owner, 2026-10-24: draw puts the AI's points onto the grid and every leg 0/45/90 as a guide, never an error, and
    reports each point it moved and by how much. The copper it lays passes the build's own grid judge, and joins the
    link (open before 1, after 0)."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "LED", "--pts", LED_UP])
    assert res["open_before"] == 1 and res["open_after"] == 0 and res["closed"] == ["LED:D1.1->R1.2"], res
    assert res["snapped"] == [
        "polyline 1 point 1 (10.53,12.52) moved 0.0361 mm to (10.5,12.5): onto pad D1.1's centre",
        "polyline 1 point 3 (10.17,11.67) moved 0.0283 mm to (10.15,11.65): onto the 0.05 mm grid",
        "polyline 1 point 4 (9.46,12) moved 0.0100 mm to (9.46,11.99): onto the 0.05 mm grid, then along the leg from (9.8,11.65) to where a 0/45/90 leg reaches R1.2: "
        "the leg from (9.45,12) ran 1.146 deg off 0/45/90, and a corner on it would leave a leg under 0.2 mm",
        "polyline 1: the leg from (10.15,11.65) to (9.45,12) ran 18.435 deg off 0/45/90; corner at (9.8,11.65) makes every leg 0/45/90",
    ], res["snapped"]
    assert [m["point"] for m in res["moved"]] == [1, 3, 4] and res["moved"][1]["moved_mm"] == pytest.approx(0.028284, abs=1e-6)
    assert res["polylines"] == [[[10.5, 12.5, "F.Cu"], [10.5, 12.0, "F.Cu"], [10.15, 11.65, "F.Cu"], [9.8, 11.65, "F.Cu"], [9.46, 11.99, "F.Cu"], [9.46, 12.5, "F.Cu"]]]
    segs = [p for p in res["pieces"] if p["kind"] == "seg"]
    assert len(segs) == 5 and all(p["w"] == 0.16 for p in segs) and res["notes"] == []
    for p in segs:  # exact 0/45/90 on integer nanometres
        dx, dy = round((p["b"][0] - p["a"][0]) * 1e6), round((p["b"][1] - p["a"][1]) * 1e6)
        assert dx == 0 or dy == 0 or abs(dx) == abs(dy), p
    assert _grid_facts(board, res["pieces"]) == []
    state = _ok(["state", str(board)])
    assert state["open"] == [] and state["locks"] == {"LED": ["t1.1", "t1.2", "t1.3", "t1.4", "t1.5"]}
    chk = run(["check", str(board)])[1]  # not clean: no build of the lock is shown yet (`preview`); its grid rows are the build's
    assert chk["grid"] == [], chk["grid"]


def test_draw_never_refuses_a_point_for_where_it_is(tmp_path):
    """A point given anywhere is put somewhere legal for the grid rules: a diagonal pad exit gets a stub along the pad
    axis, a leg a corner would leave under the minimum segment moves its end onto the 0/45/90 ray, `--dry` lays nothing,
    and the pure helpers say why."""
    from pcbc.tool_draw import GRID_NM, parse_pts, project

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "LED", "--pts", "10.5,12.5;10.0,12.0;9.46,12.5", "--dry"])
    assert res["dry"] and res["corners"][0]["why"] == "left pad D1.1 off its axes", res["corners"]
    assert _grid_facts(board, res["pieces"]) == []
    assert _ok(["state", str(board)])["open"], "a dry draw lays nothing"
    assert parse_pts(["1,2;3,4@B.Cu|B.Cu:5,6;7,8", "9,10"]) == [(None, [((1.0, 2.0), None), ((3.0, 4.0), "B.Cu")]), ("B.Cu", [((5.0, 6.0), None), ((7.0, 8.0), None)]), (None, [((9.0, 10.0), None)])]
    with pytest.raises(ValueError, match="is not x,y"):
        parse_pts(["1,2;x,4"])
    # 0.05 mm off 45 degrees from a point on the grid: onto the diagonal, on the grid
    assert project((10_000_000, 5_500_000), (12_300_000, 7_850_000), None) == (12_300_000, 7_800_000)
    assert GRID_NM == 50_000


def test_draw_through_a_clearance_violation_is_refused_with_the_fact(tmp_path):
    """Draw refuses only what the snapped copper itself breaks, with the judge's fact (`tool._judge`, route's): the leg
    under D1.1 passes GND's D1.2 at 0.17 mm of its 0.2 mm. Nothing is laid; the snaps are still reported."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["draw", str(board), "LED", "--pts", "10.53,12.48;10.5,13.0;10.17,13.33;9.46,13.0;9.46,12.5"])
    assert code == 1 and res["ok"] is False and res["facts"][0] == "the snapped copper is not legal on the session board", res
    assert any("against D1.2 [GND]" in f and "0.17 mm of 0.2 mm" in f for f in res["facts"][1:]), res["facts"]
    assert res["snapped"] and res["snapped"][0].startswith("polyline 1 point 1 (10.53,12.48) moved"), res["snapped"]
    st = _ok(["state", str(board)])
    assert st["locks"] == {} and [r["link"] for r in st["open"]] == ["LED:D1.1->R1.2"]
    # options only tighten: a narrower width is refused, naming the compiled one
    code, res = run(["draw", str(board), "LED", "--pts", LED_UP, "--width", "0.1"])
    assert code == 1 and res["facts"][0].startswith("--width 0.1: narrower than the compiled width 0.16 mm on F.Cu"), res
    code, res = run(["draw", str(board), "LED", "--pts", LED_UP, "--layer", "In1.Cu"])
    assert code == 1 and "--layer/@L In1.Cu: not a layer this link may use" in res["facts"][0], res


LED_VIAS = "10.5,12.5;11.4,12.5@B.Cu;11.4,13.3;9.46,13.3@F.Cu;9.46,12.5"
"""blinky's LED out of D1.1 east, down to B.Cu, under D1.2 (GND, F.Cu only), and up into R1.2 from below (FID3's mask
keepout holds a via above the parts)."""


def test_a_layer_change_places_the_right_via_or_via_group(tmp_path):
    """`x,y@L` places the net's via there; on a link whose physics carries a via group (buck's VIN, Path line 53: 1.36 A,
    a 2-barrel line at 1.3 mm pitch, 0.541 mm landing) the group, as a flow-through line along a leg, every barrel the
    link's via. The link is the call's end pads' when `--link` does not name it. The via budget is spent as route
    spends it."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "LED", "--pts", LED_VIAS, "--dry"])
    vias = [p for p in res["pieces"] if p["kind"] == "via"]
    assert [(v["at"], v["size"], v["drill"]) for v in vias] == [([11.4, 12.5], 0.5, 0.3), ([9.46, 13.3], 0.5, 0.3)], vias
    assert {p["layer"] for p in res["pieces"] if p["kind"] == "seg"} == {"F.Cu", "B.Cu"} and "via_groups" not in res
    code, res = run(["draw", str(board), "LED", "--pts", LED_VIAS, "--vias-max", "1", "--dry"])
    assert code == 1 and res["facts"] == ["the call lays 2 vias on LED and 1 is left of --vias-max 1"], res

    buck = _copy("buck", tmp_path)
    _ok(["open", str(buck), "--from", "core"])
    res = _ok(["draw", str(buck), "VIN", "--layer", "B.Cu", "--pts", "4.8,8.3;4.8,11.6;20.6,11.6@F.Cu;18.95,9.5"])
    assert res["link"] == "J_IN.1~C_IN2.1" and res["path"] == "Path line 53" and res["link_from"] == "the call's end pads J_IN.1 and C_IN2.1", res
    grp = res["physics"]["vias"]["group"]
    assert grp == {"count": 2, "pitch_mm": 1.3, "landing_mm": 0.541, "length_mm": 1.3}
    (g,) = res["via_groups"]
    assert g["count"] == 2 and g["pitch_mm"] >= 1.3 and g["landing_mm"] == 0.541 and g["barrels"] == [[19.3, 11.6], [20.6, 11.6]], g
    barrels = [p for p in res["pieces"] if p["kind"] == "via"]
    assert [(b["at"], b["size"], b["drill"], b["reason"]) for b in barrels] == [([19.3, 11.6], 0.8, 0.4, "route_group"), ([20.6, 11.6], 0.8, 0.4, "route_group")]
    landings = sorted((p["layer"], p["a"], p["b"], p["w"]) for p in res["pieces"] if p["reason"] == "route_group" and p["kind"] == "seg")
    assert landings == [("B.Cu", [19.3, 11.6], [20.6, 11.6], 0.541), ("F.Cu", [19.3, 11.6], [20.6, 11.6], 0.541)]
    widths = {p["layer"]: p["w"] for p in res["pieces"] if p["reason"] == "route"}
    assert widths == {"B.Cu": 0.541, "F.Cu": 0.459}, "each layer at the link's compiled width"
    assert res["open_before"] == 4 and res["open_after"] == 3 and "VIN:J_IN.1->C_IN2.1" in res["closed"]
    assert _grid_facts(buck, res["pieces"]) == []


def test_arm_b_forbids_nothing_silently(tmp_path):
    """The router trial's arm B (`docs/audit-engines.md` §3) is a session opened `--router off` (and B2 `--patterns
    off`). Every build it runs (preview, commit) is built so: the router lays no copper and states every open link,
    the patterns lay none. Nothing is banned in code: `route` and `blockers` still answer, and say what the session's
    builds are (the trial's prompt bans them)."""
    board = _copy("blinky", tmp_path)
    opened = _ok(["open", str(board), "--from", "core", "--router", "off", "--patterns", "off"])
    assert opened["switches"] == {"router": "off", "patterns": "off"}
    assert _ok(["state", str(board)])["switches"] == {"router": "off", "patterns": "off"}
    pv = _ok(["preview", str(board)])
    assert pv["unrouted"] == ["LED"] and pv["generated"] == {}, "no router copper on LED, and no GND taps"
    (move, summary) = pv["moves"]
    assert move.startswith("LED: D1.1 (10.5,12.5) -> R1.2 (9.46,12.5) is open: the router is off (`--router off`, PCBC_ROUTER=off)"), move
    assert "the router is off" in summary
    bl = _ok(["blockers", str(board), "LED"])
    assert bl["ideal"] is not None and bl["switches"] == {"router": "off", "patterns": "off"} and "--router off" in bl["switch_note"]
    rt = _ok(["route", str(board), "LED"])
    assert rt["routed"][0]["routed"] and rt["open_after"] == 0 and "router search all the same" in rt["switch_note"]
    _ok(["rip", str(board), rt["call"]])
    # the same session's preview with the router on lays LED: the switch, not the session, is what held it off
    on = _copy("blinky", tmp_path / "on")
    _ok(["open", str(on), "--from", "core"])
    pv_on = _ok(["preview", str(on)])
    assert pv_on["unrouted"] == [] and pv_on["generated"].get("GND") == {"tap": 2}
    rows = [json.loads(x) for x in (session_dir(board) / "journal.jsonl").read_text().splitlines()]
    assert {json.dumps(r["switches"], sort_keys=True) for r in rows} == {json.dumps({"patterns": "off", "router": "off"}, sort_keys=True)}


def test_a_build_switch_is_read_once_and_a_bad_value_is_refused(monkeypatch):
    from pcbc.route_native import build_switches

    monkeypatch.delenv("PCBC_ROUTER", raising=False)
    monkeypatch.setenv("PCBC_PATTERNS", "OFF")
    assert build_switches() == {"router": True, "patterns": False}
    monkeypatch.setenv("PCBC_ROUTER", "nope")
    with pytest.raises(ValueError, match="PCBC_ROUTER='nope': a build switch is on"):
        build_switches()


def test_the_journal_records_wall_cpu_and_tokens_and_open_keeps_it(tmp_path, monkeypatch):
    """The trial's cost per call (`docs/audit-engines.md` §3): wall and CPU time on every journal line, and the session's
    token counts when `PCBC_TOOL_TOKENS` gives them (JSON, or @file); a value it cannot read is said, never a refused
    call. `open` appends to the journal and never empties it."""
    board = _copy("blinky", tmp_path)
    monkeypatch.setenv("PCBC_TOOL_TOKENS", '{"input": 1200, "output": 34}')
    _ok(["open", str(board), "--from", "core"])
    _ok(["state", str(board)])
    tok = tmp_path / "tokens.json"
    tok.write_text('{"input": 2400, "output": 80}')
    monkeypatch.setenv("PCBC_TOOL_TOKENS", f"@{tok}")
    _ok(["draw", str(board), "LED", "--pts", LED_UP, "--dry"])
    monkeypatch.setenv("PCBC_TOOL_TOKENS", "1200 in")
    _ok(["open", str(board), "--from", "core"])
    monkeypatch.delenv("PCBC_TOOL_TOKENS")
    _ok(["state", str(board)])
    rows = [json.loads(x) for x in (session_dir(board) / "journal.jsonl").read_text().splitlines()]
    assert [r["cmd"] for r in rows] == ["open", "state", "draw", "open", "state"]
    assert rows[0]["session"] == rows[2]["session"] != rows[3]["session"]
    for r in rows:
        assert r["wall_s"] > 0 and r["cpu_s"] > 0 and r["cpu_children_s"] >= 0 and r["switches"] == {"patterns": "on", "router": "on"}, r
    assert [r.get("tokens") for r in rows[:3]] == [{"input": 1200, "output": 34}, {"input": 1200, "output": 34}, {"input": 2400, "output": 80}]
    assert rows[3]["tokens"]["unread"] == "1200 in" and "JSONDecodeError" in rows[3]["tokens"]["why"] and "tokens" not in rows[4]


def test_judge_holds_the_build_switches_unchanged():
    from pcbc.tool import judge

    base = {"gate": [], "drc": {}, "unconnected": {}, "router_open": {}, "islands": {}, "thermal": {}, "joints": {}, "parts": {}, "core_drc_notes": [], "switches": {"router": "off", "patterns": "on"}}
    assert judge(base, dict(base))["worse"] == []
    (w,) = judge(base, {**base, "switches": {"router": "on", "patterns": "on"}})["worse"]
    assert w["key"] == "switches" and "the build's switches are" in w["fact"]


@pytest.mark.kicad
def test_the_session_is_the_build_after_a_commit_with_the_router_off(tmp_path):
    """Arm B end to end: a session opened `--router off` draws LED and commits it; `pcbc build --router off` then builds
    exactly what the session showed (its gen byte for byte, every copper object), states nothing open, and records the
    switch in its stamp, so a build without it is stale. The canary rule's DRC item, which fires once its net (LED) has
    copper, does not count against the commit (the baseline left LED open)."""
    from pcbc.build import stale_reason
    from pcbc.cli import main
    from pcbc.gen import decompile
    from pcbc.tool import _ctx, session_text

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core", "--router", "off"])
    _ok(["draw", str(board), "LED", "--pts", LED_UP])
    code, first = run(["commit", str(board)])
    assert code == 1 and first["facts"][0].startswith("nothing was written: the build of these locks makes copper the session did not show"), first
    done = _ok(["commit", str(board)])
    assert done["unrouted"] == [] and "pcbc tool commit: LED" in (board.parent / "layout.core.py").read_text()
    shown, _h = session_text(_ctx(board))
    assert main(["build", str(board), "--upto", "route", "--router", "off"]) == 0
    lay = board.parent / "layout" / "blinky"
    assert (lay / "routed" / "layout.gen.py").read_bytes() == (lay / "tool" / "preview" / "layout.gen.py").read_bytes()
    key = lambda t: sorted(repr((c.kind, c.net, c.layer, c.a, c.b, c.at, c.width, c.size, c.drill, c.layers, c.uuid)) for c in decompile(t).copper if c.kind in ("seg", "via", "arc"))  # noqa: E731
    assert key(shown) == key((lay / "routed" / "layout.kicad_pcb").read_text())
    stamp = json.loads((lay / "inputs.json").read_text())
    assert stamp["traced"]["env"]["PCBC_ROUTER"] == "off" and stamp["traced"]["env"]["PCBC_PATTERNS"] is None
    cur, why = stale_reason(lay, board)
    assert cur == "place" and why == "the environment changed since the route stage read it: PCBC_ROUTER was 'off', now unset", (cur, why)
    # Round 7: re-opening the gen needs no --router off: the session takes the switch its route stamp records.
    reopened = _ok(["open", str(board)])
    assert reopened["from"] == "gen" and reopened["switches"]["router"] == "off", reopened
    assert reopened["switches_from"]["router"] == "the last build's route stamp (PCBC_ROUTER='off' when the route stage ran)", reopened["switches_from"]


# --- round 7: draw fixes the geometry the commit would refuse (docs/ai-tools.md §17.7) ------------------

FIXTURES = Path(__file__).resolve().parent / "fixtures"


def _fixture(rel: str, dst: Path, edits=()) -> Path:
    """A scratch copy of a test fixture board (`tests/fixtures/<rel>`), with its layout.core.py and schematic.core.py."""
    src = FIXTURES / rel
    d = dst / src.stem
    d.mkdir(parents=True, exist_ok=True)
    for name in (src.name, "layout.core.py", "schematic.core.py"):
        if (src.parent / name).exists():
            text = (src.parent / name).read_text()
            if name == src.name:
                for old, new in edits:
                    assert text.count(old) == 1, old
                    text = text.replace(old, new)
            (d / name).write_text(text)
    return d / src.name


def _turns(pts) -> list[float]:
    """The turn, in degrees, at every inner vertex of a polyline whose copper stays on one layer there ([x, y] or
    [x, y, L]; a vertex [x, y, L1, L2] is a layer change and has no turn on one layer)."""
    import math

    out = []
    for a, b, c in zip(pts, pts[1:], pts[2:]):
        if len(b) == 4:
            continue
        t1 = math.atan2(b[1] - a[1], b[0] - a[0])
        t2 = math.atan2(c[1] - b[1], c[0] - b[0])
        out.append(round(abs((math.degrees(t2 - t1) + 180.0) % 360.0 - 180.0), 6))
    return out


def test_draw_cuts_every_turn_sharper_than_45_degrees(tmp_path):
    """KiCad's track_angle rule (dru.py `pcbc_geometry_angles`: 135 degrees or more between two segments) makes every
    90 degree corner a DRC item, which a commit refuses. Draw cuts each into two 45 degree turns: the smallest cut that
    leaves no leg under 0.2 mm and is legal (the grid rules included, so a cut never enters a pad off its axes). On
    D1.1's stub, which is only a grid step past the pad, no such cut fits, so the leg beyond the corner moves out
    parallel to itself until one does; a corner of the AI's own is cut the same way."""
    from pcbc.tool_draw import cut_corner

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "LED", "--pts", "10.5,12.5;10.0,12.0;9.46,12.5", "--dry"])
    assert res["polylines"] == [[[10.5, 12.5, "F.Cu"], [10.5, 12.1, "F.Cu"], [10.35, 11.95, "F.Cu"], [9.61, 11.95, "F.Cu"], [9.46, 12.1, "F.Cu"], [9.46, 12.5, "F.Cu"]]], res["polylines"]
    assert [(c["at"], c["turn_deg"], c["micro"]) for c in res["chamfers"]] == [([10.5, 12.0], 90, False), ([9.46, 11.95], 90, False)], res["chamfers"]
    assert res["chamfers"][0]["shift"].startswith("the leg from it to (9.46,12) moved 0.05 mm parallel to itself"), res["chamfers"][0]
    assert any(f.startswith("polyline 1: the corner at (10.5,12) turned 90 degrees (KiCad's track_angle") for f in res["snapped"]), res["snapped"]
    assert max(_turns(res["polylines"][0])) == 45 and res["notes"] == [], (res["notes"], _turns(res["polylines"][0]))
    assert _grid_facts(board, res["pieces"]) == []
    res = _ok(["draw", str(board), "LED", "--pts", LED_VIAS, "--dry"])
    assert [(c["at"], c["cut"]) for c in res["chamfers"]] == [([11.4, 13.3], [[11.4, 13.15], [11.25, 13.3]])], res["chamfers"]
    assert max(_turns(res["polylines"][0])) == 45
    # the cut's geometry: two 45 degree turns from a 90 degree corner, on axes and on diagonals; three from 135
    assert cut_corner((0, 0), (1, 0), (0, -1), 150_000) == ([(-150_000, 0), (0, -150_000)], 150_000, 150_000)
    assert cut_corner((0, 0), (1, 1), (1, -1), 200_000) == ([(-100_000, -100_000), (100_000, -100_000)], 100_000, 100_000)
    assert cut_corner((0, 0), (1, 0), (-1, 1), 100_000) == ([(-300_000, 0), (-200_000, 100_000), (-200_000, 200_000)], 300_000, 200_000)


LED_IN_PADS = "10.5,12.5@B.Cu;12.0,12.5;12.0,13.5;9.46,13.5;9.46,12.5@F.Cu"
"""blinky's LED with both layer changes written inside its pads: at D1.1 (F.Cu, the copper leaves on B.Cu) and at R1.2
(F.Cu, the copper arrives on B.Cu)."""


def test_a_layer_change_drawn_in_a_pad_moves_its_via_out_along_the_leg(tmp_path):
    """Fab refuses a via in an SMD pad of its own net (the router's `via_legal`). Draw moves the via along the leg that
    keeps the pad joined to the nearest spot where it is legal and leaves no leg under 0.2 mm, and says so: out of D1.1
    along the leg leaving it (F.Cu runs on to the via), out of R1.2 back along the leg arriving (F.Cu runs from the via
    into the pad). A via group moves the same way, every barrel clear of the pad (the neck fixture's 3 A link, four
    barrels). At a through-hole pad on both layers the pad's barrel is the layer change: no via."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "LED", "--pts", LED_IN_PADS, "--dry"])
    assert [p["at"] for p in res["pieces"] if p["kind"] == "via"] == [[11.3, 12.5], [9.46, 13.35]], res["pieces"]
    assert [(m["pad"], m["from"], m["to"], m["along"], m["layer"]) for m in res["vias_moved"]] == [
        ("D1.1", [10.5, 12.5], [11.3, 12.5], "leaving", "F.Cu"), ("R1.2", [9.46, 12.5], [9.46, 13.35], "arriving", "F.Cu")], res["vias_moved"]
    fcu = sorted((tuple(p["a"]), tuple(p["b"])) for p in res["pieces"] if p["kind"] == "seg" and p["layer"] == "F.Cu")
    assert fcu == [((9.46, 13.35), (9.46, 12.5)), ((10.5, 12.5), (11.3, 12.5))], "each pad stays joined on its own layer"
    assert any("put its via in or against pad D1.1 (fab refuses a via in an SMD pad of its own net" in f and "to (11.3,12.5)" in f for f in res["snapped"]), res["snapped"]
    assert res["open_after"] == 0 and res["notes"] == [] and _grid_facts(board, res["pieces"]) == []

    neck = _fixture("d14/neck.py", tmp_path)
    _ok(["open", str(neck), "--from", "core"])
    res = _ok(["draw", str(neck), "PWR", "--pts", "20.5375,10@B.Cu;20.5375,3;4,3;4,10@F.Cu;7.49,10", "--dry"])
    (m,) = res["vias_moved"]
    assert (m["pad"], m["from"], m["to"], m["along"]) == ("R2.1", [20.5375, 10.0], [20.5375, 8.55], "leaving"), m
    g1, g2 = res["via_groups"]
    assert g1["barrels"] == [[20.5375, 8.55], [20.5375, 7.6], [20.5375, 6.65], [20.5375, 5.7]], g1
    # the second change, at (4,10), turned 90 degrees: its group's landing would meet a leg there, so the corner is cut
    # and the change sits at the cut's end on the leg its group lies along
    assert g2["at"] == [4.0, 9.85] and g2["barrels"][-1] == [4.0, 9.85], g2
    assert [c.get("layer_change") for c in res["chamfers"]] == [None, None, [4.0, 9.85]], res["chamfers"]

    buck = _copy("buck", tmp_path)
    _ok(["open", str(buck), "--from", "core"])
    res = _ok(["draw", str(buck), "VIN", "--layer", "B.Cu", "--pts", "4.8,8.3@F.Cu;4.8,11.6;9,11.6", "--dry"])
    assert res["vias"] == 0 and res["polylines"][0][0] == [4.8, 8.3, "B.Cu", "F.Cu"], res
    assert "is inside pad J_IN.1, a through-hole pad of VIN on B.Cu and F.Cu: its barrel joins the layers, so no via is placed" in res["snapped"][-1], res["snapped"]


NECK_PTS = "7.49,10;5,10;5,5;20.5,5;20.5,10"
"""The neck fixture's 3 A link (2.276 mm) drawn out of R1.1 west (away from R1.2 [GND], 0.48 mm beside it), round
the top and down into R2.1."""


def test_a_path_wider_than_its_pad_leaves_it_through_a_neck(tmp_path):
    """Decision 1 (docs/direction.md §5b), as the router applies it: a 3 A link (2.276 mm) leaves R1.1, an 0402 pad
    0.64 mm across, 0.48 mm from R1.2 [GND]: at full width the leg is not legal, so draw leaves R1.1 at the pad's own
    width for the shortest step past its edge that makes the copper legal (0.4 mm, within PAD_NECK_MAX_MM) and runs on
    at full width: the router's own neck, (7.49,10)-(6.82,10) at 0.64 mm (test_d14_decisions). The build's neck rule
    (`route_verify.pad_necks`) lists it and refuses nothing. R2.1, narrower than the path too, is entered at full
    width, which is legal there; and at 2 A (1.09 mm) R1.1 needs no neck either."""
    from pcbc.route_verify import gate_roles, pad_necks
    from pcbc.tool import _ctx, session_text

    board = _fixture("d14/neck.py", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "PWR", "--pts", NECK_PTS])
    (nk,) = res["necks"]
    assert {k: nk[k] for k in ("pad", "layer", "width_mm", "across_mm", "length_mm", "into", "at", "to")} == {
        "pad": "R1.1", "layer": "F.Cu", "width_mm": 0.64, "across_mm": 0.64, "length_mm": 0.4, "into": "full-width copper", "at": [7.49, 10.0], "to": [6.82, 10.0]}, nk
    narrow = [(p["a"], p["b"], p["w"]) for p in res["pieces"] if p["kind"] == "seg" and p["w"] < 2.276]
    assert narrow == [([7.49, 10.0], [6.82, 10.0], 0.64)], narrow
    assert any(f.startswith("polyline 1: neck at R1.1 on F.Cu: 0.64 mm wide (R1.1 is 0.64 mm across) for 0.4 mm past its edge, into full-width copper")
               and "not legal: copper against R1.2 [GND]" in f for f in res["snapped"]), res["snapped"]
    assert res["closed"] == ["PWR:R1.1->R2.1"] and max(_turns(res["polylines"][0])) == 45
    ctx = _ctx(board)
    text, _h = session_text(ctx)
    necks, refused = pad_necks(text, ctx.st.job.constraints, gate_roles(text, ctx.st.job.constraints))
    assert [(n["pad"], n["width_mm"], n["length_mm"], n["into"]) for n in necks] == [("R1.1", 0.64, 0.4, "full-width copper")] and refused == [], (necks, refused)

    two = _fixture("d14/neck.py", tmp_path / "2A", [('Path("PWR", "R1.1", "R2.1", amps=3)', 'Path("PWR", "R1.1", "R2.1", amps=2)')])
    _ok(["open", str(two), "--from", "core"])
    res = _ok(["draw", str(two), "PWR", "--pts", NECK_PTS, "--dry"])
    assert res["necks"] == [] and {p["w"] for p in res["pieces"] if p["kind"] == "seg"} == {1.09}, res["necks"]


def test_draw_pair_lays_both_halves_as_one_object_at_the_compiled_pitch(tmp_path):
    """`draw --pair P,N`: the polyline is the pair's centreline, snapped and straightened as any polyline and its turns
    cut to 45 degrees; the halves are its offsets at the compiled pitch (`route_pair.pair_pitch`: 0.127 mm + 0.1554 mm
    gap), so they run parallel and coupled; each half joins its net's pads nearest the centreline's ends, leaving them
    straight, judged with the partner half on the board. Both links close, as locks of their nets. A join whose best way
    would cross a pad of the partner (R2.1's straight north past R1.1) takes the next legal way. Not a pair, a width, a
    layer change: refused."""
    from pcbc.route_pair import offset

    board = _fixture("pair/pair.py", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["draw", str(board), "--pair", "D_P,D_N", "--pts", "6.52,8.52;20,8.5;20,13;32.5,13"])
    assert (res["width_mm"], res["gap_mm"], res["pitch_mm"], res["layer"]) == (0.127, 0.1554, 0.2824, "F.Cu"), res
    assert res["stations"] == {"D_P": ["R1.1", "R3.1"], "D_N": ["R2.1", "R4.1"]}
    assert res["snapped"][0] == "polyline 1 point 1 (6.52,8.52) moved 0.0283 mm to (6.5,8.5): onto the 0.05 mm grid", res["snapped"]
    assert res["centreline"] == [[6.5, 8.5], [19.75, 8.5], [20.0, 8.75], [20.0, 12.75], [20.25, 13.0], [32.5, 13.0]], res["centreline"]
    hp, hn = offset([tuple(p) for p in res["centreline"]], +res["pitch_mm"] / 2.0), offset([tuple(p) for p in res["centreline"]], -res["pitch_mm"] / 2.0)
    for half, want in ((res["halves"]["D_P"], hp), (res["halves"]["D_N"], hn)):
        inner = [list(p) for p in want[1:-1]]
        assert all(p in half for p in inner), (half, inner)  # every corner of the coupled run is the centreline's offset
    assert res["coupled_mm"] > 29 and res["open_after"] == {"D_P": 0, "D_N": 0} and sorted(res["closed"]) == ["D_N:R2.1->R4.1", "D_P:R1.1->R3.1"], res
    assert all(p["w"] == 0.127 for p in res["pieces"]) and {p["net"] for p in res["pieces"]} == {"D_P", "D_N"}
    for half in res["halves"].values():
        assert max(_turns(half)) == 45, _turns(half)
    assert _grid_facts(board, res["pieces"]) == [] and res["notes"] == []
    assert set(_ok(["state", str(board)])["locks"]) == {"D_P", "D_N"}
    _ok(["rip", str(board), res["call"]])
    res = _ok(["draw", str(board), "--pair", "D_P,D_N", "--pts", "6.5,5;32.5,5", "--dry"])
    assert res["halves"]["D_N"][:3] == [[4.44, 10.5], [4.44, 10.13], [6.5, 8.07]], res["halves"]["D_N"]
    code, bad = run(["draw", str(board), "--pair", "D_P,GND", "--pts", "6.5,8.5;32.5,8.5"])
    assert code == 1 and bad["facts"] == ["--pair D_P,GND: board.py declares no Pair of D_P and GND (D_P's partner is D_N)"], bad
    code, bad = run(["draw", str(board), "--pair", "D_P,D_N", "--pts", "6.5,8.5;32.5,8.5", "--width", "0.2"])
    assert code == 1 and bad["facts"][0].startswith("--width: a pair is drawn at its compiled width and gap"), bad
    code, bad = run(["draw", str(board), "--pair", "D_P,D_N", "--pts", "6.5,8.5;20,8.5@B.Cu;32.5,8.5"])
    assert code == 1 and bad["facts"][0].startswith("--pair: a pair is drawn on one layer"), bad


def test_a_reopened_session_keeps_its_build_switches(tmp_path, monkeypatch):
    """Round 7: `pcbc tool open` with no --router/--patterns, and neither PCBC_ROUTER nor PCBC_PATTERNS set, takes the
    switches the session had (and, opening a gen, the ones its route stamp records), so a router-off session re-opened
    stays router-off: its builds lay no searched copper. A flag or the environment still decides when given."""
    from pcbc.tool import remembered_switches

    monkeypatch.delenv("PCBC_ROUTER", raising=False)
    monkeypatch.delenv("PCBC_PATTERNS", raising=False)
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core", "--router", "off", "--patterns", "off"])
    again = _ok(["open", str(board), "--from", "core"])
    assert again["switches"] == {"router": "off", "patterns": "off"}, again
    assert again["switches_from"]["router"].startswith("the previous session (opened "), again["switches_from"]
    pv = _ok(["preview", str(board)])
    assert pv["unrouted"] == ["LED"] and pv["generated"] == {}, "the re-opened session's builds are router-off and patterns-off"
    monkeypatch.setenv("PCBC_ROUTER", "on")
    env = _ok(["open", str(board), "--from", "core"])
    assert env["switches"] == {"router": "on", "patterns": "off"} and env["switches_from"]["router"] == "the environment (PCBC_ROUTER='on')", env
    monkeypatch.delenv("PCBC_ROUTER")
    flag = _ok(["open", str(board), "--from", "core", "--patterns", "on"])
    assert flag["switches"] == {"router": "on", "patterns": "on"} and flag["switches_from"]["patterns"] == "--patterns on", flag
    # opening a gen: the route stamp's environment first (the build that made the gen), then the previous session
    lay = board.parent / "layout" / "blinky"
    (lay / "inputs.json").write_text(json.dumps({"traced": {"env": {"PCBC_ROUTER": "off"}}}))
    got, why = remembered_switches(board, "gen")
    assert got == {"router": "off", "patterns": "on"} and why["router"] == "the last build's route stamp (PCBC_ROUTER='off' when the route stage ran)", (got, why)
    assert remembered_switches(board, "core")[0] == {"router": "on", "patterns": "on"}


NECK_GROUPS = "20.5375,10@B.Cu;20.5375,3;4,3;4,10@F.Cu;7.49,10"
"""The neck fixture's 3 A link with both layer changes where they cannot stay: in R2.1 (its group moves out along the
leg) and on a 90 degree corner (cut, the change at the cut's end), the corners cut, and the neck out of R1.1."""


@pytest.mark.kicad
def test_what_draw_fixes_the_commit_does_not_refuse(tmp_path):
    """The owner's rule end to end (docs/direction.md §0.4b): draw fixes the geometry and the commit does not refuse
    it. A router-off session on the neck fixture draws NECK_GROUPS: groups moved out of a pad and off a corner, three
    corners cut to 45 degrees, the neck at R1.1. The commit, judged by the build's own verdict with KiCad (its DRC,
    track_angle included, and fab's via-in-pad and ampacity gates), writes it; `check` lists the neck."""
    board = _fixture("d14/neck.py", tmp_path)
    _ok(["open", str(board), "--from", "core", "--router", "off"])
    res = _ok(["draw", str(board), "PWR", "--pts", NECK_GROUPS])
    assert len(res["necks"]) == 1 and len(res["vias_moved"]) == 1 and len(res["chamfers"]) == 3 and len(res["via_groups"]) == 2, res
    code, first = run(["commit", str(board)])
    done = first if code == 0 else None
    if done is None:
        assert first["facts"][0].startswith("nothing was written: the build of these locks makes copper the session did not show"), first
        done = _ok(["commit", str(board)])
    assert done["ok"] and "pcbc tool commit: PWR" in (board.parent / "layout.core.py").read_text(), done
    chk = run(["check", str(board)])[1]
    assert [n for n in (chk.get("necks") or []) if n.startswith("PWR: neck at R1.1 on F.Cu: 0.64 mm wide")], chk.get("necks")


TEE_LEADS = ("12.600089,12.430064;12.6,11.6;13.25,10.95;15.55,10.95", "17.39986,12.429898;17.4,11.55;16.8,10.95;15.56,10.95")
TEE_TRUNK = "15.55,10.95;15.55,10.3;19.7,6.15;20.2375,6.15"
"""The tee fixture's VBUS (`tests/fixtures/tee`, J1.VBUS = A4B9 and B4A9, the trunk to R1.1) drawn as the router lays it
(`test_tee.py`: the leads meet the trunk at (15.54,10.968)), at (15.55,10.95) on the 0.05 mm grid: each lead from its pad
to the tee point, the second given 0.01 mm east of it, then the trunk from the point to R1.1."""


def test_draw_lays_a_tee_lead_by_lead_and_its_trunk_at_one_point(tmp_path):
    """trial 3 (router-trial pilot), c3_usb arm B1: `draw` refused every VBUS tee (5 of 5) on the junction rule, the second
    lead meeting the first outside the station's pads, the trunk meeting a lead: the tee's region is read off the board
    only once a lead and a trunk, or two leads, end together, and no call could lay the second piece. A call whose end is a
    tee station's pad (a lead) or its trunk's far station (the trunk) now draws that link, its other end the tee point:
    held there (onto the tee's point, or the end of a lead laid before, within the tee's region), within the station's
    span of every pad, and its junction rule allows exactly the merge inside that point's region."""
    from test_tee import _board

    board = _board(tmp_path / "tee")
    _ok(["open", str(board), "--from", "core", "--router", "off"])
    a = _ok(["draw", str(board), "VBUS", "--pts", TEE_LEADS[0]])
    assert a["link"] == "J1.A4B9~J1.VBUS" and a["tee"] == {"station": "J1.A4B9/J1.B4A9", "as": "lead", "point": [15.55, 10.95], "region_mm": 1.4855}, a
    b = _ok(["draw", str(board), "VBUS", "--pts", TEE_LEADS[1]])
    assert b["link"] == "J1.B4A9~J1.VBUS" and b["tee"]["point"] == [15.55, 10.95], b
    assert b["polylines"][0][-1] == [15.55, 10.95, "F.Cu"] and any("onto the end of the J1.A4B9~J1.VBUS track" in f for f in b["snapped"]), b["snapped"]
    # a trunk that would start anywhere but the tee's point (and farther from it than its region) is refused, naming the
    # point the board has
    code, off = run(["draw", str(board), "VBUS", "--pts", "14.0,9.5;19.7,6.15;20.2375,6.15", "--dry"])
    assert code == 1 and off["facts"] == ["the tee of J1.A4B9/J1.B4A9 has its point at (15.55,10.95) on the board (where its leads' or a lead's and the trunk's tracks end together, route_scene.tee_points); this trunk ends at (14,9.5)"], off
    t = _ok(["draw", str(board), "VBUS", "--pts", TEE_TRUNK])
    assert t["link"] == "J1.A4B9~R1.1" and t["tee"]["as"] == "trunk" and t["open_after"] == 0, t
    assert {round(p["w"], 4) for p in a["pieces"] + b["pieces"]} == {0.4} and {round(p["w"], 4) for p in t["pieces"]} == {0.781}, "each link at its own width"
    facts = _ok(["check", str(board)])["facts"]
    assert not [f for f in facts if "VBUS" in f or "junction" in f or "tee" in f], facts


def test_a_tee_point_past_the_stations_span_is_refused(tmp_path):
    """The tee point sits within the station's span of every pad (`constraints.tee_bound`, the build's `tee_far` rule): a
    lead drawn to a point farther is refused with the distances, before any copper is judged (c3_usb arm B1's first lead
    ended 5.02 mm from J1.A4B9, past the 4.80 mm span: the build's tee_far rule would have failed it). A trunk drawn out of
    a station pad is no tee."""
    from test_tee import _board

    board = _board(tmp_path / "tee")
    _ok(["open", str(board), "--from", "core", "--router", "off"])
    code, res = run(["draw", str(board), "VBUS", "--pts", "12.600089,12.430064;12.6,8.0", "--dry"])
    assert code == 1 and res["facts"] == ["the lead's tee end (12.6,8) is 6.5317 mm from pad J1.B4A9, farther than 4.7998 mm, the span of J1.A4B9/J1.B4A9 (the bound a tee point sits within, constraints.tee_bound)"], res
    # a trunk drawn out of a station pad has no tee point there: the junction rule refuses it as it stands (c3_usb arm B1's
    # first two VBUS calls, J1.B4A9 to U2.1)
    code, res = run(["draw", str(board), "VBUS", "--link", "VBUS:J1.A4B9->R1.1", "--pts", "12.600089,12.430064;12.6,6.15;20.2375,6.15", "--dry"])
    assert code == 1 and "tee" not in res and any(f.startswith("the junction rule: the copper meets J1.A4B9") for f in res["facts"]), res

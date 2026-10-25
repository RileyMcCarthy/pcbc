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

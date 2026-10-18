"""`pcbc tool` (docs/ai-tools.md): the router as a call, on scratch copies of the examples.

Fast (no build, no KiCad): blinky opened `--from core`, where its one link `LED` is open.
Marked `kicad`: the ones that need a build or KiCad's DRC (`PCBC_REQUIRE_KICAD=1`).
"""

from __future__ import annotations

import pickle
import shutil
from pathlib import Path

import pytest

from pcbc.tool import Entry, run, session_dir

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"


def _copy(name: str, dst: Path) -> Path:
    """A scratch copy of `examples/<name>` without its build output (never the example itself)."""
    shutil.copytree(EXAMPLES / name, dst / name, ignore=shutil.ignore_patterns("layout"))
    return dst / name / f"{name}.py"


def _ok(argv):
    code, res = run(argv)
    assert code == 0 and res.get("ok", True), res
    return res


def test_blocked_link_names_its_blocker(tmp_path):
    # A core line across the board between R1.2 and D1.2: LED cannot route on F.Cu alone.
    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    n = len(core.read_text().splitlines()) + 1
    core.write_text(core.read_text() + 'Seg("GND", (10.1, 6.0), (10.1, 19.0), layer="F.Cu", width=0.2, locked=True, id="wall")\n')
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["route", str(board), "LED", "--layers", "F.Cu"])
    assert code == 1 and not res["ok"]
    (row,) = res["routed"]
    assert row["routed"] is False
    assert f"layout.core.py:{n}" in row["fact"]
    assert [b["h"] for b in row["blockers"]] == [f"c{n}"]
    # blockers: the ideal copper (no core) clashes with that line, and says by how much
    got = _ok(["blockers", str(board), "LED", "--layers", "F.Cu", "--ignore-core"])
    (b,) = got["blockers"]
    assert b["h"] == f"c{n}" and b["net"] == "GND" and b["worst"]["rule"] == "copper"
    assert b["worst"]["need_mm"] > b["worst"]["have_mm"]
    # the same link with vias allowed goes round it, and closes the net
    done = _ok(["route", str(board), "LED"])
    assert done["routed"][0]["routed"] and done["routed"][0]["vias"] == 2 and done["open_after"] == 0


def test_route_with_a_waypoint(tmp_path):
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["route", str(board), "LED", "--waypoints", "10.1,13.6"])
    (row,) = res["routed"]
    assert row["routed"] and [leg["ok"] for leg in row["legs"]] == [True, True]
    pts = {tuple(p[k]) for p in row["pieces"] if p["kind"] == "seg" for k in ("a", "b")}
    assert (10.1, 13.6) in pts, "the copper passes the waypoint"
    assert res["open_after"] == 0
    chk = _ok(["check", str(board)])
    assert chk["verdict"] == "in-process: clean", chk["facts"]
    # rip by the call's handle opens the link again
    rip = _ok(["rip", str(board), res["call"]])
    assert rip["open_after"] == {"LED": 1}


def test_options_narrow_and_never_loosen(tmp_path):
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["route", str(board), "LED", "--width", "0.1"])
    assert code == 1 and "narrower than the compiled width 0.16 mm on F.Cu" in res["facts"][0]
    code, res = run(["route", str(board), "LED", "--layers", "In1.Cu"])
    assert code == 1 and "not a layer this link may use" in res["facts"][0]
    wide = _ok(["route", str(board), "LED", "--width", "0.3", "--dry"])
    assert {p["w"] for p in wide["routed"][0]["pieces"] if p["kind"] == "seg"} == {0.3}
    code, res = run(["rip", str(board), "c3"])
    assert code == 1 and "the AI's lock in its own file" in res["facts"][0]


def test_session_refuses_a_source_that_moved(tmp_path):
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    board.write_text(board.read_text() + "\n# an edit\n")
    code, res = run(["state", str(board)])
    assert code == 1 and "blinky.py changed since `pcbc tool open`" in res["facts"][0]


def test_move_rewrites_the_overlay_and_commit_writes_it(tmp_path):
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    mv = _ok(["move", str(board), "D1", "--by", "0.5,0"])
    assert any(m["ref"] == "D1" and m["to"]["at"][0] == pytest.approx(m["from"]["at"][0] + 0.5) for m in mv["moved"])
    real = (board.parent / "layout.core.py").read_text()
    assert "Place('D1', at=" not in real, "the move lives in the overlay until commit"
    _ok(["route", str(board), "LED"])
    com = _ok(["commit", str(board)])
    text = (board.parent / "layout.core.py").read_text()
    assert "Place('D1', at=" in text and all(line in text for line in com["lines"])
    assert not (session_dir(board) / "overlay" / "layout.core.py").exists()
    st = _ok(["state", str(board)])
    assert st["open"] == [] and st["moves"] == {}


@pytest.fixture(scope="module")
def buck_built(tmp_path_factory):
    from pcbc.build import build_job

    board = _copy("buck", tmp_path_factory.mktemp("buck"))
    res = build_job(board, upto="route")
    assert res.get("unrouted") == ["VIN"], res.get("error")
    return board, res


@pytest.mark.kicad
def test_commit_then_build_reproduces_the_committed_copper(buck_built, tmp_path):
    from pcbc.build import build_job
    from pcbc.gen import decompile

    src, base = buck_built
    board = tmp_path / "buck" / "buck.py"
    shutil.copytree(src.parent, board.parent)
    shutil.rmtree(session_dir(board), ignore_errors=True)
    _ok(["open", str(board)])
    rip = _ok(["rip", str(board), "EN"])
    assert rip["open_after"] == {"EN": 1}
    gen_en = _ok(["route", str(board), "EN", "--dry"])["routed"][0]["length_mm"]
    # a waypoint makes the AI's EN differ from the one the batch made
    res = _ok(["route", str(board), "EN", "--waypoints", "17.7,5.3"])
    assert res["routed"][0]["length_mm"] != gen_en
    mine = sorted((p["kind"], p.get("layer"), tuple(p.get("a") or p.get("at")), tuple(p["b"]) if p.get("b") else None, p.get("w") or p.get("size")) for p in res["routed"][0]["pieces"])
    com = _ok(["commit", str(board)])
    assert com["nets"] == ["EN"] and len(com["lines"]) == len(mine)
    out = build_job(board, upto="route")
    assert out.get("unrouted") == base.get("unrouted"), "nothing the batch routed regresses"
    assert (out.get("drc") or {}).get("errors") == {}
    pcb = decompile((board.parent / "layout" / "buck" / "routed" / "layout.kicad_pcb").read_text())
    got = sorted(
        (c.kind, c.layer if c.kind == "seg" else None, (round(c.a[0], 4), round(c.a[1], 4)) if c.kind == "seg" else (round(c.at[0], 4), round(c.at[1], 4)), (round(c.b[0], 4), round(c.b[1], 4)) if c.kind == "seg" else None, round(c.width if c.kind == "seg" else c.size, 4))
        for c in pcb.copper
        if c.net == "EN" and c.kind in ("seg", "via")
    )
    assert got == mine, "the build's EN copper is exactly the committed lines"
    gen = (board.parent / "layout" / "buck" / "routed" / "layout.gen.py").read_text()
    assert 'Seg("EN"' not in gen and 'Via("EN"' not in gen, "no generated copper on the committed net"


@pytest.mark.kicad
def test_check_agrees_with_kicad_on_a_seeded_clearance_error(tmp_path):
    from pcbc.build import build_job
    from pcbc.route_emit import seg_piece

    board = _copy("blinky", tmp_path)
    assert build_job(board, upto="route").get("ok")
    _ok(["open", str(board)])
    assert _ok(["check", str(board)])["verdict"] == "in-process: clean"
    clean = _ok(["kicad", str(board)])
    assert clean["verified"] and clean["drc_errors"] == []
    # seed one GND piece between R1.2 and D1.2, under the LED track: too close to three LED items, touching none
    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    st.entries.append(Entry("t99.1", "t", seg_piece("GND", "route", "F.Cu", (9.9, 12.8), (10.15, 12.8), 0.16, owner="GND"), 99, "seeded"))
    p.write_bytes(pickle.dumps(st))
    chk = _ok(["check", str(board)])
    mine = sorted((round(c["have_mm"], 4), tuple(sorted(h for h in (c["a"]["h"], c["b"]["h"]) if h))) for c in chk["clearance"])
    kic = _ok(["kicad", str(board)])
    assert not kic["verified"]
    import re

    theirs = sorted((float(re.search(r"actual ([0-9.]+) mm", e["text"]).group(1)), tuple(e["handles"])) for e in kic["drc_errors"] if e["text"].startswith("clearance"))
    assert len(mine) == len(theirs) == 3
    assert mine == theirs, (mine, theirs)


@pytest.mark.kicad
def test_spice_b1_on_the_emitted_board(buck_built):
    src, _base = buck_built
    code, res = run(["spice", str(src)])
    assert code == 1 and "has no route stamp" in res["facts"][0]
    code, res = run(["spice", str(src), "--unstamped"])
    by = {r["path"].split(":")[0]: r for r in res["paths"]}
    assert by["5V"]["verdict"] == "pass" and by["SW"]["verdict"] == "pass"
    assert max(p["amps"] for p in by["5V"]["pieces"]) == pytest.approx(2.0, abs=1e-3)
    assert by["VIN"]["verdict"].startswith("fail: no copper joins J_IN.1")


# --- trial 2: the five defects trial 1 found (docs/ai-tools.md §9) -------------------------------------------


def test_a_committed_path_length_is_measured(tmp_path):
    """Defect 1: `path_lengths` measured only generated copper, so buck's 29 mm feedback passed its 15 mm budget
    once committed. A committed link is core copper; its length is measured like the router's."""
    board = _copy("buck", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    got = _ok(["route", str(board), "5V:C_OUT1.1->R_FB_TOP.1"])
    laid = sum(got["routed"][0]["length_mm"].values())
    before = _ok(["check", str(board)])["lengths"]
    assert [(r["line"], round(r["routed_mm"], 2)) for r in before if r["net"] == "5V"] == [(50, round(laid, 2))]
    _ok(["commit", str(board), "--nets", "5V"])
    assert "id='tool-5V-1'" in (board.parent / "layout.core.py").read_text()
    _ok(["open", str(board), "--from", "core"])
    after = _ok(["check", str(board)])["lengths"]
    assert [(r["line"], round(r["routed_mm"], 2)) for r in after if r["net"] == "5V"] == [(50, round(laid, 2))], "the committed copper is the path's"


NODE_DN_CORE = """
Seg('USB_DN', (28.4468, 38.38), (28.4468, 39.1838), layer='F.Cu', width=0.2288, locked=True, id='dn-1')
Seg('USB_DN', (28.4468, 39.1838), (28.2146, 39.416), layer='F.Cu', width=0.2288, locked=True, id='dn-2')
Via('USB_DN', (28.2146, 39.416), size=0.35, drill=0.2, layers=('F.Cu', 'B.Cu'), locked=True, id='dn-3')
Seg('USB_DN', (28.2146, 39.416), (28.0368, 39.2382), layer='B.Cu', width=0.2288, locked=True, id='dn-4')
Seg('USB_DN', (28.0368, 39.2382), (28.0368, 33.3708), layer='B.Cu', width=0.2288, locked=True, id='dn-5')
Via('USB_DN', (28.0368, 33.3708), size=0.35, drill=0.2, layers=('F.Cu', 'B.Cu'), locked=True, id='dn-6')
Seg('USB_DN', (28.0368, 33.3708), (27.9468, 33.9512), layer='F.Cu', width=0.2288, locked=True, id='dn-7')
"""


def test_one_via_budget_for_route_check_and_build(tmp_path):
    """Defect 2: node's USB_DN shipped 4 vias of its Pair's 2: the tool counted the session's vias of the net, the
    batch the vias of one run, and neither the committed core copper. One count (`via_budget`): every via on the
    copper the budget bounds, core included; the search gets what is left and the build's gate refuses more."""
    from pcbc.route_emit import via_piece

    board = _copy("node", tmp_path)
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + NODE_DN_CORE)  # J1.A7 -> U3.4 as trial 1 committed it: 2 vias
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["route", str(board), "USB_DN:U3.4->U1.26", "--dry"])
    (row,) = res["routed"]
    assert row["via_budget"]["spent"] == 2 and row["via_budget"]["left"] == 0, row["via_budget"]
    assert sorted(map(tuple, row["via_budget"]["at"])) == [(28.0368, 33.3708), (28.2146, 39.416)]
    if not row.get("routed"):
        assert "The search could lay no via: 2 vias already count against USB_DN's net budget of 2 vias" in row["fact"]
    else:
        assert row["vias"] == 0
    # a third via on the net: `check` runs the build's gate and states it
    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    st.entries.append(Entry("t99.1", "t", via_piece("USB_DN", "route", (40.0, 30.0), 0.35, 0.2, owner="USB_DN"), 99, "seeded"))
    p.write_bytes(pickle.dumps(st))
    facts = _ok(["check", str(board)])["facts"]
    assert any(f.startswith("a via budget is exceeded: USB_DN: 3 vias count against USB_DN's net budget of 2 vias") for f in facts), facts


def test_route_refuses_what_check_flags_at_a_station(tmp_path, monkeypatch):
    """Defect 3: buck's input feed and the C_IN2.1 -> C_IN1.1 link met 0.2 mm outside C_IN2.1's pad. The router's
    junction region (the pad grown by the net's 0.2 mm) let it through and `check` failed it (R-X4, grown by the
    0.127 mm process floor). `route` now judges a link with the build's own path gates."""
    import pcbc.tool as tool

    board = _copy("buck", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["route", str(board), "VIN:J_IN.1->C_IN2.1", "--waypoints", "19.12,14.226@F.Cu;19.12,9.71@F.Cu"])
    code, res = run(["route", str(board), "VIN:C_IN2.1->C_IN1.1", "--waypoints", "18.87,10.366@F.Cu"])
    (row,) = res["routed"]
    assert code == 1 and row["routed"] is False
    (refused,) = row["clashes"]
    assert refused.startswith("a declared path is not fed in its order: VIN path J_IN.1 -> C_IN2.1 -> C_IN1.1 -> U1.3 (Path line 53)")
    # the same copper laid without that judgement: `check` states the very fact `route` refused it with
    monkeypatch.setattr(tool, "_path_gates_new", lambda ctx, pieces: [])
    _ok(["route", str(board), "VIN:C_IN2.1->C_IN1.1", "--waypoints", "18.87,10.366@F.Cu"])
    monkeypatch.undo()
    _ok(["route", str(board), "VIN"])  # the rest of VIN: `check` leaves an open net's order to the unrouted error
    got = _ok(["check", str(board)])
    assert "VIN" not in got["open"] and refused in got["facts"], got["facts"]


def test_a_failed_route_says_where_the_corridor_runs(tmp_path):
    """Defect 4: a failed search named only what it hit. It now carries the link laid on pads, edge, keepouts and
    core alone, and what of the session board holds that copper (a fact: where, and the gaps)."""
    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    n = len(core.read_text().splitlines()) + 1
    core.write_text(core.read_text() + 'Seg("GND", (10.1, 6.0), (10.1, 19.0), layer="F.Cu", width=0.2, locked=True, id="wall")\n')
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["route", str(board), "LED", "--layers", "F.Cu"])
    (row,) = res["routed"]
    assert code == 1 and not row["routed"]
    # with the core wall in the bare scene too, the ideal itself does not route; without it, it does: the core is named
    assert "even on pads, edge, keepouts and core copper alone the link does not route; on pads, edge and keepouts alone it does: the obstacle is the core copper" in row["corridor"], row["corridor"]
    # without the wall, the corridor runs straight and is held by nothing; with a session piece across it, by it
    core.write_text(core.read_text().replace('Seg("GND", (10.1, 6.0), (10.1, 19.0), layer="F.Cu", width=0.2, locked=True, id="wall")\n', ""))
    _ok(["open", str(board), "--from", "core"])
    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    from pcbc.route_emit import seg_piece

    st.entries.append(Entry("t99.1", "t", seg_piece("GND", "route", "F.Cu", (10.1, 6.0), (10.1, 19.0), 0.2, owner="GND"), 99, "seeded"))
    p.write_bytes(pickle.dumps(st))
    code, res = run(["route", str(board), "LED", "--layers", "F.Cu"])
    (row,) = res["routed"]
    assert code == 1 and "alone the cheapest copper runs (" in row["corridor"] and "held by t99.1 [GND] track at (10.1," in row["corridor"], row["corridor"]
    assert row["corridor_through"][0][2] == "F.Cu" and row["corridor_s"] < 5.0


def test_junction_rule_clips_only_near_foreign_copper(monkeypatch):
    """Defect 4 (cost): the junction rule clipped every candidate leg against the allowed pads (a 64-step
    bisection each) before asking whether any foreign copper was near; a link into a pad other copper of its net
    already reached ran at half speed (buck VIN, 109,596 expansions: 8.8 s, now 3.7 s, the same copper)."""
    import pcbc.route_geom as rg
    from pcbc.route_emit import seg_piece
    from pcbc.route_geom import track_shape
    from pcbc.route_scene import Item, JunctionRule, Scene

    calls = []
    real = rg.clip_outside
    monkeypatch.setattr(rg, "clip_outside", lambda *a, **k: calls.append(1) or real(*a, **k))
    sc = Scene.__new__(Scene)
    pad = track_shape((0.0, 0.0), (0.0, 0.0), 0.5)
    rule = JunctionRule("N", "A~B", frozenset({"C~D"}), True, frozenset(), (pad,), 0.2)
    far = [seg_piece("N", "route", "F.Cu", (20.0, 0.0), (30.0, 0.0), 0.2)]
    sc.items = [Item(0, "track", "N", frozenset({"F.Cu"}), track_shape((0.0, 5.0), (0.0, 9.0), 0.2), None, None, "x", link="C~D")]
    sc.layers = ("F.Cu", "B.Cu")
    monkeypatch.setattr(Scene, "query", lambda self, L, box, pad_: tuple(i for i, it in enumerate(self.items) if not (box[2] + pad_ < it.box()[0] or it.box()[2] < box[0] - pad_ or box[3] + pad_ < it.box()[1] or it.box()[3] < box[1] - pad_)))
    assert rule.clashes(sc, far) is None
    assert calls == [], "nothing foreign near the piece: nothing clipped"
    near = [seg_piece("N", "route", "F.Cu", (0.0, 0.0), (0.0, 7.0), 0.2)]
    assert rule.clashes(sc, near) == 0, "the foreign track it overlaps outside the pad"


def test_open_keeps_the_journal_and_show_names_parts_and_nets(tmp_path):
    """Defect 5: `open` emptied the journal; `show` drew no part references and coloured copper by layer only."""
    import json

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["state", str(board)])
    _ok(["open", str(board), "--from", "core"])
    rows = [json.loads(x) for x in (session_dir(board) / "journal.jsonl").read_text().splitlines()]
    assert [r["cmd"] for r in rows] == ["open", "state", "open"]
    assert rows[0]["session"] == rows[1]["session"] != rows[2]["session"]
    shown = _ok(["show", str(board), "0,0,40,40"])
    assert {"R1", "D1"} <= set(shown["refs"])
    assert {"LED", "VCC", "GND"} <= set(shown["nets"]) and len(set(shown["nets"].values())) == len(shown["nets"]), "one colour per net"


def test_route_merges_copper_laid_over_itself(tmp_path):
    """Defect 5: two links of one net laid over each other stayed in the session and were committed as two locked
    lines (c3_usb VBUS, U2.1 -> C_VBUS_HF.1). The batch's `merge_overlaps` now runs on the net after each route."""
    from pcbc.route_emit import seg_piece

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    got = _ok(["route", str(board), "LED", "--layers", "F.Cu"])
    segs = [p for p in got["routed"][0]["pieces"] if p["kind"] == "seg"]
    longest = max(segs, key=lambda p: p["len"])
    a, b = longest["a"], longest["b"]
    inner = ((a[0] * 0.75 + b[0] * 0.25), (a[1] * 0.75 + b[1] * 0.25)), ((a[0] * 0.25 + b[0] * 0.75), (a[1] * 0.25 + b[1] * 0.75))
    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    st.entries.append(Entry("t99.1", "t", seg_piece("LED", "route", "F.Cu", inner[0], inner[1], longest["w"], owner="LED"), 99, "seeded"))
    p.write_bytes(pickle.dumps(st))
    import pcbc.tool as tool

    ctx = tool._ctx(board)
    done = tool.merge_net(ctx, "LED")
    assert done and done[0]["handles_dropped"] == ["t99.1"], done
    assert all(e.h != "t99.1" for e in ctx.st.entries)


def test_spice_reads_a_one_node_deck_and_feeds_every_pad_of_a_station(tmp_path):
    """Defect 5: bench B1 read `print all`, which names a lone node's voltage `all`, so node's 1 A LOAD path was
    judged at 0 A; and a multi-pad station was fed from its first pad only (c3_usb VBUS: `no copper joins`)."""
    from pcbc.tool_spice import STATION_OHMS, solve, station_nodes

    v = solve([("a", "ref", 0.00387, ("seg", "s1"))], [("a", "ref", 1.0)], "ref", tmp_path / "one")
    assert v["a"] == pytest.approx(0.00387, rel=1e-6)
    # a station of two pads, each with its own copper to the far end: the current splits by the copper
    node_of = {"J1.A": "pa", "J1.B": "pb", "U1.1": "far"}
    st_nodes, ties = station_nodes((("J1.A", "J1.B"), ("U1.1",)), ("J1.VBUS", "U1.VIN"), node_of)
    assert st_nodes[1] == "far" and {(t[1], t[2]) for t in ties} == {("pa", "J1.A"), ("pb", "J1.B")}
    res = [("pa", "far", 0.010, ("seg", "a")), ("pb", "far", 0.030, ("seg", "b"))] + [(s, n, STATION_OHMS, ("station", pid)) for s, n, pid in ties]
    v = solve(res, [(st_nodes[0], "far", 1.0)], "far", tmp_path / "two")
    share = {pid: abs(v[s] - v[n]) / STATION_OHMS for s, n, pid in ties}
    assert share["J1.A"] == pytest.approx(0.75, rel=1e-3) and share["J1.B"] == pytest.approx(0.25, rel=1e-3)


def test_the_batch_router_spends_the_same_budget(tmp_path, monkeypatch):
    """Defect 2, the batch's side: `route_nets` counted only the vias it laid in the run, so with USB_DN's two
    committed vias it still offered each link 2. It now offers what `via_budget` leaves: none."""
    import pcbc.route_native as rn
    import pcbc.tool as tool

    board = _copy("node", tmp_path)
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + NODE_DN_CORE)
    _ok(["open", str(board), "--from", "core"])
    ctx = tool._ctx(board)
    seen = []
    real = rn._link

    def spy(scene, nc, layers, ta, tb, left, *a, **k):
        if nc.net == "USB_DN":
            seen.append((ta.owner, tb.owner, left))
        return real(scene, nc, layers, ta, tb, left, *a, **k)

    monkeypatch.setattr(rn, "_link", spy)
    made = rn.route_nets(ctx.design, ctx.st.job, ctx.scene, name="node", out=rn.RouteOut(), order=["USB_DN"], core_tracks=ctx.core_tracks)
    assert seen and all(left == 0 for _a, _b, left in seen), seen
    assert not [p for p in made if p.net == "USB_DN" and p.kind == "via"]


def test_channels_region_lists_the_pads_in_it(tmp_path):
    """`channels --region` filtered escapes by the gate's label as if it were a point, and raised a TypeError."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    got = _ok(["channels", str(board), "--region", "0,0,40,40"])
    assert got["escapes"] and all(0 <= e["pad_at"][0] <= 40 and 0 <= e["pad_at"][1] <= 40 for e in got["escapes"])
    none = _ok(["channels", str(board), "--region", "900,900,901,901"])
    assert none["escapes"] == []


def test_a_path_length_counts_a_shared_piece_once(monkeypatch):
    """Defect 1: with core copper in `gate_roles`, a piece two links of one path both lie on comes as one item per
    link (`core_link_items`); the path's length counts it once."""
    from types import SimpleNamespace as NS

    from pcbc.route_emit import Sidecar
    from pcbc.route_verify import path_lengths

    seg = lambda u, owner, a, b: {"key": ["seg", "F.Cu", list(a), list(b), 0.2], "uuid": u, "reason": "core", "net": "N", "owner": owner, "w": 0.2, "drill": 0.0}  # noqa: E731
    items = [seg("u1", "a~b", (0, 0), (6, 0)), seg("u1", "b~c", (0, 0), (6, 0)), seg("u2", "b~c", (6, 0), (6, 3))]
    monkeypatch.setattr("pcbc.route_verify.gate_roles", lambda text, cs: Sidecar(items=items, refusals=[]))
    path = NS(length_mm=8.0, links=(NS(key="a~b", join=False), NS(key="b~c", join=False)), line=7, written=("a", "b", "c"), kind=None, length_src="Path line 7")
    (row,) = path_lengths("", NS(constraints=[NS(net="N", paths=[path])]))
    assert row["routed_mm"] == 9.0

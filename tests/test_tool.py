"""`pcbc tool` (docs/ai-tools.md): the router as a call, on scratch copies of the examples.

Fast (no build, no KiCad): blinky opened `--from core`, where its one link `LED` is open.
Marked `kicad`: the ones that need a build or KiCad's DRC (`PCBC_REQUIRE_KICAD=1`).
"""

from __future__ import annotations

import pickle
from types import SimpleNamespace
import shutil
from pathlib import Path

import pytest

from pcbc.tool import Entry, run, session_dir

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"


def _copy(name: str, dst: Path) -> Path:
    """A scratch copy of `examples/<name>` without its build output (never the example itself)."""
    shutil.copytree(EXAMPLES / name, dst / name, ignore=shutil.ignore_patterns("layout"))
    return dst / name / f"{name}.py"


BY_BUILDS = " (builds of the candidate without groups of its lines, halved down from the groups on its nets)"
"""How a commit's fact says its cause was found by builds (`tool.attribute`)."""


def _ok(argv):
    code, res = run(argv)
    assert code == 0 and res.get("ok", True), res
    return res


def _dry_lines(board, *extra):
    """The lines a commit would write (`commit --dry`), whether or not it would write them now: on a session whose
    preview is not current a dry commit is not ok (it cannot know what the build lays), and still prints its lines."""
    code, res = run(["commit", str(board), *extra, "--dry"])
    assert "lines" in res, res
    return res["lines"]


WALL = 'Seg("GND", (9.9, 4.0), (9.9, 21.0), layer="F.Cu", width=0.2, locked=True, id="wall")\n'
"""blinky: a GND core line across the board between R1.2 and D1.1, the LED link's two pads (0.37 mm apart since D1 is
the KT-0603R land at 90 degrees, parts-r3; the line was (10.1, 6.0)-(10.1, 19.0) between R1.2 and the Led() footprint's
D1.2 before). It runs past the outline the placement derives (y 5.2 to 20.0), so with the margin the derived outline
keeps round core copper no F.Cu path passes its ends."""


def test_blocked_link_names_its_blocker(tmp_path):
    # A core line across the board between R1.2 and D1.1: LED cannot route on F.Cu alone.
    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    n = len(core.read_text().splitlines()) + 1
    core.write_text(core.read_text() + WALL)
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["route", str(board), "LED", "--layers", "F.Cu"])
    assert code == 1 and not res["ok"]
    (row,) = res["routed"]
    assert row["routed"] is False
    assert f"layout.core.py:{n}" in row["fact"]
    # The wall is named first, by the most cells. Since 1bb93a8 (a failed link names what blocked its search, not what
    # refused its stubs or direct paths) a search walled in by the lattice names what holds the cells within 1 mm of the
    # two ends (`route_native._corridor_blockers`): here the wall, then FID3's mask keepout and the pads R1.1 and D1.2 beside
    # the two ends (measured on dev-next 4a4f429's placement, verify/r4-tools/; it was the wall alone, [c5], on 2446c83's).
    assert [b["h"] for b in row["blockers"]] == [f"c{n}", "keepout:FID3_mask", "pad:R1.1", "pad:D1.2"], row["blockers"]
    # blockers: the ideal copper (no core) clashes with that line, and says by how much
    got = _ok(["blockers", str(board), "LED", "--layers", "F.Cu", "--ignore-core"])
    (b,) = got["blockers"]
    assert b["h"] == f"c{n}" and b["net"] == "GND" and b["worst"]["rule"] == "copper"
    assert b["worst"]["need_mm"] > b["worst"]["have_mm"]
    # the same link with vias allowed goes round it, and closes the net
    done = _ok(["route", str(board), "LED"])
    assert done["routed"][0]["routed"] and done["routed"][0]["vias"] == 2 and done["open_after"] == 0


HOP_D1 = ('Place("D1", to="R1.2", reason="LED beside its resistor")', 'Place("D1", to="R1.2", gap=0.5, reason="LED beside its resistor")')
"""blinky's D1 line, and the same line 0.5 mm further from R1.2. On the example's own placement (dev-next 4a4f429: D1.1
0.37 mm from R1.2, the KT-0603R land at 90 degrees) the hop pattern refuses LED ("no candidate": every candidate left a
leg under 0.2 mm) and the router lays it (role `route`), so a lock on LED leaves no pattern to add copper beside it. With
the gap the pads are 0.67 mm apart, as on 2446c83's placement (0.6 mm), the hop pattern lays LED, and ai-tools.md §8.3
Q3 (a pattern adds copper beside a commit) is measured there."""


def _blinky_hop(tmp_path):
    """A scratch copy of blinky with D1 placed where the hop pattern lays LED (`HOP_D1`)."""
    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    assert HOP_D1[0] in core.read_text()
    core.write_text(core.read_text().replace(*HOP_D1))
    return board


def test_route_with_a_waypoint(tmp_path):
    board = _blinky_hop(tmp_path)
    _ok(["open", str(board), "--from", "core"])
    res = _ok(["route", str(board), "LED", "--waypoints", "10.05,13.6"])
    (row,) = res["routed"]
    assert row["routed"] and [leg["ok"] for leg in row["legs"]] == [True, True]
    pts = {tuple(p[k]) for p in row["pieces"] if p["kind"] == "seg" for k in ("a", "b")}
    assert (10.05, 13.6) in pts, "the copper passes the waypoint"
    assert res["open_after"] == 0
    code, chk = run(["check", str(board)])
    assert chk["verdict"] != "in-process: clean" and chk["facts"][0].startswith("the session shows no generated copper"), "no build of the locks shown yet"
    pv = _ok(["preview", str(board)])
    assert pv["generated"]["LED"] == {"hop": 1}, "the build's hop lays D1.1 -> R1.2 beside the lock (ai-tools.md §8.3 Q3), and the session shows it"
    chk = _ok(["check", str(board)])
    assert chk["verdict"] == "in-process: clean", chk["facts"]
    # rip by the call's handle: the generated hop still joins LED
    rip = _ok(["rip", str(board), res["call"]])
    assert rip["open_after"] == {"LED": 0} and rip["preview_current"] is False


def test_a_repeated_waypoint_is_refused_with_a_fact(tmp_path, monkeypatch):
    """r4's refuter (R1buck): `route EN --waypoints "17.382,6.372@B.Cu;17.382,6.372@B.Cu"` exited 1 with an IndexError
    traceback (`arrive = runs[-1][0]`): the leg between two waypoints at one point has no length and the search returns
    no run for it. `route` refuses it with a fact, on any layers (with two, the search looped away and back to change
    layer, verify/r5-tools/w-repeat-before.log), and a leg whose search returns no copper is a refusal, not a crash."""
    from pcbc import tool as T

    board = _blinky_hop(tmp_path)
    _ok(["open", str(board), "--from", "core"])
    for ways, on in (("10.05,13.6;10.05,13.6", ""), ("10.05,13.6@F.Cu;10.05,13.6@B.Cu", " on F.Cu and B.Cu"), ("10.05,12;10.05,13.6@F.Cu;10.05,13.6", " on F.Cu and any layer")):
        code, res = run(["route", str(board), "LED", "--waypoints", ways, "--dry"])
        k = 1 if ways.startswith("10.05,13.6") else 2
        assert code == 1 and res["facts"] == [f"--waypoints: waypoints {k} and {k + 1} are the same point (10.05,13.6){on}: the leg between them has no length; give the point once (x,y@L names the layer the copper passes it on)"], res
    # a point given twice, not one after the other, is two legs of copper
    assert T.waypoint_repeats([((1.0, 2.0), None), ((3.0, 2.0), None), ((1.0, 2.0), None)]) == []
    # the guard behind it: a leg the search lays no copper for is refused, named. On buck the search returned no run for
    # the repeated B.Cu point; on blinky's F.Cu it returns the point's own one-point run, so the search is made to
    # answer as it did on buck
    import pcbc.route_cost as rc

    real = rc.Router.link
    monkeypatch.setattr(rc.Router, "link", lambda self, a, b, **kw: [] if a == b else real(self, a, b, **kw))
    monkeypatch.setattr(T, "waypoint_repeats", lambda ways: [])
    code, res = run(["route", str(board), "LED", "--waypoints", "10.05,13.6@F.Cu;10.05,13.6@F.Cu", "--dry"])
    assert code == 1 and res["facts"] == ["--waypoints: leg 2 of 3 (waypoint 1 (10.05,13.6) -> waypoint 2 (10.05,13.6)): the search returned no copper for it (a leg of no length); give the point once"], res
    assert _ok(["state", str(board)])["open"], "nothing was laid"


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


def test_session_refuses_a_file_board_py_or_a_core_helper_reads_that_moved(tmp_path):
    """r5b refute: the session compared only board.py, layout.core.py, the part files and the modules. A file board.py
    reads (the LED net's requirements from a JSON file) changed, no call was refused, and the baseline built before it
    judged a commit that opened LED as no worse: written ok:true, while the build of the file as it is routes LED. Every
    input the build stamps is the session's: board.py's reads and layout.core.py's (a helper it imports, a file it
    opens), and pcbc's own code."""
    from pcbc.tool import _rest_sha

    board = _copy("blinky", tmp_path)
    req = board.parent / "led_req.json"
    req.write_text('{"kind": "digital"}\n')
    board.write_text("import json, os\n" + board.read_text().replace(
        'NetReq("LED", kind="digital")', 'NetReq("LED", **json.load(open(os.path.join(os.path.dirname(__file__), "led_req.json"))))'))
    core = board.parent / "layout.core.py"
    (board.parent / "corehelp.json").write_text('{"left": 8}\n')
    core.write_text("import json, os\n_LEFT = json.load(open(os.path.join(os.path.dirname(__file__), 'corehelp.json')))['left']\n"
                    + core.read_text().replace("left=8,", "left=_LEFT,"))
    _ok(["open", str(board), "--from", "core"])
    rest = _rest_sha(board)
    _ok(["state", str(board)])
    req.write_text('{"kind": "analog", "keep_clear_of": "VCC", "keep_clear_mm": 3}\n')
    code, res = run(["state", str(board)])
    assert code == 1 and "led_req.json changed since `pcbc tool open` (a file loading blinky.py opened; edited)" in res["facts"][0], res
    assert _rest_sha(board) != rest  # a baseline held for the old file is not the file's now (`baseline_profile`)
    req.write_text('{"kind": "digital"}\n')
    assert _rest_sha(board) == rest
    _ok(["state", str(board)])
    (board.parent / "corehelp.json").write_text('{"left": 8.0}\n')
    code, res = run(["state", str(board)])
    assert code == 1 and "corehelp.json changed since `pcbc tool open` (a file loading layout.core.py opened; edited)" in res["facts"][0], res
    assert _rest_sha(board) != rest


@pytest.mark.kicad
def test_move_rewrites_the_overlay_and_commit_writes_it(tmp_path):
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    # the fiducials take the free spots the placement leaves: round 8, a move moves them only when the call accepts it
    assert run(["move", str(board), "D1", "--by", "0.5,0"])[0] == 1
    mv = _ok(["move", str(board), "D1", "--by", "0.5,0", "--accept", "FID*"])
    assert any(m["ref"] == "D1" and m["to"]["at"][0] == pytest.approx(m["from"]["at"][0] + 0.5) for m in mv["moved"])
    assert {m["why"] for m in mv["moved"] if m["ref"] != "D1"} == {"accepted (--accept FID*)"}, mv["moved"]
    real = (board.parent / "layout.core.py").read_text()
    assert "Place('D1', at=" not in real, "the move lives in the overlay until commit"
    _ok(["route", str(board), "LED"])
    code, first = run(["commit", str(board)])
    assert code == 1 and first["facts"][0].startswith("nothing was written: the build of these locks makes copper the session did not show"), first
    assert "Place('D1', at=" not in (board.parent / "layout.core.py").read_text()
    com = _ok(["commit", str(board)])  # the session shows that build now: the same commit writes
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
    # every bend 45 degrees, every leg on the router's lattice (no new KiCad track_angle or track_segment_length item); on
    # 2446c83's placement "16.6,7.0@B.Cu", which since r3-grid the leg reaches with a 0.028 mm sub-grid jog, a micro segment
    res = _ok(["route", str(board), "EN", "--waypoints", "17.382,6.372@B.Cu"])
    assert res["routed"][0]["length_mm"] != gen_en
    mine = sorted((p["kind"], p.get("layer"), tuple(p.get("a") or p.get("at")), tuple(p["b"]) if p.get("b") else None, p.get("w") or p.get("size")) for p in res["routed"][0]["pieces"])
    _ok(["preview", str(board)])
    com = _ok(["commit", str(board)])
    assert com["nets"] == ["EN"] and len(com["lines"]) == len(mine)
    out = build_job(board, upto="route")
    lay = board.parent / "layout" / "buck"
    assert (lay / "routed" / "layout.gen.py").read_bytes() == (lay / "tool" / "preview" / "layout.gen.py").read_bytes(), "the build's gen is the session's"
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
    # seed one GND piece between R1.2 and D1.1, under the LED track: too close to three LED items, touching none (the
    # pads are 0.37 mm apart on this placement, `HOP_D1`; it was (9.9, 12.8)-(10.15, 12.8) between R1.2 and the Led()
    # footprint's D1.2, 0.6 mm apart, on 2446c83's)
    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    st.entries.append(Entry("t99.1", "t", seg_piece("GND", "route", "F.Cu", (9.85, 12.8), (9.98, 12.8), 0.16, owner="GND"), 99, "seeded"))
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
    lines = _dry_lines(board, "--nets", "5V")
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + "\n".join(lines) + "\n")  # the lines `commit` writes, without its build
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
    # The feed enters C_IN2.1 from the left along its axis y=9.5, as the router lays it; the next link leaves the pad the
    # same way and turns 0.2 mm outside its left edge (x 18.45), on the feed's copper. On 2446c83's placement the feed came
    # up x=19.12 and the link left the pad's bottom edge ("19.12,14.226;19.12,9.71" and "18.87,10.366"); a pad is entered
    # only along an axis through its centre since r3-grid, and x=18.95 from below passes C_IN1.1 within the junction rule.
    _ok(["route", str(board), "VIN:J_IN.1->C_IN2.1"])
    code, res = run(["route", str(board), "VIN:C_IN2.1->C_IN1.1", "--waypoints", "18.25,9.5@F.Cu"])
    (row,) = res["routed"]
    assert code == 1 and row["routed"] is False
    (refused,) = row["clashes"]
    assert refused.startswith("a declared path is not fed in its order: VIN path J_IN.1 -> C_IN2.1 -> C_IN1.1 -> U1.3 (Path line 53)")
    # the same copper laid without that judgement: `check` states the very fact `route` refused it with
    monkeypatch.setattr(tool, "_path_gates_new", lambda ctx, pieces: [])
    _ok(["route", str(board), "VIN:C_IN2.1->C_IN1.1", "--waypoints", "18.25,9.5@F.Cu"])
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
    core.write_text(core.read_text() + WALL)
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["route", str(board), "LED", "--layers", "F.Cu"])
    (row,) = res["routed"]
    assert code == 1 and not row["routed"]
    # with the core wall in the bare scene too, the ideal itself does not route; without it, it does: the core is named
    assert "even on pads, edge, keepouts and core copper alone the link does not route; on pads, edge and keepouts alone it does: the obstacle is the core copper" in row["corridor"], row["corridor"]
    # without the wall, the corridor runs straight and is held by nothing; with a session piece across it, by it
    core.write_text(core.read_text().replace(WALL, ""))
    _ok(["open", str(board), "--from", "core"])
    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    from pcbc.route_emit import seg_piece

    st.entries.append(Entry("t99.1", "t", seg_piece("GND", "route", "F.Cu", (9.9, 4.0), (9.9, 21.0), 0.2, owner="GND"), 99, "seeded"))
    p.write_bytes(pickle.dumps(st))
    code, res = run(["route", str(board), "LED", "--layers", "F.Cu"])
    (row,) = res["routed"]
    assert code == 1 and "alone the cheapest copper runs (" in row["corridor"] and "held by t99.1 [GND] track at (9.9," in row["corridor"], row["corridor"]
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
    path = NS(length_mm=8.0, links=(NS(key="a~b", join=False, lead=False), NS(key="b~c", join=False, lead=False)), line=7, written=("a", "b", "c"), kind=None, length_src="Path line 7")
    (row,) = path_lengths("", NS(constraints=[NS(net="N", paths=[path])], tees=lambda net: {}))  # no tee: `ConstraintSet.tees` (router-r3)
    assert row["routed_mm"] == 9.0


# --- trial 3: the four gaps trial 2 found (docs/ai-tools.md §10) ---------------------------------------------


def _blinky_built(tmp_path):
    """blinky as the batch builds it, with D1 where the hop pattern lays LED (`HOP_D1`), opened from its gen: GND's two
    taps and LED's hop are generated copper."""
    from pcbc.build import build_job

    board = _blinky_hop(tmp_path)
    assert build_job(board, upto="route").get("ok")
    return board


@pytest.mark.kicad
def test_commit_writes_only_a_build_the_session_shows(tmp_path):
    """Gap 1: c3_usb's build re-laid a GND tap the session had ripped and moved a USB_DP leg 0.51 mm round it; the
    session never saw either. A commit now writes only a layout.core.py whose build the session shows: when the
    generated copper shown is not the build of the locks, it runs the build's own route stage first, and if that
    lays anything the session did not show, it writes nothing and shows it. After the commit the build's gen is the
    session's, byte for byte, and so is every copper node of the board."""
    from pcbc.build import build_job
    from pcbc.gen import decompile

    board = _blinky_built(tmp_path)
    opened = _ok(["open", str(board)])
    assert opened["generated"] == {"GND": {"tap": 2}, "LED": {"hop": 1}} and opened["preview_current"]
    # rip the generated GND tap (as c3_usb's session did), and lay LED round a reserved spot
    gnd = [e.h for e in pickle.loads((session_dir(board) / "session.pkl").read_bytes()).entries if e.piece.net == "GND"]
    _ok(["rip", str(board), *gnd])
    _ok(["rip", str(board), "LED"])
    _ok(["route", str(board), "LED", "--waypoints", LED_ROUND, "--reserve-via", LED_SPOT])  # 45-degree bends (a 90-degree one is a new KiCad track_angle item, which a commit refuses)
    code, first = run(["commit", str(board)])
    assert code == 1 and first["facts"][0].startswith("nothing was written"), first
    assert any(f.startswith("GND: the build lays 1 track") and "tap" in f for f in first["facts"]), first["facts"]
    assert "pcbc tool commit" not in (board.parent / "layout.core.py").read_text()
    state = _ok(["state", str(board)])
    assert state["generated"]["GND"] == {"tap": 2} and state["preview"]["current"], "the session shows the tap the build lays"
    assert _ok(["check", str(board)])["verdict"] == "in-process: clean"
    _ok(["commit", str(board)])
    ctx = __import__("pcbc.tool", fromlist=["_ctx"])._ctx(board)
    from pcbc.tool import session_text

    shown, _h = session_text(ctx)
    out = build_job(board, upto="route")
    assert out.get("ok"), out.get("error")
    lay = board.parent / "layout" / "blinky"
    assert (lay / "routed" / "layout.gen.py").read_bytes() == (lay / "tool" / "preview" / "layout.gen.py").read_bytes()
    built = (lay / "routed" / "layout.kicad_pcb").read_text()
    key = lambda t: sorted(repr((c.kind, c.net, c.layer, c.a, c.b, c.at, c.width, c.size, c.drill, c.layers, c.uuid)) for c in decompile(t).copper if c.kind in ("seg", "via", "arc"))  # noqa: E731
    assert key(shown) == key(built), "every track and via the build laid is one the session showed, and no other"
    # the reserved spot, committed as a core rule area, is kept clear by the build too (its hop would run through it)
    from pcbc.route_geom import gap, track_shape, via_shape

    spot = via_shape(tuple(map(float, LED_SPOT.split(","))), 0.5 + 2 * 0.16)
    near = [c for c in decompile(built).copper if c.kind == "seg" and gap(track_shape(c.a, c.b, c.width), spot) < -1e-6]
    assert near == [], near


def test_preview_shows_what_the_build_lays_and_a_lock_takes_it(tmp_path):
    """Gap 1, in process (no KiCad): `preview` replaces the generated copper with the build's of the session's locks,
    so `state`, `show` and `check` see it; `lock` takes a generated piece as the AI's own, which `commit` writes."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    assert _ok(["state", str(board)])["preview"]["current"] is False
    pv = _ok(["preview", str(board)])
    # LED is the router's on the example's own placement (`HOP_D1`): one track, role `route` (a `hop` on 2446c83's)
    assert pv["generated"] == {"GND": {"tap": 2}, "LED": {"route": 1}}, pv["generated"]
    assert any(c.startswith("LED: the build lays 1 track (g") for c in pv["changes"]), pv["changes"]
    st = _ok(["state", str(board)])
    assert st["preview"]["current"] and st["open"] == [] and st["generated"]["LED"] == {"route": 1}
    hop = next(e.h for e in pickle.loads((session_dir(board) / "session.pkl").read_bytes()).entries if e.piece.net == "LED")
    lk = _ok(["lock", str(board), hop])
    assert list(lk["locked"]) == [hop] and lk["locked"][hop].startswith("t")
    code, dry = run(["commit", str(board), "--dry"])
    assert [ln.split(",")[0] for ln in dry["lines"]] == ["Seg('LED'"], dry["lines"]
    assert code == 1 and dry["facts"][0].startswith("the generated copper the session shows is not the build of its locks"), "the lock made the preview stale: a dry commit cannot say ok"
    code, res = run(["lock", str(board), lk["locked"][hop]])
    assert code == 1 and "already the AI's" in res["facts"][0]


def test_preview_places_the_candidate_as_the_build_does(tmp_path, monkeypatch):
    """Gap 1: the build places the board from the layout.core.py it reads, and a derived outline's routing box holds
    the core copper (`pcb_place`), so the preview places again from the candidate, locks included, not from the
    session's placement."""
    import pcbc.place_native as pn

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["route", str(board), "LED"])
    seen = []
    real = pn.place
    monkeypatch.setattr(pn, "place", lambda design, **k: seen.append(sorted(c.id for c in design.copper if c.source == "core")) or real(design, **k))
    _ok(["preview", str(board)])
    assert len(seen) == 1 and seen[0] and all(i.startswith("tool-LED-t") for i in seen[0]), seen


def test_commit_nets_refuses_a_lock_it_leaves_out(tmp_path):
    """Gap 2: a commit is the whole of the session's locks, so its build is the board the session shows; `--nets`
    names them, and a lock outside it is a fact, not a silent omission the build would then route over."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["route", str(board), "LED"])
    _ok(["reserve", str(board), "14.5,9.5", "--net", "GND"])
    code, res = run(["commit", str(board), "--nets", "LED", "--dry"])
    assert code == 1 and "these are outside --nets: GND (r" in res["facts"][0], res
    code, res = run(["commit", str(board), "--nets", "VCC", "--dry"])
    assert code == 1 and res["facts"][0] == "--nets VCC: the session holds no lock on it"


def _ids(lines):
    import re

    return [re.search(r"id='([^']+)'", ln).group(1) for ln in lines]


@pytest.mark.kicad
def test_uncommit_takes_lines_back_into_the_session(tmp_path):
    """Gap 2: undoing or narrowing a commit took a hand edit of layout.core.py. `uncommit NET` / `uncommit c<a>-c<b>`
    takes the lines back into the session as tool pieces (journaled), where they can be ripped or committed again; a
    Place line or a multi-line call is refused with its line.

    Trial 3 (defect 4): uncommit wrote layout.core.py with no preview, so a build before the next commit was a board
    nobody had seen; and every round trip gave the same copper new ids, so new uuids. Now uncommit only stages: the
    file changes at the next commit, which writes only a build the session shows; and a line that comes back unchanged
    is written with the id it had."""
    import json

    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board), "--from", "core"])
    _ok(["route", str(board), "LED"])
    _ok(["preview", str(board)])
    com = _ok(["commit", str(board)])
    committed = core.read_text()
    first, n = com["first_line"], len(com["lines"])
    assert all(ln in committed for ln in com["lines"])
    code, res = run(["uncommit", str(board), "c3-c4"])
    assert code == 1 and "layout.core.py:3: Place(...) is not a Seg, a Via, an Omit or a reserved via spot" in res["facts"][0]
    got = _ok(["uncommit", str(board), f"c{first}-c{first + n - 1}"])
    assert [r["line"] for r in got["uncommitted"]] == list(range(first, first + n))
    assert core.read_text() == committed, "uncommit only stages: the file is the one the last commit's build showed"
    st = _ok(["state", str(board)])
    assert st["locks"] == {"LED": [r["h"] for r in got["uncommitted"]]} and st["open"] == []
    assert st["staged"] == got["removed_lines"] == list(range(first - 2, first + n)), "the lines, their header and its blank line"
    code, res = run(["uncommit", str(board), f"c{first}"])
    assert code == 1 and "already uncommitted" in res["facts"][0]
    rows = [json.loads(x) for x in (session_dir(board) / "journal.jsonl").read_text().splitlines()]
    assert [r["cmd"] for r in rows[-3:]] == ["uncommit", "state", "uncommit"] and rows[-3]["result"]["removed_lines"] == got["removed_lines"]
    # committed again unchanged: the same lines with the same ids (so the same uuids)
    _ok(["preview", str(board)])
    again = _ok(["commit", str(board)])
    assert _ids(again["lines"]) == _ids(com["lines"]) and again["lines"] == com["lines"], (again["lines"], com["lines"])
    assert core.read_text().count("# pcbc tool commit:") == 1
    # by net, then rip: the lines leave the file only at the commit, and the file is then as it was
    _ok(["uncommit", str(board), "LED"])
    _ok(["rip", str(board), *[h for h in _ok(["state", str(board)])["locks"]["LED"]]])
    assert "pcbc tool commit" in core.read_text()
    _ok(["preview", str(board)])
    _ok(["commit", str(board)])
    assert core.read_text() == before


LED_SPOT = "10.05,12.5"
"""blinky (`HOP_D1`'s placement): a via spot on the straight LED line, between R1.2 (right edge x 9.73) and D1.1 (left edge
x 10.4); (10.1, 12.5) between R1.2 and the Led() footprint's D1.2 on 2446c83's placement."""
LED_ROUND = "10.5,11.8;9.75,11.8"
"""LED round the spot above the pads, every bend 45 degrees (D1.2, GND, lies below D1.1 at 90 degrees, where the detour
"10.4,13.2;9.8,13.2" ran on 2446c83's placement)."""


@pytest.mark.kicad
def test_a_reserved_via_spot_is_held_and_committed(tmp_path):
    """Gap 3: no way to keep a future via's spot clear. `route --reserve-via x,y` holds a rule area (the via's
    copper grown by its clearance) in the scene for the search and every later one; `commit` writes it as a core
    rule area, which the build's router keeps out of like any other; `uncommit` gives it back."""
    import math

    board = _blinky_hop(tmp_path)
    sx, sy = map(float, LED_SPOT.split(","))
    _ok(["open", str(board), "--from", "core"])
    straight = _ok(["route", str(board), "LED", "--layers", "F.Cu", "--dry"])["routed"][0]["pieces"]
    assert any(p["kind"] == "seg" and p["a"][1] == p["b"][1] == sy for p in straight), "the straight line runs along y=12.5"
    got = _ok(["route", str(board), "LED", "--layers", "F.Cu", "--reserve-via", LED_SPOT, "--waypoints", LED_ROUND])  # 45-degree bends: no new KiCad track_angle item
    (r,) = got["reserved"]
    assert r["kept"] and r["h"].startswith("r")
    need = r["size"] / 2 + r["clearance"]
    for p in got["routed"][0]["pieces"]:
        a, b = p["a"], p["b"]
        t = max(0.0, min(1.0, ((sx - a[0]) * (b[0] - a[0]) + (sy - a[1]) * (b[1] - a[1])) / max(1e-12, (b[0] - a[0]) ** 2 + (b[1] - a[1]) ** 2)))
        d = math.dist((sx, sy), (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))) - p["w"] / 2
        assert d >= need - 1e-6, (p, d, need)
    assert _ok(["state", str(board)])["reserved"] == [{"h": r["h"], "net": "LED", "at": [sx, sy]}]
    # a reservation over copper already down is refused
    code, res = run(["reserve", str(board), f"{sx:g},11.8", "--net", "LED"])
    assert code == 1 and "overlaps copper already down" in res["facts"][0]
    _ok(["preview", str(board)])
    com = _ok(["commit", str(board)])
    (line,) = [ln for ln in com["lines"] if ln.startswith("Pour(None")]
    assert "name='tool-reserve-LED'" in line and "'tracks': 'not_allowed'" in line
    # reopened from core, the committed rule area is a core line; `uncommit` gives it back as a reservation
    _ok(["open", str(board), "--from", "core"])
    n = next(k for k, ln in enumerate((board.parent / "layout.core.py").read_text().splitlines(), 1) if ln.startswith("Pour(None"))
    back = _ok(["uncommit", str(board), f"c{n}"])
    assert back["uncommitted"][0]["h"].startswith("r") and _ok(["state", str(board)])["reserved"][0]["at"] == [sx, sy]


ATTEMPT1_PLACES = """
Place('J_IN', at=(6.01, 8.285), rot=180, layer='F.Cu', reason='input connector')
Place('J_OUT', at=(25.42, 9.335), rot=0, layer='F.Cu', reason='output connector')
Place('C_IN1', at=(17.91, 12.396), rot=-90, layer='F.Cu')
Place('C_IN2', at=(19.82, 9.46), rot=0, layer='F.Cu')
Place('L1', at=(13.21, 15.038), rot=90, layer='F.Cu')
Place('C_OUT1', at=(21, 14), rot=90, layer='F.Cu')
Place('C_OUT2', at=(11.21, 21.28), rot=-90, layer='F.Cu')
Place('C_BOOT', at=(15.99, 6.464), rot=0, layer='F.Cu')
Place('R_EN', at=(18.22, 6.454), rot=180, layer='F.Cu')
Place('R_FB_TOP', at=(19.05, 7.66), rot=180, layer='F.Cu')
Place('R_FB_BOT', at=(20.42, 6.454), rot=0, layer='F.Cu')
"""
FEEDBACK = [((21.0, 14.95), (19.75, 13.7)), ((19.75, 13.7), (19.75, 7.85)), ((19.75, 7.85), (19.56, 7.66))]
"""trial 2 attempt 1's committed 5V feedback, C_OUT1.1 -> R_FB_TOP.1 (Path line 50, kind feedback): its last stub lies
wholly inside R_FB_TOP.1's pad, after a bend inside the pad."""


def _attempt1(tmp_path, feedback: bool = True):
    """buck with trial 2 attempt 1's placement and, with `feedback`, its committed feedback lines in layout.core.py (a
    derived outline's routing box holds the core copper, so the parts sit where they sat in that build)."""
    board = _copy("buck", tmp_path)
    core = board.parent / "layout.core.py"
    keep = [ln for ln in core.read_text().splitlines() if not ln.startswith("Place(") or ln.startswith('Place("U1"')]
    fb = "".join(f"Seg('5V', {a}, {b}, layer='F.Cu', width=0.2, locked=True, id='fb-{k}')\n" for k, (a, b) in enumerate(FEEDBACK, 1)) if feedback else ""
    core.write_text("\n".join(keep) + "\n" + ATTEMPT1_PLACES + fb)
    return board


def _seed(board, segs, link="C_OUT1.1~R_FB_TOP.1", call=90):
    from pcbc.route_emit import seg_piece

    p = session_dir(board) / "session.pkl"
    st = pickle.loads(p.read_bytes())
    for k, (a, b) in enumerate(segs, 1):
        st.entries.append(Entry(f"t{call}.{k}", "t", seg_piece("5V", "route", "F.Cu", a, b, 0.2, owner="5V", link=link), call, "seeded"))
    p.write_bytes(pickle.dumps(st))


JUNCTION_5V = "a path's copper meets its net outside its stations: 5V: Path line 50's copper"


def test_check_and_build_judge_a_lock_alike(tmp_path):
    """Gap 4: buck's committed feedback failed the build's junction gate ("meets the core track (19.75,7.85)-(19.56,7.66)")
    after `check` passed it. Two causes, both fixed: (1) `check` judged a lock by the role group the session gave it,
    the build by where it lies (`core_link_items`): the session board now carries every lock as the core line
    `commit` writes; (2) `link_carriers` left a stub inside its station pad a spur on no link, so the build called the
    router's own pad entry foreign copper: a piece inside a station pad now carries the links that end there."""
    board = _attempt1(tmp_path)
    _ok(["open", str(board), "--from", "core"])
    facts = _ok(["check", str(board)])["facts"]
    assert not [f for f in facts if f.startswith(JUNCTION_5V)], facts
    # a spur off the feedback that the session's role group calls the link's own: by where it lies it is not
    _seed(board, [((19.75, 10.6), (19.4, 10.6))])
    facts = _ok(["check", str(board)])["facts"]
    mine = sorted(f for f in facts if f.startswith(JUNCTION_5V))
    assert mine and "(19.75,10.6)-(19.4,10.6)" in " ".join(mine), facts
    # the same piece as the line `commit` writes, judged by the build's gate on a core-only session: the same facts
    lines = _dry_lines(board)
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + "\n".join(lines) + "\n")
    _ok(["open", str(board), "--from", "core"])
    theirs = sorted(f for f in _ok(["check", str(board)])["facts"] if f.startswith(JUNCTION_5V))
    assert theirs == mine


def test_a_stub_inside_its_station_pad_carries_its_link(tmp_path):
    """Gap 4 (2), on the emitted board's own gate: the committed feedback's three lines carry the feedback link, the
    stub inside R_FB_TOP.1 included, as the router's copper does."""
    from pcbc.compile import compile_design
    from pcbc.language import load_board
    from pcbc.route_verify import core_link_items, path_junctions
    import pcbc.tool as tool

    board = _attempt1(tmp_path)
    _ok(["open", str(board), "--from", "core"])
    text, _h = tool.session_text(tool._ctx(board))
    design = load_board(board)
    cs = compile_design(design).constraints
    owners = {tuple(map(tuple, r["key"][2:4])): r["owner"] for r in core_link_items(text, cs) if r["net"] == "5V" and r["w"] == 0.2}
    assert set(owners.values()) == {"C_OUT1.1~R_FB_TOP.1"}, owners
    assert not [r for r in path_junctions(text, design, cs) if r["net"] == "5V"]


@pytest.mark.kicad
def test_the_build_of_trial2s_committed_feedback_passes(tmp_path):
    """Gap 4, the build itself: trial 2 attempt 1's layout.core.py (its moves, its 5V and VIN locks) failed the build on
    the feedback stub alone. It builds now, and `check` on it said the same before the build."""
    from pcbc.build import build_job

    import re

    t2 = Path("/Users/rileymccarthy/.claude/projects/-Users-rileymccarthy-Documents-MaD/53e19ae4-b53e-47b5-bcd4-d03eaa58410c/verify/trial2/buck/attempt1/layout.core.committed.py")
    if not t2.exists():
        pytest.skip("trial 2's log is not on this machine")
    board = _copy("buck", tmp_path)
    # Its eleven Place(at=) lines are off the 0.05 mm placement grid, which the place stage refuses since r3-grid (the
    # owner's grid rules, 2026-10-17); each is moved to the nearest grid origin the refusal names (at most 0.02 mm), and
    # every other line is trial 2's as committed.
    def snap(m):
        return "at=(" + ", ".join(f"{round(round(float(v) / 0.05) * 0.05, 2):g}" for v in m.groups()) + ")"

    (board.parent / "layout.core.py").write_text(re.sub(r"at=\(([-0-9.]+), ([-0-9.]+)\)", snap, t2.read_text()))
    _ok(["open", str(board), "--from", "core"])
    assert not [f for f in _ok(["check", str(board)])["facts"] if f.startswith("a path's copper meets its net")]
    out = build_job(board, upto="route")
    # Round 3 (tools): fab's text gates run at the route stage, and this file's 0.16 mm 5V copper between L1.2 and
    # C_OUT1.1 is fab's ampacity refusal; fab refused it word for word at 619f667, after a route stage that passed
    # (verify/r3-tools/trial2-fab/). The junction rule, gap 4's question, holds.
    fab_fact = "5V Path line 48's link L1.2~C_OUT1.1: copper 0.16 mm on F.Cu from (12.6,18.94) to (13.21,18.33) < the 0.781 mm the link needs on F.Cu"
    assert out.get("error", "").startswith("copper cannot carry its declared current (fab's ampacity gate): " + fab_fact), out.get("error")
    assert "a path's copper meets its net" not in out["error"]


# --- trial 4: the four defects the round-3 checker found ------------------------------------------------------------


def _candidate_placement(board):
    """The placement the build makes of the session's candidate layout.core.py (what `preview` places), and the session's."""
    import pcbc.tool as tool
    from pcbc.language import load_board
    from pcbc.place_native import place

    ctx = tool._ctx(board)
    text, _rows = tool.candidate_text(ctx)
    f = board.parent / "candidate.core.py"
    f.write_text(text)
    pl = place(load_board(board, core_path=f), name=board.stem)
    assert pl.error is None, pl.error
    return pl, ctx.st


def test_a_reserved_spot_moves_no_part_of_c3_usb(tmp_path):
    """Trial 3, defect 1 (c3_usb, the checker's spots): a committed reserved via spot is a core rule area, and the
    derived-outline placer read it as a placement keepout: 11 parts moved and the outline grew from 28.21 to 32.73 mm,
    so the preview and the commit refused with shorts at pads the session never showed there. A reservation restricts
    routing only (KiCad's footprints flag is `allowed`), so the build of the candidate places every part where the
    session shows it."""
    board = _copy("c3_usb", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["reserve", str(board), "28,18", "--net", "VBUS"])
    _ok(["reserve", str(board), "31,20", "--net", "GND"])
    pl, st = _candidate_placement(board)
    assert "tool-reserve-VBUS" in (board.parent / "candidate.core.py").read_text()
    assert {p.ref: (p.at, p.rot) for p in pl.poses} == {p.ref: (p.at, p.rot) for p in st.poses}, "no part moved"
    assert tuple(pl.job.outline) == tuple(st.job.outline), "the routing box is the session's"


def test_a_build_that_places_the_board_elsewhere_is_shown_before_a_commit(tmp_path):
    """Trial 3, defect 1: on buck the preview adopted a new placement (J_IN, R_EN, R_FB_*, C_BOOT moved) and listed only
    copper, so the AI's VIN locks ended up off their pads and only the build said so. Whatever the build of the
    candidate places differently — a part's pose, or the derived outline's routing box, which the core copper sets — is
    now a change the session shows: a commit writes nothing until it has been shown. Here a locked GND via near the
    routing box's east side grows the derived outline (the fit holds core copper plus its margin)."""
    from pcbc.stackup import get_stackup

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    x0, y0, x1, y1 = st.job.outline
    e = get_stackup(st.job.stackup).edge_clearance
    _ok(["via", str(board), f"{x1 - e - 0.3:g},{(y0 + y1) / 2:g}", "--net", "GND"])
    code, res = run(["commit", str(board)])
    assert code == 1 and res["facts"][0].startswith("nothing was written"), res
    grown = [f for f in res["facts"] if f.startswith("the board: the build's routing box is")]
    assert len(grown) == 1 and grown[0].endswith(f"the session showed {tuple(round(v, 4) for v in (x0, y0, x1, y1))} (a derived outline: the parts and the core copper set it)"), grown
    assert "pcbc tool commit" not in (board.parent / "layout.core.py").read_text()
    st2 = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    assert st2.job.outline[2] > x1, "the session shows the build's routing box now"
    pv = _ok(["preview", str(board)])
    assert pv["placed"] == [] and pv["changes"] == [], "shown: the same build again changes nothing"


GND_SPOT = (25.0, 15.0)
"""buck: the checker's reserved GND spot. The batch's 5V run C_OUT1.1 -> J_OUT.1 passes 0.564 mm from it."""


def _buck_reserved(tmp_path):
    board = _copy("buck", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    st0 = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    _ok(["reserve", str(board), f"{GND_SPOT[0]:g},{GND_SPOT[1]:g}", "--net", "GND"])
    return board, st0


@pytest.mark.kicad
def test_the_build_keeps_out_of_a_reserved_spot_and_places_buck_as_shown(tmp_path):
    """Trial 3, defects 1 and 2, on the checker's buck case: `reserve 25,15 --net GND`.
    (1) The build placed buck again around the spot (J_IN, R_EN and five more parts moved): it now places every part
    where the session shows it. (2) The build's relax pulled the 5V run taut through the spot (KiCad: items_not_allowed),
    because its scene had no core rule areas: no generated copper enters it now, and the commit writes. The batch's own
    fact (the generated 5V feedback is longer than its 15 mm budget, which the build fails on) is in the build of
    layout.core.py as it is, unchanged: reported, not refused (trial 5: a commit is judged by difference)."""
    from pcbc.route_geom import gap, track_shape, via_shape

    board, st0 = _buck_reserved(tmp_path)
    pv = _ok(["preview", str(board)])
    assert pv["placed"] == [], pv["placed"]
    st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    assert {p.ref: (p.at, p.rot) for p in st.poses} == {p.ref: (p.at, p.rot) for p in st0.poses}, "the build placed no part elsewhere"
    (r,) = st.reserves
    spot = via_shape(GND_SPOT, r["size"] + 2 * r["clearance"])
    inside = [(e.h, e.piece.net) for e in st.entries if e.origin == "g" and gap(track_shape(e.piece.a, e.piece.b, e.piece.w) if e.piece.kind == "seg" else via_shape(e.piece.a, e.piece.w), spot) < -1e-6]
    assert inside == [], inside
    chk = _ok(["check", str(board)])
    assert not [c for c in chk["clearance"] if (c["a"]["h"] or "")[:1] == "r" or (c["b"]["h"] or "")[:1] == "r"], chk["clearance"]
    com = _ok(["commit", str(board)])
    assert any(f.startswith("a path is longer than its length_mm: 5V path C_OUT1.1 -> R_FB_TOP.1") for f in com["facts_in_the_baseline"]), com
    assert "name='tool-reserve-GND'" in (board.parent / "layout.core.py").read_text()


@pytest.mark.kicad
def test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact(tmp_path, monkeypatch):
    """Trial 3, defects 1 and 2, the checker's buck chain with the build given back both of its old faults (the placer
    reads the reserved spot as a placement keepout; relax pulls runs taut with no core rule area in its scene). What the
    tool does about such a build: (1) the first commit writes nothing and names every part the build places elsewhere
    (J_IN moved from y 8.285 to 10.7621 in the checker's run), and the session shows that placement from then on; (2)
    `check` then names the 5V track the build lays inside the spot ("copper: g.. [5V] against r..", KiCad's
    items_not_allowed), and a commit, dry or not, refuses while it stands and writes nothing: the build's verdict (trial
    6) has KiCad's items_not_allowed error, new against the build of the file as it is."""
    import pcbc.outline as ol
    import pcbc.route_relax as rr

    real_ra, real_rx = ol.rule_areas, rr.relax_pieces

    def as_keepouts(design):
        return [(replace(k, footprints=True) if hasattr(k, "footprints") else k, b) for k, b in real_ra(design)]

    from types import SimpleNamespace

    def replace(ns, **kw):
        return SimpleNamespace(**{**vars(ns), **kw})

    monkeypatch.setattr(ol, "rule_areas", as_keepouts)
    monkeypatch.setattr(rr, "relax_pieces", lambda *a, **k: real_rx(*a, **{**k, "walls": ()}))
    board, st0 = _buck_reserved(tmp_path)
    before = (board.parent / "layout.core.py").read_text()
    code, first = run(["commit", str(board)])
    assert code == 1 and first["facts"][0].startswith("nothing was written"), first
    j_in = [f for f in first["facts"] if f.startswith("J_IN: the build places it at")]
    was = next(p for p in st0.poses if p.ref == "J_IN")
    assert j_in and f"the session showed ({was.at[0]:g},{was.at[1]:g})" in j_in[0], first["facts"]
    chk = _ok(["check", str(board)])
    clash = [f for f in chk["facts"] if f.startswith("copper: g") and "[5V] against r" in f]
    assert clash, chk["facts"]
    # the commit's verdict is the build's (trial 6): KiCad's DRC names the track in the rule area, and counts it
    code, dry = run(["commit", str(board), "--dry"])
    cause = f"the commit's one group of lines: the locks of call t1, layout.core.py:{dry['first_line']} (r1.1) as the commit writes them"
    want = ["items_not_allowed: Items not allowed (new: the build of layout.core.py as it is has no such fact); " + cause,
            "KiCad DRC: 1 error item(s) of type items_not_allowed on this commit's build, 0 on the build of layout.core.py as it is (worse than the build of layout.core.py as it is); " + cause]
    assert code == 1 and all(w in dry["facts"] for w in want), dry["facts"]
    code, res = run(["commit", str(board)])
    assert code == 1 and res["facts"][0] == "nothing was written: the build of this commit has facts the build of layout.core.py as it is does not have, or has them worse", res["facts"]
    assert res["facts"][1:] == dry["facts"], res["facts"]
    assert (board.parent / "layout.core.py").read_text() == before


def test_omit_is_layout_core_only_and_names_a_pattern(tmp_path):
    """Trial 3, defect 3: `Omit(pattern, owner)` is an absence lock, `layout.core.py`'s alone: in board.py it is refused
    naming the file it belongs in, in layout.gen.py naming layout.core.py; it names a pattern of the build, and the same
    lock twice is refused naming both lines."""
    from pcbc.language import load_board

    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    base = core.read_text()
    core.write_text(base + "Omit('tap', 'D1.2')\n")
    d = load_board(board)
    assert [(o.pattern, o.owner, o.line) for o in d.omits] == [("tap", "D1.2", len(base.splitlines()) + 1)]
    core.write_text(base + "Omit('route', 'D1.2')\n")
    with pytest.raises(ValueError, match="'route' is not a pattern of the build"):
        load_board(board)
    core.write_text(base + "Omit('tap', 'D1.2')\nOmit('tap', 'D1.2')\n")
    with pytest.raises(ValueError, match="the same absence lock as layout.core.py:"):
        load_board(board)
    core.write_text(base)
    board.write_text(board.read_text() + "\nOmit('tap', 'D1.2')\n")
    with pytest.raises(ValueError, match="is a lock of the layout; absence locks are layout.core.py's"):
        load_board(board)


@pytest.mark.kicad
def test_a_generated_tap_omitted_or_moved_stays_so_in_the_build(tmp_path):
    """Trial 3, defect 3 (blinky, in process): a ripped generated tap came back at the next preview. `omit g<line>` is
    the AI's lock of its absence (`Omit('tap', 'D1.2')`, written by commit), and the build's pattern stage writes no
    copper of that role; `via x,y --from PAD` is the lock of a tap at a new spot, and the build lays no tap at a pad
    that copper already welds. Ripping the absence lock releases it."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["preview", str(board)])
    st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    tap = sorted(e.h for e in st.entries if e.piece.reason == "tap")
    assert len(tap) == 2, tap
    code, res = run(["omit", str(board), "LED"])
    assert code == 1 and res["facts"][0].startswith("LED: an absence lock names a generated piece (g<line>) or PATTERN:OWNER"), res
    om = _ok(["omit", str(board), tap[0]])
    (row,) = om["omitted"]
    assert (row["pattern"], row["owner"], sorted(row["removed"])) == ("tap", "D1.2", tap) and row["line"] == "Omit('tap', 'D1.2')"
    pv = _ok(["preview", str(board)])
    assert pv["changes"] == [] and pv["omitted"] and pv["omitted"][0]["owner"] == "D1.2", pv
    assert "GND" not in pv["generated"], "the build lays no tap at D1.2"
    lines = _dry_lines(board)
    assert lines == ["Omit('tap', 'D1.2')"], lines
    # released: the next preview lays the tap again
    _ok(["rip", str(board), row["h"]])
    assert _ok(["preview", str(board)])["generated"]["GND"] == {"tap": 2}
    # moved: a via of GND locked 1.1 mm south of the tap's spot, with its stub from D1.2; the build lays no tap there (D1.2
    # is GND on the KT-0603R land; D1.1 was, on 2446c83's Led())
    st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    via = next(e.piece for e in st.entries if e.piece.reason == "tap" and e.piece.kind == "via")
    _ok(["rip", str(board), *tap])
    got = _ok(["via", str(board), f"{via.a[0]:g},{via.a[1] + 1.1:g}", "--net", "GND", "--from", "D1.2"])
    assert [p["kind"] for p in got["pieces"]] == ["seg", "via"]
    pv = _ok(["preview", str(board)])
    assert pv["changes"] == [] and "GND" not in pv["generated"], pv


def test_an_omitted_buck_tap_is_not_laid_by_the_build_of_the_candidate(tmp_path):
    """Trial 3, defect 3, on the checker's buck case: `rip g40 g75` (the GND tap) lasted until the next preview, which
    laid it again. `omit` takes it for good: the build of the candidate (the preview: the build's own route stage)
    writes no copper of that tap's role, and says which Omit kept it out."""
    board = _copy("buck", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    _ok(["preview", str(board)])
    st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    taps = sorted({e.piece.owner for e in st.entries if e.piece.reason == "tap"})
    assert taps, "buck's GND pads are tapped"
    owner = taps[0]
    om = _ok(["omit", str(board), f"tap:{owner}"])
    assert om["omitted"][0]["removed"], om
    held = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    assert not [e.h for e in held.entries if e.piece.reason == "tap" and e.piece.owner == owner], "the session shows the absence at once"
    assert _ok(["state", str(board)])["preview"]["current"] is False
    pv = _ok(["preview", str(board)])
    assert [(o["pattern"], o["owner"]) for o in pv["omitted"]] == [("tap", owner)], pv["omitted"]
    gen = Path(pv["gen"]).read_text()
    assert f'"pcbc:tap:{owner}"' not in gen, "the omitted tap is not in the build's gen"
    assert len(taps) < 2 or f'"pcbc:tap:{taps[-1]}"' in gen, "the other taps are laid as before"
    st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
    assert not [e.h for e in st.entries if e.piece.reason == "tap" and e.piece.owner == owner]
    assert _ok(["state", str(board)])["omitted"][0]["owner"] == owner


@pytest.mark.kicad
def test_the_build_honours_an_omit_line(tmp_path):
    """Trial 3, defect 3, the build itself: `Omit('tap', 'D1.2')` in layout.core.py, and `pcbc build` writes no copper of
    that role (blinky's one GND tap), says so in its notes, and KiCad verifies the board."""
    from pcbc.build import build_job

    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + "Omit('tap', 'D1.2')\n")
    out = build_job(board, upto="route")
    assert out.get("ok"), out.get("error")
    gen = (board.parent / "layout" / "blinky" / "routed" / "layout.gen.py").read_text()
    # LED's copper is laid as before: the router's on this placement (`HOP_D1`), a hop on 2446c83's
    assert '"pcbc:tap:' not in gen and '"pcbc:route:LED"' in gen


def test_relax_keeps_out_of_a_core_rule_area(tmp_path):
    """Trial 3, defect 2, the stage that did it: on the board the checker's build placed (the spot at 25,15 read as a
    placement keepout), the router kept out of the spot and relax then pulled the 5V run C_OUT1.1 -> J_OUT.1 taut
    through it, (17.1661,22.036)-(27.39,11.8121), 0.174 mm from its centre: relax's scene had no core rule areas. Here
    the same area keeps footprints out too (so the placement is the checker's), and no generated copper enters it."""
    from pcbc.language import load_board
    from pcbc.layout_job import layout_job
    from pcbc.place_native import place
    from pcbc.route_geom import gap, hull, Shape, track_shape, via_shape
    from pcbc.tool import reserve_pts

    board = _copy("buck", tmp_path)
    pts = reserve_pts(GND_SPOT, 0.5, 0.2)
    core = board.parent / "layout.core.py"
    core.write_text(core.read_text() + f"Pour(None, layers=('F.Cu', 'B.Cu'), points={pts!r}, keepout={{'tracks': 'not_allowed', 'vias': 'not_allowed', 'pads': 'allowed', 'copperpour': 'allowed', 'footprints': 'not_allowed'}}, name='spot', id='spot')\n")
    design = load_board(board)
    pl = place(design, name="buck", base=board.parent / "layout" / "buck" / "routed")
    assert pl.error is None, pl.error
    # J_IN moved off the spot, as in the checker's run ((6.01, 8.285) -> (6.01, 10.7621) on 2446c83); every origin on the
    # 0.05 mm grid since r3-grid: (6.05, 8.3) -> (6.05, 10.8), measured on dev-next 4a4f429
    assert next(p for p in pl.poses if p.ref == "J_IN").at == (6.05, 10.8), "the checker's placement"
    step = layout_job(design, out=board.parent / "out.kicad_pcb", board=board, name="buck", placement=pl)
    assert not step.get("error") or "unrouted" in str(step.get("error")), step.get("error")
    from pcbc.gen import decompile

    area = Shape(hull(pts), 0.0)
    text = (board.parent / "out.kicad_pcb").read_text()
    inside = [(c.net, c.kind) for c in decompile(text).copper if c.kind in ("seg", "via") and gap(track_shape(c.a, c.b, c.width) if c.kind == "seg" else via_shape(c.at, c.size), area) < -1e-6]
    assert inside == [], inside


# --- trial 5: the round-4 checker's findings (docs/ai-tools.md §12) -------------------------------------------------


def _built_copy(src, tmp_path):
    """A copy of a batch-built board (mtimes kept, so `open` reads its gen), without a tool session."""
    board = tmp_path / src.parent.name / src.name
    shutil.copytree(src.parent, board.parent)
    shutil.rmtree(session_dir(board), ignore_errors=True)
    return board


def _session(board):
    return pickle.loads((session_dir(board) / "session.pkl").read_bytes())


def _role(board, reason, owner):
    from pcbc.route_emit import role_of

    return sorted((e.h for e in _session(board).entries if e.origin == "g" and e.piece.reason == reason and role_of(e.piece) == owner), key=lambda h: int(h[1:]))


BUCK_TAP_SPOT = (17.95, 14.2771)
"""buck: the via of the batch's C_IN1.2 GND tap (gen lines 40, 87; (17.91, 14.2231), lines 40 and 75, on 2446c83's
placement); the round-4 checker's buckA reserved its spot."""
FEEDBACK_LONGER = "a path is longer than its length_mm: 5V path C_OUT1.1 -> R_FB_TOP.1 (Path line 50): "


@pytest.mark.kicad
def test_commit_refuses_a_fact_its_lock_makes_worse_on_another_net(buck_built, tmp_path):
    """Round-4 checker, buckA: a GND reservation at the ripped C_IN1.2 tap's spot lengthened the batch's 5V feedback from
    28.745 to 28.894 mm (32.583 to 32.731 on dev-next's placement), and commit wrote it with the fact under facts_not_this_commits (no lock is on 5V). A commit is
    now judged by difference: against the build of layout.core.py as it is, a fact that is worse refuses on any net, and
    names the commit's lines that make it; the baseline's own fact, unchanged, does not."""
    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    _ok(["rip", str(board), *_role(board, "tap", "C_IN1.2")])
    res = _ok(["reserve", str(board), f"{BUCK_TAP_SPOT[0]:g},{BUCK_TAP_SPOT[1]:g}", "--net", "GND"])
    (r,) = res["reserved"]
    _ok(["preview", str(board)])
    code, dry = run(["commit", str(board), "--dry"])
    code2, com = run(["commit", str(board)])
    assert code == 1 and code2 == 1 and core.read_text() == before, (dry, com)
    assert com["facts"][0].startswith("nothing was written: the build of this commit has facts the build of layout.core.py as it is does not have, or has them worse")
    (f,) = com["facts"][1:]
    # 32.583 -> 32.731 mm on dev-next 4a4f429's buck (28.745 -> 28.894 on 2446c83's), measured
    assert f.startswith(FEEDBACK_LONGER + "32.731 mm") and f"(worse: the build of layout.core.py as it is has: {FEEDBACK_LONGER}32.583 mm" in f, f
    assert f.endswith(f"the commit's one group of lines: the locks of call t2, layout.core.py:{com['first_line']} ({r['h']}) as the commit writes them"), f
    assert dry["facts"] == com["facts"][1:], "dry says what the commit says"
    assert com["baseline"]["source"].startswith("built at call t") and com["worse"][0]["kind"] == "worse"


@pytest.mark.kicad
def test_commit_judges_open_links_and_reserve_refuses_another_nets_pad(buck_built, tmp_path):
    """Round-4 checker, buckB: a reservation over R_EN.2 left EN unrouted in the build, and commit wrote it (open links were
    never judged). Pads the baseline's build joins and the commit's build leaves apart now refuse, naming the pads and the
    lines; and a spot over a pad of another net is refused at `reserve`, naming the pad."""
    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    _ok(["rip", str(board), "EN"])
    # 0.1 mm west of 4a4f429's (17.7, 6.454): since router-r4 VIN's B.Cu track runs at x 18.144 (g104, 0.444 mm from that
    # spot, inside the 0.53 a via there needs), and reserve names the copper before the pad (r4-integrate, measured:
    # verify/r4-integrate/probe-buck-2.log); here R_EN.2 is covered by 0.135 mm and VIN is clear
    code, res = run(["reserve", str(board), "17.6,6.454", "--net", "GND"])
    assert code == 1, res
    (f,) = res["facts"]
    assert code == 1 and f.startswith("a reserved via spot at (17.6,6.454) (0.5 mm via + 0.2 mm clearance) covers a pad of another net: ") and "pad R_EN.2 [EN] by " in f, res
    assert _session(board).reserves == [], "nothing is held"
    (r,) = _ok(["reserve", str(board), "17.6,6.454", "--net", "EN"])["reserved"]  # its own net's pad: the commit judges what it does
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    opened = [f for f in com["facts"] if f.startswith("open: EN: ")]
    call = r["h"].split(".")[0][1:]
    assert opened == [f"open: EN: the build of layout.core.py as it is joins R_EN.2, U1.5; this commit's build leaves them apart in 2 groups (R_EN.2 | U1.5), on KiCad's fill (new); the commit's one group of lines: the locks of call t{call}, layout.core.py:{com['first_line']} ({r['h']}) as the commit writes them"], com["facts"]


@pytest.mark.kicad
def test_a_reservation_past_a_fixed_side_is_refused_and_past_a_free_side_shows_the_outline(buck_built, tmp_path):
    """Round-4 checker, buckC/buckE/buckF: a spot past the right side J_OUT fixes was accepted and refused only at preview;
    a spot past the free bottom side grew Edge.Cuts, and the preview gave the routing box's change (0.8 mm for 2.28) or
    nothing (0.18 mm). The first is refused at `reserve`; the second is shown as the outline the build draws."""
    board = _built_copy(buck_built[0], tmp_path)
    _ok(["open", str(board)])
    code, res = run(["reserve", str(board), "30.5,15", "--net", "GND"])
    assert code == 1 and res["facts"] == ["a reserved via spot at (30.5,15) (0.5 mm via + 0.2 mm clearance): rule area Pour(None, keepout=...) 'tool-reserve-GND' reaches x=30.95, outside the right edge at x=29.20 that J_OUT (edge=\"right\", layout.core.py:7) sets"], res
    # 0.28 mm lower than 2446c83's "15,24.4": the free bottom side is at y 24.96 on dev-next 4a4f429's buck (24.68 there),
    # so the spot passes it by as much and grows it by the same 0.18 mm (measured; the right edge J_OUT sets is at x 29.20,
    # J_OUT on the 0.05 mm grid, 29.12 there)
    _ok(["reserve", str(board), "15,24.68", "--net", "GND"])
    pv = _ok(["preview", str(board)])
    # top 4.66 where router-r4 meets tools-r4 (4.91 on 4a4f429): VIN's routed links, dropped whole there, hold the derived
    # outline's top (r4-integrate, verify/r4-integrate/probe-buck-1.log)
    assert "the board: the build's Edge.Cuts spans (2.35,4.66)-(29.2,25.14), the session showed (2.35,4.66)-(29.2,24.96) (bottom +0.18 mm; + is outward)" in pv["changes"], pv["changes"]
    assert pv["edges"]["grown_mm"] == {"bottom": 0.18}
    again = _ok(["preview", str(board)])
    assert again["changes"] == [] and again["edges"] is None, "shown: the same build again changes nothing"


@pytest.fixture(scope="module")
def c3_built(tmp_path_factory):
    from pcbc.build import build_job

    board = _copy("c3_usb", tmp_path_factory.mktemp("c3"))
    res = build_job(board, upto="route")
    # EN where router-r4 meets tools-r4 (r4-integrate, 2026-10-19: verify/r4-integrate/boards-main/build-c3_usb.json): the
    # promotion round with USB_DP and CC2 first routes VBUS's tee and CC2 and leaves R_EN.2 -> U1.8 open; VBUS on dev-next
    # 4a4f429, where tools-r4 measured it
    assert res.get("unrouted") == ["EN"], res.get("error")
    return board, res


@pytest.mark.kicad
def test_commit_names_the_omit_that_opens_nets_and_worsens_the_usb_pair(c3_built, tmp_path):
    """Round-4 checker, c3A: four groups of locks (an Omit of U1.50's tap, C_VBUS.2's here; an Omit of J1.B5's hop; a GND
    via from C_3V3.2; three reservations). The commit's build left CC2 open and put R-X4 on USB_DP; commit wrote it, the
    R-X4 fact under facts_not_this_commits, CC2 not judged. Now the commit refuses every fact its build makes worse, and
    builds without groups of its lines (`tool.attribute`) name the hop's Omit as the one whose absence clears them.

    Where router-r4 meets tools-r4 the batch lays no hop at J1.B5 (CC2 is routed), so `Omit('hop', 'J1.B5')` keeps
    nothing out and is refused as such (verify/r4-integrate/tool-c3.log). The board's one hop is J1.A5's, on CC1 (g149-g151;
    verify/r5-tools/c3a-A5.log): its Omit stands in. The router then lays CC1 itself and the knock-on is wider than the
    checker's: 3V3 left unrouted (R_EN.1 apart), GND cut in two on B.Cu (C_EN.2 and U1.14 apart), the USB pair 80.41 mm
    uncoupled against the batch's 46.95, slivers on EN and USB_DN, a BOOT micro segment. Thirteen facts, every one gone
    in the build without the hop's Omit (that build has nothing worse), one named by its own lines (KiCad's GND item on
    the C_3V3.2 via's two lines: no build)."""
    board = _built_copy(c3_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    # The checker's first group was an Omit of U1.50's tap. On dev-next 4a4f429's c3_usb that Omit is a fact of its own:
    # the router then joins U1.50 with a GND leg under 0.2 mm (a micro segment, KiCad's track_segment_length 10 against 9,
    # measured: verify/r4-tools/scen/c3-commit.log), so the commit could never write once the hop is released. An Omit
    # of a tap the build does not miss stands in for it: C_VBUS.2's (its preview changes nothing else, omitscan-c3.log).
    _ok(["omit", str(board), "tap:C_VBUS.2"])
    hop = _ok(["omit", str(board), "hop:J1.A5"])["omitted"][0]["h"]
    _ok(["rip", str(board), *_role(board, "tap", "C_3V3.2")])
    # 0.92 mm above C_3V3.2's centre (33.425, 8.05), its stub on the pad's axis as the grid rules hold every segment;
    # (33.5375, 6.9) above (33.5375, 7.82) on 2446c83's placement
    _ok(["via", str(board), "33.425,7.13", "--net", "GND", "--from", "C_3V3.2"])
    _ok(["reserve", str(board), "26,4", "6,20", "28,24", "--net", "GND"])
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    hop_line = next(n for n, ln in enumerate(com["lines"], com["first_line"]) if ln == "Omit('hop', 'J1.A5')")
    by_hop = f"the locks of call t2, layout.core.py:{hop_line} ({hop}) as the commit writes them"
    cause = f"it goes when any one of these is left out: {by_hop}{BY_BUILDS}"
    on_via = "it is on these of the commit's lines (the fact names them): the locks of call t4, "
    facts = com["facts"][1:]
    # twelve by builds (the hop's Omit), one by its own lines: KiCad's GND item on the C_3V3.2 via's two lines
    assert len(facts) == 13 and all(f.endswith(cause) or on_via in f for f in facts), facts
    assert [r["groups"] for r in com["worse"]].count(["the locks of call t2"]) == 12, com["worse"]
    assert [r["attributed_by"] for r in com["worse"]].count("lines") == 1, com["worse"]
    for want in (
        "3V3 is unrouted on this commit's build; the build of layout.core.py as it is routes it (new: the build of layout.core.py as it is has no such fact); " + cause,
        "the router leaves 1 open link(s) on 3V3 on this commit's build, 0 on the build of layout.core.py as it is (worse than the build of layout.core.py as it is); " + cause,
        "the GND plane on B.Cu is 2 islands on this commit's build, 1 on the build of layout.core.py as it is (D.5) (worse than the build of layout.core.py as it is); " + cause,
    ):
        assert want in facts, (want, facts)
    pair = next(f for f in facts if f.startswith("a differential pair is not coupled: pair USB_DN/USB_DP: "))
    assert "uncoupled 80.4057 mm against 2, skew 46.4637 mm against 0.5 (worse: the build of layout.core.py as it is has: " in pair and "uncoupled 46.9543 mm against 2, skew 13.0123 mm" in pair, pair
    builds = {b["without"]: b for b in com["attribution"]["builds"]}
    assert builds["the locks of call t2"]["worse_left"] == [], "without the hop's Omit nothing is worse"
    assert com["facts_changed_not_worse"] == [], com["facts_changed_not_worse"]
    # released, the same commit writes: nothing is worse than the baseline
    _ok(["rip", str(board), hop])
    _ok(["preview", str(board)])
    com = _ok(["commit", str(board)])
    assert not com.get("worse") and "Omit('tap', 'C_VBUS.2')" in core.read_text()


def _thermal(board):
    return sorted(((round(e.piece.a[0], 4), round(e.piece.a[1], 4)), e.h) for e in _session(board).entries if e.origin == "g" and e.piece.reason == "thermal")


@pytest.mark.kicad
def test_a_thermal_via_is_omitted_or_moved_and_the_array_stays(c3_built, tmp_path, monkeypatch):
    """Round-4 checker, nodeA/nodeC (the ESP32-C3-MINI's land, U1.49, on c3_usb here): a thermal via could not be omitted
    (`omit g93` and `omit thermal:U1.49` refused), and a GND via locked at its site re-arranged the array (the pad took its
    next site, the array dropped its last). `omit g<line>` now holds `Omit('thermal', 'U1.49', at=...)`: the build lays
    the array without that one via and every other via where it was; a via locked on a site of the lattice takes that
    slot (on a site the array does not use, it stands in for the array's last); and `thermal:U1.49` is the whole array."""
    import pcbc.patterns.stitch as stitch

    sites = []
    real = stitch._thermal_specs
    monkeypatch.setattr(stitch, "_thermal_specs", lambda ctx: tuple(sites.append(sp.sites) or sp for sp in real(ctx)))
    board = _built_copy(c3_built[0], tmp_path)
    _ok(["open", str(board)])
    arr = _thermal(board)
    assert len(arr) >= 9, arr
    (at, h) = arr[1]
    om = _ok(["omit", str(board), h])
    (row,) = om["omitted"]
    assert (row["pattern"], row["owner"], row["removed"]) == ("thermal", "U1.49", [h]) and row["line"] == f"Omit('thermal', 'U1.49', at=({at[0]!r}, {at[1]!r}))", row
    pv = _ok(["preview", str(board)])
    assert pv["changes"] == [] and [(o["pattern"], o["owner"], tuple(o["at"])) for o in pv["omitted"]] == [("thermal", "U1.49", at)], pv
    assert [a for a, _h in _thermal(board)] == [a for a, _h in arr if a != at], "the array without that via, every other via where it was"
    # moved: the AI's via on that site takes its slot (the Omit released first), and the array is the same around it
    _ok(["rip", str(board), row["h"]])
    lock = _ok(["via", str(board), f"{at[0]:g},{at[1]:g}", "--net", "GND"])["call"]
    _ok(["preview", str(board)])
    assert [a for a, _h in _thermal(board)] == [a for a, _h in arr if a != at]
    # on a site of the lattice the array does not use: the lock is one of the array's barrels, and none is added
    lattice = [tuple(round(v, 4) for v in x) for x in sites[-1]]
    # the first such site a via can stand on: its hole clear of every barrel's by the stackup's hole_to_hole (0.5 mm) and
    # pcbc's EPS_MM (dev-next 4a4f429's c3_usb: the first free site, (10.4202, 9.18), is 0.5001 mm hole to hole from g69's
    # barrel at (9.6201, 9.18), which `route_geom.clears` refuses by its 1e-4 mm; on 2446c83's placement it stood clear)
    import math

    from pcbc.route_geom import EPS_MM

    # Where router-r4 meets tools-r4 the first such site, (13.58, 9.1799), pad 9's, is 0.1881 mm from LED's B.Cu track g217
    # (0.2 mm needed; the same track leaves pad 9 bare in the batch), so the via call refuses it: the site is also one the
    # call accepts, the first being (10.4301, 5.2299) (measured, verify/r5-tools/therm2-sites.log)
    _ok(["rip", str(board), lock])
    free = next(x for x in lattice if x not in {a for a, _h in arr} and all(math.dist(x, a) - 0.3 >= 0.5 + EPS_MM + 1e-4 for a, _h in arr)
                and run(["via", str(board), f"{x[0]:g},{x[1]:g}", "--net", "GND", "--dry"])[0] == 0)
    _ok(["via", str(board), f"{free[0]:g},{free[1]:g}", "--net", "GND"])
    _ok(["preview", str(board)])
    now = [a for a, _h in _thermal(board)]
    assert len(now) == len(arr) - 1 and set(now) < {a for a, _h in arr}, (now, free)
    # the whole array
    code, res = run(["omit", str(board), "thermal:U9.49"])
    assert code == 1 and res["facts"] == ["thermal:U9.49: c3_usb.py has no part U9"], res
    _ok(["omit", str(board), "thermal:U1.49"])
    pv = _ok(["preview", str(board)])
    assert _thermal(board) == [] and pv["omitted"][0]["pattern"] == "thermal" and pv["omitted"][0]["pieces"] == len(arr) - 1


def test_an_omit_naming_no_pad_is_refused_at_the_tool_and_at_load(tmp_path):
    """Round-4 checker, nodeC: `omit tap:NOPE.1` was held with no net and committed; the build only noted it kept nothing
    out. The tool refuses it, and so does the core load, naming the line."""
    from pcbc.language import load_board

    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["omit", str(board), "tap:NOPE.1"])
    assert code == 1 and res["facts"] == ["tap:NOPE.1: blinky.py has no part NOPE"], res
    code, res = run(["omit", str(board), "tap:D1.7"])
    assert code == 1 and res["facts"] == ["tap:D1.7: D1 has no pad '7'"], res
    core = board.parent / "layout.core.py"
    n = len(core.read_text().splitlines()) + 1
    core.write_text(core.read_text() + "Omit('tap', 'NOPE.1')\n")
    with pytest.raises(ValueError, match=rf"layout.core.py:{n}: Omit\('tap', 'NOPE.1'\): blinky.py has no part NOPE"):
        load_board(board)


def test_a_four_layer_reserved_spot_comes_back_as_the_same_line(tmp_path):
    """Round-4 checker, nodeB: uncommit and commit again of a reserved spot on node (four layers) rewrote its line with the
    layers in KiCad's order (F, B, In1, In2). The line comes back as written."""
    from pcbc.tool import RESERVE_KEEPOUT, reserve_pts

    board = _copy("node", tmp_path)
    core = board.parent / "layout.core.py"
    pts = ", ".join(f"({x!r}, {y!r})" for x, y in reserve_pts((40.0, 30.0), 0.35, 0.2))
    line = f"Pour(None, layers=('F.Cu', 'In1.Cu', 'In2.Cu', 'B.Cu'), points=({pts}), keepout={RESERVE_KEEPOUT!r}, name='tool-reserve-GND', id='tool-reserve-GND-r4.1')"
    core.write_text(core.read_text() + "\n# pcbc tool commit: GND — the session's locks (journal calls t4)\n" + line + "\n")
    n = len(core.read_text().splitlines())
    _ok(["open", str(board), "--from", "core"])
    back = _ok(["uncommit", str(board), f"c{n}"])
    assert back["uncommitted"][0]["h"].startswith("r")
    assert _dry_lines(board) == [line]


# --- trial 6: the commit's verdict is the build's own (docs/ai-tools.md §13) ---------------------------------------


def _profile(**kw):
    base = {"gate": [], "drc": {}, "unconnected": {}, "router_open": {}, "islands": {}, "thermal": {}, "joints": {}, "parts": {}, "core_drc_notes": []}
    return {**base, **kw}


def test_judge_ranks_every_field_of_the_builds_verdict():
    """Round-5 checker: the commit compared a subset of the build's verdict, so a commit could add KiCad DRC items,
    unconnected items, plane islands, a worse thermal land or a weaker pour joint and write. `judge` compares the
    build's verdict field by field: a count larger, a plane gone, a land's verdict lower or its barrels fewer, a joint's
    vias fewer or its amps less refuse; the same or better does not."""
    from pcbc.tool import judge

    land = {"verdict": "served", "got": 12, "want": 12, "rise_c": 9.75, "budget_c": 10.0}
    joint = {"vias": 2, "needed": 2, "carries": 1.054, "amps": 1.0, "line": 79}
    base = _profile(drc={"warning:track_angle": 2, "warning:lib_footprint_issues": 12}, unconnected={"VIN": 4}, router_open={"VIN": 4},
                    islands={"GND B.Cu": 1, "3V3 In2.Cu": 1}, thermal={"U1.49": land}, joints={"3V3 U2.VOUT": joint},
                    core_drc_notes=["layout.core.py:7: track_angle: an old one"])
    same = judge(base, base)
    assert same["worse"] == [], "the baseline against itself"
    cand = _profile(drc={"warning:track_angle": 10, "warning:lib_footprint_issues": 12, "error:clearance": 1}, unconnected={"VIN": 4, "GND": 1}, router_open={"VIN": 5},
                    islands={"GND B.Cu": 2}, thermal={"U1.49": {**land, "verdict": "short", "got": 11, "rise_c": 10.1}}, joints={"3V3 U2.VOUT": {**joint, "vias": 1, "carries": 0.527}},
                    core_drc_notes=["layout.core.py:7: track_angle: an old one", "layout.core.py:24, layout.core.py:25: track_angle: Track angle (actual 90.000°)"])
    got = {w["key"]: w["fact"] for w in judge(base, cand)["worse"]}
    assert sorted(got) == ["drc:error:clearance", "drc:warning:track_angle", "islands:3V3 In2.Cu", "islands:GND B.Cu", "joint:3V3 U2.VOUT", "router_open:VIN", "thermal:U1.49", "unconnected:GND"], got
    assert got["drc:warning:track_angle"] == ("KiCad DRC: 10 warning item(s) of type track_angle on this commit's build, 2 on the build of layout.core.py as it is; "
                                               "on core lines: layout.core.py:24, layout.core.py:25: track_angle: Track angle (actual 90.000°)")
    assert got["unconnected:GND"] == "KiCad: 1 unconnected item(s) on GND on this commit's build, 0 on the build of layout.core.py as it is"
    assert got["islands:GND B.Cu"] == "the GND plane on B.Cu is 2 islands on this commit's build, 1 on the build of layout.core.py as it is (D.5)"
    assert got["islands:3V3 In2.Cu"] == "the 3V3 plane on In2.Cu is not filled on this commit's build; the build of layout.core.py as it is fills it in 1 island(s)"
    assert got["thermal:U1.49"].startswith("thermal U1.49: 11 of 12 barrel(s), 10.1 C of a 10 C budget (short) on this commit's build; the build of layout.core.py as it is has 12, 9.75 C (served)")
    assert got["joint:3V3 U2.VOUT"].startswith("the joint of 3V3 U2.VOUT to its pour (Path line 79): 1 via(s) carrying 0.527 A")
    # fewer barrels with the verdict unchanged, and a joint carrying less with as many vias, are worse too
    v = judge(base, {**base, "thermal": {"U1.49": {**land, "got": 13, "want": 12}}, "joints": {"3V3 U2.VOUT": {**joint, "carries": 1.0}}})["worse"]
    assert [w["key"] for w in v] == ["joint:3V3 U2.VOUT"], v
    v = judge(base, {**base, "thermal": {"U1.49": {**land, "got": 11, "want": 11}}})["worse"]
    assert [w["key"] for w in v] == ["thermal:U1.49"], v
    # better is not worse: fewer DRC items, fewer unconnected, more vias
    better = _profile(drc={"warning:track_angle": 1}, unconnected={"VIN": 3}, router_open={"VIN": 3}, islands={"GND B.Cu": 1, "3V3 In2.Cu": 1},
                      thermal={"U1.49": land}, joints={"3V3 U2.VOUT": {**joint, "vias": 3, "carries": 1.5}})
    assert judge(base, better)["worse"] == []


def test_judge_ranks_the_board_growing_and_excuses_only_a_moves():
    """r4's refuter, O1buck: a copper-only commit grew buck's Edge.Cuts 1.49 mm and was written ok:true, because the
    board's rect was reported, not ranked. A side of the outline (Edge.Cuts) or of the routing box further out than the
    baseline's is worse; a smaller board is not; and a commit with moves may grow it only as far as its moves alone do."""
    from pcbc.tool import excused_outline_rows, judge

    base = _profile(outline=[2.35, 4.66, 29.2, 24.96], outline_box=[2.35, 2.77, 29.2, 26.23])
    assert judge(base, base)["worse"] == []
    grown = {**base, "outline": [2.35, 4.66, 29.2, 26.45], "outline_box": [2.35, 2.77, 29.2, 26.45]}
    rows = judge(base, grown)["worse"]
    assert [(w["key"], w["kind"]) for w in rows] == [("outline:bottom", "outline"), ("outline_box:bottom", "outline")], rows
    assert rows[0]["fact"] == "the board's outline (Edge.Cuts) spans (2.35,4.66)-(29.2,26.45) on this commit's build; the build of layout.core.py as it is: (2.35,4.66)-(29.2,24.96) (bottom +1.49 mm; + is outward)"
    assert rows[1]["fact"].endswith("(bottom +0.22 mm; + is outward)")
    # every side, outward: left and top are smaller numbers
    out = judge(base, {**base, "outline": [2.0, 4.0, 29.5, 24.96]})["worse"]
    assert [w["key"] for w in out] == ["outline:left", "outline:top", "outline:right"], out
    assert [w["fact"].rsplit(" (", 1)[1] for w in out] == ["left +0.35 mm; + is outward)", "top +0.66 mm; + is outward)", "right +0.3 mm; + is outward)"], out
    # smaller, or within the fit's 4 decimals, is not worse; a missing rect (a declared outline has no routing box) neither
    assert judge(base, {**base, "outline": [2.4, 5.0, 29.2004, 24.0], "outline_box": []})["worse"] == []
    # a commit with moves grows the board as far as the build of its moves alone does (blinky's D1 by 0,2: the bottom
    # +2.7 mm, and the LED lock following it as far), and no further
    moves = {**base, "outline": [2.35, 4.66, 29.2, 26.45], "outline_box": [2.35, 2.77, 29.2, 26.0]}
    assert excused_outline_rows(rows, base, grown, moves) == [rows[0]], "Edge.Cuts as the moves make it; the routing box 0.45 mm past theirs"
    assert excused_outline_rows(rows, base, grown, {**moves, "outline_box": [2.35, 2.77, 29.2, 26.45]}) == rows
    assert excused_outline_rows(rows, base, grown, {**moves, "outline": [2.35, 4.66, 29.5, 26.0]}) == [], "a move east does not excuse a lock south"
    assert excused_outline_rows(rows, base, grown, None) == [], "no move: nothing is excused"


@pytest.mark.kicad
def test_a_move_grows_the_board_as_far_as_the_moves_alone_and_a_lock_no_further(tmp_path):
    """r5: with the board's rect ranked, a Place line may still grow a derived outline on purpose, as far as the build of
    the commit's moves alone does, and a lock no further. blinky: D1 moved 2 mm south grows the bottom 2.7 mm (measured,
    verify/r5-tools/blinky-move-A.log); a GND via near the east side of the session's routing box in the same commit grows
    the east side too, which the moves alone do not: refused, naming the via's call. Ripped, the move alone writes, its
    growth reported as the moves'."""
    from pcbc.stackup import get_stackup

    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board), "--from", "core"])
    _ok(["move", str(board), "D1", "--by", "0,2", "--accept", "FID*"])
    st = _session(board)
    x0, y0, x1, y1 = st.job.outline
    e = get_stackup(st.job.stackup).edge_clearance
    via = _ok(["via", str(board), f"{x1 - e - 0.3:g},{(y0 + y1) / 2:g}", "--net", "GND"])["call"]
    _ok(["preview", str(board)])
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    # the east side 0.35 mm past the moves' build, on Edge.Cuts and the routing box, named by the via's call alone; the
    # bottom, as far as the moves' build, is the moves' (verify/r5-tools/blinky-move-C.log)
    grown = [f for f in com["facts"] if f.startswith("the board's ")]
    assert [f.split(" spans ", 1)[0] for f in grown] == ["the board's outline (Edge.Cuts)", "the board's routing box"], com["facts"]
    for f in grown:
        assert " spans (2.9,8.4)-(16.35,22.7) on this commit's build; the build of layout.core.py as it is: (2.9,6.4)-(16,20) (right +0.35 mm; + is outward); the build of the commit's moves alone: (2.9,8.4)-(16,22.7) (worse than" in f, f
        assert f.endswith(f"it goes when any one of these is left out: the locks of call {via}, layout.core.py:{com['first_line']} ({via}.1) as the commit writes them{BY_BUILDS}"), f
    moved = com["outline_grown_by_moves"]
    assert [f.split(" spans ", 1)[0] for f in moved] == ["the board's outline (Edge.Cuts)", "the board's routing box"], moved
    assert all(f.endswith("(bottom +2.7 mm; + is outward); the build of the commit's moves alone spans (2.9,8.4)-(16,22.7)") for f in moved), moved
    _ok(["rip", str(board), via])
    _ok(["preview", str(board)])
    com = _ok(["commit", str(board)])
    assert [f.split(" spans ", 1)[0] for f in com["outline_grown_by_moves"]] == ["the board's outline (Edge.Cuts)", "the board's routing box"], com
    assert all("(bottom +2.7 mm; + is outward); the build of the commit's moves alone spans (2.9,8.4)-(16,22.7)" in f for f in com["outline_grown_by_moves"]), com["outline_grown_by_moves"]
    assert "Place('D1', at=" in core.read_text()


@pytest.mark.kicad
def test_a_commit_that_grows_the_board_is_refused(buck_built, tmp_path):
    """r4's refuter, O1buck: `via 15,25.5 --net GND` (0.54 mm past buck's drawn bottom edge, inside the routing box the
    session judges a call against), then preview and commit. The build grew Edge.Cuts' bottom 24.96 -> 26.45 (+1.49 mm,
    545 -> 585 mm2, the router laying GND copper to reach the via), and the commit wrote it with ok:true. It is refused
    now, naming the outline, the routing box and the lock (measured on cf3d56f + this fix, verify/r5-tools/o1buck.log)."""
    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    _ok(["via", str(board), "15,25.5", "--net", "GND"])
    pv = _ok(["preview", str(board)])
    assert pv["edges"]["grown_mm"] == {"bottom": 1.49}, "the preview showed the edge"
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    cause = f"the commit's one group of lines: the locks of call t1, layout.core.py:{com['first_line']} (t1.1) as the commit writes them"
    assert com["facts"][1:] == [
        "the board's outline (Edge.Cuts) spans (2.35,4.66)-(29.2,26.45) on this commit's build; the build of layout.core.py as it is: (2.35,4.66)-(29.2,24.96) (bottom +1.49 mm; + is outward) (worse than the build of layout.core.py as it is); " + cause,
        "the board's routing box spans (2.35,2.77)-(29.2,26.45) on this commit's build; the build of layout.core.py as it is: (2.35,2.77)-(29.2,26.23) (bottom +0.22 mm; + is outward) (worse than the build of layout.core.py as it is); " + cause,
    ], com["facts"]


T10_WAYPOINTS = "20.684,5.864@B.Cu;20.684,7.134@B.Cu;22.208,7.134@B.Cu;22.208,5.864@B.Cu;20.684,5.864@B.Cu"
"""Round-5 checker, T10buck: FB laid as a closed loop on B.Cu round R_FB_BOT.2 and its locked GND tap via (g41/g89 at
(21.6071, 6.45); g41/g77 on 2446c83's gen). The checker's loop was "20.6,5.9;20.6,7.25;22.3,7.25;22.3,5.9"; on dev-next's
router those points are off its lattice and each leg ends in a sub-grid jog, two micro segments of FB's own (measured,
verify/r4-tools/scen/t10.log), so the loop's corners are the nearest lattice points (pitch 0.254 mm from the via at
(20.684, 5.61) the router lays) that still enclose the tap via."""


@pytest.mark.kicad
def test_commit_judges_kicads_fill_and_counts_on_buck(buck_built, tmp_path):
    """Round-5 checker, T10buck: FB re-routed as a loop on B.Cu beside two locked GND pieces split the B.Cu GND plane in
    two and left R_FB_BOT.2 on the cut-off island. The session's own `pcbc tool kicad` said so; the commit wrote it
    (`pad_parts` joined every GND item on B.Cu through the pour, and the plane gate, the islands, KiCad's unconnected
    items and its DRC counts were not compared). The commit's verdict is now the build's own, KiCad's fill included,
    and it names the two groups whose absence each clears the cut."""
    from pcbc.tool import _ctx, fill_islands, pad_parts

    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    # R_FB_BOT.2's GND tap by its role (g41 and g89 on 4a4f429's gen, g41 and g77 on 2446c83's; g41 and g91 where router-r4
    # meets tools-r4, VIN's routed links numbered before it: g89 there is C_IN1.2's tap)
    _ok(["lock", str(board), *_role(board, "tap", "R_FB_BOT.2")])
    _ok(["rip", str(board), "FB"])
    _ok(["route", str(board), "FB:R_FB_TOP.2->U1.4", "--layers", "F.Cu"])
    _ok(["route", str(board), "FB:R_FB_BOT.1->R_FB_TOP.2", "--waypoints", T10_WAYPOINTS])
    # The derived outline holds the core copper (`pcb_place`): the loop's via at (20.684, 5.61) moves the top edge 0.25 mm
    # (on 2446c83's placement the outline held it already). The first preview shows that edge, the second nothing new.
    # Where router-r4 meets tools-r4 (r4-integrate, verify/r4-integrate/probe-buck-2.log) the top edge is 4.66 before and 4.4
    # after (VIN's routed links hold it), and VIN's C_IN2.1 -> U1 feed moves its via 0.254 mm south of the loop's
    assert _ok(["preview", str(board)])["changes"] == [
        "the board: the build's Edge.Cuts spans (2.35,4.4)-(29.2,24.96), the session showed (2.35,4.66)-(29.2,24.96) (top +0.26 mm; + is outward)",
        "VIN: the build lays 2 tracks (g97 route B.Cu (18.144,8.404)-(18.144,5.356) 0.16 mm; g105 route F.Cu (18.144,5.356)-(18.76,5.972) 0.16 mm) and 1 via (g42 route at (18.144,5.356)) the session did not show",
        "VIN: the build does not lay 3 tracks (was g104 route B.Cu (18.144,8.404)-(18.144,5.864) 0.16 mm; was g105 route B.Cu (18.144,5.864)-(18.398,5.61) 0.16 mm; was g115 route F.Cu (18.398,5.61)-(18.76,5.972) 0.16 mm) and 1 via (was g44 route at (18.398,5.61)) the session showed",
        "GND: the build draws 1 pour/rule area object(s) the session did not show (the outline fit redraws the pours)",
        "GND: the build does not draw 1 pour/rule area object(s) the session showed (the outline fit redraws the pours)",
    ]
    assert _ok(["preview", str(board)])["changes"] == []
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    assert com["facts"][0] == "nothing was written: the build of this commit has facts the build of layout.core.py as it is does not have, or has them worse"
    first = com["first_line"]
    # FB's lines come first (t3's one, then the loop's 15), then the GND lock's two
    lock = f"the locks of call t1, layout.core.py:{first + 16}-{first + 17} (t1.1, t1.2) as the commit writes them"
    loop = f"the locks of call t4, layout.core.py:{first + 1}-{first + 15} ("
    both = "it goes when any one of these is left out: "
    by_head = {f.split(" (", 1)[0]: f for f in com["facts"][1:]}
    for head in ("the planes the taps weld to: the GND plane on B.Cu is 2 islands, so a fragment has been cut off it",
                 "KiCad: 1 unconnected item(s) on GND on this commit's build, 0 on the build of layout.core.py as it is",
                 "the GND plane on B.Cu is 2 islands on this commit's build, 1 on the build of layout.core.py as it is"):
        f = by_head.get(head)
        assert f is not None and f"{both}{lock}; {loop}" in f and "call t3" not in f, (head, com["facts"])
    (opened,) = [f for f in com["facts"] if f.startswith("open: GND: ")]
    assert "this commit's build leaves them apart in 2 groups (C_IN1.2, C_IN2.2, C_OUT1.2, C_OUT2.2 +3 more | R_FB_BOT.2), on KiCad's fill" in opened, opened
    (drc,) = [f for f in com["facts"] if f.startswith("KiCad DRC: ") and " item(s) of type " in f]
    corners = [f for f in com["facts"] if f.startswith("KiCad DRC: layout.core.py:") and ": track_angle: " in f]
    assert corners and all(" — a new item on this commit's lines; " in f and loop in f for f in corners), corners
    # 14 new items, as on 2446c83 (16 against 2 there): 18 against the batch's 4 on dev-next 4a4f429's buck (measured)
    assert drc.startswith("KiCad DRC: 18 warning item(s) of type track_angle on this commit's build, 4 on the build of layout.core.py as it is; on core lines: layout.core.py:"), drc
    assert com["baseline"]["source"].startswith("built at call t") and com["time"]["candidate_verdict_s"] > 0
    # the pour joins an item only where KiCad's fill reaches it: R_FB_BOT.2 is apart on the fill, joined without it
    ctx = _ctx(board)
    filled = Path(ctx.st.preview["board"]).read_text()
    assert "GND" not in pad_parts(ctx.scene), "unfilled, the B.Cu pour joins every GND item on B.Cu"
    assert pad_parts(ctx.scene, fill_islands(filled))["GND"][1] == ["R_FB_BOT.2"]


@pytest.mark.kicad
def test_an_omit_that_keeps_nothing_out_is_not_written(buck_built, tmp_path):
    """Round-5 checker, T5bnode (minor): the build noted that an Omit kept nothing out, and the commit wrote it as a
    line. EN is not a plane net, so the tap pattern lays nothing for R_EN.1: `Omit('tap', 'R_EN.1')` holds nothing, and
    the commit refuses it, naming the line and the lock."""
    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    (o,) = _ok(["omit", str(board), "tap:R_EN.1"])["omitted"]
    pv = _ok(["preview", str(board)])
    n = len(before.rstrip("\n").split("\n")) + 3
    note = f"layout.core.py:{n}: Omit('tap', 'R_EN.1') kept nothing out: the tap pattern lays no copper whose role is R_EN.1 on this board"
    assert pv["omit_notes"] == [note], pv["omit_notes"]
    code, dry = run(["commit", str(board), "--dry"])
    code2, com = run(["commit", str(board)])
    fact = f"{note} (the absence lock {o['h']}); an Omit is written only where the build would lay the copper it names"
    assert code == 1 and dry["facts"] == [fact], dry
    assert code2 == 1 and com["facts"] == ["nothing was written", fact] and core.read_text() == before, com


def _tvia(board, at):
    return next(h for a, h in _thermal(board) if a == at)


@pytest.mark.kicad
def test_commit_refuses_a_thermal_land_left_bare_or_with_no_barrel(c3_built, tmp_path):
    """Round-5 checker, C2c3 and T1node: an Omit of the only barrel of a pad of U1.49 (bare, a fatal fact of the build's
    thermal gate) and an Omit of the whole array (0 of 9 barrels, 116.97 C on node's 10 C budget) were written; and the
    build's thermal gate made no fact of a land with no barrel at all. Both are refused now, and the build fails on the
    second as it does on the first."""
    from pcbc.build import build_job

    board = _built_copy(c3_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    # the centre pad's barrel, (11.8499, 7.45) on 2446c83's placement: U1 moved 0.25 mm up and left onto the grid, so the
    # bare pad is (12, 7.6) (was (12.25, 7.85)) and the closest pair 1.97 mm (was 1.975), measured on dev-next 4a4f429.
    # Where router-r4 meets tools-r4 the batch's land is bare already: LED's B.Cu track g217 passes pad 9 (13.98, 9.58) at
    # y 9.698, 0.048 mm inside the copper clearance of the best of its 4 sites, so the batch lays 9 barrels with pad 9 bare
    # (8.99 C, `bare`). The Omit leaves a second pad bare, the centre's, which the baseline serves: the gate's fact names
    # both pads, a new fact, and the land has one barrel fewer (verify/r4-integrate/tool-c3.log, measured on r4-held). A
    # land the baseline serves going bare is the whole-array Omit's below (bare -> none), and `judge`'s unit test.
    (o,) = _ok(["omit", str(board), _tvia(board, (11.5999, 7.2))])["omitted"]
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board)])
    cause = f"the commit's one group of lines: the locks of call t1, layout.core.py:{com['first_line']} ({o['h']}) as the commit writes them"
    assert code == 1 and core.read_text() == before, com
    pad9 = "thermal U1.49: bare pad at (13.98,9.58) (pad 9 of the land's 9) has no barrel: all 4 of its 4 site(s) tried, worst blocker LED [LED] at 13.889,9.698 leaving -0.048 mm of 0.200 mm (rule: copper)"
    assert com["facts"][1:] == [
        "a thermal land is not served: thermal U1.49: 8 of 9 barrel(s) on GND, 8 inside the land, 7 of its 9 pads with one and 8 inside the GND zone on B.Cu, closest pair 0.800101 mm — 28.89 K/W, 10.11 C of a 10 C budget (bare): 2 of its 9 pads carry no barrel ((13.98,9.58), (12,7.6)) — " + pad9 + " (new: the build of layout.core.py as it is has no such fact); " + cause,
        "thermal U1.49: 8 of 9 barrel(s), 10.11 C of a 10 C budget (bare) on this commit's build; the build of layout.core.py as it is has 9, 8.99 C (bare) (worse than the build of layout.core.py as it is); " + cause,
    ], com["facts"]
    # the baseline's own fact, pad 9 alone bare, is a different fact of the same gate: the candidate's names two pads
    assert "a thermal land is not served: thermal U1.49: 9 of 9 barrel(s) on GND, 9 inside the land, 8 of its 9 pads with one and 9 inside the GND zone on B.Cu, closest pair 0.800101 mm — 25.68 K/W, 8.99 C of a 10 C budget (bare): 1 of its 9 pads carry no barrel ((13.98,9.58)) — " + pad9 in com["facts_the_commit_clears"], com["facts_the_commit_clears"]
    _ok(["rip", str(board), o["h"]])
    (o,) = _ok(["omit", str(board), "thermal:U1.49"])["omitted"]
    _ok(["preview", str(board)])
    none = "a thermal land is not served: thermal U1.49: 0 of 9 barrel(s) on GND, 0 inside the land, 0 of its 9 pads with one and 0 inside the GND zone on B.Cu, closest pair 0 mm — 0 K/W, "
    gates = _ok(["kicad", str(board)])["gates"]["a thermal land is not served"]
    assert len(gates) == 1 and gates[0].endswith("(none): none of its 9 pad(s) carries a barrel"), gates
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    assert len(com["facts"]) == 3 and com["facts"][1].startswith(none) and "(none): none of its 9 pad(s) carries a barrel (new: " in com["facts"][1], com["facts"]
    # bare -> none: the land's verdict lower (the batch's own is `bare` since router-r4 meets tools-r4; `served` before)
    assert com["facts"][2].startswith("thermal U1.49: 0 of 9 barrel(s), ") and "(none) on this commit's build; the build of layout.core.py as it is has 9, 8.99 C (bare)" in com["facts"][2], com["facts"]
    # the build: an Omit of the whole array is a fact it fails on, with nets open or not
    core.write_text(before + "Omit('thermal', 'U1.49')\n")
    out = build_job(board, upto="route")
    assert any(line.startswith("  also: " + none) and "(none): none of its 9 pad(s) carries a barrel" in line for line in out["error"].split("\n")), out["error"]


@pytest.fixture(scope="module")
def node_built(tmp_path_factory):
    from pcbc.build import build_job

    board = _copy("node", tmp_path_factory.mktemp("node"))
    res = build_job(board, upto="route")
    # USB_DN where router-r4 meets tools-r4 (r4-integrate, 2026-10-19: verify/r4-integrate/boards-main/build-node.json):
    # the promotion round with USB_DP and VBUS first routes VBUS's tee, and USB_DN's U3.4 -> U1.26 is left open on the
    # usb_hs preset's 2-via budget; VBUS on dev-next 4a4f429 (USB_DP routed there with an R-X4 fact), and VBUS with
    # USB_DP on 2446c83's placement
    assert res.get("unrouted") == ["USB_DN"], res.get("error")
    return board, res


@pytest.mark.kicad
def test_commit_refuses_a_weaker_pour_joint_and_a_short_land_on_node(node_built, tmp_path):
    """Round-5 checker, T5bnode: `omit tap:U2.5` and `via --from U2.5` halved 3V3's joint to its pour (2 vias, 1.054 A, to
    0 vias) and the commit wrote it: the pour joint gate reads the fill, and was not compared. The commit refuses it now,
    naming the groups it comes from (the Omit alone on 2446c83's node; either group alone on dev-next's). The build said
    the Omit kept nothing out: it held the tap in the first adoption pass, and the pass after it found U2.5 welded by the
    locked via; the build now lists it as held.
    Then an Omit of one of the two barrels of a pad of U1.49: the land is short (11 of 12), which the build reports and
    does not fail on, and the commit refuses it by the land's field: its verdict lower and a barrel fewer."""
    board = _built_copy(node_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    (o,) = _ok(["omit", str(board), "tap:U2.5"])["omitted"]
    _ok(["via", str(board), "28.261,30.35", "--net", "3V3", "--from", "U2.5"])
    pv = _ok(["preview", str(board)])
    assert pv["omit_notes"] == [] and [(x["pattern"], x["owner"], x["pass"]) for x in pv["omitted"]] == [("tap", "U2.5", 1)], pv
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    # Each group alone makes the joint 0 vias on dev-next 4a4f429's node (measured): the Omit takes U2.5's tap, and the via
    # lock welds U2.5 to its own via, so the build lays no tap there either (`patterns.tap`); its via does not reach the
    # In2.Cu pour's joint. So the fact stays without either group, and both are named (on 2446c83's node it went with the
    # Omit alone).
    first = com["first_line"]
    cause = (f"it goes when these are left out together, and stays when either half of them is: the locks of call t1, layout.core.py:{first + 2} ({o['h']}) "
             f"as the commit writes them; the locks of call t2, layout.core.py:{first}-{first + 1} (t2.1, t2.2) as the commit writes them{BY_BUILDS}")
    assert com["facts"][1:] == [
        "a joint to a pour carries less than its station draws: Path(\"3V3\") line 79: U2.VOUT supplies 1 A, and its joint to the 3V3 pour on In2.Cu is 0 vias (0.35/0.2 mm; via_barrel 0.527 A at 10 C) (new: the build of layout.core.py as it is has no such fact); " + cause,
        "the joint of 3V3 U2.VOUT to its pour (Path line 79): 0 via(s) carrying 0 A of the 1 A it supplies on this commit's build; the build of layout.core.py as it is has 2 via(s), 1.054 A (worse than the build of layout.core.py as it is); " + cause,
    ], com["facts"]
    _ok(["rip", str(board), o["h"], "t2"])
    (o,) = _ok(["omit", str(board), _tvia(board, (10.4452, 9.155))])["omitted"]  # (10.7001, 9.4) on 2446c83's placement
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    assert com["baseline"]["source"].startswith("built at call t") and com.get("cached") is None
    (f,) = com["facts"][1:]
    assert f.startswith("thermal U1.49: 11 of 12 barrel(s), ") and "(short) on this commit's build; the build of layout.core.py as it is has 12, 9.75 C (served) (worse than the build of layout.core.py as it is); the commit's one group of lines: " in f, f


def test_verdict_profile_is_the_builds_verdict_and_reads_kicads_unconnected_lines():
    """The profile a commit compares is the build's verdict (`build.route_verdict`'s gates and KiCad's checks) as fields.
    The build's lines for KiCad's unconnected items are read, not compared: which two items KiCad names for a missing
    link differs between runs on one board (trial 6, measured on T10buck's candidate), and their count is compared by net."""
    from types import SimpleNamespace

    from pcbc.tool import verdict_profile

    ctx = SimpleNamespace(scene=SimpleNamespace(items=[], zone_rules=()))
    out = {
        "entry": {
            "drc_by_type": {"unconnected": 5, "warning:track_angle": 16},
            "open_links": {"router": {"VIN": 4}, "kicad": {"GND": 1, "VIN": 4}},
            "planes": {"islands": {"GND B.Cu": 2}, "area_mm2": {"GND B.Cu": 470.33}, "fails": []},
            "thermal": {"arrays": [{"pad": "U1.49", "verdict": "none", "got": 0, "want": 12, "rise_c": 116.97, "budget_c": 10.0}]},
            "pour_joints": [{"net": "3V3", "line": 79, "station": "U2.VOUT", "amps": 1.0, "needed": 2, "vias": 0, "carries": 0.0}],
            "core_drc_notes": ["layout.core.py:24: track_angle: x"],
        },
        "gate_fails": [("the planes the taps weld to: ", ["the GND plane on B.Cu is 2 islands"]), ("a thermal land is not served: ", ["thermal U1.49: none"]), ("a guard is not welded to its pour: ", [])],
        "copper_fails": ["layout.core.py:32: unconnected: Missing connection between items", "5 unconnected item(s): Missing connection between items",
                         "KiCad reports GND unconnected and the router reported them routed; core lines on them: layout.core.py:31, layout.core.py:32"],
        "error": "unrouted: VIN",
        "unrouted": ["VIN"],
    }
    p = verdict_profile(ctx, out, "")
    assert p["gate"] == ["the planes the taps weld to: the GND plane on B.Cu is 2 islands", "a thermal land is not served: thermal U1.49: none",
                         "KiCad reports GND unconnected and the router reported them routed; core lines on them: layout.core.py:31, layout.core.py:32"], p["gate"]
    assert p["unconnected_lines"] == out["copper_fails"][:2]
    assert (p["drc"], p["unconnected"], p["router_open"], p["islands"]) == ({"warning:track_angle": 16}, {"GND": 1, "VIN": 4}, {"VIN": 4}, {"GND B.Cu": 2})
    assert p["thermal"] == {"U1.49": {"verdict": "none", "got": 0, "want": 12, "rise_c": 116.97, "budget_c": 10.0}}
    assert p["joints"] == {"3V3 U2.VOUT": {"vias": 0, "needed": 2, "carries": 0.0, "amps": 1.0, "line": 79}}
    assert p["parts"] == {} and p["area_mm2"] == {"GND B.Cu": 470.33} and p["unrouted"] == ["VIN"]


@pytest.mark.kicad
def test_a_waypoint_layer_change_lays_its_via_and_routed_means_joined(buck_built, tmp_path, monkeypatch):
    """Round-6 checker, S1buck-try1: `route EN --waypoints "17.088,5.844@B.Cu;17.088,8.638@B.Cu"` said routed, with an
    F.Cu segment ending at the first waypoint and a B.Cu segment starting there and no via (open_after 1); the build then
    called the locked copper an internal router error. The search reached the waypoint on B.Cu with its layer change at
    the waypoint's own cell, and the rebuild dropped that one-point run and the via with it. Now the via is laid there,
    and a link whose own copper does not join its two ends is never called routed."""
    from pcbc import tool as T

    # The checker's waypoints were (17.088, 5.844) and (17.088, 8.638). Since r3-grid the router's lattice does not hold
    # them: the leg reaches (17.128, 5.864), changes layer there and jogs 0.028 mm on B.Cu to the waypoint (b5d1a7f's
    # sub-grid jog), so the layer change is no longer at the waypoint's own cell. Two lattice points on the same line keep
    # the case: the search reaches the first waypoint on B.Cu with its layer change at that waypoint's cell (dev-next
    # 4a4f429's buck, measured).
    EN_WAYS = "17.128,5.864@B.Cu;17.128,8.658@B.Cu"
    EN_TURN = (17.128, 5.864)

    board = _built_copy(buck_built[0], tmp_path)
    _ok(["open", str(board)])
    _ok(["rip", str(board), "EN"])
    # r4's refuter, R1buck: the same lattice point twice on B.Cu crashed (IndexError at `arrive = runs[-1][0]`); a fact now
    code, rep = run(["route", str(board), "EN", "--waypoints", "17.382,6.372@B.Cu;17.382,6.372@B.Cu", "--dry"])
    assert code == 1 and rep["facts"] == ["--waypoints: waypoints 1 and 2 are the same point (17.382,6.372): the leg between them has no length; give the point once (x,y@L names the layer the copper passes it on)"], rep
    res = _ok(["route", str(board), "EN", "--waypoints", EN_WAYS, "--dry"])
    (row,) = res["routed"]
    vias = [tuple(p["at"]) for p in row["pieces"] if p["kind"] == "via"]
    assert EN_TURN in vias, row["pieces"]
    f = next(p for p in row["pieces"] if p["kind"] == "seg" and p["layer"] == "F.Cu" and tuple(p["b"]) == EN_TURN)
    assert f, "the F.Cu leg ends at the waypoint, where the via is"
    done = _ok(["route", str(board), "EN", "--waypoints", EN_WAYS])
    assert done["open_after"] == 0
    # The guard alone: with the layer fix undone, the same route is refused, not called routed.
    _ok(["rip", str(board), done["call"]])
    monkeypatch.setattr(T, "_leg_layers", lambda runs, r, la, lb: runs)
    code, bad = run(["route", str(board), "EN", "--waypoints", EN_WAYS])
    assert code == 1 and not bad["ok"], bad
    (row,) = bad["routed"]
    assert row["routed"] is False and row["fact"].startswith("the copper the search laid does not join R_EN.2 to U1.5: its 8 pieces are 2 piece(s) of copper"), row
    assert bad["open_after"] == 1


@pytest.mark.kicad
def test_a_reserved_spot_inside_a_thermal_land_keeps_the_nets_taps_and_barrels(node_built, tmp_path):
    """Round-6 checker, R1node: three thermal vias ripped and one GND spot reserved where one stood, inside U1.49's land.
    The preview's build dropped 50 GND tracks and 58 vias board-wide: the spot's rule area was held to GND's 0.2 mm
    clearance to a no-net neighbour, so the land's corner pad could neither be tapped (its stub 0.146 mm from the spot)
    nor left by the router, GND was unfinished and all of its copper was withheld. A rule area asks no clearance
    (`route_scene._pair_clashes`); the build now routes round the spot and keeps every tap and barrel."""
    board = _built_copy(node_built[0], tmp_path)
    _ok(["open", str(board)])
    # The checker ripped g98 (the barrel at (10.700051, 9.39995) in the land's corner pad) and g191, g194 (the router's GND
    # links that joined that pad to the land), and reserved the barrel's spot. On dev-next 4a4f429's node (U1 0.25 mm up
    # and left, on the grid) the corner pad's barrel is g98 at (10.445203, 9.154976), and the router joins the pad to the
    # land along its bottom row only: g207 from its anchor to its edge and g211 on to the next pad. Where router-r4 meets
    # tools-r4 the barrel is still g98 at that spot, and the two router links are g214 and g218 (g207 and g211 are GND taps
    # elsewhere now: U1.49's own tap stub is g213), and USB_DN is the batch's open net (measured on cf3d56f's node,
    # verify/r5-tools/node-roles.log).
    st0 = _session(board)
    assert [(e.piece.kind, e.piece.reason, e.piece.a) for e in st0.entries if e.h in ("g98", "g214", "g218")] == [
        ("via", "thermal", (10.445203, 9.154976)), ("seg", "route", (10.020152, 9.580026)), ("seg", "route", (10.795171, 9.58))]
    _ok(["rip", str(board), "g98", "g214", "g218"])
    _ok(["reserve", str(board), "10.445203,9.154976", "--net", "GND"])
    pv = _ok(["preview", str(board)])
    assert not any(c.startswith("GND: the build does not lay") for c in pv["changes"]), pv["changes"]
    step = pickle.loads((session_dir(board) / "preview" / "step.pkl").read_bytes())
    assert step["unrouted"] == node_built[1]["unrouted"] == ["USB_DN"], step["unrouted"]
    gen = (session_dir(board) / "preview" / "layout.gen.py").read_text()
    assert gen.count('Via("GND"') == 59 and "pcbc:thermal:U1.49" in gen, "every GND via of the batch, the land's 12 barrels among them"


S1_SW = "warning:track_angle | Track [SW] on F.Cu, length 0.5000 mm @ (15.224,8.600) | Track [SW] on F.Cu, length 1.2000 mm @ (15.510,8.886)"
S1_EN = "warning:track_angle | Track [EN] on B.Cu, length 0.2340 mm @ (16.600,8.638) | Track [EN] on B.Cu, length 1.6380 mm @ (16.600,7.000)"


def test_judge_compares_drc_items_by_identity_and_every_ledger_field():
    """Round-6 checker, S1buck: KiCad's DRC was compared by count per type, so the SW corners going away hid a new 90
    degree corner on the commit's own EN lines (track_angle 2 against 2), and it was written. An item is compared by
    what it is (severity, type, the items it names by description and position): one the baseline has not, on a commit
    line, refuses whatever the count. One on no core line is the router's copper moving, held by the counts. Then the
    fields the build reports that the judge never read (`tool.FIELDS`): what each rail carries, returns not
    served, segments off 0/45/90 and micro ones, same-net slivers, unrouted nets, the property check's fails, the
    router. A pattern's refusal is read, not ranked: the router lays the link instead, or the open link is ranked. The board's
    rect was read, not ranked (a Place move grows a derived outline on purpose, blinky's D1 by 0.5 mm: 2.7 mm); since r5
    it is ranked, a side further out refusing (r4's refuter, O1buck: a lock grew buck 1.49 mm), and only a growth whose
    cause is a move alone is excused (`excused_outline_rows`). KiCad's items that read a path rule's number
    (a length, a skew) and the canary are left to their gates and counts: a shorter feedback path is a new item too."""
    from pcbc.tool import judge

    item = lambda i, *ls: {"id": i, "lines": list(ls), "text": f"track_angle: {i[:40]}"}
    base = _profile(drc={"warning:track_angle": 2}, drc_items=[item(S1_SW), item(S1_SW.replace("15.224", "15.300"))])
    swap = _profile(drc={"warning:track_angle": 2}, drc_items=[item(S1_EN, "layout.core.py:23", "layout.core.py:24"), item(S1_EN.replace("16.600,7.000", "16.600,7.100"), "layout.core.py:24")])
    rows = judge(base, swap, {"layout.core.py:23", "layout.core.py:24"})["worse"]
    assert [r["key"] for r in rows] == [f"drc_item:{S1_EN}", f"drc_item:{S1_EN.replace('16.600,7.000', '16.600,7.100')}"], rows
    assert rows[0]["fact"].startswith("KiCad DRC: layout.core.py:23, layout.core.py:24: track_angle: "), rows[0]["fact"]
    assert judge(base, swap, {"layout.core.py:30"})["worse"] == [], "a new item on a core line the commit did not write is held by the counts"
    assert [r["key"] for r in judge(base, swap)["worse"]] == [r["key"] for r in rows], "an attribution build (lines=None) takes every core line"
    moved = _profile(drc={"warning:track_angle": 2}, drc_items=[item(S1_SW), item(S1_SW.replace("15.224", "15.900"))])
    assert judge(base, moved, set())["worse"] == [], "the router's copper moving (no core line) is held by the counts"
    measured = "warning:length_out_of_range | Pad 1 [5V] of R_FB_TOP on F.Cu @ (20.000,8.000) | Track [5V] on F.Cu, length 3.0000 mm @ (19.750,9.000)"
    shorter = _profile(drc={"warning:track_angle": 2, "warning:length_out_of_range": 1}, drc_items=[item(S1_SW), item(S1_SW.replace("15.224", "15.300")), item(measured, "layout.core.py:23")])
    assert [r["key"] for r in judge({**base, "drc": {**base["drc"], "warning:length_out_of_range": 1}}, shorter, {"layout.core.py:23"})["worse"]] == [], "a path rule's number is its gate's"
    canary = {"id": "warning:length_out_of_range | Track [LED] on F.Cu, length 1.8125 mm @ (12.000,12.000)", "lines": ["layout.core.py:7"], "text": "length_out_of_range: Track length out of range (rule 'pcbc_canary' max length 0.0010 mm; actual 1.8125 mm)"}
    assert judge(base, {**base, "drc_items": [*base["drc_items"], canary]}, {"layout.core.py:7"})["worse"] == [], "the canary fires on purpose"
    same_item_on_a_lock = _profile(drc={"warning:track_angle": 2}, drc_items=[item(S1_SW, "layout.core.py:23"), item(S1_SW.replace("15.224", "15.300"))])
    assert judge(base, same_item_on_a_lock, {"layout.core.py:23"})["worse"] == [], "a gen line locked verbatim carries the baseline's item"

    rail = {"carries": 1.999, "amps": 2.0, "verdict": "ok", "where": "L1.2->C_OUT1.1"}
    base = _profile(rules={"pcbc_geometry_angles": 2}, power={"5V (Path line 48)": rail}, returns={"USB_DN net_change": 2}, bar={"GND off45": 1},
                    slots={"GND F.Cu": 1}, refusals=["hop BOOT: C_BOOT.1 at (15.51,6.464) (no candidate)"], unrouted=["VIN"], outline=[2.31, 4.89, 29.12, 24.68],
                    layout_check=[], router="native")
    assert judge(base, base)["worse"] == []
    worse = _profile(rules={"pcbc_geometry_angles": 3}, power={"5V (Path line 48)": {**rail, "carries": 1.21, "verdict": "under current"}}, returns={"USB_DN net_change": 2, "USB_DP lost": 1},
                     bar={"GND off45": 1, "EN off45": 1, "EN micro": 1}, slots={"GND F.Cu": 2}, refusals=["hop BOOT: C_BOOT.1 at (15.51,6.464) (no candidate)", "tap GND: U1.49 (via_in_pad)"],
                     unrouted=["VIN", "GND"], outline=[2.31, 4.5, 29.12, 24.68], layout_check=["EN: a dangling end"], router="krt")
    got = sorted(r["key"] for r in judge(base, worse)["worse"])
    # top 4.89 -> 4.5: the board grown 0.39 mm, worse since r5 (it was not compared)
    assert got == ["bar:EN micro", "bar:EN off45", "layout_check:EN: a dangling end", "outline:top", "power:5V (Path line 48)", "returns:USB_DP lost",
                   "router", "slots:GND F.Cu", "unrouted:GND"], got
    less = judge(base, {**base, "power": {"5V (Path line 48)": {**rail, "carries": 1.5}}})["worse"]
    assert [r["key"] for r in less] == ["power:5V (Path line 48)"], "less carried at the same verdict is worse"
    lower = judge(base, {**base, "power": {"5V (Path line 48)": {**rail, "verdict": "under floor"}}})["worse"]
    assert [r["key"] for r in lower] == ["power:5V (Path line 48)"], "a lower verdict carrying as much is worse"
    better = _profile(**{**base, "rules": {}, "power": {"5V (Path line 48)": {**rail, "carries": 2.5}}, "returns": {}, "bar": {}, "slots": {}, "refusals": [], "unrouted": [],
                         "outline": [2.4, 4.9, 29.0, 24.6]})
    assert judge(base, better)["worse"] == [], "fewer, more carried, a smaller board: not worse"


@pytest.mark.kicad
def test_every_field_the_build_reports_is_ranked_must_not_change_or_reported(buck_built):
    """Round-6 checker: fields the build reports were never read by the judge (the worst, via-in-pad blockers, which fab
    refuses). `tool.FIELDS` states for every field of the build's record, its stages' and fab's whether a commit ranks
    it, holds it unchanged, or only reports it, and why; a field the build adds fails here until it is classified."""
    import re

    from pcbc.tool import FIELDS

    _board, res = buck_built
    keys = {f"build.{k}" for k in res}
    for st in res["steps"]:
        if st["stage"] == "route":
            keys |= {f"route.{k}" for k in st}
        else:
            keys.add(f"{st['stage']}.*")
    fab_src = (Path(__file__).resolve().parent.parent / "src" / "pcbc" / "fab.py").read_text()
    body = fab_src[fab_src.index("def fab_job("):]
    body = body[: body.index("\ndef ", 10)]
    keys |= {f"fab.{k}" for k in re.findall(r'result\["(\w+)"\]', body)}
    keys |= {f"fab.{k}" for k in re.findall(r'^        "(\w+)": ', body[body.index("result = {"):body.index("lock_fail = ")], re.M)}
    keys -= {"fab.error", "fab.fab", "fab.pcb", "fab.kicad_cli"}  # fab's error (its parts are the gates above), and paths
    missing = sorted(k for k in keys if k not in FIELDS)
    assert missing == [], missing
    assert {c for c, _why in FIELDS.values()} == {"ranked", "must-not-change", "reported"}
    assert all(why for _c, why in FIELDS.values()), "every classification carries its reason"
    route = next(st for st in res["steps"] if st["stage"] == "route")
    assert set(route["fab"]) == {"via_in_pad_blockers", "no_via", "bottleneck", "ampacity", "cpl_fails"}, route["fab"]
    # Since router-r4 VIN routes 3 of its 4 links (dropped whole on 4a4f429, where ampacity said "VIN has no copper/plane for
    # Path line 53's 1.36 A"), so it has copper and its open C_IN2.1 -> C_IN1.1 is the bottleneck's verdict (r4-integrate,
    # verify/r4-integrate/probe-buck-1.log)
    assert route["fab"]["ampacity"] == [], route["fab"]
    assert route["fab"]["bottleneck"]["VIN (Path line 53)"]["verdict"] == "open", route["fab"]


@pytest.mark.kicad
def test_commit_refuses_a_new_drc_item_on_its_lines_that_a_swap_hides_from_the_count(buck_built, tmp_path):
    """Round-6 checker, S1buck: SW re-routed (its two 97 degree corners at U1.2 gone) and EN routed with a 90 degree
    corner on B.Cu; KiCad's track_angle count is 2 before and after, and the commit wrote it. The items are compared by
    identity now, and the two on EN's own lines refuse, named by them (round 8: by the lines they lie on, no build).

    On dev-next 4a4f429's buck SW has no corner KiCad flags; the batch's track_angle items are FB's 90 degree corner at
    R_FB_TOP.2 (two items, g76/g77) and two on 5V (measured). The same swap: FB re-routed with that corner cut at 45
    degrees (its two items gone), and EN with one 90 degree corner on B.Cu at the first waypoint (two new items, on its
    lines); 4 before and after."""
    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    _ok(["rip", str(board), "FB"])
    _ok(["route", str(board), "FB:R_FB_TOP.2->U1.4"])
    _ok(["route", str(board), "FB:R_FB_BOT.1->R_FB_TOP.2", "--layers", "F.Cu", "--waypoints", "18.79,7.0999;18.59,7.2999"])
    _ok(["rip", str(board), "EN"])
    en = _ok(["route", str(board), "EN", "--waypoints", "16.874,5.864@B.Cu;16.874,8.658@B.Cu"])
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board)])
    assert code == 1 and core.read_text() == before, com
    import json

    prof = json.loads((session_dir(board) / "preview" / "verdict.json").read_text())
    assert prof["drc"]["warning:track_angle"] == 4 == buck_built[1]["drc"]["warnings"]["track_angle"], "the count alone says nothing changed"
    first = com["first_line"]
    span = f"layout.core.py:{first + 4}, layout.core.py:{first + 5}"
    facts = com["facts"][1:]
    assert len(facts) == 2 and all(f.startswith(f"KiCad DRC: {span}: track_angle: Track angle (rule 'pcbc_geometry_angles' min angle 135.000") for f in facts), facts
    # named by EN's own lines, with no build (round 8: one-out built the candidate without each call)
    assert all(f"it is on these of the commit's lines (the fact names them): the locks of call {en['call']}, " in f for f in facts), facts
    assert [r["attributed_by"] for r in com["worse"]] == ["lines", "lines"] and com["attribution"]["builds"] == [], com
    assert not any("warning item(s) of type track_angle" in f for f in facts), "the count is not what refuses"


@pytest.mark.kicad
def test_commit_refuses_a_via_in_a_passives_pad_which_fab_refuses(buck_built, tmp_path):
    """Round-6 checker, A1buck: `via 11.21,22.23 --net GND` (the centre of C_OUT2.2) was written with ok:true; fab
    refuses a via in a passive's pad, and fab never runs while VIN is open. fab's text gates run at the route stage
    (`build.fab_gates`), so the build states it beside the open net and the commit refuses it."""
    board = _built_copy(buck_built[0], tmp_path)
    core = board.parent / "layout.core.py"
    before = core.read_text()
    _ok(["open", str(board)])
    _ok(["via", str(board), "11.25,22.3", "--net", "GND"])  # C_OUT2.2's centre ((11.21, 22.23) on 2446c83's placement)
    _ok(["preview", str(board)])
    code, com = run(["commit", str(board), "--dry"])
    assert code == 1 and core.read_text() == before, com
    cause = f"the commit's one group of lines: the locks of call t1, layout.core.py:{com['first_line']} (t1.1) as the commit writes them"
    # On dev-next 4a4f429's buck the via also takes C_OUT2.2's GND tap (the pad is welded) and the router's GND copper
    # moves: two more KiCad track_angle items, a fact of the same group (measured; the via-in-pad fact alone on 2446c83's)
    assert com["facts"] == [
        f"via-in-pad on passives/mounting pegs, which JLC Standard assembly cannot take: C_OUT2.2 [GND] via at (11.25,22.3) inside the pad (new: the build of layout.core.py as it is has no such fact); {cause}",
        f"KiCad DRC: 6 warning item(s) of type track_angle on this commit's build, 4 on the build of layout.core.py as it is (worse than the build of layout.core.py as it is); {cause}",
    ], com["facts"]


# --- round 4: the grid rules (owner, 2026-10-17) in the session, as the build asks them -----------------------------


def test_a_call_lays_no_segment_the_grid_rules_refuse(tmp_path):
    """dev-next's build fails every segment off 0/45/90 degrees and every pad entered off its axes (`route_grid`); the
    router lays none, but `via --from PAD` laid its stub straight from the pad's centre at whatever angle the spot asked,
    so the session showed copper the build then failed. A call is judged by the build's own judge
    (`route_grid.seg_grid_failure`) and refused with its fact."""
    board = _copy("blinky", tmp_path)
    _ok(["open", str(board), "--from", "core"])
    code, res = run(["via", str(board), "11,14.8", "--net", "GND", "--from", "D1.2", "--dry"])
    assert code == 1 and res["clashes"] == [
        "piece 1: Seg('GND', (10.5, 14.0), (11.0, 14.8)) on F.Cu runs at 12.995 deg off the nearest multiple of 45 (dx 500000 nm, dy 800000 nm); every track segment is 0, 45 or 90 deg"
    ], res
    code, res = run(["via", str(board), "11.3,14.8", "--net", "GND", "--from", "D1.2", "--dry"])
    assert code == 1 and res["clashes"] == [
        "piece 1: Seg('GND', (10.5, 14.0), (11.3, 14.8)) on F.Cu enters pad D1.2 (centre (10.5, 14.0)) with 0.5657 mm of centreline inside it, "
        "not along the pad's x or y axis through its centre; a track enters a pad straight through its centre and jogs outside it"
    ], res
    ok = _ok(["via", str(board), "10.5,15.1", "--net", "GND", "--from", "D1.2", "--dry"])
    assert [p["kind"] for p in ok["pieces"]] == ["seg", "via"], "straight down D1.2's axis: laid"


TILT = "Seg('GND', (10.5, 14.0), (10.9, 14.5), layer='F.Cu', width=0.16, locked=True, id='tilt')\n"
"""blinky: a GND core line from D1.2's centre at 51.3 degrees, 6.34 off the nearest multiple of 45."""


@pytest.mark.kicad
def test_check_states_the_grid_fact_the_build_fails_on(tmp_path):
    """Session == build for the grid rules: `check` (and `kicad`) ask the session board what the build's route verdict asks
    the board KiCad saved (`route_grid.board_grid_failures`), so a lock off 0/45/90 is a fact in the session, named by its
    handle, before a build fails on it in the same words, named by its line."""
    from pcbc.build import build_job

    board = _copy("blinky", tmp_path)
    core = board.parent / "layout.core.py"
    n = len(core.read_text().splitlines()) + 1
    core.write_text(core.read_text() + TILT)
    _ok(["open", str(board), "--from", "core"])
    fact = "Seg('GND', (10.5, 14.0), (10.9, 14.5)) on F.Cu runs at 6.340 deg off the nearest multiple of 45 (dx 400000 nm, dy 500000 nm); every track segment is 0, 45 or 90 deg"
    chk = run(["check", str(board)])[1]
    assert chk["grid"] == [f"c{n}: {fact}"] and f"c{n}: {fact}" in chk["facts"], chk
    kic = run(["kicad", str(board)])[1]
    assert kic["grid"] == [f"c{n}: {fact}"] and not kic["verified"], kic
    out = build_job(board, upto="route")
    assert f"layout.core.py:{n}: {fact}" in out["error"], out["error"]


def test_attribution_needs_no_build_for_a_fact_on_its_lines_and_halves_down_to_each_cause(monkeypatch):
    """trial 3 (router-trial pilot): one-out attribution cost a build per group (28 on c3_usb arm A, about 4.5 minutes each
    with the router on), and the commit was killed at the time box. Now a fact that names the commit's lines (a KiCad item
    on them) and a DRC count those items account for take no build; the rest are found by builds without sets of groups:
    the groups on the fact's nets and every other group, then halves, so a group whose absence alone clears a fact is found
    wherever it is, and a fact no half clears is named by the set left out together."""
    from types import SimpleNamespace

    import pcbc.tool as T

    def ent(h, net):
        return SimpleNamespace(h=h, piece=SimpleNamespace(net=net))

    st = SimpleNamespace(entries=[ent("t1.1", "N"), ent("t2.1", "N"), ent("t3.1", "N"), ent("t4.1", "N"), ent("t4.2", "M")], reserves=[], omits=[])
    ctx = SimpleNamespace(st=st, scene=SimpleNamespace(items=[]))
    groups = [{"label": f"the locks of call t{k}", "calls": [k], "lines": [{"line": 10 + k, "h": f"t{k}.1", "text": ""}] + ([{"line": 20, "h": "t4.2", "text": ""}] if k == 4 else [])} for k in (1, 2, 3, 4)]
    truth = {
        "gate:A on N": lambda S: 1 in S,  # group t2 alone
        "gate:B on N": lambda S: 0 in S or 3 in S,  # t1 or t4, either one
        "gate:C on N": lambda S: 1 in S and 2 in S,  # t2 and t3 together
        "gate:D on M": lambda S: 3 in S or 0 in S,  # on M (t4's net), and t1 as well
    }
    worse = [{"key": k, "kind": "new", "fact": k[5:], "baseline": None} for k in truth]
    worse += [
        {"key": "drc_item:warning:track_angle | x", "kind": "new", "fact": "KiCad DRC: layout.core.py:12: track_angle", "baseline": None, "lines": ["layout.core.py:12"]},
        {"key": "drc:warning:track_angle", "kind": "count", "fact": "KiCad DRC: 3 warning item(s) of type track_angle on this commit's build, 2 on the build of layout.core.py as it is", "baseline": None},
        {"key": "drc_item:warning:track_segment_length | Track [M] on F.Cu, length 0.01 mm @ (1,1)", "kind": "new", "fact": "KiCad DRC: layout.core.py:20: track_segment_length", "baseline": None, "lines": ["layout.core.py:20"]},
        {"key": "bar:M micro", "kind": "count", "fact": "M: 1 micro segment(s) on this commit's build, 0 on the build of layout.core.py as it is (copper_bar)", "baseline": None},
        {"key": "bar:N micro", "kind": "count", "fact": "N: 1 micro segment(s) on this commit's build, 0 on the build of layout.core.py as it is (copper_bar)", "baseline": None},
    ]
    truth["bar:N micro"] = lambda S: 0 in S  # no short item on N's lines: found by builds
    # a count its items on the commit's lines do not account for (2 new, 1 on line 20), whose other new item lies on M's
    # generated copper, and which leaving out more than t4 brings back (buck-B1's track_segment_length: halves from every
    # group named all 23 groups "together"; one-out named the move of C_BOOT): its new items' nets narrow the search
    worse.append({"key": "drc:warning:track_segment_length", "kind": "count", "fact": "KiCad DRC: 2 warning item(s) of type track_segment_length on this commit's build, 0 on the build of layout.core.py as it is", "baseline": None})
    truth["drc:warning:track_segment_length"] = lambda S: S == frozenset({3})
    cand = {"drc_items": [{"id": "warning:track_segment_length | Track [M] on F.Cu, length 0.01 mm @ (1,1)"}, {"id": "warning:track_segment_length | Track [M] on F.Cu, length 0.05 mm @ (2,2)"}]}
    built: list = []

    def without(_ctx, _groups, sets):
        built.extend(sets)
        return {S: {"left": {k for k, f in truth.items() if not f(S)}, "s": 0.0} for S in sets}

    monkeypatch.setattr(T, "_without", without)
    monkeypatch.setattr(T, "judge", lambda base, prof: {"worse": [{"key": k} for k in sorted(prof["left"])]})
    att = T.attribute(ctx, groups, {}, worse, cand)
    c = {k: sorted(v) for k, v in att["causes"].items()}
    assert c["drc_item:warning:track_angle | x"] == [[1]] and att["how"]["drc_item:warning:track_angle | x"] == "lines"
    assert c["drc:warning:track_angle"] == [[1]] and att["how"]["drc:warning:track_angle"] == "items"
    assert c["gate:A on N"] == [[1]]
    assert c["gate:B on N"] == [[0], [3]]
    assert c["gate:C on N"] == [[0, 1, 2, 3]] and att["how"]["gate:C on N"] == "together"
    assert c["gate:D on M"] == [[0], [3]], "the groups on M (t4), and every other group: t1"
    assert c["bar:M micro"] == [[3]] and att["how"]["bar:M micro"] == "items", "M's short segment on t4's line 20"
    assert c["bar:N micro"] == [[0]] and att["how"]["bar:N micro"] == "builds"
    assert c["drc:warning:track_segment_length"] == [[3]] and att["how"]["drc:warning:track_segment_length"] == "builds"
    assert len(set(built)) == len(built), built


def test_move_changes_the_named_part_and_its_attached_parts_only(tmp_path):
    """trial 3 (router-trial pilot): `move` placed the board again and kept whatever came out, so one move moved 9 to 13
    other parts (buck-A `C_OUT1 --by 0,0` moved 13), and `--at` on J_IN/J_OUT dropped their edge= (the routing box grew
    3.18 mm each side). A move now changes the named part and the parts a Place(to=) hangs on it; any other part the
    placement would move is a fact, from and to with its line, and nothing is written unless --accept names it; an edge=
    is replaced only with --drop-edge, and every keyword the new line drops is listed."""
    board = _copy("buck", tmp_path)
    _ok(["open", str(board), "--from", "core", "--router", "off"])
    ov = session_dir(board) / "overlay" / "layout.core.py"
    poses = {p.ref: (tuple(p.at), p.rot) for p in _session(board).poses}
    code, res = run(["move", str(board), "C_OUT1", "--by", "0,0"])
    assert code == 1 and res["facts"][0].startswith("nothing was moved: placed again with layout.core.py:11 as Place('C_OUT1', at=(14.2, 20.65), rot=0, layer='F.Cu'), the placement moves 13 part(s) the call does not name"), res
    assert 'J_IN would move from (6.05,8.3) rot 180 to (7.6,13.85) rot 180: layout.core.py:6: Place("J_IN", edge="left", reason="input connector")' in res["facts"], res["facts"]
    assert not ov.exists() and {p.ref: (tuple(p.at), p.rot) for p in _session(board).poses} == poses, "a refused move changes nothing"
    # L1 by nothing: C_OUT1 and C_OUT2 hang on L1.2 and may follow it; eleven others may not
    code, res = run(["move", str(board), "L1", "--by", "0,0"])
    assert code == 1 and not any(f.startswith(("C_OUT1 ", "C_OUT2 ")) for f in res["facts"]) and len(res["facts"]) == 11, res["facts"]
    code, res = run(["move", str(board), "J_IN", "--at", "6.05,9.3"])
    assert code == 1 and res["facts"] == ['layout.core.py:6: Place("J_IN", edge="left", reason="input connector") declares edge="left": the part stands on that board edge, face out '
                                          "(a derived outline docks its edge groups by it), and the line `move` writes (at=) does not carry it; the call replaces it only with --drop-edge"], res
    code, res = run(["move", str(board), "R_FB_BOT", "--by", "0,0", "--accept", "J_IN"])
    assert code == 1 and [f.split(" would ", 1)[0] for f in res["facts"][1:]] == ["FID3", "J_OUT"], res["facts"]
    mv = _ok(["move", str(board), "R_FB_BOT", "--by", "0,0", "--accept", "J_*,FID*"])
    assert mv["place"] == "Place('R_FB_BOT', at=(20.45, 6.45), rot=0, layer='F.Cu')" and mv["replaced"] == ["to=\"U1.FB\""], mv
    assert sorted((m["ref"], m["why"]) for m in mv["moved"]) == [("FID3", "accepted (--accept FID*)"), ("J_IN", "accepted (--accept J_*)"), ("J_OUT", "accepted (--accept J_*)")], mv["moved"]
    text = ov.read_text()
    assert 'Place("J_IN", edge="left", reason="input connector")' in text and 'Place("J_OUT", edge="right", reason="output connector")' in text, "the parts it moved keep their lines"
    mv = _ok(["move", str(board), "J_IN", "--by", "0,0", "--drop-edge", "--accept", "*"])
    assert mv["place"] == "Place('J_IN', at=(6.05, 7.75), rot=180, layer='F.Cu', reason='input connector')" and mv["replaced"] == ['edge="left"'], mv
    # L1 a step north: C_OUT1 and C_OUT2 (to='L1.2') follow it and are said to; U1's locked= stays as written
    code, res = run(["move", str(board), "L1", "--by", "0,1"])
    assert code == 1 and not any(f.startswith(("C_OUT1 ", "C_OUT2 ")) for f in res["facts"]), res["facts"]
    mv = _ok(["move", str(board), "L1", "--by", "0,1", "--accept", "C_IN*,C_BOOT,FID*,J_*,R_*"])
    assert {m["ref"]: m["why"] for m in mv["moved"] if m["ref"].startswith(("C_OUT", "L1"))} == {
        "C_OUT1": "attached: its Place(to='L1.2') hangs it on L1", "C_OUT2": "attached: its Place(to='L1.2') hangs it on L1", "L1": "named"}, mv["moved"]
    mv = _ok(["move", str(board), "U1", "--by", "0,0", "--accept", "*"])
    assert mv["place"].endswith(", rot=0, layer='F.Cu', reason='buck IC in the middle', locked=True)") and mv["replaced"] == ['position="absolute"', "left=15", "top=8"], mv


def test_an_attribution_build_measures_no_blockers(tmp_path, monkeypatch):
    """The commit's attribution, baseline and moves-only builds read only the build's verdict, and what is in the way of an
    open link (`route_native.lift_blockers`, 216 s of a 970 s profiled c3_usb variant build in round 8) is the open link's
    move text, which the verdict never ranks: those builds leave it out (`lift=False`); the route stage of every other
    build measures it."""
    import pcbc.route_native as RN
    import pcbc.tool as T
    from pcbc.language import load_board
    from pcbc.place_native import place

    seen: list = []
    monkeypatch.setattr(RN, "lift_blockers", lambda design, out: seen.append(out))
    board = _copy("blinky", tmp_path)
    design = load_board(board)
    pl = place(design, name="blinky", base=board.parent / "layout" / "blinky" / "routed")
    RN.route_stage(design, pl.job, pl, name="blinky")
    RN.route_stage(design, pl.job, pl, name="blinky", lift=False)
    assert len(seen) == 1, "measured by default, left out with lift=False"
    asked: list = []
    monkeypatch.setattr(T, "build_of", lambda ctx, d=None, lift=True: asked.append(lift) or {"error": "stop"})
    T._built_profile(SimpleNamespace(board=board), "x")
    assert asked == [False]

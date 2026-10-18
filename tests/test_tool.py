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

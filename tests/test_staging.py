"""Atomic stage outputs, the review's gen tab, and a killed build's log (2026-10-17).

The waist board's build 29 removed `placed/` (pcb41's `layout.gen.py`) when it started, was killed by its runner
hours later, and left nothing. A stage now writes under a staging root and replaces its directory only when it
returns (`staging.Stage`); the directory it replaces is kept under `.prev/`; a killed or crashing stage changes
nothing canonical. The review's gen tab shows the gen file of the board it reviews, checked against the build's
own record of it."""

from __future__ import annotations

import json
import re
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

import pytest

from pcbc import staging
from pcbc.build import EMITTED, INPUTS, _sha, build_job, pcb_job, stale_reason
from conftest import copy_board_file, put_core

ROOT = Path(__file__).resolve().parent.parent
BLINKY = ROOT / "examples" / "blinky" / "blinky.py"


def _snapshot(d: Path) -> dict[str, bytes]:
    return {p.relative_to(d).as_posix(): p.read_bytes() for p in sorted(d.rglob("*")) if p.is_file()} if d.exists() else {}


# ------------------------------------------------------------------------------------------- Stage, unit


def test_a_stage_that_returns_replaces_its_directory_and_keeps_the_old_one_under_prev(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    (layout / "routed").mkdir(parents=True)
    (layout / "routed" / "layout.gen.py").write_text("old\n")
    (layout / INPUTS).write_text('{"gen": "old"}\n')
    result: dict = {"steps": [{}]}
    with staging.Stage(layout / "routed", record=layout / INPUTS) as st:
        st.keep(result)
        assert st.dir.parent.parent == layout and st.dir.name == "routed" and st.dir.parent.name.startswith(".stage-")
        (st.dir / "layout.gen.py").write_text("new\n")
        (st.dir / "report.json").write_text(json.dumps({"pcb": str(st.dir / "layout.kicad_pcb"), "rel": f"{st.root.name}/routed/x"}))
        result["gen"] = str(st.dir / "layout.gen.py")
        result["steps"][0]["pcb"] = (str(st.dir / "layout.kicad_pcb"),)
        # Nothing canonical has moved while the stage runs.
        assert (layout / "routed" / "layout.gen.py").read_text() == "old\n" and (layout / INPUTS).exists()
        root = st.root
    assert (layout / "routed" / "layout.gen.py").read_text() == "new\n"
    assert (layout / ".prev" / "routed" / "layout.gen.py").read_text() == "old\n"
    assert (layout / ".prev" / "routed" / INPUTS).read_text() == '{"gen": "old"}\n' and not (layout / INPUTS).exists()
    assert not root.exists()
    # Every staged path is written as its canonical one: in the result and in the files the stage wrote.
    assert result["gen"] == str(layout / "routed" / "layout.gen.py")
    assert result["steps"][0]["pcb"] == (str(layout / "routed" / "layout.kicad_pcb"),)
    rep = json.loads((layout / "routed" / "report.json").read_text())
    assert rep == {"pcb": str(layout / "routed" / "layout.kicad_pcb"), "rel": "routed/x"}


def test_a_stage_that_raises_changes_nothing_canonical(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    (layout / "placed").mkdir(parents=True)
    (layout / "placed" / "layout.gen.py").write_text("good\n")
    before = _snapshot(layout)
    with pytest.raises(KeyboardInterrupt):
        with staging.Stage(layout / "placed") as st:
            (st.dir / "layout.gen.py").write_text("half\n")
            raise KeyboardInterrupt
    assert _snapshot(layout) == before and not st.root.exists()
    assert not (layout / ".prev").exists()


def test_a_stage_that_wrote_nothing_leaves_no_directory_and_the_old_one_under_prev(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    (layout / "fab").mkdir(parents=True)
    (layout / "fab" / "bom.csv").write_text("x\n")
    with staging.Stage(layout / "fab"):
        pass
    assert not (layout / "fab").exists() and (layout / ".prev" / "fab" / "bom.csv").read_text() == "x\n"
    # Nothing to retire the next time: the fallback is kept as it is.
    with staging.Stage(layout / "fab"):
        pass
    assert (layout / ".prev" / "fab" / "bom.csv").read_text() == "x\n"


def test_a_killed_builds_staging_root_is_swept_and_a_live_ones_is_not(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    layout.mkdir(parents=True)
    dead = subprocess.Popen([sys.executable, "-c", "pass"])
    dead.wait()
    live = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
    try:
        (layout / f".stage-{dead.pid}-00000000" / "routed").mkdir(parents=True)
        (layout / f".stage-{live.pid}-00000000" / "routed").mkdir(parents=True)
        gone = staging.sweep(layout)
        assert [g.name for g in gone] == [f".stage-{dead.pid}-00000000"]
        assert (layout / f".stage-{live.pid}-00000000").exists()
    finally:
        live.kill()
        live.wait()


# ------------------------------------------------------------------------------------------- builds


def _stall_script(board: Path, out: Path) -> str:
    """`pcbc build --force` through the real CLI entry (`cli.main`, its `beat`, stderr to a file), with the router
    standing still in its search the way a ten-hour waist route does: the route stage has started and is staged."""
    return (
        "import sys, time\n"
        "from pcbc import progress\n"
        "progress.EVERY_S = 0.3\n"
        "import pcbc.layout_job as lj\n"
        "def stall(*a, **k):\n"
        "    progress.note('route: router', 'net LED (1 of 2), link 1: R1.2 -> D1.1')\n"
        f"    open({str(out)!r}, 'w').write(str(next(p for p in __import__('pathlib').Path({str(board.parent)!r}).rglob('.stage-*'))))\n"
        "    time.sleep(600)\n"
        "lj.route_in_passes = stall\n"
        "from pcbc.cli import main\n"
        f"sys.exit(main(['build', {str(board)!r}, '--force']))\n"
    )


def _wait_for(pred, timeout: float = 600.0) -> None:
    t0 = time.monotonic()
    while not pred():
        assert time.monotonic() - t0 < timeout, "timed out"
        time.sleep(0.1)


@pytest.mark.kicad
def test_a_killed_build_leaves_the_last_good_route_and_placement_and_a_log_of_how_far_it_got(tmp_path: Path):
    """The waist board's build 29, end to end: a good route (stamped) and a `pcbc pcb` placement on disk, then a
    forced `pcbc build` killed (SIGKILL) inside the router. Every byte of `routed/`, its stamp and `placed/` is as
    it was, the build is still called done from the route, and the log (stderr redirected to a file) holds the
    progress lines up to the router's net and link. The next stage sweeps the dead build's staging root."""
    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    layout = tmp_path / "layout" / "blinky"
    assert build_job(board, upto="route", force=True).get("error") is None
    assert pcb_job(board).get("error") is None
    before = {"routed": _snapshot(layout / "routed"), "placed": _snapshot(layout / "placed"), "stamp": (layout / INPUTS).read_bytes()}
    assert before["routed"]["layout.gen.py"] and before["placed"]["layout.gen.py"] and before["placed"][INPUTS]
    was = stale_reason(layout, board)
    log, where = tmp_path / "build.log", tmp_path / "staged.txt"
    env = {**os.environ, "PYTHONPATH": str(ROOT / "src") + os.pathsep + str(ROOT / "tests"), "PYTHONUNBUFFERED": ""}
    with open(log, "w") as fh:
        p = subprocess.Popen([sys.executable, "-c", _stall_script(board, where)], stdout=fh, stderr=subprocess.STDOUT, env=env, cwd=tmp_path)
        try:
            _wait_for(where.exists)
            # Within seconds of the router standing still, its stage line and a heartbeat after it are in the file:
            # each line is written as it is made, not when a buffer fills (8 KiB of heartbeats is half a minute here).
            _wait_for(lambda: "| route: router: net LED (1 of 2), link 1: R1.2 -> D1.1\npcbc alive " in log.read_text(), timeout=10.0)
        finally:
            p.send_signal(signal.SIGKILL)
            p.wait(timeout=60)
    assert p.returncode == -signal.SIGKILL
    text = log.read_text()
    lines = text.splitlines()
    assert lines[0].startswith("pcbc start "), lines[:3]
    stages = [ln.split("| ", 1)[1] for ln in lines if ln.startswith("pcbc stage ")]
    assert stages[:2] == ["load", "check"] and "place" in stages and "route" in stages, stages
    assert any(ln.startswith("pcbc stage ") and ln.endswith("| route: router: net LED (1 of 2), link 1: R1.2 -> D1.1") for ln in lines), lines[-3:]
    assert lines[-1].startswith("pcbc alive ") and lines[-1].endswith("| route: router: net LED (1 of 2), link 1: R1.2 -> D1.1"), lines[-3:]
    assert "pcbc end" not in text, "a killed build never reached its end line"
    # The last good outputs, byte for byte, and still called done.
    assert _snapshot(layout / "routed") == before["routed"]
    assert _snapshot(layout / "placed") == before["placed"]
    assert (layout / INPUTS).read_bytes() == before["stamp"]
    assert stale_reason(layout, board) == was
    staged = Path(where.read_text())
    assert staged.exists() and staged.parent == layout
    assert staging.sweep(layout) == [staged] and not staged.exists()


@pytest.mark.kicad
def test_a_refused_route_moves_the_last_board_and_its_stamp_to_prev(tmp_path: Path):
    """A route that returns refused is this build's result (nothing of the last build where `_done` would call it
    done), and the last one is kept: `.prev/routed/` with its stamp, `.prev/fab/` with the package made from it."""
    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    layout = tmp_path / "layout" / "blinky"
    assert build_job(board, upto="fab", force=True).get("ok")
    # The route's stamp records the directory its tools were handed by its canonical name, so a file that appears
    # in routed/ afterwards is stale, as it was before the route was staged.
    dirs = json.loads((layout / INPUTS).read_text())["traced"]["dirs"]
    assert "layout/blinky/routed" in dirs and not [k for k in dirs if ".stage-" in k], sorted(dirs)
    (layout / "routed" / "stray.txt").write_text("x\n")
    assert stale_reason(layout, board)[1].startswith("layout/blinky/routed/stray.txt is beside a file a route-stage tool was handed")
    (layout / "routed" / "stray.txt").unlink()
    assert stale_reason(layout, board) == ("fab", None)
    good = {"routed": _snapshot(layout / "routed"), "fab": _snapshot(layout / "fab"), "stamp": (layout / INPUTS).read_bytes()}
    # No staging path survives into any file or stamp the build wrote.
    assert not [k for d in ("routed", "fab") for k, v in good[d].items() if b".stage-" in v] and b".stage-" not in good["stamp"]
    assert not [p for p in layout.iterdir() if p.name.startswith(".stage-")]
    # fab's report.json names its paths relative to the layout directory, as an unstaged fab did (third review D3:
    # two builds from two absolute paths write the same report).
    report = good["fab"]["report.json"].decode()
    assert str(tmp_path) not in report and str(tmp_path.resolve()) not in report and '"pcb": "fab/layout.kicad_pcb"' in report
    assert json.loads(good["routed"][EMITTED]) == {"gen": _sha(layout / "routed" / "layout.gen.py"), "routed": _sha(layout / "routed" / "layout.kicad_pcb")}
    put_core(tmp_path / "layout.core.py", 'Place("R1", at=(10, 10))\n')
    refused = build_job(board, upto="fab", force=True)
    assert refused["error"]
    assert not (layout / "routed").exists() and not (layout / "fab").exists() and not (layout / INPUTS).exists()
    assert _snapshot(layout / ".prev" / "routed") == {**good["routed"], INPUTS: good["stamp"]}
    assert _snapshot(layout / ".prev" / "fab") == good["fab"]


def test_a_staged_route_writes_its_model_paths_relative_to_the_routed_directory(tmp_path: Path):
    """The staging root is one level deeper than `routed/`; the route writes the footprints' 3D model paths
    relative to where the board will sit (`layout_job(base=)`), so the swapped-in board's paths resolve."""
    import shutil

    from pcbc.language import load_board
    from pcbc.layout_job import layout_job

    shutil.copytree(ROOT / "tests" / "fixtures" / "declared" / "buck", tmp_path / "buck", ignore=shutil.ignore_patterns("layout"))
    board = tmp_path / "buck" / "buck.py"
    layout = tmp_path / "buck" / "layout" / "buck"
    out = layout / ".stage-1-00000000" / "routed" / "layout.kicad_pcb"
    layout_job(load_board(board), out=out, board=board, name="buck", base=layout / "routed")
    rel = sorted(set(re.findall(r'\(model "(\.\./[^"]+)"', out.read_text())))
    assert rel, "the fixture's own parts carry relative model paths"
    for m in rel:
        target = Path(os.path.normpath(layout / "routed" / m))
        assert target.parent.is_dir() and str(target).startswith(str(tmp_path / "buck") + os.sep), m


@pytest.mark.kicad
def test_a_route_that_returns_refused_retires_the_place_only_board_and_the_package_made_from_the_older_route(tmp_path: Path, monkeypatch):
    """The route stage's own refusal (not one at load): when its result is swapped in, the `pcbc pcb` board and the fab
    package made from the route it replaces move to `.prev/` with it, so neither stands beside a board they are not."""
    import pcbc.layout_job as lj

    board = tmp_path / "blinky.py"
    copy_board_file(board, BLINKY)
    layout = tmp_path / "layout" / "blinky"
    assert build_job(board, upto="fab", force=True).get("ok")
    assert pcb_job(board).get("error") is None
    fab, placed = _snapshot(layout / "fab"), _snapshot(layout / "placed")
    assert fab and placed
    monkeypatch.setattr(lj, "layout_job", lambda design, *, out, **k: {"pcb": str(out), "error": "refused by the test"})
    refused = build_job(board, upto="fab", force=True)
    assert "refused by the test" in str(refused["error"])
    assert not (layout / "routed").exists() and not (layout / "fab").exists() and not (layout / "placed").exists()
    assert _snapshot(layout / ".prev" / "fab") == fab and _snapshot(layout / ".prev" / "placed") == placed

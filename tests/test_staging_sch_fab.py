"""Atomic outputs, the third round (refute2:infra 2026-10-18).

Four things the second round left: a full build killed or crashing in fab left no `fab/` (the route's commit had
already moved it to `.prev/`); the sch stage was not staged (it deleted its stamp first and rewrote the sheet and
gen in place); the review's `schematic.gen.py` tab was never checked against `schematic.inputs.json`; and for an
unfinished route whose board was hand-edited the review page said both that it is and is not the emitted board."""

from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

import pytest

from pcbc import staging
from pcbc.build import EMITTED, INPUTS, SCH_INPUTS, SCH_OWNS, _retire_fab_after_route, _sha, build_job, stale_reason
from conftest import copy_board_file

ROOT = Path(__file__).resolve().parent.parent
BLINKY = ROOT / "examples" / "blinky" / "blinky.py"


def _snapshot(d: Path, *, top: bool = False) -> dict[str, bytes]:
    """Every file under `d` by its relative path; `top`: only the files directly in `d`."""
    if not d.exists():
        return {}
    files = d.iterdir() if top else d.rglob("*")
    return {p.relative_to(d).as_posix(): p.read_bytes() for p in sorted(files) if p.is_file()}


# ------------------------------------------------------------------------------------------- FileStage, unit


def _sheet_files(layout: Path, tag: str) -> None:
    layout.mkdir(parents=True, exist_ok=True)
    (layout / "schematic.kicad_sch").write_text(f"sheet {tag}\n")
    (layout / "schematic.gen.py").write_text(f"gen {tag}\n")
    (layout / SCH_INPUTS).write_text(json.dumps({"tag": tag}) + "\n")


def test_a_file_stage_that_returns_swaps_its_files_in_and_keeps_the_old_ones_and_their_stamp_under_prev(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    _sheet_files(layout, "old")
    (layout / "schematic.kicad_pro").write_text("stray\n")
    (layout / "layout.kicad_pro").write_text("not the sch stage's\n")
    result: dict = {}
    with staging.FileStage(layout, name="sch", owns=SCH_OWNS, record=SCH_INPUTS) as st:
        st.keep(result)
        assert st.dir == st.root and st.root.parent == layout and st.root.name.startswith(".stage-")
        (st.dir / "schematic.kicad_sch").write_text("sheet new\n")
        (st.dir / "schematic.gen.py").write_text(f"gen new {st.dir / 'schematic.gen.py'}\n")
        (st.dir / SCH_INPUTS).write_text('{"tag": "new"}\n')
        result["sch"] = str(st.dir / "schematic.kicad_sch")
        # The directory a tool was handed is the staging root itself: written as the canonical directory.
        result["dirs"] = {f"layout/b/{st.root.name}": 1}
        # Nothing canonical has moved while the stage runs.
        assert _snapshot(layout, top=True)["schematic.gen.py"] == b"gen old\n" and (layout / SCH_INPUTS).exists()
        root = st.root
    assert (layout / "schematic.kicad_sch").read_text() == "sheet new\n"
    assert (layout / "schematic.gen.py").read_text() == f"gen new {layout / 'schematic.gen.py'}\n"
    assert (layout / SCH_INPUTS).read_text() == '{"tag": "new"}\n'
    assert result == {"sch": str(layout / "schematic.kicad_sch"), "dirs": {"layout/b": 1}}
    prev = layout / ".prev" / "sch"
    assert _snapshot(prev) == {"schematic.kicad_sch": b"sheet old\n", "schematic.gen.py": b"gen old\n", SCH_INPUTS: b'{"tag": "old"}\n', "schematic.kicad_pro": b"stray\n"}
    # A stray beside the sheet goes with the outputs it stood beside; a file the stage does not own stays.
    assert not (layout / "schematic.kicad_pro").exists() and (layout / "layout.kicad_pro").read_text() == "not the sch stage's\n"
    assert not root.exists()


def test_a_file_stage_that_raises_or_is_killed_changes_nothing_canonical(tmp_path: Path):
    layout = tmp_path / "layout" / "b"
    _sheet_files(layout, "good")
    before = _snapshot(layout)
    with pytest.raises(KeyboardInterrupt):
        with staging.FileStage(layout, name="sch", owns=SCH_OWNS, record=SCH_INPUTS) as st:
            (st.dir / "schematic.gen.py").write_text("first draft\n")
            raise KeyboardInterrupt
    assert _snapshot(layout) == before and not st.root.exists() and not (layout / ".prev").exists()
    # A killed one: its root is left, and the next stage in that layout sweeps it without touching the files.
    dead = subprocess.Popen([sys.executable, "-c", "pass"])
    dead.wait()
    (layout / f".stage-{dead.pid}-00000000").mkdir()
    (layout / f".stage-{dead.pid}-00000000" / "schematic.gen.py").write_text("first draft\n")
    with pytest.raises(RuntimeError):
        with staging.FileStage(layout, name="sch", owns=SCH_OWNS, record=SCH_INPUTS):
            raise RuntimeError("crash")
    assert _snapshot(layout) == before


def test_a_file_stage_moves_the_old_stamp_out_first_and_the_new_one_in_last(tmp_path: Path, monkeypatch):
    """At every rename of the commit the canonical stamp is either the old one beside the old files, or absent: a kill
    between two renames leaves the files unstamped (stale), never stamped for files it does not name."""
    layout = tmp_path / "layout" / "b"
    _sheet_files(layout, "old")
    seen: list[tuple[str, str | None]] = []
    real = os.replace

    def spy(src, dst):
        stamp = layout / SCH_INPUTS
        seen.append((Path(dst).name if Path(dst).parent == layout else f"prev:{Path(dst).name}", stamp.read_text() if stamp.exists() else None))
        return real(src, dst)

    monkeypatch.setattr(staging.os, "replace", spy)
    with staging.FileStage(layout, name="sch", owns=SCH_OWNS, record=SCH_INPUTS) as st:
        for n in ("schematic.kicad_sch", "schematic.gen.py"):
            (st.dir / n).write_text("new\n")
        (st.dir / SCH_INPUTS).write_text('{"tag": "new"}\n')
    moved_in = [(dst, stamp) for dst, stamp in seen if not dst.startswith("prev:")]
    assert [d for d, _ in moved_in] == ["schematic.gen.py", "schematic.kicad_sch", SCH_INPUTS], seen
    # Before each output is renamed in, no stamp is canonical (the old one went to .prev/ first).
    assert all(stamp is None for dst, stamp in moved_in), seen
    assert seen[0] == (f"prev:{SCH_INPUTS}", '{"tag": "old"}\n'), seen


# ------------------------------------------------------------------------------------------- the fab package after a route


def _fab_case(layout: Path, *, fab_routed: str | None) -> None:
    (layout / "routed").mkdir(parents=True)
    (layout / "routed" / "layout.kicad_pcb").write_text("(kicad_pcb new)\n")
    (layout / "fab").mkdir()
    (layout / "fab" / "bom.csv").write_text("x\n")
    if fab_routed is not None:
        (layout / "fab" / INPUTS).write_text(json.dumps({"routed": fab_routed}))


def test_a_finished_route_leaves_the_package_to_the_fab_stage_that_follows_or_to_a_board_it_still_fits(tmp_path: Path):
    new = None
    cases = {
        # (finished, fab follows, the package's routed sha is the new board's) -> kept
        "follows": (True, True, False, True),
        "fits": (True, False, True, True),
        "other board": (True, False, False, False),
        "unfinished": (False, True, True, False),
        "unfinished, fits": (False, False, True, False),
    }
    for name, (finished, follows, fits, kept) in cases.items():
        layout = tmp_path / name.replace(" ", "_").replace(",", "")
        _fab_case(layout, fab_routed=None)
        new = _sha(layout / "routed" / "layout.kicad_pcb")
        (layout / "fab" / INPUTS).write_text(json.dumps({"routed": new if fits else "0" * 64}))
        _retire_fab_after_route(layout, finished=finished, fab_follows=follows)
        assert (layout / "fab" / "bom.csv").exists() is kept, name
        assert (layout / ".prev" / "fab" / "bom.csv").exists() is (not kept), name
    # A package with no stamp fits nothing.
    layout = tmp_path / "unstamped"
    _fab_case(layout, fab_routed=None)
    _retire_fab_after_route(layout, finished=True, fab_follows=False)
    assert not (layout / "fab").exists()


# ------------------------------------------------------------------------------------------- builds


@pytest.fixture(scope="module")
def built(tmp_path_factory) -> Path:
    """blinky built to fab once (`build_job --force`); each test copies the whole board directory."""
    d = tmp_path_factory.mktemp("blinky-built")
    board = d / "blinky.py"
    copy_board_file(board, BLINKY)
    assert build_job(board, upto="fab", force=True).get("ok")
    return d


def _copy(built: Path, dst: Path) -> tuple[Path, Path]:
    shutil.copytree(built, dst)
    board = dst / "blinky.py"
    layout = dst / "layout" / "blinky"
    assert stale_reason(layout, board) == ("fab", None)
    return board, layout


def _stall_in(target: str, board: Path, marker: Path, *, upto: str = "fab") -> str:
    """A forced `pcbc build` through the CLI entry, standing still in `target` (a `pcbc.build` name) after writing the
    staging root's path to `marker`: the stage has started and is staged."""
    return (
        "import sys, time, pathlib\n"
        "import pcbc.build as b\n"
        f"real = getattr(b, {target!r})\n"
        "def stall(*a, **k):\n"
        f"    roots = sorted(pathlib.Path({str(board.parent)!r}).rglob('.stage-*'))\n"
        f"    open({str(marker)!r}, 'w').write('\\n'.join(str(r) for r in roots))\n"
        "    time.sleep(600)\n"
        f"setattr(b, {target!r}, stall)\n"
        "from pcbc.cli import main\n"
        f"sys.exit(main(['build', {str(board)!r}, '--force', '--upto', {upto!r}]))\n"
    )


def _kill_inside(script: str, marker: Path, cwd: Path) -> int:
    env = {**os.environ, "PYTHONPATH": str(ROOT / "src") + os.pathsep + str(ROOT / "tests")}
    p = subprocess.Popen([sys.executable, "-c", script], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env, cwd=cwd, start_new_session=True)
    try:
        t0 = time.monotonic()
        while not marker.exists():
            assert p.poll() is None, f"the build ended before the stall (rc {p.returncode})"
            assert time.monotonic() - t0 < 600, "timed out"
            time.sleep(0.1)
        time.sleep(0.3)
    finally:
        os.killpg(p.pid, signal.SIGKILL)
        p.wait(timeout=60)
    return p.returncode


@pytest.mark.kicad
def test_a_full_build_killed_in_fab_leaves_the_last_package_and_its_stamp_as_they_were(built: Path, tmp_path: Path):
    """refute2:infra's first major: SIGKILL inside the fab stage of a forced full build. The route before it finished
    with the same board, so the package and its stamp are exactly as they were and the build is still done from fab."""
    board, layout = _copy(built, tmp_path / "b")
    before = {"fab": _snapshot(layout / "fab"), "routed": _snapshot(layout / "routed"), "stamp": (layout / INPUTS).read_bytes()}
    marker = tmp_path / "staged.txt"
    rc = _kill_inside(_stall_in("fab_job", board, marker), marker, tmp_path)
    assert rc == -signal.SIGKILL
    staged = [Path(s) for s in marker.read_text().splitlines()]
    assert len(staged) == 1 and staged[0].parent == layout and [c.name for c in staged[0].iterdir()] == ["fab"], staged
    assert _snapshot(layout / "fab") == before["fab"]
    assert _snapshot(layout / "routed") == before["routed"] and (layout / INPUTS).read_bytes() == before["stamp"]
    assert stale_reason(layout, board) == ("fab", None)


@pytest.mark.kicad
def test_a_full_build_crashing_in_fab_leaves_the_last_package(built: Path, tmp_path: Path, monkeypatch):
    import pcbc.build as b

    board, layout = _copy(built, tmp_path / "b")
    before = _snapshot(layout / "fab")

    def crash(*a, **k):
        raise RuntimeError("fab crashed (the test)")

    monkeypatch.setattr(b, "fab_job", crash)
    with pytest.raises(RuntimeError, match="the test"):
        build_job(board, upto="fab", force=True)
    assert _snapshot(layout / "fab") == before
    assert stale_reason(layout, board) == ("fab", None)
    # A route run alone, finishing with the board the package was made from, keeps it: it is still that board's.
    monkeypatch.undo()
    assert build_job(board, upto="route", force=True).get("ok")
    assert _snapshot(layout / "fab") == before and stale_reason(layout, board) == ("fab", None)


@pytest.mark.kicad
def test_the_sch_stage_killed_part_way_leaves_the_last_sheet_gen_and_stamp(built: Path, tmp_path: Path):
    """refute2:infra's second major: a SIGKILL inside the sch stage, after the first draft of gen and the sheet are
    written and while KiCad judges them. The canonical sheet, gen and stamp are byte for byte the last good ones and the
    build is still done from fab; the dead build's staging root holds the draft and is swept by the next stage."""
    board, layout = _copy(built, tmp_path / "b")
    before = _snapshot(layout, top=True)
    assert set(before) >= {"schematic.kicad_sch", "schematic.gen.py", SCH_INPUTS}
    marker = tmp_path / "staged.txt"
    rc = _kill_inside(_stall_in("check_erc", board, marker), marker, tmp_path)
    assert rc == -signal.SIGKILL
    staged = Path(marker.read_text().splitlines()[0])
    assert staged.parent == layout and (staged / "schematic.gen.py").is_file() and (staged / "schematic.kicad_sch").is_file()
    assert _snapshot(layout, top=True) == before
    assert stale_reason(layout, board) == ("fab", None)
    assert staging.sweep(layout) == [staged]


@pytest.mark.kicad
def test_a_staged_sheet_is_recorded_as_lying_beside_the_files_of_its_canonical_directory(built: Path, tmp_path: Path):
    """The sheet is judged in a staging root with nothing beside it; its stamp, written for `layout/<name>/`, records the
    files that lie beside it there (an older pcbc's top-level `layout.kicad_pro`), so the build converges, and one that
    changes afterwards is still stale. The stamp and the sheet are the bytes an unstaged stage wrote: no staging path."""
    board, layout = _copy(built, tmp_path / "b")
    (layout / "layout.kicad_pro").write_text("{}\n")
    assert build_job(board, upto="sch", force=True).get("error") is None
    stamp = json.loads((layout / SCH_INPUTS).read_text())
    assert stamp["traced"]["dirs"]["layout/blinky"]["inputs"] == {"layout.kicad_pro": _sha(layout / "layout.kicad_pro")}
    assert not [k for k in stamp["traced"]["dirs"] if ".stage-" in k]
    for name in ("schematic.kicad_sch", "schematic.gen.py", SCH_INPUTS):
        assert b".stage-" not in (layout / name).read_bytes(), name
    assert stale_reason(layout, board)[1] is None
    again = build_job(board, upto="sch")
    assert again.get("ok") and again["plan"] == [], again
    (layout / "layout.kicad_pro").write_text('{"x": 1}\n')
    assert stale_reason(layout, board)[1] == "layout/blinky/layout.kicad_pro changed since the sch stage handed its directory to a tool"


@pytest.mark.kicad
def test_review_reviews_an_unfinished_routes_board_only_as_emitted_and_checks_the_schematic_gen(built: Path, tmp_path: Path):
    """refute2:infra's fourth major: a routed board with no route stamp is reviewed as the board an unfinished route
    emitted only when `routed/emitted.json` names it; hand-edited, it is no build's board and is not reviewed, never
    called "the board it emitted" beside a gen note saying it is not. The page's schematic gen tab is checked too."""
    from pcbc.review import review_job

    board, layout = _copy(built, tmp_path / "b")
    (layout / INPUTS).unlink()  # what an unfinished route leaves: emitted.json and no stamp
    r = review_job(board, open_html=False)
    assert r["pcb"] == str(layout / "routed" / "layout.kicad_pcb") and r["stale"] == "the route stopped unfinished and wrote no stamp", r
    assert r["gen"]["stale"] is None and r["gen"]["record"] == f"routed/{EMITTED}"
    assert r["sch_gen"]["stale"] is None and r["sch_gen"]["sha"] == _sha(layout / "schematic.gen.py")
    page = Path(r["html"]).read_text()
    assert "the gen file the sch stage emitted the sheet from" in page
    # The schematic's gen edited: the page names it stale and does not show it.
    (layout / "schematic.gen.py").write_text((layout / "schematic.gen.py").read_text() + "# edited\n")
    r = review_job(board, open_html=False)
    assert r["sch_gen"]["stale"].startswith("layout/blinky/schematic.gen.py is stale and not shown: its sha256 is "), r["sch_gen"]
    page = Path(r["html"]).read_text()
    assert "# edited" not in page and "Schematic gen file: layout/blinky/schematic.gen.py is stale and not shown" in page
    # The routed board edited by hand: not the emit, so not reviewed at all.
    pcb = layout / "routed" / "layout.kicad_pcb"
    pcb.write_text(pcb.read_text() + "\n")
    r = review_job(board, open_html=False)
    assert r["pcb"] is None and "is not the board the route stage emitted" in r["error"] and "routed/emitted.json records" in r["error"], r


@pytest.mark.kicad
def test_review_after_a_sch_stage_killed_on_a_new_core_shows_the_last_passed_sheet_and_says_the_core_is_not_built(built: Path, tmp_path: Path):
    """refute3:infra's major: schematic.core.py added, then a build killed inside the sch stage. The canonical sheet,
    gen and stamp are the last good ones, and the board side is done from fab. The review page pictured review's own
    drawing of the new core beside the old sheet's gen tab, captioned as the file that sheet was emitted from, and said
    nothing of the core. It pictures the last sheet the sch stage passed, the one its gen tab belongs to, and says the
    current core is not built, on both pages."""
    import html as _html

    from pcbc.review import review_job

    board, layout = _copy(built, tmp_path / "b")
    (board.parent / "schematic.core.py").write_text('SchRegion("led", title="LEDBOXTITLE", members=("R1", "D1"))\n')
    marker = tmp_path / "staged.txt"
    assert _kill_inside(_stall_in("check_erc", board, marker, upto="sch"), marker, tmp_path) == -signal.SIGKILL
    sheet = (layout / "schematic.kicad_sch").read_bytes()
    assert b"LEDBOXTITLE" not in sheet and stale_reason(layout, board) == ("fab", None)
    r = review_job(board, open_html=False)
    assert r["stage"] == "fab" and r["sch_gen"]["stale"] is None, r
    assert r["sheet"] == {"from": "sch stage", "path": "layout/blinky/schematic.kicad_sch", "sha": _sha(layout / "schematic.kicad_sch"),
                          "not_built": "schematic.core.py changed since the schematic was drawn (added)"}, r["sheet"]
    assert (layout / "review" / "schematic.kicad_sch").read_bytes() == sheet and r["netlist"] == "verified"
    svgs = list((layout / "review" / "sch").glob("*.svg"))
    assert svgs and not any("LEDBOXTITLE" in p.read_text() for p in svgs)
    page = _html.unescape(Path(r["html"]).read_text())
    static = _html.unescape(Path(r["static_html"]).read_text())
    assert "the gen file the sch stage emitted the sheet from" in page
    for text in (page, static):
        assert "Schematic: the current schematic.core.py is not built: schematic.core.py changed since the schematic was drawn (added)." in text
        assert "layout/blinky/schematic.kicad_sch: the sheet the sch stage passed (sha256 " in text
    assert "<dt>Schematic</dt><dd>the sheet the sch stage passed (layout/blinky/schematic.kicad_sch); the current schematic.core.py is not built" in static
    # Built: the new sheet carries the region, the page pictures it and nothing says the core is not built.
    assert build_job(board, upto="sch").get("error") is None
    r = review_job(board, open_html=False)
    assert r["sheet"]["not_built"] is None and b"LEDBOXTITLE" in (layout / "review" / "schematic.kicad_sch").read_bytes(), r["sheet"]
    assert "is not built" not in Path(r["html"]).read_text()


# ------------------------------------------------------------------------------------------- the swap, one step


@pytest.mark.skipif(sys.platform not in ("darwin",) and not sys.platform.startswith("linux"), reason="renamex_np / renameat2")
def test_exchange_swaps_two_directories_in_one_step(tmp_path: Path):
    (tmp_path / "a").mkdir()
    (tmp_path / "a" / "x").write_text("a\n")
    (tmp_path / "b").mkdir()
    (tmp_path / "b" / "x").write_text("b\n")
    assert staging.exchange(tmp_path / "a", tmp_path / "b")
    assert (tmp_path / "a" / "x").read_text() == "b\n" and (tmp_path / "b" / "x").read_text() == "a\n"
    assert not staging.exchange(tmp_path / "a", tmp_path / "missing") and (tmp_path / "a" / "x").read_text() == "b\n"


@pytest.mark.skipif(sys.platform not in ("darwin",) and not sys.platform.startswith("linux"), reason="renamex_np / renameat2")
def test_a_stage_never_leaves_its_directory_absent_and_its_record_arrives_right_after_it(tmp_path: Path, monkeypatch):
    """refute2:infra's minor defects: the swap was two renames (a kill between them left no `routed/` and no stamp), and
    the route stamp was written after the swap (3 ms in which a finished route read as unfinished). Now the directories
    are exchanged in one step, and the stage's record, written into the staging root, replaces the old one in the next
    rename: no kill leaves no directory, or no record beside it."""
    layout = tmp_path / "layout" / "b"
    (layout / "routed").mkdir(parents=True)
    (layout / "routed" / "layout.gen.py").write_text("old\n")
    (layout / INPUTS).write_text('{"gen": "old"}\n')
    seen: list[tuple[str, bool, str | None, str | None]] = []
    real = os.replace

    def spy(src, dst):
        gen = layout / "routed" / "layout.gen.py"
        stamp = layout / INPUTS
        seen.append((Path(dst).name, (layout / "routed").is_dir(), gen.read_text() if gen.exists() else None, stamp.read_text() if stamp.exists() else None))
        return real(src, dst)

    monkeypatch.setattr(staging.os, "replace", spy)
    with staging.Stage(layout / "routed", record=layout / INPUTS) as st:
        (st.dir / "layout.gen.py").write_text("new\n")
        st.last(lambda: st.record_path().write_text('{"gen": "new"}\n'))
    # The canonical directory, and a record beside it, are there at every rename of the commit.
    assert seen and all(present and stamp is not None for _, present, _, stamp in seen), seen
    # The first rename after the exchange is the new record over the old one, with the new directory in place.
    assert seen[0] == (INPUTS, True, "new\n", '{"gen": "old"}\n'), seen
    assert (layout / INPUTS).read_text() == '{"gen": "new"}\n' and (layout / "routed" / "layout.gen.py").read_text() == "new\n"
    assert (layout / ".prev" / "routed" / "layout.gen.py").read_text() == "old\n" and (layout / ".prev" / "routed" / INPUTS).read_text() == '{"gen": "old"}\n'
    assert not st.root.exists() and not (layout / ".prev" / ".routed.inputs.json").exists()


@pytest.mark.skipif(sys.platform not in ("darwin",) and not sys.platform.startswith("linux"), reason="renamex_np / renameat2")
def test_a_stage_that_writes_no_record_leaves_its_directory_unstamped(tmp_path: Path):
    """A refused route writes no stamp: after the exchange the old record beside the new directory goes, and is kept
    under `.prev/` with the directory it describes."""
    layout = tmp_path / "layout" / "b"
    (layout / "routed").mkdir(parents=True)
    (layout / "routed" / "layout.gen.py").write_text("old\n")
    (layout / INPUTS).write_text('{"gen": "old"}\n')
    with staging.Stage(layout / "routed", record=layout / INPUTS) as st:
        (st.dir / "layout.gen.py").write_text("refused\n")
    assert not (layout / INPUTS).exists() and (layout / "routed" / "layout.gen.py").read_text() == "refused\n"
    assert (layout / ".prev" / "routed" / INPUTS).read_text() == '{"gen": "old"}\n'


@pytest.mark.kicad
def test_a_build_stopped_right_after_the_route_swap_has_the_routes_stamp(built: Path, tmp_path: Path, monkeypatch):
    """The route's stamp comes in with `routed/` (the commit's next rename), not in a step after it: a build stopped at
    the first step after the swap leaves the finished route stamped, never read as unfinished."""
    import pcbc.build as b

    board, layout = _copy(built, tmp_path / "b")

    def stop(*a, **k):
        raise KeyboardInterrupt

    monkeypatch.setattr(b, "_retire_fab_after_route", stop)
    with pytest.raises(KeyboardInterrupt):
        build_job(board, upto="route", force=True)
    assert json.loads((layout / INPUTS).read_text())["routed"] == _sha(layout / "routed" / "layout.kicad_pcb")
    assert stale_reason(layout, board) == ("fab", None)

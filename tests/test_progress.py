"""A long build says where it is while it runs (2026-10-16: the waist board's build 29 ran ten hours with an
empty log, its JSON due only at the end) and records the CPU each stage, net and link took."""

from __future__ import annotations

import subprocess
import sys
import time
from pathlib import Path

from pcbc import progress
from pcbc.language import load_board
from pcbc.place_native import place
from pcbc.route_native import route_stage

ROOT = Path(__file__).resolve().parent.parent
BUCK = ROOT / "tests" / "fixtures" / "declared" / "buck" / "buck.py"


def test_a_heartbeat_reaches_stderr_while_one_call_blocks(capfd):
    """Inside `beat`, a stage is printed when it starts and the state is printed again every period from a
    thread, so a line arrives while the main thread is busy in one long call (one A* search, here a sleep)."""
    with progress.beat(every=0.2):
        progress.note("route: router", "net V3V3 (57 of 149), link 12: J1.1 -> C3.2")
        time.sleep(0.9)
    err = capfd.readouterr().err.splitlines()
    alive = [l for l in err if l.startswith("pcbc alive ")]
    assert any(l.startswith("pcbc stage ") and "| route: router" in l for l in err), err
    assert len(alive) >= 3, err
    assert alive[-1].endswith("| route: router: net V3V3 (57 of 149), link 12: J1.1 -> C3.2"), alive
    assert err[0].startswith("pcbc start ") and err[-1].startswith("pcbc end "), err


def test_no_beat_no_output(capfd):
    progress.note("route: router", "anything")
    assert capfd.readouterr().err == ""


def test_the_cli_heartbeat_is_flushed_to_a_file_before_the_build_ends(tmp_path):
    """`pcbc build` writes its stage lines to stderr as it goes, flushed: read while the process still runs,
    redirected to a file as the waist board's runner did, the log already holds them."""
    log = tmp_path / "build.log"
    code = (
        "import sys, time; sys.argv=['pcbc'];"
        "from pcbc import progress\n"
        "with progress.beat(every=0.2):\n"
        "    progress.note('place')\n"
        "    time.sleep(3)\n"
    )
    with open(log, "w") as fh:
        p = subprocess.Popen([sys.executable, "-c", code], stdout=fh, stderr=subprocess.STDOUT, env={"PYTHONPATH": str(ROOT / "src")})
        try:
            time.sleep(1.5)
            mid = log.read_text()
        finally:
            p.wait(timeout=30)
    assert "pcbc stage" in mid and "| place" in mid and "pcbc alive" in mid, mid


def test_route_stats_carry_cpu_per_stage_net_and_link(tmp_path):
    design = load_board(BUCK)
    pl = place(design, name="buck", base=tmp_path)
    out = route_stage(design, pl.job, pl, name="buck")
    cpu = out.stats["cpu_s"]
    assert {"scene", "patterns_pre", "fanout", "pours", "patterns_post", "router", "patterns_final", "relax", "prune", "open_links"} <= set(cpu), cpu
    assert all(v >= 0.0 for v in cpu.values())
    assert set(out.stats["cpu_nets"]) >= set(out.order), (out.stats["cpu_nets"], out.order)
    links = out.stats["link_cpu"]
    assert sum(1 for l in links if not l["ok"]) == len(out.failed) or len(out.failed) <= sum(1 for l in links if not l["ok"])
    assert all({"net", "a", "b", "ok", "cpu_s", "expanded"} <= set(l) for l in links)
    assert sum(l["cpu_s"] for l in links) <= cpu["router"] + 0.05
    assert any(l["expanded"] > 0 for l in links)

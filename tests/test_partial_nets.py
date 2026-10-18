"""One failed link does not take its net's routed copper with it (2026-10-16; the waist board: V3V3, V5 and VCM
were 108 of its 139 unconnected items because each had one or a few failed links and lost every routed one).
In memory, on buck, whose VIN leaves one link open (`test_route_cost`): VIN's routed links stay in the pieces,
the router's own count of VIN's open links is the number of failed VIN links, and the closing error line says
how many are open and how many are on the board. KiCad's count of the same is pinned in
`test_examples_fab` and `test_route`."""

from __future__ import annotations

from pathlib import Path

import pytest

from pcbc.language import load_board
from pcbc.place_native import place
from pcbc.route_native import move_lines, route_stage

ROOT = Path(__file__).resolve().parent.parent
BUCK = ROOT / "tests" / "fixtures" / "declared" / "buck" / "buck.py"


def test_an_unfinished_net_keeps_its_routed_links_and_counts_only_the_open_one(tmp_path):
    design = load_board(BUCK)
    pl = place(design, name="buck", base=tmp_path)
    out = route_stage(design, pl.job, pl, name="buck")
    assert out.unrouted == ["VIN"]
    failed = [f for f in out.failed if f.net == "VIN"]
    done, need = out.links["VIN"]
    assert len(failed) == need - done == 1, (out.links["VIN"], failed)
    vin = [p for p in out.pieces if p.net == "VIN" and p.reason == "route"]
    assert vin and any(p.kind == "via" for p in vin), vin  # J_IN.1 -> C_IN2.1 and its 2-via group
    assert out.stats["open_links"]["VIN"] == 1, out.stats["open_links"]
    assert "unfinished_dropped" not in out.stats
    lines = move_lines(design, pl.job, out)
    assert lines[-1] == (
        f"VIN: unfinished: 1 link open (the error above, one per open link); the {done} of {need} that routed are in "
        "layout.gen.py and on the board, and KiCad's DRC judges them."
    ), lines[-1]
    head = lines[0]
    # The open link as a fact: its two ends with their centres, the layers it was searched on, what blocked it.
    assert head.startswith("VIN: C_IN2.1 (") and "-> C_IN1.1 (" in head and "on F.Cu" in head and "In the way:" in head, head


@pytest.mark.kicad
def test_an_open_link_ending_on_a_locked_line_is_the_links_fact_not_the_lines_fault(tmp_path):
    """docs/direction.md §7b (round 3, 2026-10-18): with every copper line of an unfinished net's `layout.gen.py`
    locked in `layout.core.py`, KiCad's ratsnest line of its open link ends on a core object. That is the open link's
    "not routed" fact (its error is the build's, one per open link, and the router's count of open links equals
    KiCad's), not an "unconnected" fault of the locked line: the route stage says `not verified: 1 net(s) unrouted`,
    as the unlocked build does, and names the line in a note that says it is not at fault. planes-r2 reported it as
    `layout.core.py:193, layout.core.py:196, layout.core.py:199: unconnected: ...` on c3_usb (verify/r2-integrate)."""
    import re
    import shutil

    from conftest import put_core
    from pcbc.build import build_job

    work = tmp_path / "buck"
    shutil.copytree(BUCK.parent, work, ignore=shutil.ignore_patterns("layout"))
    board = work / "buck.py"
    base = build_job(board, upto="route", force=True)
    assert base["unrouted"] == ["VIN"], base.get("error")
    gen = (work / "layout" / "buck" / "routed" / "layout.gen.py").read_text()
    keepouts = {k.name for k in load_board(board).keepouts}
    cu = [ln for ln in gen.splitlines() if re.match(r"(Seg|Arc|Via|Pour)\(", ln) and not (ln.startswith("Pour(None") and any(f'name="{k}"' in ln for k in keepouts))]
    assert any(ln.startswith('Seg("VIN"') for ln in cu), "VIN's routed links are in layout.gen.py"
    put_core(board, "\n".join(cu) + "\n")
    result = build_job(board, upto="route", force=True)
    route = next(s for s in result["steps"] if s["stage"] == "route")
    assert str(result.get("error") or "").startswith("unrouted: VIN"), result.get("error")
    assert result["unrouted"] == ["VIN"], result["unrouted"]
    assert route["core_objects"] == len(cu), (route["core_objects"], len(cu))
    assert route["open_links"] == {"router": {"VIN": 1}, "kicad": {"VIN": 1}}, route["open_links"]
    assert route["copper"] == "not verified: 1 net(s) unrouted", route["copper"]
    ends = [n for n in route["core_drc_notes"] if "an end of an open link of the unfinished net VIN" in n]
    assert len(ends) == 1 and re.match(r"layout\.core\.py:\d+(, layout\.core\.py:\d+)*: unconnected: ", ends[0]) and ends[0].endswith("the line is not at fault"), route["core_drc_notes"]

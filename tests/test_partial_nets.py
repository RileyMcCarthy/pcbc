"""One failed link does not take its net's routed copper with it (2026-10-16; the waist board: V3V3, V5 and VCM
were 108 of its 139 unconnected items because each had one or a few failed links and lost every routed one).
In memory, on buck, whose VIN leaves one link open (`test_route_cost`): VIN's routed links stay in the pieces,
the router's own count of VIN's open links is the number of failed VIN links, and the closing error line says
how many are open and how many are on the board. KiCad's count of the same is pinned in
`test_examples_fab` and `test_route`."""

from __future__ import annotations

from pathlib import Path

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

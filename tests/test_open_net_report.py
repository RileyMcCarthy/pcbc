"""A build with open nets still reports what KiCad's DRC found on the board it emitted, as counts beside the
open links, and how long each stage took (2026-10-16: on the waist board the clearance, hole-clearance and
short errors of the routed copper were buried among `also:` lines and the build recorded no time at all).
Fab still refuses the board: the error stands and nothing is stamped."""

from __future__ import annotations

from pathlib import Path

import pytest

from pcbc.build import drc_counts, drc_line

ROOT = Path(__file__).resolve().parent.parent
BUCK = ROOT / "tests" / "fixtures" / "declared" / "buck" / "buck.py"


def test_drc_counts_split_kicads_types_by_severity():
    got = drc_counts({"error:clearance": 16, "error:hole_clearance": 10, "unconnected": 139, "warning:track_angle": 72, "warning:lib_footprint_issues": 199})
    assert got == {"errors": {"clearance": 16, "hole_clearance": 10}, "warnings": {"lib_footprint_issues": 199, "track_angle": 72}, "unconnected": 139}
    assert drc_line(got) == (
        "KiCad DRC on the emitted board (every routed link of every net, the open nets' included): "
        "errors 16 clearance, 10 hole_clearance; 139 unconnected item(s); 271 warning(s)"
    )
    assert drc_line(drc_counts({})).endswith("errors none; 0 unconnected item(s); 0 warning(s)")


@pytest.mark.kicad
def test_an_open_net_build_reports_kicads_counts_and_its_times():
    from conftest import routed_result

    _out, result = routed_result("buck-declared", BUCK)
    assert result.get("unrouted"), "buck leaves VIN open (test_route_cost)"
    route = next(s for s in result["steps"] if s.get("stage") == "route")
    drc = result["drc"]
    assert drc == drc_counts(route["drc_by_type"]), (drc, route["drc_by_type"])
    assert drc["unconnected"] == sum(route["open_links"]["kicad"].values()) > 0, (drc, route["open_links"])
    assert drc_line(drc) in result["error"]
    assert result["error"].startswith("unrouted: ")
    assert not result.get("ok")
    t = route["time"]
    assert {"route", "route:kicad gate", "route:gates"} <= set(t), t
    assert t["route:kicad gate"]["child_cpu_s"] > 0.0, t  # kicad-cli runs as a child
    assert result["time"]["cpu_s"] >= t["route"]["cpu_s"] > 0.0
    for s in result["steps"]:
        assert "time" in s, s.get("stage")

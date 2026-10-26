"""The cross-check against openEMS (`docs/direction.md` §0.4c: the inner loop's method is validated against openEMS
on representative geometries, with the measured error stated). The comparison skips while `PCBC_OPENEMS_DRIVER` is unset; the case export is always
tested.

The driver protocol: `PCBC_OPENEMS_DRIVER` names an executable (openEMS is GPL-3: its own process, §0.4b). It is run as
`driver CASE.json` with the case `pcbc.inductance.openems_case` writes, and prints one JSON line:
`{"nh": <loop inductance in nH>, "f_hz": <the frequency, or the list of frequencies, it was read over>}`. The driver owns its mesh, its boundary and
the de-embedding of its port; it must state them in its own output (`"notes"`).

The driver is `tools/openems-inductance` (`tools/openems_inductance.py` in openEMS's own venv, `PCBC_OPENEMS_PY`,
default ~/tools/openems/venv): PEC conductors over the PEC bottom boundary, a 50 ohm lumped port in the case's gap, L the
intercept of omega/Im(Z) against omega^2 over 0.25-1 GHz, run at 2 and 4 cells across the narrowest conductor and
extrapolated as 2 L(4) - L(2) (the tools-kat openEMS loop's method), `exact_endcriteria`. PEC is the high-frequency
limit: the current on the copper's surfaces, the distribution pcbc's uniform current bounds from above.

Measured 2026-10-26 (openEMS 0.37.0, CSXCAD 0.7.0; err = (pcbc - openEMS) / openEMS):

| case | pcbc | openEMS L(2) / L(4) | openEMS 2 L(4) - L(2) | err | run |
|---|---|---|---|---|---|
| decap_4l | 2.8271 nH | 2.1223 / 2.2453 nH | 2.3684 nH | +19.4 % | 22.5 min (220704 + 480794 cells) |
| track_10mm_4l | 4.3979 nH | 3.8564 / 3.8953 nH | 3.9341 nH | +11.8 % | 29.4 min (353925 + 608226 cells) |

pcbc is the higher on both, as its upper bound says; the margin is larger than the 6-12 % the TEM microstrip comparison
suggested beforehand (`test_inductance.py`), most on the short decap loop. The runs are deterministic (a fixed stopping
step), so each geometry's measured err is pinned to one percentage point; a change to either side moves it. The run
times are wall clock with both cases running at once on a shared machine (load average about 20 on 8 cores).
"""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

import pytest

from pcbc.inductance import Bar, openems_case

H = 0.2279  # F.Cu's centre over In1.Cu on JLC04161H-7628
R_VIA = 0.109


def _decap_loop():
    """The 4-layer decap loop of `test_loop_measure.py`: a 4 mm 3V3 track, the capacitor, a GND via down at each end."""
    return [
        Bar((0.0, 0.0, H), (4.0, 0.0, H), 0.2, 0.035, label="3V3 track"),
        Bar((4.0, 0.0, H), (4.0, -1.0, H), 0.5, 0.035, label="C1 body"),
        Bar((4.0, -1.0, H), (4.8, -1.0, H), 0.2, 0.035, label="GND stub"),
        Bar((4.8, -1.0, H), (4.8, -1.0, 0.0), R_VIA, kind="tube", label="GND via"),
        Bar((-0.8, -1.0, 0.0), (-0.8, -1.0, H), R_VIA, kind="tube", label="GND via"),
        Bar((-0.8, -1.0, H), (0.0, -1.0, H), 0.2, 0.035, label="GND stub"),
        Bar((0.0, -1.0, H), (0.0, 0.0, H), 0.5, 0.035, label="U1 body"),
    ]


def _track_loop():
    """A 10 mm, 0.2 mm track over the plane with a via to it at each end; the port in the first via."""
    return [
        Bar((0.0, 0.0, 0.0), (0.0, 0.0, H), R_VIA, kind="tube", label="via"),
        Bar((0.0, 0.0, H), (10.0, 0.0, H), 0.2, 0.035, label="track"),
        Bar((10.0, 0.0, H), (10.0, 0.0, 0.0), R_VIA, kind="tube", label="via"),
    ]


CASES = {"decap_4l": (_decap_loop, 6), "track_10mm_4l": (_track_loop, 0)}
# (pcbc - openEMS) / openEMS, measured 2026-10-26 with tools/openems-inductance (the table above)
MEASURED_ERR = {"decap_4l": 0.1937, "track_10mm_4l": 0.1179}


@pytest.mark.parametrize("name", list(CASES))
def test_the_case_is_complete_data(name):
    """The case carries every conductor, the plane, the port and pcbc's answer, and survives JSON.
    Mutation: `openems_case` dropping the plane (`"plane": None`)."""
    make, port = CASES[name]
    case = json.loads(json.dumps(openems_case(make(), plane=True, port=port, name=name)))
    assert case["version"] == 1 and case["units"] == "mm" and len(case["conductors"]) == len(make())
    assert case["plane"]["z"] == 0.0 and case["port"]["conductor"] == port and case["nh"] > 0


@pytest.mark.parametrize("name", list(CASES))
def test_against_openems(name, tmp_path):
    driver = os.environ.get("PCBC_OPENEMS_DRIVER")
    if not driver or not Path(driver).exists():
        pytest.skip("openEMS driver not installed (PCBC_OPENEMS_DRIVER; the tools-kat branch provides openEMS)")
    make, port = CASES[name]
    case = openems_case(make(), plane=True, port=port, name=name)
    path = tmp_path / f"{name}.json"
    path.write_text(json.dumps(case))
    out = subprocess.run([driver, str(path)], capture_output=True, text=True, timeout=7200)
    assert out.returncode == 0, out.stderr[-2000:]
    got = json.loads(out.stdout.strip().splitlines()[-1])
    err = (case["nh"] - got["nh"]) / got["nh"]
    assert err > 0.0, ("pcbc's uniform-current L is not above openEMS's high-frequency one", case["nh"], got)
    assert err == pytest.approx(MEASURED_ERR[name], abs=0.01), (case["nh"], got)

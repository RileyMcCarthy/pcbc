"""The cross-check against openEMS (`docs/direction.md` §0.4c: the inner loop's method is validated against openEMS
on representative geometries, with the measured error stated). openEMS arrives with the tools-kat branch; until then the
comparison skips and only the case export is tested.

The driver protocol: `PCBC_OPENEMS_DRIVER` names an executable (openEMS is GPL-3: its own process, §0.4b). It is run as
`driver CASE.json` with the case `pcbc.inductance.openems_case` writes, and prints one JSON line:
`{"nh": <loop inductance in nH>, "f_hz": <the frequency it was read at>}`. The driver owns its mesh, its boundary and
the de-embedding of its port; it must state them in its own output (`"notes"`).

What is expected, before anything is measured: openEMS's high-frequency inductance is the lower (pcbc's conductors carry
a uniform current; the HF current crowds, which lowers L), by 6-12 % on a long track over a plane against the TEM
microstrip (`test_inductance.py`). The tolerance below is that expectation; the first real run replaces it with the
measured error, per geometry, in `docs/inductance.md`.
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
    assert 0.0 <= err <= 0.15, (case["nh"], got)

"""The openEMS driver of the inductance cross-check (`tests/test_inductance_openems.py`, docs/inductance.md "Against
openEMS"). openEMS is GPL-3 and runs as its own process (docs/direction.md §0.4b/§0.4c): this file runs in openEMS's
own interpreter, reads a case `pcbc.inductance.openems_case` wrote, and prints one JSON line. pcbc never imports it.

    tools/openems-inductance CASE.json            # the executable PCBC_OPENEMS_DRIVER names (runs this file)
    $PCBC_OPENEMS_PY -I tools/openems_inductance.py CASE.json [--cells 2,4] [--keep DIR]

What it builds, all of it stated in the output's "notes":

- **Conductors: PEC.** A bar is a box, its centreline `a`->`b` (axis-aligned: along x or y) carried `w/2` past each end
  so corners and via tops join, `w` across and `t` thick, centred on the centreline's height. A tube (a via barrel) is a
  PEC cylinder of radius `w` (vertical). PEC conductors carry their current on their surfaces: openEMS's answer is the
  high-frequency limit, the one pcbc's uniform-current number bounds from above (docs/inductance.md).
- **The plane: the PEC bottom boundary at z = 0** (infinite; the case's plane reaches `margin` past the loop, and the
  computational box is that plane's extent plus the PML). Air above, `TOP_MM` above the highest copper, then PML.
- **The port:** a 50 ohm lumped port in a `gap_mm` gap at the middle of conductor `port`, along that conductor's axis,
  over its cross-section (a tube's: the square on its diameter). Z_in = U/I at the port. The loop is electrically small
  over the fit band: Z_in = R + j omega L / (1 - omega^2 L C) (C the gap's and the loop's parasitic capacitance), so L
  is the intercept of omega / Im(Z) against omega^2, fitted over `F_FIT` (the tools-kat openEMS loop's extraction).
  No de-embedding beyond that: the gap's `gap_mm` of conductor is missing from the loop (pcbc's case keeps it).
- **The mesh:** uniform cells of (narrowest conductor) / n over the loop's bounding box (x, y) and from z = 0 to the
  copper's top, every conductor face and the port gap's ends on a line, graded (1.3) to `RES_MAX_MM` outside. FDTD's
  loop inductance converges at first order in the cell size (the tools-kat loop: 2 cells -5.6 %, 4 cells -2.9 %), so
  the driver runs n = 2 and n = 4 and answers the Richardson value 2 L(4) - L(2), the tools-kat openEMS loop's method.
  Each run stops on openEMS's energy criterion 1e-5 with `exact_endcriteria` (a fixed stopping step: deterministic).

Prints {"nh": ..., "f_hz": [...], "nh_runs": {n: nH}, "cells": {n: count}, "seconds": ..., "openems": ..., "notes": [...]}
as the last stdout line; openEMS's console output goes to stderr.
"""

import json
import os
import shutil
import sys
import tempfile
import time

import numpy as np
from CSXCAD import ContinuousStructure
from openEMS import openEMS
from openEMS.physical_constants import C0

FMAX_HZ = 6e9  # the excitation's top: lambda/20 there is RES_MAX_MM
F_FIT = [0.25e9, 0.5e9, 0.75e9, 1.0e9]  # the fit band: the decap loop's first resonance is far above it
RES_MAX_MM = C0 / FMAX_HZ / 1e-3 / 20  # 2.5 mm
TOP_MM = 10.0  # air above the highest copper, before the PML
PML = 8  # openEMS's PML: the last 8 cells of the meshed volume
PORT_R = 50.0


def _axis(a, b):
    d = [abs(b[i] - a[i]) for i in range(3)]
    k = [i for i in range(3) if d[i] > 1e-9]
    if len(k) != 1:
        raise ValueError(f"conductor {a} -> {b} is not along x, y or z: this driver meshes axis-aligned conductors only")
    return k[0]


def _solids(case):
    """Each conductor as (kind, lo, hi, axis) boxes or cylinders, the port conductor split by its gap; and the port box."""
    pi = case["port"]["conductor"]
    gap = case["port"]["gap_mm"]
    solids, port = [], None
    for n, c in enumerate(case["conductors"]):
        a, b = list(map(float, c["a"])), list(map(float, c["b"]))
        k = _axis(a, b)
        lo_k, hi_k = min(a[k], b[k]), max(a[k], b[k])
        if c["kind"] == "bar":
            if k == 2:
                raise ValueError(f"conductor {n} ({c['label']}): a bar is horizontal")
            j = 1 - k  # the across axis
            ext = c["w"] / 2
            lo, hi = [0.0] * 3, [0.0] * 3
            lo[j], hi[j] = a[j] - c["w"] / 2, a[j] + c["w"] / 2
            lo[2], hi[2] = a[2] - c["t"] / 2, a[2] + c["t"] / 2
            lo[k], hi[k] = lo_k - ext, hi_k + ext
            shape = "box"
        else:
            if k != 2:
                raise ValueError(f"conductor {n} ({c['label']}): this driver meshes vertical tubes only")
            r = c["w"]
            lo = [a[0] - r, a[1] - r, lo_k]
            hi = [a[0] + r, a[1] + r, hi_k]
            shape = "cyl"
        if n != pi:
            solids.append((shape, lo, hi, k, c))
            continue
        mid = (lo_k + hi_k) / 2
        g0, g1 = mid - gap / 2, mid + gap / 2
        first_hi, second_lo = list(hi), list(lo)
        first_hi[k], second_lo[k] = g0, g1
        solids += [(shape, list(lo), first_hi, k, c), (shape, second_lo, list(hi), k, c)]
        plo, phi = list(lo), list(hi)
        plo[k], phi[k] = g0, g1
        port = (plo, phi, "xyz"[k])
    return solids, port


def _lines(must, lo, hi, r):
    """Mesh lines: every `must` line, and lines every `r` over [lo, hi] except where one would sit within r/2 of a must
    line (no sliver cells: the time step follows the smallest cell)."""
    must = sorted(set(round(v, 6) for v in must))
    fill = [v for v in np.arange(lo, hi + r / 2, r) if all(abs(v - m) >= r / 2 for m in must)]
    return sorted(set(must + [round(float(v), 6) for v in fill]))


def run(case, n, sim_dir):
    unit = 1e-3
    solids, port = _solids(case)
    narrow = min(c["w"] * (2 if c["kind"] == "tube" else 1) for c in case["conductors"])
    r = narrow / n
    plane = case["plane"]
    if plane is None:
        raise ValueError("the case has no plane: this driver models the loop over its plane")
    top_cu = max(s[2][2] for s in solids)

    fdtd = openEMS(EndCriteria=1e-5, NrTS=3_000_000)
    fdtd.SetGaussExcite(FMAX_HZ / 2, FMAX_HZ / 2)
    fdtd.SetBoundaryCond(["PML_8"] * 4 + ["PEC", "PML_8"])
    csx = ContinuousStructure()
    fdtd.SetCSX(csx)
    mesh = csx.GetGrid()
    mesh.SetDeltaUnit(unit)

    bounds = {"x": plane["x"], "y": plane["y"]}
    for i, d in enumerate("xyz"):
        faces = [s[1][i] for s in solids] + [s[2][i] for s in solids] + [port[0][i], port[1][i]]
        for shape, lo, hi, _k, _c in solids:
            if shape == "cyl" and d in "xy":
                faces.append((lo[i] + hi[i]) / 2)  # the axis
        if d == "z":
            lines = _lines(faces + [0.0], 0.0, top_cu, r)
            mesh.AddLine("z", lines + [top_cu + TOP_MM])
        else:
            lines = _lines(faces, min(faces), max(faces), r)
            b0, b1 = bounds[d]
            mesh.AddLine(d, lines + [b0, b1])
        mesh.SmoothMeshLines(d, RES_MAX_MM, 1.3)
        # the PML lies inside the meshed volume: add its 8 cells beyond the plane's extent (and the air's top)
        got = list(mesh.GetLines(d))
        ext = [got[-1] + RES_MAX_MM * (m + 1) for m in range(PML)]
        if d != "z":
            ext += [got[0] - RES_MAX_MM * (m + 1) for m in range(PML)]
        mesh.AddLine(d, ext)

    metal = csx.AddMetal("copper")
    for shape, lo, hi, k, c in solids:
        if shape == "box":
            metal.AddBox(lo, hi, priority=10)
        else:
            cx, cy = (lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2
            metal.AddCylinder([cx, cy, lo[2]], [cx, cy, hi[2]], c["w"], priority=10)
    p = fdtd.AddLumpedPort(1, PORT_R, port[0], port[1], port[2], excite=1, priority=20)

    cells = int(np.prod([len(mesh.GetLines(d)) for d in "xyz"]))
    t0 = time.perf_counter()
    fdtd.Run(sim_dir, cleanup=True, verbose=0, exact_endcriteria=True)
    run_s = time.perf_counter() - t0

    f = np.array(F_FIT, dtype=float)
    p.CalcPort(sim_dir, f)
    z = p.uf_tot / p.if_tot
    w = 2 * np.pi * f
    slope, intercept = np.polyfit(w**2, w / np.imag(z), 1)
    return {
        "nh": 1e9 / intercept,
        "c_pf": -slope / 1e-12 if slope < 0 else 0.0,
        "nh_raw": (np.imag(z) / w * 1e9).tolist(),
        "r_ohm": np.real(z).tolist(),
        "cell_mm": r,
        "cells": cells,
        "seconds_fdtd": run_s,
    }


def main(argv) -> int:
    path = argv[0]
    cells = [2, 4]
    keep = None
    rest = argv[1:]
    while rest:
        if rest[0] == "--cells":
            cells = [int(v) for v in rest[1].split(",")]
            rest = rest[2:]
        elif rest[0] == "--keep":
            keep = rest[1]
            rest = rest[2:]
        else:
            raise SystemExit(f"unknown argument {rest[0]!r}")
    with open(path) as fh:
        case = json.load(fh)
    if case.get("version") != 1 or case.get("units") != "mm":
        raise SystemExit(f"case version {case.get('version')!r} in {case.get('units')!r}: this driver reads version 1, mm")
    work = keep or tempfile.mkdtemp(prefix="pcbc-openems-")
    t0 = time.perf_counter()
    runs = {}
    # openEMS writes its console to stdout; the protocol's stdout is one JSON line, so the run's console goes to stderr.
    saved = os.dup(1)
    os.dup2(2, 1)
    try:
        for n in cells:
            runs[n] = run(case, n, os.path.join(work, f"cells{n}"))
    finally:
        sys.stdout.flush()
        os.dup2(saved, 1)
        os.close(saved)
        if keep is None:
            shutil.rmtree(work, ignore_errors=True)
    lo, hi = min(cells), max(cells)
    if len(cells) >= 2 and hi == 2 * lo:
        nh = 2 * runs[hi]["nh"] - runs[lo]["nh"]
        how = f"Richardson 2 L({hi}) - L({lo}) (first-order convergence in the cell size)"
    else:
        nh = runs[hi]["nh"]
        how = f"L({hi}) alone (no Richardson pair)"
    from importlib.metadata import version

    print(json.dumps({
        "nh": nh,
        "f_hz": F_FIT,
        "nh_runs": {str(n): runs[n]["nh"] for n in cells},
        "runs": {str(n): runs[n] for n in cells},
        "cells": {str(n): runs[n]["cells"] for n in cells},
        "seconds": time.perf_counter() - t0,
        "openems": version("openEMS"),
        "csxcad": version("CSXCAD"),
        "name": case.get("name", ""),
        "notes": [
            "conductors PEC (the high-frequency limit: surface current); bars carried w/2 past each end, tubes PEC cylinders",
            "plane: PEC bottom boundary at z = 0, the box the case's plane extent plus 8 PML cells; air "
            f"{TOP_MM:g} mm above the copper, then PML",
            f"port: {PORT_R:g} ohm lumped, in a {case['port']['gap_mm']:g} mm gap mid conductor {case['port']['conductor']}, "
            "across its section; no de-embedding (the gap's copper is missing from the loop)",
            f"L: intercept of omega/Im(Z) against omega^2 over {', '.join(f'{v / 1e9:g}' for v in F_FIT)} GHz; {how}",
            f"mesh: (narrowest conductor)/n across the loop's box, graded 1.3 to {RES_MAX_MM:g} mm; EndCriteria 1e-5, exact",
        ],
    }))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

"""Run in openEMS's own interpreter (openEMS is GPL-3 and runs as its own process, docs/direction.md §0.4b/§0.4c): build
one known-answer structure, run the FDTD solver, extract the quantity asked for, print it as JSON.

    $PCBC_OPENEMS_PY -I openems_driver.py CASE_JSON SIM_DIR

CASE_JSON, lengths in mm, frequencies in Hz:
  {"kind": "msl", "w", "h", "er", "f_eval": [...], "fmax", "res_w": cells across the strip}
      a zero-thickness microstrip over an infinite ground; openEMS's MSL port extracts the line impedance from three
      voltage and two current probes (the telegrapher's equations: Z0 = sqrt(V dV/dz / (I dI/dz)), independent of the
      terminations) and beta, hence eps_eff = (beta c0 / omega)^2.
  {"kind": "cpl", "w", "s", "h", "er", "mode": "odd" | "even", "f_eval", "fmax", "res_w"}
      an edge-coupled zero-thickness microstrip pair driven in its odd (+1/-1) or even (+1/+1) mode; each strip's MSL port
      extracts that mode's impedance as above. Z_diff = Z_odd,1 + Z_odd,2 (= 2 Z_odd), Z_cm = Z_even / 2.
  {"kind": "loop", "a", "b", "bar", "sigma", "margin", "f_fit": [...], "fmax", "res_max", "pmc_z", "port_R",
   "cells_across"}
      a rectangular loop a x b (centre lines) of square bar section `bar`, conductivity `sigma` chosen by the caller so the
      skin depth at max(f_fit) is several times the bar, i.e. uniform current (the condition of Grover's formula), fed by
      a 50 ohm lumped port in a bar-length gap at the middle of one short side. Z_in = R + j omega L / (1 - omega^2 L C);
      L is the intercept of omega / Im(Z) against omega^2 (a straight line, 1/L - C omega^2), fitted over f_fit.

Prints {"openems": ..., "csxcad": ..., "case": ..., "results": {...}, "cells": n, "seconds": s} as the last stdout line;
openEMS's own console output comes before it.
"""

import json
import os
import sys
import time

import numpy as np
from CSXCAD import ContinuousStructure
from openEMS import openEMS
from openEMS.physical_constants import C0


def _versions():
    from importlib.metadata import version

    return version("openEMS"), version("CSXCAD")


def _thirds(edge_lo, edge_hi, r):
    """The thirds rule (openEMS manual, "mesh"): a metal edge gets a line r/3 inside and 2r/3 outside, which puts the
    strip's field singularity between lines and makes a staircased strip edge behave as the true edge."""
    return [edge_lo - 2 * r / 3, edge_lo + r / 3, edge_hi - r / 3, edge_hi + 2 * r / 3]


def _strip_case(c, sim_dir):
    """Microstrip (one strip) or coupled pair (two), zero thickness, on a substrate over the PEC bottom boundary."""
    h, er, w = c["h"], c["er"], c["w"]
    s = c.get("s")
    fmax = c["fmax"]
    unit = 1e-3
    lam_min = C0 / fmax / np.sqrt(er) / unit  # mm, in the dielectric
    res_max = lam_min / 25
    r = w / c.get("res_w", 16)  # fine resolution across a strip
    if s is not None:
        r = min(r, s / 4)
        strips = [(s / 2, s / 2 + w), (-s / 2 - w, -s / 2)]
    else:
        strips = [(-w / 2, w / 2)]
    span = max(hi for _, hi in strips)  # half width of the copper
    side = span + c.get("side_h", 20) * h  # lateral walls 20 h beyond the copper
    top = c.get("top_h", 20) * h  # air above the strip
    nz = c.get("nz") or max(7, int(round(h / r)) + 1)  # substrate lines: z spacing ~ the strip's x resolution
    length = max(20 * h, 3 * w, 0.15 * lam_min * 4)  # line length along y

    fdtd = openEMS(EndCriteria=1e-5, NrTS=400000)
    fdtd.SetGaussExcite(fmax / 2, fmax / 2)
    # x: lateral, MUR; y: propagation, PML at both ends; z: PEC ground below, MUR above
    lat = c.get("lat_bc", "MUR")
    fdtd.SetBoundaryCond([lat, lat, "PML_8", "PML_8", "PEC", lat])
    csx = ContinuousStructure()
    fdtd.SetCSX(csx)
    mesh = csx.GetGrid()
    mesh.SetDeltaUnit(unit)

    xs = []
    for lo, hi in strips:
        xs += _thirds(lo, hi, r)
        xs += list(np.linspace(lo + r / 3, hi - r / 3, max(2, int(round((hi - lo) / r)))))
    if s is not None:
        xs += list(np.linspace(-s / 2 + 2 * r / 3, s / 2 - 2 * r / 3, max(2, int(round(s / r)) - 1)))
    mesh.AddLine("x", xs)
    mesh.SmoothMeshLines("x", r * 1.5, 1.3)
    mesh.AddLine("x", [-side, side])
    mesh.SmoothMeshLines("x", res_max, 1.3)

    y0, y1 = -length / 2, length / 2
    mesh.AddLine("y", [y0, y1])
    mesh.SmoothMeshLines("y", min(res_max, length / 40), 1.3)

    mesh.AddLine("z", list(np.linspace(0, h, nz)))
    mesh.AddLine("z", [h + top])
    mesh.SmoothMeshLines("z", res_max, 1.3)

    sub = csx.AddMaterial("substrate", epsilon=er)
    sub.AddBox([-side, y0, 0], [side, y1, h], priority=0)

    excites = [1]
    if s is not None:
        excites = [1, -1] if c["mode"] == "odd" else [1, 1]
    ports = []
    feed_shift = 0.1 * length
    meas_shift = 0.45 * length
    for n, ((lo, hi), ex) in enumerate(zip(strips, excites), 1):
        metal = csx.AddMetal(f"strip{n}")
        # the port is the whole line: its metal sheet is the strip, fed near y0, measured at mid line, running into
        # the PML at y1 (PML is also behind the feed at y0)
        ports.append(fdtd.AddMSLPort(n, metal, [lo, y0, h], [hi, y1, 0], "y", "z", excite=ex,
                                     FeedShift=feed_shift, MeasPlaneShift=meas_shift, Feed_R=50, priority=10))

    cells = int(np.prod([len(mesh.GetLines(d)) for d in "xyz"]))
    t0 = time.perf_counter()
    fdtd.Run(sim_dir, cleanup=True, verbose=0, exact_endcriteria=True)  # a fixed stopping step: deterministic
    run_s = time.perf_counter() - t0

    f = np.array(sorted(set(list(c["f_eval"]) + list(np.linspace(fmax / 20, fmax, 20)))))
    out = {"f": f.tolist(), "ports": []}
    for p in ports:
        p.CalcPort(sim_dir, f)
        z = np.asarray(p.Z_ref)
        eps_eff = (np.real(p.beta) * C0 / (2 * np.pi * f)) ** 2
        out["ports"].append({"z_re": np.real(z).tolist(), "z_im": np.imag(z).tolist(), "eps_eff": eps_eff.tolist()})
    return out, cells, run_s


def _loop_case(c, sim_dir):
    a, b, bar, sigma, margin = c["a"], c["b"], c["bar"], c["sigma"], c["margin"]
    fmax = c["fmax"]
    unit = 1e-3
    hb = bar / 2
    fine = bar / c.get("cells_across", 4)  # cells across the bar
    res_max = min(C0 / fmax / unit / 20, c.get("res_max", 10.0))
    # The loop lies in z = 0 and is symmetric about it: currents in the plane, so H is normal there and z = 0 is a
    # magnetic wall. Only z >= 0 is meshed (PMC at z = 0), half the bar and half the port; the half structure carries
    # half the current at the same voltage, so Z_in = Z_half / 2.
    pmc = c.get("pmc_z", True)
    z0 = 0.0 if pmc else -hb

    fdtd = openEMS(EndCriteria=1e-5, NrTS=2000000)
    fdtd.SetGaussExcite(fmax / 2, fmax / 2)
    # openEMS puts its PML inside the meshed volume (the last 8 cells), so `margin` must leave clearance beyond it
    fdtd.SetBoundaryCond(["PML_8"] * 4 + (["PMC", "PML_8"] if pmc else ["PML_8"] * 2))
    csx = ContinuousStructure()
    fdtd.SetCSX(csx)
    mesh = csx.GetGrid()
    mesh.SetDeltaUnit(unit)

    gap_lo, gap_hi = b / 2 - hb, b / 2 + hb  # the port gap, one bar long, mid left side
    for d, centres, extra in (("x", [0, a], []), ("y", [0, b], [gap_lo, gap_hi]), ("z", [0], [])):
        lines = list(extra)
        for c0 in centres:
            lines += [v for v in np.arange(c0 - hb, c0 + hb + fine / 2, fine) if not (d == "z" and v < z0)]
        lo = 0.0 if (d == "z" and pmc) else min(centres) - margin
        hi = max(centres) + margin
        mesh.AddLine(d, lines + [lo, hi])
        mesh.SmoothMeshLines(d, res_max, 1.3)  # graded from the bars' 1/4-bar cells out to res_max

    cond = csx.AddMaterial("bar", kappa=sigma)
    cond.AddBox([-hb, -hb, z0], [a + hb, hb, hb], priority=1)  # bottom side
    cond.AddBox([-hb, b - hb, z0], [a + hb, b + hb, hb], priority=1)  # top side
    cond.AddBox([a - hb, -hb, z0], [a + hb, b + hb, hb], priority=1)  # right side
    cond.AddBox([-hb, -hb, z0], [hb, gap_lo, hb], priority=1)  # left side, below the gap
    cond.AddBox([-hb, gap_hi, z0], [hb, b + hb, hb], priority=1)  # left side, above the gap
    port = fdtd.AddLumpedPort(1, c.get("port_R", 50), [-hb, gap_lo, z0], [hb, gap_hi, hb], "y", excite=1, priority=5)

    cells = int(np.prod([len(mesh.GetLines(d)) for d in "xyz"]))
    t0 = time.perf_counter()
    fdtd.Run(sim_dir, cleanup=True, verbose=0, exact_endcriteria=True)  # a fixed stopping step: deterministic
    run_s = time.perf_counter() - t0

    f = np.array(c["f_fit"], dtype=float)
    port.CalcPort(sim_dir, f)
    z = port.uf_tot / port.if_tot
    if pmc:
        z = z / 2
    w = 2 * np.pi * f
    y = w / np.imag(z)  # = 1/L - C w^2
    slope, intercept = np.polyfit(w ** 2, y, 1)
    out = {"f": f.tolist(), "z_re": np.real(z).tolist(), "z_im": np.imag(z).tolist(),
           "L_fit": 1 / intercept, "C_fit": -slope, "L_raw": (np.imag(z) / w).tolist(),
           "skin_depth_mm_at_fmax_fit": 1e3 / np.sqrt(np.pi * f.max() * 4e-7 * np.pi * sigma),
           "pml_clearance_mm": margin - 8 * res_max}
    return out, cells, run_s


def main() -> int:
    case = json.loads(sys.argv[1])
    sim_dir = os.path.abspath(sys.argv[2])
    t0 = time.perf_counter()
    if case["kind"] in ("msl", "cpl"):
        res, cells, run_s = _strip_case(case, sim_dir)
    elif case["kind"] == "loop":
        res, cells, run_s = _loop_case(case, sim_dir)
    else:
        raise ValueError(f"unknown kind {case['kind']!r}")
    oems, csx = _versions()
    print(json.dumps({"openems": oems, "csxcad": csx, "case": case, "results": res, "cells": cells,
                      "seconds_fdtd": run_s, "seconds": time.perf_counter() - t0}))
    return 0


if __name__ == "__main__":
    sys.exit(main())

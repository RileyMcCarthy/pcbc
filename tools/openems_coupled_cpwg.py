"""Run in openEMS's own interpreter (openEMS is GPL-3 and runs as its own process, docs/direction.md §0.4b): an
edge-coupled pair over a backing plane, with or without coplanar side ground, driven in its odd mode, and its
differential impedance extracted. The rows it gives set coupled CPWG's validity and interval (docs/rust-architecture.md
§25.8.2, `pcbc_physics::impedance::coupled_cpwg`).

    $PCBC_OPENEMS_PY -I openems_coupled_cpwg.py CASE_JSON SIM_DIR

CASE_JSON, lengths in mm: {"w", "s", "g": side gap or null (no side ground), "h", "er", "t": copper thickness,
"f_eval": Hz, "fmax": Hz, "res_w": cells across a strip}.

- The strips run along y over a PEC bottom (the backing plane); PML closes both ends; MUR above.
- Side ground: a copper sheet (or slab, of the copper's thickness) 2 h wide beyond the gap on each side, tied to the
  backing plane by a metal wall at its outer edge (a via fence), so it is the plane's potential. 2 h keeps the quarter
  wave of the shorted plate between it and the plane (about 11 GHz on 1.53 mm of Dk 4.6) well above the excitation: a
  wider one rings inside the band and the run does not settle. The lateral boundaries
  are MUR, 20 h past the copper.
- Each strip is openEMS's MSL port (its telegrapher extraction: Z = sqrt(V dV/dz / (I dI/dz)), independent of the
  terminations), excited +1 and -1. With copper thickness the strip is a slab: the port's sheet is its bottom face, and
  each current probe's box is grown to enclose the slab's whole cross-section (its edges between mesh lines, in the
  dielectric below and the air above and beside), so the probe integrates H around all of the strip's current.
- Zdiff = Z_odd(strip 1) + Z_odd(strip 2).

Prints {"openems", "csxcad", "case", "zdiff", "z_odd": [..], "eps_eff": [..], "cells", "seconds"} as the last line.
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


def _thirds(lo, hi, r):
    """The thirds rule (openEMS manual): a metal edge gets a line r/3 inside and 2r/3 outside."""
    return [lo - 2 * r / 3, lo + r / 3, hi - r / 3, hi + 2 * r / 3]


def run(c, sim_dir):
    h, er, w, s, g, t = c["h"], c["er"], c["w"], c["s"], c.get("g"), c.get("t", 0.0)
    fmax = c["fmax"]
    unit = 1e-3
    lam_min = C0 / fmax / np.sqrt(er) / unit
    res_max = lam_min / 25
    r = min(w / c.get("res_w", 16), s / 4)
    if g is not None:
        r = min(r, g / 4)
    if t > 0:
        r = min(r, t)
    strips = [(s / 2, s / 2 + w), (-s / 2 - w, -s / 2)]
    span = s / 2 + w
    ground = span + g + 2 * h if g is not None else span
    side = ground + 20 * h
    top = 20 * h
    length = max(20 * h, 3 * w, 0.6 * lam_min)

    # The run stops when its energy has fallen 50 dB, or 40 dB with side ground: the plate between the side ground and
    # the backing plane rings down slowly, and the impedance at f_eval has settled long before (the 0.3/0.15/0.2 mm row
    # reads the same at both).
    end = c.get("end", 1e-5 if g is None else 1e-4)
    fdtd = openEMS(EndCriteria=end, NrTS=400000)
    fdtd.SetGaussExcite(fmax / 2, fmax / 2)
    fdtd.SetBoundaryCond(["MUR", "MUR", "PML_8", "PML_8", "PEC", "MUR"])
    csx = ContinuousStructure()
    fdtd.SetCSX(csx)
    mesh = csx.GetGrid()
    mesh.SetDeltaUnit(unit)

    xs = []
    for lo, hi in strips:
        xs += _thirds(lo, hi, r)
        xs += list(np.linspace(lo + r / 3, hi - r / 3, max(2, int(round((hi - lo) / r)))))
    xs += list(np.linspace(-s / 2 + 2 * r / 3, s / 2 - 2 * r / 3, max(2, int(round(s / r)) - 1)))
    if g is not None:
        e = span + g
        xs += [e - 2 * r / 3, e + r / 3, -e + 2 * r / 3, -e - r / 3]
        xs += list(np.linspace(span + 2 * r / 3, span + g - 2 * r / 3, max(2, int(round(g / r)) - 1)))
        xs += list(np.linspace(-span - g + 2 * r / 3, -span - 2 * r / 3, max(2, int(round(g / r)) - 1)))
    mesh.AddLine("x", xs)
    mesh.SmoothMeshLines("x", r * 1.5, 1.3)
    # the via fences and the model's lateral faces join the graded mesh, not the fine one
    mesh.AddLine("x", [-side, side] + ([ground, -ground] if g is not None else []))
    mesh.SmoothMeshLines("x", res_max, 1.3)

    y0, y1 = -length / 2, length / 2
    mesh.AddLine("y", [y0, y1])
    mesh.SmoothMeshLines("y", min(res_max, length / 40), 1.3)

    # z: graded from the copper down into the substrate and up into the air (the field gathers at the strips), a line
    # every r/2 within 2 r of the surface; with copper, the slab's faces on lines and a line a third of a cell beyond
    # each, so a current probe's box edges fall between lines, in the dielectric and the air.
    zs = [0.0, h] + [h - k * r / 2 for k in range(1, 5)]
    if t > 0:
        zs += [h + t / 2, h + t, h + t + r / 3, h + t + r]
    mesh.AddLine("z", zs)
    mesh.SmoothMeshLines("z", min(h / 6, res_max), 1.3)
    mesh.AddLine("z", [h + t + top])
    mesh.SmoothMeshLines("z", res_max, 1.3)

    sub = csx.AddMaterial("substrate", epsilon=er)
    sub.AddBox([-side, y0, 0], [side, y1, h], priority=0)

    if g is not None:
        gnd = csx.AddMetal("side_ground")
        for lo, hi in ((span + g, ground), (-ground, -span - g)):
            gnd.AddBox([lo, y0, h], [hi, y1, h + t], priority=10)
        for x in (ground, -ground):
            gnd.AddBox([x, y0, 0], [x, y1, h + t], priority=10)

    ports = []
    feed_shift = 0.1 * length
    meas_shift = 0.45 * length
    e_x, e_z = r / 2, r / 6
    for n, ((lo, hi), ex) in enumerate(zip(strips, [1, -1]), 1):
        metal = csx.AddMetal(f"strip{n}")
        if t > 0:
            metal.AddBox([lo, y0, h], [hi, y1, h + t], priority=10)
        port = fdtd.AddMSLPort(n, metal, [lo, y0, h], [hi, y1, 0], "y", "z", excite=ex,
                               FeedShift=feed_shift, MeasPlaneShift=meas_shift, Feed_R=50, priority=10)
        if t > 0:
            for prop in port.port_props:
                if prop.GetName().startswith("port_it"):
                    prim = prop.GetPrimitive(0)
                    a, b = list(prim.GetStart()), list(prim.GetStop())
                    a[0], b[0] = min(a[0], b[0]) - e_x, max(a[0], b[0]) + e_x
                    a[2], b[2] = h - e_z, h + t + e_z
                    prim.SetStart(a)
                    prim.SetStop(b)
        ports.append(port)

    cells = int(np.prod([len(mesh.GetLines(d)) for d in "xyz"]))
    t0 = time.perf_counter()
    fdtd.Run(sim_dir, cleanup=True, verbose=0, exact_endcriteria=True)
    run_s = time.perf_counter() - t0

    f = np.array([c["f_eval"]], dtype=float)
    z_odd, eps = [], []
    for p in ports:
        p.CalcPort(sim_dir, f)
        z_odd.append(float(np.real(np.asarray(p.Z_ref))[0]))
        eps.append(float((np.real(p.beta)[0] * C0 / (2 * np.pi * f[0])) ** 2))
    return {"zdiff": z_odd[0] + z_odd[1], "z_odd": z_odd, "eps_eff": eps, "end": end}, cells, run_s


def main() -> int:
    case = json.loads(sys.argv[1])
    sim_dir = os.path.abspath(sys.argv[2])
    t0 = time.perf_counter()
    res, cells, run_s = run(case, sim_dir)
    oems, csx = _versions()
    print(json.dumps({"openems": oems, "csxcad": csx, "case": case, **res, "cells": cells,
                      "seconds_fdtd": run_s, "seconds": time.perf_counter() - t0}))
    return 0


if __name__ == "__main__":
    sys.exit(main())

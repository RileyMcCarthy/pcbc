"""Run in padne's own interpreter (GPL-3, never imported into pcbc's process: docs/direction.md §0.4b). Two modes,
each printing one JSON object.

    $PCBC_PADNE/bin/python -I padne_driver.py kicad PROJECT.kicad_pro PROBES_JSON
    $PCBC_PADNE/bin/python -I padne_driver.py sheet SPEC_JSON

kicad: padne's own path (pcbnew loads the board, the schematic's `!padne` directives wire the sources). Prints the
potential at each probe point on F.Cu, or {"skip": why} when pcbnew cannot be imported in this interpreter.

sheet: padne's mesher and solver on a polygon given directly (no KiCad), as padne's own tests build problems.
SPEC_JSON: {"polygon": [[x, y], ...] (mm), "pins_a": [[x, y], ...], "pins_b": [...], "amps": I,
            "conductance": sheet conductance in S (sigma * t, S/mm * mm), "probes": [[x, y], ...],
            "max_size": mm (optional)}
The pins of each side are tied together by 0 V sources (an equipotential contact: padne's own sheet-resistance test
pins an edge the same way) and a current source drives `amps` from side a to side b. A single pin per side is a
point contact. Prints {"v_a", "v_b", "probes": [V...], "vertices", "seconds"}.
"""

import json
import sys
import time
from importlib.metadata import version
from pathlib import Path


def potential_at(solution, layer_index: int, x: float, y: float) -> float:
    """Linear interpolation of the solved potential in the triangle containing (x, y)."""
    ls = solution.layer_solutions[layer_index]
    for msh, values in zip(ls.meshes, ls.potentials):
        for face in msh.faces:
            if face.is_boundary:
                continue
            vs = list(face.vertices)
            (x1, y1), (x2, y2), (x3, y3) = [(v.p.x, v.p.y) for v in vs]
            det = (y2 - y3) * (x1 - x3) + (x3 - x2) * (y1 - y3)
            if det == 0:
                continue
            l1 = ((y2 - y3) * (x - x3) + (x3 - x2) * (y - y3)) / det
            l2 = ((y3 - y1) * (x - x3) + (x1 - x3) * (y - y3)) / det
            l3 = 1.0 - l1 - l2
            if min(l1, l2, l3) >= -1e-9:
                return l1 * values[vs[0]] + l2 * values[vs[1]] + l3 * values[vs[2]]
    raise ValueError(f"no triangle of layer {layer_index} contains ({x}, {y})")


def n_vertices(solution) -> int:
    return sum(len(m.vertices) for ls in solution.layer_solutions for m in ls.meshes)


def kicad(project: str, probes_json: str) -> dict:
    import contextlib

    try:
        # padne finds pcbnew itself (a direct import, then kigadgets' search of the KiCad install); kigadgets prints
        # its diagnosis on stdout, which is kept off this driver's JSON.
        with contextlib.redirect_stdout(sys.stderr):
            from padne import kicad as pk, solver
        if getattr(pk, "pcbnew", None) is None:
            raise ImportError("padne.kicad found no pcbnew")
    except Exception as e:  # ImportError, a dlopen failure of KiCad's _pcbnew, or padne's AttributeError on None
        return {"skip": f"padne cannot load KiCad boards here: pcbnew is not importable by {sys.executable} "
                        f"(Python {sys.version.split()[0]}): {type(e).__name__}: {str(e).splitlines()[0][:160]}"}
    probes = json.loads(probes_json)
    t0 = time.perf_counter()
    prob = pk.load_kicad_project(Path(project))
    t1 = time.perf_counter()
    sol = solver.solve(prob)
    t2 = time.perf_counter()
    li = next(i for i, layer in enumerate(prob.layers) if layer.name == "F.Cu")
    return {
        "padne": version("padne"),
        "conductance": prob.layers[li].conductance,
        "probes": [potential_at(sol, li, x, y) for x, y in probes],
        "vertices": n_vertices(sol),
        "seconds_load": t1 - t0,
        "seconds_solve": t2 - t1,
    }


def sheet(spec_json: str) -> dict:
    import shapely.geometry
    from padne import mesh, problem, solver

    spec = json.loads(spec_json)
    layer = problem.Layer(
        shape=shapely.geometry.MultiPolygon([shapely.geometry.Polygon(spec["polygon"])]),
        name="F.Cu",
        conductance=spec["conductance"],
    )

    def contact(points):
        conns = [problem.Connection(layer=layer, point=shapely.geometry.Point(p)) for p in points]
        shorts = [problem.VoltageSource(p=a.node_id, n=b.node_id, voltage=0.0) for a, b in zip(conns, conns[1:])]
        return conns, shorts

    ca, sa = contact(spec["pins_a"])
    cb, sb = contact(spec["pins_b"])
    # padne's CurrentSource draws `current` out of the copper at f and returns it at t.
    src = problem.CurrentSource(f=cb[0].node_id, t=ca[0].node_id, current=spec["amps"])
    net = problem.Network(connections=ca + cb, elements=sa + sb + [src])
    cfg = mesh.Mesher.Config(maximum_size=spec["max_size"]) if spec.get("max_size") else None
    t0 = time.perf_counter()
    sol = solver.solve(problem.Problem(layers=[layer], networks=[net]), mesher_config=cfg)
    t1 = time.perf_counter()
    (xa, ya), (xb, yb) = spec["pins_a"][0], spec["pins_b"][0]
    return {
        "padne": version("padne"),
        "v_a": potential_at(sol, 0, xa, ya),
        "v_b": potential_at(sol, 0, xb, yb),
        "probes": [potential_at(sol, 0, x, y) for x, y in spec.get("probes", [])],
        "vertices": n_vertices(sol),
        "relative_residual": sol.solver_info.relative_residual,
        "seconds": t1 - t0,
    }


def main() -> int:
    mode = sys.argv[1]
    out = kicad(sys.argv[2], sys.argv[3]) if mode == "kicad" else sheet(sys.argv[2])
    print(json.dumps(out))
    return 0


if __name__ == "__main__":
    sys.exit(main())

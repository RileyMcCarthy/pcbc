"""Run in KiPI's own interpreter (GPL-3, never imported into pcbc's process: docs/direction.md §0.4b): read a
`.kicad_pcb` with KiPI's file reader (no KiCad), give it one ideal source and one load, solve DC, print JSON.

    $PCBC_KIPI/bin/python -I kipi_driver.py BOARD.kicad_pcb SETUP_JSON

SETUP_JSON: {"source": [ref, net, pad], "load": [ref, net, pad], "volts": V, "amps": I, "rho_ohm_mm": rho,
             "max_edge_mm": h (optional)}
Prints {"kipi": version, "v_load": V at the load's pad, "amps": I, "drop": V - v_load, "copper_mm": {layer: t},
        "seconds": solve time, "warnings": [...]}.
"""

import json
import sys
import time


def main() -> int:
    board, spec = sys.argv[1], json.loads(sys.argv[2])
    import kipi
    from kipi.dc.pi.model import PISetup
    from kipi.dc.pi.tree import solve_tree
    from kipi.sources.kicad_pcb.reader import read_board

    t0 = time.perf_counter()
    snap = read_board(board)
    t_read = time.perf_counter() - t0
    src, load = spec["source"], spec["load"]
    settings = {"rho_ohm_mm": spec["rho_ohm_mm"]}
    if spec.get("max_edge_mm"):
        settings["max_edge_mm"] = spec["max_edge_mm"]
    setup = PISetup.from_dict({
        "vrms": [{"name": src[0], "output": {"ref": src[0], "net": src[1], "pins": [src[2]]},
                  "voltage": spec["volts"], "kind": "source"}],
        "loads": [{"name": load[0], "supply": {"ref": load[0], "net": load[1], "pins": [load[2]]},
                   "current": spec["amps"]}],
        "settings": settings,
    })
    t1 = time.perf_counter()
    tree = solve_tree(snap, setup)
    t_solve = time.perf_counter() - t1
    rep = next(x for x in tree.loads if x.name == load[0])
    groups = list(tree.groups.values())
    out = {
        "kipi": kipi.__version__,
        "v_load": rep.v_supply,
        "amps": rep.current,
        "drop": spec["volts"] - rep.v_supply,
        "copper_mm": {c.name: c.thickness_mm for c in snap.stackup.copper},
        "converged": all(g.converged for g in groups),
        "energy_balance_error": max(g.result.fields.summary["energy_balance_error"] for g in groups),
        "seconds_read": t_read,
        "seconds_solve": t_solve,
        "warnings": list(tree.warnings),
        "assumed": [str(a) for a in getattr(snap, "assumed", [])],
    }
    print(json.dumps(out))
    return 0


if __name__ == "__main__":
    sys.exit(main())

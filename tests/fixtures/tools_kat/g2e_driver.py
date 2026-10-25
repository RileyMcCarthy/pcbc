"""Run in gerber2ems's interpreter (the openEMS venv) after `gerber2ems -a` in WORK: read back the line impedance that
openEMS measured at gerber2ems's own MSL ports, and gerber2ems's reported port impedance.

    $PCBC_OPENEMS_PY -I g2e_driver.py WORK

gerber2ems post-processes through placeholder MSL ports (its `add_virtual_ports`) whose probe spacing is not the real
one; openEMS's Z_ref = sqrt(V dV / (I dI)) depends only on the ratio of the two differences (the current probes sit
midway between the voltage probes), so it is the real line impedance, while beta from them is not used. The impedance
gerber2ems itself reports is 50 (1 + S11) / (1 - S11) with S11 referred to that measured line impedance.

Prints {"gerber2ems": version, "openems": version, "f_eval": Hz, "z_port": ohm, "z_port2": ohm,
        "z_reported_mean": ohm, "cells": n} as the last stdout line.
"""

import json
import os
import sys
from importlib.metadata import version
from pathlib import Path

import numpy as np

F_EVAL = 1e9  # f h = 0.2 GHz mm: static


def main() -> int:
    work = Path(sys.argv[1]).resolve()
    os.chdir(work)
    sys.argv = ["gerber2ems", "-p"]  # only to build gerber2ems's own config object from WORK/simulation.json
    from gerber2ems.config import Config
    from gerber2ems.main import parse_arguments

    Config.load(parse_arguments())
    from gerber2ems.constants import GEOMETRY_FILE, RESULTS_DIR, SIMULATION_DIR
    from gerber2ems.simulation import Simulation

    sim = Simulation(GEOMETRY_FILE)
    cells = int(np.prod([len(sim.grid.GetLines(d)) for d in "xyz"]))
    sim.add_virtual_ports()
    f = np.array([F_EVAL])
    z = []
    for port in sim.ports:
        port.CalcPort(str(SIMULATION_DIR / "0"), f)
        z.append(float(np.real(np.atleast_1d(port.Z_ref)[0])))
    data = np.loadtxt(RESULTS_DIR / "Port_0_data.csv", delimiter=",", skiprows=1)
    with open(RESULTS_DIR / "Port_0_data.csv") as fh:
        header = [h.strip() for h in fh.readline().split(",")]
    zcol = header.index("|Z0| [Ohm]")
    print(json.dumps({"gerber2ems": version("gerber2ems"), "openems": version("openEMS"), "f_eval": F_EVAL,
                      "z_port": z[0], "z_port2": z[1], "z_reported_mean": float(np.mean(data[:, zcol])),
                      "z_reported_min": float(np.min(data[:, zcol])), "z_reported_max": float(np.max(data[:, zcol])),
                      "cells": cells}))
    return 0


if __name__ == "__main__":
    sys.exit(main())

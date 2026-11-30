#!/usr/bin/env python3
"""Record which net names ngspice reads as its ground, node 0 (docs/rust-architecture.md §32.4): `spec init` states a
net `Ground` exactly when ngspice would solve a circuit referred to it. KiCad's SPICE export writes a net's name as it
stands, so the name is the node ngspice reads.

usage: record.py <run directory>

For each name below, a 12 V source and two 1 kOhm resistors are referred to a node of that name and solved by ngspice in
batch mode (`ngspice -b`). ngspice answers v(mid) = 6 V when it reads the name as node 0, and finds no operating point
(a singular matrix: nothing ties the circuit to ground) when it does not. `ground.txt` records, per name, the version
line ngspice printed and its answer, one line each: `NAME<TAB>solved` or `NAME<TAB>singular`; the decks and ngspice's
full output stay in the run directory.
"""
import os
import re
import shutil
import subprocess
import sys

NAMES = ["0", "GND", "gnd", "Gnd", "gNd", "/GND", "AGND", "GND1", "GNDA", "00"]
HERE = os.path.dirname(os.path.abspath(__file__))
DECK = """* is {name} node 0
V1 VIN {name} 12
R1 VIN MID 1k
R2 MID {name} 1k
.control
op
print v(mid)
.endc
.end
"""

if __name__ == "__main__":
    run = os.path.abspath(sys.argv[1])
    os.makedirs(run, exist_ok=True)
    ngspice = shutil.which("ngspice")
    version = subprocess.run([ngspice, "--version"], capture_output=True, text=True).stdout
    version = re.search(r"ngspice-\d+[^\n]*", version).group(0).strip()
    lines = [f"# {version}, ngspice -b; written by record.py"]
    for i, name in enumerate(NAMES):
        deck = os.path.join(run, f"deck{i}.cir")
        with open(deck, "w") as f:
            f.write(DECK.format(name=name))
        out = subprocess.run([ngspice, "-b", deck], capture_output=True, text=True)
        text = out.stdout + out.stderr
        with open(os.path.join(run, f"deck{i}.out"), "w") as f:
            f.write(text)
        m = re.search(r"^v\(mid\) = ([-+0-9.e]+)$", text, re.M)
        if m and abs(float(m.group(1)) - 6.0) < 1e-9:
            answer = "solved"
        elif re.search(r"singular matrix", text, re.I):
            answer = "singular"
        else:
            sys.exit(f"{name}: neither solved nor singular:\n{text}")
        lines.append(f"{name}\t{answer}")
        print(f"{name}: {answer}")
    with open(os.path.join(HERE, "ground.txt"), "w") as f:
        f.write("\n".join(lines) + "\n")

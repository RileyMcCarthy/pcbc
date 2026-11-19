#!/usr/bin/env python3
"""Record KiCad's netlist of every sheet the schematic reader is held to (docs/rust-architecture.md §32.17): the
known-answer sheets (`kat/<name>/kicad.net`), the independent check's probe sheets (`probes/<name>/kicad.net`), the real
projects (`projects/<name>/kicad.net`) and the h2h corpus's twelve projects (`corpus/<circuit>-<arm>.net`; the corpus
itself is pinned by its MANIFEST and is not written to). Every recording is kicad-cli 10.0.6's: a run of another
version is refused, since its rules differ (10.99 joins a pin end on a wire's interior, for one).

usage: record.py <run directory> [name …]   (the names given, else every one)

Each project is copied into the run directory and exported there by `kicad-cli sch export netlist --format kicadsexpr`,
as the arbiter runs KiCad: the environment cleared, HOME and KICAD_CONFIG_HOME inside the run directory, so no user
library or setting reaches the answer. The netlist is kept as KiCad wrote it, but for two lines that name the run and not
the sheet: the design's `(source …)`, cut to the root sheet's file name, and its `(date …)`, emptied.
"""
import os
import re
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.normpath(os.path.join(HERE, "..", "..", "corpus", "h2h-2026-11"))
KICAD_CLI = os.environ.get("PCBC_KICAD_CLI") or shutil.which("kicad-cli")


def root_sheet(d):
    pros = [f for f in os.listdir(d) if f.endswith(".kicad_pro")]
    assert len(pros) == 1, f"{d}: {pros}"
    return pros[0][: -len(".kicad_pro")] + ".kicad_sch"


def cases():
    for name in sorted(os.listdir(os.path.join(HERE, "kat"))):
        d = os.path.join(HERE, "kat", name)
        yield name, d, os.path.join(d, "kicad.net")
    for name in sorted(os.listdir(os.path.join(HERE, "probes"))):
        d = os.path.join(HERE, "probes", name)
        yield name, d, os.path.join(d, "kicad.net")
    for name in sorted(os.listdir(os.path.join(HERE, "projects"))):
        d = os.path.join(HERE, "projects", name)
        yield name, d, os.path.join(d, "kicad.net")
    for circuit in ("buck", "c3_usb"):
        for arm in sorted(os.listdir(os.path.join(CORPUS, circuit))):
            d = os.path.join(CORPUS, circuit, arm)
            if os.path.isdir(d):
                yield f"{circuit}-{arm}", d, os.path.join(HERE, "corpus", f"{circuit}-{arm}.net")


def record(run, name, src, dest):
    work = os.path.join(run, name)
    shutil.rmtree(work, ignore_errors=True)
    shutil.copytree(src, os.path.join(work, "p"), ignore=shutil.ignore_patterns("kicad.net", "*.kicad_pcb", "*.kicad_prl"))
    for d in ("home", "cfg", "tmp"):
        os.makedirs(os.path.join(work, d))
    env = {"PATH": "/usr/bin:/bin", "HOME": os.path.join(work, "home"), "KICAD_CONFIG_HOME": os.path.join(work, "cfg"),
           "TMPDIR": os.path.join(work, "tmp")}
    sheet = root_sheet(src)
    out = subprocess.run([KICAD_CLI, "sch", "export", "netlist", "--format", "kicadsexpr", "-o", "kicad.net", sheet],
                         cwd=os.path.join(work, "p"), env=env, capture_output=True, text=True)
    net = os.path.join(work, "p", "kicad.net")
    if out.returncode != 0 or not os.path.exists(net):
        sys.exit(f"{name}: kicad-cli failed ({out.returncode}): {out.stderr}")
    text = open(net).read()
    if '(tool "Eeschema 10.0.6")' not in text:
        sys.exit(f"{name}: not kicad-cli 10.0.6's netlist: {re.search(r'[(]tool [^)]*[)]', text).group(0)}")
    text, n = re.subn(r'^(\t\t\(source )"[^"]*"\)$', lambda m: f'{m.group(1)}"{sheet}")', text, count=1, flags=re.M)
    assert n == 1, f"{name}: no (source …) line"
    text, n = re.subn(r'^(\t\t\(date )"[^"]*"\)$', r'\1"")', text, count=1, flags=re.M)
    assert n == 1, f"{name}: no (date …) line"
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(dest, "w") as f:
        f.write(text)
    nets = len(re.findall(r"^\t\t\(net$", text, re.M))
    print(f"{name}: {nets} nets; {out.stderr.strip()}")


if __name__ == "__main__":
    run = os.path.abspath(sys.argv[1])
    names = set(sys.argv[2:])
    os.makedirs(run, exist_ok=True)
    for case in cases():
        if not names or case[0] in names:
            record(run, *case)

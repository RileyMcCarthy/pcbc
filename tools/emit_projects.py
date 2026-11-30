#!/usr/bin/env python3
"""Emit and assemble the KiCad projects of stage S0 (docs/rust-architecture.md §32.11.1, §32.11.2, §32.18): each
example's project (sheet, board, project file, symbol and footprint libraries and their tables) and the gate's two
given circuits (the same without a board), from the board.star files by `pcbc sch` and `pcbc place`.

    python3 -I tools/emit_projects.py --pcbc <pcbc binary> [--work <dir>]

Each board.star is drawn and placed in a copy under --work (nothing is written beside the sources but the projects),
with KiCad judging (the stages' netlist, ERC and parity checks); a stage that ends with an error stops the run. The
projects are then assembled under the stem their sheet is named for:

- `<b>.kicad_sch` is the stage's `schematic.kicad_sch`, its symbols' instances under the project `<b>`;
  `<b>.kicad_sym` its `pcbc.kicad_sym`; `<b>.pretty/` holds the footprints of the sheet stage's `pcbc.pretty/` and of the place stage's (the board's, its fiducials' among them),
  one file per name; the tables keep the nickname `pcbc` the sheet and the board name, on `${KIPRJMOD}`;
- `<b>.kicad_pcb` is the placed `layout.kicad_pcb`, its footprints' `sheetfile` the project's sheet; `<b>.kicad_pro`
  is the placed `layout.kicad_pro` (the sheet's own project file for a given circuit), named for its stem;
- the placer's `layout.kicad_dru` is not kept: `pcbc compile --write-rules` writes a project's rules.

It goes with pcbc-sch at stage M8 (§32.14).
"""
import argparse
import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXAMPLES = ["blinky", "buck", "c3_usb", "node"]
CORPUS = os.path.join(ROOT, "tests", "corpus", "h2h-2026-11")
# The gate's circuits (§32.11.2): the stem their projects are named for, and the board.star each is emitted from.
GIVEN = {"buck": "buck.gate.star", "c3_usb": "c3_usb.gate.star"}


def stage(pcbc, verb, board):
    p = subprocess.run([pcbc, verb, os.path.basename(board), "--json"], cwd=os.path.dirname(board), capture_output=True, text=True)
    doc = json.loads(p.stdout)
    errors = [f"[{f['code']}] {f['message']}" for f in doc["facts"] if f["severity"] == "error"]
    if p.returncode != 0 or errors:
        sys.exit(f"pcbc {verb} {board}: exit {p.returncode}\n" + "\n".join(errors))
    return doc


def table(kind, stem, uri):
    head = "sym_lib_table" if kind == "sym" else "fp_lib_table"
    return f'({head}\n\t(version 7)\n\t(lib (name "pcbc") (type "KiCad") (uri "${{KIPRJMOD}}/{uri}") (options "") (descr "{stem}: every {"symbol" if kind == "sym" else "footprint"} the project uses"))\n)\n'


def project_file(text, stem):
    doc = json.loads(text)
    doc.setdefault("meta", {})["filename"] = f"{stem}.kicad_pro"
    return json.dumps(doc, indent=2) + "\n"


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


def read(path):
    with open(path) as f:
        return f.read()


def assemble(sheet_dir, dest, stem, placed_dir=None):
    """The project `stem` in `dest`, from the sheet stage's files in `sheet_dir` and the place stage's in `placed_dir`."""
    for old in glob.glob(os.path.join(dest, f"{stem}.kicad_*")) + [os.path.join(dest, "sym-lib-table"), os.path.join(dest, "fp-lib-table")]:
        if os.path.isfile(old):
            os.remove(old)
    shutil.rmtree(os.path.join(dest, f"{stem}.pretty"), ignore_errors=True)
    sheet = read(os.path.join(sheet_dir, "schematic.kicad_sch"))
    instance = '\t\t\t(project "schematic"\n'
    if sheet.count("\t(symbol\n") != sheet.count(instance):
        sys.exit(f"{sheet_dir}: a symbol of the sheet has no instance under the stage's project")
    write(os.path.join(dest, f"{stem}.kicad_sch"), sheet.replace(instance, f'\t\t\t(project "{stem}"\n'))
    write(os.path.join(dest, f"{stem}.kicad_sym"), read(os.path.join(sheet_dir, "pcbc.kicad_sym")))
    footprints = {}
    for lib in [sheet_dir] + ([placed_dir] if placed_dir else []):
        for f in sorted(glob.glob(os.path.join(lib, "pcbc.pretty", "*.kicad_mod"))):
            name, text = os.path.basename(f), read(f)
            if footprints.setdefault(name, text) != text:
                sys.exit(f"{f}: differs from the sheet stage's {name}")
    for name, text in sorted(footprints.items()):
        write(os.path.join(dest, f"{stem}.pretty", name), text)
    write(os.path.join(dest, "sym-lib-table"), table("sym", stem, f"{stem}.kicad_sym"))
    write(os.path.join(dest, "fp-lib-table"), table("fp", stem, f"{stem}.pretty"))
    if placed_dir is None:
        write(os.path.join(dest, f"{stem}.kicad_pro"), project_file(read(os.path.join(sheet_dir, "schematic.kicad_pro")), stem))
        return
    board = read(os.path.join(placed_dir, "layout.kicad_pcb"))
    old = '(sheetfile "layout.kicad_sch")'
    if old not in board:
        sys.exit(f"{placed_dir}: no footprint names the stage's sheet")
    write(os.path.join(dest, f"{stem}.kicad_pcb"), board.replace(old, f'(sheetfile "{stem}.kicad_sch")'))
    write(os.path.join(dest, f"{stem}.kicad_pro"), project_file(read(os.path.join(placed_dir, "layout.kicad_pro")), stem))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--pcbc", required=True)
    ap.add_argument("--work")
    a = ap.parse_args()
    pcbc = os.path.abspath(a.pcbc)
    work = os.path.abspath(a.work) if a.work else tempfile.mkdtemp(prefix="pcbc-emit-")
    for b in EXAMPLES:
        src = os.path.join(ROOT, "examples", b)
        copy = os.path.join(work, "examples", b)
        shutil.rmtree(copy, ignore_errors=True)
        shutil.copytree(src, copy, ignore=shutil.ignore_patterns("layout", "golden", f"{b}.kicad_*", f"{b}.pretty", "*-lib-table"))
        board = os.path.join(copy, f"{b}.star")
        stage(pcbc, "sch", board)
        stage(pcbc, "place", board)
        out = os.path.join(copy, "layout", b)
        assemble(out, src, b, os.path.join(out, "placed"))
        print(f"examples/{b}: assembled")
    for c, star in GIVEN.items():
        copy = os.path.join(work, "given", c)
        shutil.rmtree(copy, ignore_errors=True)
        os.makedirs(copy)
        for f in glob.glob(os.path.join(CORPUS, "*.star")):
            shutil.copy(f, copy)
        shutil.copytree(os.path.join(CORPUS, "components"), os.path.join(copy, "components"))
        board = os.path.join(copy, f"{c}.star")
        shutil.copy(os.path.join(CORPUS, star), board)
        stage(pcbc, "sch", board)
        dest = os.path.join(CORPUS, "given", c)
        os.makedirs(dest, exist_ok=True)
        assemble(os.path.join(copy, "layout", c), dest, c)
        print(f"given/{c}: assembled from {star}")
    print(f"work: {work}")


if __name__ == "__main__":
    main()

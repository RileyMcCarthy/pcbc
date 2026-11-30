# SPDX-License-Identifier: GPL-3.0-or-later
"""Makes the owner's checklist projects (CHECKLIST.md) in a scratch directory: a copy of buck kicad-r1 and a copy of
the owner's MaD_Edge (the original read only), each with its physics file, buck's with a DRC exclusion seeded on a
marker KiCad's DRC gives the board, as the live tests make it (MaD_Edge holds none, so Verify physics runs KiCad's DRC
task on it: on a board with exclusions it does not, §34.6 step 4); and `flat`, buck kicad-r1 with appendix A.2 as its
physics file, as the window's live tests make it. The buck sheets are saved by the pinned KiCad, so they open with no edits
(`server.save_sheet`). Needs kicad-cli and pcbc; run it under heavy.py with PCBC_LIVE=1. Usage: prepare.py <directory>"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import server  # noqa: E402
import test_live  # noqa: E402


def flat(into):
    """`into/flat/buck`: buck kicad-r1 with appendix A.2, its sheet saved by the pinned KiCad."""
    d = server.copy_flat(os.path.join(into, "flat"))
    server.save_sheet(d, "buck")
    return d


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    why = server.available()
    if why:
        sys.exit(why)
    into = os.path.abspath(sys.argv[1])
    os.makedirs(into, exist_ok=True)
    for name in ("buck", "MaD_Edge", "flat"):
        if os.path.exists(os.path.join(into, name)):
            sys.exit(f"{os.path.join(into, name)} exists: remove it first")
    for stem in ("buck", "MaD_Edge"):
        d = test_live.project(stem, into)
        if stem == "buck":
            test_live.seed_exclusion(d, stem)
            server.save_sheet(d, stem)
        print(d)
    print(flat(into))


if __name__ == "__main__":
    main()

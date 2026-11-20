# SPDX-License-Identifier: GPL-3.0-or-later
"""Makes the owner's checklist projects (CHECKLIST.md) in a scratch directory: a copy of buck kicad-r1 and a copy of
the owner's MaD_Edge (the original read only), each with its physics file and a DRC exclusion seeded on a marker
KiCad's DRC gives the board, as the live tests make them. Needs kicad-cli and pcbc; run it under heavy.py with
PCBC_LIVE=1. Usage: prepare.py <directory>"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import server  # noqa: E402
import test_live  # noqa: E402


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    why = server.available()
    if why:
        sys.exit(why)
    into = os.path.abspath(sys.argv[1])
    os.makedirs(into, exist_ok=True)
    for stem in ("buck", "MaD_Edge"):
        if os.path.exists(os.path.join(into, stem)):
            sys.exit(f"{os.path.join(into, stem)} exists: remove it first")
        d = test_live.project(stem, into)
        test_live.seed_exclusion(d, stem)
        print(d)


if __name__ == "__main__":
    main()

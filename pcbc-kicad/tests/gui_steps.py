# SPDX-License-Identifier: GPL-3.0-or-later
"""The API halves of CHECKLIST.md's GUI steps, against the KiCad GUI the owner runs (its socket, `/tmp/kicad/api.sock`
unless given). Each refuses unless the board open in the PCB editor stands under the checklist's directory, so it
never acts on one of the owner's own projects. It makes no commit and saves nothing.

  gui_steps.py <checklist dir> state            the open board, its modified state and its board rules' exclusions
  gui_steps.py <checklist dir> push-exclusion   one exclusion through SetBoardDesignRules (on the first marker of a
                                                DRC task), for step 14: does the DRC dialog keep it?
  gui_steps.py <checklist dir> exclusions       the exclusions KiCad holds now
  gui_steps.py <checklist dir> selection pcb|sch  each item selected in that editor (its API type), and the scope the
                                                physics window takes from them, for step 16
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import actions  # noqa: E402
import flows  # noqa: E402
import shim  # noqa: E402
from kiapi.client import Client  # noqa: E402


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    root, step = os.path.realpath(sys.argv[1]), sys.argv[2]
    if step == "selection":
        if len(sys.argv) != 4 or sys.argv[3] not in shim.EDITORS:
            sys.exit(__doc__)
        with Client() as c:
            path, _, doc = flows.editor_project(c, sys.argv[3])
            if not os.path.realpath(path).startswith(root + os.sep):
                sys.exit(f"REFUSED: the open project {path} is not under {root}")
            print(json.dumps({"types": [x["type"] for x in actions.selection(c, doc)], "scope": flows.selection_scope(c, sys.argv[3], doc)}, indent=1))
        return
    with Client(sys.argv[3] if len(sys.argv) == 4 else None) as c:
        path, stem, board = shim.project_of(actions.open_documents(c))
        if not os.path.realpath(path).startswith(root + os.sep):
            sys.exit(f"REFUSED: the open board's project {path} is not under {root}")
        if step == "state":
            print(json.dumps({"project": path, "board": board, "modified": actions.modified(c, board), "exclusions": actions.board_rules(c, board).get("exclusions", [])}, indent=1))
        elif step == "push-exclusion":
            drc = actions.run_drc(c, board)
            m = drc["violations"][0]
            rules = actions.board_rules(c, board)
            pushed = {"marker": {k: m[k] for k in ("error_type", "items", "marker_type", "position")}, "comment": "checklist step 14: pushed through the API"}
            rules.setdefault("exclusions", []).append(pushed)
            actions.set_board_rules(c, board, rules)
            print(json.dumps({"pushed": pushed, "exclusions_now": actions.board_rules(c, board).get("exclusions", [])}, indent=1))
        elif step == "exclusions":
            print(json.dumps(actions.board_rules(c, board).get("exclusions", []), indent=1))
        else:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()

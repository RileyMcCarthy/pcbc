# SPDX-License-Identifier: GPL-3.0-or-later
"""Records what `test_shim.py` reads (`fixtures/`), from the pinned KiCad and pcbc on a scratch copy of buck kicad-r1:
`GetOpenDocuments`, compile's `--write-rules` document, and with the project open `GetBoardDesignRules`,
`GetNetClasses`, the patterns of `GetNetClassAssignments` and `GetNetClassForNets` on the nets compile sizes; then pcbc's
live record (`pcbc verify --board … --fast`) and KiCad's DRC task result under the rules compile wrote; and what the
window's tests read (`record_window`). Run it by hand, under heavy.py, with PCBC_LIVE=1; it refuses another kicad-cli
than the pin's."""
import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import server  # noqa: E402


def record_window(work):
    """What the window's tests read, on buck kicad-r1 with appendix A.2 as its physics file: the board's pads, tracks
    and vias and the footprints of L1, U1 and C_OUT1 (`GetItems`), the schematic's netlist, global labels, wires and the
    symbols of L1 and U1, and `pcbc spec show` of the whole file after a Verify physics."""
    import actions
    import flows
    import shim

    d = server.copy_flat(os.path.join(work, "flat"))
    out = []
    with server.Server(d, "buck") as s:
        s.open("sch")
        s.open("pcb")
        board = actions.document("pcb", board_filename="buck.kicad_pcb")
        sheet = flows.sheet_doc(flows.sheet_open(s.client))
        out.append(("pads", actions.items(s.client, board, ["KOT_PCB_PAD"])))
        out.append(("tracks", actions.items(s.client, board, ["KOT_PCB_TRACE"])))
        out.append(("vias", actions.items(s.client, board, ["KOT_PCB_VIA"])))
        out.append(("footprints", [f for f in actions.items(s.client, board, ["KOT_PCB_FOOTPRINT"]) if shim.reference(f["item"].get("reference_field")) in ("L1", "U1", "C_OUT1")]))
        out.append(("netlist", actions.schematic_netlist(s.client, sheet)))
        out.append(("labels", actions.items(s.client, sheet, ["KOT_SCH_GLOBAL_LABEL"])))
        out.append(("wires", actions.items(s.client, sheet, ["KOT_SCH_LINE"])))
        out.append(("symbols", [x for x in actions.items(s.client, sheet, ["KOT_SCH_SYMBOL"]) if shim.reference(x["item"].get("reference_field")) in ("L1", "U1")]))
        fast_live(s.client, d)
    out.append(("show", flows.run_pcbc(shim.show_command(server.PCBC, d, shim.empty_scope()), "spec show")))
    return out


def fast_live(client, d):
    """The record the fixtures hold (`verify_live`, and the verdicts of `show`): pcbc's fast verify of the live board,
    as P2's Verify physics ran it when they were recorded. The window's Check is verify's full mode
    (docs/window-redesign.md decision 1); the fixtures stay as recorded, so the tests' hand-read values hold."""
    import actions
    import flows
    import shim

    path, stem, board = flows.window_board(client, d)
    flows.own_dir(path)
    flows.write_atomic(os.path.join(path, shim.live_board(stem)), actions.board_text(client, board))
    return flows.run_pcbc([server.PCBC, "verify", path, "--board", shim.live_board(stem), "--fast", "--record-dir", shim.LIVE_RECORD_DIR, "--json"], "verify")


def main():
    why = server.available()
    if why:
        sys.exit(why)
    version = server.kicad_version()
    if version != server.PIN:
        sys.exit(f"kicad-cli {version} is not the pin {server.PIN}")
    import actions
    import flows
    import shim

    out = os.path.join(HERE, "fixtures")
    os.makedirs(out, exist_ok=True)
    work = tempfile.mkdtemp(prefix="pcbc-kicad-record-")
    try:
        d = server.copy_arm("buck", "kicad-r1", work)
        with server.Server(d, "buck") as s:
            s.open_board()
            docs = actions.open_documents(s.client)
            path, stem, board = shim.project_of(docs)
            compiled = flows.run_pcbc(shim.compile_rules(server.PCBC, path), "compile")
            live = actions.board_rules(s.client, board)
            classes = actions.net_classes(s.client)
            patterns = actions.net_class_assignments(s.client, (path, stem)).get("pattern_assignments", [])
            effective = actions.net_classes_for_nets(s.client, shim.class_nets(compiled))
            flows.own_dir(path)
            flows.write_atomic(os.path.join(path, shim.live_board(stem)), actions.board_text(s.client, board))
            record = fast_live(s.client, path)
            drc = actions.run_drc(s.client, board)
        window = record_window(work)
        for name, value in [("open_documents", docs), ("verify_live", record), ("drc_result", drc), ("compile", compiled), ("board_rules", live),
                            ("net_classes", classes), ("patterns", patterns), ("effective", effective), *window]:
            text = json.dumps(value, indent=1, sort_keys=True).replace(work, "<work>")
            with open(os.path.join(out, f"buck_kicad_r1.{name}.json"), "w", encoding="utf-8") as f:
                f.write(text + "\n")
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()

# SPDX-License-Identifier: GPL-3.0-or-later
"""A minimal reproduction, for KiCad upstream, of the API's DRC task dropping a project's DRC exclusions
(docs/kicad-upstream/drc-task-exclusions.md). Headless, on a copy of the given project (the input is only read):

  1. one exclusion is added to the copy's .kicad_pro: a schematic-parity warning on the board's first footprint, the
     kind an owner excludes in the DRC dialog, which tests parity by default;
  2. `kicad-cli api-server` opens the copy's board; `GetBoardDesignRules` lists the exclusion;
  3. `StartDrcTask` with its defaults (no parity test), polled to the end;
  4. `GetBoardDesignRules` again: the exclusion is gone; `SaveDocument` writes a .kicad_pro without it;
  5. `SetBoardDesignRules` with the old list puts it back, and marks the board modified; the next `StartDrcTask`
     drops it again (its `RecordDRCExclusions` is the call the GUI makes at every save and close).

It uses only the API's messages, as protoc generates them from KiCad's own api/proto at 0ef63a79e8 (the plugin's
kiapi/gen), and the plugin's 100-line NNG client. Usage: upstream_drc_exclusions.py <project.kicad_pro> [kicad-cli]"""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from google.protobuf import json_format  # noqa: E402
from kiapi.client import PB, Client  # noqa: E402

types = PB["common.types.base_types_pb2"]
enums = PB["common.types.enums_pb2"]
project = PB["common.commands.project_commands_pb2"]
editor = PB["common.commands.editor_commands_pb2"]
base = PB["common.commands.base_commands_pb2"]
board_cmds = PB["board.board_commands_pb2"]
board_tasks = PB["board.board_tasks_pb2"]
tasks = PB["common.tasks_pb2"]
footprint_type = PB["board.board_types_pb2"].FootprintInstance


def main(pro, kicad_cli):
    work = tempfile.mkdtemp(prefix="drc-exclusions-")
    src = os.path.dirname(os.path.abspath(pro))
    d = os.path.join(work, os.path.basename(src))
    shutil.copytree(src, d, ignore=shutil.ignore_patterns("*-backups", ".pcbc", "~*.lck", ".history"))
    stem = os.path.splitext(os.path.basename(pro))[0]
    pro, pcb = os.path.join(d, f"{stem}.kicad_pro"), os.path.join(d, f"{stem}.kicad_pcb")
    sock = os.path.join(work, "api.sock")

    def serve():
        p = subprocess.Popen([kicad_cli, "api-server", "--socket", sock, pro], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        c = Client(sock, token="")
        for _ in range(300):
            try:
                c.call(base.Ping())
                break
            except Exception:
                c.close()
                time.sleep(0.1)
        c.call(project.OpenDocument(type=types.DOCTYPE_PCB, path=pcb))
        return p, c

    def stop(p, c):
        c.close()
        p.send_signal(signal.SIGTERM)
        p.wait(timeout=20)

    doc = types.DocumentSpecifier(type=types.DOCTYPE_PCB, board_filename=f"{stem}.kicad_pcb")

    def exclusions(c):
        return [json_format.MessageToDict(e, preserving_proto_field_name=True) for e in c.call(board_cmds.GetBoardDesignRules(board=doc)).rules.exclusions]

    def drc(c):
        token = c.call(board_tasks.StartDrcTask(board=doc)).token
        while tasks.TaskState.Name(c.call(tasks.GetTaskStatus(token=token)).state) == "TS_RUNNING":
            time.sleep(0.05)
        return c.call(board_tasks.GetDrcTaskResult(token=token))

    def on_disk():
        with open(pro, encoding="utf-8") as f:
            return json.load(f)["board"]["design_settings"].get("drc_exclusions", [])

    # 1. The first footprint, then the exclusion written into the copy's .kicad_pro.
    p, c = serve()
    any_fp = c.call(editor.GetItems(header=types.ItemHeader(document=doc), types=[enums.KOT_PCB_FOOTPRINT])).items[0]
    fp = footprint_type()
    any_fp.Unpack(fp)
    stop(p, c)
    with open(pro, encoding="utf-8") as f:
        j = json.load(f)
    seeded = {"comment": "owner: a parity warning excluded in the DRC dialog", "marker": {
        "error_type": "DRCET_SCHEMATIC_PARITY", "items": [{"value": fp.id.value}], "marker_type": "MT_DRC",
        "position": {"x_nm": str(fp.position.x_nm), "y_nm": str(fp.position.y_nm)}}}
    j["board"]["design_settings"]["drc_exclusions"] = [seeded]
    with open(pro, "w", encoding="utf-8") as f:
        json.dump(j, f, indent=2)

    p, c = serve()
    try:
        before = exclusions(c)
        print(f"2. loaded: {len(before)} exclusion(s) {[e['marker']['error_type'] for e in before]}")
        r = drc(c)
        print(f"3. StartDrcTask: {len(r.violations)} violation(s), excluded_count {r.excluded_count}")
        after = exclusions(c)
        print(f"4. after the task: {len(after)} exclusion(s)")
        c.call(project.SaveDocument(document=doc))
        print(f"   SaveDocument: .kicad_pro holds {len(on_disk())} exclusion(s)")
        rules = c.call(board_cmds.GetBoardDesignRules(board=doc)).rules
        rules.exclusions.extend(json_format.ParseDict(e, PB["board.board_rules_pb2"].DrcExclusion()) for e in before)
        c.call(board_cmds.SetBoardDesignRules(board=doc, rules=rules))
        state = editor.DocumentModifiedState.Name(c.call(editor.GetDocumentModifiedState(document=doc)).state)
        print(f"5. SetBoardDesignRules with the old list: {len(exclusions(c))} exclusion(s), board {state}")
        drc(c)
        print(f"   the next StartDrcTask: {len(exclusions(c))} exclusion(s)")
    finally:
        stop(p, c)
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli")

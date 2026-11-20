# SPDX-License-Identifier: GPL-3.0-or-later
"""P2's acceptance on the pinned KiCad, headless (§34.11.1 row P2): `kicad-cli api-server` on scratch copies of buck
kicad-r1 with appendix A.2 as its physics file (every field literal, so the window can write it) and of the owner's
MaD_Edge (copied; the original is read only), the plugin's session, flows and actions, and the release pcbc.
`GetSelection` and `FocusOnItems` are the GUI's (headless they answer AS_UNIMPLEMENTED, §34.15), so a selection is
stood in for by the same items `GetItems` serves, and a jump is held to the refusal the GUI does not give;
everything only the GUI can show is CHECKLIST.md's. These start KiCad, so they run only with PCBC_LIVE=1, under
heavy.py."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import server  # noqa: E402
from server import Server  # noqa: E402

import actions  # noqa: E402
import flows  # noqa: E402
import session  # noqa: E402
import shim  # noqa: E402
from kiapi.client import Refused  # noqa: E402

WHY = server.available()
RESULTS = os.environ.get("PCBC_RESULTS")


def note(name, value):
    if RESULTS:
        os.makedirs(RESULTS, exist_ok=True)
        with open(os.path.join(RESULTS, f"{name}.json"), "w", encoding="utf-8") as f:
            json.dump(value, f, indent=1, sort_keys=True)


def board_items(client, kinds):
    return actions.items(client, actions.document("pcb", board_filename="buck.kicad_pcb"), kinds)


def refs(client):
    return {f["item"]["id"]["value"]: shim.reference(f["item"].get("reference_field")) for f in board_items(client, ["KOT_PCB_FOOTPRINT"])}


def pad_items(client, wanted):
    """The pad items `wanted` (`[REF, NUMBER]`) names, in that order, as `GetSelection` would give them."""
    r = refs(client)
    by = {(r.get(p["item"]["parent"]["value"]), p["item"].get("number", "")): p for p in board_items(client, ["KOT_PCB_PAD"])}
    return [by[tuple(w)] for w in wanted]


def ids(doc):
    return [r["ids"][0] for r in doc["statements"]]


def canary_sha(path):
    """The physics hash in the `.kicad_dru` block's canary, or None."""
    if not os.path.exists(path):
        return None
    with open(path, encoding="utf-8") as f:
        for line in f:
            if "pcbc canary:" in line and "[physics " in line:
                return line.split("[physics ", 1)[1][:12]
    return None


def check_facts(d):
    p = subprocess.run([server.PCBC, "check", d, "--json"], capture_output=True, text=True, env=shim.pcbc_env(os.environ))
    return json.loads(p.stdout)["facts"]


@unittest.skipIf(WHY, WHY)
class LiveWindow(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="pcbc-kicad-p2-", dir=os.environ.get("PCBC_SCRATCH"))
        self.d = server.copy_flat(self.work)

    def tearDown(self):
        shutil.rmtree(self.work, ignore_errors=True)

    def session(self, s):
        return session.Session(s.client, self.d, "buck", server.PCBC)

    def test_selecting_sw_copper_shows_its_net_and_paths_with_their_verdicts(self):
        """Item 3: SW's copper (its tracks and vias, as a selection gives them) scopes the window to SW, whose rows
        are Net(SW), the Path on SW and the Under that names SW, with Verify physics' verdicts marked live; after the
        model's own verify they are marked saved."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            sw = [x for x in board_items(s.client, ["KOT_PCB_TRACE", "KOT_PCB_VIA"]) if (x["item"].get("net") or {}).get("name") == "SW"]
            ses = self.session(s)
            ses.apply({"action": "window", "editor": "pcb", "scope": shim.board_scope(sw, {})})
            self.assertEqual(ses.scope["nets"], ["SW"])
            ses.verify()
            ses.refresh()
            rows = {r["id"]: r for r in ses.rows()}
            self.assertEqual(list(rows), ["Net(SW)", "Path(SW:U1.SW>L1.1)", "Under(U1)"])
            self.assertEqual({r["verdict_state"] for r in rows.values()}, {"live"})
            self.assertIn("current fail", rows["Path(SW:U1.SW>L1.1)"]["verdict"])
            time.sleep(0.01)
            subprocess.run([server.PCBC, "verify", self.d, "--fast", "--json"], capture_output=True, env=shim.pcbc_env(os.environ))
            ses.refresh()
            self.assertEqual({r["verdict_state"] for r in ses.rows()}, {"saved"})

    def test_a_box_and_a_footprint_scope_as_designed(self):
        """Item 6: a box over 5V's tracks and C_OUT1's pads scopes to nets 5V and GND and the two pads (A.1's record:
        C_OUT1.1 on 5V, C_OUT1.2 on GND); L1's footprint to part L1 and its pads' nets 5V and SW. Each scope's rows are
        the statements naming them (§34.3.2's table)."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            box = [x for x in board_items(s.client, ["KOT_PCB_TRACE"]) if (x["item"].get("net") or {}).get("name") == "5V"] + pad_items(s.client, [["C_OUT1", "1"], ["C_OUT1", "2"]])
            scope = shim.board_scope(box, refs(s.client))
            self.assertEqual((scope["nets"], scope["pads"], scope["parts"]), (["5V", "GND"], [["C_OUT1", "1"], ["C_OUT1", "2"]], []))
            ses = self.session(s)
            ses.scope = scope
            ses.refresh()
            self.assertEqual(ids(ses.show), ["Ground(GND)", "Rail(5V)", "Path(5V:L1.2>C_OUT1.1>J_OUT.1)", "Path(5V:C_OUT1.1>R_FB_TOP.1)"])
            l1 = [f for f in board_items(s.client, ["KOT_PCB_FOOTPRINT"]) if shim.reference(f["item"]["reference_field"]) == "L1"]
            ses.scope = shim.board_scope(l1, {})
            self.assertEqual((ses.scope["parts"], ses.scope["nets"]), (["L1"], ["5V", "SW"]))
            ses.refresh()
            self.assertEqual(ids(ses.show), ["Rail(5V)", "Net(SW)", "Path(SW:U1.SW>L1.1)", "Path(5V:L1.2>C_OUT1.1>J_OUT.1)", "Path(5V:C_OUT1.1>R_FB_TOP.1)", "Under(U1)"])

    def test_three_pads_picked_in_order_add_one_path(self):
        """Items 4 and 5: J_IN pad 2, C_IN2 pad 2 and U1 pad 1 picked in that order (each poll's selection grows by
        one pad) give the stations in click order, and the Path the window adds is one statement, spelled by pcbc
        (`U1.GND`: pad 1 is pin GND); `pcbc check` then reports only that statement's owed fact as new."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            clicks = [["J_IN", "2"], ["C_IN2", "2"], ["U1", "1"]]
            order = []
            for n in range(1, 4):
                order = shim.pick(order, shim.board_scope(pad_items(s.client, clicks[:n]), refs(s.client))["pads"])
            self.assertEqual(order, clicks)
            scope = shim.board_scope(pad_items(s.client, clicks), refs(s.client))
            scope["pads"] = order
            ses = self.session(s)
            ses.scope = scope
            ses.refresh()
            (statement, positionals), = shim.add_offers(scope, ses.rows())
            self.assertEqual((statement, positionals), ("Path", ["GND", "J_IN:2", "C_IN2:2", "U1:1"]))
            with open(ses.physics(), encoding="utf-8") as f:
                before = f.read()
            facts0 = check_facts(self.d)
            doc, rules = ses.add(statement, positionals, [("amps", "1")], "P2 test: the return of the input current (a test value)")
            self.assertTrue(doc["ok"], doc)
            with open(ses.physics(), encoding="utf-8") as f:
                self.assertEqual(f.read(), before + '\nPath("GND", "J_IN.2", "C_IN2.2", "U1.GND", amps = 1, source = "P2 test: the return of the input current (a test value)")\n')
            new = [f for f in check_facts(self.d) if (f["code"], f["message"]) not in {(g["code"], g["message"]) for g in facts0}]
            self.assertEqual([(f["code"], f["req"]) for f in new], [("path.no_temp_rise", "Path(GND:J_IN.2>C_IN2.2>U1.GND)")])
            self.assertIsNotNone(rules)

    def test_a_model_edit_shows_within_a_second(self):
        """Item 7: an edit to the top file, and one to a file it loads, are seen at the window's next poll and its rows
        read again, within 1 s of the write."""
        measured = {}
        with Server(self.d, "buck") as s:
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            for name, path, old, new in (
                ("top", ses.physics(), 'Net("EN", kind = "signal")', 'Net("EN", kind = "signal", volts = 12, source = "P2 test")'),
                ("loaded", os.path.join(self.d, "h2h_2026_11.star"), None, None),
            ):
                with open(path, encoding="utf-8") as f:
                    text = f.read()
                text = text.replace(old, new) if old else text + "\n# a model's comment\n"
                t0 = time.perf_counter()
                with open(path, "w", encoding="utf-8") as f:
                    f.write(text)
                while not ses.changed():
                    self.assertLess(time.perf_counter() - t0, 1.0, name)
                    time.sleep(session.POLL_S)
                ses.refresh()
                measured[name] = round(time.perf_counter() - t0, 3)
                self.assertLessEqual(measured[name], 1.0, name)
            en = {f["name"]: f for f in {r["id"]: r for r in ses.rows()}["Net(EN)"]["fields"]}
            self.assertEqual((en["volts"]["value"], en["volts"]["source"]), ("12", "P2 test"))
        note("item7_seconds", measured)

    def test_a_write_against_a_stale_closure_is_refused(self):
        """Item 8: the model writes between the window's read and its write; the write is refused with
        `edit.conflict` and the file is left as the model wrote it."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            with open(ses.physics(), "a", encoding="utf-8") as f:
                f.write("\n# the model was here\n")
            with open(ses.physics(), encoding="utf-8") as f:
                theirs = f.read()
            sw = {f["name"]: f for f in {r["id"]: r for r in ses.rows()}["Net(SW)"]["fields"]}
            doc, rules = ses.set_field("Net(SW)", sw["volts"], "13", "a test value")
            self.assertFalse(doc["ok"])
            self.assertEqual([f["code"] for f in doc["facts"]], ["edit.conflict"])
            self.assertIsNone(rules)
            with open(ses.physics(), encoding="utf-8") as f:
                self.assertEqual(f.read(), theirs)

    def test_a_window_write_reaches_kicads_rules_and_a_model_edit_shows_them_stale(self):
        """Item 10: after a window write, the `.kicad_dru` block's canary carries the new closure within 2 s with no
        Sync press, and pcbc's classes go out live with no prompt (no board rules); after a model edit with no rules
        write, the window says KiCad's rules are stale."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            dru = os.path.join(self.d, "buck.kicad_dru")
            sw = {f["name"]: f for f in {r["id"]: r for r in ses.rows()}["Net(SW)"]["fields"]}
            s.client.calls.clear()
            t0 = time.perf_counter()
            doc, rules = ses.set_field("Net(SW)", sw["volts"], "13", "P2 test: a test value")
            took = time.perf_counter() - t0
            self.assertTrue(doc["ok"], doc)
            self.assertEqual(canary_sha(dru), doc["closure"]["sha"][:12])
            self.assertLessEqual(took, 2.0)
            self.assertIn("SetNetClasses", s.client.calls)
            self.assertNotIn("SetBoardDesignRules", s.client.calls)
            self.assertEqual(ses.show["kicad_rules"]["state"], "current")
            self.assertFalse(any(text.startswith("KiCad's rules") for text, _ in ses.banners()))
            with open(ses.physics(), "a", encoding="utf-8") as f:
                f.write("\n# a model's comment, written with no rules write\n")
            ses.refresh()
            self.assertIn(("KiCad's rules are stale: Sync rules", "sync"), ses.banners())
            note("item10", {"write_to_rules_s": round(took, 3), "calls": s.client.calls, "rules_notes": rules.notes})

    def test_a_jump_resolves_its_items_and_kicad_headless_refuses_to_focus(self):
        """Item 9's headless half: a Path's jump finds its two pads on the board (and its pins on the sheet) and asks
        `FocusOnItems`, which `kicad-cli api-server` refuses as the GUI does not; the refusal is what the window shows."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            path = {r["id"]: r for r in ses.rows()}["Path(SW:U1.SW>L1.1)"]
            for editor in ("pcb", "sch"):
                ses.editor = editor
                s.client.calls.clear()
                with self.assertRaises(Refused) as e:
                    ses.jump(path["names"])
                self.assertEqual((e.exception.command, e.exception.status, e.exception.message), ("FocusOnItems", "AS_UNIMPLEMENTED", "FocusOnItems is not available in headless mode"))
                self.assertEqual(s.client.calls[-1], "FocusOnItems", editor)

    def test_a_second_press_hands_its_request_to_the_running_window(self):
        """Item 11's headless half: with the project's window running (its lock held), the PCB editor's Physics window
        action, run as KiCad runs it (its entrypoint, the API socket in its environment), hands its request over and
        exits 0 at once; the window takes it at its next poll."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            lock = session.take_lock(self.d)
            try:
                env = {**os.environ, "KICAD_API_SOCKET": s.socket}
                t0 = time.perf_counter()
                p = subprocess.run([sys.executable, "window_pcb.py"], cwd=server.PLUGIN, env=env, capture_output=True, text=True, timeout=60)
                took = time.perf_counter() - t0
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertIn("pcbc window: handed to the project's physics window", p.stderr)
                (r,) = session.take_requests(self.d)
                self.assertEqual((r["action"], r["editor"]), ("window", "pcb"))
                self.assertEqual(r["scope"]["notes"], ["KiCad refused GetSelection: AS_UNIMPLEMENTED GetSelection is not available in headless mode"])
            finally:
                lock.close()
        note("item11_handover_s", round(took, 3))

    def test_the_window_takes_a_request_and_a_model_edit_at_its_poll(self):
        """Items 7 and 11 through the wx window itself (made, never shown; its raise recorded): it draws the whole
        file; a request handed over with SW's scope is taken at the next poll, the rows become SW's and the window is
        raised; a model edit is drawn at the poll after it."""
        import wx

        import window

        app = wx.App(False)
        raised = []
        real = window.bring_to_front
        window.bring_to_front = raised.append
        try:
            with Server(self.d, "buck") as s:
                s.open("pcb")
                w = window.PhysicsWindow(self.session(s))
                w.reload()
                self.assertEqual(w.physics.GetItemText(0, 0), "Board")
                session.hand_over(self.d, {"action": "window", "editor": "pcb", "scope": {**shim.empty_scope(), "nets": ["SW"]}})
                w.on_poll()
                self.assertEqual(raised, [w])
                self.assertEqual([r["id"] for r, f in w.entries if f is None], ["Net(SW)", "Path(SW:U1.SW>L1.1)", "Under(U1)"])
                with open(w.s.physics(), "a", encoding="utf-8") as f:
                    f.write("\n# a model's comment\n")
                before = w.s.show["closure"]["sha"]
                t0 = time.perf_counter()
                w.on_poll()
                drawn = time.perf_counter() - t0
                self.assertNotEqual(w.s.show["closure"]["sha"], before)
                self.assertLessEqual(session.POLL_S + drawn, 1.0, "a model edit is drawn within 1 s of the write")
                note("item7_window_poll_s", {"poll_s": session.POLL_S, "read_and_draw_s": round(drawn, 3)})
                self.assertIn(w.s.show["closure"]["sha"][:12], w.status.GetStatusText())
                w.Destroy()
        finally:
            window.bring_to_front = real
            app.Destroy()

    def test_each_editor_scopes_from_its_own_selection(self):
        """Item 13's headless half: with both editors' documents open, the PCB editor's action asks the board's
        selection and the schematic's asks the sheet's, each for the same project."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            for editor in ("pcb", "sch"):
                s.client.calls.clear()
                path, stem, req = flows.request(s.client, "window", editor)
                self.assertEqual((path, stem, req["editor"]), (self.d, "buck", editor))
                self.assertEqual(s.client.calls, ["GetOpenDocuments", "GetSelection"])
                self.assertEqual(req["scope"]["notes"], ["KiCad refused GetSelection: AS_UNIMPLEMENTED GetSelection is not available in headless mode"])

    def test_unsaved_edits_are_told_from_what_pcbc_reads(self):
        """§34.3.3 and item 2's last clause, headless: on a sheet the nightly saved (the corpus's sheet, of an older
        version, opens marked modified), right after opening neither the sheet nor the board has edits pcbc would not
        see; a Sync's push alone (which marks the board modified) adds none; a track's width changed in KiCad and not
        saved makes the board's `board.lines` differ from the saved file's; a label added to the sheet and not saved
        marks the sheet, and the window, scoped to it, says its net is an unsaved schematic change."""
        ed = server.PB["common.commands.editor_commands_pb2"]
        pj = server.PB["common.commands.project_commands_pb2"]
        ty = server.PB["common.types.base_types_pb2"]
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.client.call(pj.SaveDocument(document=flows.sheet_doc(flows.sheet_open(s.client))))
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            ses.sync(lambda lines: True)
            self.assertEqual(actions.modified(s.client, "buck.kicad_pcb"), "DMS_MODIFIED")
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            bt = server.PB["board.board_types_pb2"]
            doc = ty.DocumentSpecifier(type=ty.DOCTYPE_PCB, board_filename="buck.kicad_pcb")
            track = s.client.call(ed.GetItems(header=ty.ItemHeader(document=doc), types=[server.PB["common.types.enums_pb2"].KOT_PCB_TRACE])).items[0]
            t = bt.Track()
            track.Unpack(t)
            t.width.value_nm += 100000
            s.client.call(ed.UpdateItems(header=ty.ItemHeader(document=doc), items=[_any(t)]))
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": True})
            self.assertIn(("unsaved edits (board): pcbc reads the saved files", None), ses.banners())
            sheet = flows.sheet_doc(flows.sheet_open(s.client))
            label = server.PB["schematic.schematic_types_pb2"].LocalLabel()
            label.position.x_nm, label.position.y_nm = 25400000, 25400000
            label.text.text = "P2_UNSAVED"
            made = s.client.call(ed.CreateItems(header=ty.ItemHeader(document=sheet), items=[_any(label)]))
            netlist = actions.schematic_netlist(s.client, sheet)
            scope = shim.schematic_scope([{"type": "LocalLabel", "item": {"id": {"value": _created_id(made)}}}], netlist)
            self.assertEqual(ses.check_unsaved()["sheet"], True)
            ses.editor = "sch"
            ses.scope = scope
            ses.refresh()
            absent = ses.show["scope"]["absent"]["nets"]
            self.assertEqual(absent, scope["nets"])
            self.assertTrue(absent and absent[0].endswith("P2_UNSAVED"), absent)
            self.assertIn((f"unsaved schematic change: {absent[0]} not in the saved sheet", None), ses.banners())
            note("item2_unsaved_label", absent)

    def test_a_sub_sheet_label_and_a_wire_take_kicads_net_names(self):
        """Item 2's headless half, on MaD_Edge (a copy): a local label on sheet MaD_Edge_Sheet2 scopes to KiCad's net
        `/MaD_Edge_Sheet2/<text>` (its naming of a local label on a sub-sheet) or to the net of the driver that
        outranks it, never to its text alone where the two differ; a bare wire to its net; every name the saved sheet's
        circuit holds."""
        work = tempfile.mkdtemp(prefix="pcbc-kicad-p2-edge-", dir=os.environ.get("PCBC_SCRATCH"))
        try:
            d = server.copy_edge(work)
            subprocess.run([server.PCBC, "spec", "init", d, "--fab", "jlcpcb_2l_1oz", "--json"], capture_output=True, env=shim.pcbc_env(os.environ), check=True)
            with Server(d, "MaD_Edge") as s:
                s.open("sch")
                top = flows.sheet_open(s.client)
                hier = actions.schematic_hierarchy(s.client, flows.sheet_doc(top))
                sheets = {}

                def walk(node):
                    if "path" in node:
                        sheets[node["path"].get("path_human_readable")] = [v["value"] for v in node["path"]["path"]]
                    for c in node.get("children", []):
                        walk(c)

                for t in hier.get("top_level_sheets", []):
                    walk(t)
                sheet2 = flows.sheet_doc(top, sheets["/MaD_Edge_Sheet2/"])
                netlist = actions.schematic_netlist(s.client, flows.sheet_doc(top))
                items = actions.items(s.client, sheet2, ["KOT_SCH_LABEL", "KOT_SCH_LINE"])
                labels = {x["item"]["text"]["text"]: x for x in items if x["type"] == "LocalLabel"}
                ifg = shim.schematic_scope([labels["IFG_INT"]], netlist)["nets"]
                self.assertEqual(ifg, ["/MaD_Edge_Sheet2/IFG_INT"])
                outranked = [(t, shim.schematic_scope([x], netlist)["nets"]) for t, x in labels.items()]
                differ = [(t, n) for t, n in outranked if n != [f"/MaD_Edge_Sheet2/{t}"]]
                self.assertTrue(differ, "some label on Sheet2 is outranked by another driver")
                self.assertTrue(all(n and n[0] != t for t, n in differ))
                wire = [x for x in items if x["type"] == "SchematicLine" and x["item"].get("type") == "SLT_WIRE"][0]
                wire_net = shim.schematic_scope([wire], netlist)["nets"]
                self.assertEqual(len(wire_net), 1)
            ses_scope = {**shim.empty_scope(), "nets": ifg + [differ[0][1][0]] + wire_net}
            show = flows.run_pcbc(shim.show_command(server.PCBC, d, ses_scope), "spec show")
            self.assertEqual(show["scope"]["absent"], {"nets": [], "pads": [], "parts": []})
            note("item2_headless", {"label": ifg, "outranked": differ[:5], "wire": wire_net})
        finally:
            shutil.rmtree(work, ignore_errors=True)


def _created_id(response):
    """The KIID of the one item `CreateItems` made."""
    from google.protobuf import descriptor_pool, message_factory

    a = response.created_items[0].item
    m = message_factory.GetMessageClass(descriptor_pool.Default().FindMessageTypeByName(a.type_url.split("/")[-1]))()
    a.Unpack(m)
    return m.id.value


def _any(message):
    from google.protobuf import any_pb2

    a = any_pb2.Any()
    a.Pack(message)
    return a


if __name__ == "__main__":
    unittest.main()

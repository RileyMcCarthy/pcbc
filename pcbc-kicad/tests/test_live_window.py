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
import prepare  # noqa: E402
import server  # noqa: E402
from server import Server  # noqa: E402

import actions  # noqa: E402
import flows  # noqa: E402
import session  # noqa: E402
import shim  # noqa: E402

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


def said(w):
    """The attention list a wx window shows, as text."""
    import wx

    return [c.GetWindow().GetLabel() for line in w.attention_box.GetChildren() for c in line.GetSizer().GetChildren() if isinstance(c.GetWindow(), wx.StaticText)]


def reqs(ses):
    """The session's document's requirements, by key (`shim.state_doc`, docs/window-redesign.md §5)."""
    return {r["key"]: r for r in ses.document()["requirements"]}


def press(ses, action, **fields):
    """A press of the window's, through the one dispatcher; before `start` it runs here (a write's Check stays queued)."""
    ses.dispatch({"action": action, "id": ses.owner_id(), **fields})
    return ses.last


def widen_a_track(client, delta_nm):
    """Changes the width of the board's first track in KiCad, as an owner's edit does, saving nothing."""
    ed = server.PB["common.commands.editor_commands_pb2"]
    ty = server.PB["common.types.base_types_pb2"]
    bt = server.PB["board.board_types_pb2"]
    doc = ty.DocumentSpecifier(type=ty.DOCTYPE_PCB, board_filename="buck.kicad_pcb")
    track = client.call(ed.GetItems(header=ty.ItemHeader(document=doc), types=[server.PB["common.types.enums_pb2"].KOT_PCB_TRACE])).items[0]
    t = bt.Track()
    track.Unpack(t)
    t.width.value_nm += delta_nm
    client.call(ed.UpdateItems(header=ty.ItemHeader(document=doc), items=[_any(t)]))


def check_facts(d):
    p = subprocess.run([server.PCBC, "check", d, "--json"], capture_output=True, text=True, env=shim.pcbc_env(os.environ))
    return json.loads(p.stdout)["facts"]


def tree(root):
    """Every file under `root`, with its modification time and size, but the window's own document (`.pcbc/window/`,
    the one place it writes, docs/window-redesign.md §8)."""
    out = {}
    for d, _, names in os.walk(root):
        for n in names:
            rel = os.path.relpath(os.path.join(d, n), root)
            if rel.startswith(".pcbc/window/"):
                continue
            st = os.stat(os.path.join(d, n))
            out[rel] = (st.st_mtime_ns, st.st_size)
    return out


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
        are Net(SW), the Path on SW and the Under that names SW, with the Check's verdicts from the live record; after
        the model's own verify they come from its saved record."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            sw = [x for x in board_items(s.client, ["KOT_PCB_TRACE", "KOT_PCB_VIA"]) if (x["item"].get("net") or {}).get("name") == "SW"]
            ses = self.session(s)
            ses.dispatch({"action": "window", "id": ses.owner_id(), "editor": "pcb", "scope": shim.board_scope(sw, {})})
            self.assertEqual(ses.scope["nets"], ["SW"])
            press(ses, "check")
            doc = ses.document()
            rows = {r["key"]: r for r in doc["requirements"]}
            self.assertEqual(list(rows), ["Net(SW)", "Path(SW:U1.SW>L1.1)", "Under(U1)"])
            self.assertEqual((doc["record"]["record"], doc["record"]["mode"], doc["record"]["fresh"]), ("live", "full", "current"))
            current = {c["property"]: c for c in rows["Path(SW:U1.SW>L1.1)"]["checks"]}["current"]
            self.assertEqual((current["word"], current["by"]), ("FAIL", ["pcbc"]))
            # What KiCad's DRC holds is no verdict of pcbc's (§37.18) and no check of the window's (the owner, 2026-11-30).
            recorded = json.load(open(os.path.join(self.d, doc["record"]["file"]), encoding="utf-8"))["verdicts"]
            self.assertFalse([v for v in recorded if v["property"] in ("clearance", "separation", "creepage")])
            self.assertTrue(all(v.get("by") in (None, ["pcbc"]) for v in recorded), [v.get("by") for v in recorded])
            self.assertEqual([c["property"] for c in rows["Net(SW)"]["checks"]], ["span"])
            self.assertTrue(current["evidence"], "the record's evidence for the check")
            time.sleep(0.01)
            subprocess.run([server.PCBC, "verify", self.d, "--fast", "--json"], capture_output=True, env=shim.pcbc_env(os.environ))
            ses.refresh()
            self.assertEqual(ses.document()["record"]["record"], "saved")

    def test_a_box_and_a_footprint_scope_as_designed(self):
        """Item 6: a box over 5V's tracks and C_OUT1's pads scopes to nets 5V and GND and the two pads (A.1's record:
        C_OUT1.1 on 5V, C_OUT1.2 on GND); L1's footprint to part L1 and its pads' nets 5V and SW. Each scope's rows are
        §34.3.2's table's: each net's statement, the Paths on it, the Loops through its pads (A.1's record puts the
        Loop's U1.1 and C_IN1.2 on GND) and the Under listing it."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            box = [x for x in board_items(s.client, ["KOT_PCB_TRACE"]) if (x["item"].get("net") or {}).get("name") == "5V"] + pad_items(s.client, [["C_OUT1", "1"], ["C_OUT1", "2"]])
            scope = shim.board_scope(box, refs(s.client))
            self.assertEqual((scope["nets"], scope["pads"], scope["parts"]), (["5V", "GND"], [["C_OUT1", "1"], ["C_OUT1", "2"]], []))
            ses = self.session(s)
            ses.scope = scope
            ses.refresh()
            self.assertEqual(ids(ses.show), ["Ground(GND)", "Rail(5V)", "Path(5V:L1.2>C_OUT1.1>J_OUT.1)", "Path(5V:C_OUT1.1>R_FB_TOP.1)", "Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)"])
            l1 = [f for f in board_items(s.client, ["KOT_PCB_FOOTPRINT"]) if shim.reference(f["item"]["reference_field"]) == "L1"]
            ses.scope = shim.board_scope(l1, {})
            self.assertEqual((ses.scope["parts"], ses.scope["nets"]), (["L1"], ["5V", "SW"]))
            ses.refresh()
            self.assertEqual(ids(ses.show), ["Rail(5V)", "Net(SW)", "Path(SW:U1.SW>L1.1)", "Path(5V:L1.2>C_OUT1.1>J_OUT.1)", "Path(5V:C_OUT1.1>R_FB_TOP.1)", "Under(U1)"])

    def test_three_pads_picked_in_order_add_one_path(self):
        """Items 4 and 5: J_IN pad 2, C_IN2 pad 2 and U1 pad 1 picked in that order (each poll's selection grows by
        one pad) give the stations in click order, and the Path the window adds is one statement, spelled by pcbc
        (`U1.GND`: pad 1 is pin GND); `pcbc check` then reports only that statement's owed fact as new. The write
        queues a Check (docs/window-redesign.md decision 3)."""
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
            (statement, positionals), = ses.offers()
            self.assertEqual((statement, positionals), ("Path", ["GND", "J_IN:2", "C_IN2:2", "U1:1"]))
            with open(ses.physics(), encoding="utf-8") as f:
                before = f.read()
            facts0 = check_facts(self.d)
            last = press(ses, "add", statement=statement, positionals=positionals, fields=[("amps", "1")], source="P2 test: the return of the input current (a test value)", expect=ses.expect())
            self.assertTrue(last["ok"], last)
            with open(ses.physics(), encoding="utf-8") as f:
                self.assertEqual(f.read(), before + '\nPath("GND", "J_IN.2", "C_IN2.2", "U1.GND", amps = 1, source = "P2 test: the return of the input current (a test value)")\n')
            new = [f for f in check_facts(self.d) if (f["code"], f["message"]) not in {(g["code"], g["message"]) for g in facts0}]
            self.assertEqual([(f["code"], f["req"]) for f in new], [("path.no_temp_rise", "Path(GND:J_IN.2>C_IN2.2>U1.GND)")])
            self.assertIn("rules written", last["said"])
            self.assertEqual([q["action"] for q in ses.queued], ["check"])

    def test_a_model_edit_shows_within_a_second(self):
        """Item 7: an edit to the top file, and one to a file it loads, are seen at the window's next poll and its rows
        read again, within 1 s of the write. Measured at the worst case: the next poll a whole interval after the
        write, then the read."""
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
                time.sleep(session.POLL_S)
                self.assertTrue(ses.changed(), name)
                ses.refresh()
                measured[name] = round(time.perf_counter() - t0, 3)
                self.assertLessEqual(measured[name], 1.0, name)
            en = {i["name"]: i for i in reqs(ses)["Net(EN)"]["inputs"]}
            self.assertEqual((en["volts"]["word"], en["volts"]["source"]), ("12 V", {"text": "P2 test", "from": "statement"}))
        note("item7_seconds", measured)

    def test_a_write_against_a_stale_closure_is_refused(self):
        """Item 8: the model writes between the window's read and its write; the write is refused with
        `edit.conflict`, no rules are written, and the file is left as the model wrote it."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            ses.document()
            expect = ses.expect()
            with open(ses.physics(), "a", encoding="utf-8") as f:
                f.write("\n# the model was here\n")
            with open(ses.physics(), encoding="utf-8") as f:
                theirs = f.read()
            last = press(ses, "set", key="Net(SW).volts", value="13", cite="a test value", expect=expect)
            self.assertFalse(last["ok"])
            self.assertTrue(last["facts"][0].startswith("edit.conflict: "), last)
            self.assertFalse(os.path.exists(os.path.join(self.d, "buck.kicad_dru")), "no rules write after a refusal")
            self.assertEqual(ses.queued, [], "no Check after a refusal")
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
            ses.document()
            dru = os.path.join(self.d, "buck.kicad_dru")
            s.client.calls.clear()
            t0 = time.perf_counter()
            last = press(ses, "set", key="Net(SW).volts", value="13", cite="P2 test: a test value", expect=ses.expect())
            took = time.perf_counter() - t0
            self.assertTrue(last["ok"], last)
            self.assertEqual(canary_sha(dru), ses.show["closure"]["sha"][:12])
            self.assertLessEqual(took, 2.0)
            self.assertIn("SetNetClasses", s.client.calls)
            self.assertNotIn("SetBoardDesignRules", s.client.calls)
            self.assertEqual(ses.show["kicad_rules"]["state"], "current")
            self.assertFalse(any(key.startswith("rules.") for key, _, _ in ses.banners()))
            with open(ses.physics(), "a", encoding="utf-8") as f:
                f.write("\n# a model's comment, written with no rules write\n")
            ses.refresh()
            self.assertIn(("rules.stale", "KiCad's rules are stale", "sync"), ses.banners())
            note("item10", {"write_to_rules_s": round(took, 3), "calls": s.client.calls, "said": last["said"]})

    def test_a_jump_resolves_its_items_and_kicad_headless_refuses_to_focus(self):
        """Item 9's headless half: a Path's jump finds its two pads on the board (and its pins on the sheet) and asks
        `FocusOnItems`, which `kicad-cli api-server` refuses as the GUI does not; the refusal is what the window says."""
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            ses.document()
            for editor in ("pcb", "sch"):
                ses.editor = editor
                s.client.calls.clear()
                press(ses, "jump", key="Path(SW:U1.SW>L1.1)")
                self.assertEqual(ses.activity[-1]["result"], "Path(SW:U1.SW>L1.1): KiCad refused FocusOnItems: AS_UNIMPLEMENTED FocusOnItems is not available in headless mode")
                self.assertEqual(s.client.calls[-1], "FocusOnItems", editor)

    def test_a_window_whose_project_kicad_does_not_hold_acts_on_neither(self):
        """§34.3.1, the GUI pass's bug: KiCad holds another copy of flat/buck, whose board has the same name, while the
        window is this project's. Check, Sync rules, both Jumps and Pick pads in order stop naming both projects,
        having asked KiCad only its open documents, and change no file of either; the window says KiCad holds another
        project and judges none of its edits. A Set writes the window's own physics file and rules, and its rules
        write asks KiCad's open project nothing more."""
        other = server.copy_flat(os.path.join(self.work, "other"))
        with Server(other, "buck") as s:
            s.open("sch")
            s.open("pcb")
            held = shim.doc_dir(actions.open_documents(s.client)[0])
            self.assertTrue(shim.same_dir(held, other), held)
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.judge_kicad(), {"sheet": False, "live_sha": None})
            self.assertEqual(ses.banners()[0], ("kicad.project", f"KiCad has another project open ({held}), not this window's: the checks, Jump and Pick in order stop until this one is open in KiCad", None))
            board_stop = f"KiCad's open board is another project's ({held}/buck.kicad_pcb), not this window's ({self.d}): nothing was done in either project"
            sheet_stop = f"KiCad's open schematic is another project's ({held}), not this window's ({self.d}): nothing was done in either project"
            ses.document()
            before = tree(self.d), tree(other)
            picked = []

            def jump_in(editor):
                ses.editor = editor
                press(ses, "jump", key="Path(SW:U1.SW>L1.1)")

            for what, act, result in (
                ("Check", lambda: press(ses, "check"), f"stopped: {board_stop}"),
                ("Sync rules", lambda: press(ses, "sync"), f"stopped: {board_stop}"),
                ("Jump in the PCB editor", lambda: jump_in("pcb"), f"Path(SW:U1.SW>L1.1): {board_stop}"),
                ("Jump in the schematic editor", lambda: jump_in("sch"), f"Path(SW:U1.SW>L1.1): {sheet_stop}"),
            ):
                with self.subTest(what):
                    s.client.calls.clear()
                    act()
                    self.assertEqual(ses.activity[-1]["result"], result)
                    self.assertEqual(s.client.calls, ["GetOpenDocuments"])
            s.client.calls.clear()
            ses.pick([], lambda order, nets, refused: picked.append(refused))
            self.assertEqual((picked, s.client.calls), ([board_stop], ["GetOpenDocuments"]), "Pick pads in order")
            self.assertEqual((tree(self.d), tree(other)), before, "neither project gained or changed a file")
            s.client.calls.clear()
            last = press(ses, "set", key="Net(SW).volts", value="13", cite="P2 test: a test value", expect=ses.expect())
            self.assertTrue(last["ok"], last)
            self.assertEqual(canary_sha(os.path.join(self.d, "buck.kicad_dru")), ses.show["closure"]["sha"][:12])
            self.assertEqual(s.client.calls, ["GetOpenDocuments"], "the rules write sent KiCad's open project nothing")
            self.assertEqual(tree(other), before[1], "KiCad's open project is as it was")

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
                ((r, why),) = session.take_requests(self.d)
                self.assertEqual((r["action"], r["editor"], why), ("window", "pcb", None))
                self.assertEqual(r["scope"]["notes"], ["KiCad refused GetSelection: AS_UNIMPLEMENTED GetSelection is not available in headless mode"])
            finally:
                lock.close()
        note("item11_handover_s", round(took, 3))

    def test_the_window_takes_a_request_and_a_model_edit_at_its_poll(self):
        """Items 7 and 11 through the wx window itself (made, never shown; its raise recorded): it draws the whole
        file; a request handed over with SW's scope is taken at the next poll, the rows become SW's, the first is
        selected on Requirements and the window is raised; a model edit is drawn at the poll after it."""
        import wx

        import window

        app = wx.App(False)
        raised = []
        real = window.bring_to_front
        window.bring_to_front = raised.append
        try:
            with Server(self.d, "buck") as s:
                s.open("pcb")
                ses = self.session(s)
                w = window.PhysicsWindow(ses)
                ses.publish_to = w.render
                ses.refresh()
                ses.document()
                top = wx.dataview.DataViewItemArray()
                w.model.GetChildren(wx.dataview.NullDataViewItem, top)
                self.assertEqual(w.model.key(top[0]), "Board")
                session.hand_over(self.d, {"id": "kicad-1", "action": "window", "editor": "pcb", "scope": {**shim.empty_scope(), "nets": ["SW"]}})
                w.on_poll()
                self.assertEqual(raised, [w])
                top = wx.dataview.DataViewItemArray()
                w.model.GetChildren(wx.dataview.NullDataViewItem, top)
                self.assertEqual([w.model.key(i) for i in top], ["Net(SW)", "Path(SW:U1.SW>L1.1)", "Under(U1)"])
                self.assertEqual((w.book.GetSelection(), w.model.key(w.tree.GetSelection())), (0, "Net(SW)"))
                with open(ses.physics(), "a", encoding="utf-8") as f:
                    f.write("\n# a model's comment\n")
                before = w.doc["closure"]
                t0 = time.perf_counter()
                w.on_poll()
                drawn = time.perf_counter() - t0
                self.assertNotEqual(w.doc["closure"], before)
                self.assertLessEqual(session.POLL_S + drawn, 1.0, "a model edit is drawn within 1 s of the write")
                note("item7_window_poll_s", {"poll_s": session.POLL_S, "read_and_draw_s": round(drawn, 3)})
                with open(os.path.join(self.d, shim.WINDOW_STATE), encoding="utf-8") as f:
                    self.assertEqual(json.load(f)["closure"], w.doc["closure"], "state.json holds what the window draws")
                w.Destroy()
        finally:
            window.bring_to_front = real
            app.Destroy()

    def test_a_model_edit_made_while_the_owner_types_is_not_written_over(self):
        """Item 8 through the window: the owner types into Net(SW)'s volts in the detail pane; meanwhile the model
        appends to the physics file and the window's poll reads the rows again; the form keeps his text and says the
        file changed; his Set is then refused with `edit.conflict`, said under the form with his text kept, and the
        file is the model's."""
        import wx

        import window

        app = wx.App(False)
        try:
            with Server(self.d, "buck") as s:
                s.open("pcb")
                ses = self.session(s)
                w = window.PhysicsWindow(ses)
                ses.publish_to = w.render
                ses.refresh()
                ses.document()
                w.apply_move({"tab": "requirements", "selected": "Net(SW).volts"})
                w.in_value.SetValue("13")
                w.in_source.SetValue("P2 test: a test value")
                with open(ses.physics(), "a", encoding="utf-8") as f:
                    f.write("\n# the model wrote this while the owner typed\n")
                with open(ses.physics(), encoding="utf-8") as f:
                    theirs = f.read()
                ses.look_pending = True
                w.on_poll()
                self.assertTrue(w.in_conflict.GetLabel().replace("\n", " ").startswith("the physics file changed since this edit began ("), w.in_conflict.GetLabel())
                self.assertEqual(w.in_value.GetValue(), "13")
                w.on_set()
                self.assertTrue(w.in_refused.GetValue().startswith("edit.conflict: "), w.in_refused.GetValue())
                self.assertEqual((w.in_value.GetValue(), w.in_source.GetValue()), ("13", "P2 test: a test value"))
                with open(ses.physics(), encoding="utf-8") as f:
                    self.assertEqual(f.read(), theirs)
                w.Destroy()
        finally:
            app.Destroy()

    def test_a_board_edited_after_the_check_greys_its_verdicts(self):
        """§2 Stale: after a Check, a track widened in KiCad and not saved makes the live board another than the one
        the record judged; at the window's next look every check says "(board edited since)" and the record line says
        so. A Sync's push alone, which marks the board modified, changes no verdict's word."""
        server.save_sheet(self.d, "buck")
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            press(ses, "check")
            ses.judge_kicad()
            self.assertEqual(ses.document()["record"]["fresh"], "current")
            press(ses, "sync")
            if ses.question:
                press(ses, "answer", kind="sync", yes=True)
            self.assertEqual(actions.modified(s.client, "buck.kicad_pcb"), "DMS_MODIFIED")
            if ses.kicad_changed():
                ses.judge_kicad()
            self.assertEqual(ses.document()["record"]["fresh"], "current", "a Sync's push edits no copper")
            widen_a_track(s.client, 100000)
            ses.flags = None
            ses.judge_kicad()
            doc = ses.document()
            self.assertEqual(doc["record"]["fresh"], "board_edited")
            self.assertTrue(all(c["word"].endswith("(board edited since)") for r in doc["requirements"] for c in r["checks"]))
            self.assertTrue(shim.record_line(doc["record"]).endswith("· the board was edited since"))

    def test_a_physics_file_that_does_not_load_is_said_above_no_rows(self):
        """A physics file that does not parse: `spec show` answers with no rows and its error unbound, which the window
        says first; once the file loads again its rows come back."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            with open(ses.physics(), encoding="utf-8") as f:
                good = f.read()
            with open(ses.physics(), "w", encoding="utf-8") as f:
                f.write(good + "\nthis is not starlark (\n")
            ses.refresh()
            self.assertEqual((ses.show["ok"], reqs(ses)), (True, {}))
            line = len(good.splitlines()) + 2
            self.assertTrue(ses.banners()[0][1].startswith(f"The physics file has an error: load.syntax (error) at buck.physics.star:{line}: "), ses.banners())
            with open(ses.physics(), "w", encoding="utf-8") as f:
                f.write(good)
            ses.refresh()
            self.assertEqual(len(reqs(ses)), 14)

    def test_the_running_kicad_is_the_pinned_build(self):
        """§34.3.1: the window asks `GetKiCadBinaryPath` for kicad-cli once; on the pin it is the kicad-cli pcbc reads
        circuits with, so no banner says otherwise."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.build, shim.KICAD_CLI)
            self.assertFalse(any(key == "kicad.build" for key, _, _ in ses.banners()))

    def test_the_checklist_project_opens_with_no_edits(self):
        """CHECKLIST.md's project (`prepare.flat`): its sheet, saved by the pinned KiCad, opens unmodified, so the
        window says no unsaved schematic edit with nothing edited; the circuit is the one the physics file recorded."""
        into = tempfile.mkdtemp(prefix="pcbc-kicad-p2-owner-", dir=os.environ.get("PCBC_SCRATCH"))
        try:
            d = prepare.flat(into)
            with Server(d, "buck") as s:
                s.open("sch")
                s.open("pcb")
                ses = session.Session(s.client, d, "buck", server.PCBC)
                ses.refresh()
                self.assertFalse(ses.judge_kicad()["sheet"])
                self.assertFalse(any(key == "sheet.unsaved" for key, _, _ in ses.banners()))
                self.assertEqual(ses.show["circuit"]["record"], "equal")
        finally:
            shutil.rmtree(into, ignore_errors=True)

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

    def test_unsaved_schematic_edits_are_told(self):
        """§34.3.3, headless, the sheet's half (a Check judges the live board, so the board has no unsaved edits pcbc
        does not see, docs/window-redesign.md decision 1): on a sheet the nightly saved, right after opening it has
        none; a label added to the sheet and not saved marks it, which the window says, and, scoped to it, that its net
        is an unsaved schematic change."""
        ed = server.PB["common.commands.editor_commands_pb2"]
        ty = server.PB["common.types.base_types_pb2"]
        server.save_sheet(self.d, "buck")
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            self.assertFalse(ses.judge_kicad()["sheet"])
            sheet = flows.sheet_doc(flows.sheet_open(s.client))
            label = server.PB["schematic.schematic_types_pb2"].LocalLabel()
            label.position.x_nm, label.position.y_nm = 25400000, 25400000
            label.text.text = "P2_UNSAVED"
            made = s.client.call(ed.CreateItems(header=ty.ItemHeader(document=sheet), items=[_any(label)]))
            netlist = actions.schematic_netlist(s.client, sheet)
            scope = shim.schematic_scope([{"type": "LocalLabel", "item": {"id": {"value": _created_id(made)}}}], netlist)
            self.assertTrue(ses.kicad_changed())
            self.assertTrue(ses.judge_kicad()["sheet"])
            self.assertIn(("sheet.unsaved", "unsaved schematic edits: pcbc reads the saved sheet and project", None), ses.banners())
            ses.editor = "sch"
            ses.scope = scope
            ses.refresh()
            absent = ses.show["scope"]["absent"]["nets"]
            self.assertEqual(absent, scope["nets"])
            self.assertTrue(absent and absent[0].endswith("P2_UNSAVED"), absent)
            self.assertIn(("scope.absent", f"unsaved schematic change: {absent[0]} not in the saved sheet", None), ses.banners())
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
                # Every label of Sheet2 but IFG_INT, as recorded on the pin and held against `kicad-cli sch export
                # netlist` of the same copy: each net named here is a net of its export, and none is named by the
                # label's text, bare or under the sheet.
                self.assertEqual(dict(differ), {
                    "FG_RX": ["P2"], "DOOR": ["P21"], "GPO_2": ["P27"], "GPO_1": ["P26"], "ESD_A": ["P18"], "GPI_2": ["P25"],
                    "GPI_1": ["P24"], "FG_TX": ["P0"], "FG_INT": ["P1"], "NAV_GND": ["GND"], "NAV_3V3": ["+3.3V"], "END_U": ["P19"],
                    "ESD_U": ["P16"], "NAV_INT": ["P13"], "NAV_SCL": ["P14"], "GPI_3": ["P22"], "GPI_4": ["P23"], "END_L": ["P20"],
                    "ESD_L": ["P17"], "NAV_SDA": ["P15"],
                })
                wire = [x for x in items if x["type"] == "SchematicLine" and x["item"].get("type") == "SLT_WIRE"][0]
                wire_net = shim.schematic_scope([wire], netlist)["nets"]
                self.assertEqual(wire_net, ["+3.3V"])
            ses_scope = {**shim.empty_scope(), "nets": ifg + [differ[0][1][0]] + wire_net}
            show = flows.run_pcbc(shim.show_command(server.PCBC, d, ses_scope), "spec show")
            self.assertEqual(show["scope"]["absent"], {"nets": [], "pads": [], "parts": []})
            note("item2_headless", {"label": ifg, "outranked": differ, "wire": wire_net})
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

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


def said(w):
    """The banners a wx window shows, as text."""
    import wx

    return [c.GetWindow().GetLabel() for line in w.banner_box.GetChildren() for c in line.GetSizer().GetChildren() if isinstance(c.GetWindow(), wx.StaticText)]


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
    """Every file under `root`, with its modification time and size."""
    out = {}
    for d, _, names in os.walk(root):
        for n in names:
            st = os.stat(os.path.join(d, n))
            out[os.path.relpath(os.path.join(d, n), root)] = (st.st_mtime_ns, st.st_size)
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
            (statement, positionals), = ses.offers()
            self.assertEqual((statement, positionals), ("Path", ["GND", "J_IN:2", "C_IN2:2", "U1:1"]))
            with open(ses.physics(), encoding="utf-8") as f:
                before = f.read()
            facts0 = check_facts(self.d)
            doc, rules = ses.add(statement, positionals, [("amps", "1")], "P2 test: the return of the input current (a test value)", ses.expect())
            self.assertTrue(doc["ok"], doc)
            with open(ses.physics(), encoding="utf-8") as f:
                self.assertEqual(f.read(), before + '\nPath("GND", "J_IN.2", "C_IN2.2", "U1.GND", amps = 1, source = "P2 test: the return of the input current (a test value)")\n')
            new = [f for f in check_facts(self.d) if (f["code"], f["message"]) not in {(g["code"], g["message"]) for g in facts0}]
            self.assertEqual([(f["code"], f["req"]) for f in new], [("path.no_temp_rise", "Path(GND:J_IN.2>C_IN2.2>U1.GND)")])
            self.assertIsNotNone(rules)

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
            expect = ses.expect()
            with open(ses.physics(), "a", encoding="utf-8") as f:
                f.write("\n# the model was here\n")
            with open(ses.physics(), encoding="utf-8") as f:
                theirs = f.read()
            sw = {f["name"]: f for f in {r["id"]: r for r in ses.rows()}["Net(SW)"]["fields"]}
            doc, rules = ses.set_field("Net(SW)", sw["volts"], "13", "a test value", expect)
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
            doc, rules = ses.set_field("Net(SW)", sw["volts"], "13", "P2 test: a test value", ses.expect())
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

    def test_a_window_whose_project_kicad_does_not_hold_acts_on_neither(self):
        """§34.3.1, the GUI pass's bug: KiCad holds another copy of flat/buck, whose board has the same name, while the
        window is this project's. Verify physics, Full check, Sync rules, both Jumps and Pick in order stop naming both
        projects, having asked KiCad only its open documents, and change no file of either; the window says KiCad
        holds another project and judges none of its edits. A Set writes the window's own physics file and rules, and
        its rules write asks KiCad's open project nothing more."""
        other = server.copy_flat(os.path.join(self.work, "other"))
        with Server(other, "buck") as s:
            s.open("sch")
            s.open("pcb")
            held = shim.doc_dir(actions.open_documents(s.client)[0])
            self.assertTrue(shim.same_dir(held, other), held)
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            self.assertEqual(ses.banners()[0], (f"KiCad has another project open ({held}), not this window's: the checks, Jump and Pick in order stop until this one is open in KiCad", None))
            board_stop = f"KiCad's open board is another project's ({held}/buck.kicad_pcb), not this window's ({self.d}): nothing was done in either project"
            sheet_stop = f"KiCad's open schematic is another project's ({held}), not this window's ({self.d}): nothing was done in either project"
            path = {r["id"]: r for r in ses.rows()}["Path(SW:U1.SW>L1.1)"]
            before = tree(self.d), tree(other)

            def jump_in(editor):
                ses.editor = editor
                return ses.jump(path["names"])

            for what, press, said in (
                ("Verify physics", ses.verify, board_stop),
                ("Full check", ses.full, board_stop),
                ("Sync rules", lambda: ses.sync(lambda lines: True), board_stop),
                ("Jump in the PCB editor", lambda: jump_in("pcb"), board_stop),
                ("Jump in the schematic editor", lambda: jump_in("sch"), sheet_stop),
                ("Pick in order", lambda: ses.pick([]), board_stop),
            ):
                with self.subTest(what):
                    s.client.calls.clear()
                    with self.assertRaises(shim.Stop) as e:
                        press()
                    self.assertEqual(str(e.exception), said)
                    self.assertEqual(s.client.calls, ["GetOpenDocuments"])
            self.assertEqual((tree(self.d), tree(other)), before, "neither project gained or changed a file")
            sw = {f["name"]: f for f in {r["id"]: r for r in ses.rows()}["Net(SW)"]["fields"]}
            s.client.calls.clear()
            doc, _ = ses.set_field("Net(SW)", sw["volts"], "13", "P2 test: a test value", ses.expect())
            self.assertTrue(doc["ok"], doc)
            self.assertEqual(canary_sha(os.path.join(self.d, "buck.kicad_dru")), doc["closure"]["sha"][:12])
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
                self.assertEqual(list(dict.fromkeys(r["id"] for r, _ in w.entries)), ["Net(SW)", "Path(SW:U1.SW>L1.1)", "Under(U1)"])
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

    def test_a_model_edit_made_while_a_dialog_is_open_is_not_written_over(self):
        """Item 8 through the window: the owner opens Set… on Net(SW)'s volts; while its dialog is open the model
        appends to the physics file and the window's poll reads the rows again (wx's timers fire under a modal loop);
        the owner's Set is then refused with `edit.conflict`, said to him, and the file is the model's."""
        import wx

        import window

        app = wx.App(False)
        told = []
        real = (window.SetDialog, window.ask)
        try:
            with Server(self.d, "buck") as s:
                s.open("pcb")
                w = window.PhysicsWindow(self.session(s))
                w.reload()
                at = [i for i, (r, f) in enumerate(w.entries) if r["id"] == "Net(SW)" and f and f["name"] == "volts"][0]
                w.physics.Select(at)
                theirs = []

                class Typing:
                    """The Set dialog while the owner types: the model writes and the window polls meanwhile."""

                    def __init__(self, parent, row, field):
                        self.answer = None

                    def __enter__(self):
                        return self

                    def __exit__(self, *exc):
                        return False

                    def CentreOnParent(self):
                        pass

                    def ShowModal(self):
                        with open(w.s.physics(), "a", encoding="utf-8") as f:
                            f.write("\n# the model wrote this while the dialog was open\n")
                        with open(w.s.physics(), encoding="utf-8") as f:
                            theirs.append(f.read())
                        w.on_poll()
                        self.answer = ("13", "P2 test: a test value")
                        return wx.ID_OK

                window.SetDialog = Typing
                window.ask = lambda parent, text, *a: told.append(text)
                w.on_set()
                self.assertEqual(len(told), 1)
                self.assertTrue(told[0].startswith("edit.conflict: "), told)
                with open(w.s.physics(), encoding="utf-8") as f:
                    self.assertEqual(f.read(), theirs[0])
                w.Destroy()
        finally:
            window.SetDialog, window.ask = real
            app.Destroy()

    def test_the_window_says_unsaved_board_edits_at_its_poll(self):
        """§34.3.3's "unsaved edits" while KiCad holds them: with no file changed, a track widened in KiCad shows
        "unsaved edits (board)" at the window's next poll, since KiCad's modified flag of the board changed."""
        import wx

        import window

        server.save_sheet(self.d, "buck")
        app = wx.App(False)
        try:
            with Server(self.d, "buck") as s:
                s.open("sch")
                s.open("pcb")
                w = window.PhysicsWindow(self.session(s))
                w.reload()
                self.assertFalse(any(t.startswith("unsaved edits") for t in said(w)), said(w))
                widen_a_track(s.client, 100000)
                w.on_poll()
                self.assertIn("unsaved edits (board): pcbc reads the saved files", said(w))
                w.Destroy()
        finally:
            app.Destroy()

    def test_a_physics_file_that_does_not_load_is_said_and_judges_no_board(self):
        """A physics file that does not parse: `spec show` answers with no rows and its error unbound, which the window
        says above them; the board's edits are not judged under it (no earlier run's lines are read), and once the file
        loads again they are judged afresh."""
        server.save_sheet(self.d, "buck")
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            widen_a_track(s.client, 100000)
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": True})
            with open(ses.physics(), encoding="utf-8") as f:
                good = f.read()
            with open(ses.physics(), "w", encoding="utf-8") as f:
                f.write(good + "\nthis is not starlark (\n")
            ses.refresh()
            self.assertEqual((ses.show["ok"], ses.rows()), (True, []))
            line = len(good.splitlines()) + 2
            self.assertTrue(ses.banners()[0][0].startswith(f"The physics file has an error: load.syntax (error) at buck.physics.star:{line}: "), ses.banners())
            widen_a_track(s.client, -100000)
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            with open(ses.physics(), "w", encoding="utf-8") as f:
                f.write(good)
            ses.refresh()
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False}, "the live board is the saved one again")
            widen_a_track(s.client, 100000)
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": True})

    def test_the_running_kicad_is_the_pinned_build(self):
        """§34.3.1: the window asks `GetKiCadBinaryPath` for kicad-cli once; on the pin it is the kicad-cli pcbc reads
        circuits with, so no banner says otherwise."""
        with Server(self.d, "buck") as s:
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.build, shim.KICAD_CLI)
            self.assertFalse(any(t.startswith("KiCad runs from another build") for t, _ in ses.banners()))

    def test_the_checklist_project_opens_with_no_edits(self):
        """CHECKLIST.md steps 15-27's project (`prepare.flat`): its sheet, saved by the pinned KiCad, opens unmodified
        and its board equal to the file, so the window shows no "unsaved edits" with nothing edited; the circuit is
        the one the physics file recorded."""
        into = tempfile.mkdtemp(prefix="pcbc-kicad-p2-owner-", dir=os.environ.get("PCBC_SCRATCH"))
        try:
            d = prepare.flat(into)
            with Server(d, "buck") as s:
                s.open("sch")
                s.open("pcb")
                ses = session.Session(s.client, d, "buck", server.PCBC)
                ses.refresh()
                self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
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

    def test_unsaved_edits_are_told_from_what_pcbc_reads(self):
        """§34.3.3 and item 2's last clause, headless: on a sheet the nightly saved (the corpus's sheet, of an older
        version, opens marked modified), right after opening neither the sheet nor the board has edits pcbc would not
        see; a Sync's push alone (which marks the board modified) adds none; a track's width changed in KiCad and not
        saved makes the board's `board.lines` differ from the saved file's; a label added to the sheet and not saved
        marks the sheet, and the window, scoped to it, says its net is an unsaved schematic change."""
        ed = server.PB["common.commands.editor_commands_pb2"]
        ty = server.PB["common.types.base_types_pb2"]
        server.save_sheet(self.d, "buck")
        with Server(self.d, "buck") as s:
            s.open("sch")
            s.open("pcb")
            ses = self.session(s)
            ses.refresh()
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            ses.sync(lambda lines: True)
            self.assertEqual(actions.modified(s.client, "buck.kicad_pcb"), "DMS_MODIFIED")
            self.assertEqual(ses.check_unsaved(), {"sheet": False, "board": False})
            widen_a_track(s.client, 100000)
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

# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window with no KiCad (§34.3.1, §34.11.1 row P2 items 11 and 12): an action becomes the project's
window or hands its request to the running one through the window's lock; requests are taken in order; a lock whose
holder died is free; 1 MB written to stdout by a window process does not block it (KiCad drains an action's pipe only
when it ends); and the wx window draws `spec show`'s rows (buck kicad-r1 with appendix A.2, recorded) without being
shown. Runs in the plugin's environment (wxPython, protobuf, pynng)."""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.dirname(HERE)
sys.path.insert(0, PLUGIN)
import entry  # noqa: E402
import session  # noqa: E402
import shim  # noqa: E402
from kiapi.client import PB, Refused  # noqa: E402

_types = PB["common.types.base_types_pb2"]
_editor = PB["common.commands.editor_commands_pb2"]


def fixture(name):
    with open(os.path.join(HERE, "fixtures", f"buck_kicad_r1.{name}.json"), encoding="utf-8") as f:
        return json.load(f)


class Headless:
    """KiCad's API as `kicad-cli api-server` answers the calls an action makes first: the open board's project, and
    `GetSelection` refused (§34.15: "GetSelection is not available in headless mode")."""

    def __init__(self, project):
        self.project = project
        self.calls = []

    def close(self):
        pass

    def call(self, command):
        name = command.DESCRIPTOR.name
        self.calls.append(name)
        if name == "GetOpenDocuments":
            doc = _types.DocumentSpecifier(type=_types.DOCTYPE_PCB, board_filename="buck.kicad_pcb")
            doc.project.CopyFrom(_types.ProjectSpecifier(name="buck", path=self.project))
            return _editor.GetOpenDocumentsResponse(documents=[doc] if command.type == _types.DOCTYPE_PCB else [])
        if name == "GetSelection":
            raise Refused(name, "AS_UNIMPLEMENTED", "GetSelection is not available in headless mode")
        if name == "GetPluginSettingsPath":
            return PB["common.commands.base_commands_pb2"].StringResponse(response=os.path.join(self.project, "settings"))
        raise AssertionError(f"an action's first steps do not call {name}")


class Owner:
    def __init__(self):
        self.opened = []
        self.messages = []

    def open_window(self, s, lock, request):
        self.opened.append((s, request))
        lock.close()

    def message(self, text):
        self.messages.append(text)


class TheHandOver(unittest.TestCase):
    def setUp(self):
        self.project = tempfile.mkdtemp(prefix="pcbc-kicad-window-", dir=os.environ.get("PCBC_SCRATCH"))

    def tearDown(self):
        shutil.rmtree(self.project, ignore_errors=True)

    def test_the_first_press_becomes_the_window(self):
        owner = Owner()
        code, said = entry.run("window", "pcb", lambda: Headless(self.project + "/"), owner.open_window, owner.message)
        self.assertEqual((code, said, owner.messages), (0, "the physics window closed", []))
        (s, request), = owner.opened
        self.assertEqual((s.project, s.stem, request["action"], request["editor"]), (self.project, "buck", "window", "pcb"))
        self.assertEqual(request["scope"]["notes"], ["KiCad refused GetSelection: AS_UNIMPLEMENTED GetSelection is not available in headless mode"])
        self.assertTrue(os.path.exists(os.path.join(self.project, ".pcbc", ".gitignore")))

    def test_a_press_while_the_window_runs_hands_its_request_over(self):
        held = session.take_lock(self.project)
        try:
            owner = Owner()
            for action in ("window", "verify"):
                code, said = entry.run(action, "pcb", lambda: Headless(self.project), owner.open_window, owner.message)
                self.assertEqual((code, said), (0, "handed to the project's physics window"))
            self.assertEqual(owner.opened, [])
            self.assertIsNone(session.take_lock(self.project), "the running window holds the lock")
            taken = session.take_requests(self.project)
            self.assertEqual([(r["action"], r["editor"]) for r in taken], [("window", "pcb"), ("verify", "pcb")])
            self.assertEqual(session.take_requests(self.project), [], "each request is taken once")
        finally:
            held.close()
        again = session.take_lock(self.project)
        self.assertIsNotNone(again, "a closed window frees the lock")
        again.close()

    def test_a_lock_whose_holder_died_is_free(self):
        code = f"import sys, time; sys.path.insert(0, {PLUGIN!r}); import session; l = session.take_lock({self.project!r}); print('held', flush=True); time.sleep(60)"
        p = subprocess.Popen([sys.executable, "-c", code], stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(p.stdout.readline().strip(), "held")
            self.assertIsNone(session.take_lock(self.project))
        finally:
            p.send_signal(signal.SIGKILL)
            p.wait()
            p.stdout.close()
        mine = session.take_lock(self.project)
        self.assertIsNotNone(mine, "the kernel drops a dead process's flock")
        with open(os.path.join(self.project, shim.WINDOW_LOCK), encoding="utf-8") as f:
            self.assertEqual(f.read().strip(), str(os.getpid()))
        mine.close()

    def test_a_located_pcbc_is_used_first_from_then_on(self):
        """Item 14's stored half: Locate pcbc's choice is saved under `GetPluginSettingsPath` and found first by the
        next process, ahead of `$PCBC_BIN`; with nothing found, every path tried is named."""
        kicad = Headless(self.project)
        found, why = session.find_pcbc(kicad)
        self.assertIsNone(found)
        self.assertTrue(why.startswith("no pcbc binary at "), why)
        chosen = os.path.join(self.project, "bin", "pcbc")
        os.makedirs(os.path.dirname(chosen))
        with open(chosen, "w", encoding="utf-8") as f:
            f.write("")
        session.save_pcbc(kicad, chosen)
        os.environ["PCBC_BIN"], before = sys.executable, os.environ.get("PCBC_BIN")
        try:
            self.assertEqual(session.find_pcbc(Headless(self.project)), (chosen, None))
        finally:
            if before is None:
                del os.environ["PCBC_BIN"]
            else:
                os.environ["PCBC_BIN"] = before

    def test_with_no_pcbc_the_window_offers_locate_and_runs_nothing(self):
        """Item 14: with no pcbc at the searched paths the window opens, says which paths it tried, offers Locate
        pcbc, and every button that would run pcbc stops with the same words."""
        kicad = Headless(self.project)
        found, why = session.find_pcbc(kicad)
        s = session.Session(kicad, self.project, "buck", found, why=why)
        self.assertIsNone(s.refresh())
        self.assertEqual(s.banners(), [(f"{why}: Locate pcbc", "locate")])
        for press in (s.verify, s.full, lambda: s.sync(lambda lines: True), s.init, s.accept, s.expect):
            with self.assertRaises(shim.Stop) as e:
                press()
            self.assertEqual(str(e.exception), f"{why}: Locate pcbc")
        self.assertEqual(kicad.calls, ["GetPluginSettingsPath"], "nothing reached KiCad or pcbc")

    def test_requests_are_taken_in_order_and_a_bad_one_dropped(self):
        for scope_net in ("A", "B"):
            session.hand_over(self.project, {"action": "window", "editor": "sch", "scope": {**shim.empty_scope(), "nets": [scope_net]}})
        with open(os.path.join(self.project, shim.WINDOW_REQUESTS, "00000000000000000000-0.json"), "w", encoding="utf-8") as f:
            f.write("not a request")
        taken = session.take_requests(self.project)
        self.assertEqual([r["scope"]["nets"] for r in taken], [["A"], ["B"]])
        self.assertEqual(os.listdir(os.path.join(self.project, shim.WINDOW_REQUESTS)), [])


class TheLog(unittest.TestCase):
    """Item 12: KiCad reads an action's output only when it ends; a window writing 1 MB to stdout does not block,
    since its first step sends stdout and stderr to the log. Without that step the same write blocks on the pipe."""

    MB = 1 << 20

    def child(self, logged):
        name = f"flood-{os.getpid()}"
        first = f"import entry; entry.log_to({name!r}); " if logged else ""
        code = f"import sys; sys.path.insert(0, {PLUGIN!r}); {first}print('x' * {self.MB}, flush=True); print('done', flush=True)"
        return subprocess.Popen([sys.executable, "-c", code], stdout=subprocess.PIPE, stderr=subprocess.PIPE), os.path.join(entry.LOG_DIR, f"{name}.log")

    def test_a_megabyte_to_stdout_does_not_block_the_window(self):
        p, log = self.child(logged=True)
        try:
            self.assertEqual(p.wait(timeout=20), 0)
        finally:
            p.kill()
            p.stdout.close()
            p.stderr.close()
        with open(log, encoding="utf-8") as f:
            text = f.read()
        self.assertEqual(text, "x" * self.MB + "\ndone\n")
        os.remove(log)

    def test_without_the_log_it_blocks(self):
        p, _ = self.child(logged=False)
        try:
            with self.assertRaises(subprocess.TimeoutExpired):
                p.wait(timeout=3)
        finally:
            p.kill()
            p.wait()
            p.stdout.close()
            p.stderr.close()


class AnotherProjectOpen:
    """KiCad holding another project, `other` (as the GUI pass had owner/flat/buck open beside owner/buck's window):
    its board, named as the window's is (`buck.kicad_pcb`), and its schematic; with `other` None, no editor open
    (`AS_UNHANDLED`, as KiCad answers then). Every call is recorded, and any call but GetOpenDocuments fails the test."""

    def __init__(self, other):
        self.other = other
        self.calls = []

    def close(self):
        pass

    def call(self, command):
        name = command.DESCRIPTOR.name
        self.calls.append(name)
        if name != "GetOpenDocuments":
            raise AssertionError(f"the window asked KiCad {name} while KiCad holds another project")
        if self.other is None:
            raise Refused(name, "AS_UNHANDLED", "no handler for this request")
        if command.type == _types.DOCTYPE_PCB:
            doc = _types.DocumentSpecifier(type=_types.DOCTYPE_PCB, board_filename="buck.kicad_pcb")
            doc.project.CopyFrom(_types.ProjectSpecifier(name="buck", path=self.other))
        else:
            doc = _types.DocumentSpecifier(type=_types.DOCTYPE_SCHEMATIC)
            doc.project.CopyFrom(_types.ProjectSpecifier(name="buck", path=self.other + "/"))
        return _editor.GetOpenDocumentsResponse(documents=[doc])


def tree(root):
    """Every file under `root`, with its modification time and size."""
    out = {}
    for d, _, names in os.walk(root):
        for n in names:
            st = os.stat(os.path.join(d, n))
            out[os.path.relpath(os.path.join(d, n), root)] = (st.st_mtime_ns, st.st_size)
    return out


# A pcbc that logs each run beside itself and answers as compile does for a project KiCad holds a lock on.
FAKE_PCBC = """import json, sys
with open(sys.argv[0] + ".log", "a", encoding="utf-8") as f:
    f.write(" ".join(sys.argv[1:]) + "\\n")
print(json.dumps({"ok": True, "written": [], "facts": [{"code": "project.open_in_kicad", "severity": "warning", "message": "KiCad holds ~buck.kicad_pro.lck"}], "block": {"sha": "0" * 64}}))
"""


class AWindowWhoseProjectKiCadDoesNotHold(unittest.TestCase):
    """§34.3.1, the GUI pass's bug: owner/buck's window left open while KiCad holds owner/flat/buck, whose board is
    also `buck.kicad_pcb`. Every action in the window stops before it asks KiCad anything but its open documents, in
    words naming both projects; pcbc does not run and neither project gains or changes a file. Above its rows the
    window says KiCad holds another project, and it judges none of that project's edits. A write's rules write leaves
    KiCad's open project alone."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="pcbc-kicad-elsewhere-", dir=os.environ.get("PCBC_SCRATCH"))
        self.owner = os.path.join(self.work, "owner", "buck")
        self.other = os.path.join(self.work, "owner", "flat", "buck")
        for d in (self.owner, self.other):
            os.makedirs(d)
            for name in ("buck.kicad_pcb", "buck.physics.star"):
                with open(os.path.join(d, name), "w", encoding="utf-8") as f:
                    f.write(f"{d}\n")
        self.pcbc = os.path.join(self.work, "bin", "pcbc")
        os.makedirs(os.path.dirname(self.pcbc))
        with open(self.pcbc, "w", encoding="utf-8") as f:
            f.write(f"#!{sys.executable}\n{FAKE_PCBC}")
        os.chmod(self.pcbc, 0o755)
        self.kicad = AnotherProjectOpen(self.other)
        self.s = session.Session(self.kicad, self.owner, "buck", self.pcbc)
        self.board_stop = f"KiCad's open board is another project's ({self.other}/buck.kicad_pcb), not this window's ({self.owner}): nothing was done in either project"

    def tearDown(self):
        shutil.rmtree(self.work, ignore_errors=True)

    def pcbc_runs(self):
        if not os.path.exists(self.pcbc + ".log"):
            return []
        with open(self.pcbc + ".log", encoding="utf-8") as f:
            return f.read().splitlines()

    def test_every_action_stops_naming_both_projects_and_touches_neither(self):
        sheet_stop = f"KiCad's open schematic is another project's ({self.other}), not this window's ({self.owner}): nothing was done in either project"
        names = {"nets": ["SW"], "pads": ["U1.SW", "L1.1"], "parts": []}
        asked = []
        before = tree(self.owner), tree(self.other)

        def jump_in(editor):
            self.s.editor = editor
            return self.s.jump(names)

        for what, press, said in (
            ("Verify physics", self.s.verify, self.board_stop),
            ("Full check", self.s.full, self.board_stop),
            ("Sync rules", lambda: self.s.sync(asked.append), self.board_stop),
            ("Jump in the PCB editor", lambda: jump_in("pcb"), self.board_stop),
            ("Jump in the schematic editor", lambda: jump_in("sch"), sheet_stop),
            ("a finding's Jump", lambda: self.s.jump_finding({"jump": ["0f0e0d0c-0000-0000-0000-000000000000"]}), self.board_stop),
            ("Pick in order", lambda: self.s.pick([]), self.board_stop),
        ):
            with self.subTest(what):
                self.kicad.calls.clear()
                with self.assertRaises(shim.Stop) as e:
                    press()
                self.assertEqual(str(e.exception), said)
                self.assertEqual(self.kicad.calls, ["GetOpenDocuments"], "KiCad was asked nothing else")
        self.assertEqual(asked, [], "Sync listed nothing to approve")
        self.assertEqual(self.pcbc_runs(), [], "pcbc never ran")
        self.assertEqual((tree(self.owner), tree(self.other)), before, "neither project gained or changed a file")

    def test_the_window_says_kicad_holds_another_project_and_judges_none_of_its_edits(self):
        self.s.show, self.s.lang = fixture("show"), {"physics": {"gap": [], "statements": []}}
        self.assertEqual(self.s.check_unsaved(), {"sheet": False, "board": False})
        self.assertEqual(self.kicad.calls, ["GetOpenDocuments", "GetOpenDocuments"], "no modified flag and no live board of the other project's")
        self.assertEqual(self.s.banners()[0], (f"KiCad has another project open ({self.other}), not this window's: the checks, Jump and Pick in order stop until this one is open in KiCad", None))
        self.assertFalse(self.s.edits_changed(), "KiCad holds the same as at the last look")
        self.kicad.other = None
        self.assertTrue(self.s.edits_changed(), "KiCad closed the other project: the window draws again")
        self.s.check_unsaved()
        self.assertEqual(self.s.banners()[0], ("No KiCad editor has this window's project open: the checks, Jump and Pick in order stop until one does", None))
        with self.assertRaises(shim.Stop) as e:
            self.s.verify()
        self.assertEqual(str(e.exception), f"KiCad has no board open (this window's project is {self.owner}): nothing was done")
        self.assertEqual(self.pcbc_runs(), [])

    def test_a_writes_rules_write_leaves_kicads_open_project_alone(self):
        """A Set, Add or Remove writes the window's own files (pcbc's verb, then compile); the rules write's live steps,
        whose calls act on whatever project KiCad holds, wait, and its note names both projects."""
        r = self.s.rules_write()
        self.assertEqual(self.pcbc_runs(), [f"compile {self.owner} --write-rules --json"])
        self.assertIn(f"pcbc's classes go to KiCad at the next Sync rules in the PCB editor: KiCad's open board is another project's ({self.other}/buck.kicad_pcb), not this window's ({self.owner})", r.notes)
        self.assertEqual(self.kicad.calls, ["GetOpenDocuments"], "no class, pattern or rules call reached KiCad's open project")

    def test_the_wx_window_says_the_stop_on_its_status_line(self):
        import wx

        import window

        made = wx.GetApp() is None
        app = wx.App(False) if made else wx.GetApp()
        w = window.PhysicsWindow(self.s)
        try:
            w.guarded(w.on_verify)
            self.assertEqual(w.status.GetStatusText(), self.board_stop)
            self.assertEqual(self.pcbc_runs(), [])
        finally:
            w.Destroy()
            if made:
                app.Destroy()


class FakeSession:
    """A session holding what pcbc and KiCad answered for buck kicad-r1 with appendix A.2 (`fixtures/`)."""

    def __init__(self):
        self.project = "<work>/flat/buck"
        self.stem = "buck"
        self.pcbc = "/pcbc"
        self.editor = "pcb"
        self.scope = {**shim.empty_scope(), "nets": ["SW"]}
        self.show = fixture("show")
        self.lang = {"physics": {"gap": [{"statement": "Net", "field": "kind"}], "statements": []}}
        self.findings = None
        self.missing = False
        self.unsaved = {"sheet": False, "board": True}

    def rows(self):
        return shim.physics_rows(self.show, shim.gap_fields(self.lang))

    def banners(self):
        return shim.banners(self.show, self.editor, self.unsaved)


def banner_texts(w, wx):
    return [c.GetWindow().GetLabel() for line in w.banner_box.GetChildren() for c in line.GetSizer().GetChildren() if isinstance(c.GetWindow(), wx.StaticText)]


class TheWxWindow(unittest.TestCase):
    """The window's widgets, made and drawn but never shown."""

    @classmethod
    def setUpClass(cls):
        import wx

        cls.wx = wx
        cls.app = wx.App(False)

    def window(self, show=None):
        import window

        s = FakeSession()
        if show is not None:
            s.show = show
        w = window.PhysicsWindow(s)
        w.draw()
        return w

    def test_it_draws_a_row_per_statement_per_fact_and_per_field(self):
        w = self.window()
        rows = shim.physics_rows(fixture("show"), set())
        self.assertEqual(w.physics.GetItemCount(), len(rows) + sum(len(r["facts"]) + len(r["fields"]) for r in rows))
        net_sw = [i for i, (r, f) in enumerate(w.entries) if r["id"] == "Net(SW)" and f is None][0]
        self.assertTrue(w.physics.GetItemText(net_sw + 1, 1).startswith("switch.no_input (warning) at buck.physics.star:16: "))
        self.assertEqual(w.physics.GetItemText(0, 0), "Board")
        net_sw = [i for i, (r, f) in enumerate(w.entries) if r["id"] == "Net(SW)" and f is None][0]
        self.assertEqual(w.physics.GetItemText(net_sw, 3), "buck.physics.star:16")
        self.assertIn("clearance not_checked; span pass (live fast)", w.physics.GetItemText(net_sw, 4))
        volts = [i for i, (r, f) in enumerate(w.entries) if r["id"] == "Net(SW)" and f and f["name"] == "volts"][0]
        self.assertEqual(w.physics.GetItemText(volts, 1), "volts = 12")
        self.assertTrue(w.physics.GetItemText(volts, 2).startswith("a synchronous buck's switch node"))
        self.assertEqual(w.scope_text.GetLabel(), "Scope: nets SW. A Path's pads come by shift-click or Pick in order.")
        e = fixture("show")["editable"]
        self.assertEqual(w.status.GetStatusText(), f"{e['fields']} of {e['of']} field(s) editable; closure {fixture('show')['closure']['sha'][:12]}")
        w.Destroy()

    def test_it_says_its_banners_and_never_shows_itself(self):
        w = self.window()
        self.assertEqual(banner_texts(w, self.wx), ["KiCad has no pcbc rules yet", "unsaved edits (board): pcbc reads the saved files"])
        self.assertFalse(w.IsShown())
        w.Destroy()

    def test_a_physics_file_that_does_not_parse_is_said_above_no_rows(self):
        """`spec show` on a file that does not parse answers ok, with no rows and its error unbound (as pcbc answered
        for A.2 with a line of text appended): the window says the error first and draws no row."""
        error = {"code": "load.syntax", "severity": "error", "message": "Parse error: unexpected new line", "at": {"file": "buck.physics.star", "line": 75, "col": 6}}
        w = self.window({**fixture("show"), "statements": [], "unbound": [error], "facts": [error]})
        self.assertEqual(banner_texts(w, self.wx)[0], "The physics file has an error: load.syntax (error) at buck.physics.star:75: Parse error: unexpected new line")
        self.assertEqual(w.physics.GetItemCount(), 0)
        w.Destroy()

    def test_a_stop_is_said_in_the_window_and_on_its_status_line(self):
        w = self.window()

        def refuse():
            raise shim.Stop("Net(SW) volts: the window writes a number only with its source (§34.3.4): fill in Source")

        w.guarded(refuse)
        self.assertEqual(w.status.GetStatusText(), "Net(SW) volts: the window writes a number only with its source (§34.3.4): fill in Source")
        self.assertEqual(w.notes.GetLabel(), w.status.GetStatusText())
        w.guarded(lambda: {}["missing"])
        self.assertEqual(w.status.GetStatusText(), "the plugin failed: KeyError: 'missing'")
        w.Destroy()

    def test_the_set_dialog_offers_gap_only_where_it_may_stand(self):
        import window

        rows = {r["id"]: r for r in shim.physics_rows(fixture("show"), {("Net", "kind")})}
        sw = {f["name"]: f for f in rows["Net(SW)"]["fields"]}
        for name, gap in (("kind", True), ("volts", False)):
            d = window.SetDialog(None, rows["Net(SW)"], sw[name])
            labels = [c.GetLabel() for c in d.GetChildren() if isinstance(c, self.wx.Button)]
            self.assertEqual("GAP" in labels, gap, name)
            self.assertEqual(labels[0], "Set")
            d.Destroy()


if __name__ == "__main__":
    unittest.main()

# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window with no KiCad (§34.3.1, §34.11.1 row P2 items 11 and 12): an action becomes the project's
window or hands its request to the running one through the window's lock; requests are taken in order; a lock whose
holder died is free; 1 MB written to stdout by a window process does not block it (KiCad drains an action's pipe only
when it ends) and a log at its cap begins again; the wx window draws `spec show`'s rows (buck kicad-r1 with appendix
A.2, recorded) without being shown; and a window whose KiCad is gone ends and frees the lock, saying a failure that
holds once. Runs in the plugin's environment (wxPython, protobuf, pynng)."""
import contextlib
import io
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

import pynng
from google.protobuf import descriptor_pool, empty_pb2, message_factory

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.dirname(HERE)
sys.path.insert(0, PLUGIN)
import entry  # noqa: E402
import flows  # noqa: E402
import session  # noqa: E402
import shim  # noqa: E402
from kiapi.client import PB, Client, Refused, Unanswered, envelope_pb2  # noqa: E402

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


@contextlib.contextmanager
def a_machine_with_no_pcbc(home):
    """The machine as one with no pcbc installed, for `session.find_pcbc`: `~` is `home` (an empty directory),
    `$PCBC_BIN` is unset and `/usr/local/bin/pcbc` reads as absent, so only a path a test saves is found. The owner's
    machine has pcbc at `~/.cargo/bin/pcbc` (CHECKLIST.md step 0.1)."""
    is_file = os.path.isfile
    env = {k: v for k, v in os.environ.items() if k != "PCBC_BIN"}
    env["HOME"] = home
    with mock.patch.dict(os.environ, env, clear=True), mock.patch("os.path.isfile", lambda p: p != "/usr/local/bin/pcbc" and is_file(p)):
        yield


class TheHandOver(unittest.TestCase):
    def setUp(self):
        self.project = tempfile.mkdtemp(prefix="pcbc-kicad-window-", dir=os.environ.get("PCBC_SCRATCH"))
        self.home = os.path.join(self.project, "home")
        os.makedirs(self.home)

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
            for action in ("window", "check"):
                code, said = entry.run(action, "pcb", lambda: Headless(self.project), owner.open_window, owner.message)
                self.assertEqual((code, said), (0, "handed to the project's physics window"))
            self.assertEqual(owner.opened, [])
            self.assertIsNone(session.take_lock(self.project), "the running window holds the lock")
            taken = session.take_requests(self.project)
            self.assertEqual([(r["action"], r.get("editor"), why) for r, why in taken], [("window", "pcb", None), ("check", None, None)])
            self.assertTrue(all(r["id"].startswith("kicad-") for r, _ in taken), "a press writes the one request format, with an id")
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
        with a_machine_with_no_pcbc(self.home):
            found, why = session.find_pcbc(kicad)
            self.assertIsNone(found)
            self.assertEqual(why, f"no pcbc binary at {self.home}/.cargo/bin/pcbc, /usr/local/bin/pcbc")
            chosen = os.path.join(self.project, "bin", "pcbc")
            os.makedirs(os.path.dirname(chosen))
            with open(chosen, "w", encoding="utf-8") as f:
                f.write("")
            session.save_pcbc(kicad, chosen)
            os.environ["PCBC_BIN"] = sys.executable
            self.assertEqual(session.find_pcbc(Headless(self.project)), (chosen, None))

    def test_with_no_pcbc_the_window_offers_locate_and_runs_nothing(self):
        """Item 14: with no pcbc at the searched paths the window opens, says which paths it tried, offers Locate
        pcbc, and every button that would run pcbc stops with the same words."""
        kicad = Headless(self.project)
        with a_machine_with_no_pcbc(self.home):
            found, why = session.find_pcbc(kicad)
        s = session.Session(kicad, self.project, "buck", found, why=why)
        self.assertIsNone(s.refresh())
        self.assertEqual(s.banners(), [("pcbc.missing", why, "locate")])
        doc = s.document()
        self.assertEqual(doc["attention"], [{"key": "pcbc.missing", "text": why, "action": "locate"}])
        for action, fields in (("check", {}), ("sync", {}), ("init", {}), ("accept", {}), ("set", {"key": "Net(SW).volts", "value": "13", "cite": "c", "expect": "e"}),
                               ("remove", {"key": "Net(SW)", "expect": "e"}), ("jump", {"key": "Net(SW)"})):
            s.dispatch({"action": action, "id": f"agent-{action}", **fields})
            self.assertEqual(s.activity[-1]["result"], f"{why}: Locate pcbc", action)
            with open(os.path.join(self.project, shim.WINDOW_RESPONSES, f"agent-{action}.json"), encoding="utf-8") as f:
                self.assertEqual(json.load(f)["state"], "refused", action)
        with self.assertRaises(shim.Stop) as e:
            s.expect()
        self.assertEqual(str(e.exception), f"{why}: Locate pcbc")
        self.assertEqual(kicad.calls, ["GetPluginSettingsPath"], "nothing reached KiCad or pcbc")

    def test_requests_are_taken_in_order_and_a_bad_one_answered(self):
        """Requests are taken oldest first; one that is no request is taken all the same and answered refused under
        its file's name, so nothing is dropped silently (docs/window-redesign.md §5)."""
        for scope_net in ("A", "B"):
            session.hand_over(self.project, {"id": f"r-{scope_net}", "action": "window", "editor": "sch", "scope": {**shim.empty_scope(), "nets": [scope_net]}})
        with open(os.path.join(self.project, shim.WINDOW_REQUESTS, "00000000000000000000-0.json"), "w", encoding="utf-8") as f:
            f.write("not a request")
        taken = session.take_requests(self.project)
        self.assertEqual([(r["id"], why[:8] if why else None) for r, why in taken], [("00000000000000000000-0", "not JSON"), ("r-A", None), ("r-B", None)])
        self.assertEqual([r["scope"]["nets"] for r, why in taken if not why], [["A"], ["B"]])
        self.assertEqual(os.listdir(os.path.join(self.project, shim.WINDOW_REQUESTS)), [])
        s = session.Session(Headless(self.project), self.project, "buck", None, why="no pcbc")
        with open(os.path.join(self.project, shim.WINDOW_REQUESTS, "00000000000000000001-0.json"), "w", encoding="utf-8") as f:
            f.write('{"schema": "pcbc.window.request/1", "id": "bad-1", "action": "verify"}')
        s.look_pending = True
        s.tick()
        with open(os.path.join(self.project, shim.WINDOW_RESPONSES, "bad-1.json"), encoding="utf-8") as f:
            answer = json.load(f)
        self.assertEqual((answer["state"], answer["said"][:24]), ("refused", "action 'verify' is none "))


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

    def test_a_log_at_its_cap_begins_again(self):
        """A window that runs for days keeps two logs at most: at the first line end past the cap the log becomes
        `.log.1`, the one before dropped, and a new one begins. With a cap of 2000 and lines of 10 characters, 1010
        lines leave lines 800-999 in `.log.1` and 1000-1009 in the log."""
        name = f"cap-{os.getpid()}"
        code = f"import sys; sys.path.insert(0, {PLUGIN!r}); import entry; entry.LOG_CAP = 2000; entry.log_to({name!r})\nfor i in range(1010):\n    print(f'line {{i:04d}}')\n"
        p = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, timeout=20)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, "", ""))
        log = os.path.join(entry.LOG_DIR, f"{name}.log")
        try:
            with open(log + ".1", encoding="utf-8") as f:
                self.assertEqual(f.read(), "".join(f"line {i:04d}\n" for i in range(800, 1000)))
            with open(log, encoding="utf-8") as f:
                self.assertEqual(f.read(), "".join(f"line {i:04d}\n" for i in range(1000, 1010)))
        finally:
            for path in (log, log + ".1"):
                if os.path.exists(path):
                    os.remove(path)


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
    words naming both projects; pcbc does not run, and neither project gains or changes a file but the window's own
    document (`.pcbc/window/`, docs/window-redesign.md §8). Above its rows the window says KiCad holds another project,
    and it judges none of that project's edits. A write's rules write leaves KiCad's open project alone."""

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
        self.s.show, self.s.lang = fixture("show"), {"physics": {"gap": [], "statements": []}}
        self.s.record = {"open": [{"kind": "verdict", "req": "Under(U1)", "property": "under", "fact": "under U1", "facts": [], "numbers": {},
                                   "places": [{"file": "buck.kicad_pcb", "item": "Footprint U1", "uuid": "0f0e0d0c-0000-0000-0000-000000000000"}], "physics": None}], "facts": []}
        finding = shim.findings(self.s.record)[0]["key"]
        before = tree(self.owner), tree(self.other)
        picked = []

        def press(action, **fields):
            return lambda: self.s.dispatch({"action": action, "id": self.s.owner_id(), **fields})

        def jump_in(editor):
            self.s.editor = editor
            return press("jump", key="Path(SW:U1.SW>L1.1)")()

        for what, act, said in (
            ("Check", press("check"), f"stopped: {self.board_stop}"),
            ("Sync rules", press("sync"), f"stopped: {self.board_stop}"),
            ("Jump in the PCB editor", lambda: jump_in("pcb"), f"Path(SW:U1.SW>L1.1): {self.board_stop}"),
            ("Jump in the schematic editor", lambda: jump_in("sch"), f"Path(SW:U1.SW>L1.1): {sheet_stop}"),
            ("a finding's Jump", press("jump", key=finding), f"{finding}: {self.board_stop}"),
        ):
            with self.subTest(what):
                self.kicad.calls.clear()
                act()
                self.assertEqual(self.s.activity[-1]["result"], said)
                self.assertEqual(self.kicad.calls, ["GetOpenDocuments"], "KiCad was asked nothing else")
        self.kicad.calls.clear()
        self.s.pick([], lambda order, nets, refused: picked.append(refused))
        self.assertEqual((picked, self.kicad.calls), ([self.board_stop], ["GetOpenDocuments"]), "Pick pads in order")
        self.assertIsNone(self.s.question, "Sync listed nothing to approve")
        self.assertEqual(self.pcbc_runs(), [], "pcbc never ran")
        after = tree(self.owner)
        self.assertEqual(sorted(set(after) - set(before[0])), [".pcbc/.gitignore", ".pcbc/window/state.json"], "the window's own document alone")
        self.assertEqual({k: v for k, v in after.items() if not k.startswith(".pcbc/")}, before[0])
        self.assertEqual(tree(self.other), before[1], "the other project gained or changed no file")

    def test_the_window_says_kicad_holds_another_project_and_judges_none_of_its_edits(self):
        self.s.show, self.s.lang = fixture("show"), {"physics": {"gap": [], "statements": []}}
        self.assertEqual(self.s.judge_kicad(), {"sheet": False, "live_sha": None})
        self.assertEqual(self.kicad.calls, ["GetOpenDocuments", "GetOpenDocuments"], "no modified flag and no live board of the other project's")
        self.assertEqual(self.s.banners()[0], ("kicad.project", f"KiCad has another project open ({self.other}), not this window's: the checks, Jump and Pick in order stop until this one is open in KiCad", None))
        self.assertFalse(self.s.kicad_changed(), "KiCad holds the same as at the last look")
        self.kicad.other = None
        self.assertTrue(self.s.kicad_changed(), "KiCad closed the other project: the window draws again")
        self.s.judge_kicad()
        self.assertEqual(self.s.banners()[0], ("kicad.project", "No KiCad editor has this window's project open: the checks, Jump and Pick in order stop until one does", None))
        self.s.dispatch({"action": "check", "id": "owner-1"})
        self.assertEqual(self.s.activity[-1]["result"], f"stopped: KiCad has no board open (this window's project is {self.owner}): nothing was done")
        self.assertEqual(self.pcbc_runs(), [])

    def test_a_writes_rules_write_leaves_kicads_open_project_alone(self):
        """A Set, Add or Remove writes the window's own files (pcbc's verb, then compile); the rules write's live steps,
        whose calls act on whatever project KiCad holds, wait, and its note names both projects."""
        r = flows.rules_write(self.s.ipc, self.s.pcbc, self.s.project, self.s.stem)
        self.assertEqual(self.pcbc_runs(), [f"compile {self.owner} --write-rules --json"])
        self.assertIn(f"pcbc's classes go to KiCad at the next Sync rules in the PCB editor: KiCad's open board is another project's ({self.other}/buck.kicad_pcb), not this window's ({self.owner})", r.notes)
        self.assertEqual(self.kicad.calls, ["GetOpenDocuments"], "no class, pattern or rules call reached KiCad's open project")

    def test_the_wx_window_says_the_stop_in_its_run_strip_and_activity(self):
        """E replaces the status bar (docs/window-redesign.md §1 E): a Check that stops says so there and in
        Activity."""
        import wx

        import window

        made = wx.GetApp() is None
        app = wx.App(False) if made else wx.GetApp()
        w = window.PhysicsWindow(self.s)
        self.s.publish_to = w.render
        try:
            w.press("check")
            self.assertIn(f"check: {self.board_stop}", w.run_counts.GetValue())
            last = w.activity.GetItemCount() - 1
            self.assertEqual((w.activity.GetTextValue(last, 2), w.activity.GetTextValue(last, 3)), ("Check", f"stopped: {self.board_stop}"))
            self.assertEqual(self.pcbc_runs(), [])
        finally:
            w.Destroy()
            if made:
                app.Destroy()


def lang():
    """`pcbc lang --json`'s statements as the window reads them for Add requirement… (a cut of the pin's)."""
    return {"physics": {"gap": [{"statement": "Net", "field": "kind"}], "statements": [
        {"statement": "Ground", "role": "net", "doc": "States nets of the sheet as grounds.", "positional": [], "variadic": {"name": "nets"}, "named": [{"name": "source", "schema": {"kind": "string"}}]},
        {"statement": "Net", "role": "net", "doc": "A net's kind and voltage.", "positional": [{"name": "net"}], "named": [
            {"name": "kind", "required": False, "absent": None, "schema": {"kind": "string", "enum": ["signal", "switch", "analog"]}, "type": "one of signal, switch, analog", "doc": "what kind of net"},
            {"name": "volts", "required": False, "absent": None, "schema": {"kind": "number", "unit": "V"}, "type": "number (V)", "doc": "its voltage"},
            {"name": "source", "schema": {"kind": "string"}}]},
        {"statement": "Under", "role": "requirement", "doc": "A part whose copper under it must hold a net or keep clear of one. " * 7, "positional": [{"name": "part"}],
         "named": [{"name": "nets", "required": True, "schema": {"kind": "list", "of": {"kind": "net"}}, "type": "list of nets", "doc": "the nets"}, {"name": "source", "schema": {"kind": "string"}}]},
    ]}}


class FakeSession:
    """The window's session, standing in for `session.Session` (docs/window-redesign.md §1): documents built by
    `shim.state_doc` from what pcbc and KiCad answered for buck kicad-r1 with appendix A.2 (`fixtures/`); every
    press recorded, none reaching pcbc or KiCad."""

    def __init__(self):
        self.project = "<work>/flat/buck"
        self.stem = "buck"
        self.lang = lang()
        self.gone = None
        self.requests = []
        self.ui = {}
        self.n = 0
        self.show = fixture("show")
        self.scope = {**shim.empty_scope(), "nets": ["SW"]}

    def doc(self, show=None, **raw):
        show = self.show if show is None else show
        extra = {k: raw.pop(k) for k in ("changed", "queued") if k in raw}
        d = shim.state_doc({"seq": 1, "pid": 1, "project": self.project, "show": show, "gaps": shim.gap_fields(self.lang), "record": fixture("verify_live"),
                            "record_at": "2026-11-29 18:13:56", "scope": self.scope, "attention": shim.waiting(raw.get("question")) + shim.banners(show, "pcb", False),
                            "offers": shim.add_offers(self.scope, show.get("statements", []), None), **raw})
        d["changed"] = extra.get("changed", [])
        d["queued"] = extra.get("queued", [])
        return d

    def owner_id(self):
        self.n += 1
        return f"owner-{self.n}"

    def dispatch(self, request):
        self.requests.append(request)

    def set_ui(self, **ui):
        self.ui.update(ui)

    def tick(self):
        pass

    def stop(self):
        self.stopped = True

    def pick(self, order, done):
        done(order + [["L1", "2"]], {"L1:2": "5V"}, None)

    def locate(self, chosen):
        self.requests.append({"action": "locate", "chosen": chosen})


def attention_texts(w, wx):
    return [c.GetWindow().GetLabel() for line in w.attention_box.GetChildren() for c in line.GetSizer().GetChildren() if isinstance(c.GetWindow(), wx.StaticText)]


class NoModal:
    """While held, a modal dialog fails the test: no button handler opens one (docs/window-redesign.md §5)."""

    def __enter__(self):
        import wx

        self.patch = mock.patch.object(wx.Dialog, "ShowModal", side_effect=AssertionError("a modal dialog was opened"))
        self.patch.start()
        return self

    def __exit__(self, *exc):
        self.patch.stop()
        return False


class TheWxWindow(unittest.TestCase):
    """The window's widgets, made and drawn from documents, never shown."""

    @classmethod
    def setUpClass(cls):
        import wx

        cls.wx = wx
        cls.app = wx.App(False)

    def window(self, display=None, **raw):
        """The window drawn from the fake session's document. With `display`, it opens as a press would on a display
        that many points wide: it sizes itself to the display and places its own sash."""
        import window

        s = FakeSession()
        with mock.patch.object(window, "pointer_area", return_value=(0, 0, display, 900)) if display else contextlib.nullcontext():
            w = window.PhysicsWindow(s)
        w.render(s.doc(**raw))
        if display:
            w.SendSizeEvent()
        return w

    def pane_cut(self, w):
        """How many points of the detail page's shown controls lie right of the pane's visible edge."""
        shown = [c for c in w.pages[w.page].GetChildren() if c.IsShown()]
        edge = w.detail.GetScreenRect().GetLeft() + w.detail.GetClientSize().width
        return max(c.GetScreenRect().GetRight() + 1 for c in shown) - edge

    def node(self, w, key):
        item = w.model.item(key)
        return [w.model.GetValue(item, col) for col in range(w.model.GetColumnCount())]

    def test_it_draws_a_row_per_statement_check_fact_and_input(self):
        w = self.window()
        top = self.wx.dataview.DataViewItemArray()
        w.model.GetChildren(self.wx.dataview.NullDataViewItem, top)
        self.assertEqual([w.model.key(i) for i in top][:3], ["Board", "Ground(GND)", "Rail(VIN)"])
        self.assertEqual(len(top), 14)
        self.assertEqual(len(w.model.nodes), len(shim.tree_nodes(w.doc)))
        self.assertEqual(self.node(w, "Net(SW)"), ["Net SW", "", "", "1 pass", ""])
        self.assertEqual(self.node(w, "Net(SW)!0")[::3], ["switch.no_input", "warning"])
        self.assertEqual(self.node(w, "Net(SW).volts"), ["volts", "12 V", "", "", "own"])
        self.assertEqual(self.node(w, "Path(SW:U1.SW>L1.1)#current"), ["current", "≥ 0.781437 mm", "0.5 mm", "FAIL", "pcbc"])
        self.assertEqual([w.tree.GetColumn(i).GetTitle() for i in range(5)], ["Requirement", "Required", "Measured", "Status", "By"])
        self.assertTrue(w.tree.IsExpanded(w.model.item("Net(SW)")))
        self.assertFalse(w.tree.IsExpanded(w.model.item("Net(SW).~")), "the inputs not stated stay closed")
        self.assertEqual(w.scope_text.GetLabel(), "Scope: nets SW")
        self.assertEqual(w.scope_text.GetToolTipText(), shim.SCOPE_HINT)
        self.assertEqual(w.run_line.GetValue(), "Verdicts: Check · live board, saved sheet and project · 2026-11-29 18:13:56 · current")
        self.assertEqual(w.run_counts.GetValue(), "12 checks on 9 requirements: 6 pass · 4 FAIL · 2 not checked · 8 owed · 57 errors, 73 warnings")
        self.assertEqual((w.book.GetPageText(1), w.findings.GetItemCount()), ("Findings 57 E · 73 W", 133))
        self.assertEqual(w.findings_head.GetLabel(), "From the Check record of 2026-11-29 18:13:56")
        w.Destroy()

    def test_it_says_its_attention_list_and_never_shows_itself(self):
        w = self.window()
        self.assertEqual(attention_texts(w, self.wx), ["KiCad has no pcbc rules yet"])
        self.assertFalse(w.IsShown())
        w.Destroy()

    def test_a_physics_file_that_does_not_parse_is_said_above_no_rows(self):
        """`spec show` on a file that does not parse answers ok, with no rows and its error unbound (as pcbc answered
        for A.2 with a line of text appended): the window says the error first and draws no row."""
        error = {"code": "load.syntax", "severity": "error", "message": "Parse error: unexpected new line", "at": {"file": "buck.physics.star", "line": 75, "col": 6}}
        w = self.window(show={**fixture("show"), "statements": [], "unbound": [error], "facts": [error]})
        self.assertEqual(attention_texts(w, self.wx)[0], "The physics file has an error: load.syntax (error) at buck.physics.star:75: Parse error: unexpected new line")
        self.assertEqual(w.model.nodes, {})
        w.Destroy()

    def test_a_stop_is_said_in_the_window(self):
        w = self.window()

        def refuse():
            raise shim.Stop("Net(SW) volts: the window writes a number only with its source (§34.3.4): fill in Source")

        w.guarded(refuse)
        self.assertEqual(w.notice.GetValue(), "Net(SW) volts: the window writes a number only with its source (§34.3.4): fill in Source")
        w.guarded(lambda: {}["missing"])
        self.assertEqual(w.notice.GetValue(), "the plugin failed: KeyError: 'missing' (traceback in the log)")
        w.Destroy()

    def test_many_errors_say_the_first_few_and_show_all_lists_them_in_the_detail_pane(self):
        """CHECKLIST.results.md bug 4: MaD_Edge's physics file has 168 `part.unbound` errors. The attention list says
        the first three and how many more, whose Show all lists every one in the detail pane (no dialog); the buttons
        and the rows keep their size."""
        errors = [{"code": "part.unbound", "severity": "error", "message": f"U{i} binds no part", "at": {"file": "MaD_Edge.physics.star", "line": i, "col": 1}} for i in range(1, 169)]
        w = self.window(show={**fixture("show"), "unbound": errors})
        w.SendSizeEvent()
        texts = attention_texts(w, self.wx)
        self.assertEqual(texts[:4], [f"The physics file has an error: part.unbound (error) at MaD_Edge.physics.star:{i}: U{i} binds no part" for i in (1, 2, 3)] + ["and 165 more error(s) in the physics file: Show all"])
        self.assertEqual(len(texts), 5, texts)
        for b in w.buttons.values():
            self.assertEqual(b.GetSize().height, b.GetBestSize().height, b.GetLabel())
        self.assertGreater(w.split.GetSize().height, w.GetClientSize().height // 2)
        button, = [c.GetWindow() for line in w.attention_box.GetChildren() for c in line.GetSizer().GetChildren() if c.GetWindow() and c.GetWindow().GetLabel() == "Show all"]
        with NoModal():
            button.GetEventHandler().ProcessEvent(self.wx.CommandEvent(self.wx.wxEVT_BUTTON, button.GetId()))
        self.assertEqual(w.page, "errors")
        self.assertEqual(w.er_head.GetLabel(), "The physics file has 168 error(s) no row shows:")
        self.assertEqual(w.er_body.GetValue(), "\n".join(shim.fact_line(e) for e in errors))
        w.Destroy()

    def test_a_physics_window_press_selects_requirements_and_its_first_row_and_nothing_else_switches_a_tab(self):
        """docs/window-redesign.md §1: tabs never switch by themselves; a Physics window press (a `move` the session
        sends with its document) selects Requirements and the first row in scope. A Check's document leaves the tab."""
        w = self.window()
        w.book.SetSelection(1)
        w.render(w.s.doc(), {"tab": "requirements", "selected": "Net(SW)"})
        self.assertEqual(w.book.GetSelection(), 0)
        self.assertEqual(w.model.key(w.tree.GetSelection()), "Net(SW)")
        self.assertEqual((w.page, w.st_head.GetLabel()), ("statement", "Net SW"))
        self.assertEqual(w.st_lock.GetLabel().replace("\n", " "), "Net(SW), stated at buck.physics.star:16")
        w.book.SetSelection(2)
        w.render(w.s.doc(last={"action": "check", "ok": True, "ended": "18:13:57", "timing_ms": {"board": 30, "verify": 4100, "total": 4210}, "changes": []}))
        self.assertEqual(w.book.GetSelection(), 2, "a Check switches no tab")
        self.assertIn("done 18:13:57 in 4.2 s (pcbc verify 4.1 s)", w.run_counts.GetValue(), "a pcbc that names no phase: its run is one step")
        w.Destroy()

    def test_each_part_a_requirement_names_is_said_by_its_value(self):
        """The owner, 2026-12-02: "U1->l1 isnt clear". The same requirement reads the same in its tree row, the detail
        pane's head, Findings' Requirement column, the Finding page and the done line: each part followed by its KiCad
        value at its first mention. A Requirement cell too long for its column ends in "…", keeping its start
        (ELLIPSIZE_END). The Statement page lists the statement's parts, one line each, with the Description where KiCad
        has one (buck kicad-r1's connectors have none); a statement naming no part lists none."""
        import window

        w = self.window()
        requirement = [w.tree.GetColumn(0), w.findings.GetColumn([name for name, _ in window.FINDING_COLUMNS].index("Requirement"))]
        self.assertEqual([c.GetTitle() for c in requirement], ["Requirement", "Requirement"])
        self.assertEqual([c.GetRenderer().GetEllipsizeMode() for c in requirement], [self.wx.ELLIPSIZE_END] * 2)
        path, words = "Path(SW:U1.SW>L1.1)", "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)"
        self.assertEqual(self.node(w, path)[0], words)
        w.apply_move({"tab": "requirements", "selected": path})
        self.assertEqual((w.page, w.st_head.GetLabel().replace("\n", " ")), ("statement", words))
        self.assertEqual(w.st_body.GetValue().split("\n")[:2], [
            "U1  TPS54202DDCR — 4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6",
            "L1  15uH — 15uH 20% shielded power inductor 7x6.6 mm",
        ])
        self.assertTrue(w.st_body.GetValue().split("\n")[2].startswith("source: SPEC-buck item 7 (line 46)"))
        w.apply_move({"tab": "requirements", "selected": "Path(5V:L1.2>C_OUT1.1>J_OUT.1)"})
        self.assertEqual(w.st_body.GetValue().split("\n")[:3], ["L1  15uH — 15uH 20% shielded power inductor 7x6.6 mm", "C_OUT1  22uF — 22uF 25V X5R 0805", "J_OUT  B2B-XH-A"])
        w.apply_move({"tab": "requirements", "selected": "Net(SW)"})
        self.assertTrue(w.st_body.GetValue().startswith("source: SPEC-buck item 5 (line 43)"), w.st_body.GetValue())
        rows = [f["req"] for f in w.finding_rows]
        self.assertEqual(w.findings.GetTextValue(rows.index(path), 3), words)
        self.assertEqual(w.findings.GetTextValue(rows.index("Under(U1)"), 3), "Under U1 (TPS54202DDCR)")
        self.assertEqual(w.findings.GetTextValue(rows.index("Rail(VIN)"), 3), "Rail VIN")
        width = next(f for f in w.finding_rows if f["req"] == path and f["code"] == "judge.width")
        w.apply_move({"tab": "findings", "selected": width["key"]})
        # The place is the record's: `verify_live` is the corpus arm's own Check, whose physics file loads buck_reqs.star.
        self.assertEqual((w.page, w.fi_body.GetValue()), ("finding", "\n".join([
            "U1.2->L1.1 fail: 0.5 mm narrowest against 0.781437 mm",
            "",
            "measured: 0.5 mm against 0.781437 mm",
            f"requirement: {words}",
            "Path(SW:U1.SW>L1.1), stated at buck_reqs.star:47",
            "place: Segment 4b45e822-76ff-4cf4-8b32-7f3ae30630c4",
        ])))
        after = json.loads(json.dumps(w.doc))
        next(c for r in after["requirements"] if r["key"] == path for c in r["checks"] if c["property"] == "current")["status"] = "pass"
        w.render(w.s.doc(last={"action": "check", "ok": True, "ended": "18:13:57", "timing_ms": {"total": 4210}, "changes": shim.changes(w.doc, after)}))
        self.assertTrue(w.run_counts.GetValue().endswith(f" · since the previous Check: {words} · current FAIL → pass"), w.run_counts.GetValue())
        w.Destroy()

    def test_the_run_strip_stays_in_the_window_and_leaves_the_rows_their_height(self):
        """Bug 6's notes, now E: its lines are read-only texts of fixed height, as wide as the window, so a long line
        neither runs off the window nor takes the rows' height."""
        w = self.window()
        w.SendSizeEvent()
        rows = w.split.GetRect()
        w.render(w.s.doc(last={"action": "check", "ok": False, "said": "project.open_in_kicad: " + "the sheet and the board are open in KiCad; " * 8, "ended": "18:13:57", "timing_ms": {}, "changes": []}))
        w.panel.Layout()
        panel = w.panel.GetClientRect()
        for t in (w.run_line, w.run_counts, w.notice):
            self.assertTrue(panel.Contains(t.GetRect()), (panel, t.GetRect()))
            self.assertGreater(t.GetRect().GetTop(), rows.GetBottom())
        self.assertEqual(w.split.GetRect(), rows)
        w.Destroy()

    def test_the_window_opens_inside_a_display_and_nothing_opens_a_modal(self):
        """Bug 6: the window opened partly off its display, and Remove's question on the other display. The window
        fits the work area of the display the pointer is on, centred in it; Remove asks inline in the detail pane,
        with no dialog at all (docs/window-redesign.md §3)."""
        import window

        self.assertEqual(window.fit((1500, 760), (0, 33, 1413, 923)), ((0, 114), (1413, 760)))
        self.assertEqual(window.fit((1500, 760), (-222, -1050, 1920, 1050)), ((-12, -905), (1500, 760)))
        w = self.window()
        area = self.wx.Rect(*window.pointer_area())
        self.assertTrue(area.Contains(w.GetRect()), (area, w.GetRect()))
        with NoModal():
            w.apply_move({"tab": "requirements", "selected": "Net(EN)"})
            w.on_remove_ask()
            self.assertEqual(w.st_confirm.GetLabel().replace("\n", " "), "Remove Net EN, stated at buck.physics.star:26? The commit gate reports baseline.requirement_removed (W).")
            self.assertTrue(w.st_yes.IsShown() and w.st_no.IsShown())
            w.on_remove_answer(False)
            self.assertEqual(w.s.requests, [], "Keep removes nothing")
            self.assertFalse(w.st_yes.IsShown())
            w.on_remove_ask()
            w.on_remove_answer(True)
        self.assertEqual(w.s.requests, [{"action": "remove", "id": "owner-1", "key": "Net(EN)", "expect": fixture("show")["closure"]["sha"]}])
        w.Destroy()

    def test_the_add_pages_description_wraps_to_the_pane(self):
        """Bug 6: a kind's description was cut at its width. On the Add page, on the narrowest display, it wraps to the
        pane's width and the stations come below it."""
        import window

        w = self.window(display=window.NARROWEST)
        w.on_add()
        for at in (w.add_kind.FindString("Under"), w.add_kind.FindString("Ground")):
            w.add_kind.SetSelection(at)
            w.on_add_kind()
            w.add_page.Layout()
            doc, inside, text = w.add_doc.GetRect(), w.add_page.GetClientRect(), w.add_doc.GetBestSize()
            self.assertTrue(inside.Contains(doc), (at, inside, doc))
            self.assertTrue(text.width <= doc.width and text.height <= doc.height, (at, "the text is cut off", text, doc))
            self.assertGreater(w.add_stations.GetPosition().y, doc.GetBottom(), at)
        w.Destroy()

    def test_the_detail_pane_lays_itself_out_after_each_change(self):
        """The GUI pass of f2e1661 (2026-11-30): rows a page added or showed kept their first place until something else
        laid the frame out (Path's fields stacked at the top of the pane, Remove and Keep over the title, a field's words
        over its value and button, the stale edit's line over Set). On the narrowest display, where the pane is narrowest,
        after each change no two shown widgets of the page overlap, with no Layout called here, Path's form lies within
        the pane, and a heading wraps to the pane, not to the width it first had, Sync's warning too, though it is set
        only when its question comes."""
        import window

        w = self.window(display=window.NARROWEST,
                        question={"kind": "remove", "key": "Net(EN)", "subject": "Net EN", "at": "buck.physics.star:26", "expect": "x",
                                  "requests": ["a-2"],
                                  "text": "Remove Net EN, stated at buck.physics.star:26? The commit gate reports baseline.requirement_removed (W)."})

        def clash():
            page = w.pages[w.page]
            shown = [c for c in page.GetChildren() if c.IsShown() and c.GetSize().height > 0]
            return [(a.GetClassName(), a.GetLabel()[:30], tuple(a.GetRect()), b.GetClassName(), b.GetLabel()[:30], tuple(b.GetRect()))
                    for i, a in enumerate(shown) for b in shown[i + 1:] if a.GetRect().Intersects(b.GetRect())]

        # Path as pcbc states it: eleven named fields, each a row of the Add page's grid.
        named = [{"name": n, "required": False, "absent": None, "schema": {"kind": "number", "unit": "A"}, "type": "number (A)", "doc": "x"}
                 for n in ("amps", "temp_rise_c", "z_se_ohm", "z_tol_pct", "length_mm", "vias", "vias_max", "rise_ps", "reference", "pour", "sense")]
        w.s.lang["physics"]["statements"].append({"statement": "Path", "role": "requirement", "doc": "A current's route.", "positional": [{"name": "net"}],
                                                   "variadic": {"name": "stations"}, "named": [*named, {"name": "source", "schema": {"kind": "string"}}]})
        w.on_add()
        w.add_kind.SetSelection(w.add_kind.FindString("Path"))
        w.on_add_kind()
        self.assertEqual(len(w.add_fields), 11)
        self.assertEqual(clash(), [], "Path's fields")
        self.assertLessEqual(self.pane_cut(w), 0, "Path's form")
        self.assertEqual(len({t.GetPosition().y for _, t in w.add_fields}), len(w.add_fields), "a row per field")
        w.on_add_cancel()
        w.apply_move({"tab": "requirements", "selected": "Net(EN)"})
        self.assertTrue(w.st_yes.IsShown() and w.st_no.IsShown(), "the request's Remove asks")
        self.assertEqual(clash(), [], "Remove and Keep under the question")
        self.assertGreater(w.st_yes.GetPosition().y, w.st_confirm.GetRect().GetBottom())
        for key in ("Net(SW).volts", "Board.coated"):
            w.apply_move({"tab": "requirements", "selected": key})
            self.assertEqual((w.page, clash()), ("input", []), key)
        w.apply_move({"tab": "requirements", "selected": "Net(SW).volts"})
        w.in_value.SetValue("13")
        changed = {**fixture("show"), "closure": {**fixture("show")["closure"], "sha": "1f2e" + "0" * 60}}
        w.render(w.s.doc(show=changed, question=None))
        self.assertTrue(w.in_again.IsShown(), "the stale edit says so")
        self.assertEqual(clash(), [], "the stale edit's line and Start again")
        w.on_revert()
        self.assertEqual(clash(), [], "after Start again")
        # Sync's warning names the project's file, so it is set when the question comes, after the page was laid out.
        q = {"kind": "sync", "intro": shim.SYNC_INTRO, "lines": ["net class pcbc:SW: track width 1.09 mm, priority -1", shim.apply_warning("buck")],
             "warning": shim.apply_warning("buck"), "requests": [], "notes": []}
        w.render(w.s.doc(show=changed, question=q))
        self.assertEqual(w.page, "sync")
        self.assertEqual(clash(), [], "the Sync review")
        pane = w.detail.GetClientSize().width
        self.assertGreater(pane, 400)
        self.assertGreater(max(w.GetTextExtent(line).width for line in w.sy_warning.GetLabel().split("\n")), pane // 2,
                           "Sync's warning wraps to the pane")
        w.Destroy()

    def test_leaving_add_or_syncs_review_shows_the_selected_rows_detail_again(self):
        """The GUI re-check of 00d2c21 (2026-12-01): after Sync's Discard or Apply the pane said "Select a row" beside a
        row still selected, and clicking it again did nothing. Leaving Add or Sync's review shows that row's detail."""
        w = self.window()
        w.apply_move({"tab": "requirements", "selected": "Path(SW:U1.SW>L1.1)#current"})
        self.assertEqual(w.page, "check")
        w.show_page("sync")
        w.on_sync_answer(False)
        self.assertEqual((w.page, w.check_head.GetLabel().replace("\n", " ")), ("check", "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) · current"))
        self.assertEqual(w.s.requests[-1]["action"], "answer")
        w.on_add()
        w.on_add_cancel()
        self.assertEqual(w.page, "check")
        w.selected = None
        w.on_add()
        w.on_add_cancel()
        self.assertEqual(w.page, "empty", "with no row selected the pane says to select one")
        w.Destroy()

    def cell_need(self, w, words, look=shim.PLAIN, inset=4):
        """The width a tree cell needs to show `words` whole as `look` draws them: their width in the tree's font and
        `inset`. Screenshots of the shown window measured the inset: 4 pt, and 13 pt in a top-level row of Requirement,
        for its disclosure triangle; a point less ends the words in "…"."""
        font = w.tree.GetFont()
        font = font.Bold() if look["bold"] else font
        font = font.Italic() if look["italic"] else font
        return w.tree.GetFullTextExtent(words, font)[0] + inset

    def test_by_keeps_its_longest_word_on_the_narrowest_display(self):
        """The GUI pass of f2e1661 (2026-11-30): on a 1372 pt display By, the outline's last column, which takes only the
        room left, was cut to one letter. Opened on that display, the window places its sash so that the columns before
        By leave it its longest word, "statement", in italics."""
        import window

        w = self.window(display=window.NARROWEST)
        widths = [w.tree.GetColumn(i).GetWidth() for i in range(len(window.TREE_COLUMNS))]
        self.assertGreaterEqual(widths[-1], self.cell_need(w, "statement", shim.look(italic=True)), widths)
        w.Destroy()

    def test_a_statement_of_two_stations_shows_whole_on_the_narrowest_display(self):
        """The owner, 2026-12-03, on the 1372 pt display where buck's SW Path read "Path on SW: U1.SW (TPS54202DD…":
        "widen the column". Opened on that display, the window shows whole in Requirement every statement of at most
        two stations that buck and the owner's EdgeBoard state, a read-only one too, whose By says "read-only"; in
        Status every count the two boards give, bold where it is drawn bold; in Required and Measured every limit and
        measure (a list, such as an Under's body, is the detail pane's)."""
        import window

        # The SW Path read-only, as the corpus's buck.physics.star states it, built by buck().
        show = fixture("show")
        built = next(r for r in show["statements"] if r["ids"] == ["Path(SW:U1.SW>L1.1)"])
        built.update(editable=False, read_only="Path(SW:U1.SW>L1.1) at buck.physics.star:28 is built by buck() at buck.physics.star:4: "
                                                "a statement a function builds is read-only; write it as a top-level statement of buck.physics.star to edit it")
        w = self.window(display=window.NARROWEST, show=show)
        widths = [w.tree.GetColumn(i).GetWidth() for i in range(len(window.TREE_COLUMNS))]
        two = [n["cols"][0] for n in w.model.order if n["kind"] == "statement" and n["cols"][0].count("→") <= 1]
        self.assertIn("Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)", two)
        row = self.node(w, "Path(SW:U1.SW>L1.1)")
        self.assertEqual((row[0], row[4]), ("Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)", "read-only"))
        self.assertGreaterEqual(widths[-1], self.cell_need(w, "read-only"), widths)
        # The owner's EdgeBoard (Hardware/EdgeBoard/KiCad, 2026-12-03): its two-station Path, its longest net, its
        # longest counts.
        for words in [*two, "Path on +5V: L1.2 (68uH/3A) → C8.1 (0.1uF)", "Net /MaD_Edge_Sheet3/SC_SRDY"]:
            self.assertGreaterEqual(widths[0], self.cell_need(w, words, inset=13), (words, widths))
        cells = [(col, n["cols"][col], n["looks"][col]) for n in w.model.order for col in (1, 2, 3) if not n["cols"][col].startswith("[")]
        for col, words, look in [*cells, (3, "1 not checked, 4 owed, 2 GAP", shim.look("red", bold=True))]:
            self.assertGreaterEqual(widths[col], self.cell_need(w, words, look), (words, widths))
        w.Destroy()

    def test_a_long_offer_leaves_the_add_page_the_panes_width(self):
        """The review of the wider Requirement column (2026-12-03): the kind's menu was as wide as its longest offer. On
        the owner's EdgeBoard four pads of one net offer "Path(/MaD_Edge_Sheet3/EN_GND, IC16:2, IC16:8, JP5:2, JP4:2)",
        which made the Add page wider than the 417 pt pane at 1372 pt, cutting off Up, Down, Delete and the fields'
        units. The menu takes the page's width and no more, and the page fits the pane."""
        import window

        w = self.window(display=window.NARROWEST)
        w.s.lang["physics"]["statements"].append({"statement": "Path", "role": "requirement", "doc": "A current's route.", "positional": [{"name": "net"}],
                                                   "variadic": {"name": "stations"}, "named": [{"name": "source", "schema": {"kind": "string"}}]})
        pads = [("IC16", "2"), ("IC16", "8"), ("JP5", "2"), ("JP4", "2")]
        w.s.scope = {**shim.empty_scope(), "pads": [list(p) for p in pads], "pad_nets": {f"{r}:{n}": "/MaD_Edge_Sheet3/EN_GND" for r, n in pads}}
        w.render(w.s.doc())
        w.on_add()
        self.assertEqual(w.add_kind.GetString(w.add_kind.GetSelection()), "Path(/MaD_Edge_Sheet3/EN_GND, IC16:2, IC16:8, JP5:2, JP4:2)")
        # The pane gives a page its width less 8 pt each side.
        self.assertGreater(w.add_kind.GetBestSize().width, w.detail.GetClientSize().width - 16, "the offer is wider than a page")
        self.assertLessEqual(self.pane_cut(w), 0)
        w.Destroy()

    def test_a_page_wider_than_the_pane_scrolls_sideways(self):
        """The review of the wider Requirement column (2026-12-03): in a window narrower than NARROWEST, or with the sash
        dragged right, the detail pane is narrower than the Add page's form, which lost its right edge (Up, Down, Delete,
        Pick pads in order) where no scroll reached it. The pane scrolls sideways to the page's right edge."""
        w = self.window(display=1100)
        w.on_add()
        self.assertGreater(self.pane_cut(w), 0, "the page ends past the pane's edge")
        w.detail.Scroll(w.detail.GetVirtualSize().width, 0)
        self.assertLessEqual(self.pane_cut(w), 0)
        w.Destroy()

    def test_a_hidden_page_widens_no_other(self):
        """The review of the sideways scroller (2026-12-04): the pages share one book, whose best width is its widest
        page's, so a page wider than the pane, though hidden, gave the page shown a sideways scroller and set the right
        edge of its text past the pane's: Pair's Add form, left filled after Cancel, on the EdgeBoard at 1372 pt; at
        1100 pt the Input page's row of buttons, 367 pt. There, after Add, a kind and Cancel, a statement's page is no
        wider than the pane."""
        w = self.window(display=1100)
        w.on_add()
        w.add_kind.SetSelection(w.add_kind.FindString("Under"))
        w.on_add_kind()
        self.assertGreater(self.pane_cut(w), 0, "the Add page ends past the pane's edge")
        w.on_add_cancel()
        w.apply_move({"tab": "requirements", "selected": "Path(SW:U1.SW>L1.1)"})
        self.assertEqual(w.page, "statement")
        self.assertLessEqual(w.detail.GetVirtualSize().width, w.detail.GetClientSize().width)
        self.assertLessEqual(self.pane_cut(w), 0)
        w.Destroy()

    def test_pick_pads_in_order_says_how_while_it_picks_and_no_more(self):
        """The GUI pass of f2e1661: Pick's instruction was E's red notice, the error line, and stayed after picking
        stopped. It is a plain line under the button while it picks, and gone when it stops or the page is left."""
        import window

        w = self.window()
        w.on_add()
        w.pick_toggle.SetValue(True)
        w.on_pick()
        self.assertEqual(w.add_pick_hint.GetLabel().replace("\n", " "), window.PICK_HINT)
        self.assertEqual(w.notice.GetValue(), "", "no error is said")
        w.pick_toggle.SetValue(False)
        w.on_pick()
        self.assertEqual(w.add_pick_hint.GetLabel(), "")
        w.pick_toggle.SetValue(True)
        w.on_pick()
        w.on_add_cancel()
        self.assertEqual((w.add_pick_hint.GetLabel(), w.pick_timer.IsRunning()), ("", False))
        w.Destroy()

    def test_the_add_pages_entry_shows_its_whole_hint(self):
        """§37.15: the entry beside the stations is as wide as wx says a field must be to show its whole hint."""
        w = self.window()
        w.on_add()
        hint = w.add_entry.GetHint()
        self.assertEqual(hint, "net, REF:NUMBER or part, Enter")
        self.assertGreaterEqual(w.add_entry.GetMinSize().x, w.add_entry.GetSizeFromTextSize(w.add_entry.GetTextExtent(hint).x).x)
        w.Destroy()

    def test_the_add_page_offers_the_scope_first_and_sends_what_is_filled(self):
        """§3 Add requirement…: the scope's offers first, then every kind; the fields from `pcbc lang`, required first,
        each with its unit; an empty field is not sent; Pick pads in order appends the pads, a Path's net first."""
        w = self.window()
        w.s.scope = {**shim.empty_scope(), "nets": ["EN2"]}
        w.render(w.s.doc())
        w.on_add()
        self.assertEqual([w.add_kind.GetString(i) for i in range(w.add_kind.GetCount())][:3], ["Net(EN2)", "Rail(EN2)", "Ground(EN2)"])
        w.add_kind.SetSelection(w.add_kind.FindString("Net(EN2)"))
        w.on_add_kind()
        self.assertEqual(w.add_stations.GetItems(), ["EN2"])
        self.assertEqual([name for name, _ in w.add_fields], ["kind", "volts"])
        dict(w.add_fields)["volts"].SetValue("3.3")
        w.add_source.SetValue("the owner")
        w.on_add_send()
        self.assertEqual(w.s.requests[-1], {"action": "add", "id": "owner-1", "statement": "Net", "positionals": ["EN2"], "fields": [("volts", "3.3")], "source": "the owner", "expect": fixture("show")["closure"]["sha"]})
        w.add_offers = [("Path", [])]
        w.add_kind.Set(["Path"])
        w.add_kind.SetSelection(0)
        w.add_stations.Set([])
        w.order = []
        w.on_pick_poll()
        self.app.ProcessPendingEvents()
        self.assertEqual(w.add_stations.GetItems(), ["5V", "L1:2"])
        w.Destroy()

    def test_the_input_page_offers_gap_only_where_it_may_stand(self):
        w = self.window()
        for key, gap in (("Net(SW).kind", True), ("Net(SW).volts", False)):
            w.apply_move({"tab": "requirements", "selected": key})
            self.assertEqual((w.page, w.in_gap.IsShown()), ("input", gap), key)
        self.assertTrue(w.in_remove.IsShown(), "a stated field can be removed")
        w.apply_move({"tab": "requirements", "selected": "Net(SW).rise_ps"})
        self.assertFalse(w.in_remove.IsShown(), "a field not stated cannot")
        w.Destroy()

    def test_the_set_form(self):
        """§3: Source is never prefilled; Set waits for a source where the field holds a number; Use the source now
        copies it as a deliberate act; Set writes against the closure the form bound; a refusal shows inline with the
        text kept; a new closure under unsent text is said, and a clean form binds again."""
        w = self.window()
        closure = fixture("show")["closure"]["sha"]
        w.apply_move({"tab": "requirements", "selected": "Net(SW).volts"})
        self.assertEqual((w.in_value.GetValue(), w.in_source.GetValue(), w.in_unit.GetLabel()), ("12", "", "V"))
        self.assertEqual(w.in_required.GetLabel(), "required: the value is a number")
        self.assertTrue(w.in_now.GetLabel().replace("\n", " ").startswith("Source now (own): a synchronous buck's switch node"))
        self.assertFalse(w.in_set.IsEnabled(), "a number is not written without a source")
        w.in_value.SetValue("13")
        w.on_use_source()
        self.assertTrue(w.in_source.GetValue().startswith("a synchronous buck's switch node"))
        self.assertTrue(w.in_set.IsEnabled())
        w.in_source.SetValue("TI SLVSD26C §7.3")
        w.on_set()
        self.assertEqual(w.s.requests[-1], {"action": "set", "id": "owner-1", "key": "Net(SW).volts", "value": "13", "cite": "TI SLVSD26C §7.3", "expect": closure})
        w.render(w.s.doc(last={"action": "write", "request": "owner-1", "ok": False, "said": "edit.conflict: the file changed", "facts": ["edit.conflict: the file changed"], "key": "Net(SW).volts"}))
        self.assertEqual(w.in_refused.GetValue(), "edit.conflict: the file changed")
        self.assertEqual((w.in_value.GetValue(), w.in_source.GetValue()), ("13", "TI SLVSD26C §7.3"), "the text is kept")
        changed = {**fixture("show"), "closure": {**fixture("show")["closure"], "sha": "1f2e" + "0" * 60}}
        w.render(w.s.doc(show=changed))
        self.assertEqual(w.in_conflict.GetLabel().replace("\n", " "), "the physics file changed since this edit began (ad03… → 1f2e…): Set will be refused as edit.conflict")
        self.assertEqual(w.in_value.GetValue(), "13")
        w.on_revert()
        self.assertEqual((w.in_value.GetValue(), w.in_conflict.GetLabel(), w.bound["closure"]), ("12", "", "1f2e" + "0" * 60))
        # An answer that comes back inside the press (a session publishing at once) still reaches the form.
        w.s.dispatch = lambda r: w.render(w.s.doc(show=changed, last={"action": "write", "request": r["id"], "ok": False, "said": "edit.invalid: no", "facts": ["edit.invalid: no"], "key": r["key"]}))
        w.in_value.SetValue("-3")
        w.in_source.SetValue("a source")
        w.on_set()
        self.assertEqual((w.in_refused.GetValue(), w.in_value.GetValue()), ("edit.invalid: no", "-3"))
        w.apply_move({"tab": "requirements", "selected": "Net(SW).kind"})
        self.assertTrue(w.in_choice.IsShown())
        self.assertEqual(w.in_choice.GetStringSelection(), '"switch"')
        self.assertTrue(w.in_set.IsEnabled(), "a word needs no source")
        w.Destroy()

    def test_while_a_check_runs(self):
        """§1 E and §4: the step, its time and the same step's time in the run before, a gauge by whole steps, the
        spinner and Cancel; what is queued, and that the verdicts stay. Check and Sync wait; writes, reading and Jump
        do not."""
        w = self.window()
        busy = {"request": "owner-9", "action": "check", "step": 2, "of": 3, "name": "pcbc verify: the circuit", "elapsed_ms": 620, "last_ms": 4100, "cancellable": True}
        w.render(w.s.doc(busy=busy, queued=[{"action": "check", "why": "after the write: Set Rail(VIN).ripple_mv = 50 mV"}]))
        self.assertTrue(w.run_line.GetValue().startswith("Check · step 2 of 3: pcbc verify: the circuit · 0."), w.run_line.GetValue())
        self.assertTrue(w.run_line.GetValue().endswith(" s (last run 4.1 s)"))
        self.assertEqual(w.run_counts.GetValue(), "queued: Check (after the write: Set Rail(VIN).ripple_mv = 50 mV) · the previous verdicts stay until it lands")
        self.assertEqual((w.gauge.GetRange(), w.gauge.GetValue()), (3, 1))
        self.assertTrue(w.spinner.IsShown() and w.cancel.IsShown() and w.cancel.IsEnabled())
        self.assertEqual([w.buttons[k].IsEnabled() for k in ("check", "sync", "add")], [False, False, True])
        w.cancel.GetEventHandler().ProcessEvent(self.wx.CommandEvent(self.wx.wxEVT_BUTTON, w.cancel.GetId()))
        self.assertEqual(w.s.requests[-1], {"action": "cancel", "id": "owner-1"})
        w.render(w.s.doc())
        self.assertFalse(w.spinner.IsShown() or w.cancel.IsShown())
        self.assertEqual([w.buttons[k].IsEnabled() for k in ("check", "sync")], [True, True])
        w.Destroy()

    def test_the_tree_updates_in_place(self):
        """§3 Refusals and results: the tree updates in place and keeps selection and expansion."""
        w = self.window()
        w.apply_move({"tab": "requirements", "selected": "Net(SW).volts"})
        w.tree.Collapse(w.model.item("Rail(VIN)"))
        show = json.loads(json.dumps(fixture("show")))
        volts = next(f for f in show["statements"][4]["fields"] if f["name"] == "volts")
        volts["text"], volts["value"]["value"] = "13", 13.0
        w.render(w.s.doc(show=show))
        self.assertEqual(self.node(w, "Net(SW).volts")[1], "13 V")
        self.assertEqual(w.model.key(w.tree.GetSelection()), "Net(SW).volts")
        self.assertFalse(w.tree.IsExpanded(w.model.item("Rail(VIN)")))
        # Needs attention takes most rows out from under each statement; those the owner left open stay open, those he
        # closed stay closed (the screenshot of 2026-11-29 found them all closed).
        w.filter.SetSelection(1)
        w.on_filter()
        self.assertTrue(w.tree.IsExpanded(w.model.item("Path(SW:U1.SW>L1.1)")))
        self.assertFalse(w.tree.IsExpanded(w.model.item("Rail(VIN)")))
        w.filter.SetSelection(0)
        w.on_filter()
        self.assertTrue(w.tree.IsExpanded(w.model.item("Net(SW)")))
        self.assertEqual(w.in_value.GetValue(), "13", "a clean form binds the new value")
        w.Destroy()

    def test_the_sync_review_waits_for_apply_in_the_detail_pane(self):
        q = {"kind": "sync", "intro": shim.SYNC_INTRO, "lines": ["net class pcbc:SW: track width 1.09 mm, priority -1", shim.apply_warning("buck")], "warning": shim.apply_warning("buck"), "requests": [], "notes": []}
        w = self.window(question=q)
        self.assertEqual(w.page, "sync")
        self.assertEqual(w.sy_list.GetValue(), "net class pcbc:SW: track width 1.09 mm, priority -1")
        # What Apply cannot take back is its own line, below the list, with the project's file named (§37.19).
        self.assertEqual(w.sy_warning.GetLabel().replace("\n", " "), shim.apply_warning("buck"))
        self.assertIn("buck.kicad_pro", w.sy_warning.GetLabel().replace("\n", " "))
        with NoModal():
            w.on_sync_answer(True)
        self.assertEqual(w.s.requests[-1], {"action": "answer", "id": "owner-1", "kind": "sync", "yes": True})
        w.Destroy()

    def test_a_waiting_sync_says_so_whatever_row_is_selected_and_review_brings_it_back(self):
        """The GUI pass of 0e81739 (2026-12-05): with Sync's list waiting, a row click or a Physics window press put the
        row's detail over the review, and nothing said that a Sync waits. Its attention line stays until the owner's
        answer, Review brings the list back with the row still selected, and a review a newer Sync closed gives way to
        that row's detail."""
        q = {"kind": "sync", "intro": shim.SYNC_INTRO, "lines": ["net class pcbc:SW: track width 1.09 mm, priority -1", shim.apply_warning("buck")], "warning": shim.apply_warning("buck"), "requests": [], "notes": []}
        w = self.window(question=q)
        said = shim.waiting(q)[0][1]
        self.assertEqual((w.page, attention_texts(w, self.wx)[0]), ("sync", said))
        for move in ({"tab": "requirements", "selected": "Path(SW:U1.SW>L1.1)#current"}, {"tab": "requirements", "selected": "Net(EN)"}):
            w.render(w.s.doc(question=q), move)
            self.assertIn(w.page, ("check", "statement"))
            w.render(w.s.doc(question=q))
            self.assertNotEqual(w.page, "sync", "the pane follows the selection")
            self.assertEqual(attention_texts(w, self.wx)[0], said)
        review = w.attention_box.GetChildren()[0].GetSizer().GetChildren()[1].GetWindow()
        self.assertEqual(review.GetLabel(), "Review")
        w.sy_list.ChangeValue("")
        review.Command(self.wx.CommandEvent(self.wx.wxEVT_BUTTON, review.GetId()))
        self.assertEqual((w.page, w.sy_list.GetValue(), w.selected), ("sync", q["lines"][0], "Net(EN)"))
        self.assertEqual(w.s.requests, [], "Review asks nothing of KiCad or pcbc")
        w.render(w.s.doc(question=None))
        self.assertEqual((w.page, w.st_head.GetLabel()), ("statement", "Net EN"))
        self.assertNotIn(said, attention_texts(w, self.wx))
        w.Destroy()

    def test_the_router_lines_done_is_a_press_of_the_owners(self):
        w = self.window(attention=[("router.stale", shim.ROUTER_NOTE, "routed")])
        self.assertEqual(attention_texts(w, self.wx), [shim.ROUTER_NOTE])
        done = w.attention_box.GetChildren()[0].GetSizer().GetChildren()[1].GetWindow()
        self.assertEqual(done.GetLabel(), "Done")
        done.Command(self.wx.CommandEvent(self.wx.wxEVT_BUTTON, done.GetId()))
        self.assertEqual(w.s.requests, [{"action": "routed", "id": "owner-1"}])
        w.Destroy()

    def test_a_requests_remove_says_it_waits_whatever_row_is_selected_and_review_asks_for_it_back(self):
        """A request's Remove is asked on its statement's page, which another row hides: its attention line stays, and
        its Review goes through the session, which knows whether the scope still shows the statement."""
        q = {"kind": "remove", "key": "Net(EN)", "subject": "Net EN", "at": "buck.physics.star:26", "expect": "c", "requests": ["r-1"], "text": ""}
        w = self.window(question=q)
        said = shim.waiting(q)[0][1]
        self.assertEqual((w.page, w.st_head.GetLabel(), w.st_no.IsShown(), attention_texts(w, self.wx)[0]), ("statement", "Net EN", True, said))
        w.render(w.s.doc(question=q), {"tab": "requirements", "selected": "Net(SW)"})
        w.render(w.s.doc(question=q))
        self.assertEqual((w.st_head.GetLabel(), w.st_no.IsShown(), attention_texts(w, self.wx)[0]), ("Net SW", False, said))
        review = w.attention_box.GetChildren()[0].GetSizer().GetChildren()[1].GetWindow()
        self.assertEqual(review.GetLabel(), "Review")
        review.Command(self.wx.CommandEvent(self.wx.wxEVT_BUTTON, review.GetId()))
        self.assertEqual([r["action"] for r in w.s.requests], ["review"])
        w.render(w.s.doc(question=None))
        self.assertNotIn(said, attention_texts(w, self.wx))
        w.Destroy()

    def test_closing_the_window_stops_its_engine(self):
        w = self.window()
        w.Close()
        self.assertTrue(w.s.stopped, "the engine's stop answers the requests still open")

    def test_every_control_an_agent_drives_is_named_for_accessibility(self):
        """§5 Accessibility: each id on its control's native view and on the element AX clients see for it (a
        button's or a text field's cell; read back through the Objective-C runtime on macOS), and its label as the
        tooltip, which macOS gives as AXHelp."""
        import ctypes

        import window

        w = self.window()
        named = {
            "pcbc.action.check": w.buttons["check"], "pcbc.action.sync": w.buttons["sync"], "pcbc.action.add": w.buttons["add"], "pcbc.scope.whole": w.buttons["whole"],
            "pcbc.filter": w.filter, "pcbc.requirements": w.tree, "pcbc.findings": w.findings, "pcbc.findings.from": w.finding_from, "pcbc.activity": w.activity,
            "pcbc.detail.value": w.in_value, "pcbc.detail.source": w.in_source, "pcbc.detail.use_source": w.in_use, "pcbc.detail.set": w.in_set, "pcbc.detail.gap": w.in_gap,
            "pcbc.detail.remove_field": w.in_remove, "pcbc.run": w.run_line, "pcbc.run.cancel": w.cancel,
        }
        for ident, control in named.items():
            self.assertTrue(control.GetToolTipText(), ident)
            if sys.platform == "darwin":
                objc = window._objc()
                msg = ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value
                get = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)(msg)
                utf8 = ctypes.CFUNCTYPE(ctypes.c_char_p, ctypes.c_void_p, ctypes.c_void_p)(msg)
                for where in (control.GetHandle(), window.ax_element(control.GetHandle())):
                    got = get(where, objc.sel_registerName(b"accessibilityIdentifier"))
                    self.assertEqual(utf8(got, objc.sel_registerName(b"UTF8String")).decode(), ident)
        self.assertEqual(attention_texts(w, self.wx), ["KiCad has no pcbc rules yet"])
        w.Destroy()

    @unittest.skipUnless(sys.platform == "darwin", "reads NSWindow")
    def test_a_rows_detail_leaves_the_keyboard_in_its_list(self):
        """The GUI pass of ff1259c (2026-12-29), found 3: the first click on a finding turned the detail pane to another
        page, which took the keyboard, so Return did not jump; an arrow key in Requirements lost it the same way. Read
        where wx keeps the focus of a window never shown: NSWindow's `initialFirstResponder`. Add requirement… is a
        form the owner opened, so the keyboard goes to it."""
        import ctypes

        import window

        objc = window._objc()
        get = ctypes.PYFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)(ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value)

        def ask(view, what):
            return get(view, objc.sel_registerName(what))

        w = self.window()

        def keyboard():
            return ask(ask(w.detail.GetHandle(), b"window"), b"initialFirstResponder")

        keys = ["Net(SW)", "Net(SW).volts", "Path(SW:U1.SW>L1.1)#current", "Net(SW)!0"]
        turned = []
        for key in keys:
            w.tree.SetFocus()
            w.selected = key
            w.show_selected(key)
            turned.append(w.page)
            self.assertEqual(keyboard(), ask(w.tree.GetHandle(), b"documentView"), f"{key}: Requirements keeps it")
        self.assertEqual(turned, ["statement", "input", "check", "text"], "each row turned the pane to another page")
        w.book.ChangeSelection(1)
        w.findings.SetFocus()
        w.findings.SelectRow(0)
        w.on_finding_select()
        self.assertEqual(w.page, "finding")
        self.assertEqual(keyboard(), ask(w.findings.GetHandle(), b"documentView"), "Findings keeps it")
        w.on_add()
        self.assertEqual((w.page, keyboard()), ("add", w.add_kind.GetHandle()))
        w.Destroy()

    def test_the_detail_pane_scrolls_for_the_page_it_shows_alone(self):
        """In a window 640 points high the pane was as tall as its tallest page, so a Sync review's Apply and Discard, and
        a finding's Jump, lay below its edge though their page fits."""
        w = self.window(question={"kind": "sync", "intro": shim.SYNC_INTRO, "lines": [f"class pcbc:N{i}: added" for i in range(30)],
                                  "warning": shim.apply_warning("buck"), "requests": [], "notes": []})
        w.SetSize((1000, 640))
        w.SendSizeEvent()
        self.assertEqual(w.page, "sync")
        self.assertLessEqual(w.detail.GetVirtualSize().height, w.detail.GetClientSize().height, "the review")
        w.on_sync_answer(False)
        w.book.ChangeSelection(1)
        w.findings.SelectRow(0)
        w.on_finding_select()
        self.assertEqual(w.page, "finding")
        self.assertLessEqual(w.detail.GetVirtualSize().height, w.detail.GetClientSize().height, "a finding")
        w.Destroy()

    def test_a_timers_failure_is_said_once_while_it_holds(self):
        """The poll's failure is said when it begins, not at each tick while it holds; its end is said once, and the
        same failure said again when it comes back. A handler the owner pressed says each failure."""
        w = self.window()

        def refused():
            raise Unanswered("Ping", "ipc:///tmp/kicad/api.sock", "Connection refused")

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            for _ in range(5):
                w.guarded(refused, "poll")
            w.guarded(lambda: None, "poll")
            w.guarded(refused, "poll")
            w.guarded(refused)
        said = "KiCad's API at ipc:///tmp/kicad/api.sock did not answer Ping: Connection refused"
        self.assertEqual(out.getvalue().splitlines(), [said, f"no longer: {said}", said, said])
        w.Destroy()


class Answers:
    """A KiCad API client whose calls get, in turn, what `answers` holds: an exception to raise, or None for AS_OK."""

    def __init__(self, *answers):
        self.answers = list(answers)
        self.calls = []

    def close(self):
        pass

    def call(self, command):
        self.calls.append(command.DESCRIPTOR.name)
        answer = self.answers.pop(0)
        if answer is not None:
            raise answer


class KiCadOnASocket:
    """One KiCad instance's API on a socket, as a window's client meets it (§34.1): every request's token checked, a
    non-empty one not the instance's answered `AS_TOKEN_MISMATCH` with KiCad's words; `Ping` answered, the rest as
    `Headless` answers it. Another KiCad on the same socket is another `token`; a KiCad that quit, `close`; a KiCad
    busy quitting, `hold`: it takes the next request and never answers it (`held` then names it)."""

    def __init__(self, project, socket, token):
        self.headless = Headless(project)
        self.token = token
        self.calls = []
        self.faults = []
        self.hold = False
        self.held = []
        self.sock = pynng.Rep0(listen="ipc://" + socket, recv_timeout=50)
        self.serving = True
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.thread.start()

    def serve(self):
        while self.serving:
            try:
                data = self.sock.recv()
            except pynng.Timeout:
                continue
            req = envelope_pb2.ApiRequest()
            req.ParseFromString(data)
            name = req.message.type_url.split("/")[-1]
            self.calls.append(name.rsplit(".", 1)[-1])
            if self.hold:
                self.hold = False
                self.held.append(self.calls[-1])
                continue
            rep = envelope_pb2.ApiResponse()
            rep.status.status = envelope_pb2.AS_OK
            if req.header.kicad_token and req.header.kicad_token != self.token:
                rep.status.status = envelope_pb2.AS_TOKEN_MISMATCH
                rep.status.error_message = "the provided kicad_token did not match this KiCad instance's token"
            else:
                command = message_factory.GetMessageClass(descriptor_pool.Default().FindMessageTypeByName(name))()
                req.message.Unpack(command)
                try:
                    rep.message.Pack(empty_pb2.Empty() if self.calls[-1] == "Ping" else self.headless.call(command))
                except Refused as e:
                    rep.status.status = envelope_pb2.ApiStatusCode.Value(e.status)
                    rep.status.error_message = e.message
                except AssertionError as e:
                    self.faults.append(str(e))
                    rep.status.status = envelope_pb2.AS_UNHANDLED
            self.sock.send(rep.SerializeToString())

    def close(self):
        if self.serving:
            self.serving = False
            self.thread.join()
            self.sock.close()


# A pcbc that answers as pcbc does, from a project of its own (docs/window-redesign.md §4): `spec show` gives buck
# kicad-r1's recorded rows under the closure held in `closure` beside the physics file, and the verdicts of the
# record a Check wrote; `verify` names its eight phases on stderr with `--progress` (and `verify --help` lists it),
# and at the phase of KiCad's ERC starts a child that sleeps FAKE_SLEEP seconds (KiCad's CLI, which Cancel must end
# with it) before it writes its record; with FAKE_OLD it is a pcbc from before `--progress`, which refuses the flag;
# `spec set` writes against `--expect`, refusing a stale one as pcbc does
# (edit.conflict); `compile` states one pcbc class, FAKE_WIDTH wide, so a Sync has one live change to approve, and takes
# FAKE_COMPILE_SLEEP seconds. Every run is logged.
ENGINE_PCBC = """import json, os, subprocess, sys, time
args = sys.argv[1:]
with open(sys.argv[0] + ".log", "a", encoding="utf-8") as f:
    f.write(" ".join(args) + "\\n")
def closure(p):
    with open(os.path.join(p, "closure"), encoding="utf-8") as f:
        return f.read().strip()
if args[0] == "lang":
    print(json.dumps({"physics": {"gap": [], "statements": []}}))
elif args[:2] == ["spec", "show"]:
    p = args[2]
    with open(os.environ["FAKE_SHOW"], encoding="utf-8") as f:
        show = json.load(f)
    show["closure"]["sha"] = closure(p)
    show["reads"] = [os.path.join(p, "closure"), os.path.join(p, ".pcbc/verify/live/record.json")]
    if "--nets" in args:
        nets = set(args[args.index("--nets") + 1].split(","))
        show["statements"] = [s for s in show["statements"] if nets & set(s["names"]["nets"])]
    rec = os.path.join(p, ".pcbc/verify/live/record.json")
    if os.path.exists(rec):
        with open(rec, encoding="utf-8") as f:
            r = json.load(f)
        show["verdicts"] = {"file": ".pcbc/verify/live/record.json", "record": "live", "closure": r["closure"], "stale": r["closure"] != closure(p), "board": r["board"]}
    else:
        show["verdicts"] = None
        for s in show["statements"]:
            s["verdicts"] = None
    print(json.dumps(show))
elif args[0] == "verify" and "--help" in args:
    print("Usage: pcbc verify [OPTIONS] <PROJECT>")
    if not os.environ.get("FAKE_OLD"):
        print("      --progress  Name each phase on stderr")
elif args[0] == "verify":
    p = args[1]
    if "--progress" in args and os.environ.get("FAKE_OLD"):
        print("error: unexpected argument '--progress' found", file=sys.stderr)
        sys.exit(2)
    phases = ["circuit", "load", "read", "judge", "copy", "kicad.erc", "kicad.drc", "refill"]
    def said(i):
        if "--progress" in args:
            print(f"pcbc verify: phase {i + 1} of 8: {phases[i]}", file=sys.stderr, flush=True)
    for i in range(6):
        said(i)
    sleep = float(os.environ.get("FAKE_SLEEP", "0"))
    if sleep:
        child = subprocess.Popen([sys.executable, "-c", f"import time; time.sleep({sleep})"])
        with open(os.path.join(p, "child.pid"), "w", encoding="utf-8") as f:
            f.write(str(child.pid))
        time.sleep(sleep)
    said(6)
    said(7)
    with open(os.environ["FAKE_RECORD"], encoding="utf-8") as f:
        r = json.load(f)
    r["closure"] = closure(p)
    import hashlib
    with open(os.path.join(p, args[3]), "rb") as f:
        r["board"] = {"file": args[3], "sha": hashlib.sha256(f.read()).hexdigest()}
    os.makedirs(os.path.join(p, ".pcbc/verify/live"), exist_ok=True)
    with open(os.path.join(p, ".pcbc/verify/live/record.json"), "w", encoding="utf-8") as f:
        json.dump(r, f)
    print(json.dumps(r))
elif args[0] == "compile":
    time.sleep(float(os.environ.get("FAKE_COMPILE_SLEEP", "0")))
    print(json.dumps({"ok": True, "written": ["buck.kicad_dru"], "block": {"sha": "0" * 64},
                      "facts": [{"code": "project.open_in_kicad", "severity": "warning", "message": "KiCad holds ~buck.kicad_pro.lck"}],
                      "namespace": {"classes": [{"name": "pcbc:SW", "track_width": os.environ.get("FAKE_WIDTH", "1.09"), "priority": -1}], "patterns": [], "minimums": {}, "severities": {}}}))
elif args[:2] == ["spec", "set"]:
    p, expect = args[2], args[args.index("--expect") + 1]
    if expect != closure(p):
        print(json.dumps({"ok": False, "facts": [{"code": "edit.conflict", "severity": "error", "message": "the physics file changed since " + expect[:8]}]}))
    else:
        with open(os.path.join(p, "closure"), "w", encoding="utf-8") as f:
            f.write(str(time.time_ns()))
        print(json.dumps({"ok": True, "at": "buck.physics.star:14", "facts": []}))
elif args[:2] == ["spec", "remove"]:
    p = args[2]
    with open(os.path.join(p, "closure"), "w", encoding="utf-8") as f:
        f.write(str(time.time_ns()))
    print(json.dumps({"ok": True, "facts": []}))
else:
    print(json.dumps({"ok": False, "facts": []}))
"""


def live_class(name, priority, width_nm):
    """A net class as KiCad's `GetNetClasses` gives it."""
    return {"name": name, "priority": priority, "board": {"track_width": {"value_nm": str(width_nm)}}}


class NoKiCad:
    """A client no call may reach: every KiCad call the engine makes is one of `actions`, stood in for by the test."""

    def call(self, command):
        raise AssertionError(f"KiCad was called: {command.DESCRIPTOR.name}")

    def close(self):
        pass


class TheEngine(unittest.TestCase):
    """The window's engine, threaded as it runs (docs/window-redesign.md §4, §5): one dispatcher, Check in its steps
    on the work thread, Cancel ending pcbc's whole process group, presses and writes merged into one queued Check,
    owner-only Apply and Remove, KiCad's client owned by the IPC thread, and every request answered at each
    transition, with the document written to state.json. pcbc is `ENGINE_PCBC`; KiCad is `actions` stood in for."""

    def setUp(self):
        self.project = tempfile.mkdtemp(prefix="pcbc-kicad-engine-", dir=os.environ.get("PCBC_SCRATCH"))
        for name, text in (("buck.kicad_pcb", "(kicad_pcb)\n"), ("buck.physics.star", "Board()\n"), ("closure", "c0\n")):
            with open(os.path.join(self.project, name), "w", encoding="utf-8") as f:
                f.write(text)
        self.pcbc = os.path.join(self.project, "bin", "pcbc")
        os.makedirs(os.path.dirname(self.pcbc))
        with open(self.pcbc, "w", encoding="utf-8") as f:
            f.write(f"#!{sys.executable}\n{ENGINE_PCBC}")
        os.chmod(self.pcbc, 0o755)
        self.env = {**os.environ, "FAKE_SHOW": os.path.join(HERE, "fixtures", "buck_kicad_r1.show.json"), "FAKE_RECORD": os.path.join(HERE, "fixtures", "buck_kicad_r1.verify_live.json")}
        self.board = "(kicad_pcb live)\n"
        self.pushed = []
        self.live_classes, self.live_patterns = [], []
        board = {"board_filename": "buck.kicad_pcb", "project": {"name": "buck", "path": self.project}}
        stand_ins = {
            "open_documents": lambda c, kind="pcb": [board] if kind == "pcb" else [],
            "board_text": lambda c, name: self.board,
            "ping": lambda c: None,
            "modified": lambda c, name=None, doc=None: "DMS_UNMODIFIED",
            "kicad_binary_path": lambda c, name: shim.KICAD_CLI,
            "custom_rules": lambda c, name: ("CRS_VALID", ""),
            "board_rules": lambda c, name: {"constraints": {}, "severities": []},
            "net_classes": lambda c: self.live_classes,
            "net_class_assignments": lambda c, project: {"pattern_assignments": self.live_patterns},
            "net_classes_for_nets": lambda c, nets: {},
            "merge_net_classes": lambda c, classes: self.pushed.append(("classes", classes)),
            "merge_patterns": lambda c, project, patterns: self.pushed.append(("patterns", patterns)),
            "set_board_rules": lambda c, name, rules: self.pushed.append(("rules", rules)),
        }
        import actions

        self.patches = [mock.patch.object(actions, k, v) for k, v in stand_ins.items()]
        for p in self.patches:
            p.start()
        self.docs = []
        self.s = session.Session(NoKiCad(), self.project, "buck", self.pcbc, env=self.env)
        self.s.watch_kicad = lambda: None
        self.s.start(lambda doc, move: self.docs.append(doc))

    def tearDown(self):
        self.s.stop()
        for p in self.patches:
            p.stop()
        shutil.rmtree(self.project, ignore_errors=True)

    def until(self, test, what, limit=30):
        deadline = time.monotonic() + limit
        while not test():
            self.assertLess(time.monotonic(), deadline, what)
            time.sleep(0.02)

    def idle(self):
        self.until(self.s.idle, "the engine never went idle")

    def answer(self, rid):
        path = os.path.join(self.project, shim.WINDOW_RESPONSES, f"{rid}.json")
        if not os.path.exists(path):
            return None
        with open(path, encoding="utf-8") as f:
            return json.load(f)

    def runs(self, verb):
        with open(self.pcbc + ".log", encoding="utf-8") as f:
            return [line for line in f.read().splitlines() if line.startswith(verb)]

    def verifies(self):
        """The verify runs, not the `verify --help` that asks once whether pcbc names its phases."""
        return [line for line in self.runs("verify") if "--help" not in line]

    def test_a_check_runs_its_steps_in_order_and_answers_its_request(self):
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.until(lambda: (self.answer("w-1") or {}).get("state") == "done", "the window request was not answered")
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.until(lambda: (self.answer("c-1") or {}).get("state") == "done", "the check request was not answered")
        self.idle()
        steps = [(d["busy"]["step"], d["busy"]["of"], d["busy"]["name"]) for d in self.docs if d["busy"] and d["busy"]["step"]]
        phases = ["circuit", "load", "read", "judge", "copy", "kicad.erc", "kicad.drc", "refill"]
        want = [(1, flows.BOARD_STEP)] + [(i + 2, shim.PHASE_WORDS[p]) for i, p in enumerate(phases)] + [(10, flows.ROWS_STEP)]
        self.assertEqual(list(dict.fromkeys(steps)), [(i, 10, name) for i, name in want], "a step per phase pcbc names (verify --progress)")
        self.assertEqual(self.runs("verify"), ["verify --help", f"verify {self.project} --board .pcbc/live/buck.kicad_pcb --record-dir .pcbc/verify/live --json --progress"])
        with open(os.path.join(self.project, ".pcbc/live/buck.kicad_pcb"), encoding="utf-8") as f:
            self.assertEqual(f.read(), self.board, "the live board as KiCad holds it")
        doc = self.s.doc
        self.assertEqual((doc["record"]["fresh"], doc["counts"]["checks"]), ("current", 12))
        self.assertEqual(self.answer("c-1")["said"], shim.counts_line(doc["counts"]))
        self.assertEqual([a["action"] for a in doc["activity"]], ["Physics window", "Check"])
        with open(os.path.join(self.project, shim.WINDOW_STATE), encoding="utf-8") as f:
            state = json.load(f)
        self.assertEqual((state["schema"], state["seq"]), ("pcbc.window.state/1", doc["seq"]))
        self.assertEqual([d["seq"] for d in self.docs], sorted(d["seq"] for d in self.docs), "seq rises")
        # The board edited in KiCad after the record: every check says so (§2 Stale).
        self.board = "(kicad_pcb edited)\n"
        self.s.flags = ("x", "y")
        self.s.ipc.submit(lambda _c: self.s._look_job())
        self.until(lambda: self.s.doc["record"]["fresh"] == "board_edited", "the edited board was not seen")

    def test_activity_says_what_a_check_changed_in_the_rows_words(self):
        """§4 After a run: a Check's Activity row names each check whose status changed since the Check before, its
        requirement in the words its row shows, each part with its value."""
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.idle()
        show = fixture("show")
        path = next(s for s in show["statements"] if s["ids"] == ["Path(SW:U1.SW>L1.1)"])
        next(v for v in path["verdicts"]["of"] if v["property"] == "current")["status"] = "pass"
        self.env["FAKE_SHOW"] = os.path.join(self.project, "show.json")
        with open(self.env["FAKE_SHOW"], "w", encoding="utf-8") as f:
            json.dump(show, f)
        self.s.dispatch({"action": "check", "id": "c-2"})
        self.until(lambda: (self.answer("c-2") or {}).get("state") == "done", "the second check was not answered")
        self.idle()
        said = shim.counts_line(self.s.doc["counts"])
        self.assertEqual(self.s.activity[-1]["result"], f"{said}; Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) · current FAIL → pass")

    def test_cancel_ends_pcbcs_process_group_and_the_record_before_stays(self):
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.idle()
        with open(os.path.join(self.project, ".pcbc/verify/live/record.json"), "rb") as f:
            before = f.read()
        self.env["FAKE_SLEEP"] = "30"
        self.s.dispatch({"action": "check", "id": "c-2"})
        self.until(lambda: os.path.exists(os.path.join(self.project, "child.pid")), "pcbc never started its child")
        with open(os.path.join(self.project, "child.pid"), encoding="utf-8") as f:
            child = int(f.read())
        t0 = time.monotonic()
        self.s.dispatch({"action": "cancel", "id": "x-1"})
        self.until(lambda: (self.answer("c-2") or {}).get("state") == "cancelled", "the check was not cancelled")
        self.assertLess(time.monotonic() - t0, 5)
        self.until(lambda: not alive(child), "pcbc's child outlived Cancel", limit=10)
        self.assertEqual(self.answer("c-2")["said"], "cancelled at step 7 of 10", "at KiCad's ERC, the sixth phase")
        self.assertEqual(self.s.activity[-1]["result"], "cancelled at step 7 of 10")
        self.assertEqual(self.answer("x-1")["state"], "done")
        with open(os.path.join(self.project, ".pcbc/verify/live/record.json"), "rb") as f:
            self.assertEqual(f.read(), before, "the record before survives")
        self.idle()
        self.s.dispatch({"action": "cancel", "id": "x-2"})
        self.assertEqual(self.answer("x-2")["state"], "refused")

    def test_a_pcbc_that_names_no_phase_is_one_step(self):
        """A pcbc built before `verify --progress` (its `verify --help` lists no such flag): the Check runs as before,
        its pcbc run one step, and nothing is refused."""
        self.env["FAKE_OLD"] = "1"
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.until(lambda: (self.answer("c-1") or {}).get("state") == "done", "the check request was not answered")
        steps = [(d["busy"]["step"], d["busy"]["of"], d["busy"]["name"]) for d in self.docs if d["busy"] and d["busy"]["step"]]
        # pcbc is asked only once the window's board is read, so the first Check's board read counts the ten steps of
        # a pcbc that names its phases; every later Check knows.
        self.assertEqual(list(dict.fromkeys(steps)), [(1, 10, flows.BOARD_STEP), (2, 3, flows.VERIFY_STEP), (3, 3, flows.ROWS_STEP)])
        self.assertEqual(self.runs("verify")[-1], f"verify {self.project} --board .pcbc/live/buck.kicad_pcb --record-dir .pcbc/verify/live --json")
        self.docs.clear()
        self.s.dispatch({"action": "check", "id": "c-2"})
        self.until(lambda: (self.answer("c-2") or {}).get("state") == "done", "the second check was not answered")
        steps = [(d["busy"]["step"], d["busy"]["of"]) for d in self.docs if d["busy"] and d["busy"]["step"]]
        self.assertEqual(list(dict.fromkeys(steps)), [(1, 3), (2, 3), (3, 3)])
        self.assertEqual(len(self.runs("verify --help")), 1, "asked once")

    def test_presses_and_writes_merge_into_one_queued_check(self):
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.env["FAKE_SLEEP"] = "1.5"
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.until(lambda: self.s.busy is not None and self.s.busy["step"] >= 2, "the check never reached pcbc")
        for rid in ("c-2", "c-3"):
            self.s.dispatch({"action": "check", "id": rid})
        expect = self.s.doc["closure"]
        self.s.dispatch({"action": "set", "id": "s-1", "key": "Net(SW).kind", "value": '"analog"', "cite": "", "expect": expect})
        self.until(lambda: (self.answer("s-1") or {}).get("state") == "done", "the write was not answered while the check ran")
        self.assertIsNotNone(self.s.busy, "the write was done while the check still ran")
        self.assertEqual([(q["action"], q["requests"]) for q in self.s.queued], [("check", ["c-2", "c-3"])])
        self.assertEqual([a["result"] for a in self.s.activity if a["action"].startswith("Set ")][0].split("; ")[-1], "Check queued")
        self.env["FAKE_SLEEP"] = "0"
        self.until(lambda: (self.answer("c-3") or {}).get("state") == "done", "the queued check never ran")
        self.idle()
        self.assertEqual(len(self.verifies()), 2, "one queued check for two presses and a write")
        self.assertEqual(self.answer("c-2")["state"], "done")

    def test_a_request_writes_straight_away_and_a_stale_closure_is_refused(self):
        """Decision 2: a request's set writes at once, under the owner's rules, with its Activity row `by` the
        request; one against a closure the file no longer has is pcbc's edit.conflict, answered refused."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        stale = self.s.doc["closure"]
        self.s.dispatch({"action": "set", "id": "a-1", "key": "Net(SW).volts", "value": "13", "cite": "TI §7.3", "expect": stale})
        self.until(lambda: (self.answer("a-1") or {}).get("state") == "done", "the request's write was not answered")
        row = next(a for a in self.s.activity if a["action"].startswith("Set "))
        self.assertEqual((row["by"], row["action"]), ("a-1", "Set Net(SW).volts = 13 V"))
        self.assertIn(f"spec set {self.project} Net(SW) volts=13 --expect {stale} --json --cite TI §7.3", self.runs("spec set"))
        self.assertTrue(self.runs("compile"), "the rules write follows the write")
        self.assertIn(("classes", [{"name": "pcbc:SW", "priority": -1, "track_width_nm": 1090000}]), self.pushed, "pcbc:* pushed with no prompt")
        self.idle()
        self.assertEqual(len(self.verifies()), 1, "decision 3: the write is checked, with no press")
        self.assertEqual(self.s.doc["record"]["fresh"], "current")
        self.s.dispatch({"action": "set", "id": "a-2", "key": "Net(SW).volts", "value": "14", "cite": "TI §7.3", "expect": stale})
        self.until(lambda: (self.answer("a-2") or {}).get("state") == "refused", "the stale write was not refused")
        self.assertTrue(self.answer("a-2")["said"].startswith("edit.conflict: "))
        self.s.dispatch({"action": "set", "id": "a-3", "key": "Net(SW).volts", "value": "14", "cite": "", "expect": self.s.doc["closure"]})
        self.until(lambda: (self.answer("a-3") or {}).get("state") == "refused", "a number with no source was written")
        self.assertEqual(self.answer("a-3")["said"], "Net(SW) volts: the window writes a number only with its source (§34.3.4): fill in Source")

    def test_a_requests_key_is_found_in_the_whole_file_whatever_the_scope(self):
        """A request acts on the physics file, not on the owner's view (the GUI pass of f2e1661, 2026-11-30: a set of
        Net(EN).volts was refused under the scope "nets SW" and done under the whole file). Its set writes; its remove
        waits for the owner with the window widened to the whole file, so the statement is there to answer."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": {**shim.empty_scope(), "nets": ["SW"]}})
        self.idle()
        self.assertNotIn("Net(EN)", [r["key"] for r in self.s.doc["requirements"]], "the scope shows SW's statements only")
        self.s.dispatch({"action": "set", "id": "a-1", "key": "Net(EN).volts", "value": "3.3", "cite": "TI §7.3", "expect": self.s.doc["closure"]})
        self.until(lambda: (self.answer("a-1") or {}).get("state") in ("done", "refused"), "the request was not answered")
        self.assertEqual(self.answer("a-1")["state"], "done", self.answer("a-1"))
        self.assertIn(f"spec set {self.project} Net(EN) volts=3.3", self.runs("spec set")[-1])
        self.assertEqual(self.s.scope["nets"], ["SW"], "a set leaves the owner's scope")
        self.idle()
        self.s.dispatch({"action": "remove", "id": "r-1", "key": "Net(EN)", "expect": self.s.doc["closure"]})
        self.until(lambda: (self.answer("r-1") or {}).get("state") == "awaiting_owner", "the remove did not wait for the owner")
        self.assertTrue(shim.whole_file(self.s.scope), "the window shows the statement the owner is asked about")
        self.assertIn("Net(EN)", [r["key"] for r in self.s.doc["requirements"]])
        self.assertEqual(self.s.ui["selected"], "Net(EN)")
        self.s.dispatch({"action": "remove", "id": "r-2", "key": "Net(NOPE)", "expect": self.s.doc["closure"]})
        self.until(lambda: (self.answer("r-2") or {}).get("state") == "refused", "a key in no file was not refused")

    def test_sync_apply_and_a_requests_remove_wait_for_the_owner(self):
        """Decision 2: Sync's Apply and Remove stay the owner's. A request's sync plans and asks (`question`, answered
        `awaiting_owner`); nothing is pushed until the owner's Apply. A request's remove waits for his Remove or Keep;
        an `answer` cannot come from a request file."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.s.dispatch({"action": "sync", "id": "y-1"})
        self.until(lambda: (self.answer("y-1") or {}).get("state") == "awaiting_owner", "the sync did not wait for the owner")
        self.assertEqual((self.s.question["kind"], self.s.question["lines"][0]), ("sync", "net class pcbc:SW: track width 1.09 mm, priority -1"))
        self.assertEqual(self.pushed, [], "nothing pushed before Apply")
        hand = os.path.join(self.project, shim.WINDOW_REQUESTS)
        session.hand_over(self.project, {"id": "z-1", "action": "answer", "kind": "sync", "yes": True})
        self.s.look_pending = True
        self.s.tick()
        self.assertEqual(self.answer("z-1")["state"], "refused")
        self.assertEqual(self.pushed, [], "a request file cannot Apply")
        self.assertEqual(os.listdir(hand), [])
        self.s.dispatch({"action": "answer", "id": "owner-1", "kind": "sync", "yes": True})
        self.until(lambda: (self.answer("y-1") or {}).get("state") == "done", "Apply was not done")
        self.assertEqual([k for k, _ in self.pushed], ["classes"])
        expect = self.s.doc["closure"]
        self.s.dispatch({"action": "remove", "id": "r-1", "key": "Net(EN)", "expect": expect})
        self.until(lambda: (self.answer("r-1") or {}).get("state") == "awaiting_owner", "the remove did not wait for the owner")
        self.assertEqual((self.s.question["kind"], self.s.question["key"]), ("remove", "Net(EN)"))
        self.s.dispatch({"action": "answer", "id": "owner-2", "kind": "remove", "yes": False})
        self.assertEqual(self.answer("r-1")["state"], "declined")
        self.assertEqual(self.runs("spec remove"), [])
        self.s.dispatch({"action": "remove", "id": "r-2", "key": "Net(EN)", "expect": expect})
        self.until(lambda: (self.answer("r-2") or {}).get("state") == "awaiting_owner", "the second remove did not wait for the owner")
        self.s.dispatch({"action": "answer", "id": "owner-3", "kind": "remove", "yes": True})
        self.until(lambda: (self.answer("r-2") or {}).get("state") == "done", "the owner's Remove was not done")
        self.assertEqual(self.runs("spec remove"), [f"spec remove {self.project} Net(EN) --expect {expect} --json"])

    def waits(self, rid):
        self.until(lambda: (self.answer(rid) or {}).get("state") == "awaiting_owner", f"{rid} did not wait for the owner")

    def attention(self):
        return [a["key"] for a in self.s.doc["attention"]]

    def test_a_question_a_newer_one_replaces_answers_its_requests_superseded(self):
        """The GUI pass of 0e81739 (2026-12-05): a second Sync replaced the list the first waited on, and the first's
        request stayed `awaiting_owner` for good. One question waits at a time; the requests of one a newer replaces are
        answered `superseded`, and the owner's Apply answers the newer's alone. A Sync that has nothing to push replaces
        an older list too, but no request's Remove. Activity names the one replaced by who asked it and when, and says
        it before the newer's own row, so its last row is what still waits (the GUI pass of d6ba763, 2026-12-26)."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.s.dispatch({"action": "sync", "id": "y-1"})
        self.waits("y-1")
        self.idle()
        self.assertIn("sync.waiting", self.attention())
        self.s.dispatch({"action": "sync", "id": "y-2"})
        self.waits("y-2")
        self.idle()
        self.assertEqual((self.answer("y-1")["state"], self.answer("y-1")["said"]), ("superseded", "a newer Sync rules took its place before the owner answered"))
        self.assertEqual(self.s.question["requests"], ["y-2"])
        first, replaced, newer = self.s.activity[-3:]
        self.assertEqual([(a["by"], a["action"]) for a in (first, replaced, newer)], [("y-1", "Sync rules"), ("window", "Sync rules"), ("y-2", "Sync rules")])
        self.assertEqual(replaced["result"], f"asked by y-1 at {first['at']}: a newer Sync rules took its place before the owner answered")
        self.assertEqual((self.s.question["asked_by"], self.s.question["asked_at"]), ("y-2", newer["at"]))
        self.s.dispatch({"action": "answer", "id": "owner-1", "kind": "sync", "yes": True})
        self.until(lambda: (self.answer("y-2") or {}).get("state") == "done", "Apply was not done")
        self.idle()
        self.assertEqual((self.answer("y-1")["state"], [k for k, _ in self.pushed]), ("superseded", ["classes"]))
        self.assertNotIn("sync.waiting", self.attention())
        # KiCad comes to hold the class by itself: the next Sync has nothing to push, so the list before it is over.
        self.s.dispatch({"action": "sync", "id": "y-3"})
        self.waits("y-3")
        self.idle()
        self.live_classes = [live_class("pcbc:SW", -1, 1090000)]
        self.s.dispatch({"action": "sync", "id": "y-4"})
        self.until(lambda: (self.answer("y-4") or {}).get("state") == "done", "a Sync with nothing to push was not done")
        self.idle()
        self.assertEqual((self.answer("y-3")["state"], self.s.question), ("superseded", None))
        self.assertNotIn("sync.waiting", self.attention())
        # A request's Remove waits: a Sync with nothing to ask leaves it, one with a list replaces it.
        self.s.dispatch({"action": "remove", "id": "r-1", "key": "Net(EN)", "expect": self.s.doc["closure"]})
        self.waits("r-1")
        self.s.dispatch({"action": "sync", "id": "y-5"})
        self.until(lambda: (self.answer("y-5") or {}).get("state") == "done", "a Sync with nothing to push was not done")
        self.idle()
        self.assertEqual((self.answer("r-1")["state"], self.s.question["kind"]), ("awaiting_owner", "remove"))
        self.live_classes = []
        self.s.dispatch({"action": "sync", "id": "y-6"})
        self.waits("y-6")
        self.assertEqual((self.answer("r-1")["state"], self.runs("spec remove")), ("superseded", []))
        self.assertEqual([(a["by"], a["action"]) for a in self.s.activity[-2:]], [("window", "Remove"), ("y-6", "Sync rules")])

    def test_review_brings_back_a_requests_remove_whatever_the_scope(self):
        """A request's Remove waits while the owner looks at another net: its attention line stays, and Review widens
        the window to the whole file again, its statement selected. Only the owner's window reviews."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.s.dispatch({"action": "remove", "id": "r-1", "key": "Net(EN)", "expect": self.s.doc["closure"]})
        self.waits("r-1")
        self.idle()
        self.assertIn("remove.waiting", self.attention())
        self.s.dispatch({"action": "window", "id": "w-2", "editor": "pcb", "scope": {**shim.empty_scope(), "nets": ["SW"]}})
        self.idle()
        self.assertNotIn("Net(EN)", [r["key"] for r in self.s.doc["requirements"]])
        self.assertIn("remove.waiting", self.attention())
        self.s.dispatch({"action": "review", "id": "owner-1"})
        self.idle()
        self.assertEqual((shim.whole_file(self.s.scope), self.s.ui["selected"]), (True, "Net(EN)"))
        self.assertIn("Net(EN)", [r["key"] for r in self.s.doc["requirements"]])
        self.assertNotIn("review", shim.ACCEPTS)
        self.s.dispatch({"action": "answer", "id": "owner-2", "kind": "remove", "yes": False})
        self.assertEqual(self.answer("r-1")["state"], "declined")
        self.assertNotIn("remove.waiting", self.attention())

    def test_a_run_taken_from_the_queue_is_running_at_once(self):
        """Between leaving the queue and being said to run, a run was neither: the engine looked idle, and a Cancel was
        refused, "nothing is running"."""
        s = session.Session(NoKiCad(), self.project, "buck", self.pcbc, env=self.env)
        s.queued.append({"action": "check", "requests": ["c-1"], "by": "c-1", "why": "request c-1"})
        self.assertEqual(s._take()["requests"], ["c-1"])
        self.assertFalse(s.idle())
        s.dispatch({"action": "cancel", "id": "x-1"})
        self.assertEqual((self.answer("x-1")["state"], s.cancel.is_set()), ("done", True))

    def closed(self, rid):
        a = self.answer(rid)
        return a["state"], a["said"]

    def test_a_window_that_closes_answers_the_question_that_waits(self):
        """A window closed on a waiting question left its request `awaiting_owner` for good, and an agent beside the
        owner polls that file. A request answered for good keeps its answer."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.s.dispatch({"action": "remove", "id": "r-1", "key": "Net(EN)", "expect": self.s.doc["closure"]})
        self.waits("r-1")
        self.idle()
        self.s.stop()
        self.assertEqual(self.closed("r-1"), ("refused", "the window closed before the owner answered"))
        self.assertEqual(self.answer("w-1")["state"], "done")

    def test_a_window_that_closes_answers_what_runs_and_what_is_queued(self):
        """The same for a Check that runs and a Sync queued behind it; the Check's own end, if it comes before the
        process ends, is still its answer, and a run begun after the close says no more than that it began."""
        self.env["FAKE_SLEEP"] = "2"
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.until(lambda: os.path.exists(os.path.join(self.project, "child.pid")), "pcbc never started")
        self.s.dispatch({"action": "sync", "id": "y-1"})
        self.assertEqual([self.answer(r)["state"] for r in ("c-1", "y-1")], ["running", "queued"])
        self.s.queued.clear()
        self.s.stop()
        self.assertEqual(self.closed("c-1"), ("cancelled", "the window closed while it ran: whether it finished is not known"))
        self.assertEqual(self.closed("y-1"), ("refused", "the window closed before it ran"))
        self.s.answer("y-1", "running", "sync running")
        self.assertEqual(self.answer("y-1")["state"], "cancelled")
        self.s.answer("c-1", "done", "the Check's own end")
        self.assertEqual(self.closed("c-1"), ("done", "the Check's own end"))

    def test_a_push_says_what_to_do_before_routing_until_done_or_the_pcb_editor_closes(self):
        """The GUI pass of ff1259c (2026-12-29): KiCad's router keeps its old rules after an Apply, and nothing said so.
        The line stays through a Check, which replaces the run strip's text; Done ends it, and so does a closed PCB
        editor, whose next open reads the new rules. A Set pushes pcbc's classes with no Apply, so it says it too. A
        request file cannot press Done."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.s.dispatch({"action": "sync", "id": "y-1"})
        self.waits("y-1")
        self.idle()
        self.assertNotIn("router.stale", self.attention(), "nothing is pushed before Apply")
        self.s.dispatch({"action": "answer", "id": "owner-1", "kind": "sync", "yes": True})
        self.until(lambda: (self.answer("y-1") or {}).get("state") == "done", "Apply was not done")
        self.assertEqual(self.answer("y-1")["said"], f"pushed SetNetClasses; {shim.ROUTER_NOTE}")
        self.s.dispatch({"action": "check", "id": "c-1"})
        self.until(lambda: (self.answer("c-1") or {}).get("state") == "done", "the Check was not done")
        self.idle()
        self.assertIn({"key": "router.stale", "text": shim.ROUTER_NOTE, "action": "routed"}, self.s.doc["attention"])
        session.hand_over(self.project, {"id": "z-1", "action": "routed"})
        self.s.look_pending = True
        self.s.tick()
        self.assertEqual(self.answer("z-1")["state"], "refused")
        self.assertIn("router.stale", self.attention())
        self.s.dispatch({"action": "routed", "id": "owner-2"})
        self.assertNotIn("router.stale", self.attention())
        self.s.dispatch({"action": "set", "id": "a-1", "key": "Net(SW).volts", "value": "13", "cite": "TI §7.3", "expect": self.s.doc["closure"]})
        self.until(lambda: (self.answer("a-1") or {}).get("state") == "done", "the write was not answered")
        self.idle()
        self.assertIn("router.stale", self.attention())
        with mock.patch("actions.open_documents", lambda c, kind="pcb": []):
            self.s.judge_kicad()
            self.s.document()
        self.assertNotIn("router.stale", self.attention())

    def test_apply_pushes_the_list_it_was_pressed_on(self):
        """Apply pressed on one Sync's list while a newer Sync runs pushes the list the owner read, never the newer's;
        the newer's still waits for him. When KiCad's project moved under the list, nothing is pushed and the new list
        waits in its place, its request `awaiting_owner` again; with nothing left to push, nothing is asked."""
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        self.s.dispatch({"action": "sync", "id": "y-1"})
        self.waits("y-1")
        self.idle()
        self.env.update(FAKE_WIDTH="2.5", FAKE_COMPILE_SLEEP="1")
        self.s.dispatch({"action": "sync", "id": "y-2"})
        self.until(lambda: self.s.busy is not None and self.s.busy["action"] == "sync", "the newer Sync never ran")
        self.s.dispatch({"action": "answer", "id": "owner-1", "kind": "sync", "yes": True})
        self.until(lambda: (self.answer("y-1") or {}).get("state") == "done", "Apply was not done")
        self.idle()
        self.assertEqual([c["track_width_nm"] for _, classes in self.pushed for c in classes], [1090000], "the list Apply was pressed on")
        self.assertEqual((self.answer("y-2")["state"], self.s.question["lines"][0]), ("awaiting_owner", "net class pcbc:SW: track width 2.5 mm, priority -1"))
        # KiCad's project moves under the question: the list is new, and waits again.
        self.live_patterns = [{"pattern": "OLD", "netclass": "pcbc:OLD"}]
        self.s.dispatch({"action": "answer", "id": "owner-2", "kind": "sync", "yes": True})
        self.until(lambda: self.s.question is not None and self.s.idle(), "the new list was not asked")
        self.assertIn("pattern OLD removed", self.s.question["lines"])
        self.assertEqual((len(self.pushed), self.answer("y-2")["state"], self.s.question["requests"]), (1, "awaiting_owner", ["y-2"]))
        self.live_patterns = []
        self.live_classes = [live_class("pcbc:SW", -1, 2500000)]
        self.s.dispatch({"action": "answer", "id": "owner-3", "kind": "sync", "yes": True})
        self.until(lambda: (self.answer("y-2") or {}).get("state") == "done", "an Apply with nothing left to push was not done")
        self.idle()
        self.assertEqual((len(self.pushed), self.s.question), (1, None))

    def test_kicads_client_is_called_from_the_ipc_thread_alone(self):
        from kiapi.client import PB

        with self.assertRaises(AssertionError) as e:
            self.s.ipc.client.call(PB["common.commands.base_commands_pb2"].Ping())
        self.assertIn("not the window's IPC thread", str(e.exception))
        names = []
        self.s.ipc(lambda c: names.append(threading.current_thread().name))
        self.assertEqual(names, ["pcbc-ipc"])

    def test_a_select_request_moves_the_window_and_an_unknown_key_is_refused(self):
        self.s.dispatch({"action": "window", "id": "w-1", "editor": "pcb", "scope": shim.empty_scope()})
        self.idle()
        moved = []
        self.s.publish_to = lambda doc, move: moved.append(move)
        self.s.dispatch({"action": "select", "id": "q-1", "key": "Rail(VIN).ripple_mv"})
        self.assertEqual((moved[-1], self.answer("q-1")["state"]), ({"tab": "requirements", "selected": "Rail(VIN).ripple_mv"}, "done"))
        self.s.dispatch({"action": "select", "id": "q-2", "key": "Rail(NOPE).x"})
        self.assertEqual((self.answer("q-2")["state"], self.answer("q-2")["said"]), ("refused", "no row has the key Rail(NOPE).x"))


# A window as KiCad runs one (`entry.run`, the real wx window and its timer), in a process of its own: never shown,
# with no pcbc located, so its poll asks its KiCad only the `Ping`; it prints what it says and the line KiCad's status
# bar would show.
WINDOW = """
import sys
sys.path.insert(0, {plugin!r})
import entry, session, window
from kiapi.client import Client
window.bring_to_front = lambda frame: None
session.GONE_S = {gone_s!r}

def open_window(s, lock, request):
    s.pcbc, s.why = None, "no pcbc located"
    window.run(s, lock, request)

print(entry.run("window", "pcb", lambda: Client({socket!r}, token="first", timeout_ms={timeout_ms!r}), open_window, print), flush=True)
"""


def held(project):
    """Whether a process holds the project's window lock (an `flock` this process cannot take)."""
    import fcntl

    with open(os.path.join(project, shim.WINDOW_LOCK), "a+", encoding="utf-8") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            return True
        fcntl.flock(f, fcntl.LOCK_UN)
        return False


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


class AWindowWhoseKiCadIsGone(unittest.TestCase):
    """§34.3.1: a window ends once the KiCad that opened it is gone (its parent another process, another KiCad on the
    socket, or the socket silent for GONE_S) and frees the lock, so the next press, in a new KiCad, takes it and opens
    a fresh window; a failure that holds is said once. Each window is a real one in a process of its own (`WINDOW`)."""

    def setUp(self):
        self.project = tempfile.mkdtemp(prefix="pcbc-kicad-gone-", dir=os.environ.get("PCBC_SCRATCH"))
        self.sock_dir = tempfile.mkdtemp(prefix="pcbc-kicad-api-")
        self.socket = os.path.join(self.sock_dir, "api.sock")
        self.log = os.path.join(self.project, "window.log")
        self.kicad = KiCadOnASocket(self.project, self.socket, "first")
        self.procs = []

    def tearDown(self):
        for p in self.procs:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(p.pid, signal.SIGKILL)
            p.wait()
        self.kicad.close()
        self.assertEqual(self.kicad.faults, [])
        shutil.rmtree(self.project, ignore_errors=True)
        shutil.rmtree(self.sock_dir, ignore_errors=True)

    def code(self, gone_s=session.GONE_S, timeout_ms=500):
        return WINDOW.format(plugin=PLUGIN, gone_s=gone_s, socket=self.socket, timeout_ms=timeout_ms)

    def polling(self, alive_check):
        """Until the window has polled its KiCad once; then the pid the lock file names, the window's."""
        deadline = time.monotonic() + 30
        while "Ping" not in self.kicad.calls:
            self.assertTrue(alive_check(), self.said())
            self.assertLess(time.monotonic(), deadline, "the window never polled")
            time.sleep(0.05)
        self.assertTrue(held(self.project))
        with open(os.path.join(self.project, shim.WINDOW_LOCK), encoding="utf-8") as f:
            return int(f.read())

    def said(self):
        if not os.path.exists(self.log):
            return ""
        with open(self.log, encoding="utf-8") as f:
            return f.read()

    def spawn(self, code, **kw):
        """A process in a group of its own, killed with what it started when the test ends."""
        p = subprocess.Popen([sys.executable, "-c", code], start_new_session=True, **kw)
        self.procs.append(p)
        return p

    def start(self, gone_s=session.GONE_S):
        with open(self.log, "w", encoding="utf-8") as out:
            p = self.spawn(self.code(gone_s), stdout=out, stderr=subprocess.STDOUT)
        self.assertEqual(self.polling(lambda: p.poll() is None), p.pid)
        return p

    def a_new_press_opens_a_fresh_window(self, token):
        """The lock is free, and the next press of the Physics window, in the KiCad now on the socket, becomes the
        window."""
        self.assertFalse(held(self.project))
        owner = Owner()
        code, said = entry.run("window", "pcb", lambda: Client(self.socket, token=token, timeout_ms=5000), owner.open_window, owner.message)
        self.assertEqual((code, said, owner.messages), (0, "the physics window closed", []))
        (s, request), = owner.opened
        self.assertEqual((s.project, request["action"]), (self.project, "window"))

    def test_another_kicad_on_the_socket_ends_the_window(self):
        p = self.start()
        self.kicad.token = "second"
        self.assertEqual(p.wait(timeout=20), 0, self.said())
        gone = "the KiCad on its API socket is not the one that opened it (Ping: AS_TOKEN_MISMATCH the provided kicad_token did not match this KiCad instance's token)"
        lines = self.said().splitlines()
        self.assertEqual(lines[-2:], [f"the physics window ends: {gone}", repr((0, f"the physics window ended: {gone}"))])
        self.a_new_press_opens_a_fresh_window("second")

    def test_a_socket_that_answers_nothing_ends_the_window_after_the_grace(self):
        """The socket's KiCad quits: the window's first Ping times out, every later one is refused; each failure is
        said once, and the window ends GONE_S (1 s here, four polls) after the first."""
        p = self.start(gone_s=1.0)
        self.kicad.close()
        t0 = time.monotonic()
        self.assertEqual(p.wait(timeout=20), 0, self.said())
        self.assertGreaterEqual(time.monotonic() - t0, 1.0)
        lines = self.said().splitlines()
        unanswered = [line for line in lines if line.startswith(f"KiCad's API at ipc://{self.socket} did not answer Ping: ")]
        self.assertTrue(unanswered, lines)
        self.assertEqual(len(unanswered), len(set(unanswered)), lines)
        gone = [line for line in lines if line.startswith(f"the physics window ends: KiCad's API has answered nothing for 1 s (KiCad's API at ipc://{self.socket} did not answer Ping: ")]
        self.assertEqual(len(gone), 1, lines)
        self.assertTrue(lines[-1].startswith("(0, \"the physics window ended: KiCad's API has answered nothing for 1 s"), lines)
        self.kicad = KiCadOnASocket(self.project, self.socket, "second")
        self.a_new_press_opens_a_fresh_window("second")

    def test_a_window_whose_kicad_quit_ends_at_once_though_a_call_is_unanswered(self):
        """The KiCad that ran the action quits with the window's call in flight, the socket open and never answering
        it (as a KiCad busy quitting holds it), and the client's timeout the real 30 s: the window, now the system's
        child, ends within a few seconds, and the call cut short is not said."""
        kicad = f"import subprocess, sys, time\nsubprocess.Popen([sys.executable, '-c', {self.code(timeout_ms=30000)!r}], stdout=open({self.log!r}, 'w'), stderr=subprocess.STDOUT)\ntime.sleep(600)\n"
        k = self.spawn(kicad)
        pid = self.polling(lambda: k.poll() is None)
        self.kicad.hold = True
        deadline = time.monotonic() + 10
        while not self.kicad.held:
            self.assertLess(time.monotonic(), deadline, "no call was held")
            time.sleep(0.05)
        k.send_signal(signal.SIGKILL)
        k.wait()
        t0 = time.monotonic()
        while alive(pid):
            self.assertLess(time.monotonic() - t0, 20, self.said())
            time.sleep(0.05)
        self.assertLess(time.monotonic() - t0, 5, "the window waited out its call")
        gone = f"the KiCad that opened it (pid {k.pid}) has quit"
        lines = self.said().splitlines()
        self.assertEqual(lines[-2:], [f"the physics window ends: {gone}", repr((0, f"the physics window ended: {gone}"))])
        self.assertEqual([line for line in lines if "did not answer" in line], [])
        self.a_new_press_opens_a_fresh_window("first")

    def test_the_rules_of_reach(self):
        """No reply is raised for GONE_S from the first, and an answer, a refusal included, starts the count again;
        then the KiCad is gone for good, and the window asks it nothing more."""
        def unanswered():
            return Unanswered("Ping", "ipc://x", "Connection refused")

        client = Answers(unanswered(), Refused("Ping", "AS_NOT_READY", "KiCad is not ready to reply"), unanswered(), unanswered())
        s = session.Session(client, self.project, "buck", None)
        before = session.GONE_S
        session.GONE_S = 0.3
        try:
            with self.assertRaises(Unanswered):
                s.reach()
            time.sleep(0.2)
            s.reach()
            time.sleep(0.2)
            with self.assertRaises(Unanswered):
                s.reach()
            time.sleep(0.35)
            with self.assertRaises(session.Gone) as e:
                s.reach()
            self.assertEqual(str(e.exception), "KiCad's API has answered nothing for 0.3 s (KiCad's API at ipc://x did not answer Ping: Connection refused)")
            with self.assertRaises(session.Gone):
                s.reach()
        finally:
            session.GONE_S = before
        self.assertEqual(client.calls, ["Ping"] * 4)
        self.assertEqual(s.gone, str(e.exception))

    def test_requests_left_for_an_ended_window_are_dropped_by_the_next(self):
        """A request handed over while a window was ending is not served, hours later, by the next window."""
        session.hand_over(self.project, {"action": "sync", "editor": "pcb", "scope": shim.empty_scope()})
        lock = session.take_lock(self.project)
        try:
            self.assertEqual(session.take_requests(self.project), [])
        finally:
            lock.close()


if __name__ == "__main__":
    unittest.main()

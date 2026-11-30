# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window's state, with no window (docs/rust-architecture.md §34.3): one per project, held by an `flock`
on `.pcbc/window.lock`; a pressed action that finds the lock held hands its request to `.pcbc/window.request/` and
exits. The window lives as long as the KiCad that opened it. The window's rows are `pcbc spec show`'s, every edit is
a `pcbc spec` verb against the closure it showed, each successful write is followed by the rules write, and the files
the rows read (`spec show`'s `reads`) and KiCad's modified flags are polled for changes. `window.py` draws it; the
tests drive it directly."""
import fcntl
import hashlib
import os
import tempfile
import threading
import time

import actions
import flows
import shim
from kiapi.client import Refused, Unanswered

# How often the window looks at its KiCad, its requests, the files its rows read and KiCad's modified flags: a quarter
# of §34.11.1 row P2's 1 s for a model edit to show (items 7, 11), so a poll and a read of the rows fit in it. How often
# Pick in order reads the board's selection: the 300 ms §34.3.2 states.
POLL_S = 0.25
PICK_S = 0.3
# How long KiCad's API may leave the window's calls unanswered before the window takes its KiCad as gone, counted
# from the first call with no reply: one call that times out (KiCad busy past the client's timeout) does not end the
# window, and a socket that refuses every call ends it within seconds. It is no physics number and no owner's choice.
GONE_S = 5.0


class Gone(Exception):
    """The KiCad that opened the window serves it no more (§34.3.1); the message says how the window knows."""


def take_lock(project):
    """The window's lock (§34.3.1): an open file holding an exclusive `flock` on `.pcbc/window.lock`, as KiCad's own
    lock files are held, so a crashed window leaves no live lock; None when a running window holds it. Requests left
    in `.pcbc/window.request/` were handed to a window that ended without taking them, and are dropped."""
    flows.own_dir(project)
    path = os.path.join(project, shim.WINDOW_LOCK)
    f = open(path, "a+", encoding="utf-8")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        f.close()
        return None
    f.seek(0)
    f.truncate()
    f.write(f"{os.getpid()}\n")
    f.flush()
    take_requests(project)
    return f


def hand_over(project, request):
    """A request for the running window: written atomically, one file each, named by the time it was made so the
    window takes them in order."""
    flows.own_dir(project)
    d = os.path.join(project, shim.WINDOW_REQUESTS)
    os.makedirs(d, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=d, prefix=".new-")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(shim.request_text(request["action"], request["editor"], request["scope"]))
    os.replace(tmp, os.path.join(d, f"{time.time_ns():020d}-{os.getpid()}.json"))


def take_requests(project):
    """The requests handed over since the last look, oldest first, each removed as it is read; one that does not
    read as a request is dropped."""
    d = os.path.join(project, shim.WINDOW_REQUESTS)
    if not os.path.isdir(d):
        return []
    out = []
    for name in sorted(n for n in os.listdir(d) if n.endswith(".json")):
        path = os.path.join(d, name)
        try:
            with open(path, encoding="utf-8") as f:
                text = f.read()
            os.remove(path)
        except OSError:
            continue
        r = shim.read_request(text)
        if r is not None:
            out.append(r)
    return out


def _settings(client):
    return shim.settings_file(actions.plugin_settings_path(client, shim.IDENTIFIER))


def find_pcbc(client):
    """The pcbc binary (§34.3.1): the path saved in the plugin's settings (`pcbc.json` under
    `GetPluginSettingsPath`), `$PCBC_BIN`, `~/.cargo/bin/pcbc`, `/usr/local/bin/pcbc`. (path, None), or (None, the
    paths tried) when none is there: the window then offers Locate pcbc."""
    settings = _settings(client)
    text = None
    if os.path.exists(settings):
        with open(settings, encoding="utf-8") as f:
            text = f.read()
    candidates = shim.pcbc_candidates(shim.saved_pcbc(text), os.environ, os.path.expanduser("~"))
    try:
        return shim.find_pcbc(candidates, os.path.isfile), None
    except shim.Stop as e:
        return None, str(e)


def save_pcbc(client, chosen):
    """Locate pcbc's choice, saved where `find_pcbc` reads it first, so it holds after a KiCad restart."""
    settings = _settings(client)
    os.makedirs(os.path.dirname(settings), exist_ok=True)
    with open(settings, "w", encoding="utf-8") as f:
        f.write(shim.settings_text(chosen))


class Session:
    """One project's window: what it shows and the writes behind it. `client` is the KiCad API client (a call KiCad
    refuses raises `Refused`, which the window says), `pcbc` the binary, or None until it is located (`why` then says
    where it was looked for). It is made in the action's process, whose parent is the KiCad that ran the action
    (`kicad_pid`); `gone` says why that KiCad serves it no more, once it does not."""

    def __init__(self, client, project, stem, pcbc, env=None, why=None):
        self.kicad_pid = os.getppid()
        self.gone = None
        self.unanswered = None
        self.client = client
        self.project = project
        self.stem = stem
        self.pcbc = pcbc
        self.why = why
        self.env = env
        self.editor = "pcb"
        self.scope = shim.empty_scope()
        self.show = None
        self.missing = False
        self.lang = None
        self.watch = {}
        self.unsaved = {}
        self.findings = None
        self.flags = None
        self.build = None
        self.saved_lines = (None, None)
        self.held = {"board": None, "sheet": None, "banner": None}

    # Its KiCad (§34.3.1).

    def watch_kicad(self):
        """The window's watch on its KiCad, a thread of its own: once the window's parent is another process (the
        KiCad that opened it has quit, and the system adopted the window), `gone` says so and the client is closed.
        A call in flight then returns at once, though that KiCad will never answer it, and the window ends at its
        next poll, not after the client's timeout."""

        def watching():
            while os.getppid() == self.kicad_pid:
                time.sleep(POLL_S)
            self.gone = f"the KiCad that opened it (pid {self.kicad_pid}) has quit"
            self.client.close()

        threading.Thread(target=watching, name="pcbc-kicad-watch", daemon=True).start()

    def reach(self):
        """The poll's first step: whether the KiCad that opened the window still serves it. It does not (`Gone`, kept
        in `gone`, and final) once `watch_kicad` has seen that KiCad quit, once another KiCad answers on the socket
        (`AS_TOKEN_MISMATCH`: each instance has its own token, and the client holds the one its KiCad gave the
        action), or once KiCad's API has answered no call for GONE_S. A call with no reply before then is raised
        (`Unanswered`): the poll asks KiCad nothing more and says it. Any other answer, a refusal included, is KiCad
        there."""
        if self.gone is None:
            try:
                actions.ping(self.client)
                self.unanswered = None
            except Refused as e:
                self.unanswered = None
                if e.status == "AS_TOKEN_MISMATCH":
                    self.gone = f"the KiCad on its API socket is not the one that opened it ({e})"
            except Unanswered as e:
                now = time.monotonic()
                if self.unanswered is None:
                    self.unanswered = now
                if now - self.unanswered < GONE_S:
                    raise
                self.gone = f"KiCad's API has answered nothing for {GONE_S:g} s ({e})"
        if self.gone is not None:
            raise Gone(self.gone)

    # Reading.

    def physics(self):
        return os.path.join(self.project, f"{self.stem}.physics.star")

    def refresh(self):
        """`pcbc spec show` on the current scope; the files to watch; whether the project has a physics file. With no
        pcbc located, nothing is read."""
        if self.pcbc is None:
            self.show = None
            return None
        if self.lang is None:
            self.lang = flows.run_pcbc([self.pcbc, "lang", "--json"], "lang", self.env)
        if self.build is None:
            self.build = actions.kicad_binary_path(self.client, "kicad-cli")
        self.missing = not os.path.exists(self.physics())
        if self.missing:
            self.show = None
            self.watch = shim.stamps([self.physics()], os.stat)
            return None
        doc = flows.run_pcbc(shim.show_command(self.pcbc, self.project, self.scope), "spec show", self.env)
        if not doc.get("ok"):
            self.show = doc
            self.watch = shim.stamps([self.physics()], os.stat)
            return doc
        self.show = doc
        self.watch = shim.stamps(doc["reads"], os.stat)
        return doc

    def changed(self):
        """Whether any file the rows read changed since they were read."""
        return shim.stamps(list(self.watch), os.stat) != self.watch

    def rows(self):
        if not self.show or not self.show.get("ok"):
            return []
        return shim.physics_rows(self.show, shim.gap_fields(self.lang))

    def offers(self):
        """What the window offers to add for its scope (§34.3.2's table)."""
        return shim.add_offers(self.scope, self.rows(), ((self.show or {}).get("scope") or {}).get("pair"))

    def apply(self, request):
        """A request handed over by a pressed action: the editor and scope it brings (an action other than the Physics
        window keeps the scope)."""
        if request["action"] == "window":
            self.editor = request["editor"]
            self.scope = request["scope"]

    # What pcbc does not see.

    def look(self):
        """What KiCad's editors hold, asked once (§34.3.1): the window's own board file and schematic among KiCad's
        open documents (a document of another directory is another project's, whatever its name), and the banner
        while it holds neither."""
        boards, sheets = flows.documents(self.client, "pcb"), flows.documents(self.client, "sch")
        board = shim.own_doc(boards, self.project, "pcb")
        return {
            "board": board["board_filename"] if board else None,
            "sheet": shim.own_doc(sheets, self.project, "sch"),
            "banner": shim.kicad_banner(boards + sheets, self.project),
        }

    def _flags(self, held):
        sheet, board = held["sheet"], held["board"]
        return (
            None if sheet is None else actions.modified(self.client, doc=flows.sheet_doc(sheet)),
            None if board is None else actions.modified(self.client, board),
        )

    def edits_changed(self):
        """Whether KiCad's modified flag of the window's sheet or board changed since the edits were last judged (an
        edit after a save, an undo back to it), or KiCad's editors came to hold another project (the window's closed,
        another opened): a few cheap calls the window makes at every poll, after which `check_unsaved` judges the
        edits again."""
        held = self.look()
        return (self._flags(held), held["banner"]) != (self.flags, self.held["banner"])

    def check_unsaved(self):
        """Edits pcbc would not see (§34.3.3): the schematic's modified flag; for the board, pcbc's `board.lines` of
        KiCad's live board against those of the saved file, never the modified flag (a Sync's push sets it with
        nothing changed). Both boards are judged under the physics file shown, so neither is judged while it does not
        load (then the window says that instead); the saved file's lines are kept while its bytes and the closure are
        unchanged."""
        out = {"sheet": False, "board": False}
        if self.pcbc is None:
            return out
        self.held = self.look()
        name = self.held["board"]
        self.flags = self._flags(self.held)
        out["sheet"] = self.flags[0] == "DMS_MODIFIED"
        if name is not None and self.show and self.show.get("ok") and not self.show.get("unbound"):
            with open(os.path.join(self.project, name), "rb") as f:
                key = (hashlib.sha256(f.read()).hexdigest(), self.show["closure"]["sha"])
            if self.saved_lines[0] != key:
                self.saved_lines = (key, flows.board_lines(self.pcbc, self.project, name, shim.COMPARE_SAVED, self.env))
            flows.write_atomic(os.path.join(self.project, shim.live_board(self.stem)), actions.board_text(self.client, name))
            lines = flows.board_lines(self.pcbc, self.project, shim.live_board(self.stem), shim.COMPARE_LIVE, self.env)
            out["board"] = lines is not None and self.saved_lines[1] is not None and lines != self.saved_lines[1]
        self.unsaved = out
        return out

    def banners(self):
        if self.pcbc is None:
            return [(f"{self.why}: Locate pcbc", "locate")]
        first = [b for b in (self.held["banner"], shim.kicad_build(self.build)) if b]
        if self.missing:
            return first + [("This project has no physics file: Create physics file", "init")]
        if self.show is not None and not self.show.get("ok"):
            return first + [("pcbc could not read the project: " + "; ".join(shim.fact_line(f) for f in self.show.get("facts", []) if f.get("severity") == "error"), None)]
        return first + shim.banners(self.show, self.editor, self.unsaved)

    # Writing: one pcbc verb against the closure shown, then the rules write (§34.3.4).

    def located(self):
        """The pcbc binary, or a stop saying where it was looked for."""
        if self.pcbc is None:
            raise shim.Stop(f"{self.why}: Locate pcbc")
        return self.pcbc

    def _write(self, argv, command):
        """A verb's document; on success the rules write and fresh rows. Returns (pcbc's document, the rules write's
        result or None)."""
        doc = flows.run_pcbc(argv, command, self.env)
        rules = None
        if doc.get("ok"):
            rules = self.rules_write()
        self.refresh()
        return doc, rules

    def expect(self):
        """The closure of the rows shown now. The window takes it when the owner opens an edit, before its dialog,
        and writes against it: a file changed while he types (the poll reads the rows again under the dialog) is then
        `edit.conflict`, never written over (§34.3.4)."""
        self.located()
        if not self.show or not self.show.get("ok"):
            raise shim.Stop("the physics file's rows are not read: nothing to write against")
        return self.show["closure"]["sha"]

    def set_field(self, row_id, field, value, cite, expect):
        return self._write(shim.set_command(self.pcbc, self.project, row_id, field, value, cite, expect), "spec set")

    def add(self, statement, positionals, fields, source, expect):
        return self._write(shim.add_command(self.pcbc, self.project, statement, positionals, fields, source, expect), "spec add")

    def remove(self, row_id, expect):
        return self._write(shim.remove_command(self.pcbc, self.project, row_id, expect), "spec remove")

    def init(self):
        return self._write(shim.init_command(self.located(), self.project), "spec init")

    def accept(self):
        """Accept a changed circuit: `pcbc spec record`, which rewrites the physics file's record."""
        return self._write(shim.record_command(self.located(), self.project), "spec record")

    def rules_write(self):
        return flows.rules_write(self.client, self.pcbc, self.project, self.stem, self.env)

    # The actions, in the window: each on the window's own project's board or schematic, or a stop naming both
    # projects before anything is done (§34.3.1).

    def verify(self):
        self.findings = flows.verify_physics(self.client, self.located(), self.project, self.env)
        return self.findings

    def full(self):
        self.findings = flows.full_check(self.client, self.located(), self.project, self.env)
        return self.findings

    def sync(self, approve):
        self.findings = flows.sync_rules(self.client, self.located(), self.project, approve, self.env)
        return self.findings

    def jump(self, names):
        """A row's jump in the editor the scope came from, on the window's board or its schematic's open sheet."""
        if self.editor == "pcb":
            return flows.jump(self.client, "pcb", names, flows.window_board(self.client, self.project)[2], None)
        return flows.jump(self.client, "sch", names, None, flows.window_sheet(self.client, self.project))

    def jump_finding(self, row):
        """A finding's jump (§34.6): `FocusOnItems` on its board items, in the window's board."""
        if not row["jump"]:
            raise shim.Stop("this finding has no place on the board")
        board = flows.window_board(self.client, self.project)[2]
        actions.focus(self.client, actions.document("pcb", board_filename=board), row["jump"])
        return len(row["jump"])

    def pick(self, order):
        """Pick in order's next step: the pads selected on the window's board now, appended to `order` (§34.3.2)."""
        board = flows.window_board(self.client, self.project)[2]
        scope = flows.selection_scope(self.client, "pcb", actions.document("pcb", board_filename=board))
        return shim.pick(order, scope["pads"]), scope["pad_nets"]


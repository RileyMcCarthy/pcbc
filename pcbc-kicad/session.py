# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window's state, with no window (docs/rust-architecture.md §34.3): one per project, held by an `flock`
on `.pcbc/window.lock`; a pressed action that finds the lock held hands its request to `.pcbc/window.request/` and
exits. The window's rows are `pcbc spec show`'s, every edit is a `pcbc spec` verb against the closure it showed,
each successful write is followed by the rules write, and the files the rows read are polled for changes. `window.py`
draws it; the tests drive it directly."""
import fcntl
import hashlib
import os
import tempfile
import time

import actions
import flows
import shim

# How often the window looks at its requests and at the files its rows read, and how often Pick in order reads the
# board's selection: owner preferences, headroom under §34.11.1 row P2's 1 s for a model edit to show (items 7, 11)
# and the 300 ms §34.3.2 states for Pick in order.
POLL_S = 0.25
PICK_S = 0.3


def take_lock(project):
    """The window's lock (§34.3.1): an open file holding an exclusive `flock` on `.pcbc/window.lock`, as KiCad's own
    lock files are held, so a crashed window leaves no live lock; None when a running window holds it."""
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
    where it was looked for)."""

    def __init__(self, client, project, stem, pcbc, env=None, why=None):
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
        self.saved_lines = (None, None)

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
        self.watch = shim.stamps(shim.watched(doc, self.project, self.stem), os.stat)
        return doc

    def changed(self):
        """Whether any file the rows read changed since they were read."""
        return shim.stamps(list(self.watch), os.stat) != self.watch

    def rows(self):
        if not self.show or not self.show.get("ok"):
            return []
        return shim.physics_rows(self.show, shim.gap_fields(self.lang))

    def apply(self, request):
        """A request handed over by a pressed action: the editor and scope it brings (an action other than the Physics
        window keeps the scope)."""
        if request["action"] == "window":
            self.editor = request["editor"]
            self.scope = request["scope"]

    # What pcbc does not see.

    def check_unsaved(self):
        """Edits pcbc would not see (§34.3.3): the schematic's modified flag; for the board, pcbc's `board.lines` of
        KiCad's live board against those of the saved file, never the modified flag (a Sync's push sets it with
        nothing changed). The saved file's lines are kept while its bytes are unchanged."""
        out = {"sheet": False, "board": False}
        if self.pcbc is None:
            return out
        sheet = flows.sheet_open(self.client)
        if sheet is not None:
            out["sheet"] = actions.modified(self.client, doc=flows.sheet_doc(sheet)) == "DMS_MODIFIED"
        board = flows.board_open(self.client, self.stem)
        if board is not None and not self.missing:
            saved = os.path.join(self.project, board)
            with open(saved, "rb") as f:
                key = hashlib.sha256(f.read()).hexdigest()
            if self.saved_lines[0] != key:
                self.saved_lines = (key, flows.board_lines(self.pcbc, self.project, board, shim.COMPARE_SAVED, self.env))
            live = os.path.join(self.project, shim.live_board(self.stem))
            flows.write_atomic(live, actions.board_text(self.client, board))
            lines = flows.board_lines(self.pcbc, self.project, shim.live_board(self.stem), shim.COMPARE_LIVE, self.env)
            out["board"] = lines is not None and self.saved_lines[1] is not None and lines != self.saved_lines[1]
        self.unsaved = out
        return out

    def banners(self):
        if self.pcbc is None:
            return [(f"{self.why}: Locate pcbc", "locate")]
        if self.missing:
            return [("This project has no physics file: Create physics file", "init")]
        if self.show is not None and not self.show.get("ok"):
            return [("The physics file does not load: " + "; ".join(f"{f['code']}: {f['message']}" for f in self.show.get("facts", []) if f.get("severity") == "error"), None)]
        return shim.banners(self.show, self.editor, self.unsaved)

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
        """The closure the rows were read from: what every write is made against."""
        self.located()
        if not self.show or not self.show.get("ok"):
            raise shim.Stop("the physics file's rows are not read: nothing to write against")
        return self.show["closure"]["sha"]

    def set_field(self, row_id, field, value, cite):
        return self._write(shim.set_command(self.pcbc, self.project, row_id, field, value, cite, self.expect()), "spec set")

    def add(self, statement, positionals, fields, source):
        return self._write(shim.add_command(self.pcbc, self.project, statement, positionals, fields, source, self.expect()), "spec add")

    def remove(self, row_id):
        return self._write(shim.remove_command(self.pcbc, self.project, row_id, self.expect()), "spec remove")

    def init(self):
        return self._write(shim.init_command(self.located(), self.project), "spec init")

    def accept(self):
        """Accept a changed circuit: `pcbc spec record`, which rewrites the physics file's record."""
        return self._write(shim.record_command(self.located(), self.project), "spec record")

    def rules_write(self):
        return flows.rules_write(self.client, self.pcbc, self.project, self.stem, self.env)

    # The actions, in the window.

    def verify(self):
        self.findings = flows.verify_physics(self.client, self.located(), self.env)
        return self.findings

    def full(self):
        self.findings = flows.full_check(self.client, self.located(), self.env)
        return self.findings

    def sync(self, approve):
        self.findings = flows.sync_rules(self.client, self.located(), approve, self.env)
        return self.findings

    def jump(self, names):
        """A row's jump in the editor the scope came from, with the board or the schematic's open sheet."""
        return flows.jump(self.client, self.editor, names, flows.board_open(self.client, self.stem), flows.sheet_open(self.client))

    def jump_finding(self, row):
        """A finding's jump (§34.6): `FocusOnItems` on its board items."""
        if not row["jump"]:
            raise shim.Stop("this finding has no place on the board")
        actions.focus(self.client, actions.document("pcb", board_filename=self.findings.board), row["jump"])
        return len(row["jump"])

    def pick(self, order):
        """Pick in order's next step: the pads selected on the board now, appended to `order` (§34.3.2)."""
        board = flows.board_open(self.client, self.stem)
        if board is None:
            raise shim.Stop("Pick in order reads the board: no board of this project is open")
        scope = flows.selection_scope(self.client, "pcb", actions.document("pcb", board_filename=board))
        return shim.pick(order, scope["pads"]), scope["pad_nets"]


# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window's engine, with no window (docs/rust-architecture.md §34.3, docs/window-redesign.md §4, §5):
one per project, held by an `flock` on `.pcbc/window.lock`; a pressed action that finds the lock held hands its
request to `.pcbc/window.request/` and exits. The window lives as long as the KiCad that opened it.

Every button and every request file go through one `dispatch`. The engine keeps one document, `shim.state_doc`, which
it writes to `.pcbc/window/state.json` and hands to the window, which draws nothing else. Its threads:
- IPC: owns KiCad's one client (`Owned` asserts it); every KiCad call runs there.
- work: runs Check and Sync rules, one at a time; what arrives meanwhile queues as one item each, merged.
- read: runs `spec show` after a file change, and the writes (each a pcbc verb against the closure the owner or the
  request saw, then the rules write, then the rows read again, then a Check queued), so a write or a model's edit shows
  while a Check runs.
- the window's own (UI) thread calls `tick` at its POLL_S timer: requests, file stats, and the look at KiCad handed
  to the IPC thread; no IPC and no subprocess.
Until `start`, nothing is threaded and every method runs where it is called (the tests drive it so)."""
import fcntl
import hashlib
import json
import os
import queue
import re
import tempfile
import threading
import time
import traceback

import actions
import flows
import shim
from kiapi.client import Refused, Unanswered

# How often the window looks at its KiCad, its requests, the files its rows read and KiCad's modified flags: a quarter
# of §34.11.1 row P2's 1 s for a model edit to show (items 7, 11), so a poll and a read of the rows fit in it. How often
# Pick pads in order reads the board's selection: the 300 ms §34.3.2 states.
POLL_S = 0.25
PICK_S = 0.3
# How long KiCad's API may leave the window's calls unanswered before the window takes its KiCad as gone, counted
# from the first call with no reply: one call that times out (KiCad busy past the client's timeout) does not end the
# window, and a socket that refuses every call ends it within seconds. It is no physics number and no owner's choice.
GONE_S = 5.0
# How many Activity rows the document keeps, newest last: a day's work at a press a minute. No measure of anything.
ACTIVITY_KEPT = 500
# What each kind of question to the owner is called where the window says it.
ASKED = {"sync": "Sync rules", "remove": "Remove"}
# What a request not yet answered for good is answered when the window closes, by the state its last answer gave.
CLOSED = {
    "queued": ("refused", "the window closed before it ran"),
    "running": ("cancelled", "the window closed while it ran: whether it finished is not known"),
    "awaiting_owner": ("refused", "the window closed before the owner answered"),
}
STOPS = (shim.Stop, Refused, Unanswered)


class Gone(Exception):
    """The KiCad that opened the window serves it no more (§34.3.1); the message says how the window knows."""


def take_lock(project):
    """The window's lock (§34.3.1): an open file holding an exclusive `flock` on `.pcbc/window.lock`, as KiCad's own
    lock files are held, so a crashed window leaves no live lock; None when a running window holds it. Requests left
    in `.pcbc/window.request/` were handed to a window that ended without taking them: each is answered refused, so
    no request is dropped silently, and none is served hours later."""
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
    for request, why in take_requests(project):
        respond(project, request.get("id"), "refused", why or "handed to a window that ended before it took the request")
    return f


def hand_over(project, request):
    """A request for the running window: written atomically, one file each, named by the time it was made so the
    window takes them in order."""
    flows.own_dir(project)
    d = os.path.join(project, shim.WINDOW_REQUESTS)
    os.makedirs(d, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=d, prefix=".new-")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(shim.request_text(request))
    os.replace(tmp, os.path.join(d, f"{time.time_ns():020d}-{os.getpid()}.json"))


def take_requests(project):
    """The requests handed over since the last look, oldest first, each removed as it is read: (request, None), or
    (what could be read of it, why it cannot be served). A file's name is the id of a request that names none."""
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
        out.append(shim.read_request(text, name[: -len(".json")]))
    return out


def _file_id(rid):
    return re.sub(r"[^A-Za-z0-9._-]", "_", rid)


def respond(project, rid, state, said, facts=(), seq=None):
    """A request's answer, `.pcbc/window/response/<id>.json` (§5), rewritten at each transition. An owner's press has
    no answer file."""
    if not rid or rid.startswith("owner-"):
        return
    doc = shim.response_doc(rid, state, said, facts, seq)
    flows.write_atomic(os.path.join(project, shim.WINDOW_RESPONSES, f"{_file_id(rid)}.json"), json.dumps(doc, indent=1, sort_keys=True) + "\n", "a request's answer")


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


class Owned:
    """KiCad's client, owned by one thread (docs/window-redesign.md §4): once the IPC thread runs, a call from any
    other thread is the plugin's own fault and fails at once. `close` may come from any thread: it cuts a call in
    flight (§34.3.1)."""

    def __init__(self, client):
        self.client = client
        self.owner = None

    def call(self, command):
        if self.owner is not None and threading.get_ident() != self.owner:
            raise AssertionError(f"KiCad's client was called from the thread {threading.current_thread().name}, not the window's IPC thread")
        return self.client.call(command)

    def close(self):
        self.client.close()


class Ipc:
    """The window's IPC thread: `ipc(fn)` runs `fn(client)` there and returns what it returns (or raises what it
    raises); `submit(fn)` hands it over and returns at once. Before `start`, both run `fn` here."""

    def __init__(self, client):
        self.client = Owned(client)
        self.jobs = queue.Queue()
        self.thread = None

    def start(self):
        ready = threading.Event()

        def serve():
            self.client.owner = threading.get_ident()
            ready.set()
            while True:
                job = self.jobs.get()
                if job is None:
                    return
                fn, box = job
                try:
                    out = (True, fn(self.client))
                except BaseException as e:  # noqa: BLE001 - handed to the caller, which says it
                    out = (False, e)
                if box is not None:
                    box.put(out)

        self.thread = threading.Thread(target=serve, name="pcbc-ipc", daemon=True)
        self.thread.start()
        ready.wait()

    def __call__(self, fn):
        if self.thread is None or threading.get_ident() == self.client.owner:
            return fn(self.client)
        box = queue.Queue(1)
        self.jobs.put((fn, box))
        ok, out = box.get()
        if ok:
            return out
        raise out

    def submit(self, fn):
        if self.thread is None:
            fn(self.client)
            return
        self.jobs.put((fn, None))

    def stop(self):
        if self.thread is not None:
            self.jobs.put(None)


def _now():
    return time.strftime("%H:%M:%S")


def _took(seconds):
    return f"{seconds:.1f} s" if seconds >= 0.1 else f"{seconds * 1e3:.0f} ms"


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
        self.ipc = Ipc(client)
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
        self.build = None
        self.watch = {}
        self.record = None
        self.record_at = None
        self.record_key = None
        self.live_sha = None
        self.board_modified = None
        self.saved_sha = None
        self.flags = None
        self.held = {"board": None, "sheet": None, "banner": None}
        self.sheet_modified = False
        # The engine.
        self.lock = threading.RLock()
        self.read_lock = threading.Lock()
        self.work_ready = threading.Condition(self.lock)
        self.publish_to = None
        self.seq = 0
        self.doc = None
        self.ui = {"tab": "requirements", "selected": None, "filter": "all", "page": None}
        self.busy = None
        self.queued = []
        self.question = None
        self.pending_sync = None
        # Whether KiCad's router is still on the rules from before a push (`shim.router_stale`): until the owner says
        # Done, or the PCB editor closes.
        self.router_stale = False
        self.last = None
        self.activity = []
        self.changed_keys = set()
        self.cancel = None
        self.failing = {}
        self.owner_seq = 0
        self.reads = None
        self.read_pending = False
        self.look_pending = False
        self.started = False
        self.closed = False
        self.unfinished = {}
        self.reading = 0
        # Whether this pcbc names its phases as it runs (`verify --progress`), asked once, at the first Check.
        self.progress = None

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
        """The look's first step, on the IPC thread: whether the KiCad that opened the window still serves it. It does
        not (`Gone`, kept in `gone`, and final) once `watch_kicad` has seen that KiCad quit, once another KiCad answers
        on the socket (`AS_TOKEN_MISMATCH`: each instance has its own token, and the client holds the one its KiCad
        gave the action), or once KiCad's API has answered no call for GONE_S. A call with no reply before then is
        raised (`Unanswered`): the look asks KiCad nothing more and says it. Any other answer, a refusal included, is
        KiCad there."""
        if self.gone is None:
            try:
                self.ipc(actions.ping)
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
        """`pcbc spec show` on the current scope; the files to watch; whether the project has a physics file; the
        record the verdicts come from (the file spec show names), read again when it changed. With no pcbc located,
        nothing is read."""
        with self.read_lock:
            if self.pcbc is None:
                self.show = None
                return None
            if self.lang is None:
                self.lang = flows.run_pcbc([self.pcbc, "lang", "--json"], "lang", self.env)
            if self.build is None:
                self.build = self.ipc(lambda c: actions.kicad_binary_path(c, "kicad-cli"))
            self.missing = not os.path.exists(self.physics())
            if self.missing:
                self.show = None
                self.watch = shim.stamps([self.physics()], os.stat)
                self._read_record()
                return None
            doc = flows.run_pcbc(shim.show_command(self.pcbc, self.project, self.scope), "spec show", self.env)
            self.show = doc
            self.watch = shim.stamps(doc["reads"] if doc.get("ok") else [self.physics()], os.stat)
            self._read_record()
            self.saved_sha = self._saved_sha()
            return doc

    def _read_record(self):
        """The verify record spec show names for the verdicts, read whole (its checker and evidence for each verdict,
        its facts for Findings), once per change of the file."""
        v = (self.show or {}).get("verdicts") if (self.show or {}).get("ok") else None
        if not v or not v.get("file"):
            self.record, self.record_at, self.record_key = None, None, None
            return
        path = os.path.join(self.project, v["file"])
        try:
            st = os.stat(path)
            key = (path, st.st_mtime_ns, st.st_size)
            if key != self.record_key:
                with open(path, encoding="utf-8") as f:
                    self.record = json.load(f)
                self.record_key = key
            # The record's time as pcbc gives it (`verdicts.at`), else its file's.
            at = v.get("at") if isinstance(v.get("at"), (int, float)) else st.st_mtime
            self.record_at = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(at))
        except (OSError, ValueError):
            self.record, self.record_at, self.record_key = None, None, None

    def changed(self):
        """Whether any file the rows read changed since they were read."""
        return shim.stamps(list(self.watch), os.stat) != self.watch

    def statements(self):
        if not self.show or not self.show.get("ok"):
            return []
        return self.show.get("statements", [])

    def offers(self):
        """What the window offers to add for its scope (§34.3.2's table)."""
        return shim.add_offers(self.scope, self.statements(), ((self.show or {}).get("scope") or {}).get("pair"))

    # What pcbc does not see: KiCad's editors, asked on the IPC thread.

    def look(self):
        """What KiCad's editors hold, asked once (§34.3.1): the window's own board file and schematic among KiCad's
        open documents (a document of another directory is another project's, whatever its name), and the banner
        while it holds neither."""
        boards = self.ipc(lambda c: flows.documents(c, "pcb"))
        sheets = self.ipc(lambda c: flows.documents(c, "sch"))
        board = shim.own_doc(boards, self.project, "pcb")
        return {
            "board": board["board_filename"] if board else None,
            "sheet": shim.own_doc(sheets, self.project, "sch"),
            "banner": shim.kicad_banner(boards + sheets, self.project),
        }

    def _flags(self, held):
        sheet, board = held["sheet"], held["board"]
        return (
            None if sheet is None else self.ipc(lambda c: actions.modified(c, doc=flows.sheet_doc(sheet))),
            None if board is None else self.ipc(lambda c: actions.modified(c, board)),
        )

    def kicad_changed(self):
        """Whether KiCad's modified flag of the window's sheet or board changed since the last judgement (an edit
        after a save, an undo back to it), or KiCad's editors came to hold another project: a few cheap calls at every
        look, after which `judge_kicad` judges again."""
        held = self.look()
        return (self._flags(held), held["banner"]) != (self.flags, self.held["banner"])

    def judge_kicad(self):
        """What KiCad holds that pcbc does not read (§34.3.3): the schematic's modified flag (pcbc reads the saved
        sheet and project); and, when the board's flag changed, the live board's sha, against the board the record
        judged (`shim.freshness`: "board edited since"). Nothing of another project's is asked."""
        self.held = self.look()
        if self.held["board"] is None:
            self.router_stale = False
        flags = self._flags(self.held)
        board_moved = self.flags is None or flags[1] != self.flags[1]
        self.flags = flags
        self.sheet_modified = flags[0] == "DMS_MODIFIED"
        self.board_modified = None if flags[1] is None else flags[1] == "DMS_MODIFIED"
        if self.held["board"] is not None and board_moved:
            self.live_sha = flows.board_sha(self.ipc(lambda c: actions.board_text(c, self.held["board"])))
            self.saved_sha = self._saved_sha()
        return {"sheet": self.sheet_modified, "live_sha": self.live_sha}

    def _saved_sha(self):
        """The sha of the board file a saved record judged (`verdicts.board.file`), read now; None with no saved record
        or no such file. A saved record holds while KiCad has no unsaved board edits and this is the sha it judged."""
        verdicts = (self.show or {}).get("verdicts") or {}
        name = (verdicts.get("board") or {}).get("file")
        if verdicts.get("record") != "saved" or not name:
            return None
        try:
            with open(os.path.join(self.project, name), "rb") as f:
                return hashlib.sha256(f.read()).hexdigest()
        except OSError:
            return None

    def banners(self):
        """The attention list (§1 B), each (key, text, action)."""
        if self.pcbc is None:
            return [("pcbc.missing", self.why, "locate")]
        first = [("kicad.project", *self.held["banner"])] if self.held["banner"] else []
        build = shim.kicad_build(self.build)
        if build:
            first.append(("kicad.build", *build))
        if self.router_stale:
            first.append(("router.stale", shim.ROUTER_NOTE, "routed"))
        if self.missing:
            return first + [("physics.missing", "This project has no physics file", "init")]
        if self.show is not None and not self.show.get("ok"):
            said = "; ".join(shim.fact_line(f) for f in self.show.get("facts", []) if f.get("severity") == "error")
            return first + [("physics.unreadable", f"pcbc could not read the project: {said}", None)]
        return first + shim.banners(self.show or {}, self.editor, self.sheet_modified)

    # The document.

    def document(self, move=None):
        """The window's one document (`shim.state_doc`), written to `.pcbc/window/state.json` (atomically, `seq`
        rising) and handed to the window with `move` (a tab or row a request selects, or None)."""
        with self.lock:
            self.seq += 1
            busy = None
            if self.busy is not None:
                busy = {k: v for k, v in self.busy.items() if k != "t0"}
                busy["elapsed_ms"] = round((time.monotonic() - self.busy["t0"]) * 1e3)
                busy["queued"] = [q["action"] for q in self.queued]
                busy["queued_why"] = [q["why"] for q in self.queued]
            doc = shim.state_doc({
                "seq": self.seq,
                "pid": os.getpid(),
                "project": self.project,
                "editor": self.editor,
                "scope": self.scope,
                "ui": dict(self.ui),
                "show": self.show if (self.show or {}).get("ok") else None,
                "gaps": shim.gap_fields(self.lang) if self.lang else set(),
                "record": self.record,
                "record_at": self.record_at,
                "live_sha": self.live_sha,
                "saved_board": {"modified": self.board_modified, "sha": self.saved_sha},
                "attention": shim.waiting(self.question) + self.banners(),
                "offers": self.offers(),
                "busy": busy,
                "question": self.question,
                "last": self.last,
                "activity": self.activity,
            })
            doc["changed"] = sorted(self.changed_keys)
            doc["queued"] = [{"action": q["action"], "why": q["why"]} for q in self.queued]
            self.doc = doc
            try:
                flows.own_dir(self.project)
                flows.write_atomic(os.path.join(self.project, shim.WINDOW_STATE), json.dumps(doc, indent=1, sort_keys=True) + "\n", "the window's state")
            except (shim.Stop, OSError) as e:
                self.say_once("state", str(e))
        if self.publish_to is not None:
            self.publish_to(doc, move)
        return doc

    def note(self, by, action, result, took=None, line=None):
        """An Activity row (§1 C): one per press, request, write, refusal or stop; also the window's log line (`line`,
        else the row's words), which KiCad's status bar shows last when the window ends. The row."""
        with self.lock:
            row = {"at": _now(), "by": by, "action": action, "result": result, "took": took}
            self.activity.append(row)
            del self.activity[:-ACTIVITY_KEPT]
        print(line or (f"{action} ({by}): {result}" + (f" [{took}]" if took else "")), flush=True)
        return row

    def say_once(self, tick, text):
        """A failure of a timer's work (the look at KiCad, the state file): said when it begins or changes, not again
        while it holds."""
        if self.failing.get(tick) == text:
            return
        self.failing[tick] = text
        self.note("window", tick, text, line=text)

    def unfail(self, tick):
        if tick in self.failing:
            said = f"no longer: {self.failing.pop(tick)}"
            self.note("window", tick, said, line=said)

    def answer(self, rid, state, said, facts=()):
        """A request's answer. One that is not its last is kept in `unfinished` until its last, and once the window
        has closed (`stop`) it is `CLOSED`'s instead: no request waits on a window that is no more."""
        with self.lock:
            if state not in CLOSED:
                self.unfinished.pop(rid, None)
            elif self.closed:
                state, said = CLOSED[state]
            else:
                self.unfinished[rid] = state
            try:
                respond(self.project, rid, state, said, facts, self.seq)
            except shim.Stop as e:
                self.say_once("response", str(e))

    # The one question that waits for the owner: Sync's Apply or Discard, or a request's Remove or Keep.

    def _ask(self, question, by, action, said, took=None, plan=None):
        """`question` put to the owner: its Activity row (`by`, `action`, `said`, `took`), its requests answered
        `awaiting_owner` with `said`; `plan` is the Sync plan its Apply pushes. One question waits at a time, so one
        still unanswered gives way to it, its row before this one's. The question keeps who asked it and when, as its
        row says them (`asked_by`, `asked_at`), so the row of one that replaces it names it."""
        with self.lock:
            self._supersede(question["kind"])
            row = self.note(by, action, said, took)
            self.question, self.pending_sync = {**question, "asked_by": row["by"], "asked_at": row["at"]}, plan
        for r in question["requests"]:
            self.answer(r, "awaiting_owner", said)

    def _ask_sync(self, r, requests, by, action, said, took):
        self._ask({"kind": "sync", "intro": shim.SYNC_INTRO, "lines": r.lines, "warning": shim.apply_warning(r.stem), "requests": requests, "notes": r.notes}, by, action, said, took, r)

    def _supersede(self, kind):
        """The question that waits, if any, is over: a newer one of `kind` takes its place. Its requests are answered
        `superseded`, so none waits for an answer the owner can no longer give."""
        with self.lock:
            q = self.question
            self.question, self.pending_sync = None, None
        if q is None:
            return
        said = f"a newer {ASKED[kind]} took its place before the owner answered"
        self.note("window", ASKED[q["kind"]], f"asked by {q['asked_by']} at {q['asked_at']}: {said}")
        for r in q["requests"]:
            self.answer(r, "superseded", said)

    def _bring_in(self, key, by):
        """The scope widened to the whole file when it does not show the statement `key` a request's Remove asks about,
        so the owner sees what he is asked. On the read thread, as the rows are read there."""
        if shim.find(self.doc or self.document(), key)[0] is None:
            self.scope = shim.empty_scope()
            self.refresh()
            self.note(by, "Physics window", f"{shim.scope_line(self.scope)}, to show {key}")

    def _show_statement(self, key):
        self.ui.update(tab="requirements", selected=key)
        self.document(move={"tab": "requirements", "selected": key})

    # The threads.

    def start(self, publish):
        """The engine running: the IPC, work and read threads, the watch on KiCad, and every document handed to
        `publish(doc, move)` (the window's, through `wx.CallAfter`)."""
        self.publish_to = publish
        self.ipc.start()
        self.reads = queue.Queue()
        threading.Thread(target=self._work_loop, name="pcbc-work", daemon=True).start()
        threading.Thread(target=self._read_loop, name="pcbc-read", daemon=True).start()
        self.started = True
        self.watch_kicad()

    def stop(self):
        """The window has closed: each request not yet answered for good is answered now (`CLOSED`), and the IPC thread
        ends."""
        with self.lock:
            self.closed = True
            for rid, state in list(self.unfinished.items()):
                self.answer(rid, state, "")
        self.ipc.stop()

    def _work_loop(self):
        while True:
            with self.work_ready:
                while not self.queued:
                    self.work_ready.wait()
                item = self._take()
            self._run(item)

    def _read_loop(self):
        while True:
            job = self.reads.get()
            try:
                self._guard(job)
            finally:
                with self.lock:
                    self.reading -= 1

    def _guard(self, job):
        """A thread's job: a stop is said, the plugin's own failure is said with its traceback in the log."""
        try:
            job()
        except STOPS as e:
            self.note("window", "stop", str(e))
            self.document()
        except Exception as e:  # noqa: BLE001 - the plugin's own failure, reported, never swallowed
            traceback.print_exc()
            self.note("window", "stop", f"the plugin failed: {type(e).__name__}: {e}")
            self.document()

    def _reading(self, job):
        """A job of the read thread (a read of the rows, or a write); run here before `start`."""
        if self.reads is None:
            job()
        else:
            with self.lock:
                self.reading += 1
            self.reads.put(job)

    def idle(self):
        """Whether the engine has nothing to do: no item running or queued on the work thread, no read or write on the
        read thread."""
        with self.lock:
            return self.busy is None and not self.queued and self.reading == 0

    def tick(self):
        """The window's poll, on its own thread (§4): its KiCad gone ends it (`Gone`); requests handed over are
        dispatched (one that cannot be read is answered refused, with why); a file the rows read changed queues a read;
        the look at KiCad goes to the IPC thread, one at a time. Nothing here calls KiCad or runs pcbc."""
        if self.gone is not None:
            raise Gone(self.gone)
        for request, why in take_requests(self.project):
            if why:
                self.note(request.get("id") or "request", "refused", why)
                self.answer(request.get("id"), "refused", why)
            else:
                self.dispatch(request)
        if self.pcbc and not self.read_pending and self.changed():
            self.read_pending = True
            self._reading(self._read_job)
        if not self.look_pending:
            self.look_pending = True
            self.ipc.submit(lambda _c: self._look_job())

    def _read_job(self):
        self.read_pending = False
        self.refresh()
        self.document()

    def _look_job(self):
        """The look at KiCad, on the IPC thread: its KiCad there (else gone, or said once while it does not answer);
        then, when a modified flag or the projects KiCad holds changed, what KiCad holds judged again."""
        try:
            self.reach()
            self.unfail("poll")
            if self.pcbc and self.kicad_changed():
                self.judge_kicad()
                self.document()
        except Gone:
            pass
        except STOPS as e:
            # A call cut short because the KiCad that opened the window has quit is not said: the window ends instead.
            if self.gone is None:
                self.say_once("poll", shim.refusal(e.command, e.status, e.message) if isinstance(e, Refused) else str(e))
        except Exception as e:  # noqa: BLE001 - the plugin's own failure, reported, never swallowed
            traceback.print_exc()
            self.say_once("poll", f"the plugin failed: {type(e).__name__}: {e}")
        finally:
            self.look_pending = False

    # The one dispatcher (§5): every button and every request file.

    def owner_id(self):
        with self.lock:
            self.owner_seq += 1
            return f"owner-{self.owner_seq}"

    def dispatch(self, request):
        """One request, from a button (no id, or an `owner-N` one) or a request file (its id). Check and Sync queue on
        the work thread, merged with one of their kind already queued; a write goes to the read thread and queues a
        Check after it; Cancel, select and Jump act at once; Remove and Sync's Apply asked by a request wait for the
        owner (`question`, answered `awaiting_owner`)."""
        action = request["action"]
        rid = request.get("id")
        by = "owner" if not rid or rid.startswith("owner-") else rid
        try:
            if self.pcbc is None and action not in ("window", "select", "cancel"):
                raise shim.Stop(f"{self.why}: Locate pcbc")
            handler = getattr(self, f"_on_{action}")
        except shim.Stop as e:
            self.note(by, action, str(e))
            self.answer(rid, "refused", str(e))
            self.document()
            return
        except AttributeError:
            self.note(by, action, f"the window takes no action {action!r}")
            self.answer(rid, "refused", f"the window takes no action {action!r}")
            return
        if rid and rid.startswith("kicad-") and action != "window":
            # A press in KiCad brings the window to the front (§34.3.1), to show what it started.
            self.document(move={"raise": True})
        handler(request, rid, by)

    def _on_window(self, request, rid, by):
        self.editor = request.get("editor") or self.editor
        self.scope = request.get("scope") or shim.empty_scope()
        self.note(by, "Physics window", shim.scope_line(self.scope) + ("; " + "; ".join(self.scope["notes"]) if self.scope.get("notes") else ""))

        def job():
            self.refresh()
            first = next((shim.statement_key(r) for r in self.statements()), None)
            self.ui.update(tab="requirements", selected=first)
            self.document(move={"tab": "requirements", "selected": first, "raise": bool(rid and rid.startswith("kicad-"))})
            self.answer(rid, "done", shim.scope_line(self.scope))

        self._reading(lambda: self._guard(job))

    def _on_select(self, request, rid, by):
        key, tab = request.get("key"), request.get("tab")
        doc = self.doc or self.document()
        kind = shim.find(doc, key)[0] if key else None
        if key and kind is None:
            self.note(by, "select", f"no row has the key {key}")
            self.answer(rid, "refused", f"no row has the key {key}")
            return
        tab = tab or ("findings" if kind == "finding" else "requirements")
        self.ui.update(tab=tab, selected=key)
        self.note(by, "select", f"{tab}: {key or 'nothing'}")
        self.document(move={"tab": tab, "selected": key})
        self.answer(rid, "done", f"selected {key or 'nothing'} on {tab}")

    def _on_check(self, request, rid, by):
        self._enqueue("check", rid, by, "pressed" if by == "owner" else f"request {rid}", now=True)

    def _on_sync(self, request, rid, by):
        self._enqueue("sync", rid, by, "pressed" if by == "owner" else f"request {rid}", now=True)

    def _enqueue(self, action, rid, by, why, now=False):
        """`action` queued on the work thread, merged into one of its kind already queued (its requests answered with
        it). Before `start`, a press (`now`) runs here and then; a Check a write queued waits in the queue
        (`run_queued`)."""
        with self.work_ready:
            same = next((q for q in self.queued if q["action"] == action), None)
            if same is None:
                same = {"action": action, "requests": [], "by": by, "why": why}
                self.queued.append(same)
            if rid:
                same["requests"].append(rid)
            self.answer(rid, "queued", f"{action} queued" + (" after the running " + self.busy["action"] if self.busy else ""))
            self.work_ready.notify()
        if not self.started and now:
            self.run_queued()
        else:
            self.document()

    def run_queued(self):
        """Every queued item run here, in order: before `start`, what the work thread does."""
        while True:
            with self.work_ready:
                if not self.queued:
                    return
                item = self._take()
            self._run(item)

    def _on_cancel(self, request, rid, by):
        with self.work_ready:
            running = self.busy
            cancel = self.cancel
            dropped = self.queued[:]
            self.queued.clear()
        if running is None and not dropped:
            self.note(by, "Cancel", "nothing is running")
            self.answer(rid, "refused", "nothing is running")
            return
        for q in dropped:
            for r in q["requests"]:
                self.answer(r, "cancelled", f"the queued {q['action']} was cancelled ({by})")
        if running is not None and cancel is not None:
            cancel.set()
        said = (f"cancelling {running['action']} at step {running['step']} of {running['of']}" if running else "nothing running") + (f"; dropped the queued {', '.join(q['action'] for q in dropped)}" if dropped else "")
        self.note(by, "Cancel", said)
        self.answer(rid, "done", said)
        self.document()

    def _on_jump(self, request, rid, by):
        key = request.get("key")
        kind, entry, statement = shim.find(self.doc or self.document(), key)

        def job(client):
            try:
                if kind == "finding":
                    n = flows.jump_finding(client, self.project, entry["jump"])
                elif statement is not None:
                    names = statement["names"]
                    if self.editor == "pcb":
                        n = flows.jump(client, "pcb", names, flows.window_board(client, self.project)[2], None)
                    else:
                        n = flows.jump(client, "sch", names, None, flows.window_sheet(client, self.project))
                else:
                    raise shim.Stop(f"no row has the key {key}")
            except Refused as e:
                said = shim.refusal(e.command, e.status, e.message)
                self.note(by, "Jump", f"{key}: {said}")
                self.answer(rid, "refused", said)
            except shim.Stop as e:
                self.note(by, "Jump", f"{key}: {e}")
                self.answer(rid, "refused", str(e))
            else:
                self.note(by, "Jump", f"focused {n} item(s) of {key}")
                self.answer(rid, "done", f"focused {n} item(s) of {key}")
            self.document()

        self.ipc.submit(job)

    def pick(self, order, done):
        """Pick pads in order's next step, on the IPC thread: the pads selected on the window's board now, appended to
        `order` (§34.3.2); `done(order, pad_nets, refusal)` gets them."""

        def job(client):
            try:
                board = flows.window_board(client, self.project)[2]
                scope = flows.selection_scope(client, "pcb", actions.document("pcb", board_filename=board))
                done(shim.pick(order, scope["pads"]), scope["pad_nets"], None)
            except Refused as e:
                done(order, {}, shim.refusal(e.command, e.status, e.message))
            except shim.Stop as e:
                done(order, {}, str(e))

        self.ipc.submit(job)

    # Writing: one pcbc verb against the closure shown, then the rules write (§34.3.4), then a Check (decision 3).

    def expect(self):
        """The closure of the rows shown now: what an edit writes against when the owner opens it, so a file changed
        meanwhile is `edit.conflict`, never written over (§34.3.4)."""
        if self.pcbc is None:
            raise shim.Stop(f"{self.why}: Locate pcbc")
        if not self.show or not self.show.get("ok"):
            raise shim.Stop("the physics file's rows are not read: nothing to write against")
        return self.show["closure"]["sha"]

    def _find_in_file(self, key):
        """What a request's key names (§34.3.5: a request acts on the physics file, not on the owner's view): found in
        the document shown, else, while the window shows a scope, in the whole file's rows (one `spec show` without a
        scope, on the read thread). (kind, entry, statement), as `shim.find`."""
        found = shim.find(self.doc or self.document(), key)
        if found[0] is not None or shim.whole_file(self.scope) or self.pcbc is None:
            return found
        whole = flows.run_pcbc(shim.show_command(self.pcbc, self.project, shim.empty_scope()), "spec show", self.env)
        if not whole.get("ok"):
            return found
        gaps = shim.gap_fields(self.lang) if self.lang else set()
        return shim.find(shim.state_doc({"show": whole, "gaps": gaps, "record": self.record, "record_at": self.record_at, "live_sha": self.live_sha}), key)

    def _input(self, key):
        kind, entry, statement = self._find_in_file(key)
        if kind != "input":
            raise shim.Stop(f"no field has the key {key}")
        if not entry["editable"]:
            raise shim.Stop(f"{key} is read-only: {entry['read_only']}")
        return entry, statement

    def _on_set(self, request, rid, by):
        def verb():
            entry, statement = self._input(request["key"])
            field = {"name": entry["name"], "schema": entry["schema"]}
            value = request["value"]
            said = {"GAP": "GAP", "-": "removed"}.get(value.strip(), value.strip())
            label = f"Set {request['key']} = {said}" + (f" {entry['unit']}" if entry["unit"] and shim._number_text(value.strip()) else "")
            return label, shim.set_command(self.pcbc, self.project, statement["key"], field, value, request.get("cite"), request["expect"]), "spec set", request["key"]

        self._write(verb, rid, by)

    def _on_add(self, request, rid, by):
        def verb():
            label = f"Add {request['statement']}({', '.join(p for p in request['positionals'] if p.strip())})"
            return label, shim.add_command(self.pcbc, self.project, request["statement"], request["positionals"], request["fields"], request["source"], request["expect"]), "spec add", None

        self._write(verb, rid, by)

    def _on_remove(self, request, rid, by):
        """Remove: the owner's writes at once; a request's waits for the owner's Remove or Keep (decision 2). Its key is
        found in the whole file (`_find_in_file`); one outside the scope shown widens the window to the whole file, so
        the owner sees the statement he is asked about. On the read thread, as the whole file's rows are read there."""
        key = request["key"]

        def job():
            kind, entry, _ = self._find_in_file(key)
            if kind != "statement":
                self.note(by, "Remove", f"no statement has the key {key}")
                self.answer(rid, "refused", f"no statement has the key {key}")
                return
            if by != "owner":
                self._bring_in(key, by)
                self._ask({"kind": "remove", "key": key, "subject": entry["subject"], "at": entry["at"], "expect": request["expect"],
                           "requests": [rid], "text": shim.remove_text(entry)}, by, "Remove", f"{key}: waiting for the owner's Remove or Keep")
                self._show_statement(key)
                return

            def verb():
                return f"Remove {entry['subject']}, stated at {entry['at']}", shim.remove_command(self.pcbc, self.project, key, request["expect"]), "spec remove", None

            self._write(verb, rid, by)

        self._reading(lambda: self._guard(job))

    def _on_init(self, request, rid, by):
        self._write(lambda: ("Create physics file", shim.init_command(self.pcbc, self.project), "spec init", None), rid, by)

    def _on_accept(self, request, rid, by):
        self._write(lambda: ("Accept the circuit", shim.record_command(self.pcbc, self.project), "spec record", None), rid, by)

    def _on_review(self, request, rid, by):
        """The attention line's Review of a request's Remove: the statement it asks about is brought back. The owner's
        alone, as the answer is."""
        q = self.question
        if q is None or q["kind"] != "remove":
            return

        def job():
            self._bring_in(q["key"], by)
            self._show_statement(q["key"])

        self._reading(lambda: self._guard(job))

    def _on_routed(self, request, rid, by):
        """The router line's Done: the owner pressed OK in Board Setup, which KiCad's API does not say. The owner's
        alone (`routed` is not among `shim.ACCEPTS`)."""
        self.router_stale = False
        self.document()

    def _on_answer(self, request, rid, by):
        """The owner's answer to a question (Apply or Discard Sync's list, Remove or Keep a request's removal); only
        the owner answers, so a request file cannot carry one (`answer` is not among `shim.ACCEPTS`). Apply takes its
        list's own plan with it, so a newer Sync that lands before it runs cannot change what it pushes."""
        with self.lock:
            q, plan = self.question, self.pending_sync
            asked = q is not None and q["kind"] == request.get("kind")
            if asked:
                self.question, self.pending_sync = None, None
        if not asked:
            self.note(by, "answer", "no question is asked")
            return
        yes = bool(request.get("yes"))
        if q["kind"] == "sync":
            if yes:
                for r in q["requests"]:
                    self.answer(r, "queued", "apply queued")
                with self.work_ready:
                    self.queued.insert(0, {"action": "apply", "plan": plan, "requests": q["requests"], "by": by, "why": "Apply pressed"})
                    self.work_ready.notify()
                if not self.started:
                    self._run(self._take())
                else:
                    self.document()
            else:
                self.note(by, "Sync rules", "Discard: the live changes were not applied")
                for r in q["requests"]:
                    self.answer(r, "declined", "the owner discarded the live changes")
                self.document()
        elif q["kind"] == "remove":
            if yes:
                key = q["key"]

                def verb():
                    return f"Remove {q['subject']}, stated at {q['at']}", shim.remove_command(self.pcbc, self.project, key, q["expect"]), "spec remove", None

                self._write(verb, q["requests"][0], by)
            else:
                self.note(by, "Remove", f"Keep: {q['key']} stays")
                for r in q["requests"]:
                    self.answer(r, "declined", f"the owner kept {q['key']}")
                self.document()

    def _write(self, verb, rid, by):
        """A write on the read thread: the verb (made there, against the document then shown), its document; on
        success the rules write, the rows read again and a Check queued. Its Activity row says each, and `last` holds
        its result for the form that asked (a refusal shows under it, its text kept)."""

        def job():
            t0 = time.perf_counter()
            self.answer(rid, "running", "writing")
            try:
                label, argv, command, key = verb()
                doc = flows.run_pcbc(argv, command, self.env)
            except STOPS as e:
                self.note(by, "write", f"refused: {e}")
                self.last = {"action": "write", "request": rid, "ok": False, "said": str(e), "facts": [], "key": None, "ended": _now()}
                self.answer(rid, "refused", str(e))
                self.document()
                return
            if not doc.get("ok"):
                facts = shim.facts_said(doc)
                said = facts[0] if facts else "pcbc refused the write"
                self.note(by, label, f"refused: {'; '.join(facts) or said}", _took(time.perf_counter() - t0))
                self.last = {"action": "write", "request": rid, "ok": False, "said": said, "facts": facts, "key": key, "ended": _now()}
                self.answer(rid, "refused", said, facts)
                self.refresh()
                self.document()
                return
            parts = [f"written {doc.get('at') or doc.get('physics') or ''}".strip()]
            try:
                rules = flows.rules_write(self.ipc, self.pcbc, self.project, self.stem, self.env)
                self.router_stale = self.router_stale or rules.router_stale
                parts.append(rules.summary)
                if rules.pushed:
                    parts.append(f"{', '.join(rules.pushed)} pushed")
                parts.extend(rules.notes)
            except STOPS as e:
                parts.append(f"rules write stopped: {e}")
            self.refresh()
            parts.append("Check queued")
            said = "; ".join(p for p in parts if p)
            self.note(by, label, said, _took(time.perf_counter() - t0))
            self.last = {"action": "write", "request": rid, "ok": True, "said": said, "facts": shim.facts_said(doc), "key": key, "ended": _now()}
            self.answer(rid, "done", said, shim.facts_said(doc))
            self._enqueue("check", None, by, f"after the write: {label}")

        self.answer(rid, "queued", "write queued")
        self._reading(lambda: self._guard(job))

    # The work thread's items: Check, Sync rules and its Apply.

    def _steps(self, item, action, n):
        """The step callback of a run: the busy step, and the same step's time in the run before ("last run"): the
        board read's from this window's last Check; each of pcbc's phases from the record the verdicts come from (its
        `timing_ms`, by the phase's name; `total` when pcbc named no phase)."""
        last = self.last or {}
        last_timing = (last.get("timing_ms") or {}) if last.get("action") == action else {}
        record_timing = (self.record or {}).get("timing_ms") or {}

        def on_step(i, total, name, key=None):
            before = None
            if action == "check" and key == "board":
                before = last_timing.get("board")
            elif action == "check" and key:
                before = record_timing.get(key)
            with self.lock:
                self.busy.update(step=i, of=total, name=name, last_ms=before)
            self.document()

        return on_step

    def _take(self):
        """The first queued item, running (`busy`) from the moment it leaves the queue: between the two the engine would
        look idle, and a Cancel would find nothing to cancel."""
        with self.lock:
            item = self.queued.pop(0)
            action = item["action"]
            n = {"check": len(flows.CHECK_STEPS), "sync": len(flows.SYNC_STEPS), "apply": len(flows.SYNC_STEPS)}[action]
            self.cancel = flows.Cancel()
            self.busy = {"request": item["requests"][0] if item["requests"] else None, "action": action, "step": 0, "of": n, "name": "", "last_ms": None,
                         "cancellable": action != "apply", "t0": time.monotonic(), "by": item["by"], "why": item["why"]}
            return item

    def _run(self, item):
        """An item `_take` took, run to its end."""
        action = item["action"]
        for r in item["requests"]:
            self.answer(r, "running", f"{action} running")
        t0 = time.perf_counter()
        on_step = self._steps(item, action, self.busy["of"])
        label = {"check": "Check", "sync": "Sync rules", "apply": "Sync rules · Apply"}[action]
        try:
            getattr(self, f"_run_{action}")(item, on_step, t0)
        except flows.Cancelled:
            step = self.busy or {}
            said = f"cancelled at step {step.get('step')} of {step.get('of')}"
            self.note(item["by"], label, said, _took(time.perf_counter() - t0))
            self.last = {"action": action, "request": self.busy.get("request"), "ok": False, "said": said, "ended": _now(), "timing_ms": {}, "changes": []}
            for r in item["requests"]:
                self.answer(r, "cancelled", said)
        except STOPS as e:
            self.note(item["by"], label, f"stopped: {e}", _took(time.perf_counter() - t0))
            self.last = {"action": action, "request": self.busy.get("request"), "ok": False, "said": str(e), "ended": _now(), "timing_ms": {}, "changes": []}
            for r in item["requests"]:
                self.answer(r, "refused", str(e))
        except Exception as e:  # noqa: BLE001 - the plugin's own failure, reported, never swallowed
            traceback.print_exc()
            said = f"the plugin failed: {type(e).__name__}: {e}"
            self.note(item["by"], label, said)
            for r in item["requests"]:
                self.answer(r, "refused", said)
        finally:
            with self.lock:
                self.busy = None
                self.cancel = None
            self.document()

    def _run_check(self, item, on_step, t0):
        before = self.doc or self.document()
        r = flows.check(self.ipc, self.pcbc, self.project, self.env, on_step, self.cancel, progress=self.progress)
        self.progress = r.progress
        self.live_sha = r.live_sha
        on_step(r.steps, r.steps, flows.ROWS_STEP)
        self.refresh()
        r.timed("rows", t0)
        after = self.document()
        # Since the previous Check (§4 After a run): with no record before, nothing changed, everything is new.
        changes = shim.changes(before, after) if before.get("record") else []
        self.changed_keys = {c["key"] for c in changes}
        timing = {"board": r.timing_ms.get("board"), **{k: v for k, v in ((r.doc or {}).get("timing_ms") or {}).items()}, "total": round((time.perf_counter() - t0) * 1e3, 1)}
        took = time.perf_counter() - t0
        c = after["counts"]
        said = shim.counts_line(c)
        self.last = {"action": "check", "request": self.busy.get("request"), "ended": _now(), "ok": bool((r.doc or {}).get("ok")), "timing_ms": timing,
                     "changes": changes, "said": said, "took_ms": round(took * 1e3)}
        self.note(item["by"], "Check", said + ("; " + "; ".join(x["text"] for x in changes) if changes else ""), _took(took))
        for rq in item["requests"]:
            self.answer(rq, "done", said)

    def _run_sync(self, item, on_step, t0):
        r = flows.sync_plan(self.ipc, self.pcbc, self.project, self.env, on_step, self.cancel)
        on_step(len(flows.SYNC_STEPS), len(flows.SYNC_STEPS), flows.SYNC_STEPS[-1])
        self.refresh()
        took = _took(time.perf_counter() - t0)
        if r.lines:
            said = f"{r.summary}; {len(r.plan['lines'])} live change(s) wait for your Apply"
            self._ask_sync(r, item["requests"], item["by"], "Sync rules", said, took)
            return
        with self.lock:
            if self.question is not None and self.question["kind"] == "sync":
                self._supersede("sync")
        said = "; ".join([r.summary] + r.notes + (["nothing to push"] if shim.open_in_kicad(r.doc) else []))
        self.note(item["by"], "Sync rules", said, took)
        self.last = {"action": "sync", "request": self.busy.get("request"), "ok": bool(r.doc.get("ok")), "said": said, "ended": _now(), "timing_ms": r.timing_ms, "changes": []}
        for rq in item["requests"]:
            self.answer(rq, "done", said)

    def _run_apply(self, item, on_step, t0):
        on_step(5, len(flows.SYNC_STEPS), flows.SYNC_STEPS[4])
        fresh, pushed = flows.sync_apply(self.ipc, self.project, item["plan"])
        self.router_stale = self.router_stale or fresh.router_stale
        self.refresh()
        took = _took(time.perf_counter() - t0)
        if not pushed and fresh.lines:
            self._ask_sync(fresh, item["requests"], item["by"], "Sync rules · Apply", "; ".join(fresh.notes), took)
            return
        said = "; ".join([f"pushed {', '.join(fresh.pushed) or 'nothing'}"] + fresh.notes)
        self.note(item["by"], "Sync rules · Apply", said, took)
        self.last = {"action": "sync", "request": self.busy.get("request"), "ok": True, "said": said, "ended": _now(), "timing_ms": fresh.timing_ms, "changes": []}
        for rq in item["requests"]:
            self.answer(rq, "done", said)

    def locate(self, chosen):
        """Locate pcbc's choice, on the read thread: saved where `find_pcbc` reads it first (the plugin's settings,
        asked of KiCad), then the rows read with it."""

        def job():
            self.ipc(lambda c: save_pcbc(c, chosen))
            self.pcbc, self.why = chosen, None
            self.note("owner", "Locate pcbc", chosen)
            self.refresh()
            self.document()

        self._reading(lambda: self._guard(job))

    # The window's own state, for state.json (§5 `ui`).

    def set_ui(self, **ui):
        with self.lock:
            self.ui.update(ui)

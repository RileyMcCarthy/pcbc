# SPDX-License-Identifier: GPL-3.0-or-later
"""The plugin's steps (docs/rust-architecture.md §34.3, §34.5, §34.6, docs/window-redesign.md §4), with no window:
what a pressed action hands the window (its project, and the scope of its editor's selection), the one Check, Sync
rules as its plan and its apply, the rules write after a physics write, and a row's jump. Each asks KiCad through
`actions`, runs the pcbc binary, decides through `shim` and returns plain values or a `Result`. Every KiCad call goes
through `ipc`, a callable that runs a function of the client where the client's one owner runs it (the window's IPC
thread; `inline(client)` runs it here). The only files they write are under the project's `.pcbc/` (the live board)
and what pcbc itself writes; none of the owner's project files, no commit, no marker and no KiCad DRC task."""
import hashlib
import os
import signal
import subprocess
import tempfile
import threading
import time

import actions
import shim
from kiapi.client import Refused


def inline(client):
    """An `ipc` that runs each call here, on `client`: for the tests and for a press with no window."""
    return lambda fn: fn(client)


class Result:
    """What an action found: notes (what was not done, and why), pcbc's document, Sync's plan and its list, what was
    pushed and whether it left KiCad's router on its old rules, the live board's sha a Check judged, and the time each
    step took."""

    def __init__(self, action, project, board, stem=None):
        self.action = action
        self.project = project
        self.board = board
        self.stem = stem
        self.summary = ""
        self.notes = []
        self.doc = None
        self.plan = None
        self.live = None
        self.lines = []
        self.pushed = []
        self.router_stale = False
        self.live_sha = None
        self.steps = None
        self.progress = None
        self.timing_ms = {}

    def timed(self, step, t0):
        self.timing_ms[step] = round((time.perf_counter() - t0) * 1e3, 1)


class Cancelled(Exception):
    """An action the owner (or a request) cancelled; the message names it."""


class Cancel:
    """Cancel for a running action (docs/window-redesign.md §4): set at once from any thread. Each pcbc it runs is in
    a process group of its own, which Cancel terminates whole, KiCad's CLI children included; pcbc writes its record
    through a staging directory renamed into place under its lock, so the record before survives."""

    def __init__(self):
        self._set = threading.Event()
        self._lock = threading.Lock()
        self._procs = set()

    def set(self):
        with self._lock:
            self._set.set()
            procs = list(self._procs)
        for p in procs:
            _terminate(p)

    def is_set(self):
        return self._set.is_set()

    def attach(self, p):
        with self._lock:
            self._procs.add(p)
            now = self._set.is_set()
        if now:
            _terminate(p)

    def detach(self, p):
        with self._lock:
            self._procs.discard(p)

    def check(self, what):
        if self.is_set():
            raise Cancelled(what)


def _terminate(p):
    try:
        os.killpg(p.pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass


def own_dir(project):
    """The project's `.pcbc/`, made with `.gitignore` holding `*` when absent, as pcbc makes it (§34.2)."""
    own = os.path.join(project, ".pcbc")
    os.makedirs(own, exist_ok=True)
    ignore = os.path.join(own, ".gitignore")
    if not os.path.exists(ignore):
        with open(ignore, "w", encoding="utf-8") as f:
            f.write("*\n")
    return own


def write_atomic(path, text, what="the live board"):
    """`text` at `path`, through a file beside it renamed over it; a write the system refuses stops the action."""
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".new-")
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        os.replace(tmp, path)
    except OSError as e:
        raise shim.Stop(f"{what} was not written to {path}: {e}") from None


def run_pcbc(argv, command, env=None, cancel=None, on_line=None):
    """pcbc's JSON document (`shim.pcbc_result`); a binary the system cannot run stops the action. pcbc runs in a
    process group of its own, so `cancel` (a `Cancel`) can end it with its children, and raises `Cancelled` once it
    has; each line pcbc writes to stderr goes to `on_line` as it comes."""
    try:
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8", errors="replace",
                             env=shim.pcbc_env(env if env is not None else os.environ), start_new_session=True)
    except OSError as e:
        raise shim.Stop(f"pcbc at {argv[0]} could not be run: {e}") from None
    if cancel is not None:
        cancel.attach(p)
    err = []

    def drain():
        for line in p.stderr:
            err.append(line)
            if on_line is not None:
                on_line(line.rstrip("\n"))

    reader = threading.Thread(target=drain, name="pcbc-stderr", daemon=True)
    reader.start()
    try:
        out = p.stdout.read()
        p.wait()
        reader.join()
    finally:
        p.stdout.close()
        p.stderr.close()
        if cancel is not None:
            cancel.detach(p)
    if cancel is not None:
        cancel.check(f"pcbc {command}")
    return shim.pcbc_result(p.returncode, out, "".join(err), command)


def documents(client, kind="pcb"):
    """The open boards (or schematics). With no editor of that kind open, KiCad has no handler for the request
    (`AS_UNHANDLED`, as §34.15 measured before any `OpenDocument`): none is open."""
    try:
        return actions.open_documents(client, kind)
    except Refused as e:
        if e.status == "AS_UNHANDLED":
            return []
        raise


def project(client):
    """(directory, stem, board file) of the board KiCad has open: the project of an action pressed in KiCad."""
    return shim.project_of(documents(client))


def window_board(client, project):
    """(directory, stem, board file) of the physics window's own board, for an action run in the window of `project`:
    a stop naming both projects when KiCad's open board is another's, before anything is done (§34.3.1)."""
    return shim.window_board(documents(client), project)


def window_sheet(client, project):
    """The physics window's own schematic as `GetOpenDocuments` gives it, or a stop naming both projects (§34.3.1)."""
    return shim.window_doc(documents(client, "sch"), project, "sch")


def editor_project(client, editor):
    """(directory, stem) of the project open in the editor an action was pressed in, and that editor's document: the
    board, or the schematic at its open sheet."""
    if editor == "pcb":
        path, stem, board = project(client)
        return path, stem, actions.document("pcb", board_filename=board)
    d = sheet_open(client)
    if d is None:
        raise shim.Stop("KiCad has no schematic open")
    path = ((d.get("project") or {}).get("path") or "").rstrip("/")
    if not path:
        raise shim.Stop("KiCad names no project directory for the open schematic")
    name = (d.get("project") or {}).get("name") or os.path.basename(path)
    return path, name, sheet_doc(d)


def sheet_open(client):
    """The open schematic as `GetOpenDocuments` gives it, or None."""
    docs = documents(client, "sch")
    return docs[0] if docs else None


def sheet_doc(d, sheet_path=None):
    """The DocumentSpecifier of the open schematic `d`, at its open sheet (or at `sheet_path`)."""
    if sheet_path is None:
        sheet_path = [x["value"] for x in (d.get("sheet_path") or {}).get("path", [])] or None
    return actions.document("sch", sheet_path=sheet_path, project=d.get("project"))


def selection_scope(client, editor, doc):
    """The scope of what is selected in `editor` (§34.3.2): a board's items with each pad's footprint named
    (`GetItemsById` on the pads' parents), or a schematic's items looked up in KiCad's own netlist."""
    picked = actions.selection(client, doc)
    if editor == "pcb":
        parents = {(x["item"].get("parent") or {}).get("value") for x in picked if x["type"] == "Pad"}
        parents.discard(None)
        refs = {}
        if parents:
            for f in actions.items_by_id(client, doc, sorted(parents)):
                refs[f["item"]["id"]["value"]] = shim.reference(f["item"].get("reference_field"))
        return shim.board_scope(picked, refs)
    netlist = actions.schematic_netlist(client, doc)
    sheet = {"path": [{"value": v.value} for v in doc.sheet_path.path]} if doc.HasField("sheet_path") else None
    return shim.schematic_scope(picked, netlist, sheet)


def request(client, action, editor):
    """What a pressed action hands the window: its project, and the request in the one format (`pcbc.window.request/1`:
    its id, the action, and for the Physics window the editor and the scope of the editor's selection). A selection
    KiCad refuses (busy, or no GUI) leaves the scope empty and says why. Check and Sync rules act in the window's
    editor; the press names its editor all the same, which the window's first request takes."""
    path, stem, doc = editor_project(client, editor)
    scope = shim.empty_scope()
    if action == "window":
        try:
            scope = selection_scope(client, editor, doc)
        except Refused as e:
            scope["notes"].append(shim.refusal(e.command, e.status, e.message))
    return path, stem, {"id": f"kicad-{time.time_ns()}-{os.getpid()}", "action": action, "editor": editor, "scope": scope}


def jump(client, editor, names, board, sheet):
    """A physics row's jump (§34.6): in the board, `FocusOnItems` on the pads, parts or copper the row names and
    `HighlightNets` on its nets; in the schematic, `FocusOnItems` on its pins, symbols or net items on the sheet holding
    most of them. Returns what was focused; a refusal is the caller's to show."""
    if editor == "pcb":
        if board is None:
            raise shim.Stop("the PCB editor has no board of this project open")
        doc = actions.document("pcb", board_filename=board)
        pads, footprints = [], []
        refs = {}
        for f in actions.items(client, doc, ["KOT_PCB_FOOTPRINT"]):
            ref = shim.reference(f["item"].get("reference_field"))
            refs[f["item"]["id"]["value"]] = ref
            footprints.append({"ref": ref, "uuid": f["item"]["id"]["value"]})
        if names.get("pads"):
            for p in actions.items(client, doc, ["KOT_PCB_PAD"]):
                pads.append({"ref": refs.get((p["item"].get("parent") or {}).get("value")), "number": p["item"].get("number"), "uuid": p["item"]["id"]["value"]})
        copper = []
        if names.get("nets") and not names.get("pads") and not names.get("parts"):
            copper = [x["item"]["id"]["value"] for x in actions.items_by_net(client, board, names["nets"])]
        uuids = shim.board_focus(names, pads, footprints, copper)
        if not uuids:
            raise shim.Stop("nothing on the board answers to this row")
        actions.focus(client, doc, uuids)
        if names.get("nets"):
            actions.highlight(client, names["nets"])
        return len(uuids)
    if sheet is None:
        raise shim.Stop("the schematic editor has no sheet of this project open")
    netlist = actions.schematic_netlist(client, sheet_doc(sheet))
    symbols = []
    for x in actions.items(client, sheet_doc(sheet), ["KOT_SCH_SYMBOL"]):
        it = x["item"]
        pins = {}
        for sub in (it.get("definition") or {}).get("items", []):
            pin = sub.get("item") or {}
            if pin.get("@type", "").endswith(".SchematicPin"):
                pins[pin.get("number")] = pin["id"]["value"]
        symbols.append({"ref": shim.reference(it.get("reference_field")), "uuid": it["id"]["value"], "path": shim.sheet_key(it.get("path")), "pins": pins})
    path, kiids = shim.sheet_focus(names, netlist, symbols)
    if not kiids:
        raise shim.Stop("nothing on the schematic answers to this row")
    actions.focus(client, sheet_doc(sheet, list(path)), kiids)
    return len(kiids)


def jump_finding(client, project, uuids):
    """A finding's jump (§34.6): `FocusOnItems` on its board items, in the window's board."""
    if not uuids:
        raise shim.Stop("this finding has no place on the board")
    board = window_board(client, project)[2]
    actions.focus(client, actions.document("pcb", board_filename=board), uuids)
    return len(uuids)


# The steps of each action the run strip counts (docs/window-redesign.md §4 Steps). A Check's steps are the board read,
# pcbc verify's phases as it names them (`verify --progress`: pcbc_verify::PHASES, eight), and the rows read again; with
# a pcbc that names no phase, its run is one step.
BOARD_STEP = "reading the live board from KiCad"
ROWS_STEP = "reading the rows again"
VERIFY_STEP = "pcbc verify: the circuit from KiCad's export, the judge, KiCad's ERC and DRC on pcbc's copy"
VERIFY_PHASES = 8
CHECK_STEPS = (BOARD_STEP, VERIFY_STEP, ROWS_STEP)
SYNC_STEPS = ("compile --write-rules", "KiCad reads the rules", "plan", "waiting for your Apply", "push", "reading the rows again")
WRITE_STEPS = ("pcbc spec", "rules write", "reading the rows again")


def _no_step(_i, _n, _name, _key=None):
    pass


def progress_supported(pcbc, env=None):
    """Whether this pcbc names its phases as it runs (`verify --progress`, read from `pcbc verify --help`): a pcbc
    built before it does not, and its Check is then one step."""
    try:
        p = subprocess.run([pcbc, "verify", "--help"], capture_output=True, text=True, env=shim.pcbc_env(env if env is not None else os.environ), timeout=30)
    except (OSError, subprocess.SubprocessError):
        return False
    return "--progress" in p.stdout


def live_board_text(client, project):
    """(project directory, stem, board file, the live board's text): the window's own board as KiCad holds it now
    (`SaveDocumentToString`), or a stop naming both projects (§34.3.1)."""
    path, stem, board = window_board(client, project)
    return path, stem, board, actions.board_text(client, board)


def board_sha(text):
    """The sha pcbc records of a board it judged (the sha256 of the file's bytes, pcbc_verify `live_board`)."""
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def check(ipc, pcbc, project, env=None, on_step=_no_step, cancel=None, progress=None):
    """Check in the window of `project` (docs/window-redesign.md decision 1, §34.6): KiCad's live board through
    `SaveDocumentToString` into `.pcbc/live/`, then pcbc verify's one mode on it (the circuit from KiCad's export of the
    saved sheet, KiCad's ERC, DRC and parity on pcbc's isolated copy under the compiled rules), its record under
    `.pcbc/verify/live`. No KiCad DRC runs in the owner's session, so no marker reaches the open board and no DRC
    exclusion is dropped (§37.16). KiCad's open board must be the window's project's (`window_board`).
    `on_step(i, n, words, key)` is told each step as it starts: with `progress` (`progress_supported`, asked here after
    the board is read when None, so pcbc runs only for the window's own board; `r.progress` holds the answer), each of
    pcbc's phases as pcbc names it, `key` the phase's name in the record's `timing_ms`. The caller reads the rows again,
    the last step (`r.steps`)."""
    steps = 2 + (1 if progress is False else VERIFY_PHASES)
    t0 = time.perf_counter()
    on_step(1, steps, BOARD_STEP, "board")
    path, stem, board, text = ipc(lambda c: live_board_text(c, project))
    r = Result("Check", path, board, stem)
    try:
        own_dir(path)
    except OSError as e:
        raise shim.Stop(f"{os.path.join(path, '.pcbc')} was not made: {e}") from None
    write_atomic(os.path.join(path, shim.live_board(stem)), text)
    r.live_sha = board_sha(text)
    r.timed("board", t0)
    if cancel is not None:
        cancel.check("Check")
    if progress is None:
        progress = progress_supported(pcbc, env)
        steps = 2 + (VERIFY_PHASES if progress else 1)
    r.progress = progress
    t = time.perf_counter()
    if progress:
        def said(line):
            phase = shim.progress_phase(line)
            if phase is not None:
                i, n, name = phase
                r.steps = 2 + n
                on_step(1 + i, 2 + n, shim.PHASE_WORDS.get(name, name), name)

        r.steps = steps
        r.doc = run_pcbc(shim.check_command(pcbc, path, stem, progress=True), "verify", env, cancel=cancel, on_line=said)
    else:
        on_step(2, steps, VERIFY_STEP, "total")
        r.steps = steps
        r.doc = run_pcbc(shim.check_command(pcbc, path, stem), "verify", env, cancel=cancel)
    r.timed("verify", t)
    r.timed("total", t0)
    return r


def _compile(pcbc, path, r, env, cancel=None):
    """compile writes the rules (§34.5 step 1); its facts on the rules and the project go on `r`."""
    r.doc = run_pcbc(shim.compile_rules(pcbc, path), "compile", env, cancel=cancel)
    r.summary = f"rules written: {', '.join(os.path.basename(w) for w in r.doc.get('written', [])) or 'none changed'}"
    r.notes.extend(shim.sync_facts(r.doc))


def _rules_read(ipc, path, stem, board, r):
    """KiCad parses the rules file compile wrote (when its board is open); the file holds the block compile wrote."""
    if board is not None:
        status, error_text = ipc(lambda c: actions.custom_rules(c, board))
        said = shim.rules_status(stem, status, error_text)
        if said:
            r.notes.append(said)
    dru = os.path.join(path, f"{stem}.kicad_dru")
    text = None
    if os.path.exists(dru):
        with open(dru, encoding="utf-8") as f:
            text = f.read()
    said = shim.block_status(text, r.doc)
    if said:
        r.notes.append(said)


def _plan(client, path, stem, board, r):
    live = actions.board_rules(client, board)
    classes = {c["name"]: c for c in actions.net_classes(client)}
    held = actions.net_class_assignments(client, (path, stem)).get("pattern_assignments", [])
    effective = actions.net_classes_for_nets(client, shim.class_nets(r.doc))
    r.plan = shim.sync_plan(r.doc, live, classes, {p["pattern"]: p["netclass"] for p in held}, effective)
    return live


def _push(client, path, stem, board, r, live, board_rules):
    """The plan's classes and patterns, and with `board_rules` its minimums and severities; a refusal noted, and what
    the owner does before routing when any of it is what KiCad's router reads."""
    try:
        if r.plan["classes"]:
            actions.merge_net_classes(client, r.plan["classes"])
            r.pushed.append("SetNetClasses")
        if r.plan["patterns"]:
            actions.merge_patterns(client, (path, stem), r.plan["patterns"])
            r.pushed.append("SetNetClassAssignments")
        if board_rules and shim.board_rules_due(r.plan):
            actions.set_board_rules(client, board, shim.board_rules(live, r.plan))
            r.pushed.append("SetBoardDesignRules")
    except Refused as e:
        r.notes.append(shim.refusal(e.command, e.status, e.message))
    r.router_stale = shim.router_stale(r.plan, r.pushed)
    if r.router_stale:
        r.notes.append(shim.ROUTER_NOTE)


def sync_plan(ipc, pcbc, project, env=None, on_step=_no_step, cancel=None):
    """Sync rules' first half in the window of `project` (§34.5, docs/window-redesign.md §3 Sync review): compile
    writes the rules; KiCad parses the rules file it wrote; with the project open in KiCad, the plan of the `.kicad_pro`
    writes compile could not make and KiCad does not already hold, and the list the owner reads before Apply
    (`r.lines`, empty when there is nothing to push: then nothing is asked). KiCad's open board must be the window's
    project's (`window_board`): its classes, patterns and board rules are KiCad's open project's, whichever that is."""
    t0 = time.perf_counter()
    path, stem, board = ipc(lambda c: window_board(c, project))
    r = Result("Sync rules", path, board, stem)
    on_step(1, len(SYNC_STEPS), SYNC_STEPS[0])
    _compile(pcbc, path, r, env, cancel)
    r.timed("compile", t0)
    on_step(2, len(SYNC_STEPS), SYNC_STEPS[1])
    _rules_read(ipc, path, stem, board, r)
    if shim.open_in_kicad(r.doc):
        on_step(3, len(SYNC_STEPS), SYNC_STEPS[2])
        r.live = ipc(lambda c: _plan(c, path, stem, board, r))
        r.lines = shim.sync_list(r.plan, stem) if r.plan["lines"] else []
        r.notes.extend(f"not pushed: {k}" for k in r.plan["kept"])
    r.timed("total", t0)
    return r


def sync_apply(ipc, project, r):
    """Sync rules' second half, once the owner pressed Apply on `r.lines` (§34.5 step 2): the plan is made again, and
    pushed only when its list is still the one approved, since KiCad may have changed under the question; otherwise
    nothing is pushed and the new list is returned to be asked again (empty when KiCad now holds every change). Returns
    (the new Result, pushed)."""
    path, stem, board = ipc(lambda c: window_board(c, project))
    fresh = Result("Sync rules", path, board, stem)
    fresh.doc = r.doc
    live = ipc(lambda c: _plan(c, path, stem, board, fresh))
    fresh.lines = shim.sync_list(fresh.plan, stem) if fresh.plan["lines"] else []
    if fresh.lines != r.lines:
        fresh.notes.append("KiCad's project changed since the list was made: nothing was pushed; " + ("the list is new" if fresh.lines else "nothing is left to push"))
        return fresh, False
    ipc(lambda c: _push(c, path, stem, board, fresh, live, board_rules=True))
    fresh.notes.extend(f"not pushed: {k}" for k in fresh.plan["kept"])
    return fresh, True


def rules_write(ipc, pcbc, path, stem, env=None):
    """The rules write after every physics write of the window (§34.3.4): compile writes the rules and KiCad parses
    them, then, with the project open, the `pcbc:*` classes and patterns go out live with no prompt, since they touch
    only pcbc's namespace; a raised minimum or severity waits for the owner's Sync. With no board of the project open
    (none, or another project's, whose classes KiCad's calls would reach), the live steps wait for the PCB editor, and
    say so."""
    t0 = time.perf_counter()
    boards = ipc(lambda c: documents(c))
    d = shim.own_doc(boards, path, "pcb")
    board = d["board_filename"] if d else None
    r = Result("Rules write", path, board, stem)
    _compile(pcbc, path, r, env)
    _rules_read(ipc, path, stem, board, r)
    if shim.open_in_kicad(r.doc):
        if board is None:
            r.notes.append(f"pcbc's classes go to KiCad at the next Sync rules in the PCB editor: {shim.not_open(boards, path, 'pcb')}")
        else:
            live = ipc(lambda c: _plan(c, path, stem, board, r))
            ipc(lambda c: _push(c, path, stem, board, r, live, board_rules=False))
            if shim.board_rules_due(r.plan):
                r.notes.append("a raised minimum or severity waits for Sync rules")
    r.timed("total", t0)
    return r

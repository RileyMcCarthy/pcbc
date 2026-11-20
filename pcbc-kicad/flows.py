# SPDX-License-Identifier: GPL-3.0-or-later
"""The plugin's three actions as steps (docs/rust-architecture.md §34.5, §34.6), with no window: each asks KiCad
through `actions`, runs the pcbc binary, decides through `shim` and returns a `Result` the window shows. The only
files they write are under the project's `.pcbc/` (the live board) and what pcbc itself writes; none of the owner's
project files, no commit and no marker."""
import os
import subprocess
import tempfile
import time

import actions
import shim
from kiapi.client import Refused


class Result:
    """What an action found: its rows (pcbc's findings, then KiCad's markers), notes (what was not done, and why),
    pcbc's document, and the time each step took."""

    def __init__(self, action, project, board):
        self.action = action
        self.project = project
        self.board = board
        self.summary = ""
        self.rows = []
        self.notes = []
        self.doc = None
        self.plan = None
        self.pushed = []
        self.timing_ms = {}

    def timed(self, step, t0):
        self.timing_ms[step] = round((time.perf_counter() - t0) * 1e3, 1)


def own_dir(project):
    """The project's `.pcbc/`, made with `.gitignore` holding `*` when absent, as pcbc makes it (§34.2)."""
    own = os.path.join(project, ".pcbc")
    os.makedirs(own, exist_ok=True)
    ignore = os.path.join(own, ".gitignore")
    if not os.path.exists(ignore):
        with open(ignore, "w", encoding="utf-8") as f:
            f.write("*\n")
    return own


def write_atomic(path, text):
    """`text` at `path`, through a file beside it renamed over it; a write the system refuses stops the action."""
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".live-")
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        os.replace(tmp, path)
    except OSError as e:
        raise shim.Stop(f"the live board was not written to {path}: {e}") from None


def run_pcbc(argv, command, env=None):
    """pcbc's JSON document (`shim.pcbc_result`); a binary the system cannot run stops the action."""
    try:
        p = subprocess.run(argv, capture_output=True, text=True, env=shim.pcbc_env(env if env is not None else os.environ))
    except OSError as e:
        raise shim.Stop(f"pcbc at {argv[0]} could not be run: {e}") from None
    return shim.pcbc_result(p.returncode, p.stdout, p.stderr, command)


def project(client):
    """(directory, stem, board file) of the board KiCad has open."""
    return shim.project_of(actions.open_documents(client))


def verify_physics(client, pcbc, env=None):
    """Verify physics (§34.6): the live board through `SaveDocumentToString` into `.pcbc/live/`, fast verify of it on
    the saved project, then KiCad's DRC as a task; pcbc's findings first, then KiCad's markers. A DRC KiCad refuses
    (routing, a DRC already running) leaves pcbc's findings and says why."""
    t0 = time.perf_counter()
    path, stem, board = project(client)
    r = Result("Verify physics", path, board)
    try:
        own_dir(path)
    except OSError as e:
        raise shim.Stop(f"{os.path.join(path, '.pcbc')} was not made: {e}") from None
    write_atomic(os.path.join(path, shim.live_board(stem)), actions.board_text(client, board))
    r.timed("board", t0)
    t = time.perf_counter()
    r.doc = run_pcbc(shim.verify_live(pcbc, path, stem), "verify", env)
    r.timed("pcbc", t)
    r.summary = shim.summary(r.doc)
    r.rows = shim.pcbc_rows(r.doc)
    t = time.perf_counter()
    try:
        drc = actions.run_drc(client, board)
        if isinstance(drc, tuple):
            r.notes.append(shim.drc_failed(*drc))
        else:
            r.rows.extend(shim.kicad_rows(drc))
    except Refused as e:
        r.notes.append(shim.drc_not_run(e.status, e.message))
    r.timed("drc", t)
    r.timed("total", t0)
    return r


def full_check(client, pcbc, env=None):
    """Full check (§34.6): full verify of the saved project, its record under `.pcbc/verify/live/`."""
    t0 = time.perf_counter()
    path, _, board = project(client)
    r = Result("Full check", path, board)
    r.doc = run_pcbc(shim.full_check(pcbc, path), "verify", env)
    r.summary = shim.summary(r.doc)
    r.rows = shim.pcbc_rows(r.doc)
    r.timed("total", t0)
    return r


def sync_rules(client, pcbc, approve, env=None):
    """Sync rules (§34.5): compile writes the rules; KiCad parses the rules file it wrote; with the project open in
    KiCad, the `.kicad_pro` writes compile could not make and KiCad does not already hold go out live once the owner
    approves their list (`approve` takes the list's lines and answers yes or no; an empty list asks nothing): the
    `pcbc:*` classes and patterns, and only where a minimum or a severity is due, the board rules KiCad holds with
    those alone changed."""
    t0 = time.perf_counter()
    path, stem, board = project(client)
    r = Result("Sync rules", path, board)
    r.doc = run_pcbc(shim.compile_rules(pcbc, path), "compile", env)
    r.timed("compile", t0)
    r.summary = f"rules written: {', '.join(os.path.basename(w) for w in r.doc.get('written', [])) or 'none changed'}"
    r.notes.extend(shim.sync_facts(r.doc))
    status, error_text = actions.custom_rules(client, board)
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
    if shim.open_in_kicad(r.doc):
        live = actions.board_rules(client, board)
        classes = {c["name"]: c for c in actions.net_classes(client)}
        held = actions.net_class_assignments(client, (path, stem)).get("pattern_assignments", [])
        effective = actions.net_classes_for_nets(client, shim.class_nets(r.doc))
        r.plan = shim.sync_plan(r.doc, live, classes, {p["pattern"]: p["netclass"] for p in held}, effective)
        lines = shim.sync_list(r.plan)
        if r.plan["lines"] and not approve(lines):
            r.notes.append("the live changes were not applied")
        elif r.plan["lines"]:
            try:
                if r.plan["classes"]:
                    actions.merge_net_classes(client, r.plan["classes"])
                    r.pushed.append("SetNetClasses")
                if r.plan["patterns"]:
                    actions.merge_patterns(client, (path, stem), r.plan["patterns"])
                    r.pushed.append("SetNetClassAssignments")
                if shim.board_rules_due(r.plan):
                    actions.set_board_rules(client, board, shim.board_rules(live, r.plan))
                    r.pushed.append("SetBoardDesignRules")
            except Refused as e:
                r.notes.append(shim.refusal(e.command, e.status, e.message))
        r.notes.extend(f"not pushed: {k}" for k in r.plan["kept"])
    r.timed("total", t0)
    return r

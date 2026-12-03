# SPDX-License-Identifier: GPL-3.0-or-later
"""The plugin's steps (docs/rust-architecture.md §34.3, §34.5, §34.6), with no window: what a pressed action hands the
window (its project, and the scope of its editor's selection), the three checks, the rules write after a physics
write, and a row's jump. Each asks KiCad through `actions`, runs the pcbc binary, decides through `shim` and returns
plain values or a `Result` the window shows. The only files they write are under the project's `.pcbc/` (the live
board) and what pcbc itself writes; none of the owner's project files, no commit and no marker."""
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
    """What a pressed action hands the window: its project, and the request (the action, the editor, the scope of
    the editor's selection for the Physics window; an empty scope otherwise). A selection KiCad refuses (busy, or no
    GUI) leaves the scope empty and says why."""
    path, stem, doc = editor_project(client, editor)
    scope = shim.empty_scope()
    if action == "window":
        try:
            scope = selection_scope(client, editor, doc)
        except Refused as e:
            scope["notes"].append(shim.refusal(e.command, e.status, e.message))
    return path, stem, {"action": action, "editor": editor, "scope": scope}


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


def verify_physics(client, pcbc, project, env=None):
    """Verify physics in the window of `project` (§34.6): the live board through `SaveDocumentToString` into
    `.pcbc/live/`, fast verify of it on the saved project, then KiCad's DRC as a task; pcbc's findings first, then
    KiCad's markers. A DRC KiCad refuses (routing, a DRC already running) leaves pcbc's findings and says why. The task
    runs only on a board that holds no DRC exclusion: it keeps only the exclusions whose violation it reports again,
    and KiCad writes what it kept to `.kicad_pro` at the next save or close (§34.1), so on a board with exclusions the
    window says so instead. KiCad's open board must be the window's project's (`window_board`)."""
    t0 = time.perf_counter()
    path, stem, board = window_board(client, project)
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
        held = actions.board_rules(client, board).get("exclusions", [])
        if held:
            r.notes.append(shim.drc_exclusions_held(len(held)))
        else:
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


def full_check(client, pcbc, project, env=None):
    """Full check in the window of `project` (§34.6): full verify of the saved project, its record under
    `.pcbc/verify/live/`; KiCad's open board must be the window's project's (`window_board`)."""
    t0 = time.perf_counter()
    path, _, board = window_board(client, project)
    r = Result("Full check", path, board)
    r.doc = run_pcbc(shim.full_check(pcbc, path), "verify", env)
    r.summary = shim.summary(r.doc)
    r.rows = shim.pcbc_rows(r.doc)
    r.timed("total", t0)
    return r


def _compiled(client, pcbc, path, stem, board, r, env):
    """compile writes the rules; KiCad parses the rules file it wrote (when its board is open); the file holds the
    block compile wrote. Notes go on `r`."""
    r.doc = run_pcbc(shim.compile_rules(pcbc, path), "compile", env)
    r.summary = f"rules written: {', '.join(os.path.basename(w) for w in r.doc.get('written', [])) or 'none changed'}"
    r.notes.extend(shim.sync_facts(r.doc))
    if board is not None:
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


def _plan(client, path, stem, board, r):
    live = actions.board_rules(client, board)
    classes = {c["name"]: c for c in actions.net_classes(client)}
    held = actions.net_class_assignments(client, (path, stem)).get("pattern_assignments", [])
    effective = actions.net_classes_for_nets(client, shim.class_nets(r.doc))
    r.plan = shim.sync_plan(r.doc, live, classes, {p["pattern"]: p["netclass"] for p in held}, effective)
    return live


def _push(client, path, stem, board, r, live, board_rules):
    """The plan's classes and patterns, and with `board_rules` its minimums and severities; a refusal noted."""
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


def sync_rules(client, pcbc, project, approve, env=None):
    """Sync rules in the window of `project` (§34.5): compile writes the rules; KiCad parses the rules file it wrote;
    with the project open in KiCad, the `.kicad_pro` writes compile could not make and KiCad does not already hold go
    out live once the owner approves their list (`approve` takes the list's lines and answers yes or no; an empty list
    asks nothing): the `pcbc:*` classes and patterns, and only where a minimum or a severity is due, the board rules
    KiCad holds with those alone changed. KiCad's open board must be the window's project's (`window_board`): its
    classes, patterns and board rules are KiCad's open project's, whichever that is."""
    t0 = time.perf_counter()
    path, stem, board = window_board(client, project)
    r = Result("Sync rules", path, board)
    _compiled(client, pcbc, path, stem, board, r, env)
    r.timed("compile", t0)
    if shim.open_in_kicad(r.doc):
        live = _plan(client, path, stem, board, r)
        lines = shim.sync_list(r.plan, stem)
        if r.plan["lines"] and not approve(lines):
            r.notes.append("the live changes were not applied")
        elif r.plan["lines"]:
            _push(client, path, stem, board, r, live, board_rules=True)
        r.notes.extend(f"not pushed: {k}" for k in r.plan["kept"])
    r.timed("total", t0)
    return r


def rules_write(client, pcbc, path, stem, env=None):
    """The rules write after every physics write of the window (§34.3.4): compile writes the rules and KiCad parses
    them, then, with the project open, the `pcbc:*` classes and patterns go out live with no prompt, since they touch
    only pcbc's namespace; a raised minimum or severity waits for the owner's Sync. With no board of the project open
    (none, or another project's, whose classes KiCad's calls would reach), the live steps wait for the PCB editor, and
    say so."""
    t0 = time.perf_counter()
    boards = documents(client)
    d = shim.own_doc(boards, path, "pcb")
    board = d["board_filename"] if d else None
    r = Result("Rules write", path, board)
    _compiled(client, pcbc, path, stem, board, r, env)
    if shim.open_in_kicad(r.doc):
        if board is None:
            r.notes.append(f"pcbc's classes go to KiCad at the next Sync rules in the PCB editor: {shim.not_open(boards, path, 'pcb')}")
        else:
            live = _plan(client, path, stem, board, r)
            _push(client, path, stem, board, r, live, board_rules=False)
            if shim.board_rules_due(r.plan):
                r.notes.append("a raised minimum or severity waits for Sync rules")
    r.timed("total", t0)
    return r


def board_lines(pcbc, path, board_file, record_dir, env=None):
    """pcbc's `board.lines` of one board file judged on the saved project (fast verify into a record directory of the
    window's own); None when this run wrote none (a physics file that does not load), never an earlier run's."""
    lines = os.path.join(path, record_dir, "board.lines")
    if os.path.exists(lines):
        os.remove(lines)
    run_pcbc([pcbc, "verify", path, "--board", board_file, "--fast", "--record-dir", record_dir, "--json"], "verify", env)
    if not os.path.exists(lines):
        return None
    with open(lines, encoding="utf-8") as f:
        return f.read()

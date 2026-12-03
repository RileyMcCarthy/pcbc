# SPDX-License-Identifier: GPL-3.0-or-later
"""Every decision the plugin makes, as pure functions on plain values (docs/rust-architecture.md §34.3, §34.5-§34.7):
which project and board KiCad has open, the pcbc commands each action runs, pcbc's records and KiCad's DRC markers as
the rows the owner reads, what a live Sync pushes and the list he approves first, the words for every refusal, and the
physics window's scope, rows, banners, writes, requests and jumps.
Standard library only, so every test of a decision runs with no KiCad; `actions.py` makes the API calls and
`flows.py` puts the two together."""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
IDENTIFIER = "org.pcbc.physics"
KICAD_CLI = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"
# Where the plugin's files go in the project, relative to its directory (§34.6): KiCad's live board, and the records of
# the plugin's runs (pcbc_verify::record::LIVE_RECORD_DIR, beside the model's under `.pcbc/verify`).
LIVE_BOARD_DIR = ".pcbc/live"
LIVE_RECORD_DIR = ".pcbc/verify/live"

with open(os.path.join(HERE, "kicad_keys.json"), encoding="utf-8") as _f:
    KEYS = json.load(_f)
# `.kicad_pro` key -> the API's field: a rule severity's DrcErrorType (None where the API names no check), a minimum's
# MinimumConstraints field. Measured on the pin (kicad_keys.json).
SEVERITY_TYPES = KEYS["rule_severities"]
MINIMUM_FIELDS = KEYS["rules"]
# The one minimum that is a count, not a Distance.
COUNTS = {"min_resolved_spokes"}
COUNT_FIELDS = {MINIMUM_FIELDS[k] for k in COUNTS}

STRICTNESS = {"ignore": 0, "warning": 1, "error": 2}
# The prefix of every class pcbc writes (pcbc_verify::project::CLASS_PREFIX), and where a severity sits in the project.
CLASS_PREFIX = "pcbc:"
SEVERITY_KEY = "/board/design_settings/rule_severities"
RS = {"ignore": "RS_IGNORE", "warning": "RS_WARNING", "error": "RS_ERROR"}
RS_WORD = {v: k for k, v in RS.items()}


class Stop(Exception):
    """An action cannot go on; the message says why, as a fact (never what to do)."""


# The project KiCad has open.


def project_of(documents):
    """The open board's project from `GetOpenDocuments` (each document a dict as the API's JSON names its fields):
    (project directory, stem, board file name). KiCad gives the board's project path with no trailing `/` and the
    sheet's with one, so the slash is removed (§34.1)."""
    boards = [d for d in documents if d.get("board_filename")]
    if not boards:
        raise Stop("KiCad has no board open: Verify physics, Full check and Sync rules act on the board of the PCB editor")
    d = boards[0]
    path = doc_dir(d)
    if not path:
        raise Stop(f"KiCad names no project directory for {d['board_filename']}")
    stem = os.path.splitext(os.path.basename(d["board_filename"]))[0]
    return path, stem, d["board_filename"]


def doc_dir(d):
    """A document's project directory as `GetOpenDocuments` names it, its trailing `/` removed (§34.1)."""
    return ((d.get("project") or {}).get("path") or "").rstrip("/")


def same_dir(a, b):
    """Whether two project directories are one. KiCad names a project by the path it was opened by, which may differ
    from another name of it by a symlink (`/var` and `/private/var` on macOS), so both are resolved."""
    return bool(a) and bool(b) and os.path.realpath(a) == os.path.realpath(b)


# The physics window's own project among what KiCad has open (§34.3.1). The window outlives its project in KiCad: the
# owner may close the project, or open another (whose board may bear the same name), and KiCad's calls act on whatever
# it has open. So an action in the window acts on its own project's board or schematic, or on nothing.

DOC_WORD = {"pcb": "board", "sch": "schematic"}


def _of_kind(documents, kind):
    return [d for d in documents if kind == "sch" or d.get("board_filename")]


def own_doc(documents, project, kind):
    """The board (`kind` "pcb") or schematic ("sch") of `project` among KiCad's open documents, as
    `GetOpenDocuments` gives it, or None. A document is the project's when its project directory is: a board of the
    same name in another directory is another project's."""
    return next((d for d in _of_kind(documents, kind) if same_dir(doc_dir(d), project)), None)


def not_open(documents, project, kind):
    """Why the window's board (or schematic) is not among KiCad's open documents, naming what KiCad has open instead."""
    what = DOC_WORD[kind]
    docs = _of_kind(documents, kind)
    if not docs:
        return f"KiCad has no {what} open (this window's project is {project})"
    d = docs[0]
    other = os.path.join(doc_dir(d), d["board_filename"]) if kind == "pcb" else (doc_dir(d) or "no project directory")
    return f"KiCad's open {what} is another project's ({other}), not this window's ({project})"


def window_doc(documents, project, kind):
    """The window's own board or schematic (`own_doc`) for an action run in the window of `project`, or a stop that
    names what KiCad has open instead, raised before the action has done anything."""
    d = own_doc(documents, project, kind)
    if d is not None:
        return d
    tail = "nothing was done in either project" if _of_kind(documents, kind) else "nothing was done"
    raise Stop(f"{not_open(documents, project, kind)}: {tail}")


def window_board(documents, project):
    """(the window's project directory, stem, board file) of the window's own board (`window_doc`)."""
    d = window_doc(documents, project, "pcb")
    return project, os.path.splitext(os.path.basename(d["board_filename"]))[0], d["board_filename"]


def kicad_banner(documents, project):
    """What the window says above its rows while no open document of KiCad's (boards and schematics) is its
    project's, naming the projects KiCad has open instead: (text, None); None while its board or schematic is open."""
    if any(same_dir(doc_dir(d), project) for d in documents):
        return None
    others = list(dict.fromkeys(doc_dir(d) for d in documents if doc_dir(d)))
    if others:
        return (f"KiCad has another project open ({', '.join(others)}), not this window's: the checks, Jump and Pick in order stop until this one is open in KiCad", None)
    return ("No KiCad editor has this window's project open: the checks, Jump and Pick in order stop until one does", None)


def live_board(stem):
    """Where Verify physics writes KiCad's live board, relative to the project's directory."""
    return f"{LIVE_BOARD_DIR}/{stem}.kicad_pcb"


# The pcbc commands.


def verify_live(pcbc, project, stem):
    """Verify physics: fast verify of the live board, the project, rules and circuit the saved files' (§34.6 step 3)."""
    return [pcbc, "verify", project, "--board", live_board(stem), "--fast", "--record-dir", LIVE_RECORD_DIR, "--json"]


def full_check(pcbc, project):
    """Full check: full verify of the saved project, its record beside the live one (§34.6)."""
    return [pcbc, "verify", project, "--record-dir", LIVE_RECORD_DIR, "--json"]


def compile_rules(pcbc, project):
    """Sync rules' first step: the rules written (§34.5)."""
    return [pcbc, "compile", project, "--write-rules", "--json"]


def pcbc_env(env):
    """The environment pcbc runs in: KiCad's, with the pinned kicad-cli named, since a KiCad started from the Finder
    passes launchd's PATH (§34.3.1)."""
    out = dict(env)
    out["PCBC_KICAD_CLI"] = KICAD_CLI
    return out


def kicad_build(binary):
    """What the window says when the KiCad running it is another build than the kicad-cli pcbc reads circuits with
    (§34.3.1): `binary` is `GetKiCadBinaryPath`'s answer for kicad-cli, the one beside the running KiCad. None when it
    is the pinned kicad-cli (or not asked yet)."""
    if binary is None or os.path.normpath(binary) == os.path.normpath(KICAD_CLI):
        return None
    return (f"KiCad runs from another build ({binary}); pcbc reads the circuit with {KICAD_CLI}", None)


def pcbc_candidates(saved, env, home):
    """Where pcbc is looked for, in order (§34.3.1): the path saved in the plugin's settings, `$PCBC_BIN`,
    `~/.cargo/bin/pcbc`, `/usr/local/bin/pcbc`."""
    out = []
    if saved:
        out.append(saved)
    if env.get("PCBC_BIN"):
        out.append(env["PCBC_BIN"])
    out.append(os.path.join(home, ".cargo", "bin", "pcbc"))
    out.append("/usr/local/bin/pcbc")
    return out


def find_pcbc(candidates, is_file):
    """The first candidate that is a file, or a Stop naming every path tried."""
    for c in candidates:
        if is_file(c):
            return c
    raise Stop("no pcbc binary at " + ", ".join(candidates))


def settings_file(settings_dir):
    return os.path.join(settings_dir, "pcbc.json")


def saved_pcbc(settings_text):
    """The pcbc path saved in `pcbc.json`, or None."""
    if not settings_text:
        return None
    try:
        return json.loads(settings_text).get("pcbc") or None
    except (ValueError, AttributeError):
        return None


def settings_text(pcbc):
    """`pcbc.json` saving the located binary."""
    return json.dumps({"pcbc": pcbc}, indent=1) + "\n"


def pcbc_result(returncode, stdout, stderr, command):
    """pcbc's JSON document, or a Stop: exit 2 is a usage error, and a document that does not parse is pcbc's
    failure (its stderr quoted)."""
    if returncode == 2:
        raise Stop(f"pcbc {command} refused its arguments: {stderr.strip()}")
    try:
        return json.loads(stdout)
    except ValueError:
        raise Stop(f"pcbc {command} exited {returncode} with no record: {stderr.strip() or stdout.strip()}") from None


# Rows: pcbc's findings and KiCad's markers, as the owner reads them.


def _quantity(q):
    if not isinstance(q, dict) or q.get("value") is None:
        return None
    v = q["value"]
    text = f"{v:g}" if isinstance(v, float) else str(v)
    return f"{text} {q.get('unit', '')}".strip()


def _where(item):
    places = item.get("places") or []
    names = [p.get("item", "") for p in places]
    physics = item.get("physics")
    at = None
    if physics and physics.get("file"):
        at = f"{physics['file']}:{physics['line']}" if physics.get("line") else physics["file"]
    return ", ".join(n for n in names if n), at


def pcbc_rows(record):
    """One row per open item of a `pcbc.verify/2` record: who, what, the measure against its limit and the limit's
    source, where it stands, and the board items a jump focuses (none for a finding on the sheet, the physics file or
    a part)."""
    rows = []
    for item in record.get("open", []):
        numbers = item.get("numbers") or {}
        limit = numbers.get("limit") or {}
        measured = _quantity(numbers.get("measured"))
        bound = _quantity(limit)
        board = [p for p in item.get("places") or [] if str(p.get("file", "")).endswith(".kicad_pcb") and p.get("uuid")]
        names, physics = _where(item)
        rows.append({
            "who": "pcbc",
            "severity": "fail" if item.get("kind") == "verdict" else "error",
            "code": item.get("code") or f"{item.get('req')} {item.get('property')}",
            "text": item.get("fact", ""),
            "measure": f"{measured} against {bound}" if measured and bound else None,
            "source": limit.get("source"),
            "where": names,
            "physics": physics,
            "jump": [p["uuid"] for p in board],
        })
    return rows


def _key_of(error_type):
    for k, v in SEVERITY_TYPES.items():
        if v == error_type:
            return k
    return error_type


def kicad_rows(result):
    """One row per marker of KiCad's DRC task (`DrcTaskResult` as JSON), excluded markers left out as KiCad's dialog
    leaves them; the check named by its `.kicad_pro` key, the rule by its name (pcbc's rules carry their source in it,
    §34.4.2)."""
    rows = []
    for m in result.get("violations", []):
        if m.get("excluded"):
            continue
        rows.append({
            "who": "KiCad",
            "severity": RS_WORD.get(m.get("severity", ""), m.get("severity", "")),
            "code": _key_of(m.get("error_type", "")),
            "text": m.get("description", ""),
            "measure": None,
            "source": m.get("violating_rule") or None,
            "where": None,
            "physics": None,
            "jump": [i["value"] for i in m.get("items", []) if i.get("value")],
        })
    return rows


# KiCad's words at the pin (api_handler_pcb_tasks.cpp): the scheduler refusing a task while another runs (a DRC or a
# zone fill, any client's), and the DRC task ending because the owner's own DRC is running.
TASK_RUNNING = "another task is already running"
DRC_RUNNING = "another DRC run is already in progress"


def drc_not_run(status, message):
    """Why `StartDrcTask` was refused (§34.1, §34.6 step 4): KiCad busy with an interactive tool (routing), another
    task running, or KiCad's own words."""
    if status == "AS_BUSY" and message == TASK_RUNNING:
        return "KiCad DRC not run: KiCad is running another task"
    if status == "AS_BUSY":
        return "KiCad DRC not run: finish the route"
    return f"KiCad DRC not run: {status} {message}".strip()


def drc_exclusions_held(held):
    """Why Verify physics did not start KiCad's DRC task (§34.1, §34.6 step 4): the board holds `held` DRC exclusions,
    and the task keeps only those whose violation it reports again (a schematic-parity one never, since the task does
    not test parity; a stale one never), which KiCad then writes to `.kicad_pro` at the next save or close."""
    return (f"KiCad DRC not run: the board holds {held} DRC exclusion{'' if held == 1 else 's'}, and KiCad's DRC task "
            "would drop each one whose violation it does not report again; run DRC from Inspect > Design Rules Checker")


def drc_failed(state, message):
    """Why a started DRC task ended without a result: the owner's own DRC running (§34.6 step 4), or the task's state
    and KiCad's message."""
    if state == "TS_FAILED" and message == DRC_RUNNING:
        return "KiCad DRC not run: a DRC is already running"
    return f"KiCad DRC did not complete: {state} {message}".strip()


def refusal(command, status, message):
    """A call KiCad refused, in words: busy (an interactive operation such as routing), or KiCad's own status and
    message. Never shown as success."""
    if status == "AS_BUSY":
        return f"KiCad is busy (finish the route or the dialog): {command} was not done"
    return f"KiCad refused {command}: {status} {message}".strip()


def summary(record):
    s = record.get("summary") or {}
    return (
        f"{'ok' if record.get('ok') else 'failed'} ({record.get('mode', '')}): {s.get('requirements', 0)} requirement(s), "
        f"{s.get('pass', 0)} pass, {s.get('fail', 0)} fail, {s.get('not_checked', 0)} not checked; "
        f"{s.get('errors', 0)} error(s), {s.get('warnings', 0)} warning(s)"
    )


# Sync rules.


def _mm(nm):
    return f"{nm / 1e6:g} mm"


def _nm(mm):
    return int(round(float(mm) * 1e6))


def _live_severity(live, error_type):
    for s in live.get("severities") or []:
        if s.get("rule_type", "DRCET_UNKNOWN") == error_type:
            return RS_WORD.get(s.get("severity"))
    return None


def _live_class(c):
    """A class as `GetNetClasses` gives it, as (priority, track width in nm)."""
    width = ((c.get("board") or {}).get("track_width") or {}).get("value_nm")
    return c.get("priority"), int(width) if width is not None else None


def _router_width(effective, net):
    """The router's track width on `net` as KiCad holds it now (`GetNetClassForNets`): (nm, the classes it comes
    from), or None for a net KiCad does not name."""
    c = effective.get(net)
    if c is None:
        return None
    width = ((c.get("board") or {}).get("track_width") or {}).get("value_nm")
    return (int(width) if width is not None else None), ", ".join(c.get("constituents") or [c.get("name", "")])


def class_nets(compile_doc):
    """The net of each `pcbc:<net>` class compile states (its name without the prefix)."""
    return [c["name"][len(CLASS_PREFIX):] for c in compile_doc["namespace"]["classes"]]


def sync_plan(compile_doc, live, classes, patterns, effective):
    """What a live Sync pushes (§34.5 step 2): compile's `namespace` (pcbc's classes, patterns, minimums and severities
    for the project, stated whole) against what KiCad holds now: the board rules (`GetBoardDesignRules` as JSON), the
    classes by name (`GetNetClasses`), the patterns by text (`GetNetClassAssignments`) and each class's net's router
    width (`GetNetClassForNets`). KiCad may hold an earlier, unsaved push the project file never had, so only what
    would change goes in: each `pcbc:*` class and pattern KiCad does not hold as compiled; a removal of each `pcbc:*`
    pattern KiCad holds that compile no longer states (the API's merge cannot delete a class, so a class no longer
    compiled stays, governing no net, until compile writes the project file with KiCad closed); each minimum and
    severity KiCad holds laxer; and the list the owner approves, naming each net whose router width moves."""
    ns = compile_doc["namespace"]
    plan = {"classes": [], "patterns": [], "minimums": {}, "severities": {}, "lines": [], "kept": []}
    compiled = {c["name"]: c for c in ns["classes"]}
    for name, c in compiled.items():
        width = _nm(c["track_width"])
        if name in classes and _live_class(classes[name]) == (int(c["priority"]), width):
            continue
        plan["classes"].append({"name": name, "priority": int(c["priority"]), "track_width_nm": width})
        line = f"net class {name}: track width {_mm(width)}, priority {int(c['priority'])}"
        net = name[len(CLASS_PREFIX):]
        router = _router_width(effective, net)
        if router and router[0] is not None and router[0] != width:
            line += f"; the router's width on {net} goes from {_mm(router[0])} ({router[1]}) to {_mm(width)}"
        plan["lines"].append(line)
    for name in sorted(classes):
        if name.startswith(CLASS_PREFIX) and name not in compiled:
            plan["kept"].append(f"net class {name} is no longer compiled: its pattern is removed, and the class stays defined until compile writes the project file with KiCad closed")
    stated = {p["pattern"]: p["netclass"] for p in ns["patterns"]}
    for text, netclass in stated.items():
        if patterns.get(text) != netclass:
            plan["patterns"].append({"pattern": text, "netclass": netclass})
            plan["lines"].append(f"pattern {text} -> {netclass}")
    for text, netclass in sorted(patterns.items()):
        if netclass.startswith(CLASS_PREFIX) and text not in stated:
            plan["patterns"].append({"pattern": text, "netclass": ""})
            plan["lines"].append(f"pattern {text} removed")
    for key, value in ns["minimums"].items():
        field = MINIMUM_FIELDS.get(key)
        if field is None:
            plan["kept"].append(f"minimum {key}: KiCad's API names no field for it")
            continue
        held = (live.get("constraints") or {}).get(field)
        if key in COUNTS:
            want, have, shown = int(value), int(held or 0), str
        else:
            want, have, shown = _nm(value), int((held or {}).get("value_nm", 0)), _mm
        if have < want:
            plan["minimums"][field] = want
            plan["lines"].append(f"Board Setup minimum {key}: {shown(have)} -> {shown(want)}")
    unsaved = {w["key"] for w in compile_doc.get("project_writes", [])}
    for key, want in ns["severities"].items():
        error_type = SEVERITY_TYPES.get(key)
        if error_type is None:
            # KiCad's value cannot be read or set; the project file holding it laxer is all that is known.
            if f"{SEVERITY_KEY}/{key}" in unsaved:
                plan["kept"].append(f"severity of {key}: KiCad's API names no check for it")
            continue
        have = _live_severity(live, error_type)
        if have is None or STRICTNESS[have] < STRICTNESS[want]:
            plan["severities"][error_type] = RS[want]
            plan["lines"].append(f"Board Setup severity of {key}: {have or 'absent'} -> {want}")
    return plan


def board_rules_due(plan):
    """Whether the Sync sends `SetBoardDesignRules`: only when a minimum or a severity is due (§34.5)."""
    return bool(plan["minimums"] or plan["severities"])


def board_rules(live, plan):
    """The board rules to send: KiCad's own response with only the due minimums and severities changed, so his
    exclusions, severities and other minimums survive the call's unconditional clears (§34.1, §34.5)."""
    out = json.loads(json.dumps(live))
    constraints = out.setdefault("constraints", {})
    for field, value in plan["minimums"].items():
        constraints[field] = value if field in COUNT_FIELDS else {"value_nm": str(value)}
    severities = out.setdefault("severities", [])
    for error_type, rs in plan["severities"].items():
        for s in severities:
            if s.get("rule_type") == error_type:
                s["severity"] = rs
                break
        else:
            severities.append({"rule_type": error_type, "severity": rs})
    return out


def apply_warning(stem):
    """What Apply cannot take back: KiCad saves the project's settings as the PCB editor closes, whatever the owner
    answers to its save prompt, so Discard Changes keeps a Sync's Board Setup changes (§34.5 step 2, §37.19)."""
    return (f"Ctrl+Z does not undo these changes, and closing without saving does not discard them: KiCad writes them to "
            f"{stem}.kicad_pro at its next save, or as the PCB editor closes, Discard Changes included.")


def sync_list(plan, stem):
    """What the owner reads before Apply: the warning first, where the dialog shows it unscrolled, then each change,
    then what is left as it is and why."""
    if not plan["lines"]:
        return [f"not pushed: {k}" for k in plan["kept"]]
    return [apply_warning(stem), "", *plan["lines"], *(f"not pushed: {k}" for k in plan["kept"])]


def rules_status(stem, status, error_text):
    """`GetCustomDesignRules`' answer on the file compile wrote (§34.5 step 1)."""
    if status == "CRS_VALID":
        return None
    if status == "CRS_INVALID":
        return f"KiCad cannot read {stem}.kicad_dru: {error_text}"
    if status == "CRS_NONE":
        return f"KiCad finds no {stem}.kicad_dru"
    return f"KiCad's reading of {stem}.kicad_dru: {status} {error_text}".strip()


def block_status(dru_text, compile_doc):
    """Whether the rules file holds the block compile just wrote (its begin line carries the block's sha; KiCad's
    answer carries no `#` line, so the file's text is read, §34.5)."""
    block = compile_doc.get("block") or {}
    sha = block.get("sha")
    if not sha:
        return "compile wrote no pcbc block"
    if dru_text is None:
        return "the project has no rules file"
    if f"# pcbc begin {sha}" not in dru_text.splitlines():
        return f"the rules file does not hold the block compile wrote ({sha})"
    return None


# The facts of compile that bear on the rules Sync writes: errors that stop it (the rules, the project, the files read,
# KiCad's export), and warnings on the rules and the project file.
SYNC_ERRORS = ("rules", "project", "load", "stage", "kicad", "sch", "ext")
SYNC_WARNINGS = ("rules", "project")


def sync_facts(compile_doc):
    """compile's facts on the rules and the project (`rules.block_open`, `project.open_in_kicad` …), as Sync shows
    them; the physics file's own findings are Verify physics'."""
    out = []
    for f in compile_doc.get("facts", []):
        family = f.get("code", "").split(".")[0]
        if (f.get("severity") == "error" and family in SYNC_ERRORS) or (f.get("severity") == "warning" and family in SYNC_WARNINGS):
            out.append(f"{f['code']}: {f['message']}")
    return out


def facts_of(doc, code):
    return [f for f in doc.get("facts", []) if f.get("code") == code]


def open_in_kicad(compile_doc):
    """Whether compile left the project file to KiCad (`project.open_in_kicad`): then Sync pushes it live."""
    return bool(facts_of(compile_doc, "project.open_in_kicad"))


# The physics window (§34.3): its scope from a selection, its rows from `pcbc spec show`, the pcbc verbs behind each
# edit and the citation rule, what it watches, how an action hands its request to the running window, and where a
# row's jump goes.

# The document type of each editor an action can be pressed in (§34.1: an action knows its editor only by its file).
EDITORS = {"pcb": "DOCTYPE_PCB", "sch": "DOCTYPE_SCHEMATIC"}
# Where the window keeps its lock and takes requests, and where it judges the boards it compares, under the project's
# `.pcbc/` (§34.3.1, §34.3.3): directories of pcbc's own, apart from the model's and the live records spec show reads.
WINDOW_LOCK = ".pcbc/window.lock"
WINDOW_REQUESTS = ".pcbc/window.request"
COMPARE_LIVE = ".pcbc/window/live"
COMPARE_SAVED = ".pcbc/window/saved"


def natural(text):
    """A sort key that orders `C2` before `C10` and pad `2` before `10`."""
    out, digits = [], ""
    for c in str(text) + "\0":
        if c.isdigit():
            digits += c
            continue
        if digits:
            out.append((0, int(digits), ""))
            digits = ""
        if c != "\0":
            out.append((1, 0, c))
    return out


def _pad_key(pad):
    return natural(pad[0]), natural(pad[1])


def empty_scope():
    return {"nets": [], "pads": [], "parts": [], "pad_nets": {}, "notes": []}


def _net(item):
    net = item.get("net") or ((item.get("copper_settings") or {}).get("net")) or {}
    return net.get("name") or None


def reference(field):
    """A reference as the API writes a footprint's or a symbol's reference field."""
    text = (field or {}).get("text") or {}
    inner = text.get("text")
    return inner.get("text") if isinstance(inner, dict) else inner


def board_scope(items, parents):
    """The scope of a PCB editor selection (§34.3.2): each item as `{type, item}` (the API's message name and its
    JSON), `parents` a pad's footprint KIID to its reference (`GetItemsById`). Tracks, arcs, vias and zones give their
    nets; a pad gives `[REF, NUMBER]` and its net; a footprint gives its reference and its pads' nets. Nets and parts
    sorted; pads sorted by reference and number, the order Pick in order replaces with the owner's clicks."""
    nets, pads, parts, pad_nets, notes = set(), set(), set(), {}, []
    for x in items:
        kind, item = x["type"], x["item"]
        if kind in ("Track", "Arc", "Via", "Zone"):
            if _net(item):
                nets.add(_net(item))
        elif kind == "Pad":
            ref = parents.get((item.get("parent") or {}).get("value"))
            if ref is None:
                notes.append(f"a pad whose footprint KiCad did not name ({item.get('id', {}).get('value')})")
                continue
            pads.add((ref, item.get("number", "")))
            if _net(item):
                nets.add(_net(item))
                pad_nets[f"{ref}:{item.get('number', '')}"] = _net(item)
        elif kind == "FootprintInstance":
            ref = reference(item.get("reference_field"))
            if ref:
                parts.add(ref)
            for sub in (item.get("definition") or {}).get("items", []):
                if sub.get("@type", "").endswith(".Pad") and _net(sub):
                    nets.add(_net(sub))
        else:
            notes.append(f"a {kind} names no net, pad or part")
    return {
        "nets": sorted(nets, key=natural),
        "pads": [list(p) for p in sorted(pads, key=_pad_key)],
        "parts": sorted(parts, key=natural),
        "pad_nets": pad_nets,
        "notes": notes,
    }


def sheet_key(p):
    return tuple(x.get("value") for x in (p or {}).get("path", []))


def schematic_scope(items, netlist, sheet=None):
    """The scope of a schematic editor selection (§34.3.2): a symbol gives its reference; a pin, label, wire or
    junction is looked up by its KIID in KiCad's own netlist (`GetSchematicNetlist`), which gives KiCad's net name,
    never the item's text. An item on a sheet used more than once takes the net of the editor's sheet (`sheet`, the
    open document's sheet path) when it stands there, else every net it stands on, and says so."""
    where = {}
    for n in netlist.get("nets", []):
        for s in n.get("sheets", []):
            for it in s.get("items", []):
                where.setdefault(it.get("value"), []).append((n.get("name"), sheet_key(s.get("path"))))
    nets, parts, notes = set(), set(), []
    here = sheet_key(sheet) if sheet else None
    for x in items:
        kind, item = x["type"], x["item"]
        if kind == "SchematicSymbolInstance":
            ref = reference(item.get("reference_field"))
            if ref:
                parts.add(ref)
            continue
        kiid = (item.get("id") or {}).get("value")
        on = where.get(kiid, [])
        if not on:
            notes.append(f"a {kind} on no net of KiCad's netlist")
            continue
        if len(on) > 1 and here is not None and any(p == here for _, p in on):
            on = [(n, p) for n, p in on if p == here]
        if len({n for n, _ in on}) > 1:
            notes.append(f"a {kind} on a sheet used {len(on)} times: each sheet's net is in scope")
        nets.update(n for n, _ in on)
    return {"nets": sorted(nets, key=natural), "pads": [], "parts": sorted(parts, key=natural), "pad_nets": {}, "notes": notes}


def pick(order, selected):
    """Pick in order (§34.3.2): the pads picked so far, then each selected pad not among them; pads selected together
    in one poll come sorted, since the selection is not in click order (§34.1)."""
    have = [list(p) for p in order]
    for p in sorted((list(p) for p in selected), key=_pad_key):
        if p not in have:
            have.append(p)
    return have


def scope_line(scope):
    """The scope as the window's first line says it."""
    parts = []
    if scope["nets"]:
        parts.append("nets " + ", ".join(scope["nets"]))
    if scope["pads"]:
        parts.append("pads " + ", ".join(f"{r}:{n}" for r, n in scope["pads"]))
    if scope["parts"]:
        parts.append("parts " + ", ".join(scope["parts"]))
    said = "; ".join(parts) if parts else "the whole physics file (nothing selected)"
    return f"Scope: {said}. A Path's pads come by shift-click or Pick in order."


def show_command(pcbc, project, scope):
    argv = [pcbc, "spec", "show", project, "--json"]
    for flag, values in (("--nets", scope["nets"]), ("--pads", [f"{r}:{n}" for r, n in scope["pads"]]), ("--parts", scope["parts"])):
        if values:
            argv += [flag, ",".join(values)]
    return argv


def init_command(pcbc, project):
    return [pcbc, "spec", "init", project, "--json"]


def record_command(pcbc, project):
    return [pcbc, "spec", "record", project, "--json"]


# The schema kinds of `pcbc lang --json` that are a number: a value, a count, a current or a table of draws.
NUMBER_KINDS = {"number", "integer", "amps_or_draws"}


def holds_number(schema):
    """Whether a field's schema (`pcbc lang --json`) holds a number anywhere: a number kind, or a list, tuple or dict
    whose items, values or keys' schemas do. The window writes such a field only with a citation (§34.3.4)."""
    schema = schema or {}
    if schema.get("kind") in NUMBER_KINDS:
        return True
    keys = schema.get("keys")
    inner = [schema.get("of"), schema.get("values")] + ([k.get("schema") for k in keys] if isinstance(keys, list) else [keys])
    return any(holds_number(x) for x in inner if isinstance(x, dict))


def set_command(pcbc, project, row_id, field, value, cite, expect):
    """`pcbc spec set` for one field (§34.3.4), or a Stop when the window would break its rule: a value written with
    no citation where the field holds a number (question 6's default), a citation given with GAP or a removal (which
    cite nothing), or an empty value."""
    name = field["name"]
    value, cite = value.strip(), (cite or "").strip()
    if not value:
        raise Stop(f"{row_id} {name}: no value given: write a value, GAP, or Remove the field")
    if value in ("GAP", "-") and cite:
        raise Stop(f"{row_id} {name}: {'GAP' if value == 'GAP' else 'an absent field'} has no number to cite")
    if value not in ("GAP", "-") and not cite and holds_number(field.get("schema")):
        raise Stop(f"{row_id} {name}: the window writes a number only with its source (§34.3.4): fill in Source")
    argv = [pcbc, "spec", "set", project, row_id, f"{name}={value}", "--expect", expect, "--json"]
    if cite:
        argv += ["--cite", cite]
    return argv


def add_command(pcbc, project, statement, positionals, fields, source, expect):
    """`pcbc spec add`: the statement, its positionals (a pad as `REF:NUMBER`, spelled by pcbc), its fields as
    `name=value`, and its source, which every statement states."""
    if not source.strip():
        raise Stop(f"{statement}: no source given: a statement states where its numbers come from")
    given = [p.strip() for p in positionals if p.strip()]
    named = [f"{k}={v.strip()}" for k, v in fields if v.strip()]
    return [pcbc, "spec", "add", project, statement, *given, *named, "--source", source.strip(), "--expect", expect, "--json"]


def remove_command(pcbc, project, row_id, expect):
    return [pcbc, "spec", "remove", project, row_id, "--expect", expect, "--json"]


def gap_fields(lang):
    """(statement, field) pairs where GAP may stand (`pcbc lang --json`'s `physics.gap`)."""
    return {(g["statement"], g["field"]) for g in lang["physics"]["gap"]}


def statements(lang):
    """The statements the window can add (net, requirement and board statements), by name, as `pcbc lang --json`
    describes each."""
    return {s["statement"]: s for s in lang["physics"]["statements"] if s.get("role") in ("net", "requirement", "board")}


def _value_text(f):
    if f["state"] == "gap":
        return "GAP"
    if f.get("text") is not None:
        return f["text"]
    v = f.get("value")
    if isinstance(v, dict) and v.get("value") is not None:
        return _quantity(v)
    return ""


def _verdict(row):
    v = row.get("verdicts")
    if not v:
        return "", None
    of = v.get("of") or []
    said = "; ".join(f"{x['property']} {x['status']}" for x in of) or "no verdict"
    state = "stale" if v.get("stale") else v.get("record")
    return f"{said} ({v.get('record')} {v.get('mode')}{', stale' if v.get('stale') else ''})", state


def fact_line(f):
    """One of pcbc's facts as the window says it: its code, severity, place and message."""
    at = f.get("at")
    where = f" at {at['file']}:{at['line']}" if at else ""
    return f"{f['code']} ({f['severity']}){where}: {f['message']}"


def physics_rows(show, gaps):
    """`spec show`'s statements as the window's rows: each statement with its ids, place, names, why it is read-only,
    its verdicts (and whether they are live, saved or stale), the facts about it no field shows (a statement that did
    not bind keeps its row, its error on it), and each field's value as written, state, unit, source and whether the
    window can set it, GAP it or needs a citation for it."""
    out = []
    for r in show.get("statements", []):
        verdict, state = _verdict(r)
        fields = []
        for f in r.get("fields", []):
            src = f.get("source") or {}
            fields.append({
                "name": f["name"],
                "value": _value_text(f),
                "state": f["state"],
                "type": f.get("type", ""),
                "doc": f.get("doc", ""),
                "source": src.get("text") or "",
                "source_from": src.get("from"),
                "superseded": src.get("superseded") or [],
                "no_source": bool(f.get("no_source")),
                "editable": bool(f.get("editable")),
                "read_only": f.get("read_only"),
                "schema": f.get("schema") or {},
                "cite": holds_number(f.get("schema")),
                "gap": (r["statement"], f["name"]) in gaps,
            })
        out.append({
            "id": r["ids"][0] if r.get("ids") else r["statement"],
            "ids": r.get("ids") or [],
            "statement": r["statement"],
            "at": r.get("at", ""),
            "editable": bool(r.get("editable")),
            "read_only": r.get("read_only"),
            "names": r.get("names") or {"nets": [], "pads": [], "parts": []},
            "verdict": verdict,
            "verdict_state": state,
            "facts": [{"line": fact_line(f), "error": f["severity"] == "error"} for f in r.get("facts", [])],
            "fields": fields,
        })
    return out


def field_line(f):
    """One field as the window lists it: name, value, state, source."""
    state = {"set": "", "gap": " (GAP: spec.gap)", "owed": " (owed)", "absent": " (absent)"}[f["state"]]
    src = f["source"] if f["source"] else ("no source: spec.no_source" if f["no_source"] else "")
    if f["source_from"] == "statement" and f["source"]:
        src = f"by the statement: {src}"
    lock = "" if f["editable"] else f"  [read-only: {f['read_only']}]"
    return f"{f['name']} = {f['value']}{state}", src, lock


ERRORS_SHOWN = 3


def banners(show, editor, unsaved):
    """What the window says above its rows (§34.3.3), each (text, the button it offers or None): the physics file's
    errors no row can show (a file that does not parse), the first `ERRORS_SHOWN` and how many more, which Show all
    errors lists, so the banners never crowd out the rows; KiCad's rules absent, stale or open; the circuit changed or
    unrecorded; scope names the saved sheet does not hold; unsaved edits pcbc does not see; verdicts of another
    closure."""
    unbound = show.get("unbound", [])
    out = [(f"The physics file has an error: {fact_line(f)}", None) for f in unbound[:ERRORS_SHOWN]]
    if len(unbound) > ERRORS_SHOWN:
        out.append((f"and {len(unbound) - ERRORS_SHOWN} more error(s) in the physics file: Show all errors", "errors"))
    rules = (show.get("kicad_rules") or {}).get("state")
    if rules == "absent":
        out.append(("KiCad has no pcbc rules yet", "sync"))
    elif rules == "stale":
        out.append(("KiCad's rules are stale: Sync rules", "sync"))
    elif rules == "open":
        out.append(("KiCad's rules file holds a pcbc block with no end line (rules.block_open): pcbc writes no rules until it has one", None))
    record = (show.get("circuit") or {}).get("record")
    if record == "changed":
        out.append(("The circuit changed: Accept", "accept"))
    elif record == "absent":
        out.append(("The physics file holds no record of the circuit: Accept", "accept"))
    absent = (show.get("scope") or {}).get("absent") or {}
    names = absent.get("nets", []) + absent.get("parts", []) + absent.get("pads", [])
    if names:
        if editor == "sch":
            out.append((f"unsaved schematic change: {', '.join(names)} not in the saved sheet", None))
        else:
            out.append((f"not in the saved sheet's circuit: {', '.join(names)}", None))
    edits = [k for k in ("sheet", "board") if unsaved.get(k)]
    if edits:
        out.append((f"unsaved edits ({' and '.join(edits)}): pcbc reads the saved files", None))
    verdicts = show.get("verdicts") or {}
    if verdicts.get("stale"):
        out.append((f"the verdicts ({verdicts.get('record')} {verdicts.get('mode')}) judged another physics file: Verify physics", "verify"))
    return out


def stamps(paths, stat):
    """Each path's modification time and size, or None when absent (`stat` is `os.stat`)."""
    out = {}
    for p in paths:
        try:
            st = stat(p)
            out[p] = (st.st_mtime_ns, st.st_size)
        except OSError:
            out[p] = None
    return out


def request_text(action, editor, scope):
    """What an action hands the running window (§34.3.1): the action, the editor it was pressed in and its scope."""
    return json.dumps({"action": action, "editor": editor, "scope": scope}, sort_keys=True) + "\n"


def read_request(text):
    try:
        r = json.loads(text)
    except ValueError:
        return None
    if not isinstance(r, dict) or r.get("action") not in ("window", "verify", "full", "sync") or r.get("editor") not in EDITORS:
        return None
    scope = r.get("scope") or {}
    out = empty_scope()
    for k in out:
        if k in scope:
            out[k] = scope[k]
    return {"action": r["action"], "editor": r["editor"], "scope": out}


def board_focus(names, pads, footprints, copper):
    """The board items a physics row's jump focuses (§34.6): the pads it names (`pads`: each `{ref, number, uuid}`),
    else the footprints of the parts it names (`footprints`: each `{ref, uuid}`), else its nets' copper (`copper`:
    `GetItemsByNet`'s uuids)."""
    want = {tuple(p.split(".", 1)) for p in names.get("pads", [])}
    hit = [p["uuid"] for p in pads if (p["ref"], p["number"]) in want]
    if hit:
        return hit
    parts = set(names.get("parts", []))
    hit = [f["uuid"] for f in footprints if f["ref"] in parts]
    return hit or list(copper)


def sheet_focus(names, netlist, symbols):
    """Where a physics row's jump goes in the schematic: (the sheet path, the KIIDs on it). FocusOnItems takes items of
    one sheet, so the sheet holding most of the row's items is chosen, the first in KiCad's order on a tie. The items:
    the pins of the pads it names (each symbol's pin by number), else the symbols of the parts it names, else its
    nets' items in KiCad's netlist. `symbols`: each `{ref, uuid, path, pins: {number: uuid}}`."""
    by_sheet = {}
    order = []

    def put(path, kiid):
        if path not in by_sheet:
            by_sheet[path] = []
            order.append(path)
        by_sheet[path].append(kiid)

    for p in names.get("pads", []):
        ref, number = p.split(".", 1)
        for s in symbols:
            if s["ref"] == ref and number in s["pins"]:
                put(s["path"], s["pins"][number])
    if not by_sheet:
        for s in symbols:
            if s["ref"] in names.get("parts", []):
                put(s["path"], s["uuid"])
    if not by_sheet:
        wanted = set(names.get("nets", []))
        for n in netlist.get("nets", []):
            if n.get("name") in wanted:
                for s in n.get("sheets", []):
                    for it in s.get("items", []):
                        put(sheet_key(s.get("path")), it.get("value"))
    if not by_sheet:
        return None, []
    best = max(order, key=lambda p: (len(by_sheet[p]), -order.index(p)))
    return best, by_sheet[best]


def add_offers(scope, rows, pair):
    """What the window offers to add for a scope (§34.3.2's table), each (statement, its positionals): a net statement
    for each scoped net none states; a Path through two or more pads of one net, in station order; a Pair for the two
    nets of a differential pair (`pair`, `spec show`'s reading of the scope by KiCad's `dp_member`, ra §32.9); an Under
    for one part. Any statement can be added from an empty form."""
    stated = {i for r in rows for i in r["ids"]}
    out = []
    for net in scope["nets"]:
        if not any(f"{k}({net})" in stated for k in ("Ground", "Rail", "Net")):
            out += [("Net", [net]), ("Rail", [net]), ("Ground", [net])]
    pads = [f"{r}:{n}" for r, n in scope["pads"]]
    on = {scope["pad_nets"].get(p) for p in pads}
    if len(pads) >= 2 and len(on) == 1 and None not in on:
        out.append(("Path", [on.pop(), *pads]))
    if pair:
        out.append(("Pair", list(pair)))
    if len(scope["parts"]) == 1:
        out.append(("Under", [scope["parts"][0]]))
    return out


def facts_said(doc):
    """A refused write's facts as the window says them: each code and message, errors first (pcbc's order)."""
    return [f"{f['code']}: {f['message']}" for f in doc.get("facts", []) if f.get("severity") in ("error", "warning")]

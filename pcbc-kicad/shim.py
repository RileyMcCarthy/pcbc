# SPDX-License-Identifier: GPL-3.0-or-later
"""Every decision the plugin makes, as pure functions on plain values (docs/rust-architecture.md §34.3, §34.5-§34.7,
docs/window-redesign.md): which project and board KiCad has open, the pcbc commands each action runs, what a live
Sync pushes and the list the owner approves first, the words for every refusal, and the physics window's scope, its
one document (`state_doc`: pcbc's statuses as words, the findings of the one Check record, the counts, the tree and
its diff), its writes, requests, answers and jumps.
Standard library only, so every test of a decision runs with no KiCad; `actions.py` makes the API calls and
`flows.py` puts the two together."""
import bisect
import hashlib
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
        raise Stop("KiCad has no board open: Check and Sync rules act on the board of the PCB editor")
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
    """Where a Check writes KiCad's live board, relative to the project's directory."""
    return f"{LIVE_BOARD_DIR}/{stem}.kicad_pcb"


# The pcbc commands.


# pcbc verify's phases as the run strip names them (`verify --progress`, pcbc_verify::PHASES), each the key of its time
# in the record's `timing_ms`.
PHASE_WORDS = {
    "circuit": "the circuit from KiCad's netlist export",
    "load": "loading the physics file",
    "read": "reading the board",
    "judge": "judging the board",
    "copy": "pcbc's copy of the project for KiCad",
    "kicad.erc": "KiCad ERC on pcbc's copy",
    "kicad.drc": "KiCad DRC on pcbc's copy (zones refilled)",
    "refill": "judging the board again on KiCad's refill",
}


# The steps a finished Check's time is told by, in the order they ran, as E's done line names them. `verdicts` is a run
# with no arbiter (`arbiter.no_kicad`): its verdicts on the saved fills, after `judge`.
TIMING_WORDS = {"board": "board", "circuit": "circuit", "load": "load", "read": "read", "judge": "judge", "copy": "copy",
                "kicad.erc": "KiCad ERC", "kicad.drc": "KiCad DRC", "refill": "judge on the refill", "verdicts": "verdicts",
                "verify": "pcbc verify"}


def timing_text(timing_ms, at_least_ms=50):
    """A finished Check's times in the order its steps ran, each named in words, those under `at_least_ms` left out
    (E's done line, §1 E): "circuit 1.0 s · KiCad ERC 1.1 s · KiCad DRC 1.5 s"."""
    out = []
    for key, words in TIMING_WORDS.items():
        v = (timing_ms or {}).get(key)
        if isinstance(v, (int, float)) and v >= at_least_ms:
            out.append(f"{words} {v / 1e3:.1f} s")
    return " · ".join(out)


def progress_phase(line):
    """One of `pcbc verify --progress`'s stderr lines ("pcbc verify: phase <i> of <n>: <name>") as (i, n, name);
    None for any other line."""
    head = "pcbc verify: phase "
    if not line.startswith(head):
        return None
    count, _, name = line[len(head):].partition(": ")
    i, _, n = count.partition(" of ")
    if not (i.isdigit() and n.isdigit() and name):
        return None
    return int(i), int(n), name.strip()


def check_command(pcbc, project, stem, progress=False):
    """Check (docs/window-redesign.md decision 1): pcbc verify's one mode on KiCad's live board, the circuit from
    KiCad's export of the saved sheet, KiCad's ERC, DRC and parity on pcbc's isolated copy under the compiled rules;
    its record under `.pcbc/verify/live` (§34.6). With `progress`, pcbc names each phase on stderr as it starts."""
    argv = [pcbc, "verify", project, "--board", live_board(stem), "--record-dir", LIVE_RECORD_DIR, "--json"]
    return argv + ["--progress"] if progress else argv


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


def _quantity(q):
    if not isinstance(q, dict) or q.get("value") is None:
        return None
    v = q["value"]
    text = f"{v:g}" if isinstance(v, float) else str(v)
    return f"{text} {q.get('unit', '')}".strip()


def refusal(command, status, message):
    """A call KiCad refused, in words: busy (an interactive operation such as routing), or KiCad's own status and
    message. Never shown as success."""
    if status == "AS_BUSY":
        return f"KiCad is busy (finish the route or the dialog): {command} was not done"
    return f"KiCad refused {command}: {status} {message}".strip()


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


# What the owner reads above the Sync review's list (docs/window-redesign.md §3, Sync review).
SYNC_INTRO = "Sync rules will make these changes in KiCad's open project:"


def apply_warning(stem):
    """What Apply cannot take back, and what may not stay: KiCad saves the project's settings as the PCB editor closes,
    whatever the owner answers to its save prompt, so Discard Changes keeps a Sync's Board Setup changes; but it skips
    that save while the project's `.kicad_prl` is in another KiCad version's format, and there they are lost (§34.5
    step 2, §37.19). The words are true of every project: which format KiCad's own is, the API does not say. The Sync
    review shows it in a line of its own below the list, where no list scrolls it away."""
    return (f"Ctrl+Z does not undo these changes, and Discard Changes may not either: KiCad usually writes them to "
            f"{stem}.kicad_pro as the PCB editor closes. A project last saved by another KiCad version can lose them "
            f"then: save to keep them.")


# What the owner reads once a push changed what KiCad's router reads (`router_stale`).
ROUTER_NOTE = "Before routing, press OK in File > Board Setup or reopen the PCB editor: KiCad's router does not use the new rules until then"


def router_stale(plan, pushed):
    """Whether what was pushed left KiCad's router on its old rules (§34.5): KiCad copies the net classes and minimums
    into its DRC engine, where the router reads them, when a board loads and at Board Setup's OK, never after an API
    call. Until then a net whose class changed routes at the board's minimum width and clearance. A severity is not
    among what the router reads."""
    return bool({"SetNetClasses", "SetNetClassAssignments"} & set(pushed)) or ("SetBoardDesignRules" in pushed and bool(plan["minimums"]))


def sync_list(plan, stem):
    """What the owner reads before Apply: each change, then what is left as it is and why, then the warning."""
    lines = list(plan["lines"])
    lines.extend(f"not pushed: {k}" for k in plan["kept"])
    if plan["lines"]:
        lines.append(apply_warning(stem))
    return lines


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
    them; the physics file's own findings are the Check's."""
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
# Where the window keeps its lock and takes requests, and where it writes its document and its answers, under the
# project's `.pcbc/` (§34.3.1, docs/window-redesign.md §5): pcbc's own directories, apart from the model's and the
# live records spec show reads. The window writes nothing else in the project but the live board.
WINDOW_LOCK = ".pcbc/window.lock"
WINDOW_REQUESTS = ".pcbc/window.request"
WINDOW_STATE = ".pcbc/window/state.json"
WINDOW_RESPONSES = ".pcbc/window/response"
STATE_SCHEMA = "pcbc.window.state/1"
REQUEST_SCHEMA = "pcbc.window.request/1"
# Every request the window takes (docs/window-redesign.md §5), from a pressed action or from an agent.
ACCEPTS = ["window", "select", "check", "sync", "cancel", "jump", "set", "add", "remove", "accept", "init"]
TABS = ("requirements", "findings", "activity")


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


SCOPE_HINT = "A Path's pads come by shift-clicking them in KiCad, or by Pick pads in order in Add requirement…"


def whole_file(scope):
    return not (scope["nets"] or scope["pads"] or scope["parts"])


def scope_line(scope):
    """The scope as the top bar says it (docs/window-redesign.md §1 A); the pads hint is its tooltip, SCOPE_HINT."""
    parts = []
    if scope["nets"]:
        parts.append("nets " + ", ".join(scope["nets"]))
    if scope["pads"]:
        parts.append("pads " + ", ".join(f"{r}:{n}" for r, n in scope["pads"]))
    if scope["parts"]:
        parts.append("parts " + ", ".join(scope["parts"]))
    return "Scope: " + ("; ".join(parts) if parts else "whole file")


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


def fact_line(f):
    """One of pcbc's facts as the window says it: its code, severity, place and message."""
    at = f.get("at")
    where = f" at {at['file']}:{at['line']}" if at else ""
    return f"{f['code']} ({f['severity']}){where}: {f['message']}"


# The window's one document (docs/window-redesign.md §2, §5). Each status word maps one to one from pcbc's `status`,
# its `by` and the record's freshness; the window's own arithmetic is counting, and comparing two of its documents.

STATUS_WORD = {"pass": "pass", "fail": "FAIL", "not_checked": "not checked"}
# The record's freshness (§2 Stale): as a check's word says it, and as the record line says it.
FRESH_SAID = {"stale_physics": "stale: physics changed", "board_edited": "board edited since"}
RECORD_SAID = {"current": "current", "stale_physics": "STALE: the physics file changed since", "board_edited": "the board was edited since"}
# pcbc's `by` words, as the By column names them, KiCad's first.
BY_WORD = {"kicad": "KiCad DRC", "pcbc": "pcbc"}
SEVERITY_LETTER = {"error": "E", "warning": "W"}
# The colours each word repeats (§2): a colour never carries a meaning the word does not.
COLOURS = {"red": (190, 30, 30), "amber": (160, 100, 0), "grey": (130, 130, 130), "green": (0, 122, 61)}
FILTERS = ("all", "attention")


def look(colour=None, bold=False, italic=False):
    """How a cell is drawn: one of COLOURS (None: the system's), bold, italic."""
    return {"colour": colour, "bold": bold, "italic": italic}


PLAIN = look()
# Worst first: a statement's counts take the colour of its worst item.
WORST = ("red", "amber", "grey", "green", None)


def freshness(verdicts, live_sha, saved=None):
    """Whether the record behind the verdicts still holds (§2 Stale): `stale_physics` when pcbc says the record judged
    another physics file (`spec show`'s `verdicts.stale`); `board_edited` when the board is no longer the one the
    record judged (`verdicts.board.sha`); else `current`. None with no record.

    A live record (the window's Check) judged KiCad's live board: it is edited when the live board's sha (the window's
    last read of it, None while unread) differs. A saved record (`pcbc verify` on the files) judged the board file:
    it is edited when KiCad holds unsaved board edits or the file is no longer the one judged (`saved`: {"modified",
    "sha"}, the board's modified flag and the file's sha, each None while unknown). KiCad's live text of an unedited
    board is not the file's bytes, so comparing it with a saved record called every check stale (the GUI pass of
    f2e1661, 2026-11-30)."""
    if not verdicts:
        return None
    if verdicts.get("stale"):
        return "stale_physics"
    judged = (verdicts.get("board") or {}).get("sha")
    if judged is None:
        return "current"
    if verdicts.get("record") == "saved":
        saved = saved or {}
        if saved.get("modified") or (saved.get("sha") is not None and saved["sha"] != judged):
            return "board_edited"
        return "current"
    if live_sha is not None and live_sha != judged:
        return "board_edited"
    return "current"


def by_text(by, status):
    """The By column (§2): pcbc's `by`, KiCad's DRC first; a dash for a check not judged or a `by` pcbc did not give."""
    if status == "not_checked" or not by:
        return "—"
    return " + ".join(BY_WORD.get(b, b) for b in sorted(by, key=lambda b: (b != "kicad", b)))


def check_status(verdict, fresh):
    """A check's (word, look) from pcbc's verdict and the record's freshness (§2's table): `verified` only for a pass
    whose `by` names KiCad on a current record; FAIL red and bold; a stale check grey and italic, never green, its
    word saying why."""
    status = verdict.get("status")
    word = STATUS_WORD.get(status, str(status))
    if fresh in FRESH_SAID:
        return f"{word} ({FRESH_SAID[fresh]})", look("grey", italic=True)
    if status == "pass" and "kicad" in (verdict.get("by") or []) and fresh == "current":
        return "verified", look("green", bold=True)
    if status == "pass":
        return word, look("green")
    if status == "fail":
        return word, look("red", bold=True)
    return word, look("grey")


def _number_text(text):
    try:
        float(text)
    except (TypeError, ValueError):
        return False
    return True


def shown_value(field):
    """A field's value as its row says it: the text as written, with the unit where the text is a bare number."""
    if field["state"] == "gap":
        return "GAP"
    v = field.get("value") if isinstance(field.get("value"), dict) else {}
    text = field.get("text")
    if text is None:
        return _quantity(v) or ""
    if v.get("unit") and _number_text(text):
        return f"{text} {v['unit']}"
    return text


def input_status(field):
    """An input's (word, by, reason, [look of word, look of by]) by its state (§2's table): set, the value and who cites
    it (own, the statement's source alone in italic, none in amber) and the citation or `spec.no_source (W)`; owed,
    amber bold (red when the fact it owes is an error) with that fact; GAP, red with spec.gap; absent, not stated."""
    state = field["state"]
    if state == "set":
        src = field.get("source") or {}
        frm = src.get("from") or "none"
        by = {"own": ("own", PLAIN), "statement": ("statement", look(italic=True))}.get(frm, ("none", look("amber")))
        reason = src.get("text") or ("spec.no_source (W)" if field.get("no_source") else "")
        return shown_value(field), by[0], reason, [PLAIN, by[1]]
    if state == "owed":
        owes = field.get("absent") or {}
        sev = owes.get("severity", "warning")
        return "owed", "—", f"{owes.get('fact', '')} ({SEVERITY_LETTER.get(sev, sev)})", [look("red" if sev == "error" else "amber", bold=True), PLAIN]
    if state == "gap":
        return "GAP", "—", "spec.gap (E)", [look("red"), PLAIN]
    return "not stated", "", "", [look("grey"), PLAIN]


def value_choices(schema):
    """The Choice a field's Value is (§3): True and False for a bool, each word of a one-of as Starlark writes it;
    None for a field typed as text."""
    schema = schema or {}
    if schema.get("kind") == "bool":
        return ["True", "False"]
    if schema.get("enum"):
        return [json.dumps(w) for w in schema["enum"]]
    return None


# The kinds whose Value is Starlark text of more than a word: lists (Points among them), dicts, tuples, a current or its
# draws, layers, a Fab() profile.
MULTILINE_KINDS = {"list", "dict", "tuple", "amps_or_draws", "layers", "fab"}


def multiline(schema):
    return (schema or {}).get("kind") in MULTILINE_KINDS


def statement_key(r):
    """A statement's stable key (§5): its first requirement id (`Rail(VIN)`), or, for one that did not bind, its kind
    and place."""
    return r["ids"][0] if r.get("ids") else f"{r['statement']} {r.get('at', '')}".strip()


def holds(m):
    """Whether a measure's measured value keeps its limit on the side it keeps (pcbc_model::Keep): True, False, or None
    when it cannot be told (no number, `near`, a side pcbc did not give)."""
    measured, limit = (m.get("measured") or {}).get("value"), (m.get("limit") or {}).get("value")
    if not isinstance(measured, (int, float)) or not isinstance(limit, (int, float)):
        return None
    keep = m.get("keep")
    if isinstance(keep, dict) and isinstance(keep.get("within"), dict):
        band = keep["within"]
        return band.get("lo", measured) <= measured <= band.get("hi", measured)
    return {"at_least": measured >= limit, "at_most": measured <= limit}.get(keep)


def _first_measure(evidence, failed=False):
    """The measure a check's row shows (pcbc's order): for a FAIL, the first that breaks its limit; else the first
    that has both a measured value and a limit, else the first with a limit, else the first measured."""
    evidence = evidence or []
    tests = (lambda m: holds(m) is False,) if failed else ()
    for test in (*tests, lambda m: m.get("measured") and m.get("limit"), lambda m: m.get("limit"), lambda m: m.get("measured")):
        for m in evidence:
            if test(m):
                return m
    return {}


# A FAIL's Measured cell when no measure breaks its limit: pcbc's reason, too long for a cell, is the detail pane's.
SEE_REASON = "see reason"

# How a limit holds, as the Required column says it (pcbc_model::Keep).
KEEP_SIGN = {"at_least": "≥", "at_most": "≤", "near": "≈"}


def required_text(m):
    """A measure's limit with the side it keeps, as the Required column says it: "≥ 0.781437 mm", "≤ 6 mm", a band
    "76.5–103.5 ohm"; empty with no limit."""
    limit = (m or {}).get("limit")
    shown = _quantity(limit)
    if not shown:
        return ""
    keep = m.get("keep")
    if isinstance(keep, dict) and isinstance(keep.get("within"), dict):
        band = keep["within"]
        return f"{band.get('lo'):g}–{band.get('hi'):g} {limit.get('unit', '')}".strip()
    sign = KEEP_SIGN.get(keep)
    return f"{sign} {shown}" if sign else shown


def measured_text(m):
    """A measure's measured value, as the Measured column says it; empty when nothing was measured."""
    return _quantity((m or {}).get("measured")) or ""


# The statements whose subject names parts, as pcbc spells their ids (pcbc_model::Subject::key): a Path's stations
# after its net, a Loop's pads and a Thermal's pad, each `REF.PIN`; an Under's part, `REF`. Every other id names nets.
PART_SUBJECTS = ("Path", "Loop", "Thermal", "Under")


def part_value(ref, parts):
    """What a part is, as a row says it: its KiCad Value from `parts` (spec show's: reference → value and
    description); None when the part is not there, or its Value is empty, KiCad's `~` or its reference."""
    value = (parts.get(ref) or {}).get("value")
    return value if value and value not in ("~", ref) else None


def subject_words(key, parts):
    """A statement's key as words for its row, its place left to the detail pane, each part it names followed by its
    value at its first mention (`part_value`): `Path(SW:U1.SW>L1.1)` is "Path on SW: U1.SW (TPS54202DDCR) → L1.1
    (15uH)", `Under(U1)` "Under U1 (TPS54202DDCR)", `Rail(VIN)` "Rail VIN". A second statement on the same subject,
    which pcbc numbers (`Path(SW:U1.SW>L1.1)#2`), keeps its number at the end: "… → L1.1 (15uH) #2". A key with no
    subject is itself."""
    base, hash_, n = key.rpartition("#")
    if not (hash_ and n.isdigit()):
        base, n = key, ""
    kind, paren, rest = base.partition("(")
    if not paren or not rest.endswith(")"):
        return key
    subject = rest[:-1]
    net, colon, chain = subject.partition(":")
    head = f"{kind} on {net}: " if colon else f"{kind} "
    stations = (chain if colon else subject).split(">")
    if kind in PART_SUBJECTS:
        said = set()
        for i, s in enumerate(stations):
            ref = s.split(".", 1)[0]
            value = part_value(ref, parts) if ref not in said else None
            said.add(ref)
            if value:
                stations[i] = f"{s} ({value})"
    return head + " → ".join(stations) + (f" #{n}" if n else "")


def part_lines(refs, parts):
    """The parts a statement names (its `names.parts`), one line each as the Statement page lists them, the reference,
    its value (`part_value`) and its Description when it has one:
    "U1  TPS54202DDCR — 4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6". A part not in `parts` (the saved
    sheet's circuit does not hold it) has no line."""
    out = []
    for ref in refs:
        if ref not in parts:
            continue
        value, description = part_value(ref, parts), parts[ref].get("description")
        out.append(ref + (f"  {value}" if value else "") + (f" — {description}" if description else ""))
    return out


def remove_text(r):
    """The question Remove asks of the owner, in the row's words: "Remove Net EN, stated at buck.physics.star:26? The
    commit gate reports baseline.requirement_removed (W)."."""
    return f"Remove {r['subject']}, stated at {r['at']}? The commit gate reports baseline.requirement_removed (W)."


def stated_at(r):
    """Where a requirement is stated, as the detail pane says it (no row does): "Path(SW:U1.SW>L1.1), stated at
    buck.physics.star:28", or its key alone when spec show gives no place."""
    return f"{r['key']}, stated at {r['at']}" if r.get("at") else r["key"]


def _check(v, detail, fresh):
    """One check of a statement: spec show's verdict (`verdicts.of`), with what the record says of it besides (its
    checker and evidence, read from the record file spec show names)."""
    merged = {**detail, **{k: x for k, x in v.items() if x is not None}}
    word, shown = check_status(merged, fresh)
    failed = merged.get("status") == "fail"
    m = _first_measure(merged.get("evidence"), failed)
    reason = merged.get("reason", "")
    if merged.get("evidence") is not None and not any(e.get("measured") for e in merged.get("evidence") or []) and merged.get("status") == "pass":
        reason = f"{reason}; no margin measured" if reason else "no margin measured"
    return {
        "key": f"{merged['req']}#{merged['property']}",
        "req": merged["req"],
        "property": merged["property"],
        "status": merged.get("status"),
        "word": word,
        "look": shown,
        "by": list(merged.get("by") or []),
        "by_text": by_text(merged.get("by"), merged.get("status")),
        "reason": reason,
        "checker": merged.get("checker"),
        "measured": m.get("measured"),
        "limit": m.get("limit"),
        "required": required_text(m),
        "measured_text": measured_text(m),
        # The row's Required and Measured cells. A FAIL whose measures all keep their limits failed on something else
        # (a junction rule, a breach pcbc names in its reason, which opens with copper uuids): its row shows no numbers
        # that read as a pass, and points at the reason in the detail pane (the GUI pass of f2e1661).
        "cells": ["", SEE_REASON] if failed and holds(m) is not False else [required_text(m), measured_text(m)],
        "evidence": merged.get("evidence") or [],
        "fresh": fresh,
        "findings": [],
    }


def _input(key, r, f, gaps):
    word, by, reason, looks = input_status(f)
    v = f.get("value") if isinstance(f.get("value"), dict) else {}
    src = f.get("source") or {}
    owes = f.get("absent") if f["state"] == "owed" else None
    return {
        "key": f"{key}.{f['name']}",
        "name": f["name"],
        "state": f["state"],
        "text": f.get("text"),
        "value": v.get("value"),
        "unit": v.get("unit") or (f.get("schema") or {}).get("unit"),
        "word": word,
        "by": by,
        "reason": reason,
        "looks": looks,
        "type": f.get("type", ""),
        "doc": f.get("doc", ""),
        "schema": f.get("schema") or {},
        "source": {"text": src.get("text"), "from": src.get("from") or "none"},
        "owes": {"fact": owes.get("fact"), "severity": owes.get("severity")} if owes else None,
        "no_source": bool(f.get("no_source")),
        "cite_required": holds_number(f.get("schema")),
        "gap_allowed": (r["statement"], f["name"]) in gaps,
        "editable": bool(f.get("editable")),
        "read_only": f.get("read_only"),
    }


def rollup(checks, inputs, recorded, fresh):
    """A statement's counts (§2 Statement rows), never one verdict: its checks by word joined by " · " ("1 FAIL · 1
    pass"), then ", N owed" and ", N GAP"; "nothing to check" when pcbc gives it no verdict, "not checked yet" with no
    record or one that judged another physics file. (text, look): the colour of its worst item."""
    words = []
    for word in ("FAIL", "pass", "verified", "not checked"):
        n = sum(1 for c in checks if c["word"] == word)
        if n:
            words.append(f"{n} {word}")
    stale = sum(1 for c in checks if c["fresh"] in FRESH_SAID)
    if stale:
        words.append(f"{stale} stale")
    if not recorded or (not checks and fresh == "stale_physics"):
        head, colour, italic = "not checked yet", "grey", True
    elif not checks:
        head, colour, italic = "nothing to check", "grey", True
    else:
        head, italic = " · ".join(words), False
        colours = [c["look"]["colour"] for c in checks]
        colour = min(colours, key=WORST.index)
    owed = [i for i in inputs if i["state"] == "owed"]
    gap = [i for i in inputs if i["state"] == "gap"]
    tail = (f", {len(owed)} owed" if owed else "") + (f", {len(gap)} GAP" if gap else "")
    if gap:
        colour = "red"
    elif owed:
        worst = "red" if any((i["owes"] or {}).get("severity") == "error" for i in owed) else "amber"
        colour = min((colour, worst), key=WORST.index)
    return head + tail, look(colour, bold=colour == "red", italic=italic and not tail)


# The checks KiCad's DRC decides, not pcbc's physics: spacing. pcbc gives them no verdict (§37.18, `drc_holds`): it
# writes their rules and KiCad's DRC holds them beside pcbc. A record from an older pcbc still has them, and the window
# shows what pcbc checks from physical properties (the owner, 2026-11-30), so they are no check of the window's either.
# KiCad's DRC findings stay in Findings, and Sync rules still writes the rules.
KICAD_RULE_CHECKS = ("clearance", "separation", "creepage")


def requirements(show, gaps, record, fresh):
    """`spec show`'s statements as the document's requirements (§5): each with its key, its subject in words (each part
    with its value, from spec show's `parts`), place, why it is read-only, its counts, the facts about it no field
    shows, its checks (one per `verdicts.of` but those in KICAD_RULE_CHECKS, with the record's checker and evidence),
    its note (the reason of pcbc's `statement` verdict, which a requirement pcbc judges nothing of ends in: no check)
    and its inputs (every field, with its state, word, source, what it owes and what the window may write)."""
    details = {(v.get("req"), v.get("property")): v for v in (record or {}).get("verdicts") or []}
    parts = (show or {}).get("parts") or {}
    out = []
    for r in (show or {}).get("statements", []):
        key = statement_key(r)
        verdicts = r.get("verdicts") or {}
        of = verdicts.get("of") or []
        note = next((v.get("reason") for v in of if v.get("property") == "statement"), None)
        checks = [_check(v, details.get((v.get("req"), v.get("property")), {}), fresh) for v in of
                  if v.get("property") not in KICAD_RULE_CHECKS + ("statement",)]
        inputs = [_input(key, r, f, gaps) for f in r.get("fields", [])]
        text, shown = rollup(checks, inputs, bool(r.get("verdicts")), fresh)
        at = r.get("at", "")
        facts = []
        for i, f in enumerate(r.get("facts", [])):
            where = f.get("at")
            facts.append({"key": f"{key}!{i}", "code": f["code"], "severity": f["severity"], "message": f["message"],
                          "at": f"{where['file']}:{where['line']}" if where else None})
        out.append({
            "key": key,
            "subject": subject_words(key, parts),
            "note": note,
            "statement": r["statement"],
            "ids": r.get("ids") or [],
            "at": at,
            "line": at.rsplit(":", 1)[-1] if ":" in at else "",
            "editable": bool(r.get("editable")),
            "read_only": r.get("read_only"),
            "names": r.get("names") or {"nets": [], "pads": [], "parts": []},
            "source": (r.get("source") or {}).get("text"),
            "rollup": text,
            "look": shown,
            "facts": facts,
            "checks": checks,
            "inputs": inputs,
        })
    return out


# Where a finding comes from, by pcbc's code: KiCad's DRC (its parity check among them) and ERC on pcbc's copy, or pcbc.
FROM = {"verify.drc": "KiCad DRC", "verify.sch_pcb": "KiCad DRC", "verify.erc": "KiCad ERC"}
SEVERITY_ORDER = {"fail": 0, "error": 1, "warning": 2}


def _short(parts):
    return hashlib.sha1("|".join(str(p) for p in parts).encode("utf-8")).hexdigest()[:6]


def finding_key(f):
    """A finding's stable key (§5): pcbc's a short hash of code, requirement, property and its first place's uuid;
    KiCad's of its code, its text (which carries KiCad's check) and its places' uuids, sorted."""
    if f["from"] == "pcbc":
        first = f["jump"][0] if f["jump"] else (f["uuids"][0] if f["uuids"] else "")
        return "p:" + _short([f["code"], f.get("req") or "", f.get("property") or "", first])
    return "k:" + _short([f["code"], f["text"], *sorted(f["uuids"])])


def _place(at):
    if not at or not at.get("file"):
        return None
    return f"{at['file']}:{at['line']}" if at.get("line") else at["file"]


def _measure(numbers):
    numbers = numbers or {}
    measured = _quantity(numbers.get("measured") or numbers.get("circuit"))
    limit = _quantity(numbers.get("limit"))
    return f"{measured} against {limit}" if measured and limit else None


def findings(record):
    """The Findings of the one Check record (§1 C): each open item of the record (`open`, pcbc's ranking: its failing
    verdicts and its errors, each with the measure against its limit), then each warning of the record's facts no open
    item carries; fails, then errors, then warnings, in pcbc's order within each. Each with its key, where it comes
    from, its severity, code, requirement and place in the physics file, the measure against its limit, its text, its
    places and the board items a jump focuses."""
    if not record:
        return []
    facts = record.get("facts") or []
    rows, carried = [], set()
    for item in record.get("open") or []:
        idx = [i for i in item.get("facts") or [] if isinstance(i, int) and i < len(facts)]
        carried.update(idx)
        code = item.get("code") or next((facts[i].get("code") for i in idx if facts[i].get("code")), None)
        if item.get("kind") == "verdict":
            severity = "fail"
            code = code or f"{item.get('req')}#{item.get('property')}"
        else:
            severity = next((facts[i].get("severity") for i in idx if facts[i].get("severity") in SEVERITY_ORDER), "error")
        rows.append({"severity": severity, "code": code, "req": item.get("req"), "property": item.get("property"),
                     "text": item.get("fact", ""), "measure": _measure(item.get("numbers")), "physics": _place(item.get("physics")), "places": item.get("places") or []})
    for i, f in enumerate(facts):
        if i in carried or f.get("severity") not in ("error", "warning"):
            continue
        rows.append({"severity": f["severity"], "code": f.get("code"), "req": f.get("req"), "property": None, "text": f.get("message", ""),
                     "measure": _measure(f.get("numbers")), "physics": _place(f.get("at")), "places": f.get("places") or []})
    rows.sort(key=lambda r: SEVERITY_ORDER[r["severity"]])
    out, seen = [], {}
    for r in rows:
        places = r.pop("places")
        r["from"] = FROM.get(r["code"], "pcbc")
        r["uuids"] = [p["uuid"] for p in places if p.get("uuid")]
        r["jump"] = [p["uuid"] for p in places if str(p.get("file", "")).endswith(".kicad_pcb") and p.get("uuid")]
        r["place"] = ", ".join(p.get("item", "") for p in places if p.get("item"))
        key = finding_key(r)
        seen[key] = seen.get(key, 0) + 1
        r["key"] = key if seen[key] == 1 else f"{key}-{seen[key]}"
        out.append(r)
    return out


def counts(reqs, record):
    """The counts of E's second line and state.json (§2 Counts): checks and requirements counted apart; errors and
    warnings are the record's facts, as pcbc's own summary counts them (a failing verdict's fact among them)."""
    checks = [c for r in reqs for c in r["checks"]]
    inputs = [i for r in reqs for i in r["inputs"]]
    facts = (record or {}).get("facts") or []

    def n(items, test):
        return sum(1 for x in items if test(x))

    return {
        "requirements": len({c["req"] for c in checks}),
        "checks": len(checks),
        "pass": n(checks, lambda c: c["status"] == "pass"),
        "verified": n(checks, lambda c: c["word"] == "verified"),
        "fail": n(checks, lambda c: c["status"] == "fail"),
        "not_checked": n(checks, lambda c: c["status"] == "not_checked"),
        "stale": n(checks, lambda c: c["fresh"] in FRESH_SAID),
        "owed": n(inputs, lambda i: i["state"] == "owed"),
        "gap": n(inputs, lambda i: i["state"] == "gap"),
        "no_source": n(inputs, lambda i: i["no_source"]),
        "errors": n(facts, lambda f: f.get("severity") == "error"),
        "warnings": n(facts, lambda f: f.get("severity") == "warning"),
    }


def counts_line(c, recorded=True):
    """E's second line after a run (§1 E): each count with its own noun."""
    if not recorded:
        return f"no Check yet: {c['owed']} owed · {c['gap']} GAP" if c["owed"] or c["gap"] else "no Check yet"
    head = f"{c['checks']} check{'s' if c['checks'] != 1 else ''} on {c['requirements']} requirement{'s' if c['requirements'] != 1 else ''}: "
    parts = [f"{c['pass']} pass" + (f" ({c['verified']} verified by KiCad)" if c["verified"] else ""), f"{c['fail']} FAIL", f"{c['not_checked']} not checked"]
    if c["stale"]:
        parts.append(f"{c['stale']} stale")
    parts.append(f"{c['owed']} owed")
    if c["gap"]:
        parts.append(f"{c['gap']} GAP")
    if c["no_source"]:
        parts.append(f"{c['no_source']} with no source")
    parts.append(f"{c['errors']} error{'s' if c['errors'] != 1 else ''}, {c['warnings']} warning{'s' if c['warnings'] != 1 else ''}")
    return head + " · ".join(parts)


def record_line(record):
    """E's first line (§2 Record line): which record the verdicts come from, when it was written and whether it still
    holds; a record of the model's own verify says so."""
    if not record:
        return "Verdicts: none yet (no Check of this physics file)"
    what = "Check · live board, saved sheet and project" if record.get("record") == "live" else "pcbc verify · saved board, sheet and project"
    return f"Verdicts: {what} · {record.get('at') or 'time unknown'} · {RECORD_SAID.get(record.get('fresh'), record.get('fresh'))}"


def changes(old, new):
    """Each check whose status differs between two documents (§4 After a run): key, was, now (pcbc's statuses; None
    where the check is new or gone) and text (`change_text`), worded by the parts of both documents, so a check gone
    with the last statement naming a part still says the part's value."""
    def statuses(doc):
        return {c["key"]: c["status"] for r in (doc or {}).get("requirements", []) for c in r["checks"]}

    a, b = statuses(old), statuses(new)
    parts = {**(old or {}).get("parts", {}), **(new or {}).get("parts", {})}
    out = [{"key": k, "was": a.get(k), "now": b.get(k)} for k in sorted(set(a) | set(b), key=natural) if a.get(k) != b.get(k)]
    for c in out:
        c["text"] = change_text(c, parts)
    return out


def change_text(c, parts):
    """A changed check as the done line and Activity say it, its statement in words (`subject_words`): "Path on SW:
    U1.SW (TPS54202DDCR) → L1.1 (15uH) · current pass → FAIL"."""
    req, hash_, prop = c["key"].rpartition("#")
    what = f"{subject_words(req, parts)} · {prop}" if hash_ else subject_words(c["key"], parts)
    return f"{what} {STATUS_WORD.get(c['was'], 'none') if c['was'] else 'none'} → {STATUS_WORD.get(c['now'], 'none') if c['now'] else 'none'}"


# The tree (§1 C Requirements): nodes keyed by the stable keys, each with its five columns and how each is drawn.
ABSENT_GROUP = ".~"


def _keep_check(c):
    return c["status"] in ("fail", "not_checked") or c["fresh"] in FRESH_SAID


def _keep_input(i):
    return i["state"] in ("owed", "gap") or i["no_source"]


def tree_nodes(doc, show="all", changed=()):
    """The Requirements tree as nodes in display order (§1 C, as the owner asked on 2026-11-29: each row a physical
    requirement, what it requires and what was measured): each statement, by its subject in words, then under it its
    checks, its facts (errors first), its stated inputs (owed and GAP first, then set) and one closed node holding the
    inputs not stated. With `show` "attention", only FAIL, not checked, stale, owed, GAP and no-source items, under
    their statements. A check in `changed` carries the changed marker (§4). A read-only statement's By says
    "read-only": the end of its Requirement cell is the first part a narrow column cuts. Each node: key, parent, kind,
    cols [Requirement, Required, Measured, Status, By], looks, tooltip (pcbc's reason or the field's words, and the
    place in the physics file, which no row shows)."""
    out = []
    for r in doc.get("requirements", []):
        kids = []
        for c in r["checks"]:
            if show == "all" or _keep_check(c):
                label = c["property"] + ("  (changed)" if c["key"] in changed else "")
                kids.append({"key": c["key"], "kind": "check", "cols": [label, *c["cells"], c["word"], c["by_text"]],
                             "looks": [PLAIN, PLAIN, PLAIN, c["look"], PLAIN], "tooltip": c["reason"]})
        if show == "all":
            for f in sorted(r["facts"], key=lambda f: f["severity"] != "error"):
                colour = look("red" if f["severity"] == "error" else "amber")
                kids.append({"key": f["key"], "kind": "fact", "cols": [f["code"], "", "", f["severity"], ""], "looks": [colour, PLAIN, PLAIN, colour, PLAIN], "tooltip": f["message"]})
        stated = [i for i in r["inputs"] if i["state"] != "absent"]
        for i in sorted(stated, key=lambda i: i["state"] not in ("owed", "gap")):
            if show == "all" or _keep_input(i):
                value, state_word = (i["word"], "") if i["state"] == "set" else ("", i["word"])
                words = "; ".join(x for x in (i["doc"], i["reason"], i["read_only"] and f"read-only: {i['read_only']}") if x)
                kids.append({"key": i["key"], "kind": "input", "cols": [i["name"], value, "", state_word, i["by"]],
                             "looks": [PLAIN, i["looks"][0], PLAIN, i["looks"][0], i["looks"][1]], "tooltip": words})
        absent = [i for i in r["inputs"] if i["state"] == "absent"]
        if absent and show == "all":
            group = r["key"] + ABSENT_GROUP
            kids.append({"key": group, "kind": "absent_group", "cols": [f"{len(absent)} input{'s' if len(absent) != 1 else ''} not stated", "", "", "", ""],
                         "looks": [look("grey")] + [PLAIN] * 4, "tooltip": None})
            for i in absent:
                kids.append({"key": i["key"], "parent": group, "kind": "input", "cols": [i["name"], "", "", "not stated", ""],
                             "looks": [look("grey"), PLAIN, PLAIN, look("grey"), PLAIN], "tooltip": i["doc"]})
        if show != "all" and not kids:
            continue
        where = f"stated at {r['at']}" if r["at"] else ""
        tip = "; ".join(x for x in (where, r["read_only"] and f"read-only: {r['read_only']}") if x)
        by = "" if r["editable"] else "read-only"
        out.append({"key": r["key"], "parent": None, "kind": "statement", "cols": [r["subject"], "", "", r["rollup"], by],
                    "looks": [PLAIN, PLAIN, PLAIN, r["look"], PLAIN], "tooltip": tip})
        for k in kids:
            k.setdefault("parent", r["key"])
            out.append(k)
    return out


def tree_diff(old, new):
    """What turns the tree `old` into `new` (lists of `tree_nodes`) without clearing it, as the native control is told
    (§6: ItemDeleted, ItemAdded, ItemChanged, never Cleared): `deleted` (key, parent), children before their parent;
    `added` (key, parent), parents before their children, in display order; `changed`, keys whose columns or looks
    differ. A node that moved (another parent, or another place among its siblings) is deleted and added again."""
    a = {n["key"]: n for n in old}
    b = {n["key"]: n for n in new}
    # A node that gains its first child or loses its last is added again: the native tree is told whether a node has
    # children once, when it is added.
    kids_a, kids_b = {n["parent"] for n in old}, {n["parent"] for n in new}
    moved = {k for k in a.keys() & b.keys() if a[k]["parent"] != b[k]["parent"] or (k in kids_a) != (k in kids_b)}

    def order(nodes, keys):
        by = {}
        for n in nodes:
            if n["key"] in keys:
                by.setdefault(n["parent"], []).append(n["key"])
        return by

    common = (a.keys() & b.keys()) - moved
    before, after = order(old, common), order(new, common)
    for parent, seq in after.items():
        if before.get(parent) != seq:
            # The longest run kept in order stays; the rest move.
            was = before.get(parent, [])
            keep = _kept_in_order(was, seq)
            moved.update(k for k in seq if k not in keep)
    gone = set(a) - set(b) | moved
    # A node goes with its parent: children of a node deleted are deleted first, and added again after it.
    grew = True
    while grew:
        grew = False
        for k, n in a.items():
            if k not in gone and n["parent"] in gone:
                gone.add(k)
                grew = True

    def depth(k):
        d, p = 0, a[k]["parent"]
        while p is not None:
            d, p = d + 1, a[p]["parent"]
        return d

    deleted = sorted(((k, a[k]["parent"]) for k in gone if k in a), key=lambda x: -depth(x[0]))
    added = [(n["key"], n["parent"]) for n in new if n["key"] not in a or n["key"] in gone]
    changed = [n["key"] for n in new if n["key"] in a and n["key"] not in gone and (n["cols"], n["looks"]) != (a[n["key"]]["cols"], a[n["key"]]["looks"])]
    return {"deleted": deleted, "added": added, "changed": changed}


def _kept_in_order(was, now):
    """The longest subsequence of `now` that keeps the order of `was` (both lists of the same keys)."""
    at = {k: i for i, k in enumerate(was)}
    seq = [at[k] for k in now]
    # Longest increasing subsequence, patience sort.
    tails, prev, idx = [], [None] * len(seq), []


    for i, x in enumerate(seq):
        j = bisect.bisect_left(tails, x)
        if j == len(tails):
            tails.append(x)
            idx.append(i)
        else:
            tails[j] = x
            idx[j] = i
        prev[i] = idx[j - 1] if j else None
    out, i = [], idx[-1] if idx else None
    while i is not None:
        out.append(now[i])
        i = prev[i]
    return set(out)


ERRORS_SHOWN = 3


def waiting(question):
    """The attention list's row for a question the owner has not answered (docs/window-redesign.md §1 B), as `banners`'s
    triples: the detail pane follows the selection, so another row hides the question; this row stays until
    the answer, and its Review brings the question back."""
    if question is None:
        return []
    said = {
        "sync": "Sync waiting: its changes to KiCad's open project need your Apply or Discard",
        "remove": f"Remove waiting: a request's removal of {question.get('subject')} needs your Remove or Keep",
    }[question["kind"]]
    return [(f"{question['kind']}.waiting", said, "review")]


def banners(show, editor, sheet_modified):
    """The attention list (§34.3.3, docs/window-redesign.md §1 B), each (key, text, the action its button runs or
    None): the physics file's errors no row can show (a file that does not parse), the first `ERRORS_SHOWN` and how
    many more, whose Show all lists them in the detail pane, so the list never crowds out the rows; KiCad's rules
    absent, stale or open; the circuit changed or unrecorded; scope names the saved sheet does not hold; the sheet's
    unsaved edits, which pcbc does not read (a Check judges the live board, so the board has none); verdicts of another
    physics file."""
    unbound = show.get("unbound", [])
    out = [(f"file.error.{i}", f"The physics file has an error: {fact_line(f)}", None) for i, f in enumerate(unbound[:ERRORS_SHOWN])]
    if len(unbound) > ERRORS_SHOWN:
        out.append(("file.errors.more", f"and {len(unbound) - ERRORS_SHOWN} more error(s) in the physics file: Show all", "errors"))
    rules = (show.get("kicad_rules") or {}).get("state")
    if rules == "absent":
        out.append(("rules.absent", "KiCad has no pcbc rules yet", "sync"))
    elif rules == "stale":
        out.append(("rules.stale", "KiCad's rules are stale", "sync"))
    elif rules == "open":
        out.append(("rules.open", "KiCad's rules file holds a pcbc block with no end line (rules.block_open): pcbc writes no rules until it has one", None))
    record = (show.get("circuit") or {}).get("record")
    if record == "changed":
        out.append(("circuit.changed", "The circuit changed", "accept"))
    elif record == "absent":
        out.append(("circuit.absent", "The physics file holds no record of the circuit", "accept"))
    absent = (show.get("scope") or {}).get("absent") or {}
    names = absent.get("nets", []) + absent.get("parts", []) + absent.get("pads", [])
    if names:
        if editor == "sch":
            out.append(("scope.absent", f"unsaved schematic change: {', '.join(names)} not in the saved sheet", None))
        else:
            out.append(("scope.absent", f"not in the saved sheet's circuit: {', '.join(names)}", None))
    if sheet_modified:
        out.append(("sheet.unsaved", "unsaved schematic edits: pcbc reads the saved sheet and project", None))
    verdicts = show.get("verdicts") or {}
    if verdicts.get("stale"):
        out.append(("verdicts.stale", "the verdicts judged another physics file", "check"))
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


def request_text(request):
    """A request in the one format (docs/window-redesign.md §5, `pcbc.window.request/1`), as a pressed action and an
    agent both write it."""
    return json.dumps({"schema": REQUEST_SCHEMA, **request}, sort_keys=True) + "\n"


def _text(r, name, why, optional=False):
    v = r.get(name)
    if v is None and optional:
        return None
    if not isinstance(v, str) or not v.strip():
        why.append(f"{name} must be a non-empty string")
        return None
    return v


def read_request(text, fallback_id):
    """A request file read (§5): (the request, None), or (None, why it cannot be read), so the window answers every
    request it cannot read as refused, with the reason. A request with no id is answered under `fallback_id` (its
    file's name)."""
    try:
        r = json.loads(text)
    except ValueError as e:
        return {"id": fallback_id}, f"not JSON: {e}"
    if not isinstance(r, dict):
        return {"id": fallback_id}, "not a JSON object"
    rid = r.get("id") if isinstance(r.get("id"), str) and r.get("id").strip() else fallback_id
    if r.get("schema") != REQUEST_SCHEMA:
        return {"id": rid}, f"schema is {r.get('schema')!r}, not {REQUEST_SCHEMA}"
    action = r.get("action")
    if action not in ACCEPTS:
        return {"id": rid}, f"action {action!r} is none of {', '.join(ACCEPTS)}"
    out, why = {"id": rid, "action": action}, []
    if action == "window":
        if r.get("editor") not in EDITORS:
            why.append(f"editor must be one of {', '.join(EDITORS)}")
        scope = r.get("scope") if isinstance(r.get("scope"), dict) else {}
        full = empty_scope()
        for k in full:
            if k in scope:
                full[k] = scope[k]
        out.update(editor=r.get("editor"), scope=full)
    elif action == "select":
        out["key"] = _text(r, "key", why)
        tab = r.get("tab")
        if tab is not None and tab not in TABS:
            why.append(f"tab must be one of {', '.join(TABS)}")
        out["tab"] = tab
    elif action == "jump":
        out["key"] = _text(r, "key", why)
    elif action == "set":
        out.update(key=_text(r, "key", why), value=_text(r, "value", why), cite=_text(r, "cite", why, optional=True) or "", expect=_text(r, "expect", why))
    elif action == "add":
        out.update(statement=_text(r, "statement", why), source=_text(r, "source", why), expect=_text(r, "expect", why))
        positionals = r.get("positionals", [])
        if not isinstance(positionals, list) or not all(isinstance(p, str) for p in positionals):
            why.append("positionals must be a list of strings")
        fields = r.get("fields", {})
        if isinstance(fields, dict) and all(isinstance(v, str) for v in fields.values()):
            fields = list(fields.items())
        elif not (isinstance(fields, list) and all(isinstance(p, list) and len(p) == 2 and all(isinstance(x, str) for x in p) for p in fields)):
            why.append("fields must map each field's name to its Starlark text")
            fields = []
        out.update(positionals=positionals if isinstance(positionals, list) else [], fields=[tuple(p) for p in fields])
    elif action == "remove":
        out.update(key=_text(r, "key", why), expect=_text(r, "expect", why))
    if why:
        return out, "; ".join(why)
    return out, None


RESPONSE_STATES = ("queued", "running", "done", "refused", "awaiting_owner", "declined", "superseded", "cancelled")


def response_doc(rid, state, said, facts=(), state_seq=None):
    """A request's answer (§5), rewritten at each transition."""
    assert state in RESPONSE_STATES, state
    return {"id": rid, "state": state, "said": said, "facts": list(facts), "state_seq": state_seq}


def offers_doc(offers):
    return [{"statement": k, "positionals": p} for k, p in offers]


def attention_doc(items):
    return [{"key": k, "text": t, "action": a} for k, t, a in items]


def state_doc(raw):
    """The window's one document, `pcbc.window.state/1` (docs/window-redesign.md §5): what the window draws and what
    `.pcbc/window/state.json` holds, built from `raw`: seq, pid, project, editor, scope, ui (tab, selected, filter,
    page), show (`spec show`'s document or None), gaps (`gap_fields`), record (the verify record spec show names, or
    None) and record_at (its time), live_sha (the live board's sha, or None while unread), attention (`waiting`'s and
    `banners`'s triples), offers, busy, question, last, activity. Its `parts` are spec show's: every part the physics file names,
    by reference, with its KiCad value and description, by which every requirement and every finding's requirement is
    said in words (`subject_words`)."""
    show = raw.get("show") or {}
    verdicts = show.get("verdicts")
    fresh = freshness(verdicts, raw.get("live_sha"), raw.get("saved_board"))
    reqs = requirements(show, raw.get("gaps") or set(), raw.get("record"), fresh)
    finds = findings(raw.get("record"))
    by_check = {}
    for f in finds:
        f["subject"] = subject_words(f["req"], show.get("parts") or {}) if f.get("req") else None
        if f.get("req") and f.get("property"):
            by_check.setdefault(f"{f['req']}#{f['property']}", []).append(f["key"])
    for r in reqs:
        for c in r["checks"]:
            c["findings"] = by_check.get(c["key"], [])
    scope = raw.get("scope") or empty_scope()
    return {
        "schema": STATE_SCHEMA,
        "seq": raw.get("seq", 0),
        "pid": raw.get("pid"),
        "project": raw.get("project"),
        "closure": (show.get("closure") or {}).get("sha"),
        "editor": raw.get("editor", "pcb"),
        "scope": {"nets": scope["nets"], "pads": scope["pads"], "parts": scope["parts"], "text": scope_line(scope)},
        "ui": raw.get("ui") or {"tab": "requirements", "selected": None, "filter": "all", "page": None},
        "record": None if not verdicts else {"file": verdicts.get("file"), "at": raw.get("record_at"), "fresh": fresh, "record": verdicts.get("record")},
        "counts": counts(reqs, raw.get("record")),
        "attention": attention_doc(raw.get("attention") or []),
        "file_errors": [fact_line(f) for f in show.get("unbound", [])],
        "parts": show.get("parts") or {},
        "requirements": reqs,
        "findings": finds,
        "offers": offers_doc(raw.get("offers") or []),
        "busy": raw.get("busy"),
        "question": raw.get("question"),
        "last": raw.get("last"),
        "activity": list(raw.get("activity") or []),
        "accepts": list(ACCEPTS),
    }


def find(doc, key):
    """What a stable key names in a document: ("statement" | "check" | "input" | "fact" | "finding", the entry,
    its statement or None), or (None, None, None)."""
    for r in doc.get("requirements", []):
        if r["key"] == key:
            return "statement", r, r
        for kind, items in (("check", r["checks"]), ("input", r["inputs"]), ("fact", r["facts"])):
            for x in items:
                if x["key"] == key:
                    return kind, x, r
    for f in doc.get("findings", []):
        if f["key"] == key:
            return "finding", f, None
    return None, None, None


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

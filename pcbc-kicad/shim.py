# SPDX-License-Identifier: GPL-3.0-or-later
"""Every decision the plugin makes, as pure functions on plain values (docs/rust-architecture.md §34.5-§34.7): which
project and board KiCad has open, the pcbc commands each action runs, pcbc's records and KiCad's DRC markers as the
rows the owner reads, what a live Sync pushes and the list he approves first, and the words for every refusal.
Standard library only, so every test of a decision runs with no KiCad; `actions.py` makes the API calls and
`flows.py` puts the two together."""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
IDENTIFIER = "org.pcbc.physics"
KICAD_CLI = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"
# Where the plugin keeps its files in the project, relative to its directory (§34.6).
LIVE_DIR = ".pcbc/live"
RECORD_DIR = ".pcbc/verify/live"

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
    project = d.get("project", {})
    path = (project.get("path") or "").rstrip("/")
    if not path:
        raise Stop(f"KiCad names no project directory for {d['board_filename']}")
    stem = os.path.splitext(os.path.basename(d["board_filename"]))[0]
    return path, stem, d["board_filename"]


def live_board(stem):
    """Where Verify physics writes KiCad's live board, relative to the project's directory."""
    return f"{LIVE_DIR}/{stem}.kicad_pcb"


# The pcbc commands.


def verify_live(pcbc, project, stem):
    """Verify physics: fast verify of the live board, the project, rules and circuit the saved files' (§34.6 step 3)."""
    return [pcbc, "verify", project, "--board", live_board(stem), "--fast", "--record-dir", RECORD_DIR, "--json"]


def full_check(pcbc, project):
    """Full check: full verify of the saved project, its record beside the live one (§34.6)."""
    return [pcbc, "verify", project, "--record-dir", RECORD_DIR, "--json"]


def compile_rules(pcbc, project):
    """Sync rules' first step: the rules written (§34.5)."""
    return [pcbc, "compile", project, "--write-rules", "--json"]


def pcbc_env(env):
    """The environment pcbc runs in: KiCad's, with the pinned kicad-cli named, since a KiCad started from the Finder
    passes launchd's PATH (§34.3.1)."""
    out = dict(env)
    out["PCBC_KICAD_CLI"] = KICAD_CLI
    return out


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


def drc_not_run(status, message):
    """Why KiCad's DRC task did not run, from its refusal (§34.1, §34.6 step 4): routing, a DRC already running, or
    KiCad's own words."""
    if "already in progress" in message or "already running" in message:
        return "KiCad DRC not run: a DRC is already running"
    if status == "AS_BUSY":
        return "KiCad DRC not run: finish the route"
    return f"KiCad DRC not run: {status} {message}".strip()


def drc_failed(state, message):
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


def _key(write, prefix):
    k = write["key"]
    if k.startswith(prefix + "[") and k.endswith("]"):
        return k[len(prefix) + 1:-1]
    if k.startswith(prefix + "/"):
        return k[len(prefix) + 1:]
    return None


def _live_severity(live, error_type):
    for s in live.get("severities") or []:
        if s.get("rule_type", "DRCET_UNKNOWN") == error_type:
            return RS_WORD.get(s.get("severity"))
    return None


def _live_class(c):
    """A class as `GetNetClasses` gives it, as (priority, track width in nm)."""
    width = ((c.get("board") or {}).get("track_width") or {}).get("value_nm")
    return c.get("priority"), int(width) if width is not None else None


def sync_plan(compile_doc, live, classes=None, patterns=None):
    """What a live Sync pushes (§34.5 step 2), from compile's `project_writes` against what KiCad holds now: the board
    rules (`GetBoardDesignRules` as JSON), the classes by name (`GetNetClasses`) and the patterns by text
    (`GetNetClassAssignments`). compile compared the project file, and KiCad may hold an unsaved push, so only what
    would change goes in: each `pcbc:*` class and pattern KiCad does not hold as compiled (a class no longer compiled
    loses its pattern; the API's merge cannot delete a class, so it stays, governing no net, until compile writes the
    project file with KiCad closed); each minimum and severity compile raised, where KiCad's value is laxer; and the
    list the owner approves."""
    classes = classes or {}
    patterns = patterns or {}
    plan = {"classes": [], "patterns": [], "minimums": {}, "severities": {}, "lines": [], "kept": []}
    for w in compile_doc.get("project_writes", []):
        name = _key(w, "/net_settings/classes")
        if name is not None:
            new = w.get("new")
            if new is None:
                plan["kept"].append(f"net class {name} is no longer compiled: its pattern is removed, and the class stays defined until compile writes the project file with KiCad closed")
                continue
            width = _nm(new["track_width"])
            if name in classes and _live_class(classes[name]) == (int(new["priority"]), width):
                continue
            plan["classes"].append({"name": name, "priority": int(new["priority"]), "track_width_nm": width})
            plan["lines"].append(f"net class {name}: track width {_mm(width)}, priority {int(new['priority'])}")
            continue
        text = _key(w, "/net_settings/netclass_patterns")
        if text is not None:
            new = w.get("new")
            netclass = new["netclass"] if new else ""
            if patterns.get(text, "") == netclass:
                continue
            plan["patterns"].append({"pattern": text, "netclass": netclass})
            plan["lines"].append(f"pattern {text} -> {netclass}" if netclass else f"pattern {text} removed")
            continue
        key = _key(w, "/board/design_settings/rules")
        if key is not None:
            field = MINIMUM_FIELDS.get(key)
            if field is None:
                plan["kept"].append(f"minimum {key}: KiCad's API names no field for it")
                continue
            held = (live.get("constraints") or {}).get(field)
            if key in COUNTS:
                want, have, shown = int(w["new"]), int(held or 0), str
            else:
                want, have, shown = _nm(w["new"]), int((held or {}).get("value_nm", 0)), _mm
            if have < want:
                plan["minimums"][field] = want
                plan["lines"].append(f"Board Setup minimum {key}: {shown(have)} -> {shown(want)}")
            continue
        key = _key(w, "/board/design_settings/rule_severities")
        if key is not None:
            error_type = SEVERITY_TYPES.get(key)
            if error_type is None:
                plan["kept"].append(f"severity of {key}: KiCad's API names no check for it")
                continue
            have = _live_severity(live, error_type)
            want = w["new"]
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


APPLY_WARNING = "These change Board Setup in KiCad's open project; Ctrl+Z does not undo them. KiCad writes them at its next project save."


def sync_list(plan):
    """What the owner reads before Apply: each change, then what is left as it is and why, then the warning."""
    lines = list(plan["lines"])
    lines.extend(f"not pushed: {k}" for k in plan["kept"])
    if plan["lines"]:
        lines.append(APPLY_WARNING)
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

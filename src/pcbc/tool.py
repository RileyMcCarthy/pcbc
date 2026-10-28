"""`pcbc tool`: the router as a call, the AI as the driver (`docs/ai-tools.md`).

Every call is `pcbc tool <cmd> <board.py> ...` and prints one JSON document. A refusal exits 1 with
`{"ok": false, "facts": [...]}`; every fact says what, where and under which line, and never proposes an
edit (`docs/direction.md` §7b).

The session is a saved file under `layout/<name>/tool/` (no process): `session.pkl` holds the placement
the router reads and every session piece with its handle; `session.json` the shas it was made from;
`journal.jsonl` one line per call. Nothing a build reads is written here, and the build never opens this
directory. The tool's one lasting output is `layout.core.py` lines, written only by `commit`; the next
`pcbc build` is the judge.

Handles: `g<line>` is a line of the gen file the session shows (the last build's at `open`, the last
`preview`'s after one): copper the build generates. `t<n>.<k>` is piece k of tool call n (`t<n>` the whole
call): the AI's locks, which `commit` writes. `c<line>` is a `layout.core.py` line, `r<n>.<k>` a reserved
via spot. A link is `NET:A->B`; `NET` is every open link of the net; `NET#k` the k-th open link `state`
lists for it.

The session shows what the build will make (trial 2: c3_usb's build laid a GND tap the session had ripped,
then moved a USB_DP leg around it). Its board is `layout.core.py` with every lock written as `commit` would
write it, plus the generated copper of the build of exactly that file: `preview` runs the build's own route
stage (`layout_job`: placement, the patterns, the router, relax, prune, merge, the adoption passes, the
outline fit) in process and shows its gen; `commit` writes only the file a current preview was made of.

Every search is the build's own (`route_native.link_physics`, `_link`, `link_pieces`, `link_failure`),
so the batch and the tool cannot drift apart. Options only narrow a link's physics, never loosen it.

`draw` (`tool_draw.py`) is the router the AI uses: its points snapped onto the grid rules as a guide, each move a
fact, the copper judged as `route`'s is. A session records the build switches it was opened with (`--router off`,
`--patterns off`: the router trial's arm B, `route_native.build_switches`) and runs every build it makes with them
(`switch_env`). The journal records each call's wall and CPU time and the session's tokens (`PCBC_TOOL_TOKENS`).
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import json
import math
import os
import pickle
import re
import resource
import sys
import time
from contextlib import contextmanager
from dataclasses import dataclass, field, replace
from pathlib import Path

from .tool_spice import UNSOLVED

TOOL_DIR = "tool"
BUDGET = 50_000
"""The tool's default cap on a search's node expansions (the batch's is `route_cost.BUDGET`, 200,000)."""
VERSION = 6
RESERVE_KEEPOUT = {"tracks": "not_allowed", "vias": "not_allowed", "pads": "allowed", "copperpour": "allowed", "footprints": "allowed"}
"""A reserved via spot's rule area: no track and no via of any net inside it (a pour may fill it)."""


class Refused(Exception):
    """A call the tool refuses: its facts."""

    def __init__(self, facts):
        super().__init__("; ".join(facts))
        self.facts = list(facts)


# --- the session ------------------------------------------------------------------------------------


@dataclass
class Entry:
    """One session piece: its handle, where it came from ("g" generated: a line of the gen file the session
    shows; "t" the AI's lock: a tool call laid it or `lock` took it), the piece."""

    h: str
    origin: str
    piece: object
    call: int = 0
    link: str = ""  # the link spec a tool call laid it for
    obj: object = None  # a "g" piece's gen object, emitted as the build wrote it
    ident: str = ""  # the id its committed line carried (`uncommit`): written again while the piece is `ident_piece`
    ident_piece: object = None


@dataclass
class State:
    board: str
    name: str
    source: str  # "gen" | "core"
    job: object
    feet: tuple
    poses: list
    base_text: str
    rest_cu: list  # copper the session never routes: pours, rule areas (gen's, or the placement's and plane pours)
    rest_gr: list  # drawings: gen's (no role groups), or the placement's and its marks
    entries: list = field(default_factory=list)
    calls: int = 0
    open0: dict = field(default_factory=dict)
    touched: set = field(default_factory=set)  # nets a tool call routed or ripped
    moved: dict = field(default_factory=dict)  # ref -> the overlay's Place() text
    last: dict = field(default_factory=dict)  # the last failure's or blockers' items, for `show`
    notes: list = field(default_factory=list)
    placement: object = None  # the placement the session routes on (`place_native.Placement`, its emit base built)
    gen_groups: list = field(default_factory=list)  # the gen file's role groups (`pcbc:<reason>:<owner>`)
    gen_file: str = ""  # the gen file the "g" pieces are lines of
    reserves: list = field(default_factory=list)  # reserved via spots: {h, net, at, size, clearance, layers, pts, call}
    preview: dict = field(default_factory=dict)  # {fp, source, ...}: what the shown generated copper is the build of
    staged: list = field(default_factory=list)  # layout.core.py lines `uncommit` took back: the next commit removes them
    omits: list = field(default_factory=list)  # absence locks: {h, pattern, owner, net, call, at}: `Omit()` lines commit writes
    baseline: dict = field(default_factory=dict)  # `verdict_profile` of the build of layout.core.py as it is on disk, and its sha
    verdict: dict = field(default_factory=dict)  # the last `commit_verdict`, keyed by what it judged (the board shown, the baseline)
    switches: dict = field(default_factory=dict)  # the build switches every build of the session runs with: {"router": "on"|"off", "patterns": ...}
    version: int = VERSION


def session_dir(board: Path) -> Path:
    from .project import layout_dir

    return layout_dir(Path(board).resolve()) / TOOL_DIR


def _sha_text(s: str) -> str:
    return hashlib.sha256(s.encode()).hexdigest()


def _sha(path: Path) -> str | None:
    p = Path(path)
    return hashlib.sha256(p.read_bytes()).hexdigest() if p.exists() else None


def _overlay(board: Path) -> Path:
    return session_dir(board) / "overlay" / "layout.core.py"


def _inputs_now(board: Path, design) -> dict:
    """Every input the build stamps that a session can drift from (`build._inputs`): board.py, layout.core.py, the
    part files, the modules board.py imports, every file loading board.py opened (`reads`: a data file it reads), every
    file loading layout.core.py opened but the core file itself (`core_reads`: a helper it imports or a file it opens;
    the core and the session's overlay are `core`'s), and pcbc's own code (`trace.code_sha`, the build's `traced`).
    r5b refute: a file board.py reads changed and no call was refused, so the session judged a commit against a
    baseline of the old file and wrote one worse than the build of the file as it is."""
    from .build import _inputs
    from .trace import code_sha

    got = _inputs(board, design)
    root = Path(board).resolve().parent
    own = {str((root / "layout.core.py").resolve()), str(_overlay(board).resolve())}
    helpers = {k: v for k, v in got["core_reads"].items() if str((Path(k) if Path(k).is_absolute() else root / k).resolve()) not in own}
    return {**{k: got[k] for k in ("board", "core", "parts", "modules", "reads")}, "core_reads": helpers, "code": code_sha()}


def _read_drift(board: Path, was: dict) -> list[str]:
    """The facts for every file the session's record says loading board.py or layout.core.py opened whose bytes are not
    the recorded ones (re-hashed as `build._load_drift` re-hashes a stamp's: a module Python has cached is not opened
    twice in one process, so the sets are not compared)."""
    from .trace import sha as trace_sha

    root = Path(board).resolve().parent

    def at(name: str) -> Path:
        return (Path(name) if Path(name).is_absolute() else root / name).resolve()

    # board.py, the part files and the modules have their own facts (`_ctx`)
    said = {Path(board).resolve(), *(at(n) for key in ("parts", "modules") for n in (was.get(key) or {}))}
    facts = []
    for key, what in (("reads", Path(board).name), ("core_reads", "layout.core.py")):
        rec = was.get(key)
        if not isinstance(rec, dict):
            facts.append(f"the session has no record of the files loading {what} opened: it was opened by an older pcbc")
            continue
        for name, sha_was in sorted(rec.items()):
            path = at(name)
            if path in said:
                continue
            if trace_sha(str(path)) != sha_was:
                facts.append(f"{name} changed since `pcbc tool open` (a file loading {what} opened; {'deleted' if not path.exists() else 'edited'}); the session's placement and facts are of the old file")
    return facts


def _load_design(board: Path, overlay: bool = True):
    from .language import load_board

    ov = _overlay(board)
    return load_board(board, core_path=ov if (overlay and ov.exists()) else None)


def _gen_file(board: Path) -> Path:
    from .project import layout_dir

    return layout_dir(Path(board).resolve()) / "routed" / "layout.gen.py"


def _line_of(where: str) -> str:
    return where.rsplit(":", 1)[-1] if where and ":" in where else ""


@dataclass
class Ctx:
    """One call's live state: the design (board.py + layout.core.py or the overlay), the session, the
    core copper, the scene and every scene item's handle."""

    board: Path
    design: object
    st: State
    core_cu: list
    core_gr: list
    scene: object
    handles: dict  # scene item id -> handle
    core_tracks: list
    wall0: float
    cache: dict = field(default_factory=dict)  # candidate core text -> its loaded objects (`candidate_core`)
    base: str | None = None  # a variant's layout.core.py text in place of the session's (`_variant_ctx`)


def _core(design, board: Path, st: State):
    from .layout_emit import stamp
    from .layout_job import load_core

    raw, gr = load_core(design, board, None, name=st.name)
    core_cu = stamp(design, raw, outline=st.job.outline) if raw else []
    return core_cu, gr


def _scene(design, st: State, core_cu, entries=None):
    """The session's scene: the parts (`build_scene`), the core copper (and its rule areas as walls), the
    session pieces, and the zone rules of the core pours and the plane pours, as the build's router sees them."""
    from .route_native import _core_keepouts, _core_piece, plane_pours, zone_rules_of
    from .route_scene import build_scene

    job = st.job
    sc = build_scene(design, job, job.constraints, st.feet)
    handles: dict[int, str] = {}
    core_pieces = [(c, p) for c in core_cu for p in _core_piece(c)]
    added = sc.add(sc.item_of(p) for _c, p in core_pieces)
    core_tracks = []
    for (c, p), it in zip(core_pieces, added):
        handles[it.id] = "c" + _line_of(c.where or "")
        if p.kind in ("seg", "via"):
            core_tracks.append((p, it))
    walls = _core_keepouts(core_cu, sc)
    if walls:
        for it in sc.add(walls):
            handles[it.id] = "c" + _line_of(str(it.owner).split(" ")[0])
    ents = st.entries if entries is None else entries
    for e, it in zip(ents, sc.add(sc.item_of(e.piece) for e in ents)):
        handles[it.id] = e.h
    if st.reserves:
        for r, it in zip(st.reserves, sc.add(_reserve_item(r, sc) for r in st.reserves)):
            handles[it.id] = r["h"]
    sc.zone_rules = tuple(sc.zone_rules) + zone_rules_of([c for c in core_cu if c.kind == "pour"]) + zone_rules_of(plane_pours(design, job, st.name))
    return sc, handles, core_tracks


def _save(board: Path, st: State, extra: dict | None = None) -> None:
    d = session_dir(board)
    d.mkdir(parents=True, exist_ok=True)
    (d / "session.pkl").write_bytes(pickle.dumps(st, protocol=5))
    if extra is not None:
        (d / "session.json").write_text(json.dumps(extra, indent=1, sort_keys=True) + "\n")


def _stamp_doc(board: Path) -> dict:
    p = session_dir(board) / "session.json"
    return json.loads(p.read_text()) if p.exists() else {}


def _ctx(board: Path) -> Ctx:
    """Load the session, refusing any drift of its sources (naming the file)."""
    t0 = time.perf_counter()
    board = Path(board).resolve()
    d = session_dir(board)
    if not (d / "session.pkl").exists():
        raise Refused([f"no tool session for {board.name}: {d}/session.pkl does not exist (run `pcbc tool open {board.name}`)"])
    st: State = pickle.loads((d / "session.pkl").read_bytes())
    if getattr(st, "version", 0) != VERSION:
        raise Refused([f"{d}/session.pkl was written by another version of pcbc tool; run `pcbc tool open` again"])
    doc = _stamp_doc(board)
    design = _load_design(board)
    now = _inputs_now(board, design)
    was = doc.get("inputs") or {}
    facts = []
    if now["board"] != was.get("board"):
        facts.append(f"{board.name} changed since `pcbc tool open` (sha {str(was.get('board'))[:12]} then, {str(now['board'])[:12]} now); the session's placement and facts are of the old file")
    if now["core"] != was.get("core") and now["core"] != doc.get("core_written"):
        facts.append(f"layout.core.py changed since the session last read or wrote it (sha {str(doc.get('core_written') or was.get('core'))[:12]} then, {str(now['core'])[:12]} now)")
    if now["parts"] != was.get("parts") or now["modules"] != was.get("modules"):
        facts.append("a part file or a module board.py imports changed since `pcbc tool open`")
    facts += _read_drift(board, was)
    if now["code"] != was.get("code"):
        facts.append(f"pcbc's own code changed since `pcbc tool open` (code sha {str(was.get('code'))[:12]} then, {now['code'][:12]} now): the session's facts are the old generator's")
    if st.source == "gen" and doc.get("gen") and _sha(_gen_file(board)) != doc.get("gen") and not doc.get("core_written") and (st.preview or {}).get("source") != "preview":
        facts.append(f"layout.gen.py changed since `pcbc tool open` read it as obstacles ({_gen_file(board)})")
    if facts:
        raise Refused(facts + ["run `pcbc tool open` again"])
    core_cu, core_gr = _core(design, board, st)
    sc, handles, core_tracks = _scene(design, st, core_cu)
    return Ctx(board, design, st, core_cu, core_gr, sc, handles, core_tracks, t0)


TOKENS_ENV = "PCBC_TOOL_TOKENS"
"""The session's token counts so far, given by whoever drives the session (the router trial's harness, from the agent's
usage records: `docs/audit-engines.md` §3, cost): a JSON object (`{"input": 12345, "output": 678}`), or `@<path>` of a
file holding one. The journal records it on each call's line as it was when the call ran; pcbc reads nothing else of it."""


def tokens_now() -> dict | None:
    """`TOKENS_ENV` as the journal records it: the object, or `{"unread": <text>, "why": ...}` when it is not one (a
    measurement the call cannot read is said on its line, never a refused call); None when it is not set."""
    raw = os.environ.get(TOKENS_ENV)
    if raw is None or not raw.strip():
        return None
    text = raw.strip()
    try:
        if text.startswith("@"):
            text = Path(text[1:]).read_text()
        got = json.loads(text)
    except (OSError, ValueError) as exc:
        return {"unread": raw[:200], "why": f"{type(exc).__name__}: {exc}"[:200]}
    return got if isinstance(got, dict) else {"unread": raw[:200], "why": "not a JSON object"}


def _cpu_children() -> float:
    ru = resource.getrusage(resource.RUSAGE_CHILDREN)
    return ru.ru_utime + ru.ru_stime


def _journal(board: Path, n: int, cmd: str, args: list, result: dict, wall: float, cpu: float | None = None, cpu_children: float | None = None, switches: dict | None = None) -> None:
    """One line per call, appended. `open` starts a new session but never empties the journal (trial 1: a
    re-open after the build wiped the record of every call before it): each line names its session by the
    time `open` stamped it. The router trial's cost per call (`docs/audit-engines.md` §3): `wall_s` (the call
    in process), `cpu_s` (this process's CPU) and `cpu_children_s` (the CPU of the programs it ran: kicad-cli,
    ngspice), the session's build switches, and `tokens`, the session's token counts when `PCBC_TOOL_TOKENS`
    gives them (`tokens_now`)."""
    d = session_dir(board)
    d.mkdir(parents=True, exist_ok=True)
    session = _stamp_doc(board).get("opened")
    row = {"session": session, "n": n, "cmd": cmd, "args": args, "ok": result.get("ok"), "wall_s": round(wall, 4), "result": result}
    if cpu is not None:
        row["cpu_s"] = round(cpu, 4)
    if cpu_children is not None:
        row["cpu_children_s"] = round(cpu_children, 4)
    if switches:
        row["switches"] = switches
    tok = tokens_now()
    if tok is not None:
        row["tokens"] = tok
    with (d / "journal.jsonl").open("a") as f:
        f.write(json.dumps(row, default=str, sort_keys=True) + "\n")


# --- the build switches -----------------------------------------------------------------------------

SWITCH_ENV = {"router": "PCBC_ROUTER", "patterns": "PCBC_PATTERNS"}


def remembered_switches(board: Path | None, source: str | None = None) -> tuple[dict, dict]:
    """The switches a re-opened session takes when neither a flag nor the environment names them (round 7: after a
    router-off build, `pcbc tool open B` needed `--router off` again, or the gen was refused as stale). Per switch,
    first the last build's route stamp when the session opens its gen (`--from gen`: the environment the route stage
    read, `traced.env`, so the session runs the builds that made the gen it shows), then the previous session's
    (`session.json`, else `session.pkl`). Returns ({switch: "on"|"off"}, {switch: where it came from}); a switch
    neither knows is absent."""
    from .build import INPUTS, _read_stamp
    from .project import layout_dir

    got: dict = {}
    why: dict = {}
    if board is None:
        return got, why
    board = Path(board).resolve()
    if source == "gen":
        stamp = _read_stamp(layout_dir(board) / INPUTS) or {}
        env = ((stamp.get("traced") or {}).get("env") or {}) if isinstance(stamp.get("traced"), dict) else {}
        for k, var in SWITCH_ENV.items():
            if var in env:
                v = env[var]
                got[k] = "off" if (v is not None and str(v).strip().lower() in ("0", "off", "false", "no")) else "on"
                why[k] = f"the last build's route stamp ({var}={v!r} when the route stage ran)"
    d = session_dir(board)
    prev = (_stamp_doc(board).get("switches") or {}) if (d / "session.json").exists() else {}
    if not prev and (d / "session.pkl").exists():
        try:
            prev = dict(getattr(pickle.loads((d / "session.pkl").read_bytes()), "switches", None) or {})
        except Exception:  # noqa: BLE001 - a session another version wrote remembers nothing; the default holds
            prev = {}
    for k in SWITCH_ENV:
        if k not in got and prev.get(k) in ("on", "off"):
            got[k] = prev[k]
            why[k] = f"the previous session (opened {_stamp_doc(board).get('opened') or 'before'})"
    return got, why


def open_switches(router: str | None = None, patterns: str | None = None, *, board: Path | None = None, source: str | None = None, sources: dict | None = None) -> dict:
    """The build switches a session opened now runs every build with, per switch: `open --router/--patterns`; else
    the environment's when it names one (`PCBC_ROUTER`/`PCBC_PATTERNS`, `route_native.build_switches`); else what a
    re-opened session remembers (`remembered_switches`: the gen's route stamp, then the previous session); else on.
    Recorded in the session, so a later call's environment does not change what its builds are (the router trial: a
    draw-only session is not secretly router-assisted). `sources`, when given, is filled with where each came from."""
    from .route_native import build_switches, switches_doc

    try:
        sw = switches_doc(build_switches())
    except ValueError as exc:
        raise Refused([str(exc)])
    why = {k: (f"the environment ({var}={os.environ[var]!r})" if os.environ.get(var, "").strip() else "the default (on)") for k, var in SWITCH_ENV.items()}
    mem, mem_why = remembered_switches(board, source)
    for k, var in SWITCH_ENV.items():
        if not os.environ.get(var, "").strip() and k in mem:
            sw[k], why[k] = mem[k], mem_why[k]
    if router:
        sw["router"], why["router"] = router, f"--router {router}"
    if patterns:
        sw["patterns"], why["patterns"] = patterns, f"--patterns {patterns}"
    if sources is not None:
        sources.update(why)
    return sw


@contextmanager
def switch_env(sw: dict | None):
    """The session's switches as the environment its builds read (`PCBC_ROUTER=off`; on is unset, as an ordinary
    build's stamp records it), for the block, then the environment as it was."""
    vals = {SWITCH_ENV[k]: (None if v == "on" else "off") for k, v in (sw or {}).items() if k in SWITCH_ENV}
    before = {k: os.environ.get(k) for k in vals}
    for k, v in vals.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    try:
        yield
    finally:
        for k, old in before.items():
            if old is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = old


def _switch_note(ctx) -> dict:
    """A search's result on a session whose builds run a switch off says so (arm B of the router trial bans `route`
    and `blockers` by its prompt, not by code: nothing is forbidden silently, and nothing is hidden)."""
    sw = getattr(ctx.st, "switches", None) or {}
    off = sorted(k for k, v in sw.items() if v == "off")
    if not off:
        return {}
    return {"switches": sw, "switch_note": f"this session's builds run with {', '.join('--' + k + ' off' for k in off)}; this call is pcbc's router search all the same"}


# --- the candidate: layout.core.py as `commit` would write it -----------------------------------------


def _fmt(v: float) -> str:
    return repr(round(float(v), 6))


def piece_line(p, ident: str) -> str:
    if p.kind == "seg":
        return f"Seg({p.net!r}, ({_fmt(p.a[0])}, {_fmt(p.a[1])}), ({_fmt(p.b[0])}, {_fmt(p.b[1])}), layer={p.layer!r}, width={_fmt(p.w)}, locked=True, id={ident!r})"
    return f"Via({p.net!r}, ({_fmt(p.a[0])}, {_fmt(p.a[1])}), size={_fmt(p.w)}, drill={_fmt(p.drill)}, layers={tuple(p.layer)!r}, locked=True, id={ident!r})"


def _safe(net: str) -> str:
    return "".join(ch if ch.isalnum() or ch in "_-" else "_" for ch in net)


def reserve_pts(at, size: float, clearance: float) -> tuple:
    """A reserved via spot's outline: the octagon about `at` that holds the disc of the via (`size`) grown by its
    `clearance`, rounded outward to 0.1 um, so copper outside it is at least `clearance` from the via."""
    r = (size / 2.0 + clearance) / math.cos(math.pi / 8.0) + 1e-4
    return tuple((round(at[0] + r * math.cos(math.pi / 8.0 + k * math.pi / 4.0), 4), round(at[1] + r * math.sin(math.pi / 8.0 + k * math.pi / 4.0), 4)) for k in range(8))


def reserve_line(r: dict, ident: str | None = None) -> str:
    pts = ", ".join(f"({_fmt(x)}, {_fmt(y)})" for x, y in r["pts"])
    ident = ident or f"tool-reserve-{_safe(r['net'])}-{r['h']}"
    return f"Pour(None, layers={tuple(r['layers'])!r}, points=({pts}), keepout={RESERVE_KEEPOUT!r}, name={('tool-reserve-' + r['net'])!r}, id={ident!r})"


def _reserve_item(r: dict, sc):
    from .route_geom import Shape, hull
    from .route_scene import Item

    lays = frozenset(r["layers"]) & frozenset(sc.layers)
    return Item(0, "keepout", "", lays, Shape(hull(tuple(tuple(p) for p in r["pts"])), 0.0), None, None, f"reserved via {r['h']} of {r['net']} at ({r['at'][0]:g},{r['at'][1]:g})", reason="tool")


def _base_core_text(board: Path, staged=()) -> str:
    """`layout.core.py` as the session holds it: the overlay (its moves; the lines `uncommit` staged are blank there,
    so every line keeps its number) with the staged lines removed, which is how the next commit writes them."""
    ov = _overlay(board)
    real = Path(board).parent / "layout.core.py"
    text = ov.read_text() if ov.exists() else (real.read_text() if real.exists() else "")
    if not staged:
        return text
    drop = set(staged)
    return "\n".join(t for i, t in enumerate(text.split("\n"), 1) if i not in drop)


def omit_line(o: dict) -> str:
    at = o.get("at")
    return f"Omit({o['pattern']!r}, {o['owner']!r}" + (f", at=({_fmt(at[0])}, {_fmt(at[1])}))" if at is not None else ")")


def candidate_text(ctx: "Ctx", entries=None, reserves=None) -> tuple[str, list]:
    """`layout.core.py` with the overlay's moves and every lock of the session — each tool piece ("t") as one locked
    `Seg`/`Via` line, each reserved via spot as its rule area — appended as one block: the file `commit` writes, and
    the file `preview` builds. Returns (the text, [(line number, handle, line)])."""
    st = ctx.st
    ents = st.entries if entries is None else entries
    res = st.reserves if reserves is None else reserves
    text = ctx.base if ctx.base is not None else _base_core_text(ctx.board, st.staged)
    mine = [e for e in ents if e.origin == "t"]
    taken = {o.id for o in [*ctx.core_cu, *ctx.core_gr]}
    rows: list[tuple[str, str]] = []
    for net in sorted({e.piece.net for e in mine}):
        for e in (e for e in mine if e.piece.net == net):
            # A line `uncommit` took back and the session did not change is written with the id it had, so its uuid
            # (derived from the id) is the one the board already carries (ai-tools trial 3, node: every round trip
            # gave the same copper new uuids).
            ident = e.ident if (e.ident and e.ident_piece == e.piece and e.ident not in taken) else f"tool-{_safe(net)}-{e.h}"
            k = 1
            while ident in taken:
                k += 1
                ident = f"tool-{_safe(net)}-{e.h}-{k}"
            taken.add(ident)
            rows.append((e.h, piece_line(e.piece, ident)))
    for r in res:
        ident = r.get("ident") if (r.get("ident") and r["ident"] not in taken) else None
        rows.append((r["h"], reserve_line(r, ident)))
        taken.add(ident or "")
    for o in st.omits:
        rows.append((o["h"], omit_line(o)))
    if not rows:
        return text, []
    calls = sorted({e.call for e in mine} | {r.get("call", 0) for r in res} | {o.get("call", 0) for o in st.omits})
    nets = sorted({e.piece.net for e in mine} | {r["net"] for r in res} | {o["net"] for o in st.omits})
    head = f"# pcbc tool commit: {', '.join(nets)} — the session's locks (journal calls {', '.join('t' + str(c) for c in calls) or 'none'})"
    base = text if (text.endswith("\n") or not text) else text + "\n"
    n0 = len(base.split("\n"))  # the blank line, then the head, then the rows
    out = [(n0 + 1 + k + 1, h, line) for k, (h, line) in enumerate(rows)]
    return base + "\n" + head + "\n" + "\n".join(line for _h, line in rows) + "\n", out


def candidate_core(ctx: "Ctx", entries=None, reserves=None):
    """The candidate's core objects, loaded and stamped as the build loads `layout.core.py`: (copper, drawings,
    {line: handle} of the session's lines, the text). Cached per text on the call's context."""
    from .language import load_board
    from .layout_emit import stamp
    from .layout_job import load_core

    text, rows = candidate_text(ctx, entries, reserves)
    got = ctx.cache.get(text)
    if got is not None:
        return got
    d = session_dir(ctx.board) / "candidate"
    d.mkdir(parents=True, exist_ok=True)
    f = d / "layout.core.py"
    if not f.exists() or f.read_text() != text:
        f.write_text(text)
    try:
        design = load_board(ctx.board, core_path=f)
        raw, gr = load_core(design, ctx.board, None, name=ctx.st.name)
        cu = stamp(design, raw, outline=ctx.st.job.outline) if raw else []
    except ValueError as exc:
        raise Refused([f"the session's locks as layout.core.py lines do not load: {exc}"])
    got = (cu, gr, {n: h for n, h, _l in rows}, text)
    ctx.cache[text] = got
    return got


def fingerprint(ctx: "Ctx") -> str:
    """What the session shows: the candidate core text and the generated pieces it keeps. A preview is current while
    this is the one it was made at."""
    text, _rows = candidate_text(ctx)
    gens = ",".join(sorted(e.h for e in ctx.st.entries if e.origin == "g"))
    return _sha_text(text + "\x00" + gens)


def preview_current(ctx: "Ctx") -> bool:
    return bool(ctx.st.preview) and ctx.st.preview.get("fp") == fingerprint(ctx)


def _stale_fact(ctx: "Ctx") -> str:
    src = (ctx.st.preview or {}).get("source")
    if not src:
        return "the session shows no generated copper (opened from core, and no preview since): the build generates copper for every net the locks leave open, and its patterns; `pcbc tool preview` lays it"
    since = "since `open` read the last build's gen" if src == "build" else f"since the preview of call t{ctx.st.preview.get('call')}"
    return f"the generated copper the session shows is not the build of its locks: the locks or the generated pieces changed {since}; `pcbc tool preview` lays what the build lays around them"


def _gen_line(o) -> int:
    w = getattr(o, "where", "") or ""
    tail = w.rsplit(":", 1)[-1] if ":" in w else ""
    return int(tail) if tail.isdigit() else -1


# --- shapes as JSON ---------------------------------------------------------------------------------


def _r(v, n=4):
    return round(float(v), n)


def _pt(p):
    return [_r(p[0]), _r(p[1])]


def piece_doc(p, h: str = "") -> dict:
    if p.kind == "seg":
        d = {"kind": "seg", "layer": p.layer, "a": _pt(p.a), "b": _pt(p.b), "w": _r(p.w), "len": _r(math.dist(p.a, p.b))}
    else:
        d = {"kind": "via", "at": _pt(p.a), "size": _r(p.w), "drill": _r(p.drill or 0.0), "layers": list(p.layer)}
    d["net"] = p.net
    d["reason"] = p.reason
    if p.link:
        d["link"] = p.link
    if h:
        d = {"h": h, **d}
    return d


def _item_doc(ctx: Ctx, it, net: str = "") -> dict:
    from .route_native import _source_of

    h = ctx.handles.get(it.id, "")
    if h.startswith("g"):
        what = "the session's preview of the build" if (ctx.st.preview or {}).get("source") == "preview" else "the last build"
        src = f"layout.gen.py:{h[1:]} ({it.reason or 'copper'}, generated: {what} lays it; {ctx.st.gen_file or 'no gen file'})"
    elif h.startswith("r"):
        src = f"a reserved via spot ({h}, {str(it.owner)})"
    elif h.startswith("t"):
        e = next((e for e in ctx.st.entries if e.h == h), None)
        src = f"tool call {h[1:].split('.')[0]}" + (f" ({e.link})" if e and e.link else "")
    else:
        src = _source_of(ctx.design, it, net)
        h = {"pad": f"pad:{it.owner}", "edge": "edge", "keepout": f"keepout:{str(it.owner).replace('keepout ', '')}", "hole": f"hole:{it.owner}"}.get(it.kind, h)
    return {"h": h or None, "kind": it.kind, "net": it.net or None, "owner": str(it.owner), "layers": sorted(it.layers), "box": [_r(v) for v in it.box()], "source": src}


# --- links ------------------------------------------------------------------------------------------


@dataclass
class NetView:
    net: str
    nc: object
    layers: tuple
    terms: list
    links: list
    find: object
    union: object
    fielded: bool
    station_paths: dict


def _net_view(ctx: Ctx, net: str) -> NetView:
    from .route_cost import net_cost
    from .route_native import net_links, route_layers

    cs = ctx.st.job.constraints
    nc = net_cost(cs, net)
    layers = route_layers(ctx.scene, nc)
    terms, links, (find, union) = net_links(ctx.design, ctx.scene, net, ctx.core_tracks, cs)
    fielded = bool(hasattr(cs, "fielded") and cs.fielded(net))
    from .route_native import station_paths_of

    station_paths = station_paths_of(cs, net, terms) if fielded else {}
    return NetView(net, nc, layers, terms, links, find, union, fielded, station_paths)


def _bridges(v: NetView, find, i: int, j: int) -> bool:
    """`route_native.bridges`: would an off-path link join two components holding stations of one path?"""
    from .route_native import bridges

    return bridges(v.station_paths, find, i, j)


def open_list(v: NetView) -> list[tuple[int, int, object]]:
    """The links the batch would lay on this net now, in its order (`route_native.open_link_order`, which a build with
    the router off states as open): every declared path link first, then Kruskal, skipping a pair already joined (by
    copper or by an earlier link of this list) and an off-path link that would bridge two stations of one path."""
    from .route_native import open_link_order

    return open_link_order(len(v.terms), v.links, v.find, v.station_paths)


def _spec(v: NetView, i: int, j: int) -> str:
    return f"{v.net}:{v.terms[i].owner}->{v.terms[j].owner}"


def _match(t, name: str) -> bool:
    return t.owner == name or t.owner.split("@")[0] == name


def resolve_links(ctx: Ctx, spec: str) -> tuple[NetView, list[tuple[int, int, object]]]:
    """`NET:A->B`, `NET` or `NET#k` -> the net's view and the links it names (each open)."""
    if ":" in spec:
        net, rest = spec.split(":", 1)
        if "->" not in rest:
            raise Refused([f"{spec!r}: a link is NET:A->B"])
        a, b = (x.strip() for x in rest.split("->", 1))
    else:
        net, a, b = spec, None, None
    k = None
    if a is None and "#" in net:
        net, ks = net.split("#", 1)
        k = int(ks)
    nets = {it.net for it in ctx.scene.items if it.kind == "pad" and it.net}
    if net not in nets:
        raise Refused([f"{net!r} is not a net with a pad on this board"])
    v = _net_view(ctx, net)
    ol = open_list(v)
    if a is None:
        if k is None:
            return v, ol
        if not 1 <= k <= len(ol):
            raise Refused([f"{net}#{k}: {net} has {len(ol)} open link(s) (`pcbc tool state`)"])
        return v, [ol[k - 1]]
    ia = [x for x, t in enumerate(v.terms) if _match(t, a)]
    ib = [x for x, t in enumerate(v.terms) if _match(t, b)]
    if not ia or not ib:
        missing = a if not ia else b
        raise Refused([f"{missing!r} is not a terminal of {net} (its terminals: {', '.join(t.owner for t in v.terms[:24])})"])
    for i, j, lk in ol:
        if (i in ia and j in ib) or (i in ib and j in ia):
            return v, [(i, j, lk)] if i in ia else [(j, i, lk)]
    i, j = ia[0], ib[0]
    if v.find(i) == v.find(j):
        raise Refused([f"{spec}: {a} and {b} are already joined by {net}'s copper"])
    lk = None
    cs = ctx.st.job.constraints
    if hasattr(cs, "link"):
        lk = cs.link(net, v.terms[i].owner, v.terms[j].owner)
    if lk is None and _bridges(v, v.find, i, j):
        raise Refused([f"{spec}: an off-path link may not join two components that hold stations of one Path (docs/net-path-physics.md §4.2); the path's own links join them"])
    return v, [(i, j, lk)]


def _physics_doc(lnc, llayers, lk, cs=None) -> dict:
    d = {
        "layers": list(llayers),
        "width_mm": {L: _r(lnc.width_on(L)) for L in llayers},
        "clearance_mm": _r(lnc.clearance_mm),
        "vias": {"allowed": lnc.via_allowed, "count_max": lnc.via_count_max, "dia": _r(lnc.via_dia), "drill": _r(lnc.via_drill)},
        "source": {k: str(v) for k, v in (lnc.prov or {}).items()},
    }
    if lnc.group is not None and getattr(lnc.group, "count", 1) > 1:
        g = lnc.group
        d["vias"]["group"] = {"count": g.count, "pitch_mm": g.pitch_mm, "landing_mm": g.landing_mm, "length_mm": g.length_mm}
    if lk is not None:
        d["path"] = lk.source
        d["width_source"] = {L: dv.line() for L, dv in lk.width if L in llayers}
        if lk.current is not None:
            d["amps"] = lk.current.amps
            d["temp_rise_c"] = lk.current.temp_rise_c
        if cs is not None:
            ps = next((p for c in cs.constraints for p in (c.paths or ()) if any(x.key == lk.key for x in p.links)), None)
            if ps is not None and ps.length_mm:
                d["path_length_mm"] = {"max": ps.length_mm, "source": ps.length_src or "the path kind's default"}
    if lnc.length_max_mm:
        d["length_max_mm"] = lnc.length_max_mm
    return d


def _budget_doc(b, used, left) -> dict | None:
    """The via budget a search spent (`via_budget`: one definition for the router, the tool and the build)."""
    if b is None:
        return None
    return {"max": b.max, "of": b.what(), "spent": len(used), "at": [list(x) for x in used], "left": left}


# --- options ----------------------------------------------------------------------------------------


def _parse_pt(s: str):
    s = s.strip()
    lay = None
    if "@" in s:
        s, lay = s.split("@", 1)
    x, y = (float(v) for v in s.split(","))
    return (x, y), lay


WAYPOINT_SAME_MM = 1e-4
"""Two consecutive waypoints closer than this are one point (the gen's 4 decimals)."""


def waypoint_repeats(ways) -> list[str]:
    """Facts for consecutive `--waypoints` at one point: the leg between them has no length, the search returns no run
    for it, and `route` crashed on it (r4's refuter, R1buck: `"17.382,6.372@B.Cu;17.382,6.372@B.Cu"`, IndexError at
    `arrive = runs[-1][0]`). With two layers the search left the point and came back to change layer elsewhere (a loop
    with a leg under 0.2 mm, measured on buck: verify/r5-tools/w-repeat-before.log), so a layer change is asked of one
    point (`x,y@L`: the layer the copper passes it on), not of two."""
    import math

    out = []
    for k in range(len(ways) - 1):
        (p, la), (q, lb) = ways[k], ways[k + 1]
        if math.dist(p, q) < WAYPOINT_SAME_MM:
            out.append(f"--waypoints: waypoints {k + 1} and {k + 2} are the same point ({p[0]:g},{p[1]:g})"
                       + (f" on {la or 'any layer'} and {lb or 'any layer'}" if la != lb else "")
                       + ": the leg between them has no length; give the point once (x,y@L names the layer the copper passes it on)")
    return out


def _parse_box(s: str):
    lay = None
    if "@" in s:
        s, lay = s.split("@", 1)
    x0, y0, x1, y1 = (float(v) for v in s.split(","))
    return (min(x0, x1), min(y0, y1), max(x0, x1), max(y0, y1)), lay


def narrow(lnc, llayers, lk, *, layers=None, width=None, vias_max=None):
    """The link's physics narrowed by the options, or the facts why an option would loosen it."""
    facts = []
    if layers:
        bad = [L for L in layers if L not in llayers]
        if bad:
            facts.append(f"--layers {','.join(bad)}: not a layer this link may use ({', '.join(llayers)}; {lnc.prov.get('layers') or lnc.prov.get('link') or 'the NetReq'})")
        llayers = tuple(L for L in llayers if L in layers)
    if width is not None:
        low = [(L, lnc.width_on(L)) for L in llayers if width < lnc.width_on(L) - 1e-9]
        if low:
            facts.append(
                f"--width {width:g}: narrower than the compiled width "
                + ", ".join(f"{w:g} mm on {L}" for L, w in low)
                + f" ({lnc.prov.get('link') or lnc.prov.get('width_mm')})"
            )
        else:
            lw = tuple((L, max(width, lnc.width_on(L))) for L in (lnc.layers or llayers))
            lnc = replace(lnc, width_mm=max(width, lnc.width_mm), layer_widths=lw)
    if vias_max is not None:
        if lnc.via_count_max is not None and vias_max > lnc.via_count_max:
            facts.append(f"--vias-max {vias_max}: above the budget of {lnc.via_count_max} ({lnc.prov.get('vias') or lnc.prov.get('link') or 'the NetReq'})")
        elif vias_max > 0 and not lnc.via_allowed:
            facts.append(f"--vias-max {vias_max}: this link allows no vias ({lnc.prov.get('vias') or 'its path or preset'})")
        else:
            lnc = replace(lnc, via_count_max=vias_max)
    return lnc, llayers, facts


# --- route ------------------------------------------------------------------------------------------


def _avoid_items(sc, boxes):
    from .route_geom import Shape, hull
    from .route_scene import Item

    out = []
    for k, (b, lay) in enumerate(boxes):
        pts = ((b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3]))
        lays = frozenset([lay]) if lay else frozenset(sc.layers)
        out.append(Item(0, "keepout", "", lays, Shape(hull(pts), 0.0), None, None, f"--avoid {k + 1} ({b[0]:g},{b[1]:g},{b[2]:g},{b[3]:g})", reason="tool"))
    return out


def _search(ctx: Ctx, v: NetView, i: int, j: int, lk, opts: dict):
    """One link under its own physics (narrowed by `opts`), with its waypoints and avoid boxes. Returns
    (pieces or None, a dict of facts about the search, the scene it searched, lnc, llayers)."""
    from .route_cost import Router
    from .route_native import EndTerminal, _is_pad, _link, _Point, link_failure, link_physics, link_pieces

    cs = ctx.st.job.constraints
    sc = ctx.scene
    lnc, llayers = link_physics(sc, cs, v.net, v.nc, v.layers, lk, v.fielded)
    lnc, llayers, facts = narrow(lnc, llayers, lk, layers=opts.get("layers"), width=opts.get("width"), vias_max=opts.get("vias_max"))
    if facts:
        raise Refused(facts)
    from .via_budget import left as via_left

    left, vb, used = via_left(sc, cs, v.net, lk, lnc.via_count_max)
    budget = opts.get("budget") or BUDGET
    avoid = opts.get("avoid") or []
    ways = opts.get("waypoints") or []
    work = sc
    if avoid or ways:
        work = sc.fork()
        if avoid:
            for it in work.add(_avoid_items(sc, avoid)):
                ctx.handles[it.id] = f"avoid{len([h for h in ctx.handles.values() if h.startswith('avoid')]) + 1}"
    ta, tb = v.terms[i], v.terms[j]
    info = {"expanded": 0, "legs": [], "via_budget": _budget_doc(vb, used, left)}
    if not ways:
        runs, r, reachable = _link(work, lnc, llayers, ta, tb, left, budget)
        info["expanded"] = r.expanded
        if runs is None:
            f = link_failure(work, v.net, v.terms, v.find, i, j, r, reachable, lnc, llayers, lk)
            return None, {**info, "failed": f, "budget_hit": r.expanded >= budget}, work, lnc, llayers
        return link_pieces(v.net, lnc, runs, r, lk, v.fielded, cs=cs), info, work, lnc, llayers
    # Waypoints: one leg per pair of consecutive points, each the router's own search between them; a leg
    # joins the fork before the next is searched. `@L` is the layer the copper passes the waypoint on.
    pts = [(ta, None)] + [(EndTerminal(f"waypoint {k + 1} ({p[0]:g},{p[1]:g})", v.net, "--waypoints", frozenset([L] if L else llayers), _Point(-1 - k, p)), L) for k, (p, L) in enumerate(ways)] + [(tb, None)]
    for _t, L in pts:
        if L and L not in llayers:
            raise Refused([f"--waypoints @{L}: not a layer this link may use ({', '.join(llayers)})"])
    pieces = []
    exempt = frozenset(x for x in (ta.ref, tb.ref) if x)
    arrive = None
    for k in range(len(pts) - 1):
        (s, sL), (e, eL) = pts[k], pts[k + 1]
        la = tuple(L for L in llayers if L in s.layers) if k == 0 else ((sL,) if sL else ((arrive,) if arrive else llayers))
        lb = tuple(L for L in llayers if L in e.layers) if k == len(pts) - 2 else ((eL,) if eL else llayers)
        r = Router(work, lnc, llayers, exempt=exempt, vias_left=left, budget=budget)
        runs = r.link(s.item.at(), e.item.at(), la=la or None, lb=lb or None, pa=s.item if (k == 0 and _is_pad(s)) else None, pb=e.item if (k == len(pts) - 2 and _is_pad(e)) else None) if la and lb else None
        info["expanded"] += r.expanded
        info["legs"].append({"from": s.owner, "to": e.owner, "ok": runs is not None, "expanded": r.expanded})
        if runs is None:
            from .route_native import _uf

            f2, _u = _uf(2)
            f = link_failure(work, v.net, [s, e], f2, 0, 1, r, bool(la and lb), lnc, llayers, lk)
            f = replace(f, why=f"leg {k + 1} of {len(pts) - 1} ({s.owner} -> {e.owner}): " + (_why(f) or "no path"), corridor="")
            return None, {**info, "failed": f, "budget_hit": r.expanded >= budget}, work, lnc, llayers
        runs = _leg_layers(runs, r, la, lb)
        if not runs:
            raise Refused([f"--waypoints: leg {k + 1} of {len(pts) - 1} ({s.owner} -> {e.owner}): the search returned no copper for it (a leg of no length); give the point once"])
        leg = link_pieces(v.net, lnc, runs, r, lk, v.fielded, cs=cs)
        arrive = runs[-1][0]
        if left is not None:
            left = max(0, left - sum(1 for p in leg if p.kind == "via"))
        work.add(work.item_of(p) for p in leg)
        pieces += leg
    return pieces, info, work, lnc, llayers


def _leg_layers(runs, r, la, lb):
    """A waypoint leg's runs, starting on a layer of `la` and ending on one of `lb` as the search was asked. The
    search reaches its goal on `lb`, but where its last step is a layer change at the goal's own cell the
    rebuild (`Router._rebuild`) drops the one-point run on the far layer, and the via with it; likewise a layer
    change at the start's cell. The leg then ended on the near layer and the next leg began on the far one, with no
    via between them (ai-tools round 6's checker, S1buck-try1: `route EN --waypoints "17.088,5.844@B.Cu;..."` said
    routed, F.Cu seg t5.1 ending at the waypoint and B.Cu seg t5.2 starting there). The one-point run is put back,
    so `_runs_to_pieces` lays the search's via there. With a via group (`r.groups`) every run is kept already."""
    if not runs or r.groups:
        return runs
    out = list(runs)
    if lb and out[-1][0] not in lb:
        out.append((lb[0], (out[-1][1][-1],)))
    if la and out[0][0] not in la:
        out.insert(0, (la[0], (out[0][1][0],)))
    return out


def _apart(work, pieces, ta, tb) -> list[str]:
    """Facts when `pieces` do not join `ta` to `tb` (one copper chain from a piece at one terminal to a piece at the
    other, on a shared layer, `route_scene._touch`); empty when they do. A link `route` calls routed is one its own
    copper joins (round 6's checker: a layer change with no via was called routed, and the build then refused the
    locked copper as an internal router error)."""
    from .route_geom import gap, via_shape
    from .route_native import _uf
    from .route_scene import _touch

    items = [work.item_of(p) for p in pieces]
    find, union = _uf(len(items))
    for i in range(len(items)):
        for j in range(i + 1, len(items)):
            if _touch(items[i], items[j]):
                union(i, j)

    def at(t) -> set:
        dot = via_shape(t.item.at(), 1e-4)
        tl = frozenset(getattr(t, "layers", ()) or ())
        return {find(k) for k, it in enumerate(items) if it.copper is not None and (not tl or it.layers & tl) and gap(it.copper, dot) <= 0.0}

    if at(ta) & at(tb):
        return []
    groups: dict = {}
    for k, p in enumerate(pieces):
        groups.setdefault(find(k), []).append(k + 1)
    show = "; ".join("pieces " + ", ".join(map(str, g)) for g in groups.values())
    return [f"the copper the search laid does not join {ta.owner} to {tb.owner}: its {len(pieces)} pieces are {len(groups)} piece(s) of copper ({show}), and no one of them touches both ends on a layer the end is on (a pcbc router defect)"]


def _judge(ctx: Ctx, pieces, lnc) -> tuple[list[str], list[str]]:
    """The new copper against the real scene: (refusals, notes). Refusals are what the batch holds router
    copper to: every clearance rule of `route_scene.clashes` (the mask rule is advisory), the grid rules the
    build's gate asks of every segment (`route_grid.seg_grid_failure`: 0, 45 or 90 degrees, a pad entered straight
    through its centre) and the link's junction rule. Notes are `verify_copper`'s other rules (octilinear legs, turns,
    short legs, fanout lanes), the patterns' self-check, which the batch does not hold router copper to."""
    from .route_grid import seg_grid_failure
    from .route_scene import ADVISORY, clashes
    from .route_verify import verify_copper

    bad = []
    for k, p in enumerate(pieces):
        for c in clashes(ctx.scene, [p], p.net):
            if c.rule in ADVISORY:
                continue
            bad.append(f"piece {k + 1} ({p.kind} on {p.layer if p.kind == 'seg' else 'all layers'}): {c.rule} against {ctx.handles.get(c.item.id) or c.item.label()} at ({c.at[0]:.4g},{c.at[1]:.4g}): {c.have:g} mm of {c.need:g} mm ({c.why})")
        if p.kind == "seg":
            # The grid rules (owner, 2026-10-17), the build's gate's own judge: a call lays no segment the build fails.
            g = seg_grid_failure(f"piece {k + 1}", p.net, p.layer, p.a, p.b, [it for it in ctx.scene.items if it.kind == "pad" and it.net == p.net])
            if g is not None:
                bad.append(g)
    if lnc.rule is not None:
        hit = lnc.rule.clashes(ctx.scene, pieces)
        if hit is not None:
            it = ctx.scene.items[hit]
            bad.append(f"the junction rule: the copper meets {it.label()} ({ctx.handles.get(it.id) or it.kind}) outside its station pads at {lnc.rule.clearance:g} mm")
    if not bad:
        bad += _path_gates_new(ctx, pieces)
    sc = ctx.scene.fork()
    added = sc.add(sc.item_of(p) for p in pieces)
    notes = [x for x in verify_copper(sc, pieces, ctx.st.job.constraints, ids=[it.id for it in added]) if "breaks" not in x]
    return bad, notes


def path_gate_facts(ctx: Ctx, net: str, entries=None) -> list[str]:
    """The build's emitted-board path gates on one net, on the session board (with `entries` for its pieces):
    a declared path's order (`chain_order`, R-X4: a station the feed passes by) and the junction rules
    (`path_junctions`, §3.2). The very functions `check` and the build run, so a link `route` accepts is one
    they accept (trial 1: buck's C_IN2.1 bypass was laid, then failed R-X4 in `check`)."""
    from .route_verify import chain_order, junction_lines, path_junctions

    cs = ctx.st.job.constraints
    declared = any(ch.net == net for ch in getattr(ctx.design, "paths", ()))
    c = cs.by_net(net) if cs is not None else None
    fielded = c is not None and c.fielded()
    if cs is None or not (declared or fielded):
        return []
    text, _h = session_text(ctx, entries)
    out = []
    if declared:
        out += [f"a declared path is not fed in its order: {r.net} path {' -> '.join(r.stations)} ({r.where}): {r.detail} (R-X4)" for r in chain_order(text, ctx.design, cs, partial=True) if r.net == net and r.verdict == "spur"]
    if fielded:
        out += [f"a path's copper meets its net outside its stations: {x}" for x in junction_lines([r for r in path_junctions(text, ctx.design, cs) if r["net"] == net])]
    return out


def _path_gates_new(ctx: Ctx, pieces) -> list[str]:
    """The path-gate facts the candidate copper adds on its net: those on the session board with it, less those
    already there without it (a fact the board had before this link is not this link's)."""
    nets = sorted({p.net for p in pieces if p.net})
    out = []
    for net in nets:
        before = set(path_gate_facts(ctx, net))
        after = path_gate_facts(ctx, net, [*ctx.st.entries, *(Entry(f"new{k + 1}", "t", p) for k, p in enumerate(pieces) if p.net == net)])
        out += [f for f in after if f not in before]
    return out


def _lengths(pieces) -> dict:
    out: dict[str, float] = {}
    for p in pieces:
        if p.kind == "seg":
            out[p.layer] = out.get(p.layer, 0.0) + math.dist(p.a, p.b)
    return {k: _r(v, 3) for k, v in sorted(out.items())}


def _why(f) -> str:
    """A failed link's why and what holds the lattice between its ends (`route_native.link_failure` keeps the second
    apart, for `move_lines`)."""
    return "; ".join(x for x in (f.why, getattr(f, "corridor", "")) if x)


def _fail_doc(ctx: Ctx, f, work, lnc, n: int) -> dict:
    from .route_native import RouteOut, move_lines, write_problems

    out = RouteOut(failed=[f], scene=work)
    text = move_lines(ctx.design, ctx.st.job, out, problems_dir=f"layout/{ctx.st.name}/tool/problems/t{n}")
    write_problems(session_dir(ctx.board) / "problems" / f"t{n}", ctx.design, ctx.st.job, work, out)
    blockers = []
    for iid, hits in f.blockers:
        it = work.items[iid]
        blockers.append({**_item_doc(ctx, it, f.net), "hits": hits})
    ctx.st.last = {"kind": "failure", "net": f.net, "items": [b["box"] + [b["layers"]] for b in blockers], "ends": [list(f.at_a), list(f.at_b)]}
    return {"routed": False, "fact": text[0] if text else _why(f), "why": _why(f), "blockers": blockers, "ends": {f.a: _pt(f.at_a), f.b: _pt(f.at_b)}, "layers": list(f.layers)}


def _route_pair(ctx: Ctx, v: NetView, i: int, j: int, a) -> dict:
    """A link between two stations of a pair's Path, laid with its partner's as one object
    (`route_pair.route_pair_link`, as the batch's `route_pairs` lays it)."""
    from .patterns import terminals
    from .route_cost import net_cost
    from .route_native import _chain_stations, _pad_owner, route_layers
    from .route_pair import WHY, route_pair_link

    cs = ctx.st.job.constraints
    net = v.net
    partner = v.nc.pair_partner
    if not partner:
        raise Refused([f"--pair: {net} is not half of a Pair"])
    cp, cn = _chain_stations(ctx.design, net), _chain_stations(ctx.design, partner)
    if len(cp) != 1 or len(cn) != 1 or len(cp[0]) != len(cn[0]):
        raise Refused([f"--pair: {net} and {partner} do not each declare one Path() of one length, so the batch routes them as two nets (route_native.route_pairs)"])
    tp = {t.owner: t for t in terminals(ctx.scene, net)}
    tn = {t.owner: t for t in terminals(ctx.scene, partner)}
    sp = [_pad_owner(ctx.design, m, set(tp)) for m in cp[0]]
    sn = [_pad_owner(ctx.design, m, set(tn)) for m in cn[0]]
    A, B = v.terms[i].owner, v.terms[j].owner
    k = next((k for k in range(len(sp) - 1) if {sp[k], sp[k + 1]} == {A, B}), None)
    if k is None:
        raise Refused([f"--pair: {A}->{B} is not two consecutive stations of {net}'s Path ({' -> '.join(str(x) for x in sp)})"])
    w = _net_view(ctx, partner)
    ia = next(x for x, t in enumerate(w.terms) if t.owner == sn[k])
    ib = next(x for x, t in enumerate(w.terms) if t.owner == sn[k + 1])
    if w.find(ia) == w.find(ib):
        hs = sorted({e.h for e in ctx.st.entries if e.piece.net == partner}, key=_hkey)
        raise Refused([f"--pair: {partner}'s {sn[k]}->{sn[k + 1]} is already joined by copper ({', '.join(hs[:12]) or 'core lines'}); a pair link lays both halves, so that copper is ripped first"])
    ncp, ncn = net_cost(cs, net), net_cost(cs, partner)
    layers = tuple(L for L in route_layers(ctx.scene, ncp) if L in route_layers(ctx.scene, ncn))
    if a.layers:
        bad = [L for L in a.layers.split(",") if L not in layers]
        if bad:
            raise Refused([f"--layers {','.join(bad)}: not a layer both halves may use ({', '.join(layers)})"])
        layers = tuple(L for L in layers if L in a.layers.split(","))
    got = route_pair_link(ctx.scene, ncp, ncn, tp[sp[k]], tn[sn[k]], tp[sp[k + 1]], tn[sn[k + 1]], layers)
    spec = f"{net}:{sp[k]}->{sp[k + 1]} + {partner}:{sn[k]}->{sn[k + 1]}"
    if got is None:
        return {"ok": False, "routed": [{"link": spec, "pair": True, "routed": False, "fact": f"the pair {net}/{partner} does not fit as one object between these stations: " + ("; ".join(WHY) or f"no layer the four pads share ({', '.join(layers)})")}]}
    pieces = [*got[0], *got[1]]
    bad, notes = _judge(ctx, pieces, replace(ncp, rule=None))
    if bad:
        return {"ok": False, "routed": [{"link": spec, "pair": True, "routed": False, "fact": "the copper the pair search laid is not legal on the session board", "clashes": bad}]}
    n = ctx.st.calls
    hs = []
    if not a.dry:
        for kk, pc in enumerate(pieces):
            h = f"t{n}.{kk + 1}"
            ctx.st.entries.append(Entry(h, "t", pc, n, spec))
            hs.append(h)
        ctx.st.touched.update({net, partner})
    return {"ok": True, "call": f"t{n}", "routed": [{"link": spec, "pair": True, "routed": True, "dry": bool(a.dry), "pieces": [piece_doc(pc, h) for pc, h in zip(pieces, hs or [""] * len(pieces))], "length_mm": {net: _lengths(got[0]), partner: _lengths(got[1])}, "notes": notes}]}


def merge_net(ctx: Ctx, net: str) -> list[dict]:
    """The batch's `merge_overlaps` over the session's tool pieces of `net` (the locks `commit` writes; the generated
    copper is the build's to merge, and `preview` shows what it makes of it), with the core copper as the fixed containers, the free core ends held and the junction rules' scope (`_foreign_pair`): copper of
    the net laid over itself is dropped or trimmed, never copper that joins anything (trial 1: c3_usb shipped
    two locked 0.16 mm VBUS segments over each other between U2.1 and C_VBUS_HF.1). Returns what it did."""
    from .route_geom import qp
    from .route_native import _core_piece, _foreign_pair, free_core_ends, merge_overlaps

    st = ctx.st
    mine = [(k, e) for k, e in enumerate(st.entries) if e.piece.net == net and e.origin == "t"]
    if len(mine) < 2:
        return []
    tagged = [replace(e.piece, uuid=f"pcbc-tool-merge-{k}") for k, e in mine]
    core = [p for c in ctx.core_cu for p in _core_piece(c)]
    pads = [it for it in ctx.scene.items if it.kind == "pad"]
    hold = frozenset(qp(t.item.pt) for t in free_core_ends(ctx.scene, net, ctx.core_tracks))
    got, done = merge_overlaps(tagged, core, pads, hold, foreign=_foreign_pair(st.job.constraints))
    if not done:
        return []
    by = {p.uuid: p for p in got}
    keep = []
    for k, e in enumerate(st.entries):
        if e.piece.net != net or e.origin != "t":
            keep.append(e)
            continue
        p = by.get(f"pcbc-tool-merge-{k}")
        if p is not None:
            keep.append(replace(e, piece=replace(p, uuid=e.piece.uuid)))
    gone = sorted({e.h for e in st.entries} - {e.h for e in keep}, key=_hkey)
    st.entries = keep
    return [{**d, "handles_dropped": gone} for d in done]


def cmd_route(ctx: Ctx, a) -> dict:
    v, links = resolve_links(ctx, a.link)
    if not links:
        return {"ok": True, "routed": [], "fact": f"{v.net} has no open link"}
    if a.pair:
        if len(links) != 1:
            raise Refused([f"--pair lays one link; {a.link} names {len(links)}"])
        return _route_pair(ctx, v, links[0][0], links[0][1], a)
    opts = {
        "layers": a.layers.split(",") if a.layers else None,
        "width": a.width,
        "vias_max": a.vias_max,
        "budget": a.budget,
        "waypoints": [_parse_pt(s) for s in a.waypoints.split(";") if s.strip()] if a.waypoints else [],
        "avoid": [_parse_box(s) for s in (a.avoid or [])],
    }
    if (opts["waypoints"] or opts["avoid"] or a.reserve_via) and len(links) > 1:
        raise Refused([f"--waypoints, --avoid and --reserve-via belong to one link; {a.link} names {len(links)} (use NET:A->B or NET#k)"])
    same = waypoint_repeats(opts["waypoints"])
    if same:
        raise Refused(same)
    n = ctx.st.calls
    reserved = []
    if a.reserve_via:
        from .route_native import link_physics

        i0, j0, lk0 = links[0]
        lnc0, _l0 = link_physics(ctx.scene, ctx.st.job.constraints, v.net, v.nc, v.layers, lk0, v.fielded)
        if not lnc0.via_allowed:
            raise Refused([f"--reserve-via: {_spec(v, i0, j0)} allows no via ({lnc0.prov.get('vias') or 'its path or preset'}), so it has no via to reserve a spot for"])
        reserved = [_reserve(ctx, v.net, _parse_pt(s_)[0], lnc0.via_dia, lnc0.clearance_mm, n, k) for k, s_ in enumerate(a.reserve_via, 1)]
        ctx.st.reserves += reserved
        ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, ctx.st, ctx.core_cu)
    results = []
    before = _open_counts(ctx.scene)
    k_piece = 0
    for i, j, lk in links:
        merged: list = []
        spec = _spec(v, i, j)
        pieces, info, work, lnc, llayers = _search(ctx, v, i, j, lk, opts)
        row = {"link": spec, "path": lk.source if lk is not None else None, "expanded": info["expanded"], "physics": _physics_doc(lnc, llayers, lk, ctx.st.job.constraints)}
        if info.get("legs"):
            row["legs"] = info["legs"]
        if info.get("via_budget"):
            row["via_budget"] = info["via_budget"]
        if pieces is None:
            row.update(_fail_doc(ctx, info["failed"], work, lnc, n))
            # A cheap answer to "where would it go": the same link on pads, edge, keepouts and core copper
            # alone, and what of the session holds that copper (`ideal_link`, as `blockers` lays it).
            t_c = time.perf_counter()
            try:
                cor = ideal_link(ctx, v, i, j, lk, layers=opts.get("layers"), width=opts.get("width"), budget=min(opts.get("budget") or BUDGET, BUDGET))
                row["corridor"] = corridor_fact(spec, cor)
                if cor.get("ideal") is not None:
                    row["corridor_through"] = _through(cor["_pieces"])
                    row["corridor_held_by"] = cor["blockers"][:12]
                    ctx.st.last = {"kind": "failure", "net": v.net, "items": [b["box"] + [b["layers"]] for b in cor["blockers"]], "ends": [list(v.terms[i].item.at()), list(v.terms[j].item.at())], "ideal": cor["ideal"]["pieces"]}
            except Refused as exc:
                row["corridor"] = "; ".join(exc.facts)
            row["corridor_s"] = _r(time.perf_counter() - t_c, 3)
            vb = info.get("via_budget")
            if vb and vb["left"] == 0 and lnc.via_allowed:
                at = ", ".join(f"({x:g},{y:g})" for x, y in vb["at"])
                row["fact"] += f" The search could lay no via: {vb['spent']} via{'s' if vb['spent'] != 1 else ''} already count against {vb['of']}" + (f", at {at}" if at else "") + "."
            if info.get("budget_hit"):
                row["budget"] = f"the search stopped at its budget of {opts['budget'] or BUDGET} expansions (--budget raises it; the batch's is 200000)"
            results.append(row)
            continue
        apart = _apart(work, pieces, v.terms[i], v.terms[j])
        if apart:
            row.update({"routed": False, "fact": apart[0], "pieces": [piece_doc(p) for p in pieces]})
            results.append(row)
            continue
        bad, notes = _judge(ctx, pieces, lnc)
        if bad:
            row.update({"routed": False, "fact": "the copper the search laid is not legal on the session board", "clashes": bad, "notes": notes})
            results.append(row)
            continue
        vias = sum(1 for p in pieces if p.kind == "via")
        hs = []
        if not a.dry:
            for p in pieces:
                k_piece += 1
                h = f"t{n}.{k_piece}"
                ctx.st.entries.append(Entry(h, "t", p, n, spec))
                hs.append(h)
            ctx.st.touched.add(v.net)
            ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, ctx.st, ctx.core_cu)
            merged = merge_net(ctx, v.net)
            if merged:
                ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, ctx.st, ctx.core_cu)
            v = _net_view(ctx, v.net)
        row.update(
            {
                "routed": True,
                "dry": bool(a.dry),
                "pieces": [piece_doc(p, h) for p, h in zip(pieces, hs or [""] * len(pieces))],
                "length_mm": _lengths(pieces),
                "vias": vias,
                "vias_budget": lnc.via_count_max,
                "notes": notes,
                **({"merged": merged} if (not a.dry and merged) else {}),
            }
        )
        results.append(row)
    ok = all(r.get("routed") for r in results)
    if reserved and (a.dry or not ok):
        # A reservation lives with the copper laid around it: a dry or failed route keeps none.
        gone = {r["h"] for r in reserved}
        ctx.st.reserves = [r for r in ctx.st.reserves if r["h"] not in gone]
        ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, ctx.st, ctx.core_cu)
    after = _open_counts(ctx.scene)
    doc = {"ok": ok, "call": f"t{n}", "routed": results, "open_before": before.get(v.net, 0), "open_after": after.get(v.net, 0), **_switch_note(ctx)}
    if reserved:
        doc["reserved"] = [{"h": r["h"], "net": r["net"], "at": list(r["at"]), "size": r["size"], "clearance": r["clearance"], "kept": bool(ok and not a.dry)} for r in reserved]
    return doc


def _open_counts(sc) -> dict:
    from .route_native import open_links

    return {k: n for k, n in open_links(sc, pads_only=True).items() if n}


# --- state / blockers / channels ---------------------------------------------------------------------


def cmd_state(ctx: Ctx, a) -> dict:
    from .route_native import link_physics
    from .route_scene import net_open
    from .route_native import free_core_ends

    sc = ctx.scene
    nets = sorted({it.net for it in sc.items if it.kind == "pad" and it.net})
    cs = ctx.st.job.constraints
    want = [a.net] if a.net else nets
    rows = []
    for net in want:
        if len({(it.owner, it.block) for it in sc.pads_of(net)}) < 2:
            continue
        if not (net_open(sc, net) or free_core_ends(sc, net, ctx.core_tracks)):
            continue
        v = _net_view(ctx, net)
        for k, (i, j, lk) in enumerate(open_list(v)):
            lnc, llayers = link_physics(sc, cs, net, v.nc, v.layers, lk, v.fielded)
            rows.append({"link": _spec(v, i, j), "ref": f"{net}#{k + 1}", **({"pair_partner": v.nc.pair_partner} if v.nc.pair_partner else {}), "a": {"at": _pt(v.terms[i].item.at()), "layers": sorted(v.terms[i].layers)}, "b": {"at": _pt(v.terms[j].item.at()), "layers": sorted(v.terms[j].layers)}, "airwire_mm": _r(math.dist(v.terms[i].item.at(), v.terms[j].item.at()), 3), "physics": _physics_doc(lnc, llayers, lk, ctx.st.job.constraints)})
    by: dict = {}
    for e in ctx.st.entries:
        by.setdefault(e.origin, {}).setdefault(e.piece.net, 0)
        by[e.origin][e.piece.net] += 1
    return {
        "ok": True,
        "board": ctx.st.name,
        "from": ctx.st.source,
        "switches": ctx.st.switches,
        "open": rows,
        "open_counts": _open_counts(sc),
        "pieces": {"gen": by.get("g", {}), "tool": by.get("t", {})},
        "generated": _generated_doc(ctx.st),
        "locks": {n: sorted((e.h for e in ctx.st.entries if e.origin == "t" and e.piece.net == n), key=_hkey) for n in sorted({e.piece.net for e in ctx.st.entries if e.origin == "t"})},
        "reserved": [{"h": r["h"], "net": r["net"], "at": list(r["at"])} for r in ctx.st.reserves],
        "omitted": [{"h": o["h"], "pattern": o["pattern"], "owner": o["owner"], "net": o["net"], **({"at": list(o["at"])} if o.get("at") else {})} for o in ctx.st.omits]
        + [{"h": f"c{o.line}", "pattern": o.pattern, "owner": o.owner, **({"at": list(o.at)} if getattr(o, "at", None) else {})} for o in getattr(ctx.design, "omits", ()) if o.source == "core"],
        "staged": ctx.st.staged,
        "preview": _preview_doc(ctx),
        "moves": ctx.st.moved,
        "touched": sorted(ctx.st.touched),
        "notes": ctx.st.notes,
    }


def _preview_doc(ctx: Ctx) -> dict:
    p = ctx.st.preview or {}
    cur = preview_current(ctx)
    doc = {"current": cur, "source": p.get("source") or "none", "gen": p.get("gen") or ctx.st.gen_file or None}
    if p.get("source") == "preview":
        doc.update({"call": f"t{p.get('call')}", "unrouted": p.get("unrouted", []), "moves": p.get("moves", [])})
    if not cur:
        doc["fact"] = _stale_fact(ctx)
    return doc


def ideal_link(ctx: Ctx, v: NetView, i: int, j: int, lk, *, layers=None, width=None, ignore_core: bool = False, budget: int | None = None) -> dict:
    """The link laid on a scene of pads, edge, keepouts and core copper only (`--ignore-core`: without the
    core), under the same physics, and every item of the full session scene that ideal copper clashes with:
    `{"ideal": {...} | None, "blockers": [...], "fact"/"why" when even that does not route}`."""
    from .route_cost import net_cost
    from .route_native import _core_keepouts, _core_piece, _link, link_failure, link_physics, link_pieces, net_links, plane_pours, route_layers, zone_rules_of
    from .route_scene import ADVISORY, build_scene, clashes
    from .via_budget import left as via_left

    st = ctx.st
    job = st.job
    cs = job.constraints
    bare = build_scene(ctx.design, job, cs, st.feet)
    core_tracks = []
    if not ignore_core:
        cp = [p for c in ctx.core_cu for p in _core_piece(c)]
        core_tracks = [(p, it) for p, it in zip(cp, bare.add(bare.item_of(p) for p in cp)) if p.kind in ("seg", "via")]
        walls = _core_keepouts(ctx.core_cu, bare)
        if walls:
            bare.add(walls)
    bare.zone_rules = tuple(bare.zone_rules) + zone_rules_of([c for c in ctx.core_cu if c.kind == "pour"]) + zone_rules_of(plane_pours(ctx.design, job, st.name))
    nc = net_cost(cs, v.net)
    terms, _links, (find, _u) = net_links(ctx.design, bare, v.net, core_tracks, cs)
    ia = next((k for k, t in enumerate(terms) if t.owner == v.terms[i].owner), None)
    ib = next((k for k, t in enumerate(terms) if t.owner == v.terms[j].owner), None)
    if ia is None or ib is None:
        raise Refused([f"{_spec(v, i, j)}: an end is copper of the session (a via or a free end), not a pad; the ideal link is laid pad to pad"])
    lnc, llayers = link_physics(bare, cs, v.net, nc, route_layers(bare, nc), lk, v.fielded)
    lnc, llayers, facts = narrow(lnc, llayers, lk, layers=layers, width=width)
    if facts:
        raise Refused(facts)
    cap = budget or BUDGET
    runs, r, reachable = _link(bare, lnc, llayers, terms[ia], terms[ib], via_left(bare, cs, v.net, lk, lnc.via_count_max)[0], cap)
    on = f"pads, edge, keepouts{'' if ignore_core else ' and core copper'}"
    if runs is None:
        f = link_failure(bare, v.net, terms, find, ia, ib, r, reachable, lnc, llayers, lk)
        if r.expanded >= cap:
            what = f"on {on} alone the search stopped at its budget of {cap} expansions (--budget raises it): no verdict on placement"
        elif ignore_core or not core_tracks:
            what = f"even on {on} alone the link does not route: the obstacle is placement"
        else:
            # Core copper was in that scene: say which of the two holds it, by laying it once more without the core.
            alone = ideal_link(ctx, v, i, j, lk, layers=layers, width=width, ignore_core=True, budget=budget)
            what = (f"even on {on} alone the link does not route; on pads, edge and keepouts alone it does: the obstacle is the core copper (layout.core.py)"
                    if alone["ideal"] is not None else f"even on {on} alone the link does not route, nor without the core copper: the obstacle is placement")
        bl = []
        for k, n in f.blockers:
            it = bare.items[k]
            h = {"pad": f"pad:{it.owner}", "edge": "edge", "keepout": f"keepout:{str(it.owner).replace('keepout ', '')}", "hole": f"hole:{it.owner}"}.get(it.kind)
            bl.append({"h": h, "kind": it.kind, "owner": str(it.owner), "net": it.net or None, "box": [_r(x) for x in it.box()], "hits": n})
        return {"ideal": None, "fact": what, "why": _why(f), "blockers": bl, "expanded": r.expanded, "on": on, "lnc": lnc, "llayers": llayers}
    pieces = link_pieces(v.net, lnc, runs, r, lk, v.fielded, cs=cs)
    full = ctx.scene
    rule = link_physics(full, cs, v.net, v.nc, v.layers, lk, v.fielded)[0].rule
    seen: dict[int, dict] = {}
    for k, p in enumerate(pieces):
        for c in clashes(full, [p], v.net):
            if c.rule in ADVISORY:
                continue
            row = seen.get(c.item.id)
            if row is None:
                row = seen[c.item.id] = {**_item_doc(ctx, c.item, v.net), "pieces": [], "worst": None}
            row["pieces"].append(k)
            gap = {"rule": c.rule, "have_mm": _r(c.have), "need_mm": _r(c.need), "at": _pt(c.at), "why": c.why}
            if row["worst"] is None or c.need - c.have > row["worst"]["need_mm"] - row["worst"]["have_mm"]:
                row["worst"] = gap
        if rule is not None:
            hit = rule.clashes(full, [p])
            if hit is not None:
                it = full.items[hit]
                row = seen.setdefault(hit, {**_item_doc(ctx, it, v.net), "pieces": [], "worst": {"rule": "junction", "need_mm": _r(rule.clearance), "why": "a path's copper meets the rest of its net only inside its station pads"}})
                row["pieces"].append(k)
    rows = sorted(seen.values(), key=lambda x: (-len(x["pieces"]), x["h"] or "", x["owner"]))
    return {"ideal": {"pieces": [piece_doc(p) for p in pieces], "length_mm": _lengths(pieces), "vias": sum(1 for p in pieces if p.kind == "via"), "expanded": r.expanded},
            "blockers": rows, "on": on, "lnc": lnc, "llayers": llayers, "_pieces": pieces}


def _through(pieces) -> list[list]:
    """The ideal copper's vertices in order, each `[x, y, layer]`, a via as `[x, y, "via"]`."""
    out: list[list] = []
    for p in pieces:
        if p.kind == "via":
            pt = [_r(p.a[0]), _r(p.a[1]), "via"]
            if not out or out[-1] != pt:
                out.append(pt)
            continue
        for q in (p.a, p.b):
            pt = [_r(q[0]), _r(q[1]), p.layer]
            if not out or out[-1][:2] != pt[:2] or out[-1][2] == "via":
                out.append(pt)
    return out


def corridor_fact(spec: str, got: dict) -> str:
    """`ideal_link`'s answer as one fact: where the cheapest copper on the bare scene runs, and what of the
    session board holds it (each with the gap it has and the gap it needs). A fact, not a proposal (§7b)."""
    if got.get("ideal") is None:
        return f"{spec}: {got['fact']}" + (f" ({got['why']})" if got.get("why") else "")
    ideal = got["ideal"]
    way = " -> ".join(f"via ({x:g},{y:g})" if L == "via" else f"({x:g},{y:g})@{L}" for x, y, L in _through(got["_pieces"]))
    mm = sum(ideal["length_mm"].values())
    def gap(w) -> str:
        if not w:
            return ""
        if "at" not in w:
            return f": the {w['rule']} rule ({w['need_mm']:g} mm)"
        have = f"overlaps it by {-w['have_mm']:g} mm" if w["have_mm"] < 0 else f"{w['have_mm']:g} mm from it"
        return f" at ({w['at'][0]:g},{w['at'][1]:g}): {have}, {w['need_mm']:g} mm {w['rule']} clearance needed"

    held = "; ".join(f"{b['h'] or b['owner']} [{b['net'] or 'no net'}] {b['kind']}{gap(b['worst'])}" for b in got["blockers"][:6])
    return (f"{spec}: on {got['on']} alone the cheapest copper runs {way} ({mm:.3f} mm, {ideal['vias']} via{'s' if ideal['vias'] != 1 else ''}); "
            + (f"on the session board it is held by {held}" + (f" and {len(got['blockers']) - 6} more" if len(got["blockers"]) > 6 else "") if got["blockers"] else "on the session board nothing holds it"))


def cmd_blockers(ctx: Ctx, a) -> dict:
    """The link laid on a scene of pads, edge, keepouts and core copper only, under the same physics; every
    item of the full session scene that ideal copper clashes with."""
    v, links = resolve_links(ctx, a.link)
    if len(links) != 1:
        raise Refused([f"blockers takes one link; {a.link} names {len(links)}"])
    i, j, lk = links[0]
    got = ideal_link(ctx, v, i, j, lk, layers=a.layers.split(",") if a.layers else None, width=a.width, ignore_core=a.ignore_core, budget=a.budget)
    spec = _spec(v, i, j)
    if got["ideal"] is None:
        return {"ok": True, "link": spec, "ideal": None, "fact": got["fact"], "why": got["why"], "blockers": got["blockers"], "expanded": got["expanded"], **_switch_note(ctx)}
    rows = got["blockers"]
    ctx.st.last = {"kind": "blockers", "net": v.net, "items": [r_["box"] + [r_["layers"]] for r_ in rows], "ends": [list(v.terms[i].item.at()), list(v.terms[j].item.at())], "ideal": got["ideal"]["pieces"]}
    return {
        "ok": True,
        "link": spec,
        "ideal": got["ideal"],
        "blockers": rows,
        "corridor": corridor_fact(spec, got),
        "physics": _physics_doc(got["lnc"], got["llayers"], lk, ctx.st.job.constraints),
        **_switch_note(ctx),
    }


def cmd_channels(ctx: Ctx, a) -> dict:
    from .route_channel import channels, channels_doc, class_widths, escapes, report

    job = ctx.st.job
    widths = class_widths(job)
    layers_of = {c.net: c.layers for c in (job.constraints.constraints if job.constraints is not None else ())}
    maps = channels(ctx.scene)
    doc = channels_doc(ctx.scene, widths=widths, layers_of=layers_of, maps=maps)
    if a.region:
        (x0, y0, x1, y1), _l = _parse_box(a.region)
        es = escapes(ctx.scene, maps, widths, layers_of=layers_of)
        # `Escape.at` is the widest gate's label; a pad is in the region when its copper's centre is
        where = {}
        for it in ctx.scene.items:
            if it.kind == "pad" and it.copper is not None:
                where.setdefault(it.owner, it.at())
        doc["escapes"] = [
            {"net": e.net, "pad": e.pad, "layer": e.layer, "slack": e.slack, "gate": e.at, "pad_at": _pt(where[e.pad]), "ways": e.ways, "open": e.open_ways, "width": e.width}
            for e in sorted(es, key=lambda e: (e.slack, e.net, e.pad))
            if e.pad in where and x0 <= where[e.pad][0] <= x1 and y0 <= where[e.pad][1] <= y1
        ]
        doc["region"] = [x0, y0, x1, y1]
    doc["report"] = report(ctx.scene, widths=widths, layers_of=layers_of, maps=maps)
    return {"ok": True, **doc}


# --- rip ---------------------------------------------------------------------------------------------


def cmd_rip(ctx: Ctx, a) -> dict:
    st = ctx.st
    gone: set[str] = set()
    facts = []
    for what in a.what:
        if what.startswith("c") and what[1:].isdigit():
            facts.append(f"{what}: layout.core.py:{what[1:]} is the AI's lock in its own file; `pcbc tool uncommit {what}` takes it back into the session, where it can be ripped")
            continue
        if what.startswith("r") and what[1:].replace(".", "").isdigit():
            hit = [r["h"] for r in st.reserves if r["h"] == what or ("." not in what and r["h"].startswith(what + "."))]
            if not hit:
                facts.append(f"{what}: no reserved via spot has this handle")
            gone.update(hit)
            continue
        if what.startswith("o") and what[1:].replace(".", "").isdigit():
            hit = [o["h"] for o in st.omits if o["h"] == what or ("." not in what and o["h"].startswith(what + "."))]
            if not hit:
                facts.append(f"{what}: no absence lock (`omit`) has this handle")
            gone.update(hit)
            continue
        if (what.startswith("g") and what[1:].isdigit()) or (what.startswith("t") and what[1:].replace(".", "").isdigit()):
            hit = [e.h for e in st.entries if e.h == what or (what.startswith("t") and "." not in what and e.h.startswith(what + "."))]
            if not hit:
                facts.append(f"{what}: no session piece has this handle")
            gone.update(hit)
            continue
        if ":" in what:
            v, links = resolve_links_any(ctx, what)
            hit = [e.h for e in st.entries if e.link == what or (e.piece.link and v is not None and e.piece.link in links)]
            if not hit:
                facts.append(f"{what}: no session piece is known to belong to this link (gen copper of a net whose paths carry no field has no link key; rip it by handle or by net)")
            gone.update(hit)
            continue
        hit = [e.h for e in st.entries if e.piece.net == what]
        if not hit:
            facts.append(f"{what}: the session has no piece of this net")
        gone.update(hit)
    if facts:
        raise Refused(facts)
    before = _open_counts(ctx.scene)
    nets = sorted({e.piece.net for e in st.entries if e.h in gone})
    st.entries = [e for e in st.entries if e.h not in gone]
    st.reserves = [r for r in st.reserves if r["h"] not in gone]
    st.omits = [o for o in st.omits if o["h"] not in gone]
    st.touched.update(nets)
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    after = _open_counts(ctx.scene)
    return {"ok": True, "ripped": sorted(gone, key=_hkey), "nets": nets, "open_before": {n: before.get(n, 0) for n in nets}, "open_after": {n: after.get(n, 0) for n in nets}, "preview_current": preview_current(ctx)}


def resolve_links_any(ctx: Ctx, spec: str):
    """The link keys a `NET:A->B` names, open or not (for `rip`)."""
    net, rest = spec.split(":", 1)
    a, b = (x.strip() for x in rest.split("->", 1))
    cs = ctx.st.job.constraints
    lk = cs.link(net, a, b) if hasattr(cs, "link") else None
    return (net, {lk.key} if lk is not None else set())


def _hkey(h: str):
    return (h[0], tuple(int(x) for x in h[1:].split(".") if x.isdigit()))


# --- move --------------------------------------------------------------------------------------------


def _place_call(text: str, ref: str):
    """(the Place() call node for `ref`, its line) in a core file's text; refuses a call over several lines."""
    tree = ast.parse(text)
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and getattr(node.func, "id", None) == "Place" and node.args and isinstance(node.args[0], ast.Constant) and node.args[0].value == ref:
            if node.lineno != node.end_lineno:
                raise Refused([f"layout.core.py:{node.lineno}-{node.end_lineno}: Place({ref!r}) spans several lines; `move` rewrites a one-line Place() only"])
            return node
    raise Refused([f"layout.core.py has no Place({ref!r})"])


def _kw(node, name):
    for k in node.keywords:
        if k.arg == name:
            return ast.literal_eval(k.value)
    return None


def _attached_to(places, ref: str) -> dict[str, str]:
    """{part: the `to=` it is written with} for every part a `Place(to=)` hangs on `ref`, directly or through another
    such part (`Place('C2', to='U1.VIN')` hangs C2 on U1; `Place('R9', to='C2.1')` hangs R9 on it too)."""
    from .pcb_place import parse_refpin

    out: dict[str, str] = {}
    grow = True
    while grow:
        grow = False
        for p in places:
            if not p.to or p.ref in out or p.ref == ref:
                continue
            try:
                target = parse_refpin(p.to)[0]
            except ValueError:
                continue
            if target == ref or target in out:
                out[p.ref] = p.to
                grow = True
    return out


def _place_text(text: str, ref: str) -> str:
    """`layout.core.py:N: Place(...)` for `ref`'s one-line Place() in a core text, or what places it when it has none."""
    try:
        node = _place_call(text, ref)
    except Refused:
        return "no Place() in layout.core.py (a part the placement puts down itself: a fiducial in a free spot)"
    return f"layout.core.py:{node.lineno}: {text.split(chr(10))[node.lineno - 1][node.col_offset:node.end_col_offset]}"


def _kw_text(node, src: str, name: str) -> str | None:
    """The keyword `name=...` of a Place() call node as its line writes it, or None."""
    for k in node.keywords:
        if k.arg == name:
            return f"{name}={ast.get_source_segment(src, k.value)}"
    return None


POSITION_KWS = ("at", "rot", "layer", "to", "toward", "gap", "edge", "overhang", "position", "style", "parent", "box", "transform",
                "top", "right", "bottom", "left", "margin", "margin_top", "margin_right", "margin_bottom", "margin_left",
                "translate_x", "translate_y", "from_box")
"""The keywords of a Place() that say where its part goes: a move writes them anew (at=/rot=/layer=, or to=/toward=/gap=/
rot=/layer=). Every other keyword the line writes (`reason=`, `locked=`) is kept as written."""


def cmd_move(ctx: Ctx, a) -> dict:
    """Rewrite the named part's one Place() line in the session overlay and place the board again. The call changes the
    named part, and the parts a Place(to=) hangs on it (`_attached_to`, reported as such); every other part keeps its pose
    and its line. When placing again would move any other part (the placement is solved as a whole: a relation's spot,
    a derived outline's edge groups and fiducials follow the parts before them), nothing is written and each such part
    is a fact, from and to, with its own line; `--accept REF[,REF...]` (fnmatch patterns) names the ones the call may
    move as well. The named part's other keywords (`reason=`, `locked=`) stay as written; an `edge=` declaration is
    replaced only with `--drop-edge` (it says the part stands on that board edge, face out, and a derived outline docks
    its edge groups by it), and every keyword the new line no longer carries is listed (`replaced`)."""
    from fnmatch import fnmatchcase

    from .check import check_text
    from .language import load_board
    from .place_native import emitted_text, place

    st = ctx.st
    board = ctx.board
    pose = next((p for p in st.poses if p.ref == a.ref), None)
    if pose is None:
        raise Refused([f"{a.ref} is not a placed part of this board"])
    if sum(1 for x in (a.to, a.at, a.by) if x) > 1:
        raise Refused(["move: --to, --at and --by each say where the part goes; give one"])
    ov = _overlay(board)
    text = ov.read_text() if ov.exists() else (board.parent / "layout.core.py").read_text()
    node = _place_call(text, a.ref)
    src_line = text.split("\n")[node.lineno - 1]
    reason = _kw(node, "reason") or ""
    layer = _kw(node, "layer") or pose.layer
    rs = f", reason={reason!r}" if reason else ""
    kept = [t for t in (_kw_text(node, text, k.arg) for k in node.keywords if k.arg not in POSITION_KWS and k.arg not in ("reason", None)) if t]
    ks = "".join(f", {t}" for t in kept)
    edge = _kw_text(node, text, "edge")
    if edge and not getattr(a, "drop_edge", False):
        raise Refused([f"layout.core.py:{node.lineno}: {src_line[node.col_offset:node.end_col_offset]} declares {edge}: the part stands on that board edge, face out "
                       f"(a derived outline docks its edge groups by it), and the line `move` writes ({'to=' if a.to else 'at='}) does not carry it; the call replaces it only with --drop-edge"])
    if a.to:
        extra = (f", toward={a.toward!r}" if a.toward else "") + (f", gap={a.gap:g}" if a.gap is not None else "")
        rot = f", rot={a.rot:g}" if a.rot is not None else ""
        new = f'Place({a.ref!r}, to={a.to!r}{extra}{rot}, layer={layer!r}{rs}{ks})'
        wrote = {"to", "toward", "gap", "rot", "layer"}
    else:
        x, y = pose.at
        if a.by:
            dx, dy = (float(s) for s in a.by.split(","))
            x, y = x + dx, y + dy
        if a.at:
            x, y = (float(s) for s in a.at.split(","))
        rot = a.rot if a.rot is not None else pose.rot
        new = f'Place({a.ref!r}, at=({round(x, 4):g}, {round(y, 4):g}), rot={rot:g}, layer={layer!r}{rs}{ks})'
        wrote = {"at", "rot", "layer"}
    replaced = [t for t in (_kw_text(node, text, k.arg) for k in node.keywords if k.arg in POSITION_KWS and k.arg not in wrote) if t]
    lines = text.split("\n")
    ln = node.lineno - 1
    src = lines[ln]
    lines[ln] = src[: node.col_offset] + new + src[node.end_col_offset :]
    cand = "\n".join(lines)
    nxt = session_dir(board) / "overlay.next" / "layout.core.py"
    nxt.parent.mkdir(parents=True, exist_ok=True)
    nxt.write_text(cand)
    try:
        design = load_board(board, core_path=nxt)
    except ValueError as exc:
        raise Refused([str(exc)])
    pl = place(design, name=st.name, base=board.parent / "layout" / st.name / "routed")
    if pl.error or pl.orient_error:
        raise Refused([f"placement refused the move (layout.core.py:{node.lineno}: {new}): {pl.error or pl.orient_error}"])
    old = {p.ref: p for p in st.poses}
    changed = [p for p in pl.poses if p.ref in old and (tuple(old[p.ref].at) != tuple(p.at) or old[p.ref].rot != p.rot or old[p.ref].layer != p.layer)]
    attached = _attached_to(getattr(design, "places", ()) or (), a.ref)
    accept = [x.strip() for x in (getattr(a, "accept", None) or "").split(",") if x.strip()]

    def why(ref: str) -> str | None:
        if ref == a.ref:
            return "named"
        if ref in attached:
            return f"attached: its Place(to={attached[ref]!r}) hangs it on {a.ref}"
        hit = next((pat for pat in accept if fnmatchcase(ref, pat)), None)
        return f"accepted (--accept {hit})" if hit else None

    def row(p) -> dict:
        return {"ref": p.ref, "from": {"at": _pt(old[p.ref].at), "rot": old[p.ref].rot, "layer": old[p.ref].layer}, "to": {"at": _pt(p.at), "rot": p.rot, "layer": p.layer}}

    others = [p for p in changed if why(p.ref) is None]
    if others:
        def pose_t(q) -> str:
            return f"({q.at[0]:g},{q.at[1]:g}) rot {q.rot:g}" + (f" on {q.layer}" if q.layer != pose.layer else "")

        raise Refused(
            [f"nothing was moved: placed again with layout.core.py:{node.lineno} as {new}, the placement moves {len(others)} part(s) the call does not name "
             f"and no Place(to=) hangs on {a.ref} (the board is placed as a whole: a relation's spot, a derived outline's edge groups and the fiducials follow the parts placed before them)"]
            + [f"{p.ref} would move from {pose_t(old[p.ref])} to {pose_t(p)}: {_place_text(cand, p.ref)}" for p in others]
        )
    fails = check_text(pl.job, emitted_text(design, pl, name=st.name))
    if fails:
        raise Refused([f"the place-only board fails its check after the move (layout.core.py:{node.lineno}: {new}): " + "; ".join(fails)])
    moved = [{**row(p), "why": why(p.ref)} for p in changed]
    before = _open_counts(ctx.scene)
    ov.parent.mkdir(parents=True, exist_ok=True)
    ov.write_text(cand)
    st.job, st.feet, st.poses, st.base_text = pl.job, pl.feet, list(pl.poses), pl.text
    # The outline, fiducial keepouts, silk marks and plane pours are drawn from the placement: after a move they
    # are the new placement's (the build fits the routed outline again; the gen's were the old placement's).
    from .layout_emit import stamp as _stamp
    from .route_native import plane_pours

    st.rest_gr = [*pl.graphics, *pl.marks]
    st.rest_cu = _stamp(design, [*pl.copper, *plane_pours(design, pl.job, st.name)])
    st.placement = _frozen(pl)
    st.moved[a.ref] = {"line": node.lineno, "place": new}
    ctx.design = design
    ctx.core_cu, ctx.core_gr = _core(design, board, st)
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(design, st, ctx.core_cu)
    after = _open_counts(ctx.scene)
    clash = _audit_rows(ctx, only_session=True)
    note = "the session board's outline, fiducial keepouts, silk marks and plane pours are now the new placement's (the build fits the routed outline again); the generated copper is the old placement's until `pcbc tool preview`"
    out = {"ok": True, "line": node.lineno, "place": new, "was": src_line[node.col_offset:node.end_col_offset], "note": note, "moved": moved,
           "placement": {"report": pl.report, "notes": pl.notes}, "clashes": clash, "open_before": before, "open_after": after}
    if replaced:
        out["replaced"] = replaced
    return out


# --- check -------------------------------------------------------------------------------------------


def _audit_rows(ctx: Ctx, only_session: bool = False) -> list[dict]:
    from .route_scene import ADVISORY, audit

    rows = []
    for sub, c in audit(ctx.scene):
        if c.rule in ADVISORY:
            continue
        hs, hi = ctx.handles.get(sub.id, ""), ctx.handles.get(c.item.id, "")
        if only_session and not (hs[:1] in ("g", "t") or hi[:1] in ("g", "t")):
            continue
        rows.append({"a": _item_doc(ctx, sub), "b": _item_doc(ctx, c.item), "rule": c.rule, "have_mm": _r(c.have), "need_mm": _r(c.need), "at": _pt(c.at), "why": c.why})
    return rows


def session_text(ctx: Ctx, entries=None, reserves=None) -> tuple[str, dict]:
    """The session's board emitted in memory, as the build of its locks emits it: the emit base and the poses, the
    candidate core (`layout.core.py` with every lock written as `commit` writes it, so the gates judge a lock as
    the build will: as core copper, by where it lies), and the generated objects — the gen file's pours, rule
    areas, drawings and role groups, and every "g" piece's own object — in the gen file's order. Returns (text,
    {uuid: handle})."""
    from copy import copy

    from .gen import assign_ids
    from .layout_emit import emit_board, uuid_of

    st = ctx.st
    name = st.name
    ents = st.entries if entries is None else entries
    core_cu, core_gr, line_h, _text = candidate_core(ctx, ents, reserves)
    gobjs = [e.obj for e in ents if e.origin == "g" and e.obj is not None]
    unnamed = [o for o in [*st.rest_cu, *st.rest_gr] if not o.id]
    if unnamed:
        assign_ids([o for o in unnamed if not hasattr(o, "f")], {o.id for o in [*core_cu, *core_gr, *gobjs, *st.rest_cu, *st.rest_gr] if o.id}, [o for o in unnamed if hasattr(o, "f")])
    cu = sorted([*st.rest_cu, *gobjs], key=_gen_line)
    ids = {o.id for o in [*core_cu, *core_gr, *cu, *st.rest_gr]}
    groups = []
    for g in st.gen_groups:
        members = tuple(m for m in g.f.get("members", ()) if m in ids)
        if members:
            g2 = copy(g)
            g2.f = {**g.f, "members": members}
            groups.append(g2)
    gr = sorted([*st.rest_gr, *groups], key=_gen_line)
    text = emit_board(st.base_text, st.poses, [*core_cu, *cu], [*core_gr, *gr], design=ctx.design, board=name)
    hmap = {uuid_of(c, name): line_h.get(_gen_line(c)) or ("c" + _line_of(c.where or "")) for c in [*core_cu, *core_gr] if getattr(c, "where", "")}
    hmap.update({uuid_of(e.obj, name): e.h for e in ents if e.origin == "g" and e.obj is not None})
    return text, hmap


FILL_GATES = (
    "a thermal land is not served: ",
    "a guard is not welded to its pour: ",
    "a plane stitch does not tie both planes: ",
    "a joint to a pour carries less than its station draws: ",
    "the planes the taps weld to: ",
)
"""The text gates that read a pour's fill: on the in-memory board (pours unfilled) they are not facts."""
CHAIN_GATE = "a declared path is not fed in its order: "
OPEN_FACT = "open: "
"""`check`'s connectivity line. A commit judges connectivity pad by pad against its baseline (`judge`), not this count."""


def _clash_fact(c: dict) -> str:
    return f"{c['rule']}: {c['a']['h'] or c['a']['owner']} [{c['a']['net']}] against {c['b']['h'] or c['b']['owner']} [{c['b']['net']}] at {c['at']}: {c['have_mm']} mm of {c['need_mm']} mm ({c['why']})"


def _touches_poly(shape, poly, edges) -> bool:
    """Does a convex copper shape (`route_geom.Shape`: its hull plus a radius) touch one filled polygon of KiCad's fill
    (any outline, seams included)? A hull point inside it, or an edge within the radius of the hull."""
    from .route_geom import aabb, hull_dist2
    from .route_verify import _in_poly

    x0, y0, x1, y1 = aabb(shape)
    if any(_in_poly(poly, p) for p in shape.pts):
        return True
    r2 = shape.r * shape.r
    for (ax, ay), (bx, by) in edges:
        if max(ax, bx) < x0 or min(ax, bx) > x1 or max(ay, by) < y0 or min(ay, by) > y1:
            continue
        if hull_dist2(((ax, ay), (bx, by)), shape.pts) <= r2:
            return True
    return False


def fill_islands(text: str) -> dict[tuple[str, str], list]:
    """{(net, layer): [(the island's outline, its bounding box, its edges)]}: the filled polygons of a board KiCad
    filled and saved (`route_verify.zones`), one per island."""
    from .route_verify import zones

    out: dict = {}
    for z in zones(text):
        for poly in z.polys:
            if len(poly) < 3:
                continue
            xs, ys = [p[0] for p in poly], [p[1] for p in poly]
            edges = list(zip(poly, poly[1:] + poly[:1]))
            out.setdefault((z.net, z.layer), []).append((poly, (min(xs), min(ys), max(xs), max(ys)), edges))
    return out


def pad_parts(sc, fill: dict | None = None) -> dict[str, list[list[str]]]:
    """{net: its pads in groups, one group per piece of copper that joins them} for every net whose pads are not all
    joined: `route_native.open_links(pads_only=True)`'s union, kept as groups of pads (a `(pad ...)` is one item).

    With `fill` (`fill_islands` of the board KiCad filled), a pour joins an item only where its fill reaches it: each
    island of a net's fill on a layer is one piece of copper, and it joins the items of that net on that layer whose
    copper it touches. Without it (the in-process board, no fill), a pour joins every item of its net on its layer.
    (ai-tools trial 5's checker, T10buck: R_FB_BOT.2 was judged joined through the B.Cu GND pour while KiCad's fill of
    that pour came back as 2 islands and KiCad counted GND unconnected.)"""
    from .route_geom import aabb
    from .route_native import _uf
    from .route_scene import _touch

    by_net: dict[str, list] = {}
    for it in sc.items:
        if it.net and it.kind in ("pad", "track", "via") and it.copper is not None:
            by_net.setdefault(it.net, []).append(it)
    out: dict[str, list[list[str]]] = {}
    for net, mine in sorted(by_net.items()):
        if fill is None:
            islands = [(L, None) for L in sorted({z.layer for z in sc.zone_rules if z.net == net})]
        else:
            islands = [(L, isl) for (n, L), isls in sorted(fill.items()) if n == net for isl in isls]
        find, union = _uf(len(mine) + len(islands))
        first: dict[tuple, int] = {}
        for i, a in enumerate(mine):
            if a.kind == "pad":
                key = (a.owner, a.block)
                if key in first:
                    union(first[key], i)
                else:
                    first[key] = i
            box = None
            for k, (L, isl) in enumerate(islands):
                if L not in a.layers:
                    continue
                if isl is None:
                    union(len(mine) + k, i)
                    continue
                poly, (px0, py0, px1, py1), edges = isl
                box = box or aabb(a.copper)
                r = a.copper.r
                if box[2] + r < px0 or box[0] - r > px1 or box[3] + r < py0 or box[1] - r > py1:
                    continue
                if _touches_poly(a.copper, poly, edges):
                    union(len(mine) + k, i)
            for j in range(i + 1, len(mine)):
                if _touch(a, mine[j]):
                    union(i, j)
        blocks: dict[str, set] = {}
        for a in mine:
            if a.kind == "pad":
                blocks.setdefault(a.owner, set()).add(a.block)
        groups: dict[int, set] = {}
        for i, a in enumerate(mine):
            if a.kind == "pad":
                # A pad number drawn as several pads is several items: each is named by its block only then.
                groups.setdefault(find(i), set()).add(a.owner if len(blocks[a.owner]) == 1 else f"{a.owner}[{a.block}]")
        if len(groups) > 1:
            out[net] = sorted(sorted(g) for g in groups.values())
    return out


UNCONNECTED_LINE = re.compile(r"^(?:\d+ unconnected item\(s\): |layout\.core\.py:\d+(?:, layout\.core\.py:\d+)*: unconnected: )")
"""The build's lines for KiCad's unconnected items: its count (`N unconnected item(s): ...`) and an item on a core line's
object (`layout.core.py:N: unconnected: ...`)."""

THERMAL_RANK = {"served": 0, "short": 1, "bare": 2, "none": 3, "adrift": 4}
"""A thermal land's verdicts (`route_verify.ThermalArray.verdict`), best first: a commit may not move a land down."""


FIELDS: dict[str, tuple[str, str]] = {
    # Every field the build reports, and what a commit does with it (ai-tools round 6: "enumerate every field the
    # build reports and state for each: ranked, must-not-change, or reported-only, with the reason"). `ranked`: a
    # commit whose build is worse on it is refused (`judge`, by the profile field named). `must-not-change`: a commit
    # cannot change it, and one whose build does is refused. `reported`: carried or left in the build record, not
    # compared, for the reason given. `tests/test_tool.py` holds every key of a real build's record to this table, so
    # a field the build adds is classified before a commit can ignore it.
    # The route step (`build.route_verdict`'s entry):
    "route.stage": ("reported", "the record's name"),
    "route.pcb": ("reported", "a path"),
    "route.core": ("reported", "a path"),
    "route.gen": ("reported", "a path; the gen itself is the preview's, shown before the commit (`preview`)"),
    "route.router": ("must-not-change", "`native` on every build (docs/direction.md §5); compared as the gate field `router`"),
    "route.switches": ("must-not-change", "the build switches (`--router`, `--patterns`, `route_native.build_switches`): a session runs every build with the ones it was opened with (`open_switches`), so the candidate's and the baseline's are the same; compared as the field `switches`"),
    "route.error": ("reported", "the build's error: its parts are the facts the fields below compare (unrouted, moves, the DRC counts, every gate's `also:` line)"),
    "route.place": ("reported", "the place stage's notes about the layout, carried into the route step; facts, not failures"),
    "route.core_objects": ("reported", "the number of core objects: it grows with every line a commit writes, by definition"),
    "route.outline": ("ranked", "`outline` (the rect the fit draws on Edge.Cuts) and `outline_box` (the routing box R): a side further out than the baseline's refuses (r4's refuter, O1buck: one GND via lock grew buck's bottom edge 1.49 mm, 545 -> 585 mm2, and was written; the rect was reported because Place lines move parts on purpose, which a lock does not). A commit with Place lines may grow the board as far as the build of its moves alone does (`excused_outline_rows`, reported as `outline_grown_by_moves`); `source` is board.py's"),
    "route.notes_outline": ("reported", "notes on the derived outline's sides; the rect is ranked"),
    "route.lock_passes": ("reported", "the adoption passes: the last one locks every core line by construction (`layout_job.route_in_passes`)"),
    "route.adopted": ("reported", "which gen lines a core line adopted: bookkeeping of the locks"),
    "route.locked": ("reported", "the locks the last pass held: bookkeeping"),
    "route.fanout": ("reported", "the escape vias the fanout laid; their copper is judged by every gate"),
    "route.patterns": ("reported", "a census of the patterns' copper (segments, vias, mm)"),
    "route.pattern_moves": ("reported", "as `route.refusals`"),
    "route.omitted": ("reported", "what each Omit kept out; an Omit that keeps nothing out is refused by `noop_omits`"),
    "route.notes": ("reported", "style notes; every one that states a failure is also a gate's fact"),
    "route.refusals": ("reported", "a pattern's refusal hands its link to the router: the copper laid instead is judged by every gate, and a link nothing lays is ranked as `unrouted`, `router_open` and `unconnected` (round 6's R1node: `tap GND: U1.49` refused, GND 55 open). A refusal on a net the commit's own lines join is no defect (blinky: `hop LED` finds no candidate beside the AI's locked LED); carried as `refusals`"),
    "route.refused": ("reported", "the refusals counted per pattern; ranked one by one as `refusals`"),
    "route.pattern_links": ("reported", "links the patterns joined, a census"),
    "route.links": ("reported", "[routed, total] links per net in the router's plan; the open ones are ranked as `router_open` and `unconnected`"),
    "route.pattern_nets": ("reported", "a census per net"),
    "route.order": ("reported", "the router's net order"),
    "route.route_stats": ("reported", "timings and the router's internal counts; its open links are ranked as `router_open`"),
    "route.layout_check": ("ranked", "`layout_check`: its fails (a property check); its notes are reported"),
    "route.emitted": ("reported", "a census of what was emitted"),
    "route.unrouted": ("ranked", "`unrouted`: a net the baseline routes and the candidate does not"),
    "route.moves": ("reported", "one error per open link, worded with routing numbers that move with any change; the open links are ranked as `unrouted`, `router_open` and `unconnected`"),
    "route.drc_warnings": ("reported", "a count derived from `drc_by_type`, which is ranked"),
    "route.drc_by_type": ("ranked", "`drc` by count per type and `drc_items` item by item: a new item on a commit line refuses whatever the count (round 6's S1buck). The canary rule's item is left out of both (`canary`, reported): it fires on purpose, once its one net has copper, and its silence is the gate's own fact"),
    "route.geometry": ("reported", "KiCad's track_angle and track_segment_length counts, a subset of `drc_by_type`"),
    "route.soft": ("reported", "the soft rules' hits, a subset of `rules`"),
    "route.rules": ("reported", "every pcbc rule's hits are KiCad DRC items, ranked by type and item by item (`drc`, `drc_items`); a rule's own count repeats them (c3_usb: pcbc_geometry_angles 26 against 16 is track_angle 26 against 16); carried as `rules`"),
    "route.unconnected_nets": ("reported", "the nets KiCad calls open; their items are ranked per net as `unconnected`"),
    "route.open_links": ("ranked", "`router_open` and `unconnected`, per net"),
    "route.router_open_kicad_closed": ("reported", "nets the router left open that KiCad finds joined; a disagreement the other way is a gate fact"),
    "route.copper": ("reported", "`verified` or KiCad's and the build's own checks, which are gate facts (`copper_fails`)"),
    "route.planes": ("ranked", "`islands` per plane and the plane gate's facts; `area_mm2` is reported: the build gates on no area, and every track on a plane's layer takes some (S1buck: 474.78 -> 474.66 mm2)"),
    "route.grid": ("ranked", "the grid rules' counts (origins off the 0.05 mm grid, segments off 0/45/90 degrees, pads entered off their axes); each failure is a fact of the build's verdict (`copper_fails`, named by its line), ranked as a gate fact"),
    "route.copper_bar": ("ranked", "`bar`: per net, the segments off 0/45/90 degrees and the micro segments (the owner's 0/45/90 rule); its lengths and detours are reported (a cost, and the path gates judge budgets)"),
    "route.leftover": ("reported", "the core copper census: it grows with every core line, by definition"),
    "route.same_net_slots": ("ranked", "`slots`: same-net slivers per net and layer"),
    "route.chains": ("ranked", "its fails are gate facts; `checked` is the same verdict per net"),
    "route.pairs": ("ranked", "its fails are gate facts, ranked by uncoupled length and skew (`MEASURES`)"),
    "route.returns": ("ranked", "`returns`: per net, the vias whose return path is not served, and the vias the rules mispredicted; the build gates on none of it (R-Z4 V), and a commit may not add one"),
    "route.parallel": ("ranked", "its fails are gate facts"),
    "route.tee_leads": ("ranked", "its fails are gate facts (a tee's lead carrying more than its copper is rated for); `leads`, each lead's solved and sized current, is reported"),
    "route.thermal": ("ranked", "`thermal` per land and its fails as gate facts; `via_in_pad` is reported (a via in an IC's pad of its own net is filled and capped, which fab accepts); `blockers` is ranked as the fab gate's facts (`fab`)"),
    "route.guards": ("ranked", "its fails are gate facts"),
    "route.planes_stitched": ("ranked", "its fails are gate facts"),
    "route.bridges": ("ranked", "its fails are gate facts"),
    "route.junctions": ("ranked", "every row is a gate fact"),
    "route.switch_copper": ("reported", "decision 2 (owner, 2026-10-01): a switch node's area is measured and reported, never a gate"),
    "route.loop_inductance": ("reported", "docs/direction.md §0.4c: each Loop()'s and decap loop's inductance (an upper bound, nH) or the fact that stands in for it, measured and never a gate until a rail declares the ripple and transient its budget is derived from"),
    "route.necks": ("reported", "every pad neck, listed; a narrow piece that is not one is the fab ampacity gate's fact"),
    "route.neck_refusals": ("ranked", "each is the fab ampacity gate's fact (`fab.ampacity`)"),
    "route.path_lengths": ("ranked", "the length gate's facts, ranked by routed mm (`MEASURES`)"),
    "route.pour_joints": ("ranked", "`joints` per station, and the joint gate's facts"),
    "route.via_budgets": ("ranked", "the budget gate's facts, ranked by vias (`MEASURES`)"),
    "route.orientation": ("ranked", "its fails and silk_mask are gate facts; its rows are reported"),
    "route.fab": ("ranked", "fab's gates that read the board's text, run with nets open (`build.fab_gates`): via-in-pad blockers, vias on no-via links, ampacity, the CPL's rotation, as gate facts; `bottleneck` ranked as `power` (what each declared rail carries, and its verdict)"),
    "route.canary": ("reported", "set only when the canary net is unrouted: then KiCad's length rule has nothing to measure"),
    "route.time": ("reported", "timings"),
    # The build's record (`build_job`):
    "build.board": ("reported", "a path"),
    "build.layout": ("reported", "a path"),
    "build.plan": ("must-not-change", "the stages run; every commit's build runs to the route stage"),
    "build.steps": ("reported", "the stages' records, classified one by one here"),
    "build.error": ("reported", "the route step's error, its parts compared as above"),
    "build.outline": ("ranked", "as `route.outline`"),
    "build.gen": ("reported", "a path"),
    "build.unrouted": ("ranked", "as `route.unrouted`"),
    "build.errors": ("reported", "as `route.moves`"),
    "build.moves": ("reported", "as `route.moves`"),
    "build.drc": ("reported", "KiCad's counts as `drc_by_type` has them, which is ranked"),
    "build.time": ("reported", "timings"),
    # The stages before route, built for the candidate as for the baseline:
    "check.*": ("ranked", "a check fail is the build's error, and a candidate whose build errors is refused (`build_error`)"),
    "sch.*": ("reported", "the schematic is board.py's: no layout.core.py line reaches it"),
    "place.*": ("reported", "a commit's Place lines move parts on purpose; the preview names every pose the build changes (`placed`), and the routed board's gates judge the result"),
    # fab's record (`fab.fab_job`), which needs every net routed, and what of it runs at the route stage:
    "fab.via_in_pad_blockers": ("ranked", "run at the route stage (`build.fab_gates`), a gate fact"),
    "fab.no_via_violations": ("ranked", "run at the route stage, a gate fact"),
    "fab.ampacity": ("ranked", "run at the route stage, a gate fact"),
    "fab.path_copper": ("ranked", "run at the route stage inside `fab.ampacity`"),
    "fab.ampacity_bottleneck": ("ranked", "run at the route stage, as `power`"),
    "fab.power_moves": ("reported", "derived from `ampacity_bottleneck`, which is ranked; a gate only under PCBC_STRICT_POWER"),
    "fab.necks": ("reported", "as `route.necks`"),
    "fab.cpl": ("reported", "each part's CPL row; the failing rows are ranked"),
    "fab.cpl_fails": ("ranked", "run at the route stage, a gate fact"),
    "fab.via_in_pad": ("reported", "as `route.thermal.via_in_pad`"),
    "fab.thermal": ("reported", "the route stage's thermal rows, ranked there"),
    "fab.silk": ("reported", "hidden references and unprinted library marks are notes; the orientation and silk_mask gates run at the route stage and are ranked there"),
    "fab.drc_copper_errors": ("reported", "KiCad's copper errors at the stackup's floor: the route stage's DRC errors are the same function at the same floor (`netcheck.check_copper`), ranked there; fab's board adds only its fiducials"),
    "fab.unconnected": ("reported", "KiCad's unconnected items: ranked per net at the route stage"),
    "fab.unrouted": ("reported", "ranked at the route stage"),
    "fab.fiducials": ("reported", "place puts the fiducials on these boards (FID keepouts in the scene) and fab inserts none where place did; no core line adds or removes a footprint"),
    "fab.fiducial_spots_refused": ("reported", "as `fab.fiducials`"),
    "fab.bom_rows": ("reported", "board.py's parts: no layout.core.py line adds or removes one"),
    "fab.missing_lcsc": ("reported", "board.py's parts"),
    "fab.bom_not_in_cpl": ("reported", "board.py's parts"),
    "fab.check": ("reported", "`pcbc check` on the job: the build's check stage, ranked as `check.*`"),
    "fab.copper_equal": ("reported", "fab's own copy of the routed board against it: a fact about fab, not about the layout"),
    "fab.gerbers": ("reported", "fab's export"),
    "fab.dates_pinned": ("reported", "fab's export"),
    "fab.outline_rect": ("reported", "the route stage's rect, which fab draws: ranked there as `route.outline`"),
    "fab.outline_source": ("reported", "as `route.outline`"),
    "fab.steps": ("reported", "fab's kicad-cli runs"),
    "fab.drc_floor_mm": ("reported", "the stackup's"),
}

CANARY_ITEM = "rule 'pcbc_canary'"
"""How KiCad's DRC item names the canary rule (`netcheck`'s own test for it)."""

RETURN_OK = "served"
"""`route_verify.return_vias`' verdict for a via whose return current has its reference across the change."""


def _rows_of(fails) -> list[str]:
    return [f for f in fails or () if isinstance(f, str)]


def verdict_profile(ctx: Ctx, out: dict, text: str) -> dict:
    """What a commit is judged by: the build's own verdict (`build.route_verdict`, every gate run) on a board the build
    of a layout.core.py made, as fields a second build's can be compared with field by field (`FIELDS` says where each
    field of the build's record goes) —
      `gate`: every fact the verdict states: each text gate's facts (path physics, thermal lands, pour joints, guards,
        plane stitches, the plane gate, fab's gates that read the text, ...), one line per fact, and KiCad's and the
        build's own checks (the netlist against board.py's, DRC errors, the emitted board against its Python, the
        router's open nets against KiCad's);
      `drc`: KiCad's DRC items by severity and type (warnings included); `drc_items`: each item by what it is
        (severity, type, the items it names by description and position) with the core lines it names;
      `unconnected`: KiCad's unconnected items by net; `router_open`: the router's open links by net; `islands`: the
        filled planes' islands, by net and layer; `thermal`: each land's verdict and barrels; `joints`: each station's
        joint to its pour, in vias and amps; `parts`: the pads of each net, grouped by the copper that joins them on
        KiCad's fill (`pad_parts`); `power`: what each declared rail's copper carries
        and its verdict (fab's ledger); `returns`: per net and verdict the vias whose return is not served, and the
        mispredicted ones; `bar`: per net the segments off 0/45/90 degrees and the micro ones; `slots`: same-net
        slivers per net and layer; `unrouted`; `layout_check`: the property check's fails; `router`; `outline` (the
        rect the fit draws on Edge.Cuts) and `outline_box` (the routing box), a side grown refusing. `refusals` (each
        pattern refusal's key) and `rules` (each pcbc rule's hits) are carried to be read.
    `area_mm2` (each plane's filled area), `unconnected_lines` (the build's lines for KiCad's unconnected items, which
    name items KiCad does not choose alike from run to run) and `build_error` are carried to be read, not ranked."""
    e = out["entry"]
    facts = [head + f for head, fl in out.get("gate_fails") or () for f in fl] + list(out.get("copper_fails") or ())
    seen: set = set()
    facts = [f for f in facts if not (f in seen or seen.add(f))]
    # KiCad's unconnected items are counted by net (`unconnected`, and `parts` names the pads): which two items an
    # item names is not stable between two runs of KiCad on the same board (measured, trial 6: T10buck's candidate,
    # built twice, named a core line's via in one run and not in the other), so their lines are read, not compared.
    loose = [f for f in facts if UNCONNECTED_LINE.match(f)]
    gate = [f for f in facts if not UNCONNECTED_LINE.match(f)]
    by_type = dict(e.get("drc_by_type") or {})
    links = e.get("open_links") or {}
    planes = e.get("planes") or {}
    thermal = {a["pad"]: {"verdict": a["verdict"], "got": a["got"], "want": a["want"], "rise_c": a["rise_c"], "budget_c": a["budget_c"]} for a in (e.get("thermal") or {}).get("arrays") or ()}
    joints = {f"{j['net']} {j['station']}": {"vias": j["vias"], "needed": j["needed"], "carries": j["carries"], "amps": j["amps"], "line": j.get("line")} for j in e.get("pour_joints") or ()}
    returns: dict[str, int] = {}
    for r in (e.get("returns") or {}).get("vias") or ():
        if r.get("verdict") != RETURN_OK:
            k = f"{r.get('net')} {r.get('verdict')}"
            returns[k] = returns.get(k, 0) + 1
    for m in (e.get("returns") or {}).get("mispredicted") or ():
        k = f"mispredicted {m.get('net', '') if isinstance(m, dict) else m}"
        returns[k] = returns.get(k, 0) + 1
    bar: dict[str, int] = {}
    for net, row in ((e.get("copper_bar") or {}).get("nets") or {}).items():
        for f in ("off45", "micro"):
            if row.get(f):
                bar[f"{net} {f}"] = int(row[f])
    slots: dict[str, int] = {}
    for r in e.get("same_net_slots") or ():
        k = f"{r.get('net')} {r.get('layer')}"
        slots[k] = slots.get(k, 0) + 1
    refusals = sorted({f"{r.get('pattern')} {r.get('net')}: {r.get('what')} ({r.get('rule')})" for r in e.get("refusals") or ()})
    # The canary rule fires on purpose (`dru.py` E.17: its item proves KiCad parsed pcbc's rules; its silence is a gate fact
    # of its own). It measures one net, and fires only once that net has copper: a commit that routes the canary net of a
    # build that left it open (every net open with `--router off`: blinky's LED, the router trial's arm B) is not worse.
    drc = {k: n for k, n in sorted(by_type.items()) if k != "unconnected"}
    items = list(out.get("drc_items") or ())
    canary = [it for it in items if CANARY_ITEM in (it.get("text") or "")]
    for it in canary:
        k = f"{(it.get('severity') or '').lower()}:{it.get('type')}"
        if drc.get(k):
            drc[k] -= 1
            if not drc[k]:
                del drc[k]
    return {
        "gate": gate,
        "drc": drc,
        "drc_items": [{"id": it["id"], "lines": it.get("lines") or [], "text": it.get("text", "")} for it in items if it not in canary],
        "canary": len(canary),
        "unconnected": dict(sorted((links.get("kicad") or {}).items())),
        "router_open": dict(sorted((links.get("router") or {}).items())),
        "islands": dict(planes.get("islands") or {}),
        "thermal": thermal,
        "joints": joints,
        "parts": pad_parts(ctx.scene, fill_islands(text)),
        "rules": {k: n for k, n in sorted((e.get("rules") or {}).items()) if n and k != "pcbc_canary"},  # the canary fires on purpose
        "power": dict((e.get("fab") or {}).get("bottleneck") or {}),
        "returns": dict(sorted(returns.items())),
        "bar": dict(sorted(bar.items())),
        "slots": dict(sorted(slots.items())),
        "refusals": refusals,
        "unrouted": list(out.get("unrouted") or e.get("unrouted") or ()),
        "outline": list((e.get("outline") or {}).get("rect") or ()),
        "outline_box": list((e.get("outline") or {}).get("R") or ()),
        "layout_check": _rows_of((e.get("layout_check") or {}).get("fails")),
        "router": e.get("router") or "",
        "switches": dict(e.get("switches") or {}),
        "core_drc_notes": list(e.get("core_drc_notes") or ()),
        "unconnected_lines": loose,
        "area_mm2": dict(planes.get("area_mm2") or {}),
        "build_error": (out.get("error") or "")[:2000],
    }


_NUM = None


def _mask(f: str) -> str:
    """A fact with its numbers written as `#` (not the digits of a name: `J1.A6`, `USB_DP`, `R_FB_TOP.1` stay): one gate's
    fact about one thing, whatever it measures."""
    import re

    global _NUM
    if _NUM is None:
        _NUM = re.compile(r"(?<![\w.])-?\d+(?:\.\d+)?(?![\w])")
    return _NUM.sub("#", f)


MEASURES = {
    "a path is longer than its length_mm": (r"([\d.]+) mm of routed copper",),
    "a differential pair is not coupled": (r"uncoupled ([\d.]+) mm", r"skew ([\d.]+) mm"),
    "a via budget is exceeded": (r"(\d+) vias count against",),
}
"""The gates whose facts carry a number that grows as the board gets worse (the routed length, the uncoupled length
and the skew, the via count). A fact of another gate that changes is judged a change, not ranked."""


def _measures(f: str):
    import re

    head = f.split(": ", 1)[0]
    pats = MEASURES.get(head)
    if pats is None:
        return None
    out = []
    for pat in pats:
        m = re.search(pat, f)
        if m is None:
            return None
        out.append(float(m.group(1)))
    return out


AS_IS = "the build of layout.core.py as it is"


def _count_rows(field: str, what, base: dict, cand: dict) -> list[dict]:
    """A count of the verdict (`drc`, `unconnected`, `router_open`, `islands`) larger than the baseline's: one row per
    key. A plane the baseline fills and the candidate does not is a row too."""
    rows = []
    b, c = base.get(field) or {}, cand.get(field) or {}
    for k, n in sorted(c.items()):
        was = b.get(k, 1 if field == "islands" else 0)
        if n > was:
            rows.append({"key": f"{field}:{k}", "kind": "count", "fact": what(k, n, b.get(k, 0)), "baseline": None})
    if field == "islands":
        for k in sorted(set(b) - set(c)):
            rows.append({"key": f"{field}:{k}", "kind": "count", "fact": f"the {k.replace(' ', ' plane on ', 1)} is not filled on this commit's build; {AS_IS} fills it in {b[k]} island(s)", "baseline": None})
    return rows


def judge(base: dict, cand: dict, lines=None) -> dict:
    """The candidate's verdict against the baseline's (the build of layout.core.py as it is), field by field
    (`verdict_profile`). `worse`: a gate fact that is new, has a larger number, or (an unranked gate's) changed; a DRC
    item type, a net's unconnected items or open links, or a plane's islands counted more; a thermal land whose verdict
    is lower or that has fewer barrels; a station's joint to its pour with fewer vias or carrying less; pads the
    baseline's copper joins and the candidate's leaves apart. `same` (a gate fact present and unchanged in the
    baseline), `better` (the same fact with no number larger), `gone` (a baseline fact the candidate does not have).
    Each `worse` row carries a key that names it across builds (`attribute`).

    KiCad's DRC items are compared item by item as well as by count (round 6's checker, S1buck: track_angle 2 before
    and after, the two at 97 degrees on generated SW copper gone and two new 90 degree corners on the commit's own EN
    lines): an item the baseline has not (`drc_items`, by its identity) that names an object of a commit line refuses.
    `lines` is the commit's lines (`layout.core.py:N` in the candidate); None (an attribution build, whose lines are
    numbered otherwise) takes every core line. An item the baseline has not that names no core line is the router's
    copper moving, and is held by the counts. Then the fields of fab's gates and the build's ledgers (`FIELDS`): what
    each rail carries and its verdict, vias whose return is not served, segments off 0/45/90 and micro ones,
    same-net slivers, unrouted nets and the property check's fails."""
    worse, same, better = [], [], []
    bset = set(base.get("gate", ()))
    bkey: dict[str, list[str]] = {}
    for f in base.get("gate", ()):
        bkey.setdefault(_mask(f), []).append(f)
    seen = set()
    for f in cand.get("gate", ()):
        if f in bset:
            same.append(f)
            seen.add(f)
            continue
        k = _mask(f)
        was = bkey.get(k)
        if not was:
            worse.append({"key": "gate:" + k, "kind": "new", "fact": f, "baseline": None})
            continue
        mf = _measures(f)
        rank = []
        for b in was:
            mb = _measures(b)
            if mf is None or mb is None or len(mf) != len(mb):
                rank.append(("changed", b))
            elif any(x > y + 1e-4 for x, y in zip(mf, mb)):
                rank.append(("worse", b))
            else:
                rank.append(("better", b))
        best = next((r for r in rank if r[0] == "better"), rank[0])
        seen.add(best[1])
        if best[0] == "better":
            better.append({"fact": f, "baseline": best[1]})
        else:
            worse.append({"key": "gate:" + k, "kind": best[0], "fact": f, "baseline": best[1]})
    # KiCad's counts. A DRC item a core line's object carries is named by that line (`core_drc_notes`): the notes the
    # baseline has not are quoted with the count they raise.
    bnotes = {_mask(x) for x in base.get("core_drc_notes", ())}
    notes = [x for x in cand.get("core_drc_notes", ()) if _mask(x) not in bnotes]

    def drc_fact(k, n, was):
        sev, _, kind = k.partition(":")
        said = [x for x in notes if f": {kind}: " in x]
        return f"KiCad DRC: {n} {sev} item(s) of type {kind} on this commit's build, {was} on {AS_IS}" + (f"; on core lines: {'; '.join(said[:4])}" + (f" (+{len(said) - 4} more)" if len(said) > 4 else "") if said else "")

    worse += _count_rows("drc", drc_fact, base, cand)
    worse += _count_rows("unconnected", lambda k, n, was: f"KiCad: {n} unconnected item(s) on {k} on this commit's build, {was} on {AS_IS}", base, cand)
    worse += _count_rows("router_open", lambda k, n, was: f"the router leaves {n} open link(s) on {k} on this commit's build, {was} on {AS_IS}", base, cand)
    worse += _count_rows("islands", lambda k, n, was: f"the {k.replace(' ', ' plane on ', 1)} is {n} islands on this commit's build, {was} on {AS_IS} (D.5)", base, cand)
    for pad, t in sorted((cand.get("thermal") or {}).items()):
        b = (base.get("thermal") or {}).get(pad)
        if b is None:
            continue
        if THERMAL_RANK.get(t["verdict"], 9) > THERMAL_RANK.get(b["verdict"], 9) or t["got"] < b["got"]:
            worse.append({"key": f"thermal:{pad}", "kind": "thermal", "fact": f"thermal {pad}: {t['got']} of {t['want']} barrel(s), {t['rise_c']:g} C of a {t['budget_c']:g} C budget ({t['verdict']}) on this commit's build; {AS_IS} has {b['got']}, {b['rise_c']:g} C ({b['verdict']})", "baseline": None})
    for k, j in sorted((cand.get("joints") or {}).items()):
        b = (base.get("joints") or {}).get(k)
        if b is None:
            continue
        if j["vias"] < b["vias"] or j["carries"] < b["carries"] - 1e-6:
            worse.append({"key": f"joint:{k}", "kind": "joint", "fact": f"the joint of {k} to its pour (Path line {j.get('line')}): {j['vias']} via(s) carrying {j['carries']:g} A of the {j['amps']:g} A it supplies on this commit's build; {AS_IS} has {b['vias']} via(s), {b['carries']:g} A", "baseline": None})
    bparts = base.get("parts", {})
    for net, groups in sorted(cand.get("parts", {}).items()):
        where = {p: k for k, g in enumerate(groups) for p in g}
        olds = bparts.get(net) or [sorted(where)]  # a net the baseline joins whole: its pads are one group
        for old in olds:
            split = sorted({where[p] for p in old if p in where})
            if len(split) < 2:
                continue
            parts = [sorted(p for p in old if where.get(p) == k) for k in split]
            show = " | ".join(", ".join(g[:4]) + (f" +{len(g) - 4} more" if len(g) > 4 else "") for g in parts)
            joined = ", ".join(old[:6]) + (f" +{len(old) - 6} more" if len(old) > 6 else "")
            worse.append({"key": f"open:{net}:{old!r}", "kind": "open", "fact": f"open: {net}: {AS_IS} joins {joined}; this commit's build leaves them apart in {len(parts)} groups ({show}), on KiCad's fill", "baseline": None})
    worse += _item_rows(base, cand, lines)
    for k, r in sorted((cand.get("power") or {}).items()):
        b = (base.get("power") or {}).get(k)
        if b is None:
            continue
        from .build import BOTTLENECK_RANK

        if BOTTLENECK_RANK.get(r.get("verdict"), 9) > BOTTLENECK_RANK.get(b.get("verdict"), 9) or (r.get("carries") or 0.0) < (b.get("carries") or 0.0) - 1e-3:
            worse.append({"key": f"power:{k}", "kind": "power", "fact": f"power {k}: its copper carries {r.get('carries'):g} A of {r.get('amps'):g} A ({r.get('verdict')}, {r.get('where')}) on this commit's build; {AS_IS}: {b.get('carries'):g} A ({b.get('verdict')}) (fab's ledger, ampacity.power_bottlenecks)", "baseline": None})
    worse += _count_rows("returns", lambda k, n, was: f"returns: {n} via(s) on {k.split(' ', 1)[0]} whose return is {k.split(' ', 1)[1]} on this commit's build, {was} on {AS_IS} (route_verify.return_vias)", base, cand)
    worse += _count_rows("bar", lambda k, n, was: f"{k.split(' ', 1)[0]}: {n} {'segment(s) off 0/45/90 degrees' if k.endswith('off45') else 'micro segment(s)'} on this commit's build, {was} on {AS_IS} (copper_bar)", base, cand)
    worse += _count_rows("slots", lambda k, n, was: f"{k.split(' ', 1)[0]}: {n} same-net sliver(s) on {k.split(' ', 1)[1]} on this commit's build, {was} on {AS_IS} (route_verify.same_net_slots)", base, cand)
    for n in sorted(set(cand.get("unrouted") or ()) - set(base.get("unrouted") or ())):
        worse.append({"key": f"unrouted:{n}", "kind": "new", "fact": f"{n} is unrouted on this commit's build; {AS_IS} routes it", "baseline": None})
    for f in sorted(set(cand.get("layout_check") or ()) - set(base.get("layout_check") or ())):
        worse.append({"key": f"layout_check:{_mask(f)}", "kind": "new", "fact": f"layout_check: {f}", "baseline": None})
    worse += _outline_rows(base, cand)
    if base.get("router") and cand.get("router") != base.get("router"):
        worse.append({"key": "router", "kind": "changed", "fact": f"the build's router is {cand.get('router')!r}; {AS_IS}: {base.get('router')!r}", "baseline": None})
    if base.get("switches") and cand.get("switches") != base.get("switches"):
        worse.append({"key": "switches", "kind": "changed", "fact": f"the build's switches are {cand.get('switches')!r}; {AS_IS}: {base.get('switches')!r}", "baseline": None})
    gone = [f for f in base.get("gate", ()) if f not in seen]
    return {"worse": worse, "same": same, "better": better, "gone": gone}


OUTLINE_GROWN_MM = 1e-3
"""A side of the board this much further out than the baseline's has grown (the fit's numbers carry 4 decimals)."""

OUTLINES = (("outline", "outline (Edge.Cuts)"), ("outline_box", "routing box"))
"""The verdict's two board rects (`verdict_profile`): the outline the route stage fits and draws on Edge.Cuts, and the
routing box the placement derives (a derived outline's R, `pcb_place`; a declared outline has none)."""


def grown_sides(was, now) -> dict:
    """{side: mm further out} for each side of the rect `now` (x0, y0, x1, y1) outside `was`'s by more than
    `OUTLINE_GROWN_MM`; empty when either is missing."""
    if len(was or ()) != 4 or len(now or ()) != 4:
        return {}
    out = {}
    for k, side in enumerate(("left", "top", "right", "bottom")):
        d = (now[k] - was[k]) if k >= 2 else (was[k] - now[k])
        if d > OUTLINE_GROWN_MM:
            out[side] = round(d, 4)
    return out


def _rect_text(r) -> str:
    return f"({r[0]:g},{r[1]:g})-({r[2]:g},{r[3]:g})"


def _outline_rows(base: dict, cand: dict) -> list[dict]:
    """The board grown: a side of the candidate's outline or routing box further out than the baseline's (r4's refuter,
    O1buck: one GND via lock 0.54 mm past buck's drawn bottom edge, and the router's copper to reach it, grew Edge.Cuts
    1.49 mm, 545 -> 585 mm2, and the commit wrote it with ok:true: the rect was carried, not ranked). A derived outline
    is the smallest that fits the design (docs/direction.md §2), so a lock may not make it larger; a Place line may, on
    purpose, as far as the build of the commit's moves alone does (`excused_outline_rows`)."""
    rows = []
    for field, what in OUTLINES:
        b, c = base.get(field) or [], cand.get(field) or []
        # one row per side, so a build without each group names the lines that move that side (a move south and a lock
        # east are two causes, of two sides)
        for side, d in grown_sides(b, c).items():
            rows.append({"key": f"{field}:{side}", "kind": "outline", "field": field, "side": side, "fact": f"the board's {what} spans {_rect_text(c)} on this commit's build; {AS_IS}: {_rect_text(b)} ({side} +{d:g} mm; + is outward)", "baseline": None})
    return rows


MEASURED_TYPES = ("length_out_of_range", "skew_out_of_range", "diff_pair_uncoupled_length_too_long", "diff_pair_gap_out_of_range", "too_many_vias")
"""KiCad's DRC types that read a path rule's number (a length, a skew, an uncoupled length, a gap, a via count): the
item names the net's copper and its measure, so a commit that improves the number still makes a new item. They are
ranked by the gates that state those numbers (`MEASURES`: the length, pair and via budget gates) and by count, not item
by item. KiCad's canary rule (`pcbc_canary`) fires on purpose wherever the canary net has copper: it proves the rule
file parses (`netcheck.check_copper`), and its item is never a defect."""


def _item_rows(base: dict, cand: dict, lines=None) -> list[dict]:
    """KiCad's DRC items the candidate has more of than the baseline (by `drc_items` identity, counted), that name an
    object of a commit line (`lines`; None: any core line): one row each, naming the lines and the item. The types
    that read a path rule's number and the canary are left to their gates and counts (`MEASURED_TYPES`)."""
    from collections import Counter

    have = Counter(it["id"] for it in base.get("drc_items") or ())
    rows: list[dict] = []
    nth: Counter = Counter()
    for it in cand.get("drc_items") or ():
        kind = it["id"].split(" | ", 1)[0].partition(":")[2]
        if kind in MEASURED_TYPES or "rule 'pcbc_canary'" in (it.get("text") or ""):
            continue
        if have[it["id"]] > 0:
            have[it["id"]] -= 1
            continue
        on = [ln for ln in it.get("lines") or () if lines is None or ln in lines]
        if not on:
            continue
        # KiCad reports one corner twice, the same two tracks each time (S1buck): the second is its own row.
        nth[it["id"]] += 1
        rows.append({"key": f"drc_item:{it['id']}" + (f" #{nth[it['id']]}" if nth[it["id"]] > 1 else ""), "kind": "new", "fact": f"KiCad DRC: {', '.join(on)}: {it['text']} — a new item on this commit's lines; {AS_IS} has no such item", "baseline": None, "lines": list(on)})
    return rows


def _session_base(ctx: Ctx, restore=(), staged=None) -> str:
    """The session's layout.core.py text (the overlay, its moves) with `restore`'s lines put back as the file has them,
    and the staged lines (`staged`, default the session's) removed."""
    real = ctx.board.parent / "layout.core.py"
    rtext = real.read_text() if real.exists() else ""
    ov = _overlay(ctx.board)
    lines = (ov.read_text() if ov.exists() else rtext).split("\n")
    rlines = rtext.split("\n")
    for ln in restore:
        if 1 <= ln <= len(lines) and ln <= len(rlines):
            lines[ln - 1] = rlines[ln - 1]
    drop = set(ctx.st.staged if staged is None else staged)
    return "\n".join(t for i, t in enumerate(lines, 1) if i not in drop)


def _variant_ctx(ctx: Ctx, name: str, *, calls=(), restore=(), staged=None, base: str | None = None, locks: bool = True) -> Ctx:
    """A copy of the session with some of the commit's lines left out: the locks of `calls`, the moves whose lines are
    `restore`d, the staged lines kept (`staged=[]`), or, with `base` and `locks=False`, the file as it is and no lock."""
    from .language import load_board

    st = pickle.loads(pickle.dumps(ctx.st, protocol=5))
    drop = set(calls)
    if not locks:
        st.entries = [e for e in st.entries if e.origin != "t"]
        st.reserves, st.omits, st.moved = [], [], {}
    else:
        st.entries = [e for e in st.entries if not (e.origin == "t" and e.call in drop)]
        st.reserves = [r for r in st.reserves if r.get("call") not in drop]
        st.omits = [o for o in st.omits if o.get("call") not in drop]
    if staged is not None:
        st.staged = list(staged)
        # The staged lines are back in the file's text: the locks `uncommit` made of them, unchanged since, are those
        # very lines, so they go from the session copy (else the variant would hold each twice).
        back = {int(ln) for ln in restore}
        st.entries = [e for e in st.entries if not (e.origin == "t" and e.link.startswith("uncommit layout.core.py:") and int(e.link.rsplit(":", 1)[1]) in back and e.ident_piece == e.piece)]
        st.reserves = [r for r in st.reserves if r.get("line") not in back]
        st.omits = [o for o in st.omits if o.get("line") not in back]
    text = base if base is not None else _session_base(ctx, restore=restore, staged=staged)
    d = session_dir(ctx.board) / "variants" / name / "core"
    d.mkdir(parents=True, exist_ok=True)
    (d / "layout.core.py").write_text(text)
    try:
        design = load_board(ctx.board, core_path=d / "layout.core.py")
    except ValueError as exc:
        raise Refused([f"layout.core.py without {name} does not load: {exc}"])
    core_cu, core_gr = _core(design, ctx.board, st)
    sc, handles, core_tracks = _scene(design, st, core_cu)
    return Ctx(ctx.board, design, st, core_cu, core_gr, sc, handles, core_tracks, 0.0, base=text)


STEP_FILE = "step.pkl"
VERDICT_FILE = "verdict.json"


def build_verdict(ctx: Ctx, d: Path, design=None) -> dict:
    """The build's own verdict on the board `build_of` wrote under `d`: `build.route_verdict`, the function the build
    runs after its route stage (KiCad's fill and DRC, the netlist, the emitted board against its Python, the router's
    open links against KiCad's, the plane gate, every text gate), with `complete` so every gate runs; as
    `verdict_profile`'s fields, on `ctx` (which shows that build). It refills and saves the board as the build does.
    Run once per build: the profile is kept beside it (`verdict.json`), and `build_of` empties the directory it builds
    into. A board with no KiCad has no verdict, and a commit is refused."""
    from .build import route_verdict
    from .language import load_board

    cache = d / VERDICT_FILE
    if cache.exists():
        return json.loads(cache.read_text())
    t0 = time.perf_counter()
    step = pickle.loads((d / STEP_FILE).read_bytes())
    if design is None:
        design = load_board(ctx.board, core_path=d / "core" / "layout.core.py")
    objs = step.pop("layout_objects", None)
    placed = step.pop("placed_text", None)
    entry = {"stage": "route", **step}
    entry.pop("copper_uuids", None)
    out = route_verdict(design, d / "layout.kicad_pcb", step, entry, name=ctx.st.name, objs=objs, placed_text=placed, complete=True)
    if out.get("kicad_missing"):
        raise Refused([f"a commit is judged by the build's own verdict, and the build's verdict needs KiCad: {out['error']}"])
    prof = verdict_profile(ctx, out, (d / "layout.kicad_pcb").read_text())
    prof["verdict_s"] = _r(time.perf_counter() - t0, 3)
    cache.write_text(json.dumps(prof, default=str))
    return prof


def _built_profile(ctx2: Ctx, name: str) -> dict:
    """The build of a variant (`build_of`, under `tool/variants/<name>/build/`), shown in its session copy, and the
    build's verdict on it (`build_verdict`). A variant's build measures no blockers of an open link (`lift=False`): that
    is the open link's move text, which the verdict carries and never ranks (`verdict_profile`'s `build_error`)."""
    t0 = time.perf_counter()
    d = session_dir(ctx2.board) / "variants" / name / "build"
    got = build_of(ctx2, d=d, lift=False)
    step = got.get("step") or {}
    err = got.get("error") or step.get("error")
    if err:
        return {"error": str(err), "s": _r(time.perf_counter() - t0, 3)}
    adopt(ctx2, got)
    return {**build_verdict(ctx2, d, design=got["design"]), "s": _r(time.perf_counter() - t0, 3)}


def candidate_profile(ctx: Ctx) -> dict:
    """The build's verdict on the board the session shows (its preview: the build of the file the commit writes). A
    session showing the last build (`open`, no lock since) shows the build of the file as it is: the baseline."""
    pv = ctx.st.preview or {}
    if pv.get("source") == "build":
        return baseline_profile(ctx)[0]
    return build_verdict(ctx, Path(pv["board"]).parent)


def baseline_profile(ctx: Ctx) -> tuple[dict, str]:
    """The build's verdict on the build of layout.core.py as it is on disk, kept per file sha: the one the session
    holds (the last commit's: the verdict on its preview, which is the build of the file it wrote), or else a build of
    the file now (`tool/variants/baseline/`, `build_of` and `build_verdict`: the route stage and KiCad, once per file).
    Returns (the profile, where it came from)."""
    real = ctx.board.parent / "layout.core.py"
    rtext = real.read_text() if real.exists() else ""
    sha = _sha_text(rtext)
    rest = _rest_sha(ctx.board)
    b = ctx.st.baseline or {}
    if b.get("core") == sha and b.get("rest") == rest and "gate" in b:
        return b, b.get("source", "held")
    prof = _built_profile(_variant_ctx(ctx, "baseline", base=rtext, locks=False, staged=[]), "baseline")
    if prof.get("error"):
        raise Refused([f"the build of layout.core.py as it is (the baseline a commit is judged against) refuses: {prof['error']}"])
    ctx.st.baseline = {**prof, "core": sha, "rest": rest, "source": f"built at call t{ctx.st.calls} ({prof['s']} s)"}
    return ctx.st.baseline, ctx.st.baseline["source"]


def _rest_sha(board: Path) -> str:
    """One hash of every input but layout.core.py the session recorded at `open`, re-read now (board.py, the part files,
    the modules, the files loading board.py and layout.core.py opened, pcbc's code): a baseline is held for one core sha
    *and* this, never for the core sha alone (r5b refute: `baseline_profile` reused a baseline built before a file
    board.py reads changed)."""
    from .trace import code_sha, sha as trace_sha

    was = _stamp_doc(board).get("inputs") or {}
    root = Path(board).resolve().parent
    now = {"board": _sha(board), "code": code_sha()}
    for key in ("parts", "modules", "reads", "core_reads"):
        for name in sorted(was.get(key) or {}):
            path = Path(name) if Path(name).is_absolute() else root / name
            now[f"{key}:{name}"] = trace_sha(str(path))
    return _sha_text(json.dumps(now, sort_keys=True))


def commit_groups(ctx: Ctx, rows) -> list[dict]:
    """The commit's change, in groups a build can leave out one at a time: the locks of each tool call (as the lines the
    commit writes, by their line in the candidate), each move (its Place line), and the lines `uncommit` staged."""
    st = ctx.st
    call_of = {e.h: e.call for e in st.entries if e.origin == "t"}
    call_of.update({r["h"]: r.get("call", 0) for r in st.reserves})
    call_of.update({o["h"]: o.get("call", 0) for o in st.omits})
    groups: dict = {}
    for n, h, line in rows:
        c = call_of.get(h, 0)
        g = groups.setdefault(("call", c), {"label": f"the locks of call t{c}", "calls": [c], "lines": []})
        g["lines"].append({"line": n, "h": h, "text": line})
    out = [groups[k] for k in sorted(groups)]
    for ref, m in sorted(st.moved.items()):
        out.append({"label": f"the move of {ref}", "ref": ref, "restore": [m["line"]], "lines": [{"line": m["line"], "h": "", "text": m["place"]}]})
    if st.staged:
        real = ctx.board.parent / "layout.core.py"
        rl = (real.read_text() if real.exists() else "").split("\n")
        out.append({"label": "the lines uncommit takes out", "staged": [], "restore": list(st.staged), "lines": [{"line": ln, "h": "", "text": rl[ln - 1]} for ln in st.staged if ln <= len(rl) and rl[ln - 1].strip()]})
    return out


def _lines_said(g: dict) -> str:
    ns = [x["line"] for x in g["lines"]]
    span = f"layout.core.py:{ns[0]}" if len(ns) == 1 else (f"layout.core.py:{ns[0]}-{ns[-1]}" if ns == list(range(ns[0], ns[-1] + 1)) else "layout.core.py:" + ",".join(map(str, ns)))
    hs = [x["h"] for x in g["lines"] if x["h"]]
    return f"{g['label']}, {span}" + (f" ({', '.join(hs)})" if hs else "") + (" as the commit writes them" if "calls" in g else (" as the file has them" if "staged" in g else ""))


JOBS_ENV = "PCBC_TOOL_JOBS"
"""How many attribution builds `commit` runs at once (`attribute`): a whole number, at least 1. Unset: up to 4, one fewer
than the machine's CPUs."""


def tool_jobs() -> int:
    v = os.environ.get(JOBS_ENV)
    if v:
        try:
            return max(1, int(v))
        except ValueError:
            raise Refused([f"{JOBS_ENV}={v!r}: the number of attribution builds run at once is a whole number"])
    return max(1, min(4, (os.cpu_count() or 2) - 1))


def _span(ks) -> str:
    """Group numbers (0-based in, 1-based out) as runs: `1-3+7`."""
    ns = sorted(k + 1 for k in ks)
    out, i = [], 0
    while i < len(ns):
        j = i
        while j + 1 < len(ns) and ns[j + 1] == ns[j] + 1:
            j += 1
        out.append(str(ns[i]) if i == j else f"{ns[i]}-{ns[j]}")
        i = j + 1
    return "+".join(out)


def group_nets(ctx: Ctx, g: dict) -> set[str] | None:
    """The nets a group of the commit's lines lays copper on (its locks', reserved spots' and Omits' nets); for a move, the
    nets of the moved part's pads; None for the lines `uncommit` takes out (any net)."""
    st = ctx.st
    if "calls" in g:
        hs = {x["h"] for x in g["lines"]}
        nets = {e.piece.net for e in st.entries if e.h in hs} | {r["net"] for r in st.reserves if r["h"] in hs} | {o["net"] for o in st.omits if o["h"] in hs}
        return {n for n in nets if n}
    if g.get("ref"):
        return {it.net for it in ctx.scene.items if it.kind == "pad" and it.net and it.owner.split("@")[0].split(".")[0] == g["ref"]}
    return None


_KEY_NET = re.compile(r"^(?:unconnected|router_open|unrouted|open|islands|bar|slots|joint):([^ :]+)")
_LINE_REF = re.compile(r"layout\.core\.py:(\d+)")
_DRC_COUNT = re.compile(r"^KiCad DRC: (\d+) \S+ item\(s\) of type \S+ on this commit's build, (\d+) on ")
_BAR_MICRO = re.compile(r"^\S+: (\d+) micro segment\(s\) on this commit's build, (\d+) on ")


def fact_nets(w: dict, nets: set[str]) -> set[str]:
    """The nets a worse row is about: the one its key names (`unconnected:GND`, `bar:CC2 micro`, ...), else every net of
    `nets` its fact names as a word."""
    m = _KEY_NET.match(w["key"])
    if m:
        return {m.group(1)}
    return {n for n in nets if re.search(rf"(?<![\w.]){re.escape(n)}(?![\w])", w["fact"])}


def _variant_job(board: str, st_bytes: bytes, name: str, calls, restore, staged, switches) -> dict:
    """One attribution build in a worker process (`attribute`): the session copy, built and judged as `_built_profile`."""
    st = pickle.loads(st_bytes)
    ctx = Ctx(Path(board), None, st, [], [], None, {}, [], 0.0)
    with switch_env(switches):
        try:
            return _built_profile(_variant_ctx(ctx, name, calls=calls, restore=restore, staged=staged), name)
        except Refused as exc:  # its facts, not the exception: it does not cross a process whole
            return {"error": "; ".join(exc.facts), "s": 0.0}


def _orphan_watch(parent: int) -> None:
    """A worker's initializer: a thread that ends the worker once its parent is gone (a killed commit leaves no build
    running behind it)."""
    import threading

    def watch() -> None:
        while os.getppid() == parent:
            time.sleep(1.0)
        os._exit(1)

    threading.Thread(target=watch, daemon=True).start()


def _without(ctx: Ctx, groups: list[dict], sets) -> dict:
    """{set of group indices: the verdict profile of the build of the candidate without those groups' lines}, the builds
    run at once in up to `tool_jobs()` processes. A build that refuses is `{"error": ...}`."""
    specs = []
    for S in sets:
        name = f"without-{_span(S)}"
        calls = [c for k in sorted(S) for c in groups[k].get("calls", ())]
        restore = [ln for k in sorted(S) for ln in groups[k].get("restore", ())]
        staged = [] if any("staged" in groups[k] for k in S) else None
        specs.append((S, name, calls, restore, staged))
    jobs = min(tool_jobs(), len(specs))
    out: dict = {}
    if jobs <= 1:
        for S, name, calls, restore, staged in specs:
            try:
                out[S] = _built_profile(_variant_ctx(ctx, name, calls=calls, restore=restore, staged=staged), name)
            except Refused as exc:
                out[S] = {"error": "; ".join(exc.facts), "s": 0.0}
        return out
    import multiprocessing
    from concurrent.futures import ProcessPoolExecutor

    st_bytes = pickle.dumps(ctx.st, protocol=5)
    with ProcessPoolExecutor(max_workers=jobs, mp_context=multiprocessing.get_context("spawn"), initializer=_orphan_watch, initargs=(os.getpid(),)) as pool:
        futs = {pool.submit(_variant_job, str(ctx.board), st_bytes, name, calls, restore, staged, dict(ctx.st.switches or {})): S for S, name, calls, restore, staged in specs}
        for f, S in futs.items():
            out[S] = f.result()
    return out


def _new_item_nets(base: dict, cand: dict, kind: str) -> set[str]:
    """The nets KiCad's DRC items of `kind` (`warning:track_angle`) name that the candidate has and the baseline has not
    (by identity, counted, as `_item_rows`), wherever they lie: `Track [BOOT] on F.Cu ...` names BOOT."""
    from collections import Counter

    have = Counter(it["id"] for it in base.get("drc_items") or ())
    nets: set[str] = set()
    for it in cand.get("drc_items") or ():
        if have[it["id"]] > 0:
            have[it["id"]] -= 1
            continue
        if it["id"].split(" | ", 1)[0] == kind:
            nets |= set(re.findall(r"\[([^\]]+)\]", it["id"]))
    return nets


def attribute(ctx: Ctx, groups: list[dict], base: dict, worse: list[dict], cand: dict | None = None) -> dict:
    """Which of the commit's groups of lines make each worse fact. Returns {"causes": {key: [cause]}, "how": {key: how},
    "builds": [...], "rounds": n}, a cause a list of group indices (one group, or several left out together).

    With one group, that group (the baseline is the file without it). Else, with no build:
      - a fact that names the commit's lines (a KiCad DRC item on them, a gate fact naming `layout.core.py:N`): the groups
        holding those lines (how `lines`);
      - a rise in a KiCad DRC count, or in a net's micro segments (`copper_bar`; KiCad's track_segment_length items, both
        under 0.2 mm), that the new items of that type (on that net) on the commit's lines account for: their groups.
    The rest by builds of the candidate without some of its groups (`_without`; the baseline is the build without all of
    them, so it needs none), round by round, each round's builds at once (how `builds`):
      1. per fact, without the groups on the nets it is about (`fact_nets`, `group_nets`; a move: its part's nets; a DRC
         count: the nets its new items name, `_new_item_nets`), and without every other group;
      2. a set of groups whose absence clears a fact is halved, each half built without, down to one group: a group whose
         absence alone clears it is a cause; where neither half's does, the set is (how `together`, left out together).
    Every set whose absence clears a fact is searched, so a group whose absence alone clears it is found wherever it is
    (provided leaving out more lines never brings back a fact leaving out fewer cleared).
    One-out per group (r4) cost a build per group: 28 builds of about 4.5 minutes each for trial 3's c3_usb arm A."""
    t0 = time.perf_counter()
    causes: dict = {w["key"]: [] for w in worse}
    how: dict = {}
    builds: list = []
    if len(groups) == 1:
        for w in worse:
            causes[w["key"]] = [[0]]
            how[w["key"]] = "one group"
        return {"causes": causes, "how": how, "builds": builds, "rounds": 0, "wall_s": 0.0}
    at_line = {x["line"]: k for k, g in enumerate(groups) for x in g["lines"]}
    rest = []
    for w in worse:
        ns = [int(x.rsplit(":", 1)[1]) for x in w.get("lines") or ()] if w["key"].startswith("drc_item:") else [int(n) for n in _LINE_REF.findall(w["fact"])]
        ks = sorted({at_line[n] for n in ns if n in at_line})
        if ks:
            causes[w["key"]] = [[k] for k in ks]
            how[w["key"]] = "lines"
        else:
            rest.append(w)
    for w in list(rest):
        if w["key"].startswith("drc:"):
            m = _DRC_COUNT.match(w["fact"])
            head = "drc_item:" + w["key"][4:] + " |"
            on = ""
        elif w["key"].startswith("bar:") and w["key"].endswith(" micro"):
            # copper_bar's micro segments are KiCad's track_segment_length items (both: under 0.2 mm, `dru.py`)
            m = _BAR_MICRO.match(w["fact"])
            head = "drc_item:warning:track_segment_length |"
            on = f"[{w['key'][4:-6]}]"
        else:
            continue
        if m is None:
            continue
        items = [x for x in worse if x["key"].startswith(head) and on in x["key"] and how.get(x["key"]) == "lines"]
        if items and len(items) >= int(m.group(1)) - int(m.group(2)):
            ks = sorted({c[0] for x in items for c in causes[x["key"]]})
            causes[w["key"]] = [[k] for k in ks]
            how[w["key"]] = "items"
            rest.remove(w)
    if not rest:
        return {"causes": causes, "how": how, "builds": builds, "rounds": 0, "wall_s": _r(time.perf_counter() - t0, 3)}
    ALL = frozenset(range(len(groups)))
    left: dict = {ALL: set()}  # the build without every group is the baseline: nothing is worse

    def test(sets) -> None:
        todo = [S for S in dict.fromkeys(sets) if S not in left]
        if not todo:
            return
        for S, prof in _without(ctx, groups, todo).items():
            label = "; ".join(groups[k]["label"] for k in sorted(S))
            if prof.get("error"):
                builds.append({"without": label, "groups": _span(S), "error": prof["error"], "s": prof.get("s")})
                left[S] = {w["key"] for w in worse}
                continue
            got = {x["key"] for x in judge(base, prof)["worse"]}
            builds.append({"without": label, "groups": _span(S), "worse_left": sorted(got & set(causes)), "s": prof.get("s")})
            left[S] = got

    gnets = [group_nets(ctx, g) for g in groups]
    every = set().union(*(n for n in gnets if n is not None))
    first: dict = {}
    for w in rest:
        # a DRC count's own nets: those its new items name (`Track [BOOT]`), on the commit's lines or not
        fn = _new_item_nets(base, cand or {}, w["key"][4:]) & every if w["key"].startswith("drc:") else set()
        fn = fn or fact_nets(w, every)
        S = frozenset(k for k in ALL if gnets[k] is None or gnets[k] & fn) if fn else ALL
        first.setdefault(S or ALL, set()).add(w["key"])
    rounds = 0
    split = {S: ALL - S for S in first if S != ALL}
    if split:
        rounds += 1
        test([x for S, C in split.items() for x in (S, C)])
    nodes = []
    for S, keys in first.items():
        C = split.get(S)
        if C is None:
            nodes.append((ALL, keys))
            continue
        cs, cc = keys - left[S], keys - left[C]
        if cs:
            nodes.append((S, cs))
        if cc:
            nodes.append((C, cc))
        for k in keys - cs - cc:
            causes[k].append(sorted(ALL))
            how[k] = "together"
    while nodes:
        plan, want = [], []
        for S, keys in nodes:
            if len(S) == 1:
                for k in keys:
                    causes[k].append(sorted(S))
                    how[k] = "builds"
                continue
            ks = sorted(S)
            A, B = frozenset(ks[: len(ks) // 2]), frozenset(ks[len(ks) // 2:])
            plan.append((S, keys, A, B))
            want += [A, B]
        if not plan:
            break
        rounds += 1
        test(want)
        nodes = []
        for S, keys, A, B in plan:
            ca, cb = keys - left[A], keys - left[B]
            for k in keys - ca - cb:
                causes[k].append(sorted(S))
                how[k] = "together" if how.get(k) != "builds" else "builds"
            if ca:
                nodes.append((A, ca))
            if cb:
                nodes.append((B, cb))
    return {"causes": causes, "how": how, "builds": builds, "rounds": rounds, "wall_s": _r(time.perf_counter() - t0, 3)}


def _is_move(g: dict) -> bool:
    return "restore" in g and "calls" not in g and "staged" not in g


def _outward(a, b):
    """The rect holding both (x0, y0, x1, y1) rects; either alone when the other is missing."""
    if len(a or ()) != 4:
        return list(b or ())
    if len(b or ()) != 4:
        return list(a)
    return [min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3])]


def excused_outline_rows(worse: list[dict], base: dict, cand: dict, moves: dict | None) -> list[dict]:
    """The board-grown rows (`_outline_rows`) the commit's moves account for: the candidate's rect lies inside the one
    holding the baseline's and that of the build of the commit's moves alone (`moves`: its verdict profile, every lock
    left out). A Place line moves a part on purpose and a derived outline follows it (blinky's D1 by 0,2 grows the bottom
    2.7 mm, and so does the LED lock that follows it: a build without either still grows, so no one group is its cause);
    a lock may not grow the board past what the moves make it (r4's refuter, O1buck). None (no move, or no build of the
    moves) excuses nothing."""
    if not moves:
        return []
    return [w for w in worse if w["kind"] == "outline" and w["side"] not in grown_sides(_outward(base.get(w["field"]), moves.get(w["field"])), cand.get(w["field"]))]


def _moves_profile(ctx: Ctx, groups: list[dict]) -> dict:
    """The build's verdict on the build of the commit's moves alone: every lock group and the lines uncommit takes out
    left out (those back as the file has them), the Place lines kept."""
    calls = [c for g in groups if "calls" in g for c in g["calls"]]
    staged = [ln for g in groups if "staged" in g for ln in g.get("restore", ())]
    ctx2 = _variant_ctx(ctx, "moves-only", calls=calls, restore=staged, staged=[] if staged else None)
    return _built_profile(ctx2, "moves-only")


def commit_verdict(ctx: Ctx, rows) -> dict:
    """A commit judged by difference (the lead, trial 4): the build the commit makes (the board the session shows, its
    preview) against the build of layout.core.py without this commit's lines (the baseline). Both are judged by the
    build's own verdict (`build_verdict`: the function the build runs after its route stage, KiCad's fill and DRC
    included; the lead, trial 6), compared field by field (`judge`). Every field that is new or worse there, on any
    net, refuses, with the lines that make it; a fact present and unchanged in the baseline does not. (Trial 4's
    checker: a split by net name let a commit's own Omit open CC2; trial 5's: a subset of the build's gates let a
    commit split a plane, bare a thermal land, halve a pour joint and add DRC warnings, all written with ok:true.)"""
    base, src = baseline_profile(ctx)
    key = [fingerprint(ctx), (ctx.st.preview or {}).get("gen") or "", base.get("core", "")]
    if (ctx.st.verdict or {}).get("key") == key:
        return {**ctx.st.verdict["result"], "cached": f"the verdict of call t{ctx.st.verdict['call']} (the same board and baseline)"}
    out = _commit_verdict(ctx, rows, base, src)
    ctx.st.verdict = {"key": key, "call": ctx.st.calls, "result": out}
    return out


def _commit_verdict(ctx: Ctx, rows, base: dict, src: str) -> dict:
    cand = candidate_profile(ctx)
    mine = {f"layout.core.py:{n}" for n, _h, _x in rows} | {f"layout.core.py:{m['line']}" for m in (ctx.st.moved or {}).values() if m.get("line")}
    v = judge(base, cand, mine)
    measured = {k: {"now": a, "baseline": (base.get("area_mm2") or {}).get(k)} for k, a in sorted((cand.get("area_mm2") or {}).items()) if a != (base.get("area_mm2") or {}).get(k)}
    doc = {"baseline": {"source": src, "core": base.get("core", "")[:12]}, "facts_in_the_baseline": v["same"], "facts_changed_not_worse": v["better"], "facts_the_commit_clears": v["gone"],
           "measured_not_ranked": {"plane_area_mm2": measured}, "time": {"baseline_s": base.get("s"), "baseline_verdict_s": base.get("verdict_s"), "candidate_verdict_s": cand.get("verdict_s")}, "profile": cand}
    if not v["worse"]:
        return {**doc, "refuse": []}
    groups = commit_groups(ctx, rows)
    worse = v["worse"]
    if any(w["kind"] == "outline" for w in worse) and any(_is_move(g) for g in groups):
        # a commit of moves alone is its own build of the moves
        mv = cand if all(_is_move(g) for g in groups) else _moves_profile(ctx, groups)
        doc["time"]["moves_only_s"] = mv.get("s")
        if mv.get("error"):
            doc["moves_only"] = {"error": mv["error"]}
        else:
            doc["moves_only"] = {k: mv.get(k) for k, _w in OUTLINES}
            excused = excused_outline_rows(worse, base, cand, mv)
            doc["outline_grown_by_moves"] = [w["fact"] + f"; the build of the commit's moves alone spans {_rect_text(mv[w['field']])}" for w in excused]
            for w in worse:
                if w["kind"] == "outline" and w not in excused and len(mv.get(w["field"]) or ()) == 4:
                    w["fact"] += f"; the build of the commit's moves alone: {_rect_text(mv[w['field']])}"
            worse = [w for w in worse if w not in excused]
            if not worse:
                return {**doc, "refuse": []}
    att = attribute(ctx, groups, base, worse, cand) if groups else {"causes": {w["key"]: [] for w in worse}, "how": {}, "builds": [], "rounds": 0, "wall_s": 0.0}
    facts, rows_out = [], []
    for w in worse:
        what = {"new": "new: the build of layout.core.py as it is has no such fact", "worse": f"worse: the build of layout.core.py as it is has: {w['baseline']}", "changed": f"changed, and this gate's numbers are not ranked: the build of layout.core.py as it is has: {w['baseline']}", "open": "new"}.get(w["kind"], "worse than the build of layout.core.py as it is")
        cause = sorted(att["causes"].get(w["key"], []), key=lambda c: (len(c), c))
        kind = att["how"].get(w["key"])
        cs = [groups[k] for c in cause for k in c]
        if kind == "one group":
            why = f"the commit's one group of lines: {_lines_said(cs[0])}"
        elif kind == "lines":
            why = "it is on these of the commit's lines (the fact names them): " + "; ".join(_lines_said(g) for g in cs)
        elif kind == "items":
            why = "the new items of this type on the commit's lines (each its own fact) account for the rise: " + "; ".join(_lines_said(g) for g in cs)
        elif cause:
            single = [groups[c[0]] for c in cause if len(c) == 1]
            joint = [c for c in cause if len(c) > 1]
            parts = []
            if single:
                parts.append("it goes when any one of these is left out: " + "; ".join(_lines_said(g) for g in single))
            for c in joint:
                parts.append("it goes when these are left out together, and stays when either half of them is: " + "; ".join(_lines_said(groups[k]) for k in c))
            why = " | ".join(parts) + " (builds of the candidate without groups of its lines, halved down from the groups on its nets)"
        else:
            why = f"no build of the candidate without some of its {len(groups)} groups of lines clears it: " + "; ".join(_lines_said(g) for g in groups)
        facts.append(f"{w['fact']} ({what}); {why}")
        rows_out.append({**{k: w[k] for k in ("kind", "fact", "baseline")}, "lines": [x for g in cs for x in g["lines"]], "groups": [g["label"] for g in cs], "attributed_by": kind or "none"})
    doc["time"]["attribution_s"] = att.get("wall_s")
    doc["time"]["attribution_builds"] = len(att["builds"])
    return {**doc, "refuse": facts, "worse": rows_out, "attribution": {"rounds": att["rounds"], "jobs": tool_jobs(), "builds": att["builds"]}}


def _roots(ctx: Ctx) -> list:
    """The board's own `components/` for the CPL gate (`build.fab_gates`), as the build finds it."""
    return [p / "components" for p in ctx.board.resolve().parents if (p / "components").is_dir()][:1]


def cmd_check(ctx: Ctx, a) -> dict:
    from .build import text_gates
    from .compile import compile_design
    from .layout_job import roles_doc
    from .route_verify import verify_copper

    t = {}
    t0 = time.perf_counter()
    now = _open_counts(ctx.scene)
    t["connectivity_s"] = _r(time.perf_counter() - t0, 4)
    t0 = time.perf_counter()
    clash = _audit_rows(ctx)
    t["audit_s"] = _r(time.perf_counter() - t0, 4)
    t0 = time.perf_counter()
    item_of = {h: ctx.scene.items[i] for i, h in ctx.handles.items()}
    mine = [(e, item_of[e.h]) for e in ctx.st.entries if e.origin == "t"]
    ver = verify_copper(ctx.scene, [e.piece for e, _ in mine], ctx.st.job.constraints, ids=[it.id for _, it in mine]) if mine else []
    t["verify_s"] = _r(time.perf_counter() - t0, 4)
    t0 = time.perf_counter()
    text, _h = session_text(ctx)
    t["emit_s"] = _r(time.perf_counter() - t0, 4)
    t0 = time.perf_counter()
    doc = roles_doc(text)
    cs = compile_design(ctx.design).constraints
    gates, gate_fails = text_gates(text, ctx.design, doc, cs, unrouted=sorted(now), roots=_roots(ctx))
    # The grid rules the build's route verdict asks of the board (`route_grid.board_grid_failures`), on the session board:
    # every origin on the 0.05 mm grid, every segment 0, 45 or 90 degrees and every pad entered straight through its
    # centre, each named by its handle.
    from .route_grid import board_grid_failures

    grid = board_grid_failures(text, where_of=_h.get, specs=getattr(ctx.design, "places", ()))
    t["gates_s"] = _r(time.perf_counter() - t0, 4)
    # A poured net's copper joins through its pour's fill, which the in-memory board does not have: a chain
    # fact on such a net is KiCad's to judge (`pcbc tool kicad`), as are the gates that read a fill.
    poured = {c.net for c in [*ctx.core_cu, *ctx.st.rest_cu] if c.kind == "pour" and c.net and not c.keepout}
    fails: dict = {}
    filled_only: dict = {}
    for head, fl in gate_fails:
        for f in fl:
            fill = head in FILL_GATES or (head == CHAIN_GATE and f.split(" ", 1)[0] in poured)
            (filled_only if fill else fails).setdefault(head.rstrip(": "), []).append(f)
    facts = []
    if not preview_current(ctx):
        facts.append(_stale_fact(ctx))
    if now:
        facts.append(OPEN_FACT + ", ".join(f"{n} {k}" for n, k in sorted(now.items())))
    facts += [_clash_fact(c) for c in clash]
    facts += [f"{h}: {x}" for h, fl in fails.items() for x in fl]
    facts += grid
    return {
        "ok": True,
        "verdict": "in-process: clean" if not facts else f"in-process: {len(facts)} fact(s)",
        "facts": facts,
        "open": now,
        "open_at_open": ctx.st.open0,
        "preview": _preview_doc(ctx),
        "clearance": clash,
        "self_check": ver,
        "self_check_note": "verify_copper over the tool's pieces: the patterns' self-check (octilinear legs, turns, lanes); the batch does not hold router copper to it, so it is reported, not a fact",
        "gates": fails,
        "grid": grid,
        "lengths": gates.get("path_lengths"),
        "necks": gates.get("necks"),
        "time": t,
        "needs_fill": filled_only,
        "note": "the gates that read a pour's fill (planes, thermal, guards, stitches, pour joints) are judged by `pcbc tool kicad` on KiCad's filled board; here they read an unfilled one and are listed under needs_fill, not as facts",
    }


def cmd_kicad(ctx: Ctx, a) -> dict:
    from .build import _plane_gate
    from .compile import compile_design
    from .layout_job import roles_doc
    from .netcheck import check_copper
    from .project import write_sidecars

    text, by_uuid = session_text(ctx)
    out = session_dir(ctx.board) / "board.kicad_pcb"
    out.parent.mkdir(parents=True, exist_ok=True)
    write_sidecars(ctx.design, compile_design(ctx.design), out, name=ctx.st.name)
    out.write_text(text)
    gate = check_copper(ctx.design, out)
    saved = out.read_text()
    doc = roles_doc(saved)
    planes = _plane_gate(saved, doc, ctx.design)
    from .build import text_gates

    _g, gate_fails = text_gates(saved, ctx.design, doc, compile_design(ctx.design).constraints, unrouted=sorted(_open_counts(ctx.scene)), planes_fails=planes["fails"], roots=_roots(ctx))
    gates = {head.rstrip(": "): fl for head, fl in gate_fails if fl}
    # The grid rules, asked of the board KiCad saved as the build's route verdict asks them (`route_grid`).
    from .route_grid import board_grid_failures

    grid = board_grid_failures(saved, where_of=by_uuid.get, specs=getattr(ctx.design, "places", ()))
    import re

    items = []
    for it in gate.get("items") or ():
        hs = {by_uuid[u] for u in it["uuids"] if u in by_uuid}
        hs |= {f"pad:{ref}.{num}" for num, ref in re.findall(r"\[Pad (\S+) \[[^\]]*\] of (\S+) on", it["text"])}
        items.append({**it, "handles": sorted(hs)})
    errs = [x for x in items if x["severity"] == "error"]
    return {
        "ok": True,
        "verified": bool(gate["ok"] and not gates and not grid),
        "board": str(out),
        "drc_errors": [{"text": x["text"], "handles": x["handles"], "pos": x["pos"]} for x in errs],
        "unconnected": gate.get("unconnected"),
        "unconnected_by_net": gate.get("unconnected_by_net"),
        "fails": gate["fails"],
        "planes": planes["fails"],
        "gates": gates,
        "grid": grid,
        "by_type": gate.get("by_type"),
        "warnings": [{"text": x["text"], "handles": x["handles"]} for x in items if x["severity"] != "error" and x["handles"]],
    }


# --- preview, lock, commit, uncommit, reserve ----------------------------------------------------------


def _frozen(pl):
    """A placement as the session keeps it: its emit base built, the design reference dropped (pickled)."""
    _ = pl.text
    pl._emit = None
    return pickle.loads(pickle.dumps(pl, protocol=5))


def _key(o) -> tuple:
    from .layout_job import adopt_key

    return repr(adopt_key(o))  # a pour's fields hold dicts and lists: compared by their text


def _obj_doc(o) -> dict:
    if o.kind == "via":
        return {"kind": "via", "net": o.net, "at": _pt(o.at), "size": _r(o.size or 0), "drill": _r(o.drill or 0)}
    if o.kind in ("seg", "arc"):
        return {"kind": o.kind, "net": o.net, "layer": o.layer, "a": _pt(o.a), "b": _pt(o.b), "w": _r(o.width or 0)}
    return {"kind": o.kind, "net": o.net, "layer": o.layer or list(o.layers or ())}


def build_of(ctx: Ctx, d: Path | None = None, lift: bool = True) -> dict:
    """The build of the candidate, in process: `layout.core.py` as `commit` would write it, placed (`place_native.place`,
    as the build places it: core copper sets a derived outline's routing box) and routed by `layout_job`, the build's
    own route stage — patterns, fanout, taps, the router, stitching, relax, prune, merge, the adoption passes, the
    outline fit — writing its gen and its board under `tool/preview/`. Nothing a build reads is written. Returns the
    record; `preview` adopts it."""
    import shutil

    from .language import load_board
    from .layout_job import layout_job
    from .place_native import place
    from .project import layout_dir

    st = ctx.st
    t0 = time.perf_counter()
    text, rows = candidate_text(ctx)
    d = session_dir(ctx.board) / "preview" if d is None else Path(d)
    if d.exists():
        shutil.rmtree(d)
    (d / "core").mkdir(parents=True)
    (d / "core" / "layout.core.py").write_text(text)
    try:
        design = load_board(ctx.board, core_path=d / "core" / "layout.core.py")
    except ValueError as exc:
        raise Refused([f"the session's locks as layout.core.py lines do not load: {exc}"])
    pl = place(design, name=st.name, base=layout_dir(ctx.board) / "routed")
    if pl.error or pl.orient_error:
        return {"error": f"placement refused: {pl.error or pl.orient_error}", "text": text}
    kept = _frozen(pl)
    t_place = time.perf_counter() - t0
    step = layout_job(design, out=d / "layout.kicad_pcb", board=ctx.board, name=st.name, placement=pl, lift=lift)
    if not step.get("error"):
        # The build's verdict on this board (`build_verdict`) reads the route stage's own record, as the build does.
        (d / STEP_FILE).write_bytes(pickle.dumps(step, protocol=5))
    return {"step": step, "text": text, "rows": rows, "placement": kept, "design": design, "gen": d / "layout.gen.py", "board": d / "layout.kicad_pcb", "place_s": _r(t_place, 3), "route_s": _r(time.perf_counter() - t0 - t_place, 3)}


def adopt(ctx: Ctx, got: dict) -> dict:
    """Make the session show the build `build_of` made: its placement, its gen's generated copper (every "g" piece,
    replaced), its pours, rule areas, drawings and role groups. The locks stay. Returns what changed against the
    generated copper the session showed before: `added` and `removed` objects, by net."""
    st = ctx.st
    before = {_key(e.obj): e for e in st.entries if e.origin == "g" and e.obj is not None}
    before_rest = {_key(c): c for c in st.rest_cu}
    entries, rest, gr_rest, groups, _poses = _gen_pieces(ctx.design, got["gen"], got["placement"].job.constraints, st.name)
    after = {_key(e.obj): e for e in entries}
    after_rest = {_key(c): c for c in rest}
    added = [after[k] for k in after if k not in before]
    removed = [before[k] for k in before if k not in after]
    added_rest = [after_rest[k] for k in after_rest if k not in before_rest]
    removed_rest = [before_rest[k] for k in before_rest if k not in after_rest]
    pl = got["placement"]
    placed = placement_changes(st, pl)
    edges = edge_change(st.rest_gr, gr_rest)
    st.placement = pl
    st.job, st.feet, st.poses, st.base_text = pl.job, pl.feet, list(pl.poses), pl.text
    st.entries = [e for e in st.entries if e.origin != "g"] + entries
    st.rest_cu, st.rest_gr, st.gen_groups, st.gen_file = rest, gr_rest, groups, str(got["gen"])
    ctx.cache.clear()
    ctx.core_cu, ctx.core_gr = _core(ctx.design, ctx.board, st)
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    step = got["step"]
    st.preview = {"fp": fingerprint(ctx), "source": "preview", "call": st.calls, "unrouted": sorted(step.get("unrouted") or []), "moves": list(step.get("moves") or []), "gen": str(got["gen"]), "board": str(got["board"]), "core": _sha_text(got["text"]),
                  "omit_notes": [x for x in (step.get("notes") or []) if "Omit(" in x and "kept nothing out" in x]}

    def by_net(objs, handle=True):
        out: dict = {}
        for x in objs:
            o = x.obj if handle else x
            row = _obj_doc(o)
            if handle:
                row = {"h": x.h, "reason": x.piece.reason, **row}
            out.setdefault(o.net or "", []).append(row)
        return out

    return {"added": by_net(added), "removed": by_net(removed), "pours_added": by_net(added_rest, False), "pours_removed": by_net(removed_rest, False), "placed": placed, "edges": edges}


def _edge_rows(gr) -> list[tuple]:
    """The board's Edge.Cuts drawings as (kind, their points), sorted: what the outline is, uuids aside."""
    out = []
    for g in gr:
        if getattr(g, "layer", None) != "Edge.Cuts":
            continue
        pts = []
        for k in sorted(g.f):
            v = g.f[k]
            if isinstance(v, (tuple, list)) and len(v) == 2 and all(isinstance(x, (int, float)) for x in v):
                pts.append((k, (round(float(v[0]), 4), round(float(v[1]), 4))))
            elif k == "pts" and isinstance(v, (tuple, list)):
                from .layout_prims import flat_points

                pts.append((k, tuple((round(x, 4), round(y, 4)) for x, y in flat_points(v))))
        out.append((g.kind, tuple(pts)))
    return sorted(out)


def _rows_box(rows):
    xs, ys = [], []
    for _kind, pts in rows:
        for _k, v in pts:
            for x, y in (v if v and isinstance(v[0], tuple) else (v,)):
                xs.append(x)
                ys.append(y)
    return (min(xs), min(ys), max(xs), max(ys)) if xs else None


def edge_change(old_gr, new_gr) -> dict | None:
    """The board outline the build draws against the one the session showed: Edge.Cuts, drawing for drawing. None when
    they are the same. The routing box is not the outline (ai-tools trial 4, buckE: a reservation past the free bottom
    side moved the routing box 0.8 mm and Edge.Cuts 2.28 mm, and the preview said only the first; buckF moved Edge.Cuts
    0.18 mm with the routing box unchanged, and the preview said nothing)."""
    a, b = _edge_rows(old_gr), _edge_rows(new_gr)
    if a == b:
        return None
    ba, bb = _rows_box(a), _rows_box(b)
    sides = {}
    if ba and bb:
        for k, side in enumerate(("left", "top", "right", "bottom")):
            d = round(bb[k] - ba[k], 4)
            if abs(d) > 1e-4:
                sides[side] = d if side in ("right", "bottom") else -d
    return {"was": [list(x) for x in a], "now": [list(x) for x in b], "box_was": list(ba) if ba else None, "box_now": list(bb) if bb else None, "grown_mm": sides}


def placement_changes(st, pl) -> list[dict]:
    """Where the build of the candidate places what the session showed elsewhere: every part pose (fiducials included)
    and the routing box. The build places from the layout.core.py it reads (a derived outline's routing box holds the
    core copper), so a lock can move the board; the session shows that before a commit, never after a build (ai-tools
    trial 3: a reserved spot re-placed 11 parts of c3_usb, and the preview listed copper only)."""
    old = {p.ref: p for p in st.poses}
    new = {p.ref: p for p in pl.poses}
    rows = []
    for ref in sorted(set(old) | set(new)):
        a, b = old.get(ref), new.get(ref)
        ka = (tuple(round(v, 4) for v in a.at), round(a.rot, 4), a.layer) if a is not None else None
        kb = (tuple(round(v, 4) for v in b.at), round(b.rot, 4), b.layer) if b is not None else None
        if ka != kb:
            rows.append({"ref": ref, "was": None if ka is None else {"at": list(ka[0]), "rot": ka[1], "layer": ka[2]}, "now": None if kb is None else {"at": list(kb[0]), "rot": kb[1], "layer": kb[2]}})
    ra = tuple(round(v, 4) for v in st.job.outline) if st.job.outline is not None else None
    rb = tuple(round(v, 4) for v in pl.job.outline) if pl.job.outline is not None else None
    if ra != rb:
        rows.append({"ref": "outline", "was": list(ra) if ra else None, "now": list(rb) if rb else None})
    return rows


def _pose_text(d) -> str:
    return "nowhere" if d is None else f"({d['at'][0]:g},{d['at'][1]:g}) rot {d['rot']:g} on {d['layer']}"


def _change_lines(diff: dict) -> list[str]:
    out = []
    ed = diff.get("edges")
    if ed:
        def box(b):
            return "nothing" if not b else f"({b[0]:g},{b[1]:g})-({b[2]:g},{b[3]:g})"
        moved = ", ".join(f"{side} {'+' if d > 0 else ''}{d:g} mm" for side, d in ed["grown_mm"].items()) or "the same extent, other drawings"
        out.append(f"the board: the build's Edge.Cuts spans {box(ed['box_now'])}, the session showed {box(ed['box_was'])} ({moved}; + is outward)")
    for row in diff.get("placed") or ():
        if row["ref"] == "outline":
            out.append(f"the board: the build's routing box is {tuple(row['now'] or ())}, the session showed {tuple(row['was'] or ())} (a derived outline: the parts and the core copper set it)")
        else:
            out.append(f"{row['ref']}: the build places it at {_pose_text(row['now'])}, the session showed {_pose_text(row['was'])}")
    for what, word in (("added", "lays"), ("removed", "does not lay")):
        for net, rows in sorted(diff[what].items()):
            segs = [r for r in rows if r["kind"] != "via"]
            vias = [r for r in rows if r["kind"] == "via"]
            parts = []
            was = "was " if what == "removed" else ""  # a removed piece's handle is a line of the gen file it came from
            if segs:
                parts.append(f"{len(segs)} track{'s' if len(segs) != 1 else ''} (" + "; ".join(f"{was}{r['h']} {r['reason']} {r['layer']} ({r['a'][0]:g},{r['a'][1]:g})-({r['b'][0]:g},{r['b'][1]:g}) {r['w']:g} mm" for r in segs[:6]) + (f"; {len(segs) - 6} more" if len(segs) > 6 else "") + ")")
            if vias:
                parts.append(f"{len(vias)} via{'s' if len(vias) != 1 else ''} (" + "; ".join(f"{was}{r['h']} {r['reason']} at ({r['at'][0]:g},{r['at'][1]:g})" for r in vias[:6]) + (f"; {len(vias) - 6} more" if len(vias) > 6 else "") + ")")
            out.append(f"{net}: the build {word} " + " and ".join(parts) + (" the session showed" if what == "removed" else " the session did not show"))
    for what, word in (("pours_added", "draws"), ("pours_removed", "does not draw")):
        for net, rows in sorted(diff[what].items()):
            out.append(f"{net or 'no net'}: the build {word} {len(rows)} pour/rule area object(s) " + ("the session did not show" if what == "pours_added" else "the session showed") + " (the outline fit redraws the pours)")
    return out


def _generated_doc(st) -> dict:
    out: dict = {}
    for e in st.entries:
        if e.origin == "g":
            d = out.setdefault(e.piece.net, {})
            d[e.piece.reason] = d.get(e.piece.reason, 0) + 1
    return {n: dict(sorted(v.items())) for n, v in sorted(out.items())}


def cmd_preview(ctx: Ctx, a) -> dict:
    """Lay what the build lays around the session's locks, and show it: the generated copper becomes the build's
    (every "g" piece replaced), so `state`, `show`, `check` and `kicad` judge the board the build will make."""
    got = build_of(ctx)
    step = got.get("step") or {}
    err = got.get("error") or step.get("error")
    if err:
        return {"ok": False, "facts": [f"the build of the session's locks refuses: {err}"], "adopted": False}
    diff = adopt(ctx, got)
    return {
        "ok": True,
        "call": f"t{ctx.st.calls}",
        "changes": _change_lines(diff),
        **diff,
        "generated": _generated_doc(ctx.st),
        "unrouted": ctx.st.preview["unrouted"],
        "moves": ctx.st.preview["moves"],
        "adopted": sorted(step.get("adopted") or []),
        "locked": sorted(step.get("locked") or []),
        "omitted": step.get("omitted") or [],
        "omit_notes": [x for x in (step.get("notes") or []) if "Omit(" in x],
        "gen": ctx.st.preview["gen"],
        "time": {"place_s": got["place_s"], "route_s": got["route_s"]},
        "note": "the generated copper is the build's of these locks: the same function and inputs as `pcbc build --upto route`, without KiCad's DRC (`pcbc tool kicad` runs it on this board)",
    }


def _hits(ctx: Ctx, what: list[str], origin: str) -> tuple[list, list[str]]:
    """The session entries of `origin` that handles, nets or links name; and the facts for names that hit none."""
    st = ctx.st
    hit, facts = [], []
    for w in what:
        if w[:1] in "gt" and w[1:].replace(".", "").isdigit():
            got = [e for e in st.entries if e.origin == origin and (e.h == w or (("." not in w) and e.h.startswith(w + ".")))]
        elif ":" in w:
            _net, keys = resolve_links_any(ctx, w)
            got = [e for e in st.entries if e.origin == origin and (e.link == w or (e.piece.link and e.piece.link in keys))]
        else:
            got = [e for e in st.entries if e.origin == origin and e.piece.net == w]
        if not got:
            facts.append(f"{w}: no {'generated' if origin == 'g' else 'tool'} piece of the session is named by it")
        hit += [e for e in got if e not in hit]
    return hit, facts


def cmd_lock(ctx: Ctx, a) -> dict:
    """Take generated pieces as the AI's locks: each becomes a tool piece of this call (`t<n>.<k>`), which `commit`
    writes. Ripping that piece undoes the lock (the next preview shows what the build lays instead)."""
    st = ctx.st
    facts, want = [], []
    for w in a.what:
        if w.startswith("c") and w[1:].isdigit():
            facts.append(f"{w}: layout.core.py:{w[1:]} is already a lock in layout.core.py")
        elif any(e.origin == "t" and (e.h == w or e.h.startswith(w + ".")) for e in st.entries):
            facts.append(f"{w}: already the AI's (a tool piece, which commit writes)")
        else:
            want.append(w)
    hit, f2 = _hits(ctx, want, "g")
    facts += f2
    if facts:
        raise Refused(facts)
    n = st.calls
    mapping = {}
    for k, e in enumerate(hit, 1):
        mapping[e.h] = f"t{n}.{k}"
        e.h, e.origin, e.call, e.link, e.obj = f"t{n}.{k}", "t", n, e.piece.link or f"lock {e.h}", None
    st.touched.update({e.piece.net for e in hit})
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    return {"ok": True, "call": f"t{n}", "locked": mapping, "nets": sorted({e.piece.net for e in hit}), "preview_current": preview_current(ctx)}


def _commit_lines(ctx: Ctx, text: str, board: Path) -> list[str]:
    """The build's own core refusals, in process, on the candidate text: `load_core`, `stamp`, the board minimums
    (`check_layout`) and the compiled clearances (`_clearance_clashes`). KiCad's round trip stays in the build."""
    from .language import load_board
    from .layout_emit import stamp
    from .layout_job import _clearance_clashes, check_layout, feet_pads, load_core

    st = ctx.st
    d = session_dir(board) / "commit"
    d.mkdir(parents=True, exist_ok=True)
    (d / "layout.core.py").write_text(text)
    facts = []
    try:
        design = load_board(board, core_path=d / "layout.core.py")
        raw, _gr = load_core(design, board, None, name=st.name)
        core_cu = stamp(design, raw, outline=st.job.outline) if raw else []
        design.copper = [c for c in design.copper if c.source != "core"] + core_cu
        pads, layers = feet_pads(design, st.feet)
        f1, _notes = check_layout(design, pads, layers=layers)
        facts += f1 + _clearance_clashes(design, st.feet, core_cu, job=st.job)
    except ValueError as exc:
        facts.append(str(exc))
    return facts


def noop_omits(ctx: Ctx, rows) -> list[str]:
    """The commit's Omit lines that the build of it says keep nothing out (the preview's notes, which name the line in
    the candidate): an absence lock with nothing to hold out is not a lock, and is not written (ai-tools trial 5's
    checker, T5bnode: `Omit('tap', 'U2.5')` was written as a no-op after `via --from U2.5` replaced the tap)."""
    import re

    by_line = {n: h for n, h, _x in rows}
    out = []
    for note in (ctx.st.preview or {}).get("omit_notes") or ():
        m = re.match(r"layout\.core\.py:(\d+): ", note)
        h = by_line.get(int(m.group(1))) if m else None
        if h is not None:
            out.append(f"{note} (the absence lock {h}); an Omit is written only where the build would lay the copper it names")
    return out


def cmd_commit(ctx: Ctx, a) -> dict:
    """Write the session's locks — every tool piece, every reserved via spot, the overlay's moves — into
    `layout.core.py`, as the candidate text `preview` built. A commit writes only a file whose build the session
    shows: when the preview is not current it is run here first, and if the build lays anything the session did
    not show, nothing is written; the session then shows it, and the same commit again writes. It writes only a build
    no worse than the build of the file as it is (`commit_verdict`): a fact that is new or worse there, on any net,
    refuses, naming the commit's lines that make it."""
    st = ctx.st
    board = ctx.board
    real = board.parent / "layout.core.py"
    ov = _overlay(board)
    mine = [e for e in st.entries if e.origin == "t"]
    nets = sorted({e.piece.net for e in mine} | {r["net"] for r in st.reserves} | {o["net"] for o in st.omits})
    if a.nets:
        want = set(a.nets.split(","))
        facts = [f"--nets {n}: the session holds no lock on it" for n in sorted(want - set(nets))]
        outside = sorted(set(nets) - want)
        if outside:
            hs = {n: sorted({e.h for e in mine if e.piece.net == n} | {r["h"] for r in st.reserves if r["net"] == n} | {o["h"] for o in st.omits if o["net"] == n}, key=_hkey) for n in outside}
            facts.append("commit writes every lock the session holds, so that the build of layout.core.py is the board the session shows; "
                         "these are outside --nets: " + "; ".join(f"{n} ({', '.join(h[:8])}{', ...' if len(h) > 8 else ''})" for n, h in hs.items())
                         + " (`pcbc tool rip` removes a lock; `pcbc tool uncommit` takes one back out of layout.core.py after a commit)")
        if facts:
            raise Refused(facts)
    text, rows = candidate_text(ctx)
    doc = {"ok": True, "dry": bool(a.dry), "nets": nets, "moves": st.moved, "lines": [x for _n, _h, x in rows], "first_line": rows[0][0] if rows else 0, "facts": []}
    if a.dry:
        # A dry commit runs no build of the candidate (`preview` does, and places the board again as the build will). It
        # says ok only when the real commit would write: the preview is current (so the board judged is the build's), the
        # verdict by difference refuses nothing (`commit_verdict`: it may build the baseline, and the candidate without
        # each group of its lines), and the in-process core refusals pass. With a stale preview it cannot know, and says so.
        facts = [] if preview_current(ctx) else [_stale_fact(ctx) + "; a commit runs that build first and writes nothing if it lays copper or places parts the session did not show"]
        extra: dict = {}
        if not facts:
            facts += noop_omits(ctx, rows)
            ver = commit_verdict(ctx, rows)
            extra = {k: v for k, v in ver.items() if k not in ("refuse", "profile")}
            facts += ver["refuse"]
        facts += _commit_lines(ctx, text, board)
        return {**doc, **extra, "ok": not facts, "facts": facts, "preview": _preview_doc(ctx)}
    if not preview_current(ctx):
        got = build_of(ctx)
        step = got.get("step") or {}
        err = got.get("error") or step.get("error")
        if err:
            return {**doc, "ok": False, "facts": [f"the build of these locks refuses: {err}"]}
        diff = adopt(ctx, got)
        changes = _change_lines(diff)
        doc["preview"] = {"call": f"t{st.calls}", "unrouted": st.preview["unrouted"], "moves": st.preview["moves"], "changes": changes, "time": {"place_s": got["place_s"], "route_s": got["route_s"]}}
        if changes:
            return {**doc, "ok": False, "facts": ["nothing was written: the build of these locks makes copper the session did not show, and the session shows it now (`pcbc tool state`, `show`, `check`); the same commit again writes it"] + changes}
    noop = noop_omits(ctx, rows)
    ver = commit_verdict(ctx, rows)  # the board the build of this file makes (the preview's) against the build of the file as it is
    doc.update({k: v for k, v in ver.items() if k not in ("refuse", "profile")})
    if ver["refuse"] or noop:
        head = ["nothing was written: the build of this commit has facts the build of layout.core.py as it is does not have, or has them worse"] if ver["refuse"] else ["nothing was written"]
        return {**doc, "ok": False, "facts": head + noop + ver["refuse"]}
    facts = _commit_lines(ctx, text, board)  # on the placement the build makes of this file (the preview's)
    if facts:
        return {**doc, "ok": False, "facts": facts}
    doc["unrouted"] = st.preview.get("unrouted", [])
    real.write_text(text)
    # The file written is the candidate the preview built: its profile is the next commit's baseline.
    st.baseline = {**ver["profile"], "core": _sha_text(text), "rest": _rest_sha(board), "source": f"the commit of call t{st.calls}"}
    if ov.exists():
        ov.unlink()
    committed = {h for _n, h, _x in rows}
    st.entries = [e for e in st.entries if e.h not in committed]
    st.reserves = [r for r in st.reserves if r["h"] not in committed]
    st.omits = [o for o in st.omits if o["h"] not in committed]
    st.staged = []
    st.touched -= set(nets)
    st.moved = {}
    ctx.cache.clear()
    ctx.design = _load_design(board)
    ctx.core_cu, ctx.core_gr = _core(ctx.design, board, st)
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    st.preview = {**st.preview, "fp": fingerprint(ctx)}
    sd = _stamp_doc(board)
    sd["core_written"] = _sha(real)
    sd["commits"] = sd.get("commits", 0) + 1
    _save(board, st, sd)
    flags = "".join(f" --{k} off" for k, v in sorted((st.switches or {}).items()) if v == "off")
    doc["next"] = f"pcbc build --upto route{flags} (the judge): its gen is the session's (`tool/preview/layout.gen.py`); `pcbc tool open` afterwards keeps the session's switches"
    return doc


def _core_calls(text: str) -> dict[int, tuple]:
    """{line: (call name, first argument, keywords, one line?)} of every top-level call statement of a core file."""
    out = {}
    for node in ast.parse(text).body:
        if isinstance(node, ast.Expr) and isinstance(node.value, ast.Call) and isinstance(node.value.func, ast.Name):
            c = node.value
            first = c.args[0].value if c.args and isinstance(c.args[0], ast.Constant) else None
            kws = {k.arg: k.value for k in c.keywords if k.arg}
            for ln in range(node.lineno, node.end_lineno + 1):
                out[ln] = (c.func.id, first, kws, node.lineno == node.end_lineno, node.lineno, node.end_lineno)
    return out


def _literal(node):
    """A core line keyword's literal value, or None when it is not one."""
    if node is None:
        return None
    try:
        return ast.literal_eval(node)
    except ValueError:
        return None


def _is_reserve_call(name: str, kws: dict) -> bool:
    return name == "Pour" and isinstance(kws.get("name"), ast.Constant) and str(kws["name"].value).startswith("tool-reserve-")


def cmd_uncommit(ctx: Ctx, a) -> dict:
    """Take committed lines back out of `layout.core.py` into the session: a net's one-line `Seg`/`Via` lines, or a
    range of lines (`c19-c28`, `19-28`, `c21`), each a one-line `Seg`/`Via`, a reserved via spot or an `Omit`; comment
    and blank lines in a range are passed over. Each comes back as a lock of this call (a tool piece, a reserved spot or
    an absence lock), which the session can rip or keep and commit again.

    It only stages: `layout.core.py` is not written. The lines leave the file at the next commit, which writes only a
    file whose build the session shows (ai-tools trial 3: an uncommit wrote the file, and a build before the next
    commit was a board nobody had seen). In the session the staged lines are blank in the overlay, so every other line
    keeps its number; a commit header whose lines all go is staged with them."""
    st = ctx.st
    board = ctx.board
    real = board.parent / "layout.core.py"
    text = real.read_text() if real.exists() else ""
    calls = _core_calls(text)
    lines = text.split("\n")
    staged = set(st.staged)
    want: list[int] = []
    facts = []

    def take(ln: int, label: str) -> None:
        if ln in staged:
            facts.append(f"layout.core.py:{ln}: already uncommitted ({label}); the next commit removes it from the file")
        elif ln not in want:
            want.append(ln)

    for w in a.what:
        s = w.replace("c", "")
        if s.replace("-", "").isdigit() and s:
            lo, _sep, hi = s.partition("-")
            lo_n, hi_n = int(lo), int(hi or lo)
            if lo_n > hi_n or hi_n > len(lines):
                facts.append(f"{w}: layout.core.py has {len(lines) - 1} lines")
                continue
            for ln in range(lo_n, hi_n + 1):
                body = lines[ln - 1].strip()
                if not body or body.startswith("#") or (ln in staged and lo_n != hi_n):
                    continue
                c = calls.get(ln)
                if c is None:
                    facts.append(f"layout.core.py:{ln}: not a call; uncommit takes Seg, Via, Omit and reserved-via Pour lines")
                    continue
                name, _first, kws, one, l0, l1 = c
                ok = name in ("Seg", "Via", "Omit") or _is_reserve_call(name, kws)
                if not ok:
                    facts.append(f"layout.core.py:{ln}: {name}(...) is not a Seg, a Via, an Omit or a reserved via spot; uncommit takes those only")
                elif not one:
                    facts.append(f"layout.core.py:{l0}-{l1}: {name}(...) spans several lines; uncommit takes one-line lines")
                else:
                    take(ln, w)
        else:
            mine = sorted({c[4] for ln, c in calls.items() if c[0] in ("Seg", "Via") and c[1] == w and c[4] not in staged})
            if not mine:
                facts.append(f"{w}: layout.core.py has no Seg or Via line on it" + (" that is not already uncommitted" if any(c[0] in ("Seg", "Via") and c[1] == w for c in calls.values()) else ""))
            for ln in mine:
                c = calls[ln]
                if not c[3]:
                    facts.append(f"layout.core.py:{c[4]}-{c[5]}: {c[0]}({w!r}, ...) spans several lines; uncommit takes one-line lines")
                else:
                    take(ln, w)
    if facts:
        raise Refused(facts)
    if not want:
        raise Refused([f"{' '.join(a.what)}: no line to uncommit"])
    by_line = {_gen_line(c): c for c in ctx.core_cu}
    omit_at = {o.line: o for o in getattr(ctx.design, "omits", ()) if o.source == "core"}
    n = st.calls
    back, k = [], 0
    for ln in sorted(want):
        name, _first, kws, _one, _l0, _l1 = calls[ln]
        ident = kws["id"].value if isinstance(kws.get("id"), ast.Constant) else ""
        k += 1
        if name == "Omit":
            o = omit_at.get(ln)
            if o is None:
                raise Refused([f"layout.core.py:{ln}: the session's core has no Omit at this line"])
            h = f"o{n}.{k}"
            pad = next((it for it in ctx.scene.items if it.kind == "pad" and it.owner == o.owner), None)
            st.omits.append({"h": h, "pattern": o.pattern, "owner": o.owner, "net": pad.net if pad is not None else _omit_net(ctx, o.pattern, o.owner), "call": n, "at": getattr(o, "at", None), "line": ln})
            back.append({"line": ln, "h": h, "text": lines[ln - 1]})
            continue
        c = by_line.get(ln)
        if c is None:
            raise Refused([f"layout.core.py:{ln}: the session's core has no copper object at this line"])
        h = f"t{n}.{k}" if c.kind != "pour" else f"r{n}.{k}"
        if c.kind == "pour":
            from .layout_prims import flat_points

            pts = tuple(tuple(p) for p in flat_points(c.points))
            net = str(c.name)[len("tool-reserve-"):]
            at = (round(sum(p[0] for p in pts) / len(pts), 4), round(sum(p[1] for p in pts) / len(pts), 4))
            # The line's own layers and points, as written, so a spot committed again unchanged is the same line (ai-tools
            # trial 4, nodeB: the stamped object's layers come back in KiCad's order, F, B, In1, In2, and the line changed).
            lays = _literal(kws.get("layers")) or tuple(c.layers or ((c.layer,) if c.layer else ("F.Cu", "B.Cu")))
            pts = tuple(tuple(p) for p in (_literal(kws.get("points")) or pts))
            st.reserves.append({"h": h, "net": net, "at": at, "size": None, "clearance": None, "layers": tuple(lays), "pts": pts, "call": n, "ident": ident, "line": ln})
        else:
            from .route_native import _core_piece

            (p,) = _core_piece(c)
            p = replace(p, reason="route", owner=c.net or "")
            st.entries.append(Entry(h, "t", p, n, f"uncommit layout.core.py:{ln}", ident=ident, ident_piece=p))
            st.touched.add(c.net)
        back.append({"line": ln, "h": h, "text": lines[ln - 1]})
    drop = set(want)
    # A commit header (and the blank line before it) whose block is now wholly staged goes with it.
    gone = drop | staged
    for i, ln_text in enumerate(lines, 1):
        if ln_text.startswith("# pcbc tool commit:") and i not in staged:
            j = i + 1
            block = []
            while j <= len(lines) and lines[j - 1].strip() and not lines[j - 1].startswith("#"):
                block.append(j)
                j += 1
            if block and all(b in gone for b in block):
                drop.add(i)
                if i > 1 and not lines[i - 2].strip():
                    drop.add(i - 1)
    st.staged = sorted(staged | drop)
    ov = _overlay(board)
    ov.parent.mkdir(parents=True, exist_ok=True)
    ol = (ov.read_text() if ov.exists() else text).split("\n")
    ov.write_text("\n".join("" if i in drop else t for i, t in enumerate(ol, 1)))
    ctx.cache.clear()
    from .language import load_board

    ctx.design = load_board(board, core_path=ov)
    ctx.core_cu, ctx.core_gr = _core(ctx.design, board, st)
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    return {"ok": True, "call": f"t{n}", "uncommitted": back, "removed_lines": sorted(drop), "staged": st.staged, "preview_current": preview_current(ctx),
            "next": "the lines are the session's again (locks of this call): rip them, or keep them; layout.core.py is unchanged until the next commit, which removes them from it; `pcbc tool preview` lays what the build lays without them"}


def _reserve(ctx: Ctx, net: str, at, size: float, clearance: float, n: int, k: int) -> dict:
    sc = ctx.scene
    lays = tuple(L for L in sc.layers)
    r = {"h": f"r{n}.{k}", "net": net, "at": (round(at[0], 4), round(at[1], 4)), "size": _r(size), "clearance": _r(clearance), "layers": lays, "pts": reserve_pts(at, size, clearance), "call": n}
    it = _reserve_item(r, sc)
    from .route_geom import gap

    spot = f"a reserved via spot at ({at[0]:g},{at[1]:g}) ({size:g} mm via + {clearance:g} mm clearance)"
    hit = [f"{ctx.handles.get(o.id) or o.label()} [{o.net}]" for o in sc.items if o.kind in ("track", "via") and o.copper is not None and (o.layers & it.layers) and gap(o.copper, it.copper) < -1e-9]
    if hit:
        raise Refused([f"{spot} overlaps copper already down: " + ", ".join(hit[:8])])
    # A pad of another net inside the spot: the via the spot holds room for would be under its clearance from that pad,
    # and the rule area would keep every track off the pad (ai-tools trial 4, buckB: a spot over R_EN.2 left EN unrouted).
    pads = sorted({(o.owner, o.net, round(-gap(o.copper, it.copper), 4)) for o in sc.items if o.kind == "pad" and o.net != net and o.copper is not None and (o.layers & it.layers) and gap(o.copper, it.copper) < -1e-9})
    if pads:
        raise Refused([f"{spot} covers a pad of another net: " + ", ".join(f"pad {o} [{n or 'no net'}] by {d:g} mm" for o, n, d in pads[:8]) + f"; a {net} via there would be inside that pad's clearance, and the rule area keeps every track off it"])
    # A spot past a fixed side of a derived outline would lie outside Edge.Cuts: the build refuses it (B.5-5), so it is
    # refused here, at the call that makes it (ai-tools trial 4, buckC/buckD: accepted, refused only at the preview).
    job = ctx.st.job
    if getattr(job, "derived", None) is not None:
        from types import SimpleNamespace

        from .outline import fixed_side_breach

        why = fixed_side_breach(job, [SimpleNamespace(kind="pour", keepout=RESERVE_KEEPOUT, points=r["pts"], where=spot, name=f"tool-reserve-{net}")])
        if why:
            raise Refused([why])
    return r


def cmd_reserve(ctx: Ctx, a) -> dict:
    """Reserve the spot of a future via: a rule area no track or via may enter (the via's copper grown by its
    clearance), held in the session's scene for every later search and written by `commit` as a core rule area."""
    from .route_cost import net_cost

    cs = ctx.st.job.constraints
    nets = {it.net for it in ctx.scene.items if it.kind == "pad" and it.net}
    if a.net not in nets:
        raise Refused([f"--net {a.net!r} is not a net with a pad on this board"])
    nc = net_cost(cs, a.net)
    size = a.size if a.size is not None else nc.via_dia
    if size < nc.via_dia - 1e-9:
        raise Refused([f"--size {size:g}: smaller than {a.net}'s via of {nc.via_dia:g} mm ({nc.prov.get('via') or 'its class'})"])
    n = ctx.st.calls
    got = [_reserve(ctx, a.net, _parse_pt(s)[0], size, nc.clearance_mm, n, k) for k, s in enumerate(a.at, 1)]
    ctx.st.reserves += got
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, ctx.st, ctx.core_cu)
    return {"ok": True, "call": f"t{n}", "reserved": [{"h": r["h"], "net": r["net"], "at": list(r["at"]), "size": r["size"], "clearance": r["clearance"], "outline": [list(p) for p in r["pts"]]} for r in got]}


def _omit_net(ctx: Ctx, pattern: str, owner: str) -> str:
    """The net an absence lock is on: its pad's (a tap, hop, chain or thermal array), or the first word of a stitch's
    owner."""
    from .language import PAD_OWNED

    if pattern in PAD_OWNED:
        pad = next((it for it in ctx.scene.items if it.kind == "pad" and it.owner == owner.split("@", 1)[0]), None)
        return pad.net if pad is not None else ""
    return owner.split(" ", 1)[0]


def _omit_drops(e, pattern: str, owner: str, at) -> bool:
    """Is this session piece copper the absence lock keeps out: its pattern and role, and with `at` (a thermal array's
    one via) the via at that site."""
    from .language import OMIT_AT_MM
    from .route_emit import role_of

    if e.origin != "g" or e.piece.reason != pattern or role_of(e.piece) != owner:
        return False
    return at is None or (e.piece.kind == "via" and math.dist(e.piece.a, at) <= OMIT_AT_MM)


def cmd_omit(ctx: Ctx, a) -> dict:
    """An absence lock: a generated pattern item (a `g` handle, or `PATTERN:OWNER`) the build is not to lay again.
    The session drops every generated piece of that role at once; `commit` writes `Omit(pattern, owner)` into
    layout.core.py, and the build's pattern stage honours it (ai-tools trial 3: a ripped GND tap came back at the next
    preview). A thermal array's via (`g<line>`) is one via, `Omit('thermal', PAD, at=(x, y))`: the array is laid as
    before without it; `thermal:PAD` is the whole array (ai-tools trial 4: neither could be named). The owner is checked
    as the core load checks it (a pad of the board; a stitch's net). `rip o<n>.<k>` releases it."""
    from types import SimpleNamespace

    from .language import OMIT_PATTERNS, _omit_owner_fact
    from .route_emit import role_of

    st = ctx.st
    n = st.calls
    want, facts = [], []
    for w in a.what:
        at = None
        if w[:1] == "g" and w[1:].isdigit():
            e = next((e for e in st.entries if e.h == w), None)
            if e is None:
                facts.append(f"{w}: no generated piece of the session has this handle")
                continue
            if e.piece.reason not in OMIT_PATTERNS:
                if e.piece.reason == "route":
                    facts.append(f"{w}: route copper of {e.piece.net} (group pcbc:route:{role_of(e.piece)}) is not a pattern item; the build lays a link's copper per link (`rip` it and lock what replaces it)")
                else:
                    facts.append(f"{w}: {e.piece.reason} copper of {e.piece.net} (group pcbc:{e.piece.reason}:{role_of(e.piece)}): an absence lock names copper of {', '.join(OMIT_PATTERNS)}, and the build has no Omit of {e.piece.reason} copper")
                continue
            if e.piece.reason == "thermal":
                if e.piece.kind != "via":
                    facts.append(f"{w}: a thermal array's copper is its vias, and {w} is a {e.piece.kind}")
                    continue
                at = (round(e.piece.a[0], 4), round(e.piece.a[1], 4))
            key = (e.piece.reason, role_of(e.piece), e.piece.net, at)
        elif ":" in w and w.split(":", 1)[0] in OMIT_PATTERNS:
            pat, owner = w.split(":", 1)
            bad = _omit_owner_fact(ctx.design, SimpleNamespace(pattern=pat, owner=owner, line="(this call)"), ctx.board.name)
            if bad:
                # ai-tools trial 4, nodeC: `omit tap:NOPE.1` was held and committed (with no net), and the build only noted
                # that it kept nothing out.
                facts.append(f"{w}: " + bad.split(": ", 2)[-1])
                continue
            got = [e for e in st.entries if e.origin == "g" and e.piece.reason == pat and role_of(e.piece) == owner]
            key = (pat, owner, got[0].piece.net if got else _omit_net(ctx, pat, owner), None)
        else:
            facts.append(f"{w}: an absence lock names a generated piece (g<line>) or PATTERN:OWNER ({', '.join(OMIT_PATTERNS)})")
            continue
        same = lambda p_, o_, at_: (p_, o_, at_) == (key[0], key[1], key[3])  # noqa: E731
        if any(same(o["pattern"], o["owner"], o.get("at")) for o in st.omits) or any(same(o.pattern, o.owner, getattr(o, "at", None)) for o in getattr(ctx.design, "omits", ())):
            facts.append(f"{w}: {key[0]}:{key[1]}" + (f" at ({key[3][0]:g},{key[3][1]:g})" if key[3] else "") + " is already an absence lock")
        elif key not in want:
            want.append(key)
    if facts:
        raise Refused(facts)
    rows, gone = [], []
    for k, (pat, owner, net, at) in enumerate(want, 1):
        h = f"o{n}.{k}"
        drop = [e.h for e in st.entries if _omit_drops(e, pat, owner, at)]
        o = {"h": h, "pattern": pat, "owner": owner, "net": net, "call": n, "at": at}
        st.omits.append(o)
        gone += drop
        rows.append({"h": h, "pattern": pat, "owner": owner, "net": net, **({"at": list(at)} if at else {}), "removed": sorted(drop, key=_hkey), "line": omit_line(o)})
    before = _open_counts(ctx.scene)
    st.entries = [e for e in st.entries if e.h not in set(gone)]
    st.touched.update({r["net"] for r in rows if r["net"]})
    ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    after = _open_counts(ctx.scene)
    nets = sorted({r["net"] for r in rows if r["net"]})
    return {"ok": True, "call": f"t{n}", "omitted": rows, "open_before": {x: before.get(x, 0) for x in nets}, "open_after": {x: after.get(x, 0) for x in nets}, "preview_current": preview_current(ctx)}


def cmd_via(ctx: Ctx, a) -> dict:
    """Lay one via of NET at x,y (the net's class via, or `--size`/`--drill`, never smaller), and with `--from PAD` a
    straight stub on the pad's outer layer from the pad's centre to it: the lock of a pattern item at a new spot. A
    pad that core copper already welds to its plane gets no tap from the build (`patterns.tap`), so a committed via
    moves the tap for good. Judged as `route` judges its copper: every clearance rule against the session board, the
    net's junction rule, the via budget and the path gates."""
    from .route_cost import net_cost
    from .route_emit import seg_piece, via_piece
    from .route_scene import junction_rule
    from .via_budget import left as via_left

    st = ctx.st
    cs = st.job.constraints
    sc = ctx.scene
    net = a.net
    if net not in {it.net for it in sc.items if it.kind == "pad" and it.net}:
        raise Refused([f"--net {net!r} is not a net with a pad on this board"])
    nc = net_cost(cs, net)
    if not nc.via_allowed:
        raise Refused([f"{net} allows no via ({nc.prov.get('vias') or 'its NetReq or preset'})"])
    size = a.size if a.size is not None else nc.via_dia
    drill = a.drill if a.drill is not None else nc.via_drill
    if size < nc.via_dia - 1e-9 or drill < nc.via_drill - 1e-9:
        raise Refused([f"--size {size:g} / --drill {drill:g}: smaller than {net}'s via of {nc.via_dia:g}/{nc.via_drill:g} mm ({nc.prov.get('via') or 'its class'})"])
    left, _vb, used = via_left(sc, cs, net, None, nc.via_count_max)
    if left is not None and left < 1:
        raise Refused([f"{net}'s via budget is spent: {len(used)} via(s) already count against it" + (f", at {', '.join(f'({x:g},{y:g})' for x, y in used)}" if used else "")])
    (at, _lay) = _parse_pt(a.at)
    pieces = []
    if a.from_pad:
        pads = [it for it in sc.items if it.kind == "pad" and it.owner == a.from_pad]
        if not pads:
            raise Refused([f"--from {a.from_pad}: not a pad of this board"])
        if pads[0].net != net:
            raise Refused([f"--from {a.from_pad}: the pad is on {pads[0].net or 'no net'}, not {net}"])
        outer = [L for L in ("F.Cu", "B.Cu") if L in pads[0].layers]
        if not outer:
            raise Refused([f"--from {a.from_pad}: the pad has no outer copper layer to leave from"])
        L = outer[0]
        x0, y0, x1, y1 = pads[0].box()
        w = max(min(nc.width_on(L), x1 - x0, y1 - y0), sc.stack.track_min)
        pieces.append(seg_piece(net, "route", L, pads[0].at(), at, round(w, 4), owner=net))
    pieces.append(via_piece(net, "route", at, size, drill, owner=net))
    rule = junction_rule(sc, cs, net, None, nc) if (hasattr(cs, "fielded") and cs.fielded(net)) else None
    bad, notes = _judge(ctx, pieces, replace(nc, rule=rule))
    n = st.calls
    spec = f"via {net} ({at[0]:g},{at[1]:g})" + (f" from {a.from_pad}" if a.from_pad else "")
    if bad:
        return {"ok": False, "call": f"t{n}", "fact": f"{spec}: the copper is not legal on the session board", "clashes": bad, "notes": notes}
    hs = []
    if not a.dry:
        for k, pc in enumerate(pieces, 1):
            h = f"t{n}.{k}"
            st.entries.append(Entry(h, "t", pc, n, spec))
            hs.append(h)
        st.touched.add(net)
        ctx.scene, ctx.handles, ctx.core_tracks = _scene(ctx.design, st, ctx.core_cu)
    return {"ok": True, "call": f"t{n}", "dry": bool(a.dry), "pieces": [piece_doc(pc, h) for pc, h in zip(pieces, hs or [""] * len(pieces))], "notes": notes, "preview_current": preview_current(ctx)}


# --- open --------------------------------------------------------------------------------------------


def _gen_pieces(design, gen: Path, cs, name: str):
    """A gen file as session pieces (tracks and vias, each with its gen object) and the rest (pours, rule areas,
    drawings, the role groups, poses). Each piece keeps its role: the reason and, on a path's copper, the link key, read off its
    `pcbc:<reason>:<owner>` group."""
    from .language import load_layout
    from .route_emit import seg_piece, via_piece

    n0, g0, p0 = len(design.copper), len(design.graphics), len(design.poses)
    load_layout(gen, design, source="gen")
    cu = [c for c in design.copper[n0:] if c.source == "gen"]
    gr = [g for g in design.graphics[g0:] if g.source == "gen"]
    poses = [p for p in design.poses[p0:] if p.source == "gen"]
    keys = {x.key for c in (cs.constraints if cs is not None else ()) for p in (c.paths or ()) for x in p.links}
    role: dict[str, tuple[str, str]] = {}
    for g in gr:
        nm = str(g.f.get("name", ""))
        if g.kind == "group" and nm.startswith("pcbc:"):
            _p, reason, owner = nm.split(":", 2)
            for m in g.f.get("members", ()):
                role[m] = (reason, owner)
    entries, rest = [], []
    for c in cu:
        if c.kind not in ("seg", "via"):
            rest.append(c)
            continue
        reason, owner = role.get(c.id, ("route", ""))
        link = owner if owner in keys else ""
        where = c.where or ""
        # The piece's owner is its role group's (so the session board's groups are the build's, and the gates
        # read them alike); its gen line is its handle.
        own = "" if link else (owner or c.net or "")
        if c.kind == "seg":
            p = seg_piece(c.net or "", reason, c.layer, c.a, c.b, c.width, owner=own, uuid=c.uuid or "", link=link)
        else:
            p = via_piece(c.net or "", reason, c.at, c.size, c.drill, layers=tuple(c.layers or ("F.Cu", "B.Cu")), owner=own, uuid=c.uuid or "", link=link)
        entries.append(Entry("g" + _line_of(where), "g", p, obj=c))
    gr_rest = [g for g in gr if not (g.kind == "group" and str(g.f.get("name", "")).startswith("pcbc:"))]
    groups = [g for g in gr if g.kind == "group" and str(g.f.get("name", "")).startswith("pcbc:")]
    design.copper = design.copper[:n0]
    design.graphics = design.graphics[:g0]
    design.poses = design.poses[:p0]
    return entries, rest, gr_rest, groups, poses


def cmd_open(board: Path, a) -> dict:
    from .build import INPUTS, stale_reason
    from .layout_emit import stamp
    from .place_native import place
    from .project import layout_dir
    from .route_native import plane_pours

    t = {}
    t0 = time.perf_counter()
    board = Path(board).resolve()
    d = session_dir(board)
    for f in ("session.pkl", "session.json"):
        if (d / f).exists():
            (d / f).unlink()
    ov = _overlay(board)
    if ov.exists():
        ov.unlink()
    design = _load_design(board, overlay=False)
    t["load_board_s"] = _r(time.perf_counter() - t0)
    name = board.stem
    t0 = time.perf_counter()
    pl = place(design, name=name, base=layout_dir(board) / "routed")
    t["place_s"] = _r(time.perf_counter() - t0)
    if pl.error or pl.orient_error:
        raise Refused([f"placement refused: {pl.error or pl.orient_error}"])
    notes = []
    gen = _gen_file(board)
    src = a.source
    st = State(str(board), name, src, pl.job, pl.feet, list(pl.poses), "", [], [])
    st.switches = dict(getattr(a, "switches", None) or open_switches())
    t0 = time.perf_counter()
    if src == "gen":
        if not gen.exists():
            raise Refused([f"{gen} does not exist: run `pcbc build --upto route` first, or `pcbc tool open --from core`"])
        layout = layout_dir(board)
        if (layout / INPUTS).exists():
            cur, why = stale_reason(layout, board, design)
            if cur not in ("route", "fab"):
                raise Refused([f"layout.gen.py is stale: {why}"])
        else:
            if gen.stat().st_mtime < max(board.stat().st_mtime, (board.parent / "layout.core.py").stat().st_mtime if (board.parent / "layout.core.py").exists() else 0):
                raise Refused([f"layout.gen.py is older than {board.name} or layout.core.py and the last build left no route stamp: it is not this source's"])
            notes.append("the last build left nets unrouted, so the route stage wrote no stamp; layout.gen.py is accepted because its poses are this placement's, pose for pose (checked below), and it is newer than board.py and layout.core.py")
        entries, rest, gr_rest, groups, gposes = _gen_pieces(design, gen, pl.job.constraints, name)
        mine = {p.ref: (tuple(p.at), p.rot, p.layer) for p in pl.poses}
        theirs = {p.ref: (tuple(p.at), p.rot, p.layer) for p in gposes}
        if mine != theirs:
            diff = sorted(r for r in set(mine) | set(theirs) if mine.get(r) != theirs.get(r))
            raise Refused([f"layout.gen.py's poses are not this placement's ({', '.join(diff[:6])}): it was built from other sources; run `pcbc build --upto route`"])
        st.entries, st.rest_cu, st.rest_gr, st.gen_groups, st.gen_file = entries, rest, gr_rest, groups, str(gen)
    else:
        st.rest_cu = stamp(design, [*pl.copper, *plane_pours(design, pl.job, name)])
        st.rest_gr = [*pl.graphics, *pl.marks]
    t["gen_s"] = _r(time.perf_counter() - t0)
    t0 = time.perf_counter()
    st.base_text = pl.text
    st.placement = _frozen(pl)
    t["base_s"] = _r(time.perf_counter() - t0)
    st.notes = notes
    t0 = time.perf_counter()
    core_cu, _gr = _core(design, board, st)
    sc, handles, _ct = _scene(design, st, core_cu)
    st.open0 = _open_counts(sc)
    t["scene_s"] = _r(time.perf_counter() - t0)
    if src == "gen":
        # The gen is the build of layout.core.py as it is (its stamp, or its poses and its age, checked above): what
        # the session shows is the build of its (no) locks, until a lock changes.
        ctx = Ctx(board, design, st, core_cu, _gr, sc, handles, _ct, 0.0)
        st.preview = {"fp": fingerprint(ctx), "source": "build", "gen": str(gen)}
        # The baseline a commit is judged against is the build's verdict on the build of layout.core.py as it is, KiCad
        # included (`baseline_profile`): the first commit (or `commit --dry`) builds it, once per file sha.
    _save(board, st, {"inputs": _inputs_now(board, design), "gen": _sha(gen) if src == "gen" else None, "from": src, "switches": st.switches, "opened": time.strftime("%Y-%m-%dT%H:%M:%S") + f".{time.time_ns() % 1_000_000_000:09d}"})
    return {"ok": True, "board": name, "from": src, "switches": st.switches, "switches_from": dict(getattr(a, "switches_from", None) or {}), "pieces": len(st.entries), "open": st.open0, "notes": notes, "time": t, "session": str(d),
            "preview_current": bool(st.preview), "generated": _generated_doc(st)}


# --- show --------------------------------------------------------------------------------------------


def cmd_show(ctx: Ctx, a) -> dict:
    from .tool_show import draw

    got = draw(ctx, a.what, layers=a.layers.split(",") if a.layers else None, px=a.px, out=session_dir(ctx.board) / f"show-{ctx.st.calls}.png")
    return {"ok": True, **got}


def cmd_spice(board: Path, a) -> dict:
    from .tool_spice import bench_b1

    return bench_b1(board, nets=a.nets.split(",") if a.nets else None, out=session_dir(board) / "spice", unstamped=a.unstamped)


# --- the CLI -----------------------------------------------------------------------------------------


def parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(prog="pcbc tool", description="the router as a call (docs/ai-tools.md); every call prints JSON")
    sub = ap.add_subparsers(dest="cmd", required=True)

    def add(name, help_):
        p = sub.add_parser(name, help=help_)
        p.add_argument("board")
        return p

    p = add("open", "place the board once and start a session from the last build's gen (or from core)")
    p.add_argument("--from", dest="source", choices=("gen", "core"), default="gen")
    p.add_argument("--router", choices=("on", "off"), help="the build switch every build of the session runs with (preview, commit): off lays no searched copper (default: the environment's PCBC_ROUTER, else on)")
    p.add_argument("--patterns", choices=("on", "off"), help="off: no pattern copper and no fanout in the session's builds (default: PCBC_PATTERNS, else on)")
    p = add("state", "the open links with their physics, the session's pieces, the overlay moves")
    p.add_argument("--net")
    p = add("route", "lay one link (or every open link of a net) under its own physics")
    p.add_argument("link", help="NET:A->B, NET or NET#k")
    p.add_argument("--layers")
    p.add_argument("--width", type=float)
    p.add_argument("--vias-max", type=int)
    p.add_argument("--waypoints", help='"x,y[@L];x,y[@L]" — @L: the layer the copper passes the point on')
    p.add_argument("--avoid", action="append", help="x0,y0,x1,y1[@L]: a temporary keepout (repeatable)")
    p.add_argument("--budget", type=int, help=f"node expansions (default {BUDGET})")
    p.add_argument("--pair", action="store_true", help="lay this link of a Pair's Path with its partner's as one object (route_pair)")
    p.add_argument("--reserve-via", action="append", help="x,y: keep the spot of a future via of this net clear (its copper grown by its clearance); kept with the copper and written by commit (repeatable)")
    p.add_argument("--dry", action="store_true")
    p = add("blockers", "lay the link on pads, edge, keepouts and core only, and name every session item that ideal copper hits")
    p.add_argument("link")
    p.add_argument("--layers")
    p.add_argument("--width", type=float)
    p.add_argument("--ignore-core", action="store_true")
    p.add_argument("--budget", type=int)
    p = add("channels", "the congestion map over the session scene")
    p.add_argument("--region")
    p = add("rip", "remove session pieces (g/t/r handles, a net, or a link)")
    p.add_argument("what", nargs="+")
    p = add("lock", "take generated pieces (g handles, a net, a link) as the AI's locks, which commit writes")
    p.add_argument("what", nargs="+")
    add("preview", "lay what the build lays around the session's locks (the build's own route stage, in process) and show it")
    p = add("reserve", "reserve the spot of a future via: no track or via may enter it; commit writes it as a rule area")
    p.add_argument("at", nargs="+", help="x,y")
    p.add_argument("--net", required=True)
    p.add_argument("--size", type=float, help="the via's diameter (default: the net's via)")
    p = add("uncommit", "stage committed lines back into the session (the next commit removes them from layout.core.py): a net's Seg/Via lines, or a line range c19-c28")
    p.add_argument("what", nargs="+", help="NET, c<line>, c<a>-c<b> or <a>-<b>")
    p = add("omit", "an absence lock: a generated pattern item the build lays no more (commit writes Omit(pattern, owner))")
    p.add_argument("what", nargs="+", help="g<line> of a pattern piece, or PATTERN:OWNER (tap:C_IN1.2)")
    p = add("draw", "lay the AI's polylines on NET: points snapped onto the 0.05 mm grid and pad centres, every leg made 0/45/90 and every turn 45 degrees (each change a fact), x,y@L a layer change with its via or via group (moved out of a pad), a pad narrower than the path left through a neck; judged as route's copper. --pair P,N: the polyline is the pair's centreline")
    p.add_argument("net", nargs="?", help="the net (with --pair: one of the pair's nets, or left out)")
    p.add_argument("--pair", help="NETP,NETN: draw a Pair as one object, its two halves offset from the --pts centreline at the compiled pitch (route_pair's model)")
    p.add_argument("--pts", action="append", required=True, help='"x,y;x,y@B.Cu;..." one polyline (repeatable; "|" separates polylines; "B.Cu:x,y;..." starts one on B.Cu); @L: the copper changes to layer L at that point')
    p.add_argument("--layer", help="the layer every polyline starts on (default: the first layer the copper may use)")
    p.add_argument("--width", type=float, help="the track width: never narrower than the compiled width on any layer used")
    p.add_argument("--link", help="NET:A->B, the path link the copper belongs to (its physics, its junction rule, its via group); inferred from the end pads when they are a link's")
    p.add_argument("--vias-max", type=int, help="at most this many vias in this call: never above the budget")
    p.add_argument("--via-size", type=float, help="the via's diameter: never smaller than the class's")
    p.add_argument("--via-drill", type=float, help="the via's drill: never smaller than the class's")
    p.add_argument("--dry", action="store_true")
    p = add("via", "lay one via of a net at x,y, with --from PAD a stub from the pad (the lock of a pattern item at a new spot)")
    p.add_argument("at", help="x,y")
    p.add_argument("--net", required=True)
    p.add_argument("--from", dest="from_pad")
    p.add_argument("--size", type=float)
    p.add_argument("--drill", type=float)
    p.add_argument("--dry", action="store_true")
    p = add("move", "rewrite one Place() in the session overlay and place again")
    p.add_argument("ref")
    p.add_argument("--by")
    p.add_argument("--at")
    p.add_argument("--rot", type=float)
    p.add_argument("--to")
    p.add_argument("--toward")
    p.add_argument("--gap", type=float)
    p.add_argument("--accept", help="REF[,REF...] (fnmatch patterns): parts the call may move besides the named one and those a Place(to=) hangs on it")
    p.add_argument("--drop-edge", action="store_true", help="replace the part's edge= declaration with the line move writes")
    add("check", "in-process: connectivity, every clearance, the session copper's own rules, the build's text gates")
    add("kicad", "KiCad DRC (refill) and the plane gate on the session board")
    p = add("show", "a PNG of a region, net or link")
    p.add_argument("what", help="NET, NET:A->B or x0,y0,x1,y1")
    p.add_argument("--layers")
    p.add_argument("--px", type=int, default=40)
    p = add("commit", "write the session's locks (tool pieces, reserved spots, moves) into layout.core.py, once the session shows their build")
    p.add_argument("--nets", help="the nets the locks are on: refused if a lock lies outside them")
    p.add_argument("--dry", action="store_true")
    p = add("spice", "bench B1 (a Path's DC current) on the last build's emitted board")
    p.add_argument("--nets")
    p.add_argument("--unstamped", action="store_true", help="run on an emitted board the build did not stamp (said in the result)")
    return ap


SESSION_CMDS = {
    "state": cmd_state, "route": cmd_route, "blockers": cmd_blockers, "channels": cmd_channels, "rip": cmd_rip, "lock": cmd_lock, "move": cmd_move,
    "check": cmd_check, "kicad": cmd_kicad, "show": cmd_show, "preview": cmd_preview, "reserve": cmd_reserve, "commit": cmd_commit, "uncommit": cmd_uncommit,
    "omit": cmd_omit, "via": cmd_via, "draw": lambda ctx, a: __import__("pcbc.tool_draw", fromlist=["cmd_draw"]).cmd_draw(ctx, a),
}


def run(argv: list[str]) -> tuple[int, dict]:
    a = parser().parse_args(argv)
    board = Path(a.board).resolve()
    t0 = time.perf_counter()
    c0, ch0 = time.process_time(), _cpu_children()
    n = None
    sw = None
    try:
        if a.cmd == "open":
            a.switches_from = {}
            sw = a.switches = open_switches(a.router, a.patterns, board=board, source=a.source, sources=a.switches_from)
            with switch_env(sw):
                res = cmd_open(board, a)
        elif a.cmd == "spice":
            res = cmd_spice(board, a)
        else:
            ctx = _ctx(board)
            ctx.st.calls += 1
            n = ctx.st.calls
            sw = ctx.st.switches
            with switch_env(sw):
                res = SESSION_CMDS[a.cmd](ctx, a)
            if a.cmd != "commit" or not res.get("ok") or res.get("dry"):
                _save(board, ctx.st)
            else:
                st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
                st.calls = n
                _save(board, st)
        code = 0 if res.get("ok", True) else 1
    except (Refused, *UNSOLVED) as exc:
        # A current split ngspice did not solve (no ngspice, no clean operating point) refuses the call with that fact,
        # as the build stops on it (`layout_job`, `build.text_gates`); no other solver answers.
        res = {"ok": False, "facts": exc.facts if isinstance(exc, Refused) else [f"ngspice did not solve a current split this call judges: {exc}"]}
        code = 1
        if n is not None:
            try:
                st = pickle.loads((session_dir(board) / "session.pkl").read_bytes())
                st.calls = n
                _save(board, st)
            except Exception:  # noqa: BLE001 - the refusal is the answer; the call count is a convenience
                pass
    wall = time.perf_counter() - t0
    cpu, cpu_ch = time.process_time() - c0, _cpu_children() - ch0
    res["wall_s"] = _r(wall, 3)
    res["cpu_s"] = _r(cpu, 3)
    if session_dir(board).exists():
        _journal(board, n or 0, a.cmd, argv[1:], res, wall, cpu, cpu_ch, sw)
    return code, res


def main(argv: list[str] | None = None) -> int:
    code, res = run(list(sys.argv[1:] if argv is None else argv))
    print(json.dumps(res, indent=1, default=str))
    return code

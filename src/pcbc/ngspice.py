"""ngspice, the build's network solver (`docs/direction.md` §0.2: circuit behaviour is ngspice's; `docs/audit.md` A2).

Every DC operating point the build gates on (a tee's split while the router lays it, `route_native.tee_rating`; the
route gate's `tool_spice.tee_lead_fails`; the lead rows of `ampacity.power_bottlenecks`) and bench B1 (`pcbc tool
spice`) are solved here, by one function, `op`. pcbc writes the deck (the extraction: copper to ohms, `tool_spice.network`)
and reads ngspice's answer; it does not solve the network itself. There is no second solver to fall back to: when
ngspice is not found the caller gets `NgspiceMissing`, a fact naming where it was looked for, and when ngspice runs
and does not give a clean operating point it gets `NgspiceError` with ngspice's own line.

Which ngspice: `$PCBC_NGSPICE` when it is set (the path of the program; a value that names no program is the fact,
not a reason to look elsewhere), else the first `ngspice` on `PATH`. The build's trace records `PCBC_NGSPICE` as it
records every `PCBC_*` switch it reads (`trace.tracing`), so a different configured binary makes the stage stale.

How it runs (`docs/spice-stage.md` §4, measured there on ngspice-47): one process per deck; the deck a file in its own
directory, which is the process's cwd; `-n`, so no `.spiceinit` is read from the cwd or from `HOME` (those files are
ngspice's control language, which can run `shell`); a closed environment (`PATH` = ngspice's directory and
`/usr/bin:/bin`, `HOME` = the deck's directory, nothing else), so no `SPICE_SCRIPTS` replaces the system `spinit`.
The deck has no `.control` block at all: `-b -r out.raw` makes ngspice write the operating point as a binary rawfile,
read here by name, at full double precision (`print` and `.meas` round to 6 digits; `set numdgt=15` needed a
`.control` block). With no control block in pcbc's own text, the screen (`screen`) can refuse every control command
in **all** of the text ngspice reads, as `docs/direction.md` §5c requires of a model file.

What is an error, though ngspice exits 0 (`docs/spice-stage.md` §4): a `singular matrix` warning (a node that reaches
no reference: ngspice then steps gmin and prints a number anyway), a deck line ngspice says it `ignored`, and a
rawfile that is not one real operating-point plot naming every node asked for. `.options klu` is on every deck, as on
bench B1 since it was written; the `... as Direct Linear Solver` line ngspice prints is returned (`Op.solver`, empty
when an ngspice prints none): KLU and Sparse 1.3 agree to about 1e-12 relative (`docs/spice-stage.md` §4), far under
the 4 decimal places any verdict prints, so an ngspice built without KLU is recorded, not refused.
"""

from __future__ import annotations

import os
import re
import shutil
import struct
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path

ENV = "PCBC_NGSPICE"
TIMEOUT_S = 120

# The screen. Words, case-insensitive, anywhere in the text, comments included: the screen does not parse SPICE, so a
# difference between its parse and ngspice's cannot let a command through. `.control`/`.endc` open and close ngspice's
# control language; `shell`, `exec`, `system`, `source` and `load` are its commands that run a program or read another
# file of commands; `ng_script` (a first line `*ng_script`) makes ngspice read the whole file as control language; and
# `.include`/`.inc`/`.lib` make it read text this screen never saw (a model's text is inlined, `docs/spice-stage.md` §4).
_FORBIDDEN = re.compile(r"(?i)(\.control|\.endc|\.include|\.inc|\.lib)(?![a-z0-9_])|(?<![a-z0-9_])(shell|exec|system|source|load|ng_script)(?![a-z0-9_])")


class NgspiceMissing(RuntimeError):
    """No ngspice to run: the fact, naming where it was looked for. Never answered by another solver."""


class NgspiceError(RuntimeError):
    """ngspice ran and gave no clean operating point (ngspice's own line is in the message)."""


class ScreenRefused(ValueError):
    """Text for ngspice that names a control command (`screen`); nothing was run."""


@dataclass(frozen=True)
class Op:
    """One operating point: `volts` {node name as written: V}, the `ngspice` program that solved it, its `version` (the
    rawfile's `Command:` line, e.g. `ngspice-47`) and the `solver` line it printed (`Using KLU as Direct Linear Solver`)."""

    volts: dict
    ngspice: str
    version: str
    solver: str

    def says(self) -> str:
        """Who solved it, for a record: `ngspice-47 (/opt/homebrew/bin/ngspice), KLU`."""
        m = re.search(r"Using (.+?) as Direct Linear Solver", self.solver)
        return f"{self.version} ({self.ngspice})" + (f", {m.group(1)}" if m else "")


def locate() -> str:
    """The ngspice the build runs: `$PCBC_NGSPICE`, else `ngspice` on `PATH`. `NgspiceMissing` when neither names a
    program (a set `PCBC_NGSPICE` that names none is not passed over for `PATH`: the configuration is the fact)."""
    set_to = os.environ.get(ENV)
    if set_to:
        p = Path(set_to).expanduser()
        if p.is_file() and os.access(p, os.X_OK):
            return str(p.resolve())
        raise NgspiceMissing(f"{ENV} is {set_to!r}, which is not an executable file; ngspice solves every current split the build judges, and no other solver stands in for it")
    found = shutil.which("ngspice")
    if found:
        return str(Path(found).resolve())
    raise NgspiceMissing(f"ngspice is not on PATH and {ENV} is not set; ngspice solves every current split the build judges, and no other solver stands in for it")


def screen(text: str, what: str = "the deck") -> None:
    """`ScreenRefused` naming the first line of `text` that names an ngspice control command (`_FORBIDDEN`), before
    ngspice reads any of it (`docs/direction.md` §5c: a model file is text and is checked for control commands)."""
    for n, line in enumerate(text.splitlines(), 1):
        m = _FORBIDDEN.search(line)
        if m:
            raise ScreenRefused(f"{what} line {n} names `{m.group(0)}`, an ngspice control command or file read ({line.strip()[:120]!r}); ngspice was not run")


def deck(res, sources, ref, title: str = "pcbc") -> tuple[str, dict]:
    """(the deck's text, {node: name}) for resistors `res` [(node a, node b, ohms, what)] and current sources `sources`
    [(node into, node out, amps)] with `ref` as node 0. Names are `n<k>` in the order the nodes first appear, elements
    `R<k>` and `I<k>`; no pad, net or part name is in the deck, so nothing in it can be a SPICE keyword. ngspice's
    `I<k> a b A` drives A amps from a through the source to b, so a source into `into` is written `I<k> out into A`."""
    names: dict = {ref: "0"}

    def nm(x):
        if x not in names:
            names[x] = f"n{len(names)}"
        return names[x]

    lines = [f"* {title}", ".options klu"]
    for k, (x, y, ohm, _w) in enumerate(res):
        if not ohm > 0.0:
            raise NgspiceError(f"resistor R{k} ({_w}) is {ohm!r} ohm: a deck needs every resistor positive")
        lines.append(f"R{k} {nm(x)} {nm(y)} {ohm:.12e}")
    for k, (into, out, amps) in enumerate(sources):
        lines.append(f"I{k} {nm(out)} {nm(into)} {amps:.12e}")
    lines += [".op", ".end"]
    return "\n".join(lines) + "\n", names


def op(text: str, nodes, work: Path | None = None) -> Op:
    """ngspice's DC operating point of the deck `text`: the voltage of each node name in `nodes` (`n<k>`; `0` is 0 V).
    The deck is screened first (`screen`); it is written to `work` (kept, with ngspice's output, for a reader) or to a
    directory removed afterwards. `NgspiceMissing` before anything runs when there is no ngspice; `NgspiceError` when
    it gives no clean operating point."""
    screen(text)
    exe = locate()
    if work is None:
        with tempfile.TemporaryDirectory(prefix="pcbc-ngspice-") as td:
            return _run(exe, text, nodes, Path(td))
    return _run(exe, text, nodes, Path(work))


def _run(exe: str, text: str, nodes, work: Path) -> Op:
    work.mkdir(parents=True, exist_ok=True)
    (work / "deck.cir").write_text(text)
    raw = work / "out.raw"
    if raw.exists():
        raw.unlink()
    env = {"PATH": os.pathsep.join([str(Path(exe).parent), "/usr/bin", "/bin"]), "HOME": str(work)}
    try:
        run = subprocess.run([exe, "-n", "-b", "-r", "out.raw", "deck.cir"], cwd=str(work), env=env, capture_output=True, text=True, timeout=TIMEOUT_S)
    except subprocess.TimeoutExpired as exc:
        raise NgspiceError(f"ngspice ({exe}) gave no operating point within {TIMEOUT_S} s") from exc
    except OSError as exc:
        raise NgspiceError(f"ngspice ({exe}) could not be run: {exc}") from exc
    said = (run.stdout or "") + "\n" + (run.stderr or "")
    (work / "ngspice.log").write_text(said)
    if run.returncode != 0:
        first = next((ln.strip() for ln in said.splitlines() if "error" in ln.lower()), said.strip().splitlines()[-1] if said.strip() else "")
        raise NgspiceError(f"ngspice ({exe}) exited {run.returncode}: {first}")
    bad = next((ln.strip() for ln in said.splitlines() if "singular matrix" in ln.lower()), None)
    if bad:
        raise NgspiceError(f"ngspice found the network singular ({bad}): a node reaches no reference")
    bad = next((ln.strip() for ln in said.splitlines() if "ignored" in ln.lower()), None)
    if bad:
        raise NgspiceError(f"ngspice ignored a deck line ({bad})")
    solver = next((ln.strip() for ln in said.splitlines() if "as Direct Linear Solver" in ln), "")
    if not raw.exists():
        raise NgspiceError(f"ngspice ({exe}) wrote no rawfile")
    version, got = read_raw(raw.read_bytes())
    if version == "ngspice":
        version = _banner_version(exe, env, work)
    volts = {"0": 0.0}
    missing = []
    for n in nodes:
        if n == "0":
            continue
        if n.lower() not in got:
            missing.append(n)
            continue
        volts[n] = got[n.lower()]
    if missing:
        raise NgspiceError(f"ngspice's operating point names no voltage for node(s) {', '.join(missing[:6])}")
    return Op(volts=volts, ngspice=exe, version=version, solver=solver)


_BANNER: dict[str, str] = {}


def _banner_version(exe: str, env: dict, work: Path) -> str:
    """The version `exe -v` prints (`** ngspice-42 : Circuit level simulation program`), asked once per program, for an
    ngspice whose rawfile has no `Command:` line: ngspice 42 (Ubuntu 24.04's) writes none, where 45.2 and 47 write
    `Command: ngspice-45.2`. Plain "ngspice" when the banner names no version."""
    if exe not in _BANNER:
        try:
            said = subprocess.run([exe, "-v"], cwd=str(work), env=env, capture_output=True, text=True, timeout=TIMEOUT_S).stdout
        except (OSError, subprocess.TimeoutExpired):
            said = ""
        m = re.search(r"\bngspice-[0-9][\w.+~-]*", said)
        _BANNER[exe] = m.group(0) if m else "ngspice"
    return _BANNER[exe]


def read_raw(data: bytes) -> tuple[str, dict]:
    """(the `Command:` line's program, {node: V}) from an ngspice binary rawfile of one real operating point. The header
    is text up to `Binary:\\n`; then one little-endian double per variable, in the order `Variables:` lists them.
    A `voltage` variable `v(x)` is node `x` (ngspice lowercases names); anything else (a branch current) is left out."""
    head, sep, body = data.partition(b"Binary:\n")
    if not sep:
        raise NgspiceError("ngspice's rawfile has no binary section (not a binary rawfile)")
    hdr = head.decode("ascii", "replace")
    field = {}
    for ln in hdr.splitlines():
        k, colon, v = ln.partition(":")
        if colon and not ln.startswith(("\t", " ")):
            field.setdefault(k.strip().lower(), v.strip())
    if "operating point" not in field.get("plotname", "").lower():
        raise NgspiceError(f"ngspice's rawfile is a {field.get('plotname')!r} plot, not an operating point")
    if field.get("flags", "").lower() != "real":
        raise NgspiceError(f"ngspice's rawfile is {field.get('flags')!r}, not real")
    nvar, npts = int(field.get("no. variables", "0")), int(field.get("no. points", "0"))
    if npts != 1:
        raise NgspiceError(f"ngspice's rawfile has {npts} points, not one operating point")
    names = []
    after = hdr.split("Variables:", 1)[1] if "Variables:" in hdr else ""
    for ln in after.splitlines():
        parts = ln.split()
        if len(parts) >= 3 and parts[0].isdigit():
            names.append((parts[1].lower(), parts[2].lower()))
    if len(names) != nvar or len(body) < 8 * nvar:
        raise NgspiceError(f"ngspice's rawfile lists {len(names)} of {nvar} variables and {len(body)} bytes of values")
    vals = struct.unpack(f"<{nvar}d", body[: 8 * nvar])
    out = {}
    for (name, kind), v in zip(names, vals):
        if kind != "voltage":
            continue
        out[name[2:-1] if name.startswith("v(") and name.endswith(")") else name] = v
    return field.get("command", "ngspice").split(",")[0].strip() or "ngspice", out

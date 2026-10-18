"""Atomic stage outputs (2026-10-17).

The waist board's build 29 removed `placed/` (pcb41's `layout.gen.py`, the last good placement) when it
started, routed for ten hours, was killed by its runner's cap and left nothing. A stage used to clear its
outputs first and write them as it went, so a build that died part way had already destroyed the last
good result and had not yet made the next one.

Now a stage that writes a directory (`placed/`, `routed/`, `fab/`) writes it under a staging root beside
it, `layout/<name>/.stage-<pid>-<hex>/<stage>/`, and the result replaces the canonical directory only when
the stage **returns** (`Stage.commit`):

- a stage that returns — finished, refused, or unfinished with its facts — is this build's result: the
  directory it replaces moves to `layout/<name>/.prev/<stage>/` (the fallback, one per stage) and the
  staged one is renamed into place. A stage that wrote nothing leaves no directory; the earlier one is
  still moved to `.prev/`, so a refusal never leaves an older output standing where a plain build would
  call it done (the fifth review's finding 9);
- a stage that raises (a crash, Ctrl-C) or is killed changes nothing canonical: the staged root is
  removed on the way out, or, after a kill, by the next stage that starts in that layout (`sweep`, which
  removes a root whose process is gone).

The staging root sits one level below `layout/<name>/` so every file keeps its own name (`routed/
layout.kicad_pcb`); each path a stage records while staged is rewritten to its canonical form at commit
(`Stage.fix` on the result and the stamp's trace record, `Stage.fix_files` on the text files written),
so a staged build stamps, reports and writes the same bytes as before.
"""

from __future__ import annotations

import os
import secrets
import shutil
from pathlib import Path

STAGE_PREFIX = ".stage-"
PREV = ".prev"

_LIVE: set[str] = set()


def _alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def sweep(layout: Path) -> list[Path]:
    """Remove the staging roots under `layout` a killed build left: a root whose process is gone, or one
    of this process's that no open `Stage` owns. Returns what went."""
    layout = Path(layout)
    gone: list[Path] = []
    if not layout.is_dir():
        return gone
    for d in sorted(layout.iterdir()):
        if not (d.is_dir() and d.name.startswith(STAGE_PREFIX)):
            continue
        try:
            pid = int(d.name[len(STAGE_PREFIX) :].split("-")[0])
        except ValueError:
            continue
        mine = pid == os.getpid()
        if (mine and str(d) not in _LIVE) or (not mine and not _alive(pid)):
            shutil.rmtree(d, ignore_errors=True)
            gone.append(d)
    return gone


def retire(final: Path, *, record: Path | None = None) -> Path | None:
    """Move `final` to `.prev/<name>` beside it, replacing the fallback there; `record` (a stamp that lies
    outside the directory, the route's `layout/<name>/inputs.json`) goes with it as `.prev/<name>/inputs.json`.
    Nothing to move: the fallback is kept as it is, and a stray `record` is removed. Returns the fallback."""
    final = Path(final)
    if not final.exists():
        if record is not None and Path(record).exists():
            Path(record).unlink()
        return None
    prev = final.parent / PREV / final.name
    if prev.exists():
        shutil.rmtree(prev)
    prev.parent.mkdir(parents=True, exist_ok=True)
    if record is not None and Path(record).exists():
        # The stamp first: a kill between the two moves leaves the canonical directory unstamped (stale),
        # never stamped for a directory that has gone.
        tmp_record = final.parent / PREV / f".{final.name}.inputs.json"
        os.replace(record, tmp_record)
        os.replace(final, prev)
        os.replace(tmp_record, prev / "inputs.json")
    else:
        os.replace(final, prev)
    return prev


def _retoken(value, old: str, new: str):
    if isinstance(value, str):
        return value.replace(old, new) if old in value else value
    if isinstance(value, dict):
        for k in list(value):
            v = value[k]
            nk = _retoken(k, old, new) if isinstance(k, str) else k
            nv = _retoken(v, old, new)
            if nk != k:
                del value[k]
            value[nk] = nv
        return value
    if isinstance(value, list):
        value[:] = [_retoken(v, old, new) for v in value]
        return value
    if isinstance(value, tuple):
        return tuple(_retoken(v, old, new) for v in value)
    return value


class Stage:
    """One stage's staged output directory. `with Stage(final) as st:` gives `st.dir` to write into; a
    normal exit commits (`commit`), an exception discards the staged root and re-raises."""

    def __init__(self, final: Path, *, record: Path | None = None):
        self.final = Path(final)
        self.layout = self.final.parent
        self.record = record
        self.results: list = []
        self.before: list = []
        self.after: list = []
        self.layout.mkdir(parents=True, exist_ok=True)
        sweep(self.layout)
        self.root = self.layout / f"{STAGE_PREFIX}{os.getpid()}-{secrets.token_hex(4)}"
        self.dir = self.root / self.final.name
        self.dir.mkdir(parents=True)
        _LIVE.add(str(self.root))
        self.token = self.root.name + "/"
        self.committed: bool | None = None

    # -- paths
    def fix(self, value):
        """`value` (a result dict, a trace record) with every staged path written as its canonical one,
        in place where it is a dict or a list."""
        return _retoken(value, self.token, "")

    def fix_files(self) -> list[str]:
        """Rewrite every text file under the staged directory that names the staging root (fab's
        `report.json` writes its paths relative to the layout directory). Returns the files rewritten."""
        token = self.token.encode()
        out = []
        for p in sorted(self.dir.rglob("*")):
            if not p.is_file():
                continue
            data = p.read_bytes()
            if token not in data:
                continue
            p.write_bytes(data.replace(token, b""))
            out.append(p.relative_to(self.dir).as_posix())
        return out

    def keep(self, result) -> None:
        """A result dict to `fix` at commit (the stage's returns happen inside the `with`)."""
        self.results.append(result)

    def last(self, fn) -> None:
        """Run `fn` on the staged directory just before the swap: a record of what the stage wrote, in
        the directory it describes, swapped in with it."""
        self.before.append(fn)

    def then(self, fn) -> None:
        """Run `fn` after the swap (the route's stamp lies outside its directory and is written last)."""
        self.after.append(fn)

    # -- the swap
    def commit(self) -> None:
        for r in self.results:
            self.fix(r)
        self.fix_files()
        for fn in self.before:
            fn()
        retire(self.final, record=self.record)
        if any(self.dir.iterdir()):
            os.replace(self.dir, self.final)
        self._drop()
        self.committed = True
        for fn in self.after:
            fn()

    def discard(self) -> None:
        self._drop()
        self.committed = False

    def _drop(self) -> None:
        shutil.rmtree(self.root, ignore_errors=True)
        _LIVE.discard(str(self.root))

    def __enter__(self) -> "Stage":
        return self

    def __exit__(self, exc_type, exc, tb) -> bool:
        if exc_type is None:
            self.commit()
        else:
            self.discard()
        return False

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

2026-10-18 (refute2:infra): the canonical and staged directories are exchanged in one step where the system can
(`exchange`), so a kill never leaves no canonical directory; a stamp that lies outside the directory (the route's
`inputs.json`) is written into the staging root by the stage (`Stage.record_path`) and replaces the old one in the
next rename, the old one copied to `.prev/` first. The sch stage's outputs are files in `layout/<name>/` itself, not
a directory: `FileStage` stages them one file at a time, with the stamp moved out first and in last.
"""

from __future__ import annotations

import os
import secrets
import shutil
from pathlib import Path

STAGE_PREFIX = ".stage-"
PREV = ".prev"
BUILT = frozenset({"placed", "routed", "fab", "sch"})
"""The build's stage outputs a review shows: the place, route and fab directories, and the sch stage's files (`FileStage`
named `sch`). A stage that replaces or retires one of them supersedes the review pages (`retire_review`)."""
REVIEW = "review"
REVIEW_PAGES = ("index.html", "static.html")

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


def retire_review(layout: Path) -> Path | None:
    """`layout/review/` moved to `.prev/review/` when it holds a review page: called when a stage replaces or retires an
    output the pages show (`BUILT`), and when the build refuses a source at load. The pages say "fresh through <stage>"
    of the board they were made from, and nothing in a static page can notice that the build has since superseded it
    (r5b refute: after a refused layout.core.py or board.py, and after a successful rebuild that changed the BOM,
    review/static.html still said "fresh through fab (fab package written)" of the old board). Returns the fallback."""
    d = Path(layout) / REVIEW
    if not any((d / n).is_file() for n in REVIEW_PAGES):
        return None
    return retire(d)


def retire(final: Path, *, record: Path | None = None) -> Path | None:
    """Move `final` to `.prev/<name>` beside it, replacing the fallback there; `record` (a stamp that lies
    outside the directory, the route's `layout/<name>/inputs.json`) goes with it as `.prev/<name>/inputs.json`.
    Nothing to move: the fallback is kept as it is, and a stray `record` is removed. Returns the fallback. A stage
    output a review shows (`BUILT`) takes the review pages with it (`retire_review`)."""
    final = Path(final)
    if not final.exists():
        if record is not None and Path(record).exists():
            Path(record).unlink()
        return None
    if final.name in BUILT and final.name != REVIEW:
        retire_review(final.parent)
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


_RENAME_SWAP = 0x2  # macOS <stdio.h>: renamex_np's RENAME_SWAP
_RENAME_EXCHANGE = 0x2  # Linux <linux/fs.h>: renameat2's RENAME_EXCHANGE
_AT_FDCWD = -100


def exchange(a: Path, b: Path) -> bool:
    """Swap the two paths in one atomic step (`renamex_np(RENAME_SWAP)` on macOS, `renameat2(RENAME_EXCHANGE)` on
    Linux). False, with nothing changed, where the system or the file system cannot."""
    import ctypes
    import ctypes.util
    import sys

    try:
        libc = ctypes.CDLL(ctypes.util.find_library("c") or None, use_errno=True)
        fa, fb = os.fsencode(str(a)), os.fsencode(str(b))
        if sys.platform == "darwin":
            fn = libc.renamex_np
            fn.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint]
            return fn(fa, fb, _RENAME_SWAP) == 0
        if sys.platform.startswith("linux"):
            fn = libc.renameat2
            fn.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
            return fn(_AT_FDCWD, fa, _AT_FDCWD, fb, _RENAME_EXCHANGE) == 0
    except (AttributeError, OSError):
        return False
    return False


def _retoken(value, old: str, new: str, tail: str | None = None):
    """`value` with `old` written as `new` in every string, in place where it is a dict or a list; with `tail`, a
    string that ends in it loses it too (`FileStage`: the staging root is the canonical directory itself, so the
    directory a tool was handed, `layout/<name>/.stage-<pid>-<hex>`, is written `layout/<name>`)."""
    if isinstance(value, str):
        if old in value:
            value = value.replace(old, new)
        if tail and value.endswith(tail):
            value = value[: -len(tail)]
        return value
    if isinstance(value, dict):
        for k in list(value):
            v = value[k]
            nk = _retoken(k, old, new, tail) if isinstance(k, str) else k
            nv = _retoken(v, old, new, tail)
            if nk != k:
                del value[k]
            value[nk] = nv
        return value
    if isinstance(value, list):
        value[:] = [_retoken(v, old, new, tail) for v in value]
        return value
    if isinstance(value, tuple):
        return tuple(_retoken(v, old, new, tail) for v in value)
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
        staged_record = self.root / self.record.name if self.record is not None else None
        if any(self.dir.iterdir()) and self.final.is_dir():
            # The directories are exchanged in one step where the system can (`exchange`), so a kill never leaves no
            # canonical directory (refute2:infra 2026-10-18: a kill between `retire`'s rename and the staged one left
            # no `routed/` and no stamp, and the next build swept the complete staged route). The stage's own record,
            # written beside its directory, then replaces the old one in one rename; until it does, the old record
            # lies beside the new directory, and a stamp is checked by content, so that is stale (or, byte for byte
            # the same board, true). The old record is copied for `.prev/` first, never moved out.
            tmp_record = None
            if self.record is not None and Path(self.record).exists():
                (self.layout / PREV).mkdir(exist_ok=True)
                tmp_record = self.layout / PREV / f".{self.final.name}.inputs.json"
                shutil.copy2(self.record, tmp_record)
            if exchange(self.dir, self.final):
                if staged_record is not None and staged_record.is_file():
                    os.replace(staged_record, self.record)
                elif self.record is not None and Path(self.record).exists():
                    Path(self.record).unlink()  # the stage wrote no record: its result is unstamped
                prev = self.layout / PREV / self.final.name
                if prev.exists():
                    shutil.rmtree(prev)
                prev.parent.mkdir(parents=True, exist_ok=True)
                os.replace(self.dir, prev)  # the old directory, now at the staged path
                if tmp_record is not None:
                    os.replace(tmp_record, prev / "inputs.json")
            else:
                if tmp_record is not None:
                    tmp_record.unlink()
                retire(self.final, record=self.record)
                os.replace(self.dir, self.final)
                self._take_record(staged_record)
        else:
            retire(self.final, record=self.record)
            if any(self.dir.iterdir()):
                os.replace(self.dir, self.final)
                self._take_record(staged_record)
        if self.final.name in BUILT:
            retire_review(self.layout)  # the pages show the output this stage just replaced
        self._drop()
        self.committed = True
        for fn in self.after:
            fn()

    def _take_record(self, staged: Path | None) -> None:
        """The stage's record of its directory (the route's `inputs.json`, which lies outside `routed/`), written into
        the staging root by the stage (`record_path`) and moved in just after the directory it describes."""
        if staged is not None and staged.is_file():
            os.replace(staged, self.record)

    def record_path(self) -> Path:
        """Where the stage writes its record of `dir` (`record`'s name, in the staging root): `commit` moves it into
        place right after the directory, so no step of the stage runs between the swap and the stamp."""
        if self.record is None:
            raise ValueError("this stage has no record")
        return self.root / Path(self.record).name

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


class FileStage(Stage):
    """A stage whose outputs are files lying directly in `layout/<name>/`, not a directory of their own: the sch
    stage's `schematic.kicad_sch`, `schematic.gen.py` and their stamp `schematic.inputs.json` (refute2:infra
    2026-10-18: the sch stage deleted its stamp first and rewrote the sheet and gen in place, so a build killed 1 s
    into it left the stamp gone and gen a first draft, which review then showed without a warning).

    `st.dir` is the staging root itself, so a staged file keeps its own name one level down
    (`layout/<name>/.stage-<pid>-<hex>/schematic.kicad_sch`) and `fix` writes it as its canonical path. The stage
    writes its stamp there too (`record`, a file name), from the staged bytes. At `commit` the files this stage
    `owns` (its outputs, and strays it does not keep, such as a `.kicad_pro` beside the sheet) and its stamp move to
    `layout/<name>/.prev/<name>/`, the stamp first; every staged file is renamed into place, and the staged stamp
    last. A kill between those renames leaves the canonical files unstamped (stale), never stamped for files that
    are not the ones it names. A stage that raises or is killed changes nothing canonical, as `Stage`."""

    def __init__(self, layout: Path, *, name: str, owns: tuple[str, ...], record: str):
        self.owns = tuple(owns)
        self.record_name = record
        super().__init__(Path(layout) / name)
        # The staged files sit in the root itself: no `<name>/` directory below it.
        self.dir.rmdir()
        self.dir = self.root

    def fix(self, value):
        return _retoken(value, self.token, "", tail="/" + self.root.name)

    def commit(self) -> None:
        for r in self.results:
            self.fix(r)
        self.fix_files()
        for fn in self.before:
            fn()
        stamp = self.root / self.record_name
        staged = sorted(p for p in self.root.iterdir() if p.is_file() and p != stamp)
        old = [self.layout / n for n in self.owns if (self.layout / n).is_file()]
        canon_stamp = self.layout / self.record_name
        if old or canon_stamp.exists():
            prev = self.layout / PREV / self.final.name
            if prev.exists():
                shutil.rmtree(prev)
            prev.mkdir(parents=True)
            if canon_stamp.exists():
                os.replace(canon_stamp, prev / self.record_name)
            for p in old:
                os.replace(p, prev / p.name)
        for p in staged:
            os.replace(p, self.layout / p.name)
        if stamp.exists():
            os.replace(stamp, canon_stamp)
        if self.final.name in BUILT:
            retire_review(self.layout)  # the pages show the sheet this stage just replaced
        self._drop()
        self.committed = True
        for fn in self.after:
            fn()

"""Run the known-answer cases of `tests/fixtures/kicad_kat/` through `kicad-cli pcb drc` (docs/kicad-kat.md).

`run_all` copies each case's checked-in files to a scratch directory (kicad-cli writes beside a board) and runs
every invocation the case lists, in parallel: about 2.5 s of kicad-cli start-up per run on a tiny board.
`Hit` is one reported item reduced to what the tests pin: severity, type, the rule KiCad names, the first
`actual` it prints, and the items it names (sorted: KiCad's own order varies between runs).
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent / "fixtures" / "kicad_kat"
sys.path.insert(0, str(FIXTURES))

import make_kat  # noqa: E402


@dataclass(frozen=True)
class Hit:
    severity: str
    type: str
    rule: str | None
    actual: str | None
    items: tuple[str, ...]
    description: str

    def short(self) -> tuple:
        return (self.severity, self.type, self.rule, self.actual)


@dataclass
class Run:
    flags: tuple[str, ...]
    returncode: int
    doc: dict
    stderr: str

    def _hits(self, key: str) -> list[Hit]:
        return sorted((hit(v) for v in self.doc.get(key) or []), key=lambda h: (h.short()[:2], h.rule or "", h.actual or "", h.items))

    @property
    def violations(self) -> list[Hit]:
        return self._hits("violations")

    @property
    def unconnected(self) -> list[Hit]:
        return self._hits("unconnected_items")

    @property
    def parity(self) -> list[Hit]:
        return self._hits("schematic_parity")

    def short(self) -> list[tuple]:
        """Every violation as (severity, type, rule, actual), in a stable order."""
        return [h.short() for h in self.violations]


# `(rule 'name' ...` for most checks; `(name maximum gap ...` / `(name minimum ...` for the two pair checks.
_RULE = re.compile(r"\((?:rule '([^']+)'|(\S+) (?:minimum|maximum) )")
_ACTUAL = re.compile(r"actual (-?[0-9.]+(?: mm)?)")


def hit(v: dict) -> Hit:
    desc = str(v.get("description", ""))
    m = _RULE.search(desc)
    a = _ACTUAL.search(desc)
    items = tuple(sorted(str(i.get("description", "")) for i in v.get("items") or []))
    return Hit(str(v.get("severity", "")), str(v.get("type", "")), (m.group(1) or m.group(2)) if m else None, a.group(1) if a else None, items, desc)


def kicad_version(cli: str) -> str:
    return subprocess.run([cli, "version"], capture_output=True, text=True).stdout.strip()


def _run_one(cli: str, work: Path, name: str, flags: tuple[str, ...], i: int) -> Run:
    out = work / name / f"drc{i}.json"
    pcb = work / name / f"{name}.kicad_pcb"
    proc = subprocess.run([cli, "pcb", "drc", "--format", "json", *flags, "-o", str(out), str(pcb)], capture_output=True, text=True)
    doc = json.loads(out.read_text()) if out.exists() else {}
    return Run(flags, proc.returncode, doc, proc.stderr)


def run_all(cli: str, work: Path, names: list[str] | None = None, workers: int | None = None) -> dict[str, list[Run]]:
    """{case: [Run per invocation]} for every case (or `names`), from the checked-in files."""
    cases = make_kat.cases()
    todo = []
    for name, case in cases.items():
        if names and name not in names:
            continue
        shutil.copytree(FIXTURES / name, work / name)
        todo += [(name, flags, i) for i, flags in enumerate(case.runs)]
    with ThreadPoolExecutor(max_workers=workers or min(8, os.cpu_count() or 2)) as pool:
        runs = list(pool.map(lambda t: _run_one(cli, work, *t), todo))
    out: dict[str, list[Run]] = {}
    for (name, _flags, _i), run in zip(todo, runs):
        out.setdefault(name, []).append(run)
    return out

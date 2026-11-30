# SPDX-License-Identifier: GPL-3.0-or-later
"""A headless KiCad for the live tests: `kicad-cli api-server --socket <path> <project>` on a scratch copy, started
and stopped by the test (SIGTERM, as §34.15 measured: rc 0, the socket removed). Every run of these tests goes
through the machine's heavy.py lock, so one KiCad runs at a time."""
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.dirname(HERE)
if PLUGIN not in sys.path:
    sys.path.insert(0, PLUGIN)

import shim  # noqa: E402
from kiapi.client import Client, Refused, PB  # noqa: E402

REPO = os.path.dirname(PLUGIN)
CORPUS = os.path.join(REPO, "tests", "corpus", "h2h-2026-11")
KICAD_CLI = os.environ.get("PCBC_KICAD_CLI", shim.KICAD_CLI)
PCBC = os.environ.get("PCBC_BIN", os.path.join(REPO, "target", "release", "pcbc"))
# The owner's EdgeBoard, read only: the tests copy it.
MAD_EDGE = os.environ.get("PCBC_MAD_EDGE", os.path.expanduser("~/Documents/MaD/Hardware/EdgeBoard/KiCad"))


PIN = "10.99.0-6353-g0ef63a79e8"


def kicad_version():
    """The full version kicad-cli reports (`version --format about`; the plain format omits the build)."""
    out = subprocess.run([KICAD_CLI, "version", "--format", "about"], capture_output=True, text=True).stdout
    for line in out.splitlines():
        if line.startswith("Version:"):
            return line.split(":", 1)[1].split(",")[0].strip()
    return None


def available():
    """Why the live tests cannot run here, or None."""
    if not os.path.exists(KICAD_CLI):
        return f"no kicad-cli at {KICAD_CLI}"
    if not os.path.exists(PCBC):
        return f"no pcbc at {PCBC} (cargo build --release, or PCBC_BIN)"
    if os.environ.get("PCBC_LIVE") != "1":
        return "the live tests start KiCad: run them under heavy.py with PCBC_LIVE=1"
    return None


def copy_arm(stem, arm, into):
    """A corpus arm's project copied whole into `into/<stem>`, with the corpus's part library and the circuit's base
    physics file (and the files it loads) beside it."""
    dst = os.path.join(into, stem)
    shutil.copytree(os.path.join(CORPUS, stem, arm), dst)
    shutil.copytree(os.path.join(CORPUS, "components"), os.path.join(dst, "components"))
    for f in (f"{stem}_reqs.star", "h2h_2026_11.star"):
        shutil.copy(os.path.join(CORPUS, f), os.path.join(dst, f))
    shutil.copy(os.path.join(CORPUS, f"{stem}.gate-h2h.physics.star" if stem == "buck" else f"{stem}.gate-h2h-land.physics.star"), os.path.join(dst, f"{stem}.physics.star"))
    return dst


def appendix(n):
    """Appendix A's physics file `n` (`"A.2"`) as docs/rust-architecture.md §32.A writes it: the flat files every
    field of which the window can edit."""
    with open(os.path.join(REPO, "docs", "rust-architecture.md"), encoding="utf-8") as f:
        doc = f.read()
    at = doc.index(f"#### {n} ")
    start = doc.index("```python\n", at) + len("```python\n")
    return doc[start:doc.index("```\n", start)]


def copy_flat(into):
    """buck kicad-r1 with appendix A.2 as its physics file (and the fab profile it loads)."""
    d = copy_arm("buck", "kicad-r1", into)
    with open(os.path.join(d, "buck.physics.star"), "w", encoding="utf-8") as f:
        f.write(appendix("A.2"))
    return d


def save_sheet(d, stem):
    """The project's root sheet saved by the pinned KiCad, as an owner's sheet is: a sheet an older build wrote (the
    corpus's buck, `version 20260306`) opens marked modified, and would show "unsaved edits (sheet)" with no edit made
    (§34.3.3)."""
    with Server(d, stem) as s:
        s.open("sch")
        docs = s.client.call(PB["common.commands.editor_commands_pb2"].GetOpenDocuments(type=PB["common.types.base_types_pb2"].DOCTYPE_SCHEMATIC)).documents
        s.client.call(PB["common.commands.project_commands_pb2"].SaveDocument(document=docs[0]))


def copy_edge(into):
    """A copy of the owner's MaD_Edge project (never the original)."""
    dst = os.path.join(into, "MaD_Edge")
    shutil.copytree(MAD_EDGE, dst, ignore=shutil.ignore_patterns("*-backups", ".pcbc", "~*.lck", "fp-info-cache", ".history"))
    return dst


class Server:
    """kicad-cli api-server on one project, with a client on its socket."""

    def __init__(self, project_dir, stem):
        self.dir = project_dir
        self.stem = stem
        self.sock_dir = tempfile.mkdtemp(prefix="pcbc-kicad-api-")
        self.socket = os.path.join(self.sock_dir, "api.sock")
        self.proc = None
        self.client = None

    def __enter__(self):
        pro = os.path.join(self.dir, f"{self.stem}.kicad_pro")
        self.proc = subprocess.Popen([KICAD_CLI, "api-server", "--socket", self.socket, pro], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.client = Client(self.socket, token="")
        deadline = time.time() + 30
        cmds = PB["common.commands.base_commands_pb2"]
        while True:
            try:
                self.client.call(cmds.Ping())
                break
            except Exception:
                self.client.close()
                if time.time() > deadline or self.proc.poll() is not None:
                    self.__exit__()
                    raise RuntimeError(f"kicad-cli api-server did not answer on {self.socket}")
                time.sleep(0.1)
        self.client.calls.clear()
        return self

    def open_board(self):
        """Open the project's board, as the PCB editor holds it."""
        self.open("pcb")

    def open(self, kind):
        """Open the project's board (`pcb`) or schematic (`sch`), as its editor holds it."""
        p = PB["common.commands.project_commands_pb2"]
        t = PB["common.types.base_types_pb2"]
        doc_type, ext = (t.DOCTYPE_PCB, "kicad_pcb") if kind == "pcb" else (t.DOCTYPE_SCHEMATIC, "kicad_sch")
        self.client.call(p.OpenDocument(type=doc_type, path=os.path.join(self.dir, f"{self.stem}.{ext}")))
        self.client.calls.clear()

    def __exit__(self, *exc):
        if self.client is not None:
            self.client.close()
        if self.proc is not None and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(timeout=20)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        shutil.rmtree(self.sock_dir, ignore_errors=True)


__all__ = ["PIN", "kicad_version", "Server", "Refused", "PB", "copy_arm", "copy_flat", "copy_edge", "save_sheet", "appendix", "available", "PCBC", "KICAD_CLI", "REPO", "CORPUS"]

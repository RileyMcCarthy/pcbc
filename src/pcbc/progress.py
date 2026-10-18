"""Where a long build is, said on stderr while it runs (2026-10-16).

The waist board's build 29 ran ten hours and its log stayed empty: `pcbc build` printed its JSON only at
the end, stdout was block-buffered into a file, and the process was killed before the end. A stage, a net
or a link that takes an hour has to be visible while it runs.

Two parts. `note(...)` records where the build is (the stage, and inside the router the net and the link);
it costs a dict write and prints nothing. `beat()` is a context manager the CLI wraps a build in: while it
is open, every stage change is printed at once and a heartbeat line is printed every `EVERY_S` seconds from
a daemon thread — so a line reaches the log at least every minute even while one A* search runs. Every line
goes to stderr and is flushed. The thread only reads the state; nothing here decides anything, so the
build's output does not depend on whether it is watched.
"""

from __future__ import annotations

import os
import sys
import threading
import time
from contextlib import contextmanager

EVERY_S = 30.0
"""The heartbeat's period, in seconds: half the minute a line must arrive within."""

_state: dict = {"stage": "", "detail": "", "since": 0.0}
_lock = threading.Lock()
_active = {"on": False, "t0": 0.0, "cpu0": 0.0}


def _line(head: str) -> str:
    wall = time.monotonic() - _active["t0"]
    cpu = time.process_time() - _active["cpu0"]
    h, rem = divmod(int(wall), 3600)
    m, s = divmod(rem, 60)
    st = _state["stage"] or "start"
    detail = f": {_state['detail']}" if _state["detail"] else ""
    return f"pcbc {head} {h:d}:{m:02d}:{s:02d} cpu {cpu:.0f} s | {st}{detail}"


def _say(text: str) -> None:
    try:
        print(text, file=sys.stderr, flush=True)
    except (OSError, ValueError):  # a closed stream must never stop a build
        pass


def note(stage: str | None = None, detail: str = "") -> None:
    """Record where the build is. A new `stage` is printed at once while a `beat` is open; a new detail
    (a net, a link) waits for the next heartbeat."""
    with _lock:
        changed = stage is not None and stage != _state["stage"]
        if stage is not None:
            _state["stage"] = stage
        _state["detail"] = detail
        if changed:
            _state["since"] = time.monotonic()
    if changed and _active["on"]:
        _say(_line("stage"))


def heartbeat_line() -> str:
    """The line the heartbeat prints now (for a test)."""
    with _lock:
        return _line("alive")


@contextmanager
def beat(every: float | None = None):
    """Print where the build is every `every` seconds (`EVERY_S`, read when the block opens) on stderr while
    the block runs. `PCBC_PROGRESS=0` turns it off. Re-entrant: an inner `beat` inside an open one does nothing."""
    every = EVERY_S if every is None else every
    if _active["on"] or os.environ.get("PCBC_PROGRESS", "1") == "0":
        yield
        return
    stop = threading.Event()
    _active.update(on=True, t0=time.monotonic(), cpu0=time.process_time())
    with _lock:
        _state.update(stage="", detail="", since=time.monotonic())

    def run() -> None:
        while not stop.wait(every):
            with _lock:
                text = _line("alive")
            _say(text)

    th = threading.Thread(target=run, name="pcbc-progress", daemon=True)
    th.start()
    _say(_line("start"))
    try:
        yield
    finally:
        stop.set()
        th.join(timeout=every + 1.0)
        _say(_line("end"))
        _active["on"] = False

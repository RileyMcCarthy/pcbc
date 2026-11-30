# SPDX-License-Identifier: GPL-3.0-or-later
"""What every action's entrypoint runs (docs/rust-architecture.md §34.3.1, §34.7). First, stdout and stderr go to a
log file: KiCad reads an action's output only when it ends, so a long-lived window that filled the pipe could block.
Then the action's request (the action, the editor it was pressed in and, for the Physics window, the scope of that
editor's selection) goes to the project's physics window: handed to the running one, which takes it at its next poll,
or this process becomes the window. KiCad's status bar shows the exit code and the last line of stderr."""
import io
import os
import sys
import tempfile
import traceback

LOG_DIR = os.path.join(tempfile.gettempdir(), "pcbc-kicad")
# The characters after which a log, at the end of a line, becomes `<name>.log.1` (replacing the one before) and a new
# one begins, so a window that runs for days keeps about twice this on disk: room for thousands of tracebacks. It is
# no measure of anything.
LOG_CAP = 4 << 20


class Log(io.TextIOBase):
    """An action's log: line-buffered UTF-8 at `name`, moved to `name + ".1"` at the first line end past LOG_CAP
    characters."""

    def __init__(self, name):
        super().__init__()
        self.name = name
        self._begin()

    def _begin(self):
        self.file = open(self.name, "w", encoding="utf-8", buffering=1)
        self.size = 0

    def write(self, text):
        n = self.file.write(text)
        self.size += n
        if self.size >= LOG_CAP and text.endswith("\n"):
            self.file.close()
            os.replace(self.name, self.name + ".1")
            self._begin()
        return n

    def flush(self):
        self.file.flush()


def log_to(name):
    """stdout and stderr to `$TMPDIR/pcbc-kicad/<name>.log` (`Log`); the open log."""
    os.makedirs(LOG_DIR, exist_ok=True)
    log = Log(os.path.join(LOG_DIR, f"{name}.log"))
    sys.stdout = sys.stderr = log
    return log


def run(action, editor, connect, open_window, message):
    """The action pressed in `editor`: (exit code, the line KiCad's status bar shows). `open_window(session, lock,
    request)` becomes the window; `message` shows a stop before there is one. A fact that stops it (`Stop`, a
    refusal, no reply from KiCad's API) is shown in its own words; any other failure is the plugin's, its traceback in
    the log and its type and message shown."""
    import flows
    import session
    import shim
    from kiapi.client import Refused, Unanswered

    try:
        client = connect()
        try:
            path, stem, request = flows.request(client, action, editor)
            lock = session.take_lock(path)
            if lock is None:
                session.hand_over(path, request)
                return 0, "handed to the project's physics window"
            pcbc, why = session.find_pcbc(client)
            if why:
                print(why)
            s = session.Session(client, path, stem, pcbc, why=why)
            open_window(s, lock, request)
            return 0, f"the physics window ended: {s.gone}" if s.gone else "the physics window closed"
        finally:
            client.close()
    except (shim.Stop, Refused, Unanswered) as e:
        said = str(e)
    except Exception as e:  # noqa: BLE001 - the plugin's own failure, reported, never swallowed
        traceback.print_exc()
        said = f"the plugin failed: {type(e).__name__}: {e}"
    print(said)
    message(said)
    return 1, said


def main(action, editor="pcb"):
    log = log_to(f"{action}-{editor}")
    import window
    from kiapi.client import Client

    code, said = run(action, editor, Client, window.run, window.message)
    log.flush()
    try:
        sys.__stderr__.write(f"pcbc {action}: {said} (log {log.name})\n")
    except BrokenPipeError:
        print(f"KiCad, which reads this line, is gone: {said}")
    sys.exit(code)

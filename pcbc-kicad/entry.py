# SPDX-License-Identifier: GPL-3.0-or-later
"""What every action's entrypoint runs (docs/rust-architecture.md §34.7). First, stdout and stderr go to a log file:
KiCad reads an action's output only when it ends, so a long-lived window that filled the pipe could block (§34.3.1).
Then the action's steps (`flows`), shown in the findings window (`ui`). KiCad's status bar shows the exit code and
the last line of stderr."""
import os
import sys
import tempfile
import traceback

LOG_DIR = os.path.join(tempfile.gettempdir(), "pcbc-kicad")


def _log(action):
    os.makedirs(LOG_DIR, exist_ok=True)
    f = open(os.path.join(LOG_DIR, f"{action}.log"), "w", encoding="utf-8", buffering=1)
    sys.stdout = sys.stderr = f
    return f


def pcbc_binary(client, ui):
    """The pcbc binary (§34.3.1): the path saved in the plugin's settings, `$PCBC_BIN`, `~/.cargo/bin/pcbc`,
    `/usr/local/bin/pcbc`; when none is there, the owner locates it and the path is saved."""
    import actions
    import shim

    settings = shim.settings_file(actions.plugin_settings_path(client, shim.IDENTIFIER))
    text = None
    if os.path.exists(settings):
        with open(settings, encoding="utf-8") as f:
            text = f.read()
    candidates = shim.pcbc_candidates(shim.saved_pcbc(text), os.environ, os.path.expanduser("~"))
    try:
        return shim.find_pcbc(candidates, os.path.isfile)
    except shim.Stop as e:
        chosen = ui.locate_pcbc(str(e))
        if not chosen:
            raise
        os.makedirs(os.path.dirname(settings), exist_ok=True)
        with open(settings, "w", encoding="utf-8") as f:
            f.write(shim.settings_text(chosen))
        return chosen


def run(action, ui, connect):
    """The action, its findings shown: (exit code, the line KiCad's status bar shows). A fact that stops it (`Stop`, a
    refusal, no reply from KiCad's API) is shown to the owner in its own words; any other failure is the plugin's, its
    traceback in the log and its type and message shown."""
    import flows
    import shim
    from kiapi.client import Refused, Unanswered

    try:
        with connect() as client:
            pcbc = pcbc_binary(client, ui)
            if action == "verify":
                result = flows.verify_physics(client, pcbc)
            elif action == "full":
                result = flows.full_check(client, pcbc)
            else:
                result = flows.sync_rules(client, pcbc, ui.approve)
            ui.show(client, result)
        return 0, "done"
    except (shim.Stop, Refused, Unanswered) as e:
        said = str(e)
    except Exception as e:  # noqa: BLE001 - the plugin's own failure, reported, never swallowed
        traceback.print_exc()
        said = f"the plugin failed: {type(e).__name__}: {e}"
    print(said)
    ui.message(said)
    return 1, said


def main(action):
    log = _log(action)
    import ui
    from kiapi.client import Client

    code, said = run(action, ui.Window(), Client)
    log.flush()
    sys.__stderr__.write(f"pcbc {action}: {said} (log {log.name})\n")
    sys.exit(code)

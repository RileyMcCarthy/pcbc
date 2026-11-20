# SPDX-License-Identifier: GPL-3.0-or-later
"""Every way an action can stop reaches the owner (§34.6, §34.7.1): no reply from KiCad's API, a pcbc the system
cannot run, a live board that cannot be written, and the plugin's own failure, each shown in the window and named in
the line KiCad's status bar shows; none ends as a traceback in the log alone. Runs in the plugin's environment (pynng,
protobuf), with no KiCad and no window."""
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import entry  # noqa: E402
import flows  # noqa: E402
import shim  # noqa: E402
from kiapi.client import Client  # noqa: E402


class Owner:
    """The window as `entry.run` uses it: what it was shown."""

    def __init__(self):
        self.messages = []
        self.shown = []

    def message(self, text):
        self.messages.append(text)

    def show(self, client, result):
        self.shown.append(result)

    def approve(self, lines):
        return False

    def locate_pcbc(self, why):
        return None


class Broken:
    """A client whose call raises what no KiCad answer raises: a fault of the plugin's own."""

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        pass

    def call(self, command):
        raise KeyError("response")


class Failures(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="pcbc-kicad-fail-", dir=os.environ.get("PCBC_SCRATCH"))

    def tearDown(self):
        shutil.rmtree(self.work, ignore_errors=True)

    def test_no_reply_from_kicads_api_is_shown(self):
        socket = os.path.join(self.work, "none.sock")
        owner = Owner()
        code, said = entry.run("verify", owner, lambda: Client(socket, token="", timeout_ms=500))
        self.assertEqual(code, 1)
        self.assertTrue(said.startswith(f"KiCad's API at ipc://{socket} did not answer GetPluginSettingsPath: "), said)
        self.assertEqual(owner.messages, [said])
        self.assertEqual(owner.shown, [])

    def test_the_plugins_own_failure_is_shown_with_its_type(self):
        owner = Owner()
        code, said = entry.run("sync", owner, Broken)
        self.assertEqual((code, said), (1, "the plugin failed: KeyError: 'response'"))
        self.assertEqual(owner.messages, [said])

    def test_a_pcbc_the_system_cannot_run_stops_the_action(self):
        missing = os.path.join(self.work, "pcbc")
        with self.assertRaises(shim.Stop) as e:
            flows.run_pcbc([missing, "verify", self.work, "--json"], "verify")
        self.assertTrue(str(e.exception).startswith(f"pcbc at {missing} could not be run: "), str(e.exception))
        os.makedirs(missing)
        with self.assertRaises(shim.Stop):
            flows.run_pcbc([missing, "verify"], "verify")

    def test_a_live_board_that_cannot_be_written_stops_the_action(self):
        blocker = os.path.join(self.work, "live")
        with open(blocker, "w", encoding="utf-8") as f:
            f.write("a file where the directory goes\n")
        target = os.path.join(blocker, "buck.kicad_pcb")
        with self.assertRaises(shim.Stop) as e:
            flows.write_atomic(target, "(kicad_pcb)")
        self.assertTrue(str(e.exception).startswith(f"the live board was not written to {target}: "), str(e.exception))


if __name__ == "__main__":
    unittest.main()

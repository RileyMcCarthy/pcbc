# SPDX-License-Identifier: GPL-3.0-or-later
"""The package as KiCad loads it (§34.7): the generated classes are protoc 29.3's output from the pin's protos (P1
item 1: regenerated and compared file by file), the protos are the pin's (their sha-256s as fetched at 0ef63a79e8,
PIN.json), `plugin.json` meets KiCad's plugin schema and names files that exist, `requirements.txt` pins §34.7.3's
six packages, and the licence is the GPL's text. Standard library only."""
import filecmp
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
import hashlib

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.dirname(HERE)
KIAPI = os.path.join(PLUGIN, "kiapi")
SCHEMA = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/schemas/api.v1.schema.json"


def protoc():
    path = shutil.which("protoc")
    if not path:
        return None, "no protoc"
    version = subprocess.run([path, "--version"], capture_output=True, text=True).stdout.strip()
    return path, version


def files_under(root, suffix):
    out = []
    for d, _, fs in os.walk(root):
        out.extend(os.path.relpath(os.path.join(d, f), root) for f in fs if f.endswith(suffix))
    return sorted(out)


class TheGeneratedClasses(unittest.TestCase):
    def test_the_protos_are_the_pins(self):
        with open(os.path.join(KIAPI, "PIN.json"), encoding="utf-8") as f:
            pin = json.load(f)
        self.assertEqual((pin["kicad"], pin["commit"], pin["protoc"]), ("10.99.0-6353-g0ef63a79e8", "0ef63a79e8", "29.3"))
        protos = files_under(os.path.join(KIAPI, "proto"), ".proto")
        self.assertEqual(len(protos), 27)
        self.assertEqual(protos, sorted(pin["protos"]))
        for p in protos:
            with open(os.path.join(KIAPI, "proto", p), "rb") as f:
                self.assertEqual(hashlib.sha256(f.read()).hexdigest(), pin["protos"][p], p)

    def test_the_classes_are_protocs_output_from_the_protos(self):
        path, version = protoc()
        if path is None or version != "libprotoc 29.3":
            self.skipTest(f"the pin's classes are protoc 29.3's: {version}")
        out = tempfile.mkdtemp(prefix="pcbc-kiapi-gen-")
        try:
            protos = files_under(os.path.join(KIAPI, "proto"), ".proto")
            subprocess.run([path, "-I", os.path.join(KIAPI, "proto"), f"--python_out={out}"] + protos, check=True)
            made, kept = files_under(out, ".py"), files_under(os.path.join(KIAPI, "gen"), ".py")
            self.assertEqual(made, kept)
            self.assertEqual(len(made), 27)
            for f in made:
                self.assertTrue(filecmp.cmp(os.path.join(out, f), os.path.join(KIAPI, "gen", f), shallow=False), f)
        finally:
            shutil.rmtree(out)


class ThePackage(unittest.TestCase):
    def setUp(self):
        with open(os.path.join(PLUGIN, "plugin.json"), encoding="utf-8") as f:
            self.plugin = json.load(f)

    def test_plugin_json_meets_kicads_schema(self):
        if not os.path.exists(SCHEMA):
            self.skipTest("no KiCad schema at " + SCHEMA)
        with open(SCHEMA, encoding="utf-8") as f:
            defs = json.load(f)["definitions"]["Plugin"]
        p = self.plugin
        for k in defs["required"]:
            self.assertIn(k, p)
        self.assertRegex(p["identifier"], defs["properties"]["identifier"]["pattern"])
        self.assertIn(p["runtime"]["type"], defs["properties"]["runtime"]["properties"]["type"]["enum"])
        action = defs["properties"]["actions"]["items"]
        scopes = action["properties"]["scopes"]["items"]["enum"]
        for a in p["actions"]:
            for k in action["required"]:
                self.assertIn(k, a)
            self.assertRegex(a["identifier"], action["properties"]["identifier"]["pattern"])
            self.assertLessEqual(len(a["name"]), 200)
            self.assertLessEqual(len(a["description"]), 500)
            self.assertTrue(set(a["scopes"]) <= set(scopes))
            self.assertNotIn("args", a, "an action's args reach the interpreter, not the script (§34.1)")
        self.assertLessEqual(len(p["description"]), 500)

    def test_the_actions_and_their_files(self):
        actions = {a["identifier"]: a for a in self.plugin["actions"]}
        self.assertEqual(self.plugin["identifier"], "org.pcbc.physics")
        self.assertEqual({k: (a["name"], a["entrypoint"], a["scopes"], a["show-button"]) for k, a in actions.items()}, {
            "window-pcb": ("Physics window", "window_pcb.py", ["pcb"], True),
            "verify": ("Verify physics", "verify.py", ["pcb"], True),
            "full": ("Full check", "full.py", ["pcb"], True),
            "sync": ("Sync rules", "sync.py", ["pcb"], True),
            "window-sch": ("Physics window", "window_sch.py", ["schematic"], True),
        })
        for a in actions.values():
            self.assertTrue(os.path.isfile(os.path.join(PLUGIN, a["entrypoint"])))
            for icon in a["icons-light"] + a["icons-dark"]:
                with open(os.path.join(PLUGIN, icon), "rb") as f:
                    self.assertEqual(f.read(8), b"\x89PNG\r\n\x1a\n", icon)

    def test_the_requirements_are_the_approved_pins(self):
        with open(os.path.join(PLUGIN, "requirements.txt"), encoding="utf-8") as f:
            lines = f.read().split()
        self.assertEqual(lines, ["wxPython==4.2.5", "protobuf==5.29.6", "pynng==0.9.0", "cffi==2.1.1", "pycparser==3.12", "sniffio==1.3.1"])

    def test_the_licence_is_the_gpl_3_and_every_source_says_so(self):
        with open(os.path.join(PLUGIN, "LICENSE"), "rb") as f:
            self.assertEqual(hashlib.sha256(f.read()).hexdigest(), "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903")
        mine = [f for f in files_under(PLUGIN, ".py") if not f.startswith(os.path.join("kiapi", "gen"))]
        for f in mine:
            with open(os.path.join(PLUGIN, f), encoding="utf-8") as h:
                self.assertTrue(re.match(r"# SPDX-License-Identifier: GPL-3.0-or-later\n", h.read()), f)


if __name__ == "__main__":
    unittest.main()

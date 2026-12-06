# SPDX-License-Identifier: GPL-3.0-or-later
"""P1's acceptance on the pinned KiCad, headless (§34.11.1 row P1, items 2, 3, 5 and 6; §34.6's no-write rule; the
measured key map): `kicad-cli api-server` on scratch copies of buck kicad-r1, c3_usb limits-r1 and the owner's
MaD_Edge (copied; the original is read only), the plugin's own client and actions, and the release pcbc. They start
KiCad, so they run only with PCBC_LIVE=1, under heavy.py; GUI-only items are CHECKLIST.md's."""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import server  # noqa: E402
from server import PB, Server  # noqa: E402

import actions  # noqa: E402
import flows  # noqa: E402
import shim  # noqa: E402

WHY = server.available()
RESULTS = os.environ.get("PCBC_RESULTS")


def note(name, value):
    """A measurement, kept in PCBC_RESULTS when set (the stage's report reads it)."""
    if RESULTS:
        os.makedirs(RESULTS, exist_ok=True)
        with open(os.path.join(RESULTS, f"{name}.json"), "w", encoding="utf-8") as f:
            json.dump(value, f, indent=1, sort_keys=True)


def sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def pcbc(*args, cwd=None):
    p = subprocess.run([server.PCBC, *args], capture_output=True, text=True, env=shim.pcbc_env(os.environ), cwd=cwd)
    return p.returncode, p.stdout, p.stderr


def edge_physics(d):
    """MaD_Edge's physics file for the tests: `pcbc spec init` with the fab profile, then the 5 V rail stated and one
    Path with current on it (test values, not design decisions)."""
    code, out, err = pcbc("spec", "init", d, "--fab", "jlcpcb_2l_1oz", "--json")
    assert code == 0, err + out
    path = os.path.join(d, "MaD_Edge.physics.star")
    with open(path, encoding="utf-8") as f:
        text = f.read()
    gap = 'Rail("+5V", nominal = GAP, tol_pct = GAP)'
    assert gap in text, "spec init states +5V as a rail"
    text = text.replace(gap, 'Rail("+5V", nominal = 5, tol_pct = 5, source = "P1 test: the 5 V supply stated (a test value)")')
    text += '\nPath("+5V", "L1.2", "C8.1", amps = 1, temp_rise_c = 10, source = "P1 test: a Path with current on +5V (a test value)")\n'
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


# The fields KiCad clears from a marker before it keys an exclusion by the rest (`canonicalizeExclusion`,
# drc_exclusion.cpp at the pin). The key keeps the type, position, items, marker type and, for the types whose
# identity needs it (a starved thermal among them), the layer (pcb_marker.cpp:121-146): an exclusion written without
# the layer of such a marker never matches it (§37.16).
UNKEYED = ("violating_rule", "description", "severity", "excluded")


def exclusions_on_disk(d, stem):
    with open(os.path.join(d, f"{stem}.kicad_pro"), encoding="utf-8") as f:
        return json.load(f)["board"]["design_settings"].get("drc_exclusions", [])


def write_exclusions(d, stem, exclusions):
    pro = os.path.join(d, f"{stem}.kicad_pro")
    with open(pro, encoding="utf-8") as f:
        j = json.load(f)
    j["board"]["design_settings"]["drc_exclusions"] = exclusions
    with open(pro, "w", encoding="utf-8") as f:
        json.dump(j, f, indent=2)


def seed_exclusion(d, stem):
    """A DRC exclusion in the project's `.kicad_pro` on the first marker KiCad's own DRC gives this board, written as
    KiCad writes one (the marker less the fields it does not key on, `UNKEYED`, its layer kept; and a comment), so
    KiCad loads it as an excluded marker and a DRC that reports the violation again keeps it (§34.1). On MaD_Edge it
    is a starved thermal on In1.Cu; on buck, whose only markers headless are library checks, it is one that kicad-cli
    reports otherwise (§34.1), so KiCad's GUI DRC may not report it again."""
    with Server(d, stem) as s:
        s.open_board()
        drc = actions.run_drc(s.client, f"{stem}.kicad_pcb")
    m = drc["violations"][0]
    write_exclusions(d, stem, [{"comment": "seeded: an owner exclusion", "marker": {k: v for k, v in m.items() if k not in UNKEYED}}])


def unlined(v):
    """A record with each board place's line taken out: a line counts in the text read, and the string's text is not
    the file's (§34.1: fonts on one line, per-footprint headers), so the same item stands on another line."""
    if isinstance(v, dict):
        on_board = str(v.get("file", "")).endswith(".kicad_pcb")
        return {k: unlined(x) for k, x in v.items() if not (on_board and k in ("line", "col"))}
    if isinstance(v, list):
        return [unlined(x) for x in v]
    return v


def project(stem, work):
    """A scratch copy of one of the three projects, ready to open, its physics file beside it."""
    if stem == "MaD_Edge":
        d = server.copy_edge(work)
        edge_physics(d)
    elif stem == "buck":
        d = server.copy_arm("buck", "kicad-r1", work)
    else:
        d = server.copy_arm("c3_usb", "limits-r1", work)
    return d


PROJECTS = ["buck", "c3_usb", "MaD_Edge"]


def sync(client, d, approve):
    """Sync rules as the window runs it (docs/window-redesign.md §3 Sync review): its plan, the owner's answer to its
    list (`approve`, asked only when there is something to push), and Apply."""
    ipc = flows.inline(client)
    r = flows.sync_plan(ipc, server.PCBC, d)
    if r.lines and approve(r.lines):
        r, pushed = flows.sync_apply(ipc, d, r)
        assert pushed, r.notes
    return r


@unittest.skipIf(WHY, WHY)
class Live(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="pcbc-kicad-live-", dir=os.environ.get("PCBC_SCRATCH"))

    def tearDown(self):
        shutil.rmtree(self.work, ignore_errors=True)

    def test_kicad_reads_the_rules_compile_wrote_and_refuses_a_bad_one(self):
        """Item 2: `GetCustomDesignRules` answers CRS_VALID on compile's file, and CRS_INVALID with KiCad's own message on
        a seeded bad rule; the file holds the block compile wrote."""
        seen = {}
        for stem in PROJECTS:
            d = project(stem, self.work)
            with Server(d, stem) as s:
                s.open_board()
                r = sync(s.client, d, lambda lines: False)
                dru = os.path.join(d, f"{stem}.kicad_dru")
                with open(dru, encoding="utf-8") as f:
                    self.assertIsNone(shim.block_status(f.read(), r.doc), stem)
                self.assertEqual(actions.custom_rules(s.client, f"{stem}.kicad_pcb"), ("CRS_VALID", ""), stem)
                with open(dru, "a", encoding="utf-8") as f:
                    f.write('(rule "seeded bad rule"\n\t(constraint no_such_constraint (min 1mm)))\n')
                status, text = actions.custom_rules(s.client, f"{stem}.kicad_pcb")
                self.assertEqual(status, "CRS_INVALID", stem)
                self.assertIn("no_such_constraint", text, stem)
                seen[stem] = text
                self.assertEqual(shim.rules_status(stem, status, text), f"KiCad cannot read {stem}.kicad_dru: {text}")
            shutil.rmtree(d)
        note("item2_invalid_messages", seen)

    def test_the_live_board_reads_as_its_file_save(self):
        """Item 3: pcbc gives `SaveDocumentToString`'s board the verify result it gives a file save of the same board (the
        whole record but for the board read, the stamp, the timings, the cache, the shas of the board's file in KiCad's
        run and of KiCad's outputs, which hold the board's bytes, and each board place's line), and `board.lines` of the
        two are equal (nothing changed between them)."""
        save = PB["common.commands.project_commands_pb2"].SaveDocument
        types = PB["common.types.base_types_pb2"]
        for stem in PROJECTS:
            d = project(stem, self.work)
            with Server(d, stem) as s:
                s.open_board()
                s.client.call(save(document=types.DocumentSpecifier(type=types.DOCTYPE_PCB, board_filename=f"{stem}.kicad_pcb")))
                flows.own_dir(d)
                flows.write_atomic(os.path.join(d, shim.live_board(stem)), actions.board_text(s.client, f"{stem}.kicad_pcb"))
            _, saved, err = pcbc("verify", d, "--json")
            _, live, err2 = pcbc("verify", d, "--board", shim.live_board(stem), "--record-dir", shim.LIVE_RECORD_DIR, "--json")
            saved, live = json.loads(saved), json.loads(live)
            self.assertNotEqual(saved["board"]["sha"], live["board"]["sha"], f"{stem}: the string is not the file's bytes (§34.1)")
            for doc in (saved, live):
                for k in ("board", "stamp", "timing_ms"):
                    doc.pop(k)
                doc["circuit"].pop("cached")
                for f in doc["arbiter"]["files"]:
                    if f["name"] == f"{stem}.kicad_pcb":
                        for k in ("project_sha", "run_sha"):
                            f.pop(k)
                doc["arbiter"].pop("outputs")
            self.assertNotEqual(saved, live, f"{stem}: the board places' lines differ between the string and the file")
            self.assertEqual(unlined(saved), unlined(live), stem)
            with open(os.path.join(d, ".pcbc/verify/board.lines"), encoding="utf-8") as a, open(os.path.join(d, ".pcbc/verify/live/board.lines"), encoding="utf-8") as b:
                self.assertEqual(a.read(), b.read(), stem)
            shutil.rmtree(d)

    def owner_values(self, client, board, stem):
        rules = actions.board_rules(client, board)
        classes = {c["name"]: c for c in actions.net_classes(client)}
        assigns = actions.net_class_assignments(client, (os.path.join(self.work, stem), stem))
        return rules, classes, {p["pattern"]: p["netclass"] for p in assigns.get("pattern_assignments", [])}

    def test_a_live_sync_changes_only_what_it_lists(self):
        """Items 5 and 6: with the project open on api-server, Sync leaves the owner's classes (`Power` and `Default`
        among them), every pattern of his, his seeded exclusion and every severity and minimum it does not list
        value-equal (severities as a set), puts pcbc's classes and patterns in where compile gives any, and writes no
        project file; a second Sync, with nothing laxer left, sends no `SetBoardDesignRules` (item 6), nor anything else,
        and asks nothing."""
        measured = {}
        for stem in PROJECTS:
            d = project(stem, self.work)
            seed_exclusion(d, stem)
            with open(os.path.join(d, f"{stem}.kicad_pro"), encoding="utf-8") as f:
                pro = json.load(f)
            his_patterns = {p["pattern"]: p["netclass"] for p in pro["net_settings"]["netclass_patterns"]}
            his_classes = sorted(c["name"] for c in pro["net_settings"]["classes"])
            before_files = {f: sha(os.path.join(d, f)) for f in (f"{stem}.kicad_pro", f"{stem}.kicad_pcb", f"{stem}.kicad_sch")}
            board = f"{stem}.kicad_pcb"
            with Server(d, stem) as s:
                s.open_board()
                rules0, classes0, patterns0 = self.owner_values(s.client, board, stem)
                self.assertEqual(patterns0, his_patterns, f"{stem}: KiCad holds the file's patterns")
                self.assertEqual(sorted(classes0), his_classes)
                self.assertEqual(len(rules0.get("exclusions", [])), 1, f"{stem}: the seeded exclusion is loaded")
                listed = []
                r = sync(s.client, d, lambda lines: listed.extend(lines) or True)
                self.assertEqual(listed[-1], shim.apply_warning(stem), f"{stem}: the list ends with what Discard Changes does not take back, its file named (§37.19)")
                compiled = {w["key"]: w["new"] for w in r.doc["project_writes"]}
                rules1, classes1, patterns1 = self.owner_values(s.client, board, stem)
                # His classes and patterns.
                for name in his_classes:
                    self.assertEqual(classes1[name], classes0[name], f"{stem}: class {name}")
                for text, cls in his_patterns.items():
                    self.assertEqual(patterns1.get(text), cls, f"{stem}: pattern {text}")
                # pcbc's, as compile listed them.
                want_classes = {k[len("/net_settings/classes["):-1]: v for k, v in compiled.items() if k.startswith("/net_settings/classes[")}
                want_patterns = {k[len("/net_settings/netclass_patterns["):-1]: v["netclass"] for k, v in compiled.items() if k.startswith("/net_settings/netclass_patterns[")}
                for name, c in want_classes.items():
                    self.assertEqual(classes1[name]["board"]["track_width"]["value_nm"], str(int(round(c["track_width"] * 1e6))), f"{stem}: {name}")
                    self.assertEqual(classes1[name]["priority"], c["priority"])
                self.assertEqual({t: c for t, c in patterns1.items() if c.startswith("pcbc:")}, want_patterns, stem)
                self.assertEqual(sorted(set(classes1) - set(classes0)), sorted(want_classes), stem)
                # His exclusion, and every minimum and severity compile did not list.
                self.assertEqual(rules1.get("exclusions"), rules0.get("exclusions"), stem)
                due_min = {shim.MINIMUM_FIELDS[k.rsplit("/", 1)[1]]: v for k, v in compiled.items() if k.startswith("/board/design_settings/rules/")}
                for field, value in rules0["constraints"].items():
                    if field in due_min:
                        held = rules1["constraints"][field]
                        self.assertEqual(held if isinstance(held, int) else int(held["value_nm"]), due_min[field] if isinstance(value, int) else int(round(due_min[field] * 1e6)), f"{stem}: {field}")
                    else:
                        self.assertEqual(rules1["constraints"].get(field), value, f"{stem}: {field}")
                due_sev = {shim.SEVERITY_TYPES[k.rsplit("/", 1)[1]]: v for k, v in compiled.items() if k.startswith("/board/design_settings/rule_severities/")}
                sev0 = {(x.get("rule_type"), x["severity"]) for x in rules0["severities"]}
                sev1 = {(x.get("rule_type"), x["severity"]) for x in rules1["severities"]}
                expect = {(t, shim.RS[due_sev[t]] if t in due_sev and shim.STRICTNESS[due_sev[t]] > shim.STRICTNESS[shim.RS_WORD[s_]] else s_) for t, s_ in sev0}
                self.assertEqual(sev1, expect, stem)
                # Nothing written into the project's files: KiCad holds the project, so compile left .kicad_pro.
                self.assertTrue(shim.open_in_kicad(r.doc))
                for f, h in before_files.items():
                    self.assertEqual(sha(os.path.join(d, f)), h, f"{stem}: {f}")
                first = list(s.client.calls)
                # Item 6: a second Sync, nothing laxer left.
                s.client.calls.clear()
                asked = []
                again = sync(s.client, d, lambda lines: asked.append(lines) or True)
                self.assertFalse(shim.board_rules_due(again.plan), stem)
                self.assertNotIn("SetBoardDesignRules", s.client.calls, stem)
                self.assertEqual((again.plan["lines"], asked), ([], []), f"{stem}: nothing left to change, nothing asked")
                self.assertEqual([c for c in s.client.calls if c.startswith("Set")], [], stem)
                measured[stem] = {
                    "listed": listed, "calls": first, "second_calls": list(s.client.calls),
                    "classes_added": sorted(want_classes), "patterns_added": want_patterns,
                    "minimums_raised": sorted(due_min), "severities_raised": len(due_sev), "his_patterns": len(his_patterns),
                    "his_classes": his_classes,
                }
            shutil.rmtree(d)
        self.assertEqual(measured["MaD_Edge"]["his_patterns"], 23)
        self.assertTrue({"Power", "Default"} <= set(measured["MaD_Edge"]["his_classes"]))
        self.assertEqual(measured["buck"]["classes_added"], ["pcbc:5V", "pcbc:SW", "pcbc:VIN"])
        note("item5_item6", measured)

    def test_a_class_pushed_live_and_no_longer_compiled_governs_no_net(self):
        """§34.5 step 2: a `pcbc:*` class pushed live and never saved, whose requirement then leaves the physics file,
        loses its pattern at the next Sync (KiCad held it, the file never did), and the list says the class stays
        defined; SW's effective class is the owner's `Switch` alone again."""
        d = project("buck", self.work)
        board = "buck.kicad_pcb"
        with Server(d, "buck") as s:
            s.open_board()
            sync(s.client, d, lambda lines: True)
            self.assertEqual(self.held_patterns(s.client, d).get("^SW$"), "pcbc:SW")
            reqs = os.path.join(d, "buck_reqs.star")
            with open(reqs, encoding="utf-8") as f:
                text = f.read()
            line = next(x for x in text.splitlines() if x.lstrip().startswith('current("SW"'))
            with open(reqs, "w", encoding="utf-8") as f:
                f.write(text.replace(line + "\n", ""))
            listed = []
            r = sync(s.client, d, lambda lines: listed.extend(lines) or True)
            self.assertNotIn("^SW$", self.held_patterns(s.client, d))
            self.assertIn("pattern ^SW$ removed", listed)
            self.assertTrue(any(k.startswith("net class pcbc:SW is no longer compiled") for k in r.plan["kept"]), r.plan["kept"])
            self.assertEqual(self.effective(s.client, board)["SW"]["constituents"], ["Switch"])
            self.assertEqual(self.held_patterns(s.client, d).get("^VIN$"), "pcbc:VIN")

    @staticmethod
    def held_patterns(client, d):
        return {p["pattern"]: p["netclass"] for p in actions.net_class_assignments(client, (d, "buck")).get("pattern_assignments", [])}

    @staticmethod
    def effective(client, board):
        """Each net's effective class as KiCad holds it now (`GetNets`, `GetNetClassForNets`)."""
        bc = PB["board.board_commands_pb2"]
        ty = PB["common.types.base_types_pb2"]
        nets = list(client.call(bc.GetNets(board=ty.DocumentSpecifier(type=ty.DOCTYPE_PCB, board_filename=board))).nets)
        return {n: actions.as_dict(c) for n, c in client.call(bc.GetNetClassForNets(net=nets)).classes.items()}

    def test_check_writes_no_project_file_and_starts_no_drc_task(self):
        """§34.6 and the headless half of item 10, for the one Check (docs/window-redesign.md decision 1): it leaves the
        sha-256 of every project file, and the model's `.pcbc/verify/record.json` and `board.lines`, as they were; its
        record goes to `.pcbc/verify/live/`, of the live board, judged by the arbiter; KiCad's DRC runs on pcbc's copy,
        never as a task in KiCad, so no marker reaches the open board. Its times, headless, twice: each within 10 s, the
        owner's bound for buck (2026-11-30). The arbiter exports its own circuit, so no run reads the circuit's cache."""
        d = project("buck", self.work)
        pcbc("verify", d, "--json")
        files = ["buck.kicad_pcb", "buck.kicad_pro", "buck.kicad_prl", "buck.kicad_sch", ".pcbc/verify/record.json", ".pcbc/verify/board.lines"]
        before = {f: sha(os.path.join(d, f)) for f in files}
        steps = []
        with Server(d, "buck") as s:
            s.open_board()
            ipc = flows.inline(s.client)
            cold = flows.check(ipc, server.PCBC, d, on_step=lambda i, n, name, key=None: steps.append((i, n, key)))
            progress = cold.progress
            warm = flows.check(ipc, server.PCBC, d, progress=progress)
            calls = list(s.client.calls)
            state = actions.modified(s.client, "buck.kicad_pcb")
        for f, h in before.items():
            self.assertEqual(sha(os.path.join(d, f)), h, f)
        self.assertFalse(os.path.exists(os.path.join(d, "buck.kicad_dru")))
        self.assertTrue(os.path.exists(os.path.join(d, ".pcbc/verify/live/record.json")))
        self.assertEqual(cold.doc["board"]["file"], ".pcbc/live/buck.kicad_pcb")
        self.assertTrue(cold.doc["arbiter"]["ran"], "the pinned kicad-cli judged the live board")
        self.assertNotIn("arbiter.no_kicad", [f["code"] for f in cold.doc["facts"]])
        self.assertEqual(cold.live_sha, cold.doc["board"]["sha"], "the sha the window reads of KiCad's board is the one pcbc records")
        self.assertTrue(progress, "the pcbc under test names its phases (verify --progress)")
        phases = ["circuit", "load", "read", "judge", "copy", "kicad.erc", "kicad.drc", "refill"]
        self.assertEqual(steps, [(1, 10, "board")] + [(i + 2, 10, p) for i, p in enumerate(phases)], "a step per phase, in order")
        self.assertEqual(cold.steps, 10)
        self.assertTrue(set(phases) <= set(cold.doc["timing_ms"]), "each phase said is one the record times")
        rows = shim.findings(cold.doc)
        self.assertTrue(any(r["from"] == "KiCad DRC" for r in rows), "KiCad's DRC on pcbc's copy is among the findings")
        for banned in ("StartDrcTask", "BeginCommit", "EndCommit", "InjectDrcError", "SaveDocument", "SaveCopyOfDocument", "CreateItems", "UpdateItems", "DeleteItems"):
            self.assertNotIn(banned, calls)
        self.assertEqual(state, "DMS_UNMODIFIED", "a Check marks nothing on the open board")
        note("check_headless", {"cold": cold.timing_ms, "warm": warm.timing_ms, "pcbc_cold": cold.doc.get("timing_ms"), "pcbc_warm": warm.doc.get("timing_ms"), "calls": calls})
        for r in (cold, warm):
            self.assertLessEqual(r.timing_ms["total"], 10000, "buck's Check within the owner's 10 s")

    def test_the_project_keys_are_kicads_api_fields(self):
        """`kicad_keys.json` measured again: each `.kicad_pro` severity key set to a distinct ternary code of error,
        warning and ignore over five runs, each minimum to a distinct value, and `GetBoardDesignRules` read back."""
        with open(os.path.join(server.REPO, "tests", "fixtures", "kicad-default.kicad_pro"), encoding="utf-8") as f:
            default = json.load(f)["board"]["design_settings"]
        keys = sorted(default["rule_severities"])
        mins = sorted(k for k in default["rules"] if k.startswith("min_"))
        runs = 5
        codes = [c for c in range(3 ** runs) if len({(c // 3 ** r) % 3 for r in range(runs)}) > 1][: len(keys)]
        words = ["error", "warning", "ignore"]
        seen, fields = {}, {}
        for r in range(runs):
            d = server.copy_arm("buck", "kicad-r1", self.work)
            pro = os.path.join(d, "buck.kicad_pro")
            with open(pro, encoding="utf-8") as f:
                j = json.load(f)
            j["board"]["design_settings"]["rule_severities"] = {k: words[(c // 3 ** r) % 3] for k, c in zip(keys, codes)}
            values = {k: (2 + i if k == "min_resolved_spokes" else round(0.0123 + 0.0011 * i, 4)) for i, k in enumerate(mins)}
            j["board"]["design_settings"]["rules"].update(values)
            with open(pro, "w", encoding="utf-8") as f:
                json.dump(j, f, indent=2)
            with Server(d, "buck") as s:
                s.open_board()
                rules = actions.board_rules(s.client, "buck.kicad_pcb")
            for x in rules["severities"]:
                seen.setdefault(x.get("rule_type"), []).append(x["severity"])
            if r == 0:
                for k, v in values.items():
                    fields[k] = [f for f, x in rules["constraints"].items() if (x == v if k == "min_resolved_spokes" else isinstance(x, dict) and int(x.get("value_nm", 0)) == round(v * 1e6))]
            shutil.rmtree(d)
        rank = {"RS_ERROR": 0, "RS_WARNING": 1, "RS_IGNORE": 2}
        by_code = dict(zip(codes, keys))
        found = {}
        for t, sevs in seen.items():
            code = sum(rank[x] * 3 ** r for r, x in enumerate(sevs))
            if code in by_code:
                found[by_code[code]] = t
        self.assertEqual({k: found.get(k) for k in keys}, shim.SEVERITY_TYPES)
        self.assertEqual({k: v[0] for k, v in fields.items()}, shim.MINIMUM_FIELDS)
        self.assertTrue(all(len(v) == 1 for v in fields.values()))


def seed_parity_exclusion(d, stem):
    """A second exclusion in the project's `.kicad_pro`: a schematic-parity violation on the board's first footprint,
    as KiCad writes one (no layer: a parity type is not keyed by it). The owner makes such an exclusion in KiCad's DRC
    dialog, which tests parity by default; the plugin's DRC task does not test parity, so it never reports it again.
    Returns the exclusion."""
    board = f"{stem}.kicad_pcb"
    with Server(d, stem) as s:
        s.open_board()
        fp = actions.items(s.client, actions.document("pcb", board_filename=board), ["KOT_PCB_FOOTPRINT"])[0]["item"]
    parity = {"comment": "seeded: an owner exclusion of a parity warning", "marker": {
        "error_type": "DRCET_SCHEMATIC_PARITY", "position": fp["position"], "items": [fp["id"]], "marker_type": "MT_DRC"}}
    write_exclusions(d, stem, exclusions_on_disk(d, stem) + [parity])
    return parity


def as_set(exclusions):
    return sorted(json.dumps(x, sort_keys=True) for x in exclusions)


@unittest.skipIf(WHY, WHY)
class TheOwnersExclusions(unittest.TestCase):
    """The GUI pass of 2026-11-29 found the owner's exclusions gone from `.kicad_pro` after Verify physics, with no
    save prompt (§37.16). KiCad's DRC task keeps only the exclusions whose violation it reports again, and the GUI
    writes the board's exclusions at every save and close (§34.1). The window's Check starts no DRC task at all (KiCad's
    DRC runs on pcbc's copy, docs/window-redesign.md decision 1). Headless, `SaveDocument` writes the list KiCad holds,
    while the GUI rebuilds it from the excluded markers first; the markers are the task's alone to touch, so no
    `StartDrcTask` call means the GUI's rebuild finds what the load made."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="pcbc-kicad-live-", dir=os.environ.get("PCBC_SCRATCH"))

    def tearDown(self):
        shutil.rmtree(self.work, ignore_errors=True)

    def test_check_and_sync_leave_his_exclusions_in_the_project(self):
        """On buck and MaD_Edge with two exclusions seeded (one of a marker KiCad's DRC gives the board, one of a
        parity warning): KiCad loads both; the Check sends no `StartDrcTask`; after the Check and Sync rules (applied)
        KiCad holds both, unchanged; and the `.kicad_pro` KiCad then saves holds both, value-equal to the seeded ones.
        Last, the reason, measured: a DRC task run on the board keeps the exclusion whose violation it reports again and
        drops the parity one."""
        measured = {}
        for stem in ("buck", "MaD_Edge"):
            d = project(stem, self.work)
            seed_exclusion(d, stem)
            parity = seed_parity_exclusion(d, stem)
            seeded = exclusions_on_disk(d, stem)
            board = f"{stem}.kicad_pcb"
            with Server(d, stem) as s:

                def held():
                    return actions.board_rules(s.client, board).get("exclusions", [])

                s.open_board()
                held0 = held()
                self.assertEqual(as_set(held0), as_set(seeded), f"{stem}: KiCad loads both exclusions")
                checked = flows.check(flows.inline(s.client), server.PCBC, d)
                self.assertNotIn("StartDrcTask", s.client.calls, stem)
                self.assertEqual(held(), held0, f"{stem}: after the Check")
                listed = []
                sync(s.client, d, lambda lines: listed.extend(lines) or True)
                self.assertEqual(held(), held0, f"{stem}: after Sync rules")
                calls = list(s.client.calls)
                s.client.call(PB["common.commands.project_commands_pb2"].SaveDocument(document=actions.document("pcb", board_filename=board)))
                self.assertEqual(as_set(exclusions_on_disk(d, stem)), as_set(seeded), f"{stem}: the .kicad_pro KiCad saved")
                actions.run_drc(s.client, board)
                after = held()
            self.assertEqual(as_set(after), as_set(seeded[:1]), f"{stem}: the task keeps the reported one and drops the parity one")
            self.assertNotIn(json.dumps(parity, sort_keys=True), as_set(after))
            measured[stem] = {"seeded": seeded, "sync_listed": listed, "calls": calls, "after_a_drc_task": after, "check_ms": checked.timing_ms, "pcbc_ms": checked.doc.get("timing_ms")}
            shutil.rmtree(d)
        note("exclusions_kept", measured)


if __name__ == "__main__":
    unittest.main()

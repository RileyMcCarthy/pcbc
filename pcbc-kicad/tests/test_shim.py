# SPDX-License-Identifier: GPL-3.0-or-later
"""`shim.py`'s decisions (§34.11.1 P1 item 4), on what the pinned KiCad and pcbc answered for buck kicad-r1
(`fixtures/`, `record.py`) and on hand-made values. Every expected value was read off the fixture by hand or written
from the design's text (§34.5, §34.6), never taken from shim itself."""
import collections
import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import shim  # noqa: E402


def fixture(name):
    with open(os.path.join(HERE, "fixtures", f"buck_kicad_r1.{name}.json"), encoding="utf-8") as f:
        return json.load(f)


# What buck kicad-r1's sheet says of four parts §32.A.2 names (spec show's `parts`), read off its symbols by hand.
BUCK_PARTS = {
    "U1": {"value": "TPS54202DDCR", "description": "4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6"},
    "L1": {"value": "15uH", "description": "15uH 20% shielded power inductor 7x6.6 mm"},
    "C_IN1": {"value": "22uF", "description": "22uF 25V X5R 0805"},
    "J_OUT": {"value": "B2B-XH-A", "description": None},
}


class TheProject(unittest.TestCase):
    def test_the_open_boards_project_with_its_slash_removed(self):
        self.assertEqual(shim.project_of(fixture("open_documents")), ("<work>/buck", "buck", "buck.kicad_pcb"))
        docs = [{"type": "DOCTYPE_PCB", "board_filename": "x.kicad_pcb", "project": {"name": "x", "path": "/p/x/"}}]
        self.assertEqual(shim.project_of(docs), ("/p/x", "x", "x.kicad_pcb"))

    def test_no_open_board_stops(self):
        with self.assertRaises(shim.Stop):
            shim.project_of([])
        with self.assertRaises(shim.Stop):
            shim.project_of([{"type": "DOCTYPE_PCB", "board_filename": "x.kicad_pcb", "project": {"name": "x", "path": ""}}])


class TheWindowsOwnProject(unittest.TestCase):
    """§34.3.1: an action in the physics window acts on its own project's board or schematic, or stops naming both
    projects. The GUI pass's case: owner/buck's window while KiCad holds owner/flat/buck, whose board has the same
    name."""

    MINE = {"type": "DOCTYPE_PCB", "board_filename": "buck.kicad_pcb", "project": {"name": "buck", "path": "/w/owner/buck"}}
    THEIRS = {"type": "DOCTYPE_PCB", "board_filename": "buck.kicad_pcb", "project": {"name": "buck", "path": "/w/owner/flat/buck"}}
    MY_SHEET = {"type": "DOCTYPE_SCHEMATIC", "project": {"name": "buck", "path": "/w/owner/buck/"}}
    THEIR_SHEET = {"type": "DOCTYPE_SCHEMATIC", "project": {"name": "buck", "path": "/w/owner/flat/buck/"}}

    def test_a_document_is_the_windows_by_its_directory_not_its_name(self):
        self.assertEqual(shim.window_board([self.THEIRS, self.MINE], "/w/owner/buck"), ("/w/owner/buck", "buck", "buck.kicad_pcb"))
        self.assertIsNone(shim.own_doc([self.THEIRS], "/w/owner/buck", "pcb"))
        self.assertEqual(shim.own_doc([self.MY_SHEET], "/w/owner/buck", "sch"), self.MY_SHEET, "the sheet's trailing slash")
        self.assertIsNone(shim.own_doc([self.THEIR_SHEET], "/w/owner/buck", "sch"))

    def test_a_directory_named_through_a_symlink_is_the_same(self):
        work = tempfile.mkdtemp(prefix="pcbc-kicad-same-dir-")
        try:
            real = os.path.join(work, "buck")
            os.makedirs(real)
            os.symlink(real, os.path.join(work, "link"))
            self.assertTrue(shim.same_dir(os.path.join(work, "link"), real))
            self.assertFalse(shim.same_dir(real, os.path.join(work, "flat", "buck")))
            self.assertFalse(shim.same_dir("", real))
        finally:
            shutil.rmtree(work)

    def test_another_projects_board_or_none_stops_naming_both(self):
        with self.assertRaises(shim.Stop) as e:
            shim.window_board([self.THEIRS], "/w/owner/buck")
        self.assertEqual(str(e.exception), "KiCad's open board is another project's (/w/owner/flat/buck/buck.kicad_pcb), not this window's (/w/owner/buck): nothing was done in either project")
        with self.assertRaises(shim.Stop) as e:
            shim.window_doc([self.THEIR_SHEET], "/w/owner/buck", "sch")
        self.assertEqual(str(e.exception), "KiCad's open schematic is another project's (/w/owner/flat/buck), not this window's (/w/owner/buck): nothing was done in either project")
        with self.assertRaises(shim.Stop) as e:
            shim.window_board([self.MY_SHEET], "/w/owner/buck")
        self.assertEqual(str(e.exception), "KiCad has no board open (this window's project is /w/owner/buck): nothing was done")

    def test_the_banner_while_kicad_holds_none_of_the_windows_project(self):
        self.assertIsNone(shim.kicad_banner([self.MINE], "/w/owner/buck"))
        self.assertIsNone(shim.kicad_banner([self.MY_SHEET], "/w/owner/buck"), "the schematic alone is the project open")
        self.assertEqual(
            shim.kicad_banner([self.THEIRS, self.THEIR_SHEET], "/w/owner/buck"),
            ("KiCad has another project open (/w/owner/flat/buck), not this window's: the checks, Jump and Pick in order stop until this one is open in KiCad", None),
        )
        self.assertEqual(shim.kicad_banner([], "/w/owner/buck"), ("No KiCad editor has this window's project open: the checks, Jump and Pick in order stop until one does", None))


class TheCommands(unittest.TestCase):
    def test_each_action_runs_its_pcbc_command(self):
        """Check is pcbc verify's one mode on the live board (docs/window-redesign.md decision 1): no --fast, the
        record under .pcbc/verify/live; --progress only when asked for."""
        self.assertEqual(
            shim.check_command("/b/pcbc", "/p/buck", "buck"),
            ["/b/pcbc", "verify", "/p/buck", "--board", ".pcbc/live/buck.kicad_pcb", "--record-dir", ".pcbc/verify/live", "--json"],
        )
        self.assertEqual(shim.check_command("/b/pcbc", "/p/buck", "buck", progress=True)[-1], "--progress")

    def test_a_requirement_in_words(self):
        """A row's subject and its limit as the owner reads them (2026-11-29: "more like physical requirement and
        measured"): the key in words, with no place, each part it names followed by its KiCad value at its first
        mention and never again (2026-12-02: "U1->l1 isnt clear"); a statement naming only nets with none; a second
        statement on the same subject with pcbc's number at the end; the limit with the side it keeps."""
        for key, words in (("Path(SW:U1.SW>L1.1)", "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)"), ("Rail(VIN)", "Rail VIN"), ("Net(SW)", "Net SW"),
                           ("Path(SW:U1.SW>L1.1)#2", "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) #2"), ("Rail(VIN)#2", "Rail VIN #2"),
                           ("Under(U1)", "Under U1 (TPS54202DDCR)"), ("Thermal(U1.GND)", "Thermal U1.GND (TPS54202DDCR)"),
                           ("Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)", "Loop C_IN1.1 (22uF) → U1.VIN (TPS54202DDCR) → U1.GND → C_IN1.2"), ("Board", "Board"),
                           ("Net buck.physics.star:30", "Net buck.physics.star:30")):
            self.assertEqual(shim.subject_words(key, BUCK_PARTS), words)
        mm = {"value": 0.781437, "unit": "mm"}
        self.assertEqual(shim.required_text({"limit": mm, "keep": "at_least"}), "≥ 0.781437 mm")
        self.assertEqual(shim.required_text({"limit": {"value": 6.0, "unit": "mm"}, "keep": "at_most"}), "≤ 6 mm")
        self.assertEqual(shim.required_text({"limit": {"value": 90.0, "unit": "ohm"}, "keep": {"within": {"lo": 76.5, "hi": 103.5}}}), "76.5–103.5 ohm")
        self.assertEqual(shim.required_text({"limit": mm}), "0.781437 mm")
        self.assertEqual((shim.required_text({}), shim.measured_text({"measured": None})), ("", ""))
        self.assertEqual(shim.measured_text({"measured": {"value": 0.5, "unit": "mm"}}), "0.5 mm")
        self.assertEqual(shim.stated_at({"key": "Net(SW)", "at": "buck.physics.star:16"}), "Net(SW), stated at buck.physics.star:16")
        self.assertEqual([shim.stated_at({"key": "Board", "at": at}) for at in ("", None)], ["Board", "Board"])

    def test_a_part_with_no_value_to_give_is_said_bare(self):
        """A part not in spec show's `parts` (the saved sheet does not hold it), or whose Value is empty, KiCad's `~` or
        its own reference, is said with no parenthesis; a net is never said as a part, though a part bears its name (a
        mains line L1 beside an inductor L1). The Statement page lists each part the circuit holds, one line each, its
        Description only when it has one."""
        self.assertEqual(shim.subject_words("Path(5V:L1.2>X9.1)", BUCK_PARTS), "Path on 5V: L1.2 (15uH) → X9.1")
        bare = {"U1": {"value": "", "description": None}, "L1": {"value": "~", "description": None}, "J1": {"value": "J1", "description": "USB-C receptacle"}}
        self.assertEqual(shim.subject_words("Path(SW:U1.SW>L1.1>J1.1)", bare), "Path on SW: U1.SW → L1.1 → J1.1")
        self.assertEqual(shim.subject_words("Path(SW:U1.SW>L1.1)", {}), "Path on SW: U1.SW → L1.1")
        self.assertEqual([shim.subject_words(k, BUCK_PARTS) for k in ("Rail(L1)", "Path(L1:U1.SW>L1.1)")], ["Rail L1", "Path on L1: U1.SW (TPS54202DDCR) → L1.1 (15uH)"])
        self.assertEqual(shim.part_lines(["U1", "L1", "J_OUT", "X9"], BUCK_PARTS), [
            "U1  TPS54202DDCR — 4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6",
            "L1  15uH — 15uH 20% shielded power inductor 7x6.6 mm",
            "J_OUT  B2B-XH-A",
        ])
        self.assertEqual(shim.part_lines(["J1", "L1"], bare), ["J1 — USB-C receptacle", "L1"])

    def test_a_fail_never_reads_as_a_pass(self):
        """The GUI pass of f2e1661 (2026-11-30): a Path's topology failed on a zone carrying two links, and its row read
        Required "≥ 2 count", Measured "2 count", FAIL. A FAIL's row shows a measure that breaks its limit; with none, no
        numbers but "see reason" (pcbc's reason opens with copper uuids: no cell shows it), the detail keeping both."""
        two = {"name": "links joined by their own copper", "measured": {"value": 2.0, "unit": "count"}, "limit": {"value": 2.0, "unit": "count"}, "keep": "at_least"}
        zone = "GND: a zone carries two links (J_IN.2->C_IN2.2 and C_IN2.2->C_OUT1.2): one piece, two currents"
        v = {"req": "Path(GND:J_IN.2>C_IN2.2>C_OUT1.2)", "property": "topology", "status": "fail", "reason": zone, "by": ["pcbc"], "evidence": [two]}
        c = shim._check(v, {}, "current")
        self.assertEqual((c["cells"], c["word"], c["reason"]), (["", "see reason"], "FAIL", zone))
        self.assertEqual((c["required"], c["measured_text"]), ("≥ 2 count", "2 count"), "the detail's line")
        thin = {"name": "narrowest", "measured": {"value": 0.5, "unit": "mm"}, "limit": {"value": 0.78, "unit": "mm"}, "keep": "at_least"}
        c = shim._check({**v, "property": "current", "evidence": [two, thin]}, {}, "current")
        self.assertEqual(c["cells"], ["≥ 0.78 mm", "0.5 mm"], "the measure that breaks")
        c = shim._check({**v, "status": "pass"}, {}, "current")
        self.assertEqual(c["cells"], ["≥ 2 count", "2 count"], "a pass shows its numbers")
        self.assertEqual([shim.holds({**two, "keep": k}) for k in ("at_least", "at_most", "near", None)], [True, True, None, None])
        self.assertFalse(shim.holds({**thin, "keep": {"within": {"lo": 0.6, "hi": 0.9}}}))

    def test_a_finished_checks_times_in_the_order_its_steps_ran(self):
        t = {"total": 5600, "kicad.erc": 1100, "load": 60, "board": 30, "kicad.drc": 1500, "circuit": 1000, "refill": 90, "judge": 120, "copy": 8}
        self.assertEqual(shim.timing_text(t), "circuit 1.0 s · load 0.1 s · judge 0.1 s · KiCad ERC 1.1 s · KiCad DRC 1.5 s · judge on the refill 0.1 s")
        self.assertEqual(shim.timing_text({}), "")

    def test_a_phase_pcbc_names_as_it_runs(self):
        """`pcbc verify --progress`'s stderr lines (pcbc_verify `phase`): each read as (i, n, name), and every phase
        pcbc_verify::PHASES names has its words; any other line is no phase."""
        self.assertEqual(shim.progress_phase("pcbc verify: phase 6 of 8: kicad.erc"), (6, 8, "kicad.erc"))
        for line in ("pcbc verify: phase x of 8: circuit", "pcbc verify: phase 1 of 8:", "warning: something", ""):
            self.assertIsNone(shim.progress_phase(line), line)
        self.assertEqual(list(shim.PHASE_WORDS), ["circuit", "load", "read", "judge", "copy", "kicad.erc", "kicad.drc", "refill"])
        self.assertEqual(shim.compile_rules("/b/pcbc", "/p/buck"), ["/b/pcbc", "compile", "/p/buck", "--write-rules", "--json"])

    def test_pcbc_runs_with_the_pinned_kicad_cli(self):
        env = shim.pcbc_env({"HOME": "/h", "PCBC_KICAD_CLI": "/elsewhere"})
        self.assertEqual(env, {"HOME": "/h", "PCBC_KICAD_CLI": "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"})

    def test_pcbc_is_looked_for_in_order_and_every_path_tried_is_named(self):
        c = shim.pcbc_candidates("/saved/pcbc", {"PCBC_BIN": "/env/pcbc"}, "/home/o")
        self.assertEqual(c, ["/saved/pcbc", "/env/pcbc", "/home/o/.cargo/bin/pcbc", "/usr/local/bin/pcbc"])
        self.assertEqual(shim.pcbc_candidates(None, {}, "/home/o"), ["/home/o/.cargo/bin/pcbc", "/usr/local/bin/pcbc"])
        self.assertEqual(shim.find_pcbc(c, lambda p: p in ("/env/pcbc", "/usr/local/bin/pcbc")), "/env/pcbc")
        with self.assertRaises(shim.Stop) as e:
            shim.find_pcbc(c, lambda p: False)
        self.assertEqual(str(e.exception), "no pcbc binary at /saved/pcbc, /env/pcbc, /home/o/.cargo/bin/pcbc, /usr/local/bin/pcbc")

    def test_the_located_pcbc_is_saved_and_read_back(self):
        self.assertEqual(shim.saved_pcbc(shim.settings_text("/x/pcbc")), "/x/pcbc")
        self.assertEqual(shim.settings_file("/s"), "/s/pcbc.json")
        for text in (None, "", "not json", "[1]", '{"other": 1}'):
            self.assertIsNone(shim.saved_pcbc(text), text)

    def test_pcbcs_answer_is_its_document_or_a_stop(self):
        self.assertEqual(shim.pcbc_result(1, '{"ok": false}', "", "verify"), {"ok": False})
        with self.assertRaises(shim.Stop) as e:
            shim.pcbc_result(2, "", "--record-dir ../x: the record directory is a relative path inside the project's directory\n", "verify")
        self.assertIn("refused its arguments", str(e.exception))
        with self.assertRaises(shim.Stop):
            shim.pcbc_result(101, "", "thread 'main' panicked", "verify")

    def test_a_refusal_is_never_success(self):
        self.assertEqual(shim.refusal("FocusOnItems", "AS_BUSY", ""), "KiCad is busy (finish the route or the dialog): FocusOnItems was not done")
        self.assertEqual(
            shim.refusal("SetNetClassAssignments", "AS_BAD_REQUEST", "the requested project buck is not open"),
            "KiCad refused SetNetClassAssignments: AS_BAD_REQUEST the requested project buck is not open",
        )


class TheFindings(unittest.TestCase):
    """The Findings tab of the one Check record (docs/window-redesign.md §1 C), on buck kicad-r1's recorded record: 60
    open items (4 failing verdicts, 56 errors), then the 73 warnings no open item carries; 57 errors and 73 warnings
    counted as pcbc's summary counts them (judge.width's error is the SW Path's failing verdict's). 82 are pcbc's, 38
    KiCad's DRC's and 13 its ERC's on pcbc's copy."""

    def setUp(self):
        self.record = fixture("verify_live")
        self.rows = shim.findings(self.record)

    def test_fails_then_errors_then_warnings_each_with_its_measure_and_jump(self):
        self.assertEqual(len(self.rows), 133)
        self.assertEqual([r["severity"] for r in self.rows], ["fail"] * 4 + ["error"] * 56 + ["warning"] * 73)
        self.assertEqual(collections.Counter(r["from"] for r in self.rows), {"pcbc": 82, "KiCad DRC": 38, "KiCad ERC": 13})
        sw = self.rows[0]
        self.assertEqual((sw["from"], sw["code"], sw["req"], sw["property"]), ("pcbc", "judge.width", "Path(SW:U1.SW>L1.1)", "current"))
        self.assertEqual((sw["measure"], sw["physics"], sw["jump"]), ("0.5 mm against 0.781437 mm", "buck_reqs.star:47", ["4b45e822-76ff-4cf4-8b32-7f3ae30630c4"]))
        topology = self.rows[1]
        self.assertEqual((topology["code"], topology["measure"]), ("Path(5V:L1.2>C_OUT1.1>J_OUT.1)#topology", None))
        self.assertEqual(topology["place"], "Footprint L1 pad 2, Footprint C_OUT1 pad 1, Footprint J_OUT pad 1")
        rating = next(r for r in self.rows if r["code"] == "part.rating_volts")
        self.assertEqual((rating["severity"], rating["measure"], rating["physics"], rating["jump"]), ("error", "12 V against 7 V", "buck.kicad_sch", []))

    def test_each_finding_has_a_stable_key_of_its_own(self):
        keys = [r["key"] for r in self.rows]
        self.assertEqual(len(set(keys)), len(keys))
        self.assertEqual(keys, [r["key"] for r in shim.findings(json.loads(json.dumps(self.record)))], "the same record gives the same keys")
        self.assertEqual([r["key"][:2] for r in self.rows], ["p:" if r["from"] == "pcbc" else "k:" for r in self.rows], "pcbc's keys and KiCad's")
        sw = self.rows[0]
        self.assertEqual(sw["key"], shim.finding_key(sw))
        twin = dict(sw)
        self.assertEqual(shim.finding_key(twin), sw["key"], "a pcbc key hashes code, requirement, property and its first place")
        twin["text"] = "another sentence"
        self.assertEqual(shim.finding_key(twin), sw["key"])
        drc = {"from": "KiCad DRC", "code": "verify.drc", "text": "KiCad DRC error silk_over_copper: …", "uuids": ["b", "a"], "jump": ["b", "a"], "req": None, "property": None}
        self.assertTrue(shim.finding_key(drc).startswith("k:"))
        self.assertEqual(shim.finding_key({**drc, "uuids": ["a", "b"]}), shim.finding_key(drc), "KiCad's key sorts its item uuids")

    def test_kicads_drc_and_erc_on_pcbcs_copy_are_named_as_such(self):
        record = {"open": [{"kind": "fact", "code": "verify.drc", "fact": "KiCad DRC error silk_over_copper: Silkscreen clipped", "facts": [0], "numbers": {},
                            "places": [{"file": "buck.kicad_pcb", "item": "Footprint C_OUT1 pad 1", "uuid": "dc7e"}], "physics": None, "req": None},
                           {"kind": "fact", "code": "verify.erc", "fact": "KiCad ERC error unannotated: C_BOOT?", "facts": [1], "numbers": {}, "places": [], "physics": None, "req": None}],
                  "facts": [{"code": "verify.drc", "severity": "error", "message": "m"}, {"code": "verify.erc", "severity": "error", "message": "m"},
                            {"code": "verify.sch_pcb", "severity": "warning", "message": "parity", "places": [], "at": None}]}
        rows = shim.findings(record)
        self.assertEqual([(r["from"], r["severity"]) for r in rows], [("KiCad DRC", "error"), ("KiCad ERC", "error"), ("KiCad DRC", "warning")])
        self.assertEqual(rows[0]["jump"], ["dc7e"])
        self.assertEqual(shim.findings(None), [])


def live_rules(severities=None, constraints=None, exclusions=None):
    out = {"constraints": constraints or {}, "severities": severities or []}
    if exclusions is not None:
        out["exclusions"] = exclusions
    return out


def compiled(classes=(), patterns=(), minimums=None, severities=None, writes=()):
    """A compile document stating pcbc's namespace, and the project writes it lists."""
    return {"namespace": {"classes": list(classes), "patterns": list(patterns), "minimums": minimums or {}, "severities": severities or {}}, "project_writes": list(writes)}


def held(name, priority, width_nm):
    """A class as `GetNetClasses` gives it."""
    return {"name": name, "priority": priority, "board": {"track_width": {"value_nm": str(width_nm)}}}


def buck_live():
    """What KiCad held of buck kicad-r1's classes, patterns and nets' classes with the project open (fixtures)."""
    return (
        fixture("board_rules"),
        {c["name"]: c for c in fixture("net_classes")},
        {p["pattern"]: p["netclass"] for p in fixture("patterns")},
        fixture("effective"),
    )


class TheSync(unittest.TestCase):
    def test_buck_kicad_r1s_compile_pushes_three_classes_three_patterns_and_24_severities(self):
        plan = shim.sync_plan(fixture("compile"), *buck_live())
        self.assertEqual(plan["classes"], [
            {"name": "pcbc:5V", "priority": -1, "track_width_nm": 1090000},
            {"name": "pcbc:SW", "priority": -1, "track_width_nm": 1090000},
            {"name": "pcbc:VIN", "priority": -1, "track_width_nm": 541000},
        ])
        self.assertEqual(plan["patterns"], [{"pattern": "^5V$", "netclass": "pcbc:5V"}, {"pattern": "^SW$", "netclass": "pcbc:SW"}, {"pattern": "^VIN$", "netclass": "pcbc:VIN"}])
        self.assertEqual(plan["minimums"], {})
        self.assertEqual(len(plan["severities"]), 24)
        self.assertEqual(plan["severities"]["DRCET_SCHEMATIC_PARITY"], "RS_ERROR")
        self.assertEqual(plan["severities"]["DRCET_MISSING_COURTYARD"], "RS_ERROR")
        self.assertEqual(plan["kept"], [])
        self.assertTrue(shim.board_rules_due(plan))
        self.assertIn("Board Setup severity of missing_courtyard: ignore -> error", plan["lines"])
        self.assertTrue(shim.open_in_kicad(fixture("compile")))
        self.assertEqual(shim.class_nets(fixture("compile")), ["5V", "SW", "VIN"])

    def test_the_list_names_each_net_whose_router_width_moves(self):
        """The owner's Power gives VIN 1 mm and Switch gives SW 0.8 mm (fixtures: `GetNetClassForNets`); the pcbc
        classes, ahead of his, give the router the physics' widths, lower on VIN and higher on SW and 5V."""
        lines = shim.sync_plan(fixture("compile"), *buck_live())["lines"]
        self.assertEqual(lines[:3], [
            "net class pcbc:5V: track width 1.09 mm, priority -1; the router's width on 5V goes from 1 mm (Power) to 1.09 mm",
            "net class pcbc:SW: track width 1.09 mm, priority -1; the router's width on SW goes from 0.8 mm (Switch) to 1.09 mm",
            "net class pcbc:VIN: track width 0.541 mm, priority -1; the router's width on VIN goes from 1 mm (Power) to 0.541 mm",
        ])
        same = {"VIN": {"name": "Effective for net: VIN", "constituents": ["pcbc:VIN", "Power"], "board": {"track_width": {"value_nm": "541000"}}}}
        doc = compiled(classes=[{"name": "pcbc:VIN", "priority": -1, "track_width": 0.541}])
        self.assertEqual(shim.sync_plan(doc, {}, {}, {}, same)["lines"], ["net class pcbc:VIN: track width 0.541 mm, priority -1"])
        self.assertEqual(shim.sync_plan(doc, {}, {}, {}, {})["lines"], ["net class pcbc:VIN: track width 0.541 mm, priority -1"])

    def test_a_minimum_or_severity_is_due_only_where_kicad_holds_it_laxer(self):
        doc = compiled(
            minimums={"min_clearance": 0.127, "min_hole_to_hole": 0.5, "min_resolved_spokes": 2},
            severities={"clearance": "error", "track_dangling": "warning", "copper_sliver": "error", "lib_footprint_issues": "ignore"},
        )
        live = live_rules(
            severities=[{"rule_type": "DRCET_CLEARANCE", "severity": "RS_ERROR"}, {"rule_type": "DRCET_DANGLING_TRACK", "severity": "RS_IGNORE"},
                        {"rule_type": "DRCET_LIB_FOOTPRINT_ISSUES", "severity": "RS_WARNING"}],
            constraints={"min_clearance": {"value_nm": "127000"}, "hole_to_hole_min": {"value_nm": "250000"}, "min_resolved_spokes": 1},
        )
        plan = shim.sync_plan(doc, live, {}, {}, {})
        # min_clearance: KiCad holds 0.127 mm already (an earlier push); hole to hole 0.25 < 0.5; spokes 1 < 2.
        self.assertEqual(plan["minimums"], {"hole_to_hole_min": 500000, "min_resolved_spokes": 2})
        # clearance is an error in KiCad already; track_dangling ignore < warning; copper_sliver absent from the
        # response, so raised; lib_footprint_issues a warning KiCad holds stricter than the policy's ignore, left.
        self.assertEqual(plan["severities"], {"DRCET_DANGLING_TRACK": "RS_WARNING", "DRCET_COPPER_SLIVER": "RS_ERROR"})
        self.assertEqual(plan["lines"], [
            "Board Setup minimum min_hole_to_hole: 0.25 mm -> 0.5 mm",
            "Board Setup minimum min_resolved_spokes: 1 -> 2",
            "Board Setup severity of track_dangling: ignore -> warning",
            "Board Setup severity of copper_sliver: absent -> error",
        ])

    def test_with_nothing_laxer_no_board_rules_go_out(self):
        doc = compiled(classes=[{"name": "pcbc:SW", "priority": -1, "track_width": 1.09}], severities={"clearance": "error"}, minimums={"min_clearance": 0.127})
        live = live_rules(severities=[{"rule_type": "DRCET_CLEARANCE", "severity": "RS_ERROR"}], constraints={"min_clearance": {"value_nm": "200000"}})
        plan = shim.sync_plan(doc, live, {}, {}, {})
        self.assertFalse(shim.board_rules_due(plan))
        self.assertEqual(len(plan["classes"]), 1)

    def test_a_class_or_pattern_kicad_already_holds_as_compiled_is_not_pushed_again(self):
        rules, _, _, effective = buck_live()
        classes = {"pcbc:5V": held("pcbc:5V", -1, 1090000), "pcbc:SW": held("pcbc:SW", -1, 1000000), "pcbc:VIN": held("pcbc:VIN", 0, 541000)}
        patterns = {"^5V$": "pcbc:5V", "^SW$": "pcbc:SW", "^VIN$": "Power"}
        plan = shim.sync_plan(fixture("compile"), rules, classes, patterns, effective)
        # pcbc:5V is held as compiled; pcbc:SW's width and pcbc:VIN's priority differ; ^VIN$ points elsewhere.
        self.assertEqual([c["name"] for c in plan["classes"]], ["pcbc:SW", "pcbc:VIN"])
        self.assertEqual(plan["patterns"], [{"pattern": "^VIN$", "netclass": "pcbc:VIN"}])

    def test_a_class_kicad_holds_that_compile_no_longer_states_loses_its_pattern(self):
        """The class pushed live and never saved: compile's writes, held against the file, do not name it, and the
        namespace no longer does; KiCad's own classes and patterns say it is there."""
        doc = compiled(classes=[{"name": "pcbc:5V", "priority": -1, "track_width": 1.09}], patterns=[{"netclass": "pcbc:5V", "pattern": "^5V$"}])
        classes = {"Switch": held("Switch", 1, 800000), "pcbc:5V": held("pcbc:5V", -1, 1090000), "pcbc:SW": held("pcbc:SW", -1, 1090000)}
        patterns = {"SW": "Switch", "^5V$": "pcbc:5V", "^SW$": "pcbc:SW"}
        plan = shim.sync_plan(doc, live_rules(), classes, patterns, {})
        self.assertEqual(plan["classes"], [])
        self.assertEqual(plan["patterns"], [{"pattern": "^SW$", "netclass": ""}])
        self.assertEqual(plan["lines"], ["pattern ^SW$ removed"])
        self.assertEqual(plan["kept"], ["net class pcbc:SW is no longer compiled: its pattern is removed, and the class stays defined until compile writes the project file with KiCad closed"])
        # Once the pattern is gone only the class's note is left, and nothing is asked.
        again = shim.sync_plan(doc, live_rules(), classes, {"SW": "Switch", "^5V$": "pcbc:5V"}, {})
        self.assertEqual((again["lines"], len(again["kept"])), ([], 1))

    def test_what_the_api_cannot_push_is_listed_not_dropped(self):
        doc = compiled(severities={"via_stitch_overlap": "error"}, writes=[{"key": "/board/design_settings/rule_severities/via_stitch_overlap", "old": "warning", "new": "error"}])
        plan = shim.sync_plan(doc, live_rules(), {"pcbc:OLD": held("pcbc:OLD", -1, 1000000)}, {"^OLD$": "pcbc:OLD"}, {})
        self.assertEqual(plan["classes"], [])
        self.assertEqual(plan["patterns"], [{"pattern": "^OLD$", "netclass": ""}])
        self.assertEqual(plan["lines"], ["pattern ^OLD$ removed"])
        self.assertEqual(len(plan["kept"]), 2)
        self.assertEqual(plan["kept"][1], "severity of via_stitch_overlap: KiCad's API names no check for it")
        listed = shim.sync_list(plan, "buck")
        self.assertEqual(listed[0], "pattern ^OLD$ removed")
        self.assertTrue(listed[1].startswith("not pushed: net class pcbc:OLD is no longer compiled"))
        self.assertEqual(listed[-1], shim.apply_warning("buck"))
        self.assertEqual(shim.sync_list({"lines": [], "kept": []}, "buck"), [])
        # With nothing to change nothing is asked, so the notes alone are listed, and no warning.
        self.assertEqual(shim.sync_list({"lines": [], "kept": ["x"]}, "buck"), ["not pushed: x"])

    def test_a_push_leaves_the_router_on_its_old_rules_unless_only_severities_changed(self):
        """The GUI pass of ff1259c (2026-12-29): after Apply, SW and VIN routed at the board's minimums until Board
        Setup's OK or a reopened PCB editor. What was pushed counts, not what was planned: a refused call changed
        nothing."""
        none, minimum = {"minimums": {}}, {"minimums": {"min_clearance": 127000}}
        for plan, pushed, stale in (
            (none, ["SetNetClasses"], True),
            (none, ["SetNetClassAssignments"], True),
            (minimum, ["SetBoardDesignRules"], True),
            (none, ["SetBoardDesignRules"], False),
            (minimum, [], False),
        ):
            self.assertEqual(shim.router_stale(plan, pushed), stale, (plan, pushed))

    def test_the_apply_warning_promises_neither_that_discard_changes_keeps_a_sync_nor_that_it_drops_it(self):
        """§37.19: KiCad saves the project's settings as the PCB editor closes, Discard Changes included (bug 3 of the
        GUI pass, on buck), except while the project's local settings are in another KiCad version's format (the eighth
        pass's found 2, on MaD_Edge). The owner reads both before Apply, with the file named, and what keeps the
        changes for sure. The Sync review shows it in a line of its own below the list (the question's `warning`), and
        the list ends with it."""
        self.assertEqual(shim.apply_warning("MaD_Edge"),
            "Ctrl+Z does not undo these changes, and Discard Changes may not either: KiCad usually writes them to "
            "MaD_Edge.kicad_pro as the PCB editor closes. A project last saved by another KiCad version can lose them "
            "then: save to keep them.")
        listed = shim.sync_list({"lines": ["pattern ^SW$ -> pcbc:SW"], "kept": []}, "MaD_Edge")
        self.assertEqual(listed, ["pattern ^SW$ -> pcbc:SW", shim.apply_warning("MaD_Edge")])
        # The project file holding it as the policy does, there is nothing to say: KiCad loaded it from there.
        self.assertEqual(shim.sync_plan(compiled(severities={"via_stitch_overlap": "error"}), live_rules(), {}, {}, {})["kept"], [])

    def test_the_board_rules_sent_are_kicads_with_the_due_fields_alone_changed(self):
        live = live_rules(
            severities=[{"rule_type": "DRCET_CLEARANCE", "severity": "RS_WARNING"}, {"severity": "RS_ERROR"}, {"rule_type": "DRCET_TRACK_WIDTH", "severity": "RS_IGNORE"}],
            constraints={"min_clearance": {"value_nm": "100000"}, "min_track_width": {"value_nm": "127000"}, "min_resolved_spokes": 1},
            exclusions=[{"marker": {"error_type": "DRCET_CLEARANCE", "items": [{"value": "a"}]}, "comment": "his"}],
        )
        plan = {"minimums": {"min_clearance": 127000, "min_resolved_spokes": 2}, "severities": {"DRCET_CLEARANCE": "RS_ERROR", "DRCET_COPPER_SLIVER": "RS_ERROR"}}
        sent = shim.board_rules(live, plan)
        self.assertEqual(sent["constraints"], {"min_clearance": {"value_nm": "127000"}, "min_track_width": {"value_nm": "127000"}, "min_resolved_spokes": 2})
        self.assertEqual(sent["severities"], [
            {"rule_type": "DRCET_CLEARANCE", "severity": "RS_ERROR"},
            {"severity": "RS_ERROR"},
            {"rule_type": "DRCET_TRACK_WIDTH", "severity": "RS_IGNORE"},
            {"rule_type": "DRCET_COPPER_SLIVER", "severity": "RS_ERROR"},
        ])
        self.assertEqual(sent["exclusions"], live["exclusions"])
        self.assertEqual(live["constraints"]["min_clearance"], {"value_nm": "100000"}, "KiCad's response is not changed in place")

    def test_kicads_reading_of_the_rules_file(self):
        self.assertIsNone(shim.rules_status("buck", "CRS_VALID", ""))
        self.assertEqual(shim.rules_status("buck", "CRS_INVALID", "ERROR: Missing '('. in 'File', line 2, offset 1."), "KiCad cannot read buck.kicad_dru: ERROR: Missing '('. in 'File', line 2, offset 1.")
        self.assertEqual(shim.rules_status("buck", "CRS_NONE", ""), "KiCad finds no buck.kicad_dru")

    def test_the_rules_file_holds_the_block_compile_wrote(self):
        doc = fixture("compile")
        self.assertIsNone(shim.block_status("(version 1)\n# pcbc begin 7115f6725db0\n(rule …)\n# pcbc end\n", doc))
        self.assertEqual(shim.block_status("(version 1)\n# pcbc begin 000000000000\n# pcbc end\n", doc), "the rules file does not hold the block compile wrote (7115f6725db0)")
        self.assertEqual(shim.block_status(None, doc), "the project has no rules file")
        self.assertEqual(shim.block_status("x", {"block": None}), "compile wrote no pcbc block")

    def test_sync_shows_compiles_facts_on_the_rules_and_the_project_alone(self):
        facts = shim.sync_facts(fixture("compile"))
        self.assertEqual([f.split(":")[0] for f in facts], ["project.open_in_kicad"])
        doc = {"facts": [{"code": "rules.block_open", "severity": "error", "message": "m"}, {"code": "part.rating_volts", "severity": "error", "message": "r"}, {"code": "rules.block_changed", "severity": "note", "message": "n"}]}
        self.assertEqual(shim.sync_facts(doc), ["rules.block_open: m"])


class TheKeys(unittest.TestCase):
    def test_every_severity_and_minimum_of_the_pins_default_project_has_its_api_field(self):
        with open(os.path.join(os.path.dirname(os.path.dirname(HERE)), "tests", "fixtures", "kicad-default.kicad_pro"), encoding="utf-8") as f:
            default = json.load(f)["board"]["design_settings"]
        self.assertEqual(sorted(shim.SEVERITY_TYPES), sorted(default["rule_severities"]))
        self.assertEqual(sorted(shim.MINIMUM_FIELDS), sorted(k for k in default["rules"] if k.startswith("min_")))
        self.assertEqual([k for k, v in shim.SEVERITY_TYPES.items() if v is None], ["via_stitch_overlap"])
        self.assertEqual(shim.SEVERITY_TYPES["footprint_symbol_mismatch"], "DRCET_SCHEMATIC_PARITY")
        self.assertEqual(shim.MINIMUM_FIELDS["min_through_hole_diameter"], "min_through_drill")
        self.assertEqual(len(set(v for v in shim.SEVERITY_TYPES.values() if v)), 73)



# The physics window (P2, §34.3): its decisions on what the pinned KiCad and pcbc answered for buck kicad-r1 with
# appendix A.2 as its physics file (`record.py`'s `record_window`), and on hand-made values. Hand answers: A.1's netlist
# record (SW: C_BOOT.2, L1.1, U1.2; 5V: C_OUT1.1, …, L1.2; GND: C_OUT1.2, …), §32.A.2's text, §34.3.2's table.


def items_of(name, keep=lambda x: True):
    return [x for x in fixture(name) if keep(x)]


def on_net(net):
    return lambda x: (x["item"].get("net") or {}).get("name") == net


REFS = {f["item"]["id"]["value"]: shim.reference(f["item"]["reference_field"]) for f in fixture("footprints")}


def pads_of(ref):
    return [p for p in fixture("pads") if REFS.get(p["item"]["parent"]["value"]) == ref]


class TheBoardScope(unittest.TestCase):
    def test_copper_gives_its_net(self):
        picked = items_of("tracks", on_net("SW")) + items_of("vias", on_net("SW"))
        self.assertTrue(picked, "buck kicad-r1 routes SW")
        scope = shim.board_scope(picked, {})
        self.assertEqual((scope["nets"], scope["pads"], scope["parts"], scope["notes"]), (["SW"], [], [], []))

    def test_a_box_over_copper_and_pads_gives_their_nets_and_pads(self):
        picked = items_of("tracks", on_net("5V")) + pads_of("C_OUT1")
        scope = shim.board_scope(picked, REFS)
        self.assertEqual(scope["nets"], ["5V", "GND"])
        self.assertEqual(scope["pads"], [["C_OUT1", "1"], ["C_OUT1", "2"]])
        self.assertEqual(scope["pad_nets"], {"C_OUT1:1": "5V", "C_OUT1:2": "GND"})
        self.assertEqual(scope["parts"], [])

    def test_a_footprint_gives_its_reference_and_its_pads_nets(self):
        l1 = [f for f in fixture("footprints") if shim.reference(f["item"]["reference_field"]) == "L1"]
        scope = shim.board_scope(l1, {})
        self.assertEqual((scope["parts"], scope["nets"], scope["pads"]), (["L1"], ["5V", "SW"], []))

    def test_pads_come_sorted_by_reference_and_number(self):
        picked = pads_of("U1") + pads_of("L1") + pads_of("C_OUT1")
        self.assertEqual(shim.board_scope(picked, REFS)["pads"], [["C_OUT1", "1"], ["C_OUT1", "2"], ["L1", "1"], ["L1", "2"], ["U1", "1"], ["U1", "2"], ["U1", "3"], ["U1", "4"], ["U1", "5"], ["U1", "6"]])

    def test_a_pad_whose_footprint_kicad_does_not_name_is_said(self):
        scope = shim.board_scope(pads_of("L1")[:1], {})
        self.assertEqual(scope["pads"], [])
        self.assertTrue(scope["notes"][0].startswith("a pad whose footprint KiCad did not name"), scope["notes"])


class TheSchematicScope(unittest.TestCase):
    def test_a_pin_and_a_label_take_kicads_net_name(self):
        u1 = fixture("symbols")[[shim.reference(s["item"]["reference_field"]) for s in fixture("symbols")].index("U1")]
        pins = {p["item"]["number"]: p["item"] for p in u1["item"]["definition"]["items"] if p["item"]["@type"].endswith("SchematicPin")}
        sw_pin = {"type": "SchematicPin", "item": pins["2"]}
        boot = [x for x in fixture("labels") if x["item"]["text"]["text"] == "BOOT"]
        scope = shim.schematic_scope([sw_pin] + boot, fixture("netlist"))
        self.assertEqual((scope["nets"], scope["parts"], scope["notes"]), (["BOOT", "SW"], [], []))

    def test_a_label_another_driver_outranks_takes_kicads_net_not_its_text(self):
        """MaD_Edge's Sheet2 on the pin (the live test): the local label FG_RX stands on KiCad's net P2, which another
        driver names. Its KIID in KiCad's netlist, never its text, gives the net."""
        label = {"type": "LocalLabel", "item": {"id": {"value": "k-fg-rx"}, "text": {"text": "FG_RX"}}}
        netlist = {"nets": [{"name": "P2", "sheets": [{"path": {"path": [{"value": "root"}, {"value": "sheet2"}]}, "items": [{"value": "k-fg-rx"}, {"value": "k-pin"}]}]}]}
        self.assertEqual(shim.schematic_scope([label], netlist)["nets"], ["P2"])

    def test_a_wire_takes_the_net_of_the_label_standing_on_it(self):
        boot = [x["item"] for x in fixture("labels") if x["item"]["text"]["text"] == "BOOT"][0]
        x0, y0 = int(boot["position"].get("x_nm", "0")), int(boot["position"].get("y_nm", "0"))

        def under(w):
            (x1, y1), (x2, y2) = ((int(p.get("x_nm", "0")), int(p.get("y_nm", "0"))) for p in (w["start"], w["end"]))
            return (x1 == x2 == x0 and min(y1, y2) <= y0 <= max(y1, y2)) or (y1 == y2 == y0 and min(x1, x2) <= x0 <= max(x1, x2))

        wires = [x for x in fixture("wires") if x["item"].get("type") == "SLT_WIRE" and under(x["item"])]
        self.assertEqual(len(wires), 1, "one wire runs under the BOOT label")
        self.assertEqual(shim.schematic_scope(wires, fixture("netlist"))["nets"], ["BOOT"])

    def test_a_symbol_gives_its_reference(self):
        l1 = [s for s in fixture("symbols") if shim.reference(s["item"]["reference_field"]) == "L1"]
        self.assertEqual(shim.schematic_scope(l1, fixture("netlist"))["parts"], ["L1"])

    def test_an_item_on_a_sheet_used_twice(self):
        netlist = {"nets": [
            {"name": "/A/X", "sheets": [{"path": {"path": [{"value": "r"}, {"value": "a"}]}, "items": [{"value": "k"}]}]},
            {"name": "/B/X", "sheets": [{"path": {"path": [{"value": "r"}, {"value": "b"}]}, "items": [{"value": "k"}]}]},
        ]}
        label = {"type": "LocalLabel", "item": {"id": {"value": "k"}}}
        here = shim.schematic_scope([label], netlist, {"path": [{"value": "r"}, {"value": "b"}]})
        self.assertEqual((here["nets"], here["notes"]), (["/B/X"], []))
        both = shim.schematic_scope([label], netlist)
        self.assertEqual(both["nets"], ["/A/X", "/B/X"])
        self.assertEqual(both["notes"], ["a LocalLabel on a sheet used 2 times: each sheet's net is in scope"])
        self.assertEqual(shim.schematic_scope([{"type": "SchematicLine", "item": {"id": {"value": "none"}}}], netlist)["notes"], ["a SchematicLine on no net of KiCad's netlist"])


class PickInOrder(unittest.TestCase):
    def test_pads_append_in_click_order(self):
        order = shim.pick([], [["L1", "2"]])
        order = shim.pick(order, [["L1", "2"], ["C_OUT1", "1"]])
        order = shim.pick(order, [["J_OUT", "1"]])
        self.assertEqual(order, [["L1", "2"], ["C_OUT1", "1"], ["J_OUT", "1"]])

    def test_pads_arriving_together_come_sorted(self):
        self.assertEqual(shim.pick([["U1", "2"]], [["U1", "10"], ["C2", "1"]]), [["U1", "2"], ["C2", "1"], ["U1", "10"]])


GREEN, RED, GREY, AMBER = "green", "red", "grey", "amber"


class TheStatusWords(unittest.TestCase):
    """docs/window-redesign.md §2: each word maps one to one from pcbc's status, its `by` and the record's
    freshness; the colour only repeats it."""

    def test_the_check_rows_table(self):
        both, mine = ["pcbc", "kicad"], ["pcbc"]
        table = [
            ({"status": "pass", "by": both}, "current", "verified", shim.look(GREEN, bold=True), "KiCad DRC + pcbc"),
            ({"status": "pass", "by": mine}, "current", "pass", shim.look(GREEN), "pcbc"),
            ({"status": "fail", "by": mine}, "current", "FAIL", shim.look(RED, bold=True), "pcbc"),
            ({"status": "fail", "by": both}, "current", "FAIL", shim.look(RED, bold=True), "KiCad DRC + pcbc"),
            ({"status": "not_checked", "by": both}, "current", "not checked", shim.look(GREY), "—"),
            ({"status": "pass", "by": both}, "stale_physics", "pass (stale: physics changed)", shim.look(GREY, italic=True), "KiCad DRC + pcbc"),
            ({"status": "fail", "by": mine}, "board_edited", "FAIL (board edited since)", shim.look(GREY, italic=True), "pcbc"),
            # pcbc's verdicts carry no `by` yet (§37.17): never verified, and the By column says nothing it was not told.
            ({"status": "pass"}, "current", "pass", shim.look(GREEN), "—"),
        ]
        for verdict, fresh, word, look, by in table:
            with self.subTest(verdict=verdict, fresh=fresh):
                self.assertEqual(shim.check_status(verdict, fresh), (word, look))
                self.assertEqual(shim.by_text(verdict.get("by"), verdict["status"]), by)

    def test_freshness_is_pcbcs_stale_or_the_live_board_against_the_one_judged(self):
        v = {"stale": False, "board": {"file": ".pcbc/live/buck.kicad_pcb", "sha": "aa"}}
        self.assertIsNone(shim.freshness(None, "aa"))
        self.assertEqual(shim.freshness(v, "aa"), "current")
        self.assertEqual(shim.freshness(v, None), "current", "a board not read yet is not called edited")
        self.assertEqual(shim.freshness(v, "bb"), "board_edited")
        self.assertEqual(shim.freshness({**v, "stale": True}, "bb"), "stale_physics")

    def test_an_input_by_its_state(self):
        rail = {f["name"]: f for f in fixture("show")["statements"][2]["fields"]}
        word, by, reason, looks = shim.input_status(rail["nominal"])
        self.assertEqual((word, by, looks[1]), ("12 V", "statement", shim.look(italic=True)))
        self.assertTrue(reason.startswith("SPEC-buck item 2 (line 40)"))
        self.assertEqual(shim.input_status(rail["tol_pct"])[:2], ("0 %", "own"))
        self.assertEqual(shim.input_status(rail["ripple_mv"]), ("owed", "—", "rail.partial (W)", [shim.look(AMBER, bold=True), shim.PLAIN]))
        self.assertEqual(shim.input_status({**rail["ripple_mv"], "absent": {"fact": "path.no_temp_rise", "severity": "error"}})[0:4:3][1][0], shim.look(RED, bold=True))
        self.assertEqual(shim.input_status({**rail["peak"]})[:3], ("not stated", "", ""))
        self.assertEqual(shim.input_status({"state": "gap", "name": "kind"})[:3], ("GAP", "—", "spec.gap (E)"))
        en = {f["name"]: f for f in fixture("show")["statements"][7]["fields"]}
        self.assertEqual(shim.input_status(en["kind"])[:3], ('"signal"', "none", ""))
        self.assertEqual(shim.input_status(en["kind"])[3][1], shim.look(AMBER))
        self.assertEqual(shim.input_status({**en["kind"], "no_source": True})[2], "spec.no_source (W)")

    def test_a_values_control_by_its_schema(self):
        self.assertEqual(shim.value_choices({"kind": "bool"}), ["True", "False"])
        self.assertEqual(shim.value_choices({"kind": "string", "enum": ["signal", "switch"]}), ['"signal"', '"switch"'])
        self.assertIsNone(shim.value_choices({"kind": "number", "unit": "V"}))
        self.assertTrue(shim.multiline({"kind": "list"}) and shim.multiline({"kind": "amps_or_draws"}))
        self.assertFalse(shim.multiline({"kind": "number"}))


class TheDocument(unittest.TestCase):
    """`shim.state_doc` on buck kicad-r1's recorded `spec show` and record (docs/window-redesign.md §5)."""

    def setUp(self):
        self.show = fixture("show")
        self.doc = shim.state_doc({"seq": 7, "pid": 42, "project": "/p/buck", "show": self.show, "gaps": {("Net", "kind")}, "record": fixture("verify_live"),
                                   "record_at": "2026-11-29 18:13:56", "live_sha": None, "attention": shim.banners(self.show, "pcb", False)})
        self.reqs = {r["key"]: r for r in self.doc["requirements"]}

    def test_its_schema_and_keys(self):
        d = self.doc
        self.assertEqual((d["schema"], d["seq"], d["pid"], d["closure"], d["accepts"]), ("pcbc.window.state/1", 7, 42, self.show["closure"]["sha"], shim.ACCEPTS))
        self.assertEqual(d["record"], {"file": ".pcbc/verify/live/record.json", "at": "2026-11-29 18:13:56", "fresh": "current", "record": "live"})
        self.assertEqual(list(self.reqs)[:5], ["Board", "Ground(GND)", "Rail(VIN)", "Rail(5V)", "Net(SW)"])
        self.assertEqual(d["attention"], [{"key": "rules.absent", "text": "KiCad has no pcbc rules yet", "action": "sync"}])
        json.dumps(d)

    def test_every_requirement_is_said_by_its_parts_values(self):
        """state.json carries spec show's `parts`, every part the physics file names with its KiCad value and
        description (by hand from buck kicad-r1's sheet), and each requirement's subject, and each finding's, in the
        words the window shows: an agent reads what the owner reads."""
        said = {(f["req"], f["subject"]) for f in self.doc["findings"]}
        self.assertEqual(sorted(said, key=str), sorted({
            (None, None),
            ("Path(SW:U1.SW>L1.1)", "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)"),
            ("Path(5V:L1.2>C_OUT1.1>J_OUT.1)", "Path on 5V: L1.2 (15uH) → C_OUT1.1 (22uF) → J_OUT.1 (B2B-XH-A)"),
            ("Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN)", "Path on VIN: J_IN.1 (B2B-XH-A) → C_IN2.1 (22uF) → C_IN1.1 (22uF) → U1.VIN (TPS54202DDCR)"),
            ("Under(U1)", "Under U1 (TPS54202DDCR)"),
            ("Rail(VIN)", "Rail VIN"),
            ("Rail(5V)", "Rail 5V"),
        }, key=str))
        self.assertEqual(sorted(self.doc["parts"]), ["C_IN1", "C_IN2", "C_OUT1", "J_IN", "J_OUT", "L1", "R_FB_TOP", "U1"])
        self.assertEqual({k: self.doc["parts"][k] for k in BUCK_PARTS}, BUCK_PARTS)
        self.assertEqual([self.reqs[k]["subject"] for k in ("Rail(VIN)", "Path(SW:U1.SW>L1.1)", "Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN)", "Under(U1)")], [
            "Rail VIN",
            "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)",
            "Path on VIN: J_IN.1 (B2B-XH-A) → C_IN2.1 (22uF) → C_IN1.1 (22uF) → U1.VIN (TPS54202DDCR)",
            "Under U1 (TPS54202DDCR)",
        ])

    def test_each_check_carries_pcbcs_reason_word_for_word_and_the_records_evidence(self):
        current = {c["key"]: c for c in self.reqs["Path(SW:U1.SW>L1.1)"]["checks"]}["Path(SW:U1.SW>L1.1)#current"]
        self.assertEqual((current["status"], current["word"], current["reason"]), ("fail", "FAIL", "U1.2->L1.1 fail: 0.5 mm narrowest against 0.781437 mm"))
        self.assertEqual((current["measured"], current["limit"]), ({"unit": "mm", "value": 0.5}, {"unit": "mm", "value": 0.781437}))
        self.assertTrue(current["checker"].startswith("exact item cores and the isolated narrow cut"))
        self.assertEqual(current["findings"], [self.doc["findings"][0]["key"]])
        span = {c["property"]: c for c in self.reqs["Net(SW)"]["checks"]}["span"]
        self.assertEqual(span["word"], "pass")

    def test_inputs_and_facts_of_a_statement(self):
        sw = self.reqs["Net(SW)"]
        inputs = {i["name"]: i for i in sw["inputs"]}
        self.assertEqual((inputs["kind"]["key"], inputs["kind"]["gap_allowed"], inputs["kind"]["cite_required"]), ("Net(SW).kind", True, False))
        self.assertEqual((inputs["volts"]["word"], inputs["volts"]["source"]["from"], inputs["volts"]["cite_required"], inputs["volts"]["unit"]), ("12 V", "own", True, "V"))
        self.assertEqual(inputs["rise_ps"]["state"], "absent")
        self.assertEqual([(f["code"], f["severity"], f["at"]) for f in sw["facts"]], [("switch.no_input", "warning", "buck.physics.star:16")])
        rail = {i["name"]: i for i in self.reqs["Rail(VIN)"]["inputs"]}
        self.assertEqual(rail["ripple_mv"]["owes"], {"fact": "rail.partial", "severity": "warning"})
        self.assertEqual((sw["at"], sw["line"]), ("buck.physics.star:16", "16"))

    def test_a_statement_says_counts_never_one_verdict(self):
        self.assertEqual((self.reqs["Path(SW:U1.SW>L1.1)"]["rollup"], self.reqs["Path(SW:U1.SW>L1.1)"]["look"]), ("1 FAIL · 1 pass", shim.look(RED, bold=True)))
        self.assertEqual((self.reqs["Rail(VIN)"]["rollup"], self.reqs["Rail(VIN)"]["look"]["colour"]), ("1 not checked, 4 owed", AMBER))
        self.assertEqual((self.reqs["Board"]["rollup"], self.reqs["Board"]["look"]), ("nothing to check", shim.look(GREY, italic=True)))
        self.assertEqual(self.reqs["Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)"]["rollup"], "1 pass")
        none = shim.state_doc({"show": {**self.show, "statements": [{**s, "verdicts": None} for s in self.show["statements"]], "verdicts": None}})
        self.assertEqual({r["rollup"].split(",")[0] for r in none["requirements"]}, {"not checked yet"})
        self.assertIsNone(none["record"])

    def test_the_counts_count_checks_and_requirements_apart(self):
        self.assertEqual(self.doc["counts"], {"requirements": 9, "checks": 12, "pass": 6, "verified": 0, "fail": 4, "not_checked": 2, "stale": 0,
                                              "owed": 8, "gap": 0, "no_source": 0, "errors": 57, "warnings": 73})
        self.assertEqual(shim.counts_line(self.doc["counts"]), "12 checks on 9 requirements: 6 pass · 4 FAIL · 2 not checked · 8 owed · 57 errors, 73 warnings")
        verified = {**self.doc["counts"], "verified": 6, "pass": 10, "gap": 1}
        self.assertIn("10 pass (6 verified by KiCad)", shim.counts_line(verified))
        self.assertIn("1 GAP", shim.counts_line(verified))

    def test_the_record_line(self):
        self.assertEqual(shim.record_line(self.doc["record"]), "Verdicts: Check · live board, saved sheet and project · 2026-11-29 18:13:56 · current")
        stale = {**self.doc["record"], "fresh": "stale_physics"}
        self.assertEqual(shim.record_line(stale), "Verdicts: Check · live board, saved sheet and project · 2026-11-29 18:13:56 · STALE: the physics file changed since")
        self.assertTrue(shim.record_line({**stale, "fresh": "board_edited"}).endswith("· the board was edited since"))
        saved = {**self.doc["record"], "record": "saved"}
        self.assertEqual(shim.record_line(saved), "Verdicts: pcbc verify · saved board, sheet and project · 2026-11-29 18:13:56 · current")
        self.assertEqual(shim.record_line(None), "Verdicts: none yet (no Check of this physics file)")

    def test_a_pass_kicad_backs_is_verified_from_spec_shows_by(self):
        """Stage 2 (§37.17): `spec show` gives each verdict's `by`; a pass by KiCad and pcbc on a current record is
        verified, counted apart, and no longer once the board is edited since. (Today pcbc gives `kicad` only to a
        clearance, which the window does not show, so the span here stands in for a check KiCad backs.)"""
        show = json.loads(json.dumps(self.show))
        span = next(v for v in show["statements"][4]["verdicts"]["of"] if v["property"] == "span")
        span.update(status="pass", by=["kicad", "pcbc"])
        doc = shim.state_doc({"show": show, "record": fixture("verify_live")})
        check = next(c for r in doc["requirements"] for c in r["checks"] if c["key"] == "Net(SW)#span")
        self.assertEqual((check["word"], check["by_text"], check["by"]), ("verified", "KiCad DRC + pcbc", ["kicad", "pcbc"]))
        self.assertEqual((doc["counts"]["pass"], doc["counts"]["verified"]), (6, 1))
        self.assertEqual(next(r for r in doc["requirements"] if r["key"] == "Net(SW)")["rollup"], "1 verified")
        edited = shim.state_doc({"show": show, "record": fixture("verify_live"), "live_sha": "0" * 64})
        self.assertEqual(edited["counts"]["verified"], 0, "a stale check is never verified")

    def test_a_board_edited_since_greys_every_check(self):
        edited = shim.state_doc({"show": self.show, "record": fixture("verify_live"), "live_sha": "0" * 64})
        words = {c["word"] for r in edited["requirements"] for c in r["checks"]}
        self.assertTrue(all(w.endswith("(board edited since)") for w in words), words)
        self.assertEqual(edited["record"]["fresh"], "board_edited")
        self.assertEqual(edited["counts"]["stale"], 12)

    def test_a_saved_record_is_stale_only_when_its_board_file_or_kicad_moved_on(self):
        """The GUI pass of f2e1661 (2026-11-30): after a terminal `pcbc verify`, every check went grey, "board edited
        since", with no edit: KiCad's live text of the board is not the file's bytes. A saved record holds while KiCad
        has no unsaved board edits and the file is the one judged; a live record still holds to the live board's sha."""
        judged = "a" * 64
        saved = {"record": "saved", "stale": False, "board": {"file": "buck.kicad_pcb", "sha": judged}}
        live_text_sha = "b" * 64
        self.assertEqual(shim.freshness(saved, live_text_sha, {"modified": False, "sha": judged}), "current")
        self.assertEqual(shim.freshness(saved, live_text_sha, {"modified": True, "sha": judged}), "board_edited")
        self.assertEqual(shim.freshness(saved, live_text_sha, {"modified": False, "sha": "c" * 64}), "board_edited", "saved again since")
        self.assertEqual(shim.freshness(saved, None, None), "current", "nothing known yet")
        live = {**saved, "record": "live", "board": {"file": ".pcbc/live/buck.kicad_pcb", "sha": judged}}
        self.assertEqual(shim.freshness(live, live_text_sha, {"modified": False, "sha": None}), "board_edited")
        self.assertEqual(shim.freshness(live, judged, {"modified": True, "sha": None}), "current", "the live board is the one judged")

    def test_kicads_spacing_checks_are_not_the_windows(self):
        """The window shows what pcbc checks from physical properties (the owner, 2026-11-30): a clearance or a
        separation, which KiCad's DRC decides from the rules pcbc generates, is no check, no count and no row. pcbc gives
        them no verdict (§37.18); a record from an older pcbc still has them, made here by hand. The statement keeps the
        inputs they come from."""
        self.assertFalse([v for s in self.show["statements"] for v in (s.get("verdicts") or {}).get("of") or [] if v["property"] in shim.KICAD_RULE_CHECKS])
        show = json.loads(json.dumps(self.show))
        sw = next(s for s in show["statements"] if s["ids"] == ["Net(SW)"])
        older = {**sw["verdicts"]["of"][0], "by": [], "checker": None, "evidence": []}
        sw["verdicts"]["of"] += [{**older, "property": "clearance", "status": "not_checked"}, {**older, "property": "separation", "status": "fail"}]
        boot_show = next(s for s in show["statements"] if s["ids"] == ["Net(BOOT)"])
        boot_show["verdicts"]["of"] = [{**older, "req": "Net(BOOT)", "property": "clearance", "status": "not_checked"}]
        doc = shim.state_doc({"show": show, "record": fixture("verify_live")})
        properties = {c["property"] for r in doc["requirements"] for c in r["checks"]}
        self.assertFalse(properties & {"clearance", "separation"}, properties)
        self.assertEqual(doc["counts"]["checks"], 12)
        self.assertFalse([n for n in shim.tree_nodes(doc) if n["kind"] == "check" and n["key"].endswith(("#clearance", "#separation"))])
        boot = next(r for r in doc["requirements"] if r["key"] == "Net(BOOT)")
        self.assertEqual((boot["rollup"], boot["note"], [i["name"] for i in boot["inputs"] if i["state"] == "set"]), ("nothing to check", None, ["kind", "volts"]))
        # pcbc itself gives such a requirement its statement verdict (§37.18), as recorded: the requirement's note, no check.
        said = "not judged: it states no property pcbc judges: its clearance is KiCad DRC's, beside pcbc"
        recorded = next(s for s in self.show["statements"] if s["ids"] == ["Net(BOOT)"])["verdicts"]["of"]
        self.assertEqual(recorded, [{"req": "Net(BOOT)", "property": "statement", "status": "not_checked", "reason": said, "by": [], "checker": None, "evidence": []}])
        boot = self.reqs["Net(BOOT)"]
        self.assertEqual((boot["checks"], boot["note"], boot["rollup"]), ([], said, "nothing to check"))
        self.assertIsNone(self.reqs["Net(SW)"]["note"])

    def test_what_changed_between_two_documents(self):
        after = json.loads(json.dumps(self.doc))
        after["requirements"][8]["checks"][1]["status"] = "pass"
        after["requirements"][13]["checks"].append({"key": "Under(U1)#new", "status": "pass"})
        self.assertEqual(shim.changes(self.doc, after), [
            {"key": "Path(SW:U1.SW>L1.1)#current", "was": "fail", "now": "pass", "text": "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) · current FAIL → pass"},
            {"key": "Under(U1)#new", "was": None, "now": "pass", "text": "Under U1 (TPS54202DDCR) · new none → pass"},
        ])
        self.assertEqual(shim.changes(self.doc, self.doc), [])

    def test_a_change_reads_as_its_row_read(self):
        """A check gone with the last statement naming a part says the part's value as its row did: the changes are
        worded by both documents' parts. A second statement on a subject keeps pcbc's number."""
        show = json.loads(json.dumps(self.show))
        show["statements"] = [s for s in show["statements"] if s["ids"] != ["Path(5V:C_OUT1.1>R_FB_TOP.1)"]]
        del show["parts"]["R_FB_TOP"]
        after = shim.state_doc({"show": show, "record": fixture("verify_live")})
        self.assertEqual(self.reqs["Path(5V:C_OUT1.1>R_FB_TOP.1)"]["subject"], "Path on 5V: C_OUT1.1 (22uF) → R_FB_TOP.1 (100k)")
        self.assertEqual(shim.changes(self.doc, after), [{"key": "Path(5V:C_OUT1.1>R_FB_TOP.1)#topology", "was": "pass", "now": None,
                                                          "text": "Path on 5V: C_OUT1.1 (22uF) → R_FB_TOP.1 (100k) · topology pass → none"}])
        self.assertEqual(shim.change_text({"key": "Path(SW:U1.SW>L1.1)#2#current", "was": "pass", "now": "fail"}, self.doc["parts"]),
                         "Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH) #2 · current pass → FAIL")

    def test_a_key_finds_its_row(self):
        self.assertEqual(shim.find(self.doc, "Net(SW)")[0], "statement")
        kind, entry, statement = shim.find(self.doc, "Net(SW).volts")
        self.assertEqual((kind, entry["name"], statement["key"]), ("input", "volts", "Net(SW)"))
        self.assertEqual(shim.find(self.doc, "Path(SW:U1.SW>L1.1)#current")[0], "check")
        self.assertEqual(shim.find(self.doc, self.doc["findings"][3]["key"])[0], "finding")
        self.assertEqual(shim.find(self.doc, "Net(NOPE)"), (None, None, None))


class TheTree(unittest.TestCase):
    """The Requirements tree (docs/window-redesign.md §1 C) and the diff that updates it in place (§6)."""

    def setUp(self):
        self.doc = shim.state_doc({"show": fixture("show"), "gaps": set(), "record": fixture("verify_live")})
        self.nodes = shim.tree_nodes(self.doc)

    def test_a_statement_opens_into_checks_facts_stated_inputs_and_one_node_of_the_rest(self):
        sw = [n for n in self.nodes if n["key"] == "Net(SW)" or n["parent"] == "Net(SW)" or n["parent"] == "Net(SW).~"]
        self.assertEqual([(n["kind"], n["cols"][0]) for n in sw], [
            ("statement", "Net SW"), ("check", "span"), ("fact", "switch.no_input"),
            ("input", "kind"), ("input", "volts"), ("input", "span_mm"), ("absent_group", "3 inputs not stated"),
            ("input", "rise_ps"), ("input", "pf_max"), ("input", "noise_mv")])
        self.assertEqual([n["parent"] for n in sw[-3:]], ["Net(SW).~"] * 3)
        rail = [n["cols"][0] for n in self.nodes if n["parent"] == "Rail(VIN)"]
        self.assertEqual(rail[:4], ["tolerance", "ripple_mv", "transient_mv", "step_a"], "owed first, then set")
        statement = next(n for n in self.nodes if n["key"] == "Path(SW:U1.SW>L1.1)")
        self.assertEqual(statement["cols"], ["Path on SW: U1.SW (TPS54202DDCR) → L1.1 (15uH)", "", "", "1 FAIL · 1 pass", ""])
        self.assertEqual(statement["tooltip"], "stated at buck.physics.star:28", "the place is no row's: the tooltip's and the detail pane's")
        # Each check reads as a physical requirement: what it requires, what was measured, its status, who judged it.
        current = next(n for n in self.nodes if n["key"] == "Path(SW:U1.SW>L1.1)#current")
        self.assertEqual(current["cols"], ["current", "≥ 0.781437 mm", "0.5 mm", "FAIL", "pcbc"])
        self.assertEqual(current["tooltip"], "U1.2->L1.1 fail: 0.5 mm narrowest against 0.781437 mm")
        span = next(n for n in self.nodes if n["key"] == "Net(SW)#span")
        self.assertEqual(span["cols"][:4], ["span", "≤ 6 mm", "5.64665 mm", "pass"])
        volts = next(n for n in self.nodes if n["key"] == "Net(SW).volts")
        self.assertEqual(volts["cols"], ["volts", "12 V", "", "", "own"])
        owed = next(n for n in self.nodes if n["key"] == "Rail(VIN).ripple_mv")
        self.assertEqual(owed["cols"], ["ripple_mv", "", "", "owed", "—"])
        self.assertTrue(owed["tooltip"].startswith("allowed ripple, peak to peak"), owed["tooltip"])
        self.assertEqual(len(self.nodes), 135)

    def test_needs_attention_keeps_fail_not_checked_stale_owed_gap_and_no_source(self):
        kept = shim.tree_nodes(self.doc, "attention")
        self.assertEqual({n["kind"] for n in kept}, {"statement", "check", "input"})
        self.assertTrue(all(n["cols"][3] in ("FAIL", "not checked", "owed") for n in kept if n["kind"] != "statement"), [n["cols"] for n in kept])
        self.assertNotIn("Board", [n["key"] for n in kept], "a statement with nothing to attend to goes")
        self.assertEqual(len(kept), 20)

    def test_a_check_changed_by_the_last_run_says_so(self):
        marked = shim.tree_nodes(self.doc, changed={"Path(SW:U1.SW>L1.1)#current"})
        self.assertEqual(next(n for n in marked if n["key"] == "Path(SW:U1.SW>L1.1)#current")["cols"][0], "current  (changed)")

    def test_the_diff_deletes_children_first_and_adds_parents_first(self):
        self.assertEqual(shim.tree_diff(self.nodes, self.nodes), {"deleted": [], "added": [], "changed": []})
        kept = shim.tree_nodes(self.doc, "attention")
        down = shim.tree_diff(self.nodes, kept)
        self.assertEqual((len(down["deleted"]), down["added"], down["changed"]), (115, [], []))
        depth = {n["key"]: (0 if n["parent"] is None else 1) for n in self.nodes}
        depth.update({n["key"]: 2 for n in self.nodes if n["parent"] and n["parent"].endswith(".~")})
        seen = [depth[k] for k, _ in down["deleted"]]
        self.assertEqual(seen, sorted(seen, reverse=True))
        up = shim.tree_diff(kept, self.nodes)
        self.assertEqual(len(up["added"]), 115)
        at = {k: i for i, (k, _) in enumerate(up["added"])}
        for k, parent in up["added"]:
            if parent in at:
                self.assertLess(at[parent], at[k], k)

    def test_a_changed_row_is_changed_in_place_and_a_moved_one_added_again(self):
        new = json.loads(json.dumps(self.nodes))
        i = next(i for i, n in enumerate(new) if n["key"] == "Net(SW).volts")
        new[i]["cols"][1] = "13 V"
        self.assertEqual(shim.tree_diff(self.nodes, new), {"deleted": [], "added": [], "changed": ["Net(SW).volts"]})
        j = next(i for i, n in enumerate(new) if n["key"] == "Net(SW).kind")
        new[i], new[j] = new[j], new[i]
        moved = shim.tree_diff(self.nodes, new)
        self.assertEqual(len(moved["deleted"]), 1)
        self.assertEqual(moved["added"], [(moved["deleted"][0][0], "Net(SW)")])
        # A statement that gains its first child is added again, with its child, since the native tree is told once
        # whether a row has children.
        ground = next(n for n in self.nodes if n["key"] == "Ground(GND)")
        grown = self.nodes + [{"key": "Ground(GND)#x", "parent": "Ground(GND)", "kind": "check", "cols": ["x", "pass", "", ""], "looks": [shim.PLAIN] * 4, "tooltip": None}]
        d = shim.tree_diff(self.nodes, grown)
        self.assertEqual(d["deleted"], [("Ground(GND)", None)])
        self.assertEqual(d["added"], [("Ground(GND)", None), ("Ground(GND)#x", "Ground(GND)")])
        self.assertIsNotNone(ground)


class TheWrites(unittest.TestCase):
    NUMBER = {"name": "volts", "schema": {"kind": "number", "unit": "V"}}
    WORD = {"name": "kind", "schema": {"kind": "string"}}

    def test_a_number_is_written_only_with_its_source(self):
        with self.assertRaises(shim.Stop) as e:
            shim.set_command("pcbc", "/p", "Net(SW)", self.NUMBER, "13", "", "abc")
        self.assertEqual(str(e.exception), "Net(SW) volts: the window writes a number only with its source (§34.3.4): fill in Source")
        self.assertEqual(shim.set_command("pcbc", "/p", "Net(SW)", self.NUMBER, " 13 ", " TI §5.1 ", "abc"),
                         ["pcbc", "spec", "set", "/p", "Net(SW)", "volts=13", "--expect", "abc", "--json", "--cite", "TI §5.1"])

    def test_a_word_may_go_without_one_and_gap_or_removal_cite_nothing(self):
        self.assertEqual(shim.set_command("pcbc", "/p", "Net(SW)", self.WORD, '"analog"', "", "abc")[5], 'kind="analog"')
        self.assertEqual(shim.set_command("pcbc", "/p", "Net(SW)", self.WORD, "GAP", "", "abc")[5], "kind=GAP")
        self.assertEqual(shim.set_command("pcbc", "/p", "Net(SW)", self.NUMBER, "-", "", "abc")[5:7], ["volts=-", "--expect"])
        for value in ("GAP", "-"):
            with self.assertRaises(shim.Stop):
                shim.set_command("pcbc", "/p", "Net(SW)", self.NUMBER, value, "a source", "abc")
        with self.assertRaises(shim.Stop):
            shim.set_command("pcbc", "/p", "Net(SW)", self.NUMBER, "  ", "a source", "abc")

    def test_which_fields_hold_a_number(self):
        """By each field's schema as `pcbc lang --json` gives it (copied from its output on the pin's build)."""
        number = {"kind": "number", "max": None, "min": 0.0, "min_exclusive": True, "unit": "mm"}
        holds = {
            "Rail.nominal": {"kind": "number", "unit": "V"},
            "Board.layers": {"kind": "integer"},
            "Path.amps": {"kind": "amps_or_draws", "min": 0.0, "min_exclusive": True, "unit": "A"},
            "Angles.extra": {"kind": "list", "min_len": 1, "of": {"kind": "tuple", "len": 2, "of": {"kind": "integer"}}},
            "Under.body": {"kind": "list", "min_len": 3, "of": {"kind": "tuple", "len": 2, "of": number}},
            "Component.pin_volts_max": {"keys": {"kind": "pin_name"}, "kind": "dict", "values": {"kind": "number", "unit": "V"}},
            "Fab.assembly": {"kind": "dict", "keys": [{"name": "service", "schema": {"kind": "string"}}, {"name": "fiducials", "schema": {"kind": "dict", "keys": [{"name": "copper_mm", "schema": number}]}}]},
        }
        words = {
            "Net.kind": {"kind": "string"},
            "Board.flag": {"kind": "bool"},
            "Bridge.at": {"kind": "list", "of": {"kind": "string"}},
            "Fab.cite": {"key_enum": ["track_min_mm"], "kind": "dict", "values": {"kind": "string", "non_empty": True}},
            "Netlist.parts": {"keys": {"kind": "reference"}, "kind": "dict", "values": {"kind": "tuple", "len": 3, "of": {"kind": "string"}}},
            "Netlist.nets": {"keys": {"kind": "net"}, "kind": "dict", "values": {"kind": "list", "of": {"kind": "pin_ref"}}},
            "Fab.stack": {"kind": "list", "of": {"kind": "stack_layer"}},
        }
        for name, schema in holds.items():
            self.assertTrue(shim.holds_number(schema), name)
        for name, schema in words.items():
            self.assertFalse(shim.holds_number(schema), name)

    def test_add_and_remove(self):
        self.assertEqual(
            shim.add_command("pcbc", "/p", "Path", ["VIN", "J_IN:1", " U1:3 ", ""], [("amps", "1"), ("vias", "")], "the owner", "abc"),
            ["pcbc", "spec", "add", "/p", "Path", "VIN", "J_IN:1", "U1:3", "amps=1", "--source", "the owner", "--expect", "abc", "--json"],
        )
        with self.assertRaises(shim.Stop):
            shim.add_command("pcbc", "/p", "Path", ["VIN"], [], " ", "abc")
        self.assertEqual(shim.remove_command("pcbc", "/p", "Net(EN)", "abc"), ["pcbc", "spec", "remove", "/p", "Net(EN)", "--expect", "abc", "--json"])

    def test_show_is_asked_for_the_scope(self):
        scope = {**shim.empty_scope(), "nets": ["SW", "5V"], "pads": [["U1", "2"]], "parts": ["L1"]}
        self.assertEqual(shim.show_command("pcbc", "/p", scope), ["pcbc", "spec", "show", "/p", "--json", "--nets", "SW,5V", "--pads", "U1:2", "--parts", "L1"])
        self.assertEqual(shim.show_command("pcbc", "/p", shim.empty_scope()), ["pcbc", "spec", "show", "/p", "--json"])


class WhatTheWindowSays(unittest.TestCase):
    def test_an_error_no_row_shows_is_said_first(self):
        """A physics file that does not parse: `spec show` answers ok with no rows and the error unbound."""
        show = {"ok": True, "unbound": [{"code": "load.syntax", "severity": "error", "message": "Parse error: unexpected new line", "at": {"file": "buck.physics.star", "line": 75, "col": 6}}], "kicad_rules": {"state": "current"}}
        self.assertEqual(shim.banners(show, "pcb", False), [("file.error.0", "The physics file has an error: load.syntax (error) at buck.physics.star:75: Parse error: unexpected new line", None)])
        self.assertEqual(shim.state_doc({"show": show})["file_errors"], ["load.syntax (error) at buck.physics.star:75: Parse error: unexpected new line"])

    def test_another_kicad_build_is_said(self):
        self.assertIsNone(shim.kicad_build("/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"))
        self.assertIsNone(shim.kicad_build(None))
        self.assertEqual(shim.kicad_build("/Applications/KiCad 10/KiCad.app/Contents/MacOS/kicad-cli"), (
            "KiCad runs from another build (/Applications/KiCad 10/KiCad.app/Contents/MacOS/kicad-cli); pcbc reads the circuit with /Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli", None))

    def test_the_banners(self):
        """The attention list (docs/window-redesign.md §1 B), each with its key and the action of its button. Only the
        sheet has unsaved edits pcbc does not read: a Check judges the live board."""
        show = {"kicad_rules": {"state": "stale"}, "circuit": {"record": "changed"}, "scope": {"absent": {"nets": ["NEW"], "pads": [], "parts": []}}, "verdicts": {"stale": True, "record": "live"}}
        self.assertEqual(shim.banners(show, "sch", True), [
            ("rules.stale", "KiCad's rules are stale", "sync"),
            ("circuit.changed", "The circuit changed", "accept"),
            ("scope.absent", "unsaved schematic change: NEW not in the saved sheet", None),
            ("sheet.unsaved", "unsaved schematic edits: pcbc reads the saved sheet and project", None),
            ("verdicts.stale", "the verdicts judged another physics file", "check"),
        ])
        self.assertEqual(shim.banners({"kicad_rules": {"state": "absent"}, "scope": {"absent": {"nets": ["NEW"]}}}, "pcb", False), [
            ("rules.absent", "KiCad has no pcbc rules yet", "sync"),
            ("scope.absent", "not in the saved sheet's circuit: NEW", None),
        ])
        self.assertEqual(shim.banners({"kicad_rules": {"state": "current"}, "circuit": {"record": "equal"}}, "pcb", False), [])
        many = [{"code": "part.unbound", "severity": "error", "message": f"U{i}", "at": None} for i in range(5)]
        self.assertEqual([k for k, _, _ in shim.banners({"unbound": many}, "pcb", False)], ["file.error.0", "file.error.1", "file.error.2", "file.errors.more"])
        self.assertEqual(shim.banners({"unbound": many}, "pcb", False)[3], ("file.errors.more", "and 2 more error(s) in the physics file: Show all", "errors"))

    def test_a_question_the_owner_has_not_answered_is_said_with_its_way_back(self):
        self.assertEqual(shim.waiting({"kind": "sync", "lines": ["x"], "requests": []}),
                         [("sync.waiting", "Sync waiting: its changes to KiCad's open project need your Apply or Discard", "review")])
        self.assertEqual(shim.waiting(None), [])
        self.assertEqual(shim.waiting({"kind": "remove", "key": "Net(EN)", "subject": "Net EN", "requests": ["a-2"]}),
                         [("remove.waiting", "Remove waiting: a request's removal of Net EN needs your Remove or Keep", "review")])

    def test_what_is_offered_for_a_scope(self):
        rows = [{"ids": ["Net(SW)"]}, {"ids": ["Rail(5V)"]}]
        scope = {**shim.empty_scope(), "nets": ["SW", "EN"]}
        self.assertEqual(shim.add_offers(scope, rows, None), [("Net", ["EN"]), ("Rail", ["EN"]), ("Ground", ["EN"])])
        pads = {**shim.empty_scope(), "nets": ["5V"], "pads": [["L1", "2"], ["C_OUT1", "1"], ["J_OUT", "1"]], "pad_nets": {"L1:2": "5V", "C_OUT1:1": "5V", "J_OUT:1": "5V"}}
        self.assertEqual(shim.add_offers(pads, rows, None), [("Path", ["5V", "L1:2", "C_OUT1:1", "J_OUT:1"])])
        mixed = {**pads, "pad_nets": {**pads["pad_nets"], "J_OUT:1": "GND"}}
        self.assertEqual(shim.add_offers(mixed, rows, None), [])
        self.assertEqual(shim.add_offers({**shim.empty_scope(), "nets": ["SW", "5V"]}, [{"ids": ["Net(SW)", "Rail(5V)"]}], None), [])
        self.assertEqual(shim.add_offers({**shim.empty_scope(), "parts": ["U1"]}, rows, None), [("Under", ["U1"])])

    def test_a_pair_is_offered_as_pcbc_reads_the_scope(self):
        """`spec show`'s `scope.pair` (KiCad's `dp_member`): CLK_N_1 and CLK_P_1 are one pair, positive first, which a
        reading of the last character alone missed."""
        clk = {**shim.empty_scope(), "nets": ["CLK_N_1", "CLK_P_1"]}
        self.assertEqual(shim.add_offers(clk, [{"ids": ["Net(CLK_N_1)", "Net(CLK_P_1)"]}], ["CLK_P_1", "CLK_N_1"]), [("Pair", ["CLK_P_1", "CLK_N_1"])])

    def test_the_scope_line(self):
        """The top bar's scope text; the pads hint is its tooltip (docs/window-redesign.md §1 A)."""
        self.assertEqual(shim.scope_line(shim.empty_scope()), "Scope: whole file")
        self.assertEqual(shim.scope_line({**shim.empty_scope(), "nets": ["SW"], "pads": [["U1", "2"]]}), "Scope: nets SW; pads U1:2")
        self.assertTrue(shim.whole_file(shim.empty_scope()))
        self.assertFalse(shim.whole_file({**shim.empty_scope(), "parts": ["U1"]}))


class WhatTheWindowWatches(unittest.TestCase):
    def test_a_change_is_a_new_time_or_size_or_a_file_come_or_gone(self):
        import types

        st = types.SimpleNamespace
        files = {}

        def stat(p):
            if p not in files:
                raise OSError(p)
            return files[p]

        def look():
            return shim.stamps(["a", "b"], stat)

        files["a"] = st(st_mtime_ns=1, st_size=5)
        before = look()
        self.assertEqual(before, {"a": (1, 5), "b": None})
        self.assertEqual(look(), before, "nothing changed")
        for change in (lambda: files.update(a=st(st_mtime_ns=2, st_size=5)), lambda: files.update(a=st(st_mtime_ns=2, st_size=6)),
                       lambda: files.update(b=st(st_mtime_ns=1, st_size=1)), lambda: files.pop("a")):
            seen = look()
            change()
            self.assertNotEqual(look(), seen)


class TheHandOver(unittest.TestCase):
    """One request format, `pcbc.window.request/1` (docs/window-redesign.md §5): a pressed action and an agent write
    it alike; a request the window cannot read is answered refused with why, never dropped."""

    def read(self, request):
        return shim.read_request(shim.request_text(request), "file-1")

    def test_a_request_reads_back_as_written(self):
        scope = {**shim.empty_scope(), "nets": ["SW"], "notes": ["n"]}
        self.assertEqual(self.read({"id": "k-1", "action": "window", "editor": "sch", "scope": scope}), ({"id": "k-1", "action": "window", "editor": "sch", "scope": scope}, None))
        self.assertEqual(self.read({"id": "a-2", "action": "check"}), ({"id": "a-2", "action": "check"}, None))
        self.assertEqual(self.read({"id": "a-3", "action": "set", "key": "Rail(VIN).ripple_mv", "value": "50", "cite": "TI §7.3", "expect": "ad03"}),
                         ({"id": "a-3", "action": "set", "key": "Rail(VIN).ripple_mv", "value": "50", "cite": "TI §7.3", "expect": "ad03"}, None))
        add, why = self.read({"id": "a-4", "action": "add", "statement": "Path", "positionals": ["5V", "L1:2", "C_OUT1:1"], "fields": {"amps": "2"}, "source": "SPEC 7", "expect": "ad03"})
        self.assertEqual((why, add["fields"], add["positionals"]), (None, [("amps", "2")], ["5V", "L1:2", "C_OUT1:1"]))
        self.assertEqual(self.read({"action": "cancel"}), ({"id": "file-1", "action": "cancel"}, None), "a request with no id is answered under its file's name")
        self.assertEqual(self.read({"id": "a-5", "action": "select", "key": "Net(SW)", "tab": "findings"})[0]["tab"], "findings")

    def test_what_cannot_be_read_says_why(self):
        for text, why in (
            ("", "not JSON: "),
            ("[]", "not a JSON object"),
            ('{"id": "x", "action": "check"}', "schema is None, not pcbc.window.request/1"),
            (shim.request_text({"id": "x", "action": "verify"}), "action 'verify' is none of window, select, check"),
            (shim.request_text({"id": "x", "action": "window", "editor": "3d"}), "editor must be one of pcb, sch"),
            (shim.request_text({"id": "x", "action": "set", "key": "Net(SW).volts", "value": "13"}), "expect must be a non-empty string"),
            (shim.request_text({"id": "x", "action": "remove", "key": ""}), "key must be a non-empty string; expect must be a non-empty string"),
            (shim.request_text({"id": "x", "action": "add", "statement": "Net", "positionals": "SW", "source": "s", "expect": "e"}), "positionals must be a list of strings"),
            (shim.request_text({"id": "x", "action": "select", "key": "Net(SW)", "tab": "physics"}), "tab must be one of requirements, findings, activity"),
        ):
            got, said = shim.read_request(text, "file-9")
            self.assertTrue(said and said.startswith(why), (text, said))
        self.assertEqual(shim.read_request('{"action": "check"}', "file-9")[0], {"id": "file-9"})
        self.assertNotIn("answer", shim.ACCEPTS, "an owner's answer to a question never comes from a request file")

    def test_an_answer_names_its_state(self):
        self.assertEqual(shim.response_doc("a-1", "awaiting_owner", "Remove Net(EN) waits for the owner", [], 12),
                         {"id": "a-1", "state": "awaiting_owner", "said": "Remove Net(EN) waits for the owner", "facts": [], "state_seq": 12})
        with self.assertRaises(AssertionError):
            shim.response_doc("a-1", "maybe", "")


class TheJumps(unittest.TestCase):
    def test_a_row_jumps_to_its_pads_else_its_parts_else_its_copper(self):
        pads = [{"ref": REFS.get(p["item"]["parent"]["value"]), "number": p["item"].get("number", ""), "uuid": p["item"]["id"]["value"]} for p in fixture("pads")]
        footprints = [{"ref": r, "uuid": u} for u, r in REFS.items()]
        u1_2 = [p["uuid"] for p in pads if (p["ref"], p["number"]) == ("U1", "2")]
        l1_1 = [p["uuid"] for p in pads if (p["ref"], p["number"]) == ("L1", "1")]
        self.assertEqual(sorted(shim.board_focus({"pads": ["U1.2", "L1.1"], "parts": ["U1", "L1"], "nets": ["SW"]}, pads, footprints, [])), sorted(u1_2 + l1_1))
        self.assertEqual(len(u1_2 + l1_1), 2)
        self.assertEqual(shim.board_focus({"pads": [], "parts": ["L1"], "nets": []}, pads, footprints, []), [u for u, r in REFS.items() if r == "L1"])
        self.assertEqual(shim.board_focus({"pads": [], "parts": [], "nets": ["SW"]}, pads, footprints, ["t1", "t2"]), ["t1", "t2"])

    def test_a_row_jumps_to_one_sheet(self):
        u1 = [s for s in fixture("symbols") if shim.reference(s["item"]["reference_field"]) == "U1"][0]["item"]
        pins = {p["item"]["number"]: p["item"]["id"]["value"] for p in u1["definition"]["items"] if p["item"]["@type"].endswith("SchematicPin")}
        symbols = [{"ref": "U1", "uuid": u1["id"]["value"], "path": shim.sheet_key(u1["path"]), "pins": pins}]
        path, kiids = shim.sheet_focus({"pads": ["U1.2"], "parts": ["U1"], "nets": ["SW"]}, fixture("netlist"), symbols)
        self.assertEqual((path, kiids), (shim.sheet_key(u1["path"]), [pins["2"]]))
        self.assertEqual(shim.sheet_focus({"pads": [], "parts": ["U1"], "nets": []}, fixture("netlist"), symbols)[1], [u1["id"]["value"]])
        sw = [n for n in fixture("netlist")["nets"] if n["name"] == "SW"][0]
        self.assertEqual(shim.sheet_focus({"pads": [], "parts": [], "nets": ["SW"]}, fixture("netlist"), [])[1], [i["value"] for i in sw["sheets"][0]["items"]])
        self.assertEqual(shim.sheet_focus({"pads": [], "parts": [], "nets": ["NONE"]}, fixture("netlist"), []), (None, []))
        two = {"nets": [{"name": "X", "sheets": [{"path": {"path": [{"value": "a"}]}, "items": [{"value": "1"}]}, {"path": {"path": [{"value": "b"}]}, "items": [{"value": "2"}, {"value": "3"}]}]}]}
        self.assertEqual(shim.sheet_focus({"nets": ["X"]}, two, []), (("b",), ["2", "3"]))

if __name__ == "__main__":
    unittest.main()

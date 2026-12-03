# SPDX-License-Identifier: GPL-3.0-or-later
"""`shim.py`'s decisions (§34.11.1 P1 item 4), on what the pinned KiCad and pcbc answered for buck kicad-r1
(`fixtures/`, `record.py`) and on hand-made values. Every expected value was read off the fixture by hand or written
from the design's text (§34.5, §34.6), never taken from shim itself."""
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
        self.assertEqual(
            shim.verify_live("/b/pcbc", "/p/buck", "buck"),
            ["/b/pcbc", "verify", "/p/buck", "--board", ".pcbc/live/buck.kicad_pcb", "--fast", "--record-dir", ".pcbc/verify/live", "--json"],
        )
        self.assertEqual(shim.full_check("/b/pcbc", "/p/buck"), ["/b/pcbc", "verify", "/p/buck", "--record-dir", ".pcbc/verify/live", "--json"])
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


class TheRows(unittest.TestCase):
    def test_one_row_per_open_item_of_the_record(self):
        rows = shim.pcbc_rows(fixture("verify_live"))
        self.assertEqual(len(rows), 21)
        sw = rows[17]
        self.assertEqual((sw["who"], sw["severity"], sw["code"]), ("pcbc", "fail", "Path(SW:U1.SW>L1.1) current"))
        self.assertEqual(sw["measure"], "0.5 mm against 0.781437 mm")
        self.assertTrue(sw["source"].startswith("SPEC-buck item 7 (line 46)"))
        self.assertEqual(sw["jump"], ["4b45e822-76ff-4cf4-8b32-7f3ae30630c4"])
        self.assertEqual(sw["physics"], "buck_reqs.star:47")
        rating = rows[0]
        self.assertEqual((rating["code"], rating["severity"], rating["jump"], rating["physics"]), ("part.rating_volts", "error", [], "buck.kicad_sch"))
        self.assertTrue(rating["source"].startswith("TI TPS54202 SLVSD26C"))
        loop = rows[18]
        self.assertEqual(len(loop["jump"]), 3)
        self.assertEqual(loop["where"], "Footprint L1 pad 2, Footprint C_OUT1 pad 1, Footprint J_OUT pad 1")

    def test_one_row_per_kicad_marker_not_excluded(self):
        result = fixture("drc_result")
        rows = shim.kicad_rows(result)
        self.assertEqual(len(rows), 58)
        angles = [r for r in rows if (r["source"] or "").startswith("pcbc track angles")]
        self.assertEqual(len(angles), 1)
        self.assertEqual((angles[0]["code"], angles[0]["severity"], angles[0]["jump"]), ("assertion_failure", "error", ["9e2e8fc3-5006-4ea8-816a-66b822f7f3cb"]))
        canary = [r for r in rows if (r["source"] or "").startswith("pcbc canary:")]
        self.assertEqual([r["severity"] for r in canary], ["warning"])
        self.assertTrue(canary[0]["source"].endswith("[physics 54a93ad6f1e4]"))
        codes = {r["code"] for r in rows}
        self.assertEqual(codes, {"assertion_failure", "silk_over_copper", "lib_footprint_issues"})
        excluded = {"violations": [dict(result["violations"][0], excluded=True)] + result["violations"][1:3]}
        self.assertEqual(len(shim.kicad_rows(excluded)), 2)

    def test_a_drc_kicad_will_not_run_says_why(self):
        """KiCad's own words at the pin: `checkForBusy` (api_handler_editor.cpp:223-228) and the task scheduler's refusal
        of `StartDrcTask` (api_handler_pcb_tasks.cpp:598-604), both AS_BUSY; a DRC the owner already runs is not a
        refusal but the task ending TS_FAILED (api_handler_pcb_tasks.cpp:234-238)."""
        self.assertEqual(shim.drc_not_run("AS_BUSY", "KiCad is busy and cannot respond to API requests right now"), "KiCad DRC not run: finish the route")
        self.assertEqual(shim.drc_not_run("AS_BUSY", "another task is already running"), "KiCad DRC not run: KiCad is running another task")
        self.assertEqual(shim.drc_not_run("AS_UNHANDLED", "no handler"), "KiCad DRC not run: AS_UNHANDLED no handler")
        self.assertEqual(shim.drc_failed("TS_FAILED", "another DRC run is already in progress"), "KiCad DRC not run: a DRC is already running")
        self.assertEqual(shim.drc_failed("TS_FAILED", "DRC tool is not available"), "KiCad DRC did not complete: TS_FAILED DRC tool is not available")
        self.assertEqual(shim.drc_failed("TS_RUNNING", "still running after 300 s"), "KiCad DRC did not complete: TS_RUNNING still running after 300 s")

    def test_a_board_with_exclusions_gets_no_drc_task_and_is_told_why(self):
        """The DRC task keeps only the exclusions whose violation it reports again (§34.1), so Verify physics does not
        start it on a board that holds any, and says so in words that count them."""
        self.assertEqual(shim.drc_exclusions_held(1), "KiCad DRC not run: the board holds 1 DRC exclusion, and KiCad's DRC task would drop each one whose violation it does not report again; run DRC from Inspect > Design Rules Checker")
        self.assertIn("holds 2 DRC exclusions,", shim.drc_exclusions_held(2))

    def test_a_refusal_is_never_success(self):
        self.assertEqual(shim.refusal("FocusOnItems", "AS_BUSY", ""), "KiCad is busy (finish the route or the dialog): FocusOnItems was not done")
        self.assertEqual(
            shim.refusal("SetNetClassAssignments", "AS_BAD_REQUEST", "the requested project buck is not open"),
            "KiCad refused SetNetClassAssignments: AS_BAD_REQUEST the requested project buck is not open",
        )

    def test_the_summary_line(self):
        self.assertEqual(shim.summary(fixture("verify_live")), "failed (fast): 10 requirement(s), 6 pass, 4 fail, 6 not checked; 18 error(s), 59 warning(s)")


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
        self.assertEqual(listed[2], "pattern ^OLD$ removed")
        self.assertTrue(listed[3].startswith("not pushed: net class pcbc:OLD is no longer compiled"))
        self.assertEqual(shim.sync_list({"lines": [], "kept": []}, "buck"), [])
        # With nothing to change nothing is asked, so the notes alone are listed, and no warning.
        self.assertEqual(shim.sync_list({"lines": [], "kept": ["x"]}, "buck"), ["not pushed: x"])

    def test_the_apply_list_opens_with_what_discard_changes_does_not_take_back(self):
        """Bug 3 of the GUI pass (§37.19): KiCad saves the project's settings as the PCB editor closes, Discard
        Changes included, so the owner reads that before Apply, at the top of the list, with the file named."""
        listed = shim.sync_list({"lines": ["pattern ^SW$ -> pcbc:SW"], "kept": []}, "MaD_Edge")
        self.assertEqual(listed, [
            "Ctrl+Z does not undo these changes, and closing without saving does not discard them: KiCad writes them to "
            "MaD_Edge.kicad_pro at its next save, or as the PCB editor closes, Discard Changes included.",
            "",
            "pattern ^SW$ -> pcbc:SW",
        ])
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


class ThePhysicsRows(unittest.TestCase):
    def setUp(self):
        self.show = fixture("show")
        self.rows = {r["id"]: r for r in shim.physics_rows(self.show, {("Net", "kind"), ("Rail", "nominal"), ("Rail", "tol_pct")})}

    def test_a_row_per_statement_with_its_fields_values_and_sources(self):
        self.assertEqual(list(self.rows), ["Board", "Ground(GND)", "Rail(VIN)", "Rail(5V)", "Net(SW)", "Net(FB)", "Net(BOOT)", "Net(EN)", "Path(SW:U1.SW>L1.1)", "Path(5V:L1.2>C_OUT1.1>J_OUT.1)", "Path(5V:C_OUT1.1>R_FB_TOP.1)", "Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN)", "Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)", "Under(U1)"])
        sw = {f["name"]: f for f in self.rows["Net(SW)"]["fields"]}
        self.assertEqual((sw["kind"]["value"], sw["kind"]["state"], sw["kind"]["source_from"]), ('"switch"', "set", "statement"))
        self.assertTrue(sw["kind"]["gap"] and not sw["kind"]["cite"])
        self.assertEqual((sw["volts"]["value"], sw["volts"]["source_from"]), ("12", "own"))
        self.assertTrue(sw["volts"]["source"].startswith("a synchronous buck's switch node stands at its input"))
        self.assertTrue(sw["volts"]["cite"] and not sw["volts"]["gap"])
        self.assertEqual(sw["rise_ps"]["state"], "absent")
        self.assertEqual(self.rows["Net(SW)"]["at"], "buck.physics.star:16")

    def test_a_row_carries_the_facts_no_field_shows(self):
        """Check's facts on A.2 by its line (the recorded show): SW is a switch net naming no input, FB an analog net
        with no noise budget; Rail(VIN)'s rail.partial is shown on its owed fields, not again on the row."""
        sw = self.rows["Net(SW)"]["facts"]
        self.assertEqual(len(sw), 1)
        self.assertTrue(sw[0]["line"].startswith("switch.no_input (warning) at buck.physics.star:16: "), sw)
        self.assertFalse(sw[0]["error"])
        self.assertTrue(self.rows["Net(FB)"]["facts"][0]["line"].startswith("analog.no_noise (warning) at buck.physics.star:24: "))
        self.assertEqual(self.rows["Rail(VIN)"]["facts"], [])
        self.assertEqual({f["state"] for f in self.rows["Rail(VIN)"]["fields"] if f["name"] in ("ripple_mv", "transient_mv", "step_a")}, {"owed"})
        unbound = shim.physics_rows({"statements": [{**self.show["statements"][4], "facts": [{"code": "spec.unknown_net", "severity": "error", "message": "no net NOPE", "at": {"file": "buck.physics.star", "line": 75, "col": 1}}]}]}, set())
        self.assertEqual(unbound[0]["facts"], [{"line": "spec.unknown_net (error) at buck.physics.star:75: no net NOPE", "error": True}])

    def test_a_row_carries_its_verdicts_live_or_saved(self):
        path = self.rows["Path(SW:U1.SW>L1.1)"]
        self.assertEqual(path["verdict_state"], "live")
        self.assertTrue(path["verdict"].endswith("(live fast)"), path["verdict"])
        self.assertIn("current fail", path["verdict"])
        self.assertEqual(path["names"], {"nets": ["SW"], "pads": ["U1.2", "L1.1"], "parts": ["U1", "L1"]})
        stale = shim.physics_rows({"statements": [{**self.show["statements"][8], "verdicts": {**self.show["statements"][8]["verdicts"], "stale": True}}]}, set())
        self.assertEqual(stale[0]["verdict_state"], "stale")

    def test_a_field_line(self):
        sw = {f["name"]: f for f in self.rows["Net(SW)"]["fields"]}
        self.assertEqual(shim.field_line(sw["rise_ps"])[0], "rise_ps =  (absent)")
        rail = {f["name"]: f for f in self.rows["Rail(VIN)"]["fields"]}
        self.assertEqual(shim.field_line(rail["tol_pct"])[0], "tol_pct = 0")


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
        self.assertEqual(shim.banners(show, "pcb", {}), [("The physics file has an error: load.syntax (error) at buck.physics.star:75: Parse error: unexpected new line", None)])

    def test_another_kicad_build_is_said(self):
        self.assertIsNone(shim.kicad_build("/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"))
        self.assertIsNone(shim.kicad_build(None))
        self.assertEqual(shim.kicad_build("/Applications/KiCad 10/KiCad.app/Contents/MacOS/kicad-cli"), (
            "KiCad runs from another build (/Applications/KiCad 10/KiCad.app/Contents/MacOS/kicad-cli); pcbc reads the circuit with /Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli", None))

    def test_the_banners(self):
        show = {"kicad_rules": {"state": "stale"}, "circuit": {"record": "changed"}, "scope": {"absent": {"nets": ["NEW"], "pads": [], "parts": []}}, "verdicts": {"stale": True, "record": "live", "mode": "fast"}}
        self.assertEqual(shim.banners(show, "sch", {"sheet": True, "board": False}), [
            ("KiCad's rules are stale: Sync rules", "sync"),
            ("The circuit changed: Accept", "accept"),
            ("unsaved schematic change: NEW not in the saved sheet", None),
            ("unsaved edits (sheet): pcbc reads the saved files", None),
            ("the verdicts (live fast) judged another physics file: Verify physics", "verify"),
        ])
        self.assertEqual(shim.banners({"kicad_rules": {"state": "absent"}, "scope": {"absent": {"nets": ["NEW"]}}}, "pcb", {"board": True}), [
            ("KiCad has no pcbc rules yet", "sync"),
            ("not in the saved sheet's circuit: NEW", None),
            ("unsaved edits (board): pcbc reads the saved files", None),
        ])
        self.assertEqual(shim.banners({"kicad_rules": {"state": "current"}, "circuit": {"record": "equal"}}, "pcb", {}), [])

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
        self.assertEqual(shim.scope_line(shim.empty_scope()), "Scope: the whole physics file (nothing selected). A Path's pads come by shift-click or Pick in order.")
        self.assertEqual(shim.scope_line({**shim.empty_scope(), "nets": ["SW"], "pads": [["U1", "2"]]}), "Scope: nets SW; pads U1:2. A Path's pads come by shift-click or Pick in order.")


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
    def test_a_request_reads_back_as_written(self):
        scope = {**shim.empty_scope(), "nets": ["SW"], "notes": ["n"]}
        self.assertEqual(shim.read_request(shim.request_text("window", "sch", scope)), {"action": "window", "editor": "sch", "scope": scope})
        for bad in ("", "[]", '{"action": "run", "editor": "pcb"}', '{"action": "verify", "editor": "3d"}'):
            self.assertIsNone(shim.read_request(bad), bad)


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

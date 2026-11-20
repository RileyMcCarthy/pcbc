# SPDX-License-Identifier: GPL-3.0-or-later
"""`shim.py`'s decisions (§34.11.1 P1 item 4), on what the pinned KiCad and pcbc answered for buck kicad-r1
(`fixtures/`, `record.py`) and on hand-made values. Every expected value was read off the fixture by hand or written
from the design's text (§34.5, §34.6), never taken from shim itself."""
import json
import os
import sys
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
        listed = shim.sync_list(plan)
        self.assertEqual(listed[0], "pattern ^OLD$ removed")
        self.assertTrue(listed[1].startswith("not pushed: net class pcbc:OLD is no longer compiled"))
        self.assertEqual(listed[-1], shim.APPLY_WARNING)
        self.assertEqual(shim.sync_list({"lines": [], "kept": []}), [])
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


if __name__ == "__main__":
    unittest.main()

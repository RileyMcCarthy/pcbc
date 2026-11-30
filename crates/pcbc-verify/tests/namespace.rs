//! What compile writes into the owner's project and what it tells KiCad (§34.4.2, §34.5): the `.kicad_pro` namespace
//! on a project shaped as the owner's are (his classes and patterns, exclusions, severities and minimums), the canary
//! and its counts, and an `Under` region's rule area on the board.

mod common;

use common::*;
use pcbc_kicad::project::Project;
use pcbc_verify::project::{namespace, same};
use serde_json::{json, Value};

/// An owner's project as MaD_Edge.kicad_pro has it (§34.5): `Default` and a `Power` class at priority 0, his patterns
/// (the bare net names `SW` and `5V` among them), a DRC and an ERC exclusion, his minimums (min_clearance 0, the five
/// compile does not own), and a few severities: one laxer than pcbc's (`copper_sliver` a warning), one stricter
/// (`lib_footprint_issues` a warning, which pcbc ignores), `isolated_copper` ignored where pcbc reports it.
fn owners_project() -> Value {
    json!({
        "board": { "design_settings": {
            "drc_exclusions": ["clearance|1000|2000|00000000-0000-4000-8000-000000000001|00000000-0000-4000-8000-000000000002"],
            "rule_severities": { "clearance": "error", "copper_sliver": "warning", "isolated_copper": "ignore", "lib_footprint_issues": "warning" },
            "rules": {
                "max_error": 0.005, "min_clearance": 0.0, "min_connection": 0.0, "min_copper_edge_clearance": 0.0,
                "min_groove_width": 0.0, "min_hole_clearance": 0.25, "min_hole_to_hole": 0.25, "min_microvia_diameter": 0.2,
                "min_microvia_drill": 0.1, "min_resolved_spokes": 2, "min_silk_clearance": 0.0, "min_text_height": 0.8,
                "min_text_thickness": 0.08, "min_through_hole_diameter": 0.3, "min_track_width": 0.2,
                "min_via_annular_width": 0.05, "min_via_diameter": 0.4
            }
        } },
        "erc": { "erc_exclusions": [["pin_not_connected|1|2|00000000-0000-4000-8000-000000000003", ""]], "rule_severities": { "pin_not_connected": "warning" } },
        "meta": { "filename": "buck.kicad_pro", "version": 3 },
        "net_settings": {
            "classes": [
                { "name": "Default", "priority": 2147483647, "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.8, "via_drill": 0.4 },
                { "name": "Power", "priority": 0, "clearance": 0.2, "track_width": 0.5, "via_diameter": 1.2, "via_drill": 0.6 }
            ],
            "netclass_assignments": null,
            "netclass_patterns": [
                { "netclass": "Power", "pattern": "SW" },
                { "netclass": "Power", "pattern": "5V" },
                { "netclass": "Power", "pattern": "/MaD_Edge_Sheet2/GND_IO" }
            ]
        }
    })
}

/// Every leaf of a JSON value by its path, for a value-equal comparison of what compile must not touch.
fn at<'a>(v: &'a Value, pointer: &str) -> &'a Value {
    v.pointer(pointer).unwrap_or(&Value::Null)
}

/// Acceptance R 8 and 11 on a project shaped as the owner's: compile writes only `pcbc:*` classes (priority one below
/// his least, a track width and no other rule field) and their patterns (`^SW$`, never his `SW`), and raises the eight
/// minimums and the 25 severities he holds laxer than the policy (the minimums from the corpus profile's numbers by
/// hand; the severities: the 24 checks the policy makes errors where the pin is milder, which he leaves at the pin's
/// default or sets a warning, and `isolated_copper`, which he ignores and the policy reports at the pin's warning);
/// his classes, patterns, exclusions, ERC settings, stricter severities and the five minimums compile does not own are
/// value-equal to before; every change is a listed write, and a second run writes nothing.
#[test]
fn compile_writes_only_its_namespace_into_an_owners_project() {
    let spec = spec("buck", "kicad-r2");
    let before = owners_project();
    let text = serde_json::to_string_pretty(&before).unwrap();
    let (after_text, writes, ns) = namespace(&text, &spec.design, &spec.numbers).unwrap();
    let after: Value = serde_json::from_str(&after_text).unwrap();
    for p in [
        "/net_settings/classes/0",
        "/net_settings/classes/1",
        "/net_settings/netclass_patterns/0",
        "/net_settings/netclass_patterns/1",
        "/net_settings/netclass_patterns/2",
        "/net_settings/netclass_assignments",
        "/board/design_settings/drc_exclusions",
        "/erc",
        "/board/design_settings/rule_severities/clearance",
        "/board/design_settings/rule_severities/lib_footprint_issues",
        "/board/design_settings/rules/min_connection",
        "/board/design_settings/rules/min_groove_width",
        "/board/design_settings/rules/min_microvia_diameter",
        "/board/design_settings/rules/min_microvia_drill",
        "/board/design_settings/rules/min_resolved_spokes",
        "/board/design_settings/rules/max_error",
        "/board/design_settings/rules/min_track_width",
        "/board/design_settings/rules/min_hole_clearance",
        "/board/design_settings/rules/min_through_hole_diameter",
    ] {
        assert!(same(at(&before, p), at(&after, p)), "{p}: {} -> {}", at(&before, p), at(&after, p));
    }
    let raised: Vec<(&str, f64, f64)> = vec![
        ("min_clearance", 0.0, 0.127),
        ("min_copper_edge_clearance", 0.0, 0.3),
        ("min_hole_to_hole", 0.25, 0.5),
        ("min_silk_clearance", 0.0, 0.15),
        ("min_text_height", 0.8, 1.0),
        ("min_text_thickness", 0.08, 0.15),
        ("min_via_annular_width", 0.05, 0.1),
        ("min_via_diameter", 0.4, 0.5),
    ];
    for (k, old, new) in &raised {
        let key = format!("/board/design_settings/rules/{k}");
        let w = writes.iter().find(|w| w.key == key).unwrap_or_else(|| panic!("{key} not written"));
        assert_eq!((w.old.as_ref().and_then(Value::as_f64), w.new.as_ref().and_then(Value::as_f64)), (Some(*old), Some(*new)), "{key}");
        assert!(same(at(&after, &key), &json!(new)));
    }
    let severities: Vec<&str> = writes.iter().filter_map(|w| w.key.strip_prefix("/board/design_settings/rule_severities/")).collect();
    assert_eq!(severities.len(), 25, "{severities:?}");
    assert!(severities.contains(&"copper_sliver") && severities.contains(&"isolated_copper") && severities.contains(&"text_height"));
    assert_eq!(at(&after, "/board/design_settings/rule_severities/isolated_copper"), "warning");
    // The classes: his two as they were, then one pcbc class per net with a compiled width.
    let classes = at(&after, "/net_settings/classes").as_array().unwrap();
    let nets: Vec<String> = spec.numbers.links.iter().filter(|l| l.widths.values().any(|w| w.min.is_some())).map(|l| l.net.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    assert!(nets.contains(&"SW".to_string()), "{nets:?}");
    assert_eq!(classes.len(), 2 + nets.len());
    for (c, net) in classes[2..].iter().zip(&nets) {
        assert_eq!(c["name"], format!("pcbc:{net}"));
        assert_eq!(c["priority"], -1, "one below his least, Power's 0");
        let mut keys: Vec<&str> = c.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["name", "pcb_color", "priority", "schematic_color", "track_width", "tuning_profile"]);
    }
    let patterns = at(&after, "/net_settings/netclass_patterns").as_array().unwrap();
    assert!(patterns.contains(&json!({ "netclass": "pcbc:SW", "pattern": "^SW$" })), "{patterns:?}");
    assert_eq!(patterns.iter().filter(|p| p["pattern"] == "SW").map(|p| p["netclass"].clone()).collect::<Vec<_>>(), [json!("Power")]);
    let class_writes = writes.iter().filter(|w| w.key.starts_with("/net_settings/")).count();
    assert_eq!(class_writes, 2 * nets.len());
    assert_eq!(writes.len(), raised.len() + 25 + 2 * nets.len(), "every change is a listed write");
    // The namespace is stated whole, not as the writes: the project's pcbc classes and patterns, every floor raised.
    assert_eq!(ns.classes, classes[2..].to_vec());
    let ours: Vec<Value> = patterns.iter().filter(|p| p["netclass"].as_str().unwrap().starts_with("pcbc:")).cloned().collect();
    assert_eq!(ns.patterns, ours);
    assert_eq!(ns.minimums.len(), 11);
    for (k, _, new) in &raised {
        assert!(same(&ns.minimums[*k], &json!(new)), "{k}");
    }
    for k in &severities {
        assert_eq!(Some(&Value::from(ns.severities[*k].as_str())), at(&after, &format!("/board/design_settings/rule_severities/{k}")).as_str().map(Value::from).as_ref(), "{k}");
    }
    // With the project holding all of it there is no write, and the namespace is the same: what Sync holds an open
    // project to does not depend on what the file already holds.
    let (again, none, ns_again) = namespace(&after_text, &spec.design, &spec.numbers).unwrap();
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(ns_again, ns);
    assert_eq!(again, after_text);
    // With no write the text is the project's own, byte for byte.
    let (same_text, _, _) = namespace(&after_text, &spec.design, &spec.numbers).unwrap();
    assert_eq!(same_text.as_bytes(), after_text.as_bytes());
    let _ = Project::parse(&after_text).unwrap();
}

/// An owner pattern already `^SW$` moves pcbc's to `^(SW)$`; a stale pcbc class, its net no longer carrying a width,
/// is removed with its pattern, each a listed write.
#[test]
fn pcbc_patterns_never_take_an_owners_text_and_stale_classes_go() {
    let spec = spec("buck", "kicad-r2");
    let mut p = owners_project();
    p["net_settings"]["netclass_patterns"].as_array_mut().unwrap().push(json!({ "netclass": "Power", "pattern": "^SW$" }));
    p["net_settings"]["classes"].as_array_mut().unwrap().push(json!({ "name": "pcbc:OLD", "priority": -1, "track_width": 1.0 }));
    p["net_settings"]["netclass_patterns"].as_array_mut().unwrap().push(json!({ "netclass": "pcbc:OLD", "pattern": "^OLD$" }));
    let (text, writes, _) = namespace(&serde_json::to_string(&p).unwrap(), &spec.design, &spec.numbers).unwrap();
    let after: Value = serde_json::from_str(&text).unwrap();
    let patterns = at(&after, "/net_settings/netclass_patterns").as_array().unwrap();
    assert!(patterns.contains(&json!({ "netclass": "pcbc:SW", "pattern": "^(SW)$" })), "{patterns:?}");
    assert!(patterns.contains(&json!({ "netclass": "Power", "pattern": "^SW$" })));
    assert!(!patterns.iter().any(|x| x["netclass"] == "pcbc:OLD"));
    assert!(!at(&after, "/net_settings/classes").as_array().unwrap().iter().any(|c| c["name"] == "pcbc:OLD"));
    for key in ["/net_settings/classes[pcbc:OLD]", "/net_settings/netclass_patterns[^OLD$]"] {
        let w = writes.iter().find(|w| w.key == key).unwrap_or_else(|| panic!("{key}"));
        assert!(w.old.is_some() && w.new.is_none(), "{key}");
    }
}

/// A rule area keeping out tracks, vias, pads and copper pour on both copper layers, as KiCad saves one.
fn rule_area(name: &str, corners: &[(f64, f64)], pads: &str) -> String {
    let pts: Vec<String> = corners.iter().map(|(x, y)| format!("(xy {x} {y})")).collect();
    format!(
        "\t(zone\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(uuid \"0e0e0e0e-0000-4000-8000-0000000000a1\")\n\t\t(name \"{name}\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias not_allowed)\n\t\t\t(pads {pads})\n\t\t\t(copperpour not_allowed)\n\t\t\t(footprints allowed)\n\t\t)\n\t\t(placement\n\t\t\t(enabled no)\n\t\t\t(sheetname \"\")\n\t\t)\n\t\t(fill\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t\t(island_removal_mode 0)\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t{}\n\t\t\t)\n\t\t)\n\t)\n",
        pts.join(" ")
    )
}

/// c3_usb kicad-r1's board with `extra` inserted before its closing parenthesis and U1 at `u1`.
fn c3_board(extra: &str, u1: &str) -> pcbc_kicad::KicadBoard {
    let text = std::fs::read_to_string(corpus("c3_usb", "kicad-r1").join("c3_usb.kicad_pcb")).unwrap();
    let text = text.replacen("\t\t(at 112.5 91)\n\t\t(property \"Reference\" \"U1\"", &format!("\t\t(at {u1})\n\t\t(property \"Reference\" \"U1\""), 1);
    let close = text.trim_end().len() - 1;
    let at = text[..close].rfind('\n').unwrap() + 1;
    read_board(&format!("{}{extra}{}", &text[..at], &text[at..]))
}

/// The antenna region of U1 (the gate's `Under("U1", region = [(-6.6, -11), (6.6, -11), (6.6, -5.6), (-6.6, -5.6)])`) on
/// c3_usb kicad-r1, where U1 stands unrotated on the front at (112.5, 91): the corners (105.9, 80), (119.1, 80),
/// (119.1, 85.4), (105.9, 85.4), by hand.
const AT_POSE: [(f64, f64); 4] = [(105.9, 80.0), (119.1, 80.0), (119.1, 85.4), (105.9, 85.4)];

/// Acceptance R 10: the Under region with its area drawn at the pose is counted in the canary and gives no
/// `under.area`; with no area, with the part moved 1 mm, with an area that lets pads in, and with an area 1 mm or
/// 0.01 mm off (KiCad would pass copper in the band verify fails), the canary names U1 not drawn and `under.area` gives
/// the corners to draw. The canary names part proving, ratings and circuit needs. On
/// c3_usb's gate file the 16 requirements are 2 Rails (clearance and an IR-drop tolerance KiCad does not check), 7
/// Nets (clearance alone), the Pair, 4 Paths, the Thermal and the Under: KiCad checks the 7 Nets, and the Under once
/// its area is drawn.
#[test]
fn the_canary_counts_an_under_region_only_with_its_area_at_the_pose() {
    let spec = spec("c3_usb", "kicad-r1");
    let canary = |k: &pcbc_kicad::KicadBoard| pcbc_verify::canary::Canary::of(&spec, &pcbc_verify::under::areas(&spec.design, k));
    let drawn = c3_board(&rule_area("pcbc Under U1", &AT_POSE, "not_allowed"), "112.5 91");
    let c = canary(&drawn);
    assert_eq!((c.requirements, c.checked, c.gaps, c.not_drawn.clone()), (16, 8, 0, vec![]));
    assert!(pcbc_verify::under::area_facts(&pcbc_verify::under::areas(&spec.design, &drawn)).is_empty());
    assert!(c.name().contains("part proving, ratings and circuit needs, are judged only by Verify physics"));
    let moved_area: Vec<(f64, f64)> = AT_POSE.iter().map(|(x, y)| (x + 1.0, *y)).collect();
    let near_area: Vec<(f64, f64)> = AT_POSE.iter().map(|(x, y)| (x + 0.01, *y)).collect();
    for (case, k) in [
        ("no area", c3_board("", "112.5 91")),
        ("the part moved 1 mm", c3_board(&rule_area("pcbc Under U1", &AT_POSE, "not_allowed"), "113.5 91")),
        ("an area that lets pads in", c3_board(&rule_area("pcbc Under U1", &AT_POSE, "allowed"), "112.5 91")),
        ("an area 1 mm off", c3_board(&rule_area("pcbc Under U1", &moved_area, "not_allowed"), "112.5 91")),
        ("an area 0.01 mm off", c3_board(&rule_area("pcbc Under U1", &near_area, "not_allowed"), "112.5 91")),
    ] {
        let c = canary(&k);
        assert_eq!((c.checked, c.not_drawn.clone()), (7, vec!["U1".to_string()]), "{case}");
        assert!(c.name().contains("(0 are GAP; Under not drawn: U1); 9, and part proving"), "{case}: {}", c.name());
        let f = pcbc_verify::under::area_facts(&pcbc_verify::under::areas(&spec.design, &k));
        assert_eq!(f.len(), 1, "{case}");
        assert_eq!((f[0].code.as_str(), f[0].is_error()), ("under.area", false));
        let want = if case == "the part moved 1 mm" { "(106.9, 80), (120.1, 80), (120.1, 85.4), (106.9, 85.4)" } else { "(105.9, 80), (119.1, 80), (119.1, 85.4), (105.9, 85.4)" };
        assert!(f[0].message.contains(want), "{case}: {}", f[0].message);
    }
}

/// The physics closures of the two gate files on the corpus, recomputed outside pcbc
/// (`verify-scratch/physics-build/r-fix/closure/recompute.py`: each file's sha-256 from its own bytes, 49 of the 129
/// names; the 80 directory listings and models from the read log; sha-256 over the name-ordered lines).
const BUCK_CLOSURE: &str = "79a84e220dcb";
const C3_CLOSURE: &str = "4772e9232306";

/// Acceptance R 5: each canary as KiCad prints it, its counts by hand. buck's gate file states 10 requirements: 2
/// Rails (each with an IR-drop tolerance, not KiCad's), Net(SW) (with a span, not KiCad's), Net(BOOT) (a clearance
/// alone, derived), 4 Paths (topology and current), the Loop and the body-form Under (no rule area holds it): KiCad
/// checks BOOT alone. c3_usb's: 8 of 16 with the antenna area drawn (the counts of
/// `the_canary_counts_an_under_region_only_with_its_area_at_the_pose`).
#[test]
fn the_canary_states_its_counts_and_the_closure() {
    let k = |board: &str| read_board(&std::fs::read_to_string(corpus(board, "kicad-r1").join(format!("{board}.kicad_pcb"))).unwrap());
    let buck = spec("buck", "kicad-r1");
    let name = pcbc_verify::canary::Canary::of(&buck, &pcbc_verify::under::areas(&buck.design, &k("buck"))).name();
    assert_eq!(
        name,
        format!("pcbc canary: KiCad checks 1 of 10 physics requirements here (0 are GAP); 9, and part proving, ratings and circuit needs, are judged only by Verify physics [physics {BUCK_CLOSURE}]")
    );
    let c3 = spec("c3_usb", "kicad-r1");
    let drawn = c3_board(&rule_area("pcbc Under U1", &AT_POSE, "not_allowed"), "112.5 91");
    assert_eq!(
        pcbc_verify::canary::Canary::of(&c3, &pcbc_verify::under::areas(&c3.design, &drawn)).name(),
        format!("pcbc canary: KiCad checks 8 of 16 physics requirements here (0 are GAP); 8, and part proving, ratings and circuit needs, are judged only by Verify physics [physics {C3_CLOSURE}]")
    );
}

/// Acceptance R 5: the canary carries the physics closure's first 12 digits, and a byte added to one file of the
/// closure (a comment in the part library's ESP32 entry) changes them; the counts stay.
#[test]
fn the_canary_changes_when_the_closure_does() {
    let ws = pcbc_ext::Workspace::new("closure").unwrap();
    let from = root().join("tests/corpus/h2h-2026-11");
    let status = std::process::Command::new("/bin/cp").arg("-R").arg(format!("{}/.", from.display())).arg(ws.path()).status().unwrap();
    assert!(status.success());
    let physics = ws.path().join("c3_usb.gate-h2h-land.physics.star");
    let k = read_board(&std::fs::read_to_string(from.join("c3_usb/kicad-r1/c3_usb.kicad_pcb")).unwrap());
    let canary = || {
        let s = pcbc_verify::load(&circuit("c3_usb", "kicad-r1"), &physics);
        let c = pcbc_verify::canary::Canary::of(&s, &pcbc_verify::under::areas(&s.design, &k));
        (c.clone(), pcbc_check::closure::closure(&s.loaded, &s.library))
    };
    let (a, closure) = canary();
    assert_eq!(a.closure, C3_CLOSURE);
    assert!(closure.files.iter().any(|f| f.ends_with("c3_usb_reqs.star")) && closure.files.iter().any(|f| f.contains("Espressif")), "{:?}", closure.files);
    let entry = std::fs::read_dir(ws.path().join("components/Espressif")).unwrap().next().unwrap().unwrap().path().join("part.star");
    let text = std::fs::read_to_string(&entry).unwrap();
    std::fs::write(&entry, format!("{text}\n# one more line\n")).unwrap();
    let (b, _) = canary();
    assert_ne!(a.closure, b.closure);
    assert_eq!((a.requirements, a.checked, a.gaps), (b.requirements, b.checked, b.gaps));
}

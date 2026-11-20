//! The DRC and ERC severities the arbiter's copy states (§25.9.3). pcbc compiles KiCad's DRC policy: every check is an
//! error except those a pcbc check replaces (ignored), and those KiCad reports that are no defect of the board
//! (reported at KiCad's own default, never counted). ERC is KiCad's electrical policy: pcbc compiles none, so the copy
//! states only the library checks it ignores and leaves every other ERC setting at KiCad's own default.
//!
//! The table holds every DRC check the pinned KiCad (`pcbc_ext::PINNED_KICAD`) has, no more:
//! `every_kicad_check_has_a_severity_and_a_reason` holds its keys to the project file the pin wrote itself for a new
//! board (`tests/fixtures/kicad-default.kicad_pro`, made by `kicad-default.make.py`).

/// One DRC check: KiCad's key, the severity the copy states, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    pub key: &'static str,
    pub severity: &'static str,
    pub reason: &'static str,
}

const fn c(key: &'static str, severity: &'static str, reason: &'static str) -> Check {
    Check { key, severity, reason }
}

const COPPER: &str = "a defect of the copper or its holes that the compiled rules or the fab's minimums name";
const PARTS: &str = "the board's parts disagree with themselves or with the fab (a part the fab cannot place as drawn)";
const PARITY: &str =
    "the sheet and the board, both the model's, disagree about the parts (owner question 15: an error; pcbc does not judge which file is right)";
const SILK: &str = "a fab limit (silk and text minimums, the profile's numbers)";
const NO_DEFECT: &str = "reported at KiCad's default and never counted: copper KiCad leaves or draws that carries no current is no defect of the board";
const TUNING: &str = "ignored: lengths are the compiled rules' Path rules";
const NET_CHAIN: &str = "ignored: a net chain and its limits are KiCad's own, on which pcbc compiles no rule (§34.4.4: a candidate at stage R2); no physics requirement names them";

/// Every DRC check of the pinned KiCad, in key order.
pub const DRC: &[Check] = &[
    c("annular_width", "error", COPPER),
    c(
        "assertion_failure",
        "error",
        "an assertion rule of the compiled rules failed; each states its own severity (the canary a warning, the angle rules errors)",
    ),
    c("clearance", "error", COPPER),
    c("connection_width", "error", COPPER),
    c("copper_edge_clearance", "error", COPPER),
    c("copper_outside_board", "error", COPPER),
    c("copper_sliver", "error", "a sliver of copper the fab cannot etch reliably (a fab limit)"),
    c("courtyards_overlap", "error", PARTS),
    c("creepage", "error", COPPER),
    c("diff_pair_gap_out_of_range", "error", COPPER),
    c("diff_pair_uncoupled_length_too_long", "error", COPPER),
    c("drill_out_of_range", "error", COPPER),
    c("duplicate_footprints", "error", PARTS),
    c("extra_footprint", "error", PARITY),
    c("footprint", "error", PARTS),
    c("footprint_filters_mismatch", "ignore", "ignored: a footprint filter is library metadata, not the board"),
    c(
        "footprint_scaled_with_pads",
        "error",
        "a footprint KiCad scales, whose land is not its part's (pcbc's reader does not read it, docs/rust-architecture.md §34.9)",
    ),
    c(
        "footprint_symbol_field_mismatch",
        "warning",
        "a symbol field the footprint carries otherwise decides no verdict: the BOM takes a part's fields from its entry (§32.3.2), so fast parity's parity.field is a warning, and KiCad's is held to it (§32.7)",
    ),
    c("footprint_symbol_mismatch", "error", PARITY),
    c("footprint_type_mismatch", "error", "the CPL takes a part's SMD or through-hole type from its footprint's attribute"),
    c("hole_aspect_ratio", "error", COPPER),
    c("hole_clearance", "error", COPPER),
    c("hole_to_hole", "error", COPPER),
    c("holes_co_located", "error", COPPER),
    c("invalid_outline", "error", "the board outline does not close, so the fab has no board shape"),
    c("isolated_copper", "warning", NO_DEFECT),
    c("item_on_disabled_layer", "error", COPPER),
    c("items_not_allowed", "error", "an item inside a rule area that prohibits it"),
    c("length_out_of_range", "error", COPPER),
    c("lib_footprint_issues", "ignore", "ignored: part parity (docs/rust-architecture.md §25.4) replaces it, and the run has no library tables"),
    c("lib_footprint_mismatch", "ignore", "ignored: part parity (docs/rust-architecture.md §25.4) replaces it, and the run has no library tables"),
    c("malformed_courtyard", "error", PARTS),
    c("malformed_microvia_stack_span", "error", COPPER),
    c("microvia_crosses_core", "error", COPPER),
    c("microvia_drill_out_of_range", "error", COPPER),
    c("microvia_stack_depth", "error", COPPER),
    c("microvia_stack_not_filled", "error", COPPER),
    c("mirrored_text_on_front_layer", "error", SILK),
    c("missing_courtyard", "error", "a part with no courtyard cannot be held apart from its neighbours"),
    c("missing_footprint", "error", PARITY),
    c("missing_tuning_profile", "ignore", TUNING),
    c("net_chain_return_path", "ignore", NET_CHAIN),
    c("net_chain_stub_length", "ignore", NET_CHAIN),
    c("net_chain_tuning_profiles", "ignore", TUNING),
    c("net_conflict", "error", PARITY),
    c("nonmirrored_text_on_back_layer", "error", SILK),
    c("npth_inside_courtyard", "error", PARTS),
    c("padstack", "error", PARTS),
    c("pth_inside_courtyard", "error", PARTS),
    c("shorting_items", "error", COPPER),
    c("silk_edge_clearance", "error", SILK),
    c("silk_over_copper", "error", SILK),
    c("silk_overlap", "error", SILK),
    c("skew_out_of_range", "error", COPPER),
    c("solder_mask_bridge", "error", "a mask dam narrower than the fab makes (a fab limit)"),
    c("starved_thermal", "error", COPPER),
    c("text_height", "error", SILK),
    c("text_on_edge_cuts", "error", "text on the board's edge is cut by the router"),
    c("text_thickness", "error", SILK),
    c("through_hole_pad_without_hole", "error", PARTS),
    c("too_many_vias", "error", COPPER),
    c("track_angle", "error", COPPER),
    c("track_dangling", "warning", NO_DEFECT),
    c("track_not_centered_on_via", "ignore", NO_DEFECT),
    c("track_on_post_machined_layer", "error", COPPER),
    c("track_segment_length", "error", COPPER),
    c("track_width", "error", COPPER),
    c("tracks_crossing", "error", COPPER),
    c("tuning_profile_track_geometries", "ignore", TUNING),
    c("unconnected_items", "error", "a net not joined whole on the refilled board"),
    c("unresolved_variable", "error", "text the fab would print with an unresolved ${…}"),
    c("via_dangling", "error", "a via joined on fewer than two layers carries nothing (docs/kicad-kat.md 4)"),
    c("via_diameter", "error", COPPER),
    c("via_stitch_overlap", "error", COPPER),
];

/// The DRC checks KiCad reports and pcbc never counts (each at KiCad's default, a warning or ignored).
pub fn never_counted(kind: &str) -> bool {
    DRC.iter().any(|c| c.key == kind && c.reason == NO_DEFECT)
}

/// The ERC checks the copy ignores: KiCad's library checks, which part parity replaces (the run has no library
/// tables). Every other ERC setting is the pinned KiCad's own default, which is what a project without it gets.
pub const ERC_IGNORED: &[&str] = &["footprint_link_issues", "lib_symbol_issues", "lib_symbol_mismatch"];

/// The DRC severities as the project file writes them: key → severity.
pub fn drc_json() -> serde_json::Value {
    serde_json::Value::Object(DRC.iter().map(|c| (c.key.to_string(), serde_json::Value::from(c.severity))).collect())
}

/// The ERC severities the copy writes: the library checks, ignored.
pub fn erc_json() -> serde_json::Value {
    serde_json::Value::Object(ERC_IGNORED.iter().map(|k| (k.to_string(), serde_json::Value::from("ignore"))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn project(path: &str) -> pcbc_kicad::project::Project {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        pcbc_kicad::project::Project::parse(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
    }

    fn keys(path: &str) -> BTreeSet<String> {
        project(path).rule_severities().unwrap().into_keys().collect()
    }

    /// The table names exactly the checks the pinned KiCad writes in a project it creates (74), each once, in key
    /// order, each with a severity KiCad reads and a reason. A project KiCad 10.0.6 saved (the corpus's buck kicad-r1,
    /// 62) names the pin's checks but 13, and one the pin does not have, `zones_intersect`.
    #[test]
    fn every_kicad_check_has_a_severity_and_a_reason() {
        let ours: Vec<&str> = DRC.iter().map(|c| c.key).collect();
        let mut sorted = ours.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ours, sorted, "in key order, each once");
        let fixture = keys("tests/fixtures/kicad-default.kicad_pro");
        assert_eq!(fixture.len(), 74);
        assert_eq!(ours.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>(), fixture);
        let kicad10 = keys("tests/corpus/h2h-2026-11/buck/kicad-r1/buck.kicad_pro");
        assert_eq!(kicad10.len(), 62);
        assert_eq!(kicad10.difference(&fixture).collect::<Vec<_>>(), ["zones_intersect"]);
        assert_eq!(fixture.difference(&kicad10).count(), 13);
        for c in DRC {
            assert!(["error", "warning", "ignore"].contains(&c.severity), "{c:?}");
            assert!(!c.reason.is_empty(), "{c:?}");
        }
        // The section's lists, exactly.
        let at = |s: &str| DRC.iter().filter(|c| c.severity == s).map(|c| c.key).collect::<Vec<_>>();
        assert_eq!(
            at("ignore"),
            [
                "footprint_filters_mismatch",
                "lib_footprint_issues",
                "lib_footprint_mismatch",
                "missing_tuning_profile",
                "net_chain_return_path",
                "net_chain_stub_length",
                "net_chain_tuning_profiles",
                "track_not_centered_on_via",
                "tuning_profile_track_geometries"
            ]
        );
        // The checks the table makes errors where the pin's own default is milder (§25.9.3's list).
        let theirs = project("tests/fixtures/kicad-default.kicad_pro").rule_severities().unwrap();
        let milder: Vec<&str> =
            DRC.iter().filter(|c| c.severity == "error" && theirs[c.key] != "error").map(|c| c.key).collect();
        assert_eq!(
            milder,
            [
                "connection_width",
                "copper_outside_board",
                "copper_sliver",
                "duplicate_footprints",
                "extra_footprint",
                "footprint_scaled_with_pads",
                "footprint_symbol_mismatch",
                "footprint_type_mismatch",
                "hole_to_hole",
                "holes_co_located",
                "microvia_crosses_core",
                "microvia_stack_not_filled",
                "mirrored_text_on_front_layer",
                "missing_courtyard",
                "missing_footprint",
                "net_conflict",
                "nonmirrored_text_on_back_layer",
                "padstack",
                "silk_edge_clearance",
                "silk_over_copper",
                "silk_overlap",
                "text_height",
                "text_thickness",
                "via_dangling"
            ]
        );
        assert_eq!(at("warning"), ["footprint_symbol_field_mismatch", "isolated_copper", "track_dangling"]);
        let never: Vec<&str> = DRC.iter().map(|c| c.key).filter(|k| never_counted(k)).collect();
        assert_eq!(never, ["isolated_copper", "track_dangling", "track_not_centered_on_via"]);
    }
}

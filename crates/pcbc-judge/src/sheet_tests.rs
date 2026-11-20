//! The judge's rules on the sheet path (docs/rust-architecture.md §32.17 M4): the twins of `tests.rs`. The circuit is
//! `tests.rs`'s, stated as KiCad's export would (`crate::sheet_kit`), its requirements physics-file text; the board is
//! KiCad board text a model could have saved, its footprints at `tests.rs`'s places, read as verify reads a board
//! (`crate::read`) and judged with its links inferred (`Judge::inferred`). Each known answer is `tests.rs`'s, computed
//! from the same coordinates; a track is named by its first segment (`s1` for the segments `s1`, `s2`, …).
//!
//! Where the inferred judge leaves a rule to verify, the twin is verify's: a link's width and its necks
//! (`a_link_runs_at_its_width_or_as_a_neck`) are V4's, held by `pcbc-verify/tests/width.rs`
//! (`an_isolated_narrow_leg_fails_by_the_cut`, `a_neck_passes_as_its_centre_line`), and a layer change's vias
//! (`a_layer_change_has_the_vias_its_current_needs`) V5's (`a_via_in_a_station_pad_is_a_barrel_of_the_cut`,
//! `vias_at_one_centre_are_one_barrel`). Tests of board.star's layout language (its placer, its copper lines, the
//! incremental `Change`) have no twin: a board on the sheet path is KiCad's.

use crate::judge::CELL;
use crate::read::{self, Read};
use crate::sheet_kit::{self, Loaded};
use crate::tests::{P2_MOD, P2_PART, P2_SYM, TEE_MOD, TEE_PART, TEE_SYM};
use crate::Judge;
use pcbc_model::{Fact, Property, Status};

const R_PART: &str = r#"part = Component(name = "R10K", prefix = "R", device = "resistor", mpn = "R10K", manufacturer = "UniOhm", lcsc = "C25744", value = "10k", symbol = "@pcbc//symbols/Device_R.kicad_sym", footprint = "@pcbc//footprints/R_0402_1005Metric.kicad_mod")"#;

/// The circuit of `tests.rs`: U1, U2, U3, U4 the two-pin part, J1 the tee connector; VIN a 5 V ± 5 % Rail, GND a
/// Ground with a Plane on B.Cu, SIG and OTHER signals; `extra` physics lines; `r9`: R9 (10k) from VIN to OTHER.
fn project(extra: &str, r9: bool) -> Loaded {
    let mut parts = vec![("U1", "P2"), ("U2", "P2"), ("U3", "P2"), ("U4", "P2"), ("J1", "T3")];
    let (mut vin, mut other) = (vec!["U1.1", "U2.1", "U3.1", "J1.1", "J1.3"], vec!["U2.2"]);
    if r9 {
        parts.push(("R9", "R10K"));
        vin.push("R9.1");
        other.push("R9.2");
    }
    sheet_kit::load(
        &[("Acme/P2", P2_PART, P2_SYM, P2_MOD), ("Acme/T3", TEE_PART, TEE_SYM, TEE_MOD), ("UniOhm/R10K", R_PART, "", "")],
        &parts,
        &[("VIN", &vin), ("SIG", &["U1.2", "U4.1"]), ("OTHER", &other), ("GND", &["U3.2", "U4.2", "J1.2"])],
        &format!(
            "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\nBoard(fab = jlcpcb_2l_1oz)\nGround(\"GND\")\nPlane(\"GND\", \"B.Cu\")\nRail(\"VIN\", nominal = 5, tol_pct = 5, source = \"t\")\nNet(\"SIG\", \"OTHER\", kind = \"signal\")\n{extra}\n"
        ),
    )
}

/// A pad of a footprint: its number, its net, its offset and its size.
type Pad<'a> = (&'a str, &'a str, (f64, f64), (f64, f64));

/// One footprint at `at`, each pad on F.Cu.
fn footprint(reference: &str, lib: &str, at: (f64, f64), pads: &[Pad<'_>]) -> String {
    let pads: String = pads
        .iter()
        .map(|(n, net, (x, y), (w, h))| format!("\n  (pad \"{n}\" smd rect (at {x} {y}) (size {w} {h}) (layers \"F.Cu\") (net \"{net}\") (uuid \"{reference}-{n}\"))"))
        .collect();
    format!("(footprint \"lib:{lib}\" (layer \"F.Cu\") (uuid \"fp-{reference}\") (at {} {}) (property \"Reference\" \"{reference}\"){pads})", at.0, at.1)
}

/// `tests.rs`'s places: U1 (5, 10), U2 (15, 10), U3 (25, 10), U4 (5, 20), J1 (20, 20); pin A on pad 1 at (−1, 0), B on
/// pad 2 at (1, 0), 0.6 mm square; J1's V on pads 1 (−2, 0) and 3 (2, 0), G on pad 2 (0, 0), 0.8 × 1.2 mm.
fn placed() -> String {
    let p2 = |r: &str, at: (f64, f64), a: &str, b: &str| footprint(r, "P2", at, &[("1", a, (-1.0, 0.0), (0.6, 0.6)), ("2", b, (1.0, 0.0), (0.6, 0.6))]);
    [
        p2("U1", (5.0, 10.0), "VIN", "SIG"),
        p2("U2", (15.0, 10.0), "VIN", "OTHER"),
        p2("U3", (25.0, 10.0), "VIN", "GND"),
        p2("U4", (5.0, 20.0), "SIG", "GND"),
        footprint("J1", "T3", (20.0, 20.0), &[("1", "VIN", (-2.0, 0.0), (0.8, 1.2)), ("2", "GND", (0.0, 0.0), (0.8, 1.2)), ("3", "VIN", (2.0, 0.0), (0.8, 1.2))]),
    ]
    .join("\n")
}

/// R9 at (30, 20): the 0402 land's pads at (29.49, 20) and (30.51, 20).
fn r9() -> String {
    footprint("R9", "R_0402_1005Metric", (30.0, 20.0), &[("1", "VIN", (-0.51, 0.0), (0.54, 0.64)), ("2", "OTHER", (0.51, 0.0), (0.54, 0.64))])
}

/// A track as a model draws one: a segment per leg, each `{id}{k}`.
fn track(net: &str, id: &str, layer: &str, pts: &[(f64, f64)], width: f64) -> String {
    pts.windows(2)
        .enumerate()
        .map(|(k, w)| format!("(segment (start {} {}) (end {} {}) (width {width}) (layer \"{layer}\") (net \"{net}\") (uuid \"{id}{}\"))", w[0].0, w[0].1, w[1].0, w[1].1, k + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A via, the profile's own (0.3 mm drill in 0.45 mm) unless sized.
fn via(net: &str, id: &str, at: (f64, f64)) -> String {
    sized_via(net, id, at, 0.3, 0.45)
}

fn sized_via(net: &str, id: &str, at: (f64, f64), drill: f64, diameter: f64) -> String {
    format!("(via (at {} {}) (size {diameter}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\") (net \"{net}\") (uuid \"{id}\"))", at.0, at.1)
}

/// The board text: the placed footprints, `body`, the 40 × 30 mm outline.
fn board_text(body: &str) -> String {
    format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n{}\n{body}\n(gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"edge\"))\n)",
        placed()
    )
}

fn read(l: &Loaded, body: &str) -> Read {
    let k = pcbc_kicad::pcb::read(&board_text(body), "t.kicad_pcb").unwrap_or_else(|f| panic!("{f}"));
    assert!(k.facts.is_empty(), "{:#?}", k.facts);
    let r = read::read(&k, &l.numbers.copper);
    assert!(r.facts.is_empty(), "{:#?}", r.facts);
    r
}

/// The board of `body` judged on `l`'s numbers, its links inferred.
fn judge(l: &Loaded, body: &str) -> Judge {
    let r = read(l, body);
    Judge::inferred(l.numbers.clone(), &r.board, r.copper.clone(), CELL)
}

fn facts(l: &Loaded, body: &str) -> Vec<Fact> {
    judge(l, body).facts()
}

fn has(facts: &[Fact], code: &str) -> bool {
    facts.iter().any(|f| f.code == code)
}

fn errors_of<'a>(facts: &'a [Fact], code: &str) -> Vec<&'a Fact> {
    facts.iter().filter(|f| f.code == code && f.is_error()).collect()
}

fn open_links(j: &Judge) -> Vec<String> {
    j.open().into_iter().filter_map(|o| o.link).collect()
}

/// `two_nets_keep_their_clearance`: SIG from U1.2 and OTHER from U2.2, parallel 0.3 mm tracks 0.05 mm apart edge to
/// edge, are refused; 0.1 mm (the fab's floor here) is not.
#[test]
fn two_nets_keep_their_clearance() {
    let l = project("", false);
    let near = |y: f64| format!("{}\n{}", track("SIG", "s", "F.Cu", &[(6.0, 10.0), (6.0, 12.0), (12.0, 12.0)], 0.3), track("OTHER", "o", "F.Cu", &[(16.0, 10.0), (16.0, y), (11.0, y)], 0.3));
    let f = facts(&l, &near(12.35));
    let c = errors_of(&f, "judge.clearance");
    assert_eq!(c.len(), 1, "{f:#?}");
    assert!(c[0].message.contains("0.05 mm apart"), "{}", c[0].message);
    assert!(!has(&facts(&l, &near(12.4)), "judge.clearance"));
}

/// `a_ten_millimetre_keep_away_is_judged`: a KeepAway of 10 mm is judged however far it reaches; every finding names it.
#[test]
fn a_ten_millimetre_keep_away_is_judged() {
    let l = project("KeepAway(\"SIG\", \"OTHER\", mm = 10, source = \"t\")", false);
    let f = facts(&l, &format!("{}\n{}", track("SIG", "s", "F.Cu", &[(6.0, 10.0), (6.0, 2.0)], 0.3), track("OTHER", "o", "F.Cu", &[(16.0, 10.0), (16.0, 2.0)], 0.3)));
    let c = errors_of(&f, "judge.clearance");
    assert!(c.iter().any(|x| x.message.contains("s1 leg 1 (SIG) are 9.7 mm apart")), "{f:#?}");
    assert!(c.iter().all(|x| x.message.contains("KeepAway(SIG<OTHER)")), "{c:#?}");
}

/// `a_leg_off_45_degrees_is_refused_unless_declared`: a leg off the octile directions, by a nanometre too, is
/// `judge.angle`; the physics file's `Angles(extra=)` declares it.
#[test]
fn a_leg_off_45_degrees_is_refused_unless_declared() {
    let l = project("", false);
    let off = track("SIG", "s", "F.Cu", &[(6.0, 10.0), (8.0, 11.0)], 0.2);
    assert!(has(&facts(&l, &off), "judge.angle"));
    assert!(has(&facts(&l, &track("SIG", "s", "F.Cu", &[(6.0, 10.0), (8.0, 12.000001)], 0.2)), "judge.angle"), "a near-miss of one nanometre is off");
    let declared = project("Angles(extra = [(2, 1)], source = \"t\")", false);
    assert!(!has(&facts(&declared, &off), "judge.angle"));
}

/// `the_bend_is_judged_within_a_track_only`: a hairpin of one track is `judge.bend`; a right angle and an obtuse one are
/// not. On a model's board a track is its segments chained at plain bends, so tracks that meet are a branch, three
/// segments at one point: not judged.
#[test]
fn the_bend_is_judged_within_a_track_only() {
    let l = project("", false);
    let bend = |pts: &[(f64, f64)]| has(&facts(&l, &track("SIG", "s", "F.Cu", pts, 0.2)), "judge.bend");
    assert!(bend(&[(6.0, 10.0), (9.0, 10.0), (7.0, 12.0)]));
    assert!(!bend(&[(6.0, 10.0), (9.0, 10.0), (9.0, 12.0)]));
    assert!(!bend(&[(6.0, 10.0), (9.0, 10.0), (11.0, 12.0)]));
    let branch = [
        track("SIG", "s", "F.Cu", &[(6.0, 10.0), (9.0, 10.0)], 0.2),
        track("SIG", "t", "F.Cu", &[(9.0, 10.0), (7.0, 12.0)], 0.2),
        track("SIG", "u", "F.Cu", &[(9.0, 10.0), (9.0, 8.0)], 0.2),
    ]
    .join("\n");
    assert!(!has(&facts(&l, &branch), "judge.bend"), "{:#?}", facts(&l, &branch));
}

/// `a_track_enters_a_pad_straight_through_its_centre`: a leg inside a pad of its net runs along a pad axis through its
/// centre; a jog outside the pad is any leg there.
#[test]
fn a_track_enters_a_pad_straight_through_its_centre() {
    let l = project("", false);
    let entry = |pts: &[(f64, f64)]| has(&facts(&l, &track("SIG", "s", "F.Cu", pts, 0.2)), "judge.entry");
    assert!(!entry(&[(6.0, 10.0), (8.0, 10.0), (8.0, 14.0)]));
    assert!(entry(&[(6.0, 10.1), (8.0, 10.1)]));
    assert!(entry(&[(6.0, 10.0), (8.0, 12.0)]));
    assert!(!entry(&[(6.0, 10.0), (7.0, 10.0), (7.05, 10.05), (9.0, 10.05)]));
}

/// `an_open_link_is_listed_with_its_numbers`: a link with no copper is open, from U1.2 to U4.1, with `judge.open`;
/// joined it is not, and the net is whole.
#[test]
fn an_open_link_is_listed_with_its_numbers() {
    let l = project("Path(\"SIG\", \"U1.B\", \"U4.A\", source = \"t\")", false);
    let j = judge(&l, "");
    let open = j.open();
    let o = open.iter().find(|o| o.kind == "link").expect("open");
    assert_eq!(o.link.as_deref(), Some("U1.B->U4.A"));
    assert_eq!(o.from[0].pad, "U1.2");
    assert_eq!(o.to[0].pad, "U4.1");
    assert!(has(&j.facts(), "judge.open"));
    let j = judge(&l, &track("SIG", "s", "F.Cu", &[(6.0, 10.0), (6.0, 20.0), (4.0, 20.0)], 0.2));
    assert!(open_links(&j).is_empty(), "{:#?}", j.open());
    assert!(!j.facts().iter().any(|f| f.code == "judge.open" && f.message.contains("U1.B->U4.A")));
    assert!(!j.open().iter().any(|o| o.net == "SIG"), "the net is whole: {:#?}", j.open());
}

/// `an_amps_link_is_met_only_at_its_stations`: U3.A's feed tapped onto the U1.A→U2.A link mid-way is `judge.junction`;
/// met at U2.1, the station, it is not.
#[test]
fn an_amps_link_is_met_only_at_its_stations() {
    let l = project("Path(\"VIN\", \"U1.A\", \"U2.A\", amps = 0.1, temp_rise_c = 10, source = \"t\")", false);
    let link = track("VIN", "v", "F.Cu", &[(4.0, 10.0), (4.0, 7.0), (14.0, 7.0), (14.0, 10.0)], 0.2);
    let tap = format!("{link}\n{}", track("VIN", "t", "F.Cu", &[(24.0, 10.0), (24.0, 7.0), (14.2, 7.0)], 0.2));
    assert!(has(&facts(&l, &tap), "judge.junction"), "{:#?}", facts(&l, &tap));
    let at_pad = format!("{link}\n{}", track("VIN", "t", "F.Cu", &[(24.0, 10.0), (24.0, 12.0), (14.0, 12.0), (14.0, 10.0)], 0.2));
    assert!(!has(&facts(&l, &at_pad), "judge.junction"), "{:#?}", facts(&l, &at_pad));
}

/// `a_sense_path_meets_its_net_only_at_its_first_pad`: R9.1 senses VIN at U1.1; U2.A's feed ending on R9.1, the sense
/// path's far pad, is `judge.junction`; ending on U1.1 it is not.
#[test]
fn a_sense_path_meets_its_net_only_at_its_first_pad() {
    let l = project("Path(\"VIN\", \"U1.A\", \"R9.1\", sense = True, source = \"t\")", true);
    assert!(l.numbers.paths.iter().any(|p| p.sense));
    let sense = format!("{}\n{}", r9(), track("VIN", "s", "F.Cu", &[(4.0, 10.0), (4.0, 6.0), (29.49, 6.0), (29.49, 20.0)], 0.2));
    assert!(!has(&facts(&l, &sense), "judge.junction"), "{:#?}", facts(&l, &sense));
    let at_far = format!("{sense}\n{}", track("VIN", "t", "F.Cu", &[(14.0, 10.0), (14.0, 22.0), (29.49, 22.0), (29.49, 20.0)], 0.2));
    assert!(has(&facts(&l, &at_far), "judge.junction"), "{:#?}", facts(&l, &at_far));
    let at_first = format!("{sense}\n{}", track("VIN", "t", "F.Cu", &[(14.0, 10.0), (14.0, 12.0), (4.0, 12.0), (4.0, 10.0)], 0.2));
    assert!(!has(&facts(&l, &at_first), "judge.junction"), "{:#?}", facts(&l, &at_first));
}

/// `a_tee_meets_within_its_span_and_its_pads_are_the_leads`: J1's two V pads are the tee's leads; the leads meeting 2 mm
/// north of J1 and the trunk from there pass; meeting 9 mm north, past the station's 4 mm span, is `judge.tee`; the
/// trunk ending on J1.3 is `judge.tee`.
#[test]
fn a_tee_meets_within_its_span_and_its_pads_are_the_leads() {
    let l = project("Path(\"VIN\", \"J1.V\", \"U2.A\", amps = 0.2, temp_rise_c = 10, source = \"t\")", false);
    let keys: Vec<String> = l.numbers.links.iter().map(|k| format!("{} {}", k.key, k.role.word())).collect();
    assert!(keys.contains(&"J1.1->tee(J1.V) lead".to_string()) && keys.contains(&"J1.V->U2.A trunk".to_string()), "{keys:?}");
    let tee = |y: f64, trunk: &[(f64, f64)]| {
        [
            track("VIN", "a", "F.Cu", &[(18.0, 20.0), (18.0, y), (20.0, y)], 0.2),
            track("VIN", "b", "F.Cu", &[(22.0, 20.0), (22.0, y), (20.0, y)], 0.2),
            track("VIN", "t", "F.Cu", trunk, 0.2),
        ]
        .join("\n")
    };
    let j = judge(&l, &tee(18.0, &[(20.0, 18.0), (20.0, 16.0), (14.0, 16.0), (14.0, 10.0)]));
    let f = j.facts();
    assert!(!has(&f, "judge.tee") && !has(&f, "judge.junction") && open_links(&j).is_empty(), "{f:#?}");
    assert!(has(&facts(&l, &tee(11.0, &[(20.0, 11.0), (14.0, 11.0), (14.0, 10.0)])), "judge.tee"));
    let on_pad = [
        track("VIN", "a", "F.Cu", &[(18.0, 20.0), (18.0, 18.0), (22.0, 18.0), (22.0, 20.0)], 0.2),
        track("VIN", "t", "F.Cu", &[(22.0, 20.0), (22.0, 22.0), (14.0, 22.0), (14.0, 10.0)], 0.2),
    ]
    .join("\n");
    assert!(has(&facts(&l, &on_pad), "judge.tee"), "{:#?}", facts(&l, &on_pad));
}

/// `vias_are_judged_for_size_budget_and_pads`: a via under the fab's minimum, two vias on a Path whose budget is one,
/// and a via in a pad (the profile fills no via) are each `judge.via` or `judge.via_in_pad`.
#[test]
fn vias_are_judged_for_size_budget_and_pads() {
    let l = project("Path(\"SIG\", \"U1.B\", \"U4.A\", vias_max = 1, source = \"t\")", false);
    assert!(has(&facts(&l, &sized_via("SIG", "v", (8.0, 14.0), 0.1, 0.3)), "judge.via"));
    let two = [
        track("SIG", "a", "F.Cu", &[(6.0, 10.0), (8.0, 10.0), (8.0, 12.0)], 0.2),
        via("SIG", "v1", (8.0, 12.0)),
        track("SIG", "b", "B.Cu", &[(8.0, 12.0), (8.0, 16.0)], 0.2),
        via("SIG", "v2", (8.0, 16.0)),
        track("SIG", "c", "F.Cu", &[(8.0, 16.0), (8.0, 20.0), (4.0, 20.0)], 0.2),
    ]
    .join("\n");
    let f = facts(&l, &two);
    assert!(errors_of(&f, "judge.via").iter().any(|x| x.message.contains("over its budget of 1")), "{f:#?}");
    assert!(has(&facts(&l, &via("SIG", "v", (6.0, 10.0))), "judge.via_in_pad"));
}

/// `holes_edges_and_rule_areas`: the profile's via (0.3 mm in 0.45 mm) 0.43 mm from another net's track's centre keeps
/// the copper clearance with its land and not the fab's 0.2 mm with its hole; a track 0.1 mm from the edge is
/// `judge.edge`; a rule area forbidding tracks is `judge.keepout` on a track through it.
#[test]
fn holes_edges_and_rule_areas() {
    let l = project("", false);
    assert_eq!((l.numbers.fab.via_drill, l.numbers.fab.via_diameter, l.numbers.fab.via_hole), (300_000, 450_000, 200_000));
    let f = facts(&l, &format!("{}\n{}", via("GND", "g", (10.0, 15.0)), track("SIG", "s", "F.Cu", &[(9.0, 15.43), (11.0, 15.43)], 0.2)));
    assert!(has(&f, "judge.hole") && !has(&f, "judge.clearance"), "{f:#?}");
    assert!(has(&facts(&l, &track("SIG", "s", "F.Cu", &[(6.0, 10.0), (6.0, 0.1)], 0.2)), "judge.edge"));
    let area = "(zone (layer \"F.Cu\") (uuid \"k\") (name \"K\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (polygon (pts (xy 7 9) (xy 9 9) (xy 9 11) (xy 7 11))))";
    let f = facts(&l, &format!("{area}\n{}", track("SIG", "s", "F.Cu", &[(6.0, 10.0), (10.0, 10.0)], 0.2)));
    assert!(has(&f, "judge.keepout"), "{f:#?}");
}

/// `a_same_net_sliver_is_found`: two pieces of SIG 0.05 mm apart without touching are a sliver; 0.2 mm apart they
/// are not.
#[test]
fn a_same_net_sliver_is_found() {
    let l = project("", false);
    let sliver = |x: f64| format!("{}\n{}", track("SIG", "a", "F.Cu", &[(6.0, 10.0), (6.0, 14.0)], 0.2), track("SIG", "b", "F.Cu", &[(x, 14.0), (x, 18.0)], 0.2));
    assert!(has(&facts(&l, &sliver(6.25)), "judge.sliver"));
    assert!(!has(&facts(&l, &sliver(6.4)), "judge.sliver"));
}

/// `a_gap_its_own_copper_crosses_is_no_sliver`: an L whose first leg runs 0.07 mm above the pad its second leg turns
/// down into is no sliver; cut short of the pad, the same gap is bare laminate: a sliver.
#[test]
fn a_gap_its_own_copper_crosses_is_no_sliver() {
    let l = project("", false);
    let el = track("SIG", "a", "F.Cu", &[(8.0, 9.58), (6.0, 9.58), (6.0, 10.0)], 0.1);
    assert!(!has(&facts(&l, &el), "judge.sliver"), "{:#?}", facts(&l, &el));
    assert!(has(&facts(&l, &track("SIG", "a", "F.Cu", &[(8.0, 9.58), (6.0, 9.58), (6.0, 9.6)], 0.1)), "judge.sliver"));
}

/// `a_via_joins_the_plane`: GND's three pads apart are open; each reaching the B.Cu plane through a via, the net is one
/// piece. On a model's board the plane is its fill: a GND zone on B.Cu, filled over the board.
#[test]
fn a_via_joins_the_plane() {
    let l = project("", false);
    let gnd_open = facts(&l, "");
    assert!(gnd_open.iter().any(|f| f.code == "judge.open" && f.message.starts_with("GND ")), "{gnd_open:#?}");
    let fill = "(zone (net \"GND\") (layer \"B.Cu\") (uuid \"plane\") (fill yes) (polygon (pts (xy 1 1) (xy 39 1) (xy 39 29) (xy 1 29)))\n  (filled_polygon (layer \"B.Cu\") (pts (xy 1 1) (xy 39 1) (xy 39 29) (xy 1 29))))";
    let stitched = [
        fill.to_string(),
        track("GND", "a", "F.Cu", &[(26.0, 10.0), (26.0, 12.0)], 0.2),
        via("GND", "v1", (26.0, 12.0)),
        track("GND", "b", "F.Cu", &[(6.0, 20.0), (6.0, 22.0)], 0.2),
        via("GND", "v2", (6.0, 22.0)),
        track("GND", "c", "F.Cu", &[(20.0, 20.0), (20.0, 23.0)], 0.2),
        via("GND", "v3", (20.0, 23.0)),
    ]
    .join("\n");
    let f = facts(&l, &stitched);
    assert!(!f.iter().any(|f| f.code == "judge.open" && f.message.starts_with("GND ")), "{f:#?}");
}

/// `the_cell_size_changes_no_finding`: the index's bin is an engine parameter: three sizes, one judgement.
#[test]
fn the_cell_size_changes_no_finding() {
    let l = project("Path(\"VIN\", \"U1.A\", \"U2.A\", amps = 0.5, temp_rise_c = 10, source = \"t\")", false);
    let body = [
        track("VIN", "v", "F.Cu", &[(4.0, 10.0), (4.0, 7.0), (14.0, 7.0), (14.0, 10.0)], 0.3),
        track("OTHER", "o", "F.Cu", &[(16.0, 10.0), (16.0, 7.3), (13.0, 7.3)], 0.3),
        track("SIG", "k", "F.Cu", &[(6.0, 10.0), (8.0, 11.0)], 0.2),
    ]
    .join("\n");
    let r = read(&l, &body);
    let at = |cell| Judge::inferred(l.numbers.clone(), &r.board, r.copper.clone(), cell).facts();
    let base = at(CELL);
    assert!(!base.is_empty());
    assert_eq!(at(500_000), base);
    assert_eq!(at(8_000_000), base);
}

/// `a_paths_length_and_vias_are_measured_with_their_barrels`: SIG through two vias is 16 mm of legs and two barrels of
/// the 1.6 mm stack; its Length (16.5 mm) and Vias (one) verdicts fail on it once joined, its Topology passes; open, its
/// Topology fails and its Length is not judged.
#[test]
fn a_paths_length_and_vias_are_measured_with_their_barrels() {
    let l = project("Path(\"SIG\", \"U1.B\", \"U4.A\", length_mm = 16.5, vias_max = 1, source = \"t\")", false);
    let routed = [
        track("SIG", "a", "F.Cu", &[(6.0, 10.0), (8.0, 10.0), (8.0, 12.0)], 0.2),
        via("SIG", "v", (8.0, 12.0)),
        track("SIG", "b", "B.Cu", &[(8.0, 12.0), (8.0, 18.0)], 0.2),
        via("SIG", "w", (8.0, 18.0)),
        track("SIG", "c", "F.Cu", &[(8.0, 18.0), (8.0, 20.0), (4.0, 20.0)], 0.2),
    ]
    .join("\n");
    let j = judge(&l, &routed);
    let barrel = j.numbers.barrel(0, 1);
    assert!((barrel - 1.6).abs() < 0.1, "the 2-layer stack top to bottom: {barrel}");
    let s = &j.nets["SIG"].links[&0];
    assert!(s.joined, "{:#?}", j.open());
    assert!((s.length_mm - (16.0 + 2.0 * barrel)).abs() < 1e-6, "{} against {}", s.length_mm, 16.0 + 2.0 * barrel);
    let status = |j: &Judge, p: Property| {
        let mut v = l.verdicts.clone();
        crate::verdicts::refine(&mut v, &l.design, j, &crate::verdicts::Kicad::default());
        v.iter().find(|x| x.req == "Path(SIG:U1.B>U4.A)" && x.property == p).unwrap().status
    };
    assert_eq!(status(&j, Property::Length), Status::Fail);
    assert_eq!(status(&j, Property::Vias), Status::Fail);
    assert_eq!(status(&j, Property::Topology), Status::Pass);
    let open = judge(&l, "");
    assert_eq!(status(&open, Property::Topology), Status::Fail);
    assert_eq!(status(&open, Property::Length), Status::NotChecked);
}

/// `a_clearance_verdict_passes_only_on_a_finished_net`: SIG's clearance passes on the finished net with KiCad's DRC
/// run, is not checked open or without KiCad, fails on a judge finding, and on KiCad's items with their numbers.
#[test]
fn a_clearance_verdict_passes_only_on_a_finished_net() {
    let l = project("Net(\"SIG\", \"OTHER\", kind = \"signal\", volts = 3.3, source = \"t\")", false);
    let routed = track("SIG", "a", "F.Cu", &[(6.0, 10.0), (6.0, 18.0), (4.0, 18.0), (4.0, 20.0)], 0.2);
    let ran = crate::verdicts::Kicad { ran: true, ..Default::default() };
    let verdict = |body: &str, k: &crate::verdicts::Kicad| {
        let mut v = l.verdicts.clone();
        crate::verdicts::refine(&mut v, &l.design, &judge(&l, body), k);
        v.into_iter().find(|x| x.req == "Net(SIG)" && x.property == Property::Clearance).unwrap()
    };
    assert_eq!(verdict(&routed, &ran).status, Status::Pass);
    assert_eq!(verdict("", &ran).status, Status::NotChecked, "the net is open");
    assert_eq!(verdict(&routed, &crate::verdicts::Kicad::default()).status, Status::NotChecked, "KiCad did not run");
    let near = format!("{routed}\n{}", track("OTHER", "o", "F.Cu", &[(16.0, 10.0), (16.0, 15.0), (6.2, 15.0)], 0.2));
    assert_eq!(verdict(&near, &ran).status, Status::Fail);
    let item = |actual: f64, u: &str| crate::verdicts::Clearance { nets: vec!["SIG".into(), "OTHER".into()], required_mm: Some(0.2), actual_mm: Some(actual), uuids: vec![u.into()], words: format!("{actual} at {u}") };
    let found = crate::verdicts::Kicad { ran: true, clearance_nets: ["SIG".to_string()].into(), clearances: vec![item(0.15, "far"), item(0.1, "near")], ..Default::default() };
    let c = verdict(&routed, &found);
    assert_eq!(c.status, Status::Fail);
    let m = c.evidence.iter().find(|m| m.breaks()).expect("a measure that fails it");
    assert_eq!((m.measured.as_ref().map(|q| q.value), m.limit.as_ref().map(|q| q.value), m.items.clone()), (Some(0.1), Some(0.2), vec!["near".to_string()]));
}

/// `two_links_leaving_a_pad_together_meet_outside_it`: the second link leaves U2.1 north along the first to the pad's
/// edge (y = 9.7), then at 45° away: one piece carries both links' current outside U2.1, `judge.junction` naming both
/// links and the pad. The diagonal's near edge, x − 14 = (9.7 − y) − 0.1 √2, leaves the first link's copper (x = 14.1)
/// at 9.7 − y = 0.1 + 0.1 √2 = 0.241421 mm past the pad. Leaving apart, the links meet only inside U2.1.
#[test]
fn two_links_leaving_a_pad_together_meet_outside_it() {
    let l = project("Path(\"VIN\", \"U1.A\", \"U2.A\", \"U3.A\", amps = 0.1, temp_rise_c = 10, source = \"t\")", false);
    let first = track("VIN", "a", "F.Cu", &[(4.0, 10.0), (4.0, 7.0), (14.0, 7.0), (14.0, 10.0)], 0.2);
    let together = format!("{first}\n{}", track("VIN", "b", "F.Cu", &[(14.0, 10.0), (14.0, 9.7), (15.7, 8.0), (24.0, 8.0), (24.0, 10.0)], 0.2));
    let f = facts(&l, &together);
    let j = errors_of(&f, "judge.junction");
    assert_eq!(j.len(), 1, "{f:#?}");
    assert!(j[0].items.ends_with(&["U1.A->U2.A".to_string(), "U2.A->U3.A".to_string(), "U2.1".to_string()]), "{:?}", j[0].items);
    assert!(j[0].message.contains("its contact reaching 0.241421 mm outside U2.1"), "{}", j[0].message);
    let apart = format!("{first}\n{}", track("VIN", "b", "F.Cu", &[(14.0, 10.0), (14.0, 12.0), (24.0, 12.0), (24.0, 10.0)], 0.2));
    assert!(!has(&facts(&l, &apart), "judge.junction"), "{:#?}", facts(&l, &apart));
}

/// `the_trunk_may_start_inside_the_tee_disc`: the disc is (c + w) / (2 sin 22.5°) − c for the copper at the point: c =
/// 0.1 mm and 0.3 mm leads, r = 0.422626 mm. The leads meet head on at (20, 18); a trunk leaving north from (20.24,
/// 18) keeps its contact with the east lead inside the disc about the leads' meeting (δ ≤ 0.245111 mm). On a model's
/// copper no line writes the tee point: the inference finds it where the trunk meets the leads, (20.25, 18) for a
/// trunk leaving from there, with the same radius, and every contact lies within 0.25 + 0.15 mm of it, inside the disc;
/// so the δ of pcbc's own copper (`tests.rs`, 0.25 mm a junction) moves the point found and is no finding here.
#[test]
fn the_trunk_may_start_inside_the_tee_disc() {
    let l = project("Path(\"VIN\", \"J1.V\", \"U2.A\", amps = 0.2, temp_rise_c = 10, source = \"t\")", false);
    let j = judge(&l, "");
    let t = &j.numbers.tees[0];
    assert_eq!((t.clearance, t.radius_for(300_000)), (100_000, 422_626));
    let board = |x: f64| {
        [
            track("VIN", "a", "F.Cu", &[(18.0, 20.0), (18.0, 18.0), (20.0, 18.0)], 0.3),
            track("VIN", "b", "F.Cu", &[(22.0, 20.0), (22.0, 18.0), (20.0, 18.0)], 0.3),
            track("VIN", "t", "F.Cu", &[(x, 18.0), (x, 16.0), (14.0, 16.0), (14.0, 10.0)], 0.3),
        ]
        .join("\n")
    };
    let f = facts(&l, &board(20.24));
    assert!(!has(&f, "judge.junction") && !has(&f, "judge.tee"), "{f:#?}");
    let j = judge(&l, &board(20.25));
    let p = j.nets["VIN"].tees[&0].clone().expect("a tee point");
    assert_eq!((p.at, p.radius), ((20_250_000, 18_000_000), 422_626));
    assert!(!has(&j.facts(), "judge.junction") && !has(&j.facts(), "judge.tee"), "{:#?}", j.facts());
}

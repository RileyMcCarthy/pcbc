//! The judge on small boards written as Starlark, every part locked where the test says, so each copper line's
//! geometry is known: each test states one rule of docs/rust-architecture.md §24.4 and fails when the code that holds it
//! is reverted.

use crate::{Change, Judge};
use pcbc_model::layout::LayoutCore;
use pcbc_model::placed::PlacedBoard;
use pcbc_model::{Design, Fact};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

/// A two-pin part: pin A on pad 1 at (-1, 0), pin B on pad 2 at (1, 0), each 0.6 mm square.
pub(crate) const P2_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "P2" (symbol "P2_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1"))
    (pin passive line (at 0 0 0) (name "B") (number "2")))))"#;
pub(crate) const P2_MOD: &str = r#"(footprint "P2" (property "LCSC Part" "C11")
  (fp_rect (start -1.5 -0.5) (end 1.5 0.5) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -1 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 1 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask")))"#;
pub(crate) const P2_PART: &str = r#"part = Component(name = "P2", prefix = "U", device = "connector", mpn = "P2", manufacturer = "Acme", lcsc = "C11")"#;

/// A connector whose pin V lands on two pads (1 at (-2, 0) and 3 at (2, 0)) and pin G on pad 2 at (0, 0): a tee station.
pub(crate) const TEE_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "T3" (symbol "T3_1_1"
    (pin passive line (at 0 0 0) (name "V") (number "1"))
    (pin passive line (at 0 0 0) (name "V") (number "3"))
    (pin passive line (at 0 0 0) (name "G") (number "2")))))"#;
pub(crate) const TEE_MOD: &str = r#"(footprint "T3" (property "LCSC Part" "C12")
  (fp_rect (start -3 -1) (end 3 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -2 0) (size 0.8 1.2) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0 0) (size 0.8 1.2) (layers "F.Cu" "F.Mask"))
  (pad "3" smd rect (at 2 0) (size 0.8 1.2) (layers "F.Cu" "F.Mask")))"#;
pub(crate) const TEE_PART: &str = r#"part = Component(name = "T3", prefix = "J", device = "connector", mpn = "T3", manufacturer = "Acme", lcsc = "C12")"#;

/// The board: U1, U2, U3 two-pin parts in a row at y = 10; J1 the tee connector at (10, 20); a 2-layer JLC profile, a
/// GND plane on B.Cu, a 40 x 30 mm outline.
fn board(extra: &str) -> String {
    format!(
        r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
VIN = Power("VIN")
GND = Ground("GND")
SIG = Net("SIG")
OTHER = Net("OTHER")
P = part("parts/p2")
T = part("parts/t3")
P("U1", A = VIN, B = SIG)
P("U2", A = VIN, B = OTHER)
P("U3", A = VIN, B = GND)
P("U4", A = SIG, B = GND)
T("J1", V = VIN, G = GND)
Board(fab = jlcpcb_2l_1oz)
Plane("GND", "B.Cu")
Rail("VIN", nominal = 5, tol_pct = 5, source = "t")
{extra}
"#
    )
}

const PLACES: &str = r#"Outline(at=(0, 0), width=40, height=30)
Place("U1", at=(5, 10))
Place("U2", at=(15, 10))
Place("U3", at=(25, 10))
Place("U4", at=(5, 20))
Place("J1", at=(20, 20))
"#;

pub(crate) struct Board {
    pub(crate) design: Design,
    pub(crate) compiled: Option<pcbc_model::compiled::Compiled>,
    verdicts: Vec<pcbc_model::Verdict>,
    placed: PlacedBoard,
    dir: PathBuf,
}

pub(crate) fn load(extra: &str) -> Board {
    let dir = std::env::temp_dir().join(format!("pcbc-judge-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in [
        ("board.star", board(extra).as_str()),
        ("parts/p2/part.star", P2_PART),
        ("parts/p2/p2.kicad_sym", P2_SYM),
        ("parts/p2/p2.kicad_mod", P2_MOD),
        ("parts/t3/part.star", TEE_PART),
        ("parts/t3/t3.kicad_sym", TEE_SYM),
        ("parts/t3/t3.kicad_mod", TEE_MOD),
    ] {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let design = pcbc_lang::load_board(&dir.join("board.star"));
    let r = pcbc_check::check(&design);
    let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved);
    let (compiled, verdicts) = match c {
        Some(o) => (Some(o.compiled), o.verdicts),
        None => (None, r.verdicts.clone()),
    };
    let core = pcbc_lang::layout_from_text(&dir, PLACES);
    assert!(core.facts.is_empty(), "{:?}", core.facts);
    let out = pcbc_place::place(&pcbc_place::Input {
        design: &design,
        compiled: compiled.as_ref(),
        verdicts: &verdicts,
        core: &core.core,
        title: "t",
        fiducial_land: None,
        net_names: None,
        objective: None,
    });
    assert!(pcbc_place::ok(&out.facts), "{:#?}", out.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    Board { design, compiled, verdicts: out.verdicts, placed: out.placed, dir }
}

impl Board {
    pub(crate) fn core(&self, copper: &str) -> LayoutCore {
        let l = pcbc_lang::layout_from_text(&self.dir, &format!("{PLACES}{copper}"));
        assert!(l.facts.iter().all(|f| !f.is_error()), "{:?}", l.facts);
        l.core
    }

    pub(crate) fn judge(&self, copper: &str) -> Judge {
        Judge::new(&self.design, self.compiled.as_ref(), &self.placed, &self.core(copper))
    }

    fn codes(&self, copper: &str) -> Vec<String> {
        codes(&self.judge(copper).facts())
    }
}

fn codes(facts: &[Fact]) -> Vec<String> {
    facts.iter().filter(|f| f.is_error()).map(|f| f.code.clone()).collect()
}

fn has(facts: &[Fact], code: &str) -> bool {
    facts.iter().any(|f| f.code == code)
}

/// The links left open.
pub(crate) fn open_links(j: &Judge) -> Vec<String> {
    j.open().into_iter().filter_map(|o| o.link).collect()
}

pub(crate) fn errors_of<'a>(facts: &'a [Fact], code: &str) -> Vec<&'a Fact> {
    facts.iter().filter(|f| f.code == code && f.is_error()).collect()
}

#[test]
fn the_pads_are_where_the_test_says() {
    let b = load("");
    let at = |n: &str| b.placed.pads.iter().find(|p| p.name() == n).unwrap().at;
    assert_eq!(at("U1.1"), (4_000_000, 10_000_000));
    assert_eq!(at("U1.2"), (6_000_000, 10_000_000));
    assert_eq!(at("J1.3"), (22_000_000, 20_000_000));
}

/// Two nets' copper keeps compile's clearance (here the fab's 0.1 mm, IPC-2221C at these volts): 0.05 mm is refused,
/// 0.1 mm is not. Fails when the clearance check is dropped or compares the wrong way.
#[test]
fn two_nets_keep_their_clearance() {
    let b = load("");
    // VIN from U1.1 west; SIG from U1.2 east; OTHER from U2.2 east: two parallel tracks 0.3 mm wide.
    let near = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6, 12), (12, 12)], width=0.3)
Track("OTHER", id="o", layer="F.Cu", pts=[(16, 10), (16, 12.35), (11, 12.35)], width=0.3)
"#;
    let j = b.judge(near);
    let all = j.facts();
    let f = errors_of(&all, "judge.clearance");
    assert_eq!(f.len(), 1, "{:#?}", j.facts());
    assert!(f[0].message.contains("0.05 mm apart"), "{}", f[0].message);
    let far = near.replace("12.35", "12.4");
    assert!(!b.codes(&far).contains(&"judge.clearance".to_string()), "{:?}", b.codes(&far));
}

/// A KeepAway larger than any compiled clearance is judged however far it reaches: no search cap (Python's 3 mm hid
/// it). Fails when the search radius is a constant.
#[test]
fn a_ten_millimetre_keep_away_is_judged() {
    let b = load(r#"KeepAway("SIG", "OTHER", mm = 10, source = "t")"#);
    let copper = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6, 2)], width=0.3)
Track("OTHER", id="o", layer="F.Cu", pts=[(16, 10), (16, 2)], width=0.3)
"#;
    let f = b.judge(copper).facts();
    let c = errors_of(&f, "judge.clearance");
    // The two tracks 9.7 mm apart (edge to edge), and each track and the other net's pad: all under the 10 mm.
    assert!(c.iter().any(|x| x.message.contains("s leg 1 (SIG) are 9.7 mm apart")), "{f:#?}");
    assert!(c.iter().all(|x| x.message.contains("KeepAway(SIG<OTHER)")), "{c:#?}");
}

/// Every leg 0/45/90 on integer nm, or a declared direction. Fails when the test is not exact or ignores Angles().
#[test]
fn a_leg_off_45_degrees_is_refused_unless_declared() {
    let b = load("");
    let off = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (8, 11)], width=0.2)"#;
    assert!(b.codes(off).contains(&"judge.angle".to_string()));
    let near_miss = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (8, 12.000001)], width=0.2)"#;
    assert!(b.codes(near_miss).contains(&"judge.angle".to_string()), "a near-miss of one nanometre is off");
    let declared = format!("{off}\nAngles(extra=[(2, 1)], source=\"t\")\n");
    assert!(!b.codes(&declared).contains(&"judge.angle".to_string()));
}

/// The bend between consecutive legs of one track is at least the profile's minimum (the owner's 90°); two tracks
/// meeting at a point are branches and are not judged. Fails when the bend is judged across tracks or not at all.
#[test]
fn the_bend_is_judged_within_a_track_only() {
    let b = load("");
    let hairpin = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (9, 10), (7, 12)], width=0.2)"#;
    let f = b.judge(hairpin).facts();
    assert!(has(&f, "judge.bend"), "{f:#?}");
    let corner = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (9, 10), (9, 12)], width=0.2)"#;
    assert!(!has(&b.judge(corner).facts(), "judge.bend"));
    let obtuse = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (9, 10), (11, 12)], width=0.2)"#;
    assert!(!has(&b.judge(obtuse).facts(), "judge.bend"));
    let branches = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (9, 10)], width=0.2)
Track("SIG", id="t", layer="F.Cu", pts=[(9, 10), (7, 12)], width=0.2)
"#;
    assert!(!has(&b.judge(branches).facts(), "judge.bend"));
}

/// A leg inside a pad of its net runs along a pad axis through its centre (§5d). Fails when entry is not judged or is
/// judged off the exact centre.
#[test]
fn a_track_enters_a_pad_straight_through_its_centre() {
    let b = load("");
    let straight = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (8, 10), (8, 14)], width=0.2)"#;
    assert!(!has(&b.judge(straight).facts(), "judge.entry"));
    let off = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10.1), (8, 10.1)], width=0.2)"#;
    assert!(has(&b.judge(off).facts(), "judge.entry"));
    let diagonal = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (8, 12)], width=0.2)"#;
    assert!(has(&b.judge(diagonal).facts(), "judge.entry"));
    // A jog outside the pad is any leg there.
    let jog = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (7, 10), (7.05, 10.05), (9, 10.05)], width=0.2)"#;
    assert!(!has(&b.judge(jog).facts(), "judge.entry"));
}

/// A link's copper at its compiled width; narrower only as a legal neck. Fails when the width is not judged, or a
/// neck is not recognised.
#[test]
fn a_link_runs_at_its_width_or_as_a_neck() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", amps = 2, temp_rise_c = 10, source = "t")"#);
    let j = b.judge("");
    let link = &j.numbers.links[0];
    let w = link.widths["F.Cu"].min.unwrap();
    assert!(w > 600_000, "2 A at 10 °C is wider than the pad: {w}");
    let wmm = pcbc_model::layout::mm_text(w);
    // Full width: west of U1.1 around to U2.1.
    let full = r#"Track("VIN", id="v", layer="F.Cu", pts=[(4, 10), (4, 7), (14, 7), (14, 10)], link="U1.A->U2.A")
"#
    .to_string();
    let j = b.judge(&full);
    let f = j.facts();
    assert!(!has(&f, "judge.width"), "{f:#?}");
    assert!(open_links(&j).is_empty(), "{:?}", open_links(&j));
    // Narrow throughout: refused.
    let narrow = full.replace(r#", link="#, r#", width=0.3, link="#);
    let f = b.judge(&narrow).facts();
    assert_eq!(errors_of(&f, "judge.width").len(), 1, "{f:#?}");
    // A neck: 0.6 mm wide (the 0.6 mm pad's width, under the link's), leaving U1.1 north for 0.8 mm past its edge into
    // the full-width run.
    let necked = format!(
        r#"Track("VIN", id="n", layer="F.Cu", pts=[(4, 10), (4, 8.9)], width=0.6, link="U1.A->U2.A")
Track("VIN", id="v", layer="F.Cu", pts=[(4, 8.9), (4, 7), (14, 7), (14, 10)], width={wmm}, link="U1.A->U2.A")
"#
    );
    let f = b.judge(&necked).facts();
    assert!(!has(&f, "judge.width") && has(&f, "judge.neck"), "{f:#?}");
    // Narrower than the pad (0.5 mm): no neck, the pad is not the narrowest copper the current enters.
    assert!(has(&b.judge(&necked.replace("width=0.6", "width=0.5")).facts(), "judge.width"));
    // Too long past the pad (1.5 mm): no neck.
    let long = necked.replace("8.9", "8.2");
    assert!(has(&b.judge(&long).facts(), "judge.width"));
}

/// A link with no copper is open, with what the AI needs; joined it is not. Copper of no link does not join a link.
#[test]
fn an_open_link_is_listed_with_its_numbers() {
    let b = load(r#"Path("SIG", "U1.B", "U4.A", source = "t")"#);
    let j = b.judge("");
    let open = j.open();
    let o = open.iter().find(|o| o.kind == "link").expect("open");
    assert_eq!(o.link.as_deref(), Some("U1.B->U4.A"));
    assert_eq!(o.from[0].pad, "U1.2");
    assert_eq!(o.to[0].pad, "U4.1");
    assert!(has(&j.facts(), "judge.open"));
    let unattributed = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6, 20), (4, 20)])"#;
    let j = b.judge(unattributed);
    assert!(j.open().iter().any(|o| o.kind == "link"), "copper of no link does not join the link");
    let routed = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6, 20), (4, 20)], link="U1.B->U4.A")"#;
    let j = b.judge(routed);
    assert!(open_links(&j).is_empty(), "{:#?}", j.open());
    assert!(!j.facts().iter().any(|f| f.code == "judge.open" && f.message.contains("U1.B->U4.A")));
    assert!(!j.open().iter().any(|o| o.net == "SIG"), "the net is whole: {:#?}", j.open());
}

/// An amps= Path's link meets the rest of its net only inside its station pads. Fails when the junction rule is
/// dropped, or allows a meeting mid-link.
#[test]
fn an_amps_link_is_met_only_at_its_stations() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", amps = 0.1, temp_rise_c = 10, source = "t")"#);
    let link = r#"Track("VIN", id="v", layer="F.Cu", pts=[(4, 10), (4, 7), (14, 7), (14, 10)], link="U1.A->U2.A")"#;
    // U3.A's feed tapped onto the link mid-way: a meeting outside the stations.
    let tap = format!("{link}\nTrack(\"VIN\", id=\"t\", layer=\"F.Cu\", pts=[(24, 10), (24, 7), (14, 7)])\n");
    let f = b.judge(&tap).facts();
    assert!(has(&f, "judge.junction"), "{f:#?}");
    // The same feed met at U2.1, the station: legal.
    let at_pad = format!("{link}\nTrack(\"VIN\", id=\"t\", layer=\"F.Cu\", pts=[(24, 10), (24, 12), (14, 12), (14, 10)])\n");
    let f = b.judge(&at_pad).facts();
    assert!(!has(&f, "judge.junction"), "{f:#?}");
}

/// A sense Path meets its net only at its first station's pad. Fails when the sense rule is dropped.
#[test]
fn a_sense_path_meets_its_net_only_at_its_first_pad() {
    // R9.1 (29.49, 20) senses VIN at U1.1 (4, 10).
    let b = load(r#"Resistor("R9", "10k", package = "0402", mpn = "R", lcsc = "C3", p1 = VIN, p2 = OTHER)
Path("VIN", "U1.A", "R9.1", sense = True, source = "t")"#);
    let sense = r#"Place("R9", at=(30, 20))
Track("VIN", id="s", layer="F.Cu", pts=[(4, 10), (4, 6), (29.49, 6), (29.49, 20)], link="U1.A->R9.1")"#;
    let j = b.judge(sense);
    assert!(j.numbers.paths.iter().any(|p| p.sense));
    assert!(!has(&j.facts(), "judge.junction"), "{:#?}", j.facts());
    // U2.A's feed ends on R9.1, the sense path's far pad: refused (the sense path carries no load).
    let at_far = format!("{sense}\nTrack(\"VIN\", id=\"t\", layer=\"F.Cu\", pts=[(14, 10), (14, 22), (29.49, 22), (29.49, 20)])\n");
    assert!(has(&b.judge(&at_far).facts(), "judge.junction"));
    let at_first = format!("{sense}\nTrack(\"VIN\", id=\"t\", layer=\"F.Cu\", pts=[(14, 10), (14, 12), (4, 12), (4, 10)])\n");
    assert!(!has(&b.judge(&at_first).facts(), "judge.junction"), "{:#?}", b.judge(&at_first).facts());
}

/// A tee: the leads and the trunk meet at one point within the station's span; the trunk does not touch the station's
/// pads. Fails when the tee point's span or the station's pads are not judged.
#[test]
fn a_tee_meets_within_its_span_and_its_pads_are_the_leads() {
    let b = load(r#"Path("VIN", "J1.V", "U2.A", amps = 0.2, temp_rise_c = 10, source = "t")"#);
    let j = b.judge("");
    let keys: Vec<String> = j.numbers.links.iter().map(|l| format!("{} {}", l.key, l.role.word())).collect();
    assert!(keys.contains(&"J1.1->tee(J1.V) lead".to_string()) && keys.contains(&"J1.V->U2.A trunk".to_string()), "{keys:?}");
    // Leads from J1.1 (18, 20) and J1.3 (22, 20) north to (20, 18); the trunk from there to U2.1 (14, 10).
    let good = r#"Track("VIN", id="a", layer="F.Cu", pts=[(18, 20), (18, 18), (20, 18)], link="J1.1->tee(J1.V)")
Track("VIN", id="b", layer="F.Cu", pts=[(22, 20), (22, 18), (20, 18)], link="J1.3->tee(J1.V)")
Track("VIN", id="t", layer="F.Cu", pts=[(20, 18), (20, 16), (14, 16), (14, 10)], link="J1.V->U2.A")
"#;
    let j = b.judge(good);
    let f = j.facts();
    assert!(!has(&f, "judge.tee") && !has(&f, "judge.junction") && open_links(&j).is_empty(), "{f:#?}");
    // The tee 9 mm north: past the station's 4 mm span.
    let far = r#"Track("VIN", id="a", layer="F.Cu", pts=[(18, 20), (18, 11), (20, 11)], link="J1.1->tee(J1.V)")
Track("VIN", id="b", layer="F.Cu", pts=[(22, 20), (22, 11), (20, 11)], link="J1.3->tee(J1.V)")
Track("VIN", id="t", layer="F.Cu", pts=[(20, 11), (14, 11), (14, 10)], link="J1.V->U2.A")
"#;
    assert!(has(&b.judge(far).facts(), "judge.tee"), "{:#?}", b.judge(far).facts());
    // The trunk ending on J1.3 instead: refused.
    let on_pad = r#"Track("VIN", id="a", layer="F.Cu", pts=[(18, 20), (18, 18), (22, 18), (22, 20)], link="J1.1->tee(J1.V)")
Track("VIN", id="t", layer="F.Cu", pts=[(22, 20), (22, 22), (14, 22), (14, 10)], link="J1.V->U2.A")
"#;
    let f = b.judge(on_pad).facts();
    assert!(has(&f, "judge.tee"), "{f:#?}");
}

/// Vias: under the fab's minimum, over a Path's budget, in a pad (no via fill on the profile). Each fails when its
/// check is dropped.
#[test]
fn vias_are_judged_for_size_budget_and_pads() {
    let b = load(r#"Path("SIG", "U1.B", "U4.A", vias_max = 1, source = "t")"#);
    let small = r#"Via("SIG", id="v", at=(8, 14), drill=0.1, diameter=0.3)"#;
    assert!(has(&b.judge(small).facts(), "judge.via"));
    let two = r#"Track("SIG", id="a", layer="F.Cu", pts=[(6, 10), (8, 10), (8, 12)], link="U1.B->U4.A")
Via("SIG", id="v1", at=(8, 12), link="U1.B->U4.A")
Track("SIG", id="b", layer="B.Cu", pts=[(8, 12), (8, 16)], link="U1.B->U4.A")
Via("SIG", id="v2", at=(8, 16), link="U1.B->U4.A")
Track("SIG", id="c", layer="F.Cu", pts=[(8, 16), (8, 20), (4, 20)], link="U1.B->U4.A")
"#;
    let f = b.judge(two).facts();
    assert!(errors_of(&f, "judge.via").iter().any(|x| x.message.contains("over its budget of 1")), "{f:#?}");
    let in_pad = r#"Via("SIG", id="v", at=(6, 10))"#;
    assert!(has(&b.judge(in_pad).facts(), "judge.via_in_pad"));
}

/// A layer change of a link carrying current has the vias its current needs, or one of the larger drill.
#[test]
fn a_layer_change_has_the_vias_its_current_needs() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", amps = 3, temp_rise_c = 20, source = "t")"#);
    let j = b.judge("");
    let need = j.numbers.links[0].vias_per_change.unwrap();
    assert!(need > 1, "{need}");
    let w = pcbc_model::layout::mm_text(j.numbers.links[0].widths["F.Cu"].min.unwrap());
    let wb = pcbc_model::layout::mm_text(j.numbers.links[0].widths["B.Cu"].min.unwrap());
    let one = format!(
        r#"Track("VIN", id="a", layer="F.Cu", pts=[(4, 10), (4, 6)], width={w}, link="U1.A->U2.A")
Via("VIN", id="v", at=(4, 6), link="U1.A->U2.A")
Track("VIN", id="b", layer="B.Cu", pts=[(4, 6), (14, 6)], width={wb}, link="U1.A->U2.A")
Via("VIN", id="w", at=(14, 6), drill=2, diameter=2.6, link="U1.A->U2.A")
Track("VIN", id="c", layer="F.Cu", pts=[(14, 6), (14, 10)], width={w}, link="U1.A->U2.A")
"#
    );
    let f = b.judge(&one).facts();
    let v: Vec<&Fact> = errors_of(&f, "judge.via").into_iter().filter(|x| x.message.contains("layer change")).collect();
    assert_eq!(v.len(), 1, "one change of one profile via is short; the larger drill is not: {f:#?}");
}

/// Holes keep the fab's distance from other nets' copper; copper keeps the edge clearance; rule areas hold.
#[test]
fn holes_edges_and_rule_areas() {
    let b = load("");
    // The profile's via (0.3 mm drill in a 0.45 mm land) 0.33 mm from another net's track's edge: its land keeps the
    // 0.1 mm clearance (0.105 mm), its hole not the fab's 0.2 mm from copper (0.18 mm).
    let j = b.judge("");
    assert_eq!((j.numbers.fab.via_drill, j.numbers.fab.via_diameter, j.numbers.fab.via_hole), (300_000, 450_000, 200_000));
    let hole = r#"Via("GND", id="g", at=(10, 15))
Track("SIG", id="s", layer="F.Cu", pts=[(9, 15.43), (11, 15.43)], width=0.2)
"#;
    let f = b.judge(hole).facts();
    assert!(has(&f, "judge.hole") && !has(&f, "judge.clearance"), "{f:#?}");
    let edge = r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6, 0.1)], width=0.2)"#;
    assert!(has(&b.judge(edge).facts(), "judge.edge"));
    let l = pcbc_lang::layout_from_text(
        &b.dir,
        &format!("{PLACES}Keepout(\"K\", box=(7, 9, 9, 11), no=[\"tracks\"], layers=\"all\")\nTrack(\"SIG\", id=\"s\", layer=\"F.Cu\", pts=[(6, 10), (10, 10)], width=0.2)\n"),
    );
    let mut placed = b.placed.clone();
    placed.keepouts = l.core.keepouts.clone();
    let j = Judge::new(&b.design, b.compiled.as_ref(), &placed, &l.core);
    assert!(has(&j.facts(), "judge.keepout"), "{:#?}", j.facts());
}

/// Two pieces of one net nearer than the fab's clearance without touching: a sliver.
#[test]
fn a_same_net_sliver_is_found() {
    let b = load("");
    let sliver = r#"Track("SIG", id="a", layer="F.Cu", pts=[(6, 10), (6, 14)], width=0.2)
Track("SIG", id="b", layer="F.Cu", pts=[(6.25, 14), (6.25, 18)], width=0.2)
"#;
    assert!(has(&b.judge(sliver).facts(), "judge.sliver"));
    let apart = sliver.replace("6.25", "6.4");
    assert!(!has(&b.judge(&apart).facts(), "judge.sliver"));
}

/// A gap the net's own copper crosses is no sliver: an L whose first leg runs 0.07 mm above the pad its second leg turns
/// down into (the judge flagged it, refusing every such pad entry, until the bridge test). Cut the second leg short of
/// the pad and the same gap is bare laminate: a sliver. Fails when the bridge test is dropped or reads any copper.
#[test]
fn a_gap_its_own_copper_crosses_is_no_sliver() {
    let b = load("");
    let el = r#"Track("SIG", id="a", layer="F.Cu", pts=[(8, 9.58), (6, 9.58), (6, 10)], width=0.1)"#;
    assert!(!has(&b.judge(el).facts(), "judge.sliver"), "{:#?}", b.judge(el).facts());
    let cut = r#"Track("SIG", id="a", layer="F.Cu", pts=[(8, 9.58), (6, 9.58), (6, 9.6)], width=0.1)"#;
    assert!(has(&b.judge(cut).facts(), "judge.sliver"));
}

/// A GND pad on F.Cu reaches the B.Cu plane through a via: the net is one piece (the plane assumed whole).
#[test]
fn a_via_joins_the_plane() {
    let b = load("");
    let gnd_open = b.judge("").facts();
    assert!(gnd_open.iter().any(|f| f.code == "judge.open" && f.message.starts_with("GND ")), "{gnd_open:#?}");
    let stitched = r#"Track("GND", id="a", layer="F.Cu", pts=[(26, 10), (26, 12)])
Via("GND", id="v1", at=(26, 12))
Track("GND", id="b", layer="F.Cu", pts=[(6, 20), (6, 22)])
Via("GND", id="v2", at=(6, 22))
Track("GND", id="c", layer="F.Cu", pts=[(20, 20), (20, 23)])
Via("GND", id="v3", at=(20, 23))
"#;
    let f = b.judge(stitched).facts();
    assert!(!f.iter().any(|f| f.code == "judge.open" && f.message.starts_with("GND ")), "{f:#?}");
}

/// The resolution of core lines: an unknown net, a layer the profile has not, an unknown link.
#[test]
fn lines_that_do_not_resolve_are_facts_at_their_lines() {
    let b = load("");
    let bad = r#"Track("NOPE", id="a", layer="F.Cu", pts=[(1, 1), (2, 1)])
Track("SIG", id="b", layer="In1.Cu", pts=[(1, 1), (2, 1)])
Track("SIG", id="c", layer="F.Cu", pts=[(6, 10), (6, 12)], link="X.1->Y.2")
"#;
    let f = b.judge(bad).facts();
    for code in ["copper.net", "copper.layer", "copper.link"] {
        let x = f.iter().find(|x| x.code == code).unwrap_or_else(|| panic!("{code}: {f:#?}"));
        assert!(x.at.as_ref().is_some_and(|s| s.file == "layout.core.star"), "{x:?}");
    }
}

/// Every random edit judged incrementally equals a full judgement of the board it leaves (§24.4).
#[test]
fn incremental_judging_equals_a_full_judgement() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", amps = 0.5, temp_rise_c = 10, source = "t")
Path("SIG", "U1.B", "U4.A", vias_max = 1, source = "t")"#);
    let pool: Vec<&str> = vec![
        r#"Track("VIN", id="v", layer="F.Cu", pts=[(4, 10), (4, 7), (14, 7), (14, 10)], link="U1.A->U2.A")"#,
        r#"Track("VIN", id="t", layer="F.Cu", pts=[(24, 10), (24, 7), (14, 7)])"#,
        r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6, 20), (4, 20)], link="U1.B->U4.A")"#,
        r#"Track("OTHER", id="o", layer="F.Cu", pts=[(16, 10), (16, 12.35), (6.3, 12.35)], width=0.3)"#,
        r#"Via("SIG", id="x", at=(6, 15))"#,
        r#"Track("GND", id="g", layer="B.Cu", pts=[(6, 15), (9, 18)])"#,
        r#"Track("SIG", id="k", layer="F.Cu", pts=[(6, 10), (8, 11)], width=0.2)"#,
        r#"Via("GND", id="y", at=(26, 12))"#,
    ];
    let mut seed = 7u64;
    let mut next = |m: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % m
    };
    let mut on: Vec<bool> = vec![false; pool.len()];
    let text = |on: &[bool]| pool.iter().zip(on).filter(|(_, o)| **o).map(|(l, _)| format!("{l}\n")).collect::<String>();
    let mut inc = b.judge("");
    for step in 0..25 {
        let k = next(pool.len());
        let id = pool[k].split("id=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let mut change = Change::default();
        if on[k] {
            change.remove.push(id);
        } else {
            let core = b.core(pool[k]);
            let (copper, facts) = crate::resolve(&core.tracks, &core.vias, &b.design.nets.iter().map(|n| n.name.clone()).collect(), &inc.numbers);
            assert!(facts.is_empty());
            change.tracks = copper.tracks;
            change.vias = copper.vias;
        }
        on[k] = !on[k];
        inc.apply(change);
        let full = b.judge(&text(&on));
        let strip = |fs: Vec<Fact>| fs.into_iter().map(|f| (f.code, f.message, f.items)).collect::<Vec<_>>();
        assert_eq!(strip(inc.facts()), strip(full.facts()), "step {step}: {:?}", on);
        assert_eq!(inc.open(), full.open(), "step {step}");
    }
}

/// The index's bin is an engine parameter: three sizes, one judgement.
#[test]
fn the_cell_size_changes_no_finding() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", amps = 0.5, temp_rise_c = 10, source = "t")"#);
    let copper = b.core(
        r#"Track("VIN", id="v", layer="F.Cu", pts=[(4, 10), (4, 7), (14, 7), (14, 10)], link="U1.A->U2.A")
Track("OTHER", id="o", layer="F.Cu", pts=[(16, 10), (16, 7.3), (13, 7.3)], width=0.3)
Track("SIG", id="k", layer="F.Cu", pts=[(6, 10), (8, 11)], width=0.2)
"#,
    );
    let at = |cell| Judge::with_cell(&b.design, b.compiled.as_ref(), &b.placed, &copper, cell).facts();
    let base = at(crate::judge::CELL);
    assert!(!base.is_empty());
    assert_eq!(at(500_000), base);
    assert_eq!(at(8_000_000), base);
}

/// A line written by `lines` reads back as the decision it was.
#[test]
fn a_copper_line_reads_back() {
    let b = load("");
    let core = b.core(
        r#"Track("SIG", id="s", layer="F.Cu", pts=[(6, 10), (6.000001, 20)], width=0.25, link="U1.B->U4.A")
Via("SIG", id="v", at=(1.5, 2.25), drill=0.3, diameter=0.6, link="U1.B->U4.A")
"#,
    );
    let text = format!("{}\n{}\n", crate::lines::track_line(&core.tracks[0]), crate::lines::via_line(&core.vias[0]));
    let again = b.core(&text);
    let strip = |c: &LayoutCore| (c.tracks.iter().map(|t| (t.id.clone(), t.pts.clone(), t.width, t.link.clone())).collect::<Vec<_>>(), c.vias.iter().map(|v| (v.id.clone(), v.at_nm, v.drill, v.diameter)).collect::<Vec<_>>());
    assert_eq!(strip(&core), strip(&again));
}

/// A Path's length is its legs and each via's barrel (top of the upper copper to the bottom of the lower, as KiCad
/// measures, `pcbc-stage/tests/kat.rs`), and its verdicts pass or fail on it once every link is joined. Fails when the
/// barrel is left out, or a verdict passes an open Path.
#[test]
fn a_paths_length_and_vias_are_measured_with_their_barrels() {
    let b = load(r#"Path("SIG", "U1.B", "U4.A", length_mm = 16.5, vias_max = 1, source = "t")"#);
    let routed = r#"Track("SIG", id="a", layer="F.Cu", pts=[(6, 10), (8, 10), (8, 12)], link="U1.B->U4.A")
Via("SIG", id="v", at=(8, 12), link="U1.B->U4.A")
Track("SIG", id="b", layer="B.Cu", pts=[(8, 12), (8, 18)], link="U1.B->U4.A")
Via("SIG", id="w", at=(8, 18), link="U1.B->U4.A")
Track("SIG", id="c", layer="F.Cu", pts=[(8, 18), (8, 20), (4, 20)], link="U1.B->U4.A")
"#;
    let j = b.judge(routed);
    let barrel = j.numbers.barrel(0, 1);
    assert!((barrel - 1.6).abs() < 0.1, "the 2-layer stack top to bottom: {barrel}");
    let s = &j.nets["SIG"].links[&0];
    assert!(s.joined, "{:#?}", j.open());
    assert!((s.length_mm - (16.0 + 2.0 * barrel)).abs() < 1e-6, "{} against {}", s.length_mm, 16.0 + 2.0 * barrel);
    let mut v = b.verdicts.clone();
    crate::verdicts::refine(&mut v, &b.design, &j, &crate::verdicts::Kicad::default());
    let of = |p: pcbc_model::Property| v.iter().find(|x| x.req == "Path(SIG:U1.B>U4.A)" && x.property == p).unwrap().clone();
    assert_eq!(of(pcbc_model::Property::Length).status, pcbc_model::Status::Fail, "{:?}", of(pcbc_model::Property::Length));
    assert_eq!(of(pcbc_model::Property::Vias).status, pcbc_model::Status::Fail);
    assert_eq!(of(pcbc_model::Property::Topology).status, pcbc_model::Status::Pass, "{:?}", of(pcbc_model::Property::Topology));
    // Open: no pass, and the length is not judged yet.
    let mut v = b.verdicts.clone();
    crate::verdicts::refine(&mut v, &b.design, &b.judge(""), &crate::verdicts::Kicad::default());
    let of = |p: pcbc_model::Property| v.iter().find(|x| x.req == "Path(SIG:U1.B>U4.A)" && x.property == p).unwrap().clone();
    assert_eq!(of(pcbc_model::Property::Topology).status, pcbc_model::Status::Fail);
    assert_eq!(of(pcbc_model::Property::Length).status, pcbc_model::Status::NotChecked);
}

/// A net's clearance passes only on the finished net with KiCad's DRC run; a finding fails it.
#[test]
fn a_clearance_verdict_passes_only_on_a_finished_net() {
    let b = load(r#"NetReq("SIG", volts = 3.3, source = "t")
NetReq("OTHER", volts = 3.3, source = "t")"#);
    let routed = r#"Track("SIG", id="a", layer="F.Cu", pts=[(6, 10), (6, 18), (4, 18), (4, 20)])"#;
    let ran = crate::verdicts::Kicad { ran: true, ..Default::default() };
    let status = |copper: &str, k: &crate::verdicts::Kicad| {
        let mut v = b.verdicts.clone();
        crate::verdicts::refine(&mut v, &b.design, &b.judge(copper), k);
        v.iter().find(|x| x.req == "NetReq(SIG)" && x.property == pcbc_model::Property::Clearance).unwrap().status
    };
    assert_eq!(status(routed, &ran), pcbc_model::Status::Pass);
    assert_eq!(status("", &ran), pcbc_model::Status::NotChecked, "the net is open");
    assert_eq!(status(routed, &crate::verdicts::Kicad::default()), pcbc_model::Status::NotChecked, "KiCad did not run");
    let near = format!("{routed}\nTrack(\"OTHER\", id=\"o\", layer=\"F.Cu\", pts=[(16, 10), (16, 15), (6.2, 15)], width=0.2)\n");
    assert_eq!(status(&near, &ran), pcbc_model::Status::Fail);
    // KiCad's items fail it with their numbers: its measure is KiCad's nearest, on KiCad's items.
    let item = |actual: f64, u: &str| crate::verdicts::Clearance { nets: vec!["SIG".into(), "OTHER".into()], required_mm: Some(0.2), actual_mm: Some(actual), uuids: vec![u.into()], words: format!("{actual} at {u}") };
    let found = crate::verdicts::Kicad { ran: true, clearance_nets: ["SIG".to_string()].into(), clearances: vec![item(0.15, "far"), item(0.1, "near")], ..Default::default() };
    let mut v = b.verdicts.clone();
    crate::verdicts::refine(&mut v, &b.design, &b.judge(routed), &found);
    let c = v.iter().find(|x| x.req == "NetReq(SIG)" && x.property == pcbc_model::Property::Clearance).unwrap();
    assert_eq!(c.status, pcbc_model::Status::Fail);
    let m = c.evidence.iter().find(|m| m.breaks()).expect("a measure that fails it");
    assert_eq!((m.measured.as_ref().map(|q| q.value), m.limit.as_ref().map(|q| q.value), m.items.clone()), (Some(0.1), Some(0.2), vec!["near".to_string()]));
}

/// Two links of one amps= path meet at their shared station's pad only where all their copper's contact lies inside
/// it (§25.6): run together out of the pad, they meet outside it (one trunk, two currents), and so does the turn
/// that leaves at the pad's edge, its copper still on the first link's. Fails when same-direction legs count as
/// meeting at the pad.
#[test]
fn two_links_leaving_a_pad_together_meet_outside_it() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", "U3.A", amps = 0.1, temp_rise_c = 10, source = "t")"#);
    let first = r#"Track("VIN", id="a", layer="F.Cu", pts=[(4, 10), (4, 7), (14, 7), (14, 10)], link="U1.A->U2.A")"#;
    // The second link leaves U2.1 north along the first for its first leg (to the pad's edge), then turns away: the only
    // meeting outside a pad is that run together.
    let together = format!(
        "{first}\nTrack(\"VIN\", id=\"b\", layer=\"F.Cu\", pts=[(14, 10), (14, 9.7), (15.7, 8), (24, 8), (24, 10)], link=\"U2.A->U3.A\")\n"
    );
    let f = b.judge(&together).facts();
    let j: Vec<&Vec<String>> = errors_of(&f, "judge.junction").into_iter().map(|f| &f.items).collect();
    assert_eq!(j, [&["a leg 3", "b leg 1"], &["a leg 3", "b leg 2"]], "{f:#?}");
    let apart = format!("{first}\nTrack(\"VIN\", id=\"b\", layer=\"F.Cu\", pts=[(14, 10), (14, 12), (24, 12), (24, 10)], link=\"U2.A->U3.A\")\n");
    let f = b.judge(&apart).facts();
    assert!(!has(&f, "judge.junction"), "{f:#?}");
}

/// The tee disc lets the trunk start a little off the leads' meeting point while its copper's contact with the leads
/// stays inside the disc, never farther (§25.6). The disc is (c + w) / (2 sin 22.5°) − c for the copper at the point:
/// here c = 0.1 mm and the leads 0.3 mm wide, so r = 0.4 / 0.765367 − 0.1 = 0.422626 mm. The leads meet head on at
/// (20, 18) along y = 18, the trunk leaves north from (20 + δ, 18); its contact with the east lead reaches
/// (20 + δ + 0.15, 18 − 0.15), inside the disc while (δ + 0.15)² + 0.15² ≤ r², δ ≤ 0.245111 mm. Fails when the disc
/// has no radius, or when it is the compiled width's alone.
#[test]
fn the_trunk_may_start_inside_the_tee_disc() {
    let b = load(r#"Path("VIN", "J1.V", "U2.A", amps = 0.2, temp_rise_c = 10, source = "t")"#);
    let t = &b.judge("").numbers.tees[0];
    assert_eq!((t.clearance, t.radius_for(300_000)), (100_000, 422_626));
    let leads = r#"Track("VIN", id="a", layer="F.Cu", pts=[(18, 20), (18, 18), (20, 18)], width=0.3, link="J1.1->tee(J1.V)")
Track("VIN", id="b", layer="F.Cu", pts=[(22, 20), (22, 18), (20, 18)], width=0.3, link="J1.3->tee(J1.V)")
"#;
    let trunk = |x: &str| {
        format!("{leads}Track(\"VIN\", id=\"t\", layer=\"F.Cu\", pts=[({x}, 18), ({x}, 16), (14, 16), (14, 10)], width=0.3, link=\"J1.V->U2.A\")\n")
    };
    let f = b.judge(&trunk("20.24")).facts();
    assert!(!has(&f, "judge.junction") && !has(&f, "judge.tee"), "{f:#?}");
    let f = b.judge(&trunk("20.25")).facts();
    let j: Vec<&Vec<String>> = errors_of(&f, "judge.junction").into_iter().map(|f| &f.items).collect();
    assert_eq!(j, [&["b leg 2", "t leg 1"]], "{f:#?}");
}

/// A copper line that cannot be the decision it says is refused at its line: a repeated point, a point finer than a
/// nanometre, a second line with one id.
#[test]
fn the_language_refuses_a_copper_line_it_cannot_lay() {
    let b = load("");
    let facts = |text: &str| pcbc_lang::layout_from_text(&b.dir, text).facts.into_iter().map(|f| f.code).collect::<Vec<_>>();
    assert_eq!(facts(r#"Track("SIG", id="a", layer="F.Cu", pts=[(1, 1), (1, 1), (2, 1)])"#), ["copper.point"]);
    assert_eq!(facts(r#"Track("SIG", id="a", layer="F.Cu", pts=[(1.0000001, 1), (2, 1)])"#), ["copper.point"]);
    assert_eq!(facts("Track(\"SIG\", id=\"a\", layer=\"F.Cu\", pts=[(1, 1), (2, 1)])\nVia(\"SIG\", id=\"a\", at=(2, 1))\n"), ["copper.duplicate"]);
    assert_eq!(facts(r#"Via("SIG", id="v", at=(2, 1), drill=0.6, diameter=0.5)"#), ["copper.via"]);
    assert_eq!(facts(r#"Track("SIG", id="a", layer="F.Cu", pts=[(1, 1), (2, 1)], link="U1.B")"#), ["copper.link"]);
    assert!(facts(r#"Track("SIG", id="a", layer="F.Cu", pts=[(1, 1), (2, 1)], width=0.2, link="U1.B->U4.A")"#).is_empty());
}

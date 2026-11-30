//! Known-answer tests of the copper's KiCad rules (docs/kicad-kat.md, docs/rust-architecture.md §24.5): the smallest
//! board that asks `kicad-cli pcb drc` one question, written here by hand (never by pcbc's emitter, so each verdict is
//! KiCad's alone), judged under the rule text pcbc writes (`pcbc_judge::dru`'s functions). Each case pins the rule's
//! findings on a board that breaks it and one that does not. Slow tier: `cargo test --release -- --ignored`.

use pcbc_ext::{BoardFiles, DrcItem, Input, KicadCli};
use pcbc_judge::dru;
use pcbc_kicad::dru::{dru_text, Rule};

fn uuid(k: &str) -> String {
    pcbc_model::uid("kat", k)
}

/// A hand-written board: nets, footprints with inline pads, tracks, vias, groups.
struct Board {
    four: bool,
    nets: Vec<String>,
    items: Vec<String>,
    n: usize,
}

impl Board {
    fn new(four: bool) -> Board {
        Board { four, nets: Vec::new(), items: Vec::new(), n: 0 }
    }

    fn net(&mut self, n: &str) {
        if !self.nets.iter().any(|x| x == n) {
            self.nets.push(n.to_string());
        }
    }

    fn id(&mut self) -> String {
        self.n += 1;
        uuid(&format!("i{}", self.n))
    }

    /// An SMD pad (or a plated through-hole one, `drill`) as a one-pad footprint at (x, y), mm.
    fn pad(&mut self, reference: &str, at: (f64, f64), size: (f64, f64), net: &str, drill: Option<f64>) {
        self.net(net);
        let (fid, pid) = (self.id(), self.id());
        let pad = match drill {
            None => format!("(pad \"1\" smd rect (at 0 0) (size {} {}) (layers \"F.Cu\" \"F.Mask\") (net \"{net}\") (uuid \"{pid}\"))", size.0, size.1),
            Some(d) => format!("(pad \"1\" thru_hole circle (at 0 0) (size {} {}) (drill {d}) (layers \"*.Cu\" \"*.Mask\") (net \"{net}\") (uuid \"{pid}\"))", size.0, size.1),
        };
        self.items.push(format!(
            "(footprint \"kat:P\" (layer \"F.Cu\") (uuid \"{fid}\") (at {} {}) (property \"Reference\" \"{reference}\" (at 0 -2) (layer \"F.Fab\") (hide yes) (effects (font (size 1 1) (thickness 0.15)))) (attr smd) {pad})",
            at.0, at.1
        ));
    }

    /// A track (x0, y0)-(x1, y1), mm; its uuid.
    fn track(&mut self, a: (f64, f64), b: (f64, f64), w: f64, layer: &str, net: &str) -> String {
        self.net(net);
        let id = self.id();
        self.items.push(format!(
            "(segment (start {} {}) (end {} {}) (width {w}) (layer \"{layer}\") (net \"{net}\") (uuid \"{id}\"))",
            a.0, a.1, b.0, b.1
        ));
        id
    }

    fn via(&mut self, at: (f64, f64), size: f64, drill: f64, net: &str) -> String {
        self.net(net);
        let id = self.id();
        self.items.push(format!(
            "(via (at {} {}) (size {size}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\") (net \"{net}\") (uuid \"{id}\"))",
            at.0, at.1
        ));
        id
    }

    fn group(&mut self, name: &str, members: &[String]) {
        let id = self.id();
        self.items.push(format!(
            "(group \"{name}\" (uuid \"{id}\") (members {}))",
            members.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(" ")
        ));
    }

    fn text(&self) -> String {
        let copper = if self.four {
            "(0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal)"
        } else {
            "(0 \"F.Cu\" signal) (2 \"B.Cu\" signal)"
        };
        let mut s = format!(
            "(kicad_pcb (version 20260206) (generator \"kat\") (generator_version \"0\") (general (thickness 1.6)) (paper \"A4\")\n (layers {copper} (25 \"Edge.Cuts\" user) (5 \"F.SilkS\" user \"F.Silkscreen\") (1 \"F.Mask\" user) (3 \"B.Mask\" user) (31 \"F.CrtYd\" user \"F.Courtyard\") (35 \"F.Fab\" user))\n (setup (pad_to_mask_clearance 0))\n (net 0 \"\")\n"
        );
        for (k, n) in self.nets.iter().enumerate() {
            s.push_str(&format!(" (net {} \"{n}\")\n", k + 1));
        }
        s.push_str(&format!(" (gr_rect (start 0 0) (end 60 40) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"{}\"))\n", uuid("edge")));
        for i in &self.items {
            s.push(' ');
            s.push_str(i);
            s.push('\n');
        }
        s.push_str(")\n");
        s
    }
}

/// KiCad's defaults with the library checks off and the board's own minimums low, so only the rules under test fire.
const PROJECT: &str = r#"{
  "board": { "design_settings": { "defaults": {}, "rules": { "min_clearance": 0.01, "min_track_width": 0.05, "min_connection": 0.0, "min_via_diameter": 0.2, "min_via_annular_width": 0.01, "min_through_hole_diameter": 0.1, "min_hole_clearance": 0.01, "min_hole_to_hole": 0.01, "min_copper_edge_clearance": 0.01, "min_silk_clearance": 0.0 },
    "rule_severities": { "lib_footprint_issues": "ignore", "lib_footprint_mismatch": "ignore", "track_dangling": "ignore", "footprint_type_mismatch": "ignore" } } },
  "meta": { "filename": "kat.kicad_pro", "version": 3 },
  "net_settings": { "classes": [ { "name": "Default", "clearance": 0.01, "track_width": 0.1, "via_diameter": 0.6, "via_drill": 0.3 } ], "meta": { "version": 4 }, "netclass_patterns": [] }
}
"#;

fn drc(board: &Board, rules: &[Rule]) -> Vec<DrcItem> {
    drc_in(board, PROJECT, "", rules)
}

/// DRC of `board` under `project`, with the owner's rules text `owner` above `rules` in the rules file.
fn drc_in(board: &Board, project: &str, owner: &str, rules: &[Rule]) -> Vec<DrcItem> {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let dru = dru_text("kat", &{
        let mut v = vec![Rule::canary("CANARY")];
        v.extend(rules.iter().cloned());
        v
    })
    .replacen("(version 1)\n", &format!("(version 1)\n{owner}"), 1);
    let mut b = board.text();
    // The canary's footprint.
    b = b.replacen(
        " (net 0 \"\")\n",
        &format!(
            " (net 0 \"\")\n (footprint \"kat:C\" (layer \"F.Cu\") (uuid \"{}\") (at 58 38) (property \"Reference\" \"CANARY\" (at 0 -2) (layer \"F.Fab\") (hide yes) (effects (font (size 1 1) (thickness 0.15)))) (attr smd) (pad \"1\" smd rect (at 0 0) (size 0.5 0.5) (layers \"F.Cu\") (uuid \"{}\")))\n",
            uuid("canary"),
            uuid("canary-pad")
        ),
        1,
    );
    let files = [("kat.kicad_pcb", b.into_bytes()), ("kat.kicad_pro", project.as_bytes().to_vec()), ("kat.kicad_dru", dru.into_bytes())];
    let report = cli
        .pcb_drc(&BoardFiles { board: "kat.kicad_pcb", files: files.iter().map(|(n, b)| Input { name: n, bytes: b }).collect() }, false)
        .expect("drc");
    let canary = report.violations.iter().any(|v| v.description.contains("rule 'pcbc_canary'"));
    assert!(canary, "KiCad dropped the rules file: {:#?}", report.violations);
    report.violations.into_iter().filter(|v| !v.description.contains("pcbc_canary")).collect()
}

/// How many findings name rule `name`.
fn fired(items: &[DrcItem], name: &str) -> usize {
    items.iter().filter(|v| v.description.contains(&format!("rule '{name}'"))).count()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// Clearance per class pair holds on its side of the board only: `(layer outer)` on F.Cu, `(layer inner)` on In1.Cu.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_clearance_by_class_pair_and_side() {
    let mut b = Board::new(true);
    // On each layer an HV and an LV track 0.3 mm apart, edge to edge.
    b.track((5.0, 5.0), (25.0, 5.0), 0.2, "F.Cu", "HV");
    b.track((5.0, 5.5), (25.0, 5.5), 0.2, "F.Cu", "LV");
    b.track((5.0, 10.0), (25.0, 10.0), 0.2, "In1.Cu", "HV");
    b.track((5.0, 10.5), (25.0, 10.5), 0.2, "In1.Cu", "LV");
    let (hv, lv) = (s(&["HV"]), s(&["LV"]));
    let outer = |v| dru::clearance("c_outer", &hv, &lv, v, Some("outer"), false, "kat");
    let inner = |v| dru::clearance("c_inner", &hv, &lv, v, Some("inner"), false, "kat");
    let r = drc(&b, &[outer(500_000), inner(200_000)]);
    assert_eq!((fired(&r, "c_outer"), fired(&r, "c_inner")), (1, 0), "{r:#?}");
    let r = drc(&b, &[outer(200_000), inner(500_000)]);
    assert_eq!((fired(&r, "c_outer"), fired(&r, "c_inner")), (0, 1), "{r:#?}");
    // A class with itself: two nets of one class.
    let mut c = Board::new(false);
    c.track((5.0, 5.0), (25.0, 5.0), 0.2, "F.Cu", "A1");
    c.track((5.0, 5.5), (25.0, 5.5), 0.2, "F.Cu", "A2");
    let a = s(&["A1", "A2"]);
    let r = drc(&c, &[dru::clearance("same", &a, &a, 500_000, None, false, "kat")]);
    assert_eq!(fired(&r, "same"), 1, "{r:#?}");
}

/// The copper-to-copper variant leaves a pad out; the pad variant takes a pad and copper but never two pads; the
/// copper-to-pad floor likewise.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_clearance_by_item_kind() {
    let mut b = Board::new(false);
    // A pad of HV and an LV track 0.3 mm apart; two pads of HV and LV (two parts) 0.3 mm apart.
    b.pad("U1", (10.0, 10.0), (1.0, 1.0), "HV", None);
    b.track((9.0, 10.8), (14.0, 10.8), 0.2, "F.Cu", "LV");
    b.pad("U2", (20.0, 10.0), (1.0, 1.0), "HV", None);
    b.pad("U3", (21.3, 10.0), (1.0, 1.0), "LV", None);
    let (hv, lv) = (s(&["HV"]), s(&["LV"]));
    let r = drc(
        &b,
        &[
            dru::clearance("no_pad", &hv, &lv, 500_000, None, false, "kat"),
            dru::clearance("with_pad", &hv, &lv, 500_000, None, true, "kat"),
        ],
    );
    assert_eq!((fired(&r, "no_pad"), fired(&r, "with_pad")), (0, 1), "{r:#?}");
    let r = drc(&b, &[dru::copper_to_pad(400_000, "kat")]);
    assert_eq!(fired(&r, "copper_to_pad"), 1, "the pad and the track, not the two pads: {r:#?}");
}

/// Clearance findings naming `text` in their rule.
fn clearance_naming(items: &[DrcItem], text: &str) -> usize {
    items.iter().filter(|v| v.kind == "clearance" && v.description.contains(text)).count()
}

/// A compiled rule lowers nothing the owner's project holds (§34.5): a VIN and a GND track `gap` apart, edge to edge.
/// Each case first shows KiCad's answer under his project alone, then that pcbc's floor rule written after it replaces
/// his number (KiCad takes the last matching rule, over his classes and his board minimum too), then that the rule as
/// his project takes it (`rules::for_owner`) holds his number again. His own laxer rule on the items still governs his
/// class there, as it did before.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_a_compiled_rule_lowers_nothing_of_the_owners() {
    use pcbc_verify::rules::{for_owner, owner_rules, Owner};
    let board = |gap: f64| {
        let mut b = Board::new(false);
        b.track((5.0, 5.0), (25.0, 5.0), 0.2, "F.Cu", "VIN");
        b.track((5.0, 5.2 + gap), (25.0, 5.2 + gap), 0.2, "F.Cu", "GND");
        b
    };
    let floor = || vec![dru::copper_to_copper(127_000, "kat")];
    let owner = |text: &str, classes: Vec<pcbc_verify::project::OwnerClass>, minimum: Option<f64>| Owner { classes, minimum, rules: owner_rules(&format!("(version 1)\n{text}")) };
    // His rule holding VIN at 0.6 mm, against a 0.3 mm gap.
    let wide = "(rule \"owner VIN wide\" (constraint clearance (min 0.6mm)) (condition \"A.NetName == 'VIN'\"))\n";
    let b = board(0.3);
    assert_eq!(clearance_naming(&drc_in(&b, PROJECT, wide, &[]), "rule 'owner VIN wide'"), 1);
    assert_eq!(clearance_naming(&drc_in(&b, PROJECT, wide, &floor()), ""), 0, "the floor written after his rule replaces it");
    let r = drc_in(&b, PROJECT, wide, &for_owner(floor(), &owner(wide, vec![], None)));
    assert_eq!((clearance_naming(&r, ""), clearance_naming(&r, "in the owner's rule owner VIN wide")), (1, 1), "{r:#?}");
    // His class Power at 0.2 mm on VIN, against a 0.15 mm gap.
    let powered = PROJECT
        .replace(r#""netclass_patterns": []"#, r#""netclass_patterns": [ { "netclass": "Power", "pattern": "VIN" } ]"#)
        .replace(r#""classes": [ "#, r#""classes": [ { "name": "Power", "priority": 0, "clearance": 0.2, "track_width": 0.1, "via_diameter": 0.6, "via_drill": 0.3 }, "#);
    let b = board(0.15);
    assert_eq!(clearance_naming(&drc_in(&b, &powered, "", &[]), "netclass 'Power'"), 1);
    assert_eq!(clearance_naming(&drc_in(&b, &powered, "", &floor()), ""), 0, "the floor replaces his class's number");
    let power = || pcbc_verify::project::owner_classes(&powered);
    let r = drc_in(&b, &powered, "", &for_owner(floor(), &owner("", power(), None)));
    assert_eq!((clearance_naming(&r, ""), clearance_naming(&r, "in the owner's net class Power")), (1, 1), "{r:#?}");
    // His own rule relaxing VIN to 0.1 mm governs his class there: no finding before, none after.
    let lax = "(rule \"owner VIN lax\" (constraint clearance (min 0.1mm)) (condition \"A.NetName == 'VIN'\"))\n";
    assert_eq!(clearance_naming(&drc_in(&b, &powered, lax, &[]), ""), 0);
    assert_eq!(clearance_naming(&drc_in(&b, &powered, lax, &for_owner(floor(), &owner(lax, power(), None))), ""), 0);
    // VIN in two of his classes, Lo (priority 0, 0.15 mm) and Hi (priority 1, 0.3 mm): Lo governs it, so a 0.2 mm gap
    // passes his DRC, and passes under the rule as his project takes it (Hi, which VIN also takes, holds it nowhere).
    let two = PROJECT
        .replace(r#""netclass_patterns": []"#, r#""netclass_patterns": [ { "netclass": "Lo", "pattern": "VIN" }, { "netclass": "Hi", "pattern": "V*" } ]"#)
        .replace(
            r#""classes": [ "#,
            r#""classes": [ { "name": "Lo", "priority": 0, "clearance": 0.15, "track_width": 0.1, "via_diameter": 0.6, "via_drill": 0.3 }, { "name": "Hi", "priority": 1, "clearance": 0.3, "track_width": 0.1, "via_diameter": 0.6, "via_drill": 0.3 }, "#,
        );
    let b2 = board(0.2);
    assert_eq!(clearance_naming(&drc_in(&b2, &two, "", &[]), ""), 0, "Lo governs VIN");
    let classes = pcbc_verify::project::owner_classes(&two);
    assert_eq!(clearance_naming(&drc_in(&b2, &two, "", &for_owner(floor(), &owner("", classes.clone(), None))), ""), 0);
    assert_eq!(clearance_naming(&drc_in(&board(0.14), &two, "", &for_owner(floor(), &owner("", classes, None))), "in the owner's net class Lo"), 1);
    // His board minimum at 0.2 mm, against the 0.15 mm gap.
    let minimum = PROJECT.replace(r#""min_clearance": 0.01"#, r#""min_clearance": 0.2"#);
    assert_eq!(clearance_naming(&drc_in(&b, &minimum, "", &[]), "board minimum"), 1);
    assert_eq!(clearance_naming(&drc_in(&b, &minimum, "", &floor()), ""), 0, "the floor replaces his board minimum");
    let r = drc_in(&b, &minimum, "", &for_owner(floor(), &owner("", vec![], Some(0.2))));
    assert_eq!((clearance_naming(&r, ""), clearance_naming(&r, "in the owner's board minimum clearance")), (1, 1), "{r:#?}");
}

/// A link's width per layer through its group: only its group's tracks on that layer; the band's max too.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_width_by_group_and_layer() {
    let mut b = Board::new(false);
    let f = b.track((5.0, 5.0), (15.0, 5.0), 0.2, "F.Cu", "P");
    let bb = b.track((15.0, 5.0), (25.0, 5.0), 0.2, "B.Cu", "P");
    b.via((15.0, 5.0), 0.6, 0.3, "P");
    b.track((5.0, 10.0), (25.0, 10.0), 0.2, "F.Cu", "P");
    b.group("pcbc:link:P:U1.1>U2.1", &[f, bb]);
    let wide = b.track((5.0, 20.0), (25.0, 20.0), 0.5, "F.Cu", "Q");
    b.group("pcbc:link:Q:U3.1>U4.1", &[wide]);
    let r = drc(
        &b,
        &[
            dru::width("pcbc:link:P:U1.1>U2.1", "F.Cu", 400_000, None, "kat"),
            dru::width("pcbc:link:Q:U3.1>U4.1", "F.Cu", 300_000, Some(400_000), "kat"),
        ],
    );
    assert_eq!(fired(&r, "width pcbc:link:P:U1.1>U2.1 F.Cu"), 1, "{r:#?}");
    assert_eq!(fired(&r, "width pcbc:link:Q:U3.1>U4.1 F.Cu"), 1, "{r:#?}");
}

/// A link's layers through its group (KAT 3a's assertion).
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_layers_by_group() {
    let mut b = Board::new(false);
    let f = b.track((5.0, 5.0), (15.0, 5.0), 0.2, "F.Cu", "P");
    let bb = b.track((15.0, 5.0), (25.0, 5.0), 0.2, "B.Cu", "P");
    b.via((15.0, 5.0), 0.6, 0.3, "P");
    b.group("pcbc:link:P:U1.1>U2.1", &[f, bb]);
    let r = drc(&b, &[dru::layers("pcbc:link:P:U1.1>U2.1", &s(&["F.Cu"]), "kat")]);
    assert_eq!(fired(&r, "layers pcbc:link:P:U1.1>U2.1"), 1, "{r:#?}");
}

/// 0/45/90 as one assertion on integer nm (KAT 3c), and an extra declared direction.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_angles_with_an_extra_direction() {
    let mut b = Board::new(false);
    b.track((5.0, 5.0), (15.0, 5.0), 0.2, "F.Cu", "A");
    b.track((5.0, 10.0), (10.0, 15.0), 0.2, "F.Cu", "B");
    b.track((20.0, 10.0), (26.0, 13.0), 0.2, "F.Cu", "C");
    let r = drc(&b, &[dru::angles(&[])]);
    assert_eq!(fired(&r, "track_angles"), 1, "{r:#?}");
    let r = drc(&b, &[dru::angles(&[(2, 1)])]);
    assert_eq!(fired(&r, "track_angles"), 0, "{r:#?}");
}

/// A Path's vias and its length through its links' groups.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_via_count_and_length_by_group() {
    let mut b = Board::new(false);
    let a = b.track((5.0, 5.0), (15.0, 5.0), 0.2, "F.Cu", "P");
    let v1 = b.via((15.0, 5.0), 0.6, 0.3, "P");
    let bb = b.track((15.0, 5.0), (25.0, 5.0), 0.2, "B.Cu", "P");
    let v2 = b.via((25.0, 5.0), 0.6, 0.3, "P");
    let c = b.track((25.0, 5.0), (35.0, 5.0), 0.2, "F.Cu", "P");
    // The net's other copper, with a via of its own, in no group.
    b.track((5.0, 15.0), (10.0, 15.0), 0.2, "F.Cu", "P");
    b.via((10.0, 15.0), 0.6, 0.3, "P");
    b.track((10.0, 15.0), (15.0, 15.0), 0.2, "B.Cu", "P");
    b.group("pcbc:link:P:U1.1>U2.1", &[a, v1, bb, v2, c]);
    let g = s(&["pcbc:link:P:U1.1>U2.1", "pcbc:neck:P:U1.1>U2.1"]);
    let r = drc(&b, &[dru::via_count("p", &g, 1, "kat"), dru::length("p", &g, 20.0, "kat")]);
    assert_eq!((fired(&r, "vias p"), fired(&r, "length p")), (1, 1), "{r:#?}");
    // KiCad's length counts each via's barrel, top of the upper copper to the bottom of the lower (1.58 mm on its
    // default 1.6 mm two-layer stack): 30 mm of track and two vias is 33.16 mm, so the judge counts the barrels too.
    let r = drc(&b, &[dru::length("p", &g, 31.0, "kat")]);
    assert!(r.iter().any(|v| v.description.contains("actual 33.1600 mm")), "{r:#?}");
    let r = drc(&b, &[dru::via_count("p", &g, 2, "kat"), dru::length("p", &g, 33.2, "kat")]);
    assert_eq!((fired(&r, "vias p"), fired(&r, "length p")), (0, 0), "the group's two vias and 33.16 mm, not the net's: {r:#?}");
}

/// A via joined on one layer only is an error under the rule (KAT 4); a via's hole keeps its own number from other
/// nets' copper and from another via's hole, after a larger general rule (the last matching rule wins).
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_vias_dangling_and_their_holes() {
    let mut b = Board::new(false);
    b.track((5.0, 5.0), (10.0, 5.0), 0.2, "F.Cu", "P");
    b.via((10.0, 5.0), 0.6, 0.3, "P");
    let r = drc(&b, &[dru::via_dangling()]);
    assert!(r.iter().any(|v| v.kind == "via_dangling" && v.severity == "error"), "{r:#?}");
    let general = || Rule::min("pth", "hole_clearance", 0.3, "", "kat");
    let general_h2h = || Rule::min("pad_h2h", "hole_to_hole", 0.45, "", "kat");
    // A via whose hole edge is 0.25 mm from another net's track: under the general 0.3, over the via's 0.2.
    let mut c = Board::new(false);
    c.via((10.0, 10.0), 0.4, 0.3, "P");
    c.track((5.0, 10.5), (15.0, 10.5), 0.2, "F.Cu", "Q");
    // Two vias of two nets whose holes are 0.3 mm apart: under the general 0.45, over the via's 0.2.
    c.via((30.0, 10.0), 0.4, 0.3, "P");
    c.via((30.6, 10.0), 0.4, 0.3, "Q");
    let r = drc(&c, &[general(), general_h2h(), dru::via_hole(200_000, "kat"), dru::via_hole_to_hole(200_000, "kat")]);
    assert_eq!((fired(&r, "pth"), fired(&r, "pad_h2h")), (0, 0), "{r:#?}");
    assert_eq!((fired(&r, "via_hole"), fired(&r, "via_hole_to_hole")), (0, 0), "{r:#?}");
    // At 0.28 and 0.35: the track 0.25 mm from the first via's hole, and each of the two vias' holes 0.25 mm from the
    // other's land; the two holes 0.3 mm apart.
    let r = drc(&c, &[general(), general_h2h(), dru::via_hole(280_000, "kat"), dru::via_hole_to_hole(350_000, "kat")]);
    assert_eq!((fired(&r, "via_hole"), fired(&r, "via_hole_to_hole")), (3, 1), "{r:#?}");
}

/// The pinned KiCad reads a `track_angle` constraint written in degrees and judges a corner by it: the corner of
/// (5, 5)–(10, 5) and (10, 5)–(6, 9) is 45° (by hand: the legs leave the corner along (−5, 0) and (−4, 4), cos =
/// 20 / (5 · 4√2) = 1/√2), under `min 100deg`, reported once from each track, and the canary shows the file was read.
/// (KiCad 10.0.6 dropped such a file whole.) pcbc judges the bend itself (direction §0.7; docs/rust-architecture.md
/// §24.5); whether KiCad's rule becomes a second method is decided at M4 (§32.17).
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_track_angle_reads_in_degrees() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let mut b = Board::new(false);
    b.track((5.0, 5.0), (10.0, 5.0), 0.2, "F.Cu", "A");
    b.track((10.0, 5.0), (6.0, 9.0), 0.2, "F.Cu", "A");
    let probe = Rule { name: "ang".into(), constraint: "track_angle (min 100deg)".into(), layer: None, condition: "A.Type == 'Track'".into(), source: "kat".into(), severity: None };
    let dru = dru_text("kat", &[Rule::canary("CANARY"), probe]);
    let text = b.text().replacen(
        " (net 0 \"\")\n",
        &format!(" (net 0 \"\")\n (footprint \"kat:C\" (layer \"F.Cu\") (uuid \"{}\") (at 58 38) (property \"Reference\" \"CANARY\" (at 0 -2) (layer \"F.Fab\") (hide yes) (effects (font (size 1 1) (thickness 0.15)))) (attr smd) (pad \"1\" smd rect (at 0 0) (size 0.5 0.5) (layers \"F.Cu\") (uuid \"{}\")))\n", uuid("canary"), uuid("canary-pad")),
        1,
    );
    let files = [("kat.kicad_pcb", text.into_bytes()), ("kat.kicad_pro", PROJECT.as_bytes().to_vec()), ("kat.kicad_dru", dru.into_bytes())];
    let r = cli.pcb_drc(&BoardFiles { board: "kat.kicad_pcb", files: files.iter().map(|(n, b)| Input { name: n, bytes: b }).collect() }, false).unwrap();
    assert!(r.violations.iter().any(|v| v.description.contains("pcbc_canary")), "the file was dropped: {:#?}", r.violations);
    let angles: Vec<&str> = r.violations.iter().filter(|v| v.kind == "track_angle").map(|v| v.description.as_str()).collect();
    assert_eq!(angles, ["Track angle (rule 'ang' min angle 100.000°; actual 45.000°)"; 2], "{:#?}", r.violations);
}

/// KiCad reads a net as a differential pair member as `pcbc_model::pairs::dp_member` does (the reading compile's
/// `pair.kicad_unrecognised` takes): a rule on
/// `A.inDiffPair('*')` fires on the tracks of the names pcbc keeps or gives (`/USB_DP`, `/DP`, `/X_P`, their partners),
/// not on `/DPLUS`/`/DMINUS`, and not on a member whose partner is not on the board (`/Q_P`).
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kat_pair_names_as_kicad_reads_them() {
    let names = ["/USB_DP", "/USB_DN", "/DP", "/DN", "/X_P", "/X_N", "/DPLUS", "/DMINUS", "/Q_P"];
    let mut b = Board::new(false);
    for (k, n) in names.iter().enumerate() {
        let y = 3.0 + 3.0 * k as f64;
        b.track((5.0, y), (25.0, y), 0.2, "F.Cu", n);
    }
    let rule = Rule {
        name: "in_pair".into(),
        constraint: "track_width (min 5mm)".into(),
        layer: None,
        condition: "A.inDiffPair('*')".into(),
        source: "kat".into(),
        severity: None,
    };
    let r = drc(&b, &[rule]);
    let fired: std::collections::BTreeSet<String> = r
        .iter()
        .filter(|v| v.description.contains("rule 'in_pair'"))
        .flat_map(|v| v.items.iter().filter_map(|i| Some(i[i.find('[')? + 1..i.find(']')?].to_string())).collect::<Vec<_>>())
        .collect();
    let expect: std::collections::BTreeSet<String> = names
        .iter()
        .filter(|n| pcbc_model::pairs::dp_member(n).is_some_and(|(_, partner)| names.contains(&partner.as_str())))
        .map(|n| n.to_string())
        .collect();
    assert_eq!(expect.len(), 6, "{expect:?}");
    assert_eq!(fired, expect, "{r:#?}");
}

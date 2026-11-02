//! The silk pass on boards written as Starlark (direction §4c re-evaluated, docs/rust-architecture.md §20): each test
//! states one rule and fails when the code that holds it is reverted.

use crate::tests::{board, pose, run_with, IC_MOD, RAIL};
use crate::Output;
use pcbc_model::layout::{mm, BoardPrim, Rect};

const LED_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "LED" (symbol "LED_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1"))
    (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;

/// A 0603 LED: pads 1.5 mm apart, a body box between them.
const LED_MOD: &str = r#"(footprint "LED0603" (property "LCSC Part" "C7")
  (fp_rect (start -0.8 -0.4) (end 0.8 0.4) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -0.75 0) (size 0.8 0.8) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0.75 0) (size 0.8 0.8) (layers "F.Cu" "F.Mask")))"#;

const LED_PART: &str = r#"part = Component(name = "LED0603", prefix = "D", device = "led", mpn = "LED0603", manufacturer = "Acme", lcsc = "C7")"#;

fn led_files() -> Vec<(&'static str, &'static str)> {
    vec![("parts/led/part.star", LED_PART), ("parts/led/led.kicad_sym", LED_SYM), ("parts/led/led.kicad_mod", LED_MOD)]
}

/// The standard test board with an LED from the IC's output to ground.
fn led_board() -> String {
    board("LED = part(\"parts/led\")\nLED(\"D1\", A = OUT, K = GND)", RAIL)
}

/// IC_MOD with one more silk drawing before its pads.
fn ic_with(drawing: &str) -> String {
    IC_MOD.replacen("  (pad \"1\"", &format!("  {drawing}\n  (pad \"1\""), 1)
}

/// Every pad's copper and every part's courtyard in the frame, from the board the run wrote.
struct Placed {
    pads: Vec<(String, String, Rect)>,
    bodies: Vec<(String, Rect)>,
}

fn placed(out: &Output, design_board: &str, more: &[(&str, &str)], core: &str) -> Placed {
    let (design, ..) = crate::tests::load_with(design_board, core, more);
    let (feet, _) = crate::foot::feet(&design);
    let mut pads = Vec::new();
    let mut bodies = Vec::new();
    for f in &feet {
        let p = pose(out, &f.reference);
        for pad in &f.pads {
            pads.push((f.reference.clone(), pad.number.clone(), pad.world_copper(&p)));
        }
        bodies.push((f.reference.clone(), f.world_body(&p)));
    }
    Placed { pads, bodies }
}

/// The box of a generated mark's primitive (a circle or a polygon).
fn marks(out: &Output) -> Vec<Rect> {
    out.prims
        .iter()
        .filter_map(|p| match p {
            BoardPrim::Circle(c) => Some(Rect::new(
                c.center.0 - c.radius,
                c.center.1 - c.radius,
                c.center.0 + c.radius,
                c.center.1 + c.radius,
            )),
            BoardPrim::Poly(g) => {
                let xs = g.pts.iter().map(|q| q.0);
                let ys = g.pts.iter().map(|q| q.1);
                Some(Rect::new(xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?))
            }
            _ => None,
        })
        .collect()
}

/// The Euclidean gap between two boxes, mm.
fn gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (b.x0 - a.x1).max(a.x0 - b.x1).max(0) as f64;
    let dy = (b.y0 - a.y1).max(a.y0 - b.y1).max(0) as f64;
    dx.hypot(dy) / 1e6
}

/// G1-G6 on the generated marks: U1 (an IC whose pads fit turned 180 degrees) gets a dot by pad 1, D1 (an LED) a bar
/// past its cathode. Each mark's pad is within reach (1.0 mm), every other pad on the board 0.2 mm farther, every mask
/// opening at least the fab's 0.15 mm away, and no body under it. Fails when the judge stops reading what a mark names,
/// its clearance, its reach, or the bodies.
#[test]
fn every_part_that_takes_a_mark_gets_one_that_names_its_pin() {
    let core = "Place(\"U1\", at=(10, 10))\n";
    let (out, lf) = run_with(&led_board(), core, &led_files());
    assert!(lf.is_empty(), "{lf:?}");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let by: Vec<(String, String, String, String)> =
        out.record.marks.iter().map(|m| (m.reference.clone(), m.by.clone(), m.shape.clone(), m.pad.clone())).collect();
    assert!(by.contains(&("U1".into(), "generated".into(), "dot".into(), "1".into())), "{by:?}");
    assert!(by.contains(&("D1".into(), "generated".into(), "bar".into(), "2".into())), "{by:?}");
    let pl = placed(&out, &led_board(), &led_files(), core);
    let ms = marks(&out);
    assert!(ms.len() >= 2, "{:#?}", out.prims);
    for (who, num) in [("U1", "1"), ("D1", "2")] {
        let own = pl.pads.iter().find(|(r, n, _)| r == who && n == num).unwrap().2;
        // The mark nearest this part's pad.
        let m = ms.iter().min_by(|a, b| gap(a, &own).total_cmp(&gap(b, &own))).unwrap();
        let d = gap(m, &own);
        assert!(d <= 1.0 + 1e-9, "{who}: its mark is {d} mm from its pad");
        assert!(d >= 0.15 - 1e-9, "{who}: its mark is {d} mm from its pad, under the fab's 0.15");
        for (r, n, p) in &pl.pads {
            if r == who && n == num {
                continue;
            }
            let g = gap(m, p);
            assert!(g >= 0.15 - 1e-9, "{who}'s mark is {g} mm from {r}.{n}");
            assert!(g >= d + 0.2 - 1e-6, "{who}'s mark names its pad: {r}.{n} at {g} mm is not 0.2 farther than {d}");
        }
        for (r, b) in &pl.bodies {
            assert!(!m.overlaps(b), "{who}'s mark over the body of {r}");
        }
    }
}

/// A cathode bar stands past the cathode pad's outer end, across the part's axis (direction §4c "Which pin").
#[test]
fn a_bar_marks_the_cathode_past_its_outer_end() {
    let (out, _) = run_with(&led_board(), "Place(\"U1\", at=(10, 10))\nPlace(\"D1\", at=(20, 20))\n", &led_files());
    let bar = out
        .prims
        .iter()
        .find_map(|p| match p {
            BoardPrim::Poly(g) => Some(g.pts.clone()),
            _ => None,
        })
        .expect("a bar");
    // D1 at (20, 20), rotate 0: K is pad 2 at x = 20.75, its pad ends at 21.15; the bar is wholly past it and across
    // the axis (taller than wide).
    let x0 = bar.iter().map(|p| p.0).min().unwrap();
    let (y0, y1) = (bar.iter().map(|p| p.1).min().unwrap(), bar.iter().map(|p| p.1).max().unwrap());
    let x1 = bar.iter().map(|p| p.0).max().unwrap();
    assert!(mm(x0) > 21.15, "{bar:?}");
    assert!(y1 - y0 > x1 - x0, "{bar:?}");
}

/// A library dot that names another pin is left out of the board (G6, with its fact) and a mark is generated; a good
/// library dot is kept and nothing is added. Fails when library marks are not read, or are read and kept whatever they
/// name.
#[test]
fn a_library_mark_is_kept_when_it_names_its_pin_and_left_out_when_not() {
    // Beside pad 4 (1, 0.5): names pad 4, not pad 1.
    let wrong = ic_with(
        "(fp_circle (center 2.05 0.5) (end 2.3 0.5) (stroke (width 0) (type solid)) (fill yes) (layer \"F.SilkS\"))",
    );
    let (out, _) = run_with(
        &board("", RAIL),
        "Place(\"U1\", at=(10, 10))\nPlace(\"R1\", at=(30, 30))\nPlace(\"C1\", at=(30, 35))\n",
        &[("parts/ic/ic.kicad_mod", &wrong)],
    );
    let u1 = out.record.marks.iter().find(|m| m.reference == "U1").unwrap();
    assert_eq!(u1.by, "generated");
    assert!(
        out.facts.iter().any(|f| f.code == "place.mark_left_out" && f.message.contains("pad 4")),
        "{:#?}",
        out.facts
    );
    let fp = out.prims.iter().find_map(|p| match p {
        BoardPrim::Footprint(f) if f.reference == "U1" => Some(f.clone()),
        _ => None,
    });
    assert_eq!(fp.unwrap().omit, vec![0]);
    // Left of the body, level with the gap between pads 1 and 2: as near one as the other, it names no pad.
    let between = ic_with("(fp_circle (center -2.05 0) (end -1.8 0) (stroke (width 0) (type solid)) (fill yes) (layer \"F.SilkS\"))");
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"R1\", at=(30, 30))\nPlace(\"C1\", at=(30, 35))\n", &[("parts/ic/ic.kicad_mod", &between)]);
    assert!(out.facts.iter().any(|f| f.code == "place.mark_left_out" && f.message.contains("pads 1 and 2 alike")), "{:#?}", out.facts);
    assert_eq!(out.record.marks.iter().find(|m| m.reference == "U1").unwrap().by, "generated");
    // Left of pad 1 (-1, -0.5), outside the body: a good pin-1 dot.
    let good = ic_with("(fp_circle (center -2.05 -0.5) (end -1.8 -0.5) (stroke (width 0) (type solid)) (fill yes) (layer \"F.SilkS\"))");
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[("parts/ic/ic.kicad_mod", &good)]);
    let u1 = out.record.marks.iter().find(|m| m.reference == "U1").unwrap();
    assert_eq!(u1.by, "library", "{:#?}", out.record.marks);
    assert!(!out.gen.lines().any(|l| l.starts_with("SilkCircle(") && l.contains("U1")), "{}", out.gen);
}

/// A core drawing within reach of a part is that part's mark, measured: one that names another pin fails the build at
/// its line, and one that names its pin is the mark (nothing is generated beside it).
#[test]
fn a_core_mark_is_judged_by_what_it_names() {
    let (out, _) =
        run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nSilkCircle(at=(12.05, 10.5), diameter=0.5)\n", &[]);
    let f = out.facts.iter().find(|f| f.code == "place.mark_core").expect("refused");
    assert!(f.is_error() && f.at.as_ref().map(|s| s.line) == Some(2), "{f:?}");
    let (out, _) =
        run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nSilkCircle(at=(7.95, 9.5), diameter=0.5)\n", &[]);
    assert!(!out.facts.iter().any(|f| f.code == "place.mark_core"), "{:#?}", out.facts);
    let u1 = out.record.marks.iter().find(|m| m.reference == "U1").unwrap();
    assert_eq!(u1.by, "core");
    assert!(!out.gen.lines().any(|l| l.contains("auto: the mark of U1")), "{}", out.gen);
}

/// Each printed reference: outside every body, the fab's clearance from every pad, inside the edge by its tolerance,
/// nearer its own part than any other; a Ref line over a pad is refused at its line. Fails when references are put at
/// the library position, or the nearest-part rule or the clearance is dropped.
#[test]
fn a_reference_prints_by_its_own_part_and_clear_of_the_pads() {
    let core = "Place(\"U1\", at=(10, 10))\n";
    let (out, _) = run_with(&led_board(), core, &led_files());
    let pl = placed(&out, &led_board(), &led_files(), core);
    let rules = super::Rules::of(&crate::tests::load(&board("", RAIL), "").0).unwrap();
    let o = out.outline.unwrap();
    for r in &out.record.refs {
        let (Some(at), Some(rot)) = (r.at, r.rotate) else { continue };
        let bx = super::refs::text_box(
            &rules,
            &r.reference,
            (pcbc_model::layout::nm(at.0), pcbc_model::layout::nm(at.1)),
            rot,
        );
        for (who, n, p) in &pl.pads {
            assert!(gap(&bx, p) >= 0.15 - 1e-9, "{}'s reference {bx:?} {} mm from {who}.{n}", r.reference, gap(&bx, p));
        }
        let own = pl.bodies.iter().find(|(w, _)| *w == r.reference).unwrap().1;
        for (who, b) in &pl.bodies {
            assert!(!bx.overlaps(b), "{}'s reference over {who}", r.reference);
            if *who != r.reference {
                assert!(gap(&bx, b) > gap(&bx, &own), "{}'s reference is nearer {who}", r.reference);
            }
        }
        assert!(
            bx.x0 - o.x0 >= 225_000 && o.x1 - bx.x1 >= 225_000 && bx.y0 - o.y0 >= 225_000 && o.y1 - bx.y1 >= 225_000,
            "{bx:?} in {o:?}"
        );
    }
    assert!(out.record.refs.iter().filter(|r| r.by == "generated").count() >= 4, "{:#?}", out.record.refs);
    // Every reference and every mark keeps the fab's 0.15 mm from every library drawing the board prints, and from each
    // other (silk to silk).
    let (design, ..) = crate::tests::load_with(&led_board(), core, &led_files());
    let (feet, _) = crate::foot::feet(&design);
    let omitted: std::collections::BTreeMap<String, Vec<u32>> = out
        .prims
        .iter()
        .filter_map(|p| match p {
            BoardPrim::Footprint(f) => Some((f.reference.clone(), f.omit.clone())),
            _ => None,
        })
        .collect();
    let mut printed: Vec<(String, Vec<pcbc_model::geom::Convex>)> = Vec::new();
    for f in &feet {
        let p = pose(&out, &f.reference);
        for d in f.ink.iter().filter(|d| !omitted[&f.reference].contains(&d.index)) {
            printed.push((format!("{} #{}", f.reference, d.index), d.ink.iter().map(|c| super::field::world(&p, c)).collect()));
        }
    }
    let mut ours: Vec<(String, Vec<pcbc_model::geom::Convex>)> = Vec::new();
    for r in &out.record.refs {
        let (Some(at), Some(rot)) = (r.at, r.rotate) else { continue };
        let bx = super::refs::text_box(&rules, &r.reference, (pcbc_model::layout::nm(at.0), pcbc_model::layout::nm(at.1)), rot);
        ours.push((format!("{}'s reference", r.reference), vec![super::field::convex_mm(&bx)]));
    }
    for p in &out.prims {
        match p {
            BoardPrim::Circle(c) => {
                ours.push((format!("mark at {:?}", c.center), vec![pcbc_model::geom::Convex::new(vec![(mm(c.center.0), mm(c.center.1))], mm(c.radius))]))
            }
            BoardPrim::Poly(g) => ours.push((
                format!("bar at {:?}", g.pts[0]),
                vec![pcbc_model::geom::Convex::new(g.pts.iter().map(|q| (mm(q.0), mm(q.1))).collect(), 0.0)],
            )),
            _ => {}
        }
    }
    for (i, (a, ia)) in ours.iter().enumerate() {
        for (b, ib) in printed.iter().chain(ours[i + 1..].iter()) {
            let g = pcbc_model::geom::gap_between(ia, ib);
            assert!(g >= 0.15 - 1e-6, "{a} is {g} mm from {b}");
        }
    }
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nRef(\"U1\", at=(9, 9.5))\n", &[]);
    let f = out.facts.iter().find(|f| f.code == "place.ref").expect("refused");
    assert_eq!(f.at.as_ref().map(|s| s.line), Some(2));
}

/// A part that must take a mark keeps its room: its keep holds the mark it would generate on its own, so a draft
/// cannot stand on it. Fails when the reservation is dropped.
#[test]
fn a_part_reserves_room_for_its_mark() {
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[]);
    let p = pose(&out, "U1");
    let keep = p.place_rect(&out.keeps["U1"]);
    let at = Rect::new(p.at.0, p.at.1, p.at.0, p.at.1);
    let m = marks(&out).into_iter().min_by(|a, b| gap(a, &at).total_cmp(&gap(b, &at))).expect("U1's mark");
    assert!(keep.contains(&m), "U1's keep {keep:?} holds its mark {m:?}");
}

/// The rules the silk pass is judged by: silk over unprinted layers is no finding, silk to silk and to a pad keep the
/// fab's distance, silk to the edge its routing tolerance, and a footprint's own drawing against its own pad is the
/// library's (stated, not judged), last so it wins.
#[test]
fn the_silk_rules_judge_what_is_printed() {
    let (design, ..) = crate::tests::load(&board("", RAIL), "");
    let rules = crate::placement_rules(&design);
    let get = |n: &str| rules.iter().position(|r| r.name == n).unwrap_or_else(|| panic!("{n}"));
    assert_eq!(rules[get("silk_unprinted")].min_mm, -1.0);
    assert_eq!(rules[get("silk_to_edge")].min_mm, 0.2);
    assert_eq!(rules[get("silk_to_mask")].min_mm, 0.15);
    assert_eq!(rules[get("silk_to_silk")].min_mm, 0.15);
    let own = get("library_own_silk");
    assert!(
        own > get("silk_to_mask")
            && rules[own].condition.contains("A.Reference == B.Reference")
            && rules[own].condition.contains("'Text'")
    );
}

/// The judge alone, on one placed IC: a dot past the reach (G5) is refused, and so is one inside the edge's tolerance;
/// a reference reading up is its box turned. Fails when the reach, the edge or the turn is dropped.
#[test]
fn the_judge_holds_the_reach_and_the_edge_and_a_turned_reference_is_turned() {
    let (design, ..) = crate::tests::load(&board("", RAIL), "");
    let rules = super::Rules::of(&design).unwrap();
    let (feet, _) = crate::foot::feet(&design);
    let u1 = feet.iter().find(|f| f.reference == "U1").unwrap().clone();
    let mut scene = crate::scene::Scene::new(vec![u1], Vec::new(), None, 0);
    scene.commit(0, pcbc_model::layout::Pose { at: (0, 0), turn: pcbc_model::layout::Turn::R0 });
    let dot = |x: f64, y: f64| vec![pcbc_model::geom::Convex::new(vec![(x, y)], 0.25)];
    let none = |_: &super::field::Owner| false;
    // U1's pad 1 at (-1, -0.5); its body (the courtyard) to x = -1.5. Just outside the body: good.
    let f = super::field::Field::new(&scene, &rules, None);
    assert!(f.judge(&dot(-1.8, -0.5), 0, "1", false, 0.15, &none).is_ok());
    // 1.4 mm out from the body's edge: past the reach.
    assert_eq!(f.judge(&dot(-3.15, -0.5), 0, "1", false, 0.15, &none), Err(super::field::Block::Reach));
    // An outline whose left side is 0.2 mm from the dot's ink: inside the 0.2 mm tolerance plus half the 0.05 mm
    // stroke, refused.
    let o = pcbc_model::layout::Rect::of_mm(-2.25, -5.0, 5.0, 5.0);
    let f = super::field::Field::new(&scene, &rules, Some(o));
    assert_eq!(f.judge(&dot(-1.8, -0.5), 0, "1", false, 0.15, &none), Err(super::field::Block::Edge));
    // Across parts (G6): R1's pad 0.18 mm from the dot is not 0.2 mm farther than U1's body edge (its pad 1 is under
    // the body, read at 0.05 mm), so the dot names no pad.
    let r1 = feet.iter().find(|f| f.reference == "R1").unwrap().clone();
    let u1 = scene.feet[0].clone();
    let mut two = crate::scene::Scene::new(vec![u1, r1], Vec::new(), None, 0);
    two.commit(0, pcbc_model::layout::Pose { at: (0, 0), turn: pcbc_model::layout::Turn::R0 });
    two.commit(1, pcbc_model::layout::Pose { at: (-2_050_000, -1_250_000), turn: pcbc_model::layout::Turn::R0 });
    let f = super::field::Field::new(&two, &rules, None);
    let any_silk = |_: &super::field::Owner| true;
    let got = f.judge(&dot(-1.8, -0.5), 0, "1", false, 0.15, &any_silk);
    assert!(matches!(got, Err(super::field::Block::Names(_))), "{got:?}");
    let across = super::refs::text_box(&rules, "C_MCU_HF", (0, 0), 0);
    let up = super::refs::text_box(&rules, "C_MCU_HF", (0, 0), 90);
    assert!(across.width() > across.height() && up.height() == across.width() && up.width() == across.height(), "{across:?} {up:?}");
}

/// A connector whose silk reaches past its courtyard toward its mating side docks with that silk the edge's tolerance
/// (and half the outline's stroke) inside the edge. Fails when the edge box leaves the silk out.
#[test]
fn an_edge_parts_silk_stands_the_tolerance_inside_the_edge() {
    let conn = crate::tests::CONN_MOD.replacen(
        "  (pad \"1\"",
        "  (fp_line (start -3 -3.74) (end 3 -3.74) (stroke (width 0.12) (type solid)) (layer \"F.SilkS\"))\n  (pad \"1\"",
        1,
    );
    let (out, _) = run_with(&board("", RAIL), "Place(\"J1\", edge=\"top\")\nPlace(\"U1\", at=(10, 10))\n", &[("parts/conn/conn.kicad_mod", &conn)]);
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let o = out.outline.unwrap();
    let p = pose(&out, "J1");
    // The silk line's ink: y = -3.74 - 0.06 in J1's frame, turned to face top (rotate 0: top stays top). Its tolerance
    // alone would put the edge on a grid line exactly 0.2 mm out; half the stroke more moves it a step.
    let ink_top = p.place_rect(&pcbc_model::layout::Rect::of_mm(-3.06, -3.8, 3.06, -3.68));
    assert!(ink_top.y0 - o.y0 >= 225_000, "the silk stands {} mm inside the top edge", mm(ink_top.y0 - o.y0));
}

/// An LED land with its silk outline round the cathode end. A pad that stands out of its body is read by its opening
/// (G5), so the bar fits past the outline's single line and nothing yields; past a double line it does not, and the
/// outline yields to the required mark. Fails when a pad counts as under its body by its centre, or when the outline
/// never yields.
#[test]
fn a_pad_out_of_its_body_is_read_by_its_opening_and_the_outline_yields_only_when_it_must() {
    let line = |x: f64| format!("(fp_line (start {x} -0.7) (end {x} 0.7) (stroke (width 0.25) (type solid)) (layer \"F.SilkS\"))");
    let with = |lines: &[f64]| {
        let d: Vec<String> = lines.iter().map(|x| line(*x)).collect();
        LED_MOD.replacen("  (pad \"1\"", &format!("  {}\n  (pad \"1\"", d.join("\n  ")), 1)
    };
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"D1\", at=(25, 20))\n";
    let files = |m: &str| -> Vec<(&'static str, String)> {
        vec![("parts/led/part.star", LED_PART.into()), ("parts/led/led.kicad_sym", LED_SYM.into()), ("parts/led/led.kicad_mod", m.into())]
    };
    let run = |m: &str| {
        let f = files(m);
        let refs: Vec<(&str, &str)> = f.iter().map(|(a, b)| (*a, b.as_str())).collect();
        run_with(&led_board(), core, &refs).0
    };
    let single = run(&with(&[1.75]));
    assert!(crate::ok(&single.facts), "{:#?}", single.facts);
    assert_eq!(single.record.marks.iter().find(|m| m.reference == "D1").unwrap().by, "generated");
    assert!(!single.facts.iter().any(|f| f.code == "place.outline_yield" && f.message.starts_with("D1")), "{:#?}", single.facts);
    let double = run(&with(&[1.75, 2.1]));
    assert!(crate::ok(&double.facts), "{:#?}", double.facts);
    assert_eq!(double.record.marks.iter().find(|m| m.reference == "D1").unwrap().by, "generated");
    assert!(double.facts.iter().any(|f| f.code == "place.outline_yield" && f.message.starts_with("D1")), "{:#?}", double.facts);
}

/// A derived outline's free sides stand the fiducial's reach plus the inset past the parts: every generated fiducial
/// stands clear of the box of every part's edge box. Fails when the free sides do not move out for the fiducials.
#[test]
fn a_derived_outlines_fiducials_stand_outside_the_parts() {
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[]);
    let (design, ..) = crate::tests::load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    let (feet, _) = crate::foot::feet(&design);
    let parts = feet.iter().map(|f| f.world_edge_box(&pose(&out, &f.reference))).reduce(|a, b| a.union(&b)).unwrap();
    assert!(!out.record.fiducials.is_empty());
    for fid in &out.record.fiducials {
        let c = fid.courtyard.unwrap();
        let r = Rect::of_mm(c.0, c.1, c.2, c.3);
        assert!(!r.overlaps(&parts), "{} {r:?} inside the parts {parts:?}", fid.reference);
    }
}

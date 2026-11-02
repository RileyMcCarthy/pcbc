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

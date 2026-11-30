//! The scene from a KiCad board (docs/rust-architecture.md §25.5): normalisation, fills, arc tracks, the outline's
//! loops and polygon rule areas, each on a small board written by hand with its answer computed from its coordinates.

use crate::links::Graph;
use crate::links_tests::sheet::judged_in;
use crate::links_tests::{cap, carried, keys, of, seg, via, RECT};

/// Segments are split at the points of their net on their centre lines (another segment's end, a via's centre) and
/// chained through a plain bend of one width; a width change, a branch and a via each end a track. m runs (20, 10) →
/// (30, 10) with q ending on it at (22, 10) and a via at (25, 10): three pieces, none chained. a1 → a2 bend at
/// (10, 10) at one width (one track); a3 is narrower (its own).
#[test]
fn segments_split_at_their_nets_points_and_chain_through_plain_bends() {
    let (j, r) = judged_in(
        "",
        &[
            cap("C1", (5.0, 10.0), (1.0, 1.0)),
            seg("a1", (5.0, 10.0), (10.0, 10.0), 0.5, "F.Cu"),
            seg("a2", (10.0, 10.0), (10.0, 13.0), 0.5, "F.Cu"),
            seg("a3", (10.0, 13.0), (15.0, 13.0), 0.3, "F.Cu"),
            seg("m", (20.0, 10.0), (30.0, 10.0), 0.5, "F.Cu"),
            seg("q", (22.0, 10.0), (22.0, 14.0), 0.5, "F.Cu"),
            via("v", (25.0, 10.0)),
        ]
        .join("\n"),
        RECT,
    );
    let tracks: Vec<(&str, Vec<(i64, i64)>)> = j.scene.copper.tracks.iter().map(|t| (t.id.as_str(), t.pts.clone())).collect();
    let mm = |x: f64, y: f64| ((x * 1e6) as i64, (y * 1e6) as i64);
    assert_eq!(
        tracks,
        [
            ("a1", vec![mm(5.0, 10.0), mm(10.0, 10.0), mm(10.0, 13.0)]),
            ("a3", vec![mm(10.0, 13.0), mm(15.0, 13.0)]),
            ("m~0", vec![mm(20.0, 10.0), mm(22.0, 10.0)]),
            ("m~1", vec![mm(22.0, 10.0), mm(25.0, 10.0)]),
            ("m~2", vec![mm(25.0, 10.0), mm(30.0, 10.0)]),
            ("q", vec![mm(22.0, 10.0), mm(22.0, 14.0)]),
        ]
    );
    assert_eq!(r.legs["m"], [("m~0".to_string(), 0), ("m~1".to_string(), 0), ("m~2".to_string(), 0)]);
    assert_eq!(r.legs["a2"], [("a1".to_string(), 1)]);
}

/// A saved fill is a region read even-odd: a via deep inside its copper, far from every edge, touches it; a via in its
/// hole (a 4 mm square about (10, 10), reached by KiCad's zero-width cut down x = 10) does not, its 0.4 mm land 1.6 mm
/// from the hole's edges.
#[test]
fn a_fill_holds_what_lies_inside_it_and_not_what_lies_in_its_hole() {
    let zone = "(zone (net \"N\") (layer \"F.Cu\") (uuid \"z\") (fill yes) (polygon (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20)))
  (filled_polygon (layer \"F.Cu\") (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 10 20) (xy 10 12) (xy 12 12) (xy 12 8) (xy 8 8) (xy 8 12) (xy 10 12) (xy 10 20) (xy 0 20))))";
    let (j, _) = judged_in("", &[via("in", (4.0, 4.0)), via("hole", (10.0, 10.0)), zone.to_string()].join("\n"), RECT);
    let g = Graph::of(&j, "N");
    let named: Vec<(String, String)> = g.touches.iter().map(|t| (j.scene.name(t.a), j.scene.name(t.b))).collect();
    assert_eq!(named, [("fill of zone z on F.Cu".to_string(), "in".to_string())]);
}

/// The edge rule measures to the outline's own edges, along their centre lines: a rounded corner (a 5 mm arc about
/// (5, 5), stroke 0.05 mm) and a via at (1.8, 1.8): its land's far side is 4.525483 + 0.4 mm from the arc's centre and
/// the arc's line 5 mm, a gap of 0.074517 mm, under the fab's edge clearance, and stated as a lower bound (the arc is
/// read along chords that hold it, within 2 nm). The same via at (3, 3) clears it: 5 − (2.828427 + 0.4) = 1.771573 mm.
#[test]
fn the_edge_is_measured_to_an_arc_outline() {
    let s = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let outline = format!(
        "(gr_line (start 5 0) (end 50 0) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"e1\"))
(gr_line (start 50 0) (end 50 40) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"e2\"))
(gr_line (start 50 40) (end 0 40) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"e3\"))
(gr_line (start 0 40) (end 0 5) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"e4\"))
(gr_arc (start 0 5) (mid {s:.6} {s:.6}) (end 5 0) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"e5\"))"
    );
    let (j, _) = judged_in("", &[via("near", (1.8, 1.8)), via("clear", (3.0, 3.0))].join("\n"), &outline);
    let f = j.facts();
    let edge = of(&f, "judge.edge");
    assert_eq!(edge.len(), 1, "{f:#?}");
    assert_eq!(edge[0].items, ["near"]);
    let d = edge[0].numbers["measured"].value;
    assert!((d - 0.074517).abs() <= 0.000003, "{d}");
    assert!(edge[0].message.contains("lower bound"), "{}", edge[0].message);
}

/// The fab cuts along the outline's centre line and KiCad measures from it, whatever the stroke: KiCad 10.0.6's DRC
/// reads a GND fill 0.3005 mm from a 0.05 mm stroke's centre line as "actual 0.3005 mm" (buck pcbc-r1's refill under
/// an edge rule of 0.31 mm; at 0.3 mm it reports none, §31). Here a 0.1 mm stroke and the fab's 0.2 mm: a fill 0.2005
/// mm inside the line clears it, one 0.1995 mm inside is `judge.edge` at exactly 0.1995 mm (the stroke's edge would
/// have read 0.1505 and 0.1495).
#[test]
fn the_edge_is_the_outlines_centre_line_not_its_stroke() {
    let outline = "(gr_rect (start 0 0) (end 50 40) (stroke (width 0.1) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"edge\"))";
    let fill = |id: &str, x0: f64, inset: f64| {
        let (a, b, c, d) = (x0, inset, x0 + 10.0, 40.0 - inset);
        format!(
            "(zone (net \"GND\") (layer \"F.Cu\") (uuid \"{id}\") (fill yes) (polygon (pts (xy {a} {b}) (xy {c} {b}) (xy {c} {d}) (xy {a} {d})))
  (filled_polygon (layer \"F.Cu\") (pts (xy {a} {b}) (xy {c} {b}) (xy {c} {d}) (xy {a} {d}))))"
        )
    };
    let (j, _) = judged_in("", &[fill("clear", 5.0, 0.2005), fill("near", 30.0, 0.1995)].join("\n"), outline);
    let f = j.facts();
    let edge = of(&f, "judge.edge");
    assert_eq!(edge.len(), 1, "{f:#?}");
    assert_eq!(edge[0].items, ["fill of zone near on F.Cu"]);
    assert_eq!(edge[0].numbers["measured"].value, 0.1995);
    assert!(!edge[0].message.contains("lower bound"), "{}", edge[0].message);
}

/// A rule area is its polygon: the triangle (10, 10), (20, 10), (10, 20) forbids tracks; a track at (12, 12) is inside
/// it, one at (16, 16) to (19, 16) lies past its long side (x + y = 30) though inside its box.
#[test]
fn a_rule_area_is_its_polygon_not_its_box() {
    let area = "(zone (layer \"F.Cu\") (uuid \"k\") (name \"keep\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (polygon (pts (xy 10 10) (xy 20 10) (xy 10 20))))";
    let (j, _) = judged_in("", &[seg("in", (12.0, 12.0), (13.0, 12.0), 0.2, "F.Cu"), seg("out", (16.0, 16.0), (19.0, 16.0), 0.2, "F.Cu"), area.to_string()].join("\n"), RECT);
    let f = j.facts();
    let k: Vec<&Vec<String>> = of(&f, "judge.keepout").into_iter().map(|f| &f.items).collect();
    assert_eq!(k, [&["in leg 1"]]);
}

/// An arc track is read as stated: for clearance its chords swept wider than its copper by their sagitta and rounding
/// (2 nm), for joining narrower by as much, so it joins C1.1 to C2.1 and carries their link; and it is `judge.angle`,
/// once, since arcs are outside §0.7's directions.
#[test]
fn an_arc_track_is_held_wider_for_clearance_and_narrower_for_joining() {
    let arc = "(arc (start 5 10) (mid 10 15) (end 15 10) (width 0.5) (layer \"F.Cu\") (net \"N\") (uuid \"arc\"))";
    let (j, _) = judged_in(r#"Path("N", "C1.A", "C2.A")"#, &[cap("C1", (5.0, 10.0), (1.0, 1.0)), cap("C2", (15.0, 10.0), (1.0, 1.0)), arc.to_string()].join("\n"), RECT);
    assert_eq!(carried(&j)["arc"], keys(&["C1.A->C2.A"]));
    let it = j.scene.items.iter().flatten().find(|x| matches!(x.what, crate::scene::What::Arc(_))).unwrap();
    assert!(it.copper.iter().all(|s| s.r == 250_002) && it.join.iter().flatten().all(|s| s.r == 249_998));
    let f = j.facts();
    let angle: Vec<&Vec<String>> = of(&f, "judge.angle").into_iter().map(|f| &f.items).collect();
    assert_eq!(angle, [&["arc"]]);
}

/// KiCad fills a zone only inside its outline. A zone drawn as the 0.5 mm square at (13, 36) whose saved fill is the
/// rectangle (10, 10)–(12, 12) is no fill KiCad made: `kicad.fill_outside` (E) at the zone's line, and the fill is not
/// read; a fill inside its outline, touching it, is read.
#[test]
fn a_saved_fill_outside_its_zone_is_not_read() {
    let zone = |id: &str, outline: &str, fill: &str| {
        format!("(zone (net \"N\") (layer \"F.Cu\") (uuid \"{id}\") (fill yes) (polygon (pts {outline})) (filled_polygon (layer \"F.Cu\") (pts {fill})))")
    };
    let sq = |x0: f64, y0: f64, x1: f64, y1: f64| format!("(xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1})");
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n{}\n{}\n{RECT}\n)",
        zone("far", &sq(13.0, 36.0, 13.5, 36.5), &sq(10.0, 10.0, 12.0, 12.0)),
        zone("in", &sq(20.0, 20.0, 30.0, 30.0), &sq(20.0, 20.0, 30.0, 25.0)),
    );
    let k = pcbc_kicad::pcb::read(&text, "t.kicad_pcb").unwrap();
    let n = crate::links_tests::numbers_on_the_sheet("");
    let r = crate::read::read(&k, &n.copper);
    let f = of(&r.facts, "kicad.fill_outside");
    assert_eq!(f.len(), 1, "{:#?}", r.facts);
    assert_eq!(f[0].items, ["far"]);
    assert_eq!(r.board.fills.iter().map(|x| x.zone.as_str()).collect::<Vec<_>>(), ["in"]);
}

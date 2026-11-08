//! `pcbc draw` on the judge's test board (`tests.rs`: U1-U4 two-pin parts in rows, J1 a three-pad connector, a GND
//! plane on B.Cu): each test states one thing docs/rust-architecture.md §25 says draw does and fails when the code that
//! does it is reverted. Pads: U1.1 (4, 10) VIN, U1.2 (6, 10) SIG, U2.1 (14, 10) VIN, U2.2 (16, 10) OTHER, U3.1 (24, 10)
//! VIN, U3.2 (26, 10) GND, U4.1 (4, 20) SIG, U4.2 (6, 20) GND, J1.1 (18, 20) VIN, J1.2 (20, 20) GND, J1.3 (22, 20) VIN;
//! the parts' pads 0.6 mm square, J1's 0.8 x 1.2 mm.

use crate::draw::{draw, lay, parse_pts, route_id, At, Drawn, Request};
use crate::judge::octant;
use crate::tests::{errors_of, load, open_links};
use crate::Judge;
use pcbc_model::copper::LinkKey;
use pcbc_model::Fact;

const MM: i64 = 1_000_000;

fn req(net: &str, pts: &str) -> Request {
    Request { net: net.into(), polylines: parse_pts(pts).unwrap(), ..Default::default() }
}

fn drawn(j: &Judge, r: &Request) -> Drawn {
    draw(j, r, "T-1", 100).unwrap_or_else(|f| panic!("{f:#?}"))
}

fn codes(f: &[Fact], code: &str) -> usize {
    f.iter().filter(|x| x.code == code).count()
}

/// Every leg of every drawn track exactly 0/45/90.
fn octile(d: &Drawn) -> bool {
    d.tracks.iter().all(|t| t.pts.windows(2).all(|w| octant((w[1].0 - w[0].0, w[1].1 - w[0].1)).is_some()))
}

/// The point grammar: coordinates, pads, layer changes, a polyline's layer, `|` between polylines.
#[test]
fn the_points_read_as_written() {
    let p = parse_pts("B.Cu:U1.2;5.03,15.02@F.Cu;U4.1|1,2;3,4").unwrap();
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].layer.as_deref(), Some("B.Cu"));
    assert_eq!(p[0].points[0].at, At::Pad("U1.2".into()));
    assert_eq!(p[0].points[1].at, At::Xy((5_030_000, 15_020_000)));
    assert_eq!(p[0].points[1].change.as_deref(), Some("F.Cu"));
    assert_eq!(p[1].layer, None);
    assert!(parse_pts("1,x").is_err() && parse_pts("nothing").is_err());
    let taken = ["SIG-1.1".to_string(), "SIG-2".to_string()].into_iter().collect();
    assert_eq!(route_id("SIG", &taken), "SIG-3");
    assert_eq!(route_id("+3V3/A", &Default::default()), "+3V3_A-1");
}

/// A point inside a pad of the net goes to its centre, any other onto the 0.05 mm grid; each move is a fact with its
/// distance; every leg comes out 0/45/90, the pads entered straight, and the copper joins the net. Fails when a snap,
/// its report, the corners or the stubs are dropped.
#[test]
fn every_point_is_snapped_and_every_move_reported() {
    let b = load("");
    let mut j = b.judge("");
    assert!(j.open().iter().any(|o| o.net == "SIG"));
    let d = drawn(&j, &req("SIG", "6.1,10.05;5.03,15.02;U4.1"));
    assert_eq!(d.moves.len(), 2, "{:#?}", d.moves);
    assert_eq!((d.moves[0].to, d.moves[0].mm), ((6.0, 10.0), 0.111803));
    assert!(d.moves[0].onto.contains("pad U1.2's centre"), "{}", d.moves[0].onto);
    assert_eq!((d.moves[1].to, d.moves[1].mm), ((5.05, 15.0), 0.028284));
    assert!(d.moves[1].onto.contains("0.05 mm grid"));
    assert_eq!(codes(&d.facts, "draw.moved"), 2);
    assert_eq!(d.tracks.len(), 1);
    let t = &d.tracks[0];
    assert_eq!((t.pts[0], *t.pts.last().unwrap()), ((6 * MM, 10 * MM), (4 * MM, 20 * MM)));
    assert!(octile(&d), "{:?}", t.pts);
    assert!(codes(&d.facts, "draw.corner") >= 1 && codes(&d.facts, "draw.stub") == 2, "{:#?}", d.facts);
    let laid = lay(&mut j, &d);
    assert!(laid.broke.is_empty(), "{:#?}", laid.broke);
    assert!(!j.open().iter().any(|o| o.net == "SIG"), "{:#?}", j.open());
    assert!(errors_of(&j.facts(), "judge.entry").is_empty() && errors_of(&j.facts(), "judge.angle").is_empty());
}

/// A leg out of a pad along its axis needs no stub; one off its axes gets a stub to the pad's edge, the jog outside.
/// Fails when the axis test or the stub's length is wrong (the judge's entry rule then refuses the copper).
#[test]
fn a_pad_is_entered_straight() {
    let b = load("");
    let j = b.judge("");
    let straight = drawn(&j, &req("SIG", "U1.2;6,13"));
    assert_eq!(codes(&straight.facts, "draw.stub"), 0);
    assert_eq!(straight.tracks[0].pts, vec![(6 * MM, 10 * MM), (6 * MM, 13 * MM)]);
    // Diagonal out of a square pad: the stub runs along x (the first axis nearest the leg) to the edge at x = 6.3.
    let diag = drawn(&j, &req("SIG", "U1.2;8,12"));
    assert_eq!(codes(&diag.facts, "draw.stub"), 1, "{:#?}", diag.facts);
    let pts = &diag.tracks[0].pts;
    assert_eq!(pts[1], (6_300_000, 10 * MM), "{pts:?}");
    assert!(octile(&diag));
    let mut j2 = j.clone();
    let laid = lay(&mut j2, &diag);
    assert!(laid.broke.is_empty(), "{:#?}", laid.broke);
}

/// Draw is refused only for what the snapped copper breaks: running into another net's pad is a clearance it did not
/// have before; a finding the board already had is not the drawing's. Fails when lay compares nothing, or counts an
/// old finding or an open link.
#[test]
fn only_what_the_copper_breaks_is_refused() {
    let b = load("");
    let mut j = b.judge("");
    let d = drawn(&j, &req("SIG", "U1.2;16,10"));
    let laid = lay(&mut j, &d);
    assert!(laid.broke.iter().any(|f| f.code == "judge.clearance" && f.message.contains("U2.2")), "{:#?}", laid.broke);
    // An existing clash elsewhere (a VIN track on OTHER's pad) is not the drawing's; nor is SIG staying open.
    let clash = r#"Track("VIN", id="v", layer="F.Cu", pts=[(14, 10), (16, 10)], width=0.2)"#;
    let mut j = b.judge(clash);
    assert!(!errors_of(&j.facts(), "judge.clearance").is_empty());
    let d = drawn(&j, &req("SIG", "U1.2;6,12"));
    let laid = lay(&mut j, &d);
    assert!(laid.broke.is_empty(), "{:#?}", laid.broke);
}

/// A layer change at a pad on one layer moves its via out along the pad's axis until its hole clears the pad, the old
/// layer running out to it; at a free point the via is the point; at the polyline's end it goes back along the leg
/// arriving. Fails when a via is left in the pad, or placed nowhere.
#[test]
fn a_layer_change_places_its_via_out_of_the_pad() {
    let b = load("");
    let mut j = b.judge("");
    let d = drawn(&j, &req("GND", "U3.2@B.Cu;26,13"));
    assert_eq!(d.vias.len(), 1, "{:#?}", d.lines);
    // The pad's edge at y = 10.3, the 0.3 mm hole's radius past it: 10.45, on the grid.
    assert_eq!(d.vias[0].at_nm, (26 * MM, 10_450_000));
    assert_eq!(
        d.tracks.iter().map(|t| (t.layer.as_str(), t.pts.clone())).collect::<Vec<_>>(),
        vec![
            ("F.Cu", vec![(26 * MM, 10 * MM), (26 * MM, 10_450_000)]),
            ("B.Cu", vec![(26 * MM, 10_450_000), (26 * MM, 13 * MM)]),
        ]
    );
    assert_eq!(codes(&d.facts, "draw.via"), 1);
    let laid = lay(&mut j, &d);
    assert!(laid.broke.is_empty(), "{:#?}", laid.broke);
    // A free point: the via there.
    let free = drawn(&j, &req("GND", "U4.2;6,22@B.Cu;8,22"));
    assert_eq!(free.vias[0].at_nm, (6 * MM, 22 * MM));
    assert_eq!(free.tracks.len(), 2);
    // At the end: back along the leg arriving.
    let end = drawn(&j, &req("GND", "20,24;J1.2@B.Cu"));
    assert_eq!(end.tracks.len(), 1, "{:#?}", end.lines);
    assert_eq!(end.vias[0].at_nm, (20 * MM, 20_750_000), "J1.2's edge at 20.6, the hole's radius past it");
}

/// The plane is a piece of its net: GND's pads joined by nothing to the B.Cu plane leave GND open, and a via from each
/// pad closes it. Fails when the plane is not a piece (KiCad then finds the pour unconnected where the judge said
/// nothing).
#[test]
fn the_plane_is_a_piece_of_its_net() {
    let b = load("");
    let mut j = b.judge("");
    let gnd = j.open().into_iter().find(|o| o.net == "GND").expect("GND is open");
    assert!(
        j.facts().iter().any(|f| f.code == "judge.open"
            && f.message.starts_with("GND is in")
            && f.items.iter().any(|i| i.contains("the GND plane on B.Cu"))),
        "{gnd:?}"
    );
    for pts in ["U3.2@B.Cu;26,12", "U4.2@B.Cu;6,22", "J1.2@B.Cu;20,23"] {
        let d = draw(&j, &req("GND", pts), &format!("G{}", pts.len()), 1).unwrap();
        assert!(lay(&mut j, &d).broke.is_empty());
    }
    assert!(!j.open().iter().any(|o| o.net == "GND"), "{:#?}", j.open());
}

/// The link is the one whose two stations are the polyline's end pads, written on its lines; a written --link that is
/// no link of the net is refused as input. Fails when inference is dropped (the link stays open).
#[test]
fn the_link_is_inferred_from_the_end_pads() {
    let b = load(r#"Path("SIG", "U1.B", "U4.A", source = "t")"#);
    let mut j = b.judge("");
    assert_eq!(open_links(&j), ["U1.B->U4.A"]);
    let d = drawn(&j, &req("SIG", "U4.1;U1.2"));
    assert_eq!(d.links, [Some("U1.B->U4.A".to_string())]);
    assert!(d.lines[0].contains("link=\"U1.B->U4.A\""), "{}", d.lines[0]);
    assert!(lay(&mut j, &d).broke.is_empty());
    assert!(open_links(&j).is_empty());
    let mut bad = req("SIG", "U4.1;U1.2");
    bad.link = LinkKey::parse("U1.B->U9.A");
    let e = draw(&j, &bad, "T", 1).unwrap_err();
    assert!(e[0].code == "draw.input" && e[0].message.contains("its links: U1.B->U4.A"), "{e:#?}");
}

/// Input draw cannot read is refused with a fact: a pad of another net, a pad not on the board, a layer the profile
/// has not.
#[test]
fn a_request_draw_cannot_read_is_refused() {
    let b = load("");
    let j = b.judge("");
    for (pts, says) in [
        ("U1.2;U2.2", "U2.2 is on OTHER, not SIG"),
        ("U1.2;U9.2", "U9.2 is no pad"),
        ("U1.2;6,13@In1.Cu", "\"In1.Cu\" is no copper layer"),
    ] {
        let e = draw(&j, &req("SIG", pts), "T", 1).unwrap_err();
        assert!(e.iter().any(|f| f.code == "draw.input" && f.message.contains(says)), "{pts}: {e:#?}");
    }
}

/// A link whose current needs several vias per change and has no larger drill gets a line of them at the fab's
/// hole-to-hole pitch, both layers' copper over the line; with no leg long enough the change is refused.
#[test]
fn a_change_needing_several_vias_lays_a_line_of_them() {
    let b = load(r#"Path("VIN", "U1.A", "U2.A", amps = 2, temp_rise_c = 10, source = "t")"#);
    let j = b.judge("");
    let spec = j.numbers.links.iter().find(|l| l.net == "VIN").expect("the VIN link");
    let need = spec.vias_per_change.unwrap_or(1);
    assert!(need > 1, "2 A through the profile's vias needs several: {need}");
    let mut r = req("VIN", "U1.1;4,12;8,12@B.Cu;12,12");
    r.link = Some(spec.key.clone());
    if spec.one_via_drill.is_some() {
        // The larger drill is the one via; ask for the profile's to see the line.
        r.via_diameter = Some(j.numbers.fab.via_diameter);
    }
    let d = drawn(&j, &r);
    {
        assert_eq!(d.vias.len() as u32, need, "{:#?}", d.lines);
        let f = d.tracks.iter().find(|t| t.layer == "F.Cu").unwrap();
        let last = d.vias.last().unwrap().at_nm;
        assert!(f.pts.contains(&last), "the arriving layer runs on over the line: {:?}", f.pts);
        let short = drawn_err(&j, "VIN", "U1.1;4,12;4.1,12@B.Cu;4.2,12");
        assert!(short.iter().any(|f| f.code == "draw.via_line"), "{short:#?}");
    }
    // With the larger drill compile derives (when it does), one via.
    if let Some(drill) = spec.one_via_drill {
        let mut one = req("VIN", "U1.1;4,12;8,12@B.Cu;12,12");
        one.link = Some(spec.key.clone());
        let d = drawn(&j, &one);
        assert_eq!((d.vias.len(), d.vias[0].drill), (1, Some(drill)), "{:#?}", d.lines);
    }
}

fn drawn_err(j: &Judge, net: &str, pts: &str) -> Vec<Fact> {
    let mut r = req(net, pts);
    r.link = j.numbers.links.iter().find(|l| l.net == net).map(|l| l.key.clone());
    r.via_diameter = Some(j.numbers.fab.via_diameter);
    draw(j, &r, "T", 1).unwrap_err()
}

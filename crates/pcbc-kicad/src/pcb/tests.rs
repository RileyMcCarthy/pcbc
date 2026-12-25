use super::*;
use std::path::{Path, PathBuf};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

/// The twelve corpus boards: (board/arm-rk, its directory, its stem).
fn corpus_boards() -> Vec<(String, PathBuf, String)> {
    let mut out = Vec::new();
    for board in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
            out.push((format!("{board}/{arm}"), corpus_dir().join(board).join(arm), board.to_string()));
        }
    }
    out
}

fn read_corpus(dir: &Path, stem: &str) -> KicadBoard {
    let file = format!("{stem}.kicad_pcb");
    let text = std::fs::read_to_string(dir.join(&file)).unwrap();
    read(&text, &file).unwrap_or_else(|f| panic!("{}: {f}", dir.display()))
}

fn codes(b: &KicadBoard) -> Vec<(String, Severity, Option<u32>)> {
    b.facts.iter().map(|f| (f.code.clone(), f.severity, f.at.as_ref().map(|s| s.line))).collect()
}

use pcbc_model::Severity;

/// Every corpus board reads with no fact at all, and with the counts an independent text census of the files gives
/// (grep over the corpus, 2026-11-12; the reader design's Python census agrees on the totals, §25.3).
#[test]
fn reads_every_h2h_board_with_no_unmapped_field() {
    // footprints, segments, vias, zones, rule areas, saved fills, groups, board drawings (not text), arc tracks;
    // then whether a stackup is written, and the outline loop's edges
    let census: &[(&str, [usize; 9], bool, usize)] = &[
        ("buck/kicad-r1", [19, 30, 25, 2, 0, 3, 0, 8, 0], false, 8),
        ("buck/kicad-r2", [12, 41, 20, 3, 1, 3, 0, 8, 0], true, 8),
        ("buck/limits-r1", [15, 40, 29, 2, 0, 2, 0, 8, 0], true, 8),
        ("buck/limits-r2", [15, 33, 25, 2, 0, 2, 0, 1, 0], true, 4),
        ("buck/pcbc-r1", [15, 67, 27, 5, 3, 2, 0, 3, 0], true, 4),
        ("buck/pcbc-r2", [14, 62, 13, 3, 2, 1, 3, 3, 0], true, 4),
        ("c3_usb/kicad-r1", [19, 93, 67, 2, 0, 5, 0, 4, 0], true, 4),
        ("c3_usb/kicad-r2", [19, 87, 56, 3, 1, 4, 0, 1, 0], false, 4),
        ("c3_usb/limits-r1", [21, 93, 45, 5, 3, 6, 0, 2, 0], false, 4),
        ("c3_usb/limits-r2", [22, 104, 54, 3, 1, 6, 0, 1, 0], true, 4),
        ("c3_usb/pcbc-r1", [21, 168, 60, 4, 3, 1, 52, 3, 0], true, 4),
        ("c3_usb/pcbc-r2", [20, 169, 60, 3, 2, 1, 52, 4, 0], true, 4),
    ];
    let mut shapes: BTreeMap<String, usize> = BTreeMap::new();
    let mut max_fill = 0;
    for ((name, dir, stem), (cname, n, stackup, edges)) in corpus_boards().iter().zip(census) {
        assert_eq!(name, cname);
        let b = read_corpus(dir, stem);
        assert!(b.facts.is_empty(), "{name}: {:#?}", b.facts.iter().map(ToString::to_string).collect::<Vec<_>>());
        let rule_areas = b.zones.iter().filter(|z| z.rule_area.is_some()).count();
        let got = [
            b.footprints.len(),
            b.tracks.len(),
            b.vias.len(),
            b.zones.len(),
            rule_areas,
            b.zones.iter().map(|z| z.fills.len()).sum(),
            b.groups.len(),
            b.drawings.len(),
            b.tracks.iter().filter(|t| t.mid.is_some()).count(),
        ];
        assert_eq!(&got, n, "{name}");
        assert_eq!(b.stackup.is_some(), *stackup, "{name}");
        assert_eq!(b.outline.len(), 1, "{name}");
        assert_eq!(b.outline[0].edges.len(), *edges, "{name}");
        assert_eq!(b.version, 20260206);
        assert_eq!(b.copper, ["F.Cu", "B.Cu"]);
        for fp in &b.footprints {
            assert_eq!(fp.side, Side::Front, "{name} {}", fp.reference);
            assert!(fp.angle.quarter().is_some(), "{name} {} at {}", fp.reference, fp.angle);
            for p in &fp.pads {
                *shapes.entry(format!("{:?} {:?}", p.geom.kind, p.geom.shape)).or_default() += 1;
            }
        }
        for z in &b.zones {
            assert_eq!(z.rule_area.is_none(), b.is_copper_zone(z), "{name}: zones are copper or rule areas");
            assert!(z.rule_area.is_some() || z.filled, "{name}: every copper zone was saved filled");
            max_fill = max_fill.max(z.fills.iter().map(|f| f.pts.len()).max().unwrap_or(0));
        }
        // Where the stackup is written it is the profile's: Cu 0.035 mm, core 1.53 mm, Dk 4.6.
        if let Some(st) = &b.stackup {
            let cu: Vec<_> = st.layers.iter().filter(|l| l.kind == "copper").map(|l| l.thickness).collect();
            assert_eq!(cu, [Some(35_000), Some(35_000)], "{name}");
            let core: Vec<_> = st.layers.iter().filter(|l| l.kind == "core").collect();
            assert_eq!(core.len(), 1, "{name}");
            assert_eq!(core[0].thickness, Some(1_530_000), "{name}");
            assert_eq!(core[0].epsilon_r, Some(Dec::parse("4.6").unwrap()), "{name}");
        }
    }
    let want: BTreeMap<String, usize> = [
        ("NpThruHole Circle", 16),
        ("Smd Circle", 22),
        ("Smd Custom", 30),
        ("Smd Rect", 558),
        ("Smd RoundRect", 240),
        ("ThruHole Circle", 24),
        ("ThruHole Oval", 24),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    assert_eq!(shapes, want);
    assert_eq!(max_fill, 2574);
}

/// Each corpus footprint whose library is in the board's own directory is its library footprint's pads exactly:
/// local positions, local angles (the written angle less the footprint's), sizes, shapes, drills and layers.
#[test]
fn board_pads_are_their_library_pads_exactly() {
    let mut compared = 0;
    for (name, dir, stem) in corpus_boards() {
        let b = read_corpus(&dir, &stem);
        for fp in &b.footprints {
            let Some((lib, item)) = fp.lib_id.split_once(':') else { continue };
            let path = dir.join(format!("{lib}.pretty")).join(format!("{item}.kicad_mod"));
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let lib_pads = library_pads(&text).unwrap();
            let board: Vec<&PadGeom> = fp.pads.iter().map(|p| &p.geom).collect();
            assert_eq!(board, lib_pads.iter().collect::<Vec<_>>(), "{name} {} ({})", fp.reference, fp.lib_id);
            compared += 1;
        }
    }
    // The kicad and limits arms carry their footprints in a local library; the pcbc arm does not.
    assert_eq!(compared, 44);
}

/// A board pad's centre on the board is its footprint's position plus its local position turned by the footprint's
/// angle, the way KiCad turns it; its board angle is the angle KiCad wrote.
#[test]
fn a_pad_is_placed_by_its_footprints_turn() {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))\n{}\n)",
        "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 10 20 90) (property \"Reference\" \"R1\")
           (pad \"1\" smd rect (at -0.825 0 90) (size 0.8 0.95) (layers \"F.Cu\") (uuid \"a\"))
           (pad \"2\" smd rect (at 0.825 0.1 180) (size 0.8 0.95) (layers \"F.Cu\") (uuid \"b\")))"
    );
    let b = read(&text, "t.kicad_pcb").unwrap();
    let p = &b.footprints[0].pads;
    assert_eq!(p[0].geom.at, (-825_000, 0));
    assert_eq!(p[0].geom.angle, Angle::ZERO);
    assert_eq!(p[0].board_at, (10_000_000, 20_825_000));
    assert_eq!(p[1].geom.angle, Angle::parse("90").unwrap());
    assert_eq!(p[1].board_angle, Angle::parse("180").unwrap());
    // (0.825, 0.1) turned a quarter turn: (0.1, −0.825).
    assert_eq!(p[1].board_at, (10_100_000, 19_175_000));
    // The model pad's copper is in the footprint's frame: pad 2 turned 90 there spans 0.95 across x.
    assert_eq!(p[1].copper.size, (0.95, 0.8));
}

const KICAD9: &str = r#"(kicad_pcb
	(version 20241229)
	(generator "pcbnew")
	(generator_version "9.0")
	(general
		(thickness 1.6)
		(legacy_teardrops no)
	)
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
		(25 "Edge.Cuts" user)
	)
	(setup
		(pad_to_mask_clearance 0)
		(allow_soldermask_bridges_in_footprints no)
		(tenting front back)
	)
	(net 0 "")
	(net 1 "GND")
	(net 2 "/SW")
	(footprint "R:R_0603"
		(layer "F.Cu")
		(uuid "f1")
		(at 10 20 90)
		(property "Reference" "R1"
			(at 0 0 0)
			(layer "F.SilkS")
			(uuid "p1")
			(effects (font (size 1 1) (thickness 0.15)))
		)
		(property "Value" "10k"
			(at 0 1 0)
			(layer "F.Fab")
			(uuid "p2")
			(effects (font (size 1 1) (thickness 0.15)))
		)
		(attr smd)
		(pad "1" smd roundrect
			(at -0.825 0 90)
			(size 0.8 0.95)
			(layers "F.Cu" "F.Mask" "F.Paste")
			(roundrect_rratio 0.2173913043)
			(net 1 "GND")
			(pinfunction "A")
			(pintype "passive")
			(uuid "a1")
		)
		(pad "2" smd roundrect
			(at 0.825 0 90)
			(size 0.8 0.95)
			(layers "F.Cu" "F.Mask" "F.Paste")
			(roundrect_rratio 0.25)
			(net 2 "/SW")
			(pinfunction "B")
			(pintype "passive")
			(uuid "a2")
		)
	)
	(segment
		(start 10 19.175)
		(end 15 19.175)
		(width 0.25)
		(layer "F.Cu")
		(net 2)
		(uuid "s1")
	)
	(via
		(at 15 19.175)
		(size 0.6)
		(drill 0.3)
		(layers "F.Cu" "B.Cu")
		(free yes)
		(net 2)
		(uuid "v1")
	)
	(zone
		(net 1)
		(net_name "GND")
		(layer "B.Cu")
		(uuid "z1")
		(hatch edge 0.5)
		(connect_pads
			(clearance 0.5)
		)
		(min_thickness 0.25)
		(filled_areas_thickness no)
		(fill yes
			(thermal_gap 0.5)
			(thermal_bridge_width 0.5)
		)
		(polygon
			(pts
				(xy 0 0) (xy 30 0) (xy 30 30) (xy 0 30)
			)
		)
		(filled_polygon
			(layer "B.Cu")
			(pts
				(xy 1 1) (xy 29 1) (xy 29 29) (xy 1 29)
			)
		)
		(filled_polygon
			(layer "B.Cu")
			(island)
			(pts
				(xy 40 40) (xy 41 40) (xy 41 41)
			)
		)
	)
	(gr_rect
		(start 0 0)
		(end 30 30)
		(stroke
			(width 0.05)
			(type default)
		)
		(fill no)
		(layer "Edge.Cuts")
		(uuid "e1")
	)
)
"#;

/// KiCad 9 writes a net table and then numbers: `(net 2)` on a track, `(net 2 "/SW")` on a pad, `(net 1)` with
/// `(net_name "GND")` on a zone. Each resolves to its name; net 0 is no net.
#[test]
fn kicad9_net_numbers_resolve() {
    let b = read(KICAD9, "k9.kicad_pcb").unwrap();
    assert!(b.facts.is_empty(), "{:?}", codes(&b));
    assert_eq!(b.version, 20241229);
    assert_eq!(b.nets, ["GND", "/SW"]);
    let fp = &b.footprints[0];
    assert_eq!(fp.pads[0].net.as_deref(), Some("GND"));
    assert_eq!(fp.pads[1].net.as_deref(), Some("/SW"));
    assert_eq!(fp.pads[0].geom.roundrect_rratio.unwrap().to_string(), "0.2173913043");
    assert_eq!(b.tracks[0].net.as_deref(), Some("/SW"));
    assert_eq!(b.vias[0].net.as_deref(), Some("/SW"));
    assert!(b.vias[0].free);
    assert_eq!(b.zones[0].net.as_deref(), Some("GND"));
    assert_eq!(b.zones[0].fills.len(), 2);
    assert!(!b.zones[0].fills[0].island && b.zones[0].fills[1].island);
    assert_eq!(b.setup.tenting, Some(Tenting { front: true, back: true }));
    assert_eq!(b.thickness, 1_600_000);
    // The track starts on pad 2's centre: (0.825, 0) turned a quarter turn about (10, 20).
    assert_eq!(fp.pads[1].board_at, b.tracks[0].start);
    // A number with no table entry, or a name that disagrees with the table, is malformed.
    let bad = KICAD9.replace("(net 2)\n\t\t(uuid \"s1\")", "(net 7)\n\t\t(uuid \"s1\")");
    let b = read(&bad, "k9.kicad_pcb").unwrap();
    assert_eq!(codes(&b), [("kicad.malformed".to_string(), Severity::Error, Some(61))]);
    assert!(b.tracks.is_empty());
    let bad = KICAD9.replace("(net_name \"GND\")", "(net_name \"VIN\")");
    assert_eq!(codes(&read(&bad, "k9.kicad_pcb").unwrap())[0].0, "kicad.malformed");
}

/// A closed Edge.Cuts outline for a hand-written board.
const OUTLINE: &str = "(gr_rect (start -50 -50) (end 150 50) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"e\"))";

/// Coordinates are KiCad's decimal text read straight to nanometres; a seventh decimal is finer than KiCad's unit. The
/// exponent form KiCad writes for small angles names the same decimal; a word is no number.
#[test]
fn decimals_are_exact() {
    let seg = |start: &str| {
        format!(
            "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n\t(segment (start {start}) (end 0.000001 -0.5) (width 0.2) (layer \"F.Cu\") (net \"A\") (uuid \"s\"))\n\t{OUTLINE}\n)"
        )
    };
    let b = read(&seg("116.399999 -12.000001"), "t.kicad_pcb").unwrap();
    assert!(b.facts.is_empty());
    assert_eq!(b.tracks[0].start, (116_399_999, -12_000_001));
    assert_eq!(b.tracks[0].end, (1, -500_000));
    assert_eq!(b.tracks[0].width, 200_000);
    let b = read(&seg("116.3999999 0"), "t.kicad_pcb").unwrap();
    assert_eq!(codes(&b), [("kicad.unmapped".to_string(), Severity::Error, Some(2))]);
    assert!(b.tracks.is_empty(), "a coordinate the reader cannot hold leaves the track unread");
    let b = read(&seg("1e-3 0"), "t.kicad_pcb").unwrap();
    assert!(b.facts.is_empty());
    assert_eq!(b.tracks[0].start, (1_000, 0));
    let b = read(&seg("1.5e-7 0"), "t.kicad_pcb").unwrap();
    assert_eq!(codes(&b), [("kicad.unmapped".to_string(), Severity::Error, Some(2))]);
    let b = read(&seg("1x 0"), "t.kicad_pcb").unwrap();
    assert_eq!(codes(&b), [("kicad.malformed".to_string(), Severity::Error, Some(2))]);
}

/// A field no list names is a fact at its own line: an error on copper (the pad then names it as unmapped), a warning
/// on a footprint or the board.
#[test]
fn an_unknown_field_is_a_fact_at_its_line() {
    let text = "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
	(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0)
		(property \"Reference\" \"R1\")
		(wobble 3)
		(pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\")
			(padstack (mode front_inner_back))
			(uuid \"a\")))
	(via (at 0 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"A\") (backdrill 1) (uuid \"v\"))
	(zone (net \"A\") (layer \"F.Cu\") (uuid \"z\") (fill yes (blobs 2)) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))
	(zone (layer \"F.Cu\") (uuid \"k\") (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed) (glue allowed)) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))
	(gr_line (start 0 0) (end 1 0) (layer \"F.Cu\") (glow 1) (uuid \"g\"))
	(sparkle)
	{OUTLINE}
)";
    let b = read(&text.replace("{OUTLINE}", OUTLINE), "t.kicad_pcb").unwrap();
    let want = [
        ("kicad.unmapped", Severity::Warning, 12),
        ("kicad.unmapped", Severity::Warning, 4),
        ("kicad.unmapped", Severity::Error, 6),
        ("kicad.unmapped", Severity::Error, 8),
        ("kicad.unmapped", Severity::Error, 9),
        ("kicad.unmapped", Severity::Warning, 10),
        ("kicad.unmapped", Severity::Error, 11),
    ];
    let got: Vec<(&str, Severity, u32)> =
        b.facts.iter().map(|f| (f.code.as_str(), f.severity, f.at.as_ref().unwrap().line)).collect();
    // The board's own unknown (sparkle, line 12) is reported first, by the board's audit; then each object's, in file
    // order.
    assert_eq!(got, want);
    assert_eq!(b.facts[0].items[1], "kicad_pcb/sparkle");
    assert_eq!(b.footprints[0].pads[0].unmapped, ["pad/padstack"]);
    assert_eq!(b.footprints[0].unmapped, ["footprint/wobble"]);
    assert_eq!(b.vias[0].unmapped, ["via/backdrill"]);
    assert_eq!(b.zones[0].unmapped, ["zone/fill/blobs"]);
    assert_eq!(b.zones[1].unmapped, ["zone/keepout/glue"]);
    assert_eq!(b.drawings[0].unmapped, ["gr/glow"]);
    let fact = &b.facts[2];
    assert!(fact.message.contains("pad 1 of R1") && fact.message.contains("pad/padstack"), "{}", fact.message);
    assert_eq!(fact.items, ["pad 1 of R1", "pad/padstack", "a"]);
    assert_eq!(fact.at.as_ref().unwrap().file, "t.kicad_pcb");
    // An unknown version is a warning of its own.
    let b = read("(kicad_pcb (version 20990101))", "t.kicad_pcb").unwrap();
    assert_eq!(
        codes(&b),
        [
            ("kicad.version".to_string(), Severity::Warning, Some(1)),
            ("kicad.outline_open".to_string(), Severity::Error, Some(1))
        ]
    );
}

/// Edge.Cuts lines and arcs chain end to end into one loop, each turned to run on from the last; a gap is an error at
/// the end that meets nothing.
#[test]
fn outline_arcs_chain() {
    let b = read_corpus(&corpus_dir().join("buck/kicad-r1"), "buck");
    let edges = &b.outline[0].edges;
    assert_eq!(edges.len(), 8);
    let ends = |g: &Geom| match g {
        Geom::Line(a, b) => (*a, *b),
        Geom::Arc { start, end, .. } => (*start, *end),
        other => panic!("{other:?}"),
    };
    for i in 0..edges.len() {
        assert_eq!(
            ends(&edges[i].geom).1,
            ends(&edges[(i + 1) % edges.len()].geom).0,
            "edge {i} runs into edge {}",
            i + 1
        );
    }
    let arcs = edges.iter().filter(|e| matches!(e.geom, Geom::Arc { .. })).count();
    assert_eq!(arcs, 4);
    assert!(
        edges.windows(2).all(|w| matches!(w[0].geom, Geom::Arc { .. }) != matches!(w[1].geom, Geom::Arc { .. })),
        "lines and arcs alternate"
    );
    // An arc given backwards is turned: its start becomes its end, its mid stays.
    let text = "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
	(gr_line (start 0 0) (end 10 0) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"a\"))
	(gr_arc (start 0 0) (mid 5 -5) (end 10 0) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"b\"))
	(gr_line (start 20 0) (end 30 0) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"c\"))
	(gr_line (start 30 0) (end 30.000001 5) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"d\"))
)";
    let b = read(text, "t.kicad_pcb").unwrap();
    assert_eq!(b.outline.len(), 1);
    assert_eq!(
        b.outline[0].edges[1].geom,
        Geom::Arc { start: (10_000_000, 0), mid: (5_000_000, -5_000_000), end: (0, 0) }
    );
    assert_eq!(b.outline[0].edges[0].width, 50_000);
    assert_eq!(
        codes(&b),
        [
            ("kicad.outline_open".to_string(), Severity::Error, Some(4)),
            ("kicad.outline_open".to_string(), Severity::Error, Some(5))
        ]
    );
    assert!(b.facts[0].message.contains("(20, 0)"), "{}", b.facts[0].message);
}

/// A copper zone saved unfilled holds no copper in the board as saved: a warning.
#[test]
fn an_unfilled_copper_zone_is_a_warning() {
    let text = KICAD9.replace("(fill yes\n", "(fill\n");
    let b = read(&text, "k9.kicad_pcb").unwrap();
    assert_eq!(codes(&b), [("kicad.unfilled".to_string(), Severity::Warning, Some(78))]);
}

/// Every field the reader does not map states why, in words; no kind lists a field twice, and a field KiCad may
/// repeat is one the kind lists.
#[test]
fn every_ignored_field_has_a_reason() {
    for (kind, field, why) in kinds::ignored() {
        assert!(why.split_whitespace().count() >= 3, "{kind}/{field}: {why:?}");
    }
    for k in kinds::ALL {
        for (i, (f, _)) in k.fields.iter().enumerate() {
            assert!(!k.fields[..i].iter().any(|(g, _)| g == f), "{}/{f} is listed twice", k.name);
        }
        for r in k.repeats {
            assert!(k.field(r).is_some(), "{}/{r} repeats but is not listed", k.name);
        }
    }
    // The kinds named in a nested field are all checked here.
    for k in kinds::ALL {
        for (f, u) in k.fields {
            if let kinds::Use::Nested(n) = u {
                assert!(kinds::ALL.iter().any(|a| std::ptr::eq(*a, *n)), "{}/{f}", k.name);
            }
        }
    }
}

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(path)
}

/// A footprint flipped once through pcbnew (`tests/fixtures/flipped`, made by `make.py` with KiCad 10.0.6): its pads
/// (roundrect, chamfered, trapezoid, an oval slot, and custom pads with polygon, arc, rectangle, circle and line
/// primitives), read back through the flip rule, are its library footprint's pads; and every pad's centre and angle on the board, and every drawing's
/// points (line, rectangle, arc, circle, polygon), are where KiCad itself put them.
#[test]
fn flipped_footprint_matches_library() {
    let b = read(&std::fs::read_to_string(fixture("flipped/flipped.kicad_pcb")).unwrap(), "flipped.kicad_pcb").unwrap();
    assert_eq!(b.version, 20260206);
    is_where_kicad_put_it(&b);
}

/// The same board saved by the pinned KiCad 11 nightly (`tests/fixtures/kicad11/flipped.kicad_pcb`, `record.py`), in
/// file version 20261031 with each pose a `(transform …)`: every pad and drawing is still where KiCad 10.0.6 put them
/// (the upgrade moved no copper), with no fact of the version.
#[test]
fn the_pins_save_is_where_kicad_put_it() {
    let b = read(&std::fs::read_to_string(fixture("kicad11/flipped.kicad_pcb")).unwrap(), "flipped.kicad_pcb").unwrap();
    assert_eq!((b.version, b.generator_version.as_deref()), (20261031, Some("10.99")));
    is_where_kicad_put_it(&b);
}

/// The flipped fixture's board, from either save: its pads and drawings are KiCad 10.0.6's own answers
/// (`tests/fixtures/flipped/flipped.json`).
fn is_where_kicad_put_it(b: &KicadBoard) {
    let dir = fixture("flipped");
    let library = library_pads(&std::fs::read_to_string(dir.join("Flip.kicad_mod")).unwrap()).unwrap();
    // pcbnew's fresh board draws no outline.
    assert_eq!(codes(b), [("kicad.outline_open".to_string(), Severity::Error, Some(1))]);
    let answers: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("flipped.json")).unwrap()).unwrap();
    let nm = |v: &serde_json::Value| (v[0].as_i64().unwrap(), v[1].as_i64().unwrap());
    assert_eq!(
        b.footprints.iter().map(|f| (f.reference.as_str(), f.side)).collect::<Vec<_>>(),
        [("F1", Side::Front), ("F2", Side::Back), ("F3", Side::Back)]
    );
    for fp in &b.footprints {
        let want = &answers["footprints"][fp.reference.as_str()];
        assert_eq!(fp.at, nm(&want["at_nm"]));
        assert_eq!(fp.pads.len(), library.len());
        for (p, lib) in fp.pads.iter().zip(&library) {
            let as_library = match fp.side {
                Side::Front => p.geom.clone(),
                Side::Back => p.geom.flipped(&b.copper),
            };
            assert_eq!(as_library.differences(lib), [], "{} pad {}", fp.reference, lib.number);
            let kicad = &want["pads"][lib.number.as_str()];
            assert_eq!(p.board_at, nm(&kicad["at_nm"]), "{} pad {}", fp.reference, lib.number);
            let angle = Angle::new(Dec::parse(&format!("{}", kicad["angle"].as_f64().unwrap())).unwrap());
            assert_eq!(p.board_angle, angle, "{} pad {}", fp.reference, lib.number);
        }
        // Every drawing (a line, a rectangle, an arc, a circle, a polygon), moved onto the board by the footprint's
        // turn, is where KiCad put it, point for point.
        let drawn: Vec<(String, Vec<Pt>)> = fp
            .graphics
            .iter()
            .map(|g| {
                let (kind, pts) = match &g.graphic.geom {
                    Geom::Line(a, c) => ("Line", vec![*a, *c]),
                    Geom::Rect(a, c) => ("Rect", vec![*a, *c]),
                    Geom::Arc { start, mid, end } => ("Arc", vec![*start, *mid, *end]),
                    Geom::Circle { center, end } => ("Circle", vec![*center, *end]),
                    Geom::Poly(p) => ("Polygon", p.clone()),
                };
                (kind.to_string(), pts.into_iter().map(|p| fp.to_board(p)).collect())
            })
            .collect();
        let kicad: Vec<(String, Vec<Pt>)> = want["drawings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                (d["shape"].as_str().unwrap().to_string(), d["pts_nm"].as_array().unwrap().iter().map(nm).collect())
            })
            .collect();
        assert_eq!(drawn, kicad, "{}", fp.reference);
    }
    // The flip rule is what makes them equal: read as written, a back pad is mirrored.
    let f2 = &b.footprints[1];
    let diffs: Vec<String> = f2.pads[1].geom.differences(&library[1]).into_iter().map(|d| d.field).collect();
    assert_eq!(diffs, ["at", "chamfer", "layers"]);
    assert_eq!(f2.pads[1].geom.chamfer, ["top_right", "bottom_left"]);
}

/// A hand-written board: two copper layers and Edge.Cuts, the body, and a closed outline.
fn board(body: &str) -> KicadBoard {
    let text = format!(
        "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user) (5 \"F.SilkS\" user))\n{body}\n{OUTLINE}\n)"
    );
    read(&text, "t.kicad_pcb").unwrap()
}

fn facts(b: &KicadBoard) -> Vec<(String, Severity)> {
    b.facts.iter().map(|f| (f.code.clone(), f.severity)).collect()
}

fn one(code: &str, severity: Severity) -> Vec<(String, Severity)> {
    vec![(code.to_string(), severity)]
}

/// pcbnew 10.0.6's own board (`tests/fixtures/kicad_numbers`, made by `make.py`): it writes an angle as C's `%.10g`,
/// so `5e-05` and `1.234567891e-08`, and `360` for −1e-12 degrees; a ratio with up to 16 places; and a custom pad that
/// its library wrote without `options` with `(anchor circle)`. Every one reads to the decimal it names, and the custom
/// pad equals its library pad.
#[test]
fn kicad_writes_its_numbers_so() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/kicad_numbers");
    let b = read(&std::fs::read_to_string(dir.join("numbers.kicad_pcb")).unwrap(), "numbers.kicad_pcb").unwrap();
    assert_eq!(codes(&b), [("kicad.outline_open".to_string(), Severity::Error, Some(1))], "a fresh board, no outline");
    let mut fps: Vec<&KFootprint> = b.footprints.iter().collect();
    fps.sort_by_key(|f| f.at.0);
    // Pad 2 of each, in the order make.py placed them: the decimal each written angle and ratio names.
    let angles: Vec<String> = fps.iter().map(|f| f.pads[1].geom.angle.to_string()).collect();
    let ratios: Vec<String> = fps.iter().map(|f| f.pads[1].geom.roundrect_rratio.unwrap().to_string()).collect();
    assert_eq!(
        angles,
        ["0.0001234567891", "0.00005", "0", "0.3333333333", "90", "0.00000001234567891", "0", "179.1234568"]
    );
    assert_eq!(
        ratios,
        [
            "0.0000001234567891",
            "0.00000005",
            "0.36",
            "0.0003333333333",
            "0.09",
            "0.0000000000123457",
            "0",
            "0.1791234568"
        ]
    );
    let answers: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("numbers.json")).unwrap()).unwrap();
    let library = library_pads(&std::fs::read_to_string(dir.join("C.kicad_mod")).unwrap()).unwrap();
    for (fp, kicad) in fps.iter().zip(answers["pads"].as_array().unwrap()) {
        assert_eq!(fp.at.0, kicad["x_nm"].as_i64().unwrap());
        assert_eq!(kicad["custom_anchor_is_circle"], true);
        assert_eq!(kicad["custom_clearance_is_outline"], true);
        let custom = fp.pads[0].geom.custom.as_ref().unwrap();
        assert_eq!((custom.anchor.as_str(), custom.clearance.as_str()), ("circle", "outline"));
        assert_eq!(fp.pads[0].geom, library[0], "the library pad, written without options, is KiCad's");
    }
    // The model pad's copper: the anchor is a disc of the pad's size, then the primitive.
    let lib = sexp::parse(&std::fs::read_to_string(dir.join("C.kicad_mod")).unwrap()).unwrap();
    let copper = read_pad(lib.children("pad").next().unwrap(), Angle::ZERO).unwrap().copper;
    assert_eq!((copper[0].pts.as_slice(), copper[0].r), ([(0.0, 0.0)].as_slice(), 0.25));
}

/// An angle may carry as many places as a decimal holds (18), with no overflow anywhere: a footprint turned by
/// −10^−17 degrees holding a pad turned by 10^−18 more reads exactly (hand-computed: the footprint is at
/// 360 − 10^−17, the pad's local angle is the written one less that). A nineteenth place is finer than the reader holds.
#[test]
fn an_angle_of_any_place_count_reads() {
    let b = board(
        "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 10 5 -0.00000000000000001) (property \"Reference\" \"R1\")
           (pad \"1\" smd rect (at 0 0 0.000000000000000001) (size 1 1) (layers \"F.Cu\") (net \"A\") (uuid \"a\")))
         (footprint \"L:R\" (layer \"F.Cu\") (uuid \"g\") (at 20 5 1) (property \"Reference\" \"R2\")
           (pad \"1\" smd rect (at 0 0 0.000000000000000001) (size 1 1) (layers \"F.Cu\") (net \"A\") (uuid \"b\")))",
    );
    assert_eq!(facts(&b), []);
    let (f1, f2) = (&b.footprints[0], &b.footprints[1]);
    assert_eq!(f1.angle.to_string(), "359.99999999999999999");
    assert_eq!(f1.pads[0].geom.angle.to_string(), "0.000000000000000011");
    assert_eq!(f1.pads[0].board_angle.to_string(), "0.000000000000000001");
    assert_eq!(f2.pads[0].geom.angle.to_string(), "359.000000000000000001");
    assert_eq!(f1.pads[0].board_at, (10_000_000, 5_000_000));
    let b = board(
        "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 10 5 0.0000000000000000001) (property \"Reference\" \"R1\")
           (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"A\") (uuid \"a\")))",
    );
    assert_eq!(facts(&b), one("kicad.unmapped", Severity::Error));
    assert!(b.footprints.is_empty());
}

/// Everything KiCad plots on a copper layer or Edge.Cuts and the reader does not map is an error: an annotation
/// (kicad-cli 10.0.6 plots a dimension and a target on F.Cu), a curve, a visible footprint property (it plots a visible
/// Reference on F.Cu, not a hidden one), and an object of a kind no list names. Off those layers the known kinds are
/// read as nothing and an unknown one is a warning.
#[test]
fn what_the_reader_does_not_map_on_copper_is_an_error() {
    let on = |layer: &str| {
        board(&format!(
            "(dimension (type aligned) (layer \"{layer}\") (uuid \"d\") (pts (xy 0 0) (xy 1 0)) (height 1))
             (target plus (at 1 1) (size 5) (width 0.1) (layer \"{layer}\") (uuid \"t\"))
             (barcode (at 1 1) (layer \"{layer}\") (size 2 2) (text \"x\") (type qr) (uuid \"q\"))
             (table (column_count 1) (layer \"{layer}\") (uuid \"tb\") (cells))
             (image (at 1 1) (layer \"{layer}\") (uuid \"i\") (data \"\"))
             (gr_curve (pts (xy 0 0) (xy 1 1) (xy 2 1) (xy 3 0)) (stroke (width 0.1) (type solid)) (layer \"{layer}\") (uuid \"c\"))
             (gr_blob (layer \"{layer}\") (uuid \"u\"))
             (footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0)
               (property \"Reference\" \"R1\" (at 0 0 0) (layer \"{layer}\") (uuid \"p\"))
               (property \"Value\" \"10k\" (at 0 0 0) (layer \"{layer}\") (hide yes) (uuid \"v\"))
               (fp_text user \"x\" (at 0 0) (layer \"{layer}\") (uuid \"x\"))
               (fp_text user \"y\" (at 0 0) (layer \"{layer}\") (hide yes) (uuid \"y\"))
               (fp_curve (pts (xy 0 0) (xy 1 1) (xy 2 1) (xy 3 0)) (stroke (width 0.1) (type solid)) (layer \"{layer}\") (uuid \"fc\"))
               (fp_blob (layer \"{layer}\") (uuid \"fu\"))
               (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"a\")))"
        ))
    };
    let errors = |b: &KicadBoard| -> Vec<String> {
        b.facts.iter().filter(|f| f.severity == Severity::Error).map(|f| f.items[1].clone()).collect()
    };
    let b = on("F.Cu");
    assert!(b.facts.iter().all(|f| f.code == "kicad.unmapped" && f.severity == Severity::Error), "{:?}", facts(&b));
    assert_eq!(
        errors(&b),
        [
            "kicad_pcb/gr_blob",
            "dimension",
            "target",
            "barcode",
            "table",
            "image",
            "gr_curve",
            "footprint/fp_blob",
            "property",
            "fp_text",
            "fp_curve"
        ]
    );
    // On Edge.Cuts too: KiCad mills what it plots there.
    assert_eq!(errors(&on("Edge.Cuts")).len(), 11);
    // On silk the known kinds are nothing to the reader; the unknown ones are warnings.
    let b = on("F.SilkS");
    assert_eq!(facts(&b), vec![("kicad.unmapped".to_string(), Severity::Warning); 2]);
    assert_eq!(
        b.facts.iter().map(|f| f.items[1].as_str()).collect::<Vec<_>>(),
        ["kicad_pcb/gr_blob", "footprint/fp_blob"]
    );
}

/// A footprint the reader cannot read loses its pads: that is an error whatever its fault. One that holds no copper is
/// a warning.
#[test]
fn a_footprint_not_read_with_its_pads_is_an_error() {
    let fp = |pad: &str| {
        board(&format!(
            "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 10.1234567 5) (property \"Reference\" \"R1\") {pad}
               (fp_line (start 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"l\")))"
        ))
    };
    let b = fp("(pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"A\") (uuid \"a\"))");
    assert_eq!(facts(&b), one("kicad.unmapped", Severity::Error));
    assert!(b.footprints.is_empty());
    assert_eq!(facts(&fp("")), one("kicad.unmapped", Severity::Warning));
}

/// KiCad writes each single field once and reads the last of several (pcbnew 10.0.6 reads a segment written with two
/// widths and two nets by the second of each), so a field written twice is malformed and its object is not read.
#[test]
fn a_field_written_twice_is_malformed() {
    let b = board("(segment (start 0 0) (end 1 0) (width 0.25) (layer \"F.Cu\") (net \"A\") (width 0.1) (uuid \"s\"))");
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    assert!(b.facts[0].message.contains("(segment/width …) is written 2 times"), "{}", b.facts[0].message);
    assert!(b.tracks.is_empty());
    let b = board("(segment (start 0 0) (end 1 0) (width 0.25) (layer \"F.Cu\") (net \"A\") (net \"B\") (uuid \"s\"))");
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    let b = board(
        "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0) (property \"Reference\" \"R1\")
           (pad \"1\" smd rect (at 0 0) (size 1 1) (size 2 2) (layers \"F.Cu\") (uuid \"a\")))",
    );
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    assert!(b.footprints[0].pads.is_empty());
    let b = board(
        "(zone (net \"A\") (layer \"F.Cu\") (uuid \"z\") (fill yes (thermal_gap 0.5) (thermal_gap 0.3))
           (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))) (polygon (pts (xy 2 0) (xy 3 0) (xy 3 1))))",
    );
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    assert!(b.facts[0].message.contains("zone/fill/thermal_gap"), "{}", b.facts[0].message);
    // Fields KiCad writes many of are many: polygons, properties, pads.
    let b = board(
        "(zone (net \"A\") (layer \"F.Cu\") (uuid \"z\") (fill yes)
           (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))) (polygon (pts (xy 2 0) (xy 3 0) (xy 3 1))))",
    );
    assert_eq!(facts(&b), []);
    assert_eq!(b.zones[0].outline.len(), 2);
    // A board-level field KiCad writes once, written twice, is not a board KiCad wrote: the Err.
    let text = format!("(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal)) (setup) (setup) {OUTLINE})");
    let e = read(&text, "t.kicad_pcb").unwrap_err();
    assert_eq!(e.code, "kicad.malformed");
    assert!(e.message.contains("kicad_pcb/setup"), "{}", e.message);
}

/// The Err is for text KiCad could not have written as a board: not `(kicad_pcb …)`, or no whole-number version.
#[test]
fn only_text_that_is_no_board_is_the_err() {
    for text in ["(footprint \"x\")", "(kicad_pcb (layers (0 \"F.Cu\" signal)))", "(kicad_pcb (version 2026.1))", "((("]
    {
        assert_eq!(read(text, "t.kicad_pcb").unwrap_err().code, "kicad.malformed", "{text}");
    }
}

/// A hole, a corner and a layer are what KiCad writes or the object is malformed: `(drill D)` or `(drill oval W H)`
/// (pcbnew 10.0.6 reads `(drill 0.6 1.1)` as a 0.6 × 1.1 round hole, which no fab drills), a chamfer word that names a
/// corner, a track or via on one of the board's copper layers, a zone on its copper layers, no negative size.
#[test]
fn malformed_copper_is_not_read() {
    let pad = |inner: &str| {
        let size = if inner.starts_with("(size") { "" } else { "(size 1.2 1.2)" };
        board(&format!(
            "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0) (property \"Reference\" \"R1\")
               (pad \"1\" thru_hole circle (at 0 0) {size} (layers \"*.Cu\") (drill 0.6) {inner} (uuid \"a\")))"
        ))
    };
    let drill = |inner: &str| {
        board(&format!(
            "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0) (property \"Reference\" \"R1\")
               (pad \"1\" thru_hole circle (at 0 0) (size 1.2 1.2) (layers \"*.Cu\") {inner} (uuid \"a\")))"
        ))
    };
    assert_eq!(facts(&pad("")), []);
    assert_eq!(pad("").footprints[0].pads[0].geom.drill.as_ref().unwrap().size, (600_000, 600_000));
    assert_eq!(
        drill("(drill oval 0.6 1.1)").footprints[0].pads[0].geom.drill.as_ref().unwrap().size,
        (600_000, 1_100_000)
    );
    for bad in ["(drill 0.6 1.1)", "(drill oval 0.6)", "(drill)", "(drill -0.6)"] {
        let b = drill(bad);
        assert_eq!(facts(&b), one("kicad.malformed", Severity::Error), "{bad}");
        assert!(b.footprints[0].pads.is_empty(), "{bad}");
    }
    for bad in ["(chamfer top_left middle)", "(size -1 1)"] {
        let b = pad(bad);
        assert_eq!(facts(&b), one("kicad.malformed", Severity::Error), "{bad}");
        assert!(b.footprints[0].pads.is_empty(), "{bad}");
    }
    let seg = |layer: &str, width: &str| {
        board(&format!("(segment (start 0 0) (end 1 0) (width {width}) (layer \"{layer}\") (net \"A\") (uuid \"s\"))"))
    };
    assert_eq!(facts(&seg("B.Cu", "0.2")), []);
    for (layer, width) in [("In7.Cu", "0.2"), ("F.SilkS", "0.2"), ("F.Cu", "-0.2")] {
        let b = seg(layer, width);
        assert_eq!(facts(&b), one("kicad.malformed", Severity::Error), "{layer} {width}");
        assert!(b.tracks.is_empty());
    }
    let b = board("(via (at 0 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"F.SilkS\") (net \"A\") (uuid \"v\"))");
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    let b = board(
        "(zone (net \"A\") (layer \"In7.Cu\") (uuid \"z\") (fill yes) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))",
    );
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    assert!(b.zones.is_empty());
}

/// A KiCad 9 net table entry is a number and a name, nothing more; an extra word or list is a warning at its line.
#[test]
fn a_net_table_entry_is_checked() {
    let text = KICAD9.replace("(net 1 \"GND\")\n\t(net 2", "(net 1 \"GND\" bogus (x 1))\n\t(net 2");
    let b = read(&text, "k9.kicad_pcb").unwrap();
    assert_eq!(
        codes(&b),
        [
            ("kicad.unmapped".to_string(), Severity::Warning, Some(21)),
            ("kicad.unmapped".to_string(), Severity::Warning, Some(21))
        ]
    );
    assert_eq!(
        b.facts.iter().map(|f| f.items[1].as_str()).collect::<Vec<_>>(),
        ["kicad_pcb/net \"bogus\"", "kicad_pcb/net/x"]
    );
    assert_eq!(b.footprints[0].pads[0].net.as_deref(), Some("GND"));
}

/// A flipped arc's middle point is KiCad's recomputation, within `ARC_MID_SLACK_NM` (3·√2/2 nm) of the true circle.
/// Hand-computed: the arc from (−1, 0) through (0, −1) to (1, 0) mm is on the unit circle about the origin; a middle
/// point 2 nm further out is within the bound, 3 nm is not.
#[test]
fn a_flipped_arc_is_its_circle_within_kicads_rounding() {
    let pad = |mid: &str| {
        library_pads(&format!(
            "(footprint \"A\" (pad \"1\" smd custom (at 0 0) (size 0.5 0.5) (layers \"F.Cu\") (options (clearance outline) (anchor circle))
               (primitives (gr_arc (start -1 0) (mid 0 {mid}) (end 1 0) (width 0.1)))))"
        ))
        .unwrap()
        .remove(0)
    };
    let exact = pad("-1");
    assert_eq!(exact.differences(&pad("-1.000002")), []);
    assert_eq!(pad("-1.000002").differences(&exact), []);
    assert_eq!(
        exact.differences(&pad("-1.000003")).iter().map(|d| d.field.as_str()).collect::<Vec<_>>(),
        ["primitives/0"]
    );
    // The other side of the chord is another arc however near.
    assert_eq!(exact.differences(&pad("1")).len(), 1);
}

/// Edge.Cuts edges where three ends meet branch: an error at the point, and none of them is in a loop.
#[test]
fn an_outline_that_branches_is_open() {
    let line = |a: &str, b: &str, u: &str| {
        format!(
            "(gr_line (start {a}) (end {b}) (stroke (width 0.05) (type default)) (layer \"Edge.Cuts\") (uuid \"{u}\"))"
        )
    };
    let text = format!(
        "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n{}\n{}\n{}\n{}\n{}\n)",
        line("0 0", "10 0", "a"),
        line("10 0", "10 10", "b"),
        line("10 10", "0 0", "c"),
        line("10 0", "20 0", "d"),
        line("20 0", "10 10", "e"),
    );
    let b = read(&text, "t.kicad_pcb").unwrap();
    assert!(b.outline.is_empty());
    assert_eq!(
        codes(&b),
        [
            ("kicad.outline_open".to_string(), Severity::Error, Some(2)),
            ("kicad.outline_open".to_string(), Severity::Error, Some(3))
        ]
    );
    assert!(b.facts.iter().all(|f| f.message.contains("3 edges end there")), "{:?}", b.facts);
}

/// A footprint as the verdicts read it, without where it is in the file: its pose, attributes and every pad and drawing.
fn as_placed(f: &KFootprint) -> String {
    let pads: Vec<_> =
        f.pads.iter().map(|p| (&p.geom, p.board_at, p.board_angle, &p.net, &p.uuid, &p.overrides)).collect();
    let drawings: Vec<_> = f.graphics.iter().map(|g| (&g.graphic, &g.layer, &g.uuid)).collect();
    format!("{} {} {:?} {:?} {:?} {:?} {pads:?} {drawings:?}", f.reference, f.lib_id, f.side, f.at, f.angle, f.attrs)
}

fn kicad11(name: &str) -> KicadBoard {
    read(&std::fs::read_to_string(fixture("kicad11").join(name)).unwrap(), name).unwrap()
}

/// What the pinned KiCad did with each recorded case (`tests/fixtures/kicad11/scales.txt`, `record.py`).
fn kicad_said(case: &str) -> String {
    let text = std::fs::read_to_string(fixture("kicad11/scales.txt")).unwrap();
    let line = text.lines().find(|l| l.starts_with(&format!("{case}: "))).unwrap_or_else(|| panic!("{case}"));
    line[case.len() + 2..].to_string()
}

/// A footprint KiCad scales (`(scale 2 2)` on F1, which the nightly saves as written) is not read: KiCad scales its
/// copper (its IPC-D-356 export gives each of F1's pads twice the size it gives unscaled, `scale-2_2.d356` against
/// `flipped.d356`), so `kicad.unmapped` (E) names it at its line, and the board's other footprints read as they do
/// unscaled.
#[test]
fn a_scaled_footprint_is_not_read() {
    assert_eq!(kicad_said("(scale 2 2)"), "saved byte-equal to its input");
    let pads = |name: &str| -> Vec<(String, (i64, i64))> {
        let text = std::fs::read_to_string(fixture("kicad11").join(name)).unwrap();
        text.lines()
            .filter(|l| l.starts_with("327") || l.starts_with("317"))
            .map(|l| {
                let size = l.find("X0").map(|i| &l[i..]).unwrap();
                let (x, y) = (size[1..5].parse().unwrap(), size[6..10].parse().unwrap());
                (l[20..26].trim().to_string(), (x, y))
            })
            .collect()
    };
    let (unscaled, scaled) = (pads("flipped.d356"), pads("scale-2_2.d356"));
    assert_eq!(unscaled.len(), 18);
    for ((fp, a), (_, b)) in unscaled.iter().zip(&scaled) {
        if fp == "F1" {
            // KiCad's sizes are in 0.0001 inch, each rounded: twice, to the last digit.
            assert!((b.0 - 2 * a.0).abs() <= 1 && (b.1 - 2 * a.1).abs() <= 1, "{fp}: {a:?} → {b:?}");
        } else {
            assert_eq!(a, b, "{fp}");
        }
    }
    let base = kicad11("flipped.kicad_pcb");
    let b = kicad11("scale-2_2.kicad_pcb");
    let found: Vec<(String, Severity)> = b.facts.iter().map(|f| (f.code.clone(), f.severity)).collect();
    assert_eq!(found, [("kicad.unmapped".into(), Severity::Error), ("kicad.outline_open".into(), Severity::Error)]);
    let f = &b.facts[0];
    assert_eq!(
        (f.at.as_ref().unwrap().line, f.items.as_slice()),
        (92, ["footprint F1".to_string(), "scale".to_string()].as_slice())
    );
    assert!(f.message.contains("is 2 2: KiCad scales the footprint's copper"), "{}", f.message);
    assert_eq!(
        b.footprints.iter().map(as_placed).collect::<Vec<_>>(),
        base.footprints[1..].iter().map(as_placed).collect::<Vec<_>>()
    );
}

/// A scale KiCad reads as 1 reads as 1. `(scale 1.0 1.0)` is 1, with no fact. `(scale 0 0)` and `(scale -1 1)` are
/// no scale KiCad writes, and KiCad reads them as 1: its save of each is byte-equal to the unscaled board; so the reader
/// reads them as 1 with `kicad.malformed` (W) at the transform. `(scale inf 1)` KiCad refuses to load ("need a number
/// for 'scale X'"), so its footprint is malformed (E) and not read.
#[test]
fn a_scale_kicad_reads_as_one_reads_as_one() {
    let base = kicad11("flipped.kicad_pcb");
    for (case, file, warned) in [
        ("(scale 1.0 1.0)", "scale-1.0_1.0.kicad_pcb", false),
        ("(scale 0 0)", "scale-0_0.kicad_pcb", true),
        ("(scale -1 1)", "scale-minus1_1.kicad_pcb", true),
    ] {
        assert_eq!(kicad_said(case), "saved byte-equal to flipped.kicad_pcb", "{case}");
        let b = kicad11(file);
        assert_eq!(
            b.footprints.iter().map(as_placed).collect::<Vec<_>>(),
            base.footprints.iter().map(as_placed).collect::<Vec<_>>(),
            "{case}"
        );
        let mut want = vec![("kicad.outline_open".to_string(), Severity::Error, Some(1))];
        if warned {
            want.insert(0, ("kicad.malformed".to_string(), Severity::Warning, Some(95)));
            assert_eq!(b.facts[0].items, ["footprint F1", "transform/scale", "e809ef4a-78ce-4b5d-ba4b-c7442af506a3"]);
            assert!(b.facts[0].message.contains(&case[1..case.len() - 1]), "{}", b.facts[0].message);
        }
        assert_eq!(codes(&b), want, "{case}");
    }
    assert!(kicad_said("(scale inf 1)").starts_with("refused: rc 3: Failed to load board: need a number for 'scale X'"));
    let b = kicad11("scale-inf_1.kicad_pcb");
    assert_eq!(
        facts(&b),
        [("kicad.malformed".to_string(), Severity::Error), ("kicad.outline_open".to_string(), Severity::Error)]
    );
    assert_eq!(b.footprints.iter().map(|f| f.reference.as_str()).collect::<Vec<_>>(), ["F2", "F3"]);
}

/// KiCad 11's `non_component` pad (F1's pad 1 retyped, saved by the nightly as written) is read as such: copper with
/// no solder joint, its geometry and place as the smd pad it was.
#[test]
fn a_non_component_pad_reads_as_such() {
    assert_eq!(kicad_said("F1 pad 1 non_component"), "saved byte-equal to its input");
    let base = kicad11("flipped.kicad_pcb");
    let b = kicad11("non_component.kicad_pcb");
    assert_eq!(codes(&b), [("kicad.outline_open".to_string(), Severity::Error, Some(1))]);
    let (was, is) = (&base.footprints[0].pads[0], &b.footprints[0].pads[0]);
    assert_eq!((was.geom.kind, is.geom.kind), (PadKind::Smd, PadKind::NonComponent));
    assert_eq!(PadGeom { kind: PadKind::Smd, ..is.geom.clone() }, was.geom);
    assert_eq!((is.board_at, is.board_angle), (was.board_at, was.board_angle));
    assert_eq!(
        b.footprints[1..].iter().map(as_placed).collect::<Vec<_>>(),
        base.footprints[1..].iter().map(as_placed).collect::<Vec<_>>()
    );
}

/// A pose is `(at …)` or `(transform …)`, never both (KiCad writes one); a transform's pose puts the pads where the same
/// `(at …)` does.
#[test]
fn a_footprint_pose_is_at_or_transform() {
    let fp = |pose: &str| {
        board(&format!(
            "(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") {pose} (property \"Reference\" \"R1\")
               (pad \"1\" smd rect (at 1 0) (size 1 1) (layers \"F.Cu\") (uuid \"a\")))"
        ))
    };
    let b = fp("(transform (translate 10 5) (rotate 90) (scale 1 1))");
    assert_eq!(facts(&b), []);
    assert_eq!((b.footprints[0].at, b.footprints[0].angle), ((10_000_000, 5_000_000), Angle::new(Dec::from_int(90))));
    assert_eq!(b.footprints[0].pads[0].board_at, fp("(at 10 5 90)").footprints[0].pads[0].board_at);
    let b = fp("(at 10 5) (transform (translate 10 5) (rotate 0) (scale 1 1))");
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    assert!(b.facts[0].message.contains("(transform …) is written beside (at …)"), "{}", b.facts[0].message);
    assert!(b.footprints.is_empty());
}

/// F1's transform in the nightly's flipped board, as `record.py` writes each case over it.
const F1_TRANSFORM: &str = "(transform\n\t\t\t(translate 20 30)\n\t\t\t(rotate 90)\n\t\t\t(scale 1 1)\n\t\t)";

/// A transform reads as the pinned KiCad reads it (`tests/fixtures/kicad11/transforms.txt`, `record.py`): each case
/// KiCad refuses to load (a word or another field in the transform, a number more or fewer in a field, a field's
/// number no number) is `kicad.malformed` (E) and F1 is not read, the board's other footprints read; each case KiCad
/// loads (fields in another order, one absent) reads F1 where KiCad's own save of it puts F1, with no fact. A field
/// written twice KiCad reads as its last, and the reader holds it malformed, as it holds any field KiCad writes once.
#[test]
fn a_transform_reads_as_kicad_reads_it() {
    let base = std::fs::read_to_string(fixture("kicad11/flipped.kicad_pcb")).unwrap();
    let with_f1 = |transform: &str| {
        let (start, end) = (base.find("(footprint \"Flip\"").unwrap(), base.find(F1_TRANSFORM).unwrap());
        assert!(base[start..end].matches("(footprint").count() == 1, "F1's transform is F1's");
        read(&base.replacen(F1_TRANSFORM, transform, 1), "t.kicad_pcb").unwrap()
    };
    let others = |b: &KicadBoard| b.footprints.iter().filter(|f| f.reference != "F1").map(as_placed).collect::<Vec<_>>();
    let outline_open = ("kicad.outline_open".to_string(), Severity::Error);
    let answers = std::fs::read_to_string(fixture("kicad11/transforms.txt")).unwrap();
    let (mut refused, mut read_as_kicad, mut twice) = (0, 0, 0);
    for line in answers.lines() {
        let (written, said) = line.split_once('\t').unwrap();
        let b = with_f1(written);
        assert_eq!(others(&b), others(&with_f1(F1_TRANSFORM)), "{written}");
        let written_twice = ["(translate", "(rotate", "(scale"].iter().any(|f| written.matches(f).count() > 1);
        if let Some(kept) = said.strip_prefix("saved: ").filter(|_| !written_twice) {
            let kicad = with_f1(kept);
            assert_eq!(facts(&b), std::slice::from_ref(&outline_open), "{written}");
            let placed = |b: &KicadBoard| b.footprints.iter().map(as_placed).collect::<Vec<_>>();
            assert_eq!(placed(&b), placed(&kicad), "{written}");
            read_as_kicad += 1;
        } else {
            assert!(said.starts_with("refused: rc 3: Failed to load board: ") || written_twice, "{written}: {said}");
            assert_eq!(facts(&b), [("kicad.malformed".to_string(), Severity::Error), outline_open.clone()], "{written}");
            assert_eq!(b.facts[0].items[0], "footprint F1", "{written}");
            assert!(b.footprints.iter().all(|f| f.reference != "F1"), "{written}");
            if written_twice {
                assert!(b.facts[0].message.contains("is written twice"), "{written}: {}", b.facts[0].message);
                twice += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert_eq!((refused, read_as_kicad, twice), (12, 4, 2));
}

/// What KiCad 11's stackup adds to a dielectric layer is read: the frequency `epsilon_r` is stated at, and the model
/// that carries it to others; a model KiCad does not write is malformed.
#[test]
fn a_stackup_states_the_frequency_of_its_epsilon_r() {
    let b = kicad_stackup("(spec_frequency 1000000000) (dielectric_model djordjevic_sarkar)");
    let core = &b.stackup.as_ref().unwrap().layers[0];
    assert_eq!(
        (core.epsilon_r, core.spec_frequency, core.dielectric_model.as_deref()),
        (Some(Dec::parse("4.6").unwrap()), Some(Dec::from_int(1_000_000_000)), Some("djordjevic_sarkar"))
    );
    assert_eq!(facts(&b), []);
    let b = kicad_stackup("(spec_frequency 1000000000) (dielectric_model lorentz)");
    assert_eq!(facts(&b), one("kicad.malformed", Severity::Error));
    assert!(b.stackup.is_none());
}

fn kicad_stackup(fields: &str) -> KicadBoard {
    let text = format!(
        "(kicad_pcb (version 20261031) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
           (setup (stackup (layer \"dielectric 1\" (type \"core\") (thickness 1.51) (material \"FR4\") (epsilon_r 4.6) (loss_tangent 0.02) {fields})))
           {OUTLINE})"
    );
    read(&text, "t.kicad_pcb").unwrap()
}

/// Every keyword KiCad 11's board grammar adds over 10.0.6 (`pcbnew/pcb.keywords` at `0ef63a79e8` less 10.0.6's: 81,
/// none removed) has its place, so none is read without the reader saying what it does with it (§34.9): a field of a
/// kind (read, ignored with its reason, or off-mapped), a word inside a field the kind reads or ignores whole (the field
/// named, its use not nested), a value of a field the reader checks, or no board's token at all.
#[test]
fn every_kicad11_token_has_its_place() {
    enum At {
        /// A field of the kind.
        Field(&'static Kind),
        /// A word inside this field of the kind, which the reader reads or ignores whole.
        Inside(&'static Kind, &'static str),
        /// A value the reader checks, of this field of the kind.
        Value(&'static Kind, &'static str),
        /// Not a board token, for the reason.
        Elsewhere(&'static str),
    }
    use kinds::*;
    let fp_model = At::Inside(&FOOTPRINT, "model");
    let placement = At::Inside(&ZONE, "placement");
    let grid = At::Inside(&TOP, "grid_item");
    let drill_map = At::Inside(&TOP, "drill_map");
    let table = |t| At::Inside(&TOP, t);
    let profile = At::Inside(&SETUP, "drill_symbol_profile");
    let thieving = At::Inside(&ZONE_FILL, "thieving");
    let constraint = At::Inside(&TOP, "constraint");
    let chains = At::Inside(&TOP, "net_chains");
    let ellipse = At::Inside(&TOP, "gr_ellipse_arc");
    let ending = At::Inside(&GR, "start_shape");
    let places: Vec<(&str, At)> = vec![
        ("affects", grid),
        ("all", drill_map),
        ("arrow", At::Inside(&GR, "end_shape")),
        ("arrow_open", ending),
        ("assignment", profile),
        ("background", At::Elsewhere("unwritten: the formatter writes no such token")),
        ("body_pcb_gap", fp_model),
        ("castellated", table("drill_chart")),
        ("column", table("stackup_table")),
        ("connected_routing", placement),
        ("constant", At::Value(&STACK_LAYER, "dielectric_model")),
        ("constraint", At::Field(&TOP)),
        ("cursor", At::Inside(&TOP, "grid_item")),
        ("custom_property", At::Field(&PAD)),
        ("default_marks", At::Inside(&SETUP, "drill_symbol_profile")),
        ("dielectric_model", At::Field(&STACK_LAYER)),
        ("djordjevic_sarkar", At::Value(&STACK_LAYER, "dielectric_model")),
        ("dots", thieving),
        ("drill_chart", At::Field(&TOP)),
        ("drill_map", At::Field(&TOP)),
        ("drill_symbol_profile", At::Field(&SETUP)),
        ("driving", constraint),
        ("end_angle", ellipse),
        ("end_shape", At::Field(&GR)),
        ("exclude_from_sim", At::Value(&FOOTPRINT, "attr")),
        ("extent", At::Inside(&TOP, "grid_item")),
        ("extruded", At::Inside(&FOOTPRINT, "model")),
        ("filter", At::Inside(&TOP, "drill_chart")),
        ("fp_ellipse", At::Field(&FOOTPRINT)),
        ("fp_ellipse_arc", At::Field(&FOOTPRINT)),
        ("freeze_assignments", At::Inside(&SETUP, "drill_symbol_profile")),
        ("gap", At::Inside(&ZONE_FILL, "thieving")),
        ("gr_ellipse", At::Field(&TOP)),
        ("gr_ellipse_arc", At::Field(&TOP)),
        ("grid_item", At::Field(&TOP)),
        ("group_by", At::Inside(&SETUP, "drill_symbol_profile")),
        ("group_items", At::Inside(&ZONE, "placement")),
        ("guide_cross", At::Inside(&TOP, "drill_map")),
        ("ij", At::Inside(&TOP, "generated")),
        ("key", At::Inside(&SETUP, "drill_symbol_profile")),
        (
            "kicad_footprint_lib",
            At::Elsewhere(
                "the head of a footprint library file (.kicad_mod), which wraps one footprint; no board holds it",
            ),
        ),
        ("length", At::Inside(&GR, "end_shape")),
        ("link", At::Inside(&ZONE, "placement")),
        ("locked_items", At::Inside(&ZONE, "placement")),
        ("major_radius", At::Inside(&TOP, "gr_ellipse")),
        ("mark", At::Inside(&SETUP, "drill_symbol_profile")),
        ("member", At::Inside(&TOP, "constraint")),
        ("minor_radius", At::Inside(&TOP, "gr_ellipse")),
        ("net_chain", chains),
        ("net_chains", At::Field(&TOP)),
        ("non_component", At::Value(&PAD, "type")),
        ("npth", At::Inside(&TOP, "drill_map")),
        ("other_items", At::Inside(&ZONE, "placement")),
        ("outline_slots", At::Inside(&TOP, "drill_map")),
        ("overall_height", At::Inside(&FOOTPRINT, "model")),
        ("plated", At::Inside(&TOP, "drill_chart")),
        ("polar", At::Inside(&TOP, "grid_item")),
        ("rotation_angle", At::Inside(&TOP, "gr_ellipse")),
        ("routing", At::Inside(&TOP, "grid_item")),
        ("row_keys", At::Inside(&TOP, "stackup_table")),
        ("row_shapes", At::Inside(&TOP, "drill_chart")),
        ("sim_electrical_type", At::Field(&PAD)),
        ("sink", At::Inside(&PAD, "sim_electrical_type")),
        ("slots", At::Inside(&TOP, "drill_chart")),
        ("source", At::Inside(&PAD, "sim_electrical_type")),
        ("spacing", At::Inside(&TOP, "grid_item")),
        ("spec_frequency", At::Field(&STACK_LAYER)),
        ("square", At::Inside(&GR, "start_shape")),
        ("squares", At::Inside(&ZONE_FILL, "thieving")),
        ("stackup_table", At::Field(&TOP)),
        ("stagger", At::Inside(&ZONE_FILL, "thieving")),
        ("start_angle", At::Inside(&TOP, "gr_ellipse_arc")),
        ("start_shape", At::Field(&GR)),
        ("template", At::Inside(&TOP, "generated")),
        ("templates", At::Inside(&TOP, "generated")),
        ("terminal_pad", At::Inside(&TOP, "net_chains")),
        ("thieving", At::Field(&ZONE_FILL)),
        ("tick_interval", At::Inside(&TOP, "grid_item")),
        ("totals", At::Inside(&TOP, "drill_chart")),
        ("transform", At::Field(&FOOTPRINT)),
        ("translate", At::Inside(&FOOTPRINT, "transform")),
    ];
    let words: Vec<&str> = places.iter().map(|(w, _)| *w).collect();
    assert_eq!(words.len(), 81);
    let mut sorted = words.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(words, sorted, "in order, each once");
    for (word, at) in &places {
        match at {
            At::Field(k) => assert!(k.field(word).is_some(), "{word}: {} does not list it", k.name),
            At::Inside(k, f) => match k.field(f) {
                Some(Use::Read | Use::Ignored(_) | Use::OffMapped(_)) => {}
                other => panic!("{word}: {}/{f} is {other:?}, not read or ignored whole", k.name),
            },
            At::Value(k, f) => {
                let known = match *f {
                    "type" => ["smd", "thru_hole", "np_thru_hole", "connect", "non_component"].contains(word),
                    "attr" => IGNORED_ATTRS.iter().any(|(a, _)| a == word),
                    _ => k.field(f).is_some() && ["constant", "djordjevic_sarkar"].contains(word),
                };
                assert!(known, "{word}: no value of {}/{f}", k.name);
            }
            At::Elsewhere(why) => assert!(why.split_whitespace().count() >= 3, "{word}"),
        }
    }
    // The values the reader checks are the ones it reads: a non_component pad and the two dielectric models.
    let pad = "(pad \"1\" non_component rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"a\"))";
    let b = board(&format!("(footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0) (property \"Reference\" \"R1\") (attr smd exclude_from_sim) {pad})"));
    assert_eq!((facts(&b), b.footprints[0].pads[0].geom.kind), (vec![], PadKind::NonComponent));
}

/// What KiCad 11 adds that draws on a layer the reader maps is refused there and passed elsewhere: an ellipse (on the
/// board or in a footprint) and a line's end shape, on copper or Edge.Cuts, are `kicad.unmapped` (E); on silk, nothing.
/// Its other objects (a constraint, an editor grid, net chains, a drill chart or map, a stackup table) and fields (a
/// custom property, a pad's simulation type, a zone's thieving fill) are ignored with their reasons.
#[test]
fn what_kicad11_draws_on_a_mapped_layer_is_refused_there() {
    let on = |layer: &str| {
        board(&format!(
            "(gr_ellipse (center 5 5) (major_radius 2) (minor_radius 1) (rotation_angle 0) (stroke (width 0.1) (type solid)) (fill no) (layer \"{layer}\") (uuid \"e1\"))
             (gr_line (start 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (start_shape arrow (length 1) (width 0.5)) (layer \"{layer}\") (uuid \"l1\"))
             (drill_map (uuid \"dm\") (layer \"{layer}\") (offset 0 0) (size 1) (span all) (outline_slots no) (guide_cross no))
             (footprint \"L:R\" (layer \"F.Cu\") (uuid \"f\") (at 0 0) (property \"Reference\" \"R1\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"p\"))
               (fp_ellipse_arc (center 0 0) (major_radius 2) (minor_radius 1) (rotation_angle 0) (start_angle 0) (end_angle 90) (stroke (width 0.1) (type solid)) (layer \"{layer}\") (uuid \"e2\"))
               (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (sim_electrical_type source) (custom_property \"k\" \"v\") (uuid \"a\")))
             (constraint (type parallel) (uuid \"c\") (members (member \"l1\" whole) (member \"e1\" whole)))
             (grid_item xy (at 0 0) (extent 10) (spacing 1) (priority 0) (affects (cursor yes) (routing no) (placement no)) (uuid \"g\"))
             (zone (net \"A\") (layer \"F.Cu\") (uuid \"z\") (fill yes (mode thieving) (thieving (type dots) (size 1) (gap 1) (width 0.1) (stagger no) (orientation 0))) (custom_property \"k\" \"v\") (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))
             (net_chains (net_chain (name \"N\") (members (net \"A\"))))"
        ))
    };
    // On Edge.Cuts the lone line is also an open outline, which is not this test's.
    let errors = |b: &KicadBoard| -> Vec<String> {
        b.facts
            .iter()
            .filter(|f| f.code != "kicad.outline_open")
            .map(|f| format!("{:?} {} {}", f.severity, f.code, f.items[1]))
            .collect()
    };
    for layer in ["F.Cu", "Edge.Cuts"] {
        let b = on(layer);
        assert_eq!(
            errors(&b),
            [
                "Error kicad.unmapped gr_ellipse",
                "Error kicad.unmapped gr/start_shape",
                "Error kicad.unmapped drill_map",
                "Error kicad.unmapped fp_ellipse_arc"
            ],
            "{layer}"
        );
    }
    assert_eq!(errors(&on("F.SilkS")), Vec::<String>::new());
}

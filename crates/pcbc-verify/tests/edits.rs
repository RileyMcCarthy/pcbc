//! Edits a model can make to a board that change what it means (docs/rust-architecture.md §31), each on a copy of a
//! corpus project: what the edit is, and what verify must say about it. Every answer is read off the edit itself.

mod common;

use pcbc_ext::Workspace;
use pcbc_model::{Property, Status};
use pcbc_verify::Verified;
use std::path::PathBuf;

fn corpus_physics(name: &str) -> PathBuf {
    common::root().join("tests/corpus/h2h-2026-11").join(name)
}

/// The corpus project `board`/`arm` verified without KiCad under the physics file `physics`, on a copy.
fn clean(physics: &str, board: &str, arm: &str) -> Verified {
    let ws = common::project_copy(board, arm);
    pcbc_verify::verify(ws.path(), Some(&corpus_physics(physics)), common::no_kicad(), &common::cached_opts(board, arm))
}

/// The corpus project `board`/`arm`, its board text edited by `edit`, verified without KiCad under the physics file
/// `spec`.
fn edited(spec: &str, board: &str, arm: &str, edit: impl Fn(&str) -> String) -> (Workspace, Verified) {
    let ws = common::project_copy(board, arm);
    let name = format!("{board}.kicad_pcb");
    let text = String::from_utf8(std::fs::read(ws.path().join(&name)).unwrap()).unwrap();
    let new = edit(&text);
    assert_ne!(new, text, "the edit changes the board");
    ws.write(&name, new.as_bytes()).unwrap();
    let v = pcbc_verify::verify(ws.path(), Some(&corpus_physics(spec)), common::no_kicad(), &common::cached_opts(board, arm));
    (ws, v)
}

/// The text with `item` put in before the board's closing parenthesis.
fn with(text: &str, item: &str) -> String {
    let close = text.trim_end().len() - 1;
    format!("{}{item}\n{}", &text[..close], &text[close..])
}

fn status(v: &Verified, req: &str, p: Property) -> Option<Status> {
    v.verdicts.iter().find(|x| x.req == req && x.property == p).map(|x| x.status)
}

/// A second footprint with U1's Reference: buck kicad-r2 with one more "U1" holding only a pad "2" on SW, set on L1.1
/// (116.53, 88.85), and limits-r1 with a pad-less "U1" away from the copper. A pad's name then names copper of two
/// parts: `parity.duplicate_reference` (E), and no requirement is judged, so the clean boards' failing Path(SW) current
/// (kicad-r2, 0.5 mm against 1.089579 mm) and Under(U1) (limits-r1, 1.83 mm of SW under U1) can never read pass.
#[test]
fn a_reference_on_two_footprints_judges_nothing() {
    let decoy = |at: &str, pads: &str| {
        format!("(footprint \"decoy\" (layer \"F.Cu\") (uuid \"0000dec0-0000-4000-8000-000000000001\") (at {at}) (property \"Reference\" \"U1\" (at 0 0 0) (layer \"F.SilkS\") (hide yes) (uuid \"0000dec0-0000-4000-8000-000000000002\")) {pads})")
    };
    let pad2 = "(pad \"2\" smd rect (at 0 0) (size 0.5 0.5) (layers \"F.Cu\") (net \"SW\") (uuid \"0000dec0-0000-4000-8000-000000000003\"))";
    for (arm, at, pads, req, p) in [
        ("kicad-r2", "116.53 88.85", pad2, "Path(SW:U1.SW>L1.1)", Property::Current),
        ("limits-r1", "103 119 180", "", "Under(U1)", Property::Under),
    ] {
        let clean = clean("buck.gate-h2h.physics.star", "buck", arm);
        assert_eq!(status(&clean, req, p), Some(Status::Fail), "{arm}: the clean board fails {req}");
        let (_, v) = edited("buck.gate-h2h.physics.star", "buck", arm, |t| with(t, &decoy(at, pads)));
        assert!(v.facts.iter().any(|f| f.code == "parity.duplicate_reference" && f.is_error() && f.places.len() == 2), "{arm}: {:#?}", v.facts.iter().filter(|f| f.code.starts_with("parity")).collect::<Vec<_>>());
        assert_eq!(status(&v, req, p), Some(Status::NotChecked), "{arm}");
        assert!(v.verdicts.iter().all(|x| x.status != Status::Pass || x.stage != pcbc_model::Stage::Verify), "{arm}: nothing passes on the board");
    }
}

/// U1 on buck limits-r1 is its proven part (SOT-23-6, 0.532 mm pads at a 0.95 mm pitch: 0.418 mm apart), so compile
/// judges its land with the library's mask margins (none: a 0.418 mm dam). Opening its mask on the board moves the dam
/// that the fab sees: `(solder_mask_margin 0.17)` on the footprint leaves 0.418 − 2 × 0.17 = 0.078 mm, under the h2h
/// profile's 0.10 mm, a `parity.pad_gap` error on each neighbouring pair of two nets, and with KiCad's
/// `allow_soldermask_bridges` set too (which hides it from KiCad's DRC) the same; 0.15 mm leaves 0.118 mm, none.
#[test]
fn a_proven_lands_mask_opened_on_the_board_is_judged() {
    let open = |margin: &'static str, attr: bool| {
        move |t: &str| {
            let at = t.find("\"Reference\" \"U1\"").unwrap();
            let fp = t[..at].rfind("(footprint").unwrap();
            let line = fp + t[fp..].find("(at 110 110 180)").unwrap() + "(at 110 110 180)".len();
            let mut out = format!("{}\n\t\t(solder_mask_margin {margin}){}", &t[..line], &t[line..]);
            if attr {
                let a = fp + out[fp..].find("(attr smd)").unwrap();
                out.replace_range(a..a + "(attr smd)".len(), "(attr smd allow_soldermask_bridges)");
            }
            out
        }
    };
    let dams = |v: &Verified| -> Vec<String> {
        v.facts.iter().filter(|f| f.code == "parity.pad_gap" && f.is_error() && f.items.iter().all(|i| i.starts_with("U1."))).map(|f| f.message.clone()).collect()
    };
    let (_, v) = edited("buck.gate-h2h.physics.star", "buck", "limits-r1", open("0.17", false));
    let d = dams(&v);
    assert!(!d.is_empty() && d.iter().all(|m| m.contains("mask dam 0.078 mm")), "{d:#?}");
    let (_, v) = edited("buck.gate-h2h.physics.star", "buck", "limits-r1", open("0.17", true));
    let d = dams(&v);
    assert!(!d.is_empty() && d.iter().all(|m| m.contains("allows solder mask bridges")), "{d:#?}");
    let (_, v) = edited("buck.gate-h2h.physics.star", "buck", "limits-r1", open("0.15", false));
    assert!(dams(&v).is_empty(), "{:#?}", dams(&v));
}

/// U1.49 on c3_usb is one pin on several pads, all GND. Its first pad moved to 3V3 is on another net than the sheet
/// puts pin 49 on: `parity.pad_net` (E) naming U1.49, each pad held to the sheet's net of its number.
#[test]
fn every_pad_of_a_pin_is_on_its_net() {
    let (_, v) = edited("c3_usb.gate-h2h-land.physics.star", "c3_usb", "kicad-r1", |t| {
        let at = t.find("\"Reference\" \"U1\"").unwrap();
        let pad = at + t[at..].find("(pad \"49\"").unwrap();
        let net = pad + t[pad..].find("(net \"GND\")").unwrap();
        format!("{}(net \"3V3\"){}", &t[..net], &t[net + "(net \"GND\")".len()..])
    });
    let f: Vec<_> = v.facts.iter().filter(|f| f.code == "parity.pad_net" && f.items == ["U1.49"]).collect();
    assert_eq!(f.len(), 1, "{:#?}", v.facts.iter().filter(|f| f.code.starts_with("parity.")).collect::<Vec<_>>());
    assert!(f[0].message.contains("is on \"3V3\"") && f[0].message.contains("puts pin 49 on \"GND\"") && f[0].is_error(), "{}", f[0].message);
}

/// A fiducial is a copper dot with its mask opening on the side the parts are assembled on (buck's front). FID2 on buck
/// limits-r1 with its pad on F.Mask only (an opening and no dot), and with its pad moved to B.Cu and B.Mask, are each
/// `hygiene.fiducial` naming FID2; the clean board names FID2 only for its edge distance (the strict reading).
#[test]
fn a_fiducial_is_a_copper_dot_on_the_assembly_side() {
    let layers = |to: &'static str| {
        move |t: &str| {
            let at = t.find("\"Reference\" \"FID2\"").unwrap();
            let pad = at + t[at..].find("(layers \"F.Cu\" \"F.Mask\")").unwrap();
            format!("{}{to}{}", &t[..pad], &t[pad + "(layers \"F.Cu\" \"F.Mask\")".len()..])
        }
    };
    let side = |v: &Verified| v.facts.iter().any(|f| f.code == "hygiene.fiducial" && f.items == ["FID2"] && f.message.contains("the side the parts are assembled on"));
    let clean = clean("buck.gate-h2h.physics.star", "buck", "limits-r1");
    assert!(!side(&clean));
    for to in ["(layers \"F.Mask\")", "(layers \"B.Cu\" \"B.Mask\")"] {
        let (_, v) = edited("buck.gate-h2h.physics.star", "buck", "limits-r1", layers(to));
        assert!(side(&v), "{to}: {:#?}", v.facts.iter().filter(|f| f.code == "hygiene.fiducial").collect::<Vec<_>>());
    }
}

/// U1's body less its pads is a region on each layer less the pads on that layer: on buck kicad-r2 (Under(U1) passes) a
/// B.Cu SW track (119.8, 92) → (119.8, 90.65) → (120.2, 90.65) → (120.2, 92) runs under the body in the shadow of an
/// F.Cu pad, which is not a hole on B.Cu: Under(U1) fails with SW on B.Cu.
#[test]
fn copper_under_a_pads_shadow_on_another_layer_is_under_the_body() {
    let clean = clean("buck.gate-h2h.physics.star", "buck", "kicad-r2");
    assert_eq!(status(&clean, "Under(U1)", Property::Under), Some(Status::Pass));
    let seg = |a: (f64, f64), b: (f64, f64), n: u32| format!("(segment (start {} {}) (end {} {}) (width 0.3) (layer \"B.Cu\") (net \"SW\") (uuid \"0000beef-0000-4000-8000-00000000000{n}\"))", a.0, a.1, b.0, b.1);
    let (_, v) = edited("buck.gate-h2h.physics.star", "buck", "kicad-r2", |t| {
        with(t, &[seg((119.8, 92.0), (119.8, 90.65), 1), seg((119.8, 90.65), (120.2, 90.65), 2), seg((120.2, 90.65), (120.2, 92.0), 3)].join("\n"))
    });
    assert_eq!(status(&v, "Under(U1)", Property::Under), Some(Status::Fail));
    let u = v.verdicts.iter().find(|x| x.req == "Under(U1)").unwrap();
    assert!(u.evidence.iter().any(|m| m.name.contains("SW") && m.name.contains("B.Cu")), "{:#?}", u.evidence);
}

//! Compile on the circuit (docs/rust-architecture.md §32.9, §32.17 M4): a physics file and a sheet, the sheet as the
//! pinned KiCad exported it (`tests/fixtures/circuit/corpus/`, recorded by `record.py`), the library the
//! `components/` beside the physics file.

use pcbc_kicad::circuit::Circuit;
use pcbc_model::compiled::Compiled;
use pcbc_model::{Fact, Status};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus() -> PathBuf {
    root().join("tests/corpus/h2h-2026-11")
}

/// KiCad's recorded export of a sheet (`given-buck`, `buck-kicad-r1`, …), edited by `edit` before it is read.
fn export(name: &str, edit: impl Fn(String) -> String) -> Circuit {
    let text = std::fs::read_to_string(root().join(format!("tests/fixtures/circuit/corpus/{name}.net"))).unwrap();
    pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&edit(text)).unwrap())
}

/// The export with one part marked DNP, as KiCad writes the flag (`(property (name "dnp"))` before its sheetpath).
fn dnp(reference: &str) -> impl Fn(String) -> String + '_ {
    move |text: String| {
        let at = text.find(&format!("(ref \"{reference}\")")).unwrap();
        let path = at + text[at..].find("(sheetpath").unwrap();
        let line = text[..path].rfind('\n').unwrap() + 1;
        format!("{}\t\t\t(property\n\t\t\t\t(name \"dnp\")\n\t\t\t)\n{}", &text[..line], &text[line..])
    }
}

struct Out {
    compiled: Compiled,
    facts: Vec<Fact>,
}

/// Check and compile of the physics file on the circuit.
fn compile(physics: &str, c: &Circuit) -> Out {
    let path = corpus().join(physics);
    let loaded = pcbc_lang::load_physics(&path);
    let library = pcbc_lang::load_library(path.parent().unwrap());
    let (design, report) = pcbc_check::check_project(c, &loaded, &library);
    assert!(!design.stopped, "{physics}: {:#?}", report.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    let o = pcbc_compile::compile(&design, &report.verdicts, &report.unresolved).expect("a board");
    let mut facts = report.facts;
    facts.extend(o.facts);
    Out { compiled: o.compiled, facts }
}

fn ratings(o: &Out, reference: &str) -> Vec<(String, Status)> {
    o.compiled.ratings.iter().filter(|r| r.reference == reference).map(|r| (r.rating.clone(), r.status)).collect()
}

fn has(o: &Out, code: &str, reference: &str) -> bool {
    o.facts.iter().any(|f| f.code == code && f.message.starts_with(&format!("{reference} ")))
}

/// `en_at_12v_fails_on_the_h2h_sheet_and_passes_on_the_divider`: one physics file (the gate's, `buck.gate.physics.star`)
/// on two sheets. On `given/buck` EN is R_EN_BOT's divider of VIN, 12 x 105 / (511 + 105) = 2.045 V, within U1's
/// pin_volts_max[EN] 7 V (TI TPS54202 SLVSD26C §5.1): pass. On kicad-r1's sheet (the h2h circuit) R_EN alone ties EN to
/// VIN's 12 V: `part.rating_volts` on U1.
#[test]
fn en_at_12v_fails_on_the_h2h_sheet_and_passes_on_the_divider() {
    let divider = compile("buck.gate.physics.star", &export("given-buck", |t| t));
    assert!(ratings(&divider, "U1").contains(&("pin_volts_max[EN]".into(), Status::Pass)), "{:?}", ratings(&divider, "U1"));
    assert!(!has(&divider, "part.rating_volts", "U1"));
    let h2h = compile("buck.gate.physics.star", &export("buck-kicad-r1", |t| t));
    assert!(ratings(&h2h, "U1").contains(&("pin_volts_max[EN]".into(), Status::Fail)), "{:?}", ratings(&h2h, "U1"));
    let f = h2h.facts.iter().find(|f| f.code == "part.rating_volts").expect("part.rating_volts");
    assert!(f.is_error() && f.message.contains("pin EN on EN reaches 12 V, over its pin_volts_max[EN] 7 V"), "{f:#?}");
}

/// `a_gap_tolerance_judges_ratings_at_the_nominal`: `buck.physics.star` writes VIN's tol_pct as GAP. VIN surely stands
/// at its 12 V nominal, so EN (R_EN to VIN on kicad-r1's sheet) fails its 7 V at 12 V; U1.VIN's 30 V is within at the
/// nominal but has no bound, so it is not checked, naming the owed `Rail("VIN", tol_pct=)`.
#[test]
fn a_gap_tolerance_judges_ratings_at_the_nominal() {
    let o = compile("buck.physics.star", &export("buck-kicad-r1", |t| t));
    let r = ratings(&o, "U1");
    assert!(r.contains(&("pin_volts_max[EN]".into(), Status::Fail)), "{r:?}");
    assert!(r.contains(&("pin_volts_max[VIN]".into(), Status::NotChecked)), "{r:?}");
    let vin = o.compiled.ratings.iter().find(|x| x.reference == "U1" && x.rating == "pin_volts_max[VIN]").unwrap();
    match &vin.value {
        pcbc_model::compiled::Outcome::NotDerived { missing, reason } => {
            assert_eq!(missing, &["Rail(\"VIN\", tol_pct=)".to_string()]);
            assert!(reason.starts_with("the circuit surely reaches 12 V, within the rating, and has no bound"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert!(o.facts.iter().any(|f| f.code == "part.rating_volts" && f.message.contains("pin EN on EN reaches 12 V")));
}

/// `a_dnp_divider_leg_puts_vin_on_en`: R_EN_BOT marked DNP on `given/buck` (the flag as KiCad exports it) leaves R_EN
/// alone between VIN and EN, so EN reaches VIN's 12 V, over U1's 7 V: `part.rating_volts`.
#[test]
fn a_dnp_divider_leg_puts_vin_on_en() {
    let o = compile("buck.gate.physics.star", &export("given-buck", dnp("R_EN_BOT")));
    assert!(ratings(&o, "U1").contains(&("pin_volts_max[EN]".into(), Status::Fail)), "{:?}", ratings(&o, "U1"));
    assert!(o.facts.iter().any(|f| f.code == "part.rating_volts" && f.is_error() && f.message.contains("pin EN on EN reaches 12 V")));
}

/// `a_pair_kicad_does_not_read_as_a_pair_is_stated`: the gate's c3_usb physics file on `given/c3_usb`, its pair nets
/// USB_DP and USB_DN, which KiCad reads as one pair (the KAT on kicad-cli is `pcbc-verify/tests/kat_rules.rs`'s
/// `kat_pair_names_as_kicad_reads_them`): no `pair.kicad_unrecognised`. The same sheet and physics file with the two nets named
/// D_PLUS and D_MINUS (every name in the export and the physics files replaced): one, a warning, naming both.
#[test]
fn a_pair_kicad_does_not_read_as_a_pair_is_stated() {
    let pairs = |o: &Out| o.facts.iter().filter(|f| f.code == "pair.kicad_unrecognised").cloned().collect::<Vec<_>>();
    assert!(pairs(&compile("c3_usb.gate.physics.star", &export("given-c3_usb", |t| t))).is_empty());
    let dir = std::env::temp_dir().join(format!("pcbc-compile-pair-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rename = |t: String| t.replace("USB_DP", "D_PLUS").replace("USB_DN", "D_MINUS");
    for f in ["c3_usb.gate.physics.star", "c3_usb_reqs.star", "h2h_2026_11.star"] {
        std::fs::write(dir.join(f), rename(std::fs::read_to_string(corpus().join(f)).unwrap())).unwrap();
    }
    std::os::unix::fs::symlink(corpus().join("components"), dir.join("components")).unwrap();
    let path = dir.join("c3_usb.gate.physics.star");
    let loaded = pcbc_lang::load_physics(&path);
    let library = pcbc_lang::load_library(&dir);
    let c = export("given-c3_usb", rename);
    let (design, report) = pcbc_check::check_project(&c, &loaded, &library);
    let o = pcbc_compile::compile(&design, &report.verdicts, &report.unresolved).expect("a board");
    let _ = std::fs::remove_dir_all(&dir);
    let p: Vec<Fact> = o.facts.into_iter().filter(|f| f.code == "pair.kicad_unrecognised").collect();
    assert_eq!(p.len(), 1, "{p:#?}");
    assert_eq!((p[0].severity, p[0].items.as_slice()), (pcbc_model::Severity::Warning, &["D_PLUS".to_string(), "D_MINUS".to_string()][..]));
    assert_eq!(p[0].req.as_deref(), Some("Pair(D_PLUS/D_MINUS)"));
}

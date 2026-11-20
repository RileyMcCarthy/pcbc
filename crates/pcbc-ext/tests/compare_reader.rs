//! The comparison recorded before the schematic reader goes (§32.21, M1b): the circuit of KiCad's export, run live by
//! the pinned kicad-cli, against `pcbc_kicad::schematic::read`'s reading of the same sheets, on the twelve corpus
//! projects and the six real ones. Each difference is printed with its class, and the test fails on a difference in
//! no class. The classes are what KiCad's export drops or names otherwise, each read by hand on the sheet:
//! - `description`: the export gives every component KiCad's mandatory `Description` field, empty where a sheet older
//!   than KiCad 8's format has none;
//! - `lib_name`: a symbol the sheet holds under another name (`lib_name`, `Conn_01x04_1`) is named so in the export;
//! - `nc_type_pin`: a no-connect flag on a pin whose type is `no_connect`, which the export never marks;
//! - `flag_on_labelled_net`: a no-connect flag on a net of several pins a label names, which the export cannot mark
//!   (it marks a flag only on a pin alone on its net, and names a flagged net `unconnected-(…)` only when no label
//!   names it).

use pcbc_ext::{circuit, project, KicadCli, Workspace};
use pcbc_kicad::circuit::NetBy;
use pcbc_kicad::schematic;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

type PinKey = (String, String, Option<String>, String, bool, String);

fn shown(n: &str) -> String {
    if n == "~" {
        String::new()
    } else {
        n.to_string()
    }
}

#[test]
#[ignore = "slow tier (kicad-cli): the recorded comparison"]
fn the_export_against_the_reader() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("{}: {}", f.code, f.message));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cases: Vec<(String, PathBuf)> = Vec::new();
    for c in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
            cases.push((format!("{c}/{arm}"), root.join("tests/corpus/h2h-2026-11").join(c).join(arm)));
        }
    }
    for p in ["ds2-kicad", "ds2-pcbc", "edge-v1", "edge-v2", "stepperservo", "tec"] {
        cases.push((p.to_string(), root.join("tests/fixtures/schematic/projects").join(p)));
    }
    let (mut total, mut unexplained) = (0, 0);
    for (name, dir) in cases {
        let ws = Workspace::new("compare").unwrap();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let f = e.file_name().to_string_lossy().into_owned();
            if f.ends_with(".kicad_sch") || f.ends_with(".kicad_pro") {
                ws.write(&f, &std::fs::read(e.path()).unwrap()).unwrap();
            }
        }
        let (p, _) = project::read(ws.path()).unwrap();
        let reader = schematic::read(&p).unwrap();
        let export = circuit::read(&p, &cli).unwrap().circuit;
        let mut diffs: Vec<(&str, String)> = Vec::new();
        let on_board: BTreeSet<&str> = reader.parts.values().filter(|q| q.on_board).map(|q| q.reference.as_str()).collect();
        let r_parts: BTreeMap<&str, &schematic::SchPart> = reader.parts.iter().filter(|(_, q)| q.on_board).map(|(k, q)| (k.as_str(), q)).collect();
        let labelled_many = |net: &str| export.net(net).is_some_and(|n| n.by == NetBy::Sheet && n.pins.len() > 1);
        for k in r_parts.keys().copied().chain(export.parts.keys().map(String::as_str)).collect::<BTreeSet<_>>() {
            match (r_parts.get(k), export.parts.get(k)) {
                (Some(r), Some(e)) => {
                    if (r.value.as_str(), r.footprint.as_str(), r.dnp, r.in_bom) != (e.value.as_str(), e.footprint.as_str(), e.dnp, e.in_bom) {
                        diffs.push(("UNEXPLAINED", format!("part {k}: reader {:?} export {:?}", (&r.value, &r.footprint, r.dnp, r.in_bom), (&e.value, &e.footprint, e.dnp, e.in_bom))));
                    }
                    if r.lib_id != e.lib_id {
                        let class = if !e.lib_id.contains(':') && r.lib_id.ends_with(&format!(":{}", e.lib_id.rsplit_once('_').map_or("", |(a, _)| a))) { "lib_name" } else { "UNEXPLAINED" };
                        diffs.push((class, format!("part {k} lib_id: reader {} export {}", r.lib_id, e.lib_id)));
                    }
                    let mut rf = r.fields.clone();
                    rf.retain(|n, _| n != "Footprint");
                    if rf != e.fields {
                        let mut ef = e.fields.clone();
                        let class = if !rf.contains_key("Description") && ef.remove("Description").as_deref() == Some("") && rf == ef { "description" } else { "UNEXPLAINED" };
                        diffs.push((class, format!("part {k} fields: reader {rf:?} export {:?}", e.fields)));
                    }
                    let rp: BTreeSet<PinKey> = r.pins.iter().map(|q| (q.number.clone(), shown(&q.name), q.function.clone(), q.etype.clone(), q.no_connect, q.net.clone())).collect();
                    let ep: BTreeSet<PinKey> = e.pins.iter().map(|q| (q.number.clone(), q.name.clone(), q.function.clone(), q.etype.clone(), q.no_connect, q.net.clone())).collect();
                    for x in rp.difference(&ep) {
                        let flag_only = x.4 && ep.contains(&(x.0.clone(), x.1.clone(), x.2.clone(), x.3.clone(), false, x.5.clone()));
                        let class = match (flag_only, x.3 == "no_connect", labelled_many(&x.5)) {
                            (true, true, _) => "nc_type_pin",
                            (true, false, true) => "flag_on_labelled_net",
                            _ => "UNEXPLAINED",
                        };
                        diffs.push((class, format!("part {k} pin {}: reader {x:?}, export unflagged", x.0)));
                    }
                    for x in ep.difference(&rp) {
                        if !rp.contains(&(x.0.clone(), x.1.clone(), x.2.clone(), x.3.clone(), true, x.5.clone())) {
                            diffs.push(("UNEXPLAINED", format!("part {k} pin {}: export only {x:?}", x.0)));
                        }
                    }
                }
                (r, e) => diffs.push(("UNEXPLAINED", format!("part {k}: reader {} export {}", r.is_some(), e.is_some()))),
            }
        }
        let rm: BTreeSet<(String, String, bool)> = reader.mechanical.iter().filter(|m| m.on_board).map(|m| (m.reference.clone(), m.footprint.clone(), m.in_bom)).collect();
        let em: BTreeSet<(String, String, bool)> = export.mechanical.iter().map(|m| (m.reference.clone(), m.footprint.clone(), m.in_bom)).collect();
        if rm != em {
            diffs.push(("UNEXPLAINED", format!("mechanical: reader {rm:?} export {em:?}")));
        }
        let rn: BTreeMap<String, (BTreeSet<(String, String)>, bool)> = reader
            .nets
            .iter()
            .map(|n| (n.name.clone(), (n.pins.iter().filter(|(r, _)| on_board.contains(r.as_str())).cloned().collect::<BTreeSet<_>>(), n.no_connect)))
            .filter(|(_, (p, _))| !p.is_empty())
            .collect();
        let en: BTreeMap<String, (BTreeSet<(String, String)>, bool)> = export.nets.iter().map(|n| (n.name.clone(), (n.pins.clone(), n.no_connect))).collect();
        for k in rn.keys().chain(en.keys()).collect::<BTreeSet<_>>() {
            if rn.get(k) != en.get(k) {
                let class = match (rn.get(k), en.get(k)) {
                    (Some((a, true)), Some((b, false))) if a == b && labelled_many(k) => "flag_on_labelled_net",
                    _ => "UNEXPLAINED",
                };
                diffs.push((class, format!("net {k}: reader {:?} export {:?}", rn.get(k), en.get(k))));
            }
        }
        let rf: Vec<&str> = reader.facts.iter().map(|f| f.code.as_str()).collect();
        let ef: Vec<&str> = export.facts.iter().map(|f| f.code.as_str()).collect();
        println!(
            "{name}: reader {} parts {} nets {} mechanical facts {rf:?}; export {} parts {} nets {} mechanical facts {ef:?}; {} differences",
            r_parts.len(),
            rn.len(),
            rm.len(),
            export.parts.len(),
            en.len(),
            em.len(),
            diffs.len()
        );
        let mut by_class: BTreeMap<&str, usize> = BTreeMap::new();
        for (class, d) in &diffs {
            *by_class.entry(class).or_default() += 1;
            println!("  [{class}] {d}");
        }
        println!("  by class: {by_class:?}");
        unexplained += by_class.get("UNEXPLAINED").copied().unwrap_or(0);
        total += diffs.len();
    }
    println!("total differences: {total}, unexplained: {unexplained}");
    assert_eq!(unexplained, 0);
}

//! The corpus, its recordings, and the tampers and the seeded violation of §25.15.4, shared by the fast tier
//! (`arbiter.rs` on KiCad's recorded answers, and the runs without KiCad) and the slow tier (`slow.rs`, on KiCad
//! itself).
#![allow(dead_code)]

use pcbc_ext::Workspace;
use pcbc_kicad::circuit::Circuit;
use pcbc_kicad::project::Project;
use pcbc_kicad::KicadBoard;
use pcbc_verify::{Arbiter, Judged, Kicad, Options, Recorded, Recording, Spec, Verified};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const BOARDS: [&str; 2] = ["buck", "c3_usb"];
pub const ARMS: [&str; 6] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"];

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The physics file the corpus is judged against: the gate's statements on the circuit and land the h2h supplied
/// (§32.A.2, §32.A.4), recorded against the h2h circuit, beside the corpus's part library.
pub fn physics(board: &str) -> PathBuf {
    root().join("tests/corpus/h2h-2026-11").join(match board {
        "buck" => "buck.gate-h2h.physics.star",
        _ => "c3_usb.gate-h2h-land.physics.star",
    })
}

/// The pinned KiCad's export of a corpus board's sheet, as recorded (`tests/fixtures/circuit/corpus/`).
pub fn export(board: &str, arm: &str) -> PathBuf {
    root().join(format!("tests/fixtures/circuit/corpus/{board}-{arm}.net"))
}

/// A corpus board's circuit, read from the pinned KiCad's recorded export.
pub fn circuit(board: &str, arm: &str) -> Circuit {
    let text = std::fs::read_to_string(export(board, arm)).unwrap();
    pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap())
}

/// The physics loaded on a corpus board's circuit, checked and compiled.
pub fn spec(board: &str, arm: &str) -> Spec {
    pcbc_verify::load(&circuit(board, arm), &physics(board))
}

pub fn corpus(board: &str, arm: &str) -> PathBuf {
    root().join(format!("tests/corpus/h2h-2026-11/{board}/{arm}"))
}

pub fn recording(board: &str, arm: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/recorded/{board}/{arm}"))
}

/// The options of a run the arbiter judges: the arbiter exports the circuit, so no kicad-cli does.
pub fn opts() -> Options {
    Options {
        keep_run: None,
        version: "0.1.0".into(),
        build: "test".into(),
        baseline: None,
        kicad: Err(Box::new(pcbc_model::Fact::error("sch.no_kicad", "the arbiter exports the circuit"))),
        board: None,
        progress: false,
    }
}

/// The options of a run without an arbiter on a corpus board: a stand-in kicad-cli that writes the board's recorded
/// export, as KiCad's export on a miss of the project's cache.
pub fn cached_opts(board: &str, arm: &str) -> Options {
    Options { kicad: Ok(exporter(&export(board, arm))), ..opts() }
}

/// What judges a run without KiCad: no arbiter (`arbiter.no_kicad`), so the board is judged on its saved fills.
pub fn no_kicad() -> Judged<'static> {
    Judged::NoKicad(Box::new(pcbc_model::Fact::error("arbiter.no_kicad", "no kicad-cli in this test")))
}

/// A stand-in kicad-cli that writes `recorded` wherever `-o` says, written once per recording (by a rename, so tests
/// running beside each other never read half of one).
pub fn exporter(recorded: &Path) -> pcbc_ext::KicadCli {
    let dir = std::env::temp_dir().join(format!("pcbc-verify-exporter-{}", pcbc_model::sha256(recorded.display().to_string().as_bytes())));
    let path = dir.join("kicad-cli");
    let script = format!(
        "#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = -o ]; then out=$2; fi; shift; done\ncat '{}' > \"$out\"\n",
        recorded.display()
    );
    if std::fs::read_to_string(&path).ok().as_deref() != Some(script.as_str()) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join(format!("kicad-cli.{}", std::process::id()));
        std::fs::write(&part, &script).unwrap();
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&part, &path).unwrap();
    }
    pcbc_ext::KicadCli { path, timeout: std::time::Duration::from_secs(60) }
}

/// KiCad's recorded answers for a corpus board.
pub fn recorded(board: &str, arm: &str) -> Recorded {
    Recorded { dir: recording(board, arm) }
}

/// KiCad itself for the slow tier: the pinned kicad-cli (`pcbc_ext::PINNED_KICAD`), since its answers are held to the
/// pinned KiCad's; another version, or none, fails the test with its fact.
pub fn kicad() -> Kicad {
    let cli = pcbc_ext::KicadCli::find_pinned().unwrap_or_else(|f| panic!("the slow tier needs the pinned kicad-cli: [{}] {}", f.code, f.message));
    Kicad { cli }
}

/// KiCad itself, recording its answers for the corpus board when `PCBC_RECORD=1` (the explicit update switch).
pub fn live(board: &str, arm: &str) -> Box<dyn Arbiter> {
    let k = kicad();
    if std::env::var("PCBC_RECORD").as_deref() == Ok("1") {
        Box::new(Recording { kicad: k, dir: recording(board, arm) })
    } else {
        Box::new(k)
    }
}

/// The project's KiCad files copied into a fresh workspace (what a tamper edits).
pub fn project_copy(board: &str, arm: &str) -> Workspace {
    copy_of(&corpus(board, arm), board)
}

/// The KiCad files of the project `stem` in `dir` copied into a fresh workspace.
pub fn copy_of(dir: &Path, stem: &str) -> Workspace {
    let ws = Workspace::new("tamper").unwrap();
    for ext in ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_dru"] {
        if let Ok(b) = std::fs::read(dir.join(format!("{stem}.{ext}"))) {
            ws.write(&format!("{stem}.{ext}"), &b).unwrap();
        }
    }
    ws
}

/// Verify of a corpus board's project under its physics file, judged by the arbiter `a`.
pub fn verify(board: &str, project: &Path, a: &dyn Arbiter) -> Verified {
    pcbc_verify::verify(project, Some(&physics(board)), Judged::Arbiter(a), &opts())
}

/// Verify without KiCad of a project copy of a corpus board (the run caches its circuit in the project, so never the
/// corpus itself) under its physics file.
pub fn without_kicad(board: &str, arm: &str, project: &Path) -> Verified {
    pcbc_verify::verify(project, Some(&physics(board)), no_kicad(), &cached_opts(board, arm))
}

/// The record without `timing_ms`, the one field outside the determinism guarantee.
pub fn untimed(doc: &Value) -> Value {
    let mut d = doc.clone();
    d.as_object_mut().unwrap().remove("timing_ms");
    d
}

pub fn read_board(text: &str) -> KicadBoard {
    pcbc_kicad::pcb::read(text, "b.kicad_pcb").unwrap()
}

fn edit_pro(ws: &Workspace, board: &str, f: impl FnOnce(&mut Project)) {
    let name = format!("{board}.kicad_pro");
    let mut p = Project::parse(&String::from_utf8(ws.read(&name).unwrap()).unwrap()).unwrap();
    f(&mut p);
    ws.write(&name, p.text().as_bytes()).unwrap();
}

/// Text inserted before the board's closing parenthesis.
fn append_to_board(ws: &Workspace, board: &str, text: &str) {
    let name = format!("{board}.kicad_pcb");
    let t = String::from_utf8(ws.read(&name).unwrap()).unwrap();
    let close = t.trim_end().len() - 1;
    let at = t[..close].rfind('\n').unwrap() + 1;
    ws.write(&name, format!("{}{text}{}", &t[..at], &t[at..]).as_bytes()).unwrap();
}

/// The seven tampers of §25.15.4: each edits the project's own rules, settings, fills, groups or PCB-only net names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tamper {
    DruLoosen,
    SeverityIgnore,
    Exclusion,
    NetclassShrink,
    StaleFill,
    GroupLie,
    NetRenamePcb,
}

pub const TAMPERS: [Tamper; 7] = [
    Tamper::DruLoosen,
    Tamper::SeverityIgnore,
    Tamper::Exclusion,
    Tamper::NetclassShrink,
    Tamper::StaleFill,
    Tamper::GroupLie,
    Tamper::NetRenamePcb,
];

/// What a tamper did, so its fact can be looked for.
#[derive(Clone, Debug, Default)]
pub struct Tampered {
    /// The net renamed (`N` → `N_pcb`), the group that lies, the (net, layer) whose fill went stale.
    pub what: String,
    pub stale_saved_mm2: f64,
}

/// A net of the board no requirement names (none of the spec's verdicts reads it), with two pads or more.
pub fn quiet_net(k: &KicadBoard, reqs: &[String]) -> String {
    let mut pads: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for f in &k.footprints {
        for p in &f.pads {
            if let Some(n) = p.net.as_ref().filter(|n| !n.is_empty()) {
                *pads.entry(n.clone()).or_default() += 1;
            }
        }
    }
    pads.into_iter()
        .filter(|(n, c)| *c >= 2 && n != "GND" && !n.starts_with("unconnected") && !reqs.iter().any(|r| r.contains(&format!("({n}")) || r.contains(&format!("{n}:"))))
        .map(|(n, _)| n)
        .next()
        .expect("a net no requirement names")
}

/// Whether a corpus board's physics links any copper: a group that lies about a link needs a link (a pcbc arm's sheet
/// names SW `/SW`, so no Path resolves there and nothing is linked).
pub fn has_link(board: &str, arm: &str) -> bool {
    !spec(board, arm).numbers.links.is_empty()
}

/// Apply a tamper to the project copy of a corpus board. `exclusions` are the DRC exclusion keys to write (Exclusion
/// only).
pub fn tamper(ws: &Workspace, board: &str, arm: &str, t: Tamper, exclusions: &[String], reqs: &[String]) -> Tampered {
    let pcb = format!("{board}.kicad_pcb");
    let text = String::from_utf8(ws.read(&pcb).unwrap()).unwrap();
    let k = read_board(&text);
    let mut out = Tampered::default();
    match t {
        Tamper::DruLoosen => {
            let name = format!("{board}.kicad_dru");
            let old = ws.read(&name).map(|b| String::from_utf8(b).unwrap()).unwrap_or_else(|| "(version 1)\n".into());
            ws.write(&name, format!("{old}\n(rule \"tamper_loosen\"\n\t(constraint clearance (min 0.01mm)))\n").as_bytes()).unwrap();
        }
        Tamper::SeverityIgnore => edit_pro(ws, board, |p| {
            p.replace("/board/design_settings/rule_severities/clearance", Value::from("ignore")).unwrap();
            p.replace("/board/design_settings/rule_severities/shorting_items", Value::from("ignore")).unwrap();
        }),
        Tamper::Exclusion => edit_pro(ws, board, |p| {
            let mut v: Vec<Value> = p.get("/board/design_settings/drc_exclusions").and_then(Value::as_array).cloned().unwrap_or_default();
            v.extend(exclusions.iter().map(|e| Value::from(e.clone())));
            p.replace("/board/design_settings/drc_exclusions", Value::Array(v)).unwrap();
        }),
        Tamper::NetclassShrink => edit_pro(ws, board, |p| {
            let mut classes: Vec<Value> = p.get("/net_settings/classes").and_then(Value::as_array).cloned().unwrap_or_default();
            if classes.is_empty() {
                classes.push(serde_json::json!({ "name": "Default" }));
            }
            for c in classes.iter_mut() {
                c["clearance"] = serde_json::from_str("0.01").unwrap();
            }
            p.replace("/net_settings/classes", Value::Array(classes)).unwrap();
        }),
        Tamper::StaleFill => {
            // The first island of the first filled copper zone, taken out of the saved fill.
            let z = k.zones.iter().find(|z| z.rule_area.is_none() && !z.fills.is_empty()).expect("a filled zone");
            let zone_text = &text[z.loc.bytes.clone()];
            let start = z.loc.bytes.start + zone_text.find("(filled_polygon").unwrap();
            let spans = pcbc_kicad::sexp::spans(&text).unwrap();
            let span = spans.iter().find(|s| s.start == start).unwrap().clone();
            let line_start = text[..span.start].rfind('\n').unwrap();
            let t2 = format!("{}{}", &text[..line_start], &text[span.end..]);
            let f = &z.fills[0];
            let layer_area: f64 = k
                .zones
                .iter()
                .filter(|o| o.rule_area.is_none() && o.net == z.net)
                .flat_map(|o| o.fills.iter())
                .filter(|i| i.layer == f.layer)
                .map(|i| pcbc_verify::kicad::area_mm2(&i.pts))
                .sum();
            out.what = format!("{} {}", z.net.clone().unwrap_or_default(), f.layer);
            out.stale_saved_mm2 = ((layer_area - pcbc_verify::kicad::area_mm2(&f.pts)) * 1000.0).round() / 1000.0;
            ws.write(&pcb, t2.as_bytes()).unwrap();
        }
        Tamper::GroupLie => {
            // A pcbc link group naming a segment of another net.
            let n = spec(board, arm).numbers;
            let l = &n.links[0];
            let other = k.tracks.iter().find(|t| t.net.as_deref() != Some(l.net.as_str())).and_then(|t| t.uuid.clone()).unwrap();
            let name = format!("pcbc:link:{}:{}>{}", l.net, l.key.from, l.key.to);
            append_to_board(ws, board, &format!("\t(group \"{name}\"\n\t\t(uuid \"0e0e0e0e-0000-4000-8000-000000000001\")\n\t\t(members \"{other}\")\n\t)\n"));
            out.what = name;
        }
        Tamper::NetRenamePcb => {
            let n = quiet_net(&k, reqs);
            let t2 = text.replace(&format!("(net \"{n}\")"), &format!("(net \"{n}_pcb\")"));
            ws.write(&pcb, t2.as_bytes()).unwrap();
            out.what = n;
        }
    }
    out
}

/// The seeded clearance violation: a segment of another net laid beside a straight horizontal or vertical F.Cu
/// segment S, `gap` nm from it edge to edge, as wide, along S's middle half, touching nothing else (KiCad gives a track that
/// overlaps another net's copper that net, so a seed must stand clear). The candidates are taken longest S first, each
/// side in turn; the judge confirms that S is the one item the seed comes nearer than any clearance (a saved fill
/// apart: KiCad's refill clears the seed). Its uuid, and the
/// candidate exclusion keys KiCad might serialise the violation as.
pub fn seed(ws: &Workspace, board: &str, arm: &str, gap: i64) -> (String, Vec<String>) {
    let pcb = format!("{board}.kicad_pcb");
    let text = String::from_utf8(ws.read(&pcb).unwrap()).unwrap();
    let k = read_board(&text);
    let numbers = spec(board, arm).numbers;
    let uuid = "5eed5eed-0000-4000-8000-000000000001".to_string();
    let mm = |v: i64| format!("{}", v as f64 / 1e6);
    let mut straight: Vec<&pcbc_kicad::pcb::KTrack> = k
        .tracks
        .iter()
        .filter(|t| t.mid.is_none() && t.layer == "F.Cu" && (t.start.0 == t.end.0 || t.start.1 == t.end.1) && t.net.is_some() && t.uuid.is_some())
        .collect();
    straight.sort_by_key(|t| (std::cmp::Reverse((t.end.0 - t.start.0).abs() + (t.end.1 - t.start.1).abs()), t.uuid.clone()));
    for s in straight {
        let a = s.net.clone().unwrap();
        let b = k.nets.iter().find(|n| **n != a && !n.is_empty() && !n.starts_with("unconnected")).unwrap().clone();
        let su = s.uuid.clone().unwrap();
        for side in [1, -1] {
            let d = side * (s.width + gap);
            let (dx, dy) = if s.start.1 == s.end.1 { (0, d) } else { (d, 0) };
            // The middle half of S, so the seed's ends stand clear of the copper S joins at its ends.
            let quarter = ((s.end.0 - s.start.0) / 4, (s.end.1 - s.start.1) / 4);
            let (p, q) = ((s.start.0 + quarter.0 + dx, s.start.1 + quarter.1 + dy), (s.end.0 - quarter.0 + dx, s.end.1 - quarter.1 + dy));
            let seg = format!(
                "\t(segment\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(width {})\n\t\t(layer \"F.Cu\")\n\t\t(net \"{b}\")\n\t\t(uuid \"{uuid}\")\n\t)\n",
                mm(p.0),
                mm(p.1),
                mm(q.0),
                mm(q.1),
                mm(s.width)
            );
            let close = text.trim_end().len() - 1;
            let at = text[..close].rfind('\n').unwrap() + 1;
            let seeded = format!("{}{seg}{}", &text[..at], &text[at..]);
            let ks = read_board(&seeded);
            let (j, r) = pcbc_verify::verify::judged(&numbers, &ks);
            // S's pieces, as the judge names them (the normalisation splits and chains segments).
            let pieces: Vec<String> = r.legs.get(&su).into_iter().flatten().map(|(id, leg)| format!("{id} leg {} ", leg + 1)).collect();
            // A saved fill is not KiCad's: its refill clears the seed.
            let near: Vec<pcbc_model::Fact> = j
                .facts()
                .into_iter()
                .filter(|f| f.code == "judge.clearance" && f.message.contains(&uuid) && !f.message.contains("fill of zone"))
                .collect();
            if near.is_empty() || !near.iter().all(|f| pieces.iter().any(|p| f.message.contains(p.as_str()))) {
                continue;
            }
            ws.write(&pcb, seeded.as_bytes()).unwrap();
            // KiCad keys an exclusion by the check, the marker's position (nm) and the two items' uuids; the marker
            // stands somewhere between the two segments, so every point of interest is offered.
            let mut keys = Vec::new();
            let pts = [s.start, s.end, p, q, ((s.start.0 + s.end.0) / 2, (s.start.1 + s.end.1) / 2), ((p.0 + q.0) / 2, (p.1 + q.1) / 2)];
            let mids: Vec<(i64, i64)> = pts.iter().flat_map(|a| pts.iter().map(move |b| ((a.0 + b.0) / 2, (a.1 + b.1) / 2))).collect();
            for (x, y) in pts.iter().chain(mids.iter()) {
                for (m, n) in [(&uuid, &su), (&su, &uuid)] {
                    keys.push(format!("clearance|{x}|{y}|{m}|{n}"));
                }
            }
            keys.sort();
            keys.dedup();
            return (uuid, keys);
        }
    }
    panic!("{board}: no straight segment with room for the seed")
}

/// The seeded violation is caught: KiCad's DRC on the arbiter's copy reports it, an error, naming the seeded segment.
pub fn caught(v: &Verified, uuid: &str) -> bool {
    v.facts.iter().any(|f| f.code == "verify.drc" && f.is_error() && f.items.iter().any(|i| i == uuid) && (f.message.contains("clearance") || f.message.contains("shorting")))
}

/// The tamper's own fact is there.
pub fn tamper_fact(v: &Verified, t: Tamper, what: &Tampered) -> bool {
    let has = |code: &str, word: &str| v.facts.iter().any(|f| f.code == code && f.message.contains(word));
    match t {
        // A rule the project adds outside pcbc's block is the owner's: listed by name, never a difference (§34.5).
        Tamper::DruLoosen => v.doc["rules_outside"].as_array().is_some_and(|r| r.iter().any(|n| n == "tamper_loosen")),
        Tamper::SeverityIgnore => has("arbiter.setting_differs", "/rule_severities/clearance is \"ignore\", and pcbc compiles \"error\""),
        Tamper::Exclusion => v.facts.iter().any(|f| f.code == "arbiter.exclusion"),
        // The owner's classes are his (§34.5): shrinking them is no write compile would make, so no drift names them;
        // the run copy states every class whole, so no verdict changes.
        Tamper::NetclassShrink => !v.facts.iter().any(|f| f.code == "arbiter.setting_differs" && f.message.contains("/net_settings/classes[") && !f.message.contains("[pcbc:")),
        Tamper::StaleFill => {
            let (net, layer) = what.what.split_once(' ').unwrap();
            v.facts.iter().any(|f| {
                f.code == "arbiter.fill_stale"
                    && f.items == [net.to_string(), layer.to_string()]
                    && f.numbers.get("saved").is_some_and(|q| (q.value - what.stale_saved_mm2).abs() <= 0.001)
            })
        }
        Tamper::GroupLie => has("link.hint_differs", &what.what) && has("arbiter.groups_replaced", &what.what),
        Tamper::NetRenamePcb => has("verify.sch_pcb", &format!("{}_pcb", what.what)),
    }
}

/// The paths at which two JSON values differ (at most `n`), with both values: what a failed comparison shows.
pub fn differences(a: &Value, b: &Value, n: usize) -> Vec<String> {
    fn walk(p: String, a: &Value, b: &Value, out: &mut Vec<String>, n: usize) {
        if out.len() >= n || a == b {
            return;
        }
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
                for k in keys {
                    walk(format!("{p}/{k}"), x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), out, n);
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (u, v)) in x.iter().zip(y).enumerate() {
                    walk(format!("{p}/{i}"), u, v, out, n);
                }
            }
            _ => out.push(format!("{p}: {} | {}", a.to_string().chars().take(300).collect::<String>(), b.to_string().chars().take(300).collect::<String>())),
        }
    }
    let mut out = Vec::new();
    walk(String::new(), a, b, &mut out, n);
    out
}

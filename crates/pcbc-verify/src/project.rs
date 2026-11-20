//! The `.kicad_pro` keys pcbc owns (§25.9.3), their compiled values, the arbiter's merge and the drift they report.
//!
//! Each owned key is replaced whole in the arbiter's copy (and by `pcbc compile --write-rules` in the model's project);
//! every other key (UI presets, teardrops, text variables, net colours) is kept. A compiled value of `None` means the
//! key is removed, so KiCad reads its own default: that is how the copy states the pinned KiCad's ERC pin map, whose
//! defaults pcbc does not restate.

use crate::severities;
use pcbc_judge::numbers::Numbers;
use pcbc_kicad::project::{Project, ProjectError};
use pcbc_kicad::Dec;
use pcbc_model::{Design, Fact};
use serde_json::Value;
use std::collections::BTreeMap;

/// The keys pcbc owns, as JSON pointers, in the order the copy replaces them.
pub const OWNED: &[&str] = &[
    "/board/design_settings/rules/min_clearance",
    "/board/design_settings/rules/min_copper_edge_clearance",
    "/board/design_settings/rules/min_hole_clearance",
    "/board/design_settings/rules/min_hole_to_hole",
    "/board/design_settings/rules/min_silk_clearance",
    "/board/design_settings/rules/min_text_height",
    "/board/design_settings/rules/min_text_thickness",
    "/board/design_settings/rules/min_through_hole_diameter",
    "/board/design_settings/rules/min_track_width",
    "/board/design_settings/rules/min_via_annular_width",
    "/board/design_settings/rules/min_via_diameter",
    "/board/design_settings/rule_severities",
    "/board/design_settings/drc_exclusions",
    "/erc/rule_severities",
    "/erc/pin_map",
    "/erc/erc_exclusions",
    "/net_settings/classes",
    "/net_settings/netclass_patterns",
    "/net_settings/netclass_assignments",
];

/// The pinned KiCad's own `Default` class, as it writes it in a project it creates (`tests/fixtures/kicad-default
/// .kicad_pro`): the fields pcbc does not compile keep these values.
const KICAD_DEFAULT_CLASS: &str = r#"{"bus_width": 12, "clearance": 0.2, "diff_pair_gap": 0.25, "diff_pair_via_gap": 0.25, "diff_pair_width": 0.2, "line_style": 0, "microvia_diameter": 0.3, "microvia_drill": 0.1, "name": "Default", "pcb_color": "rgba(0, 0, 0, 0.000)", "priority": 2147483647, "schematic_color": "rgba(0, 0, 0, 0.000)", "track_width": 0.2, "tuning_profile": "", "via_diameter": 0.6, "via_drill": 0.3, "wire_width": 6}"#;

/// A length in mm as the project writes it: its exact decimal text (at most six places), never a float's.
pub fn mm(v: f64) -> Value {
    let text = format!("{:.6}", v);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    serde_json::from_str(if text.is_empty() || text == "-" { "0" } else { text }).expect("a decimal is JSON")
}

/// One owned key's compiled value (`None`: absent, KiCad's own default).
#[derive(Clone, Debug, PartialEq)]
pub struct Owned {
    pub pointer: &'static str,
    pub value: Option<Value>,
}

/// The compiled values of every owned key. A net is named as KiCad names it, which is the sheet's name (§32.2.3).
pub fn compiled(design: &Design, n: &Numbers) -> Vec<Owned> {
    let mut v: Vec<(&'static str, Option<Value>)> = Vec::new();
    if let Some(b) = &design.board {
        let l = &b.fab.limits;
        for (p, num) in [
            ("min_clearance", &l.clearance_min),
            ("min_copper_edge_clearance", &l.edge_clearance),
            ("min_hole_clearance", &l.pth_hole_clearance),
            ("min_hole_to_hole", &l.pad_hole_to_hole),
            ("min_silk_clearance", &l.silk_clearance),
            ("min_text_height", &l.silk_text),
            ("min_text_thickness", &l.silk_line),
            ("min_through_hole_diameter", &l.via_drill_min),
            ("min_track_width", &l.track_min),
            ("min_via_annular_width", &l.via_annular_min),
            ("min_via_diameter", &l.via_diameter_min),
        ] {
            let pointer = OWNED.iter().find(|o| o.ends_with(&format!("/{p}"))).expect("an owned key");
            v.push((pointer, Some(mm(num.value))));
        }
    }
    v.push(("/board/design_settings/rule_severities", Some(severities::drc_json())));
    v.push(("/board/design_settings/drc_exclusions", Some(Value::Array(Vec::new()))));
    v.push(("/erc/rule_severities", Some(severities::erc_json())));
    v.push(("/erc/pin_map", None));
    v.push(("/erc/erc_exclusions", Some(Value::Array(Vec::new()))));
    let (classes, patterns) = net_classes(design, n);
    v.push(("/net_settings/classes", Some(classes)));
    v.push(("/net_settings/netclass_patterns", Some(patterns)));
    v.push(("/net_settings/netclass_assignments", Some(Value::Null)));
    v.into_iter().map(|(pointer, value)| Owned { pointer, value }).collect()
}

/// `Default` at the fab's floor, and `pcbc:<net>` for each net with a compiled width: its widest link's least width,
/// with one exact pattern per class, the net's name.
fn net_classes(design: &Design, n: &Numbers) -> (Value, Value) {
    let base: serde_json::Map<String, Value> = serde_json::from_str(KICAD_DEFAULT_CLASS).expect("KiCad's class");
    let mut default = base.clone();
    if let Some(b) = &design.board {
        default.insert("clearance".into(), mm(b.fab.limits.clearance_min.value));
        default.insert("track_width".into(), mm(b.fab.limits.track_min.value));
        default.insert("via_diameter".into(), mm(b.fab.via.diameter.value));
        default.insert("via_drill".into(), mm(b.fab.via.drill.value));
    }
    let mut widths: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for l in &n.links {
        for w in l.widths.values() {
            if let Some(min) = w.min {
                let e = widths.entry(l.net.as_str()).or_insert(0);
                *e = (*e).max(min);
            }
        }
    }
    let mut classes = vec![Value::Object(default.clone())];
    let mut patterns = Vec::new();
    for (i, (net, w)) in widths.iter().enumerate() {
        let name = format!("pcbc:{net}");
        let mut c = default.clone();
        c.insert("name".into(), Value::from(name.clone()));
        c.insert("priority".into(), Value::from(i as i64));
        c.insert("track_width".into(), mm(*w as f64 / 1e6));
        classes.push(Value::Object(c));
        patterns.push(serde_json::json!({ "netclass": name, "pattern": net }));
    }
    (Value::Array(classes), Value::Array(patterns))
}

/// The project's text with every owned key replaced by its compiled value (removed where that is `None`), in KiCad's
/// form; and the keys that changed.
pub fn merge(text: &str, owned: &[Owned]) -> Result<(String, Vec<&'static str>), ProjectError> {
    let mut p = Project::parse(text)?;
    let mut replaced = Vec::new();
    for o in owned {
        let before = p.get(o.pointer).cloned();
        match &o.value {
            Some(v) => {
                p.replace(o.pointer, v.clone())?;
            }
            None => {
                p.remove(o.pointer);
            }
        }
        if !same_opt(before.as_ref(), o.value.as_ref()) {
            replaced.push(o.pointer);
        }
    }
    Ok((p.text(), replaced))
}

/// The project's text with every key pcbc owns removed (KiCad's default): the project file the arbiter's circuit is
/// exported with. Those keys shape no net, and pcbc compiles them only once the circuit is known, so the arbiter's
/// circuit reads the sheets and the owner's own settings (text variables among them), and no key a tamper can reach.
pub fn bare(text: &str) -> Result<String, ProjectError> {
    let none: Vec<Owned> = OWNED.iter().map(|pointer| Owned { pointer, value: None }).collect();
    merge(text, &none).map(|(t, _)| t)
}

/// Two JSON values equal, numbers compared as exact decimals (`0.1` and `0.10` are one length).
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (Dec::parse(&x.to_string()), Dec::parse(&y.to_string())) {
            (Ok(p), Ok(q)) => p == q,
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn same_opt(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => same(x, y),
        (None, None) => true,
        _ => false,
    }
}

fn shown(v: Option<&Value>) -> String {
    match v {
        None => "absent (KiCad's default)".into(),
        Some(v) => {
            let s = v.to_string();
            if s.len() > 160 {
                format!("{}… ({} bytes)", &s[..s.char_indices().nth(150).map_or(s.len(), |c| c.0)], s.len())
            } else {
                s
            }
        }
    }
}

/// Where a project's value differs from the compiled one: each differing leaf by its path under the key (an object's
/// keys, an array's indices when both have one length), with both values.
fn diffs(path: &str, have: Option<&Value>, want: Option<&Value>, out: &mut Vec<String>) {
    match (have, want) {
        (Some(Value::Object(h)), Some(Value::Object(w))) => {
            let keys: std::collections::BTreeSet<&String> = h.keys().chain(w.keys()).collect();
            for k in keys {
                diffs(&format!("{path}/{k}"), h.get(k), w.get(k), out);
            }
        }
        (Some(Value::Array(h)), Some(Value::Array(w))) if named(h) && named(w) => {
            let by = |v: &Vec<Value>| -> BTreeMap<String, Value> {
                v.iter().map(|x| (x["name"].as_str().unwrap_or_default().to_string(), x.clone())).collect()
            };
            let (h, w) = (by(h), by(w));
            let keys: std::collections::BTreeSet<&String> = h.keys().chain(w.keys()).collect();
            for k in keys {
                diffs(&format!("{path}/{k}"), h.get(k), w.get(k), out);
            }
        }
        (Some(Value::Array(h)), Some(Value::Array(w))) if h.len() == w.len() => {
            for (i, (a, b)) in h.iter().zip(w).enumerate() {
                diffs(&format!("{path}/{i}"), Some(a), Some(b), out);
            }
        }
        _ if !same_opt(have, want) => out.push(format!("{} is {}, compiled {}", if path.is_empty() { "it" } else { path }, shown(have), shown(want))),
        _ => {}
    }
}

/// Every element an object with a name (net classes): compared by name, not by place.
fn named(v: &[Value]) -> bool {
    !v.is_empty() && v.iter().all(|x| x.get("name").is_some_and(Value::is_string))
}

fn difference(have: Option<&Value>, want: Option<&Value>) -> String {
    let mut out = Vec::new();
    diffs("", have, want, &mut out);
    out.join("; ")
}

/// `arbiter.setting_differs`, one per owned key whose project value differs from its compiled one, with both values;
/// `arbiter.exclusion`, one per DRC or ERC exclusion the project writes.
pub fn drift(project: &Project, owned: &[Owned], file: &str) -> Vec<Fact> {
    let mut out = Vec::new();
    for o in owned {
        let have = project.get(o.pointer);
        if !same_opt(have, o.value.as_ref()) {
            out.push(
                Fact::warning(
                    "arbiter.setting_differs",
                    format!("{file} {}: {} (the arbiter's copy replaces it whole)", o.pointer, difference(have, o.value.as_ref())),
                )
                .items([o.pointer.to_string()]),
            );
        }
    }
    for (pointer, which) in [("/board/design_settings/drc_exclusions", "DRC"), ("/erc/erc_exclusions", "ERC")] {
        for e in project.get(pointer).and_then(Value::as_array).into_iter().flatten() {
            let key = match e {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.first().and_then(Value::as_str).unwrap_or_default().to_string(),
                other => other.to_string(),
            };
            out.push(
                Fact::warning(
                    "arbiter.exclusion",
                    format!("{file} excludes the {which} finding {key:?}; the arbiter's copy excludes nothing, so what it hid is its own fact"),
                )
                .items([key]),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// The `Default` class pcbc starts from is the pinned KiCad's own.
    #[test]
    fn the_default_class_is_kicads() {
        let p = Project::parse(&std::fs::read_to_string(root().join("tests/fixtures/kicad-default.kicad_pro")).unwrap()).unwrap();
        let theirs = &p.get("/net_settings/classes").unwrap()[0];
        let ours: Value = serde_json::from_str(KICAD_DEFAULT_CLASS).unwrap();
        assert!(same(theirs, &ours), "{theirs}");
    }

    #[test]
    fn lengths_are_written_as_exact_decimals() {
        assert_eq!(mm(0.127).to_string(), "0.127");
        assert_eq!(mm(0.1 + 0.2).to_string(), "0.3");
        assert_eq!(mm(2.0).to_string(), "2");
        assert!(same(&serde_json::from_str("0.10").unwrap(), &mm(0.1)));
    }
}

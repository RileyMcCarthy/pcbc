//! What pcbc writes into a KiCad project's `.kicad_pro`, two ways (§25.9.3, §34.5).
//!
//! - **The arbiter's run copy** (`OWNED`, `compiled`, `merge`): every key pcbc owns is replaced whole, so KiCad judges
//!   the copy under pcbc's policy alone; every other key (UI presets, teardrops, text variables, net colours) is kept.
//!   A compiled value of `None` means the key is removed, so KiCad reads its own default: that is how the copy states
//!   the pinned KiCad's ERC pin map, whose defaults pcbc does not restate.
//! - **The owner's project** (`namespace`): pcbc writes only its own namespace. The `pcbc:<net>` classes (a track
//!   width, at a priority below every owner class's, so it wins where both match, and no other field, so every other
//!   field still comes from the owner's class) and one pattern each, whose text no owner pattern uses; a fab minimum
//!   the project holds laxer than the profile's, raised to it; a DRC severity the project holds laxer than the policy's,
//!   raised. Never `Default` or another class, another pattern, an assignment, an exclusion, any ERC setting, or a
//!   minimum compile does not own. Each write is listed (`Write`), and drift (`drift`) is the writes compile would make.
//!
//! A key a project does not write holds KiCad's own default: the pinned KiCad's project for a new board
//! (`tests/fixtures/kicad-default.kicad_pro`, made by `kicad-default.make.py`), compiled in, says what that is.

use crate::severities;
use pcbc_judge::numbers::Numbers;
use pcbc_kicad::project::{Project, ProjectError};
use pcbc_kicad::Dec;
use pcbc_model::{Design, Fact};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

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

/// The pinned KiCad's own project for a new board: the value of every key a project leaves out.
const PIN_DEFAULT: &str = include_str!("../../../tests/fixtures/kicad-default.kicad_pro");

fn pin_default() -> &'static Project {
    static P: std::sync::OnceLock<Project> = std::sync::OnceLock::new();
    P.get_or_init(|| Project::parse(PIN_DEFAULT).expect("the pin's default project parses"))
}

/// The pinned KiCad's own `Default` class, as it writes it in a project it creates: the fields pcbc does not compile
/// keep these values.
fn kicad_default_class() -> serde_json::Map<String, Value> {
    pin_default().get("/net_settings/classes/0").and_then(Value::as_object).cloned().expect("the pin's Default class")
}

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

/// Each net with a compiled width, and its class's track width: its widest link's least width, nm.
fn class_widths(n: &Numbers) -> BTreeMap<&str, i64> {
    let mut widths: BTreeMap<&str, i64> = BTreeMap::new();
    for l in &n.links {
        for w in l.widths.values() {
            if let Some(min) = w.min {
                let e = widths.entry(l.net.as_str()).or_insert(0);
                *e = (*e).max(min);
            }
        }
    }
    widths
}

/// `Default` at the fab's floor, and `pcbc:<net>` for each net with a compiled width: its widest link's least width,
/// with one exact pattern per class, the net's name.
fn net_classes(design: &Design, n: &Numbers) -> (Value, Value) {
    let mut default = kicad_default_class();
    if let Some(b) = &design.board {
        default.insert("clearance".into(), mm(b.fab.limits.clearance_min.value));
        default.insert("track_width".into(), mm(b.fab.limits.track_min.value));
        default.insert("via_diameter".into(), mm(b.fab.via.diameter.value));
        default.insert("via_drill".into(), mm(b.fab.via.drill.value));
    }
    let widths = class_widths(n);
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

/// One of the owner's own net classes as KiCad's DRC holds a net to it: what a compiled clearance rule must not lower.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerClass {
    pub name: String,
    pub clearance_mm: f64,
    /// Its differential pair gap, where it is under the clearance: KiCad then holds the two nets of a coupled pair of
    /// the class to the gap, not the clearance (`drc_engine.cpp` on the pin, "A narrower diffpair gap overrides the
    /// netclass min clearance").
    pub pair_gap_mm: Option<f64>,
    /// KiCad's priority: of the classes a net takes, the least priority that states a clearance governs it, a tie by
    /// name (`NET_SETTINGS::makeEffectiveNetclass`).
    pub priority: i64,
}

/// The owner's classes in a project's text that state a clearance (every class but pcbc's), `Default` at the pin's own
/// when the project states none; nothing when the text is no project. A class written without a priority takes the one
/// KiCad's schema migration gives it: `Default` the greatest, every other its place among the others.
pub fn owner_classes(text: &str) -> Vec<OwnerClass> {
    let Ok(p) = Project::parse(text) else { return Vec::new() };
    let classes = p.get("/net_settings/classes").and_then(Value::as_array).cloned().unwrap_or_default();
    let class = |c: &Value, place: i64| -> Option<OwnerClass> {
        let name = c.get("name").and_then(Value::as_str)?;
        let clearance_mm = c.get("clearance").and_then(Value::as_f64)?;
        let priority = c.get("priority").and_then(Value::as_i64).unwrap_or(if name == "Default" { i64::from(i32::MAX) } else { place });
        let pair_gap_mm = c.get("diff_pair_gap").and_then(Value::as_f64).filter(|g| *g < clearance_mm);
        Some(OwnerClass { name: name.to_string(), clearance_mm, pair_gap_mm, priority })
    };
    let mut place = 0;
    let mut out = Vec::new();
    for c in &classes {
        let name = c.get("name").and_then(Value::as_str).unwrap_or_default();
        if name.starts_with(CLASS_PREFIX) {
            continue;
        }
        if let Some(oc) = class(c, place) {
            out.push(oc);
        }
        if name != "Default" {
            place += 1;
        }
    }
    if !out.iter().any(|c| c.name == "Default") {
        out.extend(class(&Value::Object(kicad_default_class()), 0));
    }
    out
}

/// The owner's board minimum clearance where he holds it above the fab profile's floor (the pin's default where the
/// project states none): his own number, which a compiled rule must not lower (KiCad's custom rule replaces the board
/// minimum, measured on the pin, §34.5). At or under the floor it is none: compile raises a laxer one to the floor,
/// and the block states the floor itself. None too when the text is no project or the design has no fab profile.
pub fn owner_minimum(text: &str, design: &Design) -> Option<f64> {
    let floor = design.board.as_ref()?.fab.limits.clearance_min.value;
    let p = Project::parse(text).ok()?;
    let pointer = "/board/design_settings/rules/min_clearance";
    let held = p.get(pointer).or_else(|| pin_default().get(pointer)).and_then(Value::as_f64)?;
    (held > floor && !same(&mm(held), &mm(floor))).then_some(held)
}

/// The prefix of every class pcbc writes into the owner's project.
pub const CLASS_PREFIX: &str = "pcbc:";

/// One write compile makes into the owner's project: the key (a JSON pointer, an array element by its name in
/// brackets), its value before (None: absent, KiCad's default) and after (None: removed).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Write {
    pub key: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

/// A severity's strictness: `ignore` below `warning` below `error`.
fn strictness(s: &str) -> u8 {
    match s {
        "error" => 2,
        "warning" => 1,
        _ => 0,
    }
}

/// A net name as a regular expression matches it, its metacharacters escaped.
fn escaped(net: &str) -> String {
    net.chars().fold(String::new(), |mut out, c| {
        if "\\.+*?()[]{}|^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
        out
    })
}

/// The pattern text of `pcbc:<net>`: KiCad matches a class pattern anchored, as a regular expression and as a
/// wildcard, so `^<net>$` matches the net alone, and no owner pattern is the bare net name in that form (KiCad keys a
/// pattern by its text, so writing his own text would re-point his pattern, §34.5). Should an owner pattern be that
/// text too, the expression is wrapped in a group until it is one no owner pattern uses.
fn pattern_text(net: &str, owner: &BTreeSet<String>) -> String {
    let mut body = escaped(net);
    loop {
        let text = format!("^{body}$");
        if !owner.contains(&text) {
            return text;
        }
        body = format!("({body})");
    }
}

/// pcbc's namespace as compiled for a project (§34.5): what compile writes into its `.kicad_pro` and what Sync holds
/// KiCad's open project to. A minimum or a severity is a floor: the project holds it, or a stricter value of its own.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Namespace {
    /// The `pcbc:<net>` classes, as the project writes them: a track width, at one below the least of 0 and every owner
    /// class's priority (`Default`'s aside), and no other rule field.
    pub classes: Vec<Value>,
    /// One pattern per class (`{netclass, pattern}`), its text one no owner pattern uses.
    pub patterns: Vec<Value>,
    /// The fab minimums by their key under `/board/design_settings/rules`, in mm.
    pub minimums: BTreeMap<String, Value>,
    /// The DRC severities by their key under `/board/design_settings/rule_severities`.
    pub severities: BTreeMap<String, String>,
}

const CLASSES: &str = "/net_settings/classes";
const PATTERNS: &str = "/net_settings/netclass_patterns";
const RULES: &str = "/board/design_settings/rules/";
const SEVERITIES: &str = "/board/design_settings/rule_severities/";

fn array(p: &Project, pointer: &str) -> Vec<Value> {
    p.get(pointer).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn ours(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_str).is_some_and(|s| s.starts_with(CLASS_PREFIX))
}

/// pcbc's namespace for the project `p` (its owner classes set the classes' priority, his pattern texts the patterns').
fn target(p: &Project, design: &Design, n: &Numbers) -> Namespace {
    let least = array(p, CLASSES)
        .iter()
        .filter(|c| !ours(c, "name") && c.get("name").and_then(Value::as_str) != Some("Default"))
        .filter_map(|c| c.get("priority").and_then(Value::as_i64))
        .fold(0, i64::min);
    let template = kicad_default_class();
    let widths = class_widths(n);
    let classes = widths
        .iter()
        .map(|(net, w)| {
            let mut c = serde_json::Map::new();
            for k in ["pcb_color", "schematic_color", "tuning_profile"] {
                c.insert(k.into(), template[k].clone());
            }
            c.insert("name".into(), Value::from(format!("{CLASS_PREFIX}{net}")));
            c.insert("priority".into(), Value::from(least - 1));
            c.insert("track_width".into(), mm(*w as f64 / 1e6));
            Value::Object(c)
        })
        .collect();
    let owner_texts: BTreeSet<String> =
        array(p, PATTERNS).iter().filter(|x| !ours(x, "netclass")).filter_map(|x| x.get("pattern").and_then(Value::as_str)).map(str::to_string).collect();
    let patterns = widths
        .keys()
        .map(|net| serde_json::json!({ "netclass": format!("{CLASS_PREFIX}{net}"), "pattern": pattern_text(net, &owner_texts) }))
        .collect();
    let minimums = compiled(design, n)
        .into_iter()
        .filter_map(|o| Some((o.pointer.strip_prefix(RULES)?.to_string(), o.value?)))
        .collect();
    let severities = severities::DRC.iter().map(|c| (c.key.to_string(), c.severity.to_string())).collect();
    Namespace { classes, patterns, minimums, severities }
}

/// The owner's project with pcbc's namespace written (§34.5): its new text, every write, and the namespace. With no
/// write the text is the project's own, byte for byte.
pub fn namespace(text: &str, design: &Design, n: &Numbers) -> Result<(String, Vec<Write>, Namespace), ProjectError> {
    let mut p = Project::parse(text)?;
    let ns = target(&p, design, n);
    let mut writes = Vec::new();
    let by_name = |v: &[Value], key: &str| -> BTreeMap<String, Value> { v.iter().map(|x| (x[key].as_str().unwrap_or_default().to_string(), x.clone())).collect() };
    // The classes and then the patterns: the owner's as they stand, then pcbc's.
    for (pointer, key, new_ours) in [(CLASSES, "name", &ns.classes), (PATTERNS, "netclass", &ns.patterns)] {
        let (old_ours, owner): (Vec<Value>, Vec<Value>) = array(&p, pointer).into_iter().partition(|c| ours(c, key));
        let id = if pointer == CLASSES { "name" } else { "pattern" };
        let (old, new) = (by_name(&old_ours, id), by_name(new_ours, id));
        let mut changed = false;
        for name in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            if !same_opt(old.get(name), new.get(name)) {
                writes.push(Write { key: format!("{pointer}[{name}]"), old: old.get(name).cloned(), new: new.get(name).cloned() });
                changed = true;
            }
        }
        if changed {
            p.replace(pointer, Value::Array(owner.into_iter().chain(new_ours.iter().cloned()).collect()))?;
        }
    }
    // The fab minimums the project holds laxer than the profile, raised.
    for (key, want) in &ns.minimums {
        let pointer = format!("{RULES}{key}");
        let have = p.get(&pointer).cloned();
        let held = have.clone().or_else(|| pin_default().get(&pointer).cloned());
        let laxer = match (held.as_ref().and_then(Value::as_f64), want.as_f64()) {
            (Some(h), Some(w)) => !same(&mm(h), &mm(w)) && h < w,
            _ => true,
        };
        if laxer {
            p.replace(&pointer, want.clone())?;
            writes.push(Write { key: pointer, old: have, new: Some(want.clone()) });
        }
    }
    // The DRC severities the project holds laxer than the policy, raised.
    for (key, want) in &ns.severities {
        let pointer = format!("{SEVERITIES}{key}");
        let have = p.get(&pointer).cloned();
        let held = have.as_ref().or_else(|| pin_default().get(&pointer)).and_then(Value::as_str).unwrap_or("ignore").to_string();
        if strictness(&held) < strictness(want) {
            p.replace(&pointer, Value::from(want.as_str()))?;
            writes.push(Write { key: pointer, old: have, new: Some(Value::from(want.as_str())) });
        }
    }
    let text = if writes.is_empty() { text.to_string() } else { p.text() };
    Ok((text, writes, ns))
}

/// The value written, as a fact shows it.
fn shown_write(v: &Option<Value>) -> String {
    shown(v.as_ref())
}

/// `arbiter.setting_differs`, one per write compile would make into the project's namespace (§34.5), with both
/// values; `arbiter.exclusion`, one per DRC or ERC exclusion the project writes.
pub fn drift(project: &Project, text: &str, design: &Design, n: &Numbers, file: &str) -> Vec<Fact> {
    let mut out = Vec::new();
    if let Ok((_, writes, _)) = namespace(text, design, n) {
        for w in writes {
            out.push(
                Fact::warning(
                    "arbiter.setting_differs",
                    format!(
                        "{file} {} is {}, and pcbc compiles {} (the arbiter's copy writes it; compile --write-rules writes it into the project)",
                        w.key,
                        shown_write(&w.old),
                        shown_write(&w.new)
                    ),
                )
                .items([w.key.clone()]),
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

    /// The pin's own `Default` class is the first of its default project's classes, and pcbc's run copy starts from it.
    #[test]
    fn the_default_class_is_kicads() {
        assert_eq!(kicad_default_class()["name"], "Default");
        assert_eq!(kicad_default_class()["priority"], 2147483647);
    }

    /// The owner's classes as KiCad holds nets to them: pcbc's own left out; a priority written is his, one not written
    /// the schema migration's (`Default` the greatest, every other its place among the others); a pair gap only where it
    /// is under the clearance. Known answers by hand.
    #[test]
    fn the_owners_classes_are_read_as_kicad_holds_them() {
        let text = r#"{ "net_settings": { "classes": [
            { "name": "Default", "clearance": 0.2, "diff_pair_gap": 0.25 },
            { "name": "Power", "clearance": 0.3 },
            { "name": "pcbc:SW", "priority": -1, "track_width": 1.0 },
            { "name": "USB", "clearance": 0.155, "diff_pair_gap": 0.127 }
        ] } }"#;
        let c = owner_classes(text);
        assert_eq!(
            c.iter().map(|c| (c.name.as_str(), c.clearance_mm, c.pair_gap_mm, c.priority)).collect::<Vec<_>>(),
            [("Default", 0.2, None, i64::from(i32::MAX)), ("Power", 0.3, None, 0), ("USB", 0.155, Some(0.127), 1)]
        );
        let written = owner_classes(r#"{ "net_settings": { "classes": [ { "name": "USB", "priority": 7, "clearance": 0.155 } ] } }"#);
        assert_eq!((written[0].priority, written[1].name.as_str()), (7, "Default"), "the pin's Default when the project states none");
    }

    #[test]
    fn lengths_are_written_as_exact_decimals() {
        assert_eq!(mm(0.127).to_string(), "0.127");
        assert_eq!(mm(0.1 + 0.2).to_string(), "0.3");
        assert_eq!(mm(2.0).to_string(), "2");
        assert!(same(&serde_json::from_str("0.10").unwrap(), &mm(0.1)));
    }
}

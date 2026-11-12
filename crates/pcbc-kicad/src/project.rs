//! The project file (`.kicad_pro`, JSON): read for the settings verify reports drift on, and rewritten with whole keys
//! replaced for the arbiter's run copy (§25.9.3). KiCad writes it with sorted keys and two-space indentation, which is
//! how `text` writes it back; a key nobody replaces keeps its value.
//!
//! A length in it is a JSON number of millimetres. A number with at most six decimals is held exactly as nanometres:
//! its f64 is within half an ulp of the decimal, far below half a nanometre, and its shortest decimal form is the text
//! it was read from. A number finer than that is refused, never rounded.

use crate::dec::{Dec, DecError};
use pcbc_model::layout::Nm;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    json: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectError {
    Json(String),
    NotAnObject,
    /// A key that holds the wrong kind of value, by its JSON pointer.
    Field(String, String),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProjectError::Json(e) => write!(f, "not JSON: {e}"),
            ProjectError::NotAnObject => f.write_str("the project file is not a JSON object"),
            ProjectError::Field(at, why) => write!(f, "{at}: {why}"),
        }
    }
}

impl std::error::Error for ProjectError {}

/// One net class, as the project defines it. Lengths are `None` where the class leaves them to `Default`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetClass {
    pub name: String,
    pub priority: Option<i64>,
    pub clearance: Option<Nm>,
    pub track_width: Option<Nm>,
    pub via_diameter: Option<Nm>,
    pub via_drill: Option<Nm>,
    pub microvia_diameter: Option<Nm>,
    pub microvia_drill: Option<Nm>,
    pub diff_pair_width: Option<Nm>,
    pub diff_pair_gap: Option<Nm>,
    pub diff_pair_via_gap: Option<Nm>,
}

/// A pattern that puts the nets whose names match it in a class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetClassPattern {
    pub netclass: String,
    pub pattern: String,
}

/// A JSON number of millimetres as exact nanometres.
pub fn json_nm(v: &Value) -> Result<Nm, DecError> {
    match v {
        Value::Number(n) => Dec::parse(&n.to_string())
            .or_else(|_| match n.as_f64() {
                Some(f) => Dec::parse(&format!("{f}")),
                None => Err(DecError::NotDecimal),
            })?
            .nm(),
        _ => Err(DecError::NotDecimal),
    }
}

impl Project {
    pub fn parse(text: &str) -> Result<Project, ProjectError> {
        let json: Value = serde_json::from_str(text).map_err(|e| ProjectError::Json(e.to_string()))?;
        if !json.is_object() {
            return Err(ProjectError::NotAnObject);
        }
        Ok(Project { json })
    }

    /// The value at a JSON pointer (`/board/design_settings/rules`).
    pub fn get(&self, pointer: &str) -> Option<&Value> {
        self.json.pointer(pointer)
    }

    /// Replace the value at a JSON pointer whole, creating the objects above it; gives back the value it replaced.
    pub fn replace(&mut self, pointer: &str, value: Value) -> Result<Option<Value>, ProjectError> {
        let mut at = &mut self.json;
        let keys: Vec<&str> = pointer.split('/').skip(1).collect();
        let Some((last, above)) = keys.split_last() else {
            return Err(ProjectError::Field(pointer.into(), "the whole file is not a key".into()));
        };
        for k in above {
            let obj = at
                .as_object_mut()
                .ok_or_else(|| ProjectError::Field(pointer.into(), format!("{k}'s parent is not an object")))?;
            at = obj.entry(k.to_string()).or_insert_with(|| Value::Object(Default::default()));
        }
        let obj = at
            .as_object_mut()
            .ok_or_else(|| ProjectError::Field(pointer.into(), "the parent is not an object".into()))?;
        Ok(obj.insert(last.to_string(), value))
    }

    /// The file's text as KiCad writes it: keys sorted, two-space indentation, a final newline.
    pub fn text(&self) -> String {
        let mut out = serde_json::to_string_pretty(&self.json).expect("a JSON value always serialises");
        out.push('\n');
        out
    }

    pub fn json(&self) -> &Value {
        &self.json
    }

    /// The project file's format version (`meta.version`).
    pub fn version(&self) -> Option<i64> {
        self.get("/meta/version").and_then(Value::as_i64)
    }

    fn length(&self, c: &Value, key: &str, at: &str) -> Result<Option<Nm>, ProjectError> {
        match c.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => json_nm(v).map(Some).map_err(|e| ProjectError::Field(format!("{at}/{key}"), e.to_string())),
        }
    }

    pub fn net_classes(&self) -> Result<Vec<NetClass>, ProjectError> {
        let Some(list) = self.get("/net_settings/classes") else { return Ok(Vec::new()) };
        let list =
            list.as_array().ok_or_else(|| ProjectError::Field("/net_settings/classes".into(), "not a list".into()))?;
        list.iter()
            .enumerate()
            .map(|(i, c)| {
                let at = format!("/net_settings/classes/{i}");
                Ok(NetClass {
                    name: c.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    priority: c.get("priority").and_then(Value::as_i64),
                    clearance: self.length(c, "clearance", &at)?,
                    track_width: self.length(c, "track_width", &at)?,
                    via_diameter: self.length(c, "via_diameter", &at)?,
                    via_drill: self.length(c, "via_drill", &at)?,
                    microvia_diameter: self.length(c, "microvia_diameter", &at)?,
                    microvia_drill: self.length(c, "microvia_drill", &at)?,
                    diff_pair_width: self.length(c, "diff_pair_width", &at)?,
                    diff_pair_gap: self.length(c, "diff_pair_gap", &at)?,
                    diff_pair_via_gap: self.length(c, "diff_pair_via_gap", &at)?,
                })
            })
            .collect()
    }

    pub fn netclass_patterns(&self) -> Vec<NetClassPattern> {
        self.get("/net_settings/netclass_patterns")
            .and_then(Value::as_array)
            .map(|ps| {
                ps.iter()
                    .filter_map(|p| {
                        Some(NetClassPattern {
                            netclass: p.get("netclass")?.as_str()?.to_string(),
                            pattern: p.get("pattern")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Nets assigned to classes by name: KiCad 8 and later write a list of classes per net, earlier versions one.
    pub fn netclass_assignments(&self) -> BTreeMap<String, Vec<String>> {
        let Some(map) = self.get("/net_settings/netclass_assignments").and_then(Value::as_object) else {
            return BTreeMap::new();
        };
        map.iter()
            .map(|(net, v)| {
                let classes = match v {
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                    _ => Vec::new(),
                };
                (net.clone(), classes)
            })
            .collect()
    }

    /// `board.design_settings.rules`: the project's board-wide minimums, by key.
    pub fn rules(&self) -> BTreeMap<String, Value> {
        self.object("/board/design_settings/rules")
    }

    /// DRC severities by check key.
    pub fn rule_severities(&self) -> BTreeMap<String, String> {
        strings(self.object("/board/design_settings/rule_severities"))
    }

    pub fn drc_exclusions(&self) -> Vec<Value> {
        self.list("/board/design_settings/drc_exclusions")
    }

    /// ERC severities by check key.
    pub fn erc_rule_severities(&self) -> BTreeMap<String, String> {
        strings(self.object("/erc/rule_severities"))
    }

    pub fn erc_exclusions(&self) -> Vec<Value> {
        self.list("/erc/erc_exclusions")
    }

    fn object(&self, pointer: &str) -> BTreeMap<String, Value> {
        self.get(pointer)
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    fn list(&self, pointer: &str) -> Vec<Value> {
        self.get(pointer).and_then(Value::as_array).cloned().unwrap_or_default()
    }
}

fn strings(m: BTreeMap<String, Value>) -> BTreeMap<String, String> {
    m.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_string()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn corpus(rel: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11").join(rel);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn json_lengths_are_exact_nanometres() {
        assert_eq!(json_nm(&json!(0.127)), Ok(127_000));
        assert_eq!(json_nm(&json!(1.0)), Ok(1_000_000));
        assert_eq!(json_nm(&json!(3)), Ok(3_000_000));
        assert_eq!(json_nm(&json!(0.1 + 0.2)), Err(DecError::FinerThanNm));
        assert_eq!(json_nm(&json!("0.1")), Err(DecError::NotDecimal));
    }

    /// A KiCad-saved project (buck kicad-r1) and a model-written one (c3_usb pcbc-r1), read for the keys verify reports.
    #[test]
    fn a_project_reads_its_classes_rules_and_severities() {
        let p = Project::parse(&corpus("buck/kicad-r1/buck.kicad_pro")).unwrap();
        let classes = p.net_classes().unwrap();
        assert_eq!(
            classes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["Default", "Analog", "Power", "Switch"]
        );
        assert_eq!(classes[0].clearance, Some(150_000));
        assert_eq!(classes[2].track_width, Some(1_000_000));
        assert_eq!(classes[0].priority, Some(2_147_483_647));
        assert_eq!(p.rules().get("min_clearance"), Some(&json!(0.127)));
        assert_eq!(p.rules().get("max_error"), Some(&json!(0.005)));
        assert_eq!(p.rule_severities().len(), 62);
        assert!(p.drc_exclusions().is_empty());
        let q = Project::parse(&corpus("c3_usb/pcbc-r1/c3_usb.kicad_pro")).unwrap();
        assert_eq!(q.net_classes().unwrap()[0].clearance, Some(160_000));
        assert_eq!(q.rule_severities().get("hole_to_hole").map(String::as_str), Some("error"));
        assert_eq!(q.version(), Some(1));
    }

    #[test]
    fn a_replaced_key_changes_nothing_else() {
        let text = corpus("buck/kicad-r1/buck.kicad_pro");
        let mut p = Project::parse(&text).unwrap();
        // KiCad's own file reads back to its own bytes.
        assert_eq!(p.text(), text);
        let old = p.replace("/board/design_settings/drc_exclusions", json!(["x"])).unwrap();
        assert_eq!(old, Some(json!([])));
        p.replace("/net_settings/netclass_assignments", Value::Null).unwrap();
        p.replace("/board/new/key", json!(1)).unwrap();
        let mut before = Project::parse(&text).unwrap().json;
        let after = p.json().clone();
        for ptr in ["/board/design_settings/drc_exclusions", "/net_settings/netclass_assignments"] {
            *before.pointer_mut(ptr).unwrap() = after.pointer(ptr).unwrap().clone();
        }
        before.pointer_mut("/board").unwrap().as_object_mut().unwrap().insert("new".into(), json!({"key": 1}));
        assert_eq!(before, after);
        assert!(Project::parse("[1]").is_err());
        assert!(p.replace("", json!(1)).is_err());
    }
}

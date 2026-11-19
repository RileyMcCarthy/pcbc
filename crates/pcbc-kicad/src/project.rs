//! The project file (`.kicad_pro`, JSON): read for the settings verify reports drift on, and rewritten with whole keys
//! replaced for the arbiter's run copy (§25.9.3). KiCad saves it with sorted keys, two-space indentation and a final
//! newline, which is how `text` writes it back: a project KiCad saved reads back to its own bytes, and one another
//! hand wrote (unsorted keys, no final newline) is rewritten in KiCad's form with every value unchanged. A key nobody
//! replaces keeps its value.
//!
//! A length in it is a JSON number of millimetres, read from its written text (serde_json's `arbitrary_precision`
//! keeps it) as an exact decimal: held as nanometres when it has at most six places, refused when it is finer, never
//! rounded. A view of the file (classes, patterns, assignments, severities) refuses an entry of the wrong shape rather
//! than leave it out.

use crate::dec::{Dec, DecError};
use pcbc_model::layout::Nm;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// The project file format KiCad 10.0.6 saves (`meta.version`; every KiCad-saved project of the h2h corpus holds it).
/// pcbc writes its project files in it.
pub const PROJECT_VERSION: i64 = 3;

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

/// A JSON number of millimetres as exact nanometres, read from the text it was written as (a number made in code, from
/// its shortest round-trip text).
pub fn json_nm(v: &Value) -> Result<Nm, DecError> {
    match v {
        Value::Number(n) => Dec::parse(&n.to_string())?.nm(),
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

    /// Remove the key at a JSON pointer, so KiCad reads its own default for it; gives back the value it held.
    pub fn remove(&mut self, pointer: &str) -> Option<Value> {
        let (above, last) = pointer.rsplit_once('/')?;
        let parent = if above.is_empty() { Some(&mut self.json) } else { self.json.pointer_mut(above) }?;
        parent.as_object_mut()?.remove(last)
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
                let priority =
                    match c.get("priority") {
                        None | Some(Value::Null) => None,
                        Some(v) => Some(v.as_i64().ok_or_else(|| {
                            ProjectError::Field(format!("{at}/priority"), "not a whole number".into())
                        })?),
                    };
                Ok(NetClass {
                    name: string(c, "name", &at)?,
                    priority,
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

    pub fn netclass_patterns(&self) -> Result<Vec<NetClassPattern>, ProjectError> {
        let at = "/net_settings/netclass_patterns";
        self.list(at)?
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let at = format!("{at}/{i}");
                Ok(NetClassPattern { netclass: string(p, "netclass", &at)?, pattern: string(p, "pattern", &at)? })
            })
            .collect()
    }

    /// Nets assigned to classes by name: KiCad 8 and later write a list of classes per net, earlier versions one.
    pub fn netclass_assignments(&self) -> Result<BTreeMap<String, Vec<String>>, ProjectError> {
        let at = "/net_settings/netclass_assignments";
        self.object(at)?
            .into_iter()
            .map(|(net, v)| {
                let wrong = || ProjectError::Field(format!("{at}/{net}"), "not a class name or a list of them".into());
                let classes = match &v {
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => {
                        a.iter().map(|c| c.as_str().map(str::to_string).ok_or_else(wrong)).collect::<Result<_, _>>()?
                    }
                    _ => return Err(wrong()),
                };
                Ok((net, classes))
            })
            .collect()
    }

    /// `board.design_settings.rules`: the project's board-wide minimums, by key.
    pub fn rules(&self) -> Result<BTreeMap<String, Value>, ProjectError> {
        self.object("/board/design_settings/rules")
    }

    /// DRC severities by check key.
    pub fn rule_severities(&self) -> Result<BTreeMap<String, String>, ProjectError> {
        self.strings("/board/design_settings/rule_severities")
    }

    pub fn drc_exclusions(&self) -> Result<Vec<Value>, ProjectError> {
        self.list("/board/design_settings/drc_exclusions")
    }

    /// ERC severities by check key.
    pub fn erc_rule_severities(&self) -> Result<BTreeMap<String, String>, ProjectError> {
        self.strings("/erc/rule_severities")
    }

    pub fn erc_exclusions(&self) -> Result<Vec<Value>, ProjectError> {
        self.list("/erc/erc_exclusions")
    }

    /// The object at a pointer, empty when the key is absent; refused when it is something else.
    fn object(&self, pointer: &str) -> Result<BTreeMap<String, Value>, ProjectError> {
        match self.get(pointer) {
            None => Ok(BTreeMap::new()),
            Some(Value::Object(o)) => Ok(o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
            Some(_) => Err(ProjectError::Field(pointer.into(), "not an object".into())),
        }
    }

    /// The list at a pointer, empty when the key is absent; refused when it is something else.
    fn list(&self, pointer: &str) -> Result<Vec<Value>, ProjectError> {
        match self.get(pointer) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => Ok(a.clone()),
            Some(_) => Err(ProjectError::Field(pointer.into(), "not a list".into())),
        }
    }

    /// An object of strings at a pointer: each value refused unless it is one.
    fn strings(&self, pointer: &str) -> Result<BTreeMap<String, String>, ProjectError> {
        self.object(pointer)?
            .into_iter()
            .map(|(k, v)| match v {
                Value::String(s) => Ok((k, s)),
                _ => Err(ProjectError::Field(format!("{pointer}/{k}"), "not a string".into())),
            })
            .collect()
    }
}

/// A string field of an entry, refused when it is absent or not a string.
fn string(v: &Value, key: &str, at: &str) -> Result<String, ProjectError> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ProjectError::Field(format!("{at}/{key}"), "absent or not a string".into()))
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
        assert_eq!(json_nm(&json!(1e-7)), Err(DecError::FinerThanNm));
        assert_eq!(json_nm(&json!(2e3)), Ok(2_000_000_000));
        assert_eq!(json_nm(&json!("0.1")), Err(DecError::NotDecimal));
        // A number is the decimal written, not the f64 nearest it: 0.12700000000000001 has the f64 of 0.127, and is
        // finer than a nanometre.
        let v: Value = serde_json::from_str("0.12700000000000001").unwrap();
        assert_eq!(json_nm(&v), Err(DecError::FinerThanNm));
        let v: Value = serde_json::from_str("0.127000").unwrap();
        assert_eq!(json_nm(&v), Ok(127_000));
        let v: Value = serde_json::from_str("0.1234567").unwrap();
        assert_eq!(json_nm(&v), Err(DecError::FinerThanNm));
    }

    /// A view refuses an entry of the wrong shape, naming it by its JSON pointer.
    #[test]
    fn a_malformed_entry_is_refused() {
        let p = |t: &str| Project::parse(t).unwrap();
        let field = |e: ProjectError| match e {
            ProjectError::Field(at, _) => at,
            other => panic!("{other}"),
        };
        let q = p(r#"{"net_settings": {"classes": [{"clearance": 0.2}]}}"#);
        assert_eq!(field(q.net_classes().unwrap_err()), "/net_settings/classes/0/name");
        let q = p(r#"{"net_settings": {"classes": [{"name": "A", "priority": "high"}]}}"#);
        assert_eq!(field(q.net_classes().unwrap_err()), "/net_settings/classes/0/priority");
        let q = p(r#"{"net_settings": {"netclass_patterns": [{"netclass": "A"}]}}"#);
        assert_eq!(field(q.netclass_patterns().unwrap_err()), "/net_settings/netclass_patterns/0/pattern");
        let q = p(r#"{"net_settings": {"netclass_assignments": {"GND": ["Power", 3]}}}"#);
        assert_eq!(field(q.netclass_assignments().unwrap_err()), "/net_settings/netclass_assignments/GND");
        let q = p(r#"{"net_settings": {"netclass_assignments": {"GND": "Power", "VIN": ["Power", "Hot"]}}}"#);
        assert_eq!(q.netclass_assignments().unwrap()["VIN"], ["Power", "Hot"]);
        let q = p(r#"{"board": {"design_settings": {"rule_severities": {"clearance": 2}}}}"#);
        assert_eq!(field(q.rule_severities().unwrap_err()), "/board/design_settings/rule_severities/clearance");
        let q = p(r#"{"erc": {"erc_exclusions": {}}}"#);
        assert_eq!(field(q.erc_exclusions().unwrap_err()), "/erc/erc_exclusions");
        assert_eq!(p("{}").drc_exclusions().unwrap(), Vec::<Value>::new());
    }

    /// The two corpus projects KiCad saved (sorted keys, a final newline: buck kicad-r1 and limits-r2) read back to
    /// their own bytes; the other ten, written by other hands, are rewritten in KiCad's form with every value the same.
    #[test]
    fn a_kicad_saved_project_reads_back_to_its_bytes() {
        let mut same = Vec::new();
        for board in ["buck", "c3_usb"] {
            for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
                let text = corpus(&format!("{board}/{arm}/{board}.kicad_pro"));
                let p = Project::parse(&text).unwrap();
                assert_eq!(Project::parse(&p.text()).unwrap(), p, "{board}/{arm}");
                if p.text() == text {
                    same.push(format!("{board}/{arm}"));
                }
            }
        }
        assert_eq!(same, ["buck/kicad-r1", "buck/limits-r2"]);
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
        assert_eq!(p.rules().unwrap().get("min_clearance"), Some(&json!(0.127)));
        assert_eq!(p.rules().unwrap().get("max_error"), Some(&json!(0.005)));
        assert_eq!(p.rule_severities().unwrap().len(), 62);
        assert!(p.drc_exclusions().unwrap().is_empty());
        let q = Project::parse(&corpus("c3_usb/pcbc-r1/c3_usb.kicad_pro")).unwrap();
        assert_eq!(q.net_classes().unwrap()[0].clearance, Some(160_000));
        assert_eq!(q.rule_severities().unwrap().get("hole_to_hole").map(String::as_str), Some("error"));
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

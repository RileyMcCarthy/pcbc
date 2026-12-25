//! Facts (direction §7b): what failed and why, with the file:line, the subject and the numbers. A fact never proposes
//! an edit; there is no field that could carry one.

use crate::num::Quantity;
use crate::spec::Subject;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Stops the build.
    Error,
    /// The build continues; a requirement will be reported `not_checked` because an input is absent.
    Warning,
    /// Recorded for the reader; changes nothing.
    Note,
}

/// Where on a KiCad file a fact stands (docs/rust-architecture.md §25.11): the file, the item as a person names it
/// (`Footprint L1 pad 1`, `Segment 7a562b63`), its uuid, its copper layer, its position on the board in mm and the
/// line it is written on. A spec fact has none: its `at` is the requirement's line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub file: String,
    pub item: String,
    pub uuid: Option<String>,
    pub layer: Option<String>,
    pub at_mm: Option<(f64, f64)>,
    pub line: Option<usize>,
}

/// One fact. Every key is always present in the JSON (an empty list or null when it has nothing), so a reader sees
/// one shape for every fact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    /// Stable dotted identifier (`path.no_temp_rise`); `pcbc explain <code>` says what it means. Every code a stage
    /// emits is in `pcbc_model::CODES` (a test holds it).
    pub code: String,
    pub severity: Severity,
    pub subject: Option<Subject>,
    /// The requirement it is about (`Requirement::id`), when it is about one: how a verdict finds its blockers.
    pub req: Option<String>,
    pub at: Option<Span>,
    /// The call chain above `at` when the statement ran inside a `load()`ed helper, innermost last.
    pub trace: Vec<Span>,
    pub message: String,
    /// The measured / required numbers, machine-readable.
    pub numbers: BTreeMap<String, Quantity>,
    /// The names the message lists (pins, nets, parts, keywords), machine-readable.
    pub items: Vec<String>,
    /// Other lines that bear on it (the conflicting declaration, the net's NetReq).
    pub related: Vec<Span>,
    /// Where on the KiCad project it stands; empty for a fact about the spec alone.
    pub places: Vec<Place>,
    /// The source of its `required` number where the stage that held it to that number set one: the fab profile's
    /// cite, an owner's decision, the standard a derived number comes from. A requirement's citation and a part's
    /// rating source are found through `req` and the subject (the verify record's `numbers.limit.source`).
    #[serde(default)]
    pub limit_source: Option<String>,
}

impl Fact {
    pub fn new(code: &str, severity: Severity, message: impl Into<String>) -> Self {
        Fact {
            code: code.to_string(),
            severity,
            subject: None,
            req: None,
            at: None,
            trace: Vec::new(),
            message: message.into(),
            numbers: BTreeMap::new(),
            items: Vec::new(),
            related: Vec::new(),
            places: Vec::new(),
            limit_source: None,
        }
    }

    pub fn error(code: &str, message: impl Into<String>) -> Self {
        Fact::new(code, Severity::Error, message)
    }

    pub fn warning(code: &str, message: impl Into<String>) -> Self {
        Fact::new(code, Severity::Warning, message)
    }

    pub fn note(code: &str, message: impl Into<String>) -> Self {
        Fact::new(code, Severity::Note, message)
    }

    pub fn at(mut self, span: Option<Span>) -> Self {
        self.at = span;
        self
    }

    pub fn subject(mut self, subject: Subject) -> Self {
        self.subject = Some(subject);
        self
    }

    pub fn number(mut self, name: &str, q: Quantity) -> Self {
        self.numbers.insert(name.to_string(), q);
        self
    }

    /// Its `required` number's source.
    pub fn limit_source(mut self, source: impl Into<String>) -> Self {
        self.limit_source = Some(source.into());
        self
    }

    pub fn req(mut self, id: &str) -> Self {
        self.req = Some(id.to_string());
        self
    }

    pub fn items<I: IntoIterator<Item = S>, S: Into<String>>(mut self, items: I) -> Self {
        self.items = items.into_iter().map(Into::into).collect();
        self
    }

    pub fn related(mut self, span: Span) -> Self {
        self.related.push(span);
        self
    }

    pub fn place(mut self, place: Place) -> Self {
        self.places.push(place);
        self
    }

    pub fn trace(mut self, trace: Vec<Span>) -> Self {
        self.trace = trace;
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl fmt::Display for Fact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        };
        match &self.at {
            Some(at) => write!(f, "{at}: {sev}[{}]: {}", self.code, self.message),
            None => write!(f, "{sev}[{}]: {}", self.code, self.message),
        }
    }
}

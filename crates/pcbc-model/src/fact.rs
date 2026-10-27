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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    /// Stable dotted identifier (`path.amps.no_temp_rise`); `pcbc explain <code>` says what it means.
    pub code: String,
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Span>,
    /// The call chain above `at` when the statement ran inside a `load()`ed helper, innermost last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<Span>,
    pub message: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub numbers: BTreeMap<String, Quantity>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<Span>,
}

impl Fact {
    pub fn new(code: &str, severity: Severity, message: impl Into<String>) -> Self {
        Fact {
            code: code.to_string(),
            severity,
            subject: None,
            at: None,
            trace: Vec::new(),
            message: message.into(),
            numbers: BTreeMap::new(),
            related: Vec::new(),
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

    pub fn related(mut self, span: Span) -> Self {
        self.related.push(span);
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

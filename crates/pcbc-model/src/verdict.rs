//! Verdicts: every requirement property ends pass, fail or not_checked, with its evidence and the lines that affect
//! it (direction §0.1 layer 6).

use crate::num::Quantity;
use crate::Span;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    NotChecked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub name: String,
    pub measured: Option<Quantity>,
    pub limit: Option<Quantity>,
    pub at: Option<Span>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// `Requirement::id`.
    pub req: String,
    /// The property judged (`amps`, `z_diff_ohm`, `skew`, `topology`).
    pub property: String,
    pub status: Status,
    /// The pipeline stage that judges it.
    pub stage: String,
    /// The tool and version that judged it, once one has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checker: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Measure>,
    pub affects: Vec<Span>,
    pub reason: String,
}

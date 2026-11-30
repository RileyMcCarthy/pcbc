//! The physics file, `<stem>.physics.star` (docs/rust-architecture.md §32.2): the requirements a KiCad project must
//! meet, the fab profile and environment, the statement of each net the sheet names, and the netlist record. The
//! circuit is the sheet's; `pcbc_check::assemble` resolves this file against it.

use crate::copper::Angles;
use crate::design::{Board, Bridge, NetKind, Plane};
use crate::fact::Fact;
use crate::spec::{Requirement, Subject};
use crate::stamp::ReadLog;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One net as a `Ground`, `Rail` or `Net` statement states it: each net the sheet names is stated exactly once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatedNet {
    /// Its name exactly as KiCad names it (`SW`, `/SW`, `/power/VOUT`).
    pub net: String,
    /// `Ground`, `Rail` or `Net`.
    pub statement: String,
    /// `Ground`, `Power` (a Rail), the Net's kind, or `Owed` for `kind = GAP`.
    pub kind: NetKind,
    pub at: Span,
    pub trace: Vec<Span>,
}

/// One statement call of a physics file as evaluated (a net, requirement or board statement, bound or not): where it
/// stands, the named fields it wrote, and its evaluated `source=`. `pcbc spec show` lists the file by these, each matched
/// to what it states by its place (docs/rust-architecture.md §34.3.3).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Statement {
    /// `Rail`, `Path`, `Board` …
    pub statement: String,
    /// The call itself.
    pub at: Span,
    /// The calls that made it, innermost first: empty for a call standing at the top level of its file.
    pub trace: Vec<Span>,
    /// The named fields it wrote, `source` aside, in the order written.
    pub written: Vec<String>,
    /// Its `source=`, evaluated; None when it writes none.
    pub source: Option<String>,
}

/// A required field written `GAP`: owed, not yet decided. Each is one `spec.gap` per subject it leaves open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    pub statement: String,
    pub field: String,
    pub subject: Subject,
    pub at: Span,
}

/// The words of `Netlist(flags=)`: what takes a part out of the fitted circuit or the BOM.
pub const FLAGS: &[&str] = &["dnp", "not_in_bom"];

/// One part as the record holds it: its Value, MPN and footprint name (after the library nickname).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RecordedPart {
    pub value: String,
    pub mpn: String,
    pub footprint: String,
}

/// The netlist record, `Netlist(nets=, parts=, flags=)` (§32.5): the circuit the physics file was last accepted
/// against. `spec record` writes it; `pcbc_check::record::compare` holds the sheet to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Every net but KiCad's single-pin `unconnected-(…)` nets, by its exact name: its pins as `REF.NUMBER`.
    pub nets: BTreeMap<String, Vec<String>>,
    /// Every part, wired or not, by reference.
    pub parts: BTreeMap<String, RecordedPart>,
    /// Each part whose flags take it out of the fitted circuit or the BOM: words of `FLAGS`.
    pub flags: BTreeMap<String, Vec<String>>,
    /// The `Netlist()` statement, when the record was read from a physics file.
    pub at: Option<Span>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Physics {
    /// The top physics file, as named.
    pub file: String,
    pub nets: Vec<StatedNet>,
    /// `Board(fab=)`; None when it is absent, refused, or its fab is GAP.
    pub board: Option<Board>,
    pub planes: Vec<Plane>,
    pub bridges: Vec<Bridge>,
    /// Every requirement statement, `Rail(X)` and a `Net(X)` that writes a number among them.
    pub spec: Vec<Requirement>,
    pub angles: Option<Angles>,
    pub record: Option<Record>,
    pub gaps: Vec<Gap>,
    /// Every net, requirement and board statement called, in evaluation order.
    pub statements: Vec<Statement>,
    /// What loading found: `load.*`, `lang.*`, `spec.gap`, `net.duplicate`.
    pub facts: Vec<Fact>,
    pub reads: ReadLog,
    /// Evaluation stopped before the end of the file: what it holds is a prefix of the file.
    pub stopped: bool,
}

impl Physics {
    pub fn stated(&self, net: &str) -> Option<&StatedNet> {
        self.nets.iter().find(|n| n.net == net)
    }
}

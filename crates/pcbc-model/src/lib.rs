//! The pcbc design model: types only, no I/O (docs/rust-architecture.md §3).
//!
//! Everything a stage reads or writes is one of these values. Facts (§4) and verdicts (§5) are here too, so every
//! crate speaks the same error and result language.

pub mod cite;
pub mod codes;
pub mod compiled;
pub mod copper;
pub mod design;
pub mod fab;
pub mod fact;
pub mod geom;
pub mod layout;
pub mod library;
pub mod num;
pub mod orient;
pub mod pairs;
pub mod physics;
pub mod placed;
pub mod part;
pub mod prim;
pub mod sch;
pub mod spec;
pub mod stamp;
pub mod symbol;
pub mod verdict;

pub use codes::{explain, CODES};
pub use design::{Board, Bridge, BridgeKind, Design, Environment, Instance, Net, NetKind, Plane};
pub use fab::{Assembly, FabLimits, FiducialRule, FabProfile, ImpedanceRow, StackItem, Structure, Via, ViaFill, WidthStandard};
pub use fact::{Fact, Place, Severity};
pub use library::Library;
pub use physics::{Gap, Physics, Record, RecordedPart, StatedNet, Statement};
pub use num::{Num, Source, Unit};
pub use part::{
    Device, Drill, FootprintGeom, JlcLand, Model3d, Pad, PartDef, PartKind, Pin, PinRole, Ratings, Registration, RegistrationStatus,
};
pub use spec::{merged, PadRef, ReqBody, Requirement, Subject};
pub use stamp::{sha256, uid, ReadLog, Stamp};
pub use symbol::{Bounds, PinAlternate, PowerScope, SymbolDef, SymbolField, SymbolPin, SymbolUnit};
pub use verdict::{By, Keep, Measure, Property, Stage, Status, Verdict};

use serde::{Deserialize, Serialize};
use std::fmt;

/// Where a statement was written: a file (relative to the board's directory, or `@pcbc//…` for the standard
/// library) and a 1-based line and column.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Span {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

impl Span {
    pub fn new(file: impl Into<String>, line: u32, col: u32) -> Self {
        Span { file: file.into(), line, col }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

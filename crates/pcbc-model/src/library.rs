//! The part library beside a physics file: every `components/**/part.star` loaded and proven at load
//! (docs/rust-architecture.md §32.3.2). An entry is found by its key, (MPN, footprint name), never by its directory.

use crate::fact::Fact;
use crate::part::PartDef;
use crate::stamp::ReadLog;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    /// In path order.
    pub parts: Vec<PartDef>,
    /// What loading and proving the entries found (`part.*`, `load.*`, `lang.*`).
    pub facts: Vec<Fact>,
    /// Every file loading read, by content.
    pub reads: ReadLog,
}

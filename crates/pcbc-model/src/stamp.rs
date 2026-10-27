//! Stamps: what a stage read, by content (direction §2: every output a stage reads is stamped).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Path (relative to the board's directory, or `@pcbc//…`) → sha-256 of the bytes read.
pub type ReadLog = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub stage: String,
    pub pcbc_version: String,
    pub reads: ReadLog,
    /// sha-256 over the stage name, the version and every read, in path order.
    pub sha: String,
}

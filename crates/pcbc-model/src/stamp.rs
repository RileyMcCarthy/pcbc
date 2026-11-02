//! Stamps: what a stage read, by content (direction §2: every output a stage reads is stamped). Pure: the reads are
//! recorded by the loader, and the build identity is handed in by the binary.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Path (relative to the board's directory, or `@pcbc//…`) → sha-256 of the bytes read. A directory listing that
/// chose a file is recorded too, as `<dir>/*<ext>` → sha-256 of the sorted names it found.
pub type ReadLog = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub stage: String,
    pub pcbc_version: String,
    /// The build of the rules that ran: a hash over pcbc's own sources and standard library, so a change to a check
    /// changes every stamp it made even when the version number does not move.
    pub build: String,
    pub reads: ReadLog,
    /// The stamps of the stages this one read, by stage name.
    pub inputs: BTreeMap<String, String>,
    pub options: BTreeMap<String, String>,
    /// The external tools the stage ran, by name, with the version each reported.
    #[serde(default)]
    pub tools: BTreeMap<String, String>,
    /// sha-256 over everything above, in a fixed order.
    pub sha: String,
}

/// A uuid named by what it names (the board's title and a key), so one board gives one file byte for byte, and two
/// stages that name one object (the sheet's symbol, the board's footprint path) give it one uuid.
pub fn uid(title: &str, key: &str) -> String {
    let h = Sha256::digest(format!("{title}\0{key}").as_bytes());
    let x: String = h.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-4{}-8{}-{}", &x[0..8], &x[8..12], &x[13..16], &x[17..20], &x[20..32])
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

impl Stamp {
    pub fn new(
        stage: &str,
        pcbc_version: &str,
        build: &str,
        reads: &ReadLog,
        inputs: BTreeMap<String, String>,
        options: BTreeMap<String, String>,
    ) -> Stamp {
        let mut text = format!("stage {stage}\nversion {pcbc_version}\nbuild {build}\n");
        for (path, sha) in reads {
            text.push_str(&format!("read {path} {sha}\n"));
        }
        for (stage, sha) in &inputs {
            text.push_str(&format!("input {stage} {sha}\n"));
        }
        for (k, v) in &options {
            text.push_str(&format!("option {k} {v}\n"));
        }
        Stamp {
            stage: stage.into(),
            pcbc_version: pcbc_version.into(),
            build: build.into(),
            reads: reads.clone(),
            inputs,
            options,
            tools: BTreeMap::new(),
            sha: sha256(text.as_bytes()),
        }
    }

    /// The stamp with the tools the stage ran: each tool's version enters the hash.
    pub fn with_tools(mut self, tools: BTreeMap<String, String>) -> Stamp {
        let mut text = format!("{}\n", self.sha);
        for (k, v) in &tools {
            text.push_str(&format!("tool {k} {v}\n"));
        }
        if !tools.is_empty() {
            self.sha = sha256(text.as_bytes());
        }
        self.tools = tools;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_changes_with_every_input_and_with_nothing_else() {
        let reads = ReadLog::from([("board.star".to_string(), "aa".to_string())]);
        let none = BTreeMap::new;
        let base = Stamp::new("check", "0.1.0", "b1", &reads, none(), none());
        assert_eq!(base.sha, Stamp::new("check", "0.1.0", "b1", &reads, none(), none()).sha);
        let other_reads = ReadLog::from([("board.star".to_string(), "ab".to_string())]);
        for changed in [
            Stamp::new("compile", "0.1.0", "b1", &reads, none(), none()),
            Stamp::new("check", "0.1.1", "b1", &reads, none(), none()),
            Stamp::new("check", "0.1.0", "b2", &reads, none(), none()),
            Stamp::new("check", "0.1.0", "b1", &other_reads, none(), none()),
            Stamp::new("check", "0.1.0", "b1", &reads, BTreeMap::from([("load".into(), "x".into())]), none()),
            Stamp::new("check", "0.1.0", "b1", &reads, none(), BTreeMap::from([("fast".into(), "1".into())])),
            Stamp::new("check", "0.1.0", "b1", &reads, none(), none())
                .with_tools(BTreeMap::from([("kicad-cli".into(), "10.0.6".into())])),
        ] {
            assert_ne!(changed.sha, base.sha, "{changed:?}");
        }
    }
}

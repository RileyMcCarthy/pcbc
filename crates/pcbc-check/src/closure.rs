//! The physics closure (§34.3.3): one sha-256 over every file the physics file's load read (the top file, each file
//! it loads, pcbc's standard library files) and every file the part library beside it read (each `part.star` and the
//! symbol and land it names), with the list of those files. Every name is relative to where it was read from, so the
//! closure of a project's physics is the same wherever the project stands. The canary of KiCad's rules carries its
//! first 12 digits (§34.4.2), so a rules file written from other physics is seen to be stale.

use pcbc_model::{sha256, Library, Physics};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Closure {
    /// sha-256 over the lines `<name> <sha-256 of its bytes>`, in name order.
    pub sha: String,
    /// The files, in name order.
    pub files: Vec<String>,
}

impl Closure {
    /// The first 12 hex digits, as the canary states them.
    pub fn short(&self) -> &str {
        &self.sha[..12]
    }
}

/// The closure of a loaded physics file and its part library.
pub fn closure(physics: &Physics, library: &Library) -> Closure {
    let mut all: Vec<(&String, &String)> = physics.reads.iter().chain(library.reads.iter()).collect();
    all.sort();
    all.dedup();
    let text: String = all.iter().map(|(name, sha)| format!("{name} {sha}\n")).collect();
    Closure { sha: sha256(text.as_bytes()), files: all.into_iter().map(|(n, _)| n.clone()).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The closure is sha-256 of its lines by name (computed here by hand from the two logs), and changes with any one
    /// file's content.
    #[test]
    fn the_closure_hashes_every_file_read_by_name() {
        let mut p = Physics::default();
        p.reads.insert("top.physics.star".into(), "aa".into());
        p.reads.insert("@pcbc//fabs.star".into(), "bb".into());
        let mut l = Library::default();
        l.reads.insert("components/TI/X/part.star".into(), "cc".into());
        let c = closure(&p, &l);
        assert_eq!(c.files, ["@pcbc//fabs.star", "components/TI/X/part.star", "top.physics.star"]);
        assert_eq!(c.sha, sha256(b"@pcbc//fabs.star bb\ncomponents/TI/X/part.star cc\ntop.physics.star aa\n"));
        assert_eq!(c.short().len(), 12);
        l.reads.insert("components/TI/X/part.star".into(), "cd".into());
        assert_ne!(closure(&p, &l).sha, c.sha);
    }
}

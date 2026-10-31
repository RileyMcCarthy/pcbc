//! A stage's files replaced whole (direction §2, "replaced whole"): written first into a staging directory, then the
//! files they replace moved to `.pcbc/<stage>/prev/` and the staged ones moved into place, so a run that stops partway
//! never leaves a mix of two results. A run whose facts hold no error is also kept as `.pcbc/<stage>/ok/`, so the
//! last good result survives a failed one.

use pcbc_model::Fact;
use std::path::{Path, PathBuf};

fn io(what: &str, p: &Path, e: std::io::Error) -> Box<Fact> {
    Box::new(Fact::error("stage.write", format!("{what} {}: {e}", p.display())))
}

/// Replace `dir`'s files `files` (name, bytes) whole, for `stage`. The paths written, in the order given.
pub fn replace_whole(dir: &Path, stage: &str, files: &[(&str, &[u8])]) -> Result<Vec<PathBuf>, Box<Fact>> {
    let own = dir.join(".pcbc").join(stage);
    let staging = own.join("staging");
    let prev = own.join("prev");
    for d in [&staging, &prev] {
        if d.exists() {
            std::fs::remove_dir_all(d).map_err(|e| io("clearing", d, e))?;
        }
        std::fs::create_dir_all(d).map_err(|e| io("creating", d, e))?;
    }
    for (name, bytes) in files {
        let p = staging.join(name);
        std::fs::write(&p, bytes).map_err(|e| io("writing", &p, e))?;
    }
    for (name, _) in files {
        let live = dir.join(name);
        if live.exists() {
            let to = prev.join(name);
            std::fs::rename(&live, &to).map_err(|e| io("moving the previous result", &live, e))?;
        }
    }
    let mut out = Vec::new();
    for (name, _) in files {
        let (from, to) = (staging.join(name), dir.join(name));
        std::fs::rename(&from, &to).map_err(|e| io("moving the staged result", &to, e))?;
        out.push(to);
    }
    let _ = std::fs::remove_dir_all(&staging);
    Ok(out)
}

/// Keep a copy of `files` as the last result with no error, in `.pcbc/<stage>/ok/`.
pub fn keep_ok(dir: &Path, stage: &str, files: &[(&str, &[u8])]) -> Result<(), Box<Fact>> {
    let ok = dir.join(".pcbc").join(stage).join("ok");
    if ok.exists() {
        std::fs::remove_dir_all(&ok).map_err(|e| io("clearing", &ok, e))?;
    }
    std::fs::create_dir_all(&ok).map_err(|e| io("creating", &ok, e))?;
    for (name, bytes) in files {
        let p = ok.join(name);
        std::fs::write(&p, bytes).map_err(|e| io("writing", &p, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_replaces_the_last_whole_and_the_last_moves_to_prev() {
        let dir = std::env::temp_dir().join(format!("pcbc-stage-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        replace_whole(&dir, "sch", &[("a.txt", b"one"), ("b.txt", b"one")]).unwrap();
        replace_whole(&dir, "sch", &[("a.txt", b"two"), ("b.txt", b"two")]).unwrap();
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"two");
        assert_eq!(std::fs::read(dir.join(".pcbc/sch/prev/b.txt")).unwrap(), b"one");
        assert!(!dir.join(".pcbc/sch/staging").exists());
        keep_ok(&dir, "sch", &[("a.txt", b"two")]).unwrap();
        assert_eq!(std::fs::read(dir.join(".pcbc/sch/ok/a.txt")).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

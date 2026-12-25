//! A command's records replaced whole (direction §2, "replaced whole"; §25.9.7): written first into a staging
//! directory, then the files they replace moved to `.pcbc/<stage>/prev/` and the staged ones moved into place, so a
//! run that stops partway never leaves a mix of two results. All of it happens under an exclusive `flock` on
//! `.pcbc/<stage>/lock`, so two runs of one stage on one directory never interleave. A run whose facts hold no error
//! can also be kept as `.pcbc/<stage>/ok/`, so the last good result survives a failed one.
//!
//! `.pcbc/` hides itself from git (§34.2): whoever makes it writes `.pcbc/.gitignore` holding `*`, so pcbc's records
//! and caches never show in the owner's `git status`, with no edit to his own `.gitignore` (`own_dir`).

use pcbc_model::Fact;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

fn io(what: &str, p: &Path, e: std::io::Error) -> Box<Fact> {
    Box::new(Fact::error("stage.write", format!("{what} {}: {e}", p.display())))
}

/// An exclusive `flock` on a file, held until dropped (the kernel releases it if the process dies).
pub struct Lock {
    file: File,
}

impl Lock {
    /// Wait for, then hold, the lock on `path` (made if absent).
    pub fn take(path: &Path) -> std::io::Result<Lock> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = File::options().create(true).truncate(false).write(true).open(path)?;
        // SAFETY: flock(2) on a descriptor this struct owns for as long as the lock is held.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Lock { file })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: as in `take`; closing the descriptor would release it too.
        unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// The directory pcbc keeps in a project, `<dir>/.pcbc/`, made when absent, with `.gitignore` holding `*` so git
/// ignores everything in it, that file included.
pub fn own_dir(dir: &Path) -> std::io::Result<PathBuf> {
    let own = dir.join(".pcbc");
    std::fs::create_dir_all(&own)?;
    let ignore = own.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(&ignore, "*\n")?;
    }
    Ok(own)
}

/// What a stage keeps under `.pcbc/<stage>/` for itself: its lock, the staged run, the result it replaced and the last
/// result with no error. Each is cleared or replaced by the stage's next run, so nothing else is kept there.
pub const LOCK: &str = "lock";
pub const STAGING: &str = "staging";
pub const PREV: &str = "prev";
pub const OK: &str = "ok";
pub const WORKING: &[&str] = &[LOCK, STAGING, PREV, OK];

fn parent_of(p: &Path) -> Result<(), Box<Fact>> {
    match p.parent() {
        Some(d) => std::fs::create_dir_all(d).map_err(|e| io("creating", d, e)),
        None => Ok(()),
    }
}

/// Replace `dir`'s files `files` (name relative to `dir`, bytes) whole, for `stage`, under the stage's lock. The paths
/// written, in the order given.
pub fn replace_whole(dir: &Path, stage: &str, files: &[(&str, &[u8])]) -> Result<Vec<PathBuf>, Box<Fact>> {
    let own = own_dir(dir).map_err(|e| io("creating", &dir.join(".pcbc"), e))?.join(stage);
    let lock = own.join(LOCK);
    let _held = Lock::take(&lock).map_err(|e| io("locking", &lock, e))?;
    let staging = own.join(STAGING);
    let prev = own.join(PREV);
    for d in [&staging, &prev] {
        if d.exists() {
            std::fs::remove_dir_all(d).map_err(|e| io("clearing", d, e))?;
        }
        std::fs::create_dir_all(d).map_err(|e| io("creating", d, e))?;
    }
    for (name, bytes) in files {
        let p = staging.join(name);
        parent_of(&p)?;
        std::fs::write(&p, bytes).map_err(|e| io("writing", &p, e))?;
    }
    for (name, _) in files {
        let live = dir.join(name);
        if live.exists() {
            let to = prev.join(name);
            parent_of(&to)?;
            std::fs::rename(&live, &to).map_err(|e| io("moving the previous result", &live, e))?;
        }
    }
    let mut out = Vec::new();
    for (name, _) in files {
        let (from, to) = (staging.join(name), dir.join(name));
        parent_of(&to)?;
        std::fs::rename(&from, &to).map_err(|e| io("moving the staged result", &to, e))?;
        out.push(to);
    }
    let _ = std::fs::remove_dir_all(&staging);
    Ok(out)
}

/// Keep a copy of `files` as the last result with no error, in `.pcbc/<stage>/ok/`.
pub fn keep_ok(dir: &Path, stage: &str, files: &[(&str, &[u8])]) -> Result<(), Box<Fact>> {
    let own = own_dir(dir).map_err(|e| io("creating", &dir.join(".pcbc"), e))?.join(stage);
    let lock = own.join(LOCK);
    let _held = Lock::take(&lock).map_err(|e| io("locking", &lock, e))?;
    let ok = own.join(OK);
    if ok.exists() {
        std::fs::remove_dir_all(&ok).map_err(|e| io("clearing", &ok, e))?;
    }
    std::fs::create_dir_all(&ok).map_err(|e| io("creating", &ok, e))?;
    for (name, bytes) in files {
        let p = ok.join(name);
        parent_of(&p)?;
        std::fs::write(&p, bytes).map_err(|e| io("writing", &p, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Workspace;

    #[test]
    fn a_result_replaces_the_last_whole_and_the_last_moves_to_prev() {
        let ws = Workspace::new("record").unwrap();
        let dir = ws.path();
        replace_whole(dir, "sch", &[("a.txt", b"one"), ("b.txt", b"one")]).unwrap();
        replace_whole(dir, "sch", &[("a.txt", b"two"), ("b.txt", b"two")]).unwrap();
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"two");
        assert_eq!(std::fs::read(dir.join(".pcbc/sch/prev/b.txt")).unwrap(), b"one");
        assert!(!dir.join(".pcbc/sch/staging").exists());
        keep_ok(dir, "sch", &[("a.txt", b"two")]).unwrap();
        assert_eq!(std::fs::read(dir.join(".pcbc/sch/ok/a.txt")).unwrap(), b"two");
        // A record in a directory of its own (verify's `.pcbc/verify/record.json`).
        replace_whole(dir, "verify", &[(".pcbc/verify/record.json", b"{}")]).unwrap();
        assert_eq!(std::fs::read(dir.join(".pcbc/verify/record.json")).unwrap(), b"{}");
        assert_eq!(std::fs::read_to_string(dir.join(".pcbc/.gitignore")).unwrap(), "*\n");
    }

    /// A second writer waits for the first: under the lock the two runs' files are never a mix.
    #[test]
    fn two_writers_never_interleave() {
        let ws = Workspace::new("record-lock").unwrap();
        let dir = ws.path().to_path_buf();
        let held = Lock::take(&dir.join(".pcbc/verify/lock")).unwrap();
        let d2 = dir.clone();
        let other = std::thread::spawn(move || replace_whole(&d2, "verify", &[("x.txt", b"second")]).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!dir.join("x.txt").exists(), "the second writer waits while the lock is held");
        drop(held);
        other.join().unwrap();
        assert_eq!(std::fs::read(dir.join("x.txt")).unwrap(), b"second");
    }
}

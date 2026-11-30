//! A run directory (§25.9.2): one fresh directory under the system's temporary directory for all of one command's
//! calls of other programs, removed when dropped. `keep` copies it out first (`pcbc verify --keep-run <dir>`).

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static RUNS: AtomicU64 = AtomicU64::new(0);

/// A fresh directory; removed when dropped.
#[derive(Debug)]
pub struct Workspace {
    dir: PathBuf,
}

impl Workspace {
    /// A new, empty directory named for `label`, this process and a counter.
    pub fn new(label: &str) -> std::io::Result<Workspace> {
        let n = RUNS.fetch_add(1, Ordering::SeqCst);
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pcbc-{label}-{}-{n}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Workspace { dir })
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// The path of `name` inside the workspace, or an error when `name` would leave it (absolute, or through `..`).
    pub fn at(&self, name: &str) -> std::io::Result<PathBuf> {
        let rel = Path::new(name);
        if rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{name:?} is not inside the workspace")));
        }
        Ok(self.dir.join(rel))
    }

    /// Write `name` (a relative path; its directories are made).
    pub fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let p = self.at(name)?;
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, bytes)
    }

    /// The bytes of `name`, when it is a file in the workspace.
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.at(name).ok()?).ok()
    }

    /// Copy the whole workspace to `to` (made if absent; its files of the same names replaced).
    pub fn keep(&self, to: &Path) -> std::io::Result<()> {
        fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
            std::fs::create_dir_all(to)?;
            let mut entries: Vec<_> = std::fs::read_dir(from)?.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let (src, dst) = (e.path(), to.join(e.file_name()));
                if e.file_type()?.is_dir() {
                    copy(&src, &dst)?;
                } else {
                    std::fs::copy(&src, &dst)?;
                }
            }
            Ok(())
        }
        copy(&self.dir, to)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_holds_its_files_refuses_to_leave_and_is_removed() {
        let ws = Workspace::new("t").unwrap();
        ws.write("a/b.txt", b"x").unwrap();
        assert_eq!(ws.read("a/b.txt").unwrap(), b"x");
        assert!(ws.write("../out.txt", b"x").is_err());
        assert!(ws.write("/tmp/out.txt", b"x").is_err());
        let keep = Workspace::new("keep").unwrap();
        ws.keep(&keep.path().join("copy")).unwrap();
        assert_eq!(std::fs::read(keep.path().join("copy/a/b.txt")).unwrap(), b"x");
        let dir = ws.path().to_path_buf();
        drop(ws);
        assert!(!dir.exists());
    }
}

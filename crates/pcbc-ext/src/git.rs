//! A revision's tree (§25.10, `--baseline <rev>`): `git archive` of the revision unpacked into a `Workspace`, so verify
//! can run there with the same binary. git and tar run as separate processes (`git archive | tar -x`), each with a
//! cleared environment; nothing is read from the user's git configuration but the repository itself.

use crate::Workspace;
use pcbc_model::Fact;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A repository: its top directory and the `git` that reads it.
pub struct Git {
    pub repo: PathBuf,
    pub git: PathBuf,
}

fn unavailable(what: String) -> Box<Fact> {
    Box::new(Fact::error("baseline.unavailable", what))
}

impl Git {
    /// The repository holding `dir`, read by the `git` on the caller's `PATH`.
    pub fn of(dir: &Path) -> Result<Git, Box<Fact>> {
        let git = std::env::var_os("PATH")
            .and_then(|p| std::env::split_paths(&p).map(|d| d.join("git")).find(|p| p.is_file()))
            .ok_or_else(|| unavailable("git is on no PATH, so no revision can be read".into()))?;
        let out = Command::new(&git)
            .args(["rev-parse", "--show-toplevel"])
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| unavailable(format!("git did not start: {e}")))?;
        if !out.status.success() {
            return Err(unavailable(format!("{} is in no git repository", dir.display())));
        }
        let repo = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        Ok(Git { repo, git })
    }

    fn git(&self) -> Command {
        let mut c = Command::new(&self.git);
        c.current_dir(&self.repo).env_clear().env("PATH", "/usr/bin:/bin").stdin(Stdio::null());
        c
    }

    /// The commit `rev` names, as its full hash.
    pub fn commit(&self, rev: &str) -> Result<String, Box<Fact>> {
        let out = self
            .git()
            .args(["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")])
            .output()
            .map_err(|e| unavailable(format!("git did not start: {e}")))?;
        if !out.status.success() {
            return Err(unavailable(format!("{rev:?} names no commit of {}", self.repo.display())));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The tree of `rev`, unpacked into a fresh workspace (the repository's top directory is the workspace's).
    pub fn archive(&self, rev: &str) -> Result<Workspace, Box<Fact>> {
        let commit = self.commit(rev)?;
        let ws = Workspace::new("baseline").map_err(|e| unavailable(format!("no workspace: {e}")))?;
        let mut archive = self
            .git()
            .args(["archive", "--format=tar", &commit])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| unavailable(format!("git archive did not start: {e}")))?;
        let tar_in = archive.stdout.take().ok_or_else(|| unavailable("git archive gave no output".into()))?;
        let tar = Command::new("/usr/bin/tar")
            .args(["-x", "-f", "-", "-C"])
            .arg(ws.path())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(tar_in)
            .output()
            .map_err(|e| unavailable(format!("tar did not start: {e}")))?;
        let git = archive.wait_with_output().map_err(|e| unavailable(format!("git archive: {e}")))?;
        if !git.status.success() || !tar.status.success() {
            return Err(unavailable(format!(
                "the tree of {rev} ({commit}) was not unpacked: {}{}",
                String::from_utf8_lossy(&git.stderr).trim(),
                String::from_utf8_lossy(&tar.stderr).trim()
            )));
        }
        Ok(ws)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    /// The archive of HEAD~1 holds the file as it was then, not as the working tree has it; a name for no commit is
    /// `baseline.unavailable`.
    #[test]
    fn an_archive_is_the_revisions_tree() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let repo = Workspace::new("git-repo").unwrap();
        let d = repo.path();
        sh(d, &["init", "-q"]);
        std::fs::create_dir_all(d.join("b")).unwrap();
        std::fs::write(d.join("b/board.star"), "one\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-q", "-m", "one"]);
        std::fs::write(d.join("b/board.star"), "two\n").unwrap();
        sh(d, &["commit", "-q", "-am", "two"]);
        std::fs::write(d.join("b/board.star"), "three\n").unwrap();
        let g = Git::of(&d.join("b")).unwrap();
        let ws = g.archive("HEAD~1").unwrap();
        assert_eq!(std::fs::read_to_string(ws.path().join("b/board.star")).unwrap(), "one\n");
        assert_eq!(std::fs::read_to_string(g.archive("HEAD").unwrap().path().join("b/board.star")).unwrap(), "two\n");
        assert_eq!(g.archive("no-such-rev").err().unwrap().code, "baseline.unavailable");
    }
}

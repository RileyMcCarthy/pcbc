//! The CLI's tests' projects: copies of the corpus's circuits where the commands may write, KiCad a stand-in kicad-cli
//! that writes the pinned KiCad's recorded export of the sheet (`tests/fixtures/circuit/corpus/`) and counts its calls.
//! The stand-in answers no `version`, so every `pcbc verify` here runs without the arbiter: `arbiter.no_kicad`, the
//! circuit from the project's cache and the verdicts on the saved fills. Shared by `project.rs`, `spec.rs` and
//! `live.rs`.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn corpus() -> PathBuf {
    root().join("tests/corpus/h2h-2026-11")
}

pub fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_tree(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// A copy of a given circuit's project (its project file and sheet; no board) where the commands may write, with a
/// stand-in kicad-cli that writes the circuit's recorded export.
pub struct Project {
    pub dir: PathBuf,
    pub tools: PathBuf,
    pub stem: &'static str,
}

impl Project {
    pub fn given(stem: &'static str) -> Project {
        Project::of(stem, &corpus().join(format!("given/{stem}")), &root().join(format!("tests/fixtures/circuit/corpus/given-{stem}.net")))
    }

    /// A corpus arm's project (its project file, sheet, board and rules file), with its recorded export.
    pub fn arm(stem: &'static str, arm: &str) -> Project {
        let p = Project::of(stem, &corpus().join(format!("{stem}/{arm}")), &root().join(format!("tests/fixtures/circuit/corpus/{stem}-{arm}.net")));
        for ext in ["kicad_pcb", "kicad_dru"] {
            let from = corpus().join(format!("{stem}/{arm}/{stem}.{ext}"));
            if from.exists() {
                std::fs::copy(from, p.dir.join(format!("{stem}.{ext}"))).unwrap();
            }
        }
        p
    }

    /// A circuit fixture's project (`tests/fixtures/circuit/<name>/`, its project `fx`) with its recorded export.
    pub fn fixture(name: &str) -> Project {
        let at = root().join("tests/fixtures/circuit").join(name);
        Project::of("fx", &at, &at.join("kicad.net"))
    }

    /// The project `stem` copied from `from`, the stand-in kicad-cli answering with `answer`.
    pub fn of(stem: &'static str, from: &Path, answer: &Path) -> Project {
        let base = std::env::temp_dir().join(format!("pcbc-cli-project-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, tools) = (base.join(stem), base.join("tools"));
        std::fs::create_dir_all(&dir).unwrap();
        for ext in ["kicad_pro", "kicad_sch"] {
            std::fs::copy(from.join(format!("{stem}.{ext}")), dir.join(format!("{stem}.{ext}"))).unwrap();
        }
        stand_in(&tools, answer);
        Project { dir, tools, stem }
    }

    /// The stand-in kicad-cli answering with `export` in place of the recorded export.
    pub fn answering(self, export: &str) -> Project {
        let answer = self.tools.join("export.net");
        std::fs::write(&answer, export).unwrap();
        stand_in(&self.tools, &answer);
        self
    }

    /// The corpus's part library, as `components/` beside the physics file.
    pub fn with_parts(self) -> Project {
        copy_tree(&corpus().join("components"), &self.dir.join("components"));
        self
    }

    /// The corpus's physics file `file` as this project's, with the requirements it loads and the fab profile they
    /// load beside it.
    pub fn with_physics(self, file: &str) -> Project {
        let reqs = format!("{}_reqs.star", self.stem);
        for f in [reqs.as_str(), "h2h_2026_11.star"] {
            std::fs::copy(corpus().join(f), self.dir.join(f)).unwrap();
        }
        std::fs::copy(corpus().join(file), self.physics()).unwrap();
        self
    }

    pub fn physics(&self) -> PathBuf {
        self.dir.join(format!("{}.physics.star", self.stem))
    }

    pub fn calls(&self) -> usize {
        std::fs::read_to_string(self.tools.join("calls")).map_or(0, |s| s.lines().count())
    }

    /// `pcbc ARGS` with the stand-in kicad-cli: its exit code, stdout and stderr.
    pub fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_pcbc"))
            .args(args)
            .env("PCBC_KICAD_CLI", self.tools.join("MacOS/kicad-cli"))
            .output()
            .expect("run pcbc");
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// `pcbc COMMAND <project> ARGS --json`: the exit code and the one JSON document.
    pub fn json(&self, command: &[&str], args: &[&str]) -> (i32, serde_json::Value) {
        let dir = self.dir.display().to_string();
        let mut all: Vec<&str> = command.to_vec();
        all.push(&dir);
        all.extend(args);
        all.push("--json");
        let (code, out, err) = self.run(&all);
        (code, serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}{err}")))
    }
}

/// The stand-in kicad-cli in `tools`: it counts its calls and writes `answer` where it is told to write the export.
fn stand_in(tools: &Path, answer: &Path) {
    let script = format!(
        "#!/bin/sh\necho call >> '{}'\nwhile [ $# -gt 0 ]; do if [ \"$1\" = -o ]; then out=$2; fi; shift; done\ncat '{}' > \"$out\"\n",
        tools.join("calls").display(),
        answer.display()
    );
    std::fs::create_dir_all(tools.join("MacOS")).unwrap();
    std::fs::write(tools.join("MacOS/kicad-cli"), script).unwrap();
    std::fs::set_permissions(tools.join("MacOS/kicad-cli"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

impl Drop for Project {
    fn drop(&mut self) {
        if let Some(base) = self.dir.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

pub fn codes(doc: &serde_json::Value, severity: &str) -> Vec<String> {
    let mut v: Vec<String> = doc["facts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == severity)
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

pub fn messages(doc: &serde_json::Value, code: &str) -> Vec<String> {
    doc["facts"].as_array().unwrap().iter().filter(|f| f["code"] == code).map(|f| f["message"].as_str().unwrap().to_string()).collect()
}


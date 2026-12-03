//! What judges the run (§25.9.5, §32.8): KiCad (`Kicad`: the circuit, KiCad's netlist export of the project file and
//! the sheets in a workspace of their own, then ERC and DRC of the run copy in one `Workspace`), or a stand-in that
//! replays KiCad's recorded answers (`Recorded`), so the fast tier tests the whole arbiter without KiCad. The slow tier
//! records them (`Recording`) under `PCBC_RECORD=1`, the explicit update switch; a recording is replayed only for the
//! very files it was made from (each file's sha-256 is checked), so a stale recording is a fact, never a silent
//! answer.

use pcbc_ext::circuit::Export;
use pcbc_ext::{Answer, Input, KicadCli, Runner, SheetFiles, ToolVersion, Workspace};
use pcbc_model::{sha256, Fact};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the run directory holds: the project's stem, and every file by its name.
#[derive(Clone, Debug)]
pub struct Run {
    pub stem: String,
    pub files: Vec<(String, Vec<u8>)>,
}

impl Run {
    pub fn board(&self) -> String {
        format!("{}.kicad_pcb", self.stem)
    }
    pub fn sheet(&self) -> String {
        format!("{}.kicad_sch", self.stem)
    }
}

/// KiCad's answers to one run copy: each call's output, or the fact that it failed (each call is independent).
pub struct Answers {
    pub erc: Result<Answer, Box<Fact>>,
    pub drc: Result<Answer, Box<Fact>>,
    /// The board KiCad saved after refilling its zones; read only when the DRC ran (a failed DRC carries its fact here
    /// too).
    pub refilled: Result<Vec<u8>, Box<Fact>>,
    /// What went wrong around the calls: the run directory not kept (`--keep-run`), a recording not written.
    pub facts: Vec<Fact>,
}

impl Answers {
    /// Every call failed with `f`.
    fn failed(f: Box<Fact>) -> Answers {
        Answers { erc: Err(f.clone()), drc: Err(f.clone()), refilled: Err(f), facts: Vec::new() }
    }
}

pub trait Arbiter {
    /// The tool and the version it reports.
    fn tool(&self) -> Result<ToolVersion, Box<Fact>>;
    /// The circuit: KiCad's netlist export of `sheets` (the project file and the sheets, as the project has them),
    /// the arbiter's own, never the editor's cache. It is made before the run copy, whose compiled rules are the
    /// circuit's.
    fn circuit(&self, sheets: &Run) -> Result<Export, Box<Fact>>;
    /// Judge the run copy; `keep` copies the run directory out first.
    fn judge(&self, run: &Run, keep: Option<&Path>) -> Answers;
    /// `judge`, saying each of KiCad's runs (`kicad.erc`, `kicad.drc`) as it starts (`verify --progress`). An arbiter
    /// that runs no tool of its own (a recording) says them both, then judges.
    fn judge_saying(&self, run: &Run, keep: Option<&Path>, said: &dyn Fn(&str)) -> Answers {
        said("kicad.erc");
        said("kicad.drc");
        self.judge(run, keep)
    }
}

/// KiCad itself.
pub struct Kicad {
    pub cli: KicadCli,
}

impl Kicad {
    /// The pinned kicad-cli (`KicadCli::find_pinned`: `PCBC_KICAD_CLI`, else on `PATH`): none, or one of another
    /// version (`ext.unpinned`'s message), is `arbiter.no_kicad`, since the arbiter's answers are the pin's.
    pub fn find(timeout: Duration) -> Result<Kicad, Box<Fact>> {
        let mut cli = KicadCli::find_pinned().map_err(|f| {
            Box::new(Fact::error(
                "arbiter.no_kicad",
                format!("{}: full verify cannot run KiCad, so every verdict the arbiter gives is not checked", f.message),
            ))
        })?;
        cli.timeout = timeout;
        Ok(Kicad { cli })
    }
}

fn failed(what: String) -> Box<Fact> {
    Box::new(Fact::error("ext.failed", what))
}

impl Arbiter for Kicad {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
        self.cli.version()
    }

    fn circuit(&self, sheets: &Run) -> Result<Export, Box<Fact>> {
        let sheet = sheets.sheet();
        let files = sheets.files.iter().map(|(name, bytes)| Input { name, bytes }).collect();
        pcbc_ext::circuit::export(&self.cli, &SheetFiles { sheet: &sheet, files })
    }

    fn judge(&self, run: &Run, keep: Option<&Path>) -> Answers {
        self.judge_saying(run, keep, &|_| {})
    }

    fn judge_saying(&self, run: &Run, keep: Option<&Path>, said: &dyn Fn(&str)) -> Answers {
        let ws = match Workspace::new("verify") {
            Ok(w) => w,
            Err(e) => return Answers::failed(failed(format!("kicad-cli: no run directory: {e}"))),
        };
        for (name, bytes) in &run.files {
            if let Err(e) = ws.write(name, bytes) {
                return Answers::failed(failed(format!("kicad-cli: writing {name} into the run directory: {e}")));
            }
        }
        said("kicad.erc");
        let erc = self.cli.erc_in(&ws, &run.sheet());
        said("kicad.drc");
        let drc = self.cli.drc_in(&ws, &run.board());
        let refilled = match &drc {
            Ok(_) => self.cli.saved_board(&ws, &run.board()),
            Err(f) => Err(f.clone()),
        };
        let mut facts = Vec::new();
        if let Some(dir) = keep {
            if let Err(e) = ws.keep(dir) {
                facts.push(Fact::error("ext.failed", format!("--keep-run: the run directory was not kept in {}: {e}", dir.display())));
            }
        }
        Answers { erc, drc, refilled, facts }
    }
}

/// The files of a recording: the circuit's (its inputs and what KiCad said, and the export), and the run copy's.
const CIRCUIT: &str = "circuit.json";
const EXPORT: &str = "circuit.net";
const RUN: &str = "run.json";
const ERC: &str = "erc.json";
const DRC: &str = "drc.json";
const FILLS: &str = "refilled.fills";

/// KiCad's recorded answers to one run copy, replayed.
pub struct Recorded {
    pub dir: PathBuf,
}

fn shas(run: &Run) -> BTreeMap<String, String> {
    run.files.iter().map(|(n, b)| (n.clone(), sha256(b))).collect()
}

impl Recorded {
    fn meta(&self, name: &str) -> Result<serde_json::Value, Box<Fact>> {
        let p = self.dir.join(name);
        let bytes = std::fs::read(&p).map_err(|e| failed(format!("no recording at {}: {e}", p.display())))?;
        serde_json::from_slice(&bytes).map_err(|e| failed(format!("{}: {e}", p.display())))
    }

    /// Whether the recording of `name` was made of exactly these files: a fact naming the files that differ when not.
    fn same(&self, name: &str, meta: &serde_json::Value, run: &Run) -> Result<(), Box<Fact>> {
        let want: BTreeMap<String, String> =
            serde_json::from_value(meta["files"].clone()).map_err(|e| failed(format!("{}: files: {e}", self.dir.join(name).display())))?;
        let have = shas(run);
        if want == have {
            return Ok(());
        }
        let differ: Vec<&String> =
            want.keys().chain(have.keys()).filter(|n| want.get(*n) != have.get(*n)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        Err(failed(format!(
            "the recording at {} is of other files (differing: {}); record it again with PCBC_RECORD=1",
            self.dir.join(name).display(),
            differ.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        )))
    }
}

impl Arbiter for Recorded {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
        let m = self.meta(RUN)?;
        serde_json::from_value(m["tool"].clone()).map_err(|e| failed(format!("{}: tool: {e}", self.dir.display())))
    }

    fn circuit(&self, sheets: &Run) -> Result<Export, Box<Fact>> {
        let m = self.meta(CIRCUIT)?;
        self.same(CIRCUIT, &m, sheets)?;
        let p = self.dir.join(EXPORT);
        let text = std::fs::read_to_string(&p).map_err(|e| failed(format!("{}: {e}", p.display())))?;
        Ok(Export { text, said: m["said"].as_str().unwrap_or_default().to_string() })
    }

    fn judge(&self, run: &Run, _keep: Option<&Path>) -> Answers {
        let m = match self.meta(RUN) {
            Ok(m) => m,
            Err(f) => return Answers::failed(f),
        };
        if let Err(f) = self.same(RUN, &m, run) {
            return Answers::failed(f);
        }
        let read = |name: &str| -> Result<Answer, Box<Fact>> {
            let p = self.dir.join(name);
            std::fs::read(&p).map(|bytes| Answer { bytes, ms: 0.0 }).map_err(|e| failed(format!("{}: {e}", p.display())))
        };
        let drc = read(DRC);
        let refilled = match &drc {
            Ok(_) => read(FILLS).map(|a| a.bytes),
            Err(f) => Err(f.clone()),
        };
        Answers { erc: read(ERC), drc, refilled, facts: Vec::new() }
    }
}

/// KiCad run for real, its answers written to `dir` as a recording.
pub struct Recording {
    pub kicad: Kicad,
    pub dir: PathBuf,
}

impl Arbiter for Recording {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
        self.kicad.tool()
    }

    /// KiCad's circuit, written into the recording with the files it was made of and what KiCad said; a recording
    /// that cannot be written is the circuit's fact, so a run never stands on an answer it did not keep.
    fn circuit(&self, sheets: &Run) -> Result<Export, Box<Fact>> {
        let e = self.kicad.circuit(sheets)?;
        let meta = serde_json::to_string_pretty(&serde_json::json!({ "files": shas(sheets), "said": e.said })).map_err(|x| failed(x.to_string()))?;
        std::fs::create_dir_all(&self.dir)
            .and_then(|()| std::fs::write(self.dir.join(CIRCUIT), meta + "\n"))
            .and_then(|()| std::fs::write(self.dir.join(EXPORT), &e.text))
            .map_err(|x| failed(format!("PCBC_RECORD=1: the circuit was not recorded in {}: {x}", self.dir.display())))?;
        Ok(e)
    }

    /// KiCad's answers, each written into the recording; a file not written is a fact, and the replay of a recording
    /// that lacks a file is that file's fact.
    fn judge(&self, run: &Run, keep: Option<&Path>) -> Answers {
        let mut a = self.kicad.judge(run, keep);
        let mut files: Vec<(&str, Result<Vec<u8>, String>)> = Vec::new();
        let meta = self
            .kicad
            .tool()
            .map_err(|f| f.message)
            .and_then(|tool| serde_json::to_string_pretty(&serde_json::json!({ "tool": tool, "files": shas(run) })).map_err(|e| e.to_string()));
        files.push((RUN, meta.map(|m| (m + "\n").into_bytes())));
        for (name, r) in [(ERC, &a.erc), (DRC, &a.drc)] {
            if let Ok(x) = r {
                files.push((name, Ok(x.bytes.clone())));
            }
        }
        if let Ok(b) = &a.refilled {
            files.push((FILLS, crate::kicad::fills_only(&String::from_utf8_lossy(b)).map(String::into_bytes)));
        }
        let made = std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string());
        for (name, bytes) in files {
            let written = made.clone().and(bytes).and_then(|b| std::fs::write(self.dir.join(name), b).map_err(|e| e.to_string()));
            if let Err(e) = written {
                a.facts.push(Fact::error("ext.failed", format!("PCBC_RECORD=1: {} was not recorded: {e}", self.dir.join(name).display())));
            }
        }
        a
    }
}

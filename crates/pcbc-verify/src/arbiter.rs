//! What judges the run copy (§25.9.5): KiCad (`Kicad`: the three kicad-cli calls in one `Workspace`), or a stand-in
//! that replays KiCad's recorded answers (`Recorded`), so the fast tier tests the whole arbiter without KiCad. The
//! slow tier records them (`Recording`) under `PCBC_RECORD=1`, the explicit update switch; a recording is replayed only
//! for the very run copy it was made from (each file's sha-256 is checked), so a stale recording is a fact, never a
//! silent answer.

use pcbc_ext::{Answer, KicadCli, Runner, ToolVersion, Workspace};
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

/// KiCad's answers to one run: each call's output, or the fact that it failed (each call is independent).
pub struct Answers {
    pub netlist: Result<Answer, Box<Fact>>,
    pub erc: Result<Answer, Box<Fact>>,
    pub drc: Result<Answer, Box<Fact>>,
    /// The board KiCad saved after refilling its zones (when the DRC ran).
    pub refilled: Option<Vec<u8>>,
}

pub trait Arbiter {
    /// The tool and the version it reports.
    fn tool(&self) -> Result<ToolVersion, Box<Fact>>;
    /// Judge the run; `keep` copies the run directory out first.
    fn judge(&self, run: &Run, keep: Option<&Path>) -> Answers;
}

/// KiCad itself.
pub struct Kicad {
    pub cli: KicadCli,
}

impl Kicad {
    /// kicad-cli at `PCBC_KICAD_CLI`, else on `PATH`; none is `arbiter.no_kicad`.
    pub fn find(timeout: Duration) -> Result<Kicad, Box<Fact>> {
        let mut cli = KicadCli::find().map_err(|f| {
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

    fn judge(&self, run: &Run, keep: Option<&Path>) -> Answers {
        let ws = match Workspace::new("verify") {
            Ok(w) => w,
            Err(e) => {
                let f = || Err(failed(format!("kicad-cli: no run directory: {e}")));
                return Answers { netlist: f(), erc: f(), drc: f(), refilled: None };
            }
        };
        for (name, bytes) in &run.files {
            if let Err(e) = ws.write(name, bytes) {
                let f = || Err(failed(format!("kicad-cli: writing {name} into the run directory: {e}")));
                return Answers { netlist: f(), erc: f(), drc: f(), refilled: None };
            }
        }
        let netlist = self.cli.netlist_in(&ws, &run.sheet());
        let erc = self.cli.erc_in(&ws, &run.sheet());
        let drc = self.cli.drc_in(&ws, &run.board());
        let refilled = drc.as_ref().ok().and_then(|_| ws.read(&run.board()));
        if let Some(dir) = keep {
            let _ = ws.keep(dir);
        }
        Answers { netlist, erc, drc, refilled }
    }
}

/// The files of a recording.
const RUN: &str = "run.json";
const NETLIST: &str = "netlist.net";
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
    fn meta(&self) -> Result<serde_json::Value, Box<Fact>> {
        let p = self.dir.join(RUN);
        let bytes = std::fs::read(&p).map_err(|e| failed(format!("no recording at {}: {e}", p.display())))?;
        serde_json::from_slice(&bytes).map_err(|e| failed(format!("{}: {e}", p.display())))
    }
}

impl Arbiter for Recorded {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
        let m = self.meta()?;
        serde_json::from_value(m["tool"].clone()).map_err(|e| failed(format!("{}: tool: {e}", self.dir.display())))
    }

    fn judge(&self, run: &Run, _keep: Option<&Path>) -> Answers {
        let fail = |f: Box<Fact>| Answers { netlist: Err(f.clone()), erc: Err(f.clone()), drc: Err(f), refilled: None };
        let m = match self.meta() {
            Ok(m) => m,
            Err(f) => return fail(f),
        };
        let want: BTreeMap<String, String> = serde_json::from_value(m["files"].clone()).unwrap_or_default();
        let have = shas(run);
        if want != have {
            let differ: Vec<&String> =
                want.keys().chain(have.keys()).filter(|n| want.get(*n) != have.get(*n)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            return fail(failed(format!(
                "the recording at {} is of another run copy (differing: {}); record it again with PCBC_RECORD=1",
                self.dir.display(),
                differ.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            )));
        }
        let read = |name: &str| -> Result<Answer, Box<Fact>> {
            let p = self.dir.join(name);
            std::fs::read(&p).map(|bytes| Answer { bytes, ms: 0.0 }).map_err(|e| failed(format!("{}: {e}", p.display())))
        };
        let drc = read(DRC);
        let refilled = drc.as_ref().ok().and_then(|_| std::fs::read(self.dir.join(FILLS)).ok());
        Answers { netlist: read(NETLIST), erc: read(ERC), drc, refilled }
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

    fn judge(&self, run: &Run, keep: Option<&Path>) -> Answers {
        let a = self.kicad.judge(run, keep);
        let _ = std::fs::create_dir_all(&self.dir);
        let tool = self.kicad.tool().ok();
        let meta = serde_json::json!({ "tool": tool, "files": shas(run) });
        let write = |name: &str, bytes: &[u8]| {
            let _ = std::fs::write(self.dir.join(name), bytes);
        };
        write(RUN, (serde_json::to_string_pretty(&meta).unwrap_or_default() + "\n").as_bytes());
        for (name, r) in [(NETLIST, &a.netlist), (ERC, &a.erc), (DRC, &a.drc)] {
            if let Ok(x) = r {
                write(name, &x.bytes);
            }
        }
        if let Some(b) = &a.refilled {
            write(FILLS, crate::kicad::fills_only(&String::from_utf8_lossy(b)).as_bytes());
        }
        a
    }
}

//! The one place pcbc runs another program (docs/rust-architecture.md §7). Each tool is a `Runner`; every run is in a
//! `Workspace` (a fresh directory under the system's temporary directory), with a cleared environment (the tool's own
//! configuration home is that directory too, so a user's KiCad libraries or settings never change a result), a timeout,
//! and its inputs written in. A tool found on no path is a fact, never a silent skip. The version of every tool a stage
//! ran is recorded in its stamp (`ToolVersion`).
//!
//! `kicad-cli` reads a sheet (its netlist, ERC and drawing) and judges a board. pcbc is pinned to one KiCad
//! (`PINNED_KICAD`); a kicad-cli of another version is `ext.unpinned`. `circuit::read` gives a project's circuit, KiCad's
//! netlist export of its sheets (`circuit::export`), cached by their content. Verify's arbiter (§25.9) runs its three calls in one
//! `Workspace`: the netlist, the ERC, and the DRC with the zones refilled, schematic parity and the refilled board
//! saved. `project::read` finds a KiCad project's files, `record` replaces a command's records whole, and
//! `git::Git::archive` gives a revision's tree.

pub mod circuit;
pub mod git;
pub mod project;
pub mod record;
mod workspace;

pub use workspace::Workspace;

use pcbc_model::Fact;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The KiCad pcbc is pinned to (direction §0.9): its circuits, recordings and known answers are this version's, since
/// KiCad's connection rules change between versions (§32.6).
pub const PINNED_KICAD: &str = "10.99.0-6353-g0ef63a79e8";

/// `ext.unpinned` when `version` is not the pinned KiCad's.
pub fn unpinned(version: &str) -> Option<Fact> {
    (version != PINNED_KICAD).then(|| {
        Fact::warning(
            "ext.unpinned",
            format!("kicad-cli is {version}, and pcbc is pinned to KiCad {PINNED_KICAD}: what KiCad answers here is {version}'s, whose rules may differ"),
        )
        .items([version.to_string()])
    })
}

/// A tool and the version it reported, as a stamp records it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ToolVersion {
    pub tool: String,
    pub version: String,
    /// Where it was found.
    pub path: String,
}

/// One external program.
pub trait Runner {
    /// The tool's name (`kicad-cli`).
    fn id(&self) -> &'static str;
    /// The version it reports, recorded in every stamp that used it.
    fn version(&self) -> Result<ToolVersion, Box<Fact>>;
}

/// A file to put in the run directory: its name there and its bytes.
pub struct Input<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
}

/// What a finished run left: its exit status, its output streams, and the run directory's files it was asked for.
pub struct Outcome {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn failed(tool: &str, what: String) -> Box<Fact> {
    Box::new(Fact::error("ext.failed", format!("{tool}: {what}")))
}

/// What one call left in its workspace: its exit status and its output streams.
pub struct Call {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// Wall time, ms.
    pub ms: f64,
}

/// Run `program args` in `ws`, with a cleared environment (`PATH=/usr/bin:/bin`; `HOME`, `KICAD_CONFIG_HOME` and
/// `TMPDIR` inside the workspace), stdin null, and `timeout`.
pub fn run_in(ws: &Workspace, tool: &str, program: &Path, args: &[&str], timeout: Duration) -> Result<Call, Box<Fact>> {
    let home = ws.path().join(".home");
    std::fs::create_dir_all(&home).map_err(|e| failed(tool, format!("home: {e}")))?;
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        .current_dir(ws.path())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("KICAD_CONFIG_HOME", home.join("kicad"))
        .env("TMPDIR", ws.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(tool, format!("{} did not start: {e}", program.display())))?;
    // The streams are drained while the program runs, so a chatty one never blocks on a full pipe.
    let drain = |s: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut s) = s {
                let _ = s.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let err = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Box::new(Fact::error(
                    "ext.timeout",
                    format!("{tool} {} ran past its {} s limit and was stopped", args.join(" "), timeout.as_secs()),
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(failed(tool, format!("waiting: {e}"))),
        }
    };
    let text = |h: std::thread::JoinHandle<Vec<u8>>| String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned();
    Ok(Call { status: status.code(), stdout: text(out), stderr: text(err), ms: start.elapsed().as_secs_f64() * 1e3 })
}

/// Run `program args` in a fresh workspace holding `inputs`; collect the files named in `outputs` (relative to the
/// workspace; a directory name collects its files).
fn run(
    tool: &str,
    program: &Path,
    args: &[&str],
    inputs: &[Input<'_>],
    outputs: &[&str],
    timeout: Duration,
) -> Result<Outcome, Box<Fact>> {
    let ws = Workspace::new(tool).map_err(|e| failed(tool, format!("no run directory: {e}")))?;
    for i in inputs {
        ws.write(i.name, i.bytes).map_err(|e| failed(tool, format!("{}: {e}", i.name)))?;
    }
    let call = run_in(&ws, tool, program, args, timeout)?;
    let mut files = BTreeMap::new();
    for name in outputs {
        let p = ws.path().join(name);
        if p.is_dir() {
            let mut entries: Vec<PathBuf> =
                std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).collect();
            entries.sort();
            for e in entries {
                if let Ok(bytes) = std::fs::read(&e) {
                    let n = format!(
                        "{name}/{}",
                        e.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
                    );
                    files.insert(n, bytes);
                }
            }
        } else if let Some(bytes) = ws.read(name) {
            files.insert((*name).to_string(), bytes);
        }
    }
    Ok(Outcome { status: call.status, stdout: call.stdout, stderr: call.stderr, files })
}

/// A program on `PATH` (the caller's), by name.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

/// `kicad-cli`: found at `PCBC_KICAD_CLI`, else on `PATH`.
#[derive(Clone, Debug)]
pub struct KicadCli {
    pub path: PathBuf,
    pub timeout: Duration,
}

/// One ERC finding, as KiCad reports it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErcItem {
    pub severity: String,
    pub kind: String,
    pub description: String,
    pub items: Vec<String>,
    /// Each item's position on the sheet, mm.
    pub at: Vec<(f64, f64)>,
}

/// The files a sheet run needs: the sheet and the project files beside it (`schematic.kicad_pro`, `sym-lib-table`, the
/// project library), each by its name.
pub struct SheetFiles<'a> {
    pub sheet: &'a str,
    pub files: Vec<Input<'a>>,
}

impl KicadCli {
    pub fn find() -> Result<KicadCli, Box<Fact>> {
        let path = match std::env::var_os("PCBC_KICAD_CLI") {
            Some(p) => PathBuf::from(p),
            None => on_path("kicad-cli").ok_or_else(|| {
                Box::new(Fact::warning(
                    "ext.missing",
                    "kicad-cli is on no PATH (and PCBC_KICAD_CLI names none): the sheet's netlist, ERC and drawing are not checked",
                ))
            })?,
        };
        KicadCli::at(&path)
    }

    /// kicad-cli at `path`, named by the file it is (a symlink resolved), so one KiCad is one tool however it was
    /// reached (`/opt/homebrew/bin/kicad-cli` is the app's own binary).
    pub fn at(path: &Path) -> Result<KicadCli, Box<Fact>> {
        let missing = || {
            Box::new(Fact::warning(
                "ext.missing",
                format!(
                    "kicad-cli: {} is not a file: the sheet's netlist, ERC and drawing are not checked",
                    path.display()
                ),
            ))
        };
        let path = std::fs::canonicalize(path).map_err(|_| missing())?;
        if !path.is_file() {
            return Err(missing());
        }
        Ok(KicadCli { path, timeout: Duration::from_secs(120) })
    }

    /// kicad-cli, when it is the pinned KiCad: what a known-answer test runs, so an answer of another KiCad is never
    /// taken for the pinned one's. Another version is its `ext.unpinned` fact.
    pub fn find_pinned() -> Result<KicadCli, Box<Fact>> {
        let cli = KicadCli::find()?;
        let v = cli.version()?;
        match unpinned(&v.version) {
            Some(f) => Err(Box::new(f)),
            None => Ok(cli),
        }
    }

    fn sheet_run(&self, sheet: &SheetFiles<'_>, args: &[&str], outputs: &[&str]) -> Result<Outcome, Box<Fact>> {
        run(self.id(), &self.path, args, &sheet.files, outputs, self.timeout)
    }

    /// KiCad's ERC of the sheet, every severity.
    pub fn sch_erc(&self, sheet: &SheetFiles<'_>) -> Result<Vec<ErcItem>, Box<Fact>> {
        let out = self.sheet_run(
            sheet,
            &["sch", "erc", "--format", "json", "--severity-all", "-o", "erc.json", sheet.sheet],
            &["erc.json"],
        )?;
        let bytes = out
            .files
            .get("erc.json")
            .ok_or_else(|| failed(self.id(), format!("sch erc wrote no report: {}", out.stderr.trim())))?;
        parse_erc(bytes).map_err(|e| failed(self.id(), format!("ERC report: {e}")))
    }

    /// KiCad's own drawing of the sheet (no drawing sheet, no background), as SVG text.
    pub fn sch_svg(&self, sheet: &SheetFiles<'_>) -> Result<String, Box<Fact>> {
        let out = self.sheet_run(
            sheet,
            &["sch", "export", "svg", "--exclude-drawing-sheet", "--no-background-color", "-o", "svg", sheet.sheet],
            &["svg"],
        )?;
        out.files
            .iter()
            .find(|(n, _)| n.ends_with(".svg"))
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
            .ok_or_else(|| failed(self.id(), format!("sch export svg wrote nothing: {}", out.stderr.trim())))
    }
}

/// The files a board run needs: the board and the project files beside it (the project, its custom rules, the sheet for
/// schematic parity, the symbol and footprint libraries and their tables), each by its name.
pub struct BoardFiles<'a> {
    pub board: &'a str,
    pub files: Vec<Input<'a>>,
}

/// One DRC finding, as KiCad reports it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrcItem {
    pub severity: String,
    pub kind: String,
    pub description: String,
    pub items: Vec<String>,
    /// Each item's position on the board, mm.
    pub at: Vec<(f64, f64)>,
    /// Each item's uuid, as KiCad names it.
    #[serde(default)]
    pub uuids: Vec<String>,
}

/// KiCad's DRC of a board: its violations, its unconnected items (counted), and, with parity, the schematic parity
/// findings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DrcReport {
    pub violations: Vec<DrcItem>,
    pub unconnected: usize,
    pub parity: Vec<DrcItem>,
    /// Each unconnected item, as KiCad reports it.
    #[serde(default)]
    pub unconnected_items: Vec<DrcItem>,
}

impl KicadCli {
    /// KiCad's DRC of the board, every severity, in mm, with schematic parity when `parity`.
    pub fn pcb_drc(&self, board: &BoardFiles<'_>, parity: bool) -> Result<DrcReport, Box<Fact>> {
        self.drc(board, parity, false)
    }

    /// KiCad's DRC of a board with copper: its zones filled first (`--refill-zones`: pcbc writes no fill), so the
    /// planes' connectivity and clearance are KiCad's own.
    pub fn pcb_drc_filled(&self, board: &BoardFiles<'_>, parity: bool) -> Result<DrcReport, Box<Fact>> {
        self.drc(board, parity, true)
    }

    fn drc(&self, board: &BoardFiles<'_>, parity: bool, refill: bool) -> Result<DrcReport, Box<Fact>> {
        let mut args = vec!["pcb", "drc", "--format", "json", "--severity-all", "--units", "mm", "-o", "drc.json"];
        if parity {
            args.push("--schematic-parity");
        }
        if refill {
            args.push("--refill-zones");
        }
        args.push(board.board);
        let out = run(self.id(), &self.path, &args, &board.files, &["drc.json"], self.timeout)?;
        let bytes = out
            .files
            .get("drc.json")
            .ok_or_else(|| failed(self.id(), format!("pcb drc wrote no report: {}", out.stderr.trim())))?;
        parse_drc(bytes).map_err(|e| failed(self.id(), format!("DRC report: {e}")))
    }
}

/// KiCad's JSON DRC report → its findings.
pub fn parse_drc(bytes: &[u8]) -> Result<DrcReport, String> {
    let doc: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let items_of = |key: &str| -> Vec<DrcItem> {
        doc.get(key)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .map(|v| {
                let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
                let items: Vec<&serde_json::Value> = v.get("items").and_then(|i| i.as_array()).into_iter().flatten().collect();
                DrcItem {
                    severity: s("severity"),
                    kind: s("type"),
                    description: s("description"),
                    items: items
                        .iter()
                        .map(|i| i.get("description").and_then(|d| d.as_str()).unwrap_or_default().to_string())
                        .collect(),
                    at: items
                        .iter()
                        .filter_map(|i| {
                            let p = i.get("pos")?;
                            Some((p.get("x")?.as_f64()?, p.get("y")?.as_f64()?))
                        })
                        .collect(),
                    uuids: items.iter().filter_map(|i| i.get("uuid").and_then(|u| u.as_str()).map(str::to_string)).collect(),
                }
            })
            .collect()
    };
    Ok(DrcReport {
        violations: items_of("violations"),
        unconnected: doc.get("unconnected_items").and_then(|v| v.as_array()).map_or(0, Vec::len),
        parity: items_of("schematic_parity"),
        unconnected_items: items_of("unconnected_items"),
    })
}

/// One of the arbiter's calls (§25.9.5): the file it wrote in the workspace, and how long it took.
pub struct Answer {
    pub bytes: Vec<u8>,
    pub ms: f64,
}

impl KicadCli {
    fn call_in(&self, ws: &Workspace, args: &[&str], output: &str) -> Result<Answer, Box<Fact>> {
        let call = run_in(ws, self.id(), &self.path, args, self.timeout)?;
        let bytes = ws.read(output).ok_or_else(|| {
            failed(self.id(), format!("{} wrote no {output} (exit {:?}): {}", args[..2].join(" "), call.status, call.stderr.trim()))
        })?;
        Ok(Answer { bytes, ms: call.ms })
    }

    /// The sheet's ERC, every severity, in mm, written to `erc.json` in `ws`.
    pub fn erc_in(&self, ws: &Workspace, sheet: &str) -> Result<Answer, Box<Fact>> {
        self.call_in(ws, &["sch", "erc", "--format", "json", "--severity-all", "--units", "mm", "-o", "erc.json", sheet], "erc.json")
    }

    /// The board's DRC, every severity, in mm, with schematic parity, the zones refilled first and the refilled board
    /// saved over `board` in `ws`; the report is `drc.json`. The board is stamped at the epoch first, so `saved_board`
    /// tells KiCad's save from the board it was given.
    pub fn drc_in(&self, ws: &Workspace, board: &str) -> Result<Answer, Box<Fact>> {
        let at = ws.at(board).map_err(|e| failed(self.id(), format!("{board}: {e}")))?;
        std::fs::File::options()
            .write(true)
            .open(&at)
            .and_then(|f| f.set_modified(std::time::UNIX_EPOCH))
            .map_err(|e| failed(self.id(), format!("stamping {board} before the DRC: {e}")))?;
        self.call_in(
            ws,
            &[
                "pcb",
                "drc",
                "--format",
                "json",
                "--severity-all",
                "--units",
                "mm",
                "--schematic-parity",
                "--refill-zones",
                "--save-board",
                "-o",
                "drc.json",
                board,
            ],
            "drc.json",
        )
    }
}

impl KicadCli {
    /// The board `drc_in` saved after refilling its zones: an error when KiCad did not save it (the board still bears
    /// the epoch stamp `drc_in` gave it), since the board it was given is not a refill.
    pub fn saved_board(&self, ws: &Workspace, board: &str) -> Result<Vec<u8>, Box<Fact>> {
        let at = ws.at(board).map_err(|e| failed(self.id(), format!("{board}: {e}")))?;
        let modified = std::fs::metadata(&at).and_then(|m| m.modified()).map_err(|e| failed(self.id(), format!("{board}: {e}")))?;
        if modified == std::time::UNIX_EPOCH {
            return Err(failed(self.id(), format!("pcb drc --refill-zones --save-board did not save {board}: no refill was made")));
        }
        std::fs::read(&at).map_err(|e| failed(self.id(), format!("{board}: {e}")))
    }
}

impl Runner for KicadCli {
    fn id(&self) -> &'static str {
        "kicad-cli"
    }

    /// The full version (`10.99.0-6353-g0ef63a79e8`), from `version --format about`: the plain format gives a
    /// nightly as `10.99.0` alone.
    fn version(&self) -> Result<ToolVersion, Box<Fact>> {
        let out = run(self.id(), &self.path, &["version", "--format", "about"], &[], &[], self.timeout)?;
        let v = out
            .stdout
            .lines()
            .find_map(|l| l.trim().strip_prefix("Version: "))
            .map(|v| v.split(',').next().unwrap_or(v).trim().to_string())
            .filter(|v| !v.is_empty());
        match (out.status, v) {
            (Some(0), Some(version)) => Ok(ToolVersion { tool: self.id().into(), version, path: self.path.display().to_string() }),
            _ => Err(failed(self.id(), format!("version --format about gave no version: {} {}", out.stdout.trim(), out.stderr.trim()))),
        }
    }
}

/// KiCad's JSON ERC report → its findings.
pub fn parse_erc(bytes: &[u8]) -> Result<Vec<ErcItem>, String> {
    let doc: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for sheet in doc.get("sheets").and_then(|s| s.as_array()).into_iter().flatten() {
        for v in sheet.get("violations").and_then(|s| s.as_array()).into_iter().flatten() {
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
            let items: Vec<&serde_json::Value> =
                v.get("items").and_then(|i| i.as_array()).into_iter().flatten().collect();
            out.push(ErcItem {
                severity: s("severity"),
                kind: s("type"),
                description: s("description"),
                items: items
                    .iter()
                    .map(|i| i.get("description").and_then(|d| d.as_str()).unwrap_or_default().to_string())
                    .collect(),
                at: items
                    .iter()
                    .filter_map(|i| {
                        let p = i.get("pos")?;
                        Some((p.get("x")?.as_f64()? * 100.0, p.get("y")?.as_f64()? * 100.0))
                    })
                    .collect(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kicad-cli reached through a symlink (as `/opt/homebrew/bin/kicad-cli` reaches the app's binary) is named by
    /// the file it is, so a recording of the tool's path holds whichever way it was found; a path to no file is
    /// `ext.missing`.
    #[test]
    fn kicad_cli_is_named_by_the_file_it_is() {
        let dir = std::env::temp_dir().join(format!("pcbc-ext-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/kicad-cli"), "#!/bin/sh\n").unwrap();
        std::os::unix::fs::symlink(dir.join("app/kicad-cli"), dir.join("kicad-cli")).unwrap();
        let by_link = KicadCli::at(&dir.join("kicad-cli")).unwrap();
        let by_file = KicadCli::at(&dir.join("app/kicad-cli")).unwrap();
        assert_eq!(by_link.path, by_file.path);
        assert!(by_link.path.ends_with("app/kicad-cli"), "{}", by_link.path.display());
        assert_eq!(KicadCli::at(&dir.join("none")).unwrap_err().code, "ext.missing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_erc_report_reads_each_finding() {
        let json = br#"{"sheets":[{"violations":[{"severity":"warning","type":"pin_to_pin","description":"Pins of type A and B","items":[{"description":"Symbol R1 Pin 1","pos":{"x":0.5,"y":0.25}}]}]}]}"#;
        let e = parse_erc(json).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].kind, "pin_to_pin");
        assert_eq!(e[0].at, vec![(50.0, 25.0)]);
    }

    #[test]
    fn a_drc_report_reads_violations_unconnected_and_parity() {
        let json = br#"{"violations":[{"type":"courtyards_overlap","severity":"error","description":"Courtyards overlap","items":[{"description":"Footprint R1","pos":{"x":1.5,"y":2.0}},{"description":"Footprint C1","pos":{"x":1.7,"y":2.0}}]}],"unconnected_items":[{"type":"unconnected_items"},{"type":"unconnected_items"}],"schematic_parity":[{"type":"missing_footprint","severity":"warning","description":"Missing footprint","items":[{"description":"Symbol U2"}]}]}"#;
        let r = parse_drc(json).unwrap();
        assert_eq!(r.violations.len(), 1);
        assert_eq!(r.violations[0].items, ["Footprint R1", "Footprint C1"]);
        assert_eq!(r.violations[0].at[1], (1.7, 2.0));
        assert_eq!(r.unconnected, 2);
        assert_eq!(r.parity[0].kind, "missing_footprint");
    }

    /// A kicad-cli stand-in (a shell script) that writes the DRC report and saves the board, or writes the report only:
    /// the board it saved is read back, and an unsaved board is an error, never the board KiCad was given.
    #[test]
    fn a_board_the_drc_did_not_save_is_no_refill() {
        let tools = Workspace::new("fake-kicad").unwrap();
        let script = |name: &str, body: &str| {
            tools.write(name, format!("#!/bin/sh\n{body}").as_bytes()).unwrap();
            let p = tools.path().join(name);
            std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            KicadCli { path: p, timeout: Duration::from_secs(10) }
        };
        let saves = script("saves", "echo '{}' > drc.json\nfor a; do last=$a; done\nprintf '(kicad_pcb refilled)' > \"$last\"\n");
        let keeps = script("keeps", "echo '{}' > drc.json\n");
        for (cli, saved) in [(&saves, true), (&keeps, false)] {
            let ws = Workspace::new("drc").unwrap();
            ws.write("b.kicad_pcb", b"(kicad_pcb given)").unwrap();
            assert_eq!(cli.drc_in(&ws, "b.kicad_pcb").unwrap().bytes, b"{}\n");
            match cli.saved_board(&ws, "b.kicad_pcb") {
                Ok(b) => assert!(saved && b == b"(kicad_pcb refilled)"),
                Err(f) => assert!(!saved && f.code == "ext.failed" && f.message.contains("did not save"), "{f:?}"),
            }
        }
    }

    #[test]
    fn a_run_is_bounded_by_its_timeout_and_its_directory_is_removed() {
        let sh = Path::new("/bin/sh");
        if !sh.is_file() {
            return;
        }
        let err = run("sh", sh, &["-c", "sleep 5"], &[], &[], Duration::from_millis(200)).err().unwrap();
        assert_eq!(err.code, "ext.timeout");
        let out = run(
            "sh",
            sh,
            &["-c", "cat in.txt > out.txt; echo $HOME"],
            &[Input { name: "in.txt", bytes: b"x" }],
            &["out.txt"],
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(out.files["out.txt"], b"x");
        let home = PathBuf::from(out.stdout.trim());
        assert!(home.ends_with(".home"), "the environment is cleared and HOME is the run's own");
        assert!(!home.exists(), "the run directory is removed");
    }
}

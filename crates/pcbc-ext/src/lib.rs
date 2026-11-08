//! The one place pcbc runs another program (docs/rust-architecture.md §7). Each tool is a `Runner`; every run is in a
//! fresh directory under the system's temporary directory, with a cleared environment (the tool's own configuration
//! home is that directory too, so a user's KiCad libraries or settings never change a result), a timeout, and its
//! inputs copied in. A tool found on no path is a fact, never a silent skip. The version of every tool a stage ran is
//! recorded in its stamp (`ToolVersion`).
//!
//! Step 3 brings `kicad-cli` for the schematic: the netlist KiCad reads from a sheet, its ERC, and its SVG drawing.

use pcbc_model::Fact;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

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

static RUNS: AtomicU64 = AtomicU64::new(0);

/// A fresh directory for one run; removed when dropped.
struct RunDir(PathBuf);

impl RunDir {
    fn new(tool: &str) -> std::io::Result<RunDir> {
        let n = RUNS.fetch_add(1, Ordering::SeqCst);
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pcbc-{tool}-{}-{n}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(RunDir(dir))
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn failed(tool: &str, what: String) -> Box<Fact> {
    Box::new(Fact::error("ext.failed", format!("{tool}: {what}")))
}

/// Run `program args` in a fresh directory holding `inputs`, with a cleared environment and `timeout`; collect the
/// files named in `outputs` (relative to the run directory; a directory name collects its files).
fn run(
    tool: &str,
    program: &Path,
    args: &[&str],
    inputs: &[Input<'_>],
    outputs: &[&str],
    timeout: Duration,
) -> Result<Outcome, Box<Fact>> {
    let dir = RunDir::new(tool).map_err(|e| failed(tool, format!("no run directory: {e}")))?;
    for i in inputs {
        let p = dir.0.join(i.name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| failed(tool, format!("{}: {e}", i.name)))?;
        }
        std::fs::write(&p, i.bytes).map_err(|e| failed(tool, format!("{}: {e}", i.name)))?;
    }
    let home = dir.0.join(".home");
    std::fs::create_dir_all(&home).map_err(|e| failed(tool, format!("home: {e}")))?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(&dir.0)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("KICAD_CONFIG_HOME", home.join("kicad"))
        .env("TMPDIR", &dir.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(tool, format!("{} did not start: {e}", program.display())))?;
    let start = Instant::now();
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
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(failed(tool, format!("waiting: {e}"))),
        }
    };
    let out = child.wait_with_output().map_err(|e| failed(tool, format!("output: {e}")))?;
    let mut files = BTreeMap::new();
    for name in outputs {
        let p = dir.0.join(name);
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
        } else if let Ok(bytes) = std::fs::read(&p) {
            files.insert((*name).to_string(), bytes);
        }
    }
    Ok(Outcome {
        status: status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        files,
    })
}

/// A program on `PATH` (the caller's), by name.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

/// `kicad-cli`: found at `PCBC_KICAD_CLI`, else on `PATH`.
pub struct KicadCli {
    pub path: PathBuf,
    pub timeout: Duration,
}

/// A net as KiCad reads it from a sheet: its name and its `(reference, pin)` nodes.
pub type Netlist = BTreeMap<String, BTreeSet<(String, String)>>;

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
        if !path.is_file() {
            return Err(Box::new(Fact::warning(
                "ext.missing",
                format!(
                    "kicad-cli: {} is not a file: the sheet's netlist, ERC and drawing are not checked",
                    path.display()
                ),
            )));
        }
        Ok(KicadCli { path, timeout: Duration::from_secs(120) })
    }

    fn sheet_run(&self, sheet: &SheetFiles<'_>, args: &[&str], outputs: &[&str]) -> Result<Outcome, Box<Fact>> {
        run(self.id(), &self.path, args, &sheet.files, outputs, self.timeout)
    }

    /// The netlist KiCad reads from the sheet: net name (a root-sheet label's leading `/` dropped) → nodes. Power
    /// and flag symbols (`#…` references) are not nodes.
    pub fn sch_netlist(&self, sheet: &SheetFiles<'_>) -> Result<Netlist, Box<Fact>> {
        let out = self.sheet_run(
            sheet,
            &["sch", "export", "netlist", "--format", "kicadsexpr", "-o", "netlist.net", sheet.sheet],
            &["netlist.net"],
        )?;
        let text = out
            .files
            .get("netlist.net")
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .ok_or_else(|| failed(self.id(), format!("sch export netlist wrote nothing: {}", out.stderr.trim())))?;
        parse_netlist(&text).map_err(|e| failed(self.id(), format!("netlist: {e}")))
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

impl Runner for KicadCli {
    fn id(&self) -> &'static str {
        "kicad-cli"
    }

    fn version(&self) -> Result<ToolVersion, Box<Fact>> {
        let out = run(self.id(), &self.path, &["version"], &[], &[], self.timeout)?;
        let v = out.stdout.trim().to_string();
        if out.status != Some(0) || v.is_empty() {
            return Err(failed(self.id(), format!("version: {}", out.stderr.trim())));
        }
        Ok(ToolVersion { tool: self.id().into(), version: v, path: self.path.display().to_string() })
    }
}

/// `(export … (nets (net (code) (name) (node (ref) (pin) …) …)))` → net name → nodes.
pub fn parse_netlist(text: &str) -> Result<Netlist, String> {
    let tree = pcbc_kicad::parse(text).map_err(|e| e.to_string())?;
    let nets = tree.child("nets").ok_or("no (nets …)")?;
    let mut out = Netlist::new();
    for net in nets.children("net") {
        let name = net.child("name").and_then(|n| n.arg(0)).unwrap_or_default();
        let name = name.strip_prefix('/').unwrap_or(name).to_string();
        let nodes: BTreeSet<(String, String)> = net
            .children("node")
            .filter_map(|nd| {
                let r = nd.child("ref")?.arg(0)?.to_string();
                let p = nd.child("pin")?.arg(0)?.to_string();
                (!r.starts_with('#')).then_some((r, p))
            })
            .collect();
        if !nodes.is_empty() {
            out.insert(name, nodes);
        }
    }
    Ok(out)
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

    #[test]
    fn a_netlist_reads_nets_and_drops_power_symbols() {
        let text = r##"(export (version "E") (nets
            (net (code "1") (name "/EN") (class "Default") (node (ref "R1") (pin "2") (pintype "passive")) (node (ref "U1") (pin "3")))
            (net (code "2") (name "GND") (node (ref "#PWR01") (pin "1")) (node (ref "C1") (pin "2")))
            (net (code "3") (name "unconnected-(U1-NC-Pad4)") (node (ref "U1") (pin "4")))))"##;
        let n = parse_netlist(text).unwrap();
        assert_eq!(n["EN"].len(), 2);
        assert_eq!(n["GND"], BTreeSet::from([("C1".to_string(), "2".to_string())]));
        assert!(n.contains_key("unconnected-(U1-NC-Pad4)"));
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

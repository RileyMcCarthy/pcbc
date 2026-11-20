//! A project's circuit (docs/rust-architecture.md §32.6): KiCad's own netlist export of its sheets, read by
//! `pcbc_kicad::circuit::of_export`, and cached under `<project>/.pcbc/` so a command after the first pays nothing until
//! the sheets change.
//!
//! **The export** runs as the arbiter runs KiCad (§25.9): in a fresh `Workspace` holding only the project file and the
//! sheets, with the environment cleared and KiCad's configuration home inside the workspace. So the export reads those
//! files and no other, and no user library or setting reaches the circuit. KiCad's sheets embed their symbols, so the
//! export needs no library.
//!
//! **The cache** is `<project>/.pcbc/circuit.net`: the export as KiCad wrote it, after one line holding its key. The
//! key is the sha-256 of the project file's and every sheet's name and sha-256, and of the kicad-cli it ran: its
//! canonical path, size, modification and status-change times, which any reinstall changes. The version that binary
//! reports is the export's own (`(tool "Eeschema …")`), recorded in the circuit. Any change to any of those files or
//! to KiCad is another key, so a stale circuit cannot be read; a board edit changes no key.

use crate::{run_in, unpinned, KicadCli, Workspace};
use pcbc_kicad::circuit::{of_export, Circuit};
use pcbc_kicad::files::KicadProject;
use pcbc_model::{sha256, Fact};
use std::path::{Path, PathBuf};

/// The cache file, relative to the project's directory.
pub const CACHE: &str = ".pcbc/circuit.net";

/// The first line of a cache file: this prefix and the key.
const KEY_LINE: &str = "; pcbc circuit ";

/// A circuit and whether it came from the cache.
#[derive(Debug)]
pub struct Read {
    pub circuit: Circuit,
    pub cached: bool,
}

/// kicad-cli, for the circuit: none is `sch.no_kicad`, an error, since the circuit is KiCad's export.
pub fn kicad() -> Result<KicadCli, Box<Fact>> {
    KicadCli::find().map_err(|f| {
        Box::new(Fact::error("sch.no_kicad", format!("{}: the circuit is KiCad's netlist export of the sheets, and it is not read", f.message)))
    })
}

fn failed(what: String) -> Box<Fact> {
    Box::new(Fact::error("sch.export_failed", what))
}

/// What the cache key holds, as text: the kicad-cli binary's identity, then each file the export reads.
fn key_text(project: &KicadProject, cli: &Path) -> Result<String, Box<Fact>> {
    use std::os::unix::fs::MetadataExt;
    let real = cli.canonicalize().map_err(|e| Box::new(Fact::error("sch.no_kicad", format!("kicad-cli at {}: {e}", cli.display()))))?;
    let m = std::fs::metadata(&real).map_err(|e| Box::new(Fact::error("sch.no_kicad", format!("kicad-cli at {}: {e}", real.display()))))?;
    let mut text = format!("kicad-cli {} {} {}.{} {}.{}\n", real.display(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec());
    for f in std::iter::once(&project.pro).chain(project.sheet_files()) {
        text.push_str(&format!("{} {}\n", f.name, f.sha));
    }
    Ok(text)
}

/// The project's circuit: from the cache when its key is the project's and KiCad's now, else exported by `cli` and
/// cached. An export that fails is `sch.export_failed`, carrying KiCad's own message.
pub fn read(project: &KicadProject, cli: &KicadCli) -> Result<Read, Box<Fact>> {
    let key = sha256(key_text(project, &cli.path)?.as_bytes());
    let cache = project.dir.join(CACHE);
    let (text, cached) = match cached(&cache, &key) {
        Some(text) => (text, true),
        None => (export(project, cli)?, false),
    };
    let netlist = pcbc_kicad::netlist::read(&text).map_err(|e| failed(format!("KiCad's netlist export of {} does not read: {e}", project.sch.name)))?;
    let mut circuit = of_export(&netlist);
    if let Some(f) = unpinned(&circuit.kicad) {
        circuit.facts.push(f);
    }
    if !cached {
        if let Err(e) = store(&cache, &key, &text) {
            circuit.facts.push(Fact::warning("sch.not_cached", format!("the circuit was exported but not cached in {}: {e}; the next command exports it again", cache.display())));
        }
    }
    Ok(Read { circuit, cached })
}

/// The cached export, when the cache holds one under `key`.
fn cached(cache: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(cache).ok()?;
    let (first, rest) = text.split_once('\n')?;
    (first.strip_prefix(KEY_LINE)? == key).then(|| rest.to_string())
}

/// The cache written whole: a file beside it, then renamed over it, so a reader never sees half of one.
fn store(cache: &Path, key: &str, text: &str) -> std::io::Result<()> {
    let dir = cache.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let part: PathBuf = dir.join(format!("circuit.net.{}", std::process::id()));
    std::fs::write(&part, format!("{KEY_LINE}{key}\n{text}"))?;
    std::fs::rename(&part, cache)
}

/// KiCad's netlist export of the project's sheets, run in a workspace holding only the project file and the sheets.
fn export(project: &KicadProject, cli: &KicadCli) -> Result<String, Box<Fact>> {
    let ws = Workspace::new("circuit").map_err(|e| failed(format!("no run directory for the export: {e}")))?;
    for f in std::iter::once(&project.pro).chain(project.sheet_files()) {
        ws.write(&f.name, &f.bytes).map_err(|e| failed(format!("{}: {e}", f.name)))?;
    }
    const OUT: &str = "circuit.export.net";
    let call = run_in(&ws, "kicad-cli", &cli.path, &["sch", "export", "netlist", "--format", "kicadsexpr", "-o", OUT, &project.sch.name], cli.timeout)?;
    let said = format!("{} {}", call.stdout.trim(), call.stderr.trim()).trim().to_string();
    match (call.status, ws.read(OUT)) {
        (Some(0), Some(bytes)) => String::from_utf8(bytes).map_err(|e| failed(format!("KiCad's netlist export of {} is not UTF-8: {e}", project.sch.name))),
        (status, _) => Err(failed(format!(
            "kicad-cli sch export netlist {} failed (exit {}): {}",
            project.sch.name,
            status.map_or("by signal".to_string(), |s| s.to_string()),
            if said.is_empty() { "it said nothing" } else { &said }
        ))),
    }
}

#[cfg(test)]
mod tests {
    /// No kicad-cli is `sch.no_kicad`, an error: the circuit is KiCad's export. (No other test of this crate's unit
    /// tests finds kicad-cli, so setting `PCBC_KICAD_CLI` here races with none.)
    #[test]
    fn no_kicad_is_an_error() {
        std::env::set_var("PCBC_KICAD_CLI", "/nonexistent/kicad-cli");
        let f = super::kicad().err().unwrap();
        std::env::remove_var("PCBC_KICAD_CLI");
        assert_eq!((f.code.as_str(), f.is_error()), ("sch.no_kicad", true));
    }
}

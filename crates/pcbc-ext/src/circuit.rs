//! A project's circuit (docs/rust-architecture.md §32.6): KiCad's own netlist export of its sheets, read by
//! `pcbc_kicad::circuit::of_export`, and cached under `<project>/.pcbc/` so a command after the first pays nothing until
//! the sheets change.
//!
//! **The export** runs as the arbiter runs KiCad (§25.9): in a fresh `Workspace` holding only the project file and the
//! sheets, with the environment cleared and KiCad's configuration home inside the workspace. So the export reads those
//! files and no other, and no user library or setting reaches the circuit. KiCad's sheets embed their symbols, so the
//! export needs no library. What KiCad says while it exports is kept with the export, and is `sch.kicad_said` whenever
//! the circuit is read.
//!
//! **The cache** is `<project>/.pcbc/circuit.net`: one line holding its key and the sha-256 of the rest, then what
//! KiCad said (each line after `; `), then the export as KiCad wrote it. The key is the sha-256 of the project file's
//! and every sheet's name and sha-256, and of KiCad's identity: the canonical path, size, modification and
//! status-change times of the kicad-cli launcher and of Eeschema's kiface beside it, which any install changes. The
//! version KiCad reports is the export's own (`(tool "Eeschema …")`), recorded in the circuit. Any change to any of
//! those files or to KiCad is another key, so a stale circuit is never read; a board edit changes no key. A cache
//! whose rest is not what its digest says is no cache: it is exported again.
//!
//! The cache is the editor's state: `check`, `compile`, `spec` and a verify with no arbiter read it. The arbiter never
//! does; verify makes its circuit of the arbiter's own export (`export`, in the arbiter's run, §32.8).

use crate::{run_in, unpinned, Input, KicadCli, SheetFiles, Workspace};
use pcbc_kicad::circuit::{of_export, Circuit};
use pcbc_kicad::files::KicadProject;
use pcbc_model::{sha256, Fact};
use std::path::{Path, PathBuf};

/// The cache file, relative to the project's directory.
pub const CACHE: &str = ".pcbc/circuit.net";

/// The first line of a cache file: this prefix, the key and the digest of the rest.
const HEAD: &str = "; pcbc circuit ";

/// The prefix of each line of what KiCad said, in a cache file.
const SAID: &str = "; ";

/// Eeschema's kiface relative to the kicad-cli launcher, in KiCad's macOS bundle and in a Unix install prefix: the
/// code that joins pins and names nets, which an update may replace without the launcher.
const KIFACES: [&str; 2] = ["../PlugIns/_eeschema.kiface", "../lib/kicad/plugins/_eeschema.kiface"];

/// A circuit and whether it came from the cache.
#[derive(Debug)]
pub struct Read {
    pub circuit: Circuit,
    pub cached: bool,
}

/// What KiCad's netlist export left: the export, and what KiCad said on its output streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub text: String,
    pub said: String,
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

/// A file's identity, as the key holds it: its canonical path, size and modification and status-change times.
fn identity(path: &Path) -> std::io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let real = path.canonicalize()?;
    let m = std::fs::metadata(&real)?;
    Ok(format!("{} {} {}.{} {}.{}", real.display(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()))
}

/// What the cache key holds, as text: KiCad's identity (the launcher and each kiface beside it), then each file the
/// export reads.
fn key_text(project: &KicadProject, cli: &Path) -> Result<String, Box<Fact>> {
    let no_kicad = |e: std::io::Error| Box::new(Fact::error("sch.no_kicad", format!("kicad-cli at {}: {e}", cli.display())));
    let launcher = cli.canonicalize().map_err(no_kicad)?;
    let mut text = format!("kicad-cli {}\n", identity(&launcher).map_err(no_kicad)?);
    for kiface in KIFACES.iter().filter_map(|k| Some(launcher.parent()?.join(k))) {
        if let Ok(id) = identity(&kiface) {
            text.push_str(&format!("kiface {id}\n"));
        }
    }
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
    let (exported, cached) = match cached(&cache, &key) {
        Some(e) => (e, true),
        None => {
            let files = std::iter::once(&project.pro).chain(project.sheet_files()).map(|f| Input { name: &f.name, bytes: &f.bytes }).collect();
            (export(cli, &SheetFiles { sheet: &project.sch.name, files })?, false)
        }
    };
    let mut circuit = of(&exported, &project.sch.name)?;
    if !cached {
        if let Err(e) = store(&project.dir, &key, &exported) {
            circuit.facts.push(Fact::warning("sch.not_cached", format!("the circuit was exported but not cached in {}: {e}; the next command exports it again", cache.display())));
        }
    }
    Ok(Read { circuit, cached })
}

/// The circuit of an export of the root sheet `sheet`: read by `of_export`, with what KiCad said while exporting
/// (`sch.kicad_said`) and a KiCad other than the pin (`ext.unpinned`) among its facts. An export that does not read is
/// `sch.export_failed`.
pub fn of(exported: &Export, sheet: &str) -> Result<Circuit, Box<Fact>> {
    let netlist = pcbc_kicad::netlist::read(&exported.text).map_err(|e| failed(format!("KiCad's netlist export of {sheet} does not read: {e}")))?;
    let mut circuit = of_export(&netlist);
    if !exported.said.is_empty() {
        circuit.facts.push(
            Fact::warning("sch.kicad_said", format!("KiCad's netlist export of {sheet} succeeded and said: {}", exported.said)).items([exported.said.clone()]),
        );
    }
    if let Some(f) = unpinned(&circuit.kicad) {
        circuit.facts.push(f);
    }
    Ok(circuit)
}

/// The cached export, when the cache holds one under `key` and its rest is what its digest says.
fn cached(cache: &Path, key: &str) -> Option<Export> {
    let file = std::fs::read_to_string(cache).ok()?;
    let (head, rest) = file.split_once('\n')?;
    let (k, digest) = head.strip_prefix(HEAD)?.split_once(' ')?;
    if k != key || sha256(rest.as_bytes()) != digest {
        return None;
    }
    let mut said = Vec::new();
    let mut text = rest;
    while let Some(line) = text.strip_prefix(SAID) {
        let (l, after) = line.split_once('\n')?;
        said.push(l);
        text = after;
    }
    Some(Export { text: text.to_string(), said: said.join("\n") })
}

/// The cache written whole: a file beside it, then renamed over it, so a reader never sees half of one.
fn store(project: &Path, key: &str, export: &Export) -> std::io::Result<()> {
    let dir = crate::record::own_dir(project)?;
    let cache = project.join(CACHE);
    let mut rest: String = export.said.lines().map(|l| format!("{SAID}{l}\n")).collect();
    rest.push_str(&export.text);
    let part: PathBuf = dir.join(format!("circuit.net.{}", std::process::id()));
    std::fs::write(&part, format!("{HEAD}{key} {}\n{rest}", sha256(rest.as_bytes())))?;
    std::fs::rename(&part, &cache)
}

/// KiCad's netlist export (`kicad-cli sch export netlist --format kicadsexpr`) of `sheet.sheet`, run in a fresh
/// workspace holding `sheet.files` alone: the one place pcbc asks KiCad for a circuit. An export that fails, or writes
/// nothing, is `sch.export_failed`, carrying KiCad's exit status and what it said.
pub fn export(cli: &KicadCli, sheet: &SheetFiles<'_>) -> Result<Export, Box<Fact>> {
    const OUT: &str = "circuit.export.net";
    let name = sheet.sheet;
    let ws = Workspace::new("circuit").map_err(|e| failed(format!("no run directory for the export: {e}")))?;
    for f in &sheet.files {
        ws.write(f.name, f.bytes).map_err(|e| failed(format!("{}: {e}", f.name)))?;
    }
    let call = run_in(&ws, "kicad-cli", &cli.path, &["sch", "export", "netlist", "--format", "kicadsexpr", "-o", OUT, name], cli.timeout)?;
    let said = [call.stdout.trim(), call.stderr.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    match (call.status, ws.read(OUT)) {
        (Some(0), Some(bytes)) => {
            let text = String::from_utf8(bytes).map_err(|e| failed(format!("KiCad's netlist export of {name} is not UTF-8: {e}")))?;
            Ok(Export { text, said })
        }
        (status, _) => Err(failed(format!(
            "kicad-cli sch export netlist {name} failed (exit {}): {}",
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

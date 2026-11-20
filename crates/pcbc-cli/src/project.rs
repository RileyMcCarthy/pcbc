//! The commands on a KiCad project and its physics file (docs/rust-architecture.md §32.4, §32.5, §32.9, §32.10): `spec
//! init` writes the first physics file from the sheet, `spec record` rewrites its record, `check` holds the project to
//! it, and `compile` derives its numbers and writes its rules. Each takes the project (a directory holding one
//! `.kicad_pro`, or the `.kicad_pro`); only `compile --write-rules` reads a board (the canary's footprint). The
//! physics file is `<stem>.physics.star` beside the project file unless `--physics` names another, and the part library
//! is the `components/` beside the physics file. The circuit is KiCad's export of the sheets (`pcbc_ext::circuit`);
//! one the export gives with an error is no circuit to accept, so neither `spec` command writes a record of it.

use crate::{print_facts, print_json, print_verdicts, BUILD, VERSION};
use pcbc_check::init::{Fab, Init};
use pcbc_ext::project::KicadProject;
use pcbc_kicad::circuit::Circuit;
use pcbc_model::{Fact, Severity, Stamp};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The version of `pcbc check <project> --json`'s shape (board.star's check stays `pcbc.check/1` until M8).
const CHECK_SCHEMA: &str = "pcbc.check/2";
/// The version of `pcbc spec init --json` and `pcbc spec record --json`.
pub(crate) const SPEC_SCHEMA: &str = "pcbc.spec/1";
/// The version of `pcbc compile <project> --json`'s shape: check's document (`pcbc.check/2`) plus `compiled`, and
/// `written` with `--write-rules`.
const COMPILE_SCHEMA: &str = "pcbc.compile/2";

/// A project as a command reads it: its files, the physics file's path, and the facts the walk gave.
pub(crate) struct Opened {
    pub(crate) project: KicadProject,
    pub(crate) physics: PathBuf,
    pub(crate) facts: Vec<Fact>,
}

/// The project at `at` and its physics file: `physics` when named, else `<stem>.physics.star` beside the project file.
pub(crate) fn open(at: &Path, physics: Option<&Path>) -> Result<Opened, Vec<Fact>> {
    let (project, facts) = pcbc_ext::project::read(at)?;
    let physics = match physics {
        Some(p) => p.to_path_buf(),
        None => project.dir.join(format!("{}.physics.star", project.stem)),
    };
    Ok(Opened { project, physics, facts })
}

/// The project's circuit: KiCad's export of its sheets, from the cache while it holds.
pub(crate) fn circuit(project: &KicadProject) -> Result<pcbc_ext::circuit::Read, Box<Fact>> {
    let cli = pcbc_ext::circuit::kicad()?;
    pcbc_ext::circuit::read(project, &cli)
}

/// The part library beside the physics file.
pub(crate) fn library(physics: &Path) -> pcbc_model::Library {
    pcbc_lang::load_library(physics.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")))
}

fn errors(facts: &[Fact]) -> usize {
    facts.iter().filter(|f| f.is_error()).count()
}

pub(crate) fn exit(facts: &[Fact]) -> ExitCode {
    if errors(facts) == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// A command that stopped on the facts it gives, in its shape.
pub(crate) fn stopped(schema: &str, command: &str, facts: Vec<Fact>, json: bool) -> ExitCode {
    let mut facts = facts;
    pcbc_check::sort_facts(&mut facts);
    if json {
        print_json(&serde_json::json!({ "schema": schema, "command": command, "ok": false, "summary": crate::summary(&facts), "facts": facts }));
    } else {
        print_facts(&facts);
        crate::tail(false, &facts, None);
    }
    exit(&facts)
}

/// `--fab NAME | FILE:SYMBOL` as the profile `Board(fab=)` names: a NAME is a fab profile of pcbc's standard library;
/// `FILE:SYMBOL` loads SYMBOL from FILE as written. None is GAP. Err is the usage error: a NAME the library lacks, or a
/// FILE:SYMBOL that is no file and name, since init writes SYMBOL as code.
fn fab_of(arg: Option<&str>) -> Result<Fab, String> {
    let Some(arg) = arg else { return Ok(Fab::Gap) };
    if let Some((file, symbol)) = arg.rsplit_once(':') {
        if file.is_empty() || !loadable_name(symbol) {
            return Err(format!(
                "--fab FILE:SYMBOL: {arg:?} is no file and name: SYMBOL is the name the file binds the profile to (a letter or _, then letters, digits or _; no Starlark keyword)"
            ));
        }
        return Ok(Fab::Profile { file: file.to_string(), symbol: symbol.to_string() });
    }
    let mut profiles = Vec::new();
    for f in pcbc_lang::stdlib_exports() {
        for e in f["exports"].as_array().into_iter().flatten().filter(|e| e["type"] == "Fab") {
            let (path, name) = (f["path"].as_str().unwrap_or(""), e["name"].as_str().unwrap_or(""));
            if name == arg {
                return Ok(Fab::Profile { file: path.to_string(), symbol: name.to_string() });
            }
            profiles.push(name.to_string());
        }
    }
    Err(format!(
        "--fab {arg:?} is no fab profile of pcbc's standard library (it has {}); name one, or FILE:SYMBOL for a profile of your own",
        profiles.join(", ")
    ))
}

/// Whether `name` is a name a physics file can `load` and then use: an identifier, and one Starlark's parser reads as
/// a name where a value stands (so no keyword).
fn loadable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && pcbc_lang::edit::calls("--fab", &format!("Board(fab = {name})\n"), "Board").is_ok()
}

/// The physics file written whole: a file beside it, then linked (`new`: never over a file that exists, which is
/// `spec.exists`) or renamed over it, so no reader sees half of one.
pub(crate) fn write_physics(path: &Path, text: &str, new: bool) -> Result<(), Box<Fact>> {
    let shown = path.display();
    let not_written = |e: std::io::Error| Box::new(Fact::error("stage.write", format!("{shown} is not written: {e}")));
    let part = path.with_extension(format!("star.{}", std::process::id()));
    let put = std::fs::write(&part, text).and_then(|()| if new { std::fs::hard_link(&part, path) } else { std::fs::rename(&part, path) });
    let _ = std::fs::remove_file(&part);
    put.map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { exists(path) } else { not_written(e) })
}

fn exists(path: &Path) -> Box<Fact> {
    Box::new(
        Fact::error(
            "spec.exists",
            format!("{} exists: spec init writes a project's first physics file and never overwrites one; `pcbc spec record` rewrites its record", path.display()),
        )
        .items([path.display().to_string()]),
    )
}

/// `pcbc spec init`: the first physics file, from the circuit and the part library (§32.4). Each net's classification
/// and its evidence is printed, never written into the file. A circuit with an error stops it, nothing written.
pub fn spec_init(at: &Path, physics: Option<&Path>, fab: Option<&str>, json: bool) -> ExitCode {
    let fab = match fab_of(fab) {
        Ok(f) => f,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    let opened = match open(at, physics) {
        Ok(o) => o,
        Err(facts) => return stopped(SPEC_SCHEMA, "init", facts, json),
    };
    let mut facts = opened.facts.clone();
    if opened.physics.exists() {
        facts.push(*exists(&opened.physics));
        return stopped(SPEC_SCHEMA, "init", facts, json);
    }
    let read = match circuit(&opened.project) {
        Ok(r) => r,
        Err(f) => {
            facts.push(*f);
            return stopped(SPEC_SCHEMA, "init", facts, json);
        }
    };
    facts.extend(read.circuit.facts.iter().cloned());
    if errors(&read.circuit.facts) > 0 {
        return stopped(SPEC_SCHEMA, "init", facts, json);
    }
    let library = library(&opened.physics);
    facts.extend(library.facts.iter().cloned());
    let Init { text, nets } = pcbc_check::init::init(&read.circuit, &library, &fab);
    let written = match write_physics(&opened.physics, &text, true) {
        Ok(()) => true,
        Err(f) => {
            facts.push(*f);
            false
        }
    };
    pcbc_check::sort_facts(&mut facts);
    let ok = errors(&facts) == 0;
    if json {
        print_json(&serde_json::json!({
            "schema": SPEC_SCHEMA,
            "command": "init",
            "ok": ok,
            "project": opened.project.dir.display().to_string(),
            "physics": opened.physics.display().to_string(),
            "written": written,
            "nets": nets,
            "summary": crate::summary(&facts),
            "facts": facts,
        }));
    } else {
        print_facts(&facts);
        for c in &nets {
            println!("{}: {}", c.net, c.evidence());
        }
        if written {
            println!("wrote {}", opened.physics.display());
        }
        crate::tail(ok, &facts, None);
    }
    exit(&facts)
}

/// `pcbc spec record`: the physics file's `Netlist(…)` rewritten from the sheet, or appended when it has none; every
/// other byte kept (§32.5). The differences the new record absorbs are printed: they are what the sheet changed since
/// the record was last written. A circuit with an error stops it, the file as it was.
pub fn spec_record(at: &Path, physics: Option<&Path>, json: bool) -> ExitCode {
    let opened = match open(at, physics) {
        Ok(o) => o,
        Err(facts) => return stopped(SPEC_SCHEMA, "record", facts, json),
    };
    let mut facts = opened.facts.clone();
    let name = opened.physics.display().to_string();
    let text = match std::fs::read_to_string(&opened.physics) {
        Ok(t) => t,
        Err(e) => {
            facts.push(Fact::error("load.read", format!("{name}: {e}; `pcbc spec init` writes a project's first physics file")));
            return stopped(SPEC_SCHEMA, "record", facts, json);
        }
    };
    let read = match circuit(&opened.project) {
        Ok(r) => r,
        Err(f) => {
            facts.push(*f);
            return stopped(SPEC_SCHEMA, "record", facts, json);
        }
    };
    facts.extend(read.circuit.facts.iter().cloned());
    if errors(&read.circuit.facts) > 0 {
        return stopped(SPEC_SCHEMA, "record", facts, json);
    }
    let record = pcbc_check::record::text(&pcbc_check::record::of(&read.circuit));
    let (new, put) = match pcbc_lang::edit::put_call(&name, &text, "Netlist", &record) {
        Ok(x) => x,
        Err(pcbc_lang::edit::PutError::Syntax(m)) => {
            facts.push(Fact::error("load.syntax", format!("{m}: the record is found by Starlark's parser, so a file that does not parse is not rewritten")));
            return stopped(SPEC_SCHEMA, "record", facts, json);
        }
        Err(pcbc_lang::edit::PutError::Twice(lines)) => {
            let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
            facts.push(Fact::error(
                "load.eval",
                format!("{name}: Netlist() stands at the top level on lines {}: the record is stated once, so which to rewrite is not spec record's to choose", lines.join(" and ")),
            ));
            return stopped(SPEC_SCHEMA, "record", facts, json);
        }
    };
    let absorbed = absorbed(&opened.physics, &read.circuit);
    let changed = new != text;
    let written = changed
        && match write_physics(&opened.physics, &new, false) {
            Ok(()) => true,
            Err(f) => {
                facts.push(*f);
                false
            }
        };
    pcbc_check::sort_facts(&mut facts);
    let ok = errors(&facts) == 0;
    let how = match (&put, changed, written) {
        (_, false, _) => "the record is the sheet's already".to_string(),
        (_, true, false) => format!("{name} is not rewritten"),
        (pcbc_lang::edit::Put::Replaced { line }, true, true) => format!("rewrote the record at {name}:{line}"),
        (pcbc_lang::edit::Put::Appended, true, true) => format!("appended the record to {name}"),
    };
    if json {
        print_json(&serde_json::json!({
            "schema": SPEC_SCHEMA,
            "command": "record",
            "ok": ok,
            "project": opened.project.dir.display().to_string(),
            "physics": name,
            "written": written,
            "put": match put { pcbc_lang::edit::Put::Replaced { .. } => "replaced", pcbc_lang::edit::Put::Appended => "appended" },
            "absorbed": absorbed,
            "summary": crate::summary(&facts),
            "facts": facts,
        }));
    } else {
        print_facts(&facts);
        match &absorbed {
            Some(a) => a.iter().for_each(|f| println!("absorbed: {}", f.message)),
            None => println!("absorbed: not known: the file stops before its record"),
        }
        println!("{how}");
        crate::tail(ok, &facts, None);
    }
    exit(&facts)
}

/// What a new record absorbs: the old record's differences from the sheet, each a drift fact (`spec.no_record` when
/// there was none). None when the file stops loading before its record is read, so the old record is not known.
fn absorbed(physics: &Path, circuit: &Circuit) -> Option<Vec<Fact>> {
    let old = pcbc_lang::load_physics(physics);
    if old.stopped && old.record.is_none() {
        return None;
    }
    Some(pcbc_check::record::compare(&old, circuit))
}

/// `pcbc check <project>`: the circuit, the physics file and the part library, assembled and checked (§32.4).
pub fn check(at: &Path, physics: Option<&Path>, json: bool) -> ExitCode {
    let opened = match open(at, physics) {
        Ok(o) => o,
        Err(facts) => return stopped(CHECK_SCHEMA, "check", facts, json),
    };
    let read = match circuit(&opened.project) {
        Ok(r) => r,
        Err(f) => {
            let mut facts = opened.facts.clone();
            facts.push(*f);
            return stopped(CHECK_SCHEMA, "check", facts, json);
        }
    };
    let loaded = pcbc_lang::load_physics(&opened.physics);
    let library = library(&opened.physics);
    let (design, mut report) = pcbc_check::check_project(&read.circuit, &loaded, &library);
    report.facts.extend(opened.facts.iter().cloned());
    pcbc_check::sort_facts(&mut report.facts);
    let count = |s: Severity| report.facts.iter().filter(|f| f.severity == s).count();
    (report.summary.errors, report.summary.warnings, report.summary.notes) =
        (count(Severity::Error), count(Severity::Warning), count(Severity::Note));
    report.ok = report.summary.errors == 0;
    let project = &opened.project;
    let mut reads: pcbc_model::ReadLog = std::iter::once(&project.pro)
        .chain(project.sheet_files())
        .map(|f| (format!("project/{}", f.name), f.sha.clone()))
        .collect();
    reads.extend(design.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    let stamp = Stamp::new("check", VERSION, BUILD, &reads, BTreeMap::new(), BTreeMap::new())
        .with_tools(BTreeMap::from([("kicad-cli".to_string(), read.circuit.kicad.clone())]));
    let record = pcbc_check::record::status(&loaded, &report.facts);
    if json {
        print_json(&serde_json::json!({
            "schema": CHECK_SCHEMA,
            "ok": report.ok,
            "project": project.dir.display().to_string(),
            "physics": opened.physics.display().to_string(),
            "circuit": {
                "sheets": project.sheet_files().map(|f| serde_json::json!({ "file": f.name, "sha": f.sha })).collect::<Vec<_>>(),
                "parts": read.circuit.parts.len(),
                "nets": read.circuit.nets.len(),
                "record": record,
                "kicad": read.circuit.kicad,
                "cached": read.cached,
            },
            "summary": {
                "entries": report.summary.parts,
                "instances": report.summary.instances,
                "nets": report.summary.nets,
                "requirements": report.summary.requirements,
                "errors": report.summary.errors,
                "warnings": report.summary.warnings,
                "notes": report.summary.notes,
            },
            "facts": report.facts,
            "verdicts": report.verdicts,
            "requirements": design.spec,
            "registrations": report.registrations,
            "stamp": stamp,
        }));
    } else {
        print_facts(&report.facts);
        print_verdicts(&report.verdicts);
        let s = &report.summary;
        println!(
            "{}: {} library entr{}, {} instance(s), {} net(s), {} requirement(s); record {}; {} error(s), {} warning(s), {} note(s); stamp {}",
            if report.ok { "ok" } else { "failed" },
            s.parts,
            if s.parts == 1 { "y" } else { "ies" },
            s.instances,
            s.nets,
            s.requirements,
            record.map_or("not compared (the physics file stops loading)", pcbc_check::record::Status::word),
            s.errors,
            s.warnings,
            s.notes,
            &stamp.sha[..12]
        );
    }
    if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// The circuit's part of a project command's record (§32.8): the sheets read, the counts, the record's state, KiCad's
/// version, and whether the project's cache gave it.
pub(crate) fn circuit_json(project: &KicadProject, read: &pcbc_ext::circuit::Read, record: Option<pcbc_check::record::Status>) -> serde_json::Value {
    serde_json::json!({
        "sheets": project.sheet_files().map(|f| serde_json::json!({ "file": f.name, "sha": f.sha })).collect::<Vec<_>>(),
        "parts": read.circuit.parts.len(),
        "nets": read.circuit.nets.len(),
        "record": record.map(pcbc_check::record::Status::word),
        "kicad": read.circuit.kicad,
        "cached": read.cached,
    })
}

/// `pcbc compile <project>` (§32.9, §34.5): the project checked against its physics file and compiled; with
/// `--write-rules`, pcbc's namespace written into the owner's project (`rules_into`).
pub fn compile(at: &Path, physics: Option<&Path>, write_rules: bool, json: bool) -> ExitCode {
    let opened = match open(at, physics) {
        Ok(o) => o,
        Err(facts) => return stopped(COMPILE_SCHEMA, "compile", facts, json),
    };
    let read = match circuit(&opened.project) {
        Ok(r) => r,
        Err(f) => {
            let mut facts = opened.facts.clone();
            facts.push(*f);
            return stopped(COMPILE_SCHEMA, "compile", facts, json);
        }
    };
    let spec = pcbc_verify::load(&read.circuit, &opened.physics);
    let mut facts = spec.facts.clone();
    facts.extend(opened.facts.iter().cloned());
    let mut wrote = Wrote::default();
    if write_rules {
        match rules_into(&opened.project, &spec) {
            Ok(w) => {
                facts.extend(w.facts.iter().cloned());
                wrote = w;
            }
            Err(f) => facts.push(*f),
        }
    }
    pcbc_check::sort_facts(&mut facts);
    let count = |s: Severity| facts.iter().filter(|f| f.severity == s).count();
    let errors = count(Severity::Error);
    let project = &opened.project;
    let mut reads: pcbc_model::ReadLog = project.reads();
    reads.extend(spec.design.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    let stamp = Stamp::new("compile", VERSION, BUILD, &reads, BTreeMap::new(), BTreeMap::new())
        .with_tools(BTreeMap::from([("kicad-cli".to_string(), read.circuit.kicad.clone())]));
    let record = pcbc_check::record::status(&spec.loaded, &spec.facts);
    let closure = pcbc_check::closure::closure(&spec.loaded, &spec.library);
    let d = &spec.design;
    if json {
        print_json(&serde_json::json!({
            "schema": COMPILE_SCHEMA,
            "ok": errors == 0,
            "project": project.dir.display().to_string(),
            "physics": opened.physics.display().to_string(),
            "closure": closure,
            "circuit": circuit_json(project, &read, record),
            "summary": {
                "entries": d.library.len(),
                "instances": d.instances.len(),
                "nets": d.nets.len(),
                "requirements": d.spec.len(),
                "errors": errors,
                "warnings": count(Severity::Warning),
                "notes": count(Severity::Note),
            },
            "facts": facts,
            "verdicts": spec.verdicts,
            "requirements": d.spec,
            "registrations": spec.registrations,
            "compiled": spec.compiled,
            "canary": wrote.canary,
            "block": wrote.block,
            "rules_outside": wrote.outside,
            "namespace": wrote.namespace,
            "project_writes": wrote.project_writes,
            "written": wrote.paths,
            "stamp": stamp,
        }));
    } else {
        print_facts(&facts);
        print_verdicts(&spec.verdicts);
        if let Some(c) = &spec.compiled {
            crate::print_compiled(c);
        }
        for w in &wrote.project_writes {
            println!("{} {}: {} -> {}", project.pro.name, w.key, shown(&w.old), shown(&w.new));
        }
        for w in &wrote.paths {
            println!("wrote {w}");
        }
        println!(
            "{}: {} error(s), {} warning(s), {} note(s); stamp {}",
            if errors == 0 { "ok" } else { "failed" },
            errors,
            count(Severity::Warning),
            count(Severity::Note),
            &stamp.sha[..12]
        );
    }
    exit(&facts)
}

/// A project value as the text output shows it.
fn shown(v: &Option<serde_json::Value>) -> String {
    v.as_ref().map_or_else(|| "absent".to_string(), |v| v.to_string())
}

/// What `--write-rules` did.
#[derive(Default)]
struct Wrote {
    /// The canary's name: what KiCad prints on every DRC run under these rules.
    canary: Option<String>,
    /// The block's sha (the first 12 hex digits) and its state before the write.
    block: Option<serde_json::Value>,
    /// The names of the owner's rules outside the block.
    outside: Vec<String>,
    /// pcbc's namespace as compiled for the project: what Sync holds KiCad's open project to (§34.5).
    namespace: Option<pcbc_verify::project::Namespace>,
    /// Every write into the `.kicad_pro`, made or (with the project open in KiCad) due.
    project_writes: Vec<pcbc_verify::project::Write>,
    /// The paths written.
    paths: Vec<String>,
    facts: Vec<Fact>,
}

/// Where compile keeps the sha of the block it last wrote, relative to the project's directory.
const RULES_LAST: &str = ".pcbc/rules.last";

/// pcbc's namespace written into the owner's project (§34.5): the `.kicad_dru` block, last in the file and every byte
/// outside it kept, compiled so that it lowers none of his classes and rules (`pcbc_verify::rules::Owner`; a block
/// changed outside pcbc since the last write is `rules.block_changed`, and rewritten; a block with no end line is
/// `rules.block_open`, and the file is not written); the
/// `pcbc:*` classes and patterns, and each fab minimum and DRC severity the project holds laxer, in the `.kicad_pro`,
/// unless KiCad has the project open (`project.open_in_kicad`: its next settings save would revert them); and
/// `.pcbc/compile/limits.md`. Each file is written only when it changes, whole, the one it replaces kept under
/// `.pcbc/compile/prev/`. A physics file that does not load clean with its fab profile compiles no rules
/// (`rules.no_profile`).
fn rules_into(p: &KicadProject, spec: &pcbc_verify::Spec) -> Result<Wrote, Box<Fact>> {
    if spec.design.stopped || spec.design.board.is_none() {
        return Err(Box::new(Fact::error("rules.no_profile", "the physics file does not load clean with a Board() and its fab profile, so no rules are compiled for it")));
    }
    let board = p.board()?;
    let k = pcbc_kicad::pcb::read(&board.text(), &board.name)?;
    let pro_text = String::from_utf8_lossy(&p.pro.bytes).into_owned();
    let (pro, writes, ns) = pcbc_verify::project::namespace(&pro_text, &spec.design, &spec.numbers)
        .map_err(|e| Box::new(Fact::error("kicad.malformed", format!("{}: {e}", p.pro.name))))?;
    let locks = pcbc_ext::project::kicad_locks(&p.dir, &p.stem);
    let write_pro = !writes.is_empty() && locks.is_empty();
    let dru_name = format!("{}.kicad_dru", p.stem);
    let old_dru = p.dru.as_ref().map(|d| String::from_utf8_lossy(&d.bytes).into_owned());
    let owner = pcbc_verify::rules::Owner::of(&pro_text, old_dru.as_deref(), &spec.design);
    let rules = pcbc_verify::rules::compiled(spec, &k, pcbc_verify::rules::RulesFor::Project(&owner));
    let block = pcbc_verify::rules::block(&rules);
    let sha = block[pcbc_verify::rules::BEGIN.len()..pcbc_verify::rules::BEGIN.len() + 12].to_string();
    let last_path = p.dir.join(RULES_LAST);
    let last = match std::fs::read_to_string(&last_path) {
        Ok(s) => Some(s.trim().to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(Box::new(Fact::error("load.read", format!("{}: {e}; without compile's record of its last write a block written back over it cannot be told", last_path.display())))),
    };
    let mut wrote = Wrote { canary: rules.first().map(|r| r.name.clone()), ..Wrote::default() };
    let state = match old_dru.as_deref().map(|t| pcbc_verify::rules::state(t, last.as_deref())) {
        None | Some(pcbc_verify::rules::BlockState::Absent) => "absent",
        Some(pcbc_verify::rules::BlockState::Intact) => "intact",
        Some(pcbc_verify::rules::BlockState::Changed(why)) => {
            wrote.facts.push(Fact::warning("rules.block_changed", format!("{dru_name}'s pcbc block changed outside pcbc: {why}; compile wrote it again")).items([dru_name.clone()]));
            "changed"
        }
        Some(pcbc_verify::rules::BlockState::Open) => {
            wrote.facts.push(
                Fact::error(
                    "rules.block_open",
                    format!(
                        "{dru_name} has a `{}<sha>` line and no `{}` line after it, so where pcbc's block ends is not known; compile left {dru_name} as it is, since writing it would delete every rule of the owner's after the begin line",
                        pcbc_verify::rules::BEGIN,
                        pcbc_verify::rules::END
                    ),
                )
                .items([dru_name.clone()]),
            );
            "open"
        }
    };
    wrote.block = Some(serde_json::json!({ "sha": sha, "was": state }));
    wrote.outside = old_dru.as_deref().map(pcbc_verify::rules::outside).unwrap_or_default();
    let dru = pcbc_verify::rules::into_file(old_dru.as_deref(), &block);
    let limits = pcbc_verify::limits::markdown(spec);
    let mut files: Vec<(&str, &[u8])> = Vec::new();
    if let Some(dru) = dru.as_deref().filter(|d| old_dru.as_deref() != Some(*d)) {
        files.push((dru_name.as_str(), dru.as_bytes()));
    }
    if write_pro {
        files.push((p.pro.name.as_str(), pro.as_bytes()));
    } else if !writes.is_empty() {
        wrote.facts.push(
            Fact::warning(
                "project.open_in_kicad",
                format!(
                    "KiCad holds {} (the project is open in KiCad), so {} was not written, since KiCad's next settings save would revert it; the writes not made: {}",
                    locks.join(", "),
                    p.pro.name,
                    writes.iter().map(|w| w.key.as_str()).collect::<Vec<_>>().join(", ")
                ),
            )
            .items(locks.clone()),
        );
    }
    files.push((".pcbc/compile/limits.md", limits.as_bytes()));
    wrote.project_writes = writes;
    wrote.namespace = Some(ns);
    wrote.paths = pcbc_ext::record::replace_whole(&p.dir, "compile", &files)?.iter().map(|w| w.display().to_string()).collect();
    if dru.is_some() {
        let own = pcbc_ext::record::own_dir(&p.dir).map_err(|e| Box::new(Fact::error("stage.write", format!("{}: {e}", p.dir.join(".pcbc").display()))))?;
        std::fs::write(own.join("rules.last"), format!("{sha}\n")).map_err(|e| Box::new(Fact::error("stage.write", format!("{}: {e}", own.join("rules.last").display()))))?;
    }
    Ok(wrote)
}

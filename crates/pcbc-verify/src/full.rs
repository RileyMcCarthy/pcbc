//! `pcbc verify` (§25.10, §32.8): the project read; its circuit, KiCad's netlist export of the sheets; the physics file
//! and the part library assembled on it, checked and compiled; the board read, held to the circuit (parity, §32.7) and
//! judged with its links inferred on the saved fills; drift reported. Fast mode starts KiCad only for the circuit, on
//! a miss of the project's cache, so KiCad's parity, ERC and DRC are not checked and the record says so. Full mode is
//! the arbiter: the circuit its own export (never the editor's cache), the run copy made, KiCad run on it, its answers
//! read back as facts, KiCad's parity held to fast's, and the board judged again on KiCad's refilled fills, each
//! verdict that differs from fast's listed with its cause. With a baseline, the same verify of the baseline compared
//! (`crate::baseline`). The record is `pcbc.verify/2` (§32.8, `crate::record`); with the circuit's cache as it was,
//! `timing_ms` is its only field that changes between two runs.

use crate::arbiter::{Answers, Arbiter, Run};
use crate::copy::{self, RunFile};
use crate::kicad::{self, Counts, FillRecord};
use crate::project as owned;
use crate::rules::{self, RulesFor};
use crate::verdicts::Fill;
use pcbc_kicad::circuit::Circuit;
use pcbc_kicad::files::KicadProject;
use pcbc_judge::judge::CELL;
use pcbc_judge::numbers::Numbers;
use pcbc_judge::read::Read;
use pcbc_judge::Judge;
use pcbc_kicad::project::Project;
use pcbc_kicad::KicadBoard;
use pcbc_model::compiled::Compiled;
use pcbc_model::num::Quantity;
use pcbc_model::{Design, Fact, Library, Physics, ReadLog, Stamp, Status, Unit, Verdict};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The newest board-file version a kicad-cli reads: the version its own saves write. A release series (major.minor)
/// writes one version through its point releases: 9.0 20241229 (the `kicad9_net_numbers_resolve` fixture), 10.0
/// 20260206 (the corpus and every board kicad-cli 10.0.6 saves).
const RELEASES: &[((u32, u32), u32)] = &[((9, 0), 20241229), ((10, 0), 20260206)];

/// A nightly's format moves from build to build (§34.9: 24 times between 10.0 and the pin), so a nightly is known by
/// its full version alone: the pin writes 20261031 (`tests/fixtures/kicad11/`, the boards the pin saved).
const NIGHTLIES: &[(&str, u32)] = &[(pcbc_ext::PINNED_KICAD, 20261031)];

/// The newest board-file version a kicad-cli of this version reads, when it is known; any other version makes no
/// claim, and KiCad is run.
fn newest_read(version: &str) -> Option<u32> {
    if let Some((_, v)) = NIGHTLIES.iter().find(|(n, _)| *n == version) {
        return Some(*v);
    }
    let mut parts = version.split(['.', '-']).map(|p| p.trim().parse::<u32>().ok());
    let series = (parts.next()??, parts.next()??);
    RELEASES.iter().find(|(s, _)| *s == series).map(|(_, v)| *v)
}

/// The physics: the physics file loaded, the project's circuit and its part library assembled and checked (§32.4),
/// compiled, and the numbers the judge enforces.
pub struct Spec {
    /// The physics file as loaded: its record is what the circuit is compared with.
    pub loaded: Physics,
    /// The part library beside the physics file.
    pub library: Library,
    pub design: Design,
    pub compiled: Option<Compiled>,
    pub verdicts: Vec<Verdict>,
    pub facts: Vec<Fact>,
    pub numbers: Numbers,
    /// Each library entry's registration against JLC's footprint for its LCSC number.
    pub registrations: Vec<pcbc_model::Registration>,
}

/// The directory a file is in, `.` for a bare name.
fn dir_of(path: &Path) -> &Path {
    path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// Load the physics file and the `components/` beside it, assemble them on the circuit, check and compile; the judge's
/// numbers take the physics file's `Angles(extra=)`. A Pair's sizing facts are verify's warnings (`sizing_in_verify`).
pub fn load(circuit: &Circuit, physics: &Path) -> Spec {
    let loaded = pcbc_lang::load_physics(physics);
    let library = pcbc_lang::load_library(dir_of(physics));
    let (design, report) = pcbc_check::check_project(circuit, &loaded, &library);
    let mut facts = report.facts.clone();
    let mut verdicts = report.verdicts.clone();
    let out = if design.stopped { None } else { pcbc_compile::compile(&design, &report.verdicts, &report.unresolved) };
    if let Some(o) = &out {
        facts.extend(o.facts.iter().cloned());
        verdicts = o.verdicts.clone();
    }
    let facts = facts.into_iter().map(|f| sizing_in_verify(&design, f)).collect();
    let compiled = out.map(|o| o.compiled);
    let directions = loaded.angles.as_ref().map(|a| a.reduced()).unwrap_or_default();
    let numbers = Numbers::of(&design, compiled.as_ref(), &directions);
    Spec { loaded, library, design, compiled, verdicts, facts, numbers, registrations: report.registrations }
}

/// A Pair's sizing facts in verify (§25.10): check and compile refuse to size the copper pcbc would draw for a Pair
/// with no gap written and no profile row (`pair.no_gap`), no layer with a closed form (`impedance.no_layer`), or no
/// buildable structure (`pair.impedance_unbuildable`). That stops compile only: V8 judges the pair's copper laid
/// whether or not compile could size it (§25.8), so verify carries each as a warning.
fn sizing_in_verify(design: &Design, f: Fact) -> Fact {
    let on_pair = design.spec.iter().any(|r| f.req.as_deref() == Some(r.id.as_str()) && matches!(r.body, pcbc_model::ReqBody::Pair { .. }));
    if !on_pair || !f.is_error() {
        return f;
    }
    let w = match f.code.as_str() {
        "pair.no_gap" => Fact::warning("pair.no_gap", f.message.clone()),
        "impedance.no_layer" => Fact::warning("impedance.no_layer", f.message.clone()),
        "pair.impedance_unbuildable" => Fact::warning("pair.impedance_unbuildable", f.message.clone()),
        _ => return f,
    };
    Fact { severity: w.severity, ..f }
}

/// Fast or full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Fast,
    Full,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Fast => "fast",
            Mode::Full => "full",
        }
    }
}

/// What judges the run in full mode: an arbiter, or the fact that there is none (`arbiter.no_kicad`).
#[derive(Clone)]
pub enum Judged<'a> {
    Fast,
    Full(&'a dyn Arbiter),
    NoKicad(Box<Fact>),
}

/// What a run is compared with (§25.10 `--baseline`): a revision of the repository holding the project and its
/// physics file, or a prior record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Baseline {
    Rev(String),
    File(PathBuf),
}

impl Baseline {
    /// What `--baseline <arg>` names: a file when a file of that name exists, else a revision.
    pub fn named(arg: &str) -> Baseline {
        let p = PathBuf::from(arg);
        if p.is_file() {
            Baseline::File(p)
        } else {
            Baseline::Rev(arg.to_string())
        }
    }

    /// The words the stamp's options and the record name it by.
    pub fn words(&self) -> String {
        match self {
            Baseline::Rev(r) => format!("rev {r}"),
            Baseline::File(f) => format!("file {}", f.display()),
        }
    }
}

/// The run's settings and identity.
#[derive(Clone)]
pub struct Options {
    pub keep_run: Option<PathBuf>,
    pub version: String,
    pub build: String,
    pub baseline: Option<Baseline>,
    /// The kicad-cli that exports the circuit on a miss of the project's cache (§32.6.3), outside the arbiter; none is
    /// `sch.no_kicad`, since the circuit is KiCad's export.
    pub kicad: Result<pcbc_ext::KicadCli, Box<Fact>>,
    /// The board to judge in place of the project's saved one (`--board`, §34.6): a file the plugin wrote from KiCad's
    /// live board, relative to the project's directory unless absolute. The project, its rules and the circuit are the
    /// saved files'.
    pub board: Option<PathBuf>,
    /// Name each phase on stderr as it starts (`--progress`, `phase`): the KiCad plugin's run strip. The record is the
    /// same with it or without.
    pub progress: bool,
}

/// The phases a run times (`timing_ms`), in the order they start: a full run's, and a fast run's (or one with no
/// KiCad). `copy` makes pcbc's run copy; `kicad.erc` and `kicad.drc` are KiCad's runs on it (the DRC refills the
/// zones); `full` judges the board again on KiCad's refill.
pub const PHASES_FULL: [&str; 8] = ["circuit", "load", "read", "fast", "copy", "kicad.erc", "kicad.drc", "full"];
pub const PHASES_FAST: [&str; 5] = ["circuit", "load", "read", "fast", "verdicts"];

/// One phase begun, said on stderr with `--progress`: `pcbc verify: phase <i> of <n>: <name>`, numbered in the run's
/// mode's list. A run that stops early says no more; nothing is said of a phase the list does not hold.
fn phase(opts: &Options, judged_by: &Judged<'_>, name: &str) {
    if !opts.progress {
        return;
    }
    let list: &[&str] = if matches!(judged_by, Judged::Full(_)) { &PHASES_FULL } else { &PHASES_FAST };
    if let Some(i) = list.iter().position(|p| *p == name) {
        eprintln!("pcbc verify: phase {} of {}: {name}", i + 1, list.len());
    }
}

/// The board a run judged: the file read, relative to the project's directory where it stands inside it, and its
/// sha-256 (§34.6: a live record is stamped with the board it judged).
#[derive(Clone, Debug, Serialize)]
pub struct BoardRecord {
    pub file: String,
    pub sha: String,
}

/// The circuit as the record names it (§32.8): the sheets read, its parts and nets, the record's state against it, the
/// KiCad that exported it, and whether it came from the project's cache.
#[derive(Clone, Debug, Serialize)]
pub struct CircuitRecord {
    pub sheets: Vec<SheetRecord>,
    pub parts: usize,
    pub nets: usize,
    /// `equal`, `changed`, `absent`; none when the physics file stops loading and its record is not compared.
    pub record: Option<&'static str>,
    pub kicad: String,
    pub cached: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct SheetRecord {
    pub file: String,
    pub sha: String,
}

/// The arbiter's part of the record (§25.11 `arbiter`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct ArbiterRecord {
    pub ran: bool,
    /// What KiCad would have checked and did not, each with why; empty when it ran.
    pub not_checked: Vec<String>,
    pub tool: BTreeMap<String, String>,
    pub stem: String,
    pub files: Vec<RunFile>,
    pub groups: Vec<String>,
    pub fills: Vec<FillRecord>,
    pub kicad: Counts,
    /// sha-256 of each output, its run-specific fields removed (`kicad::stable`).
    pub outputs: BTreeMap<String, String>,
}

/// What only KiCad checks: without it, each is not checked.
const KICAD_CHECKS: [&str; 4] = ["sheet parity", "ERC", "KiCad's DRC", "the refill"];

fn not_checked(why: &str) -> Vec<String> {
    KICAD_CHECKS.iter().map(|c| format!("{c}: {why}")).collect()
}

/// A verdict whose status differs between fast and full (§25.10), and what moved it: `kicad` (KiCad's answers, on the
/// saved fills), `fill` (KiCad's refill, with KiCad's answers), or both; with every fill the refill changed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModeDifference {
    pub req: String,
    pub property: pcbc_model::Property,
    pub fast: Status,
    pub full: Status,
    pub by: Vec<String>,
    pub fills: Vec<FillRecord>,
}

/// One verify.
pub struct Verified {
    pub ok: bool,
    pub mode: Mode,
    pub facts: Vec<Fact>,
    pub verdicts: Vec<Verdict>,
    pub arbiter: Option<ArbiterRecord>,
    pub fast_full: Vec<ModeDifference>,
    pub stamp: Stamp,
    pub timing_ms: BTreeMap<String, f64>,
    /// The record, `pcbc.verify/2`.
    pub doc: Value,
    /// The review lens of the board read (`board.lines`), when it was read.
    pub lens: Option<String>,
}

impl Verified {
    /// Whether the run fails (the exit code, §25.10): with a baseline, on a regression or a baseline that cannot be
    /// compared (the gate fails closed); without one, when it is not `ok`.
    pub fn fails(&self) -> bool {
        if self.doc["baseline"].is_null() {
            !self.ok
        } else {
            self.facts.iter().any(|f| f.code == "baseline.regression" || f.code == "baseline.unavailable")
        }
    }
}

/// The least reference on the board: the canary's footprint.
pub fn canary_reference(k: &KicadBoard) -> String {
    k.footprints.iter().map(|f| f.reference.clone()).filter(|r| !r.is_empty()).min().unwrap_or_default()
}

/// The board judged with its links inferred (the scene from the read board, §25.5–§25.6).
pub fn judged(n: &Numbers, k: &KicadBoard) -> (Judge, Read) {
    let r = pcbc_judge::read::read(k, &n.copper);
    (Judge::inferred(n.clone(), &r.board, r.copper.clone(), CELL), r)
}

/// The facts of a judged board: the reader's, the scene's, the judge's and the group hints'.
fn board_facts(k: &KicadBoard, j: &Judge, r: &Read) -> Vec<Fact> {
    let mut f = k.facts.clone();
    f.extend(r.facts.iter().cloned());
    f.extend(j.facts());
    f.extend(pcbc_judge::links::hints(j, &r.groups, &r.legs, &k.file));
    f
}

/// `arbiter.setup`: a board setting with a fab-profile number that disagrees with it.
fn setup(design: &Design, k: &KicadBoard, file: &str) -> Vec<Fact> {
    let Some(b) = &design.board else { return Vec::new() };
    let mut out = Vec::new();
    let dam = pcbc_model::layout::nm(b.fab.limits.mask_bridge_min.value);
    if let Some(w) = k.setup.solder_mask_min_width {
        if w != dam {
            out.push(
                Fact::error(
                    "arbiter.setup",
                    format!(
                        "{file} sets solder_mask_min_width {} mm; the fab profile {}'s mask dam is {} mm: KiCad merges mask openings by the board's number when it plots, and the arbiter never rewrites it",
                        pcbc_model::layout::mm(w),
                        b.fab.name,
                        b.fab.limits.mask_bridge_min.value
                    ),
                )
                .items(["solder_mask_min_width".to_string()]),
            );
        }
    }
    out
}

/// `arbiter.local_clearance`: a pad whose local clearance (its own, else its footprint's) makes KiCad's DRC hold it
/// below a compiled clearance. KiCad applies a pad's local clearance before any rule, floored only at the board minimum
/// (the fab floor in the arbiter's copy), and reads 0 as no override (measured: `kat_local_pad_clearance_against_a_rules_file`).
/// pcbc's judge measures the pad at the compiled number whatever the board says, so no verdict changes; KiCad's DRC is
/// the weaker method on that pad.
pub fn local_clearances(n: &Numbers, k: &KicadBoard) -> Vec<Fact> {
    let mm = pcbc_model::layout::mm;
    let mut out = Vec::new();
    for f in &k.footprints {
        for p in &f.pads {
            let (local, whose) = match (p.overrides.clearance.filter(|c| *c > 0), f.overrides.clearance.filter(|c| *c > 0)) {
                (Some(c), _) => (c, "its own"),
                (None, Some(c)) => (c, "its footprint's"),
                (None, None) => continue,
            };
            let kicad = local.max(n.fab.clearance_min);
            let net = p.net.as_deref().filter(|s| !s.is_empty());
            // The largest clearance the compiled rules give the pad: its net's to any other net on its layers, at
            // least the fab's pad floor (a pad on no net has the floor alone).
            let mut compiled = (n.fab.pad_track, "the fab's floor for a pad".to_string(), String::new());
            if let Some(net) = net {
                for l in k.copper_of(&p.geom.layers).iter().filter_map(|c| n.layer(c)) {
                    for other in k.nets.iter().filter(|m| !m.is_empty() && m.as_str() != net) {
                        let c = n.clearance(net, other, l, "pad_track");
                        if c.mm > compiled.0 {
                            compiled = (c.mm, c.why, other.clone());
                        }
                    }
                }
            }
            if kicad >= compiled.0 {
                continue;
            }
            let name = format!("{}.{}", f.reference, p.geom.number);
            let to = if compiled.2.is_empty() { String::new() } else { format!(" to {}", compiled.2) };
            out.push(
                Fact::warning(
                    "arbiter.local_clearance",
                    format!(
                        "{name} ({}) has a local clearance of {} mm ({whose}): KiCad's DRC holds the pad at {} mm (the larger of it and the board minimum, {} mm) before any rule, below the compiled {} mm{to} ({}); pcbc's judge measures the pad at the compiled number",
                        net.unwrap_or("no net"),
                        mm(local),
                        mm(kicad),
                        mm(n.fab.clearance_min),
                        mm(compiled.0),
                        compiled.1
                    ),
                )
                .items([name])
                .number("local", Quantity { value: mm(local), unit: Unit::Mm })
                .number("kicad", Quantity { value: mm(kicad), unit: Unit::Mm })
                .number("compiled", Quantity { value: mm(compiled.0), unit: Unit::Mm }),
            );
        }
    }
    out
}

/// The verdicts judged on the board (§25.8), with the facts that judging them finds.
fn refined(spec: &Spec, j: &Judge, k: &KicadBoard, kicad: &pcbc_judge::verdicts::Kicad, fill: &Fill, facts: &mut Vec<Fact>) -> Vec<Verdict> {
    let (v, f) = crate::verdicts::judge(&spec.design, &spec.verdicts, j, k, kicad, fill);
    facts.extend(f);
    v
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e6).round() / 1e3
}

/// What one run of the steps gives, before the baseline and the record.
struct Steps {
    /// The physics file's name, as the record names it.
    physics: String,
    spec: Option<Spec>,
    circuit: Option<CircuitRecord>,
    /// The sheet the physics file loaded on, as the baseline reads it; None when it did not load.
    sheet: Option<crate::baseline::Sheet>,
    facts: Vec<Fact>,
    verdicts: Vec<Verdict>,
    places: Option<crate::places::Places>,
    /// The arbiter's record, once the run copy is made.
    arbiter: Option<ArbiterRecord>,
    /// What KiCad did not check when no copy was made, each with why.
    not_checked: Vec<String>,
    fast_full: Vec<ModeDifference>,
    reads: ReadLog,
    tools: BTreeMap<String, String>,
    project: String,
    /// The board judged, once read.
    board: Option<BoardRecord>,
    lens: Option<String>,
    rules_outside: Vec<String>,
}

/// The physics file a project is judged against: the one named, else `<stem>.physics.star` beside the project file.
pub fn physics_of(p: &KicadProject, named: Option<&Path>) -> PathBuf {
    match named {
        Some(f) => f.to_path_buf(),
        None => p.dir.join(format!("{}.physics.star", p.stem)),
    }
}

/// The board `--board` names (§34.6), as the project's board: its bytes, under the project's board name, so every place
/// and fact names the board KiCad has open; and the file as the record names it, relative to the project's directory
/// where it stands inside it. A file that cannot be read is `load.read`.
fn live_board(p: &KicadProject, given: &Path) -> Result<(pcbc_kicad::files::ProjectFile, String), Box<Fact>> {
    let path = if given.is_absolute() { given.to_path_buf() } else { p.dir.join(given) };
    let bytes = std::fs::read(&path).map_err(|e| Box::new(Fact::error("load.read", format!("the board {} (--board): {e}", path.display())).items([given.display().to_string()])))?;
    let name = p.pcb.as_ref().map_or_else(|| format!("{}.kicad_pcb", p.stem), |b| b.name.clone());
    let shown = match (path.canonicalize(), p.dir.canonicalize()) {
        (Ok(f), Ok(d)) => f.strip_prefix(&d).map(|r| r.display().to_string()).unwrap_or_else(|_| f.display().to_string()),
        _ => path.display().to_string(),
    };
    let sha = pcbc_model::sha256(&bytes);
    Ok((pcbc_kicad::files::ProjectFile { name, bytes, sha }, shown))
}

/// The project file with every key pcbc owns at KiCad's default (`owned::bare`) and the sheets, as the arbiter's
/// circuit call takes them.
fn sheets_run(p: &KicadProject) -> Result<Run, Box<Fact>> {
    let pro = owned::bare(&String::from_utf8_lossy(&p.pro.bytes))
        .map_err(|e| Box::new(Fact::error("kicad.malformed", format!("{}: {e}", p.pro.name)).items([p.pro.name.clone()])))?;
    let mut files = vec![(p.pro.name.clone(), pro.into_bytes())];
    files.extend(p.sheet_files().map(|f| (f.name.clone(), f.bytes.clone())));
    Ok(Run { stem: p.stem.clone(), files })
}

/// The circuit: the arbiter's own export in full mode, else the project's cache (KiCad's export on a miss).
fn circuit(p: &KicadProject, judged_by: &Judged<'_>, opts: &Options) -> Result<(Circuit, bool), Box<Fact>> {
    match judged_by {
        Judged::Full(a) => Ok((pcbc_ext::circuit::of(&a.circuit(&sheets_run(p)?)?, &p.sch.name)?, false)),
        _ => {
            let cli = opts.kicad.as_ref().map_err(|f| f.clone())?;
            pcbc_ext::circuit::read(p, cli).map(|r| (r.circuit, r.cached))
        }
    }
}

/// The verdicts that differ between fast (`fast`: the saved fills, no KiCad), the saved fills with KiCad's answers
/// (`answered`) and full (`full`: KiCad's refill and answers), each with its cause.
fn differences(fast: &[Verdict], answered: &[Verdict], full: &[Verdict], fills: &[FillRecord]) -> Vec<ModeDifference> {
    let changed: Vec<FillRecord> = fills.iter().filter(|f| f.saved_mm2 != f.refilled_mm2).cloned().collect();
    let mut out = Vec::new();
    for ((f, a), u) in fast.iter().zip(answered).zip(full) {
        if f.status == u.status {
            continue;
        }
        let mut by = Vec::new();
        if f.status != a.status {
            by.push("kicad".to_string());
        }
        if a.status != u.status {
            by.push("fill".to_string());
        }
        let fills = if a.status != u.status { changed.clone() } else { Vec::new() };
        out.push(ModeDifference { req: u.req.clone(), property: u.property, fast: f.status, full: u.status, by, fills });
    }
    out
}

/// The steps of §25.10 and §32.8 on one project and physics file: the project, the circuit, the physics file
/// assembled on it, the board read, parity, the judge and the verdicts, drift; in full mode the arbiter, KiCad's
/// parity held to fast's, and the verdicts again on KiCad's refill.
fn steps(project: &Path, physics: Option<&Path>, judged_by: &Judged<'_>, opts: &Options, timing: &mut BTreeMap<String, f64>) -> Steps {
    let mut out = Steps {
        physics: physics.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        spec: None,
        circuit: None,
        sheet: None,
        facts: Vec::new(),
        verdicts: Vec::new(),
        places: None,
        arbiter: None,
        not_checked: Vec::new(),
        fast_full: Vec::new(),
        reads: ReadLog::new(),
        tools: BTreeMap::new(),
        project: String::new(),
        board: None,
        lens: None,
        rules_outside: Vec::new(),
    };
    match judged_by {
        Judged::Fast => out.not_checked = not_checked("fast mode starts KiCad for the circuit alone"),
        Judged::NoKicad(f) => {
            out.facts.push((**f).clone());
            out.not_checked = not_checked("KiCad is not available (arbiter.no_kicad)");
        }
        Judged::Full(_) => {}
    }
    phase(opts, judged_by, "circuit");
    let t = Instant::now();
    let (mut p, pfacts) = match pcbc_ext::project::read(project) {
        Ok(x) => x,
        Err(f) => {
            out.facts.extend(f);
            return out;
        }
    };
    out.facts.extend(pfacts);
    let mut shown = p.pcb.as_ref().map(|b| b.name.clone());
    if let Some(given) = &opts.board {
        match live_board(&p, given) {
            Ok((file, name)) => {
                p.pcb = Some(file);
                shown = Some(name);
            }
            Err(f) => {
                out.facts.push(*f);
                return out;
            }
        }
    }
    out.reads.extend(p.reads());
    if let (Some(b), Some(name)) = (&p.pcb, &shown) {
        if *name != b.name {
            out.reads.remove(&format!("project/{}", b.name));
            out.reads.insert(format!("board/{name}"), b.sha.clone());
        }
    }
    out.board = p.pcb.as_ref().zip(shown).map(|(b, file)| BoardRecord { file, sha: b.sha.clone() });
    out.project = p.pro.name.clone();
    let physics = physics_of(&p, physics);
    out.physics = physics.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (circuit, cached) = match circuit(&p, judged_by, opts) {
        Ok(c) => c,
        Err(f) => {
            out.facts.push(*f);
            return out;
        }
    };
    timing.insert("circuit".into(), ms(t));
    out.tools.insert("kicad-cli".into(), circuit.kicad.clone());
    phase(opts, judged_by, "load");
    let t = Instant::now();
    let spec = load(&circuit, &physics);
    timing.insert("load".into(), ms(t));
    out.reads.extend(spec.design.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    out.facts.extend(spec.facts.iter().cloned());
    out.verdicts = spec.verdicts.clone();
    out.circuit = Some(CircuitRecord {
        sheets: p.sheet_files().map(|f| SheetRecord { file: f.name.clone(), sha: f.sha.clone() }).collect(),
        parts: circuit.parts.len(),
        nets: circuit.nets.len(),
        record: pcbc_check::record::status(&spec.loaded, &spec.facts).map(pcbc_check::record::Status::word),
        kicad: circuit.kicad.clone(),
        cached,
    });
    let stopped = spec.design.stopped;
    out.spec = Some(spec);
    if stopped {
        return out;
    }
    out.sheet = Some(crate::baseline::Sheet::of(&circuit));
    let spec = out.spec.as_ref().expect("the spec just loaded");
    let facts = &mut out.facts;
    phase(opts, judged_by, "read");
    let t = Instant::now();
    let board = match p.board() {
        Ok(b) => b,
        Err(f) => {
            facts.push(*f);
            return out;
        }
    };
    let k = match pcbc_kicad::pcb::read(&board.text(), &board.name) {
        Ok(k) => k,
        Err(f) => {
            facts.push(*f);
            return out;
        }
    };
    timing.insert("read".into(), ms(t));
    out.lens = Some(crate::lens::lines(&k));
    phase(opts, judged_by, "fast");
    let t = Instant::now();
    let bound = crate::parity::bound(&circuit, &spec.library);
    let parity = crate::parity::parity(&spec.design, &circuit, &bound, &k);
    facts.extend(parity.iter().cloned());
    facts.extend(crate::parity::land(&spec.design, spec.compiled.as_ref(), &bound, &k));
    let (j, r) = judged(&spec.numbers, &k);
    out.places = Some(crate::places::Places::new(&k, &r.legs));
    facts.extend(crate::hygiene::facts(&spec.design, &j, &k));
    let fast_facts = board_facts(&k, &j, &r);
    // Drift: what the model's editor shows against what judges the board.
    let pro_text = String::from_utf8_lossy(&p.pro.bytes);
    match Project::parse(&pro_text) {
        Ok(pro) => facts.extend(owned::drift(&pro, &pro_text, &spec.design, &spec.numbers, &p.pro.name)),
        Err(e) => facts.push(Fact::error("kicad.malformed", format!("{}: {e}", p.pro.name)).items([p.pro.name.clone()])),
    }
    let dru_name = format!("{}.kicad_dru", p.stem);
    let dru_text = p.dru.as_ref().map(|d| String::from_utf8_lossy(&d.bytes).into_owned());
    let project_rules = rules::compiled(spec, &k, RulesFor::Project(&rules::Owner::of(&pro_text, dru_text.as_deref(), &spec.design)));
    facts.extend(rules::drift(dru_text.as_deref(), &project_rules, &dru_name));
    out.rules_outside = dru_text.as_deref().map(rules::outside).unwrap_or_default();
    facts.extend(crate::under::area_facts(&crate::under::areas(&spec.design, &k)));
    facts.extend(setup(&spec.design, &k, &board.name));
    facts.extend(local_clearances(&spec.numbers, &k));
    timing.insert("fast".into(), ms(t));
    let saved = |facts: &mut Vec<Fact>, timing: &mut BTreeMap<String, f64>| {
        phase(opts, judged_by, "verdicts");
        let t = Instant::now();
        let v = refined(spec, &j, &k, &pcbc_judge::verdicts::Kicad::default(), &Fill::Saved, facts);
        timing.insert("verdicts".into(), ms(t));
        v
    };
    let arbiter = match judged_by {
        Judged::Fast => {
            facts.extend(fast_facts);
            out.verdicts = saved(facts, timing);
            return out;
        }
        Judged::NoKicad(_) => {
            facts.extend(fast_facts);
            out.verdicts = saved(facts, timing);
            return out;
        }
        Judged::Full(a) => *a,
    };
    phase(opts, judged_by, "copy");
    let t = Instant::now();
    let (run, mut rec) = match run_copy(&p, &k, &j, &r, spec) {
        Ok(x) => x,
        Err(f) => {
            facts.push(*f);
            facts.extend(fast_facts);
            out.not_checked = not_checked("the run copy was not made (see the facts)");
            out.verdicts = saved(facts, timing);
            return out;
        }
    };
    for (name, bytes) in &run.files {
        out.reads.insert(format!("run/{name}"), pcbc_model::sha256(bytes));
    }
    if !k.groups.is_empty() {
        let names: Vec<String> = k.groups.iter().map(|g| g.name.clone()).collect();
        facts.push(
            Fact::note(
                "arbiter.groups_replaced",
                format!(
                    "the arbiter's copy removed the project's {} group(s) ({}) and put in pcbc's {} inferred link and neck group(s)",
                    names.len(),
                    names.join(", "),
                    rec.groups.len()
                ),
            )
            .items(names),
        );
    }
    timing.insert("copy".into(), ms(t));
    let Some(tool) = a_tool(arbiter, &k, facts) else {
        facts.extend(fast_facts);
        rec.not_checked = not_checked("KiCad was not run on the board (see the facts)");
        out.arbiter = Some(rec);
        out.verdicts = saved(facts, timing);
        return out;
    };
    out.tools.insert(tool.tool.clone(), tool.version.clone());
    rec.tool = BTreeMap::from([(tool.tool.clone(), tool.version.clone()), ("path".to_string(), tool.path.clone())]);
    let answers = arbiter.judge_saying(&run, opts.keep_run.as_deref(), &|name: &str| phase(opts, judged_by, name));
    rec.ran = true;
    let (kfacts, kicad_info, refilled, kicad_parity) = read_back(&answers, &k, &mut rec, timing);
    facts.extend(kfacts);
    if let Some(findings) = &kicad_parity {
        facts.extend(crate::parity::differs(&parity, findings));
    }
    phase(opts, judged_by, "full");
    let t = Instant::now();
    match refilled {
        Some(fills) => {
            let (records, stale) = kicad::fills(&k, &fills);
            rec.fills = records;
            facts.extend(stale);
            let k2 = kicad::with_fills(&k, &fills);
            let (j2, r2) = judged(&spec.numbers, &k2);
            facts.extend(board_facts(&k2, &j2, &r2));
            out.verdicts = refined(spec, &j2, &k2, &kicad_info, &Fill::Refilled(tool.version.clone()), facts);
            let fast = refined(spec, &j, &k, &pcbc_judge::verdicts::Kicad::default(), &Fill::Saved, &mut Vec::new());
            let answered = refined(spec, &j, &k, &kicad_info, &Fill::Saved, &mut Vec::new());
            out.fast_full = differences(&fast, &answered, &out.verdicts, &rec.fills);
        }
        None => {
            facts.extend(fast_facts);
            rec.not_checked = vec!["the refill: KiCad's refilled board was not read (see the facts); the verdicts are on the saved fills".to_string()];
            out.verdicts = refined(spec, &j, &k, &kicad_info, &Fill::Saved, facts);
        }
    }
    timing.insert("full".into(), ms(t));
    out.arbiter = Some(rec);
    out
}

/// Verify the KiCad project at `project` (a directory or its `.kicad_pro`) against its physics file (`physics`, else
/// `<stem>.physics.star` beside the project file), and compare with the baseline when one is named.
pub fn verify(project: &Path, physics: Option<&Path>, judged_by: Judged<'_>, opts: &Options) -> Verified {
    let start = Instant::now();
    let mode = if matches!(judged_by, Judged::Fast) { Mode::Fast } else { Mode::Full };
    let mut timing: BTreeMap<String, f64> = BTreeMap::new();
    let mut r = steps(project, physics, &judged_by, opts, &mut timing);
    if let Some(p) = &r.places {
        p.fill(&mut r.facts);
    }
    let mut baseline = Value::Null;
    if let Some(b) = &opts.baseline {
        let t = Instant::now();
        let now = crate::baseline::Now { verdicts: &r.verdicts, facts: &r.facts, tools: &r.tools, sheet: r.sheet.as_ref() };
        let (facts, record) = crate::baseline::against(b, project, physics, &judged_by, opts, &now);
        r.facts.extend(facts);
        baseline = record;
        timing.insert("baseline".into(), ms(t));
    }
    pcbc_check::sort_facts(&mut r.facts);
    let mut options = BTreeMap::from([("mode".to_string(), mode.word().to_string())]);
    if let Some(b) = &opts.baseline {
        options.insert("baseline".into(), b.words());
    }
    let stamp = Stamp::new("verify", &opts.version, &opts.build, &r.reads, BTreeMap::new(), options).with_tools(r.tools.clone());
    let failing = r.verdicts.iter().any(|v| v.status == Status::Fail);
    // A run with no physics judged (the project, the circuit or the physics file did not load) has its error facts.
    let ok = !r.facts.iter().any(Fact::is_error) && !failing;
    timing.insert("total".into(), ms(start));
    let empty = Design::default();
    let closure = r.spec.as_ref().map_or(Value::Null, |s| Value::from(pcbc_check::closure::closure(&s.loaded, &s.library).sha));
    let doc = crate::record::document(&crate::record::Parts {
        ok,
        mode: mode.word(),
        physics: &r.physics,
        closure,
        project: &r.project,
        board: serde_json::to_value(&r.board).unwrap_or(Value::Null),
        circuit: serde_json::to_value(&r.circuit).unwrap_or(Value::Null),
        design: r.spec.as_ref().map_or(&empty, |s| &s.design),
        requirements: crate::baseline::requirements(r.spec.as_ref().map_or(&[], |s| &s.design.spec), r.sheet.as_ref()),
        facts: &r.facts,
        verdicts: &r.verdicts,
        places: r.places.as_ref(),
        arbiter: serde_json::to_value(r.arbiter.clone().unwrap_or(ArbiterRecord { not_checked: r.not_checked.clone(), ..Default::default() })).unwrap_or(Value::Null),
        rules_outside: &r.rules_outside,
        fast_full: serde_json::to_value(&r.fast_full).unwrap_or(Value::Null),
        baseline,
        stamp: &stamp,
        timing: &timing,
    });
    Verified { ok, mode, facts: r.facts, verdicts: r.verdicts, arbiter: r.arbiter, fast_full: r.fast_full, stamp, timing_ms: timing, doc, lens: r.lens }
}

/// The tool, when it can read the board: none is a fact (`ext.*` from the tool, or `arbiter.tool_older`).
fn a_tool(arbiter: &dyn Arbiter, k: &KicadBoard, facts: &mut Vec<Fact>) -> Option<pcbc_ext::ToolVersion> {
    let tool = match arbiter.tool() {
        Ok(t) => t,
        Err(f) => {
            facts.push(*f);
            return None;
        }
    };
    if let Some(n) = newest_read(&tool.version).filter(|n| k.version > *n) {
        facts.push(
            Fact::error(
                "arbiter.tool_older",
                format!(
                    "{} is file version {}; kicad-cli {} reads versions up to {n}: KiCad is not run on it",
                    k.file, k.version, tool.version
                ),
            )
            .items([k.file.clone()]),
        );
        return None;
    }
    Some(tool)
}

/// The run copy: the sheets unchanged, the board with pcbc's groups, the project with the owned keys, the compiled
/// Run rules; each file recorded.
fn run_copy(
    p: &KicadProject,
    k: &KicadBoard,
    j: &Judge,
    r: &Read,
    spec: &Spec,
) -> Result<(Run, ArbiterRecord), Box<Fact>> {
    let pcb = p.board()?;
    let mut rec = ArbiterRecord { stem: p.stem.clone(), ..Default::default() };
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let groups = copy::groups(j, r, k, &p.stem);
    let board = copy::board(&pcb.text(), k, &groups)
        .map_err(|e| Box::new(Fact::error("ext.failed", format!("the run copy of {}: {e}", pcb.name))))?;
    let members: usize = groups.iter().map(|g| g.members.len()).sum();
    rec.groups = groups.iter().map(|g| g.name.clone()).collect();
    rec.files.push(copy::record(
        &pcb.name,
        Some(&pcb.bytes),
        board.as_bytes(),
        vec![format!("groups removed: {}", k.groups.len()), format!("groups added: {} ({members} members)", groups.len())],
    ));
    files.push((pcb.name.clone(), board.into_bytes()));
    let owned_keys = owned::compiled(&spec.design, &spec.numbers);
    let (pro, replaced) = owned::merge(&String::from_utf8_lossy(&p.pro.bytes), &owned_keys)
        .map_err(|e| Box::new(Fact::error("kicad.malformed", format!("{}: {e}", p.pro.name)).items([p.pro.name.clone()])))?;
    rec.files.push(copy::record(&p.pro.name, Some(&p.pro.bytes), pro.as_bytes(), replaced.iter().map(|k| format!("replaced {k}")).collect()));
    files.push((p.pro.name.clone(), pro.into_bytes()));
    for s in std::iter::once(&p.sch).chain(p.sheets.iter()) {
        rec.files.push(copy::record(&s.name, Some(&s.bytes), &s.bytes, Vec::new()));
        files.push((s.name.clone(), s.bytes.clone()));
    }
    let names: BTreeSet<String> = rec.groups.iter().cloned().collect();
    let dru = rules::run_file(&rules::compiled(spec, k, RulesFor::Run(&names)));
    let dru_name = format!("{}.kicad_dru", p.stem);
    rec.files.push(copy::record(&dru_name, p.dru.as_ref().map(|d| d.bytes.as_slice()), dru.as_bytes(), vec!["replaced whole".into()]));
    files.push((dru_name, dru.into_bytes()));
    Ok((Run { stem: p.stem.clone(), files }, rec))
}

/// KiCad's answers read back: the facts, what the verdicts need of KiCad, the refilled fills, and KiCad's parity
/// findings (none when the DRC report did not read).
fn read_back(
    a: &Answers,
    k: &KicadBoard,
    rec: &mut ArbiterRecord,
    timing: &mut BTreeMap<String, f64>,
) -> (Vec<Fact>, pcbc_judge::verdicts::Kicad, Option<kicad::Fills>, Option<Vec<kicad::Finding>>) {
    let mut facts = a.facts.clone();
    let mut info = pcbc_judge::verdicts::Kicad::default();
    let mut counts = Counts::default();
    let mut output = |name: &str, bytes: &[u8], facts: &mut Vec<Fact>| match kicad::stable(name, bytes) {
        Ok(b) => {
            rec.outputs.insert(name.into(), pcbc_model::sha256(&b));
        }
        Err(e) => facts.push(Fact::error("ext.failed", format!("kicad-cli's {name} does not read ({e}): its hash is not recorded"))),
    };
    for (name, label, r) in [("erc.json", "kicad.erc", &a.erc), ("drc.json", "kicad.drc", &a.drc)] {
        match r {
            Ok(ans) => {
                timing.insert(label.into(), (ans.ms * 1e3).round() / 1e3);
                output(name, &ans.bytes, &mut facts);
            }
            Err(f) => facts.push((**f).clone()),
        }
    }
    if let Ok(e) = &a.erc {
        match kicad::erc(&e.bytes, &mut counts) {
            Ok(f) => facts.extend(f),
            Err(f) => facts.push(*f),
        }
    }
    let mut fills = None;
    let mut parity = None;
    if let Ok(d) = &a.drc {
        match kicad::drc(&d.bytes, &k.file) {
            Ok(drc) => {
                facts.extend(drc.facts);
                counts.drc = drc.counts.drc;
                counts.sch_pcb = drc.counts.sch_pcb;
                counts.unconnected = drc.counts.unconnected;
                counts.canary = drc.counts.canary;
                info = pcbc_judge::verdicts::Kicad {
                    ran: drc.judged,
                    clearance_nets: drc.clearance_nets,
                    clearances: drc.clearances,
                    unconnected: drc.counts.unconnected,
                };
                parity = Some(drc.parity);
            }
            Err(f) => facts.push(*f),
        }
        match &a.refilled {
            Ok(b) => {
                output("refilled.kicad_pcb", b, &mut facts);
                match kicad::refilled(&String::from_utf8_lossy(b)) {
                    Ok((f, read)) => {
                        facts.extend(read);
                        fills = Some(f);
                    }
                    Err(f) => facts.push(*f),
                }
            }
            Err(f) => facts.push((**f).clone()),
        }
    }
    rec.kicad = counts;
    (facts, info, fills, parity)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kicad-cli reads what its own saves write: the KiCad 9.0 and 10.0 series 20241229 and 20260206, and the pin
    /// (`10.99.0-6353-g0ef63a79e8`) 20261031, the version of every board in `tests/fixtures/kicad11/`. Another nightly,
    /// whose format may be older or newer than the pin's, makes no claim, nor does a series it does not know: KiCad is
    /// run.
    #[test]
    fn each_kicad_reads_what_it_saves() {
        assert_eq!(newest_read(pcbc_ext::PINNED_KICAD), Some(20261031));
        let saved = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/kicad11/flipped.kicad_pcb"),
        )
        .unwrap();
        assert_eq!(pcbc_kicad::pcb::read(&saved, "flipped.kicad_pcb").unwrap().version, 20261031);
        assert_eq!(newest_read("10.0.6"), Some(20260206));
        assert_eq!(newest_read("9.0.3"), Some(20241229));
        assert_eq!(newest_read("10.0.0"), Some(20260206));
        assert_eq!((newest_read("11.0.0"), newest_read("10.99")), (None, None));
        assert_eq!((newest_read("10.99.0-6000-g0123456789"), newest_read("10.99.0-6400-gabcdef0123")), (None, None));
        assert_eq!(newest_read("nightly"), None);
    }
}

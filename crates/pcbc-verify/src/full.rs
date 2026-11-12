//! `pcbc verify` (§25.10): the spec loaded and compiled, the project read, the board read and judged with its links
//! inferred on the saved fills (fast), drift reported; and in full mode the arbiter: the run copy made, KiCad run on
//! it, its answers read back as facts, and the board judged again on KiCad's refilled fills. The record is
//! `pcbc.verify/1` (§25.11); `timing_ms` is its only field that changes between two runs.

use crate::arbiter::{Answers, Arbiter, Run};
use crate::copy::{self, RunFile};
use crate::kicad::{self, Counts, FillRecord};
use crate::project as owned;
use crate::rules::{self, RulesFor};
use crate::verdicts::Fill;
use pcbc_ext::project::KicadProject;
use pcbc_judge::judge::CELL;
use pcbc_judge::numbers::Numbers;
use pcbc_judge::read::Read;
use pcbc_judge::Judge;
use pcbc_kicad::project::Project;
use pcbc_kicad::KicadBoard;
use pcbc_model::compiled::Compiled;
use pcbc_model::num::Quantity;
use pcbc_model::{Design, Fact, ReadLog, Stamp, Status, Unit, Verdict};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The record's shape.
pub const SCHEMA: &str = "pcbc.verify/1";

/// The board-file versions each kicad-cli major version reads, newest first known: the version its own saves write
/// (KiCad 9: the `kicad9_net_numbers_resolve` fixture; KiCad 10: the corpus and every board kicad-cli 10.0.6 saves).
const NEWEST_READ: &[(u32, u32)] = &[(9, 20241229), (10, 20260206)];

/// The spec: board.star loaded, checked and compiled, and the numbers the judge enforces.
pub struct Spec {
    pub design: Design,
    pub compiled: Option<Compiled>,
    pub verdicts: Vec<Verdict>,
    pub facts: Vec<Fact>,
    pub numbers: Numbers,
}

/// Load, check and compile board.star.
pub fn load(board: &Path) -> Spec {
    let design = pcbc_lang::load_board(board);
    let report = pcbc_check::check(&design);
    let mut facts = report.facts.clone();
    let mut verdicts = report.verdicts.clone();
    let out = if design.stopped { None } else { pcbc_compile::compile(&design, &report.verdicts, &report.unresolved) };
    if let Some(o) = &out {
        facts.extend(o.facts.iter().cloned());
        verdicts = o.verdicts.clone();
    }
    let compiled = out.map(|o| o.compiled);
    let numbers = Numbers::of(&design, compiled.as_ref(), &[]);
    Spec { design, compiled, verdicts, facts, numbers }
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
pub enum Judged<'a> {
    Fast,
    Full(&'a dyn Arbiter),
    NoKicad(Box<Fact>),
}

/// The run's settings and identity.
pub struct Options {
    pub keep_run: Option<PathBuf>,
    pub version: String,
    pub build: String,
}

/// The arbiter's part of the record (§25.11 `arbiter`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct ArbiterRecord {
    pub ran: bool,
    pub tool: BTreeMap<String, String>,
    pub stem: String,
    pub files: Vec<RunFile>,
    pub groups: Vec<String>,
    pub fills: Vec<FillRecord>,
    pub kicad: Counts,
    /// sha-256 of each output, its run-specific fields removed (`kicad::stable`).
    pub outputs: BTreeMap<String, String>,
}

/// One verify.
pub struct Verified {
    pub ok: bool,
    pub mode: Mode,
    pub facts: Vec<Fact>,
    pub verdicts: Vec<Verdict>,
    pub arbiter: Option<ArbiterRecord>,
    pub stamp: Stamp,
    pub timing_ms: BTreeMap<String, f64>,
    /// The record, `pcbc.verify/1`.
    pub doc: Value,
}

/// The board's own spelling of a spec net: the name itself, else KiCad's root-sheet `/NAME`.
pub fn kicad_namer(k: &KicadBoard) -> impl Fn(&str) -> String + '_ {
    let names: BTreeSet<&str> = k.nets.iter().map(String::as_str).collect();
    move |n: &str| {
        let slashed = format!("/{n}");
        if !names.contains(n) && names.contains(slashed.as_str()) {
            slashed
        } else {
            n.to_string()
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
                        let (c, why, _) = n.clearance(net, other, l, n.fab.pad_track);
                        if c > compiled.0 {
                            compiled = (c, why, other.clone());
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

fn major(version: &str) -> Option<u32> {
    version.split('.').next()?.trim().parse().ok()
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

/// Verify `board` (board.star) against the KiCad project at `project` (a directory or its `.kicad_pro`).
pub fn verify(board: &Path, project: &Path, judged_by: Judged<'_>, opts: &Options) -> Verified {
    let start = Instant::now();
    let mode = if matches!(judged_by, Judged::Fast) { Mode::Fast } else { Mode::Full };
    let mut timing: BTreeMap<String, f64> = BTreeMap::new();
    let t = Instant::now();
    let spec = load(board);
    timing.insert("load".into(), ms(t));
    let mut facts = spec.facts.clone();
    let mut reads: ReadLog = spec.design.reads.clone();
    let mut verdicts = spec.verdicts.clone();
    let mut arbiter_record = None;
    let mut tools = BTreeMap::new();
    let spec_name = board.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut project_name = String::new();
    'run: {
        if spec.design.stopped {
            break 'run;
        }
        let t = Instant::now();
        let (p, pfacts) = match pcbc_ext::project::read(project) {
            Ok(x) => x,
            Err(f) => {
                facts.extend(f);
                break 'run;
            }
        };
        facts.extend(pfacts);
        reads.extend(p.reads());
        project_name = p.pro.name.clone();
        let k = match pcbc_kicad::pcb::read(&p.board_text(), &p.pcb.name) {
            Ok(k) => k,
            Err(f) => {
                facts.push(*f);
                break 'run;
            }
        };
        timing.insert("read".into(), ms(t));
        let t = Instant::now();
        let sheets: Vec<String> = std::iter::once(&p.sch).chain(p.sheets.iter()).map(|s| String::from_utf8_lossy(&s.bytes).into_owned()).collect();
        facts.extend(crate::parity::parity(&spec.design, &k, &crate::parity::sheet_references(sheets.iter().map(String::as_str))));
        let (j, r) = judged(&spec.numbers, &k);
        facts.extend(crate::hygiene::facts(&spec.design, &j, &k));
        let fast_facts = board_facts(&k, &j, &r);
        let namer = kicad_namer(&k);
        let canary = canary_reference(&k);
        // Drift: what the model's editor shows against what judges the board.
        let owned_keys = owned::compiled(&spec.design, &spec.numbers, &namer);
        match Project::parse(&String::from_utf8_lossy(&p.pro.bytes)) {
            Ok(pro) => facts.extend(owned::drift(&pro, &owned_keys, &p.pro.name)),
            Err(e) => facts.push(Fact::error("kicad.malformed", format!("{}: {e}", p.pro.name)).items([p.pro.name.clone()])),
        }
        let project_rules = rules::text(&rules::compiled(&spec, &canary, &namer, RulesFor::Project));
        let dru_name = format!("{}.kicad_dru", p.stem);
        facts.extend(rules::drift(p.dru.as_ref().map(|d| String::from_utf8_lossy(&d.bytes).into_owned()).as_deref(), &project_rules, &dru_name));
        facts.extend(setup(&spec.design, &k, &p.pcb.name));
        facts.extend(local_clearances(&spec.numbers, &k));
        timing.insert("fast".into(), ms(t));
        let arbiter = match judged_by {
            Judged::Fast => {
                facts.extend(fast_facts);
                let t = Instant::now();
                verdicts = refined(&spec, &j, &k, &pcbc_judge::verdicts::Kicad::default(), &Fill::Saved, &mut facts);
                timing.insert("verdicts".into(), ms(t));
                break 'run;
            }
            Judged::NoKicad(f) => {
                facts.push(*f);
                facts.extend(fast_facts);
                verdicts = refined(&spec, &j, &k, &pcbc_judge::verdicts::Kicad::default(), &Fill::Saved, &mut facts);
                break 'run;
            }
            Judged::Full(a) => a,
        };
        let t = Instant::now();
        let (run, mut rec) = match run_copy(&p, &k, &j, &r, &spec, &namer, &canary) {
            Ok(x) => x,
            Err(f) => {
                facts.push(*f);
                facts.extend(fast_facts);
                break 'run;
            }
        };
        for (name, bytes) in &run.files {
            reads.insert(format!("run/{name}"), pcbc_model::sha256(bytes));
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
        let tool = match a_tool(arbiter, &k, &mut facts) {
            Some(v) => v,
            None => {
                facts.extend(fast_facts);
                arbiter_record = Some(rec);
                break 'run;
            }
        };
        tools.insert(tool.tool.clone(), tool.version.clone());
        rec.tool = BTreeMap::from([(tool.tool.clone(), tool.version.clone()), ("path".to_string(), tool.path.clone())]);
        let answers = arbiter.judge(&run, opts.keep_run.as_deref());
        rec.ran = true;
        let (kfacts, kicad_info, refilled) = read_back(&answers, &k, &mut rec, &mut timing, &namer);
        facts.extend(kfacts);
        let t = Instant::now();
        match refilled {
            Some(fills) => {
                let (records, stale) = kicad::fills(&k, &fills);
                rec.fills = records;
                facts.extend(stale);
                let k2 = kicad::with_fills(&k, &fills);
                let (j2, r2) = judged(&spec.numbers, &k2);
                facts.extend(board_facts(&k2, &j2, &r2));
                verdicts = refined(&spec, &j2, &k2, &kicad_info, &Fill::Refilled(tool.version.clone()), &mut facts);
            }
            None => {
                facts.extend(fast_facts);
                verdicts = refined(&spec, &j, &k, &kicad_info, &Fill::Saved, &mut facts);
            }
        }
        timing.insert("full".into(), ms(t));
        arbiter_record = Some(rec);
    }
    pcbc_check::sort_facts(&mut facts);
    let options = BTreeMap::from([("mode".to_string(), mode.word().to_string())]);
    let stamp = Stamp::new("verify", &opts.version, &opts.build, &reads, BTreeMap::new(), options).with_tools(tools);
    let failing = verdicts.iter().any(|v| v.status == Status::Fail);
    let ok = !facts.iter().any(Fact::is_error) && !failing;
    timing.insert("total".into(), ms(start));
    let doc = document(ok, mode, &spec_name, &project_name, &facts, &verdicts, arbiter_record.as_ref(), &stamp, &timing);
    Verified { ok, mode, facts, verdicts, arbiter: arbiter_record, stamp, timing_ms: timing, doc }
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
    let newest = major(&tool.version).and_then(|m| NEWEST_READ.iter().find(|(v, _)| *v == m).map(|(_, f)| *f));
    if let Some(n) = newest.filter(|n| k.version > *n) {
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
    namer: &dyn Fn(&str) -> String,
    canary: &str,
) -> Result<(Run, ArbiterRecord), Box<Fact>> {
    let mut rec = ArbiterRecord { stem: p.stem.clone(), ..Default::default() };
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let groups = copy::groups(j, r, k, &p.stem);
    let text = p.board_text();
    let board = copy::board(&text, k, &groups)
        .map_err(|e| Box::new(Fact::error("ext.failed", format!("the run copy of {}: {e}", p.pcb.name))))?;
    let members: usize = groups.iter().map(|g| g.members.len()).sum();
    rec.groups = groups.iter().map(|g| g.name.clone()).collect();
    rec.files.push(copy::record(
        &p.pcb.name,
        Some(&p.pcb.bytes),
        board.as_bytes(),
        vec![format!("groups removed: {}", k.groups.len()), format!("groups added: {} ({members} members)", groups.len())],
    ));
    files.push((p.pcb.name.clone(), board.into_bytes()));
    let owned_keys = owned::compiled(&spec.design, &spec.numbers, namer);
    let (pro, replaced) = owned::merge(&String::from_utf8_lossy(&p.pro.bytes), &owned_keys)
        .map_err(|e| Box::new(Fact::error("kicad.malformed", format!("{}: {e}", p.pro.name)).items([p.pro.name.clone()])))?;
    rec.files.push(copy::record(&p.pro.name, Some(&p.pro.bytes), pro.as_bytes(), replaced.iter().map(|k| format!("replaced {k}")).collect()));
    files.push((p.pro.name.clone(), pro.into_bytes()));
    for s in std::iter::once(&p.sch).chain(p.sheets.iter()) {
        rec.files.push(copy::record(&s.name, Some(&s.bytes), &s.bytes, Vec::new()));
        files.push((s.name.clone(), s.bytes.clone()));
    }
    let names: BTreeSet<String> = rec.groups.iter().cloned().collect();
    let dru = rules::text(&rules::compiled(spec, canary, namer, RulesFor::Run(&names)));
    let dru_name = format!("{}.kicad_dru", p.stem);
    rec.files.push(copy::record(&dru_name, p.dru.as_ref().map(|d| d.bytes.as_slice()), dru.as_bytes(), vec!["replaced whole".into()]));
    files.push((dru_name, dru.into_bytes()));
    Ok((Run { stem: p.stem.clone(), files }, rec))
}

/// KiCad's answers read back: the facts, what the verdicts need of KiCad, and the refilled fills.
fn read_back(
    a: &Answers,
    k: &KicadBoard,
    rec: &mut ArbiterRecord,
    timing: &mut BTreeMap<String, f64>,
    namer: &dyn Fn(&str) -> String,
) -> (Vec<Fact>, pcbc_judge::verdicts::Kicad, Option<kicad::Fills>) {
    let mut facts = a.facts.clone();
    let mut info = pcbc_judge::verdicts::Kicad::default();
    let mut counts = Counts::default();
    let mut output = |name: &str, bytes: &[u8], facts: &mut Vec<Fact>| match kicad::stable(name, bytes) {
        Ok(b) => {
            rec.outputs.insert(name.into(), pcbc_model::sha256(&b));
        }
        Err(e) => facts.push(Fact::error("ext.failed", format!("kicad-cli's {name} does not read ({e}): its hash is not recorded"))),
    };
    for (name, label, r) in [("netlist.net", "kicad.netlist", &a.netlist), ("erc.json", "kicad.erc", &a.erc), ("drc.json", "kicad.drc", &a.drc)] {
        match r {
            Ok(ans) => {
                timing.insert(label.into(), (ans.ms * 1e3).round() / 1e3);
                output(name, &ans.bytes, &mut facts);
            }
            Err(f) => facts.push((**f).clone()),
        }
    }
    if let Ok(n) = &a.netlist {
        if let Err(e) = pcbc_ext::parse_netlist(&String::from_utf8_lossy(&n.bytes)) {
            facts.push(Fact::error("ext.failed", format!("kicad-cli's netlist does not read: {e}")));
        }
    }
    if let Ok(e) = &a.erc {
        match kicad::erc(&e.bytes, &mut counts) {
            Ok(f) => facts.extend(f),
            Err(f) => facts.push(*f),
        }
    }
    let mut fills = None;
    if let Ok(d) = &a.drc {
        match kicad::drc(&d.bytes, &k.file) {
            Ok(drc) => {
                facts.extend(drc.facts);
                counts.drc = drc.counts.drc;
                counts.sch_pcb = drc.counts.sch_pcb;
                counts.unconnected = drc.counts.unconnected;
                counts.canary = drc.counts.canary;
                // KiCad's names back to the design's.
                let back: BTreeMap<String, String> =
                    k.nets.iter().map(|n| (n.clone(), n.strip_prefix('/').filter(|s| namer(s) == *n).unwrap_or(n).to_string())).collect();
                info = pcbc_judge::verdicts::Kicad {
                    ran: drc.judged,
                    clearance_nets: drc.clearance_nets.iter().map(|n| back.get(n).cloned().unwrap_or_else(|| n.clone())).collect(),
                    unconnected: drc.counts.unconnected,
                };
            }
            Err(f) => facts.push(*f),
        }
        match &a.refilled {
            Ok(b) => {
                output("refilled.kicad_pcb", b, &mut facts);
                match kicad::refilled(&String::from_utf8_lossy(b), &k.file) {
                    Ok(f) => fills = Some(f),
                    Err(f) => facts.push(*f),
                }
            }
            Err(f) => facts.push((**f).clone()),
        }
    }
    rec.kicad = counts;
    (facts, info, fills)
}

/// Where an open item stands in the to-do list (§25.11): project and parity, then the board's own findings, then
/// failing verdicts, then KiCad's, then drift.
fn rank(code: &str) -> u8 {
    match code.split('.').next().unwrap_or("") {
        "project" | "kicad" | "parity" | "load" | "lang" => 0,
        "verify" => 3,
        "arbiter" => 4,
        _ => 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn document(
    ok: bool,
    mode: Mode,
    spec: &str,
    project: &str,
    facts: &[Fact],
    verdicts: &[Verdict],
    arbiter: Option<&ArbiterRecord>,
    stamp: &Stamp,
    timing: &BTreeMap<String, f64>,
) -> Value {
    let count = |s: pcbc_model::Severity| facts.iter().filter(|f| f.severity == s).count();
    let by = |s: Status| verdicts.iter().filter(|v| v.status == s).count();
    let mut open: Vec<(u8, Value)> = facts
        .iter()
        .enumerate()
        .filter(|(_, f)| f.is_error())
        .map(|(i, f)| (rank(&f.code), json!({ "kind": "fact", "code": f.code, "fact": f.message, "items": f.items, "at": f.at, "facts": [i] })))
        .collect();
    open.extend(verdicts.iter().filter(|v| v.status == Status::Fail).map(|v| {
        (2, json!({ "kind": "verdict", "req": v.req, "property": v.property, "fact": v.reason }))
    }));
    open.sort_by_key(|(r, _)| *r);
    let open: Vec<Value> = open.into_iter().enumerate().map(|(i, (_, mut v))| {
        v["rank"] = json!(i + 1);
        v
    }).collect();
    json!({
        "schema": SCHEMA,
        "ok": ok,
        "mode": mode.word(),
        "spec": spec,
        "project": project,
        "summary": {
            "requirements": verdicts.iter().map(|v| v.req.as_str()).collect::<BTreeSet<_>>().len(),
            "pass": by(Status::Pass),
            "fail": by(Status::Fail),
            "not_checked": by(Status::NotChecked),
            "errors": count(pcbc_model::Severity::Error),
            "warnings": count(pcbc_model::Severity::Warning),
            "notes": count(pcbc_model::Severity::Note),
            "regressions": 0,
        },
        "open": open,
        "verdicts": verdicts,
        "facts": facts,
        "arbiter": arbiter,
        "baseline": Value::Null,
        "stamp": stamp,
        "timing_ms": timing,
    })
}

/// The record's text: the document, `timing_ms` and all, as pretty JSON with a final newline.
pub fn record_text(doc: &Value) -> String {
    serde_json::to_string_pretty(doc).unwrap_or_default() + "\n"
}

/// Write the record into the project, replaced whole under the lock: `<project>/.pcbc/verify/<mode>.json`.
pub fn write_record(project_dir: &Path, mode: Mode, doc: &Value) -> Result<PathBuf, Box<Fact>> {
    let name = format!(".pcbc/verify/{}.json", mode.word());
    let text = record_text(doc);
    let written = pcbc_ext::record::replace_whole(project_dir, "verify", &[(name.as_str(), text.as_bytes())])?;
    Ok(written.into_iter().next().unwrap_or_default())
}

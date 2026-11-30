//! `pcbc place` as a stage (docs/rust-architecture.md §18.7): the board, its layout core and its schematic core loaded,
//! the board checked and compiled, the parts placed (`pcbc-place`), the placed board judged by KiCad (DRC with the
//! generated `.kicad_dru`, schematic parity against the sheet `pcbc sch` draws from the same inputs), and the files
//! replaced whole under `layout/<board>/placed/`. The command line prints what `run` returns.

use pcbc_ext::{BoardFiles, DrcReport, Input, KicadCli, Runner, ToolVersion};
use pcbc_model::{Fact, Stamp, Verdict};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// What the place stage is asked to do.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Have KiCad judge the placed board (`--no-kicad` turns it off).
    pub kicad: bool,
}

impl Options {
    pub fn stamp(&self) -> BTreeMap<String, String> {
        BTreeMap::from([("kicad".to_string(), if self.kicad { "yes" } else { "no" }.to_string())])
    }
}

/// What judges a board: KiCad, or a stand-in in a test. `refill`: fill the zones first (a board with copper).
pub trait BoardJudge {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>>;
    fn drc(&self, files: &BoardFiles<'_>, parity: bool, refill: bool) -> Result<DrcReport, Box<Fact>>;
}

impl BoardJudge for KicadCli {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
        self.version()
    }
    fn drc(&self, files: &BoardFiles<'_>, parity: bool, refill: bool) -> Result<DrcReport, Box<Fact>> {
        if refill {
            self.pcb_drc_filled(files, parity)
        } else {
            self.pcb_drc(files, parity)
        }
    }
}

/// Which stage KiCad judges for: its facts' codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judged {
    Place,
    Route,
}

/// A DRC finding as a fact of its stage.
fn drc_fact(stage: Judged, error: bool, m: String) -> Fact {
    match (stage, error) {
        (Judged::Place, true) => Fact::error("place.drc", m),
        (Judged::Place, false) => Fact::warning("place.drc", m),
        (Judged::Route, true) => Fact::error("route.drc", m),
        (Judged::Route, false) => Fact::warning("route.drc", m),
    }
}

fn parity_fact(stage: Judged, error: bool, m: String) -> Fact {
    match (stage, error) {
        (Judged::Place, true) => Fact::error("place.parity", m),
        (Judged::Place, false) => Fact::warning("place.parity", m),
        (Judged::Route, true) => Fact::error("route.parity", m),
        (Judged::Route, false) => Fact::warning("route.parity", m),
    }
}

/// KiCad's judgement, counted.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct BoardReport {
    pub checked: bool,
    pub errors: usize,
    pub warnings: usize,
    /// `severity:kind` → count.
    pub by_kind: BTreeMap<String, usize>,
    /// Unconnected items: no copper is laid yet, so they are counted, never facts (route's).
    pub unconnected: usize,
    /// Schematic parity findings, and whether parity was run.
    pub parity: Option<usize>,
    /// Of the `lib_footprint_mismatch` findings, those on a footprint whose library silk the silk pass left out, cut or
    /// widened.
    pub left_out: usize,
}

/// The files KiCad is handed for a placed board: the board, its project and rules, the sheet (named for the project)
/// with its library and table, and the parts' footprints as a project library (so KiCad compares each footprint with
/// its library's).
pub fn board_files(out: &pcbc_place::Output, sheet: Option<&pcbc_sch::Output>) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("layout.kicad_pcb".into(), out.board.clone().into_bytes()),
        ("layout.kicad_pro".into(), out.project.clone().into_bytes()),
        ("layout.kicad_dru".into(), out.dru.clone().into_bytes()),
    ];
    if let Some(s) = sheet {
        files.push((pcbc_kicad::board::SHEET_FILE.into(), s.sheet.clone().into_bytes()));
        files.push((pcbc_sch::LIBRARY_FILE.into(), s.library.clone().into_bytes()));
        files.push(("sym-lib-table".into(), s.sym_lib_table.clone().into_bytes()));
    }
    files.extend(board_library(out));
    files
}

/// The board's footprint library as the stage writes it beside the board: every footprint the board names (the parts'
/// lands and the fiducials'), each as its library draws it, and the table that names the library `pcbc`.
pub fn board_library(out: &pcbc_place::Output) -> Vec<(String, Vec<u8>)> {
    let mut libs: BTreeMap<String, String> = BTreeMap::new();
    for p in &out.prims {
        if let pcbc_model::layout::BoardPrim::Footprint(f) = p {
            libs.entry(f.lib_id.trim_start_matches("pcbc:").to_string()).or_insert_with(|| f.source.clone());
        }
    }
    let mut files: Vec<(String, Vec<u8>)> = libs
        .into_iter()
        .filter_map(|(name, source)| {
            out.library.get(&source).map(|t| (format!("pcbc.pretty/{name}.kicad_mod"), t.clone().into_bytes()))
        })
        .collect();
    files.push(("fp-lib-table".into(), pcbc_sch::FP_LIB_TABLE.as_bytes().to_vec()));
    files
}

/// KiCad's silk items, each a fab limit the generated `.kicad_dru` states (`pcbc_place::placement_rules`) or KiCad's
/// text minimums from the profile (`project_text`): KiCad rates them warnings by default.
const SILK_LIMITS: &[&str] = &["silk_overlap", "silk_over_copper", "silk_edge_clearance", "text_height", "text_thickness"];

/// KiCad's judgement of a placed board: each DRC violation a fact (`place.drc`, KiCad's severity), each parity finding
/// a fact (`place.parity`), unconnected items counted.
pub fn judge(out: &pcbc_place::Output, sheet: Option<&pcbc_sch::Output>, j: &dyn BoardJudge) -> (Vec<Fact>, BoardReport, BTreeMap<String, String>) {
    judge_files(&board_files(out, sheet), &out.prims, sheet.is_some(), j, Judged::Place)
}

/// KiCad's net names in KiCad's findings read back as the design's (`names`: the design's name → KiCad's, a Pair
/// member's KiCad pair name), so every report names the design's nets (direction §0.7).
pub fn design_names(facts: &mut [Fact], names: &BTreeMap<String, String>) {
    let back: Vec<(String, String)> = names.iter().filter(|(d, k)| d != k).map(|(d, k)| (k.clone(), d.clone())).collect();
    let map = |s: &mut String| {
        for (k, d) in &back {
            for (o, c) in [('[', ']'), ('(', ')')] {
                let from = format!("{o}{k}{c}");
                if s.contains(&from) {
                    *s = s.replace(&from, &format!("{o}{d}{c}"));
                }
            }
        }
    };
    for f in facts {
        map(&mut f.message);
        f.items.iter_mut().for_each(map);
    }
}

/// KiCad's judgement of a board's files: each DRC violation a fact of `stage` (KiCad's severity; a silk limit an
/// error), each parity finding one, and for a routed board each unconnected item an error (`route.unconnected`: no
/// board ships open); a placed board counts them (no copper yet).
pub fn judge_files(
    owned: &[(String, Vec<u8>)],
    prims: &[pcbc_model::layout::BoardPrim],
    with_sheet: bool,
    j: &dyn BoardJudge,
    stage: Judged,
) -> (Vec<Fact>, BoardReport, BTreeMap<String, String>) {
    let mut facts = Vec::new();
    let mut tools = BTreeMap::new();
    match j.tool() {
        Ok(v) => {
            tools.insert(v.tool, v.version);
        }
        Err(f) => facts.push(*f),
    }
    let files = BoardFiles {
        board: "layout.kicad_pcb",
        files: owned.iter().map(|(n, b)| Input { name: n.as_str(), bytes: b.as_slice() }).collect(),
    };
    let mut report = BoardReport::default();
    // The footprints whose library silk the silk pass left out, cut or widened: KiCad reads each as not matching its
    // library.
    let changed: BTreeMap<String, String> = prims
        .iter()
        .filter_map(|p| match p {
            pcbc_model::layout::BoardPrim::Footprint(f) if !f.omit.is_empty() || !f.cut.is_empty() => {
                let list = |v: Vec<u32>| v.iter().map(u32::to_string).collect::<Vec<_>>().join(", #");
                let mut parts = Vec::new();
                if !f.omit.is_empty() {
                    parts.push(format!("#{} left out", list(f.omit.clone())));
                }
                if !f.cut.is_empty() {
                    parts.push(format!("#{} printed cut or widened", list(f.cut.iter().map(|c| c.index).collect())));
                }
                Some((f.reference.clone(), parts.join("; ")))
            }
            _ => None,
        })
        .collect();
    match j.drc(&files, with_sheet, stage == Judged::Route) {
        Ok(r) => {
            report.checked = true;
            report.unconnected = r.unconnected;
            // The canary: present when KiCad read the rules file (it drops a file it cannot parse, silently).
            let canary = format!("rule '{}'", pcbc_kicad::dru::CANARY);
            let wrote = owned.iter().any(|(n, b)| n == "layout.kicad_dru" && String::from_utf8_lossy(b).contains(pcbc_kicad::dru::CANARY));
            if wrote && !r.violations.iter().any(|v| v.description.contains(&canary)) {
                report.checked = false;
                facts.push(match stage {
                    Judged::Place => Fact::error("place.rules_dropped", "KiCad's report lacks the canary rule: it did not read layout.kicad_dru, so none of its rules was judged"),
                    Judged::Route => Fact::error("route.rules_dropped", "KiCad's report lacks the canary rule: it did not read layout.kicad_dru, so none of its rules was judged"),
                });
            }
            for v in r.violations.iter().filter(|v| !v.description.contains(&canary)) {
                *report.by_kind.entry(format!("{}:{}", v.severity, v.kind)).or_default() += 1;
                let mut m = format!("KiCad DRC {}: {} ({})", v.kind, v.description, v.items.join("; "));
                if v.kind == "lib_footprint_mismatch" {
                    let left = changed.iter().find(|(r, _)| v.items.iter().any(|i| i == &format!("Footprint {r}")));
                    if let Some((r, what)) = left {
                        m.push_str(&format!(
                            ": {r}'s library silk drawing(s) {what} by the silk pass (place.library_silk, place.mark_left_out, place.outline_yield)"
                        ));
                        report.left_out += 1;
                    }
                }
                // A silk item KiCad rates a warning breaks a fab limit the generated rules hold: direction §4c fails
                // on any (round 5: they could not fail the stage).
                let fab_limit = SILK_LIMITS.contains(&v.kind.as_str());
                if fab_limit && v.severity != "error" {
                    m.push_str(" (a fab limit: an error whatever KiCad's severity)");
                }
                let error = v.severity == "error" || fab_limit;
                if error {
                    report.errors += 1;
                } else {
                    report.warnings += 1;
                }
                facts.push(drc_fact(stage, error, m).items(v.items.clone()));
            }
            if with_sheet {
                report.parity = Some(r.parity.len());
                for v in &r.parity {
                    let m = format!("KiCad schematic parity {}: {} ({})", v.kind, v.description, v.items.join("; "));
                    facts.push(parity_fact(stage, v.severity == "error", m).items(v.items.clone()));
                }
            }
            if stage == Judged::Route {
                for v in &r.unconnected_items {
                    facts.push(
                        Fact::error("route.unconnected", format!("KiCad: {} ({})", v.description, v.items.join("; "))).items(v.items.clone()),
                    );
                }
            }
        }
        Err(f) => facts.push(*f),
    }
    (facts, report, tools)
}

/// One run of the stage.
pub struct PlaceRun {
    pub facts: Vec<Fact>,
    pub verdicts: Vec<Verdict>,
    pub record: Option<pcbc_place::Record>,
    pub kicad: BoardReport,
    pub files: Vec<String>,
    pub stamp: Stamp,
}

impl PlaceRun {
    pub fn ok(&self) -> bool {
        pcbc_place::ok(&self.facts)
    }
}

/// The board, checked and compiled, placed: what both the stage and the move engine start from.
pub struct Loaded {
    pub design: pcbc_model::Design,
    pub compiled: Option<pcbc_model::compiled::Compiled>,
    pub verdicts: Vec<Verdict>,
    pub layout: pcbc_lang::LayoutLoad,
    pub sch: pcbc_lang::SchLoad,
    pub facts: Vec<Fact>,
    pub title: String,
    /// The circuit does not load clean: nothing is placed.
    pub stopped: bool,
}

/// Load a board for placing: the design, check and compile, the layout and schematic cores.
pub fn load(board: &Path) -> Loaded {
    let design = pcbc_lang::load_board(board);
    let mut facts = pcbc_check::circuit_facts(&design);
    let stopped = facts.iter().any(Fact::is_error) || design.stopped;
    let report = pcbc_check::check(&design);
    let (compiled, verdicts) = match pcbc_compile::compile(&design, &report.verdicts, &report.unresolved) {
        Some(o) => (Some(o.compiled), o.verdicts),
        None => (None, report.verdicts.clone()),
    };
    let layout = pcbc_lang::load_layout(board);
    facts.extend(layout.facts.iter().cloned());
    let sch = pcbc_lang::load_schematic(board);
    let title = board.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "board".into());
    Loaded { design, compiled, verdicts, layout, sch, facts, title, stopped }
}

/// The fab profile's fiducial land from pcbc's standard library, when its rule names one pcbc vendors.
pub fn fiducial_land(design: &pcbc_model::Design) -> Option<pcbc_place::FiducialLand> {
    let r = design.board.as_ref()?.fab.assembly.as_ref()?.fiducials.as_ref()?;
    let file = pcbc_lang::fiducial_land(r.copper_mm, r.mask_mm)?;
    Some(pcbc_place::FiducialLand { text: pcbc_lang::stdlib_footprint(&file)?.to_string(), file })
}

/// Place `board`, judge it, and replace its files under `layout/<board>/placed/` whole.
pub fn run(board: &Path, opts: &Options, version: &str, build: &str) -> PlaceRun {
    let l = load(board);
    let mut facts = l.facts.clone();
    let mut reads = l.design.reads.clone();
    reads.extend(l.layout.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    reads.extend(l.sch.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    let out_dir = board.parent().unwrap_or(Path::new(".")).join("layout").join(&l.title).join("placed");
    let mut files = Vec::new();
    let mut kicad = BoardReport::default();
    let mut tools = BTreeMap::new();
    let mut record = None;
    let mut verdicts = l.verdicts.clone();
    if l.stopped {
        facts.push(Fact::error(
            "place.not_placed",
            "the circuit does not load clean (the errors above): nothing is placed",
        ));
    } else {
        // The sheet as `pcbc sch` draws it from the same inputs: KiCad's names for its nets, and parity.
        let sheet = l.sch.power.as_ref().map(|p| {
            pcbc_sch::draw(&pcbc_sch::Inputs {
                design: &l.design,
                core: &l.sch.core,
                power: [&p.ground, &p.supply, &p.flag],
                title: &l.title,
            })
        });
        let out = pcbc_place::place(&pcbc_place::Input {
            design: &l.design,
            compiled: l.compiled.as_ref(),
            verdicts: &l.verdicts,
            core: &l.layout.core,
            title: &l.title,
            fiducial_land: fiducial_land(&l.design),
            net_names: sheet.as_ref().map(|s| pcbc_sch::kicad_net_names(&s.prims, &l.design)),
            objective: None,
        });
        facts.extend(out.facts.iter().cloned());
        verdicts = out.verdicts.clone();
        if opts.kicad {
            match KicadCli::find() {
                Err(f) => facts.push(*f),
                Ok(cli) => {
                    let (mut jf, report, t) = judge(&out, sheet.as_ref(), &cli);
                    design_names(&mut jf, &out.placed.net_names);
                    facts.extend(jf);
                    kicad = report;
                    tools = t;
                }
            }
        }
        let library = board_library(&out);
        let mut written: Vec<(&str, &[u8])> = vec![
            ("layout.gen.star", out.gen.as_bytes()),
            ("layout.kicad_pcb", out.board.as_bytes()),
            ("layout.kicad_dru", out.dru.as_bytes()),
            ("layout.kicad_pro", out.project.as_bytes()),
        ];
        written.extend(library.iter().map(|(n, b)| (n.as_str(), b.as_slice())));
        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            facts.push(Fact::error("stage.write", format!("creating {}: {e}", out_dir.display())));
        } else {
            match pcbc_ext::record::replace_whole(&out_dir, "place", &written) {
                Ok(paths) => files = paths.iter().map(|p| p.display().to_string()).collect(),
                Err(f) => facts.push(*f),
            }
            if pcbc_place::ok(&facts) {
                if let Err(f) = pcbc_ext::record::keep_ok(&out_dir, "place", &written) {
                    facts.push(*f);
                }
            }
        }
        record = Some(out.record);
    }
    pcbc_check::sort_facts(&mut facts);
    let stamp = Stamp::new("place", version, build, &reads, BTreeMap::new(), opts.stamp()).with_tools(tools);
    PlaceRun { facts, verdicts, record, kicad, files, stamp }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcbc_ext::DrcItem;

    struct Fake(Vec<DrcItem>);

    impl BoardJudge for Fake {
        fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
            Ok(ToolVersion { tool: "kicad-cli".into(), version: "x".into(), path: String::new() })
        }
        fn drc(&self, _: &BoardFiles<'_>, _: bool, _: bool) -> Result<DrcReport, Box<Fact>> {
            Ok(DrcReport { violations: self.0.clone(), ..Default::default() })
        }
    }

    fn item(kind: &str, severity: &str) -> DrcItem {
        DrcItem { severity: severity.into(), kind: kind.into(), description: "d".into(), items: vec!["Footprint R1".into()], at: Vec::new(), uuids: Vec::new() }
    }

    /// A report without the canary means KiCad dropped the rules file: a fact, and nothing passes on its rules; the
    /// canary itself is never a finding. Fails when the canary is not looked for.
    #[test]
    fn a_report_without_the_canary_is_rules_dropped() {
        let dru = pcbc_kicad::dru::dru_text("t", &[pcbc_kicad::dru::Rule::canary("R1")]).into_bytes();
        let files = vec![("layout.kicad_dru".to_string(), dru)];
        let (facts, report, _) = judge_files(&files, &[], false, &Fake(vec![item("silk_overlap", "warning")]), Judged::Route);
        assert!(facts.iter().any(|f| f.code == "route.rules_dropped") && !report.checked, "{facts:#?}");
        let canary = DrcItem {
            severity: "warning".into(),
            kind: "assertion_failure".into(),
            description: "Assertion failure (rule 'pcbc_canary')".into(),
            items: vec!["Footprint R1".into()],
            at: Vec::new(),
            uuids: Vec::new(),
        };
        let (facts, report, _) = judge_files(&files, &[], false, &Fake(vec![canary]), Judged::Route);
        assert!(facts.iter().all(|f| f.code != "route.rules_dropped" && f.code != "route.drc") && report.checked, "{facts:#?}");
    }

    /// A silk item KiCad rates a warning is an error at place (a fab limit, direction §4c "fail on any"); a library
    /// mismatch stays a warning. Fails when KiCad's severity decides alone.
    #[test]
    fn a_silk_fab_limit_fails_the_stage_whatever_kicads_severity() {
        let out = pcbc_place::place(&pcbc_place::Input {
            design: &pcbc_model::Design::default(),
            compiled: None,
            verdicts: &[],
            core: &pcbc_model::layout::LayoutCore::default(),
            title: "t",
            fiducial_land: None,
            net_names: None,
            objective: None,
        });
        let (facts, report, _) = judge(&out, None, &Fake(vec![item("silk_overlap", "warning"), item("lib_footprint_mismatch", "warning")]));
        let drc: Vec<&Fact> = facts.iter().filter(|f| f.code == "place.drc").collect();
        assert_eq!(drc.len(), 2);
        assert!(drc.iter().any(|f| f.is_error() && f.message.contains("silk_overlap")), "{drc:#?}");
        assert!(drc.iter().any(|f| !f.is_error() && f.message.contains("lib_footprint_mismatch")), "{drc:#?}");
        assert_eq!((report.errors, report.warnings), (1, 1));
    }
}

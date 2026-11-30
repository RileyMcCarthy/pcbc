//! `pcbc sch` as a stage: the board and its schematic core loaded, the sheet drawn (`pcbc-sch`), judged by KiCad
//! (netlist, ERC, its own drawing's text boxes for the readability score, docs/rust-architecture.md §15.4), and its
//! files replaced whole. The command line prints what `run` returns; the tests judge a sheet with `judge`.

use pcbc_ext::{ErcItem, Input, KicadCli, Runner, SheetFiles, ToolVersion};
use pcbc_model::{Fact, Stamp};
use pcbc_sch::Readability;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// What the sheet stage is asked to do.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Have KiCad judge the sheet (`--no-kicad` turns it off; the readability is then the font model's).
    pub kicad: bool,
}

impl Options {
    /// The options as a stamp records them: a run with KiCad and one without report different readability.
    pub fn stamp(&self) -> BTreeMap<String, String> {
        BTreeMap::from([("kicad".to_string(), if self.kicad { "yes" } else { "no" }.to_string())])
    }
}

/// A sheet's nets as the stage compares them with the board's: net name (a root-sheet label's leading `/` dropped) →
/// its `(reference, pin)` nodes.
pub type Netlist = BTreeMap<String, BTreeSet<(String, String)>>;

/// What judges a drawn sheet: KiCad, or a stand-in in a test.
pub trait SheetJudge {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>>;
    fn netlist(&self, files: &SheetFiles<'_>) -> Result<Netlist, Box<Fact>>;
    fn erc(&self, files: &SheetFiles<'_>) -> Result<Vec<ErcItem>, Box<Fact>>;
    fn svg(&self, files: &SheetFiles<'_>) -> Result<String, Box<Fact>>;
}

impl SheetJudge for KicadCli {
    fn tool(&self) -> Result<ToolVersion, Box<Fact>> {
        self.version()
    }
    fn netlist(&self, files: &SheetFiles<'_>) -> Result<Netlist, Box<Fact>> {
        let export = pcbc_ext::circuit::export(self, files)?;
        let netlist = pcbc_kicad::netlist::read(&export.text).map_err(|e| Box::new(Fact::error("sch.export_failed", format!("KiCad's netlist export of {} does not read: {e}", files.sheet))))?;
        Ok(netlist.nodes_by_name().into_iter().map(|(n, nodes)| (n.strip_prefix('/').map(str::to_string).unwrap_or(n), nodes)).collect())
    }
    fn erc(&self, files: &SheetFiles<'_>) -> Result<Vec<ErcItem>, Box<Fact>> {
        self.sch_erc(files)
    }
    fn svg(&self, files: &SheetFiles<'_>) -> Result<String, Box<Fact>> {
        self.sch_svg(files)
    }
}

/// KiCad's ERC, counted.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ErcSummary {
    pub errors: usize,
    pub warnings: usize,
    /// `severity:kind` → count.
    pub by_kind: BTreeMap<String, usize>,
}

/// What KiCad said of the sheet; a part it could not say is None, with its fact.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct KicadReport {
    pub checked: bool,
    /// `equal`, or `differs` (each difference a `sch.netlist` fact).
    pub netlist: Option<String>,
    pub erc: Option<ErcSummary>,
    /// How many of the sheet's texts were matched to a box in KiCad's drawing.
    pub svg_texts_matched: Option<usize>,
}

/// KiCad's judgement of a drawn sheet.
pub struct Judged {
    /// The netlist differences, the ERC findings, and the judge's own failures.
    pub facts: Vec<Fact>,
    /// The readability scored on KiCad's text boxes, when its drawing was read.
    pub readability: Option<Readability>,
    pub report: KicadReport,
    pub tools: BTreeMap<String, String>,
}

/// The files of a drawn sheet, as KiCad is given them and as the stage writes them: the sheet, its project, and the
/// project's own symbol and footprint libraries with their tables (no user library is read).
pub fn sheet_files(out: &pcbc_sch::Output) -> Vec<(String, &[u8])> {
    let mut files = vec![
        ("schematic.kicad_sch".to_string(), out.sheet.as_bytes()),
        (pcbc_sch::LIBRARY_FILE.to_string(), out.library.as_bytes()),
        ("sym-lib-table".to_string(), out.sym_lib_table.as_bytes()),
        ("schematic.kicad_pro".to_string(), out.project.as_bytes()),
        ("fp-lib-table".to_string(), pcbc_sch::FP_LIB_TABLE.as_bytes()),
    ];
    files.extend(out.footprints.iter().map(|(n, t)| (format!("pcbc.pretty/{n}.kicad_mod"), t.as_bytes())));
    files
}

/// Judge a drawn sheet: KiCad's netlist against the board's (`sch.netlist`), its ERC (`sch.erc`), and the
/// readability scored again on the text boxes KiCad drew.
pub fn judge(out: &pcbc_sch::Output, j: &dyn SheetJudge) -> Judged {
    let mut facts = Vec::new();
    let mut tools = BTreeMap::new();
    match j.tool() {
        Ok(v) => {
            tools.insert(v.tool, v.version);
        }
        Err(f) => facts.push(*f),
    }
    let owned = sheet_files(out);
    let inputs: Vec<Input<'_>> = owned.iter().map(|(name, bytes)| Input { name: name.as_str(), bytes }).collect();
    let files = SheetFiles { sheet: "schematic.kicad_sch", files: inputs };
    let mut report = KicadReport { checked: true, ..Default::default() };
    match j.netlist(&files) {
        Ok(actual) => {
            let printed: BTreeMap<String, String> = out.board.nets.iter().filter(|n| n.label != n.name).map(|n| (n.name.clone(), n.label.clone())).collect();
            let diffs = pcbc_sch::compare_netlists(&out.expected, &actual, &printed);
            report.netlist = Some(if diffs.is_empty() { "equal" } else { "differs" }.into());
            facts.extend(diffs);
        }
        Err(f) => facts.push(*f),
    }
    match j.erc(&files) {
        Ok(items) => {
            let rows: Vec<(String, String, String, Vec<String>)> = items
                .iter()
                .map(|i| (i.severity.clone(), i.kind.clone(), i.description.clone(), i.items.clone()))
                .collect();
            let ef = pcbc_sch::erc_facts(&rows);
            let mut s = ErcSummary { errors: ef.iter().filter(|f| f.is_error()).count(), ..Default::default() };
            s.warnings = ef.len() - s.errors;
            for i in &items {
                *s.by_kind.entry(format!("{}:{}", i.severity, i.kind)).or_default() += 1;
            }
            report.erc = Some(s);
            facts.extend(ef);
        }
        Err(f) => facts.push(*f),
    }
    let mut readability = None;
    match j.svg(&files) {
        Ok(svg) => {
            let paper = pcbc_model::sch::Paper::parse(&out.header.paper).unwrap_or(pcbc_model::sch::Paper::A4);
            let (v, matched) = pcbc_sch::score::score(&out.board, &out.prims, paper, &out.members, Some(&svg));
            report.svg_texts_matched = Some(matched);
            readability = Some(v);
        }
        Err(f) => facts.push(*f),
    }
    // KiCad's names (a Pair member's KiCad pair name) read back as the design's.
    let names: BTreeMap<String, String> = out.board.nets.iter().map(|n| (n.name.clone(), n.label.clone())).collect();
    crate::place::design_names(&mut facts, &names);
    Judged { facts, readability, report, tools }
}

/// One run of the stage.
pub struct SchRun {
    pub facts: Vec<Fact>,
    pub readability: Option<Readability>,
    pub kicad: KicadReport,
    /// The files written.
    pub files: Vec<String>,
    pub stamp: Stamp,
}

impl SchRun {
    pub fn ok(&self) -> bool {
        pcbc_sch::ok(&self.facts)
    }
}

/// gen's readability line made the final one (KiCad's text boxes when it judged the sheet), so gen and the stage's
/// record never disagree.
fn with_readability(gen: &str, r: &Readability) -> String {
    let mut out = String::with_capacity(gen.len());
    let mut done = false;
    for l in gen.split_inclusive('\n') {
        if !done && l.starts_with("# readability: ") {
            out.push_str(&format!("# readability: {}\n", r.line()));
            done = true;
        } else {
            out.push_str(l);
        }
    }
    out
}

/// Draw `board`'s sheet, judge it, and replace its files under `layout/<board>/` whole.
pub fn run(board: &Path, opts: &Options, version: &str, build: &str) -> SchRun {
    let design = pcbc_lang::load_board(board);
    let mut facts = pcbc_check::circuit_facts(&design);
    let circuit_errors = facts.iter().any(Fact::is_error);
    let load = pcbc_lang::load_schematic(board);
    facts.extend(load.facts.iter().cloned());
    let mut reads = design.reads.clone();
    reads.extend(load.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    let title = board.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "board".into());
    let out_dir = board.parent().unwrap_or(Path::new(".")).join("layout").join(&title);
    let mut files = Vec::new();
    let mut readability = None;
    let mut kicad = KicadReport::default();
    let mut tools = BTreeMap::new();
    if circuit_errors || design.stopped {
        facts.push(Fact::error(
            "sch.not_drawn",
            "the circuit does not load clean (the errors above): the sheet is not drawn",
        ));
    } else if let Some(power) = &load.power {
        let out = pcbc_sch::draw(&pcbc_sch::Inputs {
            design: &design,
            core: &load.core,
            power: [&power.ground, &power.supply, &power.flag],
            title: &title,
        });
        facts.extend(out.facts.iter().cloned());
        let mut vector = out.readability.clone();
        if opts.kicad {
            match KicadCli::find() {
                Err(f) => facts.push(*f),
                Ok(cli) => {
                    let j = judge(&out, &cli);
                    facts.extend(j.facts);
                    if let Some(v) = j.readability {
                        // The numbers KiCad's drawing gives replace the model's.
                        facts.retain(|f| !pcbc_sch::READABILITY_CODES.contains(&f.code.as_str()));
                        pcbc_sch::readability_facts(&v, &out.board, &mut facts);
                        vector = v;
                    }
                    kicad = j.report;
                    tools = j.tools;
                }
            }
        }
        let gen = with_readability(&out.gen, &vector);
        let mut owned = sheet_files(&out);
        owned.insert(1, ("schematic.gen.star".to_string(), gen.as_bytes()));
        let written: Vec<(&str, &[u8])> = owned.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            facts.push(Fact::error("stage.write", format!("creating {}: {e}", out_dir.display())));
        } else {
            match pcbc_ext::record::replace_whole(&out_dir, "sch", &written) {
                Ok(paths) => files = paths.iter().map(|p| p.display().to_string()).collect(),
                Err(f) => facts.push(*f),
            }
            if pcbc_sch::ok(&facts) {
                if let Err(f) = pcbc_ext::record::keep_ok(&out_dir, "sch", &written) {
                    facts.push(*f);
                }
            }
        }
        readability = Some(vector);
    }
    pcbc_check::sort_facts(&mut facts);
    let stamp = Stamp::new("sch", version, build, &reads, BTreeMap::new(), opts.stamp()).with_tools(tools);
    SchRun { facts, readability, kicad, files, stamp }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gens_readability_line_is_replaced_by_the_final_one() {
        let r = Readability { hard: 0, paper: "A4".into(), labels: 3, ..Default::default() };
        let gen = "# head\n# readability: hard 9\nSchSheet(paper=\"A4\")\n";
        let out = with_readability(gen, &r);
        assert!(out.contains(&format!("# readability: {}\n", r.line())), "{out}");
        assert!(!out.contains("hard 9"));
        assert!(out.ends_with("SchSheet(paper=\"A4\")\n"));
    }

    #[test]
    fn the_stamp_records_whether_kicad_judged() {
        assert_eq!(Options { kicad: false }.stamp()["kicad"], "no");
        assert_eq!(Options { kicad: true }.stamp()["kicad"], "yes");
    }
}

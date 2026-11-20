//! The schematic stage (docs/rust-architecture.md §15): the sheet laid out from the netlist around the decisions of
//! `schematic.core.star`, written through one writer (`pcbc_kicad::sheet`), with every lock line and every drawn
//! primitive in `schematic.gen.star`.
//!
//! The crate is pure: it takes the design, the core's decisions and the power symbols, and returns the files' text,
//! the readability numbers and the facts. Reading the board and core is `pcbc-lang`'s, running KiCad to validate the
//! sheet is `pcbc-ext`'s, and writing the files is the caller's.
//!
//! Pipeline: the circuit as sheet symbols (`net`) → the core's lines resolved (`locks`) → regions and their grid cells
//! (`regions`) → each region drawn alone in its own frame (`layout`) → the regions packed on the paper (`pack`) → the
//! primitives, the library and gen's lock lines (`emit`) → the readability numbers recomputed from the primitives
//! (`score`).

pub mod bins;
pub mod emit;
pub mod font;
pub mod geom;
pub mod groups;
pub mod layout;
pub mod locks;
pub mod net;
pub mod occ;
pub mod pack;
pub mod regions;
pub mod score;

use pcbc_model::prim::{Prim, SheetHeader, SHEET_VERSION};
use pcbc_model::sch::{SchCore, SHEET_WIRE_MM};
use pcbc_model::{Design, Fact, Severity, SymbolDef};
use std::collections::{BTreeMap, BTreeSet};

pub use score::Readability;

/// What the stage draws from.
pub struct Inputs<'a> {
    pub design: &'a Design,
    pub core: &'a SchCore,
    /// KiCad's ground, supply and PWR_FLAG symbols.
    pub power: [&'a SymbolDef; 3],
    /// The sheet's title (the board's name).
    pub title: &'a str,
}

/// What the stage gives back: every file's text, the numbers, the facts.
pub struct Output {
    pub facts: Vec<Fact>,
    pub header: SheetHeader,
    pub prims: Vec<Prim>,
    /// `schematic.kicad_sch`.
    pub sheet: String,
    /// `schematic.gen.star`.
    pub gen: String,
    /// The project library (`pcbc.kicad_sym`), the project's `sym-lib-table` and `schematic.kicad_pro`: what lets
    /// KiCad find every symbol the sheet uses, whatever the user's own libraries.
    pub library: String,
    pub sym_lib_table: String,
    pub project: String,
    pub readability: Readability,
    /// The board's netlist as the sheet must carry it: net → (reference, pad).
    pub expected: BTreeMap<String, BTreeSet<(String, String)>>,
    /// Region name → its members' keys (the score reads which bodies belong in which frame).
    pub members: BTreeMap<String, Vec<String>>,
    pub board: net::Board,
    /// Every footprint a symbol's Footprint field names (`pcbc:<name>`), by name, with its text: KiCad is handed them as
    /// the project's footprint library, so its ERC finds what each field links to.
    pub footprints: BTreeMap<String, String>,
}

/// The project footprint library's table (`fp-lib-table`): the library `pcbc` in the project's `pcbc.pretty/`.
pub const FP_LIB_TABLE: &str =
    "(fp_lib_table\n\t(version 7)\n\t(lib (name \"pcbc\") (type \"KiCad\") (uri \"${KIPRJMOD}/pcbc.pretty\") (options \"\") (descr \"\"))\n)\n";

pub const LIBRARY_FILE: &str = "pcbc.kicad_sym";
/// The project the sheet is written for (`schematic.kicad_pro`): its symbols' instances name it.
pub const PROJECT: &str = "schematic";

/// The name KiCad's netlist gives each net the sheet draws: a power symbol's Value (`GND`) or a global label's text
/// (`SW`), with no sheet path, a power symbol winning where a net carries both. The board names its pads' nets the
/// same, so KiCad's schematic parity reads one project.
pub fn kicad_net_names(prims: &[pcbc_model::prim::Prim], design: &Design) -> BTreeMap<String, String> {
    use pcbc_model::prim::Prim;
    // A label prints a Pair member's KiCad pair name (`pcbc_model::pairs`): read back to the design's net.
    let (labels, _) = pcbc_model::pairs::pair_labels(design);
    let net_of: BTreeMap<&str, &str> = labels.iter().map(|(n, l)| (l.as_str(), n.as_str())).collect();
    let mut out = BTreeMap::new();
    for p in prims {
        if let Prim::Label(l) = p {
            let net = net_of.get(l.text.as_str()).map_or_else(|| l.text.clone(), |n| n.to_string());
            out.entry(net).or_insert_with(|| l.text.clone());
        }
    }
    for p in prims {
        if let Prim::Symbol(s) = p {
            let field = |n: &str| s.fields.iter().find(|f| f.name == n).map(|f| f.value.as_str());
            if field("Reference").is_some_and(|r| r.starts_with("#PWR")) {
                if let Some(v) = field("Value") {
                    out.insert(v.to_string(), v.to_string());
                }
            }
        }
    }
    out
}

/// The netlist the sheet must carry: every bound pin's pads, by net.
pub fn expected_nets(design: &Design) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let mut out: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        for (pin, net) in &inst.pins {
            if let Some(p) = part.pin(pin) {
                for pad in &p.pads {
                    out.entry(net.clone()).or_default().insert((inst.reference.clone(), pad.clone()));
                }
            }
        }
    }
    out
}

/// Lay the sheet out and write it.
pub fn draw(inp: &Inputs<'_>) -> Output {
    let core = inp.core;
    let sheet_wire = core.sheet.as_ref().and_then(|s| s.wire_mm).unwrap_or(SHEET_WIRE_MM);
    let board = net::board(inp.design, core, inp.power, sheet_wire);
    let mut facts = board.facts.clone();
    let chains = regions::path_chains(&board, inp.design);
    let regions = regions::regions(&board, core, &chains);
    let mut region_of: BTreeMap<usize, String> = BTreeMap::new();
    for r in &regions {
        for &m in &r.members {
            region_of.insert(m, r.name.clone());
        }
    }
    let (locks, lock_facts) = locks::resolve(&board, core, &region_of);
    facts.extend(lock_facts);
    let mut flagged = BTreeSet::new();
    let mut drawings = Vec::new();
    for r in &regions {
        let st = layout::structure(&board, r, &locks, &chains);
        let mut l = layout::Layout::new(&board, &locks, &mut flagged);
        l.face = r.face;
        l.draw(r, &st);
        facts.append(&mut l.d.facts);
        drawings.push(l.d);
    }
    let packed = pack::pack(&regions, &drawings, core);
    facts.extend(packed.facts.iter().cloned());
    let sheet = emit::emit(inp.title, &board, core, &regions, &drawings, &packed, sheet_wire);
    let members: BTreeMap<String, Vec<String>> = regions
        .iter()
        .filter(|r| r.outline)
        .map(|r| (r.title.clone(), r.members.iter().map(|&s| board.syms[s].key.clone()).collect()))
        .collect();
    let (readability, _) = score::score(&board, &sheet.prims, packed.paper, &members, None);
    let header = SheetHeader {
        version: SHEET_VERSION.into(),
        uuid: emit::uid(inp.title, "sheet"),
        paper: packed.paper.word().into(),
        title: inp.title.into(),
        project: PROJECT.into(),
    };
    let gen = emit::gen_text(inp.title, &readability.line(), &sheet);
    // The sheet is written from gen's primitive lines, read back: one writer, and gen is what was drawn.
    let prims = match emit::gen_prims(&gen) {
        Ok(p) => p,
        Err(e) => {
            facts.push(Fact::error("sch.generator", format!("gen's primitive lines do not read back: {e}")));
            sheet.prims.clone()
        }
    };
    let sheet_text = pcbc_kicad::sheet::sheet_text(&header, &sheet.sheet_libs, &prims);
    match pcbc_kicad::sheet::decompile(&sheet_text) {
        Ok((_, _, back)) => {
            let want: Vec<Prim> = pcbc_kicad::sheet::sorted(&prims).into_iter().cloned().collect();
            if back != want {
                facts.push(Fact::error(
                    "sch.generator",
                    "the written sheet does not decompile to gen's primitive lines",
                ));
            }
        }
        Err(e) => facts.push(Fact::error("sch.generator", format!("the written sheet does not decompile: {e}"))),
    }
    let library = pcbc_kicad::sheet::library_text(&sheet.project_libs);
    let sym_lib_table = format!(
        "(sym_lib_table\n\t(version 7)\n\t(lib (name \"{}\") (type \"KiCad\") (uri \"${{KIPRJMOD}}/{LIBRARY_FILE}\") (options \"\") (descr \"pcbc: every symbol schematic.kicad_sch uses\"))\n)\n",
        net::LIB_NICK
    );
    let project = format!(
        "{{\n  \"meta\": {{\n    \"filename\": \"{PROJECT}.kicad_pro\",\n    \"version\": {}\n  }}\n}}\n",
        pcbc_kicad::project::PROJECT_VERSION
    );
    readability_facts(&readability, &board, &mut facts);
    let mut seen = BTreeSet::new();
    facts.retain(|f| seen.insert((f.code.clone(), f.message.clone(), f.at.clone())));
    Output {
        facts,
        header,
        prims,
        sheet: sheet_text,
        gen,
        library,
        sym_lib_table,
        project,
        readability,
        expected: expected_nets(inp.design),
        members,
        board,
        footprints: {
            let libs = inp.design.footprint_libs();
            inp.design
                .library
                .iter()
                .filter_map(|p| Some((libs.get(&p.key)?.0.clone(), p.footprint.as_ref()?.text.clone())))
                .collect()
        },
    }
}

/// The codes `readability_facts` emits: a score made again (on KiCad's text boxes) replaces them.
pub const READABILITY_CODES: [&str; 2] = ["sch.readability", "sch.symbol_text"];

/// Each hard finding as a fact (an error: the sheet is not readable), and each symbol whose library draws its own pin
/// texts over one another (a warning: the layout cannot move them, the library symbol is the part's input).
pub fn readability_facts(r: &Readability, board: &net::Board, facts: &mut Vec<Fact>) {
    for d in &r.detail {
        facts.push(Fact::error("sch.readability", d.clone()));
    }
    // One fact per library symbol, naming the parts drawn with it.
    let mut by_lib: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for key in &r.symbol_texts {
        let lib = board.sym(key).map_or_else(|| key.clone(), |s| board.libs[board.syms[s].lib].name.clone());
        by_lib.entry(lib).or_default().push(key);
    }
    for (lib, keys) in by_lib {
        facts.push(Fact::warning(
            "sch.symbol_text",
            format!(
                "{lib} ({}): its library symbol draws its own pin numbers or names over one another; the layout cannot move them",
                keys.join(", ")
            ),
        ));
    }
}

/// Compare KiCad's netlist of the sheet with the board's: each difference a fact. `printed` is the name the sheet
/// prints for a net whose label is not its design name (a Pair member's KiCad pair name).
pub fn compare_netlists(
    expected: &BTreeMap<String, BTreeSet<(String, String)>>,
    actual: &BTreeMap<String, BTreeSet<(String, String)>>,
    printed: &BTreeMap<String, String>,
) -> Vec<Fact> {
    let mut facts = Vec::new();
    let fmt = |s: &BTreeSet<(String, String)>| s.iter().map(|(r, p)| format!("{r}.{p}")).collect::<Vec<_>>().join(", ");
    let mut by_pad: BTreeMap<&(String, String), &str> = BTreeMap::new();
    for (name, pads) in actual {
        for p in pads {
            by_pad.insert(p, name);
        }
    }
    let mut matched = BTreeSet::new();
    for (name, want) in expected {
        let hit: BTreeSet<&str> = want.iter().filter_map(|p| by_pad.get(p).copied()).collect();
        if hit.is_empty() {
            facts.push(Fact::error("sch.netlist", format!("{name}: none of {} is connected on the sheet", fmt(want))));
            continue;
        }
        if hit.len() > 1 {
            let parts: Vec<String> = hit
                .iter()
                .map(|h| format!("{h} = {}", fmt(&actual[*h].intersection(want).cloned().collect())))
                .collect();
            facts.push(Fact::error(
                "sch.netlist",
                format!("{name}: split across {} sheet nets ({})", hit.len(), parts.join("; ")),
            ));
            matched.extend(hit.iter().map(|h| h.to_string()));
            continue;
        }
        let got_name = *hit.iter().next().unwrap_or(&"");
        matched.insert(got_name.to_string());
        let got = &actual[got_name];
        let missing: BTreeSet<(String, String)> = want.difference(got).cloned().collect();
        let extra: BTreeSet<(String, String)> = got.difference(want).cloned().collect();
        if !missing.is_empty() || !extra.is_empty() {
            facts.push(Fact::error(
                "sch.netlist",
                format!(
                    "{name}: the sheet's net {got_name:?}{}{}",
                    if missing.is_empty() { String::new() } else { format!(" is missing {}", fmt(&missing)) },
                    if extra.is_empty() { String::new() } else { format!(" also has {}", fmt(&extra)) }
                ),
            ));
        }
        let want_name = printed.get(name).map_or(name.as_str(), String::as_str);
        if got_name != want_name {
            facts.push(Fact::error("sch.netlist", format!("{name}: the sheet names it {got_name:?}, not {want_name:?}")));
        }
    }
    let bound: BTreeSet<&(String, String)> = expected.values().flatten().collect();
    for (name, pads) in actual {
        if matched.contains(name) || name.starts_with("unconnected-") {
            continue;
        }
        if pads.len() < 2 && !pads.iter().any(|p| bound.contains(p)) {
            continue;
        }
        facts.push(Fact::error(
            "sch.netlist",
            format!("the sheet has a net {name:?} = {} the board does not", fmt(pads)),
        ));
    }
    facts
}

/// Each ERC finding as a fact, at KiCad's severity.
pub fn erc_facts(items: &[(String, String, String, Vec<String>)]) -> Vec<Fact> {
    items
        .iter()
        .map(|(sev, kind, desc, its)| {
            let msg = format!(
                "{kind}: {desc}{}",
                if its.is_empty() { String::new() } else { format!(" ({})", its.join("; ")) }
            );
            if sev == "error" {
                Fact::error("sch.erc", msg)
            } else {
                Fact::warning("sch.erc", msg)
            }
        })
        .collect()
}

/// Whether the facts let the sheet stand (no error).
pub fn ok(facts: &[Fact]) -> bool {
    !facts.iter().any(|f| f.severity == Severity::Error)
}

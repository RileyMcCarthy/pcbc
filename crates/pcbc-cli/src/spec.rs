//! `pcbc spec show`, `set`, `add` and `remove` (docs/rust-architecture.md §34.3.3, §34.3.4): the physics file as rows
//! a form can show, and the three writes of one field or one statement through `pcbc_lang::edit`.
//!
//! - **Rows.** One per net, requirement or board statement the file calls, as the load records it (`Physics::statements`),
//!   each with the ids it answers to (`Rail(VIN)`, `Net(BOOT)`, `Board`), where it stands, and each named field's state,
//!   value, citation (`pcbc_model::cite`) and whether it is editable: the statement stands at the top level of the top
//!   file and the field's value is a literal or absent. A statement a function builds (in the top file or a loaded one)
//!   is read-only, its builder named. A row carries the facts about it no field shows; an error about no statement
//!   (a file that does not parse) is `unbound`. With them, what a selection matches (each row's `names`, the scope's
//!   `absent` and `pair`), every part the whole file names with its Value and Description (`parts`), and every file
//!   the answer reads (`reads`), which a window polls.
//! - **Writes.** Each takes `--expect`, the closure sha the writer read (`pcbc_check::closure`); a closure that is not it
//!   is `edit.conflict` and nothing is written. The new text is loaded and checked against the circuit before it is
//!   written; an error the file did not have (other than a GAP's or an owed field's own fact) is `edit.invalid`. A
//!   statement or value that is not literal text of the top file, or a value to write that is not one literal, is
//!   `edit.not_literal`; an id no statement answers to, `edit.unknown_id`. A write replaces the file whole
//!   (a file beside it, renamed over it) and prints the new closure and the statement's place.

use crate::project::{circuit, circuit_json, exit, library, open, stopped, write_physics, Opened, SPEC_SCHEMA};
use crate::{print_facts, print_json};
use pcbc_check::closure::Closure;
use pcbc_lang::edit::{self, Call, FieldEdit, Form, To};
use pcbc_lang::table::{Need, Ty};
use pcbc_model::cite::{Cite, FieldCite};
use pcbc_model::{Fact, Physics, PadRef, Statement, Subject};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

/// The physics file as the verbs read it: its text, its load, the part library, check's facts on the circuit, and the
/// closure over every file they read.
struct Read {
    opened: Opened,
    circuit: pcbc_ext::circuit::Read,
    text: String,
    loaded: Physics,
    library: pcbc_model::Library,
    design: pcbc_model::Design,
    facts: Vec<Fact>,
    closure: Closure,
    /// The top file's top-level calls; Err with the parser's message when it does not parse.
    calls: Result<Vec<Call>, String>,
}

fn read(at: &Path, physics: Option<&Path>) -> Result<Read, Vec<Fact>> {
    let opened = open(at, physics)?;
    let mut facts = opened.facts.clone();
    let circuit = match circuit(&opened.project) {
        Ok(c) => c,
        Err(f) => {
            facts.push(*f);
            return Err(facts);
        }
    };
    let text = match std::fs::read_to_string(&opened.physics) {
        Ok(t) => t,
        Err(e) => {
            facts.push(Fact::error("load.read", format!("{}: {e}; `pcbc spec init` writes a project's first physics file", opened.physics.display())));
            return Err(facts);
        }
    };
    let loaded = pcbc_lang::load_physics_text(&opened.physics, &text);
    let library = library(&opened.physics);
    let (design, report) = pcbc_check::check_project(&circuit.circuit, &loaded, &library);
    facts.extend(report.facts);
    pcbc_check::sort_facts(&mut facts);
    let closure = pcbc_check::closure::closure(&loaded, &library);
    let calls = edit::all_calls(&loaded.file, &text);
    Ok(Read { opened, circuit, text, loaded, library, design, facts, closure, calls })
}

/// The named fields of a statement a row lists: every one but `source=`, which is the citations.
fn fields(statement: &str) -> Vec<&'static pcbc_lang::table::Field> {
    pcbc_lang::physics::STATEMENTS
        .iter()
        .find(|s| s.name == statement)
        .map(|s| s.named.iter().filter(|f| f.name != "source").collect())
        .unwrap_or_default()
}

fn field_names(statement: &str) -> Vec<&'static str> {
    fields(statement).iter().map(|f| f.name).collect()
}

/// One statement as a row.
struct Row<'a> {
    s: &'a Statement,
    ids: Vec<String>,
    subjects: Vec<&'a Subject>,
    nets: Vec<String>,
    /// The top-level call it is, or why it is read-only.
    call: Result<&'a Call, String>,
}

impl Read {
    fn rows(&self) -> Vec<Row<'_>> {
        self.loaded.statements.iter().map(|s| self.row(s)).collect()
    }

    fn row<'a>(&'a self, s: &'a Statement) -> Row<'a> {
        let (ids, subjects, nets) = stated(&self.loaded, s);
        Row { s, ids, subjects, nets, call: self.place(s) }
    }

    /// The top-level call of the top file a statement is, or why it is read-only. A statement with no caller stands in
    /// the top file (the loader refuses one at the top level of a loaded file); one with a caller was built by the
    /// function the top file calls on the outermost line of its trace.
    fn place<'a>(&'a self, s: &Statement) -> Result<&'a Call, String> {
        let top = &self.loaded.file;
        if let Some(outer) = s.trace.last() {
            let by = self.calls.iter().flatten().find(|c| outer.file == *top && c.line == outer.line as usize).map(|c| format!("{}()", c.name));
            return Err(format!(
                "{} at {} is built by {} at {outer}: a statement a function builds is read-only; write it as a top-level statement of {top} to edit it",
                s.statement,
                s.at,
                by.as_deref().unwrap_or("a function"),
            ));
        }
        self.calls
            .iter()
            .flatten()
            .find(|c| c.line == s.at.line as usize && c.col == s.at.col as usize && c.name == s.statement)
            .ok_or_else(|| format!("{} at {} is not a call standing alone at the top level of {top}", s.statement, s.at))
    }

    /// The row a writer names by one of its ids.
    fn named(&self, id: &str) -> Option<Row<'_>> {
        self.rows().into_iter().find(|r| r.ids.iter().any(|i| i == id))
    }

    /// A pad as KiCad names it (`REF`, `NUMBER`) spelled as a station (§34.3.2, ra §32.2.4): `REF.NAME` when its
    /// pin's name, on the sheet's symbol, is no other pin's name and no pin's number, so it names that one pad; else
    /// `REF.NUMBER`.
    fn station(&self, reference: &str, number: &str) -> String {
        let named = self.circuit.circuit.parts.get(reference).and_then(|p| {
            let name = &p.symbol.get(number)?.name;
            let once = p.symbol.values().filter(|l| &l.name == name).count() == 1;
            (!name.is_empty() && name != "~" && once && !p.symbol.contains_key(name)).then(|| name.clone())
        });
        format!("{reference}.{}", named.as_deref().unwrap_or(number))
    }

    /// The nets, pads (`REF.NUMBER`) and parts a row names: what a scope matches and what a jump shows. A Loop names
    /// the nets of its pads, so a net's copper shows the Loops through its pads (§34.3.2's table).
    fn names(&self, row: &Row) -> Names {
        let mut n = Names { nets: row.nets.clone(), ..Names::default() };
        for s in &row.subjects {
            let (nets, parts) = subject_names(s);
            let pads = self.pads(s);
            n.nets.extend(nets);
            if matches!(s, Subject::Loop { .. }) {
                n.nets.extend(pads.iter().filter_map(|p| self.pad_net(p)));
            }
            n.parts.extend(parts);
            n.pads.extend(pads);
        }
        for r in self.loaded.spec.iter().filter(|r| r.at == row.s.at && r.trace == row.s.trace) {
            if let pcbc_model::ReqBody::Under { nets: Some(under), .. } = &r.body {
                n.nets.extend(under.iter().cloned());
            }
        }
        for v in [&mut n.nets, &mut n.pads, &mut n.parts] {
            let mut seen = BTreeSet::new();
            v.retain(|x| seen.insert(x.clone()));
        }
        n
    }

    /// The net of a pad (`REF.NUMBER`) in the saved sheet's circuit.
    fn pad_net(&self, pad: &str) -> Option<String> {
        let (reference, number) = pad.split_once('.')?;
        self.circuit.circuit.nets.iter().find(|n| n.pins.iter().any(|(r, p)| r == reference && p == number)).map(|n| n.name.clone())
    }

    /// The pads a subject names, as `REF.NUMBER`.
    fn pads(&self, subject: &Subject) -> Vec<String> {
        let refs: Vec<&PadRef> = match subject {
            Subject::Path { stations, .. } => stations.iter().collect(),
            Subject::Loop { pads } => pads.iter().collect(),
            Subject::Pad { pad } => vec![pad],
            _ => Vec::new(),
        };
        refs.iter().flat_map(|p| self.design.station_pads(p)).collect()
    }
}

/// What one statement call states, matched by its place: the ids it answers to (`Board`, `Rail(VIN)`, `Net(BOOT)`,
/// `Plane(GND/B.Cu)`), its requirements' subjects, and the nets it states.
fn stated<'a>(p: &'a Physics, s: &Statement) -> (Vec<String>, Vec<&'a Subject>, Vec<String>) {
    let mut ids: Vec<String> = Vec::new();
    let mut subjects = Vec::new();
    let mut nets = Vec::new();
    if matches!(s.statement.as_str(), "Board" | "Angles") {
        ids.push(s.statement.clone());
    }
    for r in p.spec.iter().filter(|r| r.at == s.at && r.trace == s.trace) {
        ids.push(r.id.clone());
        subjects.push(&r.subject);
    }
    for n in p.nets.iter().filter(|n| n.at == s.at && n.trace == s.trace) {
        ids.push(format!("{}({})", n.statement, n.net));
        nets.push(n.net.clone());
    }
    for x in p.planes.iter().filter(|x| x.at == s.at) {
        ids.push(format!("Plane({}/{})", x.net, x.layer));
        nets.push(x.net.clone());
    }
    for b in p.bridges.iter().filter(|b| b.at == s.at) {
        ids.push(format!("Bridge({}/{})", b.a, b.b));
        nets.extend([b.a.clone(), b.b.clone()]);
    }
    let mut seen = BTreeSet::new();
    ids.retain(|i| seen.insert(i.clone()));
    (ids, subjects, nets)
}

/// Every net and part a subject names.
fn subject_names(subject: &Subject) -> (Vec<String>, Vec<String>) {
    let parts_of = |v: &[PadRef]| v.iter().map(|p| p.part.clone()).collect::<Vec<_>>();
    match subject {
        Subject::Net { net } | Subject::Rail { net } => (vec![net.clone()], Vec::new()),
        Subject::Path { net, stations } => (vec![net.clone()], parts_of(stations)),
        Subject::Pair { p, n } => (vec![p.clone(), n.clone()], Vec::new()),
        Subject::Bus { nets } => (nets.clone(), Vec::new()),
        Subject::Loop { pads } => (Vec::new(), parts_of(pads)),
        Subject::Pad { pad } => (Vec::new(), vec![pad.part.clone()]),
        Subject::NetToNet { victim, aggressor } => (vec![victim.clone(), aggressor.clone()], Vec::new()),
        Subject::Domains { a, b } => (a.iter().chain(b).cloned().collect(), Vec::new()),
        Subject::Grounds { a, b } => (vec![a.clone(), b.clone()], Vec::new()),
        Subject::Part { reference } => (Vec::new(), vec![reference.clone()]),
        _ => (Vec::new(), Vec::new()),
    }
}

/// What a row names, each list in first-named order.
#[derive(Default, serde::Serialize)]
struct Names {
    nets: Vec<String>,
    /// `REF.NUMBER`.
    pads: Vec<String>,
    parts: Vec<String>,
}

/// Every part the rows name, by reference, as the saved sheet's circuit holds it: its Value, and its Description
/// (null when it is empty or KiCad's `~`), so a reader sees what each part is. A reference the circuit does not hold
/// is left out.
fn parts(circuit: &pcbc_kicad::circuit::Circuit, rows: &[(Row, Names)]) -> serde_json::Map<String, serde_json::Value> {
    rows.iter()
        .flat_map(|(_, n)| &n.parts)
        .filter_map(|reference| {
            let part = circuit.parts.get(reference)?;
            let description = part.fields.get("Description").filter(|d| !d.is_empty() && *d != "~");
            Some((reference.clone(), serde_json::json!({ "value": part.value, "description": description })))
        })
        .collect()
}

/// The selection a row must touch to be shown (§34.3.2): nets, pads as `REF:NUMBER`, parts. Empty: every row.
#[derive(Default)]
pub struct Scope {
    pub nets: Vec<String>,
    pub pads: Vec<String>,
    pub parts: Vec<String>,
}

impl Scope {
    fn all(&self) -> bool {
        self.nets.is_empty() && self.pads.is_empty() && self.parts.is_empty()
    }

    fn holds(&self, names: &Names) -> bool {
        self.all()
            || self.nets.iter().any(|n| names.nets.contains(n))
            || self.parts.iter().any(|p| names.parts.contains(p))
            || self.pads.iter().any(|p| names.pads.contains(&p.replacen(':', ".", 1)))
    }

    /// The scope as given, with what of it the saved sheet's circuit does not hold (`absent`): a net it has no net of
    /// that name, a part it has no part of that reference, a pad no pin of its part's symbol is numbered (§34.3.2: a
    /// name the window read off KiCad's unsaved state); and `pair`, its two nets as (positive, negative) when KiCad
    /// reads them as one differential pair by name (`dp_member`, ra §32.9), else null.
    fn json(&self, circuit: &pcbc_kicad::circuit::Circuit) -> serde_json::Value {
        let pad_absent = |p: &&String| match p.split_once(':') {
            Some((r, n)) => circuit.parts.get(r).is_none_or(|part| !part.symbol.contains_key(n)),
            None => true,
        };
        let nets: Vec<&String> = self.nets.iter().filter(|n| !circuit.nets.iter().any(|x| &x.name == *n)).collect();
        let parts: Vec<&String> = self.parts.iter().filter(|p| !circuit.parts.contains_key(*p)).collect();
        let pads: Vec<&String> = self.pads.iter().filter(pad_absent).collect();
        let pair = match self.nets.as_slice() {
            [a, b] => [(a, b), (b, a)].into_iter().find(|(p, n)| pcbc_model::pairs::dp_member(p).is_some_and(|(pos, partner)| pos && &partner == *n)),
            _ => None,
        };
        serde_json::json!({
            "nets": self.nets,
            "pads": self.pads,
            "parts": self.parts,
            "absent": { "nets": nets, "pads": pads, "parts": parts },
            "pair": pair.map(|(p, n)| [p, n]),
        })
    }
}

/// The hash of the physics closure in the canary of the project's `.kicad_dru` block (§34.4.2), and how it stands
/// against `closure`: `absent` (no rules file, no block, or no canary in it), `open` (a block with no end line),
/// `current` or `stale`.
fn kicad_rules(read: &Read) -> serde_json::Value {
    let text = read.opened.project.dru.as_ref().map(|d| String::from_utf8_lossy(&d.bytes).into_owned());
    let found = match text.as_deref().map(pcbc_verify::rules::split) {
        Some(pcbc_verify::rules::Split::Open { .. }) => return serde_json::json!({ "state": "open", "physics": null }),
        Some(pcbc_verify::rules::Split::Block { body, .. }) => body.lines().find(|l| l.contains(pcbc_verify::canary::PREFIX)).and_then(|l| {
            let at = l.find("[physics ")? + "[physics ".len();
            let sha = l.get(at..at + 12)?;
            (sha.bytes().all(|b| b.is_ascii_hexdigit()) && l[at + 12..].starts_with(']')).then(|| sha.to_string())
        }),
        _ => None,
    };
    match found {
        None => serde_json::json!({ "state": "absent", "physics": null }),
        Some(sha) => serde_json::json!({ "state": if sha == read.closure.short() { "current" } else { "stale" }, "physics": sha }),
    }
}

/// Why a field's value is not editable, when it is not: its row's reason, or its value's form.
fn field_lock(row: &Row, text: &str, field: &pcbc_lang::table::Field) -> Option<String> {
    let call = match &row.call {
        Ok(c) => c,
        Err(why) => return Some(why.clone()),
    };
    let arg = call.arg(field.name)?;
    let written = &text[arg.value.start..arg.value.end];
    match &arg.value.form {
        Form::Literal => None,
        Form::Name(_) if field.ty == Ty::Fab => None,
        Form::Name(n) => Some(format!("{}() at line {}: {}= is the name {n}, bound elsewhere in the file", call.name, call.line, field.name)),
        Form::Expr => Some(format!("{}() at line {}: {}= is the expression `{written}`", call.name, call.line, field.name)),
    }
}

/// The last verify record of the project under this physics file (§34.3.3's verdict column): of the plugin's live
/// records (`LIVE_RECORD_DIR`) and the model's saved ones (`RECORD_DIR`), fast or full, the one written last that is a
/// `pcbc.verify/2` record of the physics file's name; with where it came from, and whether it judged another closure.
struct Judged {
    doc: serde_json::Value,
    file: String,
    record: &'static str,
    stale: bool,
    /// When the record was written: its file's modification time, in whole seconds since the Unix epoch.
    at: Option<u64>,
}

/// The verify records the verdict column reads, each with what it is: the plugin's live ones, then the model's.
fn verdict_records() -> Vec<(String, &'static str)> {
    [(pcbc_verify::record::LIVE_RECORD_DIR, "live"), (pcbc_verify::record::RECORD_DIR, "saved")]
        .into_iter()
        .flat_map(|(sub, record)| ["fast", "full"].map(|mode| (format!("{sub}/{mode}.json"), record)))
        .collect()
}

fn last_record(read: &Read) -> Option<Judged> {
    let dir = &read.opened.project.dir;
    let name = read.opened.physics.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut found: Vec<(std::time::SystemTime, Judged)> = Vec::new();
    for (file, record) in verdict_records() {
        let path = dir.join(&file);
        let Ok(when) = std::fs::metadata(&path).and_then(|m| m.modified()) else { continue };
        let Some(doc) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
        if doc["schema"] != pcbc_verify::record::SCHEMA || doc["physics"].as_str() != Some(name.as_str()) {
            continue;
        }
        let stale = doc["closure"].as_str() != Some(read.closure.sha.as_str());
        let at = when.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
        found.push((when, Judged { doc, file, record, stale, at }));
    }
    found.sort_by_key(|(when, _)| *when);
    found.pop().map(|(_, j)| j)
}

/// Every file `show`'s answer reads, as the paths a window polls for a change (§34.3.3): the project's (its project
/// file, board, sheets and rules file, each whether or not it exists), the closure's (a directory listing,
/// `components/*/`, as its directory; a 3D model, whose presence is read, as its file; pcbc's own library, `@pcbc//`,
/// left out, since it lives in the binary), and the verify records the verdict column reads. Sorted, each once.
fn reads(read: &Read) -> Vec<String> {
    let project = &read.opened.project;
    let base = read.opened.physics.parent().unwrap_or(Path::new("."));
    let mut out: Vec<std::path::PathBuf> = [format!("{}.kicad_pro", project.stem), format!("{}.kicad_pcb", project.stem), format!("{}.kicad_dru", project.stem)]
        .iter()
        .map(|name| project.dir.join(name))
        .collect();
    out.extend(project.sheet_files().map(|f| project.dir.join(&f.name)));
    out.extend(verdict_records().into_iter().map(|(file, _)| project.dir.join(file)));
    for name in read.closure.files.iter().filter(|n| !n.starts_with("@pcbc//")) {
        out.push(base.join(match name.find('*') {
            Some(at) => name[..at].rfind('/').map_or("", |slash| &name[..slash]),
            None => name.strip_suffix("?3d").unwrap_or(name),
        }));
    }
    let paths: BTreeSet<String> = out.iter().map(|p| p.display().to_string()).collect();
    paths.into_iter().collect()
}

/// A row's verdicts in the last record: each of a requirement the row states, with its status and reason, who judged
/// it (`by`: pcbc, KiCad's DRC, or both; none while not checked), its checker and its evidence, as the record has them
/// (§34.3.3; the window's *verified* is a pass `by` KiCad, never read from the checker's words).
fn row_verdicts(judged: Option<&Judged>, row: &Row) -> serde_json::Value {
    let Some(j) = judged else { return serde_json::Value::Null };
    let verdicts: Vec<serde_json::Value> = j.doc["verdicts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["req"].as_str().is_some_and(|r| row.ids.iter().any(|i| i == r)))
        .map(|v| {
            serde_json::json!({
                "req": v["req"],
                "property": v["property"],
                "status": v["status"],
                "reason": v["reason"],
                "by": v.get("by").cloned().unwrap_or_else(|| serde_json::json!([])),
                "checker": v["checker"],
                "evidence": v.get("evidence").cloned().unwrap_or_else(|| serde_json::json!([])),
            })
        })
        .collect();
    serde_json::json!({ "record": j.record, "mode": j.doc["mode"], "stale": j.stale, "of": verdicts })
}

/// Whether a fact is about a row's statement: about a requirement it states, about the board for `Board`, or standing
/// on its line (§34.3.3: a statement that did not bind is still a row, its error at its line).
fn about(row: &Row, f: &Fact) -> bool {
    f.req.as_ref().is_some_and(|r| row.ids.contains(r))
        || (row.s.statement == "Board" && f.subject == Some(Subject::Board))
        || f.at.as_ref().is_some_and(|at| at.file == row.s.at.file && at.line == row.s.at.line)
}

/// The errors the physics file has that are about no statement of it (a file that does not parse, a load that failed
/// before its statements ran): what the window says above its rows, since no row can show them.
fn unbound<'a>(read: &'a Read, rows: &[Row]) -> Vec<&'a Fact> {
    read.facts.iter().filter(|f| f.is_error() && !rows.iter().any(|r| about(r, f))).collect()
}

/// A row as `spec show` gives it, with the count of its fields and of its editable fields. Its `facts` are the errors
/// and warnings about it that none of its fields shows (a GAP's `spec.gap`, an owed field's own fact and a
/// citation's `spec.no_source` are each shown on the field).
fn row_json(read: &Read, row: &Row, judged: Option<&Judged>) -> (serde_json::Value, usize, usize) {
    let s = row.s;
    let names = field_names(&s.statement);
    let cite = s.source.as_deref().map(|t| Cite::read(t, &names));
    let reqs: Vec<&pcbc_model::Requirement> = read.loaded.spec.iter().filter(|r| r.at == s.at && r.trace == s.trace).collect();
    let mine = |f: &&Fact| f.req.as_ref().is_some_and(|r| row.ids.contains(r)) || (s.statement == "Board" && f.subject == Some(Subject::Board));
    let mut shown: BTreeSet<&str> = BTreeSet::new();
    let (mut n, mut editable) = (0, 0);
    let mut out = Vec::new();
    for field in fields(&s.statement) {
        n += 1;
        let arg = row.call.as_ref().ok().and_then(|c| c.arg(field.name));
        let text = arg.map(|a| read.text[a.value.start..a.value.end].to_string());
        let gap = text.as_deref() == Some("GAP") || read.loaded.gaps.iter().any(|g| g.at == s.at && g.field == field.name);
        let owed = match field.need {
            Need::Fact { code, .. } => read.facts.iter().filter(mine).any(|f| f.code == code),
            _ => false,
        };
        let state = if gap {
            "gap"
        } else if s.written.iter().any(|w| w == field.name) {
            "set"
        } else if owed {
            "owed"
        } else {
            "absent"
        };
        let number = reqs.iter().find_map(|r| r.body.number(field.name)).or_else(|| match (s.statement.as_str(), field.name) {
            ("Board", f) => read.loaded.board.as_ref().and_then(|b| b.environment.numbers().into_iter().find(|(k, _)| *k == f).map(|(_, v)| v)),
            _ => None,
        });
        let source = match cite.as_ref().map(|c| (c.field(field.name), c.superseded(field.name))) {
            Some((FieldCite::Own(t), old)) => serde_json::json!({ "from": "own", "text": t, "superseded": old.iter().map(|x| &x.text).collect::<Vec<_>>() }),
            Some((FieldCite::Statement(t), old)) => serde_json::json!({ "from": "statement", "text": t, "superseded": old.iter().map(|x| &x.text).collect::<Vec<_>>() }),
            Some((FieldCite::None, old)) => serde_json::json!({ "from": "none", "text": null, "superseded": old.iter().map(|x| &x.text).collect::<Vec<_>>() }),
            None => serde_json::json!({ "from": "none", "text": null, "superseded": [] }),
        };
        let no_source = read
            .facts
            .iter()
            .filter(mine)
            .any(|f| (f.code == "spec.no_source" || f.code == "board.no_source") && f.items.iter().any(|i| i == field.name));
        match (state, field.need) {
            ("gap", _) => {
                shown.insert("spec.gap");
            }
            ("owed", Need::Fact { code, .. }) => {
                shown.insert(code);
            }
            _ => {}
        }
        if no_source {
            shown.extend(["spec.no_source", "board.no_source"]);
        }
        let lock = field_lock(row, &read.text, field);
        if lock.is_none() {
            editable += 1;
        }
        let mut j = field.schema();
        j["state"] = serde_json::json!(state);
        j["text"] = serde_json::json!(text);
        j["value"] = serde_json::json!(number.map(|q| serde_json::json!({ "value": q.value, "unit": q.unit.symbol() })));
        j["source"] = source;
        j["no_source"] = serde_json::json!(no_source);
        j["editable"] = serde_json::json!(lock.is_none());
        j["read_only"] = serde_json::json!(lock);
        out.push(j);
    }
    let row_json = serde_json::json!({
        "statement": s.statement,
        "ids": row.ids,
        "at": s.at.to_string(),
        "trace": s.trace.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "editable": row.call.is_ok(),
        "read_only": row.call.as_ref().err(),
        "source": { "text": s.source, "statement": cite.as_ref().map(|c| c.statement.clone()) },
        "fields": out,
        "facts": read.facts.iter().filter(|f| f.severity != pcbc_model::Severity::Note && about(row, f) && !shown.contains(f.code.as_str())).collect::<Vec<_>>(),
        "verdicts": row_verdicts(judged, row),
    });
    (row_json, n, editable)
}

/// `pcbc spec show`: the physics file's rows in the scope, with the closure, the editable count, KiCad's rules, the
/// circuit's record and the parts the whole file names (§34.3.3).
pub fn show(at: &Path, physics: Option<&Path>, scope: &Scope, json: bool) -> ExitCode {
    let read = match read(at, physics) {
        Ok(r) => r,
        Err(facts) => return stopped(SPEC_SCHEMA, "show", facts, json),
    };
    let all = read.rows();
    let unbound = unbound(&read, &all);
    let mut rows: Vec<(Row, Names)> = all
        .into_iter()
        .map(|r| {
            let n = read.names(&r);
            (r, n)
        })
        .collect();
    let parts = parts(&read.circuit.circuit, &rows);
    rows.retain(|(_, n)| scope.holds(n));
    let judged = last_record(&read);
    let (mut total, mut editable) = (0, 0);
    let mut out = Vec::new();
    for (r, names) in &rows {
        let (mut j, n, e) = row_json(&read, r, judged.as_ref());
        j["names"] = serde_json::json!(names);
        total += n;
        editable += e;
        out.push(j);
    }
    let record = pcbc_check::record::status(&read.loaded, &read.facts);
    let rules = kicad_rules(&read);
    if json {
        print_json(&serde_json::json!({
            "schema": SPEC_SCHEMA,
            "command": "show",
            "ok": true,
            "project": read.opened.project.dir.display().to_string(),
            "physics": read.opened.physics.display().to_string(),
            "closure": read.closure,
            "scope": scope.json(&read.circuit.circuit),
            "editable": { "fields": editable, "of": total },
            "kicad_rules": rules,
            "circuit": circuit_json(&read.opened.project, &read.circuit, record),
            "verdicts": judged.as_ref().map(|j| serde_json::json!({
                "file": j.file, "record": j.record, "mode": j.doc["mode"], "closure": j.doc["closure"], "stale": j.stale,
                "board": j.doc["board"], "at": j.at, "timing_ms": j.doc["timing_ms"],
            })),
            "statements": out,
            "parts": parts,
            "unbound": unbound,
            "reads": reads(&read),
            "summary": crate::summary(&read.facts),
            "facts": read.facts,
        }));
    } else {
        for r in &out {
            let lock = if r["editable"] == true { String::new() } else { format!("  (read-only: {})", r["read_only"].as_str().unwrap_or("")) };
            println!("{} {}{lock}", r["at"].as_str().unwrap_or(""), r["ids"].as_array().map(|v| v.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default());
            for f in r["fields"].as_array().into_iter().flatten().filter(|f| f["state"] != "absent") {
                let shown = f["text"].as_str().map(str::to_string).or_else(|| f["value"].as_object().map(|v| format!("{} {}", v["value"], v["unit"].as_str().unwrap_or("")))).unwrap_or_default();
                let cited = match f["source"]["from"].as_str() {
                    Some("own") => "cited",
                    Some("statement") => "cited by the statement",
                    _ => "no source",
                };
                println!("  {} = {shown} [{}; {cited}]", f["name"].as_str().unwrap_or(""), f["state"].as_str().unwrap_or(""));
            }
            for v in r["verdicts"]["of"].as_array().into_iter().flatten() {
                println!("  {} {}: {}", v["req"].as_str().unwrap_or(""), v["property"].as_str().unwrap_or(""), v["status"].as_str().unwrap_or(""));
            }
        }
        for f in &unbound {
            println!("{f}");
        }
        let verdicts = judged.as_ref().map_or_else(
            || "none".to_string(),
            |j| format!("{} ({} {}){}", j.file, j.record, j.doc["mode"].as_str().unwrap_or(""), if j.stale { ", stale" } else { "" }),
        );
        println!(
            "closure {}; {} of {} field(s) editable; KiCad's rules {}; record {}; verdicts {verdicts}",
            read.closure.sha,
            editable,
            total,
            rules["state"].as_str().unwrap_or(""),
            record.map_or("not compared", pcbc_check::record::Status::word)
        );
    }
    ExitCode::SUCCESS
}

/// One write's plan: the new text and the 1-based line of the statement it wrote (None for a removal), or the facts
/// refusing it.
struct Planned {
    text: String,
    line: Option<usize>,
}

/// The codes a write may add without being refused: a GAP's `spec.gap`, and each field's owed fact (an absent field
/// whose need is a fact), which the file owes rather than gets wrong.
fn owed_codes() -> BTreeSet<&'static str> {
    let mut codes: BTreeSet<&'static str> = pcbc_lang::physics::STATEMENTS
        .iter()
        .flat_map(|s| s.named.iter())
        .filter_map(|f| match f.need {
            Need::Fact { code, .. } => Some(code),
            _ => None,
        })
        .collect();
    codes.insert("spec.gap");
    codes
}

/// A write: refused on a stale closure (`edit.conflict`), planned by `plan`, refused when its text adds an error
/// (`edit.invalid`), else written whole and reported with the new closure and the statement's place.
fn write(at: &Path, physics: Option<&Path>, command: &str, expect: &str, json: bool, plan: impl FnOnce(&Read) -> Result<Planned, Vec<Fact>>) -> ExitCode {
    let read = match read(at, physics) {
        Ok(r) => r,
        Err(facts) => return stopped(SPEC_SCHEMA, command, facts, json),
    };
    let refuse = |facts: Vec<Fact>| {
        let mut facts = facts;
        pcbc_check::sort_facts(&mut facts);
        if json {
            print_json(&serde_json::json!({
                "schema": SPEC_SCHEMA,
                "command": command,
                "ok": false,
                "project": read.opened.project.dir.display().to_string(),
                "physics": read.opened.physics.display().to_string(),
                "written": false,
                "closure": read.closure,
                "summary": crate::summary(&facts),
                "facts": facts,
            }));
        } else {
            print_facts(&facts);
            crate::tail(false, &facts, None);
        }
        exit(&facts)
    };
    if read.closure.sha != expect {
        return refuse(vec![Fact::error(
            "edit.conflict",
            format!(
                "the physics closure is {}, not --expect {expect}: a file it covers changed since it was read (the top file, a file it loads, or a part.star); read it again with `pcbc spec show` and write against what it shows",
                read.closure.sha
            ),
        )
        .items(read.closure.files.clone())]);
    }
    if let Err(m) = &read.calls {
        return refuse(vec![Fact::error("load.syntax", format!("{m}; nothing is written: an edit finds its statement by the parser"))]);
    }
    let planned = match plan(&read) {
        Ok(p) => p,
        Err(facts) => return refuse(facts),
    };
    let after = pcbc_lang::load_physics_text(&read.opened.physics, &planned.text);
    let (_, report) = pcbc_check::check_project(&read.circuit.circuit, &after, &read.library);
    let owed = owed_codes();
    let key = |f: &Fact| (f.code.clone(), f.message.clone(), f.req.clone());
    let mut before: Vec<_> = read.facts.iter().filter(|f| f.is_error()).map(key).collect();
    let mut added = Vec::new();
    for f in report.facts.iter().filter(|f| f.is_error() && !owed.contains(f.code.as_str())) {
        match before.iter().position(|k| *k == key(f)) {
            Some(i) => {
                before.remove(i);
            }
            None => added.push(
                Fact::error("edit.invalid", format!("the edit would give {}: {}; nothing is written", f.code, f.message))
                    .at(f.at.clone())
                    .items([f.code.clone()]),
            ),
        }
    }
    if !added.is_empty() {
        return refuse(added);
    }
    if let Err(f) = write_physics(&read.opened.physics, &planned.text, false) {
        return refuse(vec![*f]);
    }
    let closure = pcbc_check::closure::closure(&after, &read.library);
    let place = planned.line.map(|l| format!("{}:{l}", after.file));
    let ids: Vec<String> = planned
        .line
        .map(|l| after.statements.iter().filter(|s| s.at.file == after.file && s.at.line as usize == l && s.trace.is_empty()).flat_map(|s| stated(&after, s).0).collect())
        .unwrap_or_default();
    if json {
        print_json(&serde_json::json!({
            "schema": SPEC_SCHEMA,
            "command": command,
            "ok": true,
            "project": read.opened.project.dir.display().to_string(),
            "physics": read.opened.physics.display().to_string(),
            "written": true,
            "at": place,
            "ids": ids,
            "closure": closure,
        }));
    } else {
        match &place {
            Some(p) => println!("wrote {p} ({})", ids.join(", ")),
            None => println!("wrote {}", read.opened.physics.display()),
        }
        println!("closure {}", closure.sha);
    }
    ExitCode::SUCCESS
}

/// A field's citation as `--cite` gives it: text that names no other field's segment (`; volts: …` would read as volts'
/// own citation), on one line. Err is `edit.invalid`'s message.
fn cite_ok(cite: &str, field: &str, names: &[&str]) -> Result<(), String> {
    if cite.contains(['\n', '\r']) {
        return Err(format!("--cite {cite:?} holds a line break; a citation is one line"));
    }
    let mut names = names.to_vec();
    if !names.contains(&field) {
        names.push(field);
    }
    match Cite::read(&format!("x; {field}: {cite}"), &names).segments.get(1) {
        None => Ok(()),
        Some(other) => Err(format!("--cite {cite:?} holds `; {}:`, which would read as {}'s own citation; cite one field per write", other.field, other.field)),
    }
}

fn not_literal(row: &Row, why: String) -> Vec<Fact> {
    vec![Fact::error("edit.not_literal", why).at(Some(row.s.at.clone())).trace(row.s.trace.clone()).items(row.ids.clone())]
}

fn invalid(why: String) -> Vec<Fact> {
    vec![Fact::error("edit.invalid", why)]
}

fn unknown(read: &Read, id: &str) -> Vec<Fact> {
    let ids: Vec<String> = read.rows().iter().flat_map(|r| r.ids.clone()).collect();
    vec![Fact::error("edit.unknown_id", format!("no statement of {} answers to {id}: its ids are {}", read.loaded.file, ids.join(", "))).items([id.to_string()])]
}

/// `pcbc spec set <id> <field>=<value|GAP|->`: one field of one statement, with §34.3.4's citation rule.
pub fn set(at: &Path, physics: Option<&Path>, id: &str, assignment: &str, cite: Option<&str>, expect: &str, json: bool) -> ExitCode {
    let Some((field, value)) = assignment.split_once('=') else {
        eprintln!("{assignment:?} is not <field>=<value|GAP|->");
        return ExitCode::from(2);
    };
    let (field, value) = (field.trim(), value.trim());
    let to = match value {
        "GAP" => To::Gap,
        "-" => To::Absent,
        v => To::Value(v),
    };
    if field == "source" {
        eprintln!("source= is the citations: --cite gives a field's");
        return ExitCode::from(2);
    }
    if cite.is_some() && to != To::Value(value) {
        eprintln!("--cite cites a value: a field set to GAP or removed has none");
        return ExitCode::from(2);
    }
    if cite.is_some_and(|c| c.trim().is_empty()) {
        eprintln!("--cite is empty; leave it out to write the value with no source");
        return ExitCode::from(2);
    }
    write(at, physics, "set", expect, json, |read| {
        let row = read.named(id).ok_or_else(|| unknown(read, id))?;
        let call = row.call.as_ref().map_err(|why| not_literal(&row, why.clone()))?;
        let names = field_names(&row.s.statement);
        if let Some(c) = cite {
            cite_ok(c, field, &names).map_err(invalid)?;
        }
        let ty = fields(&row.s.statement).iter().find(|f| f.name == field).map(|f| f.ty);
        let e = FieldEdit { field, to, cite, fields: &names, names: ty == Some(Ty::Fab), source: row.s.source.as_deref() };
        let text = edit::set_field(&read.text, call, &e).map_err(|n| not_literal(&row, n.0))?;
        Ok(Planned { text, line: Some(call.line) })
    })
}

/// `pcbc spec add <Statement> <positional…> [<field>=<value>…] --source TEXT`: one statement after the file's last.
pub fn add(at: &Path, physics: Option<&Path>, statement: &str, args: &[String], source: &str, expect: &str, json: bool) -> ExitCode {
    let Some(stmt) = pcbc_lang::physics::STATEMENTS.iter().find(|s| s.name == statement && matches!(s.role, pcbc_lang::table::Role::Net | pcbc_lang::table::Role::Requirement | pcbc_lang::table::Role::Board)) else {
        let names: Vec<&str> = pcbc_lang::physics::STATEMENTS
            .iter()
            .filter(|s| matches!(s.role, pcbc_lang::table::Role::Net | pcbc_lang::table::Role::Requirement | pcbc_lang::table::Role::Board))
            .map(|s| s.name)
            .collect();
        eprintln!("{statement} is no statement spec add writes: {}", names.join(", "));
        return ExitCode::from(2);
    };
    if source.trim().is_empty() {
        eprintln!("--source is empty: a statement states where its numbers come from");
        return ExitCode::from(2);
    }
    let mut given: Vec<&str> = Vec::new();
    let mut fields: Vec<(&pcbc_lang::table::Field, &str)> = Vec::new();
    for a in args {
        match a.split_once('=').and_then(|(k, v)| stmt.named.iter().find(|f| f.name == k.trim() && f.name != "source").map(|f| (f, v.trim()))) {
            Some(fv) => fields.push(fv),
            None if fields.is_empty() => given.push(a),
            None => {
                eprintln!("{a:?} follows a named field: the nets, pads or part come first");
                return ExitCode::from(2);
            }
        }
    }
    write(at, physics, "add", expect, json, |read| {
        // A pad given as KiCad names it, REF:NUMBER, where the statement takes a pad: pcbc spells it (§34.3.2).
        let mut parts: Vec<String> = given
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let ty = stmt.positional.get(i).map(|f| f.ty).or(stmt.variadic.map(|(f, _)| f.ty));
                match (ty, a.split_once(':')) {
                    (Some(Ty::Pad), Some((r, n))) if !r.is_empty() && !n.is_empty() => edit::quoted(&read.station(r, n)),
                    _ => edit::quoted(a),
                }
            })
            .collect();
        for (f, v) in &fields {
            edit::value_to_write(f.name, v, f.ty == Ty::Fab).map_err(|n| vec![Fact::error("edit.not_literal", n.0)])?;
        }
        parts.extend(fields.iter().map(|(f, v)| format!("{} = {v}", f.name)));
        parts.push(format!("source = {}", edit::quoted(source)));
        let call = format!("{statement}({})", parts.join(", "));
        let (text, line) = edit::append_statement(&read.loaded.file, &read.text, &call).map_err(|m| vec![Fact::error("load.syntax", m)])?;
        Ok(Planned { text, line: Some(line) })
    })
}

/// `pcbc spec remove <id>`: one statement cut, with its lines.
pub fn remove(at: &Path, physics: Option<&Path>, id: &str, expect: &str, json: bool) -> ExitCode {
    write(at, physics, "remove", expect, json, |read| {
        let row = read.named(id).ok_or_else(|| unknown(read, id))?;
        let call = row.call.as_ref().map_err(|why| not_literal(&row, why.clone()))?;
        Ok(Planned { text: edit::cut(&read.text, &[(call.start, call.end)]), line: None })
    })
}

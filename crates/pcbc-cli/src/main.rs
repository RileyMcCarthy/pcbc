//! `pcbc`: one binary, JSON everywhere (docs/rust-architecture.md §8).
//!
//! Exit codes: 0 no error fact, 1 an error fact, 2 a usage error or a command the Rust tool does not have yet.

mod project;
mod spec;

use clap::{Parser, Subcommand};
use pcbc_model::{Fact, Stamp};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The build of the rules this binary runs (`build.rs`: a hash over the workspace's sources and standard library).
const BUILD: &str = env!("PCBC_BUILD");
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The version of `pcbc check <board.star> --json`'s shape.
const CHECK_SCHEMA: &str = "pcbc.check/1";
/// The version of `pcbc compile <board.star> --json`'s shape: check's document plus `compiled` and `registrations`
/// (a project's is `pcbc.compile/2`, `project::compile`).
const COMPILE_SCHEMA: &str = "pcbc.compile/1";
/// The version of `pcbc part pins --json`'s shape.
const PART_SCHEMA: &str = "pcbc.part/1";
/// The version of `pcbc sch --json`'s shape.
const SCH_SCHEMA: &str = "pcbc.sch/1";
/// The version of `pcbc place --json`'s shape.
const PLACE_SCHEMA: &str = "pcbc.place/1";
/// The version of `pcbc judge --json`'s shape.
const JUDGE_SCHEMA: &str = "pcbc.judge/1";
/// The version of `pcbc route --json`'s shape.
const ROUTE_SCHEMA: &str = "pcbc.route/1";
/// The version of `pcbc draw --json`'s shape.
const DRAW_SCHEMA: &str = "pcbc.draw/1";
/// The version of `pcbc rip --json`'s shape.
const RIP_SCHEMA: &str = "pcbc.rip/1";

#[derive(Parser)]
#[command(name = "pcbc", version, about = "PCBs from a physics spec, checked by validated tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check a KiCad project against its physics file (a directory holding one .kicad_pro, or the .kicad_pro): the
    /// circuit KiCad exports from the sheet, the physics file resolved against it and its record compared, the part
    /// library bound and proven, every fact and every requirement's verdict. A board.star file is checked as board.star
    /// (until board.star retires, docs/rust-architecture.md §32.14).
    Check {
        /// The project, or a board.star file.
        target: PathBuf,
        /// The physics file (default: <stem>.physics.star beside the project file).
        #[arg(long)]
        physics: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// The physics file of a KiCad project: its first writing, its netlist record, and its rows and writes.
    Spec {
        #[command(subcommand)]
        action: SpecCommand,
    },
    /// The board language: every statement, its fields, the part-call protocol and the standard library's exports.
    Lang {
        #[arg(long)]
        json: bool,
    },
    /// Print a standard-library file (`@pcbc//fab/jlcpcb.star`, or `fab/jlcpcb.star`); with no path, list them.
    Std {
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// What a fact code means; with no code, every code.
    Explain {
        code: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Check a KiCad project against its physics file, then derive every number the later stages need from the
    /// physics, each with its derivation. A board.star file is compiled as board.star (until board.star retires,
    /// docs/rust-architecture.md §32.14).
    Compile {
        /// The project (a directory holding one .kicad_pro, or the .kicad_pro), or a board.star file.
        target: PathBuf,
        /// The physics file (default: <stem>.physics.star beside the project file).
        #[arg(long)]
        physics: Option<PathBuf>,
        #[arg(long)]
        json: bool,
        /// Also write pcbc's namespace into the project: the compiled rules as one delimited block, last in the
        /// .kicad_dru (every byte outside it kept), the pcbc:* net classes and their patterns and each fab minimum and
        /// DRC severity the .kicad_pro holds laxer (not while KiCad has the project open), and .pcbc/compile/limits.md;
        /// the files they replace kept under .pcbc/compile/prev/. It reads the board for the canary.
        #[arg(long)]
        write_rules: bool,
    },
    /// Lay out the schematic around schematic.core.star's decisions, write it under layout/<board>/, and check it
    /// with KiCad: its netlist must be the board's, its ERC clean, its readability numbers hard 0.
    Sch {
        board: PathBuf,
        #[arg(long)]
        json: bool,
        /// Skip KiCad (the netlist, the ERC and its drawing's text boxes are then not checked, and the output says so).
        #[arg(long)]
        no_kicad: bool,
    },
    /// Place the parts around layout.core.star's decisions (the rest as the generator's first draft), derive the
    /// outline when none is declared, add the fab's fiducials, write layout/<board>/placed/, and check it with KiCad:
    /// DRC with the generated rules, and parity with the sheet.
    Place {
        board: PathBuf,
        #[arg(long)]
        json: bool,
        /// Skip KiCad (the DRC and the parity are then not checked, and the output says so).
        #[arg(long)]
        no_kicad: bool,
    },
    /// Judge the board's copper (layout.core.star's Track and Via lines): every finding with its numbers, and what is
    /// open. The placement is reused while nothing it reads has changed.
    Judge {
        board: PathBuf,
        #[arg(long)]
        json: bool,
        /// Only this net's findings and open items.
        #[arg(long)]
        net: Option<String>,
    },
    /// Draw copper (the AI's router): each polyline's points snapped as a guide (pads to their centres, the rest to the
    /// 0.05 mm grid, every leg made 0/45/90 with straight pad entries, a via at each layer change), every move a fact;
    /// judged, refused only for what the snapped copper breaks; written into layout.core.star as Track and Via lines
    /// under one route id (`NET-k`). `pcbc lang` gives the point grammar.
    Draw {
        board: PathBuf,
        /// The net the copper is on.
        net: String,
        /// A polyline: `[LAYER:]POINT;POINT;...`, a point `x,y` (mm) or `REF.PAD`, `@LAYER` after a point to change layer
        /// there, `|` between polylines. Repeatable.
        #[arg(long, required = true)]
        pts: Vec<String>,
        /// The layer each polyline starts on that names none (default: its first pad's, one its link may use).
        #[arg(long)]
        layer: Option<String>,
        /// A written width, mm (default: none written: the link's compiled width, or the fab's narrowest track off a
        /// link).
        #[arg(long)]
        width: Option<f64>,
        /// The compiled link the copper is (`FROM->TO` as `pcbc judge` lists it); default: the link whose two stations
        /// are the polyline's end pads.
        #[arg(long)]
        link: Option<String>,
        /// A written via drill, mm (default: the profile's via, or compile's larger drill for the link's current).
        #[arg(long)]
        via_drill: Option<f64>,
        /// A written via land, mm.
        #[arg(long)]
        via_diameter: Option<f64>,
        /// Judge and report; write nothing.
        #[arg(long)]
        dry: bool,
        #[arg(long)]
        json: bool,
    },
    /// Remove copper lines from layout.core.star: each target a line's id, a route id (`LED-1` takes every `LED-1.k`),
    /// a link (`R1.2->D1.1`: every line with that link=) or a net (every copper line on it).
    Rip {
        board: PathBuf,
        #[arg(required = true)]
        targets: Vec<String>,
        /// Report; write nothing.
        #[arg(long)]
        dry: bool,
        #[arg(long)]
        json: bool,
    },
    /// The route stage: place, judge the copper, write layout/<board>/routed/ (the board with its copper, planes and
    /// groups, the generated rules), and have KiCad fill and judge it: DRC with the rules, unconnected items, parity.
    /// No router search in step 5: the copper is layout.core.star's.
    Route {
        board: PathBuf,
        #[arg(long)]
        json: bool,
        /// Skip KiCad (the DRC, the fill and the parity are then not checked, and the output says so).
        #[arg(long)]
        no_kicad: bool,
    },
    /// Verify a KiCad project a model edited against its physics file (docs/rust-architecture.md §25, §32.8): the
    /// circuit KiCad exports from the sheet, the board held to it and judged with its links inferred; in full mode
    /// (the default) the circuit KiCad's own export, KiCad's DRC, ERC and parity on a copy under the compiled rules,
    /// and the board judged again on KiCad's refill. The record goes to <project>/.pcbc/verify/ unless --record-dir.
    Verify {
        /// The project: a directory holding one .kicad_pro, or the .kicad_pro.
        project: PathBuf,
        /// The physics file (default: <stem>.physics.star beside the project file).
        #[arg(long)]
        physics: Option<PathBuf>,
        /// Judge this board file in place of the project's saved board (relative to the project's directory unless
        /// absolute): the KiCad plugin's copy of the live board. The project, its rules and the circuit stay the
        /// saved files'.
        #[arg(long)]
        board: Option<PathBuf>,
        /// The directory the record and board.lines go to, relative to the project's directory and inside it.
        #[arg(long, default_value = pcbc_verify::record::RECORD_DIR)]
        record_dir: String,
        /// Start KiCad for the circuit alone, on a miss of the project's cache: the board on its saved fills, and
        /// drift.
        #[arg(long)]
        fast: bool,
        /// Copy the arbiter's run directory here before it is removed.
        #[arg(long)]
        keep_run: Option<PathBuf>,
        /// Seconds each KiCad call may take (headroom, not physics: a short limit can only lose verdicts).
        #[arg(long, default_value_t = 120)]
        kicad_timeout: u64,
        /// Compare with a baseline: a prior fast.json or full.json when a file of that name exists, else a git
        /// revision (its tree verified in the same mode). The exit code is then 1 only on a regression.
        #[arg(long)]
        baseline: Option<String>,
        /// Name each phase on stderr as it starts ("pcbc verify: phase <i> of <n>: <name>"), for the KiCad plugin's
        /// run strip. The record is the same.
        #[arg(long)]
        progress: bool,
        #[arg(long)]
        json: bool,
    },
    /// Write the fab package (migration step 7).
    Fab {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Every stage, in order.
    Build {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// The AI session (migration step 8).
    Tool { args: Vec<String> },
    /// Fetch a part by LCSC number (migration step 8).
    Fetch {
        lcsc: String,
        #[arg(long)]
        json: bool,
    },
    /// Read one part directory on its own.
    Part {
        #[command(subcommand)]
        action: PartCommand,
    },
    /// Convert a Python board.py to board.star (tools/migrate_board.py during the migration).
    MigrateBoard {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SpecCommand {
    /// Write the project's first physics file from its sheet: each net the sheet names stated once (Ground, Rail or
    /// Net, every value it cannot read off the sheet GAP), Board(fab=), and the netlist record. Never overwrites one;
    /// prints the evidence for each net's statement.
    Init {
        /// The project: a directory holding one .kicad_pro, or the .kicad_pro.
        project: PathBuf,
        /// The physics file to write (default: <stem>.physics.star beside the project file).
        #[arg(long)]
        physics: Option<PathBuf>,
        /// The fab profile: a profile of pcbc's standard library by name (`pcbc std` lists them), or FILE:SYMBOL
        /// (default: GAP).
        #[arg(long)]
        fab: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Rewrite the physics file's Netlist() record from the sheet (or append it), every other byte kept; print the
    /// differences it absorbs.
    Record {
        /// The project: a directory holding one .kicad_pro, or the .kicad_pro.
        project: PathBuf,
        /// The physics file (default: <stem>.physics.star beside the project file).
        #[arg(long)]
        physics: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// The physics file as rows a form shows: each statement's ids, place and fields (state, value, citation, whether
    /// editable), with the closure sha the writers take as --expect, the count of editable fields, the closure KiCad's
    /// rules were written from, and the circuit's record.
    Show {
        /// The project: a directory holding one .kicad_pro, or the .kicad_pro.
        project: PathBuf,
        /// The physics file (default: <stem>.physics.star beside the project file).
        #[arg(long)]
        physics: Option<PathBuf>,
        /// Only the statements naming these nets.
        #[arg(long, value_delimiter = ',')]
        nets: Vec<String>,
        /// Only the statements naming these pads, each REF:NUMBER.
        #[arg(long, value_delimiter = ',')]
        pads: Vec<String>,
        /// Only the statements naming these parts.
        #[arg(long, value_delimiter = ',')]
        parts: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Set one field of one statement of the top physics file: a value (Starlark text), GAP, or - for absent. With
    /// --cite the field's citation becomes TEXT; without it, a changed value drops its citation (spec.no_source).
    Set {
        project: PathBuf,
        /// The statement, by an id `spec show` lists (Rail(VIN), Path(5V:L1.2>C_OUT1.1), Board).
        id: String,
        /// <field>=<value|GAP|->.
        assignment: String,
        #[arg(long)]
        physics: Option<PathBuf>,
        /// The new value's citation.
        #[arg(long)]
        cite: Option<String>,
        /// The closure sha the edit was made against (`spec show`'s closure.sha).
        #[arg(long)]
        expect: String,
        #[arg(long)]
        json: bool,
    },
    /// Add one statement after the last of the top physics file: its nets, pads or part, then <field>=<value>. A pad
    /// given as KiCad names it, REF:NUMBER, is written REF.NAME when that names the one pad, else REF.NUMBER.
    Add {
        project: PathBuf,
        /// The statement (Path, Rail, Net, Under …).
        statement: String,
        /// Its nets, pads (REF.PIN, or REF:NUMBER) or part, then its fields as <field>=<value>.
        args: Vec<String>,
        #[arg(long)]
        physics: Option<PathBuf>,
        /// Where its numbers come from.
        #[arg(long)]
        source: String,
        /// The closure sha the edit was made against.
        #[arg(long)]
        expect: String,
        #[arg(long)]
        json: bool,
    },
    /// Remove one statement of the top physics file, with its lines.
    Remove {
        project: PathBuf,
        /// The statement, by an id `spec show` lists.
        id: String,
        #[arg(long)]
        physics: Option<PathBuf>,
        /// The closure sha the edit was made against.
        #[arg(long)]
        expect: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum PartCommand {
    /// Every pin of a part: its name, the pads it lands on, its electrical type, its unit, whether it may stay unbound.
    Pins {
        /// The part directory (or its part.star).
        part: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

fn print_json(v: &serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

/// A command the Rust tool does not have yet: one fact, in the same shape as every other, always as JSON.
fn not_yet(what: &str, step: &str) -> ExitCode {
    let fact = Fact::error(
        "cli.not_yet",
        format!("{what} is not in the Rust tool yet: migration step {step} (docs/rust-migration.md)"),
    );
    print_json(&serde_json::json!({ "ok": false, "facts": [fact], "verdicts": [] }));
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { target, physics, json } => {
            if target.extension().is_some_and(|e| e == "star") {
                if physics.is_some() {
                    eprintln!("--physics names a project's physics file; {} is a board.star file", target.display());
                    return ExitCode::from(2);
                }
                check(&target, json)
            } else {
                project::check(&target, physics.as_deref(), json)
            }
        }
        Command::Spec { action: SpecCommand::Init { project, physics, fab, json } } => {
            project::spec_init(&project, physics.as_deref(), fab.as_deref(), json)
        }
        Command::Spec { action: SpecCommand::Record { project, physics, json } } => {
            project::spec_record(&project, physics.as_deref(), json)
        }
        Command::Spec { action: SpecCommand::Show { project, physics, nets, pads, parts, json } } => {
            spec::show(&project, physics.as_deref(), &spec::Scope { nets, pads, parts }, json)
        }
        Command::Spec { action: SpecCommand::Set { project, id, assignment, physics, cite, expect, json } } => {
            spec::set(&project, physics.as_deref(), &id, &assignment, cite.as_deref(), &expect, json)
        }
        Command::Spec { action: SpecCommand::Add { project, statement, args, physics, source, expect, json } } => {
            spec::add(&project, physics.as_deref(), &statement, &args, &source, &expect, json)
        }
        Command::Spec { action: SpecCommand::Remove { project, id, physics, expect, json } } => {
            spec::remove(&project, physics.as_deref(), &id, &expect, json)
        }
        Command::Lang { json } => lang(json),
        Command::Std { path, json } => std_file(path.as_deref(), json),
        Command::Explain { code, json } => explain(code.as_deref(), json),
        Command::Compile { target, physics, json, write_rules } => {
            if target.extension().is_some_and(|e| e == "star") {
                if physics.is_some() || write_rules {
                    eprintln!("--physics and --write-rules take a project; {} is a board.star file", target.display());
                    return ExitCode::from(2);
                }
                compile(&target, json)
            } else {
                project::compile(&target, physics.as_deref(), write_rules, json)
            }
        }
        Command::Part { action: PartCommand::Pins { part, json } } => part_pins(&part, json),
        Command::Sch { board, json, no_kicad } => sch(&board, json, no_kicad),
        Command::Place { board, json, no_kicad } => place(&board, json, no_kicad),
        Command::Judge { board, json, net } => judge(&board, json, net.as_deref()),
        Command::Route { board, json, no_kicad } => route(&board, json, no_kicad),
        Command::Draw { board, net, pts, layer, width, link, via_drill, via_diameter, dry, json } => {
            draw(&board, DrawCall { net, pts, layer, width, link, via_drill, via_diameter, dry }, json)
        }
        Command::Rip { board, targets, dry, json } => rip(&board, &targets, dry, json),
        Command::Verify { project, physics, board, record_dir, fast, keep_run, kicad_timeout, baseline, progress, json } => {
            verify(&project, physics.as_deref(), VerifyCall { fast, keep_run, timeout: kicad_timeout, baseline, board, record_dir, progress }, json)
        }
        Command::Fab { .. } => not_yet("fab", "7"),
        Command::Build { .. } => not_yet("build", "2-7"),
        Command::Tool { .. } => not_yet("tool", "8"),
        Command::Fetch { .. } => not_yet("fetch", "8"),
        Command::MigrateBoard { .. } => not_yet("migrate-board (use tools/migrate_board.py)", "1, as a Python script"),
    }
}

fn lang(json: bool) -> ExitCode {
    let statements = pcbc_lang::table::describe();
    let physics = pcbc_lang::physics::describe();
    if json {
        print_json(&serde_json::json!({
            "schema": pcbc_lang::table::SCHEMA,
            "pcbc_version": VERSION,
            "statements": statements,
            "dropped": pcbc_lang::table::dropped(),
            "part_call": pcbc_lang::table::part_call(),
            "draw_call": pcbc_lang::table::draw_call(),
            "values": [{ "name": "NC", "doc": "a pin left unconnected on purpose: U1(\"U1\", IO18=NC)" }],
            "physics": physics,
            "stdlib": pcbc_lang::stdlib_exports(),
        }));
        return ExitCode::SUCCESS;
    }
    print_statements(&statements);
    println!("\ndropped (calling one is lang.dropped):");
    for (n, why) in pcbc_lang::table::DROPPED {
        println!("  {n}(): {why}");
    }
    println!("\nplacing a part:");
    for (k, v) in pcbc_lang::table::part_call().as_object().into_iter().flatten() {
        println!("  {k}: {}", v.as_str().unwrap_or(""));
    }
    println!("\ndrawing copper (docs/ai-routing.md):");
    for (k, v) in pcbc_lang::table::draw_call().as_object().into_iter().flatten() {
        println!("  {k}: {}", v.as_str().unwrap_or(""));
    }
    println!("\nthe physics file (<stem>.physics.star beside the KiCad project; `pcbc spec init` writes the first):");
    print_statements(&physics["statements"]);
    let gap: Vec<String> = physics["gap"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| format!("{}.{}", g["statement"].as_str().unwrap_or(""), g["field"].as_str().unwrap_or("")))
        .collect();
    println!("  GAP (a required value not yet decided, spec.gap until it is) stands only in: {}", gap.join(", "));
    println!("\nstandard library (`pcbc std <path>` prints a file):");
    for f in pcbc_lang::stdlib_exports() {
        let names: Vec<String> = f["exports"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| format!("{} ({})", e["name"].as_str().unwrap_or(""), e["type"].as_str().unwrap_or("")))
            .collect();
        println!("  {}: {}", f["path"].as_str().unwrap_or(""), names.join(", "));
    }
    ExitCode::SUCCESS
}

/// A statement table in words: each statement, its role and subject, and each field with what its absence raises.
fn print_statements(statements: &serde_json::Value) {
    for s in statements.as_array().into_iter().flatten() {
        println!(
            "{}  [{}; subject {}]\n    {}",
            s["statement"].as_str().unwrap_or(""),
            s["role"].as_str().unwrap_or(""),
            s["subject"].as_str().unwrap_or(""),
            s["doc"].as_str().unwrap_or("")
        );
        let line = |f: &serde_json::Value, star: &str| {
            let need = if f["required"].as_bool() == Some(true) {
                " (required)".to_string()
            } else if let Some(code) = f["absent"]["fact"].as_str() {
                let severity = f["absent"]["severity"].as_str().unwrap_or("");
                match f["absent"]["when"].as_str().unwrap_or("always") {
                    "always" => format!(" (if absent: {severity} {code})"),
                    when => format!(" (if absent while {when}: {severity} {code})"),
                }
            } else {
                String::new()
            };
            println!(
                "      {star}{}: {}{} — {}",
                f["name"].as_str().unwrap_or(""),
                f["type"].as_str().unwrap_or(""),
                need,
                f["doc"].as_str().unwrap_or("")
            );
        };
        for f in s["positional"].as_array().into_iter().flatten() {
            line(f, "");
        }
        if s["variadic"].is_object() {
            line(&s["variadic"], "*");
        }
        for f in s["named"].as_array().into_iter().flatten() {
            line(f, "");
        }
    }
}

fn std_file(path: Option<&str>, json: bool) -> ExitCode {
    let Some(path) = path else {
        let names = pcbc_lang::stdlib_names();
        if json {
            print_json(&serde_json::json!({ "files": names }));
        } else {
            names.iter().for_each(|n| println!("{n}"));
        }
        return ExitCode::SUCCESS;
    };
    let rel = path.strip_prefix("@pcbc//").unwrap_or(path);
    match pcbc_lang::stdlib_file(rel) {
        Some(text) => {
            if json {
                print_json(&serde_json::json!({ "path": format!("@pcbc//{rel}"), "text": text }));
            } else {
                print!("{text}");
            }
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("no {path:?} in pcbc's standard library; it has {}", pcbc_lang::stdlib_names().join(", "));
            ExitCode::from(2)
        }
    }
}

fn explain(code: Option<&str>, json: bool) -> ExitCode {
    let codes: Vec<&pcbc_model::codes::Code> = match code {
        None => pcbc_check::CODES.iter().collect(),
        Some(c) => match pcbc_check::explain(c) {
            Some(known) => vec![known],
            None => {
                let prefix = c.split('.').next().unwrap_or(c);
                let near: Vec<&str> =
                    pcbc_check::CODES.iter().map(|k| k.code).filter(|k| k.starts_with(prefix)).collect();
                eprintln!(
                    "no fact code {c:?}{}; `pcbc explain` lists every code",
                    if near.is_empty() {
                        String::new()
                    } else {
                        format!(" (codes starting {prefix}: {})", near.join(", "))
                    }
                );
                return ExitCode::from(2);
            }
        },
    };
    if json {
        let v: Vec<serde_json::Value> = codes
            .iter()
            .map(|c| serde_json::json!({ "code": c.code, "severity": c.severity, "meaning": c.meaning }))
            .collect();
        print_json(&serde_json::Value::Array(v));
    } else {
        codes.iter().for_each(|c| println!("{} ({}): {}", c.code, c.severity_words(), c.meaning));
    }
    ExitCode::SUCCESS
}

/// Every verdict in words: the requirement, the property, its status and stage, the reason and the evidence.
pub(crate) fn print_verdicts(verdicts: &[pcbc_model::Verdict]) {
    if verdicts.is_empty() {
        return;
    }
    println!("verdicts:");
    for v in verdicts {
        let property =
            serde_json::to_value(v.property).ok().and_then(|p| p.as_str().map(str::to_string)).unwrap_or_default();
        println!("  {} {property}: {} at {}: {}", v.req, v.status, v.stage, v.reason);
        for m in &v.evidence {
            let q = |x: &Option<pcbc_model::num::Quantity>| x.map(|q| format!("{} {}", q.value, q.unit.symbol()));
            let parts: Vec<String> = [("measured", q(&m.measured)), ("limit", q(&m.limit))]
                .into_iter()
                .filter_map(|(k, v)| v.map(|v| format!("{k} {v}")))
                .collect();
            println!("      {}: {}", m.name, parts.join(", "));
        }
    }
}

fn print_facts(facts: &[Fact]) {
    for f in facts {
        println!("{f}");
        for t in &f.trace {
            println!("    called from {t}");
        }
    }
}

fn compile(board: &Path, json: bool) -> ExitCode {
    let design = pcbc_lang::load_board(board);
    let mut report = pcbc_check::check(&design);
    let out = if design.stopped { None } else { pcbc_compile::compile(&design, &report.verdicts, &report.unresolved) };
    let mut facts = report.facts.clone();
    if let Some(o) = &out {
        facts.extend(o.facts.iter().cloned());
        report.verdicts = o.verdicts.clone();
    }
    pcbc_check::sort_facts(&mut facts);
    let count = |s: pcbc_model::Severity| facts.iter().filter(|f| f.severity == s).count();
    let errors = count(pcbc_model::Severity::Error);
    let stamp = Stamp::new("compile", VERSION, BUILD, &design.reads, BTreeMap::new(), BTreeMap::new());
    let compiled = out.as_ref().map(|o| &o.compiled);
    if json {
        print_json(&serde_json::json!({
            "schema": COMPILE_SCHEMA,
            "ok": errors == 0,
            "board": board.display().to_string(),
            "summary": {
                "parts": design.library.len(),
                "instances": design.instances.len(),
                "nets": design.nets.len(),
                "requirements": design.spec.len(),
                "errors": errors,
                "warnings": count(pcbc_model::Severity::Warning),
                "notes": count(pcbc_model::Severity::Note),
            },
            "facts": facts,
            "verdicts": report.verdicts,
            "requirements": design.spec,
            "registrations": report.registrations,
            "compiled": compiled,
            "stamp": stamp,
        }));
    } else {
        print_facts(&facts);
        print_verdicts(&report.verdicts);
        if let Some(c) = compiled {
            print_compiled(c);
        }
        println!(
            "{}: {} error(s), {} warning(s), {} note(s); stamp {}",
            if errors == 0 { "ok" } else { "failed" },
            errors,
            count(pcbc_model::Severity::Warning),
            count(pcbc_model::Severity::Note),
            &stamp.sha[..12]
        );
    }
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn outcome(o: &pcbc_model::compiled::Outcome) -> String {
    match o {
        pcbc_model::compiled::Outcome::Derived(d) => {
            let notes = if d.notes.is_empty() { String::new() } else { format!(" [{}]", d.notes.join("; ")) };
            format!("{} {} ({}){notes}", d.value, d.unit.symbol(), d.formula)
        }
        pcbc_model::compiled::Outcome::NotDerived { missing, reason } => {
            if missing.is_empty() {
                format!("not derived: {reason}")
            } else {
                format!("not derived: missing {} ({reason})", missing.join(", "))
            }
        }
    }
}

/// The compiled record in words, one line per number.
pub(crate) fn print_compiled(c: &pcbc_model::compiled::Compiled) {
    println!("compiled:");
    for n in &c.nets {
        match (n.lo, n.hi) {
            (Some(lo), Some(hi)) => println!("  voltage {}: {lo} to {hi} V ({}: {})", n.net, n.basis, n.how),
            _ => println!("  voltage {}: unknown ({})", n.net, n.how),
        }
    }
    for r in &c.clearances {
        // Every net of both classes: the line is the only place the text output names what a clearance covers.
        println!("  clearance [{}] to [{}]: volts {}", r.a.join(", "), r.b.join(", "), outcome(&r.volts));
        println!("      external {}", outcome(&r.external));
        if let Some(i) = &r.internal {
            println!("      internal {}", outcome(i));
        }
    }
    for p in &c.paths {
        if let Some(l) = &p.pour {
            println!("  {}: the pour on {l} is its copper", p.req);
        }
        for l in &p.links {
            let amps = l.amps.as_ref().map(outcome).unwrap_or_else(|| "no current".into());
            println!("  {} {}{} -> {}: {amps}", p.req, if l.lead { "lead " } else { "" }, l.from, l.to);
            for w in &l.layers {
                if let Some(cur) = &w.current {
                    println!("      {} current width {}", w.layer, outcome(cur));
                }
                if let Some(width) = &w.width {
                    println!("      {} width {}", w.layer, outcome(width));
                }
            }
            if let (Some(a), Some(n)) = (&l.via_amps, &l.vias_per_change) {
                println!("      vias per layer change {} (one via {} A, {})", n.value, a.value, a.formula);
            }
            if let Some(d) = &l.one_via_drill {
                println!("      or one via of drill {} mm ({})", d.value, d.formula);
            }
        }
    }
    for l in &c.lines {
        let r = l.reference.as_ref().map(|(n, ly)| format!(" over {n} on {ly}")).unwrap_or_default();
        let gap = l.gap_mm.map(|g| format!(" gap {g} mm")).unwrap_or_default();
        let band = l.band.map(|(a, b)| format!(" band {a} to {b} mm")).unwrap_or_default();
        println!("  {} {} {} ohm on {}{r}{gap}: {}{band}", l.req, l.structure, l.z_target, l.layer, outcome(&l.width));
    }
    for t in &c.timing {
        let when = if t.one_velocity { "" } else { " (for members of one velocity; verify judges it as time)" };
        println!("  {} skew {} ps: {}{when}", t.req, t.skew_ps, outcome(&t.length));
    }
    for r in &c.ratings {
        println!(
            "  rating {} {} {} {}: {} ({})",
            r.reference,
            r.rating,
            r.limit,
            r.unit.symbol(),
            r.status,
            outcome(&r.value)
        );
    }
    for s in &c.pin_spacing {
        let tight = s.tightest.as_ref().map_or_else(String::new, |g| {
            format!(
                "; tightest {}/{} (pads {}/{}) {} mm{} against {} mm ({})",
                g.pins.0,
                g.pins.1,
                g.pads.0,
                g.pads.1,
                g.gap_mm,
                if g.exact { "" } else { " at least" },
                g.required.value,
                g.required.formula
            )
        });
        println!("  pins of {}: {} pad pair(s) judged, {} short{tight}", s.reference, s.judged, s.short.len());
        for why in &s.not_judged {
            println!("      not judged: {why}");
        }
    }
}

fn part_pins(part: &Path, json: bool) -> ExitCode {
    let design = pcbc_lang::load_part(part);
    let mut facts = design.load_facts.clone();
    pcbc_check::sort_facts(&mut facts);
    let errors = facts.iter().filter(|f| f.is_error()).count();
    let def = design.library.first();
    if json {
        print_json(&serde_json::json!({
            "schema": PART_SCHEMA,
            "ok": errors == 0 && def.is_some(),
            "part": def.map(|p| serde_json::json!({
                "key": p.key, "name": p.name, "prefix": p.prefix, "mpn": p.mpn, "manufacturer": p.manufacturer,
                "lcsc": p.lcsc, "symbol": p.symbol_file, "footprint": p.footprint_file, "footprint_lcsc": p.footprint_lcsc,
                "models_3d": p.models_3d, "spice_model": p.spice_model, "ratings": p.ratings, "through_hole": p.through_hole(),
                "pin_roles_source": p.roles_cite,
            })),
            "pins": def.map(|p| p.pins.clone()).unwrap_or_default(),
            "pads": def.map(|p| p.pads.clone()).unwrap_or_default(),
            "facts": facts,
        }));
    } else {
        print_facts(&facts);
        if let Some(p) = def {
            println!("{} ({} {}, prefix {}), {} pins:", p.name, p.manufacturer, p.mpn, p.prefix, p.pins.len());
            for pin in &p.pins {
                println!(
                    "  {}: pads {} ({}{}{}{})",
                    pin.name,
                    pin.pads.join(", "),
                    pin.etype,
                    pin.role.map(|r| format!(", role {}", r.word())).unwrap_or_default(),
                    if pin.unit > 0 { format!(", unit {}", pin.unit) } else { String::new() },
                    if pin.optional { ", may stay unbound" } else { "" }
                );
            }
        }
    }
    if errors == 0 && def.is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn check(board: &Path, json: bool) -> ExitCode {
    let design = pcbc_lang::load_board(board);
    let report = pcbc_check::check(&design);
    let stamp = Stamp::new("check", VERSION, BUILD, &design.reads, BTreeMap::new(), BTreeMap::new());
    if json {
        print_json(&serde_json::json!({
            "schema": CHECK_SCHEMA,
            "ok": report.ok,
            "board": board.display().to_string(),
            "summary": report.summary,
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
            "{}: {} part(s), {} instance(s), {} net(s), {} requirement(s); {} error(s), {} warning(s), {} note(s); stamp {}",
            if report.ok { "ok" } else { "failed" },
            s.parts,
            s.instances,
            s.nets,
            s.requirements,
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

/// `pcbc sch`: the sheet, its files, and KiCad's judgement of it (the stage is `pcbc_stage::sch`; this prints it).
fn sch(board: &Path, json: bool, no_kicad: bool) -> ExitCode {
    let run = pcbc_stage::sch::run(board, &pcbc_stage::sch::Options { kicad: !no_kicad }, VERSION, BUILD);
    let facts = &run.facts;
    let count = |s: pcbc_model::Severity| facts.iter().filter(|f| f.severity == s).count();
    let errors = count(pcbc_model::Severity::Error);
    let stamp = &run.stamp;
    let readability = serde_json::to_value(&run.readability).unwrap_or_default();
    let kicad = serde_json::to_value(&run.kicad).unwrap_or_default();
    let files = &run.files;
    if json {
        print_json(&serde_json::json!({
            "schema": SCH_SCHEMA,
            "ok": errors == 0,
            "board": board.display().to_string(),
            "summary": {
                "errors": errors,
                "warnings": count(pcbc_model::Severity::Warning),
                "notes": count(pcbc_model::Severity::Note),
            },
            "facts": facts,
            "readability": readability,
            "kicad": kicad,
            "files": files,
            "stamp": stamp,
        }));
    } else {
        print_facts(facts);
        if readability.is_object() {
            println!(
                "readability: hard {} | labels {}, partner {} mm, power symbols {}, extent {:?} mm, paper {} (text boxes: {})",
                readability["hard"], readability["labels"], readability["label_partner_mm"], readability["power_symbols"], readability["extent_mm"], readability["paper"], readability["text_source"]
            );
        }
        println!("kicad: {kicad}");
        for f in files {
            println!("wrote {f}");
        }
        println!(
            "{}: {} error(s), {} warning(s), {} note(s); stamp {}",
            if errors == 0 { "ok" } else { "failed" },
            errors,
            count(pcbc_model::Severity::Warning),
            count(pcbc_model::Severity::Note),
            &stamp.sha[..12]
        );
    }
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `pcbc place`: the placement, its files, and KiCad's judgement of it (the stage is `pcbc_stage::place`).
fn place(board: &Path, json: bool, no_kicad: bool) -> ExitCode {
    let run = pcbc_stage::place::run(board, &pcbc_stage::place::Options { kicad: !no_kicad }, VERSION, BUILD);
    let facts = &run.facts;
    let count = |s: pcbc_model::Severity| facts.iter().filter(|f| f.severity == s).count();
    let errors = count(pcbc_model::Severity::Error);
    if json {
        print_json(&serde_json::json!({
            "schema": PLACE_SCHEMA,
            "ok": errors == 0,
            "board": board.display().to_string(),
            "summary": {
                "errors": errors,
                "warnings": count(pcbc_model::Severity::Warning),
                "notes": count(pcbc_model::Severity::Note),
            },
            "facts": facts,
            "verdicts": run.verdicts,
            "placement": run.record,
            "kicad": run.kicad,
            "files": run.files,
            "stamp": run.stamp,
        }));
    } else {
        print_facts(facts);
        if let Some(r) = &run.record {
            for p in &r.parts {
                match (p.at, p.rotate) {
                    (Some((x, y)), Some(rot)) => println!("{} [{}] at ({x}, {y}) rotate {rot}", p.reference, p.how),
                    _ => println!("{} [{}] not placed", p.reference, p.how),
                }
            }
            for p in &r.fiducials {
                if let Some((x, y)) = p.at {
                    println!("{} [fiducial] at ({x}, {y})", p.reference);
                }
            }
            if let Some(o) = &r.outline {
                println!("outline ({}): {} x {} mm; sides {:?}", o.kind, o.width_mm, o.height_mm, o.sides);
            }
            for l in &r.loops {
                match l.nh {
                    Some(nh) => println!("loop {}: {nh:.3} nH ({})", l.name, l.stations.join(" -> ")),
                    None => println!("loop {}: not estimated ({})", l.name, l.notes.join("; ")),
                }
            }
            println!("airwire {:.3} mm ({})", r.airwire_mm, r.airwire);
        }
        println!("kicad: {}", serde_json::to_value(&run.kicad).unwrap_or_default());
        for f in &run.files {
            println!("wrote {f}");
        }
        println!(
            "{}: {} error(s), {} warning(s), {} note(s); stamp {}",
            if errors == 0 { "ok" } else { "failed" },
            errors,
            count(pcbc_model::Severity::Warning),
            count(pcbc_model::Severity::Note),
            &run.stamp.sha[..12]
        );
    }
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn summary(facts: &[Fact]) -> serde_json::Value {
    let count = |s: pcbc_model::Severity| facts.iter().filter(|f| f.severity == s).count();
    serde_json::json!({
        "errors": count(pcbc_model::Severity::Error),
        "warnings": count(pcbc_model::Severity::Warning),
        "notes": count(pcbc_model::Severity::Note),
    })
}

fn tail(ok: bool, facts: &[Fact], stamp: Option<&Stamp>) {
    let count = |s: pcbc_model::Severity| facts.iter().filter(|f| f.severity == s).count();
    println!(
        "{}: {} error(s), {} warning(s), {} note(s){}",
        if ok { "ok" } else { "failed" },
        count(pcbc_model::Severity::Error),
        count(pcbc_model::Severity::Warning),
        count(pcbc_model::Severity::Note),
        stamp.map(|s| format!("; stamp {}", &s.sha[..12])).unwrap_or_default()
    );
}

/// `pcbc judge`: everything the copper judge says, and what is open.
fn judge(board: &Path, json: bool, net: Option<&str>) -> ExitCode {
    let run = pcbc_stage::copper::judge(board, BUILD);
    let names = |f: &Fact| net.is_none_or(|n| f.message.contains(n) || f.items.iter().any(|i| i.contains(n)));
    let facts: Vec<Fact> = run.facts.iter().filter(|f| names(f)).cloned().collect();
    let open: Vec<&pcbc_judge::Open> = run.open.iter().filter(|o| net.is_none_or(|n| o.net == n)).collect();
    let ok = !facts.iter().any(Fact::is_error);
    if json {
        print_json(&serde_json::json!({
            "schema": JUDGE_SCHEMA,
            "ok": ok,
            "board": board.display().to_string(),
            "summary": summary(&facts),
            "facts": facts,
            "open": open,
            "placement": run.placement,
            "ms": run.ms,
        }));
    } else {
        print_facts(&facts);
        for o in &open {
            match &o.link {
                Some(l) => println!(
                    "open: {} {l} ({}){}",
                    o.net,
                    o.role.clone().unwrap_or_default(),
                    o.nearest.as_ref().map(|n| format!(": {} to {}, {:.3} mm", n.0, n.1, n.2)).unwrap_or_default()
                ),
                None => println!("open: {} in {} pieces", o.net, o.pieces),
            }
        }
        if let Some(p) = &run.placement {
            println!("placement {} ({:.0} ms); {:?} ms", p.source, p.ms, run.ms);
        }
        tail(ok, &facts, None);
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `pcbc route`: the route stage (`pcbc_stage::copper::run`).
fn route(board: &Path, json: bool, no_kicad: bool) -> ExitCode {
    let run = pcbc_stage::copper::run(board, &pcbc_stage::copper::Options { kicad: !no_kicad }, VERSION, BUILD);
    let ok = run.ok();
    if json {
        print_json(&serde_json::json!({
            "schema": ROUTE_SCHEMA,
            "ok": ok,
            "board": board.display().to_string(),
            "summary": summary(&run.facts),
            "facts": run.facts,
            "verdicts": run.verdicts,
            "open": run.open,
            "copper": run.copper,
            "kicad": run.kicad,
            "files": run.files,
            "stamp": run.stamp,
        }));
    } else {
        print_facts(&run.facts);
        println!("copper: {:?}; open: {}", run.copper, run.open.len());
        println!("kicad: {}", serde_json::to_value(&run.kicad).unwrap_or_default());
        for f in &run.files {
            println!("wrote {f}");
        }
        tail(ok, &run.facts, Some(&run.stamp));
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `pcbc draw`'s arguments.
struct DrawCall {
    net: String,
    pts: Vec<String>,
    layer: Option<String>,
    width: Option<f64>,
    link: Option<String>,
    via_drill: Option<f64>,
    via_diameter: Option<f64>,
    dry: bool,
}

fn exit(ok: bool) -> ExitCode {
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// A usage error as one fact, in the command's shape.
fn usage_fact(schema: &str, fact: Fact, json: bool) -> ExitCode {
    if json {
        print_json(&serde_json::json!({ "schema": schema, "ok": false, "facts": [fact] }));
    } else {
        print_facts(std::slice::from_ref(&fact));
    }
    ExitCode::from(2)
}

/// `pcbc draw`: the AI's router (`pcbc_stage::draw::draw`).
fn draw(board: &Path, call: DrawCall, json: bool) -> ExitCode {
    let nm = |v: f64| pcbc_model::layout::nm(v);
    let mut polylines = Vec::new();
    for p in &call.pts {
        match pcbc_judge::draw::parse_pts(p) {
            Ok(mut v) => polylines.append(&mut v),
            Err(e) => return usage_fact(DRAW_SCHEMA, Fact::error("draw.input", format!("--pts {p:?}: {e}")), json),
        }
    }
    let link = match call.link.as_deref().map(|k| pcbc_model::copper::LinkKey::parse(k).ok_or(k)) {
        None => None,
        Some(Ok(k)) => Some(k),
        Some(Err(k)) => return usage_fact(DRAW_SCHEMA, Fact::error("draw.input", format!("--link {k:?} is not FROM->TO, a compiled link's key")), json),
    };
    let args = pcbc_stage::draw::DrawArgs {
        request: pcbc_judge::draw::Request {
            net: call.net.clone(),
            polylines,
            layer: call.layer,
            width: call.width.map(nm),
            link,
            via_drill: call.via_drill.map(nm),
            via_diameter: call.via_diameter.map(nm),
        },
        dry: call.dry,
    };
    let run = pcbc_stage::draw::draw(board, BUILD, &args);
    let ok = run.ok();
    if json {
        let mut doc = serde_json::to_value(&run).unwrap_or_default();
        doc["schema"] = serde_json::json!(DRAW_SCHEMA);
        doc["ok"] = serde_json::json!(ok);
        doc["board"] = serde_json::json!(board.display().to_string());
        doc["net"] = serde_json::json!(call.net);
        doc["dry"] = serde_json::json!(call.dry);
        doc["summary"] = summary(&run.facts);
        print_json(&doc);
    } else {
        print_facts(&run.facts);
        for l in &run.lines {
            println!("{} {l}", if run.written { "wrote" } else { "would write" });
        }
        let links = |v: &[pcbc_judge::Open]| v.iter().filter(|o| o.link.is_some()).count();
        println!(
            "{}: open on {} {} -> {} ({} link(s) -> {}){}",
            run.route.as_deref().unwrap_or("draw"),
            call.net,
            run.open_before.len(),
            run.open_after.len(),
            links(&run.open_before),
            links(&run.open_after),
            if run.closed.is_empty() { String::new() } else { format!("; closed {}", run.closed.join(", ")) }
        );
        println!("ms {:?}", run.ms);
        tail(ok, &run.facts, None);
    }
    exit(ok)
}

/// `pcbc rip`: copper lines out of layout.core.star (`pcbc_stage::draw::rip`).
fn rip(board: &Path, targets: &[String], dry: bool, json: bool) -> ExitCode {
    let run = pcbc_stage::draw::rip(board, BUILD, targets, dry);
    let ok = run.ok();
    if json {
        let mut doc = serde_json::to_value(&run).unwrap_or_default();
        doc["schema"] = serde_json::json!(RIP_SCHEMA);
        doc["ok"] = serde_json::json!(ok);
        doc["board"] = serde_json::json!(board.display().to_string());
        doc["dry"] = serde_json::json!(dry);
        doc["summary"] = summary(&run.facts);
        print_json(&doc);
    } else {
        print_facts(&run.facts);
        println!("open on the nets touched: {} -> {}", run.open_before.len(), run.open_after.len());
        tail(ok, &run.facts, None);
    }
    exit(ok)
}

/// How `pcbc verify` was asked to run.
struct VerifyCall {
    fast: bool,
    keep_run: Option<PathBuf>,
    timeout: u64,
    baseline: Option<String>,
    board: Option<PathBuf>,
    record_dir: String,
    progress: bool,
}

/// `pcbc verify` (§25.10, §32.8, §34.6): the record and the review lens written into the project's record directory,
/// the text output or the record printed. Exit 0 when ok, else 1; with `--baseline`, 1 only on a regression or a
/// baseline that cannot be compared; 2 for a record directory outside the project's.
fn verify(project: &Path, physics: Option<&Path>, call: VerifyCall, json: bool) -> ExitCode {
    let Some(record_dir) = pcbc_verify::record::record_dir(&call.record_dir) else {
        eprintln!("--record-dir {}: the record directory is a relative path inside the project's directory, in none of a stage's working directories (.pcbc/<stage>/lock, staging, prev, ok)", call.record_dir);
        return ExitCode::from(2);
    };
    let kicad = (!call.fast).then(|| pcbc_verify::Kicad::find(std::time::Duration::from_secs(call.timeout)));
    let judged = match &kicad {
        None => pcbc_verify::Judged::Fast,
        Some(Ok(k)) => pcbc_verify::Judged::Full(k),
        Some(Err(f)) => pcbc_verify::Judged::NoKicad(f.clone()),
    };
    let baseline = call.baseline.as_deref().map(pcbc_verify::Baseline::named);
    let opts = pcbc_verify::Options {
        keep_run: call.keep_run,
        version: VERSION.into(),
        build: BUILD.into(),
        baseline,
        kicad: pcbc_ext::circuit::kicad(),
        board: call.board,
        progress: call.progress,
    };
    let v = pcbc_verify::verify(project, physics, judged, &opts);
    let dir = if project.is_dir() { project.to_path_buf() } else { project.parent().map(Path::to_path_buf).unwrap_or_default() };
    let mut write_fact = None;
    if dir.join(".").is_dir() && v.doc["project"].as_str().is_some_and(|p| !p.is_empty()) {
        if let Err(f) = pcbc_verify::record::write(&dir, &record_dir, v.mode.word(), &v.doc, v.lens.as_deref()) {
            write_fact = Some(*f);
        }
    }
    if json {
        print!("{}", pcbc_verify::record::json_text(&v.doc));
    } else {
        print!("{}", pcbc_verify::record::text(&v.doc));
    }
    if let Some(f) = write_fact {
        eprintln!("{f}");
        return ExitCode::from(1);
    }
    if v.fails() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}


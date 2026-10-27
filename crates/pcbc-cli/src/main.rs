//! `pcbc`: one binary, JSON everywhere (docs/rust-architecture.md §8).
//!
//! Exit codes: 0 no error fact, 1 an error fact, 2 a usage error or a command the Rust tool does not have yet.

use clap::{Parser, Subcommand};
use pcbc_model::{Fact, Stamp};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The build of the rules this binary runs (`build.rs`: a hash over the workspace's sources and standard library).
const BUILD: &str = env!("PCBC_BUILD");
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The version of `pcbc check --json`'s shape.
const CHECK_SCHEMA: &str = "pcbc.check/1";

#[derive(Parser)]
#[command(name = "pcbc", version, about = "PCBs from a physics spec, checked by validated tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Load a board and report every fact and every requirement's verdict.
    Check {
        board: PathBuf,
        #[arg(long)]
        json: bool,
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
    /// Compile requirements into widths, clearances and KiCad rules (migration step 2).
    Compile {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Lay out the schematic (migration step 3).
    Sch {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Place the parts (migration step 4).
    Place {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Route the copper (migration step 5).
    Route {
        board: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Run the external checkers and write the verdicts (migration step 6).
    Verify {
        board: PathBuf,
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
    /// Convert a Python board.py to board.star (tools/migrate_board.py during the migration).
    MigrateBoard {
        board: PathBuf,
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
        Command::Check { board, json } => check(&board, json),
        Command::Lang { json } => lang(json),
        Command::Std { path, json } => std_file(path.as_deref(), json),
        Command::Explain { code, json } => explain(code.as_deref(), json),
        Command::Compile { .. } => not_yet("compile", "2"),
        Command::Sch { .. } => not_yet("sch", "3"),
        Command::Place { .. } => not_yet("place", "4"),
        Command::Route { .. } => not_yet("route", "5"),
        Command::Verify { .. } => not_yet("verify", "6"),
        Command::Fab { .. } => not_yet("fab", "7"),
        Command::Build { .. } => not_yet("build", "2-7"),
        Command::Tool { .. } => not_yet("tool", "8"),
        Command::Fetch { .. } => not_yet("fetch", "8"),
        Command::MigrateBoard { .. } => not_yet("migrate-board (use tools/migrate_board.py)", "1, as a Python script"),
    }
}

fn lang(json: bool) -> ExitCode {
    let statements = pcbc_lang::table::describe();
    if json {
        print_json(&serde_json::json!({
            "schema": pcbc_lang::table::SCHEMA,
            "pcbc_version": VERSION,
            "statements": statements,
            "part_call": pcbc_lang::table::part_call(),
            "values": [{ "name": "NC", "doc": "a pin left unconnected on purpose: U1(\"U1\", IO18=NC)" }],
            "stdlib": pcbc_lang::stdlib_exports(),
        }));
        return ExitCode::SUCCESS;
    }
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
                format!(" (absent when {}: {code})", f["absent"]["when"].as_str().unwrap_or(""))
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
    println!("\nplacing a part:");
    for (k, v) in pcbc_lang::table::part_call().as_object().into_iter().flatten() {
        println!("  {k}: {}", v.as_str().unwrap_or(""));
    }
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
    let codes: Vec<(&str, &str)> = match code {
        None => pcbc_check::CODES.to_vec(),
        Some(c) => match pcbc_check::explain(c) {
            Some(text) => vec![(c, text)],
            None => {
                let prefix = c.split('.').next().unwrap_or(c);
                let near: Vec<&str> =
                    pcbc_check::CODES.iter().map(|(k, _)| *k).filter(|k| k.starts_with(prefix)).collect();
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
        let v: Vec<serde_json::Value> =
            codes.iter().map(|(c, m)| serde_json::json!({ "code": c, "meaning": m })).collect();
        print_json(&serde_json::Value::Array(v));
    } else {
        codes.iter().for_each(|(c, m)| println!("{c}: {m}"));
    }
    ExitCode::SUCCESS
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
            "stamp": stamp,
        }));
    } else {
        for f in &report.facts {
            println!("{f}");
            for t in &f.trace {
                println!("    called from {t}");
            }
        }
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

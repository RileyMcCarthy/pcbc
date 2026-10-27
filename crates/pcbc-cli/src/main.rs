//! `pcbc`: one binary, JSON everywhere (docs/rust-architecture.md §8).
//!
//! Exit codes: 0 no error fact, 1 an error fact, 2 a usage error or a command the Rust tool does not have yet.

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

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
    /// The board language: every statement, its subject and its fields.
    Lang {
        #[arg(long)]
        json: bool,
    },
    /// What a fact code means.
    Explain { code: String },
    /// Compile requirements into widths, clearances and KiCad rules (migration step 2).
    Compile { board: PathBuf },
    /// Lay out the schematic (migration step 3).
    Sch { board: PathBuf },
    /// Place the parts (migration step 4).
    Place { board: PathBuf },
    /// Route the copper (migration step 5).
    Route { board: PathBuf },
    /// Run the external checkers and write the verdicts (migration step 6).
    Verify { board: PathBuf },
    /// Write the fab package (migration step 7).
    Fab { board: PathBuf },
    /// Every stage, in order.
    Build { board: PathBuf },
    /// The AI session (migration step 8).
    Tool { args: Vec<String> },
    /// Fetch a part by LCSC number (migration step 8).
    Fetch { lcsc: String },
    /// Convert a Python board.py to board.star (tools/migrate_board.py during the migration).
    MigrateBoard { board: PathBuf },
}

fn not_yet(what: &str, step: &str) -> ExitCode {
    let doc = serde_json::json!({
        "ok": false,
        "facts": [{
            "code": "cli.not_yet",
            "severity": "error",
            "message": format!("{what} is not in the Rust tool yet: migration step {step} (docs/rust-migration.md)"),
        }],
    });
    println!("{doc}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check { board, json } => check(&board, json),
        Command::Lang { json } => {
            let table = pcbc_lang::table::describe();
            if json {
                println!("{}", serde_json::to_string_pretty(&table).unwrap_or_default());
            } else {
                for s in table.as_array().into_iter().flatten() {
                    println!(
                        "{}  [{}; subject {}]\n    {}",
                        s["statement"].as_str().unwrap_or(""),
                        s["role"].as_str().unwrap_or(""),
                        s["subject"].as_str().unwrap_or(""),
                        s["doc"].as_str().unwrap_or("")
                    );
                    for key in ["positional", "named"] {
                        for f in s[key].as_array().into_iter().flatten() {
                            let req = if f["required"].as_bool() == Some(true) { " (required)" } else { "" };
                            println!(
                                "      {}: {}{} — {}",
                                f["name"].as_str().unwrap_or(""),
                                f["type"].as_str().unwrap_or(""),
                                req,
                                f["doc"].as_str().unwrap_or("")
                            );
                        }
                    }
                    if let Some(v) = s["variadic"].as_object() {
                        println!(
                            "      *{}: {} — {}",
                            v["name"].as_str().unwrap_or(""),
                            v["type"].as_str().unwrap_or(""),
                            v["doc"].as_str().unwrap_or("")
                        );
                    }
                }
                println!("\nstandard library: {}", pcbc_lang::stdlib_names().join(", "));
            }
            ExitCode::SUCCESS
        }
        Command::Explain { code } => match pcbc_check::explain(&code) {
            Some(text) => {
                println!("{code}: {text}");
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("no fact code {code:?}; `pcbc explain --help`, or see the code list in pcbc-check");
                ExitCode::from(2)
            }
        },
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

fn check(board: &Path, json: bool) -> ExitCode {
    let design = pcbc_lang::load_board(board);
    let report = pcbc_check::check(&design);
    let stamp = pcbc_lang::stamp("check", &design.reads);
    if json {
        let doc = serde_json::json!({
            "ok": report.ok,
            "board": board.display().to_string(),
            "summary": report.summary,
            "facts": report.facts,
            "verdicts": report.verdicts,
            "stamp": stamp,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else {
        for f in &report.facts {
            println!("{f}");
            for t in &f.trace {
                println!("    called from {t}");
            }
        }
        let s = &report.summary;
        println!(
            "{}: {} part(s), {} placed, {} net(s), {} requirement(s); {} error(s), {} warning(s), {} note(s); stamp {}",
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

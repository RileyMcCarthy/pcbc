//! `pcbc verify --baseline HEAD` in a real two-commit repository (docs/rust-architecture.md §25.10, §25.17 builder B,
//! §32.8): the h2h corpus's buck kicad-r1 project under the gate's physics file. A 5V segment narrowed from 1 to 0.4 mm
//! in the working tree (the Path needs 0.781437 mm at 2 A and 10 °C) is a regression against HEAD, and the exit code is
//! 1; committed, and widened back in the working tree, it is an improvement against HEAD, and the exit code is 0
//! although the board still fails other requirements. KiCad is a stand-in kicad-cli that writes the pinned KiCad's
//! recorded export of the sheet.

use std::path::{Path, PathBuf};
use std::process::Command;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            copy(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// A stand-in kicad-cli in `dir` that writes buck kicad-r1's recorded export wherever `-o` says.
fn kicad(dir: &Path) -> PathBuf {
    let answer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/circuit/corpus/buck-kicad-r1.net");
    let path = dir.join("MacOS/kicad-cli");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("#!/bin/sh\nwhile [ $# -gt 0 ]; do if [ \"$1\" = -o ]; then out=$2; fi; shift; done\ncat '{}' > \"$out\"\n", answer.display())).unwrap();
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path
}

/// `pcbc verify buck/kicad-r1 --physics buck.gate-h2h.physics.star --fast` in `repo` with `args`.
fn pcbc(repo: &Path, cli: &Path, args: &[&str]) -> (i32, String) {
    let mut all = vec!["verify", "buck/kicad-r1", "--physics", "buck.gate-h2h.physics.star", "--fast"];
    all.extend(args);
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(&all).env("PCBC_KICAD_CLI", cli).current_dir(repo).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

fn verify(repo: &Path, cli: &Path) -> (i32, serde_json::Value) {
    let (code, out) = pcbc(repo, cli, &["--baseline", "HEAD", "--json"]);
    (code, serde_json::from_str(&out).unwrap())
}

fn of<'a>(doc: &'a serde_json::Value, code: &str) -> Vec<&'a serde_json::Value> {
    doc["facts"].as_array().unwrap().iter().filter(|f| f["code"] == code).collect()
}

const CURRENT: &str = "Path(5V:L1.2>C_OUT1.1>J_OUT.1)";

#[test]
fn baseline_head_catches_a_regression_and_reports_an_improvement() {
    let ws = pcbc_ext::Workspace::new("two-commits").unwrap();
    let tools = pcbc_ext::Workspace::new("two-commits-kicad").unwrap();
    let cli = kicad(tools.path());
    let repo = ws.path();
    for e in std::fs::read_dir(corpus()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "star") {
            std::fs::copy(&p, repo.join(p.file_name().unwrap())).unwrap();
        }
    }
    copy(&corpus().join("components"), &repo.join("components"));
    copy(&corpus().join("buck/kicad-r1"), &repo.join("buck/kicad-r1"));
    std::fs::write(repo.join(".gitignore"), ".pcbc/\n").unwrap();
    git(repo, &["init", "-q"]);
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "clean"]);
    let board = repo.join("buck/kicad-r1/buck.kicad_pcb");
    let clean = std::fs::read_to_string(&board).unwrap();
    // The 1 mm 5V segment from L1.2 (121.146999, 111.8) to C_OUT1.1 (123.5, 111.8), narrowed to 0.4 mm.
    let k = pcbc_kicad::pcb::read(&clean, "buck.kicad_pcb").unwrap();
    let t = k.tracks.iter().find(|t| t.net.as_deref() == Some("5V") && t.start == (121_146_999, 111_800_000) && t.end == (123_500_000, 111_800_000)).unwrap();
    assert_eq!(t.width, 1_000_000);
    let span = &clean[t.loc.bytes.clone()];
    let narrowed = format!("{}{}{}", &clean[..t.loc.bytes.start], span.replacen("(width 1)", "(width 0.4)", 1), &clean[t.loc.bytes.end..]);
    assert_ne!(narrowed, clean);
    std::fs::write(&board, &narrowed).unwrap();
    let (code, doc) = verify(repo, &cli);
    let reg = of(&doc, "baseline.regression");
    let current: Vec<&&serde_json::Value> = reg.iter().filter(|f| f["items"] == serde_json::json!([CURRENT, "current"])).collect();
    assert_eq!(current.len(), 1, "{reg:#?}");
    // The regression quotes the board as it is now (its 0.4 mm narrowest), never the baseline's 1 mm.
    let words = current[0]["message"].as_str().unwrap();
    let now = doc["verdicts"].as_array().unwrap().iter().find(|v| v["req"] == CURRENT && v["property"] == "current").unwrap();
    assert_eq!(now["status"], "fail");
    assert_eq!(words, format!("{CURRENT} current: passed at the baseline, fails now: {}", now["reason"].as_str().unwrap()));
    assert!(words.contains("L1.2->C_OUT1.1 fail: 0.4 mm narrowest"), "{words}");
    assert_eq!(code, 1);
    assert_eq!(doc["summary"]["regressions"], reg.len());
    assert_eq!(doc["baseline"]["commit"], git(repo, &["rev-parse", "HEAD"]));
    git(repo, &["commit", "-qam", "narrowed"]);
    std::fs::write(&board, &clean).unwrap();
    let (code, doc) = verify(repo, &cli);
    assert!(of(&doc, "baseline.regression").is_empty(), "{:#?}", of(&doc, "baseline.regression"));
    let better = of(&doc, "baseline.improved");
    assert!(better.iter().any(|f| f["items"] == serde_json::json!([CURRENT, "current"])), "{better:#?}");
    assert_eq!(doc["ok"], false, "the board still fails other requirements");
    assert_eq!(code, 0);
}

/// The gate fails closed (§25.10): `--baseline HEAD` with no repository, and a revision the repository does not have,
/// exit 1 on `baseline.unavailable`; `--baseline <file>` names a prior record when that file exists, and the board
/// against its own record exits 0 although it fails its spec. The text output's summary counts the regressions.
#[test]
fn the_gate_fails_closed_and_takes_a_file() {
    let ws = pcbc_ext::Workspace::new("gate-closed").unwrap();
    let tools = pcbc_ext::Workspace::new("gate-closed-kicad").unwrap();
    let cli = kicad(tools.path());
    let repo = ws.path();
    for e in std::fs::read_dir(corpus()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "star") {
            std::fs::copy(&p, repo.join(p.file_name().unwrap())).unwrap();
        }
    }
    copy(&corpus().join("components"), &repo.join("components"));
    copy(&corpus().join("buck/kicad-r1"), &repo.join("buck/kicad-r1"));
    std::fs::write(repo.join(".gitignore"), ".pcbc/\n").unwrap();
    let run = |baseline: &str, json: bool| {
        let mut args = vec!["--baseline", baseline];
        if json {
            args.push("--json");
        }
        pcbc(repo, &cli, &args)
    };
    let (code, out) = run("HEAD", true);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(of(&doc, "baseline.unavailable").len(), 1, "{out}");
    assert_eq!(code, 1, "no repository");
    git(repo, &["init", "-q"]);
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "clean"]);
    let (code, out) = run("no-such-revision", true);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(of(&doc, "baseline.unavailable").len(), 1, "{out}");
    assert_eq!(code, 1, "no such revision");
    let (code, out) = run("HEAD", true);
    assert_eq!(code, 0, "{out}");
    std::fs::copy(repo.join("buck/kicad-r1/.pcbc/verify/fast.json"), repo.join("then.json")).unwrap();
    let (code, out) = run("then.json", true);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((doc["baseline"]["against"].as_str(), doc["baseline"]["commit"].is_null(), doc["baseline"]["available"].as_bool()), (Some("file then.json"), true, Some(true)), "{out}");
    assert_eq!((code, doc["ok"].as_bool()), (0, Some(false)));
    let (code, text) = run("then.json", false);
    assert_eq!(code, 0);
    assert!(text.lines().last().unwrap().contains(", 0 regression(s), 0 improvement(s); stamp "), "{text}");
}

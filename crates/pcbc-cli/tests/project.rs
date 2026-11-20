//! `pcbc spec init`, `pcbc spec record` and `pcbc check` on a KiCad project (docs/rust-architecture.md §32.4, §32.5,
//! §32.10, §32.17 M3): the binary on copies of the corpus's given circuits, which have no board. KiCad is a stand-in
//! kicad-cli that writes the pinned KiCad's recorded export of the sheet (`tests/fixtures/circuit/corpus/`) and counts
//! its calls; the slow tier runs the pinned kicad-cli itself.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus() -> PathBuf {
    root().join("tests/corpus/h2h-2026-11")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_tree(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// A copy of a given circuit's project (its project file and sheet; no board) where the commands may write, with a
/// stand-in kicad-cli that writes the circuit's recorded export.
struct Project {
    dir: PathBuf,
    tools: PathBuf,
    stem: &'static str,
}

impl Project {
    fn given(stem: &'static str) -> Project {
        Project::of(stem, &corpus().join(format!("given/{stem}")), &root().join(format!("tests/fixtures/circuit/corpus/given-{stem}.net")))
    }

    /// A corpus arm's project (its project file, sheet, board and rules file), with its recorded export.
    fn arm(stem: &'static str, arm: &str) -> Project {
        let p = Project::of(stem, &corpus().join(format!("{stem}/{arm}")), &root().join(format!("tests/fixtures/circuit/corpus/{stem}-{arm}.net")));
        for ext in ["kicad_pcb", "kicad_dru"] {
            let from = corpus().join(format!("{stem}/{arm}/{stem}.{ext}"));
            if from.exists() {
                std::fs::copy(from, p.dir.join(format!("{stem}.{ext}"))).unwrap();
            }
        }
        p
    }

    /// A circuit fixture's project (`tests/fixtures/circuit/<name>/`, its project `fx`) with its recorded export.
    fn fixture(name: &str) -> Project {
        let at = root().join("tests/fixtures/circuit").join(name);
        Project::of("fx", &at, &at.join("kicad.net"))
    }

    /// The project `stem` copied from `from`, the stand-in kicad-cli answering with `answer`.
    fn of(stem: &'static str, from: &Path, answer: &Path) -> Project {
        let base = std::env::temp_dir().join(format!("pcbc-cli-project-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, tools) = (base.join(stem), base.join("tools"));
        std::fs::create_dir_all(&dir).unwrap();
        for ext in ["kicad_pro", "kicad_sch"] {
            std::fs::copy(from.join(format!("{stem}.{ext}")), dir.join(format!("{stem}.{ext}"))).unwrap();
        }
        let calls = tools.join("calls");
        let script = format!(
            "#!/bin/sh\necho call >> '{}'\nwhile [ $# -gt 0 ]; do if [ \"$1\" = -o ]; then out=$2; fi; shift; done\ncat '{}' > \"$out\"\n",
            calls.display(),
            answer.display()
        );
        std::fs::create_dir_all(tools.join("MacOS")).unwrap();
        std::fs::write(tools.join("MacOS/kicad-cli"), script).unwrap();
        std::fs::set_permissions(tools.join("MacOS/kicad-cli"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        Project { dir, tools, stem }
    }

    /// The corpus's part library, as `components/` beside the physics file.
    fn with_parts(self) -> Project {
        copy_tree(&corpus().join("components"), &self.dir.join("components"));
        self
    }

    /// The corpus's physics file `file` as this project's, with the requirements it loads and the fab profile they
    /// load beside it.
    fn with_physics(self, file: &str) -> Project {
        let reqs = format!("{}_reqs.star", self.stem);
        for f in [reqs.as_str(), "h2h_2026_11.star"] {
            std::fs::copy(corpus().join(f), self.dir.join(f)).unwrap();
        }
        std::fs::copy(corpus().join(file), self.physics()).unwrap();
        self
    }

    fn physics(&self) -> PathBuf {
        self.dir.join(format!("{}.physics.star", self.stem))
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.tools.join("calls")).map_or(0, |s| s.lines().count())
    }

    /// `pcbc ARGS` with the stand-in kicad-cli: its exit code, stdout and stderr.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_pcbc"))
            .args(args)
            .env("PCBC_KICAD_CLI", self.tools.join("MacOS/kicad-cli"))
            .output()
            .expect("run pcbc");
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// `pcbc COMMAND <project> ARGS --json`: the exit code and the one JSON document.
    fn json(&self, command: &[&str], args: &[&str]) -> (i32, serde_json::Value) {
        let dir = self.dir.display().to_string();
        let mut all: Vec<&str> = command.to_vec();
        all.push(&dir);
        all.extend(args);
        all.push("--json");
        let (code, out, err) = self.run(&all);
        (code, serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}{err}")))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        if let Some(base) = self.dir.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

fn codes(doc: &serde_json::Value, severity: &str) -> Vec<String> {
    let mut v: Vec<String> = doc["facts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == severity)
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

fn messages(doc: &serde_json::Value, code: &str) -> Vec<String> {
    doc["facts"].as_array().unwrap().iter().filter(|f| f["code"] == code).map(|f| f["message"].as_str().unwrap().to_string()).collect()
}

/// A project with no board inits and checks (§32.4): init writes the physics file with every net of `given/buck`
/// stated (GND Ground, VIN a Rail by U1.VIN's role, five Nets) and its record; check on it, with the corpus's parts
/// beside it, errs only on init's 8 gaps, and its record equals the sheet. The circuit is exported once and cached.
#[test]
fn a_boardless_project_inits_and_checks() {
    let p = Project::given("buck").with_parts();
    assert!(!p.dir.join("buck.kicad_pcb").exists());
    let (code, init) = p.json(&["spec", "init"], &[]);
    assert_eq!(code, 0, "{init:#}");
    assert_eq!((init["schema"].as_str(), init["command"].as_str(), init["written"].as_bool()), (Some("pcbc.spec/1"), Some("init"), Some(true)));
    let statements: Vec<(String, String)> = init["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["net"].as_str().unwrap().to_string(), n["statement"].as_str().unwrap_or("none").to_string()))
        .collect();
    let want: Vec<(String, String)> =
        [("5V", "Net"), ("BOOT", "Net"), ("EN", "Net"), ("FB", "Net"), ("GND", "Ground"), ("SW", "Net"), ("VIN", "Rail")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
    assert_eq!(statements, want);
    let vin = init["nets"].as_array().unwrap().iter().find(|n| n["net"] == "VIN").unwrap();
    assert_eq!(vin["power_pins"], serde_json::json!([{ "pin": "U1.3", "name": "VIN", "role": "power_in", "by": "entry" }]));
    let text = std::fs::read_to_string(p.physics()).unwrap();
    assert!(text.contains("\nBoard(fab = GAP)\n") && text.contains("\nRail(\"VIN\", nominal = GAP, tol_pct = GAP)\n") && text.contains("\nNetlist(\n"), "{text}");
    let (code, check) = p.json(&["check"], &[]);
    assert_eq!(code, 1);
    assert_eq!(check["schema"], "pcbc.check/2");
    assert_eq!(codes(&check, "error"), vec!["spec.gap"; 8], "{:#?}", check["facts"]);
    assert_eq!(check["circuit"]["record"], "equal");
    assert_eq!((check["circuit"]["parts"].as_u64(), check["circuit"]["cached"].as_bool()), (Some(13), Some(true)));
    assert_eq!(p.calls(), 1, "init exported the circuit; check read the cache");
}

/// Init never overwrites a physics file (`spec.exists`, E): the file stays as it was, and KiCad is not asked.
#[test]
fn init_refuses_an_existing_file() {
    let p = Project::given("buck");
    std::fs::write(p.physics(), "# the owner's\n").unwrap();
    let (code, doc) = p.json(&["spec", "init"], &[]);
    assert_eq!(code, 1);
    assert_eq!(codes(&doc, "error"), ["spec.exists"]);
    assert_eq!(std::fs::read_to_string(p.physics()).unwrap(), "# the owner's\n");
    assert_eq!(p.calls(), 0);
}

/// `--fab NAME` loads the standard library's profile by name, so the fab is no gap; a name the library lacks is a
/// usage error naming the profiles it has; `--fab FILE:SYMBOL` loads a profile of the project's own, and one that is no
/// file and name is a usage error.
#[test]
fn init_names_a_fab_profile() {
    let p = Project::given("buck").with_parts();
    let (code, _) = p.json(&["spec", "init"], &["--fab", "jlcpcb_2l_1oz"]);
    assert_eq!(code, 0);
    let text = std::fs::read_to_string(p.physics()).unwrap();
    assert!(text.contains("\nload(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\n\nBoard(fab = jlcpcb_2l_1oz)\n"), "{text}");
    let (_, check) = p.json(&["check"], &[]);
    assert_eq!(codes(&check, "error"), vec!["spec.gap"; 7], "{:#?}", check["facts"]);

    std::fs::remove_file(p.physics()).unwrap();
    let (code, out, err) = p.run(&["spec", "init", p.dir.to_str().unwrap(), "--fab", "jlcpcb_9l"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("\"jlcpcb_9l\" is no fab profile") && err.contains("jlcpcb_2l_1oz"), "{err}");
    assert!(!p.physics().exists());

    // FILE:SYMBOL is written as code, so it must name a file and a name a physics file can load: a SYMBOL that is
    // empty, a number, two words or a keyword, or an empty FILE, is a usage error and nothing is written.
    for bad in ["x.star:", "x.star:1.5", "a b:c d", "x.star:if", ":h2h_2026_11"] {
        let (code, out, err) = p.run(&["spec", "init", p.dir.to_str().unwrap(), "--fab", bad]);
        assert_eq!((code, out.as_str()), (2, ""), "{bad}: {err}");
        assert!(err.contains("--fab FILE:SYMBOL"), "{bad}: {err}");
        assert!(!p.physics().exists(), "{bad}");
    }

    std::fs::copy(corpus().join("h2h_2026_11.star"), p.dir.join("h2h_2026_11.star")).unwrap();
    let (code, _) = p.json(&["spec", "init"], &["--fab", "h2h_2026_11.star:h2h_2026_11"]);
    assert_eq!(code, 0);
    let text = std::fs::read_to_string(p.physics()).unwrap();
    assert!(text.contains("\nload(\"h2h_2026_11.star\", \"h2h_2026_11\")\n\nBoard(fab = h2h_2026_11)\n"), "{text}");
    let (_, check) = p.json(&["check"], &[]);
    assert_eq!(codes(&check, "error"), vec!["spec.gap"; 7], "{:#?}", check["facts"]);
}

/// A physics file that cannot be written is the system's error (`stage.write`), and nothing is left half written.
#[test]
fn a_physics_file_that_cannot_be_written_is_a_fact() {
    let p = Project::given("buck");
    let elsewhere = p.dir.parent().unwrap().join("locked");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    let target = elsewhere.join("buck.physics.star");
    let (code, doc) = p.json(&["spec", "init"], &["--physics", target.to_str().unwrap()]);
    std::fs::set_permissions(&elsewhere, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert_eq!(code, 1);
    assert_eq!(codes(&doc, "error"), ["stage.write"], "{doc:#}");
    assert_eq!(doc["written"], false);
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

/// A write that fails partway leaves nothing behind: with the file size limited to one block (and the signal that
/// limit raises ignored, so the write returns its error), init's file is cut short; `stage.write` names it, and neither
/// the physics file nor the file it was being written into is left. The circuit is cached first, so only init writes.
#[test]
fn a_write_that_fails_partway_leaves_nothing() {
    let p = Project::given("buck");
    let (code, check) = p.json(&["check"], &[]);
    assert_eq!((code, codes(&check, "error")), (1, vec!["load.read".to_string()]));
    let files = || {
        let mut v: Vec<_> = std::fs::read_dir(&p.dir).unwrap().flatten().map(|e| e.file_name()).collect();
        v.sort();
        v
    };
    let before = files();
    let script = format!("trap '' XFSZ; ulimit -f 1; exec '{}' spec init '{}' --json", env!("CARGO_BIN_EXE_pcbc"), p.dir.display());
    let out = Command::new("/bin/sh").args(["-c", &script]).env("PCBC_KICAD_CLI", p.tools.join("MacOS/kicad-cli")).output().unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(out.status.code(), Some(1), "{doc:#}");
    assert_eq!(codes(&doc, "error"), ["stage.write"], "{doc:#}");
    assert!(messages(&doc, "stage.write")[0].contains("File too large"), "{doc:#}");
    assert_eq!(doc["written"], false);
    assert_eq!(files(), before);
    // Unlimited, the same file is longer than the limit's block, so the limit cut it short.
    assert_eq!(p.json(&["spec", "init"], &[]).0, 0);
    assert!(std::fs::metadata(p.physics()).unwrap().len() > 1024);
}

/// A circuit KiCad's export gives with an error is no circuit to accept: spec init and spec record write no record
/// of it, and say why by the sheet's own facts (`duplicate_reference`: two symbols both R1, `sch.duplicate_reference`).
/// A file already there is left as it was.
#[test]
fn a_circuit_with_errors_is_not_recorded() {
    let p = Project::fixture("duplicate_reference");
    let (code, init) = p.json(&["spec", "init"], &[]);
    assert_eq!(code, 1);
    assert_eq!(codes(&init, "error"), ["sch.duplicate_reference"], "{init:#}");
    assert_ne!(init["written"], true);
    assert!(!p.physics().exists());
    std::fs::write(p.physics(), "Ground(\"GND\")\n").unwrap();
    let (code, record) = p.json(&["spec", "record"], &[]);
    assert_eq!(code, 1);
    assert_eq!(codes(&record, "error"), ["sch.duplicate_reference"], "{record:#}");
    assert_ne!(record["written"], true);
    assert_eq!(std::fs::read_to_string(p.physics()).unwrap(), "Ground(\"GND\")\n");
}

/// The record follows a circuit change only by `spec record` (§32.5): the gate's physics recorded against the h2h
/// circuit, on `given/buck`, is drift (R_EN_BOT new, R_EN's Value and MPN, EN and GND gaining its pins); `spec record`
/// rewrites the record and prints those differences as absorbed; check then finds no drift and no error; a second
/// `spec record` writes nothing.
#[test]
fn spec_record_absorbs_the_sheets_change() {
    let p = Project::given("buck").with_parts().with_physics("buck.gate-h2h.physics.star");
    let before = std::fs::read_to_string(p.physics()).unwrap();
    let (code, check) = p.json(&["check"], &[]);
    assert_eq!(code, 1);
    assert_eq!(check["circuit"]["record"], "changed");
    let drift = messages(&check, "spec.netlist_changed");
    assert_eq!(drift.len(), 6, "{drift:#?}");
    assert!(drift.iter().any(|m| m.starts_with("part R_EN_BOT is new")) && drift.iter().any(|m| m.starts_with("part R_EN:")), "{drift:#?}");
    let (code, record) = p.json(&["spec", "record"], &[]);
    assert_eq!(code, 0, "{record:#}");
    assert_eq!((record["written"].as_bool(), record["put"].as_str()), (Some(true), Some("replaced")));
    let absorbed: Vec<&str> = record["absorbed"].as_array().unwrap().iter().map(|f| f["message"].as_str().unwrap()).collect();
    assert_eq!(absorbed.len(), 6);
    assert!(drift.iter().all(|m| absorbed.contains(&m.as_str())), "{absorbed:#?}");
    let after = std::fs::read_to_string(p.physics()).unwrap();
    let head = before.find("Netlist(").unwrap();
    assert_eq!(after[..head], before[..head], "the statements before the record");
    assert!(after.contains("\"R_EN_BOT\": (\"105k\", \"0402WGF1053TCE\", \"R_0402_1005Metric\"),"), "{after}");
    let (code, check) = p.json(&["check"], &[]);
    assert_eq!((code, check["circuit"]["record"].as_str()), (0, Some("equal")), "{:#?}", check["facts"]);
    let (code, again) = p.json(&["spec", "record"], &[]);
    assert_eq!((code, again["written"].as_bool(), again["absorbed"].as_array().map(Vec::len)), (0, Some(false), Some(0)));
    assert_eq!(std::fs::read_to_string(p.physics()).unwrap(), after);
}

/// A physics file with no record gets one appended, absorbing `spec.no_record`; one with two top-level records, or
/// that does not parse, is not rewritten; a project with no physics file has none to rewrite.
#[test]
fn spec_record_appends_or_refuses() {
    let p = Project::given("buck");
    let (code, doc) = p.json(&["spec", "record"], &[]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["load.read".to_string()]));
    std::fs::write(p.physics(), "Ground(\"GND\")").unwrap();
    let (code, doc) = p.json(&["spec", "record"], &[]);
    assert_eq!((code, doc["put"].as_str()), (0, Some("appended")));
    assert_eq!(doc["absorbed"].as_array().unwrap().iter().map(|f| f["code"].as_str().unwrap()).collect::<Vec<_>>(), ["spec.no_record"]);
    let text = std::fs::read_to_string(p.physics()).unwrap();
    assert!(text.starts_with("Ground(\"GND\")\n\nNetlist(\n    nets = {\n"), "{text}");
    std::fs::write(p.physics(), format!("{text}\n{text}")).unwrap();
    let (code, doc) = p.json(&["spec", "record"], &[]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["load.eval".to_string()]));
    assert!(messages(&doc, "load.eval")[0].contains("lines 3 and "), "{doc:#}");
    std::fs::write(p.physics(), "Netlist(").unwrap();
    let (code, doc) = p.json(&["spec", "record"], &[]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["load.syntax".to_string()]));
    assert_eq!(std::fs::read_to_string(p.physics()).unwrap(), "Netlist(");
}

/// A physics file that stops loading after its record is a prefix of itself: check compares no record (`record`
/// null, said so in the text) and reports only what stopped it, though the record it read differs from the sheet (EN
/// dropped from it); `spec record` on the same file absorbs that difference.
#[test]
fn check_compares_no_record_of_a_file_that_stops() {
    let p = Project::given("buck").with_parts();
    assert_eq!(p.json(&["spec", "init"], &[]).0, 0);
    let text = std::fs::read_to_string(p.physics()).unwrap();
    let en = "        \"EN\": [\"R_EN.2\", \"R_EN_BOT.1\", \"U1.5\"],\n";
    assert!(text.contains(en), "{text}");
    std::fs::write(p.physics(), format!("{}fail(\"stop\")\n", text.replace(en, ""))).unwrap();
    let (code, check) = p.json(&["check"], &[]);
    assert_eq!(code, 1);
    let errors: Vec<String> = codes(&check, "error").into_iter().filter(|c| c != "spec.gap").collect();
    assert_eq!(errors, ["load.eval"], "the gaps it read before the stop, and the stop: {:#?}", check["facts"]);
    assert_eq!(check["circuit"]["record"], serde_json::Value::Null);
    let (_, out, _) = p.run(&["check", p.dir.to_str().unwrap()]);
    assert!(out.lines().last().unwrap().contains("; record not compared (the physics file stops loading); "), "{out}");
    let (_, record) = p.json(&["spec", "record"], &[]);
    let absorbed: Vec<&str> = record["absorbed"].as_array().unwrap().iter().map(|f| f["message"].as_str().unwrap()).collect();
    assert_eq!(absorbed, ["net EN is new on the sheet: R_EN.2, R_EN_BOT.1, U1.5"]);
}

/// The twins of check's CLI tests on a project: the gate's physics on its own circuit is ok (exit 0, no error), every
/// fact has one shape, the requirements carry their sources, the stamp names every file read (the sheet, the physics
/// file and what it loads, the parts) and KiCad, and two runs print the same document.
#[test]
fn check_on_a_project_speaks_as_check_does() {
    let p = Project::given("buck").with_parts().with_physics("buck.gate.physics.star");
    let (code, doc) = p.json(&["check"], &[]);
    assert_eq!(code, 0, "{:#?}", doc["facts"]);
    assert_eq!(doc["ok"], true);
    assert!(codes(&doc, "error").is_empty());
    assert_eq!((doc["summary"]["entries"].as_u64(), doc["summary"]["instances"].as_u64()), (Some(22), Some(13)));
    assert!(doc["summary"].get("parts").is_none(), "the summary counts the library's entries, the circuit the sheet's parts");
    assert_eq!(doc["circuit"]["parts"], 13);
    for f in doc["facts"].as_array().unwrap() {
        for key in ["code", "severity", "subject", "req", "at", "trace", "message", "numbers", "items", "related", "places"] {
            assert!(f.get(key).is_some(), "{key} missing from {f}");
        }
    }
    let reqs = doc["requirements"].as_array().unwrap();
    let path = reqs.iter().find(|r| r["id"] == "Path(SW:U1.SW>L1.1)").unwrap_or_else(|| panic!("{reqs:#?}"));
    assert!(path["body"]["Path"]["amps"]["source"]["cite"].as_str().unwrap().contains("SPEC-buck item 7"), "{path:#}");
    let reads = doc["stamp"]["reads"].as_object().unwrap();
    for f in [
        "project/buck.kicad_pro",
        "project/buck.kicad_sch",
        "buck.physics.star",
        "buck_reqs.star",
        "h2h_2026_11.star",
        "components/TI/TPS54202DDCR/part.star",
        "components/UniOhm/0402WGF1053TCE/part.star",
    ] {
        assert!(reads.contains_key(f), "{f} not in {reads:?}");
    }
    assert_eq!(doc["stamp"]["tools"]["kicad-cli"], "10.99.0-6353-g0ef63a79e8");
    assert_eq!(doc["circuit"]["sheets"][0]["file"], "buck.kicad_sch");
    assert_eq!(doc["circuit"]["cached"], false, "the first command exports");
    let (_, a) = p.json(&["check"], &[]);
    let (_, b) = p.json(&["check"], &[]);
    assert_eq!(a["circuit"]["cached"], true);
    assert_eq!(a.to_string(), b.to_string());
    // The text speaks the same facts.
    let (code, text, _) = p.run(&["check", p.dir.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert!(text.lines().last().unwrap().starts_with("ok: 22 library entries, 13 instance(s), 7 net(s), "), "{text}");
}

/// `--physics F` names another physics file, the library beside it; with a board.star it is a usage error.
#[test]
fn a_physics_file_named_elsewhere_is_read() {
    let p = Project::given("buck").with_parts().with_physics("buck.gate.physics.star");
    let other = p.dir.join("other.physics.star");
    std::fs::rename(p.physics(), &other).unwrap();
    let (code, doc) = p.json(&["check"], &["--physics", other.to_str().unwrap()]);
    assert_eq!(code, 0, "{:#?}", doc["facts"]);
    assert_eq!(doc["physics"], other.display().to_string());
    let (code, doc) = p.json(&["check"], &[]);
    assert_eq!(code, 1);
    assert_eq!(codes(&doc, "error"), ["load.read"], "{:#?}", doc["facts"]);
    let board = root().join("examples/blinky/blinky.star");
    let (code, out, err) = p.run(&["check", board.to_str().unwrap(), "--physics", other.to_str().unwrap()]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("is a board.star file"), "{err}");
}

/// With no kicad-cli there is no circuit: `sch.no_kicad` (E) on each command that reads it.
#[test]
fn no_kicad_is_an_error() {
    let p = Project::given("buck");
    for command in [&["check"][..], &["spec", "init"], &["spec", "record"]] {
        if command == ["spec", "record"] {
            std::fs::write(p.physics(), "").unwrap();
        }
        let dir = p.dir.display().to_string();
        let mut args: Vec<&str> = command.to_vec();
        args.extend([dir.as_str(), "--json"]);
        let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(&args).env("PCBC_KICAD_CLI", "/nonexistent/kicad-cli").output().unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!((out.status.code(), codes(&doc, "error")), (Some(1), vec!["sch.no_kicad".to_string()]), "{command:?}: {doc:#}");
    }
}

/// `pcbc lang` describes the physics file's table beside board.star's (§32.10): its statements, and where GAP stands.
#[test]
fn lang_describes_the_physics_table() {
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(["lang", "--json"]).output().unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let names: Vec<&str> = doc["physics"]["statements"].as_array().unwrap().iter().map(|s| s["statement"].as_str().unwrap()).collect();
    for s in ["Ground", "Rail", "Net", "Board", "Bridge", "Netlist", "Component"] {
        assert!(names.contains(&s), "{s}: {names:?}");
    }
    assert!(!names.contains(&"Place") && !names.contains(&"NetReq"), "{names:?}");
    assert!(doc["physics"]["gap"].as_array().unwrap().contains(&serde_json::json!({ "statement": "Rail", "field": "tol_pct" })));
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).arg("lang").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("the physics file (<stem>.physics.star") && text.contains("stands only in: Rail.nominal, Rail.tol_pct, Net.kind"), "{text}");
}

/// The slow tier: on the pinned kicad-cli, `given/buck` inits and checks as with the recorded export, but for what
/// KiCad says on exporting it (`sch.kicad_said`, a warning).
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn a_boardless_project_inits_and_checks_on_the_pinned_kicad() {
    let cli = pcbc_ext::KicadCli::find_pinned().unwrap_or_else(|f| panic!("{}: {}", f.code, f.message));
    let p = Project::given("buck").with_parts();
    let run = |args: &[&str]| {
        let mut all: Vec<&str> = args.to_vec();
        let dir = p.dir.display().to_string();
        all.extend([dir.as_str(), "--json"]);
        let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(&all).env("PCBC_KICAD_CLI", &cli.path).output().unwrap();
        (out.status.code(), serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap())
    };
    let (code, init) = run(&["spec", "init"]);
    assert_eq!(code, Some(0), "{init:#}");
    assert_eq!(codes(&init, "warning"), ["sch.kicad_said"]);
    let (code, check) = run(&["check"]);
    assert_eq!(code, Some(1));
    assert_eq!(codes(&check, "error"), vec!["spec.gap"; 8]);
    assert_eq!((check["circuit"]["record"].as_str(), check["circuit"]["cached"].as_bool()), (Some("equal"), Some(true)));
}

/// `pcbc compile <project> --write-rules` (§32.9, §34.5) writes pcbc's block last in the project's `.kicad_dru` (the
/// canary first, every byte of the arm's own rules kept above it), its namespace into the `.kicad_pro`, each write
/// listed, and `limits.md` under `.pcbc/compile/` (its banner, every requirement with its numbers and source), keeping
/// the files it replaced; a fast verify of the project then finds no drift, lists the arm's rules as the owner's, and
/// writes its record (`pcbc.verify/2`) into the project under the lock. A second compile writes neither project file.
/// Its JSON is `pcbc.compile/2`, the circuit as the record names it.
#[test]
fn compile_writes_rules_that_leave_no_drift() {
    let p = Project::arm("buck", "kicad-r2").with_parts().with_physics("buck.gate-h2h.physics.star");
    let drift = |d: &serde_json::Value| {
        d["facts"].as_array().unwrap().iter().filter(|f| matches!(f["code"].as_str(), Some("arbiter.rules_differ") | Some("arbiter.setting_differs"))).count()
    };
    let own = std::fs::read_to_string(p.dir.join("buck.kicad_dru")).unwrap();
    let (_, before) = p.json(&["verify"], &["--fast"]);
    assert!(drift(&before) > 0, "{before:#}");
    let (_, out) = p.json(&["compile"], &["--write-rules"]);
    assert_eq!(out["schema"], "pcbc.compile/2");
    assert_eq!(out["circuit"]["record"], "changed", "buck kicad-r2's connectors' Value differs from the h2h record");
    assert_eq!(out["written"].as_array().unwrap().len(), 3, "{out:#}");
    assert_eq!(out["block"]["was"], "absent");
    assert!(!out["project_writes"].as_array().unwrap().is_empty());
    let limits = std::fs::read_to_string(p.dir.join(".pcbc/compile/limits.md")).unwrap();
    assert!(limits.starts_with("<!-- BUILD OUTPUT: written by `pcbc compile --write-rules` from the physics file"), "{limits}");
    assert!(limits.contains("| Net(SW) |") && limits.contains("span_mm = 6 mm") && limits.contains("SPEC-buck item 5"), "{limits}");
    let dru = std::fs::read_to_string(p.dir.join("buck.kicad_dru")).unwrap();
    let begin = dru.find(pcbc_verify::rules::BEGIN).unwrap();
    assert_eq!(&dru[..begin], format!("{own}{}", if own.ends_with('\n') { "" } else { "\n" }), "the arm's own rules kept byte for byte");
    assert!(dru[begin..].lines().nth(1).unwrap().starts_with("(rule \"pcbc canary: KiCad checks "), "{dru}");
    assert!(dru.ends_with("# pcbc end\n"));
    assert_eq!(out["canary"].as_str().unwrap(), pcbc_verify::rules::rules_of(&dru[begin..]).unwrap()[0].0);
    assert_eq!(std::fs::read_to_string(p.dir.join(".pcbc/rules.last")).unwrap().trim(), out["block"]["sha"].as_str().unwrap());
    assert!(p.dir.join(".pcbc/compile/prev/buck.kicad_dru").exists() && p.dir.join(".pcbc/compile/prev/buck.kicad_pro").exists());
    let (code, after) = p.json(&["verify"], &["--fast"]);
    assert_eq!(drift(&after), 0, "{:#?}", after["facts"]);
    assert!(!after["rules_outside"].as_array().unwrap().is_empty(), "the arm's own rules are listed as the owner's");
    assert_eq!(code, if after["ok"] == true { 0 } else { 1 });
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(p.dir.join(".pcbc/verify/fast.json")).unwrap()).unwrap();
    assert_eq!(record["schema"], "pcbc.verify/2");
    assert_eq!(record["physics"], "buck.physics.star");
    assert_eq!(record["stamp"], after["stamp"]);
    let lens = std::fs::read_to_string(p.dir.join(".pcbc/verify/board.lines")).unwrap();
    assert!(lens.starts_with("# board.lines - the review lens of buck.kicad_pcb") && lens.lines().any(|l| l.starts_with("Footprint(\"U1\"")), "{lens}");
    let (_, again) = p.json(&["compile"], &["--write-rules"]);
    assert_eq!((again["block"]["was"].as_str(), again["project_writes"].as_array().map(Vec::len)), (Some("intact"), Some(0)));
    assert_eq!(again["written"].as_array().unwrap().len(), 1, "limits.md alone: {again:#}");
}

/// A project that is not there is `project.missing`, and the run is not ok; compile says so too.
#[test]
fn verify_without_a_project_is_a_fact() {
    let p = Project::given("buck");
    for command in ["verify", "compile"] {
        let (code, out, _) = p.run(&[command, "/nonexistent/x.kicad_pro", "--json"]);
        assert_eq!(code, 1, "{command}");
        let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(doc["facts"].as_array().unwrap().iter().any(|f| f["code"] == "project.missing"), "{command}: {doc:#}");
    }
}

/// `pcbc verify` takes the project and its physics file (§32.10): `<stem>.physics.star` beside the project file, or
/// `--physics`; on a project with no board it says so (`project.missing`) after the physics file and the circuit
/// load, so the record names both.
#[test]
fn verify_takes_the_project_and_its_physics_file() {
    let p = Project::given("buck").with_parts().with_physics("buck.gate.physics.star");
    let (code, doc) = p.json(&["verify"], &["--fast"]);
    assert_eq!(code, 1);
    assert_eq!((doc["schema"].as_str(), doc["physics"].as_str()), (Some("pcbc.verify/2"), Some("buck.physics.star")));
    assert_eq!(doc["circuit"]["record"], "equal");
    assert_eq!(doc["circuit"]["parts"], 13);
    let codes: Vec<&str> = doc["facts"].as_array().unwrap().iter().filter(|f| f["severity"] == "error").map(|f| f["code"].as_str().unwrap()).collect();
    assert_eq!(codes, ["project.missing"], "{doc:#}");
}

/// The project's `.kicad_pro` bytes.
fn pro_bytes(p: &Project) -> Vec<u8> {
    std::fs::read(p.dir.join(format!("{}.kicad_pro", p.stem))).unwrap()
}

/// Acceptance R 6: with `~buck.kicad_pro.lck` held by another process (this test's, while the `pcbc` process runs), and
/// again with only the board's lock held, `compile --write-rules` leaves the `.kicad_pro` byte-equal, says
/// `project.open_in_kicad` (W) naming the lock and the writes it did not make, and still writes the `.kicad_dru` block
/// (KiCad reads it again at each DRC). A lock file no process holds (left by a crash) changes nothing: the project file
/// is written, with no warning. The project's minimum clearance is set to 0 first, so the write held back would have
/// raised it: the block, and so the canary's count, are the same either way, since the block states the fab's copper
/// floor as rules of its own (a rule of the owner's replaces the board minimum, §34.5).
#[test]
fn an_open_projects_settings_are_left_alone() {
    let p = Project::arm("buck", "kicad-r2").with_parts().with_physics("buck.gate-h2h.physics.star");
    let pro_path = p.dir.join("buck.kicad_pro");
    let mut pro: serde_json::Value = serde_json::from_slice(&std::fs::read(&pro_path).unwrap()).unwrap();
    pro["board"]["design_settings"]["rules"]["min_clearance"] = serde_json::json!(0.0);
    std::fs::write(&pro_path, serde_json::to_string_pretty(&pro).unwrap()).unwrap();
    let before = pro_bytes(&p);
    let mut blocks = Vec::new();
    for lock in ["~buck.kicad_pro.lck", "~buck.kicad_pcb.lck"] {
        let path = p.dir.join(lock);
        std::fs::write(&path, b"").unwrap();
        let held = std::fs::File::open(&path).unwrap();
        held.lock().unwrap();
        let (_, out) = p.json(&["compile"], &["--write-rules"]);
        assert_eq!(pro_bytes(&p), before, "{lock}");
        let open = messages(&out, "project.open_in_kicad");
        assert_eq!(open.len(), 1, "{lock}: {out:#}");
        assert!(open[0].contains(lock) && open[0].contains("/net_settings/classes[pcbc:SW]"), "{}", open[0]);
        assert!(codes(&out, "warning").contains(&"project.open_in_kicad".to_string()));
        assert!(std::fs::read_to_string(p.dir.join("buck.kicad_dru")).unwrap().contains("# pcbc begin "), "{lock}: the block is written");
        assert!(open[0].contains("/board/design_settings/rules/min_clearance"), "{}", open[0]);
        blocks.push(block_of(&std::fs::read_to_string(p.dir.join("buck.kicad_dru")).unwrap()));
        held.unlock().unwrap();
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::write(p.dir.join("~buck.kicad_pro.lck"), b"").unwrap();
    let (_, out) = p.json(&["compile"], &["--write-rules"]);
    assert!(messages(&out, "project.open_in_kicad").is_empty(), "{out:#}");
    assert_ne!(pro_bytes(&p), before);
    assert!(!out["project_writes"].as_array().unwrap().is_empty());
    let written = block_of(&std::fs::read_to_string(p.dir.join("buck.kicad_dru")).unwrap());
    assert!(blocks.iter().all(|b| *b == written), "the block does not hang on the .kicad_pro write");
    assert!(written.contains("pcbc fab h2h_2026_11 copper to copper: clearance>=0.127mm") && out["canary"].as_str().unwrap().contains("checks 1 of 10"), "{written}");
}

/// A record of the last write compile cannot read (here a directory where the file stands) is `load.read` (E), and no
/// rules are written: without it a block written back over the last write cannot be told.
#[test]
fn an_unreadable_record_of_the_last_write_is_a_fact() {
    let p = Project::arm("buck", "kicad-r2").with_parts().with_physics("buck.gate-h2h.physics.star");
    std::fs::create_dir_all(p.dir.join(".pcbc/rules.last")).unwrap();
    let before = std::fs::read(p.dir.join("buck.kicad_dru")).ok();
    let (code, out) = p.json(&["compile"], &["--write-rules"]);
    let read = messages(&out, "load.read");
    assert_eq!((code, read.len()), (1, 1), "{out:#}");
    assert!(read[0].contains("rules.last"), "{}", read[0]);
    assert_eq!(std::fs::read(p.dir.join("buck.kicad_dru")).ok(), before);
}

/// The block between its delimiters, from a rules file.
fn block_of(dru: &str) -> String {
    let at = dru.find(pcbc_verify::rules::BEGIN).unwrap();
    dru[at..].to_string()
}

/// Acceptance R 9: rules the owner adds outside the block, before it and after it, survive compile byte-equal (the
/// block moves last again); a block written back over a later one (as a Board Setup OK writes the text it read), and a
/// hand edit inside the block, each give `rules.block_changed` (W) and are written again; a block compile wrote last
/// gives none.
#[test]
fn rules_outside_the_block_survive_and_a_changed_block_is_rewritten() {
    let p = Project::arm("buck", "kicad-r2").with_parts().with_physics("buck.gate-h2h.physics.star");
    let dru = p.dir.join("buck.kicad_dru");
    p.json(&["compile"], &["--write-rules"]);
    let first = std::fs::read_to_string(&dru).unwrap();
    let mine_before = "(rule \"owner before\"\n\t(constraint clearance (min 0.3mm))\n\t(condition \"A.NetName == 'FB'\"))\n";
    let mine_after = "# the owner's own\n(rule \"owner after\"\n\t(constraint track_width (min 0.2mm)))\n";
    let old_block = block_of(&first);
    let owner = &first[..first.len() - old_block.len()];
    std::fs::write(&dru, format!("{owner}{mine_before}{old_block}{mine_after}")).unwrap();
    let (_, out) = p.json(&["compile"], &["--write-rules"]);
    assert!(messages(&out, "rules.block_changed").is_empty(), "{out:#}");
    // His bytes kept, the block last, and compiled again: his rule on FB asks more than the physics, so the block
    // restates it after each rule that would lower it.
    let now = std::fs::read_to_string(&dru).unwrap();
    let block = block_of(&now);
    assert_eq!(now, format!("{owner}{mine_before}{mine_after}{block}"));
    assert!(block.contains("in the owner's rule owner before: clearance>=0.3mm") && !old_block.contains("owner before"), "{block}");
    assert_eq!(out["rules_outside"].as_array().unwrap().iter().filter(|n| n.as_str().unwrap().starts_with("owner ")).count(), 2);
    // A later block (the physics file changed: its closure, so the canary), then the older one written back.
    let physics = std::fs::read_to_string(p.physics()).unwrap();
    std::fs::write(p.physics(), format!("{physics}\n# a later edit\n")).unwrap();
    let (_, out) = p.json(&["compile"], &["--write-rules"]);
    assert!(messages(&out, "rules.block_changed").is_empty());
    let later = std::fs::read_to_string(&dru).unwrap();
    assert_ne!(block_of(&later), block, "the closure moved the canary");
    std::fs::write(&dru, later.replace(&block_of(&later), &block)).unwrap();
    let (_, out) = p.json(&["compile"], &["--write-rules"]);
    let changed = messages(&out, "rules.block_changed");
    assert_eq!(changed.len(), 1, "{out:#}");
    assert!(changed[0].contains("compile last wrote block"), "{}", changed[0]);
    assert_eq!(std::fs::read_to_string(&dru).unwrap(), later, "written again, every outside byte kept");
    // A hand edit inside the block.
    let b = block_of(&later);
    let hand = b.replacen("edge_clearance (min 0.3mm)", "edge_clearance (min 0.2mm)", 1);
    assert_ne!(hand, b);
    std::fs::write(&dru, later.replace(&b, &hand)).unwrap();
    let (_, out) = p.json(&["compile"], &["--write-rules"]);
    let changed = messages(&out, "rules.block_changed");
    assert_eq!(changed.len(), 1, "{out:#}");
    assert!(changed[0].contains("an edit inside the block"), "{}", changed[0]);
    assert_eq!(std::fs::read_to_string(&dru).unwrap(), later);
    // The block's end line deleted and a rule of his after it: where the block ends is not known, so the file is left
    // as it is (`rules.block_open`, E) and the record of the last write stays.
    let open = format!("{}(rule \"owner last\"\n\t(constraint clearance (min 0.4mm)))\n", later.replace(pcbc_verify::rules::END, "# not the end"));
    std::fs::write(&dru, &open).unwrap();
    let last = std::fs::read_to_string(p.dir.join(".pcbc/rules.last")).unwrap();
    let (code, out) = p.json(&["compile"], &["--write-rules"]);
    assert_eq!((code, messages(&out, "rules.block_open").len()), (1, 1), "{out:#}");
    assert_eq!(std::fs::read_to_string(&dru).unwrap(), open, "every byte kept");
    assert_eq!(std::fs::read_to_string(p.dir.join(".pcbc/rules.last")).unwrap(), last);
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Acceptance R 12: on a project in a git repository, fast verify, check, compile and `compile --write-rules` leave
/// `git status --porcelain` empty but for the two project files the owner asked compile to write: everything pcbc
/// keeps (the circuit's cache, the records, `rules.last`, `limits.md`) is under `.pcbc/`, which ignores itself.
#[test]
fn pcbc_leaves_git_status_clean_but_for_what_it_was_asked_to_write() {
    let p = Project::arm("buck", "kicad-r2").with_parts().with_physics("buck.gate-h2h.physics.star");
    git(&p.dir, &["init", "-q"]);
    git(&p.dir, &["add", "-A"]);
    git(&p.dir, &["commit", "-q", "-m", "the owner's project"]);
    p.json(&["verify"], &["--fast"]);
    p.json(&["check"], &[]);
    p.json(&["compile"], &[]);
    assert_eq!(git(&p.dir, &["status", "--porcelain"]), "");
    assert!(p.dir.join(".pcbc/circuit.net").exists() && p.dir.join(".pcbc/verify/fast.json").exists());
    assert_eq!(std::fs::read_to_string(p.dir.join(".pcbc/.gitignore")).unwrap(), "*\n");
    p.json(&["compile"], &["--write-rules"]);
    assert_eq!(git(&p.dir, &["status", "--porcelain"]), " M buck.kicad_dru\n M buck.kicad_pro\n");
    assert!(p.dir.join(".pcbc/rules.last").exists() && p.dir.join(".pcbc/compile/limits.md").exists());
}

/// Acceptance R 7: full verify with a kicad-cli that reports another version than the pin is `arbiter.no_kicad`
/// carrying `ext.unpinned`'s message, and the arbiter's verdicts are not checked.
#[test]
fn an_unpinned_kicad_is_no_arbiter() {
    let p = Project::arm("buck", "kicad-r2").with_parts().with_physics("buck.gate-h2h.physics.star");
    let script = std::fs::read_to_string(p.tools.join("MacOS/kicad-cli")).unwrap();
    let script = script.replacen("#!/bin/sh\n", "#!/bin/sh\nif [ \"$1\" = version ]; then echo 'Application: kicad-cli'; echo 'Version: 10.0.6, release build'; exit 0; fi\n", 1);
    std::fs::write(p.tools.join("MacOS/kicad-cli"), script).unwrap();
    let (code, out) = p.json(&["verify"], &[]);
    assert_eq!(code, 1);
    let m = messages(&out, "arbiter.no_kicad");
    assert_eq!(m.len(), 1, "{out:#}");
    assert!(m[0].contains("kicad-cli is 10.0.6, and pcbc is pinned to KiCad 10.99.0-6353-g0ef63a79e8"), "{}", m[0]);
    assert!(out["arbiter"]["not_checked"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("arbiter.no_kicad")), "{:#}", out["arbiter"]);
}

//! The circuit read through KiCad's export and its cache (docs/rust-architecture.md §32.6, §32.17). The fast tests run a
//! stand-in kicad-cli, a shell script that writes a recorded export and counts its calls, so what the cache does is
//! measured by the calls KiCad gets; the slow tier runs the pinned kicad-cli itself.

use pcbc_ext::circuit::{self, CACHE};
use pcbc_ext::{project, KicadCli, Workspace, PINNED_KICAD};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/circuit")
}

/// A copy of a fixture project (its project file and sheets) in a fresh workspace: the cache is written beside the
/// project, never into the fixtures.
fn copy(name: &str) -> Workspace {
    let ws = Workspace::new("circuit-test").unwrap();
    for e in std::fs::read_dir(fixtures().join(name)).unwrap().flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        if f.ends_with(".kicad_sch") || f.ends_with(".kicad_pro") {
            ws.write(&f, &std::fs::read(e.path()).unwrap()).unwrap();
        }
    }
    ws
}

/// A stand-in kicad-cli at `tools/MacOS/kicad-cli`, where KiCad's bundle has it: it writes `answer` where `-o` says,
/// says `said` on stderr, exits `exit`, and appends a line to `tools/calls` for each call.
fn stand_in(tools: &Workspace, answer: &Path, said: &str, exit: i32) -> KicadCli {
    let calls = tools.path().join("calls");
    let body = format!(
        "#!/bin/sh\necho call >> '{}'\nwhile [ $# -gt 0 ]; do if [ \"$1\" = -o ]; then out=$2; fi; shift; done\ncat '{}' > \"$out\"\necho '{said}' >&2\nexit {exit}\n",
        calls.display(),
        answer.display()
    );
    tools.write("MacOS/kicad-cli", body.as_bytes()).unwrap();
    let p = tools.path().join("MacOS/kicad-cli");
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    KicadCli { path: p, timeout: Duration::from_secs(20) }
}

fn calls(tools: &Workspace) -> usize {
    std::fs::read_to_string(tools.path().join("calls")).map_or(0, |s| s.lines().count())
}

fn edit(ws: &Workspace, name: &str) {
    let p = ws.path().join(name);
    let mut b = std::fs::read(&p).unwrap();
    b.push(b'\n');
    std::fs::write(&p, b).unwrap();
}

/// A stale circuit cannot be read: the first read exports and caches, the second reads the cache with no call to
/// KiCad, and a one-byte change to the root sheet, the sub-sheet or the project file, or another kicad-cli, exports
/// again. A board edit does not.
#[test]
fn a_change_to_any_file_the_export_reads_exports_again() {
    let ws = copy("hier_two_instances");
    let tools = Workspace::new("kicad-stand-in").unwrap();
    let answer = fixtures().join("hier_two_instances/kicad.net");
    let read = |cli: &KicadCli| {
        let (p, facts) = project::read(ws.path()).unwrap_or_else(|f| panic!("{f:?}"));
        assert!(facts.is_empty(), "{facts:?}");
        circuit::read(&p, cli).unwrap_or_else(|f| panic!("{f:?}"))
    };
    let cli = stand_in(&tools, &answer, "", 0);
    let first = read(&cli);
    assert_eq!((first.cached, calls(&tools)), (false, 1));
    assert!(ws.path().join(CACHE).is_file());
    let second = read(&cli);
    assert_eq!((second.cached, calls(&tools)), (true, 1));
    assert_eq!(second.circuit, first.circuit);
    for (n, file) in ["fx.kicad_sch", "sub.kicad_sch", "fx.kicad_pro"].into_iter().enumerate() {
        edit(&ws, file);
        assert_eq!((read(&cli).cached, calls(&tools)), (false, n + 2), "{file}");
        assert_eq!((read(&cli).cached, calls(&tools)), (true, n + 2), "{file}, read again");
    }
    ws.write("fx.kicad_pcb", b"(kicad_pcb (version 20260206) (generator \"pcbnew\"))").unwrap();
    assert_eq!((read(&cli).cached, calls(&tools)), (true, 4), "a board added");
    edit(&ws, "fx.kicad_pcb");
    assert_eq!((read(&cli).cached, calls(&tools)), (true, 4), "a board edited");
    let other = stand_in(&tools, &answer, "", 0);
    assert_eq!((read(&other).cached, calls(&tools)), (false, 5), "kicad-cli replaced");
}

/// KiCad is its launcher and Eeschema's kiface, which joins the pins: a kiface replaced beside an unchanged launcher
/// exports again.
#[test]
fn a_kiface_replaced_exports_again() {
    let ws = copy("alternate_pin_function");
    let tools = Workspace::new("kicad-stand-in").unwrap();
    tools.write("PlugIns/_eeschema.kiface", b"eeschema 1").unwrap();
    let cli = stand_in(&tools, &fixtures().join("alternate_pin_function/kicad.net"), "", 0);
    let read = || circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap().cached;
    assert_eq!((read(), read(), calls(&tools)), (false, true, 1));
    tools.write("PlugIns/_eeschema.kiface", b"eeschema 2").unwrap();
    assert_eq!((read(), read(), calls(&tools)), (false, true, 2));
}

/// The cache is held to its digest: an export edited in the cache file, its key line kept, is no cache, and the
/// circuit is KiCad's again. Here U1's Value `ALT` is made `ALX`.
#[test]
fn a_cache_edited_by_hand_is_exported_again() {
    let ws = copy("alternate_pin_function");
    let tools = Workspace::new("kicad-stand-in").unwrap();
    let cli = stand_in(&tools, &fixtures().join("alternate_pin_function/kicad.net"), "", 0);
    let read = || circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap();
    let first = read();
    assert_eq!(first.circuit.parts["U1"].value, "ALT");
    let file = ws.path().join(CACHE);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.matches("(value \"ALT\")").count(), 1);
    std::fs::write(&file, text.replace("(value \"ALT\")", "(value \"ALX\")")).unwrap();
    let again = read();
    assert_eq!((again.cached, calls(&tools)), (false, 2));
    assert_eq!(again.circuit, first.circuit);
}

/// What KiCad says on an export that succeeds is `sch.kicad_said`, on the export and on every read of its cache.
#[test]
fn what_kicad_says_on_a_good_export_is_a_fact() {
    let ws = copy("alternate_pin_function");
    let tools = Workspace::new("kicad-stand-in").unwrap();
    let cli = stand_in(&tools, &fixtures().join("alternate_pin_function/kicad.net"), "Warning: schematic has annotation errors", 0);
    let read = || circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap();
    for (cached, r) in [(false, read()), (true, read())] {
        assert_eq!(r.cached, cached);
        let f: Vec<(&str, bool, Vec<String>)> = r.circuit.facts.iter().map(|f| (f.code.as_str(), f.is_error(), f.items.clone())).collect();
        assert_eq!(f, [("sch.kicad_said", false, vec!["Warning: schematic has annotation errors".to_string()])]);
    }
    assert_eq!(calls(&tools), 1);
}

/// An export that fails is `sch.export_failed`, carrying what KiCad said, and nothing is cached.
#[test]
fn an_export_that_fails_is_a_fact_with_kicads_message() {
    let ws = copy("alternate_pin_function");
    let tools = Workspace::new("kicad-stand-in").unwrap();
    let cli = stand_in(&tools, Path::new("/dev/null"), "Error: the sheet fx.kicad_sch is damaged", 3);
    let f = circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap_err();
    assert_eq!(f.code, "sch.export_failed");
    assert!(f.message.contains("exit 3") && f.message.contains("the sheet fx.kicad_sch is damaged"), "{}", f.message);
    assert!(!ws.path().join(CACHE).exists());
}

/// An export by another KiCad is read, and carries `ext.unpinned`, a warning naming its version: here KiCad 10.0.6's
/// export of buck kicad-r1, under the stand-in.
#[test]
fn an_export_by_another_kicad_is_unpinned() {
    let ws = copy("alternate_pin_function");
    let tools = Workspace::new("kicad-stand-in").unwrap();
    let cli = stand_in(&tools, &fixtures().join("kicad-10.0.6/buck-kicad-r1.net"), "", 0);
    let c = circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap().circuit;
    assert_eq!(c.kicad, "10.0.6");
    let f: Vec<(&str, bool, Vec<String>)> = c.facts.iter().map(|f| (f.code.as_str(), f.is_error(), f.items.clone())).collect();
    assert_eq!(f, [("ext.unpinned", false, vec!["10.0.6".to_string()])]);
}

/// A project directory the cache cannot be written in still gives its circuit, with `sch.not_cached`: here `.pcbc` is
/// a file.
#[test]
fn a_circuit_that_cannot_be_cached_is_said_so() {
    let ws = copy("alternate_pin_function");
    ws.write(".pcbc", b"").unwrap();
    let tools = Workspace::new("kicad-stand-in").unwrap();
    let cli = stand_in(&tools, &fixtures().join("alternate_pin_function/kicad.net"), "", 0);
    let r = circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap();
    assert!(!r.cached);
    assert_eq!(r.circuit.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["sch.not_cached"]);
    assert_eq!(r.circuit.parts.len(), 3);
}

/// Every recording but KiCad 10.0.6's parser fixtures is the pinned KiCad's.
#[test]
fn the_recordings_are_the_pinned_kicads() {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(fixtures().join("corpus")).unwrap().flatten().map(|e| e.path()).collect();
    paths.extend(std::fs::read_dir(fixtures()).unwrap().flatten().map(|e| e.path().join("kicad.net")).filter(|p| p.is_file()));
    assert_eq!(paths.len(), 12 + 2 + 11, "the corpus's twelve projects and two given circuits, and the fixtures");
    for p in paths {
        let n = pcbc_kicad::netlist::read(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(n.kicad(), PINNED_KICAD, "{}", p.display());
    }
}

/// What the pinned KiCad says exporting a sheet it reads as not annotated, as `record.py` printed recording them: the
/// three fixtures that carry such a reference (`R?`, a duplicate, a unit drawn twice) and every corpus sheet, whose
/// references end in no number (the nightly's ERC: `Item not annotated: C_BOOT?` on buck kicad-r1, `C_3V3_HF?` on
/// c3_usb kicad-r1).
const ANNOTATION: &str = "Warning: schematic has annotation errors, please use the schematic editor to fix them";

/// The slow tier: the pinned kicad-cli's export of every fixture project and corpus project, read live with no cache,
/// equals its recording, but for `sch.kicad_said`, which is what KiCad said and no part of the export: `ANNOTATION`
/// on the three fixtures, the twelve corpus projects, the two given circuits and the two examples, nothing on the others. A
/// kicad-cli of another version is refused with its `ext.unpinned` fact.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn the_recordings_are_kicads_exports_today() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("{}: {}", f.code, f.message));
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11");
    let mut cases: Vec<(PathBuf, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(fixtures()).unwrap().flatten() {
        if e.path().join("kicad.net").is_file() {
            cases.push((e.path(), e.path().join("kicad.net")));
        }
    }
    for c in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
            cases.push((corpus.join(c).join(arm), fixtures().join(format!("corpus/{c}-{arm}.net"))));
        }
        cases.push((corpus.join("given").join(c), fixtures().join(format!("corpus/given-{c}.net"))));
        cases.push((Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(c), fixtures().join(format!("examples/{c}.net"))));
    }
    for (dir, rec) in cases {
        let ws = Workspace::new("circuit-live").unwrap();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let f = e.file_name().to_string_lossy().into_owned();
            if f.ends_with(".kicad_sch") || f.ends_with(".kicad_pro") {
                ws.write(&f, &std::fs::read(e.path()).unwrap()).unwrap();
            }
        }
        let mut live = circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap_or_else(|f| panic!("{}: {f:?}", dir.display()));
        assert!(!live.cached);
        let said: Vec<String> = live.circuit.facts.iter().filter(|f| f.code == "sch.kicad_said").flat_map(|f| f.items.clone()).collect();
        live.circuit.facts.retain(|f| f.code != "sch.kicad_said");
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let annotation = ["duplicate_reference", "unannotated", "unit_placed_twice"].contains(&name.as_str())
            || rec.parent().unwrap().ends_with("corpus")
            || rec.parent().unwrap().ends_with("examples");
        assert_eq!(said, if annotation { vec![ANNOTATION.to_string()] } else { vec![] }, "{}", dir.display());
        let recorded = pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&std::fs::read_to_string(&rec).unwrap()).unwrap());
        assert_eq!(live.circuit, recorded, "{}", dir.display());
    }
}

/// The slow tier: a project-local symbol library is no input of the circuit. KiCad's sheet embeds every symbol it
/// draws, and the export reads the drawing: `given/buck` exported with its `sym-lib-table` and `buck.kicad_sym` beside
/// it, and again with the library's EN pin renamed ENX, gives the circuit `circuit::read` gives with no library at all.
/// So the export runs on the project file and the sheets alone, and the cache's key holds those.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn a_project_library_is_no_input_of_the_circuit() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("{}: {}", f.code, f.message));
    let given = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11/given/buck");
    let file = |n: &str| std::fs::read(given.join(n)).unwrap();
    let (pro, sch, table, lib) = (file("buck.kicad_pro"), file("buck.kicad_sch"), file("sym-lib-table"), file("buck.kicad_sym"));
    let lib_text = String::from_utf8(lib.clone()).unwrap();
    assert_eq!(lib_text.matches("(name \"EN\"").count(), 1, "buck.kicad_sym names one pin EN");
    let renamed = lib_text.replace("(name \"EN\"", "(name \"ENX\"").into_bytes();
    let export = |library: &[u8]| {
        let files = vec![
            pcbc_ext::Input { name: "buck.kicad_pro", bytes: &pro },
            pcbc_ext::Input { name: "buck.kicad_sch", bytes: &sch },
            pcbc_ext::Input { name: "sym-lib-table", bytes: &table },
            pcbc_ext::Input { name: "buck.kicad_sym", bytes: library },
        ];
        let e = circuit::export(&cli, &pcbc_ext::SheetFiles { sheet: "buck.kicad_sch", files }).unwrap_or_else(|f| panic!("{f:?}"));
        pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&e.text).unwrap())
    };
    let ws = Workspace::new("circuit-library").unwrap();
    ws.write("buck.kicad_pro", &pro).unwrap();
    ws.write("buck.kicad_sch", &sch).unwrap();
    let mut alone = circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap().circuit;
    let said: Vec<(&str, Vec<String>)> = alone.facts.iter().map(|f| (f.code.as_str(), f.items.clone())).collect();
    assert_eq!(said, [("sch.kicad_said", vec![ANNOTATION.to_string()])], "the corpus's references, as on every corpus sheet");
    alone.facts.clear();
    assert_eq!(export(&lib), alone, "with the project library");
    assert_eq!(export(&renamed), alone, "with a pin of the project library renamed");
    assert_eq!(alone.parts["U1"].pins.iter().find(|p| p.number == "5").map(|p| p.name.as_str()), Some("EN"));
}

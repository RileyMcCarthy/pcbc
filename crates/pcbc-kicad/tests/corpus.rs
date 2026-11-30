//! The h2h-2026-11 corpus (§25.14.1): twelve model-edited KiCad projects, only their KiCad files and local libraries,
//! and the gate's two given circuits as projects with no board (`given/`, §32.11.2); each file pinned by its sha-256 in
//! `MANIFEST`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

fn files(dir: &Path, root: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, root, out);
        } else {
            out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
        }
    }
}

/// Every file is in the manifest with its sha-256, and the manifest names no file that is not there.
#[test]
fn the_corpus_is_its_manifest() {
    let root = corpus();
    let manifest: BTreeMap<String, String> = std::fs::read_to_string(root.join("MANIFEST"))
        .unwrap()
        .lines()
        .map(|l| {
            let (sha, path) = l.split_once("  ").unwrap();
            (path.to_string(), sha.to_string())
        })
        .collect();
    let mut found = Vec::new();
    files(&root, &root, &mut found);
    found.retain(|f| f != "MANIFEST");
    found.sort();
    assert_eq!(found, manifest.keys().cloned().collect::<Vec<_>>());
    for (path, sha) in &manifest {
        assert_eq!(&pcbc_model::sha256(&std::fs::read(root.join(path)).unwrap()), sha, "{path}");
    }
    // KiCad project files and local libraries (no fab output, no 3D model, no script); beside them the specs they
    // are judged against, with their proven parts, and the answers (§25.14.1).
    for f in &found {
        let name = f.rsplit('/').next().unwrap();
        let kicad = [".kicad_pcb", ".kicad_sch", ".kicad_pro", ".kicad_prl", ".kicad_dru", ".kicad_sym", ".kicad_mod"]
            .iter()
            .any(|ext| name.ends_with(ext))
            || name == "fp-lib-table"
            || name == "sym-lib-table";
        let spec = name.ends_with(".star") || name == "known.json" || name == "expected.verify.json";
        assert!(kicad || spec, "{f}");
    }
    let projects = found.iter().filter(|f| f.starts_with("buck/") || f.starts_with("c3_usb/")).filter(|f| !f.ends_with("expected.verify.json")).count();
    assert_eq!(projects, 117);
}

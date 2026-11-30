//! A judge test's circuit on the sheet path (docs/rust-architecture.md §32.17 M4): its parts as `components/` entries
//! (each a part.star, a symbol and a footprint), the circuit as KiCad's export states it
//! (`pcbc_kicad::circuit::testkit`), the requirements as physics-file text with the circuit's record appended as
//! `spec record` writes it; checked, compiled, and given the numbers the judge reads, as `pcbc verify` loads a project.

use crate::numbers::Numbers;
use pcbc_kicad::circuit::testkit::{Part, Sheet};
use pcbc_model::compiled::Compiled;
use pcbc_model::{Design, Verdict};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

/// One library entry: its directory under `components/`, its part.star text, its symbol and its footprint (both empty
/// for an entry that names the standard library's).
pub(crate) type Entry<'a> = (&'a str, &'a str, &'a str, &'a str);

/// A project checked and compiled, and the judge's numbers of it.
pub(crate) struct Loaded {
    pub(crate) design: Design,
    pub(crate) verdicts: Vec<Verdict>,
    pub(crate) numbers: Numbers,
}

/// The project of `entries`, the circuit of `parts` (each a Reference and the entry it binds, by name) and `nets`
/// (each a name and its pins, `REF.NUMBER`), and the physics file `physics`. The numbers take the physics file's
/// `Angles(extra=)`, as verify's do.
pub(crate) fn load(entries: &[Entry<'_>], parts: &[(&str, &str)], nets: &[(&str, &[&str])], physics: &str) -> Loaded {
    let dir = std::env::temp_dir().join(format!("pcbc-judge-sheet-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (at, part, symbol, footprint) in entries {
        for (name, text) in [("part.star", part), ("e.kicad_sym", symbol), ("e.kicad_mod", footprint)].into_iter().filter(|(_, t)| !t.is_empty()) {
            let path = dir.join("components").join(at).join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
    }
    let library = pcbc_lang::load_library(&dir);
    assert!(library.facts.iter().all(|f| !f.is_error()), "{:#?}", library.facts);
    let mut sheet = Sheet::new();
    for (reference, name) in parts {
        let e = library.parts.iter().find(|p| p.name == *name).unwrap_or_else(|| panic!("no entry {name}"));
        let mut p = Part::new(reference, e.symbol.as_ref().unwrap())
            .footprint(&format!("lib:{}", e.footprint.as_ref().unwrap().name))
            .mpn(&e.mpn)
            .value(e.value.as_deref().unwrap_or(&e.mpn));
        if let Some(l) = &e.lcsc {
            p = p.lcsc(l);
        }
        sheet = sheet.part(p);
    }
    for (name, pins) in nets {
        sheet = sheet.net(name, pins);
    }
    let circuit = sheet.build();
    let record = pcbc_check::record::text(&pcbc_check::record::of(&circuit));
    let path = dir.join("board.physics.star");
    std::fs::write(&path, format!("{physics}\n{record}")).unwrap();
    let loaded = pcbc_lang::load_physics(&path);
    let (design, report) = pcbc_check::check_project(&circuit, &loaded, &library);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!design.stopped, "{:#?}", report.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    let out = pcbc_compile::compile(&design, &report.verdicts, &report.unresolved);
    let (compiled, verdicts): (Option<Compiled>, Vec<Verdict>) = match out {
        Some(o) => (Some(o.compiled), o.verdicts),
        None => (None, report.verdicts),
    };
    let directions = loaded.angles.as_ref().map(|a| a.reduced()).unwrap_or_default();
    let numbers = Numbers::of(&design, compiled.as_ref(), &directions);
    Loaded { design, verdicts, numbers }
}

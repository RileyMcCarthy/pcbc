//! A KiCad project's files, as pcbc reads them (§25.9.1, §32.6.3): `<stem>.kicad_pro` and `.kicad_sch` (KiCad pairs a
//! project's files by stem), `.kicad_pcb` when the project has a board, every sub-sheet reached through its sheet file
//! (`Sheetfile`, KiCad 6's `Sheet file`) followed to closure, and `<stem>.kicad_dru` when present (read only to report
//! drift). The values are `pcbc_kicad::files`'s; this is the one walk of the filesystem that fills them. Nothing else is read: not `.kicad_prl`, the library
//! tables, `*.pretty`, `*.kicad_sym`, 3D models, `fab/` or backups. KiCad 10 sheets embed their symbols and boards
//! their footprints, so KiCad's DRC, ERC and parity need no library, and part parity replaces KiCad's library checks.
//!
//! Every file must lie inside the project's directory: a sheet path that leaves it, or a symlink whose target is
//! outside it, is `project.outside` and is not read.

pub use pcbc_kicad::files::{KicadProject, ProjectFile};

use pcbc_kicad::files::{sheet_file_of, under_project};
use pcbc_model::{sha256, Fact};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn missing(what: String) -> Fact {
    Fact::error("project.missing", what)
}

/// The project's directory, and its `.kicad_pro` when one was named. `at` is a directory or a `.kicad_pro`.
fn locate(at: &Path) -> Result<(PathBuf, String), Box<Fact>> {
    if at.extension().is_some_and(|e| e == "kicad_pro") {
        if !at.is_file() {
            return Err(Box::new(missing(format!("{} does not exist", at.display()))));
        }
        let dir = at.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let dir = if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir };
        let stem = at.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        return Ok((dir, stem));
    }
    if !at.is_dir() {
        return Err(Box::new(missing(format!("{} is neither a project directory nor a .kicad_pro", at.display()))));
    }
    let mut pros: Vec<String> = std::fs::read_dir(at)
        .map_err(|e| Box::new(missing(format!("{}: {e}", at.display()))))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".kicad_pro"))
        .collect();
    pros.sort();
    match pros.as_slice() {
        [] => Err(Box::new(missing(format!("{} holds no .kicad_pro", at.display())))),
        [one] => Ok((at.to_path_buf(), one.trim_end_matches(".kicad_pro").to_string())),
        many => Err(Box::new(Fact::error(
            "project.stem",
            format!("{} holds {} projects ({}): name one", at.display(), many.len(), many.join(", ")),
        ))),
    }
}

/// Read `name` (relative to `dir`, whose canonical path is `root`) when it is a file inside the project; else the fact
/// that it is not read: a name that resolves to nothing (a dangling symlink) or cannot be read is `project.missing`, a
/// name that resolves outside the project is `project.outside`.
fn read_inside(dir: &Path, root: &Path, name: &str) -> Result<ProjectFile, Box<Fact>> {
    let real = dir
        .join(name)
        .canonicalize()
        .map_err(|e| Box::new(missing(format!("{name} does not resolve to a file ({e}): it is not read")).items([name.to_string()])))?;
    if !real.starts_with(root) {
        return Err(Box::new(
            Fact::error(
                "project.outside",
                format!("{name} resolves to {}, outside the project's directory {}: it is not read", real.display(), root.display()),
            )
            .items([name.to_string()]),
        ));
    }
    let bytes = std::fs::read(&real).map_err(|e| Box::new(missing(format!("{name}: {e}")).items([name.to_string()])))?;
    Ok(ProjectFile { name: name.to_string(), sha: sha256(&bytes), bytes })
}

/// The sheet files a sheet names (`(sheet … (property "Sheetfile" "x.kicad_sch"))`), in file order; a sheet that does
/// not parse is `kicad.malformed`, and the sheets it names are not reached.
fn sheet_files(sheet: &ProjectFile) -> Result<Vec<String>, Box<Fact>> {
    let tree = pcbc_kicad::parse(&String::from_utf8_lossy(&sheet.bytes)).map_err(|e| {
        Box::new(
            Fact::error("kicad.malformed", format!("{} does not parse ({e}): the sheets it names are not read", sheet.name))
                .items([sheet.name.clone()]),
        )
    })?;
    Ok(tree
        .children("sheet")
        .filter_map(sheet_file_of)
        .map(str::to_string)
        .collect())
}

/// The project at `at` (a directory, or its `.kicad_pro`): its files and the facts about them. `Err` holds the facts
/// (at least one) when the project or its root sheet cannot be read, or its board is there and cannot be.
pub fn read(at: &Path) -> Result<(KicadProject, Vec<Fact>), Vec<Fact>> {
    let (dir, stem) = locate(at).map_err(|f| vec![*f])?;
    let root = dir.canonicalize().map_err(|e| vec![missing(format!("{}: {e}", dir.display()))])?;
    let names: BTreeSet<String> =
        std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let need = |ext: &str| -> Result<ProjectFile, Box<Fact>> {
        let name = format!("{stem}.{ext}");
        if names.contains(&name) {
            return read_inside(&dir, &root, &name);
        }
        let others: Vec<&String> = names.iter().filter(|n| n.ends_with(&format!(".{ext}"))).collect();
        Err(Box::new(if others.is_empty() {
            missing(format!("the project {stem}.kicad_pro has no {name}"))
        } else {
            Fact::error(
                "project.stem",
                format!(
                    "the project is {stem}.kicad_pro but its directory holds {}: KiCad pairs a project's files by stem, so it reads none of them",
                    others.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                ),
            )
            .items(others.iter().map(|s| s.to_string()))
        }))
    };
    let (pro, sch) = (need("kicad_pro"), need("kicad_sch"));
    // A project with no board at all reads without one; a board of another stem, or one that cannot be read, is a fact.
    let has = |ext: &str| names.iter().any(|n| n.ends_with(&format!(".{ext}")));
    let pcb = has("kicad_pcb").then(|| need("kicad_pcb")).transpose();
    let dru = names.contains(&format!("{stem}.kicad_dru")).then(|| need("kicad_dru"));
    let mut facts: Vec<Fact> = Vec::new();
    let dru = match dru {
        Some(Err(f)) => {
            facts.push(*f);
            None
        }
        Some(Ok(d)) => Some(d),
        None => None,
    };
    let (pro, pcb, sch) = match (pro, pcb, sch) {
        (Ok(pro), Ok(pcb), Ok(sch)) => (pro, pcb, sch),
        (pro, pcb, sch) => {
            facts.extend([pro.err(), pcb.err(), sch.err()].into_iter().flatten().map(|f| *f));
            return Err(facts);
        }
    };
    // The sub-sheets, to closure.
    let mut sheets: Vec<ProjectFile> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([sch.name.clone()]);
    let mut queue: std::collections::VecDeque<(String, String)> = std::collections::VecDeque::new();
    let reach = |sheet: &ProjectFile, queue: &mut std::collections::VecDeque<(String, String)>, facts: &mut Vec<Fact>| match sheet_files(sheet) {
        Ok(named) => queue.extend(named.into_iter().map(|w| (sheet.name.clone(), w))),
        Err(f) => facts.push(*f),
    };
    reach(&sch, &mut queue, &mut facts);
    while let Some((from, written)) = queue.pop_front() {
        let Some(name) = under_project(&from, &written) else {
            facts.push(
                Fact::error("project.outside", format!("{from} names the sheet {written:?}, outside the project's directory: it is not read"))
                    .items([written.clone()]),
            );
            continue;
        };
        if !seen.insert(name.clone()) {
            continue;
        }
        if !dir.join(&name).exists() {
            facts.push(
                Fact::error("project.sheet_missing", format!("{from} names the sheet {written:?}, which does not exist")).items([name.clone()]),
            );
            continue;
        }
        match read_inside(&dir, &root, &name) {
            Ok(f) => {
                reach(&f, &mut queue, &mut facts);
                sheets.push(f);
            }
            Err(f) => facts.push(*f),
        }
    }
    Ok((KicadProject { dir, stem, pro, pcb, sch, sheets, dru }, facts))
}

/// The KiCad locks held on the project's files, by name: KiCad holds `~<stem>.kicad_pro.lck` while any window has the
/// project loaded, `~<stem>.kicad_pcb.lck` while the board editor has the board open, `~<stem>.kicad_sch.lck` while the
/// schematic editor has the root sheet open (§34.2). On the pin a lock is an `flock` on that file, not the file's
/// existence: the kernel drops it when KiCad exits or crashes, so a file left by a crash holds no lock. Each is probed
/// as KiCad's `LOCKFILE::Inspect` probes it: opened when it exists, `try_lock` without waiting, and released at once.
pub fn kicad_locks(dir: &Path, stem: &str) -> Vec<String> {
    ["kicad_pro", "kicad_pcb", "kicad_sch"]
        .iter()
        .map(|ext| format!("~{stem}.{ext}.lck"))
        .filter(|name| std::fs::File::open(dir.join(name)).is_ok_and(|f| held(f.try_lock().map(|()| f))))
        .collect()
}

/// Whether a lock file that exists is held, from the probe's `try_lock`: held by another when it would block; free when
/// the probe took it (and released at once). Where the filesystem takes no lock at all, KiCad decides by exclusive
/// creation (`LOCKFILE`: "Exclusive creation decides only where the filesystem cannot lock at all"), so there the
/// file's existence is the lock.
fn held(probe: Result<std::fs::File, std::fs::TryLockError>) -> bool {
    match probe {
        Ok(f) => {
            let _ = f.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock | std::fs::TryLockError::Error(_)) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Workspace;

    const SHEET: &str = "(kicad_sch (version 20250114) (generator \"eeschema\"))\n";

    fn sheet_naming(files: &[&str]) -> String {
        let mut s = String::from("(kicad_sch (version 20250114) (generator \"eeschema\")\n");
        for f in files {
            s.push_str(&format!("  (sheet (at 0 0) (property \"Sheetname\" \"s\") (property \"Sheetfile\" \"{f}\"))\n"));
        }
        s.push_str(")\n");
        s
    }

    fn project(ws: &Workspace, root_sheet: &str) {
        ws.write("p.kicad_pro", b"{}\n").unwrap();
        ws.write("p.kicad_pcb", b"(kicad_pcb (version 20260206))\n").unwrap();
        ws.write("p.kicad_sch", root_sheet.as_bytes()).unwrap();
    }

    #[test]
    fn a_project_reads_its_sheets_to_closure() {
        let ws = Workspace::new("proj").unwrap();
        project(&ws, &sheet_naming(&["a.kicad_sch", "sub/b.kicad_sch"]));
        ws.write("a.kicad_sch", sheet_naming(&["sub/b.kicad_sch", "p.kicad_sch"]).as_bytes()).unwrap();
        ws.write("sub/b.kicad_sch", sheet_naming(&["c.kicad_sch"]).as_bytes()).unwrap();
        ws.write("sub/c.kicad_sch", SHEET.as_bytes()).unwrap();
        ws.write("p.kicad_dru", b"(version 1)\n").unwrap();
        let (p, facts) = read(ws.path()).unwrap();
        assert!(facts.is_empty(), "{facts:#?}");
        assert_eq!(p.stem, "p");
        let names: Vec<&str> = p.sheets.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a.kicad_sch", "sub/b.kicad_sch", "sub/c.kicad_sch"]);
        assert_eq!(
            p.reads().keys().cloned().collect::<Vec<_>>(),
            [
                "project/a.kicad_sch",
                "project/p.kicad_dru",
                "project/p.kicad_pcb",
                "project/p.kicad_pro",
                "project/p.kicad_sch",
                "project/sub/b.kicad_sch",
                "project/sub/c.kicad_sch"
            ]
        );
        assert_eq!(p.reads()["project/sub/c.kicad_sch"], sha256(SHEET.as_bytes()));
        // Named by its .kicad_pro, the same project.
        let (q, _) = read(&ws.path().join("p.kicad_pro")).unwrap();
        assert_eq!(q.reads(), p.reads());
        // A sheet that is named and absent.
        ws.write("sub/b.kicad_sch", sheet_naming(&["gone.kicad_sch"]).as_bytes()).unwrap();
        let (_, facts) = read(ws.path()).unwrap();
        assert_eq!(facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["project.sheet_missing"]);
        assert_eq!(facts[0].items, ["sub/gone.kicad_sch"]);
    }

    #[test]
    fn a_sheet_outside_the_project_is_refused() {
        let outer = Workspace::new("proj-outer").unwrap();
        outer.write("secret.kicad_sch", SHEET.as_bytes()).unwrap();
        outer.write("in/p.kicad_pro", b"{}\n").unwrap();
        outer.write("in/p.kicad_pcb", b"(kicad_pcb)\n").unwrap();
        outer.write("in/p.kicad_sch", sheet_naming(&["../secret.kicad_sch", "/etc/x.kicad_sch"]).as_bytes()).unwrap();
        let (p, facts) = read(&outer.path().join("in")).unwrap();
        assert!(p.sheets.is_empty());
        assert_eq!(facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["project.outside", "project.outside"]);
    }

    #[test]
    fn a_symlink_out_of_the_project_is_refused() {
        let outer = Workspace::new("proj-link").unwrap();
        outer.write("elsewhere/real.kicad_sch", SHEET.as_bytes()).unwrap();
        outer.write("in/p.kicad_pro", b"{}\n").unwrap();
        outer.write("in/p.kicad_pcb", b"(kicad_pcb)\n").unwrap();
        outer.write("in/p.kicad_sch", sheet_naming(&["link.kicad_sch"]).as_bytes()).unwrap();
        std::os::unix::fs::symlink(outer.path().join("elsewhere/real.kicad_sch"), outer.path().join("in/link.kicad_sch")).unwrap();
        let (p, facts) = read(&outer.path().join("in")).unwrap();
        assert!(p.sheets.is_empty());
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].code, "project.outside");
        assert_eq!(facts[0].items, ["link.kicad_sch"]);
        // The board itself, a symlink out: the project cannot be read.
        std::fs::remove_file(outer.path().join("in/p.kicad_pcb")).unwrap();
        std::os::unix::fs::symlink(outer.path().join("elsewhere/real.kicad_sch"), outer.path().join("in/p.kicad_pcb")).unwrap();
        let facts = read(&outer.path().join("in")).err().unwrap();
        assert!(facts.iter().any(|f| f.code == "project.outside"), "{facts:#?}");
    }

    /// A board or root sheet that is a dangling symlink cannot be read, and that is a fact: the project is not read,
    /// never read as empty. A dangling sub-sheet is a missing sheet.
    #[test]
    fn a_dangling_symlink_is_a_fact_never_an_empty_project() {
        for name in ["p.kicad_pcb", "p.kicad_sch", "p.kicad_pro"] {
            let ws = Workspace::new("proj-dangling").unwrap();
            project(&ws, SHEET);
            std::fs::remove_file(ws.path().join(name)).unwrap();
            std::os::unix::fs::symlink(ws.path().join("gone"), ws.path().join(name)).unwrap();
            let facts = read(ws.path()).err().unwrap_or_else(|| panic!("{name}: read"));
            assert_eq!(facts.iter().map(|f| (f.code.as_str(), f.items.clone())).collect::<Vec<_>>(), [("project.missing", vec![name.to_string()])], "{name}");
        }
        let ws = Workspace::new("proj-dangling-sheet").unwrap();
        project(&ws, &sheet_naming(&["a.kicad_sch"]));
        std::os::unix::fs::symlink(ws.path().join("gone"), ws.path().join("a.kicad_sch")).unwrap();
        let (_, facts) = read(ws.path()).unwrap();
        assert_eq!(facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["project.sheet_missing"]);
        // A rules file that is a dangling symlink: the project reads, and the rules file is a fact.
        let ws = Workspace::new("proj-dangling-dru").unwrap();
        project(&ws, SHEET);
        std::os::unix::fs::symlink(ws.path().join("gone"), ws.path().join("p.kicad_dru")).unwrap();
        let (p, facts) = read(ws.path()).unwrap();
        assert!(p.dru.is_none());
        assert_eq!(facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["project.missing"]);
    }

    /// A sheet that does not parse is a fact, and the sheets it would name are not reached.
    #[test]
    fn a_sheet_that_does_not_parse_is_a_fact() {
        let ws = Workspace::new("proj-bad-sheet").unwrap();
        project(&ws, &sheet_naming(&["a.kicad_sch"]));
        ws.write("a.kicad_sch", b"(kicad_sch (sheet (property \"Sheetfile\" \"b.kicad_sch\")").unwrap();
        ws.write("b.kicad_sch", SHEET.as_bytes()).unwrap();
        let (p, facts) = read(ws.path()).unwrap();
        assert_eq!(p.sheets.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a.kicad_sch"]);
        assert_eq!(facts.iter().map(|f| (f.code.as_str(), f.items.clone())).collect::<Vec<_>>(), [("kicad.malformed", vec!["a.kicad_sch".to_string()])]);
    }

    #[test]
    fn libraries_and_local_settings_are_not_read() {
        let ws = Workspace::new("proj-libs").unwrap();
        project(&ws, SHEET);
        for f in ["p.kicad_prl", "fp-lib-table", "sym-lib-table", "p.pretty/R.kicad_mod", "p.kicad_sym", "fab/p.zip", "p-backups/x.zip", "R.step"] {
            ws.write(f, b"x").unwrap();
        }
        let (p, facts) = read(ws.path()).unwrap();
        assert!(facts.is_empty());
        let names: Vec<&str> = p.files().iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["p.kicad_pro", "p.kicad_pcb", "p.kicad_sch"]);
    }

    /// A project before its layout has no board: it reads, and says so only when a board is asked for.
    #[test]
    fn a_project_without_a_board_reads() {
        let ws = Workspace::new("proj-boardless").unwrap();
        ws.write("p.kicad_pro", b"{}\n").unwrap();
        ws.write("p.kicad_sch", SHEET.as_bytes()).unwrap();
        let (p, facts) = read(ws.path()).unwrap();
        assert!(facts.is_empty() && p.pcb.is_none(), "{facts:#?}");
        assert_eq!(p.reads().keys().cloned().collect::<Vec<_>>(), ["project/p.kicad_pro", "project/p.kicad_sch"]);
        assert_eq!(p.board().unwrap_err().code, "project.missing");
    }

    #[test]
    fn a_mismatched_stem_is_a_fact() {
        let ws = Workspace::new("proj-stem").unwrap();
        ws.write("p.kicad_pro", b"{}\n").unwrap();
        ws.write("q.kicad_pcb", b"(kicad_pcb)\n").unwrap();
        ws.write("p.kicad_sch", SHEET.as_bytes()).unwrap();
        let facts = read(ws.path()).err().unwrap();
        assert_eq!(facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["project.stem"]);
        assert_eq!(facts[0].items, ["q.kicad_pcb"]);
        // No project at all, and two.
        let empty = Workspace::new("proj-none").unwrap();
        assert_eq!(read(empty.path()).err().unwrap()[0].code, "project.missing");
        ws.write("q.kicad_pro", b"{}\n").unwrap();
        assert_eq!(read(ws.path()).err().unwrap()[0].code, "project.stem");
        assert_eq!(read(&ws.path().join("r.kicad_pro")).err().unwrap()[0].code, "project.missing");
    }

    /// A KiCad lock counts while another open file description holds its `flock` (as KiCad's own process does), and
    /// a lock file no one holds (left by a crash) counts as free; the probe takes nothing it keeps.
    #[test]
    fn a_lock_counts_while_it_is_held() {
        let ws = crate::Workspace::new("locks").unwrap();
        let dir = ws.path();
        assert!(kicad_locks(dir, "p").is_empty(), "no lock file");
        std::fs::write(dir.join("~p.kicad_pro.lck"), b"").unwrap();
        assert!(kicad_locks(dir, "p").is_empty(), "a lock file left by a crash holds no lock");
        let held = std::fs::File::open(dir.join("~p.kicad_pro.lck")).unwrap();
        held.lock().unwrap();
        std::fs::write(dir.join("~p.kicad_pcb.lck"), b"").unwrap();
        assert_eq!(kicad_locks(dir, "p"), ["~p.kicad_pro.lck"]);
        assert_eq!(kicad_locks(dir, "p"), ["~p.kicad_pro.lck"], "the probe released what it took");
        held.unlock().unwrap();
        assert!(kicad_locks(dir, "p").is_empty());
    }

    /// A filesystem that takes no lock: KiCad decides by exclusive creation there, so a lock file that exists is held.
    #[test]
    fn a_lock_file_on_a_filesystem_that_cannot_lock_is_held() {
        let unsupported = std::io::Error::from(std::io::ErrorKind::Unsupported);
        assert!(held(Err(std::fs::TryLockError::Error(unsupported))));
        assert!(held(Err(std::fs::TryLockError::WouldBlock)));
    }
}

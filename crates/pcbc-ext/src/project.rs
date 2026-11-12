//! A KiCad project's files, as verify reads them (§25.9.1): `<stem>.kicad_pro`, `.kicad_pcb` and `.kicad_sch` (KiCad
//! pairs them by stem), every sub-sheet reached through `(property "Sheetfile" …)` followed to closure, and
//! `<stem>.kicad_dru` when present (read only to report drift). Nothing else is read: not `.kicad_prl`, the library
//! tables, `*.pretty`, `*.kicad_sym`, 3D models, `fab/` or backups. KiCad 10 sheets embed their symbols and boards
//! their footprints, so KiCad's DRC, ERC and parity need no library, and part parity replaces KiCad's library checks.
//!
//! Every file must lie inside the project's directory: a sheet path that leaves it, or a symlink whose target is
//! outside it, is `project.outside` and is not read.

use pcbc_model::{sha256, Fact, ReadLog};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// One file of the project: its path relative to the project's directory, its bytes and their sha-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFile {
    pub name: String,
    pub bytes: Vec<u8>,
    pub sha: String,
}

/// The files of one KiCad project.
#[derive(Clone, Debug)]
pub struct KicadProject {
    pub dir: PathBuf,
    pub stem: String,
    pub pro: ProjectFile,
    pub pcb: ProjectFile,
    /// The root sheet.
    pub sch: ProjectFile,
    /// The sub-sheets, in the order they were reached (breadth first from the root, each sheet's own in file order).
    pub sheets: Vec<ProjectFile>,
    pub dru: Option<ProjectFile>,
}

impl KicadProject {
    /// Every file read, in a fixed order: the project, the board, the sheets, the rules.
    pub fn files(&self) -> Vec<&ProjectFile> {
        let mut v = vec![&self.pro, &self.pcb, &self.sch];
        v.extend(self.sheets.iter());
        v.extend(self.dru.iter());
        v
    }

    /// Each file read, as `project/<name>` → sha-256.
    pub fn reads(&self) -> ReadLog {
        self.files().into_iter().map(|f| (format!("project/{}", f.name), f.sha.clone())).collect()
    }

    pub fn board_text(&self) -> String {
        String::from_utf8_lossy(&self.pcb.bytes).into_owned()
    }
}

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

/// Read `name` (relative to `dir`, whose canonical path is `root`) when it is a file inside the project.
fn read_inside(dir: &Path, root: &Path, name: &str, facts: &mut Vec<Fact>) -> Option<ProjectFile> {
    let path = dir.join(name);
    let real = match path.canonicalize() {
        Ok(r) => r,
        Err(_) => return None,
    };
    if !real.starts_with(root) {
        facts.push(
            Fact::error(
                "project.outside",
                format!("{name} resolves to {}, outside the project's directory {}: it is not read", real.display(), root.display()),
            )
            .items([name.to_string()]),
        );
        return None;
    }
    match std::fs::read(&real) {
        Ok(bytes) => Some(ProjectFile { name: name.to_string(), sha: sha256(&bytes), bytes }),
        Err(e) => {
            facts.push(missing(format!("{name}: {e}")));
            None
        }
    }
}

/// The sheet files a sheet names (`(sheet … (property "Sheetfile" "x.kicad_sch"))`), in file order.
fn sheet_files(text: &str) -> Vec<String> {
    let Ok(tree) = pcbc_kicad::parse(text) else { return Vec::new() };
    tree.children("sheet")
        .filter_map(|s| s.children("property").find(|p| p.arg(0) == Some("Sheetfile")).and_then(|p| p.arg(1)))
        .map(str::to_string)
        .collect()
}

/// A path written in a sheet, relative to the project's directory, normalised (`.` and `..` resolved lexically); None
/// when it is absolute or climbs above the directory.
fn under_project(from: &str, written: &str) -> Option<String> {
    let w = Path::new(written);
    if w.is_absolute() {
        return None;
    }
    let mut parts: Vec<String> = Path::new(from).parent().into_iter().flat_map(|p| p.iter()).map(|c| c.to_string_lossy().into_owned()).collect();
    for c in w.components() {
        match c {
            std::path::Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// The project at `at` (a directory, or its `.kicad_pro`): its files and the facts about them. `Err` holds the facts
/// when the project, its board or its root sheet cannot be read at all.
pub fn read(at: &Path) -> Result<(KicadProject, Vec<Fact>), Vec<Fact>> {
    let (dir, stem) = locate(at).map_err(|f| vec![*f])?;
    let root = dir.canonicalize().map_err(|e| vec![missing(format!("{}: {e}", dir.display()))])?;
    let mut facts = Vec::new();
    let names: BTreeSet<String> =
        std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let need = |ext: &str, facts: &mut Vec<Fact>| -> Option<ProjectFile> {
        let name = format!("{stem}.{ext}");
        if !names.contains(&name) {
            let others: Vec<&String> = names.iter().filter(|n| n.ends_with(&format!(".{ext}"))).collect();
            facts.push(if others.is_empty() {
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
            });
            return None;
        }
        read_inside(&dir, &root, &name, facts)
    };
    let pro = need("kicad_pro", &mut facts);
    let pcb = need("kicad_pcb", &mut facts);
    let sch = need("kicad_sch", &mut facts);
    let dru = if names.contains(&format!("{stem}.kicad_dru")) { need("kicad_dru", &mut facts) } else { None };
    let (Some(pro), Some(pcb), Some(sch)) = (pro, pcb, sch) else { return Err(facts) };
    // The sub-sheets, to closure.
    let mut sheets: Vec<ProjectFile> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([sch.name.clone()]);
    let mut queue: std::collections::VecDeque<(String, String)> =
        sheet_files(&String::from_utf8_lossy(&sch.bytes)).into_iter().map(|w| (sch.name.clone(), w)).collect();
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
        if let Some(f) = read_inside(&dir, &root, &name, &mut facts) {
            queue.extend(sheet_files(&String::from_utf8_lossy(&f.bytes)).into_iter().map(|w| (name.clone(), w)));
            sheets.push(f);
        }
    }
    Ok((KicadProject { dir, stem, pro, pcb, sch, sheets, dru }, facts))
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
}

//! A KiCad project's files as values (docs/rust-architecture.md §25.9.1, §32.6.3): `<stem>.kicad_pro`, its root sheet
//! and every sub-sheet, its board when it has one, and `<stem>.kicad_dru` when present. `pcbc_ext::project::read` is
//! the one filesystem walk that fills them; everything here is pure text.
//!
//! The board is optional: `spec`, `check` and `compile` read a project before its layout exists (the gate's given
//! circuits, a skill's project), while `verify`, `place` and `fab` need one (`KicadProject::board`).

use crate::sexp::Sexp;
use pcbc_model::{Fact, ReadLog};
use std::path::{Component, Path, PathBuf};

/// One file of the project: its path relative to the project's directory, its bytes and their sha-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFile {
    pub name: String,
    pub bytes: Vec<u8>,
    pub sha: String,
}

impl ProjectFile {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// The files of one KiCad project.
#[derive(Clone, Debug)]
pub struct KicadProject {
    pub dir: PathBuf,
    pub stem: String,
    pub pro: ProjectFile,
    /// `<stem>.kicad_pcb`, when the project has a board.
    pub pcb: Option<ProjectFile>,
    /// The root sheet.
    pub sch: ProjectFile,
    /// The sub-sheets, in the order they were reached (breadth first from the root, each sheet's own in file order).
    pub sheets: Vec<ProjectFile>,
    pub dru: Option<ProjectFile>,
}

impl KicadProject {
    /// Every file read, in a fixed order: the project, the board, the sheets, the rules.
    pub fn files(&self) -> Vec<&ProjectFile> {
        let mut v = vec![&self.pro];
        v.extend(self.pcb.iter());
        v.push(&self.sch);
        v.extend(self.sheets.iter());
        v.extend(self.dru.iter());
        v
    }

    /// Each file read, as `project/<name>` → sha-256.
    pub fn reads(&self) -> ReadLog {
        self.files().into_iter().map(|f| (format!("project/{}", f.name), f.sha.clone())).collect()
    }

    /// The root sheet and the sub-sheets, root first.
    pub fn sheet_files(&self) -> impl Iterator<Item = &ProjectFile> {
        std::iter::once(&self.sch).chain(self.sheets.iter())
    }

    /// A sheet of the project by its name relative to the project's directory.
    pub fn sheet(&self, name: &str) -> Option<&ProjectFile> {
        self.sheet_files().find(|f| f.name == name)
    }

    /// The board, for a command that judges or writes one; a project without one is `project.missing`.
    pub fn board(&self) -> Result<&ProjectFile, Box<Fact>> {
        self.pcb.as_ref().ok_or_else(|| {
            Box::new(
                Fact::error("project.missing", format!("the project {}.kicad_pro has no {}.kicad_pcb: there is no board to read", self.stem, self.stem))
                    .items([format!("{}.kicad_pcb", self.stem)]),
            )
        })
    }
}

/// The sheet file a `(sheet …)` names: KiCad 7 and later write `Sheetfile`, KiCad 6 `Sheet file`.
pub fn sheet_file_of(sheet: &Sexp) -> Option<&str> {
    sheet_property(sheet, ["Sheetfile", "Sheet file"])
}

/// The name a `(sheet …)` gives its instance: `Sheetname`, KiCad 6's `Sheet name`.
pub fn sheet_name_of(sheet: &Sexp) -> Option<&str> {
    sheet_property(sheet, ["Sheetname", "Sheet name"])
}

fn sheet_property<'a>(sheet: &'a Sexp, names: [&str; 2]) -> Option<&'a str> {
    sheet.children("property").find(|p| p.arg(0).is_some_and(|n| names.contains(&n))).and_then(|p| p.arg(1))
}

/// A sheet file named in the sheet `from`, as a path relative to the project's directory with `.` and `..` resolved
/// lexically; None when it is absolute or climbs above the directory.
pub fn under_project(from: &str, written: &str) -> Option<String> {
    let w = Path::new(written);
    if w.is_absolute() {
        return None;
    }
    let mut parts: Vec<String> = Path::new(from).parent().into_iter().flat_map(|p| p.iter()).map(|c| c.to_string_lossy().into_owned()).collect();
    for c in w.components() {
        match c {
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_path_is_taken_from_the_sheet_that_names_it() {
        assert_eq!(under_project("p.kicad_sch", "a.kicad_sch").as_deref(), Some("a.kicad_sch"));
        assert_eq!(under_project("sub/b.kicad_sch", "c.kicad_sch").as_deref(), Some("sub/c.kicad_sch"));
        assert_eq!(under_project("sub/b.kicad_sch", "../c.kicad_sch").as_deref(), Some("c.kicad_sch"));
        assert_eq!(under_project("p.kicad_sch", "../c.kicad_sch"), None);
        assert_eq!(under_project("p.kicad_sch", "/etc/c.kicad_sch"), None);
    }

    #[test]
    fn both_spellings_of_a_sheets_file_are_read() {
        let v7 = crate::parse(r#"(sheet (property "Sheetname" "A") (property "Sheetfile" "a.kicad_sch"))"#).unwrap();
        let v6 = crate::parse(r#"(sheet (property "Sheet name" "A") (property "Sheet file" "a.kicad_sch"))"#).unwrap();
        for s in [&v7, &v6] {
            assert_eq!((sheet_name_of(s), sheet_file_of(s)), (Some("A"), Some("a.kicad_sch")));
        }
    }

    #[test]
    fn a_project_without_a_board_says_so_when_one_is_needed() {
        let f = |name: &str| ProjectFile { name: name.into(), bytes: Vec::new(), sha: String::new() };
        let p = KicadProject { dir: PathBuf::from("."), stem: "p".into(), pro: f("p.kicad_pro"), pcb: None, sch: f("p.kicad_sch"), sheets: vec![], dru: None };
        let e = p.board().unwrap_err();
        assert_eq!((e.code.as_str(), e.items.clone()), ("project.missing", vec!["p.kicad_pcb".to_string()]));
        assert_eq!(p.files().iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["p.kicad_pro", "p.kicad_sch"]);
    }
}

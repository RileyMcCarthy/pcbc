//! The arbiter's run copy (§25.9.2): the project's files as KiCad will read them, each recorded with its project and
//! run sha-256. The sheets are the project's bytes; the board is the project's bytes with its own top-level groups
//! removed and pcbc's inferred groups put in (KiCad lets an item belong to one group); the project file has the owned
//! keys replaced; the rules file is the compiled Run variant, whole. The stem stays the project's own: KiCad 7 and later
//! key symbol instances by project name, so a renamed copy would break references and parity.
//!
//! pcbc's groups come from the link inference (§25.6): `pcbc:link:<net>:<from>><to>` holds the segments, arcs and vias
//! that carry that one link outside its necks, `pcbc:neck:<net>:<from>><to>` its necks (the judge's `judge.neck`). A
//! segment the normalisation split carries the link only when every piece does; an item carrying several links, or none,
//! is in no group (`judge.junction` already reports shared copper).

use pcbc_judge::read::Read;
use pcbc_judge::Judge;
use pcbc_kicad::patch::{apply, Edit, PatchError};
use pcbc_kicad::KicadBoard;
use pcbc_model::layout::BoardGroup;
use pcbc_model::sha256;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// One file of the run, as the record states it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RunFile {
    pub name: String,
    /// The project's file it was made from (None: the project has none).
    pub project_sha: Option<String>,
    pub run_sha: String,
    /// What the copy changed: nothing, a key replaced, groups removed and added, the file replaced whole.
    pub edits: Vec<String>,
}

/// pcbc's groups for a board judged with its links inferred, by name. `title` seeds their uuids (`pcbc_model::uid`), so
/// one board gives one copy byte for byte.
pub fn groups(j: &Judge, r: &Read, k: &KicadBoard, title: &str) -> Vec<BoardGroup> {
    let necks: BTreeSet<String> = j.facts().into_iter().filter(|f| f.code == "judge.neck").flat_map(|f| f.items).collect();
    let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let links_of = |ids: &[usize]| -> Option<usize> {
        let mut one = None;
        for i in ids {
            let l = j.scene.item(*i)?.link()?;
            if one.is_some_and(|o| o != l) {
                return None;
            }
            one = Some(l);
        }
        one
    };
    let by_id = |id: &str| j.scene.by_id.get(id).cloned().unwrap_or_default();
    let mut put = |l: usize, neck: bool, uuid: &str| {
        let s = &j.numbers.links[l];
        let name = if neck { pcbc_judge::dru::neck_group(&s.net, &s.key) } else { pcbc_judge::dru::group(&s.net, &s.key) };
        members.entry(name).or_default().push(uuid.to_string());
    };
    for t in &k.tracks {
        let Some(u) = &t.uuid else { continue };
        let (ids, tracks): (Vec<usize>, BTreeSet<&str>) = match r.legs.get(u) {
            Some(ls) => (
                ls.iter().filter_map(|(id, leg)| j.scene.by_id.get(id).and_then(|v| v.get(*leg)).copied()).collect(),
                ls.iter().map(|(id, _)| id.as_str()).collect(),
            ),
            None => (by_id(u), BTreeSet::from([u.as_str()])),
        };
        if ids.is_empty() {
            continue;
        }
        if let Some(l) = links_of(&ids) {
            put(l, tracks.iter().all(|t| necks.contains(*t)), u);
        }
    }
    for v in &k.vias {
        let Some(u) = &v.uuid else { continue };
        let ids = by_id(u);
        if let Some(l) = (!ids.is_empty()).then(|| links_of(&ids)).flatten() {
            put(l, false, u);
        }
    }
    members
        .into_iter()
        .map(|(name, mut m)| {
            m.sort();
            BoardGroup { uuid: pcbc_model::uid(title, &format!("group:{name}")), name, members: m }
        })
        .collect()
}

/// The byte range a top-level list takes with the line it stands on: from the newline before it (so the line goes
/// whole) to its closing parenthesis.
fn whole_line(text: &str, bytes: &std::ops::Range<usize>) -> std::ops::Range<usize> {
    let start = text[..bytes.start].rfind('\n').unwrap_or(bytes.start);
    let indent_only = text[start..bytes.start].chars().all(|c| c.is_whitespace());
    (if indent_only { start } else { bytes.start })..bytes.end
}

/// The board's text with every top-level group removed and `groups` inserted before the board's closing parenthesis,
/// each as KiCad writes one; every other byte is the project's.
pub fn board(text: &str, k: &KicadBoard, groups: &[BoardGroup]) -> Result<String, PatchError> {
    let mut edits: Vec<Edit> = k.groups.iter().map(|g| Edit::delete(whole_line(text, &g.loc.bytes))).collect();
    let close = text.trim_end().len().saturating_sub(1);
    let mut inserted = String::new();
    for g in groups {
        inserted.push('\t');
        inserted.push_str(pcbc_kicad::board::group(g).pretty(1).trim_start());
        inserted.push('\n');
    }
    if !inserted.is_empty() {
        // The insertion follows the last list's line: after its newline, before the closing parenthesis.
        let at = text[..close].rfind('\n').map_or(close, |i| i + 1);
        edits.push(Edit::insert(at, inserted));
    }
    apply(text, &edits)
}

/// The text with every top-level group removed (what the copy and the project agree on, byte for byte).
pub fn without_groups(text: &str, k: &KicadBoard) -> Result<String, PatchError> {
    apply(text, &k.groups.iter().map(|g| Edit::delete(whole_line(text, &g.loc.bytes))).collect::<Vec<_>>())
}

/// A run file's record.
pub fn record(name: &str, project: Option<&[u8]>, run: &[u8], edits: Vec<String>) -> RunFile {
    RunFile { name: name.to_string(), project_sha: project.map(sha256), run_sha: sha256(run), edits }
}

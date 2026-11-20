//! A statement's `source=`, read as §32.2.5 writes it (docs/rust-architecture.md §34.3.3): the statement's part, then
//! one segment per field it cites on its own, `"<statement part>; <field>: <text>; <field>: <text>"`.
//!
//! - A segment starts at the text's start or after a `;`, at a field's name and a colon (`tol_pct:`), the name being
//!   one of the statement's named fields; it runs to the next segment or the end, so a `;` inside a field's citation
//!   that no field name follows stays in that citation.
//! - The statement part is the text before the first segment.
//! - A field's citation is its last segment (an earlier one is superseded); with none, the statement part. A segment
//!   with no text (`"…; nominal:"`) cites nothing: the value it stands beside has no source, and the statement part no
//!   longer covers it. `pcbc spec set` writes one when it changes a value without a citation (§34.3.4).

/// One field's segment of a `source=` text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub field: String,
    /// Its citation, trimmed; empty for a segment that cites nothing.
    pub text: String,
    /// Byte offsets in the source text: from the `;` before it (or the text's start, for a segment that opens the
    /// text) to its end. Cutting `start..end` takes the segment and its separator with it.
    pub start: usize,
    pub end: usize,
}

/// A `source=` text taken apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cite {
    /// The statement's part, trimmed: what cites every field with no segment of its own.
    pub statement: String,
    /// The field segments in text order.
    pub segments: Vec<Segment>,
}

/// Where a field's number takes its source from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldCite {
    /// Its own (last) segment's text.
    Own(String),
    /// The statement's part: the field has no segment of its own.
    Statement(String),
    /// Nothing: no segment and no statement part, or its last segment cites nothing.
    None,
}

impl FieldCite {
    pub fn is_cited(&self) -> bool {
        !matches!(self, FieldCite::None)
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            FieldCite::Own(t) | FieldCite::Statement(t) => Some(t),
            FieldCite::None => None,
        }
    }
}

/// The field a segment starting at `rest` names: one of `fields` followed by a colon.
fn field_at<'a>(rest: &str, fields: &[&'a str]) -> Option<&'a str> {
    fields.iter().copied().filter(|f| rest.strip_prefix(f).is_some_and(|r| r.starts_with(':'))).max_by_key(|f| f.len())
}

impl Cite {
    /// `text` taken apart against the statement's named fields `fields`.
    pub fn read(text: &str, fields: &[&str]) -> Cite {
        // Each segment's (separator start, field, text start).
        let mut starts: Vec<(usize, &str, usize)> = Vec::new();
        let mut at = 0;
        loop {
            let open = text[at..].len() - text[at..].trim_start().len();
            let rest = &text[at + open..];
            if let Some(f) = field_at(rest, fields) {
                let sep = if at == 0 { 0 } else { at - 1 };
                starts.push((sep, f, at + open + f.len() + 1));
            }
            match text[at..].find(';') {
                Some(i) => at += i + 1,
                None => break,
            }
        }
        let statement = text[..starts.first().map_or(text.len(), |s| s.0)].trim().to_string();
        let segments = starts
            .iter()
            .enumerate()
            .map(|(i, &(start, field, from))| {
                let end = starts.get(i + 1).map_or(text.len(), |n| n.0);
                Segment { field: field.to_string(), text: text[from..end].trim().to_string(), start, end }
            })
            .collect();
        Cite { statement, segments }
    }

    /// Where `field`'s number takes its source from.
    pub fn field(&self, field: &str) -> FieldCite {
        match self.segments.iter().rev().find(|s| s.field == field) {
            Some(s) if s.text.is_empty() => FieldCite::None,
            Some(s) => FieldCite::Own(s.text.clone()),
            None if self.statement.is_empty() => FieldCite::None,
            None => FieldCite::Statement(self.statement.clone()),
        }
    }

    /// `field`'s segments before its last, which no longer count.
    pub fn superseded(&self, field: &str) -> Vec<&Segment> {
        let mine: Vec<&Segment> = self.segments.iter().filter(|s| s.field == field).collect();
        mine[..mine.len().saturating_sub(1)].to_vec()
    }
}

/// Where `field`'s number of a statement whose `source=` is `cite` (None: no `source=`) takes its source from.
pub fn field(cite: Option<&str>, fields: &[&str], field: &str) -> FieldCite {
    cite.map_or(FieldCite::None, |c| Cite::read(c, fields).field(field))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAIL: &[&str] = &["nominal", "tol_pct", "peak", "ripple_mv", "transient_mv", "step_a", "step_ns"];

    /// §32.A.2's VIN: the statement part cites the nominal, the tol_pct segment the tolerance; a field with neither is
    /// cited by the statement part. Offsets counted by hand on the text.
    #[test]
    fn a_source_is_a_statement_part_and_field_segments() {
        let t = "SPEC-buck item 2 (line 40): 'a power net at 12 V'; tol_pct: the gate reads N V as at most N V";
        let c = Cite::read(t, RAIL);
        assert_eq!(c.statement, "SPEC-buck item 2 (line 40): 'a power net at 12 V'");
        assert_eq!(c.segments, [Segment { field: "tol_pct".into(), text: "the gate reads N V as at most N V".into(), start: 49, end: 93 }]);
        assert_eq!(&t[49..], "; tol_pct: the gate reads N V as at most N V");
        assert_eq!(c.field("tol_pct"), FieldCite::Own("the gate reads N V as at most N V".into()));
        assert_eq!(c.field("nominal"), FieldCite::Statement("SPEC-buck item 2 (line 40): 'a power net at 12 V'".into()));
    }

    /// A `;` inside a field's citation that no field name follows stays in it (§32.A.2's max_nh); a name that only
    /// starts another field's (`tol_pct` in `z_tol_pct`) or is no field of the statement is no segment; the longest
    /// name wins (`volts_rms` over `volts`).
    #[test]
    fn a_segment_runs_to_the_next_field_name() {
        let c = Cite::read("item 11; max_nh: 1.2 x 1.979 nH, rounded down; TI gives no edge time", &["max_nh"]);
        assert_eq!((c.statement.as_str(), c.field("max_nh")), ("item 11", FieldCite::Own("1.2 x 1.979 nH, rounded down; TI gives no edge time".into())));
        let pair = Cite::read("z_diff_ohm, '90 ohm'; z_tol_pct: +-15 %; U3.1 is pin I/O1", &["z_diff_ohm", "z_tol_pct", "tol_pct"]);
        assert_eq!(pair.statement, "z_diff_ohm, '90 ohm'");
        assert_eq!(pair.field("z_tol_pct"), FieldCite::Own("+-15 %; U3.1 is pin I/O1".into()));
        assert_eq!(pair.field("tol_pct"), FieldCite::Statement("z_diff_ohm, '90 ohm'".into()));
        let iso = Cite::read("x; volts_rms: 230 V rms", &["volts", "volts_rms"]);
        assert_eq!(iso.segments[0].field, "volts_rms");
    }

    /// A segment that opens the text leaves no statement part, so a field with no segment has no source; the last
    /// segment of a field wins and the earlier is superseded; an empty one cites nothing, the statement part
    /// notwithstanding; no source= is no source.
    #[test]
    fn the_last_segment_wins_and_an_empty_one_cites_nothing() {
        let c = Cite::read("temp_rise_c: 10 C", &["amps", "temp_rise_c"]);
        assert_eq!((c.statement.as_str(), c.field("amps")), ("", FieldCite::None));
        assert_eq!((c.segments[0].start, c.segments[0].end), (0, 17));
        let twice = Cite::read("item 2; tol_pct: old; tol_pct: new", RAIL);
        assert_eq!(twice.field("tol_pct"), FieldCite::Own("new".into()));
        assert_eq!(twice.superseded("tol_pct").iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["old"]);
        let dropped = Cite::read("item 2: 'a power net at 12 V'; nominal:", RAIL);
        assert_eq!((dropped.field("nominal"), dropped.field("tol_pct").is_cited()), (FieldCite::None, true));
        assert_eq!(field(None, RAIL, "nominal"), FieldCite::None);
    }
}

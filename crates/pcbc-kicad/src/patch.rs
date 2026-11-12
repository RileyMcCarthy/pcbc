//! Byte-range edits to a file's text (§25.9.2): each edit replaces one range of the original bytes, so everything an
//! edit does not name is kept byte for byte. Ranges come from `sexp::spans`.

use std::fmt;
use std::ops::Range;

/// Replace `range` of the original text with `text` (an empty range inserts, an empty text deletes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn replace(range: Range<usize>, text: impl Into<String>) -> Edit {
        Edit { range, text: text.into() }
    }

    pub fn delete(range: Range<usize>) -> Edit {
        Edit { range, text: String::new() }
    }

    pub fn insert(at: usize, text: impl Into<String>) -> Edit {
        Edit { range: at..at, text: text.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchError {
    /// Two edits name overlapping bytes.
    Overlap(Range<usize>, Range<usize>),
    /// A range runs past the text, ends before it starts, or cuts a character.
    BadRange(Range<usize>),
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::Overlap(a, b) => write!(f, "edits at bytes {a:?} and {b:?} overlap"),
            PatchError::BadRange(r) => write!(f, "bytes {r:?} are not a range of the text on character boundaries"),
        }
    }
}

impl std::error::Error for PatchError {}

/// The text with every edit applied. Edits are taken in order of their start; insertions at one point keep the order
/// given. Two edits whose ranges share a byte, or an insertion strictly inside a replaced range, are refused.
pub fn apply(text: &str, edits: &[Edit]) -> Result<String, PatchError> {
    for e in edits {
        let r = &e.range;
        if r.start > r.end || r.end > text.len() || !text.is_char_boundary(r.start) || !text.is_char_boundary(r.end) {
            return Err(PatchError::BadRange(r.clone()));
        }
    }
    let mut order: Vec<&Edit> = edits.iter().collect();
    order.sort_by_key(|e| (e.range.start, e.range.end));
    for w in order.windows(2) {
        let (a, b) = (&w[0].range, &w[1].range);
        // Sorted by start, the later edit overlaps the earlier exactly when it starts before the earlier one ends.
        if b.start < a.end {
            return Err(PatchError::Overlap(a.clone(), b.clone()));
        }
    }
    let mut out = String::with_capacity(text.len() + edits.iter().map(|e| e.text.len()).sum::<usize>());
    let mut at = 0;
    for e in order {
        out.push_str(&text[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_edits_give_the_same_bytes() {
        let text = "(kicad_pcb\n\t(group \"\" (uuid \"a\") (members \"b\"))\r\n\t(segment (start 0 0))\n)  é\n";
        assert_eq!(apply(text, &[]).unwrap(), text);
        assert_eq!(apply("", &[]).unwrap(), "");
    }

    #[test]
    fn edits_apply_in_order_and_overlap_is_refused() {
        let text = "0123456789";
        // Given out of order; applied by start. Two insertions at one point keep the order given.
        let edits = [
            Edit::replace(7..9, "x"),
            Edit::insert(2, "a"),
            Edit::delete(3..5),
            Edit::insert(2, "b"),
            Edit::insert(10, "!"),
        ];
        assert_eq!(apply(text, &edits).unwrap(), "01ab256x9!");
        // An insertion at either end of a replaced range touches no byte of it.
        assert_eq!(
            apply(text, &[Edit::replace(2..4, "R"), Edit::insert(2, "<"), Edit::insert(4, ">")]).unwrap(),
            "01<R>456789"
        );
        // Overlaps: two ranges sharing a byte; an insertion strictly inside a range; one range inside another.
        assert_eq!(apply(text, &[Edit::delete(2..5), Edit::delete(4..6)]), Err(PatchError::Overlap(2..5, 4..6)));
        assert_eq!(apply(text, &[Edit::delete(2..5), Edit::insert(3, "x")]), Err(PatchError::Overlap(2..5, 3..3)));
        assert_eq!(apply(text, &[Edit::delete(1..8), Edit::delete(3..4)]), Err(PatchError::Overlap(1..8, 3..4)));
        assert_eq!(apply(text, &[Edit::delete(8..12)]), Err(PatchError::BadRange(8..12)));
        assert_eq!(apply("é", &[Edit::insert(1, "x")]), Err(PatchError::BadRange(1..1)));
    }
}

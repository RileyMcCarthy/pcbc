//! Editing `layout.core.star`'s copper as text (docs/rust-architecture.md §25): `pcbc draw` appends its lines and
//! `pcbc rip` removes lines by id. The file is the AI's, so only the copper statements a command names are touched:
//! every other line, comment and blank stays byte for byte. Statements are found by Starlark's own parser (their
//! extent, their `id=` and `link=`), never by matching text.

use crate::ctx::dialect;
use starlark::syntax::ast::{ArgumentP, AstLiteral, AstNoPayload, ExprP, StmtP};
use starlark::syntax::AstModule;

/// One top-level `Track(...)` or `Via(...)` statement of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopperStatement {
    /// `Track` or `Via`.
    pub kind: String,
    /// Its `id=`, when written as a string literal.
    pub id: Option<String>,
    /// Its net (the first positional argument), when a string literal.
    pub net: Option<String>,
    /// Its `link=`, when a string literal.
    pub link: Option<String>,
    /// Byte offsets of the call in the text.
    pub start: usize,
    pub end: usize,
    /// The 1-based line it starts on.
    pub line: usize,
}

fn string_of(e: &starlark::syntax::ast::AstExprP<AstNoPayload>) -> Option<String> {
    match &e.node {
        ExprP::Literal(AstLiteral::String(s)) => Some(s.node.clone()),
        _ => None,
    }
}

fn collect(stmt: &starlark::syntax::ast::AstStmtP<AstNoPayload>, text: &str, out: &mut Vec<CopperStatement>) {
    match &stmt.node {
        StmtP::Statements(v) => v.iter().for_each(|s| collect(s, text, out)),
        StmtP::Expression(e) => {
            let ExprP::Call(f, args) = &e.node else { return };
            let ExprP::Identifier(name) = &f.node else { return };
            let kind = name.node.ident.as_str();
            if kind != "Track" && kind != "Via" {
                return;
            }
            let mut st = CopperStatement {
                kind: kind.to_string(),
                id: None,
                net: None,
                link: None,
                start: e.span.begin().get() as usize,
                end: e.span.end().get() as usize,
                line: 0,
            };
            st.line = text[..st.start].matches('\n').count() + 1;
            for a in &args.args {
                match &a.node {
                    ArgumentP::Positional(x) if st.net.is_none() => st.net = string_of(x),
                    ArgumentP::Named(n, x) if n.node == "id" => st.id = string_of(x),
                    ArgumentP::Named(n, x) if n.node == "link" => st.link = string_of(x),
                    _ => {}
                }
            }
            out.push(st);
        }
        _ => {}
    }
}

/// Every top-level copper statement of a `layout.core.star` text, in file order; Err with the parser's message when
/// the text does not parse.
pub fn copper_statements(text: &str) -> Result<Vec<CopperStatement>, String> {
    let ast = AstModule::parse(crate::LAYOUT_CORE_FILE, text.to_string(), &dialect()).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    collect(ast.statement(), text, &mut out);
    Ok(out)
}

/// The text with the statements `remove` names (by their start offsets) taken out. A statement alone on its lines
/// takes its lines with it (and the line break after it); one sharing a line with other code leaves the rest of the
/// line.
pub fn remove_statements(text: &str, remove: &[&CopperStatement]) -> String {
    let mut cuts: Vec<(usize, usize)> = remove
        .iter()
        .map(|s| {
            let line_start = text[..s.start].rfind('\n').map_or(0, |i| i + 1);
            let line_end = text[s.end..].find('\n').map_or(text.len(), |i| s.end + i);
            let before = &text[line_start..s.start];
            let after = &text[s.end..line_end];
            // A trailing comment on the statement's line goes with it; any other code keeps the line.
            let after_code = after.split('#').next().unwrap_or("").trim().trim_start_matches(';').trim();
            if before.trim().is_empty() && after_code.is_empty() {
                (line_start, (line_end + 1).min(text.len()))
            } else {
                // Sharing a line: the `;` that separates it goes too, after it or else before it.
                let rest = &text[s.end..line_end];
                let trimmed = rest.trim_start();
                if let Some(t) = trimmed.strip_prefix(';') {
                    (s.start, line_end - t.trim_start().len())
                } else {
                    let head = text[line_start..s.start].trim_end();
                    match head.strip_suffix(';') {
                        Some(h) => (line_start + h.trim_end().len(), s.end),
                        None => (s.start, s.end),
                    }
                }
            }
        })
        .collect();
    cuts.sort();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (a, b) in cuts {
        if a < at {
            continue;
        }
        out.push_str(&text[at..a]);
        at = b;
    }
    out.push_str(&text[at..]);
    out
}

/// The text with `lines` appended, one per line, after a line break if the text lacks a final one.
pub fn append_lines(text: &str, lines: &[String]) -> String {
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for l in lines {
        out.push_str(l);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# a comment\nPlace(\"U1\", at=(1, 2))\nTrack(\"LED\", id=\"LED-1.1\", layer=\"F.Cu\", pts=[(1, 2), (3, 2)], link=\"R1.2->D1.1\")\nVia(\"GND\",\n    id=\"GND-1.2\", at=(0, 0))  # dropped by hand\nTrack(\"X\", id=\"x\", layer=\"F.Cu\", pts=[(0, 0), (1, 0)]); Place(\"U2\", at=(5, 5))\n";

    #[test]
    fn statements_are_found_by_the_parser() {
        let s = copper_statements(TEXT).unwrap();
        let ids: Vec<_> = s.iter().map(|x| (x.kind.as_str(), x.id.clone().unwrap(), x.line)).collect();
        assert_eq!(
            ids,
            [("Track", "LED-1.1".to_string(), 3), ("Via", "GND-1.2".to_string(), 4), ("Track", "x".to_string(), 6)]
        );
        assert_eq!(s[0].net.as_deref(), Some("LED"));
        assert_eq!(s[0].link.as_deref(), Some("R1.2->D1.1"));
        assert!(copper_statements("Track(").is_err());
    }

    /// A statement alone on its lines (one or several) goes with its lines and a trailing comment; one sharing a line
    /// leaves the rest; every other byte stays.
    #[test]
    fn removing_keeps_every_other_byte() {
        let s = copper_statements(TEXT).unwrap();
        let out = remove_statements(TEXT, &[&s[0], &s[1], &s[2]]);
        assert_eq!(out, "# a comment\nPlace(\"U1\", at=(1, 2))\nPlace(\"U2\", at=(5, 5))\n");
        let one = remove_statements(TEXT, &[&s[1]]);
        assert!(one.contains("LED-1.1") && !one.contains("GND-1.2") && !one.contains("dropped by hand"), "{one}");
        assert_eq!(append_lines("a", &["b".into()]), "a\nb\n");
        assert_eq!(append_lines("", &["b".into()]), "b\n");
    }
}

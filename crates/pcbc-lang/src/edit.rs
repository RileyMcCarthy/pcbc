//! Editing a Starlark file as text (docs/rust-architecture.md §32.2.7): find a named top-level call's extent and
//! splice bytes, keeping every other byte. `pcbc spec record` rewrites the physics file's `Netlist(…)` so; `pcbc draw`
//! appends `layout.core.star`'s copper lines and `pcbc rip` removes them by id. The file is the model's and the
//! owner's, so only the statements a command names are touched: every other line, comment and blank stays byte for
//! byte. Statements are found by Starlark's own parser, never by matching text.

use crate::ctx::dialect;
use starlark::syntax::ast::{ArgumentP, AstExprP, AstLiteral, AstNoPayload, AstStmtP, CallArgsP, ExprP, StmtP};
use starlark::syntax::AstModule;

/// One top-level call statement, `NAME(…)` standing alone at the file's top level: where its bytes are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    /// Byte offsets of the call in the text: from its name to its closing parenthesis.
    pub start: usize,
    pub end: usize,
    /// The 1-based line it starts on.
    pub line: usize,
}

/// Each top-level call statement of `text`, in file order, with its arguments; Err with the parser's message when the
/// text does not parse. `file` names the text in that message.
fn each_call(
    file: &str,
    text: &str,
    mut f: impl FnMut(Call, &CallArgsP<AstNoPayload>),
) -> Result<(), String> {
    let ast = AstModule::parse(file, text.to_string(), &dialect()).map_err(|e| e.to_string())?;
    fn walk(stmt: &AstStmtP<AstNoPayload>, text: &str, f: &mut dyn FnMut(Call, &CallArgsP<AstNoPayload>)) {
        match &stmt.node {
            StmtP::Statements(v) => v.iter().for_each(|s| walk(s, text, f)),
            StmtP::Expression(e) => {
                let ExprP::Call(callee, args) = &e.node else { return };
                let ExprP::Identifier(name) = &callee.node else { return };
                let start = e.span.begin().get() as usize;
                let call = Call {
                    name: name.node.ident.clone(),
                    start,
                    end: e.span.end().get() as usize,
                    line: text[..start].matches('\n').count() + 1,
                };
                f(call, args);
            }
            _ => {}
        }
    }
    walk(ast.statement(), text, &mut f);
    Ok(())
}

/// Every top-level call statement named `name`, in file order; Err with the parser's message when the text does not
/// parse.
pub fn calls(file: &str, text: &str, name: &str) -> Result<Vec<Call>, String> {
    let mut out = Vec::new();
    each_call(file, text, |c, _| {
        if c.name == name {
            out.push(c);
        }
    })?;
    Ok(out)
}

/// `text` with the bytes `start..end` replaced by `with`; every other byte kept.
pub fn splice(text: &str, start: usize, end: usize, with: &str) -> String {
    let mut out = String::with_capacity(text.len() - (end - start) + with.len());
    out.push_str(&text[..start]);
    out.push_str(with);
    out.push_str(&text[end..]);
    out
}

/// Where `put_call` put the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Put {
    /// Over the one call of its name, which started on this line.
    Replaced { line: usize },
    /// At the end of the file, after a blank line: the file had no call of its name.
    Appended,
}

/// Why `put_call` put nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PutError {
    /// The text does not parse: the parser's message.
    Syntax(String),
    /// The name is called at the top level more than once, on these lines: which one to rewrite is not the editor's
    /// to choose.
    Twice(Vec<usize>),
}

/// `text` with the one top-level call named `name` replaced by `call` (a whole statement, as written: its final line
/// break is the file's own and is not doubled), or `call` appended when there is none. Every byte outside the call's
/// extent stays.
pub fn put_call(file: &str, text: &str, name: &str, call: &str) -> Result<(String, Put), PutError> {
    let found = calls(file, text, name).map_err(PutError::Syntax)?;
    match found.as_slice() {
        [] => {
            let mut out = text.to_string();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(call);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            Ok((out, Put::Appended))
        }
        [one] => Ok((splice(text, one.start, one.end, call.trim_end_matches('\n')), Put::Replaced { line: one.line })),
        many => Err(PutError::Twice(many.iter().map(|c| c.line).collect())),
    }
}

/// One top-level `Track(...)` or `Via(...)` statement of `layout.core.star`.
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

fn string_of(e: &AstExprP<AstNoPayload>) -> Option<String> {
    match &e.node {
        ExprP::Literal(AstLiteral::String(s)) => Some(s.node.clone()),
        _ => None,
    }
}

/// Every top-level copper statement of a `layout.core.star` text, in file order; Err with the parser's message when
/// the text does not parse.
pub fn copper_statements(text: &str) -> Result<Vec<CopperStatement>, String> {
    let mut out = Vec::new();
    each_call(crate::LAYOUT_CORE_FILE, text, |c, args| {
        if c.name != "Track" && c.name != "Via" {
            return;
        }
        let mut st =
            CopperStatement { kind: c.name, id: None, net: None, link: None, start: c.start, end: c.end, line: c.line };
        for a in &args.args {
            match &a.node {
                ArgumentP::Positional(x) if st.net.is_none() => st.net = string_of(x),
                ArgumentP::Named(n, x) if n.node == "id" => st.id = string_of(x),
                ArgumentP::Named(n, x) if n.node == "link" => st.link = string_of(x),
                _ => {}
            }
        }
        out.push(st);
    })?;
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

    /// The physics file around a record: comments before, inside and after the call, a call of the same name nested in
    /// a function (not top level), a string holding the name, a statement sharing the call's last line, and no final
    /// line break.
    const PHYSICS: &str = "# head\nGround(\"GND\")  # GND\ndef f():\n    Netlist(nets = {}, parts = {}, flags = {})\ns = \"Netlist(\"\nNetlist(\n    # kept? no: inside the call\n    nets = {\"GND\": [\"R1.1\"]},\n    parts = {},\n    flags = {},\n)  # the record\nBoard(fab = GAP); x = 1\n# tail";

    /// `put_call` replaces exactly the one top-level call of its name, from its name to its closing parenthesis: the
    /// bytes before it and after it are the original's, byte for byte, and the nested call, the string and the
    /// trailing comment are untouched. With no such call it appends after a blank line; with two it refuses, naming
    /// both lines; a text that does not parse is the parser's message.
    #[test]
    fn edit_replaces_only_the_named_call() {
        let found = calls("x.physics.star", PHYSICS, "Netlist").unwrap();
        assert_eq!(found.len(), 1, "the call in f() is not top level");
        let (start, end) = (PHYSICS.find("Netlist(\n").unwrap(), PHYSICS.find(")  # the record").unwrap() + 1);
        assert_eq!((found[0].start, found[0].end, found[0].line), (start, end, 6));
        let new = "Netlist(\n    nets = {},\n    parts = {},\n    flags = {},\n)\n";
        let (out, put) = put_call("x.physics.star", PHYSICS, "Netlist", new).unwrap();
        assert_eq!(put, Put::Replaced { line: 6 });
        assert_eq!(&out[..start], &PHYSICS[..start]);
        assert_eq!(&out[start..start + new.len() - 1], &new[..new.len() - 1]);
        assert_eq!(&out[start + new.len() - 1..], &PHYSICS[end..]);
        assert!(out.ends_with(")  # the record\nBoard(fab = GAP); x = 1\n# tail"));
        assert_eq!(calls("x.physics.star", &out, "Netlist").unwrap().len(), 1);

        let (appended, put) = put_call("y", "Ground(\"GND\")", "Netlist", new).unwrap();
        assert_eq!((appended.as_str(), put), ("Ground(\"GND\")\n\nNetlist(\n    nets = {},\n    parts = {},\n    flags = {},\n)\n", Put::Appended));
        assert_eq!(put_call("y", "", "Netlist", new).unwrap().0, new);

        let twice = format!("{new}\n{new}");
        assert_eq!(put_call("z", &twice, "Netlist", new), Err(PutError::Twice(vec![1, 7])));
        assert!(matches!(put_call("z", "Netlist(", "Netlist", new), Err(PutError::Syntax(m)) if m.contains("z")));
        assert_eq!(splice("abcdef", 2, 4, "XY"), "abXYef");
    }
}

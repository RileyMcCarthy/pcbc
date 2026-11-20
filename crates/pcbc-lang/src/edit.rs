//! Editing a Starlark file as text (docs/rust-architecture.md §32.2.7, §34.3.4): find a top-level call's extent, its
//! arguments and their values, and splice bytes, keeping every other byte. `pcbc spec record` rewrites the physics
//! file's `Netlist(…)` so; `pcbc spec set`, `add` and `remove` edit one field or one statement (`set_field`,
//! `append_statement`, `cut`); `pcbc draw` appends `layout.core.star`'s copper lines and `pcbc rip` removes them by id.
//! The file is the model's and the owner's, so only the extent a command names is touched: every other line, comment and
//! blank stays byte for byte. Statements are found by Starlark's own parser, never by matching text.

use crate::ctx::dialect;
use pcbc_model::cite::{Cite, Segment};
use starlark::syntax::ast::{ArgumentP, AstExprP, AstLiteral, AstNoPayload, AstStmtP, BinOp, ExprP, StmtP};
use starlark::environment::{Globals, Module};
use starlark::eval::Evaluator;
use starlark::syntax::AstModule;

/// One top-level call statement, `NAME(…)` standing alone at the file's top level: where its bytes are, and its
/// arguments'.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    /// Byte offsets of the call in the text: from its name to its closing parenthesis.
    pub start: usize,
    pub end: usize,
    /// The 1-based line and column it starts on, as the loader's spans count them.
    pub line: usize,
    pub col: usize,
    /// The byte offset just after its opening parenthesis.
    pub open: usize,
    pub args: Vec<Arg>,
}

impl Call {
    /// Its named argument `name`.
    pub fn arg(&self, name: &str) -> Option<&Arg> {
        self.args.iter().find(|a| a.name.as_deref() == Some(name))
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.args.iter().position(|a| a.name.as_deref() == Some(name))
    }

    /// The byte offset of its closing parenthesis.
    pub fn close(&self) -> usize {
        self.end - 1
    }
}

/// One argument of a call: positional (`name` None) or named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arg {
    pub name: Option<String>,
    /// The whole argument's bytes (`name = value`).
    pub start: usize,
    pub end: usize,
    pub value: Value,
}

/// An argument's value: where its bytes are, and what form it is written in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    pub start: usize,
    pub end: usize,
    pub form: Form,
    /// Its operands when it is a `+` chain (one operand otherwise), in order.
    pub operands: Vec<Operand>,
    /// Whether `+ "…"` may follow it as written (a `+` chain, a name, a call, a literal, an index), where any other
    /// form (a conditional) takes parentheses first.
    pub appendable: bool,
}

impl Value {
    /// The value when it is one string literal.
    pub fn string(&self) -> Option<&str> {
        match self.operands.as_slice() {
            [Operand { string: Some(s), .. }] if self.form == Form::Literal => Some(&s.text),
            _ => None,
        }
    }

    /// Its text when every operand is a string literal: the value it evaluates to.
    fn literal_text(&self) -> Option<String> {
        self.operands.iter().map(|o| o.string.as_ref().map(|s| s.text.as_str())).collect()
    }
}

/// How a value is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// A constant: a number, a string, `True`, `False`, `None`, `GAP`, or a list, tuple or dict of constants.
    Literal,
    /// A name bound elsewhere (a fab profile, `_S`).
    Name(String),
    /// Any other expression.
    Expr,
}

/// One operand of a `+` chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operand {
    pub start: usize,
    pub end: usize,
    /// Its text when it is a string literal.
    pub string: Option<Str>,
}

/// A string literal's text, and where its text stands in the file when the bytes between its quotes are that text
/// unchanged (no escape), so an edit inside it splices those bytes and keeps the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Str {
    pub text: String,
    /// The bytes between the quotes.
    pub inner: Option<(usize, usize)>,
    /// The quote it is written in.
    pub quote: String,
}

const CONSTANT_NAMES: &[&str] = &["True", "False", "None", "GAP"];

fn constant(e: &AstExprP<AstNoPayload>) -> bool {
    match &e.node {
        ExprP::Literal(_) => true,
        ExprP::Identifier(i) => CONSTANT_NAMES.contains(&i.node.ident.as_str()),
        ExprP::Minus(x) | ExprP::Plus(x) => matches!(x.node, ExprP::Literal(AstLiteral::Int(_) | AstLiteral::Float(_))),
        ExprP::Tuple(v) | ExprP::List(v) => v.iter().all(constant),
        ExprP::Dict(v) => v.iter().all(|(k, x)| constant(k) && constant(x)),
        _ => false,
    }
}

const QUOTES: [&str; 4] = ["\"\"\"", "'''", "\"", "'"];

fn operands(e: &AstExprP<AstNoPayload>, text: &str, out: &mut Vec<Operand>) {
    if let ExprP::Op(a, BinOp::Add, b) = &e.node {
        operands(a, text, out);
        operands(b, text, out);
        return;
    }
    let (start, end) = (e.span.begin().get() as usize, e.span.end().get() as usize);
    let string = match &e.node {
        ExprP::Literal(AstLiteral::String(s)) => {
            let raw = &text[start..end];
            let quote = QUOTES.into_iter().find(|q| raw.starts_with(q) && raw.ends_with(q) && raw.len() >= 2 * q.len());
            let inner = quote.filter(|q| raw[q.len()..raw.len() - q.len()] == *s.node).map(|q| (start + q.len(), end - q.len()));
            Some(Str { text: s.node.clone(), inner, quote: quote.unwrap_or("\"").to_string() })
        }
        _ => None,
    };
    out.push(Operand { start, end, string });
}

fn value(e: &AstExprP<AstNoPayload>, text: &str) -> Value {
    let form = match &e.node {
        _ if constant(e) => Form::Literal,
        ExprP::Identifier(i) => Form::Name(i.node.ident.clone()),
        _ => Form::Expr,
    };
    let mut ops = Vec::new();
    operands(e, text, &mut ops);
    let appendable = matches!(
        &e.node,
        ExprP::Op(_, BinOp::Add, _)
            | ExprP::Identifier(_)
            | ExprP::Call(..)
            | ExprP::Literal(_)
            | ExprP::Index(_)
            | ExprP::Dot(..)
            | ExprP::FString(_)
    );
    Value { start: e.span.begin().get() as usize, end: e.span.end().get() as usize, form, operands: ops, appendable }
}

/// Each top-level call statement of `text` with its arguments, in file order; Err with the parser's message when the
/// text does not parse. `file` names the text in that message.
pub fn all_calls(file: &str, text: &str) -> Result<Vec<Call>, String> {
    let ast = AstModule::parse(file, text.to_string(), &dialect()).map_err(|e| e.to_string())?;
    fn walk(stmt: &AstStmtP<AstNoPayload>, ast: &AstModule, text: &str, out: &mut Vec<Call>) {
        match &stmt.node {
            StmtP::Statements(v) => v.iter().for_each(|s| walk(s, ast, text, out)),
            StmtP::Expression(e) => {
                let ExprP::Call(callee, args) = &e.node else { return };
                let ExprP::Identifier(name) = &callee.node else { return };
                let after = callee.span.end().get() as usize;
                let at = ast.file_span(e.span).resolve_span();
                let args = args
                    .args
                    .iter()
                    .map(|a| {
                        let (start, end) = (a.span.begin().get() as usize, a.span.end().get() as usize);
                        // A value's own span leaves out the parentheses around it; the argument's holds them.
                        let (name, v, from) = match &a.node {
                            ArgumentP::Named(n, v) => {
                                let eq = n.span.end().get() as usize;
                                let eq = eq + text[eq..end].find('=').map_or(0, |k| k + 1);
                                (Some(n.node.clone()), v, eq + (text[eq..end].len() - text[eq..end].trim_start().len()))
                            }
                            ArgumentP::Positional(v) => (None, v, start),
                            ArgumentP::Args(v) | ArgumentP::KwArgs(v) => (None, v, v.span.begin().get() as usize),
                        };
                        Arg { name, start, end, value: Value { start: from, end, ..value(v, text) } }
                    })
                    .collect();
                out.push(Call {
                    name: name.node.ident.clone(),
                    start: e.span.begin().get() as usize,
                    end: e.span.end().get() as usize,
                    line: at.begin.line + 1,
                    col: at.begin.column + 1,
                    open: after + text[after..].find('(').map_or(0, |i| i + 1),
                    args,
                });
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(ast.statement(), &ast, text, &mut out);
    Ok(out)
}

/// Every top-level call statement named `name`, in file order; Err with the parser's message when the text does not
/// parse.
pub fn calls(file: &str, text: &str, name: &str) -> Result<Vec<Call>, String> {
    Ok(all_calls(file, text)?.into_iter().filter(|c| c.name == name).collect())
}

/// One splice of a text: the bytes `start..end` replaced by the string.
pub type Splice = (usize, usize, String);

/// `text` with the bytes `start..end` replaced by `with`; every other byte kept.
pub fn splice(text: &str, start: usize, end: usize, with: &str) -> String {
    splice_all(text, vec![(start, end, with.to_string())])
}

/// `text` with every edit `(start, end, with)` made, the edits not overlapping (an insertion at an offset goes before a
/// cut starting there); every byte outside them kept.
pub fn splice_all(text: &str, mut edits: Vec<Splice>) -> String {
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = String::with_capacity(text.len() + edits.iter().map(|e| e.2.len()).sum::<usize>());
    let mut at = 0;
    for (a, b, with) in edits {
        out.push_str(&text[at..a]);
        out.push_str(&with);
        at = b;
    }
    out.push_str(&text[at..]);
    out
}

/// A Starlark string literal holding `text`, in double quotes.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `value` is one literal as an argument takes it: it parses as the one value of a named argument, with nothing
/// after it (no second argument, no closing parenthesis, no unparenthesised tuple), and is a constant (`Form::Literal`)
/// or, where `names`, a name (a fab profile is written by its name).
pub fn literal(value: &str, names: bool) -> bool {
    let text = format!("f(x = {value})\n");
    let Ok(found) = all_calls("value", &text) else { return false };
    let [c] = found.as_slice() else { return false };
    match c.args.as_slice() {
        [a] if a.value.start == 6 && a.value.end == 6 + value.len() => match a.value.form {
            Form::Literal => true,
            Form::Name(_) => names,
            Form::Expr => false,
        },
        _ => false,
    }
}

/// `field=value` as a writer gives it, refused unless `value` is one literal (`literal`): a value written stays literal, so
/// the field stays editable and no statement hides inside another's argument.
pub fn value_to_write(field: &str, value: &str, names: bool) -> Result<(), NotLiteral> {
    if literal(value, names) {
        return Ok(());
    }
    let name = if names { ", or a profile's name" } else { "" };
    Err(NotLiteral(format!(
        "{field}={value} is not one literal value (a number, a \"word\", True, False, None, GAP, or a list, tuple or dict of them{name}): a value written stays literal, so it stays editable"
    )))
}

/// Whether two literals are one value as Starlark compares them (`5` and `5.0`, `[1, 2]` and `[1.0, 2]`); texts that
/// do not evaluate alone (`GAP`, a profile's name) are one value when they are one text.
fn same_value(a: &str, b: &str) -> bool {
    a == b
        || Module::with_temp_heap(|module| {
            let ast = AstModule::parse("value", format!("({a}) == ({b})"), &dialect())?;
            let equal = Evaluator::new(&module).eval_module(ast, &Globals::standard())?.unpack_bool();
            Ok::<_, starlark::Error>(equal == Some(true))
        })
        .unwrap_or(false)
}

/// What `set_field` writes for a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To<'a> {
    /// This value, as Starlark text.
    Value(&'a str),
    /// The identifier `GAP`.
    Gap,
    /// No argument: the field is absent.
    Absent,
}

/// One field to set on a call (§34.3.4's `set`).
#[derive(Clone, Copy, Debug)]
pub struct FieldEdit<'a> {
    pub field: &'a str,
    pub to: To<'a>,
    /// The field's new citation; None drops its citation when its value changes.
    pub cite: Option<&'a str>,
    /// The statement's named fields, `source` aside: what a citation segment may name (`pcbc_model::cite`).
    pub fields: &'a [&'a str],
    /// Whether a name is this field's literal form (a fab profile is named).
    pub names: bool,
    /// The call's `source=`, evaluated: where its value is an expression, its text comes from the evaluation.
    pub source: Option<&'a str>,
}

/// Why an edit is not made: what it would change is not literal text of the call. The reason names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotLiteral(pub String);

/// Where each string-literal operand's text starts in `whole`, the text of the operands together: found in order, an
/// operand after a non-literal one placed where its text occurs once. None for every operand when they cannot be placed
/// for certain.
fn placed(whole: &str, ops: &[Operand]) -> Vec<Option<usize>> {
    let none = vec![None; ops.len()];
    let mut out = none.clone();
    let (mut pos, mut after_unknown) = (0, false);
    for (i, op) in ops.iter().enumerate() {
        let Some(s) = &op.string else {
            after_unknown = true;
            continue;
        };
        let at = if after_unknown {
            let hits: Vec<usize> = whole[pos..].match_indices(s.text.as_str()).map(|(k, _)| pos + k).collect();
            match hits.as_slice() {
                [one] if !s.text.is_empty() => Some(*one),
                _ => None,
            }
        } else {
            whole[pos..].starts_with(s.text.as_str()).then_some(pos)
        };
        let Some(at) = at else { return none };
        out[i] = Some(at);
        pos = at + s.text.len();
        after_unknown = false;
    }
    if !after_unknown && pos != whole.len() {
        return none;
    }
    out
}

/// The edits one `source=` value takes: per operand, edits of its text (offsets in its text), and text to append after
/// the value.
struct SourceEdits<'a> {
    value: &'a Value,
    local: Vec<Vec<Splice>>,
    append: Option<String>,
}

impl SourceEdits<'_> {
    /// `more` at the end of the value's text: inside its last operand when that is a string literal (whose text the
    /// value's ends with), else as one more operand.
    fn push_end(&mut self, more: String) {
        match self.value.operands.last().and_then(|o| o.string.as_ref()) {
            Some(s) => {
                let (last, len) = (self.value.operands.len() - 1, s.text.len());
                self.local[last].push((len, len, more));
            }
            None => self.append = Some(more),
        }
    }

    /// The file edits: each literal operand's text edits spliced between its quotes where the bytes there are its text
    /// and the new text needs no escape, else the operand written again; an operand left empty taken out with its `+`;
    /// the appended text as one more operand. None when the edits leave the whole value empty: the argument goes.
    fn file_edits(&self) -> Option<Vec<Splice>> {
        let ops = &self.value.operands;
        if self.local.iter().all(Vec::is_empty) && self.append.is_none() {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        let mut left: Vec<String> = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            let Some(s) = &op.string else {
                left.push(String::from("?"));
                continue;
            };
            let mut text = s.text.clone();
            let mut edits = self.local[i].clone();
            edits.sort_by_key(|e| std::cmp::Reverse(e.0));
            for (a, b, w) in &edits {
                text.replace_range(*a..*b, w);
            }
            left.push(text.clone());
            if edits.is_empty() {
                continue;
            }
            let safe = |w: &str| !w.contains(['\\', '\n', '\r']) && !s.quote.chars().any(|q| w.contains(q));
            match s.inner {
                Some((inner, _)) if !text.is_empty() && edits.iter().all(|e| safe(&e.2)) => {
                    out.extend(edits.iter().map(|(a, b, w)| (inner + a, inner + b, w.clone())));
                }
                _ if !text.is_empty() => out.push((op.start, op.end, quoted(&text))),
                _ => {}
            }
        }
        let empty: Vec<usize> = (0..ops.len()).filter(|i| left[*i].is_empty()).collect();
        if empty.len() == ops.len() && self.append.is_none() {
            return None;
        }
        for i in empty {
            match i {
                _ if ops.len() == 1 => out.push((ops[0].start, ops[0].end, quoted(""))),
                0 => out.push((ops[0].start, ops[1].start, String::new())),
                _ => out.push((ops[i - 1].end, ops[i].end, String::new())),
            }
        }
        if let Some(more) = &self.append {
            if self.value.appendable {
                out.push((self.value.end, self.value.end, format!(" + {}", quoted(more))));
            } else {
                out.push((self.value.start, self.value.start, "(".to_string()));
                out.push((self.value.end, self.value.end, format!(") + {}", quoted(more))));
            }
        }
        Some(out)
    }
}

/// The edits taking the arguments `cut` (indices) out of `call`, each run of neighbours in one edit with the separator
/// that goes with it: the one after it, or, for a run ending the call, the one before it.
fn cut_args(call: &Call, cut: &[usize]) -> Vec<Splice> {
    let mut cut = cut.to_vec();
    cut.sort_unstable();
    cut.dedup();
    let mut out = Vec::new();
    let mut k = 0;
    while k < cut.len() {
        let first = cut[k];
        while k + 1 < cut.len() && cut[k + 1] == cut[k] + 1 {
            k += 1;
        }
        let last = cut[k];
        let (start, end) = if last + 1 < call.args.len() {
            (call.args[first].start, call.args[last + 1].start)
        } else if first > 0 {
            (call.args[first - 1].end, call.args[last].end)
        } else {
            (call.open, call.close())
        };
        out.push((start, end, String::new()));
        k += 1;
    }
    out
}

/// The edit adding the arguments `new` (each `name = value`) to `call`: before its `source=`, else after its last
/// argument, in the call's own layout (one argument per line where it writes them so).
fn add_args(text: &str, call: &Call, new: &[String]) -> Splice {
    let indent_of = |at: usize| -> Option<String> {
        let line = text[..at].rfind('\n').map_or(0, |k| k + 1);
        let before = &text[line..at];
        (line > call.start && before.trim().is_empty()).then(|| before.to_string())
    };
    if let Some(src) = call.arg("source") {
        let with = match indent_of(src.start) {
            Some(indent) => new.iter().map(|n| format!("{n},\n{indent}")).collect(),
            None => new.iter().map(|n| format!("{n}, ")).collect(),
        };
        return (src.start, src.start, with);
    }
    let Some(last) = call.args.last() else { return (call.open, call.open, new.join(", ")) };
    match (text[last.end..call.close()].find(','), indent_of(last.start)) {
        (Some(k), Some(indent)) => {
            let at = last.end + k + 1;
            (at, at, new.iter().map(|n| format!("\n{indent}{n},")).collect())
        }
        _ => (last.end, last.end, new.iter().map(|n| format!(", {n}")).collect()),
    }
}

/// The spans of `whole` that cutting `segs` (a field's segments, in text order) takes out: each segment with the
/// separator before it, as `pcbc_model::cite` bounds it; where the segments cut open the text, the last of that run also
/// takes the separator after it, so the text left starts at the next segment. Each as `(start, end, tidy end)`: the
/// tidy end takes that separator, `end` does not.
fn cut_spans(whole: &str, segs: &[&Segment]) -> Vec<(usize, usize, usize)> {
    let mut out: Vec<(usize, usize, usize)> = segs.iter().map(|s| (s.start, s.end, s.end)).collect();
    let mut reach = 0;
    let mut head = None;
    for (k, &(a, b, _)) in out.iter().enumerate() {
        if a != reach {
            break;
        }
        reach = b;
        head = Some(k);
    }
    if let Some(k) = head {
        if let Some(rest) = whole[reach..].strip_prefix(';') {
            out[k].2 = reach + 1 + (rest.len() - rest.trim_start().len());
        }
    }
    out
}

/// The edits of a call's `source=` (argument `si`) that set one field's citation as `set_field` states; None when they
/// leave it empty, so the argument goes.
fn source_edits(text: &str, call: &Call, si: usize, e: &FieldEdit, marker: bool) -> Result<Option<Vec<Splice>>, NotLiteral> {
    let here = format!("{}() at line {}", call.name, call.line);
    let value = &call.args[si].value;
    let written = &text[value.start..value.end];
    let whole = match (value.literal_text(), e.source) {
        (Some(t), _) => t,
        (None, Some(t)) => t.to_string(),
        (None, None) => {
            return Err(NotLiteral(format!("{here}: source= is the expression `{written}`, whose text is not known (the statement did not load)")));
        }
    };
    let at = placed(&whole, &value.operands);
    // The literal operand holding `a..b` of the whole text, and where its text starts there.
    let within = |a: usize, b: usize| -> Option<(usize, usize)> {
        value.operands.iter().zip(&at).enumerate().find_map(|(i, (op, p))| {
            let p = (*p)?;
            (p <= a && b <= p + op.string.as_ref()?.text.len()).then_some((i, p))
        })
    };
    // A span's cut in its operand: with its tidy end where that stays in the operand.
    let cut_of = |&(a, b, tidy): &(usize, usize, usize)| within(a, tidy).map(|w| (w, a, tidy)).or_else(|| within(a, b).map(|w| (w, a, b)));
    let cite = Cite::read(&whole, e.fields);
    let mine: Vec<&Segment> = cite.segments.iter().filter(|s| s.field == e.field).collect();
    let spans = cut_spans(&whole, &mine);
    let mut edit = SourceEdits { value, local: vec![Vec::new(); value.operands.len()], append: None };
    match e.cite {
        Some(c) => {
            // The field's citation once its segments in literal text are cut: its last segment standing in a name or
            // call, else the statement's part.
            let held: Vec<&Segment> = mine.iter().zip(&spans).filter(|(_, sp)| within(sp.0, sp.1).is_none()).map(|(s, _)| *s).collect();
            let remains = match held.last() {
                Some(s) => (!s.text.is_empty()).then_some(s.text.as_str()),
                None => (!cite.statement.is_empty()).then_some(cite.statement.as_str()),
            };
            if remains == Some(c.trim()) {
                for ((i, p), a, b) in spans.iter().filter_map(cut_of) {
                    edit.local[i].push((a - p, b - p, String::new()));
                }
            } else {
                match mine.last().and_then(|s| within(s.start, s.end).map(|w| (s, w))) {
                    Some((s, (i, p))) => {
                        let sep = if s.start == 0 { "" } else { "; " };
                        edit.local[i].push((s.start - p, s.end - p, format!("{sep}{}: {c}", e.field)));
                    }
                    None => {
                        let sep = if whole.trim().is_empty() { "" } else { "; " };
                        edit.push_end(format!("{sep}{}: {c}", e.field));
                    }
                }
            }
        }
        None => {
            for (span, s) in spans.iter().zip(&mine) {
                let Some(((i, p), a, b)) = cut_of(span) else {
                    return Err(NotLiteral(format!(
                        "{here}: {}'s citation \"{}\" stands in `{written}` beyond its literal text (a name or a call), so it cannot be dropped; give the new value its citation with --cite",
                        e.field, s.text
                    )));
                };
                edit.local[i].push((a - p, b - p, String::new()));
            }
            if marker && !cite.statement.is_empty() {
                edit.push_end(format!("; {}:", e.field));
            }
        }
    }
    Ok(edit.file_edits())
}

/// `text` with one field of `call` set as §34.3.4's `set` writes it: the value's bytes replaced, the argument added
/// before `source=` (or the closing parenthesis) or taken out; and its citation —
/// - with `cite`, the field's citation becomes `cite`: where the text that would cite the field once its own segments in
///   literal text are cut (an older segment of its standing in a name, else the statement's part) is `cite`, those
///   segments are cut; else its last segment is replaced in place where it stands in literal text, else a segment is
///   appended (a literal `source=` gains `; field: TEXT`, an expression one more operand `+ "; field: TEXT"`, a call
///   with none `source = "field: TEXT"`), so the last segment for the field is the new one;
/// - without, when the value changes (as Starlark compares values, so `5.0` for `5` is no change), every segment of
///   the field cut from the literal text holding it, and, for a new value, an empty segment `; field:` appended where
///   the statement's part would otherwise cite it.
///
/// A `source=` the cuts leave empty goes with its argument, in one cut with the field's when they are neighbours, and a
/// field added takes its place. Err when the value to write is not one literal (`literal`), the value written is not
/// literal (a name, unless `names`, or an expression), a segment to cut stands in a name or call (`_S`), or the
/// `source=` to read is an expression with no evaluation. Every byte outside the call is kept.
pub fn set_field(text: &str, call: &Call, e: &FieldEdit) -> Result<String, NotLiteral> {
    let here = format!("{}() at line {}", call.name, call.line);
    if let To::Value(v) = e.to {
        value_to_write(e.field, v, e.names)?;
    }
    let arg = call.index(e.field);
    if let Some(a) = arg.map(|i| &call.args[i]) {
        let written = &text[a.value.start..a.value.end];
        match &a.value.form {
            Form::Literal => {}
            Form::Name(_) if e.names => {}
            Form::Name(n) => return Err(NotLiteral(format!("{here}: {}= is the name {n}, bound elsewhere in the file", e.field))),
            Form::Expr => return Err(NotLiteral(format!("{here}: {}= is the expression `{written}`", e.field))),
        }
    }
    let now = arg.map(|i| &text[call.args[i].value.start..call.args[i].value.end]);
    let new = match e.to {
        To::Value(v) => Some(v),
        To::Gap => Some("GAP"),
        To::Absent => None,
    };
    let changed = match (now, new) {
        (Some(a), Some(b)) => !same_value(a, b),
        (a, b) => a != b,
    };
    let mut edits: Vec<Splice> = Vec::new();
    let mut cut: Vec<usize> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    match (arg, new) {
        (Some(i), Some(v)) if now != Some(v) => edits.push((call.args[i].value.start, call.args[i].value.end, v.to_string())),
        (Some(i), None) => cut.push(i),
        (None, Some(v)) => added.push(format!("{} = {v}", e.field)),
        _ => {}
    }
    let source = call.index("source");
    if e.cite.is_some() || changed {
        match source {
            None => {
                if let Some(c) = e.cite {
                    added.push(format!("source = {}", quoted(&format!("{}: {c}", e.field))));
                }
            }
            Some(si) => {
                let marker = matches!(e.to, To::Value(_)) && changed && e.cite.is_none();
                match source_edits(text, call, si, e, marker)? {
                    Some(v) => edits.extend(v),
                    None if added.is_empty() => cut.push(si),
                    None => {
                        let a = &call.args[si];
                        edits.push((a.start, a.end, added.join(", ")));
                        added.clear();
                    }
                }
            }
        }
    }
    edits.extend(cut_args(call, &cut));
    if !added.is_empty() {
        edits.push(add_args(text, call, &added));
    }
    Ok(splice_all(text, edits))
}

/// `text` with `statement` (one statement, no line break at its end) on a line of its own after the file's last
/// top-level statement, a blank line before it, and the 1-based line it starts on; Err with the parser's message when
/// the text does not parse. Every byte of the text is kept.
pub fn append_statement(file: &str, text: &str, statement: &str) -> Result<(String, usize), String> {
    let ast = AstModule::parse(file, text.to_string(), &dialect()).map_err(|e| e.to_string())?;
    let last = match &ast.statement().node {
        StmtP::Statements(v) => v.last().map(|s| s.span.end().get() as usize),
        _ => Some(ast.statement().span.end().get() as usize),
    };
    let at = match last {
        Some(end) => text[end..].find('\n').map_or(text.len(), |k| end + k + 1),
        None => 0,
    };
    let lead = if at == 0 {
        ""
    } else if text[..at].ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let line = text[..at].matches('\n').count() + lead.matches('\n').count() + 1;
    Ok((splice(text, at, at, &format!("{lead}{statement}\n")), line))
}

/// The text with the statements at `extents` (byte ranges) taken out. A statement alone on its lines takes its lines
/// with it (and the line break after it, and a trailing comment); one sharing a line with other code leaves the rest
/// of the line, and the `;` that separated it.
pub fn cut(text: &str, extents: &[(usize, usize)]) -> String {
    let mut cuts: Vec<(usize, usize)> = extents
        .iter()
        .map(|&(start, end)| {
            let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
            let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i);
            let before = &text[line_start..start];
            let after = &text[end..line_end];
            let after_code = after.split('#').next().unwrap_or("").trim().trim_start_matches(';').trim();
            if before.trim().is_empty() && after_code.is_empty() {
                (line_start, (line_end + 1).min(text.len()))
            } else {
                let trimmed = text[end..line_end].trim_start();
                if let Some(t) = trimmed.strip_prefix(';') {
                    (start, line_end - t.trim_start().len())
                } else {
                    match text[line_start..start].trim_end().strip_suffix(';') {
                        Some(h) => (line_start + h.trim_end().len(), end),
                        None => (start, end),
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

/// Every top-level copper statement of a `layout.core.star` text, in file order; Err with the parser's message when
/// the text does not parse.
pub fn copper_statements(text: &str) -> Result<Vec<CopperStatement>, String> {
    let found = all_calls(crate::LAYOUT_CORE_FILE, text)?;
    Ok(found
        .into_iter()
        .filter(|c| c.name == "Track" || c.name == "Via")
        .map(|c| {
            let named = |n: &str| c.arg(n).and_then(|a| a.value.string()).map(str::to_string);
            CopperStatement {
                net: c.args.iter().find(|a| a.name.is_none()).and_then(|a| a.value.string()).map(str::to_string),
                id: named("id"),
                link: named("link"),
                kind: c.name,
                start: c.start,
                end: c.end,
                line: c.line,
            }
        })
        .collect())
}

/// The text with the statements `remove` names taken out, as `cut` takes them.
pub fn remove_statements(text: &str, remove: &[&CopperStatement]) -> String {
    cut(text, &remove.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>())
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

    const RAIL: &[&str] = &["nominal", "tol_pct", "peak", "ripple_mv", "transient_mv", "step_a", "step_ns"];

    /// The one top-level call of `text` and `field` set on it.
    fn set(text: &str, field: &str, to: To, cite: Option<&str>, fields: &[&str], source: Option<&str>) -> Result<String, NotLiteral> {
        let all = all_calls("t.star", text).unwrap();
        let call = all.iter().find(|c| c.name != "load" && !c.name.starts_with('_')).unwrap();
        set_field(text, call, &FieldEdit { field, to, cite, fields, names: field == "fab", source })
    }

    /// A field and its citation in a literal source= are replaced in place, so setting a value away and back with the
    /// same citation gives the original bytes; without a citation a changed value's segment is cut and an empty one
    /// written, since the statement's part would otherwise cite it; a GAP's segment is cut alone.
    #[test]
    fn a_literal_citation_is_replaced_in_place_or_dropped() {
        let t = "# head\nRail(\"VIN\", nominal = 12, tol_pct = 0, source = \"item 2; tol_pct: old\")  # VIN\n# tail\n";
        let away = set(t, "tol_pct", To::Value("5"), Some("new"), RAIL, None).unwrap();
        assert_eq!(away, "# head\nRail(\"VIN\", nominal = 12, tol_pct = 5, source = \"item 2; tol_pct: new\")  # VIN\n# tail\n");
        assert_eq!(set(&away, "tol_pct", To::Value("0"), Some("old"), RAIL, None).unwrap(), t);
        assert_eq!(set(t, "tol_pct", To::Value("5"), None, RAIL, None).unwrap(), t.replace("tol_pct = 0", "tol_pct = 5").replace("; tol_pct: old", "; tol_pct:"));
        assert_eq!(set(t, "nominal", To::Value("13"), None, RAIL, None).unwrap(), t.replace("12", "13").replace("old\"", "old; nominal:\""));
        assert_eq!(set(t, "nominal", To::Value("12"), None, RAIL, None).unwrap(), t, "an unchanged value keeps its citation");
        assert_eq!(set(t, "tol_pct", To::Gap, None, RAIL, None).unwrap(), t.replace("tol_pct = 0", "tol_pct = GAP").replace("; tol_pct: old", ""));
    }

    /// In an expression source= a new segment goes at the end of its last string literal, or is one more operand after
    /// a name (or, after a conditional, the expression parenthesised); a value cited by the statement's part gets the
    /// empty segment the same way; a citation standing in a name cannot be dropped, and with --cite is superseded by the
    /// appended one.
    #[test]
    fn an_expression_citation_is_appended_at_its_end() {
        let t = "_S = \"SPEC \"\nRail(\"VIN\", nominal = 12, tol_pct = GAP, source = _S + \"item 2\")\n";
        let e = Some("SPEC item 2");
        assert_eq!(
            set(t, "tol_pct", To::Value("5"), Some("X"), RAIL, e).unwrap(),
            "_S = \"SPEC \"\nRail(\"VIN\", nominal = 12, tol_pct = 5, source = _S + \"item 2; tol_pct: X\")\n"
        );
        assert_eq!(
            set(t, "nominal", To::Value("13"), None, RAIL, e).unwrap(),
            "_S = \"SPEC \"\nRail(\"VIN\", nominal = 13, tol_pct = GAP, source = _S + \"item 2; nominal:\")\n"
        );
        let named = "_C = \"tol_pct: from X\"\nRail(\"VIN\", nominal = 12, tol_pct = 5, source = \"item 2; \" + _C)\n";
        let e = Some("item 2; tol_pct: from X");
        let refused = set(named, "tol_pct", To::Value("6"), None, RAIL, e).unwrap_err();
        assert!(refused.0.contains("\"from X\"") && refused.0.contains("--cite"), "{refused:?}");
        assert_eq!(
            set(named, "tol_pct", To::Value("6"), Some("Y"), RAIL, e).unwrap(),
            "_C = \"tol_pct: from X\"\nRail(\"VIN\", nominal = 12, tol_pct = 6, source = \"item 2; \" + _C + \"; tol_pct: Y\")\n"
        );
        let cond = "Rail(\"VIN\", nominal = 12, tol_pct = 0, source = \"a\" if True else \"b\")\n";
        assert_eq!(
            set(cond, "tol_pct", To::Value("1"), Some("Z"), RAIL, Some("a")).unwrap(),
            "Rail(\"VIN\", nominal = 12, tol_pct = 1, source = (\"a\" if True else \"b\") + \"; tol_pct: Z\")\n"
        );
    }

    /// Only a literal is edited: an expression or a name (but a fab profile's) is refused, naming it.
    #[test]
    fn only_a_literal_value_is_set() {
        let t = "h = 6\nRail(\"VIN\", nominal = 2 * h, tol_pct = h, source = \"x\")\n";
        assert!(set(t, "nominal", To::Value("12"), Some("c"), RAIL, None).unwrap_err().0.contains("the expression `2 * h`"));
        assert!(set(t, "tol_pct", To::Value("1"), Some("c"), RAIL, None).unwrap_err().0.contains("the name h"));
        let b = "Board(fab = h2h)\n";
        assert_eq!(set(b, "fab", To::Value("jlc"), Some("c"), &["fab", "ambient_c"], None).unwrap(), "Board(fab = jlc, source = \"fab: c\")\n");
    }

    /// An absent field is added before source=, in the call's layout; one written is taken out with its separator; a
    /// source= left empty goes with its argument.
    #[test]
    fn a_field_is_added_and_removed_in_the_calls_layout() {
        let path = &["amps", "temp_rise_c"];
        let one = "Path(\"5V\", \"A.1\", \"B.1\", amps = 2, source = \"item 8\")\n";
        assert_eq!(
            set(one, "temp_rise_c", To::Value("10"), Some("pref"), path, None).unwrap(),
            "Path(\"5V\", \"A.1\", \"B.1\", amps = 2, temp_rise_c = 10, source = \"item 8; temp_rise_c: pref\")\n"
        );
        assert_eq!(set(one, "amps", To::Absent, None, path, None).unwrap(), "Path(\"5V\", \"A.1\", \"B.1\", source = \"item 8\")\n");
        let lines = "Pair(\n    \"P\", \"N\",\n    z_diff_ohm = 90,\n    source = \"item 2\" +\n             \"; z_diff_ohm: spec\",\n)\n";
        let pair = &["z_diff_ohm", "gap_mm"];
        assert_eq!(
            set(lines, "gap_mm", To::Value("0.2"), Some("fab"), pair, None).unwrap(),
            "Pair(\n    \"P\", \"N\",\n    z_diff_ohm = 90,\n    gap_mm = 0.2,\n    source = \"item 2\" +\n             \"; z_diff_ohm: spec; gap_mm: fab\",\n)\n"
        );
        assert_eq!(set(lines, "z_diff_ohm", To::Value("85"), None, pair, None).unwrap(), "Pair(\n    \"P\", \"N\",\n    z_diff_ohm = 85,\n    source = \"item 2\" +\n             \"; z_diff_ohm:\",\n)\n");
        let only = "Thermal(\"U1.49\", watts = 0.35, source = \"watts: X\")\n";
        assert_eq!(set(only, "watts", To::Value("0.5"), None, &["watts"], None).unwrap(), "Thermal(\"U1.49\", watts = 0.5)\n");
        let trailing = "Board(\n    fab = f,\n)\n";
        assert_eq!(set(trailing, "ambient_c", To::Value("40"), Some("enclosure"), &["fab", "ambient_c"], None).unwrap(), "Board(\n    fab = f,\n    ambient_c = 40,\n    source = \"ambient_c: enclosure\",\n)\n");
    }

    /// A field taken out beside the `source=` its own segment alone filled goes out with it, in one cut, whichever side
    /// of the field the `source=` stands; a field added where the `source=` empties takes its place; two segments of
    /// one field are cut together, the text left starting at the next field's.
    #[test]
    fn a_field_and_the_source_it_alone_filled_go_together() {
        let net = &["kind", "volts", "span_mm"];
        let before = "Net(\"BOOT\", kind = \"signal\", volts = 19, source = \"volts: TI\")  # BOOT\n";
        assert_eq!(set(before, "volts", To::Absent, None, net, None).unwrap(), "Net(\"BOOT\", kind = \"signal\")  # BOOT\n");
        let after = "Net(\"BOOT\", source = \"volts: TI\", volts = 19, kind = \"signal\")\n";
        assert_eq!(set(after, "volts", To::Absent, None, net, None).unwrap(), "Net(\"BOOT\", kind = \"signal\")\n");
        let last = "Net(\"BOOT\", kind = \"signal\", source = \"volts: TI\", volts = 19)\n";
        assert_eq!(set(last, "volts", To::Absent, None, net, None).unwrap(), "Net(\"BOOT\", kind = \"signal\")\n");
        let path = &["amps", "temp_rise_c"];
        let stale = "Path(\"5V\", \"A.1\", \"B.1\", amps = 2, source = \"temp_rise_c: x\")\n";
        assert_eq!(set(stale, "temp_rise_c", To::Value("10"), None, path, None).unwrap(), "Path(\"5V\", \"A.1\", \"B.1\", amps = 2, temp_rise_c = 10)\n");
        let twice = "Net(\"X\", kind = \"signal\", volts = 1, source = \"volts: a; volts: b; kind: c\")\n";
        assert_eq!(set(twice, "volts", To::Value("2"), None, net, None).unwrap(), "Net(\"X\", kind = \"signal\", volts = 2, source = \"kind: c\")\n");
    }

    /// A value written is one literal: a name (but a profile's), a call or any other expression is refused, so a field
    /// set stays editable and no statement hides inside another's argument.
    #[test]
    fn a_value_written_is_a_literal() {
        let t = "Net(\"FB\", kind = \"analog\", volts = 1, source = \"x\")\n";
        for bad in ["len(_S)", "Path(\"5V\", \"L1.2\", \"C_OUT2.1\", amps = 0.5, source = \"x\")", "h", "2 * 3", "[1, h]"] {
            let refused = set(t, "volts", To::Value(bad), Some("y"), &["kind", "volts"], None).unwrap_err();
            assert!(refused.0.contains(&format!("volts={bad} is not one literal value")), "{refused:?}");
        }
        assert_eq!(set(t, "volts", To::Value("-2.5"), Some("y"), &["kind", "volts"], None).unwrap(), t.replace("volts = 1, source = \"x\"", "volts = -2.5, source = \"x; volts: y\""));
    }

    /// A field whose citation is given back as the text that would cite it once its own literal segments are gone (the
    /// statement's part, or an older segment standing in a name) has those segments cut, so a value set away and back
    /// with its citation gives the original bytes.
    #[test]
    fn a_citation_equal_to_what_remains_cuts_the_fields_own() {
        let t = "Rail(\"VIN\", nominal = 12, tol_pct = 0, source = \"item 2\")\n";
        let away = set(t, "nominal", To::Value("13"), Some("away"), RAIL, None).unwrap();
        assert_eq!(away, "Rail(\"VIN\", nominal = 13, tol_pct = 0, source = \"item 2; nominal: away\")\n");
        assert_eq!(set(&away, "nominal", To::Value("12"), Some("item 2"), RAIL, None).unwrap(), t);
        let dropped = set(t, "nominal", To::Value("13"), None, RAIL, None).unwrap();
        assert_eq!(set(&dropped, "nominal", To::Value("12"), Some("item 2"), RAIL, None).unwrap(), t);
        assert_eq!(set(t, "nominal", To::Value("13"), Some("item 2"), RAIL, None).unwrap(), t.replace("12", "13"));

        let named = "_G = \"the gate\"\nRail(\"VIN\", nominal = 12, tol_pct = 0, source = \"item 2; tol_pct: \" + _G)\n";
        let away = set(named, "tol_pct", To::Value("5"), Some("away"), RAIL, Some("item 2; tol_pct: the gate")).unwrap();
        assert_eq!(away, "_G = \"the gate\"\nRail(\"VIN\", nominal = 12, tol_pct = 5, source = \"item 2; tol_pct: \" + _G + \"; tol_pct: away\")\n");
        assert_eq!(set(&away, "tol_pct", To::Value("0"), Some("the gate"), RAIL, Some("item 2; tol_pct: the gate; tol_pct: away")).unwrap(), named);
    }

    /// A value written as another text of the value it holds (`5.0` for `5`) is written, its citation kept: the
    /// citation supports the value, not its spelling.
    #[test]
    fn the_same_value_written_otherwise_keeps_its_citation() {
        let t = "Rail(\"VIN\", nominal = 12, tol_pct = 0, source = \"item 2; tol_pct: old\")\n";
        assert_eq!(set(t, "tol_pct", To::Value("0.0"), None, RAIL, None).unwrap(), t.replace("tol_pct = 0", "tol_pct = 0.0"));
        assert_eq!(set(t, "nominal", To::Value("12.0"), None, RAIL, None).unwrap(), t.replace("12", "12.0"));
        assert_eq!(set(t, "nominal", To::Value("12.5"), None, RAIL, None).unwrap(), t.replace("12", "12.5").replace("old\"", "old; nominal:\""));
    }

    /// A literal with an escape is written again whole, its text kept.
    #[test]
    fn an_escaped_literal_is_written_again() {
        let t = "Net(\"SW\", kind = \"switch\", volts = 12, source = \"say \\\"hi\\\"; volts: x\")\n";
        assert_eq!(set(t, "volts", To::Value("13"), None, &["kind", "volts"], None).unwrap(), "Net(\"SW\", kind = \"switch\", volts = 13, source = \"say \\\"hi\\\"; volts:\")\n");
    }

    /// A value is one argument's value and nothing more, and a constant: a name only where names are its form.
    #[test]
    fn a_value_is_one_literal() {
        for ok in ["5", "-1.5", "\"switch\"", "(5, 6)", "[(1, 2), (3, 4)]", "{\"U1.1\": 0.5}", "GAP", "True"] {
            assert!(literal(ok, false), "{ok}");
        }
        for bad in ["", "5, 6", "5)", "5), Path(\"x\"", "1\n2", "x = 1", "h2h_2026_11", "len(_S)", "Path(\"x\")", "2 * 3", "-x"] {
            assert!(!literal(bad, false), "{bad}");
        }
        assert!(literal("h2h_2026_11", true));
        assert!(!literal("h2h_2026_11()", true));
    }

    /// A statement goes on its own line after the last top-level statement, a blank line before it, the bytes around
    /// it kept; a comment after the last statement stays after it.
    #[test]
    fn a_statement_is_appended_after_the_last() {
        let (out, line) = append_statement("t", "a = 1\nRail(\"X\")  # c\n# tail", "Path()").unwrap();
        assert_eq!((out.as_str(), line), ("a = 1\nRail(\"X\")  # c\n\nPath()\n# tail", 4));
        assert_eq!(append_statement("t", "", "Path()").unwrap(), ("Path()\n".to_string(), 1));
        assert_eq!(append_statement("t", "a = 1", "Path()").unwrap(), ("a = 1\n\nPath()\n".to_string(), 3));
        let cutted = cut("a = 1\n\nPath(\n  1,\n)  # it\nb = 2\n", &[(7, 19)]);
        assert_eq!(cutted, "a = 1\n\nb = 2\n");
    }
}

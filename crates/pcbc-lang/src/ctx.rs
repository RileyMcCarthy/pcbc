//! The evaluation context: what a running board file records into, the loader for `load()`, and the reads log.
//!
//! Three modes. **Board**: the board file; statements record into the design. **Library**: a `load()`ed file; it may
//! define values and functions (and call value builders such as `Fab()`), and a statement at its top level is refused,
//! because the board file states the design and its lines are what facts cite. **Part**: a `part.star`; only
//! `Component()` is in scope.

use crate::build;
use crate::lit::{bind, Lit};
use crate::stdlib;
use crate::table::{statement, Role};
use crate::values::{ComponentSpec, FabValue, PartValue, StackValue};
use pcbc_model::{Design, Fact, ReadLog, Span};
use sha2::{Digest, Sha256};
use starlark::any::ProvidesStaticType;
use starlark::environment::{FrozenModule, Globals, Module};
use starlark::eval::{Evaluator, FileLoader};
use starlark::syntax::{AstModule, Dialect};
use starlark::values::{Value, ValueLike};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

pub(crate) struct Shared {
    /// The board file's directory: every relative path is resolved from it, and every read is recorded relative to it.
    pub root: PathBuf,
    pub reads: RefCell<ReadLog>,
    pub design: RefCell<Design>,
    pub modules: RefCell<HashMap<String, FrozenModule>>,
    pub loading: RefCell<Vec<String>>,
    pub board_globals: Globals,
    pub part_globals: Globals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Board,
    Library(String),
    Part,
}

#[derive(ProvidesStaticType)]
pub(crate) struct Ctx {
    pub shared: Rc<Shared>,
    pub mode: Mode,
    /// What `Component()` declared, in Part mode.
    pub component: RefCell<Option<crate::values::ComponentSpec>>,
}

/// What a builtin hands back to Starlark.
pub(crate) enum Ret {
    None,
    Str(String),
    Part(PartValue),
    Fab(FabValue),
    Stack(StackValue),
}

pub(crate) fn dialect() -> Dialect {
    Dialect { enable_load: true, enable_f_strings: true, ..Dialect::Extended }
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A path as the read log and facts name it: relative to the board's directory, `/`-separated.
pub(crate) fn display_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).map(Path::to_path_buf).unwrap_or_else(|_| relative(root, path));
    rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn relative(root: &Path, path: &Path) -> PathBuf {
    let r: Vec<_> = root.components().collect();
    let p: Vec<_> = path.components().collect();
    let common = r.iter().zip(&p).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..r.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c.as_os_str());
    }
    out
}

/// `a/./b/../c` → `a/c`, without touching the disk (a missing file still gets a stable name).
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

impl Shared {
    /// Read a file under the board and record its content hash.
    pub fn read(&self, path: &Path) -> Result<String, String> {
        let shown = display_path(&self.root, path);
        let bytes = std::fs::read(path).map_err(|e| format!("{shown}: {e}"))?;
        self.reads.borrow_mut().insert(shown.clone(), sha256(&bytes));
        String::from_utf8(bytes).map_err(|_| format!("{shown}: not UTF-8 text"))
    }

    pub fn resolve(&self, rel: &str) -> PathBuf {
        normalize(&self.root.join(rel))
    }

    pub fn fact(&self, fact: Fact) {
        self.design.borrow_mut().load_facts.push(fact);
    }
}

impl Ctx {
    /// The context the evaluator was given; the reference outlives the evaluator's own borrow.
    pub fn of<'a>(eval: &Evaluator<'_, 'a, '_>) -> starlark::Result<&'a Ctx> {
        let extra = eval.extra;
        extra
            .and_then(|e| e.downcast_ref::<Ctx>())
            .ok_or_else(|| starlark::Error::new_other(anyhow::anyhow!("pcbc: no evaluation context")))
    }

    /// Run one builtin: copy the arguments out, bind them to the statement, and build.
    pub fn run<'v>(
        &self,
        eval: &mut Evaluator<'v, '_, '_>,
        name: &str,
        positional: &[Value<'v>],
        named: &[(String, Value<'v>)],
    ) -> starlark::Result<Value<'v>> {
        let stmt = statement(name);
        let (at, trace) = site(eval);
        match (&self.mode, stmt.role) {
            (Mode::Library(file), Role::Circuit | Role::Requirement | Role::Board) if name != "part" => {
                return Err(other(format!(
                    "{file}: {name}() at the top level of a loaded file; a loaded file defines values and functions, and the board file states the design"
                )));
            }
            (Mode::Part, role) if role != Role::PartFile => {
                return Err(other(format!(
                    "part.star: {name}() is a board statement; part.star declares one Component()"
                )));
            }
            (Mode::Board | Mode::Library(_), Role::PartFile) => {
                return Err(other(format!("{name}() is part.star's; a board loads a part with part(\"dir\")")));
            }
            _ => {}
        }
        let positional = positional.iter().map(|v| lit(*v)).collect();
        let named = named.iter().map(|(k, v)| (k.clone(), lit(*v))).collect();
        let bound = match bind(stmt, positional, named) {
            Ok(b) => b,
            Err(e) => {
                // A value builder or part() that does not bind leaves nothing to hand back: stop here.
                if matches!(stmt.role, Role::Value | Role::PartFile) || name == "part" {
                    return Err(other(e.message));
                }
                self.shared.fact(Fact::error(e.code, e.message).at(Some(at)).trace(trace));
                return Ok(Value::new_none());
            }
        };
        let ret = build::statement(self, &bound, at, trace).map_err(other)?;
        let heap = eval.heap();
        Ok(match ret {
            Ret::None => Value::new_none(),
            Ret::Str(s) => heap.alloc(s),
            Ret::Part(p) => heap.alloc(p),
            Ret::Fab(f) => heap.alloc(f),
            Ret::Stack(s) => heap.alloc(s),
        })
    }

    /// `U1("U1", VIN=VIN, ...)`: one instance of a loaded part.
    pub fn place<'v>(
        &self,
        eval: &mut Evaluator<'v, '_, '_>,
        key: &str,
        positional: &[Value<'v>],
        named: &[(String, Value<'v>)],
    ) -> starlark::Result<()> {
        if self.mode != Mode::Board {
            return Err(other(format!(
                "part {key:?} placed outside the board file; a loaded file defines values and functions"
            )));
        }
        let (at, trace) = site(eval);
        let positional: Vec<Lit> = positional.iter().map(|v| lit(*v)).collect();
        let named: Vec<(String, Lit)> = named.iter().map(|(k, v)| (k.clone(), lit(*v))).collect();
        build::instance(self, key, positional, named, at, trace);
        Ok(())
    }
}

pub(crate) fn other(message: impl Into<String>) -> starlark::Error {
    starlark::Error::new_other(anyhow::anyhow!(message.into()))
}

/// The statement's own line, and the call chain above it when it ran inside a loaded helper (innermost first).
pub(crate) fn site(eval: &Evaluator<'_, '_, '_>) -> (Span, Vec<Span>) {
    let mut spans: Vec<Span> = eval
        .call_stack()
        .frames
        .iter()
        .filter_map(|f| f.location.as_ref())
        .map(|loc| {
            let r = loc.resolve_span();
            Span::new(loc.filename(), r.begin.line as u32 + 1, r.begin.column as u32 + 1)
        })
        .collect();
    if let Some(top) = eval.call_stack_top_location() {
        let r = top.resolve_span();
        let span = Span::new(top.filename(), r.begin.line as u32 + 1, r.begin.column as u32 + 1);
        if spans.last() != Some(&span) {
            spans.push(span);
        }
    }
    let at = spans.pop().unwrap_or_else(|| Span::new("?", 0, 0));
    spans.reverse();
    (at, spans)
}

/// A Starlark value copied into a `Lit`.
pub(crate) fn lit(v: Value<'_>) -> Lit {
    if v.is_none() {
        return Lit::None;
    }
    if let Some(p) = v.downcast_ref::<PartValue>() {
        return Lit::Part(p.key.clone());
    }
    if let Some(f) = v.downcast_ref::<FabValue>() {
        return Lit::Fab(f.0.clone());
    }
    if let Some(s) = v.downcast_ref::<StackValue>() {
        return Lit::Stack(s.0.clone());
    }
    if let Some(list) = starlark::values::list::ListRef::from_value(v) {
        return Lit::List(list.iter().map(lit).collect());
    }
    if let Some(t) = starlark::values::tuple::TupleRef::from_value(v) {
        return Lit::List(t.iter().map(lit).collect());
    }
    if let Some(d) = starlark::values::dict::DictRef::from_value(v) {
        return Lit::Dict(
            d.iter().map(|(k, x)| (k.unpack_str().map_or_else(|| k.to_str(), str::to_string), lit(x))).collect(),
        );
    }
    match v.to_json_value() {
        Ok(j) => Lit::from_json(&j),
        Err(_) => Lit::Other(v.get_type().to_string()),
    }
}

/// `load()`: `@pcbc//…` from the standard library compiled into the binary, anything else relative to the board.
pub(crate) struct Loader {
    pub shared: Rc<Shared>,
}

impl FileLoader for Loader {
    fn load(&self, path: &str) -> starlark::Result<FrozenModule> {
        let (name, text) = if let Some(rel) = path.strip_prefix("@pcbc//") {
            let text = stdlib::file(rel).ok_or_else(|| {
                other(format!(
                    "load({path:?}): no such file in pcbc's standard library; it has {}",
                    stdlib::names().join(", ")
                ))
            })?;
            self.shared.reads.borrow_mut().insert(path.to_string(), sha256(text.as_bytes()));
            (path.to_string(), text.to_string())
        } else {
            if Path::new(path).is_absolute() {
                return Err(other(format!("load({path:?}): a board loads files by a path relative to itself")));
            }
            let full = self.shared.resolve(path);
            let name = display_path(&self.shared.root, &full);
            let text = self.shared.read(&full).map_err(|e| other(format!("load({path:?}): {e}")))?;
            (name, text)
        };
        if let Some(m) = self.shared.modules.borrow().get(&name) {
            return Ok(m.clone());
        }
        if self.shared.loading.borrow().contains(&name) {
            let chain = self.shared.loading.borrow().join(" -> ");
            return Err(other(format!("load({path:?}): a cycle ({chain} -> {name})")));
        }
        self.shared.loading.borrow_mut().push(name.clone());
        let frozen = eval_module(&self.shared, &name, text, Mode::Library(name.clone()));
        self.shared.loading.borrow_mut().pop();
        let frozen = frozen?;
        self.shared.modules.borrow_mut().insert(name, frozen.clone());
        Ok(frozen)
    }
}

/// Parse and evaluate one file in a fresh module under `mode`, then hand the module and the context to `after`.
pub(crate) fn evaluate<R>(
    shared: &Rc<Shared>,
    name: &str,
    text: String,
    mode: Mode,
    after: impl for<'v> FnOnce(Module<'v>, &Ctx) -> starlark::Result<R>,
) -> starlark::Result<R> {
    let ast = AstModule::parse(name, text, &dialect())?;
    let loader = Loader { shared: shared.clone() };
    let ctx = Ctx { shared: shared.clone(), mode: mode.clone(), component: RefCell::new(None) };
    let globals = if mode == Mode::Part { &shared.part_globals } else { &shared.board_globals };
    Module::with_temp_heap(|module| {
        {
            let mut eval = Evaluator::new(&module);
            eval.set_loader(&loader);
            eval.extra = Some(&ctx);
            eval.eval_module(ast, globals)?;
        }
        after(module, &ctx)
    })
}

/// A `load()`ed file, frozen.
fn eval_module(shared: &Rc<Shared>, name: &str, text: String, mode: Mode) -> starlark::Result<FrozenModule> {
    evaluate(shared, name, text, mode, |module, _| module.freeze().map_err(|e| other(format!("{name}: {e:?}"))))
}

/// A `part.star`: what its one `Component()` declared.
pub(crate) fn eval_part(shared: &Rc<Shared>, name: &str, text: String) -> starlark::Result<ComponentSpec> {
    evaluate(shared, name, text, Mode::Part, |_, ctx| {
        ctx.component.borrow().clone().ok_or_else(|| other(format!("{name}: declares no Component()")))
    })
}

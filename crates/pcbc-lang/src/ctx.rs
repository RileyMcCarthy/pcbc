//! The evaluation context: what a running board or physics file records into, the loader for `load()`, and the reads
//! log.
//!
//! Two tables: the board file's, and the physics file's (`physics.rs`); one load evaluates every file against one of
//! them. Modes: **Board** or **Physics**, the top file; statements record into the design. **Library**: a `load()`ed
//! file; it may define values and functions (and call value builders such as `Fab()`), and a statement at its top
//! level is refused, because the top file states the design and its lines are what facts cite. **Part**: a
//! `part.star`; only `Component()` is in scope.

use crate::build;
use crate::lit::{bind, Lit};
use crate::stdlib;
use crate::table::{Role, Stmt};
use crate::values::{ComponentSpec, FabValue, GapValue, NoConnectValue, PartValue, StackValue};
use pcbc_model::copper::Angles;
use pcbc_model::{Design, Fact, Gap, NetKind, ReadLog, Record, Span, StatedNet, Subject};
use starlark::any::ProvidesStaticType;
use starlark::codemap::FileSpan;
use starlark::environment::{FrozenModule, Globals, Module};
use starlark::eval::{Evaluator, FileLoader};
use starlark::syntax::{AstModule, Dialect};
use starlark::values::{Value, ValueLike};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

/// Which language a load evaluates its files against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    Board,
    Physics,
}

impl Table {
    pub fn statement(self, name: &str) -> &'static Stmt {
        match self {
            Table::Board => crate::table::statement(name),
            Table::Physics => crate::physics::statement(name),
        }
    }
}

/// What a physics file records beside the design's requirements, board, planes and bridges.
#[derive(Default)]
pub(crate) struct PhysicsState {
    pub nets: Vec<StatedNet>,
    pub gaps: Vec<Gap>,
    pub record: Option<Record>,
    pub angles: Option<Angles>,
    pub statements: Vec<pcbc_model::Statement>,
}

pub(crate) struct Shared {
    /// The board file's directory: every relative path is resolved from it, and every read is recorded relative to it.
    pub root: PathBuf,
    pub reads: RefCell<ReadLog>,
    pub design: RefCell<Design>,
    pub modules: RefCell<HashMap<String, FrozenModule>>,
    pub loading: RefCell<Vec<String>>,
    /// How many requirements have taken each base id (`Path(5V:L1.2>C1.1)`), for the `#n` suffix.
    pub ids: RefCell<BTreeMap<String, usize>>,
    /// Net name → its index in `design.nets`, and part key → its index in `design.library`: loading is linear in
    /// the board.
    pub net_index: RefCell<BTreeMap<String, usize>>,
    pub part_index: RefCell<BTreeMap<String, usize>>,
    pub table: Table,
    pub board_globals: Globals,
    pub physics_globals: Globals,
    pub part_globals: Globals,
    /// What a physics file records (`Table::Physics`).
    pub physics: RefCell<PhysicsState>,
    /// What `schematic.core.star` records (`Mode::SchCore`).
    pub sch: RefCell<pcbc_model::sch::SchCore>,
    /// What `layout.core.star` records (`Mode::LayoutCore`).
    pub layout: RefCell<pcbc_model::layout::LayoutCore>,
    /// Each file's `LCSC Part`, by path, once read: the search for a part's JLC land reads every land under
    /// `components/`, so a library of n entries would otherwise parse each land n times.
    pub lcsc_parts: RefCell<HashMap<PathBuf, Option<String>>>,
    /// Each directory's entries, by path, once listed: the same search lists every directory under `components/` for
    /// each entry.
    pub dirs: RefCell<HashMap<PathBuf, Rc<Vec<Listed>>>>,
}

/// One name a directory lists, and whether it is a directory itself (not following a symlink).
pub(crate) struct Listed {
    pub name: String,
    pub dir: bool,
}

/// The message of an error whose fact is already recorded: whoever catches it records nothing more.
pub(crate) const RECORDED: &str = "pcbc: stopped at a fact already recorded";

/// A Starlark span as a fact's `Span` (1-based line and column).
pub(crate) fn span_of(loc: &FileSpan) -> Span {
    let r = loc.resolve_span();
    Span::new(loc.filename(), r.begin.line as u32 + 1, r.begin.column as u32 + 1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Board,
    /// The top physics file, by its name as facts cite it.
    Physics(String),
    Library(String),
    Part,
    /// `schematic.core.star`: only the schematic's decisions (docs/rust-architecture.md §15).
    SchCore,
    /// `layout.core.star`: only the placement's decisions (docs/rust-architecture.md §18.2).
    LayoutCore,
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

pub(crate) use pcbc_model::sha256;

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

    /// A directory's entries in name order, listed once per load; Err with the system's message.
    pub fn list(&self, dir: &Path) -> Result<Rc<Vec<Listed>>, String> {
        if let Some(known) = self.dirs.borrow().get(dir) {
            return Ok(known.clone());
        }
        let mut found: Vec<Listed> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|e| e.ok())
            .map(|e| Listed { name: e.file_name().to_string_lossy().into_owned(), dir: e.file_type().is_ok_and(|t| t.is_dir()) })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let found = Rc::new(found);
        self.dirs.borrow_mut().insert(dir.to_path_buf(), found.clone());
        Ok(found)
    }

    /// A land's or symbol's `LCSC Part`, read once per load (the read recorded as any read is).
    pub fn lcsc_part(&self, path: &Path) -> Option<String> {
        if let Some(known) = self.lcsc_parts.borrow().get(path) {
            return known.clone();
        }
        let found = self.read(path).ok().and_then(|t| pcbc_kicad::lcsc_part(&t));
        self.lcsc_parts.borrow_mut().insert(path.to_path_buf(), found.clone());
        found
    }

    pub fn resolve(&self, rel: &str) -> PathBuf {
        normalize(&self.root.join(rel))
    }

    /// The library entry of a part key, if loaded.
    pub fn part_def(&self, key: &str) -> Option<pcbc_model::PartDef> {
        let i = *self.part_index.borrow().get(key)?;
        self.design.borrow().library.get(i).cloned()
    }

    pub fn has_part(&self, key: &str) -> bool {
        self.part_index.borrow().contains_key(key)
    }

    /// Add a library entry (the caller holds no borrow of the design).
    pub fn add_part(&self, design: &mut Design, def: pcbc_model::PartDef) {
        self.part_index.borrow_mut().insert(def.key.clone(), design.library.len());
        design.library.push(def);
    }

    pub fn fact(&self, fact: Fact) {
        self.design.borrow_mut().load_facts.push(fact);
    }

    /// Record a directory listing that chose a file, so the stamp changes when the choice could.
    pub fn record_listing(&self, dir: &Path, ext: &str, names: &[String]) {
        let key = format!("{}/*{ext}", display_path(&self.root, dir));
        self.reads.borrow_mut().insert(key, sha256(names.join("\n").as_bytes()));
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

    /// Run one builtin: copy the arguments out, bind them to the statement, and build. A statement that does not bind
    /// or build is a fact on its line; evaluation goes on, except where nothing can be handed back (a value builder,
    /// or `Component()` in part.star), which stops it.
    pub fn run<'v>(
        &self,
        eval: &mut Evaluator<'v, '_, '_>,
        name: &str,
        positional: &[Value<'v>],
        named: &[(String, Value<'v>)],
    ) -> starlark::Result<Value<'v>> {
        let stmt = self.shared.table.statement(name);
        let (at, trace) = site(eval);
        if self.shared.table == Table::Physics {
            match (&self.mode, stmt.role) {
                (Mode::Part, _) => {}
                (_, Role::PartFile) => {
                    return Err(other(format!(
                        "{name}() is part.star's; the part library is every components/**/part.star beside the physics file"
                    )));
                }
                (Mode::Library(file), Role::Net | Role::Requirement | Role::Board | Role::Record) => {
                    return Err(other(format!(
                        "{file}: {name}() at the top level of a loaded file; a loaded file defines values and functions, and the physics file states the requirements"
                    )));
                }
                (Mode::Physics(top), Role::Record) if at.file != *top => {
                    return Err(other(format!(
                        "{}:{}: {name}() is the top physics file's own statement, written by `pcbc spec record` at the top of {top}; a loaded file's function may not state it",
                        at.file, at.line
                    )));
                }
                _ => {}
            }
        }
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
            (Mode::Board | Mode::Library(_) | Mode::SchCore | Mode::LayoutCore, Role::PartFile) => {
                return Err(other(format!("{name}() is part.star's; a board loads a part with part(\"dir\")")));
            }
            (Mode::Library(file), Role::Schematic) => {
                return Err(other(format!(
                    "{file}: {name}() at the top level of a loaded file; a loaded file defines values and functions, and schematic.core.star states the sheet's decisions"
                )));
            }
            (Mode::Library(file), Role::Layout) => {
                return Err(other(format!(
                    "{file}: {name}() at the top level of a loaded file; a loaded file defines values and functions, and layout.core.star states the placement's decisions"
                )));
            }
            (Mode::Board, Role::Layout) => {
                let f = Fact::error(
                    "lang.layout_in_board",
                    format!("{name}() is placement; the board file holds the circuit and its physics, and the placement's decisions are layout.core.star's, beside it"),
                )
                .at(Some(at))
                .trace(trace);
                self.shared.fact(f);
                return Ok(Value::new_none());
            }
            (Mode::SchCore, Role::Layout) => {
                let f = Fact::error(
                    "lang.layout_in_schematic",
                    format!("{name}() is placement; schematic.core.star holds the sheet's decisions, and the placement's are layout.core.star's"),
                )
                .at(Some(at))
                .trace(trace);
                self.shared.fact(f);
                return Ok(Value::new_none());
            }
            (Mode::LayoutCore, Role::Circuit | Role::Requirement | Role::Board) => {
                let f = Fact::error(
                    "lang.board_in_layout",
                    format!("{name}() is the board file's; layout.core.star holds the placement's decisions only (Place, Keepout, Outline, Fiducial)"),
                )
                .at(Some(at))
                .trace(trace);
                self.shared.fact(f);
                return Ok(Value::new_none());
            }
            (Mode::LayoutCore, Role::Schematic) => {
                let f = Fact::error(
                    "lang.schematic_in_layout",
                    format!("{name}() is the sheet's; schematic.core.star holds it, and layout.core.star the placement's decisions"),
                )
                .at(Some(at))
                .trace(trace);
                self.shared.fact(f);
                return Ok(Value::new_none());
            }
            (Mode::Board, Role::Schematic) => {
                let f = Fact::error(
                    "lang.schematic_in_board",
                    format!("{name}() is schematic layout; the board file holds the circuit and its physics, and the sheet's decisions are schematic.core.star's, beside it"),
                )
                .at(Some(at))
                .trace(trace);
                self.shared.fact(f);
                return Ok(Value::new_none());
            }
            (Mode::SchCore, Role::Circuit | Role::Requirement | Role::Board) => {
                let f = Fact::error(
                    "lang.board_in_schematic",
                    format!("{name}() is the board file's; schematic.core.star holds the sheet's decisions only (SchSheet, SchNet, SchRegion, SchPlace, SchText, SchLabel, SchPower)"),
                )
                .at(Some(at))
                .trace(trace);
                self.shared.fact(f);
                return Ok(Value::new_none());
            }
            _ => {}
        }
        let positional: Vec<Lit> = positional.iter().map(|v| lit(*v)).collect();
        let named: Vec<(String, Lit)> = named.iter().map(|(k, v)| (k.clone(), lit(*v))).collect();
        if self.shared.table == Table::Physics && matches!(stmt.role, Role::Net | Role::Requirement | Role::Board) {
            self.shared.physics.borrow_mut().statements.push(pcbc_model::Statement {
                statement: stmt.name.to_string(),
                at: at.clone(),
                trace: trace.clone(),
                written: named.iter().filter(|(k, _)| k != "source").map(|(k, _)| k.clone()).collect(),
                source: named.iter().find(|(k, _)| k == "source").and_then(|(_, v)| v.as_str()).map(str::to_string),
            });
        }
        let stops = matches!(stmt.role, Role::Value | Role::PartFile | Role::Record);
        let refuse = |code: &str, message: String| -> starlark::Result<()> {
            let mut f = Fact::error(code, message).at(Some(at.clone())).trace(trace.clone());
            if stmt.role == Role::Board {
                f = f.subject(Subject::Board);
            } else if matches!(stmt.role, Role::Requirement | Role::Net) {
                f = f.subject(Subject::Spec { statement: stmt.name.to_string() });
            }
            self.shared.fact(f);
            if stops {
                Err(other(RECORDED))
            } else {
                Ok(())
            }
        };
        let first = positional.first().and_then(Lit::as_str).map(|s| s.trim().to_string());
        let written: Vec<String> = positional.iter().filter_map(Lit::as_str).map(|s| s.trim().to_string()).collect();
        let kind_word = named.iter().find(|(k, _)| k == "kind").and_then(|(_, v)| v.as_str().map(str::to_string));
        let bound = match bind(stmt, positional, named) {
            Ok(b) => b,
            Err(e) => {
                refuse(e.code, e.message)?;
                // A net statement that does not bind still states its nets, so none is unstated a second time.
                if self.shared.table == Table::Physics {
                    if stmt.role == Role::Net {
                        build::state(self, stmt.name, &written, kind_word.as_deref(), &at, &trace);
                    }
                    return Ok(Value::new_none());
                }
                // A net declaration that does not bind still names its net, so every use of it is not refused again.
                if let (Some(net), Some(kind)) = (first.filter(|n| !n.is_empty()), declared_kind(name)) {
                    build::declare(self, &net, kind, at.clone());
                    return Ok(eval.heap().alloc(net));
                }
                return Ok(Value::new_none());
            }
        };
        let ret = match build::statement(self, &bound, at.clone(), trace.clone()) {
            Ok(r) => r,
            Err(e) => {
                refuse(e.code, e.message)?;
                return Ok(Value::new_none());
            }
        };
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

/// The kind a net declaration statement gives, or None for any other statement.
fn declared_kind(name: &str) -> Option<NetKind> {
    match name {
        "Net" => Some(NetKind::Signal),
        "Power" => Some(NetKind::Power),
        "Ground" => Some(NetKind::Ground),
        _ => None,
    }
}

pub(crate) fn other(message: impl Into<String>) -> starlark::Error {
    starlark::Error::new_other(anyhow::anyhow!(message.into()))
}

/// The statement's own line, and the call chain above it when it ran inside a loaded helper (innermost first).
pub(crate) fn site(eval: &Evaluator<'_, '_, '_>) -> (Span, Vec<Span>) {
    let mut spans: Vec<Span> =
        eval.call_stack().frames.iter().filter_map(|f| f.location.as_ref()).map(span_of).collect();
    if let Some(top) = eval.call_stack_top_location() {
        let span = span_of(&top);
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
        return Lit::Stack(s.clone());
    }
    if v.downcast_ref::<NoConnectValue>().is_some() {
        return Lit::NoConnect;
    }
    if v.downcast_ref::<GapValue>().is_some() {
        return Lit::Gap;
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
    let globals = match (&mode, shared.table) {
        (Mode::Part, _) => &shared.part_globals,
        (_, Table::Board) => &shared.board_globals,
        (_, Table::Physics) => &shared.physics_globals,
    };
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

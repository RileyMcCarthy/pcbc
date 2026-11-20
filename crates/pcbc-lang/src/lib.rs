//! The board language: Starlark (`starlark-rust`) → the design model (docs/rust-architecture.md §3, §8).
//!
//! `load_board` never fails: whatever stops evaluation (a syntax error, a part that does not load, a `load()` cycle)
//! becomes a fact with its file and line, and the design holds everything recorded up to it.

mod build;
mod builtins;
mod ctx;
pub mod edit;
mod layout;
pub mod lit;
pub mod physics;
mod sch;
mod stdlib;
pub mod table;
mod values;

use ctx::{display_path, evaluate, normalize, span_of, Loader, Mode, Shared, Table, RECORDED};
use pcbc_model::{Design, Fact, Span};
use starlark::environment::GlobalsBuilder;
use starlark::eval::FileLoader;
use starlark::values::ValueLike;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

pub use layout::{layout_from_text, load_layout, LayoutLoad, CORE_FILE as LAYOUT_CORE_FILE};
pub use sch::{load_schematic, SchLoad};
pub use stdlib::file as stdlib_file;
pub use stdlib::{fiducial_land, footprint as stdlib_footprint};
pub use stdlib::names as stdlib_names;

pub(crate) fn shared(root: &Path, source: String) -> Rc<Shared> {
    shared_in(root, source, Table::Board)
}

/// A load's shared state, its files evaluated against `table`.
pub(crate) fn shared_in(root: &Path, source: String, table: Table) -> Rc<Shared> {
    Rc::new(Shared {
        root: root.to_path_buf(),
        reads: RefCell::new(Default::default()),
        design: RefCell::new(Design { source, ..Design::default() }),
        modules: RefCell::new(HashMap::new()),
        loading: RefCell::new(Vec::new()),
        ids: RefCell::new(Default::default()),
        net_index: RefCell::new(Default::default()),
        part_index: RefCell::new(Default::default()),
        table,
        board_globals: GlobalsBuilder::standard().with(builtins::board_builtins).with(builtins::board_values).build(),
        physics_globals: GlobalsBuilder::standard().with(builtins::physics_builtins).build(),
        part_globals: GlobalsBuilder::standard().with(builtins::part_builtins).build(),
        physics: RefCell::new(Default::default()),
        sch: RefCell::new(Default::default()),
        layout: RefCell::new(Default::default()),
        lcsc_parts: RefCell::new(HashMap::new()),
        dirs: RefCell::new(HashMap::new()),
    })
}

/// Load a board file and every file it names.
pub fn load_board(path: &Path) -> Design {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    let full = normalize(&full);
    let root = full.parent().map(Path::to_path_buf).unwrap_or_default();
    let shared = shared(&root, path.display().to_string());
    let name = display_path(&root, &full);
    match shared.read(&full) {
        Err(e) => {
            shared.fact(Fact::error("load.read", e).subject(pcbc_model::Subject::File { path: name.clone() }));
            shared.design.borrow_mut().stopped = true;
        }
        Ok(text) => {
            if let Err(e) = evaluate(&shared, &name, text, Mode::Board, |_, _| Ok(())) {
                // A builder that stopped evaluation has recorded its own fact.
                if !e.to_string().contains(RECORDED) {
                    shared.fact(starlark_fact(&e, &name));
                }
                shared.design.borrow_mut().stopped = true;
            }
        }
    }
    let mut design = shared.design.replace(Design::default());
    design.reads = shared.reads.borrow().clone();
    design
}

/// Load a physics file (`<stem>.physics.star`, docs/rust-architecture.md §32.2) and every file it loads, against the
/// physics table. Like `load_board` it never fails: what stops evaluation is a fact at its line, and the physics holds
/// everything recorded up to it.
pub fn load_physics(path: &Path) -> pcbc_model::Physics {
    physics_at(path, None)
}

/// Load `text` as the physics file at `path` would load (its loads found beside it, its name and read as that file's),
/// without reading or writing the file: what an edit would give before it is written (§34.3.4's `edit.invalid`).
pub fn load_physics_text(path: &Path, text: &str) -> pcbc_model::Physics {
    physics_at(path, Some(text))
}

fn physics_at(path: &Path, text: Option<&str>) -> pcbc_model::Physics {
    let full = normalize(&absolute(path));
    let root = full.parent().map(Path::to_path_buf).unwrap_or_default();
    let shared = shared_in(&root, path.display().to_string(), Table::Physics);
    let name = display_path(&root, &full);
    let read = match text {
        Some(t) => {
            shared.reads.borrow_mut().insert(name.clone(), pcbc_model::sha256(t.as_bytes()));
            Ok(t.to_string())
        }
        None => shared.read(&full),
    };
    match read {
        Err(e) => {
            shared.fact(Fact::error("load.read", e).subject(pcbc_model::Subject::File { path: name.clone() }));
            shared.design.borrow_mut().stopped = true;
        }
        Ok(text) => {
            if let Err(e) = evaluate(&shared, &name, text, Mode::Physics(name.clone()), |_, _| Ok(())) {
                if !e.to_string().contains(RECORDED) {
                    shared.fact(starlark_fact(&e, &name));
                }
                shared.design.borrow_mut().stopped = true;
            }
        }
    }
    let design = shared.design.replace(Design::default());
    let state = shared.physics.replace(Default::default());
    let reads = shared.reads.borrow().clone();
    pcbc_model::Physics {
        file: name,
        nets: state.nets,
        board: design.board,
        planes: design.planes,
        bridges: design.bridges,
        spec: design.spec,
        angles: state.angles,
        record: state.record,
        gaps: state.gaps,
        statements: state.statements,
        facts: design.load_facts,
        reads,
        stopped: design.stopped,
    }
}

/// Load the part library beside a physics file (§32.3.2): every `components/**/part.star` under `dir`, in path
/// order, each evaluated and proven as `part()` does. An entry is found by its key, never by its directory's name; a
/// `part.star` that does not evaluate is `part.load` on its file.
pub fn load_library(dir: &Path) -> pcbc_model::Library {
    let root = normalize(&absolute(dir));
    let shared = shared(&root, root.display().to_string());
    let mut found = Vec::new();
    let mut todo = vec![root.join("components")];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if p.file_name().is_some_and(|n| n == "part.star") {
                found.push(d.clone());
            }
        }
    }
    found.sort();
    for d in found {
        if let Err(e) = build::entry(&shared, &d) {
            if !e.contains(RECORDED) {
                let key = display_path(&root, &d);
                let file = format!("{key}/part.star");
                shared.fact(
                    Fact::error("part.load", format!("{file}: {}", e.trim()))
                        .at(Some(Span::new(file, 1, 1)))
                        .subject(pcbc_model::Subject::Library { part: key }),
                );
            }
        }
    }
    let design = shared.design.replace(Design::default());
    let reads = shared.reads.borrow().clone();
    pcbc_model::Library { parts: design.library, facts: design.load_facts, reads }
}

fn absolute(path: &Path) -> std::path::PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    }
}

/// Load one part directory on its own (`pcbc part pins <dir>`): a design holding only that part's library entry, the
/// facts its files give, and the reads. `path` is the directory (or its `part.star`).
pub fn load_part(path: &Path) -> Design {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    let mut dir = normalize(&full);
    if dir.extension().is_some_and(|e| e == "star") {
        dir.pop();
    }
    let root = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let shared = shared(&root, path.display().to_string());
    let rel = display_path(&root, &dir);
    // The one statement a part needs, evaluated as a board line: the same loader, facts and read log as a board's.
    let text = format!("part({rel:?})\n");
    if let Err(e) = evaluate(&shared, "<part>", text, Mode::Board, |_, _| Ok(())) {
        if !e.to_string().contains(RECORDED) {
            shared.fact(starlark_fact(&e, "<part>"));
        }
        shared.design.borrow_mut().stopped = true;
    }
    let mut design = shared.design.replace(Design::default());
    design.reads = shared.reads.borrow().clone();
    design
}

/// What each standard-library file exports, as data: every public name and its value (a fab profile with every
/// number and its source, a standard's dict), so the AI reads the library from the binary it runs.
pub fn stdlib_exports() -> Vec<serde_json::Value> {
    let shared = shared(Path::new("."), String::new());
    let loader = Loader { shared: shared.clone() };
    stdlib::names()
        .into_iter()
        .map(|path| {
            let exports: Vec<serde_json::Value> = match loader.load(&path) {
                Err(e) => vec![serde_json::json!({ "error": e.to_string() })],
                Ok(module) => {
                    let mut names: Vec<String> = module.names().map(|n| n.as_str().to_string()).collect();
                    names.sort();
                    names
                        .into_iter()
                        .filter_map(|n| {
                            let v = module.get(&n).ok()?;
                            let value = v.value();
                            if let Some(f) = value.downcast_ref::<values::FabValue>() {
                                return Some(serde_json::json!({ "name": n, "type": "Fab", "value": serde_json::to_value(&*f.0).ok()? }));
                            }
                            let json = value.to_json_value().ok()?;
                            Some(serde_json::json!({ "name": n, "type": value.get_type(), "value": json }))
                        })
                        .collect()
                }
            };
            serde_json::json!({ "path": path, "exports": exports })
        })
        .collect()
}

/// A Starlark error as a fact: its own span when it has one, else the innermost frame of its call stack.
pub(crate) fn starlark_fact(e: &starlark::Error, file: &str) -> Fact {
    let span = e.span().map(span_of);
    let span = span.or_else(|| e.call_stack().frames.iter().rev().find_map(|f| f.location.as_ref()).map(span_of));
    let message = e.without_diagnostic().to_string();
    let message = message.trim().to_string();
    let f = match e.kind() {
        starlark::ErrorKind::Parser(_) => Fact::error("load.syntax", message),
        _ => Fact::error("load.eval", message),
    };
    f.at(span.or_else(|| Some(Span::new(file, 0, 0))))
}

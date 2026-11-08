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
mod sch;
mod stdlib;
pub mod table;
mod values;

use ctx::{display_path, evaluate, normalize, span_of, Loader, Mode, Shared, RECORDED};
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
    Rc::new(Shared {
        root: root.to_path_buf(),
        reads: RefCell::new(Default::default()),
        design: RefCell::new(Design { source, ..Design::default() }),
        modules: RefCell::new(HashMap::new()),
        loading: RefCell::new(Vec::new()),
        ids: RefCell::new(Default::default()),
        net_index: RefCell::new(Default::default()),
        part_index: RefCell::new(Default::default()),
        board_globals: GlobalsBuilder::standard().with(builtins::board_builtins).with(builtins::board_values).build(),
        part_globals: GlobalsBuilder::standard().with(builtins::part_builtins).build(),
        sch: RefCell::new(Default::default()),
        layout: RefCell::new(Default::default()),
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

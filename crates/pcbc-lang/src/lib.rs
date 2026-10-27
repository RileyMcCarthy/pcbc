//! The board language: Starlark (`starlark-rust`) → the design model (docs/rust-architecture.md §3, §8).
//!
//! `load_board` never fails: whatever stops evaluation (a syntax error, a part that does not load, a `load()` cycle)
//! becomes a fact with its file and line, and the design holds everything recorded up to it.

mod build;
mod builtins;
mod ctx;
pub mod lit;
mod stdlib;
pub mod table;
mod values;

use ctx::{display_path, evaluate, normalize, Mode, Shared};
use pcbc_model::{Design, Fact, Span};
use starlark::environment::GlobalsBuilder;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

pub use stdlib::names as stdlib_names;

/// Load a board file and every file it names.
pub fn load_board(path: &Path) -> Design {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    let full = normalize(&full);
    let root = full.parent().map(Path::to_path_buf).unwrap_or_default();
    let shared = Rc::new(Shared {
        root: root.clone(),
        reads: RefCell::new(Default::default()),
        design: RefCell::new(Design { source: path.display().to_string(), ..Design::default() }),
        modules: RefCell::new(HashMap::new()),
        loading: RefCell::new(Vec::new()),
        board_globals: GlobalsBuilder::standard().with(builtins::board_builtins).build(),
        part_globals: GlobalsBuilder::standard().with(builtins::part_builtins).build(),
    });
    let name = display_path(&root, &full);
    match shared.read(&full) {
        Err(e) => shared.fact(Fact::error("load.read", e).subject(pcbc_model::Subject::File { path: name.clone() })),
        Ok(text) => {
            if let Err(e) = evaluate(&shared, &name, text, Mode::Board, |_, _| Ok(())) {
                shared.fact(starlark_fact(&e, &name));
            }
        }
    }
    let mut design = shared.design.replace(Design::default());
    design.reads = shared.reads.borrow().clone();
    design
}

/// A Starlark error as a fact: its own span when it has one, else the innermost frame of its call stack.
fn starlark_fact(e: &starlark::Error, file: &str) -> Fact {
    let span = e.span().map(|s| {
        let r = s.resolve_span();
        Span::new(s.filename(), r.begin.line as u32 + 1, r.begin.column as u32 + 1)
    });
    let span = span.or_else(|| {
        e.call_stack().frames.iter().rev().find_map(|f| f.location.as_ref()).map(|s| {
            let r = s.resolve_span();
            Span::new(s.filename(), r.begin.line as u32 + 1, r.begin.column as u32 + 1)
        })
    });
    let message = e.without_diagnostic().to_string();
    let code = match e.kind() {
        starlark::ErrorKind::Parser(_) => "load.syntax",
        _ => "load.eval",
    };
    Fact::error(code, message.trim().to_string()).at(span.or_else(|| Some(Span::new(file, 0, 0))))
}

/// The stamp of a stage that read `reads`: sha-256 over the stage, the pcbc version and every read in path order.
pub fn stamp(stage: &str, reads: &pcbc_model::ReadLog) -> pcbc_model::Stamp {
    let version = env!("CARGO_PKG_VERSION").to_string();
    let mut text = format!("{stage}\n{version}\n");
    for (path, sha) in reads {
        text.push_str(&format!("{path} {sha}\n"));
    }
    pcbc_model::Stamp {
        stage: stage.into(),
        pcbc_version: version,
        reads: reads.clone(),
        sha: ctx::sha256(text.as_bytes()),
    }
}

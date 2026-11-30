//! The builtins, registered from the language table: each statement is one value whose call goes through the binder
//! (`table.rs`, `lit.rs`) and the builder (`build.rs`), so a builtin holds no rule of its own and a statement the table
//! lists is one the board can call.

use crate::ctx::Ctx;
use crate::table::{Role, DROPPED, STATEMENTS};
use crate::values::{GapValue, NoConnectValue};
use allocative::Allocative;
use starlark::any::ProvidesStaticType;
use starlark::environment::GlobalsBuilder;
use starlark::eval::{Arguments, Evaluator};
use starlark::starlark_simple_value;
use starlark::values::{NoSerialize, StarlarkValue, Value};
use starlark_derive::starlark_value;
use std::fmt;

/// One statement of the language, callable from Starlark.
#[derive(Debug, ProvidesStaticType, NoSerialize, Allocative)]
pub(crate) struct Statement {
    #[allocative(skip)]
    name: &'static str,
}
starlark_simple_value!(Statement);

impl fmt::Display for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)
    }
}

#[starlark_value(type = "statement")]
impl<'v> StarlarkValue<'v> for Statement {
    fn invoke(
        &self,
        _me: Value<'v>,
        args: &Arguments<'v, '_>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let heap = eval.heap();
        let positional: Vec<Value<'v>> = args.positions(heap)?.collect();
        let named: Vec<(String, Value<'v>)> =
            args.names_map()?.into_iter().map(|(k, v)| (k.as_str().to_string(), v)).collect();
        Ctx::of(eval)?.run(eval, self.name, &positional, &named)
    }
}

/// A statement the language drops (`table::DROPPED`): calling it is a fact naming why, at its line.
#[derive(Debug, ProvidesStaticType, NoSerialize, Allocative)]
pub(crate) struct Dropped {
    #[allocative(skip)]
    name: &'static str,
    #[allocative(skip)]
    why: &'static str,
}
starlark_simple_value!(Dropped);

impl fmt::Display for Dropped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)
    }
}

#[starlark_value(type = "dropped_statement")]
impl<'v> StarlarkValue<'v> for Dropped {
    fn invoke(
        &self,
        _me: Value<'v>,
        _args: &Arguments<'v, '_>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (at, trace) = crate::ctx::site(eval);
        let f = pcbc_model::Fact::error(
            "lang.dropped",
            format!("{}() is not in pcbc's language: {} (pcbc lang lists what is)", self.name, self.why),
        )
        .at(Some(at))
        .trace(trace);
        Ctx::of(eval)?.shared.fact(f);
        Ok(Value::new_none())
    }
}

/// The board file's (and its helpers') globals: every statement. `Component()` is among them only so that calling it
/// from a board is a fact naming where it belongs.
pub(crate) fn board_builtins(builder: &mut GlobalsBuilder) {
    for s in STATEMENTS {
        builder.set(s.name, Statement { name: s.name });
    }
    for (name, why) in DROPPED {
        builder.set(name, Dropped { name, why });
    }
}

/// The board's named values: `NC`, a pin left unconnected on purpose.
pub(crate) fn board_values(builder: &mut GlobalsBuilder) {
    builder.set("NC", NoConnectValue);
}

/// part.star's globals: `Component()` only.
pub(crate) fn part_builtins(builder: &mut GlobalsBuilder) {
    for s in STATEMENTS.iter().filter(|s| s.role == Role::PartFile) {
        builder.set(s.name, Statement { name: s.name });
    }
}

/// The physics file's (and its helpers') globals: every statement of the physics table, and `GAP`.
pub(crate) fn physics_builtins(builder: &mut GlobalsBuilder) {
    for s in crate::physics::STATEMENTS {
        builder.set(s.name, Statement { name: s.name });
    }
    builder.set("GAP", GapValue);
}

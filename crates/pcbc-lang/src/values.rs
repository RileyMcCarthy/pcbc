//! The Starlark values pcbc hands back to a board: a loaded part (callable to place one), a fab profile, a stack
//! layer, and a `Component()` inside `part.star`. Each is a plain Rust value; nothing in it refers to the heap.

use crate::ctx::Ctx;
use allocative::Allocative;
use pcbc_model::{FabProfile, Span, StackItem};
use starlark::any::ProvidesStaticType;
use starlark::eval::{Arguments, Evaluator};
use starlark::starlark_simple_value;
use starlark::values::{NoSerialize, StarlarkValue, Value};
use starlark_derive::starlark_value;
use std::fmt;

/// `part("components/TI/TPS54202DDCR")`: call it as `U1("U1", VIN=VIN, ...)` to place one.
#[derive(Debug, ProvidesStaticType, NoSerialize, Allocative)]
pub struct PartValue {
    pub key: String,
    pub name: String,
}
starlark_simple_value!(PartValue);

impl fmt::Display for PartValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "part({:?})", self.key)
    }
}

#[starlark_value(type = "part")]
impl<'v> StarlarkValue<'v> for PartValue {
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
        Ctx::of(eval)?.place(eval, &self.key, &positional, &named)?;
        Ok(Value::new_none())
    }
}

/// `Fab(...)`: a fab profile.
#[derive(Debug, ProvidesStaticType, NoSerialize, Allocative)]
pub struct FabValue(#[allocative(skip)] pub Box<FabProfile>);
starlark_simple_value!(FabValue);

impl fmt::Display for FabValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fab({:?})", self.0.name)
    }
}

#[starlark_value(type = "Fab")]
impl<'v> StarlarkValue<'v> for FabValue {}

/// `Copper(...)` / `Dielectric(...)`: one layer of a stack, with its own `source=` when it gives one (`Fab()` gives
/// every number its source when the profile is built).
#[derive(Debug, Clone, PartialEq, ProvidesStaticType, NoSerialize, Allocative)]
pub struct StackValue {
    #[allocative(skip)]
    pub item: StackItem,
    pub cite: Option<String>,
}
starlark_simple_value!(StackValue);

impl fmt::Display for StackValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.item {
            StackItem::Copper { layer, thickness } => write!(f, "Copper({layer:?}, {})", thickness.value),
            StackItem::Dielectric { material, thickness, dk } => {
                write!(f, "Dielectric({material:?}, {}, dk={})", thickness.value, dk.value)
            }
        }
    }
}

/// `NC`: binds a pin to nothing, on purpose, on one instance (`IO18 = NC`).
#[derive(Debug, ProvidesStaticType, NoSerialize, Allocative)]
pub struct NoConnectValue;
starlark_simple_value!(NoConnectValue);

impl fmt::Display for NoConnectValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NC")
    }
}

#[starlark_value(type = "NoConnect")]
impl<'v> StarlarkValue<'v> for NoConnectValue {}

/// `GAP`: a required value owed, not yet decided (docs/rust-architecture.md §32.2.6). It has no operations: arithmetic
/// on it is Starlark's own error.
#[derive(Debug, ProvidesStaticType, NoSerialize, Allocative)]
pub struct GapValue;
starlark_simple_value!(GapValue);

impl fmt::Display for GapValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GAP")
    }
}

#[starlark_value(type = "GAP")]
impl<'v> StarlarkValue<'v> for GapValue {}

#[starlark_value(type = "StackLayer")]
impl<'v> StarlarkValue<'v> for StackValue {}

/// `Component(...)` in `part.star`: the declared fields, before the symbol and footprint are read.
#[derive(Debug, Clone, Default)]
pub struct ComponentSpec {
    pub name: String,
    pub prefix: String,
    pub device: Option<pcbc_model::Device>,
    pub mpn: String,
    pub manufacturer: String,
    pub lcsc: Option<String>,
    pub value: Option<String>,
    pub symbol: Option<String>,
    pub footprint: Option<String>,
    pub body_mm: Option<(f64, f64)>,
    pub optional_pins: Vec<String>,
    pub symmetric: Option<Vec<u32>>,
    pub spice_model: Option<String>,
    pub ratings: pcbc_model::Ratings,
    /// Pin name → role word, from the datasheet.
    pub pin_roles: Vec<(String, String)>,
    pub roles_cite: Option<String>,
    pub at: Option<Span>,
}

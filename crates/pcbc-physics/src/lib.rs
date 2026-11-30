//! The formulas pcbc evaluates, each a pure function with its citation and its known-answer tests (docs/rust-
//! architecture.md §18.1). Nothing here reads a design: the stages choose the inputs and record them. Compile sizes
//! with `ampacity`, `clearance` and `impedance`; place (step 4) and verify (step 6) estimate a current loop with the one
//! `inductance::loop_inductance`.

pub mod ampacity;
pub mod clearance;
mod dd;
pub mod impedance;
pub mod inductance;
pub mod loop_measure;

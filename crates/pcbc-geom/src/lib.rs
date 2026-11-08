//! Geometry on integer nanometres, shared by the place stage and the copper judge (docs/rust-architecture.md §24.3):
//! exact predicates over swept convex shapes (`exact`), and the uniform-bins index every legality question goes
//! through (`bins`). Pure: no I/O.

pub mod bins;
pub mod exact;

pub use bins::Bins;
pub use exact::{Core, Pt, Shape};

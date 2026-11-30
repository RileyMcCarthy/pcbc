//! Geometry on integer nanometres, shared by the place stage and the copper judge (docs/rust-architecture.md §24.3,
//! §25.5): exact predicates over swept convex shapes (`exact`), regions read even-odd (`polygon`), where two shapes
//! touch and how far that reaches outside a region (`contact`), how much of a centre line runs inside a region (`clip`), an arc as chords (`arc`), a net's span (`span`), and the uniform-bins index
//! every legality question goes through (`bins`). Pure: no I/O.

pub mod arc;
pub mod bins;
pub mod clip;
pub mod contact;
pub mod exact;
pub mod polygon;
pub mod span;

pub use bins::Bins;
pub use contact::Contact;
pub use exact::{Core, Pt, Shape};
pub use polygon::Polygon;

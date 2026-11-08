//! The copper judge (docs/rust-architecture.md §24.4): pure, milliseconds per question. It reads the placed board
//! (`pcbc_model::placed::PlacedBoard`), the AI's copper (`layout.core.star`'s Track and Via lines), the compiled record
//! and the fab profile, and says everything about the copper as facts: clearance per net pair, holes, the edge, rule
//! areas, every leg 0/45/90, the bend, straight pad entry, widths and necks, layers, vias per layer change and the
//! budget, the junction and tee rules, slivers, and what is open. Incremental: an edit re-judges only what it touches,
//! and equals a full judgement. It also writes the copper's KiCad rules (`dru`) and the copper verdicts (`verdicts`).

pub mod draw;
pub mod dru;
pub mod judge;
pub mod lines;
pub mod numbers;
pub mod scene;
pub mod topology;
pub mod verdicts;

pub use judge::{Change, Judge};
pub use scene::{resolve, Copper, RTrack, RVia};
pub use topology::{LinkState, Open};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod draw_tests;

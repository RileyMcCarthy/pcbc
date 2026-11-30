//! The copper judge (docs/rust-architecture.md §24.4, §25.5–§25.6): pure, milliseconds per question. It reads a board
//! (`board::Board`: pcbc's own placed board, or a KiCad board a model edited, through `read`), its copper (the AI's
//! `layout.core.star` Track and Via lines, or the board's own tracks and vias), the compiled record and the fab
//! profile, and says everything about the copper as facts: clearance per net pair, holes, the edge, rule areas, every
//! leg 0/45/90, the bend, straight pad entry, widths and necks, layers, vias per layer change and the budget, the
//! junction and tee rules, slivers, and what is open. On a model's board it first infers which copper carries which
//! link (`links`). Incremental: an edit re-judges only what it touches, and equals a full judgement. It also writes the
//! copper's KiCad rules (`dru`) and the copper verdicts (`verdicts`).

pub mod board;
pub mod draw;
pub mod dru;
pub mod judge;
pub mod lines;
pub mod links;
pub mod numbers;
pub mod read;
pub mod scene;
pub mod topology;
pub mod verdicts;

pub use board::Board;
pub use judge::{Change, Judge};
pub use scene::{resolve, Copper, RArc, RTrack, RVia};
pub use topology::{LinkState, Open};

#[cfg(test)]
mod draw_tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod read_tests;
#[cfg(test)]
mod sheet_kit;
#[cfg(test)]
mod sheet_tests;
#[cfg(test)]
mod tests;

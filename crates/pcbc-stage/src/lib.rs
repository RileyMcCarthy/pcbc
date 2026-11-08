//! The stage pipeline (docs/rust-architecture.md §6): a stage run from its inputs to its outputs, facts and stamp,
//! and its files replaced whole. The pure stages (`pcbc-check`, `pcbc-compile`, `pcbc-sch`) compute; this crate reads
//! the board, runs the external judges a stage needs through `pcbc-ext`, and writes the files, so the command line
//! only prints and an AI session (step 8) calls the same functions.
//!
//! Step 3 brings the sheet (`sch`), step 4 the placement (`place`).

pub mod copper;
pub mod draw;
pub mod files;
pub mod place;
pub mod sch;

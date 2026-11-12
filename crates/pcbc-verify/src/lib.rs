//! `pcbc verify` (docs/rust-architecture.md §25): spec-and-verify over a KiCad project a model edits. The spec is
//! board.star; the project is judged, never trusted.
//!
//! - `full`: the two speeds. Fast reads the board as the model left it and judges it with its links inferred, on the
//!   saved fills; full adds the arbiter.
//! - The arbiter (§25.9): `project` (the `.kicad_pro` keys pcbc owns and their merge), `severities` (KiCad's DRC and
//!   ERC policy as pcbc compiles it), `rules` (the compiled `.kicad_dru`, Project and Run variants, the canary first),
//!   `copy` (the run copy, pcbc's inferred groups in place of the project's), `arbiter` (KiCad, or its recorded
//!   answers), `kicad` (KiCad's answers read back as facts, the refilled fills).
//! - The process (§25.10, §25.11): `record` (`pcbc.verify/1`, `open`, `unchecked`, the text output), `places` (where on
//!   the board a fact or measure stands), `lens` (`board.lines`), `baseline` (the commit gate).
//! - Drift (every difference between the project's own rules and settings and the compiled ones) is a fact and never
//!   changes a verdict: the arbiter's copy replaces what drifted.

pub mod arbiter;
pub mod baseline;
pub mod copy;
pub mod decide;
pub mod full;
pub mod hygiene;
pub mod kicad;
pub mod lens;
pub mod limits;
pub mod pair;
pub mod loops;
pub mod parity;
pub mod places;
pub mod project;
pub mod record;
pub mod raster;
pub mod rules;
pub mod severities;
pub mod under;
pub mod verdicts;
pub mod width;

pub use arbiter::{Arbiter, Kicad, Recorded, Recording, Run};
pub use full::{load, verify, Baseline, Judged, Mode, Options, Spec, Verified};

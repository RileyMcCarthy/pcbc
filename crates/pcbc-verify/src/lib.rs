//! `pcbc verify` (docs/rust-architecture.md §25, §32.8): spec-and-verify over a KiCad project a model edits. The spec
//! is the physics file; the project is judged, never trusted.
//!
//! - `verify`: the run. It reads the board as the model left it and judges it with its links inferred, on the saved
//!   fills; then the arbiter runs KiCad on its copy and the board is judged again on KiCad's refill. Without the
//!   pinned kicad-cli the verdicts are on the saved fills and the run is not ok (`arbiter.no_kicad`).
//! - The arbiter (§25.9) and the owner's project (§34.5): `project` (the `.kicad_pro` keys pcbc owns and their merge in
//!   the run copy; pcbc's namespace in the owner's project), `severities` (KiCad's DRC and ERC policy as pcbc compiles
//!   it), `rules` (the compiled rules, Project and Run variants, as one delimited block), `canary` (the rule that names
//!   in every DRC run what KiCad does not check), `under` (V9, and the rule area that carries a region into KiCad),
//!   `copy` (the run copy, pcbc's inferred groups in place of the project's), `arbiter` (KiCad, or its recorded
//!   answers), `kicad` (KiCad's answers read back as facts, the refilled fills).
//! - The process (§25.10, §25.11): `record` (`pcbc.verify/3`, `open`, `unchecked`, the text output), `places` (where on
//!   the board a fact or measure stands), `lens` (`board.lines`), `baseline` (the commit gate).
//! - Drift (each write compile would make into the project's namespace, a pcbc block absent or other than compiled,
//!   each exclusion) is a fact and never changes a verdict: the arbiter's copy states what drifted whole.

pub mod arbiter;
pub mod baseline;
pub mod canary;
pub mod copy;
pub mod decide;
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
pub mod verify;
pub mod width;

pub use arbiter::{Arbiter, Kicad, Recorded, Recording, Run};
pub use verify::{load, verify, Baseline, Judged, Options, Spec, Verified, PHASES};

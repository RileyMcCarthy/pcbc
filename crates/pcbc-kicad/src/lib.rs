//! KiCad text ⇄ values: the S-expression reader (with each list's bytes) and a value writer, exact decimals and
//! angles, the readers for symbols (pins, and the drawing the sheet needs), footprints (pads), a whole board as placed
//! (`pcb`, §25.3), a schematic as the circuit (`schematic`, §32.6) and KiCad's netlist export (`netlist`), a project's
//! files as values (`files`) and its project file (`project`), byte-range edits (`patch`), and the schematic sheet's
//! writer and decompiler (step 3).

pub mod board;
mod call;
pub mod circuit;
pub mod dec;
pub mod dru;
pub mod files;
pub mod footprint;
pub mod netlist;
pub mod patch;
pub mod pcb;
pub mod project;
pub mod schematic;
pub mod sexp;
pub mod sheet;
pub mod silk;
pub mod symbol;

pub use dec::{Angle, Dec, DecError};
pub use footprint::{lcsc_part, read_footprint, read_footprint_pads, read_pad, Footprint, FootprintError};
pub use pcb::KicadBoard;
pub use sexp::{parse, Sexp, SexpError};
pub use symbol::{read_symbol_def, read_symbol_pins, renamed_symbol, symbol_def, SymbolError, SymbolPins};

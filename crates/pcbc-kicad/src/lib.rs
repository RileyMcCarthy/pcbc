//! KiCad text ⇄ values. Step 1: the S-expression reader and a value writer (not a formatting-preserving one), and the readers for symbols (pins) and
//! footprints (pads). The board and sheet writers (the direct KiCad image, direction §4) land here in later steps.

pub mod footprint;
pub mod sexp;
pub mod symbol;

pub use footprint::{lcsc_part, read_footprint, read_footprint_pads, Footprint, FootprintError};
pub use sexp::{parse, Sexp, SexpError};
pub use symbol::{read_symbol_pins, SymbolError, SymbolPins};

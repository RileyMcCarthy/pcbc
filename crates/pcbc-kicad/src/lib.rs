//! KiCad text ⇄ values: the S-expression reader and a value writer, the readers for symbols (pins, and the drawing
//! the sheet needs) and footprints (pads), and the schematic sheet's writer and decompiler (step 3). The board writer
//! (the direct KiCad image, direction §4) lands here in a later step.

pub mod board;
mod call;
pub mod dru;
pub mod footprint;
pub mod sexp;
pub mod sheet;
pub mod silk;
pub mod symbol;

pub use footprint::{lcsc_part, read_footprint, read_footprint_pads, Footprint, FootprintError};
pub use sexp::{parse, Sexp, SexpError};
pub use symbol::{read_symbol_def, read_symbol_pins, renamed_symbol, symbol_def, SymbolError, SymbolPins};

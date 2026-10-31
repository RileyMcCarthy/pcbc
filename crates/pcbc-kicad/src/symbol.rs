//! `.kicad_sym` → pins: name, electrical type, unit, and the pad numbers each name lands on.

use crate::sexp::{parse, Sexp};
use pcbc_model::Pin;
use std::fmt;

#[derive(Debug)]
pub struct SymbolError(pub String);

impl fmt::Display for SymbolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SymbolError {}

/// Names KiCad uses for a pin that may stay unconnected.
const OPTIONAL_NAMES: [&str; 2] = ["NC", "DNC"];

/// A symbol's pins, and the names drawn on more than one unit with different pads.
#[derive(Debug)]
pub struct SymbolPins {
    pub pins: Vec<Pin>,
    /// Pin names that two units draw on different pads (a dual op-amp's `OUT`): binding by name would join them.
    pub split_names: Vec<String>,
}

/// The pins of the first symbol in a library file, in the order the file draws them. A pin drawn again by a second
/// body style (De Morgan) is one pin.
pub fn read_symbol_pins(text: &str) -> Result<SymbolPins, SymbolError> {
    let lib = parse(text).map_err(|e| SymbolError(format!("not an S-expression: {e}")))?;
    if lib.head() != Some("kicad_symbol_lib") {
        return Err(SymbolError("not a kicad_symbol_lib".into()));
    }
    let main = lib.child("symbol").ok_or_else(|| SymbolError("no symbol in the library".into()))?;
    let name = main.arg(0).unwrap_or_default().to_string();
    let mut pins: Vec<Pin> = Vec::new();
    let mut split_names = Vec::new();
    collect(main, &name, 0, &mut pins, &mut split_names);
    if pins.is_empty() {
        return Err(SymbolError(format!("symbol {name:?} has no pins")));
    }
    split_names.sort();
    split_names.dedup();
    Ok(SymbolPins { pins, split_names })
}

fn collect(node: &Sexp, main: &str, unit: u32, pins: &mut Vec<Pin>, split: &mut Vec<String>) {
    for child in node.items() {
        match child.head() {
            Some("symbol") => {
                // Sub-symbols are NAME_<unit>_<style>.
                let sub = child.arg(0).unwrap_or_default();
                let unit = sub
                    .strip_prefix(main)
                    .and_then(|rest| rest.strip_prefix('_'))
                    .and_then(|rest| rest.split('_').next())
                    .and_then(|u| u.parse().ok())
                    .unwrap_or(unit);
                collect(child, main, unit, pins, split);
            }
            Some("pin") => add_pin(child, unit, pins, split),
            _ => {}
        }
    }
}

fn add_pin(pin: &Sexp, unit: u32, pins: &mut Vec<Pin>, split: &mut Vec<String>) {
    let Some(number) = pin.child("number").and_then(|n| n.arg(0)) else { return };
    let etype = pin.arg(0).unwrap_or("unspecified").to_string();
    let mut name = pin.child("name").and_then(|n| n.arg(0)).unwrap_or_default().trim().to_string();
    if name.is_empty() || name == "~" {
        name = number.to_string();
    }
    if let Some(existing) = pins.iter_mut().find(|p| p.name == name) {
        if existing.unit != unit && existing.unit != 0 && unit != 0 && !existing.pads.iter().any(|p| p == number) {
            split.push(name.clone());
        }
        if !existing.pads.iter().any(|p| p == number) {
            existing.pads.push(number.to_string());
        }
        return;
    }
    let optional = OPTIONAL_NAMES.contains(&name.to_uppercase().as_str()) || etype == "no_connect";
    pins.push(Pin { name, pads: vec![number.to_string()], etype, unit, optional, role: None });
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = r#"(kicad_symbol_lib (version 1)
      (symbol "OPA" (symbol "OPA_0_1" (pin power_in line (at 0 0 0) (name "V+") (number "5")))
        (symbol "OPA_1_1" (pin input line (at 0 0 0) (name "+") (number "3"))
                          (pin no_connect line (at 0 0 0) (name "x") (number "6")))
        (symbol "OPA_2_1" (pin power_in line (at 0 0 0) (name "GND") (number "2"))
                          (pin power_in line (at 0 0 0) (name "GND") (number "7"))
                          (pin passive line (at 0 0 0) (name "~") (number "8")))))"#;

    #[test]
    fn groups_pads_by_name_and_reads_units() {
        let sym = read_symbol_pins(LIB).unwrap();
        assert!(sym.split_names.is_empty());
        let pins = sym.pins;
        let gnd = pins.iter().find(|p| p.name == "GND").unwrap();
        assert_eq!(gnd.pads, vec!["2", "7"]);
        assert_eq!(gnd.unit, 2);
        assert_eq!(pins.iter().find(|p| p.name == "V+").unwrap().unit, 0);
        assert!(pins.iter().find(|p| p.name == "x").unwrap().optional);
        assert!(pins.iter().any(|p| p.name == "8"), "a pin named ~ takes its number");
    }

    #[test]
    fn a_name_on_two_units_with_two_pads_is_split() {
        let lib = r#"(kicad_symbol_lib (symbol "D" (symbol "D_1_1" (pin output line (name "OUT") (number "1")))
            (symbol "D_2_1" (pin output line (name "OUT") (number "7")))))"#;
        assert_eq!(read_symbol_pins(lib).unwrap().split_names, ["OUT"]);
    }

    #[test]
    fn refuses_a_file_with_no_symbol() {
        assert!(read_symbol_pins("(kicad_symbol_lib (version 1))").is_err());
    }
}

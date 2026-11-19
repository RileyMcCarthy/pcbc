//! `.kicad_sym` → pins: name, electrical type, unit, and the pad numbers each name lands on; and the symbol as the
//! sheet draws it (`read_symbol_def`): each unit's pins and graphics in the library frame, its fields, and its text.

use crate::sexp::{parse, Sexp};
use pcbc_model::{Bounds, Pin, PinAlternate, PowerScope, SymbolDef, SymbolField, SymbolPin, SymbolUnit};
use std::collections::HashSet;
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
    // easyeda2kicad records the part's `LCSC Part` and writes EasyEDA's one power type as `power_in` (`Pin::
    // power_undirected`).
    let easyeda = main.children("property").any(|p| p.arg(0) == Some("LCSC Part"));
    for p in pins.iter_mut() {
        p.power_undirected = easyeda && p.etype == "power_in";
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
    pins.push(Pin { name, pads: vec![number.to_string()], etype, unit, optional, role: None, power_undirected: false });
}

/// The first symbol of a library file as the sheet draws it: every unit's pins (shared unit-0 pins on each), the box
/// of its graphics, its fields and its text. A symbol that `extends` another is refused: its drawing is in a file pcbc
/// did not read. A part's symbol with no pin is refused too, unless it is a power symbol.
pub fn read_symbol_def(text: &str) -> Result<SymbolDef, SymbolError> {
    let lib = parse(text).map_err(|e| SymbolError(format!("not an S-expression: {e}")))?;
    if lib.head() != Some("kicad_symbol_lib") {
        return Err(SymbolError("not a kicad_symbol_lib".into()));
    }
    let main = lib.child("symbol").ok_or_else(|| SymbolError("no symbol in the library".into()))?;
    let def = symbol_def(main)?;
    if def.units.iter().all(|u| u.pins.is_empty()) && def.power.is_none() {
        return Err(SymbolError(format!("symbol {:?} has no pins", def.name)));
    }
    Ok(def)
}

/// One `(symbol …)` node as the sheet draws it (a library file's, or a sheet's `lib_symbols` entry). A pin number a
/// unit draws twice is its first pin.
pub fn symbol_def(main: &Sexp) -> Result<SymbolDef, SymbolError> {
    let name = main.arg(0).unwrap_or_default().to_string();
    if main.child("extends").is_some() {
        return Err(SymbolError(format!("symbol {name:?} extends another symbol, whose drawing is not in this file")));
    }
    let mut units = symbol_units(main);
    for u in &mut units {
        let mut seen = HashSet::new();
        u.pins.retain(|p| seen.insert(p.number.clone()));
    }
    let hidden = |node: Option<&Sexp>| {
        node.is_some_and(|n| {
            n.items().iter().any(|i| i.text() == Some("hide"))
                || n.child("hide").is_some_and(|h| h.arg(0) != Some("no"))
        })
    };
    let pin_names = main.child("pin_names");
    let pin_name_offset = pin_names
        .and_then(|n| n.child("offset"))
        .and_then(|o| o.items().get(1))
        .and_then(Sexp::number)
        .unwrap_or(0.508);
    let fields = main
        .children("property")
        .map(|p| {
            let at = p.child("at");
            let num = |i: usize| at.and_then(|a| a.items().get(i)).and_then(Sexp::number).unwrap_or(0.0);
            let effects = p.child("effects");
            let justify = effects
                .and_then(|e| e.child("justify"))
                .map(|j| {
                    j.items()[1..]
                        .iter()
                        .filter_map(Sexp::text)
                        .filter(|w| *w == "left" || *w == "right")
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            SymbolField {
                name: p.arg(0).unwrap_or_default().to_string(),
                value: p.arg(1).unwrap_or_default().to_string(),
                at: (num(1), num(2)),
                angle: num(3),
                hidden: hidden(Some(p)) || hidden(effects),
                justify,
            }
        })
        .collect();
    Ok(SymbolDef {
        name: name.clone(),
        text: main.pretty(0),
        power: power_scope(main),
        units,
        pin_names_hidden: hidden(pin_names),
        pin_name_offset,
        pin_numbers_hidden: hidden(main.child("pin_numbers")),
        fields,
    })
}

/// What each unit of a `(symbol …)` draws: every pin it draws (the shared unit 0's on each), a number drawn twice
/// included, and the box of its graphics, body style 1. A symbol that `extends` another draws nothing here: its drawing is in the symbol it extends.
pub fn symbol_units(main: &Sexp) -> Vec<SymbolUnit> {
    let name = main.arg(0).unwrap_or_default();
    // Sub-symbols NAME_<unit>_<style>: unit 0 is drawn on every unit, style 0 in both body styles; style 2 (De Morgan)
    // is not drawn.
    let mut subs: Vec<(u32, u32, &Sexp)> = Vec::new();
    for child in main.children("symbol") {
        let sub = child.arg(0).unwrap_or_default();
        let tail = sub.strip_prefix(name).and_then(|r| r.strip_prefix('_')).unwrap_or(sub);
        let mut parts = tail.rsplitn(2, '_');
        let style = parts.next().and_then(|s| s.parse().ok());
        let unit = parts.next().and_then(|s| s.rsplit('_').next()).and_then(|s| s.parse().ok());
        if let (Some(u), Some(s)) = (unit, style) {
            subs.push((u, s, child));
        }
    }
    let count = subs.iter().map(|(u, _, _)| *u).max().unwrap_or(0).max(1);
    let mut units = Vec::new();
    for unit in 1..=count {
        let mut pins: Vec<SymbolPin> = Vec::new();
        let mut graphics: Option<Bounds> = None;
        for (u, s, node) in &subs {
            if (*u != 0 && *u != unit) || *s > 1 {
                continue;
            }
            for item in node.items() {
                match item.head() {
                    Some("pin") => pins.extend(symbol_pin(item)),
                    Some(_) => {
                        if let Some(b) = graphic_bounds(item) {
                            graphics = Some(graphics.map_or(b, |g| g.union(b)));
                        }
                    }
                    None => {}
                }
            }
        }
        units.push(SymbolUnit { unit, pins, graphics });
    }
    units
}

/// `(power)` names a global net, `(power local)` one of its sheet instance; None for any other symbol.
pub fn power_scope(main: &Sexp) -> Option<PowerScope> {
    main.child("power").map(|p| if p.arg(0) == Some("local") { PowerScope::Local } else { PowerScope::Global })
}

fn symbol_pin(pin: &Sexp) -> Option<SymbolPin> {
    let number = pin.child("number").and_then(|n| n.arg(0))?.to_string();
    let at = pin.child("at")?;
    let n = |i: usize| at.items().get(i).and_then(Sexp::number);
    let angle = n(3).unwrap_or(0.0).round().rem_euclid(360.0) as u32;
    let hidden = pin.items().iter().any(|i| i.text() == Some("hide"))
        || pin.child("hide").is_some_and(|h| h.arg(0) != Some("no"));
    Some(SymbolPin {
        number,
        name: pin.child("name").and_then(|n| n.arg(0)).unwrap_or_default().to_string(),
        etype: pin.arg(0).unwrap_or("unspecified").to_string(),
        at: (n(1)?, n(2)?),
        angle,
        length: pin.child("length").and_then(|l| l.items().get(1)).and_then(Sexp::number).unwrap_or(2.54),
        hidden,
        alternates: pin
            .children("alternate")
            .filter_map(|a| Some(PinAlternate { name: a.arg(0)?.to_string(), etype: a.arg(1)?.to_string() }))
            .collect(),
    })
}

/// The box of one drawn item of a sub-symbol (lines, rectangles, arcs, circles, curves, text), or None.
fn graphic_bounds(item: &Sexp) -> Option<Bounds> {
    let pt = |node: Option<&Sexp>| -> Option<(f64, f64)> {
        let n = node?;
        Some((n.items().get(1)?.number()?, n.items().get(2)?.number()?))
    };
    let from = |pts: &[(f64, f64)]| -> Option<Bounds> {
        let (first, rest) = pts.split_first()?;
        Some(rest.iter().fold(Bounds::point(first.0, first.1), |b, p| b.union(Bounds::point(p.0, p.1))))
    };
    match item.head()? {
        "rectangle" => from(&[pt(item.child("start"))?, pt(item.child("end"))?]),
        "polyline" | "bezier" => {
            let pts: Vec<(f64, f64)> = item.child("pts")?.children("xy").filter_map(|xy| pt(Some(xy))).collect();
            from(&pts)
        }
        "arc" => {
            let pts: Vec<(f64, f64)> = ["start", "mid", "end"].iter().filter_map(|k| pt(item.child(k))).collect();
            from(&pts)
        }
        "circle" => {
            let (cx, cy) = pt(item.child("center"))?;
            let r = item.child("radius")?.items().get(1)?.number()?;
            Some(Bounds::new(cx - r, cy - r, cx + r, cy + r))
        }
        "text" => {
            let (x, y) = pt(item.child("at"))?;
            let s = item.arg(0).unwrap_or_default();
            let half = 0.6 * s.chars().count() as f64;
            Some(Bounds::new(x - half, y - 0.8, x + half, y + 0.8))
        }
        _ => None,
    }
}

/// `node`, the main symbol, renamed: its own name and its sub-symbols' prefix (KiCad names a sub-symbol by its parent).
pub fn renamed_symbol(node: &Sexp, name: &str) -> Sexp {
    let old = node.arg(0).unwrap_or_default().to_string();
    let Sexp::List(items) = node else { return node.clone() };
    let mut out = items.clone();
    if out.len() > 1 {
        out[1] = Sexp::Str(name.to_string());
    }
    let short = name.rsplit(':').next().unwrap_or(name).to_string();
    let old_short = old.rsplit(':').next().unwrap_or(&old).to_string();
    for item in out.iter_mut() {
        if item.head() == Some("symbol") {
            if let Sexp::List(sub) = item {
                if let Some(Sexp::Str(s)) = sub.get_mut(1) {
                    if let Some(rest) = s.strip_prefix(old_short.as_str()) {
                        *s = format!("{short}{rest}");
                    }
                }
            }
        }
    }
    Sexp::List(out)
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
    fn a_symbol_def_draws_each_unit_with_the_shared_pins() {
        let def = read_symbol_def(LIB).unwrap();
        assert_eq!(def.units.len(), 2);
        let a: Vec<&str> = def.units[0].pins.iter().map(|p| p.number.as_str()).collect();
        let b: Vec<&str> = def.units[1].pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(a, ["5", "3", "6"]);
        assert_eq!(b, ["5", "2", "7", "8"]);
        assert!(crate::parse(&def.text).is_ok());
    }

    #[test]
    fn a_symbol_def_reads_geometry_fields_and_hiding() {
        let lib = r#"(kicad_symbol_lib (symbol "R" (pin_numbers (hide yes)) (pin_names (offset 0))
            (property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
            (property "Footprint" "" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))
            (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54)))
            (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "" ) (number "1"))
                            (pin passive line (at 0 -3.81 90) (length 1.27) (name "") (number "2")))))"#;
        let def = read_symbol_def(lib).unwrap();
        assert!(def.pin_numbers_hidden && !def.pin_names_hidden);
        assert_eq!(def.pin_name_offset, 0.0);
        let u = &def.units[0];
        assert_eq!(u.graphics, Some(Bounds::new(-1.016, -2.54, 1.016, 2.54)));
        assert_eq!(u.pins[0].at, (0.0, 3.81));
        assert_eq!(u.pins[0].angle, 270);
        assert!(def.field("Footprint").unwrap().hidden && !def.field("Reference").unwrap().hidden);
        assert_eq!(def.field("Reference").unwrap().angle, 90.0);
    }

    #[test]
    fn a_symbol_def_reads_its_power_scope_and_pin_alternates() {
        let def = |text: &str| symbol_def(&crate::parse(text).unwrap()).unwrap();
        let pin = r#"(symbol "P_1_1" (pin power_in line (at 0 0 270) (length 0) (hide yes) (name "P") (number "1")))"#;
        assert_eq!(def(&format!(r#"(symbol "P" (power) {pin})"#)).power, Some(PowerScope::Global));
        assert_eq!(def(&format!(r#"(symbol "P" (power local) {pin})"#)).power, Some(PowerScope::Local));
        assert_eq!(def(&format!(r#"(symbol "P" {pin})"#)).power, None);
        let io = def(r#"(symbol "IO" (symbol "IO_1_1" (pin bidirectional line (at 0 0 0) (name "GPIO0") (number "1")
            (alternate "SDA" open_collector line) (alternate "TX" output line))))"#);
        let alts: Vec<(&str, &str)> = io.units[0].pins[0].alternates.iter().map(|a| (a.name.as_str(), a.etype.as_str())).collect();
        assert_eq!(alts, [("SDA", "open_collector"), ("TX", "output")]);
    }

    /// A sheet's mounting hole draws no pin: its library entry is read; a part's symbol file with no pin is refused.
    #[test]
    fn a_pinless_symbol_reads_and_a_pinless_part_symbol_does_not() {
        let hole = r#"(symbol "H" (symbol "H_0_1" (circle (center 0 0) (radius 1.27))))"#;
        let d = symbol_def(&crate::parse(hole).unwrap()).unwrap();
        assert!(d.units.iter().all(|u| u.pins.is_empty()));
        assert!(read_symbol_def(&format!("(kicad_symbol_lib {hole})")).unwrap_err().0.contains("has no pins"));
    }

    #[test]
    fn renaming_a_symbol_renames_its_sub_symbols() {
        let s = crate::parse(r#"(symbol "GND" (power) (symbol "GND_0_1" (polyline)) (symbol "GND_1_1"))"#).unwrap();
        let r = renamed_symbol(&s, "pcbc:GND_2");
        assert_eq!(r.arg(0), Some("pcbc:GND_2"));
        let subs: Vec<&str> = r.children("symbol").filter_map(|c| c.arg(0)).collect();
        assert_eq!(subs, ["GND_2_0_1", "GND_2_1_1"]);
    }

    #[test]
    fn refuses_a_file_with_no_symbol() {
        assert!(read_symbol_pins("(kicad_symbol_lib (version 1))").is_err());
    }
}

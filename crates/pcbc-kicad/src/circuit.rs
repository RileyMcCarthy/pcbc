//! A project's circuit, as KiCad's own netlist export gives it (docs/rust-architecture.md §32.6): its parts with their
//! fields and flags, its mechanical symbols, and its nets by the names KiCad gives them, each pin with its number, its
//! name from the library symbol, its electrical type and its no-connect flag. The KiCad schematic is the only source of
//! the circuit (direction §0.9), and KiCad's connection rules are KiCad's: pcbc reads what KiCad's export says and
//! nothing of the sheet's drawing. `pcbc_ext::circuit` runs the export and caches it; this is the pure reading.
//!
//! What KiCad's view holds and drops is KiCad's: a symbol marked not on board is in no export, so a part so marked is
//! absent from the circuit; power and flag symbols (`#…`) are in none either; a unit no symbol places has no pin in it.
//! Of what the export does hold, three things are refused as facts: an unannotated reference (`sch.unannotated`), two
//! symbols that are not the units of one part under one reference, or one unit drawn twice (`sch.duplicate_reference`),
//! and one pin on two nets (`sch.pin_on_two_nets`).

use crate::netlist::{Component, LibPart, Netlist};
pub use crate::netlist::LibPin;
use pcbc_model::{Fact, Place};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

#[derive(Clone, Debug, PartialEq)]
pub struct Circuit {
    /// The KiCad version that exported it (`10.99.0-6353-g0ef63a79e8`).
    pub kicad: String,
    /// Every sheet instance, as the export lists them (the root first).
    pub instances: Vec<SheetInstance>,
    /// The parts by reference: every component whose symbol draws a pin, its units merged.
    pub parts: BTreeMap<String, Part>,
    /// Components whose symbol draws no pin (mounting holes, fiducials, logos).
    pub mechanical: Vec<Mechanical>,
    /// Every net holding a part's pin, by name.
    pub nets: Vec<Net>,
    pub facts: Vec<Fact>,
}

/// One sheet instance: its path by sheet names (`/`, `/Power/`) and by sheet uuids (`/`, `/<sheet uuid>/`), and its
/// file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetInstance {
    pub name_path: String,
    pub uuid_path: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub reference: String,
    /// The sheet instance's uuid path and the symbol's uuid (of its first unit): the path a board footprint names.
    pub uuid_path: String,
    /// The library symbol it draws, as the export names it: `lib:part`, or `part` for a symbol named with no library
    /// nickname. A symbol the sheet holds under another name (its `lib_name`, `NSI50010YT1G_1`) is named so.
    pub lib_id: String,
    /// The Value and Footprint fields, as KiCad reads them.
    pub value: String,
    pub footprint: String,
    /// Every other field of the symbol (`MPN`, `LCSC`, `Datasheet`, `Description`, …): name → text, as KiCad reads it.
    pub fields: BTreeMap<String, String>,
    pub dnp: bool,
    pub in_bom: bool,
    /// Each pin on each net KiCad puts it on, by number (one pin on two nets is two entries and a fact).
    pub pins: Vec<Pin>,
    /// The sheet's embedded symbol, as the export's `libparts` lists it: every pin by number, with its name and
    /// electrical type, placed or not. What binding holds equal to the part entry's symbol (§32.3.2).
    pub symbol: BTreeMap<String, LibPin>,
    pub loc: Place,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub number: String,
    /// The library symbol's name for it; empty for a pin with no name.
    pub name: String,
    /// The alternate function the placed symbol chose, when it chose one.
    pub function: Option<String>,
    /// The electrical type: the chosen function's, else the library pin's.
    pub etype: String,
    /// A no-connect flag stands on the pin, alone on its net.
    pub no_connect: bool,
    /// The name of its net.
    pub net: String,
}

/// A component whose symbol draws no pin: no part, but a symbol whose footprint parity matches (§32.3.2), its Value,
/// Footprint, fields and flags as a part's.
#[derive(Clone, Debug, PartialEq)]
pub struct Mechanical {
    pub reference: String,
    pub uuid_path: String,
    pub value: String,
    pub footprint: String,
    pub fields: BTreeMap<String, String>,
    pub dnp: bool,
    pub in_bom: bool,
    pub loc: Place,
}

/// Who named a net: the sheet (a label or a power symbol), or KiCad from a pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NetBy {
    /// A name the sheet gives: a label's text, a power symbol's Value, a sheet path for a local one (`/SW`).
    Sheet,
    /// KiCad's own `Net-(…)` name, from a pin.
    Auto,
    /// KiCad's `unconnected-(…)`: one pin alone, or a net a no-connect flag stands on.
    Unconnected,
}

impl NetBy {
    /// What made a net's name: KiCad's own names are recognised by their form.
    pub fn of(name: &str) -> NetBy {
        if name.starts_with("Net-(") {
            NetBy::Auto
        } else if name.starts_with("unconnected-(") {
            NetBy::Unconnected
        } else {
            NetBy::Sheet
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub name: String,
    pub by: NetBy,
    /// Its net class, as KiCad assigned it (`Default`, or classes comma-separated).
    pub class: String,
    /// `(reference, pin number)`, parts' pins only.
    pub pins: BTreeSet<(String, String)>,
    /// A no-connect flag stands on the net: KiCad marks a flagged pin alone on its net, and names a flagged net of
    /// several pins `unconnected-(…)`.
    pub no_connect: bool,
}

impl Circuit {
    pub fn net(&self, name: &str) -> Option<&Net> {
        self.nets.iter().find(|n| n.name == name)
    }

    /// The names of the nets a part's pin is on (more than one only with `sch.pin_on_two_nets`).
    pub fn nets_of(&self, reference: &str, number: &str) -> Vec<&str> {
        self.parts.get(reference).into_iter().flat_map(|p| p.pins.iter()).filter(|p| p.number == number).map(|p| p.net.as_str()).collect()
    }
}

/// Two names in their natural order: digit runs by value (`A2` before `A10`, `U1.2` before `U1.11`).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    natural(a).cmp(&natural(b)).then_with(|| a.cmp(b))
}

/// A pin number's natural order: digit runs by value (`A2` before `A10`).
fn natural(s: &str) -> Vec<(u8, u64, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            out.push((0, rest[..digits].parse().unwrap_or(u64::MAX), String::new()));
            rest = &rest[digits..];
        } else {
            let n = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
            out.push((1, 0, rest[..n].to_string()));
            rest = &rest[n..];
        }
    }
    out
}

fn place(c: &Component) -> Place {
    Place { file: c.sheet_file.clone(), item: format!("Symbol {}", c.reference), uuid: c.uuids.first().cloned(), layer: None, at_mm: None, line: None }
}

/// A component's reference is unannotated: KiCad's own mark, a trailing `?`.
fn unannotated(reference: &str) -> bool {
    reference.ends_with('?')
}

/// How many placed symbols a component's units account for: each unit the export shows placed (a pin no other unit
/// draws is on a net: KiCad puts every pin of a placed unit on one, and none of a unit not placed), and each unit with
/// no pin of its own, which no export can show; at least one. A component carried by more symbols than this has a
/// symbol that is no unit of it, or a unit drawn twice.
fn units_placed(c: &Component, on_nets: &BTreeSet<(&str, &str)>) -> usize {
    let placed = c
        .units
        .iter()
        .filter(|u| {
            let mut own = u.pins.iter().filter(|p| c.units.iter().filter(|v| v.pins.contains(p)).count() == 1).peekable();
            own.peek().is_none() || own.any(|p| on_nets.contains(&(c.reference.as_str(), p.as_str())))
        })
        .count();
    placed.max(1)
}

/// The circuit of a netlist export. Every finding is a fact in the result.
pub fn of_export(n: &Netlist) -> Circuit {
    let mut facts = Vec::new();
    let mut parts: BTreeMap<String, Part> = BTreeMap::new();
    let mut mechanical = Vec::new();
    let mut duplicates: BTreeSet<&str> = BTreeSet::new();
    let on_nets: BTreeSet<(&str, &str)> = n.nets.iter().flat_map(|net| &net.nodes).map(|d| (d.reference.as_str(), d.pin.as_str())).collect();
    for c in &n.components {
        if unannotated(&c.reference) {
            facts.push(
                Fact::error(
                    "sch.unannotated",
                    format!("{} is not annotated: KiCad keys a pin by (reference, number), so its nets cannot be told from another's; it is no part and its pins are in no net", c.reference),
                )
                .items([c.reference.clone()])
                .place(place(c)),
            );
            continue;
        }
        let placed = units_placed(c, &on_nets);
        if c.uuids.len() > placed {
            duplicates.insert(&c.reference);
            facts.push(
                Fact::error(
                    "sch.duplicate_reference",
                    format!(
                        "{} is carried by {} symbols and the export shows {placed} of its library symbol's {} unit(s) placed: symbols that are not the units of one part share the reference (another symbol, or a unit drawn twice), and KiCad's export merges them into one",
                        c.reference,
                        c.uuids.len(),
                        c.units.len()
                    ),
                )
                .items([c.reference.clone()])
                .place(place(c)),
            );
        }
        let uuid_path = format!("{}{}", c.sheet_uuids, c.uuids.first().map(String::as_str).unwrap_or_default());
        let fields: BTreeMap<String, String> = c.fields.iter().filter(|(k, _)| k.as_str() != "Footprint").map(|(k, v)| (k.clone(), v.clone())).collect();
        if c.units.iter().all(|u| u.pins.is_empty()) {
            mechanical.push(Mechanical {
                reference: c.reference.clone(),
                uuid_path,
                value: c.value.clone(),
                footprint: c.footprint.clone(),
                fields,
                dnp: c.dnp,
                in_bom: c.in_bom,
                loc: place(c),
            });
            continue;
        }
        parts.insert(
            c.reference.clone(),
            Part {
                reference: c.reference.clone(),
                uuid_path,
                lib_id: if c.lib.0.is_empty() { c.lib.1.clone() } else { format!("{}:{}", c.lib.0, c.lib.1) },
                value: c.value.clone(),
                footprint: c.footprint.clone(),
                fields,
                dnp: c.dnp,
                in_bom: c.in_bom,
                pins: Vec::new(),
                symbol: n.libparts.get(&c.lib).map(|l| l.pins.clone()).unwrap_or_default(),
                loc: place(c),
            },
        );
    }
    let libparts: BTreeMap<&str, &LibPart> =
        n.components.iter().filter_map(|c| Some((c.reference.as_str(), n.libparts.get(&c.lib)?))).collect();
    let mut nets = Vec::new();
    for net in &n.nets {
        let mut pins = BTreeSet::new();
        let mut no_connect = false;
        for d in &net.nodes {
            let Some(part) = parts.get_mut(&d.reference) else { continue };
            let Some(lib_pin) = libparts.get(d.reference.as_str()).and_then(|l| l.pins.get(&d.pin)) else {
                facts.push(
                    Fact::error(
                        "kicad.malformed",
                        format!("KiCad's export puts {}.{} on {}, and its library symbol {} lists no pin {}: the pin is not read", d.reference, d.pin, net.name, part.lib_id, d.pin),
                    )
                    .items([format!("{}.{}", d.reference, d.pin)])
                    .place(part.loc.clone()),
                );
                continue;
            };
            let function = d
                .function
                .as_deref()
                .and_then(|f| f.strip_suffix(&format!("_{}", d.pin)))
                .filter(|f| *f != lib_pin.name)
                .map(str::to_string);
            part.pins.push(Pin { number: d.pin.clone(), name: lib_pin.name.clone(), function, etype: d.etype.clone(), no_connect: d.no_connect, net: net.name.clone() });
            pins.insert((d.reference.clone(), d.pin.clone()));
            no_connect |= d.no_connect;
        }
        if pins.is_empty() {
            continue;
        }
        let by = NetBy::of(&net.name);
        no_connect |= by == NetBy::Unconnected && pins.len() > 1;
        nets.push(Net { name: net.name.clone(), by, class: net.class.clone(), pins, no_connect });
    }
    nets.sort_by(|a, b| a.name.cmp(&b.name));
    for part in parts.values_mut() {
        part.pins.sort_by(|a, b| (natural(&a.number), &a.net).cmp(&(natural(&b.number), &b.net)));
        if duplicates.contains(part.reference.as_str()) {
            continue;
        }
        let mut on: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for p in &part.pins {
            on.entry(&p.number).or_default().push(&p.net);
        }
        for (number, nets) in on.iter().filter(|(_, nets)| nets.len() > 1) {
            facts.push(
                Fact::error(
                    "sch.pin_on_two_nets",
                    format!(
                        "KiCad's export puts {}.{number} on {} nets ({}): a pin drawn by several units and wired apart in them, or one number drawn at two points, and a pad is on one net",
                        part.reference,
                        nets.len(),
                        nets.join(", ")
                    ),
                )
                .items(nets.iter().map(|n| n.to_string()).chain([format!("{}.{number}", part.reference)]))
                .place(part.loc.clone()),
            );
        }
    }
    let instances = n.sheets.iter().map(|s| SheetInstance { name_path: s.names.clone(), uuid_path: s.uuids.clone(), file: s.file.clone() }).collect();
    Circuit { kicad: n.kicad().to_string(), instances, parts, mechanical, nets, facts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kicads_own_names_are_known_by_their_form() {
        assert_eq!(NetBy::of("Net-(R1-Pad2)"), NetBy::Auto);
        assert_eq!(NetBy::of("unconnected-(U1-NC-Pad4)"), NetBy::Unconnected);
        assert_eq!(NetBy::of("/SW"), NetBy::Sheet);
        assert_eq!(NetBy::of("GND"), NetBy::Sheet);
    }

    #[test]
    fn pin_numbers_sort_naturally() {
        let mut v = vec!["A10", "B1", "A2", "10", "9", "A1"];
        v.sort_by_key(|s| natural(s));
        assert_eq!(v, ["9", "10", "A1", "A2", "A10", "B1"]);
    }
}

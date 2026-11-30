//! A circuit stated as parts and nets (docs/rust-architecture.md §32.6): how the tests of the crates that read a circuit
//! state one. The statement is written as KiCad's export would write it (`Sheet::export`, the text a stand-in kicad-cli
//! gives a command that exports the circuit) and read by `netlist::read` and `of_export`, so a stated circuit is exactly
//! what a sheet KiCad exports gives, facts included.
//!
//! A part takes its pins (number, name, type) from its symbol, the `SymbolDef` a library entry proves. A net is named
//! as KiCad names it (a name with no `/` is a global label's, one starting `/` a root local label's, `Net-(…)` and
//! `unconnected-(…)` KiCad's own). A pin no net lists is a net of its own, named as KiCad names a lone pin; a
//! no-connect flag stands on such a pin, unless its type is `no_connect`, whose flag KiCad's export never marks. A part
//! marked not on board is in no export: a test leaves it out.
//!
//! Built behind the crate feature `testkit`, which the testing crates turn on as a dev-dependency.

use super::{of_export, Circuit};
use crate::netlist::{Component, LibPart, LibPin, Net, Netlist, Node, Sheet as ExportSheet, Unit};
use std::fmt::Write;
use pcbc_model::symbol::unit_letter;
use pcbc_model::{SymbolDef, SymbolPin};
use std::collections::{BTreeMap, BTreeSet};

/// One part of a stated circuit.
#[derive(Clone, Debug)]
pub struct Part {
    reference: String,
    symbol: SymbolDef,
    value: String,
    footprint: String,
    fields: BTreeMap<String, String>,
    dnp: bool,
    in_bom: bool,
}

impl Part {
    /// A part drawn by `symbol`, fitted and in the BOM.
    pub fn new(reference: &str, symbol: &SymbolDef) -> Part {
        Part { reference: reference.into(), symbol: symbol.clone(), value: String::new(), footprint: String::new(), fields: BTreeMap::new(), dnp: false, in_bom: true }
    }

    pub fn value(mut self, v: &str) -> Part {
        self.value = v.into();
        self
    }

    /// The Footprint field (`LIB:NAME`).
    pub fn footprint(mut self, v: &str) -> Part {
        self.footprint = v.into();
        self
    }

    pub fn mpn(self, v: &str) -> Part {
        self.field("MPN", v)
    }

    pub fn lcsc(self, v: &str) -> Part {
        self.field("LCSC", v)
    }

    pub fn field(mut self, name: &str, v: &str) -> Part {
        self.fields.insert(name.into(), v.into());
        self
    }

    pub fn dnp(mut self) -> Part {
        self.dnp = true;
        self
    }

    pub fn out_of_bom(mut self) -> Part {
        self.in_bom = false;
        self
    }

    /// The symbol's pins by number, a pin drawn by several units once, with the first unit that draws it.
    fn pins(&self) -> BTreeMap<&str, (&SymbolPin, u32)> {
        let mut out = BTreeMap::new();
        for u in &self.symbol.units {
            for p in &u.pins {
                out.entry(p.number.as_str()).or_insert((p, u.unit));
            }
        }
        out
    }
}

/// A circuit stated as parts, nets and no-connect flags.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    parts: Vec<Part>,
    nets: Vec<(String, Vec<String>)>,
    no_connects: Vec<String>,
}

/// A pin's name as KiCad's export writes it: `~` is no name.
fn shown(name: &str) -> &str {
    if name == "~" {
        ""
    } else {
        name
    }
}

/// KiCad's name for a lone pin's net, as measured on its exports: `unconnected-(REF-NAME-PadN)`, the reference with
/// its unit's letter on a symbol of several units, `PadN` alone for a pin named empty, `~` or its own number. A `/`
/// is written `{slash}`.
fn lone_pin_net(reference: &str, unit: Option<u32>, name: &str, number: &str) -> String {
    let reference = match unit {
        Some(u) => format!("{reference}{}", unit_letter(u)),
        None => reference.to_string(),
    };
    let (name, number) = (shown(name).replace('/', "{slash}"), number.replace('/', "{slash}"));
    if name.is_empty() || name == number {
        format!("unconnected-({reference}-Pad{number})")
    } else {
        format!("unconnected-({reference}-{name}-Pad{number})")
    }
}

impl Sheet {
    pub fn new() -> Sheet {
        Sheet::default()
    }

    pub fn part(mut self, p: Part) -> Sheet {
        self.parts.push(p);
        self
    }

    /// A net by its name and its pins, each `REF.NUMBER`; a name stated again gains the pins (a name is one net).
    pub fn net(mut self, name: &str, pins: &[&str]) -> Sheet {
        let pins = pins.iter().map(|p| p.to_string());
        match self.nets.iter_mut().find(|(n, _)| n == name) {
            Some((_, have)) => have.extend(pins),
            None => self.nets.push((name.into(), pins.collect())),
        }
        self
    }

    /// A no-connect flag on a pin no net lists (`REF.NUMBER`), of any type but `no_connect`: KiCad's export marks a flag
    /// only there.
    pub fn no_connect(mut self, pin: &str) -> Sheet {
        self.no_connects.push(pin.into());
        self
    }

    /// The circuit, as `netlist::read` and `of_export` read the export.
    pub fn build(self) -> Circuit {
        of_export(&crate::netlist::read(&self.export()).expect("the testkit writes an export netlist::read reads"))
    }

    /// The export KiCad would write of this circuit (`kicad-cli sch export netlist --format kicadsexpr`). A pin or part
    /// that is not stated, or a flag on a pin a net lists or on a pin of type `no_connect`, is a mistake in the test: it
    /// panics.
    pub fn export(self) -> String {
        let split = |pin: &str| -> (String, String) {
            let (r, n) = pin.split_once('.').unwrap_or_else(|| panic!("testkit: {pin:?} is not REF.NUMBER"));
            assert!(self.parts.iter().any(|p| p.reference == r && p.pins().contains_key(n)), "testkit: {pin}: no part's pin");
            (r.to_string(), n.to_string())
        };
        let stated: BTreeSet<(String, String)> = self.nets.iter().flat_map(|(_, pins)| pins.iter().map(|p| split(p))).collect();
        let flagged: BTreeSet<(String, String)> = self.no_connects.iter().map(|p| split(p)).collect();
        if let Some((r, n)) = flagged.intersection(&stated).next() {
            panic!("testkit: {r}.{n} is flagged no-connect and on a stated net: KiCad's export marks a flag only on a pin alone on its net");
        }
        let part = |r: &str| self.parts.iter().find(|p| p.reference == r).expect("stated");
        if let Some((r, n)) = flagged.iter().find(|(r, n)| part(r).pins()[n.as_str()].0.etype == "no_connect") {
            panic!("testkit: {r}.{n} is flagged no-connect and its type is no_connect: KiCad's export never marks a flag on such a pin");
        }
        let node = |part: &Part, number: &str, no_connect: bool| -> Node {
            let (pin, _) = part.pins()[number];
            let name = shown(&pin.name);
            Node {
                reference: part.reference.clone(),
                pin: number.to_string(),
                function: (!name.is_empty()).then(|| format!("{name}_{number}")),
                etype: pin.etype.clone(),
                no_connect,
            }
        };
        let mut nets: Vec<Net> = self
            .nets
            .iter()
            .map(|(name, pins)| Net {
                code: 0,
                name: name.clone(),
                class: "Default".into(),
                nodes: pins.iter().map(|p| split(p)).map(|(r, n)| node(part(&r), &n, false)).collect(),
            })
            .collect();
        for p in &self.parts {
            let several = p.symbol.units.len() > 1;
            for (number, (pin, unit)) in p.pins() {
                let key = (p.reference.clone(), number.to_string());
                if !stated.contains(&key) {
                    let name = lone_pin_net(&p.reference, several.then_some(unit), &pin.name, number);
                    nets.push(Net { code: 0, name, class: "Default".into(), nodes: vec![node(p, number, flagged.contains(&key))] });
                }
            }
        }
        let lib = |p: &Part| match p.symbol.name.split_once(':') {
            Some((l, s)) => (l.to_string(), s.to_string()),
            None => ("testkit".to_string(), p.symbol.name.clone()),
        };
        let components = self
            .parts
            .iter()
            .map(|p| {
                let mut fields = p.fields.clone();
                fields.insert("Footprint".into(), p.footprint.clone());
                Component {
                    reference: p.reference.clone(),
                    value: p.value.clone(),
                    footprint: p.footprint.clone(),
                    fields,
                    lib: lib(p),
                    sheet_names: "/".into(),
                    sheet_uuids: "/".into(),
                    sheet_file: "testkit".into(),
                    uuids: vec![p.reference.clone()],
                    units: p.symbol.units.iter().map(|u| Unit { name: unit_letter(u.unit), pins: u.pins.iter().map(|q| q.number.clone()).collect() }).collect(),
                    dnp: p.dnp,
                    in_bom: p.in_bom,
                }
            })
            .collect();
        let libparts = self
            .parts
            .iter()
            .map(|p| {
                let pins = p.pins().into_iter().map(|(n, (q, _))| (n.to_string(), LibPin { name: shown(&q.name).to_string(), etype: q.etype.clone() })).collect();
                (lib(p), LibPart { pins })
            })
            .collect();
        text(&Netlist {
            version: "E".into(),
            tool: "Eeschema testkit".into(),
            sheets: vec![ExportSheet { names: "/".into(), uuids: "/".into(), file: "testkit".into() }],
            components,
            libparts,
            nets,
        })
    }
}

/// A string as KiCad's export quotes it.
fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The export's text, in the form KiCad writes it and `netlist::read` reads (each net numbered in order).
fn text(n: &Netlist) -> String {
    let mut out = format!("(export (version {})\n  (design (tool {})", q(&n.version), q(&n.tool));
    for (i, s) in n.sheets.iter().enumerate() {
        let _ = write!(out, "\n    (sheet (number \"{}\") (name {}) (tstamps {}) (title_block (source {})))", i + 1, q(&s.names), q(&s.uuids), q(&s.file));
    }
    out.push_str(")\n  (components");
    for c in &n.components {
        let _ = write!(out, "\n    (comp (ref {}) (value {}) (footprint {})", q(&c.reference), q(&c.value), q(&c.footprint));
        out.push_str(" (fields");
        for (k, v) in &c.fields {
            let _ = write!(out, " (field (name {}) {})", q(k), q(v));
        }
        let _ = write!(out, ") (libsource (lib {}) (part {}))", q(&c.lib.0), q(&c.lib.1));
        if c.dnp {
            out.push_str(" (property (name \"dnp\"))");
        }
        if !c.in_bom {
            out.push_str(" (property (name \"exclude_from_bom\"))");
        }
        let _ = write!(out, " (property (name \"Sheetfile\") (value {}))", q(&c.sheet_file));
        let _ = write!(out, " (sheetpath (names {}) (tstamps {})) (tstamps", q(&c.sheet_names), q(&c.sheet_uuids));
        for u in &c.uuids {
            let _ = write!(out, " {}", q(u));
        }
        out.push_str(") (units");
        for u in &c.units {
            let _ = write!(out, " (unit (name {}) (pins", q(&u.name));
            for p in &u.pins {
                let _ = write!(out, " (pin (num {}))", q(p));
            }
            out.push_str("))");
        }
        out.push_str("))");
    }
    out.push_str(")\n  (libparts");
    for ((lib, part), l) in &n.libparts {
        let _ = write!(out, "\n    (libpart (lib {}) (part {}) (pins", q(lib), q(part));
        for (num, p) in &l.pins {
            let _ = write!(out, " (pin (num {}) (name {}) (type {}))", q(num), q(&p.name), q(&p.etype));
        }
        out.push_str("))");
    }
    out.push_str(")\n  (nets");
    for (i, net) in n.nets.iter().enumerate() {
        let _ = write!(out, "\n    (net (code \"{}\") (name {}) (class {})", i + 1, q(&net.name), q(&net.class));
        for d in &net.nodes {
            let _ = write!(out, " (node (ref {}) (pin {})", q(&d.reference), q(&d.pin));
            if let Some(f) = &d.function {
                let _ = write!(out, " (pinfunction {})", q(f));
            }
            let _ = write!(out, " (pintype {}))", q(&format!("{}{}", d.etype, if d.no_connect { "+no_connect" } else { "" })));
        }
        out.push(')');
    }
    out.push_str("))\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::NetBy;

    fn symbol(text: &str) -> SymbolDef {
        crate::symbol::symbol_def(&crate::parse(text).unwrap()).unwrap()
    }

    const R: &str = r#"(symbol "Device:R" (symbol "R_1_1" (pin passive line (at 0 3.81 270) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (name "~") (number "2"))))"#;

    /// The answers are KiCad's naming rules applied by hand: R2's flagged pin 2 is `unconnected-(R2-Pad2)` and
    /// flagged, U1's pin 3 of type no_connect is its own net and unflagged, and a mounting hole is mechanical.
    #[test]
    fn a_stated_circuit_reads_as_its_parts_and_nets() {
        let r = symbol(R);
        let reg = symbol(
            r#"(symbol "LDO" (symbol "LDO_1_1" (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
            (pin power_out line (at 0 0 0) (name "VOUT") (number "2")) (pin no_connect line (at 0 0 0) (name "NC") (number "3"))))"#,
        );
        let hole = symbol(r#"(symbol "MountingHole" (symbol "MountingHole_0_1" (circle (center 0 0) (radius 1))))"#);
        let c = Sheet::new()
            .part(Part::new("U1", &reg).value("AP2112").footprint("pcbc:SOT-23-5").mpn("AP2112K-3.3TRG1").lcsc("C51118"))
            .part(Part::new("R1", &r).value("10k").footprint("pcbc:R_0402").dnp())
            .part(Part::new("R2", &r).value("10k").out_of_bom())
            .part(Part::new("H1", &hole))
            .net("VIN", &["U1.1", "R1.1"])
            .net("/OUT", &["U1.2", "R1.2", "R2.1"])
            .no_connect("R2.2")
            .build();
        assert!(c.facts.is_empty(), "{:?}", c.facts);
        let names: Vec<(&str, NetBy, bool)> = c.nets.iter().map(|n| (n.name.as_str(), n.by, n.no_connect)).collect();
        assert_eq!(
            names,
            [
                ("/OUT", NetBy::Sheet, false),
                ("VIN", NetBy::Sheet, false),
                ("unconnected-(R2-Pad2)", NetBy::Unconnected, true),
                ("unconnected-(U1-NC-Pad3)", NetBy::Unconnected, false)
            ]
        );
        let u1 = &c.parts["U1"];
        assert_eq!((u1.fields["MPN"].as_str(), u1.fields["LCSC"].as_str(), u1.footprint.as_str()), ("AP2112K-3.3TRG1", "C51118", "pcbc:SOT-23-5"));
        assert!(!u1.fields.contains_key("Footprint"));
        let pins: Vec<(&str, &str, &str, bool)> = u1.pins.iter().map(|p| (p.number.as_str(), p.name.as_str(), p.etype.as_str(), p.no_connect)).collect();
        assert_eq!(pins, [("1", "VIN", "power_in", false), ("2", "VOUT", "power_out", false), ("3", "NC", "no_connect", false)]);
        assert_eq!(c.parts["R1"].pins[0].name, "", "a pin named ~ has no name");
        assert!(c.parts["R1"].dnp && !c.parts["R2"].in_bom);
        assert_eq!(c.nets_of("R2", "1"), ["/OUT"]);
        assert_eq!(c.mechanical.iter().map(|m| m.reference.as_str()).collect::<Vec<_>>(), ["H1"]);
    }

    /// A pin stated on two nets reads as KiCad's export of a shared unit's pin wired apart in its units: on both nets,
    /// and `sch.pin_on_two_nets` naming them.
    #[test]
    fn a_pin_stated_on_two_nets_reads_as_kicads_export_of_it() {
        let shared = symbol(
            r#"(symbol "S" (symbol "S_0_1" (pin passive line (at 0 0 0) (name "V") (number "5"))) (symbol "S_1_1" (pin passive line (at 1 0 0) (name "A") (number "1")))
            (symbol "S_2_1" (pin passive line (at 1 0 0) (name "B") (number "2"))))"#,
        );
        let c = Sheet::new().part(Part::new("U1", &shared)).net("A", &["U1.5"]).net("B", &["U1.5"]).build();
        assert_eq!(c.nets_of("U1", "5"), ["A", "B"]);
        assert_eq!(c.facts.iter().map(|f| (f.code.as_str(), f.items.clone())).collect::<Vec<_>>(), [("sch.pin_on_two_nets", vec!["A".to_string(), "B".into(), "U1.5".into()])]);
        assert_eq!(c.net("unconnected-(U1A-A-Pad1)").map(|n| n.pins.len()), Some(1), "a lone pin of a symbol of several units carries its unit's letter");
    }

    #[test]
    #[should_panic(expected = "flagged no-connect and on a stated net")]
    fn a_flag_on_a_wired_pin_is_a_mistake_in_the_test() {
        let r = symbol(R);
        Sheet::new().part(Part::new("R1", &r)).net("A", &["R1.1"]).no_connect("R1.1").build();
    }

    #[test]
    #[should_panic(expected = "its type is no_connect")]
    fn a_flag_on_a_no_connect_pin_is_a_mistake_in_the_test() {
        let nc = symbol(r#"(symbol "NC1" (symbol "NC1_1_1" (pin no_connect line (at 0 0 0) (name "NC") (number "1"))))"#);
        Sheet::new().part(Part::new("U1", &nc)).no_connect("U1.1").build();
    }

    #[test]
    #[should_panic(expected = "no part's pin")]
    fn a_pin_no_part_has_is_a_mistake_in_the_test() {
        let r = symbol(R);
        Sheet::new().part(Part::new("R1", &r)).net("A", &["R1.3"]).build();
    }
}

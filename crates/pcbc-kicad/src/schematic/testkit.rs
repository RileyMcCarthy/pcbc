//! A `Schematic` stated as parts and nets, with no geometry (docs/rust-architecture.md §32.6.3): how the tests of the
//! crates that read a schematic state a circuit. A part takes its pins (number, name, type, unit) from its symbol, the
//! `SymbolDef` a library entry proves; a net is named as KiCad names it (a name with no `/` is a global label's, one
//! starting `/` a root local label's, `Net-(…)` and `unconnected-(…)` KiCad's own); a pin no net lists is a net of its
//! own, named as KiCad names a lone pin.
//!
//! Built behind the crate feature `testkit`, which the testing crates turn on as a dev-dependency.

use super::{auto_name, repeated_name, Driver, NetBy, SchMechanical, SchNet, SchPart, SchPin, Schematic, SheetInstance, KNOWN_VERSIONS};
use pcbc_model::{Place, SymbolDef};
use std::collections::{BTreeMap, BTreeSet};

/// One part of a stated sheet.
#[derive(Clone, Debug)]
pub struct Part {
    reference: String,
    symbol: SymbolDef,
    value: String,
    footprint: String,
    fields: BTreeMap<String, String>,
    dnp: bool,
    in_bom: bool,
    on_board: bool,
}

impl Part {
    /// A part drawn by `symbol`, every unit placed, fitted, in the BOM and on the board.
    pub fn new(reference: &str, symbol: &SymbolDef) -> Part {
        Part {
            reference: reference.into(),
            symbol: symbol.clone(),
            value: String::new(),
            footprint: String::new(),
            fields: BTreeMap::new(),
            dnp: false,
            in_bom: true,
            on_board: true,
        }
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

    pub fn off_board(mut self) -> Part {
        self.on_board = false;
        self
    }
}

/// A sheet stated as parts, nets and no-connect flags.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    parts: Vec<Part>,
    nets: Vec<(String, Vec<String>)>,
    no_connects: Vec<String>,
}

fn by_name(name: &str) -> NetBy {
    if name.starts_with("Net-(") {
        NetBy::Auto
    } else if name.starts_with("unconnected-(") {
        NetBy::Unconnected
    } else if name.starts_with('/') {
        NetBy::LocalLabel
    } else {
        NetBy::GlobalLabel
    }
}

fn split(pin: &str) -> (&str, &str) {
    pin.split_once('.').unwrap_or_else(|| panic!("testkit: {pin:?} is not REF.PIN"))
}

impl Sheet {
    pub fn new() -> Sheet {
        Sheet::default()
    }

    pub fn part(mut self, p: Part) -> Sheet {
        self.parts.push(p);
        self
    }

    /// A net by its name and its pins, each `REF.NUMBER`.
    pub fn net(mut self, name: &str, pins: &[&str]) -> Sheet {
        self.nets.push((name.into(), pins.iter().map(|p| p.to_string()).collect()));
        self
    }

    /// A no-connect flag on a pin (`REF.NUMBER`).
    pub fn no_connect(mut self, pin: &str) -> Sheet {
        self.no_connects.push(pin.into());
        self
    }

    /// The schematic. A pin named twice, or a pin or part that is not stated, is a mistake in the test: it panics.
    pub fn build(self) -> Schematic {
        let mut net_of: BTreeMap<(String, String), String> = BTreeMap::new();
        for (name, pins) in &self.nets {
            for p in pins {
                let (r, n) = split(p);
                let part = self.parts.iter().find(|q| q.reference == r).unwrap_or_else(|| panic!("testkit: {p}: no part {r}"));
                assert!(part.symbol.units.iter().any(|u| u.pins.iter().any(|q| q.number == n)), "testkit: {p}: {r} has no pin {n}");
                let before = net_of.insert((r.into(), n.into()), name.clone());
                assert!(before.is_none(), "testkit: {p} is on two nets");
            }
        }
        let mut parts = BTreeMap::new();
        let mut mechanical = Vec::new();
        let mut nets: BTreeMap<String, SchNet> = BTreeMap::new();
        for p in &self.parts {
            let loc = Place { file: "testkit".into(), item: format!("Symbol {}", p.reference), uuid: None, layer: None, at_mm: None, line: None };
            let uuid_path = format!("/{}", p.reference);
            if p.symbol.units.iter().all(|u| u.pins.is_empty()) {
                mechanical.push(SchMechanical { reference: p.reference.clone(), uuid_path, footprint: p.footprint.clone(), in_bom: p.in_bom, on_board: p.on_board, loc });
                continue;
            }
            let several = p.symbol.units.len() > 1;
            let mut pins: Vec<SchPin> = Vec::new();
            for u in &p.symbol.units {
                for lp in &u.pins {
                    if pins.iter().any(|q| q.number == lp.number) {
                        continue;
                    }
                    let key = (p.reference.clone(), lp.number.clone());
                    let net = net_of.get(&key).cloned().unwrap_or_else(|| {
                        auto_name(&p.reference, several.then_some(u.unit), &lp.name, &lp.number, repeated_name(&u.pins, lp), true)
                    });
                    nets.entry(net.clone())
                        .or_insert_with(|| SchNet {
                            name: net.clone(),
                            by: by_name(&net),
                            pins: BTreeSet::new(),
                            drivers: match by_name(&net) {
                                NetBy::Auto | NetBy::Unconnected => Vec::new(),
                                by => vec![Driver { name: net.clone(), by }],
                            },
                        })
                        .pins
                        .insert(key.clone());
                    pins.push(SchPin {
                        number: lp.number.clone(),
                        name: lp.name.clone(),
                        function: None,
                        etype: lp.etype.clone(),
                        unit: u.unit,
                        at_nm: (0, 0),
                        hidden: lp.hidden,
                        no_connect: self.no_connects.iter().any(|f| split(f) == (p.reference.as_str(), lp.number.as_str())),
                        net,
                    });
                }
            }
            parts.insert(
                p.reference.clone(),
                SchPart {
                    reference: p.reference.clone(),
                    uuid_path,
                    lib_id: p.symbol.name.clone(),
                    value: p.value.clone(),
                    footprint: p.footprint.clone(),
                    fields: p.fields.clone(),
                    dnp: p.dnp,
                    in_bom: p.in_bom,
                    on_board: p.on_board,
                    units: p.symbol.units.iter().map(|u| u.unit).collect(),
                    pins,
                    loc,
                },
            );
        }
        for f in &self.no_connects {
            let (r, n) = split(f);
            assert!(parts.get(r).is_some_and(|p: &SchPart| p.pins.iter().any(|q| q.number == n)), "testkit: no-connect on {f}, which is no part's pin");
        }
        Schematic {
            version: KNOWN_VERSIONS[KNOWN_VERSIONS.len() - 1],
            instances: vec![SheetInstance { uuid_path: "/".into(), name_path: "/".into(), file: "testkit".into() }],
            parts,
            mechanical,
            nets: nets.into_values().collect(),
            facts: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(text: &str) -> SymbolDef {
        crate::symbol::symbol_def(&crate::parse(text).unwrap()).unwrap()
    }

    const R: &str = r#"(symbol "Device:R" (symbol "R_1_1" (pin passive line (at 0 3.81 270) (name "~") (number "1"))
        (pin passive line (at 0 -3.81 90) (name "~") (number "2"))))"#;

    /// The answers are KiCad's naming rules applied by hand: R2's open pin 2 is `unconnected-(R2-Pad2)`, U1's unnamed
    /// pin is its own net, and a mounting hole is mechanical.
    #[test]
    fn a_stated_sheet_reads_as_its_parts_and_nets() {
        let r = symbol(R);
        let reg = symbol(
            r#"(symbol "LDO" (symbol "LDO_1_1" (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
            (pin power_out line (at 0 0 0) (name "VOUT") (number "2")) (pin no_connect line (at 0 0 0) (name "NC") (number "3"))))"#,
        );
        let hole = symbol(r#"(symbol "MountingHole" (symbol "MountingHole_0_1" (circle (center 0 0) (radius 1))))"#);
        let s = Sheet::new()
            .part(Part::new("U1", &reg).value("AP2112").footprint("pcbc:SOT-23-5").mpn("AP2112K-3.3TRG1").lcsc("C51118"))
            .part(Part::new("R1", &r).value("10k").footprint("pcbc:R_0402").dnp())
            .part(Part::new("R2", &r).value("10k").out_of_bom())
            .part(Part::new("H1", &hole).off_board())
            .net("VIN", &["U1.1", "R1.1"])
            .net("/OUT", &["U1.2", "R1.2", "R2.1"])
            .no_connect("U1.3")
            .build();
        assert!(s.facts.is_empty());
        let names: Vec<(&str, NetBy)> = s.nets.iter().map(|n| (n.name.as_str(), n.by)).collect();
        assert_eq!(
            names,
            [("/OUT", NetBy::LocalLabel), ("VIN", NetBy::GlobalLabel), ("unconnected-(R2-Pad2)", NetBy::Unconnected), ("unconnected-(U1-NC-Pad3)", NetBy::Unconnected)]
        );
        let u1 = &s.parts["U1"];
        assert_eq!((u1.fields["MPN"].as_str(), u1.fields["LCSC"].as_str(), u1.footprint.as_str()), ("AP2112K-3.3TRG1", "C51118", "pcbc:SOT-23-5"));
        assert!(u1.pins[2].no_connect && u1.pins[2].etype == "no_connect");
        assert!(s.parts["R1"].dnp && !s.parts["R2"].in_bom);
        assert_eq!(s.net_of("R2", "1"), Some("/OUT"));
        assert_eq!(s.mechanical.iter().map(|m| (m.reference.as_str(), m.on_board)).collect::<Vec<_>>(), [("H1", false)]);
    }

    #[test]
    #[should_panic(expected = "on two nets")]
    fn a_pin_on_two_nets_is_a_mistake_in_the_test() {
        let r = symbol(R);
        Sheet::new().part(Part::new("R1", &r)).net("A", &["R1.1"]).net("B", &["R1.1"]).build();
    }
}

//! A `Schematic` stated as parts and nets, with no geometry (docs/rust-architecture.md §32.6.3): how the tests of the
//! crates that read a schematic state a circuit. A part takes its pins (number, name, type, unit) from its symbol, the
//! `SymbolDef` a library entry proves; a net is named as KiCad names it (a name with no `/` is a global label's, one
//! starting `/` a root local label's, `Net-(…)` and `unconnected-(…)` KiCad's own); a pin no net lists is a net of its
//! own, named as KiCad names a lone pin.
//!
//! A part's pins are as the reader gives them (§32.6.2 rule 7): every unit is placed, and a pin of the shared unit 0 is
//! a pin of each unit, each copy on its own net. A test names a pin `REF.NUMBER`, every copy of it, or `REFU.NUMBER`
//! with the unit's letter after the reference as KiCad's names write it (`U1B.5`), that unit's copy alone.
//!
//! Built behind the crate feature `testkit`, which the testing crates turn on as a dev-dependency.

use super::{auto_name, repeated_name, Driver, NetBy, SchMechanical, SchNet, SchPart, SchPin, Schematic, SheetInstance, KNOWN_VERSIONS};
use pcbc_model::symbol::unit_letter;
use pcbc_model::{Place, SymbolDef};
use std::collections::{BTreeMap, BTreeSet};

/// One copy of a part's pin: (reference, number, unit).
type PinCopy = (String, String, u32);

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

/// The copies a pin's name in a test stands for: `REF.NUMBER` every unit's, `REFU.NUMBER` unit U's.
fn copies(parts: &[Part], pin: &str) -> Vec<PinCopy> {
    let (r, n) = split(pin);
    let drawn = |p: &Part, unit: Option<u32>| -> Vec<PinCopy> {
        p.symbol
            .units
            .iter()
            .filter(|u| unit.is_none_or(|w| w == u.unit) && u.pins.iter().any(|q| q.number == n))
            .map(|u| (p.reference.clone(), n.to_string(), u.unit))
            .collect()
    };
    let found = match parts.iter().find(|p| p.reference == r) {
        Some(p) => drawn(p, None),
        None => parts
            .iter()
            .flat_map(|p| p.symbol.units.iter().filter(|u| format!("{}{}", p.reference, unit_letter(u.unit)) == r).map(move |u| (p, u.unit)))
            .flat_map(|(p, unit)| drawn(p, Some(unit)))
            .collect(),
    };
    assert!(!found.is_empty(), "testkit: {pin}: no part's pin");
    found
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

    /// The schematic. A copy of a pin on two nets, or a pin or part that is not stated, is a mistake in the test: it
    /// panics.
    pub fn build(self) -> Schematic {
        let mut net_of: BTreeMap<PinCopy, String> = BTreeMap::new();
        for (name, pins) in &self.nets {
            for p in pins {
                for copy in copies(&self.parts, p) {
                    let before = net_of.insert(copy, name.clone());
                    assert!(before.is_none(), "testkit: {p} is on two nets");
                }
            }
        }
        let flagged: BTreeSet<PinCopy> = self.no_connects.iter().flat_map(|f| copies(&self.parts, f)).collect();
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
                    let copy = (p.reference.clone(), lp.number.clone(), u.unit);
                    let net = net_of.get(&copy).cloned().unwrap_or_else(|| {
                        auto_name(&p.reference, several.then_some(u.unit), &lp.name, &lp.number, repeated_name(&u.pins, lp), true)
                    });
                    let no_connect = flagged.contains(&copy);
                    let entry = nets.entry(net.clone()).or_insert_with(|| SchNet {
                        name: net.clone(),
                        by: by_name(&net),
                        pins: BTreeSet::new(),
                        drivers: match by_name(&net) {
                            NetBy::Auto | NetBy::Unconnected => Vec::new(),
                            by => vec![Driver { name: net.clone(), by }],
                        },
                        no_connect: false,
                    });
                    entry.pins.insert((p.reference.clone(), lp.number.clone()));
                    entry.no_connect |= no_connect;
                    pins.push(SchPin {
                        number: lp.number.clone(),
                        name: lp.name.clone(),
                        function: None,
                        etype: lp.etype.clone(),
                        unit: u.unit,
                        at_nm: (0, 0),
                        hidden: lp.hidden,
                        no_connect,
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
        assert!(s.net("unconnected-(U1-NC-Pad3)").unwrap().no_connect && !s.net("VIN").unwrap().no_connect);
        assert!(s.parts["R1"].dnp && !s.parts["R2"].in_bom);
        assert_eq!(s.net_of("R2", "1"), Some("/OUT"));
        assert_eq!(s.mechanical.iter().map(|m| (m.reference.as_str(), m.on_board)).collect::<Vec<_>>(), [("H1", false)]);
    }

    /// The testkit states a shared unit's pin as the reader reads it (§32.6.2 rule 7): the circuit of
    /// `kat/shared_unit_pins`, stated by its nets with a unit's copy named `U1A.5`, is the reader's reading of that
    /// sheet, net for net and each part's pin copies on the same nets. The symbols are the sheet's own.
    #[test]
    fn a_shared_unit_pin_is_stated_as_the_reader_reads_it() {
        use crate::files::{KicadProject, ProjectFile};
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/schematic/kat/shared_unit_pins");
        let file = |n: &str| ProjectFile { name: n.into(), sha: String::new(), bytes: std::fs::read(dir.join(n)).unwrap() };
        let project = KicadProject { dir: dir.clone(), stem: "fx".into(), pro: file("fx.kicad_pro"), pcb: None, sch: file("fx.kicad_sch"), sheets: vec![], dru: None };
        let read = crate::schematic::read(&project).unwrap();
        let tree = crate::parse(std::str::from_utf8(&project.sch.bytes).unwrap()).unwrap();
        let def = |name: &str| {
            let node = tree.child("lib_symbols").unwrap().children("symbol").find(|s| s.arg(0) == Some(name)).unwrap();
            crate::symbol::symbol_def(node).unwrap()
        };
        let (shared, r) = (def("kat:SHARED"), def("Device:R"));
        let stated = Sheet::new()
            .part(Part::new("U1", &shared).value("SHARED"))
            .part(Part::new("U2", &shared).value("SHARED"))
            .part(Part::new("R1", &r).value("1k"))
            .part(Part::new("R2", &r).value("1k"))
            .net("X", &["U1A.5"])
            .net("Y", &["U2A.5", "R1.1"])
            .net("Z", &["U2B.5", "R2.1"])
            .build();
        let nets = |s: &Schematic| s.nets.iter().map(|n| (n.name.clone(), n.pins.clone())).collect::<Vec<_>>();
        assert_eq!(nets(&stated), nets(&read));
        let pins = |s: &Schematic| {
            s.parts.values().map(|p| (p.reference.clone(), p.pins.iter().map(|q| (q.unit, q.number.clone(), q.net.clone())).collect::<Vec<_>>())).collect::<Vec<_>>()
        };
        assert_eq!(pins(&stated), pins(&read));
    }

    #[test]
    #[should_panic(expected = "on two nets")]
    fn a_unit_copy_on_two_nets_is_a_mistake_in_the_test() {
        let shared = symbol(
            r#"(symbol "S" (symbol "S_0_1" (pin passive line (at 0 0 0) (name "V") (number "5"))) (symbol "S_1_1" (pin passive line (at 1 0 0) (name "A") (number "1")))
            (symbol "S_2_1" (pin passive line (at 1 0 0) (name "B") (number "2"))))"#,
        );
        Sheet::new().part(Part::new("U1", &shared)).net("A", &["U1.5"]).net("B", &["U1B.5"]).build();
    }

    #[test]
    #[should_panic(expected = "on two nets")]
    fn a_pin_on_two_nets_is_a_mistake_in_the_test() {
        let r = symbol(R);
        Sheet::new().part(Part::new("R1", &r)).net("A", &["R1.1"]).net("B", &["R1.1"]).build();
    }
}

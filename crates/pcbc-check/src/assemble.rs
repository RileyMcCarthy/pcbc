//! `assemble`: the design of a project's fitted circuit, from the sheet's circuit (KiCad's netlist export), the physics
//! file and the part library (docs/rust-architecture.md §32.3.2, §32.4 step 4). The sheet is the circuit; the physics
//! file states only requirements, and each is resolved against the sheet here, by KiCad's names exactly.
//!
//! - **Binding.** Every part in the BOM binds to exactly one entry by (MPN, footprint name), DNP included; a part out
//!   of the BOM binds none. The sheet's embedded symbol, Value and LCSC are held to the entry's.
//! - **The fitted circuit** is the BOM parts that are not DNP: the design's instances. A requirement naming a part
//!   outside it is `spec.not_fitted`; that part's pins still sit on their nets, as pins of no device.
//! - **Resolution.** Every statement's nets, pins and parts against the sheet (requirements, bridges and planes);
//!   every net the sheet names stated once.
//! - **Open pins.** `pin.unbound`, read from the sheet's no-connect flags and the entry.

use crate::circuit::prefix_fits;
use pcbc_kicad::circuit::{Circuit, NetBy, Part};
use pcbc_model::{
    Design, Device, Fact, Instance, Library, Net, NetKind, Num, PadRef, PartDef, Physics, Place, ReqBody, Requirement,
    Source, Span, Subject, Unit,
};
use std::collections::{BTreeMap, BTreeSet};

/// The BOM fields, spelt exactly so (`pcbc_model::part::BOM_FIELDS`).
const MPN: &str = "MPN";
const LCSC: &str = "LCSC";

/// The design of the fitted circuit, every finding of the circuit, the physics file, the library and the binding a
/// fact in its `load_facts`.
///
/// A physics file that stopped loading is a prefix of itself: what it has not reached is not missing, so the design
/// holds only the facts of the circuit, the file and the library, and nothing is resolved or bound against it.
pub fn assemble(circuit: &Circuit, physics: &Physics, library: &Library) -> Design {
    let mut facts: Vec<Fact> = circuit.facts.clone();
    facts.extend(physics.facts.iter().cloned());
    facts.extend(library.facts.iter().cloned());
    if physics.stopped {
        return Design { source: physics.file.clone(), load_facts: facts, stopped: true, sheet: true, ..Design::default() };
    }
    let sheet = Sheet::of(circuit);
    let mut entries: BTreeMap<&str, &PartDef> = BTreeMap::new();
    for part in circuit.parts.values() {
        if let Some(f) = misspelt_fields(part) {
            facts.push(f);
        }
        if part.in_bom {
            match bind(part, library) {
                Ok(def) => {
                    facts.extend(held_to_entry(part, def));
                    entries.insert(&part.reference, def);
                }
                Err(f) => facts.push(*f),
            }
        }
        facts.extend(pin_split(part, entries.get(part.reference.as_str()).copied(), &sheet));
    }
    let mut instances = Vec::new();
    for part in circuit.parts.values().filter(|p| fitted(p)) {
        let def = entries.get(part.reference.as_str()).copied();
        if let Some(def) = def {
            facts.extend(open_pins(part, def, &sheet));
        }
        instances.push(instance(part, def, &sheet));
    }
    facts.extend(nets_stated(circuit, physics));
    let resolver = Resolver { circuit, sheet: &sheet };
    for req in &physics.spec {
        facts.extend(resolver.requirement(req));
    }
    for br in &physics.bridges {
        facts.extend(resolver.bridge(br));
    }
    for plane in &physics.planes {
        facts.extend(resolver.plane(plane));
    }
    // KiCad's lone-pin `unconnected-(…)` nets are open pins, bound to no net (§32.3.2), so they are no nets of the
    // design: nothing is derived of them and no rule names them.
    let nets = circuit
        .nets
        .iter()
        .filter(|n| !(n.by == NetBy::Unconnected && n.pins.len() == 1))
        .map(|n| match physics.stated(&n.name) {
            Some(s) => Net { name: n.name.clone(), kind: s.kind, at: s.at.clone() },
            None => Net {
                name: n.name.clone(),
                kind: if n.by == NetBy::Sheet { NetKind::Owed } else { NetKind::Unlabelled },
                at: Span::new(circuit.instances.first().map_or("", |i| i.file.as_str()), 0, 0),
            },
        })
        .collect();
    let mut reads = physics.reads.clone();
    reads.extend(library.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    Design {
        source: physics.file.clone(),
        board: physics.board.clone(),
        planes: physics.planes.clone(),
        nets,
        library: library.parts.clone(),
        instances,
        spec: physics.spec.clone(),
        bridges: physics.bridges.clone(),
        reads,
        load_facts: facts,
        stopped: physics.stopped,
        sheet: true,
    }
}

/// A part in the fitted circuit: in the BOM and not DNP.
pub fn fitted(part: &Part) -> bool {
    part.in_bom && !part.dnp
}

/// The sheet, looked up: each pin's nets by (reference, number), and each net's pin count.
struct Sheet<'c> {
    nets_of: BTreeMap<(String, String), Vec<&'c str>>,
    size: BTreeMap<&'c str, usize>,
    /// KiCad's `unconnected-(…)` nets of one pin: such a pin is open, on no net of the part model.
    lone: BTreeSet<&'c str>,
}

impl<'c> Sheet<'c> {
    fn of(circuit: &'c Circuit) -> Sheet<'c> {
        let mut nets_of: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();
        for p in circuit.parts.values() {
            for pin in &p.pins {
                nets_of.entry((p.reference.clone(), pin.number.clone())).or_default().push(&pin.net);
            }
        }
        Sheet {
            nets_of,
            size: circuit.nets.iter().map(|n| (n.name.as_str(), n.pins.len())).collect(),
            lone: circuit
                .nets
                .iter()
                .filter(|n| n.by == NetBy::Unconnected && n.pins.len() == 1)
                .map(|n| n.name.as_str())
                .collect(),
        }
    }

    fn nets(&self, reference: &str, number: &str) -> &[&'c str] {
        self.nets_of.get(&(reference.to_string(), number.to_string())).map_or(&[], Vec::as_slice)
    }
}

fn place(part: &Part) -> Place {
    part.loc.clone()
}

fn on_part(part: &Part, f: Fact) -> Fact {
    f.subject(Subject::Part { reference: part.reference.clone() }).place(place(part))
}

/// The footprint name a Footprint field gives, after its library nickname (`buck:SOT-23-6_…` → `SOT-23-6_…`).
pub fn footprint_name(field: &str) -> &str {
    field.split_once(':').map_or(field, |(_, name)| name)
}

/// A field name that spells a BOM field another way (`LCSC Part`, `Mpn`, `lcsc`): the field it means, else None.
fn bom_field_meant(name: &str) -> Option<&'static str> {
    let letters: String = name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase();
    let meant = if letters == "mpn" || letters == "manufacturerpartnumber" {
        MPN
    } else if letters.starts_with("lcsc") {
        LCSC
    } else if letters == "manufacturer" || letters == "mfr" {
        "Manufacturer"
    } else {
        return None;
    };
    (name != meant).then_some(meant)
}

/// `sch.field_name`: one per placed symbol that spells a BOM field another way; such a field is not read.
fn misspelt_fields(part: &Part) -> Option<Fact> {
    let misspelt: Vec<String> = part
        .fields
        .keys()
        .filter_map(|k| bom_field_meant(k).map(|m| format!("{k:?} (read as {m} only if spelt so)")))
        .collect();
    if misspelt.is_empty() {
        return None;
    }
    Some(on_part(
        part,
        Fact::warning(
            "sch.field_name",
            format!(
                "{}: field {} is not read: the BOM fields are spelt MPN, LCSC and Manufacturer",
                part.reference,
                misspelt.join(", ")
            ),
        )
        .items(part.fields.keys().filter(|k| bom_field_meant(k).is_some()).cloned()),
    ))
}

/// The one entry a BOM part binds to, by (MPN, footprint name); `part.unbound` or `part.ambiguous` when not one.
pub fn bind<'l>(part: &Part, library: &'l Library) -> Result<&'l PartDef, Box<Fact>> {
    let mpn = part.fields.get(MPN).map(|s| s.trim()).unwrap_or_default();
    let footprint = footprint_name(part.footprint.trim());
    let carries = format!(
        "MPN {}, footprint {}",
        if mpn.is_empty() { "empty".to_string() } else { format!("{mpn:?}") },
        if footprint.is_empty() { "empty".to_string() } else { format!("{footprint:?}") }
    );
    if mpn.is_empty() || footprint.is_empty() {
        return Err(Box::new(on_part(
            part,
            Fact::error(
                "part.unbound",
                format!("{} binds no part entry: its {carries}; a part binds by its MPN field and its Footprint field's name", part.reference),
            )
            .items([part.reference.clone()]),
        )));
    }
    let found: Vec<&PartDef> = library
        .parts
        .iter()
        .filter(|d| d.mpn.trim() == mpn && d.footprint.as_ref().is_some_and(|g| g.name == footprint))
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(Box::new(on_part(
            part,
            Fact::error(
                "part.unbound",
                format!("{} binds no part entry: its {carries}, and no entry under components/ has that MPN on that footprint", part.reference),
            )
            .items([part.reference.clone()]),
        ))),
        many => Err(Box::new(on_part(
            part,
            Fact::error(
                "part.ambiguous",
                format!(
                    "{} ({carries}) matches {} entries: {}; one (MPN, footprint) is one entry",
                    part.reference,
                    many.len(),
                    many.iter().map(|d| d.key.as_str()).collect::<Vec<_>>().join(", ")
                ),
            )
            .items(many.iter().map(|d| d.key.clone())),
        ))),
    }
}

/// A symbol pin's name as KiCad's export writes it: `~` is no name.
fn shown(name: &str) -> &str {
    if name == "~" {
        ""
    } else {
        name
    }
}

/// What binding holds a part's sheet to its entry: the embedded symbol's pins, the Value, the LCSC number and the
/// reference's prefix.
fn held_to_entry(part: &Part, def: &PartDef) -> Vec<Fact> {
    let mut out = Vec::new();
    let mut fact = |f: Fact| out.push(on_part(part, f));
    if let Some(sym) = &def.symbol {
        let mut entry: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
        for u in &sym.units {
            for p in &u.pins {
                entry.entry(p.number.as_str()).or_insert((shown(&p.name), p.etype.as_str()));
            }
        }
        let sheet: BTreeMap<&str, (&str, &str)> =
            part.symbol.iter().map(|(n, p)| (n.as_str(), (p.name.as_str(), p.etype.as_str()))).collect();
        let numbers: BTreeSet<&str> = entry.keys().chain(sheet.keys()).copied().collect();
        let differ: Vec<String> = numbers
            .into_iter()
            .filter_map(|n| match (sheet.get(n), entry.get(n)) {
                (Some(s), Some(e)) if s == e => None,
                (Some((sn, st)), Some((en, et))) => {
                    Some(format!("pin {n}: the sheet's {sn:?} {st}, the entry's {en:?} {et}"))
                }
                (Some(_), None) => Some(format!("pin {n}: on the sheet's symbol only")),
                (None, _) => Some(format!("pin {n}: on the entry's symbol only")),
            })
            .collect();
        if !differ.is_empty() {
            fact(
                Fact::error(
                    "part.symbol_differs",
                    format!(
                        "{}: the sheet's embedded symbol differs from entry {}'s {}: {}",
                        part.reference,
                        def.key,
                        def.symbol_file.as_deref().unwrap_or("symbol"),
                        differ.join("; ")
                    ),
                )
                .items(differ),
            );
        }
    }
    if let Some(want) = &def.value {
        let prefix = match def.device {
            Device::Resistor => Some("R"),
            Device::Capacitor => Some("C"),
            _ => None,
        };
        let same = match prefix {
            Some(p) => {
                match (pcbc_model::num::passive_value(p, &part.value), pcbc_model::num::passive_value(p, want)) {
                    // Each read correctly rounded from its decimal: one quantity written two ways is one number.
                    (Some(a), Some(b)) => a == b,
                    _ => part.value.trim() == want.trim(),
                }
            }
            None => part.value.trim() == want.trim(),
        };
        if !same {
            fact(
                Fact::error(
                    "part.value_differs",
                    format!(
                        "{}: the sheet's Value {:?} is not entry {}'s value {want:?}",
                        part.reference, part.value, def.key
                    ),
                )
                .items([part.value.clone(), want.clone()]),
            );
        }
    }
    let sheet_lcsc = part.fields.get(LCSC).map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty());
    if let Some(lcsc) = sheet_lcsc {
        let entry_lcsc = def.lcsc.as_deref().map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty());
        if entry_lcsc.as_deref() != Some(lcsc.as_str()) {
            fact(
                Fact::error(
                    "part.lcsc_differs",
                    format!(
                        "{}: the sheet's LCSC {lcsc} is not entry {}'s {}",
                        part.reference,
                        def.key,
                        entry_lcsc
                            .as_deref()
                            .map_or_else(|| "(none: the entry states no lcsc=)".to_string(), |l| format!("lcsc={l}"))
                    ),
                )
                .items([lcsc.clone()]),
            );
        }
    }
    if !prefix_fits(&part.reference, &def.prefix) {
        fact(
            Fact::error(
                "instance.prefix",
                format!(
                    "reference {} does not start with {}'s prefix {} (the prefix, then a number, an underscore or nothing)",
                    part.reference, def.name, def.prefix
                ),
            )
            .items([def.prefix.clone()]),
        );
    }
    out
}

/// The pin names a part's pin numbers carry: the entry's for a bound part (a pin holds all its pads), else the
/// sheet's symbol's (a pin with no name is its number).
fn pin_names<'a>(part: &'a Part, def: Option<&'a PartDef>) -> BTreeMap<&'a str, &'a str> {
    match def {
        Some(d) => d.pins.iter().flat_map(|p| p.pads.iter().map(move |n| (n.as_str(), p.name.as_str()))).collect(),
        None => part
            .symbol
            .iter()
            .map(|(n, p)| (n.as_str(), if p.name.is_empty() { n.as_str() } else { p.name.as_str() }))
            .collect(),
    }
}

/// `part.pin_split`: pins of one name on different nets. A number KiCad puts on two nets is `sch.pin_on_two_nets`,
/// not counted again here, and a pin alone on KiCad's `unconnected-(…)` net is open, on no net.
fn pin_split(part: &Part, def: Option<&PartDef>, sheet: &Sheet) -> Option<Fact> {
    let names = pin_names(part, def);
    let mut nets: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for pin in &part.pins {
        if sheet.nets(&part.reference, &pin.number).len() > 1 || sheet.lone.contains(pin.net.as_str()) {
            continue;
        }
        if let Some(name) = names.get(pin.number.as_str()) {
            nets.entry(name).or_default().insert(&pin.net);
        }
    }
    let split: Vec<String> = nets
        .iter()
        .filter(|(_, n)| n.len() > 1)
        .map(|(name, n)| format!("{name} on {}", n.iter().copied().collect::<Vec<_>>().join(", ")))
        .collect();
    (!split.is_empty()).then(|| {
        on_part(
            part,
            Fact::error(
                "part.pin_split",
                format!(
                    "{}: pins of one name sit on different nets ({}): a pin is one name holding all its pads, on one net",
                    part.reference,
                    split.join("; ")
                ),
            )
            .items(split),
        )
    })
}

/// `pin.unbound` (§32.3.4): a pin of a fitted, bound part on no net of two or more pins, when it has no no-connect
/// flag and its entry does not let it float, or whatever its flag when the part is a two-terminal device.
fn open_pins(part: &Part, def: &PartDef, sheet: &Sheet) -> Option<Fact> {
    let two = def.device.two_terminal();
    let mut open: Vec<&str> = Vec::new();
    for pin in &def.pins {
        let unbound = pin.pads.iter().any(|n| {
            let nets = sheet.nets(&part.reference, n);
            let alone = nets.iter().all(|net| sheet.size.get(net).copied().unwrap_or(0) < 2);
            let flagged = part.pins.iter().any(|p| &p.number == n && p.no_connect);
            alone && (two || (!flagged && !pin.optional))
        });
        if unbound {
            open.push(&pin.name);
        }
    }
    if open.is_empty() {
        return None;
    }
    let why = if two {
        format!("{} is a two-terminal {}, which does its work between its two pins: an open pin leaves it doing nothing, flag or not", part.reference, def.device)
    } else {
        "flag each with a no-connect on the sheet, or wire it".to_string()
    };
    Some(on_part(
        part,
        Fact::error(
            "pin.unbound",
            format!(
                "{} ({}): pins on no net of two or more pins: {} ({why})",
                part.reference,
                def.name,
                open.join(", ")
            ),
        )
        .items(open.iter().map(|s| s.to_string())),
    ))
}

/// A fitted part as the design's instance: its entry (none when unbound), its Value (a resistor's or capacitor's
/// read as a quantity), each pin name's net, and the names its no-connect flags stand on. A pin alone on KiCad's
/// `unconnected-(…)` net is open: bound to no net.
fn instance(part: &Part, def: Option<&PartDef>, sheet: &Sheet) -> Instance {
    let names = pin_names(part, def);
    let mut pins = BTreeMap::new();
    let mut no_connect = Vec::new();
    for pin in &part.pins {
        let Some(name) = names.get(pin.number.as_str()) else { continue };
        if pin.no_connect && !no_connect.iter().any(|n| n == name) {
            no_connect.push(name.to_string());
        }
        if !sheet.lone.contains(pin.net.as_str()) {
            pins.entry(name.to_string()).or_insert_with(|| pin.net.clone());
        }
    }
    let quantity = def.and_then(|d| {
        let (prefix, unit) = match d.device {
            Device::Resistor => ("R", Unit::Ohm),
            Device::Capacitor => ("C", Unit::F),
            _ => return None,
        };
        let v = pcbc_model::num::passive_value(prefix, &part.value)?;
        Some(Num::new(
            v,
            unit,
            Source::Written { cite: Some(format!("{}: {}'s Value {:?}", part.loc.file, part.reference, part.value)) },
        ))
    });
    Instance {
        reference: part.reference.clone(),
        part: def.map(|d| d.key.clone()).unwrap_or_default(),
        value: Some(part.value.clone()),
        quantity,
        pins,
        no_connect,
        refused: Vec::new(),
        at: Span::new(part.loc.file.clone(), 0, 0),
        trace: Vec::new(),
    }
}

/// A net name the sheet does not have: KiCad's own form is `spec.auto_net`, any other `spec.unknown_net`, naming the
/// sheet's nets that end in it.
fn missing_net(circuit: &Circuit, who: &str, net: &str) -> Option<Fact> {
    if NetBy::of(net) != NetBy::Sheet {
        return Some(Fact::error(
            "spec.auto_net",
            format!("{who}: {net} is a name KiCad made from a reference and a pin, which re-annotating the sheet changes; label the net on the sheet to state it"),
        )
        .items([net.to_string()]));
    }
    if circuit.net(net).is_some() {
        return None;
    }
    let ending: Vec<&str> = circuit.nets.iter().map(|n| n.name.as_str()).filter(|n| n.ends_with(net)).collect();
    let hint =
        if ending.is_empty() { String::new() } else { format!("; its nets ending in {net}: {}", ending.join(", ")) };
    Some(
        Fact::error("spec.unknown_net", format!("{who}: the sheet has no net {net}{hint}"))
            .items(ending.iter().map(|s| s.to_string())),
    )
}

/// Each net statement against the sheet, and `net.unstated` on each net the sheet names that none states.
fn nets_stated(circuit: &Circuit, physics: &Physics) -> Vec<Fact> {
    let mut out = Vec::new();
    for s in &physics.nets {
        let subject = if s.statement == "Rail" {
            Subject::Rail { net: s.net.clone() }
        } else {
            Subject::Net { net: s.net.clone() }
        };
        if let Some(f) = missing_net(circuit, &format!("{}({:?})", s.statement, s.net), &s.net) {
            let mut f = f.at(Some(s.at.clone())).trace(s.trace.clone()).subject(subject.clone());
            if let Some(r) = physics.spec.iter().find(|r| r.subject == subject && r.at == s.at) {
                f = f.req(&r.id);
            }
            out.push(f);
        }
    }
    let root = circuit.instances.first().map_or("", |i| i.file.as_str());
    for net in circuit.nets.iter().filter(|n| n.by == NetBy::Sheet && physics.stated(&n.name).is_none()) {
        out.push(
            Fact::error(
                "net.unstated",
                format!("{}: the sheet names it, and no Ground, Rail or Net of {} states it", net.name, physics.file),
            )
            .subject(Subject::Net { net: net.name.clone() })
            .place(Place {
                file: root.to_string(),
                item: format!("Net {}", net.name),
                uuid: None,
                layer: None,
                at_mm: None,
                line: None,
            })
            .items([net.name.clone()]),
        );
    }
    out
}

/// Resolution of statements against the sheet.
struct Resolver<'c> {
    circuit: &'c Circuit,
    sheet: &'c Sheet<'c>,
}

impl Resolver<'_> {
    fn net(&self, who: &str, net: &str) -> Option<Fact> {
        missing_net(self.circuit, who, net)
    }

    /// A part a statement names: on the sheet with pins, and in the fitted circuit.
    fn part(&self, who: &str, reference: &str, code: &'static str) -> Result<&Part, Box<Fact>> {
        let Some(part) = self.circuit.parts.get(reference) else {
            let what = if self.circuit.mechanical.iter().any(|m| m.reference == reference) {
                "is a symbol with no pin (a hole, a fiducial), no part"
            } else {
                "is no part of the sheet"
            };
            let message = format!("{who}: {reference} {what}");
            return Err(Box::new(if code == "spec.unknown_part" {
                Fact::error("spec.unknown_part", message)
            } else {
                Fact::error("spec.unknown_pad", message)
            }));
        };
        if !fitted(part) {
            let why = if part.dnp { "marked DNP" } else { "out of the BOM" };
            return Err(Box::new(
                Fact::error(
                    "spec.not_fitted",
                    format!("{who}: {reference} is {why}, outside the fitted circuit: it is no device to judge"),
                )
                .items([reference.to_string()]),
            ));
        }
        Ok(part)
    }

    /// The pin numbers a `REF.PIN` names on the sheet's symbol: every number of a pin named so, else the number.
    fn pad(&self, who: &str, pad: &PadRef) -> Result<(&Part, Vec<String>, String), Box<Fact>> {
        let part = self.part(who, &pad.part, "spec.unknown_pad")?;
        let by_name: Vec<String> = part
            .symbol
            .iter()
            .filter(|(_, p)| !p.name.is_empty() && p.name == pad.pin)
            .map(|(n, _)| n.clone())
            .collect();
        let by_number = part.symbol.get(&pad.pin);
        match (by_name.is_empty(), by_number) {
            (false, Some(other)) if other.name != pad.pin => Err(Box::new(Fact::error(
                "spec.ambiguous_pin",
                format!(
                    "{who}: {pad}: {} is the name of pin {} and the number of pin {}; name the pin, or the pad by a name no pin has",
                    pad.pin,
                    by_name.join(", "),
                    if other.name.is_empty() { pad.pin.clone() } else { other.name.clone() }
                ),
            ))),
            (false, _) => Ok((part, by_name, pad.pin.clone())),
            (true, Some(p)) => Ok((part, vec![pad.pin.clone()], if p.name.is_empty() { pad.pin.clone() } else { p.name.clone() })),
            (true, None) => Err(Box::new(Fact::error(
                "spec.unknown_pad",
                format!("{who}: {pad}: {}'s symbol has no pin named or numbered {}", pad.part, pad.pin),
            ))),
        }
    }

    /// A pad that resolves; with `net`, a station that must stand on it.
    fn station(&self, who: &str, pad: &PadRef, net: Option<&str>) -> Option<Fact> {
        let (part, numbers, name) = match self.pad(who, pad) {
            Ok(r) => r,
            Err(f) => return Some(*f),
        };
        let net = net?;
        let on: BTreeSet<&str> =
            numbers.iter().flat_map(|n| self.sheet.nets(&part.reference, n).iter().copied()).collect();
        if on.len() == 1 && on.contains(net) {
            return None;
        }
        let shown = if on.is_empty() {
            "no net".to_string()
        } else {
            format!("net {}", on.into_iter().collect::<Vec<_>>().join(", "))
        };
        Some(Fact::error("spec.pad_net", format!("{who}: station {pad} is pin {name} on {shown}, not on {net}")))
    }

    fn requirement(&self, req: &Requirement) -> Vec<Fact> {
        let who = req.id.as_str();
        let mut out: Vec<Option<Fact>> = Vec::new();
        let net = |n: &str| self.net(who, n);
        match &req.subject {
            // A Rail's and a Net's subject is its net statement's, resolved with it (`nets_stated`).
            Subject::Rail { .. } | Subject::Net { .. } => {}
            Subject::Path { net: n, stations } => {
                let known = net(n);
                let on = known.is_none().then_some(n.as_str());
                out.push(known);
                out.extend(stations.iter().map(|s| self.station(who, s, on)));
            }
            Subject::Pair { p, n } => out.extend([net(p), net(n)]),
            Subject::Bus { nets } => out.extend(nets.iter().map(|n| net(n))),
            Subject::Loop { pads } => out.extend(pads.iter().map(|p| self.station(who, p, None))),
            Subject::Pad { pad } => out.push(self.station(who, pad, None)),
            Subject::NetToNet { victim, aggressor } => out.extend([net(victim), net(aggressor)]),
            Subject::Domains { a, b } => out.extend(a.iter().chain(b).map(|n| net(n))),
            Subject::Part { reference } => out.push(self.part(who, reference, "spec.unknown_part").err().map(|f| *f)),
            _ => {}
        }
        match &req.body {
            ReqBody::Path { draws, reference, .. } => {
                out.extend(draws.iter().map(|(p, _)| self.station(who, p, None)));
                out.extend(reference.iter().map(|r| net(r)));
            }
            ReqBody::Pair { reference, .. } => out.extend(reference.iter().map(|r| net(r))),
            ReqBody::Under { nets, routes, .. } => {
                out.extend(nets.iter().flatten().map(|n| net(n)));
                out.extend(routes.iter().flatten().map(|p| self.station(who, p, None)));
            }
            _ => {}
        }
        out.into_iter().flatten().map(|f| crate::on(req, f)).collect()
    }

    /// A Plane's net.
    fn plane(&self, plane: &pcbc_model::Plane) -> Option<Fact> {
        let f = self.net(&format!("Plane({:?})", plane.net), &plane.net)?;
        Some(f.at(Some(plane.at.clone())).subject(Subject::Net { net: plane.net.clone() }))
    }

    /// A Bridge's grounds and the part (or, off the board, the pads) that ties them.
    fn bridge(&self, br: &pcbc_model::Bridge) -> Vec<Fact> {
        let who = format!("Bridge({:?}, {:?})", br.a, br.b);
        let mut out = vec![self.net(&who, &br.a), self.net(&who, &br.b)];
        for at in &br.via {
            out.push(match PadRef::parse(at) {
                Some(pad) => self.station(&who, &pad, None),
                None => self.part(&who, at, "spec.unknown_part").err().map(|f| *f),
            });
        }
        out.into_iter()
            .flatten()
            .map(|f| f.at(Some(br.at.clone())).subject(Subject::Grounds { a: br.a.clone(), b: br.b.clone() }))
            .collect()
    }
}

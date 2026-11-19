//! The circuit as the sheet sees it: one sheet symbol per part (one per unit for a part of several), each pin with its
//! net, and the library of symbols the sheet carries.

use crate::geom::{rect, Rect};
use pcbc_model::sch::SchCore;
use pcbc_model::{Design, Device, Fact, NetKind, SymbolDef};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Signal,
    Power,
    Ground,
}

impl Kind {
    pub fn is_supply(self) -> bool {
        matches!(self, Kind::Power | Kind::Ground)
    }
}

#[derive(Clone, Debug)]
pub struct NetInfo {
    /// The design's name: what decisions and facts name.
    pub name: String,
    /// The name the sheet prints (its labels): the design's, or a Pair member's KiCad pair name
    /// (`pcbc_model::pairs::pair_labels`).
    pub label: String,
    pub kind: Kind,
    /// The longest wire drawn between two pins of it, mm (`SchNet`, else `SchSheet(wire_mm=)`, else the sheet's own).
    pub wire_mm: f64,
}

#[derive(Clone, Debug)]
pub struct SPin {
    pub number: String,
    /// As the symbol prints it.
    pub name: String,
    /// The library frame: the electrical end, and the direction toward the body.
    pub at: (f64, f64),
    pub angle: u32,
    pub length: f64,
    pub net: Option<u32>,
    /// The board's name of the pin (what `KEY.PIN` may name), when the symbol pin lands on one.
    pub board_name: Option<String>,
    pub etype: String,
}

#[derive(Clone, Debug)]
pub struct Sym {
    /// `R1`, or `U1:B` for one unit of a part of several.
    pub key: String,
    pub reference: String,
    pub unit: u32,
    pub units: u32,
    /// Index into `Board::libs`.
    pub lib: usize,
    pub value: String,
    /// The footprint the board places for it (`pcbc:<name>`), its Footprint field.
    pub footprint: String,
    /// Its part's BOM fields (`PartDef::bom_fields`): MPN, LCSC and Manufacturer, each one it has.
    pub fields: Vec<(String, String)>,
    /// In the bill of materials: not when its footprint excludes it.
    pub in_bom: bool,
    pub device: Device,
    pub pins: Vec<SPin>,
    /// The unit's graphics, library frame (its pins' box when it draws none).
    pub graphics: Rect,
    /// Board order of the part (units of one part share it).
    pub order: usize,
}

impl Sym {
    pub fn two_pin(&self) -> bool {
        self.pins.len() == 2
    }

    pub fn connector(&self) -> bool {
        self.device == Device::Connector
    }

    /// The reference as KiCad prints it: `U1B` for unit B.
    pub fn shown(&self) -> String {
        if self.units > 1 {
            format!("{}{}", self.reference, pcbc_model::symbol::unit_letter(self.unit))
        } else {
            self.reference.clone()
        }
    }

    /// The pin `token` names: a board pin name, a symbol pin name, or a pin number.
    pub fn pin(&self, token: &str) -> Option<usize> {
        self.pins
            .iter()
            .position(|p| p.board_name.as_deref() == Some(token))
            .or_else(|| self.pins.iter().position(|p| p.name == token && !token.is_empty()))
            .or_else(|| self.pins.iter().position(|p| p.number == token))
    }

    /// How gen names a pin: its board name when no other pin of the symbol has it, else its number.
    pub fn pin_token(&self, i: usize) -> String {
        let p = &self.pins[i];
        match &p.board_name {
            Some(n) if self.pins.iter().filter(|q| q.board_name.as_deref() == Some(n)).count() == 1 => n.clone(),
            _ => p.number.clone(),
        }
    }
}

/// A symbol the sheet carries, under the name its library gives it.
#[derive(Clone, Debug)]
pub struct LibSym {
    /// Without the library nickname (`R`, `GND`, `TPS54202DDCR`).
    pub name: String,
    pub def: SymbolDef,
}

impl LibSym {
    pub fn lib_id(&self) -> String {
        format!("{}:{}", LIB_NICK, self.name)
    }
}

/// The sheet's project library nickname.
pub const LIB_NICK: &str = "pcbc";

pub struct Board {
    pub syms: Vec<Sym>,
    pub nets: Vec<NetInfo>,
    pub net_index: BTreeMap<String, u32>,
    pub libs: Vec<LibSym>,
    pub by_key: BTreeMap<String, usize>,
    /// Per net, the (symbol, pin) on it, in symbol order.
    pub pins_on: Vec<Vec<(usize, usize)>>,
    /// Per reference, its symbols (units) in unit order.
    pub units_of: BTreeMap<String, Vec<usize>>,
    pub ground_lib: usize,
    pub supply_lib: usize,
    pub flag_lib: usize,
    pub facts: Vec<Fact>,
}

impl Board {
    pub fn net(&self, i: u32) -> &NetInfo {
        &self.nets[i as usize]
    }

    pub fn sym(&self, key: &str) -> Option<usize> {
        self.by_key.get(key).copied()
    }

    /// `KEY.PIN` → (symbol, pin): KEY a symbol key, or the reference of a part of several units (the unit that draws
    /// the pin, the first one when several do).
    pub fn pin_ref(&self, token: &str) -> Option<(usize, usize)> {
        let (key, pin) = token.split_once('.')?;
        if let Some(s) = self.sym(key) {
            return Some((s, self.syms[s].pin(pin)?));
        }
        self.units_of.get(key)?.iter().find_map(|&s| Some((s, self.syms[s].pin(pin)?)))
    }

    /// How gen names a pin: `KEY.PIN`.
    pub fn pin_name(&self, s: usize, p: usize) -> String {
        format!("{}.{}", self.syms[s].key, self.syms[s].pin_token(p))
    }
}

fn add_lib(libs: &mut Vec<LibSym>, def: &SymbolDef) -> usize {
    if let Some(i) = libs.iter().position(|l| l.def.text == def.text) {
        return i;
    }
    let base: String =
        def.name.chars().map(|c| if c.is_ascii_alphanumeric() || "_-+.".contains(c) { c } else { '_' }).collect();
    let mut name = base.clone();
    let mut n = 2;
    while libs.iter().any(|l| l.name == name) {
        name = format!("{base}_{n}");
        n += 1;
    }
    let mut def = def.clone();
    if name != def.name {
        // Sub-symbols are named by their parent: renamed together.
        if let Ok(node) = pcbc_kicad::parse(&def.text) {
            def.text = pcbc_kicad::renamed_symbol(&node, &name).pretty(0);
        }
    }
    libs.push(LibSym { name, def });
    libs.len() - 1
}

/// The circuit as the sheet draws it. `power` is (ground, supply, flag).
pub fn board(design: &Design, core: &SchCore, power: [&SymbolDef; 3], sheet_wire_mm: f64) -> Board {
    let mut facts = Vec::new();
    let mut libs = Vec::new();
    let mut nets = Vec::new();
    let mut net_index = BTreeMap::new();
    let (labels, label_facts) = pcbc_model::pairs::pair_labels(design);
    facts.extend(label_facts);
    for n in &design.nets {
        let kind = match n.kind {
            NetKind::Power => Kind::Power,
            NetKind::Ground => Kind::Ground,
            _ => Kind::Signal,
        };
        let wire_mm = core.nets.iter().find(|s| s.net == n.name).map_or(sheet_wire_mm, |s| s.wire_mm);
        net_index.insert(n.name.clone(), nets.len() as u32);
        let label = labels.get(&n.name).cloned().unwrap_or_else(|| n.name.clone());
        nets.push(NetInfo { name: n.name.clone(), label, kind, wire_mm });
    }
    let mut syms = Vec::new();
    let libs_fp = design.footprint_libs();
    for (order, inst) in design.instances.iter().enumerate() {
        let Some(part) = design.part(&inst.part) else { continue };
        let Some(def) = &part.symbol else {
            facts.push(
                Fact::error(
                    "sch.no_symbol",
                    format!("{}: its part has no symbol the sheet can draw (part.symbol says why)", inst.reference),
                )
                .subject(pcbc_model::Subject::Part { reference: inst.reference.clone() }),
            );
            continue;
        };
        let lib = add_lib(&mut libs, def);
        let value = inst.shown_value(part);
        let units = def.units.len() as u32;
        for u in &def.units {
            let mut pins = Vec::new();
            for p in &u.pins {
                let board_pin = part.pins.iter().find(|bp| bp.pads.iter().any(|pad| pad == &p.number));
                let net = board_pin.and_then(|bp| inst.pins.get(&bp.name)).and_then(|n| net_index.get(n).copied());
                pins.push(SPin {
                    number: p.number.clone(),
                    name: p.name.clone(),
                    at: p.at,
                    angle: p.angle,
                    length: p.length,
                    net,
                    board_name: board_pin.map(|bp| bp.name.clone()),
                    etype: p.etype.clone(),
                });
            }
            // KiCad joins pins a symbol stacks on one point into one net: the board must bind them alike.
            let mut stacks: BTreeMap<(i64, i64), Vec<&SPin>> = BTreeMap::new();
            for p in &pins {
                stacks.entry((pcbc_kicad::sheet::iu(p.at.0), pcbc_kicad::sheet::iu(p.at.1))).or_default().push(p);
            }
            for stack in stacks.values().filter(|st| st.iter().any(|p| p.net != st[0].net)) {
                let bound: Vec<String> = stack
                    .iter()
                    .map(|p| match p.net {
                        Some(n) => format!("{} on {}", p.number, nets[n as usize].name),
                        None => format!("{} on no net", p.number),
                    })
                    .collect();
                facts.push(
                    Fact::error(
                        "sch.stacked_nets",
                        format!(
                            "{}: its symbol stacks pins {} on one point, which KiCad joins into one net",
                            inst.reference,
                            bound.join(", ")
                        ),
                    )
                    .subject(pcbc_model::Subject::Part { reference: inst.reference.clone() }),
                );
            }
            let pins_box = pins.iter().fold(None::<Rect>, |b, p| {
                let r = rect(p.at.0, p.at.1, p.at.0, p.at.1);
                Some(b.map_or(r, |b| b.union(r)))
            });
            let graphics = u.graphics.or(pins_box).unwrap_or_else(|| rect(-1.27, -1.27, 1.27, 1.27));
            let key = if units > 1 {
                format!("{}:{}", inst.reference, pcbc_model::symbol::unit_letter(u.unit))
            } else {
                inst.reference.clone()
            };
            syms.push(Sym {
                key,
                reference: inst.reference.clone(),
                unit: u.unit,
                units,
                lib,
                value: value.clone(),
                footprint: libs_fp.get(&part.key).map(|(n, _)| pcbc_model::layout::footprint_id(n)).unwrap_or_default(),
                fields: part.bom_fields(),
                in_bom: !part.footprint.as_ref().is_some_and(|g| g.exclude_from_bom),
                device: part.device,
                pins,
                graphics,
                order,
            });
        }
    }
    let ground_lib = add_lib(&mut libs, power[0]);
    let supply_lib = add_lib(&mut libs, power[1]);
    let flag_lib = add_lib(&mut libs, power[2]);
    let mut by_key = BTreeMap::new();
    let mut units_of: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut pins_on = vec![Vec::new(); nets.len()];
    for (i, s) in syms.iter().enumerate() {
        by_key.insert(s.key.clone(), i);
        units_of.entry(s.reference.clone()).or_default().push(i);
        for (j, p) in s.pins.iter().enumerate() {
            if let Some(n) = p.net {
                pins_on[n as usize].push((i, j));
            }
        }
    }
    // A supply net a part's output drives, with no power output, is drawn as a signal. KiCad's power symbols carry a
    // power input pin that must be driven, and the PWR_FLAG that would drive it is an error beside an output, a
    // tri-state, an open-collector or an open-emitter pin (its default pin map, eeschema/erc/erc_settings.cpp,
    // https://gitlab.com/kicad/code/kicad/-/raw/master/eeschema/erc/erc_settings.cpp): labels name it instead.
    for (n, on) in pins_on.iter().enumerate() {
        if !nets[n].kind.is_supply() {
            continue;
        }
        let etype = |&(s, p): &(usize, usize)| syms[s].pins[p].etype.as_str();
        let driver = on.iter().find(|x| matches!(etype(x), "output" | "tri_state" | "open_collector" | "open_emitter"));
        if let Some(&(s, p)) = driver {
            if !on.iter().any(|x| etype(x) == "power_out") {
                facts.push(Fact::note(
                    "sch.supply_as_signal",
                    format!(
                        "{}: {}.{} ({}) drives it and no power output does, so the sheet names it with labels, not power symbols (KiCad's ERC refuses a PWR_FLAG beside that pin)",
                        nets[n].name, syms[s].key, syms[s].pins[p].number, syms[s].pins[p].etype
                    ),
                ));
                nets[n].kind = Kind::Signal;
            }
        }
    }
    Board { syms, nets, net_index, libs, by_key, pins_on, units_of, ground_lib, supply_lib, flag_lib, facts }
}

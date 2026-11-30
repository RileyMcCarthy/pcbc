//! The design: the circuit, the board's physics environment and fab, the part library and the spec.

use crate::fab::FabProfile;
use crate::fact::Fact;
use crate::num::Num;
use crate::part::{PartDef, Pin};
use crate::spec::{PadRef, Requirement};
use crate::stamp::ReadLog;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a net is. The kind decides which inputs the spec must give, never a number (docs/rust-architecture.md §9).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetKind {
    Signal,
    Power,
    Ground,
    /// A switching converter's switch node: its edge and voltage set the hot-loop and EMI budgets.
    Switch,
    /// A node whose noise budget matters (a sense line, an ADC input).
    Analog,
    /// A net KiCad names itself, from a pin (`Net-(R1-Pad2)`, `unconnected-(U1-NC-Pad4)`): the physics file states
    /// nothing about it, and its voltage is derived from its parts as a signal net's is (docs/rust-architecture.md
    /// §32.2.3).
    Unlabelled,
    /// A net the sheet names whose kind is owed: `Net(kind = GAP)`, or no Ground, Rail or Net states it
    /// (`net.unstated`). Its voltage is not derived (§32.2.6).
    Owed,
}

impl NetKind {
    pub fn parse(s: &str) -> Option<NetKind> {
        match s {
            "signal" => Some(NetKind::Signal),
            "switch" => Some(NetKind::Switch),
            "analog" => Some(NetKind::Analog),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub name: String,
    pub kind: NetKind,
    pub at: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub reference: String,
    /// `PartDef::key`.
    pub part: String,
    pub value: Option<String>,
    /// A generic passive's value read as a number (`10k` → 10000 ohm, `100nF` → 1e-7 F).
    pub quantity: Option<Num>,
    /// Pin name → net name, as bound.
    pub pins: BTreeMap<String, String>,
    /// Pins this instance leaves unconnected on purpose (`IO18 = NC`).
    pub no_connect: Vec<String>,
    /// Pins the call wrote whose binding a load fact refused (`instance.pin_spelling`, `instance.pin_value`): bound to
    /// nothing, and not reported unbound a second time (`pin.unbound`).
    pub refused: Vec<String>,
    pub at: Span,
    pub trace: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plane {
    pub net: String,
    pub layer: String,
    pub at: Span,
}

/// The physical environment the spec is judged in. Every number carries `Board(source=)`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    pub ambient_c: Option<Num>,
    /// IEC 60664-1 pollution degree, 1 to 4.
    pub pollution_degree: Option<Num>,
    /// IEC 60664-1 overvoltage category, I to IV as 1 to 4.
    pub overvoltage_category: Option<Num>,
    pub altitude_m: Option<Num>,
    /// Conformal coating over the assembly (IPC-2221C Table 6-1: column B5 for external conductors, A6 for component leads). Absent: the
    /// board as declared carries no coating, so no clearance relies on one.
    pub coated: Option<bool>,
    /// `Board(source=)`: where the environment comes from.
    pub cite: Option<String>,
}

impl Environment {
    /// Every number given, by field name.
    pub fn numbers(&self) -> Vec<(&'static str, &Num)> {
        [
            ("ambient_c", &self.ambient_c),
            ("pollution_degree", &self.pollution_degree),
            ("overvoltage_category", &self.overvoltage_category),
            ("altitude_m", &self.altitude_m),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.as_ref().map(|n| (k, n)))
        .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub fab: FabProfile,
    pub environment: Environment,
    pub at: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeKind {
    Short,
    Cap,
    Bead,
    OffBoard,
}

impl BridgeKind {
    pub fn parse(s: &str) -> Option<BridgeKind> {
        match s {
            "short" => Some(BridgeKind::Short),
            "cap" => Some(BridgeKind::Cap),
            "bead" => Some(BridgeKind::Bead),
            "off_board" => Some(BridgeKind::OffBoard),
            _ => None,
        }
    }
}

/// The one point where two grounds are tied (circuit topology, checked on the netlist alone).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bridge {
    pub a: String,
    pub b: String,
    /// The part that ties them, or for `off_board` the two `REF.PAD`s that leave the board.
    pub via: Vec<String>,
    pub kind: BridgeKind,
    pub why: String,
    pub at: Span,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Design {
    /// The board file, relative to the working directory it was named from.
    pub source: String,
    pub board: Option<Board>,
    pub planes: Vec<Plane>,
    pub nets: Vec<Net>,
    pub library: Vec<PartDef>,
    pub instances: Vec<Instance>,
    pub spec: Vec<Requirement>,
    pub bridges: Vec<Bridge>,
    /// Every file loading read, by content.
    pub reads: ReadLog,
    /// What the loader itself refused or noted (a bad keyword, an unknown net, a part file that does not prove).
    pub load_facts: Vec<Fact>,
    /// Evaluation stopped before the end of the board file: the design is a prefix of the board, so only what stopped
    /// it (and what was recorded before) is reported.
    pub stopped: bool,
    /// The design is a physics file's on a sheet (`pcbc_check::assemble`), not a board.star file's.
    #[serde(default)]
    pub sheet: bool,
}

impl Design {
    /// The statement that writes a net's fields (its `volts=`, `rise_ps=`, …), as a fact names it: a physics file's
    /// `Net`, a board.star file's `NetReq`.
    pub fn net_statement(&self) -> &'static str {
        if self.sheet {
            "Net"
        } else {
            "NetReq"
        }
    }

    pub fn net(&self, name: &str) -> Option<&Net> {
        self.nets.iter().find(|n| n.name == name)
    }

    pub fn part(&self, key: &str) -> Option<&PartDef> {
        self.library.iter().find(|p| p.key == key)
    }

    pub fn instance(&self, reference: &str) -> Option<&Instance> {
        self.instances.iter().find(|i| i.reference == reference)
    }

    /// The pin a station `REF.X` names: `X` a pin name, else the pin that owns pad number `X`, and whether `X` was a
    /// pad number. None when it does not resolve, or when `X` is one pin's name and another pin's pad number (check's
    /// `spec.ambiguous_pin`). Check and compile both read stations through this.
    pub fn station_pin(&self, s: &PadRef) -> Option<(&Instance, &PartDef, &Pin, bool)> {
        let inst = self.instance(&s.part)?;
        let part = self.part(&inst.part)?;
        let by_name = part.pin(&s.pin);
        let by_pad = part.pins.iter().find(|p| p.pads.iter().any(|n| n == &s.pin));
        match (by_name, by_pad) {
            (Some(a), Some(b)) if a.name != b.name => None,
            (Some(pin), _) => Some((inst, part, pin, false)),
            (None, Some(pin)) => Some((inst, part, pin, true)),
            (None, None) => None,
        }
    }

    /// The pads one station names, as `REF.PAD`, sorted: every pad of a pin named by its name, the one pad named by
    /// its number. Empty when it does not resolve.
    pub fn station_pads(&self, s: &PadRef) -> Vec<String> {
        let Some((inst, _, pin, by_pad)) = self.station_pin(s) else { return Vec::new() };
        let mut out: Vec<String> = if by_pad {
            vec![format!("{}.{}", inst.reference, s.pin)]
        } else {
            pin.pads.iter().map(|n| format!("{}.{n}", inst.reference)).collect()
        };
        out.sort();
        out
    }

    /// Two spellings of one station: the same pads (`D1.A` and `D1.1` when pad 1 is pin A's only pad), or the same
    /// text.
    pub fn same_station(&self, a: &PadRef, b: &PadRef) -> bool {
        if a == b {
            return true;
        }
        let pa = self.station_pads(a);
        !pa.is_empty() && pa == self.station_pads(b)
    }

    /// The station of `stations` a draw (`amps={"REF.X": A}`) names, by its pads.
    pub fn draw_station(&self, stations: &[PadRef], draw: &PadRef) -> Option<usize> {
        stations.iter().position(|s| self.same_station(s, draw))
    }

    /// The current each link of a Path carries, first link first: its `amps=`, or with draws the sum of the draws of
    /// the stations past it (Kirchhoff), to 1e-9 A. None on every link when the Path states no current.
    pub fn link_amps(&self, stations: &[PadRef], amps: Option<f64>, draws: &[(PadRef, Num)]) -> Vec<Option<f64>> {
        let at: Vec<(Option<usize>, f64)> =
            draws.iter().map(|(s, a)| (self.draw_station(stations, s), a.value)).collect();
        (0..stations.len().saturating_sub(1))
            .map(|i| {
                if draws.is_empty() {
                    amps
                } else {
                    let beyond: f64 = at.iter().filter(|(j, _)| j.is_some_and(|j| j > i)).map(|(_, a)| a).sum();
                    Some(crate::num::round_to(beyond, 9))
                }
            })
            .collect()
    }
}

impl Design {
    /// Each part's footprint as the board and the sheet name it in the project library: part key → (library name, the
    /// source the board copies it from). Parts whose footprints share a name and a text share one entry (the first
    /// part's source, by key); a footprint that shares a name with a different text is named `<name>~2`, `~3`, … in
    /// key order, so one library id never stands for two footprints.
    pub fn footprint_libs(&self) -> std::collections::BTreeMap<String, (String, String)> {
        let mut parts: Vec<&crate::PartDef> = self.library.iter().filter(|p| p.footprint.is_some()).collect();
        parts.sort_by(|a, b| a.key.cmp(&b.key));
        // name -> [(text, assigned name, source)]
        let mut seen: std::collections::BTreeMap<String, Vec<(String, String, String)>> = Default::default();
        let mut out = std::collections::BTreeMap::new();
        for p in parts {
            let g = p.footprint.as_ref().expect("filtered");
            let source = p.footprint_file.clone().unwrap_or_default();
            let entries = seen.entry(g.name.clone()).or_default();
            let assigned = match entries.iter().find(|(t, _, _)| *t == g.text) {
                Some((_, n, s)) => (n.clone(), s.clone()),
                None => {
                    let n = if entries.is_empty() { g.name.clone() } else { format!("{}~{}", g.name, entries.len() + 1) };
                    entries.push((g.text.clone(), n.clone(), source.clone()));
                    (n, source)
                }
            };
            out.insert(p.key.clone(), assigned);
        }
        out
    }
}

impl Instance {
    /// The value the sheet and the board show: the instance's own (a passive's), else its part's, else the part's MPN,
    /// else its name. One rule, so KiCad's schematic parity matches the two.
    pub fn shown_value(&self, part: &crate::PartDef) -> String {
        self.value.clone().or_else(|| part.value.clone()).unwrap_or_else(|| {
            if part.mpn.is_empty() {
                part.name.clone()
            } else {
                part.mpn.clone()
            }
        })
    }
}

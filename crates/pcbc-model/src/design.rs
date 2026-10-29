//! The design: the circuit, the board's physics environment and fab, the part library and the spec.

use crate::fab::FabProfile;
use crate::fact::Fact;
use crate::num::Num;
use crate::part::PartDef;
use crate::spec::Requirement;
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
    /// Conformal coating over the assembly (IPC-2221B Table 6-1 column A5 for external conductors). Absent: the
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
}

impl Design {
    pub fn net(&self, name: &str) -> Option<&Net> {
        self.nets.iter().find(|n| n.name == name)
    }

    pub fn part(&self, key: &str) -> Option<&PartDef> {
        self.library.iter().find(|p| p.key == key)
    }

    pub fn instance(&self, reference: &str) -> Option<&Instance> {
        self.instances.iter().find(|i| i.reference == reference)
    }
}

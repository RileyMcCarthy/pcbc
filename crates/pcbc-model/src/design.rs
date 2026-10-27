//! The design: the circuit, the board's physics environment and fab, the part library and the spec.

use crate::fab::FabProfile;
use crate::fact::Fact;
use crate::num::{Num, Source};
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
    /// Pin name → net name, as bound.
    pub pins: BTreeMap<String, String>,
    pub at: Span,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plane {
    pub net: String,
    pub layer: String,
    pub at: Span,
}

/// Which standard sizes a current-carrying width (direction §0.4b).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidthStandard {
    Ipc2221,
    Ipc2152,
    /// The larger width of the two.
    Max,
}

/// The physical environment the spec is judged in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    pub ambient_c: Option<Num>,
    pub pollution_degree: Option<u32>,
    pub overvoltage_category: Option<u32>,
    pub altitude_m: Option<Num>,
    pub coated: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub fab: FabProfile,
    pub environment: Environment,
    pub width_standard: WidthStandard,
    pub width_standard_source: Source,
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

//! `pcbc spec init` (docs/rust-architecture.md §32.4): the first physics file of a project, from its circuit (KiCad's
//! export of the sheet) and its part library. Init states each net the sheet names once and invents no physics: every
//! value it cannot read off the sheet is `GAP`, which check reports until it is filled. The evidence for each
//! classification is returned beside the text, never written into it.
//!
//! Each net the sheet names is classified, in name order; the first rule that holds wins:
//! - **Ground** when ngspice reads its name as node 0: `0`, or `GND` in any case (KiCad's SPICE export writes a net's
//!   name as it stands, so the name is the node ngspice reads; `/GND` and `AGND` are not ground to it).
//! - **Rail** when a pin on it is `power_in` or `power_out`: by its entry's `pin_roles` when the entry declares the
//!   pin's role (the datasheet's word over the symbol's), else by its type in the export. A part out of the BOM binds
//!   no entry, as assemble binds none, so only its types count. KiCad's export holds no power or flag symbol, so
//!   neither a power symbol naming the net nor a `PWR_FLAG` on it is evidence (direction §0.9).
//! - **Net** otherwise, its kind owed.
//!
//! A net KiCad names (`Net-(…)`, `unconnected-(…)`) gets no statement: re-annotation renames it. The record holds its
//! pins.

use crate::assemble::bind;
use pcbc_kicad::circuit::{Circuit, NetBy};
use pcbc_model::{Library, PinRole};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write;

/// The fab profile `Board(fab=)` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fab {
    /// `Board(fab = GAP)`: owed.
    Gap,
    /// A profile `load`ed from `file` (`@pcbc//fab/jlcpcb.star`, or a file beside the physics file) by its name.
    Profile { file: String, symbol: String },
}

/// The statement init writes for a net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Statement {
    Ground,
    Rail,
    Net,
}

/// Where a pin's power role was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// The `pin_roles=` of the entry the part binds to.
    Entry,
    /// The pin's electrical type in KiCad's export: the sheet's embedded symbol's.
    Type,
}

/// A pin that is a rail's evidence: `power_in` or `power_out`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PowerPin {
    /// `REF.NUMBER`.
    pub pin: String,
    /// The pin's name on its symbol; empty for none.
    pub name: String,
    pub role: PinRole,
    pub by: By,
}

impl std::fmt::Display for PowerPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (reference, number) = self.pin.split_once('.').unwrap_or((&self.pin, ""));
        let shown = if self.name.is_empty() { self.pin.clone() } else { format!("{reference}.{} (pin {number})", self.name) };
        let by = match self.by {
            By::Entry => "by its entry's pin_roles",
            By::Type => "by its type on the sheet",
        };
        write!(f, "{shown} {} {by}", self.role.word())
    }
}

/// One net of the sheet as init classified it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Classified {
    pub net: String,
    /// The statement init wrote; None for a name KiCad made, which init does not state.
    pub statement: Option<Statement>,
    /// Every pin on the net that is `power_in` or `power_out`, the rail's evidence (listed for every net).
    pub power_pins: Vec<PowerPin>,
    /// The BOM parts on the net that bind no entry: their pins were read by their types alone.
    pub unbound: Vec<String>,
}

impl Classified {
    /// The classification and its evidence, in words, as `pcbc spec init` prints it.
    pub fn evidence(&self) -> String {
        let pins = || self.power_pins.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
        let by_type = match self.unbound.as_slice() {
            [] => String::new(),
            [one] => format!("; {one} binds no entry, so its pins are read by their types on the sheet"),
            many => format!("; {} bind no entry, so their pins are read by their types on the sheet", many.join(", ")),
        };
        match self.statement {
            Some(Statement::Ground) => format!("Ground: ngspice reads {} as its node 0", self.net),
            Some(Statement::Rail) => format!("Rail: {}{by_type}", pins()),
            Some(Statement::Net) => format!("Net, kind owed: no pin on it is power_in or power_out{by_type}"),
            None if self.power_pins.is_empty() => format!("not stated: KiCad names it; label it to state it{by_type}"),
            None => format!("not stated: KiCad names it; label it to state it (rail evidence: {}){by_type}", pins()),
        }
    }
}

/// What init makes: the physics file's text and each net's classification, in name order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Init {
    pub text: String,
    pub nets: Vec<Classified>,
}

/// Whether ngspice reads a net of this name as its node 0 (§32.4; ngspice-47, `tests/fixtures/ngspice/ground.txt`).
pub fn is_ground(name: &str) -> bool {
    name == "0" || name.eq_ignore_ascii_case("GND")
}

/// What init reads of a net's pins: those `power_in` or `power_out`, and the BOM parts on it that bind no entry.
#[derive(Default)]
struct Pins {
    power: Vec<PowerPin>,
    unbound: Vec<String>,
}

/// Each net's pins as init reads them, by net name. A part binds as assemble binds it: one in the BOM to its entry,
/// one out of it to none.
fn pins<'c>(circuit: &'c Circuit, library: &Library) -> BTreeMap<&'c str, Pins> {
    let mut out: BTreeMap<&str, Pins> = BTreeMap::new();
    for part in circuit.parts.values() {
        let entry = if part.in_bom { bind(part, library).ok() } else { None };
        let unbound = part.in_bom && entry.is_none();
        for pin in &part.pins {
            let on = out.entry(pin.net.as_str()).or_default();
            if unbound && on.unbound.last() != Some(&part.reference) {
                on.unbound.push(part.reference.clone());
            }
            let declared =
                entry.and_then(|e| e.pins.iter().find(|p| p.pads.iter().any(|n| n == &pin.number))).and_then(|p| p.role);
            let (role, by) = match declared {
                Some(role) => (Some(role), By::Entry),
                None => (PinRole::of_etype(&pin.etype), By::Type),
            };
            if let Some(role @ (PinRole::PowerIn | PinRole::PowerOut)) = role {
                on.power.push(PowerPin {
                    pin: format!("{}.{}", part.reference, pin.number),
                    name: pin.name.clone(),
                    role,
                    by,
                });
            }
        }
    }
    out
}

fn quoted(s: &str) -> String {
    format!("{s:?}")
}

/// The first physics file of a circuit: its fab profile, each net the sheet names stated once, and its record
/// (§32.5). The text holds no number outside the record.
pub fn init(circuit: &Circuit, library: &Library, fab: &Fab) -> Init {
    let mut read = pins(circuit, library);
    let recorded = crate::record::of(circuit);
    let mut nets = Vec::new();
    // The record's nets are every net but KiCad's lone pins: what init classifies, in name order.
    for name in recorded.nets.keys() {
        let Pins { power: power_pins, unbound } = read.remove(name.as_str()).unwrap_or_default();
        let statement = (NetBy::of(name) == NetBy::Sheet).then(|| {
            if is_ground(name) {
                Statement::Ground
            } else if !power_pins.is_empty() {
                Statement::Rail
            } else {
                Statement::Net
            }
        });
        nets.push(Classified { net: name.clone(), statement, power_pins, unbound });
    }
    let sheet = circuit.instances.first().map_or("the sheet", |i| i.file.as_str());
    let mut text = format!(
        "# The physics {sheet} must meet, as `pcbc spec init` first wrote it from the sheet. Each GAP is a required value not\n# yet decided: replace it with the value and its source.\n"
    );
    match fab {
        Fab::Gap => text.push_str("\nBoard(fab = GAP)\n"),
        Fab::Profile { file, symbol } => {
            let _ = write!(text, "\nload({}, {})\n\nBoard(fab = {symbol})\n", quoted(file), quoted(symbol));
        }
    }
    text.push('\n');
    for c in &nets {
        let net = quoted(&c.net);
        match c.statement {
            Some(Statement::Ground) => {
                let _ = writeln!(text, "Ground({net})");
            }
            Some(Statement::Rail) => {
                let _ = writeln!(text, "Rail({net}, nominal = GAP, tol_pct = GAP)");
            }
            Some(Statement::Net) => {
                let _ = writeln!(text, "Net({net}, kind = GAP)");
            }
            None => {}
        }
    }
    text.push('\n');
    text.push_str(&crate::record::text(&recorded));
    Init { text, nets }
}

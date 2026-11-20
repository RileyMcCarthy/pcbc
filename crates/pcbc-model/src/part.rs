//! What a component is (direction §0.1 layer 1): its pins from the symbol, its pads from the footprint, the map
//! between them proven when it loads, and its sourcing.

use crate::geom::Convex;
use crate::num::Num;
use crate::Span;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// A part directory: `part.star` with the symbol and footprint `pcbc fetch` wrote.
    Fetched,
    /// `Resistor()` / `Capacitor()`: two pins on a vendored KiCad chip land chosen by `package=`.
    Passive,
}

/// What a part does between its pins, declared with the part (`Component(device=)`; `Resistor()` and `Capacitor()`
/// are their own). Everything pcbc derives from a part's kind reads this, never the reference prefix, which is a
/// naming convention (`instance.prefix` checks it as one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    Resistor,
    Capacitor,
    Inductor,
    FerriteBead,
    Fuse,
    Thermistor,
    Switch,
    Jumper,
    Diode,
    Led,
    Crystal,
    /// Its pins are driven from off the board.
    Connector,
    /// An integrated circuit or a module: its pins drive at the supplies on its other pins.
    Ic,
    Transistor,
    /// Anything else: pcbc derives nothing through it.
    Other,
}

impl Device {
    /// Every word, as `Component(device=)` takes it.
    pub const WORDS: &'static [&'static str] = &[
        "resistor",
        "capacitor",
        "inductor",
        "ferrite_bead",
        "fuse",
        "thermistor",
        "switch",
        "jumper",
        "diode",
        "led",
        "crystal",
        "connector",
        "ic",
        "transistor",
        "other",
    ];

    pub fn parse(s: &str) -> Option<Device> {
        use Device::*;
        const ALL: [Device; 15] = [
            Resistor,
            Capacitor,
            Inductor,
            FerriteBead,
            Fuse,
            Thermistor,
            Switch,
            Jumper,
            Diode,
            Led,
            Crystal,
            Connector,
            Ic,
            Transistor,
            Other,
        ];
        Device::WORDS.iter().position(|w| *w == s).map(|i| ALL[i])
    }

    pub fn word(self) -> &'static str {
        use Device::*;
        let i = match self {
            Resistor => 0,
            Capacitor => 1,
            Inductor => 2,
            FerriteBead => 3,
            Fuse => 4,
            Thermistor => 5,
            Switch => 6,
            Jumper => 7,
            Diode => 8,
            Led => 9,
            Crystal => 10,
            Connector => 11,
            Ic => 12,
            Transistor => 13,
            Other => 14,
        };
        Device::WORDS[i]
    }

    /// A two-terminal part that carries DC between its pins (its resistance, or a diode's forward drop, aside).
    pub fn conducts_dc(self) -> bool {
        use Device::*;
        matches!(self, Resistor | Inductor | FerriteBead | Fuse | Thermistor | Switch | Jumper | Diode | Led)
    }

    /// Two terminals that carry no DC but couple one pin's change onto the other.
    pub fn couples_ac(self) -> bool {
        matches!(self, Device::Capacitor | Device::Crystal)
    }

    /// A part that does its work between two pins (§32.3.4): with one of them open it does nothing, whatever flag
    /// stands on it.
    pub fn two_terminal(self) -> bool {
        self.conducts_dc() || self.couples_ac()
    }

    /// A diode or LED: polarised, with a cathode.
    pub fn polar(self) -> bool {
        matches!(self, Device::Diode | Device::Led)
    }

    /// Pins that drive at the supplies on the part's other pins (an IC, a module, a transistor).
    pub fn active(self) -> bool {
        matches!(self, Device::Ic | Device::Transistor)
    }
}

impl std::fmt::Display for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.word())
    }
}

/// What a pin does, from the part's datasheet (`part.star`'s `pin_roles=`; owner, 2026-10-31). The voltage derivation
/// reads it before the symbol's electrical type, which a fetched symbol leaves `unspecified`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinRole {
    /// Takes the part's supply (or its ground) and draws current: sets no level.
    PowerIn,
    /// Supplies other parts: sets a level at the part's supplies.
    PowerOut,
    /// A push-pull output (or a bidirectional pin that drives): sets a level at the part's supplies.
    Driver,
    /// Takes a level and sets none.
    Input,
    /// Pulls to the part's ground or lets go: sets no level above 0 V, which every range already holds.
    OpenDrain,
    /// Neither sources nor sinks a level of its own (an analog sense pin, a pin a passive network sets): sets none.
    Passive,
}

impl PinRole {
    /// Every word, as `pin_roles=` takes them.
    pub const WORDS: &'static [&'static str] = &["power_in", "power_out", "driver", "input", "open_drain", "passive"];

    pub fn parse(s: &str) -> Option<PinRole> {
        use PinRole::*;
        const ALL: [PinRole; 6] = [PowerIn, PowerOut, Driver, Input, OpenDrain, Passive];
        PinRole::WORDS.iter().position(|w| *w == s).map(|i| ALL[i])
    }

    pub fn word(self) -> &'static str {
        PinRole::WORDS[self as usize]
    }

    /// The role a symbol's KiCad electrical type states, when it states one (`unspecified`, `passive` and `free` on
    /// a part's own symbol say nothing about what the pin does: a fetched symbol types every pin so).
    pub fn of_etype(etype: &str) -> Option<PinRole> {
        match etype {
            "power_in" => Some(PinRole::PowerIn),
            "power_out" => Some(PinRole::PowerOut),
            "output" | "bidirectional" | "tri_state" => Some(PinRole::Driver),
            "input" | "no_connect" => Some(PinRole::Input),
            "open_collector" => Some(PinRole::OpenDrain),
            // An open emitter pulls up or lets go: it may set a level, which no role here says alone.
            _ => None,
        }
    }
}

/// One symbol pin name and the pads it lands on (`GND` on pads 1 and 44).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    pub pads: Vec<String>,
    /// KiCad's electrical type (`power_in`, `passive`, `no_connect`, …).
    pub etype: String,
    /// The symbol unit that draws it; 0 is shared by every unit.
    pub unit: u32,
    /// May be left unbound: `NC`/`DNC`, a `no_connect` pin, or named in `optional_pins`.
    pub optional: bool,
    /// Its role from the datasheet (`pin_roles=`), when `part.star` declares one.
    pub role: Option<PinRole>,
    /// The symbol is easyeda2kicad's (it records an `LCSC Part`), which writes EasyEDA's one `power` pin type as
    /// `power_in` (easyeda2kicad 1.0.1, `kicad/export_kicad_symbol.py`, `ee_pin_type_to_ki_pin_type`;
    /// https://github.com/uPesy/easyeda2kicad.py): such a `power_in` says the pin is a power pin, not which way its
    /// current flows. A converter's output reads `power_in` so (the TPS63001's VOUT).
    #[serde(default)]
    pub power_undirected: bool,
}

impl Pin {
    /// What the pin does: its declared role, else the one its symbol's electrical type states; None when neither says
    /// (an easyeda2kicad `power_in` states no direction: `power_undirected`).
    pub fn effective_role(&self) -> Option<PinRole> {
        self.role.or_else(|| if self.power_undirected && self.etype == "power_in" { None } else { PinRole::of_etype(&self.etype) })
    }
}

/// One footprint pad.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    pub number: String,
    /// `smd`, `thru_hole`, `np_thru_hole`, `connect`.
    pub kind: String,
    pub at: (f64, f64),
    /// The box centred on `at` that holds the pad's copper, as it lies on the footprint (a turned pad's box; a custom
    /// pad's anchor and primitives).
    pub size: (f64, f64),
    /// The copper as convex pieces in the footprint's frame (`geom`): the gap between two pads is measured on these.
    pub copper: Vec<Convex>,
    /// `copper` is the pad's copper exactly. False when it is a superset (a chamfered corner, a trapezoid, a custom
    /// primitive pcbc draws as its hull): a gap measured on it is then a lower bound.
    pub exact: bool,
    /// The pad's own turn in the footprint, degrees counter-clockwise (KiCad's `(at x y angle)`): its axes.
    #[serde(default)]
    pub angle: f64,
    /// The layers the footprint puts it on, as written (`F.Cu`, `*.Cu`, `F.Mask`, ...).
    #[serde(default)]
    pub layers: Vec<String>,
    /// Its hole, for a through-hole pad (plated or not).
    #[serde(default)]
    pub drill: Option<Drill>,
    /// How far its solder-mask opening stands past its copper (`solder_mask_margin`, the pad's own, else its
    /// footprint's), mm; 0 when the footprint writes none.
    #[serde(default)]
    pub mask_margin: f64,
}

/// A pad's hole: its size across (width, height in the pad's frame; equal for a round hole) and its centre's offset
/// from the pad's centre in the pad's frame, mm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drill {
    pub size: (f64, f64),
    pub offset: (f64, f64),
}

impl Pad {
    /// A rectangular pad, not turned.
    pub fn rect(number: &str, kind: &str, at: (f64, f64), size: (f64, f64)) -> Pad {
        Pad {
            number: number.into(),
            kind: kind.into(),
            at,
            size,
            copper: vec![Convex::rect(size.0, size.1, 0.0).placed(0.0, at)],
            exact: true,
            angle: 0.0,
            layers: if kind == "smd" { vec!["F.Cu".into()] } else { vec!["*.Cu".into()] },
            drill: None,
            mask_margin: 0.0,
        }
    }

    /// The gap between this pad's copper and another's (mm), and whether it is exact (else a lower bound).
    pub fn gap(&self, other: &Pad) -> (f64, bool) {
        (crate::geom::gap_between(&self.copper, &other.copper), self.exact && other.exact)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartDef {
    /// The library key: the part directory relative to the board (`components/TI/TPS54202DDCR`), or
    /// `passive:R:0402` for a generic chip part.
    pub key: String,
    pub kind: PartKind,
    pub name: String,
    /// The reference prefix (`U`, `R`, `J`): a naming convention, checked as one; never read for physics.
    pub prefix: String,
    /// What the part does between its pins.
    pub device: Device,
    pub mpn: String,
    pub manufacturer: String,
    pub lcsc: Option<String>,
    pub package: Option<String>,
    /// The value printed on the sheet (`15uH`); a generic passive's is per instance.
    pub value: Option<String>,
    pub symbol_file: Option<String>,
    /// The symbol as the sheet draws it: its units' pins and graphics, and its text for the sheet's library. None when
    /// the symbol did not load (`part.symbol` says why).
    pub symbol: Option<crate::symbol::SymbolDef>,
    pub footprint_file: Option<String>,
    pub pins: Vec<Pin>,
    pub pads: Vec<Pad>,
    /// What placement and the board writer need of the footprint beyond its pads; None when it did not load.
    pub footprint: Option<FootprintGeom>,
    pub body_mm: Option<(f64, f64)>,
    /// Quarter turns at which the part is its own turned self (`part.star`'s `symmetric=`); None: measured later.
    pub symmetric: Option<Vec<u32>>,
    /// A vendor SPICE model file in the part directory, and where it came from.
    pub spice_model: Option<String>,
    /// The 3D models the footprint names (`(model …)`), each found on disk or not.
    pub models_3d: Vec<Model3d>,
    /// The `LCSC Part` property the board footprint records (easyeda2kicad writes it): the footprint is JLC's own
    /// for that number.
    pub footprint_lcsc: Option<String>,
    /// JLC's footprint for the part's LCSC number, when the board footprint is not it and JLC's is on disk.
    pub jlc_land: Option<JlcLand>,
    /// What the part is rated for, from its datasheet.
    pub ratings: Ratings,
    /// Where `pin_roles=` come from (`pin_roles_source=`).
    pub roles_cite: Option<String>,
    pub defined_at: Span,
}

/// A footprint as the place stage and the board writer read it: its name, its own text (the writer copies its body
/// into the board), and its courtyard (`F.CrtYd`) and body (`F.Fab`) boxes in the footprint's frame, mm
/// (x0, y0, x1, y1). A courtyard drawn as a polygon is held by its box, a superset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FootprintGeom {
    pub name: String,
    pub text: String,
    pub courtyard: Option<(f64, f64, f64, f64)>,
    pub body: Option<(f64, f64, f64, f64)>,
    /// The footprint excludes the part from the bill of materials (`(attr … exclude_from_bom)`): the sheet's symbol
    /// says the same, so KiCad's parity matches them.
    #[serde(default)]
    pub exclude_from_bom: bool,
}

/// One 3D model a footprint names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model3d {
    /// As the footprint writes it.
    pub path: String,
    /// The file it resolves to beside the footprint, relative to the board, when it is there.
    pub found: Option<String>,
}

/// JLC's footprint for a part's LCSC number (a `.kicad_mod` whose `LCSC Part` is that number), read so the board
/// footprint can be registered against it (direction §4c, §4d; the Python tree's `cpl.register`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JlcLand {
    pub file: String,
    pub pads: Vec<Pad>,
    /// The pad JLC's own symbol (the `.kicad_sym` with the same `LCSC Part`) names the cathode, and the `+`, when a
    /// symbol is on disk.
    pub cathode_pad: Option<String>,
    pub plus_pad: Option<String>,
    /// JLC's symbol file, when one is on disk.
    pub symbol: Option<String>,
}

/// A part's ratings, each from its datasheet (`ratings_source=`). A rating the part does not declare is not
/// checked, and the record says so.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ratings {
    /// Two-pin part: the voltage across it. Larger part: the voltage any pin may reach against the board's ground.
    pub volts_max: Option<Num>,
    /// Per pin, overriding `volts_max` for that pin.
    pub pin_volts_max: Vec<(String, Num)>,
    /// Two-pin part: the current through it.
    pub amps_max: Option<Num>,
    /// Two-pin part: the power it may dissipate.
    pub watts_max: Option<Num>,
    /// A resistor's resistance tolerance, percent: not a rating, but datasheet data cited with them. With it compile
    /// bounds a resistive divider's voltage at the tolerance's corners; without it, by the divider's sources alone.
    pub tol_pct: Option<Num>,
    pub cite: Option<String>,
}

impl Ratings {
    /// No rating to check against the circuit (a tolerance is not a rating).
    pub fn is_empty(&self) -> bool {
        self.volts_max.is_none() && self.pin_volts_max.is_empty() && self.amps_max.is_none() && self.watts_max.is_none()
    }

    /// Every rating number, by name.
    pub fn numbers(&self) -> Vec<(String, &Num)> {
        let mut out = Vec::new();
        if let Some(n) = &self.volts_max {
            out.push(("volts_max".to_string(), n));
        }
        for (pin, n) in &self.pin_volts_max {
            out.push((format!("pin_volts_max[{pin}]"), n));
        }
        if let Some(n) = &self.amps_max {
            out.push(("amps_max".to_string(), n));
        }
        if let Some(n) = &self.watts_max {
            out.push(("watts_max".to_string(), n));
        }
        if let Some(n) = &self.tol_pct {
            out.push(("tol_pct".to_string(), n));
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationStatus {
    /// The board footprint is JLC's own for the part's LCSC number.
    Identity,
    /// JLC's footprint lands pad for pad on the board footprint at one quarter turn (or, for a part that is its own
    /// turned self, at several alike).
    Registered,
    /// Not registered: the fact says why.
    NotRegistered,
    /// No LCSC number: JLC does not place it.
    NoLcsc,
}

/// A part's registration against JLC's footprint for its LCSC number: the quarter turn and shift from the board
/// footprint's frame to JLC's, independent of where the part is placed (the Python tree's `cpl.registration`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Registration {
    /// `PartDef::key`.
    pub part: String,
    pub lcsc: Option<String>,
    pub status: RegistrationStatus,
    /// Degrees, a quarter turn.
    pub theta: Option<u32>,
    /// mm, in the board footprint's frame.
    pub shift: (f64, f64),
    pub jlc_footprint: Option<String>,
    /// Whether the part's orientation matters (a turn that fits its pads changes the part): a part that is not
    /// registered fails fab only when it does.
    pub orientation_matters: bool,
    pub evidence: String,
}

/// The bill-of-materials fields a sheet symbol and its board footprint carry, spelt exactly so (docs/rust-architecture.md §32.3.1): KiCad's
/// schematic parity holds the footprint's to the symbol's, and the sheet binds a symbol to its part by them.
pub const BOM_FIELDS: [&str; 3] = ["MPN", "LCSC", "Manufacturer"];

impl PartDef {
    /// The BOM fields the part gives, in `BOM_FIELDS` order: (name, value) for each one it has.
    pub fn bom_fields(&self) -> Vec<(String, String)> {
        let values = [Some(self.mpn.as_str()), self.lcsc.as_deref(), Some(self.manufacturer.as_str())];
        BOM_FIELDS
            .iter()
            .zip(values)
            .filter_map(|(name, v)| v.filter(|v| !v.is_empty()).map(|v| (name.to_string(), v.to_string())))
            .collect()
    }

    pub fn pin(&self, name: &str) -> Option<&Pin> {
        self.pins.iter().find(|p| p.name == name)
    }

    /// Every pad with copper is plated through-hole: the part cannot be SMT-assembled. Read off the footprint, never
    /// declared (the Python tree's `kind="th"` was a copy of this fact).
    pub fn through_hole(&self) -> bool {
        let copper: Vec<&Pad> = self.pads.iter().filter(|p| p.kind != "np_thru_hole").collect();
        !copper.is_empty() && copper.iter().all(|p| p.kind == "thru_hole")
    }

    /// The pin a `REF.X` names: a pin name first, else the pin that owns pad number `X`.
    pub fn resolve(&self, name_or_pad: &str) -> Option<&Pin> {
        self.pin(name_or_pad).or_else(|| self.pins.iter().find(|p| p.pads.iter().any(|n| n == name_or_pad)))
    }
}

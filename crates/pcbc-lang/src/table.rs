//! The board language as data: every statement, its subject, its fields with their types and units. The binder
//! (`bind`) and `pcbc lang` both read this one table, so what the language accepts and what it says it accepts cannot
//! drift apart.

use pcbc_model::Unit;
use serde::Serialize;

/// The version of `pcbc lang --json`'s shape. Bumped when a key changes meaning or goes away.
pub const SCHEMA: &str = "pcbc.lang/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    /// A finite number in this unit, greater than zero.
    Num(Unit),
    /// A finite number in this unit, zero or more.
    NumZero(Unit),
    /// A finite number in this unit, of either sign (a temperature, a voltage against ground, an altitude).
    Real(Unit),
    /// A percentage, greater than zero and at most 100.
    Pct,
    /// A percentage, zero to 100 (a physics file's rail tolerance: 0 reads a voltage as its own top).
    PctZero,
    /// A relative permittivity, 1 or more (vacuum is 1).
    Dk,
    /// A whole number, zero to 4294967295.
    Count,
    /// A whole number in a closed range (an IEC 60664-1 pollution degree, 1 to 4).
    Level(i64, i64),
    Bool,
    /// A string.
    Str,
    /// A string with something in it (a citation, a name, a reference): empty or blank is refused.
    Text,
    /// One of these words.
    Word(&'static [&'static str]),
    /// A declared net's name (a `Net()`/`Power()`/`Ground()` value is its name).
    Net,
    /// `"REF.PIN"`.
    Pad,
    /// A list of strings.
    Strs,
    /// A number (amps entering at the first station) or `{"REF.PIN": amps}` draws.
    AmpsOrDraws,
    /// A dict of pin name → a number in this unit, each greater than zero.
    PinNums(Unit),
    /// A dict of pin name → one of these words.
    PinWords(&'static [&'static str]),
    /// A `Fab()` value.
    Fab,
    /// A list of `Copper()` / `Dielectric()` values.
    Stack,
    /// A dict with these keys.
    Record(&'static [Field]),
    /// A list of dicts, each with these keys.
    Records(&'static [Field]),
    /// A dict of citations (strings), keyed by these words.
    Cites(&'static [&'static str]),
    /// A two-number tuple.
    Pair2(Unit),
    /// A list of whole numbers.
    Counts,
    /// A point `(x, y)` in millimetres, either sign (a position on the schematic sheet).
    Point,
    /// A whole number of degrees, one of these.
    Angle(&'static [i64]),
    /// A box `(x0, y0, x1, y1)` in millimetres, either sign, with x0 < x1 and y0 < y1.
    Box4,
    /// `"all"` (every copper layer), or a list of copper layer names.
    Layers,
    /// A list of three or more points `(x, y)` in millimetres.
    Points,
    /// A list of two or more points `(x, y)` in millimetres: a polyline.
    Polyline,
    /// A list of pairs of whole numbers `(a, b)`, neither pair (0, 0): directions.
    Directions,
    /// A dict of net name → its pins, each `"REF.NUMBER"`.
    NetPins,
    /// A dict of reference → `(Value, MPN, footprint name)`.
    PartRows,
    /// A dict of reference → a list of these words.
    Flags(&'static [&'static str]),
}

impl Ty {
    pub fn describe(self) -> String {
        let keys = |k: &[Field]| k.iter().map(|f| f.name).collect::<Vec<_>>().join(", ");
        match self {
            Ty::Num(u) => format!("number ({}) > 0", u.symbol()),
            Ty::NumZero(u) => format!("number ({}) >= 0", u.symbol()),
            Ty::Real(u) => format!("number ({})", u.symbol()),
            Ty::Pct => "number (%) > 0 and <= 100".into(),
            Ty::PctZero => "number (%) >= 0 and <= 100".into(),
            Ty::Dk => "number >= 1".into(),
            Ty::Count => "whole number >= 0".into(),
            Ty::Level(lo, hi) => format!("whole number {lo} to {hi}"),
            Ty::Bool => "True or False".into(),
            Ty::Str => "string".into(),
            Ty::Text => "non-empty string".into(),
            Ty::Word(words) => format!("one of {}", words.join(", ")),
            Ty::Net => "net name".into(),
            Ty::Pad => "\"REF.PIN\"".into(),
            Ty::Strs => "list of strings".into(),
            Ty::AmpsOrDraws => "amps, or {\"REF.PIN\": amps} draws".into(),
            Ty::PinNums(u) => format!("dict of pin name → number ({}) > 0", u.symbol()),
            Ty::PinWords(w) => format!("dict of pin name → one of {}", w.join(", ")),
            Ty::Fab => "Fab() profile".into(),
            Ty::Stack => "list of Copper()/Dielectric()".into(),
            Ty::Record(k) => format!("dict with keys {}", keys(k)),
            Ty::Records(k) => format!("list of dicts with keys {}", keys(k)),
            Ty::Cites(k) => format!("dict of citations keyed by {}", k.join(", ")),
            Ty::Pair2(u) => format!("(x, y) in {}", u.symbol()),
            Ty::Counts => "list of whole numbers".into(),
            Ty::Point => "(x, y) in mm".into(),
            Ty::Angle(a) => format!("degrees, one of {}", a.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")),
            Ty::Box4 => "(x0, y0, x1, y1) in mm, x0 < x1 and y0 < y1".into(),
            Ty::Layers => "\"all\", or a list of copper layer names".into(),
            Ty::Points => "list of three or more (x, y) in mm".into(),
            Ty::Polyline => "list of two or more (x, y) in mm".into(),
            Ty::Directions => "list of (a, b) whole-number directions, not (0, 0)".into(),
            Ty::NetPins => "dict of net name → list of \"REF.NUMBER\"".into(),
            Ty::PartRows => "dict of reference → (Value, MPN, footprint name)".into(),
            Ty::Flags(w) => format!("dict of reference → list of {}", w.join(", ")),
        }
    }

    /// The type as data, for `pcbc lang --json`: `kind`, and `unit`, `min`, `min_exclusive`, `max`, `enum`, `keys`
    /// where they apply.
    pub fn schema(self) -> serde_json::Value {
        use serde_json::json;
        let num = |unit: Unit, min: Option<f64>, excl: bool, max: Option<f64>| json!({ "kind": "number", "unit": unit.symbol(), "min": min, "min_exclusive": excl, "max": max });
        let keys = |k: &[Field]| k.iter().map(Field::schema).collect::<Vec<_>>();
        match self {
            Ty::Num(u) => num(u, Some(0.0), true, None),
            Ty::NumZero(u) => num(u, Some(0.0), false, None),
            Ty::Real(u) => num(u, None, false, None),
            Ty::Pct => num(Unit::Pct, Some(0.0), true, Some(100.0)),
            Ty::PctZero => num(Unit::Pct, Some(0.0), false, Some(100.0)),
            Ty::Dk => num(Unit::Dk, Some(1.0), false, None),
            Ty::Count => json!({ "kind": "integer", "min": 0, "max": u32::MAX }),
            Ty::Level(lo, hi) => json!({ "kind": "integer", "min": lo, "max": hi }),
            Ty::Bool => json!({ "kind": "bool" }),
            Ty::Str => json!({ "kind": "string" }),
            Ty::Text => json!({ "kind": "string", "non_empty": true }),
            Ty::Word(w) => json!({ "kind": "string", "enum": w }),
            Ty::Net => json!({ "kind": "net" }),
            Ty::Pad => json!({ "kind": "pad_ref" }),
            Ty::Strs => json!({ "kind": "list", "of": { "kind": "string" } }),
            Ty::AmpsOrDraws => json!({ "kind": "amps_or_draws", "unit": "A", "min": 0.0, "min_exclusive": true }),
            Ty::PinNums(u) => {
                json!({ "kind": "dict", "keys": { "kind": "pin_name" }, "values": num(u, Some(0.0), true, None) })
            }
            Ty::PinWords(w) => {
                json!({ "kind": "dict", "keys": { "kind": "pin_name" }, "values": { "kind": "string", "enum": w } })
            }
            Ty::Fab => json!({ "kind": "fab" }),
            Ty::Stack => json!({ "kind": "list", "of": { "kind": "stack_layer" } }),
            Ty::Record(k) => json!({ "kind": "dict", "keys": keys(k) }),
            Ty::Records(k) => json!({ "kind": "list", "of": { "kind": "dict", "keys": keys(k) } }),
            Ty::Cites(k) => json!({ "kind": "dict", "key_enum": k, "values": { "kind": "string", "non_empty": true } }),
            Ty::Pair2(u) => json!({ "kind": "tuple", "len": 2, "of": num(u, Some(0.0), true, None) }),
            Ty::Counts => json!({ "kind": "list", "of": { "kind": "integer", "min": 0 } }),
            Ty::Point => json!({ "kind": "tuple", "len": 2, "of": { "kind": "number", "unit": "mm" } }),
            Ty::Angle(a) => json!({ "kind": "integer", "unit": "deg", "enum": a }),
            Ty::Box4 => json!({ "kind": "tuple", "len": 4, "of": { "kind": "number", "unit": "mm" } }),
            Ty::Layers => json!({ "kind": "layers", "one_of": ["\"all\"", { "kind": "list", "of": { "kind": "string" } }] }),
            Ty::Points => json!({ "kind": "list", "min_len": 3, "of": { "kind": "tuple", "len": 2, "of": { "kind": "number", "unit": "mm" } } }),
            Ty::Polyline => json!({ "kind": "list", "min_len": 2, "of": { "kind": "tuple", "len": 2, "of": { "kind": "number", "unit": "mm" } } }),
            Ty::Directions => json!({ "kind": "list", "min_len": 1, "of": { "kind": "tuple", "len": 2, "of": { "kind": "integer" } } }),
            Ty::NetPins => json!({ "kind": "dict", "keys": { "kind": "net" }, "values": { "kind": "list", "of": { "kind": "pin_ref" } } }),
            Ty::PartRows => json!({ "kind": "dict", "keys": { "kind": "reference" }, "values": { "kind": "tuple", "len": 3, "of": { "kind": "string" } } }),
            Ty::Flags(w) => json!({ "kind": "dict", "keys": { "kind": "reference" }, "values": { "kind": "list", "of": { "kind": "string", "enum": w } } }),
        }
    }

    /// Whether `GAP` may stand for a value of this type (§32.2.6): a number, a word or a fab profile, never a name of a
    /// net, a pin or a part.
    pub fn admits_gap(self) -> bool {
        matches!(self, Ty::Num(_) | Ty::NumZero(_) | Ty::Real(_) | Ty::Pct | Ty::PctZero | Ty::Word(_) | Ty::Fab)
    }
}

/// Whether a field must be given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Optional,
    /// The call does not bind without it.
    Required,
    /// Its absence is the fact `code` (at `severity`) when `when` holds. The statement still records, so the fact can
    /// name the rest of it.
    Fact {
        code: &'static str,
        severity: &'static str,
        when: &'static str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub ty: Ty,
    pub need: Need,
    pub doc: &'static str,
}

impl Field {
    pub fn required(&self) -> bool {
        self.need == Need::Required
    }

    pub fn schema(&self) -> serde_json::Value {
        let absent = match self.need {
            Need::Fact { code, severity, when } => {
                serde_json::json!({ "fact": code, "severity": severity, "when": when })
            }
            _ => serde_json::Value::Null,
        };
        serde_json::json!({
            "name": self.name,
            "type": self.ty.describe(),
            "schema": self.ty.schema(),
            "required": self.need == Need::Required,
            "absent": absent,
            "doc": self.doc,
        })
    }
}

pub(crate) const fn opt(name: &'static str, ty: Ty, doc: &'static str) -> Field {
    Field { name, ty, need: Need::Optional, doc }
}

pub(crate) const fn req(name: &'static str, ty: Ty, doc: &'static str) -> Field {
    Field { name, ty, need: Need::Required, doc }
}

/// Required in fact: absent, it is the fact `code` (`severity`) when `when` holds.
pub(crate) const fn fact(
    name: &'static str,
    ty: Ty,
    code: &'static str,
    severity: &'static str,
    when: &'static str,
    doc: &'static str,
) -> Field {
    Field { name, ty, need: Need::Fact { code, severity, when }, doc }
}

/// What a statement is: a declaration of the circuit, a requirement on a subject, a board fact, or a value builder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Circuit,
    Requirement,
    Board,
    Value,
    PartFile,
    /// The physics file's statement of a net the sheet names: Ground, Rail or Net (docs/rust-architecture.md §32.2.2).
    Net,
    /// The physics file's netlist record, Netlist() (§32.5): the top file only.
    Record,
    /// A decision of `schematic.core.star` (docs/rust-architecture.md §15): only that file states it.
    Schematic,
    /// A decision of `layout.core.star` (docs/rust-architecture.md §18.2): only that file states it.
    Layout,
}

#[derive(Clone, Copy, Debug)]
pub struct Stmt {
    pub name: &'static str,
    pub role: Role,
    pub subject: &'static str,
    pub doc: &'static str,
    /// Leading positional fields, in order.
    pub positional: &'static [Field],
    /// Further positional arguments, all of this field's type, and how many the statement needs (its own fact names a
    /// shortfall).
    pub variadic: Option<(Field, usize)>,
    pub named: &'static [Field],
    /// Keywords this statement does not take, with where the property lives (the language changed; a fact names it).
    pub elsewhere: &'static [(&'static str, &'static str)],
}

pub(crate) const SOURCE: Field = opt("source", Ty::Text, "where this statement's numbers come from (datasheet, standard, owner)");
pub const NET_KINDS: &[&str] = &["signal", "switch", "analog"];
/// `none`, or an IPC-4761 via protection type.
pub const VIA_FILL: &[&str] = &["none", "I", "II", "III", "IV", "V", "VI", "VII"];
pub const PASSIVE_PACKAGES: &[&str] = &["0402", "0603", "0805", "1206"];

const FIDUCIAL_KEYS: &[Field] = &[
    req("copper_mm", Ty::Num(Unit::Mm), "the fiducial's copper dot, across"),
    req("mask_mm", Ty::Num(Unit::Mm), "its solder-mask opening, across"),
    req("count_min", Ty::Count, "how many the board carries at least"),
    req("edge_min_mm", Ty::Num(Unit::Mm), "the least distance from a fiducial's centre to the board edge"),
    req("source", Ty::Text, "the assembly service's page"),
];

const ASSEMBLY_KEYS: &[Field] = &[
    req("service", Ty::Text, "the assembly service"),
    req("requires_lcsc", Ty::Bool, "every SMT part names its LCSC number"),
    req("source", Ty::Text, "where the rule comes from"),
    opt("fiducials", Ty::Record(FIDUCIAL_KEYS), "the fiducials the service places by, cited (absent: the place stage places none and says so)"),
];

const ROW_KEYS: &[Field] = &[
    req("structure", Ty::Word(&["se", "diff"]), "se: one track (no gap_mm); diff: a coupled pair (gap_mm required)"),
    req("z_ohm", Ty::Num(Unit::Ohm), "impedance"),
    req("width_mm", Ty::Num(Unit::Mm), "track width"),
    opt("gap_mm", Ty::Num(Unit::Mm), "pair gap (diff only)"),
    req(
        "ref_h_mm",
        Ty::Num(Unit::Mm),
        "the dielectric between the track and its reference plane the row was solved over; the row holds only on outer copper whose reference is that far",
    ),
    req("source", Ty::Text, "the fab's calculator or table"),
];

/// The `Fab()` numbers and words a `cite=` entry may name.
pub const FAB_CITABLE: &[&str] = &[
    "min_bend_deg",
    "track_min_mm",
    "clearance_min_mm",
    "pad_track_clearance_mm",
    "smd_pad_clearance_mm",
    "via_drill_min_mm",
    "via_diameter_min_mm",
    "via_annular_min_mm",
    "pth_annular_min_mm",
    "via_hole_clearance_mm",
    "pth_hole_clearance_mm",
    "via_hole_to_hole_mm",
    "pad_hole_to_hole_mm",
    "edge_clearance_mm",
    "mask_bridge_min_mm",
    "pour_min_mm",
    "silk_text_mm",
    "silk_line_mm",
    "silk_clearance_mm",
    "silk_stroke_ratio",
    "outline_tolerance_mm",
    "via_plating_mm",
    "npth_hole_clearance_mm",
    "via_drill_mm",
    "via_diameter_mm",
    "width_standard",
    "z_bias_se",
    "z_bias_diff",
    "via_fill",
];

/// A part's ratings, as `Component()`, `Resistor()` and `Capacitor()` take them (direction §0.7: a part's ratings
/// are checked against the circuit).
pub(crate) const RATINGS: [Field; 5] = [
    opt(
        "volts_max",
        Ty::Num(Unit::V),
        "two pins: the voltage across the part; more: the voltage any pin may reach against ground",
    ),
    opt(
        "pin_volts_max",
        Ty::PinNums(Unit::V),
        "per pin, the voltage it may reach against ground (overrides volts_max for that pin)",
    ),
    opt("amps_max", Ty::Num(Unit::A), "two pins: the current through the part"),
    opt("watts_max", Ty::Num(Unit::W), "two pins: the power the part may dissipate"),
    fact(
        "ratings_source",
        Ty::Text,
        "part.no_source",
        "warning",
        "a rating is given",
        "the datasheet the ratings come from",
    ),
];

/// What the Python tree's layout vocabulary had and pcbc's language drops, each with why and what says it instead
/// (the census: the four examples, the four declared fixtures, the DS2 copy, the waist copy; docs/rust-architecture.md
/// §18.2, §22). Calling one is `lang.dropped`, naming this, never an unknown name.
pub const DROPPED: &[(&str, &str)] = &[
    ("Region", "no board used it; a part's place is Place(), a keep-out Keepout(), the outline Outline()"),
    ("Omit", "nothing is omitted: copper is Track() and Via() lines, and `pcbc rip` removes one by its id"),
    ("Seg", "a track is Track(NET, id=, layer=, pts=[...]): one polyline on one layer, every line a lock"),
    ("Pour", "a pour is physics: Plane(net, layer) in the board file, emitted as a zone"),
    ("Line", "a board drawing, and no board drew one; the silk a mark needs is SilkCircle() or SilkPoly(), a reference's place Ref()"),
    ("Rect", "a board drawing, and no board drew one; a keep-out is Keepout(), the outline Outline()"),
    ("Circle", "a board drawing, and no board drew one; a silk dot is SilkCircle()"),
    ("DrawArc", "a board drawing, and no board drew one"),
    ("Poly", "a board drawing, and no board drew one; a silk polygon is SilkPoly()"),
    ("Curve", "a board drawing, and no board drew one"),
    ("Text", "a board drawing, and no board drew one; a reference's place is Ref()"),
    ("TextBox", "a board drawing, and no board drew one"),
    ("Group", "a board drawing, and no board drew one"),
    ("Image", "a board drawing, and no board drew one"),
    ("Table", "a board drawing, and no board drew one"),
    ("Dimension", "a board drawing, and no board drew one"),
];

pub const PLANE: Stmt = Stmt {
    name: "Plane",
    role: Role::Board,
    subject: "net",
    doc: "A net poured on a copper layer (its reference plane for impedance).",
    positional: &[req("net", Ty::Net, "the net"), req("layer", Ty::Text, "a copper layer of the fab profile")],
    variadic: None,
    named: &[],
    elsewhere: &[],
};

pub const PATH: Stmt = Stmt {
    name: "Path",
    role: Role::Requirement,
    subject: "path",
    doc: "The copper between named pads of one net, stations in feed order.",
    positional: &[req("net", Ty::Net, "the net")],
    variadic: Some((req("stations", Ty::Pad, "two or more \"REF.PIN\" in feed order"), 2)),
    named: &[
        opt("amps", Ty::AmpsOrDraws, "current through the path, or each station's draw (not the first station's)"),
        fact(
            "temp_rise_c",
            Ty::Num(Unit::C),
            "path.no_temp_rise",
            "error",
            "amps= is given",
            "copper temperature rise the current may cause",
        ),
        opt("vias", Ty::Bool, "whether the copper may change layer"),
        opt("vias_max", Ty::Count, "via budget"),
        opt("layers", Ty::Strs, "copper layers it may run on"),
        opt("em_layers", Ty::Strs, "with z_se_ohm=: layers it may also run on whose impedance pcbc has no closed form for; each requires the openEMS check at validation (without it, such a layer is refused: impedance.no_form)"),
        opt("reference", Ty::Net, "the plane net it is referenced to"),
        opt("z_se_ohm", Ty::Num(Unit::Ohm), "single-ended impedance"),
        fact("z_tol_pct", Ty::Pct, "path.no_tolerance", "warning", "z_se_ohm= is given", "impedance tolerance"),
        opt("length_mm", Ty::Num(Unit::Mm), "routed length budget"),
        opt("sense", Ty::Bool, "Kelvin: meets its net only inside its first station's pad"),
        SOURCE,
    ],
    elsewhere: &[
        ("kind", "a Kelvin path is sense=True; a length budget is length_mm="),
        ("max_mm", "a node's span is NetReq(span_mm=); a path's own length budget is length_mm="),
        ("keep_clear_of", "KeepAway(victim, aggressor, mm=) is between nets"),
    ],
};

pub const PAIR: Stmt = Stmt {
    name: "Pair",
    role: Role::Requirement,
    subject: "pair",
    doc: "Two nets routed as one coupled object. A member with more than two pads needs exactly one Path naming its stations (timing.member_path). Its gap is judged against the clearance its nets need on every layer it may run on.",
    positional: &[req("p", Ty::Net, "positive net"), req("n", Ty::Net, "negative net")],
    variadic: None,
    named: &[
        fact("z_diff_ohm", Ty::Num(Unit::Ohm), "pair.no_impedance", "error", "always", "differential impedance"),
        fact("z_tol_pct", Ty::Pct, "pair.no_tolerance", "warning", "z_diff_ohm is known", "impedance tolerance"),
        fact("skew_ps", Ty::NumZero(Unit::Ps), "pair.no_skew", "warning", "always", "intra-pair skew budget"),
        fact(
            "uncoupled_mm",
            Ty::NumZero(Unit::Mm),
            "pair.no_uncoupled",
            "warning",
            "always",
            "uncoupled length budget",
        ),
        fact(
            "gap_mm",
            Ty::Num(Unit::Mm),
            "pair.no_gap",
            "error",
            "the fab profile publishes no differential row at z_diff_ohm=",
            "the gap between the members: the width is solved for the impedance at it; absent, the profile's published row at the impedance gives width and gap",
        ),
        opt("layers", Ty::Strs, "copper layers it may run on (absent: every layer whose impedance pcbc can derive)"),
        opt("em_layers", Ty::Strs, "layers it may also run on whose impedance pcbc has no closed form for (an inner coupled pair); each requires the openEMS check at validation (without it, such a layer is refused: impedance.no_form)"),
        opt("reference", Ty::Net, "reference plane net"),
        opt("length_mm", Ty::Num(Unit::Mm), "length budget of each member"),
        opt("vias_max", Ty::Count, "via budget"),
        SOURCE,
    ],
    elsewhere: &[
        ("kind", "the language states physics, not interfaces: write the numbers, or splice a library dict (Pair(p, n, **usb2_hs))"),
        ("standard", "the language states physics, not interfaces: write the numbers, or splice a library dict (Pair(p, n, **usb2_hs))"),
        ("match_mm", "a pair's skew is time: skew_ps="),
        ("vias", "vias_max="),
    ],
};

pub const BUS: Stmt = Stmt {
    name: "Bus",
    role: Role::Requirement,
    subject: "bus",
    doc: "Two or more nets timed together. A member with more than two pads needs exactly one Path naming its stations (timing.member_path), so its length is one route. Its members may run on different layers or widths, so its skew is judged as time at verify; the compiled length budget holds for members of one velocity.",
    positional: &[],
    variadic: Some((req("nets", Ty::Net, "two or more nets"), 2)),
    named: &[
        opt("clock_hz", Ty::Num(Unit::Hz), "the bus clock"),
        fact("skew_ps", Ty::NumZero(Unit::Ps), "bus.no_skew", "warning", "always", "skew budget between members"),
        opt("length_mm", Ty::Num(Unit::Mm), "length budget of each member"),
        SOURCE,
    ],
    elsewhere: &[
        ("kind", "the language states physics, not interfaces: write the numbers"),
        ("standard", "the language states physics, not interfaces: write the numbers, or splice a library dict (Bus(..., **spec))"),
        ("match_mm", "skew is time: skew_ps="),
        ("clock", "clock_hz="),
    ],
};

pub const LOOP: Stmt = Stmt {
    name: "Loop",
    role: Role::Requirement,
    subject: "loop",
    doc: "A current loop closed through named pads, in the order the current flows.",
    positional: &[],
    variadic: Some((req("pads", Ty::Pad, "three or more \"REF.PIN\""), 3)),
    named: &[
        fact("max_nh", Ty::Num(Unit::NH), "loop.no_budget", "warning", "always", "loop inductance budget"),
        SOURCE,
    ],
    elsewhere: &[("mm2", "a loop's budget is its inductance: max_nh=")],
};

pub const THERMAL: Stmt = Stmt {
    name: "Thermal",
    role: Role::Requirement,
    subject: "pad",
    doc: "Heat that must leave one land: the watts and the limit, a rise or a junction temperature. How the heat leaves (a via array, a pour) is layout's choice.",
    positional: &[req("pad", Ty::Pad, "\"REF.PIN\": the pin (of one pad) or the pad number whose land carries the heat")],
    variadic: None,
    named: &[
        req("watts", Ty::Num(Unit::W), "power the land carries"),
        fact(
            "rise_c",
            Ty::Num(Unit::C),
            "thermal.no_rise",
            "warning",
            "neither rise_c= nor tj_max_c= is given",
            "the land's temperature rise allowed over Board(ambient_c=)",
        ),
        opt("tj_max_c", Ty::Real(Unit::C), "the junction temperature allowed (the datasheet's), judged with Board(ambient_c=); one of rise_c= and tj_max_c="),
        SOURCE,
    ],
    elsewhere: &[
        ("across_planes", "consent to antipads is a layout decision (layout.core.star)"),
        ("fill", "filling every via site is a layout decision (layout.core.star)"),
        ("vias", "the heat path's vias are a layout choice (layout.core.star); Thermal() states the requirement"),
    ],
};

pub const KEEP_AWAY: Stmt = Stmt {
    name: "KeepAway",
    role: Role::Requirement,
    subject: "net_to_net",
    doc: "Separation a victim net keeps from an aggressor.",
    positional: &[req("victim", Ty::Net, "the net that must stay quiet"), req("aggressor", Ty::Net, "the net it keeps away from")],
    variadic: None,
    named: &[req("mm", Ty::Num(Unit::Mm), "separation"), SOURCE],
    elsewhere: &[],
};

pub const UNDER: Stmt = Stmt {
    name: "Under",
    role: Role::Requirement,
    subject: "part",
    doc: "A datasheet layout rule on one part: the copper that may not run under it. The region is the part's body (body=, the package outline from its datasheet) less the part's own pads, or a region of its own (region=, an antenna's keep-out), in the part's footprint frame; the statement's source= cites the clause and the drawing. Judged exactly at verify: each named net's track centre line, its vias and its fills inside the region, and each named route's centre line, must be none.",
    positional: &[req("part", Ty::Text, "the part's reference")],
    variadic: None,
    named: &[
        opt("nets", Ty::Strs, "the nets whose copper may not run there (absent: every net)"),
        opt("routes", Ty::Strs, "declared Loops whose routes may not run there, each by its pads in order joined by > (the Loop's key: \"C_IN1.1>U1.VIN>U1.GND>C_IN1.2\")"),
        opt("layers", Ty::Layers, "\"all\", or the copper layers it holds on (absent: every copper layer)"),
        fact("body", Ty::Points, "under.no_body", "warning", "region= is not given", "the part's package outline at the datasheet's maximum dimensions, its corners in the footprint frame mm, in order"),
        opt("region", Ty::Points, "a region of the part's own (an antenna's keep-out), its corners in the footprint frame mm, in order"),
        SOURCE,
    ],
    elsewhere: &[("box", "body= or region=, corners in the footprint frame mm"), ("courtyard", "the body is the datasheet's package outline, body=: a courtyard holds a placement margin")],
};

pub const ISOLATION: Stmt = Stmt {
    name: "Isolation",
    role: Role::Requirement,
    subject: "domains",
    doc: "A safety barrier between two groups of nets.",
    positional: &[],
    variadic: None,
    named: &[
        req("a", Ty::Strs, "nets on one side"),
        req("b", Ty::Strs, "nets on the other"),
        req("volts", Ty::Num(Unit::V), "peak working voltage across the barrier (clearance, IEC 60664-1)"),
        req("volts_rms", Ty::Num(Unit::V), "rms working voltage across the barrier (creepage, IEC 60664-1)"),
        req("insulation", Ty::Word(&["functional", "basic", "supplementary", "reinforced"]), "insulation class"),
        SOURCE,
    ],
    elsewhere: &[("reinforced", "insulation=\"reinforced\""), ("slot", "a slot is a layout decision")],
};

pub const FAB: Stmt = Stmt {
    name: "Fab",
    role: Role::Value,
    subject: "fab",
    doc: "A fab profile: the stack and the manufacturer's limits, each cited.",
    positional: &[],
    variadic: None,
    named: &[
        req("name", Ty::Text, "profile name"),
        req("manufacturer", Ty::Text, "the fab"),
        req("source", Ty::Text, "where the limits come from"),
        req("stack", Ty::Stack, "copper and dielectric, top to bottom"),
        req("track_min_mm", Ty::Num(Unit::Mm), "narrowest track"),
        req("clearance_min_mm", Ty::Num(Unit::Mm), "narrowest gap between tracks of different nets"),
        req("pad_track_clearance_mm", Ty::Num(Unit::Mm), "narrowest gap between a pad and a track of another net"),
        req("smd_pad_clearance_mm", Ty::Num(Unit::Mm), "narrowest gap between SMD pads of different nets"),
        req("via_drill_min_mm", Ty::Num(Unit::Mm), "smallest via hole"),
        req("via_diameter_min_mm", Ty::Num(Unit::Mm), "smallest via pad"),
        req("via_annular_min_mm", Ty::Num(Unit::Mm), "narrowest via ring"),
        req("pth_annular_min_mm", Ty::Num(Unit::Mm), "narrowest plated through-hole ring"),
        req("via_hole_clearance_mm", Ty::Num(Unit::Mm), "copper of another net to a via's hole"),
        req("pth_hole_clearance_mm", Ty::Num(Unit::Mm), "copper of another net to a plated through-hole's hole"),
        req("via_hole_to_hole_mm", Ty::Num(Unit::Mm), "via hole to via hole"),
        req("pad_hole_to_hole_mm", Ty::Num(Unit::Mm), "pad hole to pad hole"),
        req("edge_clearance_mm", Ty::Num(Unit::Mm), "copper to a routed board edge"),
        req("mask_bridge_min_mm", Ty::NumZero(Unit::Mm), "narrowest solder-mask dam"),
        req("pour_min_mm", Ty::Num(Unit::Mm), "thinnest pour"),
        req("silk_text_mm", Ty::Num(Unit::Mm), "smallest silk character height"),
        req("silk_line_mm", Ty::Num(Unit::Mm), "thinnest silk line"),
        req("silk_clearance_mm", Ty::NumZero(Unit::Mm), "silk to a mask opening"),
        req("silk_stroke_ratio", Ty::Num(Unit::Ratio), "a silk character's stroke over its height (the fab's preferred ratio)"),
        req("outline_tolerance_mm", Ty::NumZero(Unit::Mm), "how far a routed edge may land from where it is drawn"),
        req("via_plating_mm", Ty::Num(Unit::Mm), "average hole plating thickness"),
        req("npth_hole_clearance_mm", Ty::Num(Unit::Mm), "copper of another net to a non-plated hole"),
        req("via_drill_mm", Ty::Num(Unit::Mm), "the via this profile places: its drill (at least via_drill_min_mm)"),
        req("via_diameter_mm", Ty::Num(Unit::Mm), "the via this profile places: its pad (at least via_diameter_min_mm)"),
        req(
            "width_standard",
            Ty::Word(&["ipc2221", "ipc2152", "max"]),
            "what sizes a current's width: IPC-2221, IPC-2152, or the larger of the two (direction §0.4b, §0.7)",
        ),
        opt("z_bias_se", Ty::Num(Unit::Ratio), "closed-form single-ended impedance calibration (absent: uncalibrated)"),
        opt("z_bias_diff", Ty::Num(Unit::Ratio), "closed-form differential impedance calibration (absent: uncalibrated)"),
        opt("code", Ty::Text, "the fab's code for this stack"),
        opt("rows", Ty::Records(ROW_KEYS), "calibrated impedance rows"),
        opt("via_fill", Ty::Word(VIA_FILL), "what the fab offers inside a via barrel, as an IPC-4761 type (VII: filled and capped)"),
        opt("assembly", Ty::Record(ASSEMBLY_KEYS), "the assembly service's rules"),
        opt("min_bend_deg", Ty::Num(Unit::Deg), "the least angle between consecutive legs of one track (absent: the owner's 90 degrees, direction §0.7)"),
        opt("cite", Ty::Cites(FAB_CITABLE), "{field: citation} for numbers whose source differs from source="),
    ],
    elsewhere: &[
        ("annular_min_mm", "a via's ring and a plated through-hole's are two limits: via_annular_min_mm=, pth_annular_min_mm="),
        ("hole_clearance_mm", "via_hole_clearance_mm=, pth_hole_clearance_mm="),
        ("hole_to_hole_mm", "via_hole_to_hole_mm=, pad_hole_to_hole_mm="),
    ],
};

pub const COPPER: Stmt = Stmt {
    name: "Copper",
    role: Role::Value,
    subject: "fab",
    doc: "A copper layer of a stack.",
    positional: &[req("layer", Ty::Text, "F.Cu, In1.Cu, ..., B.Cu"), req("thickness_mm", Ty::Num(Unit::Mm), "finished thickness")],
    variadic: None,
    named: &[opt("source", Ty::Text, "where the thickness comes from (absent: the Fab's source=)")],
    elsewhere: &[],
};

pub const DIELECTRIC: Stmt = Stmt {
    name: "Dielectric",
    role: Role::Value,
    subject: "fab",
    doc: "A dielectric layer of a stack.",
    positional: &[req("material", Ty::Text, "prepreg or core name"), req("thickness_mm", Ty::Num(Unit::Mm), "thickness")],
    variadic: None,
    named: &[
        req("dk", Ty::Dk, "relative permittivity"),
        opt("source", Ty::Text, "where the thickness and dk come from (absent: the Fab's source=)"),
    ],
    elsewhere: &[],
};

pub const COMPONENT: Stmt = Stmt {
    name: "Component",
    role: Role::PartFile,
    subject: "library",
    doc: "part.star only: what a part is. Pins come from its .kicad_sym, pads from its .kicad_mod: both the part directory's own, or both the standard library's vendored KiCad files (@pcbc//symbols/…, @pcbc//footprints/…), a generic passive's.",
    positional: &[],
    variadic: None,
    named: &[
        req("name", Ty::Text, "part name"),
        req("prefix", Ty::Text, "reference prefix (U, J, D): a naming convention, checked as one"),
        req("device", Ty::Word(pcbc_model::Device::WORDS), "what the part does between its pins: what compile derives voltages through (an ic's pins drive at its other pins' supplies; a connector's are driven from off the board; other: nothing is derived through it)"),
        req("mpn", Ty::Text, "manufacturer part number"),
        req("manufacturer", Ty::Text, "manufacturer"),
        opt("lcsc", Ty::Text, "LCSC part number"),
        opt("value", Ty::Text, "the value printed on the sheet (\"15uH\")"),
        opt("symbol", Ty::Text, "the .kicad_sym file in the directory (absent: the only one there), or a vendored symbol @pcbc//symbols/NAME"),
        opt("footprint", Ty::Text, "the .kicad_mod file in the directory (absent: the only one there), or a vendored land @pcbc//footprints/NAME (with symbol= from @pcbc// too)"),
        opt("body_mm", Ty::Pair2(Unit::Mm), "body size"),
        opt("optional_pins", Ty::Strs, "pins every board may leave unbound (a board leaves one unbound with NC)"),
        opt("symmetric", Ty::Counts, "quarter turns (90, 180, 270) at which the part is its own turned self"),
        opt("spice_model", Ty::Text, "vendor SPICE model file in the directory"),
        opt(
            "pin_roles",
            Ty::PinWords(pcbc_model::PinRole::WORDS),
            "each pin's role from the datasheet (power_in, power_out, driver, input, open_drain, passive): compile derives a net's voltage from it, before the symbol's electrical type; a pin with neither is bounded by its part's supplies (part.pin_roles)",
        ),
        fact(
            "pin_roles_source",
            Ty::Text,
            "part.no_source",
            "warning",
            "pin_roles= is given",
            "the datasheet the pin roles come from (its pin-function table)",
        ),
        RATINGS[0],
        RATINGS[1],
        RATINGS[2],
        RATINGS[3],
        opt(
            "tol_pct",
            Ty::Num(Unit::Pct),
            "the value's tolerance from its datasheet (cited by ratings_source=): with it compile bounds a resistive divider at the tolerance's corners; without it, by the divider's sources",
        ),
        RATINGS[4],
    ],
    elsewhere: &[("kind", "through-hole is read off the footprint's pads")],
};

pub const STATEMENTS: &[Stmt] = &[
    Stmt {
        name: "Net",
        role: Role::Circuit,
        subject: "net",
        doc: "Declare a net. Returns its name. kind= decides which inputs the spec must give (a switch node's edge and voltage), never a number.",
        positional: &[req("name", Ty::Text, "the net's name")],
        variadic: None,
        named: &[opt("kind", Ty::Word(NET_KINDS), "signal (when absent), switch, analog")],
        elsewhere: &[("wire_mm", "the schematic wire limit is schematic layout (schematic.core.star)")],
    },
    Stmt {
        name: "Power",
        role: Role::Circuit,
        subject: "net",
        doc: "Declare a supply net. Returns its name. Its supply budget is a Rail().",
        positional: &[req("name", Ty::Text, "the net's name")],
        variadic: None,
        named: &[],
        elsewhere: &[("kind", "Power() is the kind")],
    },
    Stmt {
        name: "Ground",
        role: Role::Circuit,
        subject: "net",
        doc: "Declare a ground: the 0 V its domain is measured from. Returns its name.",
        positional: &[req("name", Ty::Text, "the net's name")],
        variadic: None,
        named: &[],
        elsewhere: &[("kind", "Ground() is the kind")],
    },
    Stmt {
        name: "part",
        role: Role::Circuit,
        subject: "library",
        doc: "Load a part directory (part.star + its .kicad_sym and .kicad_mod). Returns a part; call it with a reference and pin=net keywords to place one (see part_call).",
        positional: &[req("path", Ty::Text, "the part directory, relative to the board file")],
        variadic: None,
        named: &[],
        elsewhere: &[],
    },
    Stmt {
        name: "Resistor",
        role: Role::Circuit,
        subject: "part",
        doc: "A generic chip resistor on KiCad's land for package= (vendored in @pcbc//footprints).",
        positional: &[
            req("ref", Ty::Text, "reference (no dot, no space)"),
            req("value", Ty::Text, "resistance as printed: 10k, 4k7, 100R, 0R, 1M, 2.2 ohm"),
        ],
        variadic: None,
        named: &[
            req("package", Ty::Word(PASSIVE_PACKAGES), "EIA size"),
            req("mpn", Ty::Text, "manufacturer part number"),
            opt("lcsc", Ty::Text, "LCSC part number (required by an assembly profile that needs it)"),
            opt("manufacturer", Ty::Text, "manufacturer"),
            req("p1", Ty::Net, "net on pad 1"),
            req("p2", Ty::Net, "net on pad 2"),
            opt(
                "tol_pct",
                Ty::Num(Unit::Pct),
                "the resistance tolerance from its datasheet (cited by ratings_source=): with it compile bounds a resistive divider at the tolerance's corners; without it, by the divider's sources",
            ),
            RATINGS[0],
            RATINGS[2],
            RATINGS[3],
            RATINGS[4],
        ],
        elsewhere: &[("P1", "p1="), ("P2", "p2=")],
    },
    Stmt {
        name: "Capacitor",
        role: Role::Circuit,
        subject: "part",
        doc: "A generic chip capacitor on KiCad's land for package= (vendored in @pcbc//footprints).",
        positional: &[
            req("ref", Ty::Text, "reference (no dot, no space)"),
            req("value", Ty::Text, "capacitance as printed: 100nF, 10uF, 4u7, 22pF, 1 µF"),
        ],
        variadic: None,
        named: &[
            req("package", Ty::Word(PASSIVE_PACKAGES), "EIA size"),
            req("mpn", Ty::Text, "manufacturer part number"),
            opt("lcsc", Ty::Text, "LCSC part number"),
            opt("manufacturer", Ty::Text, "manufacturer"),
            req("p1", Ty::Net, "net on pad 1"),
            req("p2", Ty::Net, "net on pad 2"),
            RATINGS[0],
            RATINGS[2],
            RATINGS[3],
            RATINGS[4],
        ],
        elsewhere: &[("P1", "p1="), ("P2", "p2=")],
    },
    Stmt {
        name: "Bridge",
        role: Role::Circuit,
        subject: "grounds",
        doc: "The one point two grounds are tied, and the part (or the off-board pads) that ties them.",
        positional: &[req("a", Ty::Net, "one ground"), req("b", Ty::Net, "the other")],
        variadic: None,
        named: &[
            req("at", Ty::Strs, "the tying part's reference, or for off_board the two REF.PAD that leave the board"),
            opt("kind", Ty::Word(&["short", "cap", "bead", "off_board"]), "what ties them (short when absent)"),
            fact("why", Ty::Text, "bridge.off_board", "error", "kind=\"off_board\"", "where an off-board tie is made"),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "Board",
        role: Role::Board,
        subject: "board",
        doc: "The board: its fab profile and the environment its physics is judged in.",
        positional: &[],
        variadic: None,
        named: &[
            req("fab", Ty::Fab, "the fab profile (load(\"@pcbc//fab/jlcpcb.star\", ...); `pcbc lang` lists them)"),
            opt("ambient_c", Ty::Real(Unit::C), "the hottest air the board runs in"),
            opt("pollution_degree", Ty::Level(1, 4), "IEC 60664-1 pollution degree (needed at creepage voltages)"),
            opt("overvoltage_category", Ty::Level(1, 4), "IEC 60664-1 overvoltage category, I to IV written 1 to 4"),
            opt("altitude_m", Ty::Real(Unit::M), "operating altitude"),
            opt("coated", Ty::Bool, "conformal coating over the assembly (IPC-2221C columns B5 and A6); absent: no coating is relied on"),
            opt(
                "width_standard",
                Ty::Word(&["ipc2221", "ipc2152", "max"]),
                "what sizes a current's width on this board, over the fab profile's (direction §0.4b: the profile or Board() names it); its source is source=",
            ),
            opt("source", Ty::Text, "where the environment numbers and the width standard come from (an enclosure spec, the owner)"),
        ],
        elsewhere: &[
            ("layers", "the copper count is the fab profile's (fab=)"),
            ("stackup", "the stack is the fab profile's (fab=)"),
            ("planes", "a plane is Plane(net, layer)"),
            ("size_mm", "the outline is geometry: Outline() in layout.core.star"),
            ("width", "the outline is geometry: Outline() in layout.core.star"),
            ("height", "the outline is geometry: Outline() in layout.core.star"),
        ],
    },
    PLANE,
    Stmt {
        name: "NetReq",
        role: Role::Requirement,
        subject: "net",
        doc: "What is the same at every pad of a node.",
        positional: &[],
        variadic: Some((req("nets", Ty::Net, "one or more nets"), 1)),
        named: &[
            opt("volts", Ty::Real(Unit::V), "the highest voltage the node reaches against its ground, signed (DC, AC or switching peak); overrides the voltage derived from the parts that drive it; a supply's is its Rail()"),
            opt("rise_ps", Ty::Num(Unit::Ps), "fastest edge on the node"),
            opt("pf_max", Ty::Num(Unit::PF), "the node's capacitance budget"),
            opt("span_mm", Ty::Num(Unit::Mm), "the farthest two pads of the node may be apart"),
            opt("noise_mv", Ty::Num(Unit::MV), "noise the node tolerates (keep-away and pickup budgets)"),
            SOURCE,
        ],
        elsewhere: &[
            ("kind", "a net's kind is on its declaration: Net(name, kind=); Power()/Ground() say it"),
            ("volts_rms", "an rms working voltage sizes creepage, which is an Isolation()'s"),
            ("max_mm", "the node's span is span_mm="),
            ("amps", "current is a Path's"),
            ("temp_rise_c", "a Path's"),
            ("vias", "a Path's"),
            ("vias_max", "a Path's"),
            ("layers", "a Path's"),
            ("reference", "a Path's"),
            ("z_se_ohm", "a Path's"),
            ("length_mm", "a Path's"),
            ("z_diff_ohm", "a Pair's"),
            ("match_mm", "a Pair's or a Bus's skew_ps="),
            ("keep_clear_of", "KeepAway(victim, aggressor, mm=)"),
            ("keep_clear_mm", "KeepAway(victim, aggressor, mm=)"),
            ("loop_mm2", "Loop(..., max_nh=)"),
            ("class_name", "net classes are compiled from requirements, not named"),
        ],
    },
    Stmt {
        name: "Rail",
        role: Role::Requirement,
        subject: "rail",
        doc: "A supply: its voltage and its budget. Spacing uses the highest voltage it reaches (nominal plus tolerance, or peak= where higher); decoupling, loop and feedback budgets derive from the rest.",
        positional: &[req("net", Ty::Net, "a Power() net")],
        variadic: None,
        named: &[
            req("nominal", Ty::Real(Unit::V), "the rail's nominal voltage against its ground, signed"),
            req("tol_pct", Ty::Pct, "allowed deviation from nominal (the IR-drop budget, and the top of the rail's range)"),
            opt("peak", Ty::Num(Unit::V), "a peak the rail reaches above nominal plus tolerance (an AC line, a ringing input), as a magnitude"),
            fact("ripple_mv", Ty::Num(Unit::MV), "rail.partial", "warning", "always", "allowed ripple, peak to peak (steady state)"),
            fact("transient_mv", Ty::Num(Unit::MV), "rail.partial", "warning", "always", "allowed one-sided excursion while step_a= arrives in step_ns= (the decoupling-loop budget spends it: L <= transient_mv x step_ns / step_a)"),
            fact("step_a", Ty::Num(Unit::A), "rail.partial", "warning", "always", "load step the rail must hold through"),
            fact("step_ns", Ty::Num(Unit::Ns), "rail.partial", "warning", "step_a= is given", "the step's edge"),
            SOURCE,
        ],
        elsewhere: &[("volts", "a rail's voltage is nominal= (with tol_pct=, and peak= where it reaches higher)")],
    },
    PATH,
    PAIR,
    BUS,
    LOOP,
    THERMAL,
    KEEP_AWAY,
    UNDER,
    ISOLATION,
    FAB,
    COPPER,
    DIELECTRIC,
    COMPONENT,
    Stmt {
        name: "SchSheet",
        role: Role::Schematic,
        subject: "sheet",
        doc: "The sheet: the paper (absent: the smallest that holds the drawing) and the longest wire drawn between two pins before their net is joined by labels instead (absent: 25.4 mm).",
        positional: &[],
        variadic: None,
        named: &[
            opt("paper", Ty::Word(pcbc_model::sch::Paper::WORDS), "A4, A3, A2, A1 or A0, landscape"),
            opt("wire_mm", Ty::NumZero(Unit::Mm), "the sheet's wire limit (0: labels only)"),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "SchNet",
        role: Role::Schematic,
        subject: "net",
        doc: "One net's wire limit on the sheet.",
        positional: &[req("net", Ty::Text, "the net")],
        variadic: None,
        named: &[req("wire_mm", Ty::NumZero(Unit::Mm), "the longest wire drawn for it (0: labels only)")],
        elsewhere: &[],
    },
    Stmt {
        name: "SchRegion",
        role: Role::Schematic,
        subject: "sheet",
        doc: "A titled group of sheet symbols, outlined by a dashed box. members= is closed and is membership's one home (a part of several units by its reference stands for every unit no other region names; one unit is REF:UNIT). The origin is at= in sheet mm (x right, y down, as KiCad), or a grid cell row=/col=, or left to the layout. The origin is where the region's lead anchor stands (its own at=(0, 0)); the box is drawn around what the region draws, so its corner is not the origin. A name starting auto- is the layout's own region of that anchor.",
        positional: &[req("name", Ty::Text, "the region's name")],
        variadic: None,
        named: &[
            req("members", Ty::Strs, "every sheet symbol of the region, and no other"),
            opt("title", Ty::Str, "the title drawn over the box (absent: the name)"),
            opt("at", Ty::Point, "where the region's origin (its lead anchor's origin, not its box's corner) stands on the sheet, x right and y down, on the 1.27 mm grid"),
            opt("row", Ty::Count, "the grid row"),
            opt("col", Ty::Count, "the grid column"),
            opt("outline", Ty::Bool, "draw the box and title (absent: drawn when the sheet has more than one region)"),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "SchPlace",
        role: Role::Schematic,
        subject: "sheet",
        doc: "A sheet symbol's pose or relation, by at most one anchor: at= (its origin from its region's origin; rotate=, mirror= absent are 0 and none), to= (it hangs off that pin by its pin on that net, or by pin=), along= (it hangs beside that part on the net of that pin), below= (it stands under that part), or none (it is its region's anchor). rotate= and mirror= fix the turn.",
        positional: &[req("key", Ty::Text, "the reference, or REF:UNIT for one unit of a part of several")],
        variadic: None,
        named: &[
            opt("at", Ty::Point, "the symbol origin, from its region's origin (x right, y down), on the 1.27 mm grid"),
            opt("to", Ty::Text, "KEY.PIN it hangs off"),
            opt("pin", Ty::Text, "its own pin that hangs there (absent: its pin on that net)"),
            opt("along", Ty::Text, "KEY.PIN beside which it hangs, on that pin's net"),
            opt("below", Ty::Text, "the KEY it stands under"),
            opt("side", Ty::Word(pcbc_model::sch::Side::WORDS), "with to= or along=: the side it hangs toward, across the node's wire, or on along it in line; a side the wire does not offer is unmet (sch.lock_unmet) and the part hangs without it"),
            opt("gap", Ty::NumZero(Unit::Mm), "with to= or along=: the wire from the target, at least this long"),
            opt("rotate", Ty::Angle(&[0, 90, 180, 270]), "degrees counter-clockwise"),
            opt("mirror", Ty::Word(&["x", "y"]), "x flips top and bottom, y flips left and right; None (gen writes it) or absent: not mirrored"),
        ],
        elsewhere: &[("align", "not in the Rust sheet: a relation is to=, along= or below=")],
    },
    Stmt {
        name: "SchText",
        role: Role::Schematic,
        subject: "sheet",
        doc: "A Reference or Value as it is seen: at= from the symbol origin in sheet axes (x right, y down), rotate 0 (reads across) or 90 (reads up), justify as drawn (absent: centred), hide.",
        positional: &[req("key", Ty::Text, "the sheet symbol"), req("field", Ty::Word(&["Reference", "Value"]), "Reference or Value")],
        variadic: None,
        named: &[
            req("at", Ty::Point, "from the symbol origin, mm"),
            opt("rotate", Ty::Angle(&[0, 90]), "0 reads across, 90 reads up"),
            opt("justify", Ty::Word(&["left", "right"]), "as drawn; None (gen writes it) or absent: centred"),
            opt("hide", Ty::Bool, "not drawn"),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "SchLabel",
        role: Role::Schematic,
        subject: "sheet",
        doc: "The label naming a signal net of a pin's group: at the end of a wire of stub= mm leaving pin= toward side= (its text reads on toward side=), with turn= and run= the wire then turning across toward turn= for run= mm (an L; the text still reads toward side=), or on the group's wire at= from the pin's end, reading toward side=.",
        positional: &[req("net", Ty::Text, "the net (the pin's)")],
        variadic: None,
        named: &[
            req("pin", Ty::Text, "KEY.PIN"),
            req("side", Ty::Word(pcbc_model::sch::Side::WORDS), "the side the stub leaves the pin toward, and the text reads toward"),
            opt("stub", Ty::NumZero(Unit::Mm), "the stub's length, on the 1.27 mm grid (absent: 0)"),
            opt("turn", Ty::Word(pcbc_model::sch::Side::WORDS), "the side the stub turns toward after stub= mm, across side= (with run=)"),
            opt("run", Ty::Num(Unit::Mm), "how far the turned stub runs on, on the 1.27 mm grid (with turn=)"),
            opt("at", Ty::Point, "on the group's wire, from the pin's end, x right and y down (instead of a stub)"),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "SchPower",
        role: Role::Schematic,
        subject: "sheet",
        doc: "The power symbol of a Power() or Ground() net at a pin: at the end of a wire of stub= mm leaving pin= toward side= (with turn= and run=, then turning across toward turn= for run= mm), turned rotate= degrees from upright (a ground points down and a supply up at 0).",
        positional: &[req("net", Ty::Text, "the net (the pin's)")],
        variadic: None,
        named: &[
            req("pin", Ty::Text, "KEY.PIN"),
            req("side", Ty::Word(pcbc_model::sch::Side::WORDS), "the side the wire leaves the pin toward"),
            opt("stub", Ty::NumZero(Unit::Mm), "the wire's length, on the 1.27 mm grid (absent: 0)"),
            opt("turn", Ty::Word(pcbc_model::sch::Side::WORDS), "the side the wire turns toward after stub= mm, across side= (with run=)"),
            opt("run", Ty::Num(Unit::Mm), "how far the turned wire runs on, on the 1.27 mm grid (with turn=)"),
            opt("rotate", Ty::Angle(&[0, 90, 180, 270]), "degrees counter-clockwise from upright"),
        ],
        elsewhere: &[("jog", "not in the Rust sheet: a turned stub is turn= (a side) and run= (mm)")],
    },
    Stmt {
        name: "Place",
        role: Role::Layout,
        subject: "layout",
        doc: "A part's place on the board, by one form: at= (its origin, a lock on the 0.05 mm grid), box terms (left= or right=, and top= or bottom=: its courtyard's edges at those frame coordinates, a lock resolved onto the grid away from the written side), edge= (flush with that side of the outline, or docked as that side of a derived one, its pads at least the fab's edge clearance inside, along it at left=/right= or top=/bottom=, else centred on what was placed before it; turned to face out unless rotate=), or to= (a relation: its pad on that pin's net as near the pin as is legal, on side= of the target when given). Frame coordinates: mm, x right, y down, one meaning whether the outline is declared or derived. rotate= is degrees counter-clockwise. Every part this file names keeps its line; a part it does not name is the generator's first draft.",
        positional: &[req("key", Ty::Text, "the part's reference")],
        variadic: None,
        named: &[
            opt("at", Ty::Point, "the origin in frame mm (x right, y down), on the 0.05 mm grid"),
            opt("left", Ty::Real(Unit::Mm), "the courtyard's left edge at this frame x (with top= or bottom=; with edge=top/bottom, the along-edge position)"),
            opt("right", Ty::Real(Unit::Mm), "the courtyard's right edge at this frame x"),
            opt("top", Ty::Real(Unit::Mm), "the courtyard's top edge at this frame y"),
            opt("bottom", Ty::Real(Unit::Mm), "the courtyard's bottom edge at this frame y"),
            opt("edge", Ty::Word(pcbc_model::sch::Side::WORDS), "the side of the board the part stands on, facing out"),
            opt("to", Ty::Text, "REF.PIN the part's pad on that pin's net stands by"),
            opt("side", Ty::Word(pcbc_model::sch::Side::WORDS), "with to=: the side of the target the part stands on"),
            opt("rotate", Ty::Angle(&[0, 90, 180, 270]), "degrees counter-clockwise (absent: a lock is 0; edge= faces out; to= and the draft choose)"),
        ],
        elsewhere: &[
            ("rot", "rotate= (0, 90, 180 or 270)"),
            ("toward", "side= (the side of the target a to= part stands on)"),
            ("position", "dropped: every Place is in frame coordinates"),
            ("from_box", "at= is the origin; box terms are the courtyard"),
            ("locked", "every Place in layout.core.star is a lock or a relation; the board writer locks them in KiCad"),
            ("reason", "a comment (# ...) on the line"),
            ("layer", "front side only: pcbc prints no back silkscreen and places no back CPL (direction §4c)"),
            ("gap", "no courtyard gap: courtyards may not overlap (KiCad's courtyard rule); a spacing is physics in the board file"),
            ("overhang", "not in the Rust layout: an edge part's pads stay the fab's edge clearance inside"),
            ("margin_left", "a box term is one courtyard edge at a frame coordinate"),
            ("amps", "the board file: Path(amps=)"),
            ("max_nh", "the board file: Loop(max_nh=)"),
            ("length_mm", "the board file: Path/Pair/Bus(length_mm=)"),
        ],
    },
    Stmt {
        name: "Keepout",
        role: Role::Layout,
        subject: "layout",
        doc: "A KiCad rule area: a box in frame mm where what no= names may not go, on the copper layers= names. Nothing is forbidden silently: no= is required. A keepout naming footprints keeps every courtyard out. edge= says the keepout stands at that side of the board (an antenna's keep-out): a derived outline's side is its face, so nothing is placed past it; a declared outline's side must reach its face (place.keepout_edge). Without edge= a keepout fixes no side.",
        positional: &[req("name", Ty::Text, "the rule area's name")],
        variadic: None,
        named: &[
            req("box", Ty::Box4, "(x0, y0, x1, y1) in frame mm"),
            req("no", Ty::Strs, "what may not go there: tracks, vias, pads, copperpour, footprints (KiCad's rule-area words)"),
            req("layers", Ty::Layers, "\"all\" (every copper layer), or the copper layers it holds on"),
            opt("edge", Ty::Word(pcbc_model::sch::Side::WORDS), "the side of the board the keepout's face is (the board ends there)"),
        ],
        elsewhere: &[("left", "box=(x0, y0, x1, y1) in frame mm"), ("width", "box=(x0, y0, x1, y1) in frame mm")],
    },
    Stmt {
        name: "Outline",
        role: Role::Layout,
        subject: "layout",
        doc: "A declared board outline: a rectangle width x height mm whose top-left corner is at= in the frame. With none, the outline is derived from the placement (sides with edge parts at their line, a side a Keepout(edge=) names at its face, the rest round what is placed) and written to layout.gen.star; pasting that line freezes it.",
        positional: &[],
        variadic: None,
        named: &[
            req("at", Ty::Point, "the top-left corner in frame mm, on the 0.05 mm grid"),
            req("width", Ty::Num(Unit::Mm), "mm, a whole number of 0.05 mm steps"),
            req("height", Ty::Num(Unit::Mm), "mm, a whole number of 0.05 mm steps"),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "Fiducial",
        role: Role::Layout,
        subject: "layout",
        doc: "One fiducial pinned at at= (its centre, on the 0.05 mm grid). The place stage places the fab profile's fiducials itself; gen writes one line per fiducial, and a line copied here pins it.",
        positional: &[req("name", Ty::Text, "the fiducial's reference (FID1)")],
        variadic: None,
        named: &[req("at", Ty::Point, "its centre in frame mm, on the 0.05 mm grid")],
        elsewhere: &[],
    },
    Stmt {
        name: "Ref",
        role: Role::Layout,
        subject: "layout",
        doc: "Where a part's reference designator prints: its text's centre at= in the frame, reading across (rotate=0) or up (rotate=90), on F.SilkS at the fab's smallest legible height and stroke. A lock: the place stage judges it (the fab's clearance from every mask opening and silk drawing, outside every body, inside the edge by its tolerance) and never moves it. A part with no line gets the nearest spot nearer its own part than any other; gen writes one line per printed reference.",
        positional: &[req("key", Ty::Text, "the part's reference")],
        variadic: None,
        named: &[
            req("at", Ty::Point, "the text's centre in frame mm"),
            opt("rotate", Ty::Angle(&[0, 90]), "0 reads across, 90 reads up (absent: 0)"),
        ],
        elsewhere: &[("hide", "not in the Rust layout: a reference with no spot is hidden by the place stage, with a note")],
    },
    Stmt {
        name: "SilkCircle",
        role: Role::Layout,
        subject: "layout",
        doc: "A filled dot on F.SilkS (one gr_circle): an orientation mark, or decoration. Whose mark it is is measured, not declared (direction §4c): the part nearest it within 3 mm. As a mark it must name that part's pin-1 (or its mark's pin) and be a good mark (G2-G6), else the stage fails at this line; the part then gets no generated mark. gen writes one line per generated mark; a line copied here locks it.",
        positional: &[],
        variadic: None,
        named: &[req("at", Ty::Point, "the centre in frame mm"), req("diameter", Ty::Num(Unit::Mm), "mm")],
        elsewhere: &[],
    },
    Stmt {
        name: "SilkPoly",
        role: Role::Layout,
        subject: "layout",
        doc: "A filled polygon on F.SilkS (one gr_poly): a directional orientation mark (a cathode bar, a pin-1 triangle), or decoration. Read like SilkCircle, against the parts that take a mark.",
        positional: &[],
        variadic: None,
        named: &[req("pts", Ty::Points, "its corners in frame mm, in order")],
        elsewhere: &[],
    },
    Stmt {
        name: "Track",
        role: Role::Layout,
        subject: "copper",
        doc: "One polyline of copper on one copper layer (docs/rust-architecture.md §24.2), a lock: its legs one KiCad segment each, judged by the copper judge (clearance, every leg 0/45/90 degrees on integer nm, the bend between consecutive legs, straight pad entry, width, layers, the junction and tee rules). width= omitted is the link's compiled width on this layer, or the fab's narrowest track for copper of no link; a link whose width compile does not derive must write one. link= names the compiled link the copper is (as `pcbc compile` spells it, \"J_IN.1->C_IN2.1\"); with none it is the net's off-path copper. A layer change is two Tracks sharing an end and a Via there. `pcbc draw` writes these lines; `pcbc rip` removes them by id.",
        positional: &[req("net", Ty::Text, "the net the copper is on")],
        variadic: None,
        named: &[
            req("id", Ty::Text, "the line's handle, unique in the file (draw assigns NET-k.1, NET-k.2, …, one route id NET-k per call)"),
            req("layer", Ty::Text, "a copper layer of the fab profile"),
            req("pts", Ty::Polyline, "the centre line's points in frame mm (at most six decimals), no two consecutive equal"),
            opt("width", Ty::Num(Unit::Mm), "mm (absent: the link's compiled width on this layer, or the fab's narrowest track off any link)"),
            opt("link", Ty::Text, "the compiled link this copper is: FROM->TO"),
        ],
        elsewhere: &[
            ("locked", "every core copper line is a lock; the board writer locks it in KiCad"),
            ("amps", "the board file: Path(amps=); the width follows from it"),
            ("start", "pts=[(x, y), ...]: one polyline per line"),
        ],
    },
    Stmt {
        name: "Via",
        role: Role::Layout,
        subject: "copper",
        doc: "One through via (docs/rust-architecture.md §24.2), a lock. drill= and diameter= omitted are the fab profile's via; a larger drill a link's current needs (`pcbc compile`'s one_via_drill) is written. link= as Track's.",
        positional: &[req("net", Ty::Text, "the net the via is on")],
        variadic: None,
        named: &[
            req("id", Ty::Text, "the line's handle, unique in the file"),
            req("at", Ty::Point, "its centre in frame mm (at most six decimals)"),
            opt("drill", Ty::Num(Unit::Mm), "the hole, mm (absent: the profile's via)"),
            opt("diameter", Ty::Num(Unit::Mm), "the land, mm (absent: the profile's via)"),
            opt("link", Ty::Text, "the compiled link this via is: FROM->TO"),
        ],
        elsewhere: &[("size", "diameter= (the land), drill= (the hole)")],
    },
    Stmt {
        name: "Angles",
        role: Role::Layout,
        subject: "copper",
        doc: "The directions a leg may take besides 0, 45 and 90 degrees, declared once for the board (direction §0.7's opt-in exception, e.g. for a part placed at an angle): each (a, b) allows every leg parallel to it, exactly (dx·b = dy·a on integer nm).",
        positional: &[],
        variadic: None,
        named: &[
            req("extra", Ty::Directions, "the directions, as whole-number (a, b) pairs"),
            fact("source", Ty::Text, "copper.no_source", "warning", "always", "why the board takes these directions"),
        ],
        elsewhere: &[("arcs", "no arc corners in step 5's vocabulary (docs/rust-architecture.md §24.8 question 6)")],
    },
];

pub fn statement(name: &str) -> &'static Stmt {
    STATEMENTS.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no statement {name} in the table"))
}

/// How a loaded part is placed, the `REF.PIN` grammar, and the board-level values: the protocol `pcbc lang` states
/// beside the statements.
pub fn part_call() -> serde_json::Value {
    serde_json::json!({
        "call": "U1 = part(\"components/TI/TPS54202DDCR\"); U1(\"U1\", VIN=VIN, GND=GND, ...)",
        "reference": "one positional argument: the reference, non-empty, with no dot and no white space",
        "pins": "each pin is a keyword naming a declared net: PIN=NET",
        "pin_names": "a part's pin names, pads and electrical types are its symbol's: `pcbc part pins <part directory>` lists them (--json for data)",
        "numeric_pin": "a pin named by a bare number is bound with p<number>= (p1=, p2=), the one spelling for it",
        "other_pin": "a pin whose name is not an identifier (3V3, I/O1, +) is bound with **{\"3V3\": V33}",
        "twice": "a pin bound twice in one call is refused",
        "no_connect": "NC leaves a pin unconnected on purpose on this one instance: IO18=NC",
        "unbound": "every other pin must be bound, unless its symbol names it NC/DNC, types it no_connect, or part.star lists it in optional_pins",
        "pad_ref": "\"REF.PIN\" splits at the first dot: the reference, then a pin name or a pad number; a token that is one pin's name and another pin's pad number is refused as ambiguous",
    })
}

/// How the AI lays and removes copper from the command line (`pcbc draw`, `pcbc rip`; docs/ai-routing.md): the point
/// grammar and what draw does with each point, as `pcbc lang` states it beside the statements.
pub fn draw_call() -> serde_json::Value {
    serde_json::json!({
        "call": "pcbc draw BOARD NET --pts \"[LAYER:]POINT;POINT;...\" [--pts ...] [--layer L] [--width MM] [--link FROM->TO] [--via-drill MM] [--via-diameter MM] [--dry] [--json]",
        "point": "x,y in frame mm, or a pad as REF.PAD or REF.PIN (its centre); POINT@LAYER changes the copper's layer there; | separates polylines",
        "snap": "a point inside a pad of the net goes to its centre, inside a via of the net to the via's centre, any other to the nearest point of the 0.05 mm grid: every move is a draw.moved fact, never an error",
        "legs": "every leg made exactly 0/45/90 by one corner, the gentlest against the legs around it (draw.corner); a leg out of or into a pad of the net runs along a pad axis through its centre, a stub to the pad's edge put in where it would not (draw.stub)",
        "vias": "a via at each layer change: the profile's, compile's larger drill for the link's current, or a line of the profile's vias where the current needs several; none where a through-hole pad or a via of the net is the change; moved out of a pad on one layer along its axis (draw.via)",
        "link": "--link names the compiled link; without it, the link whose two stations are the polyline's end pads (draw.link), else the net's copper of no link",
        "width": "no --width writes none: the link's compiled width on its layer (a link whose width is not derived needs --width: copper.width_unknown)",
        "refusal": "judged on the board in milliseconds; refused (exit 1, nothing written) only for what the snapped copper breaks that the board did not break before: draw.refused and the judge's facts; an open link is never a refusal",
        "ids": "one route id per call, NET-k; its lines NET-k.1, NET-k.2, … appended to layout.core.star",
        "rip": "pcbc rip BOARD TARGET... [--dry] [--json]: a TARGET is a line's id, a route id (every NET-k.j), a link FROM->TO (every line with that link=) or a net (every copper line on it); every other byte of the file kept",
        "judge": "pcbc judge BOARD [--json] [--net N]: every finding and every open item (each link's stations, widths, vias left, the nearest pad pair), in milliseconds",
    })
}

/// `pcbc lang --json`'s statements: the language as data.
/// The dropped statements as `pcbc lang --json` lists them.
pub fn dropped() -> serde_json::Value {
    serde_json::Value::Array(DROPPED.iter().map(|(n, why)| serde_json::json!({"statement": n, "why": why})).collect())
}

pub fn describe() -> serde_json::Value {
    describe_statements(STATEMENTS)
}

/// A statement table as data: each statement's role, subject, doc and fields with their types and absences.
pub fn describe_statements(statements: &[Stmt]) -> serde_json::Value {
    let field = Field::schema;
    serde_json::Value::Array(
        statements
            .iter()
            .map(|s| {
                serde_json::json!({
                    "statement": s.name,
                    "role": s.role,
                    "subject": s.subject,
                    "doc": s.doc,
                    "positional": s.positional.iter().map(field).collect::<Vec<_>>(),
                    "variadic": s.variadic.as_ref().map(|(f, min)| {
                        let mut v = field(f);
                        v["min_count"] = serde_json::json!(min);
                        v
                    }),
                    "named": s.named.iter().map(field).collect::<Vec<_>>(),
                    "elsewhere": s.elsewhere.iter().map(|(k, v)| serde_json::json!({"keyword": k, "lives": v})).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

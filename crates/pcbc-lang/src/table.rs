//! The board language as data: every statement, its subject, its fields with their types and units. The binder
//! (`bind`) and `pcbc lang` both read this one table, so what the language accepts and what it says it accepts cannot
//! drift apart.

use pcbc_model::Unit;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    /// A finite number in this unit, greater than zero.
    Num(Unit),
    /// A finite number in this unit, zero or more.
    NumZero(Unit),
    /// A whole number, zero or more.
    Count,
    Bool,
    Str,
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
    /// A dict of sourced numbers from the standard library (`@pcbc//std/…`).
    Standard,
    /// A `Fab()` value.
    Fab,
    /// A list of `Copper()` / `Dielectric()` values.
    Stack,
    /// A list of dicts.
    Dicts,
    /// A dict.
    Dict,
    /// A two-number tuple.
    Pair2(Unit),
    /// A list of whole numbers.
    Counts,
}

impl Ty {
    pub fn describe(self) -> String {
        match self {
            Ty::Num(u) => format!("number ({}) > 0", u.symbol()),
            Ty::NumZero(u) => format!("number ({}) >= 0", u.symbol()),
            Ty::Count => "whole number >= 0".into(),
            Ty::Bool => "True or False".into(),
            Ty::Str => "string".into(),
            Ty::Word(words) => format!("one of {}", words.join(", ")),
            Ty::Net => "net name".into(),
            Ty::Pad => "\"REF.PIN\"".into(),
            Ty::Strs => "list of strings".into(),
            Ty::AmpsOrDraws => "amps, or {\"REF.PIN\": amps} draws".into(),
            Ty::Standard => "standard (dict from @pcbc//std)".into(),
            Ty::Fab => "Fab() profile".into(),
            Ty::Stack => "list of Copper()/Dielectric()".into(),
            Ty::Dicts => "list of dicts".into(),
            Ty::Dict => "dict".into(),
            Ty::Pair2(u) => format!("(x, y) in {}", u.symbol()),
            Ty::Counts => "list of whole numbers".into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub name: &'static str,
    pub ty: Ty,
    pub required: bool,
    pub doc: &'static str,
}

const fn opt(name: &'static str, ty: Ty, doc: &'static str) -> Field {
    Field { name, ty, required: false, doc }
}

const fn req(name: &'static str, ty: Ty, doc: &'static str) -> Field {
    Field { name, ty, required: true, doc }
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
}

#[derive(Clone, Copy, Debug)]
pub struct Stmt {
    pub name: &'static str,
    pub role: Role,
    pub subject: &'static str,
    pub doc: &'static str,
    /// Leading positional fields, in order.
    pub positional: &'static [Field],
    /// Further positional arguments, all of this field's type.
    pub variadic: Option<Field>,
    pub named: &'static [Field],
    /// Keywords this statement does not take, with where the property lives (the language changed; a fact names it).
    pub elsewhere: &'static [(&'static str, &'static str)],
}

const SOURCE: Field = opt("source", Ty::Str, "where this statement's numbers come from (datasheet, standard, owner)");
const NET_KINDS: &[&str] = &["signal", "switch", "analog"];

pub const STATEMENTS: &[Stmt] = &[
    Stmt {
        name: "Net",
        role: Role::Circuit,
        subject: "net",
        doc: "Declare a net. Returns its name. kind= decides which inputs the spec must give (a switch node's edge and voltage), never a number.",
        positional: &[req("name", Ty::Str, "the net's name")],
        variadic: None,
        named: &[opt("kind", Ty::Word(NET_KINDS), "signal (default), switch, analog")],
        elsewhere: &[("wire_mm", "the schematic wire limit is schematic layout (schematic.core.star)")],
    },
    Stmt {
        name: "Power",
        role: Role::Circuit,
        subject: "net",
        doc: "Declare a supply net. Returns its name. Its supply budget is a Rail().",
        positional: &[req("name", Ty::Str, "the net's name")],
        variadic: None,
        named: &[],
        elsewhere: &[],
    },
    Stmt {
        name: "Ground",
        role: Role::Circuit,
        subject: "net",
        doc: "Declare a ground: the 0 V its domain is measured from. Returns its name.",
        positional: &[req("name", Ty::Str, "the net's name")],
        variadic: None,
        named: &[],
        elsewhere: &[],
    },
    Stmt {
        name: "part",
        role: Role::Circuit,
        subject: "library",
        doc: "Load a part directory (part.star + its .kicad_sym and .kicad_mod). Returns a part; call it with a reference and pin=net keywords to place one.",
        positional: &[req("path", Ty::Str, "the part directory, relative to the board file")],
        variadic: None,
        named: &[],
        elsewhere: &[],
    },
    Stmt {
        name: "Resistor",
        role: Role::Circuit,
        subject: "part",
        doc: "A generic chip resistor on KiCad's land for package=.",
        positional: &[req("ref", Ty::Str, "reference"), req("value", Ty::Str, "value as printed (\"10k\")")],
        variadic: None,
        named: &[
            req("package", Ty::Word(PASSIVE_PACKAGES), "EIA size"),
            req("mpn", Ty::Str, "manufacturer part number"),
            opt("lcsc", Ty::Str, "LCSC part number (required by an assembly profile that needs it)"),
            opt("manufacturer", Ty::Str, "manufacturer"),
            req("p1", Ty::Net, "net on pad 1"),
            req("p2", Ty::Net, "net on pad 2"),
        ],
        elsewhere: &[("P1", "p1="), ("P2", "p2=")],
    },
    Stmt {
        name: "Capacitor",
        role: Role::Circuit,
        subject: "part",
        doc: "A generic chip capacitor on KiCad's land for package=.",
        positional: &[req("ref", Ty::Str, "reference"), req("value", Ty::Str, "value as printed (\"100nF\")")],
        variadic: None,
        named: &[
            req("package", Ty::Word(PASSIVE_PACKAGES), "EIA size"),
            req("mpn", Ty::Str, "manufacturer part number"),
            opt("lcsc", Ty::Str, "LCSC part number"),
            opt("manufacturer", Ty::Str, "manufacturer"),
            req("p1", Ty::Net, "net on pad 1"),
            req("p2", Ty::Net, "net on pad 2"),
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
            opt("kind", Ty::Word(&["short", "cap", "bead", "off_board"]), "what ties them (default short)"),
            opt("why", Ty::Str, "required for off_board: where the tie is made"),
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
            req("fab", Ty::Fab, "the fab profile (load(\"@pcbc//fab/jlcpcb.star\", ...))"),
            opt("ambient_c", Ty::NumZero(Unit::C), "the hottest air the board runs in"),
            opt("pollution_degree", Ty::Count, "IEC 60664-1 pollution degree (needed at creepage voltages)"),
            opt("overvoltage_category", Ty::Count, "IEC 60664-1 overvoltage category"),
            opt("altitude_m", Ty::NumZero(Unit::M), "operating altitude"),
            opt("coated", Ty::Bool, "conformal coating"),
            opt("width_standard", Ty::Word(&["ipc2221", "ipc2152", "max"]), "what sizes current widths (default: the larger, owner preference §0.4b)"),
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
    Stmt {
        name: "Plane",
        role: Role::Board,
        subject: "net",
        doc: "A net poured on a copper layer (its reference plane for impedance).",
        positional: &[req("net", Ty::Net, "the net"), req("layer", Ty::Str, "a copper layer of the fab profile")],
        variadic: None,
        named: &[],
        elsewhere: &[],
    },
    Stmt {
        name: "NetReq",
        role: Role::Requirement,
        subject: "net",
        doc: "What is the same at every pad of a node.",
        positional: &[],
        variadic: Some(req("nets", Ty::Net, "one or more nets")),
        named: &[
            opt("volts", Ty::NumZero(Unit::V), "DC or peak working voltage against its ground"),
            opt("volts_rms", Ty::NumZero(Unit::V), "rms working voltage (creepage)"),
            opt("rise_ps", Ty::Num(Unit::Ps), "fastest edge on the node"),
            opt("pf_max", Ty::Num(Unit::PF), "the node's capacitance budget"),
            opt("span_mm", Ty::Num(Unit::Mm), "the farthest two pads of the node may be apart"),
            opt("noise_mv", Ty::Num(Unit::MV), "noise the node tolerates (keep-away and pickup budgets)"),
            SOURCE,
        ],
        elsewhere: &[
            ("kind", "a net's kind is on its declaration: Net(name, kind=); Power()/Ground() say it"),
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
        doc: "A supply's budget: what decoupling, loop and feedback budgets derive from. Its voltage is the net's NetReq(volts=).",
        positional: &[req("net", Ty::Net, "a Power() net")],
        variadic: None,
        named: &[
            opt("tol_pct", Ty::Num(Unit::Pct), "allowed deviation from volts"),
            opt("ripple_mv", Ty::Num(Unit::MV), "allowed ripple, peak to peak"),
            opt("step_a", Ty::Num(Unit::A), "load step the rail must hold through"),
            opt("step_ns", Ty::Num(Unit::Ns), "the step's edge"),
            SOURCE,
        ],
        elsewhere: &[("volts", "a net's voltage is NetReq(volts=)")],
    },
    Stmt {
        name: "Path",
        role: Role::Requirement,
        subject: "path",
        doc: "The copper between named pads of one net, stations in feed order.",
        positional: &[req("net", Ty::Net, "the net")],
        variadic: Some(req("stations", Ty::Pad, "two or more \"REF.PIN\" in feed order")),
        named: &[
            opt("amps", Ty::AmpsOrDraws, "current through the path, or each station's draw"),
            opt("temp_rise_c", Ty::Num(Unit::C), "copper temperature rise the current may cause (required with amps=)"),
            opt("vias", Ty::Bool, "whether the copper may change layer"),
            opt("vias_max", Ty::Count, "via budget"),
            opt("layers", Ty::Strs, "copper layers it may run on"),
            opt("reference", Ty::Net, "the plane net it is referenced to"),
            opt("z_se_ohm", Ty::Num(Unit::Ohm), "single-ended impedance"),
            opt("length_mm", Ty::Num(Unit::Mm), "routed length budget"),
            opt("sense", Ty::Bool, "Kelvin: meets its net only inside its first station's pad"),
            SOURCE,
        ],
        elsewhere: &[
            ("kind", "a Kelvin path is sense=True; a length budget is length_mm="),
            ("max_mm", "a path's length budget is length_mm="),
            ("keep_clear_of", "KeepAway(victim, aggressor, mm=) is between nets"),
        ],
    },
    Stmt {
        name: "Pair",
        role: Role::Requirement,
        subject: "pair",
        doc: "Two paths routed as one coupled object.",
        positional: &[req("p", Ty::Net, "positive net"), req("n", Ty::Net, "negative net")],
        variadic: None,
        named: &[
            opt("standard", Ty::Standard, "an interface standard's numbers (@pcbc//std/usb.star usb2_hs)"),
            opt("z_diff_ohm", Ty::Num(Unit::Ohm), "differential impedance"),
            opt("z_tol_pct", Ty::Num(Unit::Pct), "impedance tolerance"),
            opt("skew_ps", Ty::NumZero(Unit::Ps), "intra-pair skew budget"),
            opt("uncoupled_mm", Ty::NumZero(Unit::Mm), "uncoupled length budget"),
            opt("gap_mm", Ty::Num(Unit::Mm), "the gap, when the design fixes it"),
            opt("layers", Ty::Strs, "copper layers"),
            opt("reference", Ty::Net, "reference plane net"),
            opt("length_mm", Ty::Num(Unit::Mm), "length budget of each member"),
            opt("vias_max", Ty::Count, "via budget"),
            SOURCE,
        ],
        elsewhere: &[
            ("kind", "an interface's numbers come from standard= (load(\"@pcbc//std/usb.star\", \"usb2_hs\"))"),
            ("match_mm", "a pair's skew is time: skew_ps="),
            ("vias", "vias_max="),
        ],
    },
    Stmt {
        name: "Bus",
        role: Role::Requirement,
        subject: "bus",
        doc: "Two or more nets timed together.",
        positional: &[],
        variadic: Some(req("nets", Ty::Net, "two or more nets")),
        named: &[
            opt("standard", Ty::Standard, "an interface standard's numbers"),
            opt("clock_hz", Ty::Num(Unit::Hz), "the bus clock"),
            opt("skew_ps", Ty::NumZero(Unit::Ps), "skew budget between members"),
            opt("length_mm", Ty::Num(Unit::Mm), "length budget of each member"),
            SOURCE,
        ],
        elsewhere: &[
            ("kind", "an interface's numbers come from standard="),
            ("match_mm", "skew is time: skew_ps="),
            ("clock", "clock_hz="),
        ],
    },
    Stmt {
        name: "Loop",
        role: Role::Requirement,
        subject: "loop",
        doc: "A current loop closed through named pads, in the order the current flows.",
        positional: &[],
        variadic: Some(req("pads", Ty::Pad, "three or more \"REF.PIN\"")),
        named: &[opt("max_nh", Ty::Num(Unit::NH), "loop inductance budget"), SOURCE],
        elsewhere: &[("mm2", "a loop's budget is its inductance: max_nh=")],
    },
    Stmt {
        name: "Thermal",
        role: Role::Requirement,
        subject: "pad",
        doc: "Heat that must leave one land.",
        positional: &[req("pad", Ty::Pad, "\"REF.PAD\"")],
        variadic: None,
        named: &[
            req("watts", Ty::Num(Unit::W), "power the land carries"),
            opt("rise_c", Ty::Num(Unit::C), "temperature rise allowed (required)"),
            SOURCE,
        ],
        elsewhere: &[
            ("across_planes", "consent to antipads is a layout decision (layout.core.star)"),
            ("fill", "filling every via site is a layout decision (layout.core.star)"),
        ],
    },
    Stmt {
        name: "KeepAway",
        role: Role::Requirement,
        subject: "net_to_net",
        doc: "Separation a victim net keeps from an aggressor.",
        positional: &[req("victim", Ty::Net, "the net that must stay quiet"), req("aggressor", Ty::Net, "the net it keeps away from")],
        variadic: None,
        named: &[req("mm", Ty::Num(Unit::Mm), "separation"), SOURCE],
        elsewhere: &[],
    },
    Stmt {
        name: "Isolation",
        role: Role::Requirement,
        subject: "domains",
        doc: "A safety barrier between two groups of nets.",
        positional: &[],
        variadic: None,
        named: &[
            req("a", Ty::Strs, "nets on one side"),
            req("b", Ty::Strs, "nets on the other"),
            req("volts", Ty::Num(Unit::V), "working voltage across the barrier"),
            req("insulation", Ty::Word(&["functional", "basic", "supplementary", "reinforced"]), "insulation class"),
            SOURCE,
        ],
        elsewhere: &[("reinforced", "insulation=\"reinforced\""), ("slot", "a slot is a layout decision")],
    },
    Stmt {
        name: "Fab",
        role: Role::Value,
        subject: "fab",
        doc: "A fab profile: the stack and the manufacturer's limits, each cited.",
        positional: &[],
        variadic: None,
        named: &[
            req("name", Ty::Str, "profile name"),
            req("manufacturer", Ty::Str, "the fab"),
            req("source", Ty::Str, "where the limits come from"),
            req("stack", Ty::Stack, "copper and dielectric, top to bottom"),
            req("track_min_mm", Ty::Num(Unit::Mm), "narrowest track"),
            req("clearance_min_mm", Ty::Num(Unit::Mm), "narrowest copper gap"),
            req("via_drill_mm", Ty::Num(Unit::Mm), "standard via drill"),
            req("via_diameter_mm", Ty::Num(Unit::Mm), "standard via pad"),
            req("annular_min_mm", Ty::Num(Unit::Mm), "narrowest annular ring"),
            req("hole_clearance_mm", Ty::Num(Unit::Mm), "copper to a hole's edge"),
            req("hole_to_hole_mm", Ty::Num(Unit::Mm), "hole to hole"),
            req("edge_clearance_mm", Ty::Num(Unit::Mm), "copper to the board edge"),
            req("mask_bridge_min_mm", Ty::NumZero(Unit::Mm), "narrowest solder-mask dam"),
            req("pour_min_mm", Ty::Num(Unit::Mm), "thinnest pour"),
            req("silk_text_mm", Ty::Num(Unit::Mm), "smallest silk character height"),
            req("silk_line_mm", Ty::Num(Unit::Mm), "thinnest silk line"),
            req("silk_clearance_mm", Ty::NumZero(Unit::Mm), "silk to a mask opening"),
            req("via_plating_mm", Ty::Num(Unit::Mm), "barrel plating thickness"),
            req("z_bias_se", Ty::Num(Unit::Ratio), "closed-form single-ended impedance calibration"),
            req("z_bias_diff", Ty::Num(Unit::Ratio), "closed-form differential impedance calibration"),
            opt("code", Ty::Str, "the fab's code for this stack"),
            opt("rows", Ty::Dicts, "calibrated impedance rows: {structure, z_ohm, width_mm, gap_mm, source}"),
            opt("via_fill", Ty::Str, "what the fab offers inside a via barrel"),
            opt("assembly", Ty::Dict, "{service, requires_lcsc, source}"),
            opt("cite", Ty::Dict, "{field: citation} for numbers whose source differs from source="),
        ],
        elsewhere: &[],
    },
    Stmt {
        name: "Copper",
        role: Role::Value,
        subject: "fab",
        doc: "A copper layer of a stack.",
        positional: &[req("layer", Ty::Str, "F.Cu, In1.Cu, ..., B.Cu"), req("thickness_mm", Ty::Num(Unit::Mm), "finished thickness")],
        variadic: None,
        named: &[],
        elsewhere: &[],
    },
    Stmt {
        name: "Dielectric",
        role: Role::Value,
        subject: "fab",
        doc: "A dielectric layer of a stack.",
        positional: &[req("material", Ty::Str, "prepreg or core name"), req("thickness_mm", Ty::Num(Unit::Mm), "thickness")],
        variadic: None,
        named: &[req("dk", Ty::Num(Unit::Dk), "relative permittivity")],
        elsewhere: &[],
    },
    Stmt {
        name: "Component",
        role: Role::PartFile,
        subject: "library",
        doc: "part.star only: what a fetched part is. Pins come from its .kicad_sym, pads from its .kicad_mod.",
        positional: &[],
        variadic: None,
        named: &[
            req("name", Ty::Str, "part name"),
            req("prefix", Ty::Str, "reference prefix (U, J, D)"),
            req("mpn", Ty::Str, "manufacturer part number"),
            req("manufacturer", Ty::Str, "manufacturer"),
            opt("lcsc", Ty::Str, "LCSC part number"),
            opt("value", Ty::Str, "the value printed on the sheet (\"15uH\")"),
            opt("symbol", Ty::Str, "the .kicad_sym file (default: the only one in the directory)"),
            opt("footprint", Ty::Str, "the .kicad_mod file (default: the only one in the directory)"),
            opt("body_mm", Ty::Pair2(Unit::Mm), "body size"),
            opt("optional_pins", Ty::Strs, "pins that may be left unbound"),
            opt("symmetric", Ty::Counts, "quarter turns (90, 180, 270) at which the part is its own turned self"),
            opt("spice_model", Ty::Str, "vendor SPICE model file in the directory"),
        ],
        elsewhere: &[],
    },
];

pub const PASSIVE_PACKAGES: &[&str] = &["0402", "0603", "0805", "1206"];

pub fn statement(name: &str) -> &'static Stmt {
    STATEMENTS.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no statement {name} in the table"))
}

/// `pcbc lang --json`: the language as data.
pub fn describe() -> serde_json::Value {
    let field = |f: &Field| serde_json::json!({ "name": f.name, "type": f.ty.describe(), "required": f.required, "doc": f.doc });
    serde_json::Value::Array(
        STATEMENTS
            .iter()
            .map(|s| {
                serde_json::json!({
                    "statement": s.name,
                    "role": s.role,
                    "subject": s.subject,
                    "doc": s.doc,
                    "positional": s.positional.iter().map(field).collect::<Vec<_>>(),
                    "variadic": s.variadic.as_ref().map(field),
                    "named": s.named.iter().map(field).collect::<Vec<_>>(),
                    "elsewhere": s.elsewhere.iter().map(|(k, v)| serde_json::json!({"keyword": k, "lives": v})).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

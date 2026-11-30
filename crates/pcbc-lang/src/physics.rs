//! The physics file's language as data (docs/rust-architecture.md §32.2.2): its own statement table, evaluated by
//! `load_physics` with its own globals. A physics file states the requirements a KiCad project must meet, the fab
//! profile and environment, each net the sheet names once (`Ground`, `Rail` or `Net`), and the netlist record. It
//! states no circuit, schematic or layout: the sheet is the circuit, and the board is the model's.
//!
//! The requirement statements are the board table's own `Stmt` constants; `Net` has its physics meaning only here, and
//! no file is evaluated against both tables.

use crate::table::{
    fact, opt, req, Field, Need, Role, Stmt, Ty, BUS, COMPONENT, COPPER, DIELECTRIC, FAB, ISOLATION, KEEP_AWAY, LOOP,
    NET_KINDS, PAIR, PATH, PLANE, SOURCE, THERMAL, UNDER,
};
use pcbc_model::Unit;

pub const GROUND: Stmt = Stmt {
    name: "Ground",
    role: Role::Net,
    subject: "net",
    doc: "States nets of the sheet as grounds: each the 0 V its domain is measured from.",
    positional: &[],
    variadic: Some((req("nets", Ty::Net, "one or more nets, each by its name on the sheet"), 1)),
    named: &[],
    elsewhere: &[("kind", "Ground() is the kind"), ("volts", "a ground is the 0 V its domain is measured from")],
};

pub const RAIL: Stmt = Stmt {
    name: "Rail",
    role: Role::Net,
    subject: "rail",
    doc: "States a net of the sheet as a supply: its voltage and its budget. Spacing uses the highest voltage it reaches (nominal plus tolerance, or peak= where higher); decoupling, loop and feedback budgets derive from the rest. A GAP tolerance leaves the rail judged at its nominal.",
    positional: &[req("net", Ty::Net, "the net, by its name on the sheet")],
    variadic: None,
    named: &[
        req("nominal", Ty::Real(Unit::V), "the rail's nominal voltage against its ground, signed"),
        req("tol_pct", Ty::PctZero, "allowed deviation from nominal (the IR-drop budget, and the top of the rail's range); 0 reads the nominal as the rail's top"),
        opt("peak", Ty::Num(Unit::V), "a peak the rail reaches above nominal plus tolerance (an AC line, a ringing input), as a magnitude"),
        fact("ripple_mv", Ty::Num(Unit::MV), "rail.partial", "warning", "always", "allowed ripple, peak to peak (steady state)"),
        fact("transient_mv", Ty::Num(Unit::MV), "rail.partial", "warning", "always", "allowed one-sided excursion while step_a= arrives in step_ns= (the decoupling-loop budget spends it: L <= transient_mv x step_ns / step_a)"),
        fact("step_a", Ty::Num(Unit::A), "rail.partial", "warning", "always", "load step the rail must hold through"),
        fact("step_ns", Ty::Num(Unit::Ns), "rail.partial", "warning", "step_a= is given", "the step's edge"),
        SOURCE,
    ],
    elsewhere: &[
        ("volts", "a rail's voltage is nominal= (with tol_pct=, and peak= where it reaches higher)"),
        ("kind", "Rail() is the kind: a supply"),
    ],
};

pub const NET: Stmt = Stmt {
    name: "Net",
    role: Role::Net,
    subject: "net",
    doc: "States nets of the sheet by their kind, and what is the same at every pad of each. kind= decides which inputs the physics must give (a switch node's edge and voltage), never a number; a Net that states only a kind is a statement, not an empty requirement.",
    positional: &[],
    variadic: Some((req("nets", Ty::Net, "one or more nets, each by its name on the sheet"), 1)),
    named: &[
        req("kind", Ty::Word(NET_KINDS), "signal, switch or analog"),
        opt("volts", Ty::Real(Unit::V), "the highest voltage the node reaches against its ground, signed (DC, AC or switching peak); overrides the voltage derived from the parts that drive it; a supply's is its Rail()"),
        opt("rise_ps", Ty::Num(Unit::Ps), "fastest edge on the node"),
        opt("pf_max", Ty::Num(Unit::PF), "the node's capacitance budget"),
        opt("span_mm", Ty::Num(Unit::Mm), "the farthest two pads of the node may be apart"),
        opt("noise_mv", Ty::Num(Unit::MV), "noise the node tolerates (keep-away and pickup budgets)"),
        SOURCE,
    ],
    elsewhere: &[
        ("volts_rms", "an rms working voltage sizes creepage, which is an Isolation()'s"),
        ("amps", "current is a Path's"),
        ("temp_rise_c", "a Path's"),
        ("vias", "a Path's"),
        ("vias_max", "a Path's"),
        ("layers", "a Path's"),
        ("reference", "a Path's"),
        ("z_se_ohm", "a Path's"),
        ("length_mm", "a Path's"),
        ("z_diff_ohm", "a Pair's"),
        ("keep_clear_of", "KeepAway(victim, aggressor, mm=)"),
        ("keep_clear_mm", "KeepAway(victim, aggressor, mm=)"),
    ],
};

pub const BOARD: Stmt = Stmt {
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
        ("size_mm", "the outline is the board's Edge.Cuts"),
        ("width", "the outline is the board's Edge.Cuts"),
        ("height", "the outline is the board's Edge.Cuts"),
    ],
};

pub const ANGLES: Stmt = Stmt {
    name: "Angles",
    role: Role::Board,
    subject: "copper",
    doc: "The directions a leg may take besides 0, 45 and 90 degrees, declared once for the board (direction §0.7's opt-in exception, e.g. for a part placed at an angle): each (a, b) allows every leg parallel to it, exactly (dx·b = dy·a on integer nm).",
    positional: &[],
    variadic: None,
    named: &[
        req("extra", Ty::Directions, "the directions, as whole-number (a, b) pairs"),
        fact("source", Ty::Text, "copper.no_source", "warning", "always", "why the board takes these directions"),
    ],
    elsewhere: &[("arcs", "no arc corners in step 5's vocabulary (docs/rust-architecture.md §24.8 question 6)")],
};

pub const BRIDGE: Stmt = Stmt {
    name: "Bridge",
    role: Role::Requirement,
    subject: "grounds",
    doc: "The one point two grounds are tied, and the part (or the off-board pads) that ties them: held against the sheet.",
    positional: &[req("a", Ty::Net, "one ground"), req("b", Ty::Net, "the other")],
    variadic: None,
    named: &[
        req("at", Ty::Strs, "the tying part's reference, or for off_board the two REF.PAD that leave the board"),
        opt("kind", Ty::Word(&["short", "cap", "bead", "off_board"]), "what ties them (short when absent)"),
        fact("why", Ty::Text, "bridge.off_board", "error", "kind=\"off_board\"", "where an off-board tie is made"),
    ],
    elsewhere: &[],
};

pub const NETLIST: Stmt = Stmt {
    name: "Netlist",
    role: Role::Record,
    subject: "circuit",
    doc: "The netlist record: the circuit this physics file was last accepted against (docs/rust-architecture.md §32.5). Written by `pcbc spec init` and `pcbc spec record`, in the top file only; check holds the sheet to it.",
    positional: &[],
    variadic: None,
    named: &[
        req("nets", Ty::NetPins, "every net but KiCad's single-pin unconnected-(…) nets, by its exact name: its pins as REF.NUMBER"),
        req("parts", Ty::PartRows, "every part, wired or not: (Value, MPN, footprint name)"),
        req("flags", Ty::Flags(pcbc_model::physics::FLAGS), "each part whose KiCad flags take it out of the fitted circuit (dnp) or the BOM (not_in_bom)"),
    ],
    elsewhere: &[],
};

/// The physics file's statements.
pub const STATEMENTS: &[Stmt] = &[
    GROUND, RAIL, NET, BOARD, PLANE, ANGLES, BRIDGE, PATH, PAIR, BUS, LOOP, THERMAL, KEEP_AWAY, UNDER, ISOLATION, FAB,
    COPPER, DIELECTRIC, NETLIST, COMPONENT,
];

pub fn statement(name: &str) -> &'static Stmt {
    STATEMENTS.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no statement {name} in the physics table"))
}

/// Whether `GAP` may stand for this field of this statement (§32.2.6): a required named field of a net, requirement
/// or board statement whose value is a number, a word or a fab profile. Never a subject: a net, a pin or a part.
pub fn gap_allowed(stmt: &Stmt, field: &Field) -> bool {
    matches!(stmt.role, Role::Net | Role::Requirement | Role::Board)
        && field.need == Need::Required
        && stmt.named.iter().any(|f| f.name == field.name)
        && field.ty.admits_gap()
}

/// Every field `GAP` may stand for, as `(statement, field)`: what `pcbc lang` and the binder say alike.
pub fn gap_fields() -> Vec<(&'static str, &'static str)> {
    STATEMENTS.iter().flat_map(|s| s.named.iter().filter(|f| gap_allowed(s, f)).map(|f| (s.name, f.name))).collect()
}

/// The physics table as data, as `pcbc lang --json` gives it: every statement, and where `GAP` may stand.
pub fn describe() -> serde_json::Value {
    serde_json::json!({
        "statements": crate::table::describe_statements(STATEMENTS),
        "gap": gap_fields().iter().map(|(s, f)| serde_json::json!({ "statement": s, "field": f })).collect::<Vec<_>>(),
    })
}

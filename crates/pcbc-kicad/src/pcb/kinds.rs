//! The closed field lists (§25.3, §34.9): for every object kind of a KiCad 9, 10 or 11 (file version 20261031) board,
//! each field the reader maps, and each it ignores with the reason no verdict reads it. A field on no list is
//! `kicad.unmapped`.

/// What the reader does with a field.
#[derive(Clone, Copy, Debug)]
pub enum Use {
    /// Mapped onto the board's model.
    Read,
    /// Not read, for the stated reason.
    Ignored(&'static str),
    /// An object or a field the reader knows and does not map (text, an annotation, a curve, an ellipse, a line's end
    /// shape). On a layer the reader maps (copper, Edge.Cuts) it is `kicad.unmapped`, an error: KiCad plots it there.
    /// Elsewhere it is not read, for the reason.
    OffMapped(&'static str),
    /// Mapped, and its own fields are checked against their list.
    Nested(&'static Kind),
}

/// One object kind: how many bare values follow its head (a pad's number, type and shape), the bare words it may
/// carry after them (KiCad's flags), its fields, and the fields KiCad may write more than once. Any other field
/// written twice is `kicad.malformed`: KiCad writes it once, and reads the last of several.
#[derive(Debug)]
pub struct Kind {
    pub name: &'static str,
    pub positional: usize,
    pub flags: &'static [&'static str],
    pub fields: &'static [(&'static str, Use)],
    pub repeats: &'static [&'static str],
}

impl Kind {
    pub fn field(&self, head: &str) -> Option<&Use> {
        self.fields.iter().find(|(h, _)| *h == head).map(|(_, u)| u)
    }
}

const SHEET: &str = "the drawing sheet and its title block, printed on plots";
const FONTS: &str = "fonts and files embedded for display and 3D; no verdict reads them";
const ANNOTATION: &str =
    "an annotation drawn for people (a dimension, image, target, table, generated table, drill map, barcode or point)";
const TEXT: &str = "text, drawn for people";
const CURVE: &str = "a Bézier curve, drawn for people";
const ELLIPSE: &str = "an ellipse or elliptical arc, which the geometry does not read";
const LINE_END: &str = "an arrow, circle or square drawn at a line's end, which the geometry does not read";
const CUSTOM: &str = "a property the owner names and sets on the object (§34.2); no verdict reads it";
const CONSTRAINT: &str = "a geometric constraint the editor keeps between items; the items are read as they lie";
const LIBRARY: &str = "library search text";
const RENDER: &str = "how the editor draws it";

pub static TOP: Kind = Kind {
    name: "kicad_pcb",
    positional: 0,
    flags: &[],
    fields: &[
        ("version", Use::Read),
        ("generator", Use::Read),
        ("generator_version", Use::Read),
        ("general", Use::Read),
        ("paper", Use::Ignored(SHEET)),
        ("title_block", Use::Ignored(SHEET)),
        ("layers", Use::Read),
        ("setup", Use::Read),
        ("property", Use::Ignored("the board's text variables, substituted into text")),
        ("net", Use::Nested(&NET_ENTRY)),
        ("footprint", Use::Read),
        ("segment", Use::Read),
        ("arc", Use::Read),
        ("via", Use::Read),
        ("zone", Use::Read),
        ("group", Use::Read),
        ("gr_line", Use::Read),
        ("gr_rect", Use::Read),
        ("gr_circle", Use::Read),
        ("gr_arc", Use::Read),
        ("gr_poly", Use::Read),
        ("gr_curve", Use::OffMapped(CURVE)),
        ("gr_text", Use::OffMapped(TEXT)),
        ("gr_text_box", Use::OffMapped(TEXT)),
        ("dimension", Use::OffMapped(ANNOTATION)),
        ("image", Use::OffMapped(ANNOTATION)),
        ("target", Use::OffMapped(ANNOTATION)),
        ("table", Use::OffMapped(ANNOTATION)),
        ("barcode", Use::OffMapped(ANNOTATION)),
        ("point", Use::OffMapped(ANNOTATION)),
        ("drill_chart", Use::OffMapped(ANNOTATION)),
        ("stackup_table", Use::OffMapped(ANNOTATION)),
        ("drill_map", Use::OffMapped(ANNOTATION)),
        ("gr_ellipse", Use::OffMapped(ELLIPSE)),
        ("gr_ellipse_arc", Use::OffMapped(ELLIPSE)),
        ("generated", Use::Ignored("a length-tuning pattern's parameters; the tracks it made are read as tracks")),
        ("constraint", Use::Ignored(CONSTRAINT)),
        ("grid_item", Use::Ignored("an editor grid for the cursor, routing and placement; it draws nothing")),
        (
            "net_chains",
            Use::Ignored("net chains for KiCad's length tuning; pcbc compiles no rule on them (§34.4.4, stage R2)"),
        ),
        ("embedded_fonts", Use::Ignored(FONTS)),
        ("embedded_files", Use::Ignored(FONTS)),
    ],
    repeats: &[
        "property",
        "net",
        "footprint",
        "segment",
        "arc",
        "via",
        "zone",
        "group",
        "gr_line",
        "gr_rect",
        "gr_circle",
        "gr_arc",
        "gr_poly",
        "gr_curve",
        "gr_text",
        "gr_text_box",
        "dimension",
        "image",
        "target",
        "table",
        "barcode",
        "point",
        "drill_chart",
        "stackup_table",
        "drill_map",
        "gr_ellipse",
        "gr_ellipse_arc",
        "generated",
        "constraint",
        "grid_item",
    ],
};

/// A KiCad 9 net table entry: `(net 3 "GND")`.
pub static NET_ENTRY: Kind = Kind { name: "net", positional: 2, flags: &[], fields: &[], repeats: &[] };

pub static GENERAL: Kind = Kind {
    name: "general",
    positional: 0,
    flags: &[],
    fields: &[
        ("thickness", Use::Read),
        ("legacy_teardrops", Use::Ignored("a flag KiCad sets when it converted a board's older teardrops")),
    ],
    repeats: &[],
};

const VIA_PROTECTION: &str = "IPC-4761 via protection written to fab outputs; no v1 verdict reads it";

pub static SETUP: Kind = Kind {
    name: "setup",
    positional: 0,
    flags: &[],
    fields: &[
        ("stackup", Use::Nested(&STACKUP)),
        ("pad_to_mask_clearance", Use::Read),
        ("solder_mask_min_width", Use::Read),
        ("pad_to_paste_clearance", Use::Read),
        ("pad_to_paste_clearance_ratio", Use::Read),
        ("allow_soldermask_bridges_in_footprints", Use::Read),
        ("tenting", Use::Read),
        ("covering", Use::Ignored(VIA_PROTECTION)),
        ("plugging", Use::Ignored(VIA_PROTECTION)),
        ("capping", Use::Ignored(VIA_PROTECTION)),
        ("filling", Use::Ignored(VIA_PROTECTION)),
        ("aux_axis_origin", Use::Ignored("the drill and place files' origin")),
        ("grid_origin", Use::Ignored(RENDER)),
        ("pcbplotparams", Use::Ignored("plot settings for fab output; pcbc writes its own")),
        ("drill_symbol_profile", Use::Ignored("the symbols a drill map draws, a fab drawing; no verdict reads it")),
    ],
    repeats: &[],
};

pub static STACKUP: Kind = Kind {
    name: "stackup",
    positional: 0,
    flags: &[],
    fields: &[
        ("layer", Use::Nested(&STACK_LAYER)),
        ("copper_finish", Use::Read),
        ("dielectric_constraints", Use::Read),
        ("edge_connector", Use::Read),
        ("castellated_pads", Use::Read),
        ("edge_plating", Use::Read),
    ],
    repeats: &["layer"],
};

/// A stackup layer of several dielectric sublayers writes `addsublayer` and then each sublayer's own fields; the
/// reader maps the first and leaves `addsublayer` unmapped, so such a stackup is a warning.
const STACK_SUBLAYER_FIELDS: &[&str] =
    &["thickness", "material", "epsilon_r", "loss_tangent", "spec_frequency", "dielectric_model", "color"];

pub static STACK_LAYER: Kind = Kind {
    name: "layer",
    positional: 1,
    flags: &[],
    fields: &[
        ("type", Use::Read),
        ("thickness", Use::Read),
        ("material", Use::Read),
        ("epsilon_r", Use::Read),
        ("loss_tangent", Use::Read),
        ("spec_frequency", Use::Read),
        ("dielectric_model", Use::Read),
        ("color", Use::Ignored(RENDER)),
    ],
    repeats: STACK_SUBLAYER_FIELDS,
};

pub static FOOTPRINT: Kind = Kind {
    name: "footprint",
    positional: 1,
    flags: &["locked", "placed"],
    fields: &[
        ("layer", Use::Read),
        ("uuid", Use::Read),
        ("at", Use::Read),
        ("transform", Use::Nested(&TRANSFORM)),
        ("locked", Use::Read),
        ("placed", Use::Read),
        ("property", Use::Read),
        ("path", Use::Read),
        ("sheetname", Use::Read),
        ("sheetfile", Use::Read),
        ("attr", Use::Read),
        ("clearance", Use::Read),
        ("solder_mask_margin", Use::Read),
        ("solder_paste_margin", Use::Read),
        ("solder_paste_margin_ratio", Use::Read),
        ("solder_paste_ratio", Use::Read),
        ("zone_connect", Use::Read),
        ("thermal_width", Use::Read),
        ("thermal_gap", Use::Read),
        ("net_tie_pad_groups", Use::Read),
        ("jumper_pad_groups", Use::Read),
        ("duplicate_pad_numbers_are_jumpers", Use::Read),
        ("pad", Use::Read),
        ("fp_line", Use::Read),
        ("fp_rect", Use::Read),
        ("fp_circle", Use::Read),
        ("fp_arc", Use::Read),
        ("fp_poly", Use::Read),
        ("fp_curve", Use::OffMapped(CURVE)),
        ("fp_text", Use::OffMapped(TEXT)),
        ("fp_text_box", Use::OffMapped(TEXT)),
        ("fp_ellipse", Use::OffMapped(ELLIPSE)),
        ("fp_ellipse_arc", Use::OffMapped(ELLIPSE)),
        ("zone", Use::Read),
        ("model", Use::Read),
        ("descr", Use::Ignored(LIBRARY)),
        ("tags", Use::Ignored(LIBRARY)),
        ("version", Use::Ignored("the library file's format version")),
        ("generator", Use::Ignored("the program that wrote the library file")),
        ("generator_version", Use::Ignored("the program that wrote the library file")),
        ("private_layers", Use::Ignored("user layers kept private to the footprint's library")),
        ("units", Use::Ignored("names for a multi-unit part's units, for the sheet")),
        ("component_classes", Use::Ignored("component classes for rule conditions; pcbc compiles its own rules")),
        ("group", Use::Ignored("a grouping of the footprint's own drawings in its editor")),
        ("constraint", Use::Ignored(CONSTRAINT)),
        ("custom_property", Use::Ignored(CUSTOM)),
        ("dimension", Use::OffMapped(ANNOTATION)),
        ("image", Use::OffMapped(ANNOTATION)),
        ("table", Use::OffMapped(ANNOTATION)),
        ("barcode", Use::OffMapped(ANNOTATION)),
        ("point", Use::OffMapped(ANNOTATION)),
        ("embedded_fonts", Use::Ignored(FONTS)),
        ("embedded_files", Use::Ignored(FONTS)),
    ],
    repeats: &[
        "property",
        "pad",
        "fp_line",
        "fp_rect",
        "fp_circle",
        "fp_arc",
        "fp_poly",
        "fp_curve",
        "fp_text",
        "fp_text_box",
        "fp_ellipse",
        "fp_ellipse_arc",
        "zone",
        "model",
        "group",
        "constraint",
        "custom_property",
        "dimension",
        "image",
        "table",
        "barcode",
        "point",
    ],
};

/// A footprint's pose in KiCad 11 (file version 20261031), in place of `(at …)`: `(transform (translate x y) (rotate a)
/// (scale sx sy))`.
pub static TRANSFORM: Kind = Kind {
    name: "transform",
    positional: 0,
    flags: &[],
    fields: &[("translate", Use::Read), ("rotate", Use::Read), ("scale", Use::Read)],
    repeats: &[],
};

/// The words `(attr …)` may hold that the reader maps.
pub const FOOTPRINT_ATTRS: &[&str] = &[
    "smd",
    "through_hole",
    "board_only",
    "exclude_from_pos_files",
    "exclude_from_bom",
    "allow_missing_courtyard",
    "dnp",
    "allow_soldermask_bridges",
];

/// The words `(attr …)` may hold that the reader does not map, each with the reason.
pub const IGNORED_ATTRS: &[(&str, &str)] =
    &[("exclude_from_sim", "the part is left out of a simulation; no verdict reads it")];

pub static PAD: Kind = Kind {
    name: "pad",
    positional: 3,
    flags: &["locked", "remove_unused_layers", "keep_end_layers"],
    fields: &[
        ("at", Use::Read),
        ("size", Use::Read),
        ("drill", Use::Nested(&DRILL)),
        ("layers", Use::Read),
        ("roundrect_rratio", Use::Read),
        ("chamfer_ratio", Use::Read),
        ("chamfer", Use::Read),
        ("rect_delta", Use::Read),
        ("options", Use::Nested(&PAD_OPTIONS)),
        ("primitives", Use::Nested(&PRIMITIVES)),
        ("remove_unused_layers", Use::Read),
        ("keep_end_layers", Use::Read),
        ("zone_layer_connections", Use::Read),
        ("net", Use::Read),
        ("uuid", Use::Read),
        ("locked", Use::Read),
        ("property", Use::Read),
        ("die_length", Use::Read),
        ("clearance", Use::Read),
        ("solder_mask_margin", Use::Read),
        ("solder_paste_margin", Use::Read),
        ("solder_paste_margin_ratio", Use::Read),
        ("zone_connect", Use::Read),
        ("thermal_bridge_width", Use::Read),
        ("thermal_bridge_angle", Use::Read),
        ("thermal_gap", Use::Read),
        ("pinfunction", Use::Ignored("the sheet's pin name, copied onto the pad; parity reads the sheet")),
        ("pintype", Use::Ignored("the sheet's pin type, copied onto the pad; parity reads the sheet")),
        ("teardrops", Use::Ignored("teardrop generation settings; the teardrops KiCad drew are zones, read as zones")),
        ("sim_electrical_type", Use::Ignored("the pad's role in a simulation (source or sink); no verdict reads it")),
        ("custom_property", Use::Ignored(CUSTOM)),
    ],
    repeats: &["custom_property"],
};

pub static DRILL: Kind =
    Kind { name: "drill", positional: 3, flags: &[], fields: &[("offset", Use::Read)], repeats: &[] };

pub static PAD_OPTIONS: Kind = Kind {
    name: "options",
    positional: 0,
    flags: &[],
    fields: &[("clearance", Use::Read), ("anchor", Use::Read)],
    repeats: &[],
};

pub static PRIMITIVES: Kind = Kind {
    name: "primitives",
    positional: 0,
    flags: &[],
    fields: &[
        ("gr_line", Use::Nested(&PRIMITIVE)),
        ("gr_rect", Use::Nested(&PRIMITIVE)),
        ("gr_circle", Use::Nested(&PRIMITIVE)),
        ("gr_arc", Use::Nested(&PRIMITIVE)),
        ("gr_poly", Use::Nested(&PRIMITIVE)),
    ],
    repeats: &["gr_line", "gr_rect", "gr_circle", "gr_arc", "gr_poly"],
};

pub static PRIMITIVE: Kind = Kind {
    name: "primitive",
    positional: 0,
    flags: &[],
    fields: &[
        ("start", Use::Read),
        ("mid", Use::Read),
        ("end", Use::Read),
        ("center", Use::Read),
        ("pts", Use::Nested(&PTS)),
        ("width", Use::Read),
        ("stroke", Use::Nested(&STROKE)),
        ("fill", Use::Read),
    ],
    repeats: &[],
};

pub static PTS: Kind = Kind { name: "pts", positional: 0, flags: &[], fields: &[("xy", Use::Read)], repeats: &["xy"] };

pub static STROKE: Kind = Kind {
    name: "stroke",
    positional: 0,
    flags: &[],
    fields: &[("width", Use::Read), ("type", Use::Ignored(RENDER)), ("color", Use::Ignored(RENDER))],
    repeats: &[],
};

/// A drawing, on the board (`gr_*`) or in a footprint (`fp_*`).
const GRAPHIC_FIELDS: &[(&str, Use)] = &[
    ("start", Use::Read),
    ("mid", Use::Read),
    ("end", Use::Read),
    ("center", Use::Read),
    ("pts", Use::Nested(&PTS)),
    ("stroke", Use::Nested(&STROKE)),
    ("width", Use::Read),
    ("fill", Use::Read),
    ("layer", Use::Read),
    ("net", Use::Read),
    ("uuid", Use::Read),
    ("locked", Use::Ignored("an editor lock; it changes no copper")),
    ("solder_mask_margin", Use::Ignored("a mask opening on a drawing; no v1 verdict reads drawn mask")),
    ("start_shape", Use::OffMapped(LINE_END)),
    ("end_shape", Use::OffMapped(LINE_END)),
    ("custom_property", Use::Ignored(CUSTOM)),
];

pub static GR: Kind =
    Kind { name: "gr", positional: 0, flags: &["locked"], fields: GRAPHIC_FIELDS, repeats: &["custom_property"] };

pub static FP_GRAPHIC: Kind =
    Kind { name: "fp", positional: 0, flags: &["locked"], fields: GRAPHIC_FIELDS, repeats: &["custom_property"] };

pub static GROUP: Kind = Kind {
    name: "group",
    positional: 1,
    flags: &["locked"],
    fields: &[
        ("uuid", Use::Read),
        ("members", Use::Read),
        ("locked", Use::Read),
        ("lib_id", Use::Ignored("the design block it came from")),
        ("custom_property", Use::Ignored(CUSTOM)),
    ],
    repeats: &["custom_property"],
};

const TRACK_FIELDS: &[(&str, Use)] = &[
    ("start", Use::Read),
    ("end", Use::Read),
    ("width", Use::Read),
    ("layer", Use::Read),
    ("net", Use::Read),
    ("uuid", Use::Read),
    ("locked", Use::Read),
    ("custom_property", Use::Ignored(CUSTOM)),
];

pub static SEGMENT: Kind =
    Kind { name: "segment", positional: 0, flags: &["locked"], fields: TRACK_FIELDS, repeats: &["custom_property"] };

pub static ARC: Kind = Kind {
    name: "arc",
    positional: 0,
    flags: &["locked"],
    fields: &[
        ("start", Use::Read),
        ("mid", Use::Read),
        ("end", Use::Read),
        ("width", Use::Read),
        ("layer", Use::Read),
        ("net", Use::Read),
        ("uuid", Use::Read),
        ("locked", Use::Read),
        ("custom_property", Use::Ignored(CUSTOM)),
    ],
    repeats: &["custom_property"],
};

pub static VIA: Kind = Kind {
    name: "via",
    positional: 0,
    flags: &["blind", "micro", "locked", "free", "remove_unused_layers", "keep_end_layers"],
    fields: &[
        ("at", Use::Read),
        ("size", Use::Read),
        ("drill", Use::Read),
        ("layers", Use::Read),
        ("net", Use::Read),
        ("uuid", Use::Read),
        ("locked", Use::Read),
        ("free", Use::Read),
        ("remove_unused_layers", Use::Read),
        ("keep_end_layers", Use::Read),
        ("zone_layer_connections", Use::Read),
        ("tenting", Use::Read),
        ("covering", Use::Ignored(VIA_PROTECTION)),
        ("plugging", Use::Ignored(VIA_PROTECTION)),
        ("capping", Use::Ignored(VIA_PROTECTION)),
        ("filling", Use::Ignored(VIA_PROTECTION)),
        ("teardrops", Use::Ignored("teardrop generation settings; the teardrops KiCad drew are zones, read as zones")),
        ("custom_property", Use::Ignored(CUSTOM)),
    ],
    repeats: &["custom_property"],
};

const FILL_PARAMETER: &str = "a fill parameter: fast judges the saved fill, full the fill KiCad computes from it";

pub static ZONE: Kind = Kind {
    name: "zone",
    positional: 0,
    flags: &[],
    fields: &[
        ("net", Use::Read),
        ("net_name", Use::Read),
        ("layer", Use::Read),
        ("layers", Use::Read),
        ("uuid", Use::Read),
        ("name", Use::Read),
        ("priority", Use::Read),
        ("connect_pads", Use::Nested(&CONNECT_PADS)),
        ("min_thickness", Use::Read),
        ("fill", Use::Nested(&ZONE_FILL)),
        ("keepout", Use::Nested(&KEEPOUT)),
        ("polygon", Use::Nested(&POLYGON)),
        ("filled_polygon", Use::Nested(&FILLED_POLYGON)),
        ("attr", Use::Nested(&ZONE_ATTR)),
        ("locked", Use::Read),
        ("hatch", Use::Ignored(RENDER)),
        ("filled_areas_thickness", Use::Ignored("a KiCad 5 fill setting; KiCad 6 and later write it no")),
        ("placement", Use::Ignored("a rule area's multi-channel placement source; no verdict reads it")),
        ("custom_property", Use::Ignored(CUSTOM)),
    ],
    repeats: &["polygon", "filled_polygon", "custom_property"],
};

pub static CONNECT_PADS: Kind = Kind {
    name: "connect_pads",
    positional: 0,
    flags: &["yes", "no", "thru_hole_only"],
    fields: &[("clearance", Use::Read)],
    repeats: &[],
};

pub static ZONE_FILL: Kind = Kind {
    name: "fill",
    positional: 0,
    flags: &["yes"],
    fields: &[
        ("thermal_gap", Use::Read),
        ("thermal_bridge_width", Use::Read),
        ("mode", Use::Ignored(FILL_PARAMETER)),
        ("smoothing", Use::Ignored(FILL_PARAMETER)),
        ("radius", Use::Ignored(FILL_PARAMETER)),
        ("island_removal_mode", Use::Ignored(FILL_PARAMETER)),
        ("island_area_min", Use::Ignored(FILL_PARAMETER)),
        ("hatch_thickness", Use::Ignored(FILL_PARAMETER)),
        ("hatch_gap", Use::Ignored(FILL_PARAMETER)),
        ("hatch_orientation", Use::Ignored(FILL_PARAMETER)),
        ("hatch_smoothing_level", Use::Ignored(FILL_PARAMETER)),
        ("hatch_smoothing_value", Use::Ignored(FILL_PARAMETER)),
        ("hatch_border_algorithm", Use::Ignored(FILL_PARAMETER)),
        ("hatch_min_hole_area", Use::Ignored(FILL_PARAMETER)),
        ("thieving", Use::Ignored(FILL_PARAMETER)),
    ],
    repeats: &[],
};

pub static KEEPOUT: Kind = Kind {
    name: "keepout",
    positional: 0,
    flags: &[],
    fields: &[
        ("tracks", Use::Read),
        ("vias", Use::Read),
        ("pads", Use::Read),
        ("copperpour", Use::Read),
        ("footprints", Use::Read),
    ],
    repeats: &[],
};

pub static POLYGON: Kind =
    Kind { name: "polygon", positional: 0, flags: &[], fields: &[("pts", Use::Nested(&PTS))], repeats: &[] };

pub static FILLED_POLYGON: Kind = Kind {
    name: "filled_polygon",
    positional: 0,
    flags: &[],
    fields: &[("layer", Use::Read), ("pts", Use::Nested(&PTS)), ("island", Use::Read)],
    repeats: &[],
};

pub static ZONE_ATTR: Kind =
    Kind { name: "attr", positional: 0, flags: &[], fields: &[("teardrop", Use::Nested(&TEARDROP))], repeats: &[] };

pub static TEARDROP: Kind =
    Kind { name: "teardrop", positional: 0, flags: &[], fields: &[("type", Use::Read)], repeats: &[] };

/// Every kind the reader checks, the board first.
pub const ALL: &[&Kind] = &[
    &TOP,
    &NET_ENTRY,
    &GENERAL,
    &SETUP,
    &STACKUP,
    &STACK_LAYER,
    &FOOTPRINT,
    &TRANSFORM,
    &PAD,
    &DRILL,
    &PAD_OPTIONS,
    &PRIMITIVES,
    &PRIMITIVE,
    &PTS,
    &STROKE,
    &GR,
    &FP_GRAPHIC,
    &GROUP,
    &SEGMENT,
    &ARC,
    &VIA,
    &ZONE,
    &CONNECT_PADS,
    &ZONE_FILL,
    &KEEPOUT,
    &POLYGON,
    &FILLED_POLYGON,
    &ZONE_ATTR,
    &TEARDROP,
];

/// Every field on every kind that the reader does not map, with the reason (an object off the layers it maps
/// included), for `pcbc explain` and the tests.
pub fn ignored() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut out = Vec::new();
    for k in ALL {
        for (f, u) in k.fields {
            if let Use::Ignored(why) | Use::OffMapped(why) = u {
                out.push((k.name, *f, *why));
            }
        }
    }
    out.extend(IGNORED_ATTRS.iter().map(|(w, why)| ("attr", *w, *why)));
    out
}

//! pcbc's standard library, compiled into the binary: fab profiles and interface standards as readable, cited
//! Starlark data loaded as `@pcbc//<path>` (docs/rust-architecture.md §3.2, §3.3), and the vendored KiCad lands of the
//! generic chip passives (`@pcbc//footprints/…`) and the symbols the sheet draws them and the power nets with
//! (`@pcbc//symbols/…`), both CC-BY-SA 4.0 (see each NOTICE).

const FILES: &[(&str, &str)] = &[
    ("fab/jlcpcb.star", include_str!("../std/fab/jlcpcb.star")),
    ("std/usb.star", include_str!("../std/std/usb.star")),
];

const FOOTPRINTS: &[(&str, &str)] = &[
    ("R_0402_1005Metric.kicad_mod", include_str!("../std/footprints/R_0402_1005Metric.kicad_mod")),
    ("R_0603_1608Metric.kicad_mod", include_str!("../std/footprints/R_0603_1608Metric.kicad_mod")),
    ("R_0805_2012Metric.kicad_mod", include_str!("../std/footprints/R_0805_2012Metric.kicad_mod")),
    ("R_1206_3216Metric.kicad_mod", include_str!("../std/footprints/R_1206_3216Metric.kicad_mod")),
    ("C_0402_1005Metric.kicad_mod", include_str!("../std/footprints/C_0402_1005Metric.kicad_mod")),
    ("C_0603_1608Metric.kicad_mod", include_str!("../std/footprints/C_0603_1608Metric.kicad_mod")),
    ("C_0805_2012Metric.kicad_mod", include_str!("../std/footprints/C_0805_2012Metric.kicad_mod")),
    ("C_1206_3216Metric.kicad_mod", include_str!("../std/footprints/C_1206_3216Metric.kicad_mod")),
];

const SYMBOLS: &[(&str, &str)] = &[
    ("Device_R.kicad_sym", include_str!("../std/symbols/Device_R.kicad_sym")),
    ("Device_C.kicad_sym", include_str!("../std/symbols/Device_C.kicad_sym")),
    ("power_GND.kicad_sym", include_str!("../std/symbols/power_GND.kicad_sym")),
    ("power_VCC.kicad_sym", include_str!("../std/symbols/power_VCC.kicad_sym")),
    ("power_PWR_FLAG.kicad_sym", include_str!("../std/symbols/power_PWR_FLAG.kicad_sym")),
];

/// A vendored KiCad symbol (`@pcbc//symbols/…`, CC-BY-SA 4.0, see its NOTICE), by file name.
pub(crate) fn symbol(name: &str) -> Option<&'static str> {
    SYMBOLS.iter().find(|(p, _)| *p == name).map(|(_, t)| *t)
}

/// A `.star` file of the standard library, by its path after `@pcbc//`.
pub fn file(path: &str) -> Option<&'static str> {
    FILES.iter().find(|(p, _)| *p == path).map(|(_, t)| *t)
}

/// Every `.star` file, as `@pcbc//<path>`.
pub fn names() -> Vec<String> {
    FILES.iter().map(|(p, _)| format!("@pcbc//{p}")).collect()
}

/// A vendored land, by file name.
pub(crate) fn footprint(name: &str) -> Option<&'static str> {
    FOOTPRINTS.iter().find(|(p, _)| *p == name).map(|(_, t)| *t)
}

/// The land KiCad's library gives a generic chip part of this prefix (`R`, `C`) and EIA package.
pub(crate) fn land(prefix: &str, package: &str) -> Option<String> {
    let metric = match package {
        "0402" => "1005Metric",
        "0603" => "1608Metric",
        "0805" => "2012Metric",
        "1206" => "3216Metric",
        _ => return None,
    };
    let name = format!("{prefix}_{package}_{metric}.kicad_mod");
    footprint(&name).map(|_| name)
}

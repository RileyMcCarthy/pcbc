//! pcbc's standard library, compiled into the binary and loaded as `@pcbc//<path>`: fab profiles and interface
//! standards as readable, cited Starlark data (docs/rust-architecture.md §3.2, §3.3).

const FILES: &[(&str, &str)] = &[
    ("fab/jlcpcb.star", include_str!("../std/fab/jlcpcb.star")),
    ("std/usb.star", include_str!("../std/std/usb.star")),
];

pub fn file(path: &str) -> Option<&'static str> {
    FILES.iter().find(|(p, _)| *p == path).map(|(_, t)| *t)
}

pub fn names() -> Vec<String> {
    FILES.iter().map(|(p, _)| format!("@pcbc//{p}")).collect()
}

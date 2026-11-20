//! KiCad's netlist export (`kicad-cli sch export netlist --format kicadsexpr`), read as text (docs/rust-architecture.md
//! §32.6): its sheet instances, its components with their fields, flags and units, the library symbols they draw
//! (`libparts`: each pin's number, name and type), and its nets with their nodes. `circuit::of_export` makes the
//! project's circuit of it.
//!
//! What the export holds, as pcbc's pinned KiCad writes it: no power or flag symbol (`#…`), as a component or a node;
//! no symbol excluded from the board; a net only when it has a node; one component per reference, its units merged (a
//! component carries one uuid per symbol placed); an unannotated reference (`R?`) once per symbol. A node's `pintype`
//! carries `+no_connect` when it is its net's only node and a no-connect flag stands on it, unless the pin's own type is
//! `no_connect`.

use crate::sexp::{parse, Sexp};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Debug)]
pub struct NetlistError(pub String);

impl fmt::Display for NetlistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NetlistError {}

/// One netlist export.
#[derive(Clone, Debug, PartialEq)]
pub struct Netlist {
    /// The export's format version (`E`).
    pub version: String,
    /// The program that wrote it (`Eeschema 10.99.0-6353-g0ef63a79e8`).
    pub tool: String,
    /// The sheet instances, in the export's order (by sheet number).
    pub sheets: Vec<Sheet>,
    /// In the export's order (by reference).
    pub components: Vec<Component>,
    /// The library symbols the components draw, by `(lib, part)`.
    pub libparts: BTreeMap<(String, String), LibPart>,
    /// In the export's order (by code).
    pub nets: Vec<Net>,
}

/// One sheet instance: its path by sheet names (`/`, `/Power/`) and by sheet uuids, and its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheet {
    pub names: String,
    pub uuids: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub reference: String,
    pub value: String,
    /// Empty when the symbol names none.
    pub footprint: String,
    /// The symbol's own fields other than Reference and Value (`Footprint`, `Datasheet`, `MPN`, …): name → text.
    pub fields: BTreeMap<String, String>,
    /// The library the symbol came from: `(lib, part)`.
    pub lib: (String, String),
    /// The sheet instance's path by sheet names (`/`, `/Power/`) and by uuids (`/`, `/<sheet uuid>/`).
    pub sheet_names: String,
    pub sheet_uuids: String,
    /// The sheet file the symbol is drawn on (its `Sheetfile` property).
    pub sheet_file: String,
    /// One uuid per symbol placed under this reference.
    pub uuids: Vec<String>,
    /// The units of the library symbol, each with the pin numbers it draws (a pin of the shared unit in each).
    pub units: Vec<Unit>,
    pub dnp: bool,
    pub in_bom: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub name: String,
    pub pins: Vec<String>,
}

/// A library symbol as the export lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibPart {
    /// By number.
    pub pins: BTreeMap<String, LibPin>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibPin {
    /// Empty for a pin with no name.
    pub name: String,
    pub etype: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub code: u32,
    pub name: String,
    /// The net class (`Default`, or the classes KiCad assigned, comma-separated).
    pub class: String,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node {
    pub reference: String,
    pub pin: String,
    /// KiCad's `pinfunction`, as written: `NAME_NUMBER`, the chosen alternate's name for a pin set to one (absent for
    /// an unnamed pin).
    pub function: Option<String>,
    /// The pin's electrical type (`passive`, `power_in`, …), an alternate function's when one is chosen.
    pub etype: String,
    /// `+no_connect`: the net's only node, flagged no-connect (never written on a pin of type `no_connect`).
    pub no_connect: bool,
}

impl Netlist {
    /// The component of a reference (the first, when an unannotated export lists it more than once).
    pub fn component(&self, reference: &str) -> Option<&Component> {
        self.components.iter().find(|c| c.reference == reference)
    }

    /// The KiCad version that wrote it: the tool's version (`10.99.0-6353-g0ef63a79e8`).
    pub fn kicad(&self) -> &str {
        self.tool.strip_prefix("Eeschema ").unwrap_or(&self.tool)
    }

    /// Each net by its name → its `(reference, pin)` nodes, power and flag symbols' (`#…`) left out and a net left
    /// with none dropped.
    pub fn nodes_by_name(&self) -> BTreeMap<String, BTreeSet<(String, String)>> {
        self.nets
            .iter()
            .filter_map(|n| {
                let nodes: BTreeSet<(String, String)> =
                    n.nodes.iter().filter(|d| !d.reference.starts_with('#')).map(|d| (d.reference.clone(), d.pin.clone())).collect();
                (!nodes.is_empty()).then(|| (n.name.clone(), nodes))
            })
            .collect()
    }
}

fn text<'a>(node: &'a Sexp, head: &str) -> Option<&'a str> {
    node.child(head).and_then(|c| c.arg(0))
}

fn need<'a>(node: &'a Sexp, head: &str, what: &str) -> Result<&'a str, NetlistError> {
    text(node, head).ok_or_else(|| NetlistError(format!("{what} has no ({head} …)")))
}

fn component(c: &Sexp) -> Result<Component, NetlistError> {
    let reference = need(c, "ref", "a component")?.to_string();
    let props: BTreeMap<&str, &str> = c.children("property").filter_map(|p| Some((text(p, "name")?, text(p, "value").unwrap_or_default()))).collect();
    let fields = c
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children("field"))
        .filter_map(|f| Some((text(f, "name")?.to_string(), f.arg(1).unwrap_or_default().to_string())))
        .collect();
    let lib = c.child("libsource");
    let sheet = c.child("sheetpath");
    let units = c
        .child("units")
        .into_iter()
        .flat_map(|u| u.children("unit"))
        .map(|u| Unit {
            name: text(u, "name").unwrap_or_default().to_string(),
            pins: u.child("pins").into_iter().flat_map(|p| p.children("pin")).filter_map(|p| text(p, "num")).map(str::to_string).collect(),
        })
        .collect();
    Ok(Component {
        value: text(c, "value").unwrap_or_default().to_string(),
        footprint: text(c, "footprint").unwrap_or_default().to_string(),
        fields,
        lib: (
            lib.and_then(|l| text(l, "lib")).unwrap_or_default().to_string(),
            lib.and_then(|l| text(l, "part")).unwrap_or_default().to_string(),
        ),
        sheet_names: sheet.and_then(|s| text(s, "names")).unwrap_or_default().to_string(),
        sheet_uuids: sheet.and_then(|s| text(s, "tstamps")).unwrap_or_default().to_string(),
        sheet_file: props.get("Sheetfile").copied().unwrap_or_default().to_string(),
        uuids: c.child("tstamps").map(|t| t.items()[1..].iter().filter_map(Sexp::text).map(str::to_string).collect()).unwrap_or_default(),
        units,
        dnp: props.contains_key("dnp"),
        in_bom: !props.contains_key("exclude_from_bom"),
        reference,
    })
}

fn libpart(l: &Sexp) -> Result<((String, String), LibPart), NetlistError> {
    let key = (need(l, "lib", "a libpart")?.to_string(), need(l, "part", "a libpart")?.to_string());
    let mut pins = BTreeMap::new();
    for p in l.child("pins").into_iter().flat_map(|p| p.children("pin")) {
        let what = format!("a pin of the libpart {}:{}", key.0, key.1);
        pins.insert(
            need(p, "num", &what)?.to_string(),
            LibPin { name: text(p, "name").unwrap_or_default().to_string(), etype: need(p, "type", &what)?.to_string() },
        );
    }
    Ok((key, LibPart { pins }))
}

fn net(n: &Sexp) -> Result<Net, NetlistError> {
    let code = need(n, "code", "a net")?;
    let code: u32 = code.parse().map_err(|_| NetlistError(format!("a net's code {code:?} is not a number")))?;
    let name = need(n, "name", "a net")?.to_string();
    let mut nodes = Vec::new();
    for d in n.children("node") {
        let what = format!("a node of {name}");
        let etype = need(d, "pintype", &what)?;
        let (etype, no_connect) = match etype.strip_suffix("+no_connect") {
            Some(t) => (t, true),
            None => (etype, false),
        };
        nodes.push(Node {
            reference: need(d, "ref", &what)?.to_string(),
            pin: need(d, "pin", &what)?.to_string(),
            function: text(d, "pinfunction").map(str::to_string),
            etype: etype.to_string(),
            no_connect,
        });
    }
    Ok(Net { code, name, class: text(n, "class").unwrap_or_default().to_string(), nodes })
}

/// The export, read.
pub fn read(text_in: &str) -> Result<Netlist, NetlistError> {
    let tree = parse(text_in).map_err(|e| NetlistError(format!("not an S-expression: {e}")))?;
    if tree.head() != Some("export") {
        return Err(NetlistError("not a KiCad netlist export: no (export …)".into()));
    }
    let design = tree.child("design");
    let sheets = design
        .into_iter()
        .flat_map(|d| d.children("sheet"))
        .map(|s| Sheet {
            names: text(s, "name").unwrap_or_default().to_string(),
            uuids: text(s, "tstamps").unwrap_or_default().to_string(),
            file: s.child("title_block").and_then(|t| text(t, "source")).unwrap_or_default().to_string(),
        })
        .collect();
    let components = tree.child("components").into_iter().flat_map(|c| c.children("comp")).map(component).collect::<Result<_, _>>()?;
    let libparts = tree.child("libparts").into_iter().flat_map(|l| l.children("libpart")).map(libpart).collect::<Result<_, _>>()?;
    let nets = tree.child("nets").ok_or_else(|| NetlistError("no (nets …)".into()))?.children("net").map(net).collect::<Result<_, _>>()?;
    Ok(Netlist {
        version: text(&tree, "version").unwrap_or_default().to_string(),
        tool: design.and_then(|d| text(d, "tool")).unwrap_or_default().to_string(),
        sheets,
        components,
        libparts,
        nets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_netlist_reads_its_sheets_components_libparts_and_nets() {
        let n = read(
            r##"(export (version "E") (design (tool "Eeschema 10.99.0-6353-g0ef63a79e8")
              (sheet (number "1") (name "/") (tstamps "/") (title_block (source "p.kicad_sch")))
              (sheet (number "2") (name "/Power/") (tstamps "/7d9b/") (title_block (source "power.kicad_sch"))))
            (components
              (comp (ref "R1") (value "1k") (footprint "R:R_0402")
                (fields (field (name "Footprint") "R:R_0402") (field (name "MPN") "RC0402"))
                (libsource (lib "Device") (part "R")) (property (name "dnp")) (property (name "exclude_from_bom"))
                (property (name "Sheetfile") (value "power.kicad_sch"))
                (sheetpath (names "/Power/") (tstamps "/7d9b/")) (tstamps "a1")
                (units (unit (name "A") (pins (pin (num "1")) (pin (num "2"))))))
              (comp (ref "U1") (value "X") (tstamps "u1" "u2") (units (unit (name "A") (pins)) (unit (name "B") (pins (pin (num "5")))))))
            (libparts (libpart (lib "Device") (part "R") (pins (pin (num "1") (name "") (type "passive")) (pin (num "2") (name "~") (type "passive")))))
            (nets
              (net (code "1") (name "/EN") (class "Power,Default") (node (ref "R1") (pin "2") (pintype "passive")) (node (ref "U1") (pin "3") (pinfunction "EN_3") (pintype "input")))
              (net (code "2") (name "GND") (node (ref "#PWR01") (pin "1") (pintype "power_in")))
              (net (code "3") (name "unconnected-(U1-NC-Pad4)") (node (ref "U1") (pin "4") (pintype "passive+no_connect")))))"##,
        )
        .unwrap();
        assert_eq!((n.version.as_str(), n.kicad()), ("E", "10.99.0-6353-g0ef63a79e8"));
        assert_eq!(
            n.sheets,
            [
                Sheet { names: "/".into(), uuids: "/".into(), file: "p.kicad_sch".into() },
                Sheet { names: "/Power/".into(), uuids: "/7d9b/".into(), file: "power.kicad_sch".into() }
            ]
        );
        let r1 = n.component("R1").unwrap();
        assert_eq!((r1.value.as_str(), r1.footprint.as_str(), r1.dnp, r1.in_bom), ("1k", "R:R_0402", true, false));
        assert_eq!(r1.fields["MPN"], "RC0402");
        assert_eq!(r1.lib, ("Device".to_string(), "R".to_string()));
        assert_eq!((r1.sheet_names.as_str(), r1.sheet_uuids.as_str(), r1.sheet_file.as_str(), r1.uuids.clone()), ("/Power/", "/7d9b/", "power.kicad_sch", vec!["a1".to_string()]));
        assert_eq!(r1.units, [Unit { name: "A".into(), pins: vec!["1".into(), "2".into()] }]);
        let u1 = n.component("U1").unwrap();
        assert!(!u1.dnp && u1.in_bom && u1.footprint.is_empty());
        assert_eq!((u1.uuids.len(), u1.units[0].pins.len(), u1.units[1].pins.clone()), (2, 0, vec!["5".to_string()]));
        let r = &n.libparts[&("Device".to_string(), "R".to_string())];
        assert_eq!((r.pins["1"].name.as_str(), r.pins["2"].name.as_str(), r.pins["2"].etype.as_str()), ("", "~", "passive"));
        assert_eq!((n.nets[0].class.as_str(), n.nets[0].nodes[1].function.as_deref()), ("Power,Default", Some("EN_3")));
        assert_eq!((n.nets[2].nodes[0].etype.as_str(), n.nets[2].nodes[0].no_connect), ("passive", true));
        let by = n.nodes_by_name();
        assert_eq!(by.keys().collect::<Vec<_>>(), ["/EN", "unconnected-(U1-NC-Pad4)"], "names exact; a net of power symbols only is dropped");
    }

    #[test]
    fn text_that_is_no_netlist_is_refused() {
        assert!(read("(kicad_sch)").is_err());
        assert!(read("(export (version \"E\"))").unwrap_err().0.contains("no (nets"));
        assert!(read("(export (nets (net (code \"x\") (name \"A\"))))").is_err());
        assert!(read("(export (libparts (libpart (lib \"L\") (part \"P\") (pins (pin (num \"1\") (name \"A\"))))) (nets))").unwrap_err().0.contains("(type"));
    }
}

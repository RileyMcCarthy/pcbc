//! KiCad's netlist export (`kicad-cli sch export netlist --format kicadsexpr`), read as text (docs/rust-architecture.md
//! §32.6.4): its components with their fields and flags, and its nets with their nodes. Full mode compares it with the
//! schematic reader's `Schematic`; the reader's known-answer tests hold the reader to the recordings of it.
//!
//! What the export holds, as KiCad 10.0.6 writes it: no power or flag symbol (`#…`), as a component or a node; no symbol
//! excluded from the board; a net only when it has a node; an unannotated reference (`R?`) once per symbol. A node's
//! `pintype` carries `+no_connect` when it is its net's only node and a no-connect flag stands on it, unless the pin's
//! own type is `no_connect`.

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
    /// The program that wrote it (`Eeschema 10.0.6`).
    pub tool: String,
    /// In the export's order (by reference).
    pub components: Vec<Component>,
    /// In the export's order (by code).
    pub nets: Vec<Net>,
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
    /// The sheet instance's path by sheet names (`/`, `/Power/`) and by uuids.
    pub sheet_names: String,
    pub sheet_uuids: String,
    pub dnp: bool,
    pub in_bom: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub code: u32,
    pub name: String,
    pub class: String,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node {
    pub reference: String,
    pub pin: String,
    /// KiCad's `pinfunction`, as written (absent for an unnamed pin).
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

/// The export, read.
pub fn read(text_in: &str) -> Result<Netlist, NetlistError> {
    let tree = parse(text_in).map_err(|e| NetlistError(format!("not an S-expression: {e}")))?;
    if tree.head() != Some("export") {
        return Err(NetlistError("not a KiCad netlist export: no (export …)".into()));
    }
    let design = tree.child("design");
    let mut components = Vec::new();
    for c in tree.child("components").into_iter().flat_map(|c| c.children("comp")) {
        let reference = need(c, "ref", "a component")?.to_string();
        let props: BTreeMap<&str, &str> =
            c.children("property").filter_map(|p| Some((text(p, "name")?, text(p, "value").unwrap_or_default()))).collect();
        let fields = c
            .child("fields")
            .into_iter()
            .flat_map(|f| f.children("field"))
            .filter_map(|f| Some((text(f, "name")?.to_string(), f.arg(1).unwrap_or_default().to_string())))
            .collect();
        let lib = c.child("libsource");
        let sheet = c.child("sheetpath");
        let comp = Component {
            value: text(c, "value").unwrap_or_default().to_string(),
            footprint: text(c, "footprint").unwrap_or_default().to_string(),
            fields,
            lib: (
                lib.and_then(|l| text(l, "lib")).unwrap_or_default().to_string(),
                lib.and_then(|l| text(l, "part")).unwrap_or_default().to_string(),
            ),
            sheet_names: sheet.and_then(|s| text(s, "names")).unwrap_or_default().to_string(),
            sheet_uuids: sheet.and_then(|s| text(s, "tstamps")).unwrap_or_default().to_string(),
            dnp: props.contains_key("dnp"),
            in_bom: !props.contains_key("exclude_from_bom"),
            reference,
        };
        components.push(comp);
    }
    let nets_node = tree.child("nets").ok_or_else(|| NetlistError("no (nets …)".into()))?;
    let mut nets = Vec::new();
    for n in nets_node.children("net") {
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
        nets.push(Net { code, name, class: text(n, "class").unwrap_or_default().to_string(), nodes });
    }
    Ok(Netlist {
        version: text(&tree, "version").unwrap_or_default().to_string(),
        tool: design.and_then(|d| text(d, "tool")).unwrap_or_default().to_string(),
        components,
        nets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_netlist_reads_its_components_and_nets() {
        let n = read(
            r##"(export (version "E") (design (tool "Eeschema 10.0.6"))
            (components
              (comp (ref "R1") (value "1k") (footprint "R:R_0402")
                (fields (field (name "Footprint") "R:R_0402") (field (name "MPN") "RC0402"))
                (libsource (lib "Device") (part "R")) (property (name "dnp")) (property (name "exclude_from_bom"))
                (sheetpath (names "/") (tstamps "/")))
              (comp (ref "U1") (value "X")))
            (nets
              (net (code "1") (name "/EN") (class "Default") (node (ref "R1") (pin "2") (pintype "passive")) (node (ref "U1") (pin "3") (pinfunction "EN_3") (pintype "input")))
              (net (code "2") (name "GND") (node (ref "#PWR01") (pin "1") (pintype "power_in")))
              (net (code "3") (name "unconnected-(U1-NC-Pad4)") (node (ref "U1") (pin "4") (pintype "passive+no_connect")))))"##,
        )
        .unwrap();
        assert_eq!((n.version.as_str(), n.tool.as_str()), ("E", "Eeschema 10.0.6"));
        let r1 = n.component("R1").unwrap();
        assert_eq!((r1.value.as_str(), r1.footprint.as_str(), r1.dnp, r1.in_bom), ("1k", "R:R_0402", true, false));
        assert_eq!(r1.fields["MPN"], "RC0402");
        assert_eq!(r1.lib, ("Device".to_string(), "R".to_string()));
        let u1 = n.component("U1").unwrap();
        assert!(!u1.dnp && u1.in_bom && u1.footprint.is_empty());
        assert_eq!(n.nets[0].nodes[1].function.as_deref(), Some("EN_3"));
        assert_eq!((n.nets[2].nodes[0].etype.as_str(), n.nets[2].nodes[0].no_connect), ("passive", true));
        let by = n.nodes_by_name();
        assert_eq!(by.keys().collect::<Vec<_>>(), ["/EN", "unconnected-(U1-NC-Pad4)"], "names exact; a net of power symbols only is dropped");
    }

    #[test]
    fn text_that_is_no_netlist_is_refused() {
        assert!(read("(kicad_sch)").is_err());
        assert!(read("(export (version \"E\"))").unwrap_err().0.contains("no (nets"));
        assert!(read("(export (nets (net (code \"x\") (name \"A\"))))").is_err());
    }
}

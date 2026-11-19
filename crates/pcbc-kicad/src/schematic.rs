//! A KiCad schematic read as the circuit (docs/rust-architecture.md §32.6): its parts with their fields and flags, the
//! nets KiCad makes of its wires, labels, power symbols and sheets, and each net by the name KiCad gives it. The
//! schematic is the only source of the circuit (direction §0.9); fast mode reads it here with no KiCad, and full mode
//! holds this reading to KiCad's own netlist export (`netlist`).
//!
//! **KiCad 10.0.6's connection rules** (§32.6.2), each held by a known-answer sheet whose answer is kicad-cli's netlist:
//! 1. Items whose connection points are equal join. Points are KiCad's own: the written millimetres rounded to its
//!    100 nm unit, as eeschema loads them (so 50.80004 is 50.8, and 50.80006 is not).
//! 2. A label (local, global, hierarchical or directive), a junction or a sheet pin on a wire's interior joins that
//!    wire. A wire end or a pin end there does not, unless a junction is there too. A pin whose type is `no_connect`
//!    (its chosen function's, when it has one) joins nothing: it is a net of its own.
//! 3. Wires that cross or overlap do not join.
//! 4. A power symbol's power input joins the net its Value names: global for `(power)`, the sheet instance's for
//!    `(power local)`. A hidden power input on any other symbol joins the global net its pin's name gives. A power
//!    symbol's other pins (`PWR_FLAG`'s output) name nothing.
//! 5. On a sheet instance, the local names (local labels, local power, hierarchical labels) of one text are one net,
//!    and that net joins every global name (global label, global power, hidden power input) of the text on the same
//!    instance. A global name joins every one of its text on every sheet; a hierarchical label joins its parent's
//!    sheet pin of its name.
//! 6. A net's name is its best driver's: global label, then global power (a power symbol's before another symbol's
//!    hidden pin), local power, local label, hierarchical label, sheet pin; among equals the one nearest the root, then
//!    the smallest name. A net with none is named by its pins (`auto_name`): any pin but a power symbol's or one off
//!    the board, a `#` reference's included; `unconnected-(…)` when the net has one pin, or a no-connect flag.
//! 7. A pin of the shared unit 0 is drawn by each unit placed, and each copy connects on its own.
//!
//! **Closed lists.** A sheet item on no list below is `sch.unmapped` and is not read; so are buses, a library symbol
//! that `extends` another or draws one pin number at two points of a unit, a symbol turned other than by a right
//! angle, and a De Morgan body style, each a fact on every symbol it would draw. A fact on a sheet item names its sheet
//! file, item and line; one on a sheet file names that.

use crate::dec::Angle;
use crate::files::{sheet_file_of, sheet_name_of, under_project, KicadProject, ProjectFile};
use crate::sexp::{self, Sexp};
use pcbc_model::symbol::unit_letter;
use pcbc_model::{Fact, Place, PowerScope, SymbolPin, SymbolUnit};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

/// A point on the sheet in nm, on KiCad's 100 nm unit.
pub type Pt = (i64, i64);

/// The sheet file versions a known-answer test here was read from: KiCad 6, 7, 9 and 10.
pub const KNOWN_VERSIONS: &[u32] = &[20211123, 20230121, 20250114, 20260306];

/// KiCad's mandatory fields, whose text it trims of spaces at both ends (measured on Value, Footprint, Datasheet and
/// Description; a user field such as `MPN` is kept as written).
const MANDATORY: &[&str] = &["Value", "Footprint", "Datasheet", "Description"];

/// The first file version in which a field written `~` is the text `~`: before it, KiCad reads `~` as an empty field
/// (measured: cleared in 20230121 and 20250114 sheets, kept in a 20260306 one).
const TILDE_KEPT: u32 = 20260306;

/// Top-level sheet items that make no connection and name nothing: read past.
const IGNORED: &[&str] = &[
    "version",
    "generator",
    "generator_version",
    "uuid",
    "paper",
    "title_block",
    "lib_symbols",
    "sheet_instances",
    "symbol_instances",
    "embedded_fonts",
    "embedded_files",
    "text",
    "text_box",
    "polyline",
    "rectangle",
    "circle",
    "arc",
    "bezier",
    "image",
    "table",
    "rule_area",
    "group",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Schematic {
    /// The root sheet's file version.
    pub version: u32,
    /// Every sheet instance, depth first from the root.
    pub instances: Vec<SheetInstance>,
    /// The parts by reference: every placed symbol with a pin and a reference that is not a power symbol's or a
    /// flag's (`#…`), its units merged.
    pub parts: BTreeMap<String, SchPart>,
    /// Placed symbols with no pin (mounting holes, fiducials, logos), by reference.
    pub mechanical: Vec<SchMechanical>,
    /// Every net holding a part's pin, by name.
    pub nets: Vec<SchNet>,
    pub facts: Vec<Fact>,
}

/// One instance of a sheet file: its path by sheet uuids (`/<root>/<sheet>…`) and by sheet names (`/`, `/Power/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetInstance {
    pub uuid_path: String,
    pub name_path: String,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SchPart {
    pub reference: String,
    /// The instance's uuid path and the symbol's uuid, of its first unit.
    pub uuid_path: String,
    pub lib_id: String,
    /// The Value and Footprint fields.
    pub value: String,
    pub footprint: String,
    /// Every other field of the symbol (`MPN`, `LCSC`, `Datasheet`, …): name → text. Each field is read as KiCad reads
    /// it: a mandatory field (Value, Footprint, Datasheet, Description) trimmed of spaces at its ends, and in a file
    /// older than KiCad 10's format a field written `~` empty.
    pub fields: BTreeMap<String, String>,
    pub dnp: bool,
    pub in_bom: bool,
    pub on_board: bool,
    /// The units placed, ascending.
    pub units: Vec<u32>,
    /// The pins of every unit placed, in unit order. A pin of the shared unit 0 is drawn by each unit, and each copy
    /// is a pin here on its own net, as KiCad's netlist lists it.
    pub pins: Vec<SchPin>,
    pub loc: Place,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SchPin {
    pub number: String,
    /// As the library writes it (`~` and empty kept).
    pub name: String,
    /// The alternate function the placed symbol chose, when it chose one.
    pub function: Option<String>,
    /// The electrical type: the chosen function's, else the library pin's.
    pub etype: String,
    pub unit: u32,
    pub at_nm: Pt,
    pub hidden: bool,
    /// A no-connect flag stands on the pin's end.
    pub no_connect: bool,
    /// The name of its net.
    pub net: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SchMechanical {
    pub reference: String,
    pub uuid_path: String,
    pub footprint: String,
    pub in_bom: bool,
    pub on_board: bool,
    pub loc: Place,
}

/// What names a net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NetBy {
    GlobalLabel,
    GlobalPower,
    LocalPower,
    LocalLabel,
    HierLabel,
    SheetPin,
    /// KiCad's own `Net-(…)` name, from a pin.
    Auto,
    /// KiCad's `unconnected-(…)`: one pin alone, or a net a no-connect flag stands on.
    Unconnected,
}

impl NetBy {
    /// KiCad's driver priority: higher names the net.
    fn priority(self) -> u8 {
        match self {
            NetBy::GlobalLabel => 7,
            NetBy::GlobalPower => 6,
            NetBy::LocalPower => 5,
            NetBy::LocalLabel => 4,
            NetBy::HierLabel => 3,
            NetBy::SheetPin => 2,
            NetBy::Auto | NetBy::Unconnected => 1,
        }
    }
}

/// A name a label, power symbol or sheet pin gives its net.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driver {
    pub name: String,
    pub by: NetBy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SchNet {
    pub name: String,
    pub by: NetBy,
    /// `(reference, pin number)`, parts' pins only.
    pub pins: BTreeSet<(String, String)>,
    /// Every name its labels, power symbols and sheet pins give it, the best first; empty for a net named by a pin.
    pub drivers: Vec<Driver>,
    /// A no-connect flag stands on the net: on a pin's end or a wire's end.
    pub no_connect: bool,
}

impl Schematic {
    pub fn net(&self, name: &str) -> Option<&SchNet> {
        self.nets.iter().find(|n| n.name == name)
    }

    /// The name of the net a part's pin is on.
    pub fn net_of(&self, reference: &str, number: &str) -> Option<&str> {
        self.parts.get(reference)?.pins.iter().find(|p| p.number == number).map(|p| p.net.as_str())
    }
}

/// A library offset (library frame, y up) placed on the sheet (y down): turned counter-clockwise by `rot` quarter
/// turns, y flipped, then mirrored, as KiCad places a symbol's pins.
pub fn place_offset(offset: Pt, quarter_turns: u8, mirror: Mirror) -> Pt {
    let (mut x, mut y) = offset;
    for _ in 0..quarter_turns % 4 {
        (x, y) = (-y, x);
    }
    let (x, y) = (x, -y);
    match mirror {
        Mirror::None => (x, y),
        Mirror::X => (x, -y),
        Mirror::Y => (-x, y),
    }
}

/// A placed symbol's `(mirror …)`: `x` flips the sheet's y, `y` its x.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mirror {
    None,
    X,
    Y,
}

/// A pin's name as KiCad shows it: `~` is no name.
fn shown(name: &str) -> &str {
    if name == "~" {
        ""
    } else {
        name
    }
}

/// The pin's name is on another pin its unit draws (`-PadN` then follows it in KiCad's names).
pub(crate) fn repeated_name(unit_pins: &[SymbolPin], pin: &SymbolPin) -> bool {
    !shown(&pin.name).is_empty() && unit_pins.iter().any(|o| o.number != pin.number && shown(&o.name) == shown(&pin.name))
}

/// KiCad's own name for a net no label names (rule 6): `Net-(REF-NAME)`, or `unconnected-(REF-NAME-PadN)` for a lone
/// or no-connect pin. The reference carries the unit's letter on a symbol of several units. A pin named empty, `~` or
/// its own number is written `PadN`; a name the unit repeats on another pin, or an unconnected pin's, is followed by
/// `-PadN`. A `/` is written `{slash}`.
pub fn auto_name(reference: &str, unit: Option<u32>, name: &str, number: &str, repeated: bool, unconnected: bool) -> String {
    let head = if unconnected { "unconnected-(" } else { "Net-(" };
    let reference = match unit {
        Some(u) => format!("{reference}{}", unit_letter(u)),
        None => reference.to_string(),
    };
    let shown = shown(name);
    let esc = |s: &str| s.replace('/', "{slash}");
    if shown.is_empty() || shown == number {
        format!("{head}{reference}-Pad{})", esc(number))
    } else if unconnected || repeated {
        format!("{head}{reference}-{}-Pad{})", esc(shown), esc(number))
    } else {
        format!("{head}{reference}-{})", esc(shown))
    }
}

/// The schematic of a project: its root sheet and every sheet instance under it. Every finding is a fact in the
/// result; the one `Err` is a root sheet that is not a `kicad_sch` at all (`kicad.malformed`).
pub fn read(project: &KicadProject) -> Result<Schematic, Box<Fact>> {
    let root = SheetFile::parse(&project.sch)?;
    let (version, root_uuid, symbol_instances) = (root.version, root.uuid.clone(), root_symbol_instances(&root.tree));
    let mut r = Reader { project, files: HashMap::new(), seen: HashSet::new(), stack: Vec::new(), g: Graph::default(), facts: Vec::new(), symbol_instances };
    r.files.insert(project.sch.name.clone(), Some(std::rc::Rc::new(root)));
    let mut instances = Vec::new();
    r.instance(&project.sch.name.clone(), &format!("/{root_uuid}"), "/", 0, &root_uuid, &mut instances);
    let Reader { mut g, mut facts, .. } = r;
    let (nets, net_of_pin) = g.nets();
    let (parts, mechanical) = parts(&g, &net_of_pin, &mut facts);
    Ok(Schematic { version, instances, parts, mechanical, nets, facts })
}

/// One sheet file, parsed once however many instances draw it.
struct SheetFile {
    name: String,
    tree: Sexp,
    /// The line each top-level list starts on, in the order `tree` holds them.
    lines: Vec<u32>,
    version: u32,
    uuid: String,
    /// The `lib_symbols` cache by name; an entry that is not read is the reason, `sch.unmapped` on each symbol it
    /// draws.
    lib: HashMap<String, Result<LibEntry, String>>,
}

struct LibEntry {
    units: Vec<SymbolUnit>,
    power: Option<PowerScope>,
    /// A sub-symbol of body style 2 draws pins.
    de_morgan: bool,
}

fn malformed(file: &str, what: String) -> Fact {
    Fact::error("kicad.malformed", format!("{file}: {what}")).items([file.to_string()])
}

impl SheetFile {
    fn parse(f: &ProjectFile) -> Result<SheetFile, Box<Fact>> {
        let text = std::str::from_utf8(&f.bytes).map_err(|e| Box::new(malformed(&f.name, format!("not UTF-8 ({e}): it is not read"))))?;
        let (tree, lines) =
            sexp::parse_lined(text).map_err(|e| Box::new(malformed(&f.name, format!("not an S-expression ({e}): it is not read"))))?;
        if tree.head() != Some("kicad_sch") {
            return Err(Box::new(malformed(&f.name, "not a kicad_sch: it is not read".into())));
        }
        let version = tree.child("version").and_then(|v| v.arg(0)).and_then(|v| v.parse().ok()).unwrap_or(0);
        let uuid = tree.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string();
        let mut lib = HashMap::new();
        for s in tree.child("lib_symbols").into_iter().flat_map(|l| l.children("symbol")) {
            let key = s.arg(0).unwrap_or_default().to_string();
            let entry = if s.child("extends").is_some() {
                Err(format!("the library symbol {key} extends another, whose drawing the sheet does not hold"))
            } else {
                match pins_once(crate::symbol::symbol_units(s)) {
                    Ok(units) => {
                        let de_morgan = s.children("symbol").any(|sub| sub.arg(0).is_some_and(|n| n.ends_with("_2")) && sub.child("pin").is_some());
                        Ok(LibEntry { units, power: crate::symbol::power_scope(s), de_morgan })
                    }
                    Err((unit, number)) => Err(format!(
                        "the library symbol {key} draws pin {number} at two points of unit {unit}, and KiCad's netlist keys a pin by (reference, number)"
                    )),
                }
            };
            lib.insert(key, entry);
        }
        Ok(SheetFile { name: f.name.clone(), tree, lines, version, uuid, lib })
    }

    /// The items of the sheet, each with the line it starts on.
    fn items(&self) -> impl Iterator<Item = (u32, &Sexp)> {
        self.tree.items().iter().filter(|c| matches!(c, Sexp::List(_))).zip(self.lines.iter()).map(|(c, l)| (*l, c))
    }

    fn place(&self, line: u32, item: String, node: &Sexp) -> Place {
        let at = node.child("at").and_then(|a| Some((a.items().get(1)?.number()?, a.items().get(2)?.number()?)));
        Place {
            file: self.name.clone(),
            item,
            uuid: node.child("uuid").and_then(|u| u.arg(0)).map(str::to_string),
            layer: None,
            at_mm: at,
            line: Some(line as usize),
        }
    }
}

/// Each unit's pins with each number once: a number drawn twice at one point is one pin; drawn at two points, the
/// unit and number are the `Err`.
fn pins_once(mut units: Vec<SymbolUnit>) -> Result<Vec<SymbolUnit>, (u32, String)> {
    for u in &mut units {
        let mut kept: Vec<SymbolPin> = Vec::with_capacity(u.pins.len());
        for p in std::mem::take(&mut u.pins) {
            match kept.iter().find(|q| q.number == p.number) {
                None => kept.push(p),
                Some(q) if (lib_nm(q.at.0), lib_nm(q.at.1)) == (lib_nm(p.at.0), lib_nm(p.at.1)) => {}
                Some(_) => return Err((u.unit, p.number)),
            }
        }
        u.pins = kept;
    }
    Ok(units)
}

/// KiCad 6's `(symbol_instances (path "/<sheet uuids>/<symbol uuid>" (reference) (unit)))` on the root sheet.
fn root_symbol_instances(root: &Sexp) -> HashMap<String, (String, u32)> {
    root.child("symbol_instances")
        .into_iter()
        .flat_map(|s| s.children("path"))
        .filter_map(|p| {
            let reference = p.child("reference")?.arg(0)?.to_string();
            let unit = p.child("unit").and_then(|u| u.arg(0)).and_then(|u| u.parse().ok()).unwrap_or(1);
            Some((p.arg(0)?.to_string(), (reference, unit)))
        })
        .collect()
}

/// A sheet position in nm on KiCad's 100 nm unit, as eeschema loads it: the written millimetres read as a double,
/// scaled to the unit and rounded half away from zero.
fn sheet_nm(v: &Sexp) -> Option<i64> {
    Some(crate::sheet::iu(v.number()?) * 100)
}

fn point(node: &Sexp, i: usize) -> Option<Pt> {
    Some((sheet_nm(node.items().get(i)?)?, sheet_nm(node.items().get(i + 1)?)?))
}

fn at_of(node: &Sexp) -> Option<Pt> {
    point(node.child("at")?, 1)
}

/// A library pin's end in nm, on KiCad's unit.
fn lib_nm(v: f64) -> i64 {
    crate::sheet::iu(v) * 100
}

/// A candidate name for a net.
#[derive(Clone, Debug)]
struct Cand {
    by: NetBy,
    /// A power symbol's pin beats another symbol's hidden power pin.
    power_symbol: bool,
    depth: usize,
    name: String,
}

impl Cand {
    /// Better is greater.
    fn key(&self) -> (u8, bool, std::cmp::Reverse<usize>, std::cmp::Reverse<&str>) {
        (self.by.priority(), self.power_symbol, std::cmp::Reverse(self.depth), std::cmp::Reverse(self.name.as_str()))
    }
}

/// One placed symbol's pin, as the graph holds it.
struct PinRec {
    node: usize,
    reference: String,
    /// The unit, when the symbol has several (its letter goes in KiCad's names).
    shown_unit: Option<u32>,
    pin: SchPin,
    /// The library pin's name is on another pin the unit draws.
    repeated: bool,
    /// May name a net (rule 6): not a power symbol's, not off the board.
    names: bool,
    /// A part's pin: its reference is not `#…`, and not unannotated.
    part: bool,
}

/// One placed symbol.
struct Placed {
    reference: String,
    lib_id: String,
    unit: u32,
    uuid_path: String,
    value: String,
    footprint: String,
    fields: BTreeMap<String, String>,
    dnp: bool,
    in_bom: bool,
    on_board: bool,
    /// Indices into `Graph::pins`.
    pins: std::ops::Range<usize>,
    pinless: bool,
    loc: Place,
}

#[derive(Default)]
struct Graph {
    parent: Vec<usize>,
    cands: Vec<(usize, Cand)>,
    globals: HashMap<String, usize>,
    /// The no-connect flags' nodes.
    flags: Vec<usize>,
    pins: Vec<PinRec>,
    placed: Vec<Placed>,
}

impl Graph {
    fn node(&mut self) -> usize {
        self.parent.push(self.parent.len());
        self.parent.len() - 1
    }

    fn find(&mut self, mut a: usize) -> usize {
        while self.parent[a] != a {
            self.parent[a] = self.parent[self.parent[a]];
            a = self.parent[a];
        }
        a
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[a.max(b)] = a.min(b);
        }
    }

    fn global(&mut self, name: &str, node: usize) {
        match self.globals.get(name) {
            Some(&g) => self.join(g, node),
            None => {
                self.globals.insert(name.to_string(), node);
            }
        }
    }

    fn name(&mut self, node: usize, by: NetBy, depth: usize, name: String, power_symbol: bool) {
        self.cands.push((node, Cand { by, power_symbol, depth, name }));
    }

    /// The nets holding a part's pin, by name, and each pin's net (by index into `pins`).
    fn nets(&mut self) -> (Vec<SchNet>, Vec<String>) {
        let roots: Vec<usize> = (0..self.pins.len()).map(|i| self.find(self.pins[i].node)).collect();
        let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, r) in roots.iter().enumerate() {
            by_root.entry(*r).or_default().push(i);
        }
        let mut cands: HashMap<usize, Vec<Cand>> = HashMap::new();
        for (node, c) in std::mem::take(&mut self.cands) {
            let r = self.find(node);
            cands.entry(r).or_default().push(c);
        }
        let flagged: HashSet<usize> = (0..self.flags.len()).map(|i| self.find(self.flags[i])).collect();
        let mut names: HashMap<usize, (String, NetBy, Vec<Driver>)> = HashMap::new();
        for (root, pins) in &by_root {
            let mut cs = cands.remove(root).unwrap_or_default();
            cs.sort_by(|a, b| b.key().cmp(&a.key()));
            let mut drivers: Vec<Driver> = Vec::new();
            for c in &cs {
                if !drivers.iter().any(|d| d.name == c.name) {
                    drivers.push(Driver { name: c.name.clone(), by: c.by });
                }
            }
            let named = match drivers.first() {
                Some(d) => (d.name.clone(), d.by, drivers.clone()),
                None => {
                    let (name, by) = self.pin_name(pins, flagged.contains(root));
                    (name, by, Vec::new())
                }
            };
            names.insert(*root, named);
        }
        let mut nets: BTreeMap<String, SchNet> = BTreeMap::new();
        for (root, pins) in &by_root {
            let (name, by, drivers) = &names[root];
            let part_pins: BTreeSet<(String, String)> =
                pins.iter().map(|&i| &self.pins[i]).filter(|p| p.part).map(|p| (p.reference.clone(), p.pin.number.clone())).collect();
            if part_pins.is_empty() {
                continue;
            }
            let net = nets
                .entry(name.clone())
                .or_insert_with(|| SchNet { name: name.clone(), by: *by, pins: BTreeSet::new(), drivers: drivers.clone(), no_connect: false });
            net.pins.extend(part_pins);
            net.no_connect |= flagged.contains(root);
        }
        let of_pin = roots.iter().map(|r| names[r].0.clone()).collect();
        (nets.into_values().collect(), of_pin)
    }

    /// The name KiCad makes for a net no label names: each pin that may name a net proposes `auto_name`; a name
    /// without `-Pad` wins, then the smallest. A net of one pin, every symbol's counted, or one a no-connect flag
    /// stands on is unconnected. A net whose pins all belong to power symbols (`PWR_FLAG` among them) or parts off
    /// the board (no netlist holds it) is named by the same rule over its parts' pins.
    fn pin_name(&self, pins: &[usize], flagged: bool) -> (String, NetBy) {
        let unconnected = flagged || pins.len() == 1;
        let pool: Vec<&PinRec> = {
            let naming: Vec<&PinRec> = pins.iter().map(|&i| &self.pins[i]).filter(|p| p.names).collect();
            if naming.is_empty() {
                pins.iter().map(|&i| &self.pins[i]).filter(|p| p.part).collect()
            } else {
                naming
            }
        };
        let best = pool
            .iter()
            .map(|p| auto_name(&p.reference, p.shown_unit, &p.pin.name, &p.pin.number, p.repeated, unconnected))
            .min_by(|a, b| (a.contains("-Pad"), a).cmp(&(b.contains("-Pad"), b)));
        let by = if unconnected { NetBy::Unconnected } else { NetBy::Auto };
        (best.unwrap_or_default(), by)
    }
}

struct Reader<'p> {
    project: &'p KicadProject,
    /// Each sheet file parsed, by name; None when it could not be (its fact is given once).
    files: HashMap<String, Option<std::rc::Rc<SheetFile>>>,
    /// The files whose own facts (items, library) were already given: an instance after the first adds none.
    seen: HashSet<String>,
    /// The files of the instances above this one: a sheet inside itself is not read again.
    stack: Vec<String>,
    g: Graph,
    facts: Vec<Fact>,
    symbol_instances: HashMap<String, (String, u32)>,
}

/// A sheet symbol of an instance: its pins' nodes by name, and the instance it draws.
struct SubSheet {
    pins: Vec<(String, usize)>,
    file: String,
    uuid_path: String,
    name_path: String,
}

/// A wire, for the mid-wire rule.
struct Wires {
    /// By y: (x0, x1, node), x0 < x1.
    horizontal: HashMap<i64, Vec<(i64, i64, usize)>>,
    /// By x: (y0, y1, node).
    vertical: HashMap<i64, Vec<(i64, i64, usize)>>,
    diagonal: Vec<(Pt, Pt, usize)>,
}

impl Wires {
    fn new() -> Wires {
        Wires { horizontal: HashMap::new(), vertical: HashMap::new(), diagonal: Vec::new() }
    }

    fn add(&mut self, a: Pt, b: Pt, node: usize) {
        if a.1 == b.1 {
            self.horizontal.entry(a.1).or_default().push((a.0.min(b.0), a.0.max(b.0), node));
        } else if a.0 == b.0 {
            self.vertical.entry(a.0).or_default().push((a.1.min(b.1), a.1.max(b.1), node));
        } else {
            self.diagonal.push((a, b, node));
        }
    }

    /// The wires whose interior (ends excluded) holds `p`.
    fn through(&self, p: Pt) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        out.extend(self.horizontal.get(&p.1).into_iter().flatten().filter(|(x0, x1, _)| *x0 < p.0 && p.0 < *x1).map(|w| w.2));
        out.extend(self.vertical.get(&p.0).into_iter().flatten().filter(|(y0, y1, _)| *y0 < p.1 && p.1 < *y1).map(|w| w.2));
        for (a, b, n) in &self.diagonal {
            let (dx, dy) = (i128::from(b.0 - a.0), i128::from(b.1 - a.1));
            let (px, py) = (i128::from(p.0 - a.0), i128::from(p.1 - a.1));
            let t = dx * px + dy * py;
            if dx * py == dy * px && t > 0 && t < dx * dx + dy * dy {
                out.push(*n);
            }
        }
        out
    }
}

fn yes(node: &Sexp, head: &str, default: bool) -> bool {
    match node.child(head) {
        Some(c) => c.arg(0).is_none_or(|a| a == "yes"),
        None => default,
    }
}

fn property<'a>(node: &'a Sexp, name: &str) -> Option<&'a str> {
    node.children("property").find(|p| p.arg(0) == Some(name)).and_then(|p| p.arg(1))
}

impl Reader<'_> {
    fn file(&mut self, name: &str) -> Option<std::rc::Rc<SheetFile>> {
        if let Some(f) = self.files.get(name) {
            return f.clone();
        }
        let parsed = match self.project.sheet(name) {
            None => {
                self.facts.push(
                    Fact::error("project.sheet_missing", format!("the sheet {name} is drawn but is not among the project's files: it is not read")).items([name.to_string()]),
                );
                None
            }
            Some(f) => match SheetFile::parse(f) {
                Ok(s) => Some(std::rc::Rc::new(s)),
                Err(fact) => {
                    self.facts.push(*fact);
                    None
                }
            },
        };
        self.files.insert(name.to_string(), parsed.clone());
        parsed
    }

    /// One sheet instance: its items joined, its sub-sheets read. Returns its hierarchical labels by name.
    fn instance(&mut self, file: &str, uuid_path: &str, name_path: &str, depth: usize, root_uuid: &str, out: &mut Vec<SheetInstance>) -> HashMap<String, usize> {
        let mut hier: HashMap<String, usize> = HashMap::new();
        let Some(sheet) = self.file(file) else { return hier };
        out.push(SheetInstance { uuid_path: uuid_path.into(), name_path: name_path.into(), file: file.into() });
        let first = self.seen.insert(file.to_string());
        if first && !KNOWN_VERSIONS.contains(&sheet.version) {
            self.facts.push(
                Fact::warning(
                    "sch.version",
                    format!("{file}: version {} has no reader known-answer test (known: {KNOWN_VERSIONS:?}); the closed item lists still say what was not read", sheet.version),
                )
                .items([file.to_string()]),
            );
        }
        self.stack.push(file.to_string());
        let mut points: Vec<(Pt, usize)> = Vec::new();
        let mut joiners: Vec<(Pt, usize)> = Vec::new();
        let mut wires = Wires::new();
        let mut no_connects: HashSet<Pt> = HashSet::new();
        let mut scope = Scope::default();
        let first_pin = self.g.pins.len();
        let mut subs: Vec<SubSheet> = Vec::new();
        let unmapped = |what: String, line: u32, item: &str, node: &Sexp| {
            Fact::error("sch.unmapped", format!("{file}: {what}: it is not read")).place(sheet.place(line, item.to_string(), node))
        };
        let malformed_item = |what: String, line: u32, item: &str, node: &Sexp| {
            Fact::error("kicad.malformed", format!("{file}: {what}: it is not read")).place(sheet.place(line, item.to_string(), node))
        };
        let mut object_facts: Vec<Fact> = Vec::new();
        for (line, node) in sheet.items() {
            let Some(head) = node.head() else { continue };
            match head {
                "wire" => {
                    let pts: Vec<Pt> = node.child("pts").into_iter().flat_map(|p| p.children("xy")).filter_map(|xy| point(xy, 1)).collect();
                    let [a, b] = pts[..] else {
                        object_facts.push(malformed_item(format!("a wire of {} points, not 2", pts.len()), line, head, node));
                        continue;
                    };
                    let n = self.g.node();
                    wires.add(a, b, n);
                    points.push((a, n));
                    points.push((b, n));
                }
                "junction" | "no_connect" => {
                    let Some(p) = at_of(node) else {
                        object_facts.push(malformed_item(format!("a {head} with no position"), line, head, node));
                        continue;
                    };
                    let n = self.g.node();
                    points.push((p, n));
                    if head == "no_connect" {
                        no_connects.insert(p);
                        self.g.flags.push(n);
                    } else {
                        joiners.push((p, n));
                    }
                }
                "label" | "global_label" | "hierarchical_label" | "directive_label" | "netclass_flag" => {
                    let Some(p) = at_of(node) else {
                        object_facts.push(malformed_item(format!("a {head} with no position"), line, head, node));
                        continue;
                    };
                    let n = self.g.node();
                    points.push((p, n));
                    joiners.push((p, n));
                    let text = node.arg(0).unwrap_or_default().to_string();
                    match head {
                        "label" => {
                            self.g.name(n, NetBy::LocalLabel, depth, format!("{name_path}{text}"), false);
                            scope.local(&mut self.g, &text, n);
                        }
                        "global_label" => {
                            self.g.name(n, NetBy::GlobalLabel, 0, text.clone(), false);
                            scope.global(&mut self.g, &text, n);
                        }
                        "hierarchical_label" => {
                            self.g.name(n, NetBy::HierLabel, depth, format!("{name_path}{text}"), false);
                            scope.local(&mut self.g, &text, n);
                            hier.entry(text).or_insert(n);
                        }
                        _ => {}
                    }
                }
                "symbol" => {
                    if let Err(f) = self.symbol(&sheet, line, node, uuid_path, name_path, depth, root_uuid, &mut points, &mut scope) {
                        object_facts.push(*f);
                    }
                }
                "sheet" => {
                    let uuid = node.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string();
                    let (Some(name), Some(written)) = (sheet_name_of(node), sheet_file_of(node)) else {
                        object_facts.push(malformed_item("a sheet that names no sheet or file".into(), line, head, node));
                        continue;
                    };
                    let mut pins = Vec::new();
                    for p in node.children("pin") {
                        let (Some(pin_name), Some(at)) = (p.arg(0), at_of(p)) else {
                            object_facts.push(malformed_item(format!("a pin of the sheet {name} with no name or no position"), line, head, node));
                            continue;
                        };
                        let n = self.g.node();
                        points.push((at, n));
                        joiners.push((at, n));
                        self.g.name(n, NetBy::SheetPin, depth + 1, format!("{name_path}{name}/{pin_name}"), false);
                        pins.push((pin_name.to_string(), n));
                    }
                    match under_project(file, written) {
                        Some(file) => subs.push(SubSheet { pins, file, uuid_path: format!("{uuid_path}/{uuid}"), name_path: format!("{name_path}{name}/") }),
                        None => self.facts.push(
                            Fact::error("project.outside", format!("{file} names the sheet {written:?}, outside the project's directory: it is not read"))
                                .items([written.to_string()]),
                        ),
                    }
                }
                "bus" | "bus_entry" | "bus_alias" => object_facts.push(unmapped(format!("a {head} (buses are not read)"), line, head, node)),
                h if IGNORED.contains(&h) => {}
                h => object_facts.push(unmapped(format!("the item ({h} …) is on no list the reader maps"), line, h, node)),
            }
        }
        if first {
            self.facts.extend(object_facts);
        }
        for sub in subs {
            if self.stack.contains(&sub.file) {
                if first {
                    self.facts.push(
                        Fact::error("sch.unmapped", format!("{file} draws the sheet {}, which holds it: the sheet inside itself is not read", sub.file))
                            .items([sub.file.clone()]),
                    );
                }
                continue;
            }
            let labels = self.instance(&sub.file, &sub.uuid_path, &sub.name_path, depth + 1, root_uuid, out);
            for (name, n) in sub.pins {
                if let Some(&h) = labels.get(&name) {
                    self.g.join(h, n);
                }
            }
        }
        // Rule 1: equal points join.
        let mut at: HashMap<Pt, usize> = HashMap::new();
        for (p, n) in &points {
            match at.get(p) {
                Some(&o) => self.g.join(o, *n),
                None => {
                    at.insert(*p, *n);
                }
            }
        }
        // Rule 2: a label, junction or sheet pin on a wire's interior joins it.
        for (p, n) in &joiners {
            for w in wires.through(*p) {
                self.g.join(w, *n);
            }
        }
        // Rule 5: the instance's local names meet its global names.
        scope.meet(&mut self.g);
        for rec in &mut self.g.pins[first_pin..] {
            if no_connects.contains(&rec.pin.at_nm) {
                rec.pin.no_connect = true;
            }
        }
        self.stack.pop();
        hier
    }

    /// One placed symbol of an instance: its pins on the graph, its power nets, its record.
    #[allow(clippy::too_many_arguments)]
    fn symbol(
        &mut self,
        sheet: &SheetFile,
        line: u32,
        node: &Sexp,
        uuid_path: &str,
        name_path: &str,
        depth: usize,
        root_uuid: &str,
        points: &mut Vec<(Pt, usize)>,
        scope: &mut Scope,
    ) -> Result<(), Box<Fact>> {
        let file = sheet.name.as_str();
        let lib_id = node.child("lib_id").and_then(|l| l.arg(0)).unwrap_or_default().to_string();
        let key = node.child("lib_name").and_then(|l| l.arg(0)).map(str::to_string).unwrap_or_else(|| lib_id.clone());
        let uuid = node.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string();
        let mut reference = property(node, "Reference").map(str::to_string);
        let mut unit: u32 = node.child("unit").and_then(|u| u.arg(0)).and_then(|u| u.parse().ok()).unwrap_or(1);
        let instance = node
            .child("instances")
            .into_iter()
            .flat_map(|i| i.children("project"))
            .flat_map(|p| p.children("path"))
            .find(|p| p.arg(0) == Some(uuid_path));
        let legacy_key = format!("{}/{uuid}", uuid_path.strip_prefix(&format!("/{root_uuid}")).unwrap_or(uuid_path));
        if let Some(p) = instance {
            if let Some(r) = p.child("reference").and_then(|r| r.arg(0)) {
                reference = Some(r.to_string());
            }
            if let Some(u) = p.child("unit").and_then(|u| u.arg(0)).and_then(|u| u.parse().ok()) {
                unit = u;
            }
        } else if let Some((r, u)) = self.symbol_instances.get(&legacy_key) {
            reference = Some(r.clone());
            unit = *u;
        }
        let Some(reference) = reference else {
            return Err(Box::new(
                Fact::error("kicad.malformed", format!("{file}: a symbol of {lib_id} with no reference: it is not read"))
                    .place(sheet.place(line, "symbol".into(), node)),
            ));
        };
        let loc = sheet.place(line, format!("Symbol {reference}"), node);
        let refuse = |code: &str, what: String| Box::new(Fact::error(code, format!("{file}: {reference}: {what}: it is not read")).place(loc.clone()));
        let entry = match sheet.lib.get(&key) {
            Some(Ok(e)) => e,
            Some(Err(reason)) => return Err(refuse("sch.unmapped", reason.clone())),
            None => return Err(refuse("sch.no_symbol", format!("the sheet's lib_symbols holds no {key}"))),
        };
        let rot = match node.child("at").and_then(|a| a.items().get(3)) {
            None => Angle::ZERO,
            Some(r) => r.dec().map(Angle::new).map_err(|e| refuse("kicad.malformed", format!("its angle {r} ({e})")))?,
        };
        let Some(turns) = rot.quarter() else { return Err(refuse("sch.unmapped", format!("turned {rot}°, not by a right angle"))) };
        let mirror = match node.child("mirror").and_then(|m| m.arg(0)) {
            None => Mirror::None,
            Some("x") => Mirror::X,
            Some("y") => Mirror::Y,
            Some(m) => return Err(refuse("kicad.malformed", format!("mirrored {m:?}, which KiCad does not write"))),
        };
        let style: u32 = node.child("body_style").or_else(|| node.child("convert")).and_then(|s| s.arg(0)).and_then(|s| s.parse().ok()).unwrap_or(1);
        if style != 1 && entry.de_morgan {
            return Err(refuse("sch.unmapped", format!("drawn in body style {style} (De Morgan)")));
        }
        let Some(origin) = at_of(node) else { return Err(refuse("kicad.malformed", "no position".into())) };
        let several = entry.units.len() > 1;
        let unit_pins: &[SymbolPin] = match entry.units.iter().find(|u| u.unit == unit) {
            Some(u) => &u.pins,
            None if entry.units.iter().all(|u| u.pins.is_empty()) => &[],
            None => return Err(refuse("kicad.malformed", format!("unit {unit}, which {key} does not have"))),
        };
        let chosen: HashMap<&str, &str> = node
            .children("pin")
            .filter_map(|p| Some((p.arg(0)?, p.child("alternate")?.arg(0)?)))
            .collect();
        let field = |name: &str, text: &str| -> String {
            let text = if MANDATORY.contains(&name) { text.trim() } else { text };
            if text == "~" && sheet.version < TILDE_KEPT { String::new() } else { text.to_string() }
        };
        let value = field("Value", property(node, "Value").unwrap_or_default());
        let on_board = yes(node, "on_board", true);
        let first = self.g.pins.len();
        for lp in unit_pins {
            let d = place_offset((lib_nm(lp.at.0), lib_nm(lp.at.1)), turns, mirror);
            let at = (origin.0 + d.0, origin.1 + d.1);
            let function = chosen.get(lp.number.as_str()).map(|f| f.to_string());
            let etype = function
                .as_deref()
                .and_then(|f| lp.alternates.iter().find(|a| a.name == f))
                .map_or_else(|| lp.etype.clone(), |a| a.etype.clone());
            let n = self.g.node();
            // Rule 2: a no_connect pin joins nothing.
            if etype != "no_connect" {
                points.push((at, n));
            }
            let power_in = lp.etype == "power_in";
            match (entry.power, power_in, lp.hidden) {
                (Some(PowerScope::Global), true, _) => {
                    self.g.name(n, NetBy::GlobalPower, 0, value.clone(), true);
                    scope.global(&mut self.g, &value, n);
                }
                (Some(PowerScope::Local), true, _) => {
                    self.g.name(n, NetBy::LocalPower, depth, format!("{name_path}{value}"), true);
                    scope.local(&mut self.g, &value, n);
                }
                (None, true, true) => {
                    self.g.name(n, NetBy::GlobalPower, 0, lp.name.clone(), false);
                    scope.global(&mut self.g, &lp.name, n);
                }
                _ => {}
            }
            let repeated = repeated_name(unit_pins, lp);
            self.g.pins.push(PinRec {
                node: n,
                reference: reference.clone(),
                shown_unit: several.then_some(unit),
                pin: SchPin {
                    number: lp.number.clone(),
                    name: lp.name.clone(),
                    function,
                    etype,
                    unit,
                    at_nm: at,
                    hidden: lp.hidden,
                    no_connect: false,
                    net: String::new(),
                },
                repeated,
                names: entry.power.is_none() && on_board,
                part: is_part(&reference),
            });
        }
        let fields = node
            .children("property")
            .filter_map(|p| Some((p.arg(0)?, p.arg(1).unwrap_or_default())))
            .filter(|(n, _)| !matches!(*n, "Reference" | "Value" | "Footprint"))
            .map(|(n, v)| (n.to_string(), field(n, v)))
            .collect();
        self.g.placed.push(Placed {
            reference,
            lib_id,
            unit,
            uuid_path: format!("{uuid_path}/{uuid}"),
            value,
            footprint: field("Footprint", property(node, "Footprint").unwrap_or_default()),
            fields,
            dnp: yes(node, "dnp", false),
            in_bom: yes(node, "in_bom", true),
            on_board,
            pins: first..self.g.pins.len(),
            pinless: entry.units.iter().all(|u| u.pins.is_empty()),
            loc,
        });
        Ok(())
    }
}

/// The names on one sheet instance (rule 5): its local names (local labels, local power, hierarchical labels), one net
/// per text, and its global names (global labels, global power, hidden power inputs), which also join every one of
/// their text on every sheet.
#[derive(Default)]
struct Scope {
    locals: HashMap<String, usize>,
    globals: HashMap<String, usize>,
}

impl Scope {
    /// The first item of a local name stands for it; the others join it.
    fn local(&mut self, g: &mut Graph, name: &str, node: usize) {
        match self.locals.get(name) {
            Some(&o) => g.join(o, node),
            None => {
                self.locals.insert(name.to_string(), node);
            }
        }
    }

    fn global(&mut self, g: &mut Graph, name: &str, node: usize) {
        g.global(name, node);
        self.globals.entry(name.to_string()).or_insert(node);
    }

    /// Each local name joins the instance's global name of its text.
    fn meet(&self, g: &mut Graph) {
        for (name, &l) in &self.locals {
            if let Some(&n) = self.globals.get(name) {
                g.join(l, n);
            }
        }
    }
}

/// A placed symbol's reference makes a part: not a power symbol's or a flag's (`#…`), and annotated (no `…?`).
fn is_part(reference: &str) -> bool {
    !reference.starts_with('#') && !reference.ends_with('?')
}

/// The parts and the mechanical symbols, from the placed symbols: a part's units merged, its pins on their nets.
fn parts(g: &Graph, net_of_pin: &[String], facts: &mut Vec<Fact>) -> (BTreeMap<String, SchPart>, Vec<SchMechanical>) {
    let mut by_ref: BTreeMap<&str, Vec<&Placed>> = BTreeMap::new();
    let mut mechanical = Vec::new();
    for p in &g.placed {
        if p.reference.starts_with('#') {
            continue;
        }
        if p.reference.ends_with('?') {
            facts.push(
                Fact::error("sch.unannotated", format!("{} is not annotated: KiCad keys a pin by (reference, number), so its nets cannot be told from another's", p.reference))
                    .items([p.reference.clone()])
                    .place(p.loc.clone()),
            );
            continue;
        }
        by_ref.entry(&p.reference).or_default().push(p);
    }
    let mut parts = BTreeMap::new();
    for (reference, placed) in by_ref {
        let units: BTreeSet<u32> = placed.iter().map(|p| p.unit).collect();
        let lib: BTreeSet<&str> = placed.iter().map(|p| p.lib_id.as_str()).collect();
        if units.len() != placed.len() || lib.len() > 1 {
            let mut f = Fact::error(
                "sch.duplicate_reference",
                format!("{reference} is carried by {} symbols that are not the units of one part ({})", placed.len(), lib.iter().copied().collect::<Vec<_>>().join(", ")),
            )
            .items([reference.to_string()]);
            for p in &placed {
                f = f.place(p.loc.clone());
            }
            facts.push(f);
        }
        let first = placed.iter().min_by_key(|p| p.unit).copied().unwrap_or(placed[0]);
        if placed.iter().all(|p| p.pinless) {
            mechanical.push(SchMechanical {
                reference: reference.to_string(),
                uuid_path: first.uuid_path.clone(),
                footprint: first.footprint.clone(),
                in_bom: first.in_bom,
                on_board: first.on_board,
                loc: first.loc.clone(),
            });
            continue;
        }
        let mut ordered = placed.clone();
        ordered.sort_by_key(|p| p.unit);
        let pins = ordered
            .iter()
            .flat_map(|p| p.pins.clone())
            .map(|i| SchPin { net: net_of_pin[i].clone(), ..g.pins[i].pin.clone() })
            .collect();
        parts.insert(
            reference.to_string(),
            SchPart {
                reference: reference.to_string(),
                uuid_path: first.uuid_path.clone(),
                lib_id: first.lib_id.clone(),
                value: first.value.clone(),
                footprint: first.footprint.clone(),
                fields: first.fields.clone(),
                dnp: first.dnp,
                in_bom: first.in_bom,
                on_board: first.on_board,
                units: units.into_iter().collect(),
                pins,
                loc: first.loc.clone(),
            },
        );
    }
    (parts, mechanical)
}

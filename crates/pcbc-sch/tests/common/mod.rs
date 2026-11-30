//! Shared by the sheet's integration tests: example copies in a fresh directory, the synthetic board, loading and
//! drawing.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A fresh directory under the system's temporary directory, removed when dropped. Named by a counter as well as the
/// clock: two tests started in one microsecond (the clock's resolution on macOS) once shared one directory.
pub struct Scratch(pub PathBuf);

static SCRATCH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let n = SCRATCH.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("pcbc-sch-test-{name}-{}-{nanos}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name();
        if name == "layout" {
            continue;
        }
        if p.is_dir() {
            copy_dir(&p, &to.join(&name));
        } else {
            std::fs::copy(&p, to.join(&name)).unwrap();
        }
    }
}

/// An example board copied into a scratch directory (its Python schematic.core.py left out).
pub fn example(name: &str) -> (Scratch, PathBuf) {
    let s = Scratch::new(name);
    copy_dir(&root().join("examples").join(name), &s.0);
    let _ = std::fs::remove_file(s.0.join("schematic.core.py"));
    let board = s.0.join(format!("{name}.star"));
    (s, board)
}

/// Load a board and its schematic core and draw the sheet.
pub fn draw(board: &Path) -> pcbc_sch::Output {
    let design = pcbc_lang::load_board(board);
    let load = pcbc_lang::load_schematic(board);
    let p = load.power.expect("the power symbols load");
    let core = load.core;
    pcbc_sch::draw(&pcbc_sch::Inputs {
        design: &design,
        core: &core,
        power: [&p.ground, &p.supply, &p.flag],
        title: "t",
    })
}

pub fn errors(out: &pcbc_sch::Output) -> Vec<String> {
    out.facts.iter().filter(|f| f.is_error()).map(|f| format!("[{}] {}", f.code, f.message)).collect()
}

/// A board of `blocks` sensor channels (21 parts each: a BME280, an op-amp, two connectors, pull-ups, decoupling and
/// four RC filters), on the node example's parts.
pub fn synthetic(blocks: usize) -> (Scratch, PathBuf) {
    let s = Scratch::new("synthetic");
    let comp = root().join("examples/node/components");
    for d in ["Bosch/BME280", "TI/LMV321IDBVR", "JST/B2B-XH-A"] {
        copy_dir(&comp.join(d), &s.0.join("components").join(d));
    }
    let mut b = String::from(
        "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_4l_1oz\")\nBoard(fab=jlcpcb_4l_1oz)\nV33, GND = Power(\"3V3\"), Ground(\"GND\")\nBME = part(\"components/Bosch/BME280\")\nOPA = part(\"components/TI/LMV321IDBVR\")\nJST = part(\"components/JST/B2B-XH-A\")\nr = dict(package=\"0402\", manufacturer=\"UniOhm\", mpn=\"0402WGF1002TCE\")\nc = dict(package=\"0402\", manufacturer=\"Samsung\", mpn=\"CL05B104KO5NNNC\")\n",
    );
    for k in 0..blocks {
        let n = |s: &str| format!("{s}{k}");
        for s in ["SDA", "SCL", "CS", "SDO", "SDAF", "SCLF", "CSF", "SDOF", "OUT"] {
            b.push_str(&format!("{} = Net(\"{}\")\n", n(s), n(s)));
        }
        b.push_str(&format!(
            "BME(\"U{k}\", VDD=V33, VDDIO=V33, GND=GND, CSB={cs}, SDO={sdo}, SDI={sda}, SCK={scl})\n",
            cs = n("CS"),
            sdo = n("SDO"),
            sda = n("SDA"),
            scl = n("SCL")
        ));
        b.push_str(&format!(
            "OPA(\"U_A{k}\", **{{\"+\": {}, \"-\": {}, \"OUT\": {}, \"V+\": V33, \"GND\": GND}})\n",
            n("CSF"),
            n("OUT"),
            n("OUT")
        ));
        b.push_str(&format!("JST(\"J{k}\", p1={}, p2={})\n", n("SDAF"), n("SCLF")));
        b.push_str(&format!("JST(\"J_B{k}\", p1={}, p2={})\n", n("SDOF"), n("OUT")));
        for s in ["SDA", "SCL", "CS"] {
            b.push_str(&format!("Resistor(\"R_PU_{s}{k}\", \"4.7k\", p1=V33, p2={}, **r)\n", n(s)));
        }
        for i in 0..2 {
            b.push_str(&format!("Capacitor(\"C_D{i}_{k}\", \"100nF\", p1=V33, p2=GND, **c)\n"));
        }
        for s in ["SDA", "SCL", "CS", "SDO"] {
            b.push_str(&format!("Resistor(\"R_S_{s}{k}\", \"1k\", p1={}, p2={}, **r)\n", n(s), n(&format!("{s}F"))));
            for i in 0..2 {
                b.push_str(&format!(
                    "Capacitor(\"C_F{i}_{s}{k}\", \"100nF\", p1={}, p2=GND, **c)\n",
                    n(&format!("{s}F"))
                ));
            }
        }
    }
    let board = s.0.join("synthetic.star");
    std::fs::write(&board, b).unwrap();
    (s, board)
}

/// A module with an RC filter chain of `stages` (a series resistor, a capacitor to ground) off each of its 16 signal
/// pins: the pattern of the waist board's tail connector, 1 + 32 × `stages` parts on the node example's parts.
pub fn rc_board(stages: usize) -> (Scratch, PathBuf) {
    let s = Scratch::new("rc");
    let comp = root().join("examples/node/components");
    copy_dir(&comp.join("Espressif/ESP32-C3-MINI-1-N4"), &s.0.join("components/Espressif/ESP32-C3-MINI-1-N4"));
    let mut b = String::from(
        "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_4l_1oz\")\nBoard(fab=jlcpcb_4l_1oz)\nV33, GND = Power(\"3V3\"), Ground(\"GND\")\nMCU = part(\"components/Espressif/ESP32-C3-MINI-1-N4\")\nr = dict(package=\"0402\", manufacturer=\"UniOhm\", mpn=\"0402WGF1002TCE\")\nc = dict(package=\"0402\", manufacturer=\"Samsung\", mpn=\"CL05B104KO5NNNC\")\n",
    );
    let pins = [
        "EN", "IO0", "IO1", "IO2", "IO3", "IO4", "IO5", "IO6", "IO7", "IO8", "IO9", "IO10", "IO18", "IO19", "RXD0",
        "TXD0",
    ];
    let mut bind = Vec::new();
    for (k, pin) in pins.iter().enumerate() {
        for st in 0..=stages {
            b.push_str(&format!("S{k}_{st} = Net(\"S{k}_{st}\")\n"));
        }
        for st in 0..stages {
            b.push_str(&format!("Resistor(\"R{k}_{st}\", \"1k\", p1=S{k}_{st}, p2=S{k}_{}, **r)\n", st + 1));
            b.push_str(&format!("Capacitor(\"C{k}_{st}\", \"100nF\", p1=S{k}_{}, p2=GND, **c)\n", st + 1));
        }
        bind.push(format!("\"{pin}\": S{k}_0"));
    }
    b.push_str(&format!("MCU(\"U1\", GND=GND, **{{\"3V3\": V33, {}}})\n", bind.join(", ")));
    let board = s.0.join("rc.star");
    std::fs::write(&board, b).unwrap();
    (s, board)
}

/// A connector whose symbol stacks pins (KiCad's USB-C receptacle draws VBUS's four pins, and GND's, each on one
/// point, all but one hidden): VBUS on numbers 1 and 2 at one end, GND on 3 and 4 at another; and a resistor from VBUS
/// to GND beside it.
pub fn stacked_pin_board() -> (Scratch, PathBuf) {
    stacked_board("VBUS", "VBUS=VBUS, GND=GND")
}

/// The same connector with pin 2, stacked under VBUS's pin 1, named SENSE and bound to GND: one point of the symbol on
/// two of the board's nets.
pub fn stacked_split_board() -> (Scratch, PathBuf) {
    stacked_board("SENSE", "VBUS=VBUS, SENSE=GND, GND=GND")
}

fn stacked_board(under_vbus: &str, binding: &str) -> (Scratch, PathBuf) {
    let s = Scratch::new("stacked");
    let d = s.0.join("components/Test/STK");
    std::fs::create_dir_all(&d).unwrap();
    let pin = |name: &str, number: &str, y: f64, hide: bool| {
        format!(
            "   (pin passive line (at -10.16 {y} 0) (length 2.54){} (name \"{name}\" (effects (font (size 1.27 1.27)))) (number \"{number}\" (effects (font (size 1.27 1.27)))))\n",
            if hide { " (hide yes)" } else { "" }
        )
    };
    let sym = format!(
        "(kicad_symbol_lib (version 20251024) (generator \"pcbc-test\")\n (symbol \"STK\" (in_bom yes) (on_board yes)\n  (property \"Reference\" \"J\" (at 0 0 0) (effects (font (size 1.27 1.27))))\n  (property \"Value\" \"STK\" (at 0 0 0) (effects (font (size 1.27 1.27))))\n  (symbol \"STK_0_1\" (rectangle (start -7.62 5.08) (end 7.62 -5.08) (stroke (width 0.254) (type default)) (fill (type background))))\n  (symbol \"STK_1_1\"\n{}{}{}{}  )\n )\n)\n",
        pin("VBUS", "1", 2.54, false),
        pin(under_vbus, "2", 2.54, true),
        pin("GND", "3", -2.54, false),
        pin("GND", "4", -2.54, true)
    );
    let mut fp = String::from("(footprint \"STK\" (version 20260206) (layer \"F.Cu\")\n");
    for i in 1..=4 {
        fp.push_str(&format!(" (pad \"{i}\" thru_hole circle (at 0 {}) (size 1.7 1.7) (drill 1) (layers \"*.Cu\" \"*.Mask\"))\n", 2.54 * (i - 1) as f64));
    }
    fp.push_str(")\n");
    std::fs::write(d.join("STK.kicad_sym"), sym).unwrap();
    std::fs::write(d.join("STK.kicad_mod"), fp).unwrap();
    std::fs::write(d.join("part.star"), "part = Component(device=\"connector\", name=\"STK\", prefix=\"J\", mpn=\"STK\", manufacturer=\"Test\", footprint=\"STK.kicad_mod\", symbol=\"STK.kicad_sym\")\n").unwrap();
    let b = format!("load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_4l_1oz\")\nBoard(fab=jlcpcb_4l_1oz)\nGND = Ground(\"GND\")\nVBUS = Net(\"VBUS\")\nSTK = part(\"components/Test/STK\")\nSTK(\"J1\", {binding})\nResistor(\"R1\", \"10k\", package=\"0402\", manufacturer=\"UniOhm\", mpn=\"0402WGF1002TCE\", p1=VBUS, p2=GND)\n");
    let board = s.0.join("stacked.star");
    std::fs::write(&board, b).unwrap();
    (s, board)
}

/// A one-row header of `n` pins, all on the symbol's left side `pitch` mm apart (2.54 mm: a connector drawn as the
/// waist board's tail connector is), every pin optional, written into `dir/components/Test/HDR`.
pub fn header_part(dir: &Path, n: usize, pitch: f64) {
    let d = dir.join("components/Test/HDR");
    std::fs::create_dir_all(&d).unwrap();
    let top = pitch * (n as f64 - 1.0) / 2.0;
    let mut sym = format!(
        "(kicad_symbol_lib (version 20251024) (generator \"pcbc-test\")\n (symbol \"HDR\" (in_bom yes) (on_board yes)\n  (property \"Reference\" \"J\" (at 0 0 0) (effects (font (size 1.27 1.27))))\n  (property \"Value\" \"HDR\" (at 0 0 0) (effects (font (size 1.27 1.27))))\n  (symbol \"HDR_0_1\" (rectangle (start -7.62 {}) (end 7.62 {}) (stroke (width 0.254) (type default)) (fill (type background))))\n  (symbol \"HDR_1_1\"\n",
        top + 2.54,
        -top - 2.54
    );
    let mut fp = String::from("(footprint \"HDR\" (version 20260206) (layer \"F.Cu\")\n");
    for i in 0..n {
        sym.push_str(&format!(
            "   (pin passive line (at -10.16 {} 0) (length 2.54) (name \"P{}\" (effects (font (size 1.27 1.27)))) (number \"{}\" (effects (font (size 1.27 1.27)))))\n",
            top - pitch * i as f64,
            i + 1,
            i + 1
        ));
        fp.push_str(&format!(
            " (pad \"{}\" thru_hole circle (at 0 {}) (size 1.7 1.7) (drill 1) (layers \"*.Cu\" \"*.Mask\"))\n",
            i + 1,
            2.54 * i as f64
        ));
    }
    sym.push_str("  )\n )\n)\n");
    fp.push_str(")\n");
    std::fs::write(d.join("HDR.kicad_sym"), sym).unwrap();
    std::fs::write(d.join("HDR.kicad_mod"), fp).unwrap();
    let pins: Vec<String> = (1..=n).map(|i| format!("\"P{i}\"")).collect();
    std::fs::write(
        d.join("part.star"),
        format!("part = Component(device=\"connector\", name=\"HDR-2x20-P2.54-V\", prefix=\"J\", mpn=\"HDR-2x20-P2.54-V\", manufacturer=\"Test\", footprint=\"HDR.kicad_mod\", symbol=\"HDR.kicad_sym\", optional_pins=({},))\n", pins.join(", ")),
    )
    .unwrap();
}

/// A signal pin with no straight name room (docs/rust-architecture.md §16.5, §17): J1's pins stand 1.27 mm apart, so
/// the ground symbol pointing out of P1 takes the band of a label straight off P2 (a global label is centred on its
/// line), a stub across P2 meets P1 or the no-connect mark on P3, and the signal's other pin is on a second header.
pub fn boxed_pin_board() -> (Scratch, PathBuf) {
    let s = Scratch::new("boxed");
    header_part(&s.0, 3, 1.27);
    let b = "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_4l_1oz\")\nBoard(fab=jlcpcb_4l_1oz)\nGND = Ground(\"AGND_REFERENCE_RETURN_PATH\")\nSIG = Net(\"VREFP\")\nHDR = part(\"components/Test/HDR\")\nHDR(\"J1\", P1=GND, P2=SIG)\nHDR(\"J2\", P1=SIG)\n";
    let board = s.0.join("boxed.star");
    std::fs::write(&board, b).unwrap();
    (s, board)
}

/// A 40-pin one-sided header with an RC filter chain of `stages` off each pin (1 + 80 × `stages` parts): the
/// crowding at which parts go apart and, deep enough, under the region's drawing.
pub fn header_rc_board(stages: usize) -> (Scratch, PathBuf) {
    let s = Scratch::new("hdr");
    header_part(&s.0, 40, 2.54);
    let mut b = String::from(
        "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_4l_1oz\")\nBoard(fab=jlcpcb_4l_1oz)\nGND = Ground(\"GND\")\nHDR = part(\"components/Test/HDR\")\nr = dict(package=\"0402\", manufacturer=\"UniOhm\", mpn=\"0402WGF1002TCE\")\nc = dict(package=\"0402\", manufacturer=\"Samsung\", mpn=\"CL05B104KO5NNNC\")\n",
    );
    let mut bind = Vec::new();
    for p in 1..=40 {
        for st in 0..=stages {
            b.push_str(&format!("S{p}_{st} = Net(\"S{p}_{st}\")\n"));
        }
        for st in 0..stages {
            b.push_str(&format!("Resistor(\"R{p}_{st}\", \"1k\", p1=S{p}_{st}, p2=S{p}_{}, **r)\n", st + 1));
            b.push_str(&format!("Capacitor(\"C{p}_{st}\", \"100nF\", p1=S{p}_{}, p2=GND, **c)\n", st + 1));
        }
        bind.push(format!("P{p}=S{p}_0"));
    }
    b.push_str(&format!("HDR(\"J1\", {})\n", bind.join(", ")));
    let board = s.0.join("hdr.star");
    std::fs::write(&board, b).unwrap();
    (s, board)
}

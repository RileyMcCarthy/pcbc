//! Shared by the sheet's integration tests: example copies in a fresh directory, the synthetic board, loading and
//! drawing.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A fresh directory under the system's temporary directory, removed when dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let p = std::env::temp_dir().join(format!("pcbc-sch-test-{name}-{}-{nanos}", std::process::id()));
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

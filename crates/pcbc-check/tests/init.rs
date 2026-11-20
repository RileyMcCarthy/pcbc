//! `pcbc spec init` and the record's rewrite (docs/rust-architecture.md §32.4, §32.5, §32.17 M3). Init reads only what
//! KiCad's export carries: each rule is held by a stated circuit (`pcbc_kicad::circuit::testkit`) or a hand-written
//! sheet exported by the pinned KiCad, and the corpus rows by the corpus's recorded exports. Every expected answer is
//! read by hand from the exports, from the corpus's part entries, or from ngspice's recorded answer; never from the code
//! under test.

use pcbc_check::init::{init, By, Fab, Statement};
use pcbc_kicad::circuit::testkit::{Part, Sheet};
use pcbc_kicad::circuit::Circuit;
use pcbc_model::{Library, PinRole, Severity};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

static N: AtomicUsize = AtomicUsize::new(0);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn recorded(path: &str) -> Circuit {
    let text = std::fs::read_to_string(root().join("tests/fixtures/circuit").join(path)).unwrap();
    pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap())
}

fn corpus_library() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| pcbc_lang::load_library(&root().join("tests/corpus/h2h-2026-11")))
}

/// A fresh directory under the system's temporary one, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(files: &[(&str, &str)]) -> Dir {
        let dir = std::env::temp_dir().join(format!("pcbc-init-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, text) in files {
            let p = dir.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    /// `text` written as `name` here, and loaded as a physics file.
    fn physics(&self, name: &str, text: &str) -> pcbc_model::Physics {
        let p = self.0.join(name);
        std::fs::write(&p, text).unwrap();
        pcbc_lang::load_physics(&p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn gaps(p: &pcbc_model::Physics) -> usize {
    p.facts.iter().filter(|f| f.code == "spec.gap").count()
}

/// Each net's statement as init classified it, as `(net, statement)`.
fn statements(i: &pcbc_check::init::Init) -> Vec<(String, Option<Statement>)> {
    i.nets.iter().map(|c| (c.net.clone(), c.statement)).collect()
}

fn names(i: &pcbc_check::init::Init, s: Statement) -> Vec<&str> {
    i.nets.iter().filter(|c| c.statement == Some(s)).map(|c| c.net.as_str()).collect()
}

/// One pin of a rail's evidence: `(REF.NUMBER, name, role, where read)`.
type Pin<'a> = (&'a str, &'a str, PinRole, By);

/// A net's rail evidence.
fn evidence<'a>(i: &'a pcbc_check::init::Init, net: &str) -> Vec<Pin<'a>> {
    let c = i.nets.iter().find(|c| c.net == net).unwrap_or_else(|| panic!("no net {net}"));
    c.power_pins.iter().map(|p| (p.pin.as_str(), p.name.as_str(), p.role, p.by)).collect()
}

/// §32.4's table, reproduced on the 12 corpus sheets with the corpus's part library, the evidence read per arm. The
/// nets are each export's own (`tests/fixtures/circuit/corpus/`); the rails' evidence is the entries' `pin_roles`:
/// TPS54202 `VIN` power_in (pin 3); AP2112K `VIN` power_in (pin 1), `VOUT` power_out (pin 5); ESP32-C3-MINI-1 `3V3`
/// power_in (pin 3). No pin of the 12 is typed power_in or power_out, and the pcbc arms' parts bind no entry, so they
/// have no rail. spec.gap is counted by loading what init wrote: one per Rail field, one per Net kind, one for the fab.
/// One row of §32.4's table: the arms of a circuit, its rails with their evidence (`REF.NUMBER`, name, role, where
/// read), its `Net(kind = GAP)` nets, and its spec.gap count.
struct Row {
    circuit: &'static str,
    arms: &'static [&'static str],
    rails: Vec<(&'static str, Vec<Pin<'static>>)>,
    nets: &'static [&'static str],
    gaps: usize,
}

#[test]
fn init_on_the_corpus() {
    use By::Entry;
    use PinRole::{PowerIn, PowerOut};
    let (global, pcbc): (&[&str], &[&str]) = (&["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"], &["pcbc-r1", "pcbc-r2"]);
    let rows = [
        Row { circuit: "buck", arms: global, rails: vec![("VIN", vec![("U1.3", "VIN", PowerIn, Entry)])], nets: &["5V", "BOOT", "EN", "FB", "SW"], gaps: 8 },
        Row { circuit: "buck", arms: pcbc, rails: vec![], nets: &["/BOOT", "/EN", "/FB", "/SW", "5V", "VIN"], gaps: 7 },
        Row {
            circuit: "c3_usb",
            arms: global,
            rails: vec![
                ("3V3", vec![("U1.3", "3V3", PowerIn, Entry), ("U2.5", "VOUT", PowerOut, Entry)]),
                ("VBUS", vec![("U2.1", "VIN", PowerIn, Entry)]),
            ],
            nets: &["BOOT", "CC1", "CC2", "EN", "LED", "LED_A", "USB_DN", "USB_DP"],
            gaps: 13,
        },
        Row {
            circuit: "c3_usb",
            arms: pcbc,
            rails: vec![],
            nets: &["/BOOT", "/CC1", "/CC2", "/EN", "/LED", "/LED_A", "/USB_DN", "/USB_DP", "3V3", "VBUS"],
            gaps: 11,
        },
    ];
    let dir = Dir::new(&[]);
    for row in rows {
        let c = row.circuit;
        for arm in row.arms {
            let i = init(&recorded(&format!("corpus/{c}-{arm}.net")), corpus_library(), &Fab::Gap);
            assert_eq!(names(&i, Statement::Ground), ["GND"], "{c} {arm}");
            let got: Vec<(&str, Vec<Pin>)> =
                names(&i, Statement::Rail).into_iter().map(|n| (n, evidence(&i, n))).collect();
            assert_eq!(got, row.rails, "{c} {arm}: the rails and their evidence");
            assert_eq!(names(&i, Statement::Net), row.nets, "{c} {arm}: Net(kind = GAP)");
            assert_eq!(gaps(&dir.physics(&format!("{c}-{arm}.physics.star"), &i.text)), row.gaps, "{c} {arm}: spec.gap");
        }
    }
}

/// Init says which parts it read by their types alone because they bind no entry: on the corpus's pcbc arms, whose
/// parts bind none (M2: check gives part.unbound for each), each power net lists the parts on it as the export does
/// (VIN: C_IN1, C_IN2, J_IN, R_EN, U1; 3V3: C_3V3, C_3V3_HF, C_MCU, C_MCU_HF, R_BOOT, R_EN, U1, U2), so a regulator's
/// rail owed a kind says why; on the global-label arms every part binds and no net lists one.
#[test]
fn init_names_the_parts_it_reads_by_their_types() {
    let unbound = |i: &pcbc_check::init::Init, net: &str| i.nets.iter().find(|c| c.net == net).unwrap().unbound.clone();
    for arm in ["pcbc-r1", "pcbc-r2"] {
        let buck = init(&recorded(&format!("corpus/buck-{arm}.net")), corpus_library(), &Fab::Gap);
        assert_eq!(unbound(&buck, "VIN"), ["C_IN1", "C_IN2", "J_IN", "R_EN", "U1"], "buck {arm}");
        assert_eq!(unbound(&buck, "5V"), ["C_OUT1", "C_OUT2", "J_OUT", "L1", "R_FB_TOP"], "buck {arm}");
        let vin = buck.nets.iter().find(|c| c.net == "VIN").unwrap();
        assert_eq!(
            vin.evidence(),
            "Net, kind owed: no pin on it is power_in or power_out; C_IN1, C_IN2, J_IN, R_EN, U1 bind no entry, so their pins are read by their types on the sheet"
        );
        let c3 = init(&recorded(&format!("corpus/c3_usb-{arm}.net")), corpus_library(), &Fab::Gap);
        assert_eq!(unbound(&c3, "VBUS"), ["C_VBUS", "C_VBUS_HF", "J1", "U2", "U3"], "c3_usb {arm}");
        assert_eq!(unbound(&c3, "3V3"), ["C_3V3", "C_3V3_HF", "C_MCU", "C_MCU_HF", "R_BOOT", "R_EN", "U1", "U2"], "c3_usb {arm}");
    }
    for c in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"] {
            let i = init(&recorded(&format!("corpus/{c}-{arm}.net")), corpus_library(), &Fab::Gap);
            assert!(i.nets.iter().all(|n| n.unbound.is_empty()), "{c} {arm}");
        }
    }
}

/// Init writes no number outside the record: no voltage read out of a name (`5V`, `3V3`), no tolerance, no fab
/// number. Read on the 14 corpus circuits with the fab owed and with a profile named: every numeric literal of the
/// text outside the `Netlist(…)` statement, its strings and its comments, is none.
#[test]
fn init_writes_no_number_outside_the_record() {
    /// The numeric literals of Starlark text: a digit (or `.` and a digit) that starts a token outside a string and a
    /// comment; a digit inside a name (`jlcpcb_2l_1oz`) is the name's.
    fn numbers(text: &str) -> Vec<String> {
        let (b, mut out, mut i) = (text.as_bytes(), Vec::new(), 0);
        let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        while i < b.len() {
            match b[i] {
                b'#' => i = text[i..].find('\n').map_or(b.len(), |n| i + n),
                q @ (b'"' | b'\'') => {
                    i += 1;
                    while i < b.len() && b[i] != q {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                    i += 1;
                }
                c if (c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)))
                    && (i == 0 || !word(b[i - 1])) =>
                {
                    let end = (i..b.len()).find(|&j| !(word(b[j]) || b[j] == b'.')).unwrap_or(b.len());
                    out.push(text[i..end].to_string());
                    i = end;
                }
                _ => i += 1,
            }
        }
        out
    }
    assert_eq!(numbers("a = 5 # 6\nb = \"7\" + x1 + .5"), ["5", ".5"], "the scanner itself");
    let profile = Fab::Profile { file: "@pcbc//fab/jlcpcb.star".into(), symbol: "jlcpcb_2l_1oz".into() };
    let mut circuits: Vec<String> = Vec::new();
    for c in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
            circuits.push(format!("corpus/{c}-{arm}.net"));
        }
        circuits.push(format!("corpus/given-{c}.net"));
    }
    for path in &circuits {
        for fab in [&Fab::Gap, &profile] {
            let text = init(&recorded(path), corpus_library(), fab).text;
            let record = pcbc_lang::edit::calls("x.physics.star", &text, "Netlist").unwrap();
            assert_eq!(record.len(), 1, "{path}");
            let outside = pcbc_lang::edit::splice(&text, record[0].start, record[0].end, "");
            assert_eq!(numbers(&outside), Vec::<String>::new(), "{path} {fab:?}:\n{outside}");
        }
    }
}

/// Check on init's output, on the 8 global-label sheets with every part in the corpus's `components/`, errs only on
/// its `spec.gap` facts (§32.4), and each Rail init writes is `rail.partial`.
#[test]
fn init_then_check_errs_only_on_the_gaps() {
    let dir = Dir::new(&[]);
    for c in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"] {
            let circuit = recorded(&format!("corpus/{c}-{arm}.net"));
            let i = init(&circuit, corpus_library(), &Fab::Gap);
            let physics = dir.physics(&format!("{c}-{arm}.physics.star"), &i.text);
            let (_, r) = pcbc_check::check_project(&circuit, &physics, corpus_library());
            let errors: Vec<&str> = r.facts.iter().filter(|f| f.severity == Severity::Error).map(|f| f.code.as_str()).collect();
            assert!(errors.iter().all(|c| *c == "spec.gap"), "{c} {arm}: {errors:?}");
            assert_eq!(errors.len(), gaps(&physics), "{c} {arm}");
            for rail in names(&i, Statement::Rail) {
                assert!(
                    r.facts.iter().any(|f| f.code == "rail.partial" && f.req.as_deref() == Some(&format!("Rail({rail})"))),
                    "{c} {arm}: rail.partial on {rail}: {:#?}",
                    r.facts
                );
            }
        }
    }
}

/// A library of three small parts, each with its symbol and land: `PWR1` (pins VIN, GND typed unspecified; its entry
/// declares VIN power_in), `REG1` (IN passive, OUT power_out; no pin_roles) and `SNS1` (VS and VREF typed power_in,
/// GND passive; its entry declares VS and VREF inputs). `PWR2`'s symbol (VCC and GND power_in) is in no entry.
fn rule_library() -> (Dir, Library) {
    let sym = |name: &str, pins: &[(&str, &str, &str)]| {
        let pins: String = pins
            .iter()
            .map(|(n, name, t)| format!("    (pin {t} line (at 0 0 0) (name \"{name}\") (number \"{n}\"))\n"))
            .collect();
        format!("(kicad_symbol_lib (version 20251024)\n  (symbol \"{name}\" (symbol \"{name}_1_1\"\n{pins}  )))\n")
    };
    let land = |count: usize| {
        let pads: String = (1..=count).map(|n| format!(" (pad \"{n}\" smd rect (at {n} 0) (size 0.6 1))")).collect();
        format!("(footprint \"L{count}\"{pads} (model \"p.step\"))\n")
    };
    let part = |name: &str, extra: &str| {
        format!("part = Component(name = \"{name}\", prefix = \"U\", device = \"ic\", mpn = \"{name}\", manufacturer = \"Acme\", lcsc = \"C1\"{extra})\n")
    };
    let files: Vec<(String, String)> = vec![
        ("components/Acme/PWR1/part.star".into(), part("PWR1", ", pin_roles = {\"VIN\": \"power_in\"}, pin_roles_source = \"PWR1 datasheet, Pin Functions\"")),
        ("components/Acme/PWR1/p.kicad_sym".into(), sym("PWR1", &[("1", "VIN", "unspecified"), ("2", "GND", "unspecified")])),
        ("components/Acme/PWR1/p.kicad_mod".into(), land(2)),
        ("components/Acme/PWR1/p.step".into(), "3D".into()),
        ("components/Acme/REG1/part.star".into(), part("REG1", "")),
        ("components/Acme/REG1/p.kicad_sym".into(), sym("REG1", &[("1", "IN", "passive"), ("2", "OUT", "power_out")])),
        ("components/Acme/REG1/p.kicad_mod".into(), land(2)),
        ("components/Acme/REG1/p.step".into(), "3D".into()),
        ("components/Acme/SNS1/part.star".into(), part("SNS1", ", pin_roles = {\"VS\": \"input\", \"VREF\": \"input\"}, pin_roles_source = \"SNS1 datasheet, Pin Functions\"")),
        ("components/Acme/SNS1/p.kicad_sym".into(), sym("SNS1", &[("1", "VS", "power_in"), ("2", "GND", "passive"), ("3", "VREF", "power_in")])),
        ("components/Acme/SNS1/p.kicad_mod".into(), land(3)),
        ("components/Acme/SNS1/p.step".into(), "3D".into()),
        ("components/Acme/PWR2/p.kicad_sym".into(), sym("PWR2", &[("1", "VCC", "power_in"), ("2", "GND", "power_in")])),
    ];
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let dir = Dir::new(&refs);
    let library = pcbc_lang::load_library(&dir.0);
    for name in ["PWR1", "REG1", "SNS1"] {
        assert!(library.parts.iter().any(|p| p.name == name), "{name}: {:#?}", library.facts);
    }
    (dir, library)
}

fn symbol_of(library: &Library, name: &str) -> pcbc_model::SymbolDef {
    library.parts.iter().find(|p| p.name == name).and_then(|p| p.symbol.clone()).unwrap_or_else(|| panic!("{name}"))
}

/// A part bound to the entry `name`: its MPN and its land's name.
fn bound(library: &Library, reference: &str, name: &str) -> Part {
    let e = library.parts.iter().find(|p| p.name == name).unwrap();
    Part::new(reference, &symbol_of(library, name)).footprint(&format!("lib:{}", e.footprint.as_ref().unwrap().name)).mpn(&e.mpn).value(name)
}

/// The rail rule, one net per case: a pin power_in by its entry's `pin_roles` though its symbol types it unspecified
/// (VA: U1.VIN); a pin typed power_out on the sheet with no role declared (VB: U2.OUT); a pin typed power_in whose
/// entry declares it an input, which the datasheet's word overrules (SENSE: U3.VREF, so a Net); a part that binds no
/// entry, by its type alone, which the evidence says (VC: U4.VCC); and a name ngspice does not read as ground stays a rail by its pins
/// (`/GND`: U4.GND), while `gnd` is Ground whatever its pins.
#[test]
fn init_rail_evidence_from_roles_and_pin_types() {
    let (dir, library) = rule_library();
    let pwr2 = {
        // PWR2's symbol, which no entry holds: read from its file as the sheet would embed it.
        let text = std::fs::read_to_string(dir.0.join("components/Acme/PWR2/p.kicad_sym")).unwrap();
        let tree = pcbc_kicad::parse(&text).unwrap();
        let symbol = tree.children("symbol").next().unwrap();
        pcbc_kicad::symbol::symbol_def(symbol).unwrap()
    };
    let circuit = Sheet::new()
        .part(bound(&library, "U1", "PWR1"))
        .part(bound(&library, "U2", "REG1"))
        .part(bound(&library, "U3", "SNS1"))
        .part(Part::new("U4", &pwr2).value("PWR2"))
        .net("VA", &["U1.1", "U2.1"])
        .net("VB", &["U2.2", "U3.1"])
        .net("SENSE", &["U3.3"])
        .net("VC", &["U4.1"])
        .net("/GND", &["U4.2"])
        .net("gnd", &["U1.2", "U3.2"])
        .build();
    assert!(circuit.facts.is_empty(), "{:?}", circuit.facts);
    let i = init(&circuit, &library, &Fab::Gap);
    use pcbc_check::init::Statement::{Ground, Net, Rail};
    assert_eq!(
        statements(&i),
        [
            ("/GND".to_string(), Some(Rail)),
            ("SENSE".to_string(), Some(Net)),
            ("VA".to_string(), Some(Rail)),
            ("VB".to_string(), Some(Rail)),
            ("VC".to_string(), Some(Rail)),
            ("gnd".to_string(), Some(Ground)),
        ]
    );
    assert_eq!(evidence(&i, "VA"), [("U1.1", "VIN", PinRole::PowerIn, By::Entry)]);
    assert_eq!(evidence(&i, "VB"), [("U2.2", "OUT", PinRole::PowerOut, By::Type)]);
    assert_eq!(evidence(&i, "SENSE"), []);
    assert_eq!(evidence(&i, "VC"), [("U4.1", "VCC", PinRole::PowerIn, By::Type)]);
    assert_eq!(evidence(&i, "/GND"), [("U4.2", "GND", PinRole::PowerIn, By::Type)]);
    let words: Vec<String> = i.nets.iter().map(|c| format!("{}: {}", c.net, c.evidence())).collect();
    assert_eq!(
        words,
        [
            "/GND: Rail: U4.GND (pin 2) power_in by its type on the sheet; U4 binds no entry, so its pins are read by their types on the sheet",
            "SENSE: Net, kind owed: no pin on it is power_in or power_out",
            "VA: Rail: U1.VIN (pin 1) power_in by its entry's pin_roles",
            "VB: Rail: U2.OUT (pin 2) power_out by its type on the sheet",
            "VC: Rail: U4.VCC (pin 1) power_in by its type on the sheet; U4 binds no entry, so its pins are read by their types on the sheet",
            "gnd: Ground: ngspice reads gnd as its node 0",
        ]
    );
    assert!(i.text.contains("\nRail(\"VA\", nominal = GAP, tol_pct = GAP)\n") && i.text.contains("\nGround(\"gnd\")\n"), "{}", i.text);
}

/// A part out of the BOM binds no entry (as assemble binds none), so only its types on the sheet count: PWR1's VIN,
/// power_in by its entry but typed unspecified, is no evidence (VA a Net), and SNS1's VS, an input by its entry but
/// typed power_in, is (VS a Rail by its type). A DNP part is in the BOM and binds as assemble binds it: its entry's
/// roles count (VD a Rail by PWR1's entry), for a part left unfitted is still drawn on the rail.
#[test]
fn init_reads_a_part_out_of_the_bom_by_its_types() {
    let (_dir, library) = rule_library();
    let circuit = Sheet::new()
        .part(bound(&library, "U1", "PWR1").out_of_bom())
        .part(bound(&library, "U3", "SNS1").out_of_bom())
        .part(bound(&library, "U5", "PWR1").dnp())
        .net("VA", &["U1.1"])
        .net("VS", &["U3.1"])
        .net("VD", &["U5.1"])
        .net("GND", &["U1.2", "U3.2", "U5.2"])
        .net("REF", &["U3.3"])
        .build();
    assert!(circuit.facts.is_empty(), "{:?}", circuit.facts);
    let i = init(&circuit, &library, &Fab::Gap);
    use pcbc_check::init::Statement::{Ground, Net, Rail};
    assert_eq!(
        statements(&i),
        [
            ("GND".to_string(), Some(Ground)),
            ("REF".to_string(), Some(Rail)),
            ("VA".to_string(), Some(Net)),
            ("VD".to_string(), Some(Rail)),
            ("VS".to_string(), Some(Rail)),
        ]
    );
    assert_eq!(evidence(&i, "VA"), []);
    assert_eq!(evidence(&i, "VS"), [("U3.1", "VS", PinRole::PowerIn, By::Type)]);
    assert_eq!(evidence(&i, "REF"), [("U3.3", "VREF", PinRole::PowerIn, By::Type)]);
    assert_eq!(evidence(&i, "VD"), [("U5.1", "VIN", PinRole::PowerIn, By::Entry)]);
}

/// Ground is what ngspice reads as its node 0, recorded with ngspice-47 (`tests/fixtures/ngspice/record.py`):
/// `0`, `GND`, `gnd`, `Gnd` and `gNd` solve; `/GND`, `AGND`, `GND1`, `GNDA` and `00` leave the circuit floating (a
/// singular matrix). A net of each name, with no power pin on any, is Ground exactly when ngspice solved it, else a
/// Net.
#[test]
fn init_reads_ground_as_ngspice_does() {
    let answers = std::fs::read_to_string(root().join("tests/fixtures/ngspice/ground.txt")).unwrap();
    assert!(answers.starts_with("# ngspice-47 "), "{answers}");
    let answers: Vec<(&str, bool)> = answers
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let (name, answer) = l.split_once('\t').unwrap();
            assert!(answer == "solved" || answer == "singular", "{l}");
            (name, answer == "solved")
        })
        .collect();
    assert_eq!(answers.iter().filter(|(_, g)| *g).count(), 5, "{answers:?}");
    let (_dir, library) = rule_library();
    let reg = symbol_of(&library, "REG1");
    let mut sheet = Sheet::new();
    for (k, (name, _)) in answers.iter().enumerate() {
        let r = format!("U{k}");
        sheet = sheet.part(Part::new(&r, &reg).value("x")).net(name, &[&format!("{r}.1")]).net(&format!("S{k}"), &[&format!("{r}.2")]);
    }
    // REG1's OUT is power_out on every S net: no power pin stands on a named net.
    let i = init(&sheet.build(), &library, &Fab::Gap);
    for (name, ground) in &answers {
        let c = i.nets.iter().find(|c| c.net == *name).unwrap();
        assert!(c.power_pins.is_empty(), "{name}");
        assert_eq!(c.statement, Some(if *ground { Statement::Ground } else { Statement::Net }), "{name}");
        assert_eq!(pcbc_check::init::is_ground(name), *ground, "{name}");
    }
}

/// A sheet with a power symbol on each net (`+5V`, `GND`, each a power_in pin) and a `PWR_FLAG` (a power_out pin) on
/// +5V, hand-written and exported by the pinned KiCad (`tests/fixtures/circuit/power_symbols/`): the export holds
/// neither, so +5V has no rail evidence and is `Net(kind = GAP)`. The same holds on the corpus's pcbc arms, whose
/// `power:VCC` symbols name VIN and 5V (`init_on_the_corpus`).
#[test]
fn a_power_symbol_or_pwr_flag_is_no_rail_evidence() {
    let sheet = std::fs::read_to_string(root().join("tests/fixtures/circuit/power_symbols/ps.kicad_sch")).unwrap();
    for drawn in ["(lib_id \"power:+5V\")", "(lib_id \"power:GND\")", "(lib_id \"power:PWR_FLAG\")", "(pin power_in line", "(pin power_out line"] {
        assert!(sheet.contains(drawn), "the sheet draws {drawn}");
    }
    let circuit = recorded("power_symbols/kicad.net");
    assert!(circuit.facts.is_empty(), "{:?}", circuit.facts);
    assert_eq!(circuit.parts.keys().collect::<Vec<_>>(), ["R1", "R2"], "no #PWR or #FLG part");
    let nets: Vec<(&str, usize)> = circuit.nets.iter().map(|n| (n.name.as_str(), n.pins.len())).collect();
    assert_eq!(nets, [("+5V", 2), ("GND", 2)]);
    let i = init(&circuit, &Library::default(), &Fab::Gap);
    assert_eq!(statements(&i), [("+5V".to_string(), Some(Statement::Net)), ("GND".to_string(), Some(Statement::Ground))]);
    assert!(i.nets.iter().all(|c| c.power_pins.is_empty()));
    assert!(i.text.contains("\nNet(\"+5V\", kind = GAP)\n"), "{}", i.text);
}

/// A net KiCad names is stated by nobody: `Net-(…)` (here one holding a power_in pin, whose evidence is still listed)
/// gets no statement and is in the record; a lone pin's `unconnected-(…)` is neither stated nor recorded.
#[test]
fn init_states_no_kicad_made_name() {
    let (_dir, library) = rule_library();
    let circuit = Sheet::new()
        .part(bound(&library, "U1", "PWR1"))
        .part(bound(&library, "U3", "SNS1"))
        .net("Net-(U1-VIN)", &["U1.1", "U3.1"])
        .net("GND", &["U1.2", "U3.2"])
        .build();
    let i = init(&circuit, &library, &Fab::Gap);
    assert_eq!(statements(&i), [("GND".to_string(), Some(Statement::Ground)), ("Net-(U1-VIN)".to_string(), None)]);
    let auto = &i.nets[1];
    assert_eq!(auto.evidence(), "not stated: KiCad names it; label it to state it (rail evidence: U1.VIN (pin 1) power_in by its entry's pin_roles)");
    assert!(!i.text.contains("Net(\"Net-(") && !i.text.contains("Rail(\"Net-(") && !i.text.contains("unconnected-("), "{}", i.text);
    assert!(i.text.contains("        \"Net-(U1-VIN)\": [\"U1.1\", \"U3.1\"],\n"), "{}", i.text);
    let lone = circuit.nets.iter().find(|n| n.name.starts_with("unconnected-(")).expect("U3.VREF alone");
    assert_eq!(lone.name, "unconnected-(U3-VREF-Pad3)");
    // What init wrote loads with no fact but its gaps: no net is unstated, none is stated twice.
    let dir = Dir::new(&[]);
    let p = dir.physics("x.physics.star", &i.text);
    assert_eq!(p.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["spec.gap"], "the fab: {:#?}", p.facts);
    let (_, r) = pcbc_check::check_project(&circuit, &p, &library);
    assert!(!r.facts.iter().any(|f| f.code == "net.unstated" || f.code == "spec.auto_net"), "{:#?}", r.facts);
}

/// `spec record` rewrites only the record's bytes (§32.5): the gate's file, recorded against the h2h circuit, with
/// comments and statements around its record, rewritten for `given/buck`. Every byte before the record's first and
/// after its last is the file's own; the record is `record::text`'s, which loads back equal to the circuit's and leaves
/// no drift; the h2h circuit's drift from it is the record's change (R_EN_BOT, R_EN).
#[test]
fn record_rewrites_only_its_statement() {
    let fixtures = root().join("tests/fixtures/physics/h2h-2026-11");
    let gate = std::fs::read_to_string(fixtures.join("buck.gate-h2h.physics.star")).unwrap();
    let original = format!("# owner's note, kept\n{gate}\n# a tail comment\nNet(\"X\", kind = \"signal\")  # not the record\n");
    let dir = Dir::new(&[
        ("tests/fixtures/physics/h2h-2026-11/buck_reqs.star", &std::fs::read_to_string(fixtures.join("buck_reqs.star")).unwrap()),
        ("tests/corpus/h2h-2026-11/h2h_2026_11.star", &std::fs::read_to_string(root().join("tests/corpus/h2h-2026-11/h2h_2026_11.star")).unwrap()),
    ]);
    let given = recorded("corpus/given-buck.net");
    let new = pcbc_check::record::text(&pcbc_check::record::of(&given));
    let found = pcbc_lang::edit::calls("buck.physics.star", &original, "Netlist").unwrap();
    assert_eq!(found.len(), 1);
    let (start, end) = (found[0].start, found[0].end);
    assert!(original[start..].starts_with("Netlist(\n") && original[..end].ends_with("\n)"));
    let (rewritten, put) = pcbc_lang::edit::put_call("buck.physics.star", &original, "Netlist", &new).unwrap();
    assert_eq!(put, pcbc_lang::edit::Put::Replaced { line: found[0].line });
    let body = new.trim_end_matches('\n');
    assert_eq!(rewritten.as_bytes()[..start], original.as_bytes()[..start], "before the record");
    assert_eq!(&rewritten[start..start + body.len()], body, "the record");
    assert_eq!(rewritten.as_bytes()[start + body.len()..], original.as_bytes()[end..], "after the record");
    assert_ne!(rewritten, original);
    let p = dir.physics("tests/fixtures/physics/h2h-2026-11/buck.physics.star", &rewritten);
    assert!(!p.stopped, "{:#?}", p.facts);
    let mut want = pcbc_check::record::of(&given);
    want.at = p.record.as_ref().and_then(|r| r.at.clone());
    assert_eq!(p.record.as_ref(), Some(&want));
    assert!(pcbc_check::record::compare(&p, &given).is_empty());
    let drift: Vec<Vec<String>> = pcbc_check::record::compare(&p, &recorded("corpus/buck-kicad-r1.net")).iter().map(|f| f.items.clone()).collect();
    assert!(drift.contains(&vec!["R_EN_BOT".to_string()]) && drift.contains(&vec!["R_EN".to_string()]), "{drift:?}");
}

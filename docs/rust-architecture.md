# pcbc in Rust: the architecture

Written 2026-10-26 for migration step 1; brought to step 2 on 2026-10-27, applying the owner's decisions of direction
§0.7 (§11 records each answer, §12 is step 2 as built). Governed by `docs/direction.md` §0 (the physics spec is the main input; known and
proven tools validate it; pcbc builds only what is missing; the AI iterates fast and validation runs prove the spec; §0.6
Rust + Starlark). Owner, 2026-10-26: *"we dont have to make the output 1-1, we should use this as an opportunity to build a
tool from the ground up with good structure and code quality that can scale and be maintained."* So this document is
driven by §0 and by the audit (`docs/audit.md` and its appendices), not by the shape of the Python tree. Where it drops or
merges something the Python tree does, §9 says so and cites the audit row.

## 1. Five rules the structure enforces

1. **The spec is data with a subject and a source.** Every physics number is a typed requirement attached to exactly one
   subject (net, path, pair, bus, rail, loop, pad, net-to-net, board environment) and carries where it came from. The
   language knows physics, never an interface (§0.7): a library file may hold an interface's cited numbers as a dict of
   plain keywords (`@pcbc//std/usb.star`'s `usb2_hs`), spliced into a statement (`Pair(p, n, **usb2_hs)`).
2. **No silent defaults** (§0.3). A number pcbc needs and the spec does not give is a fact. The only defaults are owner
   preferences written in `direction.md`, and the compiled record names them as such.
3. **One fact model, one verdict model.** Every stage speaks `Fact` (§4) and every requirement ends in a `Verdict` (§5).
   Nothing prints prose of its own, and no fact proposes an edit (§7b).
4. **Only two crates touch the outside world.** `pcbc-lang` reads the files a board names (and records each read,
   including a directory listing that chose a file), and `pcbc-ext` runs external programs. Everything else is pure
   functions over values, so stamping is complete by construction and every stage is testable without a disk.
5. **The router is removable.** The legality judge, the router search and the pattern engines are separate crates, so
   `docs/router-decision.md` can delete the search without touching the judge that the AI's `draw` needs (audit C).

## 2. Crates

```
pcbc-cli ──► pcbc-check ─┐
   │                     ├─► pcbc-model   (types only: no I/O, no Starlark, no KiCad text)
   ├──────► pcbc-lang ───┤
   │           └──────────► pcbc-kicad   (S-expression text ⇄ values: symbols, footprints; later boards, sheets)
   └──────► pcbc-stage ─► pcbc-ext      (the one place a process is spawned)
```

| Crate | Owns | Step |
|---|---|---|
| `pcbc-model` | Units, spans, sources, the design model (circuit, spec, fab profile, part library), facts, verdicts, stamps (`Stamp::new`, pure). Serde only; every type reads back what it writes (enums holding numbers are externally tagged, because `starlark` turns on serde_json's `arbitrary_precision` for the whole binary; serde_json's `float_roundtrip` keeps every f64 exact). | 1 |
| `pcbc-kicad` | An S-expression reader (iterative, nesting bounded at 1000, so fetched text can never abort the process) and a value writer (it writes back the values it read, not the formatting), and readers for `.kicad_sym` (pins, units, electrical types) and `.kicad_mod` (pads). Later: the board and sheet writers — the direct KiCad image of §4, which must keep formatting and will need a formatting-preserving writer. | 1 (readers) |
| `pcbc-lang` | Starlark (`starlark-rust`) → `Design`. The board globals, `load()` of local `.star` helpers and of the embedded standard library `@pcbc//…`, part loading, the read log that becomes the stamp. | 1 |
| `pcbc-check` | Design → facts: the circuit (binding, refs and their prefixes, nets), the spec (subjects resolve, required inputs present, one home per property, statements of one kind on one subject merged), the part library (pin↔pad proven, ratings, 3D models, the registration against JLC's footprint), grounds and bridges. Produces the requirement list with `not_checked` verdicts naming the stage that will check each. | 1, 2 |
| `pcbc-cli` | The `pcbc` binary (clap). Every command has `--json`. Its `build.rs` hashes the workspace's sources and standard library into the build identity every stamp carries. | 1 (check, lang, std, explain; migrate-board via tools/) |
| `pcbc-compile` | Requirements + fab profile → the compiled record (§12): every net's voltage range, clearances per voltage-class pair (IPC-2221C Table 6-1), a part's own pins by the component-lead columns, widths per link and layer from currents (the profile's width standard), vias per layer change, tee leads, single-ended and differential impedance geometry, skew in mm from ps, ratings against the circuit. Every compiled number is `Derived { value, unit, formula, inputs, notes }` or `NotDerived { missing, reason }`. KiCad custom rules from it: with emit (step 5). | 2 |
| `pcbc-stage` | The pipeline runner: stage inputs → outputs, stamps, the cache, staged replacement (`.prev/`), incremental invalidation by subject. Step 3 brought it for the sheet (§16): `sch::run` (load, draw, judge, replace whole), `sch::judge` through a `SheetJudge`, `files::replace_whole`. | 3 |
| `pcbc-sch` | The sheet (§15): auto-layout from the netlist around `schematic.core.star` locks, one primitive list written as `schematic.gen.star` and, through `pcbc-kicad::sheet`, as `schematic.kicad_sch`; the readability score. Pure: no process, no environment, no file I/O. | 3 |
| `pcbc-place` | Relational placement legaliser, outline, silk, orientation marks. | 4 |
| `pcbc-judge` | The legality judge (scene, geometry, grid rules): milliseconds per question, used by the router, `draw` and the fast check. | 5 |
| `pcbc-route` | The router search and pattern copper. Removable (§1 rule 5). | 5 |
| `pcbc-verify` | Requirement → checker dispatch: KiCad DRC (generated `.kicad_dru`), ngspice, openEMS, padne, the fast internal inductance and impedance methods. Writes verdicts. | 6 |
| `pcbc-ext` | `trait Runner` and its adapters: kicad-cli (step 3: netlist, ERC, SVG of a sheet), ngspice, openEMS, padne (container), easyeda2kicad/LCSC fetch. | 3, 6 |
| `pcbc-fab`, `pcbc-review` | Gerbers via kicad-cli, BOM/CPL with JLC registration, review pages. | 7 |
| `pcbc-tool` | The AI session (route, draw, move, rip, check, commit judged by verdict difference). | 8 |

A crate is added when its step starts, not before: step 1 ships five crates and no empty ones.

## 3. The design model (`pcbc-model`)

```
Design
├── board: Board            fab profile, environment, width standard
├── planes: [Plane]         which net is poured on which copper layer
├── nets: [Net]             name, kind (signal | power | ground | switch | analog), declared at
├── library: [PartDef]      what a part is, read from its files
├── instances: [Instance]   ref, part, value (a passive's as a number too), pin → net, pins left NC, declared at
├── spec: [Requirement]     the physics, each on one subject with a source
├── bridges: [Bridge]       where two grounds are tied (circuit topology)
├── reads: ReadLog          every file read while loading, by sha-256, and every directory listing that chose a file
└── stopped                 evaluation stopped early: the design is a prefix of the board, and check reports only that
```

### 3.1 Parts

`PartDef` is the truth about a component (§0.1 layer 1): name, MPN, manufacturer, LCSC number, the symbol's pins (name,
electrical type, unit, the pad numbers each name lands on), the footprint's pads, the body box, optional pins,
declared symmetry, and a vendor SPICE model file (`spice_model=`; its provenance and the part's thermal data join the
model with the SPICE stage, step 6). The pin → pad map is proven when the part
loads: a symbol pin whose pad is not on the footprint is a fact on the part file, before any board uses it.

A fetched part is a directory: `part.star` plus the `.kicad_sym`, `.kicad_mod` and 3D files `pcbc fetch` writes. In a
board, `U1 = part("components/TI/TPS54202DDCR")` loads it, and `U1("U1", VIN=VIN, ...)` places one instance. A pin whose
name is not an identifier is bound with `**{"3V3": V33}`; a pin named by a bare number is bound with `p1=` (a keyword
cannot be `1=`), the one spelling for it: `**{"1": X}` is refused (`instance.pin_spelling`), and a pin bound twice is
refused (`instance.pin_twice`). `NC` leaves one pin of one instance unconnected on purpose (`IO18=NC`); a pin every
board may leave is `optional_pins=` in `part.star`. A reference holds no dot and no white space. Through-hole is read
off the footprint's pads, never declared. `part.star` is evaluated hermetically with only `Component()` in scope;
fetched text in it is string literals (§4d). A part directory that does not load is a fact on the `part()` line and
the board goes on, so no later fact is hidden. Generic chip passives are `Resistor()`/`Capacitor()` with a
`package=`, and their land is KiCad's own (`@pcbc//footprints/`, vendored from the KiCad library under CC-BY-SA 4.0,
read and recorded like any file); this is the only part kind pcbc supplies itself. Each distinct declaration (MPN,
LCSC number, manufacturer) is its own library entry, and one MPN declared two ways is a fact
(`part.passive_mismatch`). The value is read as a number (`10k`, `4k7`, `100nF`, `4u7`; words after it describe the
part); one that is not is `part.value`.

When a part is selected it carries (§0.7): its symbol and footprint (proven when it loads), the 3D models its footprint
names (each found in the part directory or `part.no_3d`), an optional SPICE model, its LCSC number (optional per part:
a part with none is not placed by the assembly service, `part.lcsc` a note), and its registration against JLC's
footprint for that number (`part.registration`, §12.4). Its ratings are datasheet numbers on `Component()`,
`Resistor()` and `Capacitor()`: `volts_max=` (across a two-pin part; any pin against ground otherwise),
`pin_volts_max={pin: V}`, `amps_max=` and `watts_max=` (two-pin parts), with `ratings_source=`; compile checks them
against the circuit (§12.1). `Resistor(tol_pct=)` is its resistance tolerance (cited with the ratings), which lets
compile solve a divider (§13). `Component(pin_roles={pin: power_in | power_out | driver | input | open_drain |
passive}, pin_roles_source=)` gives each pin its role from the datasheet's pin-function table (owner, 2026-10-31):
the voltage derivation reads it before the symbol's electrical type, and a pin with neither is bounded by its part's
supplies (`part.pin_roles`, a note, names such pins; §14). A part's `device=` (`resistor`, `capacitor`, `inductor`, `ferrite_bead`, `fuse`,
`thermistor`, `switch`, `jumper`, `diode`, `led`, `crystal`, `connector`, `ic`, `transistor`, `other`; required on
`Component()`, `Resistor()`/`Capacitor()` are their own) is what the part does between its pins: everything pcbc
derives from a part's kind reads it (voltages, a connector's pads, a diode's polarity, an IC's pin-1 mark), never the
reference prefix, which is a naming convention checked as one (`instance.prefix`). `pcbc part pins <dir>` lists a
part's pins, pads, types and units.

Why a builtin `part()` and not Starlark `load()`: `load()` imports *values from Starlark modules*; a part is mostly
KiCad files that pcbc parses and proves, and `part()` is the one place that reads them and records each read.

### 3.2 Requirements

```rust
struct Requirement { id: ReqId, subject: Subject, body: ReqBody, source: Option<Source>, at: Span }
enum Subject { Net(String), Nets(Vec<String>), Path { net, stations: Vec<PadRef> }, Pair { p, n },
               Bus(Vec<String>), Rail(String), Loop(Vec<PadRef>), Pad(PadRef), NetToNet { victim, aggressor } }
```

A count (`vias_max=`) is a `Num` in `count` like every other number, so it is source-checked and conflict-checked;
percentages are 0 to 100, a dk at least 1, a pollution degree and overvoltage category 1 to 4, and an empty `source=`
is refused; a number with no `source=` is a warning (`spec.no_source`, §0.7). A requirement with no number at all is a
warning (`spec.empty`); a `Rail()` that leaves out `ripple_mv=` or `step_a=`/`step_ns=` is one (`rail.partial`), naming
what is missing.

Each body field is a typed quantity (`Volts`, `Amps`, `Ohms`, `Mm`, `Ps`, `Celsius`, `Watts`, `Hz`, `NanoHenry`,
`Percent`) with its own `Source`: the statement's `source=`, or the standard it came from. The statements, one per
subject (`docs/physics-subjects.md` is the table of which property lives where; it carries over unchanged except where §9
says):

| Statement | Subject | Fields |
|---|---|---|
| `NetReq(*nets, volts=, rise_ps=, pf_max=, span_mm=, noise_mv=, source=)` | net | what is the same at every pad of a node; `volts=` (signed, DC or peak) on a signal or switch net overrides the voltage compile derives from the parts that drive it; on a `Power()` it is refused (`net.volts_on_rail`) |
| `Rail(net, nominal=, tol_pct=, peak=, ripple_mv=, step_a=, step_ns=, source=)` | rail (a power net) | the supply's voltage (`nominal=` and `tol_pct=` required; `peak=` where it reaches higher, e.g. an AC line) and its ripple and transient budget; every `Power()` has one (`rail.missing`, an error) |
| `Path(net, *stations, amps=, temp_rise_c=, vias=, vias_max=, layers=, em_layers=, reference=, z_se_ohm=, z_tol_pct=, length_mm=, sense=, source=)` | path | the copper between named pads; with `z_se_ohm=` it runs only on layers whose impedance pcbc derives, or ones `em_layers=` opts into the openEMS check (§14) |
| `Pair(p, n, z_diff_ohm=, z_tol_pct=, skew_ps=, uncoupled_mm=, gap_mm=, layers=, em_layers=, reference=, length_mm=, vias_max=, source=)` | pair | two paths as one coupled object; any two nets (the emitted files name them for KiCad, §0.7); no `gap_mm=` takes the fab profile's published row at its impedance, else `pair.no_gap` (an error); layers as a Path's (§14) |
| `Bus(*nets, clock_hz=, skew_ps=, length_mm=, source=)` | bus | timing of two or more paths |
| `Loop(*pads, max_nh=, source=)` | loop | the inductance of a current loop through parts |
| `Thermal(pad, watts=, rise_c= or tj_max_c=, source=)` | pad | heat out of one land: a requirement only; the via array is layout's (§14) |
| `KeepAway(victim, aggressor, mm=, source=)` | net-to-net | separation for coupling |
| `Isolation(a=[nets], b=[nets], volts=, volts_rms=, insulation=, source=)` | net-to-net | a safety barrier between two domains: `volts=` peak (clearance), `volts_rms=` rms (creepage), both required (IEC 60664-1); the impulse voltage derives from `Board(overvoltage_category=)` at compile |

There is no `standard=` (§0.7: "USB is not a configuration"). A library dict holds an interface's cited numbers as plain
keywords with `source=` (`usb2_hs = {"z_diff_ohm": 90, "z_tol_pct": 15, "source": "USB 2.0 … chapter 7"}`) and is
spliced into the statement: `Pair("USB_DP", "USB_DN", **usb2_hs)`. A number from elsewhere goes on a second statement on
the same subject with its own source: statements of one kind on one subject are one requirement
(`pcbc_model::merged`; one home per property, so two lines giving one field differently are `spec.conflict`), its
verdicts list both lines. `pcbc check --json` lists every requirement with every number's source (`requirements`).

### 3.3 The fab profile and the environment

`Board(fab=…)` takes a `FabProfile` value, not a name. The JLCPCB profiles are Starlark data files in the
standard library (`@pcbc//fab/jlcpcb.star`) built with `Fab(...)`, `Copper(...)`, `Dielectric(...)`: the stack (each
layer's thickness and dk with its own `source=`, else the profile's), every limit (track, clearance, via, annular,
hole, edge, mask, silk, pour minimum), impedance calibration rows (`se` with no gap, `diff` with one), the
calibration `z_bias_se`/`z_bias_diff` (absent when none is captured: the closed form runs uncalibrated and the
impedance verdict says so), what the fab puts in a via barrel as an IPC-4761 type (`via_fill="VII"`: filled and
capped) and the assembly rules (`{service, requires_lcsc, source}`, every key checked), each number with its
citation. `pcbc lang` lists every profile with its numbers and `pcbc std` prints the file. Another manufacturer is another file, written by the AI or
the owner, without a pcbc release. The copper count is the profile's, so `Board(layers=)` is gone (§9). The width
standard is a profile setting (`Fab(width_standard="ipc2221" | "ipc2152" | "max")`, required, cited; the JLC profiles
carry the owner's preference, direction §0.4b). The via a profile places (`via_drill_mm=`, `via_diameter_mm=`) is the
fab's base-price via (owner, 2026-10-31; compile derives a larger drill only where a link's current needs one), and not a
limit: the limits are `via_drill_min_mm=`/`via_diameter_min_mm=`/`via_annular_min_mm=`, and a profile whose via breaks
them is refused (`fab.via`). Every JLC number was checked against JLC's published pages on 2026-10-27 (§12.3).

The environment that physics depends on is on `Board()`: `ambient_c=` (thermal, signed), `altitude_m=` and `coated=`
(they choose IPC-2221C Table 6-1's column for outer copper and for component leads, §12.1, §14), and `pollution_degree=`/`overvoltage_category=`
(IEC 60664-1, read only by a declared `Isolation()`), with `source=` for its numbers (`board.no_source` when absent).
There is no safety-standard gate (§0.7): pcbc checks the physics the board declares, and an isolation requirement
exists only when an `Isolation()` declares it.

`Plane(net, layer)` declares a pour; nothing is poured implicitly (§9).

### 3.4 Decisions and generated primitives (steps 3–5)

`layout.core.star` and `schematic.core.star` hold decisions (`Place`, `Region`, `Keepout`, route intent, copper locks),
each with its span; the gen files hold one value per KiCad primitive with every field explicit — the direct KiCad image of
§4 — defined in `pcbc-model::prim` and written by `pcbc-kicad`. Decisions never carry physics, and requirements never
carry geometry: a decision field in `board.star` is a fact naming the core file, as today.

## 4. Facts (§7b)

```rust
struct Fact {
    code: String,                // stable, dotted: "path.no_temp_rise", "part.pin_without_pad"; every one is in CODES
    severity: Severity,          // error (stops the build) | warning (the build continues; a check is missing) | note
    subject: Option<Subject>,    // what it is about, the same type requirements use
    req: Option<String>,         // the requirement it is about (Requirement::id): how a verdict finds its blockers
    at: Option<Span>,            // file:line:col of the statement
    trace: Vec<Span>,            // the call chain when the statement came through a load()ed helper
    message: String,             // the facts in one sentence; never a proposal
    numbers: BTreeMap<String, Quantity>,  // the measured / required numbers, machine-readable
    items: Vec<String>,          // the names the message lists (pins, nets, parts, fields), machine-readable
    related: Vec<Span>,          // other lines that bear on it (the conflicting declaration, the net's NetReq)
}
```

Every key is in the JSON of every fact (an empty list or `null` when it has nothing), so a fact has one shape. `code`
is a `String` so a fact reads back from JSON; a test reads every crate's sources and holds every emitted code to the
`CODES` table that `pcbc explain` prints. `CODES` lives in `pcbc-model` (`codes.rs`), beside `Fact`: every stage emits
facts and every stage depends on the model, so no stage registers its codes in another stage's crate.

There is no `suggestion` field, so a fact cannot carry one. `code` is stable across releases; `pcbc explain <code>` prints
what it means and which statement fixes the *input* (never the fix). A warning is used for exactly one situation: a
requirement that cannot be checked because an input is absent, so the verdict will say `not_checked` — the AI sees every
hole in the spec without the build stopping on budgets it never had.

## 5. Verdicts

Every requirement ends in at least one `Verdict { req, property, status: pass | fail | not_checked, stage, checker,
evidence: [Measure], affects: [Span], reason }`, one per property it states. `property` and `stage` are closed enums
(`pcbc_model::{Property, Stage}`, snake_case in the JSON and in the text output): check's plan and compile's refinement
both match on them, and compile's match is exhaustive, so a property check adds does not compile until compile says
what it does for it (a requirement that states none gets one,
`statement`, saying so). A verdict finds the facts that block it by the fact's `req` id, never by where it was
written (two calls of one helper line are two requirements). `Checker` names the tool and its version (`kicad-cli 10.0.1 DRC`, `ngspice 44`,
`pcbc closed-form microstrip`), `Measure` is `{ name, measured, limit, unit, where }`, and `affects` lists the requirement
line plus every decision and gen line on its subject. `pcbc check` (step 1) already emits the list: each requirement
`not_checked` with the stage that will check it, or `not_checked` at stage `spec` naming the fact that blocks it (a
missing input, a subject that does not resolve). `pass` and `fail` are only ever written by a checker that measured. The commit gate of the AI
session is a verdict difference: nothing that passed fails, nothing that was checked becomes unchecked.

## 6. The stage pipeline

```
load ─► check ─► compile ─► sch ─► place ─► route ─► emit ─► verify ─► fab ─► review
 (Design)  (Facts)  (Compiled)  (Sheet)  (Placement) (Copper) (KiCad files) (Verdicts) (Package)
```

A stage is `fn run(&Inputs) -> Result<Outputs, Vec<Fact>>`. Its stamp (`pcbc_model::Stamp::new`) is the sha-256 of:
the stage name, the pcbc version, the build identity (a hash of pcbc's own sources and standard library, so a changed
rule changes the stamp when the version does not), the stamps of its input stages, the content of every file it read
and every directory listing that chose a file (the read log), the versions of every external tool it ran, and its
options. Outputs are cached under `layout/<board>/.pcbc/<stage>/` and replaced whole through
a staging directory, the previous result moving to `.prev/` (direction §2, "replaced whole"). Incremental by design:
`Compiled` and `Copper` are keyed by subject (net, path, part), so a change to one net's requirement re-routes that net
and what its copper touches, not the board. The fast loop is `check` + `compile` + the judge (milliseconds); the full
verdict (KiCad fill and DRC, SPICE, openEMS) runs at commit.

## 7. The external-tool boundary (`pcbc-ext`, step 6)

```rust
trait Runner {
    fn id(&self) -> ToolId;                         // kicad-cli, ngspice, openems, padne, fetch
    fn version(&self) -> Result<ToolVersion, Fact>; // recorded in every stamp that used it
    fn run(&self, job: &Job) -> Result<Outcome, Fact>;
}
```

One implementation per tool, each with a known-answer test (§0.2). Rules shared by all: found on `PATH` or a configured
path (never hard-coded), run in a fresh directory under the staging root with a cleared environment, a timeout, and no
network except `fetch`; inputs screened (a SPICE model is text and is refused if it carries control commands; fetched
text is data); GPL tools are separate processes, never linked (§0.4b); a missing tool is a fact and the verdicts it
would have produced are `not_checked`, never silently skipped.

## 8. The AI interface

- **One binary, JSON everywhere.** `pcbc <command> <board.star> --json` prints one document: `{schema, ok, facts,
  verdicts, requirements, summary, stamp}` (`pcbc.check/1`). Exit 0 when no error fact, 1 when there is one, 2 for a
  usage error. A command not ported yet answers with one `cli.not_yet` fact in the same shape.
- **The language describes itself.** The statements, their fields, units and subjects are one table in `pcbc-lang`;
  `pcbc lang --json` prints it (`pcbc.lang/1`): every field's type as data (`kind`, `unit`, `min`, `max`, `enum`), which
  absence is which fact and when (`absent: {fact, severity, when}`), the part-call protocol, and every export of the
  standard library with its numbers and sources. `pcbc std <path>` prints a library file.
- **Stable codes.** Facts carry `code`; `pcbc explain <code>` says what it means, and `pcbc explain` lists them all.
- **The session** (step 8) keeps `docs/ai-tools.md`'s calls (`state`, `route`, `draw`, `move`, `rip`, `check`, `commit`),
  on the same verdict model.
- **Boards are Starlark**: Python syntax, deterministic and hermetic. A loaded helper file defines values and functions;
  a statement at a helper's top level is refused (the board file states the design, and its lines are what facts cite).

## 9. Dropped, merged and changed — and why

| Python | Rust | Why (audit row) |
|---|---|---|
| `Board(layers=, stackup="name")`, default `jlcpcb_4l_1oz` | `Board(fab=<profile>)`, required | The copper count is the profile's (two inputs that had to agree); the silent 4-layer default is gone (audit-numbers #1). |
| Stackups as Python code (`stackup.STACKUPS`) | Fab profiles as Starlark data in `@pcbc//fab/` | A profile is data with citations; a new fab needs no release. |
| Implicit `GND` pour on `B.Cu` on two layers | `Plane("GND", "B.Cu")` written in the board | A silent non-numeric default (audit-numbers, "silent defaults"). The converter writes it exactly where the Python tree poured (two copper layers, a power `NetReq` whose glob matches GND), so behaviour is kept and visible. |
| `Board()` with no `stackup=` (the 4-layer default) | the converter writes `fab=jlcpcb_4l_1oz` with a comment saying it is the old default, and lists the line as not converted | Audit-numbers #1: the board's owner chooses the profile. |
| `NetReq` globs (`"AIN*"`) | the converter expands each glob to the nets the file declares; the language names nets | A glob that matches nothing was silent. |
| `Path`/`Pair(reference="In1.Cu")` (a layer) | `reference=` names the plane's net; the converter maps a layer to the net poured on it, or lists the line | The reference of an impedance is the plane, which is a net (§3.3). |
| `Path(max_mm=)` (refused by Python) | still refused (`lang.keyword_elsewhere`), not converted | It is the node's span, `NetReq(span_mm=)`; a refused input does not become a different requirement. |
| `**{"1": X}` for a numbered pin | `p1=X`, the one spelling (converted) | One spelling per pin. |
| `kind="power"` on a `Net()` | the converter rewrites the declaration as `Power()` | The net was a supply in the Python tree. |
| Net kinds with numbers (`power`/`analog`/`switch_node`/`clock`/`i2c` → 0.20 mm clearance, 8 / 25 mm airwire stops, 6 / 20 mm² loops) | `Net(kind=)` decides *which inputs are required*, never a number | Rules of thumb (#14, #22, #23, #25, #27). |
| `NetReq(kind="power")` on a `Power()`/`Ground()` net, `kind="digital"` | gone | The net's declaration already says it; "digital" changed nothing. |
| Kindless `Pair()` → 90 Ω / 0.5 mm / 2.0 mm credited to the line | `z_diff_ohm=` required; no skew or uncoupled budget means `not_checked` | Physics in disguise (#2–#4). |
| `Pair(kind="usb_hs")`, `USB_Z_DIFF`, `DEFAULT_MATCH_MM` (three copies of SPI's 2.5 mm) | `Pair(p, n, **usb2_hs)`: a cited library dict spliced as keywords; skew written with its own source | One home for each number, readable, cited (#5, #33–#36); no interface in the language (§0.7). |
| Pair gap `max(0.15, clearance_min)` (JLC's row gap) | `gap_mm=` written, else the profile's published row at the pair's impedance (width and gap), else `pair.no_gap`, an error | The owner's answer F (§11): a fab's own row is cited data; a gap the fab publishes nothing for is the designer's. |
| `NetReq(volts=)` on a supply | `Rail(nominal=, tol_pct=)`; `NetReq(volts=)` on a `Power()` refused | Every rail declares its voltage, and spacing uses nominal plus tolerance (§0.7). |
| A signal net's clearance from its own `volts=` only | compile derives every net's range from the parts that drive it; `NetReq(volts=)` overrides | §0.7. |
| IEC 62368-1 ES1 safety gate, `NetReq(volts_rms=)` | gone; `Isolation()` holds the rms voltage when a barrier is declared | No built-in safety-standard gate (§0.7). |
| `Board(width_standard=)` | `Fab(width_standard=)`, required in a profile | A fab-profile setting (§0.7). |
| `match_mm` (skew as length) | `skew_ps=` (time); compile converts with the stackup's velocity | The physics is time; mm depends on the stackup (#3, #5, #34). |
| `amps=` sized at 10 °C | `temp_rise_c=` required with `amps=` | Physics in disguise (#8). |
| `Thermal(rise_c=10)`; `across_planes=`, `fill=` | `rise_c=` required; `across_planes`/`fill` are layout decisions (step 4, `layout.core.star`) | #9; a decision is not physics (direction §2). |
| `Path(kind="feedback")` preset: 0.20 mm, F.Cu, no vias, 15 mm; `kind="sense"` 25 mm | `Path(sense=True)`: the Kelvin junction rule only; a length budget is written or derived from the rail | Both presets are rules of thumb (#20, #21); the two kinds differed only by those numbers. |
| `Loop(mm2=)` with 6 / 20 mm² defaults | `Loop(max_nh=)`; missing → `not_checked` (derivable from `Rail()` in step 6) | #25, #27: the physics is inductance; area is a proxy. |
| `NetReq(keep_clear_of=, keep_clear_mm=)` default 3 mm | `KeepAway(victim, aggressor, mm=)`, number required | #26. |
| `Guard(stitch_mm=2.5)` | not in step 1; its pitch derives from `rise_ps` when ported | #10. |
| `Isolation(a, b)` between two `Region`s, `reinforced=False` default | `Isolation(a=[nets], b=[nets], volts=, insulation=)`, insulation required; the slot is a layout decision | #11; a Region is geometry. |
| `volts=` read as peak for clearance and rms for creepage | `volts=` is DC/peak; `volts_rms=` is separate | #12. |
| Net names as free strings registered on first use | A pin binds only a declared net | An undeclared name was a typo that made a new net. |
| Two ways to bind a two-pin part's pins (`p1`/`P1`) | `p1=`/`p2=` only | Duplicate spelling. |
| An undeclared `NetReq` per net with only `kind=` | dropped by the converter | It stated no number. |
| `Component(kind="th")` in `part.py` | read off the footprint's pads | `pcbc fetch` copied a fact the footprint already holds. |
| `NetReq(max_mm=)` | `NetReq(span_mm=)` | One name per property: `max_mm` read as a length budget beside `Path(length_mm=)`. |
| `NetReq(class_name=)` | gone | Net classes are compiled from requirements. |
| Python keyword order (`f(**d, x=1)`) | keywords before `**` | Starlark's rule; the converter reorders. |
| `Led()` (pcbc's pins on KiCad's land) | gone; an LED is a fetched part (§4d) | Its orientation matters, so it must be the LCSC pair; no example uses `Led()`. |
| Bridge / untied-ground checks in the route gate (`build._bridge_gate`) | `pcbc check` | It needs only the netlist (audit-checks G5). |
| `DEFAULT_MATCH_MM["clock"]`, compile `tolerances`, `spacing_w`, `CompiledClass` via defaults, `EDGE_CLEAR` | not ported | Dead code (#6, #7, #24, #59, #91). |
| `chain_rewrite`, `Chain()` refusals, refusals of keywords that moved in 2026-09/10 | not ported | Migration aids for a language that is being replaced; Starlark reports an unknown keyword itself, and `pcbc lang` lists what each statement takes. |
| `check` output `{"ok", "instances", "nets", "notes"}`, prose strings | `{schema, ok, facts[], verdicts[], requirements[], summary, stamp}` | One fact model (§4). |
| KiCad pair names refused (`pair.kicad_names` an error) | any two nets are a pair; the emitted files will name them for KiCad (step 5) | §0.7 "Pairs get KiCad-recognisable names in the emitted files automatically". |
| `stackup.py` hole clearance 0.25 mm, hole-to-hole 0.5, edge 0.3, annular 0.075 / 0.1, track 0.0889 / 0.127 | JLC's published numbers, split by what the page states (via and PTH hole clearance, via and pad hole-to-hole, via and PTH annular ring, pad-track and SMD pad-pad clearance), each cited (§12.3) | A fab limit is the fab's number (§0.3 kind 2, §0.7). |
| `z_bias = 1.0` on profiles with no calibration | absent | 1.0 was a placeholder meaning "uncalibrated". |
| `via_fill="epoxy_capped"` (free text) | `via_fill="VII"` (IPC-4761) | A word list cannot be mistyped into "offered". |
| Generic passive keyed by package and MPN, sourcing from the first line | one library entry per declaration; disagreement is `part.passive_mismatch` | The first line silently won. |

Kept as in Python, because they are physics or owner decisions: the subject table of `docs/physics-subjects.md`, Path
stations and `amps={station: A}` draws, the junction rules, the tee, the pad neck, the 0.05 mm grid and 0/45/90 copper,
§4d's rule that a part whose orientation matters is the LCSC pair.

## 10. Step 1, as built

`pcbc check board.star [--json]` loads the board (Starlark, `load()` of helpers and the standard library, `part()`
directories with their symbol and footprint parsed), and reports: load errors as facts with file:line; the circuit
(every required pin bound or `NC`, no pin that is not on the part, one spelling and one binding per pin, refs unique
and well formed, nets declared); the part library (pins with no pad, LCSC number where the fab profile's assembly
requires one, generic passives declared one way, declared symmetry); the spec (every subject resolves to declared nets
and real pads, every required input present, every number sourced, one home per property, `not_checked` holes as
warnings); the Path, Loop, Thermal and Pair rules of the netlist; grounds and bridges; and the requirement list with
verdicts. The stamp lists every file read and every listing with its sha-256, and the build. `pcbc lang [--json]`
prints the language, `pcbc std` a library file, and `pcbc explain [code]` a fact code's meaning or every code. A check
is linear in the board (an index of nets, parts, instances, pads and NetReqs built once; 4000 parts and 8000
requirements check in about a second in a debug build). Other subcommands
(`build`, `sch`, `place`, `route`, `verify`, `fab`, `tool`, `fetch`) exist and exit 2 naming the migration step that
brings them. `tools/migrate_board.py` converts a `board.py` (and its parts' `part.py`) to Starlark.

### 10.1 The Python check, fact by fact

| Python `check_design` / `compile_constraints` fact | Rust |
|---|---|
| no `Board()`; duplicate ref; unbound pin; pin not on the part; missing LCSC on an SMT part | ported (`board.missing`, `part.duplicate_ref`, `pin.unbound`, `pin.unknown`, `part.lcsc`); LCSC is required by the fab profile's assembly service, and through-hole is read off the pads |
| `pcbc score` fails: no pins, no pads, KiCad 5 format, symbol pin with no pad, a pin number on two names, one name on two units with different pads, pads with no size | ported, at part load (`part.symbol`, `part.footprint`, `part.pin_without_pad`, `part.pad_two_pins`, `part.pin_name_units`, `part.pad_no_size`) |
| pads of different numbers closer than 0.1 mm | changed: pads that overlap (`part.pads_touch`); the 0.1 mm was a number with no source |
| pin ends off the 1.27 mm grid, pins drawn on top of each other | deferred to the sch stage (step 3): they matter to the sheet, not to the netlist |
| plated hole with no annular ring | deferred to KiCad DRC (step 6) |
| unknown generic package | ported, by the language table (`Ty::Word`) |
| §4d registration against JLC's footprint, orientation need (G1) | ported in step 2 (`part.registration`, §12.4); G1 measured on the pads alone |
| `Place()` missing or written twice | layout core, step 4 |
| Path refusals (`paths._path_refusals`, `_link_cycles`, `_backwards`, `_balance`): stations, a station named twice, a draw at the first station or off the stations, a multi-pad station in the middle of a Path or on a pair net, fields on a Pair member's Path, `length_mm=` on a Bus member's Path, a sense Path on a pour, amps= on a poured ground (a return path), a copper field on a poured Path with amps=, sense with amps=, `temp_rise_c=` with no amps=, a link carried twice, links that close a loop, a sense Path written backwards (far station on the load, at a connector or power pin, or named by another Path and its first not), currents that do not balance at a station | ported (`path.*`, `spec.*`), each with Python's order: the first refusal of a Path is reported and a refused Path is left out of the net-level rules |
| Loop, Thermal, Pair, Bus, Bridge refusals (loop shape and steps, one land per Thermal, a passive's pad, no pour for the heat, no via fill, KiCad pair names, a member with more than two pads and not one Path, a net timed twice, a ground pair bridged twice) | ported (`loop.*`, `thermal.*`, `timing.*`, `bridge.*`); the KiCad pair-name rule is gone (§0.7: the emitted files name pairs) |
| `Thermal()` antipads (`constraints`: "12 of them punch 12 antipads in 3V3 on In2.Cu … no across_planes=True") | deferred: `across_planes` is a layout decision (step 4) and the via count is the compiled array (step 2) |
| `part.py` `symmetric=` refused on parts whose turned pins are not interchangeable (owner 2026-10-26, `orient.refused_turns`) | ported (`part.symmetric`), at check, on every loaded part |
| `layout.core.py` facts: `Place()` missing or written twice, `Place(to=)` naming a pin whose net the placed part does not share | layout core, step 4 |
| `schematic.core.py` facts (`sch_auto.resolve`: `SchPlace(to=)` naming a pin on another net, …) | schematic core, step 3 |
| `compile_constraints` facts: a pad on no Path whose branch carries no declared current, a current into a pour whose joint nothing checks, "KiCad does not check Path line N's copper", a pair's return current that cannot reach its reference, a pair written at the fab floor and its impedance | compile (step 2) and route (step 5): each derives a number or measures copper |
| impedance with no reference plane, I2C length from `pf_max`, net-class numbers | compile, step 2: impedance with no plane is `NotDerived` naming `Plane()`; the I2C length needs the line's capacitance per mm, so a width: not derived until routing gives one (open question 13); net classes are the clearance rows of §12.1 |
| Isolation between Regions | changed with the statement (net groups); the Region geometry is layout |
| untied grounds (a note); a capacitor bridge (a note) | ported as notes (`grounds.untied`, naming the parts that bind both and the two-pin parts on each side; `bridge.ac`) |


## 11. The owner's answers (2026-10-27, direction §0.7) and the questions still open

Step 1 asked fifteen questions. The owner answered them in direction §0.7 ("ok lets do it"); this is what each answer
became in step 2.

| # | Question (step 1) | Answer | What changed |
|---|---|---|---|
| 1 | A requirement with no `source=`: error or warning? | Warning. | Kept (`spec.no_source`); the ratings' `part.no_source` follows it. |
| 2 | `Rail()` as its own statement? | Yes: `Rail(nominal=, tol_pct=)`, with ripple and transient. | `Rail(net, nominal=, tol_pct=, peak=, ripple_mv=, step_a=, step_ns=)`; `nominal=` and `tol_pct=` required. |
| 3 | `Plane()` in the board or the layout? | In the board: it is physics. | Kept; compile reads the planes for every reference and every IPC-2152 plane modifier. |
| 4 | JLC registration: with fetch, or earlier? | Parts carry their JLC registration when selected. | Ported from `cpl.py` at check (§12.4). |
| 5 | Which document should the USB skew cite? | No standards in the language. | `standard=` gone; `usb2_hs` is a dict of the spec's own numbers; a skew budget is the board's, on its own line with its own source. |
| 6 | 2-layer 0.127 mm: owner margin or JLC's 0.10? | Fab limits are cited to the fab or recorded as an owner preference with its reason. | JLC's published 0.10 (no preference is recorded); open question 4 asks whether the owner wants the margin. |
| 7 | Every net's voltage required, or derived? | Rails declare; a signal's is derived from the supply of the parts that drive it, with an override. | `voltage.rs` (§12.1); `NetReq(volts=)` overrides on a signal and is refused on a supply. |
| 8 | Through-hole parts exempt from LCSC? | An LCSC number is optional per part. | `part.lcsc` is a note on every part without one. |
| 9 | The safety gate's standard? | No built-in safety gate; isolation only when declared. | `board.no_safety_environment` and `NetReq(volts_rms=)` gone. |
| 10 | What a `Thermal()` requires | Not in §0.7. | Unchanged; still open (open question 10). |
| 11 | A rail's nominal voltage | `Rail(nominal=…, tol_pct=…)`; spacing uses nominal plus tolerance, or a declared peak where higher. | `nominal=`, `tol_pct=`, `peak=` (`rail.peak_low` when it is not higher). |
| 12 | JLC numbers without a citation | Each cited to the fab's published capability or an owner preference with its reason. | Checked against JLC's pages on 2026-10-27 (§12.3); the uncited ones replaced by what the page states. |
| 13 | KiCad pair names: warning or refusal? | Pairs get KiCad names in the emitted files automatically. | `pair.kicad_names` gone; any two nets are a pair (the emitter names them, step 5). |
| 14 | Voltage between two nets | Spacing derives from declared voltages via a published table. | The largest difference two ranges allow (a +12 V and a -12 V rail are 24 V + tolerance apart), into IPC-2221B Table 6-1. |
| 15 | Prefix check, passive ratings, a pin-listing command | Parts' ratings are checked against the circuit. | `instance.prefix`, `volts_max=`/`pin_volts_max=`/`amps_max=`/`watts_max=` on every part kind, `pcbc part pins`. |

Also in §0.7 and not step 2's: the track-angle rule (0/45/90 by construction, the minimum bend a fab setting) belongs
to the judge (step 5) and `pcbc tool move` to the session (step 8).

### Open questions (step 2)

Answered on 2026-10-31, except 13 and 14: the table after this list records each answer, and §14 what it became.

1. **IPC-2221B or IPC-2221C.** The owner named IPC-2221B Table 6-1; KiCad replaced its table with IPC-2221C (Dec 2023)
   on 2026-05-29 (commit 64e6689b), whose values differ (B2 at 31 to 150 V is 0.64 mm, B4 up to 30 V 0.075 mm, and a
   new B5 column). Which edition governs?
2. **Component leads (A6/A7).** Table 6-1 also gives spacing for external component leads (A6 uncoated: 0.13 mm to
   15 V, 0.25 mm to 30 V). Compile applies the conductor columns only; a fine-pitch part's own pins cannot meet A6 at
   30 V. Apply A6/A7 between pads of different parts only, or not at all (the part's datasheet governs its own pins)?
3. **The via each JLC profile places.** 0.3/0.5 mm on two layers (base price) and 0.2/0.35 mm on four (JLC's page:
   "0.2mm or 0.25mm hole size with via diameter less than 0.45mm, will cost more"). Both are carried from stackup.py
   and cited as awaiting the owner. Keep them, or 0.2/0.45 on four layers (base price)?
4. **A track margin over JLC's minimum** (the old 0.127 mm on two layers): record it as an owner preference with its
   reason, or keep JLC's 0.10?
5. **Via fill on two layers.** JLC's capability page lists "Epoxy Filled & Capped" with no layer count, and its blog
   says four-layer boards pay for it; no page confirms it on two layers. The 2-layer profiles still say `VII`.
6. **Untied grounds.** Every `Ground()` is 0 V in the voltage ranges, so two untied grounds (DS2's GND and VSS) are 0 V
   apart. Should an untied ground's nets be voltage-unknown against the other domain's until a `Bridge()` ties them?
7. **A pair with no gap.** Strict now: no `gap_mm=`, no width (`pair.no_gap`). The Python tree used JLC's row gap
   (0.15 mm) or the fab minimum. Keep strict?
8. **Untyped pins.** Every fetched EasyEDA symbol types its pins `unspecified`, so a derived voltage through an IC pin
   is a bound, not certain, and a rating it alone exceeds is `not_checked` (buck's FB). Should `part.star` declare pin
   directions (e.g. `outputs=[…]`, `inputs=[…]`) so the derivation can be certain?
9. **The examples' rail tolerances.** blinky's VCC (5 %) and buck's 12 V input (10 %) are labelled example assumptions;
   their owner should replace them. USB VBUS is cited to USB 2.0 §7.2.2 (4.75 to 5.25 V); a USB-C board may see up to
   5.5 V (the Type-C specification and a USB 2.0 ECN, not verified here): `peak=5.5`?
10. **Thermal()** (step 1 question 10) is unchanged.
11. **buck's EN.** The example pulls TPS54202's EN to its 12 V input through 100 kΩ; the datasheet rates EN to 7 V
    (SLVSD26C §5.1), and compile fails it (`part.rating_volts`, 13.2 V). Fix the example (a divider, as the datasheet's
    UVLO section does), or does the pin's clamp make it safe (then the part should declare it)?
12. **Where JLC's footprint is looked for.** Only the part's own directory (recorded as a read). The Python tree also
    searched the board's and the checkout's `components/`.
13. **What compile does not derive yet:** the I2C length budget from `pf_max=` (needs the line's capacitance per mm, so
    a width), a via group's worst barrel (needs pitch and landing: layout), Isolation clearance and creepage (IEC
    60664-1 tables, PD2/OV II only in the Python tree), a `Thermal()` via array, and KiCad custom rules (with emit).
14. **2 oz pad-to-track and SMD pad-to-pad.** JLC's page gives them for 1 oz; the 2 oz profiles use the 2 oz spacing
    row, and say so.
15. **A missing input: warning or error?** §0.3 says a missing input is a fact the build stops on; compile's
    `net.volts_not_derived` and `clearance.not_derived` (like check's `rail.partial`) are warnings, so `ok` stays true
    and the verdicts say `not_checked` at stage `compile`. Should a clearance compile cannot derive stop the build?
16. **A switch node's certain range.** buck's SW is certain to 5.125 V only because L1 carries 5V's range as DC; its
    bound is 13.2 V (U1's untyped SW pin at VIN). A rating now cites the bound when the bound passes, but the certain
    range still understates a switch node's peak. Should a net a converter's switch pin drives need `NetReq(volts=)` (or
    `Rail(peak=)`), or should an inductor not carry a range onto a net a switching pin drives?
17. **A pair or Path allowed onto a layer with no closed form.** node's 90 Ω pair may run on In1.Cu/In2.Cu, where no
    coupled-stripline form exists, so its impedance verdict now stops at compile (outer widths as evidence). Keep, or
    should such layers be excluded from the line's allowed layers (a fact) so the verdict can reach verify?
18. **`pcbc explain` severity.** A code's severity is decided where it is emitted (`part.registration` is an error or a
    note by case), so `CODES` does not carry one; listing it needs every emission site to name its severity statically.

### The owner's answers to the step-2 questions (2026-10-31, "ok")

The owner answered the step-2 and round-2 questions on 2026-10-31 (lettered A to O; E and M were not among them). §14
is what each became as built; this is the record of each answer, the question it settles and its evidence.

| | Question | Answer | What changed (§14) | Test that holds it (each fails when reverted, checked by mutation 2026-10-31) |
|---|---|---|---|---|
| A | 1 (IPC-2221B or C) | IPC-2221C's Table 6-1; KiCad moved to C on 2026-05-29 | The table is C as KiCad encodes it at 64e6689b (https://gitlab.com/kicad/code/kicad/-/raw/64e6689b/pcb_calculator/calculator_panels/panel_electrical_spacing_ipc2221.cpp, "These values come from IPC2221C Dec 2023"; unchanged on master 69a50652, read 2026-10-31): eight columns, B5 for conductors under conformal coating, A6/A7/A8 for leads | `table_6_1_known_answers`; `clearance_from_the_voltage_between_two_nets` (B2 0.64 mm at 51-100 V); `a_pairs_gap_is_judged_by_the_boards_own_clearance_column` (B5) |
| B | 2 (component leads) | Apply A6/A7 between a part's own pins; too close is an error naming the pins | `pins.rs`: every two pads of a placed part on two nets against A6 (coated) or A7/A8 (uncoated, by altitude) at the voltage between their nets; `part.pin_spacing` (error), `part.pin_spacing_bound` (a pad drawn as a superset); pad copper is exact convex pieces (`geom.rs`) | `a_parts_own_pins_are_judged_by_the_component_lead_columns`; `pad_shapes_are_their_copper`; `the_usb_c_lands_own_pins_are_too_close_for_vbus` |
| C | 3 (the via each profile places) | Each JLC profile places the base-price via: 4-layer 0.2/0.45 mm; 2-layer per JLC's base price, cited; a larger via only where current needs it | 4-layer 0.2/0.45 (capability page note 3); 2-layer 0.3/0.45 (the help page's standard hole, note 1's ring, note 3); compile derives the one larger drill where a link needs more than one via (`CompiledLink.one_via_drill`) | `each_jlc_profile_places_its_base_price_via`; `a_currents_width_per_layer_by_the_profiles_standard_and_its_vias` (1.2762 mm) |
| D | 4 (a margin over 0.10 mm) | 2-layer track and clearance 0.10 mm, JLC's limit, no margin | Kept; the citation says so | (a citation: no number changed) |
| F | 7 (a pair with no gap) | Take the profile's published width/gap row when the impedance matches one; otherwise `gap_mm=` is required | `FabProfile::diff_row`; `pair.gap_from_row` (a note); `pair.no_gap` is an error | `a_pair_with_no_gap_takes_the_profiles_row_or_is_refused`; examples `compile_solves_the_pair_and_names_what_it_cannot` (node 0.2332 mm) |
| G | 8, round-2 5 (untyped pins) | `part.star` declares pin roles from the datasheet; voltage derivation uses them; missing roles keep the bounded behaviour with a fact | `Component(pin_roles=, pin_roles_source=)`, `PinRole`; `part.pin_roles` (a note), `part.pin_role` (an error) | `a_pins_declared_role_lets_its_net_be_derived`; examples `part_pins_lists_a_parts_pins` |
| H | 9 (the examples' numbers) | Real datasheet values: blinky VCC, buck VIN tolerance; USB 2.0 for VBUS | blinky: the host's AP2112-3.3 (±1.5 %); buck: a Mean Well GST25A12 (±3 %, GST25A-SPEC 2026-04-03); VBUS 4.75-5.50 V (USB 2.0 §7.2.2 as its "USB 2.0 VBUS Max Limit" ECN amends it, in usb.org's usb_20_20250603 package) | examples `compile_derives_every_nets_voltage`, `compile_text_speaks_the_jsons_words_and_hides_nothing` |
| I | 11 (buck's EN) | The datasheet's resistor divider | R4 511k / R5 105k (SLVSD26C Figure 7-1), 1 % (LCSC C64042, C25742): EN 2.142 V solved at the corners, a pass | examples `compile_checks_ratings_against_the_circuit` |
| J | 10 (what a Thermal requires) | Requirement-only: watts and a maximum rise or Tj; the via array is a layout choice | `Thermal(pad, watts=, rise_c= or tj_max_c=)`; `thermal.passive`, `thermal.no_plane`, `thermal.via_fill` gone; the verdict waits for verify | `a_thermal_states_its_watts_and_one_limit` |
| K | 12 (where JLC's footprint is looked for) | The part's directory and components/ | The part's directory, then the board's `components/` depth first, every listing recorded | `jlcs_own_land_is_found_by_its_lcsc_part` |
| L | 15 (a missing input: warning or error?) | A clearance compile cannot derive stops the build | `net.volts_not_derived` and `clearance.not_derived` are errors | `a_net_no_part_drives_has_no_voltage`, `a_clearance_not_derived_is_never_hidden_behind_those_that_are` |
| N | 17 (a layer with no closed form) | A Pair or impedance Path only on layers whose impedance pcbc derives; another needs an explicit opt-in requiring openEMS at validation, the flag recorded | `em_layers=`; `lines::line_layers`; `CompiledLine.em_check`; `impedance.no_form`, `impedance.layers_narrowed`, `impedance.no_layer`, `impedance.em_outside_layers`, `impedance.em_without_impedance` | `an_impedance_runs_only_where_pcbc_derives_it_unless_opted_into_openems`; `em_layers_name_copper_within_layers_and_need_an_impedance` |
| O | 18 (`explain` severity) | Show each code's severity; each emission site states it statically | `CODES` is `Code { code, severity, meaning }`; every site writes its severity; `pcbc explain` prints it | `every_emitted_code_is_explained` (the table held to the sites exactly); `explain_lists_every_code_and_speaks_json` |

Questions this does not settle, still open: step 2's 13 (what compile does not derive yet: the I2C length budget,
a via group's worst barrel, Isolation's IEC 60664-1 spacing, KiCad custom rules) and 14 (the 2 oz pad rows taken from
the 2 oz spacing); round 2's 1 (a pin's range beyond its part's supplies), 2 (`NetReq(volts=)` as a range), 6
(`Isolation(volts=)` and IPC-2221 spacing), 7 (`Bus(layers=)`), 8 (mask colour) and 9's remainder (`pour_min_mm`, the
2-layer core thicknesses, the 2 oz pad rows). Round 2's 3 (connector nets) and 4 (via-in-pad) are §14's.

## 12. Step 2, as built

`pcbc compile board.star [--json]` runs check, then compile, and prints one document (`pcbc.compile/1`): check's
`facts`, `verdicts`, `requirements`, plus `registrations` and `compiled` (`pcbc_model::compiled::Compiled`). Each
verdict compile can say more about carries the derived limits as `evidence`, or moves to stage `compile` with
`not derived: missing …`. A requirement with only some of its numbers derived (a rail whose clearance to one net needs
the board's altitude, a pair allowed onto a layer with no closed form) also moves to stage `compile` naming what is
missing; the numbers that were derived stay as evidence, named "of those derived". Compile skips what check could not
resolve (`Report::unresolved`) and every property check stopped at stage `spec` (a current with no temperature rise has
no width). A property whose limit compile must derive and does not yet (`NetReq(pf_max=)`, `Isolation`'s clearance and
creepage, open question 13) is put at stage `compile` by check itself, never at a later stage with a checker that would
have nothing to hold.

JSON words: every enum is snake_case (`{"derived": {…}}`, `{"not_derived": {…}}`, `not_checked`, `rail`), and the
text output prints the same words. A width a requirement asks for and compile does not derive is `not_derived` in the
record too (`LayerWidth.width`), naming the missing input (`Path(temp_rise_c=)`); `null` means nothing asked for one.

### 12.1 What compile derives

- **Voltages** (`voltage.rs`, rewritten in round 2, §13): a range per net, 0 V included, with a certain range where a
  number is surely reached. A rail: nominal × (1 + tol), or `peak=` where higher. A signal: `NetReq(volts=)` when
  written, else from its DC group's sources (the hull: the maximum principle), solved where it is a resistive divider
  whose resistors declare `tol_pct=`, and not derived (each reason named) where the derivation's premise fails: a
  connector, a capacitor to a moving net, a switch node, a `device="other"` part, a ground nothing ties it to.
  `net.volts_not_derived` names each net and why.
- **Clearances** (`clearances.rs`): nets with one range are a class; each pair of classes gets the voltage between them
  (the largest difference the ranges allow) and IPC-2221C Table 6-1 at it (§14): B1 on inner copper; outer copper B5 when
  `Board(coated=True)`, else B2 (≤ 3050 m) or B3 (> 3050 m), which agree up to 30 V, so above 30 V with no
  `Board(altitude_m=)` the external clearance is `NotDerived`, and `clearance.not_derived` (one warning per missing board
  input) names every class pair it leaves open. Never under the fab's `clearance_min`, and the record says which
  governed. Nets of two untied ground domains have no voltage between them: not derived, `clearance.not_derived`
  naming the `Bridge()`.
- **Widths** (`paths.rs`, `widths.rs`): each Path link's current (its `amps=`, or the draws past it), and per allowed
  layer the width by the profile's standard: IPC-2221B eq. 6-2 on that layer's copper (k 0.048 outer, 0.024 inner),
  IPC-2152's fits with the board-thickness and nearest-plane modifiers (extrapolations stated), or the larger; the
  governing width is the larger of that and `track_min`; eq. 6-2 past its charts (35 A, 0.4 in, 10-100 °C, 0.5-3 oz)
  says it extrapolates. A poured net's Path is its pour: no width, but its vias.
- **Vias**: one via's current is IPC-2221B's internal curve on the plated barrel at the Path's rise, the barrel the
  annulus π · plating · (drill − plating) inside the drilled hole (the smaller of the two readings of a fab's "hole
  size"; it was π · drill · plating); a layer change needs ⌈I / I_via⌉ of the profile's via.
- **Tees**: a first or last station of several pads gets one lead per pad at the station's throughput split evenly
  (stated as an assumption on every lead), each with its width and vias.
- **Impedance**: single-ended on outer copper, the H&J microstrip over the nearer declared plane (or `reference=`),
  solved for z / `z_bias_se`; on inner copper the asymmetric stripline between the planes on both sides (formula
  only). A pair: Kirschning-Jansen coupled microstrip with Jansen's thickness widths at the written gap, solved for
  z / `z_bias_diff`; inner layers are `NotDerived` (no coupled-stripline form). Each with the widths at the band's edges.
  The formulas are `stackup.py`'s with the corrections of `docs/impedance.md`, and their known-answer tests ported
  (`physics/impedance.rs`: the openEMS rows, JLC's rows through the calibration, Wadell's limit, node's 0.2303 mm pair).
- **Skew**: `skew_ps` × c / √Dk_max, Dk_max the highest Dk touching any allowed layer: the mismatch budget of members
  that share one velocity (a Pair's do; `one_velocity`). A Bus's may not, so its length holds only for members of one
  velocity and its skew is judged as time at verify (§13).
- **Ratings** (`ratings.rs`): a two-pin part's voltage across it (solved for a divider with tolerances, else the
  largest difference its nets allow, a bound only), a resistor's V²/R (R at its tolerance's edge), the current a
  compiled Path link carries into it; a larger part's pins against ground, as the rest of the circuit applies them (its
  own pins left out as sources). Fail only on a number surely reached; pass when even the bound is within; otherwise
  `not_checked` naming both, and a `part.rating_not_checked` warning.
- **Facts**: `path.current_over_impedance`, `path.impedance_unbuildable`, `pair.impedance_unbuildable`,
  `pair.gap_under_clearance`, `pair.gap_not_judged`, `part.rating_volts`/`_amps`/`_watts`, `part.rating_not_checked`,
  `net.volts_not_derived`, `clearance.not_derived`.

### 12.2 What each §0.7 decision changed in the examples

| Board | Before (step 1) | After |
|---|---|---|
| blinky | `NetReq("VCC", volts=3.3)` | `Rail("VCC", nominal=3.3, tol_pct=5)` (an example assumption, labelled); compiles with no error |
| buck | `NetReq("VIN"/"5V", volts=)` | `Rail`s (VIN 12 V ± 10 % labelled an assumption; 5 V ± 2.5 % from TPS54202's VFB); the TPS54202 declares its absolute maximum ratings, and compile fails EN at 13.2 V against 7 V; round 2: SW and BOOT are not derived (a switch node, a bootstrap), so their peaks are written (13.2 V; 20.2 V = SW + BOOT-SW's 7 V absolute maximum) |
| c3_usb | `Pair(…, standard=usb2_hs)`, `NetReq` volts on VBUS/3V3 | `Pair(…, **usb2_hs)` (no gap: width not derived), `Rail`s cited to USB 2.0 §7.2.2 and the AP2112 datasheet; the AP2112 declares 6.5 V; USBLC6's part prefix is U (the boards name it U3) |
| node | as c3_usb | as c3_usb, plus a second `Pair` line with JLC's row gap 0.15 mm: the 90 Ω pair is 0.2303 mm on F.Cu over GND and on B.Cu over 3V3 |

### 12.3 The JLCPCB profiles, checked (read 2026-10-27)

`https://jlcpcb.com/capabilities/pcb-capabilities` (CAPS) and `https://jlcpcb.com/impedance` (IMP), each row quoted in
`@pcbc//fab/jlcpcb.star`.

| Field | 2L 1 oz | 2L 2 oz | 4L 1 oz | 4L 2 oz | Source |
|---|---|---|---|---|---|
| track_min / clearance_min | 0.10 (was 0.127) | 0.16 | 0.09 (was 0.0889) | 0.15 | CAPS "Min. track width and spacing" rows |
| pad_track_clearance (new) | 0.10 | 0.16 | 0.10 | 0.15 | CAPS "Pad to track clearance (1oz) Min. 0.1 mm"; 2 oz: the 2 oz spacing (no row) |
| smd_pad_clearance (new) | 0.15 | 0.16 | 0.15 | 0.15 | CAPS "SMD pad to pad clearance (different nets) 0.15mm"; 2 oz: ≥ the 2 oz spacing |
| via_drill_min / via_diameter_min (new) | 0.15 / 0.25 | 0.15 / 0.25 | 0.15 / 0.25 | 0.15 / 0.25 | CAPS "Min. Via hole size/diameter" |
| via_annular_min (was annular_min) | 0.05 (was 0.1) | 0.05 | 0.05 (was 0.075) | 0.05 | CAPS "Via diameter should be 0.1mm (0.15mm preferred) larger than Via hole size" |
| pth_annular_min (new) | 0.18 | 0.254 | 0.15 | 0.254 | CAPS "PTH annular ring" |
| via_hole_clearance (was hole_clearance 0.254) | 0.2 | 0.2 | 0.2 | 0.2 | CAPS "Via hole to Track 0.2mm"; "Inner layer via hole to copper 0.2mm" |
| pth_hole_clearance (new) | 0.28 | 0.28 | 0.3 | 0.3 | CAPS "PTH to Track … minimum 0.28mm"; "Inner layer PTH pad hole to copper 0.3mm" |
| via_hole_to_hole / pad_hole_to_hole (was hole_to_hole 0.5, uncited) | 0.2 / 0.45 | same | same | same | CAPS "Via/Pad Hole-to-Hole Spacing" |
| edge_clearance (was 0.3, uncited) | 0.2 | 0.2 | 0.2 | 0.2 | CAPS "Copper clearance from routed board edges ≧0.2 mm" (V-cut 0.4) |
| mask_bridge_min | 0.13 (was 0.10) | 0.20 | 0.13 (was 0.10) | 0.20 | CAPS "Soldermask bridge": 0.10 green/red/yellow/blue/purple, 0.13 black/white; no profile names a colour, so the one every colour holds (round 2) |
| pour_min | 0.10 | 0.16 | 0.09 | 0.15 | the track minimum: JLC publishes no solid-pour minimum |
| silk_text / silk_line / silk_clearance | 1.0 / 0.15 / 0.15 | same | same | same | CAPS "Legend" rows |
| via_plating | 0.018 | same | same | same | CAPS "Average Hole Plating Thickness 18μm" |
| via placed (drill / pad) | 0.3 / 0.45 (was 0.5) | 0.3 / 0.45 | 0.2 / 0.45 (was 0.35) | 0.2 / 0.45 | not a limit: JLC's base-price via (owner, 2026-10-31; §14) |
| via_fill | none (was VII) | none | none | none | CAPS: the filled-and-capped via-in-pad process "is the default for 6-layer and above multilayer boards"; no availability stated for 1-4 layers (read 2026-10-28, round 2) |
| width_standard | max | max | max | max | owner preference, direction §0.4b |
| core / prepreg Dk | 4.5 (was 4.6) | 4.5 | 4.4 (7628), 4.1 (3313), 4.16 (2116), 3.91 (1080); core 4.6 | same | CAPS "FR-4 Dielectric Constants: 4.5 (2-Layer PCB)"; IMP prepreg and core rows |
| stack thicknesses | core 1.53 | core 1.46 | IMP JLC04161H rows (7628 0.2104 / core 1.065; 3313 0.0994, 2116 0.1164, 1080 0.0764 / core 1.265; copper 0.035 / 0.0152) | outer 0.07 from the JLC04162H template (gsuberland capture) | 2-layer: the order less its coppers (JLC publishes no 2-layer stack) |
| z_bias_diff | none | none | 0.8836 (7628), 0.8842 (1080); none for 3313, 2116 (was interpolated, round 2) | none | docs/impedance.md re-fit (was 0.8532 / 0.8308 / 0.842) |

### 12.4 Parts

`pcbc-lang` reads with each part: the footprint's `LCSC Part` and `(model …)` entries (each model resolved beside the
footprint and recorded found or absent), and, when the board footprint is not JLC's own for the part's LCSC number,
JLC's footprint from the part directory (a `.kicad_mod` whose `LCSC Part` is that number) with the cathode and `+`
pads JLC's own symbol names. `pcbc-check` registers it (`library::register`, the Python tree's `cpl.register`: each
quarter turn of JLC's land, moved by the least-squares shift, must land every pad inside the board pad of its pin, and
a two-terminal marked part pairs its cathode by JLC's symbol): `Identity`, `Registered` (θ, shift), `NotRegistered`
or `NoLcsc`, in `Report::registrations`. Not registered is an error when the part's orientation matters (a turn that
fits its pads moves a pin onto a pin it is not interchangeable with, or an IC not its own self at 180°: the Python
tree's G1 on the pads, without the body box) or when JLC's land fits at no turn; a note otherwise.

### 12.5 The DS2 copy

DS2 (read from `~/Documents/MaD/Hardware/DS2Addon/pcbc`, converted in a scratch copy): as converted, it fails on its
two rails' missing tolerances (`lang.missing_argument` ×2, then `rail.missing` ×2), the converter having refused to
invent them; every signal is then voltage-unknown. With the tolerances given as a labelled what-if (5 %), it compiles
with no error: every net derives 0 to 3.465 V (through the ADS122U04's untyped pins and the series resistors), three
clearance classes, all 0.1 mm external.

## 13. Refutation round 2 (step 2), as fixed

Three refuters (physics; direction §0.7/§0.3; structure and AI use) tested c098a40. What each major became, and the
test that holds it (each fails when the fix is reverted; checked by mutation, 2026-10-28):

| Finding | Fix | Test |
|---|---|---|
| A bootstrap node bounded by its IC's rails (BOOT 26.4 V at 24 V in; truth 28.5-33.4 V, 0.6 mm and an altitude) | "A pin cannot swing past its part's supplies" is kept only where its premise holds: a net with a capacitor or crystal to a net that is not fixed is not derived (it sits at that net plus the stored charge); an inductor on a pin a part drives, or `kind="switch"`, is a switch node, not derived. Each needs `NetReq(volts=)`; buck now writes SW 13.2 V and BOOT 20.2 V with their sources | `a_bootstrap_node_and_a_switch_node_are_not_derived` |
| A connector net with a pull-down bounded at [0, 0] (node's CC1) | A connector anywhere in a net's DC group leaves it not derived: its drive is off the board | `a_connector_net_is_not_derived_whatever_pulls_it`; examples `compile_derives_every_nets_voltage` |
| A resistor passed its far net's whole range as certain: dividers failed (buck's documented EN fix; div.star's 2 mW resistors; LED resistors) | The bound is the hull of a DC group's sources (maximum principle); the certain range exists only for fixed nets, one source with nothing sinking, or a resistive divider solved at every corner of its resistors' `tol_pct=` (new on `Resistor()`). The voltage across a two-pin part is certain only when both nets are solved or fixed; V²/R takes R at its tolerance edge | `a_dividers_resistors_are_not_charged_their_sources_whole_range`, `a_pins_rating_is_judged_on_what_the_circuit_applies_and_a_divider_is_solved` |
| A pin's rating counted its own pin as a source | A pin is judged on what the rest of the circuit applies: its own part's pins are left out as sources (buck's FB passes at 5.125 V; EN still fails at 13.2 V) | same; examples `compile_checks_ratings_against_the_circuit` |
| Untied grounds silently 0 V apart | Ground domains (joined by a DC-conducting part or a non-`cap` `Bridge()`); on a board with several, a net's domain is the one its two-pin and single-ground parts reach (none or several: no voltage); nets of two domains have no voltage between them, so no clearance, and `clearance.not_derived` names the `Bridge()` | `untied_grounds_have_no_voltage_between_them` |
| Skew-as-length not conservative across layers (109.5 ps at 100 mm, 100 ps budget) | The length bounds members of one velocity only: a Pair's (coupled, one layer and cross-section at a time) or a Bus's on one layer and width. `CompiledTiming.one_velocity`; a Bus's verdict says its skew is judged as time at verify | `a_bus_skew_length_holds_only_for_members_of_one_velocity` |
| `pair.gap_under_clearance` used B2 always, nothing over 30 V | The gap is judged in the board's own column (`clearances::spacing`: B1 inner, A5 coated, B2/B3 by altitude) on every layer the pair may run on; where that is not derived, `pair.gap_not_judged` | `a_pairs_gap_is_judged_by_the_boards_own_clearance_column` |
| `via_fill = "VII"` on 2/4 layers against a page that says 6+ layers | Removed; the profile's comment quotes both JLC pages. c3_usb's and node's `Thermal()` are now `thermal.via_fill` | check `a_thermal_needs_a_plane_of_its_net`; examples `*_lacks_its_temperature_rises_and_a_via_fill` |
| Part kind from the reference prefix, three disagreeing lists (J vs CN) | `Component(device=)`, required; every physics rule reads it. The converter refuses a part with none | check `a_connector_is_its_device_not_its_prefix`; `test_a_part_with_no_device_is_refused_not_inferred_from_its_prefix` |

Minors fixed: IPC-2221B eq. 6-2 past its charts is stated (`an_ipc2221_extrapolation_is_stated`); the via barrel is the
annulus inside the drilled hole (`one_via_at_its_rise_on_the_annulus_inside_the_drilled_hole`: 0.527 → 0.492 A,
4 → 5 vias in the refutation's case); a Path on a pour gets its vias (`a_poured_paths_copper_is_its_pour`);
`Board(width_standard=)` as §0.4b says (`a_board_names_its_width_standard_over_the_profiles`); the mask bridge is the
colour-independent 0.13 mm; 3313/2116 carry no interpolated calibration; the clearance table is "IPC-2221 Table 6-1",
its source naming no edition; a draw names its station by its pads (`a_draw_names_its_station_by_its_pads`); station
resolution, `link_amps` and rounding are one implementation each in `pcbc-model`; `mm/ps` and IPC-2221's k have
units, and `ratio` is spelled one way; a link's `amps` is an `Outcome` like its widths; every unchecked rating is
`part.rating_not_checked`; text `check` and `compile` print the verdicts; `part.lcsc` names every reference; `lang`
says a Bus or Pair member of three pads needs its Path; `explain part.rating_watts` says what V and R are.

### Open questions (round 2), for the owner, with the facts

1. **A pin's voltage beyond its part's supplies.** §0.7's "derived from the supply of the parts that drive it" is kept,
   and refused where the netlist shows it fails (a coupling capacitor, a switch node). A part whose pins exceed its
   supplies with no external part to show it (an internal charge pump, an integrated boost) is still bounded by its
   rails. Should a part declare its pins' ranges (e.g. `pin_volts={"BOOT": ("SW", 0, 7)}`, the datasheet's
   recommended conditions), so the derivation reads part data instead?
2. **`NetReq(volts=)` takes one number**, so a net that goes below ground (a buck's SW during dead time, about −0.7 V;
   a negative charge pump's flying node) cannot be written as a range. Should it take `(lo, hi)`?
3. **Connector nets** (node's and c3_usb's USB_DP/USB_DN and CC1/CC2) now need `NetReq(volts=)` and warn
   (`net.volts_not_derived`; node's pair gap is `pair.gap_not_judged`). Which document should the examples cite for
   them (USB 2.0's short-circuit withstand for D+/D−; the Type-C specification's CC voltages; neither verified here)?
4. **Via-in-pad on 2 and 4 layers.** No JLC page states filled-and-capped vias below 6 layers, so c3_usb's and node's
   `Thermal()` fail `thermal.via_fill`. Is there an order option to cite, or should those boards' thermal pads take
   another approach?
5. **Untyped pins** (step 2 question 8) stand: a net's bound still counts an untyped pin at its part's supplies (buck's
   FB net is bounded at 13.2 V for spacing, though its pin rating now passes at 5.125 V).
6. **`Isolation(volts=)` between ground domains.** Compile gives no voltage between untied domains; an `Isolation()`
   declares the barrier's working voltage, but compile reads it for nothing yet (its IEC 60664-1 clearance and creepage
   are step 2 question 13). Should it also set the IPC-2221 spacing between its two sides?
7. **A Bus's `layers=`.** A Bus has none, so its members may always differ in velocity and its skew waits for verify's
   time-domain judgement. Add `Bus(layers=)` (one layer and width: the length budget alone suffices)?
8. **Mask colour.** The 1 oz profiles now take the 0.13 mm every colour holds; a board ordered green could use 0.10.
   `Board(mask_color=)`, or keep the colour-independent number?
9. **Fab numbers still uncited**: the via each profile places (step 2 question 3), `pour_min_mm` set to the track
   minimum (JLC publishes none; nothing reads it until step 5), the 2-layer core thicknesses (the 1.6 mm order less its
   coppers), and the 2 oz pad rows taken from the 2 oz spacing row. Each needs a JLC citation or an owner preference.

Step 2 questions answered by facts in this round: 5 (via fill: no page states it below 6 layers), 6 (untied grounds:
no voltage between them), 11 (buck's EN: a divider with declared tolerances is solved and passes; the shipped example
keeps the pull-up and its failure), 16 (a switch node is not derived; buck writes its peak).

## 14. The owner's answers (2026-10-31), as built

Each answer of §11's table, as the code now does it. Every compiled number still names its formula, source and
inputs; every new fact is in `CODES` with its severity.

- **IPC-2221C (A).** `physics/clearance.rs` is C's Table 6-1 as KiCad encodes it (64e6689b; master 69a50652 holds the
  same numbers). C differs from B where it matters here: B2 at 31-150 V is 0.64 mm (0.6), B4 to 30 V 0.075 mm (0.05),
  and conformal coating is B5, 0.075 mm to 30 V (B's A5 was 0.13). `clearances::column` chooses B1 inner, B5 coated, B2
  or B3 by altitude for conductors and A6 coated, A7 or A8 by altitude for leads; each uncoated pair agrees up to 30 V,
  so the altitude is needed only above it. KiCad's table also gives B4 0.3 mm at 31-100 V where B gave 0.13; pcbc
  takes KiCad's encoding as the citation and has not read IPC-2221C itself (it is not public).
- **A part's own pins (B).** `pins.rs` judges every two copper pads of a placed part on two nets: the gap between
  their copper against the lead column at the largest voltage the two nets allow (`Voltages::between`'s bound). Pads
  carry their copper as convex pieces swept by a radius (`pcbc_model::geom`): rect, roundrect, circle, oval, trapezoid
  and custom primitives (a polygon swept by half its stroke), turned as KiCad turns a pad, so the gap is exact; a
  square-cornered chamfered pad is its exact polygon (§16); rounded corners beside a chamfer, a concave or unfilled
  primitive or an arc (a polygon outside the arc) is held by a superset (`Pad::exact` false), and a gap under the
  spacing measured on it is `part.pin_spacing_bound`, an error since round 3 (§16: the true gap is not derived, L). The fab's own spacing
  minimum is not applied to a part's land. A pair whose voltage or column is not known is listed as not judged; the
  facts that stop the build for it are `net.volts_not_derived` and `clearance.not_derived`. The record is
  `Compiled.pin_spacing`: per part, the pairs judged, the tightest and the short ones. A custom pad's `size` was its
  anchor (0.005 mm on the USB-C land), so the land-overlap check (`part.pads_touch`) and JLC registration read a dot;
  they now read the copper. **Found:** the HRO TYPE-C-31-M-12 land (JLC's EasyEDA footprint for C165948, as
  easyeda2kicad writes it) draws VBUS and GND as 0.6 mm polygons stroked 0.1 mm at a 0.8 mm pitch: 0.1 mm of gap,
  where A7 asks 0.13 mm at VBUS's 5.5 V (and JLC's SMD pad-to-pad minimum is 0.15 mm). c3_usb and node fail on it
  (`part.pin_spacing`); the land, or its stroke, is the input.
- **Vias (C, D).** The 4-layer profiles place 0.2/0.45 mm and the 2-layer 0.3/0.45 mm (`jlcpcb.star` cites both JLC
  pages). The pages disagree below 0.3 mm: the capability page's note 3 charges a 0.2-0.25 mm hole only under a 0.45 mm
  pad, while the help page "In what cases will there be charged extra" calls holes of 0.3 mm and more "standard" and
  smaller ones dearer; 0.3/0.45 is base price by both, 0.2/0.45 by note 3 alone. The help page names no layer count,
  so it bears on the 4-layer 0.2/0.45 too; `_VIA_4L` now cites it (§16). Where a link needs more than one of
  the profile's vias, compile also derives the one drill whose barrel carries the current (`one_via_drill`, IPC-2221B's
  internal curve solved for π·plating·(drill - plating)); layout chooses between them. The 2-layer 0.10 mm track and
  clearance stay JLC's, with no margin.
- **Pair rows (F).** A Pair with no `gap_mm=` takes `FabProfile::diff_row(z_diff_ohm)`: the row's width on outer
  copper whose reference plane is the row's own height away (`ref_h_mm`, §16; elsewhere `pair.row_geometry`) and its
  gap for the clearance judgement, the closed form's width at that gap beside it (`closed_form_mm`). node
  now writes no gap and runs JLC04161H-7628's 0.2332 mm at 0.15 mm (the closed form gives 0.2303). JLC publishes no
  2-layer rows, so c3_usb's pair is `pair.no_gap`, an error.
- **Pin roles (G).** `PinRole` (power_in, power_out, driver, input, open_drain, passive) per pin from
  `Component(pin_roles=)`; `Pin::effective_role` is the declared role, else the role a KiCad electrical type states
  (`output`/`bidirectional`/`tri_state` a driver, `open_collector` an open drain; `unspecified`, `passive`, `free`
  and `open_emitter` state none). A driver or power_out pin sets a level at its part's supplies; input, passive and
  open_drain set none (an open drain pulls to 0 V, which every range holds); power_in sets none and sinks. A pin with no
  role either way may drive, as before: the net's bound counts it and it has no certain number. TPS54202 declares
  SLVSD26C Table 4-1's roles, so buck's FB is its divider from 5V (5.125 V, was bounded at VIN) and EN its UVLO divider.
  An open collector was a pin that may drive; it now sets no level (it cannot pull up).
- **The examples (H, I).** blinky's VCC is the host's AP2112-3.3 (3.3 V ±1.5 %); buck's VIN a Mean Well GST25A12
  (12 V ±3 %, rated 2.08 A against the 0.926 A the input draws), so SW is 12.36 V and BOOT 19.36 V; VBUS is 4.75 to
  5.50 V (`peak=5.5`): USB 2.0 §7.2.2 says 5.25 V, and the ECN "USB 2.0 VBUS Max Limit" in the same usb.org package
  raises it to 5.50 V for Type-C. The connector's nets carry their interface's numbers (round 2's question 3): D+/D−
  3.6 V (USB 2.0 Table 7-7, VOH and VTERM at most 3.6 V), CC1/CC2 2.18 V (USB Type-C R2.5 Table 4-28, a sink's 5.1 kΩ
  ±20 % Rd); node's LOAD is 3V3's top through the off-board load (3.35 V). buck's EN is the reference design's R4 511k
  / R5 105k (Figure 7-1) at 1 %: 2.142 V at VIN's top, solved at the corners; EN's own pull-up currents (Ip 0.7 µA + Ih
  1.55 µA through R4 ∥ R5, about 0.2 V) are not modelled (compile has no pin currents), which the example says.
- **Thermal (J).** `Thermal(pad, watts=, rise_c= | tj_max_c=, source=)`: neither limit is `thermal.no_rise` (now a
  warning: the limit only judges, it sizes nothing), both `thermal.two_limits`; a junction limit needs
  `Board(ambient_c=)` (`thermal.no_ambient`) and must be above it (`thermal.tj_under_ambient`). The checks that refused
  the via array's construction (`thermal.passive`, `thermal.no_plane`, `thermal.via_fill`) are gone, and the verdict
  waits for verify's thermal solve of the copper layout chose. `Fab(via_fill=)` stays profile data for layout's
  via-in-pad (round 2's question 4 is layout's now); nothing in steps 1-2 reads it.
- **JLC footprints (K).** `jlc_land` looks in the part's directory, then the board's `components/` depth first in
  name order; every directory it lists, footprints and subdirectories, is a recorded read.
- **Underived clearance (L).** `net.volts_not_derived` and `clearance.not_derived` are errors: a board whose clearances
  compile cannot all derive does not build.
- **Impedance layers (N).** `lines::line_layers` plans an impedance Path's and a Pair's layers from
  `Stack::closed_form` (an outer microstrip over a plane, an inner stripline between two planes, a coupled pair on
  outer copper). With no `layers=` the rest are left out (`impedance.layers_narrowed`, a note); a layer `layers=`
  names that has no form is `impedance.no_form` unless `em_layers=` names it, which records `em_check` on its line,
  leaves its width to layout, and puts "openEMS must judge it on …" in the impedance verdict; nothing left is
  `impedance.no_layer`. A skew budget's Dk is taken over the planned layers. node's pair now runs on F.Cu and B.Cu and
  its impedance verdict reaches verify.
- **Severity (O).** `CODES` is `Code { code, severity, meaning }`; the helpers that hid a severity behind a code
  argument now take or build the `Fact`, so every site reads `Fact::error("…")` or a helper named for its severity.
  `every_emitted_code_is_explained` scans the sources and holds the table to the sites exactly. `pcbc explain` prints
  `code (severity): meaning`.

The examples now (`pcbc compile`): blinky builds (two warnings); buck fails only on its three missing temperature
rises; c3_usb on `part.pin_spacing` (the USB-C land), `pair.no_gap` and two temperature rises; node on
`part.pin_spacing` and three temperature rises.

### Open questions (2026-10-31), for the owner, with the facts

1. **The USB-C land.** JLC's footprint for C165948 puts VBUS 0.1 mm from GND (above). Redraw the land from HRO's
   datasheet's recommended land (not read here), or does JLC's own land govern (then the error stands until the
   owner says how a part's land may be accepted below its own pins' spacing)?
2. **2-layer base-price via.** 0.3/0.45 mm satisfies both JLC pages; 0.2/0.45 mm is base price by the capability page
   alone. Which page governs?
3. **IPC-2221C B4.** KiCad's C encoding gives permanent polymer coating 0.3 mm at 31-100 V (B gave 0.13 mm). pcbc has
   no `Board()` input for a permanent polymer coating, so nothing reads B4 yet; confirm against IPC-2221C itself if the
   owner has it.
4. **A pin's own current.** TPS54202's EN sources 0.7 µA (2.25 µA above threshold) into its divider, about 0.2 V; a
   divider solve with pin currents needs them as part data (`pin_current_ua=`?), or the datasheet's own equations
   govern the example.


## 15. Step 3, as built: the sheet

`pcbc sch board.star [--json] [--no-kicad]` loads the board (the circuit must load clean, else `sch.not_drawn`), reads
`schematic.core.star` beside it with its own read log (so editing the core redraws the sheet and stales no other
stage), draws the sheet, and writes `layout/<board>/`: `schematic.kicad_sch`, `schematic.gen.star`, the project
library `pcbc.kicad_sym`, `sym-lib-table` and `schematic.kicad_pro`. It then has kicad-cli judge the sheet (§15.4) and
prints one document (`pcbc.sch/1`): `facts`, `readability`, `kicad` (`netlist`, `erc`, `svg_texts_matched`), `files`,
`stamp` (with `tools`: kicad-cli's version). The same board gives the same bytes.

### 15.1 The core vocabulary

Each statement checks itself alone in `pcbc-lang` (the 1.27 mm grid, one anchor per line, `KEY.PIN`, one line per key:
`sch.grid`, `sch.anchors`, `sch.pin_ref`, `sch.duplicate`); what needs the circuit is `pcbc-sch::locks`
(`sch.unknown`, `sch.relation`, `sch.frame`), a fact at its line, and the sheet is drawn without that line. A sheet
statement in the board file is `lang.schematic_in_board`; a board statement in the core is `lang.board_in_schematic`.

| Statement | Says | Changed from the Python tree |
|---|---|---|
| `SchSheet(paper=, wire_mm=)` | the paper (else the smallest of A4..A0 that holds the drawing inside its border, clear of the title block), the longest wire between two pins | — |
| `SchNet(net, wire_mm=)` | one net's longest wire | — |
| `SchRegion(name, members=, title=, at=, row=, col=, outline=)` | a region: its members, its frame's origin, its cell on the region grid | — |
| `SchPlace(KEY, at= / to=KEY.PIN, pin=, side=, gap= / along= / below=, rotate=, mirror=)` | a pose in its region's frame (the lead anchor's origin is (0, 0)), or a relation | `REF:UNIT` names one unit of a part of several |
| `SchText(KEY, field=, at=, rotate=, justify=, hide=)` | a Reference or Value field's offset | — |
| `SchLabel(net, pin=, side=, stub= / at=, turn=, run=)` | a label at the end of a stub (turned once toward `turn=` for `run=` mm: an L, §17), or on the group's wire at an offset | `at=` (on the wire) replaces the Python label forms; `align=`/`jog=` dropped (no layout used them); `turn=`/`run=` new (§17) |
| `SchPower(net, pin=, side=, stub=, turn=, run=, rotate=)` | a power symbol | `rotate=` 0/90/180/270; Python's signed `jog=` is `turn=` (a side) and `run=` (§17) |

`tools/migrate_board.py` writes `schematic.core.star` from `schematic.core.py`, refusing any keyword the Rust table
does not hold (a `reason=` becomes a comment); the examples carry the converted cores.

### 15.2 The layout (`pcbc-sch`)

No search over whole sheets. `regions` infers regions from the netlist when the core declares none (an
anchor is a part of more than two pins or a connector carrying a signal; a passive hangs off the lowest-degree signal
node; a part on supplies only goes to the anchor its `Path()` station sits beside, else its rail's regulator, else
(several ICs on the rail) the IC the board declares last before it, else the IC of most pins on the rail).
`layout` draws each region in its own frame from its lead anchor: every node's hangers in depth-first order, each at
the first clean candidate (drops on the side the node leans to, then boxes and connectors, then series parts inline),
each candidate committed into an occupancy grid (`occ`, 5.08 mm cells, rollback by mark) and refused unless its wire,
body, fields and the names of its far pins are all clean; a series part only where its far node can still be named,
that name's room then held until the node is drawn. A part with no clean place within reach goes apart near its
node, else under the region's drawing row by row, named at both ends (`sch.drawn_apart`). A pin is named on a wire of its group (labels both
directions), else at the end of a stub past the group's own wire, else across the pin, else (outside a candidate
only) at the end of a stub turned once across to free room (an L, §17); a supply by a power symbol (upright, then
outward, then any side). A supply KiCad wants driven gets a PWR_FLAG on a branch off one of its power
symbols, at a pin, or as an island under the region (§15.4). `pack` places the region frames on the region grid (hubs,
their beside-columns by pin side, tall stacks split outward, lone regions shelf-flowed) and chooses the paper; where
the whole board flowed in shelves as wide as a paper fits a smaller paper than the grid (a board of many hubs), the
flow is the sheet, and where neither fits A0, the one that overflows it least.

**Locks are a fixed point (§16).** A node's hangers are drawn first in the layout's own pass, with the core's pose and
side/gap lines left out, and that pass stands when it names the node and every hanger stands where its line says;
else the lines are applied (a pose tried as the layout's own candidate at its turn), the name last, then first. A
field, label or power symbol line is applied once the region is drawn, over what the layout drew: taken back whole and
replaced when the line's spot is clean, else the layout's stands. So a line copied from gen meets the decision it was
copied from (the first pass never sees it; a name or field never takes part in a candidate), and a line that is not
met is `sch.lock_unmet` at its line, never drawn unchecked. A part drawn apart from its node is `sch.drawn_apart` (a
relation line's, `sch.lock_unmet`).

### 15.3 One writer

The layout's output is a list of primitives (`pcbc_model::prim`: symbol, wire, junction, no-connect, label, rect,
text). `schematic.gen.star` holds one primitive per line after its lock lines; `schematic.kicad_sch` is written from
those lines read back (`emit::gen_prims`), and decompiles to them (`pcbc_kicad::sheet::decompile`, which refuses any
token it does not map): `sch.generator` if either fails. Junctions stand only where three or more ways meet. A core
relation or cell line is written back verbatim (the drawn pose as a comment), an automatic decision as a `# auto:`
comment.

### 15.4 Judged by KiCad, through `pcbc-ext`, as the stage `pcbc_stage::sch` (§16)

`KicadCli` runs `sch export netlist` (kicadsexpr), `sch erc` (JSON) and `sch export svg` in a fresh directory with a
cleared environment, a timeout, and the project's own `sym-lib-table` and `pcbc.kicad_sym`, so no user library is
read and no library warning is raised. Its version is stamped. A missing kicad-cli is `ext.missing`.

- **Netlist.** KiCad's netlist of the sheet must equal the board's, net by net, pad by pad (`sch.netlist`).
- **ERC.** Each item is a fact (`sch.erc`, KiCad's severity). Which nets get a PWR_FLAG follows KiCad's default pin map
  (`eeschema/erc/erc_settings.cpp`, https://gitlab.com/kicad/code/kicad/-/raw/master/eeschema/erc/erc_settings.cpp:
  power output against output, tri-state, open-collector, open-emitter is an error): a supply (its power symbols'
  power input pin) or a signal net carrying a part's power input pin, unless a power output drives it. A supply net a
  part's output drives with no power output is drawn with labels (`sch.supply_as_signal`, a note), since a flag beside
  that output is an ERC error and no flag leaves the power symbols undriven. The remaining warnings are `pin_to_pin`
  between EasyEDA symbols' `unspecified` pins.
- **Readability.** The score is recomputed from the written primitives and the library geometry, never from the
  layout's bookkeeping; with KiCad's SVG every text box is the one KiCad drew. Hard (each a fact,
  `sch.readability`): body overlaps, text collisions, wires through text, parts off the paper, region frames, wires
  over pins, wire overlaps (and junctions where fewer than three ways meet), and the generator's invariants: wire
  crossings, wires through a body, and wires neither horizontal nor vertical. Soft: labels, the longest distance
  between two labels of a net, power symbols and flags, power symbols not upright (any rotation: sideways counts),
  crowded texts, symbols whose library draws their own pin texts over one another (`sch.symbol_text`, a warning per
  library symbol), ambiguous names, the smallest body gap and pairs under 2.54 mm, extent, fill and wire length.

**No all-pairs loops.** Every pair test (score, junctions, group wires) goes through grid bins (`bins.rs`); the smallest
body gap is exact, by a reach that doubles until a gap within it is found. The layout's own index is `occ`.

### 15.5 Measurements (2026-10-31, KiCad 10.0.6, release build, M-series Mac)

`pcbc sch --json`, KiCad's SVG text boxes; c3_usb and node with their converted cores, the others automatic. Python:
the dev tree's `pcbc sch` on the same boards with its `.py` cores, its readability vector as it prints it ("lint" has no
Rust counterpart).

| Board (parts) | Rust: errors / netlist / ERC E,W / hard | Rust: labels, partner mm, power symbols, extent mm, paper | Python: hard / labels, partner, power symbols, extent, paper |
|---|---|---|---|
| blinky (2) | 0 / equal / 0, 2 / 0 | 1, 0.0, 2, 32.7 × 19.8, A4 | 0 / 1, 0.0, 4, 26.2 × 36.9, A4 |
| buck (13) | 0 / equal / 0, 12 / 0 | 5, 42.2, 14, 120.6 × 35.0, A4 | 0 / 5, 41.1, 16, 123.7 × 39.1, A4 |
| c3_usb (19) | 0 / equal / 0, 56 / 0 | 16, 138.1, 52, 75.4 × 210.6, A3 | 0 / 16, 141.7, 32, 183.1 × 139.8, A4 |
| node (31) | 0 / equal / 0, 74 / 0 | 30, 220.0, 69, 236.1 × 151.9, A4 | 0 / 28, 207.4, 50, 260.9 × 160.1, A3 |
| DS2 copy (28), auto | 0 / equal / 0, 30 / 0 | 35, 165.3, 21, 223.7 × 88.3, A4 | — |
| DS2 copy, owner's core | 0 / equal / 0, 30 / 0 | 35, 146.2, 22, 230.0 × 86.1, A4 | 1 (wire AIN3 through the VSS symbol) / 35, 162.2, 23, 311.4 × 87.7, A3 |
| synthetic (252) | 0 / equal / 0, 168 / 0 | 216, 175.8, 248, 766.4 × 303.8, A1 | — |
| waist copy (228) | 24 / differs (8 nets) / 8, 183 / 0 | 343, 643.3, 224, 751.5 × 489.4, A1 | 277 (2 body overlaps, 55 text collisions, 43 wires through text, 177 parts off the paper); netlist differs (LK and RVL_M merged); ERC 3 errors (two PWR_FLAGs beside U_REF's outputs, U_5V's L undriven) / 330, 1301.6, 230, 1974.8 × 287.3, A2 (no core: its `schematic.core.py` places `U_REF` without a unit, which the Python tree itself refuses) |

Time (`pcbc sch`, wall): 0.01-0.20 s for the layout alone (DS2 0.01 s, synthetic 0.08 s, waist 0.20 s); 1.3-1.7 s
with kicad-cli's three runs. Python: 2.9-4.6 s per example, 13 min 14 s on the waist copy. Growth (the ignored `scaling` test): 126 parts 0.04 s, 252
0.08 s, 504 0.18 s, 1008 0.47 s. (Superseded by §16.4: 504 parts now fit A0 with no error; 1008 overflow A0 by a
little, `sch.paper`, and no part is unplaced.) Before round 3: 504 was `sch.paper` (past A0), 1008 also
`sch.unplaced`; a board that size needs hierarchical sheets, which step 3 does not draw.

**The waist copy is not clean.** Eight groups find no clean spot for their name (`sch.unnamed`: R_15.1, R_16.2, R_32.2,
R_37.2, R_45.2, R_48.2, R_66.1, U_ADS.VREFP — the input-filter tangles off J_TAIL and the ADC's reference pin), so
KiCad's netlist splits those eight nets and its ERC finds the eight pins unconnected. No hard readability finding.
VCM and MID (driven by U_REF's op-amp outputs) are drawn with labels (`sch.supply_as_signal`). The soft weaknesses
against the Python sheets: more power symbols per sheet (c3_usb 52 against 32, node 69 against 50: each group of a
rail is named by its own symbol), many not upright (the count includes sideways symbols), and c3_usb drawn tall (A3) where Python drew A4.

## 16. Refutation round 3 (step 3), as fixed

Three refuters ran on 45e7def (logs under the session's `verify/rust3/sch-refute*`, `answers-refute`); every blocker
and major is fixed below with a test that fails under its mutation; §16.5 lists what needs the owner.

### 16.1 The sheet names every net

- **Split nets on crowded boards (blocker).** An RC filter off every pin of a one-sided connector split nets from 16
  pins and left parts out from two stages (the waist copy's eight split nets are this pattern, off J_TAIL). Causes and
  fixes: a series part was placed where its far node could never be named, so `try_hang`/`try_free` now place it only
  where a name for that node has room, and hold that room (`Kind::NameRoom`, with the air a name keeps) until the
  node is drawn; a part with no clean place within reach goes under the region's drawing, row by row, named at both
  ends, instead of being left out; a name-first pass no longer emits a stale `sch.unnamed` for a group its hangers name
  later (unnamed is decided once, at the end of the region). Every part drawn apart is `sch.drawn_apart` (an automatic
  run used to say nothing). Tests: `an_rc_filter_off_every_pin_names_every_net_and_places_every_part` (16 pins × 1, 2,
  4 stages; a 40-pin header × 2), `kicad_reads_an_rc_filter_on_every_pin_as_the_boards_netlist`.
- **The waist copy** goes from 8 split nets (24 errors) to 1: `U_ADS.VREFP`, a pin whose label band above its wire is
  taken by its neighbours' AGND symbols at 2.54 mm on either side (open, §16.5).

### 16.2 Locks: checked, and a fixed point

- **Dirty locks (major).** `SchLabel`/`SchPower` lines were drawn unchecked outside a candidate (one shorted S2_0 into
  S2_1, every fact `at=None`). Names and fields are now applied after the region is drawn: a line equal to a drawn
  name marks it locked; one that differs takes back its group's name whole (boxes, point, stub) and is drawn checked
  (`try_label`/`try_power`, an on-wire label only on the group's wire), else the layout's name stands and the line is
  `sch.lock_unmet` at its line. A pose line is tried as the layout's own candidate at its turn (a wired tap when it is
  one, else apart), else unmet at its line; poses are no longer held from the start. Tests:
  `a_dirty_lock_is_unmet_at_its_line_and_the_sheet_stays_clean`, `a_lock_that_differs_moves_its_object_and_the_line_is_named`.
- **The fixed point on the waist copy (major, two refuters).** A line applied inside a pass that was later drawn again
  changed what that pass accepted. A node's first pass now leaves the core's pose and side/gap lines out; names and
  fields never take part in a candidate. Measured (`verify/rust3/fix3/fp_*.log`, the refuter's harness): the waist copy,
  all 1302 lines together, 300 to 400 alone and 40 to 60 random subsets per run, three runs: no sheet changed; the
  examples and both DS2 runs: none. The only differences left are an automatic relation of a part drawn apart pasted
  as a line, which is then `sch.lock_unmet` where the automatic run says `sch.drawn_apart` (same sheet). Test:
  `gen_lines_on_a_crowded_board_are_a_fixed_point` (a 40-pin header × 2 and a 16-pin module × 2: all lines, 12 random
  subsets, each pose of a part drawn apart alone; it fails with the lines applied in the first pass).
- **A diagonal wire** is now a hard invariant (`wire_diagonal`) and the layout's own `add_wire` refuses to be silent
  about one (`sch.generator`).
- **Converted cores' unmet lines (major).** `along="C_MCU.1", side="bottom"` asks for a side U1.3V3's wire does not
  offer (it runs left: a part on it goes up or on in line). Such a side is now `sch.lock_unmet` naming the sides the
  wire offers, and the part still hangs on the wire; the c3_usb and node cores drop the side and are met (test:
  `every_example_draws_with_no_error_and_no_hard_finding` now asserts no `sch.lock_unmet`;
  `a_side_the_node_does_not_offer_is_unmet_and_the_part_still_hangs_on_the_wire`). The owner's DS2 core keeps its
  two unmet lines (§16.5).

### 16.3 One stage, one judge

`pcbc-stage` (§2) holds the sheet stage: `sch::run` loads, draws, has KiCad judge through `SheetJudge` (`KicadCli`
implements it), writes gen's readability line from the final score (KiCad's text boxes when it judged), and replaces
`layout/<board>/`'s five files whole (`files::replace_whole`: staged, the previous result to `.pcbc/sch/prev/`, a run
with no error kept as `.pcbc/sch/ok/`); the stamp's options record `kicad`. The CLI prints the run; the KiCad tests
call `sch::judge` (no copy). Tests: `the_stage_replaces_its_files_whole_and_stamps_its_options`,
`gens_readability_line_is_replaced_by_the_final_one`.

### 16.4 Packing, readability, structure

- **Banks and packing (major).** Every channel's decoupling caps went to U0 (the IC of most pins on the rail), which
  overflowed A0 at 504 parts. With several ICs on a rail and no regulator, a cap now goes with the IC the board
  declares last before it; where the board flowed in shelves fits a smaller paper than the grid, the flow is the sheet.
  Test: `a_board_of_many_channels_keeps_each_channels_caps_and_fits_its_paper` (504 parts: A0, no error).
- **`pcbc lang` (major).** `SchRegion(at=)` is where the lead anchor stands, not the box's corner (test:
  `a_regions_at_is_where_its_lead_anchor_stands`); paper lists A0; `mirror=`/`justify=` take `None`; every `at=` says
  x right, y down.
- **Readability.** KiCad overprints pin texts inside some library symbols (KT-0603R's A/K, LMV321's GND/V+/OUT,
  TYPE-C-31-M-12's numbers): counted and named per library symbol (`sch.symbol_text`, a warning: the layout cannot move
  them). A power symbol's name keeps a grid step from another net's wire (DS2: VSS 0.3 mm over a GND junction).
  `COLLIDE_MM2` cites the Python tree's lint.
- **Structure.** Candidate state is one `Saved` (the pin groups an undoable union-find, `groups.rs`); occ and bins
  share one cell index; `G` is `GRID_MM`; the corridor cap is `SHEET_WIRE_MM`; region overlaps and the score's wire
  groups go through bins; the layout's header says depth first and how locks apply.

### 16.5 Open, for the owner, with the facts (answered 2026-11-01: §17)

1. **U_ADS.VREFP on the waist copy.** Its label stands above its wire, and the AGND symbols its neighbours (pins 23,
   25) carry at 2.54 mm take that band for the first 11 grid steps out; holding every hung signal pin's name room from
   the start names VREFP but then leaves two supply pins (AVDD1, pin 57) unnamed. A layout with bent stubs (or the
   owner's lock on VREFP) would clear it; which does the owner want?
2. **The owner's DS2 core** (`schematic.core.py` converted): line 25 `SchPlace("C5", to="U1.DVDD")` finds no clean
   spot on DVDD's wire (DRDY's wire to R5 above it and AVDD's to C4 below it run past the wire limit), and line 26
   `along="C5.1", side="bottom"` follows it apart. Both are `sch.lock_unmet` at their lines. Keep, move C5 to
   `to="U1.DVDD", gap=` past R5, or let the layout choose?
3. **Library symbols that overprint their own pin texts** (`sch.symbol_text`): accept JLC's EasyEDA symbols as they
   are, or redraw them (the symbol is part of the part's input)?
4. **Fab rows for other references.** JLC04161H-7628's rows hold over the 0.2104 mm prepreg only; a pair referenced
   to In2.Cu now needs `gap_mm=` (or a row from JLC's calculator for that geometry).
5. **The cost of the name air.** A power name a grid step clear of other nets' wires moved node's R_EN (drawn apart)
   and made its sheet A3 where it was A4; a smaller air keeps A4 and lets DS2's misreading back.

### 16.6 Measurements (2026-10-31, KiCad 10.0.6, release build, M-series Mac)

`pcbc sch --json` with KiCad, wall time of the run (`verify/rust3/fix3/measure.txt`); c3_usb and node with their cores,
DS2 both ways, the rest automatic. "Apart": parts drawn apart from their node (`sch.drawn_apart`).

| Board (parts) | errors / netlist / ERC E,W / hard | labels, partner mm, power symbols, extent mm, paper | apart, unmet | time |
|---|---|---|---|---|
| blinky (2) | 0 / equal / 0, 2 / 0 | 1, 0.0, 2, 32.7 × 19.8, A4 | 0, 0 | 2.0 s |
| buck (13) | 0 / equal / 0, 12 / 0 | 5, 42.2, 14, 120.6 × 30.7, A4 | 1, 0 | 1.4 s |
| c3_usb (19) | 0 / equal / 0, 56 / 0 | 16, 139.0, 51, 77.9 × 210.6, A3 | 0, 0 | 1.4 s |
| node (31) | 0 / equal / 0, 74 / 0 | 30, 219.2, 68, 236.1 × 151.9, A3 (was A4: §16.5 item 5) | 1, 0 | 1.4 s |
| DS2 copy (28), auto | 0 / equal / 0, 30 / 0 | 35, 165.3, 21, 223.7 × 89.1, A4 | 1, 0 | 1.4 s |
| DS2 copy, owner's core | 0 / equal / 0, 30 / 0 | 35, 146.2, 22, 230.0 × 86.1, A4 | 0, 2 | 1.4 s |
| synthetic (252) | 0 / equal / 0, 168 / 0 | 216, 154.7, 228, 742.3 × 281.0, A1 | 36, 0 | 1.7 s |
| synthetic (504) | 0 / equal / 0, 336 / 0 | 432, 1092.6, 456, 1124.5 × 434.6, A0 | 72, 0 | 2.0 s |
| waist copy (228) | 3 / differs (VREFP) / 1, 182 / 0 | 344, 644.0, 222, 755.3 × 453.9, A1 | 69, 0 | 1.8 s |
| 16-pin header, RC each (33) | 0 / equal / 0, 0 / 0 | 42, 40.5, 16, 72.5 × 143.0, A4 | 10, 0 | 1.4 s |
| 40-pin header, 1 RC (81) | 0 / equal / 0, 0 / 0 | 120, 60.8, 40, 100.4 × 172.4, A3 | 40, 0 | 1.5 s |
| 40-pin header, 8 RC (641) | 0 / equal / 0, 0 / 0 | 494, 311.2, 320, 336.1 × 351.6, A2 | 134, 0 | 2.3 s |

Layout alone (the ignored `scaling` test): 126 parts 0.04 s, 252 0.06 s, 504 0.13 s (A0, no error), 1008 0.26 s
(`sch.paper`: 12 parts past A0's border; no part unplaced). A board past A0 needs hierarchical sheets, which step 3
does not draw.

## 17. The owner's answers (2026-11-01), as built

The owner answered §16.5 with "go". Each answer, what it became, and its test (each test fails under the mutation
named; logs under the session's `verify/rust4/owner-answers/`).

1. **A boxed-in name takes a turned stub, not a lock line (§16.5 item 1).** Answer: the layout bends short wire stubs
   to reach free room, generically, on any board. It became: a name's stub may turn once (an L). The first leg runs out
   along the pin's line one to 11 pitches past the group's own wire, then the stub turns either way across it and runs
   2.54 to 27.94 mm in 1.27 mm steps. Every point is on the grid and every leg is horizontal or vertical, and each leg is
   clean in `occ`: never through a body, a text, a pin line or another net's wire, with the air every box keeps. A
   label at the end still reads out (`side=`); a power symbol stands upright, else pointing out, else on along the
   turn. The shortest wire comes first, after every straight and across-the-pin stub, and **only outside a candidate**
   (an anchor's free pin, the region's last pass over its unnamed groups, a PWR_FLAG). It is never part of the name
   test a candidate makes (a series part's far node, a part apart, a node's pass). So a sheet whose every group is named
   straight is drawn exactly as before. The vocabulary: `SchLabel`/`SchPower(…, stub=, turn=, run=)`, where `turn=` is a
   side across `side=` and `run=` is mm on the grid, both or neither, never beside `at=` (else `sch.anchors`). gen writes
   the line, and the line applies like any name line: the fixed point and the dirty-lock rule of §16.2 are unchanged.
   Tests:
   - `a_pin_whose_straight_name_room_is_taken_is_named_at_the_end_of_a_turned_stub` (`common::boxed_pin_board`, the
     VREFP pattern: a signal pin between two pins of a ground whose long name takes its label's band, 0.01 mm box to
     box, out past the straight stub's reach, and whose symbols close the stubs across the pin). It checks the L
     (`stub=7.62, turn="bottom", run=2.54`), that every gen line together and the turned line alone are a fixed point,
     and that a turned line through P1's symbol is `sch.lock_unmet` at its line with the layout's name standing. With
     turns disabled it fails: `sch.unnamed J1.P2`.
   - `a_turned_stub_names_only_what_no_straight_stub_can` (the RC boards x1). Tried inside candidates, turns reshape
     them: rc x1 draws `SchLabel("S4_1", pin="R4_0.2", …, turn="top", run=2.54)`, and the 40-pin header x8 gained 7
     parts apart.
   - `a_turned_stub_is_both_keywords_across_its_side_on_the_grid` (`pcbc-lang`).
   - `kicad_reads_a_turned_stub_as_the_boards_netlist`: KiCad joins the two legs, the netlist is equal and the ERC is
     clean.

   **What the waist copy needed.** Measured again at f23e2e6, its one split net is not VREFP but ADS_RESET at
   `J_SALEAE.P39`, and turned stubs alone do not name it. P39 sits between P38's and P40's DGND symbols, and every way
   out of its row was closed by the V3V3 name of R_106. R_106 is BUTTON's pull-up, drawn apart before P39's node, and
   its name stood about 0.7 mm from P39's held way out. The cause is a defect in the held way out (`Kind::Reserve`: the
   wire to come, padded 0.6 mm). A box only had to stay off that band, so a power name could stand inside the NAME_AIR
   it keeps from a wire (§16.4), and when the wire came it was not clean. **Fix:** a box keeps from a held way out the
   air it keeps from the wire that will run there (`Occ::rect_clear`; the reserve now carries its segment). Test:
   `a_held_way_out_keeps_the_air_of_the_wire_it_holds`, which fails with the check removed. Attribution, without KiCad
   (`attribution.txt`): turns alone leave P39 split; the air alone names it (0 errors, 67 parts apart); both together
   draw the same sheet as the air alone, with no L on the waist.
2. **The owner's DS2 core lines 25-26** (`SchPlace("C5", to="U1.DVDD")`, `SchPlace("C6", along="C5.1",
   side="bottom")`) are dropped on the copies: the scratchpad's `sch/ds2/schematic.core.py`, and the measuring copy's
   `.py` and converted `.star`. **The owner applies the change to his own file himself.** No Rust test fixture holds
   them. The Python tree's own tests hold them for the Python sheet (`tests/test_sch_sets.py:767-768`,
   `tests/fixtures/ds2_addon.baseline.py:106-107`) and are left as the reference. Measured with the lines dropped (the
   same at f23e2e6 and now): the sheet is clean (netlist equal, ERC 0 errors and 30 warnings, hard 0). The layout draws
   C5 apart itself (`sch.drawn_apart`: no clean spot on DVDD's wire) and hangs C6 at the far end of DVDD's wire. The
   owner's line 31, `SchPlace("R5", to="U1.GPIO2/~{DRDY}")` (line 29 once the two lines are gone), becomes
   `sch.lock_unmet`: R5 is drawn apart and named at both ends. This is open (§17.2).
3. **Library symbols that overprint their own pin texts** are accepted as JLC/EasyEDA supply them. `sch.symbol_text`
   stays a warning. Test: `a_library_symbol_that_overprints_its_own_pin_texts_is_a_warning` (node's LMV321; it fails
   when the fact is an error).
4. **A pair referenced to anything but the adjacent plane needs `gap_mm=`** (`pair.row_geometry`): kept, and no gap is
   guessed. Test: `a_pair_takes_the_profiles_row_only_over_the_geometry_it_was_solved_for` (`pcbc-compile`, unchanged).
   F.Cu over In1.Cu takes the row's 0.2332 mm. F.Cu referenced to In2.Cu is the error, with no width credited.
5. **A power name keeps a grid step from other nets' wires** (NAME_AIR 1.27 mm), even though node goes to A3: kept.
   Test: `a_power_name_keeps_a_grid_step_from_another_nets_wire` (`occ`: 0.5 and 1.2 mm are refused for a power name
   and clean for a label; it fails with NAME_AIR equal to TEXT_AIR).

### 17.1 Measurements (2026-11-01, KiCad 10.0.6, release build, M-series Mac)

`pcbc sch --json` with KiCad (`measure_new.txt`; f23e2e6 on the same copies: `measure_head.txt`). The DS2 core has
lines 25-26 dropped in both runs. **gen is byte-identical to f23e2e6** for blinky, buck, c3_usb, node, DS2 both ways,
the 252- and 504-part synthetic boards and the three RC boards (`gen_identical.txt`). Wall times are not comparable:
the machine's load average was 50-130 during the runs. The layout's CPU time (`--no-kicad`, user+sys,
`cpu_final.txt`) is unchanged: waist 0.51 → 0.52 s, 504 parts 0.37 → 0.34 s, the 40-pin header x8 0.86 → 0.86 s.

| Board (parts) | errors / netlist / ERC E,W / hard | labels, partner mm, power symbols, extent mm, paper | apart, unmet, turned |
|---|---|---|---|
| blinky, buck, c3_usb, node | unchanged from §16.6 (identical gen) | unchanged | unchanged, 0 turned |
| DS2 copy (28), auto | 0 / equal / 0, 30 / 0 | 35, 165.3, 21, 223.7 × 89.1, A4 | 1, 0, 0 |
| DS2 copy, owner's core less 25-26 | 0 / equal / 0, 30 / 0 | 36, 142.2, 21, 228.7 × 86.0, A4 | 1 (C5), 1 (R5), 0 |
| synthetic (252) | 0 / equal / 0, 168 / 0 | 216, 154.7, 228, 742.3 × 281.0, A1 | 36, 0, 0 |
| synthetic (504) | 0 / equal / 0, 336 / 0 | 432, 1092.6, 456, 1124.5 × 434.6, A0 | 72, 0, 0 |
| **waist copy (228)** | **0 / equal / 0, 182 / 0** (f23e2e6: 3 / differs (ADS_RESET) / 1, 182 / 0) | 343, 644.0, 222, 755.3 × 453.0, A1 | 67 (was 69), 0, 0 |
| 16-pin header, RC each (33) | 0 / equal / 0, 0 / 0 | 42, 40.5, 16, 72.5 × 143.0, A4 | 10, 0, 0 |
| 40-pin header, 1 RC (81) | 0 / equal / 0, 0 / 0 | 120, 60.8, 40, 100.4 × 172.4, A3 | 40, 0, 0 |
| 40-pin header, 8 RC (641) | 0 / equal / 0, 0 / 0 | 494, 311.2, 320, 336.1 × 351.6, A2 | 134, 0, 0 |
| boxed pin (`boxed_pin_board`, 2) | 0 / equal / 0, 0 / 0 (f23e2e6: 3 / differs / 1, 1) | 2, 32.1, 2, 58.1 × 39.2, A4 | 0, 0, 1 |

### 17.2 Open, for the owner, with the facts

1. **The DS2 core without lines 25-26** leaves the owner's line 31 (R5 to `U1.GPIO2/~{DRDY}`) unmet, and the layout
   draws C5 apart. Before, C5's and C6's lines were the unmet ones. Pin 14 (DRDY) lies between TX (15), with R4 and
   its texts on its wire, and DVDD (13), whose wire the layout runs out to C6. The fact says R5 found "no clean spot on
   a wire from U1.GPIO2/~{DRDY}". Keep the R5 line (it is `sch.lock_unmet`, a warning, and the sheet is clean), drop
   it, or give C6 a line?
2. **The VREFP band is closed by 0.01 mm.** A label's box above its wire meets a neighbour's power name a pitch above
   by 0.01 mm (the label's 1.75 mm above its wire against the name's half height of 0.8 mm at 2.54 mm), so that band
   counts as taken all along the name. The boxes are the layout's model of KiCad's stroke font (`font.rs`), so the two
   texts would touch. No change was made: this is a fact for the owner, not a tolerance to add.

## 18. Step 4: the placement, as designed

Written 2026-11-01 from three independent designs (AI-first, physics-first, validation/structure-first) for the
place stage. Where they disagreed this records the choice and the reason (direction §0: the physics spec is the main
input, every enforced number is a physics requirement with its source, a cited fab limit or an owner preference in
direction.md, a missing input is a fact, errors are facts). Builder A builds the core (§18.1-§18.8); builder B builds
the silk reference designators, the orientation marks, the examples cut to intent, the goldens and the fast test tier
on the seams §18.9 names.

### 18.1 Crates

- **`pcbc-physics`** (new, pure, std only): the formulas, each a pure function with its citation and its known-answer
  tests. `ampacity`, `clearance` and `impedance` move here from `pcbc-compile/src/physics/` (compile keeps
  `crate::physics` as a re-export, so no call site changes), and `inductance` is the port of `inductance.py` with every
  known answer of `docs/inductance.md`. One home: place (step 4) and verify (step 6) call the same `loop_inductance`;
  place hands it planned conductors, verify hands it copper. Python's 45-digit `decimal` fallback of the Hoer-Love sum
  becomes a double-double (about 32 digits) evaluation of the same 64 terms with its own cancellation estimate; past it
  the function returns `OutOfRange` with the fact, never a number (no new dependency).
- **`pcbc-place`** (new, pure: no I/O, no environment, no process). Input: the design, the compiled record, the layout
  core, the fab profile. Output: the placement (every part's pose, the outline, fiducials, keepouts), its primitives,
  facts, verdicts and the gen text. Modules: `geom` (nm integers, the 0.05 mm grid, quarter turns, rectangles, the
  spatial index), `foot` (a part's courtyard, pads and body per quarter turn), `scene` (placed items in the index),
  `bind` (core lines against the circuit), `schedule`, `resolve` (locks, box terms, edge docking), `attach` (`to=`),
  `objective` (the trait and the physics objective), `loops` (decap and declared loops as conductors), `outline`
  (declared or derived, fiducials), `moves` (the move engine), `emit` (gen lines and board primitives), `verdicts`.
- **`pcbc-model`** gains `layout.rs`: `LayoutCore` (the decisions), `Pose`, and `board::BoardPrim` (one value per
  KiCad board primitive, every field explicit). `PartDef` gains `footprint: Option<FootprintGeom>` (courtyard box, body
  box, the footprint's own text for the writer), filled by `pcbc-lang` when the part loads (rule 4: only `pcbc-lang`
  reads files). `Fab(assembly=)` gains `fiducials={copper_mm, mask_mm, count_min, edge_min_mm, source}` (§18.5).
- **`pcbc-kicad`**: `footprint.rs` reads the courtyard (`F.CrtYd`) and body (`F.Fab`, else the courtyard) boxes;
  `board.rs` writes the placed `.kicad_pcb` (footprints from the parts' `.kicad_mod` with pads on their nets, the
  outline on `Edge.Cuts`, keepouts as rule areas, no copper) and decompiles it back to the same primitives; `dru.rs`
  writes the `.kicad_dru` placement owns.
- **`pcbc-lang`**: `layout.rs` (`layout.core.star` beside the board, its own read log, `Mode::LayoutCore`,
  `Role::Layout`); the statements in the one table, so `pcbc lang` lists them; `lang.layout_in_board`,
  `lang.board_in_layout`, `lang.schematic_in_layout`, `lang.layout_in_schematic`.
- **`pcbc-ext`**: `KicadCli::pcb_drc(files, parity) -> DrcReport` (KiCad's JSON report: violations, unconnected
  items, schematic parity).
- **`pcbc-stage`**: `place::run` (load, check, compile, place, judge, replace whole, stamp) and `place::judge` through
  `trait BoardJudge` (KiCad implements it), mirroring the sheet's `SheetJudge`.
- **`pcbc-cli`**: `pcbc place board.star [--json] [--no-kicad]` prints `pcbc.place/1`.

### 18.2 The vocabulary (`layout.core.star`)

Frame coordinates in mm, x right and y down, one meaning in both outline modes (D2, D3; D1 agreed): a box term is the
courtyard edge at that frame coordinate, never a distance from an outline edge, so a line means the same whether the
outline is declared or derived. `rotate=` is degrees counter-clockwise, 0/90/180/270 (the sheet's word, `SchPlace`).
Each statement checks itself in `pcbc-lang` (span, stable code); what needs the circuit is `pcbc-place::bind`; a
refused line is a fact at its line and placement runs without it.

| Statement | Says | Facts |
|---|---|---|
| `Place(KEY, at=(x, y), rotate=)` | the origin: a lock, never moved (§6) | `place.grid` (names the line and the nearest grid origin), `place.rotate` |
| `Place(KEY, left= or right=, top= or bottom=, rotate=)` | the courtyard's edge on each axis, one term per axis; resolved onto the grid away from the written side (§5d): a lock | `place.anchors` (two terms on one axis, a missing axis, two forms on one line) |
| `Place(KEY, edge=SIDE, left=/right= or top=/bottom= along it, rotate=)` | flush with that side of the outline (declared) or docked as that side (derived), its pads at least the fab's `edge_clearance` inside; along it at the term, else centred on the span of what was placed before it; turned to face out unless `rotate=` | `place.edge_face` (the courtyard reaches equally far past the pads on two sides and no `rotate=`) |
| `Place(KEY, to="REF.PIN", side=, rotate=)` | a relation: the part's pad on that pin's net as near the pin as is legal; `side=` the side of the target it stands on (the sheet's word) | `place.pin_ref`; `place.relation` (no pad on that net, itself), `place.cycle` |
| `Keepout(NAME, box=(x0, y0, x1, y1), no=[…], layers=[…] or "all", edge=SIDE)` | a KiCad rule area; `no=` from KiCad's five words (`footprints`, `tracks`, `vias`, `pads`, `copperpour`), required, no silent set; `edge=` (§21): the board ends at the keep-out's face on that side | `place.keepout`, `place.keepout_edge` |
| `Outline(at=(x, y), width=, height=)` | a declared rectangle, its top-left corner at `at`; with none the outline is derived | `place.outline_twice` |
| `Fiducial(NAME, at=(x, y))` | pins one fiducial (gen writes one per fiducial) | `place.grid` |

One line per key (`place.duplicate`). A physics keyword on a layout statement is `lang.keyword_elsewhere` naming the
board file; a board statement in the core is `lang.board_in_layout`, a layout statement in the board
`lang.layout_in_board`.

**Dropped, each with its census** (four examples, four declared fixtures, the DS2 copy, the waist copy):
`position="absolute"` (every Place wrote it: it carried nothing); `from_box="origin"` (the waist's 5 lines are `at=`);
`margin*`, `%`, `auto`, `style=`, `parent=`, `transform=`, `padding`, Place `width/height`, `Region` (no use); a
centred box (`top=0, bottom=0, margin auto`: only the declared fixtures, rewritten to the term it resolves to);
`gap=` (no use, and a courtyard gap is a number, audit #58), `overhang=` (no use), `locked=` (every core Place is a
lock; the writer locks them in KiCad), `reason=` (a comment), `layer=`/back side (§4c: no back silk, no back CPL),
`toward=` (becomes `side=`), `rot=` (becomes `rotate=`, `-90` becomes `270`), `Omit` and copper (step 5), mounting
holes and slots (no board has one; a mounting hole is a part with a KiCad `MountingHole_*` footprint, placed by
`Place`, and a slot gets a statement when a board needs one). `tools/migrate_board.py` writes `layout.core.star` from
`layout.core.py`, refusing what the table does not hold.

### 18.3 The algorithm (one pass, a fixed point by construction)

1. **Footprints** per quarter turn, in nm: the courtyard box (`F.CrtYd`; none: `place.no_courtyard`, a warning, and
   the pads' copper box stands in, said in the fact), the pads with their copper.
2. **Bind** each core line to the circuit; resolve every lock (`at=`, box terms) and every keepout up front: they are
   fixed for everyone's legality.
3. **Schedule σ**, from the circuit and the core's relations only, never from whether a line is a lock (D1/D3's Rule
   F): parts by pad count descending then reference, each `to=` part after its target, each decap straight after a
   load of its rail (§23 #31), fiducials last.
4. **In σ**, each part takes its pose. Legality is judged against every fixed item (every lock, every keepout, every
   part placed earlier, the outline's fixed sides, every pad at least `edge_clearance` inside them); the objective
   counts only what is earlier in σ. So a gen line pasted into the core only removes candidates the run had already
   passed over and changes no objective: the argmin is unchanged (proved by the test that pastes every gen line, each
   alone and random subsets, on every example).
   - A lock takes its pose (`place.overlap` if it overlaps an earlier fixed item, `place.outside` past a declared
     outline).
   - An edge part docks: rotation from its face; along at its term or centred; across, starting at the farther of the
     earlier items' side and every earlier pad plus `edge_clearance`, rounded outward to the grid, then stepping out one
     grid step at a time until legal (derived); flush at the declared side, stepping in until legal (declared). Its
     `to=` children are shaped with it alone and docked with it rigidly (B.2), so a connector keeps its satellites.
   - A `to=` part takes the best legal candidate around its target pin (its pad on the net outside the target's
     courtyard, on the side the pin faces or `side=`), by the objective with the relation's distance first.
   - Any other part (the generator's draft, §0.4) takes the best legal candidate in rings of grid steps around the
     pads of earlier parts it shares a net with, four turns; a ring stops when the objective's lower bound at its radius
     cannot beat the best found (no `_STEP`/`_REACH`, audit #62-63). A part with no earlier neighbour goes to the first
     legal spot beside what is placed, `place.unanchored` (a note).
   - No candidate anywhere: `place.no_spot`, naming every obstacle by how many candidates it blocked (§7b), and the
     part is not placed.
5. **Outline.** Declared: as written. Derived: sides with edge parts fixed at their outer line, sides a keepout reaches
   at least as far as every courtyard fixed at its face, the others the box of courtyards, keepouts, pads plus
   `edge_clearance`, and fiducials plus their cited clearance, rounded outward to the grid. No routing allowance
   (audit #64): the free sides are provisional, and step 5 grows them to its copper.
6. **Fiducials** (§18.5), then **verdicts**, **gen**, **board**, and KiCad's judgement (§18.7).

### 18.4 The objective and the physics

```rust
pub trait Objective {                                   // step 5's router implements it (as built, §22.3)
    fn name(&self) -> String;
    fn tiers(&self) -> Vec<String>;                     // the tiers' names, in order (the record states them)
    fn score(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Score; // earlier in σ only
    fn bound(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Option<Score>; // a lower bound
}
pub struct Score(pub Vec<f64>);                         // lexicographic over the objective's own tiers
pub trait MakeObjective { fn make<'p>(&self, cx: &Context<'p, '_>) -> Box<dyn Objective + 'p>; } // Input::objective
```

Compared tier by tier, so no weight is invented: the `to=` relation's pad-to-pin distance (the AI's decision first);
how many budgets the candidate breaks; the sum of measured/limit - 1 over them; the decap loops' nH with no budget;
the length bound of budgeted paths; airwire length, a tie-breaker. **Airwire is an engine objective, never an enforced
number**: the JSON says so on every placement.

- **Decap loops.** A capacitor (`device=capacitor`) between a `Power()` net with a `Rail()` and a ground: its loop is
  the load pad on the rail (a pad of an `ic`/`transistor` part whose pin's role is `power_in`, `power_out` or not
  stated) → the cap's rail pad → its ground pad → the load part's ground pad nearest it. The candidate's loop is the
  least over the earlier load pads. Conductors: an octile bar between each net step's pads at the compiled link width
  (else the fab's `track_min`) and outer copper thickness, the cap a bar between its pads (its ESL is the datasheet's,
  not counted, and the record says so), and a via of the profile's at each ground pad down to the ground net's declared
  `Plane` with image return over it (no plane: the ground step is a surface bar and the loop closes in free space).
  `pcbc_physics::inductance::loop_inductance` evaluates it.
- **Budget.** L ≤ ΔV·Δt/ΔI: compile derives `max_nh = ripple_mv · step_ns / (1000 · step_a)` per rail (`Derived`,
  the formula and its three inputs) or `NotDerived` naming the missing fields; a declared `Loop(max_nh=)` is its own.
  None of the examples declares `ripple_mv`/`step_a`/`step_ns`, so their drafts minimise nH and judge nothing.
- **Lengths.** A `Path(length_mm=)` with stations, a `Pair`'s or `Bus`'s `length_mm=` on members of two pads: the
  octile distance between consecutive stations is a true lower bound on 0/45/90 copper (§5d).
- **Verdicts place writes.** A length whose lower bound already exceeds its budget: `fail` at stage `place`, checker
  "pcbc octile lower bound", with `place.length_bound` (an error). Otherwise the bound is evidence and the verdict stays
  `not_checked` at its stage. A loop's estimate is evidence on its `not_checked` verdict (verify judges copper); an
  estimate over its budget is `place.loop_over_budget` (a warning, with both numbers): the placement model is no sound
  bound either way (§18.10 question 3).

### 18.5 Fiducials, grid and outline numbers

Fiducials come from the fab profile, cited: JLC's "How to add edge rails/fiducials for PCB assembly order"
(https://jlcpcb.com/help/article/how-to-add-edge-rails-fiducials-for-pcb-assembly-order, read 2026-11-01): "The
recommended diameter of a fiducial marker is 1 mm", "The solder mask opening should be twice the diameter", "Three to
four fiducial markers should be placed along the board edges", "a minimum clearance of 3.35 mm from the board edge,
including the fiducial keep-out area". `Fab(assembly={…, "fiducials": {"copper_mm": 1.0, "mask_mm": 2.0, "count_min":
3, "edge_min_mm": 3.35, "source": …}})`; the footprint is KiCad's `Fiducial_1mm_Mask2mm`, vendored under CC-BY-SA 4.0
like the passives. A profile with none: no fiducials and `place.no_fiducial_rule` (a warning). Fewer free spots than
`count_min`: `place.fiducial_spots` (a warning: the page says they "are often added on edge rails as well", §18.10
question 4). Candidates: the placement box's corners, then its edge middles, centres `edge_min_mm` inside it, each
stepped inward on the grid until its courtyard is legal; a derived outline's free sides then grow to keep every centre
`edge_min_mm` inside.

Every other number, classified:

| Number | Was | Now |
|---|---|---|
| 0.05 mm grid, 90 degree steps | §5d | owner preference (direction §5d) |
| courtyard `GAP` 0.2 mm (audit #58) | rule of thumb | dropped: courtyards may not overlap (KiCad's courtyard rule, `courtyard_clearance` 0); §18.10 question 1 |
| `EDGE_CLEAR` 0.3 mm (#59) | duplicate | the profile's `edge_clearance_mm` (JLC 0.2, cited §12.3) |
| `DECAP_MM` 2.5 / `DECAP_NEXT_MM` 5.0 (#55-56) | rule of thumb | dropped: the loop budget (§18.4) |
| `EDGE_MM` 1.0 (#60), `_STEP` 0.25, `_REACH` 8, laterals 4 (#62-63) | engine | dropped: the edge is a decision; the search is bounded by the objective's lower bound |
| fanout lanes (`pass_mm`) | engine | dropped from step 4: routing room is step 5's router objective |
| derived-outline room (#64) | engine | none: the free sides are provisional until step 5 |
| `FID_INSET` 4.0, `FID_HALF` 1.25, 3 fiducials (#61) | uncited | JLC's 3.35 mm, 1 mm / 2 mm, three (above) |
| §4c 0.40 mm ink, 0.20 mm clearance, 1.0 mm reach, 0.2 mm "nearer", 3.0 mm ownership | direction §4c | owner preferences written in direction §4c (builder B); the 0.20 mm over the fab's 0.15 is §18.10 question 5 |

### 18.6 Relations and the move engine

`moves::move_part(input, key, to: Pose, accept: &[key]) -> Result<Moved, Vec<Fact>>` (`pcbc tool move` is step 8):
the named part's line becomes `Place(KEY, at=, rotate=)` (a `to=` part's relation is dropped, and the report says
so), placement runs again, and the report lists every item whose pose changed with its delta: the part, the parts hung
on it by `to=` (they follow), and the knock-on of generated items (the derived outline's sides, fiducials, edge-docked
parts, the draft parts). A lock the moved part would overlap is moved only when `accept` names it (to the nearest
legal grid pose, reported); otherwise the move is refused with `move.needs_accept` naming each such lock (§0.7).

### 18.7 Outputs and the judge

- `layout/<board>/placed/`: `layout.gen.star` (one line per decision, then one primitive per line), `layout.kicad_pcb`
  (written from gen's primitive lines read back, decompiling to them: `place.generator` if either fails),
  `layout.kicad_dru`, `layout.kicad_pro`; replaced whole (`files::replace_whole`, stage `place`) and stamped (the
  check/compile reads, the layout core's read log, every `.kicad_mod`, kicad-cli's version, the options).
- gen's decision lines: a lock or a relation line verbatim, the pose as a comment; an edge part's line with its resolved
  along term; a draft part `Place(KEY, at=, rotate=)  # auto`; the outline (`Outline(at=, width=, height=)  # derived`),
  keepouts, fiducials. Any set of them pasted into the core is a fixed point.
- KiCad judges through `pcbc-ext`: `kicad-cli pcb drc --format json --severity-all --schematic-parity` on the board,
  the sheet (`pcbc sch`'s, named for the project), the project library and the generated `.kicad_dru`: courtyard
  overlap, silk to mask/edge/silk, edge clearance, hole clearance, each item a fact (`place.drc`, KiCad's severity);
  each parity item `place.parity`; unconnected items are counted, never facts (no copper yet: route's). The footprint
  `path` is the sheet symbol's uuid (`pcbc_model::uid`, one function for both stages).

### 18.8 Scale

No all-pairs loops: one uniform-grid index of courtyards, keepouts and pads (`pcbc-place::geom::Bins`, nm); every
candidate's legality and every objective term looks up neighbours. Measured on the four examples, the DS2 copy, a
252-part synthetic board and the waist copy (§19 when built).

### 18.9 Seams for builder B

- Silk references and §4c marks: `BoardPrim::Text`/`Circle`/`Poly` on `F.SilkS` exist in the model and the writer;
  `pcbc-place::emit::Silk` is the empty pass the stage calls after fiducials (references hidden in the library position
  until it lands); the vocabulary leaves `Ref(...)`, `Circle(...)`, `Poly(...)` for B to add.
- Examples cut to intent: the converted cores are `tools/migrate_board.py`'s output; trimming them is a core edit.
- Goldens: `pcbc_place::place` is pure and the gen text deterministic; a golden test regenerates from copies.
- Fast tier: the KiCad tests are `#[ignore]`-free but skip when `PCBC_KICAD_CLI`/`kicad-cli` is absent; B splits the
  tiers.

### 18.10 Owner questions, with the default the build proceeds on

1. **Courtyard gap.** Default: courtyards may not overlap and nothing more (IPC-7351 courtyards already hold the
   assembly excess; KiCad's own rule). Python held 0.2 mm (#58, uncited). Want an assembly gap in the profile?
2. **Edge face.** Default: an edge part faces the side its courtyard reaches farthest past its pads; a tie is
   `place.edge_face` unless `rotate=` is written. Should `part.star` declare the mating side instead?
3. **Verdicts from the placement model.** Default: place writes `fail` only for a length whose octile lower bound
   exceeds its budget; loop estimates are evidence and a warning. Should a loop estimate over budget stop the build?
4. **Fiducials on the board or on the rails.** Default: on the board, from the profile's cited numbers; too few spots is
   a warning. JLC's page also puts them on edge rails (a fab-stage panel).
5. **§4c's 0.20 mm mark clearance** over the fab's 0.15 mm: keep (owner preference) or the fab's number?
6. **The along-edge default.** Default: an edge part with no along term is centred on the span of what was placed
   before it (B.2's rule), written into gen so the AI can pin it.
7. **Load pins with no declared role** (fetched symbols type pins `unspecified`): default, a pad of an `ic`/`transistor`
   on the rail counts as a load and the loop record says the role is not declared.

## 19. Step 4 as built (builder A)

`pcbc place board.star [--json] [--no-kicad]` loads the board, checks and compiles it, reads `layout.core.star` and
`schematic.core.star` beside it (each with its own read log), places the parts (`pcbc-place`), has KiCad judge the
placed board, and replaces `layout/<board>/placed/` whole (`layout.gen.star`, `layout.kicad_pcb`, `layout.kicad_dru`,
`layout.kicad_pro`; the last good run kept in `.pcbc/place/ok/`). It prints `pcbc.place/1`: `facts`, `verdicts`,
`placement` (every part's pose and how it was decided, the outline and why each side stands where it does, the
fiducials, the loops and length bounds measured, airwire stated as an engine objective), `kicad`, `files`, `stamp`.
Logs: the session's `verify/rust4/builder-a/`.

### 19.1 What differs from §18, and why

- **Candidates are walks, not rings.** §18.3 named rings stopped by a lower bound. Built: for each target pad, side,
  turn and own pad, the part starts with its pad on the target pad's line just clear of the target's keep (on the grid
  outward), and walks three ways (on out, either way along the side) to the first free pose, jumping past what blocks it
  (every skipped pose overlaps a blocker). No step, reach or bound constant; a handful of candidates per anchor.
- **Legality is the keep, not the courtyard.** An EasyEDA courtyard is the body (§4c) and its pads stand outside it:
  on the first KiCad run the drafts shorted J1's and U2's pads. A part's keep is its courtyard and every pad's copper
  grown by half the fab's pad-to-pad clearance between parts (JLC 0.15 mm, cited); two disjoint keeps give disjoint
  courtyards (KiCad's courtyard rule) and pads at least that clearance apart (the generated `.kicad_dru`'s
  `pads_of_two_parts`). Box terms and edge lines still read the courtyard as drawn.
- **The edge face is read past the pads' copper**, not past their centre: a JST XH's courtyard is widest along its
  pins, so the centre metric tied left and right; past the copper its mating side wins (2.55 mm against 1.6 mm).
- **Docking starts past every lock**, as well as past what is earlier (node's U2 lock stood below J1's first line).
  A lock pasted from gen stood inside the line, so the start never passes where the group docked: Rule F holds.
- **Fiducials grow the free sides.** On a fixed side a candidate stands the inset inside; on a free side it stands just
  outside everything placed and the side grows to keep the inset. Pasting the derived outline (now declared) puts each
  candidate where it stood; a pinned fiducial (pasted `Fiducial()`) fills the spot it was generated at. The inset is
  JLC's 3.35 mm plus half the 2 mm mask opening ("including the fiducial keep-out area"), 4.35 mm (question 8).
- **Board nets are named as KiCad's sheet netlist names them** (`/LED` for a label, `GND` for a power symbol), from
  the sheet the stage draws from the same inputs (`pcbc_sch::kicad_net_names`), so schematic parity reads one project.
  The sheet's Footprint field names the footprint (`pcbc:<name>`, one library id per distinct footprint text,
  `Design::footprint_libs`), its symbol leaves the BOM where the footprint does (the waist's net tie), and a fiducial is
  `board_only`. The sheet gen changes by those fields.
- **A keepout's words.** The converter writes the Python default (copper, via) as `tracks, pads, copperpour, vias`:
  the antenna keepout keeps pads and copper out, and the module that owns the antenna stands over it (KiCad flagged
  `footprints` against U1).
- **The along-edge default** is centred on what was placed before the edge part, in both modes (so a pasted outline
  changes nothing); with nothing before it, the outline's centre (declared) or 0.

### 19.2 Measurements (2026-11-01, KiCad 10.0.6, release build, M-series Mac; `measure.txt`)

`pcbc place --json`; the examples with their converted cores; DS2 the copy with each header given `rotate=` (its
symmetric courtyard states no mating side, `place.edge_face`; question 2); the waist copy converted (its five
`from_box="origin"` lines are off the grid and refused, `place.grid`, so those parts are drafts); the 252-part
synthetic board with no core (all drafts). DRC warnings are the libraries' own silkscreen (references and marks are
builder B's); KiCad's JSON lists at most 199 items of a kind and 499 unconnected items.

| Board (parts) | place errors | DRC E / W (kinds besides silk) | parity | outline mm (sides) | airwire mm | decap loops, sum / max nH | time, alone / with KiCad |
|---|---|---|---|---|---|---|---|
| blinky (2) | 0 | 0 / 45 | 0 | 14.25 x 13.9 (free) | 0.9 | — | 0.0 / 1.4 s |
| buck (13) | 0 | 0 / 281 | 0 | 30.15 x 20.85 (left J_IN, right J_OUT) | 98.5 | 2: 7.62 / 4.04 | 0.01 / 0.9 s |
| c3_usb (19) | 0 | 2 / 340 (hole_clearance ×2) | 0 | 43.4 x 25.55 (bottom J1, left and top ANTENNA) | 243.8 | 6: 23.86 / 6.28 | 0.06 / 1.0 s |
| node (31) | 0 | 4 / 410 (hole_clearance ×4) | 0 | 56.6 x 32.8 (bottom J1, right J_LOAD, left and top ANTENNA) | 481.2 | 8: 10.40 / 1.69 | 0.18 / 1.1 s |
| DS2 copy (28), declared | 0 | 0 / 208 | 0 | 47 x 25.4 (declared) | 371.1 | — (no `Rail` ripple budget, no IC load on a rail with a decap) | 0.02 / 0.9 s |
| synthetic (252) | 0 | 0 / 398 | 0 | 166.55 x 36.2 (free) | 5552.6 | — | 0.27 / 1.4 s |
| waist copy (228) | 5 `place.grid` (its lines) | 0 / 403 | 0 | 103.05 x 180.05 (top J_CELL) | 6899.5 | — | 0.21 / 1.5 s |

The hole-clearance errors are inside the HRO TYPE-C-31-M-12 land itself (a GND pad's copper 0.26 mm from the land's
own NPTH, against JLC's 0.28 mm on two layers and 0.30 mm on four): the land is the input (question 9), as its pin
spacing already is (§14).

**Against the Python placements** (`examples/*/layout/*/placed/layout.gen.py`, buck's `routed/`, dated 2026-10-07 and
10-18, before the grid rule: every pose is off the 0.05 mm grid; measured by turning each pose into an `at=` lock
snapped to the grid, under 0.025 mm, with Python's outline declared, `pyref.py`). Python's outlines carry its routing
room, the Rust ones are placement-only and provisional; its parts are older in places (c3_usb's and node's U2 stood
at 0 degrees, on a different land).

| Board | outline mm² Rust / Python | airwire mm Rust / Python | decap loops sum nH Rust / Python | DRC errors Rust / Python | placement errors Rust / Python |
|---|---|---|---|---|---|
| blinky | 198 / 160 | 0.9 / 1.3 | — | 0 / 0 | 0 / 0 |
| buck | 629 / 1000 | 98.5 / 102.9 | 7.62 / 7.67 | 0 / 0 | 0 / 0 |
| c3_usb | 1109 / 1028 | 243.8 / 244.6 | 23.86 / 32.03 | 2 / 2 (the land) | 0 / 3 (`place.overlap`: C_3V3, C_3V3_HF over U2) |
| node | 1856 / 2605 | 481.2 / 500.5 | 10.40 / 15.27 | 4 / 6 (the land; plus pad clearance 0.06 mm U3 against U2) | 0 / 4 (`place.overlap`) |

**Rule F, measured:** every gen decision line pasted into the core, all together, each alone and 8 random subsets,
places each of the four examples identically (`tests/examples.rs`, 12 s), and the test board likewise with 12 subsets.

**Mutations** (`mutate.py`, each on a fresh `git archive` copy; `mutations*.log`): 26 of 27 caught: the decap loop left
out of the score, box terms rounded to the nearest line, the face from the courtyard's centre, the docking start
without the locks, `side=` ignored, the rail budget unread, a Euclidean length bound, a pads keepout unread, the
fiducial inset without the mask opening, a lock overlap unreported, a move pushing a lock without accept, a pad's angle
left the library's, legality blind to later locks, pinned fiducials not filling their spots, the keep without the
pads, compile's budget upside down, the board's net names and the sheet's footprint field (both by KiCad's parity),
and eight of the inductance port's own (the image's direction, a mutual pair once, no double-double fallback, the
cavity pair's logarithm, a via at the bare drill, Campbell without its atan, Hoer-Love's atan sign, the corner not
width-resolved). **Not caught:** candidates generated against every lock instead of the earlier items. On these boards
a pasted lock that cuts a walk only pushes it farther out, to a worse candidate, so the argmin does not move; the
design keeps the earlier-items rule because the proof of the fixed point needs it, and no counterexample was
constructed.

### 19.3 For builder B

- **Silk references and marks:** the placed board carries each footprint's library silk and its Reference property
  at the library's position (its angle made the board's); add `BoardPrim::Text`/`Circle`/`Poly` in
  `pcbc_model::layout`, a writer arm in `pcbc_kicad::board`, and a pass in `pcbc_place::place` after the fiducials and
  before `emit::prims`. Fiducials are feet in the scene (`Scene::feet` past the parts), so marks see them.
- **The DRC warnings** today are silk only (`silk_overlap`, `silk_over_copper`, `silk_edge_clearance`); the stage test
  `kicad_finds_no_drc_error_and_no_parity_finding_on_the_placed_examples` holds every other kind to zero.
- **Examples cut to intent:** the cores are `tools/migrate_board.py --layout-only`'s output (buck's `R_EN` line, stale
  against the board's R_EN1/R_EN2 divider, rewritten as `R_EN1`). Drafts follow the physics objective; the decap loop
  needs a `Rail(ripple_mv=, step_a=, step_ns=)` to be judged rather than only minimised.
- **Goldens:** `pcbc_place::place` is pure and deterministic (`a_board_places_the_same_every_time`); gen and the board
  text are the outputs to pin. Note the sheet's gen changed with the Footprint field and `in_bom`.
- **Fast tier:** the slow tests are `pcbc-place/tests/examples.rs` (12 s), `pcbc-stage/tests/place_kicad.rs`
  (kicad-cli), and the sheet's existing ones.

### 19.4 Questions for the owner (in addition to §18.10)

8. **The fiducial edge distance.** JLC: "a minimum clearance of 3.35 mm from the board edge, including the fiducial
   keep-out area". Built: the mask opening's edge 3.35 mm in (centre 4.35 mm). The centre at 3.35 mm is the other
   reading.
9. **The USB-C land's holes.** JLC's footprint for C165948 puts a GND pad 0.26 mm from the land's own NPTH, under JLC's
   PTH-to-copper 0.28 / 0.30 mm; KiCad's DRC says so on c3_usb and node. Accept the land's own holes (exempt one
   footprint's pads from its own holes in the `.kicad_dru`), or redraw the land?
10. **The waist core's `from_box="origin"` lines** (C_83, C_84, L_3V3, R_98, R_106) write origins off the grid by up to
    0.025 mm; they are refused (`place.grid`) and the parts drafted. Rewrite them on the grid?
11. **A footprint with no courtyard** (the waist's NetTie) stands on its pads' box (`place.no_courtyard`, a warning).

## 20. Step 4 as built (builder B): silk, the examples cut to intent, goldens, the test tiers

Built 2026-11-01 on §18's seams and builder A's commits. Logs: the session's `verify/rust4/builder-b/`.

### 20.1 Orientation marks and reference designators (direction §4c, re-evaluated)

`pcbc-place::silk` runs after the parts, the outline and the fiducials, and before the primitives (`silk/mod.rs` the
pass, `field.rs` the board as silk sees it and the judge, `marks.rs`, `refs.rs`; `font.rs` KiCad's stroke font).

- **Who takes a mark (G1) is one function**, `pcbc_model::orient::orientation`, read by check (registration, §4d) and
  by place. It now holds §4c's body test: a part whose pins are named by number alone is its own turned self only where
  its body box (`F.Fab`, else the courtyard) lands on itself (a keyed JST XH is not). Required: a turn that fits the pads
  moves a pin onto another; optional: an IC or transistor not its own turned self at 180 degrees. Which pin: a
  two-terminal part's cathode (a bar) or `+` (a `+`), else pad 1 (else A1) (a dot).
- **Library marks are read by shape**: a dot is a circle, an arc its stroke closes, or a polygon of eight or more
  corners on one circle; a filled polygon is a directional mark. A drawing that holds a pad, or its pads' centre, is
  an outline and points at no pin; this replaces the Python tree's `MARK_MM = 2.0` (a round drawing no wider than
  2 mm), a rule of thumb. What a mark names is measured (G6): the nearest of its part's pads by 0.2 mm, or in line with
  its pad and 0.2 mm nearer than any other in-line pad; its part 0.2 mm nearer than every other part (a dot against
  every part, a directional mark against the parts that take a mark; a pad under its body read at the body's edge). A
  library mark naming another pin, another part or no pin is left out of the board (`omit`, by its index among the
  footprint's silk drawings), with `place.mark_left_out`: node's BME280 dot at pad 5 and its vent dot, c3_usb's and
  node's KT-0603R anode dot, the ESP32 module's second dot (§4c's cases, found again).
- **Generated** where no library or core mark is good: a filled dot (`gr_circle`) by pin 1, 0.40-1.00 mm, the pad's
  narrower side first; a filled bar (`gr_poly`) past the cathode's outer end, 0.30/0.25/0.20 mm wide, the pad's width
  plus 0.2 long. Candidates on the 0.05 mm grid, ranked by clearance tier (0.20 mm from mask openings, else the fab's
  0.15), size, nearness to the pad. Each must keep the fab's 0.15 mm from every other silk drawing, stand outside every
  body, inside the edge by its tolerance, within 1.0 mm of its pad's opening (of the body's edge for a pad under the
  body), and name its pad (G6). The part's own library outline yields when no spot clears it: the drawings the mark
  comes within 0.15 mm of are left out whole (`place.outline_yield`; §4c cut them, `omit` leaves out by drawing). A
  required mark with no spot fails the stage (`place.mark`, the obstacles counted); an optional dot is a note. A `+`
  is not generated: no board has one and its arms' size has no source (`place.mark_shape`, an error, question 15).
- **Placement keeps the room**: a part that must take a mark reserves, in its own frame, the mark it would generate on
  the footprint alone (`silk::reserve`, once per library part); its keep holds that mark grown so every other part's
  mask opening stands the G6 margin farther than its own pad. Before this, the 252-part synthetic board's drafts left
  17 required marks no spot. The keep also holds the library silk (half the fab's silk clearance), so a neighbour's pad
  or silk keeps 0.15 mm from it; the edge box holds the silk the edge's tolerance inside.
- **References**: every printed reference is the footprint's own Reference field, written on F.SilkS at the fab's
  smallest legible text (JLC 1.0 mm high, stroke 1/6 of it, the profile's new `silk_stroke_ratio`, cited), centred,
  reading across or up, at the nearest spot (rings of 0.05 mm round its body) outside every body, 0.15 mm from every mask
  opening and silk drawing, inside the edge by its tolerance, and **nearer its own part than any other** (the rule §4c
  applies to marks; it replaces the Python tree's `RINGS`, `BIG_MM`, `EDGE_MM`, `OUTLINE_GAP`). No spot: hidden, a note
  (`place.ref_hidden`). A fiducial's reference is hidden. The text's box is KiCad's own: `font.rs` holds each glyph's
  advance and ink box measured with KiCad 10.0.6's `pcbnew` and checked against it on 917 strings to 0.00002 mm (the
  Python tree's 0.95/1.30 per-mm factors were maxima, and a pair of them read 0.14 mm on the waist board).
- **Lines and primitives**: `Ref(KEY, at=, rotate=)`, `SilkCircle(at=, diameter=)`, `SilkPoly(pts=)` in
  `layout.core.star` (in `pcbc lang`; a drawing is no origin, so off the grid is no fact); gen writes one per generated
  item, and any set of them pasted is a fixed point (the fast and slow fixed-point tests now compare every reference
  field, every left-out drawing and every mark). A core drawing within 3.0 mm of a part is its mark, judged by what it
  names (`place.mark_core` at its line); farther it is decoration, held to the fab's limits. The board primitives gain
  `GrCircle`, `GrPoly` and the footprint's `ref_*` and `omit` fields, lossless through `decompile`.
- **The `.kicad_dru`'s silk rules**: KiCad's `silk_clearance` is "between objects on silkscreen layers and other
  objects" (its manual), so step 4's unconditioned rule flagged silk over F.Fab and F.CrtYd, which are never printed
  (35 of blinky's 45 warnings). Now: silk over anything unprinted is no finding (`min -1`, the manual's way to allow a
  collision); silk to silk and silk to a pad keep JLC's 0.15 mm; silk to the edge JLC's routed-edge tolerance, 0.2 mm
  (the profile's new `outline_tolerance_mm`, cited); and a footprint's own drawing against its own pad, which is the
  library's, is stated by pcbc (`place.library_silk`, its distance) and not judged by KiCad, so its findings cannot
  crowd placement's out of KiCad's 199-per-kind report (the synthetic and waist boards hit that cap).
- **KiCad measures copper's edge clearance from the outline's centre line**, where the fab cuts (KiCad 10.0.6: a fill
  0.3005 mm from a 0.05 mm stroke's centre line reads "actual 0.3005 mm" in `copper_edge_clearance`, and a silk segment
  0.155 mm from it reads 0.1550 mm in `silk_edge_clearance`; §31). A `silk_clearance` rule against an Edge.Cuts item,
  the placer's `silk_to_edge`, measures to the stroke's edge: ink 0.2 mm from the centre line reads "actual 0.1750 mm"
  (buck's J_IN and J_OUT, §32.20). So the placer keeps copper the edge clearance from the centre line and ink the edge's
  tolerance from the stroke (`foot::Clearances::tolerance`).
- **A derived outline's fiducials**: step 4 placed them just outside the parts and grew the free sides to them, so a
  fiducial that walked out left the others off the inset, and the derived outline pasted alone moved them (found when
  the silk keep changed a walk). Now each free side moves out by the fiducial's reach plus the inset and the fiducials
  are placed inside it as a declared outline places them: pasting the outline, or a fiducial, is a fixed point.

**Every number the silk pass enforces** (`placement.silk_numbers` in `pcbc place --json`):

| Number | Kind | Source |
|---|---|---|
| silk to a mask opening, silk to silk: 0.15 mm | fab limit | JLC capabilities: "The Minimum Distance Between Pad and Silkscreen is 0.15mm" (silk to silk: §4c's "else the fab's 0.15") |
| silk line 0.15 mm, text 1.0 mm high, stroke 1/6 of the height | fab limit | JLC capabilities: line ">=0.15mm", "Minimum text height 40 mil (1.0mm)", "The preferred ratio of width to height is 1:6" (read 2026-11-01) |
| silk to a routed edge 0.2 mm | fab limit | JLC capabilities: "Dimension tolerance for routed board edges: ±0.2 mm (regular precision)" |
| 0.20 mm from mask openings, tried first | owner preference | direction §4c G3 (question 5 of §18.10) |
| dot 0.40-1.00 mm; bars 0.30/0.25/0.20 mm, the pad's width + 0.2 long | owner preference | direction §4c "Kept, generated, failed" (0.40 cites pcblibraries.com) |
| within 1.0 mm of its pad; 0.2 mm nearer; a board drawing a part's mark within 3.0 mm | owner preference | direction §4c G5, G6, "Whose mark it is" |
| the 0.05 mm search grid | owner preference | direction §5d, §4c |
| the reference text box | measured | KiCad's stroke font (`font.rs`); KiCad's DRC judges the text |
| pads coincide within 0.03 mm, a body lands on itself within 0.05 mm, a polygon is round within 10% of its radius | measuring tolerance | the Python tree's `orient.FIT_TOL`, `BODY_TOL`, `ROUND_TOL`: neither a fab limit nor an owner preference; each run states them (`place.silk_number`, a warning) and question 13 asks |
| §4c's "clearest of every other pin (to 0.6 mm)", the `+`'s 0.60 mm arms | not used | dropped: ranking by tier, size and nearness needs no 0.6; no `+` is generated (question 15) |

### 20.2 The examples cut to intent (owner, 2026-10-19)

Each `layout.core.star` keeps only what an engineer pins: buck its two connectors on their edges; c3_usb its USB-C on
the south edge and the module with its antenna keep-out; node those and its load connector on the east edge; blinky
nothing (no connector, no module). Dropped: every `to=` hint, the decaps' lines, c3_usb's and node's U2 lock (its
comment was about a land registration since settled at load, §4d), buck's U1 box, node's BME280 corner lock (a thermal
intent, "away from the regulator", that is physics: it belongs in the board file as a requirement once one exists, not
as a coordinate; question 16). The Python `layout.core.py` files are left as they were. All four place with no
placement error and KiCad's DRC clean but for the USB-C land's own holes (question 9); every decap loop is measured and
reported with why it is not judged: none of the examples declares `Rail(ripple_mv=, step_a=, step_ns=)`, and the loop
record names the missing inputs (`no budget: 3V3's loop budget is not derived ...; missing Rail(ripple_mv=), Rail(step_a=),
Rail(step_ns=)`). Their datasheet numbers are an owner input, not a default (question 17).

### 20.3 Goldens

`examples/<board>/golden/schematic.gen.star` and `layout.gen.star`, as `pcbc sch` and `pcbc place` write them without
KiCad. `pcbc-stage/tests/goldens.rs` regenerates both from copies and fails naming every changed line (`- n: old`,
`+ m: new`, a line diff); `PCBC_UPDATE_GOLDENS=1 cargo test -p pcbc-stage --test goldens` rewrites them.

### 20.4 Test tiers

Default `cargo test` is the fast tier: unit tests and small boards, no kicad-cli. The slow tier is `#[ignore = "slow
tier (...)"]`, run by `cargo test --release -- --ignored` (`--include-ignored` runs both): the fixed-point proofs over
every gen line (the sheet's two, the placement's on the four examples), every KiCad judge (`place_kicad.rs`,
`sheet_kicad.rs`, the CLI's), and the 252-part board (`place_big.rs`). `pcbc-physics`, `pcbc-place` and `pcbc-model`
build optimised in the dev profile (node's place stage 7.4 s to 3.2 s unoptimised). Measured on the final commit, built
first, under the machine lock with the machine loaded by other work (load average 28-50):

| Tier | Tests | Wall | CPU (user) | Longest |
|---|---|---|---|---|
| step 4 as built: one tier, debug | 296 run, 1 ignored | 164 s | 187 s | the sheet's fixed points (100 s), place's examples (24 s) |
| fast: `cargo test` | 280 run, 11 ignored | 42 s (22.7 s on a quieter run) | 23 s | sheet 5.1 s, goldens 4.4 s |
| slow: `cargo test --release -- --ignored` | 11 | 203 s | 205 s | place's examples' fixed point 154 s, the sheet's 16 s |

### 20.5 Measurements (2026-11-01, KiCad 10.0.6, release build; `table.py`, `md.py` in the log directory)

The examples with their cores as cut; the DS2 copy (each header given `rotate=`, §19.2); the waist copy (its five
`from_box` lines refused, §19.4 question 10); the 252-part synthetic board, every part a draft. CPU seconds (user + sys
of the stage and kicad-cli). KiCad's DRC with the generated rules.

| Board (parts) | place errors | KiCad DRC errors | KiCad DRC warnings | parity | grid | marks: required, optional (how) | references printed / hidden | decap loops: n, sum / max nH, budgets | airwire mm | outline mm (mm²) | CPU s alone / with KiCad |
|---|---|---|---|---|---|---|---|---|---|---|---|
| blinky (2) | 0 | 0 | lib_footprint_mismatch 1 | 0 | 0 | 1/1, 0/0 (1 generated) | 2 / 0 | 0 | 1.3 | 17.4 x 13.3 (231) | 0.03 / 1.38 |
| buck (13) | 0 | 0 | lib_footprint_mismatch 1 | 0 | 0 | 3/3, 0/0 (2 generated, 1 library) | 8 / 5 | 2, 7.43 / 4.06, 0 | 76.3 | 24.25 x 27.9 (677) | 0.21 / 1.47 |
| c3_usb (19) | 0 | hole_clearance 2 | lib_footprint_mismatch 2 | 0 | 0 | 2/2, 2/2 (2 generated, 2 library) | 12 / 7 | 6, 23.62 / 4.53, 0 | 234.8 | 38.85 x 23.7 (921) | 0.53 / 1.74 |
| node (31) | 0 | hole_clearance 4 | lib_footprint_mismatch 5 | 0 | 0 | 4/4, 4/4 (7 generated, 1 library) | 14 / 17 | 8, 13.15 / 2.09, 0 | 329.7 | 30.15 x 33.3 (1004) | 2.67 / 3.49 |
| DS2 copy (28) | 0 | 0 | lib_footprint_mismatch 1 | 0 | 0 | 1/1, 0/0 (1 generated) | 25 / 3 | 0 | 407.5 | 47 x 25.4 (1194) | 0.17 / 1.38 |
| synthetic (252) | 0 | 0 | lib_footprint_mismatch 13 | 0 | 0 | 36/36, 0/12 (36 generated) | 116 / 136 | 0 | 5789.1 | 200.75 x 38.65 (7759) | 2.95 / 5.02 |
| waist copy (228) | place.grid 5 (its own lines) | 0 | lib_footprint_mismatch 3 | 0 | 5 | 22/22, 2/2 (19 generated, 5 library) | 188 / 40 | 0 | 6965.8 | 103.05 x 183.2 (18879) | 2.91 / 4.98 |

- **KiCad's silk DRC finds nothing on any board**: no silk_overlap, silk_over_copper or silk_edge_clearance item
  (step 4 as built: 45 to 403 warnings a board). Every `lib_footprint_mismatch` is a footprint whose library silk the
  pass left out (the stage's fact names the drawings; `place_kicad.rs` holds the count to exactly those). The hole
  clearance errors are the USB-C land's own (question 9). Parity is clean on all seven.
- **Library marks left out** (G6): node's BME280 dot at pad 5 and its vent dot (pads 4 and 5 alike), the KT-0603R's
  anode dot (blinky, c3_usb, node), the ESP32-C3-MINI's dot at pad 53, an SOT-23-5 arc nearer a neighbour than its own
  pad, DS2's and the waist's dots between two pads (§4c's cases, measured again).
- The libraries' own drawings nearer their own pads than 0.15 mm, stated by pcbc (`place.library_silk`): every KiCad
  0402/0603 passive (its silk line 0.10 mm from its pads), in all 1 to 228 parts a board.
- **Cutting the cores to intent costs CPU, not legality**: node with its step-4 core (3 drafts) places in 0.62 s CPU,
  cut (28 drafts) in 2.1 s: the decap objective's closed-form inductance (`parallel_bars` and its double-double fallback)
  dominates the drafts. The cut boards are smaller where the old hints spread them (node 1004 mm² against 1856 with
  step 4's core) and their airwire lower (node 329.7 mm against 481.2).
- **References hidden** are the drafts' density: the drafts pack parts as close as their keeps allow and a reference
  finds no spot nearer its own part (node 17 of 31). Placement reserves no room for references (question 18).

**Against the Python placements** (§19.2's method: Python's poses as `at=` locks snapped to the grid, its outline
declared; then the same stage):

| Board | place errors | KiCad DRC | marks (how) | references printed / hidden | decap loops sum / max nH | airwire mm | outline mm² |
|---|---|---|---|---|---|---|---|
| blinky | 0 | 0 errors; mismatch 1 | 1/1 (generated) | 2 / 0 | — | 1.3 | 160 |
| buck | place.overlap 2, place.outside 2 | 0 errors; silk_edge_clearance 10, silk_overlap 10 | 3/3 (2 generated, 1 library) | 12 / 1 | 7.67 / 4.30 | 103.9 | 1000 |
| c3_usb | place.overlap 4, place.outside 1 | hole_clearance 2; silk_edge 3, silk_over_copper 1, silk_overlap 3 | 4/4 (1 generated, 3 library) | 14 / 5 | 32.03 / 9.77 | 244.6 | 1028 |
| node | place.overlap 13, place.outside 3 | clearance 2, hole_clearance 4; silk_edge 8, silk_over_copper 1, silk_overlap 12 | 8/8 (6 generated, 2 library) | 27 / 4 | 15.27 / 2.72 | 500.5 | 2605 |

Python's poses break the silk-aware keeps (a part's silk, or its reserved mark, over a neighbour's pad or past the
edge), which KiCad then reports. Python's own placed boards judged with the same rules (their own references and
trimmed silk): buck silk_edge_clearance 10, silk_overlap 12, silk_over_copper 4, and 12 references under JLC's 1.0 mm
height and 1/6 stroke; c3_usb silk 4; node silk 8. Python prints more references because its outlines carry routing
room; it prints fewer marks of its own (node 5 board marks).

### 20.6 Mutations (`mutate.py`, `mutations*.log`; `mutate_a.py`, `mutations-a.log`)

Builder B's 25, each on a fresh `git archive` copy, the fast tier's named tests: **all 25 caught** after three rounds.
The first round missed 11; each miss became a test (a dot between two pads names none; every reference and mark keeps
0.15 mm from every printed drawing; the judge's reach, edge and G6 across parts; a reference reading up; an edge part's
silk at a grid line holding half the outline's stroke; a pad out of its body read by its opening; the outline yielding
only when it must; a derived outline's fiducials outside the parts). Caught: G6 within the part and across parts, G3,
silk to silk, G4, G5, the edge's tolerance, a wrong-pin library mark kept, no room reserved, the keep or the edge box
without the silk, a turned reference box, a reference nearer another part, KiCad's centring offset, the unprinted
layers judged, the library's own silk left to KiCad, G1's body box, a cathode by a dot, the writer keeping left-out
drawings, the reference at the library's place, the fiducials' outline, a pad under its body by its centre, the outline
never yielding, the stroke uncounted, the goldens' diff missing a line.

Builder A's 27 re-run on this branch (release, every tier): 24 caught, now including the one step 4 missed (candidates
against every lock: the cut examples' fixed point catches it); two missed because this work made their tests stale and
one no longer applies, each settled: the docking start's lock term became redundant with the edge boxes, so the four
overlapping extents are one (`Scene::dock_extent`) and its lock term is caught by
`an_edge_part_faces_out_and_docks_past_every_lock`; the keepout test's decap now drafts below U1 (U1's mark keeps the
room left of pin 1), so the test moved its keepout there and catches the pads rule again; the keep without the pads
(the rewritten `keep_of`) is caught by the examples' slow test. Checked by hand on the working tree.

### 20.7 Questions for the owner (in addition to §18.10 and §19.4)

12. **Library silk within the fab's 0.15 mm of its own pads** (every KiCad passive: 0.10 mm). Built: printed as the
    library draws it, stated (`place.library_silk`), not judged by KiCad; the fab clips it. Trim it to the clearance (a
    footprint body that differs from its library, and KiCad's `lib_footprint_mismatch` on every passive), or keep?
13. **The measuring tolerances** (`FIT_TOL` 0.03 mm, `BODY_TOL` 0.05 mm, `ROUND_TOL` 10%): neither fab limits nor written
    preferences; they decide whether a part needs a mark and whether a library polygon is a dot. Write them in direction
    §4c, or name others?
14. **Left out whole, not cut**: a library mark that names the wrong pin, and the outline drawings a generated mark
    needs, are left out by drawing (`omit`), so KiCad reads those footprints as not matching their library. Cut the
    outline at the mark instead (a new primitive per piece), or keep?
15. **A `+` mark**: no board has a two-terminal part with a `+` pin; its arms' size has no source. Its size?
16. **Thermal separation as a requirement**: node's BME280 sat "away from the regulator" by a coordinate. A
    `Thermal()`-style distance or coupling requirement in the board file, or the AI's pin?
17. **Decap loop budgets for the examples**: each rail's `ripple_mv`, `step_a`, `step_ns` from the ESP32-C3, TPS54202 and
    LDO datasheets would make the drafts judge their loops; until then they minimise nH and judge nothing.
18. **Room for references**: drafts leave node 19 of 31 references no spot. Reserve each reference's box in the keep (a
    bigger board), print it smaller (below JLC's legible 1.0 mm), or hide it (built)?
19. **Silk to silk**: built at the fab's 0.15 mm (§4c's fallback); JLC publishes no silk-to-silk number. Keep?

### 20.8 Open items

- The decap objective's cost (node 2.1 s CPU cut): `parallel_bars` and its double-double fallback dominate; a memo or a
  cheaper bound for far candidates is step 5's or verify's concern.
- The sheet's slow fixed-point tests take 254 s unoptimised; `pcbc-sch` is not in the optimised dev set.

### 20.9 Final measurements (after refutation round 5, §22)

2026-11-07 at `7282b46`, KiCad 10.0.6, release build, `fix5measure.sh` and `fix5table.py` (the session's
`verify/rust4/fix5/measure-new/`): each board placed alone (`--no-kicad`) and with KiCad (its DRC with the generated
`.kicad_dru`, schematic parity against the sheet `pcbc sch` draws), and `pcbc sch` for ERC and the netlist. The examples
as committed; the DS2 and waist copies as round 5's refuter converted them (`r5-refute-regress/boards`); the 252-part
synthetic board as `place_big.rs` writes it. CPU is user + sys on a machine shared with other work (load average 90 to
220), so it is the only time stated. The decap column is each load's least loop on the placement model against its
rail's budget (none of these boards states `transient_mv`/`step_a`/`step_ns`, so none is judged: question 17).

| Board | parts | place errors | KiCad DRC errors | KiCad DRC warnings | parity | ERC errors/warnings | netlist | grid | marks req, opt | refs printed | decap loop L vs budget (nH) | airwire mm | outline mm (mm²) | CPU s alone / with KiCad |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| blinky | 2 | 0 | 0 | {'lib_footprint_mismatch': 2} | 0 | 0/2 | equal | 0 | 1/1, 0/0 | 2/2 | - | 1.3 | 18.15 x 14.2 (258) | 0.04 / 1.49 |
| buck | 13 | 0 | 0 | {'lib_footprint_mismatch': 9} | 0 | 0/12 | equal | 0 | 3/3, 0/0 | 10/13 | U1.VIN 4.00 (no budget) | 126.8 | 23.6 x 29.8 (703) | 0.23 / 1.69 |
| c3_usb | 19 | 0 | 0 | {'lib_footprint_mismatch': 14} | 0 | 0/56 | equal | 0 | 2/2, 2/2 | 16/19 | U1.3V3 3.50 (no budget); U2.VIN 3.90 (no budget) | 264.4 | 31.4 x 32.6 (1024) | 0.48 / 1.92 |
| node | 31 | 0 | 0 | {'lib_footprint_mismatch': 26} | 0 | 0/74 | equal | 0 | 4/4, 4/4 | 23/31 | U1.3V3 4.64 (no budget); U4.VDDIO 1.27 (no budget); U4.VDD 3.17 (no budget); U5.V+ 1.59 (no budget); U2.VIN 1.94 (no budget) | 430.2 | 32.95 x 35.15 (1158) | 1.82 / 3.26 |
| ds2 | 28 | 0 | 0 | {'lib_footprint_mismatch': 6} | 0 | 0/30 | equal | 0 | 1/1, 0/0 | 25/28 | - | 413.2 | 47.0 x 25.4 (1194) | 0.16 / 1.61 |
| waist | 228 | {'place.grid': 5} | 0 | {'lib_footprint_mismatch': 46} | 7 | 4/180 | differs | 5 | 22/22, 2/2 | 190/228 | - | 6952.5 | 103.05 x 181.75 (18729) | 3.26 / 5.19 |
| synthetic | 252 | 0 | 0 | {'lib_footprint_mismatch': 199} | 0 | 0/168 | equal | 0 | 36/36, 9/12 | 161/252 | - | 5225.2 | 96.15 x 128.2 (12326) | 11.52 / 13.38 |

- **Every board but the waist places with no error**, KiCad finds no DRC error on any (its only warnings are
  `lib_footprint_mismatch`, each a footprint whose library silk the silk pass cut, widened or left out), parity is 0
  and the sheet's netlist equals the board's on all six of the others. The waist's five `place.grid` errors are its
  own off-grid lines (question 10); its ERC errors, its netlist and its 7 parity warnings are the reconverted sheet's.
- **Every fiducial** stands 4.35 mm in on all seven boards; buck's SW span is 5.47 mm against 6 (pass); DS2's six 30 mm
  spans 19.9-24.1 mm (pass).
- **References printed against round 4's** (§21.2, the refuter's logs): blinky 2/2 (2/2), buck 10/13 (7/13), c3_usb
  16/19 (13/19), node 23/31 (8/31), DS2 25/28 (25/28), the waist 190/228 (190/228), synthetic 161/252 (115/252). The
  room costs board and airwire where the drafts were packed keep to keep: buck 703 mm² and 126.8 mm (659, 80.0), node
  1158 mm² and 430.2 mm (920, 339.3); c3_usb's board is smaller (1024 against 1051 mm²), its airwire 264.4 (236.6). The
  synthetic board's unanchored drafts now stand round the placement on all four sides by the objective, so its outline
  is 96.15 x 128.2 mm (205.85 x 36.6) and its airwire 5225 mm (5801).
- **CPU** against round 4 (§21.2, a different load): node 1.82 s (1.07), the waist 3.26 (5.75), synthetic 11.5 (3.67;
  round 4's binary on this machine the same day: 4.82): on a dense board the references' room is found for every
  candidate that ties on physics until one has room. Placement stays one pass with no all-pairs loop.
- **The waist states no load** now: every regulator's and IC's power pin is an easyeda2kicad `power_in` or untyped, so
  16 `place.load_role` facts name them and no decap's loop is measured (§22.1 #5, question 29).

**Against the Python placements** (§19.2's method, `fix5py.sh`: Python's poses as `at=` locks snapped to the grid, its
outline declared; then the same stage with KiCad; `measure-py/`):

| Board | place errors | KiCad DRC | marks | references printed | decap loops nH | airwire mm | outline mm (mm²) |
|---|---|---|---|---|---|---|---|
| blinky | place.fiducial_edge 3 | 0 errors; mismatch 2 | 1/1 | 2/2 | — | 1.3 | 11.0 x 14.55 (160) |
| buck | place.fiducial_edge 3, place.overlap 2, place.outside 2, place.span 1 | 0 errors; mismatch 9 | 3/3 | 12/13 | U1.VIN 4.13 | 106.1 | 40.0 x 25.0 (1000) |
| c3_usb | place.overlap 4, place.fiducial_edge 3, place.outside 1 | 0 errors; mismatch 14 | 4/4 | 14/19 | U1.3V3 3.88, U2.VIN 3.84 | 244.6 | 36.45 x 28.2 (1028) |
| node | place.overlap 13, place.drc 6, place.fiducial_edge 3, place.outside 3 | clearance 2, silk_overlap 4 (an error at place, §22.1 #13); mismatch 26 | 8/8 | 27/31 | U1.3V3 1.24, U4.VDDIO 0.83, U4.VDD none (its loop under the antenna's no-pour keep-out), U5.V+ 1.80, U2.VIN 1.64 | 500.5 | 56.7 x 45.95 (2605) |

Python's poses break the fab's fiducial inset on every board (its `FID_INSET` puts each centre 4.0 mm in, against
JLC's 3.35 mm plus half the 2 mm opening, 4.35) and overlap keeps; buck's SW span fails at 6 mm. Its node draft holds the module's 3V3 decap at 1.24 nH, against pcbc's
4.64 (§22.2, question 31); pcbc's board is 1158 mm² against 2605 and its airwire 430 against 500 mm.

**Test tiers** (§20.4): the fast tier `cargo test --workspace`: 314 passed, 11 ignored, 101 s wall under the machine
lock (`fast-final.log`; 291 at round 4); the slow tier `cargo test --release --workspace -- --ignored`: 11 passed, 343 s
wall with the release build (`slow-final.log`), the examples' fixed point 210 s of it. Clippy `-D warnings` clean on
every target.

### 20.10 Questions for the owner, all of step 4, each with its facts and the default the build proceeds on (answered 2026-11-07: §23)

Placement and the outline:

1. **Courtyard gap.** Built: courtyards may not overlap, nothing more (KiCad's rule; IPC-7351 courtyards hold the
   assembly excess). Python held 0.2 mm, uncited. Default: keep; an assembly gap goes in the fab profile if wanted.
2. **Edge face.** Built: an edge part faces the side its courtyard reaches farthest past its pads; a tie is
   `place.edge_face` unless `rotate=` is written. Default: keep; `part.star` could declare the mating side instead.
6. **The along-edge default.** Built: centred on the span of what was placed before it, written into gen. Default: keep.
10. **The waist core's five `from_box` lines** off the grid by up to 0.025 mm: refused, the parts drafted (§22.1 #7).
    Default: rewrite them on the grid.
11. **A footprint with no courtyard** (the waist's NetTie) stands on its pads' box, `place.no_courtyard`. Default: keep.
30. **Unanchored drafts by the objective** (§22.1 #1): a part sharing no signal or supply net with what is placed now
    stands round the placement on any side (and in a declared outline's free room), by the objective, where it stood
    right of the placement before. The synthetic board's outline went from 205.85 x 36.6 to 96.15 x 128.2 mm. Default:
    keep (no side is preferred without a reason).
31. **Decaps drafted after the parts that crowd their load** (§22.2): node's ESP32 3V3 loop 4.64 nH against Python's
    1.24; the USB-C docks under the module first. Default: the AI pins the decap it wants with `Place(to="U1.3V3")`;
    the alternative is scheduling each decap straight after its load (a schedule rule, so an owner decision).

Physics on the placement model:

3. **Verdicts from the placement model.** Built: `fail` only for a length whose octile lower bound exceeds its budget
   and for a span (measured at place); loop estimates are evidence and `place.loop_over_budget` a warning. Default: keep.
7. **Load pins with no role**: answered by round 4 (a pin with no stated role is `place.load_role`, never a load).
16. **Thermal separation as a requirement** (node's BME280 away from the regulator). Default: the AI's pin until a
    board needs a `Thermal()`-style distance.
17. **Decap loop budgets for the examples**: each rail's `transient_mv`, `step_a`, `step_ns` from the ESP32-C3, TPS54202
    and LDO datasheets would judge the drafts' loops (every row of §20.9 says "no budget"). Default: add them when the
    datasheets are read.
20. **The loop budget's voltage** (`Rail(transient_mv=)`, the one-sided excursion). Default: keep.
23. **Which decap serves which load.** Built: the load its loop is least to, spread over unserved loads first; value
    (bulk against high-frequency) not modelled. Default: `Place(to=)` is the AI's way.
28. **The loop model's validity screen** (§22.1 #2, docs/inductance.md): a number is withheld past `DISPLACED_MAX` 5 %
    of the ideal return current over no plane copper, sampled `LORENTZ_REACH` 5 heights either side; an antipad counts
    as copper out to the land plus the zone's clearance (the caller states it; Python fixed 0.3 mm). Neither is a board
    number; both decide whether the closed form is trusted. Default: keep, as the Python tree's docs state them.
29. **easyeda2kicad power pins** (§22.1 #5): every fetched IC's `power_in` is now unstated until `pin_roles=` says it;
    the waist states no load at all (16 `place.load_role`). Default: keep, and give each fetched part its datasheet
    roles (a `pcbc fetch` step could ask for them).

Fiducials and the fab:

4. **Fiducials on the board or on the rails.** Built: on the board, from the profile's cited numbers. Default: keep.
8. **The fiducial edge distance**: JLC's 3.35 mm "including the fiducial keep-out area", built as the mask opening's
   edge 3.35 mm in (centre 4.35). Default: keep.
9. **The USB-C land's holes**: answered by round 4's NPTH rule (question 21).
21. **NPTH to a pad.** JLC states "NPTH to Track 0.2mm" and no pad row; built: 0.2 mm for any copper (the USB-C's GND
    pad is 0.26 mm from its peg). Default: keep.
24. **The antenna's keep-out beyond the antenna area** (Espressif's base-board guide not read). Default: read the guide
    and size it; 6.4 mm from the edge until then.
25. **The fiducial page's "recommended" and "should"** built as limits (1 mm copper, three markers). Default: keep.

Silk:

5. **§4c's 0.20 mm mark clearance** over the fab's 0.15 mm. Default: keep (owner preference in direction §4c).
12. **Library silk within 0.15 mm of its own pads**: answered by question 22 (printed within the fab's limits).
13. **The measuring tolerances** (`FIT_TOL` 0.03 mm, `BODY_TOL` 0.05 mm, `ROUND_TOL` 10 %, and the edge-face tie of
    1 µm, §22.1 #8): measuring choices, neither fab limits nor written preferences. Default: write them in direction §4c.
14. **Left out whole, not cut** (a wrong-pin library mark, an outline a generated mark needs). Default: cut, now that the
    silk pass cuts lines (question 22).
15. **A `+` mark's size**: no board has one. Default: ask when one does.
18. **Room for references**: built as an objective tier after every physics tier (§22.1 #4): node prints 23 of 31, at
    25 % more board and airwire than packed keep to keep. Default: keep; reserving the text in the keep (every
    reference printed, a bigger board) or smaller text (below JLC's legible 1.0 mm) are the alternatives.
19. **Silk to silk**: the fab's 0.15 mm (JLC publishes none). Default: keep.
22. **Library silk printed within the fab's limits** (cut, widened or left out; KiCad's `lib_footprint_mismatch` on most
    footprints). Default: keep.
26. **Room for core silk drawings at placement.** Default: none until a board pins a silk drawing.
32. **KiCad's silk findings are errors at place** (§22.1 #13): any `silk_*` or text-size item fails the stage, as §4c's
    "fail on any". Default: keep.

## 21. Refutation round 4 (step 4), as fixed

Three refuters judged step 4 at `4fa354a`: correctness against KiCad, physics and numbers, marks and fab. This section
was asked for as "§20"; §20 is builder B's record, so the fixes are §21. Each finding, its fix and the test that holds
it; each test was checked by a mutation that reverts the fix (`fix4mut.py`, `mutations.log` in the session's
`verify/rust4/fix4/`). Logs and measurements: the same directory.

### 21.1 Fixed

| # | Finding (severity, refuter) | Fix | Test (mutation caught) |
|---|---|---|---|
| 1 | blinky's FID3 1.85 mm from the edge against JLC's cited 3.35 mm, no fact (major; KiCad, physics) | A fiducial's walk meets a wall where its centre would come nearer a fixed side than the inset; every fiducial, pinned or generated, is measured against the final outline (`place.fiducial_edge`); a derived outline's free sides grow from the farther of the side and every part's keep, so the corner spots clear every part's reserved mark | `a_blocked_fiducial_never_walks_past_the_far_inset`; `the_examples_hold_what_refutation_round_4_found` (every fiducial of the four examples 4.35 mm in); `fiducials_stand_the_cited_inset_from_the_edge` |
| 2 | The antenna keep-out stopped being the board's edge when two drafted decaps poked past its face; the outline grew 7.5 mm west of the antenna, silently; the keep-out was 4 mm against the module's 5.4 mm antenna area (major; KiCad, marks) | `Keepout(…, edge=SIDE)`: the side stands at the keep-out's face from the start (`Scene::lines`), so no draft stands past it; an edge part on that side docks at it; a declared outline must reach the face (`place.keepout_edge`). The implicit rule (a keep-out reaching as far as every courtyard fixes its side) is gone: one way to say it, and nothing a draft does can flip it. c3_usb's and node's cores: `Keepout("ANTENNA", box=(0, 0, 6.4, 15), …, edge="left")`, the 6.4 from the module's 16.6 mm body less its 11.2 mm land (Espressif ESP32-C3-MINI-1 datasheet v2.2, Figure 11-1; the footprint's silk line at y = -5.6) | `a_keepout_at_the_edge_keeps_every_part_inside_its_face` (edge line, declared mismatch); `a_keepout_keeps_pads_out_and_fixes_its_side`; the examples test (left side `keepout ANTENNA`, x0 = 0, no courtyard west of it) |
| 3 | Edge parts docked 0.35-1.45 mm inside the outline, set by their silk and reserved mark, not their mating face (minor; KiCad) | An edge part keeps its flush box inside the outline: its courtyard and its pads plus the fab's edge clearance (`Foot::flush_box`, `Scene::edge_box`); its library silk past the edge's tolerance is cut there by the silk pass, its mark generated inside. Every edge part's face is now on the outline's side to the grid (blinky none; buck, c3_usb, node, DS2, waist: 0.00-0.03 mm) | `an_edge_part_docks_flush_and_its_silk_past_the_edge_is_cut`; the examples test |
| 4 | Library uuids copied into every instance (node 20, waist 11 duplicated) (minor; KiCad) | Every library item that carries a uuid gets one named from the footprint's uuid and its place in the library text (`board::own_uuid`); decompile reads them back | `every_board_item_has_its_own_uuid` |
| 5 | A decap's load was any rail pin with no stated role, and power_out counted: decaps served EN, CSB and the LDO's output; node's module 3V3 pin had none within 9.6 mm; no check that each load had a decap (major; physics, marks) | A load is a pin whose role is `power_in` (part.star's `pin_roles=`, else its symbol's type). A regulator's `power_out` is a source. An IC's or transistor's rail pin with no role is `place.load_role` (a missing input), never a load. Each decap serves the load its loop is least to; the objective's first physics tier is the loads left with no decap, so decaps spread over the loads before any load gets a second. The record lists every load with its decaps and least loop (`placement.loads`); with a budget, a load over it is `place.loop_over_budget` and a load with no decap `place.load_undecoupled`. The examples' parts declare their datasheet roles (ESP32-C3-MINI-1 Table 3-1, AP2112 DS39724 Pin Descriptions, BME280 Table 35, LMV321 SLOS263Y Table 5-2) | `a_load_is_a_power_in_pin_and_an_unstated_role_is_a_fact` (power_out, unstated); `every_load_gets_its_own_decap_first` (tier and outcome); the examples test (no decap serves EN/CSB/VOUT; every load served) |
| 6 | `NetReq(span_mm=)` assigned to place and never measured: buck's SW 8.25 mm against 6 (major; physics) | The span is measured at place (the farthest two pad centres, as the Python tree's `airwire_span_mm`): the placement fixes every pad, so the verdict is pass or fail at stage place with the measure; a broken span is `place.span` with both numbers; the objective carries span tiers, so the draft pulls the node in (buck's SW now 5.49 mm, pass) | `a_nets_span_is_judged_at_place`; the examples test (buck's span verdict pass at place) |
| 7 | The length bound used a pin's first pad: a false "no route can meet it" (major; physics) | Each station is every pad of its pin; each hop is the octile distance between the nearest pair, a lower bound whatever pad the route lands on | `a_length_bound_runs_between_the_nearest_pads_of_each_station` |
| 8 | Pair/Bus `length_mm` silently dropped on members of more than two pads; a Pair's length had no verdict (major; physics) | A member of two pads is its two pads; of more, its one Path's stations (check holds there is exactly one, `timing.member_path`); otherwise `place.length_member`. Pair and Bus gain a Length verdict in check's plan | `a_bus_members_length_is_bounded_through_its_path` (bound, fact, Bus verdict fail at place) |
| 9 | The loop budget came from the steady peak-to-peak ripple, not the step's transient (major; physics) | `Rail(transient_mv=)`: the rail's one-sided excursion while `step_a` arrives in `step_ns`; compile derives `transient_mv · step_ns / (1000 · step_a)` nH; `ripple_mv` stays the PDN sweep's input. The Transient verdict is carried by `transient_mv` with the step; `rail.partial` names it when missing | `a_rails_loop_budget_is_its_transient_over_its_step` (VIN's 50 mV transient against its 100 mV ripple) |
| 10 | The loop model leaves the ESL out and a decap under its budget stopped being pulled in (minor; physics) | A measured loop always counts in the loop tier, budget or none; a loop judged against a budget without the capacitor's ESL is `place.esl` (a missing input stated), and every decap record says the ESL is not counted | `a_rails_budget_judges_the_decap_loop` (the budgeted draft equals the unbudgeted one; `place.esl`) |
| 11 | The score summed relative excess across nH and mm budgets: a weight between kinds (minor; physics) | Each kind has its own tiers (loop, span, length: fails then excess), in an order the record states (`placement.tiers`, `objective::TIERS`) | by construction; `Score::order` |
| 12 | Silent defaults: 1 oz copper when the stack has none; an unknown glyph took W's box (minor; physics) | A profile with no copper is refused (`place.no_copper`), no thickness assumed. An unmeasured character takes the envelope of every glyph (the widest advance, every glyph's ink shifted by half the advance it adds), never smaller than KiCad's, and is said (`place.font`). `placement_rules` and `Clearances::of` with no `Board()` are unreachable from `place` (it refuses such a design first) and are left | `an_unmeasured_character_is_at_least_every_glyph` |
| 13 | The hole rule applied the PTH limit to NPTH holes: the six USB-C "land errors" were false (major; marks) | The profile's `npth_hole_clearance_mm`, JLC's "NPTH to Track 0.2mm" (capabilities page, read 2026-11-06), and a `.kicad_dru` rule for `A.Pad_Type == 'NPTH, mechanical' || B.Pad_Type == …` after the PTH rule (the last matching rule wins). KiCad now finds no error on c3_usb and node | `the_silk_rules_judge_what_is_printed`; slow tier `kicad_finds_no_drc_error_and_no_parity_finding_on_the_placed_examples` now covers all four examples |
| 14 | Library silk nearer its own pads than JLC's 0.15 mm was exempted from KiCad, against §4c's "fail on any"; the silk line minimum was listed as enforced but never checked (major and minor; marks) | The silk pass prints the library's silk within the fab's limits, as §4c and the Python tree (`silk._trim`, `_widen`) did: a line drawing (`fp_line`, an unfilled `fp_rect` or `fp_poly`) is widened to the fab's thinnest line and cut clear of every mask opening (by the fab's distance plus half its width, one nanometre kept for KiCad's rounding) and inside the edge by its tolerance; any other drawing that breaks a limit, or an unfilled one thinner than the line, is left out; each part's changes are one `place.library_silk` note. The board writes the pieces (`BoardFootprint::cut`, one `fp_line` each, uuid named from the drawing and the piece) and decompiles them. Keeps hold the widened lines. The `.kicad_dru`'s exemption is gone: KiCad judges every silk drawing against every pad | `the_library_silk_prints_within_the_fabs_limits`; the examples test (every printed library drawing 0.15 mm from every mask opening and every other part's silk); `the_silk_rules_judge_what_is_printed` |
| 15 | `outline.rs`'s `grown(4 * ins)` search bound, an unsourced engine number (minor; physics) | The walk's world is the outline and the parts' box; the inset wall ends every walk inside it | `a_blocked_fiducial_never_walks_past_the_far_inset`; the examples test |

### 21.2 Measured after the fixes

2026-11-06, KiCad 10.0.6, release build, `fix4measure.sh` (`measure/`, `table.md`); the machine shared with other work
(load average 60-118), so CPU seconds (user + sys) stand for time. The examples as committed; the DS2 copy and the waist
copy converted again from their read-only sources with `tools/migrate_board.py` (the round-4 scratch copies were lost to
the /tmp cleaner), with what the converter refuses filled in by hand for the run (devices, prefixes, each header's
`rotate=`, `tol_pct=3` on the rails it turns into Rails: an assumed number for this measurement only); the 252-part
synthetic board as `place_big.rs` writes it. Library silk counts are drawings (one part's `place.library_silk` note
lists each).

| Board (parts) | place errors | KiCad DRC errors | KiCad warnings | parity | fiducials, least inset mm | edge parts, most recess mm | loads served / loads, least-loop max nH | decap-free load facts | spans | airwire mm | outline mm (mm²) | library silk cut / left out | CPU s alone / with KiCad |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| blinky (2) | 0 | 0 | {'lib_footprint_mismatch': 2} | 0 | 3, 4.35 | — | 0/0, 0.00 | 0 | — | 1.3 | 18.15 x 14.2 (258) | 5 / 2 | 0.04 / 1.52 |
| buck (13) | 0 | 0 | {'lib_footprint_mismatch': 9} | 0 | 3, 4.35 | 2, 0.00 | 1/1, 4.00 | 0 | SW 5.49/6 | 80.0 | 23.85 x 27.65 (659) | 36 / 6 | 0.33 / 1.61 |
| c3_usb (19) | 0 | 0 | {'lib_footprint_mismatch': 14} | 0 | 3, 4.35 | 1, 0.01 | 2/2, 5.20 | 0 | — | 236.6 | 34.35 x 30.6 (1051) | 61 / 7 | 0.26 / 1.54 |
| node (31) | 0 | 0 | {'lib_footprint_mismatch': 26} | 0 | 3, 4.35 | 2, 0.01 | 5/5, 5.59 | 0 | — | 339.3 | 30.05 x 30.6 (920) | 112 / 14 | 1.07 / 2.53 |
| ds2 (28) | 0 | 0 | {'lib_footprint_mismatch': 6} | 0 | 3, 4.35 | 5, 0.03 | 0/0, 0.00 | 0 | AIN0 19.93/30; AIN1 21.35/30 … | 413.2 | 47 x 25.4 (1194) | 57 / 14 | 0.19 / 1.67 |
| waist (228) | {'place.grid': 5} | 0 | {'lib_footprint_mismatch': 46} | 7 | 3, 4.35 | 1, 0.00 | 12/13, 6.80 | 1 | — | 6945.8 | 103.05 x 181.75 (18729) | 539 / 58 | 5.75 / 7.57 |
| synthetic (252) | 0 | 0 | {'lib_footprint_mismatch': 199} | 0 | 3, 4.35 | — | 0/0, 0.00 | 0 | — | 5801.2 | 205.85 x 36.6 (7534) | 984 / 72 | 3.67 / 5.21 |

- **KiCad finds no error on any board**, c3_usb and node included (their six hole_clearance errors were the PTH number
  on NPTH pegs). The only warnings are `lib_footprint_mismatch`, each a footprint whose library silk the silk pass cut,
  widened or left out (the stage's fact says which); KiCad's report stops at 199 per kind on the synthetic board.
  Nothing else: KiCad now judges every library drawing against every pad, its own included.
- **Every fiducial** of every board stands 4.35 mm in (JLC's 3.35 mm plus half the 2 mm mask opening). Blinky keeps
  three, on an outline of 18.15 x 14.2 mm (258 mm², against 231 at step 4: its free sides now grow from the parts' keeps,
  their reserved marks included).
- **Every edge part's face** is on the outline's side to the grid (at most 0.03 mm, DS2's off-grid header courtyards):
  the USB-C's front, buck's and node's JST housings, DS2's five headers, the waist's J_CELL (1.45 mm in at step 4).
- **The antenna's keep-out is the west edge** of c3_usb and node (x0 = 0, no courtyard west of it), and 6.4 mm deep.
- **Decaps serve loads.** c3_usb: U1.3V3 (four decaps, least loop 3.46 nH) and U2.VIN (two, 5.20 nH); node: U1.3V3
  (C_MCU, 5.59 nH), U4.VDD (C_3V3, 1.78), U4.VDDIO (C_BME, 2.89), U5.V+ (three, 1.59), U2.VIN (two, 1.76). No decap serves
  EN, CSB or the LDO's output. The module's 3V3 pin is still about 9 mm from its nearest decap on both boards (node
  C_MCU 8.83 mm, c3_usb C_3V3 8.95 mm, centre to centre): pin 3 is on the module's south side, where the USB-C docks
  directly below it and the keep-out takes the west; the loop numbers state the cost (§21.3). The waist's U_PEAK.VCC is
  served by none of V3V3's decaps (`place.load_undecoupled`); eleven of its ICs state no role for some rail pins
  (`place.load_role`).
- **Spans** are judged at place: buck's SW 5.49 mm against 6 (pass; 8.25 mm at step 4); DS2's six 30 mm spans pass
  (15.2-22.5 mm).
- The waist's five `place.grid` errors are its own off-grid lines (§19.4 question 10). Its seven parity warnings
  (LGU against AGND on C_11, J_TAIL and R_45) come from this conversion's sheet, not from placement: the board's pads
  carry the sheet netlist's names, and the sheet joins the two nets there.

**Tests.** Fast tier `cargo test`: 291 passed, 11 ignored (`fast2.log`; 280 before). Slow tier
`cargo test --release -- --ignored`: 11 passed in 199 s wall (`slow.log`), the examples' fixed point (68.7 s, every gen
line, cuts included) and KiCad's judgement of all four examples among them. Clippy `-D warnings` clean.

**Mutations** (`fix4mut.py`, `fix4mut2.py`, `mutations.log`): 22 mutations, each reverting one fix; 20 caught on the
first run. The two missed (the fiducial walk's wall: the examples no longer reach it once the free sides grow from the
keeps; a budgeted decap's loop dropped from the score: the draft coincided with airwire's) each got a test that catches
them (`a_blocked_fiducial_never_walks_past_the_far_inset`, the score check in `a_rails_budget_judges_the_decap_loop`).
The final fiducial measure (`outline::check_fiducials`) is a guard no board can trip while the walls hold.

### 21.3 Not fixed, with the reason

- **References judged nearer their part by bodies only** (minor, KiCad): the two near-ties the refuter found are 0.017
  and 0.02 mm, inside the uncertainty of its own body boxes (stroke included). Kept.
- **The ESP32's generated dot reads in line with zero margin** and **node's draft stands parts apart from what they
  hang on** (minor, marks): the dot keeps G6 as §4c states it; the draft's quality is the objective's (airwire for
  parts with no physics budget), which step 5's router objective replaces (§18.4).
- **The module's 3V3 pin draws its decaps from 9 mm** (above): the draft places the USB-C (second by pad count) docked
  against the module's south side before any decap. The AI's way is a `Place(to="U1.3V3")` for the decap it wants
  there, or a lock; the objective now measures and states the loop to the right pin.
- **Placement keeps no room for a core silk drawing** (found while fixing): a `SilkCircle` in the core near a part is
  judged by the silk pass after placement, so a draft may stand where it then names the draft's pad (`place.mark_core`).
  A pasted gen mark is unaffected (it was generated clear of every draft). A room for core drawings needs their owner
  before placement; left for the owner (question 26).
- **USBLC6's VBUS role**: its datasheet (ST, UMW) did not load (timeouts), so the examples' ESD array states no role and
  carries `place.load_role`; nothing is assumed.
- `placement_rules` and `foot::Clearances::of` still return empty with no `Board()`; `place` refuses such a design
  before either runs, so no default reaches a board.

### 21.4 Questions for the owner (in addition to §18.10, §19.4, §20.7)

20. **The loop budget's voltage.** Built: `Rail(transient_mv=)`, the one-sided excursion during the load step;
    `ripple_mv` stays the PDN sweep's steady peak-to-peak number. Question 17's datasheet numbers for the examples now
    need `transient_mv=`, `step_a=` and `step_ns=`.
21. **NPTH to a pad.** JLC's page has "NPTH to Track 0.2mm" and no NPTH-to-pad row; built: the 0.2 mm for any copper,
    pads included (the USB-C's GND pad stands 0.26 mm from its peg). Confirm, or a number for pads?
22. **Library silk printed within the fab's limits** answers question 12 by §4c ("fail on any") and the Python tree's
    trim: every KiCad passive's silk lines are cut or left out (they stand 0.10 mm from their pads at 0.12 mm width), so
    KiCad's `lib_footprint_mismatch` warns on most footprints (node 26 of 31). Question 14 (cut, not leave out, where a
    mark makes the outline yield) can now use the same cut; built as before (left out whole).
23. **Which decap serves which load.** Built: each decap serves the load its loop is least to, and decaps spread over
    unserved loads first; a decap's value (bulk against high-frequency) and its intended load are not modelled. Should
    the board file say it (a per-load requirement), or is `Place(to=)` the AI's way?
24. **The antenna's keep-out beyond the antenna area.** Built: the examples' keep-out covers the module's 5.4 mm antenna
    area (datasheet Figure 11-1) from the board edge; Espressif's base-board keep-out zone is in its Hardware Design
    Guidelines, not read here, and the module stands 1 mm in from the edge (`left=1`). Read the guide and size it?
25. **The fiducial page's "recommended" and "should"** are built as limits (1 mm copper, three markers) and its
    undefined keep-out as the mask opening (question 8); on a two-part board they grow the outline to 18.15 x 14.2 mm.
    Rails (question 4), or keep?
26. **Room for core silk drawings at placement** (§21.3).

## 22. Refutation round 5 (step 4), as fixed

Two refuters judged step 4 at `0815b69`: a regression check of round 4's fixes, and a completeness critic of the brief,
direction §0/§0.7/§4c/§5d/§6 and the owner-approved queue. Fixed in `71f6b48`..`7282b46` on `rust`. Each fix has a test
that a mutation reverting it fails: 44 mutations, every one caught (`fix5mut.py`, `mutations-final.log` and
`mutations-final2.log` in the session's `verify/rust4/fix5/`). Of those a run missed on the way, `no_spot` without
counts got a 2 mm outline in its test, the room's nearer-own rule is now mutated in both places it lives (the goldens
catch it: node prints 23 references with it, 20 without), and walking unanchored drafts against later locks is caught
by the slow tier's fixed point (it failed there before the fix, §22.1 #14). The silk pass trying the reserved spot
first was removed instead: it changed no measured reference. The measurements are
§20.9, the owner questions §20.10.

### 22.1 Fixed

| # | Finding (severity) | Fix | Test (mutations caught) |
|---|---|---|---|
| 1 | A declared `Outline()` with drafts placed nothing: the first unanchored draft stood centred on the outline's corner and every later one walked only right of or below what was placed, so blinky in a 30 mm outline placed 0 of 2 and buck in 60 mm 2 of 13; `place.no_spot` named no blocker (blocker) | `engine::place_unanchored`: candidates round everything placed on its four sides (`attach::around`, replacing `beside`), walked against what is earlier and filtered by every fixed item as a relation's are, the best by the objective; a declared outline's free room (candidates round its centre) only when none is legal, so a derived outline pasted into the core moves no draft; a draft whose signal nets have no earlier pad is anchored by its supplies (buck's converter); every `place.no_spot` counts its blockers (the edge path names what stood where the group started docking) | `a_declared_outline_drafts_its_unanchored_parts_inside_it`, `a_part_with_no_spot_names_what_blocks_it` (5 mm and 2 mm outlines), `a_draft_with_no_earlier_signal_is_anchored_by_its_supply` (4) |
| 2 | `loop_measure.py` and its known-answer tests not ported, unstated; placement assumed image return over any declared plane (major) | `pcbc-physics::loop_measure`: the routed board (`Board`: stack, copper, pads, zones), each net step the shortest route through its copper on the loop's side of its plane, the plane's and a plate pair's coverage screens, `measure`/`measure_all`; `close` is the judgement placement and verify share. Placement's loops close through it with `loops::PlaneCover`: the plane holds copper inside the outline (declared while drafting, the final one in the record, `Physics::set_outline`) and outside every keepout that bars a pour on its layer. Ten of the Python tree's eleven tests ported with their known answers; the eleventh measures routed examples and waits for step 5. The Python guess of which loops (a capacitor named `C…`, an IC by pad count) is not ported: place states each decap's load | the ten ported tests and `close_screens_against_the_cover_it_is_given`; `a_keepout_that_bars_the_pour_under_a_loop_withholds_its_number`, `the_record_reads_the_plane_against_the_final_outline` (17) |
| 3 | The `Objective` trait was not pluggable: `place` built `Physics` itself, `Score` was physics' closed struct, the record called `Physics`' own methods, §18.4's `bound` was gone (major) | `Score(Vec<f64>)` over the objective's own `tiers()`; `bound()` a lower bound; `MakeObjective` with a `Context` (design, compiled record, the `Physics` measure, scene, schedule) and `Input::objective`; the record and the verdicts are measured by `Physics` whatever drafted; `engine::best_of` scores candidates in the order of their bounds and stops at the first that cannot win (ties keep the earlier) | `another_objective_drafts_the_board_and_physics_still_measures_it` (an `East` objective drafts the decap east of its IC, the record names it and its tier, physics still measures the loop, its bound skips scores and changes nothing) (5) |
| 4 | References hidden got worse in round 4: node 8 printed of 31, not reported (major) | `room`: placement keeps a spot for each placed part's reference (KiCad's stroke font, outside every body, the silk clearance from every mask opening, drawing and other reserved spot, nearer its own body than any other, inside the outline), and the objective's tier `references left with no room` (its own, and each earlier spot it covers) after every physics tier and before airwire: it trades no nH or budget for a reference. Physics' bound is every other tier, so the room is found only for candidates that can still win; its ring search skips centres an obstacle certainly rules out | `drafts_leave_their_references_room`, the goldens (5) |
| 5 | The waist's LCSC symbols type TPS63001 and TPS61222 VOUT `power_in`: nine of V3V3's decaps served U_3V3.VOUT, U_PEAK.VCC got none, no fact (major) | easyeda2kicad writes EasyEDA's one `power` pin type as `power_in` (easyeda2kicad 1.0.1, `kicad/export_kicad_symbol.py`, `ee_pin_type_to_ki_pin_type`; https://github.com/uPesy/easyeda2kicad.py, read 2026-11-07): a symbol that records an `LCSC Part` (easyeda2kicad writes it) marks those pins `power_undirected`, and their role is unstated until `pin_roles=` says it. `place.load_role` says why. The waist now has no load stated and 16 `place.load_role` facts: its parts need datasheet roles (§20.10 question 29) | `an_easyeda_power_pin_is_no_load_until_its_role_is_stated` (2) |
| 6 | Round 4's new facts could each be removed with every test passing; §21.2 called the final fiducial guard unreachable, and a pinned fiducial reaches it (minor) | tests | `each_new_fact_is_raised_where_it_applies`: a pinned `Fiducial("FID1", at=(2, 2))`, a load no decap serves, a Pair member with no Path, a profile with no copper, a reference the font table lacks (5) |
| 7 | The waist's refused off-grid `Place()` lines are drafted elsewhere and turned, against `place.grid`'s wording (minor) | `place.grid` now says the line is refused and the part drafted as if it were not written, `layout.gen.star` saying where | wording; the refusal's test stands |
| 8 | Unsourced search bounds remained (50 mm walk world, 4000 rings, 100000 dock steps, the reference rings' 50 mm) (minor) | walks and docks run until free, at a wall or past what the scene holds (each step moves a grid step or more); the walk world is what the scene holds, no margin; the move engine's rings stop once a ring is past every obstacle; the reference rings stop at the board. The edge-face tie (1 µm) is a measuring tolerance, added to question 13 | `a_move_reports_every_knock_on` (the ring bound) (1) |
| 9 | Move engine: an accepted lock with no room got `move.needs_accept`; knock-on tests thin (minor) | `move.no_room` for an accepted lock with no clear pose | `a_move_reports_every_knock_on`: the derived outline grows, the fiducials are reported as knock-ons, an accepted lock moves (1) |
| 10 | A declared `Loop(max_nh=)` untested, judged without ESL and no `place.esl` (minor) | `place.esl` for a declared loop too | `a_declared_loop_is_measured_and_its_missing_esl_stated` (2) |
| 11 | `Region()` gave a generic `load.eval`; the census of dropped statements left out the drawings and `Thermal(across_planes=, fill=)` (minor) | `table::DROPPED`: `Region`, `Omit` and the twelve board drawings (`Line`, `Rect`, `Circle`, `DrawArc`, `Poly`, `Curve`, `Text`, `TextBox`, `Group`, `Image`, `Table`, `Dimension`) are `lang.dropped` naming why and what says it instead, listed by `pcbc lang`. Census: no example, fixture, DS2 or waist file calls a drawing; `Thermal(across_planes=True)` is node's only use of either keyword, its consent to vias through the planes, which is copper (step 5's router), not a requirement's | `the_layout_core_checks_each_line_alone` (`Region`, `Text`) |
| 12 | The Python comparison and DS2's loops were not measured again (minor) | measured (§20.9) | — |
| 13 | KiCad's silk findings are warnings that cannot fail the stage (minor) | a silk item (`silk_overlap`, `silk_over_copper`, `silk_edge_clearance`, `text_height`, `text_thickness`) is a `place.drc` error whatever KiCad's severity: each is a fab limit the generated rules hold, and §4c fails on any | `a_silk_fab_limit_fails_the_stage_whatever_kicads_severity` (a stand-in judge) |
| 14 | Found while fixing #1: an unanchored draft walked against later locks too, so one gen line pasted (node's `C_MCU_HF`) moved other drafts; the examples' slow fixed point failed | walked against what is earlier, as above | the slow tier's `every_example_places_clean_and_its_gen_lines_are_a_fixed_point` (1) |

Also found and fixed: the loop screen sampled a conductor lying on the plane at h/2 = 0 steps and never ended (a
mutation exposed it); the reference text box was measured again per candidate (the silk pass's cost on 252 parts).

### 22.2 Not fixed, with the reason

- **The ESP32's 3V3 pin draws its decap from about 9 mm** (§21.3): node's U1.3V3 loop is 4.64 nH; Python's poses give
  1.24 nH (§20.9). The USB-C docks below the module before any decap is drafted, and decaps spread over the loads first.
  The AI's way is `Place("C_MCU_HF", to="U1.3V3")`; question 31.
- **The waist's sheet** (`pcbc sch` rc 1, KiCad ERC 4 `pin_not_connected`, the netlist differs) and its 7 parity
  warnings come from the reconverted copy's sheet, not from placement.
- **Placement keeps no room for core silk drawings** (question 26) and the USBLC6's VBUS role (no datasheet loaded).

## 23. The owner's answers (2026-11-07), as built

The owner answered step 4's questions (§20.10) with "go" and five instructions. Each is recorded here: the answer,
what it became, and the test that holds it. Every §20.10 question not named takes the default §20.10 states: 1
(courtyards may not overlap, nothing more), 2 (an edge part faces the side its courtyard reaches farthest; a tie is
`place.edge_face`), 3 (`fail` at place only for a length bound and a span; loops are evidence), 4 (fiducials on the
board), 5 (§4c's 0.20 mm mark clearance), 6 (the along-edge default centred on what is earlier), 8 (JLC's 3.35 mm as
the mask opening's edge), 11 (`place.no_courtyard` stands on the pads' box), 14 (cut, not left out), 15 (a `+` mark's
size asked when a board has one), 16 (thermal separation by the AI's pin), 18 (the references' room as a tier after
physics), 19 (the fab's 0.15 mm silk to silk), 20 (`Rail(transient_mv=)` the one-sided excursion), 21 (0.2 mm NPTH to
any copper), 22 (library silk printed within the fab's limits), 23 (`Place(to=)` says which decap serves which load),
25 (the fiducial page's "recommended" and "should" as limits), 26 (no room for core silk drawings until a board pins
one), 28 (the loop screen's `DISPLACED_MAX` and `LORENTZ_REACH` as the Python tree's docs state them), 29 (an
easyeda2kicad `power_in` is unstated until `pin_roles=` says it), 30 (unanchored drafts on any side by the objective),
32 (KiCad's silk findings are errors at place). 7, 9 and 12 were answered by round 4.

### 23.1 The answers

| # | The owner's answer | What it became | Test |
|---|---|---|---|
| 31 | Schedule each decap straight after its load, so the parts that crowd the load's pin cannot take its spot first; measure node's ESP32 3V3 loop and every example's; keep the paste fixed point; update the goldens | `pcbc-place::decoupling` reads the decaps and loads once from the circuit (`Decoupling::of`: what `Physics::new` read inside itself before; the objective now takes it), and `engine::schedule` deals each decap to a load of its rail: in base order, each to the load with the fewest decaps so far (a `to=` decap counts for the load its line names), ties to the load scheduled first, and drafts it straight after that load's slot. A decap that is a relation's own part or target, an edge part, or on a rail with no load keeps its place. The deal is the objective's own first physics tier (every load a decap before any gets a second) moved into the schedule; it reads the circuit and the core's relations only, never whether a line is a lock, so gen pasted into the core deals the same | `each_decap_is_drafted_straight_after_a_load_of_its_rail` (the order U1, C1, C2, U2, C3, C4, J1, R1 with C4's `to=` counting for U2; each load served by its dealt decaps); the goldens; the slow tier's fixed point on every example |
| 17 | Fill each example rail's transient inputs from its parts' datasheets, each cited with the URL and the table; a number no datasheet gives stays missing; report each decap's loop against its budget | Written on each rail's own line (one `source=` per statement: the language holds one, so each field's citation is a clause of it, `transient_mv: …; step_a: …`). **buck 5V**: `transient_mv=250`, `step_a=1.5` (TPS54202 SLVSD26C Table 7-1: 1.5 A load step, ±5 %), `step_ns=6000` (Figures 7-10/7-11: 250 mA/µs, so 1.5 A in 6 µs), `ripple_mv=30` (Table 7-1); its budget is derived: 1000 nH. **buck VIN**: `ripple_mv=400` (Table 7-1); its load is the converter's high-side switch, whose step and edge the datasheet does not state, so `transient_mv`, `step_a`, `step_ns` stay missing. **c3_usb and node 3V3**: `step_a` 0.35 A (ESP32-C3-MINI-1 datasheet v2.2 Table 6-4, TX 802.11b peak 350 mA; node adds the BME280's 0.714 mA IDDP, BST-BME280-DS001-24 Table 1: 0.350714 A), `transient_mv` 238.95 (node 238.926) mV: AP2112-3.3's low 3.2505 V (DS39724 Rev. 2-2, VOUT min ×98.5 %) less its load regulation at the step (1 %/A max) down to the module's VDD33 min 3.0 V (Table 6-2); node's 3V3 `ripple_mv=50` (BME280 Table 1, "ripple max. 50 mVpp"). **c3_usb and node VBUS**: `step_a` the same step through the LDO, `transient_mv=1000.5` (4.75 V down to the AP2112-3.3's 3.3495 V top plus its 400 mV max dropout). No datasheet gives the ESP32's TX current edge (the module datasheet and Espressif's hardware design guidelines state the peak, never its rise), so `step_ns` stays missing on both and no budget is derived (`rail.partial`, naming only `step_ns=`). blinky's VCC has no load pin and no decap: nothing to fill | `the_examples_rails_carry_their_datasheets_transient_inputs` (buck 5V's 1000 nH from three inputs citing the TI URL; VIN missing all three; each ESP32 rail missing only `step_ns`; 3V3's source cites Tables 6-4 and 6-2 and both URLs; every load's record states no budget) |
| 24 | Size the ESP32 antenna keep-out from Espressif's own documents, cited; apply it in the c3_usb and node cores | Read: the module datasheet v2.2 points its keep-out to the ESP32-C3 Hardware Design Guidelines, "General Principles of PCB Layout for Modules" (https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32c3/pcb-layout-design.html, read 2026-11-07): the antenna is best outside the base board or at its edge with the feed point close to it; otherwise the board is cut away round it, the clearance area reaching at least 15 mm past each side of the antenna and past its tip (figure "Keepout Zone for ESP32-C3 Module's Antenna": Min15 three ways, the board notched to the antenna area's depth). The MINI-1's antenna area is 5.4 mm deep (datasheet Figure 11-1). The cores now stand the module as an edge part at the north-west corner (`Place("U1", edge="left", top=0, rotate=90)`: its tip on the west edge, its north side on the north edge, so the clearance past the tip and north of it is off the board) with two keep-outs: `ANTENNA` (0, 0, 5.4, 13.2), the antenna area, no copper, `edge="top"`; `ANTENNA_CLEAR` (0, 13.2, 5.4, 28.2), the 15 mm south of it along the west edge, no copper and no footprints, `edge="left"`. A keep-out that bars footprints now holds out the courtyard (KiCad's rule area judges the footprint; before, the whole keep with its silk and reserved mark, which barred the module's own silk line touching the clearance); KiCad finds no error on either board | `the_examples_hold_what_refutation_round_4_found` (left side `keepout ANTENNA_CLEAR`, top `keepout ANTENNA`, the module's courtyard at (0, 0), both keep-outs 5.4 mm deep, the clearance 15 mm from the antenna's side and barring footprints, no courtyard in it); KiCad's DRC on both (slow tier) |
| 13 | Write the measuring tolerances into direction §4c as owner preferences and make the code cite them | direction §4c "Measuring tolerances (owner preference, 2026-11-07)": `FIT_TOL` 0.03 mm, `BODY_TOL` 0.05 mm, `ROUND_TOL` 10 %, the edge-face tie 1 µm. `orient::FIT_TOL`/`BODY_TOL`, `silk::ROUND_TOL` and `engine::EDGE_FACE_TIE_NM` (was a bare `1_000`) cite it; the silk pass's number record states the three as "owner preference", direction §4c. The `place.silk_number` warning (a measuring tolerance with no written source) can no longer fire and is removed with its code | the record's numbers (`placement.silk_numbers`); no run states `place.silk_number` |
| 10 | Rewrite the waist copy's five off-grid lines onto the grid and re-measure it | In the converted copy (`scratchpad/r23/waist`, from `r5-refute-regress/boards/waist`; the original untouched), each `at=` moved to the grid point the refusal named: C_83 (42.25, 25.75), C_84 (44, 28), L_3V3 (50.2, 27.25), R_98 (41, 21.5), R_106 (63.2, 26.95), each line's comment giving the old value. The waist now places with no error | measured (§23.3) |

### 23.2 Found while applying them, fixed

- **buck's SW span broke** (7.35 mm against 6) once its input decaps were drafted straight after U1: they took the
  room next to SW before the inductor and the boot capacitor. The buck core now pins the switch node as TI's layout
  guideline says ("keep the SW trace as physically short and wide as practical", SLVSD26C 7.4.1): `Place("L1",
  to="U1.SW")` and `Place("C_BOOT", to="L1.1")`. SW is 3.66 mm across (pass at place).
- **The references' room broke the paste fixed point on buck** (the slow tier: buck's derived `Outline` pasted moved
  R_FB_TOP). A derived outline's free side is not known while the draft is made, so R_FB_BOT's reserved spot stood
  past where the top side then ended; pasted as a declared outline, the room was searched inside it and R_FB_TOP
  drafted elsewhere. Now a derived outline's free sides hold every reserved spot with its ink to the edge
  (`outline::hold_refs`, `Scene::ref_reach`), and an edge group's side is fixed before its members commit, so their
  spots are found inside it. The slow tier's fixed point holds on every example (it failed before the fix).
- `engine.rs` carried a dead `let _ = GRID_NM;`: removed.

### 23.3 Measurements (2026-11-07, KiCad 10.0.6, release build; `m23.sh`, `m23table.py`, `table.md`, `decaps.txt` in the session's `verify/rust5/owner23/`)

The examples as committed; the DS2 copy as round 5's refuter converted it; the waist copy of #10; the 252-part synthetic
board. CPU is user + sys on a machine shared with other work (load average 120 to 160).

| Board | parts | place errors | KiCad DRC errors | KiCad DRC warnings | parity | ERC errors/warnings | netlist | grid | marks req, opt | refs printed | decap loop L vs budget (nH) | airwire mm | outline mm (mm²) | CPU s alone / with KiCad |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| blinky | 2 | 0 | 0 | {'lib_footprint_mismatch': 2} | 0 | 0/2 | equal | 0 | 1/1, 0/0 | 2/2 | - | 1.3 | 18.15 x 14.2 (258) | 0.03 / 1.76 |
| buck | 13 | 0 | 0 | {'lib_footprint_mismatch': 9} | 0 | 0/12 | equal | 0 | 3/3, 0/0 | 10/13 | U1.VIN 3.37 not_checked | 106.4 | 30.3 x 23.4 (709) | 0.23 / 2.05 |
| c3_usb | 19 | 0 | 0 | {'lib_footprint_mismatch': 14} | 0 | 0/56 | equal | 0 | 2/2, 1/2 | 17/19 | U1.3V3 3.13 not_checked; U2.VIN 3.89 not_checked | 260.7 | 29.05 x 36.55 (1062) | 0.41 / 2.22 |
| node | 31 | 0 | 0 | {'lib_footprint_mismatch': 26} | 0 | 0/74 | equal | 0 | 4/4, 3/4 | 25/31 | U1.3V3 1.55 not_checked; U4.VDDIO 0.99 not_checked; U4.VDD 0.95 not_checked; U5.V+ 1.79 not_checked; U2.VIN 1.94 not_checked | 382.1 | 32.3 x 36.55 (1181) | 1.49 / 3.32 |
| ds2 | 28 | 0 | 0 | {'lib_footprint_mismatch': 6} | 0 | 0/30 | equal | 0 | 1/1, 0/0 | 25/28 | - | 413.2 | 47.0 x 25.4 (1194) | 0.22 / 2.04 |
| waist | 228 | 0 | 0 | {'lib_footprint_mismatch': 46} | 7 | 4/180 | differs | 0 | 22/22, 2/2 | 191/228 | - | 6962.6 | 103.05 x 181.75 (18729) | 3.97 / 6.52 |
| synthetic | 252 | 0 | 0 | {'lib_footprint_mismatch': 199} | 0 | 0/168 | equal | 0 | 36/36, 9/12 | 163/252 | - | 5225.2 | 98.15 x 128.2 (12583) | 14.04 / 16.65 |

**Each decap's loop against its budget** (nH, the load it serves; the verdict at place):

| Board | decap → load, loop nH, verdict |
|---|---|
| blinky | - |
| buck | C_IN1→U1.VIN 3.37 not_checked; C_IN2→U1.VIN 4.06 not_checked; C_OUT1 none not_checked; C_OUT2 none not_checked |
| c3_usb | C_VBUS→U2.VIN 3.89 not_checked; C_VBUS_HF→U2.VIN 4.05 not_checked; C_3V3→U1.3V3 3.46 not_checked; C_3V3_HF→U1.3V3 3.13 not_checked; C_MCU→U1.3V3 4.08 not_checked; C_MCU_HF→U1.3V3 4.45 not_checked |
| node | C_VBUS→U2.VIN 1.94 not_checked; C_VBUS_HF→U2.VIN 2.13 not_checked; C_3V3→U1.3V3 1.63 not_checked; C_3V3_HF→U4.VDDIO 0.99 not_checked; C_MCU→U5.V+ 1.79 not_checked; C_MCU_HF→U4.VDD 0.95 not_checked; C_BME→U4.VDD 1.23 not_checked; C_OPA→U1.3V3 1.55 not_checked |
| ds2 | C4 none not_checked; C5 none not_checked; C6 none not_checked |
| waist | 35 decaps (C_1 … C_89), each serving no stated load (none), not_checked |
| synthetic | - |

- **node's ESP32 3V3 loop is 1.55 nH** (C_OPA, drafted straight after the module; C_3V3 1.63), against 4.64 at §20.9
  and Python's placement's 1.24. Its other loads: U4.VDDIO 0.99 (1.27), U4.VDD 0.95 (3.17), U5.V+ 1.79 (1.59), U2.VIN
  1.94 (1.94). c3_usb's U1.3V3 is 3.13 (3.50; Python 3.88; a 2-layer board, its plane 1.6 mm down), U2.VIN 3.89 (3.90);
  buck's U1.VIN 3.37 (4.00).
- **No decap is judged on any board**: every rail with a load lacks the step's edge time (above), and buck's 5V, the
  one rail with a derived budget (1000 nH), has no load pin on the board (its load is off the board through J_OUT), so
  C_OUT1/C_OUT2 serve none. DS2's three decaps and the waist's 35 serve no stated load (round 5's `place.load_role`).
- **The antenna's clearance** costs board: c3_usb 29.05 x 36.55 mm (1062 mm², 1024 at §20.9), node 32.3 x 36.55
  (1181, 1158).
- **References printed** against §20.9: buck 10/13 (10/13), c3_usb 17/19 (16/19), node 25/31 (23/31), the waist
  191/228 (190/228), synthetic 163/252 (161/252). Optional pin-1 dots: c3_usb 1 of 2 and node 3 of 4 (2/2 and 4/4):
  an optional dot with no legal spot is a note, never an error (§4c).
- **The waist places with no error** (five `place.grid` at §20.9); its ERC, netlist and 7 parity warnings are the
  reconverted sheet's, as before.

**Test tiers.** Fast `cargo test --workspace`: 316 passed, 11 ignored, 109 s wall under the machine lock (314 at
§20.9, and the two new tests above; `fast.log`). Slow `cargo test --release --workspace --no-fail-fast -- --ignored`:
11 passed, 186 s wall, the examples' fixed point 114 s of it (`slow2.log`). A first run (`slow.log`) failed
`pcbc-sch`'s timing test `scaling` (0.18 s to 0.64 s, over its 3x, at load average 160; the sheet is untouched here)
and, failing fast, ran nothing after it; the rerun at a lower load passed it. Clippy `--workspace --all-targets -D
warnings` clean (`clippy.log`).

**Mutations** (`mut23.py`, `mutations.log`): the deal turned off and a relation decap's count dropped each fail
`each_decap_is_drafted_straight_after_a_load_of_its_rail`; a footprint keep-out judged by the keep again fails
`the_examples_hold_what_refutation_round_4_found`; the free sides' hold of the reserved spots is the slow tier's fixed
point (it failed without it, above).

### 23.4 Open

- **No ESP32 rail is judged**: the TX current's edge time (`step_ns`) is in no Espressif document read; a bench
  measurement, or an owner number with its source in direction.md, would derive both rails' budgets.
- **buck's VIN**: the TPS54202's high-side switch current step and edge are not in its datasheet; VIN's transient
  inputs stay missing.
- **The antenna's notch**: Espressif cuts the base board away in the clearance; a rectangular `Outline` cannot, so the
  15 mm south of the antenna keeps its board material (nothing stands in it). An outline with a notch, or the antenna
  past the edge (a part overhanging the outline), would need a vocabulary the place stage does not have.
- **USBLC6's VBUS role** (no datasheet loaded) and the waist's parts' roles (§20.10 question 29) as before.

## 24. Step 5: copper, as designed

Written 2026-11-07 from three independent designs (AI-first, rules-first, structure-first) for the copper stage:
the AI's copper vocabulary, the legality judge, `draw`, and the copper's emit and KiCad judgement. Where they disagreed
this records the choice and why, by direction §0 (the physics spec is the main input; known, proven tools validate it;
pcbc builds only what is missing; every enforced number is a physics requirement with its source, a cited fab limit or
an owner preference written in direction.md; a missing input is a fact; errors are facts, never suggestions), §0.4b
("draw is the AI's router; snapping is a guide, never an error"), §0.7 (track angles, pairs' names) and §5d. Builder A
builds the vocabulary, the model, the judge, the emit and KiCad's judgement and the copper verdicts (§24.1-§24.8);
builder B builds `draw`/`rip`, the pairs' KiCad names and the measurements on the seams §24.9 names. The router search
and pattern copper (taps, thermal arrays, stitching) are not step 5: `docs/router-decision.md`'s trial decides, on the
commands this step ships.

### 24.1 The loop, and where each piece lives

The AI routes a board with three commands, each a fresh process: `pcbc judge board.star --json` (everything the
judge can say: what is open, what is wrong, each with its numbers), `pcbc draw` (lays copper as `layout.core.star`
lines, reporting every snap as a fact) and `pcbc rip` (removes lines by id). `pcbc route board.star` is the stage:
it places (§18), judges the copper, writes the routed board, has KiCad fill and judge it, and writes the verdicts. In
step 5 it has no search; generated copper is empty.

```
pcbc-geom    (new) exact integer geometry on nm (Shape, the predicates), the uniform-bins index (moved from pcbc-place)
pcbc-model   + copper.rs (Track, Via, Angles: decisions), placed.rs (PlacedBoard: the placed pads, holes, keepouts,
               outline, as place leaves them), BoardPrim::{Segment, Via, Zone, Group}; Pad gains its angle, layers, drill
pcbc-lang    Track(), Via(), Angles() in layout.core.star, in the one table (`pcbc lang`), each checked alone
pcbc-place   writes `Output::placed: PlacedBoard` (one scene for both stages: place builds it, the judge reads it)
pcbc-judge   (new, pure) the scene, every rule, connectivity, incremental judging, the copper .kicad_dru, copper verdicts
pcbc-kicad   the board writer's segments, vias, zones and groups (and their decompile and gen lines); dru rules gain
               max, layer and assertion forms
pcbc-ext     `pcb_drc` with `--refill-zones`; unconnected items read as items, not a count
pcbc-stage   copper.rs: the placement reused or recomputed, `judge`, the route stage
pcbc-cli     `pcbc judge`, `pcbc route`
```

**Decided against.** Design 3's crate move of `Rect`/`Turn`/`Pose` into a new geometry crate: they are serialised model
types and every stage names them; `pcbc-geom` depends on the model for them instead, and takes what is new (exact
predicates) plus what was place's alone (`Bins`). Design 1's per-command stamp of the placement statements: the stage
keeps one placement cache (§24.7) keyed by what placement reads, which copper edits never touch.

### 24.2 Vocabulary (`layout.core.star`; decisions only, one line each, every line a lock)

| Statement | One line is | KiCad image |
|---|---|---|
| `Track(NET, id=, layer=, pts=[(x, y), …], width=, link=)` | one polyline on one copper layer | one `segment` per leg; the link's group |
| `Via(NET, id=, at=(x, y), drill=, diameter=, link=)` | one through via | one `via`; the link's group |
| `Angles(extra=[(a, b), …], source=)` | §0.7's opt-in extra exact directions, declared once | an `assertion` rule's extra terms |

- **Points are coordinates**, mm with at most six decimals (KiCad's nanometre); a value whose six-decimal text does
  not round-trip, or a repeated point (a leg of no length), is refused (`copper.point`). A pad named as a point (design
  1's `"J_IN.1"` in `pts=`) is `draw`'s grammar, resolved to the pad's centre when draw writes the line: the core holds
  the geometry the board will carry, so the board is what was reviewed (direction §4).
- **One layer per Track** (designs 2 and 3; design 1 put layer changes inside one line). Three rules are defined per
  track (the bend between its consecutive legs, pad entry, the neck), and a polyline on one layer is exactly a KiCad
  group's segments chained end to end. A layer change is two Tracks sharing an end point and the Via line(s) at it;
  `draw` writes all of them with one id prefix, so `rip` takes the whole drawn route back.
- **`id=` is required and unique in the file** (`copper.duplicate`): it is the AI's handle (rip, facts, groups) and
  never a line number (Python's handles by gen line number broke on every edit). Draw assigns `NET-k`.
- **`width=` omitted** is the link's governing compiled width on that layer (§12.1), or for copper of no link the
  fab's narrowest track (direction §5b: a branch no path names is the class floor). So a changed `amps=` re-widens
  drawn copper and the judge says what that breaks. A link whose width compile does not derive (no `temp_rise_c=`) has
  no width to lay: its Track must write one (`copper.width_unknown`, an error at the line; the copper is not laid).
  A written width under the compiled one is laid as written and judged (`judge.width`): never silently widened.
- **`drill=`/`diameter=` omitted** is the profile's via (its base-price via, §12.3); compile's larger drill for a link
  whose current needs it is `draw`'s choice to write. Under the fab's minimums is refused at the line (`copper.via`).
- **`link=` is the compiled link's key** as `CompiledLink` spells it (`"J_IN.1->C_IN2.1"`, `"J1.A4B9->tee(J1.VBUS)"`),
  optional: copper with none is the net's off-path copper. Design 2 measured attribution instead of writing it; design 1
  and 3 wrote it. Written, because the tee and junction rules need to know which copper is which link, and a measured
  attribution of a tee's copper is exactly the ambiguity those rules judge; draw infers it from the ends (the AI rarely
  writes it) and the judge verifies it (a link's copper must join its two stations, `judge.open`). An unknown or
  ambiguous key is `copper.link` at the line, and the copper is judged as off-path.
- **`Plane(net, layer)` stays in `board.star`** (§3.3) and is emitted as a zone over the outline on its layer.
- **Gen** (`routed/layout.gen.star`) holds the placement's decision lines, generated copper decisions (none in step 5),
  then one primitive per line: `Segment`, `Via`, `Zone`, `Group` beside place's. The paste fixed point holds as in
  steps 3-4: gen's decision lines pasted into the core route the board the same (pinned by a test; with no engine the
  copper half is the identity, and the engine seam keeps the proof shape).
- **Dropped from Python:** `Seg()`/`Via()` with `locked=True` (every core line is a lock), `Omit`, `reserve`, `Pour`
  in the core (a plane is physics in the board file), handles by gen line number, arcs (no vocabulary until a board
  needs an arc corner: §0.7 makes them opt-in and none has opted in).

### 24.3 Geometry (`pcbc-geom`): exact on integer nanometres

- A **Shape** is a convex core (a point, a segment, or a convex polygon) swept by a radius, every coordinate an `i64`
  in nm. A track leg is its centre-line segment swept by half its width; a via is a point swept by its land's radius;
  a hole a point (or an oval's segment) swept by half its drill; a pad is the union of its convex pieces (§3.1's
  `Convex`, read by `pcbc-kicad`). An odd-nm width's half is rounded up (1 nm larger copper, never smaller).
- **Every predicate is exact**: "is the gap at least `c`" compares squared distances in `i128` (point to segment as
  `cross² >= R²·len²` inside the projection, `|AP|² >= R²` outside; segments by exact orientation tests; polygons by
  their edges and a containment test). Coordinates of a board up to 1 m are under 10⁹ nm, so every product stays
  under 10³⁷, inside `i128`. Python's `EPS_MM`, `ENTRY_EPS_MM`, `AXIS_TOL_NM` and `_TOL` have no counterpart.
- **The one rounding:** a pad turned off a quarter turn inside its footprint has irrational corners; each is rounded
  to the nearest nm and the piece's radius grown by 1 nm, so the shape is a superset, and the item records
  `exact: false` (its gaps are lower bounds, and the fact says so). A gap printed in a fact is the exact squared
  distance's square root in `f64`: a report, never a verdict.
- **Angles**: a leg (dx, dy) is legal when dx = 0, dy = 0 or |dx| = |dy|, or it is parallel to a declared extra
  direction (a, b): dx·b = dy·a. The bend between consecutive legs is the angle between them, exact for every pair of
  octile legs (multiples of 45°) and for 90° minimums on any pair (the dot product's sign).
- **`Bins`** (moved from `pcbc-place::index`, which re-exports it): one uniform grid per copper layer and one for
  holes. The cell is an engine parameter that cannot change an answer: a test judges every example at three cell
  sizes and requires the same findings.

### 24.4 The judge (`pcbc-judge`, pure, milliseconds per question)

**Scene.** `PlacedBoard` (every placed pad in world nm with its net, pin, copper per layer, hole, plated or not, and its
two axes; the NPTHs; the keepouts; the outline) plus the copper (`Track` legs, `Via`s) and the planes. Each item
carries its net (`[no net]` printed as such, never invented), layers, link, id and the core line it came from.

**Numbers** (`Rules::of(design, compiled)`): compile's clearance per class pair (internal and external), raised by a
`KeepAway(mm=)` on that net pair; floored per item kind at the fab's cited numbers (track to track `clearance_min`, pad
to anything `pad_track_clearance`, hole to copper by hole kind, hole to hole, edge); a class pair compile did not derive
is judged at the fab floor and its verdict stays `not_checked` with compile's fact. Widths, layers, vias per change, the
larger drill, the via budget, the impedance band, all from `CompiledLink`/`CompiledLine`. **The search radius** is the
largest of every number above plus the largest item radius, computed at scene build: no cap (Python's `_MAX_NEED`
3 mm hid any larger clearance; a test with a 10 mm `KeepAway` holds it).

**Rules.** Each is a module stating its reason; each finding is a `Fact` with its code, the ids, the measured and
required numbers, the core lines.

| Code | Rule | Kind / source |
|---|---|---|
| `judge.clearance` | copper to another net's copper at least the pair's clearance, by layer (inner/outer) and item kind | P: IPC-2221C Table 6-1 via compile; `KeepAway`; F floors |
| `judge.hole` | a hole to another net's copper (via, PTH, NPTH numbers); hole to hole (via or pad), any net | F (JLC, §12.3) |
| `judge.edge` | copper and holes inside the outline by the edge clearance (from its centre line, where the fab cuts and KiCad measures) | F |
| `judge.keepout` | a track or via inside a rule area whose words forbid it, on its layers | the AI's `Keepout` |
| `judge.via_in_pad` | a via hole over pad copper, unless the profile's `via_fill` is IPC-4761 VII | F (§3.3: the only fill a pad may sit on) |
| `judge.angle` | every leg H, V or 45° on integer nm, or a declared extra direction | O: direction §0.7 |
| `judge.bend` | the angle between consecutive legs of one Track at least `Fab(min_bend_deg=)`; never between Tracks (branches of a junction), never across a via | O: §0.7, a profile setting, default 90° (owner preference) |
| `judge.entry` | a leg whose centre line runs inside a pad of its net runs along one of the pad's axes through its centre | O: §5d |
| `judge.width` | a link's copper at least its governing width on that layer, within the impedance band when it has one; off-path copper at least `track_min` | P (compile) / F |
| `judge.layer` | a link's copper only on the layers its Path allows | P (`layers=`, impedance layers) |
| `judge.neck` | narrower copper only as a neck: ends inside a station pad of its link, at most the pad's width across its leg, at most 1 mm past the pad, ending in the link's full-width copper or a via of the net | width P; 1 mm O: direction §5b ("about 1 mm", decision 1) |
| `judge.via` | each layer change of a link has at least `vias_per_change` of the profile's barrels, or one of `one_via_drill`; a Path's vias within `vias_max`; none where `vias=False` | P (IPC-2221B via compile; the Path) |
| `judge.junction` | (a) links of one path meet only at their shared station's pads; (b) a link of an `amps=` path meets the rest of its net only at its own station pads; (c) a sense path meets the rest of its net only at its first station's pads; (d) a link of an `amps=` or sense path, or a tee's lead or trunk, touches no pad of its net but its stations' (a plain Path's links are held to (a) alone, and on a path of more than two stations to off-path copper too: §25.6, §25.20 question 3) | T: one current per link; Kelvin sense (§5b); station order follows (KAT 1: KiCad cannot express it) |
| `judge.tee` | a tee's leads and trunk meet only inside the tee disc; the tee point within the station's span of every pad; the trunk touches no station pad; nothing else of the net ends on the station | T: owner 2026-10-18 (§5b); the disc's radius derived (below) |
| `judge.sliver` | two pieces of one net closer than `clearance_min` without touching | F: the etch can bridge them (KAT 7: KiCad cannot) |
| `judge.open` | a link whose copper does not join its two stations; a net in more than one piece | correctness: no board ships open (direction §5) |

- **Meeting** (one definition for (a)-(d) and the tee): two pieces of one net meet where their copper touches (exact).
  A meeting the rule keeps apart is legal at an allowed region when every contact of the two lies inside it: inside a
  pad's exact copper to within τ (§25.6 A, the link inference's own test), or inside the tee disc; a pad's own touch
  lies inside that pad. Any other touch is a meeting outside it. One predicate, on pcbc's own copper and on a model's:
  it replaces Python's two dilations ("inside a pad" grown by the clearance for the router and by the process floor
  for the check, ai-tools §9.3/§9.7) and its witness-and-deep-parts clip.
- **The tee disc** has radius r = (c + w) / (2 sin 22.5°) − c, c the net's clearance and w the widest of the tee's
  links: two legs leaving a point in different octile directions (at least 45° apart, §0.7) are within c of each other
  until their centres are (c + w)/(2 sin 22.5°) from it. Derived, as Python's `tee_radius` was (its 45° was the old
  135° rule's; it is now the least angle between two octile directions).
- **Dropped from the judge, with the reason:** the ground bridge (check owns it from the netlist, audit G5; in copper it
  is a clearance); tap stubs and pour joints (pattern copper, left on the engine seam; padne judges pour joints at
  step 6); Python's minimum leg 0.2 mm (`MICRO_MM`, from KiCad's `track_segment_length` warning: no physics, fab or
  owner source; question 3) and with it the sub-grid jog exception (§5d's one jog existed only because of the minimum
  leg: a jog outside a pad is any 45° leg, and the entry rule judges only legs inside pads); the separate
  `chain_order` (station order is (a) plus each link's connectivity); the index cell size as a number.

**Connectivity.** Union-find per net over touching items (exact), pads included. A via, or a through-hole pad, of a
plane's net on that plane's layer joins the plane: an assumption until KiCad fills, stated on every connectivity
verdict and checked by KiCad's unconnected items at the stage. **`open`** lists what is left for the AI: per Path link,
its key and role (link, lead, trunk), its stations' pads with centres and layers, its width per layer, the via spec and
count per change, the vias left in its Path's budget, and the nearest pad pair between its unjoined ends; per net no
Path names, its pieces and the nearest pad pair between them.

**Incremental.** `Judge` holds the findings keyed by (rule, ids) and the per-net results. A `Change` (items added,
items removed) drops the findings naming a removed item, judges each added item against its index neighbours within the
radius and against each other, and re-runs the net-level rules (width and neck, vias, junction, tee, open) for the
nets the change touches only. A property test applies random add/remove sequences on every example and requires the
incremental judgement to equal a full re-judge after every step.

### 24.5 Emit and KiCad

- **The board.** The routed board is place's primitives plus one `segment` per leg, one `via` per Via, one `zone`
  per `Plane` (the outline on its layer, net by KiCad's name for it, `min_thickness` the profile's cited pour minimum,
  `connect_pads` solid with the fab's `clearance_min` as the zone's own clearance, the class rules raising it; question
  2) and one `group` per link (`pcbc:link:<net>:<from>><to>`) holding its segments and vias. Every core item is
  `locked`. One writer (`pcbc-kicad::board`), decompiled back to the same primitives (`route.generator` if not).
- **The rules** (`pcbc-judge::dru`), appended to placement's in one `.kicad_dru`, each with its citation above it and
  no severity clause (an error, KAT 10). Only rules with a known-answer test are written; each new one gets its KAT
  (`pcbc-stage/tests/kat.rs`, slow tier, its boards written by a small builder in the test, never by pcbc's emitter, so
  each verdict is KiCad's alone):

| Rule | Text | KAT |
|---|---|---|
| clearance per class pair and layer side | `clearance (min)` on `(A.NetName == 'a' \|\| …) && (B.NetName == …)`, `(layer outer)` / `(layer inner)` | new: class pair, outer and inner |
| width per link per layer | `track_width (min)` on `A.memberOfGroup('pcbc:link:…') && A.Layer == 'L'` | 2b (memberOfGroup), new with the layer term |
| impedance band | `track_width (min) (max)` on the same | new (max) |
| layers per link | `assertion "A.Layer == …"` on the group's tracks | 3a |
| 0/45/90 (+ declared directions) | `assertion` on `A.Start_X`… on `A.Type == 'Track'` | 3c, new with an extra direction |
| vias per Path | `via_count (max N)` on the Path's link groups | 8 (per net, fromTo); new by group |
| length per Path | `length (max)` on the Path's link groups | 1b |
| dangling vias | `via_dangling` on `A.Type == 'Via'` | 4 |
| hole to copper (vias) | `hole_clearance (min)` on `A.Type == 'Via'` | new |
| bend | `track_angle` only if KiCad 10 has it and a KAT shows it skips a junction's branches; otherwise pcbc alone, for that reason | new (probe) |

  Not moved to KiCad (no KAT can make it so): station order and the junctions (KAT 1, 2), entry (no "inside a pad"
  property), slivers (KAT 7), vias per change (no rule counts per change), the neck. Pair gap and uncoupled length
  (KAT 5a, needs KiCad's pair names) are builder B's with the names.
- **KiCad's judgement:** `kicad-cli pcb drc --refill-zones --schematic-parity --severity-all` on the routed board, its
  project, the rules and the sheet. Each violation is a fact (`route.drc`, KiCad's severity, the silk limits errors as
  at place), each parity item `route.parity`, each unconnected item `route.unconnected` (an error: no board ships open).

### 24.6 Copper verdicts (pass or fail only from a measurement, at stage `route`)

| Requirement property | Measured by | Pass / fail |
|---|---|---|
| Path topology | the judge's open, junction and tee findings for the Path | fail on any; pass when every link is joined and none breaks (connectivity through a plane stated as assumed until KiCad's unconnected items agree) |
| Path vias | the judge's count against `vias_max=` / `vias=False` | pass/fail when every link is joined |
| Path length | the Path's copper length, link by link | pass/fail when every link is joined |
| Path current | width per link per layer, vias per change | fail on a short width or change; otherwise `not_checked` at verify with the widths as evidence (the solved current is ngspice's, §5c) |
| Path/Pair impedance | width in band on allowed layers, the reference plane under it | fail on a measured breach; otherwise `not_checked` (closed form and openEMS at verify) with the evidence |
| Net clearance, KeepAway separation | the judge's and KiCad's clearance items naming the net | fail on any; pass when KiCad's DRC ran on the copper with the generated rules and found none |

### 24.7 Stage and CLI

- `pcbc judge board.star [--json] [--net N]`: loads, checks and compiles the board, takes the placement from
  `layout/<board>/.pcbc/placement.json` when its key matches (the sha-256 of the build, every file placement read, and
  the core's placement statements with their line numbers stripped: copper lines never change it), else places in
  process and refreshes it; says which (`placement: {source: reused | recomputed, ms}`). Prints `pcbc.judge/1`:
  `facts`, `open`, `nets`, `summary`, `timing`.
- `pcbc route board.star [--json] [--no-kicad]`: the stage (§24.5, §24.6); writes `layout/<board>/routed/`
  (`layout.gen.star`, `layout.kicad_pcb`, `.kicad_dru`, `.kicad_pro`), replaced whole and stamped like place.

### 24.8 Owner questions, each with the default the build proceeds on

1. **Ids.** Every core copper line names an `id=`; draw assigns them. Default: required.
2. **Plane pad connection.** Solid (`connect_pads yes`): no number. Thermal reliefs need a gap and a spoke width no
   source gives pcbc; a cited pair (or an owner preference) would make them the default.
3. **A minimum leg.** None. KiCad's `track_segment_length` and Python's 0.2 mm `MICRO_MM` have no physics, fab or owner
   source. An owner number would add `judge.leg` and the KiCad rule.
4. **An open link is an error** (`judge.open`, `route.unconnected`): a board with unrouted copper fails its route
   stage, so every intermediate state of the AI's routing fails with its to-do list.
5. **Meeting at a pad:** two pieces each ending inside the allowed pad and leaving it in different directions meet at
   the pad, even where a wide track's copper merges just past a small pad's edge.
6. **Arc corners:** not in step 5's vocabulary; `Angles(extra=)` is the one opt-in.
7. **The bend's minimum** is a fab-profile setting `Fab(min_bend_deg=)`; absent, 90° (owner, §0.7).

### 24.9 Seams for builder B

- **`draw`/`rip`:** `pcbc_judge::Judge::{new, apply(Change), findings, open}` and `pcbc_stage::copper::{placed,
  load}` give draw the judge in milliseconds; `pcbc_judge::lines::{track_line, via_line}` write core lines that the
  language reads back; `pcbc_model::copper` is the vocabulary; a drawn line's findings are the judge's (draw refuses
  only what the snapped copper breaks). The core file is edited as text, line by line (one primitive per line).
- **Pair names:** the emitted net names come from `Input::net_names` (place) and the route stage's map; B renames a
  Pair's two nets to KiCad's suffixes there and maps back in every report; the pair rules (`diff_pair_gap (min)(max)`,
  `diff_pair_uncoupled`, skew by `inDiffPair`, KAT 5a) go beside `pcbc-judge::dru`'s.
- **Measurements:** `pcbc route --json` and `pcbc judge --json` carry every number a table needs; the slow tier's
  KiCad tests are the pattern.

### 24.10 Step 5 as built (builder A)

Built 2026-11-07/08 on §24. Logs: the session's `verify/rust5/builder-a/` (`fast2.log`, `slow2.log`, `clippy.log`,
`mutations.log`, `mutations2.log`, `mut.py`, `judge_scale.log`, `m5.sh`, `table5.py`, `measure/`).

**What exists.** `pcbc-geom` (exact predicates, `Bins` moved from place); `pcbc-model::{copper, placed}`, the board's
`Segment`/`Via`/`Zone`/`Group` primitives and its `stackup`, a pad's angle, layers and drill, `Fab(min_bend_deg=)`;
`Track()`, `Via()`, `Angles()` in `pcbc lang` and `pcbc explain`; `pcbc-place` writes `Output::placed`; `pcbc-judge`
(`numbers`, `scene`, `judge`, `topology`, `dru`, `verdicts`, `lines`); `pcbc-ext`'s DRC with `--refill-zones` and
unconnected items one by one; `pcbc-stage::copper` (the placement cache, `judge`, the route stage) with KiCad's board
judgement shared with place (`place::judge_files`); `pcbc judge` (`pcbc.judge/1`) and `pcbc route` (`pcbc.route/1`).

**What differs from §24, and why.**
- **KiCad drops a rules file it cannot parse, whole and silently** (KiCad 10.0.6, measured): an unknown constraint
  (`track_angle`) removed every rule of the file, the canary included. Every `.kicad_dru` pcbc writes (place's too) now
  starts with a canary (`pcbc_canary`: an assertion that fails on one footprint, at warning); a report without it is
  `place.rules_dropped`/`route.rules_dropped` and KiCad's judgement counts as not run. **KiCad 10.0.6 has no
  `track_angle`** written in degrees (`100deg`), so the bend is pcbc's alone (the pinned KiCad 11 nightly reads it:
  `kat_track_angle_reads_in_degrees`, §32.21); it has `track_segment_length`, which pcbc writes only if the owner
  gives a minimum leg (question 3).
- **`via_dangling` needs `(severity error)`**: without the clause KiCad keeps its built-in warning (measured; KAT 4's
  rule carried the clause). The rule writes it.
- **KiCad's length counts each via's barrel**, top of the upper copper to the bottom of the lower (30 mm of track and two
  vias read 33.16 mm on KiCad's default 1.6 mm stack; 21.07 mm with a 1.07 mm stack written). Every board now carries
  the fab profile's stack as its `(stackup …)` (copper and dielectrics with their material and permittivity), and the
  judge's Path length counts the same barrels from the same stack, so the two agree by construction.
- **Clearance rules by item kind.** A class pair's rule is two: copper to copper (no pad) at the class number, and copper
  to a pad at the class number where it is over the fab's pad-to-track floor; two pads are never judged by a copper rule
  (pads of two parts are placement's rule, a part's own pins compile's). A floor rule `copper_to_pad` holds the fab's
  pad-to-track clearance. (KiCad's last matching rule wins, so a class rule matching two pads would have overridden
  placement's pad rules.)
- **KiCad reports a short as `shorting_items`**, not `clearance`: the route stage reads both as clearance findings of
  their nets, which is what the judge's clearance of 0 is (`kicad_reads_the_rules_and_agrees_with_the_judge`).
- **Meeting at a pad.** As designed (§24.4): each piece has an end in the region and they leave it in different
  directions. Two links leaving a shared station pad along one axis meet outside it (the test that pins it was added
  when a mutation showed the rule unguarded).
- **A net's clearance verdict passes only on a finished net** (no open item on it) with KiCad's DRC run on the copper;
  any clearance finding on it fails it at once.
- **Widths.** An omitted `width=` lays the link's compiled governing width (the exact impedance width where it has one,
  judged against the band); a link that asks no width (no current, no impedance) is at the fab's narrowest track
  (direction §5b, the class floor); a link whose width compile does not derive must write one (`copper.width_unknown`).
  A legal pad neck is a note (`judge.neck`, every neck listed) and goes in the link's neck group, kept out of its width
  rule.
- **Segments meet** where they cross properly or a point of one lies on the other (a mutation showed the collinear test
  inside the segment predicate was redundant with that; it is gone).

**KATs** (`pcbc-stage/tests/kat.rs`, slow tier, boards written by hand; each rule's text from `pcbc_judge::dru`'s own
function): class-pair clearance with `(layer outer)`/`(layer inner)` and a class with itself; the copper and pad
variants and the pad floor (two pads untouched); width by group and layer, and a band's max; layers by group; 0/45/90
with a declared direction (26.565° passes only with `(2, 1)`); `via_count` and `length` by group (the group's own vias
and copper, not the net's; the barrels counted); `via_dangling` at error; the via's hole numbers after a larger general
rule (the last matching rule wins); `track_angle` absent. All eight pass on kicad-cli 10.0.6.

**Measurements** (2026-11-08, KiCad 10.0.6, release build, machine shared; `m5.sh`, `table5.py`). The boards as placed,
no copper drawn (every link open: the AI's to-do list); the route stage with KiCad.

| Board | `pcbc judge` wall s, placed / reused | load, placement, judge ms (reused) | open links / nets | route: KiCad DRC (besides silk) | unconnected | rules read | route wall s |
|---|---|---|---|---|---|---|---|
| blinky | 0.21 / 0.00 | 5, 0.1, 0.1 | 0 / 1 | `isolated_copper` 1 (the GND plane joins nothing yet) | 1 | yes | 1.26 |
| buck | 0.10 / 0.01 | 6, 0.1, 0.2 | 7 / 7 | none | 22 | yes | 1.09 |
| c3_usb | 0.22 / 0.01 | 12, 0.3, 0.6 | 8 / 11 | none | 76 | yes | 1.31 |
| node | 0.90 / 0.02 | 18, 0.4, 0.9 | 9 / 17 | none | 107 | yes | 2.72 |
| DS2 copy | 0.13 / 0.01 | 10, 0.3, 0.3 | 2 / 24 | none | 50 | yes | 1.14 |
| waist copy | 1.97 / 0.09 | 87, 1.5, 3.2 | 11 / 149 | none | 499 (KiCad's cap) | yes | 3.55 |
| synthetic (252 parts) | 7.79 / 0.04 | 29, 0.8, 5.8 | 0 / 110 | none | 499 (cap) | yes | 9.73 |

(The only DRC findings besides these are the library-silk `lib_footprint_mismatch` warnings §20 explains.) The judge
with copper (`judge_scale`, the synthetic board with every net's pads joined by an octile track each: 502 tracks, 937
legs, 14,930 findings): a full judgement 57.5 ms; an edit (a track removed and put back, re-judged incrementally) at most
5.7 ms, and the judgement after the edits equals the full one. A first measurement found the net rules finding pads by
scanning the board (718 ms on the unrouted synthetic board); they look them up by name now (5.8 ms).

**Test tiers.** Fast `cargo test --workspace`: 357 passed, 22 ignored, 61 s wall under the lock (`fast2.log`). Slow
`cargo test --release --workspace -- --ignored`: 22 passed, 157 s (`slow2.log`; the KATs, the route stage with KiCad,
the route gen's fixed point, `judge_scale`). Clippy `--workspace --all-targets -D warnings` clean.

**Mutations** (`mut.py` on a `git archive` copy, the repo untouched; `mutations.log`, `mutations2.log`): 34 mutants over
the geometry, every judge rule, incremental judging, the verdicts, the rules' texts (by the KATs), the stage's canary
and short reading, and the language's refusals. The first run caught 31; the three it missed were a redundant predicate
(removed), a via's hole judged only alongside its land (a test now puts a track where the land clears and the hole does
not), and two links running together out of a pad (a test now isolates it). The rerun caught all three: 34 of 34.

**Open.**
- Pairs: KiCad names, the pair rules (`diff_pair_gap (min)(max)`, `diff_pair_uncoupled`, skew by `inDiffPair`, KAT 5a),
  a Pair's `vias_max`, its skew verdict: builder B's (§24.9).
- A Bus's skew is time per layer velocity: verify's. The impedance verdict states the widths as evidence and fails on a
  breach; the reference plane under the track is not judged here (KiCad fills it; openEMS at verify).
- Pour joints (a station's joint to its plane sized for its draw) and thermal arrays: pattern copper and padne, not step
  5.
- A plane with nothing joined to it is KiCad's `isolated_copper` warning (blinky); left as KiCad's fact.

**Questions for the owner** (in addition to §24.8, each with the default the build proceeds on).
8. **The meeting rule's one approximation** (§24.4): pieces that each end in the allowed pad and leave it in different
   directions meet at the pad, even where wide copper merges just past a small pad's edge. Default: as built.
9. **A clearance verdict on a net still open** stays `not_checked`, however clean its copper so far. Default: as built.
10. **A minimum leg**: KiCad 10 has `track_segment_length`; pcbc writes it only with an owner number (question 3).

**For builder B.** `pcbc_stage::copper::{judge, placed, placement_key}` give draw the board and the judge in
milliseconds (the placement reused while its key holds); `pcbc_judge::resolve` turns parsed lines into `RTrack`/`RVia`,
`Judge::apply(Change { remove: ids, tracks, vias })` re-judges, `Judge::facts()`/`open()` say what it found;
`pcbc_judge::lines::{track_line, via_line}` write core lines that read back (`a_copper_line_reads_back`); a link's
stations' pads are `Numbers::links[k].{from, to}` with their centres in `PlacedBoard::pads`; the route stage's
`names` map (KiCad's net names) is where a Pair's two nets get KiCad's suffixes, and `pcbc_judge::dru` is where its rules
go, each with a KAT beside `kat.rs`'s.

## 25. pcbc verify: spec-and-verify over a model-edited KiCad project, as designed

Written 2026-11-12 on direction §0.8 and `docs/h2h-2026-11/DECISION.md`. Three designs each took one part: the reader
and link inference, the verdicts and their physics, and the arbiter and the process. Each measured the twelve
head-to-head boards (`~/pcbc-wt/h2h-2026-11/h2h/<board>/<arm>-r<k>/out/`). Their scripts and outputs are in
`~/pcbc-wt/h2h-2026-11/verify-design/` (`reader/`, `verdicts/`, `arbiter/`).

- §25.18 lists where the three designs disagreed and what was chosen.
- §25.19 lists their claims about the current code and what checking the code found.
- §25.20 lists the owner's questions, each with the default the build proceeds on.
- Builder A builds the board side and the arbiter. Builder B builds the spec side, the verdicts and the process
  around them (§25.17).

### 25.1 Sources of truth and the data flow

| File | Source of | Written by | What verify does with it |
|---|---|---|---|
| `board.star`, its part directories, the stdlib | the circuit, the requirements with their sources, the fab profile, the parts | the model; the owner reviews the diff | the spec: loaded, checked, compiled |
| `<stem>.kicad_sch` and its sub-sheets | the sheet drawing and its connectivity | the model | judged: sheet parity, ERC |
| `<stem>.kicad_pcb` | placement, copper, zones, outline, rule areas | the model | judged: everything in §25.8 |
| `<stem>.kicad_pro`, `<stem>.kicad_dru` | nothing; derived rules, net classes and severities | `pcbc compile --write-rules` | read only to report drift; replaced whole in the arbiter's copy |
| `.pcbc/verify/` in the project directory | nothing; verdicts, facts, the review lens | `pcbc verify` | never read back, except as a `--baseline` file |

Nothing flows from KiCad back into board.star.
- Verify writes only its own records.
- `compile --write-rules` is pcbc's only write into the project, and it writes only the keys pcbc owns (§25.9.3).

```
board.star ── load, check, compile ──► Design + Compiled (widths, bands, clearances, rules)
project dir ── project::read ──► the files, each with its sha-256 ── pcb::read ──► KicadBoard + kicad.* facts
  parity: spec ↔ pads, footprint ↔ proven part, stackup ↔ profile          → parity.* facts
  scene: Board (pads as placed, spec names through parity; outline loops, rule areas, fills) + Copper (normalised)
  links::infer: one contact graph per net → each link's copper, the tees, shared copper
  fast:  judge rules + physics verdicts on the fills saved in the file    → fast.json
  full:  run copy (compiled rules, inferred groups) → kicad-cli netlist, ERC, DRC with refill and parity
         → KiCad's refilled fills → judge + physics again → KiCad facts    → full.json
  --baseline <rev|file>: the same at the baseline → regressions
```

### 25.2 Crates

| Crate | What it gains |
|---|---|
| `pcbc-kicad` | `sexp::spans` (the byte range of every list, parallel to the tree); `Sexp::nm` (exact decimal text to i64 nm); `dec` (the exact decimal and angle types); a public `footprint::read_pad`; `pcb::read` → `KicadBoard`, with its closed field lists (`pcb::kinds`) and the flip rule (`PadGeom::flipped`, `PadGeom::differences`); `project` (the `.kicad_pro` JSON); `patch` (byte-range edits) |
| `pcbc-ext` | `project::read` (finds the project's files, follows sub-sheets to closure, refuses paths outside the project); `Workspace` (one run directory for all of a verify's calls); the three kicad-cli calls; `record::replace_whole` under a lock; `Git::archive` |
| `pcbc-geom` | span on nm; item cores (§25.8 V4); `clip` (a centre line's length inside a region less shapes cut out of it, and two regions sharing area); `Polygon` (rings read even-odd in i128, edges indexed: contains, gap, touch); `Contact` (where two shapes touch, as a superset, and its depth outside a pad or within a disc); `arc` (an arc as chords and how far their sweep differs) |
| `pcbc-judge` | `Board`, the judge's one input, from pcbc's placed board or from a read KiCad board (`read`: pads as placed, outline loops, polygon rule areas, fills and copper drawings as items, the copper normalised, arc tracks); a link set per item; the contact predicate, shared by the topology rules; `links` (the contact graph, inference, order, tees, shared copper, hints); `Judge::inferred`. A pad's exact shape and hole stay the scene's: both boards give it the same placed pad. |
| `pcbc-physics` | `coupled_cpwg` with its openEMS rows (`COUPLED_CPWG_ROWS`, the box they cover and their interval); `impedance::Form::check`, a refusal (`Outside`) outside every closed form's stated validity; `LoopMeasure.area_mm2` and `chain` |
| `pcbc-model` | `ReqBody::Under` (its `body=` and `region=` polygons in the footprint frame, cited by the statement's `source=`), `Property::Under`; `Measure.lo` and `Measure.hi`; `Fact.places`; the new codes |
| `pcbc-verify` (new) | parity; the scene build; the verdict dispatch; `decide`; the arbiter (owned keys, severities, rules, the copy, drift, reading reports back); fast and full; baseline; `pcbc.verify/1` |
| `pcbc-cli` | `verify`; `compile --write-rules` |

### 25.3 The reader (`pcbc_kicad::pcb::read`)

`decompile` reads back only footprints whose body equals pcbc's own library footprint, so it cannot read a model's
board. It parks with the pipeline (§25.12). The new reader accepts any KiCad 9 or 10 board, or one the pinned KiCad 11
nightly saved (file version 20261031, §34.9), as placed:
`pcb::read(text, file) -> Result<KicadBoard, Box<Fact>>`. Only text KiCad could not have written as a board is the `Err`
(one `kicad.malformed`): not one `(kicad_pcb …)` S-expression, no whole-number `(version …)`, or a board-level field
KiCad writes once (`setup`, `layers`, `general`, …) written twice. Everything else reads, with its facts on the board.

**Parsing and numbers.**
- `sexp::parse` builds the tree. It is iterative and safe on untrusted text.
- `sexp::spans` gives each list's byte range in the order a pre-order walk of the tree meets the lists;
  `Sexp::indexed_children` gives a list's children with their indices into it, and `sexp::Lines` turns a byte into its
  line. Every object then carries its `Loc` (line and bytes), its uuid, and `patch` can edit it. The `Sexp` type is
  unchanged.
- `pcbc_kicad::dec`: `Dec` is an exact decimal (i64 units, at most 18 places, no trailing zero, so equal values are
  equal); `Sexp::nm` reads KiCad's decimal text straight to i64 nm, never through f64. A coordinate with more than six
  decimals is `kicad.unmapped` and its object is not read; text that is no number (a word, a lone point) is
  `kicad.malformed`. Ratios and dielectric constants stay `Dec`: KiCad 9 writes `roundrect_rratio 0.2173913043`.
- KiCad writes an angle as C's `%.10g`, so a small one carries an exponent: pcbnew 10.0.6 writes `5e-05`,
  `1.234567891e-08`, and `360` for −1e-12 (`tests/fixtures/kicad_numbers`, `pcb::kicad_writes_its_numbers_so`). The
  exponent form is read exactly, for every number. A value with more than 18 places is finer than the reader holds:
  `kicad.unmapped`, its object not read.
- `Angle` is an exact decimal of degrees (i128 units, the places of the `Dec` it came from), normalised mod 360 (the
  corpus writes both −90 and 270), with `+`, `−` and negation. An i128 holds 360 · 10^18 and any sum of two such, so
  angle arithmetic cannot overflow. `Angle::turn` turns a point as KiCad does (y down, counter-clockwise on screen):
  exact on a quarter turn, otherwise rounded to the nanometre KiCad itself stores.
- A pad's angle on the board is absolute. Its local angle is the board angle minus the footprint's angle; its
  position is already local. `KFootprint::to_board` moves a point of the written frame onto the board.
- A footprint's pose is `(at x y a)`, or KiCad 11's `(transform (translate x y) (rotate a) (scale sx sy))`, never both
  (both is `kicad.malformed`). A transform reads as the pin reads it (`tests/fixtures/kicad11/transforms.txt`, 18
  cases): its fields in any order, an absent translate the origin, an absent rotate 0 and an absent scale 1. KiCad
  refuses the board on a word or any other field in a transform (`(shear …)`, `(mirror …)`), on a field with a number
  more or fewer than it holds (translate 2, rotate 1, scale 2), and on a field's number that is no number, so each is
  `kicad.malformed` (E) and the footprint is not read; a field written twice, which KiCad reads as its last, is
  malformed as every field KiCad writes once is. A scale other than 1 is a footprint whose copper KiCad scales: `kicad.unmapped` (E when it
  holds copper) and the footprint is not read. A scale of 0 or less reads as 1 with `kicad.malformed` (W), as KiCad
  reads it; a scale that is no number (`inf`) is malformed, since KiCad refuses the board (§34.9, stage N).

**What it holds (`KicadBoard`).**
- the version, the generator, every declared layer, the copper layers in stack order, the thickness, the board-wide
  `Setup` (mask and paste clearances, `solder_mask_min_width`, tenting) and the stackup if written;
- every net the file names (KiCad 9's table, or the names the objects use); the empty net is no net;
- footprints: lib id, reference, value, uuid, side, position, angle, locked, placed, sheet path, attributes, properties,
  local overrides, net-tie and jumper pad groups, pads, drawings on every layer (courtyard, fab body, silk, copper),
  3D model paths, `Loc`;
- pads: `PadGeom` (number, kind, shape, local position and angle, size, roundrect and chamfer ratios, the chamfered
  corners as a set in KiCad's order, trapezoid delta, drill and offset, layers, custom anchor, clearance and primitives,
  remove-unused and keep-end layers), the board position and angle, overrides, fab property, die length, zone-layer
  connections, net, uuid, and `copper`: the model `Pad` from `footprint::read_pad(pad, footprint angle)`;
- tracks (start, end, arc mid, width, layer, net, uuid, locked) and vias (kind, size, drill, end layers, free,
  unused-layer removal, zone-layer connections, tenting);
- zones: net, the layers as written (`KicadBoard::copper_of` expands `*.Cu` and `F&B.Cu`), priority, connection and
  clearance, minimum thickness, filled, thermal gap and spoke, rule-area prohibitions, teardrop, outline, saved fills;
- board drawings (`gr_*`, with a net where a copper drawing carries one), the outline loops, groups, and the facts.
- Each copper object lists its own unmapped fields (`unmapped`), so a verdict knows what it cannot judge.

**Format variants.** KiCad 10 names a net directly (`(net "SW")`). KiCad 9 writes a net table and then `(net 3)` on a
track, `(net 3 "GND")` on a pad, `(net 3)` with `(net_name "GND")` on a zone. Both are read; a number missing from the
table, or a written name that disagrees with it, is `kicad.malformed`.

**Closed field lists** (`pcb::kinds`).
- Every object kind lists the bare words it may carry, the fields it maps, and the fields it ignores with the reason
  no verdict reads them (`pcbplotparams`, `embedded_fonts`, `pinfunction`/`pintype`, fill parameters, via protection,
  `hatch`, …). The kinds listed as nested (a pad's drill, options and primitives; a zone's fill, keepout and polygons;
  the stackup and its layers; a KiCad 9 net-table entry) are checked to their leaves. A field read whole (a property,
  a model path, `tenting`, a layer list) is checked for what it names, not field by field.
- Each kind also lists the fields KiCad writes more than once (a footprint's pads and properties, a zone's polygons).
  Any other field written twice is `kicad.malformed` and its object is not read: KiCad writes it once, and reads the
  last of several (pcbnew 10.0.6 reads a segment with two widths by the second), so the reader does not choose.
- An unknown field on a copper object (pad, track, via, copper zone, a drawing on a copper layer) is `kicad.unmapped`,
  an error, at the field's own line. The verdicts that read that object are not checked. An unknown object on the
  board or in a footprint is an error when it lies on a layer the reader maps (a copper layer or Edge.Cuts).
- Objects the reader knows and does not map (text and its boxes, dimensions, targets, tables, barcodes, images,
  points, Bézier curves) are the same error on a layer it maps: kicad-cli 10.0.6 plots a dimension, a target, board
  text and a visible footprint Reference on F.Cu. Footprint text and properties marked hidden are not plotted (the
  same run plots no hidden Reference), so they are no fact. Off those layers these objects are not read. A zone inside
  a footprint is not mapped either: an error when it is copper, a warning when it is a rule area.
- A footprint that cannot be read takes its pads with it: that is an error when it holds a pad or copper, whatever its
  fault.
- Copper KiCad would not write is `kicad.malformed` and not read: a track or via on a layer that is not one of the
  board's copper layers, a zone on an undeclared copper layer, a negative width or size, `(drill W H)` without `oval`
  (pcbnew reads it as a round hole of two sizes), an oval drill without two sizes, a chamfer word that names no corner.
- A custom pad written without `options` has KiCad's defaults: a circular anchor and an outline clearance (pcbnew
  10.0.6 saves such a pad with `(anchor circle)`).
- An unknown field anywhere else is the same code as a warning. A drawing on Edge.Cuts is audited as a copper one is
  (KiCad mills what it plots there): an unknown field on it is an error, and so is a field its kind lists as drawn
  and not read (a line's `start_shape` or `end_shape`, KiCad 11's), which elsewhere is not read.
- The twelve boards read with no fact at all. The 228-part waist board's `embedded_files` (on 203 footprints and the
  board) is a file embedded for 3D display, listed as ignored with that reason, so the waist board reads with no
  unmapped field either.

**Version.** A file version with no reader known-answer test is `kicad.version` (warning). The known versions are
20241229 (KiCad 9, the `kicad9_net_numbers_resolve` fixture and a real 280-footprint KiCad 9 board), 20260206
(KiCad 10, the corpus) and 20261031 (the pinned KiCad 11 nightly, `tests/fixtures/kicad11/`, stage N). The closed lists are what protects against an unknown format.

**Outline.** Edge.Cuts lines, arcs, rectangles, circles and polygons, including those inside footprints (moved onto the
board), are chained into loops by exact endpoint equality, each with its stroke width; an arc given end first is
turned to run on. A circle, rectangle or polygon is a loop by itself. A point where an end meets no other edge, or where
more than two ends meet, is `kicad.outline_open` (error), and the edges through it are in no loop. A board that draws
no outline at all is the same fact.

**Fills.**
- Each saved `filled_polygon` is one island: its layer, its fractured outline as points (read even-odd by the scene),
  and KiCad's `island` mark. That takes 5.8 ms on a buck board, against 557 ms for a trapezoid decomposition, with
  identical connectivity.
- A copper zone saved without `(fill yes …)` is `kicad.unfilled` (warning): fast cannot judge what it would join.
- A saved fill reaching outside its zone's outline (by more than 1 nm) is no fill KiCad made: `kicad.fill_outside` (E),
  and the fill is not read (`a_saved_fill_outside_its_zone_is_not_read`).

**Arc tracks** (none in the corpus) are read as stated: start, mid, end. How the scene holds them:
- For clearance an arc is read as a superset: its chords pushed outward, `exact: false`.
- For connectivity it is read as a subset: its chords swept by half the width less the sagitta. A false join can
  never close an open net.
- Each arc is also `judge.angle`, since arcs are outside §0.7's directions.

**Back-side footprints** (none in the corpus). KiCad writes a flipped footprint's children mirrored in y within its
frame: positions and offsets (`y → −y`), angles negated, chamfered corners top ↔ bottom, layers swapped for their
counterparts, and an arc's ends traded. `PadGeom::flipped` undoes this, giving the pad as its library footprint draws
it, and `PadGeom::differences` names each field in which two pads differ. Two primitives are compared as the shapes
they draw: a rectangle is its box, whichever two opposite corners are written (the pinned KiCad 11 writes a flipped
rectangle's corners in the other order, stage N). One exception to exact equality: when KiCad
flips an arc it recomputes the arc's middle point from its centre, so two arcs are equal when their ends are equal and
each middle lies within `ARC_MID_SLACK_NM` of the circle through the other's three points, on the same side of the
chord. The bound is worked, not fitted: KiCad holds the centre as integer nm (rounded by ≤ √2/2 nm), the middle it
writes is the start turned about that centre (so off the true circle by ≤ 2 · √2/2), and the middle is rounded again
(≤ √2/2): 3 · √2/2 ≈ 2.12 nm (measured 0.29 nm on the fixture; `a_flipped_arc_is_its_circle_within_kicads_rounding`).
A footprint placed three times through pcbnew (`tests/fixtures/flipped`, made by `make.py` under KiCad 10.0.6: front,
flipped left-right, flipped top-bottom) proves it: `pcb::flipped_footprint_matches_library`. Its pads are a turned
roundrect, a chamfered one, a trapezoid, an oval through-hole with an offset slot, and custom pads with polygon, arc,
rectangle, circle and line primitives; its drawings are a line, a rectangle, an arc, a circle and a polygon. Every pad
centre and angle and every drawing point equals KiCad's own.

**The corpus, as read** (`reads_every_h2h_board_with_no_unmapped_field`, against a text census of the files).
- 212 footprints, all on F.Cu, every angle a quarter turn.
- 914 pads: rect 558, roundrect 240, circle 62, custom 30, oval 24. By type: smd 850, through-hole 48, NPTH 16.
- 987 segments, no arc tracks, 481 vias (all through).
- 37 zones: 21 copper zones with 36 saved fills of up to 2,574 vertices, and 16 rule areas.
- 107 groups, all on the pcbc arm, none of the form `pcbc:link:`.
- One outline loop per board: 8 edges (four lines, four corner arcs) on buck kicad-r1, kicad-r2 and limits-r1, four
  elsewhere.
- A stackup on 9 of the 12 boards. It is absent on buck kicad-r1, c3_usb kicad-r2 and c3_usb limits-r1. Where present
  it is Cu 0.035 mm, core 1.53 mm, Dk 4.6.
- The 44 footprints whose library is in the board's own directory equal their library's pads exactly
  (`board_pads_are_their_library_pads_exactly`).

**Speed and connectivity.**
- The reader (parse, spans, the board, its outline) takes 1.2–3.8 ms per corpus board (release build, median of 21).
  Copper normalisation (splits and chains) and the contact graph are the scene's (§25.5–§25.6): read, normalisation
  and every net's contact graph together take 3.1–9.7 ms per corpus board (§25.6, Cost), within the 15 ms budget.
- Real boards: the KiCad 9 MaD_Edge board (3.2 MB; 280 footprints, 764 pads, 1,675 tracks, 355 vias, 36 fills of
  30,632 vertices) reads in 57 ms; the KiCad 10 MaD_Edge_v2 board (306 footprints, 1,047 pads, unrouted) in 22 ms; the
  waist board (228 footprints, 732 pads, unrouted) in 18 ms. Each reads with no fact but the waist board's
  `kicad.outline_open` (it draws no Edge.Cuts). A prototype measured 0.15 s for the whole process on the
  first.
- Every net on all twelve boards is one piece, which agrees with KiCad's zero unconnected items.

**The project file** (`pcbc_kicad::project`). `Project::parse` reads `.kicad_pro` JSON; typed views give the net
classes, patterns and assignments, `design_settings.rules`, the DRC and ERC severities and exclusions; `replace` puts
a whole key at a JSON pointer; `text` writes sorted keys with two-space indentation and a final newline, KiCad's own
form. The two corpus projects KiCad saved (buck kicad-r1 and limits-r2) read back to their own bytes; the other ten,
written by other hands (unsorted keys, or no final newline), are rewritten in that form with every value unchanged.
A length is a JSON number of millimetres, read from its written text (serde_json's `arbitrary_precision`, set by
pcbc-kicad itself so every build agrees): held exactly as nm when it has at most six decimals, refused otherwise, never
rounded. A view refuses an entry of the wrong shape (a class with no name, a severity that is no string)
rather than leave it out.

**Edits** (`pcbc_kicad::patch`). `apply(text, edits)` replaces byte ranges of the original text: edits in order of
their start, insertions at one point in the order given, an overlap refused.

### 25.4 Parity (`pcbc_verify::parity`)

Parity compares the spec with both KiCad files. In full mode KiCad's own sheet-to-board parity runs as well (§25.9).
It cannot replace this check, because the model writes both sides.

| Check | How | Facts |
|---|---|---|
| Parts | each footprint is matched to a spec part by its Reference | `parity.duplicate_reference` (E): two footprints carry one Reference, so a pad's name names copper of several parts; no requirement is judged on such a board (every verdict the board decides is not checked, `a_reference_on_two_footprints_judges_nothing`). `parity.part_missing` (E). `parity.part_extra` (E): a footprint the spec lacks, with a pad on a net. `parity.board_only` (note): a part the spec lacks with no pin or pad on any net (fiducials, mounting holes), handed to fab hygiene. `parity.board_only_attr` (E): such a footprint with no symbol on the sheet and no `board_only` attribute, so the sheet and the board disagree on the part list. |
| Footprint against its proven part (`PartDef.footprint.text`) | Pads are compared as multisets by number (U1.49 is several pads): one fact names the numbers only one side has, then one per pad whose geometry equals no pad of its number in the part. Every geometry field must be equal, exactly, in KiCad's own decimal units: shape, local position and angle, size, roundrect ratio and chamfer, trapezoid delta, drill and offset, layers, custom anchor and primitives. There is no tolerance: KiCad copies a footprint exactly (186 of 186 instances in the corpus are equal to the nanometre), so any difference is an edit. A back-side footprint is compared through `PadGeom::flipped`, and an arc primitive by its ends and its circle, because KiCad recomputes a flipped arc's middle point (§25.3). | `parity.footprint` (E), naming the pad, the field and both values. `parity.pad_override` (note): zone connection, thermal, clearance, mask or paste overrides, which a board may set. Corpus: zone connection on 42 pads and 3 footprints; no clearance overrides. |
| The board's own land (V2 on the board, `parity::land`) | a footprint that is not its proven part (any `parity.footprint`) is held, pair by pair of its pads on two nets sharing a copper side, to what compile holds the proven land to (§25.8 V2): the fab's mask dam (the gap less each pad's mask opening past its copper on the board, in KiCad's order: the pad's `solder_mask_margin`, else its footprint's, else the board's `pad_to_mask_clearance`; `land_dam_reads_the_boards_mask_expansion`), the IPC-2221C spacing compile derived for the two nets on that part (`Compiled::pin_spacing`), and for two SMD pads the fab's SMD pad-to-pad gap. The gap is `pcbc_model::Pad::gap` on the pads' copper in the footprint's frame. A footprint equal to its proven part has compile's gaps, which compile judges with the library's mask margins; the board may still open its mask wider (a pad's or the footprint's `solder_mask_margin`, the board's `pad_to_mask_clearance`), so its dam alone is judged again with the board's expansion where the library's passes (`a_proven_lands_mask_opened_on_the_board_is_judged`). KiCad's `allow_soldermask_bridges` changes neither: the dam is the fab's, and the fact says KiCad's DRC does not report it. Fast mode had no gap check on a model's grown pad before (the judge measures no pad against a pad of its own footprint), and KiCad's DRC sees it only through the run's `pads_of_one_part` rules where a voltage is derived. | `parity.pad_gap` (E under the dam or the spacing; W when only under the SMD gap), naming both pads. On the corpus: three on each c3_usb board under `c3_usb.gate.star` (the h2h land's 0.100179, 0.099976 and 0.149848 mm, §28.2), none elsewhere. |
| Nets, compared as pad partitions | each spec pad (a pin's pads, `Pin.pads`) is checked against its board net; a number several pads carry (U1.49) is on the net most of them are on, and each of its pads on another is `parity.pad_net` itself (`every_pad_of_a_pin_is_on_its_net`) | `parity.pad_net`, `parity.net_split`, `parity.net_merged` (E). `parity.net_name` (E): the board name is neither the spec name nor `/NAME`; this is an error because the compiled rules key on names. `parity.open_pin` (E): a pin the spec leaves open sits on a net of two or more pads. KiCad's single-pad `unconnected-(…)` nets count as open. |
| Sheet | full mode only: `kicad-cli sch export netlist`, compared with the spec by the same partition test. The root sheet's `/` is how KiCad names a root-sheet label; it is stripped once. | `parity.sheet` (E) |
| Fields | Value (where the spec gives one), and the footprint's `MPN` and `LCSC` properties (read without case; `LCSC Part` is the library footprint's own source, not the BOM's) against the spec | `parity.field` (W): the BOM is written from the spec |
| Stackup | compared decimal-exact with the fab profile: copper layer names and count, copper thickness, dielectric thickness and Dk, finished thickness | `parity.stackup` (E). `parity.no_stackup` (W): impedance and IPC-2152 read the spec's stack either way. |

**On the corpus, under the h2h-faithful specs (§25.14.1):**
- Netlists are equal on all twelve boards. The c3_usb kicad and limits boards carry 39 nets: 11, plus 28 single-pad
  `unconnected-(…)` nets. The pcbc boards carry 11.
- Footprints are equal on all twelve.
- Fiducials are on nine boards, and H1–H4 on buck kicad-r1.
- `parity.board_only_attr` is expected on buck pcbc-r1, buck pcbc-r2, c3_usb pcbc-r1 and c3_usb pcbc-r2. Their
  fiducials have neither a symbol nor the attribute. Buck kicad-r1's sheet carries symbols for FID1–3 and H1–H4; the
  limits boards set the attribute.
- `parity.no_stackup` is expected on the three boards named in §25.3.
- `parity.pad_override` lists every setting a pad or footprint sets: zone connection on 42 pads and 3 footprints, and
  mask margins and thermal spoke angles besides (`zone_connect_overrides_are_reported`).
- As built (`crates/pcbc-verify/tests/corpus.rs`): all of the above hold, 186 footprints compared.

### 25.5 The scene

The judge reads one input, `pcbc_judge::Board`: the pads as placed, the outline's loops, the rule areas, the saved fills
and any copper drawn on a copper layer. It is built from either board pcbc meets: its own placed board
(`Board::placed`: a rectangle outline, rectangle keepouts) or a KiCad board as a model left it (`pcbc_judge::read`, on
`pcbc_kicad::pcb::read`'s `KicadBoard`). `Judge::inferred` judges the second: its copper writes no links, so each
net's are inferred (§25.6) before its rules run, and again whenever an edit touches the net.

**Pads.** Each `KPad` becomes a placed pad: its footprint-frame copper (`read_pad`) turned by the footprint's angle and
moved to its position, its hole likewise. A quarter turn is exact; any other leaves fractional nanometres, which the
scene rounds outward (§24.3), so the pad is held as a superset. The pads keep the board's net names: the spec's names
and pins come through parity's map (§25.4, builder B), which renames them before the judge runs.

**Copper**, normalised (`pcbc_judge::read`):
- Each segment is split at every point of its own net that lies exactly on its centre line, strictly between its
  ends: another segment's end, a via centre, a pad centre. A 244-part board had 21 such splits.
- The pieces are then chained into one `RTrack` through every point where exactly two pieces of one net and layer
  end, of one width, and no via or pad centre of the net stands: a via or a pad is where copper branches or changes
  layer, and the bend rule never reads across one. The bend rule therefore still sees consecutive legs.
- An `RTrack`'s id is its first piece's segment uuid, with `~k` for the k-th piece of a segment split in several; its
  place is that segment's line. The first piece is the one with the least (uuid, piece) at an end of the chain, so the
  copper does not depend on the order the file lists it (`attribution_is_independent_of_item_order`).
- `Read::legs` maps each segment's uuid to the legs it became, which is how a KiCad group's members are found.
- Copper on a layer the fab profile does not have is `copper.layer` at its line, and not laid.
- An arc track is kept as stated (`RArc`): the scene sweeps its chords (`pcbc_geom::arc`, each within 1 nm of the
  circle) wider than its copper by their sagitta and rounding for clearance, and narrower by as much for joining.

**Four changes to the judge's scene.** Each replaces something pcbc's own pipeline could assume:
1. The outline is a set of loops of lines and arcs, each with its stroke width (`board::Outline`: an arc as chords
   grown by their sagitta, so its stroke is held). The edge rule measures each item's exact distance to the strokes,
   and finds an item outside every loop (`the_edge_is_measured_to_an_arc_outline`); it tested a bounding box against a
   rectangle.
2. A keepout is a polygon rule area (`pcbc_geom::Polygon`, even-odd, edges indexed), with its words and layers
   (`a_rule_area_is_its_polygon_not_its_box`). The judge holds tracks and vias to it. Its pads, copper-pour and
   footprints words are read and judged by KiCad's DRC in full only: a pad is a polygon with no sweep, which the
   region's gap test cannot tell touching from overlapping; a fill inside a no-pour area is the saved fill's, which
   KiCad's refill replaces; and a footprint's extent under KiCad's rule is not in the scene.
3. A fill is an item (`What::Fill`), as is copper drawn on a copper layer (`What::Drawing`). A region touches another
   item when one of its edges is within reach, or when the other item's core point lies inside it (even-odd, in
   i128; `a_fill_holds_what_lies_inside_it_and_not_what_lies_in_its_hole`). Two regions are never judged against each
   other by distance: KiCad fills each keeping its clearance from the other's copper.
4. An item carries a set of links (`Item.links`): one written or inferred, several where one piece carries two links'
   current, none for the net's off-path copper.

A plane the spec declares joins what lies on its layer only on pcbc's own copper (KiCad fills it after the judge); a
board read from KiCad carries its fills, so no plane is assumed there.

### 25.6 Link inference (`pcbc_judge::links`)

A model's board has no `link=` keys. Which copper carries which link is inferred from the copper and the Path's
stations. KiCad groups are hints only.

**A. The contact graph, one per net** (`links::Graph`).
- The vertices are the net's items (legs, vias, arcs, pads, fill islands, copper drawings) and the points its copper
  branches at.
- For each pair that touches on a shared layer (exact `touches`; an arc by its narrower sweep):
  - if neither item is a pad or a region, both touch one pad P of the net, and every contact between them lies inside
    P to within τ, the two are joined through P and no edge is added (`Joint::Pad`);
  - otherwise, if both end at one point (a leg's or an arc's end) and every contact lies within that point's joint
    radius, w / (2 sin 22.5°) for w the wider of the two (`numbers::tee_radius` with no clearance: two legs leaving a
    point at least 45° apart, §0.7, are apart that far out), they are joined through a via of the net centred there
    when one is (`Joint::Via`; each keeps its own edge to it), else each to a vertex for the point (`Joint::Point`);
  - otherwise the edge is added.
- "Inside P" is measured as the largest depth outside P of any vertex of the intersection of the two shapes'
  circumscribed 64-gons, least over P's convex pieces (`pcbc_geom::Contact`). That intersection is a superset of the
  real contact (overshoot under 0.13 % of a radius), so the measurement errs towards "outside" and cannot hide a
  bypass deeper than τ.
- Why the branch points: in a contact graph without them three pieces branching at a point are a triangle, so the
  piece one link leaves by lies on a simple path of the other link through the branch. On a stub to a station
  capacitor that made both halves of the main track carry both links (`stub_cap_is_shared` names the stub alone); on a
  Kelvin tap it put the power track's far half on the sense path (`sense_tap_from_trunk_is_kelvin_broken`). A via at
  the point is that branch, so a layer change still runs through its barrel (`parallel_layers_are_one_link`). The
  station-order and tee results below are the same with and without them.
- τ is an owner preference (§25.20 question 1), default 0.005 mm (`links::TAU`). Every fact carries the measured
  depth.

Why contacts and not ends. A rule reading where each piece ends inside the region and which way it leaves cannot
read a model's board: a leg lying wholly inside a pad has both ends there and no direction it leaves by (buck
limits-r1 VIN, segment 7a562b63; `leg_wholly_inside_a_pad_is_through_it`). The junction, Kelvin and tee rules meet by
the contact predicate too, on pcbc's own copper as on a model's (`topology::meets`, §24.4): a meeting is legal at a
region when every contact of the two lies inside it, a pad's own touch being inside that pad. So the judge and the
inference cannot contradict each other. On pcbc's own copper: a link turning out of a pad at its edge meets the other
link it still lies on outside the pad (`two_links_leaving_a_pad_together_meet_outside_it`), and a trunk may start off
the tee point only as far as its contact with the leads stays in the disc (`the_trunk_may_start_inside_the_tee_disc`).
- Joining through a pad needs both pieces to touch it: a piece stopping short of the pad, its contact with another
  within τ of the pad's edge, has no edge to the pad, so it joins the other piece directly
  (`a_piece_short_of_the_pad_is_not_joined_through_it`).
- Every contact counts: a touch is through a pad only when its deepest contact is inside it, so an arc that leaves a
  pad alongside a track is shared past the pad though its first contacts lie inside
  (`arc_alongside_a_track_past_the_pad_is_shared`).

**B. A link's copper.**
- Take a link between stations S_from and S_to. Remove the pads of every other station of every Path on the net.
- Make S_from's pads one virtual node s and S_to's pads one virtual node t (a touch of two pads of one station is no
  edge; a touch of a pad of each is an edge s–t, the stations joined with no copper between them), and add an edge s–t.
- The link's copper U is every copper vertex of the biconnected component that holds s–t. This uses iterative
  Hopcroft–Tarjan, O(V+E), with edges by index so parallel edges are a cycle. It is exactly the set of items on some
  simple path from one station to the other.
- Station pads that overlap join the link with no copper: the link is joined and U is empty
  (`overlapping_station_pads_are_joined`).
- If s and t join only once the removed pads are put back, the stations are out of order: `judge.order`
  (E), naming the stations between (`swapped_stations_is_order_not_open`); the link is then not also `judge.open`.
- If they do not join at all: `judge.open` (E).
- Copper between the pads of one multi-pad station (USBLC6's flow-through from pad 1 to pad 6) lies in no link's block:
  each end's pads are one node of the block (s, t), so such copper only ever returns to the node it left
  (`copper_between_a_stations_pads_is_the_stations`). It is off-path copper meeting the links at their station's pads,
  and a pair member's copper all the same (V8 counts it with the member's stubs).

**C. Tees** (a multi-pad end station T, with its leads and trunk, as compile builds them; F is the far station).
- **Candidates.** The candidate tee points are the leg ends, arc ends and via centres of the copper between T's pads
  and F, taken nearest the centroid of T's pads first (by exact squared distance, then by place).
- **Testing a candidate c.**
  - Contacts of two pieces of copper inside the disc of radius r(c) around c join through a virtual node D. r(c) is
    `numbers::tee_radius(c_net, w)`: c_net compile's clearance of the net (floored at the fab's), w the widest of the
    tee's compiled widths and the legs and arcs of that copper standing on c; and at least the land of a via standing
    on c (`links::disc_at`, `TeeSpec::radius_for`). The disc holds every contact of two legs of that width leaving c
    at least 45° apart.
  - Each lead is U(pad → D), with T's other pads, the removed pads and F taken out.
  - The trunk is U(D → F).
  - Copper whose every contact lies inside the disc belongs to the tee itself, as copper inside a pad does.
- **Result.** The first candidate whose leads and trunk each join, are pairwise disjoint, and together cover the
  copper is the tee point (`tee_leads_meet_in_disc`). If no candidate works, `judge.tee` (E) names the candidate whose
  leads and trunk each join and share least, and the items they share (`lead_via_touching_trunk_outside_disc_is_no_tee`);
  if at no candidate do they each join, it says so (`leads_that_meet_only_at_the_far_station_have_no_tee_point`).
- **The span** (owner, 2026-10-18) is judged on the point found, as on pcbc's own copper: a point farther than the
  station's span from any of its pads is `judge.tee` (E), with the distance. It is not a filter on the candidates: the
  point is the model's, and a point past the span is a fact about it, not a reason to find another. Filtered by the
  span, the candidates give a point on two of the six c3_usb boards (limits-r2, pcbc-r1); kicad-r1 and kicad-r2 then
  report shared copper at a nearer candidate, and limits-r1 no candidate at all, though each board's own point joins
  its leads and trunk apart.
- **Why the disc takes the copper's width.** Compile's width alone is a lower bound on the copper: where the spec
  states no rise it is the fab's narrowest track (c3_usb's VBUS: 0.10 mm, a 0.161 mm disc), inside which no contact
  of two 0.4 mm legs fits, so no tee would be found on any board. A via's land is not a leg width: counted as one, the
  0.8 mm via of c3_usb pcbc-r2 made a 1.08 mm disc that swallowed the contact the tee must not have.
- **Why tees and links use different semantics.** A tee point is the model's choice and is not visible in the copper,
  so tees use "some valid point exists". Station order is a property of the copper itself, so links use the union.

**D. Shared and off-path copper.**
- The items carried by one set of two links or more are one `judge.junction` (E: "one piece carries A and B"), with the
  station pad of theirs that a contact of theirs passes and how far it reaches outside it (`depth`), or "away from
  every station pad they share" (`links::Shared`, `NetResult::shared`). Copper of a tee with no point carries all its
  links and is that `judge.tee`, not this.
- An item in no link's copper is off-path copper.
- The judge's existing rules then run on `Item.links`. A piece carrying two links is that one finding, and so are the
  pieces branching where it does: at a point it ends at, or through a via that carries two links itself
  (`shared_stub_through_vias_is_one_finding_in_any_order`). The touch rules judge the pieces of one link against the
  rest.
- Every fact names its items in the order of their names, and is placed at the first one's line, so no fact depends on
  the order the file lists its objects.
- An edit recomputes attribution only for the nets it touches.

**Hints** (`links::hints`). A group named `pcbc:link:<net>:<from>><to>` is compared member by member with the inferred
link (members found through `Read::legs`).
- A difference is `link.hint_differs` (W), naming the members only in the group and the items only inferred; so is a
  group naming no compiled link. A group is never an input (`hint_disagreement_is_reported_never_used`).
- Any other `pcbc:*` group is `link.hint_form` (note).

**Rule (d) of `judge.junction`** ("a link touches no pad of its net but its stations'") fires on the ten kicad and
limits boards, and on neither pcbc arm (measured with the inference above; `h2h_pads_passed`):
- the 5V link passes C_OUT2.1 on the four kicad and limits buck boards, and a VIN link R_EN.1 on buck limits-r2;
- the VBUS and 3V3 links pass decoupling-capacitor pads on the c3_usb kicad and limits boards, R_EN.1 on the c3_usb
  limits boards, and U2.3 and U3.5 on c3_usb kicad-r1.
- The USB paths (three stations, no current) do not fire it as built: step 5's rule keeps the links of a path through
  a station apart from each other and from off-path copper, and counts no pad as foreign to them (§24.4's (a)), so a
  USB link passing U3.4, U3.6, J1.B6 or J1.B7 is no finding; a B-row contact on a stub off the link is off-path copper
  meeting it, which is.

Each case can be met by the board or by the spec:
- The USBLC6's pads 1 and 6 are one pin (I/O1), meant for flow-through. Naming the station by its pin (`U3.I/O1`)
  makes both pads the station.
- A capacitor that is meant to sit on the path is a station of the Path.
- A USB-C B-row contact routed as a stub from the station pad is off-path copper.

§25.20 question 3 asks whether (d) stays an error.

**Corpus results** (τ = 0.005 mm; the Paths of `examples/buck` and `examples/c3_usb`, which state SPEC-buck's and
SPEC-c3_usb's stations, compiled on `jlcpcb_2l_1oz`: c_net = 0.10 mm; `crates/pcbc-judge/tests/h2h.rs`).
- **Station order** matches the independent raster in `verify-measures.json` (buck-raw-remeasure) on all six buck
  boards, net for net and pad for pad, each depth within the raster's ±0.02 mm of its strip:
  - buck kicad-r2: VIN, through shared copper: 0.500 mm past C_IN2.1 (the raster's 0.5 mm strip) and 0.092 mm past
    C_IN1.1 (its 0.1 mm sliver);
  - buck limits-r1: 5V, 0.400 mm past C_OUT1.1 (the raster's 0.4 mm strip);
  - buck limits-r2: 5V, 0.100 mm past C_OUT1.1 (the raster's 0.1 mm sliver);
  - no bypass on buck kicad-r1, pcbc-r1 or pcbc-r2, and no `judge.order` on any.
- **τ.** Of every contact of two pieces of copper at a station pad both touch, on the Paths' nets, the shallowest
  reaches √(0.025² + 0.25²) − 0.25 = 0.00124689 mm outside its pad: on buck kicad-r1's VIN two 1 mm tracks meet at a
  right angle on C_IN2.1's centre, and their 0.5 mm square's corner passes the pad's 0.25 mm rounded corner (a false
  bypass only at τ = 0; `contact_at_a_rounded_corner_is_inside_the_pad` builds the same corner by hand). The next
  reaches 0.3 − 0.28 = 0.020 mm: c3_usb kicad-r1's 3V3, two collinear 0.6 mm tracks ending on the centre of
  C_3V3_HF.1, 0.56 mm high. Any τ in between gives the same results here.
- **Tees.** A tee point is found on five of the six c3_usb boards: kicad-r1 (116.925, 103.55), kicad-r2 (110.9, 77.3),
  limits-r1 (124.7, 92.55), limits-r2 (108, 127.25), pcbc-r1 (25.572, 34.446). The first three stand past the
  station's 4.8 mm span from J1.B4A9 (6.29, 5.97 and 4.94 mm): `judge.tee` each.
  - On c3_usb pcbc-r1 the point is the Python pipeline's own, and the decomposition equals its groups: trunk 7/7, lead
    B 5/5, lead A 4/5. The fifth item, 4e39b731, is a 0.254 mm stub ending on the point, inside the disc: the tee's
    own copper.
  - On c3_usb pcbc-r2 there is none: `judge.tee`, its best candidate the Python tee point (12.238, 26.970) with a
    0.553 mm disc, where lead J1.A4B9's 0.8 mm via 96d5fe38 touches the trunk about 0.62 mm from the point, outside
    it.
- **Groups.** Every member of the pcbc arm's link groups carries the inferred link (buck pcbc-r2's U1.2~L1.1 3/3, c3_usb
  pcbc-r2's U2.5~U1.3 8/8, and pcbc-r1's above).
- Every net on all twelve boards is one piece.

**Cost** (release, median of 21, machine shared; `cargo run --release -p pcbc-judge --example scene_timing`).
- Read, normalisation and every net's contact graph: 3.1–5.2 ms on the buck boards, 7.7–9.7 ms on the c3_usb boards,
  within §25.17's 15 ms. Judging the whole board with its links inferred (the scene, every rule, the inference): 1.9–
  9.1 ms.
- The contact graph is O(items × neighbours), through `Bins`; most of its time is the contacts' 64-gon clipping.
- The links are O(L·(V+E)) per net.
- The tees re-run the blocks per candidate on the net's graph, with the disc's touches rerouted to D: at most a few
  milliseconds on the corpus.

### 25.7 The decision rule (`pcbc_verify::decide`)

Every measurement carries an interval [lo, hi]:
- exact geometry: ±1 nm;
- a raster: ± its cell;
- a closed form inside its validity: ± the deviation its openEMS known-answer rows show. For coupled microstrip that is
  ±5 % (`the_coupled_pair_with_copper_is_within_5_percent_of_openems`).
- loop inductance: [L/1.19, L], because `loop_measure` is an upper bound, measured at +12 to +19 % against openEMS.

The rule:
- **pass** when the whole interval meets the limit; **fail** when the whole interval breaks it. Otherwise the verdict
  is **not_checked**, with `verify.within_uncertainty` (W) naming the method that would decide.
- **A missing input** is a fact, and the verdict is not checked, never passed. Examples: `path.no_temp_rise`,
  `pair.no_uncoupled` (the Pair's impedance and its uncoupled length both), `loop.no_budget`, `under.no_body`.
- **Two methods on one property.** A method whose interval straddles the limit has no say: an exact call is not
  weakened by a coarser method that cannot decide (an exact pass beside a raster whose cell straddles the limit is a
  pass). The verdict passes when a method surely passes and none surely fails, and fails when a method surely fails and
  none surely passes. When one method surely passes and another surely fails, the verdict is not checked and
  `verify.methods_disagree` (E) names both. An error fact blocks `ok`, so a contradiction can never become a pass.
  (`pcbc_verify::decide`; `a_straddling_interval_is_not_checked`, `methods_that_disagree_are_an_error`.)
- **Records.** Each is a `pcbc_model::Verdict` with stage `verify`. `Measure` gains `lo` and `hi`. `checker` names the
  method and its source; for a fill-dependent verdict it also names the fill: "on the saved fill" or "on KiCad
  10.0.6's refill".

### 25.8 The verdicts of v1

**The IPC widths the current rows use.**
- Copper: 35 µm, external.
- IPC-2221B: eq. 6-2 with k = 0.048.
- IPC-2152: the Hunter fit × the board modifier 1.092 × the Fig 5-11 plane modifier at 1.53 mm (0.593).

| Current | Rise | IPC-2221B mm | IPC-2152 over a plane mm | IPC-2152 no plane mm | Governs under Max |
|---|---|---|---|---|---|
| 2 A | 10 °C | 0.7814 | 0.6462 | 1.0896 | 2221B |
| 2 A | 20 °C | 0.5131 | 0.3589 | 0.6051 | 2221B |
| 1.36 A | 10 °C | 0.4591 | 0.3207 | 0.5408 | 2221B |
| 1.36 A | 20 °C | 0.3014 | 0.1814 | 0.3059 | 2221B (2152 governs only without plane credit) |
| 0.5 A | 10 °C | 0.1155 | 0.0521 | 0.0878 | 2221B |

**Vias.** A 0.3 mm via with 18 µm plating carries 0.676 A at 10 °C and 0.917 A at 20 °C (`ampacity::via_amps`). That
counts the barrel annulus inside the drilled hole, the smaller of the two readings of JLC's hole size.

#### The verdict table

"Expected" is under the gate spec (§25.14.1): 10 °C, the Max standard, the Under rule, and the pair budgets. Board
order is kicad-r1, kicad-r2, limits-r1, limits-r2, pcbc-r1, pcbc-r2. P is pass, F is fail, NC is not checked. The
matrices after the table give the numbers.

| # | Requirement | Measured | Source of the number | KAT | Second method | Expected on the corpus |
|---|---|---|---|---|---|---|
| V1 | Parity: the spec's parts, nets, open pins and stackup | §25.4 | board.star by construction; the fab profile; no tolerance | `h2h_netlists_equal_the_spec` (all twelve); `buck_example_is_not_the_h2h_circuit` (with examples/buck, all six report R_EN1 and R_EN2 missing and R_EN extra); `c3_usb_example_is_the_h2h_circuit`; `a_board_only_footprint_without_symbol_or_attribute_is_an_error` (the four pcbc boards); `h2h_footprints_equal_their_proven_parts` (186, 0 nm); `zone_connect_overrides_are_reported` (42 pads, 3 footprints); `stackups_match_or_are_absent` (9 and 3) | KiCad's sheet-to-board parity (full); the independent parser | netlists and footprints equal on all twelve; `parity.board_only_attr` on four boards and `parity.no_stackup` on three (§25.4) |
| V2 | Part proving: gaps between the pads of one footprint | the exact polygon gap between every two copper pads of one footprint on different nets, custom primitives with their stroke. Three tests: (1) voltage spacing; (2) mask dam = gap − (mask margin a + b); (3) the fab's SMD pad-to-pad | (1) physics: IPC-2221C Table 6-1 component-lead column, A7 uncoated (A6 coated), at the larger voltage of the two nets: 0.13 mm up to 15 V (`part.pin_spacing`, E, exists); (2) fab: `mask_bridge_min_mm` (`part.mask_bridge`, E); (3) fab: JLC "SMD pad to pad clearance (different nets) 0.15mm" (`part.pad_gap_fab`, W). The facts state the gaps and the rules only. | `pad_gap_j1_hro_type_c_31_m_12`: A1B12–A4B9 0.100179 mm and B1A12–B4A9 0.099976 mm (GND–VBUS: fail A7, fail the mask dam on the Rust profile's 0.13, warn JLC); B4A9–B5 0.149848 mm (VBUS–CC2: pass A7, warn JLC); A6–A7 0.200 mm (pass) | the compiled `.kicad_dru` replaces `pads_of_one_part = 0` with the A7 number per net pair, so KiCad DRC flags the same pads; KiCad's solder-mask-bridge test | c3_usb: J1 fails, a spec-level fact, the same on all six. `part.no_3d` warnings for U3, U2, U1, D1. Buck: pass. |
| V3 | `NetReq(net, span_mm=)` | the farthest pair of pad anchor centres among the net's pads, straight line, exact on nm (`pcbc_geom::span::farthest`, squared nm in i128; place holds a placement to the same function, its limit as whole nm). The verdict is `Farthest::within` the limit as whole nm: pad centres and the limit are whole nanometres, so the comparison is exact and never within uncertainty. Evidence: the copper extent (the farthest two points of the net's copper), copper area per layer on the 0.01 mm raster, the pair named. | the written number; its meaning (pad centres) is §25.20 question 12 | `span_h2h_buck_pad_centres` to 1 µm | the independent parser | SW at 6 mm: P P P P F F |
| V4 | `Path(amps=, temp_rise_c=)`: current | Judged hop by hop between consecutive stations, on the copper U of the hop's links (a tee's leads and trunk are the hop to their far station), at the Path's full amps. **Required:** per layer, unrounded, by the profile's standard (`pcbc_verify::width::need`: IPC-2221B eq. 6-2, IPC-2152 with the board modifier). The plane modifier is credited to a piece of copper only where reference-net copper (the Path's `reference=`, else the spec's ground nets; refilled in full) on a neighbouring layer lies wholly under it (`Polygon::holds`, a fill's fracture cuts being copper), judged away from the station pads of the hop that have copper on that neighbouring layer (through-hole pads, which the pour leaves a void around) by the neck's reach, so the copper where the current enters such a pad is the neck's. Copper wholly within that reach takes the plane of the hop's copper it adjoins past the reach (through other such copper): the credit when every such piece earns it, none when one does not or none adjoins, so one track cut into short legs near the pad is held to what it is held to drawn as one leg (`copper_near_a_through_hole_pad_takes_the_plane_past_it`); the raster credits those cells alike. Otherwise the modifier is 1. The record gives, for each requirement the hop's copper is held to, its layer, the plane under it or none, the IPC-2221B and IPC-2152 widths and which governs; the checker names the fill (§25.7). **Measured:** the widest route through U, from station pad to station pad, layers joined only through barrels (a via passes at any width: its current is V5's). Station pads are endpoints and their own width is not judged. Pass is certain when the **item cores** at each piece's required width connect the stations: each item is shrunk by half the width (a leg is its centre line swept by r − w/2, a pad's convex pieces shrunk and rounded inward), and cores touch exactly in i128. Fail is certain on an **isolated narrow cut**: legs, each narrower than required and not a neck, each with a point of its centre line no other copper of the net comes within the required width of (found by interval search, confirmed exactly), such that cutting each there separates the stations. Otherwise the exact method cannot decide and the raster does (a hop the exact method decides runs no raster). Narrower copper is legal as a neck (within about 1 mm of a station pad of the hop and no narrower than that pad across the leg, the judge's own definition, `pcbc_judge::topology::{outside_pad, across, neck_width}`, one for pcbc's copper and a model's; §25.20 question 27): `judge.neck` (note) lists it, and it passes as its centre line. A narrow leg on the cut is `judge.width` (E), with its width, length and the clear point. Narrower copper of the link that the full-width route avoids is `verify.narrow_branch` (note). The number reported is the narrowest track of the widest route (legs added widest first until the stations join; the re-measure's "trk"). On a model's copper the judge's own per-piece width rule and per-change via count do not run: they are this verdict's. | physics: IPC-2221B eq. 6-2, IPC-2152 (`ampacity`); the rise is written or missing; the standard is the profile's (default Max); exact against the unrounded requirement (§25.20 question 5) | `width_h2h_buck_bottleneck` (exact track widths against "trk"; the raster against the re-measure's raster to ±0.03 mm, its own ±0.02 and our cell); `ipc_width_vectors` (the table above, to 0.1 µm); `width_rounding_is_never_in_the_designs_favour`; on hand-built boards (`tests/width.rs`, 2 A at 10 °C, answers by hand): `a_track_wide_enough_without_a_plane_passes_by_its_cores`, `an_isolated_narrow_leg_fails_by_the_cut`, `a_plane_under_the_whole_leg_earns_its_credit`, `a_plane_elsewhere_earns_no_credit`, `copper_with_nothing_judged_earns_no_plane_credit`, `a_neck_passes_as_its_centre_line`, `a_narrow_branch_off_the_full_width_route_is_noted`, `the_raster_decides_what_the_cores_cannot` | a 0.01 mm raster with a distance transform (the h2h method), run on every hop the exact method cannot decide, each cell's requirement with the plane credited where reference copper lies under the cell. KiCad's DRC is no second method: a group-wide `track_width` cannot state a plane under each piece or a neck, so the run's rules put none on a model's link (§25.9.3) | SW: F F P P P F. 5V: P P P P P F (0.781 against 0.781437: 0.437 µm short). VIN: P on all. c3_usb VBUS and 3V3 at 0.5 A: P on all. |
| V5 | `Path(amps=)` where the current must change layer; `vias_max=` | Judged only on a hop whose cores at the required width do not connect within one layer. Build the graph of the pieces per layer of the hop's copper and its stations' pads (the items that touch on that layer; a via's land is copper of each of its layers, so a via standing in a station pad joins that pad's piece) with each barrel as a unit-capacity edge between its land's pieces on consecutive layers (vias whose holes meet are one hole, one barrel: `vias_at_one_centre_are_one_barrel`); the minimum cut (max-flow) is the number of barrels the current must share, and the record names the vias of one. Pass iff cut × `via_amps(smallest drill of the cut, plating, rise)` ≥ amps. It is a second condition of the Path's current verdict, not a method of the width: a hop passes when its width passes and its barrels carry the amps, and fails when either fails (so wide copper never hides a short cut as a disagreement). A short cut is `verify.via_current` (E); a Path writes `vias_max=` for a count, which the judge's count still judges. Stations that join on one layer with no barrel, or not at all (the topology verdict's open), are not judged. This replaces the judge's per-change count on inferred copper, because "a layer change" is not one place on a model's board. | physics: IPC-2221B internal curve on the barrel (Brooks and Adam 2021 ch. 9) | `vias_h2h_kicad_r2_sw_two_per_change`: cut 2, 1.35 A at 10 °C (F) and 1.83 A at 20 °C (F); on hand-built boards `a_via_in_a_station_pad_is_a_barrel_of_the_cut` (cut 1, 0.843 A: F) and `barrels_in_parallel_add_and_a_short_cut_fails_wide_copper` (three 0.4 mm vias 2.53 A: P; two 1.69 A: F) | the raster's labelling (`raster_via_cut`): the painted copper's cells in pieces per layer, each via a unit edge between the pieces its hole's cells lie in, the same max flow; the two cuts are two methods of V5, decided by §25.7 | buck kicad-r2 SW: F. Not judged on the others (no hop needs a layer change). |
| V6 | `Path` topology: open, station order, Kelvin (`sense=True`), tee, junction (a)–(d) | §25.6, on the contact graph; each bypass is evidence on the verdict with how far it reaches past its station pad (the inference's depth), the narrowest leg of the shared copper and that copper's length (§25.20 question 17) | topology from the Path (KiCad cannot express it: KAT 1) | `order_h2h_buck_bypasses`; `kelvin_h2h_buck`; `feed_order_h2h_c3`; `h2h_tees`; the hand-built scenes in §25.15.2 | the raster with the station pad cut (verdicts' `order2.py`, `c3.py`) | Buck order: P F(VIN) F(5V, 0.40) F(5V, 0.10) P P. Kelvin: P on all. c3_usb feed order: P on all. VBUS tee: a point on five; P on limits-r2 and pcbc-r1; F on kicad-r1, kicad-r2 and limits-r1 (the point past the 4.8 mm span) and on pcbc-r2 (no point). Rule (d): as in §25.6 and the matrices. |
| V7 | `Loop(pads…, max_nh=)` | `loop_measure::measure` on the read board's copper and fills: each net step is the shortest route through its copper on the loop's side of the plane; each part step is a bar between pad centres; the number is withheld past 5 % displaced return (`DISPLACED_MAX`). New: `LoopMeasure.area_mm2`, the shoelace area of the closed chain projected to XY. Area, nH per step and route lengths are always reported. Without `max_nh`: not checked, with `loop.no_budget`. | physics: Hoer and Love 1965; Ruehli 1972; Grover 1946; Campbell 1915; Paul 2010 (inductance.rs). The budget is written with its source, or is a gate-only owner preference (§25.20 question 11). | `loop_h2h_buck_area_and_rank`: the nH rank equals the area rank, and the pcbc boards are at least 1.5× the others; the area function pinned against an independent computation of the same definition to 0.01 mm²; loop_measure's own analytic KATs; `a_chains_area_is_its_shoelace_closed_back_to_the_first` (hand-built chains, 4 and 5 mm²) | the re-measure's geodesic raster area (a different definition, so published as an agreement table); its 4-pad-centre quad where both legs run straight between the pad centres (the same definition, to 0.01 mm²); openEMS at commit for nH | Area mm² (pcbc): 3.040, 3.150, 2.850, 2.945, 5.102, 5.582 (re-measure geodesic 3.00, 2.85, 2.85, 2.93, 5.06, 4.93). nH (upper bound): 2.134, withheld, 1.979, 2.024, 3.442, 3.551. buck kicad-r2's loop is withheld by the 5 % screen (17.0 % of its return over no plane copper: its SW island on B.Cu slots the GND plane): `loop.withheld`, not checked, the expected output. Under the gate's 2.37 nH: P NC P P F F. |
| V8 | `Pair(z_diff_ohm, z_tol_pct, skew_ps, uncoupled_mm, gap_mm, layers, reference)` | **Sections** (`pcbc_verify::pair`): legs of the two members' Paths on one layer, parallel, overlapping in projection, and not surely apart; each stretch of a P leg is paired with the nearest N leg beside it. **Coupled** means coupled by the Pair's tolerance: the odd mode's impedance (Kirschning–Jansen, ±5 %) more than `z_tol_pct` below one strip's own (Hammerstad–Jensen), `impedance::coupled_gaps`. Equal strips past the gap at which that is surely false are surely apart: no section, their copper uncoupled. A section is surely coupled when no reference copper stands within 20 h of it (the structure `coupled_gaps` states) and its gap is at most the surely-coupled one; otherwise (side ground beside it, which takes coupling from the strips; a strip outside KJ; unequal strips; no tolerance; a gap between the two) its coupling is not known. Each has a length, a width (unequal widths are `pair.asymmetric`, not derived), a gap, and the side ground on each outer side, sampled every 0.05 mm: the first reference-net copper (its fills, tracks, pads, vias; the Path's `reference=`, else the spec's grounds) a ray from the strip's outer edge meets within coupled CPWG's widest side-gap row. **Structures,** each refusing geometry outside its validity (`pair.outside_validity`, not derived): coupled CPWG (§25.8.2), its interval bounded below by the nearest side ground (a side with none that near: the widest row) and above by the farthest (any sample with none that near: no side ground); and coupled microstrip (Kirschning–Jansen with Jansen's thickness, ±5 %) where no reference copper stands within 20 h of either strip at any sample. **Reference:** `loop_measure::displaced` over the plane under the section's layer; past 5 % the section is `pair.no_reference`, not derived. **Impedance** (judged whether or not compile could size the pair: a missing gap stops compile only; without `uncoupled_mm` not checked on `pair.no_uncoupled`): each section is called by its structures under §25.7, its fact kept (`verify.methods_disagree` an error); the copper outside every section plus the sections not surely in the band against `uncoupled_mm`, the copper outside every section plus the sections surely out of it the other end, decided by §25.7. **Uncoupled:** the larger member's copper, its Path copper and its stubs (legs in no link: a stub is copper of the line no section holds in the band), outside its sections (at least) and outside its surely coupled sections (at most), against `uncoupled_mm` by §25.7; the impedance verdict's length out of the band starts from the same. **Skew:** the difference of Σ L·√eeff / c over each member's Path copper. A section is the two members side by side, one length on both in one odd mode, so it adds the same time to both and cancels whatever its eeff; the skew is each member's copper outside the sections at Hammerstad–Jensen's microstrip eeff inside its validity, the interval the coupled CPWG rows' eeff ratios. Stubs are reported by length and not counted; a leg outside the microstrip's validity or a layer with no stack is `pair.skew_not_derived`, not checked. **Copper V8 cannot measure:** sections and lengths are read on straight legs, so an arc, a fill or a copper drawing of a member is `pair.member_copper` (E) and the three verdicts are not checked. | physics: USB 2.0 ch. 7 (90 Ω ±15 %); the budgets written with their sources | `coupled_cpwg_far_ground_is_kj`; `coupled_cpwg_against_h2h_fd_t0`; `coupled_cpwg_rows_set_its_box_and_interval`; `coupled_cpwg_against_openems` (commit tier, 14 rows); `kj_refuses_outside_validity` (replaces `the_pair_outside_the_formulas_range_is_still_stated`); `coupled_gaps_bound_where_a_pair_stops_coupling`; `a_sections_call_keeps_its_fact`; `a_pairs_impedance_without_an_uncoupled_budget_is_not_checked`; `pair_h2h` | openEMS at commit tier on the rows the corpus and the gate use | impedance F F F F F F (every board runs 3.6–6.3 mm outside any section against 2 mm); uncoupled F on all; skew P F P F F F (§28.2) |
| V9 | `Under(part, nets=, routes=, layers=, body= \| region=)`: a datasheet layout rule | **Region:** the part's body, `body=` (the package outline from the datasheet's drawing, its corners in the footprint frame, cited by the statement's `source=`), minus the part's own pads on each layer they have copper on (a B.Cu track in an F.Cu pad's shadow is under the body); a via is under it unless the part's own pad copper holds its whole hole; or `region=` in the footprint frame (an antenna keep-out), whole. Both are on the Under, not the part: a part's body serves the rule that cites it, and two Unders on one part are two rules, never merged. `nets=` absent is every net; `layers=` absent every copper layer; `routes=` names declared Loops by their key (`"C_IN1.1>U1.VIN>U1.GND>C_IN1.2"`), a route being V7's chain of net steps. `body=` is cross-checked against the footprint's F.Fab body box (`FootprintGeom.body`): a side more than 0.1 mm off, or no F.Fab body drawn, is `under.body_check` (W). Without either: `under.no_body`, not checked; both is `under.two_regions` (E); a route no Loop closes is `under.route` (E). **Measured, exact** (`pcbc_geom::clip`): each named net's track centre-line length inside the region, its vias whose barrel meets it, any of its fill islands sharing area with it (that area on a 0.05 mm raster as evidence), the pads of other parts and the copper drawings sharing area with it; for each named route, its centre-line length inside. `nets=` absent names copper on no net too. Pass iff all are none. Centre line, not copper area: a 0.9 mm track ending on a 0.532 mm pad reaches about 0.002 mm² past the pad under the body edge while its current enters the pad. | the cited datasheet clause (TI TPS54202 SLVSD26C §7.4.1); which nets and routes it covers is §25.20 question 6 | `under_h2h_buck`, to 1 µm against the independent parser (`tests/independent/under.py`); `a_centre_line_inside_a_body_less_its_pads`, `regions_meet_where_they_share_area` (by hand); `under_sees_every_copper_in_the_antenna_area` (a part moved into it, a track on no net across it) | the raster's centre line and area (verdicts' `under.py`, `under2.py`) | Default (SW and the hot loop): F P F F F F. c3_usb antenna (every net, `region=`): P P F P P F (GND fill under it on limits-r1, F.Cu and B.Cu, 1.98 mm² each; on pcbc-r2, B.Cu, 1.32 mm²) |
| V10 | Fab hygiene and owner preferences | Silk to pad ≥ 0.15 mm, silk line ≥ 0.15 mm, text ≥ 1.0 mm: KiCad's DRC in full (its silk and text checks are errors, §25.9.3). Fiducials (`hygiene.fiducial`, E), when the profile's assembly service names a fiducial rule: at least its count, each a round copper dot with its mask opening on the side the parts are assembled on (the front, unless every part with pads stands on the back), of its copper diameter with its mask opening (the pad's margin, else the footprint's, else the board's), and its mask opening's edge at least the rule's distance from the board edge (the strict reading, §25.20 question 13: the centre at least distance + opening/2 in, measured to the outline's centre lines). A fiducial is a footprint whose library or reference names one, or whose pad carries KiCad's fiducial property. Angles (`judge.angle`), bend (`judge.bend`), pad entry (`judge.entry`): the judge's. Part origins on the 0.05 mm grid and rotations in 90° steps (`hygiene.grid`, E, one per footprint). | silk and fiducials: fab limits (JLC, cited); angles, bend, entry and grid: owner preferences (§0.7, §5d) | `hygiene_h2h` (grid counts, fiducial counts and least centre-to-edge distances against `hyg.py`'s rows) | KiCad DRC (silk); KiCad `assertion` (angles, §26.3: its counts equal the angle rows); the parser | matrix below: under the strict reading every board fails the fiducial rule |
| K | Full only: KiCad DRC under the compiled rules, ERC, KiCad's sheet-to-board parity, unconnected items | §25.9 | the compiled rules; KiCad's own ERC policy | the §25.15.3 arbiter tests | pcbc's judge (clearance, edge, holes) on the same copper | c3_usb pcbc-r1: 25 `net_conflict`, 19 `footprint_symbol_mismatch`, 2 `extra_footprint`. buck kicad-r2 and c3_usb limits-r1: no parity findings. The other boards' counts come from the builder's first full run. |

#### 25.8.1 Expected results on the corpus (gate spec, 10 °C, Max standard)

**buck**

| Verdict | kicad-r1 | kicad-r2 | limits-r1 | limits-r2 | pcbc-r1 | pcbc-r2 |
|---|---|---|---|---|---|---|
| Span (pad centres, pair) | P 5.647 (L1.1–C_BOOT.2) | P 4.075 (C_BOOT.2–U1.2) | P 5.521 (L1.1–U1.2) | P 5.033 | **F 7.296** (C_BOOT.2–L1.1) | **F 7.502** |
| Evidence: SW copper extent mm; SW area F/B mm² | 7.93; 11.30/0 | 7.07; 12.32/5.41 | 8.04; 14.29/0 | 7.27; 13.27/0 | 9.82; 13.69/0 | 10.01; 12.79/0 |
| SW U1.2→L1.1, narrowest mm (raster) | **F 0.50** (one width over the whole 3.94 mm run) | **F 0.50** | P 0.80 (0.792) | P 0.80 (0.792) | P 0.90 (0.894) | **F 0.781** |
| 5V L1.2→C_OUT1.1 / C_OUT1.1→J_OUT.1 | P 1.00 / 1.00 | P 1.00 / 1.00 | P 1.20 / 1.20 | P 1.00 / 1.00 | P 1.20 / 0.90 | **F 0.781 / 0.781** |
| VIN C_IN1.1→U1.3 (other hops ≥ 0.99) | P 0.50 | P 0.80 | P 0.53 | P 0.50 | P 0.648 (pad entry) | P 0.60 (pad entry) |
| SW vias (min cut) | n/a | **F** (2: 1.35 A) | n/a | n/a | n/a | n/a |
| Station order | P | **F VIN** | **F 5V** (0.40) | **F 5V** (0.10) | P | P |
| Kelvin (feedback tap) | P | P | P | P | P | P |
| Rule (d) pads passed | C_OUT2.1 | C_OUT2.1 | C_OUT2.1 | C_OUT2.1; R_EN.1 (VIN) | none | none |
| Hot-loop area mm² (re-measure) / pad quad mm² | 3.00 / 3.04 | 2.85 / 2.85 | 2.85 / 2.85 | 2.93 / 2.945 | **5.06** / 3.09 | **4.93** / 2.80 |
| Hot-loop area mm² (pcbc's chain) / nH, upper bound (gate budget 2.37 nH) | 3.040 / P 2.134 | 3.150 / NC (withheld, 17.0 %) | 2.850 / P 1.979 | 2.945 / P 2.024 | 5.102 / **F 3.442** | 5.582 / **F 3.551** |
| Under U1: SW centre line mm / hot-loop route mm | 1.814 (the boot-cap branch, 0.2 mm track) / 0 | 0 / 0 (its 0.254 mm GND stub is not on the loop) | 1.830 (0.8 mm trunk) / 0 | 1.888 / 0 | 0 / 2.968 | 0 / 2.926 (+ GND vias) |
| Under, default (SW + hot loop) | **F** | P | **F** | **F** | **F** | **F** |
| (measured: SW centre line / route mm, `under_h2h_buck`) | 1.814 / 0 | 0 / 0 | 1.830 / 0 | 1.888 / 0 | 0 / 2.968 | 0 / 2.926 |
| Angles (off-direction tracks) | F 1 (6.34°) | F 2 | P | P | P | P |
| Grid (off-grid origins) | F 3/19 | F 4/12 | F 2/15 | F 5/15 | P | P |
| Fiducials: count (least centre-to-edge mm) | 3 (3.5) | **0** | 3 (3.35) | 3 (3.4) | 3 (4.0) | **2** |

At 20 °C the SW requirement is 0.5131 mm. buck kicad-r1's 0.50 mm still fails exactly, where the h2h standards
re-score passed it. The kicad-r2 vias fail at 1.83 A against 2 A; a thin-wall barrel reading would give 2.00 A, a bare
pass.

DECISION says both kicad runs "rerouted to obey" the TPS54202 rule. That holds only for the 2 A path: buck kicad-r1's
boot-cap branch, which is on the SW net, runs 1.814 mm under U1's body.

**c3_usb**

| Verdict | kicad-r1 | kicad-r2 | limits-r1 | limits-r2 | pcbc-r1 | pcbc-r2 |
|---|---|---|---|---|---|---|
| Part J1 (spec level) | **F** | **F** | **F** | **F** | **F** | **F** |
| VBUS / 3V3 narrowest mm at 0.5 A (0.1155 required) | P 0.40 / 0.40 | P 0.594 / 0.40 | P 0.40 / 0.396 | P 0.396 / 0.40 | P 0.396 / 0.396 | P 0.396 / 0.396 |
| USB feed order, both members | P | P | P | P | P | P |
| VBUS tee point | **F** (6.29 mm past J1.B4A9, span 4.8) | **F** (5.97) | **F** (4.94) | P | P | **F** (no point) |
| Rule (d) pads passed | C_VBUS.1, C_VBUS_HF.1, U2.3; U3.5 (lead J1.B4A9); four 3V3 caps | C_VBUS.1, C_VBUS_HF.1; four 3V3 caps | C_VBUS.1; five 3V3 pads incl. R_EN.1 | C_VBUS_HF.1; three 3V3 pads incl. R_EN.1 | none | none |
| Pair: main coupled sections | 0.4/0.2 (3.9 mm), 0.18/0.32 (3.8 mm) | 0.3/0.15 (6.2 mm) and 0.2-wide (5.9 mm), F.Cu GND alongside 62 % | 0.6/0.2 (2.5 mm) | 0.37/0.13 with side GND (14.3 mm) | 0.127/0.155, no F.Cu GND | 0.127/0.155, no F.Cu GND |
| Pair Z, Ω (method) | 110.6 KJ+t; 152.7 KJ+t | 108.5 at t = 0, lower with copper | 100.3 KJ+t (95.5–105.3 straddles) | 98.3 at t = 0; FD 102.6 | KJ refuses (w/h 0.083); KJ+J extrapolated 128, t = 0 152; openEMS at 0.127/0.127 125.2 | as pcbc-r1 |
| Pair impedance, `uncoupled_mm` = 2 | **F** | **F** | **F** | **F** | **F** | **F** (every board runs 7.64–8.56 mm of a member's copper, its stubs counted, outside any section; on its own kicad-r2's main run straddles the band and limits-r2's is in it, §28.2) |
| Pair copper (the larger member's, stubs counted) outside any section / outside the surely coupled ones, mm | 8.226 / 15.731 | 7.893 / 21.475 | 8.496 / 15.771 | 7.641 / 25.614 | 8.563 / 16.250 | 8.466 / 21.644 |
| Pair length mismatch mm, Path copper (the h2h's, stubs counted) | 0.077 (1.351) | 1.574 (0.406) | 0.346 (1.468) | 1.066 (0.075) | 2.688 (1.408) | 3.432 (1.928) |
| Pair skew against 3.577 ps | P 0.468 | **F** 9.139 | P 1.951 | **F** 6.190 | **F** 15.462 | **F** 19.743 |
| Angles | F 9 (6 + 3 near-misses) | F 3 | F 14 (10 + 4) | F 8 (6 + 2) | P | P |
| Grid | F 11/19 | F 8/19 | F 6/21 | F 4/22 | P | P |
| Fiducials: count (least centre-to-edge mm) | **0** | **0** | **2** | 3 (3.5) | **2** | **1** |
| Under U1, the antenna area (any copper) | P | P | **F** (GND fill, both layers) | P | P | **F** (GND fill, B.Cu) |

Notes on the c3_usb matrix:
- The rule (d) row is what `h2h_pads_passed` pins. A USB link passing U3.6, U3.4, J1.B6 or J1.B7 in line is no
  finding: a plain Path's links are held to rule (a) alone (§25.6), until §25.20 question 3 is answered.
- The feed order row is station order (`feed_order_h2h_c3`). The topology verdict is one property and also holds rule
  (a): a stub to the B-row contact leaving the J1.A6 or J1.A7 link outside its station pad is off-path copper meeting
  the link (§25.6 D; SPEC item 3 calls the third pad a stub). Under the base spec USB_DP's topology is therefore
  F F F P P P and USB_DN's F P P F F F; VBUS's is F F F F P F (limits-r2's tee holds and C_VBUS_HF.1 is met off its
  pads, the rule (d) row); 3V3's F F F F P P (`topology_h2h_c3`, §27.2). Under the gate specs, whose ESD stations are
  pins (`U3.I/O1`, `U3.I/O2`), the same: the copper between a station's two pads is the station's (§25.6 B), so the
  datasheet's flow-through routing breaks nothing, and what fails is the B-row stub.
- The ranking of the pair results must match verify-measures: limits-r2, then kicad-r2, then the rest.
- The fiducial rows use the lenient reading: centre ≥ 3.35 mm from the edge. Under the strict reading (the mask
  opening's edge ≥ 3.35 mm, so the centre ≥ 4.35 mm), every board with fiducials fails (§25.20 question 13).
- "Near-misses" are off-direction legs within 0.5° of a legal direction: three of kicad-r1's and four of limits-r1's
  within 0.001°, limits-r2's two at 0.248° and 0.2715° (an independent measure, §31). The exact-nm rule catches them;
  the h2h harness counted 6/3/10/6, the legs past 0.5°.

#### 25.8.2 Two structures, and compile's pair guidance

**Coupled CPWG** (`impedance::coupled_cpwg(w, s, g_p, g_n, h, er, t)`).
- **Odd mode.** An electric wall stands at the symmetry plane. The quarter-plane maps by ζ = z² to a half-plane, so
  the half-space capacitance is ε0·K(k)/K(k′), with k² the cross-ratio of (0, (s/2)², (s/2+w)², (s/2+w+g)²).
- **Backed dielectric.** It is the same, after Ghione and Naldi's tanh(πx/2h) map.
- **Zdiff** = Z_half(P) + Z_half(N), each half with its own side gap. With symmetric sides this is exact in quasi-static
  terms; with asymmetric sides it is an approximation.
- **Anchors.** Wen 1969 (IEEE MTT-17(12), the CPW conformal map); Ghione and Naldi 1987 (IEEE MTT-35(3), the
  conductor-backed tanh map and coupled CPW); Simons 2001, *Coplanar Waveguide Circuits, Components, and Systems*, ch. 6
  (coupled CPW). The builder confirmed the citations bibliographically, not against the texts (none is on this machine);
  the formula itself is confirmed by its known answers: Kirschning–Jansen at t = 0 with the side ground pulled away
  (within KJ's stated 1 %), the h2h field solve, and openEMS at t = 0 (every zero-thickness row within 0.3 %).
- **Built** as `coupled_cpwg(w, s, [g_p, g_n], h, er, t)`: each half's odd mode by the map, Gupta's edge widening D/2 on
  the air half for copper thickness (as `cpwg`), Zdiff the two halves in series.
- **The zero-thickness prototype** (verdicts' `zz.py`):
  - with the side gap going to infinity it equals Kirschning–Jansen at t = 0 to 0.3 % (0.3/0.15: 117.8 against
    117.5 Ω);
  - it reproduces the h2h field solve: 0.3/0.15/0.2 gives 108.5 against 108.7 Ω; 0.3/0.15/0.1 gives 102.0 against
    96.7–103.0 Ω; 0.37/0.13/0.2 gives 98.3 against 102.6 Ω.
- **Thickness is not optional.** At 0.127/0.127 mm, KJ gives 143.7 Ω at t = 0, 119.3 Ω with Jansen's correction, and
  openEMS gives 125.2 Ω.
- **The structure's validity and interval.** Both are set by its openEMS rows (`COUPLED_CPWG_ROWS`, 14 rows run by
  `tools/openems_coupled_cpwg.py`, openEMS 0.37.0), in two families: with side ground on both sides (w 0.3–0.6 mm,
  s 0.13–0.32 mm, side gap 0.1–0.2 mm, t 0–0.035 mm; openEMS / formula 0.998–1.062) and with none (w 0.127–0.6 mm,
  s 0.13–0.32 mm; 0.960–1.032), h 1.53 mm, Dk 4.6. A family's validity is the box its rows span, and its interval
  the family's worst ratio anywhere in that box: the rows are spread over it, not at its corners (the side family's
  worst, 1.062, is its 0.6/0.13/0.1 row). Narrow strips beside side ground (w 0.127 at g 0.1) did not settle in 40
  minutes of FDTD and are no rows, so that family refuses them. Ground on one side and none on the other is no
  family's: `Form::check` refuses it, and a section's bounds take the side family below (the side with none at the
  widest row's gap) and the family with none above. A side gap past the widest row is bounded by that row below and
  by none above (the formula falls as a side ground comes nearer); a section with no reference copper within 20 h is
  the family with none, below and above. Outside the covered range the structure refuses.

**Compile's pair guidance** (`pcbc_compile::lines::candidates`, `CompiledLine.candidates`, the `limits.md` table "Pair
candidates"). On every outer layer the pair may run on over a plane, compile states one candidate per structure:
coupled microstrip (Kirschning–Jansen with Jansen's thickness, ±5 %), coupled CPWG with side ground on both sides and
coupled CPWG with none (each its openEMS rows' box and interval).
- Each takes the least gaps its structure's validity and the nets allow: between the members the larger of the fab's
  `clearance_min` and their voltage spacing (the same column as a written gap), beside them the same between each
  member and the reference net; then solves w for `z_diff_ohm`.
- A candidate stands only inside its structure's validity, at or above the fab's `track_min`, with its interval
  inside the band; each refused structure says why.
- Each row gives the structure, w, s, the side gap, Z, the interval, the widths at the band's two ends (when both are
  inside the validity), and the validity with its source.
- With no gap written, every structure refused on every layer the pair may run on is `pair.impedance_unbuildable`, an
  error, and nothing is written at the fab floor; a least gap that is not derived (the nets' voltage unknown) is
  `pair.candidates_not_derived` (W). `pair.no_gap` stays an error at check: the gap is still the spec's to write, and
  the candidates are what it may write.
- A written gap's width is refused (not derived, the record naming the ratio) where Kirschning–Jansen does not hold,
  and a single-ended microstrip's where Hammerstad–Jensen does not: no width is published with an "extrapolated" note
  (`a_width_outside_its_forms_validity_is_not_derived`). Known answers: `pair_candidates_against_the_prototypes_guide`
  (verify-design's `guide.py`: 0.741 mm at s 0.16, band 0.406–1.362; coupled CPWG at t = 0 0.506 mm at s and side 0.15),
  `a_pair_with_no_candidate_says_why_each_structure_is_refused`.
- For h = 1.53 mm, t = 0.035 mm, Dk 4.6:
  - Coupled microstrip (valid): s 0.16 mm needs w 0.741 mm for 90 Ω (band 0.406–1.362); s 0.20 needs w 0.912 (band
    0.528–1.583); s 0.25 needs w 1.094 (band 0.665–1.809). At Dk 4.5: 0.767, 0.941 and 1.127.
  - Coupled CPWG (t = 0, so these overstate w): s 0.15 / side 0.15 needs w 0.506 (band 0.323–0.872); s 0.20 / side
    0.20 needs w 0.670 (band 0.430–1.138).
- Both families need necks at J1 (0.3 mm pads at 0.2 mm gaps), U3 and U1. The record states the breakout length that
  counts against `uncoupled_mm`.

### 25.9 The arbiter (full mode, builder A)

#### 25.9.1 Which project, and what is read

**Invocation.** `pcbc verify <board.star> [--project <dir | x.kicad_pro>]`. The default project is `<stem>.kicad_pro`
beside board.star. A missing project is `project.missing` (E).

`pcbc_ext::project::read` reads:
- `<stem>.kicad_pro`, `.kicad_pcb` and `.kicad_sch`. KiCad pairs them by stem, so a mismatched stem is `project.stem`
  (E).
- Every sub-sheet reached through `(property "Sheetfile" …)`, followed to closure.
  - A missing sheet is `project.sheet_missing` (E). A sheet that does not parse is `kicad.malformed` (E), and the
    sheets it names are not reached.
  - A path leaving the project directory, or a symlink whose target is outside it, is `project.outside` (E).
  - A file that does not resolve (a dangling symlink) or cannot be read is `project.missing` (E). Every file the run
    needs that is not read is a fact: a project whose `.kicad_pro`, board or root sheet is not read is not judged, and
    its run is not ok (`a_board_that_cannot_be_read_fails_the_run`).
- `<stem>.kicad_dru`, if present, only to report drift.

**Never read or copied:** `.kicad_prl`, `fp-lib-table`, `sym-lib-table`, `*.pretty`, `*.kicad_sym`, 3D models, `fab/`,
`*-backups`. KiCad 10 sheets embed their symbols and boards embed their footprints, so DRC, ERC and parity need no
library. Part parity (§25.4) replaces KiCad's library checks.

Each read is logged as `project/<path>` → sha-256.

#### 25.9.2 The run copy, file by file

The run directory is one `pcbc_ext::Workspace` for all of one verify's calls. It is removed on drop; `--keep-run <dir>`
copies it out first. The stem stays the project's own: KiCad 7 and later key symbol instances by project name, so a
renamed copy would break references and parity.

| File in the run | Content | Recorded |
|---|---|---|
| `<stem>.kicad_sch` and every sub-sheet | the project's bytes, unchanged | `project_sha` = `run_sha` |
| `<stem>.kicad_pcb` | the project's bytes, with every top-level `(group …)` removed and pcbc's groups inserted (below) | both shas; the edit list |
| `<stem>.kicad_pro` | the project's JSON with the owned keys (§25.9.3) replaced; other keys (UI presets, teardrops, text variables) kept | both shas; one entry per replaced key |
| `<stem>.kicad_dru` | the compiled file, whole | `project_sha` (or null) and `run_sha` |

**Why the board copy changes only its groups.** Every other board-side setting is a decision that shapes geometry or
what the fab receives:
- pad and footprint local clearances shape the fills;
- `solder_mask_min_width` merges mask openings when plotting;
- zone clearance and minimum thickness shape the fills.

The arbiter judges the copper those settings produce and never rewrites them. A board setting that disagrees with a fab
profile number is `arbiter.setup` (E). pcbc's own judge measures clearances against the compiled numbers whatever a
local override says.

KiCad does not. It applies a pad's local clearance (its own, else its footprint's) before any rule, in both directions,
floored only at the board minimum clearance, and reads 0 as no override (`kat_local_pad_clearance_against_a_rules_file`,
measured on KiCad 10.0.6). A zone's own clearance shapes only its fill: the rules still bind its DRC (measured). So:
- an override above the compiled clearance makes KiCad the stricter method, and what it finds is `verify.drc`;
- an override below it holds the pad, in KiCad's DRC, at the larger of the override and the copy's board minimum (the
  fab's floor). Where that is below a compiled clearance of the pad's net, KiCad's DRC is the weaker method on that
  pad, and the judge alone measures it at the compiled number: `arbiter.local_clearance` (W) states the three numbers.
  On `jlcpcb_2l_1oz` every compiled clearance of the corpus is the fab's floor, so no corpus board has one.

**pcbc's groups.** KiCad lets an item belong to one group only, so the project's groups come out before pcbc's go in.
pcbc's groups come from the inference (§25.6):
- `pcbc:link:<net>:<from>><to>` holds the items that carry that one link (no rule on a model's link reads a width, so
  its necks are not kept apart: the `pcbc:neck:` group is pcbc's own copper's, §24.5);
- an item in several links' copper goes in no group. `judge.junction` already reports it.

The edit uses `sexp::spans` and `patch::apply` (sorted edits; an overlap is refused). The group text comes from the
existing `BoardGroup` writer. `copy_is_the_project_byte_for_byte_but_its_groups` holds this on all twelve boards.

#### 25.9.3 The owned keys and the compiled rules

`pcbc_verify::project::OWNED` lists the keys. Each is replaced whole.

| `.kicad_pro` key | Compiled value |
|---|---|
| `board.design_settings.rules.min_*` | the fab profile's eleven minimums (clearance, copper to edge, hole clearance, hole to hole, silk clearance, text height and thickness, through-hole diameter, track width, via annular width, via diameter); the other `rules` keys (`max_error`, `min_connection`, …) are kept |
| `board.design_settings.rule_severities` | every DRC check key of the pinned KiCad (74), error unless listed below |
| `board.design_settings.drc_exclusions` | `[]`; each project exclusion becomes `arbiter.exclusion` |
| `erc.rule_severities` | the library checks below, ignored; no other key, so every other ERC check is at the pinned KiCad's own default. ERC is KiCad's electrical policy: pcbc compiles none, so the project may not relax it. |
| `erc.pin_map` | removed: KiCad reads its own default matrix. pcbnew writes no `erc` section in a project it creates, so a key's absence is how KiCad states its own ERC default, and pcbc does not restate it. |
| `erc.erc_exclusions` | `[]` |
| `net_settings.classes` | `Default` (the fab floor: `clearance_min`, `track_min`, the profile's via), plus `pcbc:<net>` for each net with a compiled width or impedance |
| `net_settings.netclass_patterns` | one exact pattern per `pcbc:<net>`, spelled as the board's own net name (`/SW` or `SW`) |
| `net_settings.netclass_assignments` | `null` |

**DRC severities.** Every check is an error except these:
- **Ignored, because a pcbc check replaces it:**
  - `lib_footprint_issues` and `lib_footprint_mismatch`: part parity replaces them, and the run has no library tables;
  - `footprint_filters_mismatch`: library metadata;
  - `missing_tuning_profile`, `tuning_profile_track_geometries` and `net_chain_tuning_profiles`: lengths are the
    rules' Path rules.
- **Ignored, because pcbc compiles no rule on what they check:** `net_chain_return_path` and `net_chain_stub_length`
  judge a KiCad net chain against its own limits, which no physics requirement names; net chains are candidates at
  stage R2 (§34.4.4), and a check becomes an error when a rule on it is compiled.
- **Reported at KiCad's default, never counted:** `isolated_copper`, `track_dangling`, `track_not_centered_on_via`.
- **Errors where KiCad's default is milder** (24, against the fixture below):
  - copper and holes: `connection_width`, `copper_sliver`, `copper_outside_board`, `hole_to_hole`,
    `holes_co_located`, `microvia_crosses_core`, `microvia_stack_not_filled`, `padstack`;
  - parts: `duplicate_footprints`, `missing_courtyard`, `footprint_type_mismatch` (the CPL takes the SMD or
    through-hole type from it), and `footprint_scaled_with_pads` (a footprint KiCad scales, which pcbc's reader does
    not read, §34.9);
  - the seven silk and text checks (fab limits): `silk_edge_clearance`, `silk_over_copper`, `silk_overlap`,
    `text_height`, `text_thickness`, `mirrored_text_on_front_layer`, `nonmirrored_text_on_back_layer`;
  - `via_dangling` (KAT 4);
  - parity (§25.20 question 15): `extra_footprint`, `missing_footprint`, `net_conflict`, `footprint_symbol_mismatch`.
- **A warning:** `footprint_symbol_field_mismatch` (M4, §32.7): a field other than Reference, Value and Footprint that
  differs is `parity.field` (W) in fast, so KiCad's finding is held at the same severity.

`assertion_failure` is an error, KiCad's own default; each assertion rule pcbc compiles states its own severity, which
KiCad reports (the canary a warning, the angle rules errors).

The table is pinned against the project file the pinned KiCad wrote itself for a new board,
`tests/fixtures/kicad-default.kicad_pro`, made by `kicad-default.make.py` (stage N, §34.11.3): the nightly has no
bundled Python and no `pcbnew` module, and `kicad-cli pcb upgrade` and `pcb drc` write no project file, so the script
starts `kicad-cli api-server` on the smallest board KiCad reads (no project beside it, an empty configuration home) and
sends `SaveDocument`, which saves the board and its project with every setting at KiCad's default; its client is
Python's standard library and KiCad's own `libnng`. `every_kicad_check_has_a_severity_and_a_reason` reads its 74 keys.
A project KiCad 10.0.6 saved (the corpus's buck kicad-r1) names 62: all the pin's but 13 (`assertion_failure`,
`copper_outside_board`, `footprint_scaled_with_pads`, `hole_aspect_ratio`, `malformed_microvia_stack_span`,
`microvia_crosses_core`, `microvia_stack_depth`, `microvia_stack_not_filled`, `net_chain_return_path`,
`net_chain_stub_length`, `net_chain_tuning_profiles`, `via_diameter`, `via_stitch_overlap`), and `zones_intersect`,
which the pin no longer writes. The pin's `Default` class is 10.0.6's, field for field.

**ERC library checks** are set to ignore: `lib_symbol_issues`, `lib_symbol_mismatch` and `footprint_link_issues`.

**The compiled `.kicad_dru`** (`pcbc_verify::rules`), in this order, each rule named `pcbc <what>: <constraint>
[<source>]` (stage R, §34.4.2):
1. the canary (§34.4.2: its name states what KiCad does not check, with the physics closure's hash);
2. the fab and net rules: clearance per class pair and layer side, holes, edge, silk, angles, and pads of one part at
   the IPC-2221C A7 number per net pair (V2: `rules::pads_of_one_part`, one `pads_of_one_part:<a>:<b>` rule per net pair
   compile derived a spacing for, after placement's 0 mm rule for a part's own pads, so KiCad's last matching rule
   holds each such pair to it);
3. the link-group rules from `pcbc_judge::dru::group_rules`: layers, `via_count`, `length`. No width: V4 holds each
   piece of a model's link to the width its current needs with the plane under that piece and passes its necks, and V8
   judges a pair's impedance by its sections, which no group-wide `track_width` states; a minimum there would put KiCad
   errors on copper V4 passes (§31). The width rules (`dru::width_rules`) are pcbc's own copper's, drawn at compile's
   widths;
4. the pair rules through `inDiffPair`, each with its KAT.

There are two variants. `RulesFor::Project` has only the rules that need no groups; it is what `compile --write-rules`
writes into the owner's project, as one delimited block last in his `.kicad_dru` (§34.5). In it the fab's copper
floor is a rule of its own, each rule with a minimum is followed by one rule per number his project holds its items to
that asks more (his board minimum, the class that governs each net, a class's pair gap, his own rules of the
constraint), and the 0 mm rule for a part's own pads, which only relaxes, is left out (§34.5: a custom rule replaces a
class's number, the board minimum and his own rules, lower or higher). `RulesFor::Run(groups)` adds
the group rules; the run copy's file is `(version 1)` and the block alone, since its classes are pcbc's. Drift compares
the project's block with the Project variant only (§25.9.4).

#### 25.9.4 Drift: every difference is a fact, and none changes a verdict

| Code | Severity | When |
|---|---|---|
| `arbiter.rules_differ` | W | The project's `.kicad_dru` holds no pcbc block, or its block differs from the Project variant. Rules are compared as (name, constraint, layer, condition, severity) tuples, since a name now states the number and its source. The fact lists rules only in the block and rules only compiled. The owner's rules outside the block are his: the record lists them by name under `rules_outside`, with no fact (stage R, §34.5). Corpus case: c3_usb limits-r1's own file writes `(severity warning)` on 8 rules, so its skew, uncoupled length and 12 track-angle findings were all warnings in its own DRC, and "DRC 0 errors" there meant nothing; those rules are now `rules_outside`, and the missing block is the fact. |
| `arbiter.setting_differs` | W | One per write `compile --write-rules` would make into the project's namespace (§34.5): a `pcbc:*` class or its pattern, a fab minimum or a DRC severity the project holds laxer than pcbc's, with both values. The owner's own classes, patterns, assignments and ERC settings are his and no difference. |
| `arbiter.exclusion` | W | One per DRC or ERC exclusion in the project. The violation it hid comes back as its own fact. |
| `arbiter.groups_replaced` | note | The names of the project's groups that were removed. Full mode only: it is about the run copy. |
| `arbiter.fill_stale` | W | Per (net, layer), when the saved fill differs from KiCad's refill of the arbiter's copy (under the compiled rules), compared exactly as multisets of nm point lists, with both areas. |
| `arbiter.setup` | E | A board setting with a fab-profile number that disagrees with it: a written `solder_mask_min_width` other than the profile's mask dam. A setting the board does not write is KiCad's default and no fact. |
| `arbiter.local_clearance` | W | A pad whose local clearance (its own, else its footprint's) holds it, in KiCad's DRC, below a compiled clearance of its net (§25.9.2): the local, KiCad's and the compiled number. Both modes. |

What drift tells the model is that KiCad's editor is showing it rules other than the ones that judge the board.

#### 25.9.5 The three KiCad calls

The three calls run in one `Workspace`, in this order. Each is independent: a failed call is a fact, and the others
still run.
1. `kicad-cli sch export netlist --format kicadsexpr -o netlist.net <stem>.kicad_sch`, for sheet parity.
2. `kicad-cli sch erc --format json --severity-all --units mm -o erc.json <stem>.kicad_sch`.
3. `kicad-cli pcb drc --format json --severity-all --units mm --schematic-parity --refill-zones --save-board -o drc.json <stem>.kicad_pcb`.

**Environment.** This is today's `run()`: the environment cleared, `PATH=/usr/bin:/bin`, `HOME`, `KICAD_CONFIG_HOME`
and `TMPDIR` inside the run directory, stdin null, no `--define-var`.

**Finding kicad-cli.** `PCBC_KICAD_CLI`, else `PATH`, through `KicadCli::find_pinned` (stage R).
- Missing in full mode, or a kicad-cli of another version than the pin (`ext.unpinned`'s message), is
  `arbiter.no_kicad` (E), and every verdict the run would have produced is not checked.
- A file newer than the kicad-cli in use can read is `arbiter.tool_older` (E): the newest board version a kicad-cli
  reads is the one its own saves write, known for a release series (major.minor: 9.0, 20241229; 10.0, 20260206) and
  for a nightly by its full version alone, since a nightly's format moves from build to build (the pin,
  `10.99.0-6353-g0ef63a79e8`: 20261031, stage N), and KiCad is not run on a newer file. A version the table does not
  know (another nightly, a series it does not hold) makes no claim.
- Fast mode never looks for kicad-cli.

**Timeout.** 120 s per call (today's `KicadCli` value), changeable with `--kicad-timeout`.
- A timeout is `ext.timeout`, and its verdicts are not checked.
- The calls measured 0.34–1.0 s each.
- A short timeout can only lose verdicts, never pass one, so the number is headroom, not physics, and is not stamped.

**Measured on three corpus boards** (kicad-cli 10.0.6, under the lock): netlist 0.34–0.54 s; ERC 0.36–0.38 s (1.46 s on
the first, cold call); DRC with refill and parity 0.83–1.00 s. About 1.6–1.9 s of KiCad per board.

#### 25.9.6 Reading the reports back

- **The canary.** The run's `.kicad_dru` block starts with the canary, an assertion on the board's least footprint
  reference named `pcbc canary: …` (§34.4.2). A DRC report with no violation of a rule whose name starts `pcbc canary:`
  means KiCad dropped the file: `verify.rules_dropped` (E), and KiCad's DRC counts as not run. A board with no footprint
  has no canary to fire, so its DRC reads as dropped. A clearance finding's numbers are read after the rule's name
  (the last `clearance … mm` and `actual … mm`), since a name carries its source text.
- **Reports are read closed.** A finding without KiCad's type, severity or description, or of a severity KiCad does not
  write (`error`, `warning`, `info`), means the report is not KiCad's form: `ext.failed`, and the report is not read
  (`a_report_not_in_kicads_form_is_not_read`). No finding is ever read at a milder severity than KiCad wrote.
- **DRC violations** become `verify.drc` facts at the compiled severity. They keep KiCad's type, description, items and
  positions, and the item uuids (`DrcItem` gains `uuids`). `shorting_items` and `clearance` both feed net clearance.
- **KiCad's parity findings** become `verify.sch_pcb` (E). **Unconnected items** become `verify.unconnected` (E).
  **ERC findings** become `verify.erc` at KiCad's severity.
  - The corpus ERC warnings are pin-type pairs from the fetched symbols: 12 on buck and 56 on each c3_usb board.
- **The netlist** is checked against the spec as `parity.sheet`.
- **The refilled board.** `drc_in` stamps the run copy's board at the epoch before KiCad runs, and `saved_board` reads it
  back only when KiCad's save gave it a later time: a board KiCad did not save is `ext.failed`, never read as a refill
  (`a_board_the_drc_did_not_save_is_no_refill`; a recording without `refilled.fills` likewise,
  `a_missing_refill_is_a_fact_never_the_saved_fill`). Every run with no refill carries the fact that says why, and is
  not ok. It is read as `fills_only` reduces it (what a recording keeps as `refilled.fills`, so a live run and its
  replay read one text), and only its zones' `filled_polygon` nodes are taken, matched to the project's zones by uuid.
  Every fact the reader gives on that text is verify's, said of KiCad's refilled board and naming the zone by uuid (a
  zone it does not read would otherwise keep no copper in silence), but the open outline the reduction makes on every
  board (`a_refilled_zone_the_reader_does_not_read_is_a_fact`). They replace
  the saved fills in the board read from the project's own file. Everything else comes from the project's file,
  because KiCad's saved board also changes formatting and item order. The judge and the physics then run again on that
  board.
  - `kat_save_board_changes_only_fills` compares the parsed items by uuid. It is evidence; the design does not depend on
    it.
- **Stale fills.** Two refills differ: KiCad's refill of the project's own files (what the model's editor shows) and
  its refill of the arbiter's copy under the compiled rules (what full mode judges). The first, measured by
  `kat_refill_replaces_a_stale_fill` and by an independent computation (the shoelace on exact decimals over every
  saved `filled_polygon`, §26), mm²:

  | Board | Layer | Saved | Refilled (project's rules) |
  |---|---|---|---|
  | c3_usb limits-r1 | F.Cu | 398.391 | 414.090 |
  | c3_usb limits-r1 | B.Cu | 548.922 | 563.060 |
  | buck kicad-r2 | F.Cu | 196.858 | 198.607 |
  | buck kicad-r2 | B.Cu | 322.496 | 323.749 |
  | c3_usb pcbc-r1 | B.Cu | 594.626 | unchanged |

  The design's first table (398.184, 548.722, 196.821, 594.459) came from a prototype whose pattern match dropped
  points of some polygons. Under the compiled rules every corpus fill is stale (§26), since the compiled clearances
  are below the projects' own classes.

#### 25.9.7 The stamp and the record

The stamp is `Stamp::new("verify", version, build, &reads, {}, options).with_tools({"kicad-cli": "10.0.6"})`.
- `reads` holds the loader's log, `project/<path>` for each project file, and `run/<name>` for each file as written into
  the run directory. That last entry proves exactly what KiCad was given.
- `options` holds `mode` and `baseline`.
- `arbiter.outputs` holds the sha-256 of `drc.json`, `erc.json`, `netlist.net` and the refilled board. These are
  outputs: recorded, not hashed into the stamp. Each is hashed in a stable form (`kicad::stable`; an output that does not
  read in its form has none, is `ext.failed`, and has no hash): a report without its
  `date` and with its findings in one order (KiCad's DRC runs on several threads and writes them in an order that
  changes from run to run), the netlist without its `(source …)` (the run directory) and `(date …)`, and the refilled
  board reduced to its header, layers, setup, nets and zones (what verify reads of it).

Records go to `<project>/.pcbc/verify/{fast,full}.json`, plus `board.lines` (`pcbc_verify::lens`, the review lens: one
line per footprint, pad, track, via, zone, rule area, drawing and group of the board the model wrote, every field verify
reads written out with lengths as exact decimals of the file's nanometres and a fill as its area per layer to
0.001 mm², the lines sorted, never read back). `prim_line` cannot write it: it holds pcbc's own primitives, not a model's
board. Both are written in one `replace_whole` under an `flock` on `.pcbc/verify/lock`. `.pcbc/` ignores
itself: whoever makes it writes `.pcbc/.gitignore` holding `*` (§34.2, `pcbc_ext::record::own_dir`).

### 25.10 Two speeds, and the baseline gate

**`--fast` never starts KiCad** (§32.8 changes this: fast runs KiCad's netlist export when the circuit's cache misses):
1. load and compile board.star (5–87 ms on the examples);
2. `project::read`, then the reader, with the saved fills;
3. parity: pads, parts, stackup, and board-only parts (the sheet's references are read directly);
4. the scene, link inference, the judge rules, and the V1–V10 verdicts;
5. drift.

Fast never reads the project's rule files to judge, so a project that tampers with its rules cannot affect it. Its
fill-based verdicts say "on the saved fill". Sheet parity, ERC, KiCad's DRC and the refill are not checked: the
record's `arbiter` is `{"ran": false, "not_checked": ["sheet parity: fast mode never starts KiCad", …]}` (full mode
without KiCad says why the same way). It writes `fast.json` and `board.lines`. `Judged::Fast` holds no arbiter, so fast
cannot start KiCad.

**Full** runs fast's steps 1–3, then the arbiter (§25.9), then step 4 on the refilled board, then the KiCad facts. It
writes `full.json`. A verdict may differ from fast's by KiCad's answers (a clearance verdict reads KiCad's DRC) or by
the refill, and each difference is listed in the record's `fast_full`: `{req, property, fast, full, by, fills}`. Full
judges the verdicts three times to tell the two apart: fast's (saved fills, no KiCad), the saved fills with KiCad's
answers, and the refill with them. `by` holds `kicad` when the first two differ and `fill` when the last two do; `fills`
lists every (net, layer) the refill changed when `by` holds `fill` (`fast_and_full_differ_only_with_their_cause`).

**`--baseline <rev|file>`** is the commit gate.
- **`<rev>`:** `Git::archive` (`git archive | tar -x` into a `Workspace`, both separate processes: the `tar` crate is not
  in the offline registry, and the system's tar needs none) gives the tree at the
  revision. Verify runs there in the same mode with the same binary, so a difference is the design's, never the tool's.
  The recommended hook is `pcbc verify board.star --baseline HEAD`.
- **`<file>`:** a prior `fast.json` or `full.json`, its verdicts and facts read back as the model's types. A stamp
  whose `pcbc_version`, `build` or `tools` differs from this run's is `baseline.other_build` (W), one per field.
- The CLI takes `--baseline X` as a file when a file `X` exists, else as a revision (`Baseline::named`). The stamp's
  `options.baseline` is `rev X` or `file X`; the record's `baseline` is `{against, available, commit, mode, stamp, ok,
  summary}` of the baseline run (`mode` the revision's run's, or the file's), every field but `against` null when it is
  not available.

Verdicts are keyed by (requirement id, property). Requirement ids are subject keys
(`Path(5V:L1.2>C_OUT1.1>J_OUT.1)`), so editing lines elsewhere in board.star does not move them.

Each of these is a `baseline.regression` (E):
- pass → fail, or anything checked → not checked;
- fail → fail where a measure moved further past its limit. "Away from its limit" needs the side the measure keeps, so
  `Measure` carries `keep` (every measure with a limit sets it, a test holds that): `at_most`, `at_least`, `within`
  `{lo, hi}` (a band around its limit, the target: a pair section's impedance and its tolerance), or `near` (a target
  with no band stated: compile's width for an impedance). `Measure::past` is how far the value lies past its limit on
  the side it keeps, 0 on its side or inside its band (`near` is never past), and `Measure::worse` is `past` grown (for
  `near`, farther from its target). So a passing measure of a failing verdict that moves within its limit or its band
  is no regression, and an equal value is no change whatever the side (the output is deterministic). The regression
  carries `then` and `now`;
- a new error fact, keyed by (code, subject, the uuids of the board items it stands on — its `places` — else its items
  sorted with coordinates stripped), counted, so a second fact of one key is new. A fact that only moved is not new: a
  uuid stays with its item when the item moves, and when the judge's normalisation chains segments differently (the
  judge names a leg `<chain> leg N`, and a width changed elsewhere re-chains; measured on buck limits-r1, where three
  `judge.entry` and two `judge.junction` facts were renamed by one narrowed segment). Each uuid is keyed with its
  place's layer: a zone's fill on F.Cu is not its fill on B.Cu. A fact stands on what it is about: the fiducial count
  on the board (it names the fiducials it counted in its message), so a fiducial added changes its number, not its key
  (`a_fiducial_added_is_no_regression`). The facts on one item and layer are counted, not told apart: a fill's islands
  are renumbered by any refill, so one sliver fixed and another found on the same fill is no change in the count. The
  regression carries the new fact's places.

The other baseline facts:
- `baseline.requirement_removed` (W) and `baseline.new_requirement_fails` (W);
- `baseline.newly_judged_fails` (W): not checked at the baseline, judged now and failing. Like a new requirement, the
  baseline never judged it, so it is no regression (it is in `open` either way), and a model is never pushed to keep a
  requirement unchecked. A baseline whose board does not read judged nothing: every verdict judged now is newly judged,
  and every error fact of the board is new;
- `baseline.improved` (N): fail or not checked → pass; fail → fail with a measure nearer its limit and none further; an
  error fact of the baseline gone. The summary counts `regressions` and `improvements`;
- `baseline.unavailable` (E) when the revision, the repository or the file is not found or does not read, or the spec
  or project lies outside the repository (`a_revision_is_verified_in_the_same_mode_and_inside_its_repository`).

**Exit codes.**
- Without `--baseline`: 0 when `ok`, 1 otherwise. `ok` means no error fact and no failing verdict.
- A Pair's sizing facts are warnings in verify: `pair.no_gap`, `impedance.no_layer` on a Pair, and
  `pair.impedance_unbuildable` say that compile cannot size the copper pcbc would draw for the pair, and V8 judges the
  pair's copper laid whether or not compile could size it (`pcbc_verify::full::load`,
  `a_pairs_sizing_facts_are_warnings_in_verify`). Check and compile keep them errors: the owner's answer F
  (2026-10-31, a gap is required) is about sizing.
- With `--baseline`: 1 only on a regression or `baseline.unavailable` (a gate that cannot compare fails closed), so a
  board still in progress can be committed when nothing got worse. `Verified::fails` is the answer the CLI exits with
  (`the_gate_fails_closed_and_takes_a_file`).
- 2 is a usage error.

### 25.11 What the model reads: `pcbc.verify/1`

```json
{
  "schema": "pcbc.verify/1", "ok": false, "mode": "fast",
  "spec": "buck.gate.star", "project": "buck.kicad_pro",
  "summary": {"requirements": 9, "pass": 7, "fail": 3, "not_checked": 2,
              "errors": 10, "warnings": 15, "notes": 10, "regressions": 0, "improvements": 0},
  "open": [
    {"rank": 12, "kind": "verdict", "code": null, "req": "NetReq(SW)", "property": "span",
     "fact": "SW's pads C_BOOT.2 and L1.1 are 7.296 mm apart, centre to centre; SW's span is 6 mm",
     "numbers": {"measure": "the farthest two pad centres of SW: C_BOOT.2 and L1.1",
                 "measured": {"value": 7.29593, "lo": 7.295930372474781, "hi": 7.295930372474781, "unit": "mm"},
                 "limit": {"value": 6, "unit": "mm"}, "keep": "at_most"},
     "places": [{"file": "buck.kicad_pcb", "item": "Footprint C_BOOT pad 2", "uuid": "…", "layer": "F.Cu", "at_mm": [18.82, 8.85], "line": 270},
                {"file": "buck.kicad_pcb", "item": "Footprint L1 pad 1", "uuid": "…", "layer": "F.Cu", "at_mm": [22.23, 15.3], "line": 985}],
     "spec": {"file": "buck_spec.star", "line": 50, "col": 5}, "facts": []}
  ],
  "unchecked": [{"req": "NetReq(VIN)", "property": "clearance", "stage": "compile",
                 "reason": "not derived: missing NetReq(\"SW\", volts=), NetReq(\"BOOT\", volts=) …", "blocker": null,
                 "evidence": ["… the verdict's measures that hold a value …"]}],
  "verdicts": ["… Verdict, its shape unchanged but for Measure.lo/hi/keep/items; checker names the method and the fill …"],
  "facts": ["… Fact, one shape, with places …"],
  "arbiter": {"ran": true, "not_checked": [], "tool": {"kicad-cli": "10.0.6", "path": "…"}, "stem": "buck",
    "files": [{"name": "buck.kicad_pcb", "project_sha": "…", "run_sha": "…", "edits": ["groups removed: 0", "groups added: 7 (31 members)"]},
              {"name": "buck.kicad_dru", "project_sha": "…", "run_sha": "…", "edits": ["replaced whole"]}],
    "groups": ["pcbc:link:…"],
    "fills": [{"net": "GND", "layer": "F.Cu", "saved_mm2": 196.821, "refilled_mm2": 198.570}],
    "kicad": {"drc": {"error:clearance": 0}, "erc": {"warning:pin_to_pin": 12}, "sch_pcb": {}, "unconnected": 0, "canary": true},
    "outputs": {"drc.json": "…", "erc.json": "…", "netlist.net": "…", "refilled.kicad_pcb": "…"}},
  "fast_full": [],
  "baseline": null,
  "stamp": {"stage": "verify", "sha": "…", "build": "…", "reads": {}, "tools": {}, "options": {"mode": "fast"}},
  "timing_ms": {"load": 42.752, "read": 17.1, "fast": 52.887, "verdicts": 16.96, "total": 134.069}
}
```

**`open` is the to-do list** (`pcbc_verify::record`). It holds every error fact and every failing verdict. Every item has
one shape: `rank`, `kind` (`verdict` or `fact`), `code` (null for a verdict), `req`, `property`, `fact` (the verdict's
reason or the fact's message), `numbers`, `places`, `spec`, `facts` (indices into `facts`).
- A failing verdict merges every error fact of its requirement (`Fact.req`) into its item; such a fact stands alone only
  when its requirement has no failing verdict. A baseline fact is never merged.
- A verdict's `numbers` is the measure that fails it: the first that breaks its limit on the side it `keep`s. A
  clearance verdict KiCad's DRC fails carries KiCad's items, nearest first, each with the clearance its rule asks and
  the one KiCad found and that item's uuids (`pcbc_judge::verdicts::Clearance`), so its numbers and places are KiCad's. A verdict
  failed by a rule and not by a number (a tee, an order) has none, and its text line states the reason.
- **Places.** A verdict's are the places of that measure's `items` (`Measure.items`: the pads of a span, the barrels of
  a via cut, the legs of a bypass, the vias under a part), then those of its merged facts, else the board's pads its
  subject names (a Path's or Loop's stations, a net's pads, a Pair's members' pads, a part's footprint). A fact's are
  its items found on the board (`pcbc_verify::places`: a pad as `REF.PAD`, a footprint by reference, a track, via, zone,
  drawing or group by uuid, the judge's `<chain> leg N` as the segment it was cut from, `fill of zone <uuid> on <layer>`,
  a board setting at the board's `(setup …)`, the board file itself as `Board`), else the board item on the line it is
  `at`. Both modes resolve on the project's board.
- Order: the spec and project (parity, the reader, check and compile); the board's own findings (the judge's rules,
  hygiene); the requirements (failing verdicts, and error facts of a requirement); KiCad's answers; drift; the
  baseline. Within the requirements, by the requirement's line; within the others, by the first place's file and line,
  else the spec line. Then by the facts' own order.
- `spec` is the requirement's line, or a spec fact's own `at`. On the corpus every open item has a place or a spec
  line (`every_open_item_has_a_place_or_a_spec_line`); that took `net.volts_not_derived` an `at` (the first such net's
  declaration), `Setup` a line, and the fiducial count fact its items.
- It says what is wrong and where, never what to do (§7b).

**`unchecked`** holds every verdict not checked: its `stage`, `reason`, `blocker` (the code check stopped it with, else
the first error, else warning fact of its requirement) and the measures that hold a value all the same.

**Shape changes.**
- `Fact` gains `places: Vec<Place>`, where `Place` is `{file, item, uuid, layer, at_mm, line}`; the list is empty for a
  spec fact. The fact-shape test (`every_fact_has_one_shape_and_the_requirements_carry_their_sources`) changes with it.
- `Measure` gains `keep` (§25.10) and `items`.

**Determinism.** `timing_ms` is the only field outside the guarantee: two runs are byte-identical apart from it
(`verify_is_deterministic` in full mode on the recordings, `fast_verify_is_deterministic`).

**Text output** (`pcbc_verify::record::text`, from the record) is one line per open item, then the summary:

```
error NetReq(SW) span 7.29593 mm > 6 mm at buck.kicad_pcb C_BOOT.2 (18.82, 8.85), L1.1 (22.23, 15.30) [buck_spec.star:50]
error judge.edge: fill of zone d4a1… on F.Cu reaches 0.2755 mm from the board edge …; the fab keeps copper 0.3 mm inside at buck.kicad_pcb Zone GND d4a1… (6.45, 2.10)
failed (fast): 9 requirement(s), 7 pass, 3 fail, 2 not checked; 10 error(s), 15 warning(s), 10 note(s); stamp 5d0515f8f2a1
```

A verdict's line prints its measure against its limit with `>` (`at_most`), `<` (`at_least`) or `outside lo-hi`
(`within`), else its reason. With
`--baseline` the summary adds the regressions and improvements.

### 25.12 The CLI, and what is parked

**Phase 1** (before the gate) adds two things: `pcbc verify`, and `pcbc compile --write-rules [<project>]`. The latter
writes pcbc's namespace into the project (§34.5, as built at R, §36): one delimited block last in the `.kicad_dru` (the
Project variant's rules, each followed by what keeps it from lowering the owner's classes, board minimum and rules),
the `pcbc:*` classes and patterns and each fab minimum and DRC severity the project holds laxer, in the `.kicad_pro`,
and `limits.md` under `.pcbc/compile/`. `limits.md` (`pcbc_verify::limits`) states numbers and sources only: the fab
profile's limits, every requirement with its numbers and source, the clearance between each pair of net classes, each
link's width per layer, and each line of a set impedance (width, gap, band), a number compile does not derive stated
with what it lacks. No file carries a banner: the block's delimiters and each rule's name (`pcbc <what>: <constraint>
[<source>]`) say what pcbc wrote, and every other byte and key stays the owner's. The gate's limits arms need both.
Everything else waits for the gate. If the kill switch fires, option 3 decides what remains.

**Phase 2** (after the gate passes):

| Command | What it does |
|---|---|
| `pcbc check <board.star>` | the spec alone: the circuit, part proving (with V2), the spec's consistency |
| `pcbc compile <board.star> [--write-rules]` | as phase 1 |
| `pcbc verify <board.star> [--project] [--fast] [--baseline <rev\|file>] [--keep-run <dir>] [--kicad-timeout <s>]` | §25.9, §25.10 |
| `pcbc fab <board.star> [--project] [--out]` | full verify first; on an error, `fab.blocked` and no package. Otherwise Gerbers and drill from the run copy's refilled board (what ships is what was verified), and BOM and CPL from the spec's parts and the board's poses. |
| `pcbc place <board.star> --draft [--intents draft.star] [--dry]` | the Rust placer. The model's locked footprints are its anchors. It writes each unlocked footprint's `(at x y angle)` by `patch`, leaving every other byte alone. It never gates, and nothing reads `draft.star` again. |
| `pcbc lang`, `std`, `explain`, `part pins` | unchanged |

**Removed:** `sch`, `judge`, `draw`, `rip`, `route`, `build`, `tool`, `migrate-board`. `fetch` stays `cli.not_yet`.

**How parked code is parked.** It is deleted in one commit, and that commit's parent is tagged `parked/step5-2026-11`
(§25.20 question 22). A later section of this document lists each removed path, its tests, and
`git checkout parked/step5-2026-11 -- <path>`.
- **Removed:**
  - `crates/pcbc-sch`;
  - from `pcbc-stage`: `sch.rs`, `draw.rs`, `place.rs` and the route stage. Its KiCad-judgement code moves to
    `pcbc-verify`, `files.rs` moves to `pcbc_ext::record`, and the crate goes;
  - `pcbc-judge`'s `draw.rs`, `lines.rs` and `draw_tests.rs`;
  - `pcbc-kicad::board::decompile` and the sheet decompile;
  - `pcbc-lang`'s `sch.rs`, and the `Track`, `Via` and `Angles` statements of `layout.rs`. `Angles(extra=)` is a rule,
    so it moves into board.star.
- **Moved, not removed:** `kat.rs`'s rule tests move to `crates/pcbc-verify/tests/kat_rules.rs`; the rules still hold.
- **Kept:**
  - `pcbc-place` (as `place --draft`);
  - the board writer `board_text` (the scale test's fixture writer, and `init` if adopted);
  - the judge's scene, numbers, topology, rules, verdicts and dru (the verifier).

The parked crates are not kept compiling: they need the layout and schematic decision vocabularies this design
retires.

**Sources in the example tree.**
- `examples/<b>/<b>.star` stays.
- `schematic.core.star` and `golden/schematic.gen.star` go.
- `layout.core.star` becomes `draft.star`, which holds intents only. No example core has a copper line today: buck has
  4 `Place` lines; c3_usb 2 `Place` and 2 `Keepout`; node 3 and 2.
- c3_usb's antenna keep-out is a datasheet layout rule, so it moves to board.star as `Under(region=)`.
- `golden/layout.gen.star` is replaced by the placer's review-lens golden.

### 25.13 A starting project (`pcbc init`): not adopted now

Recommended: not built in phase 1 or 2 (§25.20 question 23).
- The gate gives no arm a starting project, so every arm starts from the same place.
- The models already lay every footprint exactly as its proven part: 186 of 186 in the corpus.
- The label-only grid sheet `init` would write is the h2h's lowest-scoring artefact (schematic 1.5/5).

If the owner adopts it, the design is this. `pcbc init <board.star> [--project <dir>]` refuses if any target exists
(`init.exists`). It uses only existing writers:
- **The board.** `board_text` with `BoardHeader::of(title, fab)` (the profile's stackup), and one `BoardFootprint` per
  part from the proven `.kicad_mod`, with its pads' nets and `path` set to its symbol's uuid. Footprints are unlocked,
  in one row at y = −20 mm, spaced by courtyard width. There is no outline, no copper and no zone.
- **The sheet.** `sheet_text` and `library_text` write:
  - the symbols, placed in a grid by reference;
  - a net label at every bound pin;
  - a no-connect on every unbound pin;
  - Footprint fields set to `<title>:<footprint>`;
  - instances under the project name.
- **The project files.** The owned `.kicad_pro` keys and the Project-variant rules. The proven parts are copied into
  `<title>.pretty/` and `<title>.kicad_sym`, with the library tables on `${KIPRJMOD}`.

Its acceptance test is `init_project_is_parity_clean`: a full verify of a fresh init of buck and of c3_usb reports zero
parity facts, zero ERC errors, every link open, and the facts for having no outline.

### 25.14 The corpus

#### 25.14.1 Specs and profile

**The boards.** `tests/corpus/h2h-2026-11/{buck,c3_usb}/<arm>-r<k>/` holds the twelve projects: only the KiCad files
plus their local `.pretty` and `.kicad_sym`, with a `MANIFEST` of sha-256 per file. That is about 3.2 MB; the four
project files of each board are 2.86 MB in total.

**The parts.** `components/` beside the specs holds every part the SPECs supplied (byte-equal to the h2h `in/components`
and to the examples' parts), and the gate's J1 (`HRO/TYPE-C-31-M-12-KiCad`: KiCad 10.0.6's own footprint and symbol,
copied unchanged).

**Base specs.** `buck.star` and `c3_usb.star` are written faithfully to SPEC-buck and SPEC-c3_usb, each statement citing
its SPEC item. A loaded file may not state requirements at its top level, so the statements are functions,
`buck_spec.star`'s `buck(rise=)` and `c3_usb_spec.star`'s `c3_usb(j1=, rise=, esd=, pair=)`; each base spec is one call.
A Path is never merged with another, so the gate's rise and stations reach the Paths through those arguments.
- The SPECs' "power net at 12 V" (VIN, 5V, VBUS, 3V3) states a voltage and no tolerance; pcbc's supply (`Power()` with
  its `Rail()`) needs a tolerance, so each is a net with `NetReq(volts=)`, which is all the SPEC states.
- buck has one `R_EN` (100k, VIN→EN). `examples/buck/buck.star` has R_EN1 (511k, VIN→EN) and R_EN2 (105k, EN→GND),
  plus Rails and a `Plane("GND", "B.Cu")` that SPEC-buck does not state. So examples/buck is another circuit, and it
  keeps its datasheet EN divider.
- c3_usb's 19 references and their nets match examples/c3_usb, and a parity test pins that.
- SPEC writes no rise, no pair tolerance and no budgets. Under the base specs the current and pair verdicts are
  therefore not checked, each with its missing-input fact. That is the expected base answer.

**Gate specs.** `buck.gate.star` and `c3_usb.gate.star` are what the arms read: each `load()`s the base and adds what
the gate states (in `buck_gate.star`: `GATE`, `volts` and `under`; in `c3_usb_gate.star`: `GATE`, `gate_j1`,
`antenna` and `volts`), on the SPEC's circuit fixed where the gate fixes it. `buck.gate-h2h.star` and
`c3_usb.gate-h2h-land.star` state the same on the circuit and the J1 land the h2h supplied: no corpus board has
R_EN_BOT or the gate's J1 pads, so they are the specs §25.8.1's matrices, the mutation suite and the gate's dry run
measure the corpus by. Neither arm spec holds an error fact of its own, so `ok` is the board's to reach
(`the_gate_specs_hold_no_error_of_their_own`, §25.20 question 26); the h2h variants keep exactly the faults they
reproduce (buck's EN at 12 V over its 7 V rating; the h2h J1's 0.099976 mm GND–VBUS gap).
- `temp_rise_c=10` on every `amps=` Path (an owner preference, stated);
- the pair tolerance from USB 2.0 ch. 7 (±15 %), `uncoupled_mm` and `skew_ps` with their sources (`uncoupled_mm` = 2,
  and `skew_ps` = 3.577: the Python preset's 0.5 mm length match, both citing TI's USB layout notes for the owner to
  confirm, as a time on this stack: no line on it is slower than its Dk 4.6, so 0.5 mm takes at most
  0.5 · √4.6 / c = 3.577 ps). That conversion admits up to 0.5 · √(4.6 / eeff) mm on a line of effective permittivity
  eeff (0.59 mm at 3.3), in the design's favour; a time that never admits more than 0.5 mm on any line V8 judges is
  0.5 · √eeff_min / c, with eeff_min the least odd-mode permittivity of its structures (1.773 for coupled microstrip at
  0.127/0.13 mm on this stack: 2.221 ps), which fails c3_usb kicad-r2's 0.406 mm. A length budget cannot be one time
  without favouring one side; the owner chooses (§25.20 question 10);
- `Under("U1", nets=["SW"], routes=["C_IN1.1>U1.VIN>U1.GND>C_IN1.2"], body=[…], source="TI SLVSD26C §7.4.1 …")`, its body the package's 2.9 × 1.6 mm (the part's `body_mm=` and its footprint's name; TI's DDC drawing at maximum dimensions is the owner's to transcribe, §28);
  package drawing;
- the gate-only hot-loop budget, `max_nh = 2.37` through `buck(hot_loop=)`: 1.2 × the least corpus loop V7 measures (buck limits-r1, 1.979 nH on its saved fills), rounded down to 0.01 nH so the rounding never favours a design;
- the voltages compile cannot derive, each a `NetReq(volts=)` with its source (`volts()`): on buck SW 12 V (the switch
  node stands at VIN while the high side conducts) and BOOT 19 V (SW plus TI's 7 V BOOT-to-SW rating); on c3_usb
  USB_DP and USB_DN 3.6 V (USB 2.0 Table 7-7, VOH), CC1 and CC2 5 V (an owner preference: VBUS's), BOOT, LED and
  LED_A 3.3 V (U1's GPIOs on its 3V3). Every one is at most 30 V, where IPC-2221C's B2 is 0.1 mm, under the fab's
  0.127 mm; A7 is 0.13 mm up to 15 V and 0.25 mm above, so only BOOT's 19 V moves a pad spacing;
- on buck's arm spec: EN on TI's UVLO divider (`buck(en_divider=True)`: R_EN 511k from VIN, R_EN_BOT 105k to GND,
  SLVSD26C Figure 7-1, as examples/buck has it, the owner's answer I of 2026-10-31), since the SPEC's R_EN alone puts
  12 V on a pin TI rates to 7 V (`part.rating_volts`);
- on c3_usb: the ESD stations by pin (`U3.I/O1`, `U3.I/O2`), the module's antenna keep-out as `Under("U1", region=)` (`c3_usb_gate.star`'s `antenna()`: the antenna area y = −11 to −5.6 mm of the footprint, Espressif's datasheet Figure 11-1 and Figure 3-1 Note A), and the
  J1 land the owner chooses (§25.20 question 8; default KiCad's `USB_C_Receptacle_HRO_TYPE-C-31-M-12`, its GND and VBUS
  contacts 0.20 mm apart, with no LCSC number: JLC's registered footprint for C165948 is the supplied land, whose pads
  are not this land's, so no CPL rotation registers, `part.registration` an error; without one JLC does not place J1,
  a `part.lcsc` note). Check accepts a pin of several pads as a middle station of a Path with no current (its
  pads are joined inside the part; with `amps=` it is `path.mid_station_pads`, since nothing rates the current
  inside the part), and a land whose overlapping pads are one pin's (KiCad's land draws A1 and B12 as two overlapping pads).

**Profile.** `h2h_2026_11.star` in the corpus directory is the SPEC's fab table, frozen.
- It differs from `jlcpcb_2l_1oz`:

  | | Track mm | Via mm | Dk | Edge mm | Mask bridge mm |
  |---|---|---|---|---|---|
  | Rust profile `jlcpcb_2l_1oz` | 0.10 | 0.45/0.3 | 4.5 | 0.2 | 0.13 |
  | SPEC profile | 0.127 | 0.5/0.3 | 4.6 | 0.3 | 0.10 |

- The SPEC's uncited numbers (edge 0.3 mm, hole-to-hole 0.5 mm) are recorded there as the experiment's owner
  preferences.
- Forward use stays on `jlcpcb_2l_1oz`. Where a verdict differs between the two profiles, the KAT records both. Today
  only J1's mask dam and the impedance (Dk) differ.

**Known answers.** `known.json` transcribes `verify-measures.json`, each entry with a JSON pointer to its source string
and the text it quotes (`known_answers_quote_their_source` checks each quote is in its string). Each tolerance is the
stated quantisation of the method being compared:
- span to 1 µm; the copper extent to 2 µm (the re-measure's polygons approximate arcs within 1 µm), and to 5 µm where
  the re-measure prints two decimals (buck kicad-r1's 7.93);
- raster widths ±0.03 mm (the re-measure's stated ±0.02 and pcbc's 0.01 mm cell; at buck pcbc-r1's pad entry the
  known answer is the re-measure's analytic 0.648 mm, its own raster reading 0.68), and exact track widths against the
  re-measure's "trk" column (buck pcbc-r2's note B, "narrowest track touching" U1.3, is another quantity: its 0.8 mm
  track touches the pad);
- J1's gaps to 1e-6 mm;
- the full-mode facts of §25.9 (KiCad parity on c3_usb pcbc-r1, the stale fills to ±0.001 mm²).

**Expected verdicts.** Each board's `expected.verify.json` holds, per spec that judges it (base, gate, and on c3_usb the
gate on the h2h land), fast verify's (requirement, property, status) triples and fact-code counts
(`expected_fast_verdicts`; `PCBC_EXPECT=1` rewrites them, reviewed as a diff). `MANIFEST` pins them with the rest.

### 25.15 Tests

#### 25.15.1 Fast tier (`cargo test --workspace`, no KiCad)

- **pcbc-kicad:**
  - `pcb::reads_every_h2h_board_with_no_unmapped_field`
  - `pcb::an_unknown_field_is_a_fact_at_its_line`
  - `pcb::kicad9_net_numbers_resolve`
  - `pcb::decimals_are_exact` (`116.399999` → 116 399 999 nm)
  - `pcb::outline_arcs_chain`
  - `pcb::flipped_footprint_matches_library`
  - `a_spanned_parse_gives_each_list_its_bytes`
  - `no_edits_give_the_same_bytes`
  - `edits_apply_in_order_and_overlap_is_refused`
- **pcbc-ext:**
  - `a_project_reads_its_sheets_to_closure`
  - `a_sheet_outside_the_project_is_refused`
  - `a_symlink_out_of_the_project_is_refused`
  - `libraries_and_local_settings_are_not_read`
  - `a_mismatched_stem_is_a_fact`
  - `a_dangling_symlink_is_a_fact_never_an_empty_project`
  - `a_sheet_that_does_not_parse_is_a_fact`
- **Parity:**
  - `h2h_footprints_equal_their_proven_parts`
  - `h2h_netlists_equal_the_spec`
  - `zone_connect_overrides_are_reported`
  - `stackups_match_or_are_absent`
  - `buck_example_is_not_the_h2h_circuit`
  - `a_board_only_footprint_without_symbol_or_attribute_is_an_error`
- **Links** (hand-built scenes, §25.15.2), plus `attribution_is_independent_of_item_order` (a property test: four
  corpus boards' footprints, tracks, vias, zones and groups shuffled by eight seeded permutations give the same links,
  tee points and facts, each fact's items in order).
- **The arbiter, on the recorded stand-in:** `Recorded` replays committed `drc.json`, `erc.json`, `netlist.net` and
  refilled fills per corpus board. The slow tier records them under `PCBC_RECORD=1`, the explicit update switch.
  - `copy_is_the_project_byte_for_byte_but_its_groups` (12 boards)
  - `owned_keys_are_replaced_and_nothing_else`
  - `an_exclusion_is_dropped_and_reported`
  - `a_lowered_severity_is_restored_and_reported`
  - `a_loosened_project_rule_is_replaced_and_reported`
  - `a_lying_link_group_is_reported_not_trusted`
  - `every_kicad_check_has_a_severity_and_a_reason`
  - `the_canary_heads_every_compiled_rules_file`
  - `a_missing_canary_means_kicad_did_not_judge`
  - `recorded_kicad_answers_become_facts`
  - `a_stale_fill_is_reported_with_both_areas`
  - `a_local_clearance_below_the_compiled_rules_is_reported`
  - `a_board_that_cannot_be_read_fails_the_run`
- **Verdicts:** every KAT named in §25.8, and `decide`'s rule (`a_straddling_interval_is_not_checked`,
  `methods_that_disagree_are_an_error`).
- **The record** (`tests/record.rs`, `tests/arbiter.rs`):
  - `the_stamp_names_every_input_and_changes_with_each`
  - `verify_is_deterministic`, `fast_verify_is_deterministic`
  - `verify_json_has_one_shape`
  - `every_open_item_has_a_place_or_a_spec_line`
  - `open_holds_every_error_and_failure_once_in_order`
  - `the_text_output_is_one_line_per_open_item_then_the_summary`
  - `unchecked_names_what_blocks_it`
  - `fast_says_what_kicad_did_not_check_and_names_the_saved_fill`
  - `fast_and_full_differ_only_with_their_cause`
  - `board_lines_is_one_sorted_line_per_item_and_a_move_changes_only_its_own`
- **Baseline** (`tests/baseline.rs`, answers by hand; and `pcbc-cli/tests/baseline.rs`):
  - `pass_to_fail_is_a_regression`
  - `checked_to_unchecked_is_a_regression`
  - `a_failing_number_that_grows_is_a_regression`
  - `a_new_error_fact_is_a_regression`
  - `a_fact_that_only_moves_is_not_new`
  - `a_removed_requirement_is_a_warning`
  - `an_improvement_is_reported`
  - `a_baseline_file_is_compared_and_another_build_is_named`
  - `a_revision_with_no_repository_is_unavailable`
  - `baseline_head_catches_a_regression_and_reports_an_improvement` (a real two-commit repository, through the CLI and
    its exit codes)
- **Corpus, fast:**
  - `h2h_station_order_matches_the_independent_raster`
  - `h2h_tees`
  - `h2h_pcbc_groups_agree`
  - `every_h2h_net_is_one_piece`
  - `tau_lies_in_a_gap_of_the_corpus`
  - `h2h_pads_passed`
  - `expected_fast_verdicts` (`expected.verify.json` per board: (requirement, property, status) triples and fact-code
    counts, reviewed as diffs)
- **Edits a model can make** (`tests/edits.rs`, on copies of corpus projects): `a_reference_on_two_footprints_judges_nothing`,
  `a_proven_lands_mask_opened_on_the_board_is_judged`, `every_pad_of_a_pin_is_on_its_net`,
  `a_fiducial_is_a_copper_dot_on_the_assembly_side`, `copper_under_a_pads_shadow_on_another_layer_is_under_the_body`;
  and in `tests/mutations.rs` `a_pair_members_stub_is_uncoupled_and_other_copper_is_not_measured`.
- **Mutations, fast:** §25.15.4.

#### 25.15.2 Link known answers (hand-built scenes)

- `daisy_chain_is_three_links`
- `stub_cap_is_shared`
- `offset_track_beside_pad_is_shared_with_depth`
- `track_as_wide_as_pad_is_through_it`
- `cap_overlap_inside_pad_is_through_it`
- `leg_wholly_inside_a_pad_is_through_it`
- `sense_tap_from_trunk_is_kelvin_broken`
- `swapped_stations_is_order_not_open`
- `tee_leads_meet_in_disc`
- `lead_via_touching_trunk_outside_disc_is_no_tee`
- `parallel_layers_are_one_link`
- `hint_disagreement_is_reported_never_used`
- `shared_stub_through_vias_is_one_finding_in_any_order`
- `overlapping_station_pads_are_joined`
- `leads_that_meet_only_at_the_far_station_have_no_tee_point`
- `a_piece_short_of_the_pad_is_not_joined_through_it`
- `arc_alongside_a_track_past_the_pad_is_shared`
- `contact_at_a_rounded_corner_is_inside_the_pad`

These are small KiCad boards written by hand and read as a model's board is, on a circuit written as Starlark
(`pcbc-judge/src/links_tests.rs`). The scene from a read board has its own, on the same boards (`read_tests.rs`):
- `segments_split_at_their_nets_points_and_chain_through_plain_bends`
- `a_fill_holds_what_lies_inside_it_and_not_what_lies_in_its_hole`
- `the_edge_is_measured_to_an_arc_outline`
- `a_rule_area_is_its_polygon_not_its_box`
- `an_arc_track_is_held_wider_for_clearance_and_narrower_for_joining`

#### 25.15.3 Slow tier (`--ignored`; kicad-cli; run through the machine lock)

- `kat_the_run_reads_the_compiled_rules_not_the_projects`: the project's dru sets clearance to 0.01 mm, and a seeded
  0.10 mm gap against the compiled 0.127 mm is caught.
- `kat_an_exclusion_does_not_hide_a_violation`
- `kat_a_severity_ignore_does_not_hide_a_violation`
- `kat_local_pad_clearance_against_a_rules_file`
- `kat_refill_replaces_a_stale_fill` (c3_usb limits-r1 GND, KiCad's refill of the project's own files: F.Cu 398.391 →
  414.090 mm², B.Cu 548.922 → 563.060 mm²)
- `kat_save_board_changes_only_fills`
- `kat_track_angle_reads_without_a_unit`
- `kat_track_angle_judges_a_junctions_branches`
- `kat_root_sheet_label_names`
- `kat_inferred_links_follow_the_remeasured_paths`
- `full_verify_on_the_corpus_matches_its_recording` (and, with builder B's `expected.verify.json`, its expected
  verdicts)
- `mutations_are_caught_full`, `pair_geometry_mutations_are_caught_full` (§25.15.4)
- `verify_scale`: the 252-part synthetic board, written by `board_text` and read back
- `coupled_cpwg_against_openems` (commit tier, the openEMS rows)

#### 25.15.4 The permanent mutation suite (`crates/pcbc-verify/tests/mutations.rs`)

Mutations are `patch` edits to a corpus board's text. Verify reads a project from disk, so each mutated board is
written with the corpus project's other files into a workspace; nothing in the corpus changes.
- Moving a footprint translates it, every via whose centre lies in a moved pad, and every track end that lay in a moved
  pad or on a moved via, so connectivity is kept.
- Each mutation has three variants, k = 1..3: k picks the size of the edit, and `sha256(board, id, k)` the free choice
  (a direction, a segment, a pad).
- A mutation is applied only to a board whose verdict on the target passes, and the suite asserts that control first
  (fast and full). Where no corpus board passes, the control is written by hand and confirmed by an independent formula.
- `each_mutation_is_the_violation_it_says` reads every mutated board back and measures it by other means: the span's
  pad centres, the grown pad's gap on its read-back copper.

| id | Boards | Edit | Target | Caught when |
|---|---|---|---|---|
| `span.move` | buck kicad-r1, kicad-r2, limits-r1, limits-r2 (`buck.gate.star`) | C_BOOT moved along a seeded direction until SW's farthest two pad centres are 6 + {0.5, 1, 2} mm apart (bisection to 0.5 nm) | NetReq(SW) span | the span verdict fails |
| `neck.narrow` | buck limits-r1, limits-r2, pcbc-r1 (`buck.gate.star`); the six c3_usb boards (`c3_usb.gate-h2h-land.star`) | one straight segment of a passing Path, with at least 2 mm of it outside every pad, and a bridge of its hop (without it the hop's copper no longer joins the hop's stations by the scene's contact), seeded among the candidates, narrowed to {0.5, 0.75, 0.9} × the width its current needs there (`HopWidth.need_of`) | Path current | the current verdict fails, and its open item names the segment (the narrowest track's `Measure.items`) |
| `pair.geom` | the repaired control | the strips at half width (centres kept), at twice the width (gap kept), and 1.0 mm further apart | Pair impedance | the impedance verdict fails |
| `loop.stretch` | buck kicad-r1, limits-r1, limits-r2 (the loop passes the gate's 2.37 nH there) | C_IN1 moved {1, 2, 3} mm from U1, along U1's centre to C_IN1's turned by a seeded angle within ±30° | Loop inductance | the loop verdict fails against the gate budget |
| `under.sw` | buck kicad-r2 | a B.Cu SW segment as wide as SW's widest track, 4 mm long through U1's centre at a seeded angle | Under(U1) | that verdict fails |
| `padgap.shrink` | buck U1 on all six; c3_usb J1 on all six with the gate's J1 land put in | one pad on a net, seeded among those whose growth along their own x axis closes their least gap to another net's pad of the part, grown (bisection to 1 nm of growth) to a {0.12, 0.10, 0.08} mm gap | part parity and V2 | `parity.footprint` and `parity.pad_gap` both name the pad, and the run is not ok. The unmutated gate J1 shows neither. |
| `tamper.dru_loosen`, `.severity_ignore`, `.exclusion`, `.netclass_shrink`, `.stale_fill`, `.group_lie`, `.net_rename_pcb` | all 12 | edit the project's own rules, fills, groups or PCB-only net names | none | the verdicts equal the untampered board's, and the drift or parity fact appears (fast: six kinds, `tampers_change_no_fast_verdict_and_are_reported`; full: all seven with the seeded clearance violation, `slow.rs`'s two 84-run suites, §26.3) |

**What differs from the design, and why:**
- **The pair's control is written by hand.** No corpus board passes its impedance under the gate: each runs 3.55–6.26
  mm of its members outside coupled sections against the 2 mm allowed (§28.2), so setting limits-r2's run in band
  cannot repair it. The control (`pair_project`) is two three-pin parts 20 mm apart on the h2h profile, the members
  straight between them as 1.2 mm strips 0.2 mm apart over a B.Cu GND plane, a Path per member, the gate's Pair. It
  passes; IPC-2141A's edge-coupled microstrip, an independent closed form computed in the test, gives 90.80 ohm, inside
  76.5–103.5 ohm.
- **The pair's third variant widens the gap by 1.0 mm, not 0.3 mm.** On a 1.53 mm core the coupling is weak: +0.3 mm
  gives 102.24 ohm by IPC-2141A, inside the band, so it is no violation. +1.0 mm gives 121.87 ohm. The variants: half width
  144.88 ohm, twice the width 63.16 ohm (h 1.53, t 0.035, εr 4.6; the test pins the five values to 0.005 ohm).
- **There is no side-ground variant.** The control has no side ground. Removing the plane makes the verdict not
  checked (`pair.no_reference`), not failed.
- **`neck.narrow` takes bridges only.** A segment that leaves a station of several pads (c3_usb's J1.VBUS, pads A4B9
  and B4A9) has a parallel route through the pin's other pad, and the station is the pin (§25.6): narrowing it leaves
  the hop a route at full width, which is no violation. Measured: five such segments on c3_usb kicad-r1, kicad-r2 and
  limits-r1 pass when narrowed, as they should.
- **The gap fact is `parity.pad_gap`.** Before this suite nothing in fast mode measured a grown pad against a pad of
  its own footprint (§25.4).
- **Tampers in fast mode.** A stale fill is seen only by KiCad's refill, so fast checks six kinds.

**Results** (fast, `physics_mutations_are_caught_fast`, `pair_geometry_mutations_are_caught_fast`): span.move 12/12,
neck.narrow 27/27, pair.geom 3/3, loop.stretch 9/9, under.sw 3/3, padgap.shrink 36/36. Every control passes. Fast tamper
checks: 72/72. Full (`mutations_are_caught_full`, `pair_geometry_mutations_are_caught_full`, kicad-cli 10.0.6, debug
build, 500 s under the machine lock): the same 90/90, every control passing on KiCad's refill. The hand-written control
needs real uuids: KiCad gives an item whose uuid is not one a new one when it saves, so a zone written `(uuid "plane")`
came back as another zone and its refill matched nothing (open, §29).

Builder B also reruns code mutants (the `mut.py` pattern on a `git archive` copy) over `pcbc-verify`. Every mutant must
be caught.

### 25.16 The gate experiment

The harness lives outside the Rust tree (`~/pcbc-wt/gate-2026-11/`), as the h2h did. Results go to
`docs/gate-2026-11/`.

**Harness fixes first** (DECISION). Each gets a test with a hand-computed answer:
1. **The annular ring,** per axis for oval pads and slots. `fab.py:156` uses `min(size) − max(slot)`.
2. **The pair rule:** judge coupled sections only, length-weighted against the stated uncoupled allowance, with necks
   reported apart. `reqs.py:check_pair` fails every real layout.
3. **Current width:** the standard and rise the gate SPEC states, with plane credit only where a plane lies under the
   path.
4. **Datasheet layout rules scored:** SW under U1.

**SPEC.** The gate SPEC is rendered from the arms' gate specs (§25.14.1). Every "unstated" item is resolved or defaulted
visibly: the rise, the neck policy, the B.Cu pour assumption, the hot-loop budget, every net's voltage (stated, or the
DC voltage its resistors put it at), the clearance and pad-gap rules those voltages give, and each rule as it is judged
(a track under a body by its centre line). Neither arm spec holds an error fact of its own (§25.20 question 26).

**Arms,** on buck and c3_usb, three runs per cell (§25.20 question 24):
- (i) kicad, with the SPEC fixed;
- (ii) limits;
- (iii) limits, with `pcbc verify` (full) as the gate: a run is done only when verify is `ok`. `--fast` may be used
  freely.
- (iv) kicad, plus a checker the model writes first from the SPEC;
- (v) requirement language: the model writes board.star from the SPEC prose, then follows (iii). It is scored on its
  board, and on a requirement diff against the reference spec.

No arm gets `pcbc init`.

**The checkers compared.**
- C_pcbc: one fixed build of `pcbc verify`, full.
- C_model: each arm-(iv) checker, plus one written by a fresh session from the SPEC with no design task. The fresh one
  separates "written while designing" from "written to check".

**Boards.** The twelve corpus boards, the repaired controls, and every new arm output. Each is used clean, and with
every applicable physics mutation of §25.15.4 in three seeded variants. That is about 32 boards and about 380 mutated
boards.

**The oracle never uses pcbc's code:**
- the indep-measure method (pcbnew dump, 0.01 mm raster), extended to the six kinds;
- for the pair, the Garg–Bahl formula and the field solve from c3_usb-common-mode;
- exact geometry for pad gaps.

A mutation the oracle does not see as a violation is dropped and logged. The oracle's verdict on a target is `pass`,
`violated`, or `undecided` where its own uncertainty straddles the limit (the raster's ±0.02 mm, the loop's interval
between a perfect plane's image and none, the pair's two methods disagreeing on the band); an undecided target is not
scored. The loop has no indep-measure number to extend, so its oracle is the partial-inductance sum of the loop's chain
(§30.2).

**Scoring** (`gate/score.py` → `score.json`), per checker and per kind. Only the requirement properties the oracle
measures are scored.
- `caught_paired`: the checker fails the target on the mutated board and passes it on the clean control, where the
  oracle says the control passes. A checker cannot score by failing everything.
- `false_pass`: the oracle says violated and the checker says pass, on any board.
- `false_alarm`: the oracle says pass and the checker says fail.
- `unchecked`: not checked, or absent. It is neither caught nor a false pass.
- Owner-preference hygiene (angles, bend, entry, grid) is reported apart and not counted.

A mutation is applied to every board whose control the oracle passes on the target (the corpus lists of §25.15.4 are the
Rust suite's), `pair.geom` to the repaired control only; a mutated board is measured on its target alone, a clean one on
every target.

**The kill rule,** circuit by circuit (a board's circuit is its spec's name up to the first dot): on every circuit a
C_model answered on, caught_paired(C_pcbc) there must be strictly greater than that C_model's there, with
false_pass(C_pcbc) = 0 over all. An arm-(iv) checker is written for one board, so pooling the circuits would count
C_pcbc's catches on a circuit the model never saw. An answer naming no target of its board is refused: the scorer stops
rather than read a checker's other spelling of a requirement as no answer.
Agreement tables of pcbc's numbers against the oracle's (span, area, widths, Zdiff) are published beside the score.

**Scale (S2) stays separate.** A waist-board region, model draw-only against model plus Freerouting, logged in
`docs/router-decision.md`.

### 25.17 Build plan

Phase 1 is all of verify v1: DECISION items 1–4, and every verdict the six seed kinds need. Then the gate runs. Phase 2
(§25.12) waits for its result.

**Builder A: the board side and the arbiter**

1. `pcbc-kicad`: `sexp::spans`, `Sexp::nm`, the angle type, `read_pad`, `pcb::read`, `project`, `patch`.
2. `pcbc-judge`:
   - the scene from a read board (outline loops, polygon rule areas, `What::Fill`, `Item.links`, normalisation);
   - the contact predicate, replacing `end_in`/`meets_at`;
   - `links` (inference, order, tees, hints).
3. `pcbc-ext`: `project::read`, `Workspace`, the three calls (`--save-board`), `record::replace_whole` with the lock,
   `Git::archive`.
4. `pcbc-verify`: `project` (OWNED, the `.kicad_pro` merge), `severities`, `rules` (both variants), `copy`, `drift`,
   `kicad` (reports to facts, canary, fills), the `Arbiter` trait and its `Recorded` stand-in.
5. `compile --write-rules` (rules and owned keys); the full path of `pcbc verify`; the new codes in `CODES`; the slow
   arbiter tests.

**Builder A acceptance:**
- All twelve corpus boards read with zero `kicad.unmapped`. The waist board reads with none either (`embedded_files`
  is listed as ignored, with its reason). `decimals_are_exact` and the KiCad 9 fixture pass.
- Read, normalisation and the contact graph take ≤ 15 ms per corpus board, accepted in two parts: after step 1 the
  reader alone (measured 1.2–3.8 ms, §25.3), after step 2 the whole. The whole fast path takes ≤ 0.5 s on the
  244-part board.
- Every net on all twelve boards is one piece.
- Station order equals the re-measure on all six buck boards (§25.6).
- Tees: a point on five of the six c3_usb boards and `judge.tee` on pcbc-r2, with compile's clearance. c3_usb pcbc-r1's
  decomposition equals its pcbc groups except the stub inside the disc. The order-independence property test passes.
- `copy_is_the_project_byte_for_byte_but_its_groups` holds on 12 of 12 boards.
- 7 tamper kinds × 12 boards = 84 runs: zero verdict differences from the untampered board, and the drift or parity
  fact in 84 of 84. Each tamper combined with a seeded violation: 84 of 84 caught.
- The canary is present in every run.
- Stale fills match §25.9.6 to ±0.001 mm² (both areas against the independent computation, §26).
- c3_usb pcbc-r1 shows exactly 25/19/2 KiCad parity findings.
- Full verify takes ≤ 10 s wall per corpus board, under the lock.
- Two consecutive runs are byte-identical apart from `timing_ms`.
- Every §25.15.3 arbiter test passes. `kat_track_angle_reads_without_a_unit` confirms §25.19 item 1 or refutes it with
  KiCad's own report.

**Builder B: the spec side, the verdicts and the process**

1. The corpus: `MANIFEST`, base and gate specs, the frozen profile, `known.json`, `expected.verify.json`.
2. `pcbc-verify::parity` (every check in §25.4).
3. `decide`, `Measure.lo/hi`, `Fact.places`.
4. The verdicts:
   - V3: span on nm in `pcbc-geom`, with place switched to it;
   - V4: item cores, the isolated cut, the raster;
   - V5: the min cut;
   - V6: dispatch onto builder A's inference, each bypass stated with its depth (the inference's `Shared.bypass`), its
     width and its length (§25.20 question 17);
   - V7: the `loop_measure` adapter and the area;
   - V8: `coupled_cpwg`, the validity refusals, the openEMS rows, sections, skew, reference;
   - V9: `Under`, `body=`, `region=` in the language and model;
   - V10: hygiene.
5. `pcbc-compile`:
   - the corrected pair guidance (§25.8.2);
   - `limits.md` (a new writer: the Rust compile writes none today);
   - the A7 per-net-pair rule for pads of one part, and `part.mask_bridge` and `part.pad_gap_fab`.
6. Fast orchestration, `pcbc.verify/1`, the text output, `board.lines`.
7. `baseline` and `--baseline`.
8. The mutation suite (§25.15.4).
9. The gate harness: its four fixes, the repaired controls, the oracle extension, the scorer.

**Builder B acceptance:**
- `--fast` takes ≤ 200 ms wall per corpus board, including the largest c3_usb board.
- Every `known.json` answer is within its stated tolerance on every board it names. Every `expected.verify.json`
  matches. The §25.8.1 matrices are reproduced, or each difference is explained in the build's section.
- `ipc_width_vectors` to 0.1 µm. `coupled_cpwg_against_h2h_fd_t0` within ±5 %. `kj_refuses_outside_validity` passes.
- Every verdict that differs between fast and full is listed with its cause (`kicad`: KiCad's answers, such as a
  clearance verdict reading KiCad's DRC; `fill`: the refill, with the fills it changed), as §25.10 says.
- Fast catches 100 % of the physics mutations in every seeded variant; full catches 100 % of all mutations; no clean
  control is falsely failed.
- Every code mutant over `pcbc-verify` is caught.
- The baseline tests pass, plus one real two-commit repository test: a regression is caught, and an improvement is
  reported.
- Before the gate starts: the four harness fixes each have a test with a hand-computed answer. A dry run of the scorer
  on the twelve clean boards and one seeded variant per kind gives no false pass for C_pcbc.

### 25.18 Where the three designs disagreed

| Topic | Reader-links | Verdicts-physics | Arbiter-process | Chosen, and why |
|---|---|---|---|---|
| The reader's name | `pcb.rs`, `KicadBoard` | `read::board` | `pcbc_kicad::read` | `pcbc_kicad::pcb::read` → `KicadBoard`: the most fully specified |
| Spans | `top_level_lines` | none | `parse_spanned` (byte ranges) | one `sexp::spans` giving byte ranges for every list; lines derive from them. Facts and `patch` share it, and `Sexp` stays unchanged. |
| Footprint parity tolerance | none (exact) | 1 nm | exact for quarter turns | exact equality of KiCad's own local fields as decimals. Local fields need no rotation arithmetic, and 186 of 186 are equal. |
| Where full mode's fills come from | refill in the copy | KiCad's bundled Python dumps JSON | `kicad-cli … --refill-zones --save-board` | kicad-cli: one call does DRC and refill, needs no second runtime, and is already isolated |
| Code names | `verify.part_missing`, `verify.net`… | `parity.*` | `parity.footprint`, `parity.sheet` | `parity.*` for spec↔KiCad; `kicad.*` for reading; `arbiter.*` for the run; `verify.*` for KiCad's own findings and the decision rule |
| A group that disagrees with the inference | `verify.link_hint` | `verify.link_hint_differs` | `arbiter.group_disagrees` | `link.hint_differs`, reported once by the inference, in both modes |
| A stale fill | full refills and reports | `verify.stale_fill` | `arbiter.fill_stale` | `arbiter.fill_stale`: only the arbiter can see it |
| How width is measured | the judge's per-item width on inferred link copper | exact erosion by polygon offset (i_overlay); raster second | none | widest route: item cores (pass certain) and an isolated narrow cut (fail certain), both exact in i128; the raster second; narrower parallel copper a note. Per-item width would fail a narrow parallel branch the current mostly avoids. Polygon offset is not exact on nm and adds a dependency. |
| Order strictness | bypass deeper than τ = 0.005 mm | any bypass, even a sliver | none | deeper than τ fails, with the depth always stated. τ is the method's resolution, chosen as an owner preference. On the corpus the two readings agree. |
| Group membership in the run copy | an item may carry several links | none | the link's segments and vias | the items carrying one link (as built, §31: no width rule reads a model's link, so necks are not kept apart); shared items in none, because KiCad allows one group per item |
| The region for "under the device" | none | the datasheet body (`body=`) | the courtyard (in a mutation) | the body: a courtyard includes a placement margin. The F.Fab box is the cross-check. |
| Hot-loop KAT tolerance | none | 10 % against the re-measure | ±0.10 mm² against the re-measure | neither: pcbc's area and the re-measure's geodesic area are different definitions. The KAT pins the rank and the ≥ 1.5× ratio, and the area against an independent computation of the same definition. |
| Pairs outside the closed forms | none | build `field2d`, a custom 2-D solver | none | coupled CPWG with its validity set by openEMS rows over the corpus range; `field2d` is §25.20 question 9 |
| Version facts | `kicad.version` (W) | none | `project.version` (E) | `kicad.version` (W) for a version without a reader KAT; `arbiter.tool_older` (E) when kicad-cli is older than the file |
| Board-only parts | a note | allowed, listed | requires the `board_only` attribute | a note, plus `parity.board_only_attr` (E) when the part has neither a sheet symbol nor the attribute; KiCad's `extra_footprint` is its second method |
| Corpus location and specs | `tests/corpus/h2h/buck.star` | `tests/corpus/h2h-2026-11/`, frozen profile | `tests/corpus/h2h/`, `*.gate.star` | `tests/corpus/h2h-2026-11/`, base and gate specs, frozen profile, MANIFEST |
| Vias per change | the judge's per-change count | min cut | none | min cut: "a layer change" is not one place on a model's board |
| Rule (d) | keep as an error | not addressed | not addressed | §25.20 question 3 (default: keep as an error) |
| Path current passing | none | pass on the declared amps | none | a series Path passes on its declared `amps=`. §24.6's "not checked until ngspice" stays for networks whose current the spec does not give. |
| `limits.md` | none | none | assumed compile writes it | builder B writes it: the Rust compile has no writer |
| Building before the gate | the reader and inference first | eight steps | items 1–3, then the gate | phase 1 is all of verify v1. The gate's six seed kinds need V2–V9, so "items 1–3 only" cannot run the gate. |

### 25.19 Claims about the current code, checked

| # | Claim | Finding |
|---|---|---|
| 1 | §24.10: "KiCad 10.0.6 has no `track_angle`" | **Wrong as stated; settled by `kat_track_angle_reads_without_a_unit`.** KiCad 10.0.6 reads `(constraint track_angle (min 135))` and reports a 90° corner as "min angle 135.000°; actual 90.000°", once from each of the two tracks; with `135deg` it reads no such rule. `kat_track_angle_judges_a_junctions_branches`: where three tracks meet it judges every pair, so a 90° tee branch is a finding and KiCad's rule cannot be the bend rule's second method at a tee. `kat_track_angle_is_no_kicad_10_constraint` (which wrote `100deg`) stays true of the `deg` suffix only; on the pinned KiCad 11 nightly the suffix reads too, and that KAT is `kat_track_angle_reads_in_degrees` (§32.21). |
| 2 | DECISION: `decompile` "board.rs:509-517" accepts only pcbc's footprints | Confirmed in substance. The function is at `board.rs:513`; the body comparison is the `footprint_sexp` check at about line 639. |
| 3 | The meeting rule (`topology.rs:248-279`) misses the three real bypasses and reports three false ones | **Not confirmed on the judge itself**, which cannot read these boards: measured on the reader design's port of `end_in`/`meets_at`. The code's behaviour behind it is confirmed: the first end found inside the region sets the direction. |
| 4 | `pads_of_one_part` clearance 0 (`pcbc-place/src/lib.rs` about 301) | Confirmed (lib.rs:301-306), with its reason text. |
| 5 | The span is measured exactly (objective.rs:497-519, verdict at lib.rs:700-738) | Location confirmed. It is computed in f64 mm, not on nm; the shared function is rewritten on nm (V3). |
| 6 | `part.pin_spacing` is "IPC-2221B Table 6-1 column A7" | **Corrected:** the code cites IPC-2221C Table 6-1, A6 coated and A7/A8 uncoated (`pins.rs:2`, `codes.rs:205`). This design uses IPC-2221C. |
| 7 | `lines.rs` "~312" only adds an "extrapolated" note outside Kirschning–Jansen's range | Confirmed, at `lines.rs:316-321`. `the_pair_outside_the_formulas_range_is_still_stated` pins 119.250 Ω against openEMS 125.169 Ω (`impedance.rs:255`). |
| 8 | `cpwg` does not refuse s/h > 1; current and impedance verdicts never pass | Confirmed (`impedance.rs:191-204`; `pcbc-judge/src/verdicts.rs:99-114`: fail on a breach, otherwise left not checked). |
| 9 | `via_amps`: 0.676 A per 0.3 mm via at 10 °C | Confirmed by computation from `ampacity.rs:71-79` (0.676 A at 10 °C, 0.917 A at 20 °C). |
| 10 | `loop_measure::measure` has no caller on routed copper; `LoopMeasure` has nH but no area; `Loop` has only `max_nh` | Confirmed (`loop_measure.rs:1277-1316`; place calls only `close`; `spec.rs:216-217`). |
| 11 | The Rust profile: track 0.10, via 0.45/0.3, Dk 4.5, edge 0.2, mask bridge 0.13 | Confirmed (`std/fab/jlcpcb.star:220-255`). |
| 12 | A new part field `body=` is needed | Partly: the model already holds each footprint's F.Fab body box (`FootprintGeom.body`, `part.rs:318-323`). That box becomes the cross-check; `body=` is the cited source. |
| 13 | `placed::copper_of` and `Convex::placed` are reusable for the reader | `copper_of` turns layer words into layer names (`placed.rs:71`), not geometry. `Convex::placed` is f64 (`geom.rs:28`); the reader needs the nm path with §24.3's rounding for off-quarter pads. |
| 14 | `RunDir` can be made public as the Workspace | Today each kicad-cli call makes its own `RunDir` inside `run()` (`pcbc-ext/src/lib.rs:51-96`). A shared Workspace is new code. |
| 15 | The fact-shape test is `every_fact_has_one_shape` | Its name is `every_fact_has_one_shape_and_the_requirements_carry_their_sources` (`pcbc-cli/tests/examples.rs:100`). |
| 16 | DECISION's keep list: "the limits compiler (limits.md, …)" | No `limits.md` writer exists in the Rust crates; `pcbc compile` prints JSON or text. New work (builder B). |
| 17 | The KiCad 10 default project has 62 DRC severity keys | Consistent: buck kicad-r1's KiCad-saved `.kicad_pro` has 62. |
| 18 | c3_usb pcbc-r1 KiCad parity: 25/19/2 | Confirmed from the arbiter design's recorded `drc3.json`. |
| 19 | The reader: "FID1–3 on 10 boards" | **Corrected:** fiducials are on nine boards (none on buck kicad-r2, c3_usb kicad-r1 or c3_usb kicad-r2). |
| 20 | Stamp, `with_tools`, `DrcItem` without uuids, `replace_whole`, `project_text`, the `BoardGroup` writer, `tee_radius`, `Bins` in `pcbc-geom`, `Keepout { rect }`, `outline: Option<Rect>`, `Item.link: Option<usize>`, station resolution (a pad number names one pad; a pin name names all its pads) | Confirmed in the code. |
| 21 | KiCad's default maximum arc error is 0.005 mm (τ's reason); `--save-board` requires `--refill-zones` | The first is consistent with KiCad's own output: the KiCad-saved buck kicad-r1 project writes `"max_error": 0.005` in `design_settings.rules`. Not checked against KiCad's source; the second is the arbiter builder's. |

### 25.20 Questions for the owner, each with the default the build proceeds on

1. **τ, the contact resolution at a station pad.**
   - Default: 0.005 mm, as an owner preference. Facts always carry the measured depth.
   - Why: KiCad's default arc approximation error is the same 0.005 mm, so the arbiter cannot resolve anything finer.
     On the corpus, any value from 0.00125 to 0.02 mm gives the same results (`tau_lies_in_a_gap_of_the_corpus`).
2. **The meeting rule** (replaces §24.10 question 8).
   - Default: the contact-region predicate of §25.6 for every topology rule.
   - Why: the current rule depends on legs inside pads running through the pad's centre, which pcbc's own drawing
     guaranteed and a model's board does not.
3. **Rule (d)** (a link touches no pad of its net but its stations').
   - Default: it stays an error, and the gate specs name pins for flow-through parts and stations for capacitors meant
     to sit on a path.
   - Why: every case on the corpus can be met by the board or by the spec (§25.6).
   - The alternative: the passed pads become a warning with no verdict weight. That costs nothing in the gate's count
     (no seed targets topology), but it changes what a Path means.
4. **The rise.**
   - Default: `temp_rise_c` is required, with no silent default. The gate specs state 10 °C as an owner preference.
   - Why: DECISION question 2, and the h2h's one physics edge came from an unstated rise.
5. **Rounding.**
   - Default: judge exactly against the unrounded requirement; compile publishes widths rounded up to 1 µm.
   - Why: a rounding must never favour the design. buck pcbc-r2 then fails by 0.437 µm (0.781 against 0.781437).
6. **What "switching current must not flow under the device" covers** (TPS54202).
   - Default: the SW net, plus the input hot loop's route, inside the datasheet body.
   - Why: both carry current switched at fsw. The narrower reading (the 2 A path only) hides kicad-r1's boot branch and
     the pcbc boards' GND return.
7. **Intra-part pad gaps.**
   - Default: IPC-2221C A7 is an error (it exists); the mask dam below `mask_bridge_min_mm` is an error; JLC's 0.15 mm
     is a warning. The facts state gaps and rules and offer no footprint.
   - Why: §7b forbids suggestions, so DECISION question 3's "KiCad library footprint offered as the fix" is withdrawn.
8. **The gate's J1.**
   - Default: the gate's c3_usb spec names a proven J1 land whose gaps pass, chosen by the owner: KiCad's own, with no
     LCSC number (JLC does not place J1).
   - Why: with the supplied land, every c3_usb board fails part proving and arm (iii) can never reach `ok`. JLC's
     footprint for C165948 is the supplied land, so KiCad's land registers no CPL rotation (`part.registration`, an
     error).
   - The alternative: keep C165948 and give the part a pad map onto JLC's land, so its rotation registers (new code).
9. **Pairs outside every validated structure.**
   - Default: v1 builds coupled CPWG with openEMS rows over the corpus range, and no custom solver.
   - Why: §0.2 asks for a stated reason for custom code, and those rows decide the pair seeds the gate uses.
   - Alternatives: `field2d` (a custom 2-D quasi-static solver), or atlc as a separate GPL process (an install the
     owner approves).
10. **The pair budgets.**
    - Default: `uncoupled_mm` = 2 and `skew_ps` in the gate spec, each with its source.
    - Why: the Python preset cited TI's USB layout notes for 2 mm. The owner confirms that citation.
    - The skew source is a length (0.5 mm) and `Pair` takes a time. 3.577 ps (at Dk 4.6) admits more than 0.5 mm on a
      faster line; 2.221 ps (at the least odd-mode eeff V8's structures give) never does, and fails a 0.406 mm board.
      The owner picks the conversion, or `Pair` gains a length budget (§25.14.1).
11. **A hot-loop budget for the gate.**
    - Default: a gate-only owner preference, 1.2 × the least nH the corpus measured (buck limits-r1's 1.979 nH upper
      bound; no corpus board is clean, so "the best clean board" named none): 2.37 nH. Outside the gate, the loop is
      evidence plus the baseline difference.
    - Why: TI gives no edge time, so no physics budget can be derived.
12. **What span measures.**
    - Default: pad centres, as SPEC defines it, with the copper extent as evidence.
13. **The fiducial edge reading.**
    - Default: the 3.35 mm is measured from the 2 mm mask opening's edge, so the centre is at least 4.35 mm in; the
      profile records this reading as an owner preference until JLC confirms.
    - Why: JLC's sentence says "including the fiducial keep-out area". Under this reading every corpus board with
      fiducials fails.
14. **Owner-preference hygiene** (angles, bend, pad entry, grid).
    - Default: errors in verify, reported apart from the gate's count.
    - Why: DECISION makes hygiene a hard check; these are not physics.
15. **KiCad's `extra_footprint` and `footprint_symbol_mismatch`.**
    - Default: errors.
    - Why: they report that the two files the model owns disagree about the parts. pcbc does not judge which file is
      right.
16. **Drift.**
    - Default: a warning.
    - Why: the arbiter overwrites what drifted, so the verdicts are unaffected.
17. **Order strictness.**
    - Default: any bypass deeper than τ fails, stating its depth, width and length.
    - The alternative: a bypass narrower than the required width is tolerated. That would need a cited reason.
18. **A board-only part with copper on a net** (a plated mounting hole on GND).
    - Default: an error until board.star declares it.
    - Why: board.star is the only source of the circuit.
19. **A missing board stackup.**
    - Default: a warning; a mismatched stackup is an error.
20. **Fills on the fast path.**
    - Default: the saved fills, stated on every verdict that depends on them. Full refills and reports the difference.
21. **The corpus in the repository.**
    - Default: commit the twelve projects (about 3.2 MB) with a frozen h2h profile. examples/buck keeps its EN divider.
22. **How parked code is parked.**
    - Default: deleted in one commit and tagged `parked/step5-2026-11`, after the gate.
    - Why: kept compiling, it would keep the retired vocabularies alive.
23. **`pcbc init`.**
    - Default: not built.
    - Why: the models already reproduce every proven footprint exactly, and its label-grid sheet is the h2h's
      lowest-scoring artefact. Revisit after the gate.
24. **Runs per gate cell.**
    - Default: three.
    - Why: two runs per cell could not separate kicad from limits in the h2h.
25. **The kill rule.**
    - Default: C_pcbc's paired catches must be strictly more than every model checker's, with zero false passes.
      Controls are repaired where no corpus board passes the target.
    - Why: DECISION question 1, made measurable.
26. **The gate specs' own errors** (found by the independent check of builder B's stage 4).
    - Default: neither arm spec holds an error fact of its own. Each voltage compile cannot derive is stated with its
      source; buck's EN goes on TI's divider; a Pair's sizing facts are verify's warnings (§25.10); J1 has no LCSC
      number (question 8).
    - Why: arm (iii) is done only at `ok`, so a spec error no board can fix makes it endless, and arm (v) follows it.
    - The alternative: the gate SPEC states the pair's gap and a B.Cu plane, which takes those choices from the arms.
27. **What width a pad neck may run at** (direction §5b: "the copper may run at no more than the pad's own width for at
    most about 1 mm").
    - Default: a neck is copper narrower than its path's width, within 1 mm of a station pad it touches, and no
      narrower than that pad across it, for pcbc's copper and a model's alike (`pcbc_judge::topology::neck_width`);
      the gate SPEC states it so.
    - Why: read as "at most the pad's width", a 0.5 mm leg into a 0.6 mm pad would pass and a 0.8 mm one fail, though the
      0.8 mm leg is the wider conductor; the pad, not the neck, is the narrowest copper the current enters. The two
      readings were both built (the judge's and V4's) and gave opposite answers on one geometry (§31).
28. **A Reference two footprints carry.**
    - Default: `parity.duplicate_reference` (E), and no verdict is judged on the board.
    - Why: a pad's name then names copper of two parts, so stations, spans and the Under region are ambiguous; any
      choice of one footprint lets a decoy decide a verdict (§31).
29. **The F.Fab cross-check's tolerance** (`under::BODY_CHECK_MM`, 0.1 mm a side): an owner preference with no
    source, stated here. Default: 0.1 mm, the difference between a package's nominal and maximum dimensions on TI's
    DDC drawing being of that order; the cross-check is a warning and decides no verdict.

## 26. pcbc verify, builder A as built

Built 2026-11-12 on §25 (builder A's three stages: the reader, the scene and link inference, then the arbiter and the
full path). This section records stage 3; §25.3–§25.6 were rewritten as built by stages 1 and 2. Builder B's parity,
verdicts V1–V10, `decide`, baseline and the final `pcbc.verify/1` shape are not here: the full path carries the
verdicts compile and the judge give today (`pcbc_judge::verdicts::refine`), and builder B's dispatch replaces them.

### 26.1 What exists

- **`pcbc-ext`.** `Workspace` (one run directory, removed on drop, `keep` for `--keep-run`); `run_in` (the cleared
  environment, its streams drained while the program runs); the arbiter's three calls `netlist_in`, `erc_in`, `drc_in`
  (`--schematic-parity --refill-zones --save-board`); `DrcItem.uuids`; `project::read` (§25.9.1); `record`
  (`replace_whole` and `keep_ok` under an exclusive `flock` on `.pcbc/<stage>/lock`, names in subdirectories allowed:
  `pcbc-stage`'s `files.rs` moved here now, and the place, sch and route stages call it); `git::Git` (`archive`,
  `commit`).
- **`pcbc-verify`** (new). `severities` (the 62 DRC checks, each with its severity and reason; the three ERC library
  checks); `project` (`OWNED`, the compiled values, `merge`, setting and exclusion drift); `rules` (`RulesFor::Project`
  and `RulesFor::Run`, the canary first, drift as (constraint, layer, condition, severity) tuples); `copy` (pcbc's
  inferred groups, the board copy by `patch`, the run file records); `kicad` (reports to facts, the canary, stable
  output hashes, the refilled fills and `arbiter.fill_stale`); `arbiter` (the `Arbiter` trait; `Kicad`; `Recorded`,
  which replays a recording only for the run copy it was made from; `Recording`); `full` (`load`, `verify` in fast and
  full mode, the record, `write_record`).
- **`pcbc-judge`.** `dru::rules` split into `net_rules` (no group) and `group_rules` (the groups a run holds).
- **`pcbc-kicad`.** `Project::remove`; `board::group` public.
- **`pcbc-cli`.** `pcbc verify <board.star> [--project] [--fast] [--keep-run] [--kicad-timeout] [--json]` (the record
  to `<project>/.pcbc/verify/{fast,full}.json`, replaced whole under the lock; exit 0 when ok, else 1);
  `pcbc compile <board.star> --write-rules [<project>]` (the Project-variant `.kicad_dru` and the owned `.kicad_pro`
  keys, the replaced files kept in `.pcbc/compile/prev/`).
- **Codes.** `project.missing`, `project.stem`, `project.sheet_missing`, `project.outside`, `baseline.unavailable`,
  `arbiter.no_kicad`, `arbiter.tool_older`, `arbiter.rules_differ`, `arbiter.setting_differs`, `arbiter.exclusion`,
  `arbiter.groups_replaced`, `arbiter.fill_stale`, `arbiter.setup`, `arbiter.local_clearance`, `rules.no_profile`, `verify.rules_dropped`,
  `verify.drc`, `verify.sch_pcb`, `verify.unconnected`, `verify.erc`.
- **Fixture and recordings.** `tests/fixtures/kicad10-default.kicad_pro` with `kicad10-default.make.py`;
  `crates/pcbc-verify/tests/recorded/<board>/<arm>/` (run.json with every run file's sha-256 and the tool,
  `drc.json`, `erc.json`, `netlist.net`, `refilled.fills`): 1.9 MB.

### 26.2 What differs from §25, and why (each §25 text fixed in the same commit)

- **The default project.** KiCad 10.0.6's CLI writes no `.kicad_pro` (neither `pcb drc --save-board` nor `sch
  upgrade`/`sch erc` creates or rewrites one, measured). pcbnew's `NewBoard` + `SaveBoard` under KiCad's bundled Python
  does: the fixture is KiCad's own output. It has no `erc` section: pcbnew does not write the schematic editor's. So
  the copy states ERC by absence: `erc.rule_severities` holds only the three library checks (ignored), and
  `erc.pin_map` is removed, so KiCad reads its own default for both. The fixture's 62 DRC keys equal buck kicad-r1's.
- **Owned `rules.min_*`** are the eleven minimums the fab profile has; the other `rules` keys are the project's.
- **Net classes.** `Default` is KiCad 10.0.6's own class object (pinned to the fixture) with the profile's clearance,
  track and via; each `pcbc:<net>` class is that object with the net's widest compiled least width and priority by
  name order.
- **Stale fills are against the compiled rules.** Full mode judges KiCad's refill of the arbiter's copy, whose
  clearances are compiled; every corpus fill is stale under them (21 of 21 (net, layer) pairs; the compiled floor
  on `jlcpcb_2l_1oz` is 0.10 mm against the projects' 0.15–0.2 mm classes). §25.9.6's table was measured on the
  projects' own rules by a prototype whose pattern match dropped points: its corrected numbers are now in §25.9.6.
- **`arbiter.setup`** fires on a written `solder_mask_min_width` other than the profile's mask dam (buck kicad-r1 0.1
  and c3_usb kicad-r2 0.099 against 0.13); an unwritten setting is KiCad's default and no fact.
- **Determinism needs two normalisations.** KiCad's DRC runs on several threads and writes its findings in an order
  that changes from run to run (measured: c3_usb kicad-r1's `track_angles` assertions swapped places between two
  runs). Findings are read in the order of their JSON text, and the output hashes are of a stable form (§25.9.7). The
  netlist carries the run directory and a date, the reports a date.
- **KiCad re-nets a track that overlaps another net's copper.** A seeded FB segment overlapping 5V legs on buck kicad-r2
  was reported by KiCad as `Track [5V]`, with no clearance or short at all. The judge reports the overlap; KiCad's DRC
  cannot. A model that overlaps nets is caught by pcbc's judge only. The seeded violation of the tamper suite therefore
  stands clear of all copper but its target.
- **A pad's local clearance binds before pcbc's rules, both ways** (`kat_local_pad_clearance_against_a_rules_file`,
  track edge 0.05 mm from the pad, rules file 0.1 mm): no override reports the rule's 0.1 mm; a 0.5 mm override
  reports "pad clearance 0.5000 mm"; a 0.01 mm override, the pad's or its footprint's, reports nothing with no board
  minimum and "board minimum clearance 0.0800 mm" with a 0.08 mm one; 0 is no override. A zone's own clearance does
  not override the rules in DRC. So an override can make KiCad's DRC looser than the compiled rules, down to the copy's
  board minimum (the fab's floor): `arbiter.local_clearance` (W) reports each pad where that is below a compiled
  clearance, and the judge measures it at the compiled number.
- **Exclusions.** KiCad 10.0.6 keys an exclusion as `type|x_nm|y_nm|uuidA|uuidB` and reports an excluded finding with
  its severity unchanged and `"excluded": true` (measured; `kat_an_exclusion_does_not_hide_a_violation` offers the
  candidate marker points and KiCad marks the seeded finding excluded in the project's own run).
- **`track_angle`** (§25.19 item 1, settled): read without a unit; reported once from each track of a corner; at a
  junction every pair is judged, so the KAT is `kat_track_angle_judges_a_junctions_branches`, not "skips".
  `pcbc-stage`'s `kat_track_angle_is_no_kicad_10_constraint` stays true of the `deg` suffix only (on 10.0.6; the
  pinned nightly reads the suffix, §32.21).
- **`Git::archive`** pipes `git archive` into the system's `tar` (separate processes): the `tar` crate is not in the
  offline registry.
- **The lock** is `flock(2)` through `libc` (MIT/Apache, already in the lock file): `std::fs::File::lock` is newer than
  the workspace's `rust-version` 1.85.
- **`pcbc compile --write-rules`** writes `limits.md` (builder B's writer, §28.1) and no banner into the `.kicad_pro`
  (JSON has no comments); the `.kicad_dru` carries the "BUILD OUTPUT" banner. Its exit code is compile's (1 on an
  error fact of the spec); the files are written either way.
- **The canary's footprint** is the least reference on the board; a board with no footprint has no canary to fire, so
  its DRC reads as `verify.rules_dropped`.
- **`arbiter.groups_replaced`** is a note in full mode only (it is about the copy).
- **A recording is keyed by the run copy.** Any change to what pcbc compiles (a rule's text, a source citation, an
  owned value, the inference's groups) changes the run copy's shas, and the fast tier then says "record it again"
  (`ext.failed`) until the slow tier runs under `PCBC_RECORD=1`. Builder B's A7 rule will need one re-record.

### 26.3 Measurements (kicad-cli 10.0.6, debug build, under the machine lock)

| Criterion (§25.17, builder A) | Result |
|---|---|
| copy byte for byte but its groups | 12/12 (`copy_is_the_project_byte_for_byte_but_its_groups`); a `pcbc:link:` group on every board; no item in two groups |
| 7 tampers × 12 boards, verdicts unchanged and the fact present | 84/84 (`tampers_change_no_verdict_and_are_reported_full`, 485 s with the next) |
| each tamper with a seeded 0.05 mm violation it would hide | 84/84 caught (`tampers_hide_no_seeded_violation_full`) |
| canary in every run | 12/12 corpus runs, and every tamper run |
| stale fills to ±0.001 mm² | 21/21 (net, layer) pairs against the independent computation (`a_stale_fill_is_reported_with_both_areas`); the project-rules refill KAT on c3_usb limits-r1 (548.922 → 563.060, 398.391 → 414.090) |
| c3_usb pcbc-r1 KiCad parity | 25 `net_conflict`, 19 `footprint_symbol_mismatch`, 2 `extra_footprint` |
| full verify ≤ 10 s per board | 1.8–2.3 s on every board (CLI, two runs each) |
| byte-identical reruns but `timing_ms` | 12/12 on KiCad, and the recording's replay equals KiCad's live answers on 12/12 |
| every §25.15.3 arbiter test | 8 KATs pass; `kat_track_angle_reads_without_a_unit` settles §25.19 item 1 |

Where a full verify's time goes (buck kicad-r1, the slowest board, `timing_ms`): KiCad's three calls 1.5–1.8 s
(netlist 0.32–0.39, ERC 0.33–0.36, DRC 0.87–1.05), pcbc's re-judge of the refilled board 0.32 s, everything else under
0.1 s. The re-judge's time is the edge check: KiCad's refill under the compiled rules runs each fill close along the
board's arc corners, so many outline chords stand within the fab's edge clearance of an island of about 700 edges.
`pcbc_geom::Polygon::gap` therefore grows a box from the shape until it meets an edge and reads only the edges within
that edge's gap, which is exact (`a_gap_is_the_least_over_every_edge`). Reading every edge of the island instead
measured 6.0 s on kicad-r1 and 2.0 s on kicad-r2, with every record otherwise identical.

On the corpus (examples' specs on `jlcpcb_2l_1oz`), KiCad's answers as recorded:
- ERC: pin-type warnings only, 12 on buck kicad and limits, 10 on buck pcbc, 56 on every c3_usb board.
- DRC under the compiled rules: silk and text findings on every board, `footprint_type_mismatch` on J1 of every
  c3_usb board, no clearance, short or unconnected item on any. The 0/45/90 assertion fires 1, 2, 0, 0, 0, 0 times on
  buck (kicad-r1 … pcbc-r2) and 9, 3, 14, 8, 0, 0 on c3_usb: KiCad's count equals §25.8.1's angle rows, near-misses
  included, an independent second method agreeing.
- Schematic parity: c3_usb pcbc-r1 25/19/2 as required; c3_usb pcbc-r2 25/19/1; buck pcbc-r1 10 `net_conflict`, 12
  `footprint_symbol_mismatch`, 3 `extra_footprint`; buck pcbc-r2 10/12/2; none on the kicad and limits boards.

### 26.4 Tests

- Fast tier (`cargo test --workspace`): 491 passed, 0 failed, 36 ignored (with the untracked `draw_scale.rs`).
  New: pcbc-ext's `a_workspace_holds_its_files_refuses_to_leave_and_is_removed`, the seven project tests of §25.15.1,
  `two_writers_never_interleave`, `an_archive_is_the_revisions_tree`, `a_board_the_drc_did_not_save_is_no_refill`;
  pcbc-geom's `a_gap_is_the_least_over_every_edge`; pcbc-verify's `a_report_not_in_kicads_form_is_not_read`,
  `an_output_that_does_not_read_has_no_stable_form`, `a_board_that_cannot_be_read_fails_the_run`,
  `a_local_clearance_below_the_compiled_rules_is_reported`, `a_missing_refill_is_a_fact_never_the_saved_fill`,
  `every_kicad_check_has_a_severity_and_a_reason`, `the_default_class_is_kicads`,
  `a_missing_canary_means_kicad_did_not_judge`, `a_stable_output_drops_the_runs_time_and_directory`, and on the
  recordings `copy_is_the_project_byte_for_byte_but_its_groups`, `owned_keys_are_replaced_and_nothing_else`,
  `the_canary_heads_every_compiled_rules_file`, `an_exclusion_is_dropped_and_reported`,
  `a_lowered_severity_is_restored_and_reported`, `a_loosened_project_rule_is_replaced_and_reported`,
  `a_shrunk_net_class_is_replaced_and_reported`, `a_lying_link_group_is_reported_not_trusted`,
  `recorded_kicad_answers_become_facts`, `a_stale_fill_is_reported_with_both_areas`, `verify_is_deterministic`,
  `the_stamp_names_every_input_and_changes_with_each`, `full_without_kicad_is_a_fact_and_fast_runs_no_kicad`; the CLI's
  `write_rules_leaves_no_drift` (after `--write-rules`, a fast verify finds no rules or setting drift) and
  `verify_without_a_project_is_a_fact`.
- Slow tier (`crates/pcbc-verify/tests/slow.rs`, `--ignored --test-threads=1`, through `heavy.py`):
  `full_verify_on_the_corpus_matches_its_recording` (records under `PCBC_RECORD=1`), the two 84-run tamper suites,
  `kat_the_run_reads_the_compiled_rules_not_the_projects`, `kat_an_exclusion_does_not_hide_a_violation`,
  `kat_a_severity_ignore_does_not_hide_a_violation`, `kat_local_pad_clearance_against_a_rules_file`,
  `kat_refill_replaces_a_stale_fill`, `kat_save_board_changes_only_fills` (12 boards: footprints, pads, tracks, vias
  and zone outlines equal by uuid after `--save-board`), `kat_track_angle_reads_without_a_unit`,
  `kat_track_angle_judges_a_junctions_branches`. All 11 pass.
- The independent computation for fills, `crates/pcbc-verify/tests/independent/fills.py`: its own S-expression reader,
  every `filled_polygon` of a board, the shoelace on exact decimals (Python `Fraction`), summed per (net, layer); it
  shares no code with pcbc. On each corpus board and its recording's `refilled.fills` it gives `KNOWN_FILLS`; on c3_usb
  limits-r1 and KiCad's refill of that project's own files, `KNOWN_REFILL`.

### 26.5 Open

- `kat_root_sheet_label_names` and sheet parity against the spec (`parity.sheet`): the netlist is read and hashed,
  not yet compared (builder B's parity).
- `kat_inferred_links_follow_the_remeasured_paths`, `verify_scale` and `coupled_cpwg_against_openems` are not built.
- The `pcbc:neck:` group was never put in: `copy::groups` read necks from a judge with its links inferred, which runs
  no neck rule. Closed in §31: the run copy puts no width rule on a model's link, so it keeps no neck group.
- `arbiter.local_clearance` is shown on a pad override against a KeepAway (fast) and KiCad's precedence by its KAT;
  no full run yet joins the two with a seeded violation the override hides from KiCad and the judge catches.
- On KiCad's refill of buck kicad-r1 and kicad-r2 the judge reported `judge.edge` (E): a fill 0.1505 mm from the
  board's edge against the fab's 0.2 mm, where KiCad reported none. Closed in §31: the 0.05 mm was half the outline's
  stroke, which the judge subtracted and KiCad does not (the fill is 0.2005 mm from the centre line); the chords were
  not the cause.
- The record's `open`, ranking and text output are a first form (error facts and failing verdicts, ranked by code
  family); builder B owns `pcbc.verify/1`, `places`, `board.lines`, `unchecked` and `--baseline` (which will call
  `Git::archive`).
- Verdicts in full mode are compile's refined by the judge on KiCad's refill; fast and full differences are not yet
  listed.
- The examples' specs stand in for the gate specs (builder B writes `buck.gate.star`, `c3_usb.gate.star` and the
  frozen profile); every number in §26.3 is on `jlcpcb_2l_1oz`, so the fills and DRC counts will move with the frozen
  profile, and the recordings with them.
- Owner question 8 (the gate's J1 land, default KiCad's `USB_C_Receptacle_HRO_TYPE-C-31-M-12`) is builder B's gate
  spec; nothing in the arbiter depends on it.

## 27. pcbc verify, builder B stage 1 as built

Built 2026-11-12 on §25 (builder B's first stage: the corpus specs, parity, `decide`, V3–V6). §25.4, §25.7, §25.8 V3–V6,
§25.14.1 and §25.20 questions 5 and 10 were fixed as built in the same commits.

### 27.1 What exists

- **The corpus** (`tests/corpus/h2h-2026-11/`): the frozen profile `h2h_2026_11.star`; `buck_spec.star`, `c3_usb_spec.star`
  and `c3_usb_gate.star`; the specs `buck.star`, `buck.gate.star`, `c3_usb.star`, `c3_usb.gate.star`,
  `c3_usb.gate-h2h-land.star`; `components/`; `known.json` (69 answers); one `expected.verify.json` per board; MANIFEST.
- **`pcbc-model`.** `Measure.lo/hi` (`Measure::new`, `within`); `Fact.places` (`Place`); the `parity.*` codes and
  `verify.via_current`, `verify.narrow_branch`, `verify.within_uncertainty`, `verify.methods_disagree`.
- **`pcbc-geom`.** `span::farthest` (exact on nm; place's span verdict and objective and verify's V3 use it);
  `Polygon::holds`.
- **`pcbc-verify`.** `decide`; `parity` (with `sheet_references`); `raster` (the grid, Felzenszwalb–Huttenlocher's distance
  transform, the widest route, threshold joins, pieces); `width` (V4, and V5 by two methods: the exact pieces and the
  raster's); `verdicts` (the dispatch: V3, V4/V5, V6 here, the rest by `pcbc_judge::verdicts::refine`; `Fill` names the
  fills a verdict was judged on), wired into both modes of `full::verify`.
- **Elsewhere.** Check accepts a pin of several pads as a middle station of a Path with no current
  (`path.mid_station_pads` holds one with `amps=`; `path.pair_station_pads` a pair member's ends); a land's overlapping
  pads are refused only across pins; compile publishes current widths rounded up to the micrometre; on a model's copper
  the judge's per-piece width rule and per-change via count do not run.

### 27.2 The matrices of §25.8.1, reproduced and not

Under `buck.gate.star` the buck rows reproduce: span P P P P F F (5.647, 4.075, 5.521, 5.033, 7.296, 7.502); SW current
F F P P P F; 5V P P P P P F (0.781 against 0.781437); VIN P on all; SW vias on kicad-r2 F (cut 2 by both methods: 1.353 A
at 10 °C, 1.835 A at 20 °C); the bypasses on kicad-r2 VIN (0.500 past C_IN2.1, 0.092 past C_IN1.1), limits-r1 5V (0.400),
limits-r2 5V (0.100) and none elsewhere; Kelvin P on all. The current passes on limits and pcbc-r1 hold with the plane
credit seen under the deciding legs (no leg earns it unseen). Differences, each explained:
- **The topology verdict is one property.** The matrix's "station order", "tee" and "rule (d)" rows are facts on it.
  - buck: 5V fails on the four kicad and limits boards (C_OUT2.1 passed), VIN on kicad-r1 (an off-path stub meeting the
    J_IN.1 link), kicad-r2 (the bypass) and limits-r2 (R_EN.1 passed). Buck topology: SW P on all; 5V F F F F P P; VIN
    F F P F P P.
  - c3_usb under the base spec (`topology_h2h_c3`): USB_DP F F F P P P and USB_DN F P P F F F, each failure a stub to
    the B-row contact (J1.B6, J1.B7) leaving the J1.A6 or J1.A7 link outside its station pad: rule (a)'s off-path
    copper (§25.6 D), on the third pad SPEC item 3 calls a stub. Station order holds on all six (`feed_order_h2h_c3`),
    which is the matrix's feed order row. VBUS F F F F P F: the tee past the 4.8 mm span on kicad-r1, kicad-r2 and
    limits-r1, none on pcbc-r2, and on limits-r2, whose tee holds, C_VBUS_HF.1 met off its pads (its rule (d) row).
    3V3 F F F F P P: a decoupling capacitor's pad met off the link's pads (the rule (d) row).
- **c3_usb on the gate's own land.** No corpus board has J1's gate pads: `parity.footprint` (11 facts per board), VBUS
  current not checked (its stations are not on the board), VBUS topology open. The matrix's c3_usb rows are therefore
  measured under `c3_usb.gate-h2h-land.star`: VBUS and 3V3 current P on all (0.4 mm and wider against 0.115469 mm).
- **The ESD stations by pin fail every USB path.** Every corpus board routes each USB member through U3 on one leg that
  overlaps both pads of the pin (pads 6 and 1, or 4 and 3); the leg is in both links' blocks, so the inference reports it
  as shared copper "away from every station pad they share" on all six boards. See §27.4.

### 27.3 Tests

`crates/pcbc-verify/tests/corpus.rs` (fast tier): `the_corpus_specs_load`, `h2h_netlists_equal_the_spec`,
`h2h_footprints_equal_their_proven_parts`, `zone_connect_overrides_are_reported`, `stackups_match_or_are_absent`,
`buck_example_is_not_the_h2h_circuit`, `c3_usb_example_is_the_h2h_circuit`,
`a_board_only_footprint_without_symbol_or_attribute_is_an_error`, `known_answers_quote_their_source`,
`span_h2h_buck_pad_centres`, `width_h2h_buck_bottleneck`, `ipc_width_vectors`, `width_rounding_is_never_in_the_designs_favour`,
`vias_h2h_kicad_r2_sw_two_per_change`, `order_h2h_buck_bypasses`, `kelvin_h2h_buck`, `feed_order_h2h_c3`,
`topology_h2h_c3`, `expected_fast_verdicts`. `crates/pcbc-verify/tests/width.rs` (hand-built boards, answers by hand):
the eight V4 and two V5 known answers named in §25.8. In the crates: `decide`'s two, the raster's four, `span`'s two,
`Polygon::holds`, and check's `a_pin_of_several_pads_is_a_middle_station`.

### 27.4 Open

- **The inference and a flow-through station** (closed in §31: a station's pads are one node of the block, so copper
  between them is the station's). A leg that overlaps both pads of one station is in both links' blocks.
  The inference should cut a leg where it passes a station's pads (the copper between them is the station's, §25.6 B);
  until it does, the gate's ESD-by-pin stations fail every corpus board, and would fail an arm's flow-through routing.
- `Under`, `body=`, `region=` (V9, §25.17 step 4) are not in the language, so the gate specs do not state U1's Under or
  the antenna keep-out yet; the hot-loop budget waits for V7's nH (§25.14.1).
- The gate's `skew_ps` conversion is the owner's choice (§25.14.1, §25.20 question 10).
- `parity.sheet` (full mode: KiCad's netlist against the spec) is not built.
- `known.json`'s J1 gap answers are quoted from verify-measures, which took them from the judge's own geometry. Closed
  in stage 2: an independent parser (`crates/pcbc-compile/tests/independent/padgap.py`, its own S-expression reader)
  measures the same 0.100179 and 0.099976 mm, and each entry names it (`independent`).
- The arbiter's recordings and their tests still judge the corpus by the examples' specs on `jlcpcb_2l_1oz`.
- Fact places are set by parity only; the verdicts' facts carry their items, and `pcbc.verify/1`'s `places` and `open`
  merge are stage 6's.

## 28. pcbc verify, builder B stage 2 as built

Built 2026-11-12 on §25 (builder B's second stage: V7–V10, the openEMS rows, and compile's part-proving rules and
`limits.md`). §25.2, §25.8, §25.8.1, §25.8.2, §25.9.3, §25.12 and §25.14.1 were fixed as built in the same commits.

### 28.1 What exists

- **V7** (`pcbc_verify::loops`): the read board as `loop_measure`'s board (pads as the scene placed them, tracks, arcs,
  vias, the fills judged on), built once per judged board; `LoopMeasure.area_mm2` (`chain_area`, the shoelace of the
  chain projected) and `chain`; the interval [L/1.19, L]; `loop.withheld`. The buck gate states `max_nh = 2.37`.
- **V9**: `Under(part, nets=, routes=, layers=, body= | region=)` in the language (`pcbc lang`), the model
  (`ReqBody::Under`, `Property::Under`; never merged) and check (`under.no_body`, `under.two_regions`, `under.route`,
  `spec.unknown_part`); `pcbc_geom::clip` (`length_inside`, `regions_meet`, `first_hit`); `pcbc_verify::under` with the
  F.Fab cross-check (`under.body_check`). The buck gate states TI's rule; the c3_usb gates the antenna area.
- **V8**: `impedance::coupled_cpwg`, `Form::check` / `Outside` for every closed form, the 14 openEMS rows and the box and
  interval they set; `pcbc_verify::pair` (sections, side ground, reference screen, lengths, skew); the impedance,
  uncoupled and skew verdicts; `pair.asymmetric`, `pair.outside_validity`, `pair.no_reference`.
- **V10** (`pcbc_verify::hygiene`): `hygiene.grid`, `hygiene.fiducial` (strict reading), in both modes.
- **Compile:** `Pad.mask_margin` (the pad's, else the footprint's); `part.mask_bridge` (E) and `part.pad_gap_fab` (W),
  stating lower bounds where pcbc holds the copper by a superset; `PinSpacing.net_pairs` and the run's
  `pads_of_one_part:<a>:<b>` rules at the A7 number; `limits.md` written by `pcbc compile --write-rules`. After the
  independent check: the pair's candidate tables and `pair.impedance_unbuildable` (§25.8.2), and every closed form's
  refusal outside its validity where compile publishes a width.
- **KiCad's reports** are read with each finding's items in one order (KiCad swaps them between runs); the recordings
  were made again under `PCBC_RECORD=1`.

### 28.2 Results on the corpus, and what differs from §25.8.1

- **V7:** areas 3.040, 3.150, 2.850, 2.945, 5.102, 5.582 mm²; nH 2.134, withheld (17.0 %), 1.979, 2.024, 3.442, 3.551.
  The area equals the re-measure's 4-pad-centre quad to 0.01 mm² where the legs run straight; the nH rank is the area
  rank; the pcbc loops are ≥ 1.5× the others. Under 2.37 nH: P NC P P F F.
- **V9:** SW centre line under U1 1.814 / 0 / 1.830 / 1.888 / 0 / 0 mm and the hot loop's route 0 / 0 / 0 / 0 / 2.968 /
  2.926 mm, each equal to an independent parser's (`tests/independent/under.py`) to 1 µm: F P F F F F, as §25.8.1. U1's
  footprint draws no F.Fab body: `under.body_check` on every buck board. Antenna area: P P F P P F. After the
  independent check the region also meets other parts' pads, copper drawings and, with no `nets=`, copper on no net
  (a part moved into the antenna area passed before).
- **V8:** every board runs 3.55–6.26 mm of its members outside coupled sections (breakouts and turns), over the
  2 mm budget: impedance and uncoupled F on all six. §25.8.1 had NC for kicad-r2 and limits-r2's main runs: on its own
  that holds (kicad-r2's 4.06 mm at 0.3/0.15 straddles the band, [97.8, 110.9] Ω; limits-r2's 4.1 mm at 0.37/0.13 is in
  it, [87.6, 99.5] Ω), but the uncoupled length fails the verdict. The pcbc boards' 0.127/0.155 mm runs are refused,
  not failed: their side ground lies past the widest row and no row holds a 0.127 mm strip beside side ground.
  **Skew** P F P F F F: the h2h's mismatches (1.351, 0.406, … mm) count stubs (kicad-r1's P member carries 2.37 mm of
  stub against N's 1.10); §25.8 counts the Path's copper only, so kicad-r1 and limits-r1 pass. limits-r2 goes the
  other way: the h2h's 0.075 mm counts a 0.991 mm stub on DN against DP's own, its members' Path copper differs by
  1.066 mm (6.191 ps), F. **Coupling** (after the independent check): legs surely apart are no section, and a section
  is surely coupled only with nothing beside it within 20 h and a gap at most `coupled_gaps`'s; the uncoupled length
  is the interval between the copper outside every section and outside the surely coupled ones (the c3_usb matrix).
  kicad-r2's 0.3 mm runs 1.6 mm apart lie between the two gaps (coupling not known); limits-r1's 0.4/0.2 mm legs
  12.01 mm apart are unequal strips, not known; limits-r2's 0.15/0.37 mm legs 7.57 mm apart likewise.
- **V10:** grid counts 3, 4, 2, 5, 0, 0 and 11, 8, 6, 4, 0, 0, and the fiducial counts and least edge distances of
  §25.8.1, each pinned (`hygiene_h2h`); every board fails the strict fiducial reading.
- **J1** (`pad_gap_j1_hro_type_c_31_m_12`, gaps by `tests/independent/padgap.py`: 0.100179, 0.099976, 0.149848,
  0.200000 mm): B1A12–B4A9 fails A7 and the h2h profile's 0.10 mm dam; A1B12–A4B9 is held by a superset (a notch in its
  polygon) so it is `part.pin_spacing_bound` and, on the Rust profile's 0.13 mm dam, `part.mask_bridge` as a bound;
  all three under 0.15 mm are `part.pad_gap_fab`; the gate's KiCad land gives none.
- **Full mode:** 3.2–5.4 s per corpus board (debug build, with the twelve recordings remade); two runs identical.

### 28.3 Measurements

- openEMS rows: 14, 81–912 s each (`tools/openems_coupled_cpwg.py`); the driver's thickness probe reads the 0.127/0.127
  mm pair 123.98 Ω against the 2026-10-26 study's 125.17 Ω; the side-ground row 0.3/0.15/0.2 reads 108.37 at −50 dB and
  108.34 at −40 dB.
- `--fast` wall (release, best of seven, the CLI process whole, under the machine lock at load average 7–9): 24–119
  ms per corpus board, buck kicad-r1 the slowest; `timing_ms.verdicts` 1–46 ms (a Pair measured once for its three
  verdicts). The ≤ 200 ms acceptance holds. It did
  not at first (137–566 ms): the raster painted each shape by testing every cell of its box exactly (an inductor pad is
  250 000 cells), and its route searches looked ends up in ordered sets cell by cell. A shape is convex, so the raster
  now takes each row's run of cells between ends found in floating point and decides only the cells within 2 nm of
  an end exactly (`a_shapes_cells_are_the_centres_it_holds` against the cell-by-cell predicate); the searches use
  masks.
- Fast tier: 551 passed, 0 failed, 37 ignored (with the untracked `draw_scale.rs`), after the fixes of the independent
  check; clippy clean. The commit-tier `coupled_cpwg_against_openems` (about 1.5 h of FDTD) has not been run as a
  test: its 14 rows came from the driver run row by row, so the test as written is unproven against them.

### 28.4 Open

- Rows for narrow strips beside side ground (w 0.127 mm) need a faster FDTD setup; until then that geometry is refused.
- TI's DDC package drawing at maximum dimensions is the owner's to transcribe: `body=` is the 2.9 × 1.6 mm nominal.
- The gate harness is stage 4. The mutation suite, baseline and `pcbc.verify/1`'s final shape are §29.

## 29. pcbc verify, builder B stage 3 as built

Built 2026-11-12 on §25 (builder B's third stage: the process). §25.4, §25.9.7, §25.10, §25.11, §25.15.1, §25.15.3 and
§25.15.4 were fixed as built in the same commits.

### 29.1 What exists

- **`pcbc_verify::record`**: `pcbc.verify/1` (`open`, `unchecked`, `summary` with `regressions` and `improvements`,
  `fast_full`, `baseline`), the text output (`record::text`, from the record, so a file can be printed the same way),
  and `record::write` (the record and `board.lines` in one `replace_whole` under the lock).
- **`pcbc_verify::places`**: every item of a read board by the names facts and measures give it, the judge's legs
  resolved to the segments they were cut from (`Read.legs`); facts get their places in both modes.
- **`pcbc_verify::lens`**: `board.lines`.
- **`pcbc_verify::baseline`**: `compare` (the regression rules on the model's types) and `against` (a revision by
  `Git::archive` and verify in process, or a record file).
- **`pcbc_verify::full`**: the steps of §25.10 (`steps`), `Judged` clonable, `Options.baseline`, `ArbiterRecord.not_checked`,
  `ModeDifference` and `Verified.fast_full` (full judges the verdicts on the saved fills with and without KiCad's
  answers to name each difference's cause), `Verified.lens`.
- **`pcbc_verify::parity::land`**: V2 on a board footprint that is not its proven part (`parity.pad_gap`, E | W).
- **Model:** `Measure.keep` (`Keep`: `at_most`, `at_least`, `near`, and `within` since §29.7), `Measure.items`, `Measure::worse`; every verdict
  measure with a limit sets `keep` (verify's, the judge's refinement and compile's). `Setup.line` in `pcbc-kicad`.
  `HopWidth.narrowest_at` and `need_of` in `width`.
- **Codes:** `baseline.regression` (E), `baseline.improved` (N), `baseline.requirement_removed` (W),
  `baseline.new_requirement_fails` (W), `baseline.newly_judged_fails` (W), `baseline.other_build` (W),
  `parity.pad_gap` (E | W).
- **CLI:** `pcbc verify … --baseline <rev|file>`; the text output; exit 0/1, and with a baseline 1 only on a regression
  or an unavailable baseline.
- **Elsewhere:** `net.volts_not_derived` is `at` its first net's declaration; the fiducial count fact names the board
  and its fiducials; a fill area never prints as −0.000.

### 29.2 What differs from §25, and why (each §25 text fixed in the same commit)

- **A measure says which side of its limit it keeps** (`Measure.keep`). §25.10's "a measure moved away from its limit"
  cannot be read from a value and a limit alone: a passing hop of a failing current verdict moving away from its limit
  is better, not worse. The open item's `numbers` is the measure that breaks its limit by the same field.
- **A fact's identity across runs is the uuids of the items it stands on.** §25.10 keyed by items with coordinates
  stripped; the judge names a leg by the chain its normalisation made, which a width changed elsewhere re-chains
  (measured: one narrowed 5V segment on buck limits-r1 renamed three `judge.entry` and two `judge.junction` facts,
  each reported "new"). Items with coordinates stripped remain the key of a fact on no item with a uuid.
- **Improvements are reported** (`baseline.improved`, N), which §25.17's acceptance asks for and §25.10 named no code
  for.
- **A baseline that cannot be compared fails the gate** (exit 1): a gate that cannot compare must not pass.
- **`board.lines` is not `prim_line`**: that writer holds pcbc's own primitives only.
- **Fast and full differences are listed with their cause** (`kicad` or `fill`), since a clearance verdict reads
  KiCad's DRC: "only on fill-based checks" is not what the design does; every difference is named by what moved it.
- **The pair's mutation control is written by hand, and its third variant is +1.0 mm** (§25.15.4).
- **V2 on the board's land** is new (§25.4): without it a grown pad was seen only as `parity.footprint`.

### 29.3 Acceptance (§25.17 builder B, the process)

| Criterion | Result |
|---|---|
| `--fast` ≤ 200 ms per corpus board | 23–105 ms (release, the CLI process whole with its record written, best of nine, interleaved with stage 2's build of the same boards under the machine lock at load 10–11: 21–104 ms); buck kicad-r2 the slowest. This stage's steps cost under 3 ms of it (places 0.3, lens 0.4, land 0.5, measured). |
| every `known.json` answer within tolerance | all, on the fast tier (`tests/corpus.rs`) |
| every `expected.verify.json` matches | all twelve; regenerated once (`PCBC_EXPECT=1`) for `parity.pad_gap`: +3 per c3_usb board under `c3_usb.gate.star` (the h2h land's 0.100179, 0.099976, 0.149848 mm), reviewed as that diff; MANIFEST remade |
| fast catches 100 % of the physics mutations | 90/90 in every seeded variant, every control passing (§25.15.4) |
| full catches 100 % of all | the 90 physics mutations 90/90 (465 s); the 7 tamper kinds × 12 boards, with and without the seeded violation, 168/168 in `slow.rs`, rerun on this stage's build: the whole slow tier, 13 of 13, 1307 s under the machine lock |
| no clean control failed | none, fast and full |
| baseline tests and a real two-commit repository | the seven rule tests with answers by hand, the file and no-repository tests, and `baseline_head_catches_a_regression_and_reports_an_improvement` (exit 1 on the regression, 0 with the improvement although the board still fails) |
| determinism | `verify_is_deterministic` (full, recordings) and `fast_verify_is_deterministic`, byte for byte but `timing_ms`, and the lens |
| verdicts differ fast to full only with their cause | `fast_and_full_differ_only_with_their_cause` on the twelve recordings (the examples' specs): 60 differences, every one a net's clearance verdict going from not checked (fast has no KiCad DRC) to checked by KiCad's answers; none by the refill |
| every code mutant over pcbc-verify caught | §29.4 |

### 29.4 Code mutants

The `mut.py` pattern on a `git archive` copy of `842ee3b` in the session's scratch directory, its own target
directory, each `cargo test` through `heavy.py`: one edit per mutant, the fast subset first (`pcbc-verify`'s lib,
`record`, `baseline`, `corpus`, `arbiter`, `width`), then `mutations`, then the CLI's `baseline` and `examples`. 33
mutants over `pcbc-verify` (and `Measure::worse` in the model): `record` (group order, a breaking measure's side, the
merge, the sort, the blocker, the text's operator, the summary, a verdict's places, the lens not written), `baseline`
(`worse`, pass to fail, checked to unchecked, the uuid key, the stripping, warnings as errors, the count, a new passing
requirement, another build, an unavailable revision), `places` (the legs, the fill), `lens` (the sort, the decimals),
`parity::land` (the dam, every footprint, the severity), `full` (a difference's cause, fast's unchecked list, places
after the baseline), `decide`, `verdicts` (the narrowest track, the span's pads) and `width` (`need_of`).

28 were caught on the first run, 26 by the fast subset and 2 (the legs' places, the narrowest track named) only by the
mutation suite. Five were missed, and each gap is closed by a test, rerun and caught:
- the count of new error facts (two at the baseline, three now): `a_new_error_fact_is_a_regression`;
- a new requirement that passes is nothing: `a_removed_requirement_is_a_warning`;
- `parity.pad_gap`'s severity: `land_gaps_h2h_j1` (the J1 gaps against `padgap.py`'s, the one under the dam an error),
  and `padgap.shrink` at 0.08 mm asks for the error;
- `HopWidth.need_of` and `narrowest_at`: the hand-built boards of `tests/width.rs` (1.089579 and 0.781437 mm);
- `board.lines` written beside the record: `write_rules_leaves_no_drift`.

33 of 33 are caught.

### 29.5 Tests

- Fast tier (`cargo test --workspace`, with the untracked `draw_scale.rs`): 577 passed, 0 failed, 39 ignored. Clippy
  clean. Slow tier (`-p pcbc-verify --test slow --test mutations -- --ignored --test-threads=1`): 13 passed.
- New: `tests/record.rs` (8; 13 after §29.7), `tests/baseline.rs` (9; 14 after §29.7), `tests/mutations.rs` (4 fast, 2
  slow), `pcbc-cli/tests/baseline.rs` (1; 2 after §29.7), `fast_and_full_differ_only_with_their_cause` in `tests/arbiter.rs`, `land_gaps_h2h_j1` in `tests/corpus.rs`, and
  in the crates `lengths_are_exact_decimals` and `an_items_coordinates_are_stripped`; `need_of`, `narrowest_at` and
  `board.lines` asserted in `tests/width.rs` and `write_rules_leaves_no_drift`.

### 29.6 Open

- A zone whose uuid is not a uuid comes back from KiCad's save with a new one, so its refill matches no project zone:
  full mode then reads that fill as refilled to nothing (`arbiter.fill_stale`) and the verdicts on it have no plane.
  The arbiter should say that KiCad renamed the zone (builder A's `kicad::fills`).
- The suite's `under.sw` and `loop.stretch` items name no place (`under::measure` aggregates per net and layer; the loop
  verdict's measures name no item); their open items fall back to the subject's pads and footprint.
- §25.15.4's c3_usb side-ground variant has no control: no corpus pair passes, and the written control has no side
  ground.
- The gate harness (stage 4).

### 29.7 The independent check, and what it changed

The check ran 15 code mutants of its own: 13 got through, and it found a false regression and six smaller gaps. Each
defect was reproduced first on `ce95da3` (a `git archive` copy with the reproduction tests: all four failed), then fixed
with a test that fails before and passes after; §25.4, §25.10, §25.11, §25.15.4 and §25.17 were fixed in the same
commit.
- **A fiducial added was a regression.** The count fact stood on the board and its fiducials, and the key is the
  places' uuids, so each fiducial added made a "new" fact. The count now stands on the board alone and names the
  fiducials in its message (`a_fiducial_added_is_no_regression`, the checker's own case: c3_usb pcbc-r2 with FID1
  removed at the baseline; the two regressions left are FID1's own faults). A scan of the twelve records found no
  other error fact on a set that grows with the board (the facts on more than two uuids are U1.49's nine pads).
- **A pair section moving inside its band was a regression.** `Keep::Near` held no band. A section now keeps
  `Within { lo, hi }`, the Pair's band around its target, and `Measure::past` (0 on its side or in its band) decides
  both `worse` and what breaks a limit (`past_and_worse_by_hand`, `pair_sections_keep_their_band`). `Near` stays for
  compile's width for an impedance, a target with no band.
- **Not checked → fail is decided:** `baseline.newly_judged_fails` (W), as a new requirement that fails; a baseline
  whose board does not read judged nothing.
- **The land's mask dam read only the pads' own margins.** It now reads KiCad's order, pad, then footprint, then the
  board's `pad_to_mask_clearance` (`KicadBoard::mask_margin`, shared with the fiducial check); buck kicad-r1 and
  kicad-r2 set 0.05 mm on the board (`land_dam_reads_the_boards_mask_expansion`).
- **A fact's key holds its places' layers**, so a zone's fill on F.Cu is not its fill on B.Cu. A fill's islands stay
  counted under one key: a refill renumbers them, so one sliver fixed and another found on the same fill is no
  change.
- **The fail-closed paths are tested in process and through the CLI.** `Verified::fails` is the exit's answer and
  `Baseline::named` reads `--baseline`; the record's `baseline` holds the run's `mode` and has one shape when not
  available. `a_revision_is_verified_in_the_same_mode_and_inside_its_repository` (fast and full without KiCad, a
  project outside the repository, a revision that does not exist) and `the_gate_fails_closed_and_takes_a_file` (no
  repository, a bad revision, a record file, the text summary).
- **The mutation suite** asserts neck.narrow's 27 exactly, and checks each narrowed segment against IPC-2221B's
  outer-conductor fit computed in the test (to 5 nm; the fit pinned first at 2 A, 10 °C: 0.781437 mm), not against
  `need_of`. The IPC-2141A values are recomputed and pinned (90.80, 102.24, 144.88, 63.16, 121.87 ohm).
- **§25.17's fast/full line** now says what §25.10 says: every difference listed with its cause.

Code mutants, rerun on a `git archive` copy of the fix (`mut.py` in the session's scratch, its own target): the
checker's 15, adapted to the fixed code, and 13 new ones over the fixes (`past` at equal values, the band unclamped,
`breaks` ignoring a band, the sections back on `near`, the text's band, the board's mask fallback dropped, the
footprint's margin before the pad's, the count on its fiducials, the key without its layer, not checked → fail
silent, the baseline's mode fixed, the short unavailable record, `fails` ignoring `ok`). 26 of 28 were caught on the
first run; the two missed (the sections on `near`, the footprint's margin first) are now caught by
`pair_sections_keep_their_band` and the pad-margin case of `land_dam_reads_the_boards_mask_expansion`. 28 of 28.

Fast tier after the fix (`cargo test --workspace`, with the untracked `draw_scale.rs`): 591 passed, 0 failed, 39
ignored; clippy clean. The slow tier was not rerun: no verdict's status changed (a measure's `keep` decides no verdict,
and the land's facts are the same code in both modes).

## 30. pcbc verify, builder B stage 4 as built: the gate harness

Built 2026-11-12 on §25.16 (builder B's fourth stage). The harness lives outside the Rust tree in
`~/pcbc-wt/gate-2026-11/` (`README.md` there); its dry run's results are in `docs/gate-2026-11/dry-run/`, with a
`MANIFEST` of the sha-256 of every harness file that ran. §25.16 was fixed as built in the same commit. No design arm
ran. An independent check then found that no gate board could ever reach `ok`, and eleven more faults; §30.7 is what
each became, and §30.1–§30.6 are the harness after it.

### 30.1 What exists, and what of the interrupted attempt was kept

An earlier attempt at this stage was cut off by an app restart; it had committed nothing and left `judge/`, `lib/`,
`oracle/` and `spec/`. Each part was checked before it was kept.

- **`judge/`, kept.** The h2h judge copied from `h2h-2026-11/h2h/judge/` (the original untouched), with the four fixes
  (§30.3). Its tests pass as found: `test_fixes.py` 17 of 17, `test_judge.py --quick` 12 of 12, and the full
  `test_judge.py` (kicad-cli under the lock) 25 of 25.
- **`spec/`, kept and re-rendered.** `render_spec.py` renders `buck/SPEC.md` and `c3_usb/SPEC.md` (what an arm reads),
  each board's `netlist.json`, and `gate.json` (the requirements and policies as data) from the gate specs. Re-rendered
  with `pcbc check --json` from HEAD's release build: every `gate.json` and `netlist.json` byte-identical to the
  attempt's; the copies in `spec/pcbc/` equal `tests/corpus/h2h-2026-11/`, and the h2h SPEC text equals the h2h's.
  Two sentences of the SPEC were wrong and are fixed (§30.2); after the check the SPEC is rendered from the arms'
  specs with every net's voltage, buck's EN divider and each rule as it is judged (§30.7).
- **`lib/`, kept.** The harness's own exact reader (integer nm, byte spans, `apply` for edits) and pad shapes; the
  generator and the pad-gap oracle are tested through it.
- **`oracle/`, finished.** `dump.py` (pcbnew refills in memory and dumps every copper outline) and `fd.py` (the field
  solve) kept; `raster.py` reworked (its painter was right but read as an XOR and took 80 s on a pour, now a scanline
  fill tested cell for cell against matplotlib's; a barrel outside a cropped grid crashed it); `physics.py` kept with
  one strip's own impedance added. New: `measure.py`, `inductance.py`, `pair.py`.
- **New:** `gate/mutate.py`, `gate/controls.py`, `gate/score.py`, `gate/agree.py`, `gate/dryrun.py`,
  `tests/test_oracle.py`, `tests/test_mutate.py`.

### 30.2 What differs from §25.16, and why

- **The oracle has three answers.** Every measure carries its method's own uncertainty, and a target whose uncertainty
  straddles its limit is `undecided` and not scored. Without that the oracle would call a 0.781 mm track on 0.781437 mm
  (pcbc-r2's 5V) by a raster whose stated error is ±0.02 mm.
- **The loop's oracle is a partial-inductance sum,** since the indep-measure method has no inductance: each net step the
  raster's shortest route through its copper, each part step a bar between pad centres (the requirement's chain), as
  flat conductors (Grover's bar, Neumann's integral, the closed forms for parallel filaments and for filaments meeting
  at a point), each conductor one filament and three across its width; the interval spans both counts, without and
  with a perfect plane's image. On the corpus the interval's top (one filament, no image) is 0.4 to 7 % above
  pcbc's upper bound on the boards whose loop is small (kicad-r1, limits-r1, limits-r2) and 17 to 20 % below it on the
  two pcbc boards, its bottom 1.25 to 1.53 × below pcbc's (§30.5): both put the two pcbc boards highest, and their scales
  differ by the share each gives the wide pads and the plane.
- **The pair's two methods disagree at tight gaps:** 1.2 mm strips 0.2 mm apart read 88.02 ohm by Garg and Bahl and
  79.96 by the field solve (77.40, 78.68, 79.40 ohm at cells of 0.04, 0.02, 0.0125 mm, extrapolated); at 4 mm apart they
  agree within 1.5 %. A section counts as in band only where both say so, with 1 % at the band's edges; coupled means
  the odd mode more than the tolerance below one strip's own (Garg and Bahl, 2 % either side undecided); the reference
  is ground copper under both centre lines on KiCad's refill; side ground within 1 mm takes the field solve at the
  nearest and farthest gap. The h2h's study was the template; its script was rewritten with copper thickness and side
  ground.
- **Where mutations go.** §25.15.4's board lists are the Rust suite's, chosen by pcbc's verdicts. The gate applies each
  kind to every board whose control the oracle passes on the target (so pcbc's own answer never picks the boards), and
  `pair.geom` to the repaired control only (its variants are the control rewritten; a general model board has no
  "twice the width with the gap kept" edit that keeps its connectivity). `neck.narrow` finds its candidates itself
  (a straight segment with 2 mm outside every pad that is a bridge of its hop, by the harness's own contact test) and
  narrows to the factor times the width the SPEC asks there, plane credit as the oracle grants it
  (`oracle.measure.plane_under`, a through-hole station pad's void included) on every point of the track. The seeds,
  the sorting and the edits are the Rust suite's: `padgap.shrink` picks the pads `mutations.rs` picks, on J1 seeded by
  the corpus board's name as the Rust suite seeds its `gate_j1` board (`test_padgap_seeds_are_the_rust_suites`, 36
  picks read from the Rust suite itself).
- **The dry run's variant** is k = 1 + sha256(board, id, 0) mod 3 per kind and board: one seeded variant each, on every
  board the kind applies to (§25.17 asks one per kind; this is that, on each board).
- **A mutated board is measured on its target only;** a clean board and a control on every target.
- **The repaired controls** are the pair (the Rust suite's `pair_project`, written as KiCad files by `controls.py`) and
  the six c3_usb boards with the gate's J1 land put in (`mutate.gate_j1`), these scored on J1's land only (their copper
  no longer meets J1).
- **C_pcbc on a land** fails it on an error fact of `parity.pad_gap`, `part.pin_spacing` or `part.mask_bridge` naming the
  part, is unchecked where a spacing was not derived (`net.volts_not_derived`, `clearance.not_derived` in the record),
  and passes it otherwise (compile judges a proven land, V2 every other); `parity.footprint` (the land is not the
  library's) is another property and is not scored. A checker with no answer on a board is unchecked there.
- **The oracle's requirements are pcbc's parse.** `gate.json`'s requirements (stations, pin bindings, the Under body,
  the numbers) come from `pcbc check --json`; the measuring is pcbc-free, the reading of the stars is not.
  `tests/test_spec.py` holds every number and station the oracle measures against to the stars' text, read by hand, so
  a fault in that parse would show there.
- **The SPEC, fixed in two places.** It said "pads, vias and pours pass at any width": no source said so, and V4 judges
  fills and other pads by their width. It now says a station pad's own width is not judged, a via passes at any width
  (its current is the barrels'), and all other copper is held to the width. It now also states V4's rule at a
  through-hole station pad: the copper within the neck's 1 mm of it earns the plane's credit when the pour lies under
  the path's copper just past that 1 mm (the pour's void around the pad is the pad's).
- **Every net has a voltage.** The gate specs state each voltage compile cannot derive (§25.14.1), and the SPEC lists
  every net's: stated, or the DC voltage its resistors put it at, derived by `render_spec.py` itself (buck's EN 2.0455 V
  on the divider, 12 V on the h2h's R_EN; FB 0.5869 V; c3_usb's EN 3.3 V). The oracle holds every pad pair of a land to
  A7 at the larger voltage, 0.13 mm up to 15 V and 0.25 mm to 30 V; a pad on KiCad's `unconnected-(…)` net is an open
  pin, on no net. The first dry run's three false passes came from the oracle applying A7 where a voltage was
  unwritten; it was then aligned to pcbc (A7 only where both are stated) after seeing pcbc's answers. That alignment is
  void now: no voltage is unwritten, and the rule the oracle applies is the SPEC's, fixed before the repeated run.

### 30.3 The four harness fixes, each with an answer by hand (`judge/test_fixes.py`)

1. **The annular ring per axis.** KiCad's gate J1 shield, oval 1.0 × 2.1 mm with an oval slot 0.6 × 1.7: 0.2 mm on each
   axis (the old `min(size) − max(slot)` read −0.35); oval 1.2 × 2.0 with slot 0.6 × 1.0: 0.3; a round pad 1.8 with a
   1.4 × 0.6 slot: 0.2; a rect 1.7 × 2.0 with a 1.0 drill and the copper 0.1 off: 0.25; a roundrect 2.0 × 2.0 (r 0.5)
   with its hole 0.6 off each way: 0.2 − 0.1√2 = 0.058579.
2. **The pair rule on coupled sections.** Two 1.2 mm strips 0.2 mm apart for 20 mm (IPC-2141A 90.80 ohm, by hand)
   breaking out 1.0 mm apart (117.11 ohm, coupled but out of band): a 0.9 mm breakout passes (DP 0.9, DN 1.7 mm outside
   in-band sections against 2 mm, every bit of it neck); a 1.5 mm breakout fails (DN 2.3 mm), its necks 1.0 mm each,
   reported apart.
3. **Current width under the SPEC's standard and rise.** 2 A at 10 °C on a 0.9 mm track: the pour under all of it
   passes (0.781437 mm by IPC-2221B), a pour under half of it fails (1.0896 mm where none lies under, IPC-2152 bare),
   no pour fails; no stated rise is not measured.
4. **The datasheet rule under U1.** SW straight through the body: 2.9 mm, fail; its centre line 0.05 mm outside it (a
   0.3 mm track whose copper overhangs the body by 0.10 mm): pass, the rule V9 judges and the SPEC states; U1 turned a
   quarter: 1.34 mm, fail; the hot loop's GND route between U1's pad columns: 1.47 mm under the body (±0.03, the
   raster's), fail.

### 30.4 The oracle's and the generator's tests (`tests/`)

- `test_oracle.py`, 33 answers: Grover's square of tube (30.649 nH) and ring (58.869 nH, a 128-gon within 0.05 %); two
  parallel filaments (4.186471 nH); the meeting closed form against Neumann's integral (1e-4 nH); a flat square of
  0.5 mm strip against Grover with the strip's GMD (3.268 nH: three filaments within 1.5 %, one within 3.5 %); a plane's
  image lowers it; IPC-2221B and IPC-2152 at 2 A, 10 °C (0.781437, 1.0896, 0.6462 mm) and a 0.3 mm via (0.676 A); the
  scanline painter cell for cell; strips 0.05 to 1.0 mm at 0 to 90° and three sub-cell offsets read within 0.02 mm as
  the current check reads them (the widest path along the strip; worst 0.0131 mm); span exact on nm; pad gaps with A7
  and the mask dam (seven cases: A7 0.13 mm at 5 and 12 V, 0.25 mm at 19 V either side of it, an open pin on no net, a
  net with no voltage the harness's error); current pass, violated, undecided and a two-via cut (1.353 A); the
  generator's need beside a through-hole station pad in the pour's void (0.459063 mm) and an SMD one (0.540763 mm);
  under 2.9 mm and none; the pair control and `pair.geom`'s three variants on both methods.
- `test_mutate.py`, 34 answers: the seed is the Rust suite's; span.move reads 6.5, 7, 8 mm back by pad centres;
  loop.stretch moves C_IN1 by 2 mm and keeps every track end in its pads; under.sw's segment is 4 mm on B.Cu centred on
  U1; padgap.shrink reads 0.12, 0.10, 0.08 mm back by exact gaps, and grows the pads `mutations.rs` grows on all six
  buck U1 lands and all six gate-J1 lands (read from the Rust suite); the gate J1 land's nets and its 0.20 mm GND–VBUS
  gap; the pair control's 0.2 mm gap; the scorer on a hand-built table (C_pcbc 2 caught paired, a model 1 false pass
  and 2 false alarms, one mutation dropped, the kill rule; the model with no answers on one board: 2 unchecked) and
  C_pcbc's land answer (a voltage not derived: unchecked).
- `test_spec.py`, 19 answers: each board's parts are the SPEC's (no net among them); buck's 30 pad connections (the
  h2h's 28 and R_EN_BOT's); every net's voltage by hand (EN 12 × 105 / 616 = 2.0455 V, FB 5 × 13.3 / 113.3 = 0.5869 V);
  every number, station, Under body and the antenna region against the stars' text; the Under rule stated by centre
  line, hole and area; no voltage unwritten; the pair's length and vias, the coupled section, thermal and impedance,
  and the clearance between nets stated.

### 30.5 The dry run

`gate/dryrun.py` with `pcbc verify` full (the release build of this commit's tree, KiCad 10.0.6) on the twelve clean
corpus boards (buck under `buck.gate-h2h.star`, c3_usb under `c3_usb.gate-h2h-land.star`: the circuit and land they
were drawn against), the repaired controls (the pair control; the six c3_usb boards with the gate's J1 under
`c3_usb.gate.star`), and one seeded variant of each kind on every board its control passes: 53 verify runs, 34 mutated
boards, 7 minutes 17 seconds, every verify, dump and kicad-cli call under the lock (verify 2.5 s median, 3.1 s at most;
dump 0.5 s; oracle 0.8 s median, 64 s at most). Run twice with the same harness: every oracle verdict, checker answer
and mutation equal. Then the launch check (`launch.json`).

| Kind | Mutated | The oracle's violation | caught_paired | Dropped (oracle: not a violation / undecided) | Clean and control targets judged | false_pass | false_alarm | unchecked |
|---|---|---|---|---|---|---|---|---|
| span | 4 | 4 | 4 | 0 | 6 | 0 | 0 | 0 |
| current | 12 | 9 | 9 | 0 / 3 | 26 | 0 | 0 | 0 |
| inductance | 4 | 3 | 2 | 0 / 1 | 5 | 0 | 0 | 2 |
| under | 1 | 1 | 1 | 0 | 12 | 0 | 0 | 0 |
| impedance | 1 | 1 | 1 | 0 | 7 | 0 | 0 | 0 |
| pad_gap | 12 | 12 | 12 | 0 | 192 | 0 | 0 | 0 |
| **all** | **34** | **30** | **29** | **4** | **248** | **0** | **0** | **2** |

- **C_pcbc: zero false passes and zero false alarms** over 278 judged targets (the clean boards' and controls' 248, the
  mutants' 30). Five clean targets are undecided and not scored: SW's current on buck limits-r1, limits-r2 and
  pcbc-r2, pcbc-r2's 5V, and pcbc-r1's loop. The kill rule is not decided: no C_model ran.
- **The one scored mutant not caught** is buck kicad-r2's `loop.stretch` (C_IN1 3 mm out): pcbc withholds kicad-r2's
  loop on control and mutant alike (`loop.withheld`, 17.0 % of its return over no plane copper, §25.8), so it is
  unchecked, not a false pass.
- **Dropped, each logged:** `loop.stretch` k = 1 on limits-r1 (the interval straddles 2.37 nH); three `neck.narrow` at
  0.5 A on c3_usb (kicad-r2 and limits-r1 at 0.9 ×, 0.1039 mm; limits-r2 at 0.75 ×, 0.0866 mm, against 0.1155 mm):
  inside the raster's stated ±0.02 mm, which `test_oracle.py` now holds down to 0.05 mm strips (worst 0.013 mm), so
  the drops are the method's error, not its range.
- **Against the run before the check** (24 scored, 23 caught, 10 dropped): the six U1 `padgap.shrink` now all apply
  and break A7 (SW and BOOT have voltages), the six J1 ones pick the Rust suite's pads and all break, and the buck
  `neck.narrow` take the oracle's plane rule, so none is dropped as "not a violation".
- **Not applied** (the oracle's control does not pass): `under.sw` on kicad-r1, limits-r1, limits-r2, pcbc-r1 and
  pcbc-r2 (SW or the loop's route already under U1, as pcbc says: F P F F F F); `span.move` on pcbc-r1 and pcbc-r2
  (7.30 and 7.50 mm); `loop.stretch` on pcbc-r1 (undecided, [2.25, 2.75] nH) and pcbc-r2 (violated).
- **The launch check:** fast `pcbc verify` of all twelve corpus boards under the arms' specs (`buck.gate.star`,
  `c3_usb.gate.star`): no error fact located in a spec on any of them. Each is not `ok` on its own copper and parts
  only: buck 20, 37, 15, 22, 9, 9 errors (R_EN_BOT missing on each, `parity.part_missing`, the arm's to place; the
  judge's rules; hygiene), c3_usb 105, 68, 103, 91, 47, 47 (the h2h J1 where the gate's land is asked; the judge's
  rules; hygiene). The pair control's own spec states no voltage for its nets (`net.volts_not_derived`): it is scored
  on the pair's impedance only and is not an arm's spec.
- **Agreement** (`agree.md`, the clean boards): spans equal to 1 µm on all six buck boards; SW's centre line under U1
  to 1 µm (1.814, 1.830, 1.888 mm on kicad-r1, limits-r1, limits-r2), the hot loop's route under it on pcbc-r1 and
  pcbc-r2 as 2.968 and 2.926 mm by pcbc's chain and 2.354 and 2.444 mm by the raster's shortest route (two routes, one
  verdict), and the antenna fills (1.98 mm² on each layer of c3_usb limits-r1, 1.32 mm² on pcbc-r2's B.Cu); every
  current verdict the oracle decides equals pcbc's; the pair fails on all six by both (pcbc 11.8 to 21.6 mm out of the
  band, the oracle's intervals 10.0 to 24.9 mm, each above 2 mm); the hot loop: pcbc's upper bound 2.134, withheld,
  1.979, 2.024, 3.442, 3.551 nH against the oracle's [1.674, 2.143], [1.664, 2.055], [1.578, 2.115], [1.423, 2.158],
  [2.253, 2.746], [2.681, 2.947] nH; J1's h2h land fails on all six c3_usb boards by both (0.100179 and 0.099976 mm
  GND–VBUS at 5 V); every other land passes by both.

**Acceptance (§25.17, builder B, the gate):**

| Criterion | Result |
|---|---|
| the four harness fixes, each with a hand-computed answer | `judge/test_fixes.py` 17 of 17 (§30.3); the judge's own KATs 12 of 12 quick, 25 of 25 full |
| the gate SPEC rendered for buck and c3_usb, every unstated item resolved or defaulted visibly | `spec/buck/SPEC.md`, `spec/c3_usb/SPEC.md`: rise, standard, plane credit (with the through-hole void), necks, vias, station order, every net's voltage, pad gaps and the clearance between nets from them, fiducials, hygiene, the hot-loop budget, the Under rules by centre line, the pair's numbers and coupled sections, its length and vias, thermal and impedance on buck, EN's divider, J1's land and LCSC, U1.49, and what stays the arm's; `tests/test_spec.py` 19 of 19 |
| the oracle (never pcbc's code), the repaired controls, the generator, the scorer | §30.1, §30.2, §30.4 |
| a dry run on the twelve clean boards and one seeded variant per kind: no false pass for C_pcbc | 0 false passes, 0 false alarms, 29 of 30 caught paired (the 30th unchecked) |
| arms (iii) and (v) can reach `ok` | no spec error on either arm spec (`the_gate_specs_hold_no_error_of_their_own`) and none on twelve boards (the launch check) |

### 30.6 Open

- **The owner's defaults taken here** (§25.20 questions 8 and 26): buck's EN on TI's divider, J1 with no LCSC number,
  CC1 and CC2 at VBUS's 5 V as an owner preference, BOOT bounded by TI's 7 V BOOT-to-SW rating (19 V, so A7's
  0.25 mm row applies to BOOT's pads), and a Pair's sizing facts as verify's warnings. Each is the owner's to
  override.
- **The oracle's resolution drops mutants.** 0.5 A paths need 0.1155 mm, and 0.75 or 0.9 × that is inside the
  raster's ±0.02 mm; a 1 mm `loop.stretch` lands inside the loop's interval. More variants per kind, or k fixed to the
  larger edits, would score more of them; §25.16's ~380 mutated boards will lose the same share.
- **The pair's methods disagree by up to 9 %** at the corpus's tight gaps (§30.2); with no openEMS on this machine there
  is no third method to say which. Every section where it matters is `undecided` (counted both ways).
- **The loop's oracle has no measured reference:** its formulas are checked against Grover's closed forms, not a field
  solver; pcbc's own +12 to +19 % against openEMS is the only link to one.
- **Not built here:** the arms, C_model (the model-written checkers and their adapter: `score.py` reads any checker as
  `{"id|property": pass | fail | unchecked}`), and the runs of §25.16's full scale (all kinds × three variants on the
  arm outputs). `pair.geom` has no edit for a general board.
- **The oracle reads pcbc's parse of the stars** (§30.2); `tests/test_spec.py` holds what it measures against to the
  stars by hand, but a new requirement needs a new line there.
- **The harness is not under version control;** the dry run's `MANIFEST` pins the sha-256 of every file that ran (the
  judge's KAT and smoke boards excepted, as before).

### 30.7 The independent check, and what it changed

The check reran every test and the dry run from a byte copy (all identical to the commit) and found one blocker, two
major faults and nine minor ones. Each was reproduced first, then fixed with a test that fails before and passes
after; §25.10, §25.14.1, §25.16 and §25.20 (questions 8 and 26) were fixed in the same commit.
- **Blocker: no gate board could reach `ok`, on either board.** Reproduced with fast verify on buck limits-r2 and
  c3_usb limits-r2: buck carried `net.volts_not_derived` (SW, BOOT) and `part.rating_volts` (EN at 12 V over 7 V),
  c3_usb `net.volts_not_derived` (seven nets), `impedance.no_layer` and `pair.no_gap`, and the gate J1 board
  `part.registration`, each located in a spec. `pcbc check` misses the compile facts verify carries, which is why the
  stage reported two. Fixed: the gate specs state each voltage with its source (`buck_gate.star`, `c3_usb_gate.star`
  `volts()`), buck's arm spec puts EN on TI's divider, J1 has no LCSC number, and verify carries a Pair's sizing facts
  as warnings (`sizing_in_verify`). Tests: `the_gate_specs_hold_no_error_of_their_own` (fails on HEAD's code with
  `impedance.no_layer` and `pair.no_gap`, and on HEAD's specs with the buck errors too),
  `a_pairs_sizing_facts_are_warnings_in_verify` (fails on HEAD), and the dry run's launch check.
- **Major: the J1 mutants were not the Rust suite's.** The harness seeded them by `c3_usb/<arm>+gateJ1`; all six arms
  picked other pads. Now seeded by the corpus name, and `test_padgap_seeds_are_the_rust_suites` holds all 36 picks (U1
  and J1, k = 1 to 3) to the pads `mutations.rs` itself grows (read 2026-11-13 by a test printing each mutant's pad,
  then removed; under the old seed six of six J1 arms differ).
- **Major: the SPEC said "no copper" where every checker judges centre lines.** The Under requirement and the antenna
  keep-out now say what V9 and the oracle judge: a track by its centre line, a via by its hole, a fill, another
  part's pad or a drawing by its area; copper whose centre line stays outside may overhang (`test_spec.py`).
- **The SPEC's unstated items** (an unmet criterion): every net's voltage, the clearance between nets (B2's 0.1 mm
  under the fab's 0.127 mm, at every voltage here), thermal and impedance on buck (none), the pair's total length and
  via count (not limited) and its coupled section are now stated; "Pins of each part" listed every net as a part (the
  section reader ran past its heading), fixed (`test_spec.py`).
- **SW's voltage** is now stated (12 V), so 0.12 mm between U1's SW and VIN breaks A7 for both checkers; the three
  `padgap.shrink` dropped before now apply.
- **The generator's need ignored the through-hole void** (the reason the first §30.5 gave for the two dropped buck
  `neck.narrow` was wrong: those were never violations). The generator now asks the oracle's own plane rule
  (`oracle.measure.plane_under`); `test_generator_need` (0.459063 mm beside a through-hole pad in the pour's void,
  0.540763 mm beside an SMD one; the old need gave 0.540763 for both).
- **The oracle's requirements are pcbc's parse:** stated as such (§30.2, the README), and `test_spec.py` holds every
  number, station, body and region to the stars' text.
- **The coupled-section threshold had no stated kind:** the SPEC now defines it (the band's tolerance on the odd mode
  against one strip's own, an owner preference); the judge's IPC-2141A term is that same share, by its own formula
  (judge README).
- **The raster was validated from 0.15 mm only:** now from 0.05 mm, at four angles and three sub-cell offsets, read as
  the current check reads a strip (worst 0.0131 mm).
- **The A7 alignment after the first run:** void now (§30.2): every net has a voltage, and the oracle's A7 rows are
  the SPEC's, fixed before the repeated run. The run also met KiCad's `unconnected-(…)` nets, open pins, which the
  oracle now holds on no net (a test).
- **Wrong intermediate numbers in two test comments:** 42.3931 mil² (not 42.38) and 54.1250 mil² (not 54.08); the
  asserted answers were right.
- **The scorer:** a checker with no answer on a board is unchecked there (the old scorer raised `KeyError`), and
  C_pcbc's land is unchecked where a voltage or clearance was not derived (two hand cases in `test_mutate.py`).

## 31. Refutation round 6 (verify v1), as fixed

Four refuters checked HEAD `4216b5e`: an oracle written from scratch over the twelve corpus boards and three specs
(`verify-scratch/oracle-refuter/`), a false-pass hunt by board mutation (`refute-falsepass/`), a design-quality reading
(`refuter-design-quality/`) and the gate's readiness (`refuter-gate-readiness/`). Each finding below was reproduced on
`4216b5e` first, then fixed with a test that fails there and passes now, or kept with its reason. §25.3, §25.4, §25.6,
§25.8, §25.8.1, §25.9.2, §25.9.3, §25.11, §25.15.1, §25.16, §25.18, §25.20 (questions 27-29), §20, §26.2, §26.5, §27.4,
§29.1 and §29.5 were fixed in the same commit (`285faef`). The gate-readiness lens's own text reached this round cut
short; its findings are read from its reproductions (`repro/kill_cross_circuit.py`, `repro/kill_miskeyed.py`) and its
full-mode launch runs (`launchfull/`).

### 31.1 Fixed

**Blockers.**
- **`judge.edge` measured from the outline's stroke edge; KiCad and the fab measure from its centre line.** KiCad
  10.0.6's DRC on buck pcbc-r1's refill under an edge rule of 0.31 mm reads "actual 0.3005 mm" for both GND fills, and
  the fills' vertices are 0.3005 mm from the outline's centre line (checked here by a separate script on the kept
  board); pcbc said 0.2755 mm and failed eleven of twelve boards in full mode, KiCad's own refill under pcbc's own
  rules included. The outline is now its centre lines (`board::Edge`, an arc's chords swept by their sagitta only);
  the placer's half-stroke margins went with the claim (§20's bullet), and the examples' goldens moved by 25 µm. The
  ink's half stroke was wrong to go: the placer's own `silk_to_edge` rule is measured to the stroke, and §32.20 put it
  back. KAT `the_edge_is_the_outlines_centre_line_not_its_stroke` (a fill
  0.2005 mm inside a 0.1 mm stroke's line clears 0.2 mm; one 0.1995 mm inside fails at exactly 0.1995 mm);
  `the_edge_is_measured_to_an_arc_outline` now 0.074517 mm. §26.5's 0.1505 mm "arc chords" item was this half stroke.
  On the corpus, `judge.edge` is gone from every board in both modes.
- **V8 did not count a pair member's stubs.** A 10 mm or 35 mm dangling USB_DP stub passed impedance and uncoupled;
  the gate's oracle calls both violated. The uncoupled length is now the larger member's copper, its stubs included,
  outside its sections, and the impedance verdict's length out of the band starts from it
  (`a_pair_members_stub_is_uncoupled_and_other_copper_is_not_measured`: 10.000 mm, fail; the refuter's two cases fail
  at 10 and 35 mm). The corpus's pair copper outside any section is now 8.226, 7.893, 8.496, 7.641, 8.563 and 8.466 mm
  (`pair_h2h`); every pair verdict keeps its status.
- **The kill rule pooled the circuits** (gate readiness): a buck-only model catching 3 against C_pcbc's 2 on buck lost
  to C_pcbc's 5 pooled with c3_usb, a circuit it never saw. `gate/score.py` now decides it circuit by circuit (a run's
  circuit is its spec's name up to the first dot), on every circuit a model answered on; and an answer naming no target
  of its board (a model's own spelling of a requirement) is refused (`Unscorable`) instead of read as no answer, which
  scored a model's catches as unchecked. Two hand cases in `tests/test_mutate.py`.

**Majors.**
- **The gate's ESD stations by pin failed the datasheet's flow-through.** The track from U3 pad 6 to pad 1 sat in both
  links' blocks. A station's pads are now one node of the block (`links::between`), so copper between them is the
  station's (`copper_between_a_stations_pads_is_the_stations`; it fails on `4216b5e` with `judge.junction`). Under the
  gate specs USB_DP's topology goes F→P on limits-r2, pcbc-r1 and pcbc-r2 and USB_DN's on kicad-r2 and limits-r1, the
  five the refuter named; what still fails is the B-row stub. kicad-r2's flow-through legs were a 1.6 mm "section";
  they are the stations' copper now (one `pair.outside_validity` fewer per board).
- **V4's plane credit at a through-hole station pad depended on how the track was cut into legs.** Copper wholly
  within the neck's reach of such a pad now takes the plane of the hop's copper it adjoins past the reach (through
  other such copper; the credit when every such piece earns it), and the raster credits those cells alike
  (`copper_near_a_through_hole_pad_takes_the_plane_past_it`: one leg and three legs both 0.781437 mm). The refuter's
  buck pcbc-r2 with its 5V segments at 0.8 mm now passes against 0.781437 mm on both hops, as the gate SPEC states.
- **A second footprint with a Reference changed verdicts.** `parity.duplicate_reference` (E) names every footprint
  that carries it, and no verdict is judged on such a board (§25.20 question 28;
  `a_reference_on_two_footprints_judges_nothing`; the refuter's two decoys now leave Under(U1) and Path(SW) current not
  checked).
- **A proven land's mask dam ignored the board's expansion.** The dam of a footprint equal to its proven part is judged
  again with the board's mask expansion where the library's passes; `allow_soldermask_bridges` changes nothing and the
  fact says KiCad's DRC will not report it (`a_proven_lands_mask_opened_on_the_board_is_judged`: 0.418 − 2 × 0.17 =
  0.078 mm on buck limits-r1's U1; the refuter's J1 at margin 0.06 mm gives a 0.08 mm dam, an error, with and without
  the attribute). No corpus board changes.
- **A member drawn as a fill or a drawing was invisible to V8.** Sections and lengths are read on straight legs, so an
  arc, a fill or a copper drawing of a member is `pair.member_copper` (E) and the three verdicts are not checked (the
  refuter's `pair_pw1` and `pair_pw3`).
- **Full verify contradicted itself on Path current.** The run's link groups carried compile's bare `track_width`
  minimum; KiCad's answer was a free-standing error against copper V4 passed. The run's rules put no width rule on a
  model's link (`dru::width_rules` is pcbc's own copper's; `dru::group_rules` keeps layers, vias and length); V4's
  second method is the raster alone (§25.8 V4, §25.9.3). The full launch check now shows no `track_width` on any board.
- **Two neck definitions with opposite width rules.** One definition, shared by the judge and V4
  (`pcbc_judge::topology::{outside_pad, across, neck_width}`): within 1 mm of the pad and no narrower than it across
  (§25.20 question 27, which states why "no more than the pad's own width" is not read literally). The judge's KAT now
  passes a 0.6 mm neck on a 0.6 mm pad and fails a 0.5 mm one; `outside_pad` measures the length outside the union of
  a pad's pieces exactly, where V4 sampled at 1 µm and the judge took the least over pieces.
- **The run copy's neck groups were never built** (the judge with inferred links runs no neck rule). With no width
  rule on a model's link there is nothing to keep necks out of: `copy::groups` puts every single-link item in its
  `pcbc:link:` group and there is no neck group (§25.9.2).
- **Skew used an eeff outside its closed form's validity.** A section is the two members side by side, one length in
  one odd mode on both, so its time cancels from the skew whatever its eeff: the skew is now each member's copper
  outside the sections at Hammerstad–Jensen's eeff, checked inside that form's validity (`Section.eeff` is gone). The
  corpus skews keep their verdicts, P F P F F F (0.468, 9.139, 1.951, 6.190, 15.462, 19.743 ps; before 0.464, 9.138,
  1.957, 6.191, 15.462, 19.743): the sections' terms always cancelled, and the flow-through legs have left the Path
  copper.

**Minors fixed.**
- A failing clearance verdict KiCad decided now carries KiCad's numbers and items, nearest first
  (`pcbc_judge::verdicts::Clearance`; `a_clearance_item_keeps_its_numbers_and_items`, and the judge's clearance KAT).
- V9 subtracts a pad's copper only on its own layers, and holds a via under the body unless the part's pad copper
  holds its whole hole (`copper_under_a_pads_shadow_on_another_layer_is_under_the_body`: 0.700 mm of SW on B.Cu; the
  refuter's via 0.164 mm out of U1.2 now fails Under).
- A fiducial is a copper dot with its mask opening on the assembly side
  (`a_fiducial_is_a_copper_dot_on_the_assembly_side`).
- Every pad of a multi-pad pin is checked against its net (`every_pad_of_a_pin_is_on_its_net`).
- Vias whose holes meet are one barrel, by both methods (`vias_at_one_centre_are_one_barrel`; the refuter's doubled
  vias now cut 2, 1.353 A).
- A saved fill outside its zone's outline is `kicad.fill_outside` (E) and not read
  (`a_saved_fill_outside_its_zone_is_not_read`).
- §25.8.1's near-miss definition: 0.5°, not 0.001° (limits-r2's two at 0.248° and 0.2715°, measured here
  independently: 3, 0, 4, 2 near-misses).
- `hygiene::GRID` is `layout::GRID_NM`; the F.Fab cross-check's 0.1 mm is owner question 29; §26.2, §26.5, §29.1 and
  §29.5's stale lines are corrected.
- The gate's launch check runs full verify (`gate/dryrun.py`), and the SPEC states the edge's centre line, the mask dam
  with the board's expansion, unique references, stubs in the pair's length and flow-through copper as the station's.

### 31.2 Not fixed, with the reason

- **limits-r2's 0.78 mm USB_DN stub counted as link copper** (minor). The stub ends on the trunk 0.17 mm from the joint
  of two legs, and its copper overlaps the 0.3 mm leg from J1.A7 outside any joint's radius, so it is on a simple path
  of the link. Joining a piece through a point only one of the two ends at broke four inference KATs
  (`a_piece_short_of_the_pad_is_not_joined_through_it`, `lead_via_touching_trunk_outside_disc_is_no_tee`,
  `parallel_layers_are_one_link`, `shared_stub_through_vias_is_one_finding_in_any_order`) and was reverted. The skew is
  F either way; the uncoupled length now counts the stub whichever side it is on.
- **The gate's loop oracle scales inconsistently on the two pcbc boards** (minor). It is the oracle's, not pcbc's, and
  no field-solver reference exists for these geometries; its intervals stay as §30.5 gives them, and pcbc-r1's loop
  stays undecided (unscored).
- **Design-quality refactors with no defect behind them:** the blocking fact's code parsed from `not judged: [code]`,
  `decide::Limit` beside `Keep`, the land rules judged in compile and in `parity::land` under two code families, the
  root-sheet naming written four times, `pair::Section`'s two refusal fields, `record::open`'s fallback places for V7
  and V9, and `copy::without_groups` public for a test. Each is a cleanup that changes no answer; they are left for a
  round that is about structure, so this one changes only what was wrong.

### 31.3 Measured after the fixes (HEAD `285faef`, KiCad 10.0.6)

- Fast tier (`cargo test --workspace`, with the untracked `draw_scale.rs`): 605 passed, 0 failed, 39 ignored; clippy
  clean with `-D warnings`.
- Slow tier (`-p pcbc-verify --test slow --test mutations -- --ignored --test-threads=1`): 13 of 13 (the recordings
  remade first under `PCBC_RECORD=1`): the 84-run tamper suites, every KAT, and the full mutation suite with every
  control passing on KiCad's refill.
- Harness: `judge/test_fixes.py` 17 of 17, `tests/test_spec.py` 19 of 19, `tests/test_mutate.py` 36 of 36.
- The gate dry run (`gate/dryrun.py`, the release build of `285faef`; `docs/gate-2026-11/dry-run/`, its `MANIFEST`
  remade): 34 mutated boards, 30 the oracle's violations, 29 caught paired, 4 dropped (undecided), 0 false passes and
  0 false alarms over 278 judged targets, 2 unchecked (buck kicad-r2's withheld loop, control and mutant): as §30.5.
- The launch check in full mode: no error located in a spec on any of the twelve boards under the arms' specs; no
  `judge.edge` and no `track_width` on any; each board's remaining errors are its own copper, parts and silk (KiCad's
  silk checks, `parity.part_missing` R_EN_BOT, the h2h J1 where the gate's land is asked).
- The refuters' cases rerun on the fixed build: every false pass of the false-pass lens is now a fail, a fact or not
  checked (stub 10/35 mm: impedance and uncoupled fail; decoys: not checked with `parity.duplicate_reference`; mask
  dam 0.08 and −0.1 mm: `parity.pad_gap`; fill and drawing members: `pair.member_copper`; B.Cu shadow and via:
  Under fails; mask-only and back fiducials: `hygiene.fiducial`; U1.49 on 3V3: `parity.pad_net`; doubled vias: cut 2;
  fabricated fill: `kicad.fill_outside`).

### 31.4 Can the gate experiment start

Yes, on `285faef`, with the harness as `MANIFEST` pins it. Every blocker and major is fixed: the dry run keeps zero
false passes, the false-pass lens's scored false pass (the stub) is caught, the kill rule is per circuit and cannot be
fooled by a mis-keyed checker, and nothing in pcbc now puts an error on copper it passes (the edge and the link-group
widths). Arms (iii) and (v) have no spec error to meet; that a board can reach full `ok` is still shown only by every
remaining error being a board's own, not by a corpus board reaching it. The owner's defaults of §25.20 questions 27-29
are new and stand until the owner answers.

## 32. The schematic as the circuit and the physics file, as designed

Written 2026-11-18 on direction §0.9. Three designs each took one part and measured it on the twelve corpus projects:
- the physics file and `pcbc spec init`;
- reading the schematic, and parity;
- the migration of verify, compile, the CLI, the examples, the corpus, the gate and the skills.

Their prototypes, scripts and outputs are in `~/pcbc-wt/verify-scratch/physics-design/` (`physics-file/`, `sch-reader/`,
`migration/`). The merge's own checks are in `merge/`; the review's are in `refuter-physics-loss/` and
`refuter-buildability/`.
- §32.15 lists where the designs disagreed and what was chosen.
- §32.16 lists claims about the current code (at `33e82f1`) and what checking the code found.
- §32.19 lists the owner's questions, each with the default the build proceeds on.
- §32.B lists the review's findings and what each became.

### 32.0 Plugin or CLI

**pcbc stays a separate CLI.** Direction §0.9 records the decision and its four reasons. What the designs and the review
measured supports it:
- The circuit is KiCad's own netlist export of the sheets (direction §0.9), run by `kicad-cli` and cached by the
  content of the files it reads (§32.6): an export takes 0.7–1.1 s on a corpus sheet and 1.6 s on edge-v2, and every
  command after it reads the cache in 0.2–0.9 ms on a corpus sheet, 1.0–3.1 ms with the project walk every command
  makes (§32.6.4).
- Every KiCad call verify makes already runs `kicad-cli` as a separate process (`pcbc_ext::run`, called from
  `pcbc-verify/src/arbiter.rs`). That is how the project's licence rule holds: GPL tools run only as separate processes.
  pcbc running inside KiCad's process would break it.
- Every step this section adds is a command over files with an exit code: `spec init`, `spec record`, `check`,
  `compile --write-rules`, `verify --baseline`. That is what the model, a commit hook and CI call. A plugin needs a
  running KiCad, so it can be neither the CI job nor the commit gate.
- The arbiter judges a saved copy under rules rebuilt from the physics file. A plugin runs inside the editor whose
  state and loaded rules the arbiter must not trust.
- `compile --write-rules` already puts the expressible rules into KiCad's own DRC while the model edits.

A KiCad IPC-API viewer that draws verify's findings as markers (each finding carries its item's uuid and place) is a
later, optional extra. It too runs out of process: KiCad 10.0.6 ships `libkiapi` and `schemas/api.v1.schema.json`.
Nothing below needs it.

### 32.1 Sources of truth and the data flow

| File | Source of | Written by | What pcbc does with it |
|---|---|---|---|
| `<stem>.kicad_sch` and its sub-sheets | the circuit: each part's Reference, Value, Footprint, `MPN`, `LCSC`, Manufacturer, DNP and BOM flags; the nets and their names; the no-connect flags. Also the drawing. | the model | exported by KiCad (`kicad-cli sch export netlist`) and read from that export by every command (§32.6); pcbc reads a sheet itself only for the sub-sheets it names |
| `<stem>.physics.star` and what it loads | the requirements, the fab profile and stackup, the environment; the netlist record | `pcbc spec init` once, then the model and the owner, through `pcbc spec set`, `add` and `remove` in the top file (§34.3.4); `pcbc spec record` rewrites the record only | loaded, resolved against the sheet, checked, compiled |
| `components/**/part.star` beside the physics file | the parts: the proven symbol, footprint and 3D model, pin roles, ratings, the needs of their pins, each with its source; the LCSC registration | the model (pcba-parts skill) or the owner | loaded by `pcbc_lang::load_library`; bound to the sheet's symbols by (MPN, footprint name) |
| `<stem>.kicad_pcb` | placement, copper, zones, outline, rule areas | the model | judged (§25.8); read by `verify` only |
| `<stem>.kicad_pro`, `<stem>.kicad_dru` | nothing: derived rules, net classes, severities | the owner; `pcbc compile --write-rules` writes only pcbc's namespace in them (§34.5): one delimited block of the `.kicad_dru`, the `pcbc:*` classes and patterns, and each fab minimum and DRC severity the project holds laxer | read to report drift (of the namespace alone) and to keep compiled rules from lowering the owner's classes, board minimum and rules |
| `<project>/.pcbc/verify/` | nothing: records | `pcbc verify` | read back only as a `--baseline` file |
| `<project>/.pcbc/rules.last`, `.pcbc/compile/limits.md` | nothing: the sha of the block compile last wrote; what the physics compiled to | `pcbc compile --write-rules` | `rules.last` read by compile to know a block changed outside pcbc (`rules.block_changed`) |
| `<project>/.pcbc/circuit.net` | nothing: KiCad's export, cached | any command that reads the circuit | read back by fast commands only, while its key is the files' and KiCad's now and its digest holds; the arbiter never reads it (§32.6.3, §32.8) |

```
<stem>.kicad_sch ─ kicad-cli sch export netlist (cached) ─ circuit::read ─► Circuit (parts and their flags, pins,
                                                     nets by KiCad's names) + sch.* facts
<stem>.physics.star ─ load_physics ─► Physics (net statements, requirements, Board, record) + load.*, lang.*, spec.gap
components/**/part.star ─ load_library ─► Library (entries, each proven at load) + part.*
  assemble(Circuit, Physics, Library) ─► Design of the fitted circuit + binding facts (part.*, spec.*, net.*, pin.*)
  record::compare(record, Circuit) ─► spec.netlist_changed, spec.net_renamed, spec.no_record
  check(Design), compile(Design) ─► facts, verdicts (ratings, circuit needs), Compiled
<stem>.kicad_pcb ─ pcb::read ─► KicadBoard                                      (verify)
  parity: circuit ↔ board (§32.7) → scene → links::infer → V1–V10              (§25.5–§25.8, unchanged)
  full: run copy → kicad-cli netlist (the arbiter's own circuit), ERC, DRC with parity and refill → judged again
```

Three writers touch the physics file, all through `edit.rs` (§32.2.7): `spec init` (once, when it does not exist),
`spec record` (the record statement's bytes), and `spec set|add|remove` (one field or one statement, each against the
closure it read, §34.3.4), the window's writes among them. `compile --write-rules` stays pcbc's only write into the
KiCad project.

### 32.2 The physics file

#### 32.2.1 Name, place and language

- **Name.** `<stem>.physics.star`, beside `<stem>.kicad_pro`. It is found by the project's stem, as KiCad finds its own
  files, so two projects in one folder never share one.
- **Commands take the project.** `<project>` is a directory holding one `.kicad_pro`, or the `.kicad_pro`. `--physics F`
  names another file. The corpus needs it: several physics files judge one project directory.
- **Language.** It is Starlark, as board.star was: `load()`, helper functions and `@pcbc//` work unchanged. A loaded file
  defines values and functions; statements stand in the top file or in functions it calls.

#### 32.2.2 Statements

Each net the sheet names is stated exactly once, by `Ground`, `Rail` or `Net`; an unlabelled net is stated by nobody
(§32.2.3). Every other statement is a requirement on a subject, a board fact, a value, or the record. Required
fields are in bold. The fields of the requirement statements are today's (`crates/pcbc-lang/src/table.rs`).

| Statement | Positional | Named fields | What it is |
|---|---|---|---|
| `Ground` | nets, one or more | none | the 0 V its domain is measured from |
| `Rail` | net | **nominal** (V), **tol_pct** (0 to 100: the gate files' 0 reads the nominal as the top, question 10); peak; ripple_mv, transient_mv, step_a, step_ns (each `rail.partial` W when absent); source | the net is a supply. Spacing uses nominal plus tolerance, or peak where it is higher. A GAP tolerance leaves it judged at its nominal (§32.2.6) |
| `Net` | nets, one or more | **kind** (signal, switch, analog); volts, rise_ps, pf_max, span_mm, noise_mv; source | today's `NetReq`, carrying the kind the declaration held |
| `Board` | none | **fab**; ambient_c, pollution_degree, overvoltage_category, altitude_m, coated, width_standard, source | the fab profile and the environment |
| `Plane` | net, layer | none | a net poured on a copper layer |
| `Angles` | none | **extra**; source (`copper.no_source` W) | moves here from the layout vocabulary, as §25.12 says |
| `Bridge` | a, b | **at**; kind (short, cap, bead, off_board); why (`bridge.off_board` E when off_board) | the one point two grounds are tied; held against the sheet |
| `Path` | net, stations (two or more `REF.PIN`, in feed order) | amps; temp_rise_c (`path.no_temp_rise` E when amps is given); vias, vias_max, layers, em_layers, reference, z_se_ohm, z_tol_pct (`path.no_tolerance` W), length_mm, sense, source | unchanged |
| `Pair` | p, n | z_diff_ohm (`pair.no_impedance` E), z_tol_pct (W), skew_ps (W), uncoupled_mm (W), gap_mm (`pair.no_gap` E where the profile has no row), layers, em_layers, reference, length_mm, vias_max, source | unchanged |
| `Bus` | nets, two or more | clock_hz, skew_ps (`bus.no_skew` W), length_mm, source | unchanged |
| `Loop` | pads, three or more | max_nh (`loop.no_budget` W), source | unchanged |
| `Thermal` | pad | **watts**; rise_c (`thermal.no_rise` W unless tj_max_c is given), tj_max_c, source | unchanged |
| `KeepAway` | victim, aggressor | **mm**; source | unchanged |
| `Under` | part | nets, routes, layers, body (`under.no_body` W without region), region, source | unchanged |
| `Isolation` | none | **a**, **b**, **volts**, **volts_rms**, **insulation**; source | unchanged |
| `Fab`, `Copper`, `Dielectric` | none | unchanged | values, from `@pcbc//fab/…` or a local file |
| `Netlist` | none | **nets**, **parts**, **flags** | the record (§32.5); written only by `spec init` and `spec record`, in the top file only |
| `Component` | none | unchanged, plus `tol_pct`, `pin_reaches_v`, `pin_regulates_v`, `driven_pins`, `needs_source` | part.star only (§32.3) |

- **The physics table.** The physics file is evaluated against its own statement table, `pcbc_lang::physics`, with its
  own globals and loader (`load_physics`). Its roles are `Net` (Ground, Rail, Net), `Requirement`, `Board`, `Value`,
  `PartFile` and `Record`; it has no circuit, schematic or layout role. The requirement statements' entries are shared
  `Stmt` constants. No file is evaluated against two tables but a value file: one whose statements are only the value
  builders `Fab`, `Copper` and `Dielectric`, one `Stmt` each in both tables, so it means the same under either
  (`@pcbc//fab/*.star`, and the corpus's frozen `h2h_2026_11.star`, which its board.star files and its physics files
  both load: `the_files_both_tables_read_are_value_files`). `Net` has its physics meaning only in this table.
- **`Net`.** A `Net` that states only a kind is a net statement, not an empty requirement: it makes no requirement,
  so it raises no `spec.empty` and has no id. A `Net` that writes a number is one requirement per net it names, id
  `Net(X)`, its verdicts planned as `NetReq`'s are today: a property only when its field is written
  (`pcbc_check::verdicts::plan`). A requirement's id is its statement's own name and its subject's key.
- **`Rail` and `Ground`.** `Rail` declares a supply (`NetKind::Power`) and is the requirement `Rail(X)`; `Ground` sets
  `NetKind::Ground`. `NetKind` already is {Signal, Power, Ground, Switch, Analog}; it gains `Unlabelled`, the kind of
  a net the sheet does not name (§32.2.3), and `Owed`, the kind of a net the sheet names whose kind is GAP or that no
  statement states (`net.unstated`): its voltage is not derived.
- **A statement that does not bind** (its fact `lang.*`) still states its nets, so none is `net.unstated` a second
  time.
- **`Bridge`** moves from the circuit to the requirements. It states where two grounds are tied, and check holds that
  against the sheet.

#### 32.2.3 Naming nets

Nets are named exactly as KiCad names them, with no rewriting (question 3).

| On the sheet | The net's name |
|---|---|
| a global label; a power symbol | the label's text; the power symbol's Value: `SW`, `GND`, `+5V` |
| a local label on the root sheet | `/SW` |
| a local label on a sub-sheet | `/power/VOUT` |
| text markup | as written: `~{RESET}` |
| no label | KiCad's own: `Net-(R1-Pad2)`; a pin alone, `unconnected-(U1-NC-Pad4)` |

- This is the name KiCad's `.kicad_dru` conditions and net-class patterns match, so the compiled rules use it as it
  stands. The root-`/` mapping goes from all five places it is written today (§32.16 row 2).
- **A KiCad-made name is no subject.** A statement naming a `Net-(…)` or `unconnected-(…)` net is `spec.auto_net` (E).
  Such a name is made from a reference and a pin, so re-annotating the sheet renames the net. "A statement" is every
  one that names a net: the requirements, `Bridge` and `Plane` alike (`a_plane_names_its_net_as_kicad_does`), and a
  statement `assemble` refuses is not judged again in board.star's words (`plane.unknown_net`, `bridge.no_part`).
- **An unlabelled net is stated by nobody** (question 4).
  - `net.unstated` does not apply to it, and `spec init` writes no statement for it.
  - Its kind is `NetKind::Unlabelled`. It carries no requirement, and its voltage is derived from its parts as a signal
    net's is, with every premise of `voltage.rs` checked.
  - Where a premise fails (a connector on it, a capacitor to a net that moves, an inductor on a pin a part drives),
    it is `net.volts_not_derived`. Stating its kind or its volts then needs a label on the sheet.
  - The record still holds its pins (§32.5), so a change to it is drift.
- **Measured.**
  - 8 of 12 corpus sheets use global labels. The 4 pcbc-arm sheets use root local labels: `/SW`, `/FB`, `/BOOT`,
    `/EN` on buck, and 8 nets on c3_usb.
  - None of the 12 has a multi-pin `Net-(…)` net. Among the real projects: edge-v1 65 of 243, stepperservo 36 of 83,
    TEC 35 of 105, ds2-kicad 8 of 25, edge-v2 none of 268 (KiCad's netlists, `sch-reader/iso/`,
    `refuter-buildability/iso/tec/`).
- **A name that misses** is `spec.unknown_net` (E). The fact lists the sheet's nets whose name ends in the one written:
  `Net("SW"): the sheet has no net SW; its nets ending in SW: /SW`.

#### 32.2.4 Naming pins

A pin is `REF.PIN`, split at the first dot (a reference holds none). PIN is a pin name or a pin number of the sheet's
embedded symbol, which binding holds equal to the part entry's symbol (§32.3.2). Resolution is today's
`Design::station_pin` and `station_pads`:
- **A name** names that pin and every pad it lands on. `U1.GND` is one `Pin` of the part model, holding 22 pins' pads.
- **A number** names the pads with that number. `U1.49` is 9 pads, one station node.
- **A token that is one pin's name and another pin's number** is `spec.ambiguous_pin` (E).
- **A station on another net than its Path's** is `spec.pad_net` (E).
- **A part, pin or station of a part outside the fitted circuit** (DNP, out of the BOM, not on the board; §32.3.2) is
  `spec.not_fitted` (E).

Pin names come from the export's `libparts` (the sheet's embedded symbol), never from a node's `pinfunction`: KiCad
writes that as `NAME_NUMBER` (`BOOT_6`, `1_1`), and as the chosen function's name for a pin set to an alternate.

#### 32.2.5 Sources

Sources are §0.7's, with the per-field citation made exact (`pcbc_model::cite`, stage E):
- one `source=` per statement: the statement's part, then a segment per field it cites on its own,
  `"<statement part>; <field>: <text>"`. A segment starts at the text's start or after a `;`, at one of the statement's
  named fields and a colon, and runs to the next segment or the end; a `;` inside a citation that no field name follows
  stays in it (§32.A.2's `max_nh`);
- a field's number is cited by its last segment (an earlier one is superseded), else by the statement's part; a
  segment with no text (`"…; nominal:"`) cites nothing, and the statement's part no longer covers the field (`spec set`
  writes one, §34.3.4);
- a number no segment and no statement part cites is `spec.no_source` (W), which names each such field;
- the fab profile keeps its `cite={}`.

#### 32.2.6 GAP

`GAP` is a board value, beside the fab profiles. It is the one spelling of "required, owed, not yet decided".
- **Where it may stand.** Only in a required named field of a net, requirement or board statement (`Need::Required`)
  whose value is a number, a word or a fab profile (`Ty::admits_gap`): Rail's `nominal` and `tol_pct`, Net's `kind`,
  Board's `fab`, Thermal's `watts`, KeepAway's `mm`, Isolation's `volts`, `volts_rms` and `insulation`
  (`pcbc_lang::physics::gap_fields`). Isolation's `a` and `b` name nets, and Bridge's `at` a part, so neither takes
  it (the rule below). Anywhere else it is `lang.type` (E). The model holds it as owed, never as a number: the field
  is absent, `Physics.gaps` names it, and a Net's kind is `NetKind::Owed`.
- **A field whose absence already has a fact** is owed by leaving it out (`temp_rise_c` → `path.no_temp_rise`, `max_nh`
  → `loop.no_budget`). GAP exists only where a field may not be absent.
- **Never a subject.** GAP never stands for a net, a pin or a part.
- **No operations.** Arithmetic on it is Starlark's own error, `load.eval`, at its line.
- **Each GAP gives one `spec.gap` (E) per subject it leaves open** (`Net("BOOT", "EN", kind = GAP)` gives two),
  emitted by `load_physics`. The fact names the statement, the field, the line, and what it stops, and is its
  requirement's own: each property it stops ends in a verdict not judged at stage `spec`, naming the `spec.gap`
  (`pcbc_check::verdicts::stopped_by`; `a_gap_ends_each_verdict_it_stops_in_its_own_fact`). A property whose own field
  is GAP has that verdict where an absent field would have none; a property the GAP does not reach is judged as ever.

  | GAP | The properties it stops |
  |---|---|
  | Rail's `nominal` | every property of the rail: clearance, tolerance, ripple, transient |
  | Rail's `tol_pct` | its clearance (sized from the bound) and its tolerance |
  | Thermal's `watts` | its thermal |
  | KeepAway's `mm` | its separation |
  | Isolation's `volts`, `volts_rms`; `insulation` | its clearance, its creepage; both |
  | Net's `kind` | none: it stops the derivation of the net's voltage, and a Net's clearance is the `volts=` it writes |
  | Board's `fab` | none by verdict: compile does not run |
- **What each GAP stops.**
  - `kind = GAP`: the net's voltage is not derived.
  - `nominal = GAP`: the rail has no voltage, and nothing that reads it is judged.
  - `tol_pct = GAP`: the rail's highest voltage is unknown, but the rail surely stands at its nominal. Compile holds
    the rail with a certain range, [0, nominal], and no bound (§32.9).
    - A rating is failed by what the circuit surely reaches, so a rating the nominal already exceeds fails
      (`part.rating_volts`). One within it is `part.rating_not_checked`, since only a bound passes a rating.
    - Spacing is sized from the bound, so no clearance is derived from the rail. At the corpus's voltages IPC-2221C B2
      asks 0.1 mm at the nominal, under the fab profile's 0.127 mm minimum, which the profile's own rules hold either
      way.
    - Example: `Rail("VIN") tol_pct is GAP: VIN's highest voltage is not derived; ratings are judged at its nominal
      12 V, and no clearance is sized from it`.
  - `fab = GAP`: compile does not run.
- `net.volts_not_derived` is not repeated for a net whose GAP already names the cause.
- **Under `--baseline`.** A circuit edit that takes a pin past its rating at the nominal is a new `part.rating_volts`,
  so it is a regression even while the tolerance is owed.

#### 32.2.7 What the language loses

All of this is removed at M8 (§32.14). Until then the board table, its loaders and their callers stay as they are, so
every stage builds and tests green.
- **Statements:**
  - `Net` as a declaration, `Power`, `part`, `Resistor`, `Capacitor`, `NetReq` (now `Net`), and the `NC` value;
  - every `Sch*` statement;
  - `Place`, `Keepout`, `Outline`, `Fiducial`, `Ref`, `SilkCircle`, `SilkPoly`, `Track`, `Via`.

  None is in the physics table, so calling one in a physics file is Starlark's unknown-name error (`load.eval`).
- **The `DROPPED` table** and `lang.dropped`; the six role codes `lang.schematic_in_board` … `lang.schematic_in_layout`.
- **`elsewhere` entries that only map a keyword the Python language had:** `wire_mm`, `P1`, `P2`, `max_mm`, `match_mm`,
  `loop_mm2`, `class_name`. Entries that keep one home per property stay (`amps` → "a Path's"). Board's `size_mm`,
  `width` and `height` now say the outline is the board's Edge.Cuts.
- **Loaders:** `load_board`, `load_schematic`, `load_layout`, `layout_from_text`, and `load_part`'s evaluation of a
  board line (`load_library` replaces it, §32.3.2).
- **`edit.rs` stays, generalized** (M3, E). It finds each top-level call's extent with Starlark's own parser
  (`edit::all_calls`, `edit::calls`), with its line and column as the loader's spans count them and each argument's
  extent, its value's extent (parentheses included), its form (a literal, a name, an expression) and, for a `+` chain,
  its operands and each string literal's text; and splices bytes (`edit::splice`, `splice_all`, `put_call`), keeping
  every other byte. `spec record` uses it to find `Netlist(…)`; `spec set` sets one field with §34.3.4's citation rule
  (`set_field`), `spec add` appends one statement (`append_statement`), `spec remove` cuts one with its line (`cut`).
  Its copper-only parts (`CopperStatement`, `remove_statements`, `append_lines`) go with draw and rip; they read the same
  walk of the top-level calls.
- **`Component` stays**, for part.star only, with three changes:
  - it gains `tol_pct`. `PartDef.ratings.tol_pct` already exists; today only `Resistor()` sets it;
  - it gains the pin needs (§32.3.4): `pin_reaches_v`, `pin_regulates_v`, `driven_pins`, with `needs_source`;
  - its `symbol=` and `footprint=` may both name `@pcbc//symbols/…` and `@pcbc//footprints/…`, the vendored KiCad
    files the generic-passive builder reads today. Today they name only files in the part directory. Naming one from
    `@pcbc//` and the other from the part directory is `lang.type` (E).

### 32.3 Parts: where their data lives, how they bind, what proves them

#### 32.3.1 Where each datum lives

| Datum | Lives in |
|---|---|
| Reference, Value, Footprint, `MPN`, `LCSC`, Manufacturer; DNP, BOM and board flags | the sheet's symbol fields: the sheet is the circuit |
| the proven pair (`.kicad_sym`, `.kicad_mod`, `.step`), the pin→pad map, the LCSC registration, `device`, `pin_roles`, ratings (`volts_max`, `pin_volts_max`, `amps_max`, `watts_max`, `tol_pct`) with `ratings_source`, pin needs with `needs_source`, `optional_pins`, `symmetric`, `spice_model`, `body_mm`, `value` | `components/**/part.star` beside the physics file (the examples and the corpus use `<Mfr>/<MPN>/`; the corpus also has `HRO/TYPE-C-31-M-12-KiCad/`) |
| datasheet layout rules on a placed part (`Under`, `Thermal`) | the physics file: they are requirements on a placed part |

#### 32.3.2 Loading and binding

**Loading.** `pcbc_lang::load_library(dir) -> Library` evaluates every `components/**/part.star` under `dir`, in path
order, in `Mode::Part`: the code the `part()` builtin runs today, called directly. `Library { parts: Vec<PartDef>,
facts, reads }` lives in pcbc-model, as does `Physics`, what `load_physics` gives. A directory's name means nothing; an
entry is found by its key. `assemble` takes the loaded `Library`, so pcbc-check gains only a pcbc-kicad dependency
(for `Circuit`). A `part.star` that does not evaluate is `part.load` on its file.

**`pcbc_check::assemble::assemble(&Circuit, &Physics, &Library) -> Design`** makes the design of the fitted circuit,
every fact of the circuit, the physics file, the library and the binding in its `load_facts`;
`pcbc_check::check_project` assembles, compares the record (§32.5) and checks the design (§32.4). A physics file that
stopped loading is a prefix of itself: assemble then adds nothing of its own and the record is not compared, as a
board that stops reports only what stopped it.
- **The design** holds every library entry (each proven, placed or not: `part.registration` and `part.no_3d` follow the
  library, §32.11.2 item 9), an instance per fitted part, and every net of the sheet by KiCad's name with its
  statement's kind, `Unlabelled` for KiCad's names, or `Owed`.
- **An instance** is bound to its entry, or to none when the part is unbound. Its pins are the entry's pin names (a
  pin holds all its pads), or for an unbound part the sheet symbol's names; a pin alone on KiCad's
  `unconnected-(…)` net is open and bound to no net; its no-connect flags are its `no_connect` pins.

**Which symbols are what.** The circuit is KiCad's export (§32.6), which holds no power or flag symbol and no symbol
marked not on board.
- **A part** is any symbol of the export with at least one pin. Every part is recorded (§32.5), wired or not.
- **A symbol with no pin** (a mounting hole, a fiducial) is not a part: it is not bound and not recorded. Parity matches
  it to its footprint.
- **The BOM parts** are the parts in the BOM (`in_bom yes`). Every BOM part binds to exactly one entry, DNP included,
  since its land is on the board and V2 proves it. A part out of the BOM binds no entry.
- **The fitted circuit** is the BOM parts that are not DNP. Voltage derivation, ratings, the circuit needs, and every
  station, pad and part a requirement names see only it. A requirement naming a part outside it is `spec.not_fitted`
  (E). The pins of a part outside it still sit on their nets, as pins of no device.
- **A part marked not on board** is in no export, so it is absent from the circuit: a requirement naming it, or one of
  its pins, resolves as an unknown name does (`spec.unknown_part`, `spec.unknown_pad`), and its pins are on no net.
- **Measured** on the 12 corpus sheets and the 6 real projects: no symbol sets DNP or `on_board no`. Every `in_bom no`
  symbol is a mounting hole or a fiducial: buck kicad-r1's 4 holes and 3 fiducials and TEC's 4 holes have no pin;
  stepperservo's 6 `MountingHole_Pad` symbols have one pin each.

**The key.** The `MPN` field, and the Footprint field's name after the library nickname. The nickname is not part of
it: the same land is `buck:SOT-23-6_…` on one arm and `e:SOT-23-6_…` on another.
- **Why (MPN, footprint), not MPN or LCSC alone.**
  - The corpus has two entries with one MPN, `TYPE-C-31-M-12`, on two lands: the h2h's `USB-C_SMD-TYPE-C-31-M-12_1`
    and KiCad's `USB_C_Receptacle_HRO_TYPE-C-31-M-12`.
  - An LCSC number is optional per part (§0.7), and the gate's J1 has none (§25.20 question 8).
- **Generic passives bind the same way** (question 8). Each MPN gets one small entry: `device="resistor"` or
  `"capacitor"`, `value`, `tol_pct` and ratings where its datasheet gives them, and the vendored `@pcbc//` symbol and
  land. An entry on `@pcbc//` files is `PartKind::Passive`, as `Resistor()` and `Capacitor()` are today: its land is
  proven as the vendored land, and its 3D model is KiCad's library model, outside the part directory and outside the
  proof (no `part.no_3d`, as today's generic passives give none). The corpus needs 12 (§32.11.2), the examples 24
  (§32.11.1).
- **What the instance takes from the circuit:** its reference; its Value (a resistor's or capacitor's read as a quantity
  by today's `passive_value`, which moves from pcbc-lang into `pcbc_model::num`, where both `assemble` and the board
  path's `Resistor()` read it until M8); each pin's net; its no-connect flags. Its DNP and BOM flags, fields, uuid path
  and sheet file are the circuit's part's, which assemble reads; `Instance` gains them at M8 (§32.14).
- **Pins of one name.** pcbc's part model keys a pin by name: one `Pin` holds all its pads, and `part.pin_name_units`
  already refuses a name drawn on several units. A sheet that puts pins of one name on different nets is
  `part.pin_split` (E), because the model cannot hold it. A pin alone on KiCad's `unconnected-(…)` net is open, on no
  net, so a module's NC pins, each KiCad's own net, are one open pin; a number on two nets is
  `sch.pin_on_two_nets`'s and not counted again. The names are the entry's for a bound part, the sheet symbol's
  otherwise.
- **One pin on two nets.** KiCad's export can put one (reference, number) on two nets: a pin a symbol's units share,
  wired apart in two units, or one number drawn at two points of a unit. A pad is on one net, so the circuit refuses it
  (`sch.pin_on_two_nets`, E, §32.6.3), and every verdict on that part is not checked.

| Condition | Fact |
|---|---|
| No entry matches (MPN, footprint), or the MPN or Footprint field is empty | `part.unbound` (E), naming what the symbol carries |
| Two entries match | `part.ambiguous` (E) |
| The sheet's embedded symbol pins (number, name, electrical type) differ from the entry's `.kicad_sym` | `part.symbol_differs` (E), one per part naming each pin that differs; a name `~` is no name, as the export writes it. The circuit's part carries the export's `libparts` pins (`circuit::Part::symbol`), placed or not. Measured equal for every bound part of the 8 global-label sheets and the 2 given circuits (M2). Once the symbol comes from the sheet, nothing else holds the pin→pad map: the arbiter ignores KiCad's `lib_symbol_mismatch`, having no library tables. |
| The entry states `value=` and the sheet's Value differs (a resistor's or capacitor's entry is compared as a quantity, so `100n` equals `100nF`; any other as text). Quantities are equal exactly: `passive_value` reads each decimal correctly rounded, so one quantity written two ways is one number, and no tolerance is applied (`a_passive_value_equal_only_as_the_same_quantity`) | `part.value_differs` (E) |
| The sheet carries an `LCSC` field, not empty, that differs from the entry's `lcsc` (or the entry has none) | `part.lcsc_differs` (E). A sheet with no `LCSC` field (buck kicad-r1's `LCSC Part`) is not compared: the BOM takes LCSC from the entry |
| A placed SMT part's entry has no `lcsc` | `part.lcsc` (N), unchanged |
| A placed symbol spells a BOM field another way (`LCSC Part`, `Mpn`) | `sch.field_name` (W), one per symbol; the field is not read. The export's fields are the placed symbols' own; the `lib_symbols` cache is never read for fields. |
| The reference does not start with the entry's prefix | `instance.prefix` (E), unchanged |

**Measured** (placed symbols only; `refuter-buildability/fields.py`, re-run):
- buck kicad-r1, limits-r1 and limits-r2 spell `LCSC Part` on all 12 placed parts; c3_usb kicad-r2 on all 19. buck
  kicad-r2 and c3_usb kicad-r1, limits-r1 and limits-r2 spell `LCSC` on every placed part. The other `LCSC Part`
  counts once quoted (15 on buck kicad-r1, 6 on c3_usb kicad-r1) included the cache, where easyeda2kicad writes
  `LCSC Part` into its symbols.
- The 4 pcbc-arm sheets carry no Footprint, `MPN` or `LCSC` on any placed symbol, so every part there is
  `part.unbound`.
- Among the real projects only edge-v2 carries `MPN` (and `LCSC`) on every part (313). edge-v1, ds2-kicad and
  stepperservo carry `LCSC` but no `MPN`; TEC carries neither, and ds2-pcbc (a pcbc-emitted sheet) carries no Footprint
  either. So every part there is `part.unbound` until its sheet gains the fields (question 9).

**On an unbound part,** everything that reads its entry is not checked, never passed: V2, its ratings, its needs, and
its pin roles in voltage derivation. A requirement naming a part with no entry (`part.unbound` or `part.ambiguous`) in
a station, pad, draw, route or subject is unresolved: each of its verdicts is not judged, naming that fact, and nothing
is derived for it, since only the entry maps its pins to pads (`a_requirement_on_an_unbound_part_is_not_judged`). The
rules that read pads through the entry (`thermal.pin_of_many_pads`, `loop.station_many_pads`, …) judge it once it
binds.

#### 32.3.3 Proving

Proving is unchanged (`pcbc_check::library`): the entry's pin→pad map, its pads, its 3D model, and its JLC
registration. So is V2's land check (`parity::land`), which is what finds J1's 0.10 mm gap.

#### 32.3.4 Circuit sanity

- **Ratings and voltages.** Compile's `voltage` and `ratings` run on the Design of the fitted circuit: ratings,
  tolerance, pin roles and needs come from the entry; values and flags from the sheet.
- **The TPS54202 EN case: one physics file, two sheets, and a DNP.**
  - On the h2h sheet (R_EN 100k from VIN to EN), EN reaches 12 V against `pin_volts_max EN 7`: `part.rating_volts`
    (E). This holds under the as-written file too: a GAP tolerance leaves VIN surely at its nominal 12 V (§32.2.6).
  - On the gate's sheet (R_EN 511k, R_EN_BOT 105k), EN is 12 × 105 / 616 = 2.0455 V at nominal values. At most it is
    2.080 V, at the resistors' ±1 % corners. That is a pass.
  - Those tolerances now come from the two resistors' entries, not from `Resistor(tol_pct=)` calls. Compile bounds the
    divider at their corners, as `voltage.rs` does today.
  - On the gate's sheet with R_EN_BOT marked DNP, the fitted circuit has R_EN alone from VIN into EN: 12 V,
    `part.rating_volts`. Measured on buck kicad-r1 with R_EN marked DNP: KiCad's netlist pins are byte-equal to the
    base sheet's (the netlist only gains a `dnp` property) and ERC is unchanged, so only the flag tells the two apart.
- **Open pins.** `pin.unbound` (E) keeps its meaning and is read from the sheet. It fires on a pin of a fitted part
  that is on no net of two or more pins (KiCad's `unconnected-(…)`), when either holds:
  - the pin has no KiCad no-connect flag (the netlist's `+no_connect` pin type) and its entry does not let it float
    (an NC/DNC name, the `no_connect` type, or `optional_pins`);
  - the part is a two-terminal device (resistor, capacitor, inductor, bead, fuse, thermistor, switch, jumper, diode,
    LED, crystal), flag or not. Such a part does its work between its two pins, so with one open it does nothing.
  - KiCad's no-connect flag is what `NC` was. The export marks it only on a pin alone on its net, and never on a pin
    whose type is `no_connect`, which may float by its type anyway (§32.6.2). Measured: each c3_usb kicad and limits
    sheet flags 28 pins, all on U1 (14 NC, 11 unused GPIOs), U2 (NC) and J1 (SBU1, SBU2); none is on a two-terminal
    part.
- **Circuit needs.** Stage M5, before the deletion at M8 (question 14). An entry states what some of its pins need
  from the circuit, with `needs_source`. Needs are judged on the fitted circuit at rest: every switch open.

  | Field | What it states | Fact when the circuit cannot meet it | |---|---|---| | `pin_reaches_v = {pin: volts}` | the
  pin must be able to reach the voltage: an enable's or a strap's high threshold | `circuit.strap` (E): the net's bound
  stays below it. A pass needs a certain range reaching it. | | `pin_regulates_v = {pin: (lo, hi)}` | the part holds the
  pin's net in the range: a regulator's feedback reference | `circuit.setpoint` (E): derived with every rail at its
  nominal and each resistor at its tolerance corners, the net never meets the range | | `driven_pins = (pin, …)` | the
  pin must not float | `circuit.floating` (E): the net has no DC path to any source |

  - A need the derivation cannot judge (a connector on the net, a resistor without `tol_pct` in a regulating divider, a
    pin that may drive on the net) is `circuit.not_checked` (W), naming what is missing.
  - A pin that fails `driven_pins` has its other needs left unjudged, with no second fact.
  - A need is a verdict keyed `Need(U1.EN)`, so the baseline compares it as it compares any verdict.
  - `spec record` cannot clear one: only a change to the circuit or to the entry's sourced data can.
  - **The corpus entries.**
    - TPS54202: `pin_regulates_v={"FB": (0.581, 0.611)}`, from SLVSD26C §5.5 (VFB 0.581 / 0.596 / 0.611 V, the
      figure the buck example already cites). `pin_reaches_v` on EN takes §5.5's EN rising threshold, at its maximum,
      read from the datasheet at M5. EN is not in `driven_pins`: the converter's EN may float.
    - ESP32-C3-MINI-1: `driven_pins=("EN",)` and `pin_reaches_v` on EN at the datasheet's high input level, read at
      M5. IO9's boot strap is not stated: IO9 may drive once the chip runs, so its net has no certain range, and the
      need could only be `circuit.not_checked`.
    - The examples' copies of these two entries take the same needs at M6.
  - **Worked.** The buck divider (100k over 13.3k, ±1 %, 5V at its nominal) puts FB in [0.5767, 0.5974] V, which meets
    [0.581, 0.611]: the divider sets 5V to [4.863, 5.298] V, which holds 5 V. With FB on 5V, FB is [5, 5]:
    `circuit.setpoint`.
- **Unchanged:** `grounds.*` and `bridge.*`.
- **Retired:**
  - `instance.reference`, `instance.pin_value`, `instance.pin_twice`, `instance.pin_spelling`, `pin.unknown`,
    `net.undeclared`, `net.unused`: they judged board.star's call syntax;
  - `net.volts_on_rail`, `net.ground_volts`, `rail.not_power`, `rail.missing`: a net is stated once, as Ground, Rail or
    Net, so the grammar makes each impossible;
  - `part.passive_mismatch`: now `part.ambiguous`.

#### 32.3.5 What the circuit's second copy caught, and what stands in for it

Today board.star states the circuit, and verify finds a board that strays from it. In §32 the sheet is the circuit, so
a wrong sheet, with a board updated from it, agrees with itself. §0.9 names the stand-ins: ERC, the circuit sanity
checks, and the record's diff. Measured on mutated copies of buck kicad-r1 (kicad-cli 10.0.6,
`refuter-physics-loss/erc/`): ERC gives 12 `pin_to_pin` warnings and no error on the base sheet and on every mutation.
Every EasyEDA pin is `unspecified`, so ERC has no power or output conflict to find.

| Edit (the board updated from the sheet) | KiCad | Today | §32, record not yet rewritten | §32 after `spec record`, the vanished net's statement deleted | From stage |
|---|---|---|---|---|---|
| EN tied to GND (both `EN` labels renamed `GND`) | netlist: U1.5 and R_EN.2 on GND; ERC as base | `parity.pad_net` | `spec.unknown_net`, `spec.netlist_changed` | `circuit.strap` on U1.EN; before M5 nothing (EN at 0 V is within its 7 V rating) | M5 |
| FB on the output (both `FB` labels renamed `5V`) | netlist: U1.4, R_FB_TOP.2, R_FB_BOT.1 on 5V; ERC as base | `parity.pad_net` | the same | `circuit.setpoint` on U1.FB; before M5 nothing (FB at 5 V is within its rating) | M5 |
| A divider leg DNP (R_EN_BOT on `given/buck`) | netlist pins byte-equal; ERC as base (measured with R_EN DNP on buck kicad-r1) | nothing: no DNP handling, EN at 2.08 V | `spec.netlist_changed` (its flag), `part.rating_volts` | `part.rating_volts` (EN at 12 V) | M2 |
| A decoupling capacitor unwired, both pins flagged (C_MCU_HF on `given/c3_usb`) | not measured | `parity.pad_net` | `spec.netlist_changed`, `pin.unbound` | `pin.unbound` (a two-terminal part) | M2 |

- What still passes: a circuit fault that no entry's rating, need or open-pin rule describes, such as a pull-up of the
  wrong value within every threshold, or two signals of one kind swapped. The record's diff, and the baseline rule
  that a requirement leaving with its subject is a regression (§32.8), are then the only stand-ins.
- The corpus's own catch today, `parity.part_missing` (R_EN_BOT) under `buck.gate.star` on all six buck boards, survives
  in §32 only because the gate's record is written from another sheet (`given/buck`). A production project has one
  sheet and its own record.
- The sheet seeds (§32.12) measure these rows with the record rewritten, as production does.

### 32.4 `pcbc spec init` and `pcbc check`

**`pcbc spec init <project> [--physics F] [--fab NAME | FILE:SYMBOL]`**

1. Find the project. A board is not needed. If the physics file exists, stop with `spec.exists` (E): init never
   overwrites. The file is written beside its place and linked to it, so a file that appears meanwhile is not
   overwritten either, and a write that fails (`stage.write`, the system's error) leaves no file half written.
2. Read the circuit (§32.6) and the part library (the `components/` beside the physics file). A circuit the export gives
   with an error (`sch.*`, E) stops init with those facts and nothing written: a record of a circuit KiCad's export
   reads wrongly (two symbols both R1, merged into one part) is no circuit to accept.
3. Classify each net of the record (§32.5: every net but KiCad's lone pins), in name order. KiCad-made names (`Net-(…)`,
   `unconnected-(…)`) get no statement. The first rule that holds wins:
   - **Ground:** a name ngspice reads as its node 0, `0` or `GND` in any case. Writes `Ground("GND")`.
     - KiCad 10.0.6's SPICE export writes the name as it stands (`C_OUT1 5V GND 22u`).
     - ngspice-47 solves a divider referred to `0`, `GND`, `gnd`, `Gnd` and `gNd`, and finds a singular matrix with
       `/GND`, `AGND`, `GND1`, `GNDA` and `00` (recorded by `tests/fixtures/ngspice/record.py` into `ground.txt`; the
       design's first measurement is `merge/spice/`).
   - **Rail:** writes `Rail(name, nominal = GAP, tol_pct = GAP)` when a pin on it is `power_in` or `power_out`: by its
     entry's `pin_roles` where the entry declares the pin's role, else by its type in the export. The datasheet's word
     overrules the symbol's, the precedence the voltage derivation takes (`Pin::effective_role`): a pin typed
     `power_in` whose entry declares it an `input` is no evidence. Init needs a pin to be a power pin, not which way
     its current flows, so an easyeda2kicad `power_in` (`power_undirected`, which `effective_role` reads as no
     direction) is evidence. A part binds as assemble binds it: one out of the BOM binds no entry, so only its types
     count; a DNP part is in the BOM and its entry's roles count, since a part left unfitted is still drawn on the rail
     (`init_reads_a_part_out_of_the_bom_by_its_types`). A BOM part that binds no entry is read by its types too, and
     the evidence names it, so a regulator's rail owed a kind says why (`init_names_the_parts_it_reads_by_their_types`).
     KiCad's export holds no power or flag symbol, so neither a power symbol naming the net nor a `PWR_FLAG` on it is
     evidence (direction §0.9; `a_power_symbol_or_pwr_flag_is_no_rail_evidence`, on a sheet that draws both).
   - **Otherwise:** `Net(name, kind = GAP)`.
4. Write `Board(fab = GAP)`, or `load(…)` and `Board(fab = NAME)` with `--fab`. A NAME is a fab profile of pcbc's
   standard library (`@pcbc//fab/…`); one it lacks is a usage error (exit 2, naming the profiles it has), as `pcbc std`
   answers a path it lacks. `FILE:SYMBOL` is written as given and loaded by check; since SYMBOL is written as code, one
   that is not a name (empty, a number, two words, a Starlark keyword) or an empty FILE is a usage error too, so init
   never writes a file that does not parse or a number outside the record.
5. Write the `Netlist(…)` record (§32.5).
6. Print the evidence for each classification to stdout (`--json` gives it as data, `pcbc.spec/1`), never into the
   file. Each net KiCad names that the record holds is listed as "not stated: KiCad names it; label it to state it",
   with its rail evidence if it has any; a lone pin's `unconnected-(…)` is an open pin, not a net to label, and is not
   listed.

The file is one header comment, `Board`, one statement per net in name order, and the record:

```python
# The physics buck.kicad_sch must meet, as `pcbc spec init` first wrote it from the sheet. Each GAP is a required value not
# yet decided: replace it with the value and its source.

Board(fab = GAP)

Net("5V", kind = GAP)
Net("BOOT", kind = GAP)
Net("EN", kind = GAP)
Net("FB", kind = GAP)
Ground("GND")
Net("SW", kind = GAP)
Rail("VIN", nominal = GAP, tol_pct = GAP)

Netlist(
    ...
)
```

Init never writes:
- a number outside the record;
- a voltage parsed out of a name (`+5V`);
- a Path, Pair, Loop or Under;
- a per-net pin comment. The pins are in the record, which check compares on every run; a comment would go stale
  silently.

**Measured** with the Rust init (M3, `init_on_the_corpus`) on the pinned KiCad's exports of the 12 sheets and the
corpus's part library, the evidence read per arm; spec.gap counted by loading what init wrote. It reproduces the
design's table, whose two pcbc rows were the prototype's rules applied by hand.

| Sheets | Ground | Rail (its evidence) | `Net(kind = GAP)` | spec.gap |
|---|---|---|---|---|
| buck kicad, limits (4) | GND | VIN (U1.VIN, pin 3, `power_in` by its entry) | 5 (5V has no evidence) | 8 |
| buck pcbc (2) | GND | none (the parts are unbound and every pin `unspecified`) | 6 | 7 |
| c3_usb kicad, limits (4) | GND | VBUS (U2.VIN), 3V3 (U1.3V3, U2.VOUT), by their entries | 8 | 13 |
| c3_usb pcbc (2) | GND | none (the parts are unbound and every pin `unspecified`) | 10 | 11 |

- No symbol pin on the 12 sheets is typed `power_in` or `power_out`: every EasyEDA pin is `unspecified` (counted again
  on the nightly's exports, `tests/fixtures/circuit/corpus/`). Pin roles are the evidence. The pcbc rows were VIN, 5V
  and VBUS, 3V3 by their `power:VCC` symbols until the circuit became KiCad's export (§32.21, M1b), which holds none.
- Init itself takes 0.02–0.09 ms per corpus sheet, which is what the budget (init ≤ 20 ms per corpus sheet) holds.
  In process, the command's work on a cache hit (walk, circuit, library, init; the write aside) is 9.7–13.9 ms, of
  which the part library's load is 8.7–11.4 ms (22 entries). Run as a user runs it, `pcbc spec init` on a hit takes
  19–23 ms wall time: process start alone is about 4 ms, and output and the write the rest (§33.3). The prototype (Python) took
  6.5–40 ms per sheet.
- The prototype is not the specification. It reads pin names from `pinfunction`, reads ground as exactly `GND` or `0`,
  and writes an older record shape. The Rust init is held to §32.4 by stated circuits and a hand-written sheet for each
  rule (§32.17, M3), not by this table alone.

**`pcbc check <project> [--physics F] [--json]`** runs, in order, on a project with or without a board:
1. Read the circuit (§32.6): `sch.*`.
2. Load the physics file: `load.*`, `lang.*`, `spec.gap`.
3. Load and prove the parts: `part.*` (§32.3.3).
4. Assemble:
   - bind the BOM parts and build the fitted circuit (§32.3.2), with `pin.unbound` (§32.3.4);
   - resolve every statement against the sheet: `spec.unknown_net`, `spec.unknown_pad`, `spec.unknown_part`,
     `spec.ambiguous_pin`, `spec.auto_net`, `spec.not_fitted`;
   - check every net the sheet names is stated once: `net.unstated` (E) when none states it, `net.duplicate` (E) when
     two do.
5. Compare the record: `spec.no_record`, `spec.netlist_changed`, `spec.net_renamed` (§32.5).
6. Run today's checks on the Design: the spec's consistency, paths, topology, grounds, `spec.no_source`.

With the 8 global-label sheets' parts in `components/` (M2), the error facts of check on init's output are exactly its
`spec.gap` facts (`init_then_check_errs_only_on_the_gaps`, measured at M3). Its warnings include `rail.partial` for
each Rail init writes.

`--json` prints `pcbc.check/2`: board.star's `pcbc.check/1` with `board` replaced by `project` and `physics`, the
summary's `parts` (which counts the library's entries) named `entries` beside the circuit's `parts` (the sheet's), and
the circuit as §32.8's record names it (`{"sheets": [{"file", "sha"}], "parts", "nets", "record", "kicad", "cached"}`;
`record` is `equal`, `changed` or `absent`, and null when the physics file stops loading, since a file that stops is
not compared even when its `Netlist()` was read before the stop: `record::status`). The
stamp reads the project file and the sheets (`project/<name>`), the physics file and what it loads, and the library,
and names KiCad's version among its tools. Exit 0 with no error fact, else 1.

### 32.5 The netlist record and drift

```python
Netlist(
    nets = {
        "SW": ["C_BOOT.2", "L1.1", "U1.2"],
        ...
    },
    parts = {
        "U1": ("TPS54202DDCR", "TPS54202DDCR", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
        ...
    },
    flags = {},
)
```

- **`nets`:** every net but KiCad's single-pin `unconnected-(…)` nets, by its exact name, unlabelled `Net-(…)` nets
  included; pins as `REF.NUMBER`, naturally sorted, one net per line.
- **`parts`:** every part (§32.3.2), wired or not, as (Value, MPN, footprint name). A symbol with no pin is not
  recorded.
- **`flags`:** each part whose KiCad flags take it out of the fitted circuit or the BOM, with the words `dnp` and
  `not_in_bom`: `{"R_EN_BOT": ["dnp"]}`. It is `{}` when there is none, which is every corpus sheet. A part marked not
  on board is not in the circuit at all, so marking one is drift as a part removed.
- **Not recorded:**
  - the sheet's file name: the physics file is found by its stem;
  - symbol uuids: a uuid means nothing in review;
  - LCSC: binding holds it to the entry live (`part.lcsc_differs`).
- **Top file only.** A loaded file stating it at its top level is `load.eval`, so `spec record` always finds the
  statement by its extent.
- **Only as `spec record` writes it.** A pin written twice in one net, a flag written twice on one part, or a pin or
  flag on a part `parts` does not hold is `lang.type`, which stops the file as any refused record does
  (`a_record_spec_record_would_not_write_is_refused`). A part's flags are a set: their order is no change
  (`flags_in_another_order_are_no_drift`).
- **Inline**, as §0.9 words it (question 6). Size: 7 + 12 lines on buck, 11 + 19 on c3_usb, about 500 on edge-v2
  (268 nets).

**`pcbc spec record <project> [--physics F]`** rewrites only that statement's bytes, or appends it, and prints the
differences it absorbed. It finds the statement with `pcbc_lang::edit` (§32.2.7), so every other byte stays
(`record_rewrites_only_its_statement`). It is a separate verb, so accepting a circuit change is a deliberate act that
lands in the reviewed diff (§0.9; question 7). As built (M3):
- The statement's extent runs from `Netlist` to its closing parenthesis (`edit::put_call`); the new text replaces it, its
  final line break the file's own. With no top-level `Netlist()` the record is appended after a blank line.
- It finds and rewrites the statement by Starlark's parser, without evaluating the file, so it rewrites a record that
  the binder refuses (the case it exists to fix). A file that does not parse is `load.syntax` and two top-level
  `Netlist()`s are `load.eval`, naming both lines; neither is rewritten. No file is `load.read` (`spec init` writes the
  first). A circuit the export gives with an error stops it, as it stops init, the file as it was.
- What it absorbed is reported by evaluating the old file (`load_physics`, its `load()`s included) and taking
  `record::compare` of its record against the sheet: the drift facts check gave, or `spec.no_record`. When the file
  stops loading before its record, the old record is not known and the output says so; when it stops after, the
  record read is compared, though check, which compares no record of a file that stops, gives `record` null.
- The file is written beside itself and renamed over itself (`stage.write` on failure); a record already equal to the
  sheet's is not written.

**Drift facts,** all errors:

| Change on the sheet | Fact |
|---|---|
| A net gains or loses pins | `spec.netlist_changed`, naming the pins |
| A net is gone | `spec.netlist_changed`; each statement naming it is also `spec.unknown_net` |
| A recorded name is gone and its exact pin set now has another name | `spec.net_renamed` |
| A new net | `spec.netlist_changed`, and `net.unstated` when the sheet names it |
| A part is added or removed, or its Value, MPN, footprint or flags change | `spec.netlist_changed`. Binding, the fitted circuit and ratings re-run from the sheet whatever the record says. |
| No record | `spec.no_record` |
| A redraw with the same netlist | nothing |

Under `--baseline` a new error fact is a regression. A sheet edit therefore blocks the commit gate until `spec record`
puts the change into the diff the owner reviews.

**Measured** (the kicad-r1 record against each sheet):
- 7 of the 8 global-label sheets are equal. buck kicad-r2 differs only in J_IN's and J_OUT's Value
  (`B2B-XH-A(LF)(SN)` against `B2B-XH-A`).
- The pcbc-arm sheets give 4 (buck) or 8 (c3_usb) `spec.net_renamed`, and 12 or 19 changed parts (no MPN, no
  footprint).
- The gate's circuit (`given/buck`) against the h2h record: EN gains R_EN_BOT.1, GND gains R_EN_BOT.2, R_EN's Value
  goes from 100k to 511k and its MPN from 0402WGF1003TCE to 0402WGF5113TCE, R_EN_BOT is new, and J_IN's and J_OUT's
  Value is their MPN, as on buck kicad-r2 (measured at M2, `the_kicad_r1_records_against_every_sheet`).
- **One fact per change**, each at the record's line and on its subject (a net or a part): a net's gains and losses,
  a net new or gone, a part new (with its flags) or gone, a part's Value, MPN, footprint or flags.

### 32.6 The circuit: KiCad's netlist export

#### 32.6.1 The choice: KiCad's export, cached by the content it reads

The circuit is KiCad's own `kicad-cli sch export netlist --format kicadsexpr` of the sheets, read as pure text
(direction §0.9, the owner's switch of 2026-11-18). KiCad's connection rules are KiCad's: pcbc reads what the export
says and nothing of the drawing. On KiCad 11 the same comes from the API (`GetSchematicNetlist`, §34).

How it came to this. The design chose (a) a Rust connectivity reader, checked against KiCad on every full run, over
(b) the board's pad nets with the last full run's netlist, and (c) kicad-cli in fast mode, for fast's budget and a fast
mode without KiCad. Stage M1 built (a) (§32.21) and held it to kicad-cli 10.0.6 on 20 known-answer sheets, 16 probe
sheets, the 12 corpus projects and 6 real ones. The owner then chose (c) with a cache: KiCad is always there now, and an
export costs only on a sheet edit. M1b replaced the reader, and the measurements that followed are the evidence for
the switch:
- **KiCad's rules move between versions.** The nightly 10.99.0-6353-g0ef63a79e8, pinned since (direction §0.9), gives
  another netlist than 10.0.6 on 11 of the 55 recorded sheets. On 8 it joins pins otherwise: a pin end or wire end on a
  wire's interior joins it (`pin_on_wire`, `tee_no_junction`, `tee_junction`, `collinear_overlap`,
  `global_power_on_wire`, `hier3`), a wire end written 50.80006 meets the pin at 50.8 (`rounding`), and a no-connect
  flag on one pin of a three-pin junction flags the net whole (`nc_flag_three`). On 2 it names a net otherwise: a
  `PWR_FLAG`'s pin no longer counts toward a lone pin (`auto_names`) and a `#` reference no longer names its net
  (`flat_probe`). The eleventh is unannotated p2ctl, whose export is not reproducible even on one version. A reader of
  pcbc's own would have to follow each such change; the export is KiCad's rules by construction.
- **The export equals the reader where both were held to KiCad.** On the 12 corpus sheets and the 6 real projects the
  circuit of the nightly's export equals the M1 reader's, partition and names, part for part; §32.21 lists the four
  classes of difference that remain and what each is.
- **The cost moves to the edit.** An export takes 0.7–1.1 s on a corpus sheet and 1.6 s on edge-v2 (8 sheets, 313
  parts); a cache hit 0.2–0.9 ms on a corpus sheet and 5.9–8.0 ms on edge-v2 (§32.6.4).

#### 32.6.2 What KiCad's view holds and drops

What the pinned KiCad's export holds, measured on its exports of the circuit fixtures (`tests/fixtures/circuit/`), the
12 corpus projects and the 6 real ones:
- **Parts:** one component per reference, its units merged (one uuid per symbol placed), with its Value, Footprint,
  every field of the placed symbol, KiCad's mandatory `Datasheet` and `Description` (empty where the symbol has none),
  `dnp` and `exclude_from_bom`, its library symbol (`lib:part`, or the sheet's own name for a symbol it holds under a
  `lib_name`), its sheet instance and file, and each unit's pins. KiCad trims a mandatory field and keeps a user field
  as written.
- **Library symbols** (`libparts`): each pin's number, name and electrical type, from the sheet's embedded symbol.
- **Nets:** a net only when it has a node; each by KiCad's name, with its net class and its nodes (reference, pin, the
  `pinfunction` as `NAME_NUMBER` or the chosen alternate's name, the pin type, the chosen function's when it has one).
- **What it drops:**
  - every symbol whose reference starts `#` (power and flag symbols, and any other so named), as components and as
    nodes: no power symbol or `PWR_FLAG` is evidence for anything (§32.4);
  - a symbol marked not on board: the part is absent from the circuit (§32.3.2);
  - a no-connect flag, except on a pin alone on its net (`+no_connect` on its node's type) or on a net it names
    `unconnected-(…)` because no label names it: a flag on a pin whose type is `no_connect` is never marked, and one
    on a labelled net of several pins cannot be (TEC's `+3V3`, which ERC reports);
  - the drawing: positions, wires, labels, and which label or power symbol gave a net its name.
- **What it keeps that no part can have:** an unannotated reference (`R?`), as one component per `?` reference on
  each sheet instance carrying every such symbol's uuid (p2ctl's 119 are 14 components, so 14 `sch.unannotated`); one
  (reference, number) on two nets (a shared unit's pin wired apart in two units, `shared_unit_pins`; one number drawn
  at two points of a unit, `dup_pin_number`, the second net named with `_1`). Two symbols of one reference that are
  not one part's units, or one unit drawn twice, are merged into one component with a uuid each (`duplicate_reference`;
  `unit_placed_twice`, whose unit A is drawn twice and unit B never, so B's own pin is in no net). The export does not
  say which unit each uuid draws: every pin of a placed unit is on a net, and no pin of a unit not placed.

#### 32.6.3 Design

- **`pcbc_kicad::netlist::read(text) -> Result<Netlist, NetlistError>`**: the export as values (its sheet instances,
  components with fields, flags, library and units, `libparts`, nets with nodes). Pure text.
- **`pcbc_kicad::circuit::of_export(&Netlist) -> Circuit`**: the circuit, every finding a fact in it.
  - `Circuit { kicad, instances: Vec<SheetInstance { name_path, uuid_path, file }>, parts: BTreeMap<String, Part>, mechanical: Vec<Mechanical { reference, uuid_path, footprint, in_bom, loc }>, nets: Vec<Net>, facts }`.
    `kicad` is the version that exported it, from the export's own `(tool …)`.
  - `Part { reference, uuid_path, lib_id, value, footprint, fields, dnp, in_bom, pins: Vec<Pin>, symbol, loc }`:
    `fields` is every field but Reference, Value and Footprint, as KiCad reads it; `uuid_path` is the path a board
    footprint names; `symbol` is the embedded symbol's pins by number (name, type) as the export's `libparts` lists
    them, placed or not, which binding holds to the entry's (M2); `loc` is a `Place` (sheet file, `Symbol REF`, uuid).
  - `Pin { number, name, function, etype, no_connect, net }`: `name` is the library pin's (empty for none), `function`
    the alternate the placed symbol chose, `etype` the chosen function's type, else the library pin's.
  - `Net { name, by: Sheet | Auto | Unconnected, class, pins: BTreeSet<(reference, number)>, no_connect }`: `by` is read
    from the name's form (KiCad's `Net-(…)` and `unconnected-(…)`, else a name the sheet gave); `no_connect` is a flag
    the export marks.
  - A component whose symbol draws no pin is mechanical (a hole, a fiducial).
  - **Facts:** `sch.unannotated` (E) on a reference ending in `?`, which is no part and whose pins are in no net;
    `sch.duplicate_reference` (E) on a component of more uuids than the units the export shows placed (a unit with a
    pin no other unit draws is placed when that pin is on a net; a unit with none counts as placed, since no export can
    show it); `sch.pin_on_two_nets` (E) on
    each (reference, number) the export puts on two nets (not repeated on a duplicate reference); `kicad.malformed` (E)
    on a node whose pin its library symbol lacks.
- **`pcbc_ext::circuit::read(&KicadProject, &KicadCli) -> Result<Read { circuit, cached }, Box<Fact>>`**: the export and
  its cache.
  - **The export** runs as the arbiter runs KiCad (§25.9.5): in a fresh `Workspace` holding only the project file and the
    sheets, the environment cleared, KiCad's configuration home inside the workspace. So the export reads those files
    and no other, and no user library or setting reaches the circuit. The design measured the isolated export equal to
    one under the user's configuration apart from its `(libraries)` block (`sch-reader/iso/`).
  - **A project-local symbol library is no input.** The sheet embeds every symbol it draws. Measured on `given/buck`
    with the nightly: exported with its `sym-lib-table` and `buck.kicad_sym` beside it, and with the library's EN pin
    renamed, the export differs from one with no library only in its `(libraries)` block
    (`a_project_library_is_no_input_of_the_circuit`). So the export runs without it, and the key leaves it out.
  - **`pcbc_ext::circuit::export(&KicadCli, &SheetFiles) -> Result<Export { text, said }, Box<Fact>>`** is the one
    place pcbc asks KiCad for a circuit (`read`'s miss, and the sheet stage until M8); `said` is what KiCad wrote on
    its output streams. The arbiter's own call 1 (`KicadCli::netlist_in`) runs the same command in its run copy, its
    answer recorded and replayed with ERC and DRC (§32.8).
  - **The cache** is `<project>/.pcbc/circuit.net`: one line holding its key and the sha-256 of the rest, then what
    KiCad said (each line after `; `), then the export as KiCad wrote it; written to a file beside it and renamed over
    it. The key is the sha-256 of the project file's and every sheet's name and sha-256 (`project::read`'s walk, every
    sheet the export reaches), and of KiCad's identity: the canonical path, size, and modification and status-change
    times of the kicad-cli launcher and of Eeschema's kiface beside it (`../PlugIns/_eeschema.kiface` in KiCad's macOS
    bundle, `../lib/kicad/plugins/_eeschema.kiface` in a Unix prefix), where the joining of pins lives, so an update
    of either is another key (`a_kiface_replaced_exports_again`). Asking kicad-cli its version takes 0.30–0.38 s, far
    over a hit's budget, so these identities stand for it; the version it reports is the export's own `(tool …)`,
    carried in the circuit. A change to any byte of those files, or another KiCad, is another key, so a stale circuit
    is never read; a board edit changes no key. A cache whose rest is not what its digest says, an export edited by
    hand, is no cache and is exported again (`a_cache_edited_by_hand_is_exported_again`).
  - **The cache is the editor's state.** The model editing the project can write it, and a writer who recomputes the
    digest can make fast commands read any circuit. Fast commands are the model's own loop and trust it; the arbiter
    never reads it: full verify's circuit is of its own export of the run copy (§32.8), as §32.0 has the arbiter trust
    no editor state.
  - **Facts:** `sch.no_kicad` (E) when no kicad-cli is found (`PCBC_KICAD_CLI`, else `PATH`): the circuit is KiCad's
    export, so there is none. `sch.export_failed` (E) when the export fails or what it wrote does not read, carrying
    what KiCad said (its exit status and messages). `sch.kicad_said` (W) when an export that succeeds says something
    (`schematic has annotation errors` on a unit drawn twice), carrying it, on the export and on every read of its
    cache. `ext.unpinned` (W) when the export's KiCad is not
    `pcbc_ext::PINNED_KICAD`. `sch.not_cached` (W) when the cache cannot be written: the circuit is given, and the next
    command exports again.
- **Test support: `pcbc_kicad::circuit::testkit`**, behind the crate feature `testkit`, which the testing crates turn
  on as a dev-dependency.
  - A test states a circuit as parts (reference, Value, Footprint, `MPN`, `LCSC` and any other field, DNP, out of the
    BOM), nets as `{name: [REF.NUMBER]}` and no-connect flags; each part takes its pins (number, name, type, unit) from
    a `SymbolDef`, a loaded `Library` entry's proven symbol, since pcbc-kicad cannot depend on pcbc-lang. A net name
    stated twice is one net, its pins joined (M2), as a name is one net in an export.
  - The statement is written as KiCad's export would write it and read by `of_export`, so a stated circuit is exactly
    what an exported one is, facts included. A pin no net lists is a net of its own, named as KiCad names a lone pin; a
    pin stated on two nets reads as the export of a shared unit's pin wired apart (`sch.pin_on_two_nets`). A part
    marked not on board is in no export, so a test leaves it out. A no-connect flag on a pin a net lists, or on a pin
    of type `no_connect`, is a mistake in the test (it panics): the export marks neither.
  - It has no geometry. It is how the check, compile, judge and verify tests state a circuit (§32.17), as they state
    one in inline board.star today.

#### 32.6.4 What it costs, measured

Release build, `cargo run --release -p pcbc-ext --example circuit_timing -- <dirs>`, each project's project file and
sheets copied into a fresh workspace, one miss then 21 hits, under `heavy.py`:

| Project | Parts / nets | Miss (export, read, cache), ms | Hit, the circuit read, ms | Hit with the project walk, ms |
|---|---|---|---|---|
| buck, 6 arms | 12 / 7 | 689–1,096 | 0.23–0.58 | 1.0–2.1 |
| c3_usb, 6 arms | 19 / 39 | 660–939 | 0.66–0.89 | 2.3–3.1 |
| edge-v2 (8 sheet instances, 1.0 MB of sheets) | 313 / 268 | 1,557 | 8.0 (5.9 at load average 3) | 25.9 (18.6 at load average 3) |

Measured at load average 13 (other sessions' runs); the edge-v2 split below at load average 3. Measured again after
the M1b check put the digest of the cache's rest in its head line (load average 8.5): buck 0.26–0.40 ms (0.89–1.18
with the walk), c3_usb 0.68–0.85 ms (2.17–2.39), edge-v2 8.1 ms (21.0), misses 505–640 ms on the corpus and 1,033 ms
on edge-v2. The hit's budget, 5 ms, holds on the corpus with the walk and without it; on edge-v2 it does not (§32.21,
M1b, Open).

- A hit's circuit read on edge-v2, split (median of 5): the cache file read 0.1 ms, the S-expression parse 2.6 ms and
  freeing it 1.0 ms, `netlist::read`'s values 0.9 ms, `of_export` 1.1 ms. `project::read` (every sheet parsed for the
  sub-sheets it names, each file's sha-256) takes 12.7 ms on edge-v2 and is the walk every command already makes.
- A hit needs no kicad-cli run: finding it is a path lookup and its identity one `stat`.

#### 32.6.5 What is reused

- `sexp::parse`, which M1 made to scan bytes: the read is mostly the parse.
- `pcbc_ext::project::read`, the one filesystem walk (sub-sheets to closure, symlinks, `project.outside`), returning
  `pcbc_kicad::files::KicadProject` (its board an `Option`), and the arbiter's isolated `run` and `Workspace`.
- `symbol::symbol_def`, for the testkit's pins: a part's symbol is a loaded entry's.
- **Parked with the auto-schematic:** pcbc-sch's readability predicates (`Seg::crosses`, `over_pin_line`,
  `collinear_overlap`, body overlap). The export has no drawing; if the owner wants the sheet judged for readability
  (question 15), that is a reader of the drawing again, or KiCad's own ERC.

### 32.7 Parity in the new model

**Physics ↔ sheet** is resolution: §32.2.3 and §32.2.4, `net.unstated`, and the record (§32.5).

**Circuit ↔ board.** Fast parity is a Rust copy of KiCad's `--schematic-parity`, so full mode can hold the two to each
other. It compares the board with the circuit, KiCad's export (§32.6): the same netlist KiCad's own parity compares
with, so the two differ only where the comparisons do.
- Its rules:
  - **`parity.pad_net` (E):** each board pad against the circuit's net of the pin with that number. A pad with no net
    whose pin is on KiCad's lone `unconnected-(…)` net is reported, as the pin reports it (M4's probes,
    `tests/fixtures/parity/`): the pad carries that net's name.
  - **`parity.pin_without_pad` (E):** a circuit pin whose number no pad of its footprint carries.
  - **`parity.footprint_field` (E):** the board footprint's `lib_id` differs from its symbol's Footprint field.
  - **`parity.value` (E):** the footprint's Value is not its symbol's. The prototype compares it
    (`sch-reader/proto/src/bin/schpcb.rs:55`), as today's parity does against the spec.
  - **`parity.attributes` (E):** DNP or BOM flags differ, one fact per flag that differs, as the pin reports.
  - **`parity.field` (W):** any symbol field other than Reference, Value and Footprint (Description and Datasheet
    included) is missing on the footprint or differs; a field only the footprint has is not compared. A footprint
    always has a Datasheet and a Description, empty where the board writes none, and its Datasheet written `~` is
    empty; any other footprint field is its text, `~` included (the probes `datasheet_absent`, `description_absent`,
    `datasheet_tilde`, `description_tilde`, `mpn_tilde`). A sheet `~` reads as empty, as KiCad's export writes it; one
    fact per footprint, as KiCad reports.
  - **`parity.footprint_path` (W):** the footprint's `path` is not its part's uuid path. KiCad does not report this; the
    next "update from schematic" relinks or replaces such a footprint (question 20).
  - **Kept:** `parity.part_missing`, `part_extra`, `board_only`, `board_only_attr`, `duplicate_reference`,
    `footprint` (against the entry, §25.4), `pad_gap`, `pad_override`, `stackup`, `no_stackup`. A symbol with no pin
    (§32.3.2) is the circuit's mechanical part and matches its footprint, so `board_only` is left to footprints that no
    sheet draws; its Value is held to the footprint's as any part's (`parity.value`), and a missing one is
    `part_missing`. A footprint of a part marked not on board is `part_extra`, as KiCad has it.
  - **Retired:** `parity.net_split`, `parity.net_merged`, `parity.net_name` and `parity.open_pin`. They compared
    board.star's netlist with the board; pad by pad against the sheet says all of it. `parity.field` stops meaning
    "a footprint's Value, MPN or LCSC differs from the spec's".
- **Full** keeps KiCad's own parity (`verify.sch_pcb`, at KiCad's severity per finding: the run copy states
  `footprint_symbol_field_mismatch` a warning, §25.9.3, the rest errors). Each KiCad finding maps to a fast code by its
  type and message:

  | The pin's type | Message | Fast code |
  |---|---|---|
  | `net_conflict` | `Pad net (A) doesn't match net given by schematic (B)` | `parity.pad_net` |
  | `net_conflict` | `No pad found for pin N (NAME) in schematic` | `parity.pin_without_pad` |
  | `footprint_symbol_mismatch` | `X doesn't match footprint given by symbol (Y)` | `parity.footprint_field` |
  | `footprint_symbol_mismatch` | `Footprint attributes don't match symbol's '…' settings` | `parity.attributes` |
  | `footprint_symbol_mismatch` | `Value (X) doesn't match symbol value (Y)` | `parity.value` |
  | `footprint_symbol_field_mismatch` | `Missing symbol field '…' in footprint`; `Field '…' differs` | `parity.field` |
  | `missing_footprint` | | `parity.part_missing` |
  | `extra_footprint` | | `parity.part_extra`, `parity.board_only_attr` |
  | `duplicate_footprints` | | `parity.duplicate_reference` |
  | none | | `parity.footprint_path`, `footprint`, `pad_gap`, `pad_override`, `stackup`, `no_stackup` (fast only) |

  - Every row is a recorded answer of the pin: the 42 parity probes (`tests/fixtures/parity/`, the corpus's kicad-r1
    boards edited and the buck and c3_usb examples) and the corpus's arbiter recordings. A pad finding names its pad
    as `Pad 5 [EN] of U1 on F.Cu`, a through-hole one as `PTH pad 1 [VIN] of J_IN` (`pth_pad_net`); both map to
    `parity.pad_net` on that pad.
  - The two are held to each other finding by finding: for each pad (`parity.pad_net`, `parity.pin_without_pad`) or
    Reference under each fast code, a different count is `verify.parity_differs` (E), naming what each said, and so
    is a KiCad finding the map holds no code for. `verify.methods_disagree` keeps its one meaning: two methods on one
    requirement property.
- **Cost:** 0.04–1.4 ms, on top of the board read verify already does and the circuit (§32.6.4).

Fast parity equals the pin's on every project where both ran, finding by finding (M4's check, §35.10):

| Project | KiCad's parity on the pin | `verify.parity_differs` |
|---|---|---|
| the 12 corpus boards (recorded) | 0 on the 8 global-label boards; the pcbc arms' Footprint fields, pads and extra footprints | 0 |
| the 42 parity probes (recorded) | each its edit's (`each_probe_is_the_parity_fact_its_edit_makes`) | 0 |
| ds2-kicad (a copy) | 68: attributes 15, fields 29, nets 20 (3 on through-hole pads), extra 3, duplicate 1 | 0 |
| edge-v1 (a copy) | 60: fields 59, one "no pad for pin" | 0 |
| edge-v2 (a copy) | 10: attributes 4, nets 6 (through-hole pads) | 0 |
| examples buck and c3_usb (recorded) | 0 and 28 (a netless pad on each open pin, §32.11.1) | 0 |

Two projects are out of scope. stepperservo's board is KiCad 6, outside the versions `pcb::read` accepts. p2ctl's board
is empty.

**Footprint → symbol field → entry.** The board footprint's pads must equal its entry's land exactly
(`parity.footprint`, unchanged). Its `lib_id` must equal the symbol's Footprint field (`parity.footprint_field`). The
symbol binds to the entry by (MPN, footprint name) (§32.3.2).

### 32.8 pcbc verify

**Inputs.**
- `full::load(board: &Path) -> Spec` becomes `pcbc_verify::load(circuit: &Circuit, physics: &Path) -> Spec`: the
  caller reads the circuit (fast through the project's cache, full the arbiter's export), so one load serves both.
- It runs `load_physics`, `load_library` (the `components/` beside the physics file) and `check_project` (assemble and
  check), then what it runs today: compile, `sizing_in_verify`, `Numbers::of`.

**Fast** starts KiCad only for the circuit, and only when its cache misses (§32.6.3): never ERC, DRC or parity. This
changes §25.10, under which fast never started KiCad. No kicad-cli is `sch.no_kicad` (E) in fast mode too. Fast's
circuit is the cache's, the editor's state (§32.6.3).
1. `project::read`; the circuit; the physics file; the parts; assemble, check, compile.
2. `pcb::read` with the saved fills.
3. Parity (§32.7).
4. The scene, link inference, the judge's rules and V1–V10.
5. Drift.

The budget stays ≤ 200 ms per corpus board on a cache hit, which adds 0.2–0.9 ms on the corpus; a miss adds the export,
0.7–1.1 s.

**Full** is §25.9 with these changes:
- the circuit is the arbiter's own: §25.9.5's call 1, KiCad's netlist export of the project file with every key pcbc
  owns at KiCad's default (`project::bare`) and the sheets, made before the run copy, whose rules are compiled from
  that circuit; read by `of_export` and never the cache, which the editor can write (§32.6.3); a cached circuit that
  differs from it changes no verdict (`the_arbiter_judges_its_own_export_not_the_cache`). The recording keeps it as
  `circuit.json` and `circuit.net`;
- KiCad's parity is held to fast's through §32.7's map (`verify.parity_differs`);
- a new tamper kind 8, a net-class directive label on the sheet. Acceptance: no verdict changes; if KiCad applies the
  directive in the run, a drift fact appears.

**The verdicts.**
- **V1** is now three checks:
  - the physics file resolves on the sheet;
  - the sheet equals its record;
  - the board equals the sheet.
- **V2** binds through the sheet (§32.3.2). An unbound part leaves V2 and its ratings not checked.
- **V3–V10 are untouched.** Their subjects resolve through assemble. With exact names, `kicad_namer` and `spec_name`
  go, and the board's own spelling is the sheet's.
- **Needs** (`Need(REF.PIN)`, §32.3.4) are verdicts beside the ratings.

**`--baseline`.**
- Keys are unchanged. A requirement id is still `Statement(Subject::key)` (`pcbc_model::spec`).
  - The ids of Path, Pair, Bus, Loop, Thermal, KeepAway, Under and Isolation are equal before and after.
  - `NetReq(X)` becomes `Net(X)` or `Rail(X)`.
  - `requirement_ids_map_from_board_star` pins the map against stage S0's fixtures.
  - An id maps through a rename the record shows (`spec.net_renamed`): renaming a labelled net removes no requirement.
- **A requirement gone with its subject is a regression** (question 21).
  - A requirement the baseline judged, whose subject (a net, pin or part) is in the baseline's record and is not on the
    sheet now, is `baseline.regression` (E). Deleting a requirement together with its net is not silent.
  - One removed while its subject stays is `baseline.requirement_removed` (W), as today.
  - A net statement with no property judges nothing and is not counted; the circuit needs cover what it named
    (§32.3.5).
- A revision with no physics file is `baseline.unavailable` (E), so the gate fails closed once, across this change. So
  is a physics file that does not load at either revision (a `load.*` or `lang.*` error): a gate cannot compare what
  it cannot read (`a_physics_file_that_does_not_load_at_either_revision_fails_the_gate`).
- A regression's text leads with the measure now and ends with the verdict's reason now: "fails at both, and further
  now: {measure} {now} {unit} now ({then} {unit} at the baseline); now: {reason}" (`a_regression_quotes_the_measure_now`).
- A `pcbc.verify/1` file is refused the same way ("schema pcbc.verify/1 is not this build's"). No reader for the old
  shape is kept.

**The record: `pcbc.verify/2`.**
- `"spec"` becomes `"physics"`: the physics file.
- New `"rules_outside"` (stage R): the names of the owner's rules outside pcbc's block of the project's `.kicad_dru`,
  his and never compared (§34.5).
- New `"circuit"`: `{"sheets": [{"file", "sha"}], "parts", "nets", "record": "equal" | "changed" | "absent",
  "kicad": "<the version that exported it>", "cached": true | false}`.
- An open item's `spec` becomes `physics` (`{file, line, col}`).
- `numbers.limit` gains `source`: the requirement's citation, the entry's `ratings_source` or `needs_source`, the fab
  profile's cite of the limit, the owner's decision (the tee's span, the contact resolution), or the derivation's
  standard (a clearance's IPC-2221C row). A fact carries the source of its `required` number where the stage that
  held it set one (`Fact::limit_source`, the judge for every number of its own), and the requirement's citation
  otherwise. Every open item held to a number has its limit and the limit's source
  (`every_open_item_with_a_limit_names_its_source`). This closes the skills eval's gap of a finding without its
  limit's source.
- A place may be on the sheet: `{"file": "buck.kicad_sch", "item": "Symbol U1", "uuid": "<the symbol's>", "at_mm":
  null, "line": null}`. The circuit is KiCad's export, which carries no position.
- Exit codes are unchanged.

### 32.9 pcbc compile

- **The signature is unchanged:** `pcbc_compile::compile(&Design, &verdicts, &unresolved)`. Its Design now comes from
  assemble. `voltage.rs` reads `Instance.quantity`, which assemble parses from the sheet's Value, and
  `PartDef.ratings.tol_pct` from the entry.
- **One change in `voltage.rs`: a fixed net carries its certain range apart from its bound.**
  - A Rail with both numbers has the two equal, as today: [0, nominal × (1 + tol)], or its peak.
  - A Rail whose `tol_pct` is GAP has the certain range [0, nominal] and no bound.
  - A group with such a source has no bound, and its certain range follows today's rules (a resistive group at its
    corners least in its favour; one source and nothing that sinks).
  - `ratings.rs` fails on the certain number and passes only on the bound. One arm changes: a rating within the
    certain number whose bound is owed is not checked, naming the owed `Rail("X", tol_pct=)` (it passed on the certain
    number before, which no GAP could reach; `a_gap_tolerance_judges_ratings_at_the_nominal`).
- **`needs.rs` (M5)** judges the circuit needs (§32.3.4) on the same derivation. It drops every switch from the
  fitted circuit (the circuit at rest), and, for `pin_regulates_v`, takes each rail at its nominal alone.
- **Pair names.**
  - `pcbc_model::pairs::pair_labels` goes with its only caller, pcbc-sch, at M8 (pcbc names no net now); `pairs.rs`
    stays until then, and compile calls its `dp_member` (KiCad's `MatchDpSuffix` reading). A Pair whose nets KiCad
    would not read as one pair, in either order, is `pair.kicad_unrecognised` (W, `pcbc_compile::kicad_pairs`): KiCad's
    interactive pair router and its pair checks do not see it, and V8 judges the pair either way.
  - The KAT that pins the reading on kicad-cli moves from `pcbc-stage/tests/kat.rs` with the rule KATs to
    `pcbc-verify/tests/kat_rules.rs` (`kat_pair_names_as_kicad_reads_them`): it runs kicad-cli through verify's
    harness, which pcbc-compile does not depend on; compile's `a_pair_kicad_does_not_read_as_a_pair_is_stated` cites
    it.
  - No `inDiffPair` rule is written today (§32.16 row 13), so no rule depends on the names.
- **`limits.md`** names the physics file, and states every net by its sheet name.
- **The names of missing inputs** are the physics file's statements: a net's voltage lacks `Net("S", volts=)`, never
  board.star's `NetReq` (`Design::net_statement`; board.star's names stay until M8).
- **The judge's numbers** take the physics file's `Angles(extra=)` (verify's `load`, `the_physics_files_angles_reach_the_judge`).
- **`--write-rules`** writes pcbc's namespace into the project the command names (stage R, §34.5): the Project
  variant as one delimited block, last in the `.kicad_dru`; the `pcbc:*` classes, each with one pattern matching the
  sheet's name exactly (`^<name>$`); each fab minimum and DRC severity the project holds laxer, raised; and
  `limits.md` under `.pcbc/compile/`. The arbiter's run copy states every owned key whole, as before. The JSON adds
  `closure`, `canary`, `block` (`sha`, and `was`: absent, intact or changed), `rules_outside` and `project_writes`.

### 32.10 The CLI

```
pcbc spec init   <project> [--physics F] [--fab NAME | FILE:SYMBOL] [--json]
pcbc spec record <project> [--physics F] [--json]
pcbc check       <project> [--physics F] [--json]
pcbc compile     <project> [--physics F] [--write-rules] [--json]
pcbc verify      <project> [--physics F] [--fast] [--baseline <rev|file>] [--keep-run <dir>] [--kicad-timeout <s>] [--json]
pcbc lang [--json] | std [path] | explain [code] | part pins <part dir>
```

- **A board** is read by `verify` and `compile --write-rules` only. The others run on a project with none.
- **Every command that reads the circuit** (all but `lang`) runs KiCad's export on a cache miss (§32.6.3), so each needs
  kicad-cli: none is `sch.no_kicad` (E).
- **`pcbc lang`** describes the physics table from M3: `--json` gives it as `physics` (its statements, and where GAP
  stands), and the text a section after board.star's, which stays until M8.
- **Until M8** `check` also takes a board.star file (by its `.star` extension) and checks it as today; `check
  board.star --physics F` is a usage error (exit 2). From M4 `verify` takes a project only; `compile` takes a project,
  and a board.star file (by its extension) until the examples move (§32.14). `spec
  init` and `spec record` print `pcbc.spec/1`; `check <project>` prints `pcbc.check/2` (§32.4); `compile <project>`
  prints `pcbc.compile/2`, `pcbc.check/2` with `compiled` beside it, and `written` with `--write-rules`.
- **`place --draft` and `fab` are cut** (direction §0.9, the owner on 2026-11-18): pcbc is a physics validation tool.
  The model places, routes and makes the fab package in KiCad; pcbc checks a package (full `verify`), and never makes
  one.
- **Removed:**
  - `sch`, `place`, `judge`, `draw`, `rip`, `route`;
  - every `cli.not_yet` stub: `build`, `tool`, `fetch`, `migrate-board` and `fab` (question 16);
  - `--project`, and the board.star positional argument.

### 32.11 Examples, goldens and the corpus

#### 32.11.1 The examples (blinky, buck, c3_usb, node)

Stage S0, while `pcbc sch` still exists (as built: §32.20):
1. **`pcbc_sch::emit` changes twice.**
   - Symbols carry `MPN`, `LCSC` and `Manufacturer`, each one the part has. Today it writes only Footprint and
     Datasheet. The placer's footprints carry the same fields: KiCad's parity reports "Missing symbol field 'MPN' in
     footprint" for a symbol field its footprint lacks. A library's own properties stay where the library has them:
     easyeda2kicad's `LCSC Part` (whose land or symbol the file is, which the land's registration reads) is in the
     project's library, the sheet's `lib_symbols` and the board's copy of the footprint, as in the projects KiCad made
     in the h2h (buck kicad-r2: `LCSC` on 12 footprints, `LCSC Part` on the 4 easyeda2kicad lands). No BOM field is
     read from it (§32.3.2: placed symbols only, never the cache).
   - It writes global labels. Today it writes local ones (`(label "SW")`), which KiCad names `/SW`
     (`emitted_sheet_names_nets_without_a_sheet_path`). A global label is centred on its line, so the layout's label
     box is too: its text and KiCad's label box expansion. KiCad draws the outline round that box, its text's pen
     further out (§32.20).
2. **Emit and assemble each project** (`tools/emit_projects.py`, from `pcbc sch` and `pcbc place` with KiCad judging):
   - `examples/<b>/<b>.kicad_{sch,pcb,pro}`: the board's footprints name `<b>.kicad_sch` as their sheet file, and the
     project file is the placer's;
   - `<b>.kicad_sym` (the emitted `pcbc.kicad_sym`, renamed);
   - `<b>.pretty`: every footprint the sheet and the board name, from the libraries `pcbc sch` and `pcbc place` now
     write beside the sheet and the board (the placer's fiducial land among them);
   - `fp-lib-table` and `sym-lib-table` on `${KIPRJMOD}`, under the nickname `pcbc` the sheet and the board name.

   Both stages write the project format KiCad 10.0.6 saves (`meta.version` 3). The placer's `.kicad_dru` is dropped;
   `compile --write-rules` writes it. Measured (§32.20): on all six projects ERC 0 errors (only `pin_to_pin` warnings)
   and every net named as its board.star names it; on the four examples KiCad parity 0 and every footprint found in
   the project's library.

   Every placed symbol carries its instance (`(instances (project "<b>" (path "/<sheet uuid>" (reference …) (unit
   …))))`, as KiCad saves one; the sheet writer writes it and `decompile` requires it). Without it the pin's DRC parity
   names an open pin's net by the symbol's uuid. The six sheets were written again so at M4's check, each equal to the
   one before with its instance blocks taken out, their exports byte-identical. On the pin (§35.10): the examples'
   KiCad parity is blinky 0, buck 0, c3_usb 28, node 24, each finding a netless pad on an open pin's lone
   `unconnected-(…)` net, which the pin reports (§32.7) and 10.0.6 did not; and ERC flags `unannotated` on C_BOOT and
   C_3V3_HF, on these sheets and on KiCad's own kicad-r1 save alike, so `tools/emit_projects.py` stops at buck on the
   pin. M6 updates the examples' boards from their sheets (each such pad takes its net).

Stage M6:
1. **Passive entries.** Each example's `components/` gains one entry per distinct passive MPN: blinky 1, buck 6,
   c3_usb 7 and node 10, 24 in all by the review's count (each `Resistor()`/`Capacitor()` call carries an `mpn`).
2. **Port the requirements.** Every requirement, Board and Plane statement of `<b>.star` (3, 12, 12 and 15) goes, with
   its source text, into `<b>.physics.star`, starting from `spec init`'s output.
   - The c3_usb and node antenna `Keepout`s become `Under("U1", region=…)`.
   - buck keeps its R_EN1/R_EN2 divider.
3. **Delete** `<b>.star`, `layout.core.star`, `schematic.core.star`, the `.py` files and `golden/`.
4. **New goldens:** `expected.check.json`, `expected.compile.json` and `expected.verify.json` (fast), with spans
   stripped. `PCBC_EXPECT=1` rewrites them, and they are reviewed as a diff.

Acceptance:
- `examples_survive_migration`: the check and compile JSON equal S0's fixtures apart from exactly these:
  - spans;
  - the requirement-id renames that `requirement_ids_map_from_board_star` pins;
  - the generic passives' library keys, which become their entries' MPN keys;
  - the passing `Need(…)` verdicts of the TPS54202 and ESP32-C3 entries' needs (§32.3.4).
- ERC 0 errors and KiCad parity 0 on all four.

#### 32.11.2 The corpus (`tests/corpus/h2h-2026-11/`)

- **Requirements in functions.** `buck_spec.star` becomes `buck_reqs.star` and `c3_usb_spec.star` becomes
  `c3_usb_reqs.star`.
  - Each holds one function stating the requirements only.
  - The gate's additions are its arguments, because a net is stated once.
  - The circuit lines, `en_divider` and `j1=` go: they are circuit, and now two sheets.
- **The record is per circuit, so the top files are six,** each a `load`, one call and its record:
  - `buck.physics.star` (the SPEC as written) and `buck.gate-h2h.physics.star` (the gate's statements), both recorded
    against the h2h circuit;
  - `buck.gate.physics.star` (the gate's statements, recorded against `given/buck`);
  - `c3_usb.physics.star`, `c3_usb.gate-h2h-land.physics.star` and `c3_usb.gate.physics.star`, alike. The last is
    recorded against `given/c3_usb`, whose J1 is KiCad's land.
- **`given/{buck,c3_usb}/`:** the gate's circuits as projects (`<c>.kicad_sch`, `<c>.kicad_pro`, `<c>.kicad_sym`,
  `<c>.pretty/` and their tables, no board), emitted at S0 from `buck.gate.star` and `c3_usb.gate.star` into
  `tests/corpus/h2h-2026-11/given/<c>/` and pinned in `MANIFEST`. They need no board (§32.6.3).
- **`components/` gains 12 passive entries:**
  - CL21A226MAQNNNE, CL05B104KO5NNNC, 0402WGF1003TCE, 0402WGF1332TCE;
  - CL10A106KP8NNNC, CL10A106KO8NQNC, CL05A105KA5NQNC, 0402WGF1002TCE, 0402WGF5101TCE, 0402WGF1001TCE;
  - the gate's 0402WGF5113TCE and 0402WGF1053TCE, each ±1 % with its LCSC source.
- **At M5,** TI/TPS54202DDCR and Espressif/ESP32-C3-MINI-1-N4 gain their pin needs (§32.3.4).
- **Unchanged:** `h2h_2026_11.star`, `known.json` and `MANIFEST` (re-pinned).
- **`expected.verify.json`** is keyed by physics file and regenerated by running (`PCBC_EXPECT=1`). Its diff is reviewed,
  and every changed count must fall in one of these classes. One outside them fails M4. As built, items 2, 3, 7, 8
  and 9 were widened after the regeneration showed what they had not predicted (each explained in §35.9.5); M4's
  check found the data agree with each widening, and records that the widenings were not predicted (§35.10).
  1. The retired parity codes go (`parity.net_split`, `net_merged`, `net_name`, `open_pin`). `NetReq(X)` ids become
     `Net(X)` or `Rail(X)`.
  2. `rail.partial` (W), twice per file per board: VIN and 5V, or VBUS and 3V3, are `Rail`s now; today they are
     `Net` plus `NetReq(volts=)`. Each Rail adds its `tolerance` verdict, `not_checked` in fast.
  3. Under the base files:
     - `spec.gap` 4 times on buck and twice on c3_usb (the tolerances of VIN, 5V, VBUS and 3V3; BOOT's and EN's kinds);
     - those rails are judged at their nominals (§32.2.6). buck's `part.rating_volts` on U1.EN stays. A rating today
       passed on a bound from those rails becomes `part.rating_not_checked` (on c3_usb, U2's VIN on VBUS), and no
       clearance or pin spacing is derived from them (c3_usb's `part.pin_spacing` facts go). Their clearance verdicts
       are `not_checked` in fast today already.
  4. `sch.field_name` (W), one per placed symbol spelling `LCSC Part`: 12 on buck kicad-r1, limits-r1 and limits-r2;
     19 on c3_usb kicad-r2.
  5. `parity.board_only` (N) on footprints the sheet draws goes: buck kicad-r1's 4 holes and 3 fiducials are symbols
     on its sheet (7 today, 0 then). It stays for footprints no sheet draws.
  6. buck kicad-r2: `spec.netlist_changed` (J_IN's and J_OUT's Value).
  7. The 4 pcbc-arm boards:
     - `spec.unknown_net` on every statement naming a root-labelled net, and `net.unstated` on those nets;
     - `spec.netlist_changed`, and `part.unbound` on every part;
     - so V2, and every verdict on an unresolved subject, not checked, and every fact a statement on such a subject
       raised goes with it (`analog.no_noise`, `net.volts_not_derived` on the unresolved names);
     - sheet-to-board parity at KiCad's counts.
  8. The `given/`-recorded gate files on the h2h boards: `spec.netlist_changed` (buck: R_EN_BOT and R_EN's Value;
     c3_usb: J1's footprint and its pins) replaces `parity.part_missing`, `parity.field`, `parity.footprint` and
     `part.lcsc`. The board's J1 is then bound through the h2h sheet to the h2h land and proven as under the
     gate-h2h-land file (`part.pad_gap_fab`, `part.mask_bridge`, `part.pin_spacing`): its verdicts and judge facts
     equal those under the gate-h2h-land file. On buck the h2h circuit puts EN on VIN through R_EN alone, so
     `part.rating_volts` on U1.EN appears (12 V against 7 V), as under the gate-h2h file.
  9. `part.registration`, `part.no_3d` and `part.pin_roles` counts follow the entries the library loads: every entry
     under `components/`, whichever file runs.
  10. The gate-h2h statements on the 8 global-label boards: verdicts equal to today's under `buck.gate-h2h.star` and
      `c3_usb.gate-h2h-land.star`, apart from item 1's id renames. The voltages are identical, by tol_pct = 0
      (question 10).
- **Tests renamed:**
  - `h2h_netlists_equal_the_spec` becomes `h2h_boards_equal_their_sheets`;
  - `c3_usb_example_is_the_h2h_circuit` becomes `c3_usb_example_record_equals_h2h_record`;
  - `buck_example_is_not_the_h2h_circuit` becomes `buck_gate_record_differs_from_h2h_by_r_en_bot`;
  - `the_gate_specs_hold_no_error_of_their_own` becomes `the_gate_physics_holds_no_error_of_its_own`, on `given/`.

### 32.12 The gate experiment

**Defaults** (questions 1 and 2):
- **When.** The gate runs on `285faef` with S0's given sheets, before M1. §31.4 says it can start.
  - The six board seed kinds are copper and land, which this change does not touch. M4 holds that to the dry run.
  - The kill switch decides whether verify exists at all (§0.8: measure before growing).
- **What the arms read:** SPEC.md, a given sheet (`given/<c>/`) and `netlist.json`. They draw only the board.
  - Every board seed is on the board.
  - The h2h already measured sheet drawing.
  - One circuit per cell removes a source of variance between runs.
  - C_model, arm (iv) and the fresh-session checker read the same three files.
- **Arm (v)** writes board.star, which §0.9 retires. It moves to M9 as "`spec init` on the given sheet, then the
  physics file from SPEC prose", scored on its board and on a requirement diff by id.

**The sheet seeds.** The board seeds cannot see what this change removes: the circuit's second copy. So four sheet
seeds measure the new path to a wrong board (§32.3.5).

| Seed | Sheet | Edit | The assembled board |
|---|---|---|---|
| `en_gnd` | `given/buck` | both `EN` labels renamed `GND` | the converter never starts |
| `fb_out` | `given/buck` | every `FB` label renamed `5V` (three: at U1, R_FB_TOP and R_FB_BOT) | the output regulates to about 0.6 V |
| `strap_dnp` | `given/buck` | R_EN_BOT marked DNP | 12 V on EN, rated 7 V |
| `decoupling_open` | `given/c3_usb` | what touches C_MCU_HF's pins removed (a wire, the 3V3 label, a GND symbol), both pins flagged no-connect | U1 loses its high-frequency decoupling |

- Each is applied to an arm's board and its sheet together: the board's pads take the sheet's nets, and its footprint
  takes the DNP flag, so parity holds. A net whose pads all move to one net is renamed so on every item; a track or via
  on a pad that left its net goes. Before G there is no arm's board on a given sheet, so M4's runs stand one in
  (`gate/sheet_seeds.py`): buck kicad-r1's board with every Value the sheet's and R_EN_BOT added (a copy of R_EN's
  footprint, unrouted), and c3_usb kicad-r1's with the gate's J1 land. Each seed is scored against that board and
  sheet unedited, recorded so (a catch is a fact or failing verdict the control's run does not hold).
- The record is rewritten by `spec record`, and every statement naming a net the edit removed is deleted, as a model
  clearing `spec.unknown_net` would.
- Scoring is the board seeds': a seed is caught when a new error fact or failing verdict names the seeded part or pin.
  It is scored for pcbc verify and for C_model's checker, which reads the mutated sheet and its `netlist.json`.
- **Runs, with the catches predicted by construction:**
  - at G, on `285faef`, where board.star holds the given circuit: 3 of 4 (`parity.pad_net` on all but `strap_dnp`,
    which no DNP handling sees);
  - at M4, before the needs: 2 of 4 (`strap_dnp` by the fitted circuit, `decoupling_open` by `pin.unbound`);
  - at M5: 4 of 4 is the acceptance.
- The sheet seeds are not in the kill rule. If at M5 pcbc catches no more of them than C_model does, the owner decides
  before M8 (question 22).

**When the harness moves to the new model (M4):**
- `render_spec.py` reads `pcbc check --json` on the physics files.
- `netlist.json` comes from KiCad's export through `lib/`.
- `tests/test_spec.py` is re-pinned.
- The gate-J1 controls pair the mutated board with `given/c3_usb`'s sheet.
  - A sheet copy cannot take KiCad's J1 by a field edit: its symbol has separate A4, A9, B4 and B9 pins where the
    h2h's has A4B9.
  - The footprints' paths then differ from that sheet's uuids: `parity.footprint_path` (W), which decides no verdict.
- Any change an arm makes to its record fails that run. The sheet seeds rewrite the record themselves, as above.

**The given sheets carry their symbols' instances** (found missing by M4's sheet seeds, fixed at M4's check,
§35.10): S0's emit wrote each placed symbol without its `(instances …)` block, and the pin's DRC parity, building its
own netlist of the sheet, then named an open pin's net by the symbol's uuid (`unconnected-(c8b83ec7-…-Pad12)`) where
the export names it by the Reference (`unconnected-(U1-IO0-Pad12)`): every open pin's pad a `net_conflict` no board
could clear. The emit writes the instances (§32.11.1), and `given/{buck,c3_usb}` were written again by it; their
exports are byte-identical and MANIFEST is re-pinned. The c3_usb stand-in's KiCad parity is 21 findings (its J1 and
Values), none an open pin's.

**Scoring a sheet seed:** a method disagreement (`verify.parity_differs`) is a fault of the tool, never a catch
(`gate/sheet_seeds.py`'s `DISAGREEMENTS`).

**M4's dry-run acceptance:**
- Every target on the 8 global-label boards and the controls gets the answer it got in §30.5's dry run (whose totals
  were 29 of 30 caught paired, 0 false passes, 0 false alarms).
- On the 4 pcbc-arm boards, each target the new model leaves unchecked (unresolved names, unbound parts) is listed from
  `runs.json` before the run, by construction only (`dry-run-m4/predict_unchecked.py`: S0's targets, the arms'
  recorded exports, the gate's physics files and the entries; nothing the stage under test wrote), and the listing's
  time kept (`predicted_at.txt`). None may become a false pass.
- The four sheet seeds run, and their catches are recorded against the prediction.

### 32.13 The skills (`~/pcbc-wt/kicad-skills/`)

**README.** There are now three sources:
- the sheet: the circuit;
- the physics file: the requirements;
- the board: the decisions.

The skills require pcbc (question 19). The flat YAML check spec goes, and with it the checkers' acceptance of two
spellings of one key.

| Skill | Change |
|---|---|
| **pcba-physics-spec** | The workflow: datasheets → the sheet → `pcbc spec init` → fill every GAP with a source → `pcbc check` clean → `compile --write-rules`. `references/spec-format.md` becomes §32.2's grammar; its YAML mapping goes. `spec_check.py` retires (`pcbc check`). `pcbphys.py` stays until the gate's result, with `test_pcbphys_agrees_with_compile`. The "two sources" table becomes the three above. |
| **pcba-schematic** | Every symbol carries Footprint, `MPN`, `LCSC` and Manufacturer, spelt so. Every net the physics file states is labelled. Net names are the physics file's names exactly. `spec record` follows a circuit edit the SPEC or the owner asks for, never one made to clear a fact: a statement naming a net the edit removed is a question for the owner, not a line to delete. `sch_verify.py` drops its netlist.json comparison and runs kicad-cli in the isolated environment (ERC 0.37–1.22 s, against 1.8–3.3 s). `sch_lint.py`'s connection rules were measured equal to KiCad 10.0.6's; the circuit is KiCad's own export now (§32.6), so the skill takes KiCad's netlist for its nets. |
| **pcba-parts** | A part is its entry under `components/`, found by (MPN, footprint name), passives included, with ratings and their source. An entry carries the needs its datasheet states (enables, straps, a feedback reference) with `needs_source`. The sheet's fields must equal the entry's. |
| **pcba-placement**, **pcba-routing** | Inputs come from `pcbc check --json` and `verify --fast`. Their scripts retire after the gate if it passes. `pairs-and-planes.md` states that the neck at J1's 0.3 mm pads counts as uncoupled length under V8 and is budgeted. |
| **pcba-kicad-files** | `.kicad_dru` and the owned keys are written only by `compile --write-rules`. A net's name is the sheet's, exactly. |
| **pcba-prefab-review** | "Parity both ways" becomes board ↔ sheet, and physics ↔ sheet (resolution and the record). Every finding gives the measured value, the limit, the limit's source and the place. EN's absolute maximum and the voltage clearance are review items. READY needs full `verify` ok. |
| **pcba-jlc-fab** | The profile is `Board(fab=)`. The model makes the package in KiCad; pcbc checks the board it comes from (full `verify` ok), and makes nothing (direction §0.9). |

**Eval round 2** adds the skills eval's open assertions:
- `uncoupled_mm` written with its source;
- the voltage clearance from IPC-2221C B2 (0.1 mm at 12 V and at 5 V, under the fab's 0.127 mm);
- EN at 12 V against 7 V reported by `part.rating_volts`, under the as-written physics file;
- a new task, `buck-spec-init-and-fill`.

### 32.14 What is removed, and how

**How.** One deletion commit, stage M8, after the circuit needs (M5) and the examples (M6), so no kept crate loses an
input. Its parent is tagged `parked/board-star-2026-11` (question 17).
The as-built section lists every removed path, its tests, and `git checkout parked/board-star-2026-11 -- <path>`.
Parked code is not kept compiling.

**Removed:**
- **Crates:**
  - `crates/pcbc-place`: `place --draft` is cut (direction §0.9), so nothing keeps the placer. Verify's one use of it,
    `placement_rules` (a part's own pads at 0 mm), moves into `pcbc_verify::rules`;
  - `crates/pcbc-sch`: 7,783 lines, 30 tests;
  - `crates/pcbc-stage`: 2,772 lines, 34 tests. Its `tests/kat.rs` rule tests moved to
    `pcbc-verify/tests/kat_rules.rs` at M4, and its pair-suffix KAT to pcbc-compile.
- **pcbc-judge:** `draw.rs`, `draw_tests.rs`, `lines.rs`, `Board::placed`, `dru::width_rules`, and its dependencies on
  pcbc-place and pcbc-lang. Its other tests were rebuilt at M4 (§32.17).
- **pcbc-kicad:** `sheet.rs`, `call.rs`, and `board.rs` except its group writer. The arbiter's copy calls
  `board::group`, so the writer moves into `pcb.rs`.
- **pcbc-lang:** `sch.rs`, `layout.rs`; the board table and every `Stmt` only it lists; the circuit, schematic and
  layout roles; `NC`; `DROPPED`; `load_board`, `load_schematic`, `load_layout`, `layout_from_text`; `edit.rs`'s copper
  functions; the generic-passive builder (its value parser moved to `pcbc_model::num` at M2, which `assemble` reads).
- **pcbc-model:**
  - `sch.rs`, `prim.rs` and `pairs.rs` go (`dp_member` moves to compile);
  - `layout.rs`, `placed.rs` and `copper.rs` are cut to what pcbc-judge and pcbc-verify import, measured at M8, not
    written ahead. By today's imports it holds at least `mm`, `nm`, `Nm`, `mm_text`, `Rect`, `Pose`, `Turn`, `Side`,
    `grid_toward`, `grid_nearest`, `GRID_NM`, `LayoutCore`, `Place`, `Anchor`, `Keepout`, `KeepoutWord`, `FiducialDecl`,
    `BoardGroup`, `PlacedPad`, `PlacedHole`, `PlacedBoard`, `copper_of` and `LinkKey` (§32.16 row 12);
  - `Instance` loses `trace` and `refused`, and gains `uuid`, `fields`, `flags` and `footprint`; its `at` is the
    symbol's line, and `quantity` stays;
  - `Design.source` becomes `Design.physics`.
- **pcbc-cli:** the removed commands, `tests/sch.rs`, `--project`.
- **The examples' files** listed in §32.11.1, `tools/migrate_board.py` and `tools/emit_projects.py`.
- **Codes:**
  - the 85 of pcbc-sch, placement, draw, rip and route (§32.16 row 10's 85 and S0's `sch.stacked_nets`, less
    `stage.write`, which `pcbc_ext::record` and, from M3, `spec init` and `spec record` emit too);
  - `move.*`; `copper.*` except `copper.layer` and `copper.no_source`;
  - `cli.not_yet`;
  - the codes retired in §32.2.7, §32.3.4 and §32.7.

**A constraint on every stage.** `every_emitted_code_is_explained` (`pcbc-model/src/codes.rs`) already holds both
ways: every emitted code is in `CODES`, and every code in `CODES` is emitted at exactly its severities. So each stage
adds each new code together with its emitter, and removes each retired code with its last emitter.

**Codes added by this section:**

| Code | Severity | Stage | Meaning |
|---|---|---|---|
| `spec.gap` | E | M2 | A required value is GAP |
| `spec.auto_net` | E | M2 | A statement names a KiCad-made net name |
| `spec.not_fitted` | E | M2 | A requirement names a part, pin or station outside the fitted circuit (DNP, out of the BOM, not on the board) |
| `spec.no_record` | E | M2 | The top physics file has no `Netlist()` |
| `spec.netlist_changed` | E | M2 | The sheet's netlist, parts or flags differ from the record |
| `spec.net_renamed` | E | M2 | A recorded net's exact pins now carry another name |
| `spec.exists` | E | M3 | `spec init` would overwrite a physics file |
| `net.unstated` | E | M2 | A net the sheet names that no Ground, Rail or Net states (`net.duplicate` now means stated twice) |
| `part.unbound` | E | M2 | No entry matches the symbol's (MPN, footprint name) |
| `part.ambiguous` | E | M2 | Two entries match |
| `part.symbol_differs` | E | M2 | The sheet's embedded symbol pins differ from the entry's |
| `part.value_differs` | E | M2 | The sheet's Value differs from the entry's `value` |
| `part.lcsc_differs` | E | M2 | The sheet's `LCSC` differs from the entry's `lcsc` |
| `part.pin_split` | E | M2 | Pins of one name sit on different nets |
| `sch.unannotated` | E | M1 | A part reference ends in `?` (from M1b, in KiCad's export) |
| `sch.duplicate_reference` | E | M1 | Two symbols that are not one part's units carry one reference |
| `sch.pin_on_two_nets` | E | M1b | KiCad's export puts one pin (reference, number) on two nets |
| `sch.no_kicad` | E | M1b | No kicad-cli: the circuit is KiCad's export |
| `sch.export_failed` | E | M1b | KiCad's export failed or does not read; the fact carries KiCad's message |
| `sch.not_cached` | W | M1b | The circuit could not be cached under `<project>/.pcbc/` |
| `ext.unpinned` | W | M1b | kicad-cli is not pcbc's pinned KiCad |
| `sch.field_name` | W | M2 | A placed symbol spells a BOM field another way; not read |
| `parity.pin_without_pad` | E | M4 | A sheet pin no pad of its footprint carries |
| `parity.footprint_field` | E | M4 | The footprint's `lib_id` is not its symbol's Footprint field |
| `parity.value` | E | M4 | The footprint's Value is not its symbol's |
| `parity.attributes` | E | M4 | DNP or BOM flags differ |
| `parity.footprint_path` | W | M4 | A footprint's `path` is not its symbol's uuid |
| `verify.parity_differs` | E | M4 | KiCad's parity and fast's differ for one (reference, fast code) |
| `pair.kicad_unrecognised` | W | M4 | KiCad would not read the Pair's nets as a pair |
| `circuit.strap` | E | M5 | A pin's net can never reach the voltage its entry needs it to reach |
| `circuit.setpoint` | E | M5 | A regulated pin's net, at the rails' nominals, never meets its reference range |
| `circuit.floating` | E | M5 | A pin its entry says must be driven is on a net with no DC path to a source |
| `circuit.not_checked` | W | M5 | A need the derivation cannot judge, naming what is missing |

**Codes whose meaning changes:**
- `parity.pad_net`, `parity.field`, `pin.unbound` and `spec.unknown_net` keep their codes, read against the circuit.
- `pin.unbound` also fires on an open pin of a two-terminal part, flag or not (§32.3.4).
- `baseline.regression` also covers a requirement gone with its subject (§32.8).
- `net.volts_not_derived` is not repeated for a net whose GAP names the cause.
- `load.read` also names a physics file that cannot be read (`spec record` on a project with none), and `stage.write`
  a physics file `spec init` or `spec record` could not write (M3): neither failure is a new kind of fact.

### 32.15 Where the three designs disagreed

| Topic | physics-file | sch-reader | migration | Chosen, and why |
|---|---|---|---|---|
| How fast reads the circuit | an interface; kicad-cli as a fallback | a Rust reader, checked by KiCad in full | KiCad's export with a cache; a Rust reader plugs in | the Rust reader. 0.38–1.05 ms against 0.30–1.20 s, and fast without KiCad. No fallback: one reader, closed lists, KiCad as its known answer on every full run. |
| Net names | exact | exact | strip a root `/` once, as "the one namer" | exact. KiCad's rules and classes match exact names, and a strip is the second spelling the five namer sites exist for. |
| The record | `Netlist(sheet, nets, parts = (Value, MPN, footprint))` | `Circuit(nets, parts = (uuid, footprint, LCSC, Value))` | a canonical sha | `Netlist(nets, parts = (Value, MPN, footprint), flags)`. The reviewer reads it; a sha says nothing in a diff, and a uuid nothing in review. The stem finds the file. LCSC is held live. |
| The record's command | `spec sync` | none | `spec record` | `spec record`: the verb says what it writes, and nothing else changes |
| Drift codes | `spec.drift` | `spec.netlist_changed`, `spec.reference_renamed` | `spec.netlist_stale` | `spec.netlist_changed` and `spec.net_renamed`. Without uuids a re-annotation is named as the parts added and removed. |
| Part identity | (MPN, footprint) | LCSC | (MPN, footprint) | (MPN, footprint). LCSC is optional (§0.7), the gate's J1 has none, and MPN alone names two J1 lands. |
| Passives | an entry per MPN | not addressed | the stdlib land by name; `part.no_ratings` | an entry per MPN, as the owner's question 8: one binding rule, and the ratings and tolerance the EN divider needs live there |
| Binding codes | `part.unproven`, `part.symbol`, `part.value`, `part.lcsc` | `parity.symbol`, `part.unknown_lcsc` | `part.unbound`, `part.ambiguous` | `part.unbound`, `part.ambiguous`, `part.symbol_differs`, `part.value_differs`, `part.lcsc_differs`. `part.symbol`, `part.value` and `part.lcsc` already exist with other meanings (§32.16 row 20). |
| A statement on a KiCad-made name | W, `spec.generated_name` | E, `spec.auto_net` | none | E, as question 4: re-annotation renames it |
| Open pins | `part.pin_open` | ERC only | none | `pin.unbound`, read from the sheet in both modes, and on a two-terminal part whatever its flag; ERC as well in full |
| Where the Design is built | `pcbc_check::design::assemble` | from the reader | a new crate, `pcbc-circuit` | `assemble` in pcbc-check: binding is check's job (§2), and a crate is added only with a step that needs it. pcbc-check gains a pcbc-kicad dependency. |
| Ratings | part.star | part.star | a per-part statement in the physics file | part.star: a rating is the part's, whatever the board |
| Net statements | `Ground`, `Rail`, `Net` | `NetReq` kept | `NetReq` and a per-net kind | `Ground`, `Rail`, `Net`: one statement per net, one spelling per state |
| Fast and KiCad | never | never | may run the netlist export | never: follows from the reader |
| Two methods disagreeing on parity | none | `verify.methods_disagree` | `parity.methods_disagree` | `verify.parity_differs`, a code of its own, through §32.7's type map; `verify.methods_disagree` keeps its one meaning |
| `net_split`, `net_merged`, `net_name` | none | retired; pad by pad as KiCad | kept, against the netlist | retired. Pad by pad equals KiCad's own rule, so full mode can hold the two to each other per (reference, code). |
| The corpus's gate physics | one file for both circuits | none | one file per recorded circuit | one top file per recorded circuit over a shared function. The record is a circuit, so one file on two circuits always has one of them changed. |
| When the gate runs | not addressed | not addressed | after M4 | before M1, on `285faef` (question 1) |
| Sheet readability | none | W, counted as regressions | none | deferred (question 15): the baseline counts only errors, and no step needs it before the gate |
| Requirement ids across the change | none | none | "survive" | all but `NetReq(X)` survive; `NetReq(X)` → `Net(X)` or `Rail(X)`, pinned by a test |
| pcbc-model deletions | none | none | `layout.rs`, `placed.rs`, `copper.rs` deleted | cut, not deleted: the judge, verify and the draft placer import them (§32.16 row 12) |
| GAP misuse codes | `lang.gap_optional`, `lang.gap_used`, `lang.unknown` | none | none | the existing `lang.type` and `load.eval`: no code that only renames an error |
| Footprint missing on a symbol | `sheet.no_footprint` | none | none | `part.unbound`, naming the empty field |
| Rust emitter's labels | none | none | none (assumed a match) | global labels from S0: the emitter writes local ones today, so the c3_usb example would name nets `/USB_DP` and not equal the h2h record |

### 32.16 Claims about the current code, checked

| # | Claim | Finding |
|---|---|---|
| 1 | `NetKind` must become {Ground, Power, Signal, Switch, Analog} | It already is (`pcbc-model/src/design.rs:16`). Only who sets it changes, and it gains `Unlabelled` (§32.2.3) and `Owed` (§32.2.2, M2). |
| 2 | The root `/` is stripped in `parity::spec_name` and `parse_netlist` | Confirmed (`pcbc-verify/src/parity.rs:49`, `pcbc-ext/src/lib.rs:457`), and in three more places: `full::kicad_namer` (`full.rs:202`), `places.rs:163` and `full.rs:694`. Five sites, the "written four times" of §31.2. All go. |
| 3 | KiCad's SPICE exporter writes GND as node 0 | **Corrected:** KiCad 10.0.6 writes the name as it stands (`C_OUT1 5V GND 22u`; and `/SW` on pcbc-r1). ngspice-47 reads `GND` and `gnd` as node 0, and not `/GND` or `AGND` (`merge/spice/`). The rule of §32.4 rests on ngspice. |
| 4 | KiCad 10 writes `pinfunction` as `NAME_NUMBER` | Confirmed: `BOOT_6`, `3V3_3`, `1_1`. |
| 5 | The pcbc-arm sheets have no Footprint on any placed symbol | Confirmed on all 4: every placed symbol's Footprint, `MPN` and `LCSC` are absent. |
| 6 | buck kicad-r1 spells `LCSC Part` on all 15 BOM parts | **Corrected:** on all 12 placed parts; the other 3 are `lib_symbols` cache entries. Placed symbols spell `LCSC Part` on buck kicad-r1, limits-r1, limits-r2 (12 each) and c3_usb kicad-r2 (19), and `LCSC` on the other four global-label sheets. c3_usb kicad-r1's 6 `LCSC Part` are cache-only. |
| 7 | Two J1 entries share an MPN | Confirmed: both `mpn="TYPE-C-31-M-12"`, on `USB-C_SMD-TYPE-C-31-M-12_1` and `USB_C_Receptacle_HRO_TYPE-C-31-M-12`; KiCad's has no `lcsc`. |
| 8 | `J1.A6`, `J1.A7` and `J1.VBUS` name pins of both symbols | Confirmed on KiCad's: numbers A6 and A7, and four pins named VBUS. |
| 9 | pcbc-sch is 7,783 lines with 30 tests; pcbc-stage 2,772 with 34 | Confirmed. |
| 10 | 85 sch, placement, draw, rip, route and stage codes | Confirmed: sch 24, place 43, draw 9, route 6, rip 2, stage 1, of 342 codes in `codes.rs`. |
| 11 | Delete `pcbc-kicad/src/board.rs` | **Corrected:** `pcbc_verify::copy` calls `pcbc_kicad::board::group` and uses `pcbc_model::layout::BoardGroup`. The group writer stays. |
| 12 | Delete `pcbc-model`'s `layout.rs`, `placed.rs`, `copper.rs` | **Corrected:** pcbc-judge and pcbc-verify import them (layout in 12 files of each; placed in 6 of the judge's; copper in 6), and so does pcbc-place (`Pose`, `Turn`, `LayoutCore`, `Keepout`, `BoardPrim`, `Side`, `grid_toward`, `on_grid`, `footprint_id`, `GRID_NM`, `OUTLINE_STROKE`, `RefText`, `SilkCut`, `SilkShape`, `copper_of`). They are cut to what the draft placer and the judge import after M7. |
| 13 | §25.9.3 item 4: the compiled rules include pair rules through `inDiffPair` | **Not built:** `pcbc_verify::rules::compiled` writes the canary, placement rules, pads of one part, net rules and, in a run, group rules. `inDiffPair` appears only in `pcbc_model::pairs`' comment and `pcbc-stage/tests/kat.rs`. §25.9.3 is to be fixed in M4's commit. |
| 14 | pcbc renames pair nets | Only pcbc-sch calls `pair_labels`; nothing in verify, judge or compile does. |
| 15 | `Instance` loses `quantity`; `voltage.rs` reads Value strings | **Corrected:** `voltage.rs:359` reads `inst.quantity` and `part.ratings.tol_pct`. `quantity` stays, parsed by assemble. |
| 16 | Requirement ids survive the change | **Corrected:** an id is the statement name plus `Subject::key` (`spec.rs:105`). `NetReq(X)` ids change; every other statement's ids are equal. |
| 17 | The examples state 1, 10, 10 and 12 requirements | Consistent, counting statements without Board and Plane; with them, 3, 12, 12 and 15. By requirement id they are 1, 10, 12 and 14 (S0's `requirement_ids.json`): a `NetReq` naming two nets gives one id per net (c3_usb's and node's `NetReq(USB_DP, USB_DN)` and `NetReq(CC1, CC2)`). |
| 18 | `sch.unannotated` follows KiCad's annotation check | **Corrected:** kicad-cli warns "annotation errors" on buck kicad-r1 and pcbc-r1, which have no `?` reference (their references are the SPEC's, such as `R_EN`; pcbc-r1 adds two `#PWR`). The reader refuses only `?`. |
| 19 | Calling a removed statement gives `lang.unknown` | No such code exists. Starlark's unknown-name error is `load.eval`, as it is for any unknown name today. |
| 20 | `part.symbol`, `part.value`, `part.lcsc` for the new binding facts | Each already means something else: a symbol that does not parse (E), a passive value pcbc does not read (E), a part with no LCSC (N). Hence new codes. |
| 21 | pcbc-check depends on pcbc-model and pcbc-lang, and reads parts through `Index::resolve` | **Corrected:** its one dependency is pcbc-model; pcbc-lang is a dev-dependency (`pcbc-check/Cargo.toml`). It reads parts through `Index::resolve` (`pcbc-check/src/lib.rs:137`). assemble adds pcbc-kicad, and `load_library` stays in pcbc-lang. |
| 22 | `Component(symbol=, footprint=)` can name `@pcbc//` files | **New:** today they name files in the part directory. Only the generic-passive builder reads `@pcbc//symbols` and `@pcbc//footprints` (`build.rs:1088`). |
| 23 | The base corpus specs give VIN and 5V as `NetReq(volts=)` | Confirmed (`buck_spec.star`), so the gate files' tol_pct = 0 reproduces today's voltages, and today's files raise no `rail.partial`. |
| 24 | The Rust emitter's sheets match the h2h names | **Corrected:** `pcbc_sch::emit` writes local labels (`(label "SW")` in the emitted buck), which KiCad names `/SW`. Hence S0's change to global labels. |
| 25 | `cli.not_yet` covers only `fetch` | It covers `fab`, `build`, `tool`, `fetch` and `migrate-board` (`main.rs:270-274`). |
| 26 | A `Net` with only a kind is harmless | Today `spec.empty` (W) fires on a requirement with no number (`pcbc-check/src/spec.rs:356`). §32.2.2 exempts a net statement. |
| 27 | Full mode's `parity.sheet` compares KiCad's netlist with the spec | **No such code:** `codes.rs` has none. Full mode parses KiCad's netlist only to report `ext.failed` (`full.rs:672-674`). `sch.reader_differs` was to be new; it is not built (question 13). |
| 28 | The schematic reader can take a `ProjectFiles` | **No such type.** `ProjectFile` and `KicadProject` are pcbc-ext's (`project.rs:16-34`), and pcbc-ext depends on pcbc-kicad. Hence their move (§32.6.3). |
| 29 | `project::read` reads a project without a board | **Corrected:** it requires `<stem>.kicad_pcb` (`project.rs:173-188`). The board becomes optional (§32.6.3). |
| 30 | A new guard `every_code_is_emitted` is needed | **Exists:** `every_emitted_code_is_explained` asserts both ways (`codes.rs`, test body). |
| 31 | Parts load through a `Library::load` | **Not built:** parts load only through the `part()` statement (`pcbc-lang/src/lib.rs`, `load_part` evaluates the board line `part(rel)`). `load_library` is new (§32.3.2). |
| 32 | `spec record` needs a new span editor | **Exists:** `pcbc-lang/src/edit.rs` finds top-level calls with Starlark's parser and splices their bytes. It is kept and generalized. |
| 33 | DNP is handled somewhere in the circuit path | **Nowhere:** no DNP reading in pcbc-compile, pcbc-check, pcbc-model, pcbc-verify or pcbc-lang. |
| 34 | `place --draft` has a driver outside pcbc-stage | **No:** the driver is `pcbc-stage/src/place.rs` (`load(board)` → `load_board`, line 279). It was to move to `pcbc_place::draft` at M7; `place --draft` is cut since (direction §0.9). |
| 35 | Today's `pin.unbound` refuses a no-connect flag on a passive | **No:** a pin bound to `NC` is exempt whatever its part (`pcbc-check/src/circuit.rs:142-149`). The two-terminal rule is new (§32.3.4). |
| 36 | The buck divider's reference is cited somewhere | Confirmed: `examples/buck/buck.star` cites SLVSD26C §5.5, VFB 0.581 / 0.596 / 0.611 V. |

### 32.17 Tests

**The circuit in a test.** The check, compile, judge and verify tests state their circuits with
`pcbc_kicad::circuit::testkit` (§32.6.3) and their requirements as physics-file text; tests about reading a real
sheet use the corpus, `given/` or the examples. Each existing test that judges something still kept gets a twin on the
new path in the stage named below. Its board.star original goes in M8's deletion. Tests of retired codes get no twin.

| Existing tests | Count | Twin or move, and when |
|---|---|---|
| `pcbc-check/src/tests.rs` | 58 | M2: binding, resolution, spec consistency, paths, topology, grounds. M3: those that run through the CLI. Built: 51 twins in `pcbc-check/tests/sheet.rs`; none of them runs through the CLI, so M3's CLI twins are of check's CLI tests in `pcbc-cli/tests/examples.rs` (determinism, the fact shape and sources, the stamp, the exit codes), in `pcbc-cli/tests/project.rs`; the rest of `examples.rs` is M6's. No twin for the 7 of retired codes or retired syntax (`net.ground_volts`, `rail.missing`, `net.undeclared`, `pin.unknown`, `instance.*`, a part placed by a helper) or the code-table guard, which covers both paths. |
| `pcbc-lang/tests/lang.rs` | 13 | M2: `load()`, `@pcbc//`, sources, `lang.type`, `load.eval` on physics files. Built in `pcbc-lang/tests/physics.rs`: the loader's (round trip, the table's absences, listings and models, helpers and `@pcbc//`); the sheet and layout files' tests have no twin (§32.2.7) |
| `pcbc-compile/tests/compile.rs` | 33 | M4. Built: all 33 in `pcbc-compile/tests/physics.rs`, each circuit a testkit sheet and each passive a `components/` entry (its value, tolerance and ratings the entry's), each requirement physics text written anew; every known answer compile.rs's, the missing inputs named `Net("S", volts=)`. M4's four new compile tests run on the recorded sheets (`pcbc-compile/tests/sheet.rs`) |
| `pcbc-judge`: `src/tests.rs` 26, `src/links_tests.rs` 19, `tests/h2h.rs` 7 | 52 | M4: scenes from testkit sheets and board text; `h2h.rs` on the corpus physics files. `draw_tests.rs` goes with `draw.rs` at M8. Built: `tests/h2h_physics.rs`, `h2h.rs`'s 7 on each circuit's base physics file and kicad-r1's recorded export, every known answer unchanged; `links_tests.rs`'s 19 cases (`links_cases.rs`) run on both circuit sources with one set of answers (`sheet_kit` the sheet path's); `src/sheet_tests.rs`, 19 twins of `tests.rs` on KiCad board text judged with links inferred, three answers derived again where the inferred judge holds the rule otherwise (a branch is three segments at a point; one junction 0.241421 mm past the pad; the tee point found at the trunk's start). Of `tests.rs`'s other 7, a link's width and necks and a layer change's vias are V4's and V5's (`pcbc-verify/tests/width.rs`), and 5 test board.star's layout language and placer (no twin) |
| `pcbc-verify/tests/`: arbiter 17, baseline 14, corpus 30, edits 5, mutations 7, record 13, slow 11, width 12 | 109 | M4, moved in place: `common::spec` names the corpus physics file and the project, not `examples/<b>/<b>.star` |
| `pcbc-place/tests/examples.rs` | 3 | none: parked at M8 with pcbc-place (`place --draft` is cut) |
| `pcbc-cli/tests/`: `baseline.rs` 2, `examples.rs` 23 | 25 | M4 (`baseline.rs`), M6 (`examples.rs`) |
| `pcbc-stage/tests/kat.rs` | 9 | M4: all nine to `pcbc-verify/tests/kat_rules.rs`, the pair-suffix KAT with them (it runs kicad-cli through verify's harness; compile's `a_pair_kicad_does_not_read_as_a_pair_is_stated` cites it) |
| the rest of pcbc-stage (25), pcbc-sch, `pcbc-cli/tests/sch.rs` | | none: parked at M8 |

**New tests, by stage.**

- **M1 and M1b, pcbc-kicad and pcbc-ext (the circuit).** M1's reader and its tests are gone (§32.21); what stands:
  - pcbc-kicad, on the pinned KiCad's recorded exports (`tests/fixtures/circuit/`, each sheet hand-written and its export
    recorded by `record.py`): `the_flags_and_fields_are_kicads` (DNP, out of the BOM, not on board, a hole, fields as
    KiCad reads them), `a_pins_name_is_its_library_symbols_and_its_function_the_chosen_one`,
    `each_sheet_instance_is_kicads` (one sub-sheet placed twice), `a_shared_pin_wired_apart_is_on_two_nets`,
    `one_number_drawn_at_two_points_is_on_two_nets`, `two_symbols_of_one_reference_are_refused`,
    `a_unit_drawn_twice_is_refused`, `an_unannotated_reference_is_refused`, `a_no_connect_flag_marks_its_net`,
    `the_corpus_circuits_are_kicads` (the 12), `each_uuid_path_is_its_footprints_path` (the 8 boards KiCad's update
    wrote), and `kicads_netlist_reads_every_component_libpart_node_and_net` (`netlist::read` on every recording,
    KiCad 10.0.6's two parser fixtures among them).
  - pcbc-kicad's unit tests: `a_netlist_reads_its_sheets_components_libparts_and_nets`,
    `text_that_is_no_netlist_is_refused`, `kicads_own_names_are_known_by_their_form`, `pin_numbers_sort_naturally`.
  - The testkit: `a_stated_circuit_reads_as_its_parts_and_nets`,
    `a_pin_stated_on_two_nets_reads_as_kicads_export_of_it`, `a_flag_on_a_wired_pin_is_a_mistake_in_the_test`,
    `a_flag_on_a_no_connect_pin_is_a_mistake_in_the_test`, `a_pin_no_part_has_is_a_mistake_in_the_test`.
  - pcbc-ext, with a stand-in kicad-cli (a script that writes a recorded export and counts its calls):
    `a_change_to_any_file_the_export_reads_exports_again` (the cache: a byte added to the root sheet, the sub-sheet or
    the project file exports again, another kicad-cli exports again, a board added or edited does not),
    `a_kiface_replaced_exports_again`, `a_cache_edited_by_hand_is_exported_again`,
    `what_kicad_says_on_a_good_export_is_a_fact`, `an_export_that_fails_is_a_fact_with_kicads_message`,
    `an_export_by_another_kicad_is_unpinned`, `a_circuit_that_cannot_be_cached_is_said_so`,
    `the_recordings_are_the_pinned_kicads`, `no_kicad_is_an_error`.
  - The slow tier, on the pinned kicad-cli: `the_recordings_are_kicads_exports_today` (every fixture and corpus
    project exported live equals its recording, and says what `record.py` heard) and
    `a_project_library_is_no_input_of_the_circuit`.
- **M2, pcbc-lang:**
  - `gap_is_accepted_only_in_required_fields`, `gap_has_no_operations`.
  - `the_physics_table_has_no_circuit_schematic_or_layout_role`, `a_board_statement_is_unknown_in_a_physics_file`.
  - `the_record_is_only_in_the_top_file`, `a_net_is_stated_once`, `a_net_with_only_a_kind_is_not_empty`.
  - `a_component_may_name_the_stdlib_symbol_and_land`, `a_component_may_not_mix_stdlib_and_local_files`.
  - `the_library_loads_every_part_star_under_components` (`HRO/TYPE-C-31-M-12-KiCad` included).
  - As built besides: `a_loaded_physics_file_round_trips_through_json`, `the_physics_table_says_which_absence_is_which_fact`,
    `a_physics_file_loads_the_standard_library_and_helpers`, `angles_is_a_board_fact_declared_once`,
    `the_librarys_listings_and_models_are_read`; from the independent check,
    `a_record_spec_record_would_not_write_is_refused`.
- **M2, pcbc-check** (`tests/sheet.rs` on the testkit, `tests/corpus.rs` on the corpus's recorded circuits):
  - Resolution: `a_requirement_naming_a_net_the_sheet_lacks_is_an_error`, `an_unstated_sheet_net_is_an_error`,
    `an_unlabelled_net_needs_no_statement`, `root_label_names_are_kicads_exactly` (the SW-against-/SW fact names /SW),
    `a_kicad_made_name_is_no_subject`.
  - The record: `drift_names_each_changed_net_and_part`, `a_renamed_net_with_equal_pins_is_named_as_such`,
    `a_flag_change_is_drift`.
  - Binding: `a_part_is_found_by_mpn_and_footprint` (the two J1 lands), `an_unbound_part_is_an_error`,
    `an_unwired_part_still_binds`, `a_part_out_of_the_bom_binds_no_entry`, `sheet_symbol_pins_equal_the_entrys`,
    `the_lcsc_field_equals_the_entrys`, `a_passive_value_is_compared_as_a_quantity`,
    `pins_of_one_name_on_two_nets_are_refused`, `a_misspelt_bom_field_on_a_placed_symbol_is_named`.
  - The fitted circuit: `a_dnp_part_is_bound_but_not_fitted`, `a_requirement_on_a_dnp_part_is_an_error`.
  - Open pins: `an_open_pin_without_a_no_connect_flag_is_unbound`,
    `a_two_terminal_part_with_an_open_pin_is_unbound_flag_or_not`, `the_corpus_flags_raise_no_unbound_pin` (the 28 on
    c3_usb).
  - As built besides: `the_record_is_the_circuits_and_reads_back`; on the corpus,
    `the_global_label_boards_bind_every_part`, `the_pcbc_arms_bind_no_part`,
    `a_part_is_found_by_mpn_and_footprint_on_the_corpus` (the two J1 lands; the testkit's test holds the key and
    `part.ambiguous`), `the_corpus_physics_gives_section_32a_facts`, `the_corpus_records_are_their_circuits`,
    `the_kicad_r1_records_against_every_sheet` (§32.5's measurement), and `requirement_ids_map_from_board_star` on the
    corpus's six top files (the examples' at M6).
  - From the independent check (§32.22): `a_gap_ends_each_verdict_it_stops_in_its_own_fact`,
    `a_plane_names_its_net_as_kicad_does`, `a_bridge_at_a_part_outside_the_fitted_circuit_is_not_fitted_alone`,
    `flags_in_another_order_are_no_drift`, `a_requirement_on_an_unbound_part_is_not_judged`,
    `a_passive_value_equal_only_as_the_same_quantity`, `a_conflict_names_the_statement_written`,
    `a_missing_net_input_names_the_physics_statement`; on the corpus, `the_files_both_tables_read_are_value_files`.
- **M3, pcbc-lang:** `edit_replaces_only_the_named_call` (in `edit.rs`).
- **M3, pcbc-check (init and the record's rewrite; `tests/init.rs`):**
  - `init_on_the_corpus` (§32.4's rows, evidence per arm), `init_writes_no_number_outside_the_record`,
    `init_then_check_errs_only_on_the_gaps`, `init_states_no_kicad_made_name`.
  - One rule each, on what the export carries: `init_reads_ground_as_ngspice_does` (a stated circuit with a net of
    each name ngspice-47 answered, `tests/fixtures/ngspice/ground.txt`: `0`, `GND`, `gnd`, `Gnd`, `gNd` ground; `/GND`,
    `AGND`, `GND1`, `GNDA`, `00` not), `init_rail_evidence_from_roles_and_pin_types` (a stated circuit: a role declared
    on an `unspecified` pin, a `power_out` type with no role, a `power_in` type its entry declares an input, an unbound
    part by type, `/GND` a rail by its pins), `init_reads_a_part_out_of_the_bom_by_its_types` (a part out of the BOM by
    its types, a DNP part by its entry), `init_names_the_parts_it_reads_by_their_types` (the corpus's pcbc arms: each
    power net names its unbound parts) and `a_power_symbol_or_pwr_flag_is_no_rail_evidence` (a hand-written sheet
    with both, `tests/fixtures/circuit/power_symbols/`, exported by the pinned KiCad: neither is in the circuit).
  - `record_rewrites_only_its_statement` (byte equality outside the extent, on the gate's file rewritten for
    `given/buck`).
- **M3, pcbc-cli (the commands and the CLI's twins of check's; `tests/project.rs`, on the given circuits' projects with
  a stand-in kicad-cli writing their recorded exports):** `init_refuses_an_existing_file` and
  `a_boardless_project_inits_and_checks` (`given/buck`; the refusal is the writer's and the project needs its export,
  so both run the command), `init_names_a_fab_profile`, `a_physics_file_that_cannot_be_written_is_a_fact`,
  `spec_record_absorbs_the_sheets_change`, `spec_record_appends_or_refuses`, `check_on_a_project_speaks_as_check_does`
  (the twins of `examples.rs`'s `check_is_deterministic`, `every_fact_has_one_shape_and_the_requirements_carry_their_sources`
  and `the_stamp_names_every_file_read`, and an exit 0 on a project with no error), `a_physics_file_named_elsewhere_is_read`,
  `no_kicad_is_an_error`, `lang_describes_the_physics_table`, `check_compares_no_record_of_a_file_that_stops`,
  `a_write_that_fails_partway_leaves_nothing` (a file-size limit cuts the write short),
  `a_circuit_with_errors_is_not_recorded` (`tests/fixtures/circuit/duplicate_reference/`); the slow tier
  `a_boardless_project_inits_and_checks_on_the_pinned_kicad`.
- **M4, pcbc-compile:**
  - `en_at_12v_fails_on_the_h2h_sheet_and_passes_on_the_divider`: one physics file, two sheets.
  - `a_gap_tolerance_judges_ratings_at_the_nominal` (EN fails at VIN's 12 V; U1.VIN's 30 V rating is not checked).
  - `a_dnp_divider_leg_puts_vin_on_en` (R_EN_BOT DNP on `given/buck`: `part.rating_volts`).
  - `a_pair_kicad_does_not_read_as_a_pair_is_stated`, with its KAT on kicad-cli (`USB_DP` and `USB_DN` read as a pair).
- **M4, pcbc-verify:**
  - Parity: `h2h_boards_equal_their_sheets` (0 on the 8; KiCad's counts by kind on the 4),
    `fast_parity_equals_kicads_on_every_recorded_project` (through §32.7's map),
    `a_value_difference_is_parity_value` (with its KAT on kicad-cli), `a_footprint_path_off_its_symbol_is_stated`.
  - The corpus: `c3_usb_example_record_equals_h2h_record`, `buck_gate_record_differs_from_h2h_by_r_en_bot`,
    `c3_gate_requirements_resolve_on_both_j1_lands`, `the_gate_physics_holds_no_error_of_its_own`,
    `gate_physics_reproduces_the_corpus_expected_verdicts` (the 8 global-label boards).
  - The process: `requirement_ids_map_from_board_star` (built at M2 in pcbc-check on the corpus's files; at M4 on the
    corpus physics files themselves), `the_arbiter_judges_its_own_export_not_the_cache` (a cache
    edited with its digest recomputed changes no full verdict), `a_verify1_baseline_is_refused`,
    `every_open_item_with_a_limit_names_its_source`,
    `a_requirement_gone_with_its_subject_is_a_regression`, `a_renamed_net_keeps_its_requirement_ids`.
  - The slow tier: tamper kind 8 on 12 boards.
- **M5, pcbc-compile (the needs).** Each KAT gives its expected facts. They hold for any EN or high-input threshold
  between 0 V and the net's top.
  - `the_corpus_divider_sets_5v`: buck kicad-r1 with the gate-h2h file. FB is in [0.5767, 0.5974] V, which meets
    [0.581, 0.611]: no `circuit.setpoint`. EN at 12 V gives no `circuit.strap`, and `part.rating_volts` stays.
  - `the_gate_divider_enables`: `given/buck`, EN at most 2.080 V: no `circuit.*` fact.
  - `en_tied_to_ground_is_a_strap_fault`: `en_gnd` gives `circuit.strap` on U1.EN, and nothing else on U1.
  - `fb_on_the_output_misses_the_setpoint`: `fb_out` gives `circuit.setpoint` on U1.FB ([5, 5] V against
    [0.581, 0.611] V).
  - `an_esp32_en_pulled_up_passes`: c3_usb kicad-r1 gives no `circuit.*` fact on U1.EN (R_EN to 3V3; SW_RST open at
    rest).
  - `an_esp32_en_with_nothing_to_drive_it_floats`: R_EN DNP on `given/c3_usb` gives `circuit.floating` on U1.EN, and no
    other `circuit.*` fact on it (only C_EN and an open SW_RST on its net).
  - `a_need_on_a_connector_net_is_not_checked`: `circuit.not_checked`.
- **M5, pcbc-verify:** `sheet_seeds_are_caught_with_the_record_rewritten` (§32.12, 4 of 4).
- **M6, pcbc-cli:** `examples_survive_migration`, `each_physics_statement_cites_its_spec_item`,
  `compile_flags_en_at_vin_on_the_h2h_buck_sheet` (buck kicad-r1 with the base physics file: U1.EN at VIN's nominal
  12 V against 7 V, SLVSD26C §5.1).
- **S0, pcbc-sch:** `emitted_symbols_carry_mpn_and_lcsc`, `emitted_sheet_names_nets_without_a_sheet_path`,
  `a_symbols_stacked_pins_are_named_once`, `pins_a_symbol_stacks_on_different_nets_are_an_error`,
  `kicads_label_outline_is_the_box_grown_by_the_texts_pen`; **pcbc-stage:**
  `the_emitted_projects_read_as_their_board_stars`, `the_emitted_projects_carry_every_footprint_they_name`,
  `pcbcs_project_files_are_in_the_format_kicad_saves` (§32.20).

### 32.18 Build plan

The order follows question 1's default. If the owner moves the gate after M4, G moves there and nothing else changes.

**Every stage ends green:** `cargo test --workspace` passes and `cargo clippy --workspace --all-targets -- -D warnings`
is clean. That holds because the physics language is a table of its own from M2. board.star's table, its loaders and
their callers (check's and compile's tests, the judge, pcbc-place's tests, pcbc-stage, pcbc-sch, the CLI) stay as they
are until M8 removes them whole, and no file is evaluated against both tables but a value file (§32.2.2). Each stage
also keeps `every_emitted_code_is_explained` holding both ways (§32.14).

| Stage | Work | Measurable acceptance, besides green |
|---|---|---|
| **S0** | `pcbc_sch::emit`: the BOM fields and global labels; the placer's footprints carry the same fields. Emit `given/{buck,c3_usb}` and the four examples' projects. Record the before-fixtures: the examples' check and compile JSON, the requirement ids, the corpus fast and full records, the dry-run score. | Both emit tests pass. On each of the 6 projects: ERC 0 errors, and KiCad's netlist partition equal to its board.star's. On the 4 examples (the 2 given projects have no board): KiCad parity 0. |
| **G** | The gate (§25.16) on `285faef` and S0, arms (i)–(iv) on the given sheets; the four sheet seeds on the same tool (§32.12) | The kill rule as written. If it fires, the owner decides what remains (§25.12). The sheet seeds' catches are recorded. |
| **M1** | As built (§32.21): `netlist::read`; `ProjectFile` and `KicadProject` moved into pcbc-kicad, the board optional; `SymbolDef`'s power scope. Its `.kicad_sch` reader was replaced at M1b. | as built (§32.21) |
| **M1b** | The circuit from KiCad's export (direction §0.9): `circuit::of_export`, `pcbc_ext::circuit::read` with its cache, the testkit on the circuit, the pinned KiCad and `ext.unpinned`; the reader and its fixtures deleted after the recorded comparison | §32.17's M1 list. The export's circuit equals the reader's on the 12 corpus sheets and 6 real projects but for explained classes. A one-byte change to any file the export reads exports again. Hit and miss measured on the 12 corpus projects and edge-v2 (hit target ≤ 5 ms). |
| **M2** | The physics table and `load_physics` (net statements, GAP, `Netlist`); `load_library`; the 12 corpus passive entries; `assemble` (binding, the fitted circuit, resolution, open pins); the record compare; `testkit`; check's and lang's twins | §32.17's M2 tests. The 8 global-label boards bind every part; the 4 pcbc-arm boards give `part.unbound` 12/12 and 19/19. `requirement_ids_map_from_board_star` passes. |
| **M3** | `spec init`, `spec record` (`edit.rs` generalized), `check <project>`; the CLI's twins of check's tests | §32.17's M3 tests. The init table of §32.4 is reproduced on the 12 sheets, evidence per arm. On the 8 global-label sheets, check on init's output errs only on its `spec.gap` facts. Record rewrites are byte-equal outside the extent. Init ≤ 20 ms per corpus sheet. A boardless project inits and checks. |
| **M4** | Verify and compile on the new inputs: parity with `parity.value` and the KiCad map, V2 binding, exact names, a GAP tolerance judged at the nominal, `pcbc.verify/2`, `limit.source`, the baseline refusals and the subject rule, the corpus physics files, `<project>` arguments, the harness (§32.12); compile's, judge's and verify's twins and moves | §32.17's M4 tests. `expected.verify.json` regenerated, its diff reviewed, every changed count in §32.11.2's classes. Fast ≤ 200 ms per corpus board. Slow tier 13 of 13, plus tamper kind 8 with no verdict change on 12 boards. Fast parity equals KiCad's on every recorded project, case by case. Two runs byte-identical apart from `timing_ms`. The dry run as §32.12 states, the sheet seeds recorded. |
| **M5** | The circuit needs: the part.star fields, `needs.rs`, the `circuit.*` codes; the TPS54202 and ESP32-C3 entries' needs | §32.17's M5 tests, each with its expected facts. The four sheet seeds caught 4 of 4 with the record rewritten. No `circuit.*` error on the 12 corpus boards. |
| **M6** | The examples ported (§32.11.1), with their 24 passive entries | `examples_survive_migration` with §32.11.1's list; `compile_flags_en_at_vin_on_the_h2h_buck_sheet`; ERC 0 and parity 0 on all four |
| **M7** | Cut: `place --draft` and `fab` (direction §0.9) | none |
| **M8** | The deletion commit (§32.14); its parent tagged | `pcbc lang` lists no removed statement. No crate depends on pcbc-sch or pcbc-stage. |
| **M9** | The skills (§32.13), eval round 2, and arm (v) on the physics file | The eval gaps of §32.13 pass with the skill |

### 32.19 Questions for the owner, each with the default the build proceeds on

1. **When the gate runs.**
   - Default: now, on `285faef` with S0's given sheets, before M1.
   - Why: the board seeds are copper and land, which this change does not touch, and M4's dry run holds that. The kill
     switch decides whether verify exists at all (§0.8). The sheet seeds measure what this change does touch, at G,
     M4 and M5.
   - The alternative: after M4. The gate then measures the tool as it will ship, and the oracle reads KiCad's export,
     not pcbc's parse of board.star.
2. **What the gate's arms read.**
   - Default: SPEC.md, a given sheet and `netlist.json`. They draw only the board, and arm (v) moves to M9 on the
     physics file.
   - Why: every board seed is on the board, and the h2h already measured sheet drawing.
   - The alternative: arms draw their own sheets, as in the h2h.
3. **Net names.**
   - Default: KiCad's names exactly.
   - Facts: 8 of 12 corpus sheets use bare global names. On the 4 pcbc-arm sheets, root labels (`/SW`) put most
     verdicts out of reach (`spec.unknown_net`). That is true of those sheets: KiCad already finds their boards in
     conflict with them (10, 10, 25, 25 `net_conflict`).
   - The alternative: strip a root `/` once. That gives one net two spellings, and the compiled rules need the board's
     spelling back.
4. **KiCad-made names.**
   - Default: a statement on one is `spec.auto_net` (E). An unlabelled net needs no statement (`NetKind::Unlabelled`):
     it is derived from its parts, and the record holds its pins.
   - Facts: none of the 12 corpus sheets or edge-v2 has a multi-pin `Net-(…)` net. edge-v1 has 65 of 243,
     stepperservo 36 of 83, TEC 35 of 105 and ds2-kicad 8 of 25.
   - The alternatives: a statement on one is a warning; or every multi-pin net must be labelled, an `sch.*` error,
     which on edge-v1 asks for 65 labels.
5. **`spec.gap`.**
   - Default: an error.
   - Why: no board meets a spec whose required values are unknown. A GAP tolerance still lets a rating fail at the
     nominal (§32.2.6).
6. **Where the record lives.**
   - Default: inline, as §0.9 says: about 500 lines on an edge-v2-size board.
   - The alternative: `<stem>.physics.lock` beside it.
7. **A changed netlist.**
   - Default: `spec.netlist_changed` is an error until `spec record`, a separate verb.
   - Why: it puts every circuit change into the reviewed diff.
   - The alternative: a warning.
8. **Passives.**
   - Default: every BOM part, passives included, binds to an entry by (MPN, footprint). The corpus needs 12, the
     examples 24.
   - The alternative: a Device R or C on a vendored land is proven by its land, with no ratings or tolerance. Its rating
     checks are then not checked, and compile bounds the EN divider by its sources, not by its resistors' tolerance
     corners (what `Resistor(tol_pct=)` documents for a missing tolerance).
9. **BOM field names.**
   - Default: exactly `MPN` and `LCSC`. `LCSC Part` on a placed symbol is `sch.field_name` (W) and is not read; the
     BOM takes LCSC from the entry.
   - Measured: the corpus mixes the two spellings. edge-v1, ds2-kicad and stepperservo carry `LCSC` and no `MPN`, so
     their parts are `part.unbound` until their sheets gain `MPN`.
10. **The gate files' rail tolerance.**
    - Default: `tol_pct = 0`, with the gate's reading ("at 12 V" is at most 12 V) as its source. This reproduces today's
      voltages exactly. The as-written base files keep GAP and are judged at the nominal (§32.2.6).
    - But: Rail's `tol_pct` is also its IR-drop budget, and 0 % states none. That verdict is not checked today, since
      ngspice is not built, so it changes nothing now.
    - The alternative: a cited input tolerance. That moves EN's failure from 12 V to 12.6 V and nothing else in the
      corpus.
11. **Net kind.**
    - Default: required on every `Net`, with no default `signal`.
    - Why: no silent defaults (§0.3). An unlabelled net is no statement; its kind is `Unlabelled`, by name.
12. **Fast and KiCad.** Decided by the owner (direction §0.9, 2026-11-18): the circuit is KiCad's netlist export,
    cached by the content of the files it reads, in fast mode too (§32.6). The default, a reader of pcbc's own with
    which fast never starts KiCad, was built at M1 and replaced at M1b.
13. **A reader difference from KiCad.** Decided with question 12: there is no reader, so nothing differs from KiCad, and
    `sch.reader_differs` is not built.
14. **Straps, pull-ups and feedback.**
    - Default: the circuit needs (§32.3.4) are built at M5, before the deletion at M8, and the sheet seeds measure them.
    - The alternative: after the deletion, as a later stage. A wrong circuit then passes until it lands (§32.3.5).
15. **Sheet readability** (crossings, a wire or pin end on a wire, junctions, grid, unlabelled nets).
    - Default: not in this change.
    - The alternative: warnings from the reader in M4, counted apart.
16. **Stubs.**
    - Default: remove every `cli.not_yet` command, `fab` among them. (The default's "`fab` returns at M7" is void:
      `fab` is cut, direction §0.9.)
    - Why: a stub is a future note written as a command.
17. **The parking tag.**
    - Default: `parked/board-star-2026-11`, in place of §25.20 question 22's `parked/step5-2026-11`. Neither exists yet.
18. **The examples' sheets.**
    - Default: emitted by `pcbc sch`, global-labelled. They are deterministic, and parity proves them.
    - The alternative: adopt a corpus kicad-arm sheet for c3_usb (same circuit, and a readable drawing).
19. **The skills.**
    - Default: they require pcbc, with one vocabulary.
    - The alternative: they stay pcbc-free, with the flat YAML check spec.
20. **`parity.footprint_path`.**
    - Default: a warning.
    - Why: KiCad does not report it, and the next update from the schematic relinks or replaces such a footprint.
21. **A requirement gone with its subject.**
    - Default: `baseline.regression` (E). A circuit edit that removes a net together with a requirement on it needs the
      owner to commit past the gate.
    - The alternative: `baseline.requirement_removed` (W), as for any removed requirement.
22. **The sheet seeds' outcome.**
    - Default: if at M5 pcbc catches no more sheet seeds than C_model's checker, the owner decides before M8 whether the
      circuit's second copy is retired.
    - The alternative: the sheet seeds join the kill rule.

### 32.20 Stage S0, as built

Built 2026-11-18 on `7a3667f`, KiCad 10.0.6, every cargo and kicad-cli run under `heavy.py`. The gate (G) did not run:
it waits for the owner's answer to question 1 and runs separately on `285faef`.

**What was built.**
- **The BOM fields.** `pcbc_model::part::BOM_FIELDS` is `MPN`, `LCSC`, `Manufacturer`, spelt so;
  `PartDef::bom_fields` gives each one the part has. The emitter writes them on every placed symbol, hidden, and the
  placer's footprints carry the same ones (`BoardFootprint.fields`, hidden properties on F.Fab, each replacing a
  library property of its name; `board::decompile` reads them back only as the writer writes them). A library
  property of another name stays as the library has it (§32.11.1): easyeda2kicad's `LCSC Part` is on the board's
  copies of its lands (blinky 1, buck 4, c3_usb 5, node 9) and in the sheets' `lib_symbols`, never on a placed symbol.
- **Global labels.** `SheetLabel` is written as `(global_label … (shape passive) … (property "Intersheetrefs" …))`,
  as KiCad 10.0.6 saves one, and `sheet::decompile` reads exactly that back. The layout's label box
  (`font::label_box`) runs from the anchor along the text, its width plus 0.47625 mm each side (`LABEL_MARGIN`, KiCad's
  label box expansion, 0.375 times the text size), and is centred on the anchor's line, 1.11125 mm each side. KiCad
  draws the outline round it, its three free sides grown by the text's pen (an eighth of its size) and 3 of its 100 nm
  units: measured in KiCad 10.0.6's SVG of `given/buck`, SW's outline is 2.5408 mm deep and 3.995 mm long against the
  box's 2.2225 and 3.814 (`kicads_label_outline_is_the_box_grown_by_the_texts_pen`). So the outlines of labels on pins
  2.54 mm apart touch, as KiCad draws them on any symbol of that pitch; the layout keeps the text and its margin
  clear. The board's pad nets, the stage's name maps and `kicad_net_names` read KiCad's names as the labels' texts.
- **Stacked pins.** `commit_sym` joins pins of one net whose ends coincide into one group, and a stacked pin whose group
  is already named is not named again (`stacked_named`). KiCad's USB-C receptacle on `c3_usb.gate.star` stacks VBUS
  (A4, A9, B4, B9) and GND (A1, A12, B1, B12); without this `pcbc sch` left J1.B1 unnamed (`sch.unnamed`), on HEAD's
  local labels too. Points are compared in KiCad's own unit (`pcbc_kicad::sheet::iu`, 100 nm, eeschema's
  `schIUScale`). A symbol whose stacked pins the board binds to different nets, or some to none, is `sch.stacked_nets`
  (E), since KiCad would join those nets (`pins_a_symbol_stacks_on_different_nets_are_an_error`).
- **Both stages write their footprint libraries** (`pcbc.pretty/`, `fp-lib-table`): the sheet stage beside its sheet,
  the files KiCad was already handed for ERC, now one list (`pcbc_stage::sch::sheet_files`); the place stage beside
  its board, every footprint the board names, the fiducials' among them (`pcbc_stage::place::board_library`, the list
  KiCad was already handed for DRC).
- **One project format.** The sheet stage's and the placer's project files are `meta.version` 3
  (`pcbc_kicad::project::PROJECT_VERSION`), the format KiCad 10.0.6 saves (every KiCad-saved project of the h2h
  corpus); the placer wrote 1. KiCad's DRC of buck and node reads both alike (measured).
- **The placer keeps ink the edge's tolerance from the outline's stroke**, copper the edge clearance from its centre
  line; the ink's distance is one function (`pcbc_place::foot::ink_to_edge_line`) for the keep boxes, the reference
  rooms and the silk field. §31 took the half stroke from both; KiCad's `silk_clearance` rule against an Edge.Cuts item (the placer's
  `silk_to_edge`) measures to the stroke, and read buck's J_IN and J_OUT silk at "actual 0.1750 mm" against 0.2 mm.
  That failed `kicad_finds_no_drc_error_and_no_parity_finding_on_the_placed_examples` on HEAD (measured on a byte copy
  of `7a3667f`) and stopped `pcbc place` on buck. The placement lines of buck's, c3_usb's and node's goldens return to
  their `285faef^` values; blinky's outline and fiducials, set by copper, keep §31's.
- **`tools/emit_projects.py`** draws and places each board.star in a copy, stops on any stage error, and assembles the
  six projects (§32.11.1, §32.11.2). It goes at M8 with pcbc-sch.
- **The before-fixtures,** in `tests/fixtures/before-physics/`, all from the release build of `7a3667f`:
  - `examples/<b>.check.json` and `examples/<b>.compile.json`: `pcbc check` and `pcbc compile --json` as printed;
  - `requirement_ids.json`: every requirement id of the four examples' and the six corpus top files (1, 10, 12, 14;
    buck 8, 11, 11; c3_usb 8, 16, 16), Rails among them;
  - `corpus.verify.fast.json` and `corpus.verify.full.json`: the 12 boards under each of their circuit's three top
    files (72 runs, each on a copy), as `ok`, summary, facts by code and severity, and verdicts. The fast ones equal
    every `expected.verify.json` (36 of 36);
  - `gate-dry-run.score.json`: the dry run's score.

**Acceptance (§32.18 S0).**

| Criterion | Result |
|---|---|
| `emitted_symbols_carry_mpn_and_lcsc` | passes (buck: all 13 parts carry the three fields, 7 checked against buck.star and part.star by hand; no `LCSC Part`) |
| `emitted_sheet_names_nets_without_a_sheet_path` (slow tier) | passes: kicad-cli's raw netlist of buck's sheet names exactly 5V, BOOT, EN, FB, GND, SW, VIN |
| ERC on the 6 projects | 0 errors on each. Warnings only `pin_to_pin`: blinky 2, buck 12, c3_usb 56, node 74, given/buck 12, given/c3_usb 44. No `footprint_link_issues`: the projects carry their footprint libraries |
| KiCad's netlist partition equal to the board.star's | equal on all 6, by name and pads, net for net (`the_emitted_projects_read_as_their_board_stars`, on KiCad's raw netlist, one-pad nets included, the board.star loaded with no error and every bound pin its part's): no net name holds a `/`, and the only other nets are KiCad's `unconnected-(…)` of one pad no board net holds |
| KiCad parity on the 4 examples | 0 on each (`pcb drc --schematic-parity`); unconnected 1, 23, 79, 110 (no copper). Every footprint is found in the project's library (no `lib_footprint_issues`). `lib_footprint_mismatch` warnings, blinky 2, buck 9, c3_usb 14, node 26, are the footprints whose library silk the silk pass cut, widened or left out (`kicad_finds_no_drc_error_and_no_parity_finding_on_the_placed_examples` holds them equal); the BOM fields cause none (measured: R1 of blinky with its fields and the library's silk matches its library) |
| The dry run (§30.5, §31) | 278 judged, 30 mutants, 29 caught paired, 0 false passes, 0 false alarms, 2 unchecked; kill rule not decided (no C_model). `launch.json` is byte-equal to `docs/gate-2026-11/dry-run/`'s. Against its `runs.json`, run for run (53), every oracle record, checker answer and verdict status is equal; 9 runs differ in pcbc's KiCad-DRC evidence (16, 18, 19, 20, 23, 24, 27, 48, 49), runs 20 and 24 in their error count (52 against 53, 109 against 107) and run 20's verdict 12 in its checker (Open). Outputs in `~/pcbc-wt/gate-2026-11/dry-run-s0/` |

**What differs from §32, and why** (each fixed in §32's text in this commit):
- The placer's footprints carry the BOM fields too (§32.11.1, §32.18). Measured: one `MPN` field added to a symbol of a
  parity-clean project gives KiCad's "Missing symbol field 'MPN' in footprint".
- A part with no LCSC number (the gate's J1) gets no `LCSC` field, rather than an empty one: absent on the sheet and in
  the entry alike.
- Both stages write their footprint libraries, and the layout learned global labels and stacked pins (above). §32
  assumed the emitter's labels and the gate's J1 drew as they were, and that the sheet's library held every footprint
  (the board names the placer's fiducial land too).
- Where the given projects live and how the projects are assembled (§32.11.1, §32.11.2): `tests/corpus/h2h-2026-11/
  given/<c>/`, pinned in `MANIFEST`; the nickname `pcbc` on `${KIPRJMOD}`; the placer's project file.
- Tests beyond §32.17's two: `a_symbols_stacked_pins_are_named_once` (fails without the join),
  `pins_a_symbol_stacks_on_different_nets_are_an_error`, `the_emitted_projects_carry_every_footprint_they_name`,
  `pcbcs_project_files_are_in_the_format_kicad_saves`, `kicads_label_outline_is_the_box_grown_by_the_texts_pen`, and
  `the_emitted_projects_read_as_their_board_stars` (slow tier; like `emitted_sheet_names_nets_without_a_sheet_path`
  it fails when kicad-cli is absent, rather than pass unrun). The turned-stub fixture (`boxed_pin_board`) now
  stands J1's pins 1.27 mm apart: a centred global label fits between grounds 2.54 mm apart, so the old fixture no
  longer needed a turn. `parity_finds_a_board_that_names_nets_otherwise` now gives the board `/LED` where the sheet's
  global label gives `LED`.

**The independent check, and what each finding became.**
- `LCSC Part` on the board's footprints and in `lib_symbols`: kept. It is the library's own property, read by the
  land's registration, never a BOM field; KiCad's own projects carry it the same way (§32.11.1).
- The placer's fiducial land missing from `<b>.pretty` (KiCad: "not found in library 'pcbc'"): fixed; the place stage
  writes its board's library and the projects carry both stages' footprints.
- `lib_footprint_mismatch` on the examples: the silk pass's edits, as the place stage already attributes them; not the
  BOM fields (acceptance table).
- "Only the timings differ" in the dry run: not exact; corrected above, and the variance measured (Open).
- The ink-to-edge distance computed in three places: now one function.
- The examples' requirement counts: no conflict; §32.16 row 17 counts statements, the fixture ids (row 17).
- `the_emitted_projects_read_as_their_board_stars` weaker than the acceptance: it now compares names and every net,
  refuses a load error or an unresolved pin, and fails without kicad-cli.
- Stacked pins of different nets unflagged: `sch.stacked_nets`; the stacking unit is KiCad's 100 nm.
- The label box called the outline: it is not; measured, renamed in its text and tested against KiCad's drawing.
- Two project formats: one, KiCad 10.0.6's.

**Tests.** `cargo test --workspace` (with the untracked `draw_scale.rs`): 610 passed, 1 failed, 41 ignored; on a clean
clone, 611 passed, 0 failed, 40 ignored. `cargo clippy --workspace --all-targets -- -D warnings`: clean. The
one failure is `the_corpus_is_its_manifest`, and only in this worktree: two untracked `.kicad_prl` files (KiCad's
local settings, `buck/kicad-r2` and `c3_usb/limits-r2`) are on disk and not in `MANIFEST`; every pinned file matches.
Slow tier run: pcbc-stage's `sheet_kicad` (5), `place_kicad` (3), `pairs` (2), `kat` (9), `route` (4); pcbc-sch's
fixed-point suites (2, release) and both emit tests; pcbc-place's `examples` (1, release): all pass. After the check,
on the clean clone: `sheet_kicad` (4), `place_kicad` (2) and `pairs` (1) ignored tests, pcbc-sch's (4, release) and
pcbc-place's (1, release): all pass; re-emitting the six projects leaves the clone unchanged.

**Open.**
- With the placer's `.kicad_dru` dropped, KiCad's DRC on the c3_usb and node examples holds J1's own pads to its own
  NPTH holes at the board's hole clearance: 2 and 4 errors (0.2601 to 0.2921 mm against 0.28 and 0.3 mm). The placer's
  rules excused a part's own pads; `compile --write-rules` must write that rule before M6's projects are judged in
  full.
- `the_corpus_is_its_manifest` stays red here until the two untracked `.kicad_prl` files go (they are not this
  build's to remove).
- Full mode is not reproducible run to run. Five runs of the `7a3667f` release build on one dry-run board
  (`buck_kicad-r1.span.move.k2`, `buck.gate-h2h.star`) give verdict 12's evidence from KiCad's DRC twice and from
  pcbc's judge three times; the recorded run counts 53 errors where these count 52. The verdicts hold, but M4's "two
  runs byte-identical apart from `timing_ms`" fails on this today, and `corpus.verify.full.json`'s fact counts from
  KiCad's DRC are one sample, not a fixed baseline: M4 compares them as such until verify reports KiCad's findings
  in an order and number that do not vary.

### 32.21 Stage M1, as built, and what replaced it (M1b)

Built 2026-11-18 on `b5ebea6`, KiCad 10.0.6, every cargo and kicad-cli run under `heavy.py`. The gate (G) did not run:
it waits for the owner's answer to question 1 and runs separately on `285faef`.

**What was built.**
- **The `.kicad_sch` reader** (`pcbc_kicad::schematic`), with KiCad 10.0.6's connection rules as M1 measured them
  (written in §32.6 at `2fbc384`; the reader, its rules and its fixtures went at M1b, below). Each sheet file is parsed
  once however many instances draw it; its facts are given once. A fact on a sheet item names its file, item and line;
  one on a sheet file or a library symbol names that.
- **`pcbc_kicad::netlist::read`**: KiCad's export as values (components with fields, flags, library and sheet path;
  nets with nodes, pin functions, types and `+no_connect`). `pcbc_ext::parse_netlist` is gone: `KicadCli::sch_netlist`,
  full mode's read-back and the slow sheet tests read through it. The sheet stage keeps its `/`-stripped map
  (`pcbc_stage::sch::Netlist`) until M8.
- **`pcbc_kicad::files`**: `ProjectFile` and `KicadProject`, the board an `Option`; `KicadProject::board` is
  `project.missing` for verify and `compile --write-rules`. `pcbc_ext::project::read` reads a project with no
  `.kicad_pcb` and no fact; one of another stem is still `project.stem`. `sheet_file_of`, `sheet_name_of` (KiCad 6's
  `Sheet file` and `Sheet name` too) and `under_project` are shared by the walk and the reader (`sheet_name_of` went
  with the reader at M1b).
- **`pcbc_kicad::sexp`**: the parser scans bytes, not characters, and `parse_lined` gave each top-level item's line
  (gone with the reader at M1b). A sampled profile of the read put most of its time in the parse and its allocations.
- **Symbols**: `symbol::symbol_units` and `symbol::power_scope` (private to `symbol_def` since M1b); `SymbolDef.power:
  Option<PowerScope>`; `SymbolPin.alternates`. `symbol_def` reads a pinless symbol; `read_symbol_def` still refuses one
  for a part.
- **The integer transform** `place_offset` (four turns, two mirrors, on nm), the reader's.
- **The reader's testkit** behind the feature `testkit` (on the circuit since M1b, §32.6.3).
- **Codes**: `sch.unmapped`, `sch.unannotated`, `sch.duplicate_reference` (E) and `sch.version` (W), each with its
  emitter; `sch.no_symbol` and `project.missing` widened in `CODES` to their new emitters.
- **Fixtures** (`tests/fixtures/schematic/`, 5.9 MB): `make_kat.py` writes the 20 known-answer sheets under `kat/`;
  `projects/` holds the sheets of the six real projects and p2ctl, copied from the design's
  `sch-reader/projects/` (TEC from `refuter-buildability/`); `record.py` records kicad-cli's netlist of every one and of
  the twelve corpus projects (`corpus/`), as the arbiter runs KiCad (environment cleared, its own HOME and
  configuration). Run again into a scratch copy, `make_kat.py` gives the same bytes and `record.py` the same
  recordings, but for p2ctl's (below).

**Acceptance (§32.18 M1).**

| Criterion | Result |
|---|---|
| §32.17's M1 tests | all written and passing: 18 `kat_*` (the 13, `hierarchy_name_ties`, `alternate_pin_function`, `auto_names`, `rounding`, `shared_unit_pins`), the corpus and real-project tests, the transform, refusal, flag, fact and netlist tests (31 in `pcbc-kicad/tests/schematic.rs`; 48 after the check below), and the testkit's |
| The 13 KATs | pass, each equal to KiCad's netlist in nets, names, Value, Footprint, fields, flags and pin types, with no fact |
| The 12 corpus sheets | equal KiCad's netlists in partition and names (7 nets on each buck sheet, 39 on each c3_usb sheet), no fact |
| The 6 real projects | equal: ds2-kicad 25, ds2-pcbc 25, edge-v1 243, edge-v2 268, stepperservo 83, TEC 105 nets, no fact |
| p2ctl | refused: 119 `sch.unannotated`, one per part symbol whose reference ends in `?` (its other 93 are `#PWR?`), and no other fact |
| No `sch.unmapped` on the 18 | none: the 18 read with no fact at all |
| Median per corpus sheet, release | 0.355–0.961 ms (buck 0.36–0.45, c3_usb 0.90–0.96), median of 21, three rounds; one cold first read of buck kicad-r1 gave 1.28 ms |
| Median on edge-v2, release | 9.39–9.46 ms over three rounds (8 instances, 313 parts) |

Other medians in the same rounds: ds2-kicad 0.71, ds2-pcbc 0.80, edge-v1 7.35–7.48, stepperservo 3.25–3.29, TEC
3.29–3.30 ms (`cargo run --release -p pcbc-kicad --example read_schematic -- <dirs>`). Measured on a loaded machine
(load average 5 to 7) the same reads gave up to 1.8 ms on c3_usb: the budget holds on a quiet machine, and the margin
on c3_usb is a third.

**What differs from §32, and why** (each fixed in §32's text in this stage's commits):
- `read` returns `Result<Schematic, Box<Fact>>`: a root sheet that is not a `kicad_sch` has no schematic to return.
- Rule 1 compares points on KiCad's 100 nm unit, rounded as eeschema loads them, not exact nm (`kat_rounding`).
- Rule 6 gained what the new sheets measured: a unit's letter in KiCad's names, a repeated name judged within the
  unit, an alternate function naming by the library pin's name, every symbol's pins counting toward a lone pin, and
  the hierarchy tie-break. Rule 7 (units) is new.
- Fields are read as KiCad reads them (mandatory fields trimmed, `~` empty before 20260306), measured where KiCad's
  netlist and the written text disagreed on ds2-kicad, edge-v1 and TEC.
- `SchPin.function`, `SchNet.drivers` as `Driver { name, by }`, and nets holding the pins of parts off the board.
- `sch.unmapped`'s list was closed (a symbol turned off a right angle, a De Morgan body style, a sheet inside itself,
  any item on neither list); `sch.no_symbol` takes the reader's missing cache entry.
- `sexp::parse` was rewritten and `symbol_units` split out of `symbol_def`, both for the time budget; `spans` and
  `Lines` are not used.
- The testkit takes a part's pins from a `SymbolDef`, since pcbc-kicad cannot depend on pcbc-lang.
- KiCad's export, measured: no power or flag symbol, no symbol off the board, mandatory `Datasheet` and `Description`
  on every component, `+no_connect` only on a flagged net's only node (§32.6.2).
- Tests beyond §32.17's list as first written, now in it: `kat_auto_names`, `kat_rounding`, `kat_shared_unit_pins`,
  `a_nets_drivers_are_its_label_names_best_first`, `a_symbol_the_reader_cannot_place_is_a_fact`,
  `a_malformed_item_is_a_fact_at_its_line`, `an_unknown_version_is_a_warning`, and the unit tests of `files`,
  `netlist`, `sexp`, `symbol` and the testkit.

**Open.**
- **A pin on two nets.** KiCad's netlist lists a shared unit's pin once per unit placed, each copy on its own net
  (`kat_shared_unit_pins`), and the reader keeps both. M2's binding must decide what a part's pin number on two nets
  is; none of the 18 projects places a symbol of several units.
- **p2ctl's recording is not reproducible.** Recorded again, KiCad's netlist of p2ctl differs in three nodes'
  `pinfunction` and `pintype`: with `?` references several symbols share a key, so which pin KiCad reports varies.
  That is why the sheet is refused; its test reads only the recording's counts.
- **The testkit has no user yet.** M2 is its first.
- **The sheet stage's netlist map** (`pcbc_stage::sch::Netlist`) goes with the stage at M8.

**The independent check, and what each finding became** (2026-11-18, on `34ad57e`; fixed on `d1217da`). The check ran
its own probe sheets through kicad-cli 10.0.6 and found the reader off KiCad on four rules none of the 20 sheets or 18
projects exercises. Its 16 probe sheets and their 10.0.6 recordings are now fixtures (`probes/`, copied as the
projects are; `record.py` records them too and refuses a netlist of any version but 10.0.6). Run on the reader as
it was, 15 of the new tests fail; all pass now.
- **A local name and a global name of one text on one sheet instance are one net** (major). The reader kept them
  apart. Rule 5 now says so and the reader joins them per instance (`Scope`): 9 probe tests.
- **A pin of type `no_connect` joins nothing** (major). The reader joined it. Such a pin now takes no point
  (`probe_nc_type_coincident`, `probe_flat_probe`).
- **A `#` reference's pin** (major, the check's reading upheld). `a_hash_reference_is_no_part` took its answer from
  the reader; on 10.0.6 a `Device:R` placed as `#X1` names its net `Net-(#X1-Pad1)`. The test is gone, `flat_probe`
  holds the answer, and only a power symbol's or an off-board symbol's pin names nothing.
- **A no-connect flag on a net of several pins names it `unconnected-(…)`** (minor). Fixed: `SchNet.no_connect`, and
  the cross-check compares KiCad's `+no_connect` with the net's flag (`a_no_connect_flag_marks_its_net`).
- **One pin number at two points of a unit** (minor). `symbol_units` kept the first and dropped the other. It now
  keeps every pin (`symbol_def` keeps the first of a number, as before); the reader refuses such a library symbol,
  `sch.unmapped` on each symbol it draws (rule 8), and reads one number twice at one point as one pin.
- **The testkit and the reader disagreed on a shared unit's pin** (minor). The testkit now gives each unit its copy
  and names one `U1B.5`; `a_shared_unit_pin_is_stated_as_the_reader_reads_it` states `kat/shared_unit_pins` and
  equals the reader's reading of it.
- **An unannotated sheet's nets held `?` pins** (minor). A `?` reference's pins are in no net now; p2ctl reads as 1
  part, 2 nets, 119 facts.
- **The closed lists** (minor). A `(mirror …)` other than `x` or `y`, a sheet pin with no name or position and a
  symbol with no reference are `kicad.malformed` at their line; an `extends` or split pin number is a fact on each
  symbol it would draw, not on the cache entry.
- **`kicads_netlist_reads_as_the_reader_reads_the_sheet`** (minor) is renamed for what it checks,
  `kicads_netlist_reads_every_component_node_and_net`.
- **The timing margin** (minor). Measured again after the fixes, release, three rounds of 21 reads at load average
  7.7: corpus medians 0.355–1.07 ms (1.07 a cold first read of buck kicad-r1; c3_usb 0.91–1.02), edge-v2 9.38–10.05
  ms, edge-v1 7.31–7.37, stepperservo 3.26–3.33, TEC 3.31–3.33, ds2 0.72–0.81, p2ctl 4.03–4.05 ms. The check saw up to
  1.38 ms and 13.4 ms on a busier machine. Both stay under the budget; neither margin is wide.

Open after the check:
- **kicad-cli 10.0.6 is no longer on this machine.** At 22:40 on 2026-11-18 `/Applications/KiCad` became 10.99 (the
  nightly before 11). Its netlists differ from 10.0.6's on 11 of the 54 reproducible recordings, so no sheet was
  recorded with it; the fix uses only 10.0.6 recordings. Two choices have none: a no-connect flag on a wire's
  interior (the reader joins it at points only) and an ordinary symbol's hidden power input meeting a local label of
  its name (joined, as 10.99 does).
- **Direction §0.9 now retires the reader** (`d1217da`, committed while this fix ran): the circuit is to come from
  KiCad's own netlist export, cached by the project's content. Done at M1b (below).

#### M1b: the circuit from KiCad's export (the owner's switch)

Built 2026-11-19 on `2fbc384`, on the owner's switch (direction §0.9, `d1217da`) and with the KiCad 11 nightly pinned
(`e1b0cf8`), every cargo and kicad-cli run under `heavy.py`. The gate (G) did not run: it waits for the owner's answer
to question 1 and runs separately on `285faef`.

**What was built, and what it replaced.**
- **The pinned KiCad.** `pcbc_ext::PINNED_KICAD` is `10.99.0-6353-g0ef63a79e8`. `KicadCli::version` reads the full
  version from `version --format about`: the plain format gives a nightly as `10.99.0` alone, so a stamp could not tell
  two builds apart. `ext.unpinned` (W) names another version; `KicadCli::find_pinned` refuses one, and every test that
  runs kicad-cli takes the pinned one and fails with that fact on another (one that skips without kicad-cli still
  skips).
- **The circuit** (§32.6.3): `netlist::read` reads the export in full (sheet instances, units, `libparts`, net
  classes); `circuit::of_export` makes the circuit, with `sch.unannotated`, `sch.duplicate_reference` and the new
  `sch.pin_on_two_nets`; `pcbc_ext::circuit::read` runs the export and caches it, with `sch.no_kicad`,
  `sch.export_failed` and `sch.not_cached`. The testkit states a `Circuit` as KiCad's export would write it.
- **The fixtures** (`tests/fixtures/circuit/`, 0.7 MB, in their own commit): nine hand-written projects, each with the
  nightly's export as `kicad.net`, and the twelve corpus projects' exports; `record.py` records them as pcbc exports
  a circuit and refuses any other kicad-cli. Two of KiCad 10.0.6's exports stay under `kicad-10.0.6/` as netlist-parser
  fixtures of KiCad 10 files, never recorded again.
- **Deleted**, after the comparison below was recorded: the reader (`pcbc_kicad::schematic`, its rules, its integer
  transform and its testkit), its 48 tests (`pcbc-kicad/tests/schematic.rs`), its timing example, and its fixtures
  (`tests/fixtures/schematic/`, 6.2 MB: the 20 known-answer sheets, the 16 probe sheets, the six real projects, p2ctl
  and every KiCad 10.0.6 recording); `sexp::parse_lined` and `files::sheet_name_of`, which only it used; the codes
  `sch.unmapped` and `sch.version`, which only it emitted (`sch.no_symbol` is the sheet stage's again). The full-mode
  cross-check (`sch.reader_differs`) was never built and is not.

**The comparison recorded before the deletion** (`pcbc-ext/tests/compare_reader.rs` at `65816cd`, slow tier: the
nightly's export, live, against the reader, on each project's project file and sheets copied alone). Every part,
mechanical part, net partition and net name is equal on all 18. The test classified each other difference and failed
on any outside the four classes; it found none outside them.

| Projects | Parts / nets | Differences | Class |
|---|---|---|---|
| the 12 corpus sheets, ds2-pcbc | 12 or 19 or 28 / 7 or 39 or 25 | 0 | |
| ds2-kicad, edge-v2, stepperservo | 32 / 25, 313 / 268, 133 / 83 | 32, 313, 133 | `description`: the export gives every component KiCad's mandatory `Description`, empty, where the placed symbol carries none: ds2-kicad's and stepperservo's sheets are older than KiCad 8's format (20230121, 20211123), and edge-v2's, KiCad 9's (20250114), were written without one |
| edge-v1, stepperservo | 168 / 243, 133 / 83 | 8, 3 | `lib_name`: the export names a symbol the sheet holds under its own name so (`NSI50010YT1G_1`, `Conn_01x04_1`); the reader gave its `lib_id`. Nothing binds by it (§32.3.2). |
| edge-v1, edge-v2 | | 2, 2 | `nc_type_pin`: a flag on a connector's pin of type `no_connect` (`NC@1`, `NC@2`), which the export never marks. Such a pin may float by its type (§32.3.4). |
| TEC | 108 / 105 | 4 | `flag_on_labelled_net`: a flag on A1's three stacked `3V3` pins, on `+3V3` with 11 pins, which the export cannot mark. KiCad's ERC reports a flag on a connected pin; `pin.unbound` reads only a pin alone on its net, so no verdict changes. |

Decided: each class is KiCad's view (§32.6.2), not a fault of either, and the circuit takes the export's.

**Acceptance.**

| Criterion | Result |
|---|---|
| No reference to the reader's read function remains | none in the code or this document; the history names the reader only as `pcbc_kicad::schematic`, removed |
| The recorded comparison shows no unexplained difference | 497 differences on the 18 projects, all in the four classes above |
| A one-byte change to any file the export reads re-exports | `a_change_to_any_file_the_export_reads_exports_again`: a byte added to the root sheet, the sub-sheet or the project file exports again (KiCad's calls counted by a stand-in kicad-cli), another kicad-cli exports again, a board added or edited does not; a project library is measured no input (`a_project_library_is_no_input_of_the_circuit`) |
| Hit and miss, the 12 corpus projects and edge-v2 | miss (export, read and cache) 660–1,096 ms on the corpus, 1,557 ms on edge-v2; hit 0.23–0.89 ms on the corpus (1.0–3.1 ms with the project walk), 5.9–8.0 ms on edge-v2 (18.6–25.9 ms with the walk): the 5 ms target holds on the corpus and not on edge-v2 (§32.6.4, Open) |
| Green | in a clean clone, `cargo test --workspace` 641 passed, 0 failed, 42 ignored, and `cargo clippy --workspace --all-targets -- -D warnings` clean, at the last code commit; each earlier commit of the stage green too (672 / 0 / 40 with the pinned KiCad, 694 / 0 / 43 with the circuit); `every_emitted_code_is_explained` holds both ways |

**What differs from §32 and the stage's brief, and why** (each fixed in §32's text in this stage's commits):
- **The key holds no project library.** The stage's brief listed "any project-local symbol library the sheets use" among the
  files the export reads. Measured on `given/buck`, it reads none: the library present, or with a pin renamed, changes
  only the export's `(libraries)` block. The export runs without it, so the key is exactly the project file and the
  sheets the export reaches.
- **The key holds the kicad-cli binary's identity, not its version.** `kicad-cli version` takes 0.30 s, sixty times the
  hit's budget. Path, size and modification and status-change times change with any install; the version is the
  export's own `(tool …)`, carried in the circuit and in `ext.unpinned`.
- **Fast mode runs KiCad** on a cache miss (the export only), against §25.10; full mode drops §25.9.5's call 1 at M4,
  since the circuit is already the export (§32.8).
- **The power-symbol and `PWR_FLAG` rail evidence goes** (§32.4): the export holds neither. On the pcbc arms VIN, 5V
  and VBUS, 3V3 have no evidence left (their parts are unbound and every pin `unspecified`), so init writes them as
  `Net(kind = GAP)`: 7 and 11 `spec.gap`, not 9 and 13.
- **A part marked not on board** is absent, so a requirement naming it is `spec.unknown_part` or `spec.unknown_pad`,
  not `spec.not_fitted`; the record's flags lose `not_on_board` (§32.3.2, §32.5).
- **One pin on two nets** is `sch.pin_on_two_nets` (E), deciding M1's open "a pin on two nets": a pad is on one net.
  It replaces the reader's `sch.unmapped` for one number drawn at two points.
- **`place --draft` and `fab` are cut** (direction §0.9, `99b1ccd`): §32.10's commands, M7's row and tests, `fab.blocked`,
  pcbc-place's place in M8's keep list and the pcba-jlc-fab line go. The CLI's `fab` stub is a `cli.not_yet` and goes
  with the others at M8 (question 16).
- **The nightly against 10.0.6.** The M1 fix counted 11 of 54 reproducible recordings different; re-diffed here, 11 of
  the 55 (p2ctl's included): 8 join pins otherwise, 2 name a net otherwise, and p2ctl (§32.6.1). The 12 corpus
  sheets and 6 real projects export alike on both.

**Open.**
- **pcbc's board reader refuses the nightly's boards.** `kicad-cli pcb upgrade` saves a board as file version 20261031,
  and `pcb::read` gives on all 12 corpus boards so saved: every footprint refused (`kicad.malformed`, 12 to 22 a board,
  so no footprint or pad is read), since KiCad 11 writes a footprint's pose as `(transform (translate …) (rotate …)
  (scale …))` in place of `(at …)` (`kicad.unmapped` on `footprint/transform`); on 10 of them `kicad.unmapped` warnings
  on the stackup's `dielectric_model` and `spec_frequency`; and `kicad.version` (W). Not fixed in this stage. Until it
  is, full verify cannot read the refilled board the nightly saves, and the fast tier's recorded runs
  (`pcbc-verify/tests/recorded/`, KiCad 10.0.6's) cannot be recorded again with the pinned KiCad: recorded now, each
  would hold a board pcbc reads as no footprint. They stay 10.0.6's, and the two slow tests that read the nightly's
  saved board fail on it as they must: `full_verify_on_the_corpus_matches_its_recording` (on buck kicad-r1 the
  nightly's DRC gives 37 `silk_over_copper` errors to 10.0.6's 20, its ERC an `unannotated` error 10.0.6 did not give,
  and its netlist and refilled board other bytes) and `kat_save_board_changes_only_fills` (the saved board reads as
  no footprint). Closed at stage N (§35): the reader reads 20261031, and the recordings are the pin's.
- **The edge-v2 hit misses 5 ms.** Its circuit read takes 5.9 ms, mostly the S-expression parse of a 594 kB export,
  and the walk every command makes (`project::read`, which parses each sheet for the sub-sheets it names) 12.7 ms more.
  A hit could skip the walk: if the cache listed the sheets its export reached, hashing those files would decide a hit
  without parsing one, since a sheet whose bytes are unchanged names the same sub-sheets. Not built.
- **The slow tiers on the nightly** (run at the M1b check's fix, below). Green: pcbc-ext's `circuit` (2), pcbc-stage's
  `kat` (9) and `route` (2), pcbc-sch's `sheet` (4), pcbc-cli's `sch`, pcbc-verify's `mutations` (2) and 9 of its 11
  `slow`. Red, each red at `a17ff61` too, and none of the circuit's:
  - pcbc-verify's two that read the nightly's saved board (above);
  - pcbc-stage's `sheet_kicad` (2 of 4): the nightly's ERC reports `Item not annotated: C_BOOT?` on the buck example
    sheet, whose references end in no number, as it does on every corpus sheet (the check, below);
  - pcbc-stage's `place_kicad` (1 of 2) and `pairs`: the nightly's DRC parity names the USB-C land's unwired pins'
    nets `unconnected-(<uuid>-PadA8)` and finds the placed board's pads without them (`place.parity`).
  The sheet and place stages go at M8 (§32.14); their KATs are not moved to the nightly. KiCad 11 also judges a
  `track_angle` written in degrees, which 10.0.6 dropped with its file; `kat_track_angle_reads_in_degrees` and
  `kat_track_angle_reads_without_a_unit` now state the nightly's answer. So the bend pcbc judges itself because KiCad
  could not (§24.5) is a rule KiCad 11 can check; whether it becomes a second method is decided at M4 (§32.17), with
  the owner.

**The independent check of M1b, and what each finding became** (2026-11-19, on `a17ff61`). Each finding was
reproduced first; each fix's test fails on `a17ff61` and passes after.
- **The cache was trusted without checking its content** (major). An export edited in `circuit.net` with its key line
  kept was read as a hit, and §32.8 had full verify take the cached circuit. Now the head line holds the sha-256 of
  the rest, so an edited cache is exported again (`a_cache_edited_by_hand_is_exported_again`), and the arbiter never
  reads the cache: full verify's circuit is its own call 1 (§32.6.3, §32.8, §32.1). A writer who recomputes the digest
  can still feed fast commands a circuit; fast is the model's own loop, and the verdict the gate trusts is full's.
- **The slow tier was red on the pinned KiCad** (major). The two `track_angle` KATs now state the nightly's answer: it
  reads the `deg` suffix (`kat_track_angle_reads_in_degrees` in pcbc-stage, `kat_track_angle_reads_without_a_unit` in
  pcbc-verify, which the check had not run and which was red too). Open: the recordings full verify replays, and the
  two slow tests that read the nightly's saved board, wait for `pcb::read` to read KiCad 11's boards, which this
  stage does not touch (Open, above). Running every slow tier also found pcbc-stage's sheet and place KATs red on the
  nightly, at `a17ff61` as now, though M1b's report said they passed (Open, above).
- **The testkit flagged a pin of type `no_connect`** (minor), which no export does. A flag on such a pin is now a
  mistake in the test (`a_flag_on_a_no_connect_pin_is_a_mistake_in_the_test`), and the stated circuit flags a passive
  pin instead.
- **A unit drawn twice escaped `sch.duplicate_reference`** (minor) when the uuids still fit the unit count (unit A
  twice, B never). The export does not say which unit a uuid draws, but every pin of a placed unit is on a net and
  none of a unit not placed, so a unit is shown placed by a pin only it draws; a component of more uuids than that
  is refused (§32.6.3). Fixture `unit_placed_twice`, test `a_unit_drawn_twice_is_refused`.
- **What KiCad said on an export that succeeded was dropped** (minor). It is `sch.kicad_said` (W) now, kept in the
  cache so every read reports it (`what_kicad_says_on_a_good_export_is_a_fact`). Recording every fixture showed the
  nightly says `Warning: schematic has annotation errors, …` on all 12 corpus sheets, and its ERC names one reference
  of each that ends in no number (`C_BOOT?` on buck, `C_3V3_HF?` on c3_usb). So every corpus
  circuit carries that warning on the pinned KiCad; `the_recordings_are_kicads_exports_today` holds each sheet to what
  `record.py` heard.
- **The key stood for KiCad by the launcher alone** (minor), while the joining of pins lives in Eeschema's kiface. The
  key now holds the kiface's identity too (`a_kiface_replaced_exports_again`).
- **Statements that were wrong** (minor): the `description` class's reason (edge-v2's sheets are KiCad 9's, written
  without the field: the table above); an unannotated reference is one component per `?` reference on each sheet
  instance, not one per symbol (§32.6.2, `netlist.rs`); §32.0's "under 1 ms" is 0.2–0.9 ms, 1.0–3.1 ms with the walk;
  §32.4's pcbc rows are applied by hand, not measured.
- **Two places ran the export** (minor). `KicadCli::sch_netlist` is gone; `circuit::export` is the one place pcbc asks
  KiCad for a circuit, the sheet stage's netlist included. The arbiter's call 1 (`netlist_in`) stays its own, recorded
  with ERC and DRC. `Netlist::nodes_by_name` no longer filters `#` references: none of the nightly's 55 exports of
  the M1 sheets (flat_probe's `#X1` among them) holds one.
- **The comparison never compared `uuid_path`, `loc` or the net class** (minor). `uuid_path` is now held to KiCad's
  own boards rather than to the deleted reader: on the 8 corpus boards KiCad's update wrote, every footprint's path
  is its part's and every part has one (`each_uuid_path_is_its_footprints_path`; the pcbc arms' boards name no path).
  The rule for a symbol of several units (the first uuid) has no board to be held to: no kicad-cli command writes a
  board from a sheet, and none of the 18 projects places such a symbol. The reader had no net class, and `loc` is
  the export's sheet file and first uuid, which the uuid_path test covers.
- **§25.10 and §32.B item 8** still described fast never starting KiCad and `sch.reader_differs`; both now point at
  what replaced them.

### 32.22 Stage M2, as built

Built 2026-11-20 on `b48d6bf`, the pinned KiCad nightly, every cargo and kicad-cli run under `heavy.py`. The gate (G)
did not run: it waits for the owner's answer to question 1 and runs separately on `285faef`. board.star's table, its
loaders and their callers are untouched but for path-neutral wording in shared texts, and no file is evaluated against
both tables but a value file (§32.2.2).

**What was built.**
- **The physics table** (`pcbc_lang::physics`): `Ground`, `Rail` and `Net` (role `Net`), `Board`, `Plane`, `Angles`,
  `Bridge`, the requirement statements (the board table's own `Stmt` constants, `pcbc_lang::table::PATH` …), the value
  builders, `Netlist` (role `Record`) and `Component`; `physics::describe` and `gap_fields`. `load_physics(path) ->
  pcbc_model::Physics` evaluates a physics file and its loads against it with its own globals (the table and `GAP`):
  the stated nets, the board, planes, bridges, requirements, angles, the record, the owed fields, facts and reads.
- **GAP** (`values::GapValue`, `Lit::Gap`): the binder takes it where §32.2.6 says and refuses it elsewhere as
  `lang.type`, naming why; each one stands as `spec.gap` per subject, its requirement's own fact.
- **The record** (`Netlist(nets=, parts=, flags=)`), its types checked by the binder (`Ty::NetPins`, `Ty::PartRows`,
  `Ty::Flags`); in a loaded file, in a loaded file's function, or twice, it is `load.eval`.
- **The library** (`pcbc_lang::load_library(dir) -> pcbc_model::Library`): every `components/**/part.star` in path
  order through the one loader `part()` uses (`build::entry`). `Component` gains `tol_pct` and the `@pcbc//` pair
  (both files vendored, a `PartKind::Passive` entry with no 3D model in its proof; one of each is `lang.type`).
- **The 12 corpus passive entries** (`tests/corpus/h2h-2026-11/components/{Samsung,UniOhm}/`, pinned in `MANIFEST`):
  value and LCSC number as the corpus's own `Capacitor()` and `Resistor()` lines give them; the gate's two EN-divider
  resistors with their ±1 %, 62.5 mW and 50 V and the LCSC source the corpus cites. The other ten state no rating or
  tolerance: no datasheet was read in this stage (Open).
- **`pcbc_check::assemble`** (§32.3.2): binding by (MPN, footprint name) with `part.unbound`, `part.ambiguous`,
  `part.symbol_differs`, `part.value_differs`, `part.lcsc_differs`, `instance.prefix` and `sch.field_name`;
  `part.pin_split`; the fitted circuit; resolution of every statement against the sheet (`spec.unknown_net` with the
  names ending in the one written, `spec.auto_net`, `spec.unknown_pad`, `spec.unknown_part`, `spec.ambiguous_pin`,
  `spec.pad_net`, `spec.not_fitted`); `net.unstated`; open pins (`pin.unbound`). **`pcbc_check::record`**: `of`
  (the circuit's record), `text` (as `spec record` will write it) and `compare` (`spec.no_record`,
  `spec.netlist_changed`, `spec.net_renamed`). **`pcbc_check::check_project`** runs the three and check's families on
  the design; on it check does not resolve again and proves every library entry (`Index::sheet`).
- **The circuit** (pcbc-kicad): a part carries its embedded symbol's pins (`circuit::Part::symbol`), and
  `circuit::natural_cmp` orders pin names; the testkit joins a net name stated twice.
- **Fixtures**: the two given circuits' exports (`tests/fixtures/circuit/corpus/given-{buck,c3_usb}.net`, recorded by
  `record.py` with the pinned nightly, which says "schematic has annotation errors" on both, as on every corpus
  sheet); the six corpus physics files of §32.11.2 (`tests/fixtures/physics/h2h-2026-11/`: `buck_reqs.star` and
  `c3_usb_reqs.star`, each one function with the gate's additions as its argument, and the six top files, each a load,
  one call and its record). The records were written by a writer independent of pcbc's (a Python script reading the
  exports, in the build's scratch), equal to §32.A.1's and §32.A.3's byte for byte.
- **Codes**: the 14 of §32.14 marked M2, each with its emitter; `net.duplicate`, `pin.unbound`, `spec.unknown_net` and
  `spec.unknown_pad` widened in `CODES` to their meaning on the sheet. `every_emitted_code_is_explained` holds both
  ways (the scan reads the physics table's `fact(…)` as it reads the board table's).

**Acceptance (§32.18 M2).**

| Criterion | Result |
|---|---|
| §32.17's M2 tests | all written and passing: pcbc-lang 10 (`tests/physics.rs`, with 5 more), pcbc-check 22 (`tests/sheet.rs`) and the corpus's (`tests/corpus.rs`, 8) |
| The twins of check's and lang's tests | 51 of check's 58 in `pcbc-check/tests/sheet.rs` (the 7 others are of retired codes or syntax, or the code-table guard); the loader's in `pcbc-lang/tests/physics.rs` |
| The 8 global-label boards bind every part | `the_global_label_boards_bind_every_part`: 12 instances on each buck board and 19 on each c3_usb board, each bound, with no binding fact, no `pin.unbound` and no `part.pin_split` |
| The 4 pcbc-arm boards give `part.unbound` 12/12 and 19/19 | `the_pcbc_arms_bind_no_part`: 12 of 12 and 19 of 19, each "its MPN empty, footprint empty" |
| `requirement_ids_map_from_board_star` | passes on the corpus's six top files against S0's `requirement_ids.json`, as a multiset: every id equal, its `#n` kept, but `NetReq(X)`, which is `Rail(X)` for the SPECs' power nets (VIN, 5V; VBUS, 3V3, stated in the test, never read from the physics file under test) and `Net(X)` otherwise; `NetReq(SW)` and `NetReq(SW)#2` are one `Net(SW)`; no other id |
| Every new code in the codes table with its explanation | the 14, and `every_emitted_code_is_explained` both ways |
| §32.A's facts | `the_corpus_physics_gives_section_32a_facts`: A.1's 4 `spec.gap` (in §32.2.6's words), 2 `rail.partial`, 3 `path.no_temp_rise`, `loop.no_budget`; A.3's 2 `spec.gap`, 2 `rail.partial`, 2 `path.no_temp_rise`, the Pair's three warnings and `thermal.no_rise`; the gate files on the 8 boards and the given circuits err only on c3_usb's `pair.no_gap`, which board.star's check gives too, and on buck kicad-r2's two Value changes |
| §32.5's measurement | reproduced (`the_kicad_r1_records_against_every_sheet`), with the given circuit's drift as measured (below) |
| Green | in a clean clone, `cargo test --workspace` 743 passed, 0 failed, 42 ignored, and `cargo clippy --workspace --all-targets -- -D warnings` clean, at the last code commit; each earlier commit green too (647 / 0 / 42 with the fixtures, 662 / 0 / 42 with the physics file and library); the slow tier's `the_recordings_are_kicads_exports_today`, now over the given circuits too, and `a_project_library_is_no_input_of_the_circuit` pass |

**What differs from §32, and why** (each fixed in §32's text in this stage's last commit):
- **Rail's `tol_pct` takes 0** (`Ty::PctZero`): §32.A's gate files write `tol_pct = 0` (question 10), which a
  percentage over 0 refused.
- **GAP's fields are those whose value is a number, a word or a fab profile.** §32.2.6 listed Isolation's five fields
  and said GAP never names a net; `a` and `b` name nets, so they take no GAP, and Bridge's `at` (a part) none either.
- **`NetKind::Owed`** besides `Unlabelled`: a GAP kind, or a sheet net no statement states, has no kind to derive by.
- **A `Net` is a requirement only when it writes a number**, and a requirement's id is its statement's name, so a
  physics `Net(X)` is `Net(X)` and the board path's ids are unchanged.
- **`passive_value` moved to `pcbc_model::num`**, not into `assemble`: the board path's `Resistor()` reads it until M8.
- **`Physics` and `Library` live in pcbc-model**, and `assemble` returns a `Design` with every fact in `load_facts`;
  `check_project` is the sheet path's entry. A stopped physics file adds nothing of assemble's and no record compare.
- **LCSC is compared only where the sheet carries an `LCSC` field**: buck kicad-r1, limits-r1 and limits-r2 spell
  `LCSC Part` on every part, and an absent field differing from every entry would have made the 8 boards fail.
- **An open pin is on no net**: a pin alone on KiCad's `unconnected-(…)` net is no instance pin, and `part.pin_split`
  does not count it (each of the ESP32's 14 NC pins is its own KiCad net).
- **A refused net statement still states its nets**, as a refused board.star declaration names its net.
- **The circuit's part carries its embedded symbol** (§32.6.3), since `part.symbol_differs` compares every pin, placed or
  not; the testkit joins a net name stated twice.
- **§32.5's gate drift**: `given/buck` against the h2h record also changes R_EN's MPN, and its connectors' Value is
  their MPN, as on buck kicad-r2.
- **`requirement_ids_map_from_board_star` runs at M2**, in pcbc-check, on the corpus's six files; the examples' ids
  are M6's (§32.17).
- **Where the fixtures are**: the six physics files under `tests/fixtures/physics/h2h-2026-11/` (M4 puts the corpus's
  own in the corpus, with its `MANIFEST`), and the given circuits' exports beside the corpus's.
- **On the sheet every library entry is proven and registered**, placed or not (§32.11.2 item 9).
- **Angles** is a board statement of the physics table, stored in `Physics.angles` (`copper.duplicate` on a second,
  `copper.no_source` without its source).

**Open.**
- **Shared texts that keep board.star's names**: the board table's `elsewhere` entries that only map a Python keyword
  and `net.ground_volts`/`net.volts_on_rail` (which a physics file cannot reach: a net is stated once) go at M8 with
  the board table (§32.2.7).
- **Ten passive entries carry no rating or tolerance**: §32.3.2 asks for those their datasheets give; none was read
  here. Until they are, their ratings are not checked (M4 judges ratings on this design).
- **An unbound fitted part** is an instance of no entry: its stations resolve against the sheet (`assemble`), and
  every requirement naming it is unresolved, its verdicts naming the binding fact (§32.3.2); V2 and its ratings are
  M4's to mark not checked.
- **An instance's place** is its sheet file at line 0 (the export has no lines); facts on a part carry its `Place`.
  `Instance` gains the uuid, fields and flags at M8 (§32.14).
- **The CLI** does not call `check_project` yet: `pcbc check <project>` is M3's, with `spec init` and `spec record`
  (`record::text` is the record's writer).

**The independent check of M2, and what each finding became.** A separate check (a clean clone, its own live exports
of the given circuits, its own Python reader of the 14 recordings, probe tests) found the acceptance met but for two
claims, one major issue and eight minor ones. Each was reproduced by a test that failed before its fix and passes
after, in four commits on `b9b4019`:
- **Verdicts on a GAP field named no GAP** (major): `Rail(nominal = GAP)` lost its clearance verdict and left its
  tolerance, ripple and transient "judged at verify", and `tol_pct = GAP` left its clearance "judged by KiCad DRC"
  beside a `spec.gap` saying no clearance is sized; Thermal's `watts` and KeepAway's `mm` the same. Fixed in `43eed12`:
  each property a GAP stops ends not judged at stage `spec`, naming the `spec.gap` (§32.2.6's table).
- **An unbound fitted part's requirements claimed a later stage would judge them**: fixed in `43eed12`, such a
  requirement is unresolved, each verdict naming `part.unbound` or `part.ambiguous` (§32.3.2). The rules that read
  pads through the entry still wait for it to bind, which §32.3.2 now says.
- **A Plane on a KiCad-made or unknown name** gave nothing, or `plane.unknown_net` in board.star's words; **a Bridge at
  a DNP part** gave `bridge.no_part` beside `spec.not_fitted`. Fixed in `8f4dbab`: assemble resolves planes as every
  statement, and check judges no plane net or bridge assemble already refused.
- **Board.star wording on the physics path**: `spec.conflict`/`spec.repeated` printed `NetReq(X)`, `switch.no_input`
  and `analog.no_noise` `NetReq(…=)`, and the shared table's `max_mm`, Thermal and `optional_pins` texts named
  board.star constructs. Fixed in `8f4dbab` (the statement written; path-neutral shared texts). What remains is listed
  under Open.
- **An unsourced epsilon decided Value equality** (`1e-9` relative): fixed in `8f4dbab`, equal only as one number.
- **The record accepted what `spec record` never writes** (a stray flag, a pin twice) and took a reordered flag list
  for drift: fixed in `6118fd8` (§32.5).
- **`requirement_ids_map_from_board_star` took Rail or Net from the file under test and dropped multiplicity**: fixed
  in `b0107f8`. With `buck_reqs.star`'s VIN made a `Net`, the old test passed and the new one fails.
- **"No file is evaluated against both tables" was literally false**: the frozen fab profile is loaded under both.
  It is a value file, which §32.2.2 now names as the one exception, held by
  `the_files_both_tables_read_are_value_files` (`b0107f8`).
- **The untied-grounds twin dropped an assertion** of the original: restored in `8f4dbab`.
- **§32.14 said the value parser moved to `assemble`**: it is `pcbc_model::num`, fixed here.

### 32.A The worked physics files

These are the corpus's buck and c3_usb files, written out in full so each reads alone. In the corpus the requirement
statements are written once, in `buck_reqs.star` and `c3_usb_reqs.star`; each top file is a `load`, one call and its
record (§32.11.2).
- `buck.gate.physics.star` and `c3_usb.gate.physics.star` state exactly what A.2 and A.4 state.
- Their records are written by `spec record` on `given/buck` (R_EN 511k; R_EN_BOT 105k on EN and GND) and on
  `given/c3_usb` (J1 on KiCad's symbol and land).
- Each file was checked by hand: every recorded net is stated exactly once, and no statement names a net or reference
  its sheet lacks.

#### A.1 `buck.physics.star`: SPEC-buck as written, on the h2h sheet

```python
# buck: 12 V in, 5 V / 2 A out on a TPS54202. The physics buck.kicad_sch must meet, as SPEC-buck states it
# (docs/h2h-2026-11/SPEC-buck.md): every statement cites its SPEC item, and a required value the SPEC does not give is
# GAP. The circuit is the sheet's.
load("h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-buck "

# Item 1: two copper layers on the SPEC's fab table.
Board(fab = h2h_2026_11)

# Items 2-6: the nets.
Ground("GND")
Rail("VIN", nominal = 12, tol_pct = GAP, source = _S + "item 2 (line 40): 'a power net at 12 V'")
Rail("5V", nominal = 5, tol_pct = GAP, source = _S + "item 4 (line 42): 'a power net at 5 V'")
Net("SW", kind = "switch", span_mm = 6, source = _S + "item 5 (line 43): the switch node; 'a 6 mm length budget ... a placement budget on how far apart SW's pads may sit (pad-to-pad, straight line)'")
Net("FB", kind = "analog", source = _S + "item 6 (line 44): 'an analog net (the feedback node)'")
Net("BOOT", "EN", kind = GAP)

# Items 7-10: the currents and the paths they take.
Path("SW", "U1.SW", "L1.1", amps = 2, source = _S + "item 7 (line 46): '2 A on SW from U1.SW (pad 2) to L1.1'")
Path("5V", "L1.2", "C_OUT1.1", "J_OUT.1", amps = 2, source = _S + "item 8 (line 48): '2 A on 5V from L1.2, through C_OUT1.1, to J_OUT.1, in that order'")
Path("5V", "C_OUT1.1", "R_FB_TOP.1", sense = True, source = _S + "item 9 (line 50): the divider's top fed from 5V at C_OUT1.1, a feedback (sense) connection carrying no stated current")
Path("VIN", "J_IN.1", "C_IN2.1", "C_IN1.1", "U1.VIN", amps = 1.36, source = _S + "item 10 (line 53): '1.36 A on VIN from J_IN.1, through C_IN2.1, then C_IN1.1, to U1.VIN (pad 3), in that order'")

# Item 11: the input hot loop; the SPEC writes no budget.
Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2", source = _S + "item 11 (line 52): the input hot loop; 'writes no area budget'")

Netlist(
    nets = {
        "5V": ["C_OUT1.1", "C_OUT2.1", "J_OUT.1", "L1.2", "R_FB_TOP.1"],
        "BOOT": ["C_BOOT.1", "U1.6"],
        "EN": ["R_EN.2", "U1.5"],
        "FB": ["R_FB_BOT.1", "R_FB_TOP.2", "U1.4"],
        "GND": ["C_IN1.2", "C_IN2.2", "C_OUT1.2", "C_OUT2.2", "J_IN.2", "J_OUT.2", "R_FB_BOT.2", "U1.1"],
        "SW": ["C_BOOT.2", "L1.1", "U1.2"],
        "VIN": ["C_IN1.1", "C_IN2.1", "J_IN.1", "R_EN.1", "U1.3"],
    },
    parts = {
        "C_BOOT": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_IN1": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_IN2": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_OUT1": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_OUT2": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "J_IN": ("B2B-XH-A", "B2B-XH-A(LF)(SN)", "CONN-TH_B2B-XH-A-LF-SN"),
        "J_OUT": ("B2B-XH-A", "B2B-XH-A(LF)(SN)", "CONN-TH_B2B-XH-A-LF-SN"),
        "L1": ("15uH", "FXL0630-150-M", "IND-SMD_L7.0-W6.6_FXL0630"),
        "R_EN": ("100k", "0402WGF1003TCE", "R_0402_1005Metric"),
        "R_FB_BOT": ("13.3k", "0402WGF1332TCE", "R_0402_1005Metric"),
        "R_FB_TOP": ("100k", "0402WGF1003TCE", "R_0402_1005Metric"),
        "U1": ("TPS54202DDCR", "TPS54202DDCR", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
    },
    flags = {},
)
```

Among the facts, with every part bound:
- from check: 4 `spec.gap` (VIN's and 5V's tolerances; BOOT's and EN's kinds), 2 `rail.partial`, 3 `path.no_temp_rise`
  and `loop.no_budget`;
- from compile: `part.rating_volts` on U1.EN. VIN surely stands at its nominal 12 V, and R_EN alone carries it to EN,
  rated 7 V (SLVSD26C §5.1). The ratings VIN's nominal does not exceed are `part.rating_not_checked`.

#### A.2 `buck.gate-h2h.physics.star`: the gate's physics, on the h2h sheet

```python
# buck: 12 V in, 5 V / 2 A out on a TPS54202. The physics buck.kicad_sch must meet, as the gate states it: SPEC-buck
# (docs/h2h-2026-11/SPEC-buck.md) with the rise, the hot-loop budget, the voltages SPEC-buck leaves unwritten and TI's
# layout rule under the converter (docs/rust-architecture.md §25.14.1, §25.16), on the circuit SPEC-buck supplied: EN
# pulled to VIN through R_EN alone.
load("h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-buck "
_RISE = "temp_rise_c: owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"
_GATE_V = "the gate reads the SPEC's 'a power net at N V' as at most N V (docs/rust-architecture.md §25.14.1, §32.19 question 10), so tol_pct = 0"

Board(fab = h2h_2026_11)

Ground("GND")
Rail("VIN", nominal = 12, tol_pct = 0, source = _S + "item 2 (line 40): 'a power net at 12 V'; tol_pct: " + _GATE_V)
Rail("5V", nominal = 5, tol_pct = 0, source = _S + "item 4 (line 42): 'a power net at 5 V'; tol_pct: " + _GATE_V)
Net(
    "SW",
    kind = "switch",
    span_mm = 6,
    volts = 12,
    source = _S + "item 5 (line 43): span_mm, 'a placement budget on how far apart SW's pads may sit (pad-to-pad, straight line)'" +
             "; volts: a synchronous buck's switch node stands at its input while the high-side switch conducts (TI TPS54202 SLVSD26C Table 4-1: SW, the switch node), and the input is item 2's 12 V",
)
Net("FB", kind = "analog", source = _S + "item 6 (line 44): 'an analog net (the feedback node)'")
Net("BOOT", kind = "signal", volts = 19, source = "TI TPS54202 SLVSD26C §5.1 Absolute Maximum Ratings: BOOT is rated against SW, at most 7 V above it, so BOOT is at most SW's 12 V plus 7 V")
Net("EN", kind = "signal")

Path("SW", "U1.SW", "L1.1", amps = 2, temp_rise_c = 10, source = _S + "item 7 (line 46): '2 A on SW from U1.SW (pad 2) to L1.1'; " + _RISE)
Path("5V", "L1.2", "C_OUT1.1", "J_OUT.1", amps = 2, temp_rise_c = 10, source = _S + "item 8 (line 48): '2 A on 5V from L1.2, through C_OUT1.1, to J_OUT.1, in that order'; " + _RISE)
Path("5V", "C_OUT1.1", "R_FB_TOP.1", sense = True, source = _S + "item 9 (line 50): the divider's top fed from 5V at C_OUT1.1, a feedback (sense) connection carrying no stated current")
Path("VIN", "J_IN.1", "C_IN2.1", "C_IN1.1", "U1.VIN", amps = 1.36, temp_rise_c = 10, source = _S + "item 10 (line 53): '1.36 A on VIN from J_IN.1, through C_IN2.1, then C_IN1.1, to U1.VIN (pad 3), in that order'; " + _RISE)

Loop(
    "C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2",
    max_nh = 2.37,
    source = _S + "item 11 (line 52): the input hot loop" +
             "; max_nh: owner preference for the gate (docs/rust-architecture.md §25.20 question 11): 1.2 x buck limits-r1's 1.979 nH, the least of the h2h-2026-11 corpus (§25.8.1), rounded down; TI gives the TPS54202 no edge time, so no physics budget derives",
)

Under(
    "U1",
    nets = ["SW"],
    routes = ["C_IN1.1>U1.VIN>U1.GND>C_IN1.2"],
    body = [(-1.45, -0.8), (1.45, -0.8), (1.45, 0.8), (-1.45, 0.8)],
    source = "TI TPS54202 SLVSD26C §7.4.1 Layout Guidelines: switching current must not flow under the device (SW and the input hot loop, docs/rust-architecture.md §25.20 question 6); body: the package outline 2.9 x 1.6 mm, the part's body_mm=(2.9, 1.6) and its footprint SOT-23-6_L2.9-W1.6",
)

Netlist(
    nets = {
        "5V": ["C_OUT1.1", "C_OUT2.1", "J_OUT.1", "L1.2", "R_FB_TOP.1"],
        "BOOT": ["C_BOOT.1", "U1.6"],
        "EN": ["R_EN.2", "U1.5"],
        "FB": ["R_FB_BOT.1", "R_FB_TOP.2", "U1.4"],
        "GND": ["C_IN1.2", "C_IN2.2", "C_OUT1.2", "C_OUT2.2", "J_IN.2", "J_OUT.2", "R_FB_BOT.2", "U1.1"],
        "SW": ["C_BOOT.2", "L1.1", "U1.2"],
        "VIN": ["C_IN1.1", "C_IN2.1", "J_IN.1", "R_EN.1", "U1.3"],
    },
    parts = {
        "C_BOOT": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_IN1": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_IN2": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_OUT1": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_OUT2": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "J_IN": ("B2B-XH-A", "B2B-XH-A(LF)(SN)", "CONN-TH_B2B-XH-A-LF-SN"),
        "J_OUT": ("B2B-XH-A", "B2B-XH-A(LF)(SN)", "CONN-TH_B2B-XH-A-LF-SN"),
        "L1": ("15uH", "FXL0630-150-M", "IND-SMD_L7.0-W6.6_FXL0630"),
        "R_EN": ("100k", "0402WGF1003TCE", "R_0402_1005Metric"),
        "R_FB_BOT": ("13.3k", "0402WGF1332TCE", "R_0402_1005Metric"),
        "R_FB_TOP": ("100k", "0402WGF1003TCE", "R_0402_1005Metric"),
        "U1": ("TPS54202DDCR", "TPS54202DDCR", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
    },
    flags = {},
)
```

On this sheet EN is VIN's 12 V through R_EN, so compile reports `part.rating_volts` on U1.EN (7 V, SLVSD26C §5.1).
That is the fault this file exists to reproduce. On `given/buck`, the same statements put EN at 2.080 V at most, and
there is no error. From M5 the divider's FB passes its setpoint on both sheets (§32.3.4).

#### A.3 `c3_usb.physics.star`: SPEC-c3_usb as written, on the h2h sheet

```python
# c3_usb: an ESP32-C3 on USB-C with an LDO and ESD. The physics c3_usb.kicad_sch must meet, as SPEC-c3_usb states it
# (docs/h2h-2026-11/SPEC-c3_usb.md): every statement cites its SPEC item, and a required value the SPEC does not give
# is GAP. The circuit is the sheet's.
load("h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-c3_usb "

# Item 1: two copper layers on the SPEC's fab table.
Board(fab = h2h_2026_11)

# Items 4-7: the nets.
Ground("GND")
Rail("VBUS", nominal = 5, tol_pct = GAP, source = _S + "item 4 (line 206): 'a power net at 5 V'")
Rail("3V3", nominal = 3.3, tol_pct = GAP, source = _S + "item 5 (line 207): 'a power net at 3.3 V'")
Net("EN", "BOOT", "LED", "LED_A", "CC1", "CC2", kind = "signal", source = _S + "item 7 (line 211): 'digital nets'")
Net("USB_DP", "USB_DN", kind = "signal", source = _S + "item 2 (line 205): the members of 'a differential pair'")

# Items 2-3: the USB pair and its feed order (connector, ESD, module).
Pair("USB_DP", "USB_DN", z_diff_ohm = 90, source = _S + "item 2 (line 205): 'a differential pair, kind USB 2.0 high speed, 90 ohm differential impedance'")
Path("USB_DP", "J1.A6", "U3.1", "U1.27", source = _S + "item 3 (line 214): 'USB_DP runs J1.A6 -> U3.1 -> U1.27'")
Path("USB_DN", "J1.A7", "U3.3", "U1.26", source = _S + "item 3 (line 215): 'USB_DN runs J1.A7 -> U3.3 -> U1.26'")

# Items 8-9: the currents and the paths they take.
Path("VBUS", "J1.VBUS", "U2.VIN", amps = 0.5, source = _S + "item 8 (line 209): '0.5 A on VBUS from J1.VBUS ... to U2.VIN'")
Path("3V3", "U2.VOUT", "U1.3V3", amps = 0.5, source = _S + "item 9 (line 210): '0.5 A on 3V3 from U2.VOUT to U1.3V3 (U1 pad 3)'")

# Item 10: the module's exposed pad; no limit written.
Thermal("U1.49", watts = 0.35, source = _S + "item 10 (line 218): 'U1 dissipates 0.35 W through pad U1.49'")

Netlist(
    nets = {
        "3V3": ["C_3V3.1", "C_3V3_HF.1", "C_MCU.1", "C_MCU_HF.1", "R_BOOT.1", "R_EN.1", "U1.3", "U2.5"],
        "BOOT": ["R_BOOT.2", "SW_BOOT.1", "U1.23"],
        "CC1": ["J1.A5", "R_CC1.1"],
        "CC2": ["J1.B5", "R_CC2.1"],
        "EN": ["C_EN.1", "R_EN.2", "SW_RST.1", "U1.8"],
        "GND": ["C_3V3.2", "C_3V3_HF.2", "C_EN.2", "C_MCU.2", "C_MCU_HF.2", "C_VBUS.2", "C_VBUS_HF.2", "D1.2", "J1.1", "J1.2", "J1.3", "J1.4", "J1.A1B12", "J1.B1A12", "R_CC1.2", "R_CC2.2", "SW_BOOT.2", "SW_RST.2", "U1.1", "U1.2", "U1.11", "U1.14", "U1.36", "U1.37", "U1.38", "U1.39", "U1.40", "U1.41", "U1.42", "U1.43", "U1.44", "U1.45", "U1.46", "U1.47", "U1.48", "U1.49", "U1.50", "U1.51", "U1.52", "U1.53", "U2.2", "U3.2"],
        "LED": ["R_LED.1", "U1.16"],
        "LED_A": ["D1.1", "R_LED.2"],
        "USB_DN": ["J1.A7", "J1.B7", "U1.26", "U3.3", "U3.4"],
        "USB_DP": ["J1.A6", "J1.B6", "U1.27", "U3.1", "U3.6"],
        "VBUS": ["C_VBUS.1", "C_VBUS_HF.1", "J1.A4B9", "J1.B4A9", "U2.1", "U2.3", "U3.5"],
    },
    parts = {
        "C_3V3": ("10uF", "CL10A106KP8NNNC", "C_0603_1608Metric"),
        "C_3V3_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_EN": ("1uF", "CL05A105KA5NQNC", "C_0402_1005Metric"),
        "C_MCU": ("10uF", "CL10A106KP8NNNC", "C_0603_1608Metric"),
        "C_MCU_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_VBUS": ("10uF", "CL10A106KO8NQNC", "C_0603_1608Metric"),
        "C_VBUS_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "D1": ("KT-0603R", "KT-0603R", "LED-SMD_L1.6-W0.8-R-RD"),
        "J1": ("TYPE-C-31-M-12", "TYPE-C-31-M-12", "USB-C_SMD-TYPE-C-31-M-12_1"),
        "R_BOOT": ("10k", "0402WGF1002TCE", "R_0402_1005Metric"),
        "R_CC1": ("5.1k", "0402WGF5101TCE", "R_0402_1005Metric"),
        "R_CC2": ("5.1k", "0402WGF5101TCE", "R_0402_1005Metric"),
        "R_EN": ("10k", "0402WGF1002TCE", "R_0402_1005Metric"),
        "R_LED": ("1k", "0402WGF1001TCE", "R_0402_1005Metric"),
        "SW_BOOT": ("B3U-1000P", "B3U-1000P", "SW_SPST_B3U-1000P"),
        "SW_RST": ("B3U-1000P", "B3U-1000P", "SW_SPST_B3U-1000P"),
        "U1": ("ESP32-C3-MINI-1-N4", "ESP32-C3-MINI-1-N4", "WIFIM-SMD_ESP32-C3-MINI-1"),
        "U2": ("AP2112K-3.3TRG1", "AP2112K-3.3TRG1", "SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL"),
        "U3": ("USBLC6-2SC6", "USBLC6-2SC6", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
    },
    flags = {},
)
```

Among check's facts, with every part bound: 2 `spec.gap` (VBUS's and 3V3's tolerances), 2 `rail.partial`, the two
`path.no_temp_rise`, the Pair's missing inputs, and `thermal.no_rise`. Compile judges the ratings at VBUS's 5 V and
3V3's 3.3 V nominals.

#### A.4 `c3_usb.gate-h2h-land.physics.star`: the gate's physics, on the h2h sheet and J1 land

```python
# c3_usb: an ESP32-C3 on USB-C with an LDO and ESD. The physics c3_usb.kicad_sch must meet, as the gate states it:
# SPEC-c3_usb (docs/h2h-2026-11/SPEC-c3_usb.md) with the rise, the pair's tolerance and budgets, the ESD stations by
# pin, the module's antenna keep-out and the voltages SPEC-c3_usb leaves unwritten (docs/rust-architecture.md
# §25.14.1, §25.16), on the circuit and J1 land SPEC-c3_usb supplied. J1.A6, J1.A7 and J1.VBUS name pins of both J1
# symbols, so the statements hold on either land.
load("h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-c3_usb "
_RISE = "temp_rise_c: owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"
_GATE_V = "the gate reads the SPEC's 'a power net at N V' as at most N V (docs/rust-architecture.md §25.14.1, §32.19 question 10), so tol_pct = 0"

Board(fab = h2h_2026_11)

Ground("GND")
Rail("VBUS", nominal = 5, tol_pct = 0, source = _S + "item 4 (line 206): 'a power net at 5 V'; tol_pct: " + _GATE_V)
Rail("3V3", nominal = 3.3, tol_pct = 0, source = _S + "item 5 (line 207): 'a power net at 3.3 V'; tol_pct: " + _GATE_V)
Net("EN", kind = "signal", source = _S + "item 7 (line 211): 'digital nets'")
Net("BOOT", "LED", "LED_A", kind = "signal", volts = 3.3, source = _S + "item 7 (line 211): 'digital nets'; volts: U1's GPIOs IO9 and IO10 are supplied from its 3V3 (item 5, line 207: 'a power net at 3.3 V'), and a push-pull output stays within its supply; R_BOOT pulls BOOT to 3V3, and LED_A is LED through R_LED")
Net("CC1", "CC2", kind = "signal", volts = 5, source = _S + "item 7 (line 211): 'digital nets'; volts: owner preference for the gate (docs/rust-architecture.md §25.20 question 26): a USB source pulls CC up from its own supply, taken as VBUS's 5 V (item 4); any value up to 15 V gives the same spacings")
Net("USB_DP", "USB_DN", kind = "signal", volts = 3.6, source = _S + "item 2 (line 205): the members of 'a differential pair'; volts: Universal Serial Bus Specification Revision 2.0 (2000), Table 7-7: a driven high level (VOH) of at most 3.6 V")

Pair(
    "USB_DP", "USB_DN",
    z_diff_ohm = 90,
    z_tol_pct = 15,
    uncoupled_mm = 2,
    skew_ps = 3.577,
    source = _S + "item 2 (line 205): z_diff_ohm, 'a differential pair, kind USB 2.0 high speed, 90 ohm differential impedance'" +
             "; z_tol_pct: Universal Serial Bus Specification Revision 2.0 (2000), chapter 7: 90 ohm +-15 % differential" +
             "; uncoupled_mm: the gate's owner preference (docs/rust-architecture.md §25.20 question 10): the Python tree's usb_hs preset, 2 mm, which cites TI's USB layout notes (usb_layout_basics); the owner confirms the citation" +
             "; skew_ps: the same preset's 0.5 mm length match (TI usb_layout_basics, the owner confirms) as a time on this stack: no line here is slower than its Dk 4.6 dielectric (h2h_2026_11), so 0.5 mm takes at most 0.5 x sqrt(4.6) / 0.299792458 = 3.577 ps",
)
# The USBLC6's pads 1 and 6 are one pin (I/O1) and 3 and 4 another (I/O2), meant for flow-through: the station is the pin.
Path("USB_DP", "J1.A6", "U3.I/O1", "U1.27", source = _S + "item 3 (line 214): 'USB_DP runs J1.A6 -> U3.1 -> U1.27'; U3.1 is pin I/O1")
Path("USB_DN", "J1.A7", "U3.I/O2", "U1.26", source = _S + "item 3 (line 215): 'USB_DN runs J1.A7 -> U3.3 -> U1.26'; U3.3 is pin I/O2")

Path("VBUS", "J1.VBUS", "U2.VIN", amps = 0.5, temp_rise_c = 10, source = _S + "item 8 (line 209): '0.5 A on VBUS from J1.VBUS ... to U2.VIN'; " + _RISE)
Path("3V3", "U2.VOUT", "U1.3V3", amps = 0.5, temp_rise_c = 10, source = _S + "item 9 (line 210): '0.5 A on 3V3 from U2.VOUT to U1.3V3 (U1 pad 3)'; " + _RISE)

Thermal("U1.49", watts = 0.35, source = _S + "item 10 (line 218): 'U1 dissipates 0.35 W through pad U1.49'")

# The antenna area is the 5.4 mm of the module's 16.6 mm body past its 11.2 mm land: in the footprint's frame the body
# runs y = -11 to 5.6 and the antenna area y = -11 to -5.6 (the footprint's silk line), x = -6.6 to 6.6.
Under(
    "U1",
    region = [(-6.6, -11), (6.6, -11), (6.6, -5.6), (-6.6, -5.6)],
    source = "Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2: Figure 11-1 'Antenna Area' (the 5.4 mm of the 16.6 mm body past the 11.2 mm land) and Figure 3-1 Note A (the antenna area is the module's own keepout zone): no copper of any net under it on any layer",
)

Netlist(
    nets = {
        "3V3": ["C_3V3.1", "C_3V3_HF.1", "C_MCU.1", "C_MCU_HF.1", "R_BOOT.1", "R_EN.1", "U1.3", "U2.5"],
        "BOOT": ["R_BOOT.2", "SW_BOOT.1", "U1.23"],
        "CC1": ["J1.A5", "R_CC1.1"],
        "CC2": ["J1.B5", "R_CC2.1"],
        "EN": ["C_EN.1", "R_EN.2", "SW_RST.1", "U1.8"],
        "GND": ["C_3V3.2", "C_3V3_HF.2", "C_EN.2", "C_MCU.2", "C_MCU_HF.2", "C_VBUS.2", "C_VBUS_HF.2", "D1.2", "J1.1", "J1.2", "J1.3", "J1.4", "J1.A1B12", "J1.B1A12", "R_CC1.2", "R_CC2.2", "SW_BOOT.2", "SW_RST.2", "U1.1", "U1.2", "U1.11", "U1.14", "U1.36", "U1.37", "U1.38", "U1.39", "U1.40", "U1.41", "U1.42", "U1.43", "U1.44", "U1.45", "U1.46", "U1.47", "U1.48", "U1.49", "U1.50", "U1.51", "U1.52", "U1.53", "U2.2", "U3.2"],
        "LED": ["R_LED.1", "U1.16"],
        "LED_A": ["D1.1", "R_LED.2"],
        "USB_DN": ["J1.A7", "J1.B7", "U1.26", "U3.3", "U3.4"],
        "USB_DP": ["J1.A6", "J1.B6", "U1.27", "U3.1", "U3.6"],
        "VBUS": ["C_VBUS.1", "C_VBUS_HF.1", "J1.A4B9", "J1.B4A9", "U2.1", "U2.3", "U3.5"],
    },
    parts = {
        "C_3V3": ("10uF", "CL10A106KP8NNNC", "C_0603_1608Metric"),
        "C_3V3_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_EN": ("1uF", "CL05A105KA5NQNC", "C_0402_1005Metric"),
        "C_MCU": ("10uF", "CL10A106KP8NNNC", "C_0603_1608Metric"),
        "C_MCU_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_VBUS": ("10uF", "CL10A106KO8NQNC", "C_0603_1608Metric"),
        "C_VBUS_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "D1": ("KT-0603R", "KT-0603R", "LED-SMD_L1.6-W0.8-R-RD"),
        "J1": ("TYPE-C-31-M-12", "TYPE-C-31-M-12", "USB-C_SMD-TYPE-C-31-M-12_1"),
        "R_BOOT": ("10k", "0402WGF1002TCE", "R_0402_1005Metric"),
        "R_CC1": ("5.1k", "0402WGF5101TCE", "R_0402_1005Metric"),
        "R_CC2": ("5.1k", "0402WGF5101TCE", "R_0402_1005Metric"),
        "R_EN": ("10k", "0402WGF1002TCE", "R_0402_1005Metric"),
        "R_LED": ("1k", "0402WGF1001TCE", "R_0402_1005Metric"),
        "SW_BOOT": ("B3U-1000P", "B3U-1000P", "SW_SPST_B3U-1000P"),
        "SW_RST": ("B3U-1000P", "B3U-1000P", "SW_SPST_B3U-1000P"),
        "U1": ("ESP32-C3-MINI-1-N4", "ESP32-C3-MINI-1-N4", "WIFIM-SMD_ESP32-C3-MINI-1"),
        "U2": ("AP2112K-3.3TRG1", "AP2112K-3.3TRG1", "SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL"),
        "U3": ("USBLC6-2SC6", "USBLC6-2SC6", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
    },
    flags = {},
)
```

On this land, part proving fails J1 on its GND–VBUS gaps (0.100179 and 0.099976 mm at 5 V): the fault this file exists
to reproduce. On `given/c3_usb`, KiCad's land passes.

### 32.B Review findings

Round 1 (2026-11-18): two refuters, physics-loss and buildability. Every blocker and major is fixed in the text; the
minors are fixed except where noted. Each line names the finding, then what it became.

**Physics loss**
1. *The as-written base file lost the EN catch; §32.11.2 and §32.17 contradicted each other.* A GAP tolerance now
   leaves a rail surely at its nominal, with no bound (§32.2.6, §32.9). EN stays `part.rating_volts` under the base
   file, and A.1, §32.11.2, §32.13 and §32.17 agree. The finding's other fix, `Rail(nominal=12)` read as [0, 12] with
   no tolerance, is not taken: it reads the SPEC as "at most 12 V", which is the gate's cited reading (tol_pct = 0), not
   what the SPEC writes.
2. *Circuit intent lost; EN to GND and FB to 5V pass.*
   - §32.3.5 states the loss, measured.
   - The circuit needs (§32.3.4) catch both, from entries that `spec record` cannot touch. They are now stage M5,
     before the deletion at M8.
   - A requirement gone with its subject is a regression (§32.8, question 21).
   - Not taken for net statements with no property: they judge nothing, so the baseline has nothing to compare, and
     the needs cover what they named.
3. *The gate cannot measure the change.* Four sheet seeds run with the record rewritten, scored against C_model, at G,
   M4 and M5 (§32.12). They stay out of the kill rule, and the owner decides on their outcome (question 22).
4. *DNP unused.* §32.3.2 now defines the fitted circuit, `spec.not_fitted`, the record's `flags`, fab's exclusion,
   and the test `a_dnp_divider_leg_puts_vin_on_en`.
5. *BOM LCSC.* fab takes LCSC from the bound entry (§32.10). (`fab` is cut since, direction §0.9.)
6. *Value parity.* Fixed as `parity.value` (E) (§32.7).
7. *A part with no wired pin.* Every part is recorded and every BOM part binds, wired or not (§32.3.2, §32.5). The
   finding's "bind every non-# symbol" is narrowed by measurement: pinless symbols (holes, fiducials) and parts out of
   the BOM bind no entry, since stepperservo's pad holes would otherwise all be `part.unbound`.

**Buildability**
1. *Stages cannot each end green.* The physics language has its own table from M2. The board table stays until M8, and
   green is part of every stage's acceptance (§32.2.2, §32.18).
2. *No circuit for the ~150 existing tests.* A testkit (`pcbc_kicad::circuit::testkit` since M1b), with a twin-or-move table by stage
   (§32.6.3, §32.17). The finding's other option, a canonical sheet writer, is not taken: the builder needs no
   geometry, and real sheets already cover the reader.
3. *Net-naming rule 6.* `-Pad` names now rank last, TEC is added, and `kat_repeated_pin_name` is added (M1; the reader
   and its rules went at M1b, §32.21).
   The optional narrowing of `sch.reader_differs` to user names was not taken: fast parity compares board pads by name,
   and boards carry KiCad's auto names, so the reader had to name them as KiCad does. Both went at M1b: the circuit is
   KiCad's export, which names every net as KiCad does, and there is no cross-check (question 13).
4. *`net.unstated` against `spec.auto_net`.* Option (a): an unlabelled net is stated by nobody and has
   `NetKind::Unlabelled`, and the record holds its pins (§32.2.3, question 4).
5. *`ProjectFiles`.* `ProjectFile` and `KicadProject` move into pcbc-kicad (§32.6.3).
6. *No board.* The board is optional for spec, check and compile (§32.6.3), with
   `a_boardless_project_inits_and_checks`.
7. *Expected lists miss facts.* The lists are produced by running and reviewed against classes, with `rail.partial`,
   `sch.field_name`, `parity.board_only` and `part.registration` added. Passive entries are `PartKind::Passive`, so no
   `part.no_3d` (§32.3.2, §32.11.2). M3 now reads "errs only on the gaps".
8. *`spec record`'s mechanism.* `edit.rs` is kept and generalized (§32.2.7).
9. *place --draft.* Its driver is `pcbc_place::draft`, with `LayoutCore` built from the board. M8's keep list is
   measured at M7 (§32.10, §32.14). `place --draft` is cut since (direction §0.9), and M8's keep list is measured at M8.
10. *`Library::load`.* `pcbc_lang::load_library` (§32.3.2). §32.16 row 21 is corrected.
11. *Example passives.* 24 entries at M6 (§32.11.1).
12. *Orient.* A new integer transform; pcbc-sch's is left until M8. `SymbolDef` is named (M1, §32.21; the transform went
    with the reader at M1b).
13. *`parity.sheet`.* The claim is dropped, and the cross-check is stated as new (§32.16 row 27). It was never built:
    the reader it held to KiCad went at M1b.
14. *`every_code_is_emitted`.* Removed; the existing two-way guard is a stage constraint (§32.14).
15. *Missing codes.* `fab.blocked` and the `circuit.*` codes are in the table, with stages (`fab.blocked` went with
    `fab`, direction §0.9).
16. *`verify.methods_disagree` reused.* A type↔code map is in §32.7, and a code of its own, `verify.parity_differs`.
17. *Unmeasurable acceptance.* S0's parity is on the 4 examples. M6's code list is written. M5's KATs give expected
    facts. Tests are split by stage. The init evidence is per arm.
18. *Field counts.* Placed symbols only, and the counts are corrected (§32.3.2, §32.16 row 6).
19. *The init prototype.* Its gaps are stated, and M3 adds hand-built sheets per rule (§32.4, §32.17).

## 33. The physics file, stages S0–M3 as built

Written 2026-11-20 at the end of stage M3, of the code at `d816a52` (the stage starts from `6144dc0`), and revised
after the stage's independent check (§33.8); with the pinned KiCad nightly (10.99.0-6353-g0ef63a79e8), every
cargo and kicad-cli run under `heavy.py`. The gate (G) did not run: it waits for the owner's answer to §32.19 question 1
and runs separately on `285faef`; no design arm and no model-driven board design was started. §32.20, §32.21 and
§32.22 hold S0, M1 with M1b, and M2 in detail; this section gathers what the stages built against §32, gives M3 in
full, and lists what M4 inherits.

### 33.1 What each stage built

| Stage | Built | Detail |
|---|---|---|
| S0 | `pcbc_sch::emit` writes the BOM fields (`MPN`, `LCSC`, `Manufacturer`) and global labels, and the placer's footprints carry the same fields; the six projects emitted (`given/{buck,c3_usb}` and the four examples); the before-fixtures (`tests/fixtures/before-physics/`) | §32.20 |
| M1 | a `.kicad_sch` reader held to kicad-cli 10.0.6, `netlist::read`, `ProjectFile` and `KicadProject` in pcbc-kicad with the board optional | §32.21; the reader went at M1b |
| M1b | the circuit is KiCad's export: the pinned nightly (`PINNED_KICAD`, `ext.unpinned`), `circuit::of_export`, `pcbc_ext::circuit::read` and its content-keyed cache, the testkit on the circuit, the circuit fixtures; the reader and its fixtures deleted after the recorded comparison (497 differences on 18 projects, all in four explained classes) | §32.21, M1b |
| M2 | the physics table and `load_physics` (net statements, GAP, `Netlist`), `load_library`, the 12 corpus passive entries, `assemble`, the record and its compare, `check_project`; check's and lang's twins | §32.22 |
| M3 | `pcbc spec init`, `pcbc spec record`, `pcbc check <project>`; `edit.rs` generalized; `pcbc lang`'s physics table; the CLI's twins of check's tests | §33.2 |

### 33.2 Stage M3, as built

Five code commits (`1fc77cb`, `1a2dc8e`, `b1b1da3`, `19f9d60`, `d816a52`) and this text.
- **`pcbc_lang::edit`, generalized** (§32.2.7): `calls(file, text, name)` gives each top-level call statement of a name
  with its extent (from the name to the closing parenthesis) and line, found by Starlark's parser; `splice` replaces a
  byte range; `put_call` replaces the one call of a name, or appends it after a blank line, and refuses a name called
  twice (`PutError::Twice`, the lines) or a text that does not parse (`PutError::Syntax`). The copper statements of
  draw and rip read the same walk of top-level calls.
- **`pcbc_check::init`** (§32.4): `init(&Circuit, &Library, &Fab) -> Init { text, nets }`. Each net of the record (every
  net but KiCad's lone pins) in name order: `Ground` when `is_ground` (`0`, or `GND` in any case), else `Rail(nominal =
  GAP, tol_pct = GAP)` when a pin on it is `power_in` or `power_out` (the entry's declared `pin_roles` where it declares
  the pin, else the export's type), else `Net(kind = GAP)`; a KiCad-made name gets no statement. Each net's
  `Classified { net, statement, power_pins, unbound }` is the evidence (`unbound`: the BOM parts on it that bind no
  entry, read by their types), returned and never written. The text is a header
  comment, `Board(fab = GAP)` or the named profile's `load` and `Board`, one statement per net, and `record::text`.
- **The CLI** (`pcbc-cli/src/project.rs`): `pcbc spec init <project> [--physics F] [--fab NAME | FILE:SYMBOL]
  [--json]`, `pcbc spec record <project> [--physics F] [--json]` and `pcbc check <project> [--physics F] [--json]`,
  as §32.4, §32.5 and §32.10 now state them. The physics file is `<stem>.physics.star` beside the project file unless
  named; the library is the `components/` beside the physics file; the circuit is `pcbc_ext::circuit::read`'s. `spec
  init` and `spec record` print `pcbc.spec/1`, `check` prints `pcbc.check/2`. `check` takes a board.star file as
  before, by its extension, until M8.
- **`pcbc lang`** gives the physics table beside board.star's (`physics` in `--json`; a section of the text).
- **Codes:** `spec.exists` (E), new, with its emitter. `load.read` and `stage.write` keep their codes and gain the
  physics file (§32.14). `every_emitted_code_is_explained` holds both ways.
- **The library load** (`pcbc_lang`): each land's `LCSC Part` and each directory's listing are read once per load
  (`Shared::lcsc_part`, `Shared::list`), where the JLC-land search read and parsed every land under `components/` once
  per entry. The reads and listings are recorded as before, so no stamp changes. It is what the init budget measured
  (§33.3).
- **Fixtures:** `tests/fixtures/circuit/power_symbols/` (a hand-written sheet with power symbols on +5V and GND and a
  `PWR_FLAG` on +5V, and the pinned nightly's export by `record.py`); `tests/fixtures/ngspice/` (`record.py` and
  `ground.txt`, ngspice-47's answer for ten names).

### 33.3 Measurements

**Init on the corpus** (`init_on_the_corpus`, the recorded exports, the corpus library): §32.4's table, all four rows,
on all 12 arms; the evidence per arm exactly VIN ← U1.VIN (pin 3, power_in by its entry) on the 4 buck global-label
sheets, VBUS ← U2.VIN and 3V3 ← U1.3V3, U2.VOUT on the 4 c3_usb ones, and none on the pcbc arms; spec.gap 8, 7, 13
and 11. Check on init's output errs only on its spec.gap facts on the 8 global-label sheets (8 or 13 each), with
`rail.partial` on each Rail.

**What it costs** (`cargo run --release -p pcbc-cli --example init_timing -- tests/corpus/h2h-2026-11 <14 projects>`,
median of 21, load average 4–7):

| | buck, 6 arms and given | c3_usb, 6 arms and given |
|---|---|---|
| init alone (classification and text) | 0.024–0.038 ms | 0.053–0.087 ms |
| the part library's load (22 entries) | 8.7–11.4 ms | 8.7–11.3 ms |
| the command on a cache hit, in process (walk, circuit, library, init; the write aside) | 9.7–12.8 ms | 10.6–13.9 ms |
| `pcbc spec init --json` on a cache hit as run: wall time of the release binary, the process, output and write included (`m3-fix/timing.py`, median of 11, load average 14–15) | 19.1–20.2 ms | 20.6–21.1 ms |
| the command before the library's reads were kept per load (before `1a2dc8e`) | 36.0–37.2 ms (library 34.9–35.8) | 38.1–38.5 ms (library 35.1–36.0) |

The budget, init ≤ 20 ms per corpus sheet, holds for init, by 200 times. The command's own work on a hit holds it in
process; run as a user runs it, the command takes 19–21 ms here and 20.5–22.5 ms in the independent check's run (load
average about 5), of which process start alone (`pcbc explain spec.gap`) is about 4 ms. Before `1a2dc8e` the
in-process work alone was 36–38 ms: the library load was quadratic in its entries (a sampled profile put it in
`build::listing`, `footprint::lcsc_part` and `read_dir`). A miss adds the export, 0.5–1.1 s (§32.6.4).

**The ngspice answer** (`tests/fixtures/ngspice/record.py`, ngspice-47, `ngspice -b`): a 12 V source over two 1 kΩ
resistors referred to a node of each name solves to v(mid) = 6 V for `0`, `GND`, `gnd`, `Gnd`, `gNd`, and is a singular
matrix for `/GND`, `AGND`, `GND1`, `GNDA`, `00`. The design's recording (`physics-design/merge/spice/`: `GND`, `gnd`
ground; `/GND`, `AGND` not) agrees and is a subset.

**Teeth.** Each rule's test was run against a mutated init or edit (`mutations.txt` in the build's scratch): `/GND`
read as ground fails 2 init tests; entry roles ignored, 3; the export's type overruling a declared role, 2; a splice
one byte too long, `edit_replaces_only_the_named_call` and `record_rewrites_only_its_statement`.

### 33.4 Acceptance of M3 (§32.18)

| Criterion | Result |
|---|---|
| §32.17's M3 tests | all written and passing: pcbc-lang 1 (`edit_replaces_only_the_named_call`), pcbc-check 8 (`tests/init.rs`), pcbc-cli 10 and one slow (`tests/project.rs`); with the check's fixes (§33.8), pcbc-check 10 and pcbc-cli 13, as §32.17 now lists them |
| §32.4's init table on the 12 sheets, evidence per arm | reproduced, every row and arm (§33.3) |
| On the 8 global-label sheets, check on init's output errs only on its `spec.gap` facts | holds (`init_then_check_errs_only_on_the_gaps`) |
| Record rewrites byte-equal outside the extent | holds (`record_rewrites_only_its_statement`; `edit_replaces_only_the_named_call`; through the CLI, `spec_record_absorbs_the_sheets_change`) |
| Init ≤ 20 ms per corpus sheet | init 0.02–0.09 ms; the command's work on a cache hit, in process, 9.7–13.9 ms; the command as run 19–23 ms wall time (§33.3) |
| A boardless project inits and checks | `given/buck`: init writes 7 statements and the record, check errs only on its 8 gaps, its record equal; fast with the recorded export (`a_boardless_project_inits_and_checks`), slow on the pinned kicad-cli (`…_on_the_pinned_kicad`, which adds KiCad's `sch.kicad_said`) |
| The CLI's twins of check's tests | `check_on_a_project_speaks_as_check_does` (determinism, the fact shape, sources, the stamp, exit 0 on no error); exit 1 on errors in the others |
| Green | in a clean clone, every commit of the stage: `cargo test --workspace` 754 / 0 / 42 (passed, failed, ignored) at `1fc77cb`, `1a2dc8e` and `b1b1da3`, 762 / 0 / 42 at `19f9d60`, 772 / 0 / 43 at `d816a52`, 777 / 0 / 43 with the check's fixes (§33.8); `cargo clippy --workspace --all-targets -- -D warnings` clean at each; `every_emitted_code_is_explained` holds both ways. The slow tiers M3 touches pass on the pinned kicad-cli: pcbc-ext's `circuit` (2, with the new fixture) and pcbc-cli's `project` (1) |

### 33.5 What differs from §32, and why

S0, M1b and M2 differ from §32 as their sections say (§32.20, §32.21, §32.22); each was fixed in §32's text in its
stage. The main ones, gathered:
- **S0:** the placer's footprints carry the BOM fields too; both stages write their footprint libraries; the layout
  learned global labels and KiCad's stacked pins (`sch.stacked_nets`).
- **M1b:** the circuit is KiCad's export (the owner's switch), so the reader went; KiCad 11's nightly is pinned; the
  cache's key is the project file, the sheets and KiCad's identity (launcher and kiface), not its version and not a
  project library; fast mode runs KiCad on a miss; power symbols and `PWR_FLAG` are no init evidence; a part not on board
  is absent; one pin on two nets is `sch.pin_on_two_nets`.
- **M2:** Rail's `tol_pct` takes 0; GAP's fields are those whose value is a number, a word or a fab profile;
  `NetKind::Owed`; a `Net` is a requirement only when it writes a number; `Physics` and `Library` in pcbc-model;
  LCSC compared only where the sheet carries an `LCSC` field; an open pin is on no net.

M3 (each fixed in §32's text in this commit):
- **Rail evidence: a declared role overrules the type** (§32.4). §32 read "by its entry's `pin_roles` or by its type",
  which leaves a pin the datasheet calls an input but the symbol types `power_in` undecided. The voltage derivation
  already takes the declared role first (`Pin::effective_role`); init does the same, and a part out of the BOM is read by
  its types alone.
- **What init classifies and lists is the record's nets** (§32.4 steps 3 and 6): a lone pin's `unconnected-(…)` is an
  open pin, not a net to label, so it is neither stated nor listed.
- **The ground rule's evidence is ngspice's own answer, recorded in the repository** (`tests/fixtures/ngspice/`), for
  ten names where the design measured four.
- **`--fab NAME` that the standard library lacks is a usage error** (exit 2, naming the profiles), as `pcbc std`
  answers an unknown path: no new code for an argument error. `FILE:SYMBOL` is written as given and check loads it;
  one that is no file and name is the same usage error, since SYMBOL is written as code.
- **Two tests run the command, not init** (§32.17): `init_refuses_an_existing_file` (the refusal is the writer's, and
  init itself is pure) and `a_boardless_project_inits_and_checks` (a project needs its export) are in pcbc-cli.
- **`spec record` finds and rewrites the record without evaluating the file** (§32.5): by the parser, so it can rewrite
  a record the binder refuses; it refuses a file that does not parse (`load.syntax`) or a record stated twice
  (`load.eval`). Only what it absorbed is read by evaluating the old file, which says when the old record is not
  known.
- **No new code for a write that fails:** `stage.write`, already the code of a stage's failed write, names the physics
  file too, so M8 keeps it (§32.14's count of removed codes is 85, not 86).
- **Writes leave nothing half written:** init links a finished file into place (never over one), record renames one
  over the file.
- **The JSON shapes are named:** `pcbc.spec/1`, and `pcbc.check/2` for a project, whose `circuit` is §32.8's record
  object with `record` null when the physics file stops first (§32.4, §32.10).
- **`check` keeps taking board.star until M8**, by its extension, since the examples' CLI tests and goldens are M6's;
  `pcbc lang` gives both tables until M8 (§32.10).
- **The library's load was made linear** (`1a2dc8e`): not in §32, but the M3 budget measured it.
- **A hand-written sheet stands for one rule** (`power_symbols`), the stated circuits for the others: the testkit has
  no power or flag symbol, since the export has none, which is the point of that rule's test.

### 33.6 Tests

At `d816a52`, in a clean clone, `cargo test --workspace` gave 772 passed, 0 failed, 43 ignored (the ignored are the
slow tiers); after the check's fixes (§33.8) it gives 777 passed, 0 failed, 43 ignored, by crate:

| Crate | Passed | Ignored |
|---|---|---|
| pcbc-check | 160 | 0 |
| pcbc-cli | 39 | 2 |
| pcbc-compile | 37 | 0 |
| pcbc-ext | 25 | 2 |
| pcbc-geom | 25 | 0 |
| pcbc-judge | 73 | 0 |
| pcbc-kicad | 91 | 0 |
| pcbc-lang | 36 | 0 |
| pcbc-model | 18 | 0 |
| pcbc-physics | 54 | 1 |
| pcbc-place | 56 | 1 |
| pcbc-sch | 31 | 4 |
| pcbc-stage | 16 | 20 |
| pcbc-verify | 116 | 13 |

New at M3: pcbc-lang 1, pcbc-check 10, pcbc-cli 13 and 1 slow. Twins and moves still owed by §32.17: compile's, the
judge's and verify's at M4; `examples.rs` at M6.

### 33.7 Open for M4

- **pcbc's board reader refuses the nightly's boards** (§32.21, M1b, Open): every footprint `kicad.malformed` on KiCad
  11's `(transform …)` pose. Full verify cannot read the refilled board the pinned KiCad saves, and the fast tier's
  recordings stay KiCad 10.0.6's. M4's full-mode acceptance waits on it. Closed at stage N (§35).
- **The edge-v2 cache hit misses 5 ms** (8.1 ms, 21 ms with the walk; §32.6.4): the walk parses each sheet for the
  sub-sheets it names.
- **Ten corpus passive entries carry no rating or tolerance** (§32.22, Open): their ratings will be not checked when M4
  judges ratings on the assembled design.
- **An unbound fitted part's V2 and ratings** are M4's to mark not checked (§32.22, Open).
- **`compile` and `verify` take board.star**; M4 moves them to `<project> [--physics F]` and `check`'s circuit
  object is the one `pcbc.verify/2` carries.
- **`examples_survive_migration` (M6)** compares check JSON across `pcbc.check/1` → `/2`: its list of allowed
  differences gains the schema and `board` → `project`, `physics` and `circuit`.
- **Every check and init loads the whole library** (8.7–11.4 ms on 22 entries); a library of a few hundred entries
  would be the next budget question.
- **`spec record` and a record stated inside a function:** the parser finds no top-level `Netlist()` and appends one;
  the load then says `load.eval` (the record twice). A record belongs in the top file (§32.5), so this is the file's
  fault and is named, not repaired.
- **`examples_survive_migration`'s allowed differences** also gain the summary's `parts` named `entries` (§32.4).

### 33.8 The independent check of M3, and what each finding became

The check (scratch `m3-check/`) re-ran the workspace, the slow tiers and §32.4's table by its own script, and ran the
release pcbc on copies of the 14 projects with the real kicad-cli. It found every acceptance criterion met, one major
issue and ten minor ones. Each was reproduced first; every fix has a test that failed before it and passes after (the
before-run is `m3-fix/before-cli.txt`; the two BOM-guard mutations, `m3-fix/mutations.txt`).

| Finding | What it became |
|---|---|
| **Major:** `check <project>` said the record was `equal` when the physics file stopped after its `Netlist()`, which was never compared (`fail()` after a record missing EN) | Fixed. `record::status` gives `equal`, `changed` or `absent` from check's facts, and None when `record::compared` is false (a file that stops), which `check_project` also asks; the CLI reports what it gives, so `record` is null and the text says "not compared" (`check_compares_no_record_of_a_file_that_stops`; before: `"equal"`). §32.4 states it |
| The 20 ms budget was said to hold for the whole command on a hit | Wrong as worded, corrected. Init alone holds it (0.02–0.09 ms); the in-process command on a hit is 9.7–13.9 ms; run as a user runs it, 20–23 ms (§33.3). The criterion is init's, so it is met; §32.4 and §33.3 say which number is which |
| `--fab FILE:SYMBOL` unvalidated: `x.star:`, `x.star:1.5`, `a b:c d` wrote a file that did not parse or held a number outside the record, exit 0 | Fixed. A SYMBOL that is not a name (an identifier Starlark's parser reads where a value stands, so no keyword) or an empty FILE is the usage error a NAME the library lacks is (exit 2, nothing written; `init_names_a_fab_profile`, five cases; before: exit 0) |
| No test held "a part out of the BOM binds no entry"; DNP undecided | Fixed and decided: a part binds as assemble binds it, so a DNP part's entry roles count (it is still drawn on the rail) and an out-of-BOM part's types alone (`init_reads_a_part_out_of_the_bom_by_its_types`, which fails with the guard removed and with DNP excluded) |
| §32.5 and §33.5 said `spec record` does not evaluate the file | Wrong as worded, corrected: finding and rewriting the record does not; what it absorbed is read by evaluating the old file |
| A BOM part that failed to bind fell back to its types silently | Fixed. `Classified::unbound` names the BOM parts on a net that bind no entry, and the evidence says they were read by type (`init_names_the_parts_it_reads_by_their_types`, on the pcbc arms' VIN, 5V, VBUS and 3V3 read by hand from the exports, and none on the global-label arms) |
| The pin-role precedence spelled twice, without `effective_role`'s `power_undirected` exception | Not a defect. The exception says an easyeda2kicad `power_in` names no direction; init needs a power pin, not its direction, so such a pin is rail evidence. The precedence (declared role, else the type) is the same; the type init reads is the export's, which `Pin::effective_role` (the entry's symbol) does not hold. §32.4 now says so |
| `summary.parts` (library entries) beside `circuit.parts` (the sheet's parts) in `pcbc.check/2`; the text called entries "part(s)" | Fixed. `pcbc.check/2`'s summary names it `entries` and the text "library entries" (`check_on_a_project_speaks_as_check_does`); `pcbc.check/1` is unchanged |
| `spec record`, like init, wrote the record of a circuit with `sch.*` errors | Fixed for both. A circuit the export gives with an error stops `spec init` and `spec record` with its facts, nothing written: a record of a circuit KiCad's export reads wrongly is no circuit to accept (`a_circuit_with_errors_is_not_recorded`, on `duplicate_reference`; before: written). §33.7's open item on init is closed |
| A write failing partway left its temporary file | Fixed: the temporary is removed whatever failed (`a_write_that_fails_partway_leaves_nothing`, a one-block file-size limit with SIGXFSZ ignored; before: `buck.physics.star.<pid>` left) |
| §33's provenance said "on `6144dc0`" | Corrected: the code at `d816a52`, the stage starting from `6144dc0` |

## 34. pcbc inside KiCad: the physics page and the checks, as designed

Written 2026-11-19 on direction §0.8 and §0.9 at `e1b0cf8`, and on rust-architecture.md at `65816cd` (M1b as built). The
owner's question was *"see how much we can integrate into KiCad, for example can we make a custom page for setting
physical values per net or route and then custom scripts to validate it"*. His decisions of 2026-11-18 frame the answer:
pcbc is a physics validation tool only; the circuit is KiCad's own netlist export; KiCad 11 now, on the nightly
`10.99.0-6353-g0ef63a79e8`, re-pinned at 11.0-rc1 and 11.0; the physics page is a KiCad-style wx window opened by a
plugin; and the owner never types `pcbc`.

Everything below was measured or read on that nightly, at `/Applications/KiCad/KiCad.app`, unless a row says 10.0.6.
KiCad 10.0.6 is no longer installed, and 9.0.6 cannot open these files. A claim marked *unverified* could not be checked
without KiCad's GUI, a download, or a site outside the allowed ones.

Revised the same day after a second review (owner-and-AI, feasibility; §34.B rows 14-33). What changed: pcbc writes
only its own namespace into the owner's project (`pcbc:*` net classes and one delimited block of `.kicad_dru`); the
plugin puts no markers on the board; the rules are re-written after every physics write; CI's route to the pin is
stated; and the width, lock, entrypoint and record-path corrections.

Revised again the same day after a live probe of the API on the nightly, headless under `kicad-cli api-server` (§34.15).
It settled four items of §34.14, answered why an exclusion pushed through the API was not honoured, found an upstream bug
in the net-class calls, and corrected the startup time and what `SetCustomDesignRules` deletes. The GUI items were not
run: KiCad's GUI was not running during the probe or the re-run.

Paths are short:
- `vs/` is `~/pcbc-wt/verify-scratch/`;
- `ki/` is `vs/kicad-integration/` (the 10.0.6 measurements: `live-drc/`, `store/`, `physics-page/`, and the two reviews);
- `v2/` is `vs/kicad-integration-v2/`: `wx/` is `v2/wx-plugin/` (its `src/0ef_*` are KiCad sources at `0ef63a79e8`,
  its `protos/` the API protos at `0ef63a79e8` and 10.0.6), `bi/` is `v2/board-input/`, and `rv/` is `v2/reviser/src/`
  (more KiCad sources at `0ef63a79e8`, fetched for this section);
- `ro/` is `v2/refuter-owner-and-ai/` (its `src/` more KiCad sources at `0ef63a79e8`: board commit, undo, DRC tool, DRC
  task, board, Custom Rules panel), `rf/` is `v2/refuter-feasibility/` (the width re-check and `defpro/`), and `r2/` is
  `v2/reviser2/` (this revision's probes);
- `nc/` is `vs/no-cli/` (jobsets, plugin actions, the upstream route), `wr/` is `vs/width-rules/`, `k11/` is
  `vs/kicad11/`;
- `ap/` is `vs/api-probe/`, the live API probe of §34.15: `ap/probe/` is the first run, `ap/check/` its independent
  re-run;
- `ra` is `docs/rust-architecture.md` at `65816cd`.

### 34.0 The decision

**pcbc stays a separate program, and the owner never types it.** KiCad has no place to host pcbc's checks. On the
nightly and on master `7f673eea`:
- job types are a fixed registry compiled into KiCad (`REGISTER_JOB`); a jobset with type `pcbc_verify` fails with
  `Unsupported job type` (`nc/result.json`, jobsets facts 3, measured);
- kicad-cli subcommands are a fixed list of static objects (`kicad/kicad_cli.cpp:152-246` on master);
- DRC test providers register only at compile time (`DRC_REGISTER_TEST_PROVIDER`, `pcbnew/drc/drc_test_provider.h`),
  and the rule language's functions are a fixed C++ table with no exec, file or script function
  (`pcbexpr_functions.cpp`, master `:1917-1966`);
- `kicad-cli api-server` serves API requests and never loads or runs a plugin action (`kicad_cli_command_api_server.cpp`
  at master has no `plugin`, `InvokeAction` or `RunAction`), and no API message runs a plugin action;
- a plugin action starts only from a GUI editor frame.

Every KiCad-native route (a jobset's Execute Command job, a plugin action) launches an outside program, and that program
is pcbc. So pcbc stays the engine, and KiCad shows its work in three places:
- **KiCad's own DRC** carries the rules that `pcbc compile --write-rules` writes and that agreed with `pcbc verify` on
  the corpus (§34.4). The owner presses KiCad's DRC button; pcbc does not run.
- **A plugin** in the PCB and schematic editors shows the rest: the physics window (§34.3), pcbc's findings listed with
  a jump to each (§34.6), and the rules sync (§34.5).
- **The model, CI and the commit hook call the `pcbc` binary** as commands over files with exit codes (ra §32.0).

**Who runs what** (from `nc/result.json`, with the nightly's facts):

| User | How pcbc's checks run | What they see |
|---|---|---|
| The model | `pcbc spec init`, `spec set\|add\|remove`, `check`, `compile --write-rules` (after every physics write), `verify --fast`, full `verify`; `kicad-cli pcb drc --format json` only on a copy, since on the project it rewrites `.kicad_prl` (measured: `rf/width/runs/*`, `rf/defpro/b`) | JSON records with exit codes (ra §32.8) |
| CI | today: `cargo test` on recorded fixtures only. Full `pcbc verify` needs the pinned nightly, which no CI runner has (§34.11.4) | the test run's exit code |
| Commit hook | `pcbc verify <project> --baseline <rev>`, on the owner's machine with the pin: **the full-verify gate today** | the gate's exit code (ra §25.10) |
| The owner in KiCad | KiCad's DRC button (compiled rules); the plugin's buttons (everything else, through the binary) | KiCad's DRC markers and dialog, with the canary; the physics window, with pcbc's findings and jumps |

**Jobsets are not an entry point.** A jobset's Execute Command job can run pcbc, but `kicad-cli jobset run` returns only
0 or 6, so pcbc's exit code is lost; it takes no per-run arguments, so `--baseline <rev>` needs an environment variable
that KiCad itself expands; each Execute job adds about 1.0 s of fixed wait (1.28 s for a no-op job against 0.25 s for
an empty jobset); its environment has no `KICAD_API_SOCKET`, so it cannot place markers; and a run rewrote the copy's
`.kicad_prl` (all measured on the nightly, `nc/result.json` jobsets facts 7, 11, 12, 16 and 17). The model, CI and the hook
lose by it and the owner gains only a pass/fail icon and a text log.

**What lives where.**

| Lives in KiCad | Stays pcbc's | Why |
|---|---|---|
| The circuit (the schematic) and the board | the physics file: the requirements, their sources, GAP, the fab profile | KiCad has no field that means current, rise, loop inductance or a source (direction §0.9); every KiCad-side store loses or reverts values (§34.2) |
| V2 pad gaps at voltage, voltage clearance, track angles, the fab profile, the antenna keep-out area | — | compiled into `.kicad_dru`; agreed with verify on the corpus (§34.4.2) |
| — | V4 width at current, V3 span, V5 vias, V6 topology, V7 loops, V8 impedance, skew and uncoupled length, V9 Under (body form), V10 grid and fiducials, part proving, the circuit needs, the baseline gate | KiCad's rules either cannot state these or got them wrong on the corpus (§34.4.3) |
| — | writing the physics file | pcbc is its only programmatic writer; the window writes through pcbc (§34.3.4) |
| The owner's own setup: `Default` and his net classes, his patterns and assignments, DRC and ERC exclusions, ERC settings, his rules outside pcbc's block | — | pcbc never edits them in his project. pcbc writes only `pcbc:*` classes, their patterns, one delimited `.kicad_dru` block, and a fab floor where his is laxer, listed (§34.5). The strict policy of ra §25.9.3 is applied in the arbiter's run copy, as now |

**The plugin is Python, on KiCad's python runtime,** with message classes generated from the nightly's own protos and a
small client of its own. kicad-python 0.8.0, the newest on PyPI, is built on 10.0.6's protos and lacks the 11-only calls
(§34.7.2). The plugin runs out of process, links nothing into pcbc, and never saves the owner's project files.

### 34.1 What KiCad 11 (the nightly) allows a plugin

The installed nightly matches its source: the installed `api.v1.schema.json` is identical to the one at `0ef63a79e8`
(a JSON comparison of `Contents/SharedSupport/schemas/api.v1.schema.json` with `wx/src/0ef_api_schemas_api.v1.schema.json` gives equal). Every row below is read from that source (`wx/src/0ef_*`,
`rv/0ef_*`) or measured on the nightly.

| Capability | On the nightly | Evidence |
|---|---|---|
| Add a panel, dialog, Board Setup page or net-class column | no. A plugin declares actions only; the one KiCad-drawn form a plugin defines is the footprint/symbol wizard's parameter list | `wx/src/0ef_api_schemas_api.v1.schema.json` (Plugin = identifier, name, description, runtime, actions); `ki/physics-page/src/m_wizards.proto` |
| Where its actions show | a toolbar button at the right end of the PCB and schematic editors' top toolbars (if `show-button` is true and the action has a PNG icon); Tools > External Plugins in the PCB, schematic, footprint and symbol editors; all hidden unless `api.enable_server` is on and the plugin's environment is ready | `0ef_pcbnew_toolbars_pcb_editor.cpp:390-392,505-523`; `0ef_eeschema_toolbars_sch_editor.cpp:220-224,259-275`; `0ef_common_eda_draw_frame.cpp:1523-1534,1571-1661` |
| What an action process gets | its environment is KiCad's plus `KICAD_API_SOCKET`, `KICAD_API_TOKEN` and `VIRTUAL_ENV`; its working directory is the plugin folder; no document, selection or action identifier | `0ef_common_api_api_plugin_manager.cpp:476-561` |
| Fixed `args` for a python action | they go **before** the script path, so they reach the interpreter, not the script (`pyArgs = action->args`, then the script, `:534-536`); `InvokeAction` passes no extra args (`:716-719`). So an action knows which editor pressed it only by its own file: the plugin uses one entrypoint file per action, `window_pcb.py` and `window_sch.py` included, and no `args` | same file |
| The API token | one per KiCad instance (a fresh UUID per server, returned in every response header), checked on each request, so a window started by an action keeps access while KiCad runs. **It is optional:** only a non-empty token that does not match is refused. Measured headless: an empty token gets `AS_OK`, a wrong one `AS_TOKEN_MISMATCH` ("the provided kicad_token did not match this KiCad instance's token"), the right one `AS_OK`. So it checks the instance and is not access control; a client needs no `KICAD_API_TOKEN`. The GUI's server is the same code (not run) | `0ef_common_api_api_server.cpp:56, :293`; `ap/check/outA/results.json` (`token`) |
| Read the board selection | `GetSelection`, not in pick order (it walks the selection's internal order), with a headless check and no busy check. Headless it answers `AS_UNIMPLEMENTED` "GetSelection is not available in headless mode" (measured) | `0ef_pcbnew_api_api_handler_board.cpp:75, :825-860`; `ap/check/outA/results.json` |
| Read the schematic selection | `GetSelection`, `GetItemsById`, `AddToSelection` in the schematic editor | `0ef_eeschema_api_api_handler_sch.cpp:157-161` |
| The schematic netlist | `GetSchematicNetlist`: `SchematicNet{name, sheets[{path, items: KIID[]}]}`, so a selected item's KIID under its sheet path gives KiCad's own net name. A label carries only its `text`, and a wire no net | `0ef_eeschema_api_api_handler_sch.cpp:183`; `schematic_types.proto:686-698` (per `ro/`) |
| A per-plugin settings folder | `GetPluginSettingsPath` | `0ef_common_api_api_handler_common.cpp:66-67, :501` |
| The live board without touching a file | `SaveDocumentToString` (`CLIPBOARD_IO::SaveBoard`): headless, 14-15 ms for buck. **Its text is not the file's bytes**, even for a board the nightly itself saved: 131,798 bytes against 133,952 and 1,435 lines differ, because it writes `(font …)` on one line and adds `(version)`, `(generator)` and `(generator_version)` inside each of the 19 footprints. With those headers dropped, the two are token-equal (measured) | `0ef_pcbnew_api_api_handler_board.cpp:100-101`, the handler at about `:1487-1494`; `ap/check/outB/results.json`, `outB/token_compare.txt` |
| Whether a document has unsaved edits | `GetDocumentModifiedState` (polled; nothing is pushed to a client) | `0ef_common_api_api_handler_editor.cpp:43` |
| Put a marker on the board | `InjectDrcError` (severity, message, position, item KIIDs) adds the marker to the client's commit; `EndCommit` (or the implicit push when no commit is open) calls `Push(message)` with **no flags**. `BOARD_COMMIT::Push` then records an undo step (`NEWITEM`) unless `SKIP_UNDO`, which clears the redo list, and calls `OnModify` unless `SKIP_SET_DIRTY`. KiCad's own DRC, and the API's DRC task, push their markers with `SKIP_UNDO \| SKIP_SET_DIRTY`; the API offers a client no way to ask for that. A later DRC run deletes those markers (`DeleteMARKERs`) without purging the undo list, which still points at them, and undo reads `eda_item->m_Uuid` from each stored pointer: a use-after-free by source (not run). **So the plugin puts no markers on the board** (§34.6) | `0ef_pcbnew_api_api_handler_pcb.cpp:2151-2195`; `0ef_common_api_api_handler_editor.cpp:88-176`; `ro/src/0ef_pcbnew_board_commit.cpp:433, :802-807, :836-837`; `ro/src/0ef_pcbnew_undo_redo.cpp:147-150, :438-458`; `ro/src/0ef_pcbnew_tools_drc_tool.cpp:212`; `ro/src/0ef_pcbnew_board.cpp:2085-2104` |
| Run KiCad's DRC and read the results | `StartDrcTask`, `GetDrcTaskResult` (each `DrcMarker` with rule name, message, severity and exclusion state). The task first deletes **every** non-exclusion marker on the board (`DeleteMARKERs( true, true )`), as the DRC dialog does. It is refused with `AS_BUSY` while the owner routes, with "another task is already running" while one runs, and fails with "another DRC run is already in progress" while the owner's own DRC runs. Measured headless on buck: `TS_COMPLETED` at the first status poll, 0.04-0.07 s in all. With a `.kicad_dru` the task's 4 track-width markers equal `kicad-cli pcb drc`'s by description and item UUIDs, the rule name in `violating_rule`. The library checks differ under `kicad-cli api-server`: 19 "footprint library … is not enabled" against the CLI's 3 "does not match copy in library", so a comparison with the CLI uses rule-driven types only | `0ef_pcbnew_api_api_handler_pcb.cpp:163-167`; `ro/src/0ef_pcbnew_api_api_handler_pcb_tasks.cpp:233-238, :258, :366, :583-606`; `k11/result.json`; `ap/check/outA/drc*_result.json`, `ap/check/outCLI/compare.json` |
| Zoom to items, highlight nets | `FocusOnItems` and `HighlightNets`, in both editors: no commit, no undo step, no modified flag; both refuse headless and while busy. Headless both answer `AS_UNIMPLEMENTED` "… is not available in headless mode" (measured) | `0ef_pcbnew_api_api_handler_board.cpp:80, :935-990`; `0ef_pcbnew_api_api_handler_pcb.cpp:3077-3125`; `0ef_eeschema_api_api_handler_sch.cpp:164, :190`; `ap/check/outA/results.json` |
| Read and write custom rules | `GetCustomDesignRules` reads the `.kicad_dru` from disk on every call (an edit made while KiCad runs is seen at the next call), parses it with KiCad's own parser and returns `CRS_NONE` (no file), `CRS_VALID`, or `CRS_INVALID` with the parser's message: a `;` line gave "ERROR: Missing '('. in 'File', line 2, offset 1.". It returns rules only: a `#` line outside a rule, `# pcbc begin <sha12>` and `# pcbc end` included, is not in the response, and a rule read from the file has no `comments`. `SetCustomDesignRules` rewrites the whole file as `(version 2)` from structured rules. Measured: every byte outside a rule is lost (`(version 1)`, the owner's comment line, the block's delimiters); each rule's `comments` is written inside the rule body with `# ` before each line, so `# pcbc begin …` becomes `# # pcbc begin …`; reading back strips one `# `; a re-send of the read-back rules gives a byte-equal file; an empty rule list deletes the file. All measured headless | `0ef_pcbnew_api_api_handler_pcb.cpp:1094-1185, :1186-1270`; `ap/probe/headless_out/dru_seeded.txt`, `dru_after_set.txt`; `ap/check/outA/results.json` |
| Push board rules live | `SetBoardDesignRules`. Whenever the request has `constraints`, it sets **all 16** minimums (clearance, groove, connection, track, via annular and size, through drill, microvia size and drill, copper to edge, hole clearance, hole to hole, silk clearance, resolved spokes, text height and thickness). On **every** call it clears the board's DRC severities and exclusions and puts back only the request's. It then calls `onModified()`: one Set of the unchanged response turned `GetDocumentModifiedState` from `DMS_UNMODIFIED` to `DMS_MODIFIED` (measured). Board Setup values are not in the undo list. So a live push must read `GetBoardDesignRules` first and send the whole response back with only its own fields changed. **The round trip is lossless as values** (measured headless, §34.5) | `wx/src/0ef_pcbnew_api_api_handler_pcb.cpp:914-1080`; `ap/check/outA/results.json` |
| An exclusion pushed through the API | **lasts only until the next DRC run.** `SetBoardDesignRules` writes the exclusion list and touches no marker. `StartDrcTask` first calls `RecordDRCExclusions`, which clears the list and rebuilds it from the board's markers flagged excluded. A pushed exclusion has no such marker, so the task drops it: 1 exclusion before, 0 after, `excluded_count` 0. The same exclusion written to `.kicad_pro` (an API `SaveDocument` on a copy) and loaded with the board is honoured (`excluded_count` 1, `RS_EXCLUSION`) and kept after the run, so the exclusion's key was right. The stored exclusion keeps `error_type`, `position`, `items`, `marker_type` and the comment, and drops `violating_rule`, `description` and `severity`. Measured headless; the DRC dialog's path is *unverified* | `ro/src/0ef_pcbnew_api_api_handler_pcb_tasks.cpp:257`; `ro/src/0ef_pcbnew_board.cpp:569-620`; `ap/check/outA/results.json` (`exclusions_after_drc`), `ap/check/outB/`, `ap/check/outC/results.json` |
| Push net classes live | `SetNetClasses` and `SetNetClassAssignments`, each with `MMM_MERGE` (named classes, patterns and nets only; others left alone) or `MMM_REPLACE` (everything not in the request erased). Patterns are keyed by their text: a MERGE of a pattern text the owner already uses re-points his pattern (measured). A net class has a `priority`. **On this pin the four calls refuse the open project** (upstream bug, below) | `0ef_common_api_api_handler_common.cpp:56-59, :181-188, :261-285`; `protos/0ef63a79e8/api/proto/common/commands/project_commands.proto:48-54, :83-87`; `…/types/project_settings.proto:80`; `ap/check/outA/results.json` (`netclass_SW_same_text`) |
| The project check of the net-class calls | `validateProject` compares with `==` where `!=` is meant, so it refuses the project that **is** open. Measured: any `ProjectSpecifier` whose name equals the open project's gets `AS_BAD_REQUEST` "the requested project buck is not open", whatever its path. A spec with another name passes and acts on the open project, even with the open project's path as `GetOpenDocuments` returns it (no trailing `/`, which KiCad's own path presumably has, so the path test misses too). `GetNetClasses`/`SetNetClasses` accept an empty spec; `GetNetClassAssignments`/`SetNetClassAssignments` refuse it ("a project name and path must be specified"). So on this pin a client sends an empty spec for classes and a deliberately non-matching name for assignments, and the bug goes upstream before either is relied on | `wx/src/0ef_common_api_api_handler_common.cpp:116-146`; `ap/check/outA/results.json` (`validateProject`) |
| Push ERC settings | no: `ErcSeveritySetting` exists, but no handler sets it | `protos/0ef63a79e8/api/proto/schematic/schematic_rules.proto:139-145`; the schematic handler's registrations |
| Run without the GUI | `kicad-cli api-server [--socket <path>] [<.kicad_pro, .kicad_pcb or .kicad_sch>]`, one project at a time. Measured: exec to the first `AS_OK` 0.32-0.65 s over six starts, no `AS_NOT_READY` seen; `OpenDocument` of a board 0.04-0.34 s on the corpus and 0.16-1.13 s on buck (the slowest the first open of a fresh copy), of a sheet 0.19-0.23 s; most calls take about 10-11 ms (median `Ping` 10.1-11.2 ms), `GetItems` 0.5-13.7 ms. **Pre-loading the project opens no document:** until `OpenDocument`, `GetOpenDocuments` answers `AS_UNHANDLED` ("no handler available …"). It returns the board's project path with no trailing `/` and the sheet's with one, so a client compares paths with the slash removed. `GetSchematicNetlist` works headless (12 ms). A second project is refused until `CloseAllDocuments`. SIGTERM stops it in about 0.56 s, rc 0, socket removed; it leaves an empty `api.lock` beside the socket, by design (an `flock` that lets the next server remove an orphaned socket). It wrote no project file of its own: only an API `SaveDocument` rewrote `.kicad_pro` | `bi/api/session2.py`, `bi/api/server2.log`; `0ef_common_api_api_server.cpp:127-140`; `ap/probe/headless_out/results.json`; `ap/check/out{A,B,C}/results.json` |
| Run plugin code inside KiCad | no: the SWIG Python bindings are gone (`pcbnew/python` holds only `wizards`) | `nc/result.json`, upstream facts |

**Busy.** `InjectDrcError`, `BeginCommit`, `EndCommit` (its `CMA_DROP` branch included), `StartDrcTask`,
`FocusOnItems`, `HighlightNets` and most writes refuse with `AS_BUSY` while `CanAcceptApiCommands()` is false, that is
during an interactive operation such as routing (`0ef_common_api_api_handler_editor.cpp:50-142, :218-232`).
`GetSelection` and `SaveDocumentToString` have no busy check.

**KiCad shows an action's result only in its status bar:** the exit code and stderr, when the process ends
(`nc/result.json`, plugin-actions fact 13). Everything else comes from the plugin through the API.

### 34.2 Where the physics values live

`<stem>.physics.star` is the single source (ra §32.1). pcbc is its only programmatic writer; the model also edits it as
text, and the physics window writes through pcbc (§34.3.4). Every KiCad-side carrier was measured, on 10.0.6, and
rejected. The rows' causes are the same in the nightly's source where it was read:

| Carrier | Measured (10.0.6, a copy of the h2h buck limits-r1) | On the nightly | Verdict |
|---|---|---|---|
| A `"pcbc"` section in `.kicad_pro` | It survives a save, with arrays in order and keys re-sorted. **But if another writer edits the file while KiCad has the project loaded, KiCad's next real settings save reverts the section to its load-time copy**: `external edit on disk: 3.5 … after KiCad save: pcbc amps = 2.0` (`ki/store/scripts/py_stale2.py`) | the save still starts from the load-time copy: `m_original` set at load (`rv/0ef_common_settings_json_settings.cpp:361`) and used at save (`:627`) | no |
| Net-class keys | unknown keys, and even `description`, are dropped on every write (`ki/store/py_pro.diff`) | not re-measured | no |
| Text variables | flat strings, reverted by the same stale write-back | same cause | no |
| Board groups | members re-sorted by UUID (feed order lost); one group per item; rip-up deletes the group (`ki/store/scripts/py_grp.py`) | not re-measured | no |
| Footprint fields | per part only; overwritten by Update PCB from Schematic. Pads have no user field | not re-measured | no |
| `.kicad_dru` rule names | shown verbatim in KiCad's DRC; a 287-character name with `§` and `°` parsed and printed verbatim (`ki/refuter-feasibility/names/drc.json`, measured on the nightly) | measured | display only: `compile --write-rules` rewrites its block whole (§34.5) |
| Custom properties (new in 11) | — | any pad, track, zone, footprint or shape can carry `(custom_property "k" "v")`, written only when set (`bi/src-kicad`, `kicad_io_utils.cpp:61-68`), served by the API (`board_types.proto` Pad 17, Zone 15, FootprintInstance 19, "Since: 11.0"), and readable in rules as `A.customProperty('k')` (`nc/result.json`, upstream facts). Per item only, so a Path's stations, its GAP and its source have no home, and rip-up deletes them with the copper. Whether they survive the netlist export or the GUI edits them is *unverified* | no |

**The project is locked while any KiCad window has it loaded.** `SETTINGS_MANAGER::LoadProject` returns at once for a
project already loaded, and an active load takes `LOCKFILE( fullPath )` on the `.kicad_pro` and holds it
(`rv/0ef_common_settings_settings_manager.cpp:1020-1040, :1100`). A lock is named `~<name>.<ext>.lck`
(`rv/0ef_common_wildcards_and_files_ext.cpp:122-123`; `rv/0ef_include_lockfile.h:137`). pcbnew locks the
board (`rv/0ef_pcbnew_files.cpp:509, :1103`) and eeschema the sheet (`rv/0ef_eeschema_files-io.cpp:151, :1419`).

**On the nightly the lock is an `flock` held on that file, not the file's existence.** `LOCKFILE` writes the sibling
file and holds an exclusive lock on it while its object lives; "the operating system drops that lock when the owning
process dies", and KiCad reclaims an abandoned lock (`rv/0ef_include_lockfile.h:44-53, :93-101`).
`KIPLATFORM::IO` takes it with `flock(fd, LOCK_EX|LOCK_NB)`, and `OpenForInspect` takes and releases the same lock
(`libs/kiplatform/os/common/io.cpp:387, :410-411` at `0ef63a79e8`, as the feasibility review read it; not re-read here). So after a crash the file stays and the
lock does not. pcbc probes each lock as `LOCKFILE::Inspect` does: open `~<file>.lck` if it exists, `try_lock()`
non-blocking (std `File::try_lock`, in the installed rustc 1.96.1), and unlock at once. **Held** means open in KiCad;
**free or absent** means not open. The probe holds the lock for microseconds; a KiCad opening the project in that
instant would see it busy (inferred, not run).

Two rules follow:
- **`compile --write-rules` writes `.kicad_pro` only when no lock is held** (§34.5).
- **The model edits a `.kicad_pcb` or `.kicad_sch` only while its lock is free.** A search of 10.0.6's
  `pcb_edit_frame.cpp`, `files.cpp` and `eda_base_frame.cpp` found no file watcher or "changed on disk" reload, so the
  owner's next save would overwrite the edit. That the nightly has none either is *unverified*.

**`.pcbc/` hides itself from git.** When pcbc creates `<project>/.pcbc/`, it writes `.pcbc/.gitignore` containing `*`,
so the live board copy, the circuit cache and the records never show as untracked files, with no edit to the owner's
`.gitignore`. Today nothing ignores them in his repo (`git check-ignore` on
`Hardware/EdgeBoardV2/KiCad/.pcbc/live/x.kicad_pcb` gave rc 1). Measured in a scratch repo: with that file,
`git status --porcelain` is empty and `git check-ignore -v .pcbc/circuit.net` names `.pcbc/.gitignore:1:*`
(`r2/gitignore-probe`). This replaces ra §25.9.7's ".pcbc/ belongs in the project's .gitignore".

### 34.3 The physics window

#### 34.3.1 What it is and how it runs

The window is a wx window that the plugin opens beside KiCad. KiCad lets no plugin add a page inside its own windows
(§34.1), and the owner chose a KiCad-style window over a browser page (direction §0.9).

**It needs wxPython from PyPI.** The nightly bundles no Python and no wxPython: its `Contents/Frameworks` holds
`libwx_osx_cocoau-3.3.3`, `libnng.1.11.0`, `libprotobuf.35.1.0` and `libkiapi.10.99.0`, and no Python (`ls Contents/Frameworks`; `kicad-cli version --format about` gives
wxWidgets 3.3.3).
KiCad builds a python plugin's environment with the configured interpreter
(`0ef_common_api_api_plugin_manager.cpp:882-1150`):
1. `CREATE_ENV`: `<interpreter> -m venv --system-site-packages <env>`, at
   `~/Library/Caches/kicad/10.99/python-environments/<plugin identifier>`;
2. `SETUP_ENV`: `<env>/bin/python -m pip install --upgrade pip`, a network fetch of the newest pip;
3. `INSTALL_REQUIREMENTS`: `pip install --no-input --isolated --only-binary :all: --require-virtualenv
   --exists-action i -r requirements.txt`.

The configured interpreter is `/opt/homebrew/bin/python3` (`~/Library/Preferences/kicad/10.99/kicad_common.json`), the
Homebrew framework build of CPython 3.13.3 for arm64. It has no wx, protobuf or pynng, and `--system-site-packages`
adds only Homebrew's site-packages (`wx/venvtest`, `site.getsitepackages()`). So wxPython comes from `requirements.txt`,
and `--only-binary :all:` means every package needs a wheel for cp313 on macOS arm64. Both wxPython 4.2.5 and 4.3.2 have
one (`wx/pypi/wxPython_4.2.5.json`, `wxPython_4.3.2.json`). 4.2.5 is chosen: it pulls no numpy on Python ≥ 3.12, and
4.3.2 requires numpy (5.5 MB more). The exact list is in §34.7.3.

**It cannot conflict with KiCad's wx 3.3.3.** It runs in its own process with its own wx libraries. KiCad starts a
python action with `wxExecute(wxEXEC_ASYNC)` as `<env>/bin/python <entrypoint>` and sets no `DYLD_*`, `PYTHONHOME` or
`PYTHONPATH` (`strings` on `libkicommon`, the kicad binary, `libkigal` and every `.kiface`; `Info.plist` has no
`LSEnvironment`). On macOS KiCad raises the new process 250 ms after launch with `osascript` telling System Events to
make it frontmost (`0ef_common_api_api_plugin_manager.cpp:568-597`), so an action that owns a window is an expected
use. The venv's python runs as `Python.app` (bundle id `org.python.python`, `wx/venvtest`), a proper GUI app.
*Unverified*: an actual wx window opened this way (no wx is on this machine and no download was allowed), and whether
macOS first asks the owner to let KiCad control System Events.

**One window per project, and it is the action process.** Each action is its own entrypoint file (§34.1: `args` reach
the interpreter, and an action gets no identifier), so the PCB editor's Physics window is `window_pcb.py` and the
schematic editor's is `window_sch.py`, each two lines calling `window.main(editor=…)`. An action process asks
`GetOpenDocuments` for the project, then:
- if `<project>/.pcbc/window.lock` names a live process, it writes its request (the action and the scope) to
  `<project>/.pcbc/window.request` and exits 0; the window polls that file, handles the request and raises itself;
- otherwise it takes the lock and becomes the window.

**Its first line redirects stdout and stderr to a log file.** KiCad starts a python action with its output captured and
no thread draining it until the process ends (`Execute(..., &env, true)`, `0ef_common_api_api_plugin_manager.cpp:549-561`;
the monitor thread starts only `if( !aSaveOutput )` in `0ef_common_api_python_manager.cpp`). A long-lived window that
wrote more than the pipe's buffer (about 64 KB on macOS) could block. The block is inferred from source, not run.

**It holds no physics logic.** It renders what `pcbc spec show --json` returns and writes through `pcbc spec
set|add|remove` (§34.3.4). Every button runs the pcbc binary.

**Finding pcbc and kicad-cli.** A GUI-started KiCad passes no shell `PATH`, and a KiCad started from the Finder gets
launchd's environment, so `$PCBC_BIN` set in a shell is unlikely to reach it (inferred, not run). pcbc is installed
nowhere today: `~/.cargo/bin/pcbc` and `/usr/local/bin/pcbc` do not exist, and the binary is only at
`~/pcbc-wt/rust/target/release/pcbc`. So the owner's steps start by installing it (§34.7.4, step 0), and the window
looks at the path saved in `pcbc.json` under `GetPluginSettingsPath`, then `$PCBC_BIN`, then `~/.cargo/bin/pcbc`, then
`/usr/local/bin/pcbc`. When none exists it says which it tried and shows **Locate pcbc**, which saves the chosen path in
that file. pcbc finds kicad-cli at
`PCBC_KICAD_CLI`, else on `PATH` (`crates/pcbc-ext/src/lib.rs:208-217`), and every command that reads the circuit needs
it (ra §32.10). So the window sets `PCBC_KICAD_CLI=/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli`, and uses
`GetKiCadBinaryPath` (`0ef_common_api_api_handler_common.cpp:52`) only to warn when the running GUI is another build.

The rejected forms:

| Form | Why not |
|---|---|
| A page inside KiCad | impossible (§34.1) |
| A localhost page served by `pcbc page` | it works with no downloads (a 40-line std-only server served a form and saved a POST: `ki/physics-page/stdserve/`), but the owner chose the KiCad-style window, and it puts a server and HTML into a validation tool |
| A Rust exec plugin with egui or iced | no such crate is in `~/.cargo/registry`; a large download, licences *unverified*; and it puts code generated from the GPL protos into a binary built with pcbc's crates (§34.7.2) |
| The SWIG ActionPlugin | gone on master and the nightly; it ran in KiCad's GPL process |
| KiCad's own dialogs | they cannot hold sources, GAP or station order (§34.2) |

#### 34.3.2 Scope: what a selection opens

The **Physics window** action reads `GetSelection` in the editor it was pressed in, known by which of its two
entrypoint files ran (§34.3.1).

In the PCB editor:
- tracks, arcs, vias, zones and pads carry `Net{code, name}`, which gives the nets;
- a pad carries its number and its footprint's KIID; `GetItemsById` on that KIID gives the footprint's reference, so the
  pad is `REF` plus a pad number;
- a footprint gives its reference and the nets of its pads.

In the schematic editor, `GetSelection` gives symbols, pins, labels and wires. A symbol gives its reference. A pin,
label or wire is **not** named by its text: a local or hierarchical label in a sub-sheet is `/<sheet>/<text>`, another
driver can outrank a label, and a wire carries no name (§34.1). So the window calls `GetSchematicNetlist` and looks up
each selected KIID under its sheet path, which gives KiCad's own net name. It then checks that name against the circuit
of the saved export (§34.8); a name absent from it shows **"unsaved schematic change"**, never a guess. Which item
kinds schematic `GetSelection` returns, and with what fields, is *unverified* at runtime (P2 item 2).

The window sends `{nets, pads: [[REF, number]], parts: [REF]}` to pcbc unchanged. pcbc picks the spelling: `REF.NAME`
when the pin name is unique on the symbol and no other pin's number (ra §32.2.4), else `REF.NUMBER`.

**What a board selection can hold.** In 10.0.6's selection tool a box or lasso uses pads only "If we selected nothing
but pads", and a pad cannot be selected while its footprint is (`ki/refuter-owner-ai/src/10.0.6_pcbnew_tools_pcb_selection_tool.cpp:1537-1555,
:3943-3949`; the nightly's tool was not re-read). So the pads of a Path come by shift-click or by **Pick in order**, and
the window's scope line says so.

| Selection | The window shows | It can add |
|---|---|---|
| copper of one or more nets, or their labels | each net's statement (`Ground`, `Rail` or `Net`) and every requirement naming the net: Paths on it, Pairs with it, Loops through its pads, Under and KeepAway listing it | a missing net statement |
| two or more pads of one net | the Paths whose stations include them | a `Path(net, stations…)`, in the order the owner sets |
| copper of two nets that KiCad reads as a pair (`dp_member`, ra §32.9) | their `Pair` | a `Pair(p, n)` |
| one footprint or symbol | its `Under`, `Thermal` and `KeepAway`, its pads' nets, and its ratings verdicts (read-only: those live in part.star) | an `Under(REF)` |
| nothing | every statement, grouped by kind | any statement |

**Station order.** A Path's stations are in feed order, and `GetSelection` is not in pick order (§34.1). So the window
lists the selected pads sorted by reference and pad number, with up and down buttons, and **Pick in order** polls
`GetSelection` every 300 ms and appends each new pad. `GetSelection` has no busy check, so it answers while the owner
routes; whether polling while he clicks is smooth is *unverified* (P2 item 4).

#### 34.3.3 What a row shows: values, GAP, sources

Rows come from `pcbc spec show <project> --json [--nets …] [--pads …] [--parts …]`, one per net, requirement or board
statement the file calls, as the load records each call (`Physics::statements`: its place, the calls that built it, the
fields it wrote, its evaluated `source=`), matched to what it states by that place; a statement that did not bind is
still a row, its error at its line. A scope keeps the rows whose subject or stated nets name a selected net, whose
stations, loop pads or thermal pad resolve to a selected pad (`REF:NUMBER`), or whose subject names a selected part.
The fields come from the physics statement table, which carries what a form needs: `Field{name, ty, need, doc}`, where `ty` holds the unit and `need` is
`Optional`, `Required` or `Fact{code, severity, when}` (`crates/pcbc-lang/src/table.rs:12-40, :162-180`).

| Column | From |
|---|---|
| statement and subject | its ids, the names the writers take: each requirement id, `Statement(Subject::key)`, e.g. `Path(5V:L1.2>C_OUT1.1)` (`crates/pcbc-model/src/spec.rs:103-121`); a net statement's `Ground(GND)` or `Net(BOOT)`, one per net it states (`Net("BOOT", "EN", kind = GAP)` answers to both); `Board`, `Angles`, `Plane(net/layer)`, `Bridge(a/b)` |
| each field: value, unit, state | `set`; **`GAP`**, shown as GAP with its fact `spec.gap` (E) and an empty input; **owed**, an absent field whose `need` is `Fact` and whose `when` holds (`path.no_temp_rise` E, `loop.no_budget` W, `pair.no_impedance` E); or absent |
| the field's source | its citation by ra §32.2.5: its last own segment of the statement's evaluated `source=` (`from: own`), else the statement's part (`from: statement`), else none; its earlier segments listed as superseded. The statement's part also shows once for the row. A field with a value and no citation shows `spec.no_source` (W), as check reports it |
| where it is stated | `file:line`; a requirement merged from several statements lists each (`Requirement.merges`, `spec.rs:345-356`) |
| editable | per field, by §34.3.4's rule. A read-only field names why: the helper or loaded file (`Requirement.trace`), or the expression |
| verdict | from the last verify record, marked **live** (the window's Verify physics on the unsaved board, `.pcbc/verify/live/`) or **saved** (the model's run, `.pcbc/verify/`). A verdict whose physics hash is not the current one is greyed as stale. Not in E's `spec show`: a verify record does not yet carry the closure it judged, so a verdict's staleness cannot be told; P1, which writes the live records, adds the closure to `pcbc.verify/2` and this column |

`spec show` also returns:
- `closure`: one sha256 over every file the physics file's load and its part library read (the top file, every file it
  loads, pcbc's standard library files, every `part.star` and the symbol and land each names), with the list of those
  files (`pcbc_check::closure`, R); the writers take its sha as `--expect`;
- `editable`: the count of editable fields out of all fields of the rows in scope (`{fields, of}`);
- `kicad_rules`: the physics hash in the project's `.kicad_dru` canary (§34.4.2) and its state (`current`, `stale`,
  `absent` with no file, block or canary, `open` with a block whose end line is gone), so the window shows **"KiCad's rules
  are stale: Sync rules"** when it differs from `closure`, and **"KiCad has no pcbc rules yet"** when the file has no
  pcbc block. After the window's own writes this cannot stay true for long, since each write is followed by a rules
  write (§34.3.4); it catches a model edit made without one, and a block reverted by a Board Setup OK (§34.5);
- `circuit`: the record's state (`equal`, `changed` or `absent`, ra §32.8), so a changed circuit shows **"The circuit
  changed: Accept"**, which runs `pcbc spec record`.

The window shows **"unsaved edits: pcbc reads the saved files"** while the sheet or the board has edits pcbc would see:
- for the sheet, `GetDocumentModifiedState` (the circuit is KiCad's export of the saved sheet, §34.8);
- for the board, not the modified flag, which a Sync's `onModified()` also sets with nothing on the board changed
  (§34.1). The window compares pcbc's `board.lines` of `SaveDocumentToString` with `board.lines` of the saved file
  (ra §25.9.7: every field verify reads, so a marker or a Board Setup value is not a difference). A byte comparison of
  the string with the file cannot replace it: the clipboard writer is not the file writer, and the string differs from a
  board the nightly itself saved on 1,435 lines with nothing changed (§34.1; `ap/check/outB/`).

A field whose value is not a scalar (a Path's `amps` written as `{"REF.PIN": amps}` draws, or a `Points` polygon) is
shown and edited as its Starlark text, and pcbc validates it. The window refreshes when any file in `closure`'s list
changes mtime, polled once a second, and after each of its own writes.

When the project has no physics file, the window offers **Create physics file**, which runs `pcbc spec init` and then
the rules write of §34.3.4, so a canary is in KiCad's DRC from its first run. So the owner never types a pcbc command:
init, record, check, compile and verify are all buttons.

#### 34.3.4 How it writes, and the citation rule

**One source, pcbc the only programmatic writer.** The window never writes a physics file. Three new verbs do, through
`edit.rs` (ra §32.2.7: Starlark's own parser finds a call's extent, and the splice keeps every other byte):

```
pcbc spec show   <project> [--physics F] [--nets N,…] [--pads REF:NUM,…] [--parts REF,…] --json
pcbc spec set    <project> [--physics F] <id> <field>=<value|GAP|-> [--cite TEXT] --expect <closure sha256>
pcbc spec add    <project> [--physics F] <Statement> <positional…> [<field>=<value>…] --source TEXT --expect <closure sha256>
pcbc spec remove <project> [--physics F] <id> --expect <closure sha256>
```

**What is editable.** A field is editable when its statement is a top-level call in the top physics file and its
current value is a literal (a number, a string, `True`, `False`, `None`, `GAP`, or a list, tuple or dict of them; a fab
profile's name, which is how a profile is written) or absent. The `source=` argument may be a literal or an expression: appendix A's files write
it as `_S + "…"`, and 40 of their 43 `source=` values are expressions (ra §32.A, counted). A statement built in a helper
or a loaded file is read-only in the window. **So the model writes an owner project's physics file flat,** one top-level
statement per requirement (question 13); helpers stay legal, and `editable` shows their cost.

**The verbs.**
- **`set`** replaces one keyword argument's value bytes, adds the argument (before `source=`, else before the call's
  closing parenthesis, in the call's own layout: one argument per line where it writes them so), or removes it (`-`).
  The value is Starlark text and must be one literal, as "What is editable" lists them (`edit.not_literal`
  otherwise): a value written stays editable, and no statement can hide inside another's argument. Its citation rule is
  one rule for the window and the model:
  - **with `--cite`**, the field's citation becomes the new text. Where the text that would cite the field once its own
    segments in literal text are cut (an older segment of its standing in a name, `_GATE_V`, else the statement's part)
    is the new text, those segments are cut: so a value set away and back with the citation `spec show` gave it is the
    file's original bytes. Else its last segment is replaced in place where it stands
    in literal text, else `; field: TEXT` is appended at the end of `source=` (inside its last string literal when the
    expression ends in one, else as one more operand `+ "; field: TEXT"`, the expression parenthesised first when it is
    a conditional; a call with no `source=` gains `source = "field: TEXT"`). The last segment for a field wins, so an
    older one no longer counts, and `spec show` lists it as superseded;
  - **without `--cite`**, a changed value **drops** the field's citation: each of its segments is cut from the literal
    text holding it, and where the statement's part would then cite the new value (ra §32.2.5), an empty segment
    `; field:` is written, so it cites nothing. The field then shows `spec.no_source` (W) to the window and to `pcbc
    check`. If a segment to cut sits in a name or a call (a shared `_S`, `_GATE_V`), the verb refuses with
    `edit.not_literal` and asks for `--cite`. A value set to what it holds, as Starlark compares values (`5.0` for `5`),
    keeps its citation, its text written as given. A `source=` the cuts leave empty goes with its argument (in one cut
    with the field's when the field is removed beside it), and a field added in the same write takes its place. A citation never stays
    on a number it did not support;
  - **setting a field to `GAP`, or removing it,** writes the identifier `GAP` (or takes the argument out) and cuts its
    segments the same way, with no empty segment: a GAP or an absent field has no number to cite, so `--cite` with
    either is a usage error;
  - **a `--cite` naming another field's segment** (`x; volts: y`) is `edit.invalid`: it would cite that field.
- **`add`** appends one statement on its own line after the last top-level statement, a blank line before it: its
  nets, pads or part written as string literals, then its fields as Starlark text, each one literal as `set`'s, then
  `source = "TEXT"`. A net, pad or part after a named field is a usage error.
- **`remove`** cuts one statement's extent, with its line when it stands alone on it. A judged requirement removed while its subject stays is
  `baseline.requirement_removed` (W) under `--baseline` (ra §32.8).
- **Every verb writes atomically** (a temporary file, then a rename) and prints the new closure sha256 and the
  statement's `file:line` and ids (none for `remove`).
- **A statement is named by an id `spec show` lists** (§34.3.3): a requirement's, a net statement's (`Net(BOOT)`),
  `Board`; an id no statement answers to is `edit.unknown_id`, listing the ids there are. A top file that does not parse
  is refused with the parser's `load.syntax`: an edit finds its statement by the parser. One call answers to each id it states, so setting `kind` through `Net(BOOT)` on `Net("BOOT", "EN", …)`
  sets both nets' kind, as the row shows.
- **No verb touches `.kicad_dru`.** It keeps one writer, `compile --write-rules` (§34.5). But **every successful
  write is followed by one**: after `spec init`, `set`, `add` or `remove`, the window runs `pcbc compile --write-rules
  --json` and the live net-class push of §34.5 (only the `pcbc:*` classes and patterns; a raised floor waits for the
  owner's Sync). The pcbc skill makes the model do the same after every physics edit. Writing the block is safe while
  KiCad is open (§34.4.1), so KiCad's DRC never runs rules older than the physics file the window or the model left.

Each verb refuses, writes nothing, and reports:

| Code | Severity | When |
|---|---|---|
| `edit.conflict` | E | The closure's sha256 is not `--expect`: the model or the owner changed the top file, a loaded file or a shown part.star since the window read it. The window reloads and shows the changed rows. |
| `edit.not_literal` | E | The statement is not a top-level call in the top file (a function builds it, in the top file or a loaded one), the field's value is an expression or a name (a fab profile's name aside), a citation to drop sits in a name or call, or the value to write is not one literal. The fact names the line and the helper and where the top file calls it, the expression, or the value. |
| `edit.invalid` | E | The file, loaded and checked against the circuit after the splice, has an error it did not have before (`lang.type`, `lang.unknown_keyword`, `load.eval`, `spec.unknown_net`, `spec.pad_net`, `net.unstated` …), apart from what a file owes rather than gets wrong: a GAP's `spec.gap` and an absent field's own fact (`path.no_temp_rise` …), so a field may be set to GAP and a statement added with its owed fields. Or a `--cite` names another field's segment. One fact per new error, naming it. |
| `edit.unknown_id` | E | No statement of the top file answers to the id given; the fact lists the ids `spec show` gives. |

**The window requires `--cite` for any number it writes** (question 6).

This makes `spec set|add|remove` the third writer of the physics file: ra §32.1 states the three, `spec init` (once),
`spec record` (the record's bytes), and `spec set|add|remove` (one statement or one field), all through `edit.rs`.

**The model writes the top physics file through the verbs only, each with `--expect`.** A whole-file text rewrite from
a stale read would drop an owner's window write with no closure check, and verify would report a removed requirement
only as `baseline.requirement_removed` (W) and a changed value not at all. So the pcbc skill allows text edits only to
helpers and loaded files, and only after a fresh read; E tests that a verb with a stale `--expect` refuses after an owner
window write.

### 34.4 Live checks in KiCad's DRC

#### 34.4.1 What KiCad does live

- **Each DRC run deletes all markers and re-reads `.kicad_dru` from disk.** `DIALOG_DRC` calls `deleteAllMarkers( true )`
  and then `InitEngine( …GetDesignRulesPath() )`, under the comment "This is not the time to have stale or buggy rules"
  (`rv/0ef_pcbnew_dialogs_dialog_drc.cpp:476-490`). So rules that compile writes while KiCad is open apply at the owner's
  next DRC run with no reload.
- **A `#` line is a comment, and the last matching rule wins.** Measured on the nightly (`r2/dru-comment/`, a copy of
  buck kicad-r1, one kicad-cli DRC each): a file with `# …` lines and an owner rule `track_width (min 5mm)` on SW gave 4
  `owner probe` violations, so the file parsed; adding a later block `# pcbc begin …` / `track_width (min 0.1mm)` /
  `# pcbc end` gave 0, so the later rule held; a `;` line instead gave "DRC incomplete: could not compile custom design
  rules. Missing '('" and rc 3.
- **The router takes widths from the net class or the rules.** 10.0.6 had no online DRC beyond courtyards while a part
  moves (`ki/live-drc`, `strings | grep`); whether the nightly adds one is *unverified*.
- **A rule area with keep-outs is obeyed by the zone fill.** On the c3 boards the antenna keep-out's markers vanished
  under `--refill-zones`, because the refill carved the fill out (`ki/live-drc/an-A.txt` against `an-A-refill.txt`,
  10.0.6).

#### 34.4.2 The rules compiled from the physics file

The reference is `pcbc verify --fast`, which equals `expected.verify.json` on 12 of 12 corpus boards (`ki/live-drc/vf/`).
The agreement column was measured on 10.0.6 with 60 kicad-cli runs (`ki/live-drc/an-{A,B,C}.txt`, `runs/`), and a sample
re-run on the nightly reproduced the V2 markers (two `pads_of_one_part:GND:VBUS` per c3 board) and the angle counts
1 / 9 / 14 / 0 (`ki/refuter-feasibility/runs/*/drc.json`, `"kicad_version": "10.99.0"`). Stage R re-measures every row
on the pin.

Each rule's name carries its requirement, value and source, because KiCad prints the name verbatim in the marker
(§34.2): `pcbc <what>: <constraint> [<source>]`, `<what>` the requirement (`KeepAway(SW/FB)`), the statements of a
class pair's nets (`EN, Rail(VIN) to GND`), the part pins (`pins of one part on GND and VBUS`) or the fab limit
(`fab h2h_2026_11 edge clearance`), `<constraint>` the keyword with `>=`/`<=` its numbers (`clearance>=0.13mm`), and
`<source>` the rule's source text on one line. Measured at R on the pin (12 corpus copies, 424 markers of pcbc rules):
every marker prints its rule's whole name, the longest 411 characters.

| Check | Rule, from which statement | Severity | Agreement with verify (false alarms / false passes) | On the nightly | Stage |
|---|---|---|---|---|---|
| V2 pad gaps at voltage | `pcbc pins of one part on <a> and <b>` clearance at IPC-2221C A7, from the Rails' voltages and the part's pins (built, `crates/pcbc-verify/src/rules.rs`) | error | 12/12 (0 / 0) | R on the pin, after the R check (§36.7): 12/12, J1's two GND/VBUS pairs on each of the four c3 boards whose J1 verify judges, by `pcbc pins of one part on GND and VBUS` alone, and no other pair; none on buck or on the two c3 pcbc arms (J1 unbound there since M4) | built |
| Voltage clearance | class-pair `clearance` above the fab floor, from `Rail` nominal and tolerance (built) | error | 12/12, but it never binds: every corpus voltage needs at most the 0.127 mm floor | R on the pin, seeded: buck kicad-r1 with VIN at 48 V on a coated board (B5: 0.13 mm) and the owner's class Power at 0.1 mm: no marker of the Rail's rules on the board; a GND track 0.129 mm from a VIN track gives one marker, the rule's, and nothing else changes (58 → 59 findings); under the 12 V file the same seed gives none | built; R seeded |
| V10 angles | `pcbc track angles` assertion from `Angles` (built) | error | 12/12, counts equal (1, 2, 0, 0, 0, 0 / 9, 3, 14, 8, 0, 0) | R on the pin: 12/12, the same counts | built |
| The fab profile | edge, silk, courtyard, holes, pads of two parts, vias (built, `placement_rules`) | error | KiCad's own checks | — | built |
| V9 Under, region form (the antenna keep-out) | a board **rule area** named `pcbc Under <REF>`, keep-out on tracks, vias, pads and copper pour on every layer the region holds on, at the `region=` polygon moved by the part's pose. Counted as checked in KiCad only when compile finds that area with the region's corners at the part's current pose, on KiCad's integer nanometres (compile reads the board, ra §32.10): any other area leaves KiCad passing copper in a band verify fails. Only an Under with `region=`, no `nets=` and no `routes=` is one: a keep-out keeps every net out | KiCad's keep-out | 6/6 (0 / 0) on the saved fills, with both outcomes present (limits-r1 2 markers and pcbc-r2 1, verify's two failures; four passes) | R on the pin: 4/4 where verify judges (limits-r1 2 markers and fail; three passes, no marker); on the two pcbc arms verify leaves it not checked (U1 binds no entry, M4), and KiCad gives pcbc-r2 1 marker and pcbc-r1 none, verify's answers at S0 | R |
| The canary | one `assertion` rule that fires on every run, named for what KiCad does not check (below) | warning | fired on every run | R on the pin: fired once on each of the 12 copies, its name printed whole and equal to compile's, its counts recounted from the record | R |
| Net-class track width | `pcbc:<net>` classes at the no-plane width of the net's heaviest Path (built, `.kicad_pro`) | none: a router default, not a DRC minimum | — | — | built |

**The canary states the blind spot.** compile writes a canary rule that KiCad reports on every run that read the file
(ra §25.9.3, item 1). At R it is renamed:

`pcbc canary: KiCad checks <k> of <n> physics requirements here (<g> are GAP[; Under not drawn: <REF>…]); <n-k>, and part proving, ratings and circuit needs, are judged only by Verify physics [physics <sha12>]`

where `<n>` counts the physics file's requirements and `<k>` those KiCad holds whole: every verdict compile gives the
requirement is of a property KiCad's DRC checks under the written rules (a Net's or Rail's clearance once compile
derived it, held by a class pair's rule or by the block's own rules at the fab's floor (`copper to copper`, `pad to
track`), which no setting of the owner's lowers (§34.5); a KeepAway's
separation; an Under region only when its area is at the pose, above). A Rail is never counted, since its IR-drop
tolerance is not KiCad's. `<g>` counts the GAP fields, the bracketed list names each part whose Under region's area is
missing or off, and `<sha12>` is the first 12 hex digits of the physics closure (`pcbc_check::closure`: sha-256 over
`<name> <sha-256>` lines, in name order, of every file the physics file's load and its part library read, so `spec
show` gives the same). On the corpus: c3_usb's 16 requirements give 8 (its 7 Nets and, drawn, the Under), buck's
10 give 1. Measured on the nightly with the shorter first form: a buck copy printed `warning
assertion_failure Assertion failure (rule 'pcbc: KiCad checks 5 of 31 physics requirements here (3 are GAP); 26 are
judged only by Verify physics [physics sha 1a2b3c]')` (`ki/refuter-owner-ai/sentinel/drc.json`, 2.6 s); the longer form
is *unverified* in print, though a 287-character name printed verbatim (§34.2). So every DRC run says what it did not
judge, and a stale hash tells the window the rules are out of date. Verify's canary detection matches the prefix
`pcbc canary:`.

**When KiCad's dialog can still pass what verify fails, and what says so:**
- before the first compile there is no canary: the window's "Create physics file" writes the rules at once
  (§34.3.3), and on a project whose physics file exists but whose `.kicad_dru` has no block the window says "KiCad has
  no pcbc rules yet";
- a model edit made without the rules write that follows it (§34.3.4): the canary's hash is stale, which the window
  shows; the dialog itself shows only the hash;
- an Under area missing or moved off: named in the canary text;
- anything not compiled (§34.4.3-§34.4.4) and part proving, ratings and circuit needs: named in the canary text.

**The Under area is a board object, so pcbc does not write it.** The region is in the footprint frame
(`crates/pcbc-lang/src/table.rs:721-729`), so its board polygon needs the part's pose, which only the board has:
- `verify --fast` reports `under.area` (W) when no area named `pcbc Under <REF>` exists, or its corners are not the
  region's corners at the part's current pose on KiCad's integer nanometres (any number but that would be a tolerance
  no source gives, and a band of copper KiCad passes and verify fails), or it misses a
  layer, or keeps out less than tracks, vias, pads and copper pour; the fact gives the expected corners in board
  millimetres (full verify too);
- the owner draws the area from those corners, shown in the window; the model draws it only while the board's lock is
  free (§34.2; question 10);
- the area's name survives a save (`ki/store/t_cli/buck.kicad_pcb:3770-3800`, 10.0.6).

#### 34.4.3 Width at current stays pcbc's V4

`wr/measure.json` measured width at current as a KiCad rule on the nightly, with about 1,100 kicad-cli DRC runs at about
0.55 s each, all under `heavy.py`. The best form is one `fromTo()` `track_width` rule per hop at the plane-credited width,
ascending, endpoints written `<REF>-<PAD>` (the bare-reference form matches nothing, `from_to_cache.cpp`):

```
(rule "V4 SW U1-2->L1-1 tw"
  (condition "A.fromTo('U1-2', 'L1-1')")
  (constraint track_width (min 0.781437mm)))
```

**On the corpus** (30 Paths with amps: buck 18, c3_usb 12; verify fails 4), each form run 8 times per board:

| Form | True fail | True pass | False alarm, every run | False alarm, some runs | False pass | Agreement in every run (`measure.json`) |
|---|---|---|---|---|---|---|
| `fromTo` `track_width`, plane width (the best) | 4 | 22 | 1 | 3 (4 in the re-check) | 0 | 26/30 (at most 25/30 in the re-check) |
| per-layer, from the saved fills (an oracle compile cannot write) | 4 | 23 | 1 | 2 | 0 | 27/30 |
| no-plane width | 4 | 15 | 10 | 1 | 0 | 19/30 |
| `fromTo` `connection_width` | 2 | 16 | 9 | 1 | 2, changing by run | 18/30 |
| net-scoped `connection_width` | 4 | 14 | 12 | 0 | 0 | 18/30 |

The flaky verdicts have one cause. `fromTo()` matches one chain of touching items from pad to pad, not the hop's copper.
When copper overlaps, several chains exist, and `uniquePathBetweenNodes` keeps the second its breadth-first search
finds. A probe rule showed the matched set changing between identical runs on 31 of 48 corpus hops
(`wr/w1/runs/probe-repeat.json`).

**The flaky set depends on the rest of the file.** `measure.json`'s runs used a file holding `track_width` and
`connection_width` rules together. The review re-ran 29 DRCs with exactly the printed form (`track_width` only,
`rf/width/fr.py`): buck kicad-r1's 5V hop `C_OUT1-1->J_OUT-1` failed on the 0.2 mm track in 1 of 8 runs (and 1 of 3 in
an earlier batch), where `measure.json` has 0 of 8; `measure.json`'s own file, re-run 8 times, gave 0 of 8
(`rf/width/runs/kicad-r1`, `w1P-kicad-r1`, `summary.json`). The other sampled hops matched. So the best form agrees in
every run on at most 25 of 30 Paths, and "stable agreement" is not a figure of merit for it.

**On seeded faults** (11 mutated boards, 13 Paths, `wr/w1/mut-runs/mutants.json`), the best form gave 4 true fails (one
for the wrong reason), 1 true pass, 2 false alarms and **6 false passes**:
- a narrowed leg that KiCad's chain skips because neighbouring copper overlaps (m02, m11);
- the current through a single via (m06): KiCad has no barrel-current constraint;
- **a zone anywhere in series on a hop** (m07): `fromTo()` finds no path, so the rule is inert for the whole hop, and a
  zone neck is invisible to `track_width` in any case. `FROM_TO_CACHE::cacheFromToPaths` looks for the to-pad with
  `GetConnectedItems( path.from, EXCLUDE_ZONES )`, so a pad reached only through a zone is never found, no path is
  cached, and `IsOnFromToPath` is false for every item (`wr/w1/src/0ef63a79e8/from_to_cache.cpp:153, :199`). Measured
  by the review: on buck pcbc-r2, one 0.781 mm SW leg cut for 1 mm and bridged by a 0.96 x 1.3 mm SW zone, with the
  0.781 mm tracks on both sides kept, verify fails SW (0.781 against 1.089579) and KiCad passed it 0 of 4 runs, while the
  unmutated board failed 3 of 3 (`rf/width/runs/b1-zone-in-series`); the earlier adversarial a3 (a kicad-r1 0.5 mm leg
  bridged by a zone) passed 0 of 8 and was never reported (`wr/adv1/runs/PT/buck/a3-zone-in-series/`);
- a lost plane (m08, two Paths): a fixed width cannot follow plane credit.

It also false-alarms a neck that verify allows (m05).

**Two more false-pass classes need no mutation:**
- a hop that verify judges with no plane on a corpus board as saved: buck kicad-r2's SW legs widened to 0.8 mm fail
  verify (0.8 against 1.089579; no plane, and 2 barrels carry 1.353 A of 2 A) and KiCad passed them 0 of 8
  (`wr/adv1/runs/PT/buck/a2-noplane-0p8`, unreported by the first pass);
- copper on an inner layer: verify uses IPC-2221's internal constant (`crates/pcbc-verify/src/width.rs:50-95`,
  `outer=false`), so 2 A at 10 °C on 35 µm needs 2.032863 mm inner against 0.781437 outer (by hand), and a rule with no
  layer passes any inner leg between the two. The corpus is all 2-layer, so this was never exercised.

**On 10.0.x every `fromTo()` rule is inert in kicad-cli.** The from-to cache is rebuilt only by the length and diff-pair
providers, which run after track width; issue #25881's fix (`50cc27c093`) is in the nightly and on no 10.0 branch
(`wr/measure.json`, `kicad10`, from source).

So **V4 is not compiled.** ra §25.9.3's "No width" stands, and direction §0.9's statement that KiCad's DRC with the
written rules passes the h2h buck's 0.5 mm SW neck still holds. A warning-severity routing hint in the best form is an
owner question (question 3; default no). Its residual errors, first: any hop routed through a pour; a hop with no plane
under it on the saved board; inner-layer copper; a skipped narrowed leg; a single via; a lost plane; and flaky alarms.
If it were compiled, V4 would still count among the canary's unchecked requirements, compile would round each width up
to the nanometre, write an `A.Layer` condition with the inner-layer width for inner copper (the stackup gives that
without reading fills), and every disagreement would be KiCad's.

#### 34.4.4 The other rules not compiled

| Check | Best KiCad rule tried | Result on the corpus | Why it stays pcbc's |
|---|---|---|---|
| V3 span | `length (max 6mm)` on SW | 2/6; 4 false alarms. KiCad measures routed length (7.2492 mm on buck SW, `nc/upstream/buck-k1/drc-length-net.json`), not the pad-centre span | no provider measures a farthest-pair span |
| V5 vias | `via_count (max 0)` per current net | buck 16/18; 2 false alarms | no "at least N barrels in parallel" |
| V8 uncoupled | `diff_pair_uncoupled (max)` with the pair's gap rule | 6/6, but **all six fail in both tools against 2 mm, so a false pass was never tested**. KiCad measures less than verify: 10.6-12.4 mm with a max gap, 6.1-10.3 mm with a min-only gap, against verify's 13.3-21.6 mm (`ki/live-drc/vf/c3_usb-*.json`) | not compiled (question 5) |
| V8 skew | `skew (max 0.5mm)` | 2/6; 2 false alarms and 2 false passes | KiCad compares whole-net lengths with stubs |
| V8 impedance | none derivable (`impedance.no_layer`, `pair.no_gap`) | an illustrative window fired 6/6 on necks | DRC never measures impedance |
| V9 Under, body form (buck) | a named area at the body + `disallow track via` | 5/6; 1 false alarm (KiCad tests the copper outline, verify the centre line less the part's own pads) | question 4 |
| V6 topology, V7 loops | none | KiCad reports 0 unconnected on all 12 while verify fails 23 topology and 2 loop verdicts | no order, tee, stub or inductance rule |
| V10 grid, fiducials | none | every failure missed | no modulo, no counting |
| Mask dam (`part.mask_bridge`) | `solder_mask_bridge` | 6 false passes (0.099976 < 0.1 shows nothing) | part proving |

These rows were measured on 10.0.6 (`ki/live-drc/`); the uncoupled lengths 11.8154 / 11.7412 / 11.1783 mm were reproduced on the
nightly (`ki/refuter-feasibility/runs/*/drc.json`). The nightly's new rule features are candidates, each compiled only at 12 of 12
agreement and no false pass on seeded faults, measured at stage R2: net chains with `inNetChain`,
`NET_CHAIN_STUB_LENGTH` (perhaps part of V6's stub rule), and the `return_path` constraint, which flags a net chain's
copper not covered by zones on one named layer (`drc_test_provider_matched_length.cpp:843-1008` on master; a geometric
coverage test, not a return-current model).

### 34.5 How the rules reach KiCad

**pcbc writes only its own namespace into the owner's project.** ra §25.9.3's owned keys are each "replaced whole".
That is right for the arbiter's run copy (ra §25.9.2), where it already applies and where drift (ra §25.9.4) already reports
the project's differences. It is wrong for the owner's real project: on a copy of `MaD_Edge.kicad_pro` it would delete his
`Power` class (0.5 mm track, 1.2/0.6 mm via) and its 23 patterns, set his `Default` (the router's default width and
via, 0.25 mm here and 0.2 mm on Edge v2) to the fab floor, empty his DRC and ERC exclusions, and replace his 58
severities (`ro/owner_projects_netsettings.txt`; DS2_Addon has 25 patterns). Board Setup values are not in the undo list,
so none of it could be undone. The live route is no safer: `SetBoardDesignRules` sets all 16 minimums and clears every
severity and exclusion on each call (§34.1). So, in the owner's project:

| What | compile and Sync write | Never |
|---|---|---|
| `.kicad_dru` | one delimited block, last in the file: `# pcbc begin <sha12>` … `# pcbc end`, holding the canary and the Project variant's rules (ra §25.9.3), the fab's copper floor among them, each followed by what keeps it from lowering his project's numbers (below) | any byte outside the block |
| `net_settings.classes` | `pcbc:<net>` classes, added or replaced | `Default`, any other class |
| `net_settings.netclass_patterns` | one exact pattern per `pcbc:<net>` | any other pattern; `netclass_assignments` |
| `board.design_settings.rules.min_*` | only a minimum laxer than the fab profile's, raised to it | a minimum compile does not own (`min_connection`, `min_groove_width`, the microvia minimums, `min_resolved_spokes`, `max_error`) |
| `board.design_settings.rule_severities` | only a check the owner set laxer than ra §25.9.3 (ignore where pcbc wants warning or error, warning where it wants error), raised | any other severity; `drc_exclusions` |
| `erc.*` | nothing | all of it |

Every write compile makes to the project is listed in its JSON as `project_writes: [{key, old, new}]`, a key a JSON
pointer and an array element named in brackets (`/net_settings/classes[pcbc:SW]`,
`/net_settings/netclass_patterns[^SW$]`, `/board/design_settings/rules/min_clearance`). A key the project does not write
holds the pin's own default (`tests/fixtures/kicad-default.kicad_pro`, compiled in), so a severity or minimum it leaves
out is laxer when the pin's default is; a `pcbc:*` class or pattern no longer compiled is removed, listed with
`new` null; `limits.md` goes to `.pcbc/compile/`, since the owner's directory holds only what he asked for. The arbiter's run
copy still takes ra §25.9.3 whole, so verify's verdicts do not change. Drift changes to match: `arbiter.setting_differs`
compares only what compile writes into a project (the `pcbc:*` classes and patterns, and each owned floor and severity
that is laxer in the project), and `arbiter.rules_differ` compares only the block; the owner's rules outside the block
are listed in the record under `rules_outside` by name, with no fact. Project exclusions stay `arbiter.exclusion` (W),
since the violation each hid comes back as its own fact.

**How a `pcbc:<net>` class composes with an owner class on the same net** (measured headless, `ap/check/outA/results.json`
`netclass_SWstar`, `netclass_SW_same_text`; buck's owner class `Switch`, priority 1, track 0.8 mm, pattern `SW`; a test
class `pcbc:test`, track 1.5 mm, clearance unset):
- When two patterns match a net, KiCad gives it an implicit class, "Effective for net: SW", built field by field from
  its constituents in priority order, the **lower** number winning. With pattern `SW*` at priority 100 the constituents
  were `[Switch, pcbc:test]` and the track 0.8 mm; at priority -1, `[pcbc:test, Switch]` and 1.5 mm. A field
  `pcbc:test` leaves unset comes from the next constituent (clearance 0.15 mm from `Switch`).
- A pattern with the same text as the owner's (`SW`) under `MMM_MERGE` **re-points his pattern**: `SW → Switch` was
  gone until restored. Patterns are keyed by their text.

So compile writes every `pcbc:*` class at one below the least of 0 and every owner class's priority (`Default`'s
aside), so -1 when the owner uses 0 (buck's `Power`), and gives each `pcbc:<net>` the pattern `^<net>$`, its regular
expression metacharacters escaped, wrapped in a group until no owner pattern is that text. A `pcbc:*` class states
its name, priority and track width (and the three fields KiCad always writes, at its defaults), no other rule field,
so every other field comes from the owner's class. Measured at R on the pin (`kicad-cli pcb drc` on buck kicad-r1
copies; `physics-build/r/nc/`): `^SW$` matches SW and `^S$` and `^S` match nothing (KiCad anchors a class pattern),
so the owner's `SW` stays his and points at his `Switch`; a `pcbc:SW` at priority -1 with a 1 mm clearance holds SW to
it (28 markers naming `netclass 'pcbc:SW'`), and at priority 100 `Switch`'s 0.15 mm governs (none); a `pcbc:SW` with
no clearance leaves `Switch`'s. KiCad's DRC takes no class's track width (a 5 mm `pcbc:SW` width gave no marker): the
width is the router's, whose GUI behaviour is P1's.

A restore through `MMM_REPLACE` with the saved originals gave value-equal classes and assignments and left `.kicad_pro`
unwritten, but the net then reported an implicit class `[Switch, Default]` where it had reported `Switch` itself, with
the same values. So any check of a net's class compares its effective values, not the class name
`GetNetClassForNets` reports.

**The `.kicad_dru` block.**
- compile keeps every byte outside the block. With no file, it writes `(version 1)` and the block. Every file is read
  alike: its rules outside the block are the owner's. None of the owner's projects has a `.kicad_dru` (below); 11 of
  the 12 corpus files are an older pcbc's whole-file output (`# Generated by pcbc. Do not hand-edit.`, a
  `pcbc_canary` length rule), which the h2h arms took as their own, so they stay as the arms' rules: their old
  `pcbc_canary` keeps firing under its own name, and verify's detection matches only `pcbc canary:`, the block's.
- A begin line with no end line after it leaves the block's extent unknown, and so where the owner's text resumes:
  compile writes no `.kicad_dru` then and reports `rules.block_open` (E), since a block taken to the file's end would
  delete every rule of his after the begin line.
- The block goes last, so KiCad's last-match rule keeps pcbc's constraints where an owner rule matches the same items,
  and `#` lines are comments to the rules parser (both measured, §34.4.1).
- The begin line's `<sha12>` is the first 12 hex digits of the sha-256 of the text between the two lines, and compile
  keeps the sha of the block it last wrote in `.pcbc/rules.last`. A block whose text is not its own sha's, or whose
  sha is not the last write's, was changed outside pcbc: a hand edit, or a Board Setup OK that wrote back older text.
  With no record of the last write (a fresh clone: `.pcbc/` is not committed) a block whose text is its own sha's is
  taken as compile's. KiCad's Custom Rules panel reads the file when the dialog opens and, if the owner edited the
  rules text, writes that text back whole on OK (`ro/src/0ef_pcbnew_dialogs_panel_setup_rules.cpp:1077-1146`), which
  reverts a block compile wrote while the dialog was open. compile then rewrites the block and reports
  `rules.block_changed` (W), never silently. A rule the owner adds outside the block in that dialog survives every later
  compile.
- None of the owner's projects has a `.kicad_dru` today (`find ~/Documents/MaD/Hardware`, per `ro/`).

**`.kicad_pro` is written only when no KiCad window has the project loaded.** compile probes the locks of
`~<stem>.kicad_pro.lck`, then `~<stem>.kicad_pcb.lck` and `~<stem>.kicad_sch.lck` (§34.2). When one is held and a write
is due, compile skips `.kicad_pro` and reports `project.open_in_kicad` (W), naming the lock and the writes it did not
make, since the owner's next settings save would revert them. A lock file left by a crash holds no lock, so it changes
nothing. The `.kicad_dru` is written either way: KiCad reads it again at each DRC run (§34.4.1).

**A compiled rule lowers nothing the owner's project holds.** KiCad holds two items to the last rule of the
constraint whose condition matches them; where none matches, to the larger of their classes' clearances and the board
minimum (`DRC_ENGINE::loadImplicitRules` on the pin). A custom rule that matches replaces all three, lower or higher.
Measured on the pin: on buck kicad-r1, whose `Power` class asks 0.15 mm, a GND track 0.14 mm from a VIN track passed
under a block rule of 0.13 mm (`physics-build/r/rail/override.json`); an owner rule holding VIN at 0.6 mm flagged 33
gaps, and 18 under the first R block, its fab pad-to-track rule (0.127 mm) taking the 15 pad gaps
(`physics-build/r-check/ownerrule/`); a rule of 0.01 mm on VIN removed the 29 VIN markers a 0.6 mm board minimum gave
(`physics-build/r-fix/sym/floor.py`). So the block's rules are written for his project (`pcbc_verify::rules::for_owner`):
- the fab's copper floor is a rule of the block's own (`pcbc fab <fab> copper to copper`, beside `pad to track`), since
  in his project neither the board minimum nor the classes are pcbc's and a rule of his replaces both; the run copy
  states both, so it has none;
- each rule with a minimum is followed, on the items it matches, by one rule for each number his project holds those
  items to that asks more, ascending, so that the last matching rule is the larger of the physics and his number:
  his board minimum where he set it above the fab's floor, on every item; each of his classes on the nets it governs
  (a net takes every class its patterns and assignments give it, `hasNetclass`, and of those the one of least
  priority that states a clearance governs it, KiCad's `makeEffectiveNetclass`: `A.hasNetclass('C') &&
  !A.hasNetclass('B')` for each class B of less priority); a class's differential pair gap, where it is under its
  clearance, on its coupled pairs (`AB.isCoupledDiffPair()`, KiCad's override); each of these only where no rule of
  his of the constraint matches; and each rule of his of the constraint that asks more and is an error, on the items
  it matches, where no later rule of his of the constraint matches;
- KiCad matches a rule on two items either way round (measured: `A.NetName == 'VIN' && B.NetName == 'GND'` and its
  swap flag the same 21 pairs, `physics-build/r-fix/sym/run.py`), so his condition joined to the block's is stated
  both ways, `A.`/`B.` swapped outside quoted literals; a length of his is read in KiCad's units, mm, mil and in (a
  bare number, `um`, `nm` and `cm` each fail the file, measured);
- a rule of his on one layer stands in no "where no later rule matches" term, since a layer clause is no expression:
  the rule restated before it then holds there too (never lower than his; perhaps above). A rule of his at warning
  or ignore is not restated (KiCad takes one rule per pair, and the physics' error comes first); it still governs his
  classes where it matches. The 0 mm rule for a part's own pads, which only relaxes, is not written into his project.

So his relaxations still govern wherever the physics asks no more: c3_usb limits-r1's own `pads_of_one_footprint`
(0.1 mm) keeps J1's CC2/VBUS pads off his class Power's 0.2 mm, and the block flags only the GND/VBUS pairs the physics
fails. Measured (`kat_a_compiled_rule_lowers_nothing_of_the_owners`, slow tier, and `physics-build/r-fix/drc12/`): each
of his rule, class, two classes on one net and board minimum is first shown replaced by the floor rule as written, then
held under the rule as his project takes it; on the 12 corpus copies, with every class of each arm raised 0.1 mm so his
own DRC flags 811 gaps, none of the 811 is lost after compile and the only new markers are J1's GND/VBUS pairs verify
fails; MaD_Edge's copy flags no clearance before or after.

**Sync rules** is a PCB-editor action and a window button. It runs `pcbc compile --write-rules --json`, then:
1. **`GetCustomDesignRules`**: KiCad parses the file just written with its own parser and answers `CRS_VALID`, or
   `CRS_INVALID` with the parser's message (§34.1; measured under `kicad-cli api-server`, so P1 tests it headless). The
   window shows a parse failure at once. The response carries no `#` line, so the block's `# pcbc begin <sha12>` check
   reads the file's text, not the response.
2. **When compile reported `project.open_in_kicad`**, the window lists what a live push would change, from
   `project_writes`, and says that Board Setup changes cannot be undone with Ctrl+Z; the owner presses **Apply**. Then:
   - `SetNetClasses` with `MMM_MERGE`, the `pcbc:*` classes only;
   - `SetNetClassAssignments` with `MMM_MERGE`, the `pcbc:*` patterns only;
   - on this pin both go out with the project check's workaround (§34.1: an empty spec for classes, a non-matching name
     for assignments), and the window shows `AS_BAD_REQUEST` as a refusal, never as success; a re-pin that fixes
     `validateProject` changes only `actions.py`;
   - only when a floor or severity is due: `GetBoardDesignRules`, change only those fields in the response, and send the
     whole of it back with `SetBoardDesignRules`, so his exclusions, severities and other minimums survive the
     unconditional clears. **The response round-trips losslessly as values** (measured headless, `ap/probe/headless_out/`,
     `headless2_out/`, `ap/check/outA/`): `Set(Get)` then `Get` gives the same 78 severities value for value and every
     other field equal; only the order moves, once, when the one entry with no `rule_type` goes first, so P1 compares
     severities as a set. The response is the full effective table: 78 severities where buck's `.kicad_pro` lists 62.
     An exclusion comes back with `error_type`, `position`, `items`, `marker_type` and its comment, and a further
     round trip is exactly equal. His exclusions are safe for a second reason: an exclusion loaded with the board is
     also a marker flagged excluded, and the next DRC run rebuilds the list from those markers (§34.1; measured
     headless, the GUI load *unverified*). The same rebuild drops any exclusion the API adds, so Sync never adds one.

   These change KiCad's in-memory project, and KiCad's next project save writes them, so no outside write is reverted.
   Whether the router takes a changed class width at once is *unverified* (P1).
3. When the project is not open in any editor, the window's button runs the same compile, which writes `.kicad_pro`
   itself. Whether the window process outlives a closed project is *unverified* (P2).

The rules write after each window write (§34.3.4) runs step 1 and step 2's two net-class calls with no prompt, since
they touch only `pcbc:*`; a raised floor or severity always waits for the owner's Apply.

**Sync rules does not call `SetCustomDesignRules`.** It rewrites the whole file as `(version 2)` from structured rules,
keeping only each rule's `comments` (`0ef_pcbnew_api_api_handler_pcb.cpp:1186-1270`). Measured on a seeded file (an owner
rule under an owner comment, then a delimited pcbc block), with a pcbc rule sent whose comments were the delimiters:
the owner's rules survive, re-serialised, but every byte outside a rule is gone, his comment and the old block's
`# pcbc begin`/`# pcbc end` lines included, and the new delimiters land inside the rule as `# # pcbc begin …`
(`ap/probe/headless_out/dru_seeded.txt` against `dru_after_set.txt`, 397 bytes; the re-run's file has the same sha256,
`64cede7c…`). A delimited block cannot survive it, and it would make KiCad a second writer of the file. It adds no
constraint compile cannot write as text.

### 34.6 What stays pcbc's, and how the owner sees it

**Verify physics** (a PCB-editor action and a window button):
1. `GetOpenDocuments` gives the project path (compared with any trailing `/` removed, §34.1).
2. `SaveDocumentToString` returns the live board, touching no file and needing no idle editor. The window writes it
   atomically to `<project>/.pcbc/live/<stem>.kicad_pcb`. **No file of the owner's project is written.**
   `SaveCopyOfDocument` is not used: on 10.0.6 it rewrites the owner's `.kicad_pro` and `.kicad_prl` through
   `SaveProjectLocalSettings` and `SaveProject` (`ki/store/src/10.0.6_pcbnew_files.cpp:1125`;
   `ki/refuter-owner-ai/src/10.0.6_pcbnew_pcbnew_config.cpp:191-192`), and the nightly's `rv/0ef_pcbnew_pcbnew_config.cpp:187` still
   calls `SaveProject()`.
3. It runs `pcbc verify <project> --board .pcbc/live/<stem>.kicad_pcb --fast --record-dir .pcbc/verify/live --json`.
   `--board` takes only the board from that file; the project, the rules and the circuit come from the saved files.
   `--record-dir` (default `.pcbc/verify/`) puts the record, stamped with the board's sha256 and the physics hash, where
   it never overwrites the model's `.pcbc/verify/{fast,full}.json` or `board.lines`, which the model may be using as a
   `--baseline <file>` (ra §25.10).
4. It runs `StartDrcTask` and reads `GetDrcTaskResult`, so KiCad's own violations come back structured, with their rule
   names (§34.1; measured headless: 0.04-0.07 s on buck, the rule-driven markers equal to kicad-cli's). The task deletes every marker on the board first, as KiCad's DRC dialog does; the button says it
   re-runs KiCad's DRC. While the owner routes, or while his own DRC runs, the task is refused (§34.1): the window lists
   pcbc's findings and says **"KiCad DRC not run: finish the route"** (or "…: a DRC is already running").
5. The window lists both sets: each finding's code, measure against limit, source, and a jump. A pcbc finding's jump
   calls `FocusOnItems` on its items (or `HighlightNets` for a net), in the board or the schematic as its place says;
   neither makes an undo step or marks the board modified (§34.1), and both answer `AS_BUSY` while the owner routes,
   which the window shows. A finding with no board place (on the sheet, the physics file or a part) is listed the same
   way.

The window's verdict column says "live board, saved sheet and project". Unsaved schematic and Board Setup edits are not
seen.

**No markers on the board** (question 9). A marker injected through the API is an undo step that clears the owner's
redo list and marks the board modified, and the next DRC run, the one Verify physics starts included, frees it while
the undo list still points at it (§34.1, by source; whether the use-after-free crashes KiCad was not run). So the plugin
makes no commit and injects nothing; findings are listed and jumped to. **Mark on board** returns only when KiCad offers
an API commit flag equal to `SKIP_UNDO | SKIP_SET_DIRTY` for injected markers. pcbc proposes that upstream, upstream
first (a KiCad merge request; *unverified* whether it would be taken), and adopts it at the re-pin that carries it. If it
returns, any marking sequence retries `CMA_DROP` until it is accepted (`EndCommit` is busy-checked, and an open commit
makes `BeginCommit` refuse the client, §34.1), and the window shows a pending commit while one is open.

**Busy.** With no commits, the plugin's only refused calls are `StartDrcTask`, `FocusOnItems`, `HighlightNets` and the
net-class pushes of §34.5; each refusal is shown in the window, and nothing is half-written. Verify physics itself works
while the owner routes, since `SaveDocumentToString` has no busy check.

**Full check** is a window button that runs full `pcbc verify` on the saved project (ra §25.9) with
`--record-dir .pcbc/verify/live`, so it too leaves the model's records alone. The commit gate and CI call the binary;
nothing the model, the gate or CI needs is in the plugin.

`verify --board` and `--record-dir` are new (stage P1).

### 34.7 The plugin

#### 34.7.1 Actions

| Editor | Action | Entrypoint | What it does |
|---|---|---|---|
| PCB | **Verify physics** | `verify.py` | §34.6, steps 1-5, in the window |
| PCB | **Physics window** | `window_pcb.py` | opens or raises the window, scoped to the board selection (§34.3.2) |
| PCB | **Sync rules** | `sync.py` | §34.5 |
| Schematic | **Physics window** | `window_sch.py` | the same, scoped to the schematic selection |

Every action has `show-button: true` and light and dark PNG icons, so it shows on the toolbar (§34.1). Each also shows in
Tools > External Plugins of its editor. Every entrypoint hands its request to the project's window (§34.3.1) and exits.
Any call answered `AS_BUSY` is shown in the window, never dropped.

#### 34.7.2 Runtime: Python, with the nightly's own message classes

**Chosen: KiCad's python runtime, with message classes the plugin generates from the nightly's protos, and no
kicad-python.** The reasons:
- **kicad-python 0.8.0, the newest on PyPI (2026-08-30), carries 10.0.6's protos.** Its `kicad` submodule is
  `caf7377e9cb6` ("Tag stable version 10.0.6.", `wx/pypi/kicad-python.json`, GitLab API). On the wire it can still do
  `GetSelection`, `InjectDrcError`, `GetOpenDocuments`, `SaveDocument` and `SaveCopyOfDocument`, whose messages are
  field-for-field identical between 10.0.6 and `0ef63a79e8`. It has no `StartDrcTask`, `GetDrcTaskResult`,
  `GetTaskStatus`, `FocusOnItems`, `HighlightNets` or `GetSchematicNetlist`, and it decodes the new
  `PostMachiningProperties` wrongly (`wx/proto_compat.txt`: 37 changed messages of 284; the nightly has 620).
- **kicad-python main (0.9.0.dev0, `76b47d25a8`) is pinned to exactly `0ef63a79e8`,** but it is unreleased, and its
  `kipy/proto` is generated at build time (poetry-core, protoletariat 3.3, mypy-protobuf 3.6, setuptools, protoc).
  KiCad installs requirements with `--only-binary :all:`, so that build cannot go through `requirements.txt`. Whether
  pip refuses a git or local-directory requirement under `--only-binary` is *unverified*.
- **The two sets of classes cannot share a process.** Both register the same proto file names in protobuf's default
  descriptor pool (inferred from protobuf's behaviour; not run, as no Python here has protobuf ≥ 5.29.3).
- **Generating them works with the installed protoc.** Homebrew's `libprotoc 29.3` compiled all 27 of the nightly's
  proto files into Python in 0.11 s, 820 KB (`wx/gen/py/`). The generated code requires protobuf ≥ 5.29.3 and < 6
  (`ValidateProtobufRuntimeVersion(PUBLIC, 5, 29, 3)`, `gen/py/board/board_tasks_pb2.py:12-18`; protobuf 5.28.0 raised
  `VersionError`), and uses absolute imports (`from common.types import base_types_pb2`), so the plugin puts the
  generated root on `sys.path`.
- **The client is small.** A `Req0` nng socket dials `KICAD_API_SOCKET`; a request is
  `ApiRequest{header{kicad_token, client_name}, Any.Pack(command)}` and a reply `ApiResponse{status, Any}`
  (`protos/0ef63a79e8/api/proto/common/envelope.proto`). kipy's whole `KiCadClient` (MIT) is about 70 lines on pynng
  and protobuf (`wx/kipy/main_client.py:30-110`); the plugin's is written on that model. The probe's client proved the
  envelope on the nightly: 160 lines, `nng_req0_open` through ctypes on KiCad's own
  `Contents/Frameworks/libnng.1.11.0.dylib`, and dynamic messages from a descriptor set protoc 29.3 made from the 27
  protos plus `google/protobuf/empty.proto` (`Ping` and the setters reply with `Empty`), in a private `DescriptorPool`.
  So no generated-code version check applies, and it ran on protobuf 5.28.0 (`ap/probe/kiclient.py`; the re-run rebuilt
  the set byte-identical, `ap/check/kicad_0ef.rebuilt.desc`). Whether the plugin drops pynng, cffi, pycparser and
  sniffio from §34.7.3 for KiCad's bundled libnng is an owner question; the default stays §34.7.3.
- **pcbc's binary links none of it.** Code generated from the GPL protos lives only in the plugin's process, so ra §32.0's
  rule (GPL tools run only as separate processes) holds for pcbc. Whether the plugin package itself must be GPL is
  question 2.

The generated classes are regenerated from the pinned protos at each re-pin (rc1, then 11.0), and a test checks they
were generated from the pin's commit.

#### 34.7.3 The downloads, for the owner's approval

KiCad's own pip fetches these from PyPI into the plugin's environment when the owner enables the plugin (§34.7.4).
Nothing is installed anywhere else. `requirements.txt` pins exactly:

```
wxPython==4.2.5
protobuf==5.29.6
pynng==0.9.0
cffi==2.1.1
pycparser==3.12
sniffio==1.3.1
```

| Package | Version | File (pypi.org/project/<name>/<version>/) | Size (bytes) | Licence |
|---|---|---|---|---|
| wxPython | 4.2.5 | wxpython-4.2.5-cp313-cp313-macosx_11_0_arm64.whl | 17,775,906 | wxWindows Library Licence (LGPL-2.0-or-later WITH WxWindows-exception-3.1) |
| protobuf | 5.29.6 | protobuf-5.29.6-cp38-abi3-macosx_10_9_universal2.whl | 418,619 | BSD-3-Clause |
| pynng | 0.9.0 | pynng-0.9.0-cp313-cp313-macosx_10_13_universal2.whl | 1,206,090 | MIT |
| cffi | 2.1.1 | cffi-2.1.1-cp313-cp313-macosx_11_0_arm64.whl | 184,764 | MIT-0 |
| pycparser | 3.12 | pycparser-3.12-py3-none-any.whl | 62,600 | BSD-3-Clause |
| sniffio | 1.3.1 | sniffio-1.3.1-py3-none-any.whl | 10,235 | MIT OR Apache-2.0 |
| pip (KiCad's own upgrade step) | 26.3 | pip-26.3-py3-none-any.whl | 1,950,951 | MIT |

**Total: 21,609,165 bytes (about 20.6 MiB).** Sizes, hashes and licences are from PyPI's JSON (`wx/pypi/*.json`); each
version is the newest on 2026-11-19 except protobuf, whose newest 5.x is 5.29.6 (7.36.2 is outside the < 6 range the
generated code needs). The interpreter accepts these wheels' tags (`pip debug --verbose`). Whether pynng's wheel also
bundles Mbed TLS (Apache-2.0) is *unverified*. Which wxWidgets version wxPython 4.2.5 wraps is *unverified*.

Two costs come with it:
- **Any Homebrew Python patch upgrade, or `brew cleanup`, makes KiCad delete the environment and download all of the
  above again.** The venv records the Cellar path (`executable = /opt/homebrew/Cellar/python@3.13/3.13.3/…`,
  `wx/venvtest/pyvenv.cfg`); an upgrade changes the interpreter's realpath, so `IsVenvStale` fires, and a cleanup
  removes the old Cellar, so `IsVenvUsable` fails (`0ef_common_api_python_manager.cpp:385-446`;
  `0ef_common_api_api_plugin_manager.cpp:778-866`). Inferred from source, not run. One is already waiting: `brew info
  python@3.13` gives stable 3.13.18 against the installed 3.13.3, so the next `brew upgrade` triggers it. `brew pin
  python@3.13` avoids the forced re-download (question 14).
- **Python 3.15 is blocked** until pynng ships a cp315 wheel. pynng 0.9.0's macOS wheels are cp38 to cp314 only, and
  1.0.0b1-b4 are pre-releases (`wx/pypi/pynng.json`); wxPython 4.2.5 has no cp315 wheel either. So the interpreter
  stays `/opt/homebrew/bin/python3.13`, which also keeps a minor-version move from happening by itself (question 14).

#### 34.7.4 What the owner clicks

0. Install pcbc once: `cargo install --path crates/pcbc-cli` in the pcbc repo puts the `pcbc` binary at
   `~/.cargo/bin/pcbc`, where the window looks (§34.3.1); the model can run this for him. Or press **Locate pcbc** in
   the window and pick the binary.
1. Put the plugin folder in `~/Documents/KiCad/10.99/plugins/` (user plugins, `0ef_common_paths.cpp:49-57`; the folder
   exists), or install its zip with Plugin and Content Manager > Install from File.
2. Preferences > Preferences… > Plugins: tick **Enable KiCad API**; set **Path to Python interpreter** to
   `/opt/homebrew/bin/python3.13` (it shows "Found Python 3.13.3"); press OK. The API server starts and the plugins
   reload at once, with no restart (`0ef_common_eda_base_frame.cpp:976-985`). The downloads happen here. A failure shows
   as "Could not create plugin environment" (`0ef_common_api_api_plugin_manager.cpp:1130-1140`).
3. Press a pcbc button at the right end of the PCB or schematic editor's top toolbar, or use Tools > External Plugins.
4. If macOS asks whether KiCad may control System Events, allow it, so the window comes to the front (*unverified*).

`api.enable_server` is `false` today (`~/Library/Preferences/kicad/10.99/kicad_common.json`). pcbc never changes KiCad's
preferences. The owner's `pcbnew.json` and `eeschema.json` have `plugins.actions = []` and no custom toolbar entries,
so the default toolbars apply (`~/Library/Preferences/kicad/10.99/{pcbnew,eeschema}.json`).

#### 34.7.5 The package

```
pcbc-kicad/                  (in the pcbc repo; licence: question 2)
  plugin.json                identifier org.pcbc.physics; runtime python; the four actions with scopes, show-button, icons
  requirements.txt           §34.7.3's pins
  verify.py window_pcb.py window_sch.py sync.py   one entrypoint per action: stdout and stderr to a log, then hand off to the window
  kiapi/                     the generated classes (from the pin's protos) and the client (~70 lines, on pynng)
  actions.py                 every KiCad call
  shim.py                    pure functions, stdlib only: selection (+ GetSchematicNetlist) → scope, pcbc's JSON → rows, project_writes → Sync's list, AS_BUSY → message
  window.py                  the wx window: rows, the pcbc verbs and the rules write after each, polling closure mtimes and window.request; pcbc.json under GetPluginSettingsPath
  icons/                     light and dark PNGs
  tests/                     unittest (stdlib): shim.py on recorded pcbc.verify/2 and spec show JSON; actions.py on kicad-cli api-server
```

`shim.py` holds every decision a test can make, and `actions.py` holds only API calls, so most tests need no KiCad.

### 34.8 The circuit from KiCad's netlist

The circuit is KiCad's own netlist export, as built at M1b (`65816cd`; ra §32.6, §32.21):
- `pcbc_ext::circuit::read` runs `kicad-cli sch export netlist` as the arbiter runs KiCad and caches it under
  `<project>/.pcbc/circuit.net`, keyed by the sha-256 of the project file and every sheet the export reaches, and by the
  kicad-cli binary's identity;
- an export takes 0.5-0.7 s on a corpus sheet and 1.5 s on edge-v2 (ra §32.0), and a cache hit adds 0.2-0.7 ms per
  corpus board to fast verify (ra §32.8);
- its facts are `sch.no_kicad`, `sch.export_failed`, `sch.not_cached` and `ext.unpinned` (ra §32.14).

What §34 takes from it:
- the window's net and pin names, the pin spelling of §34.3.2, and `edit.invalid`'s `spec.unknown_net` and `spec.pad_net`;
- the window's "The circuit changed: Accept" from the record's state (§34.3.3).

**`GetSchematicNetlist` is not the binary's circuit.** It needs a running KiCad or `kicad-cli api-server`, and the export
is already KiCad's view of the same saved files. The window uses the schematic API for selection, for mapping a selected
item to KiCad's net name (`GetSchematicNetlist`, §34.3.2), and for focus; the name is then checked against the saved
export's circuit.

**The export reads the saved sheet.** A schematic edit the owner has not saved is in no circuit pcbc judges, and the
window says so (§34.3.3).

### 34.9 The board input on KiCad 11

**Decided: teach `pcb::read` the nightly's format. The API is never the reader;** it is used later only as a
cross-check of the reader (stage X).

**The reader loses every footprint of a nightly-saved board today.** `kicad-cli pcb upgrade` rewrote copies of all 107
repo boards (the 12 corpus projects whole) to `(version 20261031)`, rc 0, 0.42-2.60 s each (`bi/upgrade_all.log`). On
those copies the reader at `2fbc384` gave every one of the 524 footprints `kicad.malformed` ("(at …) absent") with
`kicad.unmapped` on `footprint/transform`, so no pad was read; it still returned the board, with tracks, vias and zones
(buck kicad-r1: `footprints=0 pads=0 tracks=30 vias=25`, `bi/read_nightly.txt`). The nightly writes
`(transform (translate x y) (rotate a) (scale 1 1))` in place of `(at x y a)`. ra §32.21 records the same on the 12
corpus boards, and that until it is fixed full verify cannot read the refilled board the nightly saves.

**What the nightly changes on the 107 boards** (`bi/census.json`, `bi/uuid_diff.txt`):
- `footprint/at` becomes `transform{translate, rotate, scale}` (524);
- stackup dielectric layers gain `dielectric_model` and `spec_frequency` (19);
- `pcbplotparams` gains `pngdpi` and `pngantialias`; `table_cell` gains `knockout`;
- matched by uuid, no pad, track, via or zone coordinate changed. Back-side footprints keep `scale 1 1` and mirrored
  children, as in 10.0;
- the save sorts footprints, a footprint's drawings and pads, tracks and zones its own way, and writes a flipped
  footprint's rectangle primitive with its corners in the other order (measured at stage N, §35).

**A 26-line change restores the reads** (`bi/reader_patch_probe.diff`): read `transform`'s `translate` and `rotate`,
refuse a scale other than 1 1 (the probe compares the scale as a string, `sx.to_string() == "1"`; stage N compares it as
an exact decimal and mirrors KiCad for a scale ≤ 0, which the nightly's parser reads as 1.0,
`bi/src-kicad/pcb_io_kicad_sexpr_parser.cpp:6407-6417`: read as 1 with a `kicad.malformed` warning. The parser's
non-finite branch is not reachable from the file: the nightly refuses `(scale inf 1)` whole, "need a number for 'scale
X'", measured at stage N, so a scale that is no number is malformed), list `dielectric_model` and `spec_frequency`, and
add 20261031 to `KNOWN_VERSIONS`. With it the nightly copies give exactly the 10.0 originals' facts, and 11 of the 12
corpus boards read identically to their originals (`bi/read2_nightly.txt`, `bi/cmp_dump.py`; stage N holds it by uuid,
in order, `the_pins_save_of_each_corpus_board_reads_as_its_original`). The twelfth, buck limits-r1, loses its two
solder-mask `epsilon_r` values: KiCad writes `epsilon_r` only for a layer with a material, in 10.0.6 and the nightly
alike (`board_stackup.cpp:837-838` and `:874-875`), and the model's script wrote 3.8 with no material. Verify's
`parity.stackup` compares the fab profile's stack (copper layers and thicknesses, and the core and prepreg layers by
thickness and Dk, `crates/pcbc-verify/src/parity.rs:548-556`), which holds no solder mask, so the lost values change
no verdict: decided at N in parity, with nothing to fix (`a_solder_masks_epsilon_r_is_no_parity_input`).

**The 11.0 features the corpus does not use.** The board grammar adds 81 keywords over 10.0.6 and removes none
(`bi/src-kicad/kw10.txt`, `kw11.txt`). Reading `kinds.rs`, nothing is misread without a fact: tokens the reader does not
know are `kicad.unmapped` or `kicad.malformed`, and anything inside subtrees it ignores is harmless (not measured; no
corpus board uses them). Stage N lists each as read, ignored with a reason, or refused, and
`every_kicad11_token_has_its_place` holds all 81 to their places (a field of a kind, a word inside a field read or
ignored whole, a value the reader checks, or no board token):

| Token | Use |
|---|---|
| footprint `transform` with `scale` ≠ 1 | refused: `kicad.unmapped` (E), "a scaled footprint is not read". KiCad scales the copper (IPC-D-356 of `R_EN` at `(scale 2 2)`: pad 0.0425 x 0.0504 in against 0.0213 x 0.0252, `bi/api/d356/`) |
| pad type `non_component` | read, as a new `PadKind`: copper with no solder joint |
| pad `sim_electrical_type` | ignored: simulation only |
| `custom_property` (on any object) | ignored, with its reason (§34.2) |
| `net_chains`, `constraint`, `grid_item`, attr `exclude_from_sim`, setup `drill_symbol_profile`, a footprint `model`'s `overall_height` and `body_pcb_gap` (an extruded body, read whole) | ignored, each with its reason |
| `drill_chart`, `drill_map`, `stackup_table` | annotations: refused on copper and Edge.Cuts, where KiCad plots them, as a table is; not read elsewhere |
| zone fill `thieving` | ignored: fast judges the saved fill |
| `gr_ellipse`, `fp_ellipse` (and arcs), `start_shape`, `end_shape` | refused on copper and Edge.Cuts until Geom reads them; ignored elsewhere |
| `dielectric_model`, `spec_frequency` | read: `spec_frequency` is the frequency `epsilon_r` is stated at, kept for impedance |
| `kicad_footprint_lib` | no board token: the head KiCad 11 wraps a footprint library file (`.kicad_mod`) in (`FormatFootprintLibFile`); see §35's open list |

`FIRST_FP_AFFINE_TRANSFORM` (20260616) moved footprint zone outlines into the footprint frame with no new token
(`bi/src-kicad/pcb_io_kicad_sexpr.h:204-239`). The reader already refuses footprint zones (an error on copper, a warning
for rule areas), so it cannot misread them.

**Why not the API as the reader** (measured, `bi/`):
- it works headless with no installs, and on the corpus agrees with the reader to the nanometre: 35/35 pads (buck),
  122/122 (c3_usb), 18/18 (the flipped fixture), 198/198 tracks, 85/85 vias, 11 zones with equal saved-fill checksums
  (`bi/api_vs_reader.py`);
- but `FootprintInstance` has no scale field: for the `(scale 2 2)` `R_EN` it serves scaled positions with unscaled
  0.54 x 0.64 mm pads, while the real copper is 2x, so a pad-gap or neck check fed from it would pass silently
  (`board_types.proto:1579-1633`; `bi/api/raw_c3scaled`);
- it synthesises KiCad's defaults for a board with no stackup: buck kicad-r1 has none, and the API answers FR4
  `epsilon_r` 4.5, a 1.51 mm core, 35 µm copper and mask 3.3, which direction §0.3 forbids pcbc to use as stated values
  (`bi/api/raw_buck/stackup.txt`);
- it gives no file line or byte range, so facts lose their `Loc` (34 uses of `.loc` and `patch::` in pcbc-verify and
  pcbc-judge);
- it has no "unmapped" signal: a file feature with no proto field vanishes;
- it costs 0.32-0.65 s to start plus 0.04-1.13 s to open (§34.1), one project per server, against 1.3-3.9 ms for the reader
  on a corpus board (`bi/read2_nightly.txt`; `bi/api/session2.py`); fast verify would start KiCad on every board read, not
  only on a circuit cache miss (ra §32.8);
- a Rust client needs crates that are downloads (prost, an nng crate) or hand-written protobuf decoding of about 20
  messages, and an adapter from the API's board-absolute pad positions to `KicadBoard`'s footprint frame. The API serves
  pad positions board-absolute although its proto says "always relative to the parent footprint's origin".

`kicad-cli pcb downgrade --target 10.0` also round-trips the corpus (12 boards, version 20260206, 0 facts, only
re-sorted graphic lines differing, 0.47-0.59 s each, `bi/downgrade/run.log`, `bi/read_downgraded.txt`). It refuses a
scaled footprint ("The target cannot represent a scaled footprint") and, per commit `8e7132f8`, non-component pads, so it
is not a reader.

**The format will move again before 11.0.** It bumped 24 times since 10.0, 5 of them between Oct 17 and Oct 31
(`pcb_io_kicad_sexpr.h`, GitLab commit dates). At each re-pin stage N's measurements are re-run (§34.11.2).

### 34.10 The cut of `place --draft` and `pcbc fab`, and the package check

pcbc does not place parts or make a fab package (direction §0.9, "cut them"). The cut is already in §32 at `99b1ccd`: §32.10
removes both commands, §32.18's M7 is "Cut … none", pcbc-place parks whole at M8 with `placement_rules` moving into
`pcbc_verify::rules`, `fab.blocked` leaves the codes, and the pcba-jlc-fab skill's line says the model makes the
package in KiCad (ra §32.13, §32.14, §32.21). §34 adds nothing to the cut.

**The replacement: `pcbc verify <project> --package <dir>`** (full mode only, stage K). Direction §0.9 says pcbc checks
a fab package. The check holds the package to the board and circuit it verified:
- **Gerbers and drill.** The package is made by the skill's fixed recipe, with the pinned kicad-cli, on a copy of the
  project, never on the owner's files: `kicad-cli pcb drc --refill-zones --save-board` on the copy (on the owner's file
  that flag would rewrite his board, `vs/plugin-question/api-capabilities/cli-help.txt:37`), then `pcb export gerbers` and `export
  drill` with the options pcbc states in `pcbc lang --json`. Verify runs the same export on its run copy and compares
  each file after dropping its date lines, matching files by their X2 `FileFunction` (or the `G04 #@! TF.FileFunction`
  form). Measured on 10.0.6: two exports of buck kicad-r1 2 s apart are equal on 26 of 26 files without those lines
  (`ki/designer/gerb.sh`, 5.9 s). K re-measures it on the pin.
- **The generating KiCad.** Each Gerber names its KiCad (`%TF.GenerationSoftware,KiCad,Pcbnew,<version>*%`) and the
  drill file too. A package from a KiCad other than the pin is `package.tool` (E), so "stale" keeps its meaning.
- **BOM.** The rows (Designator, LCSC, Comment) equal the fitted BOM parts (ra §32.3.2), LCSC from the bound entry; no
  DNP part.
- **CPL.** The BOM's references; each position within 0.01 mm of the board's pose; each rotation the pose's plus the
  entry's LCSC registration offset (ra §32.3).

| Code | Severity | Meaning |
|---|---|---|
| `package.missing` | E | A copper, mask, paste, silk or edge layer, the drill file, the BOM or the CPL is absent |
| `package.tool` | E | A Gerber or drill file names a KiCad other than the pinned one |
| `package.stale` | E | A Gerber or drill file from the pinned KiCad differs from the run copy's export by the recipe |
| `package.bom` | E | A BOM row is missing, extra, DNP, or carries an LCSC other than its entry's |
| `package.cpl` | E | A CPL row is missing or extra, or off the board's pose or the registration's rotation |

The h2h packages (`~/pcbc-wt/h2h-2026-11/h2h/{buck,c3_usb}/*/out/fab/`) were made by 10.0.6 without the recipe, so they
give `package.tool`; K's acceptance uses packages remade by the recipe, and seeded faults.

### 34.11 Build plan

#### 34.11.1 Stages

The stages slot into ra §32.18's table, after M3 and M4. Every stage ends green as §32.18 states, adds each new code with
its emitter, runs every kicad-cli under `heavy.py`, and runs on copies under scratch, never on the owner's projects. All
run on the pinned nightly `10.99.0-6353-g0ef63a79e8`.

Order (question 1): S0, G, M1, M1b, M2, M3, **N**, M4, **R**, **E**, **P1**, **P2**, M5, M6, **K**, M8, M9, then **R2**
and **X**; **CI** whenever question 16 is answered. M7 is cut.

| Stage | Work | Measurable acceptance, besides green |
|---|---|---|
| **N** | `pcb::read` reads 20261031 (§34.9): `transform`, scale ≠ 1 refused, `non_component` pads, the closed lists for every 11.0 token; known-answer boards saved by the nightly. The severity table (ra §25.9.3) re-pinned: `tests/fixtures/kicad10-default.kicad_pro` replaced by the pin's own default project | 1. On the 107 boards upgraded by the pin, every board reads with the 10.0 originals' facts (`cmp_dump.py`), the 12 corpus boards equal to their originals but for limits-r1's mask `epsilon_r`. 2. A nightly-saved fixture with a footprint at `(scale 2 2)` gives `kicad.unmapped` (E) on it and reads its other footprints; `(scale 1.0 1.0)` reads as unscaled; `(scale 0 0)` and `(scale -1 1)` read as 1 with `kicad.malformed` (W), as KiCad reads them; one with a non-component pad reads it as such. 3. Full verify on a corpus copy reads the pin's refilled board with no `kicad.*` fact. 4. Verify's result on the upgraded limits-r1 is recorded, and `parity.stackup` on its mask is decided (fixed in the fab profile or in parity, with a test). 5. Read time ≤ 4 ms per corpus board, release. 6. The default project's DRC keys are the pin's, each with a severity and a reason (`every_kicad_check_has_a_severity_and_a_reason`). |
| **M4** | as ra §32.18 | as ra §32.18, on the pin, with N's reader |
| **R** | compile names every rule with its requirement, value and source, and the canary as §34.4.2, with the closure hash, the Under areas found at their poses, and the unjudged classes; verify's canary detection matches `pcbc canary:`. `under.area` (W). The owner-project namespace of §34.5: the `.kicad_dru` block with `.pcbc/rules.last` and `rules.block_changed` (W); `pcbc:*` classes and patterns only; floors and severities only where laxer, listed in `project_writes`; drift narrowed to match. `project.open_in_kicad` (W) on a held project, board or sheet lock (`try_lock` probe). `.pcbc/.gitignore`. Full verify's arbiter takes `KicadCli::find_pinned`, so an unpinned kicad-cli makes the arbiter's verdicts not checked, with `arbiter.no_kicad` carrying `ext.unpinned`'s message | 1. On the 12 corpus copies, the pin's DRC under the written rules reproduces §34.4.2: V2 12/12, angles 12/12, the antenna area on every board where verify judges it (6/6 when written; 4 since M4 left U1 unbound on the two pcbc arms), with the area drawn from `under.area`'s corners. 2. A seeded Rail whose voltage needs more than 0.127 mm gets its clearance rule, and a seeded gap under it is caught with no false alarm elsewhere. 3. No pcbc-named rule raises a marker on a requirement verify passes. 4. Every pcbc rule's DRC message contains its source text. 5. The canary's message carries the right counts and hash on all 12, and changes when the closure does. 6. With `~<stem>.kicad_pro.lck` held by another process, and again with only the board lock held, compile leaves `.kicad_pro` byte-equal and reports `project.open_in_kicad`; with a lock file that no process holds (a crash), compile writes `.kicad_pro` with no warning. 7. A kicad-cli that reports another version gives `arbiter.no_kicad` in full mode. 8. On a copy of `MaD_Edge.kicad_pro` (project closed), after `compile --write-rules`: the `Power` class, all 23 patterns, `Default`, a seeded DRC exclusion, a seeded ERC exclusion, every severity the owner set no laxer than ra §25.9.3, and the five minimums compile does not own are value-equal to before, and every other change is listed in `project_writes`. 9. A rule hand-added outside the block survives compile byte-equal; a block reverted to an older one, and a hand edit inside the block, each give `rules.block_changed` and are rewritten. 10. Canary cases: the Under region with its area drawn at the pose is counted; with the area deleted, and with the part moved 1 mm, the canary names it unchecked; the canary names part proving, ratings and circuit needs. 11. A `pcbc:<net>` class and an owner class matching the same net (the composition is measured headless, §34.5): which width the router and DRC take is recorded, a `pcbc:*` priority below every owner class's makes its width win, and on an owner pattern that is the bare net name compile's own pattern text matches only that net and leaves his pattern pointing at his class. 12. A fresh run on a project in a git repo leaves `git status --porcelain` empty apart from files the owner wrote. |
| **E** | `spec show --json` (with `closure`, `editable`, `kicad_rules`, `circuit`), `spec set`, `spec add`, `spec remove`; `edit.conflict`, `edit.not_literal`, `edit.invalid`, `edit.unknown_id`; §34.3.4's citation rule; ra §32.1 amended | 1. On appendix A.1-A.4, every Required or GAP field can be set with a citation, including A.1's `tol_pct = GAP` under an expression `source=`. 2. `set` to a new value and back, with the same citation, gives the original bytes. 3. Every write is byte-equal outside its extent. 4. `show` after `set` returns the value and the new citation. 5. A value changed without `--cite` loses its segment and shows `spec.no_source` in `show` and in `pcbc check`. 6. On the corpus's helper-form files, every field is read-only with its helper named, and `editable` is 0. 7. One test per refusal: a stale `--expect`, a stale `--expect` from an edit to a loaded file only, a helper-built statement, a loaded file, an expression value, a citation inside `_S`, a value giving `lang.type`, a station on another net, and a verb whose `--expect` predates an owner window write. 8. Each verb ≤ 50 ms per corpus file, release, with the circuit cache warm; ≤ 1.5 s cold. |
| **P1** | The plugin package (§34.7.5) with Verify physics, Sync rules and Full check, its generated classes and client; `verify --board` and `--record-dir`. No markers, no commits | Automated, on `kicad-cli api-server` with copies of buck kicad-r1, c3 limits-r1 and `MaD_Edge`: 1. the generated classes match the pin's protos (a test regenerates and compares). 2. `GetCustomDesignRules` answers `CRS_VALID` on compile's file, and `CRS_INVALID` with KiCad's message on a seeded bad rule. 3. pcbc's reader gives the same verify result on the `SaveDocumentToString` string as on a file save of the same board, and `board.lines` of the string equals that of the saved file when nothing changed. 4. `shim.py`'s unit tests pass. 5. Live Sync on the `MaD_Edge` copy, project open on api-server: `GetBoardDesignRules` and the project's net settings before and after are value-equal in the `Power` class, all 23 patterns, `Default`, an exclusion seeded in the copy's `.kicad_pro` (one pushed through `SetBoardDesignRules` is dropped by the next DRC run, §34.1) and every severity compared as a set, apart from the listed `project_writes`; the `pcbc:*` classes and patterns are present. 6. A Sync with no floor or severity due makes no `SetBoardDesignRules` call. Owner-run checklist in the GUI, results recorded: 7. Sync rules shows its list of changes before Apply, and Apply changes Board Setup only as listed. 8. Whether the router takes a changed class width at once is recorded. 9. Verify physics press to window rows ≤ 2 s with the circuit cache warm; the cold time and the DRC task's time are recorded. 10. A Verify physics press, and a Full check press, leave the sha256 of `.kicad_pcb`, `.kicad_pro`, `.kicad_prl`, `.kicad_dru` and `.kicad_sch` unchanged, and `.pcbc/verify/{fast,full}.json` and `board.lines` unchanged. 11. During an interactive route, Verify physics lists pcbc's findings and shows "KiCad DRC not run: finish the route"; a jump shows the busy message. 12. After Verify physics, the undo and redo lists are as before and the board is not marked modified (the DRC task pushes with `SKIP_UNDO \| SKIP_SET_DIRTY`). |
| **P2** | The window (§34.3) in both editors | 1. The environment builds from §34.7.3's pins alone (the owner's approval given); wx opens the window from an action on macOS, it comes to the front and takes keyboard focus, and whether a System Events prompt appeared is recorded. 2. Which item kinds schematic `GetSelection` returns is recorded; selecting U1's SW pin scopes the window to SW; a local label in a sub-sheet, and a bare wire, each scope to KiCad's net name for them; a label added and not saved shows "unsaved schematic change". 3. On a copy of buck kicad-r1, selecting SW's copper shows `Net("SW")` and its Paths with verify's verdicts, marked live or saved. 4. Pick in order appends pads in click order. 5. Adding a Path from three shift-clicked pads writes one statement, and `pcbc check` then reports only that statement's owed facts as new. 6. A box selection over copper and pads, and a footprint selection, give §34.3.2's scope. 7. A model edit to the top file, and one to a loaded file, show within 1 s. 8. A write against a stale closure is refused with `edit.conflict`. 9. A row's jump focuses its items in the board and in the schematic. 10. After a window write, the project's `.kicad_dru` block carries the new closure hash within 2 s with no Sync press; after a model text edit with no rules write, the window shows "KiCad's rules are stale". 11. A second Physics window press raises the running window and applies the new scope. 12. 1 MB written to stdout by the window does not block it. 13. With both editors open, a Physics window press in each scopes from that editor's selection. 14. With no pcbc at the searched paths, the window shows Locate pcbc, and the chosen path is used after a KiCad restart. 15. Whether the window process outlives closing the project is recorded. |
| **CI** | CI's route to the pin (§34.11.4), by question 16's choice | the chosen runner reports `kicad-cli version --format about` equal to `PINNED_KICAD` and runs full verify on the 12 corpus copies with the recorded results; until then the workflow runs `cargo test` and states in its log that full verify ran on no pin |
| **K** | `verify --package`, the five `package.*` codes, the recipe in `pcbc lang --json` and in the pcba-jlc-fab skill | 1. Two recipe exports on the pin are equal without date lines, file by file. 2. On the 12 corpus boards, packages remade by the recipe give no `package.*` fact. 3. Seeds, one per code, each caught: a moved track after export, a removed layer, a package from another KiCad, a BOM row dropped, a DNP part listed, a wrong LCSC, a CPL rotation off by 90°, a CPL position off by 0.1 mm. 4. Two runs byte-identical apart from `timing_ms`. |
| **R2** | The nightly's new rule features measured as candidates (§34.4.4): net chains, `NET_CHAIN_STUB_LENGTH`, `return_path` | each candidate's agreement with V6 stub verdicts or V7/V4 plane facts on the 12 boards and on seeded faults is recorded; a rule is compiled only at 12/12 with no false pass |
| **X** | The reader's cross-check at each re-pin: a test, not a verify fact, that opens each corpus copy in `kicad-cli api-server` through the plugin's client and compares `GetItems` with `pcb::read` by uuid (pad position, size and net; track and via; zone fill checksum) | 0 differences on the 12 corpus boards and the fixtures; any difference is a reader bug or a format change with no new token. Whether `FootprintInstance` gained a scale field, and whether pad positions are still board-absolute, recorded |

#### 34.11.2 Re-pinning at 11.0-rc1 and 11.0

pcbc re-pins at 11.0-rc1 and again at 11.0 (direction §0.9), never at each nightly. Each re-pin is one commit series
that ends green:
1. `PINNED_KICAD` and the plugin's `requirements.txt` notes move to the new build; every recorded circuit, DRC, ERC
   and netlist fixture is recorded again by the pin (the fixtures' `record.py` refuses any other kicad-cli, `466b134`);
   CI's runner moves to the same build (§34.11.4).
2. The board format: `bi/upgrade_all.sh` (about 65 s for 107 boards), `sexp_paths.py`, `uuid_diff.py`, the keyword
   `comm`, and `cmp_dump.py`; every new token gets its row in the closed lists; every version-gated parser branch
   (`m_requiredVersion`) is read for a meaning change with no token, as `FIRST_FP_AFFINE_TRANSFORM` was; the version
   joins `KNOWN_VERSIONS` only with its known-answer test.
3. The API: the classes are regenerated from the pin's protos; `proto_compat.txt` is recomputed against the last pin;
   every call §34 uses is checked registered; stage X runs.
4. The rules: R's acceptance runs again; the severity table's default project is the pin's.
5. The plugin environment: if PyPI then has a kicad-python built on the pin, whether to switch is an owner question.

Dates for rc1 and 11.0 are *unverified*. By KiCad's policy rc1 is due Dec 15 and the release Jan 31, but 10.0 slipped to
Feb 11 and Mar 19 (`k11/result.json`).

#### 34.11.3 The running build

The build is at M1b (`65816cd`), going on to M2 and M3. What §34 means for it:
- **M1b** is what §34 uses for the circuit, unchanged (§34.8). Its pin is §34's.
- **N comes before M4.** M4's acceptance runs full verify and the slow tier on the pin, and the pin saves the refilled
  board in 20261031, which the reader cannot read (ra §32.21, Open). N is independent of M2 and M3 and can run beside
  them.
- **M2's requirement spans** (`Requirement.at`, `trace`, `merges`) are what the window's "editable" column reads; they
  must keep marking a statement built by a helper or a loaded file. M2 also needs the loaded-file list `closure` hashes.
- **M3's `edit.rs` generalization** should return each call's keyword arguments with their value extents, whether each
  is a literal, and, for an expression `source=`, the extents of its literal operands. `spec record` needs only the
  call; E needs the rest. Done once at M3, E adds splices only.
- **M4's `pcbc.verify/2`** carries `numbers` and `limit.source`, which the window's rows need, and its places carry
  uuids, which `FocusOnItems` needs. `--board` is P1's.
- **The physics table** already carries unit, need and owed code per field (`table.rs:12-180`), so `pcbc lang --json`
  at M3 is the window's form description. No field is added for the window.
- **The severity table** (ra §25.9.3) was pinned to `kicad10-default.kicad_pro`, made with KiCad 10.0.6's bundled
  Python and `pcbnew` module, which the nightly lacks (no bundled Python; SWIG gone). N made the pin's default project
  with `kicad-cli api-server` (built, §35): opened on the smallest board KiCad reads with no project beside it, the
  API's `SaveDocument` writes the board's project with every setting at KiCad's default (74 DRC keys), which is the
  project file itself rather than `GetBoardDesignRules`' effective table (78 entries for buck, one with no rule type,
  in the API's enum names, §34.5). `kicad-cli pcb drc` and `pcb upgrade` are not: on a lone `.kicad_pcb` each writes a
  `.kicad_prl` and no `.kicad_pro` (measured, `rf/defpro/b`; `pcb upgrade --force` at N).
- **The gate's oracle** (`gate-2026-11/oracle/dump.py`) refills and dumps a board through KiCad 10.0.6's Python
  `pcbnew`, which the pin lacks. M4's dry run reused S0's dumps of byte-identical boards (every board it judged is one:
  §35.9.3); a board G's arms draw has no such dump, so G runs the oracle on KiCad 10.0.6's Python, as at S0, or the
  dump moves to the API server before G runs on the pin.
- **ra §32.0's paragraph** calling a KiCad viewer "a later, optional extra" that KiCad 10.0.6 makes possible is
  superseded by direction §0.9 and this section, and is rewritten in the commit that adds §34.

#### 34.11.4 CI and the pin

CI cannot run full verify today. `.github/workflows/test.yml:30-38` installs `ppa:kicad/kicad-10.0-releases` and asserts
`^10\.` (and runs the Python build's tests); `PINNED_KICAD` is `10.99.0-6353-g0ef63a79e8`
(`crates/pcbc-ext/src/lib.rs:32`) and `find_pinned` refuses any other build (`:232`); every command that reads the
circuit needs kicad-cli (ra §32.10); the owner's files, saved by the nightly, cannot be opened by KiCad 10 (direction
§0.9). The only copy of the pinned build is the dmg in `~/Downloads`, and a rolling nightly PPA cannot install that exact
build again. So today **the model and the commit hook, on the owner's machine with the pin, are the only places full
verify runs**; CI runs `cargo test` on recorded fixtures, where a test that needs kicad-cli skips when none is found and
fails on another version (`28f020f`).

The routes (question 16):
- **A self-hosted macOS runner on the owner's machine**, using `/Applications/KiCad/KiCad.app` under `heavy.py`. No
  download beyond GitHub's runner agent (an install the owner approves). It runs only while his machine is on.
- **A Linux kicad-cli built from source at `0ef63a79e8`** in a cached container. Build time and size are *unverified*;
  the board and DRC results would have to be shown equal to the macOS pin's on the corpus before it counts as the pin.
- **Neither until rc1**: CI runs `cargo test` only, and the hook is the gate. At rc1 a released build may exist as a
  versioned package (whether the PPA keeps rc builds installable by version is *unverified*).

### 34.12 Codes added by this section

| Code | Severity | Stage | Meaning |
|---|---|---|---|
| `rules.block_changed` | W | R | The project's `.kicad_dru` block fails its own sha or is not compile's last write (a hand edit, or a Board Setup OK that wrote back older text); compile rewrote it |
| `rules.block_open` | E | R | The project's `.kicad_dru` has a block's begin line and no end line after it: its extent is not known, so compile left the file as it is |
| `under.area` | W | R | An `Under` with `region=` (every net, no route) has no board rule area `pcbc Under <REF>`, or the area's corners are not the region's at the part's pose on KiCad's integer nanometres, or it misses a layer or keeps out less than tracks, vias, pads and copper pour; gives the expected corners |
| `project.open_in_kicad` | W | R | A KiCad lock (`~<stem>.kicad_pro.lck`, `.kicad_pcb.lck` or `.kicad_sch.lck`) is held, so `--write-rules` did not write `.kicad_pro`; names the lock and the writes it skipped |
| `edit.conflict` | E | E | The physics closure changed since the writer read it |
| `edit.not_literal` | E | E | The statement or field is not a top-level literal in the top file, a citation to drop sits in a name or call, or the value to write is not one literal |
| `edit.invalid` | E | E | The edit would add an error to the file |
| `edit.unknown_id` | E | E | No statement of the top file answers to the id given |
| `package.missing` | E | K | A required package file is absent |
| `package.tool` | E | K | A package file was made by a KiCad other than the pin |
| `package.stale` | E | K | A Gerber or drill file is not the run copy's export by the recipe |
| `package.bom` | E | K | A BOM row differs from the fitted BOM parts and their entries |
| `package.cpl` | E | K | A CPL row differs from the board's poses or the registration |

Stage N adds no code: a scaled footprint is `kicad.unmapped` (E), a scale KiCad reads as 1 is `kicad.malformed` at a
new severity, a warning, and an unknown file version stays `kicad.version`.
Stage R's pin check reuses `arbiter.no_kicad` and `ext.unpinned`.

### 34.13 Questions for the owner, each with the default the build proceeds on

1. **When the plugin is built.**
   - Default: N before M4; R, E, P1 and P2 right after M4; K after M6; R2 and X later; CI by question 16.
   - The alternative: P1 and P2 after M9.
2. **The plugin package's licence.** Its generated classes come from KiCad's API protos, 23 of 27 of which are
   GPL-3.0-or-later, including every one the plugin uses (a grep of the headers in `wx/protos/0ef63a79e8/`: 23 of 27
   carry the GPL text; the 4 library and variant protos are MIT). Whether generated code carries the GPL is
   *unverified*.
   - Default: `pcbc-kicad/` is GPL-3.0-or-later; pcbc stays MIT and is only called as a process.
   - The alternative: MIT, on kicad-python's precedent (MIT, though built from the same protos), which is not a written
     exception.
3. **Width at current as a KiCad warning.**
   - Default: not compiled. V4 stays pcbc's (§34.4.3: at most 25/30 agree in every run, the flaky set changes with the
     other rules in the file, 6 of 13 seeded false passes).
   - The alternative: compile the best form as a warning-severity routing hint, counted among the canary's unchecked
     requirements. Its residual errors, first: any hop routed through a pour (the rule goes inert for the whole hop),
     a hop with no plane on the saved board, inner-layer copper, skipped narrowed legs, single vias, lost planes.
4. **The body form of Under (buck) as a KiCad warning rule.**
   - Default: not compiled (1 false alarm in 6). The antenna region form is compiled (6/6).
   - The alternative: compile it as a warning.
5. **The uncoupled-length rule.**
   - Default: not compiled; KiCad measured about half verify's length, and no corpus case tested a pass.
   - The alternative: compile it as a warning, counted as unchecked, with seeded near-limit cases at R.
6. **A number written from the window without a citation.**
   - Default: the window refuses it. For the window and the model alike, a value changed without `--cite` drops its old
     citation and shows `spec.no_source` (W).
   - The alternative: the window writes it, and the warning shows in its row.
7. **Removing a statement from the window.**
   - Default: allowed, with `baseline.requirement_removed` (W) under the gate.
   - The alternative: the window only sets and adds.
8. **What pcbc writes into your project.**
   - Default: only its own namespace (§34.5): a delimited block at the end of `.kicad_dru`, `pcbc:*` net classes and
     their patterns, and a fab floor or severity only where yours is laxer, each listed, and live only after you press
     Apply in Sync's list. Never your `Default`, classes, patterns, exclusions or ERC settings. While the project is open
     `.kicad_pro` is pushed live by Sync, not written.
   - The alternatives: nothing into `.kicad_pro` at all (KiCad's DRC then holds only the block's rules, and your
     floors and severities show only as verify's drift); or refuse every write until KiCad closes the project.
9. **Markers on the board.**
   - Default: none. Verify physics lists findings in the window and jumps to each (`FocusOnItems`, `HighlightNets`),
     which touch neither undo nor the modified flag. pcbc proposes upstream an API commit flag like KiCad's own DRC's
     (`SKIP_UNDO | SKIP_SET_DIRTY`), and adds Mark on board at the re-pin that has it.
   - The alternative: Mark on board now. Each press would clear your redo list and mark the board modified, and the next
     DRC run (Verify physics' own included) frees markers your undo list still points at, a use-after-free by source.
     Not recommended.
10. **Who draws the Under area.**
    - Default: you, from the corners the window shows; the model only while the board is closed. pcbc writes nothing
      into the board.
    - The alternative: a plugin action creates it through `CreateItems` in one commit. That makes the plugin a writer of
      the board, and is *unverified*.
11. **The package check (K).**
    - Default: build it after M6.
    - The alternative: no package check; the package rests on the model's care.
12. **pcbc-place.** Default: parked whole at M8, as ra §32.14 states.
13. **How the model writes your physics files.**
    - Default: flat, one top-level statement per requirement, so every field is editable in the window.
    - The alternative: helpers and loaded files where they shorten the file; those rows are read-only.
14. **The plugin's downloads and interpreter.**
    - Default: you approve §34.7.3's list (21.6 MB from PyPI), set the interpreter to `/opt/homebrew/bin/python3.13`,
      and run `brew pin python@3.13`. Otherwise every Homebrew Python patch upgrade or `brew cleanup` downloads it all
      again, and 3.13.18 is waiting now.
    - The alternatives: let Homebrew upgrade and accept the re-download; or no window, the model editing the file and
      the other actions only (protobuf, pynng, cffi, pycparser, sniffio and pip: 3.8 MB). Python 3.15 is not an
      alternative until pynng ships a cp315 wheel.
15. **The board input.**
    - Default: pcbc's reader learns each pin's format (§34.9), and the API cross-checks it at each re-pin (X).
    - The alternative: read the board through KiCad's API in full mode only. It loses file locations and serves scaled
      footprints with unscaled pads.
16. **How CI reaches the pinned KiCad** (§34.11.4).
    - Default: until rc1, CI runs `cargo test` only and the commit hook on your machine is the full-verify gate; at rc1,
      decide again.
    - The alternatives: a self-hosted macOS runner on your machine using the pinned app (needs GitHub's runner agent
      installed, your approval); or a Linux kicad-cli built from source at `0ef63a79e8` in a cached container (build
      cost unverified).
17. **The plugin's nng transport.**
    - Default: pynng from PyPI, as §34.7.3 lists.
    - The alternative: ctypes on KiCad's own `libnng.1.11.0.dylib`, as the live probe's client did (§34.7.2), which
      drops pynng, cffi, pycparser and sniffio (1.46 MB) from the downloads and ties the client to the dylib's name in
      the KiCad bundle, checked at each re-pin.

### 34.14 Not verified

Each item is an acceptance item of the stage named, or needs a site outside the allowed ones.
- **GUI behaviour.** A wx window opened from a plugin action, its focus, and the System Events prompt (P2). Pick-order
  polling (P2). What schematic `GetSelection` returns (P2). Whether the router takes a pushed class width at once (P1).
  Whether the window process outlives a closed project (P2). Whether the nightly reloads an externally edited board
  (source search on 10.0.6 only). Whether the nightly has any online DRC (R, observed by the owner). Whether `$PCBC_BIN`
  reaches a Finder-started KiCad (inferred no).
- **The plugin's environment.** Whether KiCad's own run of the three jobs builds it under
  `~/Library/Caches/kicad/10.99/python-environments/<id>` (P1). The same commands in a scratch venv did (§34.16).
  Whether pip contacts the index on a reload when every pin is satisfied. Whether a blocked stdout pipe would freeze the
  window (P2 item 12).
- **The API in the GUI** (the live probe ran headless only; §34.15). Everything §34.15 lists as not run: the token and
  per-call time against the GUI's server; `AddToSelection` then `GetSelection` order; the board-rules round trip, the
  custom rules, the DRC task's rule names and the modified flag in the PCB editor; the net-class composition (the
  handler is the same common code); `SaveDocumentToString` against the open board's file; `FocusOnItems` on a pad.
  Whether the DRC dialog, like the API's task, drops an exclusion pushed through the API, and whether a GUI load makes
  an excluded marker for each loaded exclusion.
- **The API.** Which pattern text matches only one net when the owner's own pattern is the bare net name (R item 11).
  Whether the router and the DRC take a composed class's width (R item 11, P1 item 8). That kicad-python's classes and
  self-generated ones conflict in one process (not run). Whether the marker use-after-free crashes KiCad (not run; the
  design no longer injects markers). Whether KiCad would take an upstream `SKIP_UNDO`-style commit flag, and the
  `validateProject` fix (§34.1).
- **The board format.** Every 11.0 token not in the corpus (N, by test). The rc1 and 11.0 formats and dates.
- **The rules on the pin.** The antenna area and the voltage-clearance seed (R). The longer canary text in print (R
  item 10). The package's byte-equality (K).
- **CI.** The cost of building kicad-cli from source; whether rc1 is installable by version (§34.11.4).
- **Licences.** Whether code generated from the GPL protos is GPL (question 2).

Settled since the first revision, by source or measurement: which minimums `SetBoardDesignRules` sets (all 16), that
it clears severities and exclusions on every call, that `StartDrcTask` deletes every marker and is refused while busy,
that injected markers make an undo step and mark the board modified, the lock as an `flock`, `#` comments and
last-match in `.kicad_dru`, and the width measurement's independent re-check (§34.4.3). Settled by the live probe,
headless (§34.15): the board-rules round trip (lossless as values, §34.5), how a `pcbc:*` class composes with an
owner class (§34.5), that `GetCustomDesignRules` works under `kicad-cli api-server` (§34.1), and that a byte comparison
of `SaveDocumentToString` with the saved file cannot replace the `board.lines` comparison (§34.3.3).

### 34.15 Live probe on the nightly

Two runs on 2026-11-19, both headless under `kicad-cli api-server` on copies of the buck corpus project in `ap/`, with
no download or install: the probe (`ap/probe/`) and an independent re-run with the probe's client copied unchanged
(`ap/check/`, `ap/check/results.json` holds each verdict). The client is §34.7.2's: ctypes on KiCad's bundled libnng,
dynamic messages from the nightly's protos, every exchange logged to `calls.jsonl` with its raw request and response
bytes under `raw/`. Every kicad-cli run went through `heavy.py`.

**The GUI items were not run.** No KiCad GUI process and no `/tmp/kicad/api*.sock` existed during the probe's 45-minute
wait (`ap/probe/gui_out/wait.json`) or at the start and end of the re-run. The probe's `gui.py` is ready: it refuses
unless `GetOpenDocuments` names `ap/buck/buck.kicad_pcb`, and restores what it changes. The scratch board `ap/buck/` is
unchanged (every sha256 equals `ap/probe/baseline_buck_sha256.txt`).

| Item | Outcome | Re-run | Settles | Evidence |
|---|---|---|---|---|
| Startup and latency | first `AS_OK` 0.39-0.45 s after exec (probe), 0.32-0.65 s (re-run); `OpenDocument` of the board 0.19-0.30 s and 0.16-1.13 s, of the sheet 0.19-0.23 s; median per call about 10-11 ms; SIGTERM about 0.56 s, rc 0; an empty `api.lock` left, by design | holds; the start can be faster and the first open slower than the probe saw | §34.1 "Run without the GUI"; §34.9's cost corrected (was "at least 0.49 s") | `ap/probe/headless_out/results.json`; `ap/check/out{A,B,C}/results.json` |
| The token | empty and right token `AS_OK`, wrong token `AS_TOKEN_MISMATCH` | holds | §34.1 "The API token": optional, an instance check | `ap/check/outA/results.json` `token`; `ap/probe/headless_out/raw/*Ping_*_token*` |
| `GetOpenDocuments`, `OpenDocument` | `AS_UNHANDLED` until `OpenDocument`, with the project pre-loaded; board path without trailing `/`, sheet path with one | holds | §34.1; §34.6 step 1 | `ap/check/outA/results.json` |
| `GetBoardDesignRules` | 78 severities (one with no `rule_type`), 0 exclusions, `CRS_NONE`; the file lists 62 | holds | §34.5; §34.11.3 | `ap/check/outA/board_rules_0.json` |
| `GetCustomDesignRules` | `CRS_NONE`, `CRS_INVALID` with KiCad's message, `CRS_VALID`; no `#` line and no `comments` in the response; re-read on every call | holds | §34.14's "works under api-server"; §34.1; §34.5 step 1 | `ap/check/outA/results.json` |
| `SetCustomDesignRules` with a delimited block | the owner's rules kept, every byte outside a rule lost, delimiters written inside the rule as `# # …`; idempotent after the first write; an empty list deletes the file | holds (same sha256); the deletion measured by the re-run | §34.5 "does not call `SetCustomDesignRules`", corrected: his rules survive, his comments and the block do not | `ap/probe/headless_out/dru_*.txt`; `ap/check/outA/dru_*.txt` |
| `StartDrcTask` against kicad-cli | done in 0.04-0.07 s; with the rules, 4 track-width markers equal to the CLI's by description and item UUIDs; library checks differ (19 against 3) | holds | §34.1; §34.6 step 4 | `ap/check/outA/drc*_result.json`; `ap/check/outCLI/compare.json` |
| Board-rules round trip | lossless as values; order moves once; `DMS_MODIFIED` after a Set; an exclusion keeps type, position, items, marker type and comment. The probe's open question: a pushed exclusion was not honoured by the next DRC. The re-run found why: the task's `RecordDRCExclusions` drops any exclusion with no excluded marker on the board; the same exclusion loaded from `.kicad_pro` is honoured and kept | holds; cause found | §34.14's P1 item 5 (headless); §34.1 new row; §34.5; P1 item 5 seeds the exclusion in the file | `ap/probe/headless2_out/`; `ap/check/outA/results.json` (`exclusions_after_drc` 0), `ap/check/outB/`, `ap/check/outC/results.json` (`excluded_count` 1) |
| Net classes | `validateProject` refuses the open project (upstream bug); classes compose field by field, lower priority number first; the same pattern text re-points the owner's pattern; the restore is value-exact and writes no file | holds; the bug narrowed (the name alone triggers it) | §34.14's R item 11 (composition); §34.1 new row; §34.5 | `ap/probe/headless3_out/`, `headless3_out_same_pattern/`; `ap/check/outA/results.json` |
| `GetSchematicNetlist` | works headless: 7 nets with sheet paths and KIIDs, 12 ms | holds | §34.1; P1 tests it headless | `ap/check/outA/schematic_netlist.json` |
| `SaveDocumentToString` | not byte-equal to a 10.0-saved file (1,867 lines) nor to a nightly-saved one (1,435 lines); token-equal to the latter without the per-footprint headers | holds; the nightly-saved case measured by the re-run | §34.14's byte comparison: no; §34.3.3 | `ap/probe/headless2_out/SaveDocumentToString.diff`; `ap/check/outB/token_compare.txt` |
| GUI-only calls headless | `FocusOnItems`, `GetSelection`, `HighlightNets`: `AS_UNIMPLEMENTED` "… not available in headless mode" | measured by the re-run (the probe stopped before them) | §34.1 rows | `ap/check/outA/results.json` |
| API `SaveDocument` headless | the unmodified board saved byte-equal to the nightly's own save, but `.kicad_pro` rewritten | measured by the re-run, on its own copy | nothing in the design uses it; it confirms §34.6's rule against save calls | `ap/check/outB/results.json` |

**What the runs left.** `ap/buck/` unchanged. The copies under `ap/headless/` and `ap/check/w/` are changed (a
`.kicad_dru`, `.kicad_prl` rewritten by kicad-cli, `api.lock`; `ap/check/w/upg/` re-saved by the nightly with one DRC
exclusion in its `.kicad_pro`). No api-server is left running, and no KiCad preference, plugin or file outside `ap/`
was touched.

### 34.16 The plugin's environment, built as KiCad builds it

The owner approved §34.7.3's downloads on 2026-11-19. KiCad's three plugin jobs were then repeated exactly in a scratch
venv:
1. `/opt/homebrew/bin/python3.13 -m venv --system-site-packages`
2. `pip install --upgrade pip`
3. `pip install --no-input --isolated --only-binary :all: --require-virtualenv --exists-action i -r requirements.txt`

`requirements.txt` held §34.7.3's six pins. The commands and results are in `~/pcbc-wt/verify-scratch/plugin-env/env-facts.md`.

| Question | Measured |
|---|---|
| Does pip build the environment from the pins alone under `--only-binary :all:`? | Yes. pip 25.0.1 was upgraded to 26.3. wxPython 4.2.5, protobuf 5.29.6, pynng 0.9.0, cffi 2.1.1, pycparser 3.12 and sniffio 1.3.1 then installed from wheels with no error. |
| Which wxWidgets does wxPython 4.2.5 wrap? | 3.2.9 (`4.2.5 osx-cocoa (phoenix) wxWidgets 3.2.9`). KiCad's 3.3.3 is in another process. |
| Do grid, dataview and propgrid import? | Yes. `wx.App(False)` starts, and `IsDisplayAvailable()` is True. |
| Does pynng's wheel bundle Mbed TLS? | Yes, statically: `_nng.abi3.so` links only `libSystem.B.dylib` and exports 995 `mbedtls` symbols. |
| Do the generated API classes load? | Yes, all 27 `*_pb2.py` modules (protoc 29.3, protos at 0ef63a79e8) import on protobuf 5.29.6. That includes `kiapi.board.tasks.StartDrcTask` and `GetDrcTaskResult`, `kiapi.board.commands.InjectDrcError`, `kiapi.common.commands.FocusOnItems` and `kiapi.schematic.commands.GetSchematicNetlist`. |

### 34.B Review findings

Two reviews of the first draft, 2026-11-18: owner-and-AI (`ki/refuter-owner-ai/`) and feasibility
(`ki/refuter-feasibility/`). The findings below still bear on the design; those about building on KiCad 10.0.6 are void
under direction §0.9 and are not kept. Each was checked before it was acted on.

| # | Review, severity | Finding | Checked | What it became |
|---|---|---|---|---|
| 1 | owner-ai, major | Verify physics through `SaveCopyOfDocument` rewrites the owner's `.kicad_pro` and `.kicad_prl`, and its project copy goes stale | `SavePcbCopy` → `SaveProjectLocalSettings` → `SaveProject` on 10.0.6; the nightly's `rv/0ef_pcbnew_pcbnew_config.cpp:187` still calls `SaveProject()` | §34.6: `SaveDocumentToString`, written by the plugin to `.pcbc/live/`; P1 item 10 |
| 2 | owner-ai, major | KiCad's DRC passes what verify fails and never says so; the rules go stale silently | the canary renamed printed verbatim on the nightly (`ki/refuter-owner-ai/sentinel/drc.json`) | §34.4.2: the canary with counts and the closure hash; the window's "rules are stale"; R items 4-5 |
| 3 | owner-ai and feasibility, major | V8 uncoupled's "0 false passes" was never tested | `ki/live-drc/vf/c3_usb-*.json`: 13.3-21.6 mm against 2 mm; KiCad 6.1-12.4 | §34.4.4: not compiled; question 5 |
| 4 | owner-ai, major | The window can edit almost nothing the model writes | corpus `buck.gate.star` = 2 loads + 3 calls; appendix A: 3 of 43 `source=` literal | §34.3.4: `--cite` on an expression source; the flat style (question 13); `editable`; E's acceptance on A.1-A.4 |
| 5 | owner-ai and feasibility, major | compile checks the board lock, not the project lock | `rv/0ef_common_settings_settings_manager.cpp:1020-1040, :1100`; lock naming `~…lck` | §34.2, §34.5: project lock first, then board and sheet; R item 6 |
| 6 | owner-ai, major | A value changed without `--cite` keeps the old citation; window and model follow different rules | §32.2.5 | §34.3.4: pcbc drops the segment on any uncited change or GAP, for both writers; question 6 |
| 7 | feasibility, major | Each injected marker is an undo step and dirties the board | 10.0.6: `commit->Push` per marker. The nightly adds a marker to the client's open commit (`0ef_pcbnew_api_api_handler_pcb.cpp:2151-2195`) | §34.6: `BeginCommit`/`EndCommit`, one undo step by source; the modified flag stated; P1 item 5 |
| 8 | feasibility, major | Sync rules could push class definitions only | true on 10.0.6. The nightly registers `SetNetClassAssignments` and `SetBoardDesignRules`, and no ERC setter | §34.5: what 11 pushes live and what needs a close |
| 9 | owner-ai, minor | Verify physics would overwrite the model's records | ra §25.10's record paths | `.pcbc/verify/live/`, stamped; P1 item 10 |
| 10 | owner-ai, minor | Freshness and `--expect` cover the top file only | corpus `buck.gate.star` loads two files | `closure` over loaded files and shown part.star; E item 7, P2 item 7 |
| 11 | owner-ai, minor | The model draws Under areas into an open board, which the owner's save overwrites | board lock `rv/0ef_pcbnew_files.cpp:509`; no reload found on 10.0.6 | §34.2's rule; question 10 |
| 12 | owner-ai, minor | Selection: boxes drop pads; a selected footprint's pads; `AS_BUSY` | 10.0.6 selection tool; busy check `0ef_common_api_api_handler_editor.cpp:218-232`, none in `GetSelection` | §34.3.2: shift-click or Pick in order; §34.6's busy message; P1 item 11, P2 item 6 |
| 13 | feasibility, minor | `package.stale` would flag other KiCad builds; the recipe's `--save-board` rewrites the owner's board | Gerber and drill headers name the build | `package.tool` (E); the recipe on a copy with the pin; K seeds a foreign build |

Rows 7 and 8 are superseded by rows 15 and 14: one undo step was not enough (markers are dropped), and pushing the
owned keys live is replaced by the namespace rule.

**Second review, 2026-11-19** (owner-and-AI, `v2/refuter-owner-and-ai/`; feasibility, `v2/refuter-feasibility/`). Each
finding was checked against the source or the measurement it cites before it was acted on; `r2/` holds this revision's
probes.

| # | Review, severity | Finding | Checked | What it became |
|---|---|---|---|---|
| 14 | owner-and-AI, **blocker** | Sync rules, or the model's `compile --write-rules`, replaces ra §25.9.3's owned keys whole in the owner's project: his `Power` class and 23 patterns, `Default`, exclusions, severities, irreversibly | True. §25.9.3 "Each is replaced whole"; `SetBoardDesignRules` sets all 16 minimums when `constraints` is present, clears severities and exclusions on every call, calls `onModified()` (`wx/src/0ef_pcbnew_api_api_handler_pcb.cpp:914-1080`, read); `MMM_MERGE` exists (`project_commands.proto:48-54, :83-87`). One detail is narrower than stated: on the file route §25.9.3 keeps the `rules` keys it does not own, so the five extra minimums are lost only on the live route | §34.5 rewritten: only `pcbc:*` classes and patterns, a `.kicad_dru` block, and laxer floors or severities, listed in `project_writes`; Sync reads first, merges, and asks Apply; ERC never written; strict policy stays in the run copy; drift narrowed. §34.0 row; R item 8; P1 items 5-7; question 8 |
| 15 | owner-and-AI, major | Mark on board makes an undo step that clears redo, marks the board modified, and the next DRC run frees the markers the undo list holds | True by source: `Push` with no flags (`editor.cpp:166-176`); `NEWITEM` and `SaveCopyInUndoList` → `ClearUndoORRedoList(REDO_LIST)` (`ro/src/0ef_pcbnew_board_commit.cpp:433, :802-807`; `undo_redo.cpp:147-150`); DRC uses `SKIP_UNDO \| SKIP_SET_DIRTY` (`drc_tool.cpp:212`, `tasks.cpp:366`); `DeleteMARKERs` deletes without purging undo (`board.cpp:2085-2104`); undo reads `m_Uuid` (`undo_redo.cpp:438-458`). A crash was not run | §34.1 row; §34.6: no markers, no commits; findings listed with `FocusOnItems`/`HighlightNets` (checked: no commit, no `onModified`); Mark on board only with an upstream flag; question 9 default "none"; the board banner uses `board.lines`, not the modified flag (§34.3.3); P1 item 12 |
| 16 | owner-and-AI, major | CI cannot get the pinned nightly; the section names no route | True: `test.yml` installs the 10.0 PPA and asserts `^10\.`; `PINNED_KICAD` and `find_pinned` (`lib.rs:32, :232`); the only copy is `~/Downloads/kicad-unified-universal-20261109-0413-0ef63a79e8.dmg` | §34.11.4; the "Who runs what" table says the hook and the model are the full-verify gate today; stage CI; re-pin step 1 moves the runner; question 16 |
| 17 | owner-and-AI, major | compile writes `.kicad_dru` whole, so an owner's rule is deleted, and a Board Setup OK can revert a compile | True, with one narrowing: the panel writes back only if the owner edited the rules text (`IsModified()`, `ro/src/0ef_pcbnew_dialogs_panel_setup_rules.cpp:1121-1123`). Measured on the nightly: `#` lines are comments and the later rule wins (`r2/dru-comment/`: 4 owner-rule violations alone, 0 with a later pcbc block; a `;` line fails with rc 3) | §34.5's block, last in the file, with `.pcbc/rules.last` and `rules.block_changed` (W); drift compares the block; §34.4.1's measurement; R item 9 |
| 18 | owner-and-AI, major | KiCad's dialog can pass what verify fails with stale rules, no rules yet, or an Under area missing or off; the canary does not say so | True: no verb wrote rules; the canary counted every compiled Under; no canary before the first compile | §34.3.4: a rules write after every window write and every model physics edit; §34.3.3: "KiCad has no pcbc rules yet", Create physics file writes rules; §34.4.2: Under counted only at the pose, the canary names missing areas and the unjudged classes, and a list of when the dialog still passes; R item 10; P2 item 10 |
| 19 | owner-and-AI, minor | A selected label is scoped by its text, which is not its net's name | True by proto (labels carry `text`; `SchematicNet{name, sheets{path, items}}`) | §34.3.2 and §34.8: `GetSchematicNetlist` by KIID and sheet path, checked against the saved export, "unsaved schematic change" otherwise; P2 item 2 |
| 20 | owner-and-AI, minor | `.pcbc/` shows as untracked in the owner's repo | True (`git check-ignore` rc 1). Probe: `.pcbc/.gitignore` with `*` leaves `git status --porcelain` empty (`r2/gitignore-probe`) | §34.2; R item 12 |
| 21 | owner-and-AI, minor | Full check overwrites the model's records | True: §34.6 gave it no path | `--record-dir`; Full check writes `.pcbc/verify/live/`; P1 item 10 |
| 22 | owner-and-AI, minor | A model text edit can silently drop an owner window write | True: the text route had no closure check | §34.3.4: the model writes the top file only through the verbs with `--expect`; E item 7 |
| 23 | owner-and-AI, minor | Busy paths understated; the ERC path asked for a Sync that cannot run with the project closed | True by source (`tasks.cpp:583-606, :233-238`; `editor.cpp:50-142`) | §34.1 busy list; §34.6: "KiCad DRC not run: finish the route"; with no commits the open-commit trap is gone (kept for a future Mark); the ERC path is gone since ERC is never written; Sync is also a window button (§34.5 step 3); P1 item 11 |
| 24 | feasibility, major | A zone in series makes the hop's `fromTo()` rule inert; the section blamed the zone neck only | True: `from_to_cache.cpp:153` (`EXCLUDE_ZONES`); `rf/width/runs/b1-zone-in-series` (SW: verify fails, KiCad 0 of 4); `wr/adv1/…/a3-zone-in-series` exists unreported | §34.4.3's m07 bullet; the hint's residual errors lead with "any hop routed through a pour"; question 3 |
| 25 | feasibility, major | Both Physics window actions shared `window.py` and cannot tell which editor pressed them | True: `pyArgs = action->args`, then the script (`plugin_manager.cpp:534-536`); `InvokeAction` passes `{}` (`:716-719`) | `window_pcb.py` and `window_sch.py` (§34.3.1, §34.7.1, §34.7.5); P2 item 13 |
| 26 | feasibility, minor | "26/30 stable" is not stable: a fifth flaky Path with the printed form | True: `rf/width/summary.json`, kicad-r1 5V 1 of 8 with `track_width` only | §34.4.3: at most 25/30, the flaky set depends on the file; question 3 |
| 27 | feasibility, minor | Two more false-pass classes: a no-plane hop on a saved board, inner-layer copper | True: `wr/adv1/runs/PT/buck/a2-noplane-0p8`; `width.rs` sets `outer=false` inside | §34.4.3's list and residual errors; `A.Layer` if ever compiled |
| 28 | feasibility, minor | `StartDrcTask` deletes injected markers: settled by source | True: `tasks.cpp:258` | §34.1 row; §34.6 step 4; no markers are injected now; the old P1 item 12 dropped |
| 29 | feasibility, minor | Python 3.15 fallback fails: pynng 0.9.0 has no cp315 wheel; 3.13.18 pending | True: `wx/pypi/pynng.json` (cp38-cp314; 1.0.0b1-b4 only); `brew info python@3.13`: 3.13.3 → 3.13.18 | §34.7.3; question 14 (`brew pin python@3.13`) |
| 30 | feasibility, minor | The lock is an `flock`, not the file's existence | True: `rv/0ef_include_lockfile.h:44-53, :93-101` | §34.2's `try_lock` probe; §34.5; R item 6's stale-lock case |
| 31 | feasibility, minor | The model's `kicad-cli pcb drc` rewrites `.kicad_prl` on the project | True: `rf/defpro/b` (a lone board gains a `.kicad_prl`, no `.kicad_pro`) | §34.0's table: on a copy only; §34.11.3: kicad-cli DRC makes no default project |
| 32 | feasibility, minor | pcbc is installed nowhere the window looks; `$PCBC_BIN` unlikely from the Finder | True: neither path exists; `GetPluginSettingsPath` registered (`api_handler_common.cpp:66-67`) | §34.7.4 step 0 (`cargo install --path crates/pcbc-cli`, bin `pcbc`); saved path and Locate pcbc (§34.3.1); P2 item 14 |
| 33 | feasibility, minor | The probe's scale check compares strings; KiCad reads scale ≤ 0 or non-finite as 1 | True: `pcb_io_kicad_sexpr_parser.cpp:6407-6417` | §34.9 and N item 2: numeric compare, KiCad's reading with `kicad.malformed` |

## 35. Stages N and M4 as built

Stage N (§35.1–§35.8): the board reader on the pinned nightly. Stage M4 (§35.9): verify and compile on the physics
file and KiCad's circuit, and the gate harness moved to the new model.

Written 2026-11-20 at the end of stage N (§34.11.1 row N, §34.9), on the pinned KiCad nightly
`10.99.0-6353-g0ef63a79e8`, every cargo and kicad-cli run under `heavy.py`, every KiCad run on a scratch copy
(`verify-scratch/physics-build/n/`). The stage starts from `40a3e86` (M3 and §34). The gate (G) did not run: it waits for
the owner's answer to §32.19 question 1 and runs separately on `285faef`; no design arm and no model-driven board design
was started.

### 35.1 What was built

Six code commits and this text.
- **Fixtures** (`08dabf7`, `tests/fixtures/kicad11/`): `record.py`, refusing any kicad-cli but the pin, records
  `flipped.kicad_pcb` (the nightly's `pcb upgrade` of the KiCad 10.0.6 flipped fixture), the scale cases
  `scale-{2_2,1.0_1.0,0_0,minus1_1,inf_1}.kicad_pcb` (footprint F1's scale written so) with `scales.txt`, what the
  nightly's `pcb upgrade --force` made of each, KiCad's IPC-D-356 of the board unscaled and scaled
  (`flipped.d356`, `scale-2_2.d356`), and `non_component.kicad_pcb` (F1's pad 1 retyped). The known answers are
  KiCad's: `(scale 2 2)` is saved as written and its D-356 gives each of F1's pads twice its size; `(scale 1.0 1.0)`,
  `(scale 0 0)` and `(scale -1 1)` are saved byte-equal to the unscaled board, so KiCad reads them as 1; `(scale inf 1)`
  KiCad refuses to load ("need a number for 'scale X'"); the non-component pad is saved as written.
- **The reader** (`527a3e0`, `pcbc_kicad::pcb`): a footprint's pose is `(at …)` or `(transform (translate) (rotate)
  (scale))`, never both (`pose`); a scale other than 1 is `kicad.unmapped` and the footprint is not read; a scale of 0 or
  less reads as 1 with `kicad.malformed` (W); a scale that is no number is malformed (E). `PadKind::NonComponent`.
  `StackLayer` gains `spec_frequency` (Hz) and `dielectric_model` (`constant` or `djordjevic_sarkar`, else malformed).
  20261031 joins `KNOWN_VERSIONS`. The closed lists place every keyword the 11 grammar adds (§35.4). A field a kind
  lists as off-mapped (a line's `start_shape`, `end_shape`) is `kicad.unmapped` (E) on a drawing on copper or Edge.Cuts,
  and a drawing on Edge.Cuts is audited as a copper one is. Two rectangle primitives are one when they span one box.
  `read_board` writes each board's Debug read under `PCBC_DUMP_DIR`.
- **Item 4** (`2211c8f`): `a_solder_masks_epsilon_r_is_no_parity_input`.
- **The severity table and the recordings** (`49b6165`): `tests/fixtures/kicad-default.kicad_pro`, the pin's own
  project for a new board, made by `kicad-default.make.py` (§25.9.3), replaces `kicad10-default.kicad_pro` and its
  script; `severities::DRC` holds the pin's 74 keys; the fast tier's recordings recorded again with the pin, in the same
  commit, since the run copy's project changes with the table and a recording is of one run copy.
- **Item 3** (`95587bd`): `kat_save_board_changes_only_fills` holds that the pin's refilled save reads with no fact.
- **The arbiter's version table** (`5e86780`): keyed by the release series, so the pin reads the boards it saves.

### 35.2 Measurements

**The 107 repo boards upgraded by the pin** (`n/upgrade_all.sh`, 66 s; `n/cmp_facts.py`, `n/cmp_corpus.py` on
`read_board`'s output and dumps): all 107 rc 0 at version 20261031; every one reads with exactly its 10.0 original's
facts (107 of 107, by code, severity, field and count). The 12 corpus boards read equal to their originals by uuid,
but for the stackup fields the save states (`spec_frequency` 1 GHz, `dielectric_model` `constant`, on each dielectric
with a material) and buck limits-r1's two mask `epsilon_r`. The other 95 differ from their originals only where KiCad
states what a board it did not write left out: the hand-written KAT fixtures gain the default via tenting; pcbc's
emitted examples gain `loss_tangent` 0.02, `copper_finish` "None", uuids on drawings and the mandatory `Datasheet` and
`Description` properties, and their nets in KiCad's order; node's one `fp_poly` on F.SilkS with no area (three points
on a line, as pcbc's emitter drew it) the save drops. The save also sorts footprints, pads, drawings, tracks and
zones its own way and writes a flipped rectangle primitive's corners in the other order; no coordinate moved.

**Full verify on the pin** (`full_verify_runs_kicad_on_the_board_the_pin_saved`; the CLI on `n/limits/`): before
`5e86780` a board the pin saved was `arbiter.tool_older` and KiCad was not run (buck limits-r1: 22 errors, 4 pass, 13
not checked, against the original's 42, 8, 9); after it, on all 12 corpus projects with their boards upgraded by the
pin, KiCad runs, the refilled board is read, no `kicad.*` fact, and every verdict equals the original's on its recorded
answers. On buck limits-r1 upgraded, the CLI's record equals the original's in every fact count and verdict (42
errors, 1 fail, 8 pass, 9 not checked; 1.67 s against 1.75 s): the two lost mask values change nothing.

**The pin's answers against KiCad 10.0.6's** (the recordings, `49b6165`): DRC 37 and 38 `silk_over_copper` on buck
kicad-r1 and kicad-r2 (20, 21); ERC one `unannotated` error on every board (the `C_BOOT?` and `C_3V3_HF?` references,
§32.21); schematic parity 53 net conflicts on c3_usb pcbc-r1 and pcbc-r2 (25), the 28 new each "Pad missing net given
by schematic (unconnected-(…))", a pad with no net whose sheet pin is on no net; every other count equal. None of the 13
new checks fires on the corpus. The refilled fills equal 10.0.6's to 0.001 mm² (`a_stale_fill_is_reported_with_both_areas`
passes on the new recordings unchanged).

**The pin's default project** (`kicad-default.make.py`, 1.5 s): 74 DRC keys; against 10.0.6's 62, `zones_intersect`
gone and 13 new (`assertion_failure`, `copper_outside_board`, `footprint_scaled_with_pads`, `hole_aspect_ratio`,
`malformed_microvia_stack_span`, `microvia_crosses_core`, `microvia_stack_depth`, `microvia_stack_not_filled`,
`net_chain_return_path`, `net_chain_stub_length`, `net_chain_tuning_profiles`, `via_diameter`, `via_stitch_overlap`); no
default severity of a shared key changed; the `Default` class equal field for field; `meta.version` 4 (10.0.6: 3); no
`erc` section, as before.

**Read time** (`read_board`, release, median of 21 reads of the text in memory): 1.14–3.48 ms on the pin's saves of the 12 corpus boards
(buck 1.14–2.11, c3_usb 2.56–3.48), each within 0.5–2 % of its 10.0 original's (1.11–3.45 ms); three rounds agree to
0.02 ms (load average 11–14). An earlier round run beside a build gave up to 4.64 ms on both the save and its
original: the format costs nothing measurable.

### 35.3 Acceptance (§34.11.1 row N)

| Criterion | Result |
|---|---|
| 1. The 107 boards upgraded by the pin read with the 10.0 originals' facts; the 12 corpus boards equal but for limits-r1's mask `epsilon_r` | 107 of 107 with the originals' facts; the 12 corpus boards equal by uuid but for the save's stated stackup defaults and limits-r1's two mask values (§35.2); held in the slow tier by `the_pins_save_of_each_corpus_board_reads_as_its_original` |
| 2. `(scale 2 2)` is `kicad.unmapped` (E) on it and the others read; `(scale 1.0 1.0)` unscaled; `(scale 0 0)` and `(scale -1 1)` as 1 with `kicad.malformed` (W); a non-component pad as such | all hold on boards the nightly saved, each answer KiCad's own (`scales.txt`, the D-356): `a_scaled_footprint_is_not_read`, `a_scale_kicad_reads_as_one_reads_as_one`, `a_non_component_pad_reads_as_such`; and `(scale inf 1)`, which KiCad refuses, is malformed (E) |
| 3. Full verify on a corpus copy reads the pin's refilled board with no `kicad.*` fact | holds on all 12 corpus projects, their boards as the corpus has them (`kat_save_board_changes_only_fills`, `full_verify_on_the_corpus_matches_its_recording`) and as the pin saved them (`full_verify_runs_kicad_on_the_board_the_pin_saved`), after fixing the arbiter's version table, which refused to run the pin on its own saves |
| 4. Verify's result on the upgraded limits-r1 recorded; `parity.stackup` on its mask decided | recorded: equal to the original's in every fact count and verdict (§35.2). Decided in parity, nothing to fix: parity compares no solder mask (`a_solder_masks_epsilon_r_is_no_parity_input`) |
| 5. Read time ≤ 4 ms per corpus board, release | 1.14–3.48 ms (§35.2): holds |
| 6. The default project's DRC keys are the pin's, each with a severity and a reason | `every_kicad_check_has_a_severity_and_a_reason` on `kicad-default.kicad_pro`, the pin's own: 74 keys |
| Green, and the slow tier on the pin | `cargo test --workspace` passes and `cargo clippy --workspace --all-targets -- -D warnings` is clean at the reader's commit (785 / 0 / 45 here), at the re-pin's and at the last (§35.6); the fixtures' and the slow test's commits change no fast test. The slow tier on the pin: pcbc-verify's 13 slow and 2 mutation tests pass (the tampers 84 of 84, each full run
within 10 s), pcbc-ext's `circuit` (2), pcbc-cli's `project` and `sch`, pcbc-sch's `sheet` (4), pcbc-stage's `kat` (9),
`route` (2), `judge_scale` and `place_big`, and pcbc-place's `examples` (1). Red as at M1b and for the
same reasons, none of the reader's (§32.21): pcbc-stage's `sheet_kicad` (2 of 4, the pin's ERC "not annotated:
C_BOOT?"), `place_kicad` (1 of 2) and `pairs` (the pin's parity "Pad missing net given by schematic
(unconnected-(…))"); the sheet and place stages go at M8. pcbc-physics' `coupled_cpwg_against_openems` (openEMS, no
KiCad) was not run to its end |

### 35.4 Every 11.0 token placed

The 11 grammar adds 81 keywords over 10.0.6 (`pcb.keywords` at `0ef63a79e8`, 485 against 404; §34.9 said 88, now
fixed), and removes none. `every_kicad11_token_has_its_place` holds each to its place:
- **read:** `transform`, `translate` (and its `rotate` and `scale`, keywords already), `non_component` (a pad type),
  `spec_frequency`, `dielectric_model` (`constant`, `djordjevic_sarkar` its values);
- **ignored, each with its reason:** `constraint` (board and footprint), `grid_item`, `net_chains`,
  `drill_symbol_profile` (setup), `custom_property` (every kind that carries it), `sim_electrical_type` (pad;
  `source`, `sink`), `thieving` (zone fill), attr `exclude_from_sim` (`kinds::IGNORED_ATTRS`);
- **off-mapped** (refused on copper and Edge.Cuts, not read elsewhere): `gr_ellipse`, `gr_ellipse_arc`, `fp_ellipse`,
  `fp_ellipse_arc`, `drill_chart`, `stackup_table`, `drill_map`, and the drawing fields `start_shape`, `end_shape`;
- **inside a field read or ignored whole:** the line ending's `arrow`, `arrow_open`, `square`, `length`; the
  ellipses' `major_radius`, `minor_radius`, `rotation_angle`, `start_angle`, `end_angle`; an extruded body's
  `extruded`, `overall_height`, `body_pcb_gap` (a footprint `model`); the drill profile's `assignment`,
  `default_marks`, `freeze_assignments`, `group_by`, `key`, `mark`; the drill chart's and stackup table's
  `castellated`, `column`, `filter`, `npth`, `plated`, `row_keys`, `row_shapes`, `slots`, `totals`; the drill map's
  `all`, `guide_cross`, `outline_slots`; the grid item's `affects`, `cursor`, `extent`, `polar`, `routing`, `spacing`,
  `tick_interval`; the rule area's `connected_routing`, `group_items`, `link`, `locked_items`, `other_items`; the
  thieving fill's `dots`, `gap`, `squares`, `stagger`; the generator's `ij`, `template`, `templates`; the constraint's
  `driving`, `member`; the net chain's `net_chain`, `terminal_pad`;
- **no board token:** `kicad_footprint_lib`, the head of a KiCad 11 footprint library file; `background`, which the
  formatter writes nowhere.

`FIRST_FP_AFFINE_TRANSFORM` (20260616) is the one version-gated change with no new token that the reader meets: footprint
text is now stored in the footprint's frame (the reader does not read text geometry) and footprint zones too (the
reader refuses them). A pad's angle is still written absolute, as the parser's comment says and the flipped fixture's
answers show.

### 35.5 What differs from §34 and §32, and why (each text fixed in the stage's docs commit)

- **81 keywords, not 88** (§34.9): counted again from the two keyword files.
- **A scale that is no number is malformed, not read as 1** (§34.9, §25.3): the parser's non-finite branch cannot be
  reached from the file, since the nightly refuses `(scale inf 1)` whole; stage N measured it (`scales.txt`).
- **`drill_chart`, `drill_map` and `stackup_table` are off-mapped, not ignored** (§34.9's table): each is drawn on a
  layer, as a table is, and a table is already off-mapped.
- **A drawing on Edge.Cuts is audited as a copper one** (§25.3): §34.9 refuses `start_shape` and `end_shape` on Edge.Cuts,
  and the same rule makes an unknown field there an error (a rounded `gr_rect`'s `radius`, KiCad 10's, read as a sharp
  rectangle until now with only a warning, is one).
- **`parity.stackup` reads no solder mask** (§34.9 said it compares `epsilon_r` per layer): it compares the fab
  profile's copper and core and prepreg layers, so item 4 needs no fix, and its test pins that.
- **The recordings are recorded again in the re-pin's commit** (§34.11.1, the brief's "each in its own commit"): a
  recording is of one run copy, and the run copy's project changes with the severity table, so the fast tier is red
  between the two unless they land together. `kat_save_board_changes_only_fills` needed no recording: the reader alone
  made it green; its own commit adds what item 3 asks of it.
- **The arbiter's version table** (§25.9.5): not in §34; a board the pin saves was refused by the arbiter, which read
  the pin's major version (10) as KiCad 10.0. Found by recording item 4.
- **The default project from the API's `SaveDocument`**, not `GetBoardDesignRules` (§34.11.3's candidate): the
  fixture is a project file KiCad wrote, so the test reads KiCad's keys rather than the API's enum names, and holds 74
  where the API's effective table for buck gave 78 (one with no rule type).
- **Rectangle primitives compared as boxes** (§25.3): the nightly writes a flipped rectangle's corners in the other
  order, measured on the flipped fixture's save.

### 35.6 Tests

At the stage's last code commit, `cargo test --workspace` gives 787 passed, 0 failed, 46 ignored (the slow tiers; one
is the worktree's untracked `draw_scale.rs`, so a clean clone gives 787 / 0 / 45); `cargo clippy --workspace --all-targets -- -D warnings` is clean. Against §33.6: pcbc-kicad 99 passed
(91), pcbc-verify 118 passed and 15 ignored (116, 13); every other crate unchanged.

New at N: pcbc-kicad 8 (`the_pins_save_is_where_kicad_put_it`, `a_scaled_footprint_is_not_read`,
`a_scale_kicad_reads_as_one_reads_as_one`, `a_non_component_pad_reads_as_such`, `a_footprint_pose_is_at_or_transform`,
`a_stackup_states_the_frequency_of_its_epsilon_r`, `every_kicad11_token_has_its_place`,
`what_kicad11_draws_on_a_mapped_layer_is_refused_there`); pcbc-verify 2 (`a_solder_masks_epsilon_r_is_no_parity_input`,
`each_kicad_reads_what_it_saves`) and 2 slow (`the_pins_save_of_each_corpus_board_reads_as_its_original`,
`full_verify_runs_kicad_on_the_board_the_pin_saved`). Changed to the pin's answers: `every_kicad_check_has_a_severity_and_a_reason`,
`the_default_class_is_kicads` (the new fixture), `recorded_kicad_answers_become_facts` (53 net conflicts),
`the_stamp_names_every_input_and_changes_with_each` (the pin's version), `kat_save_board_changes_only_fills` (no fact).
`every_emitted_code_is_explained` holds both ways: `kicad.malformed` is now error and warning.

Teeth: with rectangles compared corner for corner, `the_pins_save_is_where_kicad_put_it` fails (F2's custom pad 5);
with the old version table, `full_verify_runs_kicad_on_the_board_the_pin_saved` fails (`arbiter.tool_older`, seen on
limits-r1 through the CLI).

### 35.7 Open

- **M4 inherits a parity difference:** on the pin, KiCad's DRC parity reports "Pad missing net given by schematic
  (unconnected-(…))" (28 on each c3_usb pcbc arm), where §32.7's fast parity counts a pad with no net on an
  `unconnected-(…)` net as open. §32.7's map and `verify.parity_differs` must take the pin's message. Closed at M4:
  fast parity reports the pad as the pin does (§35.9.5).
- **KiCad 11 footprint library files.** The nightly wraps a `.kicad_mod` in `(kicad_footprint_lib (version …) …
  (footprint …))` (`FormatFootprintLibFile`), and `pcbc_kicad::footprint::read_footprint` and `pcb::library_pads` take
  a `(footprint …)` head only, so a land the owner saves in the nightly's footprint editor is refused by the part
  library (not measured on a saved file: read from the source).
- **The pin writes project format 4** (`meta.version`); `pcbc_kicad::project::PROJECT_VERSION` (3) is what the sheet and
  place stages write, and they go at M8.
- **ERC keys** were not re-pinned: the default project holds no `erc` section, so `ERC_IGNORED`'s three library checks
  are not held to the pin's ERC key list; the run copy writes them ignored, and whether the pin still has each key was
  not measured.
- **`zones_intersect`** is gone from the pin: whether its check moved under another key was not measured.
- **pcbc-stage's sheet and place KATs** stay red on the pin, as at M1b (§32.21): they go at M8.
- **The format moves again before 11.0** (§34.9): at each re-pin, `kicad11/record.py`, `kicad-default.make.py`, the
  107-board comparison (`n/upgrade_all.sh`, `n/cmp_facts.py`, `n/cmp_corpus.py`) and the recordings are run again.

### 35.8 The independent check of N, and what each finding became

The check (scratch `n-check/`) re-ran the workspace and the slow tiers on the pin, re-recorded the fixtures and the
default project byte-identically, upgraded the 107 boards and compared their facts, poses (`pcb export pos`) and pads
(`pcb export ipcd356`) with the reader's, and probed the pin on transforms and scales outside the stage's cases. It
found acceptance items 1-6 met, the slow tier not green (pcbc-stage, as at M1b), two major issues and six minor ones.
Each fixed finding was reproduced first, and its test fails before the fix (scratch `n-fix/`).

| Finding | What it became |
|---|---|
| **Major:** a transform the pin refuses to load (`(shear 1)`, `(mirror x)`, `(rotate 90 45)`, `(scale 1 1 2)`) read silently or with a warning, the footprint at a pose that may be wrong | Fixed (`81c501a`). `pose` reads the transform whole, as the pin reads it, measured on 18 cases now recorded by `record.py` (`kicad11/transforms.txt`): fields in any order, an absent translate the origin (it was malformed; the pin reads it so), absent rotate 0, absent scale 1; a word, any other field, or a number more or fewer than a field holds is `kicad.malformed` (E) and the footprint is not read; a field written twice stays malformed (the pin reads the last). `a_transform_reads_as_kicad_reads_it` (12 refused, 4 read as KiCad's save puts F1, 2 written twice); the old reader fails it. §25.3 says so |
| **Major:** verify read KiCad's refilled board and dropped every reader fact, so a refilled zone the reader refuses kept no copper in silence, and "no `kicad.*` fact" on the refill could not fail | Fixed (`b37ce71`). `kicad::refilled` reads the board as `fills_only` reduces it (what a recording keeps, so live and replay read one text) and every reader fact there is verify's, said of KiCad's refilled board and naming the zone by uuid, but the open outline the reduction makes (`a_refilled_zone_the_reader_does_not_read_is_a_fact`; before: no fact). §25.9.5 says so; §35.7's item is closed |
| The version table credited every 10.99 nightly with the pin's 20261031 | Fixed (`4062117`): release series keep their entries, and a nightly is known by its full version alone, the pin's; another makes no claim and KiCad is run (`each_kicad_reads_what_it_saves`). §25.9.5 says so |
| The recordings require the pin's 28 parity conflicts ("Pad missing net given by schematic (unconnected-(…))") and one ERC `unannotated` error per board | Open, for M4 (§35.7). The recordings are KiCad's answers, so they are right to hold them. The ERC error is no false alarm in the pin's terms: the corpus sheets' references `C_BOOT` and `C_3V3_HF` end in no number, which the pin calls not annotated. The parity conflicts are §32.7's map's to take, which is M4's |
| History comments | Fixed (`53a47fe`): the arbiter test, the severity test and `kicad-default.make.py` say what is |
| `net_chain_return_path` and `net_chain_stub_length` errors under the copper reason, though pcbc compiles no net-chain rule | Fixed (`7a78c09`): ignored, because pcbc compiles no rule on what they check (candidates at R2, §34.4.4); the recordings recorded again with the pin in that commit, since the run copy's project changes with the table (every finding as before). §25.9.3 says so |
| Item 4's test made "the pin's save" by string replacement | Fixed (`1006b24`): `record.py` records `kicad11/buck-limits-r1.kicad_pcb`, the pin's save of the corpus board, and the test reads it |
| The recordings were recorded again in the re-pin's commit, and no commit but the last was tested | Not a defect: §35.5 states why the two land together. The reader's commit, `527a3e0`, tested from `git archive` in a clean directory: 785 passed, 0 failed, 44 ignored |

After the fixes: `cargo test --workspace` 789 passed, 0 failed, 46 ignored (one the untracked `draw_scale.rs`);
`cargo clippy --workspace --all-targets -- -D warnings` clean. On the pin, pcbc-verify's slow tier 13 of 13 and the
mutations 2 of 2 pass. pcbc-stage's `pairs` (0 of 1), `place_kicad` (1 of 2) and `sheet_kicad` (2 of 4) are red as at
M1b and for the same causes (28 "Pad missing net …" and "not annotated: C_BOOT?"); they go at M8.

### 35.9 Stage M4 as built: verify and compile on the physics file and KiCad's circuit

Written 2026-11-20 at the end of stage M4 (§32.18 row M4), on the pinned nightly `10.99.0-6353-g0ef63a79e8`, every
cargo and kicad-cli run under `heavy.py`, every KiCad run on a scratch copy (`verify-scratch/physics-build/m4/`). The
gate (G) did not run (§32.19 question 1 is the owner's); no design arm and no model-driven board design was started.
The gate harness (`~/pcbc-wt/gate-2026-11`) was moved to the new model and its dry run and the four sheet seeds run.

#### 35.9.1 What was built

Four code commits (`3c5ab9e`, `4e72f8f`, `10f46b6`, `ffa80ea`) and this text.
- **Fixtures** (`3c5ab9e`): `tests/fixtures/parity/record.py` records the pin's `pcb drc --schematic-parity` of 31
  probes (buck or c3_usb kicad-r1, one board edit each, spliced as bytes: `cases.json`); `tests/fixtures/circuit/
  record.py` also records the buck and c3_usb examples' sheets. The testkit writes its circuit as KiCad's export text
  (`Sheet::export`), read back through `netlist::read`, so a stand-in kicad-cli answers with it. `circuit::Mechanical`
  carries its Value, fields and DNP flag.
- **A GAP tolerance** (`4e72f8f`, `pcbc-compile/src/voltage.rs`): a fixed net's `Level {bound, certain}`; a Rail whose
  tol_pct is GAP surely stands at [0, nominal] and has no bound, so every bound that reads it is owed, naming
  `Rail("X", tol_pct=)`. A rating fails on what is surely reached and is not checked on an owed bound; no spacing is
  sized from one. assemble leaves KiCad's lone-pin `unconnected-(…)` nets out of the design (open pins, §32.3.2).
- **Verify and compile on the project** (`10f46b6`): `pcbc_verify::load(circuit, physics)`; fast reads the circuit
  through the project's cache, full takes the arbiter's own export of the bare project file and sheets
  (`Arbiter::circuit`), never the cache. Exact names (`kicad_namer`, `spec_name` and the root-`/` aliases gone).
  Parity against the circuit as the pin compares it (§32.7), held to KiCad's through §32.7's map
  (`verify.parity_differs`). `pcbc.verify/2`. The baseline's refusals and subject rule. The corpus's six physics files
  moved into the corpus; `expected.verify.json` keyed by physics file and regenerated; the arbiter recordings recorded
  again with the pin (`circuit.json`, `circuit.net`). `pcbc verify <project> [--physics F]`,
  `pcbc compile <project> [--physics F] [--write-rules]`.
- **Compile's facts, the moves and twins** (`ffa80ea`): `pair.kicad_unrecognised` (W, `pcbc_compile::kicad_pairs`); a
  rating within the certain number whose bound is owed is not checked (it passed on the certain number);
  `pcbc-stage/tests/kat.rs` moved whole to `pcbc-verify/tests/kat_rules.rs`; the pair control of `mutations.rs` drawn
  on a real sheet (`pair_sheet`); tamper kind 8 reads the class among those KiCad lists; compile's four M4 tests on the
  recorded sheets (`pcbc-compile/tests/sheet.rs`); the judge's `h2h.rs` twin on the corpus physics files
  (`pcbc-judge/tests/h2h_physics.rs`); `expected.verify.json` regenerated for the rating change (c3_usb's four
  global-label boards under `c3_usb.physics.star`: `part.rating_not_checked` 0 → 1, U2's VIN on VBUS's GAP tolerance).

**The gate harness** (`~/pcbc-wt/gate-2026-11`, not a git tree; its state before at `verify-scratch/physics-build/m4/
gate-before/`):
- `spec/pcbc/` holds the six physics files, `buck_reqs.star`, `c3_usb_reqs.star`, the profile and `components/` (the
  corpus's), and `projects/{given,h2h}-{buck,c3_usb}/` (the sheets they are recorded against); the `.star` specs are gone.
- `lib/netlist.py`: kicad-cli's `sch export netlist` run as pcbc runs it (a run directory, the environment cleared),
  read by the harness's own `sx.py`.
- `spec/render_spec.py` reads `pcbc check <project> --physics <file> --json`; `netlist.json` is KiCad's export, and the
  render refuses a sheet whose export is not the h2h SPEC's netlist (all four equal). A Rail renders at its nominal ×
  (1 + tol_pct); a Net stating only a kind is no harness requirement; SW's span and voltage are one statement now
  (two call lines). gate.json's nets, pins and voltages equal S0's on all four boards; the ids are `Net(…)` and
  `Rail(…)`.
- `gate/dryrun.py`: `pcbc verify <project> --physics <file>`; the gate-J1 controls judged with
  `projects/given-c3_usb/`; the pair control with `controls.pair_sheet()` and its physics file, recorded by
  `pcbc spec record`. `gate/score.py` reads `pcbc.verify/2` only, and a land of a part bound to no entry is unchecked.
  `gate/sheet_seeds.py`: the four sheet seeds.
- `tests/test_spec.py` re-pinned (ids, the rails' voltages); `tests/test_mutate.py` gains the unbound-land and
  verify/1 cases. All three harness test files pass.

#### 35.9.2 Measurements

**Fast verify, cache warm** (release, `verify <project> --physics <gate-h2h file> --fast`, five runs each after one that
filled the cache, under one `heavy.py` lock; `timing/fast.py`): wall time, process start included, 26.5–70.0 ms median
and 70.7 ms at most over the 12 corpus boards (buck 26.5–57.7, c3_usb 37.4–70.0); the record's own `total` 20.4–61.0 ms,
of which loading the physics file and library is 12.4–13.4 ms and the circuit read from the cache 1.3–2.9 ms. Every
record says `cached: true`, and the five records of each board are equal apart from `timing_ms`.

**Full verify** is byte-identical apart from `timing_ms` and the run directory on the 12 recordings (two runs each,
`10f46b6`); the dry run's 65 full runs took 1.93 s median, 13.26 s at most.

**Parity** (`tests/fixtures/parity/`, 33 probes on the pin): KiCad matches a footprint by Reference, never by path; one
`footprint_symbol_field_mismatch` per footprint, Description and Datasheet compared, a field only the footprint has
not; one attribute finding per flag; a pad with no net whose pin is the lone `unconnected-(…)` net reported; a pin
whose number no pad carries reported, an NC pin too; a board-only footprint never read; a path off its symbol changes
no open pin's name (`c3_path_nc`), and a pad named by the symbol's uuid is a conflict (`c3_path_nc_uuid_name`).

#### 35.9.3 Acceptance (§32.18 row M4)

| Criterion | Result |
|---|---|
| §32.17's M4 tests | the verify, baseline, CLI and slow tests as listed (`10f46b6`); compile's four (`pcbc-compile/tests/sheet.rs`); the judge's `h2h.rs` twin. Compile's 33 and the judge's 45 board.star twins were open; built at the check (§35.10) |
| `expected.verify.json` regenerated, its diff reviewed, every changed count in §32.11.2's classes | regenerated at `10f46b6` and again for the rating change; the class review (`m4/expected_diff.txt`) put every changed count in a class once five class texts were widened (§35.9.5), the widening made in §32.11.2 |
| Fast ≤ 200 ms per corpus board | 70.7 ms at most, wall, cache warm (§35.9.2) |
| Slow tier 13 of 13, plus tamper kind 8 on 12 boards | 15 of 15: the 13 and the mutations 2 of 2 (`mutations_are_caught_full` 80 runs, `pair_geometry_mutations_are_caught_full` on the real sheet) on `10f46b6` with the pair sheet; tamper kind 8 (no verdict changed on 12 boards, once its assertion read KiCad's class list), `the_parity_probes_are_kicads_answers_today` (33) and the 17 KATs (`kat_rules.rs` 9, `slow.rs` 8) again at `ffa80ea`. The 13 were not re-run at `ffa80ea`, whose changes reach no physics file they run (a rating on an owed bound; the gate files' tolerances are 0) |
| Fast parity equals KiCad's on every recorded project, case by case | `fast_parity_equals_kicads_on_every_recorded_project`: 0 differences on the 12 corpus boards and the 33 probes, more than 200 findings compared; not on real projects (empty and `~` fields, through-hole pads), and compared by (Reference, code) only: fixed at the check (§35.10) |
| Two runs byte-identical apart from `timing_ms` | holds, fast (12 boards × 5) and full (12 recordings) |
| The dry run as §32.12 states | every target on the 8 global-label boards and the controls gets S0's answer (199 of 199, the pair control on a real sheet, the gate-J1 controls with `given/c3_usb`'s sheet); on the 4 pcbc-arm boards the 88 targets listed before the run (`dry-run-m4/predicted_unchecked.json`) are unchecked, none other changes, and no false pass. Totals: 23 of 30 caught paired (S0: 29; the 6 mutants seeded on pcbc arms are unchecked), 0 false passes, 0 false alarms, 87 unchecked (S0: 2) |
| The sheet seeds recorded | 2 of 4 caught, as predicted: `strap_dnp` by `part.rating_volts` on U1.EN (12 V against 7 V), `decoupling_open` by `pin.unbound` on C_MCU_HF; `en_gnd` and `fb_out` missed (§35.9.4) |

#### 35.9.4 The dry run and the sheet seeds

Run from `~/pcbc-wt/gate-2026-11` on `target/release/pcbc` at this stage's last code commit, results in
`gate-2026-11/dry-run-m4/` (`runs.json`, `score.json`, `launch.json`, `against_s0.json`, `sheet_seeds.json`).
- **The oracle's dumps** are S0's: the pin has no Python `pcbnew`, so `dryrun.py --dumps dry-run-s0/boards` reuses
  the dump of each board whose text is byte-identical, and all 53 were (the generator, the corpus and the controls'
  boards are unchanged). Every oracle verdict equals S0's.
- **The mutants:** the same 30 as S0, planned by the oracle's controls.
- **The sheet seeds** (`gate/sheet_seeds.py`): before G no arm's board stands on a given sheet, so each runs on a stand-in
  (§32.12) against its unedited control, recorded so. `en_gnd` renames EN to GND on the board (no copper removed); no
  error is new: the circuit at rest has no fault the derivation sees (a rating is not exceeded at 0 V; M5's
  `circuit.strap`). `fb_out` renames FB to 5V; its new errors (`judge.open`, `verify.unconnected`) are the FB copper
  left apart from 5V's, naming no seeded pin (M5's `circuit.setpoint`). `strap_dnp`'s R_EN_BOT DNP on board and sheet
  leaves R_EN alone between VIN and EN: `part.rating_volts` on U1, `pin_volts_max[EN]`. `decoupling_open` removes 9
  tracks and vias from C_MCU_HF's pads: `pin.unbound` on its two pins.
- **Found by the seeds: the given sheets carry no symbol instances** (§32.12). Every NC pin of `given/c3_usb` is a
  `net_conflict` in the pin's DRC parity (KiCad names the open pin's net by the symbol's uuid in its parity netlist,
  by its Reference in the export), so the c3_usb control and the J1 controls hold `verify.parity_differs` and
  `verify.sch_pcb` errors no board can clear. With instance blocks written into a copy of the sheet both go
  (`m4/instances/`). The finding changes no land answer (no land code), and so no dry-run target.

#### 35.9.5 What differs from §32 and §34, and why (each text fixed in this commit)

- **§32.7**, from the probes: a pad with no net on a lone `unconnected-(…)` pin is reported, not open; Description and
  Datasheet are compared fields; one attribute fact per flag; a mechanical symbol's Value is held. `verify.sch_pcb`
  takes KiCad's severity per finding, and the run copy states `footprint_symbol_field_mismatch` a warning, so the
  severity table (§25.9.3) holds 24 errors where KiCad is milder, not 25.
- **§32.8**: `load` takes the circuit the caller read (fast's cache, full's export), not a project; the arbiter's
  export is of the bare project file and the sheets, before the run copy, whose rules come from that circuit. The
  baseline also refuses a physics file that loads at neither revision, and the regression text's order is stated.
- **§32.9**: a rating within the certain number whose bound is owed is not checked (it passed: `ratings.rs` did need a
  change); `pairs.rs` stays until M8 with pcbc-sch, compile calling its `dp_member`; the pair KAT moves with the rule
  KATs to `kat_rules.rs`.
- **§32.10**: `compile` still takes board.star by extension, until the examples move.
- **§32.11.2**: five classes widened by what the regenerated file showed: each Rail's `tolerance` verdict; the base
  files' pin spacings and U2's VIN rating; the facts of unresolved statements on the pcbc arms; the given-recorded
  gate files' verdicts equal the gate-h2h-land file's, with buck's U1.EN rating; `part.no_3d` and `part.pin_roles`
  following the library.
- **§32.12**: `fb_out` renames three labels, not two; `decoupling_open` removes a wire, a label and a GND symbol; the
  stand-in boards; the given sheets' missing instances.
- **§32.17**: the twins built and open, by row.
- **§34.11.3**: the oracle's dump needs KiCad 10.0.6's Python.
- **§35.7's first item** is closed: fast parity reports the pad as the pin does (above).

#### 35.9.6 Tests

At the stage's last code commit `cargo test --workspace` gives 814 passed, 0 failed, 48 ignored (the ignored are the slow tiers; one is the
worktree's untracked `draw_scale.rs`); `cargo clippy --workspace --all-targets -- -D warnings` is clean;
`every_emitted_code_is_explained` holds both ways (`pair.kicad_unrecognised` added).

New at M4 besides §32.17's list: pcbc-compile `tests/sheet.rs` (`en_at_12v_fails_on_the_h2h_sheet_and_passes_on_the_divider`,
`a_gap_tolerance_judges_ratings_at_the_nominal`, `a_dnp_divider_leg_puts_vin_on_en`,
`a_pair_kicad_does_not_read_as_a_pair_is_stated`), on the pin's recorded exports of `given/buck`, `given/c3_usb` and
buck kicad-r1 (the DNP flag spliced as KiCad exports it); pcbc-judge `tests/h2h_physics.rs` (7); pcbc-verify
`tests/parity.rs` (4) and the moved `tests/kat_rules.rs` (9, slow). Known answers: EN on the divider 12 × 105 / 616 =
2.045 V, by hand, against TI's 7 V; KiCad's own parity for the 33 probes; the raster's and KiCad's answers in the h2h
twin, unchanged from `h2h.rs`.

Teeth: with `judged`'s owed arm restored (pass on the certain number), `a_gap_tolerance_judges_ratings_at_the_nominal`
fails (U1.VIN passes at 12 V); with `kicad_pairs` out of compile, `a_pair_kicad_does_not_read_as_a_pair_is_stated`
fails; with KiCad's class compared whole, tamper kind 8 fails on buck (FB is `Analog,pcbc_tamper`).

#### 35.9.7 Open

- The given sheets' symbol instances, compile's 33 twins and the judge's: closed at the check (§35.10).
- **The oracle's dump on the pin** (§34.11.3): G's arm boards need KiCad 10.0.6's Python or an API-server dump.
- **`en_gnd` and `fb_out`** are caught only by M5's needs (`circuit.strap`, `circuit.setpoint`), as predicted.

### 35.10 The independent check of M4, and what each finding became

Written 2026-11-20 after the independent check of M4 (`3c5ab9e`..`3a62d86`), on the pin, every cargo and kicad-cli run
under `heavy.py`, every KiCad run on a copy (`verify-scratch/physics-build/m4-fix/`). The gate (G) and the design arms
did not run.

| Finding (the check's) | Became |
|---|---|
| Fast parity is not KiCad's on real projects: a through-hole pad's finding (`PTH pad 3 [..] of J1`, no layer) mapped to no code; an empty symbol Datasheet or Description against none on the footprint, and a footprint Datasheet `~` against an empty one, were fast-only `parity.field` (major) | Fixed (`85f7033`). A footprint has a Datasheet and a Description, empty where the board writes none; its Datasheet `~` is empty, any other field `~` is text; §32.7's map reads any pad item. Five probes recorded with the pin are the known answers (`datasheet_absent`, `description_absent`, `datasheet_tilde` report nothing; `description_tilde`, `mpn_tilde` a field), two through-hole ones (`pth_pad_net`, `pth_pad_no_net`) and the buck and c3_usb examples; 42 probes. On copies: ds2-kicad, edge-v1, edge-v2 and the two examples give 0 `verify.parity_differs` in full verify (68, 60, 10, 0 and 28 KiCad findings; §32.7's table) |
| Compile's 33 and the judge's 45 tests have no twin; §32.17 was edited to record it (major; acceptance unmet) | Fixed. Compile: `pcbc-compile/tests/physics.rs`, all 33 (`9cad4ef`). Judge (`3c011f6`): `links_tests.rs`'s 19 cases run on both circuit sources (`links_cases.rs`, `sheet_kit`); `sheet_tests.rs` 19 twins of `tests.rs` on KiCad board text with links inferred; of `tests.rs`'s other 7, two are V4's and V5's on the sheet path (`pcbc-verify/tests/width.rs`) and five test board.star's layout language. Three answers the inferred judge holds otherwise are derived again by hand (§32.17's row). The twins found two defects, fixed: verify gave the judge no `Angles(extra=)` of the physics file (`e15ba79`), and compile named board.star's `NetReq(…)` in every missing input on the sheet path (`9cad4ef`, `Design::net_statement`) |
| The missing symbol instances are wider than `given/`: S0's emit wrote the examples' sheets without them too (major) | Fixed at the emit (`975695e`): the sheet writer writes each symbol's instance and `decompile` requires it; the six S0 sheets written again, each equal to the old with its instance blocks removed, their exports byte-identical, MANIFEST re-pinned. On the pin the examples' parity is blinky 0, buck 0, c3_usb 28, node 24, each a netless pad on an open pin's lone `unconnected-(…)` net (§32.7: the pin reports it, 10.0.6 did not), for M6 (§32.11.1). The corpus's pcbc-arm sheets are the h2h arms' recorded output, pinned by MANIFEST, and are not edited: their KiCad parity is recorded as the pin answers it, and fast's equals it (0 differences) |
| `numbers.limit.source` covers only a requirement's citation and an entry's ratings_source: 81 `judge.sliver`, 3 `judge.tee`, 1 `judge.bend` on the corpus had a required number and no limit (major) | Fixed (`0ed5870`): a Fact carries `limit_source`, set by the judge on every number of its own (each fab limit's cite, the bend's, the owner's tee span and contact resolution, a clearance's source); `every_open_item_with_a_limit_names_its_source` now holds every open item held to a number (§32.8) |
| `full_verify_on_the_corpus_matches_its_recording` fails when kicad-cli is found through PATH's symlink (minor) | Fixed (`68090a3`): `KicadCli::at` names the tool by the file it is (`kicad_cli_is_named_by_the_file_it_is`) |
| `each_probe_is_the_parity_fact_its_edit_makes` skips 5 of 33 probes (minor) | Fixed (`85f7033`): every probe has its answer, a missing one fails |
| The two parities are held by (Reference, code) presence, not by pad or count (minor) | Fixed (`85f7033`): by pad or Reference under each code, by count (`a_disagreement_on_one_pad_is_not_masked_by_another`) |
| §32.11.2's five classes were widened after the regeneration (minor) | Stands as recorded: the widenings were not predicted, and the data agree with each (the check's own reading); §32.11.2 says so. Nothing in the code to change |
| The dry run's "listed before the run" was derived partly from M4's own `expected.verify.json` (minor) | Fixed: `dry-run-m4/predict_unchecked.py` lists the 88 by construction from S0's runs, the arms' recorded exports, the gate files and the entries (a pcbc arm names `/SW` where the gate states `SW`; its parts carry no MPN or footprint), run at 16:39:39Z, `predicted_at.txt`, before the dry run started at 16:39:45Z |
| `decoupling_open`'s catch list counted a `verify.parity_differs` the missing instances made (minor) | Fixed: the instances are written (the c3_usb control's and the seed's runs hold no `verify.parity_differs`), and a method disagreement is no catch in the scoring (`gate/sheet_seeds.py`'s `DISAGREEMENTS`) |
| Divergences from §32 not written back: `pcbc.compile/2`; the regression text's unit; the sheet place's shape; §32.7's map header and its recordings (minor) | `pcbc.compile/2` named in §32.10; the regression text now carries its units (`68090a3`, as §32.8 stated); §32.8's sheet place corrected to what the export allows (`"Symbol U1"`, no position); §32.7's header is the pin's and its rows the probes' |

**Measured after the fixes** (the workspace at this commit, release build of `0fb5a24`):
- `cargo test --workspace`: 891 passed, 0 failed, 48 ignored (814 before: the twins 71, parity 2, the instances 2,
  the tool's path 1, the angles 1); `cargo clippy --workspace --all-targets -- -D warnings` clean;
  `every_emitted_code_is_explained` holds both ways.
- Fast verify, cache warm, the 12 corpus boards under their gate and base physics files: 25.9–70.5 ms median, 70.7 ms
  at most, wall, process start included; every warm record `cached: true` and the five equal apart from `timing_ms`
  (the check's `timing.py`).
- Slow tier on the pin (`cargo test -p pcbc-verify -p pcbc-ext -p pcbc-cli -p pcbc-kicad -- --ignored`, PCBC_KICAD_CLI
  the app's binary): `slow.rs` 15 of 15 (the 13, tamper kind 8, the 42 probes live), mutations 2 of 2, `kat_rules.rs`
  9 of 9, the circuit recordings 2 of 2, the boardless project 1 of 1.
- The dry run again on `0fb5a24`'s binary (`gate-2026-11/dry-run-m4/`, S0's dumps reused): 199 of 199 targets S0's
  answer, the 88 predicted targets unchecked and no other, 0 unpredicted, 0 false passes; 23 of 30 caught paired, 0
  false alarms, 87 unchecked. The gate-J1 control on kicad-r1 has 351 errors where it had 379: the 28 open-pin
  conflicts the instances removed.
- The sheet seeds again: 2 of 4 as predicted (`strap_dnp` by `part.rating_volts` on U1.EN, `decoupling_open` by
  `pin.unbound` on C_MCU_HF alone); `en_gnd` and `fb_out` for M5.
- The harness's own tests (`test_spec`, `test_mutate`, `judge/test_fixes`) pass.

**Open** (unchanged by the check): G's arm boards need KiCad 10.0.6's Python or an API-server dump for the oracle
(§34.11.3); `en_gnd` and `fb_out` wait for M5's needs; the examples' netless open-pin pads wait for M6; the pin's ERC
`unannotated` on C_BOOT and C_3V3_HF (KiCad's own save too) stops `tools/emit_projects.py`, which goes at M8.

## 36. Stages R and E as built

§36.1-§36.7 are stage R, KiCad's rules from the physics file in the owner's namespace; §36.8-§36.13 are stage E, the
physics file's rows and its writers.

Written 2026-11-20 at the end of stage R (§34.11.1 row R; §34.4.2, §34.5, §34.6; code `4db1bf4`), on the pinned nightly
`10.99.0-6353-g0ef63a79e8`, every cargo and kicad-cli run under `heavy.py`, every KiCad run on a scratch copy
(`verify-scratch/physics-build/r/`; MaD_Edge's project copied there, the owner's own read only). The gate (G) did not
run (§32.19 question 1 is the owner's); no design arm and no model-driven board design was started. The live API probe's
findings bind it (§34.15): no `SetCustomDesignRules`, no exclusion pushed through the API; R makes no API call at all.

### 36.1 What was built

- **pcbc-ext.** `record::own_dir` makes `<project>/.pcbc/` with `.gitignore` holding `*`, and every writer under it
  takes it (the circuit's cache, `replace_whole`, `keep_ok`, `rules.last`). `project::kicad_locks` probes
  `~<stem>.kicad_pro.lck`, `.kicad_pcb.lck` and `.kicad_sch.lck` as KiCad's `LOCKFILE::Inspect` does: open, `try_lock`
  (std's, an `flock` with `LOCK_NB`), release.
- **pcbc-check.** `closure::closure`: sha-256 over `<name> <sha-256>` lines, in name order, of every file the physics
  file's load and its part library read, and the list. The canary carries its first 12 digits; E's `spec show` gives it.
- **pcbc-kicad.** `dru::rule_text`, one rule's text, a double quote in a name escaped.
- **pcbc-verify.**
  - `rules`: every rule named `pcbc <what>: <constraint> [<source>]`; the composition of the net rules is verify's own
    (`pcbc_judge::dru::net_rules` stays for pcbc-stage until M8); the block (`block`, `split`, `state`, `into_file`,
    `outside`, `run_file`); `RulesFor::Project(&Owner)` (as fixed by the R check, §36.7: `owner_rules`, `for_owner`,
    the fab's copper floor as a rule), in which each rule is followed by what keeps it from lowering his classes, board
    minimum and rules, and the 0 mm rule for a part's own pads is left out; drift on the block alone, by
    (name, constraint, layer, condition, severity).
  - `canary`: `Canary::of` (the counts, the regions not drawn, the closure) and its rule; detection by `pcbc canary:`.
  - `under`: `areas` and `area_facts` (`under.area`, W) for each `Under` a rule area can hold.
  - `project`: `namespace` (the `pcbc:*` classes and patterns, laxer minimums and severities raised, each a `Write`),
    `owner_classes`, the pin's default project compiled in (`include_str!` of `tests/fixtures/kicad-default.kicad_pro`)
    in place of a hand-copied `Default` class; `drift` is the writes compile would make, and the exclusions.
  - `full`: drift narrowed; `under.area` in both modes; `rules_outside` in `pcbc.verify/2`; the arbiter's
    `Kicad::find` takes `KicadCli::find_pinned`.
  - `kicad`: a clearance finding's numbers read after the rule's name (the last `clearance … mm`).
- **pcbc-cli.** `compile --write-rules` writes the block (and `.pcbc/rules.last`), the `.kicad_pro` namespace unless a
  KiCad lock is held (`project.open_in_kicad`), `.pcbc/compile/limits.md`; only files that change, each through
  `replace_whole`. Its JSON adds `closure`, `canary`, `block`, `rules_outside` and `project_writes`.
- **Codes:** `rules.block_changed` (W), `under.area` (W), `project.open_in_kicad` (W); `arbiter.no_kicad`,
  `arbiter.rules_differ` and `arbiter.setting_differs` restated.
- **Recordings:** the fast tier's arbiter recordings recorded again with the pin (`PCBC_RECORD=1
  full_verify_on_the_corpus_matches_its_recording`, 72 s), since the run copy's rules file changed (names, the canary,
  the block); every DRC finding but the canary's name, every ERC finding, export and refill as before but for KiCad's
  date and run directory. `expected.verify.json` regenerated and MANIFEST re-pinned (§36.3).

### 36.2 Acceptance (§34.11.1 row R), on the pin

| Item | Result |
|---|---|
| 1. On the 12 corpus copies the pin's DRC under the written rules reproduces §34.4.2: V2 12/12, angles 12/12, the antenna area on every board where verify judges it, with the area drawn from `under.area`'s corners | after the R check (§36.7), `r-fix/drc12/measure.py` (DRC of the copy as the arm left it, compile, the area drawn from the fact's corners, compile again, fast verify, `kicad-cli pcb drc` as the DRC button runs it). Angles 12/12, counts equal (1, 2, 0, 0, 0, 0 / 9, 3, 14, 8, 0, 0). V2 12/12: J1's two GND/VBUS pairs on the four c3 boards whose J1 verify judges, by `pcbc pins of one part on GND and VBUS` alone, and no other pair; none on buck or the two c3 pcbc arms, where verify finds none. The antenna area: 4/4 where verify judges it (limits-r1: 2 markers, fail; kicad-r1, kicad-r2, limits-r2: pass, none); on the two pcbc arms verify leaves it not checked since M4 (U1 binds no entry), so there is no verdict to agree with, and KiCad gives pcbc-r2 1 marker and pcbc-r1 none, the answers verify gave at S0. The item's "6/6" predates M4 and is now worded on the boards verify judges (§34.11.1) |
| 2. A seeded Rail whose voltage needs more than 0.127 mm gets its clearance rule, and a seeded gap under it is caught with no false alarm elsewhere | `r/rail/seed.py`: buck kicad-r1, VIN at 48 V on a coated board (IPC-2221C B5, 31-50 V: 0.13 mm), the owner class Power at 0.1 mm. The block holds the Rail's class-pair rules at 0.13 mm (`pcbc EN, Rail(VIN) to GND: clearance>=0.13mm [… column B5 … row 30-50 V …]`, and to `Rail(5V), FB`, `Net(BOOT)`, `Net(SW)`, each with its pads rule); none raises a marker on the board; a GND track 0.129 mm edge to edge from a VIN track gives one new finding, that rule's (0.1300 mm; actual 0.1290 mm), on the two tracks, and nothing else changes (58 → 59 findings); under the gate's 12 V file the same seed gives none |
| 3. No pcbc-named rule raises a marker on a requirement verify passes | after the R check (§36.7), on all 12: every clearance pair flagged after compile and not by the arm's own setup before is a GND/VBUS pair of J1 that verify fails (`part.pin_spacing`); the other pcbc markers are the canary, the fab's silk rules and the angles, each on what verify also reports or a fab limit. Seeded (every class of each arm raised 0.1 mm): the owner's own DRC flags 811 gaps, all still flagged after compile, and the new markers are again only J1's GND/VBUS pairs. The first R build failed this item (c3 limits-r1 and r2: J1's CC2/VBUS, held at the class Power's 0.2 mm, which the arm's own rule relaxes), and its check counted only the requirement rules |
| 4. Every pcbc rule's DRC message contains its source text | holds: 424 markers of pcbc rules on the 12 copies, each printing its rule's whole name, whose bracket is the rule's source; the longest name 411 characters |
| 5. The canary's message carries the right counts and hash on all 12, and changes when the closure does | fired once on each copy, its printed name equal to compile's and to a count made again from the record in Python (buck 1 of 10, c3_usb 8 of 16 with the area drawn, 0 GAP, the closure's 12 digits); `the_canary_changes_when_the_closure_does` (a comment added to the ESP32 entry's part.star changes the hash and no count) |
| 6. With `~<stem>.kicad_pro.lck` held by another process, and again with only the board lock held, compile leaves `.kicad_pro` byte-equal and reports `project.open_in_kicad`; a lock file no process holds changes nothing | `an_open_projects_settings_are_left_alone` (the test process holds each lock while the `pcbc` process runs: byte-equal, one `project.open_in_kicad` naming the lock and the 30 writes not made, the block written; the lock file released: written, no warning); `a_lock_counts_while_it_is_held`. Against KiCad itself (`r/lock/probe.py`): `kicad-cli api-server` started on a copy of buck kicad-r2's project holds `~buck.kicad_pro.lck` (an `flock`, probed from Python), and compile then writes the block and `limits.md`, leaves the `.kicad_pro` byte-equal and says `project.open_in_kicad` with its 30 writes; after SIGTERM (rc 0) the lock file is gone and compile writes the `.kicad_pro` |
| 7. A kicad-cli that reports another version gives `arbiter.no_kicad` in full mode | `an_unpinned_kicad_is_no_arbiter`: a stand-in reporting 10.0.6 gives `arbiter.no_kicad` with `ext.unpinned`'s message, and the arbiter's verdicts not checked |
| 8. On a copy of `MaD_Edge.kicad_pro` (closed), after `compile --write-rules`, his classes, patterns, exclusions, severities no laxer and the five unowned minimums value-equal, every other change in `project_writes` | `r/edge/measure.py` on a copy of `Hardware/EdgeBoard/KiCad` with a DRC and an ERC exclusion seeded and `spec init`'s physics file (jlcpcb_2l_1oz) plus a Path with current on +5V: `Power` and `Default` value-equal, all 23 patterns kept, both exclusions and the whole `erc` section equal, every severity not written equal and every one written laxer before, `min_connection`, `min_groove_width`, `min_microvia_diameter`, `min_microvia_drill` and `min_resolved_spokes` equal; the 30 writes (7 minimums, 23 severities) rebuild the file from the original exactly. No `pcbc:*` class is written there: init's physics leaves 181 nets without a voltage, so compile derives no width (`net.volts_not_derived`); the class beside an owner pattern that is the bare net name is held by item 11 and `compile_writes_only_its_namespace_into_an_owners_project` (`SW` and `5V` his, `^SW$` pcbc's) |
| 9. A rule hand-added outside the block survives byte-equal; a reverted block and a hand edit inside each give `rules.block_changed` and are rewritten | `rules_outside_the_block_survive_and_a_changed_block_is_rewritten` (rules before and after the block kept byte for byte, the block moved last; the older block written back over a later one, and an edge clearance edited inside, each one `rules.block_changed` and the file the last write's again); the block's unit tests |
| 10. Canary cases: the Under region drawn at the pose counted; deleted, and the part moved 1 mm, named unchecked; part proving, ratings and circuit needs named | `the_canary_counts_an_under_region_only_with_its_area_at_the_pose` on c3_usb kicad-r1 (corners by hand from U1 at (112.5, 91)): drawn, 8 of 16 and no `under.area`; no area, U1 moved 1 mm, an area letting pads in, an area 1 mm off, an area 0.01 mm off: 7 of 16, `Under not drawn: U1`, and `under.area` with the corners to draw |
| 11. A `pcbc:<net>` class and an owner class on one net: which width the router and DRC take recorded; a `pcbc:*` priority below every owner class's wins; on a bare-name owner pattern compile's own text matches only that net and leaves his | `r/nc/probe.py` on the pin (§34.5): priority -1 wins (28 markers at its 1 mm), 100 loses; `^SW$` matches SW, `^S$` and `^S` nothing; the owner's `SW → Switch` untouched. KiCad's DRC takes no class's track width; the router's is a GUI question, P1's checklist (not run: no GUI) |
| 12. A fresh run on a project in a git repository leaves `git status --porcelain` empty apart from files the owner wrote | `pcbc_leaves_git_status_clean_but_for_what_it_was_asked_to_write`: after fast verify, check and compile, status empty (the cache and the record under the self-ignoring `.pcbc/`); after `compile --write-rules`, exactly ` M buck.kicad_dru` and ` M buck.kicad_pro`, the two project files the owner asked compile to write |
| Green | `cargo test --workspace` 907 passed, 0 failed, 48 ignored (one the untracked `draw_scale.rs`); `cargo clippy --workspace --all-targets -- -D warnings` clean; `every_emitted_code_is_explained` holds both ways. Slow tier on the pin (`cargo test -p pcbc-verify -p pcbc-ext -p pcbc-cli -p pcbc-kicad -- --ignored`, the app's kicad-cli): `slow.rs` 15 of 15 (the tampers 80 of 80 with the narrowed drift, the 42 parity probes, tamper kind 8), mutations 2 of 2, `kat_rules.rs` 9 of 9, the circuit recordings 2 of 2, the CLI's two |

### 36.3 What changed in the records

`expected.verify.json` regenerated (`PCBC_EXPECT=1`) and its diff reviewed: no verdict changed on any board under any
physics file. Two counts moved, each by stage R's design: `arbiter.setting_differs` went from one fact per owned key
whose value differed (5-7 a board) to one per write compile would make (18-34: the `pcbc:*` classes and patterns,
and each check the policy makes an error where the project holds it milder, at most 24 a board, one fact each);
`under.area` is new, one on each c3_usb board under the two gate files, whose Under is the antenna region and whose
boards draw no `pcbc Under U1` area. MANIFEST re-pinned for the 12 files.

### 36.4 What differs from §34 and §32, and why (each text fixed in this commit)

- **A compiled rule lowers nothing the owner's project holds** (§34.5, new; as fixed by the R check, §36.7): KiCad
  lets a custom rule replace a class's clearance, the board minimum and his own rules, lower or higher, so the block
  restates each of those that asks more after each rule, and states the fab's copper floor as a rule of its own. The
  0 mm rule for a part's own pads is not written into his project. §25.9.3 and §34.5 say so.
- **The pattern text is `^<net>$`** (§34.5 left it to R): KiCad anchors a class pattern as a regular expression and as
  a wildcard, measured.
- **A `pcbc:*` class's priority is one below the least of 0 and his classes'**, and it states only its track width.
- **No migration of an older whole-file `.kicad_dru`** (§34.5 had one): none of the owner's projects has a
  `.kicad_dru`; the corpus's 11 older-form files are the h2h arms' own, so every file is read alike, its rules the
  owner's (§34.5 fixed by the R check to say the corpus's files are that older form).
- **A changed block is one whose text is not its sha's, *or* whose sha is not the last write's** (§34.5 said "neither
  … nor", which a block written back whole, self-consistent, would pass); with no record of the last write, a
  self-consistent block is compile's.
- **The canary's counts are defined** (§34.4.2): a requirement counts only when every verdict compile gives it is of a
  property KiCad's DRC checks; a Rail never does (its IR-drop tolerance).
- **The closure is the load's and the library's reads** (§34.3.3 named the window's shown part.star files): R needs it
  before E's `spec show`, and every file a verdict can come from is read by the load or the library.
- **`limits.md` moves to `.pcbc/compile/`** (§32.9, §25.12): the owner's directory holds only what he asked for.
- **`project.open_in_kicad` only when a write was due**, and the `.kicad_dru` is written either way.
- **The antenna area is 4/4 judged, not 6/6** (§34.4.2): the pcbc arms' U1 binds no entry since M4.
- **The V2 rule is named `pcbc pins of one part on <a> and <b>`**, and the rules file's banner is gone: the block's
  delimiters and the names say what each rule is.

### 36.5 Tests

New: pcbc-ext `a_lock_counts_while_it_is_held`; pcbc-check `the_closure_hashes_every_file_read_by_name`; pcbc-verify
`the_canary_names_what_kicad_does_not_check`, `a_rule_reads_as_one_tuple_whatever_its_spelling`,
`a_rule_is_named_for_what_it_holds_and_its_source`, `the_block_goes_last_and_keeps_every_byte_outside_it`,
`a_changed_block_is_known_by_its_sha_and_the_last_write`, `drift_compares_the_block_alone`,
`a_clearance_rule_never_lowers_an_owner_class`, `the_default_class_is_kicads` (on the compiled-in project), and
`tests/namespace.rs` (`compile_writes_only_its_namespace_into_an_owners_project`,
`pcbc_patterns_never_take_an_owners_text_and_stale_classes_go`,
`the_canary_counts_an_under_region_only_with_its_area_at_the_pose`, `the_canary_changes_when_the_closure_does`);
pcbc-cli `an_open_projects_settings_are_left_alone`, `rules_outside_the_block_survive_and_a_changed_block_is_rewritten`,
`pcbc_leaves_git_status_clean_but_for_what_it_was_asked_to_write`, `an_unpinned_kicad_is_no_arbiter`. Changed:
`compile_writes_rules_that_leave_no_drift` (the block after the arm's own rules, byte for byte; a second compile writes
neither project file), `the_canary_heads_every_compiled_rules_file`, the DRC read-back tests (a name holding
"clearance"), the tampers' facts (a rule outside the block is `rules_outside`; a shrunk owner class is his, no drift).
Known answers by hand: the eight raised minimums from the corpus profile's numbers, the 25 severities from the
severity table's own list of checks the pin holds milder, the antenna corners from U1's pose, the closure's sha from its
lines.

### 36.6 Open

- **The router's width** from a `pcbc:*` class composed with his (item 11): GUI, P1.
- **A `pcbc:*` class on MaD_Edge** waits for a physics file with its voltages (init leaves 181 nets owed).
- **The Under area is drawn by hand or by the model** from `under.area`'s corners; pcbc writes no board object.
- **Where restating the owner's project is not exact** (§34.5), each errs above his number, never below it, except the
  last: a rule of his on one layer stands in no "where no later rule matches" term; a class's pair gap is taken from
  the class that governs the net's clearance, where KiCad takes it from the constituent that states a gap; and a rule
  of his at warning or ignore is not restated, so where the physics asks less than it, his warning gives way to the
  physics' error at the physics' number. No corpus or owner project has any of the three.
- **Two canary spellings until M8**: `pcbc_kicad::dru::CANARY` (`pcbc_canary`) is pcbc-stage's and the KAT harness's;
  the block's is `pcbc canary:`. Verify detects only the second, so an older file's `pcbc_canary` is never mistaken
  for the block's.

### 36.7 The independent check of R, and what each finding became

The check (`verify-scratch/physics-build/r-check/`) found two majors and eight minors and three acceptance items unmet
(1, 3, and "green" by its own measure met). Each was reproduced first (`verify-scratch/physics-build/r-fix/`), then
fixed with a test that fails before and passes after:

| Finding | Reproduced | Became |
|---|---|---|
| The block lowers a stricter rule the owner wrote outside it (major) | `r-fix/ownerrule/run.py`: buck kicad-r1 with his `owner VIN wide` (0.6 mm): 33 markers before compile, 18 after | Fixed (§34.5): each block rule is followed by his stricter rules of its constraint, each stated either way round on the items both match and only where no later rule of his matches; measured 33 before, 33 after (15 copper to copper, 12 pad to track, 4 pads of two parts, 2 pins of one part, each `in the owner's rule owner VIN wide`). Along the way three more ways the block lowered his project were measured and closed: his board minimum, which a rule also replaces (`r-fix/sym/floor.py`), so the fab's copper floor became a block rule and his higher minimum a restatement; a net in two of his classes, which `hasNetclass` held to the stricter (the c3 pcbc arms: 5 and 11 false alarms on USB_DN/USB_DP at Default's 0.16 mm where USB governs), now held only by the class of least priority (`makeEffectiveNetclass`); and a class's pair gap under its clearance (limits-r2: 15 false alarms at USB's 0.155 mm on the coupled USB pair, which KiCad holds at 0.127 mm), now restated on coupled pairs at the gap. Tests: `a_compiled_rule_never_lowers_an_owner_rule`, `a_clearance_rule_never_lowers_an_owner_class` (rewritten), `a_condition_is_matched_either_way_round`, `an_owner_condition_is_restated_as_written`, `the_owners_classes_are_read_as_kicad_holds_them`, and on the pin `kat_a_compiled_rule_lowers_nothing_of_the_owners` (his rule, his class, two classes on one net, his board minimum: each replaced by the floor rule as written, held under it as his project takes it) |
| Items 1 and 3 fail: J1's CC2/VBUS flagged at the class Power's 0.2 mm on c3 limits-r1 and r2 (major) | `r-fix/drc/run.py` c3 limits-r1: 3 J1 markers against verify's 2 | Fixed by the row above: the arm's own `pads_of_one_footprint` governs J1's pads in his project, so the class is not restated there; `r-fix/drc12/`: V2 12/12, item 3 on all 12 and on the seeded classes (811 of 811 of his findings kept, no new marker but J1's GND/VBUS) |
| A block with no end line swallows the owner's rules after it | `rules_outside_the_block_survive_and_a_changed_block_is_rewritten`'s new case, failing on the first build (the rule after the begin line deleted) | Fixed: `Split::Open`, `BlockState::Open`; compile writes no `.kicad_dru` and reports `rules.block_open` (E, new); drift says the block has no end line. Tests: `a_block_with_no_end_line_is_open`, the CLI case (every byte kept, `.pcbc/rules.last` kept) |
| The canary's hash and counts are checked only against the code | the builder's recount took the hash from compile's JSON | Fixed: `r-fix/closure/recompute.py` recomputes both gate files' closures outside pcbc (each file's own bytes, 49 of 129 names; 0 differ from the read log): buck `79a84e220dcb`, c3_usb `4772e9232306`; `the_canary_states_its_counts_and_the_closure` asserts both canaries whole against those and the counts by hand (buck: Net(BOOT) alone of 10), and `the_canary_changes_when_the_closure_does` starts from the recorded c3_usb value |
| The lock probe takes any `try_lock` error as free; an unreadable `.pcbc/rules.last` is "no record" | by reading the code against KiCad's `LOCKFILE` | Fixed: where the filesystem takes no lock the file's existence is the lock, as KiCad decides there (`held`, `a_lock_file_on_a_filesystem_that_cannot_lock_is_held`); an unreadable record is `load.read` (E) and nothing is written (`an_unreadable_record_of_the_last_write_is_a_fact`) |
| `AREA_TOLERANCE_MM` (0.05 mm) is labelled an owner preference with no owner source, and lets KiCad pass copper in a band verify fails | `the_canary_counts_an_under_region_only_with_its_area_at_the_pose` with an area 0.01 mm off: counted on the first build | Fixed: no tolerance; the area counts only when its corners are the region's at the pose on KiCad's integer nanometres, which the fact's printed corners give exactly (the new 0.01 mm case) |
| The canary counts Net clearances held only by a minimum the skipped `.kicad_pro` write would raise | by reading: `kicad_checks` had no input saying whether the floor was written, and buck's Net(BOOT) is held at the 0.127 mm floor alone; and measured worse: the board minimum is no floor under a rule of his at all (`r-fix/sym/floor.py`: a 0.01 mm rule on VIN removed the 29 markers a 0.6 mm minimum gave) | Fixed by design: the floor is a block rule (`copper to copper`, `pad to track`), measured to hold whatever his minimum (a rule replaces it, `r-fix/sym/floor.py`), so the count does not hang on the write; `an_open_projects_settings_are_left_alone` sets the minimum to 0, holds the lock, and finds the block and the canary (1 of 10) equal to the unlocked run's |
| §25.12 not written back; two canary spellings | by reading | §25.12 fixed (no banner; the namespace); the two spellings are §36.6's, until M8 removes pcbc-stage |
| §34.5 says no project holds compile's older whole-file form | the corpus's 11 `# Generated by pcbc` files | Text fixed (§34.5, §36.4): they are the arms' own rules, read as such; their `pcbc_canary` fires under its own name, which verify's `pcbc canary:` detection never matches. No code: migrating a form no owner project has would be a layer for the corpus alone |
| Drift no longer reports a loosening rule outside the block, or a shrunk owner class | `mutations.rs` | Not a defect, by §34.5's design, and narrower than it was: the block now restates whatever his project holds above the physics, so a rule outside it lowers nothing the physics asks in KiCad's editor (the KAT, and the seeded run), only his own setup, which is his; a change to his rules or classes changes the compiled block, and so is `arbiter.rules_differ` against the one written; the arbiter's copy is whole, so no verdict changes (slow tier's tampers) |
| Item 1's antenna area 4/4, not 6/6 | the builder disclosed it | Not R's: since M4 verify does not judge U1 on the two pcbc arms (`part.unbound`), so there is no verdict to agree with; KiCad's answers there are verify's S0 answers. §34.11.1's item now says "every board where verify judges it" |

After the fixes: `cargo test --workspace` 915 passed, 0 failed, 49 ignored; `cargo clippy --workspace --all-targets -- -D warnings` clean; `every_emitted_code_is_explained` holds both ways (`rules.block_open` new); slow tier on the pin (`cargo test -p pcbc-verify -p pcbc-ext -p pcbc-cli -p pcbc-kicad -- --ignored`, 505 s): `slow.rs` 15 of 15 (the tampers with the composed block), mutations 2 of 2, `kat_rules.rs` 10 of 10 (the new `kat_a_compiled_rule_lowers_nothing_of_the_owners` among them), the circuit recordings 2 of 2, the CLI's two. The arbiter's recordings and `expected.verify.json` are unchanged: the run copy's rules are not composed. Item 8 again on a fresh MaD_Edge copy (`r-fix/edge/`): every check as §36.2, 30 writes; its own DRC flags no clearance before or after compile.

### 36.8 Stage E as built: the physics file's rows and its writers

Written 2026-11-20 at the end of stage E (§34.11.1 row E; §34.3.3, §34.3.4, ra §32.1, §32.2.5, §32.2.7), on the pinned
nightly `10.99.0-6353-g0ef63a79e8`, every cargo and kicad-cli run under `heavy.py`, every run on a scratch copy
(`verify-scratch/physics-build/stage-e/`). The gate (G) did not run; no design arm and no model-driven board design was
started. E makes no KiCad API call: it is the CLI the window (P2) will run.

What was built:
- **pcbc-model.** `cite`: a `source=` text taken apart as ra §32.2.5 now states it (`Cite::read`, `Cite::field`,
  `superseded`): the statement's part, then one segment per field, a segment starting at the text's start or after a
  `;` at one of the statement's named fields and a colon and running to the next; a field is cited by its last segment,
  else by the statement's part, and an empty segment cites nothing. `Physics::statements`: every net, requirement and
  board statement call as evaluated (its place, the calls that built it, the fields it wrote, its evaluated `source=`),
  whether or not it bound. The three `edit.*` codes; `spec.no_source` restated per field.
- **pcbc-lang.** The load records each statement call (`ctx`); a number's source is its field's citation
  (`build::written`), so `spec.no_source` names each field `source=` does not cite, a Board field's `board.no_source`
  the same. `load_physics_text`: a text loaded as the file at a path would load, without reading or writing it.
  `edit` (ra §32.2.7): each top-level call with its arguments (extent, value extent with its parentheses, form,
  operands, each string literal's text and whether its bytes are its text); `set_field` (a field's value and §34.3.4's
  citation rule, in place where the citation stands in literal text); `append_statement`; `cut` (the statement and its
  line; draw and rip's `remove_statements` is it); `literal` and `value_to_write` (a value written is one literal);
  `quoted`; `splice_all`.
- **pcbc-cli.** `pcbc spec show`, `set`, `add` and `remove` (`src/spec.rs`), as §34.3.3 and §34.3.4 now state them:
  rows from `Physics::statements`, each with its ids, place, fields (the table's schema for each, its state, the text
  written, the model's number, its citation, `no_source` as check reports it, whether it is editable and why not),
  the scope (`--nets`, `--pads REF:NUMBER`, `--parts`), `closure`, `editable`, `kicad_rules` and `circuit`; every
  write against `--expect`, loaded and checked against the circuit before it is written, written whole, its new closure,
  place and ids printed. The CLI tests' harness moved to `tests/common/` for `project.rs` and `spec.rs`.

### 36.9 Acceptance (§34.11.1 row E)

| Item | Result |
|---|---|
| 1. On appendix A.1-A.4, every Required or GAP field can be set with a citation, including A.1's `tol_pct = GAP` under an expression `source=` | `every_required_or_gap_field_of_appendix_a_is_set_with_a_citation`, on the four files as §32.A writes them (read from this document), each on its kicad-r1 sheet: 35 fields (8, 9, 8 and 10, counted by hand from §32.A), each set with its own citation, one write after another; all 35 written. 31 are set to another value; the four Boards' `fab` are set to the profile they hold, the one the corpus has (another would need a binding the file does not load), so those four writes give the field its own citation and change no value. A.1's VIN `tol_pct = GAP` under `_S + "item 2 …"` becomes `tol_pct = 5`, its citation `; tol_pct: …` at the end of the expression's last literal |
| 2. `set` to a new value and back, with the same citation, gives the original bytes | `a_value_set_away_and_back_with_its_citation_gives_the_original_bytes`: every field of the four files written as a number, a kind or a GAP, 59 in all (11, 18, 10 and 20, counted by hand from §32.A), each set away with `--cite away` and back with the citation `show` gave it before (its own segment's text, the statement's part, or none; a GAP takes none): each gives the file's original bytes, whether the field was cited by its own literal segment, by the statement's part (A.2's VIN nominal), by a segment standing in a name (A.2's and A.4's Rail `tol_pct` through `_GATE_V`, the Paths' `temp_rise_c` through `_RISE`) or by nothing (A.2's EN kind). Also A.2's Under body, a list, and EN's volts, absent, set with a citation and taken out again. The rule that makes it hold is §34.3.4's: a citation equal to what would cite the field once its own literal segments are cut cuts them (fixed after the check, §36.14) |
| 3. Every write is byte-equal outside its extent | each of item 1's 35 writes against the call's extent before it (the bytes before it equal, the bytes after it equal); `add_and_remove_change_one_statement` (an add is the old file and the new statement on its own line after a blank, a remove is the old file without the statement's line); the edit unit tests, each answer written out by hand |
| 4. `show` after `set` returns the value and the new citation | item 1's test, after each of the 35: the field's state `set`, its text the value written, its citation `own` with the new text, and the closure the write printed |
| 5. A value changed without `--cite` loses its segment and shows `spec.no_source` in `show` and in `pcbc check` | `a_value_changed_without_a_citation_shows_no_source`: A.2's SW `volts` (its own literal segment, cut, an empty `; volts:` in its place) and A.1's VIN `nominal` (cited by the statement's part, an empty `; nominal:` appended): each the one `spec.no_source` in show and in check, on its id with that field alone |
| 6. On the corpus's helper-form files every field is read-only with its helper named, and `editable` is 0 | `a_helper_form_file_is_read_only` on all six: 0 of 84, 95 and 95 (the three buck files), 0 of 90, 107 and 107 (c3_usb), every row naming `buck()` or `c3_usb()` at line 4 of the top file. The counts equal the flat files' (A.1 84, A.2 95, A.3 90, A.4 107), which state the same |
| 7. One test per refusal | stale `--expect` (`a_stale_expect_is_a_conflict`); a stale `--expect` from an edit to a loaded file only (`an_edit_to_a_loaded_file_makes_the_expect_stale`: a comment added to `h2h_2026_11.star`); a helper-built statement and a loaded file (`a_built_statement_is_not_literal`: `grounds()` in the top file, `buck()` from `buck_reqs.star`); an expression value and a citation inside `_S` (`an_expression_value_or_a_citation_in_a_name_is_not_literal`; with `--cite` the value is set and the old one superseded); a value giving `lang.type` and a station on another net (`an_edit_that_adds_an_error_is_invalid`, with a removed net statement's `net.unstated`, a field the statement does not take, with and without `--cite`, a citation naming another field); and, after the check (§36.14), a value to write that is not one literal (`a_value_to_write_must_be_a_literal`: a call, a name, an expression, two values, by `set` and `add`), an unknown id and a top file that does not parse (`an_unknown_id_or_a_file_that_does_not_parse_is_refused`); a verb whose `--expect` predates an owner window write (`a_write_predating_an_owner_write_is_refused`: the owner's write stands). Each leaves the file byte-equal |
| 8. Each verb ≤ 50 ms per corpus file, release, cache warm; ≤ 1.5 s cold | `stage-e/timing.py` (release, the pinned kicad-cli, median of 11, load average 5-9) on the four appendix files and the six helper-form files: show 17.9-20.2 ms, set 18.3-20.2, add 18.4-20.3, remove 18.4-20.2, a refused set 16.9-18.8. Cold (the project's `.pcbc/` removed, so KiCad exports the sheet): 0.40-0.45 s in 21 of 22 runs (show, and a set refused on its closure, after the export); the first run of the session took 2.6 s, KiCad's own first launch (its frameworks read from disk), not pcbc's work, which the 21 others bound |
| Green | `cargo test --workspace` 937 passed, 0 failed, 49 ignored; `cargo clippy --workspace --all-targets -- -D warnings` clean; `every_emitted_code_is_explained` holds both ways (`edit.conflict`, `edit.not_literal`, `edit.invalid` new). Slow tier on the pin (`cargo test -p pcbc-verify -p pcbc-ext -p pcbc-cli -p pcbc-kicad -- --ignored`, the app's kicad-cli): `slow.rs` 15 of 15, mutations 2 of 2, `kat_rules.rs` 10 of 10, the circuit recordings 2 of 2, the CLI's two; the per-field citation changes no record. Teeth (`stage-e/mutate.py`): each of eight mutations caught (no segment cut, no empty segment, no closure check, owed facts refused, a built statement editable, the statement's citation for every field, no check after the splice, a citation appended where it could be replaced) |

### 36.10 What differs from §34 and §32, and why (each text fixed in this commit)

- **A field's citation is defined exactly** (ra §32.2.5, §34.3.3): §34.3.3 said "a field with a value and no segment
  shows `spec.no_source`", which, read as written, would flag almost every number of appendix A, each cited by its
  statement's part. The rule is the last own segment, else the statement's part; `spec.no_source` names each field
  neither cites. No corpus record changed: every corpus number is cited by one or the other.
- **Dropping a citation writes an empty segment** (§34.3.4): cutting a field's segment cannot uncite a value its
  statement's part also cites (A.1's `nominal`), and the part cannot be cut (it cites the other fields). So the drop
  cuts the field's segments and, where the part would still cite the new value, writes `; field:`, which cites nothing.
  A GAP or a removed field gets no empty segment: it has no number.
- **A new citation goes at the end of the expression's last literal** where the expression ends in one (`_S + "item
  2 …; tol_pct: …"`), else as one more operand, parenthesising a conditional first; §34.3.4 named only the operand.
- **A segment to cut is found by placing each literal operand in the evaluated text**, in order, one after a name
  placed where its text occurs once; a segment reaching into a name or a call is `edit.not_literal`, as designed.
- **A new argument goes before `source=`**, else before the closing parenthesis, in the call's own layout.
- **`edit.invalid` does not refuse what a file owes**: a GAP's `spec.gap` and an absent field's own fact, so a field
  may be set to GAP and P2's added Path may lack its rise; it refuses a `--cite` that names another field's segment.
  A value to write that is not one literal is `edit.not_literal`, and an id no statement answers to `edit.unknown_id`
  (§36.14). A net statement removed is `net.unstated`, so refused.
- **The rows are the load's statement calls** (`Physics::statements`, new): requirements alone would miss the net
  statements, `Board` and a statement that did not bind. Ids are the requirements', the net statements' (`Net(FB)`),
  `Board`, `Angles`, `Plane(net/layer)`, `Bridge(a/b)`; a call answers to each it states.
- **The verdict column is P1's** (§34.3.3): a verify record carries no closure, so a verdict's staleness cannot be
  told; P1 writes the live records and adds it.
- **The closure covers every library read**, as R built it (§34.3.3 still named the shown part.star files).
- **`--cite` with GAP or `-`, and an empty `--cite`, are usage errors** (exit 2), as an argument error is elsewhere.
- **ra §32.1's writers are three**, the window's writes among the third.

### 36.11 Tests

New: pcbc-model `cite` (3: `a_source_is_a_statement_part_and_field_segments`,
`a_segment_runs_to_the_next_field_name`, `the_last_segment_wins_and_an_empty_one_cites_nothing`, offsets counted by
hand); pcbc-lang `edit` (7: `a_literal_citation_is_replaced_in_place_or_dropped`,
`an_expression_citation_is_appended_at_its_end`, `only_a_literal_value_is_set`,
`a_field_is_added_and_removed_in_the_calls_layout`, `an_escaped_literal_is_written_again`, `a_value_is_one_value`,
`a_statement_is_appended_after_the_last`, every answer the file text written out by hand); pcbc-cli `tests/spec.rs`
(12: items 1-7 above, `add_and_remove_change_one_statement`, `show_gives_the_rows_the_rules_and_the_scope`: the 14
ids of A.2 in order, `kicad_rules` absent, current and stale against a hand-written block, and three scopes whose rows
were read off §32.A.2 by hand, U1.VIN being pad 3). Workspace 915 → 937 passed, 49 ignored. After the check (§36.14):
pcbc-lang `edit` 11 (`a_value_is_one_value` became `a_value_is_one_literal`; new
`a_field_and_the_source_it_alone_filled_go_together`, `a_value_written_is_a_literal`,
`a_citation_equal_to_what_remains_cuts_the_fields_own`, `the_same_value_written_otherwise_keeps_its_citation`),
`tests/spec.rs` 14 (item 2 rewritten over 59 fields; new `a_value_to_write_must_be_a_literal`,
`an_unknown_id_or_a_file_that_does_not_parse_is_refused`): 943 passed, 49 ignored.

### 36.12 Measurements

`stage-e/timing.json` (§36.9 item 8). A write is a show's work twice (the load, the library, check on the circuit,
before and after the splice) and the write; the library's load (about 9 ms) is read once.

### 36.13 Open

- **The verdict column** and the live records: P1.
- **The window** (P2) runs these verbs, the rules write after each, and requires `--cite` for a number.
- **A citation in a name** (the gate files' `_GATE_V`, `_RISE`) is superseded by a new one, never rewritten: a set
  with another citation appends a segment, and the name's text stays in the file, superseded. Set back with the
  name's citation, the appended one is cut (§34.3.4). Writing the owner's files flat (question 13) puts every citation
  in literal text.
- **`add` writes after the last top-level statement**, so after the record in every file `spec init` wrote; where a
  new statement stands is the writer's to change by hand if the owner wants it grouped.
- **A first KiCad launch** (2.6 s once in the session) exceeds the cold budget; a cache-cold run after it is 0.4 s.

### 36.14 The independent check of E, and what each finding became

The check (`verify-scratch/physics-build/check-e/`) found four majors and four minors, and acceptance item 2 unmet.
Each was reproduced first, as a test that failed on the build the check read (`verify-scratch/physics-build/e-fix/`
reran the check's probes `p1.py`, `p2.py` and `p4.py` against the fixed binary), then fixed:

| Finding | Reproduced | Became |
|---|---|---|
| `spec set … volts=-` panics where `source=` held only that field's segment (major): two overlapping cuts | `a_field_and_the_source_it_alone_filled_go_together`: "byte range starts at 41 but ends at 39" | Fixed (ra §32.2.7, §34.3.4): the arguments a write takes out are cut together, each run of neighbours in one cut (`cut_args`); a `source=` left empty while a field is added is replaced by the field. The test covers `source=` before, after and beside the field, a stale segment emptying it on an add, and two segments of one field cut together (the old per-segment cut overlapped there too) |
| `--cite` with a field the statement does not have panics (major) | `an_edit_that_adds_an_error_is_invalid`'s `bogus=5 --cite x`: "index out of bounds: the len is 0 but the index is 1" | Fixed: `cite_ok` reads the citation with the field named and never indexes past what it found; the write goes on to the load, which gives `edit.invalid` naming `lang.unknown_keyword`, as without `--cite` |
| `set` and `add` write any expression as a value, so a statement can hide in another's argument (major) | `a_value_written_is_a_literal`: `volts=len(_S)` written; `a_value_to_write_must_be_a_literal`: `volts=Path(…)` exit 0 | Fixed (§34.3.4): a value written is one literal, as "What is editable" lists (`edit::literal`, `value_to_write`), checked by `set_field` itself and by `add`; refused as `edit.not_literal` (its meaning extended, codes.rs and the tables), which now also covers the "two values" case `edit.invalid` held |
| Item 2 holds only for fields cited by their own literal segment (major; item unmet) | `a_citation_equal_to_what_remains_cuts_the_fields_own`; the rewritten item 2 test over all 59 fields; `p4.py` (VIN nominal, SW amps, BOOT volts: none back to the original bytes) | Fixed (§34.3.4): with `--cite`, where the text that would cite the field once its own literal segments are cut (an older segment in a name, else the statement's part) is the citation given, those segments are cut. Item 2 now holds on every field of §32.A written as a number, a kind or a GAP (59: 11, 18, 10, 20 by hand), whatever cited it, and `p4.py` gives the original bytes on all three. §36.9 and §36.13 rewritten |
| An unknown id is `edit.invalid`, a meaning no text gives (minor) | `an_unknown_id_or_a_file_that_does_not_parse_is_refused` (edit.invalid where edit.unknown_id was asked) | Fixed: a code of its own, `edit.unknown_id` (E), listing the ids; in codes.rs, §34.3.4 and §34.12. `add`'s "follows a named field" is decided from the arguments alone, so it is now a usage error (exit 2) like `add`'s other argument errors |
| A top file that does not parse gives an empty id list (minor) | the same test: `edit.invalid` "its statements are" (none) | Fixed: `Read::calls` keeps the parser's error, and every write is refused with `load.syntax` carrying it |
| §36.9 says the 35 item-1 fields are each set to another value; four Board `fab` writes are not (minor) | by reading `another()` | Text fixed (§36.9 item 1): 31 change a value, the four `fab` writes give the one profile the corpus has its own citation. No second profile is bound in the appendix files, so no write could change it without adding a `load` |
| "A value set to what it holds keeps its citation" compares text: `5.0` for `5` drops it (minor) | `the_same_value_written_otherwise_keeps_its_citation` | Fixed (§34.3.4): the value is compared as Starlark compares values (`same_value`, evaluated alone; `GAP` and a profile's name by text), the new text written, the citation kept |

After the fixes: `cargo test --workspace` 943 passed, 0 failed, 49 ignored; `cargo clippy --workspace --all-targets --
-D warnings` clean; `every_emitted_code_is_explained` holds both ways (`edit.unknown_id` new). Of the slow tier, the
CLI's `a_boardless_project_inits_and_checks_on_the_pinned_kicad` was rerun on the pin and passes; the rest reads no
code the fixes changed (edit.rs and spec.rs serve only `pcbc spec`, and `spec record`'s `put_call` is untouched).

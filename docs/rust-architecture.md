# pcbc in Rust: the architecture

Written 2026-10-26 for migration step 1. Governed by `docs/direction.md` §0 (the physics spec is the main input; known and
proven tools validate it; pcbc builds only what is missing; the AI iterates fast and validation runs prove the spec; §0.6
Rust + Starlark). Owner, 2026-10-26: *"we dont have to make the output 1-1, we should use this as an opportunity to build a
tool from the ground up with good structure and code quality that can scale and be maintained."* So this document is
driven by §0 and by the audit (`docs/audit.md` and its appendices), not by the shape of the Python tree. Where it drops or
merges something the Python tree does, §9 says so and cites the audit row.

## 1. Five rules the structure enforces

1. **The spec is data with a subject and a source.** Every physics number is a typed requirement attached to exactly one
   subject (net, path, pair, bus, rail, loop, pad, net-to-net, board environment) and carries where it came from. A
   standard is a file of sourced numbers the AI can read (`@pcbc//std/usb.star`), never a hidden preset table.
2. **No silent defaults** (§0.3). A number pcbc needs and the spec does not give is a fact. The only defaults are owner
   preferences written in `direction.md`, and the compiled record names them as such.
3. **One fact model, one verdict model.** Every stage speaks `Fact` (§4) and every requirement ends in a `Verdict` (§5).
   Nothing prints prose of its own, and no fact proposes an edit (§7b).
4. **Only two crates touch the outside world.** `pcbc-lang` reads the files a board names (and records each read), and
   `pcbc-ext` runs external programs. Everything else is pure functions over values, so stamping is complete by
   construction and every stage is testable without a disk.
5. **The router is removable.** The legality judge, the router search and the pattern engines are separate crates, so
   `docs/router-decision.md` can delete the search without touching the judge that the AI's `draw` needs (audit C).

## 2. Crates

```
pcbc-cli ──► pcbc-check ─┐
   │                     ├─► pcbc-model   (types only: no I/O, no Starlark, no KiCad text)
   ├──────► pcbc-lang ───┤
   │           └──────────► pcbc-kicad   (S-expression text ⇄ values: symbols, footprints; later boards, sheets)
   └──(later) pcbc-stage ─► pcbc-ext     (the one place a process is spawned)
```

| Crate | Owns | Step |
|---|---|---|
| `pcbc-model` | Units, spans, sources, the design model (circuit, spec, fab profile, part library), facts, verdicts, stamps. Serde only. | 1 |
| `pcbc-kicad` | A lossless S-expression reader and writer, and readers for `.kicad_sym` (pins, units, electrical types) and `.kicad_mod` (pads). Later: the board and sheet writers — the direct KiCad image of §4. | 1 (readers) |
| `pcbc-lang` | Starlark (`starlark-rust`) → `Design`. The board globals, `load()` of local `.star` helpers and of the embedded standard library `@pcbc//…`, part loading, the read log that becomes the stamp. | 1 |
| `pcbc-check` | Design → facts: the circuit (binding, refs, nets), the spec (subjects resolve, required inputs present, one home per property), the part library (pin↔pad proven), grounds and bridges. Produces the requirement list with `not_checked` verdicts naming the stage that will check each. | 1 |
| `pcbc-cli` | The `pcbc` binary (clap). Every command has `--json`. | 1 (check, migrate-board via tools/) |
| `pcbc-compile` | Requirements + fab profile → the compiled record: widths from currents (IPC-2221/2152, the owner's "larger of the two"), clearances from voltage rows, impedance geometry, skew in mm from ps and the stackup's velocity, KiCad custom rules. Every compiled number is `Derived { value, unit, formula, inputs }`. | 2 |
| `pcbc-stage` | The pipeline runner: stage inputs → outputs, stamps, the cache, staged replacement (`.prev/`), incremental invalidation by subject. | 2 |
| `pcbc-sch` | Schematic auto-layout around `schematic.core.star` locks, emitted through `pcbc-kicad`. | 3 |
| `pcbc-place` | Relational placement legaliser, outline, silk, orientation marks. | 4 |
| `pcbc-judge` | The legality judge (scene, geometry, grid rules): milliseconds per question, used by the router, `draw` and the fast check. | 5 |
| `pcbc-route` | The router search and pattern copper. Removable (§1 rule 5). | 5 |
| `pcbc-verify` | Requirement → checker dispatch: KiCad DRC (generated `.kicad_dru`), ngspice, openEMS, padne, the fast internal inductance and impedance methods. Writes verdicts. | 6 |
| `pcbc-ext` | `trait Runner` and its adapters: kicad-cli, ngspice, openEMS, padne (container), easyeda2kicad/LCSC fetch. | 6 |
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
├── instances: [Instance]   ref, part, value, pin → net, declared at
├── spec: [Requirement]     the physics, each on one subject with a source
├── bridges: [Bridge]       where two grounds are tied (circuit topology)
└── reads: ReadLog          every file read while loading, by sha-256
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
cannot be `1=`), the one spelling for it. Through-hole is read off the footprint's pads, never declared. `part.star`
is evaluated hermetically with only `Component()` in scope; fetched text in it is string literals (§4d). Generic chip
passives are `Resistor()`/`Capacitor()` with a `package=`, and their land is the vendored KiCad one named by
the package; this is the only part kind pcbc supplies itself.

Why a builtin `part()` and not Starlark `load()`: `load()` imports *values from Starlark modules*; a part is mostly
KiCad files that pcbc parses and proves, and `part()` is the one place that reads them and records each read.

### 3.2 Requirements

```rust
struct Requirement { id: ReqId, subject: Subject, body: ReqBody, source: Option<Source>, at: Span }
enum Subject { Net(String), Nets(Vec<String>), Path { net, stations: Vec<PadRef> }, Pair { p, n },
               Bus(Vec<String>), Rail(String), Loop(Vec<PadRef>), Pad(PadRef), NetToNet { victim, aggressor } }
```

Each body field is a typed quantity (`Volts`, `Amps`, `Ohms`, `Mm`, `Ps`, `Celsius`, `Watts`, `Hz`, `NanoHenry`,
`Percent`) with its own `Source`: the statement's `source=`, or the standard it came from. The statements, one per
subject (`docs/physics-subjects.md` is the table of which property lives where; it carries over unchanged except where §9
says):

| Statement | Subject | Fields |
|---|---|---|
| `NetReq(*nets, volts=, volts_rms=, rise_ps=, pf_max=, span_mm=, noise_mv=, source=)` | net | what is the same at every pad of a node |
| `Rail(net, tol_pct=, ripple_mv=, step_a=, step_ns=, source=)` | rail (a power net) | the supply's tolerance and transient budget: what decoupling, loop and feedback budgets derive from |
| `Path(net, *stations, amps=, temp_rise_c=, vias=, vias_max=, layers=, reference=, z_se_ohm=, length_mm=, sense=, source=)` | path | the copper between named pads |
| `Pair(p, n, standard=, z_diff_ohm=, z_tol_pct=, skew_ps=, uncoupled_mm=, gap_mm=, layers=, reference=, length_mm=, vias_max=, source=)` | pair | two paths as one coupled object |
| `Bus(*nets, standard=, clock_hz=, skew_ps=, length_mm=, source=)` | bus | timing of two or more paths |
| `Loop(*pads, max_nh=, source=)` | loop | the inductance of a current loop through parts |
| `Thermal(pad, watts=, rise_c=, source=)` | pad | heat out of one land |
| `KeepAway(victim, aggressor, mm=, source=)` | net-to-net | separation for coupling |
| `Isolation(a=[nets], b=[nets], volts=, insulation=, source=)` | net-to-net | a safety barrier between two domains |

`standard=` takes a dict from the standard library (`load("@pcbc//std/usb.star", "usb2_hs")`): its numbers enter the
record with the standard's citation, and a number written on the line overrides with the line's source. A standard is
therefore readable text, and a `kind=` shorthand can never hide a number (§0.3: "a `kind=` shorthand must expand to
explicit numbers in the compiled record").

### 3.3 The fab profile and the environment

`Board(fab=…)` takes a `FabProfile` value, not a name. The JLCPCB profiles are Starlark data files in the
standard library (`@pcbc//fab/jlcpcb.star`) built with `Fab(...)`, `Copper(...)`, `Dielectric(...)`: the stack, every
limit (track, clearance, via, annular, hole, edge, mask, silk, pour minimum), impedance calibration rows and the assembly
rules (LCSC numbers required), each number with its citation. Another manufacturer is another file, written by the AI or
the owner, without a pcbc release. The copper count is the profile's, so `Board(layers=)` is gone (§9).

The environment that physics depends on is on `Board()`: `ambient_c=` (thermal), and the safety environment
(`pollution_degree=`, `overvoltage_category=`, `altitude_m=`, `coated=`) which is required only when a net's working
voltage reaches the creepage threshold. `width_standard=` names IPC-2221, IPC-2152 or their maximum; with none, the
owner's preference (the larger, §0.4b) applies and the record says "owner preference, direction §0.4b".

`Plane(net, layer)` declares a pour; nothing is poured implicitly (§9).

### 3.4 Decisions and generated primitives (steps 3–5)

`layout.core.star` and `schematic.core.star` hold decisions (`Place`, `Region`, `Keepout`, route intent, copper locks),
each with its span; the gen files hold one value per KiCad primitive with every field explicit — the direct KiCad image of
§4 — defined in `pcbc-model::prim` and written by `pcbc-kicad`. Decisions never carry physics, and requirements never
carry geometry: a decision field in `board.star` is a fact naming the core file, as today.

## 4. Facts (§7b)

```rust
struct Fact {
    code: &'static str,          // stable, dotted: "path.amps.no_temp_rise", "part.pin_without_pad"
    severity: Severity,          // error (stops the build) | warning (the build continues; a check is missing) | note
    subject: Option<Subject>,    // what it is about, the same type requirements use
    at: Option<Span>,            // file:line:col of the statement
    trace: Vec<Span>,            // the call chain when the statement came through a load()ed helper
    message: String,             // the facts in one sentence; never a proposal
    numbers: BTreeMap<String, Quantity>,  // the measured / required numbers, machine-readable
    related: Vec<Span>,          // other lines that bear on it (the conflicting declaration, the net's NetReq)
}
```

There is no `suggestion` field, so a fact cannot carry one. `code` is stable across releases; `pcbc explain <code>` prints
what it means and which statement fixes the *input* (never the fix). A warning is used for exactly one situation: a
requirement that cannot be checked because an input is absent, so the verdict will say `not_checked` — the AI sees every
hole in the spec without the build stopping on budgets it never had.

## 5. Verdicts

Every requirement ends as one `Verdict { req: ReqId, status: pass | fail | not_checked, checker: Checker, evidence:
[Measure], affects: [Span], reason }`. `Checker` names the tool and its version (`kicad-cli 10.0.1 DRC`, `ngspice 44`,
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

A stage is `fn run(&Inputs) -> Result<Outputs, Vec<Fact>>`. Its stamp is the sha-256 of: the stage name, the pcbc
version, the stamps of its input stages, the content of every file it read (the read log), the versions of every
external tool it ran, and its options. Outputs are cached under `layout/<board>/.pcbc/<stage>/` and replaced whole through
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

- **One binary, JSON everywhere.** `pcbc <command> <board.star> --json` prints one document: `{ok, facts, verdicts,
  stamp, …}`. Exit 0 when no error fact, 1 when there is one, 2 for a usage error.
- **The language describes itself.** The statements, their fields, units and subjects are one table in `pcbc-lang`;
  `pcbc lang --json` prints it, so the AI reads the language from the binary it runs, not from stale docs.
- **Stable codes.** Facts carry `code`; `pcbc explain <code>` says what it means.
- **The session** (step 8) keeps `docs/ai-tools.md`'s calls (`state`, `route`, `draw`, `move`, `rip`, `check`, `commit`),
  on the same verdict model.
- **Boards are Starlark**: Python syntax, deterministic and hermetic. A loaded helper file defines values and functions;
  a statement at a helper's top level is refused (the board file states the design, and its lines are what facts cite).

## 9. Dropped, merged and changed — and why

| Python | Rust | Why (audit row) |
|---|---|---|
| `Board(layers=, stackup="name")`, default `jlcpcb_4l_1oz` | `Board(fab=<profile>)`, required | The copper count is the profile's (two inputs that had to agree); the silent 4-layer default is gone (audit-numbers #1). |
| Stackups as Python code (`stackup.STACKUPS`) | Fab profiles as Starlark data in `@pcbc//fab/` | A profile is data with citations; a new fab needs no release. |
| Implicit `GND` pour on `B.Cu` on two layers | `Plane("GND", "B.Cu")` written in the board | A silent non-numeric default (audit-numbers, "silent defaults"). The converter writes it, so behaviour is kept and visible. |
| Net kinds with numbers (`power`/`analog`/`switch_node`/`clock`/`i2c` → 0.20 mm clearance, 8 / 25 mm airwire stops, 6 / 20 mm² loops) | `Net(kind=)` decides *which inputs are required*, never a number | Rules of thumb (#14, #22, #23, #25, #27). |
| `NetReq(kind="power")` on a `Power()` net, `kind="digital"` | gone | The net's declaration already says it; "digital" changed nothing. |
| Kindless `Pair()` → 90 Ω / 0.5 mm / 2.0 mm credited to the line | `z_diff_ohm=` required (or a `standard=`); no skew or uncoupled budget means `not_checked` | Physics in disguise (#2–#4). |
| `Pair(kind="usb_hs")`, `USB_Z_DIFF`, `DEFAULT_MATCH_MM` (three copies of SPI's 2.5 mm) | `standard=usb2_hs` from `@pcbc//std/usb.star`; SPI skew derived from `clock_hz` or written | One home for each standard, readable, cited (#5, #33–#36). |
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
| `check` output `{"ok", "instances", "nets", "notes"}`, prose strings | `{ok, facts[], verdicts[], summary, stamp}` | One fact model (§4). |

Kept as in Python, because they are physics or owner decisions: the subject table of `docs/physics-subjects.md`, Path
stations and `amps={station: A}` draws, the junction rules, the tee, the pad neck, the 0.05 mm grid and 0/45/90 copper,
§4d's rule that a part whose orientation matters is the LCSC pair.

## 10. Step 1, as built

`pcbc check board.star [--json]` loads the board (Starlark, `load()` of helpers and the standard library, `part()`
directories with their symbol and footprint parsed), and reports: load errors as facts with file:line; the circuit
(every required pin bound, no pin that is not on the part, refs unique, nets declared); the part library (pins with no
pad, LCSC number where the fab profile's assembly requires one, generic passive packages known); the spec (every subject
resolves to declared nets and real pads, every required input present, `not_checked` holes as warnings); grounds and
bridges; and the requirement list with verdicts. The stamp lists every file read with its sha-256. `pcbc lang [--json]`
prints the language table and `pcbc explain <code>` a fact code's meaning. Other subcommands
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
| §4d registration against JLC's footprint, orientation need (G1) | deferred to fetch/fab (open question 4) |
| `Place()` missing or written twice | layout core, step 4 |
| Path, Loop, Thermal, Pair, Bus, Bridge refusals (stations, link carried twice, a sense path on a pour or naming every pad, loop shape and steps, one land per Thermal, a passive's pad, no pour for the heat, no via fill, KiCad pair names, a member with more than two pads and not one Path, a net timed twice, a ground pair bridged twice) | ported (`spec.*`, `path.*`, `loop.*`, `thermal.*`, `pair.kicad_names`, `timing.*`, `bridge.*`); the KiCad pair-name rule now covers every Pair, not only kindless ones |
| impedance with no reference plane, I2C length from `pf_max`, net-class numbers | compile, step 2 (they derive numbers) |
| Isolation between Regions | changed with the statement (net groups); the Region geometry is layout |
| untied grounds (a note); a capacitor bridge (a note) | ported as notes (`grounds.untied`, `bridge.ac`) |

## 11. Open questions for the owner

1. Should a requirement with no `source=` stop the build (error) or be a warning? Step 1 makes it a warning: every
   example would otherwise fail on lines whose sources are in comments.
2. `Rail()` as its own statement (chosen) or `NetReq(tol_pct=, ripple_mv=)` on power nets.
3. Planes: `Plane(net, layer)` in `board.star` (chosen; it sets the impedance reference) or a layout decision in
   `layout.core.star`.
4. §4d JLC registration at load needs JLC's footprint on disk; step 1 does not port it (it reports `not_checked`, stage
   fab). Port it with fetch (step 8), or earlier?
5. Pair skew: the USB 2.0 standard file carries only the 90 Ω ±15 % it can cite; the 0.5 mm TI app-note skew is not
   carried. Which document should the USB skew budget cite?
6. The 2-layer JLC profile keeps 0.127 mm track and clearance, cited as pcbc's margin over JLC's published 0.10 mm
   (audit-numbers #87). Keep it as an owner preference (and write it in direction.md), or use JLC's 0.10?
7. A signal net with no `volts=` is one aggregated warning (its clearance is the fab minimum, which IPC-2221B B2 holds
   to 15 V). Should every net's voltage be required, or derived from the supply pins of the parts that drive it?
8. Through-hole-only parts stay exempt from the LCSC requirement (as in Python). Correct for JLC's SMT line; a TH
   assembly service would need its own profile field.

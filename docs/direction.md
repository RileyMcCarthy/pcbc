# Direction

The decisions that govern pcbc's next stretch, in the order they were made, each with the reason and
the evidence. Written 2026-09-23 from the owner's conversation with the tool's authors that day. When
another document disagrees with this one, this one wins; the others are listed under "Superseded" at
the end so nobody has to guess.

Read this before `docs/roadmap.md`, `docs/fp-router-plan.md`, `docs/layout-properties.md` or
`docs/tscircuit-notes.md`.

---

## 0. The stack: a physics language, checked by validated tools (2026-10-23)

**The goal, in the owner's words (2026-10-25):** *"The goal of this project is to make PCBs using tools that are known and
proven, and building what is not available for this project. The overall direction we should be taking this is allowing
the AI to iterate quickly while also having runs that validate the requirements that we set out at the start. Setting out
the physics that we need this board to run at is very important and should be the main input. Everything else should be
validating our designs meet these inputs. It should essentially be specs of the physics."*

So: **the physics spec is the main input**; the design (schematic and layout decisions) is how the AI meets it; every
check exists to show the design meets the spec; known and proven tools do the checking wherever they exist, and pcbc builds
only what is missing. Two speeds: a fast loop the AI iterates in, and full validation runs that prove the spec
(amended by §0.10).

Owner, 2026-10-23: *"pcbc is a language for describing pcbs using physics fundamentally and uses checks to ensure
physics are met. this way if well defined the tools make it easy for AI to iterate and produce boards."* On tools:
*"are we going to use existing tools when possible?"* — yes. On the engines: *"keep router for now in code but lets see
if we even need it. maybe AI can handle the routing just fine. keep schematic setup for gen and core as that is mostly
cosmetic and works."*

This section governs. Where §1, §5, §6 or §7 below disagree with it, this section wins; they are kept for their
reasoning and their still-valid rules.

### 0.1 The layers

| # | Layer | What it is | Who writes / runs it |
|---|---|---|---|
| 1 | **Parts** | The truth about a component: its fetched symbol + footprint + 3D pair with the pin↔pad map proven at load (§4d), its JLC registration, its electrical model (vendor SPICE model, or one derived from the datasheet, with its source), its thermal data. | `pcbc fetch`; the AI with a datasheet skill |
| 2 | **Requirements** (`board.py`) | The circuit (parts, nets) and its physics on the right subject (§5b): net voltage and kind, path current / length or delay / impedance / vias, pair impedance and skew, rail ripple and transient, thermal watts and rise; the fab profile (stackup, manufacturer). **No layout.** Every number states its source (datasheet, spec, or the owner). | the AI |
| 3 | **Decisions** (`layout.core.py`, `schematic.core.py`) | Everything a designer decides: placements, regions, route intent and locks. Plain text, reviewed as a diff. | the AI (or the owner) |
| 4 | **Engines** | Tools that compute geometry for a decision, never deciders: placement legaliser (grid, courtyards), per-link router, pattern copper (taps, thermal arrays, stitching), schematic auto-layout. Deterministic; their output is the gen files. | pcbc |
| 5 | **Emit** | One writer of the KiCad schematic, board and fab package (§2). | pcbc + `kicad-cli` |
| 6 | **Verdict** | Every requirement goes to a checker; one report lists each requirement pass/fail with its numbers and the design lines that affect it. | validated tools (§0.2) |
| 7 | **AI interface** | `pcbc tool` (route, move, rip, show, a fast check, preview, commit — commit only when no requirement got worse) and skills (datasheet → requirements, datasheet → SPICE model, part search/fetch). | the AI |

The loop the stack exists for: the AI reads the verdict (what failed, the numbers, the lines), changes a decision,
checks again, and commits when nothing got worse. A requirement the AI cannot read off the verdict is a defect of the
stack, not of the AI.

### 0.2 Reuse validated tools; custom code only with a stated reason

Wherever a validated, maintained tool does a job, pcbc uses it, and pcbc's own code is glue: it translates
requirements and copper into the tool's input and compares the tool's answer with the requirement. A tool is adopted
when it is validated and maintained, its licence fits, it runs headless and deterministically, and pcbc proves the
integration once with a known-answer test (a reference value from a published source), so a wrong translation cannot
hide behind a validated tool. When a tool cannot express a requirement the build says so as a fact; it never quietly
falls back to custom logic. Custom code that stays is listed with its reason in `docs/audit.md`.

| Job | Tool (adopted or to evaluate) |
|---|---|
| Geometry and fab rules: clearance, width per net, length, skew, via count, diff-pair gap and uncoupled length, creepage, hole/edge clearance | KiCad DRC, with custom rules (`.kicad_dru`) generated from the requirements and the fab profile |
| Correctness: the copper connects exactly what `board.py` says | KiCad connectivity + `kicad-cli` netlist |
| Schematic electrical rules | KiCad ERC |
| Circuit behaviour: IR drop, current split, PDN impedance, thermal as an RC network, crosstalk | ngspice |
| Partial / loop inductance (decaps, hot loops), DC resistance of copper | FastHenry (to evaluate); Elmer FEM for DC current and thermal spreading (to evaluate) |
| Trace impedance | scikit-rf line models; openEMS for unusual geometry (to evaluate) |
| Parts | easyeda2kicad, LCSC/JLC search, KiCad libraries, vendor SPICE models |
| Fab outputs, renders | `kicad-cli` |

Custom, because no validated tool does it: generating the schematic and the layout (layer 4), the requirement →
tool-input translators, topology rules no DRC can express (a Path's station order, the tee's merge point; where possible
these become solver questions, e.g. "each lead carries no more than it is rated for"), assembly rules (orientation
marks, JLC rotation by registration).

### 0.3 Three kinds of number, and no others

Every number pcbc enforces is one of:

1. **A physics requirement**, declared in `board.py` on its subject, with its source. A standard is not a rule of its
   own: "USB 2.0 high speed" is the requirement it implies on the route (90 Ω differential, its skew), and a `kind=`
   shorthand must expand to explicit numbers in the compiled record.
2. **A fab limit**, from the stackup and the manufacturer (the manufacturer's physics: minimum trace, drill, silk).
3. **An owner preference**, written in this document (the 0.05 mm grid and 0/45/90 copper, §5d).

A rule of thumb is none of these and is removed (`docs/audit.md` lists them; e.g. `DECAP_MM = 2.5` is a decap's loop
inductance budget derived from the rail's ripple and transient; `DEFAULT_MATCH_MM["spi"] = 2.5` is a skew budget
derived from the bus's clock). A missing input is a fact the build stops on (§7b), naming what is missing; it is never
replaced by a silent default.

### 0.4 What this changes

- **The AI drives; the batch generator is an optional first draft.** §1's "auto layout and auto router creating python
  for gen" and §7's "the generator does the bulk" are amended: the whole-board place-and-route stays available as a
  draft the AI starts from, not as the decision maker.
- **The router stays in the code for now**, as the engine behind `pcbc tool route`. Open, to be measured, not argued:
  (a) does the AI need it at all — the AI routing with only drawing and checking primitives, against the router-assisted
  trials (`docs/ai-tools.md`); (b) does an existing router (Freerouting; KiCad's push-and-shove router if it can be
  driven headless) do better behind the same interface. If either wins, the router goes and its physics rules move into
  checks.
- **The schematic stays as built**: auto-layout to `schematic.gen.py`, locks in `schematic.core.py`
  (`docs/schematic-layout.md`). It is cosmetic and it works.
- **Custom checks that a KiCad DRC rule can express move into generated DRC rules**, so KiCad is the single judge of
  geometry (§3).
- **Fast inner loop, full verdict at commit** (amended by §0.10): the cheap checks (lengths, closed-form impedance,
  resistance) run on every AI change in milliseconds; the full verdict (KiCad fill and DRC, SPICE, solvers) runs at
  commit and at the end. A large board needs an incremental build so that commit stays usable (the waist board's
  preview reruns the whole route).

### 0.4b Owner decisions on the audit (2026-10-24)

- **Keep or remove the router: decided by measurement, logged.** Owner: *"lets find out and make decision log to keep or
  remove router."* The trial of `docs/audit.md` D runs first; its results and the decision, with the evidence, are kept in
  `docs/router-decision.md`. No threshold is fixed in advance; the log states what was measured and why the decision
  followed from it.
- **`pcbc tool draw` is the AI's router; snapping is a guide, never an error.** Owner: *"it should draw onto points not
  throw error, in my mind this is the router the AI uses and the snapping is a guide."* `draw` takes the AI's points, puts
  them on the 0.05 mm grid and makes every leg 0/45/90 (§5d), lays the copper, and reports each point it moved and by how
  much as a fact. It refuses only what the snapped copper itself breaks (a clearance, a budget, a junction rule), as any
  copper is refused.
- **GPL tools run as separate processes.** Owner: *"yes I think this is fine."* A GPL tool (Freerouting, padne, KiPI,
  openEMS) is called as its own program, never imported into pcbc's process, and is not bundled into a pcbc distribution;
  its outputs are data. A tool whose licence restricts use (KiPI's mesher, Triangle, forbids commercial products without
  permission) is not used on a board meant for sale unless that part is replaced or licensed. Installing any of them is a
  download the owner approves first.
- **The current-width standard is configurable.** Owner: *"make that configurable."* The fab profile (or `Board()`) names
  it: IPC-2221, IPC-2152, or the larger of the two. Until a board names one, the larger of the two is used — an owner
  preference (§0.3, kind 3), written here — and the record says which standard sized each width.

### 0.4c Production use, openEMS as the final EM check, a fast internal method in the loop (2026-10-25)

Owner: *"let's delete Fast Henry. It would be nice if this tool could be used for production stuff. And then let's actually
use OpenEMS as the final check, and then some internal method for the internal loop to quickly do this calculation."*

- **pcbc must be usable on boards for sale.** A tool whose licence restricts commercial use is not adopted. FastHenry (the
  build tested carries MIT's 1994 "internal, noncommercial" header) and KiPI (Triangle mesher, and its README forbids
  commercial inclusion) are removed (owner, 2026-10-25). KiPI's jobs are covered by production-usable pieces: padne (GPL-3)
  for DC voltage drop on pours, run in a Linux container (its KiCad reader needs Linux); an ngspice AC sweep of the PDN
  built from vendor capacitor models, the fast loop-inductance method and the extracted plane resistance, against the
  rail's target impedance; openEMS at the end.
- **openEMS is the final electromagnetic check** (GPL-3, run as its own process, which does not restrict use on commercial
  boards): impedance and discontinuities of controlled nets, loop and via inductance where a requirement depends on them,
  crosstalk, and antenna/RF regions. It runs at commit and at the end on the nets and regions a requirement names, never in
  the inner loop (minutes to hours per run).
- **The inner loop uses a fast internal method**, custom by this decision (§0.2's stated reason: no fast validated tool
  with a production licence): closed-form partial and loop inductance of the copper (rectangular conductors, vias, the
  return path over a plane) and the impedance formulas pcbc already has (scikit-rf where it covers the structure). Each is
  validated against published values and against openEMS on representative geometries, with the measured error stated, and
  openEMS stays the judge at commit.

### 0.6 pcbc becomes a Rust binary; board files become Starlark (2026-10-26)

Owner: *"lets migrate to rust from python, I believe we can do it"*; *"it could be cool to make pcbc a CLI that runs a rust
binary"*; *"yes, use starlark and write the migration plan."* pcbc is ported to one self-contained Rust binary. Board,
core and gen files are written in Starlark (Python syntax, deterministic and hermetic; `starlark-rust`), so the AI keeps
writing Python-like board files and nothing needs Python at run time. External validated tools stay separate processes.
The port changes no verdict: each stage is proven against golden outputs of the Python tree before the next starts, and a
behaviour change is its own decision. The plan is `docs/rust-migration.md`.

### 0.7 Owner decisions for the Rust rebuild's language and checks (2026-10-27, "ok lets do it")

- **Rails.** `Rail()` is its own statement: nominal voltage, tolerance, ripple and transient, computed across the rail
  whatever its routing. `Rail(nominal=…, tol_pct=…)`; spacing uses the highest voltage the net reaches (nominal plus
  tolerance, or a declared peak where it is higher, e.g. a switch node or an AC line).
- **Net voltages.** Every rail declares its voltage. A signal net's voltage is derived from the supply of the parts that
  drive it, with an explicit override; it sets spacing and is checked against the parts' ratings.
- **Spacing between nets** is derived from their declared voltages (a published clearance table), checked by KiCad DRC.
  No built-in safety-standard gate: pcbc checks the physics the board declares; an isolation requirement exists only
  when declared.
- **No standards in the language.** USB (or any interface) is not a configuration; the board states the physics the
  interface needs (differential impedance, skew, …), each number with its source. Helpers that fill those numbers may live
  in a library, never in the language.
- **Sources.** A requirement number with no `source=` is a warning (a reminder to record where it came from), not an error.
- **Reference planes** (`Plane(net, layer)`) are physics and live in the board file.
- **Fab limits** are properties of the chosen fab profile (track, clearance, hole, annular ring, edge, via fill, Dk), each
  cited to the fab's published capability or recorded as an owner preference with its reason.
- **Parts** carry their symbol, footprint, SPICE model and JLC registration when they are selected; an LCSC number is
  optional per part; a part's ratings (voltage, power) are checked against the circuit.
- **Pairs** get KiCad-recognisable names in the emitted files automatically, so KiCad's pair rules apply.
- **Track angles** (replaces the strict 135° turn rule of §5d): every segment exactly horizontal, vertical or 45° by
  default (dx = 0, dy = 0 or |dx| = |dy| on integer nm), so near-miss angles cannot be produced; opt-in exceptions are
  declared once (arc corners, or an extra exact direction for a part placed at an angle); the minimum bend is checked only
  between consecutive segments of one track, never between branches of a junction, and is a fab-profile setting, default
  90°. Research: no CAD tool forces 0/45/90 but all default and snap to it; 90° corners have no electrical effect at these
  speeds; T-junctions failed only because of pcbc's own 135° rule.
- **`pcbc tool move`** moves the named part (and parts hung on it by `Place(to=)`); knock-on shifts of generated items
  (the derived outline, fiducials, edge-docked parts) happen and are reported; moving another part with its own `Place()`
  decision needs the AI's explicit `--accept`.

### 0.8 The head-to-head, and the pivot to spec-and-verify over a KiCad project (2026-11-12)

The owner asked whether pcbc is worth having now that a pretrained model can lay out a board itself: *"is it better to
use pretrained models and not rely on this tool"*, then *"run the head-to-head first then build what is best"*.

**The experiment.**
- Claude Fable 5.2 (effort high) designed two boards from the same SPEC, components and fab limits, with no placement
  or routing given:
  - buck: TPS54202, 12 V to 5 V / 2 A, 12 parts;
  - c3_usb: ESP32-C3 with USB-C, LDO and ESD, 19 parts.
- There were three arms, two runs each:
  - **kicad:** KiCad 10 plus the model's own scripts, no pcbc;
  - **limits:** the same, plus pcbc's compiled limits and a `.kicad_dru`;
  - **pcbc:** the full Python pipeline at b6576e4; the model never edited a KiCad file.
- How the twelve boards were judged:
  - a harness written without pcbc's code, with its own known-answer tests;
  - a blinded engineering panel on shuffled renders;
  - an independent re-measurement from pcbnew rasters;
  - five adversarial reviewers of the decision.
- Everything is in `docs/h2h-2026-11/`: EVIDENCE.md, RESULTS-analysis.md, DECISION.md, refute-votes.json, the judge
  JSON and the blind map. The boards themselves are in `~/pcbc-wt/h2h-2026-11/`.

**What it showed.**
- All twelve are complete: ERC 0, DRC 0 under their own rules, nothing unconnected, netlist parity passes, fab package
  present.
- **The pcbc arm ranked 5th or 6th in all six blinded panels.**
  - Mean rank 5.5 of 6, against 2.2 for kicad and 2.8 for limits.
  - Schematic 1.5/5: label-only, crammed in one corner.
  - Layout 2.3/5.
- **Its buck switch node spans 7.30 and 7.50 mm pad-centre to pad-centre against 6 mm.** pcbc's span check (a tree of
  nearest gaps) passed both, so both designers reported the requirement as met.
- **Its routed input hot loop is 1.7× larger:** 5.0 mm² against 2.9 mm².
- **Its USB pair is the furthest from 90 Ω.** pcbc's impedance model gives no credit for coplanar ground.
- **It used more tool calls:** 88 against 55 per board.
- **These were the model's choices made through pcbc's vocabulary.** The designers locked every part and drew every
  track with the router off. The experiment measured pcbc as an *indirect editor of KiCad*; it never exercised the
  auto-placer or router.
- **kicad and limits cannot be told apart.**
  - The limits arm's one physics edge (a 0.80 mm SW track against kicad's 0.50 mm) came from a 10 °C rise stated in
    limits.md that SPEC withheld.
  - Both limits runs reached that width by running SW under U1, which the TPS54202 datasheet forbids (SLVSD26C §7.4.1).
  - The compiled pair guidance (0.127/0.127 mm at "119 Ω") was outside its formula's validity, and wrong.
- **Every c3_usb failure that all six shared traces to two things:**
  - the J1 footprint supplied from pcbc's own example library, whose VBUS/GND pads are 0.10 mm apart against JLC's
    0.15 mm;
  - over-strict rules in the harness.

**Decision (provisional, with a kill switch).** pcbc becomes a **spec-and-verify layer over a KiCad project that the
model edits directly**. The full pipeline as the only route to copper is rejected. Dropping pcbc (KiCad plus a SPEC
template) was argued by one reviewer and is the fallback. The deciding piece, a pcbc verifier gating a model-edited
board, was never measured, so it is built first and measured before anything else grows.

- **Sources of truth (amends §2 and §3):**
  - `board.star` is the only source for the circuit, the physics, the fab profile and the parts.
  - The KiCad project (`.kicad_sch`, `.kicad_pcb`) is the only source for decisions: placement, copper, sheet
    drawing. `layout.core`, `schematic.core` and the gen files retire as sources.
  - Everything else is derived and regenerated every run: limits, `.kicad_dru`, net classes, verdicts, a
    one-primitive-per-line review text, the fab package.
- **§3's reason survives.** The checker must be independent of the writer. The model writes the KiCad files, and pcbc
  plus KiCad judge them:
  - `pcbc verify` runs KiCad on an isolated copy whose rules are regenerated from the spec. A difference from the
    project's own copies is a reported fact.
  - pcbc's physics checks measure the copper.
  - Model claims are never verdicts: the false-claim rate was 0.75 per run in every arm.
- **Two speeds** (amended by §0.10):
  - `pcbc verify --fast`: the Rust judge's rules and closed-form physics on the `.kicad_pcb`, in milliseconds.
  - full: isolated KiCad DRC/ERC/parity with refilled zones; later ngspice and openEMS; fab; a `--baseline` verdict
    difference as the commit gate.
- **Kept:**
  - the requirement language;
  - the limits compiler, with its pair guidance corrected;
  - pcbc-physics;
  - part proving, including intra-part pad gaps against the fab's rule (the J1 case);
  - netlist and part parity from the spec to both KiCad files;
  - fab export, with fab hygiene (angles, grid, silk, fiducials) as hard checks;
  - the Rust farthest-pair span check.
- **Optional:** `pcbc place --draft`, the Rust placer writing poses into the KiCad project; it never gates.
- **Parked:**
  - the auto-schematic;
  - `draw`/`rip` and the tool session;
  - the bulk-routing question, until a waist-board measurement (docs/router-decision.md).
- **Dropped:** the Python native router (it stalled at 19 open nets after 12.5 h on the waist board).

**The kill switch.** Once `pcbc verify` exists, a gate experiment seeds violations into the boards: span, neck, pair, hot
loop, switching current under the device, a footprint pad gap. It compares pcbc verify against a checker the model
writes from the same SPEC. If pcbc verify does not catch strictly more with zero false passes, pcbc falls back to the
SPEC template and compiled limits, and the rest is parked.

### 0.9 The schematic is the circuit; a physics file states the requirements (2026-11-18)

Owner: *"so the idea is skills + tools to validating the physical properties of the board? how do we define physical
properties? is it a file that is generated from kicad schematic and we define properties per net/route?"*, then
*"continue"* on the recommendation below. This amends §0.8's sources of truth.

- **The KiCad schematic is the only source of the circuit:** parts, their values, footprints and LCSC numbers, and the
  nets. The model draws it once. §0.8's `board.star` holding the circuit as well is withdrawn, because it made the
  model write the circuit twice and judged one copy against the other.
- **A physics file beside the KiCad project states the requirements, and only the requirements.** It names nets by the
  schematic's net names and pins as `REF.PIN`. It states:
  - per net: voltage or rail, kind, span, plane, isolation;
  - per route (`Path`): ordered stations, current with its stated rise, vias, length or delay, Kelvin taps;
  - per pair: impedance, skew, uncoupled length;
  - per loop: inductance budget;
  - per part: datasheet layout rules (`Under`), thermal, keep-outs;
  - the fab profile and stackup.

  Every number carries its source (§0.3). It is Starlark, so helpers and sources work as before.
- **`pcbc spec init` writes the first physics file from the schematic.**
  - It lists every net with its pins, and marks power nets from their power symbols.
  - It invents no physics: each unknown (a rail's voltage, a path's current) is a visible gap that `pcbc check` reports
    until it is filled.
  - After that the file is the owner's and the model's, a source like any other.
- **A requirement that names a net or pin the schematic no longer has is an error.** So a schematic edit cannot
  silently orphan a requirement. The physics file records the netlist it was written against, so a circuit change
  shows in its diff.
- **Losing the circuit's second copy also loses the check that the sheet matches an intended netlist.** What stands in
  its place is ERC, the circuit sanity checks (part ratings, absolute maxima, pull-ups and straps) and that diff.
- **The board is judged against the schematic** (KiCad's sheet-to-board parity in the arbiter) and against the physics
  file (§0.8's verdicts).

- **pcbc is one engine with a KiCad plugin as its front end.** The owner asked *"should this be a kicad plugin? or a
  seperate CLI tool?"*, then decided *"lets pivot to a plugin if possible, would be nice to have this integrated into
  kicad"* (2026-11-18). What KiCad 10.0.6 allows sets the split (measured in `~/pcbc-wt/verify-scratch/plugin-question/`):
  - **The engine cannot live in KiCad 10's plugin API.**
    - The API's schematic side has no read command, so a plugin cannot see the circuit.
    - It cannot run DRC, read DRC results, or read or write custom rules and severities.
    - It works only with KiCad's GUI open and its API server switched on.
    - KiCad 11 adds a headless API server, schematic reads and custom-rule access.
  - **The engine is the `pcbc` binary over saved files.** The model, the commit gate (`verify --baseline`) and CI call it
    as a command.
  - **The plugin is a front end with no logic of its own, in the PCB editor.** "Verify physics" saves the board, runs the
    same binary, and puts each finding on the board as a DRC marker. The marker carries the code, the measure against
    its limit, and the source. It is stage P of the build, after verify moves to the physics file (§32.18).
  - **It runs out of process** through the IPC API, so the licence rule (GPL tools only as separate processes) holds.
  - **`pcbc compile --write-rules` does not show the physics in KiCad.** It writes only what KiCad can express into the
    project's `.kicad_dru`: distances, lengths and net-class widths. It carries no path width at its current, no
    topology, no loops and no Under. On the h2h buck, KiCad's DRC with the written rules passes the 0.5 mm SW neck that
    verify fails against 0.781 mm. The markers are how the editor shows those findings.
- **The physics inputs stay in the physics file.** KiCad has no field that means current, temperature rise, loop
  inductance or a source.
  - A directive label's fields reach neither netlist export nor the board, and a save reorders them.
  - Part ratings could move to symbol fields later, since they survive every KiCad export, but pcbc would still judge
    them.
- **pcbc is a physics validation tool, and nothing else** (owner, 2026-11-18: *"cut them"*). The model draws, places,
  routes and makes the fab package in KiCad.
  - pcbc states the physics, proves the parts, compiles what KiCad can check into KiCad's rules, and judges the rest.
  - `place --draft` and `pcbc fab` are cut from the plan (§32 stage M7). pcbc checks a fab package; it does not make
    one.
  - The owner also asked how far the physics inputs and checks can live inside KiCad: *"can we make a custom page for
    setting physical values per net or route and then custom scripts to validate it"*. That design is §34.
- **The circuit comes from KiCad's own netlist, not from pcbc reading the schematic** (owner, 2026-11-18: *"does kicad
  have a good way of getting the info we need without reading schematic directly?"*, then *"switch"*).
  - `kicad-cli sch export netlist` gives every part (value, footprint, fields, DNP and BOM flags), every net (name, net
    class) and every pin (number, type, no-connect flag), by KiCad's own connection rules. On KiCad 11 the same comes
    from the API (`GetSchematicNetlist`).
  - pcbc caches the export by the content of the project's files and re-exports only when they change: 0.4-1.0 s per
    schematic edit, nothing on a board edit.
  - pcbc's own `.kicad_sch` reader goes. Its reasons were speed and a fast mode without KiCad, and KiCad is now always
    there.
  - Two facts follow from KiCad's view: a part marked not on board is absent from the circuit, and `PWR_FLAG` is not
    evidence for `spec init`.
- **KiCad 11 now** (owner, 2026-11-18). The owner installed the KiCad 11 nightly in place of 10.0.6 and chose
  *"11 nightly now"* over reinstalling 10.0.6.
  - The owner's boards and pcbc's pinned KiCad are the nightly 10.99.0-6353-g0ef63a79e8 (the dmg is kept in
    `~/Downloads`). pcbc re-pins at 11.0-rc1 and again at 11.0.
  - A board saved by it cannot be opened by KiCad 10 again, and pcbc's own board reader must learn its format.
  - The plugin uses KiCad 11's API from the start: DRC and ERC results, the schematic netlist, custom rules, and the
    Tools menu in every editor.
- **The physics page is a KiCad-style window** (owner, 2026-11-18: *"KiCad-style window"* over a browser page). It is a
  wx window opened by the plugin, since KiCad lets no plugin add a page inside its own windows. KiCad 11's macOS build
  bundles wxWidgets but no Python or wxPython, so the plugin's environment needs wxPython from PyPI, with the owner's
  approval of that download.

### 0.10 One verify (2026-11-29)

The owner decided on 2026-11-29 that `pcbc verify` has one mode, and that the Rust judge stays as a phase of it. This
amends the two speeds of §0, §0.4 and §0.8.

- **What verify is.** One run: the project and KiCad's export of its circuit; the physics file and its parts checked and
  compiled; the board read, held to the circuit, and judged by the Rust judge's rules and the closed-form physics on
  its saved fills; drift. Then the arbiter: KiCad's ERC, DRC and sheet-to-board parity on an isolated copy under the
  compiled rules, KiCad's parity held to pcbc's, and the board judged again on KiCad's refill, each verdict KiCad moved
  listed with its cause. Without the pinned kicad-cli the run says `arbiter.no_kicad`, is never ok, and gives the
  verdicts on the saved fills (docs/rust-architecture.md §25.10).
- **What is given up:**
  - the board's verdict in milliseconds: the judge alone took 0.3 s on buck and 0.5 s on MaD_Edge, and the one verify
    takes 4.2 s and 8.7 s (measured 2026-11-29 on copies, with the pinned KiCad);
  - a clean exit without the pinned KiCad, the commit gate's included: the judge alone needed only the circuit's
    export, and another kicad-cli build was a warning;
  - the window's fast checks: its one Check takes seconds, and judges KiCad's live board itself, so no unsaved board
    edit is judged apart (docs/rust-architecture.md §37.17).
- **The loop that remains:** `pcbc check` and `compile` judge the physics file on the circuit in milliseconds, from the
  circuit's cache; `pcbc verify` judges the board in seconds; `--baseline` stays the commit gate (§0.8), on the
  pinned KiCad.

### 0.5 Open items (2026-10-23)

The audit (`docs/audit.md`: every check and every constant sorted into KiCad DRC, SPICE, external solver, or custom with
its reason); the two router experiments of §0.4; extractors for loop inductance and impedance; the SPICE PDN check;
rail, pair and bus requirements with sources; route-intent lines in `layout.core.py` in place of raw copper locks; the
incremental build; the datasheet skills; a `pcbc import` of edits made in KiCad's editor into `layout.core.py` (§4's
mapping already works both ways).

---

## 1. Three files, and what each one is

| File | Who writes it | What it holds |
|---|---|---|
| `board.py` | the AI | The circuit and its physics only: parts, pins, nets, `NetReq` (voltage, impedance, pair, length, isolation, planes), `Path`, the stackup, the copper count and which net is a plane on which layer. No geometry (§2, 2026-10-03). |
| `layout.core.py` | the AI | Locks: every geometric decision the AI makes (`Place()` with its anchors and rotation, `Region`, `Keepout`, a declared `Outline()`) and the copper and drawings the AI refuses to let the generator move. Every board that has parts has one: it is at least as long as the board's placement list. |
| `layout.gen.py` | the generator, every build | One Python object per KiCad board primitive — segment, arc, via, zone, footprint pose, `gr_*` — with **every field explicit**. Regenerated every build. Never edited. |
| `schematic.core.py` | the AI | Schematic locks (§2, 2026-10-03; `docs/schematic-layout.md`): regions with titles and members, region order, explicit poses, attachments, label, power-symbol and text placement, sheet defaults. Optional and partial: with none, the sheet is pure auto-layout. |
| `schematic.gen.py` | the sch stage, every build | One line per object the schematic auto-layout resolved, written beside `schematic.kicad_sch` under `layout/<name>/`, then the sheet's KiCad primitives one per line with every field (`sch_prims`): the sheet is emitted from them, and decompiles back to them byte for byte (§4 applied to the sheet, 2026-10-08). Never edited, never read back as design input; any `Sch*` line copied into `schematic.core.py` is a lock, and a primitive line is refused there. |

The final `.kicad_pcb` is `emit(merge(core, gen))`. KiCad fills the pours, runs DRC and exports the
fab package from that one file.

The owner's words, which fixed this: *"we keep auto layout and auto router creating python for gen
and have it output kicad as final step."*

**The generator writes Python natively.** Owner, 2026-09-25: *"I want the auto layout and placement to
generate directly python natively. That is why we need to build our own tool."* Placement and routing
read the Python model (parts from their `.kicad_mod`, `board.py`, `layout.core.py`) and write `Place`,
`Seg`, `Arc`, `Via`, `Pour` objects into `layout.gen.py`. **No KiCad file is an intermediate in
generation**: the first `.kicad_pcb` is the one `emit` writes. Running an external router and
decompiling its board into Python (what step 1 built, 2026-09-23..25) is a bridge, not the design; the
decompiler stays only as an importer and a test tool.

## 2. Sources of truth: exactly three

`board.py`, `layout.core.py` and `schematic.core.py` (amended 2026-10-03: the schematic follows the PCB, owner:
*"lets make another workflow for the schematic change too, This way it can auto layout then we can clean it up
with regions and other nice to haves for visualization?"*; the design is `docs/schematic-layout.md`). Everything
else — `layout.gen.py`, `schematic.gen.py`, the `.kicad_sch`, the `.kicad_pcb`, Gerbers — is build output. The
rules that keep it that way:

- **Never edited.** A fix always lands in `board.py` or `layout.core.py` and the outputs come out new.
- **Never read back as design input, and every output the build does read is stamped.** The route
  stage reads the placed board; the build records its sha so a hand edit is stale, never shipped.
  Same for the seed board, the `.kicad_pro`/`.kicad_dru` sidecars every stage reads, gen, the routed
  board and the fab package: **if a stage reads a file the build wrote, that file is stamped.**
  No stage may take a fact out of the `.kicad_pcb` or out of
  `layout.gen.py` to decide anything for this build. Checkers read the `.kicad_pcb`; fab reads it;
  nothing else does. (Today's route stage still chains the router's own `.kicad_pcb` files internally.
  That goes away when the in-house router replaces KRT; until then it is contained inside the route
  step; the emitted board's copper and drawings come only from Python, and its footprints,
  outline and setup come from the placed board, which is itself a stamped output.)
- **Replaced whole, never destroyed first** (2026-10-17, owner-approved plan, after waist build 29 removed
  `placed/` at its start and was killed ten hours later with nothing). A stage writes `placed/`, `routed/` or
  `fab/` under a staging root and swaps it in only when the stage returns; the directory it replaces, and its
  stamp, move to `.prev/` beside it. A refused stage still leaves nothing of the last build where a plain
  build would call it done; a killed or crashed one leaves the last result and its stamp as they were
  (`staging.py`; the directories are exchanged in one atomic step where the system can, and the route's stamp is
  written staged and replaces the old one in the next rename). The sch stage's files lie in `layout/<name>/` itself
  and are staged the same way, file by file, the stamp moved out first and in last (`FileStage`, 2026-10-18). The fab package is the fab stage's to
  replace: a finished route leaves it standing when this build's fab stage follows, or when its stamp names the
  board just routed, and retires it otherwise (a refused or unfinished route always), so a build killed in fab
  keeps the last package, stale from route by its own stamp when the board moved. The review pages (`review/`) say
  "fresh through <stage>" of the outputs they show, and a static page cannot notice when that stops being true: a stage
  that replaces or retires one of those outputs (`placed/`, `routed/`, `fab/`, the sch stage's files), and a build that
  refuses `board.py` or `layout.core.py` at load, moves them to `.prev/review/` (`staging.retire_review`, r5b refute);
  `pcbc review` refuses a source the load refuses with its line, as the build does.
- **One writer of design content.** `emit` writes the final board from the two sources. Two later
  rewrites of the same file carry derived data only — KiCad's zone refill-and-save, and the uuid
  re-pin — and the build checks afterwards, field for field, that every layout object in the file
  is still the Python object, so neither can smuggle a design fact in. (Measured 2026-09-24: three
  writers, four writes.)
- **One home per fact.** Defaults chosen 2026-09-23, each reversible by changing one refusal:
  - **Placement lives in `layout.core.py`, not `board.py`.** Owner, 2026-10-03: *"why is node.py selecting
    orientation and placement? shouldnt that be in the core and gen.place files?"* `board.py` is the circuit
    and its physics only; every geometric decision the AI makes (Place with its anchors and rotation, Region,
    a declared outline) is a lock in `layout.core.py`; `layout.gen.py` holds the resolved pose of every part.
    A `Place()` in `board.py` is refused (a fact, naming the file it belongs in). Owner, 2026-10-03: *"ensure we
    remove the functionality so the tool doesnt support board.py layout changes"* — no compatibility path, no
    deprecation window: `Place`, `Region`, placement keep-outs and the outline size are removed from `board.py`'s
    vocabulary, and the code that read them from there is deleted, not bypassed. (Superseded 2026-09-23
    default: placement in `board.py`, chosen only to avoid migrating the boards.)
  - The outline lives in `layout.core.py` when the author declares it (`Outline(width, height)`), and is then
    fixed; `Board()` keeps the stackup, layers and planes (physics) and takes no size. **It is optional** (owner, 2026-10-03: *"lets make board outline optional and we can make it
    based on the design, if we need an outline we can specify it"*): with no size declared, the tool derives
    the smallest outline that fits the design (parts, routing room, edge clearance) and writes it to
    `layout.gen.py` as build output. `Edge.Cuts` drawings in core are refused. If cutouts are needed,
    `Outline()` grows a field for them. The design is `docs/board-outline.md`.
  - Nets live in `board.py` only. Core copper names an existing net or says `net=None` (KiCad's
    no-net, for a floating spreader, a coupon, a rule area). A net `board.py` does not have is
    refused at load, naming the line. Splitting `GND`/`AGND` is a circuit decision and goes in
    `board.py`. Owner's words: *"Does it make sense for it be able to invent nets?"* — no.
  - `layout.gen.py` is written under `layout/<name>/`, not next to `board.py`, so it never lands in
    a source tree or in the owner's real board checkout.
  - **Schematic layout lives in `schematic.core.py`, not `board.py`** (2026-10-03, the same decision for the
    sheet). The tool lays the sheet out from the netlist alone and writes every resolved pose to
    `layout/<name>/schematic.gen.py`; the AI locks what it wants kept in `schematic.core.py`. `SchPlace`,
    `SchRegion`, `SchSheet`, `SchNet` (and the later `SchText`, `SchLabel`, `SchPower`) in `board.py` or in
    `layout.core.py` are refused naming `schematic.core.py`; `Net(wire_mm=)` and `SchStyle()` are refused. No
    compatibility path. Editing `schematic.core.py` redraws the sheet only; editing `layout.core.py` never
    redraws it.
  - **The board has no padding** (2026-10-09). `BoardSpec.padding` inset the box placement and routing fit the
    parts into (`layout.content_rect`), and no file could set it: `Board(padding=)` is refused, `Outline()` takes
    `width`, `height` and `at`, and nothing in `layout.core.py` wrote it. The only way to give it a value was to
    assign it after `Board()` (refute:split 2026-10-08: blinky's outline and R1 moved 15 mm). What it would express
    already has a home: the derived outline is fitted with the stackup's edge clearance, a declared one is the
    `Outline()` the author chose, and a part kept off an edge is a `Keepout` or a `Place` in `layout.core.py`. So
    the field is removed, not given a file: the content box is the outline, and an attribute `board.py` adds to the
    `BoardSpec` (`Board(...).padding = ...`) is refused because nothing reads it.

**What pcbc defends against in `board.py`** (2026-10-09, the lead's decision; the owner may override it). `board.py`
is trusted Python, run in-process. The guard refuses every layout that the pcbc API lets `board.py` express: a layout
constructor by any import path (`Place`, `Region`, `Outline`, `SchPlace`, ...), an attribute of a pcbc object
(`Board(...).size_mm = ...`, an attribute a `BoardSpec` has no field for), and a design field written directly
(`pcbc.language._doc().sch_regions.append(...)`, `.keepouts`, `.outline`, `.board = BoardSpec(...)`); each is a fact
naming the file the layout belongs in, and the API-level guard is kept complete. Deliberately patching pcbc's
internals from `board.py` is outside what pcbc defends against: rebinding a module global (`pcbc.language._refuse_layout_state
= ...`), changing a module constant (`pcbc.pcb_place.GAP`, `sch_auto.GUTTER`, a list in `sch_place`), an object whose
`__eq__` lies to the comparison, or a thread that writes after the check has run (refute:split 2026-10-09 showed all
four). No defence is built for those: a board author who does it has left the language, and a sandbox would cost the
in-process load every stage relies on.

## 3. KiCad stays: backend and arbiter, never a source

The owner asked whether to drop KiCad and have Python write the fab files directly, to reduce the
number of places truth lives. Decision: keep it.

- **It is the only check we did not write.** The worst defects in this project have been our own
  checks grading the wrong thing: a pair's skew improved while the pair was destroyed; an orphan
  guard whose slack grew with how well the pass worked; a build reporting `copper: verified` on a
  board with no copper. If Python writes the Gerbers and Python checks them, nothing independent
  looks at the board before JLCPCB does.
- **It already does the hard geometry**: zone fill (clearances, thermal spokes, island removal),
  every footprint's pad shapes and mask openings, silk text in a real font, the 3D model.
- **tscircuit ran the other experiment** (`docs/tscircuit-notes.md` §4): ~30 in-house checks, a WASM
  pour solver, a Gerber writer, a second short-checker because the first missed shorts — and the
  fab-fatal bugs that still shipped are the ones KiCad catches (dropped via drills, dropped inner
  layers, an outline the fab could not read). When their own checkers disagreed, their contributors
  exported to KiCad and ran `kicad-cli pcb drc`.

The `.kicad_pcb` is **the thing that gets checked, not a source of truth**: information flows into
it from the two sources and out of it only as a verdict. DRC runs on it because it is exactly what
becomes the Gerbers; a check on the Python model would let an emitter bug ship. Zone fills exist only
in the KiCad file, but they are derived from fields Python holds, so checks like "is this plane one
island" run there and that is fine.

## 4. The layout Python is a direct image of the KiCad primitives

Owner's words: *"make sure the layout python is directly migrated to kicad primitives."*

- One Python object = one KiCad primitive, field for field. No composite objects, no primitive
  split across objects, no intermediate format (not `copper.json`, not a router's own model).
- Every field KiCad 10 writes has a Python field. The bar is **zero unmapped**, measured by a census
  over the five boards and the probe fixtures, pinned by a test. Python names may stay
  (`Seg`/`Pour`/`DrawArc`) but the 1:1 table lives in `docs/layout-properties.md`.
- Lossless both ways: KiCad → Python → KiCad gives the same primitive; the emitted board decompiles
  back to `layout.gen.py` byte for byte.
- `layout.gen.py` writes every field. A hand-written `layout.core.py` line may omit values
  `constraints.py` derives (width, gap, drill, clearance); a value below the compiled minimum is
  refused, never silently widened — tscircuit's `TraceWidthSolver` is the cautionary example.

## 4c. Orientation marks: every part whose orientation matters carries one the fab can read

Owner, 2026-10-08: *"can we also look at adding the pin 1 dots and directions for diodes and whatever other
silkscreen is needed for fab to determine orientation?"* JLCPCB places by the silkscreen (their assembly FAQ:
placement "according to the silkscreen layer by default"); a missing mark holds the order, and a mark at the wrong
pin is worse than none (node's BME280 library printed its only visible dot at pad 5's corner). `src/pcbc/orient.py`
holds the rules; the numbers are its constants. Decided:

- **Who needs one (G1), measured, not assumed.** A part needs a mark when a turn of 90/180/270 degrees about its
  pads' centre lands every pad (pegs included) on a pad of the same kind and size and some numbered pad then sits on
  a pad of another symbol pin — unless the part is its own turned self: every pin named only by its pad number, a
  body outline the turn maps onto itself, not a diode (resistors, ceramic caps, inductors, two-terminal switches,
  plain headers). A keyed housing (JST XH) is deeper on one side, so it is not its turned self. **Round 5: the
  turned self is also declared.** A part's `part.py` may say the physical part is its own turned self —
  `symmetric=True` (a plain unshrouded header's posts: every quarter turn), the turns (`symmetric=(180,)`: a
  two-terminal switch on four pads, whose 90-degree turn lands pin 1 on pin 2's land), or `symmetric=False` (a keyed
  part: a box header, whose key is a notch no body box shows — measured, KiCad's IDC-Header_2x05_P2.54mm_Vertical
  F.Fab box (-3.18, -5.1)-(5.72, 15.26) is centred on its pads, so the box alone finds it its turned self). The
  declaration is what the pin names cannot say: the waist board's EasyEDA header symbols name their pins `P1`..`Pn`,
  so `pcbc check` failed J_SWD, J_UART, J_SALEAE and SW_DFU as orientation-sensitive parts that are not their LCSC
  pair. It is measured, not trusted: a declared turn holds only where the pads fit and the body box maps onto itself,
  on a part that is no diode and names no cathode or `+` pin; where it holds, the check's notes carry the fact (which
  turn, which pads land where); where it does not (a JST PH declared symmetric: its body box turned 180 degrees lands
  up to 0.69 mm off itself, measured on the waist board's J_CELL), the fact fails the part (§7b). A footprint that draws no
body box (no `F.Fab`, no `F.CrtYd`) gives the turn nothing to be measured against, so a declaration on it fails the part
with that fact (r5b refute: a keyed housing drawn on `F.SilkS` alone was exempt, its note saying a box nobody measured
mapped onto itself). A part that declares nothing is judged by its pin names as
  before. **Refused on parts whose pins are not interchangeable (owner, 2026-10-26: *"refuse symmetric on
  non-interchangeable parts"*).** `symmetric=True` or turns is accepted only where every pin a declared turn moves
  lands on an electrically interchangeable pin: both typed passive (or unspecified) and named by a number alone (`1`,
  `P1`, `Pin_1`) — a plain unshrouded header's posts, a two-terminal switch's terminals, a non-polar two-terminal
  part. On an IC, a transistor, a diode (kind `led`, prefix `D`/`LED`), a part with a cathode or `+` pin, or any part
  whose turn lands a pin on a pin of another name or type, or on a pad no pin has, it is a **load error** when
  `part.py` loads (`circuit.load_part`, `orient.refused_turns`), naming each turn and each pin that lands on one that
  differs, with its pad and its symbol type (§7b): `part.py U (…): symmetric=True is refused: turned 180 degrees pin
  VCC (pad 1, power_in) lands on pin GND (pad 3, power_in), …`. An IC is known by its pins, not its prefix (the
  waist board's TS-1187M-A switch is fetched with prefix `U`, pins `P1`/`P2`). `symmetric=False` is never refused.
  What the pins cannot say — a keyed housing whose pins are interchangeable by name (a JST PH declared symmetric
  loads) — stays the body-box measurement above, a check fact. Measured on the waist board's copies with
  `symmetric=True` added: its plain headers (PZ2.54-1X6P, PZ254-2-05, PZ254-2-20), the FH12 FFC, the JST PH, the
  TS-1187M-A switch and its inductors load; the W25Q128, LSM6DSL, DW01A, FS8205A and BAT54W are refused naming
  their pins. An IC or transistor
  (prefix U/IC/Q) whose pads fit one way only gets a pin-1 dot where there is room (JLC recommends one); no room is
  a note, not an error.
- **Which pin.** A two-terminal part with a pin named `K` is marked at the cathode (a bar), one with a `+` pin at the
  `+` (a `+`), every other at pad `1` (else `A1`). Read from `board.py`'s pin names, never from "pad 1".
- **A good mark (G2-G6).** Ink at least the fab's silk line and 0.40 mm across; 0.20 mm (else the fab's 0.15) from
  every mask opening and other silk, inside the board edge; outside every part's body (`F.Fab`'s box, else the
  `F.CrtYd` box: an EasyEDA courtyard is the body), so it is seen after assembly; within 1.0 mm of its pad's opening —
  of the body's edge when the pad is under the body (an LGA, a through-hole housing, a module); and it names its pad,
  twice over. *Within its part*: the nearest of the part's pads by 0.2 mm, or in line with its pad (its centre within
  the pad's span, as a chevron or a dot past the end of a row sits) and 0.2 mm nearer it than any other in-line pad of
  the part, none nearer. *Across parts*: its part 0.2 mm nearer than any other — each part's distance its nearest
  pad's opening, or its body's edge for a pad under the body (the nearest a visible mark can be). A **dot** (or a `+`)
  says nothing but "the pin nearest me", so it is read against every pad on the board — a resistor's, a fiducial's
  (round 2, refute:fab: node U5's and Q1's optional dots sat nearer a resistor's pad than their own pin 1). A dot is
  a dot by its shape, whatever the library draws it with (`orient.round_of`): a circle, an arc its stroke closes (the
  gap between its ends no wider than its line; KiCad's arc whose end is its start is the whole circle), a polygon of
  eight or more corners on one circle, filled or not (round 3, refute: C51118's dot is such an arc, read as directional,
  and node U2 kept it as its mark though it printed nearer C_VBUS.1 than U2's pin 1). A
  **directional** mark — a triangle's apex, a cathode bar across its pad — names its pin by its shape, and is read
  only against the parts that take a mark themselves: the decap hard by the ESP32's pin-1 chevron is not its pin 1
  (measured: by every pad, c3_usb's and node's U1 then have no legal spot at all).
- **Whose mark it is, measured.** A footprint's drawing is its footprint's. A board drawing (a `layout.core.py` or
  `layout.gen.py` line) is the part's it sits by — the across-parts measure above, over every part (a directional
  mark: every part that takes a mark), within 3.0 mm *so measured*: round 1's 3 mm from the pads made buck's J_IN
  dot, 2.9 mm from its pad but 0.35 mm from its housing, no one's once moved 0.1 mm. Farther from every part, a
  drawing is decoration, no part's mark. A dot by a resistor is the resistor's silk, not the nearest LED's mark.
- **What is not printed, and what fails.** A library mark that names another pin of its part, a library mark that
  names another part's pin or no part (whatever draws it, read as a board drawing is: a dot against every pad, a
  directional mark against the parts that take a mark, its own among them), and a library dot that names no pin of
  its part (two pads within 0.2 mm: the BME280's vent dot) are left out, each with its fact; fab's notes state the same facts, measured where the silk pass
  judged the mark. A `layout.core.py` mark of a part that names another pin, names none (a dot), or names its pin and
  breaks G2-G5 fails the build with a fact naming the line and the rule it breaks — nothing is generated beside it.
- **Kept, generated, failed.** A good printed mark (the library's, or a core drawing) is kept and nothing is added.
  Otherwise the silk pass generates one, after the library silk and before the references (a reference is hidden
  before a mark is): a filled `gr_circle` dot (0.40-1.00 mm, the pad's narrower side first), a filled `gr_poly`
  cathode bar (0.30/0.25/0.20 mm wide, the pad's width + 0.2 long, past the cathode's outer end), or a filled
  `gr_poly` `+`. G5's "within 1.0 mm" is the mark's nearest ink to its pad's opening (what `orient.judge` measures),
  for a bar as for a dot (round 3: the generator held a bar's *far* edge to it, which is what left C2286's bar no
  spot). **A part's own outline yields where its required mark must go** (the lead's rule, round 3, replacing
  round 2's "whole"): a good library mark is kept and nothing is generated; otherwise, when no spot clears the
  part's own library outline — its `F.SilkS` drawings that are not marks (`silk.is_mark`) — the search runs again
  without it, and if that finds a spot the outline is cut clear of the mark (`silk._trim`, the cut any board
  drawing makes in the library silk it crosses) and the rest of it prints, with a note in the build report. So the
  generated mark locked (its `layout.gen.py` line copied into `layout.core.py`) makes the same board. Another part's
  silk, a board drawing and an optional dot's part never yield. **New primitive use, no new primitive**: these are ordinary board `gr_*` objects on F.SilkS in
  `layout.gen.py` (one object, one KiCad primitive, §4), uuid from (board, part, pad); copying one into
  `layout.core.py` locks it — the pass then finds the part marked and generates nothing. The search is a grid
  (0.05 mm) over rings around the pad (or the body), ranked: clearance tier, biggest mark, the clearest of every
  other pin (to 0.6 mm), the nearest its pad. A required part with no legal spot fails the place stage with the fact
  (which part, which pad and pin, which turn fits, and how many of the spots tried each obstacle blocked, named); an
  optional one gets no dot, and a note says why.
- **Judged again on the emitted board.** The route stage measures the same rules on the board it emitted (each
  footprint's own silk plus the board's drawings) and fails on a part with no good mark or a mark naming another pin
  or part; fab writes the result under "Orientation marks" in `FAB_NOTES.md`.
- **Silkscreen to mask, all of it.** KiCad's DRC flags silk on a mask opening only where the two overlap
  (`silk_over_copper`; measured, refute-rules: a dot 0.05 mm from an opening passes it), so it is **not** the
  arbiter of JLC's 0.15 mm. `orient.silk_mask` measures every F.SilkS ink on the board — every drawing, mark or not,
  and every printed text's box — against every pad's mask opening; the route gate and fab fail on any nearer than
  the fab's clearance. KiCad's silk-to-silk check (`silk_overlap`) stays an arbiter: a mark moved onto its LED's
  bracket is three errors.
- **The placement file is JLC's frame, registered per part.** JLC turns a part from the zero of *its* footprint for
  the part's LCSC number (the EasyEDA footprint `easyeda2kicad` writes with `(property "LCSC Part" "C…")`; its
  origin is EasyEDA's footprint origin). KiCad's library footprints have their own zero: measured on the on-disk
  pairs, KiCad's SOT-23-5 lands on JLC's (the LMV321's, C7972) turned 180 degrees, KiCad's SOT-23-6 on JLC's (the
  TPS54202's, C191884) turned 270, KiCad's SOT-23 on the AO3400A's 180, KiCad's TSSOP-16 on the ADS122U04's 270, and
  KiCad's JST XH sits 180 degrees and 1.25 mm off JLC's. So `cpl.py` registers each part: JLC's footprint for its
  LCSC number (the board footprint itself when it records that number, else one on disk under the board's
  `components/` or the checkout's `components/` — what `pcbc fetch C… --into components` writes); for each quarter
  turn, every numbered pad turned and shifted (least squares) must land
  inside the board pad of the same pin, and every board pad be landed on; exactly one turn may land. Pads pair by
  number (a package's pin numbers are its datasheet's in both libraries), except a two-terminal part marked at its
  cathode or `+`, whose numbering is a library's choice: its cathode pairs with the pad JLC's own symbol (beside
  JLC's footprint, same `LCSC Part`) names the cathode. The CPL's rotation is KiCad's plus the turn, its centre
  KiCad's plus the shift turned with the part. **No JLC footprint on disk, pads that land at no turn or at two, a JLC
  symbol naming no cathode: a fact naming the part, its LCSC number and what is missing** (§7b). For a part whose
  orientation matters (it needs or gets a mark) it fails — at load since §4d, no longer at fab. A part that is its own turned self (G1: a
  resistor, a ceramic capacitor, a plain header, a two-terminal switch) keeps KiCad's rotation with the fact in the
  notes: turned 180 degrees it is the same part, and turned 90 no terminal lands on a pad (G1 measures both), so a
  zero 90 degrees off is a misfit JLC's placement preview shows, not a wrong part. (Refinement of the round-2 spec,
  which failed every part: no JLC footprint for any chip resistor or capacitor is on disk, so every board, the DS2
  Addon included, would fail fab on its passives.)
- **3D.** Each KiCad-library footprint names KiCad's own model by its library path (`${KICAD10_3DMODEL_DIR}/…`,
  as the KiCad library does): the review's 3D view shows the package, pin-1 bevel and all. A model the installed
  KiCad does not ship (the ESP32-C6-MINI-1's) is shown as no body.
- **Measuring tolerances (owner preference, 2026-11-07, answering docs/rust-architecture.md §20.10 question 13).**
  How near two measured things must be to count as the same, never a limit a board is held to: **pads coincide
  within 0.03 mm** (`FIT_TOL`: two pad centres, and two pad sizes, after a turn; library coordinates are written to
  0.01 mm); **a turned body lands on itself within 0.05 mm** (`BODY_TOL`: one step of the §5d grid, below which a
  turned body cannot be told from itself on the board); **a polygon is round within 10 % of its mean radius**
  (`ROUND_TOL`, with eight or more corners: a dot drawn as a polygon); **an edge part's two farthest courtyard reaches
  past its pads tie within 1 µm** (the edge-face tie: a tie is `place.edge_face` unless `rotate=` is written). Each
  came from the Python tree (`orient.FIT_TOL`, `orient.BODY_TOL`, `orient.ROUND_TOL`) or the place stage's length
  arithmetic in nanometres; the owner wrote them here so that none is an unsourced number.
- **Out, for now:** back-side parts (pcbc prints no back silkscreen; noted, not judged; their CPL is a fact); arms
  of a cathode `⊔` (the library bracket supplies them; the bar alone is one-ended).

## 4d. Parts: a part whose orientation matters is the LCSC/EasyEDA pair, registered when it loads

Owner, 2026-10-16 (approving the parts round, "yes to all 3"). Decided:

- **Which parts.** Orientation matters exactly where §4c G1 says it does — `orient.need`, read off the part's own
  footprint (pads and body) and its symbol's pin names: an IC, an LED, a diode, a polarised capacitor, a connector
  with a pin 1 or a keyed housing (G1 "required"), and an IC whose pads fit one way only (G1 "optional": it takes a
  pin-1 dot). Such a part **is** the symbol and footprint pair `pcbc fetch C…` writes for its LCSC number: both files
  record `(property "LCSC Part" "C…")` equal to the part's `lcsc=`, and every symbol pin has a pad (`pcbc score`, which
  `check_design` already holds every library part to). A KiCad-library land, a hand-drawn one, a symbol from
  elsewhere, a `Led()` (its pins are pcbc's, its land KiCad's), or no LCSC number at all: a fact naming the part, the
  rule (which turn of its pads lands which pin on another) and what each file records. Generic resistors and
  capacitors (`Resistor()`, `Capacitor()`) keep KiCad's lands: G1 finds them their own turned self.
- **Registration moves from fab to load.** When `board.py` loads, every part with an LCSC number is registered against
  JLC's footprint for that number (`cpl.registration`, the §4c rule unchanged: pads paired by number, a cathode or `+`
  by JLC's symbol, exactly one quarter turn landing) and the result is stored on the part (`Part.record`,
  `parts.record`). `pcbc check`, and the build's check stage, fail on it before anything is placed. Fab composes the
  stored turn and shift with where the board put the part (`cpl.stored_rows`) and decides nothing about JLC's
  footprint; a part with no stored record fails there. Back-side parts stay a fab fact: the side is a placement fact.
- **What fails at load.** A part whose orientation matters and is not its pair (above). A part whose orientation
  matters and does not register (with the pair it is JLC's own footprint, so it always does). **Any** part whose JLC
  footprint is on disk and lands on its pads at no quarter turn: a wrong land (a 0402 board land for a part JLC
  lists as an 0805) — before this, such a passive was a note. A part that is its own turned self whose JLC footprint
  lands at two turns (pads sharing a number) is registered at the unturned landing, either being the same part. Not a
  failure: a part that is its own turned self with no JLC footprint on disk (every generic chip resistor and capacitor
  today — no JLC footprint for one is fetched, and none is fetched without a reason); it keeps KiCad's rotation with
  the fact in `FAB_NOTES.md`, as §4c's refinement already said.
- **A declaration is refused at load, before any record (2026-10-26).** A `part.py` whose `symmetric=` turns a pin
  onto one that is not interchangeable with it (§4c G1) does not load: `load_part` raises with the pins named, so no
  board that uses it loads and no record is written. The record's measured facts (a body box off itself, no body box)
  stay check failures, as before.
- **Fetched text is data.** `pcbc fetch` writes the EasyEDA strings it puts in `part.py` (MPN, maker, category, pin
  names, file names) as string literals and one-line comments: `load()` runs `part.py`, and no fetched text may be code.
- **Known consequence, resolved (2026-10-17, again round 3).** EasyEDA's land for the examples' LED, C2286
  (KT-0603R), draws its body outline 0.3 mm from the pads (0.25 mm strokes, the cathode end chamfered), so §4c's
  generated cathode bar had no legal spot (all 351 candidates crossed that silk) and the place stage failed on D1
  in blinky, c3_usb and node. Its other silk is no good mark: a 0.25 mm dot at pad 1's corner names the anode (left
  out, G6), and a bar-and-stub glyph between the pads sits on the body (G4) and within 0.15 mm of pad 1 (trimmed).
  Whether a chamfered end counts as a cathode mark stays undecided (the anode end carries the same plain stroke).
  Round 2 had the whole outline give way; round 3 measured the cause: every one of the 351 spots held the bar's far
  edge within 1.0 mm, which G5 does not ask. Measured on G5's own reading, a 0.30 mm bar 0.90 mm past pad 2's opening
  clears the box by 0.20 mm, so the box prints whole and nothing yields.

## 5. Routing: in-house, deterministic, driven by the net's requirements

- **KRT is deleted, now, and the build is native only.** Owner, 2026-09-25: *"Do delete today's path. Use
  native only."* No `Board(router="krt")` fallback, no parity gate. Until the native router can finish a
  board, the build fails with one error per link it could not route; the example boards and the DS2 Addon
  may not complete for a while, and that is accepted. **Amended by the owner, 2026-10-17** ("yes to all 3
  decisions, continue"): a net the router cannot finish **keeps the links that did route** in `layout.gen.py`
  and on the board, with one fact per open link (its two ends, the layers searched, what blocked it), and
  the copper and DRC checks always run on what is there; no fab package ships while a link is open, and no
  check passes a link that is not routed (`ampacity._walk_pairs`: a station pad that joins nothing is
  `open`). Until then this read "the nets it cannot route are absent from `layout.gen.py`", per net: one
  failed link dropped its whole net, so KiCad's count could not say which links were really open and the
  dropped copper was never DRC-checked (the waist board: V3V3, V5 and VCM were 108 of 139 unconnected items,
  523 routed pieces of theirs unchecked). (Superseded plan, kept for the
  reasoning:) KRT was to go once the in-house router reached parity — as a **whole-board switch**
  (`Board(router=...)`), never class by class. Reason, measured: pcbc passes `--keep-input-copper`
  on every KRT step, so `!NET` is a target-list filter and cannot remove copper's presence; the
  safe-mixing rule the tree already records (R-S1) is "safe iff no later router step is left
  contesting the space you took". Five pcbc pattern classes mix safely today because they obey it;
  `chain` and wide `spine` broke ds2 because they did not.
- **The relaxer is not a repair pass, it is the embedder.** Its string-pull is the second half of
  the router. It stops running last on someone else's copper.
- **The corridor / gate-word "phase A" is not the plan.** The proof run (2026-09-22/23) showed node's
  38.97 mm elbow and the 30.62 mm good path cross the *identical* gate word — phase A cannot tell them
  apart; the defect is a shape choice inside a wide-open corridor. The spike that built the corridor
  did worst of three (failed the elbow, illegal copper). `docs/fp-router-plan.md` §3 is superseded
  on this point.
- **What replaces it: a cost field made only of derived numbers.**
  `cost = length + Σ pitch·tan(θ/2) + vias × via_price`, with `pitch = width + clearance` from
  `constraints.py`. It prices the disputed corner at 0.41 mm against the 8.35 mm it bought. The
  cost-field spike routed **buck 21/21, 0 DRC errors, 15.36 deg/mm** — better than KRT+relaxer
  (18.32) and the hand-routed reference (17.2) — with neither KRT nor the relaxer.
- **Pairs are routed as one object**, never as two nets. Every spike that routed a pair half alone
  beat the length and destroyed the coupling (99.5 % → 59.7 %). Embedded as one object the same path
  saved 16.56 mm and held coupling at 99.4 %. Before pairs are owned, **coupled length becomes a
  first-class verified number**: every KiCad pair metric improves when a pair stops being one.
- **The hard part is the dense connector.** On node the cost-field spike completed 105/110 links;
  4 of the 5 failures are at the USB-C connector. That is what KRT's special-case rescues exist for,
  and where the AI's locks earn their keep.
- **Status: the spike results are unverified.** The adversarial verifiers never ran (usage limit).
  Nothing is built from them until they do.

## 5b. Physics: a property of the net, or of a path between pads

Owner, 2026-09-28: *"I think it needs to be more specific than per net and should be instead between nodes
on net. for example high current path on net between nodes needs to have high current but the voltage
sensing is low current and just needs other properties."* The design is `docs/net-path-physics.md`.

- **Net (`NetReq`)**: what is the same at every pad of a node — voltage and the clearance/creepage it implies,
  the span (`max_mm`), keep-away from another net (net to net only), the node's charge budget (`pf_max`), its
  edge rate (`rise_ps`), its class. (O6, owner 2026-10-01: rewritten to match `docs/physics-subjects.md` §2.)
- **Path (`Path(net, *pads, ...)`)**: what belongs to the copper between named pads — current (a number or
  `{station: A}` draws, and so width and via count), layers, vias allowed and their budget, the reference
  plane (one per layer the copper runs on), single-ended impedance, length budget, `kind="feedback"`/`"sense"`.
  On a poured rail a Path's current is its stations' joints to the pour.
- **Pair / Bus / Loop**: what holds for two paths at once is a `Pair`'s (differential impedance, skew,
  uncoupled length, gap); what times two or more is a `Bus`'s (skew, clock); a loop's area is a `Loop`'s.
  Owner, 2026-09-30: *"Call it path"* — `Path()` replaces `Chain()` outright, no alias; a `Chain()` line
  is an error stating that `Chain()` is now `Path()`.
- **Each property has exactly one subject, and the tool accepts it nowhere else.** Owner, 2026-10-01:
  *"current is path and voltage is net ... make the tool only work for that, for example no current number
  for nets."* Current (and the width and vias it implies) is never written on a net. The full table is
  `docs/physics-subjects.md`. A branch no path names carries no declared current; the SPICE stage (§5c)
  solves where current really flows and checks every piece of copper against what it can carry.
- (superseded 2026-10-01) A branch no path names gets the net's numbers, never a path's current, and is listed in the report.
  A net-wide `NetReq(amps=)` keeps meaning "every branch can carry this" until a path names a branch.
  Since `docs/physics-subjects.md` PR 3 a branch no path names is the class floor and `NetReq(amps=)` is refused.
- **The router picks the most efficient route that meets every criterion of every path.** Owner,
  2026-09-30: *"if we need to change layers and 3 vias meets criteria then we do it"* — a layer change
  on a 2 A path places the via group its current needs; the via count is a cost like length, not a
  reason to refuse.
- Two junction rules in version 1: a sense path meets its net only inside its first station's pad, and
  a path that writes `amps=` is met by the rest of its net only inside its station pads (one current
  per link). (Version 1 also sized a net's own `NetReq(amps=)` links; that left with the net's current.)
- **A multi-pad end station is joined by a tee.** Owner, 2026-10-18: *"go with the tee for the VBUS jumper."*
  A Path end station naming several pads of one pin (USB-C `J1.VBUS`: `A4B9` and `B4A9`) gets one **lead** per
  pad, sized for its share of the station's current, an even split (amps/N; the compiled record and every fact
  that uses it say it is an assumption: the board files do not say how the mate divides the current); the
  leads merge into one **trunk**, the Path's link, sized for the full current, at one **tee point** near the
  station: within the station's span (its two farthest pad centres; 4.8 mm on `J1.VBUS`) of every pad's
  centre. Width, pad neck, via group and SPICE follow from the share for a lead and from the full current
  for the trunk. The junction rule allows exactly that merge, inside the tee's region (a disc around the
  point, `constraints.tee_radius`), and nothing else for the station: no pad-to-pad jumper, a trunk does not
  touch the station's pads, no other copper of the net ends on them. This replaces the explicit join of
  version 1 (the jumper the trial-2 facts showed could not be routed on c3_usb or node:
  `verify/trial2/vbus-jumper.md`). Design and measurements: `docs/net-path-physics.md` §1.2, §3.2, "The tee".
- **Copper laid before a current Path keeps that Path's station pads a way out.** A station pad of a current
  Path that has one exit keeps it, and a place for its link's via past it: a hop refuses a shape that takes
  it, and the pairs and the nets routed before the pad's own net route round it (measured 2026-10-18: `CC2`'s
  hop and `USB_DN` took `J1.B4A9`'s one exit on c3_usb and node before `VBUS` was routed). Facts, as §7b says,
  when it costs another net its route: the hop's refusal names the pad it would close.
- **Pad neck.** Owner, 2026-10-01 (*"ok do 1-4"*): where a path meets a pad narrower than the path's width,
  the copper may run at no more than the pad's own width for at most about 1 mm, and must end in
  full-width copper, a via group or a pour. Every neck is listed in the report; any other copper narrower
  than its path fails. (IPC widths come from long conductors; a short neck between a wide trace and the
  part's pad dumps its heat into both — TI's TPS54202 EVM leaves SW through a pad-width neck into vias.)
- **Switch-node copper may change layer** through a via group sized for its current; its copper area stays
  priced and measured. **2 oz stackups** exist alongside the 1 oz ones. **Placement keeps a path's exit
  corridor clear** of parts it attaches with `Place(to=)`.
- Version 1 leaves out return paths on a pour, router-enforced Kelvin junction rules beyond "a sense
  path starts at its first pad", and routed `Loop()` hops (a `Loop()` is a check on named pads only).
  Also out (refutation round 1, 2026-10-01): a sense path on a poured net (refused; the pour joins its
  far pad, so it is not Kelvin). A return current in a poured ground is not declared. A poured rail's
  draws are (`docs/physics-subjects.md` PR 8): each station's joint to the pour is sized for its own draw,
  and the pour itself stays `not rated: pour`, never `ok`.
  The examples migrate to the new form (owner: *"Yes migrate"*).

## 5c. SPICE is the last stage: proof the board meets its physical requirements

Owner, 2026-10-01: *"spice is the last interaction stage for ensuring we actually meet physical
requirements. We should be able to run spice without more info besides the physical requirements we
already defined."*

- **Design stays with the formulas** (`constraints.py`: IPC-2152, the impedance formulas): they turn a
  requirement into a width directly, deterministically, with a source. SPICE does not synthesise geometry.
- **SPICE runs after emit**, on the finished board: the copper the board actually carries, extracted to
  R/L/C, plus the parts' values, driven only by what `board.py` already declares (path currents, volts,
  loops, pairs). It is an independent check, like KiCad DRC — a check we did not write the physics of.
- **No new inputs.** If a requirement cannot be checked from what is declared (an IC's internal model, an
  edge rate nobody wrote), the stage says which requirement it did not check and why; it never asks for
  or invents a number. Failures are errors under §7b (facts, no suggestions).
- **Vendor models, optimistically.** Owner, 2026-10-01: *"We should optimistically use spice models for components
  if we can find them."* The tool looks for a part's SPICE model from its manufacturer (by MPN), keeps it
  beside the part (`components/<Mfr>/<MPN>/`), and uses it when it loads and runs in ngspice. A part with no
  usable model falls back to what the requirements alone can check; the report names, per part, the model
  used (source, licence) or why there is none. The AI never has to supply one. Only manufacturer sources;
  a model file is text and is checked for control commands before ngspice reads it.
- Decided 2026-10-01: a via or track is judged by the **solved** current, never a declared net current.
- **A load nobody declared, on a part with no model** (O1, owner 2026-10-01): the solve sees only declared
  currents (Path `amps=` and draws) and the loads of parts with a usable vendor model. A branch feeding a
  model-less part's power pin that no Path declares is reported "unmodelled part, not checked", never as an
  error; the author is not required to declare every load.
  Proposed, not yet confirmed by the owner: an
  unplaned stretch at a pad takes the pad-neck allowance; capacitor models are biased at their net's declared
  `volts=`; a vendor model is not used when the part's maker or MPN differs from its LCSC listing; vendor
  model files are not committed (a hash lock is). Details: `docs/spice-stage.md`, "Defaults".
- The engine is ngspice (installed; KiCad ships the same library). The design is `docs/spice-stage.md`.

## 5d. The grid: 0/45/90 copper, straight pad entries, parts on 0.05 mm

Owner, 2026-10-17 (*"yes, do all three after this round"*). Measured on dev 2446c83 before: buck 4 of 45 segments,
c3_usb 9 of 137 and node 8 of 122 were off 0/45/90 (3 to 13 degrees, and 1 nm on c3_usb's pair offsets), nearly
all the last hop into a pad, made by the router's min-leg tidy joining two vertices by a straight line.

- **Every track segment is exactly 0, 45 or 90 degrees**, on integer nanometres. The router builds every run from
  octile paths (`route_cost.Router.tidy` drops a vertex and rejoins its neighbours by an octile path; `legal`
  refuses anything else; a pair's offsets and cuts are re-made exact, `route_grid.snap_octilinear`). The build
  checks the board KiCad saved and an off-angle segment is an error naming its `layout.gen.py` (or core) line
  with the measured angle (`route_grid.board_grid_failures`).
- **A track enters a pad of its net straight, along a pad axis through the pad's centre; any jog is outside the
  pad.** The router's graph reaches a pad only by its axis stubs (centre to edge along an axis, then the turn);
  no lattice cell stands inside a pad of the net. Tap stubs, the relaxer and the direct pad-to-pad paths obey
  the same judge (`route_grid.entry_breach`), and the build checks the emitted board with it. A custom pad's
  anchor primitive lying inside its own copper polygon is not a pad anyone enters (`route_grid.entry_pads`).
- **Every part's origin sits on the 0.05 mm grid, in 90 degree steps** (r3, 2026-10-18: r2 held only the parts the
  generator chose, and every board's CPL had origins off it). Decided on integer nanometres.
  - What the generator chooses goes on the grid: a `Place(to=)` part moves outward along its attach direction to the
    next grid line and across it to the nearest one, a straight run's line included (the run is the search's first
    choice; where the partner pin's line is off the grid the pads sit under half a step apart and the router's jog is
    outside both, `pcb_place.grid_pose`); fiducials step inward onto it; a derived outline's edge groups move by whole
    grid steps, docking one step at a time and standing inside the fixed line by under one step.
  - A `Place()` written in CSS terms resolves onto the grid away from the side its box is written against: `left=8`
    puts the courtyard's left edge at 8 and the origin on the next grid line to the right of that, so the box keeps
    at least what the line wrote and moves under one step; `right=`/`bottom=` the other way; a centred box to the
    nearest line; an `edge=` part inward, so its inset only grows (`pcb_place.css_grid`). This is how such a line
    resolves, not a move of it (§6).
  - An origin a `Place()` writes itself, `at=(x, y)` or `from_box="origin"`, is a lock and is never moved: off the grid,
    or a rotation off 90 degree steps, the place stage refuses it, naming its `layout.core.py` line and the nearest
    origin on the grid (`pcb_place.pose_grid_failures`). The route stage asks the same of every footprint of the board
    KiCad saved (`route_grid.board_grid_failures`), with the segment rules above, open nets or not.
- **What the three rules together cost, and the two changes they forced** (r3-grid, measured on the five boards):
  - A pad on the grid stands up to half a step off a 2.54 mm header pin's line (1.27 mm is no multiple of 0.05), so a
    straight run between them jogs by that much outside both pads. pcbc's own min-leg rule (0.2 mm, from KiCad's
    `track_segment_length` warning) forgives exactly one such jog: a 45 degree leg of at most one grid step across,
    neither first nor last (`route_geom.SUBGRID_JOG_MM`). Without it the DS2 Addon lost three of its ten hops. KiCad
    still warns on the jog; it is not an error.
  - With every link reaching a pad along its axis, two links of a path at a one-pad station could share a stub and meet
    outside the pad, hanging the station off its feed (the DS2 Addon's VDDA at C4.1, R-X4). A path through a one-pad
    station keeps its links apart outside their station pads even with no field (`Constraint.through_paths`, the
    junction rule at contact only); a pair member's paths are routed as one object and are left out.

## 6. Placement: declared is authoritative, undeclared is solved

- A `Place()` the AI wrote is never moved by the tool. Greedy, file order, fail with an error —
  unchanged.
- Parts with no `Place()` are placed by the generator, and the objective is **the router itself,
  not a proxy** (judged 3–0). Measured: the channel map costs 12–70 ms per candidate and the search
  0.08–0.6 ms, so the router is a <2 % surcharge on a map any proxy also needs; an incremental map
  update runs in **2 ms median** on node with 0 mismatched gates in 81,907. This reverses the
  earlier "keep it greedy and fail" for undeclared parts only.
- First real test case, already measured: the shipped `rotate=90` on node and c3_usb is the worst of
  four rotations for the USB pair; `rotate=0` halves c3_usb's pair (20.7 → 9.3 mm) at the price of
  eight other moves. The machinery prices every alternative; nothing asks.

## 7. The AI is the driver; the generator does the bulk

The loop the tool exists for:

1. The AI writes `board.py`.
2. `pcbc build` places, routes, writes `layout.gen.py`, emits, and either passes every gate or
   fails with **errors** — each naming the file:line, the object and the measured numbers, never "look at the
   picture".
3. The AI reads `layout.gen.py` and the errors. Where judgement is needed — the connector escape, which
   way a pair goes, the micro's rotation — it copies a gen line into `layout.core.py` (or edits
   `board.py`) and rebuilds. The generator fills in around the locks.

The measurements say this split is right: the rule-based router handled the bulk of buck and failed
exactly where judgement is needed.

## 7b. Errors, not suggestions

Owner, 2026-10-01: *"Remove suggestions in tool, just throw errors if unable to complete."* When the tool
cannot complete something it stops with an error that states **what** failed and **why**, as facts: the
file and line, the part, pad, net or link, the measured numbers (width needed, gap available, current,
distance), and the object in the way. It never proposes an edit — no rewritten line to paste, no "try
`vias=True`", no `Place()` to change, no value to lower. Deciding the fix is the AI's job. A warning is the
same: facts about a placement the tool did not refuse, no proposal. An error must be **true**: it names the
real cause, never a guess (an error that blames the wrong part is a defect).

**What is in the way of an open link is measured, all of it** (round 5, r5b refute; `route_native.lift_blockers`). An
open link's fact names every object (a track, a via, a pad, a rule area) whose lifting alone opens a route the router
accepts, on the board as written, at the link's own numbers and rules, on the router's lattice and on 0.1 mm. No object
is left out by a ranking: the cells the link reaches from one end are flooded (bends and the via count not counted, so
the flood holds every cell any search reaches), and a route that lifting one object opens must leave that flood through
a cell that object alone holds, or through a stub or a direct path it alone refuses, so those objects are every
candidate; each is decided by the flood grown with it lifted, and the route itself by the router's search. The link's
own end pads are never named as in its way. Only when no object opens it alone are units lifted (a net's copper, a
part's pads), the same way.

## 8. How anything gets believed

The recurring defect in this project is not geometry, it is instrumentation: a check that measures
something adjacent to what it claims. Standing rules:

- Only a KiCad-backed check earns the word `verified`.
- Every gate judges the **emitted** board. Proven by mutation: corrupt one object in
  `layout.gen.py` and the build must fail, naming the line and field.
- Every number carries the command that produced it. A moved recorded number needs its measurement
  and its sentence.
- Nothing built from a spike or a panel is believed until independent verifiers have tried to refute
  it with their own comparators, not the implementer's.
- Determinism byte for byte, including from two different build paths.
- A serialized routing-problem file is written next to every refusal (borrowed from tscircuit), so a
  failure becomes a fixture in one command.

## 9. Where things stand (2026-09-25)

**Step 1 finished and verified (bridge):** KRT still routes; its board is decompiled to `layout.gen.py`
and the final board is emitted from that Python. Seven adversarial rounds; 1011 tests green under
KiCad+KRT (independently re-run). Mechanisms that carry over to the native generator unchanged: every
KiCad field as a Python field, the emitter, load-time validation of core lines by a KiCad round trip,
stamps built by tracing what each stage opens, every gate on the emitted board, fab equality with exact
fills. Open small fixes: a timeout on every kicad-cli call (a 1e20 text angle hangs DRC), refuse a
rotated text box (crashes KiCad), classify "written by this stage" by what the stage wrote not by mtime,
stamp KRT by a hash of its source, check the fill the Gerber export makes. Open owner question: may
`board.py` / `layout.core.py` do I/O beyond importing sibling modules (recommended: no).

**Next: the native generator** — placement and routing that read the Python model and write Python
objects, with the cost-field router (§5) as its starting point.

### Earlier status (2026-09-23)

**Built and independently checked:** step 1 of §1 — route as before, decompile to `layout.gen.py`,
emit from Python, every gate on the emitted board, Seg/Via locks working, byte-identical builds from
different paths, 834 tests green under KiCad+KRT.

**Open, each with a reproduction, fix round running:** fab's ampacity gate still reading the router's
sidecar; core able to invent nets; the fab copy of the board losing Python uuids; two unmapped zone
fields (per-layer hatch offset, arcs inside polygon outlines); a pour lock on the plane net not
holding against KRT's pour step; a refused route leaving the build stuck until `--force`; a dangling
core via not traced to its line.

**Next:** verify the three router spikes adversarially; then step 2 — the generator becomes the
router, KRT swapped out underneath without changing the file format; then solved placement.

## Superseded

- `docs/fp-router-plan.md` §3 (corridor phase A) and its stage list built on it — see §5. Its §2
  (what pcbc does today, measured) and §6 open problems remain useful; §6.1's "29 %" has no source
  (measured 11.4 %, 6.6 % with the per-face test) and §6.2's ds2 figure does not reproduce (buck
  13/21 at 44.2 unrelaxed, ds2 37/51 at 30.1; relaxed, both beat the shipped boards).
- `docs/roadmap.md` item order — the layout language and the generator come before hierarchy and
  capability limits.
- Grok's session plan (`~/.grok/sessions/.../01a09872-.../plan.md`, 2026-09-22): its three-file model
  is adopted; its "out of scope: reusing route_geom / route_scene / route_relax / patterns" is
  rejected (the owner asked for the opposite, and those modules are the clearance judge and the
  embedder); its one-pass L-bend generator with no search is rejected (it would route almost nothing).
- Grok's `build.py` edit that disconnected the router and deleted the gates — restored in step 1.

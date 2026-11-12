# pcbc after the head-to-head: decision synthesis

## Decision

**Choose option 2 (spec-and-verify over a KiCad project the model edits), provisionally, with a kill switch to option 3.** Reviewer tally: four say option 2 holds with conditions, one says option 3 is better.

How strong each part of the decision is:
- **Option 1 is rejected, firmly.** It means a pcbc pipeline that is the only route to copper. pcbc ranked 5th or 6th in all 6 blinded panels, on both boards, in both runs. It had a span false claim (7.30/7.50 mm reported as met), a routed hot loop 1.7x larger (5.06/4.93 against 2.85-3.00 mm²), a label-only schematic (1.5/5) and the worst pair.
  - The Rust rebuild fixes two Python defects: the span check now measures the farthest pad pair, and build speed went from 1-3 min to seconds.
  - It keeps the indirection the experiment measured: model, then pcbc vocabulary, then KiCad.
  - Its step 5 has no router, so the AI draws every track either way.
  - It cannot ship a board today: `verify`, `fab` and `tool` all return `cli.not_yet`.
- **Option 2 over option 3 is not shown by this experiment.** The only physics edge for limits over kicad was the SW width (0.80 against 0.50 mm), and it is confounded:
  - It came from one prose number in limits.md (IPC-2221 at a 10 C default rise) that SPEC.md calls unstated. The .kicad_dru enforces no path width.
  - kicad-r1 worked out the same physics itself and disclosed about 21 C.
  - Both limits runs reached 0.8 mm by routing SW under U1, which TI SLVSD26C §7.4.1 forbids. Both kicad runs rerouted to obey it.
  - On the blinded panel kicad leads 2.17 to 2.83, but the buck ranks tie exactly. Stratified by board, p is about 0.22, and the panel could partly tell the arms apart by style.
  - On c3_usb the compiled pair guidance (0.127/0.127 mm at "119 Ω", outside the formula's validity) was wrong. limits-r2 did better by overriding it.
- **So option 2 rests on the owner's stated goal, not on this data.** The goal (direction §0) is physics specs as the main input, plus "runs that validate the requirements". The deciding piece, a pcbc verifier gating a board the model edited, was never run in any arm. Option 2 is a build plan with one cheap experiment in front of it, not a measured result.

**Kill criterion (owner's call; recommended default).** Build `pcbc verify` first (it is the smallest new piece). Then run the gate experiment below. If pcbc verify does not catch strictly more of the seeded violations than a checker the model writes from the same SPEC, with zero false passes, fall back to option 3:
- keep a SPEC template that states the physics and the policy (rise, neck rule, datasheet layout rules);
- keep compiled limits as markdown;
- park the rest of pcbc.

## Errors found in the evidence, and whether they change the outcome

| # | Error | Changes outcome? |
|---|---|---|
| 1 | RESULTS credits the SW-width gain to pcbc's compiler. It was a prose number at a default 10 C rise that SPEC withholds (an input confound), and the .kicad_dru plays no part. | **Yes.** It withdraws RESULTS' "option 3 not supported". |
| 2 | Both limits runs routed SW under the IC, against TI §7.4.1 ("do not allow switching current to flow under the device"). Neither the harness nor the write-ups scored this. | **Yes.** The limits arm's only physics "win" traded away a datasheet requirement. |
| 3 | RESULTS: limits "matched or beat both other arms on every measure". False: kicad beats it on panel rank, schematic (4.00 against 3.33), smallest buck (362 mm²), smallest c3 board (702 mm²) and off-angle segments (12 against 16). | Yes, together with #1: limits and kicad cannot be told apart. |
| 4 | RESULTS says the losses "trace to the pipeline". In both buck runs the designers locked every part with `at=` and ran with router and patterns off, so the hot-loop orientation and the floor-width trunks were model choices. The auto-placer and router were never exercised. | **Yes.** "Drop the engines" becomes "park the engines". The evidence neither supports nor refutes them. |
| 5 | RESULTS lists "physics verifiers run on any .kicad_pcb" as something to keep. That does not exist: Rust `decompile` reads only pcbc's own footprint bodies (board.rs:509-517), the judge's topology rules need `link=` keys, and `pcbc-verify` is unbuilt. | **Yes.** Option 2 becomes a build plan with a value gate. |
| 6 | RESULTS: "a KiCad user gets the same fab hygiene with a rule file". Untested, and contradicted: limits had the rule file and still shipped 16 off-angle segments and silk faults. | Adds a condition: fab hygiene stays as hard checks. |
| 7 | pcbc's own example library supplied the J1 footprint (md5 match), with VBUS/GND pads 0.10 mm apart. It caused the JLC DRC failures on every c3_usb arm. Rust compile flags it against IPC-2221C 0.13 mm, but exempts a part's own pads from JLC's 0.15 mm SMD rule (`pads_of_one_part` = 0, pcbc-place/src/lib.rs about line 301). | Part proving is not yet a proven asset. Adds a condition. |
| 8 | RESULTS understates pcbc's hot loop ("all arms 2.8-3.1 mm²"). EVIDENCE's 5.06/4.93 is correct. | No. The error favoured pcbc. |
| 9 | The pair ranking rests on one side-ground field solve per arm. On microstrip-only numbers pcbc-r2 (161 Ω) beats kicad-r1 (173 Ω). | No. It weakens "worst pair" a little but not option 1's rejection. |
| 10 | "pcbc defaults ruled out coplanar ground": the language accepts an F.Cu GND plane, but the impedance model gives it no credit. | No. It is a fixable model gap. |
| 11 | Pseudo-replication: the two buck pcbc schematics are byte-identical, and the 3 lenses are one model. The real n is about 4 designs × 3 correlated reviewers. | No for option 1 (robust). Confirms kicad and limits are noise apart. |
| 12 | The time penalty is driven by buck and round 1. Excluding the round-1 buck runs: kicad 36.7, limits 40.2, pcbc 41.0 min. On c3_usb pcbc-r2 was the fastest run. | Weakens the cost argument against option 1; the outcome stands. |
| 13 | The requirement language was never written by the model: the lead pre-wrote buck.py and c3_usb.py, and every arm read SPEC.md, which is rendered from it. | The value of option 2's "main input" is untested. Adds a gate arm. |
| 14 | Instrument mixing: minutes as mtimes (44.8/37.1/36.7) against wall time (46.8/40.0/39.3), and an unblinded LLM judge against the blinded panel. Also, "165 suggests the box differed" is wrong: every prompt is the same. | No. |
| 15 | Missing scale evidence: Python waist routing stalled at 19 open nets after 12.5 h; router-decision.md has no entries; the Rust placer was never tested in the h2h. | Bounds scope: the h2h conclusions apply only to DS2-class boards. |

## Conditions on option 2 (merged from all five reviewers)

**Keep (exists in Rust):**
- the requirement language (board.star);
- the limits compiler (limits.md, .kicad_dru, net classes);
- pcbc-physics;
- netlist parity;
- part proving;
- fab export;
- the Rust farthest-pair span check (objective.rs:497-519; verdict at lib.rs:700-738);
- explicit `temp_rise_c` on paths (paths.rs:116,168-176).

**Add (new work, in this order):**
1. **A .kicad_pcb reader that accepts any footprint as placed.** Generalise `pcbc-kicad::board::decompile`, or read through pcbnew/IPC as the h2h `measure.py` did. Until this exists, "verify any board" is a plan.
2. **Link attribution inferred from copper and stations.** KiCad groups named `pcbc:link:<net>:<from>><to>` are an optional hint only. A disagreement between a group and the inferred link is reported, never trusted.
3. **Arbiter isolation.** `pcbc verify` copies the project into a fresh pcbc-ext run directory and overwrites `.kicad_dru`, net classes, rule severities and DRC exclusions with the copies compiled from the spec. Any difference from the project's own copies is a reported fact. It then runs `kicad-cli pcb drc --refill-zones --schematic-parity` and ERC. In the h2h nothing enforced this, and c3_usb limits-r1 shipped stale zones.
4. **Parity from spec to KiCad:**
   - the spec netlist against the schematic, and against the PCB pads (KiCad's own sch-to-pcb parity is not enough, because the model writes both sides);
   - each placed footprint against its proven part;
   - the board stackup against the fab profile. Impedance reads the spec's stackup.
5. **No self-grading.** Model claims are never verdicts (the false-claim mean was 0.75 per run in every arm). Every custom verifier needs a known-answer test, and a second method where one exists.
6. **A commit gate as a verdict difference:** `pcbc verify --baseline <prior>`, runnable as a git hook. No tool session needed.
7. **A review lens.** Emit a derived one-primitive-per-line text of the board (`prim_line`) and of the sheet, so decisions can still be reviewed as a diff. It is never read back as a source.

**Fix before any verifier counts as an asset:**
- **Pair:** add a coupled coplanar-with-ground (diff CPWG) structure; `cpwg()` already exists for single-ended lines. Refuse geometry outside a formula's validity range. Correct the c3 limits guidance (0.127/0.127 mm at "119 Ω").
- **Hot loop:** wire `loop_measure` into a verdict on routed copper. With no budget, report the loop area and nH as evidence, never "not checked" alone.
- **Path widths:** report each width against an explicit rise and standard. Count necks. Flag trunks laid at exactly the floor where there is room to widen.
- **Datasheet layout rules as requirements** (for example "no switching current under the device"), scored by verify and by the harness.
- **Part proving:**
  - check intra-footprint pad gaps against the fab's SMD rule (see the owner's calls);
  - flag missing 3D models;
  - make J1 a known-answer test.
- **Fab hygiene as hard checks:** 0/45/90 angles, the 0.05 mm grid, silk to pad, fiducials.
- **SPEC:** the "unstated" list must either be resolved or defaulted visibly (rise, neck policy), so every arm and every checker reads the same policy.

**Optional, parked or dropped:**
- **Optional:** `pcbc-place` as `pcbc place --draft`, writing poses into the KiCad project from the model's anchors and `to=` intents. It is the only layout engine with measured scaling (waist copy: 228 parts, 0 errors, about 4-6 s; 252 parts in about 14 s). It never gates.
- **Parked:** `pcbc-sch`, the judge's `draw`, and `pcbc tool`.
- **Dropped:** the Python native router (failed at scale), and the planned `pcbc-route` and `pcbc-tool` crates.
- **Bulk routing at scale:** decided only by the S2 measurement below. Freerouting as a separate process is the default candidate.

**Scope:** the h2h results transfer only to boards of the DS2 class (about 30 parts, 2 layers). Nothing was measured on 4-layer, congested or 50+ part boards. Edge v2's label-only, model-made schematic shows readable model-drawn sheets at 300 parts are not established either.

## The gate experiment (run before major verify work beyond items 1-3)

- **Arms**, 2-3 runs per cell on buck and c3_usb:
  - (i) kicad, with SPEC stating the rise, the neck policy, the datasheet layout rules and the B.Cu pour assumption;
  - (ii) limits;
  - (iii) limits plus `pcbc verify` as the gate;
  - (iv) kicad plus a checker the model writes itself.
- **Seeded mutations:** span, neck, pair, hot loop, SW under the device, and a footprint pad gap. Score caught violations and false passes for (iii) against (iv).
- **Requirement-language arm:** the model writes board.star itself.
- **Harness fixes first:** the annular-ring formula, the per-segment pair rule, the IPC-2152 no-plane rubric, and scoring of datasheet layout rules.
- **Scale (S2, separate):** a waist-board region, model draw-only against model plus Freerouting. Measure open nets, DRC, Path/Pair verdicts, tokens and wall time. Log it in docs/router-decision.md.

## Architecture for option 2 (one page)

**Sources of truth.** This amends direction §2. Nothing is ever synced back from KiCad.
- **board.star** is the only source for the circuit, physics, fab profile and parts. It covers what the board must be and how good it must be.
- **The KiCad project** (.kicad_sch, .kicad_pcb) is the only source for decisions: placement, copper and sheet drawing. layout.core, schematic.core and the gen files retire.
- **Derived only, regenerated every run:**
  - limits.md, `.kicad_dru` and net classes, written into the verify copy;
  - verdicts;
  - the prim-line review text;
  - the fab package.

**What the model edits.** board.star (requirements, with the owner reviewing the diff) and the KiCad project, through pcbnew scripts or the editor. Optionally, `pcbc place --draft` seeds poses. The model never edits the arbiter's inputs; if it does, verify overwrites them and reports the difference.

**What checks what:**
- **`pcbc check`** checks the spec itself: circuit, part proving and the spec's internal consistency.
- **KiCad** checks geometry and connectivity with pcbc-compiled rules (DRC, ERC, parity). It is the arbiter pcbc did not write.
- **`pcbc verify`** checks physics against the spec:
  - span, path width and rise, necks, pair impedance (CPWG), hot loop;
  - Kelvin, station order and tee, using inferred links;
  - spec-to-board netlist parity, part parity and stackup parity;
  - fab hygiene.
- **Model claims** carry no verdict weight.

**Two speeds:**
- **Fast (milliseconds to seconds):** `pcbc verify --fast` reads the .kicad_pcb and runs the Rust judge rules that need no KiCad, plus closed-form physics. The judge already measures 57.5 ms for a full judgement and at most 5.7 ms per edit at 502 tracks.
- **Full (seconds to minutes):** isolated KiCad DRC with zone refill and regenerated rules, ERC and parity, later ngspice and openEMS, `pcbc fab`, and the `--baseline` gate.

**Rust crates** (about 52.8k lines in total):

| Status | Crates |
|---|---|
| **Keep** (about 28.8k) | pcbc-model 5008 (trim layout decision types), pcbc-lang 5099 (drop the layout.rs and sch.rs vocabularies when parking), pcbc-check 3920, pcbc-compile 4299, pcbc-physics 3771, pcbc-geom 637, pcbc-ext 481 (the isolated runner), pcbc-cli 1546 (reshaped to check / compile / verify / fab [/ place --draft]) |
| **Keep and rework** | pcbc-kicad 3752: generalise the board reader and park the sheet writer (754). pcbc-judge 5047: scene, numbers, topology with inferred links, verdicts and dru (about 2.9k) become the verifier; park draw.rs, lines.rs and their tests (about 1.4k). pcbc-stage 2848: keep files.rs and the copper KiCad judgement; park sch.rs, place.rs and draw.rs. |
| **Optional** | pcbc-place 8631, kept compiling as `place --draft`, never in the gate |
| **Park** | pcbc-sch 7783 |
| **New** | pcbc-verify (requirement-to-checker dispatch, isolation, parity, baseline difference) and pcbc-fab (kicad-cli Gerbers, BOM/CPL, hygiene checks) |
| **Drop** | the planned pcbc-route and pcbc-tool |

## Owner's calls (recommended defaults)

1. **The kill threshold for option 2.** Default: pcbc verify must catch strictly more seeded violations than a model-written checker, with zero false passes. If not, fall back to option 3.
2. **The default rise when SPEC states none.** Default: no silent default. Make `temp_rise_c` required on every current-carrying Path; if the owner wants one, use 10 C under the larger of IPC-2221B and IPC-2152, shown in SPEC as a stated default.
3. **The intra-part pad gap rule.**
   - Today Rust judges a part's own pins only against IPC-2221C (0.13 mm) and exempts them from JLC's 0.15 mm SMD rule. JLC's DRC flagged J1 at 0.10 mm.
   - Default: part proving warns below the fab's 0.15 mm and fails below the mask-bridge minimum (0.13 mm), with the KiCad library footprint offered as the fix.
4. **Placer status.** Default: keep it as an optional `--draft`, since it is built and measured. Revisit after the S2 measurement.
5. **Bulk routing for the waist board and Edge v2.** Default: Freerouting as a separate process for non-Path nets, after the model locks the spec-critical links. Confirm with S2 before relying on it.
6. **Whether to rerun the h2h on Rust once steps 6-8 exist.** Default: no. The gate experiment above answers the open question more cheaply.
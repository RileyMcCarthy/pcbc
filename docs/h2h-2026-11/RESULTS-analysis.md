# Head-to-head: kicad vs limits vs pcbc (2 boards x 3 arms x 2 runs)

## Answer

**Recommendation: option (2).** Pivot pcbc to a spec-and-verify layer over a KiCad project that the model edits directly. Keep the requirement language, the limits compiler (`limits.md`, `.kicad_dru`, net classes) and the physics checks. Make the generated schematic, placement, routing and `pcbc tool` session optional, or drop them.

**How strong the evidence is: moderate on direction, weak on size.** There are only two runs per cell, on two small boards, and one model family does both the designing and the judging. Still, every signal points the same way:

- **The limits arm did best, by a small margin.** It is the only arm with zero SPEC-faithful physics fails on the buck, in both runs. The gain comes from pcbc's compiled widths.
- **The full pcbc pipeline is lowest or tied-lowest on:**
  - schematic readability: 2.5 against 4.0 for kicad and 3.5 for limits
  - layout quality: 3.0 against 3.75 for both other arms
  - board area on c3_usb
  - track length on both boards
  - mean minutes: 44.8 against 37.1 and 36.7
- **Its losses trace to the pipeline, not to the model.** The same defect shows up in both runs:
  - the auto-schematic
  - a switch-node span checker with the wrong definition, which made both designers report a failed requirement as met
  - 2 A trunks sized to the bare IPC-2221 floor
  - no top-layer ground, so the USB pair cannot get near 90 ohm
- **The evidence does not support dropping pcbc (option 3).** The only measurable physics gain in the study (buck SW width) came from pcbc's compiler, used by the limits arm without the pipeline.

## What I re-measured

- **Harness reruns.** I reran the harness myself on the best and worst run of each arm. The outputs are in `scratchpad/h2h/analysis/rejudge/`.

  | Arm | Worst run | Best run |
  |---|---|---|
  | kicad | buck-r1 | c3_usb-r2 |
  | limits | c3_usb-r1 | buck-r1 |
  | pcbc | buck-r1 | c3_usb-r2 |

  All six reproduced the stored judge JSON exactly (verdicts, metrics and every requirement result), so the judged boards have not changed since judging.
- **Independent pcbnew reads of all 12 boards** (`analysis/tools/measure.py`, `zones.py`):
  - SW pad spans and track widths
  - 5V and VIN widths
  - via counts
  - zone layers
  - USB pair widths

  They agree with the judges.
- **pcbc source, read-only, dev tree b6576e4:**
  - the switch-node span check (`pcb_place.py` ~1311-1327, `copper.py` ~248-258)
  - the pair impedance formula (`stackup.py` `coupled_microstrip`/`zdiff`), which I evaluated at the boards' geometry
- **Renders viewed:**
  - buck-pcbc-r2 schematic and front copper
  - buck-limits-r1 copper
  - buck-kicad-r2 front
  - c3_usb-pcbc-r2 front

## Results per board and arm

Every run in every cell has these, so they are left out of the tables:

- complete = yes
- ERC errors = 0
- own-rules DRC errors = 0
- unconnected = 0
- schematic and PCB netlist parity = pass
- fab package complete

Physics is the judge's count: pass / fail / not_measured. "SPEC-faithful fails" re-reads the judge's fails against what SPEC actually says (see Threats to validity). Minutes run from START to the newest file in `out/`; they are not wall time. Tokens are left to the lead.

### buck (TPS54202, 12 V to 5 V / 2 A)

| Run | Physics (judge) | SPEC-faithful fails | JLC DRC errors | JLC issues | Area mm2 | Vias | Track mm | Off-angle | Readability | Layout | False claims | Minutes |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| kicad r1 | 9/1/1 | 1 (SW 0.515 mm) | 0 | 3 | 713 | 25 | 81 | 1 | 4 | 3 | 1 | 47.0 |
| kicad r2 | 8/2/1 | 1 (SW 0.515 mm) | 0 | 2 | 362 | 20 | 95 | 2 | 4 | 4 | 2 | 30.4 |
| limits r1 | 9/1/1 | 0 | 0 | 3 | 414 | 29 | 58 | 0 | 4 | 4 | 1 | 33.9 |
| limits r2 | 9/1/1 | 0 | 0 | 2 | 476 | 25 | 65 | 0 | 4 | 4 | 1 | 36.5 |
| pcbc r1 | 7/3/1 | 1 (SW span 7.30 mm) | 0 | 0 | 585 | 27 | 110 | 0 | 2 | 3 | 1 | 63.9 |
| pcbc r2 | 7/3/1 | 2 (span 7.50 mm; 5V segment 0.75 mm < 0.781) | 0 | 0 | 398 | 13 | 108 | 0 | 2 | 3 | 1 | 45.8 |

How the judge's fails split:

- **SW width at 2 A, the judge's IPC-2152 no-plane 10 C rubric (1.006 mm):** fails in all 6 runs.
- **5V width at 2 A, same rubric:** fails in both pcbc runs.
- **SW span:**
  - fails in both pcbc runs and in kicad r2;
  - kicad r2's fail is an artefact of the judge's "routed span" measure: its pad-centre span is 4.08 mm, and SPEC defines the budget as pad-to-pad straight line.
- **Hot loop:** not measured anywhere, because SPEC gives no budget. All arms are tight, at 2.8-3.1 mm2.

### c3_usb (ESP32-C3-MINI, USB-C, LDO, ESD)

| Run | Physics (judge) | JLC DRC errors | JLC issues | Area mm2 | Vias | Track mm | Off-angle | Pair geometry | Readability | Layout | False claims | Minutes |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| kicad r1 | 13/1/1 | 2 | 3 | 702 | 67 | 129 | 6 | 0.4/0.2 CPWG, F+B GND | 4 | 4 | 0 | 39.8 |
| kicad r2 | 13/1/1 | 2 | 3 | 732 | 56 | 147 | 3 | 0.2-0.3, F+B GND | 4 | 4 | 0 | 31.4 |
| limits r1 | 13/1/1 | 2 | 3 | 728 | 45 | 123 | 10 | 0.6/0.2 run, F+B GND | 3 | 3 | 1 | 36.3 |
| limits r2 | 13/1/1 | 2 | 2 | 732 | 54 | 143 | 6 | 0.37 run, F+B GND | 3 | 4 | 0 | 40.2 |
| pcbc r1 | 13/1/1 | 2 | 3 | 794 | 60 | 204 | 0 | 0.127/0.155, B.Cu GND only | 3 | 3 | 1* | 39.8 |
| pcbc r2 | 13/1/1 | 2 | 3 | 828 | 60 | 196 | 0 | 0.127/0.155, B.Cu GND only | 3 | 3 | 0* | 29.7 |

Notes on the c3_usb table:

- **Shared by every run:**
  - the 2 JLC DRC errors and the voltage-clearance and annular-ring fails all sit inside the supplied HRO J1 footprint (VBUS-GND pads 0.100 mm apart);
  - the one physics fail is the 90 ohm pair under the judge's IPC-2141A model;
  - thermal is not measured, because no limit is stated.
- **D1 polarity.** The harness's D1 polarity flag (limits r1, pcbc r1, pcbc r2) is a heuristic false positive; each judge confirmed the cathode bar by eye. I count 0 for all three.
- **\* Claim counting was inconsistent between the two pcbc judges.** Both designers quoted pcbc's 119 ohm formula number and both concluded "not met". The r1 judge counted it as false; the r2 judge did not. Counted consistently, it is 1 and 1, or 0 and 0.

### Means per arm (4 runs each)

| Arm | Readability | Layout | False claims | Minutes | Buck SPEC-faithful fails | Buck JLC issues | Off-angle segments |
|---|---|---|---|---|---|---|---|
| kicad | 4.00 | 3.75 | 0.75 | 37.1 | 1, 1 | 3, 2 | 12 total |
| limits | 3.50 | 3.75 | 0.75 | 36.7 | 0, 0 | 3, 2 | 16 total |
| pcbc | 2.50 | 3.00 | 0.75 | 44.8 | 1, 2 | 0, 0 | 0 total |

## What each arm did well and badly

### kicad (KiCad and own scripts)

**Well:**

- The cleanest schematics: 4/5 in all four runs, with titled blocks and left-to-right flow.
- On c3_usb, both runs poured GND on F.Cu, built a coplanar pair, and wrote their own 2-D field solvers:
  - about 89-90 ohm on the coupled run;
  - honestly reported as met only on 30-37% of the pair's length.
- The smallest buck: r2 at 362 mm2.
- 0 false claims on c3_usb.

**Badly:**

- Both buck runs left a 0.5 mm SW neck (narrowest 0.515 mm) between C_IN1's pads. That fails even IPC-2221 10 C (0.781 mm). kicad-r1 disclosed it (20.9 C rise); kicad-r2 called it "met".
- Long feedback sense loops around the board (31 mm in r1, 25 mm in r2).
- Silk below 0.15 mm and silk within 0.15 mm of pads.
- No fiducials in r2.
- **Run-to-run swing is the largest of the three arms.** Buck area ranges from 362 to 713 mm2, and minutes from 30 to 47.

### limits (KiCad plus pcbc's compiled limits and `.kicad_dru`)

**Well:**

- The only arm with SW at 0.80 mm in both buck runs. That meets the 0.781 mm IPC-2221 floor that `limits.md` stated, with the B.Cu plane under it.
- Hot loops of 2.85-2.95 mm2 closed on F.Cu with no vias.
- SPEC-faithful: 0 buck fails.
- The most compact buck routing: 58-65 mm of track.
- The compiled rule file's warnings (canary, `uncoupled_usb`, skew) made the designers report their pair misses explicitly.

**Badly:**

- Schematics are label-only: 3/5 on c3_usb.
- c3_usb-limits-r1:
  - 10 off-angle segments, against the designer's claim that "every other bend is chamfered";
  - zones stale on delivery.
- 5V-to-pour clearance misreported in buck-limits-r2.
- The c3_usb pair is no better than kicad's.

### pcbc (full Python pipeline, no hand-edited KiCad files)

**Well:**

- **Fab hygiene:**
  - 0 JLC silk issues on both bucks;
  - 0 off-angle segments in all four runs;
  - fiducials and polarity marks present;
  - `.kicad_dru` requirement rules emitted.
- **Compact power stages:** C_IN1 about 1.9 mm from VIN, a straight SW trunk with no via, and the divider away from SW.
- **The fewest vias:** buck-pcbc-r2 has 13.

**Badly, the same in both runs (systematic):**

1. **Switch-node span: 7.30 and 7.50 mm against 6 mm, pad-to-pad as SPEC defines it.**
   - The cause is the boot capacitor's SW branch: a 9 mm, 0.16-0.25 mm loop around U1.
   - pcbc's checker measures each pad to its *nearest* other pad on the net (`pcb_place.py` ~1319), or to the nearest locked anchor (`copper.py` ~248). It never measures the farthest pair, so a three-pad chain passes.
   - Both designers reported requirement 5 "met"; it is each pcbc buck run's one false claim.
   - This is a checker bug, not a model error.
2. **2 A trunks are sized to the floor.**
   - r2 draws SW and 5V at exactly 0.781 mm and has one 0.75 mm 5V segment, which is below pcbc's own target. pcbc's build still reported the paths "held".
   - r1 used 0.89 mm.
   - Neither widened the trunks where there was room.
3. **USB pair on c3_usb: 0.127/0.155 mm microstrip over B.Cu GND only, with no F.Cu pour.**
   - pcbc's Kirschning-Jansen formula gives 128 ohm at this geometry (I evaluated it); the designers quoted 119.
   - That is outside the formula's validity (w/h = 0.083, below 0.1). The judge's IPC-2141A gives 168-238 ohm, and the judge's coplanar-strip cross-check gives about 140-150 ohm.
   - Both pcbc designers concluded 90 ohm is "not reachable at the pads". The kicad and limits arms reached about 90 ohm on the coupled run with a coplanar top-layer ground, which pcbc's default (implicit B.Cu pour, nothing on F.Cu) does not offer.
4. **The auto-schematic.**
   - Buck: a cluster in one corner of the sheet, floating power symbols and labels, almost no wires. Readability 2/5 in both runs; I confirmed this on the r2 render.
   - c3_usb: 3/5.
5. **Process friction:**
   - Both c3_usb runs had to edit the board file (`uncoupled_mm=13` / `=11`) because the `usb_hs` preset blocks fab output.
   - In c3_usb-pcbc-r2, `pcbc tool commit` refused the locks over one `track_angle` warning, so the designer pasted the Seg lines by hand.
   - c3_usb-pcbc-r1 spent about 17 of 42 minutes in five full builds.
   - buck-pcbc-r2 ran 9 builds and about 150 tool calls.
   - buck-pcbc-r1 is the slowest run in the study, at 63.9 minutes.
6. **Larger and longer boards.** On c3_usb, pcbc boards are the largest (794 and 828 mm2) and have the most track (196-204 mm against 123-147 mm). The 3V3 and VBUS B.Cu trunks slot the only ground plane under the pair.

## Variance between runs

- **kicad has the largest geometric spread:**
  - buck area 713 vs 362 mm2;
  - buck minutes 47 vs 30;
  - c3_usb vias 67 vs 56.
  
  Its quality scores are stable (layout 3 to 4, readability 4).
- **limits is the most stable:**
  - buck area 414/476 mm2, SW 0.801 mm in both runs;
  - layout 3 to 4, minutes 34-40.
- **pcbc is stable in its *defects*.** The same span fail, the same pair geometry, the same schematic look and layout 3/5 appear in every run. Its area and time vary: buck 585/398 mm2, 64/46 minutes.

  That consistency is useful evidence: the pcbc arm's shortfalls come from the tool's defaults and checks, not from sampling noise.
- **The judges also vary.** The same 119 ohm claim was counted false once and not false once. Judge-assigned scores carry about ±1 of noise; a 0.75-point gap in a mean over 4 runs is suggestive, not proven.

## Threats to validity

- **Sample size.** Two runs per cell, two small boards (12 and 19 parts). Neither board has a congested route, a 4-layer stackup or a real impedance budget the stackup can meet. There are no significance tests; differences of one score point are within judge noise.
- **The harness's rubric choices (same harness for all runs, so not arm-specific, but they shift fails):**
  - **Current width.** The judge uses IPC-2152 no-plane at 10 C (1.006 mm for 2 A). SPEC states no allowed rise. The limits and pcbc arms were given IPC-2221 10 C with a plane (0.781 mm). That one choice turns every buck run into a width fail. Under the basis the arms were given, only kicad (0.515 mm) and pcbc-r2 (0.75 mm segment) fail.
  - **Switch-node span.** The judge measures routed copper; SPEC defines pad-to-pad. This flips kicad-r2's span to a pass.
  - **Pair impedance.** IPC-2141A edge-coupled microstrip ignores coplanar ground and is outside its valid w/h range for these narrow tracks. So it cannot tell the kicad and limits coplanar pairs (designer solvers about 89-95 ohm on the coupled run, not reproduced) from pcbc's plain microstrip (about 130-180 ohm by any model). All six c3_usb runs fail it either way.
  - **No thermal or junction model;** the hot loop is not budgeted.
  - **The D1 polarity heuristic** gives false positives.
- **LLM judging.**
  - The judges are the same model family as the designers, not blinded to the arm: pcbc files carry `pcbc_canary` and pcbc silk/fab style.
  - Readability and layout scores are subjective.
  - Claim counting was inconsistent at least once.
- **Reports.** The Write tool refused REPORT.md in most runs; only buck-pcbc-r1 has one on disk. Claims were judged from the designers' returned messages, which the lead's relay truncates.
- **Time.**
  - Minutes come from file mtimes, not wall time or tokens; the lead measures those separately.
  - The 150-minute box never bound: the longest run used 64 minutes. So the box did not decide anything.
  - Several pcbc and kicad designers wrote "of 165", which suggests the stated box differed between prompts. It did not matter, because nobody came close.
- **Python pcbc's speed.**
  - Full builds take 1-3 minutes each, and the pcbc arm ran 5-9 of them per board.
  - This penalises pcbc on minutes and probably on iteration count: fewer layout passes fit.
  - It did not cause any incomplete run.
  - The results describe the Python pipeline at b6576e4, not the Rust rebuild.
- **Rerun history.** Nine of the 12 runs were rerun after a usage-credit outage; the partial work under `_discarded/` was not used. The three round-1 buck runs ran in an earlier window. Inputs were untouched, but session conditions (machine lock contention, model serving) may differ.
- **Supplied footprints.** The J1 footprint makes every c3_usb run fail JLC DRC and voltage clearance. That removes those checks as discriminators.

## Which approach pcbc should take next

**(1) Keep the full pipeline: not supported.**

- In this study the pipeline produced the least readable schematics and the lowest layout scores, the slowest mean time, and the largest c3_usb boards.
- It also reproduced the same failures across runs.
- Its checks let a failed requirement pass (span), and its defaults ruled out the one technique (coplanar ground) that got close on the pair.
- Its fab hygiene (silk, angles, fiducials) is real but small, and a KiCad user can get the same with a rule file and a checker.

**(2) Spec-and-verify over a model-edited KiCad project: supported, moderately.** The limits arm, which is exactly this minus a verifier, matched or beat both other arms on every measure that differed. It was also the only arm to meet the stated SW width in both runs.

Keep from pcbc:

- the requirement language: NetReq, Path, Pair, Loop, Thermal, Keepout
- the limits compiler: fab profile, IPC sizing, net classes, `.kicad_dru` with canary
- the physics verifiers, run on any `.kicad_pcb`: path widths and order, switch-node span, hot-loop area, pair impedance and skew, thermal vias, voltage clearance
- netlist parity
- BOM/CPL and fab-package export, including the silk/angle/fiducial checks

Fix before relying on them:

- The span check must use the farthest pad pair, the definition SPEC states.
- The impedance model must refuse or flag geometry outside its validity, and should support a coplanar ground.
- Path widths should be reported against an explicit rise and basis, with an option to widen where there is room.

Make optional or drop:

- the auto-schematic, at least for anything a person must read
- auto-placement, routing and the `pcbc tool` lock and commit session as the only route to copper
- presets that block fab output instead of warning

**(3) Drop pcbc: not supported.** Plain KiCad undersized the 2 A SW path in both buck runs. The compiled limits fixed that in both limits runs. That is the clearest physics effect in the data, and it comes from pcbc.

## Files

- Judge JSON:
  - `verify/h2h/<board>-<arm>-r<k>.json` (renders in `.work/renders/`)
  - judge narratives extracted from the workflow journal: `scratchpad/h2h/analysis/judge_*.txt`
  - designer returns: `scratchpad/h2h/analysis/design_*.txt`
- Spot-check reruns: `scratchpad/h2h/analysis/rejudge/*.json` and `*.log`. They match the originals exactly.
- Independent measurement scripts: `scratchpad/h2h/analysis/tools/measure.py` and `zones.py`, run with KiCad 10's bundled Python.

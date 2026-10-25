# Audit appendix A: every check (2026-10-24, read-only, branch direction-stack)

I've audited every post-layout check in `/Users/rileymccarthy/pcbc-wt/direction-stack/src/pcbc`. It is 98 rows: 44 can be judged by KiCad (9 already are), 4 belong in ngspice, 5 in an external solver, and 45 stay custom, but only 5 of those are physics or topology rules. Nothing was edited, built or tested. I read KiCad 10's custom-rules section on docs.kicad.org to check what its rules can express.

## What changes the picture

KiCad 10 can express things several pcbc docstrings say it cannot. These are documented, not yet tried on a pcbc board, and each needs a known-answer test board first:

- **`fromTo('U1-C5','U2-D3')`** scopes `length`, `skew`, `track_width` and `clearance` to the copper between two pads. KiCad's own manual has examples of each. `dru.py` says "KiCad cannot select the copper between two pads (O3)"; the docs say it can, but its behaviour on branches and pours needs checking.
- **`memberOfGroup('x')`** can match pcbc's own `pcbc:<reason>:<owner>` groups. That gives a rule per path link. The catch: core copper that sits in no group is not covered.
- **`assertion`** is a per-object true/false check. The docs list two uses: "Permitted layers" and "Allowed orientation". Arithmetic on properties (`A.End_X - A.Origin_X`) is not documented beyond constants.
- **`via_dangling`** flags a via that is "unconnected or connected on only one layer". The stitch-rung, guard, plane-stitch and tap-via gates all say "KiCad's unconnected check is pad to pad, so nothing else can see this". Their failure cases (a via in a pour's clearance hole, a via welded to nothing) are what this flags.
- **`physical_clearance`** applies regardless of net, which is a candidate for via-in-pad and same-net checks.
- **`track_angle`** measures the angle between two connected segments, not a segment's own direction. A 0/45/90 rule needs an `assertion` or stays custom.
- **`kicad-cli pcb drc --schematic-parity`** compares the board to the schematic. Today copper netlist parity is a regex over the pad entries in the `.kicad_pcb`, not KiCad.
- **The build never runs ngspice.** `tee_lead_fails` and `ampacity.station_shares` use `solve_py`, a pure-Python Gaussian solver. `bench_b1`, the ngspice path, is only used by `tests/test_tee.py`, with the binary path hard-coded to `/opt/homebrew/bin/ngspice`.
- **Requirement-derived rules are warnings in the generated `.kicad_dru`.** Class width, skew, via budget and pair uncoupled length do not fail KiCad DRC, so pcbc gates the same requirements again in custom code. Under §0.3 a physics requirement should be an error.

Homes: **a** = KiCad DRC custom rule or connectivity, **b** = ngspice, **c** = external solver, **d** = keep custom.

## Route stage: the KiCad gate (`build._build_job` with `netcheck.check_copper`)

| # | Check (file:function) | Property | Cat | Measures with | Home | Confidence / doubt |
|---|---|---|---|---|---|---|
| R1 | copper netlist parity: `netcheck.check_copper` → `compare(expected_nets, copper_nets)` | each pad bound to the net `board.py` says | correctness | custom regex over pad entries in the `.kicad_pcb` | a: `kicad-cli pcb drc --schematic-parity` (the sheet is already checked against `board.py`) | medium: needs footprint↔symbol linkage in the emitted project |
| R2 | stray net: `check_copper` (`primitive_nets`) | no track, via or zone carries a net `board.py` lacks | correctness | regex | d (about 10 lines of glue) | high |
| R3 | KiCad DRC errors: `check_copper` → `fab.copper_drc_errors` | every DRC error | geometry-fab | KiCad DRC | a (already) | high; doubt: the custom exemption for same-footprint `shorting_items` |
| R4 | unconnected items: `check_copper` | every net fully connected | correctness | KiCad DRC ratsnest | a (already) | high |
| R5 | canary rule fired: `check_copper` (`pcbc_canary`) | the `.kicad_dru` parsed (KiCad drops it silently) | correctness (build) | KiCad DRC plus custom | d (glue) | high |
| R6 | soft-rule hit counts: `check_copper` (`soft`, `rules`, `width_hits`) | class width, skew, via budget, uncoupled length | geometry / behaviour | KiCad DRC (severity warning) | a (already); should be severity error | high |
| R7 | router open nets vs KiCad: `_build_job` ("surprise") | router's connectivity model agrees with KiCad | correctness (engine) | KiCad vs router stats | d (goes if the router goes) | high |
| R8 | router open-link count vs KiCad count: `_build_job` | same, per net | correctness (engine) | same | d | high |
| R9 | naming a core line, dangling move: `_build_job`, `_dangling_core_move` | a DRC item names its `layout.core.py` line | correctness | KiCad `track_dangling`/`via_dangling` plus glue | d (glue) | high |
| R10 | board KiCad saved = Python: `_build_job` → `layout_job.diff_objects` | no design fact smuggled through the save | correctness (build) | decompile and diff | d | high |
| R11 | `build.non_layout_diff` | emit changed nothing but layout objects | correctness (build) | s-expression multiset | d | high |
| R12a | footprint origin on 0.05 mm grid: `route_grid.board_grid_failures` → `pcb_place.pose_grid_failures` | owner preference §5d | geometry | custom, integer nm | d | high: no modulo operator in KiCad rules |
| R12b | footprint rotation in 90° steps: same | owner preference | geometry | custom | a: `assertion` on `A.Orientation`, `A.Type=='Footprint'` ("Allowed orientation") | high |
| R12c | segment exactly 0/45/90°: `board_grid_failures` → `off_axis` | owner preference | geometry | custom, integer nm | a: `assertion` with arithmetic on Origin/End properties | low: arithmetic on properties undocumented; else d |
| R12d | track enters a pad on an axis through its centre: `entry_breach` | owner preference | geometry | custom | d | high: no KiCad property for "inside a pad" |

## Route stage: custom fatal gates (`build.py` `gate_fails`)

| # | Check | Property | Cat | Measures with | Home | Confidence / doubt |
|---|---|---|---|---|---|---|
| G1 | `route_verify.path_junctions` rules `sense` and `amps` | a sense path touches nothing of its net past its first pad; an amps path touches other owners only inside station pads | behaviour (topology) | custom geometry over role groups | d (topology no DRC rule can express) | high |
| G2 | `path_junctions` rules `tee` and `tee_far` | leads and trunk meet only in the tee region; tee point within the station's span | behaviour (topology) | custom | d (the region radius `tee_radius` should go to the audit of rules of thumb) | high |
| G3 | `build._chain_gate` → `route_verify.chain_order` | a Path's station order survives (feed passes through each pad, no spur) | behaviour (topology) | custom reachability with the pad region removed | d | high: KiCad cannot express station order; `fromTo` length per hop is only partial |
| G4 | `build._pair_gate` → `pair_coupling` | uncoupled length ≤ `PairSpec.uncoupled_mm` | behaviour | custom 20 µm centre-line walk | a: `diff_pair_uncoupled` (severity error) plus `diff_pair_gap (max)`; impedance → c (scikit-rf) | medium: the code says a pair "ceasing to be a pair" passes KiCad; needs a test board |
| G5 | `build._bridge_gate` → `bridge_ties` (`multi`) | two grounds tied at exactly one point | correctness (topology) | netlist count (`circuit._two_pin_ties`) | d, and move it to the check stage: it needs no copper | high |
| G6 | `build._barrel_gate` → `parallel_joined`; "stalled" | a stitch rung joined to its anchor on every layer; the rail's rating moved | behaviour | custom per-layer reachability; `power_bottlenecks` | a: `via_dangling` (error) for welded-to-nothing; the current share → b | medium: `via_dangling` checks joined to something, not to the anchor specifically |
| G7 | `build._thermal_gate` → `thermal_rows` (`adrift`, `bare`) | thermal barrels inside the land and the plane; every pad of the land has one | behaviour (thermal) | custom ring-in-shape sampling; θ/N closed form | c: Elmer FEM heat (a barrel outside the land shows up as higher rise) | medium: needs an Elmer integration and a known-answer test |
| G8 | `_thermal_gate`: via-in-pad blockers grew | a thermal via never lands in a passive's or a mounting peg's pad | assembly | `fab.via_in_pad_blockers` | a: as F6 | medium |
| G9 | `build._guard_gate` → `guard_cover` | guard copper actually welded to the ground pour | behaviour | custom ring-in-zone and reachability | a: `via_dangling` plus built-in `track_dangling` at error | medium |
| G10 | `build._stitch_gate` → `plane_stitch` | lattice via lands in every pour it ties | behaviour | custom | a: `via_dangling` | medium: misses a via tying only 2 of 3 or more pours |
| G11 | `route_verify.path_lengths` (with `path_length_lines`) | Path routed length ≤ `length_mm` | behaviour | role-group segment sum | a: `length` with `fromTo` per Path | medium-low: `fromTo` behaviour on branches and tees unproven |
| G12 | `route_verify.pour_joints` (with `pour_joint_lines`) | tap vias at a pour station carry the station's draw | behaviour | count × `via_amps` | c: Elmer DC current with pours (or b once a pour mesh exists) | medium |
| G13 | orientation `orient.check_text` (G1–G6) | every part whose orientation matters has one unambiguous silk mark | assembly | custom (1304-line module) | d (§0.2 names it custom) | high |
| G14 | silk-to-mask `orient.silk_mask` | silk ≥ fab clearance from mask openings | geometry-fab | custom | a: `silk_clearance` with `B.Layer=='F.Mask'` | low-medium: pcbc measured that the project-level setting flags only overlap |
| G15a | `build._plane_gate` → `plane_checks` | tap via ring fully inside its own plane | behaviour | 16-point ring sampling | a: `via_dangling` plus `connection_width`; the sliver question → b/c | medium |
| G15b | `_plane_gate` island count | a plane is still one piece | behaviour | reads KiCad's fill | d (5 lines reading KiCad output) | high: no KiCad rule for "one island" |
| G15c | `build.tap_stubs` | a tap via is joined by tracks to the pad it was placed for | behaviour | custom copper graph | d; physically the decap loop inductance → c (FastHenry) | high |
| G16 | `tool_spice.tee_lead_fails` | each tee lead rated for its solved current | behaviour | **pure-Python nodal solve (`solve_py`)** | b: ngspice (`bench_b1` already builds the deck) | high |

## Route stage: reports, never fatal

| # | Check | Property | Cat | Measures with | Home | Confidence / doubt |
|---|---|---|---|---|---|---|
| P1 | `build._return_gate` → `return_vias`, `constraints.return_rules` | what a signal via does to its return current | behaviour | stackup classification | d; later c (openEMS) | medium |
| P2 | `route_verify.via_parallelism` | via count per layer change vs declared current | behaviour | `via_group_shares`, distance clusters | b: ngspice network | high |
| P3 | `route_verify.switch_copper` | switch-node copper area | behaviour (EMC) | raster | d, or drop: nothing judges it | high |
| P4 | `route_verify.same_net_slots` | same-net slivers under the etch floor | geometry-fab | custom | d (census) | low that `physical_clearance` works: may flood at every joint |
| P5 | `build.emitted_copper_bar` | copper census and leftover | report | custom | d | n/a |
| P6 | `route_verify.plane_area` | plane mm² (pinned in tests) | report | reads KiCad's fill | d | n/a |
| P7 | `bridge_ties` → `_coupling` | pF between untied grounds | behaviour | parallel-plate formula | c: Elmer electrostatics, or keep the closed form | medium |

## Inside the route stage, before emit (`layout_job`, `patterns`)

| # | Check | Property | Cat | Measures with | Home | Confidence / doubt |
|---|---|---|---|---|---|---|
| L1 | `core_probe.round_trip` | KiCad keeps each core line as written | correctness | `kicad-cli pcb upgrade` | a (already KiCad; glue) | high |
| L2 | `layout_check.check_layout` minimums | core width, drill, via size, pour clearance ≥ board minimums | geometry-fab | custom | a: board rules / `track_width`, `hole_size`, `via_diameter` (duplicate) | high |
| L3 | `check_layout` class targets (notes) | under net class width or via | geometry | custom | a: net class rules (duplicate) | high |
| L4 | `check_layout` shorts | core copper overlaps another net | correctness | custom union-find | a: `shorting_items` (duplicate) | high |
| L5 | `check_layout` connectivity (notes) | net in N pieces | correctness | custom | a: unconnected (duplicate) | high |
| L6 | `layout_job._clearance_clashes` | core copper vs compiled clearances | geometry-fab | router scene `clashes` | a: run KiCad DRC on the core probe board L1 already builds | high |
| L7 | `_unfillable`, `outline.fixed_side_breach`, `outline.slot_refusal`, uuid/id/group clashes | inputs can be emitted | correctness (build) | custom | d | high |
| L8 | gen load-back and emit decompile round trips | `layout.gen.py` ⇄ objects ⇄ board | correctness (build) | custom | d | high |
| V1 | `route_verify.verify_copper` clearance clashes | pattern copper clears everything | geometry-fab | `route_scene.clashes` | a (duplicate; the scene stays for the router) | high |
| V2 | `verify_copper` octilinear, turn ≥135° | angles | geometry | custom | a: `track_angle (min 135)` (already a warning rule) plus R12c | high for the turn part |
| V3 | `verify_copper` leg ≥ `MICRO_MM` | no micro-legs | geometry | custom | a: `track_segment_length` (numbers differ from the 0.2 mm rule) | high |
| V4 | `verify_copper` nm exactness | coordinates survive KiCad's 6-decimal round trip | correctness (build) | custom | d | high |
| V5 | `_via_rules` through vias only | no blind/buried vias | geometry-fab | custom | a: `disallow blind_via buried_via micro_via` | high |
| V6 | `_via_rules` no via where forbidden | Path/NetReq `vias=False` | behaviour | custom | a: `via_count (max 0)` per net; per link needs `memberOfGroup`/`fromTo` | medium |
| V7 | `_via_rules` no via on a referenced (impedance) net | | behaviour | custom | a: `via_count (max 0)` per net | high |
| V8 | `_via_rules` via size by the branch rule, `tap_via` | size per role | geometry / behaviour | custom | a: `via_diameter`/`hole_size` with `memberOfGroup`; the rule itself is a rule of thumb (current → b) | medium |
| V9 | `verify_copper` fanout lane overrun, via in lane | router invariant | correctness (engine) | custom | d (goes with the router) | high |

## Place stage (`place_native.place`, `build.place_stage`)

| # | Check | Property | Cat | Measures with | Home | Confidence / doubt |
|---|---|---|---|---|---|---|
| S1 | `check.check_text` position/rotation vs `Place()` | board matches compiled intent | correctness (build) | custom | d | high |
| S2 | `check_text` locked, keepout and rule area present | | correctness (build) | string search | d | high |
| S3 | `copper.sensitive_airwire_failures` | max pad span ≤ `max_mm` | behaviour (predictor) | custom | d (duplicate, see below) | high |
| S4 | `copper.pad_clearance_failures` | different-net pad gap ≥ floor | geometry-fab | bounding-box gap (approximate) | a: KiCad DRC clearance on the placed board | high |
| S5 | `orient_errors` (`silk.silk_plan`) | a required mark has a legal spot | assembly | custom | d | high |
| S6 | `pcb_place.corridor_errors` | a declared placement leaves each path end pad an exit | correctness (engine) | custom | d (goes with the router) | high |
| S7 | `pcb_place.layout_report` courtyard overlap | | geometry-fab | bounding box | a: built-in courtyards overlap / `courtyard_clearance` | high |
| S8 | `layout_report` off-board, pads near edge | | geometry-fab | custom | a: `edge_clearance`, plus `physical_clearance` courtyard vs Edge.Cuts | high |
| S9 | `layout_report` decap too far from IC pin | loop inductance (via `DECAP_MM`, a rule of thumb) | behaviour | distance | c: FastHenry loop inductance | medium |
| S10 | `layout_report` nearest-pad vs `max_mm` | | behaviour (predictor) | custom | d (duplicate) | high |
| S11 | `layout_report` connector far from edge | | assembly | custom | d | high |
| S12 | `route_checks.check_airwires` (F.1) | pad tree (MST) vs budget; member spread vs skew | behaviour (predictor) | custom | d (fast loop; post-route is KiCad `length`/`skew`) | high |
| S13 | `route_checks.check_chains` (F.2) | placement predicts chain order | behaviour (predictor) | custom | d (duplicates G3) | high |
| S14 | `route_checks.check_corridors` (F.3) | channel for wide tracks | correctness (engine) | raster | d | high |
| S15 | `route_checks.check_station_escapes` | a stub can leave each station pad | correctness (engine) | custom | d | high |
| S16 | `route_checks.check_loops` (F.4) | decap and hot-loop area vs budget | behaviour | pad-centre area | c: FastHenry | high that it is the right tool |
| S17 | `route_checks.check_keep_away` (F.5) | net-to-net pad distance | geometry / behaviour | custom | a: same `.kicad_dru` clearance rules, DRC on the placed board | high |
| S18 | `route_checks.check_reference` (F.6, rerun after the outline fit) | impedance pads over a reference plane | behaviour | custom | d; c (openEMS) later | medium |
| S19 | `route_checks.check_isolation` (F.7) | regions keep the isolation gap | geometry-fab | custom | a: `clearance`/`creepage` (already written as `iso_*`) plus `disallow footprint` in the rule area | medium-high |
| S20 | `route_checks.check_bridge` (F.8) | grounds separable; tie at closest approach | behaviour (topology) | custom | d | high |

## Fab stage (`fab.fab_job`)

| # | Check | Property | Cat | Measures with | Home | Confidence / doubt |
|---|---|---|---|---|---|---|
| F1 | `check.check_job` on the fab board | | correctness (build) | custom | d (duplicates S1) | high |
| F2 | fab DRC copper errors | | geometry-fab | KiCad | a (already; duplicates R3) | high |
| F3 | fab unconnected items | | correctness | KiCad | a (already; duplicates R4) | high |
| F4 | uuid twice, `fab_board_diff`, `sidecars_not_compiled` (twice), `pin_dates` | fab board = routed board | correctness (build) | custom | d | high |
| F5 | fiducial spot vs courtyard/copper (`_fid_hits_*`) | | geometry-fab | custom | d (engine; KiCad DRC gives the verdict) | high |
| F6 | `via_in_pad` / `via_in_pad_blockers` | no via in a passive's or mounting peg's pad | assembly | custom overlap | a: `physical_clearance (min 0)` with `A.Type=='Via'` and B a passive (component class) | medium |
| F7 | BOM↔CPL, missing LCSC, `export_missing`, export return codes | fab package complete | correctness (build) | custom | d | high |
| F8 | `cpl.stored_rows` (`cpl_fails`) | JLC rotation registered | assembly | custom | d | high |
| F9 | `orient.silk_mask` again | | geometry-fab | custom | a (duplicates G14) | low-medium |
| F10 | `silk.unprinted_marks`, `hidden_references` | report | readability | custom | d | n/a |
| F11 | `copper.unrouted_nets` | a net with pads and no copper | correctness | regex | a (weaker duplicate of F3; drop) | high |
| F12 | `copper.vias_on_no_via_nets` | no via on a `vias=False` link | behaviour | role groups | a: `via_count (max 0)` / `assertion` with `memberOfGroup` | medium |
| F13 | `copper.power_ampacity_failures` | each piece ≥ its link or net width on its layer; a path of ≥1 A has copper | behaviour | IPC widths over role groups | a: `track_width (min)` per link via `memberOfGroup`/`fromTo` and layer; the missing-copper case duplicates F3 | medium |
| F13b | `route_verify.pad_necks` refusals | a narrow piece is a legal pad neck | behaviour | custom | d, or c (Elmer: a neck is fine if its heating is fine) | medium |
| F14a | `route_verify.path_copper_failures` layers | link copper only on allowed layers | behaviour | role groups | a: `assertion` on `A.Layer` ("Permitted layers"), per link via groups | medium |
| F14b | `path_copper_failures` via-group worst barrel | | behaviour | `via_group_shares` (lumped DC) | b: ngspice | high |
| F14c | `path_copper_failures` landing on both layers | | behaviour | custom | a: `via_dangling` (partial) | medium |
| F15 | `ampacity.power_bottlenecks`, `power_moves` | what a rail carries pad to pad (fails only with `--strict-power`) | behaviour | widest path, IPC, distance clusters | b: ngspice for unpoured nets; c (Elmer DC) for poured | high |
| F16 | `kicad-cli pcb export gerbers --check-zones` | zones current | geometry-fab | KiCad | a (already) | high |

## Schematic

| # | Check | Property | Cat | Measures with | Home | Confidence |
|---|---|---|---|---|---|---|
| X1 | `netcheck.check_schematic` | sheet netlist = `board.py` | correctness | `kicad-cli sch export netlist` plus custom diff | a (already; glue) | high |
| X2 | `netcheck.check_erc` | electrical rules | correctness | `kicad-cli sch erc` | a (already) | high |

## Summary

**Counts per home (98 rows):**

| Home | Rows | Notes |
|---|---|---|
| a, KiCad DRC or connectivity | 44 | 9 already KiCad: R3, R4, R6, L1, F2, F3, F16, X1, X2 |
| b, ngspice | 4 | G16, P2, F14b, F15 |
| c, external solver | 5 | Elmer: G7, G12, P7; FastHenry: S9, S16 |
| d, keep custom | 45 | see below |

Of the 45 custom rows:
- about 17 are build integrity or glue, not physics.
- 9 are router feasibility checks or placement predictors.
- 6 are reports.
- 5 are topology rules: G1, G2, G3, G5, G15c.
- 4 are assembly rules.
- 3 are owner grid preferences.
- 1 is the pad-neck rule (F13b).

**Top 10 moves by custom code removed (line counts are approximate):**

1. **F15 `power_bottlenecks` and `power_moves` → ngspice / Elmer.** Removes most of `ampacity.py` (698 lines: the widest-path walk, distance clustering, via-group ratings).
2. **F14b and P2 via groups → ngspice.** Removes about 230 lines: `via_parallelism` (94), the group half of `path_copper_failures` (about 60), `_clusters` (32), `_anchor_via` (32), plus `stackup.via_group_shares`.
3. **G16 `tee_lead_fails` → ngspice via the existing `bench_b1`.** Removes `solve_py`, `tee_solve`, `station_flows` and `tee_lead_fails`, about 250 lines.
4. **G6, G9, G10, G15a → `via_dangling` / `track_dangling`.** Removes about 400 lines: four `build.py` gates (about 210) and `parallel_joined`, `_nearest_via`, `guard_cover`, `plane_stitch`, `plane_checks` (about 200).
5. **G7 and G8 thermal → Elmer.** Removes `thermal_budget` (83) and `_thermal_gate` (77), about 190 lines with helpers.
6. **L2–L6 → KiCad DRC on the core probe board.** Removes `layout_check.py` (265; it also holds the `copper_graph` that `tap_stubs` uses) and `_clearance_clashes` (40).
7. **V1–V8 → KiCad rules.** Removes `verify_copper` and `_via_rules` (about 75 lines). The router's scene stays for routing.
8. **F13 and F12 → `track_width` / `via_count` per link via `memberOfGroup` or `fromTo`.** Removes `power_ampacity_failures` (103) and `vias_on_no_via_nets` (25). With a physics solve deciding necks, `pad_necks` (116) can go too.
9. **G11 → `length` with `fromTo`.** Removes `path_lengths` (31) and the whole-node-path workaround in `dru.py`.
10. **S16 and S9 → FastHenry.** Removes `check_loops` (173) and the `DECAP_MM` distance rule. Close behind: S4/S17/S7/S8 via KiCad DRC on the placed board (`pad_clearance_failures` 49, `check_keep_away` 50, parts of `layout_report`), and G4 `pair_coupling` (about 50).

**Duplicates:**
- **NetReq `max_mm`:** three metrics for one number: `sensitive_airwire_failures` (max span), `layout_report` (nearest pad), `check_airwires` (MST).
- **Via on a no-via link:** four places: `verify_copper._via_rules`, `copper.vias_on_no_via_nets`, `path_copper_failures`, and the `novia_` DRC rule (whole-node only).
- **Via-in-pad:** `_thermal_gate` and `fab.via_in_pad_blockers`.
- **Silk-to-mask:** `orient.silk_mask` gated in both the route stage and fab.
- **Placement vs `Place()`:** `check_text` runs in `place_stage`, again in `layout_job`, and again in fab's `check_job`.
- **Clearance:** judged six ways: KiCad DRC, `verify_copper`, `_clearance_clashes`, `check_layout` shorts, `pad_clearance_failures`, `check_keep_away`.
- **Connectivity:** judged by KiCad unconnected in both route and fab, plus `unrouted_nets`, `check_layout` notes, the "no copper" branch of `power_ampacity_failures`, and the `open` verdicts in the bridge and chain gates.
- **Fab DRC:** fab reruns DRC on a board `fab_board_diff` already proves identical, apart from fiducials.
- **Current capacity:** one question, five models: IPC width per piece, widest path, lumped via-group shares, the pure-Python solve, and via count × `via_amps` for pour joints.
- **Ring-in-zone sampling:** copied four times (`plane_checks`, `guard_cover`, `plane_stitch`, `thermal_budget`).
- **Via clustering:** `ampacity._via_clusters` and `route_verify._clusters`; the code keeps them aligned with a test.
- **Same requirement, two judges:**
  - pair uncoupled length: `diff_pair_uncoupled` warning vs fatal `pair_coupling`
  - length: `length_` rule vs `path_lengths`
  - turns: `track_angle` warning vs `verify_copper`
  - segment length: 0.2 mm `track_segment_length` vs `MICRO_MM`
  - width: class width warnings vs `check_layout` notes vs `power_ampacity_failures`
- **Chain order:** `check_chains` at placement and `chain_order` after routing.
- **Ground bridge:** `circuit._untied_grounds` at check, `check_bridge` at placement, `bridge_ties` after routing.
- **Reference plane:** `check_reference` at placement and after the fit, `return_rules` at compile, `return_vias` after routing.

**Before moving anything:** build one KiCad 10 test board that tries each of `fromTo` length and width (with a branch and a pour), `memberOfGroup` on `pcbc:` groups, `assertion` arithmetic, `via_dangling`, `diff_pair_uncoupled` on a split pair, silk-to-mask clearance, and `physical_clearance` on same-net copper. `docs/direction.md` §0.2 requires that known-answer test before any of these are adopted.
# Audit appendix B: every number (2026-10-24, read-only, branch direction-stack)

I found 97 numbers that affect what pcbc builds or enforces. 43 of them are rules of thumb that §0.3 says must go; most of the rest are engine tuning or cited standards. This was read-only: nothing was edited, built or tested. I only read the waist-board files under `~/Documents/leg-short`.

Two things to know first:
- **`docs/audit.md` does not exist on this branch**, although §0.2 and §0.3 name it as the home for this list. This table can seed it.
- **Some defaults reach a board without the board ever writing them.** The worst are listed under "Silent defaults" below.

All paths are relative to `/Users/rileymccarthy/pcbc-wt/direction-stack/src/pcbc/`. In the class column, RoT = rule of thumb and std = standard-in-disguise.

### A. Requirement defaults (board.py language, kind presets, path compile)

| # | Name | file:line | Value | What it controls | Class | Replacement / what the build says if the input is missing |
|---|---|---|---|---|---|---|
| 1 | `Board(layers=, stackup=)` defaults | language.py:252-253, model.py:13-14 | 4, `jlcpcb_4l_1oz` | the whole fab profile when `Board()` omits it | fab-limit (silent default) | Make `stackup=` required. Missing: "Board() line N names no stackup; the fab profile is a requirement." |
| 2 | kindless `Pair` z_diff | language.py:1949 (model.py:400) | 90 Ω | impedance of a `Pair()` with no kind; recorded with source "Pair line N" although the line never wrote it | physics-in-disguise | Require `z_diff_ohm=` when there is no kind. Missing: "Pair line N: no z_diff_ohm= and no kind." |
| 3 | kindless `Pair` match_mm | language.py:1950 | 0.5 mm | skew budget (soft rule) | RoT | Skew in ps from the interface's spec or clock × stackup velocity (`C_MM_PER_NS/√eeff`). Missing: "no skew budget; skew not checked." |
| 4 | kindless `Pair` uncoupled_mm | language.py:1951 | 2.0 mm | uncoupled-length verdict, KiCad rule | RoT | As #3, from the pair's discontinuity budget. Missing: "not checked." |
| 5 | `Bus(kind="spi")` match_mm | language.py:1994; also constraints.py:1192 `BUS_KINDS_MATCH` and :1219 `DEFAULT_MATCH_MM["spi"]` (three copies) | 2.5 mm, sourced "about 15 ps, pcbc default" | Bus skew rule (warning) | RoT | skew_mm = (T/2 − t_su − t_co) × v_prop. Needs `Bus(clock_hz=)` plus the parts' setup/hold. Missing: "Bus line N: kind="spi" has no clock_hz=; skew not derived, not checked." |
| 6 | `DEFAULT_MATCH_MM["clock"]` | constraints.py:1219 | 2.0 mm | nothing reads it | RoT (dead) | Delete. |
| 7 | compile match tolerance | compile.py:128,134 | 2.0 | `tolerances` list is built and never read | RoT (dead) | Delete. |
| 8 | Path copper temperature rise | paths.py:687, :864; tool_spice.py:420; patterns/tap.py:105; patterns/stitch.py:2246; default args at stackup.py:880,988,1044,1051 | 10 °C | width of every current Path (IPC-2221/2152), via ratings, pour joints, SPICE carry verdict | physics-in-disguise | Required with `amps=`, or derived from `Board(ambient_max_c=)` and the laminate/copper limit. Missing: "Path line N: amps=2 sizes copper and no temperature rise is declared." |
| 9 | `Thermal(rise_c=)` | language.py:2274, model.py:508 | 10 °C | via-array count `ceil(θ/(rise/W))` | physics-in-disguise | Required, or derived from the part's Tj max and ambient. Missing: "Thermal line N: no rise_c=." |
| 10 | `Guard(stitch_mm=)` | language.py:2333, model.py:517 | 2.5 mm | guard via pitch | RoT | Derive from `rise_ps` the way `stitch_pitch` does. Missing: refuse as `stitch_pitch` already does. |
| 11 | `Isolation(reinforced=)` | language.py:2187 | False (basic) | insulation class → clearance, creepage, impulse ×1.6 | physics-in-disguise | Required keyword. Missing: "Isolation line N: insulation class not declared." |
| 12 | `NetReq(volts=)` used as both V peak (IPC 6-1) and V rms (IEC) | constraints.py:2142-2148, :2490-2498 | (a unit, not a number) | clearance row and creepage row from one number | physics-in-disguise | Declare DC/peak and rms working voltage separately. |
| 13 | input range caps | language.py:1888/2191 (1000 V), 2056/2062 (30 A), 1949/2065 (400 Ω) | | load-time validation | std (model range) | Take them from the fits' stated ranges. The 30 A cap disagrees with `IPC2152_MAX_AMPS` = 26 (stackup.py:902). |
| 14 | net-kind clearance | constraints.py:1173-1180 (power, analog, switch_node, clock, i2c) | 0.20 mm | netclass clearance (KiCad error and router) | RoT | Fab floor plus the IPC/IEC voltage row (already computed); crosstalk via derived keep-aways (#26). |
| 15 | class floor | constraints.py:1464-1467 (also 2285) | 0.16 mm width and clearance | Default class for every undeclared net; plane pour clearance; router clearance | RoT | Use `stackup.track_min` / `clearance_min` (stackup.py:109-110, 361), or write the margin into direction.md as an owner preference. |
| 16 | `WIDTH_FLOOR_MM` | stackup.py:895 (used :892, ampacity.py:671) | 0.15 mm | clamp in `ipc2221_width_mm`; ampacity "under floor" verdict | RoT | `stackup.track_min`. |
| 17 | `ipc2221_width_mm` at amps ≤ 0 | stackup.py:886 | 0.2 mm | returned width | RoT | Return 0 or raise. |
| 18 | current floor | constraints.py:1235, :2065 | 0.4 mm at ≥ 0.2 A, else 0.25 | minimum width of any current copper ("no source, O7") | RoT | IPC width alone, floored at `track_min`; the pad-neck rule already covers short necks. |
| 19 | `CURRENT_VIA_MM` | paths.py:54, :893 | 0.8/0.4, switch node 0.6/0.3 | via size of every current link ("no source, O7") | RoT | Stackup via, with the count from `via_group` (already derived), or the fab's offered via sizes. No new input needed. |
| 20 | `PATH_PRESETS["feedback"]` | constraints.py:1214 | 0.20 mm, no vias, F.Cu only, 15 mm | feedback tap width, layer, vias, airwire and routed-length budget | RoT | Length from the tap error budget: IR drop on shared copper (the SPICE stage already measures it) plus pickup C·dV/dt·R_fb. Width = fab floor. Missing: "Path line N kind="feedback": no rail tolerance to derive a length; not checked." |
| 21 | `PATH_PRESETS["sense"]` | constraints.py:1215 | 0.20 mm, no vias, F.Cu only, 25 mm | as #20 | RoT | Sense accuracy budget (mV). |
| 22 | analog airwire | constraints.py:1174 → compile.py:142/169 → copper.py:255 | 25 mm | **hard place-stage error** (`check_text` stops the build, build.py:1371-1375) | RoT | Victim noise budget (#26), or `NetReq(max_mm=)` with a source. Missing: fact, not checked. |
| 23 | switch_node airwire | constraints.py:1178, same path as #22 | 8 mm | **hard place-stage error** | RoT | Switch-node copper/coupling budget from `volts` + `rise_ps` (both already declarable) and an EMI/coupling budget, or the converter datasheet's layout limit declared with its source. |
| 24 | `spacing_w` 3W/5W | constraints.py:1172-1189, :1764, :2621 | 3 / 5 | printed only; the router refuses to price it (route_cost.py:55) | RoT (dead) | Delete; crosstalk via #26. |
| 25 | `DEFAULT_LOOP_MM2["power"]` | constraints.py:1221, :2368; route_checks.py:1329; paths.py:1330 | 6 mm² | decap-loop note; budget of a `Loop()` with no `mm2=` | RoT | Loop inductance L ≤ ΔV_ripple / (di/dt), extracted (FastHenry, §0.2). Needs rail ripple and pin transient + edge. Missing: "Loop line N: no budget." |
| 26 | `KEEP_CLEAR_DEFAULT_MM` | constraints.py:1226, :2355 | 3 mm | keep-away clearance whenever `keep_clear_of=` is written | RoT | Crosstalk closed form: V_aggressor · K/(1+(d/h)²) ≤ victim noise budget, with h from the stackup. Missing: refuse `keep_clear_of` with neither `keep_clear_mm` nor a noise budget. |
| 27 | `DEFAULT_LOOP_MM2["switch_node"]` | same as #25, route_checks.py:1402 | 20 mm² | guessed hot loop, and `Loop()` default | RoT | L_hot ≤ (V_abs-max of the switch − Vin max)/(di/dt), di/dt = I/t_r. Needs the part's abs-max, NetReq `volts`, Path `amps`, `rise_ps`. Missing: fact. |

### B. Electrical safety and standards

| # | Name | file:line | Value | What it controls | Class | Replacement |
|---|---|---|---|---|---|---|
| 28 | `CREEPAGE_FROM_V` | constraints.py:105 | 60 V (IEC 62368-1 ES1) | below this no creepage rule is written | std | Declare the safety standard on `Board()` and name it in the record. |
| 29 | IEC material group, pollution degree, overvoltage category | stackup.py:1263, 1308, 1319; constraints.py:2148, 2498 | IIIa, PD2, OV II | creepage and impulse clearance | std (environment) | Material group from the laminate CTI → stackup; PD and OV → `Board()`. Missing: "pollution degree not declared." |
| 30 | IPC-2221 row | constraints.py:2142, 2490 | B2 outer (uncoated, ≤ 3050 m), B1 inner | voltage clearance | std | `Board(coating=, altitude_m=)` picks B2/B4/high-altitude. |
| 31 | slot groove width | apply.py:174 and constraints.py:2500 (two copies) | 1.0 mm (IEC X at PD2) | isolation slot | std | Derive from the declared pollution degree. |
| 32 | `SLOT_WEB_MM` | apply.py:175 | 3.0 mm | board left at each end of a slot | RoT | Manufacturer mechanical limit, or a decision in layout.core.py. |
| 33 | `USB_Z_DIFF`, tolerance | constraints.py:1224, :2267 | 90 Ω ±15 % | `usb_hs` pair | std | Keep as the kind's expansion; cite the USB 2.0 spec section in the compiled record. |
| 34 | `usb_hs` skew | constraints.py:1219 | 0.5 mm ("TI usb_layout_basics") | pair skew | std | State it as ps from the USB 2.0 budget × stackup velocity; cite the spec, not an app note. |
| 35 | `USB_UNCOUPLED_MM` | constraints.py:1223 | 2.0 mm | uncoupled verdict | RoT (app-note) | Discontinuity budget, or owner preference. |
| 36 | `usb_hs` vias_max | constraints.py:1187 | 2 | via budget (soft) | RoT | Via-discontinuity budget, or owner preference. |
| 37 | `I2C_PF_MAX` | constraints.py:1225, :2329 | 400 pF (UM10204) | derived length → **KiCad length rule, error** | std | Pick by declared I2C mode/clock (UM10204 table) and the pull-up rise time. |
| 38 | I2C pin capacitance | stackup.py:1345; constraints.py:2346 | 10 pF per pin | as #37 | std | Each part's datasheet pin capacitance (parts layer); UM10204 Ci as a stated fallback. |
| 39 | `KNEE_OF_RISE` | patterns/stitch.py:488 | 0.5 (Johnson & Graham) | knee frequency | std | Keep; it is a cited formula constant. |
| 40 | IPC-2152 fit ranges | stackup.py:901-909 | 0.274–26 A, 0.72–2.36 mm, 0.144 mm | extrapolation note | std | Keep. |
| 41 | width = max(IPC-2221, IPC-2152) | stackup.py:955 | policy | every current width | std | Choose one standard, or record the choice in direction.md. |

### C. Pair, impedance and DRC-rule geometry

| # | Name | file:line | Value | What it controls | Class | Replacement |
|---|---|---|---|---|---|---|
| 42 | default pair gap | stackup.py:832; constraints.py:2246 | max(0.15, clearance_min) | gap of every pair, 2-layer included ("JLC's own pair gap on 4L") | RoT | Use the JLC row (`stack.rows`) at that impedance when the stackup has one; else solve width and gap together against the station pads; else `Pair(gap_mm=)`. |
| 43 | `PAIR_FIT_MM` | stackup.py:32, :868 | 0.25 mm | pair written at the fab floor and marked "uncontrolled" when it needs wider members (a USB-C pad fact applied to every pair) | RoT | Derive from the actual station pads (width and pitch), or neck at the pad under the pad-neck rule. |
| 44 | pair clearance | constraints.py:2285 | min(0.16, w) | pair class clearance | RoT | `clearance_min` plus the voltage row. |
| 45 | 2-layer coplanar (CPWG) pour gap | constraints.py:2017 | max(0.3, 2 × lane) | width for a single-ended impedance target on 2 layers | RoT | Solve the gap with the width, or declare it. |
| 46 | bare-pair impedance tolerance | constraints.py:2267 | ±10 % | | RoT | `Pair(tol_pct=)`, or the fab's impedance tolerance in the stackup. |
| 47 | "not reached" threshold | constraints.py:2029 | 2 % | report note | RoT | Use the declared tolerance. |
| 48 | DRC `diff_pair_gap` minimum | dru.py:218 | max(0.1, g − 0.03) | KiCad error rule | RoT | The gap at which Zdiff leaves its tolerance (invert `diff_pair_z`), floored at `clearance_min`. |
| 49 | `pads_of_one_footprint` | dru.py:229 | 0.1 mm | **lowers** clearance between pads of one footprint, high-voltage classes included | RoT | Exempt own pads by condition, or use the footprint's own minimum pad gap. |
| 50 | min segment / `MICRO_MM` | dru.py:74; route_geom.py:64; copper_bar.py:21 | 0.2 mm | router refuses shorter legs (DS2 Addon lost 3 hops before `SUBGRID_JOG`) | RoT | §5d calls it "pcbc's own rule": make it an owner preference in direction.md, or drop it. |
| 51 | pair "coupled" threshold | route_verify.py:3345 | pitch + 0.05 mm | uncoupled-length verdict | RoT | Coupled where the local Zdiff is within tolerance at the measured gap. |
| 52 | `VIA_PARALLEL_MM` / `RETURN_MM` | ampacity.py:52; route_verify.py:364, 1885, 2108, 2340 | 1.0 mm | vias counted as parallel (ampacity cut edges, rung check); return-via verdict | RoT | Connectivity plus the SPICE current share; return distance from `rise_ps`. Missing: "return via not checked." |
| 53 | `PITCH_FRACTION` | patterns/stitch.py:503 | λ_knee/20 | plane stitch pitch (the code itself calls it "a margin") | RoT | Owner preference in direction.md, or the cavity-resonance criterion with a declared margin. |
| 54 | `CURVE_EPS` | ampacity.py:61 | 1 % | current-verdict rounding tolerance | engine | Keep. |

### D. Placement

| # | Name | file:line | Value | What it controls | Class | Replacement |
|---|---|---|---|---|---|---|
| 55 | `DECAP_MM` | pcb_place.py:38 (search :844, limit :878, warning :1286) | 2.5 mm | first decap: placement search and warning | RoT | Loop inductance as #25, or the IC datasheet's distance declared with its source. Missing: "U1.3V3: no decoupling budget." |
| 56 | `DECAP_NEXT_MM` | pcb_place.py:39 | 5.0 mm | second cap, search reach | RoT | Same as #55. |
| 57 | decap row grouping | pcb_place.py:1272 | 1.0 mm | supply pins sharing one decap row | RoT | Group by declared `Loop()` or by net. |
| 58 | courtyard `GAP` | pcb_place.py:30; outline.py:306, 392 | 0.2 mm | spacing of every placed part | RoT | Assembly limit in the manufacturer profile (courtyards already include the IPC margin), or 0. |
| 59 | `EDGE_CLEAR` | pcb_place.py:31, :334 | 0.3 mm | dead default; callers pass the stackup value | fab (duplicate) | Delete (it is `stackup.edge_clearance`). |
| 60 | connector-to-edge `EDGE_MM` | pcb_place.py:40, :1350 | 1.0 mm | warning | RoT | A `Place(edge=)` decision or the part's mating direction; no number. |
| 61 | fiducials | pcb_place.py:363-364, :397; fab.py:400, 412, 415, 452 | inset 4.0, half 1.25, 3 fiducials, mask r 1.0, gap 0.2 | fiducial placement | fab (JLC SMT, fab.py:1653) | Move into the manufacturer profile. |
| 62 | `_STEP` / `_REACH` | pcb_place.py:41-42 | 0.25 / 8.0 mm | `Place(to=)` search; **error "no clear spot within 8 mm"** | engine | Search to the outline; step = placement grid. |
| 63 | `_laterals` reach | pcb_place.py:1150 | 4.0 mm | lateral search | engine | |
| 64 | derived-outline room | outline.py:107, :98 | edge + 8 × pitch; edge + max clearance + 2 × pour_min | routing room of a derived outline | engine | From routing demand, or owner preference. |
| 65 | `CHAIN_HOP_MM` | route_checks.py:34 | 8.0 mm | corridor-check scope (tied to `_REACH`) | engine | |
| 66 | corridor `WIDE_MM` | route_checks.py:33 | 0.4 mm | corridor test runs only for links this wide | RoT | Every link wider than `track_min`. |
| 67 | `ESCAPE_DIRS`, corridor grids | route_checks.py:35-37, :1058 | 16; 0.1/0.2 mm | | engine | |

### E. Router and pattern engine (all change results)

| # | Name | file:line | Value | Class / note |
|---|---|---|---|---|
| 68 | `BUDGET` | route_cost.py:50 | 200 000 expansions | engine; when exhausted the link is left open |
| 69 | `NECK_STEP_MM` | route_cost.py:47 | 0.1 mm | engine |
| 70 | `PROMOTE_ROUNDS` | route_native.py:217 | 3 | engine |
| 71 | `TEE_TRIES` / `TEE_SPACING_MM` / `TEE_AFTER` | route_native.py:1208, 1214, 1218 | 8 / 1.0 mm / 2 | engine |
| 72 | `ORDER` | route_native.py:70 | "constrained" | engine |
| 73 | plane pour fields | route_native.py:172 | thermal 0.2/0.2, connect solid | engine; thermal fields are inert under a solid connect; pour clearance inherits #15 |
| 74 | `_MAX_NEED` / `ANTIPAD_QUERY_MM` / `_QUERY_PAD_MM` | route_scene.py:179, :379; route_channel.py:113; patterns/tap.py:306; patterns/stitch.py:2327 | 3.0 mm | engine, **correctness hazard**: the router's legality test cannot see any compiled clearance, creepage or keep-away beyond 3 mm + the largest item radius (high-voltage or reinforced isolation). Derive from the largest value in `ClearanceTable`. |
| 75 | `pattern_grid`; via-group grid | route_scene.py:198; paths.py:132 | 0.05 (2L) / 0.1 (4L) | engine |
| 76 | `HOP_MM` / `DETOUR_MAX` / `EXIT_SITE_MM` | patterns/hop.py:24, 29, 77 | 6.0 / 1.5 / 2.0 | engine |
| 77 | `TAP_REACH_MM` | patterns/tap.py:47 | 1.5 mm | engine |
| 78 | `MITRE_MM` | patterns/__init__.py:416 | 0.2 mm | engine |
| 79 | spine `WIDE_MM` | patterns/chain.py:840 | 0.4 mm | engine |
| 80 | `PAIR_REACH_MM` / `TRIM_STEP_MM` | route_pair.py:178, 212 | 1.5 / 0.1 mm | engine |
| 81 | `_ITER_CAP` / `LOCK_PASSES` | route_relax.py:76; layout_job.py:57 | 400 / 2 | engine (bounds) |
| 82 | `VIA_GROUP_MAX` | stackup.py:1068 | 12 | engine (model cap, reported) |
| 83 | `SOLVE_HI_MM` | stackup.py:34 | 6.0 mm | engine (solver bound, reported) |
| 84 | measurement rasters | route_verify.py:486, 560, 2878, 3294, 3354; route_scene.py:1451 | 16 samples, 0.2 / 0.02 / 0.02 / 0.02 / 0.1 mm | engine (verdict resolution) |
| 85 | small tolerances | stackup.py:502 (`hole_floor` +0.005); check.py:24/34/75 (0.05 mm, 0.5°); copper.py:255 (+0.05) | | engine |

### F. Fab and assembly

| # | Name | file:line | Value | Class | Note |
|---|---|---|---|---|---|
| 86 | stackup limits | stackup.py:108-140, 361, 381, 384-475 | track, clearance, via, annular, hole, edge, mask, silk, plating, pour_min, via-fill range | fab | Correct home. The 2-layer `edge_clearance`, `hole_to_hole` and `annular_min` carry no citation. The `plating_mm=0.018` function defaults (stackup.py:1044, 1051, 1159, 1191; ampacity.py:173) duplicate `via_plating_mm`. |
| 87 | 2-layer track/clearance | stackup.py:109-110 | 0.127 mm | RoT | JLC's own 0.10 is recorded in `JLC_LIMITS` (stackup.py:322). This is an unsourced margin presented as a fab limit; cite JLC or make it an owner preference. |
| 88 | silk reference-to-edge `EDGE_MM` | silk.py:40 | 0.3 mm | fab (not in the stackup) | Add to the stackup's silk limits. |
| 89 | silk placement tuning | silk.py:41-46 | RINGS, BIG_MM 6, OUTLINE_GAP, MIN_PIECE, MARK_MM, MARK_MOVE_MM | engine | cosmetic |
| 90 | KiCad file-format defaults | layout_emit.py:29-61; place_native.py:147-150 | zone, hatch, teardrop, keepout fills | engine | Mirrors KiCad's own defaults; nothing is enforced. |
| 91 | `CompiledClass` via defaults | constraints.py:956-957 | 0.45/0.20 | RoT (dead) | Always overridden; delete. |

### G. Owner preferences (keep)

| # | Name | file:line | Value | Where the owner wrote it |
|---|---|---|---|---|
| 92 | `PLACE_GRID_MM` | pcb_place.py:1083 | 0.05 mm | §5d |
| 93 | `track_angle` min | dru.py:76 | 135° | §5d (0/45/90) |
| 94 | `SUBGRID_JOG_MM` | route_geom.py:827 | one 45° grid step | §5d |
| 95 | `TEE_TURN_DEG` | constraints.py:263 | 45° | follows from §5d |
| 96 | `PAD_NECK_MAX_MM` | constraints.py:1227 | 1.0 mm | §5b (TI EVM) |
| 97 | orientation-mark numbers | orient.py:54-63 | DOT 0.40–1.00, BAR_W, BAR_PAST, GAP_MM 1.0, MARGIN 0.2, OWN 3.0, AIM 0.20, STEP 0.05 | §4c G2–G6. `PLUS_MM` 0.60 (orient.py:58) is not written in §4c. |

---

## Summary

**Counts per class (97 numbers):**

| Class | Count |
|---|---|
| rule of thumb | 43 (6 of them dead code: #6, #7, #24, #59, #91, and `BUS_KINDS_MATCH`'s duplicate) |
| engine tuning | 26 |
| standard-in-disguise | 12 |
| owner preference | 6 |
| physics requirement in disguise | 5 |
| fab limit | 5 |

### Silent defaults that break §0.3 outright

- **Kindless `Pair()`** gets 90 Ω / 0.5 / 2.0, and the record attributes them to the Pair line that never wrote them (#2–4).
- **Every `amps=`** is sized at 10 °C, and every `Thermal()` uses 10 °C (#8, #9).
- **`Isolation()`** defaults to basic insulation, and `volts=` is read as both peak and rms (#11, #12).
- **`Board()` with no arguments** selects a 4-layer JLC stackup (#1).
- **`kind="spi"`** expands to "pcbc default", not to a number with a source.
- **One non-numeric silent default:** on 2 layers, GND of kind power gets an implicit B.Cu pour. It belongs in the audit too.

### Top rules of thumb by how much they affect boards

1. **Class floor 0.16 mm (#15).** It sets the width and clearance of every undeclared net and every plane pour on every board. On the 2-layer boards nothing routes closer than 0.16 against a 0.127 fab floor (route_channel.py:613). On node the width floor is 0.16 against 0.0889, about 1.8×.
2. **Kind clearance 0.20 mm (#14).** It applies to every power, analog, switch-node, clock and i2c net on all five boards and the waist board, with no source.
3. **Airwire budgets as hard errors: switch_node 8 mm, analog 25 mm (#22, #23).** They stop the place stage. This hits buck's FB and SW (buck overrides SW with `max_mm=6`, also unsourced) and the waist board's `L_5V`, `L_3V3_A` and `L_3V3_B`.
4. **SPI skew 2.5 mm (#5).** It is the waist board's counted warning: 10.2 mm against 2.5 mm (PCBC-HANDOFF.md:49).
   - At pcbc's own ~170 mm/ns microstrip velocity that is about 60 ps against about 15 ps.
   - The waist board declares no SPI clock rate, so the 2.5 mm cannot be derived from anything.
   - At any likely nRF SPI rate the real budget is nanoseconds.
5. **Feedback preset 15 mm, F.Cu only, no vias, 0.2 mm (#20).** On buck's 5V tap the SPICE stage already measures the physics behind it: R_FB_TOP.1 sits 14.02 mV above J_OUT.1 at 2 A (docs/spice-stage.md:623). There is no budget to judge that number against, so the 15 mm stands in for a requirement nobody declared.
6. **10 °C rise, the 0.4/0.25 mm current floor and the 0.8/0.4 via (#8, #18, #19).** Together they set every current width and via (for example buck 5V at 0.781 mm, node LOAD, c3_usb VBUS).
7. **`DECAP_MM` 2.5 / 5.0 (#55, #56).** They drive the placement search, not just warnings (buck's C_IN1 and C_IN2 at 3.40 and 4.34 mm drove the 2026-10-07 change).
8. **`PAIR_FIT_MM` and the 0.15 mm gap (#42, #43).** They clamp the 2-layer USB pair on c3_usb to 0.127/0.127 and mark it "uncontrolled".
9. **Loop budgets of 6 and 20 mm² (#25, #27).** The 20 mm² hot-loop budget never binds: buck measures 3.3 mm² (r1-design.md:764).
10. **Default keep-away of 3 mm (#26).** It would fail the stock buck: FB is 1.62 mm from C_BOOT.2 (copper-plan.md:221).

### Engine constant that can let illegal copper through

`_MAX_NEED` = 3 mm (#74) is the router's search radius. Any compiled clearance, creepage or keep-away larger than 3 mm plus the biggest item radius is invisible to the router's own legality test. KiCad DRC would still catch it at the end, but the router lays copper it thinks is legal. The fix is to derive the radius from the largest value in `ClearanceTable`.

### New board.py inputs needed

| Input | Replaces |
|---|---|
| Rail tolerance / ripple: `NetReq(volts=, tol_pct= or ripple_mv=)` | decap distance, loop budgets, feedback length, SPICE IR-drop gate |
| Per-pin transient current with its edge (on the existing `amps={station: A}` draws, or `transient_a=` + `rise_ps`) | decap loop inductance |
| Switch node: existing `rise_ps` and `volts`, plus the switch's abs-max from the part data | hot-loop budget, switch-node span/area |
| Victim noise budget: `NetReq(noise_mv=)` | keep-away distance, analog span, feedback/sense pickup |
| Bus timing: `Bus(clock_hz=)` plus the parts' t_su/t_h/t_co; I2C mode | SPI skew, I2C bus capacitance |
| Pair: `z_diff_ohm=` required without a kind, skew in ps, `tol_pct=` | #2–4, #46 |
| Thermal environment: `Board(ambient_max_c=)` with the laminate/copper limit, or required `temp_rise_c=` / `rise_c=` | #8, #9 |
| Safety environment: `Board(pollution_degree=, overvoltage_category=, altitude_m=, coating=)`; laminate CTI in the stackup; required insulation class; separate peak and rms volts | #11, #12, #28–31 |
| Fab profile: required `Board(stackup=)`; a manufacturer profile holding courtyard gap, fiducials, silk-to-edge and slot web | #1, #58, #61, #88, #32 |

Where the stackup already carries the number the rule of thumb should use instead: #15 and #16 use `track_min` / `clearance_min`, #59 uses `edge_clearance`, #42 can use `rows` (calibrated JLC width and gap) and `clearance_min`, #19 uses the stackup via plus `via_group`, and #86's plating defaults use `via_plating_mm`. Fiducials, courtyard gap, silk-to-edge, slot web and impedance tolerance have no home yet; they need the manufacturer profile.
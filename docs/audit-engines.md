# Audit appendix C: engines, existing tools, router trial design (2026-10-24, read-only, branch direction-stack)

# pcbc engines audit: router, existing tools, and the primitives-only routing trial

**Headline:**
- **KiCad's push-and-shove router cannot be driven headless in KiCad 10.** The only route to it is `RunAction`, which the API source itself says is not an API. That leaves Freerouting as the one existing router that could sit behind `pcbc tool route`.
- **Freerouting can't follow pcbc's per-Path rules while it searches.** These are per-link widths inside a net, via groups and budgets, station order, junction and tee rules, pairs routed as one object, and the 0/45/90 nm grid. Breaking one of those would only be caught by a check after routing.
- **Removing the router does not remove the geometry engine.** Any primitives-only trial needs a fast legality check. That check is `route_scene` + `route_geom` + `route_grid` (about 2.9k lines), and KiCad has nothing headless that checks one item at a time. Only the search code would go: `route_cost`, `route_relax`, `route_pair` and the search half of `route_native`.

I read the code on `/Users/rileymccarthy/pcbc-wt/direction-stack` and `/Users/rileymccarthy/pcbc-wt/tools-r5`, and nothing was run. One side effect: the web fetch tool automatically cached a copy of the FastHenry user guide PDF under the session's `tool-results/` folder. I did not download it on purpose.

## 1. Inventory of engines and large subsystems (line counts from direction-stack)

| Subsystem | Files (lines) | What it does | Existing tools that could replace it | Assessment |
|---|---|---|---|---|
| **Router search** | route_native 2642, route_cost 1410, route_pair 330, route_relax 973 (**5,355**) | Routes link by link with an A* search over an octilinear lattice. Cost is `length + Σ pitch·tan(θ/2) + vias·price`. Pairs are routed as one centreline. A final string-pull removes staircases. | Freerouting (headless CLI, DSN/SES); KiCad's push-and-shove router (not headless, see §2); KRT (used before and deleted 2026-09-25, reasons in `docs/copper-plan.md`); tscircuit capacity-autorouter (TypeScript, own format, studied in `docs/tscircuit-notes.md`). | Only Freerouting is a realistic swap, and only for plain signal nets. Path physics can't be held during its search. This is §0.4's open question (b): settle it by measurement. |
| **Legality judge and geometry** | route_scene 1739, route_geom 968, route_grid 213, route_emit 189 (**3,109**) | Turns the placed board into obstacles. Judges copper by five clearance rules plus the grid rules (0/45/90° on integer nm, pad entered through its centre). Answers in milliseconds. | KiCad DRC via `kicad-cli pcb drc`. It is authoritative but whole-board only and needs an emitted board: `pcbc tool kicad` took 2.3–4.0 s on the small boards. The KiCad 10 IPC API has no DRC command. | **Keep whichever arm wins.** It is the inner-loop check both the router and an AI drawing copper need, and KiCad stays the arbiter at commit. |
| Congestion map | route_channel 951 | Lists every channel between obstacles and how many tracks fit through it. | None known. | Little use so far: node's trial 1 made 66 tool calls and none were `channels`. Keep only if the trials use it. |
| **Patterns** | patterns/ 5149 (stitch 2458, chain 934, tap 550, hop 494, `__init__` 713) + fanout 165 (**5,314**) | Fixed-order copper: hop, chain (station order), tap (pad-to-plane via), stitch (thermal arrays, guards, plane stitching), and fanout escapes. | KiCad via-stitching action plugins: GUI only, headless use unconfirmed. Freerouting has a fanout step. Nothing physics-driven. | Keep. The whole-board trial below (variant B2) tests whether the AI can do this work with `via`. |
| **Placement** | pcb_place 1363, place_native 525, place_solve 142 (2,030) + outline 653 + css/layout 831 + silk 878 | Relational placement (`Place(to="U1.VIN")`, `edge=`, CSS anchors), the derived board outline, and silkscreen reference placement. | No headless KiCad auto-placer (status in 10 unconfirmed). KRT's placer was rejected (copper-plan.md). tscircuit's pack layout uses its own format. | Keep: relational placement is pcbc's own language. Its overlap and edge-clearance checks can move into KiCad DRC rules (courtyard overlap is already a KiCad check). |
| Schematic auto-layout | sch_auto 1342, sch_place 906, sch_core 602, sch_score 473, sch_gen 210, sch_font 37, symbol 220 (3,790) | Lays out a readable sheet from the netlist, around the locks in `schematic.core.py`. | None mature for KiCad 10 sheets (SKiDL's generator and netlistsvg unconfirmed or not KiCad). | Keep, per the owner's decision in §0.4. |
| KiCad writers | Board: layout_emit 588, layout_prims 1028, gen 988, sexp 235, seed 360, project 85, dru 357, apply 175, core_probe 203 (4,019). Sheet: sch_emit 3778, sch_prims 566 (4,344) | One writer of `.kicad_pcb`, `.kicad_sch` and `.kicad_dru`, checked line by line against KiCad's own round trip (`kicad-cli pcb upgrade`). | kicad-python / IPC API (MIT, but needs a running KiCad GUI in 10 and can't export); pcbnew SWIG (deprecated, removal planned for 11); kiutils (GPL-3, KiCad 10 support unconfirmed). | Keep. It is already validated by KiCad's round trip. Importing a GPL library into MIT pcbc is a licence problem. Re-evaluate when KiCad 11's headless API server ships. |
| Fab / CPL | fab 1765, cpl 404, model3d 236 (2,405) | Already calls `kicad-cli` for Gerbers, drill and DRC. Custom: JLC BOM/CPL with rotation measured against JLC's own footprint, fiducials, fab-board diffs and stamps. | `kicad-cli pcb export pos`; KiKit `fab jlcpcb` (hand-entered `JLCPCB_CORRECTION` field per symbol); kicad-jlcpcb-tools rotation database (unconfirmed). | Keep. Measured registration is stronger than hand-entered corrections. At most, adopt `pcb export pos` for the raw positions. |
| Review page | review 1740, sch_tiles 376, sch_bench 209 (2,325) + tools/*.mjs 1352 + vendored three.js 0.179.1 (580 KB) | HTML page built from `kicad-cli` SVG/GLB/render output; a no-JavaScript static page for phones; staleness facts. | KiCanvas, InteractiveHtmlBom, KiBot (licences and fit unconfirmed). | Already mostly glue. Low priority to change. |
| SPICE extraction | tool_spice 682 | Bench B1: a Path's copper becomes a resistor network, ngspice solves `.op`, and each piece is judged against its rating. | KiPI, padne, kicad-zone-resistance, FastHenry (§2). | Already glue around ngspice. Its stated gap, nets with a pour marked "not checked", is what padne and KiPI solve. Evaluate one of them with a known-answer test. |
| Impedance / ampacity solvers | stackup 1351 | Closed-form microstrip (Hammerstad–Jensen), coupled microstrip, Wadell stripline, conductor-backed CPW, IPC-2221/2152 widths, via current, creepage tables, JLC `z_bias` calibration. | scikit-rf `MLine` and `CPW`; KiCad's line calculator (no CLI); openEMS / gerber2ems. | Move microstrip and CPWG to scikit-rf with a known-answer test. Coupled microstrip and stripline have no scikit-rf class, so they stay custom (KiCad's own code is a reference for known answers). Use openEMS only at commit. |
| **AI tool layer** (tools-r5) | tool 3546, tool_show 232, via_budget 183 (3,961) + `tests/test_tool.py` 1990 | Session, journal, handles. Commands: state, route, blockers, channels, rip, lock, move, check, kicad, show, preview, reserve, omit, via, commit, uncommit, spice. A commit is judged by the build's own verdict (KiCad included) against a baseline. | KiCad MCP servers, e.g. mixelpixx KiCAD-MCP-Server (MIT: generic item edits plus a Freerouting call); Freerouting's MCP `autoroute_board`. | Keep: none of them knows pcbc's requirements or its verdict. Removing the router is not just deleting files: `tool.py` imports `route_native`, `route_cost`, `route_scene` and `route_verify` internals in about 25 places, so `route`, `blockers` and pairs need rewriting. |

Out of scope but large: route_verify 3659, route_checks 1831, constraints 2833, language 3299, build 2080. Router and pattern tests total about 10.4k lines. `docs/audit.md`, which §0.2 refers to, does not exist yet.

## 2. Research findings

**Freerouting**
- **Licence:** GPL-3.0. Running it as a separate process keeps it outside MIT pcbc.
- **Version:** v2.5.0 was published 5 October; the year is inferred from the page as 2026.
  - It ships standalone native CLI binaries for macOS arm64/x64, Linux and Windows, so no Java is needed.
  - It adds a KiCad 10+ IPC plugin mode, which needs the KiCad GUI.
  - It claims the optimizer is deterministic ("results are consistent and repeatable across runs").
  - On its own 1,157-board corpus, boards with zero DRC violations went from 30.9% to 75.0%.
- **CLI:**
  - `-de file.dsn` and `-do file.ses`
  - `-mp` (maximum passes) and `-mt` (threads)
  - `-drc` writes a report in KiCad's JSON DRC format
  - `-inc` skips named net classes
  - `--gui.enabled=false`
  - `--router.layers.routable=…`
  - There is also a REST API server.
- **Routing only selected nets: no such option.** `-inc` excludes whole net classes. Routing a subset would need a DSN that holds only those nets unrouted. Whether "protect"-type wires stay fixed in 2.x is unconfirmed (draft PR #793, closed).
- **Pairs and length:** a differential-pair data model and KiCad auto-detection were merged (PR #980). Whether it routes pairs coupled is unconfirmed. Automatic length tuning is still an open issue (#716).
- **KiCad 10 round trip:**
  - `kicad-cli` 10 has no DSN export and no SES import.
  - The SWIG `ExportSpecctraDSN(BOARD*, path)` and `ImportSpecctraSES(BOARD*, path)` are documented in the 10.0 header as working without a GUI frame. I did not test this, and SWIG removal is planned for KiCad 11.
  - IPC `ImportSpecctraSession` exists only on master (11 development), not in 10.0.
  - The v2.4.1 notes say KiCad's DSN export omits board-edge clearance.
  - To keep §1's "no KiCad file as an intermediate", pcbc would write the DSN and parse the SES itself.

**KiCad 10 IPC API / kicad-python**
- **Needs the GUI:** in 9 and 10 the API "only supports communication with a running instance of the KiCad GUI". There is no plotting or export, and the PCB editor is the only editor covered. Headless use through `kicad-cli` and export arrive in KiCad 11.
- **kicad-python:** v0.8.0 (2026-08-30), MIT. Its own page says it can't manipulate design files without KiCad running.
- **Editing items:** 10.0 has create, update and delete items, `BeginCommit`/`EndCommit`, `GetConnectedItems`, `RefillZones`, `InteractiveMoveItems` and `HitTest`.
- **No routing command:** there is nothing for the router and no DRC run, in 10.0 or on master.
- **`RunAction`:** the only way to reach a tool. The proto file says tool actions "are specifically *not* an API" and are "for low-level prototyping purposes only". The router is an interactive tool driven by the cursor.
- **Conclusion:** push-and-shove cannot be driven headless today. The API can only create items.

**FastHenry**
- **Versions:** the maintained version is FastHenry 3.0wr (Whiteley Research): 3.0.24, dated 2024-03-14, also in the wrcad/xictools repo. MIT re-released FastHenry under the new MIT licence in 2003. FastHenry2 (FastFieldSolvers) is source-available, and its exact licence text is unconfirmed.
- **Input format:**
  - Nodes, plus segments with width, height and conductivity.
  - Keywords: `.Units`, `.Default`, `.External` (ports), `.Freq`, `.Equiv`, `.End`.
  - Reference/ground planes; the guide includes "Holey ground plane", "Vias and Meshed Planes" and "Printed Circuit Board" examples.
- **Output:** frequency-dependent R and L impedance matrices; ports define the loops. Frequency 0 gives resistance only.
- **Accuracy:** the ground-plane construct can be inaccurate without enough filaments.
- **Apple Silicon:** support was listed as a to-do for the AVX code; a plain build there is unconfirmed.

**Elmer FEM**
- **Licence:** GPL v2 / LGPL v2.1 badges.
- **Solvers:** a static current conduction solver whose Joule heating feeds the heat-equation solver (documented on the FreeCAD wiki page for Elmer's solver).
- **Gaps:** there is no PCB pipeline. pcbc would have to mesh the copper itself (gmsh) at an extreme aspect ratio (35 µm thick over tens of mm). Release, version and shell-element options are unconfirmed.

**Ready-made PCB DC and PDN tools found (better fits than Elmer)**
- **padne:**
  - GPL-3, 2.5D FEM DC voltage drop.
  - Reads `.kicad_pro` through pcbnew. Sources and sinks are directives in the schematic, e.g. `!padne CURRENT i= f= t=`, which pcbc could write since it writes the sheet.
  - CLI `padne solve`, with ParaView `.vtu` export.
  - Not validated against hardware.
- **KiPI:**
  - GPL-3, v0.9.1 alpha.
  - Covers DC voltage drop (2.5D FEM), AC PDN impedance (plane cavity, spreading inductance, decap RLC models), coupled noise, and optional thermal.
  - Reads `.kicad_pcb` standalone, with accuracy tests against hand calculations.
  - Its Triangle mesher is "not to be included in commercial products".
  - A batch headless mode with structured output is unconfirmed.
- **kicad-zone-resistance:**
  - KiCad 10.0.1+, built on the IPC API, so it needs the GUI. Uses a finite-difference method.
  - Claims within 20% of micro-ohm-meter measurements.

**scikit-rf**
- v2.2.0 (2026-10-18), BSD-3.
- `MLine` (microstrip): Hammerstad–Jensen, Schneider or Wheeler quasi-static models, with Kirschning–Jansen dispersion by default and others available.
- `CPW`: Ghione–Naldi, with `has_metal_backside=True` for grounded CPW.
- **No coupled microstrip and no stripline** class in `skrf.media`.

**openEMS**
- GPL-3, EC-FDTD solver with Python bindings. The latest release version is unconfirmed.
- Its PCB use is through Antmicro's **gerber2ems** (Apache-2.0): Gerbers + drill + `stackup.json` give S-parameters and impedance. It is slow, and pixel size limits large boards.

**KiCad's impedance calculator**
- The 10.0 source has microstrip, coupled microstrip, stripline, coupled stripline, coplanar, coax and twisted pair under `pcb_calculator/transline/`.
- It is GUI-only: `kicad-cli` 10 has no calculator subcommand.
- I can't confirm whether KiCad 10's new time-domain tuning profiles compute impedance.

**Other:** atlc (GPL, a 2D finite-difference solver) is old (4.6.1); its FAQ says accuracy on open structures such as microstrip is not properly evaluated. Not a fit.

## 3. The "AI routes with primitives only" trial

**What already exists in tools-r5**
- Commands: `open --from core|gen`, `state`, `show`, `check`, `kicad`, `rip`, `move`, `reserve`, `omit`, `lock`, `commit`/`uncommit`, `spice`.
- **`via NET x,y [--from PAD]`** lays one via plus a stub from a pad. It is the only drawing primitive today.
- The legality judge is `tool._judge`: all of `route_scene.clashes`, the grid rules, the junction rule, and new path-gate facts.
- `route_grid.snap_octilinear` exists, and `copper_bar` provides the quality numbers.
- `journal.jsonl` records wall time per call.

**What the trial still needs**
1. **`draw` command:**
   - Form: `pcbc tool draw B NET --layer L --width W --pts "x,y;x,y@B.Cu;…" [--link NET:A->B] [--dry]`.
   - A layer change at a point places the net's via, or its via group.
   - Several polylines per call, to spread the 0.27–0.35 s Python start-up.
   - Judged by `_judge`. Width must be at least the link's compiled width per layer and vias at least the class size: limits narrow, never loosen.
   - Checked against the via budget; reports open links before and after, as `route` does.
   - `--link` gives the pieces a link key so the junction rule judges them correctly.
   - **Open decision for the lead:** may `draw` snap points to 45° (pure geometry), or must it refuse with a fact? The grid rule demands exact 45° on integer nm, which hand-typed coordinates will often miss.
2. **A build with the router off.** Today the build re-routes every unlocked piece after a commit (ai-tools.md §4.9). Without this flag, arm B is secretly router-assisted. An open link must become a fact instead. A second switch turns the patterns off for variant B2.
3. **Token accounting** per session, from the agent's usage records.
4. **Banned in arm B:** `route` and `blockers` (it runs the router's search), and `preview` while it runs the route stage.

**Arms and starting states**
- **Arm A:** tools-r5 as it is.
- **Arm B1:** primitives only, patterns kept.
- **Arm B2:** primitives only, patterns off (blinky and buck only).
- **Arm C (optional, §0.4 b):** Freerouting behind `route`. pcbc writes a DSN with all other copper fixed, reads the SES into pieces, and runs the same `_judge`.
- **S1, the hard links:** start from the same commit's batch build, as in trials 1–2. Cheap; it measures how well each arm repairs what the batch left open.
- **S2, the whole board:** `--from core`, every net open. **This is the one that answers "is the router needed at all."** Boards: blinky, buck, c3_usb, node, then one region of ds2 or the waist board for scale.

**Metrics**
- **Result:**
  - KiCad unconnected count.
  - DRC errors and warnings by type.
  - Path gates: chains, junctions, necks, lengths, pair coupling %, uncoupled mm, skew.
  - Via budgets, plane islands, SPICE B1.
  - Whether the build after commit equals what the session showed.
- **Quality, on the same nets, against the router:** `copper_bar` length/airwire ratio, vias, degrees of turn per mm, micro-segments.
- **Cost:**
  - Tool calls by kind.
  - Refused (illegal) draws and their facts.
  - Tool wall and CPU time from the journal.
  - LLM tokens in/out and dollars.
  - Session wall-clock and number of full builds.
- **Scale:** calls and tokens per link and per mm of copper. Weigh this against the waist board's 1–12 h build.

**Fairness**
- Same model and effort, same prompt with only the tool list different, and the same 60 min time box as trial 1.
- Same starting sha and the same tool commit for shared code; record machine load.
- At least 3 runs per arm per board.
- A pilot round to fix `draw`'s defects, then freeze the tool (arm A had five defect rounds).
- An independent checker using the build's own verdict.
- A decision rule fixed before running, with the owner setting the quality tolerance and cost multiple.
- **Re-run arm A on the frozen commit.** The old figures are context only. They ran on d5a896a and b74f213, and the grid rules (2026-10-17) and the tee (2026-10-18) have changed since. For reference:

| Board | Trial 1 (d5a896a) | Trial 2 (b74f213) |
|---|---|---|
| buck | 0 open, 34 calls, 11.6 min (61 s of its 132.5 s tool time was searches that hit their budget) | — |
| c3_usb | 1 open (the VBUS jumper, infeasible under the old rule), 52 calls, 17.5 min | 23 calls, 9 min |
| node | 1 open, 66 calls, 26 min | 22 min |

## Sources
- Freerouting: [repo](https://github.com/freerouting/freerouting), [CLI args](https://github.com/freerouting/freerouting/blob/master/docs/command_line_arguments.md), [releases](https://github.com/freerouting/freerouting/releases), [v2.5.0](https://github.com/freerouting/freerouting/releases/tag/v2.5.0), [diff-pair issues](https://github.com/freerouting/freerouting/issues?q=differential+pair)
- KiCad IPC API and SWIG: [IPC API for add-on developers](https://dev-docs.kicad.org/en/apis-and-binding/ipc-api/for-addon-developers/), [SWIG deprecation](https://dev-docs.kicad.org/en/apis-and-binding/pcbnew/), [editor_commands.proto 10.0](https://gitlab.com/kicad/code/kicad/-/raw/10.0/api/proto/common/commands/editor_commands.proto), [board_commands.proto 10.0](https://gitlab.com/kicad/code/kicad/-/raw/10.0/api/proto/board/board_commands.proto), [board_commands.proto master](https://gitlab.com/kicad/code/kicad/-/raw/master/api/proto/board/board_commands.proto), [SWIG helpers header 10.0](https://gitlab.com/kicad/code/kicad/-/raw/10.0/pcbnew/python/scripting/pcbnew_scripting_helpers.h)
- kicad-python: [docs](https://docs.kicad.org/kicad-python-main/kicad.html), [PyPI](https://pypi.org/project/kicad-python/)
- KiCad 10: [kicad-cli docs](https://docs.kicad.org/10.0/en/cli/cli.html), [release blog](https://www.kicad.org/blog/2026/03/Version-10.0.0-Released/), [transline source listing](https://gitlab.com/api/v4/projects/kicad%2Fcode%2Fkicad/repository/tree?path=pcb_calculator/transline&ref=10.0), [headless SES forum thread](https://forum.kicad.info/t/gui-agnostic-import-for-specctra-session-to-allow-headless-scripted-auto-routing/41063)
- FastHenry: [FastHenry2](https://www.fastfieldsolvers.com/fasthenry2.htm), [user guide](https://www.fastfieldsolvers.com/Download/FastHenry_User_Guide.pdf), [3.0wr changelog](https://people.freebsd.org/~rodrigo/fasthenry-3.0wr-031424.changelog.txt), [xictools](https://github.com/wrcad/xictools)
- Elmer: [repo](https://github.com/ElmerCSC/elmerfem), [FreeCAD static current page](https://wiki.freecad.org/FEM_EquationStaticCurrent)
- scikit-rf: [media index](https://scikit-rf.readthedocs.io/en/latest/api/media/index.html), [MLine](https://scikit-rf.readthedocs.io/en/latest/api/media/generated/skrf.media.mline.MLine.html), [CPW](https://scikit-rf.readthedocs.io/en/latest/api/media/generated/skrf.media.cpw.CPW.html), [PyPI](https://pypi.org/project/scikit-rf/)
- openEMS: [repo](https://github.com/thliebig/openEMS), [gerber2ems](https://github.com/antmicro/gerber2ems)
- atlc: [man page](https://manpages.debian.org/jessie/atlc/atlc.1.en.html)
- PCB DC/PDN tools: [padne forum post](https://forum.kicad.info/t/presenting-padne-a-tool-for-dc-power-delivery-network-analysis/64966), [padne repo](https://github.com/atx/padne), [KiPI](https://github.com/drewsum/KiPI), [kicad-zone-resistance](https://forum.kicad.info/t/resistance-and-pdn-plugin/70648)
- Other: [kiutils](https://github.com/mvnmgrx/kiutils), [KiKit JLCPCB](https://github.com/yaqwsx/KiKit/blob/master/docs/fabrication/jlcpcb.md), [KiCAD-MCP-Server](https://github.com/mixelpixx/KiCAD-MCP-Server)

Key local paths:
- `/Users/rileymccarthy/pcbc-wt/direction-stack/docs/direction.md` (§0, §5)
- `/Users/rileymccarthy/pcbc-wt/tools-r5/docs/ai-tools.md`
- `/Users/rileymccarthy/pcbc-wt/tools-r5/src/pcbc/tool.py` (`_judge` ~l.808, `cmd_via` ~l.3221, parser ~l.3422)
- Trial results: `~/.claude/projects/-Users-rileymccarthy-Documents-MaD/53e19ae4-b53e-47b5-bcd4-d03eaa58410c/verify/trial{,2}/{buck,c3_usb,node}/results.json`
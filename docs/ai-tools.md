# AI tools: the router as a call, the AI as the driver (trial design)

> **Rust + Starlark (2026-10-26).** This document describes the Python tree's `board.py`. Boards for the Rust binary are
> `board.star`; `pcbc lang --json` is the language as built, and `docs/rust-architecture.md` §9 lists every keyword
> that moved (`match_mm` → `skew_ps=`, `NetReq kind=` → `Net(kind=)`, `Pair kind=` → `standard=`, `Bus kind=` →
> `standard=`/`clock_hz=`, `Loop(mm2=)` → `max_nh=`, `Thermal(across_planes=, fill=)` → layout decisions). Where this
> document and `pcbc lang` disagree on a keyword, `pcbc lang` is the language.

Written 2026-10-17 for the trial the owner asked for ("Yes" to: give the AI good per-net tools, the AI drives
placement and routing judgement, the tool does the geometry, fast checks in the loop, SPICE as the final behavioural
check; measure it against the batch generator). `docs/direction.md` wins over this document: §2 (two layout
sources, `board.py` and `layout.core.py`; `layout.gen.py` is generated), §7 (the AI drives where judgement is
needed), §7b (errors are facts, never suggestions), §8 (only a KiCad-backed check says `verified`).

Every number below names the command and the log that produced it. Logs:
`~/.claude/projects/-Users-rileymccarthy-Documents-MaD/53e19ae4-b53e-47b5-bcd4-d03eaa58410c/verify/trial/design/`
(called `trial/design/` below). The boards were scratch copies of `examples/` at dev `2446c83`
(`rsync -a --exclude layout`), with `pcbc.__file__` in this worktree (`trial/design/provenance.txt`).

---

## 1. The hypothesis, and what it is measured against

The batch generator (`pcbc build`: auto-place, then the router over every open net in `net_order`) fails on
judgement: decap order, connector orientation, header escape, route order. Each AI iteration on a big board is a
full rebuild (the waist board: 1-12 h). The proposal: the router becomes a **tool the AI calls per link** in
seconds. The AI decides topology, order, waypoints and moves. The tool lays legal geometry under the net's own
physics (`NetReq`, `Path`, `Pair`). It answers with copper, or with a fact that names what blocks and where.

**Baseline: the batch result on dev.** `pcbc build <board> --upto route`, run twice: once in the integrate journal
(`verify/integrate/boards/summary.txt`) and once here (`trial/design/build-*.json`, `build-*.stderr`). Both runs
gave the same open links:

| board | open links after a full build | route stage CPU |
|---|---|---|
| buck | VIN `J_IN.1 -> C_IN2.1` (Path line 53): "no layer change has room for its 2-via group" | 11.1 s, of which VIN 8.9 s |
| c3_usb | VBUS `J1.B4A9 -> U2.1` (Path line 209), VBUS `J1.B4A9 -> J1.A4B9` (station J1.VBUS) | 5.0 s |
| node | VBUS `J1.A4B9 -> U2.1` (Path line 66), VBUS `J1.A4B9 -> J1.B4A9`, VBUS `U2.3 -> U3.5`; USB_DP `J1.A6 -> J1.B6` | 25.0 s |

Seven links in total. Because a net with an open link ships none of its generated copper (`route_native.drop_unfinished`),
each board fails the build on these links alone.

## 2. Where the tool sits

| What | Who writes it | Read by the build? |
|---|---|---|
| `board.py` | the AI | yes (source) |
| `layout.core.py` | the AI. `pcbc tool commit` writes its lines on the AI's command, and they are the AI's locks | yes (source) |
| `layout/<name>/routed/layout.gen.py` | the build | the build writes it and stamps it; the tool reads it as obstacles (§7, Q1) |
| `layout/<name>/tool/` (session) | the tool | **never**. It is scratch: `build._clear_built` does not touch it, and nothing in a build opens it |

The tool never writes `layout.gen.py`, the emitted board or a stamp. Its only lasting output is `layout.core.py`
lines, and it writes them only through `commit`. A later `pcbc build` reproduces what the AI committed, or fails
with the build's own facts. That build is the judge, and the session is not.

## 3. The session

`pcbc tool open <board.py> [--from gen|core]` loads the board once:

1. `language.load_board` (board.py and layout.core.py), then `place_native.place`, which is the build's own placement.
2. `layout_job.load_core` and `layout_emit.stamp`. Core copper becomes locked pieces (`route_native._core_piece`).
3. With `--from gen` (the default): the last build's `layout.gen.py` is loaded with `language.load_layout(source="gen")`
   and becomes pieces. Each piece of a path link keeps its link key, read back from its role group
   (`pcbc:<reason>:<link key>`, `route_native.to_objects`), so the junction rule (`route_scene.JunctionRule`) sees
   the same copper the build's router saw. The group names only a link key, so a fanout or tap stub's `@<pad>` key
   cannot be recovered from it. Such a stub comes back as the net's own copper, and the trial records any link
   whose verdict changes because of that. The route stamp
   must match the current inputs (`build.stale_reason`). If it does not, `open` fails and names the stale file.
   With `--from core` the session has only pads and core copper. Every net is open, and nothing waits on a build.
   That suits a board whose build takes hours.

**What persists, and where.** All of it lives under `layout/<name>/tool/`:

- `session.pkl` holds the placement the router reads: `job` (a `CompiledJob`), `feet` and `poses`. It also holds every
  session piece with its handle and origin, and the Place overlay (§4.5).
- `session.json` holds the stamp: the shas of `board.py`, `layout.core.py` and the part files (`build._inputs`), plus
  the shas of the gen file and the core text the session last wrote. Any drift refuses the next call and names the file.
- `journal.jsonl` gets one line per call: the command, its arguments, the result and its wall time. This is the trial's
  measurement, and it is the call order that makes a session reproducible (the router is deterministic, so the same
  journal gives the same copper).

**Handles.** Every piece has a handle the AI can name. `g<line>` is a `layout.gen.py` line. `c<line>` is a
`layout.core.py` line. `t<n>.<k>` is piece k of tool call n, and `t<n>` is the whole call.
A link is written `NET:A->B` (`VIN:J_IN.1->C_IN2.1`). `NET` alone means every open link of the net, in
`route_native.net_links` order. `NET#k` is the k-th open link that `state` lists.

**How a call stays fast.** Placement is the only expensive step, so a call never runs it again. `move` is the one
exception, and it runs it on purpose. Each call reloads `board.py`, which takes 0.03-0.05 s and supplies the circuit,
paths and lines that the facts name. It unpickles the placement in 0.001-0.004 s. It rebuilds the scene from feet, core
and session pieces with `route_native.final_scene`, in 0.002-0.011 s. Rebuilding the scene each time means `rip` needs
no remove operation on `Scene`, and no stale index or `Verdicts` cache can survive a change. Measured on the three
boards (`trial/design/spike-*.json`, `spike_latency.py`):

| step | buck | c3_usb | node |
|---|---|---|---|
| `load_board` | 0.031 s | 0.045 s | 0.045 s |
| `place` (open and move only) | 3.32 s | 4.81 s | 6.53 s |
| load gen + pieces | 0.008 s | 0.039 s | 0.050 s |
| scene (`final_scene`) | 0.002 s | 0.010 s | 0.011 s |
| pickle dump / load (bytes) | 0.7 / 1.0 ms (68 KB) | 2.7 / 1.8 ms (164 KB) | 3.2 / 3.6 ms (294 KB) |
| `net_links` | 0.006 s | 0.007 s | 0.007 s |
| `audit` (every clearance) | 0.004 s | 0.022 s | 0.021 s |

A daemon process is not needed. Without it, a session survives a crash, and two shells cannot share state by accident.

## 4. The calls

Every call is `pcbc tool <cmd> <board.py> ...` and prints one JSON document on stdout. A refusal exits 1 with
`{"ok": false, "facts": [...]}`. Every fact states what, where (x,y and layer), the measured numbers, and the
`board.py` or `layout.core.py` line responsible. No fact proposes an edit (§7b).

### 4.1 `state`
This call lists the open links (`route_native.net_links`, filtered by `open_links(pads_only=True)`). Each comes with its
link spec, both ends with their coordinates, and the physics it will be held to: width per layer, clearance, the via
group, the via budget and `length_mm` (`route_cost.net_cost` and `link_nc`). It also lists the session's pieces by
origin and the overlay moves. It reuses everything listed and adds nothing new.

### 4.2 `route <link> [--layers L,..] [--width W] [--vias-max N] [--waypoints "x,y[@L];..."] [--avoid x0,y0,x1,y1[@L]]... [--budget N] [--dry]`
This call lays one link under the link's own physics. It is the search that `route_nets.lay()` runs, lifted out of the
closure: `link_nc`, then `junction_rule`, then `route_layers`, then `Router.link`, then `_runs_to_pieces`. So the batch
and the tool cannot drift apart: they are one function.

- **The options narrow the physics. They never loosen it.** `--layers` must be a subset of the link's allowed layers.
  `--width` must be at least the compiled width on each layer. `--vias-max` must be at most the path's budget. A value
  outside these limits is a fact that names the Path or NetReq line and its compiled number. It is not clamped.
- **`--waypoints`** split the link into legs: a to w1, w1 to w2, and so on to b. Each leg is a `Router.link` between
  `_Point` terminals. `@L` fixes the layer of the leg leaving a waypoint. A layer change at a waypoint places the
  link's via, or its via group (`Router.group_plan`), there, and the via is judged like any other.
- **`--avoid`** adds a temporary keepout `Item` to a `Scene.fork()`. The copper is still judged against the real scene.
- **`--budget`** caps node expansions. The tool's default is 50,000. The batch uses `route_cost.BUDGET` = 200,000, and
  that whole budget is what buck's VIN link exhausts: 10.07 s and 200,001 expansions on its own
  (`spike-buck.json`). The searches that fail early cost 0.006-0.032 s (c3_usb VBUS, 13 expansions; node VBUS, 108;
  node USB_DP, 0).
- **On success** the pieces join the session as `t<n>`, unless `--dry`. The result reports the handles, the pieces
  (layer, ends, width; via at, size, drill), the length per layer, the vias used against the budget, the cost, the
  links it closes, and `route_verify.verify_copper` over the new pieces (empty when sound).
- **On failure** the result is the build's `Failed` record and its `move_lines` text. On top of that, each blocker
  carries its handle, kind, net, layers, box (x0,y0,x1,y1) and hit count, plus `_source_of`'s line. A problem file is
  written in `write_problems`' format, so a failure becomes a fixture. The spike already shows what these facts look like:
  buck VIN is held by `layout.gen.py:56 [5V]` (463 hits), the board edge (412), `L1.1 [SW]` (238), the `FID2_mask`
  keepout (224) and `L1.2 [5V]` (219). node USB_DP cannot leave its pad, which is held by `layout.gen.py:257
  [USB_DN]`. node VBUS is held by `J1.B8`, `R_CC1.1 [CC1]` and `layout.gen.py:119 [GND]`.
- **Pairs.** A link between two pair stations is laid as one object (`route_pair.route_pair_link`, direction §5).
  A link inside one half (node's `J1.A6 -> J1.B6`, the USB-C flip jumper) is a single-net link, and the result says
  which of the two it was.

### 4.3 `blockers <link>` and `channels [--region x0,y0,x1,y1]`
`blockers` answers "what would I rip or move". It lays the link on a scene that holds only pads, the board edge,
keepouts and core copper (`build_scene` plus the core pieces; `--ignore-core` drops the core too), under the same physics. It
then judges every piece of that ideal copper against the full session scene with `route_scene.clashes`. The result
is every item in the way, each with its handle, source line, box, layer and the gap it has against the gap it needs. It also
gives the ideal length and via count. If even the ideal route fails, the obstacle is placement (pads, edge,
keepouts), and the fact is that `Failed` record. The new code is only the stripped scene and the per-piece clash list.

`channels` is the existing congestion map (`route_channel.channels`, `pcbc route --channels`) run over the session
scene. It reports every gate between two obstacles with the tracks it fits, plus the sealed pads. It is reused as it is.

### 4.4 `rip <handle|net|link>...`
This call removes session pieces of origin `g` or `t`, then rebuilds the scene. It reports the links that are now open
(the `open_links` before and after). A `c<line>` is the AI's lock in its own file, and `rip` refuses it with that fact:
the AI edits `layout.core.py` itself.

### 4.5 `move <ref> (--by dx,dy | --at x,y | --rot R | --to REF.PIN [--toward ..] [--gap G])`
This call rewrites that part's `Place()` in the session's **overlay**: a copy of `layout.core.py` with the same line
numbers, so every fact names the AI's real line. It then runs placement again. `--by` and `--at` become
`at=(x, y)` from the resolved pose. `--rot` keeps the part's anchor. `--to` and `--toward` keep the relation form.
`place` gets one new argument, `language.load_board(..., core_path=)`. The placement rules are checked again
exactly as the build checks them: `layout_report`, `route_aware_report`, `corridor_errors` (a path exit blocked by
placement), the orientation-mark errors (`orient_errors`), and `check.check_text` on the in-memory place-only board.

The result is every pose that changed. That includes each part placed `to=` the moved one, transitively, because it
moves too. (Round 8, §18.2: any other part the placement would move refuses the call unless `--accept` names it, and an
`edge=` is replaced only with `--drop-edge`.) It also includes the placement facts, the session pieces that now clash (`audit`), and the links that
opened. The call rips nothing on its own. A move that `place` refuses leaves the overlay unchanged and returns the
refusal. Cost: one placement, 3.3-6.5 s. A cProfile of node's `place` (`trial/design/place-profile-node.txt`) puts
77 % of it in `pcb_place._attach` / `_clashes` (3.3 M `world_box` calls) and 21 % in the orientation pass. An index there
would make `move` cheaper, but that is outside this trial.

### 4.6 `check` (in-process, about 0.3 s)
- **Connectivity**: `open_links(pads_only=True)` per net (0.12 s on node), against the result at `open`.
- **Clearance**: `route_scene.audit` over all copper (0.004-0.022 s), plus `verify_copper` on the session's own pieces
  (octilinear legs, fanout lanes, via rules).
- **Path physics**: the session's copper is emitted **in memory** (`to_objects`, then `emit_board` onto `Placement.text`:
  0.075 s for the base, 0.015 s for the emit on node). The build's text gates then run on it unchanged: chains, pairs,
  junctions (`path_junctions`), pad necks, `path_lengths`, barrels and thermal. These gates already judge core
  copper by topology (`route_verify.core_link_items`), so a committed line is judged exactly as it will be after the
  build. The chain and pair gates took 0.055 s and 0.005 s on node. The gate list moves out of `build._build_job` into
  one function that the build and the tool both call. The plane gate needs KiCad's fill, so it runs in `kicad` and
  not here.
- `check` never says `verified` (§8). It says `in-process: clean` or lists the facts.

### 4.7 `kicad` (the arbiter, about 7-8 s)
This call writes the session's board to `layout/<name>/tool/board.kicad_pcb` with its sidecars (`project.write_sidecars`).
It then runs `netcheck.check_copper` (KiCad DRC with refill, and the unconnected count) and the plane gate. The batch's
KiCad gate cost 5.9-7.6 s of wall time per board (`verify/integrate/boards/summary.txt`). The result is KiCad's own
violations, each tied to the session handle at its coordinates.

### 4.8 `show <region|net|link> [--layers ..] [--px 40]` → PNG
This call draws straight from the scene items, with no KiCad call: every `Item` is a `route_geom.Shape` (a hull plus
a radius), drawn with PIL, which is already in the venv. The picture shows the board edge, the pads coloured by net
(the named net bright), the tracks and vias per layer, the keepouts hatched, and ratsnest lines for the named net's
open links. It also outlines the last failure's or `blockers`' items, numbered as in their JSON. A 1 mm tick grid with
labelled coordinates lets the AI read a waypoint off the picture. A net or link frames the box around its pads plus
2 mm. The call returns the file path. The picture helps the AI make a judgement. A fact never depends on it (§7).

### 4.9 `commit [--nets N,..] [--dry]`
(Trial 6 changed how a commit is judged: §13. It is the build's own verdict, KiCad's fill and DRC included, on the
build of the file it writes and on the build of the file as it is, compared field by field.)
(Trial 3 changed what `commit` writes and when: §10.1. It writes the AI's locks only — tool pieces, reserved via
spots, moves — and only a file whose build the session shows. The text below is the design trials 1 and 2 ran.)

This call writes the AI's accepted state into `layout.core.py` as the AI's locks:

- **Moves**: each overlay `Place()` line is replaced at its line number. A `Place()` that spans several lines is
  refused, with a fact naming those lines.
- **Copper**: every net the session touched (routed or ripped), as `Seg(...)` and `Via(...)` lines. Every number is
  explicit (layer, width, size, drill), with `locked=True` and `id="tool-<net>-<k>"`. They go in one block after a
  comment that names the journal entries they came from. It is the **whole net's** session copper, not only the AI's
  link. On the next build the generator routes every unlocked piece again in its own order, so locking only
  the new link would hand the rest of that net to a search the session never judged. `--nets` narrows the set.
- Before writing, the new core text loads through the build's own core refusals in-process: `load_core`, `stamp`,
  `layout_check.check_layout` (board minimums) and `layout_job._clearance_clashes`. KiCad's round trip of every line
  (`core_probe`) stays in the build. `--dry` prints the lines and the facts, and writes nothing.
- The session records the core sha it wrote, so its own write is not drift. The next step is always
  `pcbc build --upto route`. A build that finishes leaves a fresh stamped gen for `tool open`.

### 4.10 `spice` (the last behavioural check, after the build)
On the build's emitted board (`layout/<name>/routed/layout.kicad_pcb`, checked against its stamp), this call runs bench
B1 of `docs/spice-stage.md`. Each `Path(amps=)` net's as-built copper becomes a resistor network: a segment is
ρL/(w·t) at the stackup's copper thickness, and a via is its barrel. Sources and sinks sit at the stations, at the
declared amps (`{station: A}` draws included). The bench runs as `ngspice -b` with `.op` (since audit A2, 2026-10-24:
the ngspice of `$PCBC_NGSPICE`, else the one on PATH, through `pcbc.ngspice`, which every split the build judges uses). It judges every piece's solved current against the rating from the same function that
sized it (`current_width_mm` without its floor, `via_amps`). The verdict per path is ok, a fact per over-rated
piece, or "not checked: <why>". Nothing like this is in `src/pcbc` today (a grep for ngspice finds none). This call is
the trial's one wholly new check, and only bench B1 is built: the nets the trial touches (buck VIN, VBUS on c3_usb
and node) are all `Path(amps=)` nets.

## 5. Reused, changed, new

| | What |
|---|---|
| **Reused as it is** | `place_native.place`, `layout_job.load_core`, `layout_emit.stamp`, `language.load_layout`, `route_native.{final_scene, _core_piece, net_links, route_layers, _link, _runs_to_pieces, open_links, to_objects, write_problems, move_lines, _source_of, zone_rules_of}`, `route_cost.{Router, net_cost, link_nc}`, `route_scene.{build_scene, Scene.fork, clashes, audit, junction_rule}`, `route_pair.route_pair_link`, `route_verify.{verify_copper, core_link_items, path_junctions, pad_necks, path_lengths}`, `route_channel.channels`, `layout_emit.emit_board`, `netcheck.check_copper`, `layout_check.check_layout`, `build.{_inputs, stale_reason, _chain_gate, _pair_gate, ...}` |
| **Changed (no change in behaviour, existing route tests pin it)** | `route_native.route_nets`: `lay()` and `fail()` lifted out of the closure into `route_link()` / `link_failure()`, which the tool calls. `build._build_job`: the text gates become one `text_gates(text, doc, design, notes)`. `language.load_board`: gains `core_path=` for the overlay |
| **New** | `src/pcbc/tool.py`: session, stamp, journal, handles, `state` `route` `blockers` `rip` `move` `check` `kicad` `commit`. `src/pcbc/tool_show.py` (PIL). `src/pcbc/tool_spice.py` (bench B1). `cli.py`: the `tool` subparser. `tests/test_tool.py`: targeted tests on scratch copies (open/route/rip round trip; the refusals for width, layers and vias outside the physics; commit, then `load_core` accepts the lines, and they rebuild the same pieces) |

## 6. The trial

For each of buck, c3_usb and node (scratch copies; the build from §1 provides their gen), the AI runs:
`open`, then `state`, then per open link it chooses among `blockers` / `show` / `channels`, `route` with waypoints, `rip`
and `move`, then `check` until clean, then `kicad`, then `commit`, then `pcbc build --upto route`, then `spice`. The
AI's judgement is its own. The tool only answers.

Measured per board and recorded in `trial/<label>/`:

- links closed by the final build (KiCad `unconnected` and DRC errors), against the batch's 1 / 2 / 4 open;
- regressions: any link the batch closed that the final build leaves open, and any new DRC error;
- path gates (chains, pairs, junctions, necks, lengths) and the SPICE B1 verdicts on the touched nets;
- cost: tool calls, their total wall time from the journal, and the number of full builds (the claim is one build per
  commit, not one build per AI iteration);
- for the touched nets, length, vias and deg/mm against what the batch made of the same nets on boards where it routed them.

The hypothesis holds if all seven links close with 0 DRC errors, the path gates and B1 pass, nothing regresses,
and each board needs one build after its commit.

## 7. Open questions, stated as facts for the lead

- **Q1. The session reads `layout.gen.py` as obstacles.** §2 says no stage takes a fact out of gen to decide
  anything *for this build*. The session is not a build, its gen input is stamped, and what it writes is only
  `layout.core.py` lines, which the next build judges in full. The alternative, `--from core`, means routing every
  net in the session, which is the batch's cost (5-25 s here, hours on the waist board). The lead or the owner decides
  whether `--from gen` is allowed as the default.
- **Q2. Core copper has no link key in the build's router.** A core piece enters the build's scene with `link=""`
  (`_core_piece`), so on a net whose paths carry a field the junction rule treats it as off-path copper while the
  build routes that net's remaining links. The build's gates give it its links by topology (`core_link_items`).
  Committing the whole net (§4.9) leaves the build nothing on that net to route. The trial measures whether that is enough.
- **Q3. Gen changes after a commit.** The generator routes again every net the AI did not lock, around the new locks,
  so its copper can differ from what the session showed. The build is the judge, and the trial records every such
  difference.
- **Q4. Pad necks in core.** A session piece at a pad neck is narrower than its path, but not narrower than the board's
  `track_min` (`layout_check`'s refusal). The emitted-board neck rule (`pad_necks`) judges it as it judges the
  router's, and the trial confirms that on buck VIN's 2-via group exit.
- **Q5. Concurrency.** Another workflow is merging into dev while this one runs. §5's three in-place changes are kept to
  pure extractions, so they rebase cleanly.

## 8. As built (2026-10-17, `ba57142` + `eab3845`)

Logs: `verify/trial/tools/` (`latency.json`, `latency.py`, `logs/`, `lat/provenance.txt`: `pcbc.__file__` in this
worktree at `eab3845`). Boards: scratch copies of `examples/` (`rsync -a --exclude layout`), built with
`pcbc build --upto route` at `eab3845`; the open links are §1's (buck VIN 4, c3_usb VBUS 6, node VBUS 6 + USB_DP 4,
counted per pad block after `drop_unfinished` takes the whole net's generated copper).

### 8.1 The CLI the trial agents get

Every call: `pcbc tool <cmd> <board.py> [...]`, one JSON document on stdout, exit 1 with `{"ok": false, "facts": [...]}`
on a refusal. Handles: `g<line>` (gen), `c<line>` (core), `t<n>.<k>` / `t<n>` (tool call n), `pad:REF.PIN`, `edge`,
`keepout:NAME`. Links: `NET:A->B`, `NET` (every open link), `NET#k` (the k-th open link `state` lists now).

```
pcbc tool open     B [--from gen|core]
pcbc tool state    B [--net NET]
pcbc tool route    B LINK [--layers L,..] [--width W] [--vias-max N] [--waypoints "x,y[@L];..."]
                          [--avoid x0,y0,x1,y1[@L]]... [--budget N] [--pair] [--dry]
pcbc tool blockers B LINK [--layers L,..] [--width W] [--ignore-core] [--budget N]
pcbc tool channels B [--region x0,y0,x1,y1]
pcbc tool rip      B HANDLE|NET|NET:A->B ...
pcbc tool move     B REF (--by dx,dy | --at x,y | --rot R | --to REF.PIN [--toward ..] [--gap G])
pcbc tool check    B
pcbc tool kicad    B
pcbc tool show     B NET|LINK|x0,y0,x1,y1 [--layers L,..] [--px 40]
pcbc tool commit   B [--nets N,..] [--dry]
pcbc tool spice    B [--nets N,..] [--unstamped]
```

Trial 3 (§10) added `preview`, `lock`, `uncommit`, `reserve` and `route --reserve-via`, and `r<n>.<k>` handles:

```
pcbc tool preview  B                                  the build of the session's locks, shown (§10.1)
pcbc tool lock     B HANDLE|NET|NET:A->B ...          generated pieces become the AI's locks (§10.1)
pcbc tool uncommit B NET|c<a>[-c<b>]|<a>-<b> ...      committed lines back into the session (§10.2)
pcbc tool reserve  B x,y ... --net NET [--size D]     a future via's spot, kept clear (§10.3)
pcbc tool route    B LINK ... --reserve-via x,y       the same, held for this search and kept with its copper
```

Trial 4 (§11) added `omit` and `via`, and `o<n>.<k>` handles, and changed what `uncommit` and `commit` do:

```
pcbc tool omit     B g<line>|PATTERN:OWNER ...        an absence lock: a generated pattern item the build lays no more (§11.3)
pcbc tool via      B x,y --net NET [--from PAD] [--size D] [--drill d] [--dry]
                                                      one via (and a stub from a pad): a pattern item's new spot (§11.3)
pcbc tool uncommit B ...                              stages only: layout.core.py changes at the next commit (§11.4)
```

Trial 5 (§12) changed what a commit refuses on and what `omit` and `reserve` take:

```
pcbc tool commit   B [--dry]                          judged by difference against the build of layout.core.py as it is (§12.1)
pcbc tool omit     B g<line>|thermal:PAD ...          a thermal array's one via (g<line>) or the whole array (§12.3)
pcbc tool reserve  B x,y ... --net NET                refused over another net's pad, or past a fixed side (§12.2, §12.4)
```

Round 6 (§17) added `draw` and the build switches the router trial needs:

```
pcbc tool open     B [--from gen|core] [--router on|off] [--patterns on|off]
                                                      every build of the session (preview, commit) runs with these (§17.3)
pcbc tool draw     B NET --pts "x,y;x,y@B.Cu;..." [--pts ...] [--layer L] [--width W] [--link NET:A->B]
                         [--vias-max N] [--via-size D] [--via-drill d] [--dry]
                                                      the AI's polylines, snapped as a guide and judged as route's copper (§17.2)
pcbc build         B [--router on|off] [--patterns on|off]
                                                      off: no searched copper / no pattern copper; the stamp records it (§17.3)
```

Round 8 (§18) changed what `move` may change and what `commit`'s attribution costs, and gave `draw` the tee:

```
pcbc tool move     B REF (--by dx,dy | --at x,y | --rot R | --to REF.PIN [--toward ..] [--gap G])
                         [--accept REF[,REF...]] [--drop-edge]
                                                      the named part and what a Place(to=) hangs on it; any other part the
                                                      placement moves refuses unless --accept names it (fnmatch) (§18.2)
pcbc tool draw     B NET --pts ...                    a call from a tee station's pad (a lead) or to its trunk's far station
                                                      (the trunk) draws that link to one tee point (§18.3)
PCBC_TOOL_JOBS=N                                      attribution builds a commit runs at once (default min(4, CPUs - 1)) (§18.1)
```

### 8.2 Where the build differs from §3-§4

- **Gen freshness.** A build that leaves a net unrouted writes no route stamp (`build._unstamp`), which is the case on all
  three trial boards. `open --from gen` then accepts `layout.gen.py` only when its `Place` lines are this placement's,
  pose for pose, and it is newer than `board.py` and `layout.core.py` (said in `notes`). A stamped gen must pass
  `stale_reason`, whose trace includes pcbc's own code: after any pcbc edit a stamped board is rebuilt before `open`.
- **`@L` on a waypoint** is the layer the copper passes the point on. No via is placed at a waypoint; each leg is the
  router's own search and places its vias (or via group) itself. A waypoint can leave an out-and-back spur (reported as
  a `notes` line from `verify_copper`: "a turn sharper than 135 degrees").
- **Route's judge** is the batch's: every hard rule of `route_scene.clashes` against the real scene, and the link's
  junction rule. Since trial 2 it also runs the build's own emitted-board path gates on the link's net, the order
  check (`chain_order`, R-X4) and the junction rows (`path_junctions`), and refuses the facts the new copper adds
  (§9.3). `verify_copper`'s other rules (octilinear, turns, short legs, lanes) are the patterns' self-check, which
  the batch does not hold router copper to (a pad-entry stub is not octilinear); they are `notes`, not refusals.
- **`--pair`** lays a Pair's station link with its partner's (`route_pair_link`), and refuses while the partner's link
  is joined (rip it first). Without `--pair` a link of a pair net is a single-net link (`state` marks `pair_partner`).
- **`check` and fills.** The in-memory board has unfilled pours. The gates that read a fill (planes, thermal, guards,
  plane stitches, pour joints, and a chain on a poured net) are listed under `needs_fill`, not as facts; `kicad` runs
  every text gate on KiCad's filled board.
- **`move` in gen mode** redraws the outline, fiducial keepouts, silk marks and plane pours from the new placement (the
  gen's were the old placement's; the build fits the routed outline again).
- **`commit`** validates in-process with `load_core`, `stamp`, `check_layout` and `_clearance_clashes`; the KiCad round
  trip (`core_probe`) stays in the build.
- **`spice`** (bench B1) runs only on a stamped board unless `--unstamped` (said in the result). It is limited, and says
  so in every row: a net with a pour is `not checked`; the plane credit is the design's per layer
  (`_reference_for` over `ConstraintSet.planes`), not read off the board; a multi-pad station's pads are one node
  off the board (trial 2, §9.5: the part or its mate joins them, each pad's share solved and reported); the off-path
  "carries none" rule is not judged (a core line has no role group).
- **`--from core`** has no pattern copper (fanout, tap, hop, stitch): the tool lays router links only.

### 8.3 Measured facts

- **The extractions change nothing**: buck and node rebuilt at the extraction write a byte-identical `layout.gen.py`
  (`logs/buildx-*`); 54 targeted tests (`test_build_blinky`, `test_open_net_report`, `test_path_gates`,
  `test_junctions`, `test_via_groups`, `test_cli`, `test_route_cost`) pass with KiCad (`logs/pytest-regress.txt`).
- **An unchanged session is the build's board**: blinky's session board written by `kicad` equals the build's
  `routed/layout.kicad_pcb` line for line, uuids aside, and KiCad verifies it.
- **`check` agrees with KiCad**: a seeded GND piece next to three LED items gives three in-process clearance facts
  (0.14, 0.1297, 0.0875 mm of 0.2) and KiCad's three clearance errors at the same numbers on the same handles
  (`tests/test_tool.py`).
- **Commit, then build** (buck, EN ripped and re-laid through a waypoint): the build's EN copper is exactly the
  committed lines, gen holds no EN copper, unrouted stays `[VIN]`, 0 DRC errors.
- **Q3, measured: a pattern can add copper beside a commit.** blinky, LED committed with a detour: the build's `hop`
  pattern still lays the direct `D1.2 -> R1.2` segment (`layout.gen.py:27`, group `pcbc:hop:D1.2`) beside the locked
  lines, and the build verifies the loop. The claim "a commit's net builds as committed" holds where no pattern acts on a
  pad pair the locks already join; where one does, the build adds copper.
- **Search budget**: the tool's default 50,000 expansions stops buck VIN#1 in 2.8-3.1 s; at the batch's 200,000 it fails
  in 6.4-11.5 s (load-dependent). The failed searches on c3_usb and node cost 0.6-1.7 s whatever the budget.

### 8.4 Latency (`latency.py`, every call a fresh CLI process; machine load average 4.7-6.1 from another workflow)

`wall` is outside the process (Python start and imports are about 0.27-0.35 s of it); `call` is the tool's own.

| call | blinky | buck | c3_usb | node |
|---|---|---|---|---|
| open (placement) | 0.73 / 0.42 | 3.43 / 3.16 | 4.70 / 4.42 | 9.29 / 8.94 |
| state | 0.37 / 0.09 | 0.41 / 0.12 | 0.56 / 0.28 | 0.77 / 0.45 |
| route, a failing link | - | 3.42 / 3.13 (VIN#1, budget hit) | 0.99 / 0.72 | 1.12 / 0.75 |
| route, a net re-laid | 0.40 / 0.13 | 0.57 / 0.24 | 0.65 / 0.38 | 0.92 / 0.57 |
| blockers | 0.37 / 0.10 | 1.08 / 0.79 | 0.86 / 0.59 | 1.56 / 1.18 |
| show | 0.42 / 0.15 | 0.47 / 0.16 | 0.42 / 0.15 | 0.61 / 0.22 |
| channels | 0.37 / 0.10 | 0.47 / 0.15 | 0.46 / 0.19 | 0.66 / 0.30 |
| rip | 0.37 / 0.09 | 0.46 / 0.13 | 0.55 / 0.28 | 0.83 / 0.47 |
| check | 0.45 / 0.17 | 0.78 / 0.45 | 0.83 / 0.56 | 1.24 / 0.87 |
| kicad | 2.55 / 2.28 | 3.15 / 2.81 | 3.04 / 2.78 | 4.32 / 3.95 |
| commit --dry | 0.38 / 0.10 | 0.46 / 0.13 | 0.40 / 0.13 | 0.57 / 0.20 |
| move (placement) | 0.43 / 0.15 | 3.67 / 3.34 | 5.14 / 4.86 | 8.78 / 8.42 |
| spice | 0.58 / 0.31 | 0.47 / 0.14 | 0.49 / 0.17 | 0.59 / 0.23 |

(wall / call, seconds.) Against the batch: one `pcbc build --upto route` was 7.5 s (blinky), 20.3 s (buck), 18.9 s
(c3_usb) and 48.5 s (node) wall on these copies (`logs/build0-*.out`).

## 9. Trial 2: the five defects trial 1 found, fixed (2026-10-17)

Trial 1 (`verify/trial/`, the checker's verdict in the workflow journal): AI + tools closed 18 of 20 open links,
KiCad's unconnected count went from 20 to 2, with 0 DRC errors, and the widths were exact. It also found five
defects. Logs for this section are under `verify/trial2/` (`baseline/`, `repro-buck/`, `fix3-buck/`, `fix4-buck/`,
`fix5-spice/`, `rebuild/`, `vbus/`, `tests/`, `mutation/`). The boards are scratch copies, and `pcbc.__file__` is in
this worktree (`baseline/provenance.txt`, `rebuild/provenance.txt`).

**Nothing the batch generated moved.** buck, c3_usb and node were built before the fixes (`baseline/`) and again
after them (`rebuild/base-*`). All three write a byte-identical `layout.gen.py`, with the same open links and the
same DRC counts (`rebuild/compare-base.txt`).

### 9.1 A path is measured on all its copper, core and generated

`route_verify.path_lengths` summed only copper that a `pcbc:` role group owns. A committed link is core copper, so
buck's 5V feedback (29.5 mm against its 15 mm `feedback` budget) passed the build once committed. Two gates now
read `gate_roles`, the same source the junction, neck and fab path gates already read: `path_lengths`, and the
offline E22 count `copper.vias_on_no_via_nets`. `gate_roles` gives each generated piece the link of its role group,
and each core piece the links it lies on between their stations (`core_link_items`). A piece that two links of one
path share is counted once. **Measured:** the trial-1 buck rebuild now fails the build with "a path is longer than
its length_mm: 5V path C_OUT1.1 -> R_FB_TOP.1 (Path line 50): 29.489 mm of routed copper between its stations, over
its length_mm=15" (`rebuild/compare-ai.txt`). Before the fix it built `ok`. The batch baseline still reports its
own 28.7 mm.

Not changed, and the reason for each:
- `via_parallelism` is a census, never fatal, and pinned per board.
- `pour_joints` counts `pcbc:tap` vias per pad. A core via in a station pad does not count as a joint there, so
  that gate errs toward refusing a good board, never toward passing a bad one.

### 9.2 One via budget for route, check and build (`src/pcbc/via_budget.py`)

The tool counted the session's vias of the net (`_vias_used`). The batch counted the vias it laid in one run.
Neither counted committed core vias, so node shipped 4 USB_DN vias against a budget of 2, and only KiCad's warning
said so. Now one definition holds everywhere:

- A Path that writes `vias_max=` bounds the vias its links carry. A generated via carries its role's link. A core
  via carries the links it lies on between their stations (`route_verify.link_carriers`, one function shared with
  `core_link_items`).
- Otherwise the net's budget applies: the Pair's `vias_max=`, or its kind's preset. It bounds every other via of
  the net, laid by anyone. That is what KiCad's per-net `via_count` rule counts.
- `PathSpec` now records `vias_max`. `route_native.route_nets` (each link, and the core-via joins) and `pcbc tool
  route` / `blockers` give each search `via_budget.left(...)`, which is what the budget has left on the scene they
  search.
- The build's text gates add "a via budget is exceeded", which is fatal. `pcbc tool check` runs the same gate.
- A failed `route` whose budget is spent says so, naming the vias already counted and where they are.

**Measured:** the trial-1 node rebuild now routes the generator's `U3.4 -> U1.26` with 0 vias, since the two
committed J1.A7 -> U3.4 vias spend the budget. KiCad's `too_many_vias` warning is gone; `track_angle` warnings went
from 16 to 22 on that longer F.Cu route (`rebuild/compare-ai.txt`).

### 9.3 `route` refuses what `check` would flag at a station

The router's junction rule (§3.2) treats contact as inside a pad within the pad grown by the **net's clearance**
(0.2 mm on buck VIN). The build's order check, R-X4 (`chain_order`), grows the pad by the **process floor**
(`clearance_min`, 0.127 mm). buck's feed and its C_IN2.1 -> C_IN1.1 link met between those two lines, 0.13-0.2 mm
outside C_IN2.1's pad. `route` laid that copper, and `check` then failed it. Both numbers are kept, since each is
in its own design doc; choosing one is the lead's call. What changed:

- `route` now runs the build's own gates on the session board, with the candidate and without it (`tool.path_gate_facts`):
  `chain_order` and `path_junctions` on the link's net.
- It refuses only the facts the candidate adds, in the exact words `check` uses.
- `chain_order(partial=True)` judges every intermediate stop whose two links are both laid, so a feed past a stop
  is found when it is laid, not when the path's last link is. The build calls `chain_order` without `partial`, and
  its verdicts are unchanged.

**Measured** (`fix3-buck/`): trial 1's sequence now refuses `VIN:C_IN2.1->C_IN1.1` with the R-X4 fact, at 0.9 s for
three links. The gates cost two in-memory emits per link: a one-link `route` on node takes 0.9 s at load 8-9
(`latency/`), against 0.57-0.92 s in §8.4.

The USB_DN stub in trial 1 joined 0.15 mm outside J1.A7's pad. That is not a defect of this kind. `Path("USB_DN",
...)` writes neither `amps=` nor a kind, so §3.2's junction rules do not apply to it, and J1.A7 is an end station,
so R-X4 does not judge it. `route`, `check` and the build agree that it is legal. Extending the junction rule to
such a path is a rule change, left to the owner.

### 9.4 A failed search says where the copper would go, and a shared pad no longer costs double

- **The corridor fact.** Every failed `route` row now carries `corridor`. It is the link laid on pads, edge,
  keepouts and core copper alone (`tool.ideal_link`, which `blockers` also uses), given as its vertices, length and
  vias. After it comes every session item that holds that copper, with the gap it has and the gap it needs, for
  example: "on the session board it is held by g35 [EN] via at (16.834,8.638): overlaps it by 0.2255 mm, 0.2 mm
  copper clearance needed; ...". It is a fact, not a proposal. It also comes as `corridor_through` and
  `corridor_held_by`, it costs 0.5 s, and `show` draws it. When even that ideal does not route, the fact says which
  obstacle it is. "The obstacle is the core copper" when the ideal routes without the core. "The obstacle is
  placement" only when it does not route without the core either. Before this, a core wall was blamed on placement.
- **The cost of a pad that other copper of the net already reaches.** `JunctionRule.clashes` clipped every candidate
  leg against the allowed pads before it asked whether anything foreign was near. A clip is a 64-step bisection per
  pad. It now queries for foreign items near the whole piece first and clips only when there is one, which gives
  the same answer. It also caches each foreign item's clipped parts, keyed by value.
  - **Measured** (`repro-buck/09`, `12`): buck `VIN:J_IN.1->C_IN2.1` with the rest of VIN at C_IN2.1 gives the same
    copper and the same 109,596 expansions, in 8.8 s before and 3.65 s after. The same link on a free pad takes
    3.8 s.
  - The 200,000-budget failure trial 1 burned 16-20 s on now takes 7.9 s at load 3.5 (`fix4-buck/08`). The tool's
    default budget of 50,000 fails it in 3.7 s.
  - **Not reproduced:** "a link cannot reach a pad centre other copper of its net touches". With the other VIN links
    at C_IN2.1, the feed routes (`repro-buck/09`). Trial 1's failures #16-#20 were held by the 5V feedback and U1.3,
    as their facts said.

### 9.5 The smaller ones

- **The journal survives `open`.** It is appended, never emptied. Each line names its session (`opened` in
  `session.json`).
- **`show` colours copper by net.** Each net gets one colour, listed in a legend and in the result's `nets`. F.Cu is
  filled and the other layers are outlined. Every part's reference is drawn at its pose, and the result lists them
  in `refs`.
- **Copper laid over itself is merged.** After each `route`, the batch's `merge_overlaps` runs on the net's session
  pieces, with the core as fixed containers, the free core ends held, and the junction scope (`_foreign_pair`). The
  row reports what it dropped or trimmed. This is c3_usb's duplicate locked VBUS pair between U2.1 and C_VBUS_HF.1.
- **SPICE B1.**
  - It printed `print all`, and ngspice names a lone node's vector `all`, so node's 1 A LOAD path read 0 A and
    0 mV. It now prints `v(node)` per node and refuses a deck whose output lacks one. LOAD now reads 3.87 mV at 1 A.
  - A multi-pad station is one node off the board, tied to each pad by 1 µΩ, and each pad's share is reported. On
    the trial-1 rebuilds, c3_usb VBUS, which before was "no copper joins J1.VBUS to U2.VIN", now passes at 15.45 mV
    with J1.B4A9 carrying 0.5 A and J1.A4B9 0 A (`fix5-spice/`).
  - That model is an assumption about the mate, and every row it touches says so.
- **`channels --region`** filtered escapes by a gate label as if it were a point, and crashed. It now filters by the
  pad's position.

### 9.6 The VBUS jumper (owner's decision)

`verify/trial2/vbus-jumper.md` states what each J1 VBUS pad carries, what the jumper would carry under each
assumption about the mate, and what the compiled join assumes: the full station current, with rule 2 applying.
It also gives the router's own measurement that each pad has one 0.4 mm exit. Nothing in the rule was changed.

### 9.7 Facts for the lead, not fixed here

- **Two numbers for "inside a pad".** They are the junction region (the net's clearance) and R-X4 (the process
  floor) (§9.3). The router's search uses the first, so it can still propose copper that the second refuses. The
  tool now refuses it, but the batch is judged only at build.
- **`path_junctions` treats every link of an `amps=` path as the path's own.** It therefore does not report two
  links of one path that meet outside their stations, though §3.2 rule 2 names that case. The router's rule
  (`junction_rule`) does treat them as foreign. In 9.3's case, R-X4 caught it.
- **A failed escape can name the wrong holders.** `route_native._escape_blockers` can name only the side pads when the
  cell that holds the escape is foreign same-net copper. node's jumper: "No free cell next to J1.A4B9: held by
  J1.A1B12 [GND] ...; J1.B8 ...", while the core VBUS run holds the north exit (`vbus/vonly-*`). `blockers` gives
  the true cause.

## 10. Trial 3: the four gaps trial 2 found, fixed (2026-10-17)

Trial 2's reports (`verify/trial2/{buck,c3_usb,node}/`) found four gaps. Logs for this section are under
`verify/trial3/` (`batch/`, `gap4/`, `proof/`, `mutation/`, `tests/`). The boards are scratch copies of `examples/`
(`rsync -a --exclude layout`), and `pcbc.__file__` is in this worktree (`batch/provenance.txt`, `proof/provenance.txt`).

### 10.1 The session shows the build, and a commit writes only a build the session showed (gap 1)

**What trial 2 found.** c3_usb's session ripped a generated GND tap (`g88`, `g173`) to make room for VBUS and
committed VBUS. The build then laid the tap again further east and moved a USB_DP leg from x=23.414 to x=23.922
around it (pair uncoupled, skew +0.42 mm). The session never showed either: it showed the last build's gen with the
AI's edits, and the build routes every unlocked net again around the new locks (§7 Q3).

**What the session board is now.** It is the board the build of the session's locks makes:

- **The candidate.** `layout.core.py` (with the overlay's moves) plus every lock written as `commit` writes it,
  appended as one block (`tool.candidate_text`). A lock is a tool piece (`t<n>.<k>`: laid by `route`, or taken by
  `lock`) or a reserved via spot (`r<n>.<k>`, §10.3). Generated pieces are not locks.
- **The generated copper** (`g<line>`) is the build of exactly that candidate: its gen file's tracks and vias, each
  piece emitted as the gen object the build wrote, with the gen's pours, rule areas, drawings and role groups, in
  the gen file's order. After `open` (from gen) it is the last build's, which is the build of `layout.core.py` as it
  is (its stamp, or its poses and age, §8.2). After `preview` it is the preview's.
- `check`, `kicad`, `show` and `route`'s own path gates all read that board (`tool.session_text`). A lock is carried
  as its core line, without a role group, so every gate judges it by where it lies, as the build does (§10.4).

**`pcbc tool preview B`** runs the build's own route stage in process (`tool.build_of`). It writes the candidate to
`tool/preview/core/layout.core.py`, loads `board.py` with it, places it with `place_native.place` (the build places
from the core it reads: a derived outline's routing box holds the core copper, `pcb_place.py:898`), then runs
`layout_job.layout_job`, the build's route stage, unchanged. That covers the core probe and checks, patterns,
fanout, taps, the router, stitching, relax, prune, merge, the adoption passes and the outline fit. It writes
`tool/preview/layout.gen.py` and `tool/preview/layout.kicad_pcb`, and nothing a build reads. The session then
adopts that build (`tool.adopt`): every generated piece is replaced by the preview gen's, and the placement, pours,
drawings and role groups are the preview's. The locks stay. The result lists, by net, what the build lays that the
session did not show and what it does not lay that it showed (a removed piece is named `was g<line>`, a line of the
gen file it came from), plus the unrouted nets and their moves.

**Current or stale.** The session records what its generated copper is the build of: a fingerprint of the
candidate text and the generated handles (`tool.fingerprint`). Any `route`, `rip`, `lock`, `move`, `reserve` or
`uncommit` that changes either makes it stale. `state` and `check` say so. `check`'s verdict is not `clean` while it
is stale, because it would be judging a board the build will not make. `open --from core` starts stale (nothing
generated is shown).

**`commit`** writes only a candidate whose build the session shows. When the preview is not current, `commit` runs
it first. If the build lays anything the session did not show, or drops anything it showed, nothing is written: the
result lists each difference as a fact, the session shows the build from then on, and the same commit again
writes it. `--dry` runs no build: it prints the lines and the in-process refusals, judged on the session's
placement, and says whether the preview is current. The in-process refusals of §8.2 (`load_core`, `stamp`,
`check_layout`, `_clearance_clashes`) now run on the preview's placement, after the build.

**What changed in behaviour, stated.** `commit` used to write "every session piece of every touched net", generated
pieces included (§4.9). It now writes the locks only. A generated piece stays generated, and the build lays it as
the preview showed. Ripping generated copper no longer marks its net for commit. To keep a generated piece where it
is, `lock` it. `merge_net` (§9.5) merges the tool pieces only, and the build merges the rest.

**`pcbc tool lock B HANDLE|NET|NET:A->B ...`** takes generated pieces as the AI's: each becomes `t<n>.<k>` of the
lock call (the result maps old handle to new). Ripping it undoes the lock, and the next preview shows what the
build lays there instead. A lock that equals the copper the build generates anyway is adopted by the build (§3 of
`layout_job`) and builds the same board.

### 10.2 `uncommit`, and what `commit --nets` means (gap 2)

**What trial 2 found.** buck's attempt 1 committed a feedback stub the build then refused (§10.4). The tool could not
rip a `c` line, and hand edits of `layout.core.py` were barred, so the only way out was a fresh copy and a replay.

(Trial 4 changed this: `uncommit` no longer writes the file. It stages the lines, and the next commit removes them, §11.4.)

**`pcbc tool uncommit B NET | c<a>[-c<b>] | <a>-<b> ...`** takes committed lines back out of `layout.core.py` into
the session. `NET` means every one-line `Seg`/`Via` line on that net. A range means each of its lines, with comment
and blank lines passed over. Each line comes back as a tool piece of the call (`t<n>.<k>`), or as a reserved spot
(`r<n>.<k>`) for a reserved-via rule area. The session can then rip it, re-lay it or commit it again. A commit
header left with no lines goes too, with the blank line before it. The overlay drops the same lines and the moves
are renumbered. A `Place`, a multi-line call, an `Arc` or any other line is refused, with its line. Like every call,
it is journaled (`journal.jsonl`: the lines removed, the handles given). The file it writes is recorded as the
session's own write, so it is not drift.

**`commit --nets N,..` is now a statement, not a filter.** A commit writes every lock the session holds. That is what
makes its build the board the session shows: a lock left out would be routed over by the build, and the session
would still show it. `--nets` names the nets the locks are on. A lock outside them is a fact naming its handles
("rip it, or uncommit after the commit"), and a named net with no lock is a fact too. To commit a subset, rip what is
not wanted (or `uncommit` after the commit) and preview again.

### 10.3 A reserved via spot (gap 3)

`pcbc tool route B LINK ... --reserve-via x,y` (repeatable) and `pcbc tool reserve B x,y ... --net NET [--size D]`
reserve the spot of a future via of the net. The reserved area is the octagon that holds the via (the net's via, or
`--size`, never smaller) grown by the net's clearance, rounded outward (`tool.reserve_pts`). Copper outside it is at
least the clearance from the via. It enters the session's scene as a keepout on every copper layer (the scene's
keepout rule: copper may not overlap it), so the search that reserves it and every later one keep out.

- A reservation over copper already down is refused, naming the copper.
- `--reserve-via` keeps the spot only if the route succeeds and is not `--dry`.
- `rip r<n>.<k>` releases it.
- `commit` writes it as a core rule area: `Pour(None, layers=(...), points=(...), keepout={tracks, vias:
  not_allowed; pads, copperpour, footprints: allowed}, name='tool-reserve-<NET>', id=...)`. The build's router
  keeps out of a core rule area that forbids tracks (`route_native._core_keepouts`), and so do its patterns.
  (Trial 4 found two places this was not so: the derived-outline placer read the area as a placement keepout, and
  relax pulled runs through it. Both are fixed, §11.1 and §11.2.)
- `uncommit` gives it back as a reservation.

The area holds every net off, the reserving net's own copper too. When the via is laid, the reservation is ripped
(or uncommitted) first.

### 10.4 Check and build disagreed on buck's committed feedback (gap 4)

**The disagreement, reproduced** (`gap4/repro-build.*`). The scratch buck with trial 2 attempt 1's
`layout.core.py` failed the build with exactly one fact: "5V: Path line 50's copper overlaps core copper of 5V on
F.Cu by 0.2 mm, outside its first station C_OUT1.1's pad: its core track (19.75,13.7)-(19.75,7.85) 0.2 mm meets the
core track (19.75,7.85)-(19.56,7.66) 0.2 mm". `check` had passed the same copper. There were two causes, and each
is fixed:

1. **`check` judged a lock by its session role group, and the build judges it by where it lies.** The session board
   carried each tool piece in a `pcbc:route:<link>` group, so the path gates read the link the router laid it for.
   After the commit the piece is a core line with no group, and `core_link_items` gives it the links it lies on
   between their stations. The session board now carries every lock as the core line `commit` writes (§10.1), so
   `check` and `route`'s path gates judge it as the build will. Pinned: a spur off the feedback that its role group
   calls the link's own gives `check` the build's junction fact, and the same piece written into `layout.core.py`
   gives a core-only session the same facts (`test_check_and_build_judge_a_lock_alike`).
2. **`link_carriers` made a pad entry a spur.** Two pieces that meet inside a pad they both touch are cut apart
   there (so a station's centre is a cut, §9.1). The router's last leg into R_FB_TOP.1's centre, after a bend
   inside the pad, was left on no simple path. It became the net's own copper, "meeting" the link outside the
   station. The same copper in its role group passed. Now a piece whose centreline lies inside a station pad
   carries the links that have that pad at a station and run through copper touching it, as the router's copper
   does (`route_verify.link_carriers`). On the reproduced board, `core_link_items` gives all three feedback lines
   `C_OUT1.1~R_FB_TOP.1` (the stub was `5V`), and `path_junctions` is empty. Trial 2 attempt 1's core now builds
   `ok`, and `check` on it says the same before the build (`test_the_build_of_trial2s_committed_feedback_passes`).
   This touches only copper outside role groups (core lines), so no batch build moves (§10.6).

### 10.5 Measured: the session board is the rebuilt board (`proof/`)

Each board was a scratch copy built by the batch (`batch/build-*.json`) and driven by `drive.py` (one fresh
`pcbc tool` process per call; the call files are `proof/*.calls`, and each result is `proof/<board>/NNN-<cmd>.json`).
c3_usb replayed trial 2's VBUS session (rip the GND tap `g88 g173`, then lay the five VBUS links). buck replayed
trial 2 attempt 2's rips and moves, with attempt 1's routes, including the unwaypointed feedback that attempt 1
could not build. node replayed trial 2's whole journal (65 calls). Then each ran `commit`, `commit` again, and
`pcbc build --upto route`. `proof.py` then compared the session with the build:

| | c3_usb | buck | node |
|---|---|---|---|
| first `commit` | refused: the build lays the GND tap east, `(21.2,20.65)-(23.327,20.65)` and its via, and moves USB_DP's leg from x=23.414 to x=23.922 | refused: the build re-routes EN and SW and adds a GND tap at C_OUT1.2 | refused: the build re-routes DRV, SCL, SDA and USB_DN |
| its preview: place / route stage | 7.96 / 15.41 s | 1.95 / 13.89 s | 9.61 / 38.00 s |
| second `commit` | wrote (0.94 s) | wrote (0.75 s) | wrote (0.65 s) |
| the build | VBUS jumper open (the owner's rule, §9.6), 0 DRC errors | `ok`, verified | VBUS jumper open (§9.6), 0 DRC errors |
| `routed/layout.gen.py` = `tool/preview/layout.gen.py` | byte for byte (68,786 B) | byte for byte (17,299 B) | byte for byte (84,681 B) |
| `layout.core.py` = the core the preview built | byte for byte | byte for byte | byte for byte |
| session board (`session_text`) = preview's board | byte for byte | byte for byte | byte for byte |
| `(segment)` / `(via)` nodes, session vs built board as KiCad saved it | 159 / 61, identical | 51 / 10, identical | 161 / 89, identical |
| `(zone)` nodes (fill and line breaks aside) | 5, identical | 4, identical | 6, identical |
| copper objects (every field and uuid) | 220, identical | 61, identical | 250, identical |

Trial 2's sessions would have committed at the first `commit` with none of this shown. Each first refusal names the
copper, the gen line and the coordinates. Every refusal is a fact, never a proposal (§7b).

### 10.6 Nothing the batch generated moved (`batch/`)

buck, c3_usb and node built by the batch with this code write a `layout.gen.py` byte-identical to trial 2's batch
gens (`verify/trial2/{buck/batch_layout,c3_usb/batch-layout}`). For node it is byte-identical to a build with the
source of `b74f213` (`git archive`, `batch/b74-*`). Recorded in `batch/compare-trial2.txt`. The `link_carriers`
change reads only copper no role group owns, and none of the batch boards has core copper on a path net.

### 10.7 Tests and mutations (`tests/`, `mutation/`)

`tests/test_tool.py`: 28 tests pass with KiCad (`tests/pytest-tool.txt`). The path-gate files `test_junctions`,
`test_path_gates`, `test_refutation_r2`, `test_paths_compile` (167) and `test_d14_decisions` (56) pass too. The
older tool tests were changed where the protocol changed: a commit is preceded by a preview, the first commit of a
stale session refuses, and `check` is not clean until the build is shown. Every fix is pinned by a test that fails
under its mutation (`mutate.py`, `mutation/mutations.json`; all 11 are caught):

| mutation | caught by |
|---|---|
| M1 commit writes without the session showing its build | `test_move_rewrites_the_overlay_and_commit_writes_it`, `test_commit_writes_only_a_build_the_session_shows` |
| M2 preview keeps the old generated copper | `test_preview_shows_what_the_build_lays_and_a_lock_takes_it`, `test_route_with_a_waypoint` |
| M3 preview routes on the session's placement | `test_preview_places_the_candidate_as_the_build_does` |
| M4 `lock` leaves the piece generated | `test_preview_shows_what_the_build_lays_and_a_lock_takes_it` |
| M5 `uncommit` gives the session nothing back | `test_uncommit_takes_lines_back_into_the_session` |
| M6 `uncommit` leaves an emptied commit header | `test_uncommit_takes_lines_back_into_the_session` |
| M7 a reservation is not in the search's scene | `test_a_reserved_via_spot_is_held_and_committed` |
| M8 `commit` drops the reservations | `test_a_reserved_via_spot_is_held_and_committed` |
| M9 `commit --nets` silently leaves out a lock | `test_commit_nets_refuses_a_lock_it_leaves_out` |
| M10 a pad-entry stub stays a spur on no link | `test_a_stub_inside_its_station_pad_carries_its_link`, `test_check_and_build_judge_a_lock_alike`, `test_the_build_of_trial2s_committed_feedback_passes` |
| M11 the session board carries a lock in its role group | `test_check_and_build_judge_a_lock_alike` |

### 10.8 Facts for the lead, not changed here

- **A preview costs one route stage plus one placement**: 15-48 s here, against the build's 30-73 s
  (`proof/*/calls.log`). A commit now costs that whenever the session is stale. On the waist board, where a route
  stage is hours, `open --from core` and its first commit cost the batch's time. The guarantee needs it: the build
  routes every unlocked net again around the new locks, and nothing short of its own route stage says where.
- **The multi-pad station rule is unchanged.** The USB-C VBUS jumper, `J1.A4B9 -> J1.B4A9`, stays open on c3_usb and
  node, as in trial 2 (§9.6, the owner's decision).
- **A reserved spot holds off the reserving net's own copper too** (a KiCad rule area cannot be net-scoped). It
  carries the net only in its name. The via that fills it is laid after the reservation is ripped.
- **Committed lines carry ids `tool-<net>-<handle>`** (`tool-5V-t17.1`), not `tool-<net>-<k>`. A line's id, and so
  its uuid, does not change when another lock is ripped. A second session can collide with ids from an earlier
  one; a collision gets a `-2` suffix.

## 11. Trial 4: the four defects the round-3 checker found, fixed (2026-10-18)

The round-3 checker (`verify/trial3/indep/`, its verdict in the workflow journal) confirmed §10.5 and found four defects,
two of them major. Logs for this section are under `verify/trial4/` (`repro-buck/`, `batch/`, `proof/`, `tests/`,
`mutation/`). The boards are scratch copies of `examples/` (`rsync -a --exclude layout`), and `pcbc.__file__` is in this
worktree (`provenance.txt`). Every result below is a fresh `pcbc tool` process per call (`drive.py`), one JSON per call.

### 11.1 A reserved spot moves no part, and a re-placement is shown before a commit (defect 1, major)

**What the checker found.** `commit` writes a reserved spot as a core rule area, and the derived-outline placer
(`pcb_place._resolve_derived`) read every core rule area as a placement keepout: it put the area in I, docked edge
groups outside it and let its face fix a side. On c3_usb 11 parts moved and the outline grew from 28.21 to 32.73 mm.
On buck, J_IN, R_EN, R_FB_* and C_BOOT moved, and the AI's VIN locks were left off their pads. Reproduced at
`18ded52` (`repro-buck/001-004`: `reserve 25,15 --net GND`, then `preview`).

**What changed.**
- **KiCad's flags decide** (board-outline.md A.5, which already said placement does not read a core rule area).
  Only a rule area that keeps footprints out (`footprints: not_allowed`) is a placement keepout. A reserved spot
  allows footprints, so it moves no part. Every core rule area still counts toward the fit (the outline holds it).
  One past a fixed side is still the B.5-5 fact (`fixed_side_breach`) at the route stage, never left outside
  Edge.Cuts with no word. The refute:outline tests now use a rule area that keeps footprints out, and pin the same
  numbers as before.
- **The session shows any re-placement.** `preview` (and the preview a `commit` runs) compares the build's placement
  with the session's: every part pose, fiducials included, and the derived routing box. A difference is a change,
  in the words "J_IN: the build places it at (x,y) rot r on F.Cu, the session showed (x0,y0) rot r0 on F.Cu" or
  "the board: the build's routing box is (...), the session showed (...)". `commit` writes nothing while there is one,
  as it does for copper (§10.1). A lock can still move the board: core copper sets a derived outline's routing box.
  That move is now shown, not found at build.

### 11.2 The build keeps out of a reserved spot, and commit refuses on check's facts (defect 2, major)

**What the checker found.** On buck the build laid the 5V run `C_OUT1.1 -> J_OUT.1` through the committed spot.
KiCad reported `items_not_allowed` on gen line 56, `(17.1661,22.036)-(27.39,11.8121)`, 0.174 mm inside the octagon.
`check` had reported the clash, and `commit` wrote anyway.

**The cause, measured.** The router kept out of the spot (`_core_keepouts` is in its scene). Relax did not:
`route_relax.relax_pieces` builds its own scene, and that scene held no core rule areas. On the checker's placement
the router's last pass laid no 5V copper in the spot, and relax then pulled the run taut through it. This was found
by instrumenting each stage of the route stage (the router, relax in and out, every pattern stage) on a buck whose
spot keeps footprints out, which is the checker's placement.

**What changed.**
- `relax_pieces` takes `walls=` (the core copper). Its scene gets the same core rule areas as the router's
  (`_core_keepouts`). `route_stage` passes them. Nothing else changes: no batch board has a core rule area (§11.5).
- (Trial 5 replaced the split below: a commit is judged by difference against the build of the file as it is, on
  every net and on open links too, §12.1.)
- **`commit` refuses while `check` has a fact** on the board the commit's build makes. It runs `check` on the preview,
  and splits the facts like this:
  - **Refused:** every clearance fact (KiCad's DRC fails each one); every gate fact that names a net one of the
    commit's locks is on (a tool piece, a reserved spot, an absence lock); and every gate fact that names no net of
    the board.
  - **Reported, not refused, as `facts_not_this_commits`:** a gate fact that names only nets no lock is on. Two
    examples are buck's batch feedback (5V, 28.7 mm against 15 mm) and c3_usb's USB_DN/USB_DP coupling. The batch
    build of each board fails on these with no lock anywhere. Refusing them would refuse every commit on those
    boards. This is a decision, stated here for the lead: refusing every fact is a one-line change in
    `tool.commit_facts`.
  - **Not judged:** the open links (`open:`). A commit may hold part of the work, and the USB-C VBUS jumper stays
    open under the owner's rule (§9.6).
- **`commit --dry` says ok only when the real commit would write.** That means the preview is current, `commit_facts`
  refuses nothing, and the in-process core refusals pass. With a stale preview it cannot know, so it is not ok, and
  its fact says so.

The multi-pad station rule (the USB-C VBUS jumper) is unchanged: the owner is deciding it.

### 11.3 A generated pattern item can be removed or moved for good (defect 3)

**What the checker found.** Ripping a generated tap lasted only until the next preview, which laid it again (c3_usb
g88/g173, buck g40/g75). Nothing in the tools removed generated copper for good.

**What changed.** There are two locks, both in `layout.core.py` and both honoured by the build:
- **Absence: `Omit(pattern, owner)`.** This is a new `layout.core.py` construct (`language.Omit`, `model.OmitSpec`).
  The build writes no copper of `pattern` (tap, hop, stitch or chain) whose role is `owner`, which is the `<owner>` of
  the `pcbc:<pattern>:<owner>` group gen writes (a tap's owner is its pad). The pattern stage drops such a result
  before it enters the scene (`patterns.pattern_copper`), records it (`RouteOut.omitted`, the step's `omitted`), and
  notes an Omit that kept nothing out. Whatever the omitted copper would have joined is judged as any open link is.
  `Omit` is refused in `board.py` (naming `layout.core.py`) and in `layout.gen.py`, and so is an unknown pattern or
  the same lock twice.
  - `pcbc tool omit B g<line>|PATTERN:OWNER` holds the lock as `o<n>.<k>` and drops every generated piece of that
    role from the session at once.
  - `commit` writes `Omit('tap', 'C_IN1.2')`, `rip o<n>.<k>` releases the lock, and `uncommit` gives a line back.
  - A router piece is refused: the build lays a link's copper per link, so the AI rips it and locks what replaces it.
- **A new spot: core copper.** `pcbc tool via B x,y --net NET --from PAD` lays one via of the net's class (or
  `--size`/`--drill`, never smaller) and a straight stub from the pad's centre. They are judged as `route` judges its
  copper: every clearance rule, the junction rule, the via budget and the path gates. The tap pattern already skips
  a pad that copper welds to its plane (`patterns.tap._welded`), so the build lays no tap there. Pinned on blinky:
  after `via ... --from D1.1`, the preview lays no tap and shows no change.

### 11.4 uncommit stages, dry is honest, and ids survive a round trip (defect 4)

- **`uncommit` writes nothing.** It takes the lines into the session as locks and records them as staged
  (`state.staged`). In the overlay they are blank, so every other line keeps its number. The next commit removes them
  from the file, and it writes only a file whose build the session shows. A build run between an uncommit and the
  next commit builds the file the last commit's preview showed (measured below). Uncommitting a line already staged
  is a fact.
- **`commit --dry`**: §11.2.
- **ids are kept.** A line `uncommit` takes back and the session does not change is written again with the id it had
  (`Entry.ident`), so its uuid, which derives from the id, is unchanged. A reserved spot keeps its id the same way.
  A changed piece gets a new id.

### 11.5 Measured

**The checker's cases, driven again** (`proof/<board>.calls`, results `proof/<board>/NNN-<cmd>.json`; each BUILD's
gen and core, and the session's preview gen at that moment, are kept as `NNN-build.layout.gen.py`,
`NNN-build.layout.core.py` and `NNN-preview.layout.gen.py`; `proof.py` compares the final session with the final build):

- **c3_usb** (the checker's 001-029, and its c40-c47 uncommit). The calls were:
  - `omit` the two GND taps the checker ripped: g89 (R_CC2.2) and g88 (J1.B1A12);
  - VBUS#1 `--reserve-via 28,18`, then the three VBUS links;
  - `reserve 31,20 --net GND`;
  - `VBUS:J1.A4B9->U3.5 --waypoints 31,21@F.Cu`;
  - `commit --dry`, `preview`, `check`, `commit --dry`, `commit` and BUILD;
  - then `uncommit c40-c47`, BUILD, `commit --dry`, `preview`, `commit` and BUILD.
- **buck** (the checker's 004-016). The calls were:
  - `omit g40` (the C_IN1.2 tap);
  - `route VIN --budget 200000`;
  - `reserve 22,16` (refused: over g56 [5V]), then `reserve 25,15 --net GND`;
  - `preview`, `check`, `commit --dry`, `commit` and BUILD;
  - then `uncommit VIN`, BUILD, `commit --dry`, `preview`, `commit` and BUILD.
- **node** (the checker's ids case). The calls were:
  - `rip g113 g203`, then `move C_VBUS --by 0,-0.5`;
  - the four VBUS links;
  - `commit` (refused: the build re-lays the GND tap) and `commit`;
  - then `uncommit VBUS`, `commit --dry`, `preview`, `commit` and BUILD.

| | c3_usb | buck | node |
|---|---|---|---|
| parts the build placed elsewhere (`placed`) | none (was 11, outline 28.21 -> 32.73) | none (was J_IN, R_EN, R_FB_TOP, R_FB_BOT, C_BOOT, J_OUT, FID1, FID3; J_IN y 8.285 -> 10.7621) | none |
| first `commit --dry` (stale preview) | not ok, says why | not ok, says why | not ok, says why |
| `commit` after the preview | wrote | wrote | wrote at the second, after the first showed the GND tap |
| `facts_not_this_commits` | the USB_DN/USB_DP coupling (the batch's) | the 5V feedback length (the batch's) | the USB_DN/USB_DP coupling (the batch's) |
| KiCad DRC errors of the build | none (no `items_not_allowed`) | none (was 1 `items_not_allowed`) | none |
| what the build leaves open | the VBUS jumper (§9.6) | VIN `J_IN.1 -> C_IN2.1`, as the batch | USB_DP's flip jumper and VBUS's, as the batch |
| Omit honoured | R_CC2.2: 2 pieces kept out; J1.B1A12 "kept nothing out" (once VBUS is laid, the router joins that pad) | C_IN1.2: 2 pieces kept out | - |
| gen of the build after commit = preview gen | byte for byte (`70c10e3a`) | byte for byte (`b5c05258`) | byte for byte (`b756810d`) |
| file after `uncommit` | unchanged (`6c526917` before and after) | unchanged (`29ae61bd`) | - |
| BUILD between uncommit and the next commit | gen `70c10e3a`: the board the last commit's preview showed | gen `b5c05258`: the same | - |
| ids after uncommit + recommit of the same copper | the same, every line | the same, every line | the same 15 lines (`tool-VBUS-t4.1`...) |
| final session board vs build (`proof.py`) | gen, core, session board identical; 172 segments, 62 vias, 7 zones, 234 copper objects identical | identical (`buck.proof.json`) | identical; 146 / 83 / 6 / 229 |

**Nothing the batch generated moved** (`batch/compare.txt`). buck, c3_usb and node built by the batch with this code
write a `layout.gen.py` byte-identical to the build at `18ded52`:
- buck `ea9ecfd0` and c3_usb `752290e0`, which are trial 2's batch gens too;
- node `51d9d7d8`, against a `git archive 18ded52` build.

No batch board has a core rule area or an `Omit`, so relax's new walls and the pattern stage's omits change nothing
there.

### 11.6 Tests and mutations (`tests/`, `mutation/`)

New tests in `tests/test_tool.py`, on c3_usb and buck copies with the checker's spots, and on blinky where the case
is only mechanics:
- `test_a_reserved_spot_moves_no_part_of_c3_usb`
- `test_the_build_keeps_out_of_a_reserved_spot_and_places_buck_as_shown`
- `test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact`. This is the checker's buck chain with the
  build given back both old faults: the first commit names J_IN's move, and the second refuses on
  "copper: g.. [5V] against r..".
- `test_relax_keeps_out_of_a_core_rule_area`. This is the checker's placement, the stage that laid the copper.
- `test_a_build_that_places_the_board_elsewhere_is_shown_before_a_commit`
- `test_omit_is_layout_core_only_and_names_a_pattern`
- `test_a_generated_tap_omitted_or_moved_stays_so_in_the_build`
- `test_an_omitted_buck_tap_is_not_laid_by_the_build_of_the_candidate`
- `test_the_build_honours_an_omit_line` (a real `pcbc build`)

In `tests/test_board_outline.py`: `test_a_routing_only_rule_area_moves_no_part`, two cases.

Changed tests:
- `test_uncommit_takes_lines_back_into_the_session` now pins staging, the refusal of a line already staged, and
  the ids.
- The refute:outline tests use a rule area that keeps footprints out, and pin the same numbers.
- The tests that read a dry commit's lines on a stale session use `_dry_lines`, because such a dry commit is not
  ok any more.

`tests/pytest-final.txt` is the two files with KiCad: 131 passed. `tests/pytest-related.txt` is `test_route_relax`,
`test_patterns`, `test_pattern_chain` and `test_board_outline`: 178 passed, 5 skipped.

Every fix is pinned by a test that fails under its mutation (`mutate.py`, `mutation/mutations.json`). All 12 are
caught:

| mutation | caught by |
|---|---|
| N1 a routing-only rule area is a placement keepout again | `test_a_routing_only_rule_area_moves_no_part`, `test_a_reserved_spot_moves_no_part_of_c3_usb`, `test_the_build_keeps_out_of_a_reserved_spot_and_places_buck_as_shown` |
| N2 relax's scene has no core rule areas again | `test_relax_keeps_out_of_a_core_rule_area` |
| N3 a preview lists copper only, not poses or the routing box | `test_a_build_that_places_the_board_elsewhere_is_shown_before_a_commit`, `test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact` |
| N4 commit writes while check has a fact | `test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact` |
| N5 commit --dry says ok on a stale preview | `test_preview_shows_what_the_build_lays_and_a_lock_takes_it` |
| N6 commit --dry ignores check's facts | `test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact` |
| N7 the pattern stage ignores Omit() | `test_a_generated_tap_omitted_or_moved_stays_so_in_the_build`, `test_an_omitted_buck_tap_is_not_laid_by_the_build_of_the_candidate`, `test_the_build_honours_an_omit_line` |
| N8 commit does not write the absence locks | the two omit tool tests |
| N9 omit leaves the generated pieces in the session | `test_an_omitted_buck_tap_is_not_laid_by_the_build_of_the_candidate` |
| N10 uncommit writes layout.core.py | `test_uncommit_takes_lines_back_into_the_session` |
| N11 a recommitted line gets a new id | `test_uncommit_takes_lines_back_into_the_session` |
| N12 Omit() is accepted in board.py | `test_omit_is_layout_core_only_and_names_a_pattern` |

N2 and N9 were first run against tests that did not catch them. N2's first tests ran on the session's own placement,
where relax laid nothing in the spot, so the relax test was written on the checker's placement. N9's test looked only
after a preview, so it now also looks right after `omit`. Both were run again and caught (`mutation/run.txt`).

### 11.7 Facts for the lead, not changed here

- **What a commit refuses on** (§11.2; superseded by §12.1). It refuses clearance facts, facts on its locks' nets, and facts that name
  no net. It reports and does not refuse a gate fact on nets no lock is on. Refusing every fact would refuse every
  commit on c3_usb and node, whose batch builds fail their USB pair coupling gate, and every commit on buck that
  leaves the batch's 5V feedback in place.
- **A rule area that forbids only vias** is not an obstacle to the router (`_core_keepouts` takes `tracks:
  not_allowed` areas), so the build can lay a via in one and fail KiCad's DRC. No board or tool writes one. A
  reserved spot forbids both, so it is held.
- **A lock can still move a derived board.** Core copper sets the routing box. The move is now a change the session
  shows before a commit (§11.1), not one found at build.
- **The multi-pad station rule** (the USB-C VBUS jumper) is unchanged. The owner is deciding it.

## 12. Trial 5: the round-4 checker's six findings, fixed (2026-10-18)

The round-4 checker (`verify/trial4/indep/`, its verdict in the workflow journal) found that the commit gate wrote commits
whose own locks broke the build, plus four smaller gaps. Logs for this section are under `verify/trial5/` (`batch/`, `cases/`,
`tests/`, `mutation/`). The boards are scratch copies of `examples/` (`rsync -a --exclude layout`), built by the batch, and
`pcbc.__file__` is in this worktree (`provenance.txt`). Every case result is one fresh `pcbc tool` process per call
(`drive.py`), one JSON per call; the case names are the checker's.

### 12.1 A commit is judged by difference (findings 1 and 2, major)

**What the checker found.** `commit_facts` split `check`'s facts by net name: a fact on a net no lock was on went to
`facts_not_this_commits` and did not block. So a commit's own locks could break another net and still write: on c3A an
`Omit('hop', 'J1.B5')` put R-X4 on USB_DP; on buckA a GND reservation lengthened the 5V feedback from 28.745 to 28.894 mm.
Open links were never judged at all: on buckB a reservation over R_EN.2 left EN unrouted, and on c3A the hop's Omit left
CC2 open. Each was written with `ok: true, facts: []`.

**The lead's rule, as built** (`tool.commit_verdict`). A commit compares two builds:
- the build the commit makes, which is the board the session shows after its preview;
- the build of the same file without the commit's lines, called the **baseline**. That is `layout.core.py` as it is on
  disk.

Anything new or worse in the commit's build refuses, on any net:
- a gate fact the baseline does not have;
- a gate fact whose number is larger: the routed length, the uncoupled length or the skew of a pair, or a via count
  (`MEASURES`);
- a fact of a gate whose numbers are not ranked, if it changed;
- a clearance fact that is not in the baseline. It is keyed by what it lies between (the rule, and each side's kind,
  net, layers and box), not by handles, because a gen line moves from one build to the next;
- **pads the baseline joins and the commit's build leaves apart**. This compares the pads of each net, grouped by the
  copper that joins them (`tool.pad_parts`, the same union as `open_links`). A net the baseline joins whole counts as one
  group.

A fact present and unchanged in the baseline does not block. It is listed in `facts_in_the_baseline`. A fact of the same
gate about the same thing with no number larger is listed in `facts_changed_not_worse`, and a baseline fact the build no
longer has in `facts_the_commit_clears`. `facts_not_this_commits` is gone.

**Where the baseline comes from.**
- `open` from the last build's gen: that gen is the build of the file as it is (§10.1), so its profile is recorded then
  (`State.baseline`, about 1-3 s).
- After a commit, the profile of its preview, which is the build of the file it just wrote.
- `open --from core` holds none. The first commit or `commit --dry` builds the file once (`tool/variants/baseline/`) and
  keeps the result.

The baseline is keyed by the file's sha and by every other input the session recorded at `open`, re-read (`_rest_sha`:
board.py, the part files, the modules, the files loading board.py and layout.core.py opened, pcbc's code). `uncommit`
does not change the file, so it does not change the baseline. Every call refuses when one of those inputs moved since
`open` (`_ctx`, `_read_drift`), naming the file (round 5b: a data file board.py reads changed, nothing was refused, and a
commit that opened LED was judged against the baseline of the old file and written ok:true).

**The lines that make each fact.** The commit's change is split into groups that a build can leave out one at a time:
the locks of each tool call, each move, and the lines `uncommit` staged (`commit_groups`).
- With one group, that group is the cause, because the baseline is the file without it.
- With several, `attribute` builds the candidate once without each group (`tool/variants/without-<k>/`). It names the
  groups whose absence clears the fact. If none does, the fact says it stays with any one group left out.
  (Round 8, §18.1: a fact on the commit's own lines needs no build, and the rest are found by builds without sets of
  groups, halved, run at once.)
- Each refusal names the group, its lines in the candidate (`layout.core.py:N` as the commit writes them) and their
  handles.
- The verdict is cached per board shown and baseline (`State.verdict`), so the same commit again costs no build.

**Also refused at `reserve`:** a spot over a pad of another net. The pad is named, with the overlap in mm: a via there
would sit inside that pad's clearance, and the rule area keeps every track off it. A spot over a pad of its own net is
accepted, and the commit judges what it does, as buckB shows.

**The checker's cases, driven again** (`cases/<case>.calls`, results `cases/<case>/NNN-<cmd>.json`):

| case | what the commit says now |
|---|---|
| buckA: `rip` the C_IN1.2 tap, `reserve 17.91,14.2231 --net GND` | refused: the 5V feedback length is worse, 28.894 mm against the baseline's 28.745 mm. The cause is the commit's one group, call t2, `layout.core.py:19 (r2.1)`. `--dry` says the same. |
| buckB: `rip EN`, `reserve 17.7,6.454 --net EN` (over R_EN.2) | refused: "open: EN: the build of layout.core.py as it is joins R_EN.2, U1.5; this commit's build leaves them apart". The cause is call t2 (r2.1). |
| c3A: `omit tap:U1.50`, `omit hop:J1.B5`, the C_3V3.2 tap ripped and moved by `via --from`, three reservations | refused on two new facts: R-X4 on USB_DP, and CC2's J1.B5 and R_CC2.1 left apart. Four builds, one without each group (t1, t2, t4, t5), name only call t2, the hop's Omit (`layout.core.py:34 (o2.1)`). The USB pair coupling is the baseline's fact with smaller numbers (uncoupled 31.8 mm against 39.3, skew 6.2 mm against 29.1), so it is listed in `facts_changed_not_worse` and does not refuse. The commit took 85 s (`--dry` 99 s): one route stage for each of the four groups. The BUILD after it builds the batch's gen, `752290e0`, because nothing was written. |
| nodeB: an omitted tap, `via --from R_PD.2`, three 4-layer reservations, `move R_SDA` | written. The BUILD's gen is the preview's, `77c966ce`, the checker's own. |

### 12.2 A reservation past a board edge (finding 4)

- **Past a fixed side** of a derived outline, `reserve` refuses with the B.5-5 fact (`outline.fixed_side_breach`, on the
  spot's octagon). Before, it was accepted and refused only at the preview. buckC (`reserve 30.5,15`): "rule area
  Pour(None, keepout=...) 'tool-reserve-GND' reaches x=30.95, outside the right edge at x=29.12 that J_OUT
  (edge="right", layout.core.py:7) sets".
- **Past a free side**, the outline grows to hold the spot (B.5-5), and the preview now shows the outline itself. The
  routing box is not the outline. `adopt` compares the Edge.Cuts drawings the build draws with the session's
  (`tool.edge_change`), and the change says which side moved and by how much:
  - buckE (`15,26.5`): "the board: the build's Edge.Cuts spans (2.31,4.89)-(29.12,26.96), the session showed
    (2.31,4.89)-(29.12,24.68) (bottom +2.28 mm; + is outward)". The routing box's own line (0.8 mm) is still listed,
    and is labelled as the routing box.
  - buckF (`15,24.4`): bottom +0.18 mm. Before, nothing was reported.
- A commit writes nothing until the change has been shown, as for copper (§10.1). In both cases the second commit
  wrote.
- From a session opened `--from core`, the first preview may show an Edge.Cuts change with no lock at all. The placement
  draws the outline it fitted, and the route stage fits the free sides again (buckB's preview: top -0.17 mm, because EN
  is unrouted there). That is a true change, shown once.

### 12.3 A thermal via can be omitted or moved for good (finding 3)

**What the checker found.** On node, `omit g93` (a via of U1.49's thermal array) was refused as "not a pattern item".
`omit thermal:U1.49` was refused because `thermal` was not an Omit pattern. A GND via locked beside the site re-arranged
the array: the pad took its next site, and the array dropped its last via.

**What changed.**
- **`Omit('thermal', PAD)`** is the whole array, and **`Omit('thermal', PAD, at=(x, y))`** is one via of it (`at=` is
  thermal's alone). `omit g<line>` on a thermal via holds the second, and `omit thermal:U1.49` holds the first.
- The pattern stage matches an Omit by the role group its copper is written under (`pcbc:thermal:U1.49`, the piece's
  reason), not by the pattern module's name. The array is the stitch module's, so before this an Omit could not name it.
- **The array's walk counts the AI's locks as slots** (`stitch._held_sites`). A core via of the net on a lattice site
  (within a via's diameter, nearest site), or a site an `at=` Omit names, is counted as a barrel the walk placed, and
  nothing is laid there. Every other site is then decided as it is with no lock at all.
  - A held site the walk has not reached yet stops the walk one slot early, so the lock stands in for the site the walk
    would have taken last.
  - A core via elsewhere in the land that stands in for an omitted site holds that site's slot.
  - Any other via in the land counts toward the array as before (the third review's D2: an array locked verbatim is not
    laid twice).
  - No batch board has a core via in a land, so the batch is unchanged (§12.6).
- Measured (`cases/nodeA2`, `cases/nodeC2`, node):
  - `omit g93` then `preview`: the build lays the array without (9.8499,7.4249), with every other via where it was
    ("changes": []). The commit wrote, and the BUILD's gen is the preview's (`548775f6`).
  - A via locked exactly on the site (`via 9.84995,7.42495`): the preview changes nothing.
  - The checker's off-site via (`via 9.9,7.4`, 0.056 mm from the site): the slot is held, and the next site east,
    (10.7001,7.4249), is not laid. The array takes (12.6751,5.45) instead.
    - This is the board's physics, measured by instrumenting `antipad_clash`: the two antipads leave the 3V3 plane on
      In2.Cu a neck of 0.4504 mm against its 0.5 mm, because the lock is 0.80 mm from that site and the lattice pitch is
      0.85.
    - The preview shows both vias as changes.
- **Pinned on c3_usb** (the same ESP32-C3-MINI land), in `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays`.
  The test checks four things:
  - one via omitted;
  - a lock on that site;
  - a lock on a lattice site the array does not use: the lock stands in, so the array has one via fewer and no new site;
  - the whole array omitted.

### 12.4 An Omit naming no pad (finding 5)

`Omit()`'s owner is checked once the parts are known (`language._omit_owner_fact`, at core load). For a tap, hop, chain
or thermal array it must be a pad of the board (`REF.PAD`); for a stitch, its first word must be a net of the board. A
wrong owner is a load error naming the line: "layout.core.py:N: Omit('tap', 'NOPE.1'): node.py has no part NOPE". `pcbc
tool omit` refuses it the same way (nodeC: "tap:NOPE.1: node.py has no part NOPE"), and so never holds an Omit with no
net.

### 12.5 A 4-layer reserved spot's line is kept (finding 6)

`uncommit` read a reserved spot's layers from the stamped object, which holds them in KiCad's order (F, B, In1, In2). Its
recommitted line then changed. It now reads the line's own `layers=` and `points=` literals, so a spot committed again
unchanged is the same line, id included (`test_a_four_layer_reserved_spot_comes_back_as_the_same_line`, node).

### 12.6 Nothing the batch generated moved (`batch/`)

buck, c3_usb and node built by the batch with this code write gens `ea9ecfd0`, `752290e0` and `51d9d7d8`. These are §11.5's,
byte for byte (`batch/gen-shas.txt`). No batch board has an Omit, a core via in a thermal land, or a core rule area.

### 12.7 Tests and mutations (`tests/`, `mutation/`)

New tests in `tests/test_tool.py` (buck and c3_usb as the batch builds them, node and blinky from core):

| test | the checker's case |
|---|---|
| `test_commit_refuses_a_fact_its_lock_makes_worse_on_another_net` | buckA |
| `test_commit_judges_open_links_and_reserve_refuses_another_nets_pad` | buckB, plus a GND spot over R_EN.2 |
| `test_a_reservation_past_a_fixed_side_is_refused_and_past_a_free_side_shows_the_outline` | buckC, buckF |
| `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp` | c3A; then, with the hop's Omit released, the same commit writes |
| `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays` | nodeA, nodeC, on c3_usb's land |
| `test_an_omit_naming_no_pad_is_refused_at_the_tool_and_at_load` | nodeC's `tap:NOPE.1` |
| `test_a_four_layer_reserved_spot_comes_back_as_the_same_line` | nodeB |

Changed tests:
- `test_the_build_keeps_out_of_a_reserved_spot_and_places_buck_as_shown` reads `facts_in_the_baseline`.
- `test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact` expects the new refusal words. The clash is new
  against the baseline, which is built under the same restored faults.

Results:
- `tests/pytest-tool.txt`: `test_tool.py` with KiCad, 44 passed.
- `tests/pytest-related.txt`: `test_thermal`, `test_stitch`, `test_patterns`, `test_pattern_chain`, `test_board_outline`,
  `test_route_relax` and `test_route_verify_stitch` with KiCad, 275 passed.

Every fix is pinned by a test that fails under its mutation (`mutate.py`, `mutation/mutations.json`):

| mutation | caught by |
|---|---|
| P1 a fact the baseline has is never worse, whatever its numbers | `test_commit_refuses_a_fact_its_lock_makes_worse_on_another_net` |
| P2 open links are not judged (pads the baseline joins may come apart) | `test_commit_judges_open_links_and_reserve_refuses_another_nets_pad`, `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp` |
| P3 a gate fact the baseline does not have is not refused | `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp` |
| P4 attribution names every group, not the ones whose absence clears the fact | `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp` |
| P5 the baseline is an empty board (every fact refuses) | `test_the_build_keeps_out_of_a_reserved_spot_and_places_buck_as_shown`, `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp` |
| P6 a reservation over another net's pad is accepted | `test_commit_judges_open_links_and_reserve_refuses_another_nets_pad` |
| P7 a reservation past a fixed side is accepted at reserve | `test_a_reservation_past_a_fixed_side_is_refused_and_past_a_free_side_shows_the_outline` |
| P8 the preview does not report the Edge.Cuts the build draws | `test_a_reservation_past_a_fixed_side_is_refused_and_past_a_free_side_shows_the_outline` |
| P9 a thermal array ignores the AI's locks and omits (sites near a lock dropped, as before) | `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays` |
| P10 an Omit matches a pattern module's name, not its copper's role group | `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays` |
| P11 an Omit of one thermal via is ignored by the array | `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays` |
| P12 the walk does not stop early for a held site it has not reached | `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays` |
| P13 the core load accepts an Omit naming no pad | `test_an_omit_naming_no_pad_is_refused_at_the_tool_and_at_load` |
| P14 the tool holds an Omit naming no pad | `test_an_omit_naming_no_pad_is_refused_at_the_tool_and_at_load` |
| P15 uncommit takes a reserved spot's layers from the stamped object | `test_a_four_layer_reserved_spot_comes_back_as_the_same_line` |

All 15 are caught (`mutation/run.txt`), each on an assertion of its test (`mutation/P<n>.txt`).

### 12.8 Facts for the lead, not changed here

- **A refused commit with several groups costs one route stage per group.** That was 85-99 s on c3_usb with four. A board
  whose route stage takes hours (the waist board) pays that many times over, once per refusal. The verdict is cached,
  so asking again costs nothing until the session changes.
- **The gates that read a pour's fill are not compared.** These are the thermal land, the guard, the plane stitch, the
  pour joint and the plane gate. `check` lists them under `needs_fill`, and only KiCad's filled board judges them. So an
  Omit that leaves a thermal array short of its budget is not refused by the commit; `pcbc tool kicad` and the build say
  so. (Superseded by §13: the commit's verdict is now the build's own, KiCad's fill included. The round-5 checker also
  measured this bullet's last claim false for a land with no barrel at all, T1node.)
- **Unranked gates refuse on any change.** A junction fact, an R-X4 fact or a neck refusal whose text changed, even to
  something better, refuses. Its numbers are not ordered by "worse". Only the routed length, the pair's uncoupled length
  and skew, and the via count are ranked.
- **The multi-pad station rule** (the USB-C VBUS jumper) is unchanged, and so is the open jumper it leaves: it is in the
  baseline and unchanged.

## 13. Trial 6: the commit's verdict is the build's own (2026-10-18)

The round-5 checker (`verify/trial5/indep/`, its verdict in the workflow journal) got five commits written with
`ok: true` on fresh buck, c3_usb and node whose builds were worse than their baseline: a GND plane split in two with a
pad on the cut-off island (T10buck), a thermal land with a bare pad (T4node, C2c3), a regulator's pour joint gone from
2 vias to 0 (T5bnode) and KiCad's track_angle warnings from 2 to 10 (T8buck). On T1node an Omit of a whole thermal array
was written, and no gate anywhere reported it. Each round so far found one more gate the commit did not compare.
The lead's root-cause decision: **the commit's verdict is the build's own complete verdict**, the same function list
the build runs after its route stage, computed for the candidate and for the baseline and diffed field by field. No
re-implemented subset. Logs for this section are under `verify/trial6/` (`batch/`, `cases/`, `stability/`, `tests/`,
`mutation/`). `pcbc.__file__` is in this worktree (`provenance.txt`). Every case is one fresh `pcbc tool` process per
call (`drive.py`), on a fresh copy of the batch-built board (`case.sh`); the case names are the checker's.

### 13.1 One verdict function, for the build and the commit

- **`build.route_verdict`** is the build's verdict after `layout_job`, lifted out of `_build_job` unchanged. It runs
  KiCad's fill and DRC (`kicad_drc`, `check_copper`): the netlist against board.py's, DRC items, unconnected items by
  net. It checks the emitted board against the layout Python it was written from, and against the placed board outside
  the layout objects. It names core lines on KiCad's items, compares the router's open links with KiCad's, and runs the
  plane gate (D.5), the copper census and every text gate (`text_gates`: chains, pairs, junctions, thermal lands,
  guards, plane stitches, path lengths, pour joints, via budgets, orientation marks, silk). The build calls it.
  `pcbc tool commit` calls it with `complete=True`, which runs every gate even where the build stops at the plane
  gate's error; the error itself is the same.
- **Nothing the batch builds moved** (`batch/compare.txt`). buck, c3_usb and node built with this code give build
  records equal to trial 5's except for CPU times, keys in the same order. Their gens are `ea9ecfd0`, `752290e0` and
  `51d9d7d8`, byte for byte (`batch/gen-shas.txt`).

### 13.2 What a commit compares (`tool.verdict_profile`, `tool.judge`)

A commit's verdict compares two builds, each judged by `route_verdict`:
- **The candidate.** This is the preview's build: the file the commit writes, built by the build's own route stage
  (`build_of`). Its route record is kept beside it (`tool/preview/step.pkl`). Its verdict runs at the first `commit`
  or `commit --dry` and is kept (`verdict.json`).
- **The baseline.** This is the build of `layout.core.py` as it is on disk (`tool/variants/baseline/build/`), kept per
  file sha. It is built at the first commit of a session. After a commit, the candidate's verdict becomes the next
  baseline, since it is the build of the file just written. `open` no longer profiles a baseline in process.

Each verdict becomes fields, and `judge` compares them field by field. A field that is new or worse refuses, on any net:

| field | what it holds | worse is |
|---|---|---|
| `gate` | every fact line of the verdict: each text gate's facts, one line per fact (the fill gates included: the plane gate, thermal lands, guards, plane stitches, pour joints), and KiCad's and the build's own checks | a new fact; a larger number on a ranked gate (`MEASURES`: length, uncoupled, skew, via count); a changed fact on an unranked gate |
| `drc` | KiCad's DRC items by `severity:type`, warnings included | a count larger, or a type the baseline has none of |
| `unconnected` | KiCad's unconnected items by net | a count larger |
| `router_open` | the router's open links by net | a count larger |
| `islands` | the filled planes' islands by net and layer | more islands, or a plane the baseline fills and the candidate does not |
| `thermal` | each land's verdict (served, short, bare, none, adrift) and barrels | a lower verdict, or fewer barrels |
| `joints` | each station's joint to its pour: vias and amps carried | fewer vias, or less carried |
| `parts` | the pads of each net, grouped by the copper that joins them on KiCad's fill (`pad_parts`) | pads the baseline joins and the candidate leaves apart |

Some fields are carried in the result to be read, and are not ranked:
- `area_mm2`: each plane's filled area. The build reports it and gates on none of it. A commit's changes are listed
  under `measured_not_ranked`.
- `core_drc_notes`: the build's notes naming the core lines a DRC item lies on. The ones the baseline lacks are quoted
  in the DRC fact they raise, so the fact names the lines.
- `unconnected_lines`: the build's lines for KiCad's unconnected items. **Which two items KiCad names for a missing link
  is not stable between runs on the same board** (`stability/unconnected_items.txt`). T10buck's candidate was emitted
  once and judged on two copies, four times over. In runs 1 and 3 one copy got `layout.core.py:32: unconnected: Missing
  connection between items` and the other did not. The count per net is the same in every run, and it is compared.
- On buck and c3_usb, three runs of the verdict on one emitted board gave every compared field equal
  (`stability/<board>.json`).

`pad_parts` now joins a pour's items only where KiCad's fill reaches them. Each filled island of a net on a layer is one
piece of copper (`fill_islands`, off the saved board). It joins the items of that net on that layer whose copper it
touches: a hull point inside the island, or an island edge within the item's radius. Without a fill (`check`'s
in-process board) a pour still joins every item of its net on its layer, as before. On T10buck's candidate the unfilled
union joins GND whole, and the fill leaves R_FB_BOT.2 apart.

The attribution is unchanged in method: with one group of lines the cause is that group. With several, the candidate is
built without each group in turn, and each of those builds is judged by the same verdict, KiCad included.

KiCad is needed: a commit with no `kicad-cli` is refused with the build's own KiCad-missing error. The in-process
`check` is unchanged. It is the session's quick look, and the commit no longer reads it.

### 13.3 Two build fixes (shared code, merges to dev with ai-tools)

- **A Thermal() land with no barrel is a fact** (`build._thermal_gate`, verdict `none`). Before, only `bare` (a pad of a
  land with none) and `adrift` were rows, and a land with 0 barrels was neither, since `got == 0` is `none` before
  `bare` is asked. T1node's `Omit('thermal', 'U1.49')` left 0 of 12 barrels, 116.97 C on a 10 C budget, and the build,
  `pcbc tool kicad` and the commit said nothing. Now `kicad`'s gates and the build's error carry it: "a thermal land is
  not served: thermal U1.49: 0 of 12 barrel(s) ... 116.97 C of a 10 C budget (none): none of its 9 pad(s) carries a
  barrel".
- **What an Omit kept out spans every adoption pass** (`layout_job._omits_of_every_pass`).
  - The checker's T5bnode premise was false. The build noted "`Omit('tap', 'U2.5')` kept nothing out", but measured,
    the Omit changes the build. Without that one line, the build lays the joint's second via at (31.414,30.35) and the
    joint carries 1.054 A on 2 vias. With it, 0 vias.
  - The cause: in pass 1 the Omit held out the tap (4 pieces, the locked via's copper among them). So the core lines
    were not reproduced, and pass 2 locked them. Pass 2's tap pattern then found U2.5 already welded by the locked via,
    laid nothing, and matched no Omit.
  - The route's `omitted` now lists each Omit with the pass it held in (`"pass": 1`). The "kept nothing out" note is
    only for an Omit no pass held. An Omit that is truly a no-op is refused at commit (§13.4).

### 13.4 An Omit that keeps nothing out is not written

The preview keeps the build's "kept nothing out" notes (`st.preview["omit_notes"]`). A commit, dry or not, refuses an
Omit the note names, with the note, the line in the candidate and the lock: "layout.core.py:N: Omit('tap', 'R_EN.1')
kept nothing out: the tap pattern lays no copper whose role is R_EN.1 on this board (the absence lock o1.1); an Omit is
written only where the build would lay the copper it names" (`test_an_omit_that_keeps_nothing_out_is_not_written`,
buck: EN is not a plane net, so no tap is laid for R_EN.1). T5bnode's Omit is not such a line (§13.3), and it is refused
for what it does: the joint.

### 13.5 The checker's cases, driven again (`cases/`, `cases/summary.txt`)

Every case was run on a fresh copy of the batch-built board. Each commit was refused, and nothing was written. The BUILD
after each one builds the batch's gen byte for byte (`752290e0`, `51d9d7d8`, `ea9ecfd0`). The facts are the commit's own
(`cases/<case>/NNN-commit.json`).

| case | what the commit says now | the lines it names |
|---|---|---|
| T10buck: lock g41 g77, rip FB, FB on F.Cu, FB's loop on B.Cu | the plane gate's fact (GND B.Cu 2 islands, D.5), new; "KiCad reports GND unconnected and the router reported them routed", new; KiCad DRC track_angle 16 against 2, quoting the core lines of each 90 degree corner; KiCad GND unconnected 1 against 0; the GND B.Cu plane 2 islands against 1; "open: GND: ... apart in 2 groups (C_IN1.2, C_IN2.2, C_OUT1.2, C_OUT2.2 +3 more \| R_FB_BOT.2), on KiCad's fill" | three builds without one group each. The cut goes without t1 (the locked g41/g77, `layout.core.py:31-32`) or without t4 (the loop, `layout.core.py:20-30`); it stays without t3. The DRC count goes only without t4 |
| T8buck: rip FB, FB on F.Cu, FB's waypoint loop on B.Cu | KiCad DRC track_angle 10 against 2, quoting the core lines, the 0.477 degree fold among them | t3, `layout.core.py:20-29` (two builds) |
| T4node: `omit g100` | "a thermal land is not served: thermal U1.49: 11 of 12 ... (bare): 1 of its 9 pads carry no barrel ((12.25,5.875))", new; the land 11 barrels, 10.63 C (bare) against 12, 9.75 C (served) | o1.1, `layout.core.py:41` |
| C2c3: `omit g75` | the same gate's fact, 8 of 9 (bare) at (12.25,7.85), new; the land 8 barrels, 10.11 C against 9, 8.99 C (served) | o1.1, `layout.core.py:28` |
| T1node: `omit thermal:U1.49` | "a thermal land is not served: thermal U1.49: 0 of 12 ... 116.97 C of a 10 C budget (none): none of its 9 pad(s) carries a barrel", new (the §13.3 gate); the land 0 barrels against 12 | o1.1, `layout.core.py:41` |
| T5bnode: `omit tap:U2.5`, `via 28.261,30.35 --net 3V3 --from U2.5` | "a joint to a pour carries less than its station draws: Path("3V3") line 79: U2.VOUT supplies 1 A, and its joint to the 3V3 pour on In2.Cu is 0 vias", new; the joint 0 vias, 0 A against 2 vias, 1.054 A. The preview lists the Omit as held in pass 1 and notes nothing kept out | two builds: it goes without t1, the Omit (o1.1, `layout.core.py:43`), and stays without t2 |

**Latency.** Each figure is a fresh CLI process, KiCad included, from `calls.log` and the commit's own `time`. No other
job of this trial ran meanwhile; the machine's load average was not recorded.

| case | groups | first commit (wall) | baseline: build + verdict | candidate verdict | attribution builds | the same commit again |
|---|---|---|---|---|---|---|
| C2c3 (c3_usb) | 1 | 20.0 s | 13.9 s (verdict 5.7 s) | 5.7 s | — | 0.39 s (cached) |
| T4node (node) | 1 | 37.1 s | 30.4 s (6.3 s) | 6.2 s | — | 0.39 s |
| T1node (node) | 1 | 36.9 s | 30.4 s (6.3 s) | 6.1 s | — | 0.40 s |
| T8buck (buck) | 2 | 66.8 s | 15.3 s (5.3 s) | 5.3 s | 45.8 s (22.9 + 22.9) | 0.38 s |
| T10buck (buck) | 3 | 96.9 s | 15.3 s (5.2 s) | 5.3 s | 75.8 s (22.9 + 30.1 + 22.9) | 0.38 s |
| T5bnode (node) | 2 | 116.6 s | 30.4 s (6.2 s) | 6.3 s | 79.4 s (49.1 + 30.3) | 0.40 s |

- **The cost has three parts.** The baseline is a route stage plus a KiCad verdict, once per file sha in a session. The
  candidate's verdict is one KiCad run, 5.2-6.3 s. A refused commit with several groups adds one route stage plus one
  KiCad run per group.
- **A preview is unchanged:** a route stage with no KiCad, 8.6 s (c3_usb) to 43 s (node).
- **Against trial 5:** its commit profiled the session in process in about 1-3 s, and its attribution builds ran no
  KiCad.

**A commit that writes** (`cases/W1buck`, buck): `rip EN`, `route EN --waypoints 16.6,7.0@B.Cu` (every bend 45
degrees), `preview`, then commit.
- `commit --dry` took 20.96 s: the baseline 15.35 s, of which its verdict was 5.27 s, and the candidate's verdict 5.20 s.
  Nothing was worse, so the commit wrote; it took 0.43 s, because the verdict was cached.
- The BUILD after it writes the preview's gen, `33ec9cbd`, byte for byte.
- Every compared count of the BUILD's own record equals the commit's candidate verdict: DRC by type, KiCad's and the
  router's open links per net, the islands and the plane area. The BUILD's "also" lines are the candidate's gate
  facts (`cases/W1buck/compare.txt`).

### 13.6 Tests and mutations (`tests/`, `mutation/`)

New tests in `tests/test_tool.py`:

| test | the checker's case |
|---|---|
| `test_judge_ranks_every_field_of_the_builds_verdict` | every ranked field, worse and not worse, on synthetic verdicts (no build) |
| `test_verdict_profile_is_the_builds_verdict_and_reads_kicads_unconnected_lines` | the profile of a verdict; KiCad's unconnected-item lines read, not compared |
| `test_commit_judges_kicads_fill_and_counts_on_buck` | T10buck (with T8buck's DRC count) and `pad_parts` on the fill |
| `test_an_omit_that_keeps_nothing_out_is_not_written` | T5bnode's minor finding, on a true no-op |
| `test_commit_refuses_a_thermal_land_left_bare_or_with_no_barrel` | C2c3 and T1node, on c3_usb; the build fails on `Omit('thermal', 'U1.49')` |
| `test_commit_refuses_a_weaker_pour_joint_and_a_short_land_on_node` | T5bnode, and a land made short (11 of 12, verdict `short`, no gate fact) |

Changed tests:
- `test_commit_then_build_reproduces_the_committed_copper`, `test_commit_writes_only_a_build_the_session_shows` and
  `test_a_reserved_via_spot_is_held_and_committed` now route with 45 degree bends. Their old routes (EN at waypoint
  17.7,5.3; LED round the spot at 10.1,12.5) turn 90 degrees, which is a new KiCad track_angle warning, and the commit
  now refuses it. The over-copper reservation probe moved with the route, from 10.7525,12.0 to 10.1,13.2.
- `test_commit_shows_a_re_placement_and_refuses_while_check_has_a_fact`: the refusal is KiCad's `items_not_allowed`
  error and its count, not the in-process clash. `check` still names the clash.
- `test_commit_refuses_a_fact_its_lock_makes_worse_on_another_net`: the baseline is built at the first commit.
- `test_commit_judges_open_links_and_reserve_refuses_another_nets_pad` and
  `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp`: the open fact says "on KiCad's fill". The hop's Omit on
  c3_usb also raises KiCad's track_angle count (26 against 16), its track_segment_length count (1 against 0), and
  CC2's unconnected and open counts. The same build without that Omit clears every one of them.

Results:
- `tests/pytest-tool.txt`: `test_tool.py` with KiCad, 50 passed (at `db44f32`).
- `tests/pytest-related.txt`: `test_thermal`, `test_stitch`, `test_patterns`, `test_pattern_chain`, `test_path_placement`,
  `test_route_verify_stitch`, `test_build_blinky`, `test_board_outline`, `test_route_relax` and `test_layout_roundtrip`
  with KiCad, 401 passed.

Every fix is pinned by a test that fails under its mutation (`mutate.py`, `mutation/mutations.json`, one log per
mutation). All twelve are caught (`mutation/run.txt`):

| mutation | caught by |
|---|---|
| Q1 the build's thermal gate makes no fact of a land with no barrel | `test_commit_refuses_a_thermal_land_left_bare_or_with_no_barrel` (`kicad`'s gates have no thermal fact) |
| Q2 `pad_parts` joins a pour's items whatever KiCad's fill reaches | `test_commit_judges_kicads_fill_and_counts_on_buck` (no "open: GND" fact) |
| Q3 KiCad's DRC items by type are not compared | `test_judge_ranks_every_field_of_the_builds_verdict` |
| Q4 KiCad's unconnected items by net are not compared | `test_judge_ranks_every_field_of_the_builds_verdict` |
| Q5 the planes' islands are not compared | `test_judge_ranks_every_field_of_the_builds_verdict` |
| Q6 a thermal land's verdict and barrels are not compared | `test_judge_ranks_every_field_of_the_builds_verdict` |
| Q7 a station's joint to its pour is not compared | `test_judge_ranks_every_field_of_the_builds_verdict` |
| Q8 the verdict leaves out the gates that read a fill (trial 5's subset) | `test_commit_judges_kicads_fill_and_counts_on_buck` |
| Q9 an Omit that keeps nothing out is written | `test_an_omit_that_keeps_nothing_out_is_not_written` |
| Q10 an Omit held in an earlier adoption pass is noted as keeping nothing out | `test_commit_refuses_a_weaker_pour_joint_and_a_short_land_on_node` |
| Q11 KiCad's unconnected-item lines are compared as facts | `test_verdict_profile_is_the_builds_verdict_and_reads_kicads_unconnected_lines` |
| Q12 the candidate's verdict is the baseline's (nothing the commit makes is judged) | `test_commit_judges_kicads_fill_and_counts_on_buck` |

Each mutation runs its tests with `-x`, so the first test listed for it is the one that fails. Q3-Q7 are also each
asserted on a board: T10buck's DRC, unconnected and islands facts, c3_usb's thermal fact, and node's joint and short
land.

### 13.7 Facts for the lead, not changed here

- **The commit now costs a build of the baseline and KiCad on each side.**
  - Measured (§13.5): one route stage plus a KiCad verdict for the baseline, once per file sha, and 5-6 s of KiCad for
    the candidate. A refusal with several groups adds a route stage and a KiCad run per group: 46-79 s on buck and node
    for two or three groups.
  - A board whose route stage takes hours pays that per file and per group. Asking the same commit again costs 0.4 s
    (cached).
- **The AI's own routes are held to the baseline's DRC warning counts.** The router lays 90 degree corners that KiCad's
  `pcbc_geometry_angles` rule (135 degrees minimum) reports as track_angle warnings. The batch boards carry 2 (buck),
  16 (c3_usb) and 8 (node) of them. Three earlier tests' routes turned 90 degrees and are now refused. The routes in
  their place use waypoints that bend 45 degrees.
- **KiCad's unconnected items do not name the same items run to run** (§13.2). Their counts by net are compared, and the
  build's line per item is read. The build itself still prints those lines in its error.
- **`complete=True` is untested on these boards.** It runs every gate past the plane gate's error, and that path is only
  taken on a board with no open net and a plane failure. buck, c3_usb and node all have open nets, so the build never
  stops there on them.
- **Unranked gates still refuse on any change** (§12.8), and the plane area is read, not ranked. The build gates on none
  of it, and a commit that removes plane area while keeping the islands writes.
- **`check` and `kicad` are unchanged in kind.** `check` is the in-process quick look (its `needs_fill` list stands).
  `kicad` judges the session's own emitted board. Only the commit runs the build's verdict, on the build's board.
- **The multi-pad station tee is not implemented here** (as asked). Its open jumper is in every baseline and unchanged.

## 14. Round 3: the round-6 checker's four findings, fixed (2026-10-18)

The round-6 checker (`verify/trial6/indep/`, its verdict in the workflow journal) got four worse builds written or
mis-reported on fresh buck and node: a new 90 degree corner on a commit's own lines, hidden by a same-type swap in KiCad's
DRC counts (S1buck); a via in a passive's pad, which fab refuses, written three times (A1buck, A2buck, A3node); `route`
saying routed for a layer change with no via (S1buck-try1); and one GND reserve spot inside node's thermal land that
dropped every GND tap and thermal via (R1node). Logs for this section are under `verify/r3-tools/` (`cases/`, `tests/`,
`mutation/`, `provenance.txt`); every case is one fresh `pcbc tool` process per call on a fresh copy of the batch-built
board, with the checker's own call lists.

### 14.1 KiCad's DRC items are compared item by item (S1buck)

- `netcheck._item` gives each KiCad violation an identity: its severity and type, and the items it names, each by
  KiCad's description and position (`Track [EN] on B.Cu, length 1.6380 mm @ (16.600,7.000)`). A uuid is not used: a
  generated object's uuid follows its geometry, a core line's its line.
- `build.route_verdict` carries every item with its identity and the core lines whose objects it names
  (`out["drc_items"]`, beside the build record, not in it).
- `tool.judge` takes the commit's lines (`layout.core.py:N` in the candidate). An item the baseline has not that names an
  object of a commit line refuses, whatever the count. An item the baseline has not that names no core line is the
  router's copper moving, and the counts per type hold it as before. A gen line locked verbatim carries the baseline's
  item (same description, same position), so it is not new: K1buck (lock EN), K2c3 (lock BOOT, with c3_usb's 16
  track_angle items) and K3node (lock SDA) all write.
- Not item by item: KiCad's types that read a path rule's number (`MEASURED_TYPES`: length, skew, uncoupled length,
  gap, via count) and the canary. A shorter feedback path is a new `length_out_of_range` item too, and the canary fires
  on purpose wherever its net has copper (blinky's LED, a first version refused a move for it). Their gates rank the
  numbers (`MEASURES`), and their counts are ranked.
- An attribution build (the candidate without one group) numbers its lines otherwise, so it is judged against every
  core line; the item's key carries no line, so it is the same row in every build.
- KiCad reports S1buck's corner twice, with the same two tracks; the second is its own row (`#2`).

S1buck now: `commit` refuses, and nothing is written. The two facts are "KiCad DRC: layout.core.py:23,
layout.core.py:24: track_angle: Track angle (rule 'pcbc_geometry_angles' min angle 135.000°; actual 90.000°) [Track [EN]
on B.Cu, length 1.6380 mm] [Track [EN] on B.Cu, length 0.2340 mm] — a new item on this commit's lines ...", and each
goes only without EN's call t5 (three attribution builds). The count stays 2 against 2 and is not what refuses.

### 14.2 Every gate that can run with nets open runs, and every field is classified (A1buck, A2buck, A3node)

- **`build.fab_gates`** runs fab's gates that read the emitted board's text and nothing fab writes, at the route stage
  (inside `text_gates`, so the build, `pcbc tool check` and the commit all run them):
  - `via_in_pad_blockers`: a via inside or over a passive's or a mounting peg's pad, in fab's own words
    (`fab.blocker_line`);
  - `vias_on_no_via_nets` (E22);
  - `power_ampacity_failures` with `path_copper_failures` (pcbc's copper at its declared current, the pad necks);
  - the CPL's rotation (`cpl.board_rows`, with the board's own `components/`);
  - and it records fab's ledger `power_bottlenecks` (what each declared rail carries, and its verdict).
- Their facts are gate facts, so with nets open the build lists them under `also:` beside the open nets, and with every
  net routed the route stage fails on them where fab used to. On buck, c3_usb and node the batch gens are unchanged byte
  for byte; their gate facts gain the baseline facts these gates state already (buck: "VIN has no copper/plane for Path
  line 53's 1.36 A"; node: the same for VBUS at 1 A; c3_usb and node: U2's and U3's CPL rotation not registered).
- **One build moves from fab to the route stage.** Trial 2's committed buck file (`test_the_build_of_trial2s_committed_feedback_passes`)
  passed the route stage at 619f667, and fab then refused it: "5V Path line 48's link L1.2~C_OUT1.1: copper 0.16 mm on
  F.Cu ... < the 0.781 mm the link needs" (`verify/r3-tools/trial2-fab/`, built to fab with the 619f667 code). The route
  stage now states that same fact. The test asserts it, and asserts that the junction rule, gap 4's question, still
  holds.
- **`tool.FIELDS`** states, for every field of the build's record, its route step, the stages before it and fab's
  record, whether a commit ranks it, holds it unchanged, or only reports it, and why.
  `test_every_field_the_build_reports_is_ranked_must_not_change_or_reported` holds a real build's keys and fab's result
  keys (read from `fab_job`'s source) to the table, so a field the build adds fails there until it is classified.
- **Newly ranked** (`judge`):
  - fab's ledger per rail (`power`): carries less, or a lower verdict;
  - vias whose return is not served, and mispredicted ones (`returns`);
  - per net, segments off 0/45/90 degrees and micro segments (`bar`, the owner's 0/45/90 rule);
  - same-net slivers per net and layer (`slots`);
  - nets unrouted (`unrouted`), the property check's fails (`layout_check`), and the router (must not change).
- **Reported, with the reason in `FIELDS`**:
  - the board's rect: a Place move grows a derived outline on purpose (blinky's D1 by 0.5 mm grows it 2.7 mm, which a
    first version ranked and refused), and the preview states every edge the build moves;
  - pattern refusals: a refusal hands its link to the router, and a link nothing lays is ranked as open. A first version
    ranked them and refused blinky's `hop LED` finding no candidate beside the AI's own locked LED;
  - each pcbc rule's hit count: each hit is a KiCad DRC item, ranked by type and item by item, so the count repeated
    them (a first version said c3_usb's "pcbc_geometry_angles 26 against 16" beside "track_angle 26 against 16");
  - the plane area (the build gates on none; every track on a plane layer takes
  some), switch-node copper (decision 2), censuses and timings, the router's moves (one per open link, ranked as
  `unrouted`/`router_open`/`unconnected`), via-in-pad hits of an IC's own-net pad (filled and capped, fab accepts them),
  the stages before route (board.py's), and fab's own transcription checks (copper_equal, sidecars, exports).

A1buck, A2buck and A3node now refuse at `commit --dry` with fab's words: "via-in-pad on passives/mounting pegs, which JLC
Standard assembly cannot take: C_OUT2.2 [GND] via at (11.21,22.23) inside the pad (new ...)", C_IN1.2 "over its edge",
C_MCU.2 "inside the pad", each naming the via's line.

### 14.3 `route` lays a waypoint's layer change, and routed means joined (S1buck-try1)

- The search reached the waypoint on B.Cu with its layer change at the waypoint's own cell; `Router._rebuild` drops a
  one-point run, and the via with it. The leg then ended on F.Cu and the next began on B.Cu.
- `tool._leg_layers` puts the one-point run back when a leg does not start or end on the layer it was asked for, so
  `_runs_to_pieces` lays the search's via there. The batch router is not touched.
- `tool._apart` refuses any link whose own pieces do not join its two ends ("the copper the search laid does not join
  R_EN.2 to U1.5: its 6 pieces are 2 piece(s) of copper (...) (a pcbc router defect)"), so `routed: true` cannot again
  mean an open link.
- The checker's call now lays a via at (17.088,5.844), and `open_after` is 0.

### 14.4 A rule area asks no clearance (R1node)

- The cause was not in a pattern. `route_scene._pair_clashes` held a keepout item to the net's clearance to a no-net
  neighbour (0.2 mm on node). The tool's reserved spot already carries its via's clearance in its outline.
- So the tap stub of U1.49's corner pad, 0.146 mm from the spot, was refused at all 64 sites, and every router exit from
  that pad was refused too. GND was then unfinished, and the build withholds an unfinished net's copper: 53 segments and
  58 vias.
- KiCad's rule area is containment (`items_not_allowed`), as `free_intervals` already measured it, so a keepout now asks
  0 mm.
- buck, c3_usb, node and blinky build the same gens byte for byte (`ea9ecfd0`, `752290e0`, `51d9d7d8`, `f9e4796f`).
- R1node's preview now keeps every GND tap and the land's 12 barrels. The router goes round the spot (4 tracks and one
  barrel moved), and `commit --dry` finds nothing worse.
- The withholding itself (`drop_unfinished`) is the owner's "keep partly routed nets" decision. It belongs to another
  builder and is not changed here.

### 14.5 The checker's cases, driven again (`cases/`, `cases/summary.txt`, `cases/gens.txt`)

Each case ran on a fresh copy of the batch-built board (buck `ea9ecfd0`, c3_usb `752290e0`, node `51d9d7d8`, the
checker's gens), with the checker's call list, one fresh process per call (`cases/drive.py`, `cases/case.sh`).

| case | `commit --dry` | the BUILD after it |
|---|---|---|
| S1buck: SW re-routed, EN with a 90 degree corner | refused: two items on `layout.core.py:23, :24`, each cleared only without call t5 (3 groups, 3 attribution builds) | the batch gen, `ea9ecfd0`: nothing written |
| A1buck: via in C_OUT2.2 | refused: the via-in-pad fact, line 19 | `ea9ecfd0` |
| A2buck: via over C_IN1.2's edge | refused: "... over its edge" | `ea9ecfd0` |
| A3node: via in C_MCU.2 | refused: the via-in-pad fact, line 41 | `51d9d7d8` |
| K1buck: lock EN | written | `33ec9cbd` = the preview's (the checker's) |
| K2c3: lock BOOT | written | `21b36a61` = the preview's (the checker's) |
| K3node: lock SDA | written | `43085fa0` = the preview's (the checker's) |
| R1node: rip three barrels, reserve one spot | written (nothing worse) | `c8dab7e1` = the preview's; GND keeps all 59 vias |
| L1buck (S1buck-try1's route) | `route` lays the via at (17.088,5.844), `open_after` 0 | — |

**Latency.** These cases ran while the machine's load average was 23 to 36 on 8 cores, from other jobs. Trial 6 ran
unloaded, so the walls below are not comparable with §13.5's.

| case | preview | commit --dry | baseline (its verdict) | candidate verdict | attribution |
|---|---|---|---|---|---|
| S1buck | 53.3 s | 286.4 s | 39.8 s (10.3 s) | 8.6 s | 236.5 s, 3 builds |
| A1buck | 92.7 s | 54.9 s | 41.3 s (8.2 s) | 12.3 s | — |
| A2buck | 63.7 s | 78.7 s | 67.0 s (8.1 s) | 9.6 s | — |
| A3node | 225.2 s | 188.4 s | 163.7 s (29.6 s) | 22.3 s | — |
| K1buck | 83.5 s | 44.4 s | 33.0 s (9.8 s) | 10.6 s | — |
| K2c3 | 30.8 s | 33.4 s | 23.5 s (7.6 s) | 9.0 s | — |
| K3node | 231.4 s | 107.9 s | 95.1 s (11.3 s) | 11.9 s | — |
| R1node | 234.4 s | 199.2 s | 179.3 s (20.7 s) | 18.6 s | — |

`build.fab_gates` itself, timed on the batch boards (two runs each, load average 17 to 22): buck 0.26 and 0.10 s, c3_usb
0.74 and 0.51 s, node 1.22 and 0.77 s.

### 14.6 Tests and mutations (`tests/`, `mutation/`)

New tests:

| test | the checker's case |
|---|---|
| `test_a_waypoint_layer_change_lays_its_via_and_routed_means_joined` | S1buck-try1: the via is laid; with the layer fix undone, the route is refused, not called routed |
| `test_route_scene.py::test_a_rule_area_keeps_copper_out_of_itself_and_asks_no_clearance_around_it` | R1node's stub, 0.146 mm from the spot: not refused; a track over the spot: refused at 0 mm |
| `test_a_reserved_spot_inside_a_thermal_land_keeps_the_nets_taps_and_barrels` | R1node on node: the preview withholds nothing, GND keeps 59 vias and the land |
| `test_judge_compares_drc_items_by_identity_and_every_ledger_field` | S1buck's swap on synthetic verdicts; a lock carrying the baseline's item; a path rule's item and the canary; each new ledger field, worse and not worse |
| `test_commit_refuses_a_new_drc_item_on_its_lines_that_a_swap_hides_from_the_count` | S1buck on buck, end to end |
| `test_commit_refuses_a_via_in_a_passives_pad_which_fab_refuses` | A1buck on buck, end to end |
| `test_every_field_the_build_reports_is_ranked_must_not_change_or_reported` | every key of buck's build record and of fab's result is in `FIELDS` |

Changed tests:
- `test_commit_judges_kicads_fill_and_counts_on_buck` (T10buck): the DRC count fact is now one of several; the loop's
  90 degree corners are also item rows, each naming the loop's lines.
- `test_commit_names_the_lock_that_opens_cc2_and_breaks_usb_dp` (c3A): the six facts it pinned are unchanged and come
  first. Four further facts of the same Omit follow, each with the same cause; the test pins one of them, USB_DN's return lost at 2 vias against 0.
- `test_the_build_of_trial2s_committed_feedback_passes` now asserts fab's ampacity fact at the route stage (§14.2).

Results (load average 15 to 36 throughout):
- `tests/pytest-tool.txt` (at `a9ff4e5`): `test_tool.py` with KiCad, 54 passed and 2 failed. The two were the c3A and
  T10buck pins above, which were then changed. At `c55284e` both, with the two judge unit tests, pass
  (4 passed). The full file again at `39a7d10` (the last code commit): 56 passed, 1 h 3 min (`tests/pytest-tool-final.txt`).
- `tests/pytest-related.txt` (at `a9ff4e5`): `test_route_scene`, `test_build_blinky`, `test_thermal`, `test_stitch`,
  `test_patterns`, `test_pattern_chain`, `test_path_placement`, `test_route_verify_stitch`, `test_board_outline`,
  `test_route_relax`, `test_layout_roundtrip`, `test_ampacity`, `test_cpl` and `test_netcheck` with KiCad, 503 passed.

Mutations (`mutate.py`, one log per mutation, `-x` so the first failing test is named; `mutation/run*.txt`):

| mutation | caught by |
|---|---|
| R1 a waypoint leg's dropped layer change is not put back | `test_a_waypoint_layer_change_lays_its_via_and_routed_means_joined` |
| R2 `route` calls a link routed whether its copper joins its ends or not | the same |
| R3 a rule area is held to the net's clearance again | `test_a_rule_area_keeps_copper_out_of_itself...`; R3b: `test_a_reserved_spot_inside_a_thermal_land...` alone |
| R4 DRC items not compared item by item | `test_judge_compares_drc_items_by_identity_and_every_ledger_field` |
| R5 the route verdict carries no item identities | `test_commit_refuses_a_new_drc_item_on_its_lines...` |
| R6 an item's identity is its type only | the same |
| R7 fab's text gates do not run at the route stage | `test_commit_refuses_a_via_in_a_passives_pad_which_fab_refuses` |
| R8 via-in-pad blockers are not a route-stage gate | the same |
| R9 a field the build reports is left unclassified | `test_every_field_the_build_reports_is_ranked...` |
| R10 (malformed: `False and A or B` still compared the carries, MISSED as written) | — |
| R10a no rail of fab's ledger compared; R10b its carries not compared; R10c its verdict not compared | `test_judge_compares_drc_items...` (R10b and R10c with the two assertions added after R10) |
| R11 slivers, R14 off-45/micro, R15 returns, R16 a newly unrouted net, R17 the property check: not compared | `test_judge_compares_drc_items...` |
| R12 KiCad's path-rule items and the canary ranked item by item | the same |
| R13 the commit's lines are not what an item is checked against | `test_commit_refuses_a_new_drc_item_on_its_lines...` |

### 14.7 Facts for the lead, not changed here

- **An unfinished net's copper is still withheld whole** (`route_native.drop_unfinished`). R1node's 53 segments and 58
  vias went because one pad was left unroutable. The owner's "keep partly routed nets" decision is that change, and it
  belongs to another builder. The rule-area fix removes this case's cause, but not the cliff.
- **fab's gates now fail the route stage on a board with every net routed.** That is where fab failed before, with the
  same words. The only example board that completes, blinky, has none of these facts. The DS2 Addon was not built here.
- **The CPL gate's facts are baseline facts on c3_usb and node** (U2 C51118 and U3 C2687116 have no JLC footprint on
  disk). A commit cannot clear them, and they do not refuse it. They belong to the parts round's "JLC registration at
  part load".
- **Moves are judged by the build's gates, and their DRC items are not checked against the commit's lines.** A footprint
  is no core object, so an item on a moved part's pad is held by the counts per type only.
- **A refused multi-group commit is slow under load.** S1buck took 286 s, with 3 attribution builds at 63-102 s each,
  under load 25-36. The cost model of §13.7 stands.
- Not attempted: two different items of one type at one position (identity collision, counted by multiplicity); the
  `complete=True` path (no board here has every net routed and a plane failure).

## 15. Round 4: tools-r3 on dev-next (2026-10-19)

tools-r3 (`f496b2f`) merged onto dev-next `4a4f429` (dev, infra-r3, parts-r3 and r3-grid) as branch `tools-r4`. Logs:
`verify/r4-tools/` (`base-*.log` the merged tree's first run, `r3-*.log` the last, `scen/` the measured cases, `proof/`,
`fab/`, `mutation/`). Every build ran on a copy (`rsync --exclude layout` or pytest's tmp), with `pcbc.__file__` in the
worktree's `src/` (the first lines of every log).

### 15.1 The merge

The source conflicts (build, route_native, stitch, tool) are resolved as `r3b-tools-alone` (`93ae6d7`) resolved them:
dev-next's `src/` is `e1a577a`'s byte for byte. dev-next's three test-only commits after `e1a577a` merge into its tests
with no overlap. On the merged tree `test_tool` failed 23 and errored 2 of 56 (`base-*.log`), as the integrator found.

### 15.2 The grid rules in the session (`route_grid.seg_grid_failure`)

dev-next's route verdict fails every origin off the 0.05 mm grid, every segment off 0/45/90 degrees and every pad
entered off its axes (r3-grid). The session did not ask them: `via --from PAD` laid its stub straight from the pad's
centre at whatever angle the spot asked (c3_usb's `via 33.5375,6.9 --from C_3V3.2`, round 4's checker spot, is 5.587
degrees off on dev-next's placement and the commit's build failed on it), and `check` and `kicad` said nothing of a
lock the build then failed. Now one judge of a segment, `route_grid.seg_grid_failure`, is asked by `board_grid_failures`
(the build) and by every call's `_judge` (a call is refused with the build's words); `check` and `kicad` run
`board_grid_failures` on the session board, each failure named by its handle. `route.grid` is a classified build field
(ranked: its failures are gate facts). On the batch-built buck, c3_usb and node `check` states no grid fact, as the
builds state none.

### 15.3 What each test re-derivation keeps

| test | on 2446c83 | on dev-next 4a4f429 (measured) |
|---|---|---|
| blocked link, corridor | wall (10.1,6)-(10.1,19) between R1.2 and the Led()'s D1.2; blockers `[c5]` | wall at x 9.9 past the derived outline; blockers `[c5, keepout:FID3_mask, pad:R1.1, pad:D1.2]` (1bb93a8: a walled search names what holds the cells by its ends) |
| waypoint, Q3, reserved spot, commit shows the build | blinky's hop | the hop refuses LED on the example (0.37 mm pads, "no candidate"); these place D1 0.5 mm further (`HOP_D1`, 0.67 mm as the old 0.6), where the hop lays it |
| Omit tests | `D1.1` | `D1.2` (GND on the KT-0603R land) |
| station refusal | feed up x=19.12, link off the pad's bottom | feed along C_IN2.1's axis y=9.5, link turning 0.2 mm outside its left edge (`18.25,9.5`); the R-X4 fact unchanged |
| trial 2's file | built as committed | its 11 `Place(at=)` snapped to the grid the place stage now refuses them off (≤ 0.02 mm); the error still starts with fab's ampacity fact |
| EN waypoints | `16.6,7.0`, `17.088,5.844;17.088,8.638` | lattice points (`17.382,6.372`; `17.128,5.864;17.128,8.658`): off-lattice waypoints end in a sub-grid jog, a micro segment the commit refuses |
| S1buck swap | SW's corners for EN's | FB's 90 degree corner cut at 45 for EN's; track_angle 4 = 4 |
| T10buck loop | `20.6,5.9;...` | lattice loop `20.684,5.864;...`; the loop's via grows the derived outline 0.25 mm, which the first preview shows and the second does not |
| buckA, reservation edges, via-in-pad | 28.894/28.745 mm; x 29.12; one fact | 32.731/32.583 mm; x 29.20, spot 0.28 mm lower; the via also adds 2 track_angle items, a second fact of the same group |
| c3A | Omit of U1.50's tap | that Omit now lays a GND micro segment (a fact of its own, so the commit could never write); C_VBUS.2's tap stands in; R-X4, CC2 open, track_angle 20/18, all named by the hop's Omit; `CC2 is unrouted` the extra ledger |
| thermal | (11.8499,7.45), bare pad (12.25,7.85), 1.975 mm | (11.5999,7.2), (12,7.6), 1.97 mm; a free lattice site must stand 0.5 mm + EPS_MM hole to hole from every barrel (the first is 0.5001) |
| node | USB_DP and VBUS open; joint fact goes with the Omit | VBUS alone open; the via lock welds U2.5 so no tap is laid either way: the joint fact stays without either group, both named |

### 15.4 Session == build (`proof/`)

Each board a copy of its batch build, driven one fresh `pcbc tool` process per call (`proof/*.calls`), then `pcbc build
--upto route` and `proof.py` (check 3 now compares copper nodes: the preview's board is KiCad's save since trial 6):

| | buck | c3_usb | node |
|---|---|---|---|
| session | rip EN, route EN via `17.382,6.372@B.Cu`; rip FB, FB re-laid with its corner cut at 45 | Omit C_3V3.2's tap, its via 0.92 mm above the pad | rip T_OUT, route it; lock LED_A's g246 |
| `commit --dry` before a preview | not ok, says why | not ok | not ok |
| `commit` after the preview | wrote | wrote | wrote |
| the build | VIN open, as the batch | VBUS open, as the batch | VBUS open, as the batch |
| gen = preview gen, core = preview core | byte for byte (20,713 B) | byte for byte (78,736 B) | byte for byte (94,874 B) |
| segment / via / zone nodes, session vs build | 62 / 8 / 4 identical | 175 / 63 / 5 identical | 165 / 89 / 6 identical |
| copper objects, every field and uuid | 70 identical | 238 identical | 254 identical |

### 15.5 Facts for the lead, not changed here

- `thermal.via_in_pad` (a via in an IC's own pad) and a plane's `area_mm2` stay reported, not ranked, as tools-r3
  classified them; `test_examples_fab` pins via-in-pad at 0 on the complete boards. Ranking either is a policy change.
- The router's lattice holds waypoints (on buck its points are 0.254 mm apart: x 16.874, 17.128, ... 20.684): a waypoint
  off it gets a sub-grid jog, which KiCad flags as a short segment. The tool does not snap a waypoint.
- A derived outline grows round a core via near an edge (T10buck's loop: 0.25 mm), and the first preview says so.

## 16. Round 5: r4-held made ready to merge (2026-10-20)

tools-r4 merged onto dev-next (r4-held `cf3d56f`) failed four `test_tool` cases on router-r4's boards, and r4's refuter
found two defects on it. Branch `tools-r5` from `cf3d56f`. Logs: `verify/r5-tools/` (`base-*.log` the scratch batch
builds, `w-repeat-*.log`, `o1buck.log`, `blinky-move-*.log`, `therm2-sites.log`, `node-roles.log`, `c3a-A5.log`, `t-*.log`
the test runs, `mutation/`). Every build ran on a copy (`rsync --exclude layout` or pytest's tmp), with `pcbc.__file__`
in the worktree's `src/` (the first line of every log).

### 16.1 A commit may not grow the board

r4's refuter, O1buck: `via 15,25.5 --net GND` (0.54 mm past buck's drawn bottom edge; the call is judged against the
routing box, bottom 26.23), preview, commit. The build grew Edge.Cuts' bottom 24.96 -> 26.45 (+1.49 mm, 545 -> 585 mm2,
the router laying GND copper to reach the via) and the commit wrote it with ok:true: the board's rect was `reported`,
for a reason (Place lines move parts on purpose) that a lock does not have.

- `verdict_profile` carries the routing box (`outline_box`, a derived outline's R) beside the fitted rect (`outline`);
  `judge` makes one row per side further out than the baseline's by more than 1e-3 mm (`_outline_rows`). One row per
  side, so a build without each group names the lines that move that side.
- A commit with Place lines may grow the board as far as the build of its moves alone does (`excused_outline_rows`:
  the candidate's side inside the rect holding the baseline's and the moves-only build's). That is one more build, run
  only when a side grew and the commit has a move; a commit of moves alone is its own. The excused rows are reported
  as `outline_grown_by_moves`.
- A first version excused a growth whose attributed causes were moves alone. blinky's D1 moved 0,2 with its LED re-routed
  defeats it: the move and the lock following it each grow the bottom 2.7 mm, so a build without either still grows
  and no one group is the cause; and two independent locks plus a token move would have been excused the same way.
- Measured: O1buck now refuses with the outline's bottom +1.49 mm and the routing box's +0.22 mm, named by the via's
  call (`o1buck.log`). blinky's D1 by 0,2 alone writes, its bottom +2.7 mm reported as the moves' (`blinky-move-A.log`);
  with LED re-routed the growth is excused and the commit refuses only on its two new track_angle items (`-B`); with a
  GND via near the east side the east +0.35 mm refuses, named by the via's call alone (`-C`).
- `route.outline` and `build.outline` are ranked in `FIELDS`; `fab.outline_rect` stays reported (the route stage's).

### 16.2 A repeated waypoint is refused

r4's refuter, R1buck: `route EN --waypoints "17.382,6.372@B.Cu;17.382,6.372@B.Cu"` exited 1 with a traceback
(`arrive = runs[-1][0]`, IndexError): the search returns no run for a leg of no length. `waypoint_repeats` refuses
consecutive waypoints closer than 1e-4 mm on any layers, naming them ("waypoints 1 and 2 are the same point
(17.382,6.372) ... give the point once"); with F.Cu then B.Cu at one point the search had looped away and back to change
layer elsewhere, a 0.11 mm leg (`w-repeat-before.log`). Behind it, a leg the search lays no copper for is a refusal
naming the leg. A point given twice but not one after the other is two legs of copper, as before.

### 16.3 The four cases re-derived on router-r4's boards

| test | on r4-held | re-derived (measured on `cf3d56f`'s batch builds) |
|---|---|---|
| c3A, now `..._names_the_omit_that_opens_nets_and_worsens_the_usb_pair` | `Omit('hop', 'J1.B5')`: the batch lays no hop there (CC2 routed), so the Omit keeps nothing out and is refused as such | the board's one hop, J1.A5's on CC1 (g149-g151). Its Omit: 13 worse facts (3V3 unrouted with R_EN.1 apart, GND cut in two on B.Cu, the USB pair 80.41 mm uncoupled against 46.95, slivers on EN and USB_DN, a BOOT micro segment, ...), every one gone in the build without the hop's Omit, which has nothing worse; one also without the C_3V3.2 via. Released, the commit writes (`c3a-A5.log`, 74 min under load) |
| thermal via omitted or moved | the first free lattice site (13.58,9.1799), pad 9's, which LED's B.Cu track g217 passes at 0.1881 mm of 0.2 | the first free site the via call also accepts, (10.4301,5.2299) (`therm2-sites.log`) |
| thermal land left bare | the batch's land served | it is bare already: pad 9, the same LED track (8.99 C, `bare`). The centre pad's Omit leaves a second pad bare: a new fact naming (13.98,9.58) and (12,7.6), one barrel fewer, the baseline's one-pad fact cleared. The whole-array Omit is bare -> none (was served -> none); the build fails on it as before |
| reserved spot inside node's land | g98 the corner barrel, g207/g211 its router links; VBUS open | g98 still; the links are g214/g218 (g207/g211 are taps elsewhere); USB_DN open; 59 GND vias as the batch (`node-roles.log`) |

### 16.4 Tests and mutations

New: `test_a_repeated_waypoint_is_refused_with_a_fact` (blinky, fast; the empty-leg guard behind it), the refuter's
own points added to `test_a_waypoint_layer_change_lays_its_via_and_routed_means_joined` (buck),
`test_judge_ranks_the_board_growing_and_excuses_only_a_moves` (unit), `test_a_commit_that_grows_the_board_is_refused`
(buck, O1buck), `test_a_move_grows_the_board_as_far_as_the_moves_alone_and_a_lock_no_further` (blinky). Re-pinned: the
judge-identity unit test's `outline:top` (4.89 -> 4.5) is worse now; it was not compared.

Mutations (`mutation/mutate.py`, each on its own rsync copy with `pcbc` loaded from it, `results.jsonl`):

| | mutation | caught by |
|---|---|---|
| W1 | consecutive repeated waypoints not refused | the repeated-waypoint test; on buck the guard behind it refuses instead (leg 2 of 3) |
| W2 | a leg with no copper not refused | the repeated-waypoint test (IndexError) |
| O1, O1b | no row for a grown board | the unit test, the moves test; O1b: buck's commit writes ok:true again |
| O2 | left/top measured as right/bottom | the unit test |
| O3 | a commit with a move excused every growth | the unit test, the moves test |
| O4 | the moves-only build keeps the locks | the moves test |
| O5 | no routing box in the verdict | the buck growth test |
| T1 | a lock on a free site does not stand in for the array's last | the thermal move test, at the re-derived site |
| B5, B7, R3b | r4's, on the re-derived c3A, bare-land and node tests | see `results.jsonl` |

### 16.5 Facts for the lead, not changed here

- The session still judges a call against the routing box, not Edge.Cuts: `via 15,25.5` on buck is accepted, the
  preview shows the edge it moves (`edges`), and the commit refuses it now. A call-time refusal past the drawn edge
  would be a second judge of the same rule.
- blinky-move-C's lone GND via (no plane to weld to) is a `via_dangling` the build states as "a pcbc defect" (the
  route stage joined its free end and a later step left it open). The commit refuses it as a new item on its line; the
  build-side cause is not looked at here.
- A move and a lock that both grow one side: the moves-only build decides, so a lock that follows a move is excused
  as far as the move alone grows the board, and no further.

## 17. Round 6: `draw`, the build switches and the trial's journal (2026-10-24, audit D12)

The router trial (`docs/audit-engines.md` §3, `docs/router-decision.md`) asks whether the AI needs pcbc's routing
search at all. Owner, 2026-10-24 (`docs/direction.md` §0.4b): *"it should draw onto points not throw error, in my mind
this is the router the AI uses and the snapping is a guide."* This round builds the three things the trial needs: the
AI's router (`draw`), a build that lays no searched copper (`--router off`, and `--patterns off` for arm B2), and the
cost of every call in the journal. Branch `tool-draw` from dev-next `8a6d1cc`. Logs: `verify/r6-draw/` (`mutation/`,
`journals/`, `tests/`). Every run below was on a scratch copy (`rsync -a --exclude layout` or pytest's tmp) with
`pcbc.__file__` in this worktree's `src/`.

### 17.1 The CLI

```
pcbc tool open  B [--from gen|core] [--router on|off] [--patterns on|off]
pcbc tool draw  B NET --pts "x,y;x,y@B.Cu;..." [--pts ...] [--layer L] [--width W] [--link NET:A->B]
                      [--vias-max N] [--via-size D] [--via-drill d] [--dry]
pcbc tool draw  B --pair P,N --pts "x,y;..." [--layer L] [--dry]       (round 7, §17.7.4: the pair's centreline)
pcbc build      B [--upto STAGE] [--router on|off] [--patterns on|off]
PCBC_TOOL_TOKENS='{"input": N, "output": M}'   (or PCBC_TOOL_TOKENS=@usage.json) on any `pcbc tool` call
```

Arm A is a session opened as before. Arm B1 is `open --router off`, arm B2 `open --router off --patterns off`; the
trial's prompt bans `route` and `blockers` in arm B (nothing in the code does, §17.3), and the build after the commit is
`pcbc build --upto route --router off` (with `--patterns off` for B2).

### 17.2 `draw` (`src/pcbc/tool_draw.py`)

One call draws one net: one polyline per `--pts` (repeatable; `|` also separates polylines), each a list of `x,y`
points. Every polyline starts on `--layer` (default: the first layer the copper may use), or on `L` when it is written
`L:x,y;...`. A point written `x,y@L` changes the copper's layer to L there.

**The guide (never an error for where a point is).** Every point that moves is a fact of the result (`snapped`, and
`moved` with the point's number, where it was given, where it went, how far and onto what), and so is every corner draw
puts in (`corners`):

1. A point inside a pad of the net, on a layer the copper uses there, goes to the pad's centre (`route_grid.entry_pads`:
   a custom pad's inner anchor is not a pad anyone enters); inside a via of the net, to the via's centre; any other point
   to the nearest point of the 0.05 mm grid. All of it on integer nanometres.
2. Every leg is made exactly 0, 45 or 90 degrees, and a leg out of or into a pad of the net runs along a pad axis
   through the pad's centre, its jog outside the pad (the judge's own rule, `route_grid.entry_breach`). Draw puts in the
   corner whose turns are gentlest (an octile corner; at a pad, an axis stub out past the pad's copper on a grid line,
   or a Z of two 45 degree turns between two pads). Where every such corner would leave a leg under the 0.2 mm minimum
   segment (`MICRO_MM`, KiCad's `track_segment_length` and pcbc's own rule), a point that is not a centre moves instead:
   onto the nearest 0/45/90 ray from the point before it, or, when the point after it is a pad's centre off the grid
   (R1.2 at x 9.46), back along the leg before it to where a 0/45/90 leg reaches that pad along its axis. So a pad
   centre half a grid step off a grid line is reached without a sub-grid jog.
3. Consecutive points that land on one point become one (a layer change between them is kept), and a point lying
   straight on between its neighbours is dropped (the same copper in fewer segments).
4. A layer change places the net's via, or, when the link's physics has a via group (`ViaGroup`, count > 1), the group:
   a flow-through line of barrels at the compiled pitch (stretched to whole nanometres; the barrel count re-asked of the
   lumped model, `stackup.via_group`, at the pitch the line gets, as `Router._group_plan` does) with a landing on both
   layers, laid along the leg leaving the point, or back along the leg arriving when the leaving one is shorter than the
   line. A point whose legs are both shorter than the line is refused, naming the line's length and the legs'.

Measured on blinky (`tests/test_tool_draw.py`, LED drawn over the top of its pads):

```
draw blinky.py LED --pts "10.53,12.52;10.5,12.0;10.17,11.67;9.46,12.0;9.46,12.5"
polyline 1 point 1 (10.53,12.52) moved 0.0361 mm to (10.5,12.5): onto pad D1.1's centre
polyline 1 point 3 (10.17,11.67) moved 0.0283 mm to (10.15,11.65): onto the 0.05 mm grid
polyline 1 point 4 (9.46,12) moved 0.0100 mm to (9.46,11.99): onto the 0.05 mm grid, then along the leg from (9.8,11.65)
  to where a 0/45/90 leg reaches R1.2: the leg from (9.45,12) ran 1.146 deg off 0/45/90, and a corner on it would leave
  a leg under 0.2 mm
polyline 1: the leg from (10.15,11.65) to (9.45,12) ran 18.435 deg off 0/45/90; corner at (9.8,11.65) makes every leg 0/45/90
-> (10.5,12.5) (10.5,12) (10.15,11.65) (9.8,11.65) (9.46,11.99) (9.46,12.5) on F.Cu at 0.16 mm; open 1 -> 0
```

**The physics.** The link is `--link NET:A->B` (a station link either way round, or a tee lead's key), or, when the
call's first and last points are the two stations of one of the net's links, that link (`link_from` says which). Its
physics (`route_native.link_physics`: per-layer width, clearance, via, via group, junction rule) is what the copper is
laid at and judged by; without a link it is the net's. `--width`, `--vias-max`, `--via-size` and `--via-drill` only
tighten it (`tool.narrow`): a narrower width, a layer the link may not use (`--layer`/`@L`), more vias than the budget, a
smaller via, or a layer change on copper that allows no via is a fact, never clamped. On a fielded or through-path net
the pieces carry the link's key, as the router's do.

**The judge** is `route`'s (`tool._judge`): every clearance rule of `route_scene.clashes` against the session board,
the grid rules (`route_grid.seg_grid_failure`), the link's junction rule, and the build's path gates on the net (the
facts the copper adds). The vias are counted against the budget as `route` spends it (`via_budget.left`). A refusal
exits 1 with `{"ok": false, "facts": ["the snapped copper is not legal on the session board", <each clash>]}`, the
snaps and the pieces it would have laid, and lays nothing. On success the pieces join the session as `t<n>.<k>` locks
(`commit` writes them), copper laid over the net's own is merged (`merge_net`), and the result lists the net's open
links before and after (`open_before`/`open_after`, `open_links_before`/`open_links_after`, `closed`). `--dry` judges
and lays nothing.

Measured on buck `--from core` (VIN, Path line 53: 1.36 A, a 2-barrel group at 1.3 mm pitch, 0.541 mm landing):
`draw buck.py VIN --layer B.Cu --pts "4.8,8.3;4.8,11.6;20.6,11.6@F.Cu;18.95,9.5"` takes the link `J_IN.1~C_IN2.1`
from its end pads, lays B.Cu at 0.541 mm and F.Cu at 0.459 mm, puts the group back along the B.Cu leg (the F.Cu leg
leaving the point is shorter than the 1.3 mm line): barrels 0.8/0.4 at (19.3,11.6) and (20.6,11.6) with a 0.541 mm
landing on both layers, enters C_IN2.1 from below through an axis stub at (18.95,10.3), and closes the link (VIN 4 open
links -> 3).

### 17.3 The build switches (`route_native.build_switches`)

- **`--router off`**: the route stage runs no search. The patterns run as before (pre, post, final); after the last of
  them every link still open (`route_native.open_link_order`, the order `pcbc tool state` lists, which `tool.open_list`
  now calls; then any pad the order leaves apart, such as a tee's lead pads, nearest pair first) is a `Failed` record
  with `searched=False` (`unsearched_links`), so the net is unrouted and each open link is a stated fact:
  `LED: D1.1 (10.5,12.5) -> R1.2 (9.46,12.5) is open: the router is off (--router off, PCBC_ROUTER=off): the route
  stage lays no searched copper, so only layout.core.py's lines (pcbc tool draw) and the pattern copper join a link.
  Its copper is held to 0.16 mm on F.Cu, 0.16 mm on B.Cu + 0.16 mm clearance.` No promotion round runs (there is no
  order to promote), the pairs are not laid as one object, and a free end of a core line that nothing joins is
  recorded as not joined for that reason (`core_end_states` names its line, not "a pcbc defect").
- **`--patterns off`**: `route_stage(patterns=False)`, the switch that already existed for measurement: no taps, hops,
  chains, stitching or thermal arrays, and no fanout escapes (fanout runs with the patterns). Plane pours are still
  drawn.
- **One mechanism, recorded.** `pcbc build --router off` sets `PCBC_ROUTER=off` for the build (`on` unsets it; no flag
  leaves the environment's), and the route stage reads it (`build_switches`, refusing a value that is neither on nor
  off). The route stage's trace records every `PCBC_*` variable it reads, so the stamp holds the switch, and a build
  with another setting is stale: after `pcbc build --router off`, a plain `pcbc build` says "the environment changed
  since the route stage read it: PCBC_ROUTER was 'off', now unset" and routes again. The route step reports
  `switches`, a must-not-change field of the commit's verdict.
- **The session runs every build with its switches.** `pcbc tool open --router off` records them (`State.switches`; a
  flag over the environment's), and every later call runs inside them (`tool.switch_env`), so `preview`, the commit's
  baseline and candidate builds and its attribution builds are all router-off: a draw-only session is not secretly
  router-assisted. `open --from gen` checks the last build's stamp under them, so a gen built with the router off opens
  only in a session opened with it off. `state`, `open` and every journal line show the switches.
- **Nothing is forbidden silently.** `route` and `blockers` still answer in a router-off session (the trial's prompt
  bans them for arm B); their results carry `switches` and a `switch_note` saying that the call is pcbc's router search
  all the same.
- **The canary does not count against a commit.** The canary rule (`dru.py` E.17) fires on purpose, on one net, once
  that net has copper. With the router off the baseline leaves every net open, so the first commit that drew the
  canary net (blinky's LED) was refused for "1 warning item(s) of type length_out_of_range". `verdict_profile` now
  leaves the canary's item out of `drc` and `drc_items` (reported as `canary`); its silence stays the gate's own fact.

Measured, blinky (`test_the_session_is_the_build_after_a_commit_with_the_router_off`, and by hand on a scratch copy):
`open --from core --router off`, `draw LED ...` (above), `commit` (refused once: the build lays GND's tap the session
had not shown; then written, 21 s under load), `pcbc build --upto route --router off`: ok, nothing unrouted, the route
step's `switches` `{"router": "off", "patterns": "on"}`, `routed/layout.gen.py` equal to `tool/preview/layout.gen.py`
byte for byte, every copper object of the session board equal to the build's, the stamp's traced env
`PCBC_ROUTER: "off"`, `PCBC_PATTERNS: null`.

### 17.4 The journal

Every line now carries, beside `wall_s`, `cpu_s` (the tool process's CPU for the call), `cpu_children_s` (the CPU of
the programs it ran that ended during the call: kicad-cli, ngspice), the session's `switches`, and `tokens`: the
session's token counts as `PCBC_TOOL_TOKENS` gives them when the call runs (a JSON object, or `@file` holding one;
pcbc cannot see the agent's usage, so the trial's harness sets it from the agent's records). A value that is not a
JSON object is recorded as `{"unread": ..., "why": ...}`; the call is never refused for it. `open` appends to the
journal and never empties it (each line names its session), as since trial 2. Every result also carries `cpu_s`.

**Nothing the batch generated moved** (`batch/`): blinky and buck built with dev-next `8a6d1cc`'s source (`git archive`)
and with this branch's, both with the switches unset, write a byte-identical `layout.gen.py` and leave the same nets
open (buck: VIN). With the router on, the route stage takes the path it took before; `open_link_order` is
`tool.open_list`'s loop moved into `route_native`, unchanged.

**Cost per call, measured** (`journals/`, load average 15-60 from other workflows): `draw` 0.56 s wall / 0.37 s CPU on
blinky, 0.38-0.49 s / 0.34-0.45 s on buck; a router-off `commit` on blinky 20.6 s wall, 0.87 s CPU in the tool and
59.3 s in KiCad (`cpu_children_s`, its DRC runs threaded).

### 17.5 Tests and mutations (`tests/test_tool_draw.py`)

| test | pins |
|---|---|
| `test_draw_snaps_an_off_angle_point_and_reports_it` | each moved point, by how much and onto what; the corner on the 18 degree leg; the back-step onto R1.2's axis; every segment exactly 0/45/90 and passing `seg_grid_failure`; LED closed; the pieces are locks |
| `test_draw_never_refuses_a_point_for_where_it_is` | a diagonal pad exit gets an axis stub; `--dry` lays nothing; `parse_pts`; `project` |
| `test_draw_through_a_clearance_violation_is_refused_with_the_fact` | the judge's fact (D1.2 [GND], 0.17 mm of 0.2 mm), nothing laid, snaps still said; a narrower width and a foreign layer refused |
| `test_a_layer_change_places_the_right_via_or_via_group` | blinky: two class vias 0.5/0.3, `--vias-max 1` refused; buck VIN: the link from the end pads, the 2-barrel group (barrels, pitch, landings on both layers), per-layer widths, VIN 4 -> 3 open |
| `test_arm_b_forbids_nothing_silently` | a router-off, patterns-off session: its preview lays no LED copper and no taps and states LED open with the router-off fact; `route` and `blockers` answer and say the switches; the journal carries them; the same board's router-on preview lays LED and the taps |
| `test_a_build_switch_is_read_once_and_a_bad_value_is_refused` | `build_switches`: unset is on, OFF is off, any other value refused |
| `test_the_journal_records_wall_cpu_and_tokens_and_open_keeps_it` | wall, CPU, children's CPU, switches and tokens (JSON, `@file`, unreadable) per line; `open` keeps the journal |
| `test_judge_holds_the_build_switches_unchanged` | a candidate built with other switches is refused |
| `test_the_session_is_the_build_after_a_commit_with_the_router_off` (kicad) | arm B end to end: commit (the canary not counted), `pcbc build --router off` equal to the session, the stamp's switch, a plain build stale |

Every mutation below runs on its own rsync copy of the worktree with `pcbc` loaded from it (`mutation/mutate.py`; each
row's `pcbc` path is in `mutation/results.jsonl`), and is caught by the test named:

| | mutation | caught by |
|---|---|---|
| D1 | no grid snap | `test_draw_snaps_an_off_angle_point_and_reports_it` |
| D2 | a move not reported | `test_draw_snaps_an_off_angle_point_and_reports_it` |
| D3 | legs not made 0/45/90 | `test_draw_snaps_an_off_angle_point_and_reports_it` |
| D4 | pad entries not straightened | `test_draw_never_refuses_a_point_for_where_it_is` |
| D5 | draw not judged | `test_draw_through_a_clearance_violation_is_refused_with_the_fact` |
| D6 | no via group | `test_a_layer_change_places_the_right_via_or_via_group` |
| D7 | no link from the end pads | `test_a_layer_change_places_the_right_via_or_via_group` |
| D8 | via budget not enforced | `test_a_layer_change_places_the_right_via_or_via_group` |
| D9 | a width that loosens is taken | `test_draw_through_a_clearance_violation_is_refused_with_the_fact` |
| D10 | no back-step onto a pad's axis | `test_draw_snaps_an_off_angle_point_and_reports_it` |
| R1 | router off ignored by the route stage | `test_arm_b_forbids_nothing_silently` |
| R2 | the session's switches not applied to its builds | `test_arm_b_forbids_nothing_silently` |
| R3 | patterns off ignored | `test_arm_b_forbids_nothing_silently` |
| R4 | open ignores --router | `test_arm_b_forbids_nothing_silently` |
| R5 | router-off links not stated | `test_arm_b_forbids_nothing_silently` |
| R6 | router-off fact worded as a failed search | `test_arm_b_forbids_nothing_silently` |
| R7 | a bad switch value read as on | `test_a_build_switch_is_read_once_and_a_bad_value_is_refused` |
| J1 | no CPU time in the journal | `test_the_journal_records_wall_cpu_and_tokens_and_open_keeps_it` |
| J2 | open empties the journal | `test_the_journal_records_wall_cpu_and_tokens_and_open_keeps_it` |
| J3 | tokens not recorded | `test_the_journal_records_wall_cpu_and_tokens_and_open_keeps_it` |
| V1 | the judge does not hold the switches | `test_judge_holds_the_build_switches_unchanged` |
| K1 | the canary's DRC item counted against a commit | `test_the_session_is_the_build_after_a_commit_with_the_router_off` |
| K2 | pcbc build --router off sets nothing | `test_the_session_is_the_build_after_a_commit_with_the_router_off` |

All 23 are caught, each at the assertion its row names (the first `E` line of each run is in `results.jsonl`).

### 17.6 Facts for the lead (closed in round 7 but one)

Round 6 left six facts here. The owner's decision (`docs/direction.md` §0.4b, "snapping is a guide": draw fixes the
geometry and reports what it changed, and does not leave fixable geometry for the commit to refuse) closed five in
round 7 (§17.7): the pad neck (§17.7.1), a via in a pad (§17.7.2), the AI's 90 degree corners (§17.7.3), a pair drawn
as two calls (§17.7.4) and `--from gen` after a router-off build needing `--router off` again (§17.7.5). One stays:

- **The router-off order is the tool's.** `unsearched_links` states the links `open_link_order` lists (path links,
  then Kruskal), plus any pad left apart. A net whose pads a lock joins only partly is stated by the components it
  leaves, so the facts name links the AI may draw differently.

### 17.7 Round 7: draw fixes what the commit would refuse (2026-10-24)

Branch `tool-draw`, on round 6 (`33e6de5`). Logs: `verify/r7-draw/` (`tests/`, `mutation/`). Every run on a scratch copy
(pytest's tmp, or `rsync -a --exclude layout` under the scratchpad) with `pcbc.__file__` in this worktree's `src/` (or
in the mutation's own copy). After step 3 of §17.2 a call now runs, in order: the 45 degree turns (§17.7.3), the vias
out of pads (§17.7.2, then the turns again for a corner a moved via left), the via groups, the necks (§17.7.1), and the
judge. Every change is a fact in `snapped` (with the points' moves and draw's corners) and a row in `chamfers`,
`vias_moved` or `necks`. Cost per call, measured (journals of the scratch sessions, load average 90-130): `draw`
0.5-0.9 s CPU on blinky, buck and the neck fixture, `draw --pair` 1.1 s; 1.7-6.8 s wall.

#### 17.7.1 The pad neck (`tool_draw.neck_legs`, decision 1)

As the router applies decision 1 (`route_cost.Router._neck_ends`: a full-width route first, a neck only when there is
none): where a leg of a path's link leaves or enters one of the link's station pads that is narrower across the leg
than the link's width on its layer, and the leg at full width is not legal (`seg_bad`: a clearance, the grid rules, the
junction rule), the leg runs at the pad's own width (floored to 0.1 um, as the router) from the pad's centre for the
shortest whole `NECK_STEP_MM` (0.1 mm) past the pad's edge that makes both pieces legal, at most `PAD_NECK_MAX_MM`
(1 mm), and on at full width; a leg no longer than that which goes on into more copper (the next leg, a via or a
group's barrel) is the neck whole. Decision 1's third ending, a pour, is not one draw lays. A full-width leg that is
legal gets no neck, whatever the pad's width. The fact names the neck as the build's report does and says why:
`polyline 1: neck at R1.1 on F.Cu: 0.64 mm wide (R1.1 is 0.64 mm across) for 0.4 mm past its edge, into full-width
copper (decision 1, at most 1 mm); at the link's 2.276 mm the leg out of R1.1 is not legal: copper against R1.2 [GND]
at (8.51,10): -0.388 mm of 0.2 mm (class Power)`.

Measured on the decision-1 fixture (`tests/fixtures/d14/neck.py`: a 3 A path, 2.276 mm, out of an 0402 pad 0.48 mm from
R1.2 [GND]): `draw neck.py PWR --pts "7.49,10;5,10;5,5;20.5,5;20.5,10"` lays the router's own neck, (7.49,10)-(6.82,10)
at 0.64 mm (`test_the_router_leaves_a_pad_narrower_than_its_path_through_a_neck`), and the build's neck rule
(`route_verify.pad_necks` on the session board) lists it and refuses nothing. R2.1, 1.75 mm across against 2.276 mm, is
entered at full width, which is legal there; at 2 A (1.09 mm) R1.1 gets no neck either.

#### 17.7.2 A layer change in a pad (`tool_draw.move_changes`)

A via (or any barrel of a via group) in or against an SMD pad of its own net (nearer than the board's clearance floor:
the router's `via_legal`, and fab refuses via-in-pad) moves along a leg, a grid step at a time, to the nearest spot
where all of it is legal (`change_bad`: `via_bad` for each barrel, `seg_bad` for each landing; a spot that leaves no leg
under 0.2 mm first). Along the leg leaving the change, the copper runs on the arriving layer to the new spot; back along
the leg arriving, on the leaving layer from it. At a pad's centre only the leg that keeps the pad joined is used (the
leaving leg when the pad is on the arriving layer, the arriving leg when it is on the leaving layer). No legal spot on
those legs refuses the call with that fact; the judge also holds any via left in an SMD pad of its net (a backstop: the
move refuses first). A layer change at a through-hole pad of the net that is on both layers places no via: the pad's
barrel joins the layers, as the router reaches such a pad on either layer.

Measured: blinky `LED --pts "10.5,12.5@B.Cu;12.0,12.5;12.0,13.5;9.46,13.5;9.46,12.5@F.Cu"` (both changes written inside
the LED's pads) moves D1.1's via 0.8 mm along the leaving leg to (11.3,12.5) and R1.2's 0.85 mm back along the arriving
leg to (9.46,13.35), each pad joined on F.Cu; the neck fixture's 3 A link with its change in R2.1 moves the 4-barrel
group 1.45 mm out to (20.5375,8.55), every barrel clear; buck `VIN --layer B.Cu --pts "4.8,8.3@F.Cu;..."` changes layer
inside J_IN.1 with no via.

#### 17.7.3 45 degree turns (`tool_draw.cut_corners`)

KiCad's `track_angle` rule (`dru.py` `pcbc_geometry_angles`, `(min 135)` between two connected segments) makes every
turn of 90 degrees or more a DRC item, which the commit's verdict refuses. Draw cuts each such turn (on one layer, at a
vertex that is not a pad's or a via's centre) into 45 degree turns (`cut_corner`: one leg per direction between the two,
two turns for 90 degrees, three for 135): the smallest cut, in grid steps, that leaves no leg under 0.2 mm and is legal
(`seg_bad`, the grid rules included, so a cut never enters a pad off its axes). Where no such cut fits, because a
pad's stub is only a grid step longer than the pad, the leg beyond the corner moves out parallel to itself, a grid step
at a time up to 0.5 mm, until one does (the leg past it takes up the move); else the smallest legal cut with a leg under
0.2 mm, said; no legal cut refuses the call with the corner, its turn and the smallest cut's fact. A layer change with a
via group at such a corner is cut too: the group's landing runs along one leg, so on the other leg's layer the landing
and that leg would meet at the corner; the change goes to the cut's end on the leg its group lies along (`cut_group_change`).

Measured: blinky `LED --pts "10.5,12.5;10.0,12.0;9.46,12.5"` (round 6 laid two 90 degree stub turns) cuts both; at
D1.1, whose stub ends 0.1 mm past the pad, the run moves 0.05 mm north first, so both cuts are 0.15 mm with no short leg
and no note. `LED_VIAS`' B.Cu corner at (11.4,13.3) is cut to (11.4,13.15)-(11.25,13.3); the neck fixture's change at
(4,10) goes to (4,9.85), its group back along the arriving leg.

#### 17.7.4 A pair as one object (`tool_draw.cmd_draw_pair`)

`draw B --pair P,N --pts "x,y;..."`: the one polyline is the pair's centreline. It is snapped onto the grid and made
0/45/90 as any polyline (each move a fact; the centreline is not copper, so no pad's centre snaps it), and its turns
are cut to 45 degrees where both halves stay legal, a cut long enough that the inner half keeps no leg under 0.2 mm (its
legs are shorter by the pitch times tan 22.5 degrees). The halves are its offsets at the compiled pitch
(`route_pair.pair_pitch`: the pair width plus the larger of the compiled gap and the table's clearance between the
nets, as `route_pair_link`), so they run parallel and coupled by construction. Each half joins, at each end, its net's
pad nearest that end of the centreline: the half is cut back where it meets the board (`route_pair._trim`), and
`join_paths` ranks the ways from the pad's centre to the cut end (an axis stub out of each side, one to eight grid steps
past the copper, then an octile corner) by the grid rules, short legs and turns, and takes the first that is legal on a
board holding the partner half; further back a step at a time when none is (`route_pair`'s own loop). The joins' turns
are cut to 45 degrees. One layer, no via (a via in a pair is two vias and a change of reference: `route_pair`'s rule);
`--width`, `--link` and the via options are refused. Each half is judged by `route`'s judge with the other half on the
board; both are laid as locks of their nets, and the result lists both nets' open links before and after, the stations,
the pitch, the halves and the coupled length.

Measured on the pair-gate fixture (`tests/fixtures/pair/pair.py`, D_P/D_N 4 mm apart at each end):
`draw pair.py --pair D_P,D_N --pts "6.52,8.52;20,8.5;20,13;32.5,13"`: pitch 0.2824 mm (0.127 + 0.1554), the centreline's
two corners cut 0.25 mm, 30.2 mm coupled, both links closed, every turn 45 degrees. With the centreline at y 5, the best
way out of R2.1 (straight north) passes R1.1 [D_P]; the join takes the next legal way. `route --pair` does not lay
c3_usb's first pair link (its halves cross to land, `route_pair.WHY`); draw lays whatever centreline the AI gives that
lands legally, and says so when the halves would cross.

#### 17.7.5 A re-opened session keeps its switches (`tool.remembered_switches`)

`pcbc tool open` takes each build switch from `--router`/`--patterns`; else from the environment when it names one
(`PCBC_ROUTER`, `PCBC_PATTERNS`); else from what the session remembers: opening a gen, the last build's route stamp
(the environment the route stage read, `traced.env`: the switches of the build that made the gen), then the previous
session (`session.json` now records them; else `session.pkl`); else on. The result says where each came from
(`switches_from`). So after `pcbc build --router off`, `pcbc tool open B` opens the gen router-off with no flag (it was
refused as stale before), and a router-off session re-opened `--from core` stays router-off. The commit's `next` names
the session's switches (`pcbc build --upto route --router off ...`).

#### 17.7.6 Tests and mutations

| test | pins |
|---|---|
| `test_draw_cuts_every_turn_sharper_than_45_degrees` | blinky's diagonal exit: both 90 degree turns cut, no short leg (the 0.05 mm parallel move at D1.1), every turn 45 degrees, no note; `LED_VIAS`' corner; `cut_corner` for 90 degrees on axes and diagonals and for 135 |
| `test_a_layer_change_drawn_in_a_pad_moves_its_via_out_along_the_leg` | blinky's two vias out of D1.1 and R1.2 (spots, legs, F.Cu kept on each pad); the neck fixture's group out of R2.1 and its cornered group; J_IN.1's change with no via |
| `test_a_path_wider_than_its_pad_leaves_it_through_a_neck` | the router's neck at R1.1, the fact, the build's `pad_necks` listing it, no neck at R2.1, none at 2 A |
| `test_draw_pair_lays_both_halves_as_one_object_at_the_compiled_pitch` | pitch, stations, the centreline's snap and cuts, the halves the centreline's offsets, both links closed, 45 degree turns, locks; a join round R1.1; not a pair, `--width`, a layer change refused |
| `test_a_reopened_session_keeps_its_build_switches` | memory, its preview router- and patterns-off, the environment and a flag over it, a gen's stamp first |
| `test_what_draw_fixes_the_commit_does_not_refuse` (kicad) | the neck fixture drawn with a moved group, a cornered group, three cut corners and the neck: the commit, judged with KiCad's DRC and fab's gates, writes it; `check` lists the neck |
| `test_the_session_is_the_build_after_a_commit_with_the_router_off` (kicad, extended) | after `pcbc build --router off`, `open` takes the stamp's switch |

Every mutation below runs on its own rsync copy of the worktree with `pcbc` loaded from it (`mutation/mutate.py`; each
row's `pcbc` path, time and first `E` line are in `mutation/results.jsonl`), and is caught by the test named:

| | mutation | caught by |
|---|---|---|
| C1 | no corner is cut | `test_draw_cuts_every_turn_sharper_than_45_degrees` |
| C2 | a cut is not judged | `test_draw_cuts_every_turn_sharper_than_45_degrees` |
| C3 | no room is made for a cut (no parallel move) | `test_draw_cuts_every_turn_sharper_than_45_degrees` |
| C4 | a group's corner is not cut | `test_a_layer_change_drawn_in_a_pad_moves_its_via_out_along_the_leg` |
| V1 | a via in a pad is not moved | `test_a_layer_change_drawn_in_a_pad_moves_its_via_out_along_the_leg` |
| V2 | the farthest legal spot, not the nearest | `test_a_layer_change_drawn_in_a_pad_moves_its_via_out_along_the_leg` |
| V3 | a through-hole pad's layer change gets a via | `test_a_layer_change_drawn_in_a_pad_moves_its_via_out_along_the_leg` |
| N1 | no neck | `test_a_path_wider_than_its_pad_leaves_it_through_a_neck` |
| N2 | a neck wherever the pad is narrower, legal at full width or not | `test_a_path_wider_than_its_pad_leaves_it_through_a_neck` |
| N3 | the longest neck, not the shortest | `test_a_path_wider_than_its_pad_leaves_it_through_a_neck` |
| N4 | a neck wider than its pad | `test_a_path_wider_than_its_pad_leaves_it_through_a_neck` |
| P1 | halves at half the pitch | `test_draw_pair_lays_both_halves_as_one_object_at_the_compiled_pitch` |
| P2 | a join is not judged | `test_draw_pair_lays_both_halves_as_one_object_at_the_compiled_pitch` |
| P3 | the halves given to the wrong nets | `test_draw_pair_lays_both_halves_as_one_object_at_the_compiled_pitch` |
| S1 | a re-opened session remembers nothing | `test_a_reopened_session_keeps_its_build_switches` |
| S2 | the memory over the environment | `test_a_reopened_session_keeps_its_build_switches` |
| S3 | a gen's route stamp is not read | `test_a_reopened_session_keeps_its_build_switches` |

All 17 are caught. C4's first run was caught by an `IndexError` in the parallel move (it read the vertex past the
polyline's end before checking the bounds): fixed, and its second run is caught at the test's assertion (both rows are
in `results.jsonl`). N2 is caught where the test unpacks its one neck (R2.1 gets a second). Not pinned by a mutation,
because no test reaches it: the judge's via-in-pad backstop (the move refuses first) and the rule that a pad's centre
moves its via only along the leg that keeps the pad joined (every in-pad change the tests draw is at a polyline's end,
where only that leg exists).

**Runs** (`tests/`, each on an rsync copy of the commit's tree with `pcbc` loaded from it, `PCBC_REQUIRE_KICAD=1`):
`tests/test_tool_draw.py` whole, 15 passed in 139 s (`test_tool_draw_final.log`); the four `test_tool.py` tests that
open, re-open and commit a session, 4 passed (same log); the three c3_usb commit tests round 6 left unrun
(`test_commit_names_the_omit_that_opens_nets_and_worsens_the_usb_pair`,
`test_a_thermal_via_is_omitted_or_moved_and_the_array_stays`, `test_commit_refuses_a_thermal_land_left_bare_or_with_no_barrel`):
all three passed. The first two in one run (`test_tool_c3usb.log`, 3 h 52 min under load average 50-190, on a copy whose
source differs from the commit's only in `tool_draw.py`, which they never import); the third hit that run's 4 h limit
while it ran, and passed alone on a copy of the commit's own source, 25 min (`test_tool_c3usb_land.log`).

#### 17.7.7 Facts for the lead, not changed here

- **A U-turn at a group's landing.** When a group lies back along the arriving leg because the leaving leg is shorter
  than its line, and the leaving leg runs back over the landing (§17.2's buck `VIN` example: F.Cu from (20.6,11.6)
  west to (20.25,11.6), over the F.Cu landing (19.3,11.6)-(20.6,11.6)), the leg and the landing meet at 180 degrees.
  Draw cuts turns of 90 and 135 degrees, not a U-turn, and leaves this as laid.
- **The pair's coupled length** (`coupled_mm`) is the length of the centreline's offsets the halves keep after the cut
  back at the stations; joins that happen to run parallel are not counted. On c3_usb, where `route --pair` lays no
  first pair link (`route_pair.WHY`: the halves cross to land), `draw --pair USB_DP,USB_DN --pts
  "17.9,21.2;21.0,21.2;21.0,19.85"` lands both halves legally (J1.A6/J1.A7 to U3.1/U3.3), keeping 1.37 mm of the offsets.
- **A pair's joins are draw's, not a search.** `join_paths` tries an axis stub out of each side and one octile corner;
  a station that needs more than that refuses the call ("cannot join the half") and the AI moves the centreline's end.
- **Necks only where decision 1 allows them:** at a station pad of the link the call draws (`--link` or the end pads),
  and only when full width is not legal there. A net's copper with no link gets no neck.
- **A via moves only along its own two legs.** A via whose nearest legal spot lies past the next vertex is refused
  with the fact; draw does not carry it round a corner.


## 18. Round 8: the router-trial pilot's three tool defects, fixed (2026-10-26)

The router-trial pilot (buck and c3_usb from an empty board, arm A against arm B1, one run each; frozen at `516670a`)
found three defects of the tool, not of the agents, and the owner approved fixing them before the trial is frozen again:
the commit's attribution builds took most of the tool time and killed c3_usb arm A's commit at the time box; `move`
re-placed parts it was not asked to move; `draw` could not lay a tee. Branch `tool-r8` from dev `516670a`. Every run below
was on a scratch copy, with `pcbc.__file__` in this worktree's `src/` (the "before" runs: `trial-frozen`'s, the same
commit as dev).

### 18.1 A commit attributes its facts with few builds, at once (`tool.attribute`)

Before, a refused commit with several groups of lines built the candidate once without each group in turn (one-out):
a build per group, one after another, each a full route stage with the router on (c3_usb arm A: 28 groups, the 4.4-4.6
min builds `tool/variants/without-1..8` measured from their files' times, then the time box). Now:

- **No build for a fact on the commit's own lines.** A KiCad DRC item the candidate has more of than the baseline names
  its core lines (`_item_rows`, every such row carries them), and a gate fact naming `layout.core.py:N` names its line:
  the fact is said to be on those groups' lines ("it is on these of the commit's lines (the fact names them)"). A rise in
  a DRC count that the new items of that type on the commit's lines account for (as many or more) is theirs too ("the new
  items of this type on the commit's lines (each its own fact) account for the rise"). On c3_usb arm A's commit this is
  37 of its 45 worse rows (34 by their lines, 3 micro-segment counts by their items).
- **The rest by builds without sets of groups, halved.** The build without every group is the baseline (no build). Round 1
  builds, per fact, the candidate without the groups on the nets the fact is about (`fact_nets`: the net its key names,
  `unconnected:GND`, `bar:CC2 micro`; for a DRC count, the nets its new items name, `Track [BOOT]`, wherever they lie; else
  the commit's nets its text names; `group_nets`: a lock group's pieces', spots'
  and Omits' nets, a move's part's pad nets, the lines `uncommit` stages any net) and without every other group. Each set
  whose absence clears a fact is halved, each half built without, down to one group: a group whose absence alone clears
  the fact is a cause ("it goes when any one of these is left out"); where neither half's absence does, the set is
  ("it goes when these are left out together, and stays when either half of them is"). Both halves of every clearing
  set are searched, so a group whose absence alone clears a fact is found wherever it is, provided leaving out more lines
  never brings back a fact leaving out fewer cleared (one-out assumed nothing; a fact that goes when either of two groups is
  left out is still named by both, as `test_commit_judges_kicads_fill_and_counts_on_buck` pins: the GND lock and the FB
  loop on another net).
- **Each round's builds run at once**, in up to `PCBC_TOOL_JOBS` processes (default min(4, CPUs - 1); `spawn`, each given
  the session pickled), under `tool/variants/without-<groups>/` (`without-3-4+7`).
- **An attribution build measures no blockers.** `layout_job(lift=False)` / `route_stage(lift=False)` leaves out
  `lift_blockers` (what is in the way of an open link): the open link's move text, which the verdict carries as
  `build_error` and never ranks. The baseline and moves-only builds are built the same way; the preview (the candidate)
  is not. On c3_usb's profiled variant build `lift_blockers` was 216 s of 970 s.

The result: `worse[].attributed_by` (`lines`, `items`, `builds`, `together`, `one group`), `attribution: {rounds, jobs,
builds: [{without, groups, worse_left, s}]}`, `time: {attribution_s (wall), attribution_builds}`.

**Measured** (the machine's load average was 12 to 230 throughout, from other work; CPU is user + sys of the commit and its children
(`/usr/bin/time -l`), the less load-bound number. Each session is the pilot's own, rebuilt by replaying its journal's calls
with the frozen code (buck A: all 193 calls; every call's `ok` matches the pilot's), then committed once with each code
(`fixcode.py` re-stamps the copy's recorded inputs and preview paths; commit 3's cached baseline dropped in both)):

| session | before (one-out, frozen `516670a`) | after |
|---|---|---|
| buck B1, commit 1 (refused; 23 groups; 6 worse facts) | 1207 s wall, 1057 s CPU; again at load 15-76: 389 s, 728 s; 23 builds | 173 s wall, 357 s CPU; again at load 43-76: 136 s, 361 s; 10 builds in 4 rounds (3 of the 6 facts by their own lines, no build); the same causes as one-out, fact by fact |
| buck B1, commit 2 (refused; 24 groups; 2 worse facts) | 1012 s wall, 990 s CPU; again at load 51-76: 357 s, 728 s; 24 builds | 296 s wall, 229 s CPU; again at load 59-62: 84 s, 207 s; 4 builds in 2 rounds; the same cause (the move of C_BOOT) |
| buck B1, commit 3 (written; no fact worse) | 55 s wall, 86 s CPU | 59 s wall, 85 s CPU |
| buck A (router on; written; no fact worse) | 716 s wall, 372 s CPU (its baseline build 589 s) | 245 s wall, 179 s CPU (its baseline build 124 s, no blockers measured) |
| c3_usb B1, commit 2 (router off; refused; 6 groups; 8 worse facts) | 376 s wall, 338 s CPU; 6 builds | 171 s wall, 253 s CPU; 4 builds in 2 rounds (7 facts by their lines); the outline side by builds to call t25, as one-out; the track_angle count, which no one group's absence cleared, is named by the lines its items lie on (t10, t25) |
| c3_usb A (router on; refused; 28 groups) | the pilot: killed at the 40 min box during the 8th of 28 builds (4.4-4.6 min each at load about 3: about 2 h for 28). One of those builds (without call t22) measured beside this tree's at the same load: 700 s wall, 613 s CPU, against 600 s, 526 s without the blockers; 28 in a row at that load: about 19600 s wall, 17200 s CPU | 8232 s wall (load 43-120), 12013 s CPU (baseline included): every fact attributed. 37 of 45 facts with no build; 8 by 27 builds in 6 rounds, 4 at a time (803 s a build on average at that load: the attribution's 7400 s are 9.2 builds' time, one-out's 28 in a row would be 28; at the pilot's 4.5 min a build that is about 41 min against about 2 h, an estimate). The GND plane's split is named by calls t71, t73 and t106 (each one's absence alone clears it), GND left unrouted by t105 and t106: this board's facts have many causes, so the build count is near one-out's (run on `02f30b2`; `55f4279` changes only a DRC count left to builds, and none was here) |

The pilot itself measured these commits at load about 3: buck B1's 186.6 s and 188.7 s (refused) and 12.8 s (written, its
baseline held), buck A's 164.0 s. Every "before" above but c3_usb A's was run on the frozen code just before its "after", on the same snapshot.

### 18.2 `move` changes the named part only (`tool.cmd_move`)

Before, `move` rewrote the part's `Place()` line, placed the board again and kept every pose that came out: buck arm A's
`move C_OUT1 --by 0,0` moved 13 parts, arm B1's `C_IN2 --at` 12 and `L1 --at` 12, c3_usb's `C_MCU --by 0,-0.025` 13. The
placement is solved as a whole (a relation's spot depends on the parts placed before it in file order, a derived
outline's edge groups dock by the anchors' box, fiducials take the free corners), so rewriting one line moves others. And
`--at` wrote `Place(ref, at=, rot=, layer=, reason=)`, dropping `edge=` (arm B1's J_IN and J_OUT: the routing box 3.18 mm
wider each side).

Now the call changes the named part and the parts a `Place(to=)` hangs on it, directly or through another such part
(`_attached_to`; reported with `why: attached: its Place(to='L1.2') hangs it on L1`). When placing again would move any
other part, nothing is written: each such part is a fact, from and to, with its line (or "no Place() in layout.core.py"
for a fiducial):

```
nothing was moved: placed again with layout.core.py:11 as Place('C_OUT1', at=(14.2, 20.65), rot=0, layer='F.Cu'), the
  placement moves 13 part(s) the call does not name and no Place(to=) hangs on C_OUT1 (...)
J_IN would move from (6.05,8.3) rot 180 to (7.6,13.85) rot 180: layout.core.py:6: Place("J_IN", edge="left", reason="input connector")
...
```

`--accept REF[,REF...]` (fnmatch patterns: `J_*,FID*`) names the parts the call may move as well; those keep their lines
(their declarations stay, and the build places them where the session shows). The named part's own keywords that are not
where it goes (`reason=`, `locked=`) are kept as written; an `edge=` is replaced only with `--drop-edge` (it says the part
stands on that board edge, face out); every keyword the new line no longer writes is listed (`replaced`). A refused move
writes neither the overlay nor the session.

### 18.3 `draw` lays a tee (`tool_draw.cmd_draw`, `tee_end`, `tee_facts`)

Before, c3_usb arm B1 drew VBUS's first lead (`J1.B4A9~J1.VBUS`, to a point with its via) and every later piece was
refused on the junction rule (5 of 5): the second lead meets the first, and the trunk meets a lead, outside the station's
pads. The junction rule allows a tee's merge only inside its region around the tee point, and the point is read off the
board (`route_scene.tee_points`) only once a lead and a trunk, or two leads, end together: no single call could lay the
piece that makes it.

Now a call that draws a lead or a trunk of a multi-pad end station's tee (`docs/direction.md` §5b) is judged by the tee
rules, with its own end as the tee point:
- **Which link.** `--link` as before; and a call with one end on a tee station's pad and the other not on a pad draws
  that pad's lead; one end on the trunk's far station and the other not on a pad draws the trunk (`_tee_link`; one link
  or none).
- **The point.** The call's end away from the lead's pad (or the trunk's far station) is held there (a fixed vertex,
  `tee`): onto the tee's point when the board has one, else onto the end of a lead's or the trunk's track of this tee laid
  before when within the tee's region of it (`constraints.tee_radius`), else where it snapped. A tee has one point: a
  second lead given 0.01 mm beside the first's end lands on it, and the fact says so.
- **The rules.** The point lies within the station's span of every pad (`constraints.tee_bound`, the build's `tee_far`
  rule), and is the board's tee point when it has one; else the call is refused with the distances. The link's junction
  rule is built with that point (`junction_rule(..., tees={station: (point, radius)})`): exactly the merge inside its
  region. The copper is then judged as every draw (`tool._judge`, the path gates included), at the link's own width
  (a lead at its share, the trunk at the full current).
- The result carries `tee: {station, as: lead|trunk, point, region_mm}`.

On the tee fixture (`tests/fixtures/tee`, router off) the router's own tee, drawn lead, lead, trunk, lays at 0.4 / 0.4 /
0.781 mm, closes VBUS, and `check` states no VBUS, junction or tee fact.

**c3_usb arm B1's VBUS, again** (`c3tee.py`: the arm's journal replayed with the frozen code to its first commit, then
rows 38-50 with this tree's code). The arm's first two calls drew J1.B4A9 straight to U2.1 (a trunk out of a station pad:
the junction rule refuses them, as before; a tee end in a station pad is no tee point). Its first lead ended at
(20.3,21.0), 5.0229 mm from J1.A4B9, past the station's 4.7998 mm span: refused now, where before it was laid and the
build's `tee_far` rule would have failed it; its second lead and trunk are refused for the same point. Drawn to a point
within the span, on the same session:

```
pcbc tool draw c3_usb.py VBUS --pts "20.3,22.48;20.3,21.0@B.Cu;17.9,21.0"      lead J1.B4A9~J1.VBUS, tee point (17.9,21)
pcbc tool draw c3_usb.py VBUS --pts "15.5,22.48;15.5,21.0@B.Cu;17.9,21.0"      lead J1.A4B9~J1.VBUS
pcbc tool draw c3_usb.py VBUS --pts "B.Cu:17.9,21.0;17.9,17.5;22.5,17.5;30.3,9.7;32.65,9.7@F.Cu;32.65,10.75"   trunk J1.A4B9~U2.1
```

all three lay; VBUS's open links are 6 after the first lead, 5 after the second and 4 after the trunk (the four left
are U2's and the caps' links, not the tee's), and `check` states no VBUS, junction or tee fact.

### 18.4 Tests and mutations

New tests (fast, no KiCad), each pinned by mutations run one at a time on an rsync copy of this tree (`mutate.py`;
22 of 22 caught):

| test | pins | mutations caught |
|---|---|---|
| `test_tool.py::test_attribution_needs_no_build_for_a_fact_on_its_lines_and_halves_down_to_each_cause` | a fact on the commit's lines and a DRC count those items account for take no build; a group whose absence alone clears a fact is found in the fact's nets' groups and in every other group; a fact neither half clears is the set left out together; a DRC count with no net searched by the nets its new items name (the builds stubbed: `_without`, `judge`) | A1 the complement of the nets' groups not searched; A2 no attribution by lines; A3 the second half not searched; A4 no attribution of a count by its items; A5 a joint cause named by one half; A6 a net's micro segments not attributed by its items; A7 by another net's items; A8 a count's new items' nets not searched |
| `test_tool.py::test_an_attribution_build_measures_no_blockers` | `route_stage(lift=False)` measures no blockers, the default does; `_built_profile` builds with `lift=False` | L1 the switch ignored; L2 a variant built with blockers |
| `test_tool.py::test_move_changes_the_named_part_and_its_attached_parts_only` | buck `--from core`: `C_OUT1 --by 0,0` refused naming 13 parts (J_IN's line quoted), nothing written; `L1` not refused for C_OUT1/C_OUT2 (to='L1.2') and moving them as `attached`; `J_IN --at` refused for its edge=; `--accept` patterns; the parts accepted keep their lines; `--drop-edge`; U1's `locked=True` kept, `position/left/top` listed as `replaced` | M1 attached parts not exempt; M2 `--accept` ignored; M3 edge= dropped silently; M4 other parts moved silently (the old behaviour); M5 the named part's other keywords dropped |
| `test_tool_draw.py::test_draw_lays_a_tee_lead_by_lead_and_its_trunk_at_one_point` | the tee fixture, router off: lead, lead (its end 0.01 mm off, snapped onto the first's), trunk; each link inferred from its end pad, at its own width; a trunk starting 2.1 mm from the board's tee point refused naming it; VBUS closed; `check` states no VBUS, junction or tee fact | T1 the junction rule built without the call's tee point (the second lead refused, as in the pilot); T2 no snap onto the tee's point; T4 a second tee point accepted; T5 no lead/trunk inferred from the end pad |
| `test_tool_draw.py::test_a_tee_point_past_the_stations_span_is_refused` | a lead ending 6.53 mm from J1.B4A9 (span 4.7998 mm) refused with the distance; a trunk drawn out of J1.A4B9 refused by the junction rule, no tee point | T3 the span not checked; T6 a pad's second shape taken for its centre (span 4.8); T7 a trunk's tee end in a station pad taken for a tee point |

Changed tests (the new behaviour): `test_move_rewrites_the_overlay_and_commit_writes_it` and
`test_a_move_grows_the_board_as_far_as_the_moves_alone_and_a_lock_no_further` (blinky's `D1 --by` moves two fiducials:
refused, then `--accept FID*`); the attribution wording in `test_a_move_grows_...`,
`test_commit_judges_kicads_fill_and_counts_on_buck` (both groups still named), `test_commit_refuses_a_weaker_pour_joint_
and_a_short_land_on_node` (the 3V3 joint fact: the two groups left out together) and
`test_commit_names_the_omit_that_opens_nets_and_worsens_the_usb_pair` (twelve facts by builds to the hop's Omit, one by
its own lines to the C_3V3.2 via).

Changed as well: `test_commit_refuses_a_new_drc_item_on_its_lines_that_a_swap_hides_from_the_count` (EN's two items named
by their own lines, with no build).

**Runs** (`PCBC_REQUIRE_KICAD=1`, each on an rsync copy of the tree with `pcbc` loaded from it; load average 8 to 230 from
other work):
- `tests/test_tool.py` and `tests/test_tool_draw.py` whole but five c3_usb/node tests, on `02f30b2`'s source: 77 passed,
  1 failed in 3 h 41 min. The failure was `test_commit_refuses_a_new_drc_item_...`'s old wording ("it goes when these are
  left out"); its two facts are named by their lines now, and the test says so.
- The c3_usb and node commit tests whose wording changed, `test_commit_names_the_omit_that_opens_nets_and_worsens_the_usb_pair`
  and `test_commit_refuses_a_weaker_pour_joint_and_a_short_land_on_node`, on the same source: 2 passed in 3 h 15 min.
- On the last commit's source: every test this round added or changed that reads the attribution, `move` or the tee
  (`-k "new_drc_item_on_its_lines or kicads_fill_and_counts or move_grows_the_board or attribution or move_changes or
  move_rewrites or measures_no_blockers or tee"`): 9 passed in 37 min.
- Not run this round: `test_a_thermal_via_is_omitted_or_moved_and_the_array_stays`,
  `test_commit_refuses_a_thermal_land_left_bare_or_with_no_barrel` and
  `test_a_reserved_spot_inside_a_thermal_land_keeps_the_nets_taps_and_barrels` (c3_usb and node, hours each at this load).
  None reads a move, a tee or an attribution of several groups (the land test's commit is one group, worded as before).

### 18.5 Facts for the lead, not changed here

- **A tee always carries KiCad `track_angle` warnings.** Three segments meet at a tee point; on 0/45/90 copper no three
  directions are pairwise 135 degrees or more apart, so KiCad's `pcbc_geometry_angles` (`track_angle (min 135)`) flags at
  least one pair at every tee (the tee fixture's drawn tee: 4 items, lead against trunk at 90 degrees; the router's tee
  on the same fixture meets the same way, (15.54,10.968)). With the router off the baseline has no VBUS copper, so a
  commit of a drawn tee is refused on those new warnings ("KiCad DRC: 4 warning item(s) of type track_angle on this
  commit's build, 0 on the build of layout.core.py as it is"). Draw cannot fix it; whether the rule should exempt a tee
  point is a decision for the owner. Until then c3_usb arm B1's VBUS can be drawn but not committed.
- **A move on a derived board rarely moves one part alone.** On buck (`--from core`) `L1 --by 0,0` would move 11 other
  parts, `R_FB_BOT --by 0,0` three (J_IN, J_OUT, FID3): the edge groups and fiducials follow any change of the anchors'
  box. The call now says so instead of doing it; the agent decides with `--accept`.
- **Attribution's monotonic assumption.** Halving trusts that leaving out more lines never brings back a fact leaving out
  fewer cleared. Where it does not hold, a cause is named as a set ("left out together") instead of by its group.
  Measured on buck B1's commit 1 before `55f4279`: KiCad's track_segment_length 1 against 0, with no net in its row,
  was searched from every group, and leaving out either half re-routed enough to make another short segment: all 23
  groups "left out together", where one-out named the move of C_BOOT. A count now searches the nets its new items name
  first (BOOT: the move of C_BOOT, as one-out). A fact that names no net (a side of the outline) is still
  searched from every group.

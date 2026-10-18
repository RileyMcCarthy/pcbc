# AI tools: the router as a call, the AI as the driver (trial design)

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
moves too. It also includes the placement facts, the session pieces that now clash (`audit`), and the links that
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
declared amps (`{station: A}` draws included). The bench runs as `ngspice -b` with `.op` (ngspice is at
`/opt/homebrew/bin/ngspice`). It judges every piece's solved current against the rating from the same function that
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

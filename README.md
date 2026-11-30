# pcbc

> **Direction:** the decisions that govern current work — three layout files, two sources of truth, KiCad as arbiter, the in-house router — are in [`docs/direction.md`](docs/direction.md). Read it before any other doc.

> **Migrating to Rust + Starlark (direction §0.6, 2026-10-26).** New boards are written as `board.star` (Starlark) and
> checked with the Rust binary: `pcbc check board.star [--json]`. **The language is the one the binary prints**:
> `pcbc lang` (or `pcbc lang --json`, schema `pcbc.lang/1`) lists every statement, field, unit, which absence is which
> fact, how a part is placed (`U1("U1", VIN=VIN, p1=..., IO18=NC)`) and every fab profile and standard in the
> standard library with its numbers; `pcbc std @pcbc//fab/jlcpcb.star` prints a library file; `pcbc explain` lists
> every fact code. The design is [`docs/rust-architecture.md`](docs/rust-architecture.md); what changed from the
> Python language is its §9 (e.g. `Board(fab=jlcpcb_2l_1oz)` not `layers=`/`stackup=`, `skew_ps=` not `match_mm=`,
> `Pair(standard=usb2_hs)` not `kind=`, `Path(sense=True)` not `kind="feedback"`, parts in `part.star`, no `Led()`).
> `tools/migrate_board.py` converts a `board.py`. The rest of this README describes the Python tree, which stays the
> reference implementation until the port ends.


**Python in, fab-ready KiCad out.** One AI-writable board file compiles to a KiCad 10 project and a JLCPCB zip.

Zener is not used. There is no `SOURCE.json`, no `pcb.toml`, no pin lockfile.

```
pcbc build board.py           check → sch → place → route → emit → gates → fab
```

## One fact, one file

| Fact | Lives in |
|---|---|
| Nets, MPN, LCSC, requirements, stackup and planes | `board.py` — the circuit and its physics only (a `Place`, `Region`, `SchPlace`, `SchRegion`, ... in it is refused, naming the file it belongs in) |
| Every geometric decision: `Place()` (anchors, relations, edges, rotation), `Region()`, `Keepout()`, a declared `Outline()` | `layout.core.py` beside `board.py` — every part needs a `Place()`; with no `Outline()` the outline is derived from the placement and the routing (`docs/board-outline.md`) |
| The schematic's locks: `SchRegion()` (title, members, order), `SchPlace()` (a pose or an attachment), `SchText()`, `SchLabel()`, `SchPower()`, `SchSheet()`, `SchNet()` | `schematic.core.py` beside `board.py` — optional and partial: with none, the sheet is the tool's auto-layout (`docs/schematic-layout.md`) |
| Every object the schematic auto-layout resolved, one line each | `layout/<name>/schematic.gen.py` — build output, never edited; any line copied into `schematic.core.py` is a lock |
| Pin **names** → pad numbers + artwork | `.kicad_sym` |
| Land | `.kicad_mod` |
| IC MPN / LCSC / which CAD files | `components/…/part.py` (no `pins=`) |

Generics (`Resistor("R1", "1k", package="0402", …)`) use vendored KiCad chip lands. Footprint properties: `Value` = electrical, `Mpn` = reel, `LCSC` = JLC code.

A part whose orientation matters (an IC, an LED, a diode, a polarised capacitor, a connector with a pin 1: `orient.need`) **is** the symbol and footprint pair `pcbc fetch` writes for its LCSC number, and every part with an LCSC number is registered against JLC's footprint when `board.py` loads; `pcbc check` fails on either before anything is placed (docs/direction.md §4d). So `Led()` is for the schematic loop only: `pcbc check` refuses it, and an LED is `load()`-ed like a chip.

Schematic symbols come from `.kicad_sym` **as-is** (no compact rewrite). **The tool lays the sheet out from the
netlist alone** (`sch_auto`): it groups parts into regions (anchors — ICs and connectors — with the passives that
serve them, decoupling banks with their regulator, the most connected IC as the hub in the middle, every other region
on the side of the hub its pins are drawn on), hangs each part off a pin the way an engineer would, and writes every
resolved pose to `layout/<name>/schematic.gen.py`. The AI then cleans the sheet up with locks in `schematic.core.py`
— copying a gen line is the quickest way to write one:

```python
SchRegion("mcu", title="MCU", members=("U1", "C_MCU", "R_EN"))  # a titled group; membership is closed
SchRegion("inputs", title="Inputs", col=0, members=("J2", "R6", "C7"))  # its grid column (reading order)
SchPlace("C1", to="U1.3V3")                      # the pin of C1 on U1.3V3's net, in line with it
SchPlace("C2", along="C1.1", side="bottom")      # hang under that node, turned to face it
SchPlace("C3", along="C1.1", side="bottom", align="U2.EN")  # hang it so its pin sits on U2.EN's row
SchPlace("U1", at=(48.26, 29.21), rotate=0)      # a pose in its declared region's frame
SchPower("VSS", pin="U1.AVSS", side="left", stub=12.7)  # where a power symbol stands
SchLabel("EN", pin="R_EN.2", side="left", stub=2.54)    # a label on a stub (the pin then takes no wire)
SchText("R_EN", "Reference", at=(2.54, -1.27))  # a field, relative to the symbol
SchSheet(paper="A3", wire_mm=25.4); SchNet("SDA", wire_mm=0)  # sheet defaults, one net's wire limit
```

A lock is authoritative; everything not locked is solved around it. A misplaced line is a refusal that names its line
and the file it belongs in; so is an unknown keyword, a pin a part does not have, a part in two regions, a pose for a
part in no declared region, an attach across regions, and a lock whose stub meets another net (naming what it meets).

Parts keep out of each other: a part's keepout is its body plus the power symbols its pins will need, and an attached part that lands in another's keepout is shoved along its own attach axis until it clears everything (its wire just gets longer). Wires between symbols are short runs only — `SchSheet(wire_mm=25.4)` sets the sheet default, `SchNet("X", wire_mm=0)` a per-net cap (0 = labels only) — so a net that should be labelled never gets a wandering wire.

The tool picks the distance (room for the net's label on the wire) and the pose, the way an engineer would: a cap to ground **hangs down** from its pin's row, a pull-up **stands up** to its supply, a signal part takes the free side (up off the top pin of a side, down off the bottom one), and a series element or a 2-pin library part (an inductor, a connector) **lies along** the pin; a bigger symbol only mirrors; text stays readable either way. Parts on adjacent pins stagger by up to eight grid steps before the tool tries another pose, and a part that had to slide further than that is reported as a warning. `side=` on `along=` is read relative to the parent as drawn — "bottom" off the top pin of a hanging cap means beside it (a second cap on the same node), "bottom" off the bottom pin (a divider's tap) means below. `gap=`, `rotate=`, `mirror="x"|"y"` override; `pin=` is only for hanging a pin that is *not* on the target's net.

Library `.kicad_sym` artwork is used as-is. Collision uses the real symbol (graphics, pin text, Reference/Value).

The AI never draws a wire. pcbc wires every net from `board.py`: pins of one symbol in a line share a rail (a bus bar just outside the pins when others sit between); a signal net gets a short Manhattan wire only where it crosses nothing, else labels; a supply net gets a wire only as one short straight segment, else a power symbol per pin. Wires never cross — a crossing reads as a connection — so what cannot be drawn cleanly is named instead. Every connected group is then named: a label on signal nets, a power symbol on `Power()`/`Ground()` nets. Labels, power symbols and each passive's Reference/Value then take the spot that overlaps least of what is already drawn. `pcbc build` asks `kicad-cli sch export netlist` for what KiCad actually reads and fails the `sch` stage if it is not exactly the board's netlist (`tests/test_netcheck.py` does the same). Placement changes how it looks, never what it connects.

Power symbols and labels are placed after the wires, each where it touches nothing already drawn, in three passes so drawing order does not decide who gets the clean spot; two symbols on one part (an LDO's GND between VIN and EN) are placed as a pair. What KiCad actually connects was checked with `kicad-cli`, not assumed: a wire ending part-way along another wire does not connect (no junction), a symbol pin sitting on a wire's interior does not connect, a label anchored on a wire or a pin end does. pcbc only ever draws the connecting kinds.

`pcbc sch board.py` is the inner loop: it draws the sheet, proves with `kicad-cli` that it connects exactly what `board.py` says and passes KiCad's ERC, prints the readability vector (`docs/schematic-layout.md` §2.6: body overlaps, text collisions measured on KiCad's own SVG, wires through text, parts off the paper, region frames, wires over a pin's drawn line — all must be 0 — then lint, labels, the label partner distance and the extent), and lists what still collides: facts (what collides, by how much), never the edit; deciding the edit is the author's job (`docs/direction.md` §7b). A hard number above 0 fails the sch stage, naming the objects, and `pcbc sch` exits 1 as `pcbc build` does. The sheet is emitted from `schematic.gen.py`: its `Sheet*` lines are the sheet's KiCad primitives, one per line with every field, and `schematic.kicad_sch` is written from them by one writer, in KiCad's own order and layout (`kicad-cli sch upgrade` saves the body back byte for byte; `docs/schematic-layout.md` PR 6). `--json` adds every part's pose. `pcbc check` catches a `SchPlace` that names a missing pin or hangs a part off a pin it shares no net with, before anything is drawn. Editing `schematic.core.py` redraws the sheet only; the placed and routed board stay current. The output is deterministic: the same `board.py` gives the same `.kicad_sch` byte for byte (ids are keyed by what they name), so the report never moves between runs and the file does not churn in git.

### Drawing rules

What the sheet is held to, and the test that pins each one (`tests/`):

| Rule | Test |
|---|---|
| The sheet connects exactly `board.py`'s netlist, as `kicad-cli` reads it | `test_netcheck.py::test_kicad_reads_the_board_netlist` |
| Only connecting geometry is drawn: no wire ends on another wire's interior, no symbol pin on a wire's interior, no T without a junction | `test_rules.py::test_only_connecting_geometry` |
| Wires never cross | `test_rules.py::test_no_two_wires_cross` |
| Wires are short runs; past `wire_mm` a net is joined by labels | `test_sch.py::test_wire_limit_per_net_and_sheet_default` |
| A supply net is wired only as one short straight segment, else a symbol per pin; ground is always symbols | `test_rules.py::test_power_is_symbols_or_one_short_wire` |
| Net names lie along their wire, on top of it, never hung beneath | `test_rules.py::test_labels_sit_on_their_wire`, `test_sch.py::test_wire_label_sits_mid_wire_not_at_the_pin` |
| A power symbol never sits on its own jog; a ground points down and a supply up unless every upright spot collides | `test_rules.py::test_symbols_upright_where_they_can_be` |
| Symbol bodies never overlap; a part keeps out of the room another's symbols need | `test_c3_usb.py::test_c3_usb_sch_no_symbol_overlap`, `test_sch.py::test_keepouts_shove_along_the_attach_axis_without_marching` |
| Attached pins line up with their target, and the tool picks the gap | `test_sch.py::test_attach_picks_the_pin_on_the_target_net`, `test_gap_defaults_to_room_for_the_label`, `test_align_lands_the_hanging_pin_on_another_pins_row` |
| 2-pin parts turn or mirror to face their node; ICs stay upright; field text stays horizontal | `test_sch.py::test_switch_mirrors_to_face_its_node`, `test_ic_stays_upright_when_attached`, `test_rotated_symbol_fields_stay_horizontal` |
| A hanger takes the engineer's pose: down to ground, up to a supply, along for a series part; a divider's tap continues below | `test_buck.py::test_hangers_take_the_engineers_pose` |
| A series resistor (its far end goes on to another part: a filter resistor off a header, a resistor before an LED) lies in line with its pin; caps between two signals still hang | `test_sch.py::test_a_series_resistor_lies_in_line_with_its_pin` |
| A part that had to slide far, or could not be placed at all, is reported as a warning, and stays where the collision is | `test_buck.py::test_a_taken_lane_is_reported` |
| Off a pin that points up or down, a cap lies sideways from a short stub; a pull-up stands with its supply up, a part to ground with its ground down, or the report says so | `test_node.py::test_cap_lies_sideways_off_a_vertical_supply_pin`, `test_divider_and_pullups_stand_the_right_way_up` |
| A supply may be wired as one short straight run, or a short U tying two of one part's pins; anything longer is a symbol per pin | `test_rules.py::test_power_is_symbols_or_one_short_wire` |
| The sheet passes KiCad ERC: a pin the board leaves open carries a no-connect mark, each power net carries one `PWR_FLAG`, everything sits on the 1.27 mm grid | `test_netcheck.py::test_erc_is_clean_and_on_grid`, `test_rules.py::test_everything_on_the_grid_and_open_pins_marked` |
| The same `board.py` gives the same file, byte for byte | `test_sch.py::test_the_same_board_gives_the_same_file` |
| Everything left is reported as a warning; the examples stay under the bar | `test_rules.py::test_readability_bar` |

What still collides comes back as a list — in the `sch` step of `pcbc build` (`"readability"`), from `pcbc sch`, and on the review page — as warnings, each a fact: `wire 3V3 runs through C_MCU_HF value`, `EN: R_EN.2 and C_EN.1 are 19 mm apart but joined by labels`. The AI iterates on that list, not on a picture. Legal drawings a person might still tidy (a supply symbol that had to point down because nothing was clear above it) come back separately as `style:` notes and are not counted.

## Parts

Library files are the one thing the AI cannot write. `pcbc fetch` gets them and says how good they are:

```bash
pcbc search "TPS54202"                 # LCSC / JLC hits: id, package, stock, price, basic / extended
pcbc fetch C191884 C158012             # → components/<Mfr>/<MPN>/{part.py, .kicad_sym, .kicad_mod, .step}
pcbc score examples/node/node.py       # every part a board loads, or a part dir, or a .kicad_sym
```

`fetch` runs `easyeda2kicad` (`pip install easyeda2kicad`), upgrades the files to the current KiCad format with `kicad-cli`, drops the random ids so a second fetch is byte-identical, keeps the STEP model beside the footprint (`pcbc build` points the board at it), and writes a `part.py` whose comment lists the pin **names** — what `board.py` binds — so the AI never opens the `.kicad_sym`. A `part.py` you edited is kept unless `--force`.

The score is what pcbc needs from a library, not taste. `fail` items break the netlist or the drawing; `warn` items cost readability or ERC coverage:

| Check | Why it matters |
|---|---|
| every symbol pin number is a footprint pad (and the other way round) | a pin with no pad is silently dropped from the copper netlist |
| no repeated pin numbers, no two pins of one unit drawn on one spot, no pin name two units draw on different pads | a pad carries one pin; each unit of a dual op-amp is its own sheet symbol (`U1:A`, `U1:B`, docs/schematic-layout.md §3.7), and `board.py` binds a pin by its name |
| pin ends on the 1.27 mm grid | wires can only meet pins on the grid |
| pin numbers narrower than their pins; pins ≥ 2.54 mm apart | numbers print into the body; names collide and labels have no room |
| pins named and typed | `board.py` binds by name; ERC skips `unspecified` pins |
| courtyard, body outline, 3D model, current file format | placement keeps parts apart; `pcbc build` cannot place a KiCad 5 `(module` |
| `part.py` `body_mm` matches the footprint's outline | the wrong land, or the wrong datasheet |

`good` ≥ 90, `usable` ≥ 70, else `bad` (and `pcbc score` exits 1). Anything scores — SnapEDA, the KiCad library, a hand-drawn symbol — so two candidates for one chip can be compared before `load()`-ing one. The examples' USB-C receptacle scores `bad`: its symbol numbers the joined pins `A1B12` while the footprint has `A1` and `B12`; the schematic is right, the copper would not be.

## For the AI that designs the next board

`.claude/skills/pcbc/SKILL.md` is the loop in order, the placement vocabulary, how to read each report, and what not to do. Read it before writing a `board.py`; `docs/copper-plan.md` keeps the table of what broke and what the tool does about it now.

## Install

```bash
pip install -e ".[dev]"
pcbc check examples/blinky/blinky.py
pcbc build examples/blinky/blinky.py --force
pcbc review examples/blinky/blinky.py   # index.html (full, interactive) + static.html (pictures only, no script: phones)
pcbc check examples/c3_usb/c3_usb.py
pcbc build examples/c3_usb/c3_usb.py --upto place --force
pcbc review examples/c3_usb/c3_usb.py
```

KiCad 10 `kicad-cli` is required for DRC and Gerbers. `pcb` (Zener) is not.

Copper is placed and routed by pcbc itself, in Python (`place_native.py`, `route_native.py`, `route_cost.py`, `route_pair.py`): there is no router to install. The external router the route stage used before 2026-09-25 (KiCadRoutingTools) and its decompile-from-router path are deleted (`docs/native-plan.md`, `tests/test_native.py`).

### Copper placement

`Place()` lives in `layout.core.py`, next to `board.py` (a `Place`, `Region`, `Keepout` or board size in `board.py` is refused, naming its line and the file it belongs in). Anchors by CSS, everything else by what it belongs to (the relations `SchPlace()` also uses on the sheet), and the tool picks the spot:

```python
Place("J1", edge="bottom")                    # a connector on that edge, face out (with an Outline(): left=/right= say where along it)
Place("U1", position="absolute", left=1, top=1, rot=90)   # an anchor: left/top (or at=) are frame coordinates
Place("C_MCU_HF", to="U1.3V3")                # this part's pad on that net, right outside U1, on the side the pin faces
Place("C_MCU", to="U1.3V3")                   # the next cap on the same pin goes beside the first: the first Place() written sits nearest
Place("D1", to="R_LED.2", toward="right")     # toward= overrides the side; gap= the courtyard clearance (0.2 mm)
```

**The outline.** With no `Outline()` in `layout.core.py` the outline is **derived**: anchors stand at their frame coordinates, each edge connector and its `to=` tree is shaped alone and docked against the interior (fixing that side), a side the keepouts reach is fixed at the keepout, and after routing each free side is fitted to the outermost courtyard, keepout, Region and fiducial, or pad and copper plus a margin (`docs/board-outline.md` B). `right=`/`bottom=`, `margin: auto` and `%` measure from an edge the placement itself derives and are refused without an `Outline()`. Build and `pcbc pcb` print one line, e.g. `outline: derived 26.81 x 19.79 mm at (2.31, 4.89); left: J_IN face (edge=, layout.core.py:6); top: EN via (17.088,5.844) copper at y=5.59 + 0.70 margin; …`: the size and corner in `Outline(width=, height=, at=)`'s terms (that is how a derived outline is frozen) and what set each side. A fixed outline (an enclosure, a mating board) is `Outline(width=, height=, at=(0, 0))` in `layout.core.py`.

`pcbc pcb board.py` is the inner loop: check, seed, place, and a numbered list of warnings (`--json` adds every part's pose). Parts keep off each other's courtyards **and pads** (EasyEDA draws the body on the courtyard; pads stick out), off keepouts and the board edge; a part with no clear spot stays where the collision is and is reported.

| Rule | Test |
|---|---|
| A relation names a real part, a real pin, and a pin of the placed part on that net, or `check` says which is wrong | `test_pcb_place.py::test_validate_names_the_mistake` |
| `to=` puts the part's pad next to the pin, outside the target's keepout | `test_pcb_place.py::test_to_puts_the_pad_next_to_the_pin_outside_the_target` |
| Parts on one pin share it in file order, the first written nearest; `toward=` picks the side | `test_two_parts_on_one_pin_share_it_in_file_order`, `test_toward_overrides_the_side` |
| `edge=` is the old CSS for a connector, with the rotation picked from where its pads are | `test_edge_is_the_old_css_for_a_connector` |
| A boxed-in part is reported, never hidden | `test_a_boxed_in_part_is_reported_not_hidden` |
| Courtyards never overlap; nothing sits outside the board; the first decoupling cap on a pin is within 2.5 mm and the next within 5; a connector is on an edge, or the report says so | `test_report_reads_a_hand_placed_board` |
| The same `board.py` places the same, byte for byte | `test_the_same_board_places_the_same` |
| Relations are placed in file order and nothing else: the first `Place()` written gets the closest spot (list the small decoupling cap first). `Place(to=)` anchors on that pin's pads; another pin on the same net is not an anchor | `test_copper_rules.py::test_the_first_place_on_a_pin_gets_the_closest_spot`, `test_pcb_place.py::test_a_named_pin_is_the_anchor_not_every_pad_of_its_net` |
| Copper stays 0.3 mm off the board edge; a net with `NetReq(max_mm=)` has no pad farther than that from its nearest neighbour | `test_copper_rules.py::test_report_holds_copper_off_the_edge_and_nets_to_their_max_mm` |
| Turning a footprint turns its pads (KiCad stores pad angles as footprint + pad angle in a board file); the placement reads a turned footprint's pads back in its own frame | `test_copper_rules.py::test_turning_a_footprint_turns_its_pads`, `test_pcb_place.py::test_a_part_placed_on_a_closed_row_keeps_out_of_the_lane` |
| A pad row nothing can pass between (a 0.65 mm TSSOP, a 0.5 mm QFN: gap < track + 2 x clearance) is closed; each closed row keeps a fanout lane outside it sized from the stackup for two staggered via rows (`stackup.fanout_lane`: 1.29 mm on a 0.65 mm row at JLC 2L), that relations stay out of and the report guards; a decoupling cap on such a row may sit the lane further. The escape side is the footprint's own, turned with the part | `test_pcb_place.py::test_a_closed_pad_row_gets_a_fanout_lane`, `test_a_part_placed_on_a_closed_row_keeps_out_of_the_lane`, `test_a_turned_closed_row_is_escaped_on_the_turned_side` |
| A footprint's own pads are held to the fab floor, not the net class; ringless mounting holes are repaired at fetch; touching pads fail the score; every generic has a vendored land | `test_copper_rules.py` |
| Silkscreen references are placed by the tool: beside the part, turned to fit a narrow slot, on the body of a big part away from its pads; a reference with no room re-places its part with more gap, then is reported | `test_silk.py` |
| The examples stay under the bar: c3_usb 0, buck 0, node 0, silk included | `test_c3_usb_layout_bar`, `test_node.py::test_node_layout_bar`, `test_silk.py::test_the_examples_references_all_fit` |

### Copper rules

The AI never draws a track. The route stage places and routes **in Python, from the Python model**, and writes `layout.gen.py`; the board is `emit(merge(layout.core.py, layout.gen.py))` and no KiCad board file exists before that emit (`tests/test_native.py`: every `.kicad_pcb` opened, every subprocess and every decompile of a build is traced, and before the emit mark there is none but the M1 core probe's). The order: the placement in memory (`place_native.place`: footprints from their `.kicad_mod`, outline, keepouts, rule areas and slots as layout objects), then pcbc's patterns — short hops (`patterns/hop.py`: every two-pad net within 6 mm, or whose straight line is the route, out of each pad's own exit at the class width, 0/45/90 by construction, right angles at a pad mitred into two 45s), the closed pad rows fanned out (`fanout.py`: a stub and a via just past every unconstrained pad, staggered for the fab's hole-to-hole), the power spines (`patterns/spine.py`: three or more pads, no plane, a class at least 0.4 mm wide) — then the declared planes as `Pour` objects, the taps (`patterns/tap.py`: one via per SMD pad on a plane net, the smallest whose rating covers that pad's share, never in a pad), then **the cost-field router** for everything else (`route_cost.Router`: A* on a lattice of `track_min + clearance_min`, cost = length + Σ pitch·tan(θ/2) + vias·via_mm, legality only through `route_scene`, never a via in an SMD pad of its own net; constrained nets first, then widest), differential pairs as one object (`route_pair.py`: a centreline at the pair's envelope width whose offset halves are judged, trimmed by arc length, joined by the single router), stitch, relax and a sweep of any via the router could not join on its second layer. A net the router cannot finish keeps the links that did route (since 2026-10-16; one failed link used to drop the whole net's copper), so KiCad counts only the links really open and its DRC judges every piece laid: the build still emits the board and runs every gate on it, reports KiCad's DRC counts, then fails with one error per open link (what did not route, at what numbers, what is in the way and whose line put it there, the rules that bound the link; no edit) and a problem file under `routed/unrouted/` that `python -m pcbc.route_native --replay` re-routes with the same core locks, and writes no fab package. A free end of a locked core track is a routing terminal, so a gen line copied into `layout.core.py` is continued, not routed around. The gate is KiCad's own verdict plus the netlist:

| Rule | Test |
|---|---|
| A `fail`-grade library part (a symbol pin with no pad, several units, a KiCad 5 footprint) is refused by `pcbc check` before anything is drawn | `test_source.py::test_check_refuses_a_fail_grade_part` |
| The routed board passes `kicad-cli pcb drc` with nothing unconnected, and its pads are bound exactly as `board.py` says | `test_route.py::test_blinky_routes_clean_and_the_same_twice`, `test_placed_board_fails_the_copper_gate_as_unconnected` |
| The same `board.py` gives the same copper, byte for byte, from any directory (uuids are hashes of the board name and the object's geometry) | `test_native.py::test_an_unfinished_board_is_byte_identical_from_two_absolute_paths`, `test_route.py::test_blinky_routes_clean_and_the_same_twice` |
| No KiCad board file is an intermediate in generation, and nothing invokes the old router: before the emit nothing opens, runs or decompiles a `.kicad_pcb` but the M1 core probe; every subprocess a build runs is `kicad-cli`; no identifier or string in `src/pcbc` names the old router | `test_native.py` |
| The `Stackup` is the one source of the fab's limits: the project's constraints, the net classes' vias, the router's clearances and the gate all read it | `test_copper_rules.py::test_the_stackup_is_the_one_source_of_fab_limits` |
| The gate judges filled pours and saves them, so what it judged is what the fab gets; fiducials carry a keepout so no track crosses their mask opening | `test_route.py::test_blinky_routes_clean_and_the_same_twice`, `test_copper_rules.py::test_fiducials_take_free_corners_and_are_kept_clear` |
| The route stage leaves nothing of an earlier build: its outputs are `layout.gen.py`, the emitted board, its sidecars and the problem files, all unlinked before anything can refuse | `test_route.py::test_the_route_stage_leaves_nothing_of_an_earlier_build`, `test_native.py::test_the_route_stage_writes_no_board_but_the_emitted_one` |
| The router never puts a via in an SMD pad of its own net (`route_cost.Router.via_legal`; a via in a passive's pad wicks solder), and the fab stage refuses one anyway, measuring the copper the pad draws | `test_fab_via_in_pad.py`, `test_examples_fab.py::test_example_builds_to_fab` |
| A footprint with a closed pad row is fanned out before the router runs: pcbc's own stub and via on every unconstrained pad (`fanout.py`), staggered for the fab's hole-to-hole, on the grid, locked, deterministic, clean under KiCad DRC; pairs and constrained nets keep their pads bare; a part attached to a closed-row pad is placed straight out through its lane, never beside the row | `test_fanout.py`, `test_pcb_place.py::test_a_part_placed_on_a_closed_row_keeps_out_of_the_lane` |
| KiCad resolves `creepage` per net pair, so no item-level exemption reaches it: an `Isolation`'s rule names only the two sides' own nets and leaves out the nets the `across=` part carries (its internal barrier is its rating) | `test_dru.py::test_kicad_resolves_creepage_per_net_pair_so_the_own_pads_exemption_is_dead` |
| The impedance formulas are KiCad's own assembly, measured against a harness compiled from its source, and every derived number names the formula, the stackup and the JLC row it was fitted to | `test_stackup.py` (26 vectors), `docs/r1-review.md` |
| Two holes closer than the fab's hole-to-hole are a DRC error in pcbc's project (KiCad's default is a warning, and the gate counts errors) | `test_fanout.py::test_kicad_finds_no_copper_error_in_the_fanned_board` |
| On four layers the declared `planes=` are pcbc's own `Pour` objects, written before any signal is routed, and the router keeps every other net off a plane layer (`route_native.route_layers`); the taps weld each SMD pad on a plane net to its plane | `test_planes.py::test_a_declared_plane_is_the_boards_answer_on_every_stackup_and_the_implicit_pour_is_the_default`, `test_patterns.py::test_every_smd_pad_on_a_plane_net_gets_a_via_of_its_own` |
| The copper bar: per net the detour ratio (routed over airwire), vias, off-45 segments and segments under 0.2 mm; `pcbc build` prints the lines and the examples are held to their recorded numbers | `test_copper_bar.py`, `test_examples_fab.py` |
| pcbc writes KiCad's geometry rules as warnings (`track_segment_length`, `track_angle`) and a canary rule that must fire on every board: one malformed rule silently disables every custom rule and kicad-cli says nothing, so the gate fails when the canary is missing | `test_copper_rules.py::test_pcbc_writes_the_geometry_rules_and_a_canary_that_must_fire` |
| A routing failure names the unreached pad, the copper and pads in its corridor, the step that put each there and whose part it belongs to (blocking analysis), as facts, never an edit | `test_route.py::test_an_unrouted_net_is_a_move_with_its_lines_and_a_problem_file` |
| A link the router cannot make is an error naming the net, its two pads, what is in the way and whose line put it there, with a replayable problem file under `routed/unrouted/`; the board is still emitted and gated, KiCad's unconnected nets must be a subset of the router's unrouted ones, and no fab package is written | `test_route.py::test_an_unrouted_net_is_a_move_with_its_lines_and_a_problem_file`, `test_examples_fab.py::test_an_unfinished_example_is_a_move_and_never_a_package` |
| Every obstacle and every candidate piece of copper is one shape, `hull(pts) + disc(r)`: a track is a capsule, a via is a disc, a roundrect pad is its inset corners offset by the corner radius. It is the true copper of the KiCad item or a strict superset of it — a chamfer ignored, a concave custom pad hulled — and never a subset, so clearing the model clears the truth | `test_route_geom.py` (one test per row of `docs/r2-design.md` A.1), `test_route_geom.py::test_property_superset_for_every_shape_kind` |
| A clearance decision has no square root, no trigonometry and no tolerance: `clears` compares squares, overlap is decided on integer nanometres, and every requirement carries a one-sided 0.1 um, so pcbc is always stricter than KiCad and never hands the arbiter a coin flip. `gap` takes the square root, and it is for report lines only | `test_route_geom.py::test_no_transcendental_reaches_the_accept_path`, `test_clears_is_one_sided_so_a_shape_that_only_just_fits_is_refused`, `test_property_no_false_accept` |
| A hole is read edge to edge as KiCad reads it, so two 0.3 mm drills need 0.8 mm centre to centre and an oval drill is a capsule, not the scalar that under-models the USB-C legs by 0.35 mm at each end | `test_route_geom.py::test_clears_reads_hole_to_hole_edge_to_edge_as_kicad_does`, `test_an_oval_drill_is_a_capsule_not_a_circle` |
| pcbc's own copper is 0/45/90 **by construction**, never by snapping afterwards: a corner is derived from the already-rounded endpoints in nanometres, so a diagonal through a rounded midpoint is still exactly diagonal, and a turn is legal when the octant difference wraps to one or less | `test_route_geom.py::test_turn_ok_wraps`, `test_property_a_diagonal_through_a_rounded_midpoint_stays_exactly_diagonal`, `test_octile_path_is_octilinear_by_construction_either_way_round` |
| 2000 golden shape pairs and their exact distances are replayed on every run, so the geometry core cannot drift and R3's router is a port rather than a rewrite | `test_route_geom.py::test_the_golden_vectors_replay_bit_for_bit`, `tests/fixtures/geom_vectors.json` |
| A `Shape` is its points' own hull, in hull order — not merely "every triple turns left", which a self-intersecting star also satisfies while the containment every clearance rests on is wrong by 0.68 mm; a doubled point is not a legal `Path`, and `is_octilinear`, `turn_ok` and `legs_ok` are three judges that cannot disagree about the same path | `test_route_geom.py::test_a_star_wound_point_list_is_not_a_hull_even_though_every_triple_turns_left`, `test_the_three_judges_agree_about_a_doubled_point`, `test_legs_ok_is_the_third_judge_and_refuses_exactly_what_kicad_counts` |
| A clearance answer does not depend on which argument is which, and the one number a report prints is a function of the geometry alone: the radii are summed smallest-first and subtracted as one exactly-rounded sum, and a touching pair prints `0.0` and never `-0.0` | `test_route_geom.py::test_clears_and_gap_do_not_care_which_argument_is_which`, `test_gap_never_prints_a_negative_zero_for_shapes_that_touch`, `test_property_the_module_is_deterministic` |
| A pad is the copper KiCad draws, not the `(size ...)` it declares: a USB-C shield pad is its 0.7 x 1.4 mm `gr_poly`, an oval drill is a capsule, an NPTH is a hole with no copper, a chamfer is ignored as a superset — and all 397 pads of the five boards round-trip | `test_route_scene.py` (one test per row of `docs/r2-design.md` A.1), `test_every_pad_of_every_board_is_read_and_the_census_is_the_one_e1_counted` |
| Every distance requirement comes from one table, and the table is at least every `clearance` and `creepage` rule pcbc hands KiCad — with the one rule written to *lower* a number (a footprint's own pads) named and exempted | `test_route_scene.py::test_clearance_table_covers_every_written_rule`, `test_a_synthetic_board_with_every_kind_exercises_creepage_and_isolation` |
| A candidate is judged by five rules in one place: copper, hole to copper, hole to hole (same net included), the advisory mask dam, and the board edge measured to the nominal Edge.Cuts line; the scene is sorted so `item.id` is the tie-break and the bucket index never misses what a linear scan would find | `test_route_scene.py::test_a_candidate_over_a_foreign_pad_is_refused_and_the_worst_clash_is_the_one_reported`, `test_two_items_on_one_net_skip_the_copper_rule_and_never_the_hole_rules`, `test_the_index_never_misses_anything_a_linear_scan_would_find` |
| A pattern leaves a pad by an exit, never from its centre: axis-aligned, far enough out to be copper KiCad accepts, in a fixed order, and an exit that cannot be drawn is dropped. A fanout lane may be crossed and not run along | `test_route_scene.py::test_a_pad_exit_leaves_far_enough_to_be_copper_and_in_a_fixed_order`, `test_an_exit_that_cannot_be_drawn_is_dropped`, `test_the_lanes_of_a_closed_row_are_obstacles_the_router_may_cross_and_not_run_along` |
| Which offsets a track may take is a closed form, not a search, and it never offers one `clears` refuses (swept against it at 0.01 mm); who still needs the router is computed from the copper, never declared | `test_route_scene.py::test_free_intervals_never_offers_an_offset_clears_refuses`, `test_a_placed_board_is_open_and_a_routed_one_is_not` |
| The geometry core agrees with the arbiter on real copper: every clearance, hole, edge and short error KiCad finds on the routed examples is one the checker also rejects — the four c3_usb clearance errors at exactly the millimetre KiCad prints — and around four real board pads KiCad's air is never less than pcbc's, 25 of 32 probes to the last digit | `test_route_scene.py::test_the_checker_rejects_every_copper_error_kicad_finds`, `test_route_geom.py::test_kicad_measures_the_same_air_around_a_real_pad_as_the_shape_model_does` |
| The fanout's copper goes out through the shared emitter and its footprints come from the scene, and it is byte-identical on all five boards: the new core agrees with the code that already works | `test_route_scene.py::test_the_fanout_writes_the_same_copper_through_the_new_core`, `test_fanout.py` |
| pcbc writes the short two-pad nets itself, before the router runs and locked: a stub out of each pad's own exit, one of seven link shapes between them, the first that clears and no scoring anywhere — so the same placed board gives byte-identical copper | `test_patterns.py::test_a_link_is_one_of_b0s_seven_shapes_in_b0s_order`, `test_blinky_is_one_hop_and_nothing_is_left_over`, `test_the_board_is_a_pure_function_of_the_placed_board` |
| A hop is a hop when the pads are within 6 mm, or when the straight line between them is the route; past that, a net whose exits have no straight line between them is a route and the router's — letting one through locked 33 mm across the DS2 Addon and left `GND` unable to reach five pads | `test_patterns.py::test_past_hop_mm_only_the_straight_line_counts`, `test_the_ds2_addon_hops_exactly_its_ten_local_two_pad_nets` |
| A hop that would walk more than 1.5x the distance between its pads refuses instead: a pattern never degrades, and copper that walks is a routing problem wearing a pattern's clothes | `test_patterns.py::test_a_hop_that_walks_is_not_a_hop` |
| Where a link meets an axis-aligned pad stub at a right angle the corner is **mitred** into two 45s, so pcbc never writes the corner its own `track_angle (min 135)` rule was written to catch | `test_patterns.py::test_a_right_angle_where_copper_leaves_a_pad_is_mitred_not_written`, `test_no_board_writes_a_corner_kicads_own_angle_rule_would_count` |
| Every refusal names the rule that decided it, the number it measured against the number it needed, and what it tried — no edit — and a refused net gets no copper at all | `test_patterns.py::test_bucks_en_is_refused_and_the_refusal_is_a_move`, `test_a_hop_refuses_rather_than_reordering_or_narrowing` |
| pcbc's own copper is checked against the whole board by pcbc's own geometry before KiCad ever sees it, and a failure raises rather than writes | `test_patterns.py::test_the_stage_checks_its_own_copper_and_raises_rather_than_writes`, `test_examples_fab.py::test_example_builds_to_fab` |
| Why each piece of copper exists survives both rewrites the board gets: `layout/<board>/routed/copper.json` is keyed by geometry, its uuids are kept through `pin_copper_ids` and the gate, and the copper bar reports what pcbc owns against what is left over | `test_patterns.py::test_a_pieces_key_survives_the_two_rewrites_the_board_gets`, `test_examples_fab.py::test_example_builds_to_fab` |
| pcbc welds every SMD pad on a plane net to its plane itself, one via per pad, straight out of the pad on the axis at the escape's own distance — and a through-hole pad is skipped with a printed reason, because its barrel already reaches every layer | `test_patterns.py::test_every_smd_pad_on_a_plane_net_gets_a_via_of_its_own`, `test_a_through_hole_plane_pad_is_skipped_and_the_report_says_why`, `test_a_tap_leaves_its_pad_by_fanouts_own_distance_and_is_exactly_axis_aligned` |
| A tap gets the smallest via whose current rating covers **one pad's share** of the net's current, capped at the net's class via — node's 47 ground pads share 1 A, so 0.0213 A each against the 0.527 A a 0.2 mm barrel carries | `test_patterns.py::test_a_tap_via_is_the_smallest_via_that_carries_one_pads_share`, `test_a_tap_of_the_wrong_size_fails_the_self_check` |
| No tap ever lands in a pad (the fab refuses a via in a passive's pad outright, and the copper rule does not ask the question for a pad of its own net), and no two holes on the board come closer than the fab's hole-to-hole, the connector's unnumbered mounting holes included | `test_patterns.py::test_no_tap_via_sits_inside_a_pad`, `test_two_taps_keep_the_fabs_hole_to_hole_and_so_does_a_mounting_hole` |
| The taps go down after the plane pours and before the router, and the relax pass last: the native stage order is pre (hops), fanout, mid (spines), pours, post (taps), router, final (stitch), relax | `test_patterns.py::test_the_native_stage_order_is_pre_fanout_mid_pours_post_router_final_relax` |
| A plane judges nothing until it is filled: on two layers a tap the pour will not reach is refused before it is written, and on every board the gate's own filled copper is checked back — each plane still one island **of the area it was**, each tap via's whole **ring** inside its own net's copper, each plane present at all — and `pcbc build` asks both, not only the suite | `test_patterns.py::test_a_tap_the_pour_cannot_reach_is_refused_before_it_is_written`, `test_the_plane_a_tap_lands_in_is_still_one_island`, `test_examples_fab.py::test_example_builds_to_fab` |
| A tap never cuts the plane it does **not** join: a row of vias at a footprint's own pitch merges its antipads into a slot, so a site whose antipad comes within the zone's `min_thickness` of another hole's is refused and the row steps out of line — node's `U1` column staggers 0.30 mm and its 3V3 plane keeps a path that an 8.74 mm slot had severed | `test_patterns.py::test_a_tap_never_merges_its_antipad_into_a_neighbours_in_a_plane_it_does_not_join`, `test_a_zone_header_is_read_for_the_numbers_a_fill_will_use` |
| A via may **cross** a fanout lane and never sit in one — it has no run length to budget, so occupancy is the test — and the self-check asks the same of a via as of a segment | `test_patterns.py::test_a_via_may_not_sit_in_a_fanout_lane_at_all` |
| A via that only breaks a pad's edge is still a via in a pad: the fab stage measures the **copper the pad draws** and refuses any overlap on a passive, whatever its reference is spelled like | `test_fab_via_in_pad.py::test_a_via_that_only_breaks_a_pads_edge_is_a_hit_and_says_it_is_partial`, `test_the_blocker_list_reads_the_part_and_not_the_spelling_of_its_reference`, `test_examples_fab.py::test_example_builds_to_fab` |
| Every via is tented, front and back, because pcbc says so and not because KiCad defaults to it — a tap's ring sits at the fab's clearance from the pad it welds, so an open barrel would share that pad's mask opening | `test_seed.py::test_the_seeded_board_declares_its_own_via_tenting`, `test_examples_fab.py::test_example_builds_to_fab` |
| pcbc lays the power nets itself, after the fanout and before the router (`patterns/spine.py`): a net with three or more pads, no plane and a class at least 0.4 mm wide gets a trunk at the **class width** with a branch to every other pad — a straight trunk on a lane the free-interval sweep proves free if one fits, the stations linked pairwise along their own principal axis if not | `test_patterns.py::test_a_spine_is_a_wide_power_net_with_three_or_more_pads_and_no_plane`, `test_the_comb_is_the_first_form_and_it_fits_no_net_on_these_boards` |
| A spine never necks. The trunk is the class width from end to end, and the only copper allowed to neck is a rib into a **bypass pad** — a declared two-terminal passive whose other pin is a return — because what a branch carries is a property of the pin and not of the pad count: an even share would have handed buck's `U1.3`, the regulator pin that draws the whole 2 A, a 0.532 mm rib rated 1.513 A | `test_patterns.py::test_a_trunk_carries_the_whole_net_and_a_branch_its_own_share`, `test_no_spine_copper_is_ever_narrower_than_its_class`, `test_a_trunk_narrower_than_its_current_refuses_rather_than_being_written` |
| A `Path` with a current is judged by its **narrowest series copper** and not its widest track, in amps rather than millimetres so a via counts too: the widest-bottleneck path between its stations (one row per link of a draws-Path, at that link's current), each track on the curve its width came from and each via on `via_amps`; a net carries no current of its own, so a net no current Path names has no row, and a poured net's copper is the pour (`not rated: pour`; its station joints are gated instead, `docs/physics-subjects.md` PR 8) | `test_ampacity.py::test_a_net_is_as_good_as_its_narrowest_series_copper_and_not_its_widest`, `test_a_via_on_a_power_path_carries_its_own_current_and_a_stitch_cluster_carries_together`, `test_a_net_with_no_path_current_has_no_row_poured_or_not`, `test_paths_compile.py::test_e23_a_tap_short_of_its_draw_fails_the_gate` |
| The ampacity **gate** judges the copper pcbc itself wrote, off `routed/copper.json`, where a neck is a bug a pattern committed — and it is re-run per build with that copper declared narrow, so a gate that cannot fail fails the suite | `test_dru.py::test_power_ampacity_gates_the_copper_pcbc_wrote_and_not_the_nets_widest_track`, `test_examples_fab.py::test_example_builds_to_fab` |
| A rail that cannot carry its declared current is a **warning in the build's own output** (the JSON key is still `power`, printed on stderr as `power:`), not a line in a file nobody opened: only the failing nets, each naming the **coordinate** of the narrowest copper rather than the pad pair that found it, what it carries against what is declared, and how much of the net is under its class width — facts, no edit (`docs/direction.md` §7b). `--strict-power` makes it stop the build instead, which is the default R3's maze router earns | `test_ampacity.py::test_power_moves_says_only_what_is_wrong_and_what_to_edit`, `test_the_pour_move_is_only_offered_where_pcbc_actually_pours`, `test_the_move_names_where_the_copper_is_and_not_the_pair_that_found_it`, `test_an_unmeasured_net_is_not_a_shortfall`, `test_cli.py::test_build_prints_the_power_moves_on_stderr_and_still_exits_zero`, `test_examples_fab.py::test_example_builds_to_fab` |
| A `Board(planes=...)` the router will never honour is refused at the board line: `planes=` on two layers, where the route stage pours only `GND` on `B.Cu` itself, and a layer the stackup does not have. The ampacity exemption reads the **zone in the routed file** and never the declaration, so a plane that produced no pour cannot silence the rail it was declared for | `test_constraints.py::test_a_plane_the_router_will_never_pour_is_refused_at_the_board_line`, `test_ampacity.py::test_a_declared_plane_never_exempts_a_net_that_has_no_zone` |
| A trunk's lane has to be **on the board**: on a diagonal the across range shrinks as you move along it, so the window is the attainable range over the span and not the outline's bounding box, less the trunk's own half width — and the refusal names the lane's coordinate on the across axis, which is the one number a `Place()` acts on | `test_patterns.py::test_a_diagonal_trunk_window_is_the_board_and_not_its_bounding_box`, `test_a_spine_refusal_is_a_move` |
| What a pattern joined is counted off its **copper**, not off the calls that returned something — a link running over a third station of its own net connects it for free — and the leftover's own millimetres, segments and staircases are carried per net beside the totals, so a pattern that adds to the router's route rather than replacing it is a number that moved | `test_examples_fab.py::test_example_builds_to_fab`, `docs/r2-measurements.md` S7r |
| Same-net copper closer than the process floor with bare laminate across it is counted — the one clearance question pcbc skips by design and KiCad exempts outright — with mitre corners removed by sampling the gap rather than by assumption | `test_ampacity.py::test_same_net_copper_closer_than_the_floor_is_counted_unless_copper_fills_it`, `test_examples_fab.py::test_example_builds_to_fab` |
| A backbone is one growing run and not a bag of links, because a middle station is a T-junction whose corner is a corner: it is spliced and mitred and the whole run re-judged, or it writes the 90-degree turn pcbc's own rule was written to catch. Where two pads sit closer together than their own exits, the straight centre line between them is tried first — three of buck's four `VIN` links have no other shape | `test_patterns.py::test_a_backbone_is_one_run_so_the_turn_at_a_station_is_mitred`, `test_two_crowded_pads_get_the_centre_line_and_roomy_ones_do_not` |
| A spine that cannot finish keeps both halves and hands the rest to the router, with one refusal naming the first link it could not make, the lanes the sweep found, the blockers worst first, and no edit | `test_patterns.py::test_a_partial_spine_keeps_both_halves_and_hands_the_rest_to_krt`, `test_a_spine_refusal_is_a_move` |
| Where a pattern makes a neighbour worse the number is pinned, not summarised: per-net detour (a max hides every net under it), pcbc's own 135-degree corner count, how many tap stubs are in the width warnings, and how many pattern vias sit in another part's courtyard | `test_examples_fab.py::test_example_builds_to_fab`, `docs/r2-measurements.md` S5r |

The native generator (N0: what it does and does not do yet) is `docs/native-plan.md`. What the external router it replaced taught the tool is in `docs/copper-plan.md`. The plan for pcbc's own constraint-first router, with the requirements every routing practice imposes and what KiCad 10 can enforce as rules, is `docs/router-plan.md`.

### Constraints

The AI never types a width, a clearance or a pair gap. It states intent, one line per net or group, and `constraints.py` turns the line into numbers from the stackup (`stackup.py`: JLC's own dielectrics, Hammerstad-Jensen / Wadell / Ghione-Naldi impedance, IPC-2152 with the IPC-2221 floor, IPC-2221B Table 6-1 and IEC 60664-1 for voltage). The same numbers are enforced three times with no second copy: at placement before any copper exists (`route_checks.py`), in the router's plan, and in KiCad's own rule file (`dru.py`), so the arbiter judges exactly what the router obeyed. Every formula, its reference and its calibration against JLC's published rows is in `docs/constraints.md`; the design is `docs/r1-design.md`.

```python
NetReq("VBUS", "3V3", kind="power", volts=5)                       # clearance row; no current: a node has none
NetReq("GND", kind="power")                                         # a Ground() net takes no volts= (it is the 0 V)
NetReq("HV+", "HV-", kind="power", volts=300)                       # clearance and creepage rows
NetReq("SW", kind="switch_node")                                    # span, hot loop budget, routed first
NetReq("FB", "AIN0", kind="analog", keep_clear_of="SW", keep_clear_mm=3)  # a keep-away is node to node
NetReq("SDA", "SCL", kind="i2c", pf_max=400)                        # length from capacitance
Pair("USB_DP", "USB_DN", kind="usb_hs", z_diff_ohm=90)              # 90 ohm +-15 %, skew 0.5, uncoupled 2
Pair("SENSE_P", "SENSE_N", z_diff_ohm=100, match_mm=0.3)            # a bare pair: its own numbers, +-10 %
Bus("SCK", "MOSI", "MISO", kind="spi", clock="SCK")                 # matched to the clock, 2.5 mm
Bus("D0", "D1", "D2", "D3", match_mm=1.0, clock="CLK")
Path("VDDA", "J2.1", "C4.1", "U1.12")                               # feed order: cap before pin
Path("5V", "L1.2", "C_OUT1.1", "J_OUT.1", amps=2)                   # a current on these links: width, via group
Path("5V", "U1.OUT", "U2.VDD", "J_OUT.1", amps={"U2.VDD": 0.3, "J_OUT.1": 1})  # draws: each link carries what is drawn beyond it
Path("3V3", "U2.VOUT", "J_LOAD.1", amps=1)                          # on a pour: each station's joint to it is sized
Path("5V", "C_OUT1.1", "R_FB_TOP.1", kind="feedback")               # a thin tap that leaves the rail at the cap
Path("CLK", "U1.CLK", "U2.CLK", z_se_ohm=50, length_mm=40, vias_max=2)  # copper fields are a path's
Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2", mm2=20)              # a hot-loop area check on named pads
Isolation("primary", "secondary", volts=250, across=("U7",), slot=True)  # two Regions, the isolators that span them
Guard("AIN0", stitch_mm=2.5)
```

**Every property has one home** (`docs/physics-subjects.md`). A `NetReq` holds what is the same at every pad of a node:
its kind (`generic` (`digital`, `default`), `power`, `switch_node`, `analog`, `clock`, `i2c`), `volts` and the clearance
they imply, the span `max_mm=`, the keep-away `keep_clear_of=`/`keep_clear_mm=` (net to net), `pf_max=`, `rise_ps=` and
`class_name=`. A `Path(net, *pads, ...)` holds what belongs to the copper **between named pads**, in feed order: `amps=`
(a number, or `{station: A}` draws) and `temp_rise_c=`, `vias=`, `vias_max=`, `layers=`, `reference=` (one layer's
plane), `z_se_ohm=`, `length_mm=`, and `kind="feedback"`/`"sense"` for a branch that carries a measurement. A `Pair`
holds what holds for two paths at once (`kind="usb_hs"`, `z_diff_ohm=`, `match_mm=`, `uncoupled_mm=`, `gap_mm=`,
`layers=`, `reference=`, `length_mm=` per member, `vias=`, `vias_max=`), and a NetReq naming both of its nets (and no
other) gives them their node facts; a `Bus` what times two or more (`kind="spi"`, `match_mm=`, `clock=`, `length_mm=`
per member), a net being timed by one Pair or one Bus; a `Loop` a loop's area (`mm2=`). A property written on the wrong subject is refused with the facts of
where it belongs (`amps=` on a NetReq names every pad the NetReq covers; `z_diff_ohm=` on a NetReq is a Pair field;
`keep_clear_of=` on a Path: every branch of the net is one node; `autoroute=` was the old router's switch). A pair
member with three or more pads, and a bus member, has exactly one Path naming its stations.

A net carries no current of its own: a branch no path names is the class floor (`max(0.16, track_min)`) at the
stackup via, and the report lists it with what it carries. A sense path touches the rest of its net only inside its
first station's pad; a path with `amps=` is met only inside its station pads. At a layer change a current crosses,
the router places the flow-through via group the current needs (the count from `via_barrel`, judged at the worst
barrel) and prices it like length: more than one via is never a reason to refuse. On a poured rail (`Board(planes=)`,
or the two-layer back GND pour) the pour is the copper between the stations (`not rated: pour`); each station's
joint to it is sized for its own draw (an SMD pad's tap gets `ceil(A / via)` stackup vias, a through-hole pad's
barrel is rated as it is) and the emitted board is gated on it. A return current in a poured ground is not
declared. `Path()` replaced `Chain()`: a `Chain()` line is refused at load, stating that `Chain()` is now `Path()`
(no rewritten line). An unknown kwarg (`amp=` for `amps=`), an unknown kind, a `Path` pad off its net, a `Bus` clock
outside the bus, an `Isolation` side that is not a `Region` or a part on neither side: each is a `pcbc check` failure
naming the `board.py` line. Nothing is dropped silently, and a later `NetReq` never overwrites an earlier class's
numbers (it gets `Power_2`, and the report says so).

**The owner's decisions of 2026-10-01** (`docs/direction.md` §5b, *"ok do 1-4"*). (1) **Pad neck**: where a path meets a
pad narrower than its width, its copper may run at no more than the pad's own width across the exit for at most
`constraints.PAD_NECK_MAX_MM` (1.0 mm) past the pad's edge, ending in full-width copper of the path, a via of it or a
pour of the net; the router draws one only when no full-width route exists, the emitted board's check accepts a narrow
piece only under those limits (every other piece narrower than its path fails), the fab ampacity measurement rates a
neck like its pad, and every neck is listed (route step `necks`, `FAB_NOTES.md`). (2) **Switch-node copper** may change
layer through the via group its current needs; its area is priced as before and measured per layer (`switch_copper`).
(3) **2 oz stackups**: `jlcpcb_2l_2oz`, `jlcpcb_4l_2oz` (JLC04162H-7628), `jlcpcb_4l_2oz_3313` beside the 1 oz rungs, with
JLC's 2 oz limits; every current width names its stackup (`1 oz jlcpcb_2l_1oz`). (4) **Exit corridor**: a `Place(to=)`
part keeps its copper out of the exit corridor of the target's other pads a `Path()` starts or ends on (path width, or
the neck's at the pad, plus two clearances, out along each exit on the pad's layers, as far as the path needs to turn);
declared CSS/absolute/edge places are never moved, and declared parts closing every exit of such a pad stop placement
with an error. Constants and sources:
`docs/constraints.md`, "Paths".

`pcbc check board.py --constraints` prints, after the check line, every number a line became, one per line with its source, sorted by net; `--json` prints the same `ConstraintSet` as a document; `pcbc pcb --constraints` prints them after the warnings; `pcbc build` carries them in the `check` step. Node:

```
USB_DP: pair with USB_DN, 0.2303 mm wide, gap 0.15 mm on F.Cu over In1.Cu (GND): 90 ohm (hj_coupled_microstrip x 0.8836 JLC04161H-7628; JLC row 0.2332/0.15; target 90 +-15 %; Pair line 143)
USB_DP: clearance 0.18 mm (class_floor hole_clearance 0.25 - ring 0.075 + 0.005)
USB_DP: via 0.35/0.2 mm (stackup jlcpcb_4l_1oz), at most 2 (preset usb_hs) [soft: warning in R1]
USB_DP: skew 0.5 mm (preset usb_hs; TI usb_layout_basics) [soft: warning in R1]
USB_DP: uncoupled 2 mm (preset usb_hs; TI usb_layout_basics) [soft: warning in R1]
USB_DP: length none (no length_mm= on Pair line 143 or on a Path of USB_DP)
VBUS: width 0.16 mm (class_floor max(0.16, track_min 0.0889))
VBUS: path J1.VBUS -> U2.VIN (Path line 147): width 0.4 mm on F.Cu (pcbc_floor amps >= 0.2; plane 0.430 at 0.2104 mm In1.Cu), 0.4 mm on B.Cu (pcbc_floor amps >= 0.2; plane 0.430 at 0.2104 mm In2.Cu); 2 vias per layer change, flow-through at 1.3 mm pitch, worst barrel 0.500 A of 0.871 (via_barrel 0.4/0.018 mm at 10 C; lumped DC model); J1.VBUS's pads joined at 1 A (join J1.A4B9~J1.B4A9, conservative: each pad carries part of the current)
VBUS: U2.3 is on no Path; its branch is 0.16 mm (class floor) and carries no declared current; a 0.16 mm branch carries 0.633 A on F.Cu (over In1.Cu (GND)) and 0.633 A on B.Cu (over In2.Cu (3V3)) at 10 C, not Path line 147's 1 A
3V3: path U2.VOUT -> J_LOAD.1 (Path line 160): the 3V3 pour on In2.Cu is the copper between its stations (not rated: pour); joints to the pour: U2.VOUT supplies 1 A: 2 vias 0.35/0.2 mm (via_barrel 0.527 A each at 10 C); J_LOAD.1 draws 1 A: its own barrel (1 mm drill; via_barrel 1.693 A at 10 C)
T_DIV: airwire 25 mm (preset analog)
T_DIV: keep_clear_of none
T_DIV: layers F.Cu, B.Cu (every layer no plane takes)
classes: Default 0.16/0.18, USB 0.2303/0.18 pair 0.2303/0.15, Power 0.16/0.2, Analog 0.16/0.2
rules: 12 written (2 error, 10 soft), canary on net 3V3
```

A number with no standard behind it says `pcbc default`; a formula off its calibrated rows says `uncalibrated` or `formula only`; a 2-layer USB pair that cannot reach 90 ohm says so (`USB_DP/USB_DN: 90 ohm needs 0.6937 mm members at gap 0.15 on jlcpcb_2l_1oz (formula only); pair written at the fab floor 0.127/0.127 = 119.2 ohm; fine for USB full speed, use Board(stackup="jlcpcb_4l_1oz") for high speed`) and is not a failure. `[soft: warning in R1]` marks a rule KiCad checks as a warning: `track_width`, `skew`, `via_count` budgets and `diff_pair_uncoupled` (there is no preset length rule: H.6) are counted by the copper bar and pinned per example, not gated, until the router can hold them (`docs/r1-design.md` H.3). Promotion: a soft rule that hits zero on the four examples and the DS2 Addon is switched to an error in the same PR that shows the zeros.

| Rule | Test |
|---|---|
| Every formula reproduces its reference: H&J microstrip with the thickness factor (54.660 ohm at JLC's 7628 row, as KiCad), coupled H&J even/odd, Wadell stripline (and the exact conformal map at t = 0), Ghione-Naldi CPWG, IPC-2152 (chart fit, board and plane modifiers), the via barrel, IPC-2221B 6-1, IEC 60664-1 F.1/F.2/F.5, I2C length from capacitance; 26 vectors with their tolerances | `test_stackup.py::test_vector_1_hj_textbook_alumina_line` … `test_vector_26_existing_pins_unchanged` |
| The stackups are JLC's own (7628, 3313, 2116, 1080, the 2-layer core; 2 oz: JLC04162H-7628 and -3313 and the 2-layer 2 oz core), by name and JLC code, and the 1 oz fab limits are unchanged; the bias is fitted to JLC's published rows and printed on every number it touches | `test_stackup.py::test_the_five_stackups_and_their_jlc_codes`, `test_the_bias_and_the_published_rows`, `test_the_fab_limits_are_todays_and_jlcs_own_are_for_the_report` |
| A pair the stackup cannot reach is clamped to the fab floor, `controlled=False`, and the report says so instead of printing 90 ohm | `test_stackup.py::test_vector_10_the_pair_fit_clamp_on_two_layers`, `test_constraints.py::test_c3_usb_keeps_its_two_layer_pair_and_its_report_stops_lying` |
| The five boards keep today's classes and nets byte for byte; node's USB pair is the one change (0.2303 / 0.15 on JLC04161H-7628) | `test_constraints.py::test_the_five_boards_keep_todays_classes_and_nets`, `test_to_dict_round_trips_identically_on_two_compiles` |
| Every kind compiles on two and four layers and each number's line is pinned with its source; node's, buck's and the DS2 Addon's lines are pinned | `test_constraints.py::test_every_kind_compiles_on_two_layers_and_its_lines_are_pinned`, `test_every_kind_compiles_on_four_layers_and_its_lines_are_pinned`, `test_node_lines_are_pinned`, `test_buck_lines_are_pinned`, `test_ds2_addon_lines_are_pinned` |
| An unknown kwarg is refused with a did-you-mean, a kind-foreign kwarg with the list it takes, an unknown kind with the known ones, each citing the line; every refusal of a `Pair`, `Bus`, `Path`, `Isolation` line is pinned | `test_constraints.py::test_an_unknown_kwarg_is_refused_with_the_did_you_mean_line`, `test_a_kind_foreign_kwarg_and_an_unknown_kind_are_refused_citing_the_line`, `test_every_refusal_of_a4_is_pinned`, `test_chain_on_the_ds2_addon_validates_its_pads_against_the_net`, `test_isolation_refusals_name_the_part_and_the_short` |
| `volts=48` gets the 0.6 mm IPC-2221B row and no creepage rule; `volts=250` gets 1.25 mm and 2.5 mm creepage; a `Pair` overrides only its own fields and says so | `test_constraints.py::test_a_netreq_at_48_v_gets_0_6_and_no_creepage_and_250_v_gets_1_25_and_2_5`, `test_pair_bus_chain_and_guard_load_validate_and_override_never_silently` |
| A controlled pair on four layers wants its reference plane declared (`Board(planes=[("GND", "In1.Cu")])`) or `check` refuses | `test_constraints.py::test_a_controlled_pair_on_four_layers_wants_its_plane_declared` |
| `pcbc check --constraints` prints every number with its source after the check line; `--json` is the `ConstraintSet`; a refusal exits 1 and a caveat does not; `pcbc pcb --constraints` and the build's check step carry the same lines | `test_cli.py::test_check_constraints_prints_every_number_with_its_source`, `test_check_constraints_json_prints_the_constraintset_with_its_keys`, `test_check_constraints_exit_code_is_checks_and_a_caveat_is_not_a_failure`, `test_pcb_constraints_prints_the_lines_and_json_carries_the_constraintset`, `test_build_check_step_carries_the_constraint_lines` |
| E.1–E.2 The geometry rules (`track_segment_length (min 0.2mm)`, `track_angle (min 135)`, no unit) are warnings on every board | `test_copper_rules.py::test_pcbc_writes_the_geometry_rules_and_a_canary_that_must_fire`, `test_dru.py` |
| E.3 Every class wider than the fab floor gets `track_width (min)` by `hasNetclass`, a warning (soft) | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.4 Every keep-away is a `clearance (min)` between the class and the other net, a footprint's own pads exempt | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.5 Voltage clearance is the class row in `.kicad_pro` (`max(kind, IPC-2221B 6-1)`), never a duplicate rule | `test_constraints.py::test_a_netreq_at_48_v_gets_0_6_and_no_creepage_and_250_v_gets_1_25_and_2_5`, `test_stackup.py::test_vector_22_ipc2221_table_6_1_clearance`, `test_dru.py` |
| E.6 A class at 60 V or more gets `creepage (min)` against every other class | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.7 `length_mm=` and the I2C budget become `length (max)` per net, an error; `max_mm` never does | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.8 Every pair and bus gets `skew (max)` over its members, a warning (soft) | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.9 Every no-via net gets `via_count (max 0)`, an error | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.10 A via budget (a `usb_hs` pair's 2, a whole-node `Path`'s `vias_max=`) is `via_count (max n)`, a warning (soft) | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.11 Every pair gets `diff_pair_gap (min/opt)` by `hasNetclass` | `test_dru.py::test_todays_rules_are_still_written_unchanged_and_the_examples_lists_are_pinned`, `test_dru.py` |
| E.12 Every pair gets `diff_pair_uncoupled (max)`, a warning (soft) | `test_dru.py::test_every_row_of_e_is_pinned_on_two_layers`, `test_every_row_of_e_is_pinned_on_four_layers` |
| E.13–E.14 An `Isolation` writes `clearance` and `creepage` between the two sides' nets (no creepage rule with `slot=True`: the slot is the path) | `test_dru.py::test_isolation_rows_e13_to_e15_are_pinned`, `test_kicad_resolves_creepage_per_net_pair_so_the_own_pads_exemption_is_dead` |
| E.15 An `Isolation` writes a rule area `ISO_{a}_{b}` over the corridor with `disallow track via zone`, and the zone is in the placed board | `test_constraints.py::test_isolation_sides_come_from_place_lines_and_the_corridor_is_a_rule_area`, `test_dru.py` |
| E.16 A footprint's own pads are held to the fab floor, after every clearance rule so it wins | `test_copper_rules.py::test_design_rules_exempt_a_footprints_own_pads_down_to_the_floor` |
| E.17 The canary (`length (max 0.001mm)` on one net) is last and must fire, or the gate fails; `validate` refuses `(min 135deg)`, an unknown constraint, a duplicate name before any write | `test_copper_rules.py::test_pcbc_writes_the_geometry_rules_and_a_canary_that_must_fire`, `test_dru.py` |
| E.18 `hole_to_hole` is an error in pcbc's project | `test_fanout.py::test_kicad_finds_no_copper_error_in_the_fanned_board` |
| E.19 Fiducial masks and keepouts are KiCad keepout zones | `test_copper_rules.py::test_fiducials_take_free_corners_and_are_kept_clear` |
| E: each rule kind written alone into the built DS2 board on a violating fixture, then all together, the canary firing every time; `seed` and `apply` write identical class rows and the examples' `.kicad_pro` files do not change; the gate returns `soft` and `rules` counts and the examples' counts are pinned beside the bar | `test_dru.py` (kicad-marked), `test_examples_fab.py` |
| F.1 Airwire length and skew: a net over `max_mm` or a pair/bus over `match_mm` is a warning before a track exists (c3_usb spread 0.096 mm) | `test_route_checks.py::test_the_whole_nets_airwire_is_held_to_max_mm`, `test_a_moved_esd_part_skews_the_pair_and_the_move_says_how_much_serpentine`, `test_a_move_never_asks_the_ai_to_undo_its_own_floorplan` |
| F.2 Path order, no stubs: `Path` stations lie in order along the feed with nothing between (each link's corridor at its own width); a pair or bus member with three or more pads and not exactly one `Path` is refused (E13), naming its pads and no order | `test_route_checks.py::test_ds2_chain_passes_as_placed_and_a_cap_after_the_pin_is_named`, `test_a_pad_in_the_chain_corridor_is_named`, `test_a_pair_member_with_no_path_is_refused_e13`, `test_a_pair_member_split_over_two_paths_is_refused_and_names_no_order` |
| Pad neck (≤ `PAD_NECK_MAX_MM` past the pad, no wider than the pad, into full-width copper / a via / a pour), drawn by the router only as a fallback, judged on the emitted board, rated like its pad by the fab measurement, listed; switch-node vias and copper area; the 2 oz stackups; the exit corridor kept by `Place(to=)` and the declared-placement error | `test_d14_decisions.py`, `test_stackup.py::test_the_2oz_stackups_are_jlcs_numbers_and_every_current_width_names_its_stackup` |
| Paths: every refusal of `docs/net-path-physics.md` §7 states the facts and proposes no edit (`test_refutation_r2.py::test_no_message_of_the_tool_proposes_an_edit` scans every message of `src/pcbc`); a `Chain()` line is refused with the fact that `Chain()` is now `Path()`; via groups by the lumped model; links route at their own width per layer | `test_path.py`, `test_paths_compile.py`, `test_via_groups.py`, `test_junctions.py` |
| F.3 A wide net (>= 0.4 mm) has a channel of width plus two clearances between its pads on some outer layer, or the pinch is named (node under 3 s) | `test_route_checks.py::test_a_boxed_pad_names_the_pinch`, `test_buck_wide_nets_have_their_channels_as_placed` |
| F.4 Decap loops are a `style:` note over 6 mm2; a hot loop over its budget is a warning naming the input cap or the low side and the Place lines that put both there (buck 3.3 mm2) | `test_route_checks.py::test_buck_hot_loop_is_measured_and_noted`, `test_a_far_input_cap_opens_the_hot_loop` |
| F.5 A keep-away is measured pad to pad and to courtyards, a footprint's own pads exempt (buck FB to the boot cap: 1.62 mm) | `test_route_checks.py::test_keep_away_from_the_switch_node_names_the_boot_cap` |
| F.6 A controlled net's pads sit over its reference plane, outside any keepout that forbids copper; on 2L the pour is the reference | `test_constraints.py::test_a_controlled_pair_on_four_layers_wants_its_plane_declared`, `test_route_checks.py` |
| F.7 An `Isolation`'s Regions are at least clearance and creepage apart along one axis, every part on its side, an `across` part spanning the gap; the rule area matches the placed gap | `test_route_checks.py::test_isolation_regions_keep_the_creepage_gap_and_parts_stay_on_their_side` |

Blinky is a 40×25 mm 2-layer LED + resistor. `pcbc build` writes:

- `layout/blinky/seed/layout.kicad_pcb` — seed (every part on a grid, no copper; never the shipped board)
- `layout/blinky/schematic.kicad_sch`
- `layout/blinky/placed/` / `routed/`
- `layout/blinky/fab/` — Gerbers, `bom.csv`, `cpl.csv`, `FAB_NOTES.md`

This is a sibling of [pcb-space](https://github.com/RileyMcCarthy/pcb-space), which stays the Zener-era tool.

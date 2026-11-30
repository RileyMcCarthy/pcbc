# Audit against direction §0 (2026-10-24)

What pcbc does today, sorted by `docs/direction.md` §0: every check by where it should live (KiCad DRC, ngspice, an
external solver, or custom with its reason), every number by kind (physics requirement, fab limit, owner preference —
anything else is a rule of thumb), and every engine by whether an existing tool could replace it. Three read-only
audits on branch `direction-stack` (528aa04 + §0); the full tables are the appendices. Nothing below is adopted until
its known-answer test passes (§0.2).

## Findings

**Checks (Appendix A, 98 rows).** 44 belong in KiCad DRC or connectivity (9 already are), 4 in ngspice, 5 in an external
solver, 45 stay custom — and only 5 of those are physics or topology rules no tool expresses (sense/amps junctions, the
tee region, Path station order, the ground bridge, tap stubs). The rest of the custom set is build integrity, router
internals, reports, assembly and the owner's grid rules.

- **The build never runs ngspice.** The tee and current-share checks use a pure-Python nodal solver (`solve_py`); the
  ngspice path (`bench_b1`) is used by one test, through a hard-coded binary path.
- **Requirement-derived KiCad rules are written as warnings** (class width, skew, via budget, pair uncoupled length), and
  pcbc then gates the same requirements again in custom code. Under §0.3 a physics requirement is an error in KiCad, and
  the custom copy goes.
- **KiCad 10's rule language can express more than pcbc's code assumes** — documented, not yet tried on a pcbc board:
  `fromTo()` scopes length/width/clearance to the copper between two pads; `memberOfGroup()` can match pcbc's own role
  groups; `via_dangling` catches the floating-via cases four custom gates were written for; `assertion` covers layer and
  orientation rules; `kicad-cli pcb drc --schematic-parity` replaces the regex netlist parity.
- **Duplication:** clearance is judged six ways, current capacity by five models, "no via on a no-via link" in four
  places, the same ring-in-zone sampling is copied four times, and several requirements have a KiCad warning *and* a
  custom fatal gate.

**Numbers (Appendix B, 97).** 43 rules of thumb (6 of them dead code), 26 engine tuning, 12 standards in disguise, 6 owner
preferences, 5 physics requirements in disguise, 5 fab limits.

- **Silent defaults that break §0.3:** every `amps=` sized at a 10 °C rise and every `Thermal()` at 10 °C; a kindless
  `Pair()` gets 90 Ω / 0.5 mm / 2 mm credited to a line that never wrote them; `Board()` with no arguments picks a 4-layer
  JLC stackup; `volts=` is read as peak for clearance and as rms for creepage; `Isolation()` defaults to basic.
- **The rules of thumb that move boards most:** the 0.16 mm width/clearance floor on every undeclared net (against the
  stackup's own 0.127 / JLC's 0.10), 0.20 mm clearance on every power/analog/clock/i2c net, airwire limits that stop the
  place stage (switch node 8 mm, analog 25 mm), SPI skew 2.5 mm (the waist board's standing warning), the 15 mm F.Cu-only
  feedback preset, the current-copper floors (0.4/0.25 mm, 0.8/0.4 via, 10 °C), and `DECAP_MM` 2.5/5.0.
- **A router safety hole:** the legality search radius `_MAX_NEED` is 3 mm, so a clearance, creepage or keep-away larger
  than 3 mm (high voltage, reinforced isolation) is invisible to the router; KiCad catches it only at the end.

**Engines and tools (Appendix C).**

- **No existing router can sit behind `pcbc tool route` with pcbc's physics.** KiCad 10's push-and-shove router cannot be
  driven headless (the IPC API needs a running GUI and exposes routing only through `RunAction`, which its own source says
  is not an API). Freerouting (GPL-3, headless CLI, v2.5.0) routes whole boards from Specctra DSN, has no "route these
  nets only" option, and cannot hold per-link widths, via groups, station order, junction/tee rules or pairs-as-one while
  it searches; KiCad 10's CLI has no DSN export or SES import, so pcbc would write and read those itself.
- **Removing the router removes only the search** (`route_cost`, `route_relax`, `route_pair`, the search half of
  `route_native`, ~5.4k lines). The legality judge (`route_scene` + `route_geom` + `route_grid`, ~3.1k lines) stays either
  way: it is the millisecond inner-loop check both the router and an AI drawing copper need; KiCad is the arbiter at commit.
- **Tools worth a known-answer test:** scikit-rf (BSD-3) for microstrip and grounded CPW impedance (it has no coupled
  microstrip or stripline — those stay custom, checked against KiCad's own transline code); padne (GPL-3, 2.5D FEM DC
  voltage drop on KiCad boards) and KiPI (GPL-3, DC drop, PDN impedance, decap models; its mesher forbids commercial
  products) for poured nets and decoupling; FastHenry 3.0wr (MIT-licensed lineage) for loop inductance; openEMS +
  gerber2ems only at commit for unusual geometry. Elmer has no PCB pipeline and would need pcbc to mesh copper itself.
  GPL tools run as separate processes, never imported into MIT pcbc.
- **Keep custom, with reason:** relational placement (pcbc's own language), the schematic auto-layout (owner, §0.4), the
  KiCad writer (validated by KiCad's round trip; kicad-python needs the GUI in 10 and kiutils is GPL), JLC rotation by
  registration (stronger than hand-entered corrections), pattern copper (no physics-driven tool exists), the AI tool
  layer.

## Work list, in order

**A. Prove the tools first** (everything after depends on what they really do).
1. A KiCad 10 known-answer board that tries each rule pcbc would rely on: `fromTo` length and width on a branch, a tee and a
   pour; `memberOfGroup` on `pcbc:` groups; `assertion` (and whether it can do arithmetic); `via_dangling`;
   `diff_pair_uncoupled` on a split pair; silk-to-mask clearance; `physical_clearance` on same-net copper; and
   `--schematic-parity`.
2. ngspice in the build: replace `solve_py` with the `bench_b1` deck through ngspice found on PATH, not a hard-coded path.
3. Known-answer tests for scikit-rf (microstrip, CPWG) against published values, and for padne and KiPI on a simple
   copper strip and plane whose resistance and voltage drop are computed by hand.

**B. Remove the hidden numbers.**
4. Silent defaults become required inputs or a stated fact: `Board(stackup=)`, a kindless `Pair`'s impedance and skew,
   the temperature rise on `amps=` and `Thermal()`, the insulation class, peak versus rms volts.
5. New `board.py` inputs: rail ripple/tolerance and per-pin transient current; bus clock (and the parts' timing); a
   victim noise budget; the thermal environment; the safety environment; a manufacturer profile (courtyard gap,
   fiducials, silk-to-edge, slot web).
6. Replace each rule of thumb with its derivation: floors from the stackup; kind clearances from the voltage rows; SPI
   skew from the clock; decap distance and loop budgets from loop inductance (FastHenry/KiPI); feedback length from the
   rail tolerance (SPICE); airwire hard stops derived or removed; current floors from IPC and the stackup via.
7. Derive the router's legality radius from the largest compiled clearance (the 3 mm hole).
8. Delete the dead constants.

**C. Consolidate checks onto the tools** (each move only after its rule passed A1).
9. Requirement rules become KiCad errors; the custom duplicates go (clearance, connectivity, via-in-pad, the
   `via_dangling` family, width per link, length per Path, pair uncoupled length).
10. One current model: ngspice for unpoured nets, padne or KiPI for poured ones.
11. Impedance through scikit-rf where it applies; coupled microstrip and stripline stay custom, checked against KiCad's
    transline code.

**D. Is the router needed?** (§0.4)
12. Add `pcbc tool draw` (polylines with layer changes, judged by the same legality judge, budgets enforced) and a build
    switch that turns the router off (and one that turns pattern copper off).
13. Trial: arm A (router-assisted), arm B1 (draw only, patterns kept), arm B2 (draw only, no patterns, small boards), and
    optionally arm C (Freerouting behind `route` through pcbc's own DSN/SES). Starting from the batch result *and* from an
    empty board, on blinky, buck, c3_usb, node, then a region of the waist board; three runs each, same model and time
    box, an independent checker, and a decision rule fixed before running.

## Owner decisions (2026-10-24, recorded in `docs/direction.md` §0.4b)

1. **Router:** no threshold in advance — run the trial and log the keep/remove decision with its evidence in
   `docs/router-decision.md`.
2. **`draw`:** snaps the AI's points onto the grid and 0/45/90 as a guide and reports each move; it never errors for an
   off-angle point. It is the AI's router.
3. **GPL tools:** fine as separate processes, never imported or bundled; KiPI's Triangle mesher is not used on a board for
   sale unless replaced or licensed; installs are approved by the owner first.
4. **Width standard:** configurable (IPC-2221, IPC-2152, or the larger); the larger stays the written default.

## Appendices

- A — every check: `docs/audit-checks.md`
- B — every number: `docs/audit-numbers.md`
- C — engines, existing tools (with sources) and the router trial design: `docs/audit-engines.md`

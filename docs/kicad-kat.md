# KiCad 10 known-answer tests: what custom rules and `kicad-cli` actually check

Audit item A1 (`docs/audit.md`, branch `direction-stack`): before pcbc moves any custom check onto a KiCad
custom rule (`.kicad_dru`) or a `kicad-cli` option, prove on the smallest possible boards what KiCad really
reports. `docs/direction.md` §0.2: a tool is adopted only after a known-answer test, so a wrong translation
cannot hide behind a validated tool.

Measured 2026-10-24 with **kicad-cli 10.0.6** (macOS). Re-measured 2026-11-30 with **kicad-cli 10.0.8** (the CI
runner, ubuntu-24.04): two answers changed, and the tests pin each release's. `fromTo` now scopes `track_width`,
`clearance` and `assertion` to the path's copper (rows 2 and 3a), and an item-level pad exemption now reaches
`creepage` (`tests/test_dru.py`). 10.0.7 was not measured. Pinned by `tests/test_kicad_kat.py`; the boards are
plain s-expressions under `tests/fixtures/kicad_kat/`, written by `make_kat.py` (nothing from pcbc's emitter,
so each verdict is KiCad's alone), with a passing and a failing board per capability.

```
PCBC_REQUIRE_KICAD=1 pytest tests/test_kicad_kat.py          # ~90 kicad-cli runs, 8 at a time
python tests/fixtures/kicad_kat/make_kat.py OUT [CASE ...]   # write boards to open in KiCad's editor
```

## Results

| # | Capability | Verdict | The rule text that works |
|---|---|---|---|
| 1 | `length` scoped by `fromTo` | **Partly.** Exact on a tree: straight (30 mm), straight through a tee with the branch left out (30 of 38 mm), turning at a tee (15 + 8 = 23 mm), through a third pad (30 mm). **Silent** when an end is reached through a pour (no path, no message: a 22 mm link passes a 1 mm budget). **Wrong and non-deterministic** on a loop (30 or 35 mm between runs of one file; the paths are 30 and 40). The pad is `U1-1`; the `R1-Pad1` form KiCad's own syntax help shows matches nothing, silently. | `(rule "len" (constraint length (max 20mm)) (condition "A.fromTo('U1-1','U2-1')"))` |
| 1b | `length` scoped by `memberOfGroup` | **Works** (the alternative): sums the group's copper per net: 30 mm for the U1-U2 link of a tee, 22 mm for a link that ends in a pour. | `(condition "A.memberOfGroup('pcbc:path:U1.1')")` |
| 2 | `track_width` (min) and `clearance` scoped by `fromTo` | **10.0.6: not at all.** `A.fromTo()` is never true outside the length checks (`length`, `skew`, `via_count`): both rules report nothing on a path that breaks them, with or without a length rule in the file. `assertion` with `fromTo` is silent too. **10.0.8: yes**, to the path's copper: the U1-U2 path's two tracks fail the width rule and the branch off it does not; only the HV track beside the path is a clearance hit (12 of 12 runs). | 10.0.8: `(constraint track_width (min 0.4mm)) (condition "A.fromTo('U1-1','U2-1')")` |
| 2b | `track_width` (min) and `clearance` scoped by `memberOfGroup('pcbc:...')` | **Works**, wildcards too (`pcbc:path:*`). **Copper in no group is not covered**: a 0.2 mm ungrouped branch and an HV track 0.5 mm from it pass rules that flag the same geometry on the grouped link; it is judged by its net class alone. | `(constraint track_width (min 0.4mm)) (condition "A.memberOfGroup('pcbc:path:U1.1')")`; `(constraint clearance (min 1mm)) (condition "A.memberOfGroup('pcbc:path:U1.1') && B.NetName == 'HV*'")` |
| 3a | `assertion` on `A.Layer` | **Works**, and per link when scoped by `memberOfGroup` (10.0.6: not by `fromTo`, which it ignores; 10.0.8: `fromTo` flags the path's B.Cu track and its via, in 15 of 16 runs, and once nothing). On every item of a net it also flags a via (a via's `Layer` is not `F.Cu`); through-hole pads pass. | `(constraint assertion "A.Layer == 'F.Cu'") (condition "A.Type == 'Track' && A.memberOfGroup('pcbc:path:U1.1')")` |
| 3b | `assertion` on footprint orientation | **Works**, against the orientation normalised to (-180, 180]: a part written at 270 reads -90, at -180 reads 180. No modulo (`% 90 == 0` fails every part, 0 included), so list the four. | `(constraint assertion "A.Orientation == 0 \|\| A.Orientation == 90 \|\| A.Orientation == 180 \|\| A.Orientation == -90") (condition "A.Type == 'Footprint'")` |
| 3c | `assertion` arithmetic on properties | **Works**: `-`, `*`, `/`, `==` on `A.Start_X`/`A.End_X`/`A.Start_Y`/`A.End_Y`, in internal units (nm): `== 10mm` matches a 10 mm dx, a bare `== 10` is 10 nm. A 0/45/90 rule is one assertion; it flags only the 26.6° track. | `(constraint assertion "A.End_X == A.Start_X \|\| A.End_Y == A.Start_Y \|\| (A.End_X - A.Start_X) * (A.End_X - A.Start_X) == (A.End_Y - A.Start_Y) * (A.End_Y - A.Start_Y)") (condition "A.Type == 'Track'")` |
| 4 | `via_dangling` | **Works** for all three of pcbc's cases: a via welded to nothing, a via joined on one layer only (by track, or in a one-layer pour), a via in a pour's clearance hole (also an unconnected item, its net having other copper). Takes the rule's severity (error; KiCad's built-in check alone says warning). Limits: "joined" means touching copper on each layer, so a via joined on both layers to stubs going nowhere passes (only `track_dangling` warns); the description names no rule. | `(rule "vd" (severity error) (constraint via_dangling) (condition "A.Type == 'Via'"))` |
| 5a | `diff_pair_uncoupled` / `diff_pair_gap` on a pair that splits apart | **Partly: only with a `(max)` gap.** With `diff_pair_gap (min 0.15mm) (max 0.25mm)` a 2 mm excursion of 26 mm is a gap violation (2.2 mm, reported once per net) and uncoupled length (31.66 mm = 26 + two 2.83 mm diagonals). With `(min)` only, or `(min) (opt)` as `dru.py` writes today, a parallel run counts as coupled at any distance: the 2 mm excursion reports nothing, an 8 mm one only its diagonals (22.63 mm). | `(constraint diff_pair_gap (min 0.15mm) (max 0.25mm))` + `(constraint diff_pair_uncoupled (max 12mm))`, both `(condition "A.inDiffPair('D')")` |
| 5b | `skew` on a 3-net bus | **Works**: B0, B1, B2 at 20, 21, 25 mm with max 2 flag B0 (-5) and B1 (-4); `fromTo` scopes it to paths (20 mm of a 25 mm net). `NetName` takes wildcards. | `(constraint skew (max 2mm)) (condition "A.NetName == 'B0' \|\| A.NetName == 'B1' \|\| A.NetName == 'B2'")` |
| 6 | silk to mask: `silk_clearance` at 0.05 / 0.10 / 0.15 mm | **Partly.** A mask-layer condition (`B.Layer == 'F.Mask'`) never matches: only the overlap is flagged, as with no rule. `B.Type == 'Pad'` holds the min (0.05 flags the overlap, 0.10 adds the 0.05 line, 0.15 the 0.10 line; equal passes) and takes the rule's severity. But KiCad **measures to the pad's copper, not its mask opening**: with a 0.10 mm mask expansion it reports the same distances, and a silk line inside the opening is not flagged. Mask openings drawn as F.Mask graphics are not checked at all, overlap included. | `(constraint silk_clearance (min 0.1mm)) (condition "A.Layer == 'F.SilkS' && B.Type == 'Pad'")` with min = fab silk-to-mask + the pad's mask expansion |
| 7 | `physical_clearance` on same-net copper | **Not at all** (for slivers): it floods every joint. Every pair of touching items is a violation at 0.0000 mm (12 on a net with no sliver: pad entries, a corner, a tee, a via), as type `clearance`. A real 0.05 mm same-net slot is reported (twice, at 0.0500 mm) but among 20 joints at 0.0000. | — |
| 8 | `via_count` max per net and per `fromTo` | **Works**: a net's vias (3), and the vias on a path, through a tee too (U1-U2 2, U1-U3 3, U2-U3 1, `max 0` flags it). | `(constraint via_count (max 2)) (condition "A.fromTo('U1-1','U2-1')")` |
| 9 | `--schematic-parity` | **Works, as warnings.** A pad on the wrong net, a symbol with no footprint, a footprint with no symbol, a pad missing its net: each found (with or without the footprint's `(path)`; it falls back to the reference); a `board_only` footprint is skipped. All are warnings by default, so a `--severity-error` gate passes them (exit 0) unless the project raises them (`"net_conflict": "error"` in `rule_severities`). pcbc's own blinky is **not parity-clean today**: 7 warnings on a correct board (below). | `kicad-cli pcb drc --schematic-parity --severity-error --exit-code-violations` with the parity types (`net_conflict`, `missing_footprint`, `extra_footprint`, `footprint_symbol_mismatch`) at `error` in the `.kicad_pro`'s `rule_severities` (tested for `net_conflict`) |
| 10 | severity | **Works.** No clause or `(severity error)`: an error, exit 5 under `--exit-code-violations` with either `--severity-all` or `--severity-error`. `(severity warning)`: a warning, exit 5 under `--severity-all` (warnings count there) but 0 and an empty list under `--severity-error`. `(severity ignore)`: never reported. `(severity exclusion)`: reported as an *error* under `--severity-all`, dropped by `--severity-error` (exit 0). | `(rule "x" (constraint ...) (condition "..."))` (no clause) and a gate of `--severity-error --exit-code-violations` |

## Details

**1. `fromTo` length.** The path KiCad finds follows tracks, vias and pads from one pad to the other: right
on a tree, and allowed to pass through an intermediate pad (U1 to U3 through U2's pad is 30 mm), so `fromTo`
measures a Path's hops but says nothing about its station order (G3 stays custom). It does not follow zones:
a link whose last stretch is pour has no path, and a fromTo rule that finds no path applies to nothing and
says nothing, so pcbc cannot tell "in budget" from "never measured" from KiCad's report alone. On a loop the
answer changes between runs of the same file (30, 30 and 35 mm on three runs). `memberOfGroup` has neither
problem: `length` sums whatever items match the condition, per net.

**2. Scoping width and clearance.** Only `memberOfGroup` scopes these. pcbc writes role groups for the copper
its engines draw (`pcbc:<reason>:<owner>`); core copper (`layout.core.py`) is in no group and would be
judged by its net class only, exactly as the audit warned. The pass board makes the point: the ungrouped
0.2 mm branch beside a 1 mm-clearance HV track passes both rules.

**3. `assertion`.** The expression language does arithmetic on properties; there is no modulo and no `abs`,
so the 0/45/90 test squares both sides. The values are doubles in nm: squares stay exact while |dx| and |dy|
are under about 94.9 mm (2^53 nm²), beyond which equality on a 45° segment is not guaranteed (untested).
A footprint's orientation is compared after KiCad normalises it, so a generated rule must name -90, not 270.

**4. `via_dangling`.** The three floating-via cases the stitch, guard, plane-stitch and tap gates were written
for (`docs/audit-checks.md` G6, G9, G10, G15a, F14c) are each a `via_dangling` error. What it cannot say:
that a via reaches a particular anchor (G6), or that copper beyond the via goes anywhere (G9: stubs on both
layers pass; `track_dangling` sees the stubs).

**5. Pairs.** `diff_pair_gap`'s `(max)` is what makes a split run uncoupled. pcbc's generated rule today is
`(min g-0.03) (opt g)` with no max (`dru.py`, E.11), so `uncoupled_*` is blind to an excursion and only the
custom `pair_coupling` gate (G4) sees it. (This also corrects the reading in
`tests/test_dru.py::test_kicad_evaluates_the_pair_rules_only_where_it_finds_the_pair_coupled`: two tracks
3 mm apart are not "never coupled"; with no max they are coupled at 2.75 mm and nothing is out of range.)

**6. Silk to mask.** The check KiCad runs (`silk_over_copper`, "Silkscreen clipped by solder mask") takes the
pad as its B item and measures to the pad's copper; mask expansion is ignored (verified with a pad mask
margin of 0.10 mm whose F.Mask Gerber aperture is 1.1 mm). A rule can carry the fab's silk-to-mask number
only as `fab clearance + mask expansion`.

**7. Same-net slivers.** `physical_clearance` between same-net items measures touching items as 0, so every
joint is a violation. Filtering KiCad's report to `actual > 0` would isolate a sliver, but a same-net gap of
exactly 0 that is not a joint is indistinguishable from a joint; `route_verify.same_net_slots` (P4) stays.

**9. Parity on pcbc's own blinky** (sheet and placed board from `pcbc build --upto place`): 7 warnings, no
real difference: `footprint_symbol_mismatch` for D1 and R1 (the sheet's symbols carry no Footprint field),
`net_conflict` for the LED net (a local label names it `/LED`; VCC and GND come from power symbols and agree),
and `extra_footprint` for FID1-3 (not in the sheet; KiCad skips a `board_only` footprint). So R1 needs three
emitter changes before `--schematic-parity` can replace the regex netlist comparison: the Footprint field on
each symbol, net names that agree (global labels, or the board's nets named as the sheet names them), and
fiducials marked `board_only`.

## What this means for the audit's moves (`docs/audit.md` C)

- **Move as planned:** orientation in 90° steps (R12b) and 0/45/90 segments (R12c) to `assertion`; permitted
  layers per link (F14a) to `assertion` on `A.Layer` scoped by group; the floating-via gates (G6, G9, G10,
  G15a, F14c) to `via_dangling` at error, keeping what it cannot say (the anchor, stubs) as noted;
  `via_count (max 0)` per net and per path (V6, V7, F12); skew; width and clearance per link (F13) by
  `memberOfGroup`.
- **Move with a change:** Path length (G11) by `memberOfGroup` on the Path's group, not `fromTo` (or `fromTo`
  plus a pcbc check that the path exists and is a tree); pair uncoupled length (G4) only once `dru.py` writes
  `diff_pair_gap` with a `(max)`; silk to mask (G14, F9) as `silk_clearance` on `B.Type == 'Pad'` with the
  mask expansion added to the min; parity (R1) after the three emitter changes, with the parity types raised
  to error.
- **Do not move:** same-net slivers (P4) to `physical_clearance`; anything on core copper that is in no group.
- **Everywhere:** a requirement rule carries no severity clause (error), and the gate runs
  `--severity-error --exit-code-violations` or reads `severity` from the JSON: a warning exits 5 under
  `--severity-all` and vanishes under `--severity-error`.

## Method

Each case is a `Case` in `make_kat.py`: a board (KiCad 10 native s-expressions: nets by name, footprints with
inline pads, a 40 x 20 mm outline), the `.kicad_dru` under test, a `.kicad_pro` with KiCad's defaults (the
two library checks off: there is no library behind `kat:Part`; board minimums low so only the rule under test
fires), a schematic for the parity cases (one two-pin symbol per part, a global label per pin), and the
`kicad-cli pcb drc` invocations. Boards with zones run with `--refill-zones` (the files carry no fill). Every
test pins the full list of violations of its case (severity, type, rule, first `actual`), so a stray report
fails it as surely as a missing one. Item lists are compared sorted (KiCad's order varies between runs), and
not at all for the length checks (`length`, `skew`, `via_count`), whose report names some item of the net,
a different one from run to run; `skew` is compared by the net named.

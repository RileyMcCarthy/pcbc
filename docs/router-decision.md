# Router decision log

Owner, 2026-10-24: *"lets find out and make decision log to keep or remove router."* This log holds the question, every
measurement taken to answer it, and the decision with the evidence it rests on (`docs/direction.md` §0.4, §0.4b). Entries
are appended, never rewritten; a later entry may supersede an earlier one and says so.

## The question

Does pcbc need its own routing search (`route_native`, `route_cost`, `route_pair`, `route_relax`: about 5.4k lines), or
can the AI route with `pcbc tool draw` — its points snapped onto the grid and 0/45/90 by the tool — judged by the same
legality checker and verdict? The legality checker (`route_scene`, `route_geom`, `route_grid`) stays either way
(`docs/audit-engines.md`).

## What is measured (plan, `docs/audit-engines.md` §3)

- Arms: **A** router-assisted (`pcbc tool route`), **B1** draw only with pattern copper kept, **B2** draw only with no
  patterns (small boards), **C** (optional) Freerouting behind `route` through pcbc's own DSN/SES.
- Starting states: the batch build's result (repair), and an empty board from `layout.core.py` (whole-board routing — the
  state that answers the question).
- Boards: blinky, buck, c3_usb, node; then a region of the waist board for scale.
- Per run: KiCad unconnected and DRC by type; every path gate (station order, junctions, necks, lengths, pair coupling,
  skew); via budgets; plane islands; SPICE; session == build. Quality on the same nets: length/airwire, vias, turn density,
  micro-segments. Cost: tool calls by kind, snapped and refused draws with their facts, tool wall/CPU time, tokens, session
  wall-clock, full builds.
- Fairness: same model and effort, the same prompt apart from the tool list, the same time box, the same frozen commit,
  three runs per arm per board, an independent checker, arm A re-run on the frozen commit.

## Entries

(none yet)

# Head-to-head, 2026-11-11/12

The evidence behind direction §0.8.

**Files in this directory:**
- `EVIDENCE.md`: the lead's digest.
- `RESULTS-analysis.md`: the analysis agent's write-up. Several of its claims were corrected by the review; see DECISION.md's error table.
- `DECISION.md`: the synthesis of five adversarial reviews.
- `refute-votes.json`: the five reviews.
- `verify-measures.json`:
  - the blinded panel;
  - the c3_usb common-cause study;
  - the buck re-scoring under five sizing rules;
  - the independent pcbnew re-measurement.
- `blindmap.json`: the blind map.
- `cost.json`: cost per run (cell, wall minutes, turns, input + cache-write tokens, cache-read tokens, output tokens, tool calls).
- `judge/`: the harness JSON per run.
- `SPEC-*.md`: the one spec every arm read.
- `workflow-*.js`: the orchestration scripts.

**Elsewhere:**
- The boards, the inputs, the judge harness (`h2h/judge/`) and the verify scratch are in `~/pcbc-wt/h2h-2026-11/`.
- Paths inside the JSON point at the session scratchpad they were copied from.

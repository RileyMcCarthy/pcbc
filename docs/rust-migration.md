# Migration to Rust, with Starlark board files

Owner, 2026-10-26: *"lets migrate to rust from python, I believe we can do it"*; *"it could be cool to make pcbc a CLI that
runs a rust binary"*; *"yes, use starlark and write the migration plan."* This plan is governed by `docs/direction.md` §0.6.

## Goal

`pcbc` becomes one self-contained Rust binary. Board files are written in **Starlark** (a deterministic Python dialect,
interpreted by Meta's pure-Rust `starlark-rust`), so the AI keeps writing Python-like board files, and pcbc needs no
Python at run time. The binary keeps calling the external validated tools as separate processes (KiCad's `kicad-cli`,
ngspice, openEMS, padne in its container, Freerouting if adopted, easyeda2kicad for fetch).

What does not change: direction §0 (the physics spec is the main input; known and proven tools validate it; pcbc builds
only what is missing), the files and their roles (board → core → gen → KiCad), every decision recorded in direction.md,
and every check's verdict. The migration is a port, not a redesign: a behaviour change rides on its own decision, never
inside the port.

## Why Starlark

- Python syntax and semantics for what board files use: calls with keyword arguments, lists, dicts, loops,
  comprehensions, functions. `Board(...)`, `Path(...)`, `Place(...)`, `SchPlace(...)` read the same.
- Deterministic and hermetic by design: no file, network, clock or randomness. That is the rule direction §2 wants for
  `board.py` and settles §9's open question ("may board.py do I/O") by construction.
- Local helpers come in through `load("helpers.star", "fn")`, explicit and stampable (the build already stamps every
  file a board reads).
- One static binary; no interpreter to install or bundle.

What board files lose: classes, arbitrary imports, mutation of pcbc internals (direction §2 already put the last outside
what pcbc defends against; Starlark makes it impossible).

## Layout

- A Cargo workspace in the pcbc repo: `crates/pcbc-cli` (the binary, clap), `crates/pcbc-lang` (Starlark globals →
  the design model), `crates/pcbc-model` (the design, compiled constraints, layout primitives — the direct KiCad image
  of §4), and one crate per stage as it is ported (`pcbc-sch`, `pcbc-place`, `pcbc-route`, `pcbc-verify`, `pcbc-emit`,
  `pcbc-fab`, `pcbc-review`, `pcbc-tool`), plus `pcbc-ext` for the external tool runners (kicad-cli, ngspice, openEMS,
  padne, fetch) with the same screening, sandboxing and stamping rules they have today.
- File names: `board.star`, `layout.core.star`, `schematic.core.star`; generated files stay data the binary writes
  (`layout.gen.star` / `schematic.gen.star`, every primitive one line, as today).
- The Python tree stays in place until the end as the reference implementation.

## Method: port behind a fixed acceptance bar

1. **Golden outputs first.** Before porting a stage, record what the Python tree produces for it on the example boards,
   the test fixtures, DS2 and the waist copy: every gen file, every KiCad file, the build JSON (verdicts, facts, numbers).
   These, plus the existing pytest suite run against the Rust binary through its CLI, are the acceptance bar.
2. **One stage at a time, in pipeline order,** each proven byte-identical (or, where a float format differs, equal under a
   stated tolerance that is recorded and pinned) on every golden before the next starts. A stage may call the Python tree
   for stages not yet ported (`pcbc-py` bridge, removed at the end), so the binary is usable from step 1.
3. **Order:**
   1. CLI skeleton + Starlark language → the design model; `pcbc check` matches the Python check's facts exactly.
      Converter `pcbc migrate-board board.py → board.star` for the examples, DS2 and the waist copy (the owner's own
      files are converted on copies; he applies the result himself).
   2. Compile (constraints, paths, physics records) — every compiled record identical.
   3. Schematic stage (auto-layout, core locks, emit, readability) — sheets byte-identical.
   4. Place stage (legaliser, relations, grid, outline, silk, orientation) — placements identical.
   5. Route stage (scene, legality judge, router search, patterns, tee, pairs, partial nets) — `layout.gen` identical.
      This is where the speed lands; profile and parallelise per net here.
   6. Verify gates and the external-tool checks (KiCad DRC rules, ngspice, inductance, impedance, padne/openEMS runners).
   7. Emit, fab (Gerbers via kicad-cli, BOM/CPL with JLC registration), review pages.
   8. `pcbc tool` (sessions, route/draw/move/commit with the full-verdict gate) and `fetch`/`search`/`score`.
   9. Remove the Python tree and the bridge; the pytest suite is replaced by Rust tests carrying the same assertions, and
      the goldens.
4. **Speed work belongs in the port**, measured: the incremental build (re-route only what a change touches), per-net
   parallelism, cached KiCad results, and the hot spots the profile names (A*, the legality judge, the blocker
   measurement, schematic power-symbol placement on large boards).
5. **Checks during the port:** every stage's port is refuted independently against the goldens (a checker that does not
   reuse the porter's comparison code), as every round has been. One full suite at a time on this machine.

## Risks, stated

- Size: ~66k lines of Python across 84 modules and ~100 test files; weeks of agent work. Mitigated by the bridge (the
  binary is useful early) and by stage-by-stage acceptance.
- Float differences between Python and Rust (formatting, summation order) can break byte-identity; any tolerance is a
  recorded decision per field, never a silent loosening.
- Board-file features Starlark lacks (classes, free imports) must be rewritten in the converter; anything it cannot
  convert is listed as a fact, per board.
- The gen files today are Python; as Starlark they must still decompile back to themselves byte for byte (§4).

## Not changed by this plan

Which external tools are adopted, the physics rules, and every owner decision in direction.md. The router keep/remove
question (`docs/router-decision.md`) is answered by its trial, not by the port; if the router goes, its stage is not
ported.

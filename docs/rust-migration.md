# Migration to Rust, with Starlark board files

Owner, 2026-10-26: *"lets migrate to rust from python, I believe we can do it"*; *"it could be cool to make pcbc a CLI that
runs a rust binary"*; *"yes, use starlark and write the migration plan."* This plan is governed by `docs/direction.md` §0.6.

## Goal

`pcbc` becomes one self-contained Rust binary. Board files are written in **Starlark** (a deterministic Python dialect,
interpreted by Meta's pure-Rust `starlark-rust`), so the AI keeps writing Python-like board files, and pcbc needs no
Python at run time. The binary keeps calling the external validated tools as separate processes (KiCad's `kicad-cli`,
ngspice, openEMS, padne in its container, Freerouting if adopted, easyeda2kicad for fetch).

What does not change: direction §0 (the physics spec is the main input; known and proven tools validate it; pcbc builds
only what is missing), the files and their roles (board → core → gen → KiCad) and every owner decision recorded in
direction.md.

**Amended by the owner, 2026-10-26: the port is a rebuild, not a 1:1 port.** *"when rewriting and you find things that are
not ideal or bloat or duplicate code or bad structure please fix it ... we dont have to make the output 1-1, we should use
this as an opportunity to build a tool from the ground up with good structure and code quality that can scale and be
maintained."* The design is `docs/rust-architecture.md`; what it drops or merges from the Python tree, and why (citing
the audit), is its §9. Acceptance is **behavioural**, not byte identity (see Method).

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

The crates and their boundaries are `docs/rust-architecture.md` §2: `pcbc-model` (types only), `pcbc-kicad` (KiCad text),
`pcbc-lang` (Starlark → the design), `pcbc-check`, `pcbc-cli`, then one crate per stage as its step starts, with the
legality judge (`pcbc-judge`) apart from the router search (`pcbc-route`) so the router stays removable, and `pcbc-ext`
the only crate that spawns a process.
- File names: `board.star`, `layout.core.star`, `schematic.core.star`; generated files stay data the binary writes
  (`layout.gen.star` / `schematic.gen.star`, every primitive one line, as today).
- The Python tree stays in place until the end as the reference implementation.

## Method: rebuild behind a behavioural acceptance bar

1. **Behavioural goldens first.** Before rebuilding a stage, record what the Python tree produces for it on the example
   boards, the test fixtures, DS2 and the waist copy: the physics verdicts (every requirement's pass/fail and its
   numbers), the facts, and the fab package. The bar for the Rust stage is **behaviour**: every requirement the Python
   tree passes, the Rust tree passes or reports as `not_checked` with the missing input named (the stricter spec of
   `docs/rust-architecture.md` §9 raises those on purpose); every fab output is correct by KiCad's own DRC and
   connectivity and by the fab's rules; and no requirement is judged by a weaker check than before. Output files are
   not compared byte for byte with Python's. Within the Rust tree, determinism stays byte for byte (direction §8).
2. **One stage at a time, in pipeline order,** each accepted on every golden before the next starts. Every place the
   Rust stage differs from Python's is listed with its reason when the stage lands. A stage may call the Python tree for
   stages not yet rebuilt (`pcbc-py` bridge, removed at the end), so the binary is usable from step 1.
3. **Order:**
   1. CLI skeleton + Starlark language → the design model; `pcbc check` reports every fact the Python check reports
      that still applies, plus the stricter spec's facts (missing inputs), each listed. Converter
      `tools/migrate_board.py` (board.py → board.star) for the examples, DS2 and the waist copy (the owner's own files are
      converted on copies; he applies the result himself).
   2. Compile (constraints, paths, physics records) — every compiled number derived from a declared input, a fab limit
      or an owner preference, with its formula; equal to Python's where the inputs are the same.
   3. Schematic stage (auto-layout, core locks, emit, readability) — sheets pass KiCad ERC and the readability checks.
   4. Place stage (legaliser, relations, grid, outline, silk, orientation) — placements legal and every relation held.
   5. Route stage (scene, legality judge, router search, patterns, tee, pairs, partial nets) — copper that passes every
      requirement Python's passes. This is where the speed lands; profile and parallelise per net here.
   6. Verify gates and the external-tool checks (KiCad DRC rules, ngspice, inductance, impedance, padne/openEMS runners).
   7. Emit, fab (Gerbers via kicad-cli, BOM/CPL with JLC registration), review pages.
   8. `pcbc tool` (sessions, route/draw/move/commit with the full-verdict gate) and `fetch`/`search`/`score`.
   9. Remove the Python tree and the bridge; the pytest suite is replaced by Rust tests carrying the assertions that still
      apply, and the verdict goldens.
4. **Speed work belongs in the port**, measured: the incremental build (re-route only what a change touches), per-net
   parallelism, cached KiCad results, and the hot spots the profile names (A*, the legality judge, the blocker
   measurement, schematic power-symbol placement on large boards).
5. **Checks during the port:** every stage's port is refuted independently against the goldens (a checker that does not
   reuse the porter's comparison code), as every round has been. One full suite at a time on this machine.

## Risks, stated

- Size: ~66k lines of Python across 84 modules and ~100 test files; weeks of agent work. Mitigated by the bridge (the
  binary is useful early) and by stage-by-stage acceptance.
- Without byte identity, a regression can hide in a changed output. Mitigated by the verdict goldens (a requirement that
  passed must still pass), KiCad as the judge of every fab output, and the listed differences per stage.
- Board-file features Starlark lacks (classes, free imports) must be rewritten in the converter; anything it cannot
  convert is listed as a fact, per board.
- The gen files today are Python; as Starlark they must still decompile back to themselves byte for byte (§4).

## Not changed by this plan

Which external tools are adopted, the physics rules (except where the stricter spec turns a silent default into a required
input, `docs/rust-architecture.md` §9), and every owner decision in direction.md. The router keep/remove
question (`docs/router-decision.md`) is answered by its trial, not by the port; if the router goes, its stage is not
ported.

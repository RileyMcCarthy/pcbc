# External tools: known-answer tests (audit A3)

Audit item A3 (`docs/audit.md`, branch `direction-stack`), under `docs/direction.md` §0.2: a tool is adopted only after
pcbc proves the integration once against a reference value from a published source, so a wrong translation cannot
hide behind a validated tool. This page records what each tool did on this machine, measured 2026-10-24 on macOS 26
(Darwin 25.5, Apple Silicon, arm64), KiCad 10.0.6. Pinned by `tests/test_tools_kat.py`.

```
pytest tests/test_tools_kat.py -rs                                     # ~16 s; a missing tool is a skip with its path
PCBC_TOOLS_KAT_REPORT=out.json pytest tests/test_tools_kat.py          # every case's answer, reference, error, time
python tests/fixtures/tools_kat/make_boards.py [OUT]                   # the KiCad boards (plain s-expressions)
```

Every tool runs as its own process (§0.4b: GPL tools are never imported into pcbc; pcbc has no numpy). The tests find
them through `PCBC_SKRF_PY`, `PCBC_PADNE`, `PCBC_KIPI` (a venv or its interpreter), `PCBC_FASTHENRY` and
`PCBC_FREEROUTING`, else under `~/tools/`. The Python tools are driven by small scripts in
`tests/fixtures/tools_kat/` (`skrf_driver.py`, `kipi_driver.py`, `padne_driver.py`) run with `-I` in the tool's own
interpreter; each prints one JSON line. Every reference is computed in the test in plain Python from the cited formula,
never by the tool under test.

## Results

ρ = 1.72e-8 Ω·m and 35 µm copper throughout. "Error" is (tool − reference)/reference. "Time" is the wall time of one
tool process as the test runs it (interpreter start and imports included; the solve alone in brackets).

| Tool | Version | Licence | Install path | Known-answer case | Reference (citation) | Tool's answer | Error | Time | Verdict |
|---|---|---|---|---|---|---|---|---|---|
| scikit-rf | 2.2.0 (PyPI) | BSD-3-Clause | `~/tools/skrf/venv` | `MLine` Z0, Pozar Ex. 3.7: εr 9.9, h 0.5 mm, w 0.483 mm, t 0 | 50 Ω (Pozar, *Microwave Engineering* 4th ed., §3.8, Example 3.7) | 49.888 Ω | −0.22 % | 0.6 s | **Pass** (≤ 1 %: Pozar's own synthesis and analysis formulas differ by 0.4 %) |
| scikit-rf | 2.2.0 | BSD-3-Clause | 〃 | `MLine` ε_eff, same line | 6.665 (same example) | 6.6231 | −0.63 % | 〃 | **Pass** (≤ 1 %) |
| scikit-rf | 2.2.0 | BSD-3-Clause | 〃 | `MLine` Z0 / ε_eff, three lines: FR-4 1.6 mm w 3 mm t 0 and 35 µm; 0.2 mm w 0.35 mm t 35 µm | Hammerstad & Jensen, IEEE MTT-S Digest 1980, pp. 407–409, transcribed independently | 50.1083 / 49.6639 / 49.7124 Ω; ε_eff 3.3934 / 3.3679 / 3.2427 | ≤ 7e-10 (the CODATA 2018 vs 2022 η0) | 1.1 s | **Pass** (≤ 1e-6) |
| scikit-rf | 2.2.0 | BSD-3-Clause | 〃 | `CPW(has_metal_backside=True)` Z0 / ε_eff: w 0.3 s 0.15 h 0.2 mm; w 1.0 s 0.2 h 1.5 mm; εr 4.5 | Ghione & Naldi, *Electronics Letters* 19(18), 1983, pp. 734–735, with exact K(k) (AGM) | 53.0947 / 53.5336 Ω; ε_eff 3.1346 / 2.8153 | ≤ 1.1e-6 (scikit-rf's Hilberg K/K′) | 1.0 s | **Pass** (≤ 1e-5) |
| KiPI | 0.9.2 (`5a744cb`) | GPL-3.0-or-later; Triangle mesher: no commercial use (below) | `~/tools/kipi/venv`, source `~/tools/kipi/src` | `strip` board: 1 mm track, 49 mm between pad edges, 1 V source J1, 1 A load J2 | R = ρL/(wt) = 24.080 mΩ | 24.080 mΩ | −1.3e-13 | 1.8–4.0 s (0.01 s) | **Pass** |
| KiPI | 0.9.2 | 〃 | 〃 | `plane` board: 40 × 20 mm filled zone, full-width pads, 38 mm between them | R = ρL/(Wt) = 0.93371 mΩ | 0.93371 mΩ | −2.1e-13 | 1.8 s (0.37 s) | **Pass** |
| padne | 0.4.dev172 (`f19bf33`) | GPL-3.0-or-later | `~/tools/padne/venv`, source `~/tools/padne/src` | solver only (no KiCad): the strip's copper, both pad edges pinned equipotential | 24.080 mΩ | 24.0802 mΩ | +9.7e-6 | 1.8 s (0.07 s) | **Pass** (the solver) |
| padne | 〃 | 〃 | 〃 | solver only: the plane's copper, pinned edges | 0.93371 mΩ | 0.93417 mΩ | +4.9e-4 | 1.7 s (0.29 s) | **Pass** (the solver) |
| padne | 〃 | 〃 | 〃 | KiCad path: the `strip` / `plane` projects, `!padne CURRENT` 1 A, ΔV between two centreline points | IρΔx/(wt) | — | — | — | **Not run on macOS**: pcbnew (below) |
| FastHenry | 3.0.1 (28May12, `363e43e`, master) | MIT 1994 *noncommercial* header (below) | `~/tools/fasthenry/src/bin/fasthenry` | straight bar 100 × 1 × 1 mm, 1 Hz, 1 filament | L = 102.193 nH (Rosa 1908, Bull. Bur. Stand. 4, 301; Grover 1946) | 102.172 nH | −0.020 % | 0.01 s | **Pass** (≤ 0.5 %) |
| FastHenry | 〃 | 〃 | 〃 | PCB trace 20 × 0.5 × 0.035 mm | L = 19.2814 nH (Rosa / Grover) | 19.2838 nH | +0.013 % | 0.01 s | **Pass** |
| FastHenry | 〃 | 〃 | 〃 | rectangular loop 100 × 50 mm, 1 × 1 mm bar | L = 254.878 nH (Grover's sum: 2L_a + 2L_b − 2M_a − 2M_b, Rosa's bar and parallel-filament forms) | 254.831 nH | −0.018 % | 0.01 s | **Pass** |
| FastHenry | 〃 | 〃 | 〃 | R of the three conductors | ρl/(wt): 1.72 / 19.657 / 5.16 mΩ | 1.72 / 19.6571 / 5.16 mΩ | ≤ 2e-6 (6-digit print) | 〃 | **Pass** |
| Freerouting CLI | 2.5.0 (native, build 2026-10-05) | GPL-3.0 | `~/tools/freerouting/freerouting-cli` | hand-written DSN: two crossing nets of SMD pads on 2 layers, width 0.25, clearance 0.2 mm | fully routed pad to pad, clearance ≥ 0.2 mm, inside the board (checked from the SES here), same SES twice | routed, 2 vias, 9 segments, worst clearance 6.375 mm, identical second run | — | 0.5 s | **Pass** |

Every row was run three times during the session with the same answers (Freerouting byte for byte).

## Install record

All under `~/tools/<name>/`, each Python tool in its own venv (Python 3.11.4 from pyenv), nothing under `~/Documents`,
nothing with sudo, no shell profile touched. About 3.7 GB in all (padne 2.1 GB, KiPI 1.3 GB, mostly PySide6/VTK).

- **scikit-rf**: `python3 -m venv ~/tools/skrf/venv && ~/tools/skrf/venv/bin/pip install scikit-rf==2.2.0` (numpy 2.4.6,
  scipy 1.17.1, pandas 3.1.0).
- **KiPI**: clone of github.com/drewsum/KiPI at `5a744cb` ("V0.9.2", 2026-10-24) in `src/`; venv with
  `requirements-standalone.txt` + `requirements-dev.txt` (what its launcher installs, plus pytest), then
  `pip install --no-deps -e src`. Its launcher was not used (it installs into `~/Library/Application Support/KiPI`).
  No KiCad needed: KiPI reads `.kicad_pcb` itself. Its own accuracy suite (`tests/accuracy/test_dc_accuracy.py`,
  10 tests) passes here in 52 s.
- **padne**: clone of github.com/atx/padne at `f19bf33` (2026-10-19) in `src/`, its CGAL submodule (`50cfbde`,
  shallow). It does **not** install per its README on macOS; three adaptations were needed:
  1. `pip install .` fails before building: `pyproject.toml` lists `mkl>=2025,<2027` as a build requirement and Intel
     MKL has no macOS arm64 wheel ("No matching distribution found for mkl"). The build requirements were installed by
     hand and padne built with `--no-build-isolation` (its CMake then skips the optional PARDISO module; SciPy solves).
  2. CGAL needs Boost ≥ 1.72 headers (`find_package(Boost 1.72 REQUIRED)`). None were installed system-wide; the Boost
     1.82 headers already on this machine under `/opt/homebrew/anaconda3/include` were used through a one-symlink
     include directory, `~/tools/padne/boost-include` (`CMAKE_ARGS=-DBoost_INCLUDE_DIR=...`). GMP and MPFR came from
     Homebrew's existing install. Nothing was downloaded for this.
  3. Its declared runtime dependencies were installed from PyPI plus `pygerber` from github.com/Argmaster/pygerber
     (main), as its `pyproject.toml` declares. Result: `padne 0.4.dev172+gf19bf3398`.
- **FastHenry**: clone of github.com/ediloren/FastHenry2 (master, `363e43e`, 2015-09-08: "Linux/Unix version 3.0.1"),
  `sh config x64`, then `make all CC="cc -std=gnu89 -Wno-implicit-function-declaration -Wno-implicit-int
  -Wno-return-type"`. Plain `make all` fails with Apple clang 15 (K&R C: implicit declarations and implicit int are
  errors in C99 and later). Integer-to-pointer conversions stayed errors and none occurred, so no pointer is truncated
  on the 64-bit build. Remaining warnings: 2099 `-Wformat`, 1748 `-Wdeprecated-non-prototype`, 4
  `-Wincompatible-pointer-types` (one in `addgroundplane.c:434`, an `int*` passed as `double*` in ground-plane code
  these tests do not exercise; three in `zbuf`). Log: `~/tools/fasthenry/build.log`.
- **Freerouting**: `freerouting-cli-2.5.0-macos-arm64.tar.gz` from the v2.5.0 release; sha256
  `515eded3c615c13eaa336d5044f5df042bdb8d67181aac30fd0f7a457f1f93a7`, equal to the release's
  `freerouting-cli-2.5.0-checksums.txt` and to GitHub's asset digest. One file, a GraalVM native arm64 binary (ad-hoc
  signed); no Java needed.

## What works, what does not

**scikit-rf.** Does what its documentation says, and pcbc's translation (metres, `zl_eff`/`ep_reff` as the quasi-static
values, `has_metal_backside=True` for grounded CPW, CPW's `w` = centre strip and `s` = gap) is pinned to 1e-6 against the
papers. With a strip thickness `t`, `MLine` refuses to construct unless `rho` is given (its loss model needs it; the
quasi-static values do not depend on it). The CPW thickness correction is a first-order a-posteriori term, not in
Ghione–Naldi, so the CPWG cases use t = 0. No coupled microstrip or stripline (the audit already noted it). The
microstrip was not cross-checked against KiCad's own transline code: in KiCad 10.0.6 that code is reachable only from
the PCB Calculator GUI.

**KiPI.** Runs headless through its Python API (`kipi.sources.kicad_pcb.reader.read_board` +
`kipi.dc.pi.tree.solve_tree`), no KiCad, no window. Exact on both boards because they are one-dimensional (a pad is
held equipotential over its copper, so pad edge to pad edge is the length). It read the stackup's 35 µm. **It never fills
zones**: the plane's fill is written in the fixture. A pcbc integration must hand KiPI a board whose zones KiCad has
filled (`kicad-cli pcb drc --refill-zones --save-board` does it; on the plane board KiCad's own fill differs from the
hand-written one only by 0.125 mm corner rounds under the pads).

**padne.** The solver is right (0.001 % strip, 0.05 % plane). The KiCad path **cannot run on this Mac**, for two
independent reasons:

1. padne loads boards through `pcbnew` (KiCad's SWIG module) in its own interpreter and needs Python ≥ 3.10
   (`requires-python`, `match` statements in `padne/kicad.py`, SciPy ≥ 1.15). KiCad 10.0.6 for macOS bundles
   **Python 3.9.13** (`/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework`); compiling `padne/kicad.py`
   there is a `SyntaxError` at line 204. So KiCad's bundled Python does not work for padne.
2. In padne's 3.11 venv, kigadgets finds KiCad's `pcbnew.py`, but `_pcbnew.so` is a 3.9 extension and fails to load
   (`dlopen ... Library not loaded: @rpath/libwx_osx_cocoau_gl-3.2.0.dylib`; it would be the wrong ABI anyway), and
   `padne.kicad` then fails at import (`'NoneType' object has no attribute 'BOARD'`). The test skips with that message.

padne supports Linux only (its classifiers and CI). Its KiCad path needs a Linux machine with a KiCad whose `pcbnew`
imports in Python ≥ 3.10; the fixtures (`strip/`, `plane/` with a `.kicad_sch` carrying `!padne CURRENT i=1A f=J2.1
t=J1.1` and `!padne COPPER conductivity=58139534.88`) and the test are ready for it, but have never run.

A semantic difference that matters for any translation: **padne connects an SMD pad at one point, its centre** (only
through-hole pads connect around their ring). The pad-to-pad drop therefore carries a contact term that grows as the
mesh is refined. Measured with padne's solver on the strip's full copper (51 × 1 mm), 1 A between the pad centres:

| `max_size` (mm) | vertices | pad-to-pad drop (mV at 1 A) | vs. ρ·49/(wt) = 24.080 mΩ | ΔV between x = 20 and 50 mm (mV) | reference Iρ·30/(wt) (mV) |
|---|---|---|---|---|---|
| 0.6 | 515 | 24.681 | +2.5 % | 14.7429 | 14.7429 |
| 0.2 | 3511 | 24.853 | +3.2 % | 14.7429 | 14.7429 |
| 0.05 | 52768 | 25.090 | +4.2 % | 14.7429 | 14.7429 |

It does not converge (a point contact on a sheet is a logarithmic singularity), while the gradient in the uniform region
is exact. A pcbc check built on padne must read cross-sections or pin a pad's edge, never compare padne's pad-to-pad
number with an equipotential-pad model such as KiPI's; that is why the KiCad-path test compares two interior probes.

**FastHenry.** Within 0.02 % of Rosa/Grover for both partial and loop inductance, resistance exact to its 6-digit
output; 0.01 s a run. Inputs are plain text, the answer is `Zc.mat` in the working directory. The licence is the open
question (below), not the numbers.

**Freerouting.** The native CLI routes headless in 0.5 s and is deterministic (same SES twice). It has telemetry on by
default (`profile.allow_telemetry: true`, `usage_and_diagnostic_data.disable_analytics: false`) and keeps settings and
logs in `~/Library/Application Support/freerouting`. The test therefore passes `-da --profile.allow_telemetry=false
--user_data_path=<tmp> --gui.enabled=false --logging.file.enabled=false`; under `sandbox-exec` with all network denied
it routes the same SES. `-mp` is deprecated in 2.5.0 (`--router.autorouter.max_passes=`). Not tested here, from the
audit: no "route these nets only" option, and no per-link widths, station order or pairs-as-one.

## Licences

- **scikit-rf**: BSD-3-Clause.
- **padne**: GPL-3.0-or-later (`LICENSE`, `pyproject.toml`). Separate process only (§0.4b).
- **KiPI**: GPL-3.0-or-later (`LICENSE`). Two restrictions on top, both in its README's "License" section: its mesher,
  Shewchuk's Triangle (through the `triangle` package, whose wheel metadata says LGPL-3.0), "may not be sold or included
  in commercial products without a license from its author"; and "The author of KiPI prohibits the package from
  inclusion in commercial software." Per §0.4b, KiPI is not used on a board meant for sale unless the mesher is
  replaced or licensed.
- **Freerouting**: GPL-3.0. Separate process only.
- **FastHenry**: the repository has no LICENSE file and GitHub reports no licence. The master branch (the one built)
  carries this header in its own sources (`src/fasthenry/induct.h`, 1994; `mulGlobal.h` has the same text dated 1992),
  verbatim:

  ```
  Copyright (c) 1994 Massachusetts Institute of Technology, Cambridge, MA.
  All rights reserved.

  This Agreement gives you, the LICENSEE, certain rights and obligations.
  By using the software, you indicate that you have read, understood, and
  will comply with the terms.

  Permission to use, copy and modify for internal, noncommercial purposes
  is hereby granted.  Any distribution of this program or any part thereof
  is strictly prohibited without prior written consent of M.I.T.

  Title to copyright to this software and to any associated documentation
  shall at all times remain with M.I.T. and LICENSEE agrees to preserve
  same.  LICENSEE agrees not to make any copies except for LICENSEE'S
  internal noncommercial use, or to use separately any portion of this
  software without prior written consent of M.I.T.  LICENSEE agrees to
  place the appropriate copyright notice on any such copies.

  Nothing in this Agreement shall be construed as conferring rights to use
  in advertising, publicity or otherwise any trademark or the name of
  "Massachusetts Institute of Technology" or "M.I.T."

  M.I.T. MAKES NO REPRESENTATIONS OR WARRANTIES, EXPRESS OR IMPLIED.  By
  way of example, but not limitation, M.I.T. MAKES NO REPRESENTATIONS OR
  WARRANTIES OF MERCHANTABILITY OR FITNESS FOR ANY PARTICULAR PURPOSE OR
  THAT THE USE OF THE LICENSED SOFTWARE COMPONENTS OR DOCUMENTATION WILL
  NOT INFRINGE ANY PATENTS, COPYRIGHTS, TRADEMARKS OR OTHER RIGHTS.
  M.I.T. shall not be held liable for any liability nor for any direct,
  indirect or consequential damages with respect to any claim by LICENSEE
  or any third party on account of or arising from this Agreement or use
  of this software.
  ```

  The bundled sparse solver (`src/fasthenry/sparse/`) is Kundert's, under "Copyright (c) 1985,86,87,88 by Kenneth S.
  Kundert and the University of California. Permission to use, copy, modify, and distribute this software and its
  documentation for any purpose and without fee is hereby granted, provided that the copyright notices appear in all
  copies and supporting documentation and that the authors and the University of California are properly credited."
  The repository's `WinMSVS` branch (the Windows port, not built here) has
  `License_and_history/license_for_sources_4.0.txt`: FastFieldSolvers' own licence ("You may not however sell the
  SOFTWARE"; works based on it must acknowledge FastFieldSolvers) plus a later MIT grant for the MIT material:
  "Copyright (C) 2003 by the Board of Trustees of Massachusetts Institute of Technology ... License to use, copy,
  modify, sell and/or distribute this software and its documentation for any purpose is hereby granted without
  royalty", subject to keeping the notice and not using MIT's name. The audit's "MIT-licensed lineage" is therefore not
  what the code built here says: its headers allow internal, noncommercial use only, and whether the 2003 grant covers
  the master-branch sources is for the owner to decide before FastHenry is adopted.

## Side effects outside `~/tools`

- The first two Freerouting runs (`--version`, `--help`, before its telemetry defaults were read) used the defaults and
  wrote `~/Library/Application Support/freerouting/freerouting.json` (a profile id, telemetry allowed). Whether they
  sent anything is unknown. The file is left for the owner; every later run used a temporary `--user_data_path`.
- KiPI's own pytest run wrote `__pycache__` under `~/tools/kipi/src`; padne's build wrote `~/tools/padne/src/build/`.

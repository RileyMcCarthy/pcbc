# External tools: known-answer tests (audit A3)

Audit item A3 (`docs/audit.md`, branch `direction-stack`), under `docs/direction.md` §0.2: a tool is adopted only after
pcbc proves the integration once against a reference value from a published source, so a wrong translation cannot
hide behind a validated tool. §0.4c (2026-10-25) adds two rules this page now follows: pcbc must be usable on boards for
sale, so a tool whose licence restricts commercial use is not adopted (KiPI is marked below), and **openEMS is the final
electromagnetic check**. This page records what each tool did on this machine (macOS 26 / Darwin 25.5, Apple Silicon M2,
8 cores, 16 GB; KiCad 10.0.6): scikit-rf, padne and Freerouting measured 2026-10-24, openEMS and gerber2ems 2026-10-25.
Pinned by `tests/test_tools_kat.py`.

**2026-10-25:** padne's KiCad path runs, in a Linux container (`~/tools/padne-container`, owner approval 2026-10-25;
below), on the strip, the plane and a new case closer to pcbc's use, a regulator's output pour feeding two loads,
checked against pcbc's own extraction and ngspice. KiPI is removed by the owner (`docs/direction.md` §0.4c: its
licence forbids commercial use); its test and driver are gone, and its record is kept under "Not adopted" below.
FastHenry is removed by the same decision: `~/tools/fasthenry`, its test and its rows are gone, and the fast internal
inductance method (`docs/inductance.md`) reproduces its three inductances to the published values.

```
pytest tests/test_tools_kat.py -rs                                       # 29 min here (openEMS); a missing tool is a skip with its path
pytest tests/test_tools_kat.py -rs -k "not openems and not gerber2ems"   # the fast tools only, ~15 s
PCBC_TOOLS_KAT_REPORT=out.json pytest tests/test_tools_kat.py            # every case's answer, reference, error, time
python tests/fixtures/tools_kat/make_boards.py [OUT]                     # the padne boards (plain s-expressions)
python tests/fixtures/tools_kat/make_g2e_board.py [--export]             # the gerber2ems board; --export: KiCad's fab files
```

Every tool runs as its own process (§0.4b: GPL tools are never imported into pcbc; pcbc has no numpy). The tests find
them through `PCBC_SKRF_PY`, `PCBC_PADNE` (a venv or its interpreter), `PCBC_PADNE_RUN` (padne's container wrapper),
`PCBC_OPENEMS_PY`, `PCBC_GERBER2EMS_PY`, `PCBC_GERBV` and `PCBC_FREEROUTING`, else under `~/tools/`. The Python tools are
driven by small scripts in `tests/fixtures/tools_kat/` (`skrf_driver.py`, `padne_driver.py`, `openems_driver.py`,
`g2e_driver.py`) run with `-I` in the tool's own interpreter; each prints one JSON line. padne's KiCad path runs through
`padne-run`, which prints one JSON line too (its driver is in the container, `~/tools/padne-container/padne_probe.py`);
when Docker is not running, or the image is not built, it says so (exit status 3) and the test is a skip with that
reason. Every reference is computed in the test in plain Python from the cited formula, never by the tool under test.

## Results

ρ = 1.72e-8 Ω·m and 35 µm copper for the DC cases. "Error" is (tool − reference)/reference. "Time" is the wall time of
one tool process as the test runs it (interpreter start and imports included). **The openEMS times were measured on a
heavily shared machine** (load average 8–200 on 8 cores, swap nearly full, other agents' builds running): openEMS
reported 8–27 MCells/s here; expect several times faster on an idle machine.

| Tool | Version | Licence | Install path | Known-answer case | Reference (citation) | Tool's answer | Error | Time | Verdict |
|---|---|---|---|---|---|---|---|---|---|
| scikit-rf | 2.2.0 (PyPI) | BSD-3-Clause | `~/tools/skrf/venv` | `MLine` Z0, Pozar Ex. 3.7: εr 9.9, h 0.5 mm, w 0.483 mm, t 0 | 50 Ω (Pozar, *Microwave Engineering* 4th ed., §3.8, Example 3.7) | 49.888 Ω | −0.22 % | 0.6 s | **Pass** (≤ 1 %: Pozar's own synthesis and analysis formulas differ by 0.4 %) |
| scikit-rf | 2.2.0 | BSD-3-Clause | 〃 | `MLine` ε_eff, same line | 6.665 (same example) | 6.6231 | −0.63 % | 〃 | **Pass** (≤ 1 %) |
| scikit-rf | 2.2.0 | BSD-3-Clause | 〃 | `MLine` Z0 / ε_eff, three lines: FR-4 1.6 mm w 3 mm t 0 and 35 µm; 0.2 mm w 0.35 mm t 35 µm | Hammerstad & Jensen, IEEE MTT-S Digest 1980, pp. 407–409, transcribed independently | 50.1083 / 49.6639 / 49.7124 Ω; ε_eff 3.3934 / 3.3679 / 3.2427 | ≤ 7e-10 (the CODATA 2018 vs 2022 η0) | 1.1 s | **Pass** (≤ 1e-6) |
| scikit-rf | 2.2.0 | BSD-3-Clause | 〃 | `CPW(has_metal_backside=True)` Z0 / ε_eff: w 0.3 s 0.15 h 0.2 mm; w 1.0 s 0.2 h 1.5 mm; εr 4.5 | Ghione & Naldi, *Electronics Letters* 19(18), 1983, pp. 734–735, with exact K(k) (AGM) | 53.0947 / 53.5336 Ω; ε_eff 3.1346 / 2.8153 | ≤ 1.1e-6 (scikit-rf's Hilberg K/K′) | 1.0 s | **Pass** (≤ 1e-5) |
| padne | 0.4.dev172 (`f19bf33`) | GPL-3.0-or-later | `~/tools/padne/venv`, source `~/tools/padne/src` | solver only (no KiCad): the strip's copper, both pad edges pinned equipotential | 24.080 mΩ | 24.0802 mΩ | +9.7e-6 | 1.8 s (0.07 s) | **Pass** (the solver) |
| padne | 〃 | 〃 | 〃 | solver only: the plane's copper, pinned edges | 0.93371 mΩ | 0.93417 mΩ | +4.9e-4 | 1.7 s (0.29 s) | **Pass** (the solver) |
| padne (container) | 0.4.dev172 (`f19bf33`), KiCad 10.0.7, Python 3.12.3, SciPy backend | GPL-3.0-or-later | `~/tools/padne-container/padne-run` (image `padne-kicad:f19bf33-kicad10.0.7`) | KiCad path: `strip` project (board as saved), `!padne CURRENT` 1 A J2 → J1, ΔV between the mean potentials of the cross-sections x = 20 and 50 mm | IρΔx/(wt) = 14.7429 mV | 14.7429 mV | +2.4e-6 | 5.4–7.1 s (load 2.7 s, solve 0.13 s) | **Pass** (≤ 5e-3) |
| padne (container) | 〃 | 〃 | 〃 | KiCad path: `plane` project (fill as saved), cross-sections x = 26 and 34 mm | 0.196571 mV | 0.196579 mV | +3.9e-5 | 4.8–7.6 s (load 2.1 s, solve 0.05 s) | **Pass**; the centreline points there read +0.97 % (below) |
| padne (container) | 〃 | 〃 | 〃 | KiCad path: `pour` project, unfilled zone filled by KiCad (`--refill-zones`), U1.1 → L1.1 2 A and L2.1 1 A; trunk (6 mm, 3 A), cross-sections x = 30 and 52 | 5.405714 mV; pcbc `tool_spice.network` + ngspice: 5.405714 mV (−2.6e-12) | 5.405704 mV | −1.9e-6 (vs pcbc + ngspice: −1.9e-6) | 7.8–9.9 s (refill 1.1 s, load 1.9 s, solve 0.08 s); pcbc + ngspice 0.13–0.22 s | **Pass** (≤ 5e-3) |
| padne (container) | 〃 | 〃 | 〃 | `pour`, branch A (4 mm, 2 A), x = 88 and 112 | 5.897143 mV; pcbc + ngspice 5.897143 mV | 5.897143 mV | −1.3e-9 (vs pcbc: −1.3e-9) | same run | **Pass** |
| padne (container) | 〃 | 〃 | 〃 | `pour`, branch B (3 mm, 1 A), y = 32 and 52 | 3.276190 mV; pcbc + ngspice 3.276190 mV | 3.276148 mV | −1.3e-5 (vs pcbc: −1.3e-5) | same run | **Pass** |
| padne (container) | 〃 | 〃 | 〃 | `pour`, pad to pad: U1.1 → L1.1, U1.1 → L2.1 | pcbc + ngspice (equipotential pads): 27.029 / 21.295 mV | 27.999 / 21.869 mV (point contacts) | +3.6 % / +2.7 % | same run | recorded, **not judged** (below) |
| openEMS | 0.37.0 (openEMS-Project `974294b`, openEMS `305df56`, CSXCAD 0.7.0 `c46e320`) | GPL-3.0-or-later (CSXCAD LGPL-3.0) | `~/tools/openems/opt`, Python `~/tools/openems/venv` | microstrip Z0, Pozar Ex. 3.7: εr 9.9, h 0.5 mm, w 0.483 mm, t 0; MSL port (telegrapher's extraction), 1 GHz | 49.888 Ω (Hammerstad–Jensen = scikit-rf, row 3's transcription) | 49.603 Ω | −0.57 % | 64 s (113652 cells) | **Pass** (≤ 2 %) |
| openEMS | 〃 | 〃 | 〃 | same line, against the textbook | 50 Ω (Pozar Ex. 3.7) | 49.603 Ω | −0.79 % | 〃 | (recorded) |
| openEMS | 〃 | 〃 | 〃 | same line, ε_eff from the port's β | 6.6231 (H–J) / 6.665 (Pozar) | 6.6019 | −0.32 % / −0.95 % | 〃 | **Pass** (≤ 2 %) |
| openEMS | 〃 | 〃 | 〃 | microstrip Z0, JLC-like 2-layer: FR-4 εr 4.5, h 1.6 mm, w 3 mm, t 0, 0.5 GHz | 50.1083 Ω (H–J = scikit-rf `MLine`) | 49.674 Ω | −0.87 % | 11 s (83886 cells) | **Pass** (≤ 2 %) |
| openEMS | 〃 | 〃 | 〃 | same line, ε_eff | 3.3933 (H–J) | 3.3723 | −0.62 % | 〃 | **Pass** |
| openEMS | 〃 | 〃 | 〃 | edge-coupled microstrip, odd mode (+1/−1 MSL ports): w 0.3, s 0.2, h 0.2 mm, εr 4.5, t 0, 1 GHz; Z_diff = Z_odd,1 + Z_odd,2 | 98.553 Ω (Kirschning & Jansen, IEEE MTT-32(1) 1984, 83–90, static; 0.6 % stated) | 98.068 Ω | −0.49 % | 33 s (87248 cells) | **Pass** (≤ 2.5 %) |
| openEMS | 〃 | 〃 | 〃 | same pair, ε_eff,odd | 3.0226 (K–J) | 3.0147 | −0.26 % | 〃 | **Pass** |
| openEMS | 〃 | 〃 | 〃 | same pair, even mode (+1/+1); Z_cm = Z_even / 2 | 32.054 Ω (K–J) | 31.904 Ω | −0.47 % | 44 s | **Pass** (≤ 2.5 %) |
| openEMS | 〃 | 〃 | 〃 | same pair, ε_eff,even | 3.5644 (K–J) | 3.5959 | +0.88 % | 〃 | **Pass** |
| openEMS | 〃 | 〃 | 〃 | rectangular loop 100 × 50 mm, 1 × 1 mm bar, uniform current (σ = 4053 S/m: skin depth 2.5 mm at 10 MHz), 50 Ω lumped port in a 1 mm gap; L from Im Z at 2–10 MHz; **2 cells** across the bar | 254.878 nH (Grover's sum of Rosa's bar and filament forms; Rosa 1908, Bull. Bur. Stand. 4, 301; Grover 1946) | 240.542 nH (R 73.24 Ω; DC 73.78 Ω) | −5.62 % | 7.8 min (298146 cells) | (recorded) |
| openEMS | 〃 | 〃 | 〃 | same loop, **4 cells** across the bar | 〃 | 247.521 nH (R 73.29 Ω) | −2.89 % | 18.0 min (446082 cells) | (recorded) |
| openEMS | 〃 | 〃 | 〃 | same loop, Richardson 2 L(4) − L(2) (first-order convergence in the cell size, measured) | 〃 | 254.500 nH | −0.15 % | 25.8 min (both) | **Pass** (≤ 1 %) |
| gerber2ems | `39d13fc` (main, 2026-10-16) on openEMS-Project `a305877` (openEMS `32c5c6b`) | Apache-2.0; meshes through `triangle` (below) | `~/tools/openems/venv-g2e`, gerbv `~/tools/openems/gerbv` | KiCad-exported 2-layer board: 0.35 mm F.Cu trace, 20 mm, over a B.Cu plane, 0.2 mm εr 4.5; `gerber2ems -a`; line impedance at its own MSL ports, 1 GHz | 52.193 Ω (H–J at t = 0: gerber2ems's copper is zero-thickness; 49.71 Ω with the board's 35 µm) | 53.911 / 54.027 Ω (ports 1 / 2) | +3.29 % | 12 s (76908 cells) | **Pass** (≤ 5 %) |
| gerber2ems | 〃 | 〃 | 〃 | its own reported \|Z\| (50 (1 + S11)/(1 − S11), S11 referred to the ports' measured impedance), mean over 0.2–6 GHz | — (not Z0; recorded) | 47.05 Ω | — | 〃 | (recorded) |
| gerber2ems | `39d13fc` on openEMS **v0.37.0** | 〃 | `~/tools/openems/venv` | the same run | — | **fails** after the FDTD run (below) | — | — | **Fail** (version) |
| Freerouting CLI | 2.5.0 (native, build 2026-10-05) | GPL-3.0 | `~/tools/freerouting/freerouting-cli` | hand-written DSN: two crossing nets of SMD pads on 2 layers, width 0.25, clearance 0.2 mm | fully routed pad to pad, clearance ≥ 0.2 mm, inside the board (checked from the SES here), same SES twice | routed, 2 vias, 9 segments, worst clearance 6.375 mm, identical second run | — | 0.5 s | **Pass** |

scikit-rf, padne and Freerouting rows were run three times on 2026-10-24 with the same answers (Freerouting byte for
byte; the padne container rows, run 2026-10-25, bit for bit); the openEMS and gerber2ems rows are one run of the final suite (2026-10-25), with openEMS stopping on a fixed
timestep schedule (below). A run of the suite before it, stopping on openEMS's default wall-clock checks, gave the same
impedances within 0.02 % and the beta-derived eps_eff within 0.3 % (eps_eff,odd); gerber2ems, on the older openEMS
without that option, moved by 0.007 % between the two runs.

## Not adopted: KiPI — non-commercial terms (direction §0.4c)

**KiPI: not adopted: non-commercial terms (direction §0.4c).** KiPI 0.9.2 (github.com/drewsum/KiPI `5a744cb`, GPL-3.0-
or-later) meshes with Shewchuk's Triangle, whose terms do not allow distribution in a commercial system without the
author's agreement, and KiPI's README adds that its author does not allow inclusion in commercial software. Kept here as
a reference only: on 2026-10-24 it answered the `strip` board's R = ρL/(wt) = 24.080 mΩ and the `plane` board's
0.93371 mΩ to 1e-12 (exact, both boards being one-dimensional), through its Python API with no KiCad, in 1.8–4.0 s; it
never fills zones (a board must come with KiCad's fill). Its install has since been removed from `~/tools`, so its test
and driver no longer run and were removed with this change (they are in git history at `93ddc54`).

## Install record

All under `~/tools/<name>/`, each Python tool in its own venv (Python 3.11.4 from pyenv), nothing under `~/Documents`,
nothing with sudo, no shell profile touched. padne's container image adds 2.14 GB inside Docker Desktop (below);
`~/tools/INSTALL-NOTES.txt` has every version.

- **scikit-rf**: `python3 -m venv ~/tools/skrf/venv && ~/tools/skrf/venv/bin/pip install scikit-rf==2.2.0` (numpy 2.4.6,
  scipy 1.17.1, pandas 3.1.0).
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
- **padne in a container** (2026-10-25), `~/tools/padne-container/`: `Dockerfile`, `build.sh`, `padne-run`. Native
  linux/arm64 on Docker Desktop 20.10.22. The official `kicad/kicad` 10.x images are amd64 only (Docker Hub, read
  2026-10-25), so the base is `ubuntu:24.04` (pinned by digest, 28.9 MB compressed) with KiCad
  `10.0.7~ubuntu24.04.1` from `ppa:kicad/kicad-10.0-releases` (`--no-install-recommends`: no libraries), whose `pcbnew`
  imports in Python 3.12.3. padne `f19bf33` (upstream HEAD) built per its Linux README with the macOS install's one
  adaptation: no `mkl` wheel exists for aarch64, so `--no-build-isolation`, PARDISO skipped, SciPy solves. Python
  dependencies pinned to the macOS venv's versions. Two stages (the compiler and CGAL sources stay in the builder).
  Image `padne-kicad:f19bf33-kicad10.0.7`, id `sha256:419e3eb84487c73c3ea927d1abb58dd5b967549201494bce5f1aba3b454fddec`
  (a local build: the id is the config's digest), 2.14 GB (KiCad 1.0 GB, padne's venv 1.0 GB, mostly PySide6). First
  build 27 min, nearly all of it apt downloads at 0.3–0.5 MB/s. padne's own test suite in the image: 720 passed,
  195 skipped (GUI tests not run). `padne-run` runs it with `--network none --read-only --cap-drop ALL`, the project
  directory mounted read-only, the work on a copy in the container's tmpfs, a 900 s kill timer.
- **Freerouting**: `freerouting-cli-2.5.0-macos-arm64.tar.gz` from the v2.5.0 release; sha256
  `515eded3c615c13eaa336d5044f5df042bdb8d67181aac30fd0f7a457f1f93a7`, equal to the release's
  `freerouting-cli-2.5.0-checksums.txt` and to GitHub's asset digest. One file, a GraalVM native arm64 binary (ad-hoc
  signed); no Java needed.
- **openEMS 0.37.0** with its Python bindings, and **gerber2ems**: everything under `~/tools/openems/` (4.3 GB:
  venv 1.9 GB, conda prefix 1.7 GB); the full record, with every version, commit, checksum and licence, is in
  `~/tools/INSTALL-NOTES.txt`. In short:
  - The documented macOS route (`brew install cmake boost hdf5 cgal vtk`, then `./update_openEMS.sh`) was **not used**:
    its Homebrew dry run would install 22 formulae and **upgrade 26 already installed** (gcc 14 → 16, which takes
    `gcc-14` off the PATH; eigen 3.4 → 5.0; harfbuzz, glib, sqlite, pkgconf 2 → 3, …), then run Homebrew's
    installed-dependents check over tools in use by other work (ngspice, qemu, qt@5, ffmpeg). Homebrew cannot
    downgrade. VTK from source was tried and abandoned (at this machine's load the compile ran at about one core).
  - Built instead: Boost 1.92.0 (static: thread, date_time, serialization, chrono, program_options) and CGAL 6.2.1
    (headers) from source into `deps/`; VTK 9.7.1 and HDF5 2.2.0 as conda-forge binaries in a private prefix
    `conda/` (with the existing `~/miniforge3` conda, `--override-channels -c conda-forge`, its package cache deleted
    after); openEMS-Project `v0.37.0` by its own `./update_openEMS.sh opt --disable-GUI --skip-dep-check --python`
    (scripts read first: no sudo; it deletes only its own `mktemp` directory), Apple clang, into `opt/`; TinyXML 2.6.2
    and its 5 patches fetched and SHA-256-checked by its `build_tinyxml.sh`. GUI (AppCSXCAD), CTB and hyp2mat not built.
  - Python: a Python 3.11.4 (pyenv) venv `venv/` with the CSXCAD/openEMS bindings from that build, numpy, h5py,
    matplotlib, and gerber2ems's pinned dependencies (pip, PyPI).
  - gerber2ems (`39d13fc`) does not run on openEMS v0.37.0 (below), so the openEMS commit its README pins,
    openEMS-Project `a305877` (2026-01-22), is built the same way into `opt-g2e/`, with an overlay venv `venv-g2e/`
    holding only that build's CSXCAD/openEMS and gerber2ems (everything else is read from `venv/` through a `.pth`).
  - gerbv 2.13.0 (gerber2ems renders Gerbers with it): the project's macOS release zip, SHA-256 equal to GitHub's
    digest, with a launcher that sets `DYLD_LIBRARY_PATH` to its bundled dylibs (they keep Homebrew install names; with
    the launcher nothing loads from Homebrew).
  - VTK from conda-forge brings conda's libc++ into the openEMS process beside the system one (openEMS is built with
    Apple clang). Every case below ran clean; it is noted as the one unusual thing about this build.

## What works, what does not

**scikit-rf.** Does what its documentation says, and pcbc's translation (metres, `zl_eff`/`ep_reff` as the quasi-static
values, `has_metal_backside=True` for grounded CPW, CPW's `w` = centre strip and `s` = gap) is pinned to 1e-6 against the
papers. With a strip thickness `t`, `MLine` refuses to construct unless `rho` is given (its loss model needs it; the
quasi-static values do not depend on it). The CPW thickness correction is a first-order a-posteriori term, not in
Ghione–Naldi, so the CPWG cases use t = 0. No coupled microstrip or stripline (the audit noted it; openEMS has the
pair). The microstrip was not cross-checked against KiCad's own transline code: in KiCad 10.0.6 that code is reachable only from
the PCB Calculator GUI.

**padne.** The solver is right (0.001 % strip, 0.05 % plane). The KiCad path **cannot run on macOS**, for two
independent reasons:

1. padne loads boards through `pcbnew` (KiCad's SWIG module) in its own interpreter and needs Python ≥ 3.10
   (`requires-python`, `match` statements in `padne/kicad.py`, SciPy ≥ 1.15). KiCad 10.0.6 for macOS bundles
   **Python 3.9.13** (`/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework`); compiling `padne/kicad.py`
   there is a `SyntaxError` at line 204. So KiCad's bundled Python does not work for padne.
2. In padne's 3.11 venv, kigadgets finds KiCad's `pcbnew.py`, but `_pcbnew.so` is a 3.9 extension and fails to load
   (`dlopen ... Library not loaded: @rpath/libwx_osx_cocoau_gl-3.2.0.dylib`; it would be the wrong ABI anyway).

padne supports Linux only (its classifiers and CI), so the KiCad path runs in a Linux container, `padne-run`
(2026-10-25). There it is right to 4e-5 on the strip and the plane and to 1.3e-5 on the pour, and it agrees with pcbc's
own answer on the pour's copper to the same digits. What the container runs shows:

- **Compare cross-sections, not points.** The plane's 1 × 20 mm pads are connected at their centre points, so the
  current spreads from a point into a 20 mm wide sheet; at the probes (15.5 mm from each contact) the centreline drop is
  still +0.97 % off the one-dimensional answer. The mean potential of a cross-section is exactly the one-dimensional
  solution (every other term of a strip's potential is cos(nπs/w) across it, whose mean is zero), so the tests average
  20 points across each section by the midpoint rule: +3.9e-5. A pcbc check on padne reads section means, or pins
  edges.
- **KiCad fills, padne reads.** padne plots the board's saved copper and never fills a zone. The pour fixture is
  written unfilled, as pcbc emits zones; `padne-run --refill-zones` has KiCad 10.0.7 fill it in the container
  (`kicad-cli pcb drc --refill-zones --save-board` on a copy), and padne's copper is then 715.97 mm² against the
  outline's 716 (KiCad rounds the convex corners by half the zone's minimum width). Unfilled, padne would see only the
  three pads.
- **The pour against pcbc.** A regulator pad U1.1 and two load pads, L1.1 drawing 2 A and L2.1 drawing 1 A, on a T of
  uniform strips (trunk 6 mm, branches 4 and 3 mm). pcbc's answer on the same copper: each leg as wide segments through
  `tool_spice.network` (its centreline resistance, pads as nodes, only copper outside a pad charged), cut at the
  sections, solved by ngspice-47 (`tool_spice.solve`, which writes its deck and runs it through `src/pcbc/ngspice.py`,
  the one solve every current split the build judges goes through). The drop between sections agrees to 1.3e-5 on every leg, and the signs
  agree (the current flows out from U1.1). It is a tree, so each leg's current is fixed by the declared loads; what
  the case proves is the whole chain: the fill, the directives (`CURRENT f=load t=U1.1` draws at the load and returns
  at the regulator), the conductivity and the stackup's 35 µm on one side, pcbc's widths, lengths and ngspice on the
  other. pcbc's extraction itself has no pour model (`tool_spice` reports a poured net `not checked`); a pour of
  uniform strips is the shape where its segment model and the copper are the same thing.
- **Pad-to-pad drops differ, and should.** padne's U1.1 → L1.1 is 3.6 % above pcbc's and U1.1 → L2.1 2.7 % above:
  padne's point contacts add the spreading term below (it grows as the mesh is refined), and pcbc's 1-D legs meet at the
  junction's centre where the copper is two-dimensional. Recorded, not judged; a requirement on a pad-to-pad drop needs
  an agreed contact model before either number can judge it.
- **Time.** A `padne-run` is 5–10 s on these boards, of which padne's solve is under 0.15 s: container start and exit
  about 3 s, pcbnew's import and plotting the board 2–3 s, KiCad's refill 1 s. The first run after Docker starts took
  20 s. That is commit-time, not inner-loop, speed (`docs/direction.md` §0.4).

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
number with an equipotential-pad model such as KiPI's or pcbc's; that is why the KiCad-path tests compare two interior
cross-sections.

**openEMS.** Headless, deterministic (with the option below), and right: every known answer lands within 1 % of the
published closed form (the loop's by extrapolation, below), and the microstrip converges onto Hammerstad–Jensen
(= scikit-rf) as the mesh is refined. What pcbc's translation must get
right, as measured here:

- **The MSL port is the measuring instrument.** Its line impedance is the telegrapher's Z0 = √(V·dV/dz ÷ I·dI/dz) from
  three voltage and two current probes, independent of the terminations, and its β gives ε_eff; the driver makes the
  whole line one MSL port fed near one end, measured mid-line, running into PML. For the pair, two MSL ports driven
  +1/−1 (or +1/+1) give the odd (even) mode's impedance on each strip; the two strips agree to 0.1 %.
- **Mesh.** The thirds rule at every strip edge, the substrate's z spacing matched to the strip's x spacing (w/16), walls
  20 h out. The z spacing matters as much as the x: on Pozar's line, x refined alone moved Z0 the wrong way. Measured on
  Pozar's line (Hammerstad–Jensen 49.888 Ω):

  | x cells across the strip / z lines in the substrate | cells | Z0 at 1 GHz | vs H–J |
  |---|---|---|---|
  | 8 / 9 | 63 960 | 49.352 Ω | −1.07 % |
  | 16 / 17 | 110 946 | 49.590 Ω | −0.60 % |
  | 24 / 26 | 166 296 | 49.723 Ω | −0.33 % |

  (Tuning runs, before `--exact-endcriteria`; the test runs 16 / 18, the driver's default.) Error roughly ∝ cell size;
  the extrapolated limit is ≈ 49.85 Ω, 0.1 % from Hammerstad–Jensen. Wider walls (10 h → 20 h) and PML instead of MUR on
  the walls moved Z0 by ≤ 0.5 %.
- **Zero-thickness strips only, for now.** The MSL port's current probe is a loop round a sheet; on a strip of finite
  thickness it would cut through the copper. Every reference here is a t = 0 form, so every case is t = 0. Thick copper
  needs current probes that enclose the strip — a driver change, not yet made or tested.
- **Loop inductance.** A loop with a lumped port in a gap gives Z = R + jωL/(1 − ω²LC); L is the intercept of ω/Im Z
  against ω² over 2–10 MHz (Im Z/ω drifts by 0.03 % across the band). Grover's formula assumes uniform current, so the
  bar's conductivity is set low (σ = 4053 S/m, skin depth 2.5 mm at 10 MHz against a 0.5 mm half width): the measured
  R equals the DC resistance, which the test asserts. **FDTD loop inductance converges at first order in the cell size
  across the conductor**, from below: 2 cells across the bar gave −5.6 %, 4 cells −2.9 % (the error halves), and the
  Richardson value 2 L(4) − L(2) lands −0.15 % from Grover — so the test runs both and judges the extrapolation. A
  single run at a practical resolution under-reads L by several percent; pcbc's use of openEMS for loop or via
  inductance must extrapolate the same way or resolve the conductor much more finely. Ruled out on the way, by
  measurement: the PML distance (openEMS puts its PML inside the meshed volume, its last 8 cells; moving it from ~20 mm
  to ~90 mm clear of the loop changed L by 0.2 %), and using the loop's plane as a PMC symmetry wall (it halves the
  volume, but openEMS then gives the bar's cells on that wall no conductivity: R came out 1.32 × DC), so the full
  volume is meshed.
- **Deterministic only with `--exact-endcriteria`.** By default openEMS evaluates its energy end criterion every ~4 s
  of wall-clock time, so the step it stops at, and the last digits of every answer, depend on the machine's load (two
  runs of the FR-4 case differed by 0.01 %). v0.37.0 has `--exact-endcriteria` (evaluate every Nyquist interval: a
  machine-independent stopping step); the driver passes it, and §0.2's "headless and deterministic" holds with it.
- **Cost.** At this machine's load a microstrip or pair case takes 10–90 s and the loop (two runs) 25.8 min; on an idle M2 openEMS runs
  several times faster. That fits §0.4c's place for it (at commit and at the end, on the nets a requirement names), not
  the inner loop.

**gerber2ems.** The idea fits pcbc's commit-time check exactly (fab outputs in, openEMS run out), and on the
KiCad-exported board it measures the trace within +3.3 % of Hammerstad–Jensen in 12 s (rasterising, meshing, one FDTD
run, post-processing). Four things to know before adopting it:

1. **It does not run on openEMS v0.37.0.** After the FDTD run, its post-processing re-adds MSL "virtual ports" to the
   loaded geometry to read the probe files; openEMS `bbb8760` (2026-09-15, "python: reject ports with the number of an
   existing port", in v0.37.0) made that a `ValueError: port 0: a probe named "port_ut_0A" already exists`. It runs on
   the openEMS commit its README pins (openEMS-Project `a305877`), which is what the test uses. A fix belongs upstream
   (build the placeholder ports on a fresh structure).
2. **Copper is zero-thickness.** It reads the stackup's copper thickness and does not use it, so a line designed at
   49.71 Ω with 35 µm copper simulates at about 52–54 Ω: +5 % on this thin stackup. The known answer is therefore the
   t = 0 form.
3. **Its reported impedance is not Z0.** `Z = 50 (1 + S11)/(1 − S11)` with S11 referred to the port's own measured
   line impedance; here it read 47.1 Ω while the line is ~54 Ω. The KAT reads the ports' measured line impedance
   (`g2e_driver.py`, from gerber2ems's own probe files).
4. **Licence: its geometry step meshes with `triangle`** (nanomesh → `triangle` 20250106, an LGPL-3.0 wrapper of
   Shewchuk's Triangle), the same Triangle that rules out KiPI. A pcbc for boards for sale cannot depend on gerber2ems
   as it stands; openEMS itself (driven by pcbc's own geometry translator) has no such restriction.

It also needs the KiCad SI-wrapper's `stackup.json` (KiCad does not write it; `make_g2e_board.py` writes it from the
board's stackup), position-file ports named by the footprint `Simulation_Port`, a `-PTH.drl` even with no holes, and
`gerbv` on PATH.

**Freerouting.** The native CLI routes headless in 0.5 s and is deterministic (same SES twice). It has telemetry on by
default (`profile.allow_telemetry: true`, `usage_and_diagnostic_data.disable_analytics: false`) and keeps settings and
logs in `~/Library/Application Support/freerouting`. The test therefore passes `-da --profile.allow_telemetry=false
--user_data_path=<tmp> --gui.enabled=false --logging.file.enabled=false`; under `sandbox-exec` with all network denied
it routes the same SES. `-mp` is deprecated in 2.5.0 (`--router.autorouter.max_passes=`). Not tested here, from the
audit: no "route these nets only" option, and no per-link widths, station order or pairs-as-one.

## Licences

- **scikit-rf**: BSD-3-Clause.
- **padne**: GPL-3.0-or-later (`LICENSE`, `pyproject.toml`). Separate process only (§0.4b).
- **padne in its container**: padne GPL-3.0-or-later, KiCad GPL-3.0-or-later, CGAL (compiled into padne's mesher)
  GPL-3.0-or-later / LGPL-3.0 by package, PySide6 LGPL-3.0, pygerber MIT, numpy/scipy/shapely BSD-3-Clause; all in
  the container, run as a separate process; nothing restricts use on a board for sale.
- **Freerouting**: GPL-3.0. Separate process only.
- **openEMS**: GPL-3.0-or-later; **CSXCAD**: LGPL-3.0-or-later; **fparser**: LGPL-3.0; TinyXML: zlib. Run as their own
  process (§0.4b), which per §0.4c does not restrict use on commercial boards. Build dependencies: Boost (BSL-1.0),
  CGAL (GPL-3.0-or-later / LGPL-3.0-or-later; compiled into CSXCAD), VTK and HDF5 (BSD-3-Clause), TBB (Apache-2.0), and
  from conda-forge as VTK's dependencies Qt 6 (LGPL-3.0) and, through `vtk-io-ffmpeg` (needed only because VTK's CMake
  export names that library; openEMS does not load it), an ffmpeg GPL build.
- **gerber2ems**: Apache-2.0. Its dependency `triangle` is an LGPL-3.0 wrapper around Shewchuk's Triangle, whose own
  header allows distribution in a commercial system only by direct arrangement with its author: the KiPI restriction
  (§0.4c). nanomesh: Apache-2.0.
- **gerbv**: GPL-2.0-or-later. Separate process only.

## Side effects outside `~/tools`

- The first two Freerouting runs (`--version`, `--help`, before its telemetry defaults were read) used the defaults and
  wrote `~/Library/Application Support/freerouting/freerouting.json` (a profile id, telemetry allowed). Whether they
  sent anything is unknown. The file is left for the owner; every later run used a temporary `--user_data_path`.
- padne's build wrote `~/tools/padne/src/build/` (KiPI's `__pycache__` went with its install).
- This session (openEMS, 2026-10-25): nothing written outside `~/tools/openems` except pip's own wheel and HTTP cache
  (`~/Library/Caches/pip`, ~300 MB added) and Homebrew's cache of the bottle manifests its `--dry-run` fetched. No
  Homebrew formula was installed or upgraded; conda could not register the prefix in `~/.conda/environments.txt` (that
  file is root-owned) and wrote nothing there.
- The container work (2026-10-25) started Docker Desktop (it was not running) and left in it the image (2.14 GB), the
  pinned `ubuntu:24.04` base and 2.36 GB of build cache (`docker builder prune` reclaims the cache). No container is left
  running; `padne-run` removes each container when it exits. Nothing else outside `~/tools`.

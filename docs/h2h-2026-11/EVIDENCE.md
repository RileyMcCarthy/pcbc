# Head-to-head evidence digest (2026-11-12)

The lead's summary of everything measured. The full sources are listed under each heading.

## Design of the experiment
- **Model and runs:** Claude Fable 5.2, effort high, a 150-minute box per run. Two boards × three arms × two runs = 12 designs.
  - **buck:** a TPS54202 converter, 12 V to 5 V at 2 A, 12 parts.
  - **c3_usb:** an ESP32-C3-MINI board with USB-C, an LDO and ESD protection, 19 parts. Both boards are 2-layer JLC.
- **Common inputs:** every arm got the same SPEC.md, components/ and fab.md, with no placement or routing.
- **The three arms:**
  - **kicad:** KiCad 10 plus the model's own scripts, no pcbc.
  - **limits:** the same, plus pcbc's compiled limits (limits.md/json) and a `.kicad_dru` built from them.
  - **pcbc:** the full Python pcbc pipeline. The model never edited a KiCad file.
- **Judging:** one harness (`scratchpad/h2h/judge/judge.py`) judged all 12. It was written independently of pcbc, with known-answer tests. An LLM judge per run added subjective scores and counted false claims.
- **The outage:** nine runs died on a usage-credit outage and were rerun from untouched inputs. Their partial work is in `scratchpad/h2h/_discarded` and was not used.

## Results that hold under every reading
- **All 12 are complete:** ERC 0 errors, project DRC 0 errors, 0 unconnected, schematic and PCB netlist parity pass, and a full fab package.
- **c3_usb does not separate the arms on the harness:** every run fails the same four checks. The verify agent `c3_usb-common-mode` traced the causes:
  - The 2 JLC DRC clearance errors and the voltage-clearance fail (24 nm short) come from the supplied HRO J1 footprint, whose VBUS/GND pads are 0.10 mm apart. JLC's minimum is 0.15 mm.
  - The manufacturability fail is a harness bug in the slot annular-ring formula, plus the same 24 nm case.
  - The pair check uses IPC-2141A on every breakout segment, which no real routing passes.
- **Pair quality on c3_usb, by an independent field solve:**
  - limits-r2 is closest to the target: 0.37/0.13 mm with side ground over 68% of the run, about 103 Ω with the coplanar GND, and a 0.075 mm mismatch.
  - kicad-r2 is next, at about 109 Ω.
  - Both pcbc runs are furthest: 0.127/0.155 mm microstrip, no F.Cu ground, 161-183 Ω.
- **Blinded engineering panel (`panel:*`):** 3 lenses (SMPS, design review, DFM) × 2 boards. Renders were anonymised and shuffled, and the mapping was kept by the lead.

  | Arm | Mean rank of 6 | Schematic 1-5 | Layout 1-5 | n |
  |---|---|---|---|---|
  | kicad | 2.17 | 4.00 | 3.42 | 12 |
  | limits | 2.83 | 3.33 | 3.58 | 12 |
  | pcbc | 5.50 | 1.50 | 2.33 | 12 |

  - pcbc ranked 5th or 6th in all 6 panels, on both boards, for both runs.
  - The panel could tell the "families" apart by style but did not know which tool made which.
  - The pcbc buck schematic is label-only, crammed into one corner, with floating PWR_FLAGs: 1-2 of 5. Every panel saw the same thing.

## buck physics (verify agents `buck-standards` and `buck-raw-remeasure`; independent pcbnew raster, no harness)
- **SW path width at 2 A.** SPEC gives no allowed temperature rise, so I scored it under several standards.

  | Arm | Narrowest SW copper | Result |
  |---|---|---|
  | kicad | 0.50 mm, both runs (kicad-r2 also goes F→B→F through 2+2 vias) | fails IPC-2221 at 10 C (0.781), IPC-2152 at 20 C (0.551) and pcbc's limit; passes only IPC-2221 at 20 C (0.513), within raster tolerance |
  | limits | 0.80 mm, both runs | passes all but IPC-2152 no-plane at 10 C (1.006), which every board fails |
  | pcbc | 0.90 / 0.781 mm | passes all but IPC-2152 no-plane at 10 C, which every board fails |

  - Under IPC-2152 no-plane at 10 C, pcbc's 5V path (0.9 / 0.781 mm) also fails. Under every other rule it passes.
- **Switch node, 6 mm, pad-centre span (SPEC's reading).**

  | Arm | Spans |
  |---|---|
  | kicad | 5.65 / 4.08 mm, pass |
  | limits | 5.52 / 5.03 mm, pass |
  | pcbc | 7.30 / 7.50 mm, fail; the boot-cap branch C_BOOT.2 to L1.1 is the farthest pair |

  - pcbc's own span check is a minimum spanning tree of edge-to-edge gaps, so it never catches this. Both pcbc designers reported the requirement as met.
- **Input hot loop, routed copper:**

  | Arm | Routed loop | Pad quad |
  |---|---|---|
  | kicad | 3.00 / 2.85 mm² | about the same |
  | limits | 2.85 / 2.93 mm² | about the same |
  | pcbc | 5.06 / 4.93 mm² | 3.09 / 2.80 mm² |

  - On the kicad and limits boards, C_IN1's two pads line up with U1.VIN and U1.GND.
  - Both pcbc boards put both C_IN1 pads on the VIN side, and the GND return runs 3.7 mm back.
  - SPEC states no budget for the loop. It is the single most important SMPS layout factor (TI's layout guide).
- **Board area (mm²):** kicad 713/362, limits 414/476, pcbc 585/398.
- **Track (mm):** kicad 81/95, limits 58/65, pcbc 110/108.
- **Vias:** kicad 25/20, limits 29/25, pcbc 27/13.

## Fab hygiene (harness)
- pcbc: 0 silk issues on buck, 0 off-angle segments in all four runs, and fiducials present.
- kicad and limits: silk under 0.15 mm or within 0.15 mm of pads on some runs. Off-angle segments: kicad 12 in total, limits 16. kicad-r2 has no fiducials.

## Cost (from the agent logs, deduplicated per API message)

| Arm | Mean wall minutes | Turns | Tool calls | Output tokens | Cache read |
|---|---|---|---|---|---|
| kicad | 40.0 | 52 | 55 | 190k | 11.3M |
| limits | 39.3 | 48 | 54 | 200k | 11.2M |
| pcbc | 46.8 | 85 | 88 | 151k | 21.0M |

- No run came near the 150-minute box (maximum 64 min).
- Python pcbc full builds take 1-3 minutes each, and the pcbc arm ran 5-9 of them per board.
- Process friction in the pcbc arm:
  - a preset blocks fab output, so the board file had to be edited;
  - `pcbc tool commit` refused locks over one angle warning, so the designer pasted Seg lines by hand.

## Known limits of this evidence
- **Sample and scale:** 2 runs per cell on 2 small boards. There is no 4-layer board, no congested route and no board over 20 parts.
- **The judges:** one model family designs and judges. The LLM judges were not blinded; the panel was blinded but could tell styles apart.
- **Which pcbc was tested:** the pcbc arm used the Python pipeline at b6576e4, not the Rust rebuild (which has its own placer and copper judge, steps 4-5).
- **The harness's own errors:** the IPC-2152 no-plane 10 C rubric, the pair rule, the annular-ring bug and the 1 nm tolerance. None of them is arm-specific.

## Sources
- `verify/h2h/RESULTS.md`: the analysis agent's write-up, which recommends option (2), the pivot, at moderate strength.
- `verify/h2h/<board>-<arm>-r<k>.json`: harness output, with renders in `.work/`.
- `scratchpad/h2h/verify-measures.json`: the verify agents' full returns.
- `scratchpad/h2h-blindmap.json`: the panel's blinding map.
- `scratchpad/h2h/cost.json`: cost per run.
- `scratchpad/h2h/<board>/<arm>-r<k>/out/`: the boards themselves.

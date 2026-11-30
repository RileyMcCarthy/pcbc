# buck: the specification

**Purpose.** 12 V in, 5 V / 2 A out: a TPS54202 synchronous buck converter.

This is the one specification every arm of the experiment reads. It holds the circuit, every requirement the
board file states, the fab and stackup, and what the board file leaves unstated. It holds no placement and no
routing decision: where the parts go, the outline, the copper and any pour are the arm's to decide.
"Board file" below means the source `buck.py`; "line N" is its line number.

## Parts

Paths are relative to `in/` (the cell's input directory). A generic resistor or capacitor has no directory under `components/`: its symbol and footprint are KiCad 10's own library parts, named here (pcbc ships byte-identical copies of those footprints).

| Ref | Value | MPN | LCSC | Manufacturer | Package | Symbol | Footprint | 3D model |
|---|---|---|---|---|---|---|---|---|
| U1 | (none given) | TPS54202DDCR | C191884 | Texas Instruments |  | `components/TI/TPS54202DDCR/TPS54202DDCR.kicad_sym` | `components/TI/TPS54202DDCR/SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod` | `components/TI/TPS54202DDCR/SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.step` |
| L1 | 15uH | FXL0630-150-M | C177243 | Changjiang Microelectronics |  | `components/Changjiang/FXL0630-150-M/FXL0630-150-M.kicad_sym` | `components/Changjiang/FXL0630-150-M/IND-SMD_L7.0-W6.6_FXL0630.kicad_mod` | `components/Changjiang/FXL0630-150-M/IND-SMD_L7.0-W6.6_FXL0630.step` |
| J_IN | (none given) | B2B-XH-A(LF)(SN) | C158012 | JST |  | `components/JST/B2B-XH-A/B2B-XH-A.kicad_sym` | `components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.kicad_mod` | `components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.step` |
| J_OUT | (none given) | B2B-XH-A(LF)(SN) | C158012 | JST |  | `components/JST/B2B-XH-A/B2B-XH-A.kicad_sym` | `components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.kicad_mod` | `components/JST/B2B-XH-A/CONN-TH_B2B-XH-A-LF-SN.step` |
| C_IN1 | 22uF | CL21A226MAQNNNE | C45783 | Samsung | 0805 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0805_2012Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0805_2012Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0805_2012Metric.step (KiCad's installed 3D library) |
| C_IN2 | 22uF | CL21A226MAQNNNE | C45783 | Samsung | 0805 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0805_2012Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0805_2012Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0805_2012Metric.step (KiCad's installed 3D library) |
| C_OUT1 | 22uF | CL21A226MAQNNNE | C45783 | Samsung | 0805 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0805_2012Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0805_2012Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0805_2012Metric.step (KiCad's installed 3D library) |
| C_OUT2 | 22uF | CL21A226MAQNNNE | C45783 | Samsung | 0805 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0805_2012Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0805_2012Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0805_2012Metric.step (KiCad's installed 3D library) |
| C_BOOT | 100nF | CL05B104KO5NNNC | C1525 | Samsung | 0402 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0402_1005Metric.step (KiCad's installed 3D library) |
| R_FB_TOP | 100k | 0402WGF1003TCE | C25741 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| R_FB_BOT | 13.3k | 0402WGF1332TCE | C25879 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| R_EN | 100k | 0402WGF1003TCE | C25741 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |

### Pins of each part

Pin name (the symbol's) -> pad number(s) (the footprint's) -> net. A pin the board file binds to no net is listed as open.

- **U1**: GND (1) -> GND; SW (2) -> SW; VIN (3) -> VIN; FB (4) -> FB; EN (5) -> EN; BOOT (6) -> BOOT
- **L1**: 1 (1) -> SW; 2 (2) -> 5V
- **J_IN**: 1 (1) -> VIN; 2 (2) -> GND
- **J_OUT**: 1 (1) -> 5V; 2 (2) -> GND
- **C_IN1**: 1 (1) -> VIN; 2 (2) -> GND
- **C_IN2**: 1 (1) -> VIN; 2 (2) -> GND
- **C_OUT1**: 1 (1) -> 5V; 2 (2) -> GND
- **C_OUT2**: 1 (1) -> 5V; 2 (2) -> GND
- **C_BOOT**: 1 (1) -> BOOT; 2 (2) -> SW
- **R_FB_TOP**: 1 (1) -> 5V; 2 (2) -> FB
- **R_FB_BOT**: 1 (1) -> FB; 2 (2) -> GND
- **R_EN**: 1 (1) -> VIN; 2 (2) -> EN

## Nets

7 nets, 28 pin connections. `REF.PAD (pin name)`; the same list as `netlist.json` (which is pads only).

- **5V**: C_OUT1.1 (1), C_OUT2.1 (1), J_OUT.1 (1), L1.2 (2), R_FB_TOP.1 (1)
- **BOOT**: C_BOOT.1 (1), U1.6 (BOOT)
- **EN**: R_EN.2 (2), U1.5 (EN)
- **FB**: R_FB_BOT.1 (1), R_FB_TOP.2 (2), U1.4 (FB)
- **GND**: C_IN1.2 (2), C_IN2.2 (2), C_OUT1.2 (2), C_OUT2.2 (2), J_IN.2 (2), J_OUT.2 (2), R_FB_BOT.2 (2), U1.1 (GND)
- **SW**: C_BOOT.2 (2), L1.1 (1), U1.2 (SW)
- **VIN**: C_IN1.1 (1), C_IN2.1 (1), J_IN.1 (1), R_EN.1 (1), U1.3 (VIN)

## Requirements the board file states

Each requirement in plain words, then the board file's own line. Station order in a path is the order the current
flows: it enters at the first station and leaves at the last. `REF.PIN` names a pin by name or by pad number.

### Board

1. **Copper and stackup** (line 36): two copper layers on JLCPCB's 2-layer 1 oz stackup (see Fab and stackup).
   `Board(layers=2, stackup="jlcpcb_2l_1oz")`

### Net voltages and kinds

The board file gives each of these nets a kind word (pcbc's category for the net) and, for two of them, a voltage.

2. **VIN** (line 40): a power net at 12 V. `NetReq("VIN", kind="power", volts=12)`
3. **GND** (line 41): a power net (the ground; no voltage written). `NetReq("GND", kind="power")`
4. **5V** (line 42): a power net at 5 V. `NetReq("5V", kind="power", volts=5)`
5. **SW** (line 43): the switch node, with a 6 mm length budget. The board file does not define the 6 mm further;
   pcbc reads it as a placement budget on how far apart SW's pads may sit (pad-to-pad, straight line), not as a
   routed-track length. `NetReq("SW", kind="switch_node", max_mm=6)`
6. **FB** (line 44): an analog net (the feedback node). `NetReq("FB", kind="analog")`

### Currents and the paths they take

The board file states where its currents come from (line 39, verbatim):

> Currents at 12 V -> 5 V / 2 A, TI TPS54202 (SLVSD26C Table 4-1 pin roles; L1 15 uH; fsw 500 kHz; dI = 7 D / (L fsw)): VIN 1.36 A rms = sqrt(D (Iout^2 + dI^2/12)) at D = 0.463 (~90 % efficient, 0.926 A in); GND 1.53 A rms = sqrt((1 - D) (Iout^2 + dI^2/12)) at the ideal D = 5/12; SW and the 5V load 2 A, Iout.

7. **The switch current** (line 46): 2 A on SW from U1.SW (pad 2) to L1.1. The board file's comment (line 45):
   "The switch current: the regulator's SW pin to the inductor. The boot cap's branch stays thin."
   `Path("SW", "U1.SW", "L1.1", amps=2)`
8. **The load current** (line 48): 2 A on 5V from L1.2, through C_OUT1.1, to J_OUT.1, in that order. Comment
   (line 47): "The load current: the inductor's output, through the first output cap, to the connector."
   `Path("5V", "L1.2", "C_OUT1.1", "J_OUT.1", amps=2)`
9. **The feedback tap** (line 50): the divider's top, R_FB_TOP.1, is fed from 5V at C_OUT1.1, as a feedback
   (sense) connection carrying no stated current. Comment (line 49): "The divider's top: leaves the rail inside the
   output cap's pad and touches 5V nowhere else." `Path("5V", "C_OUT1.1", "R_FB_TOP.1", kind="feedback")`
10. **The input current** (line 53): 1.36 A on VIN from J_IN.1, through C_IN2.1, then C_IN1.1, to U1.VIN (pad 3),
    in that order. Comment on the line: "the input current, through both input caps (their ripple)".
    `Path("VIN", "J_IN.1", "C_IN2.1", "C_IN1.1", "U1.VIN", amps=1.36)`

### Loops

11. **The input hot loop** (line 52): the loop C_IN1.1 -> U1.VIN -> U1.GND -> C_IN1.2 (and back to C_IN1.1) is the
    input hot loop; the board file says it is "checked at placement" (comment, line 51) and writes no area budget.
    `Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2")`

Count: 1 board line, 5 net lines (NetReq), 4 current or order paths (Path: 3 with a current, 1 feedback), 1 loop.

## Fab and stackup

The same text as `fab.md` beside this file.

Both boards name this profile (`Board(layers=2, stackup="jlcpcb_2l_1oz")`). These are the numbers of pcbc's
profile of that name (Python tree, `src/pcbc/stackup.py`), with the citation each number carries there. Where the
profile carries no citation, this file says so. JLCPCB's own published minimums, where they differ, are listed
beside the profile number: the profile number is the limit, the JLC number is the fab's floor.

### Stack (top to bottom)

| Layer | Material | Thickness | Dk | Citation |
|---|---|---|---|---|
| F.Cu | copper, 1 oz | 0.035 mm | n/a | jlcpcb.com/impedance, read 2026-09-19: outer copper 0.035 mm |
| core | FR-4 | 1.53 mm | 4.6 | thickness: the 1.6 mm order less its two coppers (pcbc docs/r1-design.md B.3; JLC publishes no 2-layer stackup). Dk 4.6: the core Dk of JLC's 1.6 mm 4-layer build (jlcpcb.com/impedance, read 2026-09-19), reused for the 2-layer core. JLC's capability page states "FR-4 Dielectric Constants: 4.5 (2-Layer PCB)" (as quoted by pcbc's Rust-tree profile, read 2026-10-27) |
| B.Cu | copper, 1 oz | 0.035 mm | n/a | as F.Cu |

Finished thickness: 1.6 mm. Solder mask (data only, not modelled by the profile): 0.0305 mm over substrate
(1.2 mil), 0.0152 mm over trace (0.6 mil), Dk 3.8 (jlcpcb.com/impedance, read 2026-09-19).

Impedance calibration: none. JLC publishes no 2-layer impedance stackup and no 2-layer impedance row, so any
impedance on this stack is a closed-form formula's number only, uncalibrated against the fab.

### Limits

| Limit | Profile value | JLC published (where different) | Citation |
|---|---|---|---|
| Minimum track width | 0.127 mm (5 mil) | 0.10 mm | profile: "JLC 1-2 layer 5 mil". JLC: "Min. track width and spacing (1 oz) 1- and 2-layer: 0.10 / 0.10 mm (4 / 4 mil)" (jlcpcb.com/capabilities/pcb-capabilities, as quoted by pcbc's Rust-tree profile, read 2026-10-27) |
| Minimum copper clearance | 0.127 mm (5 mil) | 0.10 mm | as above |
| Via (the standard via, no extra cost) | 0.5 mm pad / 0.3 mm drill | min 0.25 mm pad / 0.15 mm drill | profile: "the standard via, no extra cost". JLC: "Min. Via hole size/diameter: 0.15mm hole size / 0.25mm via diameter"; holes under 0.3 mm cost more (jlcpcb.com/help/article/In-what-cases-will-there-be-charged-extra, as quoted by the Rust-tree profile, read 2026-10-31) |
| Minimum via annular ring | 0.1 mm | 0.05 mm | profile: no citation. JLC (same page, as quoted by the Rust-tree profile): "Via diameter should be 0.1mm (0.15mm preferred) larger than Via hole size" |
| Copper to a hole's edge | 0.25 mm | 0.2 mm (via hole to track); 0.28 mm min, 0.35 mm recommended (PTH to track) | profile: "JLC quotes 10 mil (0.254); the rule is 0.25 (4 um under any fab's tolerance)" |
| Hole to hole | 0.5 mm | 0.2 mm (via), 0.45 mm (pad) | profile: no citation |
| Copper to board edge | 0.3 mm | 0.2 mm (routed edge; 0.4 mm on a V-cut) | profile: no citation |
| Solder-mask bridge (dam between openings) | 0.10 mm | 0.10 mm (green, red, yellow, blue, purple); 0.13 mm (black, white) | profile: "JLC's published minimum on its 1 oz rungs" |
| Thinnest pour neck | 0.1 mm | | profile: "meets JLC's 1 oz minimum trace (2-layer 0.10 mm)" |
| Via plating | 0.018 mm | | profile: JLC capabilities, "average hole plating 18 um" |
| Via tenting | every via tented, both sides | | profile: pcbc's choice (keeps solder out of a barrel next to a pad) |
| Via fill (IPC-4761 Type VII, filled and capped) | offered by the profile, drill 0.15 to 0.55 mm, a paid line on the order form, not the default | the Rust-tree profile states JLC gives no fill availability for 1 to 4 layers | profile: pcbc docs/router-plan.md section 3 ("via-in-pad, filled and capped, 0.15 to 0.55"). Contested, see the note below |
| Silkscreen text height | 1.0 mm | | profile: JLCPCB's published minimum ("Minimum text height 40 mil (1.0mm)", jlcpcb.com/capabilities/pcb-capabilities as quoted by the Rust-tree profile, read 2026-10-27) |
| Silkscreen line width | 0.15 mm | | profile: JLCPCB's published minimum ("Minimum Line Width >=0.15mm", jlcpcb.com/capabilities/pcb-capabilities as quoted by the Rust-tree profile, read 2026-10-27) |
| Silkscreen to pad / silk to silk | 0.15 mm | | profile: JLCPCB's published minimum ("The Minimum Distance Between Pad and Silkscreen is 0.15mm", jlcpcb.com/capabilities/pcb-capabilities as quoted by the Rust-tree profile, read 2026-10-27) |

Note on via fill: the Python profile records filled-and-capped vias as offered; pcbc's Rust-tree profile (read
2026-10-28) reads JLC's capability page as stating that process for 6 layers and above and stating no availability
for 1 to 4 layers. A via inside a pad on this board cannot be assumed filled.

### Assembly

JLCPCB SMT assembly places a BOM line by its LCSC part number. Every part on both boards gives one.
JLC asks for edge rails and fiducials for standard assembly: three to four 1 mm fiducials with a 2 mm mask opening,
at least 3.35 mm from the board edge (jlcpcb.com/help/article/how-to-add-edge-rails-fiducials-for-pcb-assembly-order,
as quoted by the Rust-tree profile, read 2026-11-01).

### Tools on this machine

KiCad 10.0.6: `kicad-cli` (/opt/homebrew/bin/kicad-cli), and KiCad's bundled Python 3.9.13 with `pcbnew`
(/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3). KiCad's
libraries: /Applications/KiCad/KiCad.app/Contents/SharedSupport/{symbols,footprints,3dmodels}.

## What the board file leaves unstated

Said here as unstated; the arm decides or leaves each one open, and says which.

- The outline, its size and shape, mounting holes, and where any part goes (the board file has no outline and no
  placement; the outline is to come from the placement).
- Any plane or pour: `Board()` declares no plane on either layer.
- A temperature rise, or an ambient temperature, for any current: the currents are given, the allowed rise is not.
- The input hot loop's area or inductance budget (line 52 names the loop only).
- How far FB (or the divider) must keep from SW, or from anything else.
- An allowed length, width or layer for any path; a via count or via size for any path; whether a path may change
  layer.
- Voltages on SW, BOOT, EN and FB: none written (SW swings with VIN; BOOT rides on SW; neither peak is stated).
- Creepage or a clearance from voltage beyond the fab's minimum: only the two rail voltages (12 V, 5 V) are given.
- Ripple, transient or load-step figures for VIN or 5V; the TPS54202's switching frequency appears only in the
  line-39 comment (500 kHz).
- Any thermal requirement (no part's dissipation is stated) and any impedance requirement (none).
- Silkscreen content, fiducials, test points, and the connectors' facing direction.
- Which copper carries GND's 1.53 A rms: line 39 states the current, and no path names where it flows.
- The current split between the two 22 uF output capacitors and between the two input capacitors beyond the path
  order given.

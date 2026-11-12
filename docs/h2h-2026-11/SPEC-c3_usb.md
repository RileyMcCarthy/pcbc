# c3_usb: the specification

**Purpose.** USB-C 5 V -> AP2112 3.3 V LDO -> ESP32-C3-MINI-1-N4 module, with USB data, reset and boot buttons
and a status LED.

This is the one specification every arm of the experiment reads. It holds the circuit, every requirement the
board file states, the fab and stackup, and what the board file leaves unstated. It holds no placement and no
routing decision: where the parts go, the outline, the copper, any pour and any keep-out are the arm's to decide.
"Board file" below means the source `c3_usb.py`; "line N" is its line number.

Part notes the board file gives (lines 192 to 195): D1 is a KT-0603R, Kento red 0603, LCSC C2286; its symbol and
footprint are the LCSC/EasyEDA pair, "A on pad 1, K on pad 2, the reverse of KiCad's LED_0603". The ESP32 module's
part file says its unused GPIOs may float (they are open below). U1's exposed pad, pad 49, is GND.

## Parts

Paths are relative to `in/` (the cell's input directory). A generic resistor or capacitor has no directory under `components/`: its symbol and footprint are KiCad 10's own library parts, named here (pcbc ships byte-identical copies of those footprints).

| Ref | Value | MPN | LCSC | Manufacturer | Package | Symbol | Footprint | 3D model |
|---|---|---|---|---|---|---|---|---|
| J1 | (none given) | TYPE-C-31-M-12 | C165948 | HRO |  | `components/HRO/TYPE-C-31-M-12/TYPE-C-31-M-12.kicad_sym` | `components/HRO/TYPE-C-31-M-12/USB-C_SMD-TYPE-C-31-M-12_1.kicad_mod` | `components/HRO/TYPE-C-31-M-12/USB-C_SMD-TYPE-C-31-M-12_1.step` |
| U3 | (none given) | USBLC6-2SC6 | C2687116 | UMW |  | `components/UMW/USBLC6-2SC6/USBLC6-2SC6.kicad_sym` | `components/UMW/USBLC6-2SC6/SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod` | not supplied: the footprint names `SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.step`, which is not in `components/UMW/USBLC6-2SC6/` |
| R_CC1 | 5.1k | 0402WGF5101TCE | C25905 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| R_CC2 | 5.1k | 0402WGF5101TCE | C25905 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| C_VBUS | 10uF | CL10A106KO8NQNC | C962136 | Samsung | 0603 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0603_1608Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0603_1608Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0603_1608Metric.step (KiCad's installed 3D library) |
| C_VBUS_HF | 100nF | CL05B104KO5NNNC | C1525 | Samsung | 0402 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0402_1005Metric.step (KiCad's installed 3D library) |
| U2 | (none given) | AP2112K-3.3TRG1 | C51118 | DIODES |  | `components/DIODES/AP2112K-3.3TRG1/AP2112K-3.3TRG1.kicad_sym` | `components/DIODES/AP2112K-3.3TRG1/SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod` | not supplied: the footprint names `SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL.step`, which is not in `components/DIODES/AP2112K-3.3TRG1/` |
| C_3V3 | 10uF | CL10A106KP8NNNC | C19702 | Samsung | 0603 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0603_1608Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0603_1608Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0603_1608Metric.step (KiCad's installed 3D library) |
| C_3V3_HF | 100nF | CL05B104KO5NNNC | C1525 | Samsung | 0402 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0402_1005Metric.step (KiCad's installed 3D library) |
| R_EN | 10k | 0402WGF1002TCE | C25744 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| C_EN | 1uF | CL05A105KA5NQNC | C52923 | Samsung | 0402 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0402_1005Metric.step (KiCad's installed 3D library) |
| SW_RST | (none given) | B3U-1000P | C231329 | Omron |  | `components/Omron/B3U-1000P/B3U-1000P.kicad_sym` | `components/Omron/B3U-1000P/SW_SPST_B3U-1000P.kicad_mod` | ${KICAD10_3DMODEL_DIR}/Button_Switch_SMD.3dshapes/SW_SPST_B3U-1000P.step (KiCad's installed 3D library; not in components/) |
| R_BOOT | 10k | 0402WGF1002TCE | C25744 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| SW_BOOT | (none given) | B3U-1000P | C231329 | Omron |  | `components/Omron/B3U-1000P/B3U-1000P.kicad_sym` | `components/Omron/B3U-1000P/SW_SPST_B3U-1000P.kicad_mod` | ${KICAD10_3DMODEL_DIR}/Button_Switch_SMD.3dshapes/SW_SPST_B3U-1000P.step (KiCad's installed 3D library; not in components/) |
| U1 | (none given) | ESP32-C3-MINI-1-N4 | C2838502 | ESPRESSIF |  | `components/Espressif/ESP32-C3-MINI-1-N4/ESP32-C3-MINI-1-N4.kicad_sym` | `components/Espressif/ESP32-C3-MINI-1-N4/WIFIM-SMD_ESP32-C3-MINI-1.kicad_mod` | not supplied: the footprint names `WIFIM-SMD_ESP32-C3-MINI-1.step`, which is not in `components/Espressif/ESP32-C3-MINI-1-N4/` |
| C_MCU | 10uF | CL10A106KP8NNNC | C19702 | Samsung | 0603 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0603_1608Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0603_1608Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0603_1608Metric.step (KiCad's installed 3D library) |
| C_MCU_HF | 100nF | CL05B104KO5NNNC | C1525 | Samsung | 0402 | KiCad 10 library symbol Device:C (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Capacitor_SMD:C_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Capacitor_SMD.pretty/C_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Capacitor_SMD.3dshapes/C_0402_1005Metric.step (KiCad's installed 3D library) |
| R_LED | 1k | 0402WGF1001TCE | C11702 | UniOhm | 0402 | KiCad 10 library symbol Device:R (/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym) | KiCad 10 library footprint Resistor_SMD:R_0402_1005Metric (/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints/Resistor_SMD.pretty/R_0402_1005Metric.kicad_mod) | ${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0402_1005Metric.step (KiCad's installed 3D library) |
| D1 | (none given) | KT-0603R | C2286 | KENTO |  | `components/KENTO/KT-0603R/KT-0603R.kicad_sym` | `components/KENTO/KT-0603R/LED-SMD_L1.6-W0.8-R-RD.kicad_mod` | not supplied: the footprint names `LED-SMD_L1.6-W0.8-R-RD.step`, which is not in `components/KENTO/KT-0603R/` |

### Pins of each part

Pin name (the symbol's) -> pad number(s) (the footprint's) -> net. A pin the board file binds to no net is listed as open.

- **J1**: EH (1, 2, 3, 4) -> GND; GND (A1B12, B1A12) -> GND; VBUS (A4B9, B4A9) -> VBUS; CC1 (A5) -> CC1; DP1 (A6) -> USB_DP; DN1 (A7) -> USB_DN; CC2 (B5) -> CC2; DP2 (B6) -> USB_DP; DN2 (B7) -> USB_DN. Open (no net): SBU1 (A8), SBU2 (B8)
- **U3**: I/O1 (1, 6) -> USB_DP; GND (2) -> GND; I/O2 (3, 4) -> USB_DN; VBUS (5) -> VBUS
- **R_CC1**: 1 (1) -> CC1; 2 (2) -> GND
- **R_CC2**: 1 (1) -> CC2; 2 (2) -> GND
- **C_VBUS**: 1 (1) -> VBUS; 2 (2) -> GND
- **C_VBUS_HF**: 1 (1) -> VBUS; 2 (2) -> GND
- **U2**: VIN (1) -> VBUS; GND (2) -> GND; EN (3) -> VBUS; VOUT (5) -> 3V3. Open (no net): NC (4)
- **C_3V3**: 1 (1) -> 3V3; 2 (2) -> GND
- **C_3V3_HF**: 1 (1) -> 3V3; 2 (2) -> GND
- **R_EN**: 1 (1) -> 3V3; 2 (2) -> EN
- **C_EN**: 1 (1) -> EN; 2 (2) -> GND
- **SW_RST**: 1 (1) -> EN; 2 (2) -> GND
- **R_BOOT**: 1 (1) -> 3V3; 2 (2) -> BOOT
- **SW_BOOT**: 1 (1) -> BOOT; 2 (2) -> GND
- **U1**: GND (1, 2, 11, 14, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53) -> GND; 3V3 (3) -> 3V3; EN (8) -> EN; IO10 (16) -> LED; IO9 (23) -> BOOT; IO18 (26) -> USB_DN; IO19 (27) -> USB_DP. Open (no net): NC (4, 7, 9, 10, 15, 17, 24, 25, 28, 29, 32, 33, 34, 35), IO2 (5), IO3 (6), IO0 (12), IO1 (13), IO4 (18), IO5 (19), IO6 (20), IO7 (21), IO8 (22), RXD0 (30), TXD0 (31)
- **C_MCU**: 1 (1) -> 3V3; 2 (2) -> GND
- **C_MCU_HF**: 1 (1) -> 3V3; 2 (2) -> GND
- **R_LED**: 1 (1) -> LED; 2 (2) -> LED_A
- **D1**: A (1) -> LED_A; K (2) -> GND

## Nets

11 nets, 82 pin connections. `REF.PAD (pin name)`; the same list as `netlist.json` (which is pads only).

- **3V3**: C_3V3.1 (1), C_3V3_HF.1 (1), C_MCU.1 (1), C_MCU_HF.1 (1), R_BOOT.1 (1), R_EN.1 (1), U1.3 (3V3), U2.5 (VOUT)
- **BOOT**: R_BOOT.2 (2), SW_BOOT.1 (1), U1.23 (IO9)
- **CC1**: J1.A5 (CC1), R_CC1.1 (1)
- **CC2**: J1.B5 (CC2), R_CC2.1 (1)
- **EN**: C_EN.1 (1), R_EN.2 (2), SW_RST.1 (1), U1.8 (EN)
- **GND**: C_3V3.2 (2), C_3V3_HF.2 (2), C_EN.2 (2), C_MCU.2 (2), C_MCU_HF.2 (2), C_VBUS.2 (2), C_VBUS_HF.2 (2), D1.2 (K), J1.1 (EH), J1.2 (EH), J1.3 (EH), J1.4 (EH), J1.A1B12 (GND), J1.B1A12 (GND), R_CC1.2 (2), R_CC2.2 (2), SW_BOOT.2 (2), SW_RST.2 (2), U1.1 (GND), U1.11 (GND), U1.14 (GND), U1.2 (GND), U1.36 (GND), U1.37 (GND), U1.38 (GND), U1.39 (GND), U1.40 (GND), U1.41 (GND), U1.42 (GND), U1.43 (GND), U1.44 (GND), U1.45 (GND), U1.46 (GND), U1.47 (GND), U1.48 (GND), U1.49 (GND), U1.50 (GND), U1.51 (GND), U1.52 (GND), U1.53 (GND), U2.2 (GND), U3.2 (GND)
- **LED**: R_LED.1 (1), U1.16 (IO10)
- **LED_A**: D1.1 (A), R_LED.2 (2)
- **USB_DN**: J1.A7 (DN1), J1.B7 (DN2), U1.26 (IO18), U3.3 (I/O2), U3.4 (I/O2)
- **USB_DP**: J1.A6 (DP1), J1.B6 (DP2), U1.27 (IO19), U3.1 (I/O1), U3.6 (I/O1)
- **VBUS**: C_VBUS.1 (1), C_VBUS_HF.1 (1), J1.A4B9 (VBUS), J1.B4A9 (VBUS), U2.1 (VIN), U2.3 (EN), U3.5 (VBUS)

## Requirements the board file states

Each requirement in plain words, then the board file's own line. Station order in a path is the order the current
or signal flows from its source. `REF.PIN` names a pin by name or by pad number.

### Board

1. **Copper and stackup** (line 203): two copper layers on JLCPCB's 2-layer 1 oz stackup (see Fab and stackup).
   `Board(layers=2, stackup="jlcpcb_2l_1oz")`

### The USB pair

2. **USB_DP / USB_DN** (line 205): a differential pair, kind USB 2.0 high speed (`usb_hs`), 90 ohm differential
   impedance. The board file writes no tolerance, skew, uncoupled length, gap, layer, reference plane or via limit
   for it. `Pair("USB_DP", "USB_DN", kind="usb_hs", z_diff_ohm=90)`
3. **The pair's feed order** (lines 214, 215): USB_DP runs J1.A6 -> U3.1 -> U1.27, and USB_DN runs J1.A7 -> U3.3 ->
   U1.26: connector, ESD, module, in that order. Comment (lines 212, 213): "The pair's feed order: connector, ESD,
   module. Three pads on a high-speed net need the order said, else the third is a stub". The nets also hold J1.B6
   (DP2), J1.B7 (DN2), U3.6 (I/O1) and U3.4 (I/O2), which the paths do not name.
   `Path("USB_DP", "J1.A6", "U3.1", "U1.27")`, `Path("USB_DN", "J1.A7", "U3.3", "U1.26")`

### Net voltages and kinds

4. **VBUS** (line 206): a power net at 5 V. `NetReq("VBUS", kind="power", volts=5)`
5. **3V3** (line 207): a power net at 3.3 V. `NetReq("3V3", kind="power", volts=3.3)`
6. **GND** (line 208): a power net (the ground; no voltage written). `NetReq("GND", kind="power")`
7. **EN, BOOT, LED, LED_A, CC1, CC2** (line 211): digital nets (pcbc's kind word; no number written).
   `NetReq("EN", "BOOT", "LED", "LED_A", "CC1", "CC2", kind="digital")`

### Currents and the paths they take

8. **The input current** (line 209): 0.5 A on VBUS from J1.VBUS (J1 has two VBUS pads, A4B9 and B4A9) to U2.VIN.
   The board file does not say how the 0.5 A divides between J1's two VBUS pads.
   `Path("VBUS", "J1.VBUS", "U2.VIN", amps=0.5)`
9. **The 3.3 V supply current** (line 210): 0.5 A on 3V3 from U2.VOUT to U1.3V3 (U1 pad 3).
   `Path("3V3", "U2.VOUT", "U1.3V3", amps=0.5)`

### Thermal

10. **The module's exposed pad** (line 218): U1 dissipates 0.35 W through pad U1.49 (its GND exposed pad). Comment
    (line 216): "The module's exposed pad is nine `pad_prop_heatsink` blocks on GND." No temperature rise or
    junction limit is written. `Thermal("U1.49", watts=0.35)`

Count: 1 board line, 1 pair, 4 net lines (NetReq; the last names 6 nets), 4 paths (2 with a current, 2 feed
orders for the pair), 1 thermal.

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
- Any keep-out: the board file states none, including none for the ESP32-C3-MINI-1 module's antenna (the module's
  datasheet has its own antenna-clearance guidance, which the board file does not cite).
- Any plane or pour: `Board()` declares no plane on either layer.
- The pair's impedance tolerance, intra-pair skew, uncoupled length, trace gap, layers, reference plane, total
  length and via count (the board file gives the kind `usb_hs` and 90 ohm only). On this stack, with no plane
  declared, a 90 ohm pair has no stated reference.
- A temperature rise, or an ambient temperature, for the two 0.5 A paths.
- The allowed rise or junction limit for U1.49's 0.35 W, and how the heat leaves the pad (vias, copper area).
- Voltages on the USB data lines, CC1, CC2, EN, BOOT, LED and LED_A: none written.
- Creepage or a clearance from voltage beyond the fab's minimum: only the rail voltages (5 V, 3.3 V) are given.
- Any requirement on the decoupling capacitors (C_VBUS, C_VBUS_HF, C_3V3, C_3V3_HF, C_MCU, C_MCU_HF, C_EN):
  no loop, distance or order is written.
- ESD routing order beyond the feed order above; the LED's current; the buttons' orientation or access.
- Silkscreen content, fiducials, test points, and the connector's facing direction.

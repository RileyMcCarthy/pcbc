| Board | Target | pcbc | pcbc's number | Oracle | Oracle's number |
|---|---|---|---|---|---|
| buck/kicad-r1 | NetReq(SW) span | pass | 5.64665 mm | pass | 5.646649 mm |
| buck/kicad-r1 | Path(SW:U1.SW>L1.1) current | fail | 0.5 mm | violated | U1.SW>L1.1 violated |
| buck/kicad-r1 | Path(5V:L1.2>C_OUT1.1>J_OUT.1) current | pass | 1 mm | pass | L1.2>C_OUT1.1 pass; C_OUT1.1>J_OUT.1 pass |
| buck/kicad-r1 | Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN) current | pass | 1 mm | pass | J_IN.1>C_IN2.1 pass; C_IN2.1>C_IN1.1 pass; C_IN1.1>U1.VIN pass |
| buck/kicad-r1 | Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2) inductance | pass | 2.13426 nH | pass | [1.674, 2.143] nH, area 3.02 mm² |
| buck/kicad-r1 | Under(U1) under | fail | 1.814 mm | violated | tracks_mm {'SW/F.Cu': 1.8138}, routes_mm {'C_IN1.1>U1.VIN': 0.0, 'U1.GND>C_IN1.2': 0.0} |
| buck/kicad-r2 | NetReq(SW) span | pass | 4.0753 mm | pass | 4.075304 mm |
| buck/kicad-r2 | Path(SW:U1.SW>L1.1) current | fail | 0.5 mm | violated | U1.SW>L1.1 violated (cut 2) |
| buck/kicad-r2 | Path(5V:L1.2>C_OUT1.1>J_OUT.1) current | pass | 1 mm | pass | L1.2>C_OUT1.1 pass; C_OUT1.1>J_OUT.1 pass |
| buck/kicad-r2 | Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN) current | pass | 1.5 mm | pass | J_IN.1>C_IN2.1 pass; C_IN2.1>C_IN1.1 pass; C_IN1.1>U1.VIN pass |
| buck/kicad-r2 | Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2) inductance | unchecked | 3.15 mm2 | pass | [1.664, 2.055] nH, area 2.85 mm² |
| buck/kicad-r2 | Under(U1) under | pass | 0 mm | pass | routes_mm {'C_IN1.1>U1.VIN': 0.0, 'U1.GND>C_IN1.2': 0.0} |
| buck/limits-r1 | NetReq(SW) span | pass | 5.5211 mm | pass | 5.521096 mm |
| buck/limits-r1 | Path(SW:U1.SW>L1.1) current | pass | 0.8 mm | undecided | U1.SW>L1.1 undecided |
| buck/limits-r1 | Path(5V:L1.2>C_OUT1.1>J_OUT.1) current | pass | 1.2 mm | pass | L1.2>C_OUT1.1 pass; C_OUT1.1>J_OUT.1 pass |
| buck/limits-r1 | Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN) current | pass | 1 mm | pass | J_IN.1>C_IN2.1 pass; C_IN2.1>C_IN1.1 pass; C_IN1.1>U1.VIN pass |
| buck/limits-r1 | Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2) inductance | pass | 1.97877 nH | pass | [1.578, 2.115] nH, area 2.85 mm² |
| buck/limits-r1 | Under(U1) under | fail | 1.82969 mm | violated | tracks_mm {'SW/F.Cu': 1.8297}, routes_mm {'C_IN1.1>U1.VIN': 0.0, 'U1.GND>C_IN1.2': 0.0} |
| buck/limits-r2 | NetReq(SW) span | pass | 5.03314 mm | pass | 5.033140 mm |
| buck/limits-r2 | Path(SW:U1.SW>L1.1) current | pass | 0.8 mm | undecided | U1.SW>L1.1 undecided |
| buck/limits-r2 | Path(5V:L1.2>C_OUT1.1>J_OUT.1) current | pass | 1 mm | pass | L1.2>C_OUT1.1 pass; C_OUT1.1>J_OUT.1 pass |
| buck/limits-r2 | Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN) current | pass | 1 mm | pass | J_IN.1>C_IN2.1 pass; C_IN2.1>C_IN1.1 pass; C_IN1.1>U1.VIN pass |
| buck/limits-r2 | Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2) inductance | pass | 2.02416 nH | pass | [1.423, 2.158] nH, area 2.964 mm² |
| buck/limits-r2 | Under(U1) under | fail | 1.88826 mm | violated | tracks_mm {'SW/F.Cu': 1.8877}, routes_mm {'C_IN1.1>U1.VIN': 0.0, 'U1.GND>C_IN1.2': 0.0} |
| buck/pcbc-r1 | NetReq(SW) span | fail | 7.29593 mm | violated | 7.295930 mm |
| buck/pcbc-r1 | Path(SW:U1.SW>L1.1) current | pass | 0.9 mm | pass | U1.SW>L1.1 pass |
| buck/pcbc-r1 | Path(5V:L1.2>C_OUT1.1>J_OUT.1) current | pass | 1.2 mm | pass | L1.2>C_OUT1.1 pass; C_OUT1.1>J_OUT.1 pass |
| buck/pcbc-r1 | Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN) current | pass | 1 mm | pass | J_IN.1>C_IN2.1 pass; C_IN2.1>C_IN1.1 pass; C_IN1.1>U1.VIN pass |
| buck/pcbc-r1 | Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2) inductance | fail | 3.44219 nH | undecided | [2.253, 2.746] nH, area 4.017 mm² |
| buck/pcbc-r1 | Under(U1) under | fail | 2.96755 mm | violated | routes_mm {'C_IN1.1>U1.VIN': 0.0, 'U1.GND>C_IN1.2': 2.3537} |
| buck/pcbc-r2 | NetReq(SW) span | fail | 7.50241 mm | violated | 7.502406 mm |
| buck/pcbc-r2 | Path(SW:U1.SW>L1.1) current | fail | 0.781 mm | undecided | U1.SW>L1.1 undecided |
| buck/pcbc-r2 | Path(5V:L1.2>C_OUT1.1>J_OUT.1) current | fail | 0.781 mm | undecided | L1.2>C_OUT1.1 undecided; C_OUT1.1>J_OUT.1 undecided |
| buck/pcbc-r2 | Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN) current | pass | 1 mm | pass | J_IN.1>C_IN2.1 pass; C_IN2.1>C_IN1.1 pass; C_IN1.1>U1.VIN pass |
| buck/pcbc-r2 | Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2) inductance | fail | 3.55134 nH | violated | [2.681, 2.947] nH, area 3.93 mm² |
| buck/pcbc-r2 | Under(U1) under | fail | 2.92613 mm | violated | routes_mm {'C_IN1.1>U1.VIN': 0.0, 'U1.GND>C_IN1.2': 2.4441} |
| c3_usb/kicad-r1 | Pair(USB_DP/USB_DN) impedance | fail | 15.7311 mm | violated | [11.815, 15.731] mm out of the band |
| c3_usb/kicad-r1 | Path(VBUS:J1.VBUS>U2.VIN) current | pass | 0.4 mm | pass | J1.VBUS>U2.VIN pass |
| c3_usb/kicad-r1 | Path(3V3:U2.VOUT>U1.3V3) current | pass | 0.4 mm | pass | U2.VOUT>U1.3V3 pass |
| c3_usb/kicad-r1 | Under(U1) under | pass |  | pass |  |
| c3_usb/kicad-r1 | Land(J1) pad_gap | fail |  | violated | J1.A1B12/J1.A4B9 0.100179 mm; J1.B1A12/J1.B4A9 0.099976 mm |
| c3_usb/kicad-r2 | Pair(USB_DP/USB_DN) impedance | fail | 21.4747 mm | violated | [13.883, 15.268] mm out of the band |
| c3_usb/kicad-r2 | Path(VBUS:J1.VBUS>U2.VIN) current | pass | 0.6 mm | pass | J1.VBUS>U2.VIN pass |
| c3_usb/kicad-r2 | Path(3V3:U2.VOUT>U1.3V3) current | pass | 0.4 mm | pass | U2.VOUT>U1.3V3 pass |
| c3_usb/kicad-r2 | Under(U1) under | pass |  | pass |  |
| c3_usb/kicad-r2 | Land(J1) pad_gap | fail |  | violated | J1.A1B12/J1.A4B9 0.100179 mm; J1.B1A12/J1.B4A9 0.099976 mm |
| c3_usb/limits-r1 | Pair(USB_DP/USB_DN) impedance | fail | 13.2712 mm | violated | [11.991, 13.271] mm out of the band |
| c3_usb/limits-r1 | Path(VBUS:J1.VBUS>U2.VIN) current | pass | 0.4 mm | pass | J1.VBUS>U2.VIN pass |
| c3_usb/limits-r1 | Path(3V3:U2.VOUT>U1.3V3) current | pass | 0.4 mm | pass | U2.VOUT>U1.3V3 pass |
| c3_usb/limits-r1 | Under(U1) under | fail | 1.98 mm2 | violated | fills_mm2 {'GND/B.Cu': 1.98, 'GND/F.Cu': 1.98} |
| c3_usb/limits-r1 | Land(J1) pad_gap | fail |  | violated | J1.A1B12/J1.A4B9 0.100179 mm; J1.B1A12/J1.B4A9 0.099976 mm |
| c3_usb/limits-r2 | Pair(USB_DP/USB_DN) impedance | fail | 19.8211 mm | violated | [10.041, 24.897] mm out of the band |
| c3_usb/limits-r2 | Path(VBUS:J1.VBUS>U2.VIN) current | pass | 0.4 mm | pass | J1.VBUS>U2.VIN pass |
| c3_usb/limits-r2 | Path(3V3:U2.VOUT>U1.3V3) current | pass | 0.4 mm | pass | U2.VOUT>U1.3V3 pass |
| c3_usb/limits-r2 | Under(U1) under | pass |  | pass |  |
| c3_usb/limits-r2 | Land(J1) pad_gap | fail |  | violated | J1.A1B12/J1.A4B9 0.100179 mm; J1.B1A12/J1.B4A9 0.099976 mm |
| c3_usb/pcbc-r1 | Pair(USB_DP/USB_DN) impedance | fail | 16.2503 mm | violated | [16.250, 16.250] mm out of the band |
| c3_usb/pcbc-r1 | Path(VBUS:J1.VBUS>U2.VIN) current | pass | 0.4 mm | pass | J1.VBUS>U2.VIN pass (cut 1) |
| c3_usb/pcbc-r1 | Path(3V3:U2.VOUT>U1.3V3) current | pass | 0.4 mm | pass | U2.VOUT>U1.3V3 pass |
| c3_usb/pcbc-r1 | Under(U1) under | pass |  | pass |  |
| c3_usb/pcbc-r1 | Land(J1) pad_gap | fail |  | violated | J1.A1B12/J1.A4B9 0.100179 mm; J1.B1A12/J1.B4A9 0.099976 mm |
| c3_usb/pcbc-r2 | Pair(USB_DP/USB_DN) impedance | fail | 21.6436 mm | violated | [21.644, 21.644] mm out of the band |
| c3_usb/pcbc-r2 | Path(VBUS:J1.VBUS>U2.VIN) current | pass | 0.4 mm | pass | J1.VBUS>U2.VIN pass (cut 1) |
| c3_usb/pcbc-r2 | Path(3V3:U2.VOUT>U1.3V3) current | pass | 0.4 mm | pass | U2.VOUT>U1.3V3 pass (cut 1) |
| c3_usb/pcbc-r2 | Under(U1) under | fail | 1.32 mm2 | violated | fills_mm2 {'GND/B.Cu': 1.32} |
| c3_usb/pcbc-r2 | Land(J1) pad_gap | fail |  | violated | J1.A1B12/J1.A4B9 0.100179 mm; J1.B1A12/J1.B4A9 0.099976 mm |
| pair-control | Pair(USB_DP/USB_DN) impedance | pass | 0 mm | pass | [0.000, 0.000] mm out of the band |

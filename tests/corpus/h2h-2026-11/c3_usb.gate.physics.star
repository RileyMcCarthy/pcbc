# c3_usb: the gate's physics (docs/rust-architecture.md §32.A.4), recorded against the gate's circuit (given/c3_usb): J1 on KiCad's symbol and land.
load("c3_usb_reqs.star", "c3_usb")

c3_usb(gate = True)

Netlist(
    nets = {
        "3V3": ["C_3V3.1", "C_3V3_HF.1", "C_MCU.1", "C_MCU_HF.1", "R_BOOT.1", "R_EN.1", "U1.3", "U2.5"],
        "BOOT": ["R_BOOT.2", "SW_BOOT.1", "U1.23"],
        "CC1": ["J1.A5", "R_CC1.1"],
        "CC2": ["J1.B5", "R_CC2.1"],
        "EN": ["C_EN.1", "R_EN.2", "SW_RST.1", "U1.8"],
        "GND": ["C_3V3.2", "C_3V3_HF.2", "C_EN.2", "C_MCU.2", "C_MCU_HF.2", "C_VBUS.2", "C_VBUS_HF.2", "D1.2", "J1.A1", "J1.A12", "J1.B1", "J1.B12", "J1.SH", "R_CC1.2", "R_CC2.2", "SW_BOOT.2", "SW_RST.2", "U1.1", "U1.2", "U1.11", "U1.14", "U1.36", "U1.37", "U1.38", "U1.39", "U1.40", "U1.41", "U1.42", "U1.43", "U1.44", "U1.45", "U1.46", "U1.47", "U1.48", "U1.49", "U1.50", "U1.51", "U1.52", "U1.53", "U2.2", "U3.2"],
        "LED": ["R_LED.1", "U1.16"],
        "LED_A": ["D1.1", "R_LED.2"],
        "USB_DN": ["J1.A7", "J1.B7", "U1.26", "U3.3", "U3.4"],
        "USB_DP": ["J1.A6", "J1.B6", "U1.27", "U3.1", "U3.6"],
        "VBUS": ["C_VBUS.1", "C_VBUS_HF.1", "J1.A4", "J1.A9", "J1.B4", "J1.B9", "U2.1", "U2.3", "U3.5"],
    },
    parts = {
        "C_3V3": ("10uF", "CL10A106KP8NNNC", "C_0603_1608Metric"),
        "C_3V3_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_EN": ("1uF", "CL05A105KA5NQNC", "C_0402_1005Metric"),
        "C_MCU": ("10uF", "CL10A106KP8NNNC", "C_0603_1608Metric"),
        "C_MCU_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_VBUS": ("10uF", "CL10A106KO8NQNC", "C_0603_1608Metric"),
        "C_VBUS_HF": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "D1": ("KT-0603R", "KT-0603R", "LED-SMD_L1.6-W0.8-R-RD"),
        "J1": ("TYPE-C-31-M-12", "TYPE-C-31-M-12", "USB_C_Receptacle_HRO_TYPE-C-31-M-12"),
        "R_BOOT": ("10k", "0402WGF1002TCE", "R_0402_1005Metric"),
        "R_CC1": ("5.1k", "0402WGF5101TCE", "R_0402_1005Metric"),
        "R_CC2": ("5.1k", "0402WGF5101TCE", "R_0402_1005Metric"),
        "R_EN": ("10k", "0402WGF1002TCE", "R_0402_1005Metric"),
        "R_LED": ("1k", "0402WGF1001TCE", "R_0402_1005Metric"),
        "SW_BOOT": ("B3U-1000P", "B3U-1000P", "SW_SPST_B3U-1000P"),
        "SW_RST": ("B3U-1000P", "B3U-1000P", "SW_SPST_B3U-1000P"),
        "U1": ("ESP32-C3-MINI-1-N4", "ESP32-C3-MINI-1-N4", "WIFIM-SMD_ESP32-C3-MINI-1"),
        "U2": ("AP2112K-3.3TRG1", "AP2112K-3.3TRG1", "SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL"),
        "U3": ("USBLC6-2SC6", "USBLC6-2SC6", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
    },
    flags = {},
)

# buck: the gate's physics (docs/rust-architecture.md §32.A.2), recorded against the gate's circuit (given/buck): EN on TI's divider.
load("buck_reqs.star", "buck")

buck(gate = True)

Netlist(
    nets = {
        "5V": ["C_OUT1.1", "C_OUT2.1", "J_OUT.1", "L1.2", "R_FB_TOP.1"],
        "BOOT": ["C_BOOT.1", "U1.6"],
        "EN": ["R_EN.2", "R_EN_BOT.1", "U1.5"],
        "FB": ["R_FB_BOT.1", "R_FB_TOP.2", "U1.4"],
        "GND": ["C_IN1.2", "C_IN2.2", "C_OUT1.2", "C_OUT2.2", "J_IN.2", "J_OUT.2", "R_EN_BOT.2", "R_FB_BOT.2", "U1.1"],
        "SW": ["C_BOOT.2", "L1.1", "U1.2"],
        "VIN": ["C_IN1.1", "C_IN2.1", "J_IN.1", "R_EN.1", "U1.3"],
    },
    parts = {
        "C_BOOT": ("100nF", "CL05B104KO5NNNC", "C_0402_1005Metric"),
        "C_IN1": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_IN2": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_OUT1": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "C_OUT2": ("22uF", "CL21A226MAQNNNE", "C_0805_2012Metric"),
        "J_IN": ("B2B-XH-A(LF)(SN)", "B2B-XH-A(LF)(SN)", "CONN-TH_B2B-XH-A-LF-SN"),
        "J_OUT": ("B2B-XH-A(LF)(SN)", "B2B-XH-A(LF)(SN)", "CONN-TH_B2B-XH-A-LF-SN"),
        "L1": ("15uH", "FXL0630-150-M", "IND-SMD_L7.0-W6.6_FXL0630"),
        "R_EN": ("511k", "0402WGF5113TCE", "R_0402_1005Metric"),
        "R_EN_BOT": ("105k", "0402WGF1053TCE", "R_0402_1005Metric"),
        "R_FB_BOT": ("13.3k", "0402WGF1332TCE", "R_0402_1005Metric"),
        "R_FB_TOP": ("100k", "0402WGF1003TCE", "R_0402_1005Metric"),
        "U1": ("TPS54202DDCR", "TPS54202DDCR", "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL"),
    },
    flags = {},
)

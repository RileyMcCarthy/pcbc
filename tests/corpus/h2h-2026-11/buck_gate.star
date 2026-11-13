# What the gate states on buck beyond SPEC-buck (docs/rust-architecture.md §25.14.1, §25.16): the rise and the hot-loop
# budget (GATE), the voltages SPEC-buck leaves unwritten (volts), and TI's layout rule under the converter (under).
#
#   load("buck_gate.star", "GATE", "volts", "under")

GATE = dict(
    rise = (10, "owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"),
    # TI gives the TPS54202 no edge time, so no physics budget derives: the gate's owner preference (§25.20 question 11)
    # is 1.2 x the best corpus board's measured loop, buck limits-r1's 1.979 nH upper bound (pcbc verify V7 on its saved
    # fills, 2026-11-12): 2.3745 nH, rounded down to 0.01 nH so the rounding never favours a design.
    hot_loop = (2.37, "owner preference for the gate (docs/rust-architecture.md §25.20 question 11): 1.2 x buck limits-r1's 1.979 nH, the least of the h2h-2026-11 corpus (§25.8.1), rounded down"),
)

def volts():
    """The peaks of the two nets compile cannot derive (docs/rust-architecture.md §25.20 question 26): a switch node
    swings past its DC levels, and a bootstrap rides on it."""
    NetReq("SW", volts = 12, source = "a synchronous buck's switch node stands at its input while the high-side switch conducts (TI TPS54202 SLVSD26C Table 4-1: SW, the switch node), and the input is SPEC-buck item 2 (line 40): 'a power net at 12 V'")
    NetReq("BOOT", volts = 19, source = "TI TPS54202 SLVSD26C §5.1 Absolute Maximum Ratings: BOOT is rated against SW, at most 7 V above it (components/TI/TPS54202DDCR part.star), so BOOT is at most SW's 12 V plus 7 V")

def under():
    """TI's layout rule under the converter (SLVSD26C §7.4.1): switching current must not flow under the device. It
    covers the SW net and the input hot loop's route, both switched at fsw (§25.20 question 6). The body is the package
    outline in the footprint's frame (pads in two rows along x): 2.9 x 1.6 mm, the part's own body_mm=(2.9, 1.6) and its
    footprint's name (SOT-23-6_L2.9-W1.6); TI's DDC drawing at maximum dimensions is the owner's to transcribe (§28)."""
    Under(
        "U1",
        nets = ["SW"],
        routes = ["C_IN1.1>U1.VIN>U1.GND>C_IN1.2"],
        body = [(-1.45, -0.8), (1.45, -0.8), (1.45, 0.8), (-1.45, 0.8)],
        source = "TI TPS54202 SLVSD26C §7.4.1 Layout Guidelines: switching current must not flow under the device (SW and the input hot loop, docs/rust-architecture.md §25.20 question 6); body: the package outline 2.9 x 1.6 mm, components/TI/TPS54202DDCR part.star body_mm=(2.9, 1.6) and its footprint SOT-23-6_L2.9-W1.6",
    )

# SPEC-buck with what the gate states (docs/rust-architecture.md §25.14.1, §25.16).
load("buck_spec.star", "buck")

buck(
    rise = (10, "owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"),
    # TI gives the TPS54202 no edge time, so no physics budget derives: the gate's owner preference (§25.20 question 11)
    # is 1.2 x the best corpus board's measured loop, buck limits-r1's 1.979 nH upper bound (pcbc verify V7 on its saved
    # fills, 2026-11-12): 2.3745 nH, rounded down to 0.01 nH so the rounding never favours a design.
    hot_loop = (2.37, "owner preference for the gate (docs/rust-architecture.md §25.20 question 11): 1.2 x buck limits-r1's 1.979 nH, the least of the h2h-2026-11 corpus (§25.8.1), rounded down"),
)

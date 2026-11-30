# SPEC-buck with what the gate states (docs/rust-architecture.md §25.14.1, §25.16), on the SPEC's circuit with EN on
# TI's divider (§25.20 question 26): the spec every arm of the gate reads.
load("buck_spec.star", "buck")
load("buck_gate.star", "GATE", "volts", "under")

buck(en_divider = True, **GATE)
volts()
under()

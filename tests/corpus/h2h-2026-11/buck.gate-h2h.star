# What the gate states, on the circuit SPEC-buck supplied (its EN pulled to VIN through R_EN alone): the spec the corpus
# boards were drawn against, so the one §25.8.1's buck matrix measures them by. The gate's own circuit is
# buck.gate.star's.
load("buck_spec.star", "buck")
load("buck_gate.star", "GATE", "volts", "under")

buck(**GATE)
volts()
under()

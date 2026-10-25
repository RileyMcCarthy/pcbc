"""Run in scikit-rf's own interpreter (pcbc has no numpy; the tool is a separate process like every other): the
quasi-static impedance of each line asked for, printed as JSON.

    $PCBC_SKRF_PY -I skrf_driver.py CASES_JSON

CASES_JSON: [{"kind": "mline", "w": m, "h": m, "t": m or null, "ep_r": er}
             | {"kind": "cpwg", "w": m (centre strip), "s": m (gap), "h": m, "t": m or null, "ep_r": er}, ...]
Prints {"skrf": version, "results": [{"z0": ohm, "ep_reff": er_eff}, ...], "seconds": s}.

Lossless dielectric (tand 0; rho only feeds the loss terms, not read here), Qucs compatibility (real-valued), 1 MHz, and the quasi-static values `zl_eff` and
`ep_reff` (no dispersion model): the references are quasi-static closed forms.
"""

import json
import sys
import time


def main() -> int:
    cases = json.loads(sys.argv[1])
    t0 = time.perf_counter()
    import numpy
    import skrf
    from skrf.media import CPW, MLine

    f = skrf.Frequency(1, 1, 1, unit="MHz")
    out = []
    for c in cases:
        if c["kind"] == "mline":
            m = MLine(frequency=f, w=c["w"], h=c["h"], t=c["t"], ep_r=c["ep_r"], tand=0, rho=1.72e-8,
                      model="hammerstadjensen", disp="none", compatibility_mode="qucs")
        elif c["kind"] == "cpwg":
            m = CPW(frequency=f, w=c["w"], s=c["s"], h=c["h"], t=c["t"], ep_r=c["ep_r"], tand=0, rho=1.72e-8,
                    has_metal_backside=True, compatibility_mode="qucs")
        else:
            raise ValueError(f"unknown kind {c['kind']!r}")
        out.append({"z0": float(numpy.atleast_1d(m.zl_eff)[0]), "ep_reff": float(numpy.atleast_1d(m.ep_reff)[0])})
    print(json.dumps({"skrf": skrf.__version__, "results": out, "seconds": time.perf_counter() - t0}))
    return 0


if __name__ == "__main__":
    sys.exit(main())

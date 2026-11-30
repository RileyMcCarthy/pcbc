#!/usr/bin/env python3
"""The independent computation behind J1's pad gaps (tests/compile.rs, `pad_gap_j1_hro_type_c_31_m_12`): the gap
between two pads' copper in a KiCad footprint, mm. Its own S-expression reader; a `rect` pad is its four corners, a
`custom` pad its gr_poly primitives grown by half their stroke (the anchor lies inside them); the gap is the least
distance between the two outlines (every vertex against every edge, both ways) less the strokes' halves. Pads turned
in the footprint are not read (none of J1's are). It shares no code with pcbc.

    python3 -I padgap.py <footprint.kicad_mod> <pad> <pad> [<pad> <pad> ...]
"""

import math
import sys


def parse(text):
    stack, cur, i, n = [], [], 0, len(text)
    while i < n:
        c = text[i]
        if c == "(":
            stack.append(cur)
            cur = []
            i += 1
        elif c == ")":
            done, cur = cur, stack.pop()
            cur.append(done)
            i += 1
        elif c.isspace():
            i += 1
        elif c == '"':
            j = i + 1
            while text[j] != '"':
                j += 1
            cur.append(text[i + 1:j])
            i = j + 1
        else:
            j = i
            while j < n and not text[j].isspace() and text[j] not in "()":
                j += 1
            cur.append(text[i:j])
            i = j
    return cur[0]


def kids(node, name):
    return [k for k in node if isinstance(k, list) and k and k[0] == name]


def kid(node, name):
    k = kids(node, name)
    return k[0] if k else None


def outlines(pad):
    """[(points, grow)] in the footprint's frame."""
    at = kid(pad, "at")
    x0, y0 = float(at[1]), float(at[2])
    assert len(at) < 4 or float(at[3]) == 0, "turned pad"
    shape = pad[3]
    if shape == "rect":
        sz = kid(pad, "size")
        hx, hy = float(sz[1]) / 2, float(sz[2]) / 2
        return [([(x0 - hx, y0 - hy), (x0 + hx, y0 - hy), (x0 + hx, y0 + hy), (x0 - hx, y0 + hy)], 0.0)]
    assert shape == "custom", shape
    out = []
    for poly in kids(kid(pad, "primitives"), "gr_poly"):
        pts = [(x0 + float(p[1]), y0 + float(p[2])) for p in kids(kid(poly, "pts"), "xy")]
        out.append((pts, float(kid(poly, "width")[1]) / 2))
    return out


def seg_dist(p, a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    l2 = dx * dx + dy * dy
    t = 0 if l2 == 0 else max(0.0, min(1.0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2))
    return math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy)


def poly_dist(p, q):
    d = math.inf
    for x, y in ((p, q), (q, p)):
        for v in x:
            for i in range(len(y)):
                d = min(d, seg_dist(v, y[i], y[(i + 1) % len(y)]))
    return d


def main():
    fp = parse(open(sys.argv[1], encoding="utf-8").read())
    pads = {p[1]: p for p in kids(fp, "pad")}
    names = sys.argv[2:]
    for a, b in zip(names[::2], names[1::2]):
        g = min(poly_dist(pa, pb) - ga - gb for pa, ga in outlines(pads[a]) for pb, gb in outlines(pads[b]))
        print(f"{a} {b} {g:.6f}")


main()

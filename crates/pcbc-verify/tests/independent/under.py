#!/usr/bin/env python3
"""The independent computation behind KNOWN_UNDER (tests/corpus.rs, `under_h2h_buck`): the track centre line of a net
that runs under a part's body less its own pads, per net and layer, in mm. Its own S-expression reader; the body and
the pads are rectangles in the footprint's frame (the TPS54202's pads are `rect`); each segment is moved into that frame
(a quarter turn, exact), cut at every rectangle side it crosses, and each piece judged at its middle, all on exact
decimals (fractions.Fraction). It shares no code with pcbc.

    python3 -I under.py <board.kicad_pcb> <reference> <half_x> <half_y> <net>...

prints one line per (net, layer) with a length: net, layer, the length to 1e-6 mm.
"""

import sys
from fractions import Fraction as F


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
            j, out = i + 1, []
            while text[j] != '"':
                if text[j] == "\\":
                    j += 1
                out.append(text[j])
                j += 1
            cur.append("".join(out))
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
    found = kids(node, name)
    return found[0] if found else None


def turn(x, y, deg):
    """Turn (x, y) by deg on KiCad's board (y down, counter-clockwise on screen): quarter turns only, exact."""
    q = int(deg) % 360
    assert q % 90 == 0, deg
    for _ in range(q // 90):
        x, y = y, -x
    return x, y


def inside(p, body, pads):
    x, y = p
    if not (-body[0] <= x <= body[0] and -body[1] <= y <= body[1]):
        return False
    return not any(abs(x - cx) < sx / 2 and abs(y - cy) < sy / 2 for (cx, cy), (sx, sy) in pads)


def length(a, b, body, pads):
    xs = [-body[0], body[0]] + [c[0] + s * sz[0] / 2 for c, sz in pads for s in (-1, 1)]
    ys = [-body[1], body[1]] + [c[1] + s * sz[1] / 2 for c, sz in pads for s in (-1, 1)]
    dx, dy = b[0] - a[0], b[1] - a[1]
    ts = {F(0), F(1)}
    for v in xs:
        if dx != 0:
            ts.add((v - a[0]) / dx)
    for v in ys:
        if dy != 0:
            ts.add((v - a[1]) / dy)
    ts = sorted(t for t in ts if 0 <= t <= 1)
    seg = (float(dx) ** 2 + float(dy) ** 2) ** 0.5
    total = 0.0
    for t0, t1 in zip(ts, ts[1:]):
        m = (t0 + t1) / 2
        if inside((a[0] + m * dx, a[1] + m * dy), body, pads):
            total += float(t1 - t0) * seg
    return total


def main():
    path, ref, hx, hy, nets = sys.argv[1], sys.argv[2], F(sys.argv[3]), F(sys.argv[4]), sys.argv[5:]
    board = parse(open(path, encoding="utf-8").read())
    for fp in kids(board, "footprint"):
        props = {p[1]: p[2] for p in kids(fp, "property")}
        if props.get("Reference") != ref:
            continue
        at = kid(fp, "at")
        fx, fy, fr = F(at[1]), F(at[2]), (at[3] if len(at) > 3 else "0")
        pads = []
        for p in kids(fp, "pad"):
            pa = kid(p, "at")
            px, py = turn(F(pa[1]), F(pa[2]), 0)
            pr = int(F(pa[3])) - int(F(fr)) if len(pa) > 3 else 0
            sz = kid(p, "size")
            sx, sy = F(sz[1]), F(sz[2])
            if pr % 180:
                sx, sy = sy, sx
            pads.append(((px, py), (sx, sy)))
        local = lambda q: turn(q[0] - fx, q[1] - fy, -int(F(fr)))
        out = {}
        for s in kids(board, "segment"):
            net, layer = kid(s, "net")[1], kid(s, "layer")[1]
            if net not in nets:
                continue
            a = local((F(kid(s, "start")[1]), F(kid(s, "start")[2])))
            b = local((F(kid(s, "end")[1]), F(kid(s, "end")[2])))
            out[(net, layer)] = out.get((net, layer), 0.0) + length(a, b, (hx, hy), pads)
        for (net, layer), v in sorted(out.items()):
            if v > 0:
                print(f"{net} {layer} {v:.6f}")


main()

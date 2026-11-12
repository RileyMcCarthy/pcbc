#!/usr/bin/env python3
"""The independent computation behind KNOWN_FILLS (tests/arbiter.rs) and KNOWN_REFILL (tests/slow.rs): the area of
every zone's filled_polygon in a KiCad board, per (net, layer), in mm^2. Its own S-expression reader and the shoelace on
exact decimals (fractions.Fraction); it shares no code with pcbc.

    python3 -I fills.py <board.kicad_pcb | refilled.fills>...

prints one line per (net, layer): file, net, layer, area to 0.0001 mm^2, and the island count.
"""

import sys
from fractions import Fraction


def parse(text):
    """The text as nested lists of atoms (strings), KiCad's quoting and escapes read."""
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
            while j < n and not text[j].isspace() and text[j] not in '()"':
                j += 1
            cur.append(text[i:j])
            i = j
    return cur[0]


def child(node, head):
    return next((c for c in node[1:] if isinstance(c, list) and c and c[0] == head), None)


def children(node, head):
    return [c for c in node[1:] if isinstance(c, list) and c and c[0] == head]


def area(pts):
    s = Fraction(0)
    for k in range(len(pts)):
        (x0, y0), (x1, y1) = pts[k], pts[(k + 1) % len(pts)]
        s += x0 * y1 - x1 * y0
    return abs(s) / 2


def fills(board):
    """(net, layer) -> (area mm^2 as a Fraction, islands)."""
    nets = {c[1]: c[2] for c in children(board, "net") if len(c) > 2}
    out = {}
    for z in children(board, "zone"):
        net = child(z, "net_name")
        if net is not None:
            name = net[1]
        else:
            n = child(z, "net")
            name = nets.get(n[1], n[1]) if n is not None else ""
        for f in children(z, "filled_polygon"):
            layer = child(f, "layer")[1]
            pts = [(Fraction(p[1]), Fraction(p[2])) for p in child(f, "pts")[1:] if p[0] == "xy"]
            a, k = out.get((name, layer), (Fraction(0), 0))
            out[(name, layer)] = (a + area(pts), k + 1)
    return out


if __name__ == "__main__":
    for path in sys.argv[1:]:
        with open(path, encoding="utf-8") as f:
            board = parse(f.read())
        for (net, layer), (a, k) in sorted(fills(board).items()):
            print(f"{path}\t{net}\t{layer}\t{float(a):.4f}\t{k}")

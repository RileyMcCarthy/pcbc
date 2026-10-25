"""A via budget, one definition for the router, `pcbc tool` and the build (docs/ai-tools.md §9.2).

A budget is a number of vias and the copper it bounds:

- **a Path's own** (`Path(vias_max=)`, `docs/physics-subjects.md` N12: "how many vias this copper may pass"): every
  via that Path's links carry, whoever laid it. Generated copper carries the link of its role (`Piece.link`, the
  `pcbc:route:<link>` group); copper the generator did not lay (a `layout.core.py` line) carries the links it lies
  on between their stations (`route_verify.link_carriers`, on the scene and on the emitted board alike);
- **the net's** (a `Pair`'s `vias_max=` or its kind's preset, which a Path that writes none inherits): every other
  via of the net, router, pattern, tool and core alike. It is what KiCad's per-net `via_count` rule counts
  (`dru.py`), so the build, the tool and KiCad count one number.

Trial 1 (node `USB_DN`, budget 2 from the `usb_hs` preset): `pcbc tool route` counted the session's vias of the net
(`_vias_used`), the batch counted the vias it laid in one run, neither counted the committed core copper, and the
build shipped 4 vias with only KiCad's warning. Each search now spends `left(...)` and the build gates
`over_budget(...)`.
"""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class Budget:
    net: str
    max: int
    keys: frozenset[str] | None  # the links of the Path that wrote it; None: the net's budget
    source: str  # "Path line 9", or the net's ("Pair line 62", "preset usb_hs")

    def what(self) -> str:
        return f"{self.net}'s {'Path' if self.keys is not None else 'net'} budget of {self.max} via{'s' if self.max != 1 else ''} ({self.source})"


def _net_source(cs, c) -> str:
    kind = getattr(c, "kind", None)
    if c.pair is not None and getattr(c.pair, "line", 0):
        # the Pair's vias_max= when it wrote one, else its kind's preset: both are the Pair's number
        return f"Pair line {c.pair.line}" + (f", kind {kind}" if kind and kind != "pair" else "")
    return f"preset {kind}" if kind else "the net"


def budgets(cs, net: str) -> list[Budget]:
    """Every budget on `net`: each Path that wrote `vias_max=` (and allows vias), then the net's."""
    c = cs.by_net(net) if cs is not None else None
    if c is None:
        return []
    out = []
    for p in c.paths or ():
        if p.vias_max is not None and all(lk.via.allowed for lk in p.links):
            out.append(Budget(net, int(p.vias_max), frozenset(lk.key for lk in p.links), f"Path line {p.line}"))
    if c.via.allowed and c.via.count_max is not None:
        out.append(Budget(net, int(c.via.count_max), None, _net_source(cs, c)))
    return out


def budget_of(cs, net: str, lk) -> Budget | None:
    """The budget a link's search spends: its Path's own, else the net's (an off-path link: the net's)."""
    bs = budgets(cs, net)
    if lk is not None:
        own = next((b for b in bs if b.keys is not None and lk.key in b.keys), None)
        if own is not None:
            return own
    return next((b for b in bs if b.keys is None), None)


def _counts(b: Budget, vias: dict, path_keys: frozenset[str]) -> list:
    """The vias (`{at: set of link keys it carries}`) that count against `b`."""
    if b.keys is not None:
        return sorted(at for at, keys in vias.items() if keys & b.keys)
    return sorted(at for at, keys in vias.items() if not (keys & path_keys))


def _path_keys(bs) -> frozenset[str]:
    return frozenset(k for b in bs if b.keys is not None for k in b.keys)


# --- on the router's scene ----------------------------------------------------------------------------


def scene_vias(scene, cs, net: str) -> dict:
    """`{at: link keys}` for every via of `net` in a router scene. A via laid by pcbc carries its `Item.link`; a
    core via (reason `core`, no link) carries the links it lies on (`route_verify.link_carriers` over the net's
    tracks, vias and pads in the scene), computed only when the net has a Path budget for it to matter to."""
    vias = {}
    core = []
    for it in scene.items:
        if it.kind != "via" or it.net != net or it.copper is None:
            continue
        at = (round(it.at()[0], 4), round(it.at()[1], 4))
        vias.setdefault(at, set())
        if it.link and not it.link.startswith("@"):
            vias[at].add(it.link)
        if it.reason == "core":
            core.append(at)
    c = cs.by_net(net) if cs is not None else None
    if core and c is not None and any(b.keys is not None for b in budgets(cs, net)):
        from .route_verify import link_carriers

        pieces = [it for it in scene.items if it.net == net and it.kind in ("track", "via") and it.copper is not None]
        verts = [(frozenset(it.layers), [it.copper], it) for it in pieces]
        pad_at = {}
        for it in scene.items:
            if it.kind == "pad" and it.net == net and it.copper is not None:
                pad_at[it.owner.split("@")[0]] = len(verts)
                verts.append((frozenset(it.layers), [it.copper], it))
        carries = link_carriers(verts, len(pieces), pad_at, c.paths)
        for k, it in enumerate(pieces):
            if it.kind == "via" and it.reason == "core":
                at = (round(it.at()[0], 4), round(it.at()[1], 4))
                vias[at].update(carries.get(k, ()))
    return vias


def spent(scene, cs, net: str, b: Budget | None) -> list:
    """The vias already on the scene that count against `b` (their centres)."""
    if b is None:
        return []
    return _counts(b, scene_vias(scene, cs, net), _path_keys(budgets(cs, net)))


def left(scene, cs, net: str, lk, cap: int | None) -> tuple[int | None, Budget | None, list]:
    """(the vias a link's search may still lay, the budget, the vias already spent). `cap` is the link's own
    `via_count_max` (an option may have narrowed it): the search gets the smaller of it and what the budget has
    left."""
    b = budget_of(cs, net, lk)
    if b is None:
        return cap, None, []
    used = spent(scene, cs, net, b)
    room = max(0, b.max - len(used))
    return (room if cap is None else min(cap, room)), b, used


# --- on the emitted board -----------------------------------------------------------------------------


def board_vias(text: str, cs, net: str, roles) -> dict:
    """`{at: link keys}` for every via of `net` on an emitted board: every via the board has (KiCad's count), each
    with the links `gate_roles` gives it (pcbc's by role group, a core line's by where it lies)."""
    from .route_verify import board_vias as _all

    out = {}
    for v in _all(text):
        if v.get("net") == net:
            out.setdefault((round(v["at"][0], 4), round(v["at"][1], 4)), set())
    for i in roles.items:
        if i["key"][0] == "via" and str(i["net"]) == net:
            at = (round(i["key"][1][0], 4), round(i["key"][1][1], 4))
            out.setdefault(at, set())
            owner = str(i.get("owner", ""))
            if cs.link_by_key(owner) is not None:
                out[at].add(owner)
    return out


def over_budget(text: str, cs) -> list[dict]:
    """Every budget the emitted board's vias exceed: `{net, budget, count, at}`."""
    if cs is None:
        return []
    from .route_verify import gate_roles

    roles = None
    out = []
    for c in cs.constraints:
        bs = budgets(cs, c.net)
        if not bs:
            continue
        if roles is None:
            roles = gate_roles(text, cs)
        vias = board_vias(text, cs, c.net, roles)
        pk = _path_keys(bs)
        for b in bs:
            got = _counts(b, vias, pk)
            if len(got) > b.max:
                out.append({"net": c.net, "budget": b.what(), "max": b.max, "count": len(got), "at": got})
    return out


def over_budget_lines(rows) -> list[str]:
    return [
        f"{r['net']}: {r['count']} vias count against {r['budget']}, at " + ", ".join(f"({x:g},{y:g})" for x, y in r["at"])
        for r in rows
    ]

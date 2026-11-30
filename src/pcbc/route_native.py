"""The native route stage: patterns and the cost-field router over one live `Scene`, writing `Piece`s.

Nothing here reads or writes a board file or a board text. The scene is built from the Python model
(`place_native.Placement.feet`: each part's `.kicad_mod` posed by its `Pose`; `route_scene.build_scene`)
plus the core copper; every piece of copper a
pattern or the router writes joins the same scene before the next one runs, so every later judge sees
it (`docs/direction.md` §5: no router is left contesting space another step took; there is one router).

The order (`docs/native-plan.md` §3.4, as measured in step 5 — see `ORDER`):

1. `hop` (pre), `fanout`: least freedom first, on an empty board.
2. `Pour` objects for `route_scene.plane_targets` (fields only: a pour is not an obstacle).
3. `tap` (post): every SMD pad of a plane net welded to its plane.
4. the router: every net still open, in `net_order`, links in MST order over the net's components
   (a declared `Path()` is linked station to station first).
5. `stitch` (final): copper whose absence disconnects nothing; nothing routes after it.
6. `route_relax.relax_pieces` (`relax=`): the string-pull over `RELAXABLE` pieces.

A net the router cannot finish keeps the links that did route (2026-10-16; until then every piece of an
unfinished net was dropped, reading `docs/direction.md` §5's "the nets it cannot route are absent from
`layout.gen.py`" per net): one failed link no longer takes its whole net with it, so KiCad counts only the
links really open and its DRC judges every piece the router did lay (the waist board: V3V3, V5 and VCM were
108 of its 139 unconnected items, and their 523 dropped pieces were never checked). The build still fails
and ships no fab package. Each open link is reported as an error naming its two ends, the layers it was
searched on, and what the failed search hit most (each blocker named by the `board.py`/`layout.core.py`
line that put it there), with a problem file beside it (`routed/unrouted/<net>-<k>.json`).

Locked core copper is a routing terminal wherever it is free: each end of a core track or arc that
touches no other copper of its net, and each layer of a core via that nothing of its net joins while the
via is joined on fewer than two, is where a link starts or ends (`EndTerminal`), and the pads that lock
already reaches are not (the lock says which way the copper goes; `docs/direction.md` §7). Every such
end is accounted for at the end of the stage (`core_end_states`): joined, a spur with nothing left to
join, a search that found no path, or the link dropped with its unfinished net. Nothing here
catches an exception it did not raise: a bug is a bug (`layout_job` turns it into an internal-error
refusal at the build boundary).
"""

from __future__ import annotations

import json
import math
import re
import time
from dataclasses import dataclass, field, replace
from fnmatch import fnmatch
from pathlib import Path

from .route_cost import BUDGET, NetCost, Router, lattice_step, link_nc, net_cost, path_mm, run_cost, short_legs
from .route_emit import Piece, census as _census, seg_piece, via_piece
from .route_geom import qp
from .via_budget import left as via_left


# --- net classes ---------------------------------------------------------------------------------


def constrained_nets(job, design) -> frozenset[str]:
    """Nets a `NetReq` keeps to one layer or forbids vias on, differential-pair nets, and the sensitive
    nets a preset marks `autoroute=False` (switch_node, analog): the nets whose copper is structural (the
    relaxer never pulls one half of a pair or a no-via net on its own) and that route first.
    One function: the net order and `route_relax` both read it, so the two cannot drift.

    The `autoroute is False` clause is decision 2's (2026-10-01): a switch node may now change layer, so it
    stopped being "one layer, no vias"; it is still the sensitive net it was, routed first and never pulled."""
    cs = job.constraints
    if cs is None:
        return frozenset()
    return frozenset(c.net for c in cs.constraints if c.net in design.nets and c.structural())


ORDER = "constrained"
"""How the router orders nets. `width` is `(-width_mm, net)`, the cost-field spike's order: measured
2026-09-25 on buck it is the order that routed 21/21 in the spike, where every order that routed the
constrained `SW` first scored 13/21 in the visibility spike's sweep (docs/native-plan.md, critique #4).
`Board(net_order=)` is refused at load (it was the old router's flag)."""


def net_order(scene, nets, cs, *, how: str = ORDER, constrained: frozenset[str] = frozenset()) -> list[str]:
    """`width`: (-width_mm, net). `constrained`: the constrained nets (one layer / no vias / pairs)
    first, each group by (-width_mm, net) — the old plan's stage order, kept for measurement."""

    def width(n: str) -> float:
        # The widest copper the net carries on any layer, its links' included (§4.2).
        return cs.widest(n) if hasattr(cs, "widest") and cs.by_net(n) is not None else net_cost(cs, n).width_mm

    if how == "constrained":
        return sorted(nets, key=lambda n: (n not in constrained, -width(n), n))
    return sorted(nets, key=lambda n: (-width(n), n))


def route_layers(scene, nc: NetCost) -> tuple[str, ...]:
    """The layers a net may run on: its constraint's, less every **other** net's plane layer on a board
    with inner planes (a signal never cuts a plane it does not belong to). On two layers the pour shares
    its layer with signals and nothing is taken away; the plane's split is judged after routing."""
    lays = [L for L in nc.layers if L in scene.layers]
    if len(scene.layers) > 2:
        others = {layer for net, layer in scene.plane_of.items() if net != nc.net}
        planes = {z.layer for z in scene.zone_rules}
        lays = [L for L in lays if L not in others and not (L in planes and scene.plane_of.get(nc.net) != L)]
    return tuple(lays)


# --- the result ------------------------------------------------------------------------------------


@dataclass
class Failed:
    net: str
    a: str  # "J1.A7"
    b: str
    at_a: tuple[float, float]
    at_b: tuple[float, float]
    layers: tuple[str, ...]
    blockers: list[tuple[int, int]]  # (item id, hits), most hit first
    why: str = ""
    refs: tuple[str, ...] = ()  # the footprints of the two ends
    ends: tuple[str, str] = ("pad", "pad")  # what each end is: "pad", "via" (a `ViaTerminal`) or "end" (an `EndTerminal`)
    pads: tuple[tuple[str, ...], tuple[str, ...]] = ((), ())  # the pads each end's copper already reached
    nc: NetCost | None = None  # the cost the link was searched at: the link's (a path's), or the net's
    link: object = None  # the `constraints.Link` when the failed link is a path's
    no_exit: bool = False  # a pad of the link has no exit at all (`_exit_facts`): no search left it, so no via group was tried
    corridor: str = ""  # "The cells between the two ends are held by ...": what holds the lattice between the ends (`_corridor_blockers`)
    term_layers: tuple = ()  # (layers of end a, layers of end b) the search was handed, for `lift_blockers`
    vias_left: int | None = None  # the vias the link had left (None: the net sets no via count)
    lift: "Lift | None" = None  # what `lift_blockers` measured on the board as written: which copper, lifted alone, opens a route
    searched: bool = True  # False: the router is off (`build_switches`) and no search was run; the link is open, not failed


@dataclass(frozen=True)
class Opened:
    """One unit of copper whose lifting opens a route for a failed link (`lift_blockers`): the unit, the items of it
    the opened route comes within clearance of (each by the line that put it there), and the route."""

    unit: str
    names: tuple[str, ...]
    length_mm: float
    layers: tuple[str, ...]
    vias: int
    step: float = 0.0  # the lattice the route was found on (`MEASURE_STEP_MM` or the router's)
    kind: str = "unit"  # "object": one item lifted alone (its line is `unit`); "unit": a net's copper, a part's pads, ...


@dataclass(frozen=True)
class Lift:
    """`lift_blockers`' measurement for one failed link: every unit lifted (most lattice cells held between the two
    ends first), the ones that open a route, and whether the board as written already has one (then the failure was
    the copper laid when it was searched, and nothing here is measured)."""

    lifted: tuple[str, ...]
    opened: tuple[Opened, ...]
    open_as_written: bool = False
    steps: tuple[float, ...] = ()  # the lattices every search was run on, the router's first
    budget: int = 0  # the cells each search may expand
    spent: tuple[str, ...] = ()  # the units whose search ran out of budget (then no finer lattice is searched): for those, "no route" is unproven
    written_step: float = 0.0  # with `open_as_written`, the lattice the route was found on
    written: "Opened | None" = None  # with `open_as_written`, that route
    units: tuple[str, ...] = ()  # the units lifted whole, when no object opened the link alone
    joined: tuple[float, ...] = ()  # the lattices on which the board as written already joins the two ends (`_flood`)


@dataclass
class RouteOut:
    pieces: list[Piece] = field(default_factory=list)
    pours: list = field(default_factory=list)
    failed: list[Failed] = field(default_factory=list)
    unrouted: list[str] = field(default_factory=list)
    links: dict = field(default_factory=dict)  # net -> [done, total]
    pattern_moves: list[str] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)
    refusals: list[dict] = field(default_factory=list)
    refused: dict = field(default_factory=dict)
    pattern_links: dict = field(default_factory=dict)
    fanout: list = field(default_factory=list)
    stats: dict = field(default_factory=dict)
    scene: object = None
    order: list[str] = field(default_factory=list)
    omitted: list[dict] = field(default_factory=list)  # what each `Omit()` kept out: {line, pattern, owner, net, pieces}
    final: object = None  # `final_scene` plus the core rule areas that wall the router: what `lift_blockers` measures on


# --- pours ------------------------------------------------------------------------------------------


def plane_pours(design, job, name: str) -> list:
    """One `Pour` per `route_scene.plane_targets` entry. Each field is a deliberate rule, recorded:

    - outline: the board rectangle inset by `stackup.edge_clearance` (the old router took the same
      number from the plan's `--board-edge-clearance`);
    - clearance: the **Default** class clearance, as the plane step always poured (a class clearance
      that is larger is enforced by KiCad's DRC against the pour anyway);
    - `connect="solid"`, `min_thickness=stack.pour_min_mm` (0.1 on 1 oz, the 2 oz track_min on 2 oz), thermal gap and spoke 0.2: the fields every shipped
      board's plane carried before the native generator (recorded in tests/fixtures/native/), kept so the plane gates,
      the island and area numbers keep the meaning they were measured with;
    - `filled=True`: KiCad fills it at emit (`kicad_drc(refill=True)` runs before every gate).
    """
    from .model import Copper
    from .place_native import geometry_uuids
    from .route_scene import plane_targets
    from .stackup import get_stackup

    stack = get_stackup(job.stackup)
    x0, y0, x1, y1 = job.outline
    e = stack.edge_clearance
    default = next((c for c in job.classes if c.name == "Default"), None)
    clear = default.clearance_mm if default is not None else stack.clearance_min
    out = []
    for net, layer in plane_targets(job):
        pts = ((round(x0 + e, 6), round(y0 + e, 6)), (round(x1 - e, 6), round(y0 + e, 6)), (round(x1 - e, 6), round(y1 - e, 6)), (round(x0 + e, 6), round(y1 - e, 6)))
        out.append(
            Copper(
                "pour", "", net, layer=layer, points=pts, connect="solid", clearance=clear, min_thickness=stack.pour_min_mm, filled=True,
                thermal_gap=0.2, thermal_bridge_width=0.2, island_removal_mode=0, source="gen",
            )
        )
    return geometry_uuids(out, name)


def zone_rules_of(pours) -> tuple:
    from .layout_emit import ZONE_DEFAULTS
    from .route_scene import ZoneRule

    out = []
    for c in pours:
        if c.kind != "pour" or c.keepout is not None or not c.net:
            continue
        lays = (c.layer,) if c.layer else tuple(c.layers or ())
        if len(lays) != 1:
            continue
        from .layout_prims import flat_points

        out.append(
            ZoneRule(
                net=c.net, layer=lays[0], pad_clearance=float(c.clearance or 0.0), min_thickness=float(c.min_thickness or 0.0), connect=c.connect or "thermal",
                points=flat_points(c.points), thermal_gap=float(c.thermal_gap if c.thermal_gap is not None else ZONE_DEFAULTS["thermal_gap"]),
                spoke_width=float(c.thermal_bridge_width if c.thermal_bridge_width is not None else ZONE_DEFAULTS["thermal_bridge_width"]),
            )
        )
    return tuple(out)


# --- the stage -------------------------------------------------------------------------------------


def _pattern_stage(ctx_args, stage, scene, owned, out: RouteOut):
    from .patterns import pattern_copper

    design, job, cs, name = ctx_args
    plan = pattern_copper(design, job, cs, name, stage=stage, scene=scene, owned=owned)
    out.pattern_moves += list(plan.moves)
    out.notes += list(plan.notes)
    out.refusals += [r.to_dict() for r in plan.refusals()]
    for pattern, n in plan.counts().items():
        out.refused[pattern] = out.refused.get(pattern, 0) + n
    for r, v in plan.links.items():
        out.pattern_links.setdefault(r, {}).update(v)
    out.omitted += list(plan.omitted)
    return plan


ROUTER_ENV = "PCBC_ROUTER"
PATTERNS_ENV = "PCBC_PATTERNS"
SWITCH_ON = ("1", "on", "true", "yes")
SWITCH_OFF = ("0", "off", "false", "no")


def build_switches() -> dict[str, bool]:
    """The route stage's two switches for the router trial (`docs/audit-engines.md` §3, audit D12): `router` (False: no
    searched copper, every open link a stated fact, `unsearched_links`) and `patterns` (False: no pattern copper and no
    fanout, `route_stage(patterns=False)`). Read from the environment (`PCBC_ROUTER`, `PCBC_PATTERNS`, which
    `pcbc build --router/--patterns` and `pcbc tool open --router/--patterns` set), so the route stage's trace records
    them in its stamp (`trace`: every `PCBC_*` variable the stage reads) and a build made with another setting is stale.
    Unset is on. A value that is neither on nor off is refused, naming the variable: a switch read as a silent no-op is
    the worst kind (`fab._ON`)."""
    import os

    out = {}
    for key, env in (("router", ROUTER_ENV), ("patterns", PATTERNS_ENV)):
        raw = os.environ.get(env)
        word = (raw or "").strip().lower()
        if raw is None or word in SWITCH_ON:
            out[key] = True
        elif word in SWITCH_OFF:
            out[key] = False
        else:
            raise ValueError(f"{env}={raw!r}: a build switch is on ({', '.join(SWITCH_ON)}) or off ({', '.join(SWITCH_OFF)})")
    return out


def switches_doc(sw: dict[str, bool]) -> dict[str, str]:
    return {k: ("on" if v else "off") for k, v in sorted(sw.items())}


ROUTER_OFF_WHY = (
    "the router is off (`--router off`, PCBC_ROUTER=off): the route stage lays no searched copper, so only "
    "layout.core.py's lines (`pcbc tool draw`) and the pattern copper join a link"
)


def station_paths_of(cs, net: str, terms) -> dict[int, set[int]]:
    """{terminal index: the indices of the net's paths that hold it at a station}, for the off-path bridging rule
    (`docs/net-path-physics.md` §4.2): an off-path link may not join two components that hold stations of one Path."""
    idx_of = {t.owner: k for k, t in enumerate(terms)}
    out: dict[int, set[int]] = {}
    c = cs.by_net(net) if cs is not None and hasattr(cs, "by_net") else None
    for n_path, ps in enumerate((c.paths if c is not None else ()) or ()):
        for stn in ps.stations:
            for pid in stn:
                if pid in idx_of:
                    out.setdefault(idx_of[pid], set()).add(n_path)
    return out


def bridges(station_paths: dict, find, i: int, j: int) -> bool:
    """Would an off-path link between terminals `i` and `j` join two components that hold stations of one path?"""
    if not station_paths:
        return False
    ri, rj = find(i), find(j)
    a = set().union(*(s for k, s in station_paths.items() if find(k) == ri))
    b = set().union(*(s for k, s in station_paths.items() if find(k) == rj))
    return bool(a & b)


def open_link_order(n_terms: int, links, find, station_paths, skip=None) -> list[tuple[int, int, object]]:
    """The links the batch would lay on a net now, in its order (`net_links`' list): every declared path link first,
    then Kruskal, passing over a pair already joined (by copper, or by an earlier link of this list), an off-path link
    that would bridge two stations of one path (`bridges`), and a pair `skip(i, j)` names. `pcbc tool state` lists
    these, and a build with the router off states each as open (`unsearched_links`)."""
    f2, u2 = _uf(n_terms)
    for i in range(n_terms):
        r = find(i)
        if r != i:
            u2(i, r)
    out = []
    for i, j, lk in links:
        if f2(i) == f2(j) or (skip is not None and skip(i, j)):
            continue
        if lk is None and bridges(station_paths, f2, i, j):
            continue
        out.append((i, j, lk))
        u2(i, j)
    return out


def unsearched_links(design, job, scene, *, out: "RouteOut", core_tracks=()) -> list[Piece]:
    """The router's place when it is off (`build_switches`): no search, no copper. Every link still open on the scene
    (`open_link_order`, as `pcbc tool state` lists them: the declared path links, then Kruskal) becomes a `Failed`
    record with `searched=False` and `ROUTER_OFF_WHY`, so each is a stated fact with its two ends, its path line and its
    physics (`move_lines`) and its net is unrouted. A component no pad reaches (a lock that joins no pad) is the lock's
    finding, as in `route_nets`. Pads the order leaves apart (a multi-pad station's lead pads, which Kruskal never takes)
    are stated too, nearest pair first, so no open pad of a net goes unsaid. Every free end of a core line that nothing
    joins is recorded as not joined for that reason (`core_end_states`). Returns no pieces."""
    from .route_scene import net_open

    cs = job.constraints
    nets = sorted({it.net for it in scene.items if it.kind == "pad" and it.net})
    todo = [n for n in nets if len({(it.owner, it.block) for it in scene.pads_of(n)}) >= 2 and (net_open(scene, n) or free_core_ends(scene, n, core_tracks))]
    out.order = list(todo)
    ends = out.stats.setdefault("core_ends", {})
    for net in todo:
        nc = net_cost(cs, net)
        layers = route_layers(scene, nc)
        fielded = bool(hasattr(cs, "fielded") and cs.fielded(net))
        terms, links, (find, _union) = net_links(design, scene, net, core_tracks, cs)
        padded = {find(k) for k, t in enumerate(terms) if _is_pad(t)}
        chosen = open_link_order(len(terms), links, find, station_paths_of(cs, net, terms) if fielded else {}, skip=lambda i, j: find(i) not in padded or find(j) not in padded)
        f2, u2 = _uf(len(terms))
        for k in range(len(terms)):
            if find(k) != k:
                u2(k, find(k))
        for i, j, _lk in chosen:
            u2(i, j)
        pad_ix = [k for k, t in enumerate(terms) if _is_pad(t)]
        rest = sorted((round(math.dist(terms[i].item.at(), terms[j].item.at()), 6), terms[i].owner, terms[j].owner, i, j) for x, i in enumerate(pad_ix) for j in pad_ix[x + 1:] if f2(i) != f2(j))
        for _d, _a, _b, i, j in rest:
            if f2(i) != f2(j):
                lk = cs.link(net, terms[i].owner, terms[j].owner) if hasattr(cs, "link") else None
                chosen.append((i, j, lk))
                u2(i, j)
        for i, j, lk in chosen:
            ta, tb = terms[i], terms[j]
            lnc, llayers = link_physics(scene, cs, net, nc, layers, lk, fielded)
            pads = tuple(tuple(sorted(t.owner for k, t in enumerate(terms) if _is_pad(t) and find(k) == find(x))) for x in (i, j))
            out.failed.append(Failed(net, ta.owner, tb.owner, ta.item.at(), tb.item.at(), llayers, [], ROUTER_OFF_WHY,
                                     tuple(x for x in (ta.ref, tb.ref) if x), (_kind(ta), _kind(tb)), pads, nc=lnc, link=lk, searched=False))
        out.links[net] = [0, len(chosen)]
        for t in terms:
            if isinstance(t, EndTerminal):
                ends[end_key(t)] = {"route": "linked"} if end_joined(scene, t) else {"route": "failed", "why": f"{net}: {t.owner} is not joined: {ROUTER_OFF_WHY}"}
    return []


PROMOTE_ROUNDS = 3
"""How many times `route_stage` routes the board again with the nets left open laid first (`first`). Round 4,
2026-10-19, measured on the grid placement (verify/r4-router/oexp-*.txt): c3_usb, its declared copy and node leave
`CC2`, `VBUS` or a USB pair member open at the connector in the net order, and route every link with `USB_DP`, `CC2`
and `VBUS` laid first in that order."""


def _open_count(out: "RouteOut") -> tuple[int, int]:
    """(open links, nets left open): what a promotion round is judged by, fewest first."""
    return (len(out.failed), len(out.unrouted))


def promotion_order(nets, constrained: frozenset[str], reach: dict[str, float]) -> tuple[str, ...]:
    """The nets a round lays first, in order: a structural net (a pair member: `constrained_nets`) before the rest, as in
    the net order, and within each the net whose open link is shortest first (`reach`, its two ends' straight distance:
    a short link has the fewest ways round what is laid before it); ties by name."""
    return tuple(sorted(nets, key=lambda n: (n not in constrained, round(reach.get(n, math.inf), 6), n)))


def route_stage(design, job, placement, *, name: str, core_cu=(), relax: bool = True, patterns: bool = True, pours: bool = True, problems: Path | None = None, order: str = ORDER, router: bool = True, lift: bool = True) -> RouteOut:
    """See the module doc. `placement` is `place_native.place`'s; `core_cu` the stamped core copper
    (it enters the scene as locked items). The four switches exist for measurement (step 5).

    A board that leaves links open is routed again from the start with every net left open in any round so far laid
    first, before the pairs and every other net (`route_nets`' `first`, ordered by `promotion_order`), up to
    `PROMOTE_ROUNDS` times or until a round adds no net: the router's order is its own choice, and a net that loses its
    room to copper laid before it is the order's fault, not the board's. The round with the fewest open links is kept,
    the earliest of equals (the plain order first), and every round is recorded (`stats["promotions"]`) with what it
    left open.

    `router=False` (`build_switches`, the router trial's arm B): no search runs; every open link is a stated fact
    (`unsearched_links`) and there is no order to promote.

    `lift=False` leaves out `lift_blockers` (what is in the way of each open link: the open link's move text, never a
    gate fact): `pcbc tool commit`'s attribution builds, which read only the build's verdict (`tool.attribute`)."""
    from . import progress

    best = _route_stage_once(design, job, placement, name=name, core_cu=core_cu, relax=relax, patterns=patterns, pours=pours, order=order, router=router)
    best.stats["switches"] = {"router": "on" if router else "off", "patterns": "on" if patterns else "off"}
    rounds = [{"first": [], "open": _open_count(best)[0], "unrouted": list(best.unrouted)}]
    constrained = constrained_nets(job, design)
    reach: dict[str, float] = {}
    out, first = best, ()
    for _k in range(PROMOTE_ROUNDS):
        if not out.failed or not router:
            break
        cur: dict[str, float] = {}
        for f in out.failed:
            cur[f.net] = min(math.dist(f.at_a, f.at_b), cur.get(f.net, math.inf))
        reach.update(cur)  # a net's open link as the latest round that left it open measured it
        nxt = promotion_order(set(first) | {f.net for f in out.failed}, constrained, reach)
        if set(nxt) == set(first):
            break
        progress.note(f"route: again with {', '.join(nxt)} first")
        out = _route_stage_once(design, job, placement, name=name, core_cu=core_cu, relax=relax, patterns=patterns, pours=pours, order=order, first=nxt, router=router)
        rounds.append({"first": list(nxt), "open": _open_count(out)[0], "unrouted": list(out.unrouted)})
        if _open_count(out) < _open_count(best):
            best = out
        first = nxt
    kept = next(k for k, r in enumerate(rounds) if r["open"] == _open_count(best)[0] and r["unrouted"] == list(best.unrouted))
    best.stats["promotions"] = {"rounds": rounds, "kept": kept}
    if len(rounds) > 1:
        best.notes.append(
            "route: " + "; ".join(f"round {k} ({'the net order' if not r['first'] else ', '.join(r['first']) + ' first'}) left {r['open']} link(s) open" for k, r in enumerate(rounds))
            + f"; round {kept} is the board"
        )
    if lift:
        lift_blockers(design, best)
    if problems is not None:
        write_problems(problems, design, job, best.scene, best)
    return best


def _route_stage_once(design, job, placement, *, name: str, core_cu=(), relax: bool = True, patterns: bool = True, pours: bool = True, order: str = ORDER, first: tuple = (), router: bool = True) -> RouteOut:
    """One routing of the board (`route_stage`), with the nets in `first` laid before the pairs and the rest. With
    `router=False` no search runs: after the patterns, every link still open is a stated fact (`unsearched_links`)."""
    from .fanout import fanout_pieces
    from .patterns import hard_refusals
    from .route_scene import build_scene

    from . import progress

    t0 = time.perf_counter()
    cpu: dict[str, float] = {}
    out = RouteOut()
    out.stats["cpu_s"] = cpu
    c0 = [time.process_time()]

    def mark(stage: str, nxt: str | None = None) -> None:
        # The CPU this process spent since the last mark, booked to `stage`; `nxt` is announced (`progress`).
        t = time.process_time()
        cpu[stage] = round(cpu.get(stage, 0.0) + t - c0[0], 3)
        c0[0] = t
        if nxt is not None:
            progress.note(f"route: {nxt}")

    progress.note("route: scene")
    cs = job.constraints
    scene = build_scene(design, job, cs, placement.feet)
    out.scene = scene
    core_items = [_core_piece(c) for c in core_cu]
    core_pieces = [p for group in core_items for p in group]
    core_tracks: list = []
    if core_pieces:
        added = scene.add([scene.item_of(p) for p in core_pieces])
        core_tracks = [(p, it) for p, it in zip(core_pieces, added) if p.kind in ("seg", "via")]
    walls = _core_keepouts(core_cu, scene)
    if walls:
        scene.add(walls)
    scene.pour_cuts = tuple(scene.pour_cuts) + core_pour_cuts(core_cu, scene)
    scene.zone_rules = tuple(scene.zone_rules) + zone_rules_of([c for c in core_cu if c.kind == "pour"])
    # Every free end the locks have before anything is generated: each one is accounted for at the end
    # of the stage (`core_end_states`), so the build never has to guess why KiCad finds one open.
    first_ends = [t for n in sorted({p.net for p, _it in core_tracks if p.net}) for t in free_core_ends(scene, n, core_tracks)]
    ctx_args = (design, job, cs, name)
    owned: list[Piece] = []

    def take(pieces) -> None:
        owned.extend(pieces)

    mark("scene", "patterns (pre)")
    if patterns:
        plan = _pattern_stage(ctx_args, "pre", scene, (), out)
        take(plan.pieces)
        mark("patterns_pre", "fanout")
        fan, notes = fanout_pieces(design, job, name, scene, claimed=plan.claimed)
        if fan:
            scene.add(scene.item_of(p) for p in fan)
        take(fan)
        out.fanout = notes
        mark("fanout")
    poured = plane_pours(design, job, name) if pours else []
    out.pours = poured
    scene.zone_rules = tuple(scene.zone_rules) + zone_rules_of(poured)
    mark("pours", "patterns (post)")
    if patterns:
        plan = _pattern_stage(ctx_args, "post", scene, tuple(owned), out)
        take(plan.pieces)
        fatal = hard_refusals(plan)
        if fatal:
            raise PatternRefused("pattern refused:\n" + "\n".join(r.move for r in fatal))
        mark("patterns_post", "router")
    if router:
        routed = route_nets(design, job, scene, name=name, out=out, how=order, core_tracks=core_tracks, first=first)
        take(routed)
    mark("router", "patterns (final)")
    if patterns:
        plan = _pattern_stage(ctx_args, "final", scene, tuple(owned), out)
        take(plan.pieces)
        mark("patterns_final")
    if not router:
        # After every pattern, so a link a pattern joins is not stated open (nothing routes after this).
        unsearched_links(design, job, scene, out=out, core_tracks=core_tracks)
        mark("router")
    out.stats["route_ms"] = int(round((time.perf_counter() - t0) * 1000))
    for o in getattr(design, "omits", ()) or ():
        if patterns and not any(x["line"] == o.line and x["pattern"] == o.pattern and x["owner"] == o.owner for x in out.omitted):
            at = getattr(o, "at", None)
            what = f"Omit({o.pattern!r}, {o.owner!r}" + (f", at=({at[0]:g}, {at[1]:g}))" if at is not None else ")")
            role = f"{o.owner}" + (f" at ({at[0]:g},{at[1]:g})" if at is not None else "")
            out.notes.append(f"layout.core.py:{o.line}: {what} kept nothing out: the {o.pattern} pattern lays no copper whose role is {role} on this board")
    progress.note("route: relax")
    if relax and owned:
        from .route_relax import relax_pieces

        # A tee is held as laid: the router solved and judged its split on that copper (`tee_rating`).
        held = frozenset(k for t in out.stats.get("tees") or () for k in [*t["leads"], t["trunk"]])
        got = relax_pieces(design, job, cs, placement.feet, name, owned=owned, core=core_pieces, pours=poured, held_links=held, walls=core_cu)
        owned = list(got.owned)
        out.notes += list(got.notes)
        out.stats["relax"] = got.stats
    mark("relax", "prune and merge")
    out.unrouted = sorted({f.net for f in out.failed})
    out.pieces, out.stats["dangling_removed"] = prune_dangling(design, job, placement.feet, _dedup_pieces(owned), core_pieces, poured)
    held = frozenset(qp(t.item.pt) for t in first_ends)
    out.pieces, out.stats["overlaps_merged"] = merge_overlaps(out.pieces, core_pieces, [it for it in scene.items if it.kind == "pad"], held, foreign=_foreign_pair(cs))
    # What is left laid over itself is pinned per board (`tests/test_native_refuted3.py`): 0.
    out.stats["overlap_mm"] = round(sum(o[-1] for o in overlaps(out.pieces, core_pieces)), 4)  # a lock's end held (`hold`) counts here
    for r in out.stats["dangling_removed"]:
        at = f"({r['a'][0]:g},{r['a'][1]:g})" if r["kind"] == "via" else f"({r['a'][0]:g},{r['a'][1]:g})->({r['b'][0]:g},{r['b'][1]:g})"
        if r["kind"] == "trim":
            (ta, tb) = r["to"]
            out.notes.append(f"prune: cut the {r['net']} {r['reason']} track of {r['owner'] or 'no owner'} at {at} back to ({ta[0]:g},{ta[1]:g})->({tb[0]:g},{tb[1]:g}): {r['why']} (KiCad would call it dangling); what it joins stays joined")
            continue
        out.notes.append(f"prune: removed the {r['net']} {r['reason']} {r['kind']} of {r['owner'] or 'no owner'} at {at}: {r['why']} (KiCad would call it dangling; removing it opens nothing)")
    mark("prune", "the router's own count of open links")
    final, core_items_now = final_scene(design, job, placement.feet, core_pieces, out.pieces, scene.zone_rules, scene.pour_cuts)
    out.stats["core_ends"] = core_end_states(final, core_pieces, core_items_now, first_ends, out.stats.get("core_ends") or {}, out.unrouted)
    # The router's own claim, per net, on the copper it hands on: how many links are still open,
    # counted per pad block as KiCad's ratsnest counts them. A net it reports routed must have none —
    # checked here, natively — and the build holds KiCad's count to this one on every build.
    # What `lift_blockers` measures on: the copper handed on, plus the core rule areas the router was walled by
    # (`_core_keepouts`: in the routing scene, never copper; round 5's first cut left them out and called blinky's LED,
    # walled by `Pour(None, keepout=...)` 'wall', routable on the board as written).
    out.final = final.fork()
    if walls:
        out.final.add(walls)
    claim = open_links(final)
    out.stats["open_links"] = claim
    padded = open_links(final, pads_only=True)
    lost = sorted(n for n, k in padded.items() if k and n not in out.unrouted)
    if lost:
        raise AssertionError("the router reported " + ", ".join(lost) + " routed and its own copper leaves " + ", ".join(f"{n} {padded[n]}" for n in lost) + " link(s) between its pads open")
    out.stats["ms"] = int(round((time.perf_counter() - t0) * 1000))
    out.stats["census"] = _census(out.pieces)
    mark("open_links")
    return out


class PatternRefused(ValueError):
    pass


def final_scene(design, job, feet, core, pieces, zone_rules, pour_cuts=None):
    """(the scene of what the stage hands on — the parts, the core copper, the pieces, the pours' rules and
    what their fill keeps out of —, the core pieces' items in it, in order)."""
    from .route_scene import build_scene

    sc = build_scene(design, job, job.constraints, feet)
    sc.zone_rules = tuple(zone_rules)
    if pour_cuts is not None:
        sc.pour_cuts = tuple(pour_cuts)
    added = sc.add(sc.item_of(p) for p in [*core, *pieces])
    return sc, list(added[: len(core)])


def open_links(sc, pads_only: bool = False) -> dict[str, int]:
    """{net: links still open} over a scene's copper, for every net with copper: its components less
    one, where one `(pad ...)` is one item (a pad number drawn as several pads is several, as KiCad's
    ratsnest counts them), copper touching on a shared layer joins, and a pour of the net joins all of
    the net's copper on its layer (KiCad fills it; a pour KiCad cuts is the plane gate's finding).
    `pads_only`: count only components that hold a pad (a lock no pad reaches is not a link the net
    misses; the build names it against its line)."""
    from .route_scene import _touch, owned_planes, plane_islands_of

    by_net: dict[str, list] = {}
    for it in sc.items:
        if it.net and it.kind in ("pad", "track", "via") and it.copper is not None:
            by_net.setdefault(it.net, []).append(it)
    poured: dict[str, set] = {}
    for z in sc.zone_rules:
        poured.setdefault(z.net, set()).add(z.layer)
    out: dict[str, int] = {}
    for net, mine in sorted(by_net.items()):
        owned = owned_planes(sc, net)
        find, union = _uf(len(mine) + len(poured.get(net, ())))
        # A layer the net owns as a plane joins by the islands of its fill (`route_scene.plane_fill`);
        # any other pour of the net joins all of the net's copper on its layer, as before.
        pour_ix = {L: len(mine) + k for k, L in enumerate(sorted(poured.get(net, ()))) if L not in owned}
        isl_first: dict = {}
        for i, isl in plane_islands_of(sc, net, mine, owned):
            if isl in isl_first:
                union(isl_first[isl], i)
            else:
                isl_first[isl] = i
        first_block: dict[tuple, int] = {}
        for i, a in enumerate(mine):
            if a.kind == "pad":
                key = (a.owner, a.block)
                if key in first_block:
                    union(first_block[key], i)
                else:
                    first_block[key] = i
            for L in a.layers:
                if L in pour_ix:
                    union(pour_ix[L], i)
            for j in range(i + 1, len(mine)):
                if _touch(a, mine[j]):
                    union(i, j)
        roots = {find(i) for i in range(len(mine)) if not pads_only or mine[i].kind == "pad"}
        out[net] = max(0, len(roots) - 1)
    return out


def core_end_states(sc, core, core_items, first, routed: dict, unrouted) -> list[dict]:
    """What became of every free end the locks had before the stage generated anything, asked of the
    copper the stage hands on (core + its pieces, the pours as welds). One record per end:

    - `joined`: copper of its net touches it now (a via: on two layers or more);
    - `unfinished`: its net is unfinished and this end is one of the links still missing (a move names it);
    - `nothing`: a spur — every other terminal of its net was already the lock's own copper;
    - `failed`: the router searched and found no path (`why` is its note);
    - `lost`: the stage joined it and a later step opened it — a pcbc bug, never a move.

    The build reads these to word KiCad's `track_dangling` / `via_dangling` on a core line: it says
    "pcbc bug" only for `joined` (KiCad disagrees with this record) and `lost`."""
    if not first:
        return []
    ids = {}
    for p, it in zip(core, core_items):
        ids[(p.owner, p.kind, qp(p.a))] = it.id
        if p.kind == "seg":
            ids[(p.owner, p.kind, qp(p.b))] = it.id
    gone = frozenset(unrouted)
    out = []
    for t in first:
        rec = routed.get(end_key(t), {})
        iid = ids.get((t.line, "via" if t.kind == "via" else "seg", qp(t.item.pt)))
        now = iid is not None and end_joined(sc, replace(t, item=_Point(iid, t.item.pt)))
        if now:
            state = "joined"
        elif t.net in gone:
            state = "lost" if rec.get("route") == "linked" else "unfinished"
        elif rec.get("route") in ("nothing", "failed"):
            state = rec["route"]
        else:
            state = "lost"
        out.append({"line": t.line, "net": t.net, "kind": t.kind, "at": [t.item.pt[0], t.item.pt[1]], "layers": sorted(t.layers), "owner": t.owner, "state": state, "why": rec.get("why", "")})
    return out


def _core_piece(c) -> list[Piece]:
    """A core copper object as the pieces the scene judges against (a pour is not an obstacle)."""
    if c.kind == "seg" and c.a and c.b and c.width and c.a != c.b:
        return [seg_piece(c.net or "", "core", c.layer, c.a, c.b, c.width, owner=c.where or c.id)]
    if c.kind == "arc" and c.a and c.mid and c.b and c.width:
        return [seg_piece(c.net or "", "core", c.layer, c.a, c.mid, c.width, owner=c.where or c.id), seg_piece(c.net or "", "core", c.layer, c.mid, c.b, c.width, owner=c.where or c.id)]
    if c.kind == "via" and c.at and c.size and c.drill:
        return [via_piece(c.net or "", "core", c.at, c.size, c.drill, owner=c.where or c.id)]
    return []


def core_pour_cuts(core_cu, scene) -> tuple:
    """A core rule area that forbids copper pours (`keepout={"copperpour": "not_allowed"}`) as the fill
    model's `PourCut` on its layers: KiCad keeps every pour out of it (`route_scene.plane_fill`)."""
    from .layout_prims import flat_points
    from .route_scene import PourCut

    out = []
    for c in core_cu:
        if c.kind != "pour" or c.keepout is None or c.keepout.get("copperpour") != "not_allowed" or not c.points:
            continue
        lays = frozenset(c.layers or ((c.layer,) if c.layer else scene.layers)) & frozenset(scene.layers)
        out.append(PourCut(lays, flat_points(c.points), 0.0, f"{c.where or c.id} (rule area{' ' + repr(c.name) if c.name else ''})"))
    return tuple(out)


def _core_keepouts(core_cu, scene) -> list:
    """A core rule area that forbids tracks is an obstacle to the router, like a `Keepout()`: a
    `keepout` item over its outline (its convex hull: the judge measures to a hull)."""
    from .layout_prims import flat_points
    from .route_geom import Shape, hull
    from .route_scene import Item

    out = []
    for c in core_cu:
        if c.kind != "pour" or c.keepout is None or c.keepout.get("tracks") != "not_allowed" or not c.points:
            continue
        pts = tuple(qp(p) for p in flat_points(c.points))
        lays = frozenset(c.layers or ((c.layer,) if c.layer else scene.layers)) & frozenset(scene.layers)
        out.append(Item(0, "keepout", "", lays, Shape(hull(pts), 0.0), None, None, f"{c.where or c.id} (rule area{' ' + repr(c.name) if c.name else ''})", reason="core"))
    return out


def prune_dangling(design, job, feet, pieces, core=(), pours=()):
    """(the pieces without dangling copper, what was removed). KiCad's two rules, asked natively of the
    pieces before they become objects: a via joined on fewer than two layers (`via_dangling`) and a
    track with an end that touches nothing (`track_dangling`). An escape whose net the router reached
    another way, a stub the relaxer left: removed, and asked again until nothing is. Removing dangling
    copper cannot open a net (it touches the rest on one side only). The build never ships a dangling
    piece of its own copper (docs/native-plan.md, critique #1); a core line's is the author's and is
    never touched here."""
    from .route_geom import circle_shape, gap
    from .route_scene import build_scene

    keep = list(pieces)
    removed: list[dict] = []
    planes = {}
    for c in pours:
        if c.kind == "pour" and c.keepout is None and c.net and c.layer:
            planes.setdefault(c.net, set()).add(c.layer)
    for _pass in range(12):
        sc = build_scene(design, job, job.constraints, feet)
        added = sc.add(sc.item_of(p) for p in [*core, *keep])
        mine = added[len(core):]
        by_net: dict[str, list] = {}
        for it in sc.items:
            if it.net and it.kind in ("pad", "track", "via"):
                by_net.setdefault(it.net, []).append(it)
        drop: dict[int, str] = {}
        trims: dict[int, object] = {}
        for k, (p, it) in enumerate(zip(keep, mine)):
            if p.reason in ("guard", GROUP_REASON):
                continue  # a shield joins nothing by design (`_guard_gate` judges it); a via group is one item, joined by its own landings
            others = [o for o in by_net.get(p.net, ()) if o.id != it.id and o.copper is not None]
            if p.kind == "via":
                layers = set()
                for L in sc.layers:
                    if L in planes.get(p.net, ()):
                        layers.add(L)
                        continue
                    if any(L in o.layers and gap(it.copper, o.copper) <= 0.0 for o in others):
                        layers.add(L)
                if len(layers) < 2:
                    drop[k] = f"joined on {', '.join(sorted(layers)) or 'no layer'} only"
            else:
                for end in (p.a, p.b):
                    dot = circle_shape(end[0], end[1], p.w)
                    if not any(p.layer in o.layers and gap(dot, o.copper) <= 0.0 for o in others):
                        if p.layer in planes.get(p.net, ()):
                            continue  # a track end inside its own net's pour is joined by the pour
                        cut = _trim_overhang(p, it, others)
                        if cut is not None:
                            trims[k] = cut
                            break
                        drop[k] = f"its end at ({end[0]:g},{end[1]:g}) touches nothing" + (" once the pass before removed what it met" if _pass else "")
                        break
        if trims:
            for k, cut in sorted(trims.items()):
                p = keep[k]
                removed.append({"kind": "trim", "net": p.net, "reason": p.reason, "owner": p.owner, "a": list(p.a), "b": list(p.b), "to": [list(cut.a), list(cut.b)], "why": "its overhang past the last copper it joins touches nothing", "pass": _pass})
                keep[k] = cut
            trims.clear()
        if not drop:
            if any(r.get("kind") == "trim" and r["pass"] == _pass for r in removed):
                continue
            break
        for k in sorted(drop):
            p = keep[k]
            removed.append({"kind": p.kind, "net": p.net, "reason": p.reason, "owner": p.owner, "a": list(p.a), "b": list(p.b) if p.b else None, "why": drop[k], "pass": _pass})
        keep = [p for k, p in enumerate(keep) if k not in drop]
    return keep, removed


def _trim_overhang(p, it, others):
    """A track with a free end that joins **two or more** other items of its net along its length, which touch one
    another no other way here, is not dangling copper to remove: removing it opens what it joins (the 2 oz buck copy, 2026-10-02: a VIN spine trunk whose
    ends overhang its outermost ribs by the pads' half size was removed whole, and its five ribs after it, leaving
    VIN open). Returns the track cut back to the outermost of the points it joins at — another track's end on its
    centreline, or a via's or pad's centre on it, each within its copper — when the cut track still touches every
    item the whole one touched; None otherwise (the caller removes it, as before)."""
    from .route_geom import gap, track_shape

    touched = [o for o in others if p.layer in o.layers and gap(it.copper, o.copper) <= 0.0]
    if len(touched) < 2:
        return None
    # Only when the track is what joins them: items that already touch one another (a pad and the route that reached
    # it, under a stub that hangs off both — ds2's ADC_TX escape) lose nothing when it goes.
    parent = list(range(len(touched)))

    def find(i: int) -> int:
        while parent[i] != i:
            i = parent[i]
        return i

    for i in range(len(touched)):
        for j in range(i + 1, len(touched)):
            if touched[i].layers & touched[j].layers and gap(touched[i].copper, touched[j].copper) <= 0.0:
                parent[find(i)] = find(j)
    if len({find(i) for i in range(len(touched))}) < 2:
        return None
    a, b = p.a, p.b
    L = math.dist(a, b)
    if L <= 0.0:
        return None
    ux, uy = (b[0] - a[0]) / L, (b[1] - a[1]) / L
    ts = []
    for o in touched:
        anchors = list(o.copper.pts) if o.kind == "track" else [o.at()]
        for q in anchors:
            t = (q[0] - a[0]) * ux + (q[1] - a[1]) * uy
            off = abs((q[0] - a[0]) * uy - (q[1] - a[1]) * ux)
            if -1e-6 <= t <= L + 1e-6 and off <= 1e-4:
                ts.append(min(max(t, 0.0), L))
    if not ts:
        return None
    lo, hi = min(ts), max(ts)
    if hi - lo < 1e-3:
        return None
    na = qp((a[0] + ux * lo, a[1] + uy * lo))
    nb = qp((a[0] + ux * hi, a[1] + uy * hi))
    if (na, nb) == (qp(a), qp(b)):
        return None
    shape = track_shape(na, nb, p.w)
    if any(gap(shape, o.copper) > 0.0 for o in touched):
        return None
    return replace(p, a=na, b=nb)


def _span(a, b, p, q) -> tuple[float, float] | None:
    """Where segment p-q lies along a-b, as (lo, hi) in mm from a, when it is collinear with it (within
    1 um); None when it is not."""
    L = math.dist(a, b)
    if L <= 0.0:
        return None
    ux, uy = (b[0] - a[0]) / L, (b[1] - a[1]) / L
    off = lambda pt: abs((pt[0] - a[0]) * uy - (pt[1] - a[1]) * ux)
    if off(p) > 1e-3 or off(q) > 1e-3:
        return None
    t = lambda pt: (pt[0] - a[0]) * ux + (pt[1] - a[1]) * uy
    return (min(t(p), t(q)), max(t(p), t(q)))


def overlaps(pieces, core=()) -> list[tuple]:
    """Every pair of same-net, same-layer segments that lie on one line and overlap by more than 0.01 mm
    (the third refutation round's `tools/overlap.py` rule): (net, layer, a, b, mm)."""
    segs = [p for p in [*core, *pieces] if p.kind == "seg" and p.b is not None and p.a != p.b]
    out = []
    for i, x in enumerate(segs):
        for y in segs[i + 1 :]:
            if y.net != x.net or y.layer != x.layer:
                continue
            sp = _span(x.a, x.b, y.a, y.b)
            if sp is None:
                continue
            lo, hi = max(0.0, sp[0]), min(math.dist(x.a, x.b), sp[1])
            if hi - lo > 0.01:
                out.append((x.net, x.layer, x.a, y.a, round(hi - lo, 4)))
    return out


def _joins_at(pt, w: float, net: str, layer: str, others, pads) -> bool:
    """Does copper of `net` other than `others`' excluded pieces touch a disc of width `w` at `pt` on
    `layer` — a segment through or ending at it, a via on it, a pad under it?"""
    from .route_geom import circle_shape, gap, track_shape, via_shape

    dot = circle_shape(pt[0], pt[1], w)
    for o in others:
        if o.net != net:
            continue
        if o.kind == "via":
            if gap(dot, via_shape(qp(o.a), o.w)) <= 0.0:
                return True
        elif o.layer == layer and o.a != o.b and gap(dot, track_shape(qp(o.a), qp(o.b), o.w)) <= 0.0:
            return True
    return any(it.net == net and layer in it.layers and it.copper is not None and gap(dot, it.copper) <= 0.0 for it in pads)


def merge_overlaps(pieces, core=(), pads=(), hold=frozenset(), foreign=None) -> tuple[list[Piece], list[dict]]:
    """(the pieces with same-net copper laid over itself resolved, what was done). No copper that joins
    anything is lost and nothing opens: what goes is copper of the same net on the same layer, already
    there (the third refutation round: c3_usb's `USB_DP` ran 3.695 mm over itself and `USB_DN` folded
    back on itself; ds2's `3V3` route ran 1.446 mm over a locked stub; node's two `GND` taps overlapped).

    - A generated segment lying end to end inside another of its net and layer at least as wide (a core
      segment included) is dropped. When the two share an end that nothing else touches, the route
      folded back there: the container's tail back to that end is dropped with it (the container, if
      generated, now starts where the inner segment turned), or it would dangle.
    - Two generated segments of one width on one line that overlap partly: the later one is trimmed to
      start where the earlier ends (both keep their owners; the earlier one's copper covers the cut).

    Asked again until nothing changes. `pads` are the scene's pad items (a pad at a shared end joins it).
    `hold` is the free ends of the locks (points): generated copper ending there is what joins a lock's
    end, and it is never cut or dropped here, even where it lies over the lock itself (a link from a
    lock's end back along the lock is a join KiCad counts, and the lock is the author's)."""
    keep = list(pieces)
    done: list[dict] = []
    # A via group's landings are one item with its barrels (docs/net-path-physics.md §4.3): never cut or
    # dropped here, only ever a container other copper may lie inside.
    fixed = [p for p in [*core, *(q for q in keep if q.reason == GROUP_REASON)] if p.kind == "seg" and p.b is not None and p.a != p.b]
    for _pass in range(200):
        changed = False
        segs = [(k, p) for k, p in enumerate(keep) if p.kind == "seg" and p.b is not None and p.a != p.b and p.reason != GROUP_REASON]
        for k, x in segs:
            if qp(x.a) in hold or qp(x.b) in hold:
                continue
            for j, y in [*((None, f) for f in fixed), *((j, q) for j, q in segs if j != k)]:
                if y.net != x.net or y.layer != x.layer or y.w + 1e-9 < x.w:
                    continue
                if foreign is not None and foreign(x, y):
                    continue  # §3.2: copper the junction rules keep apart is not merged
                sp = _span(y.a, y.b, x.a, x.b)
                if sp is None or sp[0] < -1e-3 or sp[1] > math.dist(y.a, y.b) + 1e-3:
                    continue
                rec = {"net": x.net, "layer": x.layer, "dropped": [list(x.a), list(x.b)], "inside": [list(y.a), list(y.b)], "mm": round(math.dist(x.a, x.b), 4)}
                shared = next((e for e in (y.a, y.b) if e in (x.a, x.b)), None)
                if j is not None and shared is not None:
                    turn = x.b if shared == x.a else x.a
                    rest = [o for m, o in enumerate(keep) if m not in (k, j)] + list(core)
                    if turn != shared and not _joins_at(shared, x.w, x.net, x.layer, rest, pads):
                        far = y.b if shared == y.a else y.a
                        keep[j] = replace(y, a=turn, b=far) if shared == y.a else replace(y, a=far, b=turn)
                        rec["folded"] = {"at": list(shared), "container_now": [list(keep[j].a), list(keep[j].b)]}
                done.append(rec)
                keep.pop(k)
                changed = True
                break
            if changed:
                break
        if changed:
            continue
        for i, (k, x) in enumerate(segs):
            for j, y in segs[i + 1 :]:
                if y.net != x.net or y.layer != x.layer or abs(y.w - x.w) > 1e-9:
                    continue
                if foreign is not None and foreign(x, y):
                    continue
                sp = _span(x.a, x.b, y.a, y.b)
                L = math.dist(x.a, x.b)
                if sp is None or min(L, sp[1]) - max(0.0, sp[0]) <= 0.01:
                    continue
                # y overhangs x at one end only (containment was handled above): cut y back to x's end
                # on the side it overlaps. The cut end sits on x, so whatever joined it is joined by x.
                t = lambda pt: (pt[0] - x.a[0]) * (x.b[0] - x.a[0]) / L + (pt[1] - x.a[1]) * (x.b[1] - x.a[1]) / L
                inside_end = y.a if 0.0 <= t(y.a) <= L else y.b
                if qp(inside_end) in hold:
                    continue
                x_end = x.b if t(y.b if inside_end == y.a else y.a) > L else x.a
                keep[j] = replace(y, a=x_end) if inside_end == y.a else replace(y, b=x_end)
                done.append({"net": x.net, "layer": x.layer, "trimmed": [list(y.a), list(y.b)], "to": [list(keep[j].a), list(keep[j].b)], "over": [list(x.a), list(x.b)]})
                changed = True
                break
            if changed:
                break
        if not changed:
            break
    return keep, done


def _foreign_pair(cs):
    """`merge_overlaps`' scope (§3.2): two pieces of one net are kept apart when the net's paths carry a
    field or a kind and one of them belongs to a sense path or a path that writes `amps=` that the other
    does not. None when no net of the board has such a path (every board before the buck migration)."""
    if cs is None or not hasattr(cs, "fielded") or not any(c.fielded() for c in cs.constraints):
        return None
    special: dict[str, bool] = {}
    tee_of: dict[str, tuple] = {}
    for c in cs.constraints:
        for p in c.paths:
            for lk in p.links:
                special[lk.key] = p.kind is not None or p.amps is not None
                if lk.lead:
                    tee_of[lk.key] = tuple(lk.tee)

    def foreign(x, y) -> bool:
        if x.net != y.net or not cs.fielded(x.net) or x.link == y.link:
            return False
        if x.link in tee_of and tee_of[x.link] == tee_of.get(y.link):
            # Two leads of one tee meet by design, and only where the junction rule lets them (the tee's region):
            # round 4, declared c3_usb, B4A9's lead dropped to B.Cu 0.254 mm short of the tee point on A4B9's line and
            # ran the rest along A4B9's lead, the one copper laid over itself on the board.
            return False
        return special.get(x.link, False) or special.get(y.link, False)

    return foreign


def _dedup_pieces(pieces) -> list[Piece]:
    """Same-net copper that lies exactly on top of other same-net copper is one piece (two identical
    objects would carry one geometry-derived uuid and emit would refuse them)."""
    from .route_emit import piece_key

    seen: set = set()
    out: list[Piece] = []
    for p in pieces:
        k = (p.net, piece_key(p))
        if p.kind == "seg":
            k = (p.net, ("seg", p.layer, *sorted([k[1][2], k[1][3]]), k[1][4]))
        if k in seen:
            continue
        seen.add(k)
        out.append(p)
    return out


# --- the router over the board --------------------------------------------------------------------


def _uf(n):
    parent = list(range(n))

    def find(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    def union(i, j):
        a, b = find(i), find(j)
        if a != b:
            parent[max(a, b)] = min(a, b)

    return find, union


def _chain_stations(design, net: str) -> list[list[str]]:
    """Every declared `Path()` on `net`, its members (`REF.PAD` or `REF.PIN`) in station order."""
    return [list(ch.pads) for ch in (getattr(design, "paths", ()) or ()) if ch.net == net]


def _pad_owner(design, member: str, owners: set[str]) -> str | None:
    """`J1.A7` or `U1.VBUS` (a pin name) -> the pad owner string the scene uses, when one exists."""
    if member in owners:
        return member
    ref, _, pin = member.partition(".")
    inst = next((i for i in design.instances if i.ref == ref), None)
    if inst is None:
        return None
    p = inst.part.pins.get(pin)
    if p is None:
        return None
    for pad in p.pads:
        o = f"{ref}.{pad}"
        if o in owners:
            return o
    return None


@dataclass(frozen=True)
class ViaTerminal:
    """A via already on the net (a fanout escape, a tap, an earlier link's layer change): copper a link
    may start or end on, so an escape via is continued rather than left dangling beside a new route."""

    owner: str
    net: str
    at: tuple[float, float]
    layers: frozenset
    item: object

    @property
    def ref(self) -> str:
        own = str(self.item.owner)
        return own.split(".")[0] if "." in own and " " not in own.split(".")[0] else ""


def _net_groups(scene, net: str):
    """`route_scene.components` over the net's pads **and vias**: ((pad owner, pad block) -> group, via
    or track item id -> group). Two items join when their copper touches on a shared layer; every via on the net's plane
    layer joins the plane, and an item with copper on a layer the net owns as a plane (`route_scene.owned_planes`:
    a through-hole pad's barrel) joins the island of the plane's fill that reaches it (`route_scene.plane_fill`)."""
    from .route_scene import _touch, owned_planes, plane_islands_of

    mine = [it for it in scene.items if it.net == net and it.kind in ("pad", "track", "via")]
    parent = list(range(len(mine)))

    def find(i: int) -> int:
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    def union(i: int, j: int) -> None:
        a, b = find(i), find(j)
        if a != b:
            parent[max(a, b)] = min(a, b)

    for i in range(len(mine)):
        for j in range(i + 1, len(mine)):
            if _touch(mine[i], mine[j]):
                union(i, j)
        if mine[i].kind == "pad":
            # One `(pad ...)` is one copper (a custom pad's primitives); two pads that share a number
            # are two, joined only by copper, as KiCad counts them (`route_scene.Item.block`).
            for j in range(i + 1, len(mine)):
                if mine[j].kind == "pad" and mine[j].owner == mine[i].owner and mine[j].block == mine[i].block:
                    union(i, j)
    owned = owned_planes(scene, net)
    plane = scene.plane_of.get(net)
    if plane is not None and plane not in owned:
        on = [i for i, it in enumerate(mine) if it.kind == "via" and plane in it.layers]
        for i in on[1:]:
            union(on[0], i)
    first: dict = {}
    for i, isl in plane_islands_of(scene, net, mine, owned):
        if isl in first:
            union(first[isl], i)
        else:
            first[isl] = i
    pads = {(it.owner, it.block): find(i) for i, it in enumerate(mine) if it.kind == "pad"}
    vias = {it.id: find(i) for i, it in enumerate(mine) if it.kind in ("via", "track")}
    return pads, vias


@dataclass(frozen=True)
class _Point:
    """A bare point with the one method a terminal's `item` is asked for."""

    id: int
    pt: tuple[float, float]

    def at(self):
        return qp(self.pt)


@dataclass(frozen=True)
class EndTerminal:
    """A free end of locked core copper (`layout.core.py`), a routing terminal on every layer it has
    copper on that nothing of its net touches: a link must start or end there or the lock dangles (the
    refuters' E10/E2/E3: a verbatim gen line locked after `board.py` moved a part was routed around and
    then refused as joining nothing).

    Two kinds. A **track** end (a core `Seg`, or an `Arc`'s end) that touches no other copper of its net
    on its layer. A **via** (a core `Via`) joined on fewer than two layers — KiCad's `via_dangling` asks
    for two — is a terminal on each layer no copper of its net touches (a pour of the net on a layer
    joins it there): the third refutation round's major 3, a pad escape `Seg` + `Via` on buck's `5V`
    (no pour) was left joined on F.Cu only, because the via's other layer was never a terminal."""

    owner: str  # "layout.core.py:3's free end at (36.001,11.476)" / "layout.core.py:2's via at (28.132,19.5), free on B.Cu"
    net: str
    line: str  # "layout.core.py:3"
    layers: frozenset
    item: object  # a `_Point` whose id is the track's (or the via's) item id
    ref: str = ""
    kind: str = "track"  # "track" | "via"


def _pour_layers(scene, net: str) -> frozenset:
    """The layers a pour of `net` is on (the scene's zone rules: core pours and the plane pours)."""
    return frozenset(z.layer for z in scene.zone_rules if z.net == net)


def via_joined(scene, net: str, it) -> frozenset:
    """The layers of a via item that copper of its net touches: another pad, track or via's copper on
    that layer, or a pour of the net on it (a pour welds a via inside it)."""
    from .route_geom import gap

    poured = _pour_layers(scene, net)
    out = set()
    for L in it.layers:
        if L in poured:
            out.add(L)
            continue
        if any(o.id != it.id and o.net == net and o.kind in ("pad", "track", "via") and o.copper is not None and L in o.layers and gap(it.copper, o.copper) <= 0.0 for o in scene.items):
            out.add(L)
    return frozenset(out)


def free_core_ends(scene, net: str, core_tracks) -> list[EndTerminal]:
    """Every free end of the core copper of `net` (`EndTerminal`), in the order the lines were written
    (one terminal per point): each end of a core track that touches no other copper of the net on its
    layer, and each core via joined on fewer than two layers, on the layers nothing joins it on.
    `core_tracks` is the core pieces with their scene items, tracks and vias."""
    from .route_geom import circle_shape, gap

    others = [it for it in scene.items if it.net == net and it.kind in ("pad", "track", "via") and it.copper is not None]
    out: list[EndTerminal] = []
    seen: set = set()
    for p, it in core_tracks:
        if p.net != net:
            continue
        line = str(p.owner or "layout.core.py")
        if p.kind == "via":
            joined = via_joined(scene, net, it)
            if len(joined) >= 2:
                continue
            free = tuple(L for L in scene.layers if L in it.layers and L not in joined)
            key = ("via", qp(p.a))
            if not free or key in seen:
                continue
            seen.add(key)
            out.append(EndTerminal(f"{line}'s via at ({p.a[0]:g},{p.a[1]:g}), free on {', '.join(free)}", net, line, frozenset(free), _Point(it.id, tuple(p.a)), kind="via"))
            continue
        if p.kind != "seg":
            continue
        for end in (p.a, p.b):
            key = (p.layer, qp(end))
            if key in seen:
                continue
            dot = circle_shape(end[0], end[1], p.w)
            if any(o.id != it.id and p.layer in o.layers and gap(dot, o.copper) <= 0.0 for o in others):
                continue
            seen.add(key)
            out.append(EndTerminal(f"{line}'s free end at ({end[0]:g},{end[1]:g})", net, line, frozenset({p.layer}), _Point(it.id, tuple(end))))
    return out


def end_joined(scene, t: EndTerminal) -> bool:
    """Is this free end joined now: a track end touched by other copper of its net on its layer (or
    inside the net's pour there), a via joined on two layers or more."""
    from .route_geom import circle_shape, gap

    it = next((x for x in scene.items if x.id == t.item.id), None)
    if it is None:
        return False
    if t.kind == "via":
        return len(via_joined(scene, t.net, it)) >= 2
    (L,) = tuple(t.layers)
    if L in _pour_layers(scene, t.net):
        return True
    dot = circle_shape(t.item.pt[0], t.item.pt[1], _track_width(it))
    return any(o.id != it.id and o.net == t.net and o.kind in ("pad", "track", "via") and o.copper is not None and L in o.layers and gap(dot, o.copper) <= 0.0 for o in scene.items)


def end_key(t: EndTerminal) -> str:
    """One free end's name across the stage: its line, its kind and its point (a via's free layers
    may change as copper arrives; its point does not)."""
    return f"{t.line} {t.kind} ({t.item.pt[0]:g},{t.item.pt[1]:g})"


def _track_width(it) -> float:
    """A track item's width: its shape's radius, doubled."""
    return round(2.0 * it.copper.r, 6)


def pad_terminals(scene, net: str, pad_group: dict) -> list:
    """The net's pad terminals: `patterns.terminals` (one per pad owner), except that a pad number drawn
    as several pads whose copper is not already one — the ESP32-C3-MINI's nine `49` blocks — is one
    terminal per group of its blocks that touch (`route_scene.Item.block`). KiCad joins pads by copper,
    not by number, so each block is a terminal the router must reach. The first group keeps the owner's
    name (`U1.49`, which a `Path()` station names); the others are `U1.49@(x,y)`."""
    from .patterns import Terminal, terminals

    out: list = []
    for t in terminals(scene, net):
        items = [it for it in scene.items if it.kind == "pad" and it.net == net and it.owner == t.owner]
        groups: dict[int, list] = {}
        for it in items:
            groups.setdefault(pad_group[(it.owner, it.block)], []).append(it)
        if len(groups) <= 1:
            out.append(t)
            continue
        ordered = sorted(groups.values(), key=lambda g: min(it.block for it in g))
        for k, g in enumerate(ordered):
            x0 = min(it.box()[0] for it in g)
            y0 = min(it.box()[1] for it in g)
            x1 = max(it.box()[2] for it in g)
            y1 = max(it.box()[3] for it in g)
            at = qp(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
            widest = max(g, key=lambda p: ((p.box()[2] - p.box()[0]) * (p.box()[3] - p.box()[1]), -p.id))
            layers: frozenset = frozenset()
            for it in g:
                layers = layers | it.layers
            out.append(Terminal(t.owner if k == 0 else f"{t.owner}@({at[0]:g},{at[1]:g})", net, at, layers, widest))
    return out


def _is_pad(t) -> bool:
    return not isinstance(t, (ViaTerminal, EndTerminal))


def net_links(design, scene, net: str, core_tracks=(), cs=None) -> tuple[list, list[tuple], object]:
    """(terminals, the links still to route in order, the union-find over terminals by what already
    connects them). The terminals are the net's pads, the vias already on it (`ViaTerminal`) and the free
    ends of its locked core tracks (`EndTerminal`). A component that holds a free core end is reached
    **only** at its free ends: its pads and vias are already joined by the lock, and a link to them would
    leave the lock dangling. Links, each `(i, j, Link or None)`: every declared path's consecutive
    stations first (a link that ends on a multi-pad station is that station's **trunk**, given from the pad
    nearest its neighbour station; `route_nets` lays it with the station's leads as one tee, §1.2), then
    Kruskal over terminal pairs by (distance, owners), skipping pairs already joined.

    On a net whose paths carry a field or a kind (`docs/net-path-physics.md` §3.2, §4.2) Kruskal never
    pairs two stations of one path (that link would bypass a station and lay a path's current on copper
    sized for none), never takes a sense path's far stations as a terminal, never takes a current tee
    station's pads (nothing else of the net meets that station), and never starts on a via of a path's own
    copper."""
    from .patterns import terminals

    pad_group, via_group = _net_groups(scene, net)
    terms: list = pad_terminals(scene, net, pad_group)
    idx = {t.owner: i for i, t in enumerate(terms)}
    ends = free_core_ends(scene, net, core_tracks)
    end_vias = {t.item.id for t in ends if t.kind == "via"}
    for it in sorted((it for it in scene.items if it.kind == "via" and it.net == net), key=lambda it: it.id):
        if it.id in end_vias:
            continue  # a core via with a free layer is reached on that layer only (`EndTerminal`)
        terms.append(ViaTerminal(f"the {net} via at ({it.at()[0]:g},{it.at()[1]:g})", net, it.at(), frozenset(scene.layers), it))
    terms += ends
    find, union = _uf(len(terms))
    first: dict[int, int] = {}
    group_of: dict[int, int] = {}
    for k, t in enumerate(terms):
        g = pad_group.get((t.item.owner, t.item.block)) if _is_pad(t) else via_group.get(t.item.id)
        if g is None:
            continue
        group_of[k] = g
        if g in first:
            union(first[g], k)
        else:
            first[g] = k
    # A free end of a locked *track* says which way the copper goes: its component is reached there only.
    # A core via's free layer does not (it is often welded to a pour that joins half the net): it is an
    # ordinary terminal here, and `route_nets` joins it on its free layer afterwards if the tree did not.
    locked_groups = {group_of[k] for k, t in enumerate(terms) if isinstance(t, EndTerminal) and t.kind == "track" and k in group_of}
    usable = [not (group_of.get(k) in locked_groups and not isinstance(t, EndTerminal)) for k, t in enumerate(terms)]
    links: list[tuple] = []
    c = cs.by_net(net) if cs is not None and hasattr(cs, "by_net") else None
    specs = list(c.paths) if c is not None and c.paths else None
    fielded = c is not None and c.fielded()
    if specs is None:
        for seq in _chain_stations(design, net):
            owners = [_pad_owner(design, m, set(idx)) for m in seq]
            for x, y in zip(owners, owners[1:]):
                if x is not None and y is not None and x != y:
                    links.append((idx[x], idx[y], None))
    else:
        for ps in specs:
            if ps.pour is not None:
                continue  # docs/physics-subjects.md PR 8: the pour is this Path's copper; its joints are tap's
            # A station link that ends on a multi-pad station is that station's trunk: `route_nets` lays it with
            # the station's leads as one tee (§1.2), from the pad given here (the anchor, nearest the neighbour).
            for lk in (x for x in ps.links if not x.lead):
                a = _anchor(terms, idx, lk.a, lk.b)
                b = _anchor(terms, idx, lk.b, lk.a)
                if a is not None and b is not None and a != b:
                    links.append((a, b, lk))
    # The Kruskal filters of §3.2, on a net whose paths carry a field or a kind.
    same_path: set = set()
    no_kruskal: set = set()
    if fielded:
        for ps in specs or ():
            st_terms = [idx[pid] for st in ps.stations for pid in st if pid in idx]
            for x in st_terms:
                for y in st_terms:
                    if x != y:
                        same_path.add((min(x, y), max(x, y)))
            if ps.kind is not None:
                for st in ps.stations[1:]:
                    no_kruskal.update(idx[pid] for pid in st if pid in idx)
        for k, t in enumerate(terms):
            if isinstance(t, ViaTerminal) and getattr(t.item, "link", ""):
                no_kruskal.add(k)  # a path's own copper is met only inside its stations
        # Nothing else of the net meets a tee station: its pads are its leads' (§3.2, the tee).
        for station, leads in (cs.tees(net) if hasattr(cs, "tees") else {}).items():
            if any(x.amps_written for x in leads):
                no_kruskal.update(idx[pid] for pid in station if pid in idx)
    pairs = []
    for i in range(len(terms)):
        if not usable[i] or i in no_kruskal:
            continue
        for j in range(i + 1, len(terms)):
            if not usable[j] or j in no_kruskal or find(i) == find(j) or (i, j) in same_path:
                continue
            pairs.append((round(math.dist(terms[i].item.at(), terms[j].item.at()), 6), terms[i].owner, terms[j].owner, i, j))
    pairs.sort()
    links += [(i, j, None) for _d, _a, _b, i, j in pairs]
    return terms, links, (find, union)


TEE_TRIES = 8
"""The most tee points a tee tries (`route_nets.lay_tee`, `_tee_points`): each try lays the trunk from the point and
every lead to it, three searches. Points are tried each layer's best in turn, in order of the straight-line length of
the tee they make; a point whose length alone is no less than the cheapest tee already laid is passed over (no route is
shorter than its straight line), and so is one within `TEE_SPACING_MM` of a point already tried on its layer."""

TEE_SPACING_MM = 1.0
"""How far apart two tee points tried must be (`route_nets.lay_tee`): the candidates are lattice cells a step apart,
and beside a point already tried the same copper decides the outcome, so the tries are spread over the station."""

TEE_AFTER = 2
"""Once a tee is laid, how many more points are tried before the cheapest laid is kept (each try is three searches)."""


def _tee_points(scene, nc: NetCost, layers, centres, bound: float, far, extra=None, keep: float = 0.0) -> list[tuple[float, str, tuple[float, float]]]:
    """`(estimate, layer, point)` for every lattice cell where a tee point may sit: within `bound` of every pad centre
    in `centres` (`constraints.tee_bound`) and free for the trunk's own width on that layer (`Router.cell_free` at
    `nc`, the trunk's numbers, with no junction rule: other nets' copper and the board only). The estimate is the
    straight-line length of the tee it would make, from each pad to the point and from the point to `far`, plus
    `extra[layer]`, the price of the layer changes a point on that layer cannot do without (one per pad, or far end,
    not on it): no tee costs less, so it orders the search and bounds it. Smallest first, ties by layer and position.

    A point is also at least `keep` (the tee's region radius plus the clearance) from every copper of its own net
    already on the board, the station's pads included: inside the region the leads and the trunk meet, and nothing
    else of the net is there to be met (the junction rule, §3.2)."""
    from .route_geom import hull_dist2

    r = Router(scene, replace(nc, rule=None), layers)
    own = [it.copper for it in scene.items if it.net == nc.net and it.kind in ("pad", "track", "via") and it.copper is not None]
    cx = sum(c[0] for c in centres) / len(centres)
    cy = sum(c[1] for c in centres) / len(centres)
    lo = r.lat.cell((cx - bound, cy - bound))
    hi = r.lat.cell((cx + bound, cy + bound))
    out = []
    for L in r.layers:
        for ix in range(max(0, lo[0]), min(r.lat.nx - 1, hi[0]) + 1):
            for iy in range(max(0, lo[1]), min(r.lat.ny - 1, hi[1]) + 1):
                pt = qp(r.lat.pt(ix, iy))
                if any(math.dist(pt, c) > bound + 1e-6 for c in centres):
                    continue
                if not r.cell_free(L, ix, iy):
                    continue
                if keep and any(hull_dist2((pt,), sh.pts) <= (sh.r + keep) ** 2 for sh in own):
                    continue
                est = sum(math.dist(pt, c) for c in centres) + math.dist(pt, far) + (extra or {}).get(L, 0.0)
                out.append((round(est, 6), L, pt))
    out.sort(key=lambda x: (x[0], r.layers.index(x[1]), x[2]))
    # Each layer's best first, in turn: a point on another layer than its pads costs the vias the estimate counts,
    # and is still the tee that leaves the pads' own layer to the copper between them (a lead on the pads' layer
    # crosses every escape between the two pads).
    by = {L: [x for x in out if x[1] == L] for L in r.layers}
    merged = []
    for k in range(max((len(v) for v in by.values()), default=0)):
        for L in r.layers:
            if k < len(by[L]):
                merged.append(by[L][k])
    return merged


def _anchor(terms, idx, station: tuple[str, ...], toward: tuple[str, ...]) -> int | None:
    """The terminal a link leaves `station` from: its one pad, or for a multi-pad station the pad
    nearest the neighbour station on the placed board (ties by pad number, §1.2)."""
    got = [idx[p] for p in station if p in idx]
    if not got:
        return None
    if len(got) == 1:
        return got[0]
    far = [idx[p] for p in toward if p in idx]
    if not far:
        return got[0]
    target = terms[far[0]].item.at()
    return min(got, key=lambda k: (round(math.dist(terms[k].item.at(), target), 6), got.index(k)))


def _link(scene, nc, layers, ta, tb, vias_left, budget: int | None = None):
    """(runs or None, the router that searched). One link between two terminals. `budget` caps the
    search's node expansions (`route_cost.BUDGET` when None, as the batch searches)."""
    la = tuple(L for L in layers if L in ta.layers)
    lb = tuple(L for L in layers if L in tb.layers)
    r = Router(scene, nc, layers, exempt=frozenset(x for x in (ta.ref, tb.ref) if x), vias_left=vias_left, budget=budget)
    pa_ = ta.item if _is_pad(ta) else None
    pb_ = tb.item if _is_pad(tb) else None
    runs = r.link(ta.item.at(), tb.item.at(), la=la or None, lb=lb or None, pa=pa_, pb=pb_) if la and lb else None
    return runs, r, bool(la and lb)


def _exit_facts(design, scene, pad, nc: NetCost, layers) -> tuple[list[tuple[int, int]], str]:
    """When a pad has no exit at the link's width on any of its layers (`route_scene.pad_exits`), what closes each
    side: `(the blocking item ids, one sentence)`, else `([], "")`. A tee's lead leaves its pad by one of these
    exits or not at all, so this is the fact its failure states (a fine-pitch connector pad whose one way out a
    rule area covers was blamed on the search's last neighbours)."""
    from .route_emit import seg_piece
    from .route_scene import blocked, pad_exits

    mine = frozenset(it.id for it in scene.items if it.owner == pad.owner)
    sides: list[str] = []
    ids: list[tuple[int, int]] = []
    for L in (x for x in layers if x in pad.layers):
        if pad_exits(scene, pad, nc.width_on(L), L):
            return [], ""
        for ex in pad_exits(scene, pad, nc.width_on(L), L, check=False):
            hit = blocked(scene, [seg_piece(nc.net, "exit", L, ex.stub[0], ex.stub[1], nc.width_on(L), owner=pad.owner)], nc.net, ignore=mine)
            if hit is None:
                continue
            ids.append((hit.item.id, 1))
            sides.append(f"{ex.side} on {L} by {_source_of(design, hit.item, nc.net)} ({hit.have:.3f} of {hit.need:.3f} mm)")
    if not sides:
        return [], ""
    return ids, f"{pad.owner} has no exit for {nc.width_on(layers[0]) if layers else nc.width_mm:g} mm copper: " + "; ".join(sides)


def _escape_blockers(scene, r, terms) -> tuple[list[tuple[int, int]], str]:
    """For a link whose search found no free cell next to a pad (`Router._ends` empty): the items that
    hold the lattice cells around that pad, most cells first, and one sentence naming the pad and the
    rule each holds them by (clearance, or a keep-away). Refutation round 1, defect 6: the move said
    "no free cell" and named nothing, while a 3 mm `keep_clear_of` against the IC's own FB pin held
    every cell around its SW pin."""
    from .route_geom import hull_dist2

    count: dict[int, int] = {}
    need_of: dict[int, float] = {}
    stuck: list[str] = []
    for t in terms:
        if not _is_pad(t):
            continue
        p = t.item.at()
        # Only the layers the pad is on: a pad's stub starts on its own copper (an SMD pad on F.Cu has no B.Cu
        # start, which the search never offers it either; decision 2 gave the switch node B.Cu).
        if r._ends(p, only=tuple(t.layers), pad=t.item):
            continue
        stuck.append(t.owner)
        for L in r.layers:
            if L not in t.layers:
                continue
            sl = r.slack[L]
            half = r.nc.width_on(L) / 2.0
            for (ix, iy) in r.lat.near(p, rings=3):
                x, y = r.lat.pt(ix, iy)
                rule = r.nc.rule
                for i in scene.query(L, (x, y, x, y), sl.pad):
                    it = scene.items[i]
                    if it.kind in ("lane", "edge") or L not in it.layers or it.copper is None:
                        continue
                    if i in r.ignore:
                        continue
                    if it.net == r.nc.net:
                        # The net's own copper holds a cell only where the junction rule makes it foreign
                        # (`Slack.nearest`): a path's copper outside its station pads (decision 2 let buck's SW
                        # path take a route that walls in its off-path branch at the branch's own pad).
                        if rule is None or rule.in_allowed((x, y)) or not rule.foreign(it):
                            continue
                        dd = min((math.sqrt(hull_dist2(((x, y),), sh.pts)) - sh.r - rule.clearance for sh in sl._foreign_parts(i, it)), default=math.inf)
                        if dd < half:
                            count[it.id] = count.get(it.id, 0) + 1
                            need_of[it.id] = rule.clearance
                        continue
                    need = sl.need(it.net)
                    if math.sqrt(hull_dist2(((x, y),), it.copper.pts)) - it.copper.r - need < half:
                        count[it.id] = count.get(it.id, 0) + 1
                        need_of[it.id] = need
    if not stuck:
        return [], ""
    ranked = sorted(count.items(), key=lambda kv: (-kv[1], kv[0]))[:8]
    rules = _held_by(scene, r, terms, [i for i, _n in ranked[:3]])
    held = f"No free cell next to {', '.join(stuck)}" + (f": held by {rules}" if rules else "")
    return ranked, held


def _corridor_blockers(scene, r, terms) -> tuple[list[tuple[int, int]], str]:
    """For a link whose search was walled in by the lattice (no leg judged illegal, no pad stuck): the
    items that hold the cells between its two ends (their box grown by 1 mm), most cells first, read
    off `Slack.nearest` (what sets each blocked cell's slack), and the rule each holds them by."""
    count: dict[int, int] = {}
    edge = 0
    (ax, ay), (bx, by) = terms[0].item.at(), terms[1].item.at()
    x0, x1 = min(ax, bx) - 1.0, max(ax, bx) + 1.0
    y0, y1 = min(ay, by) - 1.0, max(ay, by) + 1.0
    lat = r.lat
    i0, j0 = lat.cell((x0, y0))
    i1, j1 = lat.cell((x1, y1))
    for L in r.layers:
        sl = r.slack[L]
        half = r.nc.width_on(L) / 2.0
        for ix in range(max(0, i0), min(lat.nx - 1, i1) + 1):
            for iy in range(max(0, j0), min(lat.ny - 1, j1) + 1):
                x, y = lat.pt(ix, iy)
                d, who = sl.nearest(x, y)
                if d >= half:
                    continue
                if who < 0:
                    edge += 1
                elif who not in r.ignore:
                    count[who] = count.get(who, 0) + 1
    ranked = sorted(count.items(), key=lambda kv: (-kv[1], kv[0]))[:8]
    rules = _held_by(scene, r, terms, [i for i, _n in ranked[:3]])
    if not ranked and not edge:
        return [], ""
    held = "The cells between the two ends are held" + (f" by {rules}" if rules else "") + (" and by the board edge" if edge and rules else (" by the board edge" if edge else ""))
    return ranked, held


MEASURE_STEP_MM = 0.1
"""The lattice `lift_blockers` searches again on when the router's own (`route_cost.lattice_step`: 0.254 mm on buck and
c3_usb, 0.1778 on node) finds nothing: a multiple of the board grid (docs/direction.md §5d), so a route found there is
0/45/90 copper on the grid the parts sit on. Measured 2026-10-20 (verify/r5-router/fine-c3.out, node-vbus.out): c3_usb's
EN with USB_DN lifted has no route at 0.254 mm and a 5.84 mm F.Cu route at 0.1 (it runs at y 12.8, between U1.12 above
and U1.11 below; 491 cells, 0.3 s); node's USB_DN with VBUS lifted runs out of 200 000 cells at 0.1778 mm and finds a
53.32 mm F.Cu route at 0.1 in 652 050 (17.1 s). At 0.05 the same two take 2604 and 2 627 176 cells."""

MEASURE_BUDGET = 1_000_000
"""The cells one search at `MEASURE_STEP_MM` may expand: node's VBUS case needs 652 050."""

LIFT_FIRST_BUDGET = 50_000
"""The cells the search of the board as written (nothing lifted) may expand on the router's own lattice, before the
finer one: the link the router failed is searched again on the board as written, and a route there is found quickly or
not at all on the measured cases (verify/r5-router/lift-*.out)."""

LIFT_POOL = 3_000_000
"""The cells every search for one failed link may expand together (buck's VIN, measured 2026-10-20: 25 s for each
unit's search at 0.254 mm and 150 s at 0.1, under the round's load; verify/r5-router/buck-units.out). A candidate is
searched only once the flood says its lifting joins the two ends (`lift_blockers`), so the pool goes on routes that
exist; a candidate whose search runs out of it is said to be unproven."""


def _unit_of(it, net: str, rule, ends: frozenset[str]):
    """The unit an item is lifted with (`lift_blockers`), or None for what is never lifted: a foreign net's copper
    (every track and via of it), the net's own copper the junction rule makes foreign, one rule area, one part's pads
    and drills. A part the link ends on is not lifted: its pads are the link's ends."""
    if it.kind in ("track", "via"):
        if it.net == net:
            return ("own", net) if rule is not None and rule.foreign(it) else None
        return ("net", it.net) if it.net else ("item", it.owner)
    if it.kind in ("pad", "hole"):
        if it.net == net and (rule is None or not rule.foreign(it)):
            return None
        ref = it.owner.split(" ")[0].split(".")[0]
        return None if ref in ends else ("part", ref)
    if it.kind == "keepout":
        return ("keepout", it.owner)
    return None


def _where(it) -> str:
    """` from (x,y) to (x,y)` for a track, ` at (x,y)` for a via, "" for anything else: which of a net's items it is."""
    if it.kind == "track" and it.copper is not None and len(it.copper.pts) == 2:
        (ax, ay), (bx, by) = it.copper.pts
        return f" from ({ax:g},{ay:g}) to ({bx:g},{by:g})"
    if it.kind == "via":
        x, y = it.at()
        return f" at ({x:g},{y:g})"
    return ""


def _an(mm: float) -> str:
    """`a` or `an` before a length said aloud: an 8.2, an 11.17, an 18, an 80.5 mm route; a 7.34 mm one."""
    n = int(mm)
    while n >= 1000:
        n //= 1000
    return "an" if n in (8, 11, 18) or 80 <= n < 90 or 800 <= n < 900 else "a"


def _unit_text(key) -> str:
    kind, name = key
    return {"own": f"{name}'s own copper the junction rule holds", "net": f"{name}'s copper", "part": f"{name}'s pads", "keepout": f"rule area {name}"}.get(kind, str(name))


def _entry_cells(r, p, layers, pad) -> set:
    """The lattice cells a terminal reaches by a legal stub (`Router._ends`), the pad-neck stubs included where the
    link may use them (`Router.link`'s second search): the cells a search from it starts at, or ends on."""
    got = set(r._ends(p, layers, pad))
    if r.nc.link and pad is not None and r._narrow_pad(pad, None):
        was = r.allow_neck
        r.allow_neck = True
        try:
            got |= set(r._ends(p, layers, pad))
        finally:
            r.allow_neck = was
    return got


def _via_holders(r, at, L2) -> tuple[int, ...]:
    """What refuses a single via at `at` from the cell's layer to `L2` (`Router.via_legal`, and the cell on `L2`), every
    item of it by id (-1 for what lifting no item frees: an SMD pad of the net, a part's lane)."""
    from .route_scene import ADVISORY, antipad_clash, clashes

    ix, iy = r.lat.cell(at)
    if not r.cell_free(L2, ix, iy):
        return r.slack[L2].holders(at[0], at[1], r.nc.width_on(L2) / 2.0)
    nc = r.nc
    piece = via_piece(nc.net, "route", qp(at), nc.via_dia, nc.via_drill)
    out = {c.item.id for c in clashes(r.scene, [piece], nc.net, ignore=r.ignore) if c.rule not in ADVISORY}
    if not r._via_legal(qp(at))[0] and not out:
        anti = antipad_clash(r.scene, qp(at), nc.via_dia, nc.net, ignore=r.ignore)
        if anti is not None:
            out.add(anti.item.id)
        elif r.junction is not None:
            hit = r.junction.clashes(r.scene, [piece], ignore=r.ignore)
            out.add(hit if hit is not None else -1)
        else:
            out.add(-1)
    return tuple(sorted(out))


def _flood(r, seeds, reached: set | None = None) -> set:
    """Every lattice cell (ix, iy, layer) a link reaches from `seeds` on router `r`'s lattice, counting neither the bends
    nor the via count (a via is one barrel where `via_legal` allows it): a superset of what any of its searches reaches,
    so a cell outside it is one no search of that router can reach. With `reached`, the flood grows that set (whose
    cells are not expanded again) and returns it."""
    from .route_cost import DIRS

    seen = set() if reached is None else reached
    lat = r.lat
    nx, ny = lat.nx, lat.ny
    stack = [k for k in seeds if k not in seen]
    seen.update(stack)
    cell_free, banned = r.cell_free, r.banned
    vias = r.via_cap > 0
    while stack:
        ix, iy, L = stack.pop()
        for dx, dy in DIRS:
            jx, jy = ix + dx, iy + dy
            if not (0 <= jx < nx and 0 <= jy < ny):
                continue
            k = (jx, jy, L)
            if k in seen or (L, jx, jy) in banned or not cell_free(L, jx, jy):
                continue
            seen.add(k)
            stack.append(k)
        if vias:
            for L2 in r.layers:
                k = (ix, iy, L2)
                if L2 == L or k in seen or (L2, ix, iy) in banned or not cell_free(L2, ix, iy) or not r.via_legal(lat.pt(ix, iy)):
                    continue
                seen.add(k)
                stack.append(k)
    return seen


def _hfield(r, region: set, goal: set) -> dict:
    """{cell of `region`: its least lattice distance to a `goal` cell}, moving as `_flood` does (a via costs nothing): a
    lower bound on any search's cost from that cell, which `Router.hfield` uses as the search's estimate, so a search
    for a route the flood has shown runs along it (r5b's box: GND round the lifted north wall took 912 474 cells with the
    straight estimate, which the walls of the box trap)."""
    import heapq

    from .route_cost import DIRS, SQ2

    lat = r.lat
    nx, ny = lat.nx, lat.ny
    dist: dict = {}
    pq = [(0.0, k) for k in sorted(goal & region)]
    for _d, k in pq:
        dist[k] = 0.0
    heapq.heapify(pq)
    steps = [r.step * SQ2 if (dx and dy) else r.step for dx, dy in DIRS]
    while pq:
        d, k = heapq.heappop(pq)
        if d > dist.get(k, math.inf):
            continue
        ix, iy, L = k
        for di, (dx, dy) in enumerate(DIRS):
            jx, jy = ix + dx, iy + dy
            if not (0 <= jx < nx and 0 <= jy < ny):
                continue
            k2 = (jx, jy, L)
            if k2 in region and d + steps[di] < dist.get(k2, math.inf):
                dist[k2] = d + steps[di]
                heapq.heappush(pq, (d + steps[di], k2))
        for L2 in r.layers:
            k2 = (ix, iy, L2)
            if L2 != L and k2 in region and d < dist.get(k2, math.inf):
                dist[k2] = d
                heapq.heappush(pq, (d, k2))
    return dist


def _border(r, reached: set) -> dict:
    """{a cell next to the flood that it does not reach: every item holding it, by id}: for a lattice neighbour on the
    same layer, what holds the cell (`Slack.holders`); for the same point on another layer, what refuses the via there
    (`_via_holders`). A cell of one of the net's own pads (the grid rule) or one the search banned is held by -1."""
    from .route_cost import DIRS

    out: dict = {}
    lat = r.lat
    nx, ny = lat.nx, lat.ny
    for (ix, iy, L) in reached:
        for dx, dy in DIRS:
            jx, jy = ix + dx, iy + dy
            k = (jx, jy, L)
            if not (0 <= jx < nx and 0 <= jy < ny) or k in reached or k in out:
                continue
            if (jx, jy) in r.pad_cells[L] or (L, jx, jy) in r.banned:
                out[k] = (-1,)
                continue
            x, y = lat.pt(jx, jy)
            out[k] = r.slack[L].holders(x, y, r.nc.width_on(L) / 2.0)
        if r.via_cap > 0:
            for L2 in r.layers:
                k = ("via", ix, iy, L2)
                if L2 == L or (ix, iy, L2) in reached or k in out:
                    continue
                out[k] = (-1,) if (L2, ix, iy) in r.banned or (ix, iy) in r.pad_cells[L2] else _via_holders(r, lat.pt(ix, iy), L2)
    return out


def _near_ends(sc, pads, reach_mm: float) -> set:
    """Every item within `reach_mm` of either end pad's copper: what any stub from either end can meet (a stub runs from
    the pad's centre to a cell within three lattice rings, or through one of the pad's exits)."""
    from .route_geom import hull_dist2

    out = set()
    for pad in pads:
        x0, y0, x1, y1 = pad.box()
        for L in pad.layers:
            for i in sc.query(L, (x0, y0, x1, y1), reach_mm):
                it = sc.items[i]
                if it.id == pad.id:
                    continue
                for sh in (it.copper, it.hole):
                    if sh is not None and math.sqrt(hull_dist2(pad.copper.pts, sh.pts)) - sh.r - pad.copper.r <= reach_mm:
                        out.add(i)
                        break
    return out


def lift_blockers(design, out: RouteOut) -> None:
    """What is really in the way of each failed link, measured on the board as written (`out.final`): every object
    whose lifting alone opens a route the router itself accepts, at the same numbers and rules (docs/direction.md §7b:
    the object in the way). r5b refute: round 5's first cut lifted the six units holding the most lattice cells round
    the two ends' box, and a wall it never lifted opened the route (J2 boxed in by four rule areas, any one of which
    lifted routes both nets; the facts named one or two).

    For each lattice (the router's, then `MEASURE_STEP_MM`): the cells the link reaches from its first end are flooded
    (`_flood`: a superset of what any search reaches); every cell next to that flood which **one** object alone holds
    (`_border`), every object by either end (`_near_ends`, the stubs') and every object that alone refuses a direct path
    is a candidate, and no other object can open a route alone — a route opened by lifting X leaves the flood through a
    cell X alone holds, or through a stub or direct path X alone refuses. Each candidate is decided: the flood grown
    with it lifted (`_flood` from the cells it alone held) reaching a cell the far end is reached from, and then a search
    of the router that failed the link (`Router.link`) for the route itself; a direct path X alone refused is tried as
    such. The names are each opening object's line (`_source_of`). Only when no object opens alone are units tried the
    same way (`_unit_of`: a net's copper, a part's pads, ...), the candidates the cells one unit's items alone hold, and
    a unit's names are its items the opened route comes within clearance of (`route_scene.clashes`).

    Measured only for a link between two pads (a via's or a core line's end is not re-found on the written board); a
    link the written board already routes is said so and nothing is lifted. The searches for the routes share a pool
    (`LIFT_POOL`); a candidate whose flood joins the ends and whose search runs out of it is said so (`spent`)."""
    from .route_scene import ADVISORY, clashes

    sc = out.final
    if sc is None:
        return
    spent_log = out.stats.setdefault("lift", [])
    for k, f in enumerate(out.failed):
        c_lift = time.process_time()
        if f.ends != ("pad", "pad") or f.nc is None or len(f.term_layers) != 2 or not f.term_layers[0] or not f.term_layers[1]:
            continue
        if f.nc.via_count_max is not None and f.vias_left is None:
            continue
        pads = []
        for owner, at in ((f.a, f.at_a), (f.b, f.at_b)):
            got = [it for it in sc.items if it.kind == "pad" and it.owner == owner and it.copper is not None and qp(it.at()) == qp(at)]
            pads.append(got[0] if got else None)
        if None in pads:
            continue
        pa, pb = pads
        la, lb = f.term_layers
        exempt = frozenset(x for x in f.refs if x)

        router_step = lattice_step(sc.stack)
        fine = MEASURE_STEP_MM if MEASURE_STEP_MM < router_step else None
        steps = (router_step,) + ((fine,) if fine is not None else ())
        pool = [LIFT_POOL]

        def router(ignore: frozenset[int], step: float | None, budget: int | None = None):
            return Router(sc, f.nc, f.layers, ignore=ignore, exempt=exempt, vias_left=f.vias_left, step=step, budget=budget)

        tier = ["object"]

        def search(ignore: frozenset[int], step: float | None, hfield: dict | None = None):
            """(runs, router) on the router's lattice (`step` None) or on `step`, from the pool. With something lifted the
            flood has already joined the ends, and the search is led by its distances (`hfield`, `_hfield`) at the
            router's own budget (`BUDGET`) on its lattice; a unit (lifted only when no object opens alone) is searched at
            `LIFT_FIRST_BUDGET` on each lattice (buck's VIN: the SW copper's search, joined by the flood through a single
            via where VIN's two-via group has no room, spent 1.2 M cells of 2.25 M)."""
            if tier[0] == "unit":
                budget = min(LIFT_FIRST_BUDGET, pool[0])
            else:
                budget = min((LIFT_FIRST_BUDGET if not ignore else BUDGET) if step is None else MEASURE_BUDGET, pool[0])
            r = router(ignore, step, budget)
            r.hfield = hfield
            runs = r.link(pa.at(), pb.at(), la=la, lb=lb, pa=pa, pb=pb) if budget > 0 else None
            pool[0] = max(0, pool[0] - r.expanded)
            return runs, r

        def route_of(runs, r, st, kind: str, name: str, names: tuple) -> Opened:
            pieces = _runs_to_pieces(f.net, f.nc, runs, r.groups, necks=r.necks)
            segs = [p for p in pieces if p.kind == "seg"]
            return Opened(name, names, round(sum(math.dist(p.a, p.b) for p in segs), 2), tuple(L for L in sc.layers if any(p.layer == L for p in segs)), sum(1 for p in pieces if p.kind == "via"), st, kind)

        runs, r0 = search(frozenset(), None)
        st0, rr = router_step, r0
        if runs is None and fine is not None:
            runs, rr = search(frozenset(), fine)
            st0 = fine
        if runs is not None:
            route = route_of(runs, rr, st0, "", "", ())
            out.failed[k] = replace(f, lift=Lift((), (), open_as_written=True, steps=steps, written_step=st0, written=route))
            spent_log.append({"net": f.net, "a": f.a, "b": f.b, "open_as_written": True, "cpu_s": round(time.process_time() - c_lift, 3)})
            continue

        rule = f.nc.rule
        ends = frozenset(o.split(".")[0] for o in (f.a, f.b))

        def liftable(i: int) -> bool:
            return i >= 0 and _unit_of(sc.items[i], f.net, rule, ends) is not None

        # What may open the link alone, on each lattice: the objects one alone holds a cell next to the flood, the
        # objects by either end, the objects that alone refuse a direct path.
        from .constraints import PAD_NECK_MAX_MM

        views = []
        joined: list[float] = []
        for st in steps:
            r = router(frozenset(), None if st == router_step else st)
            entries = _entry_cells(r, pa.at(), la, pa)
            reach = _flood(r, entries)
            exits = _entry_cells(r, pb.at(), lb, pb)
            if reach & exits:
                joined.append(st)  # the lattice joins the ends as written: the searches failed within the link's rules
                continue
            views.append((st, r, reach, _border(r, reach), entries, exits))
        # What a stub from either end can meet (`Router._ends`), measured from the pad's copper. A stub ends on a cell within
        # three lattice rings of the pad's centre, four rings of the pad's edge on an axis (`_axis_stubs`), two rings past
        # an exit (half the track and the clearance owed the footprint past the edge) or past a pad neck
        # (`PAD_NECK_MAX_MM`); an item it meets lies within half the track and what that item is owed of it. So: a neck,
        # eight lattice steps, the track's width and twice the most any item may be owed (the widest clearance or
        # keep-away the net has, a drill's) of the pad's copper.
        width = max(f.nc.width_on(L) for L in f.layers)
        owed = max([f.nc.clearance_mm, sc.table.hole_to_copper(), *(sc.table.between(f.net, n)[0] for n in {it.net for it in sc.items})])
        stub_mm = PAD_NECK_MAX_MM + 8 * router_step + width + 2 * owed
        near_a, near_b = _near_ends(sc, (pa,), stub_mm), _near_ends(sc, (pb,), stub_mm)
        by_ends = {i for i in near_a | near_b if liftable(i)}
        direct: dict[int, list] = {}
        if qp(pa.at()) != qp(pb.at()):
            for L in tuple(L for L in f.layers if L in la and L in lb):
                for _c, pts in r0._direct(pa.at(), pb.at(), pa, pb, L):
                    ps = [seg_piece(f.net, "route", L, x, y, f.nc.width_on(L)) for x, y in zip(pts, pts[1:]) if qp(x) != qp(y)]
                    hard = {c.item.id for c in clashes(sc, ps, f.net, ignore=frozenset()) if c.rule not in ADVISORY}
                    if len(hard) == 1 and liftable(next(iter(hard))):
                        direct.setdefault(next(iter(hard)), []).append((L, pts))
        cand: set[int] = set(by_ends) | set(direct)
        for _st, _r, _reach, border, _e, _x in views:
            cand |= {h[0] for h in border.values() if len(h) == 1 and liftable(h[0])}

        def decide(ids: frozenset[int], key) -> tuple:
            """(the route, the lattice) lifting `ids` opens, else (None, a reason it is unproven or None)."""
            unproven = None
            sa, sb = bool(ids & near_a), bool(ids & near_b)  # a lifted object a stub can meet: that end's cells are found again
            for st, _r, reach, border, entries, exits in views:
                rx = router(ids, None if st == router_step else st)
                seeds = [c for c, h in border.items() if h and -1 not in h and set(h) <= ids]
                grow = set(reach)
                fresh = set()
                for c in seeds:
                    if c[0] == "via":
                        _v, ix, iy, L2 = c
                        if rx.cell_free(L2, ix, iy) and rx.via_legal(rx.lat.pt(ix, iy)):
                            fresh.add((ix, iy, L2))
                    elif rx.cell_free(c[2], c[0], c[1]):
                        fresh.add(c)
                if sa:
                    fresh |= _entry_cells(rx, pa.at(), la, pa) - grow
                grow = _flood(rx, fresh, grow)
                goal = _entry_cells(rx, pb.at(), lb, pb) if sb else exits
                if not (grow & goal):
                    continue  # proven: the far end is not reached on this lattice with `ids` lifted
                runs, r = search(ids, None if st == router_step else st, _hfield(rx, grow, goal))
                if runs is not None:
                    return (runs, r, st), None
                full = LIFT_FIRST_BUDGET if tier[0] == "unit" else (BUDGET if st == router_step else MEASURE_BUDGET)
                unproven = "searched" if r.exhausted or r.budget < full else unproven
            if key in direct:
                rx = router(ids, None)
                for L, pts in direct[key]:
                    if short_legs(pts) == 0 and rx.legal(L, pts):
                        return ([(L, tuple(pts))], rx, router_step), None
            return None, unproven

        order = sorted(cand, key=lambda i: (-sum(1 for v in views for h in v[3].values() if h == (i,)), i))
        opened: list[Opened] = []
        spent: list[str] = []
        names_of = {i: _source_of(design, sc.items[i], f.net) + _where(sc.items[i]) for i in order}
        for i in order:
            got, why = decide(frozenset({i}), i)
            if got is not None:
                runs, r, st = got
                opened.append(route_of(runs, r, st, "object", names_of[i], (names_of[i],)))
            elif why:
                spent.append(names_of[i])
        lifted = tuple(dict.fromkeys(names_of[i] for i in order))
        units_tried: tuple = ()
        if not opened:
            tier[0] = "unit"
            # No object opens the link alone: the units (a net's copper, a part's pads, ...) whose items alone hold a
            # cell next to the flood, or lie by either end, each lifted whole.
            ukeys: set = set()
            for v in views:
                for h in v[3].values():
                    if not h or -1 in h:
                        continue
                    us = {_unit_of(sc.items[i], f.net, rule, ends) for i in h}
                    if len(us) == 1 and None not in us:
                        ukeys |= us
            ukeys |= {_unit_of(sc.items[i], f.net, rule, ends) for i in cand}
            ukeys.discard(None)
            ids_of = {u: frozenset(it.id for it in sc.items if _unit_of(it, f.net, rule, ends) == u) for u in ukeys}
            ukeys = {u for u in ukeys if len(ids_of[u]) > 1}  # a unit of one item was lifted above
            units_tried = tuple(_unit_text(u) for u in sorted(ukeys))
            for u in sorted(ukeys):
                got, why = decide(ids_of[u], None)
                if got is None:
                    if why:
                        spent.append(_unit_text(u))
                    continue
                runs, r, st = got
                pieces = _runs_to_pieces(f.net, f.nc, runs, r.groups, necks=r.necks)
                ids = ids_of[u]
                hit = {c.item.id for c in clashes(sc, pieces, f.net) if c.rule not in ADVISORY and c.item.id in ids}
                if u[0] == "own":
                    skip = frozenset(it.id for it in sc.items if it.id not in ids)
                    while len(hit) < len(ids):
                        got_id = rule.clashes(sc, pieces, ignore=skip | hit)
                        if got_id is None:
                            break
                        hit.add(got_id)
                names = tuple(dict.fromkeys(_source_of(design, sc.items[i], f.net) + _where(sc.items[i]) for i in sorted(hit))) or (_unit_text(u),)
                opened.append(route_of(runs, r, st, "unit", _unit_text(u), names))
        out.failed[k] = replace(f, lift=Lift(lifted, tuple(opened), steps=steps, budget=LIFT_POOL, spent=tuple(spent), units=units_tried, joined=tuple(joined)))
        spent_log.append({"net": f.net, "a": f.a, "b": f.b, "lifted": len(lifted), "units": len(units_tried), "opened": len(opened), "unproven": len(spent),
                          "joined": list(joined), "cells": LIFT_POOL - pool[0], "cpu_s": round(time.process_time() - c_lift, 3)})


def _station_of_same_path(cs, net: str, terms, pad: str) -> str | None:
    """`station U1.VIN of Path line 69, not an end of this link` when `pad` is a station pad of the Path whose link
    joins `terms` (postfix B6: buck's U1.3, Path line 69's last station, was labelled "off-path copper")."""
    if cs is None:
        return None
    c = cs.by_net(net)
    ends = {t.owner for t in terms}
    for p in c.paths if c is not None else ():
        if not any(set(lk.a) & ends and set(lk.b) & ends for lk in p.links if not lk.lead):
            continue
        for written, st in zip(p.written, p.stations):
            if pad in st:
                return f"station {written} of Path line {p.line}, not an end of this link"
    return None


def _held_by(scene, r, terms, ids, *, keep_only: bool = False) -> str:
    """`U1.4 [FB] at 3 mm (keep_clear_of SW on NetReq line 58, ...)` for each item id, the rule it is
    held by; with `keep_only`, only the items a keep-away (not the clearance) holds. When a keep-away
    holds a pad of a part the link's own pad is on, no Place() edit opens it, and the sentence says so."""
    rules = []
    both = []
    cs = getattr(scene.table, "cs", None)
    mine = {t.owner.split(".")[0] for t in terms if _is_pad(t)}
    for iid in ids:
        it = scene.items[iid]
        if it.net == r.nc.net and r.nc.rule is not None:
            if not keep_only:
                lk = getattr(it, "link", "") or ""
                st = _station_of_same_path(cs, r.nc.net, terms, it.owner) if not lk else None
                what = "link " + lk if lk and not lk.startswith("@") else (st or "off-path copper")
                rules.append(f"{it.owner} [{it.net}, {what}] at {r.nc.rule.clearance:g} mm (the junction rule: a path's copper meets the rest of its net only inside its station pads)")
            continue
        mm, why = scene.table.between(r.nc.net, it.net)
        keep = False
        if "keep-away" in why and cs is not None:
            keep = True
            # Name the line the keep-away came from.
            for a, b in ((it.net, r.nc.net), (r.nc.net, it.net)):
                c = cs.by_net(a)
                k = next((k for k in (c.keep_away if c is not None else ()) if k.other == b), None)
                if k is not None and c.line:
                    why = f"keep_clear_of {b} on NetReq line {c.line}, {why}"
                    ref = it.owner.split(".")[0]
                    if it.kind == "pad" and ref in mine:
                        both.append((ref, c.line, k.mm))
                    break
        if keep_only and not keep:
            continue
        rules.append(f"{it.owner} [{it.net}] at {mm:g} mm ({why})")
    text = "; ".join(dict.fromkeys(rules))
    for ref, line, mm in dict.fromkeys(both):
        text += f". {ref} carries both nets, so the cells next to its own pad are held by its own pad at {mm:g} mm (keep_clear_mm on NetReq line {line})"
    return text


def _kind(t) -> str:
    return "via" if isinstance(t, ViaTerminal) else "end" if isinstance(t, EndTerminal) else "pad"


def _through_net(cs, net: str) -> bool:
    """Does `net` have a path through a one-pad station (`Constraint.through_paths`, r3-grid)? Its links are stamped
    and kept apart outside their stations by the junction rule, as a fielded net's are."""
    c = cs.by_net(net) if cs is not None and hasattr(cs, "by_net") else None
    return bool(c is not None and c.through_paths())


def link_physics(scene, cs, net: str, nc: NetCost, layers: tuple, lk, fielded: bool, *, also: tuple = ()) -> tuple[NetCost, tuple[str, ...]]:
    """(the cost one link is searched at, the layers it may use): the link's own numbers when it is a
    path's (`link_nc`), with its junction rule on a net whose paths carry a field or kind or run through a one-pad
    station (`_through_net`), the "through, not past" rule on another path's link (`through_rule`), else the
    net's. `also` adds pads where the copper being laid may end (a tee's station, `junction_rule`). One function,
    so the batch (`route_nets`) and `pcbc tool route` search a link alike."""
    lnc = link_nc(nc, lk) if lk is not None else nc
    if fielded or _through_net(cs, net):
        from .route_scene import junction_rule

        lnc = replace(lnc, rule=junction_rule(scene, cs, net, lk, lnc, also=also))
    elif lk is not None:
        lnc = replace(lnc, rule=through_rule(scene, cs, net, lk, lnc))
    llayers = route_layers(scene, lnc) if lk is not None else layers
    return lnc, llayers


def link_pieces(net: str, lnc: NetCost, runs, r, lk, fielded: bool, *, cs=None, routing: bool = False) -> list[Piece]:
    """A routed link's runs as pieces (`_runs_to_pieces`), stamped with the link key on a fielded net or a through
    path's (`_through_net`; `cs` the compiled constraints). With `routing` (the batch, while the net is routed) every
    path link carries its key, which `through_rule` reads; `route_nets` takes the key off an unfielded, non-through
    net's copper when it is done."""
    keyed = lk is not None and (routing or fielded or _through_net(cs, net))
    return _runs_to_pieces(net, lnc, runs, r.groups, link=(lk.key if keyed else ""), necks=r.necks)


def link_failure(scene, net: str, terms, find, i: int, j: int, r, reachable: bool, lnc: NetCost, llayers: tuple, lk, *, ends=None, vias_left=None) -> Failed:
    """The `Failed` record of one link whose search found no path: what the search hit most, and why
    (the escape, corridor and keep-away facts). `find` is the net's union-find over `terms`; `ends` the two
    terminals searched between when they are not `terms[i]` and `terms[j]` (a tee's point and its far station);
    `vias_left` the vias the link had left (None: the net sets no via count), which `lift_blockers` searches with. What
    holds the lattice between the two ends goes in `corridor`, not `why`: `move_lines` says it only when `lift_blockers`
    measured no cause."""
    ta, tb = ends if ends is not None else (terms[i], terms[j])
    why = "" if reachable else f"no layer both {ta.owner} and {tb.owner} are on is open to {net} ({', '.join(llayers) or 'none'})"
    corridor = ""
    pads = tuple(tuple(sorted(t.owner for k, t in enumerate(terms) if _is_pad(t) and find(k) == find(x))) for x in (i, j))
    hits = sorted(r.last_hits.items(), key=lambda kv: (-kv[1], kv[0]))[:8]
    if reachable and not hits:
        # The search never left a pad: name what holds every cell around it, and the rule.
        hits, held = _escape_blockers(scene, r, (ta, tb))
        if held:
            why = held
        if not hits:
            # It left them and was walled in by the lattice alone (no leg it tried was judged
            # illegal): name what holds the cells between the two ends. Refutation round 2: an
            # off-path branch walled in by its own net's path copper was told "nothing near them
            # holds a cell".
            hits, held = _corridor_blockers(scene, r, (ta, tb))
            if held:
                corridor = held
    elif reachable:
        # A blocker held by a keep-away rather than the clearance: say which line holds it.
        kept = _held_by(scene, r, (ta, tb), [i for i, _n in hits[:3]], keep_only=True)
        if kept:
            why = "Held by " + kept
        if lnc.rule is not None:
            # The legs the search tried were refused by other items (`hits`), and the lattice may
            # also be walled by the net's own path copper, which no leg is refused by (the
            # junction rule holds the cells, `Slack`): name that copper too, or the error blames
            # only what the vias met (decision 2 let a switch node's branch try B.Cu).
            ch, _held = _corridor_blockers(scene, r, (ta, tb))
            own = [(i, n) for i, n in ch if scene.items[i].net == net]
            if own:
                hits = sorted(dict(hits + own).items(), key=lambda kv: (-kv[1], kv[0]))[:8]
                rule_text = _held_by(scene, r, (ta, tb), [i for i, _n in own[:3]])
                corridor = "The cells between the two ends are held by " + rule_text
    # Postfix B13: when the pad-neck limit is what stops the link, say so with the room each exit has.
    if reachable and getattr(r, "neck_facts", None):
        why = (why + "; " if why else "") + "; ".join(r.neck_facts)
    return Failed(
        net, ta.owner, tb.owner, ta.item.at(), tb.item.at(), llayers, hits, why,
        tuple(x for x in (ta.ref, tb.ref) if x), (_kind(ta), _kind(tb)), pads, nc=lnc, link=lk, corridor=corridor,
        term_layers=(tuple(L for L in llayers if L in ta.layers), tuple(L for L in llayers if L in tb.layers)), vias_left=vias_left,
    )


def route_nets(design, job, scene, *, name: str, out: RouteOut, order: list[str] | None = None, how: str = ORDER, core_tracks=(), first: tuple = ()) -> list[Piece]:
    """Every open net, in `net_order`, link by link. Pieces join the scene as they are made. The nets in `first`
    (`route_stage`'s promotion rounds) are laid before the pairs and every other net, in that order; a pair with a
    member among them is linked as two nets."""
    from .route_scene import net_open

    cs = job.constraints
    # `NetReq(autoroute=False)` is not "leave it alone": every preset that sets it (switch_node,
    # analog) is a *sensitive* net that the old plan routed first on its own layers
    # (`compile._sensitive_groups`); its constraint (`vias=False`, one layer) is what the router
    # honours. So every net with two pads is routed.
    nets = sorted({it.net for it in scene.items if it.kind == "pad" and it.net})
    todo = [n for n in nets if len({(it.owner, it.block) for it in scene.pads_of(n)}) >= 2 and (net_open(scene, n) or free_core_ends(scene, n, core_tracks))]
    order = order if order is not None else net_order(scene, todo, cs, how=how, constrained=constrained_nets(job, design))
    lead = [n for n in first if n in order]
    order = lead + [n for n in order if n not in lead]
    out.order = list(order)
    from . import progress

    net_cpu: dict[str, float] = out.stats.setdefault("cpu_nets", {})
    link_cpu: list[dict] = out.stats.setdefault("link_cpu", [])
    made: list[Piece] = []

    # A current Path's station pad with one exit keeps it, and a place for its link's via past it, until its own
    # net is routed: the pairs and the nets before it route round that room (`exit_keepouts`; a hop leaves it too,
    # `patterns.hop`). Measured 2026-10-18 on c3_usb and node: `USB_DP`, `USB_DN` and `CC2` took the one exit of
    # `J1.B4A9`, a `VBUS` tee's lead pad, before `VBUS` was routed.
    # Round 3: every other pad's one way out is kept from the copper laid as one object before it — the pairs, and a
    # tee (its trunk and leads sweep a connector's pad field) — but not from a net's ordinary links: on buck the kept
    # exits of EN and FB pads sent SW's links round them (its detour 1.56 -> 2.04, and SW left with no way out of U1.2
    # on the edited board of `test_native_refuted`). `pad_kept` holds those items off the board between the pairs and
    # each tee.
    kept: dict[str, list[int]] = {}
    pad_kept: dict[str, list] = {}
    # A pair with a member laid first this round (`first`) is linked as two nets, and its pads' exits are kept like any
    # other net's (round 4: node's `USB_DP` laid first sealed `J1.A7` of `USB_DN` between its J1.A6 -> J1.B6 jumper and
    # its feed to U3.6, with `USB_DN`'s exits not kept because the pair was to route as one object).
    paired = {n for pr in pair_nets(job) if not set(pr) & set(lead) for n in pr}
    split = frozenset(n for pr in pair_nets(job) if set(pr) & set(lead) for n in pr if n not in lead)
    for it in scene.add(exit_keepouts(scene, cs, nets=frozenset(n for n in order if n not in paired), every_room=split)):
        kept.setdefault(it.net, []).append(it.id)

    def pairs_now() -> None:
        """The pairs, then the other nets' pads' kept exits off the board (they bind the pairs and the tees only)."""
        progress.note("route: router", "differential pairs")
        c_pairs = time.process_time()
        made.extend(route_pairs(design, job, scene, out=out, skip=frozenset(lead)))
        if out.stats.get("pairs"):
            net_cpu["(pairs)"] = round(time.process_time() - c_pairs, 3)
        for k_net in list(kept):
            mine = [it for it in scene.items if it.id in set(kept[k_net]) and it.owner.endswith(f"({PAD_KEPT})")]
            if mine:
                pad_kept[k_net] = mine
                scene.retire([it.id for it in mine])
                kept[k_net] = [x for x in kept[k_net] if x not in {it.id for it in mine}]

    if not lead:
        pairs_now()
    for n_net, net in enumerate(order):
        if lead and n_net == len(lead):
            pairs_now()
        fielded = bool(hasattr(cs, "fielded") and cs.fielded(net))
        if net in kept:
            scene.retire(kept.pop(net))
        pad_kept.pop(net, None)
        c_net = time.process_time()
        nc = net_cost(cs, net)
        layers = route_layers(scene, nc)
        terms, links, (find, union) = net_links(design, scene, net, core_tracks, cs)
        before = [find(i) for i in range(len(terms))]
        done = 0
        need = len(set(before)) - 1
        used: set[int] = set()
        tried: list[tuple[int, int, Failed]] = []

        def fail(i: int, j: int, r, reachable: bool, lnc: NetCost = nc, llayers: tuple = layers, lk=None, ends=None, on=None, left=None) -> Failed:
            # a tee's trial is judged on its fork (`lay_tee`), between its tee point and the far station (`ends`)
            return link_failure(on if on is not None else scene, net, terms, find, i, j, r, reachable, lnc, llayers, lk, ends=ends, vias_left=left)

        def kept_items() -> list:
            """The exits still kept on the board for other nets' pads (`exit_keepouts`)."""
            ids = {x for v in kept.values() for x in v}
            return [it for it in scene.items if it.id in ids and it.kind != "retired"]

        def without_kept(attempt):
            """`attempt()` again with every kept exit out of play (round 3): a kept exit is a preference of the
            nets routed later, never a wall a link fails on. Each kept exit the attempt's copper then takes is said
            in a note, by its pad. The kept exits come back afterwards (new ids, the same items)."""
            items = kept_items()
            if not items:
                return None
            scene.retire([it.id for it in items])
            try:
                got = attempt()
            finally:
                new = scene.add(replace(it, id=0) for it in items)
                remap = {old.id: nw.id for old, nw in zip(items, new)}
                for k_net in list(kept):
                    kept[k_net] = [remap.get(x, x) for x in kept[k_net]]
            return got, items

        def took(pieces, items) -> list[str]:
            """The kept exits (`items`) `pieces` come within the clearance of, by the pad each was kept for."""
            from .route_geom import clears

            out_: list[str] = []
            for it in items:
                need = scene.table.between(net, it.net)[0] if it.net else nc.clearance_mm
                for pc in pieces:
                    sh = scene.item_of(pc)
                    if sh.layers & it.layers and not clears(sh.copper, it.copper, need):
                        pid = re.split(r"the (?:one )?exit of ", it.owner, maxsplit=1)[-1].split(",", 1)[0]
                        if pid not in out_:
                            out_.append(pid)
                        break
            return out_

        def exits_word(pids, items) -> str:
            """`one exit` when every kept item a link took was its pad's only exit, else `exits` (a split pair's pads keep
            every exit they have, `exit_keepouts`' `every_room`)."""
            many = any(it.owner.startswith("the exit of ") and re.split(r"the (?:one )?exit of ", it.owner, maxsplit=1)[-1].split(",", 1)[0] in pids for it in items)
            return "exits" if many else "one exit"

        def kept_or_not(once, what: str, first=None):
            """`once()`, and when it fails with exits kept on the board, `once()` again without them (`without_kept`).
            `first` is a failure `once()` already gave."""
            f = once() if first is None else first
            if f is None:
                return None
            # Searched again only when a kept exit is among what the failed search names in its way: a failed search
            # is exhaustive, and repeating one a kept exit did not stop costs its whole time again (DS2: two Kruskal
            # tries that a later link made moot, 5 s each).
            kept_ids = {it.id for it in kept_items()}
            if not any(b[0] in kept_ids for b in f.blockers):
                return f
            n0 = len(made)
            got = without_kept(once)
            if got is None:
                return f
            out.stats["kept_retries"] = out.stats.get("kept_retries", 0) + 1
            if got[0] is not None:
                return got[0]
            pids = took(made[n0:], got[1])
            if pids:
                out.notes.append(
                    f"{net}: {what} found no route clear of the {exits_word(pids, got[1])} kept for {', '.join(pids)} (each kept for its own net, "
                    f"routed later), and was laid within its clearance"
                )
            return None

        def lay(i: int, j: int, lk=None, also: tuple = ()) -> Failed | None:
            return kept_or_not(lambda: lay_once(i, j, lk, also), f"{terms[i].owner} -> {terms[j].owner}")

        later = frozenset(order[n_net + 1:])

        def last_rooms(sealed) -> list:
            """The way out each sealed pad keeps while the link is searched again: its exit toward its nearest pad of its
            own net with room for that net's via past it (`patterns.hop._rooms_of`: the stub, run on to the via site, and
            the via), so the net routed later can leave the pad on its own layer or change layer there; every exit stub
            when none has a via site."""
            from .patterns.hop import _rooms_of

            class _Ctx:
                pass

            ctx = _Ctx()
            ctx.cs, ctx.scene = cs, scene
            got = []
            for pad, before, w in sealed:
                pnc = net_cost(cs, pad.net)
                lays = route_layers(scene, pnc)
                rooms = _rooms_of(ctx, pad, pad.owner, pad.net, lays, lambda _L, w=w: w, pnc, pnc.via_dia, pnc.via_allowed and len(lays) > 1)
                mates = [it.at() for it in scene.items if it.kind == "pad" and it.net == pad.net and it.owner != pad.owner and it.copper is not None]
                aim = min(mates, key=lambda q: (math.dist(q, pad.at()), q)) if mates else pad.at()
                sited = [r_ for r_ in rooms if r_[4] is not None]
                own = f"the last exit of {pad.owner}, kept for {pad.net}"
                if sited:
                    L, a, b, ww, site = min(sited, key=lambda r_: (math.dist(r_[2], aim), r_[0]))
                    got.append(scene.item_of(seg_piece(pad.net, "reserve", L, a, b, ww, owner=own)))
                    if tuple(site[0]) != tuple(b):
                        got.append(scene.item_of(seg_piece(pad.net, "reserve", L, b, site[0], ww, owner=own)))
                    got.append(scene.item_of(via_piece(pad.net, "reserve", site[0], site[1], pnc.via_drill, owner=own)))
                else:
                    got += [scene.item_of(seg_piece(pad.net, "reserve", L, ex.stub[0], ex.stub[1], w, owner=own)) for L, ex in before]
            return got

        def seals(pieces) -> list:
            """`(pad, its exits (layer, Exit) before, width)` for every pad of a net routed after this one, not yet joined to
            its own copper, that has a way out (`route_scene.pad_exits`) on the board as it stands and none with `pieces`
            laid. Round 4, c3_usb: `USB_DP`'s `U3.1 -> U1.27`, laid first, ran south and east round `R_CC2.1` and closed
            its last exits, so `CC2` could not leave it."""
            from .route_geom import aabb
            from .route_scene import _touch, pad_exits

            if not pieces or not later:
                return []
            its = [scene.item_of(p) for p in pieces]
            boxes = [aabb(it.copper) for it in its if it.copper is not None]
            if not boxes:
                return []
            g = 1.5
            x0, y0 = min(b[0] for b in boxes) - g, min(b[1] for b in boxes) - g
            x1, y1 = max(b[2] for b in boxes) + g, max(b[3] for b in boxes) + g
            cands = []
            for pad in scene.items:
                if pad.kind != "pad" or pad.net not in later or pad.copper is None:
                    continue
                b = pad.box()
                if b[2] < x0 or b[0] > x1 or b[3] < y0 or b[1] > y1:
                    continue
                cands.append(pad)
            if not cands:
                return []
            fork = None
            got = []
            for pad in cands:
                near = {i for L in pad.layers if L in scene.layers for i in scene.query(L, pad.box(), 0.0)}
                if any((it := scene.items[i]).net == pad.net and it.kind in ("track", "via") and it.reason != "reserve" and _touch(pad, it) for i in near):
                    continue  # joined: its exit is spent
                w = net_cost(cs, pad.net).width_mm
                lays = [L for L in scene.layers if L in pad.layers]
                before = [(L, ex) for L in lays for ex in pad_exits(scene, pad, w, L)]
                if not before:
                    continue
                if fork is None:
                    fork = scene.fork()
                    fork.add(its)
                if not any(pad_exits(fork, pad, w, L) for L in lays):
                    got.append((pad, before, w))
            return got

        def lay_once(i: int, j: int, lk=None, also: tuple = ()) -> Failed | None:
            nonlocal done
            lnc, llayers = link_physics(scene, cs, net, nc, layers, lk, fielded, also=also)
            # The budget's vias already on the board, whoever laid them (core, patterns, earlier links): `via_budget`.
            left = via_left(scene, cs, net, lk, lnc.via_count_max)[0]
            progress.note(None, f"net {net} ({n_net + 1} of {len(order)}), link {done + len(tried) + 1}: {terms[i].owner} -> {terms[j].owner}")
            c_link = time.process_time()
            runs, r, reachable = _link(scene, lnc, llayers, terms[i], terms[j], left)
            link_cpu.append({"net": net, "a": terms[i].owner, "b": terms[j].owner, "ok": runs is not None, "cpu_s": round(time.process_time() - c_link, 3), "expanded": r.expanded})
            if runs is None:
                return fail(i, j, r, reachable, lnc, llayers, lk, left=left)
            # An unfielded path's link carries its key while its net is routed (`through_rule` reads it), and loses it
            # when the net is done: its copper's role groups and the relaxer's chains are the net's, as before.
            pieces = link_pieces(net, lnc, runs, r, lk, fielded, cs=cs, routing=True)
            # Round 4: a link never takes the last way out of a pad of a net routed after it. When it would, the link is
            # searched again with that pad's exits kept; if no route keeps them, the first is laid and said.
            sealed = seals(pieces)
            if sealed:
                keep = scene.add(last_rooms(sealed))
                try:
                    runs2, r2, _reach2 = _link(scene, lnc, llayers, terms[i], terms[j], left)
                finally:
                    scene.retire([it.id for it in keep])
                names = ", ".join(pad.owner for pad, _r, _w in sealed)
                if runs2 is not None:
                    runs, r = runs2, r2
                    pieces = link_pieces(net, lnc, runs, r, lk, fielded, cs=cs, routing=True)
                    out.stats["seal_retries"] = out.stats.get("seal_retries", 0) + 1
                else:
                    out.notes.append(f"{net}: {terms[i].owner} -> {terms[j].owner} found no route that leaves {names} a way out, and was laid closing it")
            for g in r.groups:
                if g is not None:
                    out.stats.setdefault("groups", []).append(
                        {"net": net, "link": lk.key if lk is not None else "", "count": len(g.barrels), "pitch": g.pitch_mm, "length": round(math.dist(g.p1, g.pn), 4),
                         "landing": g.landing_mm, "worst_a": g.worst_a, "layers": [g.layer_from, g.layer_to], "barrels": [list(b) for b in g.barrels]}
                    )
            if pieces:
                scene.add(scene.item_of(p) for p in pieces)
            made.extend(pieces)
            union(i, j)
            used.update((i, j))
            done += 1
            return None

        # Which path each station terminal belongs to: a Kruskal link may not join two components that
        # hold stations of one path (a failed station link leaves the net open; it is never bypassed
        # through an off-path pad at the net's numbers, §4.2).
        station_paths: dict[int, set] = {}
        idx_of = {t.owner: k for k, t in enumerate(terms)}
        # Round 4: also a pair member's path with a station between its ends: an off-path link that joins two of its
        # stations' components feeds past the station between them. Measured on node's shipped board: `USB_DP`'s
        # `U3.6 -> U1.27` did not route, Kruskal joined `J1.B6` and `U1.27` through `U3.1`, and the build failed R-X4 on a
        # spur the router laid; now that link stays open and says why. Any other path through a one-pad station already
        # holds its off-path links to its station pads (`through`, `Constraint.through_paths`); refusing their bridges
        # too opened the DS2 Addon's VDDA in the net order and cost its B.Cu pour 105.42 mm2 in the round that closed it.
        c_paths = cs.by_net(net) if cs is not None and hasattr(cs, "by_net") else None
        for n_path, ps in enumerate(c_paths.paths if c_paths is not None else ()):
            if fielded or (len(ps.stations) >= 3 and not _through_net(cs, net)):
                for st in ps.stations:
                    for pid in st:
                        if pid in idx_of:
                            station_paths.setdefault(idx_of[pid], set()).add(n_path)

        def bridges(i: int, j: int) -> bool:
            """Would an off-path link join two components holding stations of one path?"""
            if not station_paths:
                return False
            ri, rj = find(i), find(j)
            a = set().union(*(v for k, v in station_paths.items() if find(k) == ri)) if any(find(k) == ri for k in station_paths) else set()
            b = set().union(*(v for k, v in station_paths.items() if find(k) == rj)) if any(find(k) == rj for k in station_paths) else set()
            return bool(a & b)

        tee_of = cs.tees(net) if hasattr(cs, "tees") else {}
        tee_at: dict = {}  # station pads -> (tee point, layer, region radius) once its tee is laid

        def lay_tee(i: int, j: int, lk, station: tuple) -> Failed | None:
            """`lay_tee_once` with the other pads' kept exits on its trial boards (`pad_kept`), then without them, then
            without the kept station and off-path exits too (`kept_or_not`): each a preference, never a wall."""
            what = f"the tee of {'/'.join(station)}"
            f = lay_tee_once(i, j, lk, station, pads=True)
            if f is None:
                return None
            if any(pad_kept.values()):
                n0 = len(made)
                g = lay_tee_once(i, j, lk, station, pads=False)
                if g is None:
                    pids = took(made[n0:], [it for v in pad_kept.values() for it in v])
                    if pids:
                        out.notes.append(
                            f"{net}: {what} found no tee clear of the one exit kept for {', '.join(pids)} (each kept for its own net, "
                            f"routed later), and was laid within its clearance"
                        )
                    return None
                f = g
            return kept_or_not(lambda: lay_tee_once(i, j, lk, station, pads=False), what, first=f)

        def lay_tee_once(i: int, j: int, lk, station: tuple, pads: bool = False) -> Failed | None:
            """The tee of a multi-pad end station (owner, 2026-10-18; `docs/net-path-physics.md` §1.2), laid with
            the trunk `lk` as one object: each pad's lead runs at its share's width to one tee point, and the trunk
            runs from it at the full current to the neighbour station `j`. The point is a lattice cell within the
            station's span of every pad (`constraints.tee_bound`) where the trunk's width fits (`_tee_points`); of the
            points tried (`TEE_TRIES`), the tee that costs least is laid. Nothing is laid unless every piece fits.
            A second trunk of the same station starts at the point the first laid."""
            nonlocal done
            from .constraints import tee_bound, tee_radius
            from .route_scene import junction_rule

            leads = {x.a[0]: x for x in tee_of[station]}
            written = next(iter(leads.values())).written[0]
            st_idx = [idx_of[pid] for pid in station if pid in idx_of]
            reps: list[int] = []
            comps: set = set()
            for k in st_idx:
                if find(k) not in comps:
                    comps.add(find(k))
                    reps.append(k)
            known = tee_at.get(station)
            if known is None and len(reps) < 2:
                # The station's pads are one copper already (a lock joins them): the trunk leaves it like any station.
                return lay(i, j, lk, also=station)
            tnc0 = link_nc(nc, lk)
            clr = nc.clearance_mm
            r_t = tee_radius(clr, max([x.widest() for x in leads.values()] + [t.widest() for t in cs.trunks(net, station)]))
            centres = [terms[k].item.at() for k in st_idx]
            bound = tee_bound(centres)
            far = terms[j]

            def trunk_from(fork, pt, L, budget_left):
                rule = junction_rule(fork, cs, net, lk, tnc0, tees={station: (pt, r_t)}) if fielded else None
                tnc = replace(tnc0, rule=rule)
                tlayers = route_layers(fork, tnc)
                term = EndTerminal(f"{written}'s tee point ({pt[0]:g},{pt[1]:g}) on {L}", net, lk.source, frozenset({L}), _Point(-1, pt), kind="tee")
                runs_t, r_t2, reach = _link(fork, tnc, tlayers, term, far, budget_left)
                return runs_t, r_t2, reach, tnc, tlayers, term

            def left_after(n: int):
                # The budget's vias already on the board (`via_budget`), less the `n` this tee's leads lay on its fork.
                room = via_left(scene, cs, net, lk, tnc0.via_count_max)[0]
                return None if room is None else max(0, room - n)

            if known is not None:
                pt, L, _r = known
                runs_t, rt, reach, tnc, tlayers, term = trunk_from(scene, pt, L, left_after(0))
                if runs_t is None:
                    return fail(st_idx[0], j, rt, reach, tnc, tlayers, lk, ends=(term, far))
                pieces = _runs_to_pieces(net, tnc, runs_t, rt.groups, link=(lk.key if fielded else ""), necks=rt.necks)
                commit(pieces, [(rt, lk)])
                union(st_idx[0], j)
                used.update((st_idx[0], j))
                done += 1
                return None
            # The tee point: a lattice cell within the station's span of every pad where the trunk's own width fits,
            # tried in order of the straight-line lengths of the tee it would make (each lead's and the trunk's).
            tlay = route_layers(scene, tnc0)
            # A pad, or the far station, not on a point's layer reaches it through one layer change at least.
            extra = {
                L: sum(link_nc(nc, leads[terms[k].owner.split("@")[0]]).via_mm_on(L) for k in reps if L not in terms[k].layers)
                + (tnc0.via_mm_on(L) if L not in far.layers else 0.0)
                for L in tlay
            }
            cands = _tee_points(scene, tnc0, tlay, centres, bound, far.item.at(), extra, keep=r_t + clr)
            best = None
            first_fail = None
            over_first = None  # the first tee laid whose lead is rated under its solved current
            refused: list = []  # every tee laid and refused for it
            failed_at: list = []  # every point tried, laid or not
            n_try = 0
            for est, L, pt in cands:
                if n_try >= TEE_TRIES or (best is not None and n_try >= best[6] + TEE_AFTER):
                    break
                if best is not None and est >= best[0] - 1e-9:
                    continue  # no tee through it can cost less than the one laid
                if any(math.dist(pt, q) < TEE_SPACING_MM and Lq == L for q, Lq in failed_at):
                    continue  # beside a point already tried on its layer: the same copper decides it
                n_try += 1
                fork = scene.fork()
                if pads:
                    fork.add(replace(it, id=0) for v in pad_kept.values() for it in v)
                laid = []  # (pieces, router, lead) per lead
                bad = None
                # The trunk first: it is the full current's copper and the widest, and the leads, short and narrow,
                # go round it (a lead laid first may arrive at the point from the side the trunk must leave by).
                runs_t, rt, reach, tnc, tlayers, term = trunk_from(fork, pt, L, left_after(0))
                if runs_t is None:
                    bad = (None, rt, reach, tnc, tlayers, lk, term, fork)
                else:
                    cost = sum(run_cost(pts, tnc, Lr) for Lr, pts in runs_t if len(pts) > 1) + (len(runs_t) - 1) * tnc.via_mm_on(L)
                    tp = _runs_to_pieces(net, tnc, runs_t, rt.groups, link=(lk.key if fielded else ""), necks=rt.necks)
                    fork.add(fork.item_of(pc) for pc in tp)
                    nv = sum(1 for pc in tp if pc.kind == "via")
                    for k in reps:
                        lx = leads[terms[k].owner.split("@")[0]]
                        xnc = link_nc(nc, lx)
                        if fielded:
                            xnc = replace(xnc, rule=junction_rule(fork, cs, net, lx, xnc, tees={station: (pt, r_t)}))
                        xl = route_layers(fork, xnc)
                        term = EndTerminal(f"{written}'s tee point ({pt[0]:g},{pt[1]:g}) on {L}", net, lx.source, frozenset({L}), _Point(-1, pt), kind="tee")
                        rx, rrx, reach = _link(fork, xnc, xl, terms[k], term, left_after(nv))
                        if rx is None:
                            bad = (k, rrx, reach, xnc, xl, lx, term, fork)
                            break
                        pcs = _runs_to_pieces(net, xnc, rx, rrx.groups, link=(lx.key if fielded else ""), necks=rrx.necks)
                        fork.add(fork.item_of(pc) for pc in pcs)
                        nv += sum(1 for pc in pcs if pc.kind == "via")
                        laid.append((pcs, rrx, lx))
                        cost += sum(run_cost(pts, xnc, Lr) for Lr, pts in rx if len(pts) > 1) + (len(rx) - 1) * xnc.via_mm_on(L)
                    if bad is None:
                        failed_at.append((pt, L))
                        # Round 3: the even split is the plan; the copper decides. Bench B1's model of this tee
                        # (`tool_spice.tee_solve`) gives what each lead really carries, and a tee with a lead whose
                        # copper is rated under it is refused like one that does not fit.
                        solved, over = tee_rating(cs, scene, [pc for pcs, _r, _l in laid for pc in pcs] + tp, station, far, lk, [lx for _p, _r, lx in laid])
                        if over:
                            over_first = over_first or (pt, L, over, rt, tnc, tlayers, term, fork)
                            refused.append({"point": [pt[0], pt[1]], "layer": L, "solved_a": {p_: round(a, 4) for p_, a in sorted(solved.items())}, "facts": over})
                            continue
                        if best is None or cost < best[0] - 1e-9:
                            best = (cost, L, pt, laid, (tp, rt, lk), est, best[6] if best is not None else n_try, solved)
                        continue
                failed_at.append((pt, L))
                if first_fail is None:
                    first_fail = bad
            if best is None and over_first is not None:
                pt0, L0, over, rt0, tnc_, tl_, term0, ffork0 = over_first
                f = fail(reps[0], j, rt0, True, tnc_, tl_, lk, ends=(term0, far), on=ffork0)
                return replace(
                    f,
                    blockers=[],
                    why=(
                        f"of the {n_try} tee point{'s' if n_try != 1 else ''} tried within {bound:g} mm of every pad of {written} (the station's span), "
                        f"none laid a tee whose leads' copper is rated for the current it carries (bench B1's model: the station's pads joined off "
                        f"the board, {lk.current.amps:g} A in); at ({pt0[0]:g},{pt0[1]:g}) on {L0}, " + "; ".join(over)
                    ),
                )
            if best is None:
                if not cands:
                    return replace(
                        fail(reps[0], j, Router(scene, tnc0, route_layers(scene, tnc0)), True, tnc0, route_layers(scene, tnc0), lk),
                        why=(
                            f"no point within {bound:g} mm of every pad of {written} (the station's span, constraints.tee_bound) has room for the "
                            f"trunk's {tnc0.width_mm:g} mm, so its leads have no tee point near the station"
                        ),
                    )
                k, rr, reach, xnc, xl, lx, term, ffork = first_fail
                head = f"none of the {n_try} tee point{'s' if n_try != 1 else ''} tried within {bound:g} mm of every pad of {written} (the station's span) takes its tee; at the first, "
                if k is not None:
                    f = fail(k, reps[0], rr, reach, xnc, xl, lx, ends=(terms[k], term), on=ffork)
                    head += f"the lead of {terms[k].owner} ({lx.share}) could not reach it"
                    ex_ids, ex_why = _exit_facts(design, scene, terms[k].item, xnc, xl)
                    if ex_why:
                        f = replace(f, blockers=ex_ids + [b for b in f.blockers if b[0] not in {i for i, _n in ex_ids}], why="", no_exit=True)
                        head += f": {ex_why}"
                else:
                    f = fail(reps[0], j, rr, reach, xnc, xl, lk, ends=(term, far), on=ffork)
                    head += f"the trunk from it could not reach {far.owner}"
                # The trial copper (the trunk laid from that point, an earlier lead) is on the fork only: said, not named by id.
                own = [b for b in f.blockers if b[0] >= len(scene.items)]
                if own:
                    keys = sorted({ffork.items[b[0]].link or net for b in own})
                    head += f"; in its way too, the tee's own trial copper laid before it from that point ({', '.join(keys)})"
                    f = replace(f, blockers=[b for b in f.blockers if b[0] < len(scene.items)])
                return replace(f, why=head + ("; " + f.why if f.why else ""))
            _c, L, pt, laid, (tp, rt, _lk), est, _first, solved = best
            pieces = [pc for pcs, _r, _l in laid for pc in pcs] + tp
            commit(pieces, [(rr, lx) for _p, rr, lx in laid] + [(rt, lk)])
            for k in reps[1:] + [j]:
                union(reps[0], k)
            used.update(reps + [j])
            done += len(reps)
            tee_at[station] = (pt, L, r_t)
            out.stats.setdefault("tees", []).append({
                "net": net, "station": written, "pads": list(station), "point": [pt[0], pt[1]], "layer": L, "region_mm": r_t,
                "bound_mm": bound, "from_pads_mm": {terms[k].owner: round(math.dist(pt, terms[k].item.at()), 4) for k in st_idx},
                "leads_mm": {lx.a[0]: round(sum(math.dist(pc.a, pc.b) for pc in pcs if pc.kind == "seg"), 4) for pcs, _r, lx in laid},
                "trunk_mm": round(sum(math.dist(pc.a, pc.b) for pc in tp if pc.kind == "seg"), 4),
                "leads": [x.key for x in leads.values()], "trunk": lk.key, "tries": n_try, "share": next(iter(leads.values())).share,
                "solved_a": {p: round(a, 4) for p, a in sorted(solved.items())}, "refused": refused,
            })
            return None

        def commit(pieces, routers) -> None:
            for rr, lkk in routers:
                for g in rr.groups:
                    if g is not None:
                        out.stats.setdefault("groups", []).append(
                            {"net": net, "link": lkk.key if lkk is not None else "", "count": len(g.barrels), "pitch": g.pitch_mm, "length": round(math.dist(g.p1, g.pn), 4),
                             "landing": g.landing_mm, "worst_a": g.worst_a, "layers": [g.layer_from, g.layer_to], "barrels": [list(b) for b in g.barrels]}
                        )
            if pieces:
                scene.add(scene.item_of(pc) for pc in pieces)
            made.extend(pieces)

        for (i, j, lk) in links:
            station = next((s_ for s_ in ((lk.a, lk.b) if lk is not None and not lk.lead else ()) if s_ in tee_of), None)
            if station is not None:
                if all(find(k) == find(j) for k in (idx_of[pid] for pid in station if pid in idx_of)) and find(i) == find(j):
                    continue
                f = lay_tee(i, j, lk, station)
                if f is not None:
                    tried.append((i, j, f))
                continue
            if find(i) == find(j):
                continue
            if lk is None and bridges(i, j):
                continue
            f = lay(i, j, lk)
            if f is not None:
                tried.append((i, j, f))
        # A free core end the tree did not use still has to be joined, or the lock dangles: it is linked
        # to the nearest terminal that was not its own copper before routing (a pad or via of a locked
        # component is reached through that component's free ends only, as above). The net may be
        # complete without it, so a failure here is a note; KiCad then reports the end as dangling and
        # the build names the core line (`build.py`).
        locked_before = {before[x] for x, v in enumerate(terms) if isinstance(v, EndTerminal)}
        ends = out.stats.setdefault("core_ends", {})
        for k, t in enumerate(terms):
            if not isinstance(t, EndTerminal) or t.kind != "track" or k in used:
                continue
            cand = sorted(
                (round(math.dist(t.item.at(), u.item.at()), 6), u.owner, m)
                for m, u in enumerate(terms)
                if before[m] != before[k] and (isinstance(u, EndTerminal) or before[m] not in locked_before)
            )
            if not cand:
                # Nothing is left for this end to join: every other terminal of the net is already
                # this lock's own copper (a spur). Said, so the build names the line and not itself.
                why = f"every {net} pad and via it could join is already joined by the lock's own copper"
                out.notes.append(f"{net}: {t.owner} has nothing to join: {why}; the lock is left with that end open")
                ends[end_key(t)] = {"route": "nothing", "why": why}
                continue
            f = lay(k, cand[0][2])
            if f is None:
                need += 1  # a link beyond the spanning tree, laid: counted on both sides
            else:
                note = f"{net}: {t.owner} could not be joined to {f.b} ({f.why or 'no path'}); the lock is left with that end open"
                out.notes.append(note)
                ends[end_key(t)] = {"route": "failed", "why": note}
        # A core via is joined when two of its layers are (KiCad's `via_dangling`). Each one still short
        # of two is linked on a layer still free to the nearest other terminal of the net — a loop through
        # its own component when that is all there is (a via welded to the pour on B.Cu and free on F.Cu
        # is joined to the nearest F.Cu copper of its net), twice for a via that joined nothing.
        for k, t in enumerate(terms):
            if not isinstance(t, EndTerminal) or t.kind != "via" or end_key(t) in ends:
                continue
            it = next(x for x in scene.items if x.id == t.item.id)
            for _join in range(2):
                joined = via_joined(scene, net, it)
                free = frozenset(L for L in scene.layers if L in it.layers and L not in joined)
                if len(joined) >= 2 or not free:
                    break
                t2 = replace(t, layers=free)
                cand = sorted((round(math.dist(t.item.at(), u.item.at()), 6), u.owner, m) for m, u in enumerate(terms) if m != k and u.item.id != t.item.id)
                if not cand:
                    break
                left = via_left(scene, cs, net, None, nc.via_count_max)[0]
                runs, r, reachable = _link(scene, nc, layers, t2, terms[cand[0][2]], left)
                if runs is None:
                    note = f"{net}: {t.owner} could not be joined on {', '.join(sorted(free))} to {terms[cand[0][2]].owner} ({'no path' if reachable else 'no layer open to it'}); the lock is left joined on {', '.join(sorted(joined)) or 'no layer'}"
                    out.notes.append(note)
                    ends[end_key(t)] = {"route": "failed", "why": note}
                    break
                pieces = _runs_to_pieces(net, nc, runs, r.groups)
                if pieces:
                    scene.add(scene.item_of(p) for p in pieces)
                made.extend(pieces)
                done += 1
                need += 1
                union(k, cand[0][2])
        for k, t in enumerate(terms):
            if isinstance(t, EndTerminal) and end_key(t) not in ends:
                ends[end_key(t)] = {"route": "linked" if end_joined(scene, t) else "open"}
        # A failed attempt whose two ends a later link joined another way is not a failure. What is
        # left is one move per link still missing: the failed attempts, shortest first, that would
        # join two components still apart (a spanning forest over them, so moves == missing links).
        f2, u2 = _uf(len(terms))
        for i in range(len(terms)):
            f2_i = find(i)
            if f2_i != i:
                u2(i, f2_i)
        # A component with no pad is locked copper alone (a lock that joins no pad yet, a lone core via).
        # The net is finished when its pads are joined; a lock the router could not reach is the lock's
        # finding, noted above ("could not be joined") and named by the build against its line — it does
        # not make the net unfinished and drop every generated piece of it (the third refutation round:
        # one lone GND via by a fiducial dropped all of buck's GND copper).
        padded = {find(k) for k, t in enumerate(terms) if _is_pad(t)}
        islands = {find(k) for k in range(len(terms))} - padded
        for i, j, f in tried:
            if f2(i) == f2(j) or find(i) in islands or find(j) in islands:
                continue
            u2(i, j)
            out.failed.append(f)
        need -= len(islands)
        for k, t in enumerate(terms):
            if isinstance(t, EndTerminal) and find(k) in islands and ends.get(end_key(t), {}).get("route") not in ("failed", "nothing"):
                note = f"{net}: {t.owner} could not be joined to any {net} pad (its lock reaches none, and every link to it failed); the lock is left open"
                out.notes.append(note)
                ends[end_key(t)] = {"route": "failed", "why": note}
        out.links[net] = [done, need]
        net_cpu[net] = round(time.process_time() - c_net, 3)
    if lead and len(order) == len(lead):
        pairs_now()
    for ids in kept.values():
        scene.retire(ids)
    # The key an unfielded path's link carried while its net was routed (`through_rule`) is not the copper's: off. A
    # through path's (`Constraint.through_paths`, r3-grid) is: its links are stamped, as a fielded net's are.
    def stamped(n: str) -> bool:
        return bool(hasattr(cs, "fielded") and cs.fielded(n)) or _through_net(cs, n)

    return [replace(p, link="") if p.link and not p.link.startswith("@") and not stamped(p.net) else p for p in made]


def tee_rating(cs, scene, pieces, station: tuple[str, ...], far, trunk, leads) -> tuple[dict, list[str]]:
    """(each station pad's solved current, a fact per lead piece rated under the current it carries) for a tee laid on
    a trial board: bench B1's model (`tool_spice.tee_solve`, the station's pads joined off the board), `trunk`'s
    current in at the station and out at `far`'s pad, and every full-width segment and via of a lead judged by the
    functions B1 judges with (`stackup.current_width_mm` at the lead's temperature rise over the plane the design
    assumed for that layer, `stackup.via_amps` per barrel). A pad neck (decision 1) is the neck rule's. The even split
    each lead was sized for is the planning assumption (owner, 2026-10-18); this is what the copper does with it."""
    from .constraints import _reference_for
    from .stackup import current_width_mm, via_amps
    from .tool_spice import tee_solve

    if trunk.current is None or not getattr(far, "item", None) or not _is_pad(far):
        return {}, []
    stack = cs.stackup
    pads = [it for it in scene.items if it.kind == "pad" and it.net == trunk.net and it.copper is not None]
    got = tee_solve(pieces, pads, station, far.owner.split("@")[0], float(trunk.current.amps), stack)
    by_key = {lx.key: lx for lx in leads}
    facts: list[str] = []
    for pc, i in got.get("pieces", ()):
        lx = by_key.get(pc.link)
        if lx is None or lx.current is None:
            continue
        dt = lx.current.temp_rise_c
        pid = lx.a[0]
        solved = got["pads"].get(pid, 0.0)
        if pc.kind == "seg":
            if pc.w + 1e-9 < lx.width_on(pc.layer):
                continue  # a pad neck: the neck rule's (decision 1)
            ref = _reference_for(stack, pc.layer, cs.planes)
            need = current_width_mm(i, dt, stack, ref[0] if ref else None, pc.layer).value if i > 1e-9 else 0.0
            if pc.w + 1e-6 < need:
                facts.append(
                    f"{pid}'s lead {lx.key} carries {solved:.4f} A (sized for {lx.current.amps:g} A, {lx.share}): its {pc.w:g} mm on {pc.layer} "
                    f"from ({pc.a[0]:g},{pc.a[1]:g}) to ({pc.b[0]:g},{pc.b[1]:g}) carries {i:.4f} A, where current_width_mm gives {need:.4f} mm at {dt:g} C "
                    f"({ref[2] if ref else 'no plane'})"
                )
        else:
            rating = via_amps(pc.drill or 0.0, stack.via_plating_mm, dt)
            if i > rating + 1e-9:
                facts.append(
                    f"{pid}'s lead {lx.key} carries {solved:.4f} A (sized for {lx.current.amps:g} A, {lx.share}): its via at ({pc.a[0]:g},{pc.a[1]:g}), "
                    f"drill {pc.drill:g} mm, carries {i:.4f} A, where via_amps rates one barrel {rating:g} A at {dt:g} C"
                )
    return got.get("pads", {}), facts


def through_rule(scene, cs, net: str, lk, nc: NetCost):
    """The "through, not past" rule (`docs/net-path-physics.md` §1.1; `route_verify.chain_order` judges it on the emitted
    board) as a routing rule for a link of a path that carries no field (a `junction_rule` is the fielded paths'): the
    copper of the links that share a station with this one is foreign to it outside the two stations' pads, so the
    link leaving a station does not run back along the copper that arrived there and leave the station hanging off
    the feed. Round 3, 2026-10-18: node's `USB_DP` link `U3.6 -> U1.27` ran back along `J1.B6 -> U3.6` once `U3.5`'s
    exit was kept, and `chain_order` found `U3.6` a spur. None when no other link of its path shares a station."""
    from .route_scene import JunctionRule

    c = cs.by_net(net) if hasattr(cs, "by_net") else None
    ps = next((p for p in (c.paths if c is not None else ()) if any(x.key == lk.key for x in p.links)), None)
    if ps is None:
        return None
    mine = set(lk.a) | set(lk.b)
    others = frozenset(x.key for x in ps.links if x.key != lk.key and (set(x.a) | set(x.b)) & mine)
    if not others:
        return None
    shapes = tuple(it.copper for it in scene.items if it.kind == "pad" and it.net == net and it.copper is not None and it.owner.split("@")[0] in mine)
    return JunctionRule(net, lk.key, others, False, frozenset(), shapes, nc.clearance_mm, region=float(scene.stack.clearance_min))


def pair_nets(job) -> list[tuple[str, str]]:
    """Every compiled differential pair, once, as (the smaller name, the larger)."""
    out = set()
    for c in (job.constraints.constraints if job.constraints is not None else ()):
        if c.pair is not None and c.pair.partner:
            out.add(tuple(sorted((c.net, c.pair.partner))))
    return sorted(out)


def route_pairs(design, job, scene, *, out: RouteOut, skip=frozenset()) -> list[Piece]:
    """Every pair whose two nets declare chains of one length, routed as one object station pair by
    station pair (`route_pair`), before any single net. A link that does not fit as a pair is left to
    the single-net router and said so in `out.notes`; the coupling of what was emitted is gated on the
    emitted board (`route_verify.pair_coupling`)."""
    from .patterns import terminals
    from .route_pair import route_pair_link

    cs = job.constraints
    made: list[Piece] = []
    for p, n in pair_nets(job):
        if p in skip or n in skip:
            out.notes.append(f"pair {p}/{n}: {' and '.join(x for x in (p, n) if x in skip)} laid first this round (`route_stage`), so the pair is linked as two nets")
            continue
        cp, cn = _chain_stations(design, p), _chain_stations(design, n)
        if len(cp) != 1 or len(cn) != 1 or len(cp[0]) != len(cn[0]) or len(cp[0]) < 2:
            out.notes.append(f"pair {p}/{n}: no declared Path() of one length on both nets, so it is routed as two nets and its coupling is measured on the board")
            continue
        tp = {t.owner: t for t in terminals(scene, p)}
        tn = {t.owner: t for t in terminals(scene, n)}
        sp = [_pad_owner(design, m, set(tp)) for m in cp[0]]
        sn = [_pad_owner(design, m, set(tn)) for m in cn[0]]
        if None in sp or None in sn:
            out.notes.append(f"pair {p}/{n}: a path station is not a pad of the net, so it is routed as two nets")
            continue
        ncp, ncn = net_cost(cs, p), net_cost(cs, n)
        layers = tuple(L for L in route_layers(scene, ncp) if L in route_layers(scene, ncn))
        done = 0
        for k in range(len(sp) - 1):
            got = route_pair_link(scene, ncp, ncn, tp[sp[k]], tn[sn[k]], tp[sp[k + 1]], tn[sn[k + 1]], layers)
            if got is None:
                from .route_pair import WHY

                out.notes.append(f"pair {p}/{n}: {sp[k]}/{sn[k]} -> {sp[k + 1]}/{sn[k + 1]} does not fit as one pair ({'; '.join(WHY) or 'no layer the four pads share'}); the router links the two nets singly there")
                continue
            pp, nn = got
            # Each half carries its path link's key while the board is routed, as a single-net link does (`lay`): the
            # through rule (`through_rule`) then holds the next link at a shared station off this copper outside the
            # station's pad. Round 4: on node's declared board the single `J1.B6 -> U3.6` ran along the pair's
            # `U3.6 -> U1.27` half outside `U3.6`, which carried no key, and `U3.6` hung off the feed (R-X4).
            # `route_nets` takes the keys off again where its net's copper keeps none.
            lp, ln = cs.link(p, sp[k], sp[k + 1]), cs.link(n, sn[k], sn[k + 1])
            pp = [replace(x, link=lp.key) if lp is not None and not x.link else x for x in pp]
            nn = [replace(x, link=ln.key) if ln is not None and not x.link else x for x in nn]
            scene.add(scene.item_of(x) for x in [*pp, *nn])
            made.extend(pp)
            made.extend(nn)
            done += 1
        out.stats.setdefault("pairs", {})[f"{p}/{n}"] = [done, len(sp) - 1]
    return made


GROUP_REASON = "route_group"
"""The reason a via group's barrels and landings carry (`docs/net-path-physics.md` §4.3): outside
`route_relax.RELAXABLE`, so the relaxer never moves one barrel, and the role the emitted-board check
finds a group by."""


def _runs_to_pieces(net: str, nc: NetCost, runs, groups=(), link: str = "", necks=None) -> list[Piece]:
    """The router's runs as pieces, each laid at its layer's width (`NetCost.width_on`). Between two runs
    one via, or, where the search placed a group (`groups[k]`, a `route_cost.GroupPlan`), the group: its
    barrels and a landing on both layers from the first barrel to the last. `link` stamps `Piece.link`
    (a path link's key on a net whose paths carry a field or kind; `""` elsewhere)."""
    pieces: list[Piece] = []
    prev_end = None
    for k, (L, pp) in enumerate(runs):
        if k and prev_end is not None:
            plan = groups[k - 1] if groups and k - 1 < len(groups) else None
            if plan is None:
                pieces.append(via_piece(net, "route", prev_end, nc.via_dia, nc.via_drill, owner=net, link=link))
            else:
                for lay in (plan.layer_from, plan.layer_to):
                    pieces.append(seg_piece(net, GROUP_REASON, lay, plan.p1, plan.pn, plan.landing_mm, owner=net, link=link))
                for at in plan.barrels:
                    pieces.append(via_piece(net, GROUP_REASON, at, nc.via_dia, nc.via_drill, owner=net, link=link))
        for a, b in zip(pp, pp[1:]):
            if qp(a) == qp(b):
                continue
            w = (necks or {}).get(frozenset((qp(a), qp(b))), nc.width_on(L))  # a pad neck (decision 1) or full width
            pieces.append(seg_piece(net, "route", L, a, b, w, owner=net, link=link))
        prev_end = pp[-1] if pp else prev_end
    return pieces


# --- pieces -> layout objects ----------------------------------------------------------------------

ROLE_PREFIX = "pcbc:"


def to_objects(pieces, board: str) -> tuple[list, list]:
    """Every piece as the one KiCad primitive it is (`Seg`, `Via`), every field explicit, and one
    `pcbc:<reason>:<owner>` group per role: the role of a piece lives on the board, where the gates
    read it (`layout_job.roles_doc`). A piece a pattern wrote keeps the uuid its pattern derived; the
    router's take the uuid their geometry derives (`place_native.geometry_uuids`). Pattern copper is
    written locked (as it always was); the router's is not."""
    from .model import Copper, Graphic
    from .place_native import geometry_uuids
    from .route_emit import role_of
    from .sexp import stable_uuid

    copper = []
    for p in pieces:
        locked = p.reason != "route"
        if p.kind == "seg":
            copper.append(Copper("seg", "", p.net, layer=p.layer, a=p.a, b=p.b, width=p.w, locked=locked, uuid=p.uuid or None, source="gen"))
        else:
            copper.append(Copper("via", "", p.net, layer=None, at=p.a, size=p.w, drill=p.drill, layers=tuple(p.layer), locked=locked, uuid=p.uuid or None, source="gen"))
    copper = geometry_uuids(copper, board)
    by_role: dict[tuple[str, str], list[str]] = {}
    for p, c in zip(pieces, copper):
        # A path link's copper is its own role, `pcbc:route:<link key>` (docs/net-path-physics.md §4.2):
        # the emitted-board checks find a path's copper by it. Off-path copper keeps the net.
        role = role_of(p)
        members = by_role.setdefault((p.reason, role), [])
        if c.uuid not in members:
            members.append(c.uuid)
    groups = []
    for (reason, owner), members in sorted(by_role.items()):
        gname = f"{ROLE_PREFIX}{reason}:{owner}"
        groups.append(Graphic("group", gname, {"name": gname, "uuid": stable_uuid(board, "role", reason, owner), "locked": False, "lib_id": None, "members": tuple(sorted(members))}, source="gen"))
    return copper, groups


# --- moves and problem files ------------------------------------------------------------------------


OFF_PATH = "off-path"
"""The source `patterns.hop.exit_rooms` gives an off-path pad of a current Path's net; its kept exit names it."""

PAD_KEPT = "pad"
"""The source `patterns.hop.exit_rooms` gives any other pad: its kept exit binds the pairs and the tees only."""


def exit_keepouts(scene, cs, nets=None, every_room=frozenset()) -> list:
    """What the pairs and the nets routed before a pad's own net must leave a pad that has one exit only
    (`patterns.hop.exit_rooms`): the exit stub at its link's width run on to the first place its link's via fits, and
    that via, as items of the pad's own net (so every judge — clearance, a via's antipad in a plane — treats them as
    the copper the link will lay there), on a fork the pairs are routed on; the board itself never carries them.
    Measured 2026-10-18: on c3_usb the pair `USB_DN` crossed the one exit of `J1.B4A9`, a `VBUS` tee's lead pad,
    before `VBUS` was routed. Since round 3 (2026-10-18) every pad of a net in `nets` that its own copper does not
    yet reach is kept so, not only a current Path's station pads: with `R_CC2.1`'s one way out kept `CC2` routes on
    c3_usb (it did not after the tee), and the `USB` pair the one exit of `U3.5`, an off-path pad of `VBUS` (node). An
    off-path pad's kept exit says `(off-path)`, another net's pad's `(pad)`: `route_nets` holds the latter only against
    the pairs and the tees (`pad_kept`)."""
    from .patterns.hop import exit_rooms
    from .route_emit import seg_piece, via_piece

    class _Ctx:
        pass

    ctx = _Ctx()
    ctx.cs, ctx.scene = cs, scene
    out = []
    for pid, pnet, source, rooms in exit_rooms(ctx, "", every=True, nets=nets):
        if nets is not None and pnet not in nets:
            continue
        # The pad's one way out: its only exit, or, for another net's pad (it binds the pairs and the tees only), its only
        # exit that reaches a place for its via: c3_usb's `R_CC2.1` has three exits and only the east one reaches a via
        # site. A station or off-path pad's keeps every net routed before it, and is kept on one exit only (round 3: the
        # via test on them sent buck's SW and 5V round U1's pins, measured).
        reach = [r for r in rooms if r[4] is not None]
        ways = reach if source == PAD_KEPT and reach and len(rooms) > 1 else rooms
        if pnet in every_room:
            # A pad of a pair linked as two nets this round keeps every way out it has (round 4): a pair's pad is never
            # kept while the pair routes as one object first, and one exit of two is no less the last once the other
            # is taken (node's J1.A7, its north exit taken by USB_DP's feed and its south by USB_DP's A6 -> B6 jumper).
            ways = rooms
        elif len(ways) != 1:
            continue
        for L, a, b, w, site in ways:
            own = f"the {'one exit' if len(ways) == 1 else 'exit'} of {pid}, kept for {pnet} ({source})"
            out.append(scene.item_of(seg_piece(pnet, "reserve", L, a, b, w, owner=own)))
            if site is not None and tuple(site[0]) != tuple(b):
                out.append(scene.item_of(seg_piece(pnet, "reserve", L, b, site[0], w, owner=own)))
            if site is not None:
                c = cs.by_net(pnet)
                drill = c.via.drill_mm if c is not None else scene.stack.via_drill
                clr = c.clearance_mm.value if c is not None else 0.0
                # Its antipad in a plane it does not join: a neighbour via must keep the plane's neck (`antipad_clash`),
                # which a pair's own via does not ask; the kept via is grown by what that asks beyond the clearance.
                grow = max([0.0] + [2.0 * max(z.pad_clearance, scene.table.between(z.net, pnet)[0]) + z.min_thickness - clr for z in scene.zone_rules if z.net != pnet and z.min_thickness > 0.0])
                out.append(scene.item_of(via_piece(pnet, "reserve", site[0], site[1] + 2.0 * grow, drill, owner=own)))
    return out


def _source_of(design, item, net: str = "") -> str:
    """The line that put a scene item where it is: a part's `Place()`, a core line, or the net whose
    copper was routed earlier; for copper of the failing link's own net (`net`), the link or branch it
    belongs to (it is in the way only by the junction rule of docs/net-path-physics.md §3.2)."""
    kind = item.kind
    if kind in ("pad", "hole"):
        # "J1.A7", or "J1 pad at 32.9,38.7" for a pad with no number (the refuters: that one was read
        # as ref "J1 pad at 32" and blamed on a missing Place()).
        ref = item.owner.split(" ")[0].split(".")[0]
        spec = next((p for p in design.places if p.ref == ref), None)
        if spec is None:
            return f"{item.owner} pad [{item.net or 'no net'}] — {ref} has no Place() in layout.core.py"
        line = getattr(spec, "line", 0)
        return f"{item.owner} pad [{item.net or 'no net'}] — {ref} is placed by layout.core.py:{line} Place({ref!r})" if line else f"{item.owner} pad [{item.net or 'no net'}] — {ref}'s Place() in layout.core.py"
    if kind in ("track", "via"):
        if item.reason == "reserve":
            return item.owner
        if item.reason == "core":
            return f"{item.owner} ({kind} on {item.net or 'no net'}, a core line)"
        if net and item.net == net:
            lk = getattr(item, "link", "") or ""
            whose = f"of link {lk}" if lk and not lk.startswith("@") else "of its off-path copper"
            return f"{item.net} {kind} {whose} ({item.reason or 'copper'}, laid earlier; a path's copper meets the rest of its net only inside its station pads)"
        req = _netreq_line(design, item.net)
        return f"{item.net} {kind} ({item.reason or 'copper'}, written before this net{', its NetReq ' + req if req else ', a net with no NetReq line'})"
    if kind == "keepout":
        if item.reason in ("core", "reserve"):
            return item.owner
        fid = str(item.owner).removeprefix("keepout ")
        if re.fullmatch(r"FID\d+_mask", fid):
            # place_native puts a copper keepout over each fiducial's mask opening; no core line declares it
            return f"{item.owner} (the copper keepout of fiducial {fid[:-5]}, placed by the build)"
        return f"{item.owner} (a Keepout or rule area of layout.core.py)"
    return item.label()


def _netreq_line(design, net: str) -> str:
    r = _netreq_of(design, net)
    return f"board.py:{r.line}" if r is not None else ""


def _netreq_of(design, net: str):
    """The `NetReq` line that names `net` (the first, as `constraints.py` reads them), or None."""
    for r in design.netreqs:
        if any(fnmatch(net, p) for p in r.nets) and getattr(r, "line", 0):
            return r
    return None


def _via_fact(design, job, lk, net: str, nc: NetCost) -> str:
    """Where a link's "no vias" comes from, as a fact (docs/direction.md §7b: never the edit): the
    path line, the NetReq line, or the preset. "" when vias are allowed."""
    if nc.via_allowed:
        return ""
    if lk is not None and getattr(lk, "vias_src", ""):
        return f"vias are not allowed on this link ({lk.vias_src})"
    # A net writes no vias= since docs/physics-subjects.md PR 5: a link's "no vias" is its Path's or its path kind's.
    c = job.constraints.by_net(net) if job.constraints is not None else None
    if c is not None and c.pair is not None:
        return f"vias are not allowed on {net} (Pair line {c.line})"
    return f"vias are not allowed on {net} (preset {c.kind})" if c is not None else f"vias are not allowed on {net}"


LIFT_SAID = 12
"""How many of the objects `lift_blockers` lifted an open-link fact names when it says which opened none: the rest are
counted."""


def _lift_words(f: Failed, lift: Lift, lattices: str, router_at: str) -> str:
    """", every object ...: k of them open a route; ...": what `lift_blockers` lifted and found, after "Measured on the
    board as written"."""
    shut = [n for n in lift.lifted if n not in {o.unit for o in lift.opened if o.kind == "object"}]
    n = len(lift.lifted)
    k = sum(1 for o in lift.opened if o.kind == "object")
    head = (
        f", on {lattices} lattices{router_at}: every object that alone holds a cell next to the cells {f.a} reaches, lies by either "
        f"end, or alone refuses a direct path, lifted one at a time ({n} object{'s' if n != 1 else ''}): "
    )
    if not n:
        head = f", on {lattices} lattices{router_at}: no object alone holds a cell next to the cells {f.a} reaches, lies by either end, or alone refuses a direct path"
    elif k:
        head += f"{k} open{'s' if k == 1 else ''} a route"
        if shut:
            more = f" and {len(shut) - LIFT_SAID} more" if len(shut) > LIFT_SAID else ""
            head += f"; lifting {'; '.join(shut[:LIFT_SAID])}{more} alone opens none"
    else:
        more = f" and {len(shut) - LIFT_SAID} more" if len(shut) > LIFT_SAID else ""
        head += f"none opens a route alone ({'; '.join(shut[:LIFT_SAID])}{more})"
    if lift.units:
        ku = [o.unit for o in lift.opened if o.kind == "unit"]
        head += f"; lifted whole, {len(ku)} of the {len(lift.units)} units {', '.join(lift.units)} open{'s' if len(ku) == 1 else ''} a route" + (f" ({', '.join(ku)})" if ku else "")
    if lift.spent:
        head += (
            f" (for {', '.join(lift.spent)} unproven: with it lifted the lattice joins the two ends when neither the bends, the via count nor a via"
            f" group's room is counted, and the search for a route within the link's rules stopped at its budget: {LIFT_FIRST_BUDGET} cells a lattice"
            f" for a unit, the router's {BUDGET} and {MEASURE_BUDGET} on {MEASURE_STEP_MM:g} mm for an object, {lift.budget} for the link's measurement in all)"
        )
    return head


def move_lines(design, job, out: RouteOut, problems_dir: str | None = None) -> list[str]:
    """One error per failed link (docs/direction.md §7b): what did not route, at what numbers and
    under which rules, what is in the way, and where the problem file is. Facts only, no edit."""
    scene = out.scene
    lines = []
    count: dict[str, int] = {}
    for f in out.failed:
        count[f.net] = count.get(f.net, 0) + 1
        k = count[f.net]
        blockers = []
        seen = set()
        for iid, _n in f.blockers:
            it = scene.items[iid]
            if it.kind == "pad" and it.owner in (f.a, f.b) and it.net == f.net:
                continue  # the link's own end is where it starts, not in its way (r5b refute: "In the way: J2.1 pad [B]")
            s = _source_of(design, it, f.net)
            if s not in seen:
                seen.add(s)
                blockers.append(s)
            if len(blockers) == 4:
                break
        # A core rule area over one of the link's own pads is the one blocker with a sharper move than
        # "give it room": the pad cannot be reached at all (the second review's m9).
        from .route_geom import hull_dist2

        covers = []
        for it in scene.items:
            if it.kind == "keepout" and it.reason == "core" and it.copper is not None:
                for who, at in ((f.a, f.at_a), (f.b, f.at_b)):
                    if hull_dist2((tuple(at),), it.copper.pts) <= 1e-12:
                        covers.insert(0, f"{it.owner} covers {who}")
        blockers[:0] = covers
        nc = f.nc if f.nc is not None else net_cost(job.constraints, f.net)
        how = f"on {', '.join(f.layers)}" + (" without vias" if not nc.via_allowed else "")
        lk = f.link
        if not f.searched:
            # The router is off (`unsearched_links`): no search ran, so there is no blocker to name, only the open link
            # and the physics its copper is held to.
            widths = ", ".join(f"{nc.width_on(L):g} mm on {L}" for L in f.layers) or f"{nc.width_mm:g} mm"
            src = f" ({lk.source}{', kind ' + lk.kind if lk.kind else ''})" if lk is not None else ""
            head = f"{f.net}: {_end_text(f, 0)} -> {_end_text(f, 1)}{src} is open: {f.why}. Its copper is held to {widths} + {nc.clearance_mm:g} mm clearance{'' if nc.via_allowed else ', without vias'}."
            via = _via_fact(design, job, lk, f.net, nc)
            tail = f"  Problem file: {problems_dir}/{f.net}-{k}.json" if problems_dir else ""
            lines.append("\n".join(x for x in (head, ("  Rules: " + via + ".") if via else "", tail) if x))
            continue
        if lk is not None:
            # A path's link (docs/net-path-physics.md §7): its own numbers and the line they came from.
            kind = f", kind {lk.kind}" if lk.kind else ""
            widths = ", ".join(f"{nc.width_on(L):g} mm on {L}" for L in f.layers) or f"{nc.width_mm:g} mm"
            head = f"{f.net}: {_end_text(f, 0)} -> {_end_text(f, 1)} ({lk.source}{kind}) did not route at {widths} + {nc.clearance_mm:g} mm clearance"
            if lk.group is not None and nc.via_allowed and not f.no_exit:
                g = lk.group
                head += (
                    f": no layer change has room for its {g.count}-via group (flow-through, {g.pitch_mm:g} mm pitch, "
                    f"{g.length_mm:g} mm landing at {g.landing_mm:g} mm on both layers) and no single-layer route was found"
                )
            head += "."
        else:
            head = f"{f.net}: {_end_text(f, 0)} cannot reach {_end_text(f, 1)} {how} at {nc.width_mm:g} mm + {nc.clearance_mm:g} mm clearance."
        lift = f.lift
        if f.why:
            head += f" {f.why}."
        if f.corridor and not (lift is not None and (lift.opened or lift.open_as_written)):
            head += f" {f.corridor}."
        way = ("  In the way: " + "; ".join(blockers) + ".") if blockers else "  In the way: nothing the search could name: no item holds a cell next to either pad."
        measured = ""
        lattices = " and ".join(f"{s_:g} mm" for s_ in lift.steps) if lift is not None else ""
        router_at = f" (the router lays copper on its {lift.steps[0]:g} mm lattice)" if lift is not None and lift.steps else ""
        if lift is not None and lift.open_as_written:
            w = lift.written
            route = f"{_an(w.length_mm)} {w.length_mm:g} mm route on {', '.join(w.layers)}" + (f" with {w.vias} via{'s' if w.vias != 1 else ''}" if w.vias else "") if w is not None else "a route"
            way = (
                f"  In the way: no copper: the board as written has {route} for this link at these numbers, found on a {lift.written_step:g} mm lattice"
                + (f", which the router's {lift.steps[0]:g} mm lattice does not find." if lift.written_step != lift.steps[0] else "; the board the link was searched on was not yet the board as written.")
            )
            measured = (
                "  Measured on the board as written, searching the link again before lifting anything"
                + (f" (the router's search met most: {'; '.join(blockers)})" if blockers else "")
                + (f". On the router's lattice: {f.corridor}." if f.corridor else ".")
            )
        elif lift is not None and lift.opened:
            def said(o) -> str:
                route = f"{_an(o.length_mm)} {o.length_mm:g} mm route on {', '.join(o.layers)}" + (f" with {o.vias} via{'s' if o.vias != 1 else ''}" if o.vias else "") + f", found on a {o.step:g} mm lattice"
                if o.kind == "object":
                    return f"{o.unit} — lifted alone, it leaves {route}"
                return f"{', '.join(o.names)} — lifted alone, {o.unit} leaves {route}"

            way = "  In the way: " + "; ".join(covers + [said(o) for o in lift.opened]) + "."
            measured = "  Measured on the board as written" + _lift_words(f, lift, lattices, router_at) + "."
        elif lift is not None and lift.joined:
            measured = (
                f"  Measured on the board as written: the {' and '.join(f'{s_:g} mm' for s_ in lift.joined)} lattice{'s join' if len(lift.joined) > 1 else ' joins'} "
                f"{f.a} and {f.b} when neither the bends, the via count nor a via group's room is counted, and no search found a route within the link's rules"
                + (f"; {_lift_words(f, lift, lattices, router_at)[2:]}" if lift.lifted else "") + "; what the search met most is named above."
            )
        elif lift is not None and (lift.lifted or lift.steps):
            measured = "  Measured on the board as written" + _lift_words(f, lift, lattices, router_at) + "; what the search met most is named above."
        rules = []
        via = _via_fact(design, job, lk, f.net, nc)
        if via:
            rules.append(via)
        if lk is not None and getattr(lk, "layers_src", ""):
            rules.append(f"layers {', '.join(lk.layers)} ({lk.layers_src})")
        why_rules = ("  Rules: " + "; ".join(rules) + ".") if rules else ""
        tail = f"  Problem file: {problems_dir}/{f.net}-{k}.json" if problems_dir else ""
        lines.append("\n".join(x for x in (head, way, measured, why_rules, tail) if x))
    for net in sorted({f.net for f in out.failed}):
        done, need = (out.links.get(net) or [0, 0])[:2]
        missing = sum(1 for f in out.failed if f.net == net)
        if not any(f.searched for f in out.failed if f.net == net):
            lines.append(
                f"{net}: unfinished: {missing} link{'s' if missing != 1 else ''} open (the error{'s' if missing != 1 else ''} above, one per open link); "
                "the router is off, so what copper the net has is layout.core.py's and the patterns', and KiCad's DRC judges it."
            )
            continue
        lines.append(
            f"{net}: unfinished: {missing} link{'s' if missing != 1 else ''} open (the error{'s' if missing != 1 else ''} above, one per open link); "
            f"the {done} of {need} that routed are in layout.gen.py and on the board, and KiCad's DRC judges them."
        )
    return lines


def _end_text(f: Failed, k: int) -> str:
    """One end of a failed link as the AI can find it: a pad with its centre; a via or a core line's
    free end by what it hangs off (a via's own text already carries its point)."""
    owner, at, kind, pads = (f.a, f.at_a, f.ends[0], f.pads[0]) if k == 0 else (f.b, f.at_b, f.ends[1], f.pads[1])
    if kind == "pad":
        return f"{owner} ({at[0]:g},{at[1]:g})"
    reach = f", on the copper from {', '.join(pads)}" if pads else ""
    return f"{owner}{reach}"



def write_problems(root: Path, design, job, scene, out: RouteOut) -> None:
    """A routing-problem file per failed link (`docs/direction.md` §8): JSON, never a board."""
    root = Path(root)
    if root.exists():
        for f in sorted(root.glob("*.json")):
            f.unlink()
    if not out.failed:
        if root.exists():
            root.rmdir()
        return
    root.mkdir(parents=True, exist_ok=True)
    count: dict[str, int] = {}
    for pos, f in enumerate(out.failed):
        count[f.net] = count.get(f.net, 0) + 1
        nc = f.nc if f.nc is not None else net_cost(job.constraints, f.net)
        x0, y0 = min(f.at_a[0], f.at_b[0]) - 2.0, min(f.at_a[1], f.at_b[1]) - 2.0
        x1, y1 = max(f.at_a[0], f.at_b[0]) + 2.0, max(f.at_a[1], f.at_b[1]) + 2.0
        near = []
        for it in scene.items:
            if it.kind in ("edge",):
                continue
            b = it.box()
            if b[2] < x0 or b[0] > x1 or b[3] < y0 or b[1] > y1:
                continue
            near.append({"kind": it.kind, "net": it.net, "owner": it.owner, "layers": sorted(it.layers), "box": [round(v, 4) for v in b]})
        doc = {
            "net": f.net,
            "a": f.a,
            "b": f.b,
            "at_a": list(f.at_a),
            "at_b": list(f.at_b),
            "layers": list(f.layers),
            "order": out.order.index(f.net) if f.net in out.order else None,
            "failed_index": pos,
            **({} if f.searched else {"searched": False, "why": f.why}),
            "cost": {"width_mm": nc.width_mm, "clearance_mm": nc.clearance_mm, "pitch_mm": nc.pitch_mm, "via_mm": (None if math.isinf(nc.via_mm) else round(nc.via_mm, 6)), "via_allowed": nc.via_allowed,
                     **({"link": nc.link, "layer_widths": [list(x) for x in nc.layer_widths], "group": (None if nc.group is None else {"count": nc.group.count, "pitch_mm": nc.group.pitch_mm})} if nc.link or nc.layer_widths or nc.group is not None else {})},
            "blockers": [{"item": scene.items[i].label(), "kind": scene.items[i].kind, "hits": n} for i, n in f.blockers],
            "scene_near": near,
            "replay": f"python -m pcbc.route_native --replay <this file> --board <board.py>",
        }
        (root / f"{f.net}-{count[f.net]}.json").write_text(json.dumps(doc, indent=1, sort_keys=True) + "\n")


def replay(problem: Path, board: Path) -> dict:
    """Re-run the route that wrote a problem file and say whether its link still fails. It is the build's
    own route, not a second one: place natively, load and stamp `layout.core.py` beside `board.py` when
    there is one, and route in the build's adoption passes (`layout_job.route_in_passes`), so a failure a
    core line causes replays as a failure (the refuters' E8). The whole board is routed — a link's
    outcome depends on every net routed before it — and the one link is then looked up by its two ends."""
    from .layout_emit import stamp
    from .layout_job import core_path, load_core, route_in_passes
    from .language import load_board
    from .place_native import place

    doc = json.loads(Path(problem).read_text())
    board = Path(board).resolve()
    design = load_board(board)
    pl = place(design, name=board.stem, base=board.parent / "layout" / board.stem / "routed")
    if pl.error:
        raise ValueError(f"placement refused: {pl.error}")
    core_cu: list = []
    if core_path(board).exists():
        raw, _gr = load_core(design, board, pl, name=board.stem)
        core_cu = stamp(design, raw) if raw else []
        design.copper = [c for c in design.copper if c.source != "core"] + core_cu
    got, _produced, _groups, passes = route_in_passes(design, pl.job, pl, name=board.stem, core_cu=core_cu)
    hit = [f for f in got.failed if f.net == doc["net"] and f.a == doc["a"] and f.b == doc["b"]]
    return {"net": doc["net"], "a": doc["a"], "b": doc["b"], "still_fails": bool(hit), "core_lines": len(core_cu), "unrouted": got.unrouted, "locked": passes[-1]["locked"]}


if __name__ == "__main__":  # pragma: no cover - a command-line entry point
    import argparse

    ap = argparse.ArgumentParser(prog="python -m pcbc.route_native")
    ap.add_argument("--replay", required=True)
    ap.add_argument("--board", required=True)
    a = ap.parse_args()
    print(json.dumps(replay(Path(a.replay), Path(a.board)), indent=1))

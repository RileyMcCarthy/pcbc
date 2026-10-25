"""The placed board as obstacles, and the five rules a candidate is judged by.

`build_scene` turns the Python model of the placed board — every pad primitive and drill of every
posed `.kicad_mod` (`foot_native`), every closed row's fanout lane, every keepout and rule area, and
the board edge — into one flat, sorted tuple of `Item`s, each carrying the copper
shape, the hole shape and the mask shape `route_geom` decides with. `clashes` and `blocked` are the
only places a candidate is judged, they apply A.4's five rules in A.4's order, and every number they
use comes from `constraints.ClearanceTable` so the router cannot drift from the rules KiCad is
handed (`docs/r2-design.md` A.6).

Three things make byte-identical output arguable rather than hoped for. `Scene.items` is sorted by
`(KIND_ORDER[kind], net, owner, x_nm, y_nm)` and ids are assigned after the sort, so `item.id` is
the canonical tie-break and no answer depends on the order the footprints were listed in.
Copper added mid-run by `Scene.add` is appended above every existing id, in the order the patterns
emitted it. And nothing here iterates a `set` or a dict keyed on a float in a decision path.

The index is the one performance choice: a uniform bucket grid at `CELL_MM`, keyed
`(layer, floor(x), floor(y))`. node is 60 x 45 mm with about 1200 items and a typical query returns
a handful of ids against a linear scan of 152 pads alone.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field, replace
from typing import Iterable, Sequence

from .compile import CompiledJob
from .constraints import ClearanceTable, ConstraintSet, clearance_table
from .copper import _rotate
from .layout import content_rect, resolve_keepout, resolve_regions
from .model import Design
from .pads import PadGeom, Relief
from .pcb_place import _EDGE_OUT, Foot
from .route_emit import Piece, seg_piece
from .route_geom import (
    Box,
    EPS_MM,
    MICRO_MM,
    Pt,
    Shape,
    aabb,
    box_grow,
    circle_shape,
    clears,
    far_apart,
    gap,
    hull_dist2,
    q,
    qp,
    rect_shape,
    track_shape,
    via_shape,
)
from .stackup import Stackup, get_stackup

__all__ = [
    "CELL_MM",
    "Clash",
    "Exit",
    "Item",
    "KIND_ORDER",
    "Scene",
    "PlaneFill",
    "PourCut",
    "ZoneRule",
    "antipad_clash",
    "audit",
    "blocked",
    "build_scene",
    "Run",
    "clashes",
    "clear_runs",
    "components",
    "free_intervals",
    "pattern_grid",
    "lane_run_mm",
    "lane_strips",
    "net_open",
    "net_runs",
    "owned_planes",
    "pad_exits",
    "plane_fill",
    "plane_targets",
]

KIND_ORDER = {"pad": 0, "hole": 1, "track": 2, "via": 3, "keepout": 4, "lane": 5, "edge": 6, "retired": 7}
CELL_MM = 1.0
_TOL = 1e-9  # the merge tolerance of A.8, a thousandth of a nanometre


@dataclass(frozen=True)
class Item:
    """One thing on the board a candidate has to clear.

    `net` is `""` for an item with no net and it is **never invented**: node's `LED` link passes
    0.1367 mm from `U1.15`, an unbound pad, and a blocker message that gives it a net is the one
    kind of move the AI cannot act on — so the message prints `[no net]` instead (A.7).

    `mask` is `None` when the mask opening is the copper itself (no `solder_mask_margin`); `copper`
    is `None` for a bare drill and `hole` is `None` for everything that is not drilled.
    """

    id: int
    kind: str
    net: str
    layers: frozenset[str]
    copper: Shape | None
    hole: Shape | None
    mask: Shape | None
    owner: str
    reason: str = ""
    locked: bool = False
    prop: frozenset[str] = frozenset()
    """`pads.PadGeom.prop` carried through for a pad item, empty for everything else.

    Only one pattern reads it and only one token is in it on these boards
    (`pads.PadGeom.prop`): `pad_prop_heatsink`, the footprint's own declaration that a land is
    there to move heat. It rides on the `Item` rather than being looked up again from the board text
    because a pattern is handed a scene and nothing else, and re-parsing the footprint inside a
    candidate loop would be a second reader of what a pad is — which is the drift `pads.py` exists
    to prevent. Empty is the honest answer for a track, a via, a lane or the edge, none of which
    KiCad gives properties to."""
    link: str = ""
    """`Piece.link` carried through: the path link this copper belongs to on a net whose paths carry a
    field or kind (`docs/net-path-physics.md` §4.2); `""` for everything else."""
    block: int = 0
    """For a pad item, which `(pad ...)` of its footprint drew it (its index among the footprint's
    pads). Two items of one owner are **one pad** only when they share it: a custom pad's primitives
    are one copper, and they touch through the pad; two pads that share a number are two coppers that
    KiCad joins only by copper (its ratsnest counts each). The ESP32-C3-MINI's exposed land is nine
    `(pad "49" ...)` blocks, and a router that took them for one terminal called GND routed where
    KiCad found two blocks open (the third refutation round, `tests/fixtures/thermal` at 0.35 W)."""
    relief: "Relief | None" = None
    """For a pad item, `pads.PadGeom.relief`: what a thermal fill's spokes are built from
    (`pad_spokes`); None for everything else and for a pad whose spokes are not modelled."""

    def box(self) -> Box:
        # Kept on the item once computed (an item is immutable; the cache is not a field, so equality,
        # hashing, `replace` and the repr never see it).
        got = self.__dict__.get("_box")
        if got is None:
            boxes = [aabb(s) for s in (self.copper, self.hole, self.mask) if s is not None]
            if not boxes:
                got = (0.0, 0.0, 0.0, 0.0)
            else:
                got = (min(b[0] for b in boxes), min(b[1] for b in boxes), max(b[2] for b in boxes), max(b[3] for b in boxes))
            object.__setattr__(self, "_box", got)
        return got

    def at(self) -> Pt:
        """The item's centre, on the grid. Quantised like every other coordinate here, so a stub
        that starts at a pad centre starts at a point the board file can write exactly — the raw
        midpoint of a box is a half-nanometre coordinate and that is how a stub comes out tilted."""
        b = self.box()
        return qp(((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0))

    def mask_shape(self) -> Shape | None:
        return self.mask if self.mask is not None else self.copper

    def label(self) -> str:
        """How a refusal names this item: the owner and the net, or `[no net]` when it has none."""
        return f"{self.owner} [{self.net or 'no net'}]"


@dataclass(frozen=True)
class Clash:
    """Why a candidate was refused: which item, how much air there is, how much it needed."""

    item: Item
    have: float
    need: float
    at: Pt
    rule: str  # a rule name from A.4: "copper" | "hole_to_copper" | "hole_to_hole" | "mask" | "edge"
    why: str = ""  # the clearance table's own word for where `need` came from

    def line(self) -> str:
        """One line, in the shape every pcbc move line already uses."""
        return f"{self.rule}: {self.item.label()} at {self.at[0]:.4g},{self.at[1]:.4g} has {self.have:g} mm, needs {self.need:g} mm ({self.why})"


_MAX_NEED = 3.0
"""How far past a candidate's own box the index is asked to look, in mm. Every clearance the five
boards compile is 0.0889 to 0.5 and the widest `keep_clear_mm` any example writes is 3 (buck's
`FB` and `AIN0` away from `SW`), so this covers `between` plus every hole rule with room; the index
answer is a superset either way and the exact test runs on what comes back."""

ADVISORY = ("mask",)
"""A.4 rule 4 is advisory in R2: a candidate that fails only the mask rule is accepted and emits a
`style:` note counted in the census. KiCad's own `solder_mask_bridge` check is what gates the build,
pcbc has not measured what 0.10 mm costs in tap sites, and R1's procedure for exactly this is to
count first and promote in the PR that shows the zeros."""


def pattern_grid(job: CompiledJob) -> float:
    """The patterns' candidate step and the scene's interval tolerance (`Scene.grid`): 0.05 mm on two
    layers, 0.1 on four. The value the old router's grid had, kept on purpose: the tap, spine, stitch
    and fanout candidate lists and `free_intervals`/`clear_runs` are built on it, and changing it would
    change every pattern's copper (docs/native-plan.md, critique #7). The native router's lattice has
    its own pitch (`route_cost.lattice_step`)."""
    return 0.05 if job.layers <= 2 else 0.1


def _plane_of(stack: Stackup, pours: tuple[tuple[str, str], ...]) -> dict[str, str]:
    """`Scene.plane_of`: net -> **the outermost layer it is poured on**, in stackup order.

    One net could only ever be poured on one layer before S8 (`plane_targets`), so this used to be a
    dict comprehension and the question never came up. It comes up now: a net poured on two facing
    layers has two answers, and a comprehension would have silently taken whichever the author wrote
    **last**, making `tap`'s choice of plane a property of the order of a list rather than of the
    board.

    Outermost — the first in `Stackup.copper_layers()` — for two reasons, one of which is measured.
    It keeps node's existing answer if node ever declares `GND` on both inner layers: In1.Cu, the
    layer its 62 taps weld to today, so the experiment moves the pour and not the taps. And it is the
    layer nearest the pads a tap starts from, which is the shortest barrel that reaches a pour at all.
    Every via here is a through via, so the choice never decides whether a pad is connected — only
    which plane the report names and which pour `route_verify.pour_raster` predicts.
    """
    order = {lay: i for i, lay in enumerate(stack.copper_layers())}
    out: dict[str, str] = {}
    for net, layer in pours:
        if net not in out or order.get(layer, 99) < order.get(out[net], 99):
            out[net] = layer
    return out


def plane_targets(job: CompiledJob) -> tuple[tuple[str, str], ...]:
    """(net, layer) for every net that gets a plane or a pour — the one rule the route stage's `Pour`
    objects (`route_native.plane_pours`), the scene and the tap pattern all read (C.2).

    **A declared `planes=` is the board's answer on every stackup; the implicit back pour is what a
    board that declares nothing gets, and only two layers have one.** That composition is the whole
    of S8's enabling change (`docs/stitch-plan.md` section 8 item 1) and it was chosen over the two
    alternatives for a reason that is measurable rather than tidy:

    - *Union* — the declaration plus the implicit `("GND", "B.Cu")` — makes `Board(planes=[("GND",
      "F.Cu")])` mean *two* pours on a board whose author asked for one, and there is then no way to
      write down "GND on the front and nothing on the back".
    - *Implicit wins* would make the declaration decoration, which is the lie `Board` used to refuse.

    Replacement keeps every board that declares nothing byte-identical — measured on all five, the
    tuple this returns is unchanged — and gives a 2-layer author the one thing S8 needs: **two pours
    of one net facing each other across the core**, which is the population R-E1 has never had
    (`docs/stitch-plan.md` section 2(l): before this change `plane_targets` was `(('GND','B.Cu'),)`
    on four boards and `(('GND','In1.Cu'),('3V3','In2.Cu'))` on node, so no board anywhere poured one
    net on two facing layers).
    """
    from fnmatch import fnmatch

    if job.planes:
        return tuple(job.planes)
    if job.layers > 2:
        return ()
    # The back pour exists when GND is one of the power nets: whether a `kind="power"` net's
    # patterns match GND, a pure function of the compiled job.
    if any(cn.kind == "power" and any(fnmatch("GND", p) for p in cn.patterns) for cn in job.nets):
        return (("GND", "B.Cu"),)
    return ()


# --- the items ------------------------------------------------------------------------------------


def _quantise(dx: float, dy: float) -> str:
    """The nearest of right/left/down/up (KiCad's y grows downward). `route_checks._quantise`'s
    twin, kept here so the lower module does not import the higher one."""
    if abs(dx) >= abs(dy):
        return "right" if dx >= 0 else "left"
    return "down" if dy >= 0 else "up"


def lane_strips(f: Foot) -> dict[str, tuple[float, float, float, float]]:
    """A closed row's fanout lanes as world strips, by side. Moved here from `route_checks.py`,
    which imports it back, so the raster and the router ask about the same rectangle (A.7)."""
    if not f.closed or f.keep is None:
        return {}
    b, k = f.world_box(), f.world_keep()
    strips: dict[str, tuple[float, float, float, float]] = {}
    for side in sorted(set(f.escape.values())):
        # the local side, turned by the footprint's rotation, is where the strip lies in the world
        lx, ly = {"top": (0.0, -1.0), "bottom": (0.0, 1.0), "left": (-1.0, 0.0), "right": (1.0, 0.0)}[side]
        wx, wy = _rotate(lx, ly, f.rot)
        wside = _quantise(wx, wy)
        if wside == "up" and k[1] < b[1] - 1e-9:
            strips[side] = (k[0], k[1], k[2], b[1])
        elif wside == "down" and k[3] > b[3] + 1e-9:
            strips[side] = (k[0], b[3], k[2], k[3])
        elif wside == "left" and k[0] < b[0] - 1e-9:
            strips[side] = (k[0], k[1], b[0], k[3])
        elif wside == "right" and k[2] > b[2] + 1e-9:
            strips[side] = (b[2], k[1], k[2], k[3])
    return strips


def _mask_of(copper: Shape | None, margin: float) -> Shape | None:
    """The mask opening: the copper outset by its `solder_mask_margin`. None means "the copper"."""
    if copper is None or not margin:
        return None
    return Shape(copper.pts, copper.r + margin)


def pad_items(geoms: Sequence[PadGeom], layers: tuple[str, ...]) -> list[Item]:
    """One item per pad primitive, plus the drill. A custom pad draws several primitives and each is
    its own obstacle, which is tighter than hulling them together and is why `PadGeom.copper` is a
    tuple. An NPTH has a hole and no copper at all, so it becomes a `hole` item."""
    out: list[Item] = []
    for k, g in enumerate(geoms):
        if not g.copper:
            if g.hole is not None:
                out.append(Item(0, "hole", g.net, frozenset(layers), None, g.hole, None, g.id))
            continue
        for i, shape in enumerate(g.copper):
            out.append(
                Item(
                    0,
                    "pad",
                    g.net,
                    g.cu_layers,
                    shape,
                    g.hole if i == 0 else None,  # one item owns the drill; the rest are copper only
                    _mask_of(shape, g.mask_margin),
                    g.id,
                    prop=g.prop,
                    block=k,
                    relief=g.relief if i == 0 else None,
                )
            )
    return out


def _sort_key(it: Item) -> tuple:
    b = it.box()
    return (KIND_ORDER.get(it.kind, 99), it.net, it.owner, round(b[0] * 1e6), round(b[1] * 1e6))


# --- the zones' own numbers -----------------------------------------------------------------------


@dataclass(frozen=True)
class ZoneRule:
    """One copper pour's fill arithmetic, from its `Pour` object (`route_native.zone_rules_of`).

    A pour is not an obstacle (A.4), so nothing in the scene modelled it until S5's review. What it
    still decides is the copper it *keeps*: a foreign hole in a plane carves an antipad of the hole's
    copper plus `pad_clearance`, and where two antipads leave a neck narrower than `min_thickness`
    KiCad deletes the neck and the two become one slot (`docs/r2-measurements.md` S5r, finding 10:
    eleven taps on node's `U1` at the footprint's own 0.8 mm pitch cut an 8.65 mm slot through the
    3V3 plane, and the path across it went from 1.80 mm to 8.09 mm).

    Only the pour's own fields are read, never a fill: no pour is filled while the route stage runs
    (KiCad fills the emitted board), which is the whole reason the numbers are worth having then.
    """

    net: str
    layer: str
    pad_clearance: float
    min_thickness: float
    connect: str = "solid"
    """The pour's `connect_pads` mode (`Copper.connect`): `none` joins no pad, every other mode joins a
    through-hole pad inside it (solid, by thermal spokes, or `thru_hole_only`)."""
    points: tuple[Pt, ...] = ()
    """The pour's outline (`Copper.points`, an arc entry as its three points). Empty is the whole board
    inside its edge clearance, which is what a plane's outline is (`route_native.plane_pours`)."""
    thermal_gap: float = 0.0
    """The pour's `thermal_gap`: under a thermal connection the fill keeps this far off the pad and
    reaches it by spokes (`plane_fill`, `pad_spokes`)."""
    spoke_width: float = 0.0
    """The pour's `thermal_bridge_width`: a spoke's width before KiCad narrows it to the pad (`pad_spokes`)."""


@dataclass(frozen=True)
class PourCut:
    """Something KiCad's fill keeps out of a pour that is not another net's copper: a rule area that
    forbids copper pours (a `Keepout(no=("copper", ...))`, a core `Pour(None, keepout={"copperpour":
    "not_allowed"})`) or a slot cut through the board (an isolation slot on `Edge.Cuts`, kept off by the
    edge clearance). `pts` is its outline; `clearance` what the fill keeps from it."""

    layers: frozenset[str]
    pts: tuple[Pt, ...]
    clearance: float
    owner: str


ANTIPAD_QUERY_MM = 3.0
"""How far past the via the bucket index is asked to look for a neighbouring antipad, in mm. The
widest number this check can need is `2 * pad_clearance + min_thickness` — 0.46 mm on node — plus the
two rings; 3 mm covers it with the same room `_MAX_NEED` leaves the clearance rules."""


def antipad_clash(scene: "Scene", at: Pt, dia: float, net: str, *, ignore: frozenset[int] = frozenset()) -> Clash | None:
    """Would a through via here merge its antipad with a neighbour's, in a plane it does not join?

    A via on a foreign net punches a hole of `via + 2 * pad_clearance` in a pour. Two such holes
    `min_thickness` or less apart leave a neck KiCad deletes, and the two antipads become one slot —
    which is how eleven taps on node's `U1`, placed one per pad at the footprint's own 0.8 mm pitch
    (0.71 mm of antipad, a 0.09 mm neck against the zone's 0.1 mm `min_thickness`), cut 8.65 mm of
    the 3V3 plane in half and turned a 1.80 mm path across it into 8.09 mm (finding 10).

    Asked of **holes**, which is what the measurement found and what a tap can add: every drilled item
    already on this layer that is not the pour's own net. A track on a plane layer voids copper too,
    but no plan here routes one, and a rule is only worth what it has been measured against.

    The clearance an antipad is cut at is the **larger** of the zone's own `connect_pads` number and
    the clearance table's, because KiCad's fill honours both. Measured on node, where they differ:
    the zone is written `(connect_pads yes (clearance 0.18))` and the class clearance between GND and
    3V3 is 0.2, and a tap via's antipad in the 3V3 plane comes back with a radius of 0.375-0.38 mm
    against the via's own 0.175 — the class number, not the zone's. Taking the zone's alone put the
    requirement 0.02 mm light and left a neck KiCad then deleted anyway.
    """
    ring = via_shape(at, dia)
    box = (at[0], at[1], at[0], at[1])
    for z in scene.zone_rules:
        if z.net == net or z.layer not in scene.layers or z.min_thickness <= 0.0:
            continue
        mine = max(z.pad_clearance, scene.table.between(z.net, net)[0])
        for i in scene.query(z.layer, box, mine * 2 + z.min_thickness + dia + ANTIPAD_QUERY_MM):
            it = scene.items[i]
            if i in ignore or it.hole is None or it.net == z.net or z.layer not in it.layers:
                continue
            shape = it.copper if it.copper is not None else it.hole
            theirs = max(z.pad_clearance, scene.table.between(z.net, it.net)[0]) if it.copper is not None else scene.table.hole_to_copper()
            need = round(mine + theirs + z.min_thickness, 6)
            if not clears(ring, shape, need):
                return Clash(it, gap(ring, shape), need, it.at(), "plane_neck", f"the {z.net} plane on {z.layer}, whose min_thickness is {z.min_thickness:g} mm")
    return None


# --- the junction rule (docs/net-path-physics.md §3.2) ---------------------------------------------


@dataclass(frozen=True)
class JunctionRule:
    """When a same-net item is **foreign** to the copper being laid, on a net whose paths carry a field
    or a kind. Same-net copper is never an obstacle anywhere else (`Slack.at`, `blocked`); version 1's
    two legality rules make some of it one here:

    1. a sense path touches the rest of its net only inside its first station's pad;
    2. a path that writes `amps=` touches the rest of its net only inside its own station pads.

    Contact inside an allowed pad (its copper dilated by the net's clearance, one number for the router
    and the emitted-board check) is legal for both sides."""

    net: str
    link: str  # the candidate's link key; "" for the net's own (off-path) copper
    foreign_links: frozenset[str]
    foreign_off: bool  # the net's off-path copper is foreign to the candidate
    foreign_pads: frozenset[str]
    allowed: tuple[Shape, ...]  # pad copper where contact is legal
    clearance: float
    region: float | None = None
    """How far past a pad's copper contact still counts as inside it: the clearance when None. The through rule's is the
    process floor (`stackup.clearance_min`), the dilation `route_verify.chain_order` judges a station's pad by, so the
    router allows no junction the emitted-board check calls a spur (round 4: node's declared `USB_DP` met the pair's half
    0.18 mm off `U3.6`'s pad, inside the router's region and outside the check's)."""

    _cache: dict = field(default_factory=dict, compare=False, hash=False, repr=False)  # item id -> its parts (`_theirs`)

    @property
    def d(self) -> float:
        return self.clearance if self.region is None else self.region

    def foreign(self, it: "Item") -> bool:
        if it.net != self.net:
            return False
        if it.kind == "pad":
            return it.owner.split("@")[0] in self.foreign_pads
        if it.kind not in ("track", "via"):
            return False
        lk = it.link
        if lk and lk == self.link:
            return False
        if lk.startswith("@"):
            return lk[1:] in self.foreign_pads
        if lk:
            return lk in self.foreign_links
        return self.foreign_off

    def in_allowed(self, p: Pt) -> bool:
        """Is `p` within the clearance of a pad where contact is legal (the lattice's cheap test)."""
        for sh in self.allowed:
            if hull_dist2((p,), sh.pts) <= (sh.r + self.d) ** 2:
                return True
        return False

    def _parts(self, kind: str, layers, shape: Shape, ends) -> list[Shape]:
        """The copper of one item outside every allowed pad region: a track's centre line clipped
        (`route_geom.clip_outside`), a via whole unless its centre is inside a region, a pad whole."""
        from .route_geom import clip_outside

        if kind == "track" and ends is not None:
            a, b, w = ends
            return [track_shape(x, y, w) for x, y in clip_outside(a, b, self.allowed, self.d)]
        if kind == "via" and ends is not None:
            return [] if self.in_allowed(ends) else [shape]
        return [shape]

    def clashes(self, scene: "Scene", pieces, ignore: frozenset[int] = frozenset()) -> int | None:
        """The item id of the first foreign item a candidate's copper comes within the net's clearance
        of, outside the allowed regions; None when it fits. `pieces` are `Piece`s of this net."""
        from .route_geom import contact_outside

        for pc in pieces:
            if pc.kind == "seg":
                layers = (pc.layer,)
                whole = track_shape(pc.a, pc.b, pc.w)
                e_mine = ("track", pc.a, pc.b, pc.w)
            else:
                layers = tuple(scene.layers)
                whole = via_shape(pc.a, pc.w)
                e_mine = ("via", pc.a, pc.w)
            # The foreign items near the whole piece first: its clipped parts lie inside it, so with none near
            # it nothing can clash and the clip (a bisection per allowed pad) is not computed. Same answer.
            near = []
            wbox = aabb(whole)
            for L in layers:
                for i in scene.query(L, wbox, self.clearance + _MAX_NEED):
                    if i in ignore:
                        continue
                    it = scene.items[i]
                    if L in it.layers and it.copper is not None and self.foreign(it):
                        near.append((L, it))
            if not near:
                continue
            mine = self._parts("track", layers, whole, (pc.a, pc.b, pc.w)) if pc.kind == "seg" else self._parts("via", layers, whole, pc.a)
            for sh in mine:
                box = aabb(sh)
                for L, it in near:
                    if far_apart(box, it.box(), self.clearance + _MAX_NEED):
                        continue
                    theirs, e_theirs = self._theirs(it)
                    for th in theirs:
                        if contact_outside(sh, e_mine, th, e_theirs, self.allowed, self.d, self.clearance):
                            return it.id
        return None

    def _theirs(self, it: "Item"):
        """A scene item's copper outside the allowed pads and its whole-item form, computed once per item
        (scene items never change; the rule is built per link)."""
        key = (it.id, it.kind, it.copper)  # by value too: a fork may give an id to other copper
        got = self._cache.get(key)
        if got is None:
            t_ends = (it.copper.pts[0], it.copper.pts[-1], round(2 * it.copper.r, 6)) if it.kind == "track" and len(it.copper.pts) == 2 else (it.at() if it.kind == "via" else None)
            theirs = self._parts(it.kind, it.layers, it.copper, t_ends)
            e_theirs = ("track", *t_ends) if it.kind == "track" and t_ends is not None else (("via", t_ends, round(2 * it.copper.r, 6)) if it.kind == "via" and t_ends is not None else None)
            got = self._cache[key] = (theirs, e_theirs)
        return got


def tee_points(scene: "Scene", cs, net: str) -> dict[tuple[str, ...], tuple[tuple[float, float], float]]:
    """`{station pads: (tee point, region radius)}` for every tee of `net` whose leads and trunk are on the
    scene: the point where a lead's track and a trunk's track end together (the router splits the leads' copper
    there, `route_native._lay_tee`), or, before any trunk is laid, where two leads' tracks end together. The
    radius is `constraints.tee_radius` at the widest of the tee's links."""
    from .constraints import tee_radius

    tees = cs.tees(net) if hasattr(cs, "tees") else {}
    if not tees:
        return {}
    c = cs.by_net(net)
    clr = c.clearance_mm.value if c is not None else 0.0
    ends: dict[str, set] = {}
    for it in scene.items:
        if it.kind != "track" or it.net != net or not it.link or it.copper is None or len(it.copper.pts) != 2:
            continue
        ends.setdefault(it.link, set()).update(it.copper.pts)
    out: dict = {}
    for station, leads in tees.items():
        trunk_keys = [t.key for t in cs.trunks(net, station)]
        lead_ends = [ends.get(lk.key, set()) for lk in leads]
        trunk_ends = set().union(*(ends.get(k, set()) for k in trunk_keys)) if trunk_keys else set()
        hit = sorted(set().union(*lead_ends) & trunk_ends)
        if not hit:
            seen: set = set()
            twice: set = set()
            for e in lead_ends:
                twice |= seen & e
                seen |= e
            hit = sorted(twice)
        if hit:
            w = max([lk.widest() for lk in leads] + [t.widest() for t in cs.trunks(net, station)])
            out[station] = (hit[0], tee_radius(clr, w))
    return out


def junction_rule(scene: "Scene", cs, net: str, lk, nc, *, tees=None, also: tuple[str, ...] = ()) -> JunctionRule | None:
    """The rule for one link of `net` (`lk` a `constraints.Link`, or None for an off-path link), or None
    when nothing on the net is foreign to it.

    The tee (owner, 2026-10-18; §1.2, §3.2): a multi-pad end station's leads and trunks touch one another only
    inside the tee's region (a disc around the tee point, `constraints.tee_radius`), a lead touches the rest of
    its net only inside its own pad, and nothing else of the net meets the station (the owner's words: "the junction
    rule allows exactly that merge and nothing else for the station"): a trunk does not touch the station's pads, and
    no other copper of the net ends on them or at the tee point. `tees` overrides the tee points read off the scene
    (`tee_points`: the router passes the point it is trying); `also` adds pads where the copper being laid may end."""
    c = cs.by_net(net)
    if c is None:
        return None
    if not c.fielded():
        # A path with no field still runs through its one-pad intermediate stations: its other links are foreign to
        # this one outside this link's own station pads (`Constraint.through_paths`). Nothing else on the net is.
        # Off-path copper of the net (a link the spanning tree adds, `lk` None: C4.1 to U1.12's escape via when the
        # path link to the pad found no room) may meet those paths' copper only inside their station pads.
        mine = lk.key if lk is not None else ""
        through = c.through_paths()
        if lk is None:
            f_links = frozenset(x.key for p in through for x in p.links)
            allowed = {x for p in through for st in p.stations for x in st}
        else:
            owner = next((p for p in through if any(x.key == mine for x in p.links)), None)
            if owner is None:
                return None
            f_links = frozenset(x.key for x in owner.links) - {mine}
            allowed = set(lk.a) | set(lk.b)
        if not f_links:
            return None
        shapes = tuple(it.copper for it in scene.items if it.kind == "pad" and it.net == net and it.copper is not None and it.owner.split("@")[0] in allowed)
        # Contact only, and only inside the pad itself (no dilation): stricter than the judge, which removes the pad
        # grown by the process floor (`chain_order`). With the net's clearance as the margin the router let link 1 end
        # on link 2's stub 0.08 mm past C4.1's edge, and their copper touched 0.24 mm out, past the judge's 0.127.
        # A path link also keeps off the net's unstamped copper outside its stations: a pair's trunk is laid by
        # `route_pairs` with no link key, and c3_usb's J1.A6 -> U3.1 joined USB_DP's U3.1 -> U1.27 trunk 1.36 mm short of
        # U3.1, so U3.1 hung off the feed (r3-grid). A spanning-tree link (`lk` None) may still meet it.
        return JunctionRule(net, mine, f_links, lk is not None, frozenset(), shapes, 0.0)
    sense = [p for p in c.paths if p.kind is not None]
    amps = [p for p in c.paths if p.amps is not None]
    all_keys = {x.key for p in c.paths for x in p.links}
    pads = {it.owner.split("@")[0] for it in scene.items if it.kind == "pad" and it.net == net}
    tee_of = cs.tees(net) if hasattr(cs, "tees") else {}
    points = tee_points(scene, cs, net) if tees is None else dict(tees)
    allowed: set[str] = set()
    discs: list[tuple[tuple[float, float], float]] = []
    f_links: set[str] = set()
    f_pads: set[str] = set()
    f_off = False
    mine = lk.key if lk is not None else ""
    owner_sense = next((p for p in sense if any(x.key == mine for x in p.links)), None) if lk is not None else None
    if owner_sense is not None and not lk.lead:
        f_off = True
        own = {x.key for x in owner_sense.links}
        f_links = all_keys - own
        st = {x for s in owner_sense.stations for x in s}
        f_pads = pads - st
        allowed = set(owner_sense.stations[0])
    elif lk is not None and lk.lead:
        # A lead: its own pad, and the tee's region where it meets the other leads and the trunk.
        f_off = True
        f_links = all_keys - {mine}
        allowed = set(lk.a) | set(also)
        f_pads = pads - allowed
        if lk.tee in points:
            discs.append(points[lk.tee])
    elif lk is not None and (lk.amps_written or any(s in tee_of for s in (lk.a, lk.b))):
        f_off = True
        f_links = all_keys - {mine}
        # A trunk meets its tee station only at the tee point: the station's pads are its leads'.
        allowed = {x for s in (lk.a, lk.b) if s not in tee_of for x in s} | set(also)
        f_pads = pads - allowed
        discs += [points[s] for s in (lk.a, lk.b) if s in tee_of and s in points]
    else:
        for p in sense:
            f_links |= {x.key for x in p.links}
            for s in p.stations[1:]:
                f_pads |= set(s)
            allowed |= set(p.stations[0])
        for p in amps:
            for x in p.links:
                if x.key != mine:
                    f_links.add(x.key)
                    if not x.lead:
                        allowed |= {y for s in (x.a, x.b) if s not in tee_of for y in s}
        # Nothing else of the net meets a tee station (its pads are its leads'), nor its tee.
        for station, leads in tee_of.items():
            if any(x.amps_written for x in leads):
                f_pads |= set(station)
                allowed -= set(station)
        f_links.discard(mine)
    if not f_links and not f_pads and not f_off:
        return None
    shapes = tuple(it.copper for it in scene.items if it.kind == "pad" and it.net == net and it.copper is not None and it.owner.split("@")[0] in allowed)
    shapes += tuple(Shape((qp(pt),), r) for pt, r in discs)
    return JunctionRule(net, mine, frozenset(f_links), f_off, frozenset(f_pads), shapes, nc.clearance_mm)


def link_clashes(scene: "Scene", pieces, net: str, rule: JunctionRule | None, ignore: frozenset[int] = frozenset()) -> int | None:
    """`JunctionRule.clashes`, or None when the link has no rule: the judge every router, relaxer and
    pattern site asks after `blocked` (§3.2)."""
    if rule is None:
        return None
    return rule.clashes(scene, pieces, ignore)


# --- the scene ------------------------------------------------------------------------------------


@dataclass
class Scene:
    """The board as obstacles, plus the numbers and the index every decision needs."""

    stack: Stackup
    cs: ConstraintSet
    table: ClearanceTable
    items: tuple[Item, ...]
    outline: Box  # the content rect inset by `stack.edge_clearance` exactly (A.4 rule 5)
    plane_of: dict[str, str]  # net -> the plane or pour layer it is welded to (C.2)
    layers: tuple[str, ...]
    grid: float  # pattern_grid(job): the patterns' candidate step, not the router's lattice
    feet: dict[str, Foot]
    zone_rules: tuple[ZoneRule, ...] = ()  # the filled zones' own fill numbers, read off the board
    pour_cuts: tuple[PourCut, ...] = ()  # what the fill keeps out of every pour besides foreign copper (`plane_fill`)
    _fills: dict = field(default_factory=dict, repr=False)  # `plane_fill`'s answers, by what they were computed from
    _cells: dict = field(default_factory=dict, repr=False)
    _max_r: float = 0.0  # the widest offset radius on the board; the query pad is built from it
    verdicts: object = field(default=None, repr=False)
    """The router's legality verdicts kept across links (`route_cost.Verdicts`), or None. `add` drops the
    ones the new copper could change; a fork starts without any."""
    _found: dict = field(default_factory=dict, repr=False)
    """`query`'s answers by (layer, cell range), emptied whenever the index changes (`_index`). A search
    asks the same few cell ranges again and again between two `add`s: the lattice step is a quarter of a
    cell, and a via or a slack probe grows its box by the same `_MAX_NEED` pad every time (the waist
    board, 2026-10-16: 7.0 M queries, 490 s of 2709 s)."""

    # -- the index -----------------------------------------------------------------------------

    def _index(self, items: Iterable[Item]) -> None:
        self._found.clear()
        for it in items:
            x0, y0, x1, y1 = it.box()
            for layer in sorted(it.layers):
                for cx in range(math.floor(x0 / CELL_MM), math.floor(x1 / CELL_MM) + 1):
                    for cy in range(math.floor(y0 / CELL_MM), math.floor(y1 / CELL_MM) + 1):
                        self._cells.setdefault((layer, cx, cy), []).append(it.id)

    def query(self, layer: str, box: Box, pad: float) -> tuple[int, ...]:
        """The ascending ids whose cells cover `box` grown by `pad` on `layer`.

        The caller passes `pad = max_need + max_item_r` so nothing near enough to matter is missed;
        a bucket answer is a superset and `clashes` does the exact test on what comes back.
        """
        x0, y0, x1, y1 = box_grow(box, pad)
        i0, i1, j0, j1 = math.floor(x0 / CELL_MM), math.floor(x1 / CELL_MM), math.floor(y0 / CELL_MM), math.floor(y1 / CELL_MM)
        key = (layer, i0, i1, j0, j1)
        got = self._found.get(key)
        if got is not None:
            return got
        found: set[int] = set()
        for cx in range(i0, i1 + 1):
            for cy in range(j0, j1 + 1):
                found.update(self._cells.get((layer, cx, cy), ()))
        got = tuple(sorted(found))
        self._found[key] = got
        return got

    def add(self, items: Iterable[Item]) -> tuple[Item, ...]:
        """Copper written mid-run: appended with ids above every existing id, in emission order, so
        an item's id never changes under a pattern that already asked about it."""
        added: list[Item] = []
        n = len(self.items)
        for i, it in enumerate(items):
            fresh = replace(it, id=n + i)
            added.append(fresh)
        self.items = self.items + tuple(added)
        self._index(added)
        self._max_r = max([self._max_r] + [s.r for it in added for s in (it.copper, it.hole, it.mask) if s is not None])
        if self.verdicts is not None:
            self.verdicts.added(self, added)
        return tuple(added)

    def retire(self, ids) -> None:
        """Take items out of play: each keeps its id and becomes kind `retired`, with no layers and no copper, so no
        question about the board finds it again (no query returns it as an
        obstacle again. Only the router's kept exits (`route_native.exit_keepouts`) are retired, when the net they
        were kept for starts routing; the verdicts near them are dropped as for an added item."""
        ids = set(ids)
        if not ids:
            return
        old = [it for it in self.items if it.id in ids]
        self.items = tuple(replace(it, kind="retired", layers=frozenset(), copper=None, hole=None, mask=None) if it.id in ids else it for it in self.items)
        self._found.clear()
        if self.verdicts is not None:
            self.verdicts.added(self, old)

    def fork(self) -> "Scene":
        """A copy a caller may add trial copper to and throw away: the items are immutable and shared,
        the index is copied (cell lists are the only mutable state). The native router tries a
        differential pair on a fork and adds it to the real scene only when every piece of it fits."""
        from dataclasses import replace as _replace

        twin = _replace(self, _cells={k: list(v) for k, v in self._cells.items()}, _found={}, _fills={}, verdicts=None)
        twin._max_r = self._max_r
        return twin

    def item_of(self, piece: Piece, *, reason: str = "") -> Item:
        """A `Piece` as an obstacle, so a pattern's own copper joins the scene it was judged against."""
        if piece.kind == "seg":
            return Item(
                0,
                "track",
                piece.net,
                frozenset({piece.layer}),
                track_shape(piece.a, piece.b, piece.w),
                None,
                None,
                piece.owner or f"{piece.net or 'no net'} {piece.reason} on {piece.layer}",
                reason=reason or piece.reason,
                locked=True,
                link=piece.link,
            )
        return Item(
            0,
            "via",
            piece.net,
            frozenset(self.layers),
            via_shape(piece.a, piece.w),
            circle_shape(piece.a[0], piece.a[1], piece.drill or 0.0),
            None,
            piece.owner or f"{piece.net or 'no net'} {piece.reason} via at ({piece.a[0]:g},{piece.a[1]:g})",
            reason=reason or piece.reason,
            locked=True,
            link=piece.link,
        )

    # -- the questions -------------------------------------------------------------------------

    def net_of(self, owner: str) -> str:
        for it in self.items:
            if it.owner == owner:
                return it.net
        return ""

    def pads_of(self, net: str) -> tuple[Item, ...]:
        return tuple(it for it in self.items if it.kind == "pad" and it.net == net)


def _layer_list(stack: Stackup) -> tuple[str, ...]:
    return tuple(stack.copper_layers())


def build_scene(design: Design, job: CompiledJob, cs: ConstraintSet, feet, *, extra: Iterable[Item] = (), zones: Sequence[ZoneRule] = ()) -> Scene:
    """The placed board as obstacles, from the Python model: `feet` (`foot_native.posed_feet`, each
    part's `.kicad_mod` posed by its `Pose`), the design's keepouts and rule areas, and the outline
    from `Board()`. Sorted, indexed, with its numbers attached. No board file is read.

    `extra` is copper already on the board as items (merged before the sort, so their ids are
    canonical too) and `zones` the pours' fill numbers; the route stage passes neither and adds its
    copper with `Scene.add` as it writes it. The lanes are `Foot.lane`'s, the same `Foot`s `fanout`
    escapes from and `route_checks` guards and `pcb_place.layout_report` reports on — one reading,
    `pcb_place.posed_feet_of`, so no second reading of a footprint can disagree (the third refutation
    round found the placer's reports still reading a board text's box, with the board-angle bug).
    """
    from .foot_native import pad_geoms_of
    from .pcb_place import posed_feet_of

    stack = get_stackup(job.stackup)
    layers = _layer_list(stack)
    table = clearance_table(cs)
    items: list[Item] = []
    ordered = sorted(feet, key=lambda f: f.ref)
    feet_by_ref: dict[str, Foot] = posed_feet_of(job, ordered)
    for pf in ordered:
        foot = feet_by_ref[pf.ref]
        items.extend(pad_items(pad_geoms_of(pf, layers), layers))
        for side, strip in sorted(lane_strips(foot).items()):
            # A lane is a policy obstacle, not copper: a piece may cross it and may not run along
            # it (A.7), which is the DS2 Addon's lesson — analog copper ran *along* a lane and
            # walled AVDD, DVDD and the UART pins in. `clashes` never refuses on a lane; the lane
            # rule is the caller's, and `lane_run_mm` is how it asks.
            items.append(Item(0, "lane", "", frozenset(layers), rect_shape((strip[0] + strip[2]) / 2.0, (strip[1] + strip[3]) / 2.0, strip[2] - strip[0], strip[3] - strip[1]), None, None, f"{pf.ref} lane {side}"))
    items.extend(extra)
    return _finish(design, job, cs, stack, layers, table, items, feet_by_ref, tuple(zones))


def _finish(design, job, cs, stack, layers, table, items, feet, zones) -> Scene:
    from .pcb_place import _board_of

    if getattr(job, "outline", None) is None:
        # A derived board's outline is set by placement (R) and the fit (O); a scene over no outline would span the frame.
        raise ValueError("the board has no Outline() and this job was not placed: a derived outline is set by the place stage (docs/board-outline.md B.3)")
    frame = _board_of(job)  # the job's outline (docs/board-outline.md PR 2); a keepout's numbers are frame coordinates
    regions = resolve_regions(frame, design.regions) if design.regions else {}
    cuts: list[PourCut] = []
    for ko in sorted(job.keepouts, key=lambda k: k.name):
        x0, y0, x1, y1 = resolve_keepout(ko, frame, regions)
        items.append(Item(0, "keepout", "", frozenset(layers), rect_shape((x0 + x1) / 2.0, (y0 + y1) / 2.0, x1 - x0, y1 - y0), None, None, f"keepout {ko.name}"))
        if "copper" in ko.no:
            # `place_native.place_objects` writes it `(copperpour not_allowed)` on these layers.
            from .place_native import _zone_layers

            cuts.append(PourCut(frozenset(_zone_layers(("F&B.Cu", "In1.Cu", "In2.Cu"), len(layers))), ((x0, y0), (x1, y0), (x1, y1), (x0, y1)), 0.0, f"keepout {ko.name}"))
    if job.constraints is not None and getattr(job, "outline", None) is not None:
        from .place_native import isolation_slots

        for sname, a, b in isolation_slots(job, cs, job.outline):
            (sx0, sx1), (sy0, sy1) = sorted((a[0], b[0])), sorted((a[1], b[1]))
            cuts.append(PourCut(frozenset(layers), ((sx0, sy0), (sx1, sy0), (sx1, sy1), (sx0, sy1)), stack.edge_clearance, f"the isolation slot of {sname}"))
    for area in cs.rule_areas:
        x0, y0, x1, y1 = area.box
        items.append(Item(0, "keepout", "", frozenset(layers), rect_shape((x0 + x1) / 2.0, (y0 + y1) / 2.0, x1 - x0, y1 - y0), None, None, f"rule area {area.name}"))
    content = content_rect(frame)  # the job's outline: declared, or R while routing (docs/board-outline.md B.3)
    e = stack.edge_clearance
    outline = (q(content.x0 + e), q(content.y0 + e), q(content.x1 - e), q(content.y1 - e))
    items.append(Item(0, "edge", "", frozenset(layers), rect_shape((outline[0] + outline[2]) / 2.0, (outline[1] + outline[3]) / 2.0, outline[2] - outline[0], outline[3] - outline[1]), None, None, "board edge"))
    ordered = tuple(
        replace(it, id=i)
        for i, it in enumerate(sorted(items, key=_sort_key))
    )
    scene = Scene(
        stack=stack,
        cs=cs,
        table=table,
        items=ordered,
        outline=outline,
        plane_of=_plane_of(stack, plane_targets(job)),
        layers=layers,
        grid=pattern_grid(job),
        feet=feet,
        zone_rules=zones,
        pour_cuts=tuple(cuts),
    )
    scene._index(ordered)
    scene._max_r = max([0.0] + [s.r for it in ordered for s in (it.copper, it.hole, it.mask) if s is not None])
    return scene


# --- A.4: the five rules --------------------------------------------------------------------------


def _piece_shapes(scene: Scene, p: Piece) -> tuple[Shape | None, Shape | None, frozenset[str]]:
    it = scene.item_of(p)
    return (it.copper, it.hole, it.layers)


def _max_r(scene: Scene) -> float:
    """The widest offset radius anything on the board carries, which is what a query box has to grow
    by on top of the clearance. Kept on the `Scene` and refreshed by `add`, because recomputing it
    per candidate makes every pattern O(items) in the scene it is only asking a local question of."""
    return scene._max_r


def _pair_clashes(table: ClearanceTable, net: str, cu: Shape | None, hole: Shape | None, layers: frozenset[str], mask_margin: float, it: Item) -> list[Clash]:
    """A.4 rules 1 to 4 for one candidate against one item, in A.4's order.

    Two items on the same non-empty net skip rules 1 and 4 but **never** rules 2 or 3: a hole is a
    hole whatever it is connected to, and `rule_severities.hole_to_hole` is `error` in every example
    `.kicad_pro`.
    """
    out: list[Clash] = []
    same = bool(net) and it.net == net
    shared = bool(layers & it.layers)
    need, why = table.between(net, it.net)
    if it.kind == "keepout":
        # A rule area keeps copper out of itself and asks no clearance around it (KiCad's `items_not_allowed`: the
        # item's shape against the area's), as `free_intervals` already measured it. Until ai-tools round 6 it was
        # held to the net's clearance to a no-net neighbour: a `pcbc tool reserve` spot, which already carries its
        # via's clearance in its outline, kept a 0.16 mm tap stub 0.146 mm from it out (0.2 needed), so one GND
        # spot inside node's thermal land left U1.49's corner pad untapped and unroutable, GND unfinished, and every
        # GND tap and thermal via off the board (the checker's R1node).
        need, why = 0.0, "a rule area: KiCad keeps an item out of it and asks no clearance (items_not_allowed)"
    if not same and shared and cu is not None and it.copper is not None and not clears(cu, it.copper, need):
        out.append(Clash(it, gap(cu, it.copper), need, it.at(), "copper", why))
    # Rule 2 skips a same-net pair, because KiCad's `hole_clearance` does: a hole inside its own
    # net's copper is the connection, not a violation — the barrel is plated to it. A.4's table says
    # rule 2 never skips, and that reading is not a superset but a modelling error: measured on the
    # four routed examples it refuses 21 pieces on buck, 65 on c3_usb and 161 on node, every one of
    # them a track landing on its own via and every one of them passed by KiCad, and it would make
    # a plane tap — a via in the pad it is welding — impossible to emit. Rule 3 below does NOT skip:
    # two holes are a drilling constraint whatever they are connected to.
    if not same and shared and hole is not None and it.copper is not None and not clears(hole, it.copper, table.hole_to_copper()):
        out.append(Clash(it, gap(hole, it.copper), table.hole_to_copper(), it.at(), "hole_to_copper", "stackup.hole_clearance"))
    if not same and shared and cu is not None and it.hole is not None and not clears(cu, it.hole, table.hole_to_copper()):
        out.append(Clash(it, gap(cu, it.hole), table.hole_to_copper(), it.at(), "hole_to_copper", "stackup.hole_clearance"))
    if hole is not None and it.hole is not None and not clears(hole, it.hole, table.hole_to_hole()):
        out.append(Clash(it, gap(hole, it.hole), table.hole_to_hole(), it.at(), "hole_to_hole", "stackup.hole_to_hole"))
    if not same and shared and cu is not None and table.mask_bridge() > 0.0:
        mine = _mask_of(cu, mask_margin) or cu
        theirs = it.mask_shape()
        if theirs is not None and not clears(mine, theirs, table.mask_bridge()):
            out.append(Clash(it, gap(mine, theirs), table.mask_bridge(), it.at(), "mask", "stackup.mask_bridge_min"))
    return out


def _edge_clash(scene: Scene, shapes) -> Clash | None:
    """A.4 rule 5: the candidate's copper **and** its hole inside `scene.outline`, which is the
    content rect inset by `stack.edge_clearance` exactly — KiCad measures to the nominal Edge.Cuts
    line and ignores the outline's stroke (measured, A.4 rule 5)."""
    edge = next((it for it in scene.items if it.kind == "edge"), None)
    if edge is None:
        return None
    for shape in shapes:
        if shape is None:
            continue
        b = aabb(shape)
        over = min(b[0] - scene.outline[0], b[1] - scene.outline[1], scene.outline[2] - b[2], scene.outline[3] - b[3])
        if over < -_TOL:
            return Clash(edge, round(scene.table.edge() + over, 4), scene.table.edge(), ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0), "edge", "stackup.edge_clearance")
    return None


def _union(a: Box, b: Box) -> Box:
    return (min(a[0], b[0]), min(a[1], b[1]), max(a[2], b[2]), max(a[3], b[3]))


def _near(scene: Scene, layers: frozenset[str], box: Box, pad: float) -> list[int]:
    seen: set[int] = set()
    ids: list[int] = []
    for layer in sorted(layers):
        for i in scene.query(layer, box, pad):
            if i not in seen:
                seen.add(i)
                ids.append(i)
    return sorted(ids)


def clashes(scene: Scene, pieces: Sequence[Piece], net: str, *, ignore: frozenset[int] = frozenset()) -> tuple[Clash, ...]:
    """Every rule of A.4 that every piece fails, in item order, applied in A.4's order."""
    out: list[Clash] = []
    pad = _max_r(scene) + _MAX_NEED
    table = scene.table
    floor = max(table.hole_to_copper(), table.hole_to_hole(), table.mask_bridge())
    for p in pieces:
        cu, hole, layers = _piece_shapes(scene, p)
        box = aabb(cu) if cu is not None else aabb(hole)
        whole = box if hole is None or cu is None else _union(box, aabb(hole))
        for i in _near(scene, layers, box, pad):
            if i in ignore:
                continue
            it = scene.items[i]
            if it.kind in ("lane", "edge"):
                # A lane is crossed, not cleared (A.7): `lane_run_mm` is its own question, and the
                # edge is containment rather than a pairwise distance.
                continue
            # No rule of `_pair_clashes` asks for more than the largest of its numbers (plus `EPS_MM`,
            # which `clears` adds), and every shape it compares lies inside these two boxes, radii
            # included: boxes that far apart decide every rule as `clears` would (`far_apart`).
            need = 0.0 if (net and it.net == net) else table.between(net, it.net)[0]
            if far_apart(whole, it.box(), max(need, floor) + EPS_MM):
                continue
            out.extend(_pair_clashes(table, net, cu, hole, layers, 0.0, it))
        clash = _edge_clash(scene, (cu, hole))
        if clash is not None:
            out.append(clash)
    return tuple(out)


def audit(scene: Scene, *, kinds: tuple[str, ...] = ("track", "via")) -> tuple[tuple[Item, Clash], ...]:
    """Every item of `kinds` against everything else on the board, as one pass with the same rules
    and the same table — D.1 item 1, and the engine of D.2's agreement test.

    One pass rather than incremental checks on purpose: an ordering bug in the incremental path
    cannot hide from it. A pair is reported once, from the lower id, so the answer is a set of
    findings about the board and not two views of each finding.
    """
    out: list[tuple[Item, Clash]] = []
    pad = _max_r(scene) + _MAX_NEED
    for sub in scene.items:
        if sub.kind not in kinds:
            continue
        box = sub.box()
        for i in _near(scene, sub.layers, box, pad):
            it = scene.items[i]
            if it.id == sub.id or it.kind in ("lane", "edge"):
                continue
            if it.kind in kinds and it.id < sub.id:
                continue  # reported already, from the other side
            margin = sub.mask.r - sub.copper.r if (sub.mask is not None and sub.copper is not None) else 0.0
            for c in _pair_clashes(scene.table, sub.net, sub.copper, sub.hole, sub.layers, margin, it):
                out.append((sub, c))
        clash = _edge_clash(scene, (sub.copper, sub.hole))
        if clash is not None:
            out.append((sub, clash))
    return tuple(out)


def blocked(scene: Scene, pieces: Sequence[Piece], net: str, *, ignore: frozenset[int] = frozenset()) -> Clash | None:
    """The worst clash by `(need - have)` descending, then `item.id` ascending. None when it fits.

    The advisory rules of `ADVISORY` are reported by `clashes` and never block: a candidate that
    fails only the mask rule is accepted and emits a `style:` note (A.4 rule 4).
    """
    hard = [c for c in clashes(scene, pieces, net, ignore=ignore) if c.rule not in ADVISORY]
    if not hard:
        return None
    return sorted(hard, key=lambda c: (-(c.need - c.have), c.item.id, c.rule))[0]


def lane_run_mm(scene: Scene, a: Pt, b: Pt, *, owner: str = "") -> tuple[float, str]:
    """The longest run this segment makes **along** any fanout lane, and whose lane it is.

    A piece may cross a lane and may not run along it: forbidding crossing outright would cut
    c3_usb's board in half along `J1`'s 1.4515 mm lane, while running along one is what walled the
    DS2 Addon's AVDD, DVDD and UART pins in (`docs/copper-plan.md` line 191). The threshold is
    `lane_width + w + 2 * scene.grid`, and the lane's owner is exempt in its own lane.
    """
    from .route_geom import clip_len_in_box

    worst, who = 0.0, ""
    for it in scene.items:
        if it.kind != "lane" or (owner and it.owner.startswith(f"{owner} ")):
            continue
        box = aabb(it.copper)
        run = clip_len_in_box(a, b, box)
        if run > worst:
            worst, who = run, it.owner
    return (round(worst, 4), who)


# --- A.7: pad exits -------------------------------------------------------------------------------


@dataclass(frozen=True)
class Exit:
    """Where a pattern's copper leaves a pad, and which way it is pointing when it does."""

    at: Pt
    dir: tuple[int, int]  # (+-1, 0) or (0, +-1)
    stub: tuple[Pt, ...]  # pad centre -> at, on the pad's layer, at the net's width
    side: str  # "right" | "left" | "down" | "up"
    width: float
    layer: str


_SIDES = {"right": (1, 0), "left": (-1, 0), "down": (0, 1), "up": (0, -1)}
_SIDE_ORDER = ("right", "left", "down", "up")


def pad_exits(scene: Scene, pad: Item, width: float, layer: str, *, check: bool = True) -> tuple[Exit, ...]:
    """Where copper may leave this pad, in a fixed deterministic order and no scoring.

    A pattern never starts a track at a pad centre and aims at another pad centre: measured on the
    placed boards, buck's straight `EN` centre line passes 0.0892 mm from `U1.4 [FB]` against the
    0.2 mm the Default/Analog pair needs, and node's `LED` line passes 0.1367 mm from an unbound
    pad (A.7). The distance out is the pad's own half extent, plus the widest clearance this net
    owes anything on that footprint, plus half the track — floored at `MICRO_MM`, which is what
    guarantees no pattern stub can fire `track_segment_length (min 0.2mm)`.

    The order is: the pad's fanout escape side when `Foot.escape` names one, because a closed row
    can only go straight out and that is the side `fanout.py` already spent the lane on; then
    outward, the axis direction maximising `(pad_centre - footprint_centre) . dir`, then the rest by
    the same dot product with ties broken right, left, down, up.
    """
    ref = pad.owner.split(".")[0]
    foot = scene.feet.get(ref)
    num = pad.owner.split(".", 1)[1] if "." in pad.owner else ""
    cx, cy = pad.at()
    box = pad.box()
    worst = 0.0
    if foot is not None:
        for other in foot.pads:
            if other.net and other.net != pad.net:
                worst = max(worst, scene.table.between(pad.net, other.net)[0])
    worst = max(worst, scene.table.between(pad.net, "")[0])
    order: list[str] = []
    if foot is not None and num in foot.escape:
        wx, wy = _rotate(*_EDGE_OUT[foot.escape[num]], foot.rot)
        order.append(min(_SIDE_ORDER, key=lambda s: (-(_SIDES[s][0] * wx + _SIDES[s][1] * wy), _SIDE_ORDER.index(s))))
    fx, fy = foot.center() if foot is not None else (cx, cy)
    order += sorted(
        (s for s in _SIDE_ORDER if s not in order),
        key=lambda s: (-((cx - fx) * _SIDES[s][0] + (cy - fy) * _SIDES[s][1]), _SIDE_ORDER.index(s)),
    )
    mine = frozenset(it.id for it in scene.items if it.owner == pad.owner)
    out: list[Exit] = []
    for side in order:
        dx, dy = _SIDES[side]
        half = (box[2] - box[0]) / 2.0 if dx else (box[3] - box[1]) / 2.0
        # `EPS_MM` is here because `clears` is one-sided: it wants `need + EPS_MM`, so a stub placed
        # at exactly `need` is copper this module's own judge refuses. The case is not a corner one —
        # it is every two-pad passive and every IC row, where the pad beside this one is the same size
        # and sits at the same offset, so a link leaving at this distance runs past it at exactly the
        # clearance. Measured: blinky's `LED` had all sixteen of its candidates refused at
        # `0.2 mm of the 0.2 mm` before this term. `free_intervals` carries the same term for the same
        # reason.
        d = max(half + worst + width / 2.0 + EPS_MM, MICRO_MM)
        at = qp((cx + dx * d, cy + dy * d))
        ex = Exit(at=at, dir=(dx, dy), stub=(qp((cx, cy)), at), side=side, width=width, layer=layer)
        if check:
            # Every exit is judged as a piece, and a blocked one is dropped: a stub out of a pad is
            # copper like any other, and an exit that cannot be drawn is not an exit. The pad's own
            # items are ignored (the stub starts inside them by construction) and nothing else is —
            # a stub that would cross the footprint's neighbouring pad is exactly the refusal A.7
            # asks for. `check=False` gives the unfiltered order, which is what a refusal message
            # needs to say which exit got furthest.
            piece = seg_piece(pad.net, "exit", layer, ex.stub[0], ex.stub[1], width, owner=pad.owner)
            if blocked(scene, [piece], pad.net, ignore=mine) is not None:
                continue
        out.append(ex)
    return tuple(out)


# --- A.8: free intervals --------------------------------------------------------------------------

_AXES = ("x", "y", "u", "v")


def _project(box: Box, axis: str) -> tuple[tuple[float, float], tuple[float, float]]:
    """(along, across) extents of a box on one of the four axes.

    A diagonal is the world transformed by `u = x + y`, `v = x - y`: no sqrt(2) on the coordinates,
    so 4 dp stays exact, and `half` and `need` carry the sqrt(2) instead.
    """
    x0, y0, x1, y1 = box
    if axis == "x":
        return ((x0, x1), (y0, y1))
    if axis == "y":
        return ((y0, y1), (x0, x1))
    us = (x0 + y0, x0 + y1, x1 + y0, x1 + y1)
    vs = (x0 - y0, x0 - y1, x1 - y0, x1 - y1)
    if axis == "u":
        return ((min(us), max(us)), (min(vs), max(vs)))
    return ((min(vs), max(vs)), (min(us), max(us)))


def free_intervals(
    axis: str,
    span: tuple[float, float],
    window: tuple[float, float],
    half: float,
    net: str,
    scene: Scene,
    layer: str,
) -> tuple[tuple[float, float], ...]:
    """Which perpendicular offsets a track of half-width `half` can take across `span` on `layer`.

    One closed-form slab sweep, O(obstacles in the band): every obstacle whose extent along `axis`
    overlaps `span` grown by `half + need` blocks the interval `[c0 - half - need, c1 + half + need]`
    across; merge, complement inside `window`, drop anything narrower than `scene.grid`, round to
    4 dp. Same-net obstacles contribute nothing. This is not a search — it returns the whole answer
    at once, which is what lets a refusal say a number the AI can act on ("the widest free lane
    across x = 2.45..19.56 is 0.43 mm at y = 13.10").
    """
    if axis not in _AXES:
        raise ValueError(f"axis is one of {_AXES}, got {axis!r}")
    scale = math.sqrt(2.0) if axis in ("u", "v") else 1.0
    lo, hi = min(span), max(span)
    w0, w1 = min(window), max(window)
    blocked_spans: list[tuple[float, float]] = []
    for it in scene.items:
        if it.kind in ("lane", "edge") or layer not in it.layers:
            continue
        if bool(net) and it.net == net:
            continue
        need = (scene.table.between(net, it.net)[0] if it.kind != "keepout" else 0.0) * scale
        # `clears` carries EPS_MM on the strict side, so an offset exactly on a blocked interval's
        # boundary is refused by the rule this is supposed to answer for. The blocked interval
        # carries the same epsilon and the free one is rounded INWARD, so every offset this returns
        # is one `clears` agrees with — measured by sweeping node at 0.01 mm, where the only two
        # disagreements were the two interval endpoints themselves.
        pad = half * scale + need + EPS_MM
        along, across = _project(it.box(), axis)
        if along[1] < lo - pad or along[0] > hi + pad:
            continue
        blocked_spans.append((across[0] - pad, across[1] + pad))
    blocked_spans.sort()
    merged: list[list[float]] = []
    for a, b in blocked_spans:
        if merged and a <= merged[-1][1] + _TOL:
            merged[-1][1] = max(merged[-1][1], b)
        else:
            merged.append([a, b])
    free: list[tuple[float, float]] = []
    cursor = w0
    for a, b in merged:
        if a > cursor + _TOL:
            free.append((cursor, min(a, w1)))
        cursor = max(cursor, b)
        if cursor >= w1:
            break
    if cursor < w1 - _TOL:
        free.append((cursor, w1))
    out: list[tuple[float, float]] = []
    for a, b in free:
        lo = math.ceil(a * 1e4 - _TOL) / 1e4  # inward: never wider than the truth
        hi = math.floor(b * 1e4 + _TOL) / 1e4
        if hi - lo >= scene.grid - _TOL and hi > lo:
            out.append((round(lo, 4), round(hi, 4)))
    return tuple(out)


def clear_runs(
    axis: str,
    span: tuple[float, float],
    offset: float,
    half: float,
    net: str,
    scene: Scene,
    layer: str,
    *,
    ignore: frozenset[int] = frozenset(),
) -> tuple[tuple[float, float], ...]:
    """The dual of `free_intervals`: which stretches **along** one fixed line are clear.

    `free_intervals` fixes the stretch and asks which perpendicular offsets are free — the question a
    trunk asks when it is choosing where to sit. A guard has no such choice: `Guard()` names a net,
    the net has a path, and the offset is arithmetic (`patterns.stitch.guard_offset`). What is left to
    ask is the other half of the same slab sweep — *given* this line, which parts of it are clear —
    and that is the question `docs/r2-design.md` B.6's partial rule is made of: a guard drops a
    blocked stretch instead of failing, so somebody has to say where the blocked stretches are.

    **The epsilon discipline is `free_intervals`' verbatim, and it is copied rather than shared.**
    `pad = half * scale + need + EPS_MM`, merge with `_TOL`, complement inside the span, drop anything
    narrower than `scene.grid`, round each surviving endpoint **inward** to 4 dp. Every value returned
    is therefore one `clears` agrees with, which is what makes this a proposer and `clears` still the
    judge (`test_guard.py::test_clear_runs_agrees_with_clears` sweeps it at 0.01 mm the way A.8
    calibrated `free_intervals`). Copied because the two functions differ in exactly one line — which
    projection is tested against the fixed value and which is returned — and a shared helper
    parameterised on that line would be longer than both and would put `free_intervals`, which four
    patterns rest on, inside a refactor this slice has no reason to make.

    `axis` is `"x"`, `"y"`, `"u"` or `"v"`; for a diagonal the world is the same transform, `u = x + y`
    and `v = x - y`, so `span` and the return are in that coordinate and a millimetre along the leg is
    **two** of its units — the caller converts, because only the caller knows the leg's own direction.
    Lanes and the edge are skipped exactly as `free_intervals` skips them: a lane is `lane_ok`'s
    question and the outline is rule 5's, both asked of the finished candidate by `blocked`.

    `ignore` is `clashes`' own parameter and it exists for one measured reason. `_project` takes an
    item's **axis-aligned bounding box**, which on a diagonal axis is a strict and sometimes very loose
    superset: a 45 degree track's box is a square, so its `v` extent spans the whole run and it reports
    as blocking every millimetre of a `u` sweep beside it. Measured 2026-09-21 on
    `tests/fixtures/guard/guard.py`, `SIG2`'s own 3.7 mm diagonal leg blocked **all** of its own
    flank that way, at an offset computed to clear it by 0.19 mm. A caller that has already solved the
    distance to a piece of copper exactly may say so here; `blocked` still judges the finished
    candidate against that very copper, so this loosens the **proposal** and never the decision.
    """
    if axis not in _AXES:
        raise ValueError(f"axis is one of {_AXES}, got {axis!r}")
    scale = math.sqrt(2.0) if axis in ("u", "v") else 1.0
    lo, hi = min(span), max(span)
    blocked_spans: list[tuple[float, float]] = []
    for it in scene.items:
        if it.kind in ("lane", "edge") or layer not in it.layers or it.id in ignore:
            continue
        if bool(net) and it.net == net:
            continue
        need = (scene.table.between(net, it.net)[0] if it.kind != "keepout" else 0.0) * scale
        pad = half * scale + need + EPS_MM
        along, across = _project(it.box(), axis)
        # The one line that differs from `free_intervals`: there the obstacle is tested against the
        # *stretch* and contributes an interval across; here it is tested against the *offset* and
        # contributes an interval along.
        if across[1] < offset - pad or across[0] > offset + pad:
            continue
        blocked_spans.append((along[0] - pad, along[1] + pad))
    blocked_spans.sort()
    merged: list[list[float]] = []
    for a, b in blocked_spans:
        if merged and a <= merged[-1][1] + _TOL:
            merged[-1][1] = max(merged[-1][1], b)
        else:
            merged.append([a, b])
    free: list[tuple[float, float]] = []
    cursor = lo
    for a, b in merged:
        if a > cursor + _TOL:
            free.append((cursor, min(a, hi)))
        cursor = max(cursor, b)
        if cursor >= hi:
            break
    if cursor < hi - _TOL:
        free.append((cursor, hi))
    out: list[tuple[float, float]] = []
    for a, b in free:
        c0 = math.ceil(a * 1e4 - _TOL) / 1e4  # inward: never longer than the truth
        c1 = math.floor(b * 1e4 + _TOL) / 1e4
        if c1 - c0 >= scene.grid - _TOL and c1 > c0:
            out.append((round(c0, 4), round(c1, 4)))
    return tuple(out)


@dataclass(frozen=True)
class Run:
    """One unbranched run of a net's own track copper on one layer, as an ordered polyline.

    A *run* is what a guard offsets and what a report measures: the copper between two places where
    the net stops being a line — a pad, a via, a junction where three tracks meet. It is the scene's
    answer to the question `route_verify.paths_of` answers about a pattern's `Piece`s, and the two
    are deliberately the same walk written twice over different inputs, because they are asked at
    different times: `paths_of` judges copper before it is written and this reads copper that is.
    """

    net: str
    layer: str
    pts: tuple[Pt, ...]  # the centreline, in order
    ids: tuple[int, ...]  # the scene items it is made of, in path order
    widths: tuple[float, ...]  # one per leg, in path order

    @property
    def mm(self) -> float:
        return sum(math.dist(self.pts[i], self.pts[i + 1]) for i in range(len(self.pts) - 1))


def net_runs(scene: Scene, net: str, layer: str | None = None) -> tuple[Run, ...]:
    """Every run of `net`'s track copper, sorted, with the items each is made of.

    Walked from every endpoint that is not a plain pass-through, exactly as `route_verify.paths_of`
    walks a pattern's pieces: **a vertex where three tracks meet is a junction and ends the chains
    that reach it**, which is what a spine rib, a chain tap or a T off a rail looks like. A run with
    no such endpoint at all is a closed loop, and it starts at its smallest vertex so the answer is a
    function of the copper rather than of the order the file happened to list it in.

    Sorted throughout — the legs by `(a, b)`, the runs by `(layer, pts)` — and canonicalised so a run
    reads from its smaller endpoint. Two boards with the same copper written in a different order give
    the same tuple, which is what a pattern reading this needs and what `free_intervals` gets for free
    by being closed-form.
    """
    want = (layer,) if layer is not None else scene.layers
    out: list[Run] = []
    for L in want:
        legs: list[tuple[Pt, Pt, float, int]] = []
        for it in scene.items:
            if it.kind != "track" or it.net != net or it.copper is None or L not in it.layers:
                continue
            pts = it.copper.pts
            if len(pts) != 2:
                continue  # a track is a capsule over two points; anything else is not one
            a, b = (pts[0], pts[1]) if pts[0] <= pts[1] else (pts[1], pts[0])
            legs.append((a, b, round(it.copper.r * 2.0, 4), it.id))
        if not legs:
            continue
        legs.sort(key=lambda g: (g[0], g[1], g[3]))
        adj: dict[Pt, list[int]] = {}
        for i, (a, b, _w, _id) in enumerate(legs):
            adj.setdefault(a, []).append(i)
            adj.setdefault(b, []).append(i)
        seen: set[int] = set()
        starts = [pt for pt in sorted(adj) if len(adj[pt]) != 2] or sorted(adj)[:1]
        for start in starts:
            for first in sorted(adj[start]):
                if first in seen:
                    continue
                chain = [start]
                used: list[int] = []
                here, leg = start, first
                while True:
                    seen.add(leg)
                    used.append(leg)
                    a, b, _w, _id = legs[leg]
                    nxt = b if a == here else a
                    chain.append(nxt)
                    here = nxt
                    if len(adj.get(here, ())) != 2:
                        break
                    onward = [j for j in adj[here] if j != leg]
                    if not onward or onward[0] in seen:
                        break
                    leg = onward[0]
                pts = tuple(chain)
                ids = tuple(legs[j][3] for j in used)
                widths = tuple(legs[j][2] for j in used)
                if pts[0] > pts[-1]:
                    pts, ids, widths = tuple(reversed(pts)), tuple(reversed(ids)), tuple(reversed(widths))
                out.append(Run(net=net, layer=L, pts=pts, ids=ids, widths=widths))
    return tuple(sorted(out, key=lambda r: (r.layer, r.pts)))


# --- A.9: what is still open ---------------------------------------------------------------------


def _touch(a: Item, b: Item) -> bool:
    if not (a.layers & b.layers) or a.copper is None or b.copper is None:
        return False
    return gap(a.copper, b.copper) <= 0.0


def owned_planes(scene: Scene, net: str) -> frozenset[str]:
    """The layers `net` owns as a plane: on a board of more than two copper layers, a layer a pour of `net`
    covers (one that joins pads: not `connect="none"`) where no other net has a pour or a plane — so no
    other net's copper may run there (`route_native.route_layers`) and nothing cuts the fill into pieces
    but its own outline, antipads, rule areas and slots. An item of `net` with copper on such a layer is
    joined by the pour **where the fill reaches it**: a through-hole pad's barrel lands in it, as a via's
    does, and two items are joined when one island of the fill touches both (`plane_fill`, used by
    `components`, `route_native._net_groups` and `route_native.open_links`). A pour over half the board, or
    a plane a rule area cuts in two, joins only what each island touches (2026-10-17).

    A pour on a layer signals share (the back pour of a two-layer board) owns nothing: tracks of other
    nets can cut it into islands, and a pad on it is joined only by copper the router lays or the tap
    pattern's via (2026-10-16, the waist board: 26 DGND tracks between header pads already on the In2.Cu
    plane, one of them 84.8 mm)."""
    if len(scene.layers) <= 2:
        return frozenset()
    mine = {z.layer for z in scene.zone_rules if z.net == net and z.connect != "none"}
    if not mine:
        return frozenset()
    taken = {z.layer for z in scene.zone_rules if z.net != net} | {L for n, L in scene.plane_of.items() if n != net}
    return frozenset(L for L in mine if L not in taken and L in scene.layers)


PLANE_CELL_MM = 0.1
"""The cell `plane_fill` rasters an owned plane at, in mm. Coarser only ever splits the fill (a cell is
copper only when a disc covering it clears everything), so the error joins fewer pads than KiCad does —
the router then lays a link the plane would have made — and never one KiCad leaves open."""


@dataclass(frozen=True)
class PlaneFill:
    """The copper KiCad's fill will keep of `net`'s pours on `layer`, as a raster of cells labelled by
    island (`plane_fill`). `label[i + j * nx]` is the island of the cell at column i, row j, or -1 where
    there is no copper. Every labelled cell is wholly inside the fill, and two 4-adjacent labelled cells
    are joined by it (`plane_fill` has the argument)."""

    net: str
    layer: str
    cell: float
    x0: float
    y0: float
    nx: int
    ny: int
    label: tuple[int, ...]

    def islands_of(self, shape: Shape, reach: float = 0.0) -> frozenset[int]:
        """The islands whose copper touches `shape` (or comes within `reach` of it): a cell joins when the
        shape's nearest point is within half a cell of its centre, i.e. inside the cell, which is copper.
        This is a solid joint; a pad under a thermal connection joins by its spokes (`pad_spokes`)."""
        c = self.cell
        lim = c / 2.0 + reach
        bx0, by0, bx1, by1 = aabb(shape)
        i0 = max(int(math.floor((bx0 - lim - self.x0) / c)), 0)
        i1 = min(int(math.floor((bx1 + lim - self.x0) / c)), self.nx - 1)
        j0 = max(int(math.floor((by0 - lim - self.y0) / c)), 0)
        j1 = min(int(math.floor((by1 + lim - self.y0) / c)), self.ny - 1)
        out: set[int] = set()
        for j in range(j0, j1 + 1):
            cy = self.y0 + (j + 0.5) * c
            row = j * self.nx
            for i in range(i0, i1 + 1):
                k = self.label[row + i]
                if k < 0 or k in out:
                    continue
                if _pt_shape_d(self.x0 + (i + 0.5) * c, cy, shape) <= lim:
                    out.add(k)
        return frozenset(out)

    def islands(self) -> int:
        return len({k for k in self.label if k >= 0})


def _pt_shape_d(px: float, py: float, s: Shape) -> float:
    """The distance from a point to a shape's copper (`hull + disc(r)`); negative inside by up to r."""
    pts = s.pts
    n = len(pts)
    if n == 1:
        return math.hypot(px - pts[0][0], py - pts[0][1]) - s.r
    if n >= 3:
        inside = True
        for k in range(n):
            ax, ay = pts[k]
            bx, by = pts[(k + 1) % n]
            if (bx - ax) * (py - ay) - (by - ay) * (px - ax) < 0.0:
                inside = False
                break
        if inside:
            return -s.r
    best = math.inf
    for k in range(n if n >= 3 else 1):
        ax, ay = pts[k]
        bx, by = pts[(k + 1) % n]
        dx, dy = bx - ax, by - ay
        ll = dx * dx + dy * dy
        tt = 0.0 if ll <= 0.0 else max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / ll))
        ex, ey = ax + tt * dx - px, ay + tt * dy - py
        d2 = ex * ex + ey * ey
        if d2 < best:
            best = d2
    return math.sqrt(best) - s.r


def _seg_d(px: float, py: float, a: Pt, b: Pt) -> float:
    dx, dy = b[0] - a[0], b[1] - a[1]
    ll = dx * dx + dy * dy
    tt = 0.0 if ll <= 0.0 else max(0.0, min(1.0, ((px - a[0]) * dx + (py - a[1]) * dy) / ll))
    return math.hypot(a[0] + tt * dx - px, a[1] + tt * dy - py)


def plane_fill(scene: Scene, net: str, layer: str, *, cell: float = PLANE_CELL_MM) -> PlaneFill | None:
    """Where KiCad's fill of `net`'s pours on `layer` will be copper, and which of it is one island; None
    when the net has no pour there that joins pads.

    KiCad pours each zone inside its outline and the board edge less the edge clearance, keeps out of every
    rule area that forbids pours and every slot, cuts an antipad round every foreign item (its copper grown
    by the larger of the zone's clearance and the clearance table's, its drill by the hole clearance), then
    deflates the result by half `min_thickness` and inflates it back, which deletes every neck thinner than
    `min_thickness`, and deletes every island no item of the net touches (`island_removal_mode 0`). A pad of
    the net under a thermal connection (`pad_connection`) is knocked out by its copper grown by the thermal
    gap, as KiCad's `knockoutThermalReliefs` does, and one under no connection by the zone's clearance; the
    spokes that cross the gap are `pad_spokes`' business, and none of their copper is in the raster, which
    only ever splits it further (2026-10-20: the ring was never cut, and a 1 mm GND strip ending at a round
    pad counted the pad joined where KiCad's 45-degree spokes all missed the strip and found it open).

    The raster is sound, not exact: a cell is copper only when the disc of radius `r = max(min_thickness / 2,
    cell * sqrt(2) / 2)` round its centre clears all of that. The disc covers the cell, and a disc that
    clears every cut is inside the deflate-inflate result, so the cell is copper; two 4-adjacent cells' discs
    overlap (their centres are one cell apart, less than 2r), so they are one island. KiCad's fill can only
    be larger, and the error joins fewer pads than KiCad would (the router then lays a link), never more
    (2026-10-17: `owned_planes` joined every pad on its layer, and a partial pour or a rule area across the
    plane left a pad open that the router had counted joined — `tests/test_plane_fill.py`).

    Cached on the scene by what it was computed from: the scene only grows (`Scene.add`), so its item count,
    with its zone rules and pour cuts, names the answer."""
    rules = [z for z in scene.zone_rules if z.net == net and z.layer == layer and z.connect != "none"]
    if not rules or layer not in scene.layers:
        return None
    key = (net, layer, round(cell, 6), len(scene.items), tuple(scene.zone_rules), scene.pour_cuts)
    got = scene._fills.get(key)
    if got is not None:
        return got
    ox0, oy0, ox1, oy1 = scene.outline
    min_t = max(z.min_thickness for z in rules)
    zclear = max(z.pad_clearance for z in rules)
    r = max(min_t / 2.0, cell * math.sqrt(0.5)) + 1e-6
    polys = [tuple(z.points) if len(z.points) >= 3 else ((ox0, oy0), (ox1, oy0), (ox1, oy1), (ox0, oy1)) for z in rules]
    bx0 = max(ox0, min(x for poly in polys for x, _y in poly))
    by0 = max(oy0, min(y for poly in polys for _x, y in poly))
    bx1 = min(ox1, max(x for poly in polys for x, _y in poly))
    by1 = min(oy1, max(y for poly in polys for _x, y in poly))
    nx = max(int(math.ceil((bx1 - bx0) / cell)), 1)
    ny = max(int(math.ceil((by1 - by0) / cell)), 1)
    x0, y0 = bx0, by0
    ok = bytearray(nx * ny)

    def cells_near(box: Box, d: float):
        i0 = max(int(math.floor((box[0] - d - x0) / cell)), 0)
        i1 = min(int(math.floor((box[2] + d - x0) / cell)), nx - 1)
        j0 = max(int(math.floor((box[1] - d - y0) / cell)), 0)
        j1 = min(int(math.floor((box[3] + d - y0) / cell)), ny - 1)
        return i0, i1, j0, j1

    # Inside an outline, a disc's width from its boundary and the board edge's.
    for poly in polys:
        mine = bytearray(nx * ny)
        n = len(poly)
        for j in range(ny):
            cy = y0 + (j + 0.5) * cell
            if cy - r < oy0 or cy + r > oy1:
                continue
            xs = []
            for k in range(n):
                (ax, ay), (bx, by) = poly[k], poly[(k + 1) % n]
                if (ay > cy) != (by > cy):
                    xs.append(ax + (cy - ay) * (bx - ax) / (by - ay))
            xs.sort()
            for a, b in zip(xs[0::2], xs[1::2]):
                lo = max(int(math.ceil((max(a, ox0 + r) - x0) / cell - 0.5)), 0)
                hi = min(int(math.floor((min(b, ox1 - r) - x0) / cell - 0.5)), nx - 1)
                for i in range(lo, hi + 1):
                    mine[j * nx + i] = 1
        for k in range(n):
            a, b = poly[k], poly[(k + 1) % n]
            i0, i1, j0, j1 = cells_near((min(a[0], b[0]), min(a[1], b[1]), max(a[0], b[0]), max(a[1], b[1])), r)
            for j in range(j0, j1 + 1):
                cy = y0 + (j + 0.5) * cell
                for i in range(i0, i1 + 1):
                    if mine[j * nx + i] and _seg_d(x0 + (i + 0.5) * cell, cy, a, b) < r:
                        mine[j * nx + i] = 0
        for k in range(nx * ny):
            if mine[k]:
                ok[k] = 1

    def cut(shape: Shape, need: float) -> None:
        d = need + r
        i0, i1, j0, j1 = cells_near(aabb(shape), d)
        for j in range(j0, j1 + 1):
            cy = y0 + (j + 0.5) * cell
            row = j * nx
            for i in range(i0, i1 + 1):
                if ok[row + i] and _pt_shape_d(x0 + (i + 0.5) * cell, cy, shape) < d:
                    ok[row + i] = 0

    from .route_geom import hull

    for c in scene.pour_cuts:
        if layer in c.layers and len(c.pts) >= 1:
            cut(Shape(hull(tuple(qp(p) for p in c.pts)), 0.0), c.clearance)
    hole_need = max(zclear, scene.table.hole_to_copper())
    for it in scene.items:
        if it.kind not in ("pad", "track", "via", "hole") or layer not in it.layers:
            continue
        if it.net == net and it.net and it.kind != "hole":
            if it.kind == "pad" and it.copper is not None:
                mode, tgap, _w = pad_connection(it, rules)
                if mode == "thermal":
                    cut(it.copper, tgap)  # the relief ring; its spokes are `pad_spokes`'
                elif mode == "none":
                    cut(it.copper, zclear)
            continue  # the pour's own copper is what it joins, not what it keeps off
        if it.copper is not None:
            cut(it.copper, max(zclear, scene.table.between(net, it.net)[0]))
        if it.hole is not None:
            cut(it.hole, hole_need)
    label = [-1] * (nx * ny)
    nxt = 0
    for start in range(nx * ny):
        if not ok[start] or label[start] >= 0:
            continue
        label[start] = nxt
        stack = [start]
        while stack:
            k = stack.pop()
            i = k % nx
            for m in (k - 1 if i > 0 else -1, k + 1 if i < nx - 1 else -1, k - nx, k + nx):
                if 0 <= m < nx * ny and ok[m] and label[m] < 0:
                    label[m] = nxt
                    stack.append(m)
        nxt += 1
    got = PlaneFill(net=net, layer=layer, cell=cell, x0=x0, y0=y0, nx=nx, ny=ny, label=tuple(label))
    scene._fills[key] = got
    return got


SPOKE_EPS_MM = 0.005
"""KiCad's `epsilon` in `buildThermalSpokes` and the fill's spoke test: the board's `m_MaxError`, 5000 nm on every
board pcbc writes (measured with pcbnew 10.0.6, `GetDesignSettings().m_MaxError`, on `tests/fixtures/plane_th`'s
emitted board; pcbc's `.kicad_pro` never sets it)."""

MIN_SPOKES = 2
"""KiCad's `min_resolved_spokes`: a thermal pad with fewer spokes landing on its zone is a `starved_thermal` DRC
error. 2 is the board default (pcbnew 10.0.6, `GetDesignSettings().m_MinResolvedSpokes` on the same board), and
pcbc writes no rule that changes it. Measured on that board with its In1.Cu GND pour cut to a strip at J2.2
(verify/r5-router/probe-spokes-1.txt): 0 spokes landing is `unconnected`, 1 is `starved_thermal` (an error), 1 on
the zone plus 1 on an island only the pad reaches is `starved_thermal` too, 4 is clean."""

_CONNECT_OVERRIDE = {0: "none", 1: "thermal", 2: "solid", 3: "thru_hole_only"}


def pad_connection(it: Item, rules: Sequence[ZoneRule]) -> tuple[str, float, float]:
    """How the pours `rules` (one net's, on one layer) join this pad of their net, as KiCad 10's
    `EvalZoneConnection` resolves it: `(mode, thermal gap, spoke width)` with mode `solid`, `thermal` or `none`.

    The pad's own `(zone_connect)` beats the zone's mode; `thru_hole_only` is thermal on a through-hole pad and
    solid on an SMD pad; the pad's own `(thermal_gap)` and `(thermal_bridge_width)` (raised to the zone's
    `min_thickness`) beat the zone's. Two pours of the net on one layer that disagree are read the way that
    joins less: thermal over solid, the larger gap, the narrower spoke."""
    rel = it.relief
    pth = rel.pth if rel is not None else it.hole is not None
    over = _CONNECT_OVERRIDE.get(rel.connect) if rel is not None and rel.connect is not None else None
    modes = set()
    for z in rules:
        m = over or z.connect
        if m == "thru_hole_only":
            m = "thermal" if pth else "solid"
        modes.add("solid" if m not in ("thermal", "none") else m)
    if "none" in modes:
        return ("none", 0.0, 0.0)
    if "thermal" not in modes:
        return ("solid", 0.0, 0.0)
    gap = rel.gap if rel is not None and rel.gap is not None and rel.gap > 0.0 else max(z.thermal_gap for z in rules)
    if rel is not None and rel.spoke is not None and rel.spoke > 0.0:
        width = max(rel.spoke, max(z.min_thickness for z in rules))
    else:
        width = min(z.spoke_width for z in rules)
    return ("thermal", gap, width)


def _in_poly(poly: Sequence[Pt], p: Pt) -> bool:
    inside = False
    n = len(poly)
    for k in range(n):
        (ax, ay), (bx, by) = poly[k], poly[(k + 1) % n]
        if (ay > p[1]) != (by > p[1]) and p[0] < ax + (p[1] - ay) * (bx - ax) / (by - ay):
            inside = not inside
    return inside


def _seg_seg_d(a: Pt, b: Pt, c: Pt, d: Pt) -> float:
    """The distance between segments ab and cd (0 where they cross)."""

    def side(p: Pt, q: Pt, r: Pt) -> float:
        return (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])

    d1, d2, d3, d4 = side(a, b, c), side(a, b, d), side(c, d, a), side(c, d, b)
    if ((d1 > 0) != (d2 > 0)) and ((d3 > 0) != (d4 > 0)) and d1 and d2 and d3 and d4:
        return 0.0
    return min(_seg_d(a[0], a[1], c, d), _seg_d(b[0], b[1], c, d), _seg_d(c[0], c[1], a, b), _seg_d(d[0], d[1], a, b))


def _fill_holds(scene: Scene, net: str, layer: str, rules: Sequence[ZoneRule], a: Pt, b: Pt, rad: float, *, reliefs: bool, skip: int = -1) -> bool:
    """Is the capsule round segment ab of radius `rad` wholly copper KiCad's fill of `net` on `layer` may keep:
    inside one pour outline and the board edge, clear of every rule area and slot, every foreign item by the
    clearance `plane_fill` cuts at and every drill by the hole clearance, and (with `reliefs`) every relief ring of
    the net's own thermal pads and every pad of it under no connection? Exact on the shapes, never the raster."""
    ox0, oy0, ox1, oy1 = scene.outline
    if min(a[0], b[0]) - rad < ox0 or max(a[0], b[0]) + rad > ox1 or min(a[1], b[1]) - rad < oy0 or max(a[1], b[1]) + rad > oy1:
        return False
    polys = [tuple(z.points) if len(z.points) >= 3 else ((ox0, oy0), (ox1, oy0), (ox1, oy1), (ox0, oy1)) for z in rules]
    if not any(_in_poly(poly, a) and _in_poly(poly, b) and all(_seg_seg_d(a, b, poly[k], poly[(k + 1) % len(poly)]) >= rad for k in range(len(poly))) for poly in polys):
        return False
    from .route_geom import hull

    cap = Shape(hull((qp(a), qp(b))) if qp(a) != qp(b) else (qp(a),), rad)
    for c in scene.pour_cuts:
        if layer in c.layers and len(c.pts) >= 1 and not clears(cap, Shape(hull(tuple(qp(p) for p in c.pts)), 0.0), c.clearance):
            return False
    zclear = max(z.pad_clearance for z in rules)
    hole_need = max(zclear, scene.table.hole_to_copper())
    box = (min(a[0], b[0]), min(a[1], b[1]), max(a[0], b[0]), max(a[1], b[1]))
    for i in scene.query(layer, box, rad + ANTIPAD_QUERY_MM):
        it = scene.items[i]
        if i == skip or it.kind not in ("pad", "track", "via", "hole") or layer not in it.layers:
            continue
        if it.net == net and it.net and it.kind != "hole":
            if not reliefs or it.kind != "pad" or it.copper is None:
                continue
            mode, tgap, _w = pad_connection(it, rules)
            if mode == "thermal" and not clears(cap, it.copper, tgap):
                return False
            if mode == "none" and not clears(cap, it.copper, zclear):
                return False
            continue
        if it.copper is not None and not clears(cap, it.copper, max(zclear, scene.table.between(net, it.net)[0])):
            return False
        if it.hole is not None and not clears(cap, it.hole, hole_need):
            return False
    return True


def pad_spokes(scene: Scene, fill: PlaneFill, pad: Item, rules: Sequence[ZoneRule]) -> tuple[frozenset[int], ...]:
    """For each of a thermal pad's four spokes, the islands of `fill` it lands on (empty where it does not), as
    KiCad 10's `ZONE_FILLER::buildThermalSpokes` and `fillCopperZone` make them.

    KiCad's spoke: `thermal_bridge_width` wide (narrowed to the pad's smaller side, none at all when that is under
    the zone's `min_thickness`), from the pad's centre to the edge of the pad's own box (in its frame) grown by the
    thermal gap, `SPOKE_EPS_MM` and half `min_thickness`, at the pad's spoke angle and every 90 degrees from it (a
    round pad's at exactly that distance, never the box's corner). It is kept when its tip lies in the fill less
    every clearance hole, opened by half `min_thickness` less the epsilon; the clearance holes then trim it, and
    the fill's `min_thickness` pruning deletes what is left thinner. Here a spoke lands on island k when (a) the
    capsule of half `min_thickness` round its axis, from where it leaves the pad's copper to its tip, clears every
    cut (`_fill_holds`, without the relief rings it crosses), and (b) some cell of island k joins the tip by a
    capsule of that radius less the epsilon that clears every cut and every relief ring. Both are sufficient for
    KiCad's own test, so a spoke landed here lands in KiCad; a spoke KiCad keeps only because its tip falls in
    another pad's spoke is not counted, which can only leave a link KiCad would not need."""
    rel = pad.relief
    if rel is None or pad.copper is None:
        return ()
    mode, tgap, width = pad_connection(pad, rules)
    min_t = max(z.min_thickness for z in rules)
    width = min(width, 2.0 * min(rel.hx, rel.hy))
    if mode != "thermal" or width < min_t or width <= 0.0:
        return ()
    half = min_t / 2.0
    grow = tgap + SPOKE_EPS_MM + half
    bx, by = rel.hx + grow, rel.hy + grow
    from .pads import _rot_pt

    out: list[frozenset[int]] = []
    for k in range(4):
        a = rel.angle + 90.0 * k
        if rel.circular:
            ux, uy = _rot_pt(1.0, 0.0, a)
            dist = bx
        else:
            ux, uy = _rot_pt(1.0, 0.0, a)
            ux, uy = (0.0 if abs(ux) < 1e-12 else ux), (0.0 if abs(uy) < 1e-12 else uy)
            dist = min(bx / abs(ux) if ux else math.inf, by / abs(uy) if uy else math.inf)
        wx, wy = _rot_pt(ux, uy, rel.rot)
        cx, cy = rel.at
        tip = (cx + wx * dist, cy + wy * dist)
        # where the axis leaves the pad's copper: the last point on it that is still copper
        lo, hi = 0.0, dist
        if _pt_shape_d(cx, cy, pad.copper) > 0.0:
            out.append(frozenset())
            continue
        for _ in range(40):
            mid = (lo + hi) / 2.0
            if _pt_shape_d(cx + wx * mid, cy + wy * mid, pad.copper) <= 0.0:
                lo = mid
            else:
                hi = mid
        base = (cx + wx * lo, cy + wy * lo)
        if not _fill_holds(scene, fill.net, fill.layer, rules, base, tip, half, reliefs=False):
            out.append(frozenset())
            continue
        rad = half - SPOKE_EPS_MM
        c = fill.cell
        i0 = int(math.floor((tip[0] - fill.x0) / c))
        j0 = int(math.floor((tip[1] - fill.y0) / c))
        near = []
        for j in range(max(j0 - 2, 0), min(j0 + 3, fill.ny)):
            for i in range(max(i0 - 2, 0), min(i0 + 3, fill.nx)):
                isl = fill.label[i + j * fill.nx]
                if isl >= 0:
                    cen = (fill.x0 + (i + 0.5) * c, fill.y0 + (j + 0.5) * c)
                    near.append((round(math.hypot(cen[0] - tip[0], cen[1] - tip[1]), 9), j, i, isl, cen))
        got: set[int] = set()
        for _d, _j, _i, isl, cen in sorted(near):
            if isl not in got and _fill_holds(scene, fill.net, fill.layer, rules, cen, tip, rad, reliefs=True):
                got.add(isl)
        out.append(frozenset(got))
    return tuple(out)


def plane_islands_of(scene: Scene, net: str, items: Sequence[Item], layers: Iterable[str]) -> list[tuple[int, tuple[str, int]]]:
    """(index into `items`, (layer, island)) for every item of `items` that the fill of `net`'s pour on
    one of `layers` joins (`plane_fill`): what `components`, `route_native._net_groups` and
    `route_native.open_links` union an owned plane's copper by.

    A track, a via and a pad under a solid connection join every island their copper touches (KiCad welds
    them; a via in a thermal pour stays solid, measured with pcbnew 10.0.6). A pad under a thermal connection
    joins by its spokes (`pad_spokes`), and only as KiCad's DRC accepts it: a spoke counts toward
    `MIN_SPOKES` only on an island some other item of the net also joins (KiCad counts a spoke onto an island
    only the pad reaches as `1 spokes connected to isolated island`), and a pad with fewer counted spokes than
    `MIN_SPOKES` joins nothing, so the router lays it a link (KiCad joins a pad with one spoke but fails it
    `starved_thermal`, and an open link is the fact the router can state). Every `items` entry should be the
    net's whole copper, since whether an island has another member is asked of them."""
    out: list[tuple[int, tuple[str, int]]] = []
    for L in sorted(layers):
        fill = plane_fill(scene, net, L)
        if fill is None:
            continue
        rules = [z for z in scene.zone_rules if z.net == net and z.layer == L and z.connect != "none"]
        solid: dict[int, frozenset[int]] = {}
        spokes: dict[int, tuple[frozenset[int], ...]] = {}
        for i, it in enumerate(items):
            if it.net != net or L not in it.layers or it.copper is None or it.kind not in ("pad", "track", "via"):
                continue
            mode = pad_connection(it, rules)[0] if it.kind == "pad" else "solid"
            if mode == "solid":
                solid[i] = fill.islands_of(it.copper)
            elif mode == "thermal":
                spokes[i] = pad_spokes(scene, fill, it, rules)
        members: dict[int, set[int]] = {}
        for i, ks in solid.items():
            for k in ks:
                members.setdefault(k, set()).add(i)
        for i, sp in spokes.items():
            for ks in sp:
                for k in ks:
                    members.setdefault(k, set()).add(i)
        for i in sorted(set(solid) | set(spokes)):
            if i in solid:
                ks = solid[i]
            else:
                sp = spokes[i]
                counted = sum(1 for ks1 in sp if any(members[k] - {i} for k in ks1))
                ks = frozenset().union(*sp) if counted >= MIN_SPOKES else frozenset()
            for k in sorted(ks):
                out.append((i, (L, k)))
    return out


def components(scene: Scene, net: str) -> tuple[frozenset[str], ...]:
    """The net's pads grouped by what is actually connected to what, computed and never declared.

    Union-find over the net's pads, tracks and vias — two items join when their copper touches on a
    shared layer — plus the plane when `scene.plane_of` names a layer for this net: a pad joins the
    plane when it has a via on the plane's layer, which is exactly what a tap is. On a layer the net
    owns as a plane (`owned_planes`) every item with copper there joins it too: a through-hole pad's
    barrel is in the plane as a via's is. So a pattern that connected three of a net's four pads is
    honest by construction, and this is the structure R3's maze core takes as its input.
    """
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
    owned = owned_planes(scene, net)
    plane = scene.plane_of.get(net)
    if plane is not None and plane not in owned:
        roots = [find(i) for i, it in enumerate(mine) if it.kind == "via" and plane in it.layers]
        for r in roots[1:]:
            union(roots[0], r)
        if roots:
            for i, it in enumerate(mine):
                if it.kind == "via" and plane in it.layers:
                    union(roots[0], i)
    first: dict[tuple[str, int], int] = {}
    for i, isl in plane_islands_of(scene, net, mine, owned):
        if isl in first:
            union(first[isl], i)
        else:
            first[isl] = i
    groups: dict[int, set[str]] = {}
    for i, it in enumerate(mine):
        if it.kind != "pad":
            continue
        groups.setdefault(find(i), set()).add(it.owner)
    return tuple(frozenset(v) for _k, v in sorted(groups.items(), key=lambda kv: sorted(kv[1])))


def net_open(scene: Scene, net: str) -> bool:
    """Does this net still need a router? True when its pads are in more than one component."""
    return len(components(scene, net)) > 1

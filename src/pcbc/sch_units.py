"""Units: a part whose symbol has more than one (a dual op-amp) is drawn as one sheet symbol per unit.

Every unit carries the part's one reference (KiCad shows `U1A`, `U1B`); `schematic.core.py` names a unit as the part's
reference, a colon and the unit's letter: ``"U1:B"`` (docs/schematic-layout.md §3.7). A pin is still named on the part,
``"U1.OUTB"``: its name says which unit draws it, and ``"U1:B.OUTB"`` (what `schematic.gen.py` writes) says the same.
`canonicalize` rewrites the loaded `schematic.core.py` lines into the unit form the sheet's symbols are keyed by, once the
facts are checked (`sch_core.check_facts`), so nothing after the load reads a part's reference for a unit's.
"""

from __future__ import annotations

SEP = ":"


def split_key(key: str) -> tuple[str, str | None]:
    """``"U1:B"`` -> ("U1", "B"); ``"U1"`` -> ("U1", None)."""
    ref, sep, unit = str(key).partition(SEP)
    return (ref, unit) if sep else (ref, None)


def keys(inst) -> list[str]:
    """The sheet symbols of `inst`: one per unit (``U1:A``, ``U1:B``, ...), or its reference for a one-unit part."""
    units = getattr(inst.part, "units", None) or {}
    return [f"{inst.ref}{SEP}{u}" for u in units] if len(units) > 1 else [inst.ref]


def pin_name(inst, token: str) -> str | None:
    """The symbol pin name `token` is on `inst`: the name itself, or the name of the pin with that pad."""
    if token in inst.part.pins:
        return token
    for name, pin in inst.part.pins.items():
        if token in pin.pads:
            return name
    return None


def unit_of(inst, token: str) -> str | None:
    """The letter of the first unit of `inst` that draws pin `token` (a name or a pad), or None (no unit, or no pin)."""
    units = getattr(inst.part, "units", None) or {}
    if len(units) < 2:
        return None
    name = pin_name(inst, token)
    return next((u for u, names in units.items() if name in names), None)


def resolve_part(insts: dict, key: str) -> tuple[object | None, str | None, str | None]:
    """(instance, unit letter or None, fact or None) for a part key of `schematic.core.py`: instance None when the
    reference is no part; a fact when a unit is named on a part of one unit, or a letter the part does not have. A bare
    reference is never a fact here: whether one may stand for a part of units is the caller's (`sch_core.check_facts`)."""
    ref, unit = split_key(key)
    inst = insts.get(ref)
    if inst is None:
        return None, unit, None
    units = getattr(inst.part, "units", None) or {}
    if unit is not None:
        if len(units) < 2:
            return inst, unit, f"{ref} is one symbol (its part has one unit), and {key!r} names unit {unit}"
        if unit not in units:
            return inst, unit, f"{ref} has units {', '.join(units)}, and no unit {unit}"
    return inst, unit, None


def multi(inst) -> bool:
    return len(getattr(inst.part, "units", None) or {}) > 1


def whole_fact(inst, what: str) -> str:
    """A bare reference where one unit is meant."""
    units = list(inst.part.units)
    return f"{inst.ref} is drawn as {len(units)} symbols ({', '.join(f'{inst.ref}{SEP}{u}' for u in units)}); {what} names one, as REF{SEP}UNIT"


def canon_pin(insts: dict, token: str) -> str:
    """``"U1.OUTB"`` -> ``"U1:B.OUTB"`` for a part of more than one unit; anything else unchanged."""
    if not token or "." not in token:
        return token
    head, pin = token.split(".", 1)
    ref, unit = split_key(head)
    inst = insts.get(ref)
    if inst is None or not multi(inst) or unit is not None:
        return token
    u = unit_of(inst, pin)
    return f"{ref}{SEP}{u}.{pin}" if u else token


def pin_fact(insts: dict, token: str) -> str | None:
    """A ``"REF:UNIT.PIN"`` whose unit does not draw PIN: the fact, naming the unit that does."""
    if not token or "." not in token:
        return None
    head, pin = token.split(".", 1)
    ref, unit = split_key(head)
    inst = insts.get(ref)
    if inst is None or unit is None:
        return None
    _i, _u, fact = resolve_part(insts, head)
    if fact:
        return fact
    name = pin_name(inst, pin)
    if name is None:
        return None  # no such pin: the pin checks say so
    if name not in inst.part.units[unit]:
        owners = [u for u, names in inst.part.units.items() if name in names]
        return f"unit {unit} of {ref} does not draw pin {pin}; unit {', '.join(owners)} does"
    return None


def canonicalize(design) -> None:
    """Rewrite `design`'s `schematic.core.py` lines into unit keys: a pin of a part of more than one unit names its unit
    (``to=``, ``along=``, ``align=``, a label's or power symbol's ``pin=``), and a part of more than one unit in a
    region's ``members`` stands for every unit of it not named on its own."""
    insts = {i.ref: i for i in design.instances}
    if not any(multi(i) for i in insts.values()):
        return
    for p in design.sch_places:
        for k in ("to", "along", "align"):
            v = getattr(p, k)
            if v:
                setattr(p, k, canon_pin(insts, v))
    named = {m for r in design.sch_regions for m in r.members if split_key(m)[1] is not None}
    for r in design.sch_regions:
        out: list[str] = []
        for m in r.members:
            inst = insts.get(m)
            if inst is not None and multi(inst):
                out += [k for k in keys(inst) if k not in named]
            else:
                out.append(m)
        r.members = tuple(dict.fromkeys(out))
    for s in (*design.sch_labels, *design.sch_powers):
        s.pin = canon_pin(insts, s.pin)


def pad_key(parts) -> dict[tuple[str, str], str]:
    """(reference, pad number or pin name) -> the key of the sheet symbol that draws that pad (a unit's for a part of units)."""
    out: dict[tuple[str, str], str] = {}
    for p in parts:
        ref = getattr(p, "refdes", "") or p.ref
        for pin in p.pins:
            out.setdefault((ref, str(pin.number)), p.ref)
            out.setdefault((ref, str(pin.name)), p.ref)
    return out

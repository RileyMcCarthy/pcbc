"""Each part's library facts, decided when `board.py` loads (docs/direction.md §4d), before anything is placed.

Two rules, both judged from the part's own files and nothing on a board:

- **A part whose orientation matters is the LCSC/EasyEDA pair.** orient.py's G1 (`orient.need`, read off the part's
  footprint and symbol pins, body included, and its part.py's `symmetric=` declaration, measured) says whether a
  part's orientation matters: an IC, an LED, a diode, a polarised capacitor, a connector with a pin 1. A declaration
  the measurement contradicts is a fact that fails the part; one that holds is a note (`PartRecord.notes`). Such a part's footprint and symbol are the pair `pcbc fetch` writes
  for its LCSC number — both record `(property "LCSC Part" "<its number>")` — and every symbol pin has a pad
  (`source.score_part`, which `check_design` already holds every library part to). A generic resistor or capacitor
  keeps KiCad's land.
- **JLC's footprint registers when the part loads.** Every part with an LCSC number is registered against JLC's
  footprint for that number (`cpl.registration`): the turn and shift from its footprint's zero to JLC's. The result is
  stored on the part (`Part.record`); a part that does not register fails `pcbc check` with the fact, and fab only
  composes the stored turn with where the board put the part (`cpl.stored_rows`).
"""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path


@dataclass(frozen=True)
class PartRecord:
    lcsc: str
    need: str  # orient G1: "required" | "optional" | "none"; "" when the footprint could not be read
    why: str  # G1 in words: why the orientation matters ("" when it does not)
    footprint: str  # the footprint file's name ("" when there is none)
    footprint_lcsc: str | None  # the LCSC Part the footprint records
    symbol: str  # the symbol file's name ("" for a part whose pins pcbc writes: Resistor/Capacitor/Led)
    symbol_lcsc: str | None
    registration: dict = field(default_factory=dict)  # `cpl.registration`, with "matters"
    facts: tuple[str, ...] = ()  # each a check failure, naming the part's reference as "{ref}"
    notes: tuple[str, ...] = ()  # each a check note (no failure), naming the part's reference as "{ref}"

    @property
    def matters(self) -> bool:
        return self.need not in ("", "none")


def library_for(design, board_dir: Path | None) -> dict:
    """The JLC footprints and symbols a board's parts register against: the board's `components/`, each part's own
    folder, and the checkout's `components/` (`cpl.library_roots`)."""
    from .cpl import jlc_library, library_roots

    extra: list[Path] = []
    if board_dir is not None and (Path(board_dir) / "components").is_dir():
        extra.append(Path(board_dir) / "components")
    for inst in design.instances:
        if inst.part.origin is not None:
            extra.append(Path(inst.part.origin))
    return jlc_library(library_roots(*extra))


def record(part, library: dict) -> PartRecord:
    """`part`'s record. Never raises: a file that cannot be read leaves the record without a need (the footprint and
    symbol checks that already exist report a missing file)."""
    from .cpl import lcsc_of, registration
    from .footprints import footprint_path, symbol_path
    from .orient import body_box, declared_words, need, needs_words, part_of
    from .pads import pad_specs

    lc = (part.lcsc or "").strip().upper()
    try:
        fp = footprint_path(part)
        text = fp.read_text()
    except (FileNotFoundError, OSError):
        return PartRecord(lc, "", "", "", None, "", None, {"theta": None, "t": (0.0, 0.0), "evidence": "", "fact": None, "fails": False, "matters": False})
    sym = symbol_path(part) if part.origin else None
    sym_lcsc = lcsc_of(sym.read_text()) if sym is not None else None
    fp_lcsc = lcsc_of(text)
    specs = list(pad_specs(text))
    pins = {name: tuple(str(x) for x in pin.pads) for name, pin in part.pins.items()}
    n = need(part_of("{ref}", (0.0, 0.0, 0.0), specs, body=body_box(text), pins=pins, kind=part.kind, prefix=part.prefix, symmetric=part.symmetric))
    why = ""
    if n["need"] == "required":
        why = f"its orientation matters (§4c G1: {needs_words(n)})"
    elif n["need"] == "optional":
        why = "its orientation matters (§4c G1: a part with prefix " + part.prefix + " whose pads fit one way only takes a pin-1 dot)"
    reg = registration("{ref}", lc, specs, own=fp_lcsc, pins=pins, need=n["need"], shape=n["shape"], library=library, same=n["same"], fits=n["fits"])
    reg["matters"] = n["need"] not in (None, "none")
    facts: list[str] = []
    notes: list[str] = []
    who = f"{{ref}} ({lc or part.name})"
    # §4c G1: part.py's declaration that the physical part is its own turned self, measured — a fact where it holds
    # (what exempts the part), a failure where it does not.
    facts += [f"{who}: {f} (§4c G1)" for f in n["false"]]
    for deg, moved in n["held"]:
        notes.append(
            f"{who}: its own turned self by its part.py declaration ({declared_words(n['declared'])}), measured: turned {deg} degrees its pads fit with "
            + ", ".join(f"pad {a} ({pa}) on pad {b} ({pb})" for a, pa, b, pb in moved[:3])
            + ", and its body box maps onto itself; so no orientation mark (§4c G1)"
        )
    if why:
        sym_words = f"its symbol {sym.name}" if sym is not None else ("its pins are written by pcbc (" + {"led": "Led()", "generic": "a generic part"}.get(part.kind, part.kind) + "), not a symbol")
        if not lc:
            facts.append(f"{{ref}} ({part.name}): {why}, and it has no LCSC number, so it is not an LCSC/EasyEDA symbol and footprint pair")
        else:
            off = []
            if fp_lcsc != lc:
                off.append(f"its footprint {fp.name} records " + (f"LCSC Part {fp_lcsc}" if fp_lcsc else "no LCSC Part"))
            if sym is None or sym_lcsc != lc:
                off.append(sym_words + (f" records LCSC Part {sym_lcsc}" if sym_lcsc else (" records no LCSC Part" if sym is not None else "")))
            if off:
                facts.append(f"{{ref}} ({lc}): {why}, and it is not the LCSC/EasyEDA symbol and footprint pair for {lc}: " + "; ".join(off))
    if reg["fact"] and reg["fails"]:
        facts.append(reg["fact"])
    return PartRecord(lc, n["need"], why, fp.name, fp_lcsc, sym.name if sym is not None else "", sym_lcsc, reg, tuple(facts), tuple(notes))


def record_parts(design, board_dir: Path | None) -> None:
    """Store a record on every part of `design` that has none (`Part.record`): what `load_board` runs, and what
    `check_design` runs on a design built in Python."""
    todo = [inst.part for inst in design.instances if getattr(inst.part, "record", None) is None]
    if not todo:
        return
    library = library_for(design, board_dir)
    # One record per distinct part: every generic Resistor()/Capacitor() is its own Part, and node has 21 of them on
    # four lands. Within one load the files cannot change, so equal keys are equal records.
    done: dict[tuple, PartRecord] = {}
    for part in todo:
        key = (str(part.origin), part.footprint, part.symbol, part.package, part.kind, part.prefix, (part.lcsc or "").strip().upper(), part.symmetric,
               tuple(sorted((n, tuple(map(str, pin.pads))) for n, pin in part.pins.items())))
        if key not in done:
            done[key] = record(part, library)
        part.record = done[key]


def facts(design) -> list[str]:
    """Every stored record's failures, one per instance, naming it."""
    out: list[str] = []
    for inst in design.instances:
        rec = getattr(inst.part, "record", None)
        if rec is None:
            continue
        out += [f.replace("{ref}", inst.ref) for f in rec.facts]
    return out


def notes(design) -> list[str]:
    """Every stored record's notes (facts that stop nothing), one per instance, naming it."""
    out: list[str] = []
    for inst in design.instances:
        rec = getattr(inst.part, "record", None)
        if rec is None:
            continue
        out += [f.replace("{ref}", inst.ref) for f in rec.notes]
    return out

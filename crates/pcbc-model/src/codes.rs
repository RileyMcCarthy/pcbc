//! What each fact code means and the severity it is emitted at (`pcbc explain <code>`). The statement that fixes the
//! *input* is named; the fix is not. Every code any crate emits is here, and every emission site writes its severity
//! (`Fact::error("…")`, or a helper named for it: `error(`, `warning(`, `err(`): `every_emitted_code_is_explained`
//! reads the sources and holds each code's severities to the sites (owner, 2026-10-31). The registry lives in the
//! model, beside `Fact`, because every stage emits facts and every stage depends on the model.

use crate::fact::Severity;

/// One fact code: what it means, and every severity it is emitted at (most codes one; `part.registration` is an error
/// where the part's orientation matters and a note where it does not).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code {
    pub code: &'static str,
    pub severity: &'static [Severity],
    pub meaning: &'static str,
}

impl Code {
    const fn new(code: &'static str, severity: &'static [Severity], meaning: &'static str) -> Code {
        Code { code, severity, meaning }
    }

    /// The severities in words: `error`, or `error | note`.
    pub fn severity_words(&self) -> String {
        self.severity
            .iter()
            .map(|s| match s {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Note => "note",
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

const E: &[Severity] = &[Severity::Error];
const W: &[Severity] = &[Severity::Warning];
const N: &[Severity] = &[Severity::Note];
const EN: &[Severity] = &[Severity::Error, Severity::Note];
const EW: &[Severity] = &[Severity::Error, Severity::Warning];

pub const CODES: &[Code] = &[
    Code::new("cli.not_yet", E, "The command is not in the Rust tool yet; the fact names the migration step that brings it."),
    Code::new("load.read", E, "A file a command reads could not be read: the board file (the project's, or the one `verify --board` names), the physics file, or compile's record of the block it last wrote (`.pcbc/rules.last`, without which a block written back over it cannot be told)."),
    Code::new("load.syntax", E, "The file is not valid Starlark; the fact names the line."),
    Code::new("load.eval", E, "Evaluation stopped: a Starlark error, a part directory that does not load, or a load() that fails."),
    Code::new("lang.dropped", E, "A statement the Python tree had and pcbc's language drops (no board used it, or it is another stage's); the fact names why and what says it instead."),
    Code::new("lang.type", E, "An argument has the wrong type or range for its field (`pcbc lang` lists every field's type and unit)."),
    Code::new("lang.arguments", E, "Too many positional arguments, or a keyword given twice."),
    Code::new("lang.unknown_keyword", E, "The statement takes no such keyword."),
    Code::new("lang.keyword_elsewhere", E, "The keyword is a property of another subject; the fact names where it lives (docs/physics-subjects.md)."),
    Code::new("lang.missing_argument", E, "A required argument is absent."),
    Code::new("lang.schematic_in_board", E, "A schematic statement (SchPlace, SchRegion, …) in the board file: the board is the circuit and its physics, and the sheet's decisions live in schematic.core.star beside it."),
    Code::new("lang.board_in_schematic", E, "A board statement in schematic.core.star: that file holds the sheet's decisions only."),
    Code::new("lang.layout_in_board", E, "A placement statement (Place, Keepout, Outline, Fiducial) in the board file: the board is the circuit and its physics, and the placement's decisions live in layout.core.star beside it."),
    Code::new("lang.layout_in_schematic", E, "A placement statement in schematic.core.star: the placement's decisions live in layout.core.star."),
    Code::new("lang.board_in_layout", E, "A board statement in layout.core.star: that file holds the placement's decisions only; the physics lives in the board file."),
    Code::new("lang.schematic_in_layout", E, "A schematic statement in layout.core.star: the sheet's decisions live in schematic.core.star."),
    Code::new("place.grid", E, "An origin (at=, an Outline's corner or size, a Fiducial) off the 0.05 mm placement grid (direction §5d): the fact names the nearest point on it; a written origin is never moved onto the grid."),
    Code::new("place.anchors", E, "A Place with more than one form (at=, box terms, edge=, to=), with none, with two box terms on one axis or none on one, an edge= with an along term across its side, or side= without to=."),
    Code::new("place.pin_ref", E, "A Place's to= is written REF.PIN (the reference, a dot, a pin's name or pad number)."),
    Code::new("place.duplicate", E, "Two layout.core.star lines for one key (one Place per part, one Keepout per name, one Fiducial per name)."),
    Code::new("place.keepout", E, "A Keepout's no= names a word KiCad's rule areas do not have, names one twice, or is empty."),
    Code::new("place.outline_twice", E, "Two Outline() lines: a board has one outline."),
    Code::new("place.not_placed", E, "Nothing is placed: the circuit does not load clean, or the board has no Board() (no fab profile)."),
    Code::new("place.unknown", E, "A layout.core.star line names a part that is not on the board."),
    Code::new("place.relation", E, "A Place(to=) names no part, no pin of it, a pin on no net, the part itself, or a net the placed part has no pad on."),
    Code::new("place.cycle", E, "A chain of Place(to=) relations comes back to its start; the relation is left out and the part drafted."),
    Code::new("place.overlap", E, "A lock (at=, box terms, a pinned Fiducial) puts its keep (courtyard and pads with half the fab's pad clearance) over an earlier item, another lock or a keepout."),
    Code::new("place.outside", E, "A lock crosses the declared outline or a side the derived outline fixed: its courtyard past it, or a pad within the fab's edge clearance."),
    Code::new("place.edge_face", E, "An edge= part whose courtyard reaches equally far past its pads on two sides states no mating side; rotate= states it."),
    Code::new("place.no_spot", E, "No legal pose for a part (beside its target pin, beside the parts it shares a net with, or on its edge); the fact counts what blocked the candidates, and the part is not placed."),
    Code::new("place.unanchored", N, "A draft part shares no signal or supply net with any part placed before it, so it stands beside what is placed (or, with a declared outline, in its free room), by the objective."),
    Code::new("place.no_courtyard", W, "A footprint draws no F.CrtYd: its pads' copper box stands in for its courtyard."),
    Code::new("place.no_fiducial_rule", W, "The fab profile states no fiducials (Fab(assembly={..., \"fiducials\": ...})): none are placed."),
    Code::new("place.fiducial_land", W, "The fab profile's fiducial (copper and mask across) has no KiCad land pcbc vendors: none are placed."),
    Code::new("place.fiducial_spots", W, "Fewer fiducials found a legal spot than the fab profile asks for."),
    Code::new("place.loop_over_budget", W, "A loop's estimate on the placement model (closed-form inductance) is over its budget (a load's least decap loop against its rail's transient over its load step, or Loop(max_nh=)); verify judges the copper."),
    Code::new("place.length_bound", E, "A length budget no route can meet: the stations' nearest pads are farther apart along the shortest 0/45/90 path than the budget."),
    Code::new("place.length_member", W, "A Pair's or Bus's member of more than two pads has no one Path naming its stations: its length is not bounded at place."),
    Code::new("place.span", E, "A net's span budget (NetReq(span_mm=)) is broken by the placement: its farthest two pad centres are farther apart."),
    Code::new("place.load_role", W, "An IC's or transistor's pin on a rail states no role (part.star's pin_roles=, nor its symbol's type; an easyeda2kicad symbol's power_in states no direction): whether it is a load is not stated, so no decap's loop is measured to it."),
    Code::new("place.load_undecoupled", W, "A load (a power_in pin) on a rail that has decaps is served by none of them (each decap serves the load its loop is least to)."),
    Code::new("place.esl", W, "A loop (a decap's against its rail's budget, a declared Loop(max_nh=)) is judged without its parts' own inductance (a capacitor's ESL, a package's), which no part.star states."),
    Code::new("place.font", W, "A reference designator holds a character KiCad's stroke font is not measured for in pcbc: its text box is the envelope of every measured glyph."),
    Code::new("place.no_copper", E, "The fab profile's stack has no copper layer: nothing is placed, and no copper thickness is assumed."),
    Code::new("place.keepout_edge", E, "A Keepout(edge=) whose face the declared outline does not reach: the board runs past the keepout it says ends there."),
    Code::new("place.fiducial_edge", E, "A fiducial's centre nearer an edge of the outline than the fab's cited edge distance plus half its mask opening."),
    Code::new("place.generator", E, "layout.gen.star's primitive lines do not read back, the board is not written from them, or it does not decompile to them."),
    Code::new("place.drc", EW, "A finding of KiCad's DRC on the placed board (the generated .kicad_dru: courtyards, silk, edge and hole clearance, pad clearance between parts), at KiCad's severity."),
    Code::new("place.mark", E, "A part whose orientation matters (direction §4c G1) has no good mark and no legal spot for one: the fact names the part, its pad and pin, why it is required, and how many spots each obstacle blocked."),
    Code::new("place.mark_optional", N, "An IC or transistor whose pads fit one way only has no room for its optional pin-1 dot."),
    Code::new("place.mark_left_out", W, "A library silk mark names another pin of its part, another part's pin, or no pin (direction §4c G6): it is left out of the board."),
    Code::new("place.mark_shape", E, "A part's mark is a + (a two-terminal part's + pin), and no + is generated: its size is no fab limit or owner preference written in direction.md."),
    Code::new("place.mark_core", E, "A SilkCircle/SilkPoly in layout.core.star within reach of a part names another pin or no pin, or breaks a rule of a good mark (G2-G5), or a decoration breaks the fab's silk limits."),
    Code::new("place.ref", E, "A Ref() line puts its text within the fab's clearance of a mask opening or silk, over a body, or past the edge's tolerance."),
    Code::new("place.ref_hidden", N, "No spot for a part's reference designator (outside every body, the fab's clearances, inside the edge, nearer its own part than any other): it is not printed."),
    Code::new("place.outline_yield", N, "A part's own library outline yields to its mark: the drawings the mark comes within the fab's clearance of are left out."),
    Code::new("place.library_silk", N, "A footprint's silk is printed within the fab's limits: a line drawing cut clear of every mask opening and the edge's tolerance, or widened to the fab's thinnest line; any other drawing that breaks a limit left out. The fact names each drawing and why."),
    Code::new("place.parity", EW, "A finding of KiCad's schematic parity between the placed board and the sheet pcbc sch draws, at KiCad's severity."),
    Code::new("route.drc", EW, "A finding of KiCad's DRC on the routed board, its zones filled (the generated .kicad_dru: placement's rules and the copper's), at KiCad's severity; a silk limit an error."),
    Code::new("route.parity", EW, "A finding of KiCad's schematic parity between the routed board and the sheet, at KiCad's severity."),
    Code::new("route.unconnected", E, "An item KiCad finds unconnected on the routed board, its zones filled: no board ships open."),
    Code::new("route.rules_dropped", E, "KiCad's DRC report lacks the canary rule: KiCad did not read the routed board's .kicad_dru (it drops a file it cannot parse, silently), so none of its rules was judged."),
    Code::new("place.rules_dropped", E, "KiCad's DRC report lacks the canary rule: KiCad did not read the placed board's .kicad_dru (it drops a file it cannot parse, silently), so none of its rules was judged."),
    Code::new("route.generator", E, "The routed board does not read back from gen's primitive lines, or does not decompile to them: a bug in pcbc."),
    Code::new("route.not_routed", E, "The circuit does not load clean: no copper is judged or routed."),
    Code::new("copper.point", E, "A Track or Via point finer than a nanometre (six decimals of a mm), or a Track repeating a point (a leg of no length): the line is refused."),
    Code::new("copper.duplicate", E, "Two layout.core.star copper lines with one id=, or Angles() written twice."),
    Code::new("copper.link", E, "A Track's or Via's link= that is not FROM->TO, or names no compiled link of its net (or several): the copper is judged as the net's off-path copper."),
    Code::new("copper.via", E, "A Via whose drill is not inside its land: the via is not laid."),
    Code::new("copper.net", E, "A Track or Via on a net the board does not declare: the copper is not laid."),
    Code::new("copper.layer", E, "A Track, or a KiCad board's track, via, fill or copper drawing, on a layer that is no copper layer of the fab profile: the copper is not laid."),
    Code::new("copper.width_unknown", E, "A Track with no width= on a link whose width compile does not derive (Path(temp_rise_c=) missing): there is no width to lay, so the copper is not laid."),
    Code::new("copper.no_source", W, "Angles(extra=) states no source= (why the board takes those directions)."),
    Code::new("judge.clearance", E, "Copper of two nets nearer than the clearance they keep: the class pair's (IPC-2221C via compile, by inner or outer copper), a KeepAway's, or the fab's floor for the item kinds."),
    Code::new("judge.hole", E, "A hole (a via's, a plated or non-plated pad's) nearer another net's copper than the fab's number for that hole."),
    Code::new("judge.hole_to_hole", E, "Two holes nearer than the fab's hole-to-hole number (via to via, else the pad number)."),
    Code::new("judge.edge", E, "Copper or a hole nearer the board edge (the outline's centre line, where the fab cuts and KiCad measures) than the fab's edge clearance."),
    Code::new("judge.keepout", E, "A track or via inside a Keepout whose no= forbids it, on its layers."),
    Code::new("judge.via_in_pad", E, "A via's hole in a pad of its net on a fab profile that does not fill and cap vias (IPC-4761 VII)."),
    Code::new("judge.angle", E, "A track leg that is not exactly horizontal, vertical or 45 degrees on integer nm (direction §0.7), nor a declared Angles() direction."),
    Code::new("judge.bend", E, "Two consecutive legs of one Track meeting at less than the fab profile's minimum bend (Fab(min_bend_deg=), the owner's 90 degrees by default, direction §0.7)."),
    Code::new("judge.entry", E, "A leg running inside a pad of its net off the pad's axes through its centre (direction §5d)."),
    Code::new("judge.width", E, "A link's copper narrower than its compiled width on its layer and no pad neck, wider than its impedance band, or copper of no link under the fab's narrowest track."),
    Code::new("judge.neck", N, "A link's copper narrower than its width as a legal pad neck (direction §5b): every neck is listed."),
    Code::new("judge.layer", E, "A link's copper on a layer its Path does not allow."),
    Code::new("judge.via", E, "A via under the fab's drill, land or ring minimum; a layer change of a link with fewer vias than its current needs (and none of the larger drill); a Path's vias over its vias_max= (or any where vias=False)."),
    Code::new("judge.junction", E, "Two pieces of one net meeting where a Path keeps them apart: links of one path outside their shared station's pad, an amps= link outside its station pads, a sense path outside its first station's pad, or a link touching a pad of its net that is none of its stations' (direction §5b); on a board whose links are inferred, a piece of copper carrying two links' current, with the station pad it passes and how far its contact reaches outside it (docs/rust-architecture.md §25.6)."),
    Code::new("judge.tee", E, "A tee whose point stands past the station's span from a pad, a station pad touched by copper other than its own lead (owner, 2026-10-18, direction §5b), or, on a board whose links are inferred, a tee station whose copper has no point where its leads and trunk meet apart (docs/rust-architecture.md §25.6)."),
    Code::new("judge.order", E, "A link whose copper joins its two stations only through the pads of another station of its net's Paths: the copper passes the stations out of order (docs/rust-architecture.md §25.6)."),
    Code::new("judge.sliver", E, "Two pieces of one net nearer than the fab's clearance without touching: the etch can bridge them (KiCad cannot judge it, docs/kicad-kat.md 7)."),
    Code::new("judge.open", E, "A link whose copper does not join its stations, or a net in pieces: no board ships open (direction §5); `pcbc judge --json` lists each under open."),
    Code::new("draw.input", E, "A `pcbc draw` request it cannot read: a point that is neither x,y nor REF.PAD, a pad not on the board or not on the net (or with no copper where the copper reaches it), a layer the fab profile has not, a link no compiled link of the net, a polyline of fewer than two points: nothing is drawn."),
    Code::new("draw.core", E, "layout.core.star does not parse: `pcbc draw` and `pcbc rip` write nothing into it."),
    Code::new("draw.refused", E, "The snapped copper of a `pcbc draw` breaks rules the board kept before (each is its own fact beside this one; an open link is never one): nothing is written."),
    Code::new("draw.moved", N, "A point `pcbc draw` moved, and by how much: onto a pad's centre, a via's centre or the 0.05 mm grid (direction §0.4b: a guide, never an error)."),
    Code::new("draw.stub", N, "An axis stub `pcbc draw` put in so a leg leaves or enters a pad of its net straight, along a pad axis through its centre (direction §5d); or a pad turned off 45-degree steps that no 0/45/90 leg can enter so."),
    Code::new("draw.corner", N, "A corner `pcbc draw` put in a leg that ran off 0/45/90, making both legs 0/45/90 (direction §0.7)."),
    Code::new("draw.via", N, "A via `pcbc draw` moved out of a pad of its net on one layer, along the pad's axis until its hole clears the pad, the copper running out to it."),
    Code::new("draw.link", N, "The compiled link a drawn polyline is (its end pads are the link's two stations), or that it is the net's copper of no link."),
    Code::new("draw.via_line", E, "A layer change whose link needs several vias, and no 0/45/90 leg at it is long enough for their line at the fab's hole-to-hole pitch: nothing is drawn."),
    Code::new("rip.none", E, "A `pcbc rip` target that is no copper line's id, route id, link or net in layout.core.star: nothing is removed."),
    Code::new("rip.removed", N, "A copper line `pcbc rip` removed from layout.core.star."),
    Code::new("move.unknown", E, "A move names no placed part, a pose off the 0.05 mm grid, or a part with no courtyard."),
    Code::new("move.needs_accept", E, "A move would overlap parts with their own Place() lines; each moves only when the move accepts it by name."),
    Code::new("move.no_room", E, "A lock the move accepts finds no grid pose clear of the other locks."),
    Code::new("sch.grid", E, "A schematic position or stub off the 1.27 mm grid KiCad connects on."),
    Code::new("sch.pin_ref", E, "A schematic pin is written KEY.PIN (the reference, or REF:UNIT, a dot, a pin's name or number)."),
    Code::new("sch.duplicate", E, "Two schematic.core.star lines lock one fact (one SchPlace per symbol, one SchRegion per name, one SchText per field, one SchLabel or SchPower per pin, one SchNet per net, one SchSheet), or a region names a member twice."),
    Code::new("sch.anchors", E, "A SchPlace with more than one anchor (at=, to=, along=, below=), a keyword its anchor does not take (pin= is to='s; side= and gap= are to='s and along='s), a SchRegion with at= and row=/col=, a label with both a stub and at=, or a stub's turn= without run= (or the reverse) or not across its side=."),
    Code::new("sch.region_name", E, "A region named auto-… is the layout's region of that anchor; its anchor must be among its members."),
    Code::new("ext.missing", W, "An external tool pcbc validates with is not installed (or not where PCBC_<TOOL> names): what it would have checked is not checked, and the output says so."),
    Code::new("ext.failed", E, "An external tool ran and did not give the result pcbc asked for; the fact carries what it said."),
    Code::new("ext.unpinned", W, "kicad-cli is not the KiCad pcbc is pinned to (pcbc_ext::PINNED_KICAD): the circuit and every KiCad answer are that version's, whose connection rules may differ (docs/rust-architecture.md §32.6). A known-answer test that runs KiCad refuses it."),
    Code::new("ext.timeout", E, "An external tool ran past its time limit and was stopped."),
    Code::new("kicad.malformed", EW, "A KiCad file, or an object in it, is not KiCad's format: text that does not parse, a field KiCad always writes that is absent, a value not of its type, or a net number missing from the net table. The object is not read. A warning where KiCad itself reads the value as its default and the object is read so: a footprint scale of 0 or less, read as 1."),
    Code::new("kicad.unmapped", EW, "A field on no closed list of the board reader (docs/rust-architecture.md §25.3, §34.9), a coordinate finer than KiCad's nanometre, or a footprint KiCad scales (a scale other than 1, whose copper KiCad scales; the footprint is not read): an error on a copper object (pad, track, via, copper zone, drawing or text on copper) or on Edge.Cuts, whose verdicts are then not checked; a warning anywhere else."),
    Code::new("kicad.version", W, "The board file's version has no reader known-answer test; the closed field lists still say what was not read."),
    Code::new("kicad.outline_open", E, "Edge.Cuts does not close: an edge's end meets no other edge, more than two ends meet at one point, or the board draws no outline at all. The edges through that point are in no loop."),
    Code::new("link.hint_differs", W, "A KiCad group pcbc:link:<net>:<from>><to> whose members differ from the copper inferred for that link, or that names no compiled link: the group is compared, never used (docs/rust-architecture.md §25.6)."),
    Code::new("link.hint_form", N, "A KiCad group named pcbc:… that is not of the form pcbc:link:<net>:<from>><to>: it is compared with no link."),
    Code::new("kicad.fill_outside", E, "A zone's saved fill reaches outside the zone's own outline. KiCad fills a zone only inside it, so the fill is not KiCad's: it is not read. The judgement on the saved fills goes without it, and KiCad's refill is judged once the arbiter runs."),
    Code::new("kicad.unfilled", W, "A copper zone was saved unfilled: the board as saved holds no copper for it, so what it would join or clear is judged only on KiCad's refill."),
    Code::new("project.missing", E, "The KiCad project is not there: no .kicad_pro where --project (or board.star's stem) points, or the project lacks its .kicad_sch, or a command that reads the board (verify, compile --write-rules) has a project with no .kicad_pcb, or a project file does not resolve to a file (a dangling symlink) or cannot be read (docs/rust-architecture.md §25.9.1, §32.6.3)."),
    Code::new("project.stem", E, "The project's files do not share its stem (KiCad pairs <stem>.kicad_pro, .kicad_pcb and .kicad_sch by name, so it reads none of the others), or a directory holds several projects."),
    Code::new("project.sheet_missing", E, "A sheet names a sub-sheet (its Sheetfile) that does not exist."),
    Code::new("project.outside", E, "A project file or a sub-sheet lies outside the project's directory (a path that leaves it, or a symlink whose target is outside it): it is not read."),
    Code::new("baseline.regression", E, "Against the baseline (`--baseline`), a verdict passed and now fails, was checked and now is not, or fails at both with a measure further past its limit; an error fact is new; or a requirement the baseline judged is gone together with its subject (a net, pin or part no longer on the sheet). The fact names the requirement and property, the new fact's code, items and places, or what left the sheet."),
    Code::new("baseline.improved", N, "Against the baseline, a verdict failed or was not checked and now passes, fails at both with its measures nearer their limits, or an error fact of the baseline is gone."),
    Code::new("baseline.requirement_removed", W, "A requirement the baseline judged is not in the physics file now while its subject stays on the sheet, so nothing compares it."),
    Code::new("baseline.new_requirement_fails", W, "A requirement new since the baseline fails: it is not a regression, since the baseline never judged it."),
    Code::new("baseline.newly_judged_fails", W, "A verdict not checked at the baseline is judged now and fails: it is not a regression, since the baseline never judged it (a baseline whose board does not read judged nothing)."),
    Code::new("baseline.other_build", W, "The baseline record was made by another pcbc version or build, or with another KiCad version, so a difference may be the tool's and not the design's."),
    Code::new("baseline.unavailable", E, "The baseline cannot be compared: this run has no arbiter (arbiter.no_kicad), so what only KiCad judges would be compared on neither side; the revision, the repository holding it or the baseline file is not found or does not read; the record is of another schema than this build's; the revision holds no physics file; the physics file does not load at the baseline or now; or the physics file or the project lies outside the repository. The gate fails closed on it."),
    Code::new("arbiter.no_kicad", E, "Verify needs the pinned kicad-cli (PCBC_KICAD_CLI, else PATH) and found none, or found one of another version (ext.unpinned's message): the board is judged on its saved fills, every verdict the arbiter would give is not checked, and a baseline is baseline.unavailable."),
    Code::new("arbiter.tool_older", E, "The project's board was written by a newer KiCad than the kicad-cli in use can read: KiCad is not run on it."),
    Code::new("arbiter.rules_differ", W, "The pcbc block of the project's .kicad_dru is absent or differs from the rules pcbc compiles for it (the Project variant), compared rule by rule as (name, constraint, layer, condition, severity): KiCad's editor shows the model other rules than the ones that judge the board. The block is compiled with what the owner's project holds (his classes, his board minimum and his rules outside the block, each restated where a compiled rule would lower it), so a change to those is a difference; his rules themselves are his and no difference (the record lists them as rules_outside). The arbiter's copy replaces the file whole, so no verdict changes."),
    Code::new("arbiter.setting_differs", W, "A write compile --write-rules would make into the project's .kicad_pro (a pcbc:* class or its pattern, a fab minimum or a DRC severity the project holds laxer than pcbc's): KiCad's editor holds the project to less than pcbc compiles. The arbiter's copy states every key pcbc owns whole, so no verdict changes."),
    Code::new("arbiter.exclusion", W, "The project excludes a DRC or ERC finding; the arbiter's copy excludes nothing, so the finding it hid comes back as its own fact."),
    Code::new("arbiter.groups_replaced", N, "The project's own groups were removed from the arbiter's copy (KiCad lets an item belong to one group), and pcbc's inferred link and neck groups put in."),
    Code::new("arbiter.fill_stale", W, "A zone's saved fill on a layer differs from KiCad's refill of the arbiter's copy, under the compiled rules (compared exactly on nm polygons, both areas stated): the editor shows the saved fill; the verdicts are judged on KiCad's refill."),
    Code::new("arbiter.setup", E, "A board setting with a fab-profile number disagrees with it (solder_mask_min_width against the profile's mask dam): the arbiter never rewrites it, and the fab receives what it shapes."),
    Code::new("rules.block_changed", W, "The pcbc block of the project's .kicad_dru changed outside pcbc since compile last wrote it: its text is not the text its begin line's sha was written for (a hand edit inside it), or it is not the block compile last wrote (.pcbc/rules.last; a Board Setup OK writes back the rules text it read when it opened). compile wrote the block again; the owner's rules outside it are untouched."),
    Code::new("rules.block_open", E, "The project's .kicad_dru has a `# pcbc begin <sha12>` line and no `# pcbc end` line after it: where pcbc's block ends, and so where the owner's rules after it resume, is not known. compile --write-rules left the file as it is, since writing it would delete every rule after the begin line; the .kicad_pro and limits.md are written as usual."),
    Code::new("project.open_in_kicad", W, "KiCad holds a lock on the project (~<stem>.kicad_pro.lck, .kicad_pcb.lck or .kicad_sch.lck: it is open in KiCad), so compile --write-rules did not write the .kicad_pro, since KiCad's next settings save would revert it; the fact names the lock and the writes not made. The .kicad_dru is written: KiCad reads it again at each DRC run."),
    Code::new("under.area", W, "An Under region KiCad can hold as a rule area (region=, every net, no route) has no board rule area named 'pcbc Under <REF>', or the area's corners are not the region's corners at the part's pose (on KiCad's integer nanometres), misses a layer, or keeps out less than tracks, vias, pads and copper pour: KiCad's DRC does not check the region (the canary names it). The fact gives the corners to draw, in board millimetres."),
    Code::new("rules.no_profile", E, "pcbc compile --write-rules was asked for a board that does not load clean with a Board() and its fab profile: no rules are compiled, and the project is not written."),
    Code::new("arbiter.local_clearance", W, "A pad's local clearance (its own, else its footprint's) holds it, in KiCad's DRC, below a compiled clearance: KiCad applies a pad's local clearance before any rule, floored only at the board minimum (the fab's floor in the arbiter's copy), so KiCad's check of that pad is weaker than the compiled rules. pcbc's judge measures the pad at the compiled number, so no verdict changes; the fact states the local, KiCad's and the compiled clearance."),
    Code::new("verify.rules_dropped", E, "KiCad's DRC report lacks the canary rule: KiCad did not read the compiled .kicad_dru (it drops a file it cannot parse, silently), so its DRC counts as not run."),
    Code::new("verify.drc", EW, "A violation KiCad's DRC found on the arbiter's copy under the compiled rules, at the compiled severity, with KiCad's type, items, positions and uuids. isolated_copper, track_dangling and track_not_centered_on_via are reported at KiCad's default and never counted."),
    Code::new("verify.sch_pcb", EW, "KiCad's schematic-to-board parity found the sheet and the board disagreeing (net_conflict, footprint_symbol_mismatch, extra_footprint, missing_footprint, …), at the compiled severity: the two files the model owns disagree. A symbol field the footprint carries otherwise is a warning, as it is in pcbc's parity (parity.field)."),
    Code::new("verify.parity_differs", E, "KiCad's parity and pcbc's parity report a different number of findings on one pad or Reference under one pcbc code through §32.7's map, or KiCad reports a parity finding the map holds no code for: the fact names what each said. The run is not ok until they agree."),
    Code::new("verify.unconnected", E, "KiCad found an item of a net not joined to the rest of its net on the refilled board."),
    Code::new("verify.erc", EW, "A finding of KiCad's ERC of the sheet, at KiCad's severity (pcbc compiles no electrical policy: KiCad's own defaults, its library checks ignored)."),
    Code::new("parity.part_missing", E, "A symbol of the sheet (a part, or a mechanical symbol with no pin) has no footprint of its Reference on the board."),
    Code::new("parity.part_extra", E, "A footprint no symbol of the sheet draws, with a pad on a net: the circuit is the sheet's alone."),
    Code::new("parity.duplicate_reference", E, "Two or more footprints of the board carry one Reference: a pad's name (U1.2) then names copper of several parts, so the circuit's parts, pins and stations do not map onto the board and no requirement is judged on it (every verdict not checked)."),
    Code::new("parity.board_only", N, "A footprint no symbol of the sheet draws, with no pad on any net or KiCad's board_only attribute (a fiducial, a mounting hole the sheet does not draw): handed to fab hygiene."),
    Code::new("parity.board_only_attr", E, "A board-only footprint that is on no sheet and does not set KiCad's board_only attribute: the sheet and the board disagree on the part list."),
    Code::new("parity.pad_gap", EW, "A footprint whose pads are not its bound entry's proven land puts two pads of different nets closer than compile holds the proven land to: an error under the fab's mask dam or the IPC-2221C spacing derived for the two nets, a warning when SMD pads are only under the fab's SMD pad-to-pad gap. The fact names both pads."),
    Code::new("parity.footprint", E, "A footprint's pads differ from its bound entry's proven land, by number, field and both values: KiCad copies a footprint exactly, so any difference is an edit."),
    Code::new("parity.pad_override", N, "A pad or footprint sets its own zone connection, thermal, clearance, mask or paste: a board may, so it is listed."),
    Code::new("parity.pad_net", E, "A numbered pad is on another net on the board than the circuit puts the pin of its number on, on no net where the circuit gives one (KiCad's lone-pin unconnected-(…) net included, as the pinned KiCad reports it), or on a net where its symbol has no pin of that number."),
    Code::new("parity.pin_without_pad", E, "A pin of the circuit whose number no pad of its footprint carries."),
    Code::new("parity.footprint_field", E, "A footprint's lib_id is not its symbol's Footprint field."),
    Code::new("parity.value", E, "A footprint's Value is not its symbol's."),
    Code::new("parity.attributes", E, "A footprint's DNP or exclude-from-BOM flag is not its symbol's."),
    Code::new("parity.field", W, "A symbol field other than Reference, Value and Footprint is missing from its footprint or differs there (one fact per footprint, naming each): the BOM takes its fields from the bound entries, so it decides no verdict."),
    Code::new("parity.footprint_path", W, "A footprint's path is not its symbol's uuid path: KiCad's parity matches by Reference and does not report it, and the next update from the schematic relinks or replaces such a footprint."),
    Code::new("parity.stackup", E, "The board's stackup differs from the fab profile's, decimal-exact: copper layers, copper thickness, dielectric thickness and Dk, finished thickness."),
    Code::new("parity.no_stackup", W, "The board writes no stackup: KiCad reads its defaults, and impedance and IPC-2152 read the fab profile's stack either way."),
    Code::new("verify.via_current", E, "A hop of a Path changes layer through fewer barrels at its tightest (the minimum cut) than carry its amps at its rise (§25.8 V5)."),
    Code::new("verify.narrow_branch", N, "Copper of a link narrower than its current needs, off the route the current has at full width (§25.8 V4)."),
    Code::new("verify.within_uncertainty", W, "No method's interval lies wholly on one side of the requirement's limit: the verdict is not checked, and the fact names the method that would decide (§25.7)."),
    Code::new("verify.methods_disagree", E, "One method surely passes a requirement property and another surely fails it: the verdict is not checked, and the run is not ok (§25.7)."),
    Code::new("sch.not_drawn", E, "The sheet is not drawn: the circuit it would draw has an error (load, bindings, references, nets, a part's symbol or footprint)."),
    Code::new("sch.no_symbol", E, "A part has no symbol the sheet can draw (part.symbol says why)."),
    Code::new("sch.unannotated", E, "A part's reference ends in `?`: KiCad keys a pin by (reference, number), so the sheet's nets cannot be told apart; the symbol is no part until the sheet is annotated."),
    Code::new("sch.duplicate_reference", E, "Two placed symbols that are not the units of one part (another library symbol, or a unit drawn twice) carry one reference: KiCad's export merges them into one component of more symbols than the units it shows placed (a unit is shown placed by a pin no other unit draws being on a net)."),
    Code::new("sch.no_kicad", E, "kicad-cli is not installed (or not where PCBC_KICAD_CLI names): the circuit is KiCad's netlist export of the sheets, so there is none to read (docs/rust-architecture.md §32.6)."),
    Code::new("sch.export_failed", E, "kicad-cli's netlist export of the sheets failed, or what it wrote does not read; the fact carries what KiCad said. There is no circuit."),
    Code::new("sch.kicad_said", W, "kicad-cli's netlist export of the sheets succeeded and said something (\"schematic has annotation errors\"): the fact carries what it said, kept with the cached export, so every command that reads the circuit reports it."),
    Code::new("sch.not_cached", W, "The circuit was exported but could not be cached under <project>/.pcbc/ (the directory is not writable): the next command exports it again."),
    Code::new("sch.pin_on_two_nets", E, "KiCad's export puts one pin (reference, number) on two nets: a pin a symbol's units share, wired apart in two units, or one number drawn at two points of a unit. A pad is on one net, so no board can build it."),
    Code::new("sch.unknown", E, "A schematic.core.star line names a part, unit, pin or net the board does not have, or a part of several units by its reference where one unit is meant (REF:UNIT)."),
    Code::new("sch.frame", E, "A pose (SchPlace(at=)) for a symbol in no declared region (a pose is in its region's frame), or a relation to a symbol of another region."),
    Code::new("sch.relation", E, "A relation no drawing can meet: a target pin on no net, a pin= on another net than its target's, a part with no pin on the target's net, a label on a supply or a power symbol on a signal, attachments that go round in a circle."),
    Code::new("sch.unplaced", E, "The layout found no clean place for a symbol within its reach; the sheet leaves it out (so its netlist is short)."),
    Code::new("sch.unnamed", E, "The layout found no clean spot for a group's label or power symbol near its pins; the group carries no name (so KiCad names its net itself)."),
    Code::new("sch.unflagged", E, "A supply net's PWR_FLAG found no clean spot, so KiCad's ERC finds its power pins undriven."),
    Code::new("sch.lock_unmet", W, "A schematic.core.star line the drawing cannot honour: a relation whose part found no clean spot on a wire from its node (drawn apart, named at both ends), or a pose, field, label or power symbol that is not clean where the line puts it (the layout's own choice stands). The fact is at the line."),
    Code::new("sch.stacked_nets", E, "Pins a part's symbol stacks on one point are bound to different nets (or some to none); KiCad joins stacked pins into one net, so the sheet would join the board's nets."),
    Code::new("sch.symbol_text", W, "A symbol's library drawing puts its own pin numbers or names over one another (KiCad prints them overlapped); the layout cannot move them, since the library symbol is the part's input."),
    Code::new("stage.write", E, "A stage or command could not write its files (the path and the system's error): the previous result stands, and spec init and spec record leave no file half written."),
    Code::new("sch.drawn_apart", W, "The layout found no clean spot on a wire from the node a part hangs off; the part is drawn apart and both ends carry the net's name."),
    Code::new("sch.supply_as_signal", N, "A supply net a part's output (or tri-state, open-collector, open-emitter) pin drives, with no power output: KiCad's ERC refuses a PWR_FLAG beside such a pin, so the sheet names the net with labels."),
    Code::new("sch.text_crowded", W, "A symbol's Reference and Value have no clean spot; they are drawn where they collide, and the score counts it."),
    Code::new("sch.region_overlap", E, "Two regions' frames overlap on the sheet (a locked origin, SchRegion(at=), named where one is)."),
    Code::new("sch.paper", E, "The drawing does not fit the paper (SchSheet(paper=), or the largest pcbc picks) inside its border and clear of its title block."),
    Code::new("sch.generator", E, "A generator defect: gen's primitive lines do not read back, or the written sheet does not decompile to them."),
    Code::new("sch.readability", E, "A hard readability finding on the drawn sheet (an overlap, a wire through text, over a pin or along another wire, a part off the paper, a region frame, a wire crossing, through a symbol, or neither horizontal nor vertical); with KiCad, judged on KiCad's own drawing."),
    Code::new("sch.netlist", E, "KiCad's netlist of the sheet differs from the board's: a net split, joined, missing a pad, carrying another, or named otherwise."),
    Code::new("sch.erc", EW, "A finding of KiCad's ERC on the sheet, at KiCad's severity (pin_to_pin warnings are the symbols' own pin types)."),
    Code::new("fab.stack", E, "A Fab() stack is not copper and dielectric alternating from F.Cu to B.Cu with inner layers In1.Cu, In2.Cu, …"),
    Code::new("fab.row", E, "A Fab() impedance row: a diff row names its gap_mm, an se row has none."),
    Code::new("fab.via", E, "The via a Fab() places (via_drill_mm, via_diameter_mm) is under the profile's own via limits."),
    Code::new("board.missing", E, "No Board(): the fab profile is a requirement."),
    Code::new("board.duplicate", E, "Board() is written twice."),
    Code::new("board.no_source", W, "Board() environment numbers carry no source= (direction §0.1: every number states its source)."),
    Code::new("plane.unknown_net", E, "Plane() names a net nobody declared."),
    Code::new("plane.layer", E, "Plane() names a copper layer the fab profile does not have."),
    Code::new("plane.layer_taken", E, "Two Plane()s pour one layer."),
    Code::new("net.duplicate", E, "A net is declared twice (board.star), or stated twice by Ground, Rail or Net (the physics file)."),
    Code::new("net.undeclared", E, "A pin is bound to a name no Net()/Power()/Ground() declares."),
    Code::new("net.unused", W, "A net is declared and no pin is bound to it."),
    Code::new("net.volts_on_rail", E, "NetReq(volts=) on a Power(): a supply's voltage is its Rail(nominal=, tol_pct=), and peak= where it reaches higher (direction §0.7)."),
    Code::new("net.volts_not_derived", E, "Nets whose voltage compile does not derive, each with why: nothing drives it; a connector (driven from off the board); a capacitor or crystal to a net that moves (a bootstrap, a charge pump, an AC coupling: it sits at that net plus the stored charge); an inductor on a pin a part drives, or kind=\"switch\" (a switch node, past its DC levels); a device=\"other\" part; a driving pin whose part has no rail; a ground nothing ties it to. Each needs NetReq(volts=); no clearance to them is derived, and a clearance compile cannot derive stops the build (owner, 2026-10-31)."),
    Code::new("clearance.not_derived", E, "Clearances between voltage classes that compile does not derive for want of a board input or a ground tie: Board(altitude_m=) above 30 V on uncoated outer copper (IPC-2221C's B2 and B3 part there), or a Bridge() between grounds nothing ties (no voltage between their nets is defined). The fact names every pair, those requirements' clearance verdicts stop at compile, and the build stops (owner, 2026-10-31)."),
    Code::new("net.ground_volts", E, "NetReq(volts=) on a Ground(): a ground is the 0 V its domain is measured from."),
    Code::new("part.duplicate_ref", E, "A reference is used twice."),
    Code::new("part.symbol", E, "A part's symbol is missing or does not parse; the symbol is the pin map."),
    Code::new("part.footprint", E, "A part's footprint is missing or does not parse."),
    Code::new("part.pin_without_pad", E, "A symbol pin lands on a pad number the footprint does not have (direction §4d: the map is proven at load)."),
    Code::new("part.optional_pin", E, "optional_pins= names a pin the symbol does not have."),
    Code::new("part.lcsc", N, "A placed SMT part names no LCSC number, so the fab profile's assembly service does not place it (optional per part, direction §0.7)."),
    Code::new("part.no_3d", W, "A part's footprint names no 3D model, or names one that is not in the part directory."),
    Code::new("part.rating_pin", E, "pin_volts_max= names a pin the part's symbol does not have."),
    Code::new("part.rating_pins", E, "amps_max= or watts_max= on a part that does not have two pins (they are the current through, the power in, a two-pin part)."),
    Code::new("part.no_source", W, "A part's ratings carry no ratings_source=, or its pin_roles= no pin_roles_source= (direction §0.7: a datasheet number with no source is a warning)."),
    Code::new("part.registration", EN, "A part's footprint is not registered against JLC's footprint for its LCSC number (direction §4d): an error when its orientation matters or JLC's land does not fit, a note when the part is its own turned self."),
    Code::new("part.pin_roles", N, "An IC's or transistor's pins with no role in part.star (pin_roles=, from the datasheet's pin-function table) and a symbol type that states none (a fetched symbol types every pin unspecified): a net such a pin may drive is bounded by the part's supplies and has no number it surely reaches, so a rating only that bound exceeds is not judged."),
    Code::new("part.pin_role", E, "pin_roles= names a pin the part's symbol does not have."),
    Code::new("part.pin_spacing", E, "Two pads of one placed part on different nets are closer than IPC-2221C Table 6-1's component-lead column asks at the voltage between those nets (A6 coated; A7 uncoated up to 3050 m, A8 above). The fact names the pins, pads, nets, the gap and the spacing; the part's land or the voltage on its pins is the input."),
    Code::new("part.mask_bridge", E, "Two pads of one placed part on different nets leave a solder-mask dam (their gap less both mask margins) under the fab profile's mask_bridge_min_mm: the fab cannot hold the dam, so solder can bridge them. The fact states the pads, nets, gap, margins and the limit."),
    Code::new("part.pad_gap_fab", W, "Two SMD pads of one placed part on different nets are closer than the fab profile's SMD pad-to-pad clearance (smd_pad_clearance_mm). The fact states the pads, nets, the gap and the limit."),
    Code::new("part.pin_spacing_bound", E, "As part.pin_spacing, measured on pad copper pcbc can only hold by a superset (rounded corners beside chamfers, a trapezoid, a concave or unfilled custom primitive, an arc): the true gap is at least the one shown and is not derived, and a clearance compile cannot derive stops the build (owner, 2026-10-31, L)."),
    Code::new("part.rating_volts", E, "The voltage a part sees in this circuit is above its volts_max= or pin_volts_max=."),
    Code::new("part.rating_amps", E, "The current a Path puts through a two-pin part is above its amps_max=."),
    Code::new("part.rating_watts", E, "The power a resistor dissipates is above its watts_max=: V² / R, V the voltage across it the circuit surely reaches (both nets fixed, or a resistive divider solved at every tolerance corner; R at its high tolerance). A larger bound alone (the largest difference the two nets' ranges allow, R at its low tolerance) never fails it: that is part.rating_not_checked."),
    Code::new("part.rating_not_checked", W, "Declared ratings the circuit could not be judged against: no number the circuit surely reaches is over the rating, but its bound is, or a voltage is not known. Each item names the rating, both numbers and the missing input (NetReq(volts=), or tol_pct= on a divider's resistors)."),
    Code::new("part.load", E, "A part() directory does not load (no part.star, or it does not evaluate); its instances have no library entry."),
    Code::new("part.component_twice", E, "part.star declares more than one Component()."),
    Code::new("part.value", E, "A generic passive's value is not a resistance or a capacitance pcbc reads (10k, 4k7, 100nF, 4u7)."),
    Code::new("part.passive_mismatch", E, "One generic passive MPN in one package is declared with two LCSC numbers or manufacturers."),
    Code::new("part.symmetric", E, "symmetric= turns a pin onto a pin that is not interchangeable with it (direction §4c G1, owner 2026-10-26)."),
    Code::new("pin.unknown", E, "A pin keyword is not a pin of the part's symbol."),
    Code::new("pin.unbound", E, "Pins of a placed part are bound to no net (NC/DNC, no_connect and optional_pins may stay unbound). On the sheet: a pin of a fitted part alone on its net, with no KiCad no-connect flag and an entry that does not let it float; or any open pin of a two-terminal part, flag or not."),
    Code::new("instance.reference", E, "A placed part takes one positional argument, its reference."),
    Code::new("instance.pin_value", E, "A pin is bound to something that is not a net or NC."),
    Code::new("instance.pin_twice", E, "One pin is bound twice in one placement."),
    Code::new("instance.pin_spelling", E, "A pin named by a bare number is bound as p<number>=, the one spelling for it."),
    Code::new("instance.prefix", E, "A reference does not start with its part's prefix (then nothing, a digit or an underscore)."),
    Code::new("spec.gap", E, "A required value of the physics file is GAP: owed, not yet decided. One fact per subject it leaves open, naming the statement, the field, the line and what it stops (a Net's kind: its voltage is not derived; a Rail's nominal: it has no voltage; a Rail's tol_pct: its highest voltage is not derived, so ratings are judged at its nominal and no clearance is sized from it; Board's fab: compile does not run)."),
    Code::new("spec.auto_net", E, "A physics statement names a net by the name KiCad made for it (`Net-(…)`, `unconnected-(…)`): such a name is made from a reference and a pin, so re-annotating the sheet renames the net. Label the net on the sheet to state it."),
    Code::new("spec.not_fitted", E, "A requirement names a part, pin or station outside the fitted circuit: a part marked DNP, or out of the BOM, has no device to judge."),
    Code::new("spec.no_record", E, "The top physics file has no Netlist() record: `pcbc spec record` writes it from the sheet, so a circuit change lands in the reviewed diff."),
    Code::new("spec.netlist_changed", E, "The sheet's circuit differs from the physics file's Netlist() record: a net gained or lost pins, a net is new or gone, a part is added or removed, or its Value, MPN, footprint or flags changed. The fact names each change; `pcbc spec record` accepts it."),
    Code::new("spec.net_renamed", E, "A recorded net's exact pins now carry another name on the sheet: the fact names both. `pcbc spec record` accepts it, and a statement naming the old name is spec.unknown_net."),
    Code::new("edit.conflict", E, "pcbc spec set, add or remove was given --expect a closure sha that is not the physics closure now: the top file, a file it loads or a part.star changed since the writer read it. Nothing is written; read it again (`pcbc spec show`)."),
    Code::new("edit.not_literal", E, "pcbc spec set or remove names a statement that is not a call standing at the top level of the top physics file (a function builds it, or a loaded file states it), or a field whose value is an expression or a name, or a citation to drop that stands in a name or call (`_S`); or pcbc spec set or add was given a value that is not one literal (a call, a name but a fab profile's, an expression, two values), which would leave the field read-only or hide a statement in another's argument. The fact names the line and the builder, file or expression, or the value. Nothing is written; --cite gives a value its new citation without dropping the old."),
    Code::new("edit.invalid", E, "pcbc spec set, add or remove would give the physics file an error it does not have (a GAP's spec.gap and an owed field's own fact aside), or was given a --cite that names another field's segment: the fact is that error. Nothing is written."),
    Code::new("edit.unknown_id", E, "pcbc spec set or remove names an id no statement of the top physics file answers to: the fact lists the ids `pcbc spec show` gives. Nothing is written."),
    Code::new("spec.exists", E, "pcbc spec init was asked for a physics file that exists: init writes a project's first physics file and never overwrites one; `pcbc spec record` rewrites its record."),
    Code::new("net.unstated", E, "A net the sheet names (a label or a power symbol) that no Ground, Rail or Net statement of the physics file states. A net KiCad names itself needs no statement."),
    Code::new("part.unbound", E, "A BOM part of the sheet binds no library entry: no entry under components/ has its (MPN, footprint name), or its MPN or Footprint field is empty. The fact names what the symbol carries; everything that reads the entry is not checked."),
    Code::new("part.ambiguous", E, "Two library entries have one (MPN, footprint name), so a sheet part binds neither."),
    Code::new("part.symbol_differs", E, "The sheet's embedded symbol pins (number, name, electrical type) differ from the bound entry's .kicad_sym: nothing else holds the pin → pad map."),
    Code::new("part.value_differs", E, "The bound entry states value= and the sheet's Value differs (a resistor's or a capacitor's compared as a quantity, so 100n equals 100nF)."),
    Code::new("part.lcsc_differs", E, "The sheet's LCSC field differs from the bound entry's lcsc=."),
    Code::new("part.pin_split", E, "Pins of one name of a sheet part sit on different nets: pcbc's part model keys a pin by name, one pin holding all its pads, so it cannot hold the part."),
    Code::new("sch.field_name", W, "A placed symbol spells a BOM field another way (`LCSC Part`, `Mpn`): the field is not read. The BOM fields are exactly MPN, LCSC and Manufacturer."),
    Code::new("spec.no_source", W, "A requirement's numbers carry no source (direction §0.1: every number states its source): the fact lists each field whose number source= does not cite, by its own `field: …` segment or the statement's part before the segments (docs/rust-architecture.md §34.3.3). A segment with no text cites nothing: `pcbc spec set` writes one when it changes a value with no --cite."),
    Code::new("spec.unknown_net", E, "A requirement names a net nobody declared; on the sheet, a statement names a net the sheet does not have (the fact lists the sheet's nets ending in the name written)."),
    Code::new("spec.unknown_pad", E, "A requirement names a REF.PIN that does not exist (on the sheet: no part of that reference, or no pin of that name or number on its symbol)."),
    Code::new("spec.unknown_part", E, "A requirement names a part reference that is not placed."),
    Code::new("spec.ambiguous_pin", E, "A REF.X names one pin by name and another by pad number."),
    Code::new("spec.empty", W, "A requirement states no number: nothing about its subject is judged."),
    Code::new("spec.pad_net", E, "A Path station is not on the path's net."),
    Code::new("spec.layer", E, "layers= names a layer the fab profile does not have."),
    Code::new("spec.reference", E, "reference= names a net that is not poured on any layer."),
    Code::new("spec.conflict", E, "Two statements give one property of one subject different values (one home per property)."),
    Code::new("spec.repeated", N, "Two statements give one property of one subject the same value."),
    Code::new("path.stations", E, "A Path needs two or more stations."),
    Code::new("path.no_temp_rise", E, "A Path with amps= has no temp_rise_c=; the copper cannot be sized (audit-numbers #8)."),
    Code::new("path.draw_station", E, "amps={station: A} names a station the Path does not have."),
    Code::new("path.station_twice", E, "A Path names one station twice."),
    Code::new("path.draw_first", E, "amps={station: A} names the Path's first station, where its current enters."),
    Code::new("path.no_tolerance", W, "A Path with z_se_ohm= has no z_tol_pct=; the impedance has no band to be judged against."),
    Code::new("path.vias_conflict", E, "vias= and vias_max= disagree (vias=False with a budget, or vias=True with none)."),
    Code::new("path.mid_station_pads", E, "A station of several pads in the middle of a Path with amps=: its current would pass between the pads inside the part."),
    Code::new("path.pair_station_pads", E, "A Path on a pair net starts or ends on a station of several pads; a pair's Path starts and ends on one pad each."),
    Code::new("path.pair_member_field", E, "A Path on a Pair member gives a field; the pair's numbers are the Pair's, and its Path names stations only."),
    Code::new("path.bus_member_length", E, "A Path on a Bus member gives length_mm=; a Bus holds each member's length budget."),
    Code::new("path.return_path", E, "A Path with amps= on a poured ground is a return path, which is not built."),
    Code::new("path.pour_field", E, "A Path with amps= on a poured net gives a copper field; on a pour the copper is the pour."),
    Code::new("path.sense_amps", E, "A sense Path gives amps=; a sense branch carries a measurement, not a load."),
    Code::new("path.rise_no_amps", E, "A Path gives temp_rise_c= and no amps=; a rise sizes a current."),
    Code::new("path.sense_backwards", E, "A sense Path is written backwards: its far station is on the load, a current entry, or another Path's station."),
    Code::new("path.balance", E, "The Paths that leave a station carry more current than the Paths that enter it."),
    Code::new("path.cycle", E, "A Path's link joins two stations other links already join: the declared links close a loop."),
    Code::new("rail.partial", W, "A Rail() lacks ripple_mv=, transient_mv= or step_a=/step_ns=: the budgets they would set are not checked."),
    Code::new("rail.peak_low", E, "Rail(peak=) is not above nominal plus tolerance; peak= is a voltage the rail reaches above that."),
    Code::new("pair.no_impedance", E, "A Pair has no z_diff_ohm=; its geometry cannot be sized (audit-numbers #2)."),
    Code::new("pair.row_geometry", E, "A Pair with no gap_mm= would take the fab profile's published row, and a layer it may run on is not the geometry the row was solved for (outer copper with its reference plane the row's height away): the row's width does not hold there, so the gap is required."),
    Code::new("pair.no_gap", EW, "A Pair has no gap_mm= and the fab profile publishes no differential row at its impedance: width and gap are two unknowns of one impedance, so the gap is required to size it (an error at check and compile; a warning in verify, which judges the pair's copper laid)."),
    Code::new("impedance.no_form", E, "A Path's or Pair's layers= names a layer whose impedance pcbc has no closed form for (an inner coupled pair; an inner track with a plane on one side; an outer one with no plane beside it). Such a layer is allowed only with em_layers=, which requires the openEMS check at validation (owner, 2026-10-31)."),
    Code::new("impedance.layers_narrowed", N, "A Path or Pair with an impedance and no layers= runs only on layers whose impedance pcbc derives; the fact names those left out and why."),
    Code::new("impedance.no_layer", EW, "No layer a Path's or Pair's impedance may run on has a closed form, and none is opted in with em_layers= (an error, except a Pair's in verify, which judges the pair's copper laid: a warning)."),
    Code::new("impedance.em_outside_layers", E, "em_layers= names a layer that layers= does not allow."),
    Code::new("impedance.em_without_impedance", E, "em_layers= on a Path that states no z_se_ohm=: there is no impedance to check."),
    Code::new("pair.gap_from_row", N, "A Pair with no gap_mm= takes the fab profile's published differential row at its impedance: its width and gap (owner, 2026-10-31)."),
    Code::new("pair.kicad_unrecognised", W, "A Pair whose two nets KiCad would not read as a differential pair (DRC_ENGINE::MatchDpSuffix: a name's last character other than a digit or `_` is `+` or `P` on the positive member and `-` or `N` on the negative, the names otherwise equal). KiCad's interactive pair router and its pair checks do not see it; verify judges the pair either way. Rename the sheet's labels to make KiCad see it."),
    Code::new("pair.no_tolerance", W, "A Pair has no z_tol_pct=; its impedance has no band to be judged against."),
    Code::new("pair.no_skew", W, "A Pair has no skew_ps=; skew is not checked (audit-numbers #3)."),
    Code::new("pair.no_uncoupled", W, "A Pair has no uncoupled_mm=; uncoupled length is not checked (audit-numbers #4)."),
    Code::new("pair.asymmetric", W, "A coupled section of a Pair whose two members differ in width: no structure pcbc has is of unequal strips, so its impedance is not derived and its length counts against uncoupled_mm as not derived."),
    Code::new("pair.outside_validity", W, "A coupled section of a Pair whose geometry lies outside every structure's validity (Kirschning-Jansen's stated range; coupled CPWG's openEMS rows): its impedance is not derived and its length counts against uncoupled_mm as not derived. The fact names each structure and what lies outside it."),
    Code::new("pair.no_reference", W, "A coupled section of a Pair over less reference plane than the closed forms assume: more than 5 % of its return falls where the plane has no copper (loop_measure::DISPLACED_MAX); not derived."),
    Code::new("pair.skew_not_derived", W, "A Pair's skew needs every leg of its members outside their shared sections inside Hammerstad-Jensen's microstrip validity and every layer they run on with a dielectric to a plane in the fab profile's stack (a section's own time is the same on both members and cancels). Where one is missing its skew is not checked; the fact names it."),
    Code::new("pair.member_copper", E, "Copper of a Pair's member that is no straight leg, via or pad (an arc, a fill, a copper drawing): V8 reads sections, widths and lengths on straight legs, so the member's impedance, uncoupled length and skew are not checked; the fact names the copper."),
    Code::new("pair.kicad_name", E, "No name KiCad reads as a differential pair (a last letter P/N or +/-, digits and _ after it) is free for a Pair's two nets: each candidate is another net's name, so KiCad's pair rules cannot apply."),
    Code::new("pair.same_net", E, "Both members of a Pair are one net."),
    Code::new("bus.members", E, "A Bus needs two or more nets."),
    Code::new("bus.no_skew", W, "A Bus has no skew_ps=; skew is not checked (audit-numbers #5)."),
    Code::new("loop.pads", E, "A Loop needs three or more pads."),
    Code::new("loop.no_budget", W, "A Loop has no max_nh=; its inductance is not checked (audit-numbers #25, #27)."),
    Code::new("thermal.no_rise", W, "A Thermal gives neither rise_c= nor tj_max_c=: the land's heat has no limit to be judged against."),
    Code::new("thermal.two_limits", E, "A Thermal gives both rise_c= and tj_max_c=: one land, one limit."),
    Code::new("thermal.no_ambient", W, "A Thermal's tj_max_c= is a rise only over Board(ambient_c=), which the board does not give."),
    Code::new("thermal.tj_under_ambient", E, "A Thermal's tj_max_c= is not above Board(ambient_c=): no heat can leave the land."),
    Code::new("thermal.pin_of_many_pads", E, "Thermal names a pin of several pads; it names one land."),
    Code::new("keepaway.same_net", E, "KeepAway names one net twice."),
    Code::new("isolation.overlap", E, "A net is on both sides of an Isolation."),
    Code::new("isolation.no_environment", E, "Isolation needs Board(pollution_degree=, overvoltage_category=)."),
    Code::new("rail.not_power", E, "Rail() names a net that is not a Power()."),
    Code::new("rail.missing", E, "A Power() net has no Rail(nominal=, tol_pct=): every rail declares its voltage (direction §0.7)."),
    Code::new("analog.no_noise", W, "An analog net states no noise_mv= (on its Net in a physics file, a NetReq on a board); its pickup and keep-away budgets are not checked."),
    Code::new("switch.no_input", W, "A switch node states no rise_ps= (on its Net in a physics file, a NetReq on a board); its hot-loop and coupling budgets are not checked."),
    Code::new("path.link_twice", E, "Two Paths name one link (two consecutive stations); a link carries one width."),
    Code::new("path.sense_on_plane", E, "A sense path on a poured net: the pour joins its far pad, so it is not Kelvin."),
    Code::new("path.sense_every_pad", E, "A sense path names every pad of its net; nothing is left to be the rail it leaves."),
    Code::new("hygiene.grid", E, "A footprint's origin is off the 0.05 mm placement grid, or it is turned by other than a quarter turn (owner preference, direction §5d; reported apart from the physics, §25.20 question 14)."),
    Code::new("hygiene.fiducial", E, "The fab profile's assembly service places by fiducials and the board has too few, or one whose copper dot or mask opening is not the rule's, or whose mask opening's edge stands nearer the board edge than the rule's distance (read from the opening's edge, §25.20 question 13)."),
    Code::new("loop.withheld", W, "A Loop's inductance has no number on the board: more than 5 % of its return falls where its plane has no copper (loop_measure::DISPLACED_MAX, the image model's stated screen), or a step has no route on the loop's side of its plane; the fact names the point or the step, and a field solver is the tool that answers. Its area and routes are still reported."),
    Code::new("under.no_body", W, "An Under() names neither body= (the part's package outline) nor region=: there is no region to judge, so its verdict is not checked."),
    Code::new("under.two_regions", E, "An Under() names both body= and region=: one rule, one region; a second region is a second Under()."),
    Code::new("under.route", E, "An Under()'s routes= names no declared Loop (a route is a Loop's pads in order, as its key spells them)."),
    Code::new("under.body_check", W, "An Under()'s body= and the footprint's F.Fab body box differ by more than 0.1 mm on a side, or the footprint draws no F.Fab body to check it against: the fact states both."),
    Code::new("loop.station_many_pads", E, "A Loop station is a pin of several pads; a station is one pad."),
    Code::new("loop.pad_twice", E, "A Loop passes one pad twice."),
    Code::new("loop.step", E, "A Loop step is neither one net nor one part."),
    Code::new("loop.shape", E, "A Loop crosses fewer than two parts or touches fewer than two nets."),
    Code::new("loop.twice", E, "Two Loops close through the same pads."),
    Code::new("thermal.twice", E, "Two Thermals name one land."),
    Code::new("timing.twice", E, "A net is timed by two Pairs/Buses; its skew budget is one statement's."),
    Code::new("timing.member_path", E, "A Pair or Bus member with more than two pads needs exactly one Path naming its stations (physics-subjects KD8)."),
    Code::new("bridge.twice", E, "Two Bridges tie the same grounds."),
    Code::new("part.pad_two_pins", E, "One pad number carries two pin names."),
    Code::new("part.pin_name_units", E, "One pin name is drawn on several units with different pads; binding by name would join them."),
    Code::new("part.pads_touch", E, "Pads of different pins touch on the footprint; the land shorts them."),
    Code::new("part.pad_no_size", E, "A footprint pad has no size."),
    Code::new("bridge.same_net", E, "A Bridge names one net twice."),
    Code::new("bridge.not_ground", E, "A Bridge side is not a Ground()."),
    Code::new("bridge.off_board", E, "An off_board Bridge needs the two pads that leave the board and why=."),
    Code::new("bridge.off_board_pad", E, "An off_board Bridge pad is not on its ground."),
    Code::new("bridge.at", E, "A Bridge names one tying part."),
    Code::new("bridge.no_part", E, "The Bridge's tying part is not on the board."),
    Code::new("bridge.not_two_pin", E, "The tying part does not have two pins."),
    Code::new("bridge.not_across", E, "The tying part is not one pad on each ground."),
    Code::new("bridge.not_one_point", E, "Another two-pin part also joins the grounds."),
    Code::new("bridge.ac", N, "The tie is a capacitor: AC only."),
    Code::new("grounds.untied", N, "Two grounds with no tie and no Bridge()."),
    Code::new("path.current_over_impedance", E, "A Path's current needs a wider track on a layer than its impedance allows there: the impedance width cannot carry it."),
    Code::new("path.impedance_unbuildable", E, "A Path's single-ended impedance needs a track under the fab's narrowest on every layer it may run on."),
    Code::new("pair.impedance_unbuildable", EW, "No way to a Pair's impedance is buildable: at its written gap the width is under the fab's narrowest track on every layer it may run on, or, with no gap written, every structure is refused on every layer (outside its validity, under the narrowest track, or its interval leaving the band at the least gaps its nets allow). An error at compile; a warning in verify, which judges the pair's copper laid."),
    Code::new("pair.candidates_not_derived", W, "A Pair's candidate geometries need the least gap between its members and to the ground beside them, and the clearance between those nets is not derived."),
    Code::new("pair.gap_under_clearance", E, "A Pair's gap_mm= is under the clearance its two nets need on a layer it may run on (the fab's minimum, or IPC-2221C Table 6-1 at the voltage between them in the board's own column: B1 inner, B5 coated, B2/B3 by altitude)."),
    Code::new("pair.gap_not_judged", W, "A Pair's gap_mm= is judged against the fab's minimum only: the clearance between its nets is not derived (a voltage not known, grounds not tied, or Board(altitude_m=) above 30 V); the fact names the missing input."),
];

pub fn explain(code: &str) -> Option<&'static Code> {
    CODES.iter().find(|c| c.code == code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn severity_of(call: &str) -> Option<Severity> {
        let last = call.rsplit("::").next().unwrap_or(call);
        let fact = call.ends_with(&format!("Fact::{last}"));
        match (fact, last) {
            (true, "error") | (false, "error" | "err" | "refuse") => Some(Severity::Error),
            (true, "warning") | (false, "warning") => Some(Severity::Warning),
            (true, "note") => Some(Severity::Note),
            _ => None,
        }
    }

    /// The string literal starting at `text[i]` (a `"`), and the index after it.
    fn literal(text: &str, i: usize) -> Option<(&str, usize)> {
        let b = text.as_bytes();
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let mut j = i + 1;
        while j < b.len() && b[j] != b'"' {
            j += if b[j] == b'\\' { 2 } else { 1 };
        }
        Some((&text[i + 1..j], j + 1))
    }

    fn skip_ws(text: &str, mut i: usize) -> usize {
        while text.as_bytes().get(i).is_some_and(|c| c.is_ascii_whitespace()) {
            i += 1;
        }
        i
    }

    /// Every (code, severity) a source file emits: a call whose name states the severity (`Fact::error(`, `error(`,
    /// `warning(`, `err(`, `refuse(`) on a code literal; a `code:` field (a binding refusal, always an error); and
    /// the language tables' `fact(name, ty, "code", "severity", …)` (the board's and the physics file's).
    fn emitted(name: &str, text: &str) -> Vec<(String, Severity)> {
        let mut out = Vec::new();
        let b = text.as_bytes();
        let ok = |c: &str| c.contains('.') && !c.contains(' ');
        for (open, _) in text.match_indices('(') {
            let mut k = open;
            while k > 0 && (b[k - 1].is_ascii_alphanumeric() || b[k - 1] == b'_' || b[k - 1] == b':') {
                k -= 1;
            }
            if k > 0 && b[k - 1] == b'.' {
                continue;
            }
            let call = &text[k..open];
            let at = skip_ws(text, open + 1);
            if call == "fact" && (name == "table.rs" || name == "physics.rs") {
                // fact("name", Ty::…, "code", "severity", …)
                let Some((_, after)) = literal(text, at) else { continue };
                let rest = &text[after..];
                let lits: Vec<&str> = rest.split('"').skip(1).step_by(2).take(2).collect();
                if let [code, sev] = lits[..] {
                    let s = match sev {
                        "error" => Severity::Error,
                        "warning" => Severity::Warning,
                        _ => Severity::Note,
                    };
                    out.push((code.to_string(), s));
                }
                continue;
            }
            let Some(sev) = severity_of(call) else { continue };
            if let Some((code, _)) = literal(text, at).filter(|(c, _)| ok(c)) {
                out.push((code.to_string(), sev));
            }
        }
        for (i, _) in text.match_indices("code:") {
            if let Some((code, _)) = literal(text, skip_ws(text, i + 5)).filter(|(c, _)| ok(c)) {
                out.push((code.to_string(), Severity::Error));
            }
        }
        out
    }

    /// Every code a crate emits is in CODES, at exactly the severities its emission sites write (owner, 2026-10-31:
    /// `pcbc explain` shows a code's severity, so each site states it statically).
    #[test]
    fn every_emitted_code_is_explained() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found: BTreeMap<String, BTreeSet<Severity>> = BTreeMap::new();
        // Every source file of every crate, a module directory's included.
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        let mut dirs: Vec<std::path::PathBuf> =
            std::fs::read_dir(&root).unwrap().flatten().map(|k| k.path().join("src")).collect();
        while let Some(d) = dirs.pop() {
            for f in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = f.path();
                if p.is_dir() {
                    dirs.push(p);
                } else {
                    files.push(p);
                }
            }
        }
        files.sort();
        for path in files {
            {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if !name.ends_with(".rs") || name == "tests.rs" {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (code, sev) in emitted(&name, &text) {
                    let c = explain(&code).unwrap_or_else(|| panic!("{name}: {code} is emitted and not in CODES"));
                    assert!(
                        c.severity.contains(&sev),
                        "{name}: {code} is emitted as {sev:?}; CODES says {}",
                        c.severity_words()
                    );
                    found.entry(code).or_default().insert(sev);
                }
            }
        }
        for c in CODES {
            let at: BTreeSet<Severity> = c.severity.iter().copied().collect();
            assert_eq!(
                found.get(c.code),
                Some(&at),
                "{}: CODES says {}, the sources emit it at {:?}",
                c.code,
                c.severity_words(),
                found.get(c.code)
            );
        }
        assert!(found.len() > 140, "the scan found {} codes", found.len());
    }

    #[test]
    fn the_scan_reads_a_sites_severity() {
        let text = "f.push(Fact::warning(\n    \"a.b\", m));\nlet x = error(\"c.d\", m);\nx.error(\"e.f\");\nwarning(\"no code\");";
        assert_eq!(
            emitted("x.rs", text),
            [("a.b".to_string(), Severity::Warning), ("c.d".to_string(), Severity::Error)]
        );
    }
}

//! What each fact code means (`pcbc explain <code>`). The statement that fixes the *input* is named; the fix is not.
//! Every code any crate emits is here: `every_emitted_code_is_explained` reads the sources and holds it. The registry
//! lives in the model, beside `Fact`, because every stage emits facts and every stage depends on the model.

pub const CODES: &[(&str, &str)] = &[
    ("cli.not_yet", "The command is not in the Rust tool yet; the fact names the migration step that brings it."),
    ("load.read", "The board file could not be read."),
    ("load.syntax", "The file is not valid Starlark; the fact names the line."),
    ("load.eval", "Evaluation stopped: a Starlark error, a part directory that does not load, or a load() that fails."),
    (
        "lang.type",
        "An argument has the wrong type or range for its field (`pcbc lang` lists every field's type and unit).",
    ),
    ("lang.arguments", "Too many positional arguments, or a keyword given twice."),
    ("lang.unknown_keyword", "The statement takes no such keyword."),
    (
        "lang.keyword_elsewhere",
        "The keyword is a property of another subject; the fact names where it lives (docs/physics-subjects.md).",
    ),
    ("lang.missing_argument", "A required argument is absent."),
    ("fab.stack", "A Fab() stack is not copper and dielectric alternating from F.Cu to B.Cu with inner layers In1.Cu, In2.Cu, …"),
    ("fab.row", "A Fab() impedance row: a diff row names its gap_mm, an se row has none."),
    ("fab.via", "The via a Fab() places (via_drill_mm, via_diameter_mm) is under the profile's own via limits."),
    ("board.missing", "No Board(): the fab profile is a requirement."),
    ("board.duplicate", "Board() is written twice."),
    ("board.no_source", "Board() environment numbers carry no source= (direction §0.1: every number states its source)."),
    ("plane.unknown_net", "Plane() names a net nobody declared."),
    ("plane.layer", "Plane() names a copper layer the fab profile does not have."),
    ("plane.layer_taken", "Two Plane()s pour one layer."),
    ("net.duplicate", "A net is declared twice."),
    ("net.undeclared", "A pin is bound to a name no Net()/Power()/Ground() declares."),
    ("net.unused", "A net is declared and no pin is bound to it."),
    (
        "net.volts_on_rail",
        "NetReq(volts=) on a Power(): a supply's voltage is its Rail(nominal=, tol_pct=), and peak= where it reaches higher (direction §0.7).",
    ),
    (
        "net.volts_not_derived",
        "Nets whose voltage compile does not derive, each with why: nothing drives it; a connector (driven from off the board); a capacitor or crystal to a net that moves (a bootstrap, a charge pump, an AC coupling: it sits at that net plus the stored charge); an inductor on a pin a part drives, or kind=\"switch\" (a switch node, past its DC levels); a device=\"other\" part; a driving pin whose part has no rail; a ground nothing ties it to. Each needs NetReq(volts=); no clearance to them is derived, and a clearance compile cannot derive stops the build (owner, 2026-10-31).",
    ),
    (
        "clearance.not_derived",
        "Clearances between voltage classes that compile does not derive for want of a board input or a ground tie: Board(altitude_m=) above 30 V on uncoated outer copper (IPC-2221C's B2 and B3 part there), or a Bridge() between grounds nothing ties (no voltage between their nets is defined). The fact names every pair, those requirements' clearance verdicts stop at compile, and the build stops (owner, 2026-10-31).",
    ),
    ("net.ground_volts", "NetReq(volts=) on a Ground(): a ground is the 0 V its domain is measured from."),
    ("part.duplicate_ref", "A reference is used twice."),
    ("part.symbol", "A part's symbol is missing or does not parse; the symbol is the pin map."),
    ("part.footprint", "A part's footprint is missing or does not parse."),
    (
        "part.pin_without_pad",
        "A symbol pin lands on a pad number the footprint does not have (direction §4d: the map is proven at load).",
    ),
    ("part.optional_pin", "optional_pins= names a pin the symbol does not have."),
    ("part.lcsc", "A placed SMT part names no LCSC number, so the fab profile's assembly service does not place it (optional per part, direction §0.7)."),
    ("part.no_3d", "A part's footprint names no 3D model, or names one that is not in the part directory."),
    ("part.rating_pin", "pin_volts_max= names a pin the part's symbol does not have."),
    ("part.rating_pins", "amps_max= or watts_max= on a part that does not have two pins (they are the current through, the power in, a two-pin part)."),
    ("part.no_source", "A part's ratings carry no ratings_source=, or its pin_roles= no pin_roles_source= (direction §0.7: a datasheet number with no source is a warning)."),
    (
        "part.registration",
        "A part's footprint is not registered against JLC's footprint for its LCSC number (direction §4d): an error when its orientation matters or JLC's land does not fit, a note when the part is its own turned self.",
    ),
    ("part.pin_roles", "An IC's or transistor's pins with no role in part.star (pin_roles=, from the datasheet's pin-function table) and a symbol type that states none (a fetched symbol types every pin unspecified): a net such a pin may drive is bounded by the part's supplies and has no number it surely reaches, so a rating only that bound exceeds is not judged."),
    ("part.pin_role", "pin_roles= names a pin the part's symbol does not have."),
    ("part.pin_spacing", "Two pads of one placed part on different nets are closer than IPC-2221C Table 6-1's component-lead column asks at the voltage between those nets (A6 coated; A7 uncoated up to 3050 m, A8 above). The fact names the pins, pads, nets, the gap and the spacing; the part's land or the voltage on its pins is the input."),
    ("part.pin_spacing_bound", "As part.pin_spacing, measured on pad copper pcbc draws as a superset (a chamfered corner, a trapezoid, a custom primitive it holds by its hull): the gap shown is a lower bound, so whether the pins are too close is not judged."),
    ("part.rating_volts", "The voltage a part sees in this circuit is above its volts_max= or pin_volts_max=."),
    ("part.rating_amps", "The current a Path puts through a two-pin part is above its amps_max=."),
    ("part.rating_watts", "The power a resistor dissipates is above its watts_max=: V² / R, V the voltage across it the circuit surely reaches (both nets fixed, or a resistive divider solved at every tolerance corner; R at its high tolerance). A larger bound alone (the largest difference the two nets' ranges allow, R at its low tolerance) never fails it: that is part.rating_not_checked."),
    ("part.rating_not_checked", "Declared ratings the circuit could not be judged against: no number the circuit surely reaches is over the rating, but its bound is, or a voltage is not known. Each item names the rating, both numbers and the missing input (NetReq(volts=), or tol_pct= on a divider's resistors)."),
    ("part.load", "A part() directory does not load (no part.star, or it does not evaluate); its instances have no library entry."),
    ("part.component_twice", "part.star declares more than one Component()."),
    ("part.value", "A generic passive's value is not a resistance or a capacitance pcbc reads (10k, 4k7, 100nF, 4u7)."),
    ("part.passive_mismatch", "One generic passive MPN in one package is declared with two LCSC numbers or manufacturers."),
    (
        "part.symmetric",
        "symmetric= turns a pin onto a pin that is not interchangeable with it (direction §4c G1, owner 2026-10-26).",
    ),
    ("pin.unknown", "A pin keyword is not a pin of the part's symbol."),
    (
        "pin.unbound",
        "Pins of a placed part are bound to no net (NC/DNC, no_connect and optional_pins may stay unbound).",
    ),
    ("instance.reference", "A placed part takes one positional argument, its reference."),
    ("instance.pin_value", "A pin is bound to something that is not a net or NC."),
    ("instance.pin_twice", "One pin is bound twice in one placement."),
    ("instance.pin_spelling", "A pin named by a bare number is bound as p<number>=, the one spelling for it."),
    ("instance.prefix", "A reference does not start with its part's prefix (then nothing, a digit or an underscore)."),
    ("spec.no_source", "A requirement's numbers carry no source= (direction §0.1: every number states its source)."),
    ("spec.unknown_net", "A requirement names a net nobody declared."),
    ("spec.unknown_pad", "A requirement names a REF.PIN that does not exist."),
    ("spec.ambiguous_pin", "A REF.X names one pin by name and another by pad number."),
    ("spec.empty", "A requirement states no number: nothing about its subject is judged."),
    ("spec.pad_net", "A Path station is not on the path's net."),
    ("spec.layer", "layers= names a layer the fab profile does not have."),
    ("spec.reference", "reference= names a net that is not poured on any layer."),
    ("spec.conflict", "Two statements give one property of one subject different values (one home per property)."),
    ("spec.repeated", "Two statements give one property of one subject the same value."),
    ("path.stations", "A Path needs two or more stations."),
    ("path.no_temp_rise", "A Path with amps= has no temp_rise_c=; the copper cannot be sized (audit-numbers #8)."),
    ("path.draw_station", "amps={station: A} names a station the Path does not have."),
    ("path.station_twice", "A Path names one station twice."),
    ("path.draw_first", "amps={station: A} names the Path's first station, where its current enters."),
    ("path.no_tolerance", "A Path with z_se_ohm= has no z_tol_pct=; the impedance has no band to be judged against."),
    ("path.vias_conflict", "vias= and vias_max= disagree (vias=False with a budget, or vias=True with none)."),
    ("path.mid_station_pads", "A station of several pads in the middle of a Path: nothing carries its current between them."),
    ("path.pair_station_pads", "A Path on a pair net names a station of several pads; a pair's Path names one pad per station."),
    ("path.pair_member_field", "A Path on a Pair member gives a field; the pair's numbers are the Pair's, and its Path names stations only."),
    ("path.bus_member_length", "A Path on a Bus member gives length_mm=; a Bus holds each member's length budget."),
    ("path.return_path", "A Path with amps= on a poured ground is a return path, which is not built."),
    ("path.pour_field", "A Path with amps= on a poured net gives a copper field; on a pour the copper is the pour."),
    ("path.sense_amps", "A sense Path gives amps=; a sense branch carries a measurement, not a load."),
    ("path.rise_no_amps", "A Path gives temp_rise_c= and no amps=; a rise sizes a current."),
    ("path.sense_backwards", "A sense Path is written backwards: its far station is on the load, a current entry, or another Path's station."),
    ("path.balance", "The Paths that leave a station carry more current than the Paths that enter it."),
    ("path.cycle", "A Path's link joins two stations other links already join: the declared links close a loop."),
    ("rail.partial", "A Rail() lacks ripple_mv= or step_a=/step_ns=: the budgets it would set are not checked."),
    ("rail.peak_low", "Rail(peak=) is not above nominal plus tolerance; peak= is a voltage the rail reaches above that."),
    ("pair.no_impedance", "A Pair has no z_diff_ohm=; its geometry cannot be sized (audit-numbers #2)."),
    ("pair.no_gap", "A Pair has no gap_mm= and the fab profile publishes no differential row at its impedance: width and gap are two unknowns of one impedance, so the gap is required."),
    ("impedance.no_form", "A Path's or Pair's layers= names a layer whose impedance pcbc has no closed form for (an inner coupled pair; an inner track with a plane on one side; an outer one with no plane beside it). Such a layer is allowed only with em_layers=, which requires the openEMS check at validation (owner, 2026-10-31)."),
    ("impedance.layers_narrowed", "A Path or Pair with an impedance and no layers= runs only on layers whose impedance pcbc derives; the fact names those left out and why."),
    ("impedance.no_layer", "No layer a Path's or Pair's impedance may run on has a closed form, and none is opted in with em_layers=."),
    ("impedance.em_outside_layers", "em_layers= names a layer that layers= does not allow."),
    ("impedance.em_without_impedance", "em_layers= on a Path that states no z_se_ohm=: there is no impedance to check."),
    ("pair.gap_from_row", "A Pair with no gap_mm= takes the fab profile's published differential row at its impedance: its width and gap (owner, 2026-10-31)."),
    ("pair.no_tolerance", "A Pair has no z_tol_pct=; its impedance has no band to be judged against."),
    ("pair.no_skew", "A Pair has no skew_ps=; skew is not checked (audit-numbers #3)."),
    ("pair.no_uncoupled", "A Pair has no uncoupled_mm=; uncoupled length is not checked (audit-numbers #4)."),
    ("pair.same_net", "Both members of a Pair are one net."),
    ("bus.members", "A Bus needs two or more nets."),
    ("bus.no_skew", "A Bus has no skew_ps=; skew is not checked (audit-numbers #5)."),
    ("loop.pads", "A Loop needs three or more pads."),
    ("loop.no_budget", "A Loop has no max_nh=; its inductance is not checked (audit-numbers #25, #27)."),
    ("thermal.no_rise", "A Thermal gives neither rise_c= nor tj_max_c=: the land's heat has no limit to be judged against."),
    ("thermal.two_limits", "A Thermal gives both rise_c= and tj_max_c=: one land, one limit."),
    ("thermal.no_ambient", "A Thermal's tj_max_c= is a rise only over Board(ambient_c=), which the board does not give."),
    ("thermal.tj_under_ambient", "A Thermal's tj_max_c= is not above Board(ambient_c=): no heat can leave the land."),
    ("thermal.pin_of_many_pads", "Thermal names a pin of several pads; it names one land."),
    ("keepaway.same_net", "KeepAway names one net twice."),
    ("isolation.overlap", "A net is on both sides of an Isolation."),
    ("isolation.no_environment", "Isolation needs Board(pollution_degree=, overvoltage_category=)."),
    ("rail.not_power", "Rail() names a net that is not a Power()."),
    (
        "rail.missing",
        "A Power() net has no Rail(nominal=, tol_pct=): every rail declares its voltage (direction §0.7).",
    ),
    ("analog.no_noise", "An analog net has no NetReq(noise_mv=); its pickup and keep-away budgets are not checked."),
    (
        "switch.no_input",
        "A switch node lacks NetReq(rise_ps=); its hot-loop and coupling budgets are not checked.",
    ),
    ("path.link_twice", "Two Paths name one link (two consecutive stations); a link carries one width."),
    ("path.sense_on_plane", "A sense path on a poured net: the pour joins its far pad, so it is not Kelvin."),
    ("path.sense_every_pad", "A sense path names every pad of its net; nothing is left to be the rail it leaves."),
    ("loop.station_many_pads", "A Loop station is a pin of several pads; a station is one pad."),
    ("loop.pad_twice", "A Loop passes one pad twice."),
    ("loop.step", "A Loop step is neither one net nor one part."),
    ("loop.shape", "A Loop crosses fewer than two parts or touches fewer than two nets."),
    ("loop.twice", "Two Loops close through the same pads."),
    ("thermal.twice", "Two Thermals name one land."),
    ("timing.twice", "A net is timed by two Pairs/Buses; its skew budget is one statement's."),
    ("timing.member_path", "A Pair or Bus member with more than two pads needs exactly one Path naming its stations (physics-subjects KD8)."),
    ("bridge.twice", "Two Bridges tie the same grounds."),
    ("part.pad_two_pins", "One pad number carries two pin names."),
    ("part.pin_name_units", "One pin name is drawn on several units with different pads; binding by name would join them."),
    ("part.pads_touch", "Pads of different numbers touch on the footprint; the land shorts them."),
    ("part.pad_no_size", "A footprint pad has no size."),
    ("bridge.same_net", "A Bridge names one net twice."),
    ("bridge.not_ground", "A Bridge side is not a Ground()."),
    ("bridge.off_board", "An off_board Bridge needs the two pads that leave the board and why=."),
    ("bridge.off_board_pad", "An off_board Bridge pad is not on its ground."),
    ("bridge.at", "A Bridge names one tying part."),
    ("bridge.no_part", "The Bridge's tying part is not on the board."),
    ("bridge.not_two_pin", "The tying part does not have two pins."),
    ("bridge.not_across", "The tying part is not one pad on each ground."),
    ("bridge.not_one_point", "Another two-pin part also joins the grounds."),
    ("bridge.ac", "The tie is a capacitor: AC only."),
    ("grounds.untied", "Two grounds with no tie and no Bridge()."),
    (
        "path.current_over_impedance",
        "A Path's current needs a wider track on a layer than its impedance allows there: the impedance width cannot carry it.",
    ),
    (
        "path.impedance_unbuildable",
        "A Path's single-ended impedance needs a track under the fab's narrowest on every layer it may run on.",
    ),
    ("pair.impedance_unbuildable", "A Pair's impedance at its gap needs members under the fab's narrowest track on every layer it may run on."),
    ("pair.gap_under_clearance", "A Pair's gap_mm= is under the clearance its two nets need on a layer it may run on (the fab's minimum, or IPC-2221C Table 6-1 at the voltage between them in the board's own column: B1 inner, B5 coated, B2/B3 by altitude)."),
    ("pair.gap_not_judged", "A Pair's gap_mm= is judged against the fab's minimum only: the clearance between its nets is not derived (a voltage not known, grounds not tied, or Board(altitude_m=) above 30 V); the fact names the missing input."),
];

pub fn explain(code: &str) -> Option<&'static str> {
    CODES.iter().find(|(c, _)| *c == code).map(|(_, m)| *m)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_emitted_code_is_explained() {
        // Every code literal a crate hands to a fact (Fact::error/warning/note, err(), a BindError, a code: field).
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let known: Vec<&str> = super::CODES.iter().map(|(c, _)| *c).collect();
        let mut files = Vec::new();
        for krate in std::fs::read_dir(&root).unwrap().flatten() {
            let src = krate.path().join("src");
            for f in std::fs::read_dir(&src).into_iter().flatten().flatten() {
                if f.path().extension().is_some_and(|e| e == "rs") && f.file_name() != "tests.rs" {
                    files.push(f.path());
                }
            }
        }
        let mut seen = 0;
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            for pat in [
                "Fact::error(\"",
                "Fact::warning(\"",
                "Fact::note(\"",
                "err(\"",
                "code: \"",
                "fail(\"",
                "fact(\"",
                "refuse(\"",
            ] {
                for (i, _) in text.match_indices(pat) {
                    let rest = &text[i + pat.len()..];
                    let code = &rest[..rest.find('"').unwrap()];
                    if !code.contains('.') || code.contains(' ') {
                        continue;
                    }
                    seen += 1;
                    assert!(known.contains(&code), "{}: {code} is emitted and not in CODES", f.display());
                }
            }
        }
        assert!(seen > 50, "the scan found {seen} codes");
    }
}

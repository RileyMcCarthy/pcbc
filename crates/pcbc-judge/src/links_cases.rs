// The link inference cases of `links_tests.rs`, included once per circuit source (its `star` and `sheet` modules).

/// Three links in a row, each a track from one station's centre to the next's: each track carries its own link and
/// nothing else, every contact at a station lies inside its pad (end caps of 0.5 mm tracks, 0.25 mm about the pad's
/// centre, in a 1 mm pad).
#[test]
fn daisy_chain_is_three_links() {
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A", "C4.A")"#,
        &[row((1.0, 1.0)), seg("s1", (5.0, 10.0), (15.0, 10.0), 0.5, "F.Cu"), seg("s2", (15.0, 10.0), (25.0, 10.0), 0.5, "F.Cu"), seg("s3", (25.0, 10.0), (35.0, 10.0), 0.5, "F.Cu")].join("\n"),
    );
    let want: BTreeMap<String, BTreeSet<String>> =
        [("s1 leg 1", L12), ("s2 leg 1", L23), ("s3 leg 1", "C3.A->C4.A")].into_iter().map(|(n, k)| (n.to_string(), keys(&[k]))).collect();
    assert_eq!(carried(&j), want);
    let f = j.facts();
    assert!(of(&f, "judge.junction").is_empty() && of(&f, "judge.order").is_empty() && open(&f).is_empty(), "{f:#?}");
}

/// A station capacitor on a stub: the main track runs C1.1 → (5, 13) → (25, 13) → C3.1 and a stub drops from (15, 13)
/// to C2.1. Both links run through the stub (C1 to C2 down it, C2 to C3 back up it): it carries both, and the two
/// halves of the main track one each. Their contact at (15, 13) is 2.5 mm from every pad: no depth to state.
#[test]
fn stub_cap_is_shared() {
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A")"#,
        &[row((1.0, 1.0)), poly("a", &[(5.0, 10.0), (5.0, 13.0), (15.0, 13.0)], 0.5), poly("b", &[(15.0, 13.0), (25.0, 13.0), (25.0, 10.0)], 0.5), seg("stub", (15.0, 13.0), (15.0, 10.0), 0.5, "F.Cu")].join("\n"),
    );
    let c = carried(&j);
    assert_eq!(c["stub leg 1"], keys(&[L12, L23]));
    assert_eq!((&c["a1 leg 1"], &c["a1 leg 2"], &c["b1 leg 1"], &c["b1 leg 2"]), (&keys(&[L12]), &keys(&[L12]), &keys(&[L23]), &keys(&[L23])));
    let f = j.facts();
    let shared = of(&f, "judge.junction");
    assert_eq!(shared.len(), 1, "{f:#?}");
    assert_eq!(shared[0].items, ["stub leg 1", L12, L23]);
    assert!(!shared[0].numbers.contains_key("depth") && shared[0].message.contains("away from every station pad"), "{}", shared[0].message);
}

/// A 1.5 mm track from C1.1 to C3.1 turning at (15, 10.25), 0.25 mm off C2.1's centre in its 1 mm pad: the two legs'
/// contact is the 0.75 mm disc about the turn, which reaches 10.25 + 0.75 − 10.5 = 0.5 mm past the pad's edge (the
/// kicad-r2 VIN strip). The current can pass C2.1 by: both legs carry both links, and the fact states 0.5 mm.
#[test]
fn offset_track_beside_pad_is_shared_with_depth() {
    let (j, _) = judged(r#"Path("N", "C1.A", "C2.A", "C3.A")"#, &[row((1.0, 1.0)), poly("x", &[(5.0, 10.0), (15.0, 10.25), (25.0, 10.0)], 1.5)].join("\n"));
    let c = carried(&j);
    assert_eq!((&c["x1 leg 1"], &c["x1 leg 2"]), (&keys(&[L12, L23]), &keys(&[L12, L23])));
    let f = j.facts();
    let shared = of(&f, "judge.junction");
    assert_eq!(shared.len(), 1, "{f:#?}");
    assert_eq!(shared[0].items, ["x1 leg 1", "x1 leg 2", L12, L23, "C2.1"]);
    let d = shared[0].numbers["depth"].value;
    assert!((d - 0.5).abs() < 0.001, "{d}");
}

/// The same track centred on C2.1 and as wide as it (1 mm): the contact is the 0.5 mm disc about the pad's centre,
/// inside the pad to its edges (depth 0). The two legs are joined through the pad, each carrying its own link.
#[test]
fn track_as_wide_as_pad_is_through_it() {
    let (j, _) = judged(r#"Path("N", "C1.A", "C2.A", "C3.A")"#, &[row((1.0, 1.0)), seg("y1", (5.0, 10.0), (15.0, 10.0), 1.0, "F.Cu"), seg("y2", (15.0, 10.0), (25.0, 10.0), 1.0, "F.Cu")].join("\n"));
    let c = carried(&j);
    assert_eq!((&c["y1 leg 1"], &c["y2 leg 1"]), (&keys(&[L12]), &keys(&[L23])));
    let g = crate::links::Graph::of(&j, "N");
    let t = g.touches.iter().find(|t| [j.scene.name(t.a), j.scene.name(t.b)] == ["y1 leg 1", "y2 leg 1"]).expect("they touch");
    assert_eq!(t.joint, Some(crate::links::Joint::Pad("C2.1".into())));
    assert!(of(&j.facts(), "judge.junction").is_empty());
}

/// Two 0.3 mm tracks ending 0.2 mm apart inside C2.1, at (14.9, 10) and (15.1, 10): their end caps overlap only
/// between x = 14.95 and 15.05, inside the pad. They are joined through it, each its own link.
#[test]
fn cap_overlap_inside_pad_is_through_it() {
    let (j, _) = judged(r#"Path("N", "C1.A", "C2.A", "C3.A")"#, &[row((1.0, 1.0)), seg("z1", (5.0, 10.0), (14.9, 10.0), 0.3, "F.Cu"), seg("z2", (15.1, 10.0), (25.0, 10.0), 0.3, "F.Cu")].join("\n"));
    let c = carried(&j);
    assert_eq!((&c["z1 leg 1"], &c["z2 leg 1"]), (&keys(&[L12]), &keys(&[L23])));
    assert!(of(&j.facts(), "judge.junction").is_empty());
}

/// buck limits-r1's VIN: C2.1 is 1 × 1.45 mm; the first link's 1 mm track comes down (14.4, 9) → (15, 9.6) → (15, 10),
/// its last leg wholly inside the pad, and the second leaves the centre straight on, (15, 10) → (15, 12) → (25, 12) →
/// C3.1. The legs' contacts are the 0.5 mm disc about the centre and the lens of two such discs 0.4 mm apart (half
/// width √(0.25 − 0.04) = 0.458 mm): inside the pad. No junction, though the inside leg has both its ends in the pad
/// and so no direction it leaves by.
#[test]
fn leg_wholly_inside_a_pad_is_through_it() {
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A", amps = 1, temp_rise_c = 10, source = "t")"#,
        &[row((1.0, 1.45)), poly("w", &[(5.0, 10.0), (5.0, 9.0), (14.4, 9.0), (15.0, 9.6), (15.0, 10.0)], 1.0), poly("v", &[(15.0, 10.0), (15.0, 12.0), (25.0, 12.0), (25.0, 10.0)], 1.0)].join("\n"),
    );
    let c = carried(&j);
    assert!((1..=4).all(|k| c[&format!("w1 leg {k}")] == keys(&[L12])), "{c:#?}");
    assert!((1..=3).all(|k| c[&format!("v1 leg {k}")] == keys(&[L23])), "{c:#?}");
    let f = j.facts();
    assert!(of(&f, "judge.junction").is_empty(), "{f:#?}");
}

/// A Kelvin sense path tapped from the middle of the power link: power C1.1 → C2.1 along y = 10, sense from (10, 10)
/// round to C3.1. The tap splits the power track at (10, 10), where the three pieces branch; the sense copper reaches
/// C2.1 only along the power track's second half, which therefore carries both links: the sense path measures its
/// drop. One finding, naming both; the first half carries the power link alone.
#[test]
fn sense_tap_from_trunk_is_kelvin_broken() {
    let (j, _) = judged(
        "Path(\"N\", \"C1.A\", \"C2.A\", amps = 1, temp_rise_c = 10, source = \"t\")\nPath(\"N\", \"C2.A\", \"C3.A\", sense = True)",
        &[row((1.0, 1.0)), seg("p", (5.0, 10.0), (15.0, 10.0), 0.5, "F.Cu"), poly("s", &[(10.0, 10.0), (10.0, 13.0), (25.0, 13.0), (25.0, 10.0)], 0.2)].join("\n"),
    );
    let c = carried(&j);
    assert_eq!((&c["p~0 leg 1"], &c["p~1 leg 1"]), (&keys(&[L12]), &keys(&[L12, L23])));
    assert!((1..=3).all(|k| c[&format!("s1 leg {k}")] == keys(&[L23])), "{c:#?}");
    let f = j.facts();
    let shared = of(&f, "judge.junction");
    assert_eq!(shared.len(), 1, "{f:#?}");
    assert_eq!(shared[0].items, ["p~1 leg 1", L12, L23]);
}

/// The copper runs C1.1 → C3.1 → C2.1: the first link's stations join only through C3.1, a station of its Path, so
/// its copper passes the stations out of order (`judge.order`), not open; the second link is the C3.1 → C2.1 track.
#[test]
fn swapped_stations_is_order_not_open() {
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A")"#,
        &[row((1.0, 1.0)), poly("t", &[(5.0, 10.0), (5.0, 13.0), (25.0, 13.0), (25.0, 10.0)], 0.5), seg("u", (25.0, 10.0), (15.0, 10.0), 0.5, "F.Cu")].join("\n"),
    );
    let c = carried(&j);
    assert!((1..=3).all(|k| c[&format!("t1 leg {k}")].is_empty()), "{c:#?}");
    assert_eq!(c["u leg 1"], keys(&[L23]));
    let f = j.facts();
    let order = of(&f, "judge.order");
    assert_eq!(order.len(), 1, "{f:#?}");
    assert_eq!(order[0].items, [L12, "C3.1"]);
    assert!(open(&f).is_empty(), "{f:#?}");
}

/// A flow-through station: J1.V is one pin on pads 1 (18, 10) and 3 (22, 10), the middle station of C1.A → J1.V →
/// C2.A. The track C1.1 → J1.1 carries the first link, J1.3 → C2.1 the second, and the 0.5 mm track from pad 1's
/// centre to pad 3's runs between the two pads of the one station: it is the station's own, in neither link, and no
/// junction (§25.6 B).
#[test]
fn copper_between_a_stations_pads_is_the_stations() {
    let path = r#"Path("N", "C1.A", "J1.V", "C2.A")"#;
    let body = |through: &str| {
        [cap("C1", (5.0, 10.0), (1.0, 1.0)), cap("C2", (35.0, 10.0), (1.0, 1.0)), connector((20.0, 10.0)), seg("a", (5.0, 10.0), (18.0, 10.0), 0.5, "F.Cu"), through.to_string()].join("\n")
    };
    let (j, _) = judged(path, &body(&[seg("ft", (18.0, 10.0), (22.0, 10.0), 0.5, "F.Cu"), seg("b", (22.0, 10.0), (35.0, 10.0), 0.5, "F.Cu")].join("\n")));
    let c = carried(&j);
    assert_eq!(c["a leg 1"], keys(&["C1.A->J1.V"]));
    assert_eq!(c["b leg 1"], keys(&["J1.V->C2.A"]));
    assert_eq!(c["ft leg 1"], keys(&[]));
    let f = j.facts();
    assert!(of(&f, "judge.junction").is_empty() && open(&f).is_empty(), "{f:#?}");
}

const TEE: &str = r#"Path("N", "J1.V", "C1.A", amps = 0.5, temp_rise_c = 10, source = "t")"#;
const LEAD1: &str = "J1.1->tee(J1.V)";
const LEAD3: &str = "J1.3->tee(J1.V)";
const TRUNK: &str = "J1.V->C1.A";

/// J1's two V pads at (18, 25) and (22, 25) each lead to (20, 22), and the trunk runs on to C1.1. The candidates nearest
/// the pads' centroid (20, 25) are the pad centres (2 mm), where no two pieces of copper touch, then (20, 22) (3 mm),
/// where the leads and the trunk meet within (c + w) / (2 sin 22.5°) − c of it: each lead is its own track, the trunk
/// its own, nothing shared, nothing left over.
#[test]
fn tee_leads_meet_in_disc() {
    let (j, _) = judged(
        TEE,
        &[
            cap("C1", (5.0, 10.0), (1.0, 1.0)),
            connector((20.0, 25.0)),
            poly("a", &[(18.0, 25.0), (18.0, 22.0), (20.0, 22.0)], 0.5),
            poly("b", &[(22.0, 25.0), (22.0, 22.0), (20.0, 22.0)], 0.5),
            poly("t", &[(20.0, 22.0), (20.0, 15.0), (5.0, 15.0), (5.0, 10.0)], 0.5),
        ]
        .join("\n"),
    );
    let t = &j.numbers.tees[0];
    let point = j.nets["N"].tees[&0].clone().expect("a tee point");
    assert_eq!((point.at, point.radius, point.tried), ((20_000_000, 22_000_000), t.radius_for(500_000), 3));
    let c = carried(&j);
    assert!((1..=2).all(|k| c[&format!("a1 leg {k}")] == keys(&[LEAD1]) && c[&format!("b1 leg {k}")] == keys(&[LEAD3])), "{c:#?}");
    assert!((1..=3).all(|k| c[&format!("t1 leg {k}")] == keys(&[TRUNK])), "{c:#?}");
    let f = j.facts();
    assert!(of(&f, "judge.tee").is_empty() && of(&f, "judge.junction").is_empty(), "{f:#?}");
}

/// As above, but the second lead comes round by a via at (20.6, 20.5) whose 0.4 mm land reaches x = 20.2, over the
/// trunk's edge at 20.25, 1.5 mm from the meeting point and so outside every candidate's disc: the lead and the trunk
/// touch twice, so no point splits them apart (pcbc-r2's via 96d5fe38). `judge.tee`, never a guess.
#[test]
fn lead_via_touching_trunk_outside_disc_is_no_tee() {
    let (j, _) = judged(
        TEE,
        &[
            cap("C1", (5.0, 10.0), (1.0, 1.0)),
            connector((20.0, 25.0)),
            poly("a", &[(18.0, 25.0), (18.0, 22.0), (20.0, 22.0)], 0.5),
            poly("b", &[(22.0, 25.0), (22.0, 20.5), (20.6, 20.5)], 0.5),
            via("v", (20.6, 20.5)),
            poly("c", &[(20.6, 20.5), (20.6, 21.4), (20.0, 22.0)], 0.5),
            poly("t", &[(20.0, 22.0), (20.0, 15.0), (5.0, 15.0), (5.0, 10.0)], 0.5),
        ]
        .join("\n"),
    );
    assert_eq!(j.nets["N"].tees[&0], None);
    let f = j.facts();
    let tee = of(&f, "judge.tee");
    assert_eq!(tee.len(), 1, "{f:#?}");
    assert!(tee[0].items.contains(&"t1 leg 1".to_string()), "{:?}", tee[0].items);
}

/// One link routed on both layers at once: F.Cu straight from C1.1 to C2.1, and B.Cu between two vias on it. The vias
/// split the F.Cu track, so each piece lies on a simple path between the stations: everything carries the one link.
#[test]
fn parallel_layers_are_one_link() {
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A")"#,
        &[
            row((1.0, 1.0)),
            seg("f", (5.0, 10.0), (15.0, 10.0), 0.5, "F.Cu"),
            via("v1", (7.0, 10.0)),
            via("v2", (13.0, 10.0)),
            seg("k", (7.0, 10.0), (13.0, 10.0), 0.5, "B.Cu"),
        ]
        .join("\n"),
    );
    let c = carried(&j);
    let names = ["f~0 leg 1", "f~1 leg 1", "f~2 leg 1", "k leg 1", "v1", "v2"];
    assert_eq!(c.keys().cloned().collect::<Vec<_>>(), names);
    assert!(c.values().all(|k| *k == keys(&[L12])), "{c:#?}");
    assert!(of(&j.facts(), "judge.junction").is_empty());
}

/// A `pcbc:link:` group naming the wrong copper for C1 → C2 is reported, member by member, and the inference stands;
/// a `pcbc:` group of another form is noted as compared with nothing.
#[test]
fn hint_disagreement_is_reported_never_used() {
    let groups = "(group \"pcbc:link:N:C1.A>C2.A\" (uuid \"g1\") (members \"s2\"))\n(group \"pcbc:route:C1~C2\" (uuid \"g2\") (members \"s1\"))";
    let (j, r) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A")"#,
        &[row((1.0, 1.0)), seg("s1", (5.0, 10.0), (15.0, 10.0), 0.5, "F.Cu"), seg("s2", (15.0, 10.0), (25.0, 10.0), 0.5, "F.Cu"), groups.to_string()].join("\n"),
    );
    assert_eq!(carried(&j)["s1 leg 1"], keys(&[L12]));
    let h = crate::links::hints(&j, &r.groups, &r.legs, "t.kicad_pcb");
    let got: Vec<(&str, pcbc_model::Severity, &[String])> = h.iter().map(|f| (f.code.as_str(), f.severity, f.items.as_slice())).collect();
    assert_eq!(
        got,
        [
            ("link.hint_differs", pcbc_model::Severity::Warning, &["s2 leg 1".to_string(), "s1 leg 1".to_string()][..]),
            ("link.hint_form", pcbc_model::Severity::Note, &[][..]),
        ]
    );
}

/// The stub of `stub_cap_is_shared` taken through the other layer: the main track's halves end on via va at (15, 13),
/// the stub runs on B.Cu to via vb at (15, 11) and on F.Cu into C2.1. The halves meet at va's centre, so they join
/// through its barrel and not to each other: a simple path from C1.1 runs a1 → va → stub, never on into b1. The stub,
/// its vias and its B.Cu leg carry both links, and that is the one finding: the halves branching at va are not another.
/// `swap` lists vb before va in the file.
fn stub_through_vias(swap: bool) -> String {
    let mut vias = [via("va", (15.0, 13.0)), via("vb", (15.0, 11.0))];
    if swap {
        vias.reverse();
    }
    [
        row((1.0, 1.0)),
        poly("a", &[(5.0, 10.0), (5.0, 13.0), (15.0, 13.0)], 0.5),
        poly("b", &[(15.0, 13.0), (25.0, 13.0), (25.0, 10.0)], 0.5),
        seg("sb", (15.0, 13.0), (15.0, 11.0), 0.5, "B.Cu"),
        seg("sf", (15.0, 11.0), (15.0, 10.0), 0.5, "F.Cu"),
    ]
    .into_iter()
    .chain(vias)
    .collect::<Vec<_>>()
    .join("\n")
}

/// The shared stub through two vias: the same links and the same one finding, by the same names in the same order,
/// whichever via the file lists first.
#[test]
fn shared_stub_through_vias_is_one_finding_in_any_order() {
    let mut seen = Vec::new();
    for swap in [false, true] {
        let (j, _) = judged(r#"Path("N", "C1.A", "C2.A", "C3.A")"#, &stub_through_vias(swap));
        let c = carried(&j);
        assert!(["a1 leg 1", "a1 leg 2"].iter().all(|k| c[*k] == keys(&[L12])), "{c:#?}");
        assert!(["b1 leg 1", "b1 leg 2"].iter().all(|k| c[*k] == keys(&[L23])), "{c:#?}");
        assert!(["sb leg 1", "sf leg 1", "va", "vb"].iter().all(|k| c[*k] == keys(&[L12, L23])), "{c:#?}");
        let f = j.facts();
        let junction: Vec<(String, Vec<String>)> = of(&f, "judge.junction").iter().map(|x| (x.message.clone(), x.items.clone())).collect();
        assert_eq!(junction.len(), 1, "{junction:#?}");
        assert_eq!(junction[0].1, ["sb leg 1", "sf leg 1", "va", "vb", L12, L23]);
        seen.push(junction);
    }
    assert_eq!(seen[0], seen[1]);
}

/// C2.1 overlaps C1.1 (1 mm pads 0.9 mm apart): the first link's stations touch directly, with no copper between
/// them. It is joined, carried by nothing, and passes no station out of order.
#[test]
fn overlapping_station_pads_are_joined() {
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A")"#,
        &[cap("C1", (5.0, 10.0), (1.0, 1.0)), cap("C2", (5.9, 10.0), (1.0, 1.0)), cap("C3", (25.0, 10.0), (1.0, 1.0)), seg("t", (5.9, 10.0), (25.0, 10.0), 0.5, "F.Cu")].join("\n"),
    );
    assert_eq!(carried(&j)["t leg 1"], keys(&[L23]));
    let f = j.facts();
    assert!(of(&f, "judge.order").is_empty() && open(&f).is_empty(), "{f:#?}");
    let l = j.numbers.links.iter().position(|l| l.key.to_string() == L12).unwrap();
    assert!(j.nets["N"].links[&l].joined);
}

/// J1's V pads each run their own track to C1.1, the two meeting only inside C1.1, the far station: no leg end of
/// either is a point where both leads and the trunk join, so there is no tee point, and the fact says just that.
#[test]
fn leads_that_meet_only_at_the_far_station_have_no_tee_point() {
    let (j, _) = judged(
        TEE,
        &[
            cap("C1", (5.0, 10.0), (1.0, 1.0)),
            connector((20.0, 25.0)),
            poly("a", &[(18.0, 25.0), (18.0, 15.0), (5.0, 15.0), (5.0, 10.0)], 0.5),
            poly("b", &[(22.0, 25.0), (22.0, 12.0), (8.0, 12.0), (8.0, 10.0), (5.0, 10.0)], 0.5),
        ]
        .join("\n"),
    );
    assert_eq!(j.nets["N"].tees[&0], None);
    let f = j.facts();
    let tee = of(&f, "judge.tee");
    assert_eq!(tee.len(), 1, "{f:#?}");
    assert_eq!(tee[0].message, "no tee point of J1.V: at no leg end, arc end or via centre of its copper do its leads and its trunk each join");
}

/// C1.1 is a 1 mm circle at (10, 10). Y, a 0.5 mm track whose centre line runs 0.253 mm from the circle's centre
/// across the direction (0.6, 0.8), reaches 0.503 mm out that way; X, a 0.2 mm track from C2.1 coming in along it, ends
/// with its cap's tip 0.502 mm out. So X overlaps Y by 1 µm, within `TAU` of the circle, while X stops 2 µm short of
/// C1.1: X does not touch the pad, so the two are not joined through it but to each other, and the link runs
/// C1.1 → Y → X → C2.1.
#[test]
fn a_piece_short_of_the_pad_is_not_joined_through_it() {
    let c1 = "(footprint \"C\" (layer \"F.Cu\") (uuid \"fp-C1\") (at 10 10) (property \"Reference\" \"C1\")
  (pad \"1\" smd circle (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"N\") (uuid \"C1-1\"))
  (pad \"2\" smd rect (at 0 -2) (size 1 1) (layers \"F.Cu\") (net \"GND\") (uuid \"C1-2\")))";
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A")"#,
        &[c1.to_string(), cap("C2", (13.3612, 14.4816), (1.0, 1.0)), seg("y", (9.7518, 10.5024), (10.5518, 9.9024), 0.5, "F.Cu"), seg("x", (10.3612, 10.4816), (13.3612, 14.4816), 0.2, "F.Cu")].join("\n"),
    );
    let g = crate::links::Graph::of(&j, "N");
    let t = touch(&j, &g, ["x leg 1", "y leg 1"]);
    let (pad, depth) = t.at_pad.clone().expect("the contact is near C1.1");
    assert!(pad == "C1.1" && depth <= crate::links::TAU as f64, "{pad} {depth}");
    assert_eq!(t.joint, None);
    let c = carried(&j);
    assert_eq!((&c["x leg 1"], &c["y leg 1"]), (&keys(&[L12]), &keys(&[L12])));
    let l = j.numbers.links.iter().position(|l| l.key.to_string() == L12).unwrap();
    assert!(j.nets["N"].links[&l].joined);
}

/// The second link leaves C2.1 as an arc of radius 1 about (15, 11), from (15, 10) by (14, 11) to (15, 12), over the
/// first link's 0.5 mm track along y = 10. The two overlap where the arc's 0.5 mm band crosses the track's: out to
/// x = 15 − √(1.25² − 0.75²) = 14 on y = 10.25, 0.5 mm past the pad's edge at 14.5, though their first contacts lie
/// inside the pad. A touch is through a pad only when every contact is: both carry both links, 0.5 mm deep.
#[test]
fn arc_alongside_a_track_past_the_pad_is_shared() {
    let arc = "(arc (start 15 10) (mid 14 11) (end 15 12) (width 0.5) (layer \"F.Cu\") (net \"N\") (uuid \"r\"))";
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A")"#,
        &[row((1.0, 1.0)), seg("x", (5.0, 10.0), (15.0, 10.0), 0.5, "F.Cu"), arc.to_string(), poly("v", &[(15.0, 12.0), (25.0, 12.0), (25.0, 10.0)], 0.5)].join("\n"),
    );
    let c = carried(&j);
    assert_eq!((&c["x leg 1"], &c["r"]), (&keys(&[L12, L23]), &keys(&[L12, L23])), "{c:#?}");
    let f = j.facts();
    let shared = of(&f, "judge.junction");
    assert_eq!(shared.len(), 1, "{f:#?}");
    assert_eq!(shared[0].items, ["r", "x leg 1", L12, L23, "C2.1"]);
    let d = shared[0].numbers["depth"].value;
    assert!((d - 0.5).abs() < 0.001, "{d}");
}

/// buck kicad-r1's VIN at C_IN2.1: a 1 mm track into the centre of a 1.45 × 1 mm pad whose corners are rounded 0.25 mm,
/// and a 1 mm track leaving it at a right angle. Their contact's corner (14.5, 10.5) lies outside the rounded corner
/// about (14.525, 10.25) by √(0.025² + 0.25²) − 0.25 = 0.00124689 mm: inside the pad to within `TAU`, so the two are
/// joined through it, each its own link. At a contact resolution of zero they would share copper.
#[test]
fn contact_at_a_rounded_corner_is_inside_the_pad() {
    let c2 = "(footprint \"C\" (layer \"F.Cu\") (uuid \"fp-C2\") (at 15 10) (property \"Reference\" \"C2\")
  (pad \"1\" smd roundrect (at 0 0) (size 1.45 1) (roundrect_rratio 0.25) (layers \"F.Cu\") (net \"N\") (uuid \"C2-1\"))
  (pad \"2\" smd rect (at 0 -2) (size 1 1) (layers \"F.Cu\") (net \"GND\") (uuid \"C2-2\")))";
    let (j, _) = judged(
        r#"Path("N", "C1.A", "C2.A", "C3.A")"#,
        &[cap("C1", (5.0, 10.0), (1.0, 1.0)), c2.to_string(), cap("C3", (25.0, 10.0), (1.0, 1.0)), seg("y", (5.0, 10.0), (15.0, 10.0), 1.0, "F.Cu"), poly("w", &[(15.0, 10.0), (15.0, 12.0), (25.0, 12.0), (25.0, 10.0)], 1.0)].join("\n"),
    );
    let g = crate::links::Graph::of(&j, "N");
    let t = touch(&j, &g, ["w1 leg 1", "y leg 1"]);
    let (pad, depth) = t.at_pad.clone().expect("at C2.1");
    let want = (25_000f64.hypot(250_000.0) - 250_000.0, "C2.1");
    assert!(pad == want.1 && (depth - want.0).abs() < 0.5, "{pad} {depth} against {}", want.0);
    assert_eq!(t.joint, Some(crate::links::Joint::Pad("C2.1".into())));
    let c = carried(&j);
    assert_eq!(c["y leg 1"], keys(&[L12]));
    assert!((1..=3).all(|k| c[&format!("w1 leg {k}")] == keys(&[L23])), "{c:#?}");
    assert!(of(&j.facts(), "judge.junction").is_empty());
}

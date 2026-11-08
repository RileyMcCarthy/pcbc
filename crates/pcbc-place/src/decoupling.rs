//! Which parts decouple which loads, from the circuit alone (docs/rust-architecture.md §21.1 #5, §23 #31): read once,
//! before the pass, by the schedule (each decap drafted straight after a load of its rail) and by the physics
//! objective (each decap's loop to the load it serves).
//!
//! **A decap** is a two-pad capacitor between a rail a `Rail()` states and a ground net. **A load** is a pin on such a
//! rail whose role (`part.star`'s `pin_roles=`, else its symbol's electrical type) is `power_in`. A regulator's output
//! (`power_out`) is a source, never a load. An IC's or a transistor's pin on a rail whose role neither states is a
//! missing input (`place.load_role`), never taken as a load.

use crate::loops::{height_over, Plane, PlaneCover};
use crate::scene::Scene;
use pcbc_model::compiled::Compiled;
use pcbc_model::{Design, Device, Fact, NetKind, PinRole, ReqBody, Subject};
use std::collections::BTreeMap;

/// A pad: (foot, pad).
pub type PadId = (usize, usize);

/// A decoupling capacitor: its pads on a rail and on a ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Decap {
    pub rail: String,
    pub ground: String,
    pub rail_pad: usize,
    pub ground_pad: usize,
    /// The rail's derived budget (nH) and its requirement.
    pub budget: Option<(f64, String)>,
    /// The ground net's plane under F.Cu (its height under the track centre and its copper), when one is declared.
    pub plane: Option<Plane>,
}

/// The board's decaps and loads, and what the circuit leaves unstated.
#[derive(Clone, Debug, Default)]
pub struct Decoupling {
    /// Foot → its decap reading.
    pub decaps: BTreeMap<usize, Decap>,
    /// Rail net → its loads (foot, pad): pins on the rail whose role is `power_in`.
    pub loads: BTreeMap<String, Vec<PadId>>,
    /// `place.load_role`: a rail pin of an IC or transistor whose role is not stated.
    pub facts: Vec<Fact>,
}

/// The plane `net` is declared on, as the loop model reads it (its height over F.Cu and its copper inside the outline
/// and outside every keepout that bars a pour on its layer), when one is declared and the stack places it.
pub fn plane_of(design: &Design, scene: &Scene, net: &str) -> Option<Plane> {
    let fab = &design.board.as_ref()?.fab;
    design.planes.iter().filter(|p| p.net == net).find_map(|p| {
        Some(Plane {
            net: net.to_string(),
            layer: p.layer.clone(),
            z: height_over(fab, &p.layer)?,
            cover: PlaneCover::of(&p.layer, scene.outline, &scene.keepouts),
        })
    })
}

impl Decoupling {
    /// Read from the circuit: every part's pads, nets and pin roles, the rails the spec states, and each rail's
    /// derived loop budget from the compiled record.
    pub fn of(design: &Design, compiled: Option<&Compiled>, scene: &Scene) -> Decoupling {
        let kind = |n: &str| design.nets.iter().find(|x| x.name == n).map(|x| x.kind);
        let budget = |net: &str| -> Option<(f64, String)> {
            let r = compiled?.rails.iter().find(|r| r.net == net)?;
            Some((r.loop_max_nh.derived()?.value, r.req.clone()))
        };
        let rails: Vec<&str> = design
            .spec
            .iter()
            .filter_map(|r| match (&r.body, &r.subject) {
                (ReqBody::Rail { .. }, Subject::Rail { net }) => Some(net.as_str()),
                _ => None,
            })
            .collect();
        let mut out = Decoupling::default();
        for (i, f) in scene.feet.iter().enumerate() {
            let numbered: Vec<usize> = (0..f.pads.len()).filter(|k| !f.pads[*k].number.is_empty()).collect();
            if f.device == Some(Device::Capacitor) && numbered.len() == 2 {
                let (a, b) = (numbered[0], numbered[1]);
                let net = |k: usize| f.pads[k].net.clone();
                for (r, g) in [(a, b), (b, a)] {
                    let (Some(rn), Some(gn)) = (net(r), net(g)) else { continue };
                    if kind(&rn) == Some(NetKind::Power) && kind(&gn) == Some(NetKind::Ground) && rails.contains(&rn.as_str()) {
                        out.decaps.insert(
                            i,
                            Decap {
                                budget: budget(&rn),
                                plane: plane_of(design, scene, &gn),
                                rail: rn,
                                ground: gn,
                                rail_pad: r,
                                ground_pad: g,
                            },
                        );
                        break;
                    }
                }
                continue;
            }
            let part = design.library.iter().find(|p| p.key == f.part);
            let mut unstated: Vec<(String, String)> = Vec::new();
            let mut undirected: Vec<String> = Vec::new();
            for (k, pad) in f.pads.iter().enumerate() {
                let Some(n) = &pad.net else { continue };
                if !rails.contains(&n.as_str()) {
                    continue;
                }
                let pin = part.and_then(|p| pad.pin.as_deref().and_then(|pin| p.pin(pin)));
                match pin.and_then(|p| p.effective_role()) {
                    Some(PinRole::PowerIn) => out.loads.entry(n.clone()).or_default().push((i, k)),
                    None if matches!(f.device, Some(Device::Ic | Device::Transistor)) => {
                        let name = pad.pin.clone().unwrap_or_else(|| pad.number.clone());
                        if !unstated.iter().any(|(p, _)| *p == name) {
                            if pin.is_some_and(|p| p.power_undirected && p.etype == "power_in") {
                                undirected.push(name.clone());
                            }
                            unstated.push((name, n.clone()));
                        }
                    }
                    _ => {}
                }
            }
            if !unstated.is_empty() {
                out.facts.push(load_role(&f.reference, &unstated, &undirected));
            }
        }
        out
    }
}

/// `place.load_role` for one part's rail pins with no stated role.
fn load_role(reference: &str, unstated: &[(String, String)], undirected: &[String]) -> Fact {
    let why = if undirected.is_empty() {
        "part.star's pin_roles=, and the symbol's electrical type states none".to_string()
    } else {
        format!(
            "part.star has no pin_roles=; its symbol is easyeda2kicad's, which types {} power_in for EasyEDA's one power type: a power pin, not which way its current flows",
            undirected.join(", ")
        )
    };
    let mut rails: Vec<&str> = unstated.iter().map(|(_, n)| n.as_str()).collect();
    rails.sort_unstable();
    rails.dedup();
    Fact::warning(
        "place.load_role",
        format!(
            "{reference}: pin(s) {} on rail(s) {} state no role ({why}): whether each is a load is not stated, so no decap's loop is measured to it",
            unstated.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", "),
            rails.join(", ")
        ),
    )
    .items(std::iter::once(reference.to_string()).chain(unstated.iter().map(|(p, _)| p.clone())))
}

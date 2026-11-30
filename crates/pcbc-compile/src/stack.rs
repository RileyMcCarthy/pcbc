//! The fab profile's stack as geometry: which copper is outer, how thick each copper is, the dielectric between two
//! layers, and the reference plane of a track (the Python tree's `Stackup` views).

use pcbc_model::{FabProfile, Plane, StackItem};

pub(crate) struct Stack<'a> {
    pub fab: &'a FabProfile,
    /// (net, layer) of every declared plane.
    pub planes: Vec<(&'a str, &'a str)>,
}

/// A track's reference: the plane's net and layer, the dielectric height to it and its series Dk.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reference {
    pub net: String,
    pub layer: String,
    pub h: f64,
    pub dk: f64,
}

impl<'a> Stack<'a> {
    pub fn new(fab: &'a FabProfile, planes: &'a [Plane]) -> Self {
        Stack { fab, planes: planes.iter().map(|p| (p.net.as_str(), p.layer.as_str())).collect() }
    }

    pub fn coppers(&self) -> Vec<&'a str> {
        self.fab.copper_layers()
    }

    fn index(&self, layer: &str) -> Option<usize> {
        self.fab.stack.iter().position(|s| matches!(s, StackItem::Copper { layer: l, .. } if l == layer))
    }

    pub fn is_outer(&self, layer: &str) -> bool {
        let c = self.coppers();
        c.first() == Some(&layer) || c.last() == Some(&layer)
    }

    pub fn copper_t(&self, layer: &str) -> Option<f64> {
        self.fab.stack.iter().find_map(|s| match s {
            StackItem::Copper { layer: l, thickness } if l == layer => Some(thickness.value),
            _ => None,
        })
    }

    /// The finished thickness: the sum of the stack.
    pub fn board_mm(&self) -> f64 {
        self.fab
            .stack
            .iter()
            .map(|s| match s {
                StackItem::Copper { thickness, .. } | StackItem::Dielectric { thickness, .. } => thickness.value,
            })
            .sum()
    }

    /// (height, series Dk) between two copper layers: every layer the span crosses adds to the height; the Dk is
    /// `h_total / Σ(h_i / dk_i)` over the dielectrics.
    pub fn between(&self, a: &str, b: &str) -> Option<(f64, f64)> {
        let (i, j) = (self.index(a)?, self.index(b)?);
        let (i, j) = (i.min(j), i.max(j));
        if i == j {
            return None;
        }
        let mut height = 0.0;
        let mut dielectric = 0.0;
        let mut inv = 0.0;
        for s in &self.fab.stack[i + 1..j] {
            match s {
                StackItem::Copper { thickness, .. } => height += thickness.value,
                StackItem::Dielectric { thickness, dk, .. } => {
                    height += thickness.value;
                    dielectric += thickness.value;
                    inv += thickness.value / dk.value;
                }
            }
        }
        Some((height, dielectric / inv))
    }

    /// The copper layers next to `layer`: (above, below).
    pub fn neighbours(&self, layer: &str) -> (Option<&'a str>, Option<&'a str>) {
        let c = self.coppers();
        match c.iter().position(|l| *l == layer) {
            None => (None, None),
            Some(i) => (i.checked_sub(1).map(|k| c[k]), c.get(i + 1).copied()),
        }
    }

    /// The highest Dk of the dielectrics that touch `layer`: no line on that layer propagates slower than
    /// `c / sqrt(this)` (its field is in those materials and air, and a solder mask's 3.8 is under every FR-4 here).
    pub fn adjacent_dk_max(&self, layer: &str) -> Option<f64> {
        let i = self.index(layer)?;
        let dk = |k: Option<usize>| match k.and_then(|k| self.fab.stack.get(k)) {
            Some(StackItem::Dielectric { dk, .. }) => Some(dk.value),
            _ => None,
        };
        match (dk(i.checked_sub(1)), dk(Some(i + 1))) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    fn plane_on(&self, layer: &str) -> Option<&'a str> {
        self.planes.iter().find(|(_, l)| *l == layer).map(|(n, _)| *n)
    }

    /// The plane a track on `layer` returns on: `given` names its net, else the nearer declared plane on a copper layer
    /// next to it (below first on a tie). Err names what is missing.
    pub fn reference(&self, layer: &str, given: Option<&str>) -> Result<Reference, String> {
        if let Some(net) = given {
            let Some((_, pl)) = self.planes.iter().find(|(n, _)| *n == net) else {
                return Err(format!("reference {net} is poured on no layer (Plane(\"{net}\", …))"));
            };
            if *pl == layer {
                return Err(format!("{layer} is {net}'s own plane"));
            }
            let (h, dk) = self.between(layer, pl).ok_or_else(|| format!("{pl} is not a copper layer"))?;
            return Ok(Reference { net: net.to_string(), layer: pl.to_string(), h, dk });
        }
        let (above, below) = self.neighbours(layer);
        let mut found: Vec<Reference> = Vec::new();
        for n in [below, above].into_iter().flatten() {
            if let Some(net) = self.plane_on(n) {
                let (h, dk) = self.between(layer, n).expect("neighbours are copper");
                found.push(Reference { net: net.to_string(), layer: n.to_string(), h, dk });
            }
        }
        found
            .into_iter()
            .reduce(|a, b| if b.h < a.h { b } else { a })
            .ok_or_else(|| format!("no Plane() on a copper layer next to {layer}"))
    }

    /// Whether pcbc has a closed form for a line on `layer` (a microstrip over a plane on outer copper, a stripline
    /// between two planes on inner, a coupled microstrip on outer only); Err says why not.
    pub fn closed_form(&self, layer: &str, reference: Option<&str>, coupled: bool) -> Result<(), String> {
        if self.is_outer(layer) {
            self.reference(layer, reference).map(|_| ())
        } else if coupled {
            Err(format!("{layer} is inner: pcbc has no coupled-stripline closed form"))
        } else {
            self.both_planes(layer).map(|_| ())
        }
    }

    /// The planes on both sides of an inner layer (a stripline's two references).
    pub fn both_planes(&self, layer: &str) -> Result<(Reference, Reference), String> {
        let (above, below) = self.neighbours(layer);
        let get = |n: Option<&str>| -> Option<Reference> {
            let n = n?;
            let net = self.plane_on(n)?;
            let (h, dk) = self.between(layer, n)?;
            Some(Reference { net: net.to_string(), layer: n.to_string(), h, dk })
        };
        match (get(above), get(below)) {
            (Some(a), Some(b)) => Ok((a, b)),
            _ => Err(format!(
                "{layer} has a declared plane on {} side: pcbc has no closed form for an inner track referenced to one plane",
                if get(above).is_some() || get(below).is_some() { "one" } else { "neither" }
            )),
        }
    }
}

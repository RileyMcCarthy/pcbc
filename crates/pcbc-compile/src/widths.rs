//! A width from a current (the fab profile's width standard), and a width from an impedance, on one copper layer, each
//! with its derivation.

use crate::physics::ampacity as amp;
use crate::physics::impedance as z;
use crate::stack::Stack;
use pcbc_model::compiled::{Derived, Input, Outcome};
use pcbc_model::{Num, Source, Unit, WidthStandard};

pub(crate) fn source_text(s: &Source) -> String {
    match s {
        Source::Fab { profile, cite } => format!("fab {profile}: {cite}"),
        Source::Written { cite: Some(c) } => c.clone(),
        Source::Written { cite: None } => "no source=".into(),
        Source::Owner { cite } => format!("owner preference: {cite}"),
    }
}

pub(crate) fn num_input(name: &str, n: &Num, from: &str) -> Input {
    Input::new(name, n.value, n.unit, format!("{from} ({})", source_text(&n.source)))
}

fn r4(v: f64) -> f64 {
    pcbc_model::num::round_to(v, 4)
}

/// A width published for copper to meet, rounded up to the micrometre: a rounding never favours the design
/// (docs/rust-architecture.md §25.20 question 5; verify judges against the unrounded number).
fn up_um(v: f64) -> f64 {
    pcbc_model::num::round_to((v * 1e3 - 1e-9).ceil() / 1e3, 3)
}

/// The width copper on `layer` needs to carry `amps` at `rise` (°C), by the profile's width standard: IPC-2221B eq.
/// 6-2 on the layer's own copper and side (external k 0.048, internal 0.024), IPC-2152's chart fit with the board and
/// nearest-plane modifiers, or the larger.
pub(crate) fn current_width(stack: &Stack, layer: &str, amps: &Input, rise: &Input) -> Outcome {
    let fab = stack.fab;
    let Some(t) = stack.copper_t(layer) else {
        return Outcome::missing(&[], format!("{layer} is not a copper layer of {}", fab.name));
    };
    let outer = stack.is_outer(layer);
    let board = stack.board_mm();
    let plane = stack.reference(layer, None).ok();
    let plane_h = plane.as_ref().map(|r| r.h);
    let w2221 = amp::ipc2221_width_mm(amps.value, rise.value, t, outer);
    let w2152 = amp::ipc2152_width_mm(amps.value, rise.value, t, board, plane_h);
    let standard = fab.width_standard;
    let (value, formula) = match standard {
        WidthStandard::Ipc2221 => (w2221, "IPC-2221B eq. 6-2"),
        WidthStandard::Ipc2152 => (w2152, "IPC-2152 Fig 5-1 fit x Fig 5-8 board x Fig 5-11 plane modifiers"),
        WidthStandard::Max if w2221 >= w2152 => {
            (w2221, "the larger of IPC-2221B eq. 6-2 and IPC-2152 (Fig 5-1, 5-8, 5-11 fits): IPC-2221B governs")
        }
        WidthStandard::Max => {
            (w2152, "the larger of IPC-2221B eq. 6-2 and IPC-2152 (Fig 5-1, 5-8, 5-11 fits): IPC-2152 governs")
        }
    };
    let inputs = vec![
        amps.clone(),
        rise.clone(),
        Input::new("copper_mm", t, Unit::Mm, format!("fab {}: {layer}", fab.name)),
        Input::new(
            "ipc2221_k",
            amp::ipc2221_k(outer),
            Unit::Ipc2221K,
            if outer { "IPC-2221B eq. 6-2, external conductor" } else { "IPC-2221B eq. 6-2, internal conductor" },
        ),
        Input::new("ipc2221_mm", r4(w2221), Unit::Mm, "IPC-2221B eq. 6-2"),
        Input::new("board_mm", r4(board), Unit::Mm, format!("fab {}: the stack's sum", fab.name)),
        Input::new(
            "board_modifier",
            r4(amp::ipc2152_board_modifier(board)),
            Unit::Ratio,
            "IPC-2152 Fig 5-8 fit (docs/constraints.md C.6)",
        ),
        Input::new(
            "plane_modifier",
            r4(amp::ipc2152_plane_modifier(plane_h)),
            Unit::Ratio,
            match &plane {
                Some(p) => format!("IPC-2152 Fig 5-11 fit, plane {} on {} at {} mm", p.net, p.layer, r4(p.h)),
                None => "no declared plane next to the layer: 1".into(),
            },
        ),
        Input::new("ipc2152_mm", r4(w2152), Unit::Mm, "IPC-2152 fits (docs/constraints.md C.6)"),
    ];
    let mut d = Derived::new(up_um(value), Unit::Mm, formula, inputs).note(format!(
        "width standard {}: {}",
        match standard {
            WidthStandard::Ipc2221 => "ipc2221",
            WidthStandard::Ipc2152 => "ipc2152",
            WidthStandard::Max => "max",
        },
        source_text(&fab.width_standard_source)
    ));
    if standard != WidthStandard::Ipc2152 {
        let mut off = Vec::new();
        if amps.value > amp::IPC2221_AMPS_MAX {
            off.push(format!("{} A is over its {} A", amps.value, amp::IPC2221_AMPS_MAX));
        }
        if w2221 > amp::IPC2221_WIDTH_MAX_MM {
            off.push(format!("{} mm is wider than its {} mm (0.4 in)", r4(w2221), amp::IPC2221_WIDTH_MAX_MM));
        }
        if rise.value < amp::IPC2221_RISE_C.0 || rise.value > amp::IPC2221_RISE_C.1 {
            off.push(format!(
                "a {} °C rise is outside its {}-{} °C",
                rise.value,
                amp::IPC2221_RISE_C.0,
                amp::IPC2221_RISE_C.1
            ));
        }
        if t < amp::IPC2221_COPPER_MM.0 - 1e-12 || t > amp::IPC2221_COPPER_MM.1 + 1e-12 {
            off.push(format!(
                "{} mm copper is outside its 0.5-3 oz ({}-{} mm)",
                t,
                amp::IPC2221_COPPER_MM.0,
                amp::IPC2221_COPPER_MM.1
            ));
        }
        if !off.is_empty() {
            d = d.note(format!("IPC-2221B eq. 6-2 extrapolates past the charts it was fitted to: {}", off.join("; ")));
        }
    }
    if standard != WidthStandard::Ipc2221 {
        let mut off = Vec::new();
        if amps.value < amp::IPC2152_AMPS.0 || amps.value > amp::IPC2152_AMPS.1 {
            off.push(format!("{} A is outside its {}-{} A", amps.value, amp::IPC2152_AMPS.0, amp::IPC2152_AMPS.1));
        }
        if board < amp::IPC2152_BOARD_MM.0 || board > amp::IPC2152_BOARD_MM.1 {
            off.push(format!(
                "a {} mm board is outside its {}-{} mm",
                r4(board),
                amp::IPC2152_BOARD_MM.0,
                amp::IPC2152_BOARD_MM.1
            ));
        }
        if plane_h.is_some_and(|h| h < amp::IPC2152_PLANE_MIN_MM) {
            off.push(format!(
                "the plane at {} mm is nearer than Fig 5-11's {} mm, so its modifier is held there (the wider side)",
                r4(plane_h.unwrap_or_default()),
                amp::IPC2152_PLANE_MIN_MM
            ));
        }
        if !off.is_empty() {
            d = d.note(format!("the IPC-2152 fit extrapolates: {}", off.join("; ")));
        }
    }
    Outcome::Derived(d)
}

/// One layer's impedance width: the width, the plane it returns on (net, layer), the structure, and the widths at the
/// edges of the impedance band.
pub(crate) struct ImpedanceWidth {
    pub width: Outcome,
    pub reference: Option<(String, String)>,
    pub structure: &'static str,
    pub band: Option<(f64, f64)>,
}

fn iw(
    width: Outcome,
    reference: Option<(String, String)>,
    structure: &'static str,
    band: Option<(f64, f64)>,
) -> ImpedanceWidth {
    ImpedanceWidth { width, reference, structure, band }
}

/// A single-ended impedance's width on `layer`: a microstrip over its reference on outer copper (times the profile's
/// `z_bias_se` when it has one), an asymmetric stripline between the two planes around an inner layer.
pub(crate) fn impedance_width(
    stack: &Stack,
    layer: &str,
    z_target: &Input,
    tol_pct: Option<f64>,
    reference: Option<&str>,
) -> ImpedanceWidth {
    let fab = stack.fab;
    let Some(t) = stack.copper_t(layer) else {
        return iw(Outcome::missing(&[], format!("{layer} is not a copper layer")), None, "", None);
    };
    if stack.is_outer(layer) {
        let r = match stack.reference(layer, reference) {
            Ok(r) => r,
            Err(why) => {
                return iw(Outcome::missing(&["Plane(net, layer)", "reference="], why), None, "microstrip", None);
            }
        };
        let bias = fab.z_bias_se.as_ref();
        let k = bias.map_or(1.0, |b| b.value);
        let zf = |w: f64| z::microstrip(w, r.h, t, r.dk).0;
        let solve = |target: f64| z::solve_width(zf, target / k, 1e-4, r.h.max(0.1));
        let mut inputs = vec![
            z_target.clone(),
            Input::new("h_mm", r4(r.h), Unit::Mm, format!("fab {}: {layer} to {} ({})", fab.name, r.layer, r.net)),
            Input::new("dk", r4(r.dk), Unit::Dk, format!("fab {}: series Dk {layer} to {}", fab.name, r.layer)),
            Input::new("copper_mm", t, Unit::Mm, format!("fab {}: {layer}", fab.name)),
        ];
        if let Some(b) = bias {
            inputs.push(num_input("z_bias_se", b, "the profile's calibration"));
        }
        let reference = Some((r.net.clone(), r.layer.clone()));
        let band = tol_pct.and_then(|p| {
            Some((solve(z_target.value * (1.0 + p / 100.0))?, solve(z_target.value * (1.0 - p / 100.0))?))
        });
        // A width Hammerstad-Jensen does not vouch for is no width (`Form::check`).
        let out = match solve(z_target.value).map(|w| (w, z::Form::Microstrip { w, h: r.h, er: r.dk }.check())) {
            None => Outcome::missing(&[], format!("no width reaches {} ohm over {} mm", z_target.value, r4(r.h))),
            Some((_, Err(e))) => Outcome::missing(&[], format!("{} ohm over {} mm: {e}", z_target.value, r4(r.h))),
            Some((w, Ok(()))) => {
                let mut d = Derived::new(
                    w,
                    Unit::Mm,
                    "Hammerstad-Jensen 1980 microstrip with strip thickness (KiCad 10.0.6 microstrip.cpp), solved for z / z_bias_se",
                    inputs,
                );
                if bias.is_none() {
                    d = d.note(format!(
                        "fab profile {} gives no z_bias_se: the closed form runs uncalibrated",
                        fab.name
                    ));
                }
                d = d.note(
                    "no copper beside the track: a flanking pour makes it a grounded CPW (verify measures the copper)",
                );
                Outcome::Derived(d)
            }
        };
        iw(out, reference, "microstrip", band)
    } else {
        let (a, b) = match stack.both_planes(layer) {
            Ok(p) => p,
            Err(why) => return iw(Outcome::missing(&["Plane(net, layer)"], why), None, "stripline", None),
        };
        let zf = |w: f64| z::stripline_asym(w, a.h, b.h, t, a.dk, b.dk);
        let solve = |target: f64| z::solve_width(zf, target, 1e-4, a.h.max(b.h).max(0.1));
        let inputs = vec![
            z_target.clone(),
            Input::new("h1_mm", r4(a.h), Unit::Mm, format!("fab {}: {layer} to {} ({})", fab.name, a.layer, a.net)),
            Input::new("h2_mm", r4(b.h), Unit::Mm, format!("fab {}: {layer} to {} ({})", fab.name, b.layer, b.net)),
            Input::new("dk1", r4(a.dk), Unit::Dk, format!("fab {}", fab.name)),
            Input::new("dk2", r4(b.dk), Unit::Dk, format!("fab {}", fab.name)),
            Input::new("copper_mm", t, Unit::Mm, format!("fab {}: {layer}", fab.name)),
        ];
        let band = tol_pct.and_then(|p| {
            Some((solve(z_target.value * (1.0 + p / 100.0))?, solve(z_target.value * (1.0 - p / 100.0))?))
        });
        let out = match solve(z_target.value) {
            None => Outcome::missing(&[], format!("no width reaches {} ohm between the planes", z_target.value)),
            Some(w) => Outcome::Derived(
                Derived::new(
                    w,
                    Unit::Mm,
                    "Wadell 1991 §4.2.2 asymmetric stripline (Cohn with thickness, §4.2.1)",
                    inputs,
                )
                .note("inner layers are the formula alone: no fab calibration (JLC publishes no inner rows)"),
            ),
        };
        iw(out, Some((a.net.clone(), a.layer.clone())), "stripline", band)
    }
}

//! A track's and a via's current at a temperature rise (the Python tree's `stackup.py` C.6, C.7). Widths in mm, areas
//! in mil² (the unit the IPC charts are drawn in), currents in A, rises in °C. No floor and no default: the caller
//! supplies the rise, the copper, the board and the plane, and records them.

/// mm per mil.
pub const MM_PER_MIL: f64 = 0.0254;

/// IPC-2221B eq. 6-2's constant: 0.048 for an external conductor, 0.024 for an internal one.
pub fn ipc2221_k(outer: bool) -> f64 {
    if outer {
        0.048
    } else {
        0.024
    }
}

/// IPC-2221B eq. 6-2, `I = k ΔT^0.44 A^0.725`, solved for the cross-section (mil²).
pub fn ipc2221_area_mil2(amps: f64, rise_c: f64, outer: bool) -> f64 {
    (amps / (ipc2221_k(outer) * rise_c.powf(0.44))).powf(1.0 / 0.725)
}

/// The IPC-2221B width (mm) of copper `t_mm` thick carrying `amps` at `rise_c`.
pub fn ipc2221_width_mm(amps: f64, rise_c: f64, t_mm: f64, outer: bool) -> f64 {
    ipc2221_area_mil2(amps, rise_c, outer) / (t_mm / MM_PER_MIL) * MM_PER_MIL
}

/// The IPC-2152 universal-chart fit (Fig 5-1), mil², with G. Hunter's coefficients (mbedded.ninja, "PCB Track Current
/// Capability (IPC-2152) Calculator", as docs/constraints.md C.6 quotes them).
pub fn ipc2152_area_mil2(amps: f64, rise_c: f64) -> f64 {
    (amps / (0.0897 * rise_c.powf(0.394))).powf(1.0 / (0.5038 * rise_c.powf(0.0385)))
}

/// Fig 5-8's board-thickness modifier: `24.93 board_mil^-0.755` (1.6 mm → 1.092).
pub fn ipc2152_board_modifier(board_mm: f64) -> f64 {
    24.93 * (board_mm / MM_PER_MIL).powf(-0.755)
}

/// The nearest plane distance Fig 5-11's fit is drawn from.
pub const IPC2152_PLANE_MIN_MM: f64 = 0.144;
/// The universal chart's current range and the board thicknesses it was measured on (docs/constraints.md C.6).
pub const IPC2152_AMPS: (f64, f64) = (0.274, 26.0);
pub const IPC2152_BOARD_MM: (f64, f64) = (0.72, 2.36);

/// Fig 5-11's plane-proximity modifier: `0.00313 plane_mil + 0.4045`, held at the fit's nearest distance (0.144 mm)
/// below it, which is the wider (conservative) side; 1 with no plane.
pub fn ipc2152_plane_modifier(plane_mm: Option<f64>) -> f64 {
    match plane_mm {
        None => 1.0,
        Some(h) => 0.00313 * (h.max(IPC2152_PLANE_MIN_MM) / MM_PER_MIL) + 0.4045,
    }
}

/// The IPC-2152 width (mm): the chart fit times the board and plane modifiers, on copper `t_mm` thick.
pub fn ipc2152_width_mm(amps: f64, rise_c: f64, t_mm: f64, board_mm: f64, plane_mm: Option<f64>) -> f64 {
    let area = ipc2152_area_mil2(amps, rise_c) * ipc2152_board_modifier(board_mm) * ipc2152_plane_modifier(plane_mm);
    area / (t_mm / MM_PER_MIL) * MM_PER_MIL
}

/// IPC-2221's charts (the source of eq. 6-2) cover up to 35 A, widths up to 0.4 in, rises of 10 to 100 °C and copper
/// of 0.5 to 3 oz/ft² (advancedpcb.com's trace width calculator, quoting IPC-2221, read 2026-10-28); 1 oz/ft² is taken
/// as 0.035 mm, the thickness the fab profiles give 1 oz. Outside them eq. 6-2 extrapolates, and the record says so.
pub const IPC2221_AMPS_MAX: f64 = 35.0;
pub const IPC2221_WIDTH_MAX_MM: f64 = 0.4 * 25.4;
pub const IPC2221_RISE_C: (f64, f64) = (10.0, 100.0);
pub const IPC2221_COPPER_MM: (f64, f64) = (0.5 * 0.035, 3.0 * 0.035);

/// The plated barrel's cross-section, mil²: the annulus `π plating (drill - plating)`, the via's drill read as the hole
/// drilled before plating, so the plating sits inside it. JLC's capability page does not say whether its "hole size"
/// is drilled or finished; read as finished the annulus would be `π plating (drill + plating)`, larger, so this is the
/// smaller of the two readings: a via's current is never overstated by the convention.
pub fn via_barrel_mil2(drill_mm: f64, plating_mm: f64) -> f64 {
    std::f64::consts::PI * plating_mm * (drill_mm - plating_mm) / (MM_PER_MIL * MM_PER_MIL)
}

/// One via's current at `rise_c`: IPC-2221B eq. 6-2's internal curve on the barrel (Brooks and Adam, *PCB Trace and
/// Via Currents and Temperatures*, 2021, ch. 9).
pub fn via_amps(drill_mm: f64, plating_mm: f64, rise_c: f64) -> f64 {
    0.024 * rise_c.powf(0.44) * via_barrel_mil2(drill_mm, plating_mm).powf(0.725)
}

/// The drill (mm) of the one via whose barrel carries `amps` at `rise_c`: `via_amps` solved for the drill.
pub fn via_drill_for(amps: f64, plating_mm: f64, rise_c: f64) -> f64 {
    let area_mil2 = (amps / (0.024 * rise_c.powf(0.44))).powf(1.0 / 0.725);
    area_mil2 * MM_PER_MIL * MM_PER_MIL / (std::f64::consts::PI * plating_mm) + plating_mm
}

#[cfg(test)]
mod tests {
    //! Known answers: the Python tree's `tests/test_stackup.py` vectors 15-20 (docs/constraints.md C.10).
    use super::*;

    fn r3(v: f64) -> f64 {
        (v * 1e3).round() / 1e3
    }

    #[test]
    fn vector_19_ipc2221_external_widths() {
        assert_eq!(r3(ipc2221_width_mm(2.0, 10.0, 0.035, true)), 0.781);
        assert_eq!(r3(ipc2221_width_mm(1.0, 10.0, 0.035, true)), 0.300);
        assert_eq!(r3(ipc2221_width_mm(3.0, 10.0, 0.035, true)), 1.367);
        // The internal curve halves k: the same current needs 2^(1/0.725) = 2.6 times the area.
        let ratio = ipc2221_width_mm(1.0, 10.0, 0.035, false) / ipc2221_width_mm(1.0, 10.0, 0.035, true);
        assert!((ratio - 2f64.powf(1.0 / 0.725)).abs() < 1e-12);
    }

    #[test]
    fn vector_15_the_ipc2152_chart_fit() {
        assert!((ipc2152_area_mil2(10.0, 20.0) - 517.9).abs() <= 0.5);
    }

    #[test]
    fn vectors_16_17_ipc2152_widths_with_their_modifiers() {
        assert!((ipc2152_board_modifier(1.6) - 1.092).abs() <= 0.001);
        assert!((ipc2152_width_mm(1.0, 10.0, 0.035, 1.6, None) - 0.309).abs() <= 0.002);
        assert!((ipc2152_width_mm(2.0, 10.0, 0.035, 1.6, None) - 1.090).abs() <= 0.002);
        assert!((ipc2152_plane_modifier(Some(1.53)) - 0.593).abs() <= 0.001);
        assert!((ipc2152_width_mm(2.0, 10.0, 0.035, 1.6, Some(1.53)) - 0.646).abs() <= 0.002);
        assert!((ipc2152_width_mm(1.0, 10.0, 0.035, 1.6, Some(0.2104)) - 0.133).abs() <= 0.002);
        assert_eq!(ipc2152_plane_modifier(Some(0.05)), ipc2152_plane_modifier(Some(0.144)), "held at the fit's edge");
    }

    /// The Python tree's vector 20 took the thin-wall `π drill plating` (26.30 and 17.53 mil²: 0.707 and 0.527 A at
    /// 10 °C). The annulus inside the drilled hole is smaller: 0.3 mm: π 0.018 0.282 = 0.015947 mm² = 24.72 mil²;
    /// 0.2 mm: π 0.018 0.182 = 0.010292 mm² = 15.95 mil² (the refutation's hand figure); I = 0.024 10^0.44 A^0.725.
    #[test]
    fn one_via_at_its_rise_on_the_annulus_inside_the_drilled_hole() {
        assert!((via_barrel_mil2(0.3, 0.018) - 24.72).abs() <= 0.01, "{}", via_barrel_mil2(0.3, 0.018));
        assert!((via_barrel_mil2(0.2, 0.018) - 15.95).abs() <= 0.01, "{}", via_barrel_mil2(0.2, 0.018));
        let at = |a: f64, rise: f64| 0.024 * rise.powf(0.44) * a.powf(0.725);
        assert!((via_amps(0.3, 0.018, 10.0) - at(24.72, 10.0)).abs() <= 0.001);
        assert!((via_amps(0.2, 0.018, 10.0) - 0.492).abs() <= 0.001, "{}", via_amps(0.2, 0.018, 10.0));
        assert!(via_amps(0.2, 0.018, 10.0) < 0.527, "smaller than the thin-wall reading");
        // The refutation's case: 2 A on a 0.2 mm via at 10 °C needs 5 vias (4 under the thin-wall reading).
        assert_eq!((2.0 / via_amps(0.2, 0.018, 10.0)).ceil(), 5.0);
        // The one via that carries it: the inverse.
        for d in [0.2, 0.3, 0.8] {
            assert!((via_drill_for(via_amps(d, 0.018, 10.0), 0.018, 10.0) - d).abs() < 1e-12);
        }
    }
}

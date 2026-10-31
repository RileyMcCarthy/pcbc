//! Table 6-1 of IPC-2221C (December 2023), electrical conductor spacing. The owner chose the C edition (2026-10-31:
//! KiCad moved to it on 2026-05-29). IPC-2221 itself is not public; the values are the table as KiCad's PCB calculator
//! encodes it, `pcb_calculator/calculator_panels/panel_electrical_spacing_ipc2221.cpp` at commit 64e6689b
//! ("update electical spacing to align with ipc2221C", committed 2026-05-29), read 2026-10-31 from
//! https://gitlab.com/kicad/code/kicad/-/raw/64e6689b/pcb_calculator/calculator_panels/panel_electrical_spacing_ipc2221.cpp,
//! whose comment reads "These values come from IPC2221C Dec 2023". The same file on master (69a50652, 2026-09-12) holds
//! the same numbers, checked the same day.
//!
//! C has eight columns where B had seven: B1-B4 keep their meaning, B5 is B's A5 (conductors under conformal coating),
//! and the component-lead columns are A6 (with conformal coating), A7 (uncoated, sea level to 3050 m) and A8 (uncoated,
//! over 3050 m or in a vacuum). The values differ from B's: B2 at 31-150 V is 0.64 mm (B: 0.6), B4 at up to 30 V
//! 0.075 mm (B: 0.05), B5 at up to 30 V 0.075 mm (B's A5: 0.13).

/// The table's source, for every derivation that reads it.
pub const SOURCE: &str = "IPC-2221C (Dec 2023) Table 6-1 as KiCad's panel_electrical_spacing_ipc2221.cpp encodes it at 64e6689b (2026-05-29; read 2026-10-31, unchanged on master 69a50652)";

/// The columns of Table 6-1 (IPC-2221C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// Internal conductors.
    B1,
    /// External conductors, uncoated, sea level to 3050 m.
    B2,
    /// External conductors, uncoated, over 3050 m or in a vacuum.
    B3,
    /// External conductors, with permanent polymer coating (any elevation).
    B4,
    /// External conductors, with conformal coating (any elevation or in a vacuum).
    B5,
    /// External component lead/termination, with conformal coating (any elevation or in a vacuum).
    A6,
    /// External component lead/termination, uncoated, sea level to 3050 m.
    A7,
    /// External component lead/termination, uncoated, over 3050 m or in a vacuum.
    A8,
}

impl Column {
    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Column::B1 => "B1 (internal conductors)",
            Column::B2 => "B2 (external conductors, uncoated, sea level to 3050 m)",
            Column::B3 => "B3 (external conductors, uncoated, over 3050 m)",
            Column::B4 => "B4 (external conductors, permanent polymer coating)",
            Column::B5 => "B5 (external conductors, conformal coating)",
            Column::A6 => "A6 (external component lead/termination, conformal coating)",
            Column::A7 => "A7 (external component lead/termination, uncoated, sea level to 3050 m)",
            Column::A8 => "A8 (external component lead/termination, uncoated, over 3050 m)",
        }
    }
}

/// (upper voltage of the row, peak V; B1, B2, B3, B4, B5, A6, A7, A8 in mm). A voltage belongs to the first row whose
/// upper bound it does not exceed (the table's classes are 0-15, 16-30, …, 301-500 V).
const ROWS: [(f64, [f64; 8]); 9] = [
    (15.0, [0.05, 0.1, 0.1, 0.075, 0.075, 0.13, 0.13, 0.13]),
    (30.0, [0.05, 0.1, 0.1, 0.075, 0.075, 0.13, 0.25, 0.25]),
    (50.0, [0.1, 0.64, 0.64, 0.3, 0.13, 0.13, 0.4, 0.8]),
    (100.0, [0.1, 0.64, 1.5, 0.3, 0.13, 0.13, 0.5, 1.0]),
    (150.0, [0.2, 0.64, 3.2, 0.8, 0.4, 0.4, 0.8, 1.6]),
    (170.0, [0.2, 1.25, 3.2, 0.8, 0.4, 0.4, 0.8, 1.6]),
    (250.0, [0.2, 1.25, 6.4, 0.8, 0.4, 0.4, 0.8, 1.6]),
    (300.0, [0.2, 1.25, 12.5, 0.8, 0.4, 0.4, 0.8, 1.6]),
    (500.0, [0.25, 2.5, 12.5, 1.6, 0.8, 0.8, 1.5, 3.0]),
];

/// Above 500 V: the 301-500 V value plus this much per volt over 500.
const PER_VOLT_OVER_500: [f64; 8] = [0.0025, 0.005, 0.025, 0.00305, 0.00305, 0.00305, 0.00305, 0.0061];

/// The minimum spacing (mm) between conductors `volts` (peak, a magnitude) apart, in `column`; with the row it was read
/// from, in words.
pub fn spacing_mm(volts: f64, column: Column) -> (f64, String) {
    let c = column.index();
    let v = volts.abs();
    for (i, (upper, cols)) in ROWS.iter().enumerate() {
        if v <= *upper {
            let lower = if i == 0 { 0.0 } else { ROWS[i - 1].0 };
            return (cols[c], format!("row {lower}-{upper} V"));
        }
    }
    let base = ROWS[ROWS.len() - 1].1[c];
    (
        base + PER_VOLT_OVER_500[c] * (v - 500.0),
        format!("over 500 V: the 301-500 V value + {} mm/V", PER_VOLT_OVER_500[c]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values read off KiCad's IPC-2221C table (64e6689b): one per column and the rows where C differs from B.
    #[test]
    fn table_6_1_known_answers() {
        for (volts, col, want) in [
            (5.0, Column::B2, 0.1),
            (48.0, Column::B2, 0.64),
            (120.0, Column::B2, 0.64),
            (250.0, Column::B2, 1.25),
            (400.0, Column::B2, 2.5),
            (600.0, Column::B2, 3.0),
            (250.0, Column::B1, 0.2),
            (12.0, Column::B4, 0.075),
            (250.0, Column::B4, 0.8),
            (1000.0, Column::B1, 1.5),
            (60.0, Column::B3, 1.5),
            (12.0, Column::B5, 0.075),
            (60.0, Column::B5, 0.13),
            (24.0, Column::A6, 0.13),
            (24.0, Column::A7, 0.25),
            (48.0, Column::A7, 0.4),
            (48.0, Column::A8, 0.8),
            (600.0, Column::A8, 3.61),
            (15.0, Column::B2, 0.1),
            (15.000001, Column::B1, 0.05),
            (30.000001, Column::B2, 0.64),
        ] {
            let (got, _) = spacing_mm(volts, col);
            assert!((got - want).abs() < 1e-12, "{col:?} at {volts} V: {got}, want {want}");
        }
        assert!(spacing_mm(-12.0, Column::B2).0 == 0.1, "a magnitude");
    }

    /// The uncoated columns' altitude pairs (B2/B3, A7/A8) agree up to 30 V, so a board's altitude matters only above
    /// it.
    #[test]
    fn altitude_matters_only_above_30_volts() {
        for (low, high) in [(Column::B2, Column::B3), (Column::A7, Column::A8)] {
            for v in [1.0, 15.0, 30.0] {
                assert_eq!(spacing_mm(v, low).0, spacing_mm(v, high).0);
            }
            assert_ne!(spacing_mm(60.0, low).0, spacing_mm(60.0, high).0);
        }
    }
}

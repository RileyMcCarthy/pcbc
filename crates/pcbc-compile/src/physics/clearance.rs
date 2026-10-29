//! Table 6-1 of IPC-2221, electrical conductor spacing (owner, 2026-10-27: "spacing derives from declared voltages via
//! a published clearance table"; the owner named IPC-2221B). IPC-2221 itself is not public; the values are the table as
//! KiCad's PCB calculator encoded it, `pcb_calculator/calculator_panels/panel_electrical_spacing_ipc2221.cpp` at commit
//! 0b2d4d487964108acd8375de1d74e23c6b6a5604 (2025-01-01), read 2026-10-27 from
//! https://gitlab.com/kicad/code/kicad/-/raw/0b2d4d48/pcb_calculator/calculator_panels/panel_electrical_spacing_ipc2221.cpp,
//! whose only provenance is the comment "These values come from IPC2221": it names no edition, so the record says
//! "IPC-2221 Table 6-1" and that the edition is not stated by the source (the Python tree's `stackup.IPC2221_TABLE_6_1`
//! carries the same B1, B2 and B4). KiCad replaced it with values it labels IPC-2221C (Dec 2023) on 2026-05-29 (commit
//! 64e6689b), which differ (B2 at 31-150 V is 0.64 mm there, B4 at up to 30 V 0.075 mm); which edition governs is the
//! owner's (docs/rust-architecture.md §11).

/// The table's source, for every derivation that reads it.
pub const SOURCE: &str = "IPC-2221 Table 6-1 as KiCad's panel_electrical_spacing_ipc2221.cpp encodes it at 0b2d4d48 (read 2026-10-27; the file says only 'These values come from IPC2221', no edition)";

/// The columns of Table 6-1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// Internal conductors.
    B1,
    /// External conductors, uncoated, sea level to 3050 m.
    B2,
    /// External conductors, uncoated, over 3050 m.
    B3,
    /// External conductors, with permanent polymer coating (any elevation).
    B4,
    /// External conductors, with conformal coating over assembly (any elevation).
    A5,
    /// External component lead/termination, uncoated.
    A6,
    /// External component lead/termination, with conformal coating (any elevation).
    A7,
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
            Column::A5 => "A5 (external conductors, conformal coating over assembly)",
            Column::A6 => "A6 (external component lead/termination, uncoated)",
            Column::A7 => "A7 (external component lead/termination, conformal coating)",
        }
    }
}

/// (upper voltage of the row, peak V; B1, B2, B3, B4, A5, A6, A7 in mm). A voltage belongs to the first row whose upper
/// bound it does not exceed (the table's classes are 0-15, 16-30, …, 301-500 V).
const ROWS: [(f64, [f64; 7]); 9] = [
    (15.0, [0.05, 0.1, 0.1, 0.05, 0.13, 0.13, 0.13]),
    (30.0, [0.05, 0.1, 0.1, 0.05, 0.13, 0.25, 0.13]),
    (50.0, [0.1, 0.6, 0.6, 0.13, 0.13, 0.4, 0.13]),
    (100.0, [0.1, 0.6, 1.5, 0.13, 0.13, 0.5, 0.13]),
    (150.0, [0.2, 0.6, 3.2, 0.4, 0.4, 0.8, 0.4]),
    (170.0, [0.2, 1.25, 3.2, 0.4, 0.4, 0.8, 0.4]),
    (250.0, [0.2, 1.25, 6.4, 0.4, 0.4, 0.8, 0.4]),
    (300.0, [0.2, 1.25, 12.5, 0.4, 0.4, 0.8, 0.8]),
    (500.0, [0.25, 2.5, 12.5, 0.8, 0.8, 1.5, 0.8]),
];

/// Above 500 V: the 301-500 V value plus this much per volt over 500.
const PER_VOLT_OVER_500: [f64; 7] = [0.0025, 0.005, 0.025, 0.00305, 0.00305, 0.00305, 0.00305];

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

    /// The Python tree's vector 22 (test_stackup.py), and the B3/A5 columns read off KiCad's table.
    #[test]
    fn table_6_1_known_answers() {
        for (volts, col, want) in [
            (5.0, Column::B2, 0.1),
            (48.0, Column::B2, 0.6),
            (250.0, Column::B2, 1.25),
            (400.0, Column::B2, 2.5),
            (600.0, Column::B2, 3.0),
            (250.0, Column::B1, 0.2),
            (250.0, Column::B4, 0.4),
            (1000.0, Column::B1, 1.5),
            (60.0, Column::B3, 1.5),
            (12.0, Column::A5, 0.13),
            (24.0, Column::A6, 0.25),
            (15.0, Column::B2, 0.1),
            (15.000001, Column::B1, 0.05),
            (30.000001, Column::B2, 0.6),
        ] {
            let (got, _) = spacing_mm(volts, col);
            assert!((got - want).abs() < 1e-12, "{col:?} at {volts} V: {got}, want {want}");
        }
        assert!(spacing_mm(-12.0, Column::B2).0 == 0.1, "a magnitude");
    }

    /// B2 and B3 agree up to 30 V, so a board's altitude matters only above it.
    #[test]
    fn altitude_matters_only_above_30_volts() {
        for v in [1.0, 15.0, 30.0] {
            assert_eq!(spacing_mm(v, Column::B2).0, spacing_mm(v, Column::B3).0);
        }
        assert_ne!(spacing_mm(60.0, Column::B2).0, spacing_mm(60.0, Column::B3).0);
    }
}

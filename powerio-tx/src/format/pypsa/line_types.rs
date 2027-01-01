//! PyPSA line types: series impedance and capacitance per kilometer.

use super::CsvRow;

/// `pypsa/data/standard_types/line_types.csv` of PyPSA 1.2.4, byte exact (MIT,
/// PyPSA Contributors). PyPSA puts these types in every network, and its
/// exporter leaves them out of the folder.
pub(super) const STANDARD_TYPES: &str = include_str!("line_types.csv");

/// One circuit of a line type, per kilometer.
pub(super) struct LineType {
    r_ohm: f64,
    x_ohm: f64,
    b_siemens: f64,
}

impl LineType {
    /// A missing column is PyPSA's default: 50 Hz, and zero for the rest.
    pub(super) fn read(row: &CsvRow) -> Self {
        let omega = std::f64::consts::TAU * row.f("f_nom").unwrap_or(50.0);
        LineType {
            r_ohm: row.f("r_per_length").unwrap_or(0.0),
            x_ohm: row.f("x_per_length").unwrap_or(0.0),
            b_siemens: omega * row.f("c_per_length").unwrap_or(0.0) * 1e-9,
        }
    }

    /// Series resistance and reactance (ohm) and susceptance (siemens) of
    /// `circuits` parallel circuits, as PyPSA's `apply_line_types`.
    pub(super) fn line(&self, length_km: f64, circuits: f64) -> [f64; 3] {
        [
            self.r_ohm * length_km / circuits,
            self.x_ohm * length_km / circuits,
            self.b_siemens * length_km * circuits,
        ]
    }
}

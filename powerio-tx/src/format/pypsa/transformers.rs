//! PyPSA transformers: their types, the T model and the tap side.

use num_complex::Complex64;

use super::CsvRow;

/// `pypsa/data/standard_types/transformer_types.csv` of PyPSA 1.2.4, byte
/// exact (MIT, PyPSA Contributors).
pub(super) const STANDARD_TYPES: &str = include_str!("transformer_types.csv");

/// A transformer as its PyPSA row or its type states it. Impedance and shunt
/// are per unit on `s_nom`.
pub(super) struct Transformer {
    impedance: Complex64,
    shunt: Complex64,
    pub(super) s_nom: f64,
    tap_ratio: f64,
    tap_side: f64,
    phase_shift: f64,
}

/// One transformer of a type, and the steps of its tap changer.
pub(super) struct TransformerType {
    unit: Transformer,
    tap_neutral: f64,
    tap_step_percent: f64,
}

impl TransformerType {
    /// PyPSA's `apply_transformer_types`, without the tap position and the
    /// number of transformers. A missing column is PyPSA's default of zero.
    pub(super) fn read(row: &CsvRow) -> Self {
        let value = |key| row.f(key).unwrap_or(0.0);
        let s_nom = value("s_nom");
        let r = value("vscr") / 100.0;
        let x = ((value("vsc") / 100.0).powi(2) - r * r).sqrt();
        let g = value("pfe") / (1000.0 * s_nom);
        // Some standard types state a no load current below their iron losses.
        let b = -((value("i0") / 100.0).powi(2) - g * g).max(0.0).sqrt();
        TransformerType {
            unit: Transformer {
                impedance: Complex64::new(r, x),
                shunt: Complex64::new(g, b),
                s_nom,
                tap_ratio: 1.0,
                tap_side: value("tap_side"),
                phase_shift: value("phase_shift"),
            },
            tap_neutral: value("tap_neutral"),
            tap_step_percent: value("tap_step"),
        }
    }

    /// Rated power in MVA. PyPSA does not multiply it by `num_parallel`.
    pub(super) const fn s_nom(&self) -> f64 {
        self.unit.s_nom
    }

    /// `units` parallel transformers of this type at the row's tap position.
    pub(super) fn transformer(&self, row: &CsvRow, units: f64) -> Transformer {
        let steps = row.f("tap_position").unwrap_or(0.0) - self.tap_neutral;
        Transformer {
            impedance: self.unit.impedance / units,
            shunt: self.unit.shunt * units,
            tap_ratio: 1.0 + steps * self.tap_step_percent / 100.0,
            ..self.unit
        }
    }
}

/// The pi model of a transformer, per unit on its `s_nom`, with the tap at bus0.
pub(super) struct TransformerPi {
    pub(super) impedance: Complex64,
    /// Half of it stands at each end.
    pub(super) shunt: Complex64,
    pub(super) tap: f64,
    pub(super) shift: f64,
}

impl Transformer {
    pub(super) fn stated(row: &CsvRow) -> Self {
        let value = |key| row.f(key).unwrap_or(0.0);
        Transformer {
            impedance: Complex64::new(value("r"), value("x")),
            shunt: Complex64::new(value("g"), value("b")),
            s_nom: value("s_nom"),
            tap_ratio: row.f("tap_ratio").unwrap_or(1.0),
            tap_side: value("tap_side"),
            phase_shift: value("phase_shift"),
        }
    }

    /// Whether the row states a value other than PyPSA's default that differs
    /// from this transformer, which comes from a type.
    pub(super) fn overrides(&self, row: &CsvRow) -> bool {
        [
            ("r", 0.0, self.impedance.re),
            ("x", 0.0, self.impedance.im),
            ("g", 0.0, self.shunt.re),
            ("b", 0.0, self.shunt.im),
            ("s_nom", 0.0, self.s_nom),
            ("tap_ratio", 1.0, self.tap_ratio),
            ("tap_side", 0.0, self.tap_side),
            ("phase_shift", 0.0, self.phase_shift),
        ]
        .into_iter()
        .any(|(key, default, typed)| {
            row.f(key).is_some_and(|stated| {
                super::differs(stated, default) && super::differs(stated, typed)
            })
        })
    }

    /// The branch that PyPSA's `calculate_Y` builds.
    pub(super) fn pi(&self, row: &CsvRow) -> TransformerPi {
        let (mut impedance, mut shunt) = (self.impedance, self.shunt);
        // PyPSA's default model has the shunt in the middle of the impedance.
        if row.get("model").is_none_or(|model| model == "t") {
            let factor = 1.0 + impedance * shunt / 4.0;
            impedance *= factor;
            shunt /= factor;
        }
        // A branch has its tap at bus0. A tap at bus1 is the inverse ratio at
        // bus0, with the impedance seen from the other side of the tap.
        let mut tap = self.tap_ratio;
        if self.tap_side != 0.0 && tap != 0.0 {
            impedance *= tap * tap;
            shunt /= tap * tap;
            tap = tap.recip();
        }
        TransformerPi {
            impedance,
            shunt,
            tap,
            shift: self.phase_shift,
        }
    }
}

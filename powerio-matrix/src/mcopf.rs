//! Solver-independent preparation for multiconductor rectangular IVR OPF.
//!
//! All currents are retained, including at exact zero series impedance. No
//! admittance inversion, neutral reduction, or switch contraction takes place.
//! Canonical instance inputs use SI; coefficients use explicitly chosen bases.
//! This is an exact AC IVR preparation profile, not a network validity test or a
//! solver. Rejection of an ideal cycle, initial point, or angle window indicates
//! a profile limitation, not electrical infeasibility. See the MC IVR guide for
//! supported equipment and the downstream expression/derivative boundary.
use crate::diagnostics::{Diagnostic, codes};
use powerio_core::Error;
use powerio_dist::{Configuration, DistLoadVoltageModel, MulticonductorNetwork};
use powerio_prob::{ConstraintSelection, McAcOpfInstance, ObjectiveTerm};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod inverter;
mod starts;
mod transformer;
pub use transformer::{
    McOpfComplexRow, McOpfTransformer, McOpfTransformerCoil, McOpfTransformerPort,
};

type Positions = BTreeMap<(String, String), usize>;
type CoilPairs = Vec<(usize, Option<usize>)>;
type Result<T> = std::result::Result<T, Error>;

/// What preparation does with a voltage-bounded load law.
///
/// The IVR power-law terms cannot represent the low-voltage transitions,
/// high-voltage continuation and dropout of a bounded ZIP law, so the default
/// refuses it. Ordinary OpenDSS loads with `model=1` or `model=5` read as such
/// a law.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BoundedLoadLawPolicy {
    /// Refuse the load with an unsupported-equipment error.
    #[default]
    Refuse,
    /// Replace the law by its nominal (middle-band) law and record one
    /// [`McOpfLoadLawProjection`] per load. This is an approximation of the
    /// source model, chosen by the caller.
    ProjectToNominal,
}

/// Explicit system bases; no physical bound is inferred from these values.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McAcOpfAssemblyOptions {
    /// Voltage base in volts, shared by terminal and coil voltages.
    pub voltage_base_v: f64,
    /// Power base in VA per coil; I_base = S_base / V_base.
    pub power_base_va: f64,
    /// Handling of voltage-bounded load laws. Refused unless the caller opts
    /// in to the nominal projection.
    #[serde(default)]
    pub bounded_load_laws: BoundedLoadLawPolicy,
}
impl McAcOpfAssemblyOptions {
    /// Choose voltage (V) and power (VA) bases. The preparation builder validates
    /// that both and their derived current/impedance bases are finite and positive.
    #[must_use]
    pub const fn new(voltage_base_v: f64, power_base_va: f64) -> Self {
        Self {
            voltage_base_v,
            power_base_va,
            bounded_load_laws: BoundedLoadLawPolicy::Refuse,
        }
    }
    /// Choose how voltage-bounded load laws are handled.
    #[must_use]
    pub const fn with_bounded_load_laws(mut self, policy: BoundedLoadLawPolicy) -> Self {
        self.bounded_load_laws = policy;
        self
    }
}
impl Default for McAcOpfAssemblyOptions {
    fn default() -> Self {
        Self {
            voltage_base_v: 230.0,
            power_base_va: 1000.0,
            bounded_load_laws: BoundedLoadLawPolicy::Refuse,
        }
    }
}
/// A source terminal in canonical bus/terminal order.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfTerminal {
    /// Canonical bus name.
    pub bus: String,
    /// Canonical terminal label within the bus.
    pub terminal: String,
    /// True for an explicit physical ground.
    pub grounded: bool,
    /// Prescribed rectangular `[real, imaginary]` voltage in per unit, when fixed.
    pub fixed: Option<[f64; 2]>,
    /// Rectangular per-unit voltage seed; not an additional physical reference.
    pub start: [f64; 2],
}
/// A magnitude bound on a difference of terminal voltages, in per unit.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfVoltageLimit {
    /// Stable diagnostic identity derived from the source limit.
    pub identity: String,
    /// Index into preparation.terminals for ordinary voltage differences.
    pub positive: usize,
    /// Return terminal index, or physical ground when absent.
    pub negative: Option<usize>,
    /// Optional per-unit magnitude lower bound, not squared.
    pub lower: Option<f64>,
    /// Optional per-unit magnitude upper bound, not squared.
    pub upper: Option<f64>,
    /// For sequence limits: (terminal index, complex coefficient) of the measured voltage; empty for ordinary differences.
    pub combination: Vec<(usize, [f64; 2])>,
}
/// A cap on the voltage unbalance factor of a three-phase bus: the magnitude
/// of the negative sequence voltage over that of the positive sequence one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfUnbalanceLimit {
    /// Stable diagnostic identity derived from the source limit.
    pub identity: String,
    /// (terminal index, complex coefficient) of the negative sequence voltage.
    pub negative: Vec<(usize, [f64; 2])>,
    /// (terminal index, complex coefficient) of the positive sequence voltage.
    pub positive: Vec<(usize, [f64; 2])>,
    /// Largest ratio of the two magnitudes, dimensionless and nonnegative.
    pub upper: f64,
}
/// Centered angle of `V[first] * conj(V[second])`, in radians.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfAngleLimit {
    /// Source limit identity.
    pub identity: String,
    /// First index into preparation.terminals.
    pub first: usize,
    /// Second index into preparation.terminals.
    pub second: usize,
    /// Reference rotation in radians subtracted from the measured angle.
    pub offset: f64,
    /// Lower bound after reference rotation, radians.
    pub lower: f64,
    /// Upper bound after reference rotation, radians.
    pub upper: f64,
}
/// A line or ideal switch, with dense *local* conductor matrices.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfBranch {
    /// Source kind and name (`line:name` or `switch:name`).
    pub identity: String,
    /// From-terminal global indices, in local conductor order.
    pub from: Vec<usize>,
    /// To-terminal global indices paired with from.
    pub to: Vec<usize>,
    /// Local square series resistance matrix divided by Z_base.
    pub r: Vec<Vec<f64>>,
    /// Local square series reactance matrix divided by Z_base.
    pub x: Vec<Vec<f64>>,
    /// Local square from-end conductance matrix multiplied by Z_base.
    pub g_from: Vec<Vec<f64>>,
    /// Local square from-end susceptance matrix multiplied by Z_base.
    pub b_from: Vec<Vec<f64>>,
    /// Local square to-end conductance matrix multiplied by Z_base.
    pub g_to: Vec<Vec<f64>>,
    /// Local square to-end susceptance matrix multiplied by Z_base.
    pub b_to: Vec<Vec<f64>>,
    /// Optional current magnitude cap per conductor, per unit.
    pub current_max: Vec<Option<f64>>,
    /// Optional apparent-power cap per conductor, per unit.
    pub apparent_max: Vec<Option<f64>>,
    /// Open contacts carry no series current.
    pub open: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfShunt {
    /// Source shunt or synthesized capacitor/grounding identity.
    pub identity: String,
    /// Global terminal indices defining the local matrix axis.
    pub terminals: Vec<usize>,
    /// Local square conductance matrix multiplied by Z_base.
    pub g: Vec<Vec<f64>>,
    /// Local square susceptance matrix multiplied by Z_base.
    pub b: Vec<Vec<f64>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
/// Distinguishes demand (positive consumption) from injection device tables.
#[non_exhaustive]
pub enum McOpfDeviceKind {
    Load,
    Generator,
    Ibr,
    Source,
}
/// A sum of voltage power laws: coefficient times (|U|/nominal)^exponent.
/// Coefficients are per-unit power; exponents are dimensionless.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfLoadLaw {
    /// Coil nominal voltage divided by V_base.
    pub nominal: f64,
    /// Active then reactive terms; each `[coefficient, exponent]` contributes coefficient * (|U| / nominal)^exponent in per-unit power.
    pub terms: [Vec<[f64; 2]>; 2],
}
impl McOpfLoadLaw {
    /// A law of active then reactive `[coefficient, exponent]` terms at the
    /// per unit coil nominal voltage `nominal`.
    #[must_use]
    pub fn new(nominal: f64, terms: [Vec<[f64; 2]>; 2]) -> Self {
        Self { nominal, terms }
    }

    /// The law's per unit active and reactive power at the per unit voltage
    /// magnitude `voltage` (on `V_base`), each with its derivative with
    /// respect to `voltage`: the terms summed by the one power law term
    /// evaluation ([`powerio_core::electrical::calc_voltage_power_term`]) at
    /// the ratio `voltage / nominal`.
    #[must_use]
    pub fn calc_power(&self, voltage: f64) -> [(f64, f64); 2] {
        let ratio = voltage / self.nominal;
        self.terms.each_ref().map(|terms| {
            let (value, slope) = powerio_core::electrical::calc_voltage_power_terms(terms, ratio);
            (value, slope / self.nominal)
        })
    }

    /// The constant admittance of a law whose every term has exponent two
    /// (pure constant impedance), per unit: `conj(Σ P + j Σ Q) / nominal²`
    /// ([`powerio_dist::calc_load_nominal_admittance`]), so
    /// the coil current is `Y U` at every voltage, zero included. `None`
    /// when any term has another exponent.
    #[must_use]
    #[allow(clippy::float_cmp)] // the impedance exponent is an exact spelling
    pub fn calc_impedance_admittance(&self) -> Option<num_complex::Complex64> {
        if !self.terms.iter().flatten().all(|t| t[1] == 2.0) {
            return None;
        }
        let [active, reactive] = self
            .terms
            .each_ref()
            .map(|terms| terms.iter().map(|t| t[0]).sum::<f64>());
        Some(powerio_dist::calc_load_nominal_admittance(
            num_complex::Complex64::new(active, reactive),
            self.nominal,
        ))
    }
}

/// The softplus width of a prepared droop curve as a share of its mean knot
/// voltage: `epsilon = MC_OPF_DROOP_SMOOTHING · mean(knots)`, so a knot moved
/// by `dk` widens every corner by `MC_OPF_DROOP_SMOOTHING · dk / n`. The one
/// smoothing rule: the preparation sets it and the curve's parameter
/// sensitivities differentiate it.
pub const MC_OPF_DROOP_SMOOTHING: f64 = 2e-3;

/// Smooth clipped piecewise-linear controller, with SI-derived per-unit knots.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfDroop {
    /// Voltage-difference terminal pairs; None means physical ground. Multiple pairs use averaged magnitudes.
    pub monitors: Vec<(usize, Option<usize>)>,
    /// Strictly increasing voltage knots divided by V_base.
    pub knots: Vec<f64>,
    /// Control power at each knot, divided by S_base.
    pub values: Vec<f64>,
    /// Positive softplus smoothing width in per-unit voltage.
    pub epsilon: f64,
}
/// The value and slope of a smoothed droop curve, and the response of both
/// to a parameter direction ([`McOpfDroop::calc_parameter_derivative`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct McOpfDroopValue {
    /// The control power, per unit.
    pub value: f64,
    /// Its derivative with respect to the monitored voltage, per unit.
    pub slope: f64,
}

/// `[softplus(z), sigmoid(z), sigmoid'(z), softplus(z) − z sigmoid(z)]`,
/// in the entropy form that neither cancels nor overflows when saturated.
fn smooth_hinge(z: f64) -> [f64; 4] {
    let e = (-z.abs()).exp();
    let sigma = if z >= 0.0 {
        1.0 / (1.0 + e)
    } else {
        e / (1.0 + e)
    };
    [
        z.max(0.0) + e.ln_1p(),
        sigma,
        e / (1.0 + e).powi(2),
        e.ln_1p() + z.abs() * e / (1.0 + e),
    ]
}

/// One softplus corner of a droop curve: it adds
/// `coefficient · width · softplus((v − knot) / width)` to the control power
/// at the monitored voltage `v` ([`McOpfDroopTerms`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct McOpfDroopHinge {
    /// The signed slope change at the knot, per unit power per unit
    /// voltage: `+sⱼ` at a segment's lower knot, `−sⱼ` at its upper knot.
    pub coefficient: f64,
    /// The knot, per unit voltage.
    pub knot: f64,
    /// The softplus width `ε`, per unit voltage.
    pub width: f64,
}

/// A droop curve as a sum: `constant + Σ hinges`
/// ([`McOpfDroop::calc_terms`]). A segment of zero slope adds no hinge.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct McOpfDroopTerms {
    /// The control power at the lowest knot and below, per unit.
    pub constant: f64,
    /// The corners, two per segment of nonzero slope, lower knot first.
    pub hinges: Vec<McOpfDroopHinge>,
}

impl McOpfDroop {
    /// The curve's terms, the one statement of the smoothed piecewise linear
    /// curve: [`calc_control`](Self::calc_control) sums them and a symbolic
    /// model builds its expression from them.
    #[must_use]
    #[allow(clippy::float_cmp)] // a flat segment has an exactly zero slope
    pub fn calc_terms(&self) -> McOpfDroopTerms {
        let mut hinges = Vec::new();
        for j in 0..self.knots.len().saturating_sub(1) {
            let slope = (self.values[j + 1] - self.values[j]) / (self.knots[j + 1] - self.knots[j]);
            if slope == 0.0 {
                continue;
            }
            for (k, sign) in [(j, 1.0), (j + 1, -1.0)] {
                hinges.push(McOpfDroopHinge {
                    coefficient: sign * slope,
                    knot: self.knots[k],
                    width: self.epsilon,
                });
            }
        }
        McOpfDroopTerms {
            constant: self.values[0],
            hinges,
        }
    }

    /// The mean monitored voltage magnitude: `|V_p − V_n|` over the monitor
    /// pairs (`V_n = 0` for ground), averaged, from per unit terminal
    /// voltages indexed like the preparation's terminals.
    #[must_use]
    pub fn calc_monitored_voltage(&self, voltage: &[num_complex::Complex64]) -> f64 {
        let total: f64 = self
            .monitors
            .iter()
            .map(|&(p, n)| {
                (voltage[p] - n.map_or(num_complex::Complex64::new(0.0, 0.0), |n| voltage[n]))
                    .norm()
            })
            .sum();
        total / self.monitors.len() as f64
    }

    /// The curve's control power at the monitored voltage `voltage` and its
    /// slope: the piecewise linear curve through `(knots, values)` with each
    /// corner smoothed by a softplus of width `epsilon`,
    ///
    /// ```text
    /// c(v) = values₀ + Σⱼ sⱼ ε (softplus((v − kⱼ)/ε) − softplus((v − kⱼ₊₁)/ε)),
    /// sⱼ = (valuesⱼ₊₁ − valuesⱼ) / (kⱼ₊₁ − kⱼ).
    /// ```
    ///
    /// The one droop evaluation: the OPF residual, its validation and its
    /// parameter sensitivities read it.
    #[must_use]
    pub fn calc_control(&self, voltage: f64) -> McOpfDroopValue {
        let terms = self.calc_terms();
        let mut value = terms.constant;
        let mut slope = 0.0;
        for hinge in &terms.hinges {
            let [softplus, sigmoid, ..] = smooth_hinge((voltage - hinge.knot) / hinge.width);
            value += hinge.coefficient * hinge.width * softplus;
            slope += hinge.coefficient * sigmoid;
        }
        McOpfDroopValue { value, slope }
    }

    /// The directional derivative of [`calc_control`](Self::calc_control)
    /// along a change `(d_knots, d_values, d_epsilon)` of the curve's
    /// parameters, at a fixed monitored voltage: the change of the control
    /// power (`value`) and of its voltage slope (`slope`).
    ///
    /// # Panics
    /// When `d_knots` or `d_values` is shorter than the curve.
    #[must_use]
    pub fn calc_parameter_derivative(
        &self,
        voltage: f64,
        d_knots: &[f64],
        d_values: &[f64],
        d_epsilon: f64,
    ) -> McOpfDroopValue {
        let (knots, values, epsilon) = (&self.knots, &self.values, self.epsilon);
        let mut value = d_values[0];
        let mut slope = 0.0;
        for j in 0..knots.len().saturating_sub(1) {
            let width = knots[j + 1] - knots[j];
            let s = (values[j + 1] - values[j]) / width;
            let ds = (d_values[j + 1] - d_values[j] - s * (d_knots[j + 1] - d_knots[j])) / width;
            let z = [
                (voltage - knots[j]) / epsilon,
                (voltage - knots[j + 1]) / epsilon,
            ];
            let [a, b] = z.map(smooth_hinge);
            let hinge = epsilon * (a[0] - b[0]);
            let dh = d_epsilon * (a[3] - b[3]) - d_knots[j] * a[1] + d_knots[j + 1] * b[1];
            let dz = [
                (-d_knots[j] - z[0] * d_epsilon) / epsilon,
                (-d_knots[j + 1] - z[1] * d_epsilon) / epsilon,
            ];
            value += ds * hinge + s * dh;
            slope += ds * (a[1] - b[1]) + s * (a[2] * dz[0] - b[2] * dz[1]);
        }
        McOpfDroopValue { value, slope }
    }
}

/// One two-terminal coil; a missing negative terminal means physical ground.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfCoil {
    /// Positive global terminal index; current points from positive to negative.
    pub positive: usize,
    /// Negative global terminal index, or physical ground.
    pub negative: Option<usize>,
    /// Fixed `[P,Q]` per-unit power: consumption for loads, injection otherwise.
    pub prescribed: Option<[f64; 2]>,
    /// Voltage-dependent demand, normalized to its physical coil voltage.
    pub load_law: Option<McOpfLoadLaw>,
    /// Legacy signed Q/P ratio. Prefer `power_factor_coefficients` for assembly.
    /// None also means the ratio is not representable, when bounded coefficients
    /// are present. Do not use this field to detect whether PF control is active.
    pub reactive_slope: Option<f64>,
    /// Bounded `[a,b]` for fixed PF: `a * P + b * Q = 0`, where
    /// `a = sqrt((1 - |pf|) * (1 + |pf|))` and `b = -pf`. PF follows OpenDSS
    /// and BMOPF by sign: `pf > 0` gives `Q/P = +tan(acos |pf|)`, Q with
    /// the same sign as P; `pf < 0` the opposite sign.
    /// Coefficients retain tiny nonzero PF without trigonometric cancellation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_factor_coefficients: Option<[f64; 2]>,
    /// Reactive injection as a smoothed function of monitored voltage.
    pub volt_var: Option<McOpfDroop>,
    /// Active injection as a smoothed function of monitored voltage.
    pub volt_watt: Option<McOpfDroop>,
    /// Optional active injection lower bound in per unit.
    pub p_min: Option<f64>,
    /// Optional active injection upper bound in per unit.
    pub p_max: Option<f64>,
    /// Optional reactive injection lower bound in per unit.
    pub q_min: Option<f64>,
    /// Optional reactive injection upper bound in per unit.
    pub q_max: Option<f64>,
    /// Optional coil current magnitude cap in per unit.
    pub current_max: Option<f64>,
    /// Optional coil apparent-power cap in per unit.
    pub apparent_max: Option<f64>,
    /// Currency/hour per per-unit active injection (same sign for sources).
    pub cost: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfDevice {
    /// Original device name.
    pub identity: String,
    /// Source table and injection/consumption convention.
    pub kind: McOpfDeviceKind,
    /// Zero-based row in the canonical table identified by kind.
    pub source_row: usize,
    /// Original terminal-map order, including neutral, for result projection.
    pub terminals: Vec<usize>,
    /// Connection-defined coil order, distinct from terminal order.
    pub coils: Vec<McOpfCoil>,
    /// Optional magnitude cap on the return current sum, per unit.
    pub neutral_current_max: Option<f64>,
    /// Optional bounds on the sum of coil active injections, per unit, including isolated DC-link balance.
    pub net_active_bounds: Option<[f64; 2]>,
}
/// Canonical IVR coefficients. These contain no optimizer or expression types.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McAcOpfPreparation {
    /// Explicit physical bases used throughout this record.
    pub bases: McAcOpfAssemblyOptions,
    /// Global voltage axis in canonical bus and terminal storage order.
    pub terminals: Vec<McOpfTerminal>,
    /// Selected magnitude and sequence bounds.
    pub voltage_limits: Vec<McOpfVoltageLimit>,
    /// Selected supported angle windows.
    pub angle_limits: Vec<McOpfAngleLimit>,
    /// Conductor-current branch descriptors.
    pub branches: Vec<McOpfBranch>,
    /// Terminal admittance descriptors.
    pub shunts: Vec<McOpfShunt>,
    /// Loads, generators, IBRs and ideal-source injection descriptors.
    pub devices: Vec<McOpfDevice>,
    /// Winding-current descriptors with their own local current axes.
    pub transformers: Vec<McOpfTransformer>,
    /// Loads whose bounded law was projected to its nominal law under
    /// [`BoundedLoadLawPolicy::ProjectToNominal`]; empty by default.
    #[serde(default)]
    pub load_law_projections: Vec<McOpfLoadLawProjection>,
}
/// IVR preparation for consumers that enforce the voltage unbalance factor.
/// Both fields must participate in solving and checking the same instance.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[non_exhaustive]
#[must_use]
pub struct McAcOpfPreparationWithUnbalance {
    /// Rectangular voltage and current coefficients, including ordinary voltage limits.
    pub preparation: McAcOpfPreparation,
    /// Additional selected voltage unbalance factor caps, indexed on the same terminals.
    pub unbalance_limits: Vec<McOpfUnbalanceLimit>,
}
/// One load whose voltage-bounded law was replaced by its nominal law.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McOpfLoadLawProjection {
    /// Source load name.
    pub load: String,
    /// Tag of the source law (`bounded_zip`, `bounded_exponential` or `bounded_constant_power`).
    pub source_model: String,
    /// Tag of the nominal law the preparation used.
    pub projected_model: String,
}
impl McAcOpfPreparation {
    /// One warning per load whose bounded law was projected to its nominal law.
    #[must_use]
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.load_law_projections
            .iter()
            .map(|projection| {
                Diagnostic::of(
                    &codes::BUILD_MC_OPF_LOAD_LAW_PROJECTED,
                    format!(
                        "load `{}`: {} law projected to its nominal {} law; low-voltage transitions, high-voltage continuation and dropout are not modeled",
                        projection.load, projection.source_model, projection.projected_model
                    ),
                )
            })
            .collect()
    }
}
fn invalid(owner: &str, message: impl std::fmt::Display) -> Error {
    Error::new(&codes::BUILD_MC_OPF_INVALID, format!("{owner}: {message}"))
}
fn unsupported(owner: &str, message: impl std::fmt::Display) -> Error {
    Error::new(
        &codes::BUILD_MULTI_PHYSICS_UNSUPPORTED,
        format!("{owner}: {message}"),
    )
}
fn extras(owner: &str, data: &BTreeMap<String, serde_json::Value>, allowed: &[&str]) -> Result<()> {
    for key in data.keys() {
        if !allowed.contains(&key.as_str())
            && !["meta", "provenance", "description"].contains(&key.as_str())
        {
            return Err(unsupported(owner, format!("uninterpreted field `{key}`")));
        }
    }
    Ok(())
}
fn finite(owner: &str, values: &[f64]) -> Result<()> {
    if values.iter().any(|x| !x.is_finite()) {
        return Err(invalid(owner, "nonfinite coefficient"));
    }
    Ok(())
}
fn vector(owner: &str, values: &[f64], n: usize) -> Result<()> {
    if values.len() != n {
        return Err(invalid(
            owner,
            format!("expected {n} entries, got {}", values.len()),
        ));
    }
    finite(owner, values)
}
fn matrix(owner: &str, values: &[Vec<f64>], n: usize, scale: f64) -> Result<Vec<Vec<f64>>> {
    if values.len() != n {
        return Err(invalid(
            owner,
            "matrix row count disagrees with conductor map",
        ));
    }
    values
        .iter()
        .map(|row| {
            vector(owner, row, n)?;
            let scaled: Vec<_> = row.iter().map(|v| v * scale).collect();
            finite(owner, &scaled)?;
            Ok(scaled)
        })
        .collect()
}
fn caps(owner: &str, values: Option<&Vec<f64>>, n: usize, base: f64) -> Result<Vec<Option<f64>>> {
    let Some(v) = values else {
        return Ok(vec![None; n]);
    };
    if v.len() != n {
        return Err(invalid(
            owner,
            "limit count disagrees with physical channels",
        ));
    }
    v.iter()
        .map(|&x| {
            if x.is_nan() || x < 0.0 {
                return Err(invalid(owner, "magnitude cap must be nonnegative"));
            }
            if x == f64::INFINITY {
                return Ok(None);
            }
            let y = x / base;
            if !y.is_finite()
                || (x > 0.0 && (y * y == 0.0 || !(1.0 / (y * y)).is_finite()))
                || !(y * y).is_finite()
            {
                return Err(invalid(
                    owner,
                    "magnitude cap cannot be represented on the selected base",
                ));
            }
            Ok(Some(y))
        })
        .collect()
}
fn bounds(owner: &str, values: Option<&Vec<f64>>, n: usize, base: f64) -> Result<Vec<Option<f64>>> {
    let Some(v) = values else {
        return Ok(vec![None; n]);
    };
    vector(owner, v, n)?;
    v.iter()
        .map(|&x| {
            let y = x / base;
            finite(owner, &[y])?;
            Ok(Some(y))
        })
        .collect()
}
fn selection(selection: &ConstraintSelection, known: &[String], family: &str) -> Result<()> {
    match selection {
        ConstraintSelection::All | ConstraintSelection::None => Ok(()),
        ConstraintSelection::Only(ids) => {
            for id in ids {
                if !known.contains(id) {
                    return Err(invalid(family, format!("unknown selected identity `{id}`")));
                }
            }
            Ok(())
        }
        _ => Err(unsupported(family, "unknown constraint selection")),
    }
}
fn unique(family: &str, names: impl Iterator<Item = String>) -> Result<()> {
    let mut seen = BTreeSet::new();
    for name in names {
        if name.is_empty() || !seen.insert(name.clone()) {
            return Err(invalid(
                family,
                format!("empty or duplicate identity `{name}`"),
            ));
        }
    }
    Ok(())
}
/// Prepare the AC multiconductor IVR profile without creating solver expressions.
///
/// Supports coupled lines, shunts, capacitors, ideal switches/sources, WYE and
/// DELTA loads/generators, voltage-dependent loads, winding-current transformer
/// descriptors (including supported continuous taps), and supported IBR controls.
/// SI instance values become coefficients on the explicitly selected bases.
/// No impedance inverse or neutral reduction is performed.
///
/// Voltage selections use bus names; conductor selections use `line:name`,
/// `switch:name`, and `transformer:name`; capability selections use generator
/// names and `ibr:name`. Deselection removes bounds, never device physics.
///
/// Initial points, unreferenced islands, floating source neutrals, ideal conductor
/// cycles/paths between fixed references, and angle windows outside (-pi/2,pi/2)
/// are unsupported by this profile. This is not a claim of infeasibility.
/// This entry point rejects selected `vuf_max` caps. Use
/// [`build_mc_ac_opf_preparation_with_unbalance`] only if the consumer enforces them.
/// The caller owns expression compilation, differentiation and optimization.
///
/// # Examples
///
/// ```rust
/// use powerio_matrix::{McAcOpfAssemblyOptions, build_mc_ac_opf_preparation};
/// use powerio_prob::McAcOpfInstance;
/// # fn example(instance: &McAcOpfInstance) -> Result<(), powerio_core::Error> {
/// let bases = McAcOpfAssemblyOptions::new(230.0, 1000.0);
/// let prepared = build_mc_ac_opf_preparation(instance, &bases)?;
/// // Global voltage indices refer to prepared.terminals, not bus rows.
/// # Ok(())
/// # }
/// ```
///
/// # Errors
/// Invalid shapes/units/identities, unsupported semantic fields or equipment,
/// missing source coverage, and structurally dependent ideal conductor cycles.
pub fn build_mc_ac_opf_preparation(
    instance: &McAcOpfInstance,
    bases: &McAcOpfAssemblyOptions,
) -> Result<McAcOpfPreparation> {
    prepare(instance, bases, None)
}

/// Prepare IVR data for a solver that also enforces each selected BMOPFTools
/// `vuf_max` limit. Enforce `|V_negative|² ≤ upper² |V_positive|²`, including
/// zero caps. Both combinations use the returned preparation's terminal axis.
/// Deselected buses and absent or null caps contribute no row.
///
/// # Errors
/// Returns the same errors as [`build_mc_ac_opf_preparation`] except that
/// selected unbalance caps are accepted on three-phase buses. Malformed
/// values or a capped bus without three phase terminals are invalid.
pub fn build_mc_ac_opf_preparation_with_unbalance(
    instance: &McAcOpfInstance,
    bases: &McAcOpfAssemblyOptions,
) -> Result<McAcOpfPreparationWithUnbalance> {
    let mut unbalance_limits = Vec::new();
    let preparation = prepare(instance, bases, Some(&mut unbalance_limits))?;
    Ok(McAcOpfPreparationWithUnbalance {
        preparation,
        unbalance_limits,
    })
}

fn prepare(
    instance: &McAcOpfInstance,
    bases: &McAcOpfAssemblyOptions,
    unbalance: Option<&mut Vec<McOpfUnbalanceLimit>>,
) -> Result<McAcOpfPreparation> {
    let (vb, sb, ib, zb, cost_weight) = validate_profile(instance, bases)?;
    let net = instance.network();
    let (mut terminals, positions) = prepare_terminals(net)?;
    let ctx = Context {
        net,
        positions: &positions,
    };
    prepare_sources(&ctx, vb, &mut terminals)?;
    validate_selections(instance)?;
    let voltage_limits = prepare_voltage_limits(&ctx, instance, vb, unbalance)?;
    let mut branches = prepare_branches(&ctx, instance, ib, sb, zb)?;
    let mut shunts = prepare_shunts(&ctx, zb)?;
    let mut load_law_projections = Vec::new();
    let mut devices = prepare_loads(
        &ctx,
        sb,
        vb,
        bases.bounded_load_laws,
        &mut load_law_projections,
    )?;
    devices.extend(prepare_generators(&ctx, instance, ib, sb, cost_weight)?);
    devices.extend(inverter::prepare(&ctx, instance, ib, sb, vb, cost_weight)?);
    devices.extend(prepare_source_devices(&ctx, &terminals, sb, cost_weight)?);
    let mut transformers =
        transformer::prepare(&ctx, bases, &mut branches, &mut shunts, &terminals)?;
    for transformer in &mut transformers {
        if !instance
            .constraints()
            .conductor_limits
            .selects(&format!("transformer:{}", transformer.identity))
        {
            for port in &mut transformer.ports {
                port.current_max = None;
                port.apparent_max = None;
            }
        }
    }
    check_ideal_topology(&branches, &terminals)?;
    if transformers.is_empty() {
        check_topology(&branches, &mut terminals)?;
    } else {
        starts::initialize(&branches, &transformers, &mut terminals)?;
    }
    Ok(McAcOpfPreparation {
        bases: *bases,
        terminals,
        voltage_limits,
        angle_limits: prepare_angles(&ctx, instance)?,
        branches,
        shunts,
        devices,
        transformers,
        load_law_projections,
    })
}
fn validate_profile(
    instance: &McAcOpfInstance,
    bases: &McAcOpfAssemblyOptions,
) -> Result<(f64, f64, f64, f64, f64)> {
    let net = instance.network();
    powerio_dist::require_electrical_readiness(net)?;
    powerio_dist::readiness::require_earth_referenced_sources(net)?;
    if !bases.voltage_base_v.is_finite()
        || !bases.power_base_va.is_finite()
        || bases.voltage_base_v <= 0.0
        || bases.power_base_va <= 0.0
    {
        return Err(invalid(
            "bases",
            "voltage and power bases must be finite and positive",
        ));
    }
    let vb = bases.voltage_base_v;
    let sb = bases.power_base_va;
    let ib = sb / vb;
    let zb = vb / ib;
    if !ib.is_finite() || !zb.is_finite() || ib <= 0.0 || zb <= 0.0 {
        return Err(invalid("bases", "derived base is unrepresentable"));
    }
    extras(
        "network",
        net.extras(),
        &["bmopf_terminal_conventions", "bmopf_meta"],
    )?;
    if !net.untyped_objects().is_empty() || !net.commands().is_empty() || !net.options().is_empty()
    {
        return Err(unsupported(
            "network",
            "untyped electrical objects, commands, and options require explicit canonical semantics",
        ));
    }
    if instance.initial_point().is_some() {
        return Err(unsupported(
            "initial_point",
            "initial-point projection is not implemented by this profile",
        ));
    }
    let mut cost_weight = 0.0;
    for term in instance.objective().terms() {
        match term {
            ObjectiveTerm::ActivePowerDispatchCost => cost_weight += 1.0,
            _ => {
                return Err(unsupported(
                    "objective",
                    "only active-power dispatch cost is supported",
                ));
            }
        }
    }
    for (kind, names) in [
        (
            "transformer",
            net.transformers()
                .iter()
                .map(|x| x.name.clone())
                .collect::<Vec<_>>(),
        ),
        (
            "capacitor",
            net.capacitors().iter().map(|x| x.name.clone()).collect(),
        ),
        ("ibr", net.ibrs().iter().map(|x| x.name.clone()).collect()),
        (
            "control_profile",
            net.control_profiles()
                .iter()
                .map(|x| x.name.clone())
                .collect(),
        ),
        (
            "bus",
            net.buses().iter().map(|x| x.id.clone()).collect::<Vec<_>>(),
        ),
        (
            "linecode",
            net.line_codes().iter().map(|x| x.name.clone()).collect(),
        ),
        ("line", net.lines().iter().map(|x| x.name.clone()).collect()),
        (
            "switch",
            net.switches().iter().map(|x| x.name.clone()).collect(),
        ),
        (
            "shunt",
            net.shunts().iter().map(|x| x.name.clone()).collect(),
        ),
        ("load", net.loads().iter().map(|x| x.name.clone()).collect()),
        (
            "generator",
            net.generators().iter().map(|x| x.name.clone()).collect(),
        ),
        (
            "source",
            net.sources().iter().map(|x| x.name.clone()).collect(),
        ),
    ] {
        unique(kind, names.into_iter())?;
    }
    Ok((vb, sb, ib, zb, cost_weight))
}
fn prepare_terminals(net: &MulticonductorNetwork) -> Result<(Vec<McOpfTerminal>, Positions)> {
    let mut terminals = Vec::new();
    let mut positions = BTreeMap::new();
    let conventions = net.terminal_conventions();
    for bus in net.buses() {
        extras(
            &bus.id,
            &bus.extras,
            &["va_diff_min", "va_diff_max", "va_nom", "vuf_max"],
        )?;
        if bus.terminals.is_empty() {
            return Err(invalid(&bus.id, "no terminals"));
        }
        unique(&bus.id, bus.terminals.iter().cloned())?;
        for grounded in &bus.grounded {
            if !bus.terminals.contains(grounded) {
                return Err(invalid(&bus.id, "unknown grounded terminal"));
            }
        }
        let phases = bus.phase_indices(conventions);
        for (k, t) in bus.terminals.iter().enumerate() {
            // Earth by the one terminal classification, or grounded at the bus.
            let grounded = bus.terminal_role(t, conventions) == powerio_dist::TerminalRole::Earth
                || bus.grounded.contains(t);
            let angle = phases.iter().position(|p| *p == k).map_or(0.0, |p| {
                powerio_dist::sequence::calc_balanced_phase_angle(p, 3)
            });
            let start = if grounded || !phases.contains(&k) {
                [0.0, 0.0]
            } else {
                [angle.cos(), angle.sin()]
            };
            positions.insert((bus.id.clone(), t.clone()), terminals.len());
            terminals.push(McOpfTerminal {
                bus: bus.id.clone(),
                terminal: t.clone(),
                grounded,
                fixed: grounded.then_some([0.0, 0.0]),
                start,
            });
        }
    }
    Ok((terminals, positions))
}
struct Context<'a> {
    net: &'a MulticonductorNetwork,
    positions: &'a Positions,
}
impl Context<'_> {
    fn resolve(&self, owner: &str, bus: &str, map: &[String]) -> Result<Vec<usize>> {
        unique(owner, map.iter().cloned())?;
        if map.is_empty() {
            return Err(invalid(owner, "empty terminal map"));
        }
        map.iter()
            .map(|t| {
                self.positions
                    .get(&(bus.to_owned(), t.clone()))
                    .copied()
                    .ok_or_else(|| invalid(owner, format!("unknown terminal {bus}:{t}")))
            })
            .collect()
    }
    /// A DELTA edge joins phases: grounding a phase does not change its role,
    /// so the declared terminal conventions decide, not voltage or names.
    fn require_phase_terminals(&self, name: &str, bus_id: &str, tm: &[String]) -> Result<()> {
        let bus = self
            .net
            .bus(bus_id)
            .ok_or_else(|| invalid(name, "unknown bus"))?;
        let phases: Vec<&str> = bus
            .phase_indices(self.net.terminal_conventions())
            .into_iter()
            .map(|i| bus.terminals[i].as_str())
            .collect();
        if let Some(t) = tm.iter().find(|t| !phases.contains(&t.as_str())) {
            return Err(invalid(
                name,
                format!("delta requires phase terminals; {bus_id}:{t} is neutral or earth"),
            ));
        }
        Ok(())
    }
    /// The coils of a WYE, DELTA or single phase connection over global
    /// terminals: the one connection rule
    /// ([`powerio_dist::calc_element_connection`]).
    fn coils(
        &self,
        name: &str,
        bus_id: &str,
        tm: &[String],
        config: Configuration,
    ) -> Result<(Vec<usize>, CoilPairs)> {
        let ids = self.resolve(name, bus_id, tm)?;
        match config {
            Configuration::Delta => {
                self.require_phase_terminals(name, bus_id, tm)?;
                if !matches!(ids.len(), 2 | 3) {
                    return Err(invalid(name, "delta requires two or three terminals"));
                }
            }
            Configuration::SinglePhase if ids.len() != 2 => {
                return Err(invalid(name, "single-phase requires two terminals"));
            }
            Configuration::Wye | Configuration::SinglePhase => {}
            _ => return Err(unsupported(name, "unknown configuration")),
        }
        let coils: CoilPairs =
            powerio_dist::calc_element_connection(self.net, bus_id, tm, config, None)
                .map_err(|reason| invalid(name, reason))?
                .iter()
                .map(|coil| (ids[coil.from], coil.to.map(|to| ids[to])))
                .collect();
        if coils.is_empty() {
            return Err(invalid(name, "no coils"));
        }
        Ok((ids, coils))
    }
}
fn prepare_sources(ctx: &Context<'_>, vb: f64, terminals: &mut [McOpfTerminal]) -> Result<()> {
    let net = ctx.net;
    let resolve = |owner: &str, bus: &str, map: &[String]| ctx.resolve(owner, bus, map);
    let mut source_owners = BTreeSet::new();
    for src in net.sources() {
        extras(&src.name, &src.extras, &[])?;
        let ids = resolve(&src.name, &src.bus, &src.terminal_map)?;
        let bus = net
            .bus(&src.bus)
            .ok_or_else(|| invalid(&src.name, "unknown source bus"))?;
        let phases = bus.phase_indices(net.terminal_conventions());
        for (k, terminal) in bus.terminals.iter().enumerate() {
            if !phases.contains(&k)
                && !terminals[ctx.positions[&(bus.id.clone(), terminal.clone())]].grounded
            {
                return Err(unsupported(
                    &src.name,
                    "source-bus neutral must be explicitly grounded, including when omitted from its map",
                ));
            }
        }
        vector(&src.name, &src.v_magnitude, ids.len())?;
        vector(&src.name, &src.v_angle, ids.len())?;
        for (k, &id) in ids.iter().enumerate() {
            if src.v_magnitude[k] < 0.0 {
                return Err(invalid(&src.name, "negative source magnitude"));
            }
            let value = [
                src.v_magnitude[k] / vb * src.v_angle[k].cos(),
                src.v_magnitude[k] / vb * src.v_angle[k].sin(),
            ];
            finite(&src.name, &value)?;
            if terminals[id].grounded {
                if value != [0.0, 0.0] {
                    return Err(invalid(&src.name, "nonzero grounded reference"));
                }
            } else if !source_owners.insert(id) {
                return Err(unsupported(
                    &src.name,
                    "colocated ideal sources have ambiguous current allocation",
                ));
            }
            terminals[id].fixed = Some(value);
            terminals[id].start = value;
        }
    }
    Ok(())
}
fn validate_selections(instance: &McAcOpfInstance) -> Result<()> {
    let net = instance.network();
    let selected = instance.constraints();
    selection(
        &selected.terminal_voltage_bounds,
        &net.buses().iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
        "voltage",
    )?;
    selection(
        &selected.generator_capability,
        &net.generators()
            .iter()
            .map(|g| g.name.clone())
            .chain(net.ibrs().iter().map(|i| format!("ibr:{}", i.name)))
            .collect::<Vec<_>>(),
        "generator",
    )?;
    let branch_ids: Vec<_> = net
        .lines()
        .iter()
        .map(|l| format!("line:{}", l.name))
        .chain(net.switches().iter().map(|s| format!("switch:{}", s.name)))
        .chain(
            net.transformers()
                .iter()
                .map(|t| format!("transformer:{}", t.name)),
        )
        .collect();
    selection(&selected.conductor_limits, &branch_ids, "conductor")?;
    Ok(())
}
fn prepare_voltage_limits(
    ctx: &Context<'_>,
    instance: &McAcOpfInstance,
    vb: f64,
    mut unbalance: Option<&mut Vec<McOpfUnbalanceLimit>>,
) -> Result<Vec<McOpfVoltageLimit>> {
    let net = ctx.net;
    let positions = ctx.positions;
    let conventions = net.terminal_conventions();
    let selected = instance.constraints();
    let mut voltage_limits = Vec::new();
    for bus in net.buses() {
        let phases = bus.phase_indices(conventions);
        let nonph: Vec<_> = (0..bus.terminals.len())
            .filter(|i| !phases.contains(i))
            .collect();
        if nonph.len() > 1 {
            return Err(unsupported(&bus.id, "multiple nonphase terminals"));
        }
        let neutral = nonph
            .first()
            .map(|i| positions[&(bus.id.clone(), bus.terminals[*i].clone())]);
        if !selected.terminal_voltage_bounds.selects(&bus.id) {
            continue;
        }
        let pglo = bus
            .v_min
            .map(|x| vec![x; phases.len()])
            .or_else(|| bus.v_min_phase.clone());
        let pghi = bus
            .v_max
            .map(|x| vec![x; phases.len()])
            .or_else(|| bus.v_max_phase.clone());
        let pids: Vec<_> = phases
            .iter()
            .map(|i| positions[&(bus.id.clone(), bus.terminals[*i].clone())])
            .collect();
        prepare_sequences(bus, &pids, neutral, vb, &mut voltage_limits)?;
        if let Some(limit) = prepare_unbalance(bus, &pids)? {
            let limits = unbalance.as_mut().ok_or_else(|| {
                unsupported(
                    &bus.id,
                    "vuf_max requires build_mc_ac_opf_preparation_with_unbalance",
                )
            })?;
            limits.push(limit);
        }
        let mut add_limits = |family: &str, pairs, lo, hi| {
            push_voltage_limits(&mut voltage_limits, &bus.id, family, pairs, lo, hi, vb)
        };
        add_limits(
            "ground",
            pids.iter().map(|i| (*i, None)).collect(),
            pglo.as_ref(),
            pghi.as_ref(),
        )?;
        if (bus.vpn_min.is_some() || bus.vpn_max.is_some() || bus.vn_max.is_some())
            && neutral.is_none()
        {
            return Err(invalid(
                &bus.id,
                "neutral-referenced limit without a neutral",
            ));
        }
        add_limits(
            "neutral",
            pids.iter().map(|i| (*i, neutral)).collect(),
            bus.vpn_min.as_ref(),
            bus.vpn_max.as_ref(),
        )?;
        let pairs: Vec<_> = pids
            .iter()
            .enumerate()
            .flat_map(|(i, a)| pids.iter().skip(i + 1).map(move |b| (*a, Some(*b))))
            .collect();
        add_limits("phase", pairs, bus.vpp_min.as_ref(), bus.vpp_max.as_ref())?;
        if let (Some(n), Some(cap)) = (neutral, bus.vn_max) {
            add_limits("neutral_ground", vec![(n, None)], None, Some(&vec![cap]))?;
        }
    }
    Ok(voltage_limits)
}
fn prepare_branches(
    ctx: &Context<'_>,
    instance: &McAcOpfInstance,
    ib: f64,
    sb: f64,
    zb: f64,
) -> Result<Vec<McOpfBranch>> {
    let net = ctx.net;
    let resolve = |owner: &str, bus: &str, map: &[String]| ctx.resolve(owner, bus, map);
    let selected = instance.constraints();
    let mut branches = Vec::new();
    for line in net.lines() {
        extras(&line.name, &line.extras, &["va_diff_min", "va_diff_max"])?;
        let lc = net
            .linecode(&line.linecode)
            .ok_or_else(|| invalid(&line.name, "unknown linecode"))?;
        extras(&lc.name, &lc.extras, &[])?;
        let from = resolve(&line.name, &line.bus_from, &line.terminal_map_from)?;
        let to = resolve(&line.name, &line.bus_to, &line.terminal_map_to)?;
        let n = from.len();
        if to.len() != n || lc.n_conductors != n || !line.length.is_finite() || line.length < 0.0 {
            return Err(invalid(&line.name, "invalid conductor count or length"));
        }
        let identity = format!("line:{}", line.name);
        let active = selected.conductor_limits.selects(&identity);
        branches.push(McOpfBranch {
            identity,
            from,
            to,
            r: matrix(&line.name, &lc.r_series, n, line.length / zb)?,
            x: matrix(&line.name, &lc.x_series, n, line.length / zb)?,
            g_from: matrix(&line.name, &lc.g_from, n, line.length * zb)?,
            b_from: matrix(&line.name, &lc.b_from, n, line.length * zb)?,
            g_to: matrix(&line.name, &lc.g_to, n, line.length * zb)?,
            b_to: matrix(&line.name, &lc.b_to, n, line.length * zb)?,
            current_max: caps(
                &line.name,
                if active {
                    line.i_max.as_ref().or(lc.i_max.as_ref())
                } else {
                    None
                },
                n,
                ib,
            )?,
            apparent_max: caps(
                &line.name,
                if active {
                    line.s_max.as_ref().or(lc.s_max.as_ref())
                } else {
                    None
                },
                n,
                sb,
            )?,
            open: false,
        });
    }
    for sw in net.switches() {
        extras(&sw.name, &sw.extras, &[])?;
        let from = resolve(&sw.name, &sw.bus_from, &sw.terminal_map_from)?;
        let to = resolve(&sw.name, &sw.bus_to, &sw.terminal_map_to)?;
        let n = from.len();
        if to.len() != n {
            return Err(invalid(&sw.name, "switch map lengths differ"));
        }
        let z = vec![vec![0.0; n]; n];
        let identity = format!("switch:{}", sw.name);
        let active = selected.conductor_limits.selects(&identity);
        branches.push(McOpfBranch {
            identity,
            from,
            to,
            r: z.clone(),
            x: z.clone(),
            g_from: z.clone(),
            b_from: z.clone(),
            g_to: z.clone(),
            b_to: z,
            current_max: caps(
                &sw.name,
                if active { sw.i_max.as_ref() } else { None },
                n,
                ib,
            )?,
            apparent_max: vec![None; n],
            open: sw.open,
        });
    }
    Ok(branches)
}
fn prepare_shunts(ctx: &Context<'_>, zb: f64) -> Result<Vec<McOpfShunt>> {
    let net = ctx.net;
    let resolve = |owner: &str, bus: &str, map: &[String]| ctx.resolve(owner, bus, map);
    let mut shunts = Vec::new();
    for sh in net.shunts() {
        extras(&sh.name, &sh.extras, &[])?;
        let ids = resolve(&sh.name, &sh.bus, &sh.terminal_map)?;
        let n = ids.len();
        shunts.push(McOpfShunt {
            identity: sh.name.clone(),
            terminals: ids,
            g: matrix(&sh.name, &sh.g, n, zb)?,
            b: matrix(&sh.name, &sh.b, n, zb)?,
        });
    }
    for cap in net.capacitors() {
        extras(&cap.name, &cap.extras, &[])?;
        let ids = resolve(&cap.name, &cap.bus, &cap.terminal_map)?;
        if cap.configuration == Configuration::Delta {
            ctx.require_phase_terminals(&cap.name, &cap.bus, &cap.terminal_map)?;
        }
        finite(&cap.name, &[cap.q_rated, cap.v_nom])?;
        if cap.q_rated < 0.0 {
            return Err(invalid(
                &cap.name,
                "capacitor requires positive voltage and nonnegative var",
            ));
        }
        // The one capacitor stamp, siemens, written per unit.
        let primitive =
            crate::matrix::multiconductor::calc_capacitor_primitive_admittance(net, cap)
                .map_err(|error| invalid(&cap.name, error))?
                .ok_or_else(|| unsupported(&cap.name, "unknown configuration"))?;
        let scaled = |part: fn(&num_complex::Complex64) -> f64| -> Result<Vec<Vec<f64>>> {
            primitive
                .iter()
                .map(|row| {
                    let row: Vec<f64> = row.iter().map(|y| part(y) * zb).collect();
                    finite(&cap.name, &row)?;
                    Ok(row)
                })
                .collect()
        };
        shunts.push(McOpfShunt {
            identity: format!("capacitor:{}", cap.name),
            g: scaled(|y| y.re)?,
            b: scaled(|y| y.im)?,
            terminals: ids,
        });
    }
    Ok(shunts)
}
fn prepare_loads(
    ctx: &Context<'_>,
    sb: f64,
    vb: f64,
    policy: BoundedLoadLawPolicy,
    projections: &mut Vec<McOpfLoadLawProjection>,
) -> Result<Vec<McOpfDevice>> {
    let net = ctx.net;
    let coil_map = |name: &str, bus: &str, tm: &[String], config| ctx.coils(name, bus, tm, config);
    let mut devices = Vec::new();
    for (row, load) in net.loads().iter().enumerate() {
        extras(&load.name, &load.extras, &[])?;
        let (ids, pairs) = coil_map(
            &load.name,
            &load.bus,
            &load.terminal_map,
            load.configuration,
        )?;
        let n = pairs.len();
        vector(&load.name, &load.p_nom, n)?;
        vector(&load.name, &load.q_nom, n)?;
        for (&p, &q) in load.p_nom.iter().zip(&load.q_nom) {
            finite(&load.name, &[p / sb, q / sb])?;
        }
        let projected;
        let model = if policy == BoundedLoadLawPolicy::ProjectToNominal
            && matches!(
                load.voltage_model,
                DistLoadVoltageModel::BoundedZip { .. }
                    | DistLoadVoltageModel::BoundedExponential { .. }
                    | DistLoadVoltageModel::BoundedConstantPower { .. }
            ) {
            projected = load.voltage_model.without_voltage_bounds();
            let tag = |model: &DistLoadVoltageModel| {
                serde_json::to_value(model)
                    .ok()
                    .and_then(|value| value["model"].as_str().map(str::to_owned))
                    .unwrap_or_default()
            };
            projections.push(McOpfLoadLawProjection {
                load: load.name.clone(),
                source_model: tag(&load.voltage_model),
                projected_model: tag(&projected),
            });
            &projected
        } else {
            &load.voltage_model
        };
        let laws = prepare_load_laws(load, model, n, sb, vb)?;
        let coils = pairs
            .into_iter()
            .enumerate()
            .map(|(k, (positive, negative))| McOpfCoil {
                positive,
                negative,
                prescribed: Some([load.p_nom[k] / sb, load.q_nom[k] / sb]),
                load_law: laws[k].clone(),
                reactive_slope: None,
                power_factor_coefficients: None,
                volt_var: None,
                volt_watt: None,
                p_min: None,
                p_max: None,
                q_min: None,
                q_max: None,
                current_max: None,
                apparent_max: None,
                cost: 0.0,
            })
            .collect();
        devices.push(McOpfDevice {
            identity: load.name.clone(),
            kind: McOpfDeviceKind::Load,
            source_row: row,
            terminals: ids,
            coils,
            neutral_current_max: None,
            net_active_bounds: None,
        });
    }
    Ok(devices)
}
fn prepare_generators(
    ctx: &Context<'_>,
    instance: &McAcOpfInstance,
    ib: f64,
    sb: f64,
    cost_weight: f64,
) -> Result<Vec<McOpfDevice>> {
    let net = ctx.net;
    let coil_map = |name: &str, bus: &str, tm: &[String], config| ctx.coils(name, bus, tm, config);
    let mut devices = Vec::new();
    let selected = instance.constraints();
    for (row, generator) in net.generators().iter().enumerate() {
        extras(&generator.name, &generator.extras, &[])?;
        let (ids, pairs) = coil_map(
            &generator.name,
            &generator.bus,
            &generator.terminal_map,
            generator.configuration,
        )?;
        let n = pairs.len();
        let active = selected.generator_capability.selects(&generator.name);
        let pmin = bounds(
            &generator.name,
            generator.p_min.as_ref().filter(|_| active),
            n,
            sb,
        )?;
        let pmax = bounds(
            &generator.name,
            generator.p_max.as_ref().filter(|_| active),
            n,
            sb,
        )?;
        let qmin = bounds(
            &generator.name,
            generator.q_min.as_ref().filter(|_| active),
            n,
            sb,
        )?;
        let qmax = bounds(
            &generator.name,
            generator.q_max.as_ref().filter(|_| active),
            n,
            sb,
        )?;
        let smax = caps(
            &generator.name,
            generator.s_max.as_ref().filter(|_| active),
            n,
            sb,
        )?;
        let (imax, neutral_current_max) = device_current_caps(
            &generator.name,
            generator.configuration,
            &ids,
            &pairs,
            generator.i_max.as_ref().filter(|_| active),
            ib,
        )?;
        for nominal in [&generator.p_nom, &generator.q_nom] {
            if !nominal.is_empty() {
                vector(&generator.name, nominal, n)?;
            }
        }
        let costs = costs(&generator.name, generator.cost.as_ref(), n, sb)?;
        let mut coils = Vec::new();
        for (k, (positive, negative)) in pairs.into_iter().enumerate() {
            if pmin[k].zip(pmax[k]).is_some_and(|(a, b)| a > b)
                || qmin[k].zip(qmax[k]).is_some_and(|(a, b)| a > b)
            {
                return Err(invalid(&generator.name, "reversed capability bounds"));
            }
            coils.push(McOpfCoil {
                positive,
                negative,
                prescribed: None,
                load_law: None,
                reactive_slope: None,
                power_factor_coefficients: None,
                volt_var: None,
                volt_watt: None,
                p_min: pmin[k],
                p_max: pmax[k],
                q_min: qmin[k],
                q_max: qmax[k],
                current_max: imax[k],
                apparent_max: smax[k],
                cost: costs[k].unwrap_or(0.0) * cost_weight,
            });
        }
        devices.push(McOpfDevice {
            identity: generator.name.clone(),
            kind: McOpfDeviceKind::Generator,
            source_row: row,
            terminals: ids,
            coils,
            neutral_current_max,
            net_active_bounds: None,
        });
    }
    Ok(devices)
}
fn prepare_source_devices(
    ctx: &Context<'_>,
    terminals: &[McOpfTerminal],
    sb: f64,
    cost_weight: f64,
) -> Result<Vec<McOpfDevice>> {
    let net = ctx.net;
    let coil_map = |name: &str, bus: &str, tm: &[String], config| ctx.coils(name, bus, tm, config);
    let mut devices = Vec::new();
    for (row, src) in net.sources().iter().enumerate() {
        let (ids, pairs) = coil_map(&src.name, &src.bus, &src.terminal_map, Configuration::Wye)?;
        let n = pairs.len();
        if pairs
            .iter()
            .any(|(_, neg)| neg.is_some_and(|i| !terminals[i].grounded))
        {
            return Err(unsupported(
                &src.name,
                "source neutral must be explicitly grounded",
            ));
        }
        let costs = costs(&src.name, src.energy_cost_rate.as_ref(), n, sb)?;
        let coils = pairs
            .into_iter()
            .enumerate()
            .map(|(k, (positive, negative))| McOpfCoil {
                positive,
                negative,
                prescribed: None,
                load_law: None,
                reactive_slope: None,
                power_factor_coefficients: None,
                volt_var: None,
                volt_watt: None,
                p_min: None,
                p_max: None,
                q_min: None,
                q_max: None,
                current_max: None,
                apparent_max: None,
                cost: costs[k].unwrap_or(0.0) * cost_weight,
            })
            .collect();
        devices.push(McOpfDevice {
            identity: src.name.clone(),
            kind: McOpfDeviceKind::Source,
            source_row: row,
            terminals: ids,
            coils,
            neutral_current_max: None,
            net_active_bounds: None,
        });
    }
    Ok(devices)
}
fn check_ideal_topology(branches: &[McOpfBranch], terminals: &[McOpfTerminal]) -> Result<()> {
    // Conservative structural checks. Do not classify numerical near-zero Z as ideal.
    let mut ideal = powerio_core::union_find::UnionFind::new(terminals.len());
    for br in branches.iter().filter(|b| !b.open) {
        for k in 0..br.from.len() {
            if br.r[k].iter().chain(&br.x[k]).all(|x| *x == 0.0) {
                if terminals[br.from[k]].fixed.is_some() && terminals[br.to[k]].fixed.is_some() {
                    return Err(unsupported(
                        &br.identity,
                        "ideal row between fixed terminals has undetermined current",
                    ));
                }
                if !ideal.union(br.to[k], br.from[k]) {
                    return Err(invalid(&br.identity, "dependent ideal-conductor cycle"));
                }
            }
        }
    }
    let mut ideal_fixed = BTreeSet::new();
    for (i, t) in terminals.iter().enumerate() {
        if t.fixed.is_some() && !ideal_fixed.insert(ideal.find(i)) {
            return Err(unsupported(
                &t.bus,
                "ideal path joins multiple fixed voltage references",
            ));
        }
    }
    Ok(())
}
fn check_topology(branches: &[McOpfBranch], terminals: &mut [McOpfTerminal]) -> Result<()> {
    let connected = powerio_core::union_find::calc_component_labels(
        terminals.len(),
        branches
            .iter()
            .filter(|b| !b.open)
            .flat_map(|br| br.from.iter().copied().zip(br.to.iter().copied())),
    );
    let mut anchors = BTreeMap::new();
    for (i, t) in terminals.iter().enumerate() {
        if let Some(value) = t.fixed {
            anchors.entry(connected[i]).or_insert(value);
        }
    }
    for (i, t) in terminals.iter_mut().enumerate() {
        let Some(value) = anchors.get(&connected[i]) else {
            return Err(unsupported(
                &format!("{}:{}", t.bus, t.terminal),
                "conductor component has no fixed voltage reference",
            ));
        };
        // Propagate physical source phasors, not an implicit one-per-unit guess.
        // This is a start only; no source equality is added to remote terminals.
        if t.fixed.is_none() {
            t.start = *value;
        }
    }
    Ok(())
}
fn costs(owner: &str, values: Option<&Vec<f64>>, n: usize, sb: f64) -> Result<Vec<Option<f64>>> {
    let expanded = values.filter(|v| v.len() == 1).map(|v| vec![v[0]; n]);
    bounds(owner, expanded.as_ref().or(values), n, 1000.0 / sb)
}
fn push_voltage_limits(
    output: &mut Vec<McOpfVoltageLimit>,
    bus_id: &str,
    family: &str,
    pairs: CoilPairs,
    lo: Option<&Vec<f64>>,
    hi: Option<&Vec<f64>>,
    vb: f64,
) -> Result<()> {
    if let Some(lo) = lo {
        finite(bus_id, lo)?;
    }
    let lows = caps(bus_id, lo, pairs.len(), vb)?;
    let highs = caps(bus_id, hi, pairs.len(), vb)?;
    for (k, ((positive, negative), (lower, upper))) in pairs
        .into_iter()
        .zip(lows.into_iter().zip(highs))
        .enumerate()
    {
        if lower.zip(upper).is_some_and(|(l, u)| l > u) {
            return Err(invalid(bus_id, "reversed voltage limits"));
        }
        if lower.is_some() || upper.is_some() {
            output.push(McOpfVoltageLimit {
                combination: Vec::new(),
                identity: format!("{bus_id}:{family}:{k}"),
                positive,
                negative,
                lower,
                upper,
            });
        }
    }
    Ok(())
}

fn prepare_load_laws(
    load: &powerio_dist::DistLoad,
    model: &DistLoadVoltageModel,
    n: usize,
    sb: f64,
    vb: f64,
) -> Result<Vec<Option<McOpfLoadLaw>>> {
    use DistLoadVoltageModel as Law;
    if matches!(model, Law::ConstantPower { .. }) {
        return Ok(vec![None; n]);
    }
    if matches!(
        model,
        Law::BoundedZip { .. } | Law::BoundedExponential { .. } | Law::BoundedConstantPower { .. }
    ) {
        return Err(unsupported(
            &load.name,
            "voltage-bounded load laws require piecewise IVR equations; a nominal-law approximation is not implicit (opt in with BoundedLoadLawPolicy::ProjectToNominal)",
        ));
    }
    let axis_ok = |v: &[f64]| v.is_empty() || v.len() == n;
    let axes: Vec<&[f64]> = match model {
        Law::Exponential {
            gamma_p, gamma_q, ..
        } => vec![gamma_p, gamma_q],
        Law::Zip {
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
            ..
        } => vec![alpha_z, alpha_i, alpha_p, beta_z, beta_i, beta_p],
        _ => Vec::new(),
    };
    if !axis_ok(model.v_nom()) || axes.iter().any(|v| !axis_ok(v)) {
        return Err(invalid(
            &load.name,
            "load law vector must state one entry per coil",
        ));
    }
    (0..n)
        .map(|k| {
            let nominal = model.nominal_voltage(k).unwrap_or(f64::NAN) / vb;
            if !nominal.is_finite() || nominal <= 0.0 {
                return Err(invalid(
                    &load.name,
                    "voltage-dependent load requires positive nominal coil voltage",
                ));
            }
            let p = load.p_nom[k] / sb;
            let q = load.q_nom[k] / sb;
            // The one term form of the law (`DistLoadVoltageModel::calc_power_terms`),
            // scaled to this coil's per unit nominal power.
            let fractions = model
                .calc_power_terms(k)
                .map_err(|error| invalid(&load.name, &error))?
                .ok_or_else(|| unsupported(&load.name, "unknown load voltage law"))?;
            let terms = [p, q]
                .into_iter()
                .zip(fractions)
                .map(|(power, row)| {
                    row.into_iter()
                        .map(|[fraction, exponent]| [power * fraction, exponent])
                        .filter(|t| t[0] != 0.0)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let terms: [Vec<[f64; 2]>; 2] = terms.try_into().expect("two components");
            for row in &terms {
                for t in row {
                    finite(&load.name, t)?;
                }
            }
            Ok(Some(McOpfLoadLaw { nominal, terms }))
        })
        .collect()
}

fn prepare_angles(ctx: &Context<'_>, instance: &McAcOpfInstance) -> Result<Vec<McOpfAngleLimit>> {
    let mut out = Vec::new();
    let window =
        |name: &str, data: &BTreeMap<String, serde_json::Value>| -> Result<Option<[f64; 2]>> {
            if !data.contains_key("va_diff_min") && !data.contains_key("va_diff_max") {
                return Ok(None);
            }
            let lo = data
                .get("va_diff_min")
                .and_then(serde_json::Value::as_f64)
                .ok_or_else(|| invalid(name, "angle needs two scalar bounds"))?;
            let hi = data
                .get("va_diff_max")
                .and_then(serde_json::Value::as_f64)
                .ok_or_else(|| invalid(name, "angle needs two scalar bounds"))?;
            if !lo.is_finite()
                || !hi.is_finite()
                || lo > hi
                || lo <= -std::f64::consts::FRAC_PI_2
                || hi >= std::f64::consts::FRAC_PI_2
            {
                return Err(invalid(
                    name,
                    "angle window must lie strictly within +/- pi/2",
                ));
            }
            Ok(Some([lo, hi]))
        };
    for line in ctx.net.lines() {
        if let Some([lower, upper]) = window(&line.name, &line.extras)? {
            let from = ctx.resolve(&line.name, &line.bus_from, &line.terminal_map_from)?;
            let to = ctx.resolve(&line.name, &line.bus_to, &line.terminal_map_to)?;
            for (k, (&first, &second)) in from.iter().zip(&to).enumerate() {
                out.push(McOpfAngleLimit {
                    identity: format!("line:{}:{k}", line.name),
                    first,
                    second,
                    offset: 0.0,
                    lower,
                    upper,
                });
            }
        }
    }
    for bus in ctx.net.buses() {
        if !instance
            .constraints()
            .terminal_voltage_bounds
            .selects(&bus.id)
        {
            continue;
        }
        if let Some([lower, upper]) = window(&bus.id, &bus.extras)? {
            let phase = bus.phase_indices(ctx.net.terminal_conventions());
            let nominal: Vec<f64> = bus
                .extras
                .get("va_nom")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|_| invalid(&bus.id, "invalid nominal angles"))?
                .unwrap_or_else(|| vec![0.0; phase.len()]);
            vector(&bus.id, &nominal, phase.len())?;
            for a in 0..phase.len() {
                for b in a + 1..phase.len() {
                    out.push(McOpfAngleLimit {
                        identity: format!("bus:{}:{a}:{b}", bus.id),
                        first: ctx.positions[&(bus.id.clone(), bus.terminals[phase[a]].clone())],
                        second: ctx.positions[&(bus.id.clone(), bus.terminals[phase[b]].clone())],
                        offset: nominal[a] - nominal[b],
                        lower,
                        upper,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// Column `k`: the zero, positive and negative sequence components of a unit
/// phasor on phase `k`.
fn sequence_columns() -> [[num_complex::Complex64; 3]; 3] {
    [0, 1, 2].map(|k| {
        let mut unit = [num_complex::Complex64::default(); 3];
        unit[k] = num_complex::Complex64::new(1.0, 0.0);
        powerio_dist::sequence::calc_sequence_components(
            unit,
            powerio_dist::sequence::SequenceRotation::Fortescue,
        )
    })
}

/// The bus's `vuf_max`, a dimensionless cap on the ratio of the negative to
/// the positive sequence voltage magnitude. BMOPFTools writes it; it is not a
/// field of the bus model, so it arrives among the uninterpreted ones. Both
/// components are free of the neutral, since their coefficients sum to zero.
fn prepare_unbalance(
    bus: &powerio_dist::DistBus,
    pids: &[usize],
) -> Result<Option<McOpfUnbalanceLimit>> {
    let Some(value) = bus.extras.get("vuf_max") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(upper) = value.as_f64().filter(|u| !u.is_nan() && *u >= 0.0) else {
        return Err(invalid(&bus.id, "vuf_max must be a nonnegative number"));
    };
    if upper == f64::INFINITY {
        return Ok(None);
    }
    if pids.len() != 3 {
        return Err(invalid(
            &bus.id,
            "sequence bounds require exactly three phases",
        ));
    }
    let columns = sequence_columns();
    let component = |sequence: usize| {
        columns
            .iter()
            .zip(pids)
            .map(|(column, &id)| (id, [column[sequence].re, column[sequence].im]))
            .collect()
    };
    Ok(Some(McOpfUnbalanceLimit {
        identity: format!("{}:sequence:unbalance", bus.id),
        negative: component(2),
        positive: component(1),
        upper,
    }))
}

fn prepare_sequences(
    bus: &powerio_dist::DistBus,
    pids: &[usize],
    neutral: Option<usize>,
    vb: f64,
    voltage_limits: &mut Vec<McOpfVoltageLimit>,
) -> Result<()> {
    if [bus.vpos_min, bus.vpos_max, bus.vneg_max, bus.vzero_max]
        .iter()
        .any(Option::is_some)
    {
        if pids.len() != 3 {
            return Err(invalid(
                &bus.id,
                "sequence bounds require exactly three phases",
            ));
        }
        let columns = sequence_columns();
        for (name, sequence, lower, upper) in [
            ("positive", 1, bus.vpos_min, bus.vpos_max),
            ("negative", 2, None, bus.vneg_max),
            ("zero", 0, None, bus.vzero_max),
        ] {
            if lower.is_none() && upper.is_none() {
                continue;
            }
            let lo = caps(&bus.id, lower.map(|v| vec![v]).as_ref(), 1, vb)?[0];
            let hi = caps(&bus.id, upper.map(|v| vec![v]).as_ref(), 1, vb)?[0];
            if lower.is_some_and(|v| !v.is_finite()) || lo.zip(hi).is_some_and(|(l, h)| l > h) {
                return Err(invalid(&bus.id, "invalid sequence interval"));
            }
            let mut combination = Vec::new();
            for (column, &id) in columns.iter().zip(pids) {
                let entry = column[sequence];
                combination.push((id, [entry.re, entry.im]));
            }
            if sequence == 0
                && let Some(n) = neutral
            {
                combination.push((n, [-1.0, 0.0]));
            }
            voltage_limits.push(McOpfVoltageLimit {
                identity: format!("{}:sequence:{name}", bus.id),
                positive: pids[0],
                negative: None,
                lower: lo,
                upper: hi,
                combination,
            });
        }
    }
    Ok(())
}

// Star ratings follow terminal_map; delta ratings follow coil order. Resolve
// endpoints before removing the neutral from the coil axis.
fn device_current_caps(
    owner: &str,
    configuration: Configuration,
    ids: &[usize],
    pairs: &CoilPairs,
    values: Option<&Vec<f64>>,
    base: f64,
) -> Result<(Vec<Option<f64>>, Option<f64>)> {
    if configuration == Configuration::Delta {
        return Ok((caps(owner, values, pairs.len(), base)?, None));
    }
    let ratings = caps(owner, values, ids.len(), base)?;
    let rating = |id| {
        ids.iter()
            .position(|&terminal| terminal == id)
            .map(|row| ratings[row])
            .ok_or_else(|| invalid(owner, "coil endpoint missing from terminal map"))
    };
    let mut coils = pairs
        .iter()
        .map(|&(positive, _)| rating(positive))
        .collect::<Result<Vec<_>>>()?;
    let neutral = pairs
        .first()
        .and_then(|&(_, negative)| negative)
        .map(rating)
        .transpose()?
        .flatten();
    if coils.len() == 1 {
        // A two-wire device has equal outgoing and return current magnitudes.
        coils[0] = match (coils[0], neutral) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        return Ok((coils, None));
    }
    Ok((coils, neutral))
}

#[cfg(test)]
mod evaluation_tests {
    use super::*;

    #[test]
    fn a_load_law_sums_its_terms_with_their_voltage_slope() {
        let law = McOpfLoadLaw {
            nominal: 0.5,
            terms: [vec![[1.0, 2.0], [0.5, 0.0]], vec![[0.2, 1.0]]],
        };
        let [(p, dp), (q, dq)] = law.calc_power(0.4);
        assert!((p - (0.64 + 0.5)).abs() < 1e-15);
        assert!((dp - 2.0 * 0.8 / 0.5).abs() < 1e-15);
        assert!((q - 0.16).abs() < 1e-15 && (dq - 0.4).abs() < 1e-15);
    }

    #[test]
    fn a_droop_curve_and_its_derivatives_match_finite_differences() {
        let curve = McOpfDroop {
            monitors: vec![(0, None)],
            knots: vec![0.95, 0.98, 1.02, 1.05],
            values: vec![0.4, 0.0, 0.0, -0.4],
            epsilon: 0.005,
        };
        let h = 1e-7;
        for v in [0.9, 0.97, 1.0, 1.03, 1.1] {
            let c = curve.calc_control(v);
            let fd =
                (curve.calc_control(v + h).value - curve.calc_control(v - h).value) / (2.0 * h);
            assert!((c.slope - fd).abs() < 1e-5, "{v}: {} {fd}", c.slope);
        }
        assert!((curve.calc_control(0.9).value - 0.4).abs() < 1e-4);
        assert!((curve.calc_control(1.1).value + 0.4).abs() < 1e-4);
        let (dk, dv, de) = ([0.0, 0.01, 0.0, -0.02], [0.1, 0.0, 0.0, 0.05], 0.001);
        let moved = |t: f64| McOpfDroop {
            monitors: curve.monitors.clone(),
            knots: curve.knots.iter().zip(dk).map(|(k, d)| k + t * d).collect(),
            values: curve
                .values
                .iter()
                .zip(dv)
                .map(|(k, d)| k + t * d)
                .collect(),
            epsilon: curve.epsilon + t * de,
        };
        for v in [0.96, 0.99, 1.04] {
            let d = curve.calc_parameter_derivative(v, &dk, &dv, de);
            let (plus, minus) = (moved(h).calc_control(v), moved(-h).calc_control(v));
            assert!((d.value - (plus.value - minus.value) / (2.0 * h)).abs() < 1e-5);
            assert!((d.slope - (plus.slope - minus.slope) / (2.0 * h)).abs() < 1e-3);
        }
        let voltage = [num_complex::Complex64::new(1.01, 0.0)];
        assert!((curve.calc_monitored_voltage(&voltage) - 1.01).abs() < 1e-15);
    }
}

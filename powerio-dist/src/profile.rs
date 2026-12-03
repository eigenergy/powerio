//! Typed load and growth profiles and their pure deterministic evaluators.
//!
//! Profile sample buffers are stored behind [`Arc`] slices so multiple loads
//! referencing the same shape share one allocation without duplicating sample
//! arrays.

use std::sync::Arc;

use powerio_core::{Error, SimulationDuration, SimulationInstant};
use serde::{Deserialize, Deserializer, Serialize};

use crate::diagnostics::codes as C;

const MAX_PROFILE_POINTS: usize = 1 << 20;

/// Built-in 24-hour OpenDSS `LoadShape.default` multipliers (`DSS C-API 0.14.5`).
pub const DEFAULT_OPENDSS_DAILY_MULTIPLIERS: [f64; 24] = [
    0.677, 0.6256, 0.6087, 0.5833, 0.58028, 0.6025, 0.657, 0.7477, 0.832, 0.88, 0.94, 0.989, 0.985,
    0.98, 0.9898, 0.999, 1.0, 0.958, 0.936, 0.913, 0.876, 0.876, 0.828, 0.756,
];

/// Time-axis schedule of a [`DistLoadProfile`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum DistProfileSchedule {
    /// Uniformly spaced samples with positive interval `step`.
    ///
    /// Under [`DistSamplingPolicy::OpenDssCapiV014`], sample `0` corresponds to
    /// `t = 1 * step` and wraps periodically across `len` samples.
    FixedInterval {
        /// Positive interval between consecutive samples.
        step: SimulationDuration,
    },
    /// Explicit sample timestamps in hours (`interval = 0` in OpenDSS).
    ExplicitHours {
        /// Nonnegative, nondecreasing sample timestamps in hours.
        hours: Arc<[f64]>,
    },
}

/// Physical interpretation of profile sample values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DistProfileMeaning {
    /// Dimensionless per-unit multipliers scaling a load's base `kW`/`kvar`.
    Multiplier,
    /// Whole-device actual active power in `kW` and optional reactive power in
    /// `kvar` (`UseActual=yes` in OpenDSS).
    ActualKilowattsKilovars,
}

/// Declared numeric storage precision of the source profile data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DistProfilePrecision {
    /// IEEE 754 double precision (`f64`, inline text, CSV, or `dblfile`).
    #[default]
    Float64,
    /// IEEE 754 single precision (`f32`, `sngfile`).
    Float32,
}

/// Named sampling compatibility rule for evaluating [`DistLoadProfile`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DistSamplingPolicy {
    /// Pinned `DSS C-API 0.14.5` (`OpenDSSDirect.py 0.9.4`) `LoadShape.GetMult`
    /// rule:
    /// - Fixed-interval profiles round `t / step` to nearest even
    ///   ([`f64::round_ties_even`]) as a 1-based sample index and wrap modulo
    ///   `npts` (`t = 0` and `t = 0.5 * step` select sample `npts - 1`;
    ///   `t = step` selects sample `0`).
    /// - Explicit-hour profiles (`interval = 0`) wrap `t_hr > period` as
    ///   `t_hr % period` (preserving `t_hr == period` on the first period),
    ///   linearly interpolate from an implicit `(0.0, 0.0)` origin when
    ///   `hours[0] > 0.0`, and linearly interpolate between adjacent knots.
    #[default]
    OpenDssCapiV014,
}

/// Evaluated active and optional reactive sample from a [`DistLoadProfile`].
///
/// `q == None` indicates that the profile carries no reactive sample channel,
/// which is distinct from `q == Some(0.0)` (an explicit zero reactive sample).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistProfileSample {
    /// Sampled active value (multiplier or `kW`).
    pub p: f64,
    /// Sampled reactive value (multiplier or `kvar`), or `None` when absent.
    pub q: Option<f64>,
}

impl DistProfileSample {
    /// Construct an evaluated profile sample.
    #[must_use]
    pub const fn new(p: f64, q: Option<f64>) -> Self {
        Self { p, q }
    }
}

/// Validated, shareable distribution load profile.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DistLoadProfile {
    name: String,
    schedule: DistProfileSchedule,
    p: Arc<[f64]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    q: Option<Arc<[f64]>>,
    meaning: DistProfileMeaning,
    precision: DistProfilePrecision,
    sampling: DistSamplingPolicy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDistLoadProfile {
    name: String,
    schedule: DistProfileSchedule,
    p: Vec<f64>,
    #[serde(default)]
    q: Option<Vec<f64>>,
    meaning: DistProfileMeaning,
    #[serde(default)]
    precision: DistProfilePrecision,
    #[serde(default)]
    sampling: DistSamplingPolicy,
}

impl<'de> Deserialize<'de> for DistLoadProfile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawDistLoadProfile::deserialize(deserializer)?;
        Self::new(
            raw.name,
            raw.schedule,
            Arc::from(raw.p),
            raw.q.map(Arc::from),
            raw.meaning,
            raw.precision,
            raw.sampling,
        )
        .map_err(serde::de::Error::custom)
    }
}

impl DistLoadProfile {
    /// Construct and validate a [`DistLoadProfile`].
    ///
    /// # Errors
    /// Returns `VALIDATE.DIST.PROFILE_INVALID` if `name` is empty, `p` is empty
    /// or exceeds `1_048_576` points, any `p`/`q`/time value is nonfinite, `q`
    /// has a different length than `p`, a fixed interval is zero, or explicit
    /// hours are negative, decreasing, or mismatched in length.
    pub fn new(
        name: impl Into<String>,
        schedule: DistProfileSchedule,
        p: Arc<[f64]>,
        q: Option<Arc<[f64]>>,
        meaning: DistProfileMeaning,
        precision: DistProfilePrecision,
        sampling: DistSamplingPolicy,
    ) -> Result<Self, Error> {
        let name = name.into();
        if name.trim().is_empty() || name.contains('\0') {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                "load profile name must be nonempty and free of NUL bytes",
            ));
        }
        let n = p.len();
        if n == 0 || n > MAX_PROFILE_POINTS {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                format!("load profile `{name}` has {n} points; expected 1..={MAX_PROFILE_POINTS}"),
            ));
        }
        if p.iter().any(|v| !v.is_finite()) {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                format!("load profile `{name}` contains nonfinite P samples"),
            ));
        }
        if let Some(ref q_vals) = q {
            if q_vals.len() != n {
                return Err(Error::new(
                    &C::VALIDATE_DIST_PROFILE_INVALID,
                    format!(
                        "load profile `{name}` has {} Q samples for {n} P samples",
                        q_vals.len()
                    ),
                ));
            }
            if q_vals.iter().any(|v| !v.is_finite()) {
                return Err(Error::new(
                    &C::VALIDATE_DIST_PROFILE_INVALID,
                    format!("load profile `{name}` contains nonfinite Q samples"),
                ));
            }
        }
        match &schedule {
            DistProfileSchedule::FixedInterval { step } => {
                if step.is_zero() {
                    return Err(Error::new(
                        &C::VALIDATE_DIST_PROFILE_INVALID,
                        format!("load profile `{name}` fixed interval must be positive"),
                    ));
                }
            }
            DistProfileSchedule::ExplicitHours { hours } => {
                if hours.len() != n {
                    return Err(Error::new(
                        &C::VALIDATE_DIST_PROFILE_INVALID,
                        format!(
                            "load profile `{name}` has {} timestamps for {n} samples",
                            hours.len()
                        ),
                    ));
                }
                if hours.iter().any(|h| !h.is_finite() || *h < 0.0) {
                    return Err(Error::new(
                        &C::VALIDATE_DIST_PROFILE_INVALID,
                        format!(
                            "load profile `{name}` explicit hour coordinates must be finite and nonnegative"
                        ),
                    ));
                }
                for pair in hours.windows(2) {
                    if pair[1] < pair[0] {
                        return Err(Error::new(
                            &C::VALIDATE_DIST_PROFILE_INVALID,
                            format!(
                                "load profile `{name}` explicit hour coordinates decrease ({} -> {})",
                                pair[0], pair[1]
                            ),
                        ));
                    }
                }
            }
        }
        Ok(Self {
            name,
            schedule,
            p,
            q,
            meaning,
            precision,
            sampling,
        })
    }

    /// Construct the built-in 24-hour OpenDSS `LoadShape.default` profile.
    #[must_use]
    pub fn default_opendss_daily() -> Self {
        Self {
            name: "default".into(),
            schedule: DistProfileSchedule::FixedInterval {
                step: SimulationDuration::from_std(std::time::Duration::from_secs(3_600)),
            },
            p: Arc::from(DEFAULT_OPENDSS_DAILY_MULTIPLIERS.as_slice()),
            q: None,
            meaning: DistProfileMeaning::Multiplier,
            precision: DistProfilePrecision::Float64,
            sampling: DistSamplingPolicy::OpenDssCapiV014,
        }
    }

    /// Profile name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Time schedule.
    #[must_use]
    pub const fn schedule(&self) -> &DistProfileSchedule {
        &self.schedule
    }

    /// Active sample slice (`Arc`-shared across clones).
    #[must_use]
    pub fn p_samples(&self) -> &[f64] {
        &self.p
    }

    /// Optional reactive sample slice (`None` when absent).
    #[must_use]
    pub fn q_samples(&self) -> Option<&[f64]> {
        self.q.as_deref()
    }

    /// Physical meaning of samples (`Multiplier` or `ActualKilowattsKilovars`).
    #[must_use]
    pub const fn meaning(&self) -> DistProfileMeaning {
        self.meaning
    }

    /// Declared storage precision.
    #[must_use]
    pub const fn precision(&self) -> DistProfilePrecision {
        self.precision
    }

    /// Sampling compatibility policy.
    #[must_use]
    pub const fn sampling(&self) -> DistSamplingPolicy {
        self.sampling
    }

    /// Number of samples in the profile (`>= 1`).
    #[must_use]
    pub fn len(&self) -> usize {
        self.p.len()
    }

    /// Always `false` for validated profiles (`len() >= 1`).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.p.is_empty()
    }

    /// Whether `self` and `other` share the exact same underlying `P` sample allocation.
    #[must_use]
    pub fn shares_storage_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.p, &other.p)
    }

    /// Create a local sequential cursor over this profile.
    #[must_use]
    pub const fn cursor(&self) -> DistProfileCursor {
        DistProfileCursor { hint_index: 0 }
    }

    /// Pure random-access evaluation at `instant`.
    #[must_use]
    pub fn evaluate(&self, instant: SimulationInstant) -> DistProfileSample {
        match self.sampling {
            DistSamplingPolicy::OpenDssCapiV014 => self.evaluate_opendss(instant, None).0,
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss
    )]
    fn evaluate_opendss(
        &self,
        instant: SimulationInstant,
        cursor_hint: Option<usize>,
    ) -> (DistProfileSample, usize) {
        let n = self.p.len();
        if n == 1 {
            return (
                DistProfileSample::new(self.p[0], self.q.as_ref().map(|q| q[0])),
                0,
            );
        }
        match &self.schedule {
            DistProfileSchedule::FixedInterval { step } => {
                let ratio = instant.as_seconds_f64() / step.as_seconds_f64();
                let one_based = ratio.round_ties_even() as i128;
                let idx = (one_based - 1).rem_euclid(n as i128) as usize;
                (
                    DistProfileSample::new(self.p[idx], self.q.as_ref().map(|q| q[idx])),
                    idx,
                )
            }
            DistProfileSchedule::ExplicitHours { hours } => {
                let mut hr = instant.as_hours_f64();
                let period = hours[n - 1];
                if period > 0.0 && hr > period {
                    hr %= period;
                }
                if hr <= hours[0] {
                    if hours[0] > 0.0 && hr < hours[0] {
                        // Implicit (0.0, 0.0) origin before a positive first knot.
                        let frac = hr / hours[0];
                        let p = frac * self.p[0];
                        let q = self.q.as_ref().map(|q| frac * q[0]);
                        return (DistProfileSample::new(p, q), 0);
                    }
                    return (
                        DistProfileSample::new(self.p[0], self.q.as_ref().map(|q| q[0])),
                        0,
                    );
                }
                if hr >= period {
                    let last = n - 1;
                    return (
                        DistProfileSample::new(self.p[last], self.q.as_ref().map(|q| q[last])),
                        last,
                    );
                }

                // Check cursor hint first (`hours[k] <= hr < hours[k + 1]`), matching
                // `partition_point(|&t| t <= hr)` so sequential and random-access results
                // agree bitwise even with repeated timestamps or exact-knot instants.
                let upper = if let Some(k) = cursor_hint.filter(|&k| k + 1 < n)
                    && hours[k] <= hr
                    && hr < hours[k + 1]
                {
                    k + 1
                } else if let Some(k) = cursor_hint.filter(|&k| k + 2 < n)
                    && hours[k + 1] <= hr
                    && hr < hours[k + 2]
                {
                    k + 2
                } else {
                    hours.partition_point(|&t| t <= hr)
                };

                if upper == 0 {
                    return (
                        DistProfileSample::new(self.p[0], self.q.as_ref().map(|q| q[0])),
                        0,
                    );
                }
                if upper >= n {
                    let last = n - 1;
                    return (
                        DistProfileSample::new(self.p[last], self.q.as_ref().map(|q| q[last])),
                        last,
                    );
                }
                let lo = upper - 1;
                let t0 = hours[lo];
                if (hr - t0).abs() == 0.0 {
                    return (
                        DistProfileSample::new(self.p[lo], self.q.as_ref().map(|q| q[lo])),
                        lo,
                    );
                }
                let t1 = hours[upper];
                let span = t1 - t0;
                if span <= 0.0 {
                    return (
                        DistProfileSample::new(self.p[upper], self.q.as_ref().map(|q| q[upper])),
                        lo,
                    );
                }
                let frac = (hr - t0) / span;
                let p = self.p[lo] + frac * (self.p[upper] - self.p[lo]);
                let q = self.q.as_ref().map(|q| q[lo] + frac * (q[upper] - q[lo]));
                (DistProfileSample::new(p, q), lo)
            }
        }
    }
}

/// Optional local sequential hint over a [`DistLoadProfile`].
///
/// Holds only a bracket hint index; observable evaluated samples are guaranteed
/// identical to [`DistLoadProfile::evaluate`] for arbitrary forward, backward,
/// or wrapped instants.
#[derive(Clone, Copy, Debug, Default)]
pub struct DistProfileCursor {
    hint_index: usize,
}

impl DistProfileCursor {
    /// Evaluate `profile` at `instant` using and updating the local bracket hint.
    #[must_use]
    pub fn evaluate(
        &mut self,
        profile: &DistLoadProfile,
        instant: SimulationInstant,
    ) -> DistProfileSample {
        let (sample, next_hint) = profile.evaluate_opendss(instant, Some(self.hint_index));
        self.hint_index = next_hint;
        sample
    }
}

/// Validated OpenDSS `GrowthShape` multi-year compounding curve.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DistGrowthProfile {
    name: String,
    years: Arc<[i32]>,
    multipliers: Arc<[f64]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDistGrowthProfile {
    name: String,
    years: Vec<i32>,
    multipliers: Vec<f64>,
}

impl<'de> Deserialize<'de> for DistGrowthProfile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawDistGrowthProfile::deserialize(deserializer)?;
        Self::new(raw.name, Arc::from(raw.years), Arc::from(raw.multipliers))
            .map_err(serde::de::Error::custom)
    }
}

impl DistGrowthProfile {
    /// Construct and validate a [`DistGrowthProfile`].
    ///
    /// # Errors
    /// Returns `VALIDATE.DIST.PROFILE_INVALID` if `name` is empty, `years` and
    /// `multipliers` are empty or differ in length, `years` are not strictly
    /// increasing positive integers, or any multiplier is nonfinite.
    pub fn new(
        name: impl Into<String>,
        years: Arc<[i32]>,
        multipliers: Arc<[f64]>,
    ) -> Result<Self, Error> {
        let name = name.into();
        if name.trim().is_empty() || name.contains('\0') {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                "growth profile name must be nonempty and free of NUL bytes",
            ));
        }
        if years.is_empty() || years.len() > MAX_PROFILE_POINTS || years.len() != multipliers.len()
        {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                format!(
                    "growth profile `{name}` requires matching nonempty year and multiplier arrays"
                ),
            ));
        }
        if years[0] < 1 {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                format!("growth profile `{name}` years must be >= 1"),
            ));
        }
        for pair in years.windows(2) {
            if pair[1] <= pair[0] {
                return Err(Error::new(
                    &C::VALIDATE_DIST_PROFILE_INVALID,
                    format!(
                        "growth profile `{name}` years must strictly increase ({} -> {})",
                        pair[0], pair[1]
                    ),
                ));
            }
        }
        if multipliers.iter().any(|m| !m.is_finite()) {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                format!("growth profile `{name}` contains nonfinite multipliers"),
            ));
        }
        Ok(Self {
            name,
            years,
            multipliers,
        })
    }

    /// Growth profile name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Knot years (`>= 1`, strictly ascending).
    #[must_use]
    pub fn years(&self) -> &[i32] {
        &self.years
    }

    /// Annual compounding multipliers aligned to [`Self::years`].
    #[must_use]
    pub fn multipliers(&self) -> &[f64] {
        &self.multipliers
    }

    /// Compounded growth factor for OpenDSS simulation `year`.
    ///
    /// Matches `DSS C-API 0.14.5` (`GrowthShape.pas`): `year <= 1` evaluates to
    /// `1.0`. Each annual step `t` in `1..year` multiplies by `1.0` when
    /// `t < years[0]`, or by `multipliers[k]` where `years[k]` is the greatest
    /// knot `<= t`.
    ///
    /// # Errors
    /// Returns `VALIDATE.DIST.PROFILE_INVALID` if `year > 10_000` or the
    /// compounded factor overflows to nonfinite.
    pub fn factor_for_year(&self, year: i32) -> Result<f64, Error> {
        if year <= 1 {
            return Ok(1.0);
        }
        if year > 10_000 {
            return Err(Error::new(
                &C::VALIDATE_DIST_PROFILE_INVALID,
                format!("simulation year {year} exceeds supported compounding bound 10000"),
            ));
        }
        let mut factor = 1.0_f64;
        let mut knot = 0_usize;
        for step_year in 1..year {
            if step_year < self.years[0] {
                continue;
            }
            while knot + 1 < self.years.len() && self.years[knot + 1] <= step_year {
                knot += 1;
            }
            factor *= self.multipliers[knot];
            if !factor.is_finite() {
                return Err(Error::new(
                    &C::VALIDATE_DIST_PROFILE_INVALID,
                    format!("growth profile `{}` overflowed at year {year}", self.name),
                ));
            }
        }
        Ok(factor)
    }
}

/// Default OpenDSS annual growth factor `(1 + percent_growth / 100)^(year - 1)`
/// for `year > 1`, and `1.0` for `year <= 1` (including `year == 0`).
///
/// # Errors
/// Returns `VALIDATE.DIST.PROFILE_INVALID` if `percent_growth` is nonfinite,
/// `<= -100.0`, `year > 10_000`, or the compounded factor overflows.
pub fn calc_default_growth_factor(percent_growth: f64, year: i32) -> Result<f64, Error> {
    if !percent_growth.is_finite() || percent_growth <= -100.0 {
        return Err(Error::new(
            &C::VALIDATE_DIST_PROFILE_INVALID,
            format!("default %growth ({percent_growth}) must be finite and > -100"),
        ));
    }
    if year <= 1 {
        return Ok(1.0);
    }
    if year > 10_000 {
        return Err(Error::new(
            &C::VALIDATE_DIST_PROFILE_INVALID,
            format!("simulation year {year} exceeds supported compounding bound 10000"),
        ));
    }
    let annual = 1.0 + percent_growth / 100.0;
    let factor = annual.powi(year - 1);
    if !factor.is_finite() {
        return Err(Error::new(
            &C::VALIDATE_DIST_PROFILE_INVALID,
            format!("default %growth ({percent_growth}) overflowed at year {year}"),
        ));
    }
    Ok(factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_interval_matches_opendss_bankers_rounding_and_wraparound() {
        let profile = DistLoadProfile::new(
            "s6",
            DistProfileSchedule::FixedInterval {
                step: SimulationDuration::new(3_600, 0).unwrap(),
            },
            Arc::from([1.0, 2.0, 3.0, 4.0, 5.0, 6.0].as_slice()),
            None,
            DistProfileMeaning::Multiplier,
            DistProfilePrecision::Float64,
            DistSamplingPolicy::OpenDssCapiV014,
        )
        .unwrap();

        // Exact pinned observations from OpenDSSDirect.py 0.9.4 (DSS C-API 0.14.5)
        let expected = [
            (0.0, 6.0),
            (0.5, 6.0),
            (1.0, 1.0),
            (1.5, 2.0),
            (2.0, 2.0),
            (2.5, 2.0),
            (3.0, 3.0),
            (3.5, 4.0),
            (4.0, 4.0),
            (4.5, 4.0),
            (5.0, 5.0),
            (5.5, 6.0),
            (6.0, 6.0),
            (6.5, 6.0),
        ];
        let mut cursor = profile.cursor();
        for &(hr, exp_p) in &expected {
            let instant = SimulationInstant::from_seconds_f64(hr * 3_600.0).unwrap();
            let direct = profile.evaluate(instant);
            let seq = cursor.evaluate(&profile, instant);
            assert_eq!(direct, seq);
            assert!(
                (direct.p - exp_p).abs() < 1e-12,
                "hr={hr}: got {}",
                direct.p
            );
            assert_eq!(direct.q, None);
        }
        // Reverse order agrees identically
        for &(hr, exp_p) in expected.iter().rev() {
            let instant = SimulationInstant::from_seconds_f64(hr * 3_600.0).unwrap();
            let seq = cursor.evaluate(&profile, instant);
            assert!((seq.p - exp_p).abs() < 1e-12);
        }
    }

    #[test]
    fn explicit_hours_interpolation_origin_wraparound_and_independent_q() {
        let profile = DistLoadProfile::new(
            "irr_nz",
            DistProfileSchedule::ExplicitHours {
                hours: Arc::from([2.0, 4.0, 6.0].as_slice()),
            },
            Arc::from([1.0, 3.0, 5.0].as_slice()),
            Some(Arc::from([0.0, -2.0, -4.0].as_slice())),
            DistProfileMeaning::Multiplier,
            DistProfilePrecision::Float64,
            DistSamplingPolicy::OpenDssCapiV014,
        )
        .unwrap();

        let expected = [
            (0.0, 0.0, 0.0),
            (1.0, 0.5, 0.0),
            (2.0, 1.0, 0.0),
            (3.0, 2.0, -1.0),
            (6.0, 5.0, -4.0),
            (7.0, 0.5, 0.0),
            (8.0, 1.0, 0.0),
            (12.0, 0.0, 0.0),
        ];
        let mut cursor = profile.cursor();
        for &(hr, exp_p, exp_q) in &expected {
            let t = SimulationInstant::from_seconds_f64(hr * 3_600.0).unwrap();
            let s1 = profile.evaluate(t);
            let s2 = cursor.evaluate(&profile, t);
            assert_eq!(s1, s2);
            assert!((s1.p - exp_p).abs() < 1e-12, "hr={hr}: p={}", s1.p);
            assert!(
                (s1.q.unwrap() - exp_q).abs() < 1e-12,
                "hr={hr}: q={:?}",
                s1.q
            );
        }

        let clone = profile.clone();
        assert!(profile.shares_storage_with(&clone));
    }

    #[test]
    fn growth_profile_and_default_growth_match_opendss_reference() {
        let g = DistGrowthProfile::new(
            "g25",
            Arc::from([2, 5].as_slice()),
            Arc::from([1.05, 1.10].as_slice()),
        )
        .unwrap();
        let expected = [
            (0, 1.0, 1.0),
            (1, 1.0, 1.0),
            (2, 1.05, 1.0),
            (3, 1.1025, 1.05),
            (4, 1.157_625, 1.1025),
            (5, 1.215_506_25, 1.157_625),
            (6, 1.276_281_562_5, 1.273_387_5),
        ];
        for (yr, exp_def, exp_g) in expected {
            let d = calc_default_growth_factor(5.0, yr).unwrap();
            let gf = g.factor_for_year(yr).unwrap();
            assert!((d - exp_def).abs() < 1e-12, "yr={yr} def={d}");
            assert!((gf - exp_g).abs() < 1e-12, "yr={yr} g={gf}");
        }
    }

    #[test]
    fn cursor_matches_evaluate_bitwise_on_duplicate_knots_and_exact_knots() {
        // `0.1_f64 + 1.0 * (0.3_f64 - 0.1_f64)` != `0.3_f64` in IEEE 754, and
        // `hours = [1.0, 2.0, 2.0, 3.0]` has a repeated timestamp at `hr = 2.0`.
        let dup_profile = DistLoadProfile::new(
            "dup_knots",
            DistProfileSchedule::ExplicitHours {
                hours: Arc::from([1.0, 2.0, 2.0, 3.0].as_slice()),
            },
            Arc::from([0.1, 0.3, 0.7, 0.9].as_slice()),
            Some(Arc::from([0.2, 0.6, 1.4, 1.8].as_slice())),
            DistProfileMeaning::Multiplier,
            DistProfilePrecision::Float64,
            DistSamplingPolicy::OpenDssCapiV014,
        )
        .unwrap();

        // Direct jump from default hint (0) to `hr = 2.0` must agree with `evaluate()` (`0.7`).
        let t_two = SimulationInstant::from_seconds_f64(2.0 * 3_600.0).unwrap();
        let mut fresh_cursor = dup_profile.cursor();
        let seq_two = fresh_cursor.evaluate(&dup_profile, t_two);
        let dir_two = dup_profile.evaluate(t_two);
        assert_eq!(seq_two.p.to_bits(), dir_two.p.to_bits());
        assert_eq!(seq_two.p.to_bits(), 0.7_f64.to_bits());
        assert_eq!(seq_two.q.unwrap().to_bits(), 1.4_f64.to_bits());

        let instants_hr = [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 2.0, 1.0, 2.0];
        let mut cursor = dup_profile.cursor();
        for hr in instants_hr {
            let t = SimulationInstant::from_seconds_f64(hr * 3_600.0).unwrap();
            let direct = dup_profile.evaluate(t);
            let via_cursor = cursor.evaluate(&dup_profile, t);
            assert_eq!(
                via_cursor.p.to_bits(),
                direct.p.to_bits(),
                "p bit mismatch at hr={hr}"
            );
            assert_eq!(
                via_cursor.q.unwrap().to_bits(),
                direct.q.unwrap().to_bits(),
                "q bit mismatch at hr={hr}"
            );
        }

        // Strict knots whose IEEE-754 `a + 1.0 * (b - a)` differs in the ULP from `b`.
        let exact_profile = DistLoadProfile::new(
            "exact_knots",
            DistProfileSchedule::ExplicitHours {
                hours: Arc::from([1.0, 2.0, 3.0].as_slice()),
            },
            Arc::from([0.1, 0.3, 0.7].as_slice()),
            Some(Arc::from([0.1, 0.3, 0.7].as_slice())),
            DistProfileMeaning::Multiplier,
            DistProfilePrecision::Float64,
            DistSamplingPolicy::OpenDssCapiV014,
        )
        .unwrap();
        let mut exact_cursor = exact_profile.cursor();
        for (hr, exp) in [(1.0, 0.1_f64), (2.0, 0.3_f64), (3.0, 0.7_f64)] {
            let t = SimulationInstant::from_seconds_f64(hr * 3_600.0).unwrap();
            let direct = exact_profile.evaluate(t);
            let via_cursor = exact_cursor.evaluate(&exact_profile, t);
            assert_eq!(direct.p.to_bits(), exp.to_bits());
            assert_eq!(via_cursor.p.to_bits(), exp.to_bits());
            assert_eq!(via_cursor.q.unwrap().to_bits(), exp.to_bits());
        }
    }
}

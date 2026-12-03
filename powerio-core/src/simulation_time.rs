use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

use crate::Error;

const NANOS_PER_SECOND: u64 = 1_000_000_000;
const NANOS_PER_SECOND_U128: u128 = 1_000_000_000;
const SECONDS_PER_HOUR: u64 = 3_600;
const SECONDS_PER_HOUR_F64: f64 = 3_600.0;
// `u64::MAX as f64` rounds up to `2^64` (`18_446_744_073_709_551_616.0`), so reject `>= 2^64`.
const TWO_POW_64_F64: f64 = 18_446_744_073_709_551_616.0;

/// Checked nonnegative simulation duration with exact second and nanosecond parts.
///
/// Converting a floating-point duration in seconds rounds the fractional second
/// component to the nearest nanosecond (`0.5 ns` rounds away from zero via
/// [`f64::round`]) and carries `1_000_000_000 ns` into the integer second count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SimulationDuration {
    seconds: u64,
    nanoseconds: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSimulationDuration {
    seconds: u64,
    nanoseconds: u32,
}

impl<'de> Deserialize<'de> for SimulationDuration {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawSimulationDuration::deserialize(deserializer)?;
        Self::new(raw.seconds, raw.nanoseconds).map_err(serde::de::Error::custom)
    }
}

impl SimulationDuration {
    /// Zero simulation duration (`0 s`).
    pub const ZERO: Self = Self {
        seconds: 0,
        nanoseconds: 0,
    };

    /// Construct a simulation duration from whole seconds and subsecond nanoseconds.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` when `nanoseconds >= 1_000_000_000`.
    pub fn new(seconds: u64, nanoseconds: u32) -> Result<Self, Error> {
        if u64::from(nanoseconds) >= NANOS_PER_SECOND {
            return Err(Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_INVALID,
                format!(
                    "simulation duration subsecond nanoseconds {nanoseconds} must be less than {NANOS_PER_SECOND}"
                ),
            ));
        }
        Ok(Self {
            seconds,
            nanoseconds,
        })
    }

    /// Convert a nonnegative finite floating-point number of seconds into a
    /// checked simulation duration, rounding the fractional remainder to the
    /// nearest nanosecond.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` for negative or nonfinite
    /// values, or `VALIDATE.SIMULATION_TIME.OVERFLOW` when the duration exceeds
    /// [`u64::MAX`] seconds.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    pub fn from_seconds_f64(seconds: f64) -> Result<Self, Error> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_INVALID,
                format!("simulation duration seconds ({seconds}) must be finite and nonnegative"),
            ));
        }
        let whole_f = seconds.trunc();
        if whole_f >= TWO_POW_64_F64 {
            return Err(Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                "simulation duration overflows u64 seconds",
            ));
        }
        let whole = whole_f as u64;
        let frac = seconds - whole_f;
        let rounded_nanos = (frac * (NANOS_PER_SECOND as f64)).round() as u64;
        if rounded_nanos >= NANOS_PER_SECOND {
            let carried = whole.checked_add(1).ok_or_else(|| {
                Error::new(
                    &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                    "simulation duration overflows u64 seconds after nanosecond rounding",
                )
            })?;
            Ok(Self {
                seconds: carried,
                nanoseconds: 0,
            })
        } else {
            Ok(Self {
                seconds: whole,
                nanoseconds: rounded_nanos as u32,
            })
        }
    }

    /// Convert a nonnegative finite floating-point number of hours into a
    /// checked simulation duration.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` for negative or nonfinite
    /// hours, or `VALIDATE.SIMULATION_TIME.OVERFLOW` when the converted seconds
    /// overflow [`u64::MAX`].
    pub fn from_hours_f64(hours: f64) -> Result<Self, Error> {
        if !hours.is_finite() || hours < 0.0 {
            return Err(Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_INVALID,
                format!("simulation duration hours ({hours}) must be finite and nonnegative"),
            ));
        }
        let seconds = hours * SECONDS_PER_HOUR_F64;
        if !seconds.is_finite() {
            return Err(Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                "simulation duration hours overflow floating-point seconds",
            ));
        }
        Self::from_seconds_f64(seconds)
    }

    /// Convert a standard library [`Duration`] into a [`SimulationDuration`].
    #[must_use]
    pub const fn from_std(duration: Duration) -> Self {
        Self {
            seconds: duration.as_secs(),
            nanoseconds: duration.subsec_nanos(),
        }
    }

    /// Convert this duration into a standard library [`Duration`].
    #[must_use]
    pub const fn to_std(self) -> Duration {
        Duration::new(self.seconds, self.nanoseconds)
    }

    /// Whole seconds in this duration.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        self.seconds
    }

    /// Subsecond remainder in nanoseconds (`0..1_000_000_000`).
    #[must_use]
    pub const fn subsec_nanos(self) -> u32 {
        self.nanoseconds
    }

    /// Whether this duration equals zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.seconds == 0 && self.nanoseconds == 0
    }

    /// Total duration in `f64` seconds.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn as_seconds_f64(self) -> f64 {
        (self.seconds as f64) + f64::from(self.nanoseconds) / (NANOS_PER_SECOND as f64)
    }

    /// Total duration in `f64` hours.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn as_hours_f64(self) -> f64 {
        let whole_hours = self.seconds / SECONDS_PER_HOUR;
        let rem_secs = self.seconds % SECONDS_PER_HOUR;
        (whole_hours as f64)
            + ((rem_secs as f64) + f64::from(self.nanoseconds) / (NANOS_PER_SECOND as f64))
                / SECONDS_PER_HOUR_F64
    }

    fn total_nanos(self) -> u128 {
        u128::from(self.seconds) * NANOS_PER_SECOND_U128 + u128::from(self.nanoseconds)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn from_total_nanos(total: u128) -> Result<Self, Error> {
        let secs = total / NANOS_PER_SECOND_U128;
        let nanos = (total % NANOS_PER_SECOND_U128) as u32;
        let seconds = u64::try_from(secs).map_err(|_| {
            Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                "simulation duration exceeds u64 seconds",
            )
        })?;
        Ok(Self {
            seconds,
            nanoseconds: nanos,
        })
    }

    /// Checked sum of two simulation durations.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.OVERFLOW` if the sum exceeds [`u64::MAX`] seconds.
    pub fn checked_add(self, rhs: Self) -> Result<Self, Error> {
        let sum = self
            .total_nanos()
            .checked_add(rhs.total_nanos())
            .ok_or_else(|| {
                Error::new(
                    &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                    "simulation duration addition overflowed",
                )
            })?;
        Self::from_total_nanos(sum)
    }

    /// Checked difference `self - rhs`.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` if `rhs > self`.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, Error> {
        let diff = self
            .total_nanos()
            .checked_sub(rhs.total_nanos())
            .ok_or_else(|| {
                Error::new(
                    &crate::codes::VALIDATE_SIMULATION_TIME_INVALID,
                    "cannot subtract a larger simulation duration from a smaller one",
                )
            })?;
        Self::from_total_nanos(diff)
    }

    /// Checked product of a simulation duration and a step count.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.OVERFLOW` if `self * count` exceeds [`u64::MAX`] seconds.
    pub fn checked_mul(self, count: u64) -> Result<Self, Error> {
        let product = self
            .total_nanos()
            .checked_mul(u128::from(count))
            .ok_or_else(|| {
                Error::new(
                    &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                    "simulation step multiplication overflowed",
                )
            })?;
        Self::from_total_nanos(product)
    }
}

impl fmt::Display for SimulationDuration {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.nanoseconds == 0 {
            write!(formatter, "{}s", self.seconds)
        } else {
            write!(formatter, "{}.{:09}s", self.seconds, self.nanoseconds)
        }
    }
}

/// Checked simulation instant measured from the simulation origin (`t = 0`).
///
/// Distinct from [`crate::TimePoint`], whose string label is an uninterpreted
/// identifier and never a parsed timestamp.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SimulationInstant {
    offset: SimulationDuration,
}

impl SimulationInstant {
    /// Simulation origin (`0 s`).
    pub const ZERO: Self = Self {
        offset: SimulationDuration::ZERO,
    };

    /// Construct a simulation instant from its elapsed offset since origin.
    #[must_use]
    pub const fn from_duration(offset: SimulationDuration) -> Self {
        Self { offset }
    }

    /// Construct a simulation instant from whole seconds and subsecond nanoseconds.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` when `nanoseconds >= 1_000_000_000`.
    pub fn from_parts(seconds: u64, nanoseconds: u32) -> Result<Self, Error> {
        Ok(Self {
            offset: SimulationDuration::new(seconds, nanoseconds)?,
        })
    }

    /// Construct a simulation instant from nonnegative floating-point seconds.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` for negative or nonfinite
    /// seconds, or `VALIDATE.SIMULATION_TIME.OVERFLOW` on overflow.
    pub fn from_seconds_f64(seconds: f64) -> Result<Self, Error> {
        Ok(Self {
            offset: SimulationDuration::from_seconds_f64(seconds)?,
        })
    }

    /// Construct a simulation instant from OpenDSS `(hour, sec)` coordinates,
    /// carrying `seconds >= 3600.0` cleanly into elapsed hours.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` for negative or nonfinite
    /// `seconds`, or `VALIDATE.SIMULATION_TIME.OVERFLOW` if `hour * 3600 + seconds`
    /// exceeds [`u64::MAX`] seconds.
    pub fn from_hour_and_seconds(hour: u64, seconds: f64) -> Result<Self, Error> {
        let hour_secs = hour.checked_mul(SECONDS_PER_HOUR).ok_or_else(|| {
            Error::new(
                &crate::codes::VALIDATE_SIMULATION_TIME_OVERFLOW,
                "simulation hour overflows u64 seconds",
            )
        })?;
        let base = SimulationDuration::new(hour_secs, 0)?;
        let extra = SimulationDuration::from_seconds_f64(seconds)?;
        Ok(Self {
            offset: base.checked_add(extra)?,
        })
    }

    /// Elapsed offset since the simulation origin.
    #[must_use]
    pub const fn offset(self) -> SimulationDuration {
        self.offset
    }

    /// Elapsed whole seconds since the simulation origin.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        self.offset.seconds()
    }

    /// Subsecond remainder in nanoseconds (`0..1_000_000_000`).
    #[must_use]
    pub const fn subsec_nanos(self) -> u32 {
        self.offset.subsec_nanos()
    }

    /// Elapsed time in `f64` seconds.
    #[must_use]
    pub fn as_seconds_f64(self) -> f64 {
        self.offset.as_seconds_f64()
    }

    /// Elapsed time in `f64` hours (`DblHour`).
    #[must_use]
    pub fn as_hours_f64(self) -> f64 {
        self.offset.as_hours_f64()
    }

    /// Decompose this instant into OpenDSS `(hour, sec)` coordinates with
    /// `0.0 <= sec < 3600.0`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn dss_hour_and_seconds(self) -> (u64, f64) {
        let hour = self.offset.seconds() / SECONDS_PER_HOUR;
        let rem_secs = self.offset.seconds() % SECONDS_PER_HOUR;
        let sec =
            (rem_secs as f64) + f64::from(self.offset.subsec_nanos()) / (NANOS_PER_SECOND as f64);
        (hour, sec)
    }

    /// Advance this instant by `step`.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.OVERFLOW` on `u64` second overflow.
    pub fn checked_add(self, step: SimulationDuration) -> Result<Self, Error> {
        Ok(Self {
            offset: self.offset.checked_add(step)?,
        })
    }

    /// Advance this instant by `step_count` multiples of `step`.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.OVERFLOW` if `step * step_count` or
    /// `self + step * step_count` overflows.
    pub fn checked_advance(self, step: SimulationDuration, step_count: u64) -> Result<Self, Error> {
        let delta = step.checked_mul(step_count)?;
        self.checked_add(delta)
    }

    /// Elapsed duration since `earlier`.
    ///
    /// # Errors
    /// Returns `VALIDATE.SIMULATION_TIME.INVALID` if `earlier > self`.
    pub fn checked_duration_since(self, earlier: Self) -> Result<SimulationDuration, Error> {
        self.offset.checked_sub(earlier.offset)
    }
}

impl fmt::Display for SimulationInstant {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.offset.fmt(formatter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_parts_and_json_roundtrip_enforce_nanosecond_bounds() {
        let dt = SimulationDuration::new(900, 500_000_000).unwrap();
        assert_eq!(dt.seconds(), 900);
        assert_eq!(dt.subsec_nanos(), 500_000_000);
        assert!((dt.as_seconds_f64() - 900.5).abs() < 1e-12);

        let instant = SimulationInstant::from_duration(dt);
        let encoded = serde_json::to_string(&instant).unwrap();
        let decoded: SimulationInstant = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, instant);

        let err = SimulationDuration::new(1, 1_000_000_000).unwrap_err();
        assert_eq!(
            err.diagnostics()[0].code(),
            "VALIDATE.SIMULATION_TIME.INVALID"
        );

        let bad_json = r#"{"offset":{"seconds":1,"nanoseconds":1000000000}}"#;
        assert!(serde_json::from_str::<SimulationInstant>(bad_json).is_err());
    }

    #[test]
    fn floating_point_seconds_and_dss_hour_seconds_convert_cleanly() {
        let half_sec = SimulationDuration::from_seconds_f64(0.5).unwrap();
        assert_eq!(half_sec, SimulationDuration::new(0, 500_000_000).unwrap());

        let carried = SimulationDuration::from_seconds_f64(1.999_999_999_6).unwrap();
        assert_eq!(carried, SimulationDuration::new(2, 0).unwrap());

        let t = SimulationInstant::from_hour_and_seconds(2, 3_630.25).unwrap();
        assert_eq!(t.dss_hour_and_seconds(), (3, 30.25));
        assert!((t.as_hours_f64() - (3.0 + 30.25 / 3600.0)).abs() < 1e-15);

        for bad in [-0.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = SimulationDuration::from_seconds_f64(bad).unwrap_err();
            assert_eq!(
                err.diagnostics()[0].code(),
                "VALIDATE.SIMULATION_TIME.INVALID"
            );
        }
    }

    #[test]
    fn advance_and_overflow_fail_precisely() {
        let t0 = SimulationInstant::from_parts(3_600, 0).unwrap();
        let dt = SimulationDuration::new(3_600, 0).unwrap();
        assert_eq!(t0.checked_advance(dt, 0).unwrap(), t0);
        assert_eq!(
            t0.checked_advance(dt, 3).unwrap(),
            SimulationInstant::from_parts(14_400, 0).unwrap()
        );

        let huge = SimulationDuration::new(u64::MAX / 2 + 1, 0).unwrap();
        let err = SimulationInstant::ZERO
            .checked_advance(huge, 2)
            .unwrap_err();
        assert_eq!(
            err.diagnostics()[0].code(),
            "VALIDATE.SIMULATION_TIME.OVERFLOW"
        );
    }
}

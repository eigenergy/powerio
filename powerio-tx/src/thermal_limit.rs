//! Numeric rating checks and format-boundary conversions.

use crate::network::{BranchRatingSet, Extras};
use serde_json::Value;

use crate::{Error, Result};

pub(crate) fn validate(value: f64) -> Result<f64> {
    if value >= 0.0 {
        Ok(value)
    } else {
        Err(Error::InvalidThermalLimit { magnitude: value })
    }
}

pub(crate) fn finite(value: f64) -> Result<f64> {
    if value.is_finite() {
        validate(value)
    } else {
        Err(Error::InvalidThermalLimit { magnitude: value })
    }
}

/// Optional fields in exchange formats omit an infinite bound.
pub(crate) fn as_option(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

/// The inverse of [`as_option`]: an absent rating imposes no bound.
pub(crate) fn from_option(value: Option<f64>) -> Result<f64> {
    value.map_or(Ok(f64::INFINITY), finite)
}

/// Decode a JSON rating. Null is unlimited, zero is finite and a
/// nonnumeric value is foreign to this codec. The caller decides whether
/// an absent key is allowed and where to report invalid magnitudes.
pub(crate) fn json_rating(value: &Value) -> Option<f64> {
    match value {
        Value::Null => Some(f64::INFINITY),
        _ => value.as_f64().filter(|n| n.is_finite()),
    }
}

/// PowerModels and egret use JSON null for unlimited ratings. IR uses
/// its own serializer, including the string "Infinity" in typed extras.
pub(crate) fn write_sets(sets: &[BranchRatingSet]) -> Value {
    serde_json::to_value(sets).expect("rating sets are plain JSON data")
}

/// A foreign extension must survive intact, even if only the last entry
/// is malformed. Validate the complete array before moving any names.
/// Negative numbers remain typed for the network's thermal-limit check.
pub(crate) fn take_sets(extras: &mut Extras) -> Option<Vec<BranchRatingSet>> {
    let rows = extras.get_mut("rating_sets")?.as_array_mut()?;
    // Keep small sets exact and match Serde's 1 MiB initial allocation
    // ceiling for an untrusted length. Valid larger arrays grow as needed.
    let capacity = rows.len().min((1 << 20) / size_of::<BranchRatingSet>());
    let mut sets = Vec::with_capacity(capacity);
    for row in &*rows {
        // Serde accepts both named and positional struct fields.
        let (name, rate) = match row {
            Value::Object(map) => (map.get("name")?, map.get("rate_mva")?),
            Value::Array(pair) if pair.len() == 2 => (&pair[0], &pair[1]),
            _ => return None,
        };
        name.as_str()?;
        sets.push(BranchRatingSet::new(String::new(), json_rating(rate)?));
    }
    for (row, set) in rows.iter_mut().zip(&mut sets) {
        let name = if row.is_array() {
            row.get_mut(0)
        } else {
            row.get_mut("name")
        };
        let Some(Value::String(name)) = name else {
            unreachable!("checked above")
        };
        set.name = std::mem::take(name);
    }
    extras.remove("rating_sets");
    Some(sets)
}

/// Formats such as MATPOWER use zero to mean no bound.
pub(crate) fn from_zero_unlimited(value: f64) -> Result<f64> {
    validate(value).map(|value| if value == 0.0 { f64::INFINITY } else { value })
}

/// The inverse of [`from_zero_unlimited`]: an unlimited rating is written as
/// zero. A zero bound becomes indistinguishable from no bound, which
/// `append_emit_warnings` reports for these formats.
pub(crate) fn to_zero_unlimited(value: f64) -> f64 {
    as_option(value).unwrap_or(0.0)
}

pub(crate) fn scaled(value: f64, factor: f64) -> Result<f64> {
    validate(value)?;
    if !factor.is_finite() || factor <= 0.0 {
        return Err(Error::InvalidThermalLimit { magnitude: factor });
    }
    if value == f64::INFINITY {
        return Ok(value);
    }
    let result = finite(value * factor)?;
    if value > 0.0 && result == 0.0 {
        return Err(Error::InvalidThermalLimit { magnitude: result });
    }
    Ok(result)
}

#[cfg(test)]
pub(crate) fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual == f64::INFINITY && expected == f64::INFINITY)
            || (actual - expected).abs() < tolerance,
        "{actual} != {expected}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_rating_deserialization_preserves_numeric_zero() {
        assert_eq!(json_rating(&Value::Null), Some(f64::INFINITY));
        assert_eq!(json_rating(&0.into()), Some(0.0));
        assert_eq!(json_rating(&12.5.into()), Some(12.5));
        assert_eq!(json_rating(&"Infinity".into()), None);
    }

    #[test]
    fn rating_sets_require_every_rate_and_preserve_foreign_extensions() {
        use serde_json::json;
        let mut extras = Extras::new();
        for invalid in [
            json!({"name":"missing"}),
            json!({"name":"text","rate_mva":"Infinity"}),
            json!(["extra", 0, 1]),
            json!({"name":2, "rate_mva":null}),
        ] {
            let rows = json!([{"name":"first","rate_mva":null}, invalid]);
            extras.insert("rating_sets".into(), rows.clone());
            assert!(take_sets(&mut extras).is_none());
            assert_eq!(extras["rating_sets"], rows);
        }
        extras.insert(
            "rating_sets".into(),
            json!([{"name":"limit","rate_mva":null},["zero",-0.0],["negative",-2]]),
        );
        let sets = take_sets(&mut extras).unwrap();
        assert_eq!(extras, Extras::new());
        assert_eq!(sets[1].rate_mva.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(
            write_sets(&sets).to_string(),
            serde_json::to_string(&sets).unwrap()
        );
        assert_eq!(
            write_sets(&sets),
            json!([{"name":"limit","rate_mva":null},{"name":"zero","rate_mva":-0.0},{"name":"negative","rate_mva":-2.0}])
        );
    }

    #[test]
    fn zero_and_infinity_keep_their_meaning_when_scaled() {
        assert_eq!(scaled(0.0, 0.01).unwrap(), 0.0);
        assert_eq!(scaled(f64::INFINITY, 0.01).unwrap(), f64::INFINITY);
        assert_eq!(scaled(150.0, 0.01).unwrap(), 1.5);
        assert_eq!(from_zero_unlimited(0.0).unwrap(), f64::INFINITY);
        for value in [-1.0, f64::NAN, f64::NEG_INFINITY] {
            assert!(validate(value).is_err());
        }
        assert!(scaled(f64::MAX, 2.0).is_err());
        assert!(scaled(f64::from_bits(1), 0.25).is_err());
        for factor in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(scaled(0.0, factor).is_err());
            assert!(scaled(f64::INFINITY, factor).is_err());
        }
    }
}

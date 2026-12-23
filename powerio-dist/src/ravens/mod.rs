//! MG-RAVENS JSON import and export for the multiconductor
//! [`MulticonductorNetwork`](crate::model::MulticonductorNetwork).
//!
//! MG-RAVENS (<https://github.com/lanl-ansi/MG-RAVENS>, Apache-2.0) is the
//! LANL/Triad microgrid data schema: one JSON document of name-keyed hash
//! tables nested under the CIM class hierarchy, with `Ravens.cimObjectType`
//! naming each object's concrete class and `Class::'name'` strings pointing
//! between tables. Values are SI (volts, watts, ohms, meters) and radians.
//!
//! This is the multiconductor sibling of the balanced MG-RAVENS support in
//! the `powerio-tx` crate: that reader takes the MATPOWER-derived transmission
//! profile and refuses documents with per-phase detail; this one takes the
//! OpenDSS-derived distribution profile — `ACLineSegmentPhase`,
//! `EnergyConsumerPhase`, `PerLengthPhaseImpedance` matrices,
//! `TransformerTank` ends with catalog `TransformerEndInfo` records,
//! `EnergySource` Thevenin sources — and refuses the balanced profile's
//! markers, pointing back. Because it lands in `MulticonductorNetwork`, a
//! RAVENS feeder converts to OpenDSS `.dss`, PowerModelsDistribution
//! ENGINEERING JSON, BMOPF JSON, and distribution CIM through the same
//! [`DistTargetFormat`](crate::DistTargetFormat) machinery as every other
//! distribution source, and any of those convert into RAVENS.
//!
//! The writer emits deterministic UUID-shaped mRIDs derived from class and
//! name (imported mRIDs pass through the `ravens_mrid` extras), so write,
//! read, write is byte stable; a parse retains its source on the module for
//! the byte-exact echo tier.
//!
//! The reader's findings use the `READ.RAVENS_DIST.*` codes and the writer's the
//! `EMIT.RAVENS_DIST.*` codes of [`crate::diagnostics`]. The vocabulary the two
//! profiles share (the profile markers, deterministic mRIDs, and the phase
//! kinds) is [`powerio_core::cim`]; the balanced profile is read and written
//! by `powerio-tx`, and `powerio-tnd` routes a document to its profile.
//!
//! # Phase convention
//!
//! CIM `SinglePhaseKind`/`PhaseCode` letters map to the wire-coordinate
//! terminal names (OpenDSS node numbers) the rest of the crate uses:
//! `A`→`1`, `B`→`2`, `C`→`3`, `N`→`4`, and the split-phase secondary codes
//! `s1`/`s2`→`1`/`2`.

mod neutral;
pub(crate) mod read;
mod source;
mod write;

/// Parse a distribution MG-RAVENS file using the explicitly supplied OpenDSS
/// feeder to identify missing neutrals. Only matching lines and positions
/// supply conductors. The module retains the original RAVENS source.
///
/// # Errors
/// Either input cannot be read or the RAVENS input has an invalid profile.
pub fn parse_with_opendss(
    source: powerio_core::Source,
    opendss: &powerio_core::Source,
    limits: crate::DssReadLimits,
) -> Result<powerio_core::PioModule<crate::MulticonductorNetwork>, powerio_core::Error> {
    let companion =
        crate::dss::geometry::companion::Companion::read(opendss, limits).map_err(|err| {
            powerio_core::Error::new(err.code(), err.to_string()).with_source(opendss.clone())
        })?;
    crate::convert::parse_configured(
        source.with_format(powerio_core::FormatId::new("ravens-json")?),
        limits,
        crate::cim::CimReadOptions::default(),
        Some(&companion),
    )
}

pub(crate) use write::emit_ravens_json_text;

/// Extras key carrying an imported `IdentifiedObject.mRID`. Prefixed like
/// `pmd_*` so the other writers treat it as converter bookkeeping, not data.
pub(crate) const MRID_KEY: &str = "ravens_mrid";

/// The distribution CIM reader's extras key for the same
/// `IdentifiedObject.mRID`; the writer reuses it for every element but a
/// transformer, and the CIM writer reads [`MRID_KEY`] back the same way.
pub(crate) const CIM_MRID_KEY: &str = "cim_mrid";

/// Extras key carrying `Switch.normalOpen` when it differs from the live
/// state (the typed model only has `open`).
pub(crate) const NORMAL_OPEN_KEY: &str = "ravens_normal_open";

/// A deterministic mRID for an element with no imported id: the shared CIM
/// derivation under the MG-RAVENS namespace, the same one the balanced
/// profile writer in `powerio-tx` uses. The upstream converters write a
/// fresh random UUID per run; a name-derived id keeps canonical output
/// idempotent (write, parse, write is byte stable) and diffs meaningful.
/// When the element carries a round-tripped source mRID in its extras, the
/// caller passes that through instead.
pub(crate) fn det_mrid(kind: &str, name: &str) -> String {
    powerio_core::cim::deterministic_mrid(powerio_core::cim::ravens::NAMESPACE, kind, name)
}

/// Split a trailing digit run so hash keys order numerically (`line10` after
/// `line2`); the upstream converters number elements, and hash tables carry
/// no order of their own.
pub(crate) fn natural_key(name: &str) -> (String, u64, String) {
    let stem_len = name.len() - name.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (stem, digits) = name.split_at(stem_len);
    (
        stem.to_owned(),
        digits.parse().unwrap_or(0),
        name.to_owned(),
    )
}

// The phase vocabulary is the shared CIM one, so a terminal named by a BMOPF
// convention (`a`, `b`, `c`, `n`) and one named by an OpenDSS node number
// write the same letters, and the cim-dist writer agrees.
pub(crate) use powerio_core::cim::{expand_phase_code, phase_terminal, terminal_phase};

/// Concrete switch classes accepted from CIM-derived RAVENS documents.
pub(crate) const SWITCH_CLASSES: &[&str] = &[
    "Switch",
    "ProtectedSwitch",
    "LoadBreakSwitch",
    "Breaker",
    "Recloser",
    "Cut",
    "Fuse",
    "Disconnector",
    "GroundDisconnector",
    "Sectionaliser",
    "Jumper",
];
pub(crate) const SWITCH_CLASS_KEY: &str = "ravens_switch_class";

/// Schedule choices for the one native EnergyConsumer.LoadProfile pointer.
fn profile_schedules(
    profile: &serde_json::Map<String, serde_json::Value>,
) -> impl Iterator<Item = &str> + Clone {
    [
        "EnergyConnectionProfile.dssDaily",
        "EnergyConnectionProfile.dssYearly",
        "EnergyConnectionProfile.dssDuty",
    ]
    .into_iter()
    .filter_map(|key| profile.get(key)?.as_str())
}

/// Bound pairwise winding tests and dense conductor matrices on input and output.
const MAX_MATRIX_DIM: usize = 64;

/// OpenDSS-derived files store the ratio in step and 100 times that ratio
/// in the increment. Standard CIM uses the step position and a percent increment.
fn tap_ratio(row: &serde_json::Map<String, serde_json::Value>) -> f64 {
    let number = |key: &str| row.get(key).and_then(serde_json::Value::as_f64);
    let neutral = number("TapChanger.neutralStep").unwrap_or(0.0);
    let increment = number("RatioTapChanger.stepVoltageIncrement");
    let step = number("TapChanger.step").unwrap_or(neutral);
    if increment.is_some_and(|v| (v - 100.0 * step).abs() <= 1e-10 && step > 0.0)
        || increment.is_none() && (0.5..=1.5).contains(&step)
    {
        step
    } else {
        1.0 + (step - neutral) * increment.unwrap_or(0.0) / 100.0
    }
}

/// Native phase labels identify the branch for a delta injection.
fn channel_labels(
    configuration: crate::Configuration,
    map: &[String],
    n: usize,
) -> Option<Vec<&'static str>> {
    let neutral = map.iter().position(|t| crate::cim::is_wire_neutral(t));
    let channels = crate::calc_connection_channels(configuration, map.len(), n, neutral).ok()?;
    channels
        .into_iter()
        .map(|channel| {
            let from = terminal_phase(&map[channel.from])?;
            let to = channel.to.and_then(|i| terminal_phase(&map[i]));
            match (from, to) {
                (phase, None | Some("N")) | ("N", Some(phase)) => Some(phase),
                ("A", Some("B")) | ("B", Some("A")) => Some("A"),
                ("B", Some("C")) | ("C", Some("B")) => Some("B"),
                ("A", Some("C")) | ("C", Some("A")) => Some("C"),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn det_mrid_is_a_stable_version_5_uuid() {
        let a = det_mrid("ACLineSegment", "ohline");
        assert_eq!(a, det_mrid("ACLineSegment", "ohline"));
        assert_ne!(a, det_mrid("ACLineSegment", "quad"));
        assert_eq!(a.len(), 36);
        assert_eq!(a.as_bytes()[14], b'5', "version nibble: {a}");
    }

    #[test]
    fn natural_keys_order_numerically() {
        let mut names = vec!["line10", "line2", "line1"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(names, ["line1", "line2", "line10"]);
    }
}

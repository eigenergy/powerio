//! Exact data types for PowerIO IR. Runtime types do not derive this
//! layout; the mapping in [`super::convert`] is the one bridge.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use serde::de::{DeserializeSeed, Error as _, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use powerio_core::limits;

use crate::BalancedNetwork;
use powerio_dist::MulticonductorNetwork;

#[cfg(feature = "schema")]
use schemars::JsonSchema;

/// JSON has no nonfinite number literals. PowerIO spells them as
/// `"Infinity"`, `"-Infinity"`, or `"NaN"` instead of turning valid open
/// bounds into `null`; `null` is not a number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoredF64(pub f64);

impl Serialize for StoredF64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            value if value.is_finite() => serializer.serialize_f64(value),
            value if value == f64::INFINITY => serializer.serialize_str("Infinity"),
            value if value == f64::NEG_INFINITY => serializer.serialize_str("-Infinity"),
            _ => serializer.serialize_str("NaN"),
        }
    }
}

struct StoredF64Visitor;

impl Visitor<'_> for StoredF64Visitor {
    type Value = StoredF64;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON number or \"Infinity\", \"-Infinity\", or \"NaN\"")
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
        Ok(StoredF64(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        #[allow(clippy::cast_precision_loss)]
        Ok(StoredF64(value as f64))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        #[allow(clippy::cast_precision_loss)]
        Ok(StoredF64(value as f64))
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
        match value {
            "Infinity" => Ok(StoredF64(f64::INFINITY)),
            "-Infinity" => Ok(StoredF64(f64::NEG_INFINITY)),
            "NaN" => Ok(StoredF64(f64::NAN)),
            _ => Err(E::custom(format!("invalid stored float `{value}`"))),
        }
    }
}

impl<'de> Deserialize<'de> for StoredF64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StoredF64Visitor)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for StoredF64 {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("StoredF64")
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        // The stated union: a JSON number, or exactly the three nonfinite
        // spellings. `null` is not a number.
        schemars::json_schema!({
            "anyOf": [
                {"type": "number"},
                {"enum": ["Infinity", "-Infinity", "NaN"]}
            ]
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Producer {
    pub name: String,
    pub version: String,
}

// Decode time bounds: every sequence, map, and string in a PowerIO IR record is
// refused or truncated at its limit while it is decoded, before the full
// collection has been retained, matching the core record representation.
fn bounded_identifier<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    limits::BoundedStr {
        what: "record identifier",
        max_bytes: limits::MAX_IDENTIFIER_BYTES,
    }
    .deserialize(deserializer)
}

fn bounded_code<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    limits::BoundedStr {
        what: "diagnostic code",
        max_bytes: limits::MAX_DIAGNOSTIC_CODE_BYTES,
    }
    .deserialize(deserializer)
}

fn truncated_message<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    deserializer.deserialize_str(limits::TruncatedStr {
        max_bytes: limits::MAX_DIAGNOSTIC_MESSAGE_DECODE_BYTES,
    })
}

fn bounded_target<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    limits::BoundedStr {
        what: "record target",
        max_bytes: limits::MAX_DIAGNOSTIC_TARGET_BYTES,
    }
    .deserialize(deserializer)
}

fn bounded_opt_target<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    struct OptTarget;
    impl<'de> Visitor<'de> for OptTarget {
        type Value = Option<String>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded target string or null")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> Result<Self::Value, D2::Error> {
            bounded_target(deserializer).map(Some)
        }
    }
    deserializer.deserialize_option(OptTarget)
}

fn bounded_name<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    bounded_identifier(deserializer)
}

fn bounded_opt_action<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    struct OptAction;
    impl<'de> Visitor<'de> for OptAction {
        type Value = Option<String>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded suggested action string or null")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> Result<Self::Value, D2::Error> {
            truncated_message(deserializer).map(Some)
        }
    }
    deserializer.deserialize_option(OptAction)
}

fn bounded_btree_map<'de, D: Deserializer<'de>>(
    deserializer: D,
    what: &'static str,
    max_keys: usize,
) -> Result<BTreeMap<String, serde_json::Value>, D::Error> {
    let map = limits::bounded_json_map(
        deserializer,
        what,
        max_keys,
        limits::MAX_IDENTIFIER_BYTES,
        |key| !key.is_empty() && !key.contains('\0'),
    )?;
    Ok(map.into_iter().collect())
}

fn bounded_details<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, serde_json::Value>, D::Error> {
    bounded_btree_map(
        deserializer,
        "detail keys",
        limits::MAX_DIAGNOSTIC_DETAIL_KEYS,
    )
}

fn bounded_parameters<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, serde_json::Value>, D::Error> {
    bounded_btree_map(
        deserializer,
        "parameter keys",
        limits::MAX_HISTORY_PARAMETERS,
    )
}

// Writing can borrow a large retained document directly. Reads always own
// the bounded map, independent of the input buffer.
type Extensions<'a> = Cow<'a, BTreeMap<String, serde_json::Value>>;

fn bounded_extensions<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Extensions<'static>, D::Error> {
    bounded_btree_map(
        deserializer,
        "extension keys",
        limits::MAX_MODULE_EXTENSION_KEYS,
    )
    .map(Cow::Owned)
}

fn bounded_diagnostic_spans<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SourceSpan>, D::Error> {
    limits::bounded_vec(deserializer, "source spans", limits::MAX_DIAGNOSTIC_SPANS)
}

fn bounded_map_spans<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SourceSpan>, D::Error> {
    limits::bounded_vec(deserializer, "source spans", limits::MAX_SOURCE_MAP_SPANS)
}

fn bounded_related<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<DiagnosticId>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "related diagnostics",
        limits::MAX_DIAGNOSTIC_RELATED,
    )
}

fn bounded_notes<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    limits::bounded_vec(deserializer, "history notes", limits::MAX_HISTORY_NOTES)
}

fn bounded_sources<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SourceDescriptor>, D::Error> {
    limits::bounded_vec(deserializer, "sources", limits::MAX_MODULE_SOURCES)
}

fn bounded_source_map<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SourceMapEntry>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "source map entries",
        limits::MAX_MODULE_SOURCE_MAP_ENTRIES,
    )
}

fn bounded_diagnostics<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Diagnostic>, D::Error> {
    limits::bounded_vec(deserializer, "diagnostics", limits::MAX_MODULE_DIAGNOSTICS)
}

fn bounded_history<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<HistoryEntry>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "history entries",
        limits::MAX_MODULE_HISTORY_ENTRIES,
    )
}

pub(super) const MAX_STORED_COLLECTION_ENTRIES: usize = 65_536;
const MAX_STORED_OPERATING_POINT_QUANTITIES: usize = 64;

/// Entries one stored operating point or solution vector may carry, values
/// and identities alike. These vectors run over network elements, and a
/// multiconductor vector has one entry per bus terminal, so the bound is
/// dimensional rather than the generic collection bound: a 27,239 bus BMOPF
/// feeder already has 106,038 terminals. 2^22 is about six times the
/// 676,529 terminals of the largest real distribution model measured. A
/// vector at the bound holds 32 MiB of `f64`, and decoding still refuses the
/// first entry past it. The writer refuses a longer vector, so `serialize`
/// never writes one that `deserialize` rejects.
pub(super) const MAX_STORED_OPERATING_POINT_VALUES: usize = 4_194_304;

fn bounded_collection_entries<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "collection entries",
        MAX_STORED_COLLECTION_ENTRIES,
    )
}

fn bounded_operating_point_identities<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<StoredIdentity>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "operating point identities",
        MAX_STORED_OPERATING_POINT_VALUES,
    )
}

fn bounded_operating_point_values<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<StoredF64>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "operating point values",
        MAX_STORED_OPERATING_POINT_VALUES,
    )
}

fn bounded_branch_statuses<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<bool>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "branch statuses",
        MAX_STORED_OPERATING_POINT_VALUES,
    )
}

fn bounded_switching_costs<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<BranchSwitchingCost>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "switching costs",
        MAX_STORED_OPERATING_POINT_VALUES,
    )
}

fn bounded_current_limits<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<BranchCurrentLimit>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "current limits",
        MAX_STORED_OPERATING_POINT_VALUES,
    )
}

fn bounded_three_winding_transformer_terminal_powers<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ThreeWindingTransformerTerminalPower>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "three winding transformer terminal powers",
        MAX_STORED_COLLECTION_ENTRIES,
    )
}

fn bounded_three_winding_transformer_terminal_active_powers<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ThreeWindingTransformerTerminalActivePower>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "three winding transformer terminal active powers",
        MAX_STORED_COLLECTION_ENTRIES,
    )
}

pub(super) const MAX_STORED_PROFILE_POINTS: usize = 1_048_576;

fn bounded_profile_samples<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<StoredF64>, D::Error> {
    limits::bounded_vec(deserializer, "profile samples", MAX_STORED_PROFILE_POINTS)
}

fn bounded_opt_profile_samples<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<StoredF64>>, D::Error> {
    struct OptSamples;
    impl<'de> Visitor<'de> for OptSamples {
        type Value = Option<Vec<StoredF64>>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded profile sample array or null")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> Result<Self::Value, D2::Error> {
            bounded_profile_samples(deserializer).map(Some)
        }
    }
    deserializer.deserialize_option(OptSamples)
}

fn bounded_growth_years<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<i32>, D::Error> {
    limits::bounded_vec(
        deserializer,
        "growth profile years",
        MAX_STORED_COLLECTION_ENTRIES,
    )
}

fn bounded_opt_identifier<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    struct OptId;
    impl<'de> Visitor<'de> for OptId {
        type Value = Option<String>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded identifier string or null")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> Result<Self::Value, D2::Error> {
            bounded_identifier(deserializer).map(Some)
        }
    }
    deserializer.deserialize_option(OptId)
}

fn bounded_optional_values<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<StoredF64>>, D::Error> {
    struct OptionalValues;

    impl<'de> Visitor<'de> for OptionalValues {
        type Value = Option<Vec<StoredF64>>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded value vector or null")
        }

        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> Result<Self::Value, D2::Error> {
            bounded_operating_point_values(deserializer).map(Some)
        }
    }

    deserializer.deserialize_option(OptionalValues)
}

fn bounded_operating_point_quantities<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, StoredQuantity>, D::Error> {
    struct Quantities;

    impl<'de> Visitor<'de> for Quantities {
        type Value = BTreeMap<String, StoredQuantity>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                formatter,
                "at most {MAX_STORED_OPERATING_POINT_QUANTITIES} operating point quantities"
            )
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut access: A,
        ) -> Result<Self::Value, A::Error> {
            let mut quantities = BTreeMap::new();
            while let Some(name) = access.next_key_seed(limits::BoundedStr {
                what: "operating point quantity name",
                max_bytes: limits::MAX_IDENTIFIER_BYTES,
            })? {
                if quantities.len() == MAX_STORED_OPERATING_POINT_QUANTITIES {
                    return Err(A::Error::custom(format!(
                        "a stored operating point carries more than \
                         {MAX_STORED_OPERATING_POINT_QUANTITIES} quantities"
                    )));
                }
                let value = access.next_value::<StoredQuantity>()?;
                if quantities.insert(name.clone(), value).is_some() {
                    return Err(A::Error::custom(format!(
                        "duplicate operating point quantity `{name}`"
                    )));
                }
            }
            Ok(quantities)
        }
    }

    deserializer.deserialize_map(Quantities)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct SourceId(#[serde(deserialize_with = "bounded_identifier")] pub String);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct DiagnosticId(#[serde(deserialize_with = "bounded_identifier")] pub String);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct HistoryId(#[serde(deserialize_with = "bounded_identifier")] pub String);

/// A stored duration: unsigned seconds plus a nanosecond remainder below one
/// billion, exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Duration {
    pub secs: u64,
    pub nanos: u32,
}

/// A bounded stable component identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct StoredIdentity(#[serde(deserialize_with = "bounded_identifier")] pub String);

/// One bounded time point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TimePoint {
    #[serde(deserialize_with = "bounded_identifier")]
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<Duration>,
}

/// One operating point quantity. Both dimensions are bounded while
/// decoding, before the vectors are retained.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StoredQuantity {
    #[serde(deserialize_with = "bounded_operating_point_identities")]
    pub identities: Vec<StoredIdentity>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub values: Vec<StoredF64>,
}

/// One scalar operating point and the network whose identities and defaults
/// it uses.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StoredOperatingPoint<N> {
    pub network: Box<N>,
    #[serde(deserialize_with = "bounded_operating_point_quantities")]
    pub quantities: BTreeMap<String, StoredQuantity>,
}

/// Ordered complete values of one registered type.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    deny_unknown_fields,
    bound(serialize = "T: Serialize", deserialize = "T: Deserialize<'de>")
)]
pub struct StoredTimeSeries<T> {
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub time_points: Vec<TimePoint>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub values: Vec<T>,
}

/// A time series of operating points. The shared network is absent only for
/// an empty series, whose outer structural type still preserves the element
/// type.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StoredOperatingPointTimeSeries<N> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Box<N>>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub time_points: Vec<TimePoint>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub values: Vec<StoredOperatingPointAssignment>,
}

/// One named scenario whose value has the type fixed by the outer structural
/// discriminator.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    deny_unknown_fields,
    bound(serialize = "T: Serialize", deserialize = "T: Deserialize<'de>")
)]
pub struct StoredScenario<T> {
    #[serde(deserialize_with = "bounded_identifier")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probability: Option<StoredF64>,
    pub value: T,
}

/// Named alternatives of one registered type.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    deny_unknown_fields,
    bound(serialize = "T: Serialize", deserialize = "T: Deserialize<'de>")
)]
pub struct StoredScenarioSet<T> {
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub scenarios: Vec<StoredScenario<T>>,
}

/// One operating point scenario. The network is stored once on the enclosing
/// set because all alternatives assign values over the same identities.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StoredOperatingPointScenario {
    #[serde(deserialize_with = "bounded_identifier")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probability: Option<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_quantities")]
    pub quantities: BTreeMap<String, StoredQuantity>,
}

/// A scenario set of operating points. The shared network is absent only for
/// an empty set.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StoredOperatingPointScenarioSet<N> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Box<N>>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub scenarios: Vec<StoredOperatingPointScenario>,
}

/// The PowerIO objective vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", tag = "term", deny_unknown_fields)]
#[allow(clippy::enum_variant_names)] // the variants spell the stored term names
pub enum ObjectiveTerm {
    NetworkGeneratorCost,
    ActivePowerDispatchCost,
    BranchSwitchingCost,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Objective {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<ObjectiveTerm>,
}

/// One calculation initial operating point. Its network
/// is the enclosing instance's network.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StoredOperatingPointAssignment {
    #[serde(deserialize_with = "bounded_operating_point_quantities")]
    pub quantities: BTreeMap<String, StoredQuantity>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DcPfInstance {
    pub network: Box<BalancedNetwork>,
    pub approximation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_point: Option<StoredOperatingPointAssignment>,
    /// How the bus specifications treat the network's HVDC lines. Absent
    /// means `ignore`, the treatment of every document written before the
    /// field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hvdc_treatment: Option<powerio_tx::HvdcTreatment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcPfInstance {
    pub network: Box<BalancedNetwork>,
    pub specifications: Vec<powerio_prob::AcBusSpecification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_point: Option<StoredOperatingPointAssignment>,
    /// How a replacement network's specifications treat its HVDC lines.
    /// Absent means `ignore`, the treatment of every document written before
    /// the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hvdc_treatment: Option<powerio_tx::HvdcTreatment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DcOpfInstance {
    pub network: Box<BalancedNetwork>,
    pub approximation: String,
    pub objective: Objective,
    pub constraints: powerio_prob::ActiveConstraints,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_point: Option<StoredOperatingPointAssignment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcOpfInstance {
    pub network: Box<BalancedNetwork>,
    pub objective: Objective,
    pub constraints: powerio_prob::ActiveConstraints,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_point: Option<StoredOperatingPointAssignment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McAcPfInstance {
    pub network: Box<MulticonductorNetwork>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_point: Option<StoredOperatingPointAssignment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McAcOpfInstance {
    pub network: Box<MulticonductorNetwork>,
    pub objective: Objective,
    pub constraints: powerio_prob::MulticonductorActiveConstraints,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_point: Option<StoredOperatingPointAssignment>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LinDist3FlowReferencePolicy {
    Auto,
    Explicit,
    SourcePropagated,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LinDist3FlowUnsupported {
    Reject,
    Lower,
    Approximate,
    Permissive,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowBuildOptions {
    pub reference_policy: LinDist3FlowReferencePolicy,
    pub unsupported: LinDist3FlowUnsupported,
    pub require_neutral_provenance: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowOpfInstance {
    pub base: McAcOpfInstance,
    pub options: LinDist3FlowBuildOptions,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowPfInstance {
    pub formulation: LinDist3FlowOpfInstance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McSimulationDuration {
    pub seconds: u64,
    pub nanoseconds: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McSimulationInstant {
    pub seconds: u64,
    pub nanoseconds: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum McProfileSchedule {
    FixedInterval {
        step: McSimulationDuration,
    },
    ExplicitHours {
        #[serde(deserialize_with = "bounded_profile_samples")]
        hours: Vec<StoredF64>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McProfileMeaning {
    Multiplier,
    ActualKilowattsKilovars,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McProfilePrecision {
    Float64,
    Float32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McSamplingPolicy {
    OpenDssCapiV014,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McLoadProfile {
    #[serde(deserialize_with = "bounded_identifier")]
    pub name: String,
    pub schedule: McProfileSchedule,
    #[serde(deserialize_with = "bounded_profile_samples")]
    pub p: Vec<StoredF64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "bounded_opt_profile_samples"
    )]
    pub q: Option<Vec<StoredF64>>,
    pub meaning: McProfileMeaning,
    pub precision: McProfilePrecision,
    pub sampling: McSamplingPolicy,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McGrowthProfile {
    #[serde(deserialize_with = "bounded_identifier")]
    pub name: String,
    #[serde(deserialize_with = "bounded_growth_years")]
    pub years: Vec<i32>,
    #[serde(deserialize_with = "bounded_profile_samples")]
    pub multipliers: Vec<StoredF64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum McLoadReactiveSpec {
    Kilovars { kvar: StoredF64 },
    PowerFactor { pf: StoredF64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McLoadStatus {
    Variable,
    Fixed,
    Exempt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McLoadSimulationBinding {
    #[serde(deserialize_with = "bounded_identifier")]
    pub load: String,
    pub enabled: bool,
    pub base_kw: StoredF64,
    pub base_kvar: StoredF64,
    pub reactive_spec: McLoadReactiveSpec,
    pub status: McLoadStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "bounded_opt_identifier"
    )]
    pub daily_profile: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "bounded_opt_identifier"
    )]
    pub yearly_profile: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "bounded_opt_identifier"
    )]
    pub duty_profile: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "bounded_opt_identifier"
    )]
    pub growth_profile: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McSimulationMode {
    Daily,
    Yearly,
    Dutycycle,
    Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McShapeClass {
    Daily,
    Yearly,
    Duty,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum McLoadLawPolicy {
    QualifiedDssSubset,
    NativeSolverLaws,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McSimulationSettings {
    pub mode: McSimulationMode,
    pub shape_class: McShapeClass,
    pub initial_time: McSimulationInstant,
    pub step: McSimulationDuration,
    pub step_count: u64,
    pub year: i32,
    pub load_multiplier: StoredF64,
    pub default_growth_percent: StoredF64,
    pub controls_off: bool,
    pub control_mode_override_recorded: bool,
    pub load_law_policy: McLoadLawPolicy,
    #[serde(deserialize_with = "bounded_identifier")]
    pub compatibility_engine: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "channel", rename_all = "snake_case", deny_unknown_fields)]
pub enum McObservationRequest {
    AllTerminalVoltages,
    TerminalVoltages {
        #[serde(deserialize_with = "bounded_collection_entries")]
        terminals: Vec<(String, String)>,
    },
    SourcePowers {
        #[serde(deserialize_with = "bounded_collection_entries")]
        sources: Vec<String>,
    },
    LoadPowers {
        #[serde(deserialize_with = "bounded_collection_entries")]
        loads: Vec<String>,
    },
    LineFlows {
        #[serde(deserialize_with = "bounded_collection_entries")]
        lines: Vec<String>,
    },
    TransformerFlows {
        #[serde(deserialize_with = "bounded_collection_entries")]
        transformers: Vec<String>,
    },
    SummaryEnergyAndLosses,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McSequentialSimulation {
    pub network: Box<MulticonductorNetwork>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub load_profiles: Vec<McLoadProfile>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub growth_profiles: Vec<McGrowthProfile>,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub bindings: Vec<McLoadSimulationBinding>,
    pub settings: McSimulationSettings,
    #[serde(deserialize_with = "bounded_collection_entries")]
    pub observations: Vec<McObservationRequest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcScucInstance {
    pub network: Box<BalancedNetwork>,
    /// The complete SCUC inputs, in the calculation crate's own
    /// serialization, typed through this document's schema.
    pub inputs: Box<powerio_prob::ScucInputs>,
}

/// A solution's producer stated generator dispatch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GeneratorDispatch {
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub p_mw: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub q_mvar: Vec<StoredF64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ThreeWindingTransformerTerminalPower {
    pub p_mw: [StoredF64; 3],
    pub q_mvar: [StoredF64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ThreeWindingTransformerTerminalActivePower {
    pub p_mw: [StoredF64; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DcPfSolution {
    pub instance: DcPfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_angle: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_active_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_from_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_to_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_three_winding_transformer_terminal_active_powers")]
    pub three_winding_transformer_terminal_active_powers:
        Vec<ThreeWindingTransformerTerminalActivePower>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator_dispatch: Option<GeneratorDispatch>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcPfSolution {
    pub instance: AcPfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_magnitude: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_angle: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_active_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_reactive_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_from_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_from_reactive_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_to_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_to_reactive_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_three_winding_transformer_terminal_powers")]
    pub three_winding_transformer_terminal_powers: Vec<ThreeWindingTransformerTerminalPower>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator_dispatch: Option<GeneratorDispatch>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DcOpfSolution {
    pub instance: DcOpfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_angle: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_active_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_from_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_to_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_active_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_three_winding_transformer_terminal_active_powers")]
    pub three_winding_transformer_terminal_active_powers:
        Vec<ThreeWindingTransformerTerminalActivePower>,
    pub objective: StoredF64,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub bus_active_power_marginal: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub branch_from_limit_multiplier: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub branch_to_limit_multiplier: Option<Vec<StoredF64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcOpfSolution {
    pub instance: AcOpfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_magnitude: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_angle: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_active_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_reactive_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_from_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_from_reactive_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_to_active_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_to_reactive_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_active_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_reactive_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_three_winding_transformer_terminal_powers")]
    pub three_winding_transformer_terminal_powers: Vec<ThreeWindingTransformerTerminalPower>,
    pub objective: StoredF64,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub bus_active_power_marginal: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub bus_reactive_power_marginal: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub branch_from_limit_multiplier: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub branch_to_limit_multiplier: Option<Vec<StoredF64>>,
}

/// Which physical branches an AC optimal transmission switching instance may
/// switch, by branch identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    rename_all = "snake_case",
    tag = "select",
    content = "identities",
    deny_unknown_fields
)]
pub enum BranchSelection {
    All,
    None,
    Only(#[serde(deserialize_with = "bounded_operating_point_identities")] Vec<StoredIdentity>),
}

/// The opening and closing cost of one branch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BranchSwitchingCost {
    pub id: StoredIdentity,
    pub open_cost: StoredF64,
    pub close_cost: StoredF64,
}

/// Explicit per unit current limits at a branch's two terminals; an absent
/// side is unbounded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BranchCurrentLimit {
    pub id: StoredIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pu: Option<StoredF64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pu: Option<StoredF64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IslandingPolicy {
    Forbidden,
    Allowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CurrentLimitPolicy {
    Skip,
    Stated,
    DeriveFromRateA,
}

/// The switching options of an AC optimal transmission switching instance.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcOtsOptions {
    pub switchable: BranchSelection,
    #[serde(
        default,
        deserialize_with = "bounded_switching_costs",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub switching_costs: Vec<BranchSwitchingCost>,
    pub islanding: IslandingPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_open: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_switched: Option<u64>,
    pub current_limits: CurrentLimitPolicy,
    #[serde(
        default,
        deserialize_with = "bounded_current_limits",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub stated_current_limits: Vec<BranchCurrentLimit>,
}

/// An AC optimal power flow base, whose network holds the initial branch
/// statuses, plus the switching options.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcOtsInstance {
    pub base: AcOpfInstance,
    pub options: AcOtsOptions,
}

/// The final branch statuses and the AC optimal power flow solution of the
/// fixed-topology problem they derive.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcOtsSolution {
    pub instance: AcOtsInstance,
    #[serde(deserialize_with = "bounded_branch_statuses")]
    pub branch_closed: Vec<bool>,
    pub ac_solution: AcOpfSolution,
}

/// Primal values of a serialized SOCWR relaxation result.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SocwrOpfValues {
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub bus_voltage_magnitude_squared: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_voltage_product_real: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub branch_voltage_product_imaginary: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_active_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_reactive_power: Vec<StoredF64>,
    // 0.11 documents state `branch_from_active_power`.
    #[serde(
        alias = "branch_from_active_power",
        deserialize_with = "bounded_operating_point_values"
    )]
    pub branch_from_active_flow: Vec<StoredF64>,
    // 0.11 documents state `branch_from_reactive_power`.
    #[serde(
        alias = "branch_from_reactive_power",
        deserialize_with = "bounded_operating_point_values"
    )]
    pub branch_from_reactive_flow: Vec<StoredF64>,
    // 0.11 documents state `branch_to_active_power`.
    #[serde(
        alias = "branch_to_active_power",
        deserialize_with = "bounded_operating_point_values"
    )]
    pub branch_to_active_flow: Vec<StoredF64>,
    // 0.11 documents state `branch_to_reactive_power`.
    #[serde(
        alias = "branch_to_reactive_power",
        deserialize_with = "bounded_operating_point_values"
    )]
    pub branch_to_reactive_flow: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_three_winding_transformer_terminal_powers")]
    pub three_winding_transformer_terminal_powers: Vec<ThreeWindingTransformerTerminalPower>,
}

/// Optional dual values of a serialized SOCWR relaxation result.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SocwrOpfDuals {
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub bus_active_power_marginal: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub bus_reactive_power_marginal: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub branch_from_thermal_limit_multiplier: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub branch_to_thermal_limit_multiplier: Option<Vec<StoredF64>>,
}

/// A PowerModels SOCWR relaxation result. Its objective is explicitly a lower
/// bound, not an AC feasible objective value.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SocwrOpfSolution {
    pub instance: AcOpfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    pub values: SocwrOpfValues,
    #[serde(default)]
    pub duals: SocwrOpfDuals,
    pub objective_lower_bound: StoredF64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McAcPfSolution {
    pub instance: McAcPfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub terminal_voltage_magnitude: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub terminal_voltage_angle: Vec<StoredF64>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub terminal_current_magnitude: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub terminal_active_power: Option<Vec<StoredF64>>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub source_active_injection: Vec<StoredF64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct McAcOpfSolution {
    pub instance: McAcOpfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub terminal_voltage_magnitude: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub terminal_voltage_angle: Vec<StoredF64>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub terminal_current_magnitude: Option<Vec<StoredF64>>,
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub terminal_active_power: Option<Vec<StoredF64>>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub source_active_injection: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_active_power: Vec<StoredF64>,
    /// Per coil generator active dispatch, watts, positive for generation:
    /// generator table order, each generator's coil order. Absent when the
    /// producer did not report it, as in every document written before the
    /// field existed.
    #[serde(
        default,
        deserialize_with = "bounded_optional_values",
        skip_serializing_if = "Option::is_none"
    )]
    pub generator_coil_active_power: Option<Vec<StoredF64>>,
    pub objective: StoredF64,
}

/// Physical primal values of a serialized LinDist3Flow result. Arrays follow
/// the instance's documented topology and device channel orders.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowOpfValues {
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub terminal_voltage_magnitude_squared: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub line_active_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub line_reactive_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_active_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub generator_reactive_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub source_active_power: Vec<StoredF64>,
    #[serde(deserialize_with = "bounded_operating_point_values")]
    pub source_reactive_power: Vec<StoredF64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowOpfSolution {
    pub instance: LinDist3FlowOpfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    pub values: LinDist3FlowOpfValues,
    pub objective: StoredF64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowLimitCheck {
    pub line: String,
    pub conductor: usize,
    pub kind: powerio_prob::LinDist3FlowLimitKind,
    pub value: StoredF64,
    pub limit: StoredF64,
    pub loading_ratio: StoredF64,
    pub overloaded: bool,
    pub constraint_enforced: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LinDist3FlowPfSolution {
    pub instance: LinDist3FlowPfInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    pub values: LinDist3FlowOpfValues,
    pub limit_checks: Vec<LinDist3FlowLimitCheck>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScucNetworkOutputs {
    pub bus_vm: Vec<Vec<StoredF64>>,
    pub bus_va: Vec<Vec<StoredF64>>,
    pub shunt_step: Vec<Vec<i64>>,
    pub ac_line_on_status: Vec<Vec<bool>>,
    pub transformer_tm: Vec<Vec<StoredF64>>,
    pub transformer_ta: Vec<Vec<StoredF64>>,
    pub transformer_on_status: Vec<Vec<bool>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dc_line_pdc_fr: Vec<Vec<StoredF64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dc_line_qdc_fr: Vec<Vec<StoredF64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dc_line_qdc_to: Vec<Vec<StoredF64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScucDeviceOutputs {
    pub on_status: Vec<Vec<bool>>,
    pub startup_status: Vec<Vec<bool>>,
    pub shutdown_status: Vec<Vec<bool>>,
    pub p_on: Vec<Vec<StoredF64>>,
    pub q: Vec<Vec<StoredF64>>,
    pub p_reg_res_up: Vec<Vec<StoredF64>>,
    pub p_reg_res_down: Vec<Vec<StoredF64>>,
    pub p_syn_res: Vec<Vec<StoredF64>>,
    pub p_nsyn_res: Vec<Vec<StoredF64>>,
    pub p_ramp_res_up_online: Vec<Vec<StoredF64>>,
    pub p_ramp_res_up_offline: Vec<Vec<StoredF64>>,
    pub p_ramp_res_down_online: Vec<Vec<StoredF64>>,
    pub p_ramp_res_down_offline: Vec<Vec<StoredF64>>,
    pub q_res_up: Vec<Vec<StoredF64>>,
    pub q_res_down: Vec<Vec<StoredF64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AcScucSolution {
    pub instance: AcScucInstance,
    pub termination: powerio_prob::Termination,
    pub residuals: powerio_prob::Residuals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    pub network_outputs: ScucNetworkOutputs,
    pub device_outputs: ScucDeviceOutputs,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub objective: Option<StoredF64>,
}

/// PowerIO IR value representation. The discriminator is the canonical
/// structural type name used by every dynamic boundary.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields, tag = "type", content = "data")]
pub enum StoredValue {
    #[serde(rename = "powerio.BalancedNetwork")]
    BalancedNetwork(Box<BalancedNetwork>),
    #[serde(rename = "powerio.MulticonductorNetwork")]
    MulticonductorNetwork(Box<MulticonductorNetwork>),
    #[serde(rename = "powerio.GeoLayer")]
    GeoLayer(Box<powerio_tx::GeoLayer>),
    #[serde(rename = "powerio.ContingencySet")]
    ContingencySet(Box<powerio_tx::ContingencySet>),
    #[serde(rename = "powerio.SubsystemSet")]
    SubsystemSet(Box<powerio_tx::SubsystemSet>),
    #[serde(rename = "powerio.MonitoredSet")]
    MonitoredSet(Box<powerio_tx::MonitoredSet>),
    #[serde(rename = "powerio.OperatingPoint<powerio.BalancedNetwork>")]
    BalancedOperatingPoint(StoredOperatingPoint<BalancedNetwork>),
    #[serde(rename = "powerio.OperatingPoint<powerio.MulticonductorNetwork>")]
    MulticonductorOperatingPoint(StoredOperatingPoint<MulticonductorNetwork>),
    #[serde(rename = "powerio.TimeSeries<powerio.BalancedNetwork>")]
    BalancedNetworkTimeSeries(StoredTimeSeries<BalancedNetwork>),
    #[serde(rename = "powerio.TimeSeries<powerio.MulticonductorNetwork>")]
    MulticonductorNetworkTimeSeries(StoredTimeSeries<MulticonductorNetwork>),
    #[serde(rename = "powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>")]
    BalancedOperatingPointTimeSeries(StoredOperatingPointTimeSeries<BalancedNetwork>),
    #[serde(rename = "powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>")]
    MulticonductorOperatingPointTimeSeries(StoredOperatingPointTimeSeries<MulticonductorNetwork>),
    #[serde(rename = "powerio.ScenarioSet<powerio.BalancedNetwork>")]
    BalancedNetworkScenarioSet(StoredScenarioSet<BalancedNetwork>),
    #[serde(rename = "powerio.ScenarioSet<powerio.MulticonductorNetwork>")]
    MulticonductorNetworkScenarioSet(StoredScenarioSet<MulticonductorNetwork>),
    #[serde(rename = "powerio.ScenarioSet<powerio.OperatingPoint<powerio.BalancedNetwork>>")]
    BalancedOperatingPointScenarioSet(StoredOperatingPointScenarioSet<BalancedNetwork>),
    #[serde(rename = "powerio.ScenarioSet<powerio.OperatingPoint<powerio.MulticonductorNetwork>>")]
    MulticonductorOperatingPointScenarioSet(StoredOperatingPointScenarioSet<MulticonductorNetwork>),
    #[serde(rename = "powerio.ScenarioSet<powerio.TimeSeries<powerio.BalancedNetwork>>")]
    BalancedNetworkTimeSeriesScenarioSet(StoredScenarioSet<StoredTimeSeries<BalancedNetwork>>),
    #[serde(rename = "powerio.ScenarioSet<powerio.TimeSeries<powerio.MulticonductorNetwork>>")]
    MulticonductorNetworkTimeSeriesScenarioSet(
        StoredScenarioSet<StoredTimeSeries<MulticonductorNetwork>>,
    ),
    #[serde(
        rename = "powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>>"
    )]
    BalancedOperatingPointTimeSeriesScenarioSet(
        StoredScenarioSet<StoredOperatingPointTimeSeries<BalancedNetwork>>,
    ),
    #[serde(
        rename = "powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>>"
    )]
    MulticonductorOperatingPointTimeSeriesScenarioSet(
        StoredScenarioSet<StoredOperatingPointTimeSeries<MulticonductorNetwork>>,
    ),
    #[serde(rename = "powerio.DcPfInstance")]
    DcPfInstance(DcPfInstance),
    #[serde(rename = "powerio.AcPfInstance")]
    AcPfInstance(AcPfInstance),
    #[serde(rename = "powerio.DcOpfInstance")]
    DcOpfInstance(DcOpfInstance),
    #[serde(rename = "powerio.AcOpfInstance")]
    AcOpfInstance(AcOpfInstance),
    #[serde(rename = "powerio.AcOtsInstance")]
    AcOtsInstance(Box<AcOtsInstance>),
    #[serde(rename = "powerio.McAcPfInstance")]
    McAcPfInstance(McAcPfInstance),
    #[serde(rename = "powerio.McAcOpfInstance")]
    McAcOpfInstance(McAcOpfInstance),
    #[serde(rename = "powerio.McSequentialSimulation")]
    McSequentialSimulation(Box<McSequentialSimulation>),
    #[serde(rename = "powerio.LinDist3FlowPfInstance")]
    LinDist3FlowPfInstance(LinDist3FlowPfInstance),
    #[serde(rename = "powerio.LinDist3FlowOpfInstance")]
    LinDist3FlowOpfInstance(LinDist3FlowOpfInstance),
    #[serde(rename = "powerio.AcScucInstance")]
    AcScucInstance(AcScucInstance),
    #[serde(rename = "powerio.DcPfSolution")]
    DcPfSolution(Box<DcPfSolution>),
    #[serde(rename = "powerio.AcPfSolution")]
    AcPfSolution(Box<AcPfSolution>),
    #[serde(rename = "powerio.DcOpfSolution")]
    DcOpfSolution(Box<DcOpfSolution>),
    #[serde(rename = "powerio.AcOpfSolution")]
    AcOpfSolution(Box<AcOpfSolution>),
    #[serde(rename = "powerio.AcOtsSolution")]
    AcOtsSolution(Box<AcOtsSolution>),
    #[serde(rename = "powerio.SocwrOpfSolution")]
    SocwrOpfSolution(Box<SocwrOpfSolution>),
    #[serde(rename = "powerio.McAcPfSolution")]
    McAcPfSolution(Box<McAcPfSolution>),
    #[serde(rename = "powerio.McAcOpfSolution")]
    McAcOpfSolution(Box<McAcOpfSolution>),
    #[serde(rename = "powerio.LinDist3FlowPfSolution")]
    LinDist3FlowPfSolution(Box<LinDist3FlowPfSolution>),
    #[serde(rename = "powerio.LinDist3FlowOpfSolution")]
    LinDist3FlowOpfSolution(Box<LinDist3FlowOpfSolution>),
    #[serde(rename = "powerio.AcScucSolution")]
    AcScucSolution(Box<AcScucSolution>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceDescriptor {
    pub id: SourceId,
    pub name: String,
    pub byte_length: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<Digest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DigestAlgorithm {
    Sha256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Digest {
    pub algorithm: DigestAlgorithm,
    /// Lowercase hexadecimal, without a prefix.
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    pub source: SourceId,
    pub byte_start: u64,
    pub byte_end: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SourceRelation {
    Exact,
    Defaulted,
    Inferred,
    ConvertedUnits,
    Aggregated,
    Split,
    Synthetic,
    Transformed,
    RetainedExtra,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceMapEntry {
    /// RFC 6901 pointer into `value.data`.
    #[serde(deserialize_with = "bounded_target")]
    pub target: String,
    pub relation: SourceRelation,
    /// Empty only for `defaulted`, `synthetic`, or `transformed`.
    #[serde(
        default,
        deserialize_with = "bounded_map_spans",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub spans: Vec<SourceSpan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Remark,
    Note,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub id: DiagnosticId,
    pub severity: Severity,
    #[serde(deserialize_with = "bounded_code")]
    pub code: String,
    #[serde(deserialize_with = "truncated_message")]
    pub message: String,
    #[serde(
        default,
        deserialize_with = "bounded_opt_target",
        skip_serializing_if = "Option::is_none"
    )]
    pub target: Option<String>,
    #[serde(
        default,
        deserialize_with = "bounded_diagnostic_spans",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub spans: Vec<SourceSpan>,
    #[serde(
        default,
        deserialize_with = "bounded_related",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub related: Vec<DiagnosticId>,
    #[serde(
        default,
        deserialize_with = "bounded_opt_action",
        skip_serializing_if = "Option::is_none"
    )]
    pub suggested_action: Option<String>,
    #[serde(
        default,
        deserialize_with = "bounded_details",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub details: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HistoryKind {
    Parse,
    Transform,
    Edit,
    Repair,
    Solve,
}

/// PowerIO IR history record. Input and output identify structural types,
/// not a parallel value registry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HistoryEntry {
    pub id: HistoryId,
    pub kind: HistoryKind,
    #[serde(deserialize_with = "bounded_name")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_type: Option<String>,
    #[serde(
        default,
        deserialize_with = "bounded_parameters",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub parameters: BTreeMap<String, serde_json::Value>,
    #[serde(
        default,
        deserialize_with = "bounded_notes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub assumptions: Vec<String>,
    #[serde(
        default,
        deserialize_with = "bounded_notes",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub losses: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields, remote = "Self")]
pub struct StoredModule<'a> {
    #[cfg_attr(
        feature = "schema",
        schemars(extend("const" = crate::IR_SCHEMA_NAME))
    )]
    pub schema: String,
    #[cfg_attr(
        feature = "schema",
        schemars(with = "String", extend("const" = crate::IR_VERSION))
    )]
    pub version: StoredVersion,
    pub producer: Producer,
    pub value: StoredValue,
    #[serde(
        default,
        deserialize_with = "bounded_sources",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub sources: Vec<SourceDescriptor>,
    #[serde(
        default,
        deserialize_with = "bounded_source_map",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub source_map: Vec<SourceMapEntry>,
    #[serde(
        default,
        deserialize_with = "bounded_diagnostics",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub diagnostics: Vec<Diagnostic>,
    #[serde(
        default,
        deserialize_with = "bounded_history",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub history: Vec<HistoryEntry>,
    #[serde(
        default,
        deserialize_with = "bounded_extensions",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub extensions: Extensions<'a>,
}

impl Serialize for StoredModule<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StoredModule::serialize(
            self,
            powerio_core::__implementation::nonfinite::NonFiniteSer(serializer),
        )
    }
}

impl<'de> Deserialize<'de> for StoredModule<'_> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StoredModule::deserialize(powerio_core::__implementation::nonfinite::NonFiniteDe(
            deserializer,
        ))
    }
}

/// The `version` a document states, kept as written so the reader can check
/// it and a refusal can name it. A document from 1.0 on states a release
/// such as `"1.0.0"`; every 0.11 release wrote the integer `2`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StoredVersion {
    Integer(u64),
    Text(String),
    Other(serde_json::Value),
}

impl fmt::Display for StoredVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer(version) => version.fmt(f),
            Self::Text(text) => serde_json::Value::from(text.as_str()).fmt(f),
            Self::Other(value) => value.fmt(f),
        }
    }
}

/// The header fields a refusal names, read from a document that did not
/// decode as the current shape: the two the reader dispatches on, and the
/// producer record in whatever shape the document states it.
#[derive(Debug, Deserialize)]
pub(super) struct StoredHeader {
    #[serde(default)]
    pub(super) schema: Option<String>,
    #[serde(default)]
    pub(super) version: Option<StoredVersion>,
    #[serde(default)]
    pub(super) producer: Option<serde_json::Value>,
}

/// Structural validation of one decoded document: identities, digests,
/// spans, pointers, relation rules, namespaced extensions, and value shapes.
pub fn validate(module: &StoredModule<'_>) -> Result<(), String> {
    validate_value(&module.value)?;
    validate_records(
        &module.value,
        &module.sources,
        &module.source_map,
        &module.diagnostics,
        module
            .history
            .iter()
            .map(|entry| (entry.id.0.as_str(), entry.name.as_str())),
        &module.extensions,
    )
}

fn validate_records<'a, V: Serialize>(
    value: &V,
    module_sources: &[SourceDescriptor],
    source_map: &[SourceMapEntry],
    module_diagnostics: &[Diagnostic],
    module_history: impl IntoIterator<Item = (&'a str, &'a str)>,
    extensions: &BTreeMap<String, serde_json::Value>,
) -> Result<(), String> {
    // Pointer existence checks re-inflate the value only when something
    // targets a part of it. The empty pointer is the value itself, which
    // exists: every parsed case has one such entry.
    let needs_targets = source_map
        .iter()
        .map(|entry| entry.target.as_str())
        .chain(
            module_diagnostics
                .iter()
                .filter_map(|diagnostic| diagnostic.target.as_deref()),
        )
        .any(|target| !target.is_empty());
    // One generic representation, borrowed by every target check: the tagged
    // value serializes with its `data` key, so targets resolve under a `/data`
    // prefix instead of cloning the subtree out.
    let stored_value = if needs_targets {
        Some(serde_json::to_value(value).map_err(|error| error.to_string())?)
    } else {
        None
    };
    let value_data = stored_value.as_ref();

    // Borrow source identifiers from the owned descriptors instead of cloning
    // every key into the lookup map. This keeps validation allocation-light for
    // large provenance inventories without changing duplicate or span checks.
    let mut sources: HashMap<&str, u64> = HashMap::with_capacity(module_sources.len());
    for source in module_sources {
        nonempty("source id", &source.id.0)?;
        if sources
            .insert(source.id.0.as_str(), source.byte_length)
            .is_some()
        {
            return Err(format!("duplicate source id `{}`", source.id.0));
        }
        nonempty("source name", &source.name)?;
        if let Some(digest) = &source.digest
            && (digest.value.len() != 64
                || !digest
                    .value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
        {
            return Err(format!("invalid SHA-256 `{}`", digest.value));
        }
    }

    let mut diagnostics = HashSet::with_capacity(module_diagnostics.len());
    for diagnostic in module_diagnostics {
        nonempty("diagnostic id", &diagnostic.id.0)?;
        if !diagnostics.insert(diagnostic.id.0.as_str()) {
            return Err(format!("duplicate diagnostic id `{}`", diagnostic.id.0));
        }
        validate_target(diagnostic.target.as_deref(), value_data)?;
        validate_spans(&diagnostic.spans, &sources)?;
    }
    for diagnostic in module_diagnostics {
        for related in &diagnostic.related {
            if !diagnostics.contains(related.0.as_str()) {
                return Err(format!(
                    "diagnostic `{}` refers to unknown diagnostic `{}`",
                    diagnostic.id.0, related.0
                ));
            }
        }
    }

    for entry in source_map {
        validate_target(Some(&entry.target), value_data)?;
        validate_spans(&entry.spans, &sources)?;
        let empty_allowed = matches!(
            entry.relation,
            SourceRelation::Defaulted | SourceRelation::Synthetic | SourceRelation::Transformed
        );
        if entry.spans.is_empty() && !empty_allowed {
            return Err(format!(
                "source map relation `{:?}` requires at least one span",
                entry.relation
            ));
        }
    }

    let mut history = HashSet::new();
    for (id, name) in module_history {
        nonempty("history id", id)?;
        if !history.insert(id) {
            return Err(format!("duplicate history id `{id}`"));
        }
        nonempty("history operation name", name)?;
    }

    for namespace in extensions.keys() {
        if namespace.starts_with('.') || !namespace.contains('.') {
            return Err(format!("extension key `{namespace}` is not namespaced"));
        }
    }

    Ok(())
}

fn validate_time_points(points: &[TimePoint]) -> Result<(), String> {
    for point in points {
        nonempty("time point label", &point.label)?;
        if let Some(duration) = point.duration
            && duration.nanos >= 1_000_000_000
        {
            return Err(format!(
                "time point `{}` has an invalid nanosecond remainder {}",
                point.label, duration.nanos
            ));
        }
    }
    Ok(())
}

fn validate_quantities(
    quantities: &BTreeMap<String, StoredQuantity>,
    rows: usize,
) -> Result<(), String> {
    for (name, quantity) in quantities {
        nonempty("operating point quantity name", name)?;
        let expected = rows
            .checked_mul(quantity.identities.len())
            .ok_or_else(|| format!("quantity `{name}` dimensions overflow"))?;
        if quantity.values.len() != expected {
            return Err(format!(
                "operating point quantity `{name}` has {} values; expected {expected}",
                quantity.values.len()
            ));
        }
        for identity in &quantity.identities {
            nonempty("operating point identity", &identity.0)?;
        }
    }
    Ok(())
}

fn validate_time_series<T>(series: &StoredTimeSeries<T>) -> Result<(), String> {
    if series.time_points.len() != series.values.len() {
        return Err(format!(
            "time series has {} values for {} time points",
            series.values.len(),
            series.time_points.len()
        ));
    }
    validate_time_points(&series.time_points)
}

fn validate_operating_point_series<N>(
    series: &StoredOperatingPointTimeSeries<N>,
) -> Result<(), String> {
    validate_time_points(&series.time_points)?;
    if series.time_points.len() != series.values.len() {
        return Err(format!(
            "operating point time series has {} values for {} time points",
            series.values.len(),
            series.time_points.len()
        ));
    }
    if series.time_points.is_empty() {
        if series.network.is_some() {
            return Err("an empty operating point time series cannot carry a network".to_string());
        }
        return Ok(());
    }
    if series.network.is_none() {
        return Err("a nonempty operating point time series needs its base network".to_string());
    }
    for point in &series.values {
        validate_quantities(&point.quantities, 1)?;
    }
    Ok(())
}

fn validate_scenario_set<T>(
    set: &StoredScenarioSet<T>,
    mut validate_value: impl FnMut(&T) -> Result<(), String>,
) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    for scenario in &set.scenarios {
        nonempty("scenario id", &scenario.id)?;
        if !ids.insert(scenario.id.as_str()) {
            return Err(format!("duplicate scenario id `{}`", scenario.id));
        }
        validate_value(&scenario.value)?;
    }
    Ok(())
}

fn validate_operating_point_scenario_set<N>(
    set: &StoredOperatingPointScenarioSet<N>,
) -> Result<(), String> {
    if set.scenarios.is_empty() {
        if set.network.is_some() {
            return Err("an empty operating point scenario set cannot carry a network".to_string());
        }
        return Ok(());
    }
    if set.network.is_none() {
        return Err("a nonempty operating point scenario set needs its base network".to_string());
    }
    let mut ids = BTreeSet::new();
    for scenario in &set.scenarios {
        nonempty("scenario id", &scenario.id)?;
        if !ids.insert(scenario.id.as_str()) {
            return Err(format!("duplicate scenario id `{}`", scenario.id));
        }
        validate_quantities(&scenario.quantities, 1)?;
    }
    Ok(())
}

/// A layer places a finite point or route per feature, and every feature
/// names the element it places or a branch's two endpoint buses.
fn validate_geo_layer(layer: &powerio_tx::GeoLayer) -> Result<(), String> {
    for (index, feature) in layer.features.iter().enumerate() {
        let key = &feature.key;
        let named =
            key.uid.is_some() || key.id.is_some() || key.name.is_some() || key.index.is_some();
        let endpoint_pair = feature.target == powerio_tx::GeoTarget::Branch
            && feature.from.is_some()
            && feature.to.is_some();
        if !named && !endpoint_pair {
            return Err(format!("geo feature {index} names no element"));
        }
        let finite = |point: &[f64; 2]| point.iter().all(|value| value.is_finite());
        let placed = match &feature.geometry {
            powerio_tx::GeoGeometry::Point(point) => finite(point),
            powerio_tx::GeoGeometry::LineString(points) => {
                !points.is_empty() && points.iter().all(finite)
            }
        };
        if !placed {
            return Err(format!("geo feature {index} has no finite geometry"));
        }
    }
    Ok(())
}

/// Every statement kept as text states the 1-based line it was read from, so
/// line 0 names no line of any file.
fn validate_retained(
    what: &str,
    statements: &[powerio_tx::RetainedStatement],
) -> Result<(), String> {
    for statement in statements {
        if statement.line == 0 {
            return Err(format!(
                "{what} states a statement kept as text whose line is 0, and lines are 1 based"
            ));
        }
    }
    Ok(())
}

/// What the `.con` reader admits into a typed statement: every case names
/// itself, every automatic specification names a subsystem, every change
/// states a finite amount, and every statement kept as text states its line.
fn validate_contingency_set(set: &powerio_tx::ContingencySet) -> Result<(), String> {
    validate_retained("the contingency set", &set.retained)?;
    for (index, case) in set.cases.iter().enumerate() {
        if case.name.trim().is_empty() {
            return Err(format!("contingency case {index} has no name"));
        }
        for action in &case.actions {
            let (powerio_tx::ContingencyAction::ChangeLoad { change, .. }
            | powerio_tx::ContingencyAction::ChangeGeneration { change, .. }) = action
            else {
                continue;
            };
            if !change.amount.is_finite() {
                return Err(format!(
                    "contingency case `{}` states a change amount that is not finite",
                    case.name
                ));
            }
        }
    }
    for (index, spec) in set.automatic.iter().enumerate() {
        if spec.subsystem.trim().is_empty() {
            return Err(format!(
                "automatic specification {index} names no subsystem"
            ));
        }
    }
    Ok(())
}

/// What the `.sub` reader admits into a typed selector: every subsystem names
/// itself, every base kV band runs low to high on finite ends, and every
/// statement kept as text, on the set, on a subsystem, or in a selector group,
/// states its line.
fn validate_subsystem_set(set: &powerio_tx::SubsystemSet) -> Result<(), String> {
    validate_retained("the subsystem set", &set.retained)?;
    for (index, subsystem) in set.subsystems.iter().enumerate() {
        if subsystem.name.trim().is_empty() {
            return Err(format!("subsystem {index} has no name"));
        }
        validate_retained(
            &format!("subsystem `{}`", subsystem.name),
            &subsystem.retained,
        )?;
        for group in &subsystem.groups {
            validate_retained(
                &format!("a selector group of subsystem `{}`", subsystem.name),
                &group.retained,
            )?;
            for selector in &group.selectors {
                if let powerio_tx::SubsystemSelector::KvRange { lo, hi } = selector
                    && !(lo.is_finite() && hi.is_finite() && lo <= hi)
                {
                    return Err(format!(
                        "subsystem `{}` states a base kV band that does not run low to high",
                        subsystem.name
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The buses a voltage statement applies to are named by a subsystem the
/// `.sub` file states or by a finite base kV level.
fn validate_monitor_scope(index: usize, scope: &powerio_tx::MonitorScope) -> Result<(), String> {
    match scope {
        powerio_tx::MonitorScope::Subsystem { name }
        | powerio_tx::MonitorScope::SubsystemKv { name, .. }
            if name.trim().is_empty() =>
        {
            Err(format!(
                "monitor statement {index} states a scope that names no subsystem"
            ))
        }
        powerio_tx::MonitorScope::SubsystemKv { kv, .. } if !kv.is_finite() => Err(format!(
            "monitor statement {index} states a subsystem scope whose base kV is not finite"
        )),
        powerio_tx::MonitorScope::Kv { kv } if !kv.is_finite() => Err(format!(
            "monitor statement {index} states a scope whose base kV is not finite"
        )),
        _ => Ok(()),
    }
}

/// What the `.mon` reader admits into a typed statement: every voltage range
/// runs low to high on finite ends, every deviation and every interface rating
/// is finite, every statement and every scope naming a subsystem names one,
/// every interface names itself, and every statement kept as text, on the set
/// or inside a block, states its line.
fn validate_monitored_set(set: &powerio_tx::MonitoredSet) -> Result<(), String> {
    validate_retained("the monitored element set", &set.retained)?;
    for (index, statement) in set.statements.iter().enumerate() {
        if let powerio_tx::MonitorStatement::Branches { retained, .. }
        | powerio_tx::MonitorStatement::Interface { retained, .. } = statement
        {
            validate_retained(&format!("monitor statement {index}"), retained)?;
        }
        match statement {
            powerio_tx::MonitorStatement::VoltageRange { scope, vmin, vmax }
            | powerio_tx::MonitorStatement::VoltageRangeWithPre {
                scope, vmin, vmax, ..
            } => {
                if !(vmin.is_finite() && vmax.is_finite() && vmin <= vmax) {
                    return Err(format!(
                        "monitor statement {index} states a voltage range that does not run low to high"
                    ));
                }
                if let powerio_tx::MonitorStatement::VoltageRangeWithPre {
                    pre_min, pre_max, ..
                } = statement
                    && !(pre_min.is_finite() && pre_max.is_finite() && pre_min <= pre_max)
                {
                    return Err(format!(
                        "monitor statement {index} states a pre-contingency voltage range that does not run low to high"
                    ));
                }
                validate_monitor_scope(index, scope)?;
            }
            powerio_tx::MonitorStatement::VoltageDeviation { scope, down, up } => {
                if !down.is_finite() || up.is_some_and(|up| !up.is_finite()) {
                    return Err(format!(
                        "monitor statement {index} states a voltage deviation that is not finite"
                    ));
                }
                validate_monitor_scope(index, scope)?;
            }
            powerio_tx::MonitorStatement::BranchesInSubsystem { subsystem, .. }
            | powerio_tx::MonitorStatement::TiesFromSubsystem { subsystem } => {
                if subsystem.trim().is_empty() {
                    return Err(format!("monitor statement {index} names no subsystem"));
                }
            }
            powerio_tx::MonitorStatement::BranchesInSubsystemKvRange {
                subsystem,
                kv_range,
                ..
            }
            | powerio_tx::MonitorStatement::TiesFromSubsystemKvRange {
                subsystem,
                kv_range,
            } => {
                if subsystem.trim().is_empty() {
                    return Err(format!("monitor statement {index} names no subsystem"));
                }
                let (lo, hi) = kv_range;
                if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
                    return Err(format!(
                        "monitor statement {index} states a kV range that does not run low to high on finite ends"
                    ));
                }
            }
            powerio_tx::MonitorStatement::Interface {
                name, rating_mw, ..
            } => {
                if name.trim().is_empty() {
                    return Err(format!("monitor statement {index} names no interface"));
                }
                if rating_mw.is_some_and(|rating| !rating.is_finite()) {
                    return Err(format!(
                        "monitor statement {index} states an interface rating that is not finite"
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Applies the decode time bounds of a sequential simulation before encoding,
/// so every document `serialize` writes is one `deserialize` reads back.
fn validate_mc_sequential_simulation(sim: &McSequentialSimulation) -> Result<(), String> {
    fn identifier(what: &str, value: &str) -> Result<(), String> {
        if value.len() > limits::MAX_IDENTIFIER_BYTES {
            return Err(format!(
                "sequential simulation {what} is {} bytes, over the {} byte identifier limit",
                value.len(),
                limits::MAX_IDENTIFIER_BYTES
            ));
        }
        Ok(())
    }
    fn entries(what: &str, len: usize, max: usize) -> Result<(), String> {
        if len > max {
            return Err(format!(
                "sequential simulation {what} hold {len} entries, over the {max} entry limit"
            ));
        }
        Ok(())
    }
    let collection = |what: &str, len: usize| entries(what, len, MAX_STORED_COLLECTION_ENTRIES);
    let samples = |what: &str, len: usize| entries(what, len, MAX_STORED_PROFILE_POINTS);

    collection("load profiles", sim.load_profiles.len())?;
    collection("growth profiles", sim.growth_profiles.len())?;
    collection("bindings", sim.bindings.len())?;
    collection("observations", sim.observations.len())?;
    for profile in &sim.load_profiles {
        identifier("load profile name", &profile.name)?;
        samples("load profile P samples", profile.p.len())?;
        if let Some(q) = &profile.q {
            samples("load profile Q samples", q.len())?;
        }
        if let McProfileSchedule::ExplicitHours { hours } = &profile.schedule {
            samples("load profile hours", hours.len())?;
        }
    }
    for profile in &sim.growth_profiles {
        identifier("growth profile name", &profile.name)?;
        collection("growth profile years", profile.years.len())?;
        samples("growth profile multipliers", profile.multipliers.len())?;
    }
    for binding in &sim.bindings {
        identifier("binding load name", &binding.load)?;
        for profile in [
            &binding.daily_profile,
            &binding.yearly_profile,
            &binding.duty_profile,
            &binding.growth_profile,
        ]
        .into_iter()
        .flatten()
        {
            identifier("binding profile reference", profile)?;
        }
    }
    identifier("compatibility engine", &sim.settings.compatibility_engine)?;
    for observation in &sim.observations {
        let len = match observation {
            McObservationRequest::TerminalVoltages { terminals } => terminals.len(),
            McObservationRequest::SourcePowers { sources: names }
            | McObservationRequest::LoadPowers { loads: names }
            | McObservationRequest::LineFlows { lines: names }
            | McObservationRequest::TransformerFlows {
                transformers: names,
            } => names.len(),
            McObservationRequest::AllTerminalVoltages
            | McObservationRequest::SummaryEnergyAndLosses => 0,
        };
        collection("observation targets", len)?;
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn validate_value(value: &StoredValue) -> Result<(), String> {
    match value {
        StoredValue::BalancedNetwork(_)
        | StoredValue::MulticonductorNetwork(_)
        | StoredValue::AcScucInstance(_)
        | StoredValue::AcScucSolution(_) => Ok(()),
        StoredValue::McSequentialSimulation(sim) => validate_mc_sequential_simulation(sim),
        StoredValue::GeoLayer(layer) => validate_geo_layer(layer),
        StoredValue::ContingencySet(set) => validate_contingency_set(set),
        StoredValue::SubsystemSet(set) => validate_subsystem_set(set),
        StoredValue::MonitoredSet(set) => validate_monitored_set(set),
        StoredValue::BalancedOperatingPoint(point) => validate_quantities(&point.quantities, 1),
        StoredValue::MulticonductorOperatingPoint(point) => {
            validate_quantities(&point.quantities, 1)
        }
        StoredValue::BalancedNetworkTimeSeries(series) => validate_time_series(series),
        StoredValue::MulticonductorNetworkTimeSeries(series) => validate_time_series(series),
        StoredValue::BalancedOperatingPointTimeSeries(series) => {
            validate_operating_point_series(series)
        }
        StoredValue::MulticonductorOperatingPointTimeSeries(series) => {
            validate_operating_point_series(series)
        }
        StoredValue::BalancedNetworkScenarioSet(set) => validate_scenario_set(set, |_| Ok(())),
        StoredValue::MulticonductorNetworkScenarioSet(set) => {
            validate_scenario_set(set, |_| Ok(()))
        }
        StoredValue::BalancedOperatingPointScenarioSet(set) => {
            validate_operating_point_scenario_set(set)
        }
        StoredValue::MulticonductorOperatingPointScenarioSet(set) => {
            validate_operating_point_scenario_set(set)
        }
        StoredValue::BalancedNetworkTimeSeriesScenarioSet(set) => {
            validate_scenario_set(set, validate_time_series)
        }
        StoredValue::MulticonductorNetworkTimeSeriesScenarioSet(set) => {
            validate_scenario_set(set, validate_time_series)
        }
        StoredValue::BalancedOperatingPointTimeSeriesScenarioSet(set) => {
            validate_scenario_set(set, validate_operating_point_series)
        }
        StoredValue::MulticonductorOperatingPointTimeSeriesScenarioSet(set) => {
            validate_scenario_set(set, validate_operating_point_series)
        }
        StoredValue::DcPfInstance(instance) => {
            validate_stored_assignment(instance.initial_point.as_ref())
        }
        StoredValue::AcPfInstance(instance) => {
            validate_stored_assignment(instance.initial_point.as_ref())
        }
        StoredValue::DcOpfInstance(instance) => {
            validate_stored_assignment(instance.initial_point.as_ref())
        }
        StoredValue::AcOpfInstance(instance) => {
            validate_stored_assignment(instance.initial_point.as_ref())
        }
        StoredValue::AcOtsInstance(instance) => {
            validate_stored_assignment(instance.base.initial_point.as_ref())
        }
        StoredValue::McAcPfInstance(instance) => {
            validate_stored_assignment(instance.initial_point.as_ref())
        }
        StoredValue::McAcOpfInstance(instance) => {
            validate_stored_assignment(instance.initial_point.as_ref())
        }
        StoredValue::LinDist3FlowPfInstance(instance) => {
            validate_stored_assignment(instance.formulation.base.initial_point.as_ref())
        }
        StoredValue::LinDist3FlowOpfInstance(instance) => {
            validate_stored_assignment(instance.base.initial_point.as_ref())
        }
        StoredValue::DcPfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::AcPfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::DcOpfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::AcOpfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::AcOtsSolution(solution) => {
            validate_stored_assignment(solution.instance.base.initial_point.as_ref())?;
            validate_stored_assignment(solution.ac_solution.instance.initial_point.as_ref())
        }
        StoredValue::SocwrOpfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::McAcPfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::McAcOpfSolution(solution) => {
            validate_stored_assignment(solution.instance.initial_point.as_ref())
        }
        StoredValue::LinDist3FlowPfSolution(solution) => {
            validate_stored_assignment(solution.instance.formulation.base.initial_point.as_ref())
        }
        StoredValue::LinDist3FlowOpfSolution(solution) => {
            validate_stored_assignment(solution.instance.base.initial_point.as_ref())
        }
    }
}

fn validate_stored_assignment(
    point: Option<&StoredOperatingPointAssignment>,
) -> Result<(), String> {
    point.map_or(Ok(()), |point| validate_quantities(&point.quantities, 1))
}

fn validate_spans(spans: &[SourceSpan], sources: &HashMap<&str, u64>) -> Result<(), String> {
    for span in spans {
        let Some(byte_length) = sources.get(span.source.0.as_str()) else {
            return Err(format!("unknown source id `{}`", span.source.0));
        };
        if span.byte_start > span.byte_end {
            return Err(format!(
                "source span {}..{} is reversed",
                span.byte_start, span.byte_end
            ));
        }
        if span.byte_end > *byte_length {
            return Err(format!(
                "source span end {} exceeds source length {}",
                span.byte_end, byte_length
            ));
        }
    }
    Ok(())
}

fn validate_pointer(pointer: Option<&str>) -> Result<(), String> {
    if let Some(pointer) = pointer {
        if !pointer.is_empty() && !pointer.starts_with('/') {
            return Err(format!("`{pointer}` is not an RFC 6901 pointer"));
        }
        let bytes = pointer.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'~'
                && (index + 1 == bytes.len() || !matches!(bytes[index + 1], b'0' | b'1'))
            {
                return Err(format!("`{pointer}` is not an RFC 6901 pointer"));
            }
            index += 1;
        }
    }
    Ok(())
}

fn validate_target(
    pointer: Option<&str>,
    stored_value: Option<&serde_json::Value>,
) -> Result<(), String> {
    validate_pointer(pointer)?;
    if let (Some(pointer), Some(value)) = (pointer, stored_value)
        && value.pointer(&format!("/data{pointer}")).is_none()
    {
        return Err(format!(
            "`{pointer}` does not identify a field in value.data"
        ));
    }
    Ok(())
}

fn nonempty(what: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{what} cannot be empty"));
    }
    Ok(())
}

#[cfg(test)]
mod decode_bound_tests {
    use super::*;

    #[test]
    fn collection_entries_are_refused_at_the_decode_bound() {
        let values = vec!["0"; MAX_STORED_COLLECTION_ENTRIES + 1].join(",");
        let text = format!(r#"{{"time_points":[],"values":[{values}]}}"#);
        let error = serde_json::from_str::<StoredTimeSeries<u8>>(&text).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("more than 65536 collection entries"),
            "{error}"
        );
    }

    #[test]
    fn operating_point_values_are_refused_past_the_dimensional_bound() {
        let quantity = |count: usize| {
            let values = vec!["0"; count].join(",");
            format!(r#"{{"identities":[],"values":[{values}]}}"#)
        };
        let accepted =
            serde_json::from_str::<StoredQuantity>(&quantity(MAX_STORED_OPERATING_POINT_VALUES))
                .unwrap();
        assert_eq!(accepted.values.len(), MAX_STORED_OPERATING_POINT_VALUES);
        let error = serde_json::from_str::<StoredQuantity>(&quantity(
            MAX_STORED_OPERATING_POINT_VALUES + 1,
        ))
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("more than 4194304 operating point values"),
            "{error}"
        );
    }

    #[test]
    fn operating_point_identities_pass_the_generic_collection_bound() {
        let identities = vec![r#""t""#; MAX_STORED_COLLECTION_ENTRIES + 1].join(",");
        let text = format!(r#"{{"identities":[{identities}],"values":[]}}"#);
        let quantity = serde_json::from_str::<StoredQuantity>(&text).unwrap();
        assert_eq!(quantity.identities.len(), MAX_STORED_COLLECTION_ENTRIES + 1);
    }

    #[test]
    fn operating_point_quantity_names_are_refused_at_the_decode_bound() {
        let quantities = (0..=MAX_STORED_OPERATING_POINT_QUANTITIES)
            .map(|index| format!(r#""q{index}":{{"identities":[],"values":[]}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let text = format!(r#"{{"network":null,"quantities":{{{quantities}}}}}"#);
        let error =
            serde_json::from_str::<StoredOperatingPoint<serde_json::Value>>(&text).unwrap_err();
        assert!(
            error.to_string().contains("more than 64 quantities"),
            "{error}"
        );
    }

    #[test]
    fn monitored_kv_scopes_and_ranges_reject_nonfinite_or_reversed_values() {
        let invalid_scope = powerio_tx::MonitoredSet {
            statements: vec![powerio_tx::MonitorStatement::VoltageRange {
                scope: powerio_tx::MonitorScope::SubsystemKv {
                    name: "A1".to_owned(),
                    kv: f64::NAN,
                },
                vmin: 0.9,
                vmax: 1.1,
            }],
            ..Default::default()
        };
        assert!(
            validate_monitored_set(&invalid_scope)
                .unwrap_err()
                .contains("base kV is not finite")
        );

        for kv_range in [(f64::NAN, 240.0), (240.0, f64::INFINITY), (240.0, 200.0)] {
            let invalid_range = powerio_tx::MonitoredSet {
                statements: vec![powerio_tx::MonitorStatement::BranchesInSubsystemKvRange {
                    subsystem: "A1".to_owned(),
                    low_voltage_3w: false,
                    kv_range,
                }],
                ..Default::default()
            };
            assert!(
                validate_monitored_set(&invalid_range)
                    .unwrap_err()
                    .contains("kV range that does not run low to high on finite ends")
            );
        }
    }
}

#[cfg(test)]
mod target_tests {
    use super::*;

    /// A value that cannot be copied into a `serde_json::Value`, so a check
    /// that builds the copy fails.
    struct Uncopyable;

    impl Serialize for Uncopyable {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("the value was copied"))
        }
    }

    fn check<V: Serialize>(
        value: &V,
        map_target: &str,
        diagnostic_target: Option<&str>,
    ) -> Result<(), String> {
        let entry = SourceMapEntry {
            target: map_target.to_owned(),
            relation: SourceRelation::Synthetic,
            spans: Vec::new(),
        };
        let diagnostic: Diagnostic = serde_json::from_value(serde_json::json!({
            "id": "d1",
            "severity": "warning",
            "code": "TEST.TARGET",
            "message": "test",
            "target": diagnostic_target,
        }))
        .unwrap();
        validate_records(value, &[], &[entry], &[diagnostic], [], &BTreeMap::new())
    }

    #[test]
    fn root_targets_are_accepted_without_copying_the_value() {
        assert_eq!(check(&Uncopyable, "", None), Ok(()));
        assert_eq!(check(&Uncopyable, "", Some("")), Ok(()));
    }

    #[test]
    fn targets_inside_the_value_are_still_checked() {
        let value = serde_json::json!({"data": {"buses": [1]}});
        assert_eq!(check(&value, "/buses/0", Some("/buses")), Ok(()));
        for (map, diagnostic) in [("/buses/1", None), ("", Some("/buses/1"))] {
            let error = check(&value, map, diagnostic).unwrap_err();
            assert!(error.contains("does not identify a field"), "{error}");
        }
    }
}

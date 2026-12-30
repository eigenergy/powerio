//! The one bridge between a runtime module and PowerIO IR.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use powerio_core::{
    Diagnostic, DiagnosticCode, DiagnosticId, DiagnosticSeverity, Digest, HistoryEntry, HistoryId,
    HistoryKind, PioModule, Producer, SourceDescriptor, SourceId, SourceMapEntry, SourceRelation,
    SourceSpan, TimePoint, TimeSeries,
};

use super::dto::{self, StoredF64, StoredModule, StoredQuantity};

use crate::codes;
use crate::value::{PioScenarioSet, PioTimeSeries, PioValue};
use powerio_prob::{
    BalancedOperatingPointFlag, BalancedOperatingPointQuantity, MulticonductorOperatingPointFlag,
    MulticonductorOperatingPointQuantity,
};

type Result<T> = std::result::Result<T, powerio_core::Error>;

/// Refuse outer IR collections that exceed the reader's bounded-vector limit.
fn check_collection_len(what: &str, len: usize) -> Result<()> {
    if len > dto::MAX_STORED_COLLECTION_ENTRIES {
        return Err(powerio_core::Error::new(
            &codes::EMIT_MODULE_RECORD_CAP,
            format!(
                "a stored {what} would carry {len} entries; PowerIO IR reads at most {}",
                dto::MAX_STORED_COLLECTION_ENTRIES
            ),
        ));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> powerio_core::Error {
    powerio_core::Error::new(&codes::READ_MODULE_INVALID, message)
}

fn with_component_ids(mut network: crate::BalancedNetwork) -> crate::BalancedNetwork {
    network.assign_missing_component_ids();
    network
}

/// Serialize one runtime module to the current PowerIO IR document.
///
/// # Errors
/// A value whose stored form cannot be produced, or a serialization failure.
pub fn encode_module<T: Clone + Into<PioValue>>(module: &PioModule<T>) -> Result<StoredModule<'_>> {
    let stored = StoredModule {
        schema: crate::IR_SCHEMA_NAME.to_string(),
        version: dto::StoredVersion::Text(crate::IR_VERSION.to_owned()),
        producer: dto::Producer {
            name: module.producer().name().to_string(),
            version: module.producer().version().to_string(),
        },
        value: encode_value(module.value().clone().into())?,
        sources: module.sources().iter().map(encode_source).collect(),
        source_map: module
            .source_map()
            .iter()
            .map(encode_map_entry)
            .collect::<Result<_>>()?,
        diagnostics: encode_diagnostics(module.diagnostics()),
        history: module
            .history()
            .iter()
            .map(encode_history)
            .collect::<Result<_>>()?,
        extensions: std::borrow::Cow::Borrowed(module.extensions()),
    };
    dto::validate(&stored).map_err(invalid)?;
    Ok(stored)
}

impl StoredModule<'_> {
    pub(crate) fn to_json(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|error| invalid(error.to_string()))
    }

    pub(crate) fn balanced_network(&self) -> Option<&crate::BalancedNetwork> {
        match &self.value {
            dto::StoredValue::BalancedNetwork(network) => Some(network),
            _ => None,
        }
    }
}

#[cfg(test)]
fn emit_module(module: &PioModule<PioValue>) -> Result<String> {
    encode_module(module)?.to_json()
}

/// Decode one PowerIO IR document this build reads. Any other identity or
/// version is refused with what was found named.
///
/// # Errors
/// An unsupported schema or version, or an invalid document.
pub fn read_module(text: &str) -> Result<PioModule<PioValue>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // One scan decodes the current shape. Only a document that is not one is
    // scanned again, for its header alone, so the refusal can say whether it
    // is a version this build does not read, a readable document that is
    // invalid, or not PowerIO IR at all.
    let decode_error = match serde_json::from_str::<StoredModule>(text) {
        Ok(mut stored) if is_readable(&stored.schema, &stored.version) => {
            if matches!(stored.version, dto::StoredVersion::Integer(VERSION_0_11)) {
                super::legacy::read_ratings(&mut stored.value);
            }
            dto::validate(&stored).map_err(invalid)?;
            return decode_stored(stored);
        }
        Ok(stored) => {
            let producer = format!("{} {}", stored.producer.name, stored.producer.version);
            return Err(unsupported(
                &stored.schema,
                Some(&stored.version),
                Some(&producer),
            ));
        }
        Err(error) => error,
    };
    let header: dto::StoredHeader =
        serde_json::from_str(text).map_err(|error| invalid(error.to_string()))?;
    let producer = header.producer.as_ref().and_then(describe_producer);
    match (header.schema.as_deref(), header.version) {
        (Some(schema), Some(version)) if is_readable(schema, &version) => {
            Err(invalid(decode_error.to_string()))
        }
        (Some(schema), version) => Err(unsupported(schema, version.as_ref(), producer.as_deref())),
        (None, _) => Err(powerio_core::Error::new(
            &codes::READ_MODULE_UNSUPPORTED,
            "the document is not PowerIO IR",
        )),
    }
}

/// The integer `version` every 0.11 release wrote. Those documents use
/// record layouts this build still reads, so they decode as they always did.
const VERSION_0_11: u64 = 2;

/// A release a document names, `MAJOR.MINOR.PATCH`, kept to the parts that
/// decide its series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Release {
    major: u64,
    minor: u64,
}

impl Release {
    /// Three decimal numbers without signs or leading zeros. A prerelease or
    /// build suffix is not a release a document states.
    fn parse(text: &str) -> Option<Self> {
        fn number(part: &str) -> Option<u64> {
            let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            let canonical = part == "0" || !part.starts_with('0');
            if digits && canonical {
                part.parse().ok()
            } else {
                None
            }
        }
        let mut parts = text.split('.');
        let release = Self {
            major: number(parts.next()?)?,
            minor: number(parts.next()?)?,
        };
        number(parts.next()?)?;
        parts.next().is_none().then_some(release)
    }

    /// The release whose schema this build writes, [`crate::IR_VERSION`],
    /// parsed once. `version_tests` checks that the constant parses.
    fn current() -> Self {
        static CURRENT: LazyLock<Release> = LazyLock::new(|| {
            Release::parse(crate::IR_VERSION).expect("IR_VERSION names a release")
        });
        *CURRENT
    }

    /// The release series as Cargo defines it: one minor release within 0.x
    /// and one major release from 1.0 on. Later series compare greater.
    fn series(self) -> (u64, u64) {
        if self.major == 0 {
            (0, self.minor)
        } else {
            (self.major, 0)
        }
    }

    /// The series as the documentation writes it: `0.12.x` or `1.x`.
    fn series_name(self) -> String {
        if self.major == 0 {
            format!("0.{}.x", self.minor)
        } else {
            format!("{}.x", self.major)
        }
    }
}

/// A `pio-ir` document from a release in this build's series, or one with
/// the integer version 0.11 wrote.
fn is_readable(schema: &str, version: &dto::StoredVersion) -> bool {
    schema == crate::IR_SCHEMA_NAME
        && match version {
            dto::StoredVersion::Integer(version) => *version == VERSION_0_11,
            dto::StoredVersion::Text(text) => Release::parse(text)
                .is_some_and(|release| release.series() == Release::current().series()),
            dto::StoredVersion::Other(_) => false,
        }
}

/// The producer a document states, as a refusal names it: `name version`
/// when both are strings, either one alone, or nothing.
fn describe_producer(producer: &serde_json::Value) -> Option<String> {
    let name = producer.get("name").and_then(serde_json::Value::as_str);
    let version = producer.get("version").and_then(serde_json::Value::as_str);
    match (name, version) {
        (Some(name), Some(version)) => Some(format!("{name} {version}")),
        (Some(name), None) => Some(name.to_owned()),
        (None, Some(version)) => Some(format!("version {version}")),
        (None, None) => None,
    }
}

/// The refusal for an identity or version this build does not read. It
/// names what the document states, producer included, and the remedy.
fn unsupported(
    schema: &str,
    version: Option<&dto::StoredVersion>,
    producer: Option<&str>,
) -> powerio_core::Error {
    let current = Release::current();
    let regenerate = format!(
        "this build reads `{}` documents from the {} release series and version {VERSION_0_11} \
         documents from 0.11.x; regenerate this document from its source data",
        crate::IR_SCHEMA_NAME,
        current.series_name()
    );
    let guidance = match version {
        Some(dto::StoredVersion::Text(text)) if schema == crate::IR_SCHEMA_NAME => {
            match Release::parse(text) {
                Some(release) if release.series() > current.series() => {
                    format!("upgrade PowerIO to a {} release", release.series_name())
                }
                Some(_) => regenerate,
                None => format!(
                    "the version is not a release such as \"{}\"; {regenerate}",
                    crate::IR_VERSION
                ),
            }
        }
        // 0.11 readers sent a later integer version to a newer release. The
        // remedy still begins `upgrade PowerIO`, the text bindings match.
        Some(dto::StoredVersion::Integer(version))
            if schema == crate::IR_SCHEMA_NAME && *version > VERSION_0_11 =>
        {
            "upgrade PowerIO to a release that reads this later version".to_owned()
        }
        _ => regenerate,
    };
    let version = version.map_or_else(|| "<none>".to_owned(), ToString::to_string);
    let written_by =
        producer.map_or_else(String::new, |producer| format!(" written by {producer}"));
    powerio_core::Error::new(
        &codes::READ_MODULE_UNSUPPORTED,
        format!("unsupported stored module `{schema}` version {version}{written_by}: {guidance}"),
    )
}

// ---- value encoding ---------------------------------------------------------

fn encode_value(value: PioValue) -> Result<dto::StoredValue> {
    Ok(match value {
        // A water network has no stored layout in this IR release; its
        // exchange format is EPANET `.inp` through `emit`.
        PioValue::WaterNetwork(_) => {
            return Err(powerio_core::Error::new(
                &codes::EMIT_MODULE_UNSUPPORTED_VALUE,
                "powerio.WaterNetwork has no PowerIO IR layout in this release; emit it as `epanet-inp`",
            ));
        }
        PioValue::BalancedNetwork(network) => {
            dto::StoredValue::BalancedNetwork(Box::new(with_component_ids(network)))
        }
        PioValue::MulticonductorNetwork(network) => {
            dto::StoredValue::MulticonductorNetwork(Box::new(network))
        }
        PioValue::GeoLayer(layer) => dto::StoredValue::GeoLayer(Box::new(layer)),
        PioValue::ContingencySet(set) => dto::StoredValue::ContingencySet(Box::new(set)),
        PioValue::SubsystemSet(set) => dto::StoredValue::SubsystemSet(Box::new(set)),
        PioValue::MonitoredSet(set) => dto::StoredValue::MonitoredSet(Box::new(set)),
        PioValue::BalancedOperatingPoint(ref point) => {
            dto::StoredValue::BalancedOperatingPoint(encode_balanced_point(point)?)
        }
        PioValue::MulticonductorOperatingPoint(ref point) => {
            dto::StoredValue::MulticonductorOperatingPoint(encode_mc_point(point)?)
        }
        PioValue::TimeSeries(ref series) => encode_time_series(series)?,
        PioValue::ScenarioSet(ref set) => encode_scenario_set(set)?,
        PioValue::DcPfInstance(ref instance) => {
            dto::StoredValue::DcPfInstance(encode_dc_pf_instance(instance)?)
        }
        PioValue::AcPfInstance(ref instance) => {
            dto::StoredValue::AcPfInstance(encode_ac_pf_instance(instance)?)
        }
        PioValue::DcOpfInstance(ref instance) => {
            dto::StoredValue::DcOpfInstance(encode_dc_opf_instance(instance)?)
        }
        PioValue::AcOpfInstance(ref instance) => {
            dto::StoredValue::AcOpfInstance(encode_ac_opf_instance(instance)?)
        }
        PioValue::AcOtsInstance(ref instance) => {
            dto::StoredValue::AcOtsInstance(Box::new(encode_ac_ots_instance(instance)?))
        }
        PioValue::McAcPfInstance(ref instance) => {
            dto::StoredValue::McAcPfInstance(encode_mc_ac_pf_instance(instance)?)
        }
        PioValue::McAcOpfInstance(ref instance) => {
            dto::StoredValue::McAcOpfInstance(encode_mc_ac_opf_instance(instance)?)
        }
        PioValue::McSequentialSimulation(ref sim) => dto::StoredValue::McSequentialSimulation(
            Box::new(encode_mc_sequential_simulation(sim)?),
        ),
        PioValue::LinDist3FlowPfInstance(ref instance) => {
            dto::StoredValue::LinDist3FlowPfInstance(encode_lindist3flow_pf_instance(instance)?)
        }
        PioValue::LinDist3FlowOpfInstance(ref instance) => {
            dto::StoredValue::LinDist3FlowOpfInstance(encode_lindist3flow_opf_instance(instance)?)
        }
        PioValue::AcScucInstance(ref instance) => {
            dto::StoredValue::AcScucInstance(dto::AcScucInstance {
                network: Box::new(with_component_ids(instance.network().clone())),
                inputs: Box::new(instance.inputs().clone()),
            })
        }
        PioValue::DcPfSolution(ref solution) => {
            dto::StoredValue::DcPfSolution(Box::new(encode_dc_pf_solution(solution)?))
        }
        PioValue::AcPfSolution(ref solution) => {
            dto::StoredValue::AcPfSolution(Box::new(encode_ac_pf_solution(solution)?))
        }
        PioValue::DcOpfSolution(ref solution) => {
            dto::StoredValue::DcOpfSolution(Box::new(encode_dc_opf_solution(solution)?))
        }
        PioValue::AcOpfSolution(ref solution) => {
            dto::StoredValue::AcOpfSolution(Box::new(encode_ac_opf_solution(solution)?))
        }
        PioValue::AcOtsSolution(ref solution) => {
            dto::StoredValue::AcOtsSolution(Box::new(encode_ac_ots_solution(solution)?))
        }
        PioValue::SocwrOpfSolution(ref solution) => {
            dto::StoredValue::SocwrOpfSolution(Box::new(encode_socwr_opf_solution(solution)?))
        }
        PioValue::McAcPfSolution(ref solution) => {
            dto::StoredValue::McAcPfSolution(Box::new(encode_mc_ac_pf_solution(solution)?))
        }
        PioValue::McAcOpfSolution(ref solution) => {
            dto::StoredValue::McAcOpfSolution(Box::new(encode_mc_ac_opf_solution(solution)?))
        }
        PioValue::LinDist3FlowPfSolution(ref solution) => dto::StoredValue::LinDist3FlowPfSolution(
            Box::new(encode_lindist3flow_pf_solution(solution)?),
        ),
        PioValue::LinDist3FlowOpfSolution(ref solution) => {
            dto::StoredValue::LinDist3FlowOpfSolution(Box::new(encode_lindist3flow_opf_solution(
                solution,
            )?))
        }
        PioValue::AcScucSolution(ref solution) => {
            dto::StoredValue::AcScucSolution(Box::new(encode_ac_scuc_solution(solution)))
        }
    })
}

const BALANCED_NETWORK_TYPE: &str = "powerio.BalancedNetwork";
const MULTICONDUCTOR_NETWORK_TYPE: &str = "powerio.MulticonductorNetwork";
const BALANCED_POINT_TYPE: &str = "powerio.OperatingPoint<powerio.BalancedNetwork>";
const MULTICONDUCTOR_POINT_TYPE: &str = "powerio.OperatingPoint<powerio.MulticonductorNetwork>";
const BALANCED_NETWORK_SERIES_TYPE: &str = "powerio.TimeSeries<powerio.BalancedNetwork>";
const MULTICONDUCTOR_NETWORK_SERIES_TYPE: &str =
    "powerio.TimeSeries<powerio.MulticonductorNetwork>";
const BALANCED_POINT_SERIES_TYPE: &str =
    "powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>";
const MULTICONDUCTOR_POINT_SERIES_TYPE: &str =
    "powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>";

fn encode_time_series(series: &PioTimeSeries) -> Result<dto::StoredValue> {
    check_collection_len("time points", series.time_points().len())?;
    check_collection_len("time-series values", series.values().len())?;
    Ok(match series.element_type() {
        BALANCED_NETWORK_TYPE => {
            dto::StoredValue::BalancedNetworkTimeSeries(encode_balanced_network_series(series)?)
        }
        MULTICONDUCTOR_NETWORK_TYPE => dto::StoredValue::MulticonductorNetworkTimeSeries(
            encode_multiconductor_network_series(series)?,
        ),
        BALANCED_POINT_TYPE => dto::StoredValue::BalancedOperatingPointTimeSeries(
            encode_balanced_point_series(series)?,
        ),
        MULTICONDUCTOR_POINT_TYPE => dto::StoredValue::MulticonductorOperatingPointTimeSeries(
            encode_multiconductor_point_series(series)?,
        ),
        other => {
            return Err(invalid(format!(
                "PowerIO IR cannot encode a time series of `{other}`"
            )));
        }
    })
}

fn encode_balanced_network_series(
    series: &PioTimeSeries,
) -> Result<dto::StoredTimeSeries<crate::BalancedNetwork>> {
    check_collection_len("time points", series.time_points().len())?;
    check_collection_len("time-series values", series.values().len())?;
    let values = series
        .values()
        .values()
        .iter()
        .map(|value| match value {
            PioValue::BalancedNetwork(network) => Ok(with_component_ids(network.clone())),
            other => Err(collection_element_mismatch(series.element_type(), other)),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredTimeSeries {
        time_points: series.time_points().iter().map(encode_time_point).collect(),
        values,
    })
}

fn encode_multiconductor_network_series(
    series: &PioTimeSeries,
) -> Result<dto::StoredTimeSeries<powerio_dist::MulticonductorNetwork>> {
    check_collection_len("time points", series.time_points().len())?;
    check_collection_len("time-series values", series.values().len())?;
    let values = series
        .values()
        .values()
        .iter()
        .map(|value| match value {
            PioValue::MulticonductorNetwork(network) => Ok(network.clone()),
            other => Err(collection_element_mismatch(series.element_type(), other)),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredTimeSeries {
        time_points: series.time_points().iter().map(encode_time_point).collect(),
        values,
    })
}

fn encode_balanced_point_series(
    series: &PioTimeSeries,
) -> Result<dto::StoredOperatingPointTimeSeries<crate::BalancedNetwork>> {
    let values = series
        .values()
        .values()
        .iter()
        .map(|value| match value {
            PioValue::BalancedOperatingPoint(point) => Ok(point.clone()),
            other => Err(collection_element_mismatch(series.element_type(), other)),
        })
        .collect::<Result<Vec<_>>>()?;
    let typed = TimeSeries::new(series.time_points().to_vec(), values)
        .map_err(|error| invalid(error.to_string()))?;
    encode_balanced_operating_point_series(&typed)
}

fn encode_multiconductor_point_series(
    series: &PioTimeSeries,
) -> Result<dto::StoredOperatingPointTimeSeries<powerio_dist::MulticonductorNetwork>> {
    let values = series
        .values()
        .values()
        .iter()
        .map(|value| match value {
            PioValue::MulticonductorOperatingPoint(point) => Ok(point.clone()),
            other => Err(collection_element_mismatch(series.element_type(), other)),
        })
        .collect::<Result<Vec<_>>>()?;
    let typed = TimeSeries::new(series.time_points().to_vec(), values)
        .map_err(|error| invalid(error.to_string()))?;
    encode_multiconductor_operating_point_series(&typed)
}

fn encode_scenario_entries<T>(
    set: &PioScenarioSet,
    mut encode: impl FnMut(&PioValue) -> Result<T>,
) -> Result<dto::StoredScenarioSet<T>> {
    let scenarios = set
        .values()
        .iter()
        .map(|scenario| {
            Ok(dto::StoredScenario {
                id: scenario.id().as_str().to_string(),
                probability: scenario.probability().map(StoredF64),
                value: encode(scenario.value())?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredScenarioSet { scenarios })
}

fn encode_scenario_set(set: &PioScenarioSet) -> Result<dto::StoredValue> {
    check_collection_len("scenario entries", set.len())?;
    set.values().validate()?;
    Ok(match set.element_type() {
        BALANCED_NETWORK_TYPE => {
            dto::StoredValue::BalancedNetworkScenarioSet(encode_scenario_entries(set, |value| {
                match value {
                    PioValue::BalancedNetwork(network) => Ok(with_component_ids(network.clone())),
                    other => Err(collection_element_mismatch(set.element_type(), other)),
                }
            })?)
        }
        MULTICONDUCTOR_NETWORK_TYPE => dto::StoredValue::MulticonductorNetworkScenarioSet(
            encode_scenario_entries(set, |value| match value {
                PioValue::MulticonductorNetwork(network) => Ok(network.clone()),
                other => Err(collection_element_mismatch(set.element_type(), other)),
            })?,
        ),
        BALANCED_POINT_TYPE => dto::StoredValue::BalancedOperatingPointScenarioSet(
            encode_balanced_point_scenarios(set)?,
        ),
        MULTICONDUCTOR_POINT_TYPE => dto::StoredValue::MulticonductorOperatingPointScenarioSet(
            encode_multiconductor_point_scenarios(set)?,
        ),
        BALANCED_NETWORK_SERIES_TYPE => dto::StoredValue::BalancedNetworkTimeSeriesScenarioSet(
            encode_scenario_entries(set, |value| {
                encode_balanced_network_series(expect_series(value, set.element_type())?)
            })?,
        ),
        MULTICONDUCTOR_NETWORK_SERIES_TYPE => {
            dto::StoredValue::MulticonductorNetworkTimeSeriesScenarioSet(encode_scenario_entries(
                set,
                |value| {
                    encode_multiconductor_network_series(expect_series(value, set.element_type())?)
                },
            )?)
        }
        BALANCED_POINT_SERIES_TYPE => {
            dto::StoredValue::BalancedOperatingPointTimeSeriesScenarioSet(encode_scenario_entries(
                set,
                |value| encode_balanced_point_series(expect_series(value, set.element_type())?),
            )?)
        }
        MULTICONDUCTOR_POINT_SERIES_TYPE => {
            dto::StoredValue::MulticonductorOperatingPointTimeSeriesScenarioSet(
                encode_scenario_entries(set, |value| {
                    encode_multiconductor_point_series(expect_series(value, set.element_type())?)
                })?,
            )
        }
        other => {
            return Err(invalid(format!(
                "PowerIO IR cannot encode a scenario set of `{other}`"
            )));
        }
    })
}

fn expect_series<'a>(value: &'a PioValue, declared: &str) -> Result<&'a PioTimeSeries> {
    match value {
        PioValue::TimeSeries(series) if series.type_name() == declared => Ok(series),
        other => Err(collection_element_mismatch(declared, other)),
    }
}

fn collection_element_mismatch(declared: &str, value: &PioValue) -> powerio_core::Error {
    invalid(format!(
        "collection declares `{declared}` elements but contains `{}`",
        value.type_name()
    ))
}

const BALANCED_NUMERIC_QUANTITIES: [BalancedOperatingPointQuantity; 11] = [
    BalancedOperatingPointQuantity::BusVoltageMagnitude,
    BalancedOperatingPointQuantity::BusVoltageAngle,
    BalancedOperatingPointQuantity::BusActiveInjection,
    BalancedOperatingPointQuantity::BusReactiveInjection,
    BalancedOperatingPointQuantity::GeneratorActivePower,
    BalancedOperatingPointQuantity::GeneratorReactivePower,
    BalancedOperatingPointQuantity::GeneratorVoltageSetpoint,
    BalancedOperatingPointQuantity::LoadActivePower,
    BalancedOperatingPointQuantity::LoadReactivePower,
    BalancedOperatingPointQuantity::BranchTapRatio,
    BalancedOperatingPointQuantity::BranchPhaseShift,
];

const BALANCED_FLAGS: [BalancedOperatingPointFlag; 3] = [
    BalancedOperatingPointFlag::GeneratorInService,
    BalancedOperatingPointFlag::BranchInService,
    BalancedOperatingPointFlag::SwitchClosed,
];

const MULTICONDUCTOR_NUMERIC_QUANTITIES: [MulticonductorOperatingPointQuantity; 8] = [
    MulticonductorOperatingPointQuantity::TerminalVoltageMagnitude,
    MulticonductorOperatingPointQuantity::TerminalVoltageAngle,
    MulticonductorOperatingPointQuantity::LoadActivePower,
    MulticonductorOperatingPointQuantity::LoadReactivePower,
    MulticonductorOperatingPointQuantity::GeneratorActivePower,
    MulticonductorOperatingPointQuantity::GeneratorReactivePower,
    MulticonductorOperatingPointQuantity::TransformerTap,
    MulticonductorOperatingPointQuantity::CapacitorSteps,
];

const MULTICONDUCTOR_FLAGS: [MulticonductorOperatingPointFlag; 1] =
    [MulticonductorOperatingPointFlag::SwitchClosed];

fn dc_formula_from_name(name: &str) -> Result<crate::BranchSusceptanceFormula> {
    crate::BranchSusceptanceFormula::from_formula_name(name)
        .ok_or_else(|| invalid(format!("unknown branch susceptance formula `{name}`")))
}

/// Refuse an operating point or solution vector longer than the reader
/// accepts, so `serialize` never writes a document `deserialize` refuses.
fn check_operating_point_len(len: usize) -> Result<()> {
    if len > dto::MAX_STORED_OPERATING_POINT_VALUES {
        return Err(powerio_core::Error::new(
            &codes::EMIT_MODULE_RECORD_CAP,
            format!(
                "a stored record would carry {len} operating point values; PowerIO IR reads at \
                 most {}",
                dto::MAX_STORED_OPERATING_POINT_VALUES
            ),
        ));
    }
    Ok(())
}

fn bounded_values(values: Vec<StoredF64>) -> Result<Vec<StoredF64>> {
    check_operating_point_len(values.len())?;
    Ok(values)
}

fn stored_numbers<'a>(values: impl IntoIterator<Item = (&'a str, f64)>) -> Result<StoredQuantity> {
    let (identities, values) = values
        .into_iter()
        .map(|(identity, value)| (dto::StoredIdentity(identity.to_string()), StoredF64(value)))
        .unzip();
    let quantity = StoredQuantity { identities, values };
    check_operating_point_len(quantity.identities.len())?;
    Ok(quantity)
}

fn stored_flags<'a>(values: impl IntoIterator<Item = (&'a str, bool)>) -> Result<StoredQuantity> {
    let (identities, values) = values
        .into_iter()
        .map(|(identity, value)| {
            (
                dto::StoredIdentity(identity.to_string()),
                StoredF64(f64::from(u8::from(value))),
            )
        })
        .unzip();
    let quantity = StoredQuantity { identities, values };
    check_operating_point_len(quantity.identities.len())?;
    Ok(quantity)
}

fn encode_balanced_point_assignment(
    point: &powerio_prob::OperatingPoint<crate::BalancedNetwork>,
) -> Result<dto::StoredOperatingPointAssignment> {
    let mut quantities = BTreeMap::new();
    for quantity in BALANCED_NUMERIC_QUANTITIES {
        if let Some(values) = point.values(quantity) {
            quantities.insert(quantity.name().to_string(), stored_numbers(values)?);
        }
    }
    for flag in BALANCED_FLAGS {
        if let Some(values) = point.flags(flag) {
            quantities.insert(flag.name().to_string(), stored_flags(values)?);
        }
    }
    Ok(dto::StoredOperatingPointAssignment { quantities })
}

fn encode_mc_point_assignment(
    point: &powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>,
) -> Result<dto::StoredOperatingPointAssignment> {
    let mut quantities = BTreeMap::new();
    for quantity in MULTICONDUCTOR_NUMERIC_QUANTITIES {
        if let Some(values) = point.values(quantity) {
            quantities.insert(quantity.name().to_string(), stored_numbers(values)?);
        }
    }
    for flag in MULTICONDUCTOR_FLAGS {
        if let Some(values) = point.flags(flag) {
            quantities.insert(flag.name().to_string(), stored_flags(values)?);
        }
    }
    Ok(dto::StoredOperatingPointAssignment { quantities })
}

/// Assign the persistent identities written with a balanced network while
/// retaining the operating point's table ordered values.
fn align_balanced_quantity_identities(
    network: &crate::BalancedNetwork,
    mut quantities: BTreeMap<String, StoredQuantity>,
) -> Result<BTreeMap<String, StoredQuantity>> {
    for (name, quantity) in &mut quantities {
        let identities = balanced_identity_order(network, name)?;
        if quantity.identities.len() != identities.len() {
            return Err(invalid(format!(
                "quantity `{name}` has {} identities; the network resolves {}",
                quantity.identities.len(),
                identities.len()
            )));
        }
        quantity.identities = identities.into_iter().map(dto::StoredIdentity).collect();
    }
    Ok(quantities)
}

fn encode_balanced_point(
    point: &powerio_prob::OperatingPoint<crate::BalancedNetwork>,
) -> Result<dto::StoredOperatingPoint<crate::BalancedNetwork>> {
    let network = with_component_ids(point.network().clone());
    let quantities = align_balanced_quantity_identities(
        &network,
        encode_balanced_point_assignment(point)?.quantities,
    )?;
    Ok(dto::StoredOperatingPoint {
        network: Box::new(network),
        quantities,
    })
}

fn encode_mc_point(
    point: &powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>,
) -> Result<dto::StoredOperatingPoint<powerio_dist::MulticonductorNetwork>> {
    Ok(dto::StoredOperatingPoint {
        network: Box::new(point.network().clone()),
        quantities: encode_mc_point_assignment(point)?.quantities,
    })
}

fn ensure_same_network<'a, N: serde::Serialize + 'a>(
    expected: &N,
    networks: impl IntoIterator<Item = &'a N>,
) -> Result<()> {
    let expected = serde_json::to_vec(expected).map_err(|error| invalid(error.to_string()))?;
    for (position, network) in networks.into_iter().enumerate() {
        let candidate = serde_json::to_vec(network).map_err(|error| invalid(error.to_string()))?;
        if candidate != expected {
            return Err(invalid(format!(
                "operating point collection entry {position} uses a different base network"
            )));
        }
    }
    Ok(())
}

fn encode_balanced_operating_point_series(
    series: &TimeSeries<powerio_prob::OperatingPoint<crate::BalancedNetwork>>,
) -> Result<dto::StoredOperatingPointTimeSeries<crate::BalancedNetwork>> {
    check_collection_len("time-series time points", series.time_points().len())?;
    check_collection_len("time-series values", series.values().len())?;
    let Some(first) = series.values().first() else {
        return Ok(dto::StoredOperatingPointTimeSeries {
            network: None,
            time_points: Vec::new(),
            values: Vec::new(),
        });
    };
    ensure_same_network(
        first.network(),
        series
            .values()
            .iter()
            .map(powerio_prob::OperatingPoint::network),
    )?;
    let network = with_component_ids(first.network().clone());
    let values = series
        .values()
        .iter()
        .map(|point| {
            align_balanced_quantity_identities(
                &network,
                encode_balanced_point_assignment(point)?.quantities,
            )
            .map(|quantities| dto::StoredOperatingPointAssignment { quantities })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredOperatingPointTimeSeries {
        network: Some(Box::new(network)),
        time_points: series.time_points().iter().map(encode_time_point).collect(),
        values,
    })
}

fn encode_multiconductor_operating_point_series(
    series: &TimeSeries<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>>,
) -> Result<dto::StoredOperatingPointTimeSeries<powerio_dist::MulticonductorNetwork>> {
    check_collection_len("time-series time points", series.time_points().len())?;
    check_collection_len("time-series values", series.values().len())?;
    let Some(first) = series.values().first() else {
        return Ok(dto::StoredOperatingPointTimeSeries {
            network: None,
            time_points: Vec::new(),
            values: Vec::new(),
        });
    };
    ensure_same_network(
        first.network(),
        series
            .values()
            .iter()
            .map(powerio_prob::OperatingPoint::network),
    )?;
    let values = series
        .values()
        .iter()
        .map(encode_mc_point_assignment)
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredOperatingPointTimeSeries {
        network: Some(Box::new(first.network().clone())),
        time_points: series.time_points().iter().map(encode_time_point).collect(),
        values,
    })
}

fn encode_balanced_point_scenarios(
    set: &PioScenarioSet,
) -> Result<dto::StoredOperatingPointScenarioSet<crate::BalancedNetwork>> {
    let first = set.values().iter().next().map(|scenario| {
        let PioValue::BalancedOperatingPoint(point) = scenario.value() else {
            return Err(collection_element_mismatch(
                set.element_type(),
                scenario.value(),
            ));
        };
        Ok(point)
    });
    let Some(first) = first.transpose()? else {
        return Ok(dto::StoredOperatingPointScenarioSet {
            network: None,
            scenarios: Vec::new(),
        });
    };
    let points = set
        .values()
        .iter()
        .map(|scenario| match scenario.value() {
            PioValue::BalancedOperatingPoint(point) => Ok((scenario, point)),
            other => Err(collection_element_mismatch(set.element_type(), other)),
        })
        .collect::<Result<Vec<_>>>()?;
    ensure_same_network(
        first.network(),
        points.iter().map(|(_, point)| point.network()),
    )?;
    let network = with_component_ids(first.network().clone());
    let scenarios = points
        .into_iter()
        .map(|(scenario, point)| {
            let quantities = align_balanced_quantity_identities(
                &network,
                encode_balanced_point_assignment(point)?.quantities,
            )?;
            Ok(dto::StoredOperatingPointScenario {
                id: scenario.id().as_str().to_string(),
                probability: scenario.probability().map(StoredF64),
                quantities,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredOperatingPointScenarioSet {
        network: Some(Box::new(network)),
        scenarios,
    })
}

fn encode_multiconductor_point_scenarios(
    set: &PioScenarioSet,
) -> Result<dto::StoredOperatingPointScenarioSet<powerio_dist::MulticonductorNetwork>> {
    let first = set.values().iter().next().map(|scenario| {
        let PioValue::MulticonductorOperatingPoint(point) = scenario.value() else {
            return Err(collection_element_mismatch(
                set.element_type(),
                scenario.value(),
            ));
        };
        Ok(point)
    });
    let Some(first) = first.transpose()? else {
        return Ok(dto::StoredOperatingPointScenarioSet {
            network: None,
            scenarios: Vec::new(),
        });
    };
    let points = set
        .values()
        .iter()
        .map(|scenario| match scenario.value() {
            PioValue::MulticonductorOperatingPoint(point) => Ok((scenario, point)),
            other => Err(collection_element_mismatch(set.element_type(), other)),
        })
        .collect::<Result<Vec<_>>>()?;
    ensure_same_network(
        first.network(),
        points.iter().map(|(_, point)| point.network()),
    )?;
    let scenarios = points
        .into_iter()
        .map(|(scenario, point)| {
            Ok(dto::StoredOperatingPointScenario {
                id: scenario.id().as_str().to_string(),
                probability: scenario.probability().map(StoredF64),
                quantities: encode_mc_point_assignment(point)?.quantities,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(dto::StoredOperatingPointScenarioSet {
        network: Some(Box::new(first.network().clone())),
        scenarios,
    })
}

/// A stored quantity's identities must be exactly the order the network
/// resolves for it; a permutation or a different set is refused rather than
/// silently rebound to positions the document did not state.
fn check_identity_order(
    quantity: &str,
    stated: &[dto::StoredIdentity],
    resolved: &[String],
) -> Result<()> {
    if stated.len() != resolved.len() {
        return Err(invalid(format!(
            "quantity `{quantity}` states {} identities; the network resolves {}",
            stated.len(),
            resolved.len()
        )));
    }
    if let Some(position) = stated.iter().zip(resolved).position(|(a, b)| a.0 != *b) {
        return Err(invalid(format!(
            "quantity `{quantity}` identity {position} is `{}`; the network resolves `{}` at \
             that position",
            stated[position].0, resolved[position]
        )));
    }
    Ok(())
}

fn decode_balanced_point_assignment(
    network: &crate::BalancedNetwork,
    stored: dto::StoredOperatingPointAssignment,
) -> Result<powerio_prob::OperatingPoint<crate::BalancedNetwork>> {
    let time_points =
        vec![TimePoint::new("initial", None).map_err(|error| invalid(error.to_string()))?];
    let mut builder =
        powerio_prob::BalancedOperatingPointBuilder::new(network.clone(), time_points);
    for (name, quantity) in stored.quantities {
        let resolved = balanced_identity_order(network, &name)?;
        check_identity_order(&name, &quantity.identities, &resolved)?;
        let values: Vec<f64> = quantity.values.iter().map(|value| value.0).collect();
        builder = balanced_dense_by_name(builder, &name, values)?;
    }
    let series = builder
        .build()
        .map_err(|error| invalid(error.to_string()))?;
    series
        .values()
        .first()
        .cloned()
        .ok_or_else(|| invalid("a stored operating point decoded to no point"))
}

fn decode_mc_point_assignment(
    network: &powerio_dist::MulticonductorNetwork,
    stored: dto::StoredOperatingPointAssignment,
) -> Result<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>> {
    let time_points =
        vec![TimePoint::new("initial", None).map_err(|error| invalid(error.to_string()))?];
    let mut builder =
        powerio_prob::MulticonductorOperatingPointBuilder::new(network.clone(), time_points);
    for (name, quantity) in stored.quantities {
        let resolved = multiconductor_identity_order(network, &name)?;
        check_identity_order(&name, &quantity.identities, &resolved)?;
        let values: Vec<f64> = quantity.values.iter().map(|value| value.0).collect();
        builder = mc_dense_by_name(builder, &name, values)?;
    }
    let series = builder
        .build()
        .map_err(|error| invalid(error.to_string()))?;
    series
        .values()
        .first()
        .cloned()
        .ok_or_else(|| invalid("a stored operating point decoded to no point"))
}

fn mc_dense_by_name(
    builder: powerio_prob::MulticonductorOperatingPointBuilder,
    name: &str,
    values: Vec<f64>,
) -> Result<powerio_prob::MulticonductorOperatingPointBuilder> {
    Ok(match name {
        "terminal_voltage_magnitude" => builder.terminal_voltage_magnitudes(values),
        "terminal_voltage_angle" => builder.terminal_voltage_angles(values),
        "load_active_power" => builder.load_active_powers(values),
        "load_reactive_power" => builder.load_reactive_powers(values),
        "generator_active_power" => builder.generator_active_powers(values),
        "generator_reactive_power" => builder.generator_reactive_powers(values),
        "switch_closed" => builder.switch_closed(decode_flags(name, values)?),
        "transformer_tap" => builder.transformer_taps(values),
        "capacitor_steps" => builder.capacitor_steps(values),
        other => {
            return Err(invalid(format!(
                "`{other}` is not a multiconductor operating point quantity"
            )));
        }
    })
}

fn balanced_dense_by_name(
    builder: powerio_prob::BalancedOperatingPointBuilder,
    name: &str,
    values: Vec<f64>,
) -> Result<powerio_prob::BalancedOperatingPointBuilder> {
    Ok(match name {
        "bus_voltage_magnitude" => builder.bus_voltage_magnitudes(values),
        "bus_voltage_angle" => builder.bus_voltage_angles(values),
        "bus_active_injection" => builder.bus_active_injections(values),
        "bus_reactive_injection" => builder.bus_reactive_injections(values),
        "generator_active_power" => builder.generator_active_powers(values),
        "generator_reactive_power" => builder.generator_reactive_powers(values),
        "generator_voltage_setpoint" => builder.generator_voltage_setpoints(values),
        "generator_in_service" => builder.generator_in_service(decode_flags(name, values)?),
        "load_active_power" => builder.load_active_powers(values),
        "load_reactive_power" => builder.load_reactive_powers(values),
        "branch_in_service" => builder.branch_in_service(decode_flags(name, values)?),
        "branch_tap_ratio" => builder.branch_tap_ratios(values),
        "branch_phase_shift" => builder.branch_phase_shifts(values),
        "switch_closed" => builder.switch_closed(decode_flags(name, values)?),
        other => {
            return Err(invalid(format!(
                "`{other}` is not a balanced operating point quantity"
            )));
        }
    })
}

fn decode_flags(name: &str, values: Vec<f64>) -> Result<Vec<bool>> {
    values
        .into_iter()
        .map(|value| match value {
            0.0 => Ok(false),
            1.0 => Ok(true),
            other => Err(invalid(format!(
                "boolean operating point quantity `{name}` contains {other}; expected 0 or 1"
            ))),
        })
        .collect()
}

fn row_identity(uid: Option<&str>, table: &str, row: usize) -> String {
    uid.map_or_else(|| format!("{table}:{row}"), str::to_string)
}

fn balanced_identity_order(network: &crate::BalancedNetwork, name: &str) -> Result<Vec<String>> {
    let identities = match name {
        "bus_voltage_magnitude"
        | "bus_voltage_angle"
        | "bus_active_injection"
        | "bus_reactive_injection" => network
            .buses()
            .iter()
            .map(|bus| bus.id.0.to_string())
            .collect(),
        "generator_active_power"
        | "generator_reactive_power"
        | "generator_voltage_setpoint"
        | "generator_in_service" => network
            .generators()
            .iter()
            .enumerate()
            .map(|(row, generator)| row_identity(generator.uid.as_deref(), "generators", row))
            .collect(),
        "load_active_power" | "load_reactive_power" => network
            .loads()
            .iter()
            .enumerate()
            .map(|(row, load)| row_identity(load.uid.as_deref(), "loads", row))
            .collect(),
        "branch_in_service" | "branch_tap_ratio" | "branch_phase_shift" => network
            .branches()
            .iter()
            .enumerate()
            .map(|(row, branch)| row_identity(branch.uid.as_deref(), "branches", row))
            .collect(),
        "switch_closed" => network
            .switches()
            .iter()
            .enumerate()
            .map(|(row, switch)| row_identity(switch.uid.as_deref(), "switches", row))
            .collect(),
        other => {
            return Err(invalid(format!(
                "`{other}` is not a balanced operating point quantity"
            )));
        }
    };
    Ok(identities)
}

/// The element identity order for multiconductor operating point quantities.
fn multiconductor_identity_order(
    network: &powerio_dist::MulticonductorNetwork,
    name: &str,
) -> Result<Vec<String>> {
    let identities = match name {
        "terminal_voltage_magnitude" | "terminal_voltage_angle" => network
            .buses()
            .iter()
            .flat_map(|bus| {
                bus.terminals
                    .iter()
                    .map(move |terminal| format!("{}/{terminal}", bus.id))
            })
            .collect(),
        "load_active_power" | "load_reactive_power" => network
            .loads()
            .iter()
            .flat_map(|load| {
                load.terminal_map
                    .iter()
                    .map(move |terminal| format!("{}/{terminal}", load.name))
            })
            .collect(),
        "generator_active_power" | "generator_reactive_power" => network
            .generators()
            .iter()
            .flat_map(|generator| {
                generator
                    .terminal_map
                    .iter()
                    .map(move |terminal| format!("{}/{terminal}", generator.name))
            })
            .collect(),
        "switch_closed" => network
            .switches()
            .iter()
            .map(|value| value.name.clone())
            .collect(),
        "transformer_tap" => network
            .transformers()
            .iter()
            .map(|value| value.name.clone())
            .collect(),
        "capacitor_steps" => network
            .capacitors()
            .iter()
            .map(|value| value.name.clone())
            .collect(),
        other => {
            return Err(invalid(format!(
                "`{other}` is not a multiconductor operating point quantity"
            )));
        }
    };
    Ok(identities)
}

/// Unlike a standalone point, an initial point borrows its stored network
/// from the instance. Its own table order may differ. Only the quantities
/// supplied by the caller need to have the same identity sets.
fn align_initial_point(
    mut assignment: dto::StoredOperatingPointAssignment,
    identity_order: impl Fn(&str) -> Result<Vec<String>>,
) -> Result<dto::StoredOperatingPointAssignment> {
    for (name, quantity) in &mut assignment.quantities {
        let expected = identity_order(name)?;
        let incompatible = || {
            powerio_core::Error::new(
                &codes::EMIT_MODULE_SERIALIZE_FAILED,
                format!(
                    "initial point quantity `{name}` does not match the instance's element identities"
                ),
            )
        };
        if expected.len() != quantity.identities.len() {
            return Err(incompatible());
        }
        if quantity.identities.iter().map(|id| &id.0).eq(&expected) {
            continue;
        }
        // Consume each source identity exactly once. A missing member or
        // repeated destination cannot silently reuse another member's value.
        let mut by_id: std::collections::HashMap<_, _> = quantity
            .identities
            .iter()
            .map(|id| id.0.as_str())
            .zip(quantity.values.iter().copied())
            .collect();
        for (value, id) in quantity.values.iter_mut().zip(&expected) {
            *value = by_id.remove(id.as_str()).ok_or_else(incompatible)?;
        }
        quantity.identities = expected.into_iter().map(dto::StoredIdentity).collect();
    }
    Ok(assignment)
}

fn balanced_initial_point(
    network: &crate::BalancedNetwork,
    point: Option<&powerio_prob::OperatingPoint<crate::BalancedNetwork>>,
) -> Result<Option<dto::StoredOperatingPointAssignment>> {
    point
        .map(|point| {
            align_initial_point(encode_balanced_point_assignment(point)?, |name| {
                balanced_identity_order(network, name)
            })
        })
        .transpose()
}

fn mc_initial_point(
    network: &powerio_dist::MulticonductorNetwork,
    point: Option<&powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>>,
) -> Result<Option<dto::StoredOperatingPointAssignment>> {
    point
        .map(|point| {
            align_initial_point(encode_mc_point_assignment(point)?, |name| {
                multiconductor_identity_order(network, name)
            })
        })
        .transpose()
}

fn encode_dc_pf_instance(instance: &powerio_prob::DcPfInstance) -> Result<dto::DcPfInstance> {
    // Unlike the AC record, the DC record has no explicit specifications.
    // A projection from an AC override is writable only if the reader
    // can reconstruct exactly the same DC boundary conditions.
    let network = with_component_ids(instance.network().clone());
    let derived = powerio_prob::DcPfInstance::from_network_with_hvdc(
        network.clone(),
        instance.hvdc_treatment(),
    )
    .map_err(|error| {
        powerio_core::Error::new(
            &codes::EMIT_MODULE_SERIALIZE_FAILED,
            format!("cannot reconstruct DC bus specifications from the stored network: {error}"),
        )
    })?;
    if let Some(row) = instance
        .specifications()
        .iter()
        .zip(derived.specifications())
        .position(|(given, from_network)| given != from_network)
    {
        return Err(powerio_core::Error::new(
            &codes::EMIT_MODULE_SERIALIZE_FAILED,
            format!(
                "the DC bus specification at bus {} differs from the one the stored network implies; serialize the AC instance to preserve explicit specifications",
                network.buses()[row].id,
            ),
        ));
    }
    Ok(dto::DcPfInstance {
        initial_point: balanced_initial_point(&network, instance.initial_point())?,
        network: Box::new(network),
        approximation: instance
            .branch_susceptance_formula()
            .formula_name()
            .to_string(),
        hvdc_treatment: stated_hvdc_treatment(instance.hvdc_treatment()),
    })
}

fn encode_ac_pf_instance(instance: &powerio_prob::AcPfInstance) -> Result<dto::AcPfInstance> {
    let network = with_component_ids(instance.network().clone());
    Ok(dto::AcPfInstance {
        initial_point: balanced_initial_point(&network, instance.initial_point())?,
        network: Box::new(network),
        specifications: instance.specifications().to_vec(),
        hvdc_treatment: stated_hvdc_treatment(instance.hvdc_treatment()),
    })
}

fn encode_dc_opf_instance(instance: &powerio_prob::DcOpfInstance) -> Result<dto::DcOpfInstance> {
    let network = with_component_ids(instance.network().clone());
    Ok(dto::DcOpfInstance {
        initial_point: balanced_initial_point(&network, instance.initial_point())?,
        network: Box::new(network),
        approximation: instance
            .branch_susceptance_formula()
            .formula_name()
            .to_string(),
        objective: encode_objective(instance.objective())?,
        constraints: instance.constraints().clone(),
    })
}

fn encode_ac_opf_instance(instance: &powerio_prob::AcOpfInstance) -> Result<dto::AcOpfInstance> {
    let network = with_component_ids(instance.network().clone());
    Ok(dto::AcOpfInstance {
        initial_point: balanced_initial_point(&network, instance.initial_point())?,
        network: Box::new(network),
        objective: encode_objective(instance.objective())?,
        constraints: instance.constraints().clone(),
    })
}

fn encode_mc_ac_pf_instance(
    instance: &powerio_prob::McAcPfInstance,
) -> Result<dto::McAcPfInstance> {
    Ok(dto::McAcPfInstance {
        network: Box::new(instance.network().clone()),
        initial_point: mc_initial_point(instance.network(), instance.initial_point())?,
    })
}

fn encode_mc_ac_opf_instance(
    instance: &powerio_prob::McAcOpfInstance,
) -> Result<dto::McAcOpfInstance> {
    Ok(dto::McAcOpfInstance {
        network: Box::new(instance.network().clone()),
        objective: encode_objective(instance.objective())?,
        constraints: instance.constraints().clone(),
        initial_point: mc_initial_point(instance.network(), instance.initial_point())?,
    })
}

fn encode_lindist3flow_opf_instance(
    instance: &powerio_prob::LinDist3FlowOpfInstance,
) -> Result<dto::LinDist3FlowOpfInstance> {
    Ok(dto::LinDist3FlowOpfInstance {
        base: encode_mc_ac_opf_instance(instance.source_instance())?,
        options: dto::LinDist3FlowBuildOptions {
            reference_policy: match instance.options().reference_policy {
                powerio_prob::LinDist3FlowReferencePolicy::Auto => {
                    dto::LinDist3FlowReferencePolicy::Auto
                }
                powerio_prob::LinDist3FlowReferencePolicy::Explicit => {
                    dto::LinDist3FlowReferencePolicy::Explicit
                }
                powerio_prob::LinDist3FlowReferencePolicy::SourcePropagated => {
                    dto::LinDist3FlowReferencePolicy::SourcePropagated
                }
                _ => return Err(invalid("unsupported LinDist3Flow reference_policy")),
            },
            unsupported: match instance.options().unsupported {
                powerio_prob::LinDist3FlowUnsupported::Reject => {
                    dto::LinDist3FlowUnsupported::Reject
                }
                powerio_prob::LinDist3FlowUnsupported::Lower => dto::LinDist3FlowUnsupported::Lower,
                powerio_prob::LinDist3FlowUnsupported::Approximate => {
                    dto::LinDist3FlowUnsupported::Approximate
                }
                powerio_prob::LinDist3FlowUnsupported::Permissive => {
                    dto::LinDist3FlowUnsupported::Permissive
                }
                _ => return Err(invalid("unsupported LinDist3Flow unsupported")),
            },
            require_neutral_provenance: instance.options().require_neutral_provenance,
        },
    })
}

fn encode_lindist3flow_pf_instance(
    instance: &powerio_prob::LinDist3FlowPfInstance,
) -> Result<dto::LinDist3FlowPfInstance> {
    Ok(dto::LinDist3FlowPfInstance {
        formulation: encode_lindist3flow_opf_instance(instance.formulation())?,
    })
}

fn check_profile_len(what: &str, len: usize) -> Result<()> {
    if len > dto::MAX_STORED_PROFILE_POINTS {
        return Err(powerio_core::Error::new(
            &codes::EMIT_MODULE_RECORD_CAP,
            format!(
                "a stored {what} would carry {len} points; PowerIO IR reads at most {}",
                dto::MAX_STORED_PROFILE_POINTS
            ),
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn encode_mc_sequential_simulation(
    sim: &powerio_prob::McSequentialSimulation,
) -> Result<dto::McSequentialSimulation> {
    check_collection_len("load profiles", sim.load_profiles().len())?;
    check_collection_len("growth profiles", sim.growth_profiles().len())?;
    check_collection_len("load bindings", sim.bindings().len())?;
    check_collection_len("observations", sim.observations().len())?;

    let load_profiles = sim
        .load_profiles()
        .iter()
        .map(|profile| {
            check_profile_len("load profile P samples", profile.p_samples().len())?;
            let schedule = match profile.schedule() {
                powerio_dist::DistProfileSchedule::FixedInterval { step } => {
                    dto::McProfileSchedule::FixedInterval {
                        step: dto::McSimulationDuration {
                            seconds: step.seconds(),
                            nanoseconds: step.subsec_nanos(),
                        },
                    }
                }
                powerio_dist::DistProfileSchedule::ExplicitHours { hours } => {
                    check_profile_len("load profile hours", hours.len())?;
                    dto::McProfileSchedule::ExplicitHours {
                        hours: hours.iter().copied().map(StoredF64).collect(),
                    }
                }
                _ => return Err(invalid("unsupported DistProfileSchedule")),
            };
            let q = match profile.q_samples() {
                Some(q_vals) => {
                    check_profile_len("load profile Q samples", q_vals.len())?;
                    Some(q_vals.iter().copied().map(StoredF64).collect())
                }
                None => None,
            };
            let meaning = match profile.meaning() {
                powerio_dist::DistProfileMeaning::Multiplier => dto::McProfileMeaning::Multiplier,
                powerio_dist::DistProfileMeaning::ActualKilowattsKilovars => {
                    dto::McProfileMeaning::ActualKilowattsKilovars
                }
                _ => return Err(invalid("unsupported DistProfileMeaning")),
            };
            let precision = match profile.precision() {
                powerio_dist::DistProfilePrecision::Float64 => dto::McProfilePrecision::Float64,
                powerio_dist::DistProfilePrecision::Float32 => dto::McProfilePrecision::Float32,
                _ => return Err(invalid("unsupported DistProfilePrecision")),
            };
            let sampling = match profile.sampling() {
                powerio_dist::DistSamplingPolicy::OpenDssCapiV014 => {
                    dto::McSamplingPolicy::OpenDssCapiV014
                }
                _ => return Err(invalid("unsupported DistSamplingPolicy")),
            };
            Ok(dto::McLoadProfile {
                name: profile.name().to_owned(),
                schedule,
                p: profile.p_samples().iter().copied().map(StoredF64).collect(),
                q,
                meaning,
                precision,
                sampling,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let growth_profiles = sim
        .growth_profiles()
        .iter()
        .map(|growth| {
            check_collection_len("growth profile years", growth.years().len())?;
            check_profile_len("growth profile multipliers", growth.multipliers().len())?;
            Ok(dto::McGrowthProfile {
                name: growth.name().to_owned(),
                years: growth.years().to_vec(),
                multipliers: growth
                    .multipliers()
                    .iter()
                    .copied()
                    .map(StoredF64)
                    .collect(),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let bindings = sim
        .bindings()
        .iter()
        .map(|binding| {
            let reactive_spec = match binding.reactive_spec {
                powerio_prob::McLoadReactiveSpec::Kilovars { kvar } => {
                    dto::McLoadReactiveSpec::Kilovars {
                        kvar: StoredF64(kvar),
                    }
                }
                powerio_prob::McLoadReactiveSpec::PowerFactor { pf } => {
                    dto::McLoadReactiveSpec::PowerFactor { pf: StoredF64(pf) }
                }
                _ => return Err(invalid("unsupported McLoadReactiveSpec")),
            };
            let status = match binding.status {
                powerio_prob::McLoadStatus::Variable => dto::McLoadStatus::Variable,
                powerio_prob::McLoadStatus::Fixed => dto::McLoadStatus::Fixed,
                powerio_prob::McLoadStatus::Exempt => dto::McLoadStatus::Exempt,
                _ => return Err(invalid("unsupported McLoadStatus")),
            };
            Ok(dto::McLoadSimulationBinding {
                load: binding.load.clone(),
                enabled: binding.enabled,
                base_kw: StoredF64(binding.base_kw),
                base_kvar: StoredF64(binding.base_kvar),
                reactive_spec,
                status,
                daily_profile: binding.daily_profile.clone(),
                yearly_profile: binding.yearly_profile.clone(),
                duty_profile: binding.duty_profile.clone(),
                growth_profile: binding.growth_profile.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let s = sim.settings();
    let mode = match s.mode {
        powerio_prob::McSimulationMode::Daily => dto::McSimulationMode::Daily,
        powerio_prob::McSimulationMode::Yearly => dto::McSimulationMode::Yearly,
        powerio_prob::McSimulationMode::Dutycycle => dto::McSimulationMode::Dutycycle,
        powerio_prob::McSimulationMode::Time => dto::McSimulationMode::Time,
        _ => return Err(invalid("unsupported McSimulationMode")),
    };
    let shape_class = match s.shape_class {
        powerio_prob::McShapeClass::Daily => dto::McShapeClass::Daily,
        powerio_prob::McShapeClass::Yearly => dto::McShapeClass::Yearly,
        powerio_prob::McShapeClass::Duty => dto::McShapeClass::Duty,
        powerio_prob::McShapeClass::None => dto::McShapeClass::None,
        _ => return Err(invalid("unsupported McShapeClass")),
    };
    let load_law_policy = match s.load_law_policy {
        powerio_dist::LoadLawQualificationPolicy::QualifiedDssSubset => {
            dto::McLoadLawPolicy::QualifiedDssSubset
        }
        powerio_dist::LoadLawQualificationPolicy::NativeSolverLaws => {
            dto::McLoadLawPolicy::NativeSolverLaws
        }
        _ => return Err(invalid("unsupported LoadLawQualificationPolicy")),
    };
    let settings = dto::McSimulationSettings {
        mode,
        shape_class,
        initial_time: dto::McSimulationInstant {
            seconds: s.initial_time.seconds(),
            nanoseconds: s.initial_time.subsec_nanos(),
        },
        step: dto::McSimulationDuration {
            seconds: s.step.seconds(),
            nanoseconds: s.step.subsec_nanos(),
        },
        step_count: s.step_count,
        year: s.year,
        load_multiplier: StoredF64(s.load_multiplier),
        default_growth_percent: StoredF64(s.default_growth_percent),
        controls_off: s.controls_off,
        control_mode_override_recorded: s.control_mode_override_recorded,
        load_law_policy,
        compatibility_engine: s.compatibility_engine.clone(),
    };

    let observations = sim
        .observations()
        .iter()
        .map(|obs| match obs {
            powerio_prob::McObservationRequest::AllTerminalVoltages => {
                Ok(dto::McObservationRequest::AllTerminalVoltages)
            }
            powerio_prob::McObservationRequest::TerminalVoltages { terminals } => {
                check_collection_len("observation terminals", terminals.len())?;
                Ok(dto::McObservationRequest::TerminalVoltages {
                    terminals: terminals.clone(),
                })
            }
            powerio_prob::McObservationRequest::SourcePowers { sources } => {
                check_collection_len("observation sources", sources.len())?;
                Ok(dto::McObservationRequest::SourcePowers {
                    sources: sources.clone(),
                })
            }
            powerio_prob::McObservationRequest::LoadPowers { loads } => {
                check_collection_len("observation loads", loads.len())?;
                Ok(dto::McObservationRequest::LoadPowers {
                    loads: loads.clone(),
                })
            }
            powerio_prob::McObservationRequest::LineFlows { lines } => {
                check_collection_len("observation lines", lines.len())?;
                Ok(dto::McObservationRequest::LineFlows {
                    lines: lines.clone(),
                })
            }
            powerio_prob::McObservationRequest::TransformerFlows { transformers } => {
                check_collection_len("observation transformers", transformers.len())?;
                Ok(dto::McObservationRequest::TransformerFlows {
                    transformers: transformers.clone(),
                })
            }
            powerio_prob::McObservationRequest::SummaryEnergyAndLosses => {
                Ok(dto::McObservationRequest::SummaryEnergyAndLosses)
            }
            _ => Err(invalid("unsupported McObservationRequest")),
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(dto::McSequentialSimulation {
        network: Box::new(sim.network().clone()),
        load_profiles,
        growth_profiles,
        bindings,
        settings,
        observations,
    })
}

/// The typed objective, mirroring [`powerio_prob::Objective`] with each
/// term's own weight wrapped for the nonfinite spelling (see
/// [`dto::ObjectiveTerm`] for why this can't just be the runtime type).
fn encode_objective(objective: &powerio_prob::Objective) -> Result<dto::Objective> {
    Ok(dto::Objective {
        terms: objective
            .terms()
            .iter()
            .map(encode_objective_term)
            .collect::<Result<_>>()?,
    })
}

fn encode_objective_term(term: &powerio_prob::ObjectiveTerm) -> Result<dto::ObjectiveTerm> {
    Ok(match term {
        powerio_prob::ObjectiveTerm::NetworkGeneratorCost => {
            dto::ObjectiveTerm::NetworkGeneratorCost
        }
        powerio_prob::ObjectiveTerm::ActivePowerDispatchCost => {
            dto::ObjectiveTerm::ActivePowerDispatchCost
        }
        powerio_prob::ObjectiveTerm::BranchSwitchingCost => dto::ObjectiveTerm::BranchSwitchingCost,
        // The runtime enum is non_exhaustive for additive growth; a new term
        // must gain a stored spelling before it can be written.
        _ => return Err(invalid("unmapped objective term")),
    })
}

fn decode_objective(objective: dto::Objective) -> powerio_prob::Objective {
    let mut decoded = powerio_prob::Objective::default();
    for term in objective.terms {
        decoded = decoded.with_term(decode_objective_term(term));
    }
    decoded
}

fn decode_objective_term(term: dto::ObjectiveTerm) -> powerio_prob::ObjectiveTerm {
    match term {
        dto::ObjectiveTerm::NetworkGeneratorCost => {
            powerio_prob::ObjectiveTerm::NetworkGeneratorCost
        }
        dto::ObjectiveTerm::ActivePowerDispatchCost => {
            powerio_prob::ObjectiveTerm::ActivePowerDispatchCost
        }
        dto::ObjectiveTerm::BranchSwitchingCost => powerio_prob::ObjectiveTerm::BranchSwitchingCost,
    }
}

fn encode_ac_ots_instance(instance: &powerio_prob::AcOtsInstance) -> Result<dto::AcOtsInstance> {
    let options = instance.options();
    check_operating_point_len(options.switching_costs.len())?;
    check_operating_point_len(options.stated_current_limits.len())?;
    Ok(dto::AcOtsInstance {
        base: encode_ac_opf_instance(instance.base())?,
        options: dto::AcOtsOptions {
            switchable: match &options.switchable {
                powerio_prob::BranchSelection::All => dto::BranchSelection::All,
                powerio_prob::BranchSelection::None => dto::BranchSelection::None,
                powerio_prob::BranchSelection::Only(identities) => {
                    check_operating_point_len(identities.len())?;
                    dto::BranchSelection::Only(
                        identities
                            .iter()
                            .cloned()
                            .map(dto::StoredIdentity)
                            .collect(),
                    )
                }
                _ => return Err(invalid("unmapped branch selection")),
            },
            switching_costs: options
                .switching_costs
                .iter()
                .map(|cost| dto::BranchSwitchingCost {
                    id: dto::StoredIdentity(cost.id.clone()),
                    open_cost: StoredF64(cost.open_cost),
                    close_cost: StoredF64(cost.close_cost),
                })
                .collect(),
            islanding: match options.islanding {
                powerio_prob::IslandingPolicy::Forbidden => dto::IslandingPolicy::Forbidden,
                powerio_prob::IslandingPolicy::Allowed => dto::IslandingPolicy::Allowed,
                _ => return Err(invalid("unmapped islanding policy")),
            },
            max_open: options.max_open.map(|budget| budget as u64),
            max_switched: options.max_switched.map(|budget| budget as u64),
            current_limits: match options.current_limits {
                powerio_prob::CurrentLimitPolicy::Skip => dto::CurrentLimitPolicy::Skip,
                powerio_prob::CurrentLimitPolicy::Stated => dto::CurrentLimitPolicy::Stated,
                powerio_prob::CurrentLimitPolicy::DeriveFromRateA => {
                    dto::CurrentLimitPolicy::DeriveFromRateA
                }
                _ => return Err(invalid("unmapped current limit policy")),
            },
            stated_current_limits: options
                .stated_current_limits
                .iter()
                .map(|limit| dto::BranchCurrentLimit {
                    id: dto::StoredIdentity(limit.id.clone()),
                    from_pu: limit.from_pu.map(StoredF64),
                    to_pu: limit.to_pu.map(StoredF64),
                })
                .collect(),
        },
    })
}

fn encode_ac_ots_solution(solution: &powerio_prob::AcOtsSolution) -> Result<dto::AcOtsSolution> {
    check_operating_point_len(solution.branch_closed().len())?;
    Ok(dto::AcOtsSolution {
        instance: encode_ac_ots_instance(solution.instance())?,
        branch_closed: solution.branch_closed().to_vec(),
        ac_solution: encode_ac_opf_solution(solution.ac_solution())?,
    })
}

fn decode_ac_ots_options(options: dto::AcOtsOptions) -> Result<powerio_prob::AcOtsOptions> {
    let budget = |budget: Option<u64>| {
        budget
            .map(usize::try_from)
            .transpose()
            .map_err(|_| invalid("a switching budget exceeds this platform's index range"))
    };
    let mut decoded = powerio_prob::AcOtsOptions::default();
    decoded.switchable = match options.switchable {
        dto::BranchSelection::All => powerio_prob::BranchSelection::All,
        dto::BranchSelection::None => powerio_prob::BranchSelection::None,
        dto::BranchSelection::Only(identities) => powerio_prob::BranchSelection::Only(
            identities.into_iter().map(|identity| identity.0).collect(),
        ),
    };
    decoded.switching_costs = options
        .switching_costs
        .into_iter()
        .map(|cost| {
            powerio_prob::BranchSwitchingCost::new(cost.id.0, cost.open_cost.0, cost.close_cost.0)
        })
        .collect();
    decoded.islanding = match options.islanding {
        dto::IslandingPolicy::Forbidden => powerio_prob::IslandingPolicy::Forbidden,
        dto::IslandingPolicy::Allowed => powerio_prob::IslandingPolicy::Allowed,
    };
    decoded.max_open = budget(options.max_open)?;
    decoded.max_switched = budget(options.max_switched)?;
    decoded.current_limits = match options.current_limits {
        dto::CurrentLimitPolicy::Skip => powerio_prob::CurrentLimitPolicy::Skip,
        dto::CurrentLimitPolicy::Stated => powerio_prob::CurrentLimitPolicy::Stated,
        dto::CurrentLimitPolicy::DeriveFromRateA => {
            powerio_prob::CurrentLimitPolicy::DeriveFromRateA
        }
    };
    decoded.stated_current_limits = options
        .stated_current_limits
        .into_iter()
        .map(|limit| {
            powerio_prob::BranchCurrentLimit::new(
                limit.id.0,
                limit.from_pu.map(|value| value.0),
                limit.to_pu.map(|value| value.0),
            )
        })
        .collect();
    Ok(decoded)
}

fn decode_ac_ots_instance(instance: dto::AcOtsInstance) -> Result<powerio_prob::AcOtsInstance> {
    let base = decode_ac_opf_instance(instance.base)?;
    powerio_prob::AcOtsInstance::new(base, decode_ac_ots_options(instance.options)?)
        .map_err(|error| invalid(error.to_string()))
}

fn decode_ac_ots_solution(solution: dto::AcOtsSolution) -> Result<powerio_prob::AcOtsSolution> {
    let instance = std::sync::Arc::new(decode_ac_ots_instance(solution.instance)?);
    let ac_solution = decode_ac_opf_solution(solution.ac_solution)?;
    powerio_prob::AcOtsSolution::new(instance, solution.branch_closed, ac_solution)
        .map_err(|error| invalid(error.to_string()))
}

fn encode_time_point(point: &TimePoint) -> dto::TimePoint {
    dto::TimePoint {
        label: point.label().to_string(),
        duration: point.duration().map(|duration| dto::Duration {
            secs: duration.as_secs(),
            nanos: duration.subsec_nanos(),
        }),
    }
}

fn stored_row(values: &[f64]) -> Vec<StoredF64> {
    values.iter().copied().map(StoredF64).collect()
}

/// A solution vector the reader bounds as operating point values.
fn stored_values(values: &[f64]) -> Result<Vec<StoredF64>> {
    bounded_values(stored_row(values))
}

fn plain_row(values: &[StoredF64]) -> Vec<f64> {
    values.iter().map(|value| value.0).collect()
}

fn stored_grid(rows: &[Vec<f64>]) -> Vec<Vec<StoredF64>> {
    rows.iter().map(|row| stored_row(row)).collect()
}

fn plain_grid(rows: &[Vec<StoredF64>]) -> Vec<Vec<f64>> {
    rows.iter().map(|row| plain_row(row)).collect()
}

/// One balanced solution column per bus, read through the keyed accessor in
/// bus table order.
fn bus_column(
    network: &crate::BalancedNetwork,
    read: impl Fn(crate::BusId) -> Option<f64>,
) -> Result<Vec<StoredF64>> {
    bounded_values(
        network
            .buses()
            .iter()
            .map(|bus| StoredF64(read(bus.id).unwrap_or(f64::NAN)))
            .collect(),
    )
}

fn branch_identity(network: &crate::BalancedNetwork, row: usize) -> String {
    match network.branches()[row].uid.as_deref() {
        Some(uid) => uid.to_string(),
        None => format!("branches:{row}"),
    }
}

fn generator_identity(network: &crate::BalancedNetwork, row: usize) -> String {
    match network.generators()[row].uid.as_deref() {
        Some(uid) => uid.to_string(),
        None => format!("generators:{row}"),
    }
}

fn branch_column(
    network: &crate::BalancedNetwork,
    read: impl Fn(&str) -> Option<f64>,
) -> Result<Vec<StoredF64>> {
    bounded_values(
        (0..network.branches().len())
            .map(|row| StoredF64(read(&branch_identity(network, row)).unwrap_or(f64::NAN)))
            .collect(),
    )
}

fn generator_column(
    network: &crate::BalancedNetwork,
    read: impl Fn(&str) -> Option<f64>,
) -> Result<Vec<StoredF64>> {
    bounded_values(
        (0..network.generators().len())
            .map(|row| StoredF64(read(&generator_identity(network, row)).unwrap_or(f64::NAN)))
            .collect(),
    )
}

/// An optional solution column, already in the network's table order.
fn optional_column(values: Option<&[f64]>) -> Result<Option<Vec<StoredF64>>> {
    values.map(stored_values).transpose()
}

fn encode_dispatch(
    dispatch: Option<&powerio_prob::GeneratorDispatch>,
) -> Result<Option<dto::GeneratorDispatch>> {
    dispatch
        .map(|dispatch| {
            Ok(dto::GeneratorDispatch {
                p_mw: stored_values(&dispatch.p_mw)?,
                q_mvar: stored_values(&dispatch.q_mvar)?,
            })
        })
        .transpose()
}

fn encode_three_winding_transformer_terminal_powers(
    values: &[powerio_prob::ThreeWindingTransformerTerminalPower],
) -> Result<Vec<dto::ThreeWindingTransformerTerminalPower>> {
    check_collection_len("three-winding transformer terminal powers", values.len())?;
    Ok(values
        .iter()
        .map(|value| dto::ThreeWindingTransformerTerminalPower {
            p_mw: value.p_mw.map(StoredF64),
            q_mvar: value.q_mvar.map(StoredF64),
        })
        .collect())
}

fn decode_three_winding_transformer_terminal_powers(
    values: &[dto::ThreeWindingTransformerTerminalPower],
) -> Vec<powerio_prob::ThreeWindingTransformerTerminalPower> {
    values
        .iter()
        .map(|value| {
            powerio_prob::ThreeWindingTransformerTerminalPower::new(
                value.p_mw.map(|item| item.0),
                value.q_mvar.map(|item| item.0),
            )
        })
        .collect()
}

fn encode_three_winding_transformer_terminal_active_powers(
    values: &[powerio_prob::ThreeWindingTransformerTerminalActivePower],
) -> Result<Vec<dto::ThreeWindingTransformerTerminalActivePower>> {
    check_collection_len(
        "three-winding transformer terminal active powers",
        values.len(),
    )?;
    Ok(values
        .iter()
        .map(|value| dto::ThreeWindingTransformerTerminalActivePower {
            p_mw: value.p_mw.map(StoredF64),
        })
        .collect())
}

fn decode_three_winding_transformer_terminal_active_powers(
    values: &[dto::ThreeWindingTransformerTerminalActivePower],
) -> Vec<powerio_prob::ThreeWindingTransformerTerminalActivePower> {
    values
        .iter()
        .map(|value| {
            powerio_prob::ThreeWindingTransformerTerminalActivePower::new(
                value.p_mw.map(|item| item.0),
            )
        })
        .collect()
}

fn encode_dc_pf_solution(solution: &powerio_prob::DcPfSolution) -> Result<dto::DcPfSolution> {
    let network = solution.network();
    Ok(dto::DcPfSolution {
        instance: encode_dc_pf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        bus_voltage_angle: bus_column(network, |bus| solution.bus_voltage_angle(bus))?,
        bus_active_injection: bus_column(network, |bus| solution.bus_active_injection(bus))?,
        branch_from_active_flow: branch_column(network, |id| solution.branch_from_active_flow(id))?,
        branch_to_active_flow: branch_column(network, |id| solution.branch_to_active_flow(id))?,
        three_winding_transformer_terminal_active_powers:
            encode_three_winding_transformer_terminal_active_powers(
                solution.three_winding_transformer_terminal_active_powers(),
            )?,
        generator_dispatch: encode_dispatch(solution.generator_dispatch())?,
    })
}

fn encode_ac_pf_solution(solution: &powerio_prob::AcPfSolution) -> Result<dto::AcPfSolution> {
    let network = solution.network();
    Ok(dto::AcPfSolution {
        instance: encode_ac_pf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        bus_voltage_magnitude: bus_column(network, |bus| solution.bus_voltage_magnitude(bus))?,
        bus_voltage_angle: bus_column(network, |bus| solution.bus_voltage_angle(bus))?,
        bus_active_injection: bus_column(network, |bus| solution.bus_active_injection(bus))?,
        bus_reactive_injection: bus_column(network, |bus| solution.bus_reactive_injection(bus))?,
        branch_from_active_flow: branch_column(network, |id| solution.branch_from_active_flow(id))?,
        branch_from_reactive_flow: branch_column(network, |id| {
            solution.branch_from_reactive_flow(id)
        })?,
        branch_to_active_flow: branch_column(network, |id| solution.branch_to_active_flow(id))?,
        branch_to_reactive_flow: branch_column(network, |id| solution.branch_to_reactive_flow(id))?,
        three_winding_transformer_terminal_powers:
            encode_three_winding_transformer_terminal_powers(
                solution.three_winding_transformer_terminal_powers(),
            )?,
        generator_dispatch: encode_dispatch(solution.generator_dispatch())?,
    })
}

fn encode_dc_opf_solution(solution: &powerio_prob::DcOpfSolution) -> Result<dto::DcOpfSolution> {
    let network = solution.network();
    Ok(dto::DcOpfSolution {
        instance: encode_dc_opf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        bus_voltage_angle: bus_column(network, |bus| solution.bus_voltage_angle(bus))?,
        bus_active_injection: bus_column(network, |bus| solution.bus_active_injection(bus))?,
        branch_from_active_flow: branch_column(network, |id| solution.branch_from_active_flow(id))?,
        branch_to_active_flow: branch_column(network, |id| solution.branch_to_active_flow(id))?,
        generator_active_power: generator_column(network, |id| {
            solution.generator_active_power(id)
        })?,
        three_winding_transformer_terminal_active_powers:
            encode_three_winding_transformer_terminal_active_powers(
                solution.three_winding_transformer_terminal_active_powers(),
            )?,
        objective: StoredF64(solution.objective()),
        bus_active_power_marginal: optional_column(solution.bus_active_power_marginals())?,
        branch_from_limit_multiplier: optional_column(solution.branch_from_limit_multipliers())?,
        branch_to_limit_multiplier: optional_column(solution.branch_to_limit_multipliers())?,
    })
}

fn encode_ac_opf_solution(solution: &powerio_prob::AcOpfSolution) -> Result<dto::AcOpfSolution> {
    let network = solution.network();
    Ok(dto::AcOpfSolution {
        instance: encode_ac_opf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        bus_voltage_magnitude: bus_column(network, |bus| solution.bus_voltage_magnitude(bus))?,
        bus_voltage_angle: bus_column(network, |bus| solution.bus_voltage_angle(bus))?,
        bus_active_injection: bus_column(network, |bus| solution.bus_active_injection(bus))?,
        bus_reactive_injection: bus_column(network, |bus| solution.bus_reactive_injection(bus))?,
        branch_from_active_flow: branch_column(network, |id| solution.branch_from_active_flow(id))?,
        branch_from_reactive_flow: branch_column(network, |id| {
            solution.branch_from_reactive_flow(id)
        })?,
        branch_to_active_flow: branch_column(network, |id| solution.branch_to_active_flow(id))?,
        branch_to_reactive_flow: branch_column(network, |id| solution.branch_to_reactive_flow(id))?,
        generator_active_power: generator_column(network, |id| {
            solution.generator_active_power(id)
        })?,
        generator_reactive_power: generator_column(network, |id| {
            solution.generator_reactive_power(id)
        })?,
        three_winding_transformer_terminal_powers:
            encode_three_winding_transformer_terminal_powers(
                solution.three_winding_transformer_terminal_powers(),
            )?,
        objective: StoredF64(solution.objective()),
        bus_active_power_marginal: optional_column(solution.bus_active_power_marginals())?,
        bus_reactive_power_marginal: optional_column(solution.bus_reactive_power_marginals())?,
        branch_from_limit_multiplier: optional_column(solution.branch_from_limit_multipliers())?,
        branch_to_limit_multiplier: optional_column(solution.branch_to_limit_multipliers())?,
    })
}

fn encode_socwr_opf_solution(
    solution: &powerio_prob::solution::SocwrOpfSolution,
) -> Result<dto::SocwrOpfSolution> {
    let values = solution.values();
    let duals = solution.duals();
    Ok(dto::SocwrOpfSolution {
        instance: encode_ac_opf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        values: dto::SocwrOpfValues {
            bus_voltage_magnitude_squared: stored_values(&values.bus_voltage_magnitude_squared)?,
            branch_voltage_product_real: stored_values(&values.branch_voltage_product_real)?,
            branch_voltage_product_imaginary: stored_values(
                &values.branch_voltage_product_imaginary,
            )?,
            generator_active_power: stored_values(&values.generator_active_power)?,
            generator_reactive_power: stored_values(&values.generator_reactive_power)?,
            branch_from_active_flow: stored_values(&values.branch_from_active_flow)?,
            branch_from_reactive_flow: stored_values(&values.branch_from_reactive_flow)?,
            branch_to_active_flow: stored_values(&values.branch_to_active_flow)?,
            branch_to_reactive_flow: stored_values(&values.branch_to_reactive_flow)?,
            three_winding_transformer_terminal_powers:
                encode_three_winding_transformer_terminal_powers(
                    &values.three_winding_transformer_terminal_powers,
                )?,
        },
        duals: dto::SocwrOpfDuals {
            bus_active_power_marginal: duals
                .bus_active_power_marginal
                .as_deref()
                .map(stored_values)
                .transpose()?,
            bus_reactive_power_marginal: duals
                .bus_reactive_power_marginal
                .as_deref()
                .map(stored_values)
                .transpose()?,
            branch_from_thermal_limit_multiplier: duals
                .branch_from_thermal_limit_multiplier
                .as_deref()
                .map(stored_values)
                .transpose()?,
            branch_to_thermal_limit_multiplier: duals
                .branch_to_thermal_limit_multiplier
                .as_deref()
                .map(stored_values)
                .transpose()?,
        },
        objective_lower_bound: StoredF64(solution.objective_lower_bound()),
    })
}

/// Every terminal of every bus, in bus table order with each bus's stated
/// terminal order — the multiconductor solution column layout.
fn terminal_column(
    network: &powerio_dist::MulticonductorNetwork,
    read: impl Fn(&str, &str) -> Option<f64>,
) -> Result<Vec<StoredF64>> {
    let mut column = Vec::new();
    for bus in network.buses() {
        for terminal in &bus.terminals {
            column.push(StoredF64(read(&bus.id, terminal).unwrap_or(f64::NAN)));
        }
    }
    bounded_values(column)
}

/// The optional terminal columns are present when any terminal answers.
fn optional_terminal_column(
    network: &powerio_dist::MulticonductorNetwork,
    read: impl Fn(&str, &str) -> Option<f64>,
) -> Result<Option<Vec<StoredF64>>> {
    let mut any = false;
    let mut column = Vec::new();
    for bus in network.buses() {
        for terminal in &bus.terminals {
            match read(&bus.id, terminal) {
                Some(value) => {
                    any = true;
                    column.push(StoredF64(value));
                }
                None => column.push(StoredF64(f64::NAN)),
            }
        }
    }
    any.then(|| bounded_values(column)).transpose()
}

fn encode_mc_ac_pf_solution(
    solution: &powerio_prob::McAcPfSolution,
) -> Result<dto::McAcPfSolution> {
    let network = solution.network();
    Ok(dto::McAcPfSolution {
        instance: encode_mc_ac_pf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        terminal_voltage_magnitude: terminal_column(network, |bus, terminal| {
            solution.terminal_voltage_magnitude(bus, terminal)
        })?,
        terminal_voltage_angle: terminal_column(network, |bus, terminal| {
            solution.terminal_voltage_angle(bus, terminal)
        })?,
        terminal_current_magnitude: optional_terminal_column(network, |bus, terminal| {
            solution.terminal_current_magnitude(bus, terminal)
        })?,
        terminal_active_power: optional_terminal_column(network, |bus, terminal| {
            solution.terminal_active_power(bus, terminal)
        })?,
        source_active_injection: stored_values(solution.source_active_injections())?,
    })
}

fn encode_mc_ac_opf_solution(
    solution: &powerio_prob::McAcOpfSolution,
) -> Result<dto::McAcOpfSolution> {
    let network = solution.network();
    Ok(dto::McAcOpfSolution {
        instance: encode_mc_ac_opf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        terminal_voltage_magnitude: terminal_column(network, |bus, terminal| {
            solution.terminal_voltage_magnitude(bus, terminal)
        })?,
        terminal_voltage_angle: terminal_column(network, |bus, terminal| {
            solution.terminal_voltage_angle(bus, terminal)
        })?,
        terminal_current_magnitude: optional_terminal_column(network, |bus, terminal| {
            solution.terminal_current_magnitude(bus, terminal)
        })?,
        terminal_active_power: optional_terminal_column(network, |bus, terminal| {
            solution.terminal_active_power(bus, terminal)
        })?,
        source_active_injection: stored_values(solution.source_active_injections())?,
        generator_active_power: stored_values(solution.generator_active_powers())?,
        generator_coil_active_power: solution
            .generator_coil_active_powers()
            .map(stored_values)
            .transpose()?,
        objective: StoredF64(solution.objective()),
    })
}

fn encode_lindist3flow_opf_solution(
    solution: &powerio_prob::LinDist3FlowOpfSolution,
) -> Result<dto::LinDist3FlowOpfSolution> {
    Ok(dto::LinDist3FlowOpfSolution {
        instance: encode_lindist3flow_opf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        values: encode_lindist3flow_values(solution.values())?,
        objective: StoredF64(solution.objective()),
    })
}

fn encode_lindist3flow_values(
    values: &powerio_prob::LinDist3FlowOpfValues,
) -> Result<dto::LinDist3FlowOpfValues> {
    Ok(dto::LinDist3FlowOpfValues {
        terminal_voltage_magnitude_squared: stored_values(
            &values.terminal_voltage_magnitude_squared,
        )?,
        line_active_power: stored_values(&values.line_active_power)?,
        line_reactive_power: stored_values(&values.line_reactive_power)?,
        generator_active_power: stored_values(&values.generator_active_power)?,
        generator_reactive_power: stored_values(&values.generator_reactive_power)?,
        source_active_power: stored_values(&values.source_active_power)?,
        source_reactive_power: stored_values(&values.source_reactive_power)?,
    })
}

fn encode_lindist3flow_pf_solution(
    solution: &powerio_prob::LinDist3FlowPfSolution,
) -> Result<dto::LinDist3FlowPfSolution> {
    Ok(dto::LinDist3FlowPfSolution {
        instance: encode_lindist3flow_pf_instance(solution.instance())?,
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        values: encode_lindist3flow_values(solution.values())?,
        limit_checks: solution
            .limit_checks()
            .iter()
            .map(|check| dto::LinDist3FlowLimitCheck {
                line: check.line.clone(),
                conductor: check.conductor,
                kind: check.kind,
                value: StoredF64(check.value),
                limit: StoredF64(check.limit),
                loading_ratio: StoredF64(check.loading_ratio),
                overloaded: check.overloaded,
                constraint_enforced: check.constraint_enforced,
            })
            .collect(),
    })
}

fn encode_ac_scuc_solution(solution: &powerio_prob::AcScucSolution) -> dto::AcScucSolution {
    let network_outputs = solution.network_outputs();
    let device_outputs = solution.device_outputs();
    dto::AcScucSolution {
        instance: dto::AcScucInstance {
            network: Box::new(with_component_ids(solution.instance().network().clone())),
            inputs: Box::new(solution.instance().inputs().clone()),
        },
        termination: solution.termination().clone(),
        residuals: *solution.residuals(),
        producer: solution.producer().map(str::to_string),
        network_outputs: dto::ScucNetworkOutputs {
            bus_vm: stored_grid(&network_outputs.bus_vm),
            bus_va: stored_grid(&network_outputs.bus_va),
            shunt_step: network_outputs.shunt_step.clone(),
            ac_line_on_status: network_outputs.ac_line_on_status.clone(),
            transformer_tm: stored_grid(&network_outputs.transformer_tm),
            transformer_ta: stored_grid(&network_outputs.transformer_ta),
            transformer_on_status: network_outputs.transformer_on_status.clone(),
            dc_line_pdc_fr: stored_grid(&network_outputs.dc_line_pdc_fr),
            dc_line_qdc_fr: stored_grid(&network_outputs.dc_line_qdc_fr),
            dc_line_qdc_to: stored_grid(&network_outputs.dc_line_qdc_to),
        },
        device_outputs: dto::ScucDeviceOutputs {
            on_status: device_outputs.on_status.clone(),
            startup_status: device_outputs.startup_status.clone(),
            shutdown_status: device_outputs.shutdown_status.clone(),
            p_on: stored_grid(&device_outputs.p_on),
            q: stored_grid(&device_outputs.q),
            p_reg_res_up: stored_grid(&device_outputs.p_reg_res_up),
            p_reg_res_down: stored_grid(&device_outputs.p_reg_res_down),
            p_syn_res: stored_grid(&device_outputs.p_syn_res),
            p_nsyn_res: stored_grid(&device_outputs.p_nsyn_res),
            p_ramp_res_up_online: stored_grid(&device_outputs.p_ramp_res_up_online),
            p_ramp_res_up_offline: stored_grid(&device_outputs.p_ramp_res_up_offline),
            p_ramp_res_down_online: stored_grid(&device_outputs.p_ramp_res_down_online),
            p_ramp_res_down_offline: stored_grid(&device_outputs.p_ramp_res_down_offline),
            q_res_up: stored_grid(&device_outputs.q_res_up),
            q_res_down: stored_grid(&device_outputs.q_res_down),
        },
        objective: solution.objective().map(StoredF64),
    }
}

// ---- value decoding ---------------------------------------------------------

/// Validate every network embedded in a decoded value.
fn validate_decoded_networks(value: &PioValue) -> Result<()> {
    let balanced = |network: &powerio_tx::BalancedNetwork| -> Result<()> {
        network
            .validate()
            .map_err(|error| invalid(format!("decoded network fails validation: {error}")))
    };
    let multiconductor = |_network: &powerio_dist::MulticonductorNetwork| -> Result<()> { Ok(()) };
    match value {
        PioValue::BalancedNetwork(network) => balanced(network),
        PioValue::MulticonductorNetwork(network) => multiconductor(network),
        // A layer and the three contingency analysis files carry no network to
        // validate; their own rules run in the stored document validator.
        PioValue::GeoLayer(_)
        | PioValue::WaterNetwork(_)
        | PioValue::ContingencySet(_)
        | PioValue::SubsystemSet(_)
        | PioValue::MonitoredSet(_) => Ok(()),
        PioValue::BalancedOperatingPoint(point) => balanced(point.network()),
        PioValue::MulticonductorOperatingPoint(point) => multiconductor(point.network()),
        PioValue::TimeSeries(series) => series
            .iter()
            .try_for_each(|(_, value)| validate_decoded_networks(value)),
        PioValue::ScenarioSet(set) => set
            .iter()
            .try_for_each(|scenario| validate_decoded_networks(scenario.value())),
        PioValue::DcPfInstance(instance) => balanced(instance.network()),
        PioValue::AcPfInstance(instance) => balanced(instance.network()),
        PioValue::DcOpfInstance(instance) => balanced(instance.network()),
        PioValue::AcOpfInstance(instance) => balanced(instance.network()),
        PioValue::AcOtsInstance(instance) => balanced(instance.network()),
        PioValue::AcScucInstance(instance) => balanced(instance.network()),
        PioValue::McAcPfInstance(instance) => multiconductor(instance.network()),
        PioValue::McAcOpfInstance(instance) => multiconductor(instance.network()),
        PioValue::McSequentialSimulation(sim) => multiconductor(sim.network()),
        PioValue::LinDist3FlowPfInstance(instance) => multiconductor(instance.network()),
        PioValue::LinDist3FlowOpfInstance(instance) => multiconductor(instance.network()),
        PioValue::DcPfSolution(solution) => balanced(solution.network()),
        PioValue::AcPfSolution(solution) => balanced(solution.network()),
        PioValue::DcOpfSolution(solution) => balanced(solution.network()),
        PioValue::AcOpfSolution(solution) => balanced(solution.network()),
        PioValue::AcOtsSolution(solution) => {
            balanced(solution.network())?;
            balanced(solution.ac_solution().network())
        }
        PioValue::SocwrOpfSolution(solution) => balanced(solution.network()),
        PioValue::McAcPfSolution(solution) => multiconductor(solution.network()),
        PioValue::McAcOpfSolution(solution) => multiconductor(solution.network()),
        PioValue::LinDist3FlowPfSolution(solution) => multiconductor(solution.network()),
        PioValue::LinDist3FlowOpfSolution(solution) => multiconductor(solution.network()),
        PioValue::AcScucSolution(solution) => balanced(solution.instance().network()),
    }
}

fn decode_stored(stored: StoredModule<'_>) -> Result<PioModule<PioValue>> {
    let value = decode_value(stored.value)?;
    validate_decoded_networks(&value)?;
    let mut module = PioModule::new(value).with_producer(
        Producer::new(stored.producer.name, stored.producer.version)
            .map_err(|error| invalid(error.to_string()))?,
    );
    for source in stored.sources {
        module
            .add_source_descriptor(decode_source(source)?)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for entry in stored.source_map {
        module
            .add_source_map_entry(decode_map_entry(entry)?)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for diagnostic in stored.diagnostics {
        module
            .add_diagnostic(decode_diagnostic(diagnostic)?)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for entry in stored.history {
        module
            .add_history_entry(decode_history(entry)?)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for (key, value) in stored.extensions.into_owned() {
        module
            .insert_extension(key, value)
            .map_err(|error| invalid(error.to_string()))?;
    }
    Ok(module)
}

fn decode_time_points(points: &[dto::TimePoint]) -> Result<Vec<TimePoint>> {
    points
        .iter()
        .map(|point| {
            TimePoint::new(
                point.label.clone(),
                point
                    .duration
                    .map(|duration| std::time::Duration::new(duration.secs, duration.nanos)),
            )
            .map_err(|error| invalid(error.to_string()))
        })
        .collect()
}

fn decode_balanced_point(
    stored: dto::StoredOperatingPoint<crate::BalancedNetwork>,
) -> Result<powerio_prob::OperatingPoint<crate::BalancedNetwork>> {
    let network = with_component_ids(*stored.network);
    decode_balanced_point_assignment(
        &network,
        dto::StoredOperatingPointAssignment {
            quantities: stored.quantities,
        },
    )
}

fn decode_mc_point(
    stored: dto::StoredOperatingPoint<powerio_dist::MulticonductorNetwork>,
) -> Result<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>> {
    let network = *stored.network;
    decode_mc_point_assignment(
        &network,
        dto::StoredOperatingPointAssignment {
            quantities: stored.quantities,
        },
    )
}

fn decode_balanced_network_series(
    stored: dto::StoredTimeSeries<crate::BalancedNetwork>,
) -> Result<TimeSeries<crate::BalancedNetwork>> {
    TimeSeries::new(decode_time_points(&stored.time_points)?, stored.values)
        .map_err(|error| invalid(error.to_string()))
}

fn decode_multiconductor_network_series(
    stored: dto::StoredTimeSeries<powerio_dist::MulticonductorNetwork>,
) -> Result<TimeSeries<powerio_dist::MulticonductorNetwork>> {
    TimeSeries::new(decode_time_points(&stored.time_points)?, stored.values)
        .map_err(|error| invalid(error.to_string()))
}

fn decode_balanced_point_series(
    stored: dto::StoredOperatingPointTimeSeries<crate::BalancedNetwork>,
) -> Result<TimeSeries<powerio_prob::OperatingPoint<crate::BalancedNetwork>>> {
    let time_points = decode_time_points(&stored.time_points)?;
    let Some(network) = stored.network else {
        return TimeSeries::new(time_points, Vec::new())
            .map_err(|error| invalid(error.to_string()));
    };
    let network = with_component_ids(*network);
    let values = stored
        .values
        .into_iter()
        .map(|point| decode_balanced_point_assignment(&network, point))
        .collect::<Result<Vec<_>>>()?;
    TimeSeries::new(time_points, values).map_err(|error| invalid(error.to_string()))
}

fn decode_multiconductor_point_series(
    stored: dto::StoredOperatingPointTimeSeries<powerio_dist::MulticonductorNetwork>,
) -> Result<TimeSeries<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>>> {
    let time_points = decode_time_points(&stored.time_points)?;
    let Some(network) = stored.network else {
        return TimeSeries::new(time_points, Vec::new())
            .map_err(|error| invalid(error.to_string()));
    };
    let network = *network;
    let values = stored
        .values
        .into_iter()
        .map(|point| decode_mc_point_assignment(&network, point))
        .collect::<Result<Vec<_>>>()?;
    TimeSeries::new(time_points, values).map_err(|error| invalid(error.to_string()))
}

fn decode_scenario_entries<T, U>(
    stored: dto::StoredScenarioSet<T>,
    mut decode: impl FnMut(T) -> Result<U>,
) -> Result<powerio_core::ScenarioSet<U>> {
    let scenarios = stored
        .scenarios
        .into_iter()
        .map(|scenario| {
            let id = powerio_core::ScenarioId::new(scenario.id)
                .map_err(|error| invalid(error.to_string()))?;
            Ok(powerio_core::Scenario::new(
                id,
                scenario.probability.map(|value| value.0),
                decode(scenario.value)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    powerio_core::ScenarioSet::new(scenarios).map_err(|error| invalid(error.to_string()))
}

fn decode_balanced_point_scenarios(
    stored: dto::StoredOperatingPointScenarioSet<crate::BalancedNetwork>,
) -> Result<powerio_core::ScenarioSet<powerio_prob::OperatingPoint<crate::BalancedNetwork>>> {
    let Some(network) = stored.network else {
        return powerio_core::ScenarioSet::new(Vec::new())
            .map_err(|error| invalid(error.to_string()));
    };
    let network = with_component_ids(*network);
    let scenarios = stored
        .scenarios
        .into_iter()
        .map(|scenario| {
            let id = powerio_core::ScenarioId::new(scenario.id)
                .map_err(|error| invalid(error.to_string()))?;
            let point = decode_balanced_point_assignment(
                &network,
                dto::StoredOperatingPointAssignment {
                    quantities: scenario.quantities,
                },
            )?;
            Ok(powerio_core::Scenario::new(
                id,
                scenario.probability.map(|value| value.0),
                point,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    powerio_core::ScenarioSet::new(scenarios).map_err(|error| invalid(error.to_string()))
}

fn decode_multiconductor_point_scenarios(
    stored: dto::StoredOperatingPointScenarioSet<powerio_dist::MulticonductorNetwork>,
) -> Result<
    powerio_core::ScenarioSet<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>>,
> {
    let Some(network) = stored.network else {
        return powerio_core::ScenarioSet::new(Vec::new())
            .map_err(|error| invalid(error.to_string()));
    };
    let network = *network;
    let scenarios = stored
        .scenarios
        .into_iter()
        .map(|scenario| {
            let id = powerio_core::ScenarioId::new(scenario.id)
                .map_err(|error| invalid(error.to_string()))?;
            let point = decode_mc_point_assignment(
                &network,
                dto::StoredOperatingPointAssignment {
                    quantities: scenario.quantities,
                },
            )?;
            Ok(powerio_core::Scenario::new(
                id,
                scenario.probability.map(|value| value.0),
                point,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    powerio_core::ScenarioSet::new(scenarios).map_err(|error| invalid(error.to_string()))
}

fn decode_socwr_opf_solution(
    stored: dto::SocwrOpfSolution,
) -> Result<powerio_prob::solution::SocwrOpfSolution> {
    let instance = std::sync::Arc::new(decode_ac_opf_instance(stored.instance)?);
    let mut values = powerio_prob::solution::SocwrOpfValues::default();
    values.bus_voltage_magnitude_squared = plain_row(&stored.values.bus_voltage_magnitude_squared);
    values.branch_voltage_product_real = plain_row(&stored.values.branch_voltage_product_real);
    values.branch_voltage_product_imaginary =
        plain_row(&stored.values.branch_voltage_product_imaginary);
    values.generator_active_power = plain_row(&stored.values.generator_active_power);
    values.generator_reactive_power = plain_row(&stored.values.generator_reactive_power);
    values.branch_from_active_flow = plain_row(&stored.values.branch_from_active_flow);
    values.branch_from_reactive_flow = plain_row(&stored.values.branch_from_reactive_flow);
    values.branch_to_active_flow = plain_row(&stored.values.branch_to_active_flow);
    values.branch_to_reactive_flow = plain_row(&stored.values.branch_to_reactive_flow);
    values.three_winding_transformer_terminal_powers =
        decode_three_winding_transformer_terminal_powers(
            &stored.values.three_winding_transformer_terminal_powers,
        );
    let mut solution = powerio_prob::solution::SocwrOpfSolution::new(
        instance,
        stored.termination,
        values,
        stored.objective_lower_bound.0,
    )
    .map_err(|error| invalid(error.to_string()))?
    .with_residuals(stored.residuals);
    if let Some(producer) = stored.producer {
        solution = solution.with_producer(producer);
    }
    let mut duals = powerio_prob::solution::SocwrOpfDuals::default();
    duals.bus_active_power_marginal = stored
        .duals
        .bus_active_power_marginal
        .as_deref()
        .map(plain_row);
    duals.bus_reactive_power_marginal = stored
        .duals
        .bus_reactive_power_marginal
        .as_deref()
        .map(plain_row);
    duals.branch_from_thermal_limit_multiplier = stored
        .duals
        .branch_from_thermal_limit_multiplier
        .as_deref()
        .map(plain_row);
    duals.branch_to_thermal_limit_multiplier = stored
        .duals
        .branch_to_thermal_limit_multiplier
        .as_deref()
        .map(plain_row);
    solution
        .with_duals(duals)
        .map_err(|error| invalid(error.to_string()))
}

#[allow(clippy::too_many_lines)]
fn decode_value(value: dto::StoredValue) -> Result<PioValue> {
    Ok(match value {
        dto::StoredValue::BalancedNetwork(network) => PioValue::from(*network),
        dto::StoredValue::MulticonductorNetwork(network) => {
            PioValue::MulticonductorNetwork(*network)
        }
        dto::StoredValue::GeoLayer(layer) => PioValue::GeoLayer(*layer),
        dto::StoredValue::ContingencySet(set) => PioValue::ContingencySet(*set),
        dto::StoredValue::SubsystemSet(set) => PioValue::SubsystemSet(*set),
        dto::StoredValue::MonitoredSet(set) => PioValue::MonitoredSet(*set),
        dto::StoredValue::BalancedOperatingPoint(point) => {
            PioValue::BalancedOperatingPoint(decode_balanced_point(point)?)
        }
        dto::StoredValue::MulticonductorOperatingPoint(point) => {
            PioValue::MulticonductorOperatingPoint(decode_mc_point(point)?)
        }
        dto::StoredValue::BalancedNetworkTimeSeries(series) => {
            PioValue::from(decode_balanced_network_series(series)?)
        }
        dto::StoredValue::MulticonductorNetworkTimeSeries(series) => {
            PioValue::from(decode_multiconductor_network_series(series)?)
        }
        dto::StoredValue::BalancedOperatingPointTimeSeries(series) => {
            PioValue::from(decode_balanced_point_series(series)?)
        }
        dto::StoredValue::MulticonductorOperatingPointTimeSeries(series) => {
            PioValue::from(decode_multiconductor_point_series(series)?)
        }
        dto::StoredValue::BalancedNetworkScenarioSet(set) => {
            PioValue::from(decode_scenario_entries(set, Ok)?)
        }
        dto::StoredValue::MulticonductorNetworkScenarioSet(set) => {
            PioValue::from(decode_scenario_entries(set, Ok)?)
        }
        dto::StoredValue::BalancedOperatingPointScenarioSet(set) => {
            PioValue::from(decode_balanced_point_scenarios(set)?)
        }
        dto::StoredValue::MulticonductorOperatingPointScenarioSet(set) => {
            PioValue::from(decode_multiconductor_point_scenarios(set)?)
        }
        dto::StoredValue::BalancedNetworkTimeSeriesScenarioSet(set) => PioValue::from(
            decode_scenario_entries(set, decode_balanced_network_series)?,
        ),
        dto::StoredValue::MulticonductorNetworkTimeSeriesScenarioSet(set) => PioValue::from(
            decode_scenario_entries(set, decode_multiconductor_network_series)?,
        ),
        dto::StoredValue::BalancedOperatingPointTimeSeriesScenarioSet(set) => {
            PioValue::from(decode_scenario_entries(set, decode_balanced_point_series)?)
        }
        dto::StoredValue::MulticonductorOperatingPointTimeSeriesScenarioSet(set) => PioValue::from(
            decode_scenario_entries(set, decode_multiconductor_point_series)?,
        ),
        dto::StoredValue::DcPfInstance(instance) => {
            PioValue::DcPfInstance(decode_dc_pf_instance(instance)?)
        }
        dto::StoredValue::AcPfInstance(instance) => {
            PioValue::AcPfInstance(decode_ac_pf_instance(instance)?)
        }
        dto::StoredValue::DcOpfInstance(instance) => {
            PioValue::DcOpfInstance(decode_dc_opf_instance(instance)?)
        }
        dto::StoredValue::AcOpfInstance(instance) => {
            PioValue::AcOpfInstance(decode_ac_opf_instance(instance)?)
        }
        dto::StoredValue::AcOtsInstance(instance) => {
            PioValue::AcOtsInstance(decode_ac_ots_instance(*instance)?)
        }
        dto::StoredValue::McAcPfInstance(instance) => {
            PioValue::McAcPfInstance(decode_mc_ac_pf_instance(instance)?)
        }
        dto::StoredValue::McAcOpfInstance(instance) => {
            PioValue::McAcOpfInstance(decode_mc_ac_opf_instance(instance)?)
        }
        dto::StoredValue::McSequentialSimulation(sim) => {
            PioValue::McSequentialSimulation(decode_mc_sequential_simulation(*sim)?)
        }
        dto::StoredValue::LinDist3FlowPfInstance(instance) => {
            PioValue::LinDist3FlowPfInstance(decode_lindist3flow_pf_instance(instance)?)
        }
        dto::StoredValue::LinDist3FlowOpfInstance(instance) => {
            PioValue::LinDist3FlowOpfInstance(decode_lindist3flow_opf_instance(instance)?)
        }
        dto::StoredValue::AcScucInstance(instance) => {
            PioValue::AcScucInstance(decode_ac_scuc_instance(instance)?)
        }
        dto::StoredValue::DcPfSolution(solution) => {
            PioValue::DcPfSolution(decode_dc_pf_solution(*solution)?)
        }
        dto::StoredValue::AcPfSolution(solution) => {
            PioValue::AcPfSolution(decode_ac_pf_solution(*solution)?)
        }
        dto::StoredValue::DcOpfSolution(solution) => {
            PioValue::DcOpfSolution(decode_dc_opf_solution(*solution)?)
        }
        dto::StoredValue::AcOpfSolution(solution) => {
            PioValue::AcOpfSolution(decode_ac_opf_solution(*solution)?)
        }
        dto::StoredValue::AcOtsSolution(solution) => {
            PioValue::AcOtsSolution(decode_ac_ots_solution(*solution)?)
        }
        dto::StoredValue::SocwrOpfSolution(solution) => {
            PioValue::SocwrOpfSolution(decode_socwr_opf_solution(*solution)?)
        }
        dto::StoredValue::McAcPfSolution(solution) => {
            PioValue::McAcPfSolution(decode_mc_ac_pf_solution(*solution)?)
        }
        dto::StoredValue::McAcOpfSolution(solution) => {
            PioValue::McAcOpfSolution(decode_mc_ac_opf_solution(*solution)?)
        }
        dto::StoredValue::LinDist3FlowPfSolution(solution) => {
            PioValue::LinDist3FlowPfSolution(decode_lindist3flow_pf_solution(*solution)?)
        }
        dto::StoredValue::LinDist3FlowOpfSolution(solution) => {
            PioValue::LinDist3FlowOpfSolution(decode_lindist3flow_opf_solution(*solution)?)
        }
        dto::StoredValue::AcScucSolution(solution) => {
            PioValue::AcScucSolution(decode_ac_scuc_solution(*solution)?)
        }
    })
}

fn decode_ac_scuc_instance(instance: dto::AcScucInstance) -> Result<powerio_prob::AcScucInstance> {
    powerio_prob::AcScucInstance::new(with_component_ids(*instance.network), *instance.inputs)
        .map_err(|error| invalid(error.to_string()))
}

fn decode_dc_pf_solution(solution: dto::DcPfSolution) -> Result<powerio_prob::DcPfSolution> {
    let instance = std::sync::Arc::new(decode_dc_pf_instance(solution.instance)?);
    with_solution_records(
        powerio_prob::DcPfSolution::new(
            instance,
            solution.termination,
            plain_row(&solution.bus_voltage_angle),
            plain_row(&solution.bus_active_injection),
            plain_row(&solution.branch_from_active_flow),
            plain_row(&solution.branch_to_active_flow),
            decode_three_winding_transformer_terminal_active_powers(
                &solution.three_winding_transformer_terminal_active_powers,
            ),
        )
        .map_err(|error| invalid(error.to_string()))?,
        solution.residuals,
        solution.producer,
        powerio_prob::DcPfSolution::with_residuals,
        powerio_prob::DcPfSolution::with_producer,
        decode_dispatch(solution.generator_dispatch.as_ref()),
        |value, dispatch| {
            value
                .with_generator_dispatch(dispatch)
                .map_err(|error| invalid(error.to_string()))
        },
    )
}

fn decode_ac_pf_solution(solution: dto::AcPfSolution) -> Result<powerio_prob::AcPfSolution> {
    let instance = std::sync::Arc::new(decode_ac_pf_instance(solution.instance)?);
    with_solution_records(
        powerio_prob::AcPfSolution::new(
            instance,
            solution.termination,
            plain_row(&solution.bus_voltage_magnitude),
            plain_row(&solution.bus_voltage_angle),
            plain_row(&solution.bus_active_injection),
            plain_row(&solution.bus_reactive_injection),
            plain_row(&solution.branch_from_active_flow),
            plain_row(&solution.branch_from_reactive_flow),
            plain_row(&solution.branch_to_active_flow),
            plain_row(&solution.branch_to_reactive_flow),
            decode_three_winding_transformer_terminal_powers(
                &solution.three_winding_transformer_terminal_powers,
            ),
        )
        .map_err(|error| invalid(error.to_string()))?,
        solution.residuals,
        solution.producer,
        powerio_prob::AcPfSolution::with_residuals,
        powerio_prob::AcPfSolution::with_producer,
        decode_dispatch(solution.generator_dispatch.as_ref()),
        |value, dispatch| {
            value
                .with_generator_dispatch(dispatch)
                .map_err(|error| invalid(error.to_string()))
        },
    )
}

fn decode_dc_opf_solution(solution: dto::DcOpfSolution) -> Result<powerio_prob::DcOpfSolution> {
    let instance = std::sync::Arc::new(decode_dc_opf_instance(solution.instance)?);
    let mut value = powerio_prob::DcOpfSolution::new(
        instance,
        solution.termination,
        plain_row(&solution.bus_voltage_angle),
        plain_row(&solution.bus_active_injection),
        plain_row(&solution.branch_from_active_flow),
        plain_row(&solution.branch_to_active_flow),
        plain_row(&solution.generator_active_power),
        solution.objective.0,
        decode_three_winding_transformer_terminal_active_powers(
            &solution.three_winding_transformer_terminal_active_powers,
        ),
    )
    .map_err(|error| invalid(error.to_string()))?
    .with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    if let Some(marginals) = solution.bus_active_power_marginal {
        value = value
            .with_bus_active_power_marginals(plain_row(&marginals))
            .map_err(|error| invalid(error.to_string()))?;
    }
    match (
        solution.branch_from_limit_multiplier,
        solution.branch_to_limit_multiplier,
    ) {
        (Some(from), Some(to)) => {
            value = value
                .with_branch_thermal_limit_multipliers(plain_row(&from), plain_row(&to))
                .map_err(|error| invalid(error.to_string()))?;
        }
        (None, None) => {}
        _ => {
            return Err(invalid(
                "branch from and to thermal limit multipliers must appear together",
            ));
        }
    }
    Ok(value)
}

fn decode_ac_opf_solution(solution: dto::AcOpfSolution) -> Result<powerio_prob::AcOpfSolution> {
    let instance = std::sync::Arc::new(decode_ac_opf_instance(solution.instance)?);
    let mut value = powerio_prob::AcOpfSolution::new(
        instance,
        solution.termination,
        plain_row(&solution.bus_voltage_magnitude),
        plain_row(&solution.bus_voltage_angle),
        plain_row(&solution.bus_active_injection),
        plain_row(&solution.bus_reactive_injection),
        plain_row(&solution.branch_from_active_flow),
        plain_row(&solution.branch_from_reactive_flow),
        plain_row(&solution.branch_to_active_flow),
        plain_row(&solution.branch_to_reactive_flow),
        plain_row(&solution.generator_active_power),
        plain_row(&solution.generator_reactive_power),
        solution.objective.0,
        decode_three_winding_transformer_terminal_powers(
            &solution.three_winding_transformer_terminal_powers,
        ),
    )
    .map_err(|error| invalid(error.to_string()))?
    .with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    if let Some(marginals) = solution.bus_active_power_marginal {
        value = value
            .with_bus_active_power_marginals(plain_row(&marginals))
            .map_err(|error| invalid(error.to_string()))?;
    }
    if let Some(marginals) = solution.bus_reactive_power_marginal {
        value = value
            .with_bus_reactive_power_marginals(plain_row(&marginals))
            .map_err(|error| invalid(error.to_string()))?;
    }
    match (
        solution.branch_from_limit_multiplier,
        solution.branch_to_limit_multiplier,
    ) {
        (Some(from), Some(to)) => {
            value = value
                .with_branch_thermal_limit_multipliers(plain_row(&from), plain_row(&to))
                .map_err(|error| invalid(error.to_string()))?;
        }
        (None, None) => {}
        _ => {
            return Err(invalid(
                "branch from and to thermal limit multipliers must appear together",
            ));
        }
    }
    Ok(value)
}

fn decode_mc_ac_pf_solution(solution: dto::McAcPfSolution) -> Result<powerio_prob::McAcPfSolution> {
    let instance = std::sync::Arc::new(decode_mc_ac_pf_instance(solution.instance)?);
    let mut value = powerio_prob::McAcPfSolution::new(
        instance,
        solution.termination,
        plain_row(&solution.terminal_voltage_magnitude),
        plain_row(&solution.terminal_voltage_angle),
        plain_row(&solution.source_active_injection),
    )
    .map_err(|error| invalid(error.to_string()))?;
    if let Some(currents) = solution.terminal_current_magnitude {
        value = value
            .with_terminal_currents(plain_row(&currents))
            .map_err(|error| invalid(error.to_string()))?;
    }
    if let Some(powers) = solution.terminal_active_power {
        value = value
            .with_terminal_powers(plain_row(&powers))
            .map_err(|error| invalid(error.to_string()))?;
    }
    value = value.with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    Ok(value)
}

fn decode_mc_ac_opf_solution(
    solution: dto::McAcOpfSolution,
) -> Result<powerio_prob::McAcOpfSolution> {
    let instance = std::sync::Arc::new(decode_mc_ac_opf_instance(solution.instance)?);
    let mut value = powerio_prob::McAcOpfSolution::new(
        instance,
        solution.termination,
        plain_row(&solution.terminal_voltage_magnitude),
        plain_row(&solution.terminal_voltage_angle),
        plain_row(&solution.source_active_injection),
        plain_row(&solution.generator_active_power),
        solution.objective.0,
    )
    .map_err(|error| invalid(error.to_string()))?;
    if let Some(currents) = solution.terminal_current_magnitude {
        value = value
            .with_terminal_currents(plain_row(&currents))
            .map_err(|error| invalid(error.to_string()))?;
    }
    if let Some(powers) = solution.terminal_active_power {
        value = value
            .with_terminal_powers(plain_row(&powers))
            .map_err(|error| invalid(error.to_string()))?;
    }
    if let Some(coils) = solution.generator_coil_active_power {
        value = value
            .with_generator_coil_active_powers(plain_row(&coils))
            .map_err(|error| invalid(error.to_string()))?;
    }
    value = value.with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    Ok(value)
}

fn decode_lindist3flow_opf_solution(
    solution: dto::LinDist3FlowOpfSolution,
) -> Result<powerio_prob::LinDist3FlowOpfSolution> {
    let instance = std::sync::Arc::new(decode_lindist3flow_opf_instance(solution.instance)?);
    let values = decode_lindist3flow_values(&solution.values);
    let mut value = powerio_prob::LinDist3FlowOpfSolution::new(
        instance,
        solution.termination,
        values,
        solution.objective.0,
    )
    .map_err(|error| invalid(error.to_string()))?
    .with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    Ok(value)
}

fn decode_lindist3flow_values(
    values: &dto::LinDist3FlowOpfValues,
) -> powerio_prob::LinDist3FlowOpfValues {
    let mut decoded = powerio_prob::LinDist3FlowOpfValues::default();
    decoded.terminal_voltage_magnitude_squared =
        plain_row(&values.terminal_voltage_magnitude_squared);
    decoded.line_active_power = plain_row(&values.line_active_power);
    decoded.line_reactive_power = plain_row(&values.line_reactive_power);
    decoded.generator_active_power = plain_row(&values.generator_active_power);
    decoded.generator_reactive_power = plain_row(&values.generator_reactive_power);
    decoded.source_active_power = plain_row(&values.source_active_power);
    decoded.source_reactive_power = plain_row(&values.source_reactive_power);
    decoded
}

fn decode_lindist3flow_pf_solution(
    solution: dto::LinDist3FlowPfSolution,
) -> Result<powerio_prob::LinDist3FlowPfSolution> {
    let instance = std::sync::Arc::new(decode_lindist3flow_pf_instance(solution.instance)?);
    let values = decode_lindist3flow_values(&solution.values);
    let reported_checks = solution
        .limit_checks
        .into_iter()
        .map(|check| {
            let decoded = powerio_prob::LinDist3FlowLimitCheck::monitored(
                check.line,
                check.conductor,
                check.kind,
                check.value.0,
                check.limit.0,
            );
            if (decoded.loading_ratio - check.loading_ratio.0).abs() > 1e-10
                || decoded.overloaded != check.overloaded
                || check.constraint_enforced
            {
                return Err(invalid(
                    "stored LinDist3Flow limit check has inconsistent ratio, overload flag, or enforcement state",
                ));
            }
            Ok(decoded)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut value =
        powerio_prob::LinDist3FlowPfSolution::new(instance, solution.termination, values)
            .map_err(|error| invalid(error.to_string()))?;
    if value.limit_checks() != reported_checks {
        return Err(invalid(
            "stored LinDist3Flow limit checks do not match the converged values and retained ratings",
        ));
    }
    value = value.with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    Ok(value)
}

fn decode_ac_scuc_solution(solution: dto::AcScucSolution) -> Result<powerio_prob::AcScucSolution> {
    let instance = std::sync::Arc::new(decode_ac_scuc_instance(solution.instance)?);
    let mut network_outputs = powerio_prob::ScucNetworkOutputs::default();
    network_outputs.bus_vm = plain_grid(&solution.network_outputs.bus_vm);
    network_outputs.bus_va = plain_grid(&solution.network_outputs.bus_va);
    network_outputs.shunt_step = solution.network_outputs.shunt_step;
    network_outputs.ac_line_on_status = solution.network_outputs.ac_line_on_status;
    network_outputs.transformer_tm = plain_grid(&solution.network_outputs.transformer_tm);
    network_outputs.transformer_ta = plain_grid(&solution.network_outputs.transformer_ta);
    network_outputs.transformer_on_status = solution.network_outputs.transformer_on_status;
    network_outputs.dc_line_pdc_fr = plain_grid(&solution.network_outputs.dc_line_pdc_fr);
    network_outputs.dc_line_qdc_fr = plain_grid(&solution.network_outputs.dc_line_qdc_fr);
    network_outputs.dc_line_qdc_to = plain_grid(&solution.network_outputs.dc_line_qdc_to);
    let mut device_outputs = powerio_prob::ScucDeviceOutputs::default();
    device_outputs.on_status = solution.device_outputs.on_status;
    device_outputs.startup_status = solution.device_outputs.startup_status;
    device_outputs.shutdown_status = solution.device_outputs.shutdown_status;
    device_outputs.p_on = plain_grid(&solution.device_outputs.p_on);
    device_outputs.q = plain_grid(&solution.device_outputs.q);
    device_outputs.p_reg_res_up = plain_grid(&solution.device_outputs.p_reg_res_up);
    device_outputs.p_reg_res_down = plain_grid(&solution.device_outputs.p_reg_res_down);
    device_outputs.p_syn_res = plain_grid(&solution.device_outputs.p_syn_res);
    device_outputs.p_nsyn_res = plain_grid(&solution.device_outputs.p_nsyn_res);
    device_outputs.p_ramp_res_up_online = plain_grid(&solution.device_outputs.p_ramp_res_up_online);
    device_outputs.p_ramp_res_up_offline =
        plain_grid(&solution.device_outputs.p_ramp_res_up_offline);
    device_outputs.p_ramp_res_down_online =
        plain_grid(&solution.device_outputs.p_ramp_res_down_online);
    device_outputs.p_ramp_res_down_offline =
        plain_grid(&solution.device_outputs.p_ramp_res_down_offline);
    device_outputs.q_res_up = plain_grid(&solution.device_outputs.q_res_up);
    device_outputs.q_res_down = plain_grid(&solution.device_outputs.q_res_down);
    let mut value = powerio_prob::AcScucSolution::new(
        instance,
        solution.termination,
        network_outputs,
        device_outputs,
        solution.objective.map(|value| value.0),
    )
    .map_err(|error| invalid(error.to_string()))?
    .with_residuals(solution.residuals);
    if let Some(producer) = solution.producer {
        value = value.with_producer(producer);
    }
    Ok(value)
}

fn decode_dispatch(
    dispatch: Option<&dto::GeneratorDispatch>,
) -> Option<powerio_prob::GeneratorDispatch> {
    dispatch.map(|dispatch| {
        let mut decoded = powerio_prob::GeneratorDispatch::default();
        decoded.p_mw = plain_row(&dispatch.p_mw);
        decoded.q_mvar = plain_row(&dispatch.q_mvar);
        decoded
    })
}

/// Apply the shared optional records to a freshly constructed solution.
#[allow(clippy::too_many_arguments)]
fn with_solution_records<S>(
    mut value: S,
    residuals: powerio_prob::Residuals,
    producer: Option<String>,
    with_residuals: impl FnOnce(S, powerio_prob::Residuals) -> S,
    with_producer: impl FnOnce(S, String) -> S,
    dispatch: Option<powerio_prob::GeneratorDispatch>,
    with_dispatch: impl FnOnce(S, powerio_prob::GeneratorDispatch) -> Result<S>,
) -> Result<S> {
    value = with_residuals(value, residuals);
    if let Some(producer) = producer {
        value = with_producer(value, producer);
    }
    if let Some(dispatch) = dispatch {
        value = with_dispatch(value, dispatch)?;
    }
    Ok(value)
}

/// The HVDC treatment a stored power flow instance states. A document
/// without one was written before the treatment existed, when the power flow
/// instances left HVDC lines out, so it reads as `Ignore` and denotes the
/// calculation it did then.
fn stored_hvdc_treatment(stated: Option<powerio_tx::HvdcTreatment>) -> powerio_tx::HvdcTreatment {
    stated.unwrap_or(powerio_tx::HvdcTreatment::Ignore)
}

/// The HVDC treatment a power flow instance document states. `Ignore` is what
/// a document without the field denotes, so it is left out and the document
/// stays readable by releases that predate the field; any other treatment is
/// written, and those releases reject it rather than calculate without it.
fn stated_hvdc_treatment(
    treatment: powerio_tx::HvdcTreatment,
) -> Option<powerio_tx::HvdcTreatment> {
    (treatment != powerio_tx::HvdcTreatment::Ignore).then_some(treatment)
}

fn decode_dc_pf_instance(instance: dto::DcPfInstance) -> Result<powerio_prob::DcPfInstance> {
    let network = with_component_ids(*instance.network);
    let mut decoded = powerio_prob::DcPfInstance::from_network_with_hvdc(
        network,
        stored_hvdc_treatment(instance.hvdc_treatment),
    )
    .map_err(|error| invalid(error.to_string()))?
    .with_branch_susceptance_formula(dc_formula_from_name(&instance.approximation)?);
    if let Some(stored) = instance.initial_point {
        let point = decode_balanced_point_assignment(decoded.network(), stored)?;
        decoded = decoded.with_initial_point(point);
    }
    Ok(decoded)
}

fn decode_ac_pf_instance(instance: dto::AcPfInstance) -> Result<powerio_prob::AcPfInstance> {
    let mut decoded = powerio_prob::AcPfInstance::new_with_hvdc(
        with_component_ids(*instance.network),
        instance.specifications,
        stored_hvdc_treatment(instance.hvdc_treatment),
    )
    .map_err(|error| invalid(error.to_string()))?;
    if let Some(stored) = instance.initial_point {
        let point = decode_balanced_point_assignment(decoded.network(), stored)?;
        decoded = decoded.with_initial_point(point);
    }
    Ok(decoded)
}

fn decode_dc_opf_instance(instance: dto::DcOpfInstance) -> Result<powerio_prob::DcOpfInstance> {
    let mut decoded =
        powerio_prob::DcOpfInstance::from_network(with_component_ids(*instance.network))
            .map_err(|error| invalid(error.to_string()))?
            .with_branch_susceptance_formula(dc_formula_from_name(&instance.approximation)?)
            .with_objective(decode_objective(instance.objective))
            .with_constraints(instance.constraints);
    if let Some(stored) = instance.initial_point {
        let point = decode_balanced_point_assignment(decoded.network(), stored)?;
        decoded = decoded.with_initial_point(point);
    }
    Ok(decoded)
}

fn decode_ac_opf_instance(instance: dto::AcOpfInstance) -> Result<powerio_prob::AcOpfInstance> {
    let mut decoded =
        powerio_prob::AcOpfInstance::from_network(with_component_ids(*instance.network))
            .map_err(|error| invalid(error.to_string()))?
            .with_objective(decode_objective(instance.objective))
            .with_constraints(instance.constraints);
    if let Some(stored) = instance.initial_point {
        let point = decode_balanced_point_assignment(decoded.network(), stored)?;
        decoded = decoded.with_initial_point(point);
    }
    Ok(decoded)
}

fn decode_mc_ac_pf_instance(instance: dto::McAcPfInstance) -> Result<powerio_prob::McAcPfInstance> {
    let mut decoded = powerio_prob::McAcPfInstance::from_network(*instance.network)
        .map_err(|error| invalid(error.to_string()))?;
    if let Some(stored) = instance.initial_point {
        let point = decode_mc_point_assignment(decoded.network(), stored)?;
        decoded = decoded.with_initial_point(point);
    }
    Ok(decoded)
}

fn decode_mc_ac_opf_instance(
    instance: dto::McAcOpfInstance,
) -> Result<powerio_prob::McAcOpfInstance> {
    let mut decoded = powerio_prob::McAcOpfInstance::from_network(*instance.network)
        .map_err(|error| invalid(error.to_string()))?
        .with_objective(decode_objective(instance.objective))
        .with_constraints(instance.constraints);
    if let Some(stored) = instance.initial_point {
        let point = decode_mc_point_assignment(decoded.network(), stored)?;
        decoded = decoded.with_initial_point(point);
    }
    Ok(decoded)
}

fn decode_lindist3flow_opf_instance(
    instance: dto::LinDist3FlowOpfInstance,
) -> Result<powerio_prob::LinDist3FlowOpfInstance> {
    let base = decode_mc_ac_opf_instance(instance.base)?;
    let options = powerio_prob::LinDist3FlowBuildOptions::default()
        .with_reference_policy(match instance.options.reference_policy {
            dto::LinDist3FlowReferencePolicy::Auto => {
                powerio_prob::LinDist3FlowReferencePolicy::Auto
            }
            dto::LinDist3FlowReferencePolicy::Explicit => {
                powerio_prob::LinDist3FlowReferencePolicy::Explicit
            }
            dto::LinDist3FlowReferencePolicy::SourcePropagated => {
                powerio_prob::LinDist3FlowReferencePolicy::SourcePropagated
            }
        })
        .with_unsupported(match instance.options.unsupported {
            dto::LinDist3FlowUnsupported::Reject => powerio_prob::LinDist3FlowUnsupported::Reject,
            dto::LinDist3FlowUnsupported::Lower => powerio_prob::LinDist3FlowUnsupported::Lower,
            dto::LinDist3FlowUnsupported::Approximate => {
                powerio_prob::LinDist3FlowUnsupported::Approximate
            }
            dto::LinDist3FlowUnsupported::Permissive => {
                powerio_prob::LinDist3FlowUnsupported::Permissive
            }
        })
        .with_required_neutral_provenance(instance.options.require_neutral_provenance);
    powerio_prob::LinDist3FlowOpfInstance::from_mc_ac(base, options)
        .map_err(|error| invalid(error.to_string()))
}

fn decode_lindist3flow_pf_instance(
    instance: dto::LinDist3FlowPfInstance,
) -> Result<powerio_prob::LinDist3FlowPfInstance> {
    powerio_prob::LinDist3FlowPfInstance::from_formulation(decode_lindist3flow_opf_instance(
        instance.formulation,
    )?)
    .map_err(|error| invalid(error.to_string()))
}

#[allow(clippy::too_many_lines)]
fn decode_mc_sequential_simulation(
    sim: dto::McSequentialSimulation,
) -> Result<powerio_prob::McSequentialSimulation> {
    use std::sync::Arc;

    let load_profiles = sim
        .load_profiles
        .into_iter()
        .map(|profile| {
            let schedule = match profile.schedule {
                dto::McProfileSchedule::FixedInterval { step } => {
                    let dur = powerio_core::SimulationDuration::new(step.seconds, step.nanoseconds)
                        .map_err(|error| invalid(error.to_string()))?;
                    powerio_dist::DistProfileSchedule::FixedInterval { step: dur }
                }
                dto::McProfileSchedule::ExplicitHours { hours } => {
                    let h: Vec<f64> = hours.into_iter().map(|v| v.0).collect();
                    powerio_dist::DistProfileSchedule::ExplicitHours {
                        hours: Arc::from(h),
                    }
                }
            };
            let p: Vec<f64> = profile.p.into_iter().map(|v| v.0).collect();
            let q: Option<Arc<[f64]>> = profile
                .q
                .map(|vals| Arc::from(vals.into_iter().map(|v| v.0).collect::<Vec<f64>>()));
            let meaning = match profile.meaning {
                dto::McProfileMeaning::Multiplier => powerio_dist::DistProfileMeaning::Multiplier,
                dto::McProfileMeaning::ActualKilowattsKilovars => {
                    powerio_dist::DistProfileMeaning::ActualKilowattsKilovars
                }
            };
            let precision = match profile.precision {
                dto::McProfilePrecision::Float64 => powerio_dist::DistProfilePrecision::Float64,
                dto::McProfilePrecision::Float32 => powerio_dist::DistProfilePrecision::Float32,
            };
            let sampling = match profile.sampling {
                dto::McSamplingPolicy::OpenDssCapiV014 => {
                    powerio_dist::DistSamplingPolicy::OpenDssCapiV014
                }
            };
            powerio_dist::DistLoadProfile::new(
                profile.name,
                schedule,
                Arc::from(p),
                q,
                meaning,
                precision,
                sampling,
            )
            .map_err(|error| invalid(error.to_string()))
        })
        .collect::<Result<Vec<_>>>()?;

    let growth_profiles = sim
        .growth_profiles
        .into_iter()
        .map(|growth| {
            let multipliers: Vec<f64> = growth.multipliers.into_iter().map(|v| v.0).collect();
            powerio_dist::DistGrowthProfile::new(
                growth.name,
                Arc::from(growth.years),
                Arc::from(multipliers),
            )
            .map_err(|error| invalid(error.to_string()))
        })
        .collect::<Result<Vec<_>>>()?;

    let bindings = sim
        .bindings
        .into_iter()
        .map(|binding| {
            let reactive_spec = match binding.reactive_spec {
                dto::McLoadReactiveSpec::Kilovars { kvar } => {
                    powerio_prob::McLoadReactiveSpec::Kilovars { kvar: kvar.0 }
                }
                dto::McLoadReactiveSpec::PowerFactor { pf } => {
                    powerio_prob::McLoadReactiveSpec::PowerFactor { pf: pf.0 }
                }
            };
            let status = match binding.status {
                dto::McLoadStatus::Variable => powerio_prob::McLoadStatus::Variable,
                dto::McLoadStatus::Fixed => powerio_prob::McLoadStatus::Fixed,
                dto::McLoadStatus::Exempt => powerio_prob::McLoadStatus::Exempt,
            };
            powerio_prob::McLoadSimulationBinding::new(
                binding.load,
                binding.base_kw.0,
                binding.base_kvar.0,
            )
            .with_enabled(binding.enabled)
            .with_reactive_spec(reactive_spec)
            .with_status(status)
            .with_daily_profile(binding.daily_profile)
            .with_yearly_profile(binding.yearly_profile)
            .with_duty_profile(binding.duty_profile)
            .with_growth_profile(binding.growth_profile)
        })
        .collect::<Vec<_>>();

    let s = sim.settings;
    let mode = match s.mode {
        dto::McSimulationMode::Daily => powerio_prob::McSimulationMode::Daily,
        dto::McSimulationMode::Yearly => powerio_prob::McSimulationMode::Yearly,
        dto::McSimulationMode::Dutycycle => powerio_prob::McSimulationMode::Dutycycle,
        dto::McSimulationMode::Time => powerio_prob::McSimulationMode::Time,
    };
    let shape_class = match s.shape_class {
        dto::McShapeClass::Daily => powerio_prob::McShapeClass::Daily,
        dto::McShapeClass::Yearly => powerio_prob::McShapeClass::Yearly,
        dto::McShapeClass::Duty => powerio_prob::McShapeClass::Duty,
        dto::McShapeClass::None => powerio_prob::McShapeClass::None,
    };
    let initial_time = powerio_core::SimulationInstant::from_parts(
        s.initial_time.seconds,
        s.initial_time.nanoseconds,
    )
    .map_err(|error| invalid(error.to_string()))?;
    let step = powerio_core::SimulationDuration::new(s.step.seconds, s.step.nanoseconds)
        .map_err(|error| invalid(error.to_string()))?;
    let load_law_policy = match s.load_law_policy {
        dto::McLoadLawPolicy::QualifiedDssSubset => {
            powerio_dist::LoadLawQualificationPolicy::QualifiedDssSubset
        }
        dto::McLoadLawPolicy::NativeSolverLaws => {
            powerio_dist::LoadLawQualificationPolicy::NativeSolverLaws
        }
    };
    let settings = powerio_prob::McSimulationSettings::new(mode, step, s.step_count)
        .with_shape_class(shape_class)
        .with_initial_time(initial_time)
        .with_year(s.year)
        .with_load_multiplier(s.load_multiplier.0)
        .with_default_growth_percent(s.default_growth_percent.0)
        .with_controls_off(s.controls_off)
        .with_control_mode_override_recorded(s.control_mode_override_recorded)
        .with_load_law_policy(load_law_policy)
        .with_compatibility_engine(s.compatibility_engine);

    let observations = sim
        .observations
        .into_iter()
        .map(|obs| match obs {
            dto::McObservationRequest::AllTerminalVoltages => {
                powerio_prob::McObservationRequest::AllTerminalVoltages
            }
            dto::McObservationRequest::TerminalVoltages { terminals } => {
                powerio_prob::McObservationRequest::TerminalVoltages { terminals }
            }
            dto::McObservationRequest::SourcePowers { sources } => {
                powerio_prob::McObservationRequest::SourcePowers { sources }
            }
            dto::McObservationRequest::LoadPowers { loads } => {
                powerio_prob::McObservationRequest::LoadPowers { loads }
            }
            dto::McObservationRequest::LineFlows { lines } => {
                powerio_prob::McObservationRequest::LineFlows { lines }
            }
            dto::McObservationRequest::TransformerFlows { transformers } => {
                powerio_prob::McObservationRequest::TransformerFlows { transformers }
            }
            dto::McObservationRequest::SummaryEnergyAndLosses => {
                powerio_prob::McObservationRequest::SummaryEnergyAndLosses
            }
        })
        .collect::<Vec<_>>();

    powerio_prob::McSequentialSimulation::new(
        *sim.network,
        load_profiles,
        growth_profiles,
        bindings,
        settings,
        observations,
    )
    .map_err(|error| invalid(error.to_string()))
}

// ---- record encoding / decoding --------------------------------------------

fn encode_source(source: &SourceDescriptor) -> dto::SourceDescriptor {
    dto::SourceDescriptor {
        id: dto::SourceId(source.id().as_str().to_string()),
        name: source.name().to_string(),
        byte_length: source.byte_length(),
        format: source.format().map(|format| format.as_str().to_string()),
        digest: source.digest().map(|digest| dto::Digest {
            algorithm: dto::DigestAlgorithm::Sha256,
            value: digest.value().to_string(),
        }),
    }
}

fn decode_source(source: dto::SourceDescriptor) -> Result<SourceDescriptor> {
    let id = SourceId::new(source.id.0).map_err(|error| invalid(error.to_string()))?;
    let mut decoded = SourceDescriptor::new(id, source.name, source.byte_length)
        .map_err(|error| invalid(error.to_string()))?;
    if let Some(format) = source.format {
        decoded = decoded.with_format(
            powerio_core::FormatId::new(format).map_err(|error| invalid(error.to_string()))?,
        );
    }
    if let Some(digest) = source.digest {
        decoded = decoded
            .with_digest(Digest::sha256(digest.value).map_err(|error| invalid(error.to_string()))?);
    }
    Ok(decoded)
}

fn encode_span(span: &SourceSpan) -> dto::SourceSpan {
    dto::SourceSpan {
        source: dto::SourceId(span.source().as_str().to_string()),
        byte_start: span.byte_start(),
        byte_end: span.byte_end(),
    }
}

fn decode_span(span: dto::SourceSpan) -> Result<SourceSpan> {
    let source = SourceId::new(span.source.0).map_err(|error| invalid(error.to_string()))?;
    SourceSpan::new(source, span.byte_start, span.byte_end)
        .map_err(|error| invalid(error.to_string()))
}

fn encode_relation(relation: SourceRelation) -> Result<dto::SourceRelation> {
    Ok(match relation {
        SourceRelation::Exact => dto::SourceRelation::Exact,
        SourceRelation::Defaulted => dto::SourceRelation::Defaulted,
        SourceRelation::Inferred => dto::SourceRelation::Inferred,
        SourceRelation::ConvertedUnits => dto::SourceRelation::ConvertedUnits,
        SourceRelation::Aggregated => dto::SourceRelation::Aggregated,
        SourceRelation::Split => dto::SourceRelation::Split,
        SourceRelation::Synthetic => dto::SourceRelation::Synthetic,
        SourceRelation::Transformed => dto::SourceRelation::Transformed,
        SourceRelation::RetainedExtra => dto::SourceRelation::RetainedExtra,
        // The runtime enum is non_exhaustive for additive growth; a new
        // relation must gain a stored spelling before it can be written.
        _ => return Err(invalid("unmapped source relation")),
    })
}

fn decode_relation(relation: dto::SourceRelation) -> SourceRelation {
    match relation {
        dto::SourceRelation::Exact => SourceRelation::Exact,
        dto::SourceRelation::Defaulted => SourceRelation::Defaulted,
        dto::SourceRelation::Inferred => SourceRelation::Inferred,
        dto::SourceRelation::ConvertedUnits => SourceRelation::ConvertedUnits,
        dto::SourceRelation::Aggregated => SourceRelation::Aggregated,
        dto::SourceRelation::Split => SourceRelation::Split,
        dto::SourceRelation::Synthetic => SourceRelation::Synthetic,
        dto::SourceRelation::Transformed => SourceRelation::Transformed,
        dto::SourceRelation::RetainedExtra => SourceRelation::RetainedExtra,
    }
}

fn encode_map_entry(entry: &SourceMapEntry) -> Result<dto::SourceMapEntry> {
    Ok(dto::SourceMapEntry {
        target: entry.target().to_string(),
        relation: encode_relation(entry.relation())?,
        spans: entry.spans().iter().map(encode_span).collect(),
    })
}

fn decode_map_entry(entry: dto::SourceMapEntry) -> Result<SourceMapEntry> {
    let spans = entry
        .spans
        .into_iter()
        .map(decode_span)
        .collect::<Result<Vec<_>>>()?;
    SourceMapEntry::new(entry.target, decode_relation(entry.relation), spans)
        .map_err(|error| invalid(error.to_string()))
}

fn encode_severity(severity: DiagnosticSeverity) -> dto::Severity {
    match severity {
        DiagnosticSeverity::Error => dto::Severity::Error,
        DiagnosticSeverity::Warning => dto::Severity::Warning,
        DiagnosticSeverity::Remark => dto::Severity::Remark,
        DiagnosticSeverity::Note => dto::Severity::Note,
    }
}

fn decode_severity(severity: dto::Severity) -> DiagnosticSeverity {
    match severity {
        dto::Severity::Error => DiagnosticSeverity::Error,
        dto::Severity::Warning => DiagnosticSeverity::Warning,
        dto::Severity::Remark => DiagnosticSeverity::Remark,
        dto::Severity::Note => DiagnosticSeverity::Note,
    }
}

/// Every diagnostic's stored form, each given an identifier: the one its
/// runtime record already carries, or the lowest `d{n}` not already claimed
/// by another diagnostic in this same list. Minted ids are `d0`, `d1`, ...
/// skipping every id the list already carries, so a diagnostic appended with
/// no id of its own never collides with one an external document set
/// explicitly. The counter only moves forward, so minting stays linear in
/// the list length.
pub(crate) fn encode_diagnostics(diagnostics: &[Diagnostic]) -> Vec<dto::Diagnostic> {
    let used: HashSet<&str> = diagnostics
        .iter()
        .filter_map(|diagnostic| diagnostic.id().map(DiagnosticId::as_str))
        .collect();
    let mut next = 0usize;
    diagnostics
        .iter()
        .map(|diagnostic| {
            let id = if let Some(id) = diagnostic.id() {
                id.as_str().to_owned()
            } else {
                loop {
                    let candidate = format!("d{next}");
                    next += 1;
                    if !used.contains(candidate.as_str()) {
                        break candidate;
                    }
                }
            };
            encode_diagnostic(id, diagnostic)
        })
        .collect()
}

fn encode_diagnostic(id: String, diagnostic: &Diagnostic) -> dto::Diagnostic {
    dto::Diagnostic {
        id: dto::DiagnosticId(id),
        severity: encode_severity(diagnostic.severity()),
        code: diagnostic.code().to_string(),
        message: diagnostic.message().to_string(),
        target: diagnostic.target().map(str::to_string),
        spans: diagnostic.spans().iter().map(encode_span).collect(),
        related: diagnostic
            .related()
            .iter()
            .map(|id| dto::DiagnosticId(id.as_str().to_string()))
            .collect(),
        details: diagnostic.details().clone().into_iter().collect(),
        suggested_action: diagnostic.suggested_action().map(str::to_string),
    }
}

fn decode_diagnostic(diagnostic: dto::Diagnostic) -> Result<Diagnostic> {
    let code = DiagnosticCode::new(diagnostic.code).map_err(|error| invalid(error.to_string()))?;
    let mut decoded = Diagnostic::new(
        code,
        decode_severity(diagnostic.severity),
        diagnostic.message,
    )
    .with_id(DiagnosticId::new(diagnostic.id.0).map_err(|error| invalid(error.to_string()))?);
    if let Some(target) = diagnostic.target {
        decoded = decoded
            .with_target(target)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for span in diagnostic.spans {
        decoded = decoded
            .with_span(decode_span(span)?)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for related in diagnostic.related {
        decoded = decoded
            .with_related(DiagnosticId::new(related.0).map_err(|error| invalid(error.to_string()))?)
            .map_err(|error| invalid(error.to_string()))?;
    }
    if !diagnostic.details.is_empty() {
        decoded = decoded
            .with_details(diagnostic.details.into_iter().collect())
            .map_err(|error| invalid(error.to_string()))?;
    }
    if let Some(action) = diagnostic.suggested_action {
        decoded = decoded.with_suggested_action(action);
    }
    Ok(decoded)
}

fn encode_history_kind(kind: HistoryKind) -> Result<dto::HistoryKind> {
    Ok(match kind {
        HistoryKind::Parse => dto::HistoryKind::Parse,
        HistoryKind::Transform => dto::HistoryKind::Transform,
        HistoryKind::Edit => dto::HistoryKind::Edit,
        HistoryKind::Repair => dto::HistoryKind::Repair,
        HistoryKind::Solve => dto::HistoryKind::Solve,
        // As with relations: a new history kind gains a stored spelling first.
        _ => return Err(invalid("unmapped history kind")),
    })
}

fn decode_history_kind(kind: dto::HistoryKind) -> HistoryKind {
    match kind {
        dto::HistoryKind::Parse => HistoryKind::Parse,
        dto::HistoryKind::Transform => HistoryKind::Transform,
        dto::HistoryKind::Edit => HistoryKind::Edit,
        dto::HistoryKind::Repair => HistoryKind::Repair,
        dto::HistoryKind::Solve => HistoryKind::Solve,
    }
}

fn encode_history(entry: &HistoryEntry) -> Result<dto::HistoryEntry> {
    Ok(dto::HistoryEntry {
        id: dto::HistoryId(entry.id().as_str().to_string()),
        kind: encode_history_kind(entry.kind())?,
        name: entry.name().to_string(),
        input_type: entry.input_type().map(str::to_string),
        output_type: entry.output_type().map(str::to_string),
        parameters: entry.parameters().clone(),
        assumptions: entry.assumptions().to_vec(),
        losses: entry.losses().to_vec(),
    })
}

fn decode_history(entry: dto::HistoryEntry) -> Result<HistoryEntry> {
    let id = HistoryId::new(entry.id.0).map_err(|error| invalid(error.to_string()))?;
    let mut decoded = HistoryEntry::new(id, decode_history_kind(entry.kind), entry.name)
        .map_err(|error| invalid(error.to_string()))?;
    if let Some(input) = entry.input_type {
        decoded = decoded
            .with_input_type(input)
            .map_err(|error| invalid(error.to_string()))?;
    }
    if let Some(output) = entry.output_type {
        decoded = decoded
            .with_output_type(output)
            .map_err(|error| invalid(error.to_string()))?;
    }
    decode_history_records(decoded, entry.parameters, entry.assumptions, entry.losses)
}

fn decode_history_records(
    mut decoded: HistoryEntry,
    parameters: BTreeMap<String, serde_json::Value>,
    assumptions: Vec<String>,
    losses: Vec<String>,
) -> Result<HistoryEntry> {
    if !parameters.is_empty() {
        decoded = decoded
            .with_parameters(parameters)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for assumption in assumptions {
        decoded = decoded
            .with_assumption(assumption)
            .map_err(|error| invalid(error.to_string()))?;
    }
    for loss in losses {
        decoded = decoded
            .with_loss(loss)
            .map_err(|error| invalid(error.to_string()))?;
    }
    Ok(decoded)
}

#[cfg(test)]
mod collection_ir_tests {
    use super::*;
    use powerio_core::{ComponentId, Scenario, ScenarioId, ScenarioSet};
    use powerio_tx::{Bus, BusId, BusType};
    use std::sync::Arc;

    fn network() -> crate::BalancedNetwork {
        crate::BalancedNetwork::in_memory(
            "stored-collection",
            100.0,
            vec![Bus::new(BusId(1), BusType::Ref, 230.0)],
            Vec::new(),
        )
    }

    fn multiconductor_network() -> powerio_dist::MulticonductorNetwork {
        powerio_dist::MulticonductorNetwork::named("stored-multiconductor-collection")
    }

    fn time_points() -> Vec<TimePoint> {
        vec![TimePoint::new("t0", None).unwrap()]
    }

    fn balanced_network_series() -> TimeSeries<crate::BalancedNetwork> {
        TimeSeries::new(time_points(), vec![network()]).unwrap()
    }

    fn multiconductor_network_series() -> TimeSeries<powerio_dist::MulticonductorNetwork> {
        TimeSeries::new(time_points(), vec![multiconductor_network()]).unwrap()
    }

    fn balanced_point_series() -> TimeSeries<powerio_prob::OperatingPoint<crate::BalancedNetwork>> {
        powerio_prob::BalancedOperatingPointBuilder::new(network(), time_points())
            .bus_voltage_magnitudes(vec![1.0])
            .build()
            .unwrap()
    }

    fn multiconductor_point_series()
    -> TimeSeries<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>> {
        powerio_prob::MulticonductorOperatingPointBuilder::new(
            multiconductor_network(),
            time_points(),
        )
        .build()
        .unwrap()
    }

    fn one_scenario<T>(value: T) -> ScenarioSet<T> {
        ScenarioSet::new(vec![Scenario::new(
            ScenarioId::new("base").unwrap(),
            None,
            value,
        )])
        .unwrap()
    }

    #[test]
    fn reordered_entries_round_trip_with_their_own_probabilities() {
        let mut set = PioScenarioSet::from_scenarios(vec![
            Scenario::new(
                ScenarioId::new("low").unwrap(),
                Some(0.4),
                PioValue::from(network()),
            ),
            Scenario::new(
                ScenarioId::new("high").unwrap(),
                Some(0.6),
                PioValue::from(network()),
            ),
        ])
        .unwrap();
        {
            let mut it = set.iter_mut();
            std::mem::swap(it.next().unwrap(), it.next().unwrap());
        }
        let text = emit_module(&PioModule::new(PioValue::ScenarioSet(set))).unwrap();
        let module = read_module(&text).unwrap();
        let PioValue::ScenarioSet(back) = module.value() else {
            unreachable!()
        };
        let entries = back.values();
        assert_eq!(entries.entry_at(0).unwrap().id().as_str(), "high");
        assert_eq!(entries.entry("low").unwrap().probability(), Some(0.4));
        assert_eq!(entries.entry("high").unwrap().probability(), Some(0.6));
    }

    #[test]
    fn scenario_edits_cannot_write_invalid_weights_or_change_a_nested_type() {
        for value in [
            PioValue::from(network()),
            PioValue::from(balanced_point_series().get(0).unwrap().clone()),
        ] {
            let scenario =
                |id: &str, p| Scenario::new(ScenarioId::new(id).unwrap(), p, value.clone());
            for (id, p, code) in [
                ("new", Some(0.8), "VALIDATE.SCENARIO.PROBABILITY_SUM"),
                ("new", None, "VALIDATE.SCENARIO.MISSING_PROBABILITY"),
                ("new", Some(-0.1), "VALIDATE.SCENARIO.INVALID_PROBABILITY"),
                ("b", Some(0.5), "VALIDATE.SCENARIO.DUPLICATE_ID"),
            ] {
                let mut set = PioScenarioSet::from_scenarios(vec![
                    scenario("a", Some(0.5)),
                    scenario("b", Some(0.5)),
                ])
                .unwrap();
                *set.iter_mut().next().unwrap() = scenario(id, p);
                let error = emit_module(&PioModule::new(PioValue::ScenarioSet(set))).unwrap_err();
                assert_eq!(error.diagnostics()[0].code(), code);
            }
        }
        let PioValue::ScenarioSet(mut set) =
            PioValue::from(one_scenario(balanced_network_series()))
        else {
            unreachable!()
        };
        let empty = TimeSeries::<powerio_dist::MulticonductorNetwork>::new(vec![], vec![]).unwrap();
        *set.get_mut("base").unwrap() = PioValue::from(empty);
        emit_module(&PioModule::new(PioValue::ScenarioSet(set))).unwrap_err();
    }

    fn assert_ir_round_trip(value: PioValue, expected_type: &str) {
        assert_eq!(value.type_name(), expected_type);
        let text = emit_module(&PioModule::new(value)).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(raw["version"], crate::IR_VERSION);
        assert_eq!(raw["value"]["type"], expected_type);
        let decoded = read_module(&text).unwrap();
        assert_eq!(decoded.value().type_name(), expected_type);
        assert_eq!(emit_module(&decoded).unwrap(), text);
    }

    #[test]
    fn ir_round_trips_every_registered_operating_point_composition() {
        let balanced_series = balanced_point_series();
        let multiconductor_series = multiconductor_point_series();
        let balanced_point = balanced_series.values()[0].clone();
        let multiconductor_point = multiconductor_series.values()[0].clone();
        let balanced_network_series = balanced_network_series();
        let multiconductor_network_series = multiconductor_network_series();

        for (value, expected_type) in [
            (PioValue::from(balanced_point.clone()), BALANCED_POINT_TYPE),
            (
                PioValue::from(multiconductor_point.clone()),
                MULTICONDUCTOR_POINT_TYPE,
            ),
            (
                PioValue::from(balanced_network_series.clone()),
                BALANCED_NETWORK_SERIES_TYPE,
            ),
            (
                PioValue::from(multiconductor_network_series.clone()),
                MULTICONDUCTOR_NETWORK_SERIES_TYPE,
            ),
            (
                PioValue::from(balanced_series.clone()),
                BALANCED_POINT_SERIES_TYPE,
            ),
            (
                PioValue::from(multiconductor_series.clone()),
                MULTICONDUCTOR_POINT_SERIES_TYPE,
            ),
            (
                PioValue::from(one_scenario(network())),
                "powerio.ScenarioSet<powerio.BalancedNetwork>",
            ),
            (
                PioValue::from(one_scenario(multiconductor_network())),
                "powerio.ScenarioSet<powerio.MulticonductorNetwork>",
            ),
            (
                PioValue::from(one_scenario(balanced_point)),
                "powerio.ScenarioSet<powerio.OperatingPoint<powerio.BalancedNetwork>>",
            ),
            (
                PioValue::from(one_scenario(multiconductor_point)),
                "powerio.ScenarioSet<powerio.OperatingPoint<powerio.MulticonductorNetwork>>",
            ),
            (
                PioValue::from(one_scenario(balanced_network_series)),
                "powerio.ScenarioSet<powerio.TimeSeries<powerio.BalancedNetwork>>",
            ),
            (
                PioValue::from(one_scenario(multiconductor_network_series)),
                "powerio.ScenarioSet<powerio.TimeSeries<powerio.MulticonductorNetwork>>",
            ),
            (
                PioValue::from(one_scenario(balanced_series)),
                "powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>>",
            ),
            (
                PioValue::from(one_scenario(multiconductor_series)),
                "powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>>",
            ),
        ] {
            assert_ir_round_trip(value, expected_type);
        }
    }

    #[test]
    fn ir_preserves_types_for_empty_nested_collections() {
        let empty_points = TimeSeries::<powerio_prob::OperatingPoint<crate::BalancedNetwork>>::new(
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        assert_ir_round_trip(PioValue::from(empty_points), BALANCED_POINT_SERIES_TYPE);

        let empty_scenarios = ScenarioSet::<
            TimeSeries<powerio_prob::OperatingPoint<powerio_dist::MulticonductorNetwork>>,
        >::new(Vec::new())
        .unwrap();
        assert_ir_round_trip(
            PioValue::from(empty_scenarios),
            "powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>>",
        );
    }

    #[test]
    fn ir_preserves_a_new_override_on_one_time_entry() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
        let network = powerio_tx::parse(powerio_core::Source::open(path).unwrap())
            .unwrap()
            .into_value();
        let points = vec![
            TimePoint::new("t0", None).unwrap(),
            TimePoint::new("t1", None).unwrap(),
        ];
        let mut series = powerio_prob::BalancedOperatingPointBuilder::new(network, points)
            .build()
            .unwrap();
        let load_id = series.values()[1].network().loads()[0].uid.clone().unwrap();
        powerio_prob::apply_updates(
            series.get_mut(1).unwrap(),
            &[powerio_prob::OperatingPointUpdate::LoadActivePower {
                load: ComponentId::new("load", load_id.clone()).unwrap(),
                terminal: None,
                p: powerio_prob::ActivePower::from_megawatts(91.5),
            }],
        )
        .unwrap();
        assert_eq!(series.values()[0].load_active_power(&load_id), None);
        assert_eq!(series.values()[1].load_active_power(&load_id), Some(91.5));

        let text = emit_module(&PioModule::new(PioValue::from(series))).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            raw["value"]["data"]["values"][0]["quantities"]
                .get("load_active_power")
                .is_none()
        );
        assert_eq!(
            raw["value"]["data"]["values"][1]["quantities"]["load_active_power"]["values"][0],
            91.5
        );

        let decoded = read_module(&text).unwrap();
        let PioValue::TimeSeries(series) = &decoded.value() else {
            panic!("expected an operating point time series");
        };
        let PioValue::BalancedOperatingPoint(first) = series.get(0).unwrap() else {
            panic!("expected a balanced operating point");
        };
        let PioValue::BalancedOperatingPoint(second) = series.get(1).unwrap() else {
            panic!("expected a balanced operating point");
        };
        assert_eq!(first.load_active_power(&load_id), None);
        assert_eq!(second.load_active_power(&load_id), Some(91.5));
    }

    #[test]
    fn ir_round_trips_socwr_solution() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
        let network = powerio_tx::parse(powerio_core::Source::open(path).unwrap())
            .unwrap()
            .into_value();
        let instance = Arc::new(powerio_prob::AcOpfInstance::from_network(network).unwrap());
        let buses = instance.network().buses().len();
        let branches = instance.network().branches().len();
        let generators = instance.network().generators().len();
        let mut values = powerio_prob::solution::SocwrOpfValues::default();
        values.bus_voltage_magnitude_squared = vec![1.0; buses];
        values.branch_voltage_product_real = vec![0.99; branches];
        values.branch_voltage_product_imaginary = vec![0.01; branches];
        values.generator_active_power = vec![10.0; generators];
        values.generator_reactive_power = vec![2.0; generators];
        values.branch_from_active_flow = vec![3.0; branches];
        values.branch_from_reactive_flow = vec![0.5; branches];
        values.branch_to_active_flow = vec![-2.9; branches];
        values.branch_to_reactive_flow = vec![-0.4; branches];
        let solution = powerio_prob::solution::SocwrOpfSolution::new(
            instance,
            powerio_prob::Termination::Converged,
            values,
            5_000.0,
        )
        .unwrap()
        .with_producer("stored-ir-test");

        assert_ir_round_trip(PioValue::from(solution), "powerio.SocwrOpfSolution");
    }

    #[test]
    fn ir_calls_a_calculation_seed_an_initial_point() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
        let network = powerio_tx::parse(powerio_core::Source::open(path).unwrap())
            .unwrap()
            .into_value();
        let initial_point = powerio_prob::BalancedOperatingPointBuilder::for_point(network.clone())
            .bus_voltage_magnitudes(vec![1.0; network.buses().len()])
            .build_point()
            .unwrap();
        let instance = powerio_prob::AcOpfInstance::from_network(network)
            .unwrap()
            .with_initial_point(initial_point);
        let text = emit_module(&PioModule::new(PioValue::from(instance))).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();

        assert!(raw["value"]["data"].get("initial_point").is_some());
        let decoded = read_module(&text).unwrap();
        assert_eq!(emit_module(&decoded).unwrap(), text);
    }

    #[test]
    fn ir_history_names_structural_types() {
        let history = HistoryEntry::new(
            HistoryId::new("parse-1").unwrap(),
            HistoryKind::Parse,
            "parse",
        )
        .unwrap()
        .with_input_type("powerio.Source")
        .unwrap()
        .with_output_type(BALANCED_NETWORK_TYPE)
        .unwrap();
        let mut module = PioModule::new(PioValue::from(network()));
        module.add_history_entry(history).unwrap();
        let text = emit_module(&module).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();

        assert_eq!(raw["history"][0]["input_type"], "powerio.Source");
        assert_eq!(raw["history"][0]["output_type"], BALANCED_NETWORK_TYPE);
        let decoded = read_module(&text).unwrap();
        assert_eq!(decoded.history()[0].input_type(), Some("powerio.Source"));
        assert_eq!(
            decoded.history()[0].output_type(),
            Some(BALANCED_NETWORK_TYPE)
        );
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn ir_version_names_a_release() {
        assert!(Release::parse(crate::IR_VERSION).is_some());
        assert_eq!(
            crate::IR_SCHEMA_ID,
            format!(
                "https://powerio.dev/schema/pio-ir/{}/schema.json",
                crate::IR_VERSION
            )
        );
    }

    /// Reading the integer version 0.11 wrote is a choice the 0.12.x series
    /// made. The next series has to make its own choice rather than inherit
    /// this one unnoticed.
    #[test]
    fn only_the_0_12_series_reads_0_11_documents() {
        let reads_0_11 = is_readable(
            crate::IR_SCHEMA_NAME,
            &dto::StoredVersion::Integer(VERSION_0_11),
        );
        assert!(
            !reads_0_11 || Release::current().series() == (0, 12),
            "IR_VERSION {} starts a new release series. Decide which earlier series it reads, \
             then update `VERSION_0_11` and `is_readable` here, `SCHEMAS_0_11` in \
             powerio/tests/frozen_schemas.rs, and the docs that state the rule.",
            crate::IR_VERSION
        );
    }

    #[test]
    fn a_release_is_three_canonical_numbers() {
        for text in ["0.12.0", "0.12.10", "1.0.0", "10.20.30"] {
            assert!(Release::parse(text).is_some(), "{text}");
        }
        for text in [
            "",
            "0.12",
            "0.12.0.1",
            "v0.12.0",
            "0.12.0-rc.1",
            "0.12.0+build",
            "0.012.0",
            "+0.12.0",
            "0.-1.0",
            " 0.12.0",
            "0..0",
        ] {
            assert!(Release::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn a_series_is_the_minor_release_before_1_0_and_the_major_after() {
        let series = |text| Release::parse(text).unwrap().series();
        assert_eq!(series("0.12.0"), series("0.12.9"));
        assert_ne!(series("0.12.0"), series("0.13.0"));
        assert_eq!(series("1.0.0"), series("1.4.2"));
        assert_ne!(series("1.0.0"), series("2.0.0"));
        assert!(series("0.13.0") > series("0.12.5"));
        assert!(series("1.0.0") > series("0.99.0"));
        assert_eq!(Release::parse("0.12.3").unwrap().series_name(), "0.12.x");
        assert_eq!(Release::parse("1.4.2").unwrap().series_name(), "1.x");
    }
}

#[cfg(test)]
mod write_bound_tests {
    use super::*;

    #[test]
    fn a_vector_past_the_reader_bound_is_refused_at_write() {
        let bound = dto::MAX_STORED_OPERATING_POINT_VALUES;
        assert!(check_operating_point_len(bound).is_ok());

        let mut values = powerio_prob::LinDist3FlowOpfValues::default();
        values.line_active_power = vec![0.0; bound + 1];
        let error = encode_lindist3flow_values(&values).unwrap_err();
        assert_eq!(
            error.info().map(|info| info.code),
            Some(codes::EMIT_MODULE_RECORD_CAP.code)
        );
        assert!(
            error.to_string().contains("4194305 operating point values"),
            "{error}"
        );
    }
}

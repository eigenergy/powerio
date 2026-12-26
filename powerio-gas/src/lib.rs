//! Typed transmission gas networks and optional interval data.
//!
//! Pressure is bar absolute, rates are kg/s, mass is kg, and durations are
//! seconds. Positive link rates follow the stored end order.

use std::collections::BTreeMap;

pub mod diagnostics;
mod matgas;
mod validation;
pub use matgas::read_matgas;

use powerio_core::{Error, FormatId, IntoSource, PioModule};
use serde::{Deserialize, Serialize};

/// Format discriminator for the gas JSON document.
pub const FORMAT: &str = "powerio-gas-v1";

/// Transmission network and optional interval schedule.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GasCase {
    pub format: String,
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
    pub receipts: Vec<Receipt>,
    /// Explicit withdrawals additional to each node's base withdrawal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deliveries: Vec<Withdrawal>,
    /// Signed exchanges: positive withdraws, negative injects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transfers: Vec<Withdrawal>,
    /// Optional interval data for a sequence of operating points.
    pub schedule: Option<Schedule>,
}

/// Junction pressure bounds and boundary data. All pressures are in bar absolute.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub min_pressure: f64,
    pub max_pressure: f64,
    /// Initial pressure estimate, when supplied.
    pub initial_pressure: Option<f64>,
    /// Prescribed operating pressure, when supplied.
    pub fixed_pressure: Option<f64>,
    /// Base withdrawal in kg/s.
    #[serde(default)]
    pub withdrawal: f64,
}

/// Oriented connection. Positive flow (kg/s) goes from `from` to `to`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_flow: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_flow: Option<f64>,
    pub equipment: Equipment,
}

impl Link {
    /// With no lower bound, the equipment determines whether reverse flow is permitted.
    pub fn allows_reverse(&self) -> bool {
        self.min_flow.is_none_or(|lo| lo < 0.0) && self.equipment.allows_reverse()
    }
}

/// Hydraulic law and operating limits for a link. Pressure ratios are dimensionless.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Equipment {
    Pipe {
        /// Resistance in bar²/(kg/s)².
        resistance: f64,
    },
    EqualPressure,
    Compressor {
        min_ratio: f64,
        max_ratio: f64,
        /// Fraction of throughput consumed as fuel.
        #[serde(default)]
        fuel_fraction: f64,
        /// Operating cost in case currency per kg of throughput.
        #[serde(default)]
        cost_per_kg: f64,
        #[serde(default)]
        reverse: CompressorReverse,
        max_fuel_kg_s: Option<f64>,
    },
    Regulator {
        min_ratio: f64,
        max_ratio: f64,
        /// Fixed outlet pressure in bar absolute, when specified.
        outlet_pressure: Option<f64>,
        #[serde(default)]
        reverse_bypass: bool,
    },
}

/// Compressor operation for flow opposite to the link orientation.
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressorReverse {
    Blocked,
    #[default]
    Bypass,
    Boost,
}

impl Equipment {
    /// Whether the equipment and its pressure ratios permit reverse flow.
    pub fn allows_reverse(&self) -> bool {
        match self {
            Self::Pipe { .. }
            | Self::EqualPressure
            | Self::Compressor {
                reverse: CompressorReverse::Boost,
                ..
            } => true,
            Self::Compressor {
                reverse: CompressorReverse::Bypass,
                min_ratio,
                max_ratio,
                ..
            }
            | Self::Regulator {
                reverse_bypass: true,
                min_ratio,
                max_ratio,
                ..
            } => (*min_ratio..=*max_ratio).contains(&1.0),
            _ => false,
        }
    }

    /// Fraction of throughput consumed as fuel.
    pub fn fuel_fraction(&self) -> f64 {
        match self {
            Self::Compressor { fuel_fraction, .. } => *fuel_fraction,
            _ => 0.0,
        }
    }

    /// Operating cost per kg of throughput, in the case currency.
    pub fn unit_cost(&self) -> f64 {
        match self {
            Self::Compressor { cost_per_kg, .. } => *cost_per_kg,
            _ => 0.0,
        }
    }
}

/// Injection at a junction. Bounds and nomination are in kg/s.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub id: String,
    pub node: String,
    pub min_flow: f64,
    pub max_flow: f64,
    pub nomination: f64,
    /// False when the source fixes the injection at its nomination.
    #[serde(default = "default_dispatchable")]
    pub dispatchable: bool,
    /// Whether this receipt can balance a prescribed flow study.
    #[serde(default)]
    pub balancing: bool,
    /// Injection price in case currency per kg of gas.
    pub cost_per_kg: Option<f64>,
}

/// A delivery or signed transfer in kg/s. Positive withdrawal earns the bid;
/// negative transfer flow buys gas at the offer. Both prices are currency/kg.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Withdrawal {
    pub id: String,
    pub node: String,
    pub min_flow: f64,
    pub max_flow: f64,
    pub nomination: f64,
    pub dispatchable: bool,
    pub bid_per_kg: Option<f64>,
    pub offer_per_kg: Option<f64>,
}

/// Ordered intervals and opening inventory for a gas replay.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub periods: Vec<Period>,
    /// Inventory coefficients and bounds keyed by pipe link ID.
    pub pipes: BTreeMap<String, PipeInventory>,
    /// Network inventory anchor in kg.
    pub initial_total_kg: Option<f64>,
    /// Apply the total inventory anchor at the end of the first interval instead of its start.
    #[serde(default)]
    pub initial_total_at_first_end: bool,
    /// Request restoration of the opening inventory at the horizon end.
    #[serde(default)]
    pub restore_linepack: bool,
    /// Penalty per kg of supply deviation, in the case currency.
    #[serde(default)]
    pub smoothing_cost_per_kg: f64,
}

/// Boundary data and equipment settings for one interval. Maps use network element IDs.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub label: String,
    /// Elapsed interval duration in seconds.
    pub duration_seconds: f64,
    /// Replaces each named node's base withdrawal in kg/s. Explicit deliveries and
    /// signed transfers are additional and keep their own nominations.
    #[serde(default)]
    pub withdrawals: BTreeMap<String, f64>,
    /// Injection nominations by receipt, in kg/s.
    #[serde(default)]
    pub nominations: BTreeMap<String, f64>,
    /// Scheduled directions by compressor or regulator ID.
    #[serde(default)]
    pub device_directions: BTreeMap<String, Direction>,
    /// Compressor discharge-to-suction pressure ratios.
    #[serde(default)]
    pub compressor_ratios: BTreeMap<String, f64>,
    /// Station fuel in kg/s, keyed by compressor or equal-pressure station link.
    #[serde(default)]
    pub compressor_fuel_kg_s: BTreeMap<String, f64>,
    /// Observed network inventory in kg.
    pub observed_linepack_kg: Option<f64>,
    /// Numerical guesses for this interval, independent of its prescribed boundary data.
    pub start: Option<PeriodStart>,
}

/// Scheduled flow direction relative to the stored link orientation.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Forward,
    Reverse,
}

/// Numerical starting guesses by element ID. Pressures are in bar absolute and rates in kg/s.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PeriodStart {
    #[serde(default)]
    pub pressures: BTreeMap<String, f64>,
    #[serde(default)]
    pub flows: BTreeMap<String, f64>,
    /// Outlet flow guesses for pipes with inventory, in kg/s.
    #[serde(default)]
    pub pipe_outlets: BTreeMap<String, f64>,
    #[serde(default)]
    pub receipts: BTreeMap<String, f64>,
}

/// Inventory coefficient (kg/bar) and optional opening mass and bounds (kg).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PipeInventory {
    /// Pipe inventory per bar of mean absolute pressure.
    pub kg_per_bar: f64,
    pub initial_kg: Option<f64>,
    pub min_kg: Option<f64>,
    pub max_kg: Option<f64>,
}

impl GasCase {
    /// Create a snapshot with the supplied junctions and empty link and receipt lists.
    pub fn new(nodes: Vec<Node>) -> Self {
        Self {
            format: FORMAT.into(),
            nodes,
            links: Vec::new(),
            receipts: Vec::new(),
            deliveries: Vec::new(),
            transfers: Vec::new(),
            schedule: None,
        }
    }
}

impl Node {
    /// Create a junction with its operating pressure range in bar absolute.
    pub fn new(id: impl Into<String>, min_pressure: f64, max_pressure: f64) -> Self {
        Self {
            id: id.into(),
            min_pressure,
            max_pressure,
            initial_pressure: None,
            fixed_pressure: None,
            withdrawal: 0.0,
        }
    }
}

impl Link {
    /// Create an oriented link with signed flow bounds in kg/s.
    pub fn new(
        id: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
        min_flow: impl Into<Option<f64>>,
        max_flow: impl Into<Option<f64>>,
        equipment: Equipment,
    ) -> Self {
        Self {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            min_flow: min_flow.into(),
            max_flow: max_flow.into(),
            equipment,
        }
    }
}

fn default_dispatchable() -> bool {
    true
}

impl Receipt {
    /// Create an injection with flow bounds and nomination in kg/s.
    pub fn new(
        id: impl Into<String>,
        node: impl Into<String>,
        min_flow: f64,
        max_flow: f64,
        nomination: f64,
    ) -> Self {
        Self {
            id: id.into(),
            node: node.into(),
            min_flow,
            max_flow,
            nomination,
            dispatchable: true,
            balancing: false,
            cost_per_kg: None,
        }
    }
}

impl Withdrawal {
    /// Construct a delivery or signed transfer with an explicit dispatch flag.
    pub fn new(
        id: impl Into<String>,
        node: impl Into<String>,
        min_flow: f64,
        max_flow: f64,
        nomination: f64,
        dispatchable: bool,
    ) -> Self {
        Self {
            id: id.into(),
            node: node.into(),
            min_flow,
            max_flow,
            nomination,
            dispatchable,
            bid_per_kg: None,
            offer_per_kg: None,
        }
    }
}

impl Period {
    /// Create an interval with no boundary overrides or observed inventory.
    pub fn new(label: impl Into<String>, duration_seconds: f64) -> Self {
        Self {
            label: label.into(),
            duration_seconds,
            withdrawals: BTreeMap::new(),
            nominations: BTreeMap::new(),
            device_directions: BTreeMap::new(),
            compressor_ratios: BTreeMap::new(),
            compressor_fuel_kg_s: BTreeMap::new(),
            observed_linepack_kg: None,
            start: None,
        }
    }
}

impl PipeInventory {
    /// Create inventory data with the specified mass per unit pressure in kg/bar.
    pub fn new(kg_per_bar: f64) -> Self {
        Self {
            kg_per_bar,
            initial_kg: None,
            min_kg: None,
            max_kg: None,
        }
    }
}

/// Read the explicit gas snapshot or schedule interchange document.
pub fn read_json(input: impl IntoSource) -> Result<PioModule<GasCase>, Error> {
    let source = input.into_source()?.with_format(FormatId::new(FORMAT)?);
    let bytes = source.primary_buffer()?;
    let value: GasCase = serde_json::from_slice(bytes.content_bytes()).map_err(|e| {
        Error::new(&diagnostics::codes::JSON, "invalid gas JSON")
            .with_cause(e)
            .with_source(source.clone())
    })?;
    value
        .validate()
        .map_err(|e| e.with_source(source.clone()))?;
    PioModule::parsed(value, source, vec![])
}

/// Write the typed gas interchange document.
pub fn write_json(value: &GasCase) -> Result<Vec<u8>, Error> {
    value.validate()?;
    serde_json::to_vec_pretty(value).map_err(|e| {
        Error::new(&diagnostics::codes::JSON, "could not write gas JSON").with_cause(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_unknown_endpoint() {
        let json = br#"{
          "format":"powerio-gas-v1","nodes":[{"id":"a","min_pressure":20,"max_pressure":60}],
          "links":[{"id":"p","from":"a","to":"missing","min_flow":0,"max_flow":5,"equipment":{"kind":"equal_pressure"}}],
          "receipts":[]
        }"#;
        let error = read_json(json.to_vec()).unwrap_err();
        assert_eq!(error.diagnostics()[0].code(), "VALIDATE.GAS.UNKNOWN_NODE");
    }
}

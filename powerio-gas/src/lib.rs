//! Typed transmission gas networks and optional interval data.
//!
//! Pressure is bar absolute, rates are kg/s, mass is kg, and durations are
//! seconds. Positive link rates follow the stored end order.

use std::collections::{BTreeMap, HashSet};

use powerio_core::{Error, FormatId, IntoSource, PioModule};
use serde::{Deserialize, Serialize};

mod matgas;
pub use matgas::read_matgas;

pub const FORMAT: &str = "powerio-gas-v1";

powerio_core::diagnostic_codes! {
    INVALID_NET = "VALIDATE.GAS.NETWORK", Error, "invalid gas network data", category = Data;
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(&INVALID_NET, message)
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct GasCase {
    pub format: String,
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
    pub receipts: Vec<Receipt>,
    pub schedule: Option<Schedule>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub min_pressure: f64,
    pub max_pressure: f64,
    pub initial_pressure: Option<f64>,
    pub fixed_pressure: Option<f64>,
    #[serde(default)]
    pub withdrawal: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub id: String,
    pub from: String,
    pub to: String,
    pub min_flow: f64,
    pub max_flow: f64,
    pub equipment: Equipment,
}

impl Link {
    pub fn allows_reverse(&self) -> bool {
        self.min_flow < 0.0 && self.equipment.allows_reverse()
    }
}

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
        #[serde(default)]
        fuel_fraction: f64,
        #[serde(default)]
        cost_per_kg: f64,
        #[serde(default)]
        reverse: CompressorReverse,
        max_fuel_kg_s: Option<f64>,
    },
    Regulator {
        min_ratio: f64,
        max_ratio: f64,
        outlet_pressure: Option<f64>,
        #[serde(default)]
        reverse_bypass: bool,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressorReverse {
    Blocked,
    #[default]
    Bypass,
    Boost,
}

impl Equipment {
    pub fn allows_reverse(&self) -> bool {
        match self {
            Self::Compressor { reverse, .. } => *reverse != CompressorReverse::Blocked,
            Self::Regulator { reverse_bypass, .. } => *reverse_bypass,
            _ => false,
        }
    }

    pub fn fuel_fraction(&self) -> f64 {
        match self {
            Self::Compressor { fuel_fraction, .. } => *fuel_fraction,
            _ => 0.0,
        }
    }

    pub fn unit_cost(&self) -> f64 {
        match self {
            Self::Compressor { cost_per_kg, .. } => *cost_per_kg,
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub id: String,
    pub node: String,
    pub min_flow: f64,
    pub max_flow: f64,
    pub nomination: f64,
    #[serde(default)]
    pub balancing: bool,
    pub cost_per_kg: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub periods: Vec<Period>,
    pub pipes: BTreeMap<String, PipeInventory>,
    pub initial_total_kg: Option<f64>,
    #[serde(default)]
    pub initial_total_at_first_end: bool,
    #[serde(default)]
    pub restore_linepack: bool,
    #[serde(default)]
    pub smoothing_cost_per_kg: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub label: String,
    pub duration_seconds: f64,
    #[serde(default)]
    pub withdrawals: BTreeMap<String, f64>,
    #[serde(default)]
    pub nominations: BTreeMap<String, f64>,
    #[serde(default)]
    pub device_directions: BTreeMap<String, Direction>,
    #[serde(default)]
    pub compressor_ratios: BTreeMap<String, f64>,
    #[serde(default)]
    pub compressor_fuel_kg_s: BTreeMap<String, f64>,
    pub observed_linepack_kg: Option<f64>,
    pub start: Option<PeriodStart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PeriodStart {
    #[serde(default)]
    pub pressures: BTreeMap<String, f64>,
    #[serde(default)]
    pub flows: BTreeMap<String, f64>,
    #[serde(default)]
    pub pipe_outlets: BTreeMap<String, f64>,
    #[serde(default)]
    pub receipts: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PipeInventory {
    pub kg_per_bar: f64,
    pub initial_kg: Option<f64>,
    pub min_kg: Option<f64>,
    pub max_kg: Option<f64>,
}

fn ordered(lower: f64, upper: f64) -> bool {
    lower.is_finite() && upper.is_finite() && lower <= upper
}

fn valid_equipment(link: &Link) -> bool {
    match link.equipment {
        Equipment::Pipe { resistance } => resistance.is_finite() && resistance > 0.0,
        Equipment::EqualPressure => true,
        Equipment::Compressor {
            min_ratio,
            max_ratio,
            fuel_fraction,
            cost_per_kg,
            reverse,
            max_fuel_kg_s,
        } => {
            ordered(min_ratio, max_ratio)
                && min_ratio >= 1.0
                && (0.0..=1.0).contains(&fuel_fraction)
                && cost_per_kg.is_finite()
                && (link.min_flow >= 0.0 || reverse != CompressorReverse::Blocked)
                && (link.min_flow >= 0.0
                    || reverse != CompressorReverse::Bypass
                    || min_ratio <= 1.0)
                && max_fuel_kg_s.is_none_or(|value| value.is_finite() && value >= 0.0)
        }
        Equipment::Regulator {
            min_ratio,
            max_ratio,
            outlet_pressure,
            reverse_bypass,
        } => {
            ordered(min_ratio, max_ratio)
                && min_ratio >= 0.0
                && max_ratio <= 1.0
                && (link.min_flow >= 0.0 || reverse_bypass && max_ratio >= 1.0)
                && outlet_pressure.is_none_or(|p| p.is_finite() && p > 0.0)
        }
    }
}

impl GasCase {
    pub fn validate(&self) -> Result<(), Error> {
        if self.format != FORMAT || self.nodes.is_empty() {
            return Err(invalid(
                "expected a powerio-gas-v1 case with at least one node",
            ));
        }
        let mut nodes = HashSet::new();
        for n in &self.nodes {
            let bounds = n.min_pressure..=n.max_pressure;
            if n.id.trim().is_empty()
                || !nodes.insert(n.id.as_str())
                || !ordered(n.min_pressure, n.max_pressure)
                || n.min_pressure <= 0.0
                || !n.withdrawal.is_finite()
                || n.withdrawal < 0.0
                || [n.initial_pressure, n.fixed_pressure]
                    .into_iter()
                    .flatten()
                    .any(|p| !bounds.contains(&p))
            {
                return Err(invalid(format!("invalid or duplicate gas node {}", n.id)));
            }
        }
        let mut links = HashSet::new();
        for link in &self.links {
            if link.id.trim().is_empty()
                || !links.insert(link.id.as_str())
                || link.from == link.to
                || !nodes.contains(link.from.as_str())
                || !nodes.contains(link.to.as_str())
                || !ordered(link.min_flow, link.max_flow)
                || !valid_equipment(link)
            {
                return Err(invalid(format!(
                    "invalid or duplicate gas link {}",
                    link.id
                )));
            }
        }
        let mut receipts = HashSet::new();
        for r in &self.receipts {
            if r.id.trim().is_empty()
                || !receipts.insert(r.id.as_str())
                || !nodes.contains(r.node.as_str())
                || !ordered(r.min_flow, r.max_flow)
                || r.min_flow < 0.0
                || !(r.min_flow..=r.max_flow).contains(&r.nomination)
                || r.cost_per_kg.is_some_and(|cost| !cost.is_finite())
            {
                return Err(invalid(format!(
                    "invalid or duplicate gas receipt {}",
                    r.id
                )));
            }
        }
        if let Some(schedule) = &self.schedule {
            let mut labels = HashSet::new();
            if schedule.periods.is_empty()
                || schedule.periods.iter().any(|p| {
                    p.label.trim().is_empty()
                        || !labels.insert(p.label.as_str())
                        || !p.duration_seconds.is_finite()
                        || p.duration_seconds <= 0.0
                        || p.withdrawals.keys().any(|id| !nodes.contains(id.as_str()))
                        || p.nominations
                            .keys()
                            .any(|id| !receipts.contains(id.as_str()))
                })
            {
                return Err(invalid("invalid gas schedule intervals or boundary IDs"));
            }
        }
        Ok(())
    }
}

/// Read the explicit gas snapshot or schedule interchange document.
pub fn read_json(input: impl IntoSource) -> Result<PioModule<GasCase>, Error> {
    let source = input.into_source()?.with_format(FormatId::new(FORMAT)?);
    let bytes = source.primary_buffer()?;
    let value: GasCase = serde_json::from_slice(bytes.content_bytes()).map_err(|e| {
        invalid("invalid gas JSON")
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
    serde_json::to_vec_pretty(value).map_err(|e| invalid("could not write gas JSON").with_cause(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_signed_orientation_and_source() {
        let json = br#"{
          "format":"powerio-gas-v1",
          "nodes":[{"id":"a","min_pressure":20,"max_pressure":60},{"id":"b","min_pressure":20,"max_pressure":60}],
          "links":[{"id":"p","from":"b","to":"a","min_flow":-5,"max_flow":6,"equipment":{"kind":"pipe","resistance":0.1}}],
          "receipts":[]
        }"#;
        let parsed = read_json(json.to_vec()).unwrap();
        assert_eq!(parsed.sources().len(), 1);
        let bytes = write_json(parsed.value()).unwrap();
        let result = read_json(bytes).unwrap();
        assert_eq!(result.value(), parsed.value());
        assert_eq!(result.value().links[0].from, "b");
    }

    #[test]
    fn diagnoses_unknown_endpoint() {
        let json = br#"{
          "format":"powerio-gas-v1","nodes":[{"id":"a","min_pressure":20,"max_pressure":60}],
          "links":[{"id":"p","from":"a","to":"missing","min_flow":0,"max_flow":5,"equipment":{"kind":"equal_pressure"}}],
          "receipts":[]
        }"#;
        let result = read_json(json.to_vec());
        assert!(
            result
                .err()
                .unwrap()
                .to_string()
                .contains("VALIDATE.GAS.NETWORK")
        );
    }
}

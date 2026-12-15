//! The `[ENERGY]` section as typed data.
//!
//! The reader keeps `[ENERGY]` verbatim in [`WaterNetwork::retained`], so a
//! write reproduces it line for line; [`WaterNetwork::energy`] reads those
//! lines into [`EnergyOptions`] on request. Values stay in the source's
//! units: efficiencies in percent, prices per kWh, and curves and patterns
//! by ID.
//!
//! EPANET 2.2 accepts these lines, keywords matched case-insensitively by
//! their leading letters:
//!
//! ```text
//! GLOBAL  PRICE | PATTERN | EFFIC   value
//! PUMP    id    PRICE | PATTERN | EFFIC   value
//! DEMAND  CHARGE  value
//! ```
//!
//! A pump's `EFFIC` names an efficiency curve (flow against percent); the
//! global `EFFIC` is a percentage. EPANET's defaults are 75 % efficiency and
//! a price of zero.

use powerio_core::Error;
use serde::{Deserialize, Serialize};

use crate::diagnostics::codes;
use crate::model::WaterNetwork;

/// EPANET's global pump efficiency when `[ENERGY]` states none, percent.
pub const DEFAULT_EFFICIENCY_PERCENT: f64 = 75.0;

/// One pump's `[ENERGY]` entries.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct PumpEnergyOptions {
    pub pump: String,
    /// Efficiency curve ID: flow (source flow units) against percent.
    pub efficiency_curve: Option<String>,
    /// Energy price per kWh, replacing the global price.
    pub price: Option<f64>,
    /// Price pattern ID, replacing the global pattern.
    pub price_pattern: Option<String>,
}

/// The `[ENERGY]` section, in source units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct EnergyOptions {
    /// Efficiency of a pump without a curve, percent.
    pub global_efficiency: f64,
    /// Energy price per kWh.
    pub global_price: f64,
    /// Pattern of price multipliers.
    pub global_price_pattern: Option<String>,
    /// Charge per maximum kW drawn.
    pub demand_charge: f64,
    /// Per-pump entries, one per pump named, in first-mention order.
    pub pumps: Vec<PumpEnergyOptions>,
}

impl Default for EnergyOptions {
    fn default() -> Self {
        Self {
            global_efficiency: DEFAULT_EFFICIENCY_PERCENT,
            global_price: 0.0,
            global_price_pattern: None,
            demand_charge: 0.0,
            pumps: Vec::new(),
        }
    }
}

impl EnergyOptions {
    /// A pump's entries, when `[ENERGY]` names it.
    #[must_use]
    pub fn pump(&self, id: &str) -> Option<&PumpEnergyOptions> {
        self.pumps.iter().find(|p| p.pump == id)
    }
}

/// Whether `token` starts with `keyword`'s leading letters, ignoring case.
fn is(token: &str, keyword: &str) -> bool {
    // `get` rather than slicing: a non-ASCII token has no char boundary at
    // the keyword's length.
    token
        .get(..keyword.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(keyword))
}

fn malformed(line: &str, why: &str) -> Error {
    Error::new(
        &codes::PARSE_INP_MALFORMED,
        format!("[ENERGY] line `{line}`: {why}"),
    )
}

fn number(line: &str, token: Option<&&str>) -> Result<f64, Error> {
    let token = token.ok_or_else(|| malformed(line, "a value is missing"))?;
    token
        .parse::<f64>()
        .map_err(|_| malformed(line, &format!("`{token}` is not a number")))
}

impl WaterNetwork {
    /// The `[ENERGY]` section as typed data; EPANET's defaults when the
    /// network has none.
    ///
    /// # Errors
    /// A line with an unknown keyword, a missing value, or a number that
    /// does not parse. References are not resolved here.
    pub fn energy(&self) -> Result<EnergyOptions, Error> {
        let mut out = EnergyOptions::default();
        let lines = self
            .retained
            .iter()
            .filter(|s| s.name == "ENERGY")
            .flat_map(|s| &s.lines);
        for line in lines {
            let owned = crate::inp::tokenize(line);
            let tokens: Vec<&str> = owned.iter().map(String::as_str).collect();
            let Some(first) = tokens.first() else {
                continue;
            };
            if is(first, "GLOB") {
                let key = tokens
                    .get(1)
                    .ok_or_else(|| malformed(line, "a keyword is missing"))?;
                if is(key, "PRIC") {
                    out.global_price = number(line, tokens.get(2))?;
                } else if is(key, "PATT") {
                    out.global_price_pattern = Some(
                        (*tokens
                            .get(2)
                            .ok_or_else(|| malformed(line, "a pattern ID is missing"))?)
                        .to_owned(),
                    );
                } else if is(key, "EFFI") {
                    out.global_efficiency = number(line, tokens.get(2))?;
                } else {
                    return Err(malformed(line, &format!("unknown keyword `{key}`")));
                }
            } else if is(first, "PUMP") {
                let (Some(id), Some(key)) = (tokens.get(1), tokens.get(2)) else {
                    return Err(malformed(line, "a pump ID and a keyword are required"));
                };
                let at = out.pumps.iter().position(|p| p.pump == *id);
                let at = at.unwrap_or_else(|| {
                    out.pumps.push(PumpEnergyOptions {
                        pump: (*id).to_owned(),
                        ..PumpEnergyOptions::default()
                    });
                    out.pumps.len() - 1
                });
                let value = || {
                    tokens
                        .get(3)
                        .map(|t| (*t).to_owned())
                        .ok_or_else(|| malformed(line, "a value is missing"))
                };
                let entry = &mut out.pumps[at];
                if is(key, "PRIC") {
                    entry.price = Some(number(line, tokens.get(3))?);
                } else if is(key, "PATT") {
                    entry.price_pattern = Some(value()?);
                } else if is(key, "EFFI") {
                    entry.efficiency_curve = Some(value()?);
                } else {
                    return Err(malformed(line, &format!("unknown keyword `{key}`")));
                }
            } else if is(first, "DEMA") {
                // DEMAND CHARGE value
                out.demand_charge = number(line, tokens.get(2))?;
            } else {
                return Err(malformed(line, &format!("unknown keyword `{first}`")));
            }
        }
        Ok(out)
    }
}

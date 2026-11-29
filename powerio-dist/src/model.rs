//! The canonical multiconductor network model.
//!
//! Wire coordinates with BMOPF semantics: string bus ids, ordered string
//! terminal names per bus, explicit grounding on buses, terminal maps on
//! every element, SI units (V, W, var, ohm, S, meters) and radians. Terminal
//! names are the OpenDSS node numbers as strings; implicit ground
//! connections become an explicit perfectly grounded neutral
//! terminal on the bus (named 4 on a three phase bus), the convention
//! PowerModelsDistribution and the public BMOPF examples share.
//!
//! Transformer impedances stay in the per unit form the source formats use
//! (`r_pct`, `xsc_pct` as percent of the winding base); the BMOPF writer
//! converts to ohms on the wye side at emission. Everything an element
//! carries beyond the typed fields lives in its `extras` map.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::geo::{DistGeoMeta, DistLocation};

mod bus_index;
mod located_network;

pub type Extras = BTreeMap<String, serde_json::Value>;

/// A square matrix in conductor order, row major.
pub type ConductorMatrix = Vec<Vec<f64>>;

/// Where the network came from; fixes the echo tier target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum DistSourceFormat {
    Dss,
    BmopfJson,
    PmdJson,
    CimDist,
    Sincal,
    // Keep variant comments out of the schema: IR 2 represents this as a
    // string enum, rather than a union of documented constants.
    // MG-RAVENS JSON, the multiconductor (distribution) profile.
    RavensJson,
    // PowerModelsDistribution MATHEMATICAL model JSON.
    PmdMathJson,
    // pandapower JSON of a three-phase (runpp_3ph) network.
    PandapowerJson,
}

impl DistSourceFormat {
    /// The canonical source format name. A read-only format need not have a
    /// corresponding [`crate::DistTargetFormat`].
    pub fn name(self) -> &'static str {
        match self {
            DistSourceFormat::Sincal => "sincal",
            DistSourceFormat::Dss => "dss",
            DistSourceFormat::PmdJson => "pmd-json",
            DistSourceFormat::BmopfJson => "bmopf-json",
            DistSourceFormat::CimDist => "cim-dist",
            DistSourceFormat::RavensJson => "ravens-json",
            DistSourceFormat::PmdMathJson => "pmd-math-json",
            DistSourceFormat::PandapowerJson => "pandapower-json",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistBus {
    pub id: String,
    /// Ordered terminal names; OpenDSS node numbers as strings.
    pub terminals: Vec<String>,
    /// Terminals tied to ground with zero impedance.
    pub grounded: Vec<String>,
    /// Voltage magnitude bounds, volts: the scalar pair plus the phase to
    /// neutral and phase to phase families, and the per-sequence scalars
    /// (as in BMOPF: positive sequence has both bounds, negative and
    /// zero sequence and neutral to ground are magnitude caps whose lower
    /// bound is always 0).
    pub v_min: Option<f64>,
    pub v_max: Option<f64>,
    /// Nonuniform phase-to-ground bounds in phase-terminal order, volts.
    /// A scalar bound, when present, takes precedence over this vector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v_min_phase: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v_max_phase: Option<Vec<f64>>,
    pub vpn_min: Option<Vec<f64>>,
    pub vpn_max: Option<Vec<f64>>,
    pub vpp_min: Option<Vec<f64>>,
    pub vpp_max: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpos_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpos_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vneg_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vzero_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vn_max: Option<f64>,
    /// Optional bus coordinates in the network coordinate space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<DistLocation>,
    pub extras: Extras,
}

impl DistBus {
    /// The role of one of this bus's terminals ([`calc_terminal_role`] over
    /// the bus's terminal names).
    #[must_use]
    pub fn terminal_role(
        &self,
        terminal: &str,
        conventions: Option<&serde_json::Value>,
    ) -> TerminalRole {
        calc_terminal_role(&self.terminals, terminal, conventions)
    }

    /// Phase positions in terminal order: the terminals whose
    /// [`calc_terminal_role`] is [`TerminalRole::Phase`], using explicit BMOPF
    /// roles when supplied.
    #[must_use]
    pub fn phase_indices(&self, conventions: Option<&serde_json::Value>) -> Vec<usize> {
        self.role_indices(TerminalRole::Phase, conventions)
    }

    /// Neutral positions in terminal order: the terminals whose
    /// [`calc_terminal_role`] is [`TerminalRole::Neutral`].
    #[must_use]
    pub fn neutral_indices(&self, conventions: Option<&serde_json::Value>) -> Vec<usize> {
        self.role_indices(TerminalRole::Neutral, conventions)
    }

    fn role_indices(
        &self,
        role: TerminalRole,
        conventions: Option<&serde_json::Value>,
    ) -> Vec<usize> {
        self.terminals
            .iter()
            .enumerate()
            .filter(|(_, terminal)| self.terminal_role(terminal, conventions) == role)
            .map(|(index, _)| index)
            .collect()
    }

    #[must_use]
    pub fn new(id: impl Into<String>, terminals: Vec<String>) -> Self {
        Self {
            id: id.into(),
            terminals,
            grounded: Vec::new(),
            v_min: None,
            v_max: None,
            v_min_phase: None,
            v_max_phase: None,
            vpn_min: None,
            vpn_max: None,
            vpp_min: None,
            vpp_max: None,
            vpos_min: None,
            vpos_max: None,
            vneg_max: None,
            vzero_max: None,
            vn_max: None,
            location: None,
            extras: Extras::new(),
        }
    }
}

/// The role a terminal plays on its bus ([`calc_terminal_role`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TerminalRole {
    /// A phase conductor.
    Phase,
    /// A neutral conductor.
    Neutral,
    /// Earth: ground terminal `0`, or a terminal the conventions call earth.
    Earth,
}

/// The role of `terminal` among a bus's `terminals`. With BMOPF terminal
/// conventions (the `terminal_conventions` block, whose `neutral` and
/// `earth` lists name terminals) a named terminal takes the role it is
/// named in and every other terminal is a phase. Without conventions `n` or
/// `N` is neutral, and so is `4` when the terminals are exactly `1` to `4`
/// (the four wire spelling OpenDSS and PowerModelsDistribution share), and
/// every other terminal is a phase. Ground terminal `0` is earth either way.
///
/// The one terminal classification: [`DistBus::phase_indices`],
/// [`DistBus::neutral_indices`], the WYE neutral of a connection
/// ([`crate::calc_wye_neutral_position`]), the BMOPF reader, validator and
/// writer, the PMD MATHEMATICAL writer, the multiconductor to balanced
/// lowering, and the CIM and MG-RAVENS readers and writers (over the CIM
/// wire convention, which those readers state for their networks:
/// [`MulticonductorNetwork::terminal_conventions`]) read it.
#[must_use]
pub fn calc_terminal_role<S: AsRef<str>>(
    terminals: &[S],
    terminal: &str,
    conventions: Option<&serde_json::Value>,
) -> TerminalRole {
    if terminal == "0" {
        return TerminalRole::Earth;
    }
    if let Some(roles) = conventions {
        let named = |role: &str| {
            roles
                .get(role)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|names| names.iter().any(|name| name.as_str() == Some(terminal)))
        };
        return if named("neutral") {
            TerminalRole::Neutral
        } else if named("earth") {
            TerminalRole::Earth
        } else {
            TerminalRole::Phase
        };
    }
    let numeric_four = terminals.len() == 4
        && ["1", "2", "3", "4"]
            .iter()
            .all(|t| terminals.iter().any(|v| v.as_ref() == *t));
    if terminal.eq_ignore_ascii_case("n") || (numeric_four && terminal == "4") {
        TerminalRole::Neutral
    } else {
        TerminalRole::Phase
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistLineCode {
    pub name: String,
    pub n_conductors: usize,
    /// Series impedance, ohm per meter.
    pub r_series: ConductorMatrix,
    pub x_series: ConductorMatrix,
    /// Shunt admittance halves at each end, S per meter.
    pub g_from: ConductorMatrix,
    pub b_from: ConductorMatrix,
    pub g_to: ConductorMatrix,
    pub b_to: ConductorMatrix,
    /// Ampacity per conductor.
    #[serde(default)]
    pub i_max: Option<Vec<f64>>,
    #[serde(default)]
    pub s_max: Option<Vec<f64>>,
    /// Origin of the impedance matrices (BMOPF `source`, e.g. "fem",
    /// "datasheet", "import").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub extras: Extras,
}

impl DistLineCode {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        r_series: ConductorMatrix,
        x_series: ConductorMatrix,
    ) -> Self {
        let n_conductors = matrix_extent(&r_series).max(matrix_extent(&x_series));
        Self {
            name: name.into(),
            n_conductors,
            r_series,
            x_series,
            g_from: zero_mat(n_conductors),
            b_from: zero_mat(n_conductors),
            g_to: zero_mat(n_conductors),
            b_to: zero_mat(n_conductors),
            i_max: None,
            s_max: None,
            source: None,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistLine {
    pub name: String,
    pub bus_from: String,
    pub bus_to: String,
    pub terminal_map_from: Vec<String>,
    pub terminal_map_to: Vec<String>,
    pub linecode: String,
    /// Meters.
    pub length: f64,
    /// Polyline route in the network's coordinate space (`MulticonductorNetwork.geo`),
    /// present only when a source provides intermediate geometry.
    /// `#[serde(default)]` so JSON written before the field existed still
    /// deserializes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<Vec<DistLocation>>,
    /// Per-conductor ampacity and apparent power limits, amps and VA
    /// (BMOPF line fields, alongside the linecode's own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i_max: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s_max: Option<Vec<f64>>,
    pub extras: Extras,
}

impl DistLine {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus_from: impl Into<String>,
        bus_to: impl Into<String>,
        terminal_map_from: Vec<String>,
        terminal_map_to: Vec<String>,
        linecode: impl Into<String>,
        length: f64,
    ) -> Self {
        Self {
            name: name.into(),
            bus_from: bus_from.into(),
            bus_to: bus_to.into(),
            terminal_map_from,
            terminal_map_to,
            linecode: linecode.into(),
            length,
            route: None,
            i_max: None,
            s_max: None,
            extras: Extras::new(),
        }
    }
}

/// A rated capacitor bank (the BMOPF `capacitor`): `q_rated` vars
/// delivered at `v_nom` volts across the element terminals, distinct from the
/// raw admittance [`DistShunt`]. The DSS converter still lowers OpenDSS
/// capacitors to shunt B matrices; this element carries capacitors that arrive
/// as BMOPF input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistCapacitor {
    pub name: String,
    pub bus: String,
    pub terminal_map: Vec<String>,
    pub configuration: Configuration,
    /// Nameplate rated reactive power of the whole bank, vars.
    pub q_rated: f64,
    /// Nameplate nominal voltage, volts: line to line for the three phase
    /// configurations, across the terminals for SINGLE_PHASE.
    pub v_nom: f64,
    pub extras: Extras,
}

impl DistCapacitor {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus: impl Into<String>,
        terminal_map: Vec<String>,
        configuration: Configuration,
        q_rated: f64,
        v_nom: f64,
    ) -> Self {
        Self {
            name: name.into(),
            bus: bus.into(),
            terminal_map,
            configuration,
            q_rated,
            v_nom,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistSwitch {
    pub name: String,
    pub bus_from: String,
    pub bus_to: String,
    pub terminal_map_from: Vec<String>,
    pub terminal_map_to: Vec<String>,
    pub open: bool,
    /// Ampacity per conductor.
    #[serde(default)]
    pub i_max: Option<Vec<f64>>,
    pub extras: Extras,
}

impl DistSwitch {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus_from: impl Into<String>,
        bus_to: impl Into<String>,
        terminal_map_from: Vec<String>,
        terminal_map_to: Vec<String>,
        open: bool,
    ) -> Self {
        Self {
            name: name.into(),
            bus_from: bus_from.into(),
            bus_to: bus_to.into(),
            terminal_map_from,
            terminal_map_to,
            open,
            i_max: None,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Configuration {
    Wye,
    Delta,
    SinglePhase,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistLoad {
    pub name: String,
    pub bus: String,
    pub terminal_map: Vec<String>,
    pub configuration: Configuration,
    /// Watts per phase.
    pub p_nom: Vec<f64>,
    /// Vars per phase.
    pub q_nom: Vec<f64>,
    pub voltage_model: DistLoadVoltageModel,
    pub extras: Extras,
}

impl DistLoad {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus: impl Into<String>,
        terminal_map: Vec<String>,
        configuration: Configuration,
        p_nom: Vec<f64>,
        q_nom: Vec<f64>,
    ) -> Self {
        Self {
            name: name.into(),
            bus: bus.into(),
            terminal_map,
            configuration,
            p_nom,
            q_nom,
            voltage_model: DistLoadVoltageModel::default(),
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "model", rename_all = "snake_case")]
#[non_exhaustive]
pub enum DistLoadVoltageModel {
    /// Constant power load. `v_nom` is volts per active phase when the source
    /// states it.
    ConstantPower { v_nom: Vec<f64> },
    /// Constant current load. `v_nom` is volts per active phase.
    ConstantCurrent { v_nom: Vec<f64> },
    /// Constant impedance load. `v_nom` is volts per active phase.
    ConstantImpedance { v_nom: Vec<f64> },
    /// ZIP load coefficients by active phase. `v_nom` is volts per active
    /// phase; alpha terms apply to active power and beta terms to reactive
    /// power.
    Zip {
        v_nom: Vec<f64>,
        alpha_z: Vec<f64>,
        alpha_i: Vec<f64>,
        alpha_p: Vec<f64>,
        beta_z: Vec<f64>,
        beta_i: Vec<f64>,
        beta_p: Vec<f64>,
    },
    /// Exponential voltage model by active phase. `v_nom` is volts per active
    /// phase.
    Exponential {
        v_nom: Vec<f64>,
        gamma_p: Vec<f64>,
        gamma_q: Vec<f64>,
    },
    /// ZIP law with low-voltage current interpolation and high-voltage
    /// impedance continuation. See [`Self::power_scale`] for the equations.
    /// Below `v_low_pu` the entire nominal load is constant impedance;
    /// the dropout curve applies only above that threshold.
    BoundedZip {
        v_nom: Vec<f64>,
        alpha_z: Vec<f64>,
        alpha_i: Vec<f64>,
        alpha_p: Vec<f64>,
        beta_z: Vec<f64>,
        beta_i: Vec<f64>,
        beta_p: Vec<f64>,
        v_low_pu: f64,
        v_min_pu: f64,
        v_max_pu: f64,
        cutoff_pu: f64,
    },
    /// Exponential law inside a voltage band, with nominal-impedance
    /// continuation below `v_low_pu`, current interpolation up to `v_min_pu`,
    /// and impedance continuation above `v_max_pu`. The continuations apply
    /// equally to P and Q, independently of their middle-band exponents.
    /// See [`Self::power_scale`] for the equations. Arrays follow active branches.
    BoundedExponential {
        v_nom: Vec<f64>,
        gamma_p: Vec<f64>,
        gamma_q: Vec<f64>,
        v_low_pu: f64,
        v_min_pu: f64,
        v_max_pu: f64,
    },
    /// Constant power between positive voltage bounds, with impedance
    /// continuation outside them and an optional current-magnitude limit.
    /// `v_nom` is volts per active branch. `current_limit_pu` is a multiple
    /// of that branch's nominal apparent power divided by nominal voltage.
    /// P and Q share one scale, preserving power factor. See [`Self::power_scale`].
    BoundedConstantPower {
        v_nom: Vec<f64>,
        v_min_pu: f64,
        v_max_pu: f64,
        current_limit_pu: Option<f64>,
    },
}

impl Default for DistLoadVoltageModel {
    fn default() -> Self {
        Self::ConstantPower { v_nom: Vec::new() }
    }
}

impl DistLoadVoltageModel {
    #[must_use]
    pub fn v_nom(&self) -> &[f64] {
        match self {
            Self::ConstantPower { v_nom }
            | Self::ConstantCurrent { v_nom }
            | Self::ConstantImpedance { v_nom }
            | Self::Zip { v_nom, .. }
            | Self::Exponential { v_nom, .. }
            | Self::BoundedZip { v_nom, .. }
            | Self::BoundedConstantPower { v_nom, .. }
            | Self::BoundedExponential { v_nom, .. } => v_nom,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistGenerator {
    pub name: String,
    pub bus: String,
    pub terminal_map: Vec<String>,
    pub configuration: Configuration,
    /// Setpoint, watts per phase.
    pub p_nom: Vec<f64>,
    pub q_nom: Vec<f64>,
    /// Bounds per phase.
    #[serde(default)]
    pub p_min: Option<Vec<f64>>,
    #[serde(default)]
    pub p_max: Option<Vec<f64>>,
    #[serde(default)]
    pub q_min: Option<Vec<f64>>,
    #[serde(default)]
    pub q_max: Option<Vec<f64>>,
    /// Generation cost, $/kWh per phase conductor, exactly as the source
    /// states it: one entry per phase, or a single entry for a scalar
    /// statement. No OpenDSS equivalent, so it is None until a format
    /// supplies it.
    pub cost: Option<Vec<f64>>,
    /// Per-conductor apparent power and current limits, VA and amps (BMOPF
    /// generator fields, alongside the p/q bounds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s_max: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i_max: Option<Vec<f64>>,
    pub extras: Extras,
}

impl DistGenerator {
    /// Number of power channels in the dispatch or operating limits. An
    /// explicit return conductor has no independent generation cost.
    #[must_use]
    pub fn power_channels(&self) -> usize {
        [&self.p_nom, &self.q_nom]
            .into_iter()
            .chain(
                [&self.p_min, &self.p_max, &self.q_min, &self.q_max]
                    .into_iter()
                    .filter_map(Option::as_ref),
            )
            .map(Vec::len)
            .find(|n| *n != 0)
            .unwrap_or_else(|| {
                if self.configuration == Configuration::SinglePhase {
                    1
                } else {
                    self.terminal_map
                        .iter()
                        .filter(|t| !crate::cim::is_wire_neutral(t))
                        .count()
                        .max(1)
                }
            })
    }

    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus: impl Into<String>,
        terminal_map: Vec<String>,
        configuration: Configuration,
        p_nom: Vec<f64>,
        q_nom: Vec<f64>,
    ) -> Self {
        Self {
            name: name.into(),
            bus: bus.into(),
            terminal_map,
            configuration,
            p_nom,
            q_nom,
            p_min: None,
            p_max: None,
            q_min: None,
            q_max: None,
            cost: None,
            s_max: None,
            i_max: None,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum IbrTopology {
    SinglePhase,
    ThreeLeg,
    FourLeg,
}

impl IbrTopology {
    /// AC connection used to turn inverter terminal ratings into physical coils.
    #[must_use]
    pub const fn configuration(self) -> Configuration {
        match self {
            Self::SinglePhase => Configuration::SinglePhase,
            Self::ThreeLeg => Configuration::Delta,
            Self::FourLeg => Configuration::Wye,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum IbrPrimeMover {
    Pv,
    Battery,
    Generic,
    Statcom,
    Dstatcom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum IbrVoltageAggregation {
    PerPhase,
    Average,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistIbr {
    pub name: String,
    pub bus: String,
    pub terminal_map: Vec<String>,
    pub topology: IbrTopology,
    pub prime_mover: IbrPrimeMover,
    /// Per phase apparent power nameplate ratings, volt amperes.
    pub s_max: Vec<f64>,
    /// Per conductor current limits, amperes.
    #[serde(default)]
    pub i_max: Option<Vec<f64>>,
    /// Available active power, watts.
    pub p_avail: Option<f64>,
    #[serde(default)]
    pub p_min: Option<Vec<f64>>,
    #[serde(default)]
    pub p_max: Option<Vec<f64>>,
    #[serde(default)]
    pub q_min: Option<Vec<f64>>,
    #[serde(default)]
    pub q_max: Option<Vec<f64>>,
    pub control_profile: Option<String>,
    pub voltage_aggregation: Option<IbrVoltageAggregation>,
    pub extras: Extras,
}

impl DistIbr {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus: impl Into<String>,
        terminal_map: Vec<String>,
        topology: IbrTopology,
        prime_mover: IbrPrimeMover,
        s_max: Vec<f64>,
    ) -> Self {
        Self {
            name: name.into(),
            bus: bus.into(),
            terminal_map,
            topology,
            prime_mover,
            s_max,
            i_max: None,
            p_avail: None,
            p_min: None,
            p_max: None,
            q_min: None,
            q_max: None,
            control_profile: None,
            voltage_aggregation: None,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ControlVoltageReference {
    PnPerPhase,
    PpPerPhase,
    PpAveraged,
    PgAveraged,
    PnAveraged,
    PgPerPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ReactivePowerUnit {
    VaFraction,
    Var,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ActivePowerUnit {
    VaFraction,
    W,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ReactivePowerReference {
    VarMax,
    VarAvailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ActivePowerReference {
    PAvailable,
    PMax,
    SMax,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct PowerFactorControl {
    pub pf: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct VoltVarControl {
    pub voltage_reference: Option<ControlVoltageReference>,
    pub breakpoints: Vec<f64>,
    pub q_limits: Vec<f64>,
    pub q_unit: Option<ReactivePowerUnit>,
    pub q_ref: Option<ReactivePowerReference>,
    pub p_min_for_q: Option<f64>,
    pub p_min_for_q_max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct VoltWattControl {
    pub voltage_reference: Option<ControlVoltageReference>,
    pub breakpoints: Vec<f64>,
    pub p_limits: Vec<f64>,
    pub p_unit: Option<ActivePowerUnit>,
    pub p_ref: Option<ActivePowerReference>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistControlProfile {
    pub name: String,
    pub power_factor: Option<PowerFactorControl>,
    pub volt_var: Option<VoltVarControl>,
    pub volt_watt: Option<VoltWattControl>,
    pub extras: Extras,
}

impl DistControlProfile {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            power_factor: None,
            volt_var: None,
            volt_watt: None,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistShunt {
    pub name: String,
    pub bus: String,
    pub terminal_map: Vec<String>,
    /// Total siemens in conductor order.
    pub g: ConductorMatrix,
    pub b: ConductorMatrix,
    pub extras: Extras,
}

impl DistShunt {
    /// Positive- and zero-sequence (G, B) for a transposed three-phase shunt.
    /// Both matrices must have equal self entries and equal mutual entries.
    #[must_use]
    pub fn sequence_admittances(&self) -> Option<[(f64, f64); 2]> {
        fn sequence(matrix: &ConductorMatrix) -> Option<(f64, f64)> {
            if matrix.len() != 3 || matrix.iter().any(|row| row.len() != 3) {
                return None;
            }
            let own = matrix[0][0];
            let mutual = matrix[0][1];
            if !matrix.iter().enumerate().all(|(i, row)| {
                row.iter()
                    .enumerate()
                    .all(|(j, &v)| v.total_cmp(&(if i == j { own } else { mutual })).is_eq())
            }) {
                return None;
            }
            Some((own - mutual, own + 2.0 * mutual))
        }
        let (g1, g0) = sequence(&self.g)?;
        let (b1, b0) = sequence(&self.b)?;
        Some([(g1, b1), (g0, b0)])
    }

    #[must_use]
    pub fn new(
        name: impl Into<String>,
        bus: impl Into<String>,
        terminal_map: Vec<String>,
        g: ConductorMatrix,
        b: ConductorMatrix,
    ) -> Self {
        Self {
            name: name.into(),
            bus: bus.into(),
            terminal_map,
            g,
            b,
            extras: Extras::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DistWindingConn {
    Wye,
    Delta,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistWinding {
    pub bus: String,
    pub terminal_map: Vec<String>,
    pub conn: DistWindingConn,
    /// Rated winding voltage, volts (line to line for 2 and 3 phase).
    pub v_ref: f64,
    /// Volt amperes.
    pub s_rating: f64,
    /// Winding resistance, percent of the winding base.
    pub r_pct: f64,
    pub tap: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r_neutral: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_neutral: Option<f64>,
}

impl DistWinding {
    #[must_use]
    pub fn new(
        bus: impl Into<String>,
        terminal_map: Vec<String>,
        conn: DistWindingConn,
        v_ref: f64,
        s_rating: f64,
    ) -> Self {
        Self {
            bus: bus.into(),
            terminal_map,
            conn,
            v_ref,
            s_rating,
            r_pct: 0.0,
            tap: 1.0,
            r_neutral: None,
            x_neutral: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DistTransformer {
    pub name: String,
    pub windings: Vec<DistWinding>,
    /// Short circuit reactances between winding pairs, percent:
    /// Upper-triangular order `12, 13, ..., 1n, 23, ..., (n-1)n`,
    /// on winding 1's power base, matching OpenDSS `Xscarray`.
    pub xsc_pct: Vec<f64>,
    pub phases: usize,
    pub extras: Extras,
}

impl DistTransformer {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        windings: Vec<DistWinding>,
        xsc_pct: Vec<f64>,
        phases: usize,
    ) -> Self {
        Self {
            name: name.into(),
            windings,
            xsc_pct,
            phases,
            extras: Extras::new(),
        }
    }
}

mod voltage_source;
pub use voltage_source::VoltageSource;

/// An object the reader recognized but does not type: preserved by class,
/// name, and raw property text so conversions can warn precisely.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct UntypedObject {
    pub class: String,
    pub name: String,
    pub props: Vec<(Option<String>, String)>,
}

impl UntypedObject {
    #[must_use]
    pub fn new(
        class: impl Into<String>,
        name: impl Into<String>,
        props: Vec<(Option<String>, String)>,
    ) -> Self {
        Self {
            class: class.into(),
            name: name.into(),
            props,
        }
    }
}

/// A multiconductor distribution network: an immutable cheap to clone owning
/// handle over private shared tables.
///
/// Cloning the handle bumps one reference count and clones no table
/// allocation. Reads go through the per field accessors; the `*_mut`
/// accessors copy the shared tables once on first write to a shared handle
/// (copy on write), so no other handle ever observes a mutation. Per element
/// (`"class.name"` key), the tables also record which fields the reader
/// materialized from a format default rather than the source text. The
/// original source text for the byte exact echo tier is not carried here; it
/// lives on the [`PioModule`](powerio_core::PioModule) a parse returns,
/// alongside this network.
#[derive(Clone)]
pub struct MulticonductorNetwork {
    tables: std::sync::Arc<MulticonductorNetworkTables>,
    /// Bus positions by name for [`MulticonductorNetwork::bus`], derived
    /// from `tables` on demand and shared by the handles that share them.
    bus_index: std::sync::Arc<bus_index::BusIndex>,
}

// The derived text of the tables alone: the index is derived data.
#[allow(clippy::missing_fields_in_debug)]
impl std::fmt::Debug for MulticonductorNetwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MulticonductorNetwork")
            .field("tables", &self.tables)
            .finish()
    }
}

impl MulticonductorNetwork {
    pub(crate) fn from_tables(tables: MulticonductorNetworkTables) -> Self {
        Self {
            tables: std::sync::Arc::new(tables),
            bus_index: std::sync::Arc::default(),
        }
    }

    /// The one mutation door: copies the shared tables on first write to a
    /// shared handle, so no other handle observes the change. This handle
    /// leaves here with an empty bus index no other handle holds, before the
    /// caller can change a bus; a handle that shared the old index keeps it
    /// with the tables it was built from. Handles share an index only by
    /// `Clone`, which shares the tables with it.
    pub(crate) fn tables_mut(&mut self) -> &mut MulticonductorNetworkTables {
        match std::sync::Arc::get_mut(&mut self.bus_index) {
            Some(index) => index.clear(),
            None => self.bus_index = std::sync::Arc::default(),
        }
        std::sync::Arc::make_mut(&mut self.tables)
    }
}

/// A multiconductor distribution network.
///
/// `source` retains the original text for the byte exact echo tier;
/// `defaulted` records, per element (`"class.name"` key), the fields the
/// reader materialized from format defaults rather than the source text.
// The one owned table store behind the `MulticonductorNetwork` handle.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "MulticonductorNetwork"))]
#[serde(remote = "Self")]
pub(crate) struct MulticonductorNetworkTables {
    pub name: Option<String>,
    /// Hz.
    pub base_frequency: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geo: Option<DistGeoMeta>,
    /// Component geography uses a distinct stored network wrapper. The legacy
    /// network body and its schema remain unchanged when this table is empty.
    #[serde(skip)]
    pub component_locations: Vec<crate::DistComponentLocation>,
    pub buses: Vec<DistBus>,
    #[serde(rename = "linecodes")]
    pub line_codes: Vec<DistLineCode>,
    pub lines: Vec<DistLine>,
    pub switches: Vec<DistSwitch>,
    pub transformers: Vec<DistTransformer>,
    pub loads: Vec<DistLoad>,
    pub generators: Vec<DistGenerator>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ibrs: Vec<DistIbr>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub control_profiles: Vec<DistControlProfile>,
    pub shunts: Vec<DistShunt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capacitors: Vec<DistCapacitor>,
    /// BMOPF allows exactly one; the model allows any number and the BMOPF
    /// writer warns beyond the first.
    pub sources: Vec<VoltageSource>,
    #[serde(rename = "untyped")]
    pub untyped_objects: Vec<UntypedObject>,
    /// Source commands and options the typed model does not interpret
    /// (`solve`, `set mode=...`), in order, as (verb, args).
    pub commands: Vec<(String, String)>,
    pub options: Vec<(String, String)>,
    /// Per-element record of which fields were materialized from a format
    /// default. Skipped in the `.pio.json` payload: the field holds
    /// `&'static str` (no `Deserialize`), and these defaulted fields belong in
    /// the module source map with `mapping_kind = defaulted`, not in the
    /// network value. See
    /// <https://eigenergy.github.io/powerio/guide/pio-json-schema.html>.
    #[serde(skip)]
    pub defaulted: BTreeMap<String, Vec<&'static str>>,
    pub source_format: Option<DistSourceFormat>,
    pub extras: Extras,
}

// `remote = "Self"` turns the derived serde impls into inherent functions;
// routing them through `powerio_core::nonfinite` spells a nonfinite float as
// `"Infinity"`/`"-Infinity"`/`"NaN"` on every JSON route, the same convention
// as the balanced model.
impl serde::Serialize for MulticonductorNetwork {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        located_network::serialize(self, serializer)
    }
}

impl<'de> serde::Deserialize<'de> for MulticonductorNetwork {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        located_network::deserialize(deserializer)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for MulticonductorNetwork {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        <MulticonductorNetworkTables as schemars::JsonSchema>::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        <MulticonductorNetworkTables as schemars::JsonSchema>::schema_id()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        located_network::json_schema(generator)
    }
}

macro_rules! dist_table_accessors {
    ($($field:ident, $field_mut:ident: $ty:ty;)+) => {
        impl MulticonductorNetwork {
            $(
                #[must_use]
                pub fn $field(&self) -> &$ty {
                    &self.tables.$field
                }

                /// Mutable access to the same table; a shared handle copies
                /// its tables once here, so no other handle observes the
                /// change.
                #[must_use]
                pub fn $field_mut(&mut self) -> &mut $ty {
                    &mut self.tables_mut().$field
                }
            )+
        }
    };
}

dist_table_accessors! {
    name, name_mut: Option<String>;
    geo, geo_mut: Option<DistGeoMeta>;
    component_locations, component_locations_mut: Vec<crate::DistComponentLocation>;
    buses, buses_mut: Vec<DistBus>;
    line_codes, line_codes_mut: Vec<DistLineCode>;
    lines, lines_mut: Vec<DistLine>;
    switches, switches_mut: Vec<DistSwitch>;
    transformers, transformers_mut: Vec<DistTransformer>;
    loads, loads_mut: Vec<DistLoad>;
    generators, generators_mut: Vec<DistGenerator>;
    ibrs, ibrs_mut: Vec<DistIbr>;
    control_profiles, control_profiles_mut: Vec<DistControlProfile>;
    shunts, shunts_mut: Vec<DistShunt>;
    capacitors, capacitors_mut: Vec<DistCapacitor>;
    sources, sources_mut: Vec<VoltageSource>;
    untyped_objects, untyped_objects_mut: Vec<UntypedObject>;
    commands, commands_mut: Vec<(String, String)>;
    options, options_mut: Vec<(String, String)>;
    defaulted, defaulted_mut: BTreeMap<String, Vec<&'static str>>;
    source_format, source_format_mut: Option<DistSourceFormat>;
    extras, extras_mut: Extras;
}

impl MulticonductorNetwork {
    /// The network's terminal conventions, which [`calc_terminal_role`]
    /// reads: the BMOPF `terminal_conventions` its source stated (the
    /// `bmopf_terminal_conventions` extra), else, for a network read from
    /// distribution CIM or MG-RAVENS, the CIM wire convention those readers
    /// state (`4`, `n` or `N` is the neutral on every bus, so a single phase
    /// bus `[1, 4]` has a neutral); `None` otherwise.
    #[must_use]
    pub fn terminal_conventions(&self) -> Option<&serde_json::Value> {
        self.tables
            .extras
            .get("bmopf_terminal_conventions")
            .or_else(|| match self.tables.source_format {
                Some(DistSourceFormat::CimDist | DistSourceFormat::RavensJson) => {
                    Some(crate::cim::wire_conventions())
                }
                _ => None,
            })
    }

    /// Hz.
    #[must_use]
    pub fn base_frequency(&self) -> f64 {
        self.tables.base_frequency
    }

    #[must_use]
    pub fn base_frequency_mut(&mut self) -> &mut f64 {
        &mut self.tables_mut().base_frequency
    }

    /// The key under which this network's source identifies an element by
    /// name: ASCII lowercase for an OpenDSS source, whose names are case
    /// insensitive, the name itself otherwise. Readiness and every name
    /// lookup over the tables (a line's linecode, say) compare these keys.
    #[must_use]
    pub fn identifier_key(&self, name: &str) -> String {
        if self.tables.source_format == Some(crate::model::DistSourceFormat::Dss) {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        }
    }
}

impl Default for MulticonductorNetwork {
    fn default() -> Self {
        MulticonductorNetwork::from_tables(MulticonductorNetworkTables::default())
    }
}

impl Default for MulticonductorNetworkTables {
    /// An empty network at the OpenDSS default frequency. A derived 0 Hz
    /// default would put NaN into every capacitance the dss writer converts
    /// through omega.
    fn default() -> Self {
        MulticonductorNetworkTables {
            name: None,
            base_frequency: crate::dss::defaults::BASE_FREQUENCY,
            geo: None,
            component_locations: Vec::new(),
            buses: Vec::new(),
            line_codes: Vec::new(),
            lines: Vec::new(),
            switches: Vec::new(),
            transformers: Vec::new(),
            loads: Vec::new(),
            generators: Vec::new(),
            ibrs: Vec::new(),
            control_profiles: Vec::new(),
            shunts: Vec::new(),
            capacitors: Vec::new(),
            sources: Vec::new(),
            untyped_objects: Vec::new(),
            commands: Vec::new(),
            options: Vec::new(),
            defaulted: BTreeMap::new(),
            source_format: None,
            extras: Extras::new(),
        }
    }
}

impl MulticonductorNetwork {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        MulticonductorNetwork::from_tables(MulticonductorNetworkTables {
            name: Some(name.into()),
            ..MulticonductorNetworkTables::default()
        })
    }

    /// Case insensitive, matching the source formats' name semantics.
    pub fn bus(&self, id: &str) -> Option<&DistBus> {
        self.bus_index.find(self.buses(), id)
    }

    /// Case insensitive, matching the source formats' name semantics.
    pub fn linecode(&self, name: &str) -> Option<&DistLineCode> {
        self.line_codes()
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// Susceptance converts to a dss `cmatrix` at the network frequency, so a
/// 50 Hz feeder read at the 60 Hz default loses a fifth of its line charging,
/// and a stated 60 Hz is indistinguishable from a defaulted one downstream.
/// Only a network carrying susceptance can lose anything, so a document that
/// states no frequency and no charging stays quiet.
pub(crate) fn warn_defaulted_frequency(
    net: &MulticonductorNetwork,
    field: &str,
    diags: &mut crate::collect::Diagnostics,
) {
    let charging = net.line_codes().iter().any(|c| {
        [&c.b_from, &c.b_to]
            .iter()
            .flat_map(|m| m.iter())
            .flatten()
            .any(|v| v.is_finite() && v.abs() > 0.0)
    });
    if charging {
        diags.push(
            &crate::diagnostics::codes::READ_MULTICONDUCTOR_VALUE_DEFAULTED,
            format!(
                "document states no {field} and carries line susceptance; read at {} Hz",
                net.base_frequency()
            ),
        );
    }
}

/// Push a warning for every dangling or empty cross-reference. Bus and
/// linecode references are bare strings, a reader leaves an empty string
/// where the field is missing, and the graph projection synthesizes a
/// phantom bus for any unresolved id (the empty string included) — so a
/// typo or an absent field would otherwise parse cleanly into a
/// topologically wrong network. Comparison is ASCII case insensitive,
/// matching [`MulticonductorNetwork::bus`] and [`MulticonductorNetwork::linecode`].
/// The unresolved bus and linecode references of a network, as one message
/// per finding: the same walk the reader's warning pass runs, exposed so a
/// decoder can refuse a document whose network fails it.
#[must_use]
pub fn find_unresolved_references(net: &MulticonductorNetwork) -> Vec<String> {
    let mut diags = crate::collect::Diagnostics::new();
    warn_unresolved_references(net, &mut diags);
    diags
        .into_records()
        .into_iter()
        .map(|record| record.message().to_owned())
        .collect()
}

pub(crate) fn warn_unresolved_references(
    net: &MulticonductorNetwork,
    diags: &mut crate::collect::Diagnostics,
) {
    use std::collections::BTreeSet;
    let buses: BTreeSet<String> = net
        .buses()
        .iter()
        .map(|b| b.id.to_ascii_lowercase())
        .collect();
    let linecodes: BTreeSet<String> = net
        .line_codes()
        .iter()
        .map(|c| c.name.to_ascii_lowercase())
        .collect();
    let mut warnings = Vec::new();
    {
        let mut bus = |what: &str, field: &str, id: &str| {
            if id.is_empty() {
                warnings.push(format!("{what}: `{field}` reference is empty or missing"));
            } else if !buses.contains(&id.to_ascii_lowercase()) {
                warnings.push(format!("{what}: references undefined bus `{id}`"));
            }
        };
        for l in net.lines() {
            let what = format!("line {}", l.name);
            bus(&what, "bus_from", &l.bus_from);
            bus(&what, "bus_to", &l.bus_to);
        }
        for sw in net.switches() {
            let what = format!("switch {}", sw.name);
            bus(&what, "bus_from", &sw.bus_from);
            bus(&what, "bus_to", &sw.bus_to);
        }
        for t in net.transformers() {
            let what = format!("transformer {}", t.name);
            for w in &t.windings {
                bus(&what, "bus", &w.bus);
            }
        }
        for (what, id) in std::iter::empty()
            .chain(
                net.loads()
                    .iter()
                    .map(|x| (format!("load {}", x.name), &x.bus)),
            )
            .chain(
                net.generators()
                    .iter()
                    .map(|x| (format!("generator {}", x.name), &x.bus)),
            )
            .chain(
                net.shunts()
                    .iter()
                    .map(|x| (format!("shunt {}", x.name), &x.bus)),
            )
            .chain(
                net.capacitors()
                    .iter()
                    .map(|x| (format!("capacitor {}", x.name), &x.bus)),
            )
            .chain(
                net.ibrs()
                    .iter()
                    .map(|x| (format!("ibr {}", x.name), &x.bus)),
            )
            .chain(
                net.sources()
                    .iter()
                    .map(|x| (format!("voltage_source {}", x.name), &x.bus)),
            )
        {
            bus(&what, "bus", id);
        }
    }
    for l in net.lines() {
        if l.linecode.is_empty() {
            warnings.push(format!(
                "line {}: `linecode` reference is empty or missing",
                l.name
            ));
        } else if !linecodes.contains(&l.linecode.to_ascii_lowercase()) {
            warnings.push(format!(
                "line {}: references undefined linecode `{}`",
                l.name, l.linecode
            ));
        }
    }
    for message in warnings {
        diags.push(
            &crate::diagnostics::codes::VALIDATE_MULTICONDUCTOR_REFERENCE_UNDEFINED,
            message,
        );
    }
}

fn zero_mat(n: usize) -> ConductorMatrix {
    vec![vec![0.0; n]; n]
}

fn matrix_extent(m: &ConductorMatrix) -> usize {
    m.iter().map(Vec::len).fold(m.len(), usize::max)
}

/// The two phase conductors of a line to line regulating winding: exactly
/// two terminals, both named 1..=3, distinct, in terminal map order.
pub(crate) fn winding_phase_pair(winding: &DistWinding) -> Option<(u8, u8)> {
    let [first, second] = winding.terminal_map.as_slice() else {
        return None;
    };
    let phase = |term: &String| term.parse::<u8>().ok().filter(|n| (1..=3).contains(n));
    match (phase(first), phase(second)) {
        (Some(lead), Some(lag)) if lead != lag => Some((lead, lag)),
        _ => None,
    }
}

/// The GridLAB-D open delta connection two ordered line to line phase pairs
/// spell (the naming the BMOPFTools schema extension uses), and whether the
/// legs arrived in the swapped order. Any other orientation is `None`.
pub(crate) fn open_delta_connection(a: (u8, u8), b: (u8, u8)) -> Option<(&'static str, bool)> {
    match (a, b) {
        ((1, 2), (2, 3)) => Some(("ABBC", false)),
        ((2, 3), (1, 2)) => Some(("ABBC", true)),
        ((2, 3), (1, 3)) => Some(("BCAC", false)),
        ((1, 3), (2, 3)) => Some(("BCAC", true)),
        ((3, 1), (2, 1)) => Some(("CABA", false)),
        ((2, 1), (3, 1)) => Some(("CABA", true)),
        _ => None,
    }
}

/// Whether two single phase regulator legs are electrically identical, so
/// one BMOPF `open_delta_regulator` object (which states one per regulator
/// impedance and rating) can carry both without collapsing anything.
pub(crate) fn open_delta_pairable(a: &DistTransformer, b: &DistTransformer) -> bool {
    let ([a0, a1], [b0, b1]) = (a.windings.as_slice(), b.windings.as_slice()) else {
        return false;
    };
    let eq = |x: f64, y: f64| x.to_bits() == y.to_bits();
    eq(a0.v_ref, b0.v_ref)
        && eq(a1.v_ref, b1.v_ref)
        && eq(a0.s_rating, b0.s_rating)
        && eq(a1.s_rating, b1.s_rating)
        && eq(a0.r_pct, b0.r_pct)
        && eq(a1.r_pct, b1.r_pct)
        && a.xsc_pct.len() == b.xsc_pct.len()
        && a.xsc_pct.iter().zip(&b.xsc_pct).all(|(x, y)| eq(*x, *y))
        && ["%noloadloss", "%imag", "g_no_load", "b_no_load"]
            .iter()
            .all(|k| a.extras.get(*k) == b.extras.get(*k))
}

/// Upper triangular `(i, j)` winding index pairs for `n` windings, the order
/// short circuit test pairs (`x_sc`/`xsc_pct`) are keyed by.
pub(crate) fn pair_keys(n: usize) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            pairs.push((i, j));
        }
    }
    pairs
}

/// OpenDSS no-load percentages for an explicit winding-2 terminal-coil shunt.
/// Other winding locations cannot use the OpenDSS exciting-branch parameters.
pub(crate) fn transformer_no_load_percentages(t: &DistTransformer) -> Option<(f64, f64)> {
    let shunt = t.extras.get("no_load_shunt")?;
    if shunt.get("winding")?.as_u64()? != 2 {
        return None;
    }
    let g = shunt.get("g")?.as_f64()?;
    let b = shunt.get("b")?.as_f64()?;
    let voltage = crate::transformer::calc_coil_voltage(t, 1) * t.windings.get(1)?.tap;
    let rating = t.windings.first()?.s_rating;
    if !voltage.is_finite()
        || voltage <= 0.0
        || !rating.is_finite()
        || rating <= 0.0
        || g < 0.0
        || b > 0.0
    {
        return None;
    }
    let scale = 100.0
        * t.phases.max(1) as f64
        * powerio_core::electrical::calc_impedance_base(voltage, rating)?;
    Some((g * scale, -b * scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_roles_follow_the_conventions_or_the_spellings() {
        let four = ["1", "2", "3", "4"];
        assert_eq!(calc_terminal_role(&four, "4", None), TerminalRole::Neutral);
        assert_eq!(
            calc_terminal_role(&["1", "4"], "4", None),
            TerminalRole::Phase
        );
        assert_eq!(
            calc_terminal_role(&["a", "N"], "N", None),
            TerminalRole::Neutral
        );
        assert_eq!(calc_terminal_role(&["1"], "0", None), TerminalRole::Earth);
        let conventions = serde_json::json!({"neutral": ["x"], "earth": ["g"]});
        let names = ["1", "x", "g", "n"];
        let role = |t| calc_terminal_role(&names, t, Some(&conventions));
        assert_eq!(role("x"), TerminalRole::Neutral);
        assert_eq!(role("g"), TerminalRole::Earth);
        assert_eq!(role("n"), TerminalRole::Phase);
        let bus = DistBus::new("b", names.iter().map(|t| (*t).to_owned()).collect());
        assert_eq!(bus.phase_indices(Some(&conventions)), vec![0, 3]);
        assert_eq!(bus.neutral_indices(Some(&conventions)), vec![1]);
        assert_eq!(bus.neutral_indices(None), vec![3]);
    }

    #[test]
    fn multiconductor_json_uses_only_final_nonfinite_spellings() {
        let mut network = MulticonductorNetwork::named("strict-ir");
        let mut code = DistLineCode::new("lc", vec![vec![0.1]], vec![vec![0.2]]);
        code.i_max = Some(vec![f64::INFINITY]);
        network.line_codes_mut().push(code);

        let text = serde_json::to_string(&network).unwrap();
        assert!(text.contains(r#""i_max":["Infinity"]"#), "{text}");

        let invalid = text.replace(r#""i_max":["Infinity"]"#, r#""i_max":[null]"#);
        let error = serde_json::from_str::<MulticonductorNetwork>(&invalid).unwrap_err();
        assert!(error.to_string().contains("cannot be null"), "{error}");
    }
}

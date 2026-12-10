//! The water distribution network model.
//!
//! Values are kept in the units the source states (see [`FlowUnits`]), so a
//! canonical EPANET write reproduces every stated number exactly. Solvers read
//! the SI view built by [`crate::hydraulics`], never these tables directly.

use serde::{Deserialize, Serialize};

/// The EPANET flow unit. It also fixes the unit system of every other
/// quantity: the US customary flow units imply feet, inches, and psi; the
/// metric ones imply metres, millimetres, and metres of head.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum FlowUnits {
    /// Cubic feet per second.
    Cfs,
    /// US gallons per minute (the EPANET default).
    #[default]
    Gpm,
    /// Million US gallons per day.
    Mgd,
    /// Million imperial gallons per day.
    Imgd,
    /// Acre-feet per day.
    Afd,
    /// Litres per second.
    Lps,
    /// Litres per minute.
    Lpm,
    /// Megalitres per day.
    Mld,
    /// Cubic metres per hour.
    Cmh,
    /// Cubic metres per day.
    Cmd,
    /// Cubic metres per second (EPANET 2.3).
    Cms,
}

impl FlowUnits {
    /// The EPANET keyword.
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Cfs => "CFS",
            Self::Gpm => "GPM",
            Self::Mgd => "MGD",
            Self::Imgd => "IMGD",
            Self::Afd => "AFD",
            Self::Lps => "LPS",
            Self::Lpm => "LPM",
            Self::Mld => "MLD",
            Self::Cmh => "CMH",
            Self::Cmd => "CMD",
            Self::Cms => "CMS",
        }
    }

    /// Parse an EPANET keyword, ignoring case.
    #[must_use]
    pub fn from_keyword(word: &str) -> Option<Self> {
        const ALL: [FlowUnits; 11] = [
            FlowUnits::Cfs,
            FlowUnits::Gpm,
            FlowUnits::Mgd,
            FlowUnits::Imgd,
            FlowUnits::Afd,
            FlowUnits::Lps,
            FlowUnits::Lpm,
            FlowUnits::Mld,
            FlowUnits::Cmh,
            FlowUnits::Cmd,
            FlowUnits::Cms,
        ];
        ALL.into_iter()
            .find(|unit| unit.keyword().eq_ignore_ascii_case(word))
    }

    /// Whether the unit system is US customary.
    #[must_use]
    pub const fn is_us_customary(self) -> bool {
        matches!(
            self,
            Self::Cfs | Self::Gpm | Self::Mgd | Self::Imgd | Self::Afd
        )
    }

    /// Cubic metres per second in one unit of this flow.
    #[must_use]
    pub const fn to_m3_per_s(self) -> f64 {
        // 1 US gal = 3.785411784 L, 1 imperial gal = 4.54609 L,
        // 1 ft = 0.3048 m, 1 acre-foot = 1233.48183754752 m³.
        match self {
            Self::Cfs => 0.028_316_846_592,
            Self::Gpm => 0.003_785_411_784 / 60.0,
            Self::Mgd => 3_785.411_784 / 86_400.0,
            Self::Imgd => 4_546.09 / 86_400.0,
            Self::Afd => 1_233.481_837_547_52 / 86_400.0,
            Self::Lps => 1.0e-3,
            Self::Lpm => 1.0e-3 / 60.0,
            Self::Mld => 1_000.0 / 86_400.0,
            Self::Cmh => 1.0 / 3_600.0,
            Self::Cmd => 1.0 / 86_400.0,
            Self::Cms => 1.0,
        }
    }

    /// Metres in one unit of length, elevation, or head.
    #[must_use]
    pub const fn length_to_m(self) -> f64 {
        if self.is_us_customary() { 0.3048 } else { 1.0 }
    }

    /// Metres in one unit of pipe or valve diameter (inches or millimetres).
    #[must_use]
    pub const fn diameter_to_m(self) -> f64 {
        if self.is_us_customary() {
            0.0254
        } else {
            1.0e-3
        }
    }

    /// Metres in one unit of Darcy-Weisbach roughness (millifeet or
    /// millimetres).
    #[must_use]
    pub const fn roughness_to_m(self) -> f64 {
        if self.is_us_customary() {
            0.3048e-3
        } else {
            1.0e-3
        }
    }

    /// Metres of water in one unit of pressure (psi or metres), for a
    /// fluid of specific gravity one; divide by the specific gravity for
    /// another fluid, as EPANET does.
    #[must_use]
    pub const fn pressure_to_m(self) -> f64 {
        // EPANET's own constants (0.4333 psi per foot of water, 0.3048 m per
        // foot), so converted settings match its results exactly; the
        // physical value (6894.757 Pa per psi over 9806.65 Pa per metre) is
        // 0.70307, 0.05 % lower.
        if self.is_us_customary() {
            0.3048 / 0.4333
        } else {
            1.0
        }
    }
}

/// The pipe head loss formula.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum HeadlossFormula {
    /// Hazen-Williams, flow exponent 1.852 (the EPANET default).
    #[default]
    HazenWilliams,
    /// Darcy-Weisbach, flow exponent 2 with a flow dependent friction factor.
    DarcyWeisbach,
    /// Chezy-Manning, flow exponent 2.
    ChezyManning,
}

impl HeadlossFormula {
    /// The EPANET keyword.
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::HazenWilliams => "H-W",
            Self::DarcyWeisbach => "D-W",
            Self::ChezyManning => "C-M",
        }
    }

    /// Parse an EPANET keyword, ignoring case.
    #[must_use]
    pub fn from_keyword(word: &str) -> Option<Self> {
        match word.to_ascii_uppercase().as_str() {
            "H-W" => Some(Self::HazenWilliams),
            "D-W" => Some(Self::DarcyWeisbach),
            "C-M" => Some(Self::ChezyManning),
            _ => None,
        }
    }

    /// The pipe flow exponent α in `Δh = r q|q|^(α-1)`.
    #[must_use]
    pub const fn flow_exponent(self) -> f64 {
        match self {
            Self::HazenWilliams => 1.852,
            Self::DarcyWeisbach | Self::ChezyManning => 2.0,
        }
    }
}

/// One demand on a junction: a base flow scaled by a pattern.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Demand {
    /// Base demand in flow units.
    pub base: f64,
    /// The pattern scaling it; `None` uses the network's default pattern.
    pub pattern: Option<String>,
    /// The demand category label.
    pub category: Option<String>,
}

/// A junction: a node with an elevation and demands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Junction {
    pub id: String,
    /// Elevation in length units.
    pub elevation: f64,
    /// The demands, in the order stated. A junction with entries in
    /// `[DEMANDS]` carries those; otherwise the one demand on its
    /// `[JUNCTIONS]` line (none when that line states no demand).
    pub demands: Vec<Demand>,
    /// Emitter coefficient in flow units per `pressure^exponent`.
    pub emitter_coefficient: Option<f64>,
}

/// A reservoir: a node with a fixed head, optionally scaled by a pattern.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Reservoir {
    pub id: String,
    /// Total head in length units.
    pub head: f64,
    pub head_pattern: Option<String>,
}

/// A cylindrical (or volume curve) storage tank.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Tank {
    pub id: String,
    /// Bottom elevation in length units.
    pub elevation: f64,
    /// Initial water level above the bottom, in length units.
    pub initial_level: f64,
    pub min_level: f64,
    pub max_level: f64,
    /// Diameter in length units (feet or metres, not inches or millimetres).
    pub diameter: f64,
    /// Minimum volume in cubic length units.
    pub min_volume: f64,
    pub volume_curve: Option<String>,
    /// The EPANET 2.2 overflow flag, as stated.
    pub overflow: Option<bool>,
}

/// The initial or fixed status of a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum LinkStatus {
    Open,
    Closed,
    /// A pipe that admits flow only from its start node to its end node.
    CheckValve,
}

impl LinkStatus {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::CheckValve => "CV",
        }
    }

    #[must_use]
    pub fn from_keyword(word: &str) -> Option<Self> {
        match word.to_ascii_uppercase().as_str() {
            "OPEN" => Some(Self::Open),
            "CLOSED" => Some(Self::Closed),
            "CV" => Some(Self::CheckValve),
            _ => None,
        }
    }
}

/// A pipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Pipe {
    pub id: String,
    pub node1: String,
    pub node2: String,
    /// Length in length units.
    pub length: f64,
    /// Diameter in inches or millimetres.
    pub diameter: f64,
    /// Hazen-Williams C, Darcy-Weisbach ε (millifeet or mm), or Manning n.
    pub roughness: f64,
    /// Minor loss coefficient K.
    pub minor_loss: f64,
    pub status: LinkStatus,
}

/// How a pump sets its head.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum PumpCharacteristic {
    /// A head curve, by curve ID.
    HeadCurve(String),
    /// Constant power, in horsepower or kilowatts.
    Power(f64),
}

/// A pump.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Pump {
    pub id: String,
    pub node1: String,
    pub node2: String,
    pub characteristic: PumpCharacteristic,
    /// Relative speed setting, when stated.
    pub speed: Option<f64>,
    pub speed_pattern: Option<String>,
}

/// The kind of a control valve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum ValveKind {
    /// Pressure reducing: holds downstream pressure at its setting.
    Prv,
    /// Pressure sustaining: holds upstream pressure at its setting.
    Psv,
    /// Pressure breaker: forces a pressure drop equal to its setting.
    Pbv,
    /// Flow control: limits flow to its setting.
    Fcv,
    /// Throttle control: its setting is a minor loss coefficient.
    Tcv,
    /// General purpose: its setting names a head loss curve.
    Gpv,
}

impl ValveKind {
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Prv => "PRV",
            Self::Psv => "PSV",
            Self::Pbv => "PBV",
            Self::Fcv => "FCV",
            Self::Tcv => "TCV",
            Self::Gpv => "GPV",
        }
    }

    #[must_use]
    pub fn from_keyword(word: &str) -> Option<Self> {
        match word.to_ascii_uppercase().as_str() {
            "PRV" => Some(Self::Prv),
            "PSV" => Some(Self::Psv),
            "PBV" => Some(Self::Pbv),
            "FCV" => Some(Self::Fcv),
            "TCV" => Some(Self::Tcv),
            "GPV" => Some(Self::Gpv),
            _ => None,
        }
    }
}

/// A valve setting: a number, or a curve ID for a general purpose valve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum ValveSetting {
    Value(f64),
    Curve(String),
}

/// A control valve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Valve {
    pub id: String,
    pub node1: String,
    pub node2: String,
    /// Diameter in inches or millimetres.
    pub diameter: f64,
    pub kind: ValveKind,
    pub setting: ValveSetting,
    pub minor_loss: f64,
}

/// A time pattern of multipliers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Pattern {
    pub id: String,
    pub multipliers: Vec<f64>,
}

/// A data curve of `(x, y)` points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Curve {
    pub id: String,
    /// The EPANET 2.2 curve type keyword (`PUMP`, `EFFICIENCY`, `VOLUME`,
    /// `HEADLOSS`), when a `[CURVES]` line states one.
    pub kind: Option<String>,
    pub points: Vec<(f64, f64)>,
}

/// An initial status or setting override from `[STATUS]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum StatusOverride {
    Status(LinkStatus),
    /// A pump speed or valve setting.
    Setting(f64),
}

/// The hydraulic options that change how the network is interpreted.
/// Every `[OPTIONS]` line, including these, is also kept verbatim in
/// [`WaterNetwork::options_raw`] for a lossless write.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct HydraulicOptions {
    pub flow_units: FlowUnits,
    pub headloss: HeadlossFormula,
    /// Specific gravity relative to water at 4 °C.
    pub specific_gravity: f64,
    /// Kinematic viscosity relative to water at 20 °C.
    pub viscosity: f64,
    /// The pattern applied to demands that name none.
    pub default_pattern: Option<String>,
    pub demand_multiplier: f64,
    pub emitter_exponent: f64,
    /// `TRIALS`: EPANET's iteration limit per hydraulic solve.
    pub trials: u32,
    /// `ACCURACY`: EPANET's convergence limit on the relative flow change
    /// `Σ|Δq| / Σ|q|`.
    pub accuracy: f64,
    /// `UNBALANCED`: what EPANET does when `trials` run out.
    pub unbalanced: Unbalanced,
    /// `CHECKFREQ`: EPANET checks pump, check valve and tank-link statuses
    /// every this many trials.
    pub check_freq: u32,
    /// `MAXCHECK`: the trial after which those checks wait for convergence.
    pub max_check: u32,
    /// `DAMPLIMIT`: the relative flow change below which EPANET damps each
    /// flow update to 0.6 of its step; `0` never damps.
    pub damp_limit: f64,
    /// `PRESSURE`: the units pressures are stated in, when the file names
    /// them (see [`HydraulicOptions::pressure_to_m`]).
    pub pressure_units: Option<PressureUnits>,
}

/// The units of pressures (`[OPTIONS] PRESSURE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum PressureUnits {
    Psi,
    Kpa,
    Meters,
}

impl HydraulicOptions {
    /// Metres of head per unit of stated pressure (valve settings, emitter
    /// coefficients, pressure controls), as EPANET converts them: US
    /// customary flow units always mean psi; with SI flow units, kPa when
    /// stated, else metres (a stated PSI reads as metres). Divided by the
    /// specific gravity.
    #[must_use]
    pub fn pressure_to_m(&self) -> f64 {
        // EPANET's constants: 0.4333 psi per foot of water, 6.894757 kPa per
        // psi, 0.3048 m per foot.
        let per_unit = if self.flow_units.is_us_customary() {
            self.flow_units.pressure_to_m()
        } else if self.pressure_units == Some(PressureUnits::Kpa) {
            0.3048 / (6.894_757 * 0.4333)
        } else {
            1.0
        };
        per_unit / self.specific_gravity
    }
}

/// What EPANET does when a hydraulic solve has not converged within its
/// trials (`[OPTIONS] UNBALANCED`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum Unbalanced {
    /// Stop the run with an error (EPANET's default).
    #[default]
    Stop,
    /// Run this many further trials with link statuses frozen, then accept
    /// the state with a warning and continue.
    Continue(u32),
}

impl Default for HydraulicOptions {
    fn default() -> Self {
        Self {
            flow_units: FlowUnits::default(),
            headloss: HeadlossFormula::default(),
            specific_gravity: 1.0,
            viscosity: 1.0,
            default_pattern: None,
            demand_multiplier: 1.0,
            emitter_exponent: 0.5,
            trials: 200,
            accuracy: 0.001,
            unbalanced: Unbalanced::Stop,
            check_freq: 2,
            max_check: 10,
            damp_limit: 0.0,
            pressure_units: None,
        }
    }
}

/// The time settings, in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct TimeOptions {
    pub duration: u64,
    pub hydraulic_timestep: u64,
    pub pattern_timestep: u64,
    pub pattern_start: u64,
    /// `REPORT TIMESTEP`; zero means the pattern time step.
    pub report_timestep: u64,
}

impl Default for TimeOptions {
    fn default() -> Self {
        Self {
            duration: 0,
            hydraulic_timestep: 3_600,
            pattern_timestep: 3_600,
            pattern_start: 0,
            report_timestep: 3_600,
        }
    }
}

impl TimeOptions {
    /// The pattern time step EPANET runs with: a non-positive one is an
    /// hour.
    #[must_use]
    pub fn effective_pattern_timestep(&self) -> u64 {
        if self.pattern_timestep == 0 {
            3_600
        } else {
            self.pattern_timestep
        }
    }

    /// The hydraulic time step EPANET runs with: a non-positive one is an
    /// hour, and it is no longer than the pattern or the report time step.
    #[must_use]
    pub fn effective_hydraulic_timestep(&self) -> u64 {
        let pattern = self.effective_pattern_timestep();
        let report = if self.report_timestep == 0 {
            pattern
        } else {
            self.report_timestep
        };
        let h = if self.hydraulic_timestep == 0 {
            3_600
        } else {
            self.hydraulic_timestep
        };
        h.min(pattern).min(report)
    }
}

/// A section the model does not type, kept line for line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct RetainedSection {
    /// The section name without brackets, upper case.
    pub name: String,
    /// The section's data lines, comments removed, in source order.
    pub lines: Vec<String>,
}

impl RetainedSection {
    /// A section named `name` (brackets omitted; stored upper case) with its
    /// data lines.
    #[must_use]
    pub fn new(name: &str, lines: Vec<String>) -> Self {
        Self {
            name: name.to_ascii_uppercase(),
            lines,
        }
    }
}

/// A water distribution network as stated by its source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct WaterNetwork {
    pub title: Vec<String>,
    pub junctions: Vec<Junction>,
    pub reservoirs: Vec<Reservoir>,
    pub tanks: Vec<Tank>,
    pub pipes: Vec<Pipe>,
    pub pumps: Vec<Pump>,
    pub valves: Vec<Valve>,
    pub patterns: Vec<Pattern>,
    pub curves: Vec<Curve>,
    /// `[STATUS]` entries by link ID, in source order.
    pub status: Vec<(String, StatusOverride)>,
    pub options: HydraulicOptions,
    /// Every `[OPTIONS]` line as `(key, value)`, in source order.
    pub options_raw: Vec<(String, String)>,
    pub times: TimeOptions,
    /// Every `[TIMES]` line as `(key, value)`, in source order.
    pub times_raw: Vec<(String, String)>,
    /// Node coordinates by node ID.
    pub coordinates: Vec<(String, f64, f64)>,
    /// Link interior vertices by link ID, in source order.
    pub vertices: Vec<(String, f64, f64)>,
    /// The coordinate system the coordinates are in, when a comment in
    /// `[COORDINATES]` names its EPSG code (`;EPSG:7855 GDA2020 / MGA zone
    /// 55`), written `EPSG:7855`. EPANET has no field for it; this is a
    /// convention some tools follow, and the code may be one a consumer
    /// cannot convert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_system: Option<String>,
    /// Sections kept verbatim: controls, rules, energy, quality, report, and
    /// any others.
    pub retained: Vec<RetainedSection>,
}

/// A node reference resolved against the network tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NodeRef {
    Junction(usize),
    Reservoir(usize),
    Tank(usize),
}

impl WaterNetwork {
    /// Find a node by ID.
    #[must_use]
    pub fn node(&self, id: &str) -> Option<NodeRef> {
        if let Some(i) = self.junctions.iter().position(|j| j.id == id) {
            return Some(NodeRef::Junction(i));
        }
        if let Some(i) = self.reservoirs.iter().position(|r| r.id == id) {
            return Some(NodeRef::Reservoir(i));
        }
        self.tanks
            .iter()
            .position(|t| t.id == id)
            .map(NodeRef::Tank)
    }

    /// Find a pattern by ID.
    #[must_use]
    pub fn pattern(&self, id: &str) -> Option<&Pattern> {
        self.patterns.iter().find(|p| p.id == id)
    }

    /// Find a curve by ID.
    #[must_use]
    pub fn curve(&self, id: &str) -> Option<&Curve> {
        self.curves.iter().find(|c| c.id == id)
    }

    /// The pattern a demand naming none uses: the `PATTERN` option, else a
    /// pattern with ID `1` when one exists (the EPANET rule).
    #[must_use]
    pub fn default_pattern(&self) -> Option<&Pattern> {
        match &self.options.default_pattern {
            Some(id) => self.pattern(id),
            None => self.pattern("1"),
        }
    }

    /// The number of nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.junctions.len() + self.reservoirs.len() + self.tanks.len()
    }

    /// The number of links.
    #[must_use]
    pub fn link_count(&self) -> usize {
        self.pipes.len() + self.pumps.len() + self.valves.len()
    }
}

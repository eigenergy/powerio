//! The SI hydraulic view: the network at one instant, in the form solvers
//! formulate over.
//!
//! Units are metres, cubic metres per second, and seconds. Every link carries
//! the head loss law `h_from - h_to = r q|q|^(α-1) + m q|q|` (pipes and open
//! valves) or the head gain law `h_to - h_from = s²a - b s^(2-c) q^c` with
//! `q ≥ 0` (pumps on a power curve). The formulas follow the EPANET 2.2
//! manual; [`ResistanceOptions`] states the one choice EPANET makes per
//! iteration and a fixed coefficient model cannot: the Darcy-Weisbach
//! friction factor.

use std::collections::HashMap;

use powerio_core::{Diagnostic, Error};
use serde::{Deserialize, Serialize};

use crate::diagnostics::codes;
use crate::energy::EnergyOptions;
use crate::model::{
    Curve, FlowUnits, HeadlossFormula, LinkStatus, Pattern, PumpCharacteristic, StatusOverride,
    ValveKind, ValveSetting, WaterNetwork,
};

/// Standard gravity, m/s².
pub const GRAVITY: f64 = 9.806_65;
/// Kinematic viscosity of water at 20 °C, m²/s: EPANET's 1.1e-5 ft²/s.
pub const WATER_VISCOSITY: f64 = 1.1e-5 * FT2;

/// Square metres per square foot.
const FT2: f64 = 0.3048 * 0.3048;

/// How a fixed resistance is derived where EPANET's own depends on flow.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum DarcyFriction {
    /// The fully rough (von Kármán) limit, independent of flow.
    FullyTurbulent,
    /// Swamee-Jain at the Reynolds number of this velocity, in m/s.
    ReferenceVelocity(f64),
}

/// Options for [`HydraulicSnapshot::build`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ResistanceOptions {
    pub darcy_friction: DarcyFriction,
}

impl Default for ResistanceOptions {
    fn default() -> Self {
        Self {
            darcy_friction: DarcyFriction::ReferenceVelocity(1.0),
        }
    }
}

/// Operating state that replaces the network's own for one snapshot: link
/// statuses and settings (a control acting, a tank closing its inlets) and
/// tank levels (a simulation carrying them between instants).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct OperatingState {
    /// Status or setting by link ID, in source units as in `[STATUS]`; it
    /// replaces any `[STATUS]` entry for the link. A later entry for the
    /// same link wins.
    pub status: Vec<(String, StatusOverride)>,
    /// Head of a tank by tank ID, m, in place of its initial level.
    pub tank_heads: Vec<(String, f64)>,
}

impl OperatingState {
    /// A state of link statuses and settings and tank heads (m).
    #[must_use]
    pub fn new(status: Vec<(String, StatusOverride)>, tank_heads: Vec<(String, f64)>) -> Self {
        Self { status, tank_heads }
    }
}

/// The role a node plays in a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum NodeKind {
    Junction,
    Reservoir,
    /// A tank, held at its initial level for the instant.
    Tank,
}

/// A node in SI units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct HydraulicNode {
    pub id: String,
    pub kind: NodeKind,
    /// Elevation, m.
    pub elevation: f64,
    /// The head a reservoir or tank fixes, m.
    pub fixed_head: Option<f64>,
    /// Demand withdrawn, m³/s (negative for an injection).
    pub demand: f64,
    /// Emitter `q = k (h - z)^γ` as `(k, γ)`, k in m³/s per m^γ.
    pub emitter: Option<(f64, f64)>,
}

/// Which way a resistive link admits flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum FlowDirection {
    Both,
    /// From `from` to `to` only (a check valve).
    Forward,
}

/// The law a link obeys in a snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum LinkLaw {
    /// `h_from - h_to = r q|q|^(α-1) + m q|q|`.
    Resistance {
        r: f64,
        alpha: f64,
        m: f64,
        direction: FlowDirection,
    },
    /// `h_to - h_from = a - b q^c`, `q ≥ 0`; speed already applied.
    PumpCurve { a: f64, b: f64, c: f64 },
    /// EPANET's custom pump curve: `h_to - h_from = s² h(q / s)`, `q ≥ 0`,
    /// with `h` piecewise linear through `points` (m³/s, m, at nominal
    /// speed, flows increasing and heads decreasing), extended along its
    /// end segments ([`curve_segment`]); `s` is the relative speed.
    PumpTable { points: Vec<(f64, f64)>, speed: f64 },
    /// A constant-power pump (EPANET's `POWER`): `h_to - h_from = k / q`,
    /// `q > 0`, with `k` (m⁴/s) from EPANET's own constant, its power, and
    /// its speed cubed already applied.
    PumpPower { k: f64 },
    /// No flow.
    Closed,
    /// An active pressure or flow control valve. Its setting is a pressure
    /// in m (PRV, PSV), a pressure drop in m (PBV), or a flow in m³/s (FCV);
    /// `m` is the open-valve minor loss coefficient.
    Control {
        kind: ValveKind,
        setting: f64,
        m: f64,
    },
}

/// The source table a link came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum LinkKind {
    Pipe,
    Pump,
    Valve,
}

/// A link in SI units, between dense node indices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct HydraulicLink {
    pub id: String,
    pub kind: LinkKind,
    pub from: usize,
    pub to: usize,
    pub law: LinkLaw,
}

/// The network at one instant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HydraulicSnapshot {
    /// Seconds since the start of the simulation.
    pub time: u64,
    /// Nodes: junctions, then reservoirs, then tanks, each in source order.
    pub nodes: Vec<HydraulicNode>,
    /// Links: pipes, then pumps, then valves, each in source order.
    pub links: Vec<HydraulicLink>,
    /// Storage geometry of each tank, in source order, for programs that
    /// carry tank levels between instants. Within one snapshot a tank is a
    /// fixed head at its initial level.
    pub tanks: Vec<HydraulicTank>,
    /// Efficiency and energy price of every pump, in source order, from
    /// `[ENERGY]` (EPANET's defaults when it is absent).
    pub pump_energy: Vec<HydraulicPumpEnergy>,
    /// The assumptions made building the view.
    pub diagnostics: Vec<Diagnostic>,
}

/// A tank's storage in SI units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct HydraulicTank {
    /// Dense index of the tank's node.
    pub node: usize,
    /// Head at the initial, minimum, and maximum levels, m.
    pub initial_head: f64,
    pub min_head: f64,
    pub max_head: f64,
    /// Cross-section area, m², for a cylindrical tank; `None` when a volume
    /// curve sets the volume-level relation instead.
    pub area: Option<f64>,
}

/// A pump's wire-to-water efficiency.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum PumpEfficiency {
    /// One efficiency at every flow, as a fraction in `(0, 1]`.
    Constant(f64),
    /// `(flow m³/s, efficiency fraction)` points at the pump's nominal
    /// speed, in increasing flow. EPANET interpolates linearly and holds the
    /// end values beyond the first and last points.
    Curve(Vec<(f64, f64)>),
}

impl PumpEfficiency {
    /// The efficiency at flow `q` and nominal speed, by EPANET's linear
    /// interpolation.
    #[must_use]
    pub fn at(&self, q: f64) -> f64 {
        match self {
            Self::Constant(e) => *e,
            Self::Curve(points) => {
                let Some(&(q0, e0)) = points.first() else {
                    return 0.0;
                };
                if q <= q0 {
                    return e0;
                }
                for w in points.windows(2) {
                    let ((qa, ea), (qb, eb)) = (w[0], w[1]);
                    if q <= qb {
                        return if qb > qa {
                            ea + (eb - ea) * (q - qa) / (qb - qa)
                        } else {
                            eb
                        };
                    }
                }
                points.last().map_or(0.0, |p| p.1)
            }
        }
    }

    /// The largest efficiency the pump reaches.
    #[must_use]
    pub fn max(&self) -> f64 {
        match self {
            Self::Constant(e) => *e,
            Self::Curve(points) => points.iter().map(|p| p.1).fold(0.0, f64::max),
        }
    }
}

/// A pump's energy data at the snapshot's instant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct HydraulicPumpEnergy {
    /// Dense index of the pump's link.
    pub link: usize,
    pub efficiency: PumpEfficiency,
    /// The relative speed the snapshot applied to the pump's head curve (its
    /// `[PUMPS]` speed, pattern, and `[STATUS]` setting). An efficiency
    /// curve holds at speed one; at speed `s` a flow `q` sits at the curve's
    /// homologous flow `q / s`.
    pub speed: f64,
    /// Energy price per kWh at this instant: the pump's price, else the
    /// global one, times its price pattern's multiplier.
    pub price: f64,
}

/// `[OPTIONS]` lines that change EPANET's hydraulics in ways the snapshot
/// does not represent: pressure-driven demand and a pressure unit other
/// than the flow units imply. Each is reported once, not dropped silently.
fn unmodelled_options(net: &WaterNetwork) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for (key, value) in &net.options_raw {
        let key = key.to_ascii_uppercase();
        let words: Vec<String> = value
            .split_whitespace()
            .map(str::to_ascii_uppercase)
            .collect();
        let second = words.first().map_or("", String::as_str);
        let note = match (key.as_str(), second) {
            ("DEMAND", "MODEL") if words.get(1).is_some_and(|m| m != "DDA") => Some(format!(
                "`Demand Model {}`: the snapshot is demand driven (DDA); junction demands are met in full whatever the pressure",
                words.get(1).map_or("", String::as_str)
            )),
            // EPANET reads pressures in psi with US customary flow units,
            // whatever PRESSURE says.
            ("PRESSURE", u @ ("KPA" | "METERS")) if net.options.flow_units.is_us_customary() => {
                Some(format!(
                    "`Pressure {u}`: with US customary flow units, EPANET reads pressures in psi"
                ))
            }
            _ => None,
        };
        if let Some(note) = note {
            out.push(Diagnostic::of(&codes::BUILD_WATER_ASSUMPTION, note));
        }
    }
    out
}

/// Operating state entries naming no link or tank of the network: a control
/// or caller typo would otherwise not apply, silently.
fn unknown_state_ids(net: &WaterNetwork, state: &OperatingState) -> Vec<Diagnostic> {
    if state.status.is_empty() && state.tank_heads.is_empty() {
        return Vec::new();
    }
    let links: std::collections::HashSet<&str> = net
        .pipes
        .iter()
        .map(|p| p.id.as_str())
        .chain(net.pumps.iter().map(|p| p.id.as_str()))
        .chain(net.valves.iter().map(|v| v.id.as_str()))
        .collect();
    let tanks: std::collections::HashSet<&str> = net.tanks.iter().map(|t| t.id.as_str()).collect();
    let mut out = Vec::new();
    for (id, _) in &state.status {
        if !links.contains(id.as_str()) {
            out.push(Diagnostic::of(
                &codes::VALIDATE_WATER_UNKNOWN_REFERENCE,
                format!("the operating state sets link `{id}`, which the network does not define; it was ignored"),
            ));
        }
    }
    for (id, _) in &state.tank_heads {
        if !tanks.contains(id.as_str()) {
            out.push(Diagnostic::of(
                &codes::VALIDATE_WATER_UNKNOWN_REFERENCE,
                format!("the operating state sets the head of tank `{id}`, which the network does not define; it was ignored"),
            ));
        }
    }
    out
}

/// `8 / (g π²)`: converts `K` to a q² coefficient per d⁴.
fn minor_coefficient(k: f64, d: f64) -> f64 {
    8.0 * k / (GRAVITY * std::f64::consts::PI.powi(2) * d.powi(4))
}

/// The network's patterns, curves, and nodes by ID, built once per
/// snapshot: a lookup per element would scan the tables, quadratic in a
/// city-scale network (a pattern per junction is common).
struct Index<'a> {
    nodes: HashMap<&'a str, usize>,
    patterns: HashMap<&'a str, &'a Pattern>,
    curves: HashMap<&'a str, &'a Curve>,
    default_pattern: Option<&'a Pattern>,
}

impl<'a> Index<'a> {
    fn new(net: &'a WaterNetwork) -> Self {
        // First definition wins, as `WaterNetwork::pattern` and `curve` find.
        let mut patterns = HashMap::with_capacity(net.patterns.len());
        for p in &net.patterns {
            patterns.entry(p.id.as_str()).or_insert(p);
        }
        let mut curves = HashMap::with_capacity(net.curves.len());
        for c in &net.curves {
            curves.entry(c.id.as_str()).or_insert(c);
        }
        // Junctions, then reservoirs, then tanks: the snapshot's node order.
        let mut nodes = HashMap::with_capacity(net.node_count());
        let ids = net
            .junctions
            .iter()
            .map(|n| n.id.as_str())
            .chain(net.reservoirs.iter().map(|n| n.id.as_str()))
            .chain(net.tanks.iter().map(|n| n.id.as_str()));
        for (i, id) in ids.enumerate() {
            nodes.entry(id).or_insert(i);
        }
        Self {
            nodes,
            patterns,
            curves,
            default_pattern: net.default_pattern(),
        }
    }
}

fn pattern_factor(
    net: &WaterNetwork,
    ix: &Index<'_>,
    pattern: Option<&str>,
    time: u64,
    default: bool,
) -> Result<f64, Error> {
    let p = match pattern {
        Some(id) => Some(ix.patterns.get(id).copied().ok_or_else(|| {
            Error::new(
                &codes::BUILD_WATER_UNSUPPORTED,
                format!("pattern `{id}` is not defined"),
            )
        })?),
        None if default => ix.default_pattern,
        None => None,
    };
    let Some(p) = p.filter(|p| !p.multipliers.is_empty()) else {
        return Ok(1.0);
    };
    let step = net.times.effective_pattern_timestep();
    let period = ((time + net.times.pattern_start) / step) as usize % p.multipliers.len();
    Ok(p.multipliers[period])
}

/// The line `h = h0 + r x` of a piecewise linear curve's segment at `x`
/// (EPANET's `curvecoeff`): the segment holding `x`, or the first or last
/// one extended beyond the curve's ends. `points` has at least two points,
/// in increasing `x`.
#[must_use]
pub fn curve_segment(points: &[(f64, f64)], x: f64) -> (f64, f64) {
    let k = points
        .windows(2)
        .position(|w| x <= w[1].0)
        .unwrap_or(points.len().saturating_sub(2));
    let ((x0, y0), (x1, y1)) = (points[k], points[k + 1]);
    let r = (y1 - y0) / (x1 - x0);
    (y0 - r * x0, r)
}

/// Fit EPANET's power function `h = a - b q^c` to a pump curve, in the
/// curve's own units. One point `(q1, h1)` fixes shutoff head `4/3 h1` and
/// maximum flow `2 q1`; three points need the first at zero flow.
fn power_curve(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let (h0, h1, h2, q1, q2) = match points {
        [(q1, h1)] => (1.333_34 * h1, *h1, 0.0, *q1, 2.0 * q1),
        [(q0, h0), (q1, h1), (q2, h2)] if *q0 == 0.0 => (*h0, *h1, *h2, *q1, *q2),
        _ => return None,
    };
    if !(h0 > h1 && h1 > h2 && q2 > q1 && q1 > 0.0) {
        return None;
    }
    let c = ((h0 - h2) / (h0 - h1)).ln() / (q2 / q1).ln();
    let b = (h0 - h1) / q1.powf(c);
    (c > 0.0 && b > 0.0).then_some((h0, b, c))
}

/// A pump's efficiency from `[ENERGY]`: its curve, converted to m³/s and
/// fractions, else the global efficiency.
fn pump_efficiency(
    ix: &Index<'_>,
    energy: &EnergyOptions,
    pump: &str,
    qf: f64,
) -> Result<PumpEfficiency, Error> {
    let Some(id) = energy
        .pump(pump)
        .and_then(|o| o.efficiency_curve.as_deref())
    else {
        let e = energy.global_efficiency / 100.0;
        if !(e > 0.0 && e <= 1.0) {
            return Err(unsupported(format!(
                "the global pump efficiency {} % is outside (0, 100]",
                energy.global_efficiency
            )));
        }
        return Ok(PumpEfficiency::Constant(e));
    };
    let curve = ix.curves.get(id).copied().ok_or_else(|| {
        unsupported(format!(
            "pump `{pump}` names undefined efficiency curve `{id}`"
        ))
    })?;
    let points: Vec<(f64, f64)> = curve
        .points
        .iter()
        .map(|&(q, e)| (q * qf, e / 100.0))
        .collect();
    let increasing = points.windows(2).all(|w| w[1].0 > w[0].0);
    if points.is_empty()
        || !increasing
        || points
            .iter()
            .any(|&(q, e)| q < 0.0 || !(0.0..=1.0).contains(&e))
    {
        return Err(unsupported(format!(
            "pump `{pump}`: efficiency curve `{id}` needs flows increasing from zero or above and efficiencies within 0 to 100 %"
        )));
    }
    if points.iter().all(|p| p.1 <= 0.0) {
        return Err(unsupported(format!(
            "pump `{pump}`: efficiency curve `{id}` is zero everywhere"
        )));
    }
    Ok(PumpEfficiency::Curve(points))
}

fn unsupported(message: String) -> Error {
    Error::new(&codes::BUILD_WATER_UNSUPPORTED, message)
}

impl HydraulicSnapshot {
    /// Build the view of `net` at `time` seconds.
    ///
    /// # Errors
    /// An element the view cannot represent (see [`Self::build_with`]).
    pub fn build(net: &WaterNetwork, time: u64, options: ResistanceOptions) -> Result<Self, Error> {
        Self::build_with(net, time, options, &OperatingState::default())
    }

    /// Build the view of `net` at `time` seconds with `state` replacing the
    /// network's link statuses and tank levels where it names them.
    ///
    /// # Errors
    /// An undefined node, pattern, or curve; a pipe or valve without a
    /// positive size; a pump curve that is not a one- or three-point power
    /// curve or custom curve; a constant power pump without a positive
    /// power; a general purpose valve, or a valve whose setting is a curve.
    #[allow(clippy::too_many_lines)] // one block per element table
    pub fn build_with(
        net: &WaterNetwork,
        time: u64,
        options: ResistanceOptions,
        state: &OperatingState,
    ) -> Result<Self, Error> {
        let units = net.options.flow_units;
        let qf = units.to_m3_per_s();
        let lf = units.length_to_m();
        let df = units.diameter_to_m();
        let mut diagnostics = Vec::new();
        let ix = Index::new(net);
        if net.options.specific_gravity.is_nan() || net.options.specific_gravity <= 0.0 {
            return Err(unsupported(format!(
                "specific gravity {} is not positive",
                net.options.specific_gravity
            )));
        }
        // Pressures (valve settings, emitter coefficients) to head: EPANET
        // divides by the specific gravity in every unit system.
        let pressure_to_m = net.options.pressure_to_m();
        diagnostics.extend(unmodelled_options(net));
        diagnostics.extend(unknown_state_ids(net, state));

        let mut nodes = Vec::with_capacity(net.node_count());
        for j in &net.junctions {
            let mut demand = 0.0;
            for d in &j.demands {
                demand += d.base * pattern_factor(net, &ix, d.pattern.as_deref(), time, true)?;
            }
            nodes.push(HydraulicNode {
                id: j.id.clone(),
                kind: NodeKind::Junction,
                elevation: j.elevation * lf,
                fixed_head: None,
                demand: demand * net.options.demand_multiplier * qf,
                emitter: j.emitter_coefficient.map(|k| {
                    let gamma = net.options.emitter_exponent;
                    (k * qf / pressure_to_m.powf(gamma), gamma)
                }),
            });
        }
        for r in &net.reservoirs {
            let head = r.head * pattern_factor(net, &ix, r.head_pattern.as_deref(), time, false)?;
            nodes.push(HydraulicNode {
                id: r.id.clone(),
                kind: NodeKind::Reservoir,
                // EPANET keeps a reservoir's stated head as its elevation;
                // its pattern moves only the head.
                elevation: r.head * lf,
                fixed_head: Some(head * lf),
                demand: 0.0,
                emitter: None,
            });
        }
        for t in net.tanks.iter().filter(|t| t.volume_curve.is_some()) {
            diagnostics.push(Diagnostic::of(
                &codes::BUILD_WATER_ASSUMPTION,
                format!(
                    "tank `{}` states its volume by a curve, which the snapshot does not represent; it has no cross-section area",
                    t.id
                ),
            ));
        }
        if !net.tanks.is_empty() && state.tank_heads.is_empty() {
            diagnostics.push(Diagnostic::of(
                &codes::BUILD_WATER_ASSUMPTION,
                "tanks are fixed-head nodes at their initial level for this instant",
            ));
        }
        let mut tanks = Vec::with_capacity(net.tanks.len());
        for t in &net.tanks {
            let d = t.diameter * lf;
            let head = state
                .tank_heads
                .iter()
                .rev()
                .find(|(id, _)| *id == t.id)
                .map_or((t.elevation + t.initial_level) * lf, |(_, h)| *h);
            // A tank of zero diameter without a volume curve has no volume:
            // EPANET makes it a reservoir, a fixed head the simulation does
            // not integrate.
            if d <= 0.0 && t.volume_curve.is_none() {
                nodes.push(HydraulicNode {
                    id: t.id.clone(),
                    kind: NodeKind::Reservoir,
                    elevation: t.elevation * lf,
                    fixed_head: Some(head),
                    demand: 0.0,
                    emitter: None,
                });
                continue;
            }
            tanks.push(HydraulicTank {
                node: nodes.len(),
                initial_head: (t.elevation + t.initial_level) * lf,
                min_head: (t.elevation + t.min_level) * lf,
                max_head: (t.elevation + t.max_level) * lf,
                area: (t.volume_curve.is_none() && d > 0.0)
                    .then_some(std::f64::consts::FRAC_PI_4 * d * d),
            });
            nodes.push(HydraulicNode {
                id: t.id.clone(),
                kind: NodeKind::Tank,
                elevation: t.elevation * lf,
                fixed_head: Some(head),
                demand: 0.0,
                emitter: None,
            });
        }
        let index = |id: &str| -> Result<usize, Error> {
            ix.nodes
                .get(id)
                .copied()
                .ok_or_else(|| unsupported(format!("node `{id}` is not defined")))
        };
        // The last status stated for each link, the state's over the file's.
        let mut statuses: HashMap<&str, &StatusOverride> = HashMap::new();
        for (id, st) in net.status.iter().chain(state.status.iter()) {
            statuses.insert(id.as_str(), st);
        }
        let status_of = |link: &str| statuses.get(link).map(|s| (*s).clone());
        // The operating state's own statuses (controls acting during a run),
        // which a pump speed pattern does not override.
        let state_statuses: HashMap<&str, &StatusOverride> = state
            .status
            .iter()
            .map(|(id, st)| (id.as_str(), st))
            .collect();

        let mut links = Vec::with_capacity(net.link_count());
        let formula = net.options.headloss;
        let alpha = formula.flow_exponent();
        // EPANET's VISCOSITY: above 1e-3 a multiplier of water's, else the
        // viscosity itself, in ft²/s for US customary units or m²/s for SI.
        let nu = if net.options.viscosity > 1e-3 {
            WATER_VISCOSITY * net.options.viscosity
        } else if units.is_us_customary() {
            net.options.viscosity * FT2
        } else {
            net.options.viscosity
        };
        let mut darcy_noted = false;
        for p in &net.pipes {
            let d = p.diameter * df;
            let length = p.length * lf;
            if d <= 0.0 || length <= 0.0 || p.roughness <= 0.0 {
                return Err(unsupported(format!(
                    "pipe `{}` needs positive length, diameter, and roughness",
                    p.id
                )));
            }
            let r = match formula {
                HeadlossFormula::HazenWilliams => {
                    // EPANET's own form, in feet and cfs (its 4.727), then
                    // in metres and m³/s: the rounded SI constant 10.667
                    // differs by 1.6e-5, centimetres over long mains.
                    const FT: f64 = 0.3048;
                    const CFS: f64 = 0.028_316_846_592;
                    let (d_ft, l_ft) = (d / FT, length / FT);
                    let r_us = 4.727 * l_ft / (p.roughness.powf(1.852) * d_ft.powf(4.871));
                    r_us * FT / CFS.powf(1.852)
                }
                HeadlossFormula::ChezyManning => {
                    // EPANET's own form, in feet and cfs (its 1.49 is
                    // Manning's US constant), then in metres and m³/s.
                    const FT: f64 = 0.3048;
                    const CFS: f64 = 0.028_316_846_592;
                    let (d_ft, l_ft) = (d / FT, length / FT);
                    let r_us = (4.0 * p.roughness / (1.49 * std::f64::consts::PI * d_ft * d_ft))
                        .powi(2)
                        * (d_ft / 4.0).powf(-1.333)
                        * l_ft;
                    r_us * FT / (CFS * CFS)
                }
                HeadlossFormula::DarcyWeisbach => {
                    let eps = p.roughness * units.roughness_to_m();
                    let f = match options.darcy_friction {
                        DarcyFriction::FullyTurbulent => 0.25 / (eps / (3.7 * d)).log10().powi(2),
                        DarcyFriction::ReferenceVelocity(v) => {
                            let re = v * d / nu;
                            0.25 / (eps / (3.7 * d) + 5.74 / re.powf(0.9)).log10().powi(2)
                        }
                    };
                    if !darcy_noted {
                        darcy_noted = true;
                        diagnostics.push(Diagnostic::of(
                            &codes::BUILD_WATER_ASSUMPTION,
                            format!("Darcy-Weisbach friction factors are fixed ({:?}); EPANET updates them with flow", options.darcy_friction),
                        ));
                    }
                    8.0 * f * length / (GRAVITY * std::f64::consts::PI.powi(2) * d.powi(5))
                }
            };
            let mut status = p.status;
            if let Some(StatusOverride::Status(s)) = status_of(&p.id) {
                // A check valve stays one; Open or Closed applies to it too.
                status = if p.status == LinkStatus::CheckValve && s == LinkStatus::Open {
                    LinkStatus::CheckValve
                } else {
                    s
                };
            }
            let law = match status {
                LinkStatus::Closed => LinkLaw::Closed,
                s => LinkLaw::Resistance {
                    r,
                    alpha,
                    m: minor_coefficient(p.minor_loss, d),
                    direction: if s == LinkStatus::CheckValve {
                        FlowDirection::Forward
                    } else {
                        FlowDirection::Both
                    },
                },
            };
            links.push(HydraulicLink {
                id: p.id.clone(),
                kind: LinkKind::Pipe,
                from: index(&p.node1)?,
                to: index(&p.node2)?,
                law,
            });
        }
        let energy = net.energy()?;
        let mut pump_energy = Vec::with_capacity(net.pumps.len());
        for p in &net.pumps {
            // EPANET's precedence: a speed pattern sets the pump's speed at
            // each period, replacing `SPEED` and a `[STATUS]` entry (a zero
            // closes the pump); controls act on top of it. Without a pattern
            // the `[STATUS]` entry, then `SPEED`, then one.
            let mut speed = p.speed.unwrap_or(1.0);
            let mut closed = false;
            let apply = |st: Option<StatusOverride>, speed: &mut f64, closed: &mut bool| match st {
                Some(StatusOverride::Status(LinkStatus::Closed)) => *closed = true,
                // EPANET: OPEN runs a pump at its nominal speed.
                Some(StatusOverride::Status(_)) => {
                    *speed = 1.0;
                    *closed = false;
                }
                Some(StatusOverride::Setting(s)) => {
                    *speed = s;
                    *closed = false;
                }
                None => {}
            };
            if p.speed_pattern.is_some() {
                speed = pattern_factor(net, &ix, p.speed_pattern.as_deref(), time, false)?;
                apply(
                    state_statuses.get(p.id.as_str()).map(|s| (*s).clone()),
                    &mut speed,
                    &mut closed,
                );
            } else {
                apply(status_of(&p.id), &mut speed, &mut closed);
            }
            let law = if closed || speed <= 0.0 {
                LinkLaw::Closed
            } else {
                match &p.characteristic {
                    PumpCharacteristic::HeadCurve(id) => {
                        let curve = ix.curves.get(id.as_str()).copied().ok_or_else(|| {
                            unsupported(format!("pump `{}` names undefined curve `{id}`", p.id))
                        })?;
                        // EPANET: one point, or three starting at zero flow,
                        // fit a power function; any other curve is custom,
                        // piecewise linear.
                        let pts = &curve.points;
                        if pts.len() == 1 || (pts.len() == 3 && pts[0].0 == 0.0) {
                            let (a, b, c) = power_curve(pts).ok_or_else(|| {
                                unsupported(format!(
                                    "pump `{}`: curve `{id}` does not fit EPANET's power function (heads must fall as flows rise)",
                                    p.id
                                ))
                            })?;
                            // Curve units: flow units against length units.
                            let (a, b) = (a * lf, b * lf / qf.powf(c));
                            LinkLaw::PumpCurve {
                                a: speed * speed * a,
                                b: b * speed.powf(2.0 - c),
                                c,
                            }
                        } else {
                            let ok = pts.len() >= 2
                                && pts.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 < w[0].1);
                            if !ok {
                                return Err(unsupported(format!(
                                    "pump `{}`: custom curve `{id}` needs at least two points with flows rising and heads falling (EPANET's error 227)",
                                    p.id
                                )));
                            }
                            LinkLaw::PumpTable {
                                points: pts.iter().map(|(q, h)| (q * qf, h * lf)).collect(),
                                speed,
                            }
                        }
                    }
                    PumpCharacteristic::Power(power) => {
                        // EPANET: head (ft) = 8.814 P / q with P in hp and q
                        // in cfs (550 ft·lbf/s per hp over 62.4 lbf/ft³);
                        // SI powers are kW, 0.7457 kW per hp. The speed
                        // enters cubed.
                        const FT: f64 = 0.3048;
                        const CFS: f64 = 0.028_316_846_592;
                        let hp = if units.is_us_customary() {
                            *power
                        } else {
                            power / 0.7457
                        };
                        if hp <= 0.0 {
                            return Err(unsupported(format!(
                                "pump `{}` states a power of {power}, which is not positive",
                                p.id
                            )));
                        }
                        LinkLaw::PumpPower {
                            k: 8.814 * hp * FT * CFS * speed.powi(3),
                        }
                    }
                }
            };
            let options = energy.pump(&p.id);
            let efficiency = pump_efficiency(&ix, &energy, &p.id, qf)?;
            // EPANET uses a pump's own price only when it is positive.
            let price = options
                .and_then(|o| o.price)
                .filter(|p| *p > 0.0)
                .unwrap_or(energy.global_price);
            let pattern = options
                .and_then(|o| o.price_pattern.as_deref())
                .or(energy.global_price_pattern.as_deref());
            pump_energy.push(HydraulicPumpEnergy {
                link: links.len(),
                efficiency,
                speed: if matches!(law, LinkLaw::Closed) {
                    0.0
                } else {
                    speed
                },
                price: price * pattern_factor(net, &ix, pattern, time, false)?,
            });
            links.push(HydraulicLink {
                id: p.id.clone(),
                kind: LinkKind::Pump,
                from: index(&p.node1)?,
                to: index(&p.node2)?,
                law,
            });
        }
        for v in &net.valves {
            let d = v.diameter * df;
            if d <= 0.0 {
                return Err(unsupported(format!(
                    "valve `{}` needs a positive diameter",
                    v.id
                )));
            }
            let m = minor_coefficient(v.minor_loss, d);
            let mut setting = v.setting.clone();
            let law = match status_of(&v.id) {
                Some(StatusOverride::Status(LinkStatus::Closed)) => LinkLaw::Closed,
                Some(StatusOverride::Status(_)) => LinkLaw::Resistance {
                    r: 0.0,
                    alpha: 2.0,
                    m,
                    direction: FlowDirection::Both,
                },
                other => {
                    if let Some(StatusOverride::Setting(x)) = other {
                        setting = ValveSetting::Value(x);
                    }
                    match (v.kind, setting) {
                        (ValveKind::Tcv, ValveSetting::Value(k)) => LinkLaw::Resistance {
                            r: 0.0,
                            alpha: 2.0,
                            m: minor_coefficient(k, d),
                            direction: FlowDirection::Both,
                        },
                        (ValveKind::Gpv, _) => {
                            return Err(unsupported(format!(
                                "valve `{}` is a general purpose valve, which the hydraulic view does not yet represent",
                                v.id
                            )));
                        }
                        (kind, ValveSetting::Value(x)) => {
                            let setting = if kind == ValveKind::Fcv {
                                x * qf
                            } else {
                                x * pressure_to_m
                            };
                            LinkLaw::Control { kind, setting, m }
                        }
                        (kind, ValveSetting::Curve(c)) => {
                            return Err(unsupported(format!(
                                "valve `{}` of type {} names curve `{c}` as its setting",
                                v.id,
                                kind.keyword()
                            )));
                        }
                    }
                }
            };
            links.push(HydraulicLink {
                id: v.id.clone(),
                kind: LinkKind::Valve,
                from: index(&v.node1)?,
                to: index(&v.node2)?,
                law,
            });
        }
        Ok(Self {
            time,
            nodes,
            links,
            tanks,
            pump_energy,
            diagnostics,
        })
    }

    /// The flow units the snapshot converted from, for reporting.
    #[must_use]
    pub fn source_units(net: &WaterNetwork) -> FlowUnits {
        net.options.flow_units
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_point_pump_curve_matches_epanet() {
        let (a, b, c) = power_curve(&[(600.0, 150.0)]).unwrap();
        assert!((a - 200.001).abs() < 1e-9);
        assert!((c - 2.0).abs() < 1e-4);
        // The fitted curve passes through the design point.
        assert!((a - b * 600f64.powf(c) - 150.0).abs() < 1e-9);
    }

    #[test]
    fn three_point_pump_curve() {
        let pts = [(0.0, 100.0), (50.0, 90.0), (100.0, 60.0)];
        let (a, b, c) = power_curve(&pts).unwrap();
        for (q, h) in pts {
            assert!((a - b * f64::powf(q, c) - h).abs() < 1e-9);
        }
        assert!(power_curve(&[(1.0, 2.0), (2.0, 1.0)]).is_none());
    }
}

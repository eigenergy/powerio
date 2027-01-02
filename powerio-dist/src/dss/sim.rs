//! Restricted OpenDSS sequential simulation extraction for controls-off `Daily`,
//! `Yearly`, `Dutycycle`, and `Time` modes.
//!
//! Ordinary [`crate::parse`] continues to enforce the static snapshot boundary
//! and never executes solves. [`extract_dss_simulation`] is an explicit opt-in
//! entry point that decodes circuit/profile construction followed by ordered
//! simulation settings and at most one trailing `Solve` declaration.

use std::collections::{BTreeMap, BTreeSet};

use powerio_core::{Diagnostic, Error, SimulationDuration, SimulationInstant, Source};
use serde::{Deserialize, Serialize};

use super::lex::{Scanner, Value, VarMap};
use super::raw::static_loads::RawLoadStatus;
use super::raw::{DssReadLimits, RawDss, parse_raw_from_source};
use super::read::{LoweringProfile, lower_network_with_profile};
use super::solution_mode;
use crate::diagnostics::codes as C;
use crate::model::MulticonductorNetwork;
use crate::profile::{DistGrowthProfile, DistLoadProfile};
use crate::sim_readiness::{
    LoadLawQualificationPolicy, SimulationCapabilityReport, require_simulation_capability,
};

/// Pinned compatibility identifier for the J01 reference engine.
pub const DEFAULT_DSS_COMPATIBILITY_ENGINE: &str = "dss-capi-0.14.5/opendssdirect.py-0.9.4";

#[derive(Clone, Debug)]
pub(super) enum RawSimEvent {
    Mutation {
        command: String,
        location: String,
    },
    SetOption {
        position: usize,
        name: String,
        text: String,
        f64_val: Option<f64>,
        vec_val: Option<Vec<f64>>,
        location: String,
    },
    Solve {
        inline_options: Vec<InlineSolveOption>,
        location: String,
    },
    CalcVoltageBases {
        location: String,
    },
    UnsupportedCommand {
        verb: String,
        location: String,
    },
}

#[derive(Clone, Debug)]
pub(super) struct InlineSolveOption {
    pub position: usize,
    pub text: String,
    pub f64_val: Option<f64>,
    pub vec_val: Option<Vec<f64>>,
}

impl InlineSolveOption {
    pub(super) fn capture(position: usize, value: &Value, vars: &VarMap) -> Self {
        Self {
            position,
            text: value.text.clone(),
            f64_val: value.to_f64(Some(vars)).ok(),
            vec_val: value.to_vector(Some(vars)).ok(),
        }
    }
}

/// Options for importing a restricted OpenDSS sequential simulation script.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DssSimulationImportOptions {
    /// Include byte and retained property limits for reading the DSS source tree.
    pub read_limits: DssReadLimits,
    /// When `true`, forces `controls_off = true` if the script's effective
    /// `controlmode` after mode defaults is not `Off`, recording the override
    /// explicitly on the resulting specification and emitting
    /// `READ.DSS.SIMULATION_CONTROL_OVERRIDDEN`.
    pub override_controls_off: bool,
    /// Load voltage-law qualification tier (`QualifiedDssSubset` by default).
    pub load_law_policy: LoadLawQualificationPolicy,
}

impl Default for DssSimulationImportOptions {
    fn default() -> Self {
        Self {
            read_limits: DssReadLimits::default(),
            override_controls_off: false,
            load_law_policy: LoadLawQualificationPolicy::QualifiedDssSubset,
        }
    }
}

impl DssSimulationImportOptions {
    /// Set the DSS include and property read limits.
    #[must_use]
    pub fn with_read_limits(mut self, limits: DssReadLimits) -> Self {
        self.read_limits = limits;
        self
    }

    /// Explicitly record a `controls_off` override when the script leaves
    /// `controlmode` in a non-`Off` state. A circuit without an active
    /// controller imports without it.
    #[must_use]
    pub fn with_controls_off_override(mut self, override_controls_off: bool) -> Self {
        self.override_controls_off = override_controls_off;
        self
    }

    /// Select the load voltage-law qualification policy.
    #[must_use]
    pub fn with_load_law_policy(mut self, policy: LoadLawQualificationPolicy) -> Self {
        self.load_law_policy = policy;
        self
    }
}

/// Decoded OpenDSS sequential solution mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DssSimulationMode {
    /// `Set mode=daily`
    Daily,
    /// `Set mode=yearly`
    Yearly,
    /// `Set mode=dutycycle`
    Dutycycle,
    /// `Set mode=time`
    Time,
}

/// Active OpenDSS load-shape class (`Set loadshapeclass=...`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DssShapeClass {
    /// Daily profile binding.
    Daily,
    /// Yearly profile binding.
    Yearly,
    /// Dutycycle profile binding (falling back to daily when duty is unset).
    Duty,
    /// Explicitly unshaped (`Set loadshapeclass=none` or `Time` mode default).
    None,
}

/// OpenDSS load scaling status (`status=variable|fixed|exempt`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DssLoadStatus {
    /// Scales with active profile, `LoadMult`, and annual growth (`status=variable`).
    #[default]
    Variable,
    /// Ignores profile and `LoadMult`; scales only with annual growth (`status=fixed`).
    Fixed,
    /// Exempt from `LoadMult` in `Daily`, `Dutycycle`, and `Time` modes while
    /// retaining profile and growth (`status=exempt`).
    Exempt,
}

/// Reactive base specification provenance on an OpenDSS load.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum DssLoadReactiveSpec {
    /// Explicit `kvar=...` or unstated reactive specification (`PFSpecified = false`,
    /// including the default PF when `pf=` was not explicitly written); absent or zero
    /// `UseActual` `Q` evaluates to `0.0`.
    Kilovars {
        /// Base reactive power in `kvar`.
        kvar: f64,
    },
    /// Explicit power-factor specification (`pf=...`, `PFSpecified = true`); absent or zero
    /// `UseActual` `Q` derives from `P` and `pf`.
    PowerFactor {
        /// Signed power factor in `[-1.0, 1.0]`, nonzero.
        pf: f64,
    },
}

/// Extracted per-load sequential simulation binding from an OpenDSS deck.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DssLoadBinding {
    /// Load name matching `DistLoad::name`.
    pub load: String,
    /// Whether the load is enabled (`enabled=yes`).
    pub enabled: bool,
    /// Whole-device static base active power in `kW`.
    pub base_kw: f64,
    /// Whole-device static base reactive power in `kvar`.
    pub base_kvar: f64,
    /// Reactive specification provenance for `UseActual` profiles that omit `Q`.
    pub reactive_spec: DssLoadReactiveSpec,
    /// Load scaling status.
    pub status: DssLoadStatus,
    /// Bound `Daily` `LoadShape` name (lowercase), if any.
    pub daily_profile: Option<String>,
    /// Bound `Yearly` `LoadShape` name (lowercase), if any.
    pub yearly_profile: Option<String>,
    /// Bound `Duty` `LoadShape` name (lowercase), if any.
    pub duty_profile: Option<String>,
    /// Bound `GrowthShape` name (lowercase), if any (`None` uses default `%growth`).
    pub growth_profile: Option<String>,
}

/// Complete extracted OpenDSS sequential simulation components ready for
/// assembling a calculation specification in `powerio-prob`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct DssExtractedSimulation {
    /// Lowered passive multiconductor network.
    pub network: MulticonductorNetwork,
    /// Validated `DistLoadProfile` registry referenced by loads.
    pub load_profiles: Vec<DistLoadProfile>,
    /// Validated `DistGrowthProfile` registry referenced by loads.
    pub growth_profiles: Vec<DistGrowthProfile>,
    /// Per-load simulation bindings aligned to `network.loads()`.
    pub bindings: Vec<DssLoadBinding>,
    /// Resolved sequential mode.
    pub mode: DssSimulationMode,
    /// Effective shape class for the mode.
    pub shape_class: DssShapeClass,
    /// Initial simulation clock `t0`.
    pub initial_time: SimulationInstant,
    /// Positive step size `dt`.
    pub step: SimulationDuration,
    /// Requested step count `N`.
    pub step_count: u64,
    /// Simulation year (`0` by default).
    pub year: i32,
    /// Global `LoadMult` (`1.0` by default).
    pub load_multiplier: f64,
    /// Default annual `%growth` (`2.5` by default).
    pub default_growth_percent: f64,
    /// Always `true` on a validated controls-off specification.
    pub controls_off: bool,
    /// `true` when `DssSimulationImportOptions::override_controls_off` overrode
    /// a non-`Off` script `controlmode`.
    pub control_mode_override_recorded: bool,
    /// Pinned reference compatibility identifier.
    pub compatibility_engine: String,
    /// Electrical capability qualification report (including inactive controls
    /// and source equivalents).
    pub capability_report: SimulationCapabilityReport,
}

#[derive(Clone, Debug)]
struct OrderedOptionState {
    mode: &'static str,
    unsupported_mode: Option<(String, String)>,
    hour: u64,
    sec: f64,
    stepsize: SimulationDuration,
    number: u64,
    controlmode: &'static str,
    loadshapeclass: DssShapeClass,
    year: i32,
    loadmult: f64,
    pct_growth: f64,
}

impl Default for OrderedOptionState {
    fn default() -> Self {
        Self {
            mode: "snapshot",
            unsupported_mode: None,
            hour: 0,
            sec: 0.0,
            stepsize: SimulationDuration::new(0, 1_000_000).expect("1ms default"),
            number: 100,
            controlmode: "static",
            loadshapeclass: DssShapeClass::None,
            year: 0,
            loadmult: 1.0,
            pct_growth: 2.5,
        }
    }
}

impl OrderedOptionState {
    #[allow(clippy::too_many_lines)]
    fn apply(
        &mut self,
        position: usize,
        text: &str,
        f64_val: Option<f64>,
        vec_val: Option<&[f64]>,
        location: &str,
    ) -> Result<(), Error> {
        let trimmed = text.trim();
        match super::frequency::option_name(position) {
            Some("hour") => {
                let h = parse_u64_exact(f64_val, trimmed, "hour", location)?;
                self.hour = h;
            }
            Some("sec") => {
                let s = f64_val.ok_or_else(|| {
                    sim_err(format!("{location}: invalid numeric `sec={trimmed}`"))
                })?;
                if !s.is_finite() || s < 0.0 {
                    return Err(sim_err(format!(
                        "{location}: `sec={trimmed}` must be finite and nonnegative"
                    )));
                }
                self.sec = s;
            }
            Some("year") => {
                // DSS C-API 0.14.5 Solution.Set_Year resets DynaVars.intHour := 0 and t := 0.0.
                let yr = parse_i32_exact(f64_val, trimmed, "year", location)?;
                self.year = yr;
                self.hour = 0;
                self.sec = 0.0;
            }
            Some("stepsize" | "h") => {
                self.stepsize = parse_stepsize(trimmed, f64_val, location)?;
            }
            Some("mode") => {
                // Resets defaults per DSS C-API 0.14.5.
                let resolved = solution_mode::resolve(trimmed);
                self.mode = resolved;
                match resolved {
                    "daily" => {
                        self.stepsize = SimulationDuration::new(3_600, 0)?;
                        self.number = 24;
                        self.hour = 0;
                        self.sec = 0.0;
                    }
                    "yearly" => {
                        self.stepsize = SimulationDuration::new(3_600, 0)?;
                        self.number = 8_760;
                        self.hour = 0;
                        self.sec = 0.0;
                    }
                    "dutycycle" => {
                        self.stepsize = SimulationDuration::new(1, 0)?;
                        self.controlmode = "time";
                        self.hour = 0;
                        self.sec = 0.0;
                    }
                    "time" => {
                        self.stepsize = SimulationDuration::new(3_600, 0)?;
                        self.number = 1;
                        self.hour = 0;
                        self.sec = 0.0;
                    }
                    "snapshot" => {
                        self.number = 1;
                        self.hour = 0;
                        self.sec = 0.0;
                    }
                    other => {
                        if self.unsupported_mode.is_none() {
                            self.unsupported_mode = Some((other.to_owned(), location.to_owned()));
                        }
                    }
                }
            }
            Some("random") => {
                let lc = trimmed.to_ascii_lowercase();
                if !lc.is_empty() && !lc.starts_with('n') && lc != "0" {
                    return Err(sim_err(format!(
                        "{location}: stochastic `random={trimmed}` is outside the deterministic sequential subset"
                    )));
                }
            }
            Some("number") => {
                self.number = parse_u64_exact(f64_val, trimmed, "number", location)?;
            }
            Some("time") => {
                let vals = vec_val.ok_or_else(|| {
                    sim_err(format!("{location}: `time={trimmed}` requires (hour, sec)"))
                })?;
                if vals.len() < 2 {
                    return Err(sim_err(format!(
                        "{location}: `time={trimmed}` requires two values (hour, sec)"
                    )));
                }
                let h = parse_u64_exact(Some(vals[0]), trimmed, "time.hour", location)?;
                if !vals[1].is_finite() || vals[1] < 0.0 {
                    return Err(sim_err(format!(
                        "{location}: `time={trimmed}` seconds must be finite and nonnegative"
                    )));
                }
                self.hour = h;
                self.sec = vals[1];
            }
            Some("loadmodel") => {
                let lc = trimmed.to_ascii_lowercase();
                if lc != "1" && !lc.starts_with('p') {
                    return Err(sim_err(format!(
                        "{location}: global `loadmodel={trimmed}` overrides per-load laws and is unsupported"
                    )));
                }
            }
            Some("loadmult") => {
                let m = f64_val.ok_or_else(|| {
                    sim_err(format!("{location}: invalid numeric `loadmult={trimmed}`"))
                })?;
                if !m.is_finite() {
                    return Err(sim_err(format!(
                        "{location}: `loadmult={trimmed}` must be finite"
                    )));
                }
                self.loadmult = m;
            }
            Some("%growth") => {
                let g = f64_val.ok_or_else(|| {
                    sim_err(format!("{location}: invalid numeric `%growth={trimmed}`"))
                })?;
                if !g.is_finite() || g <= -100.0 {
                    return Err(sim_err(format!(
                        "{location}: `%growth={trimmed}` must be finite and > -100"
                    )));
                }
                self.pct_growth = g;
            }
            Some("controlmode") => {
                let lc = trimmed.to_ascii_lowercase();
                self.controlmode = if lc.starts_with('o') {
                    "off"
                } else if lc.starts_with('s') {
                    "static"
                } else if lc.starts_with('e') {
                    "event"
                } else if lc.starts_with('t') {
                    "time"
                } else {
                    return Err(sim_err(format!(
                        "{location}: unrecognized `controlmode={trimmed}`"
                    )));
                };
            }
            Some("genmult") => {
                let g = f64_val.unwrap_or(1.0);
                if (g - 1.0).abs() > 1e-12 {
                    return Err(sim_err(format!(
                        "{location}: generator scaling `genmult={trimmed}` is unsupported"
                    )));
                }
            }
            Some("defaultdaily") => {
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("default") {
                    return Err(sim_err(format!(
                        "{location}: `defaultdaily={trimmed}` global shape override is unsupported; bind shapes on loads explicitly"
                    )));
                }
            }
            Some("defaultyearly") => {
                if !trimmed.is_empty() {
                    return Err(sim_err(format!(
                        "{location}: `defaultyearly={trimmed}` global shape override is unsupported; bind shapes on loads explicitly"
                    )));
                }
            }
            Some("loadshapeclass") => {
                let lc = trimmed.to_ascii_lowercase();
                self.loadshapeclass = if lc.starts_with("da") {
                    DssShapeClass::Daily
                } else if lc.starts_with('y') {
                    DssShapeClass::Yearly
                } else if lc.starts_with("du") {
                    DssShapeClass::Duty
                } else if lc.starts_with('n') || lc.is_empty() {
                    DssShapeClass::None
                } else {
                    return Err(sim_err(format!(
                        "{location}: unrecognized `loadshapeclass={trimmed}`"
                    )));
                };
            }
            Some(name @ ("allocationfactors" | "cfactors")) => {
                // Both assign every load's factor and its nominal power spec
                // type (3 or 4), which the sequential subset does not evaluate.
                return Err(sim_err(format!(
                    "{location}: `Set {name}={trimmed}` changes every load's nominal power specification, which the restricted sequential subset does not evaluate"
                )));
            }
            _ => {}
        }
        Ok(())
    }
}

/// Extract a validated sequential simulation specification from an OpenDSS
/// [`Source`].
///
/// # Errors
/// Returns an [`Error`] if the script fails to parse, declares an unsupported
/// mode or executable command sequence, leaves `controlmode` active over a
/// controller without an explicit caller override, references missing/malformed `LoadShape` or
/// `GrowthShape` data, or fails electrical simulation capability qualification.
#[allow(clippy::too_many_lines)]
pub fn extract_dss_simulation(
    source: &Source,
    options: &DssSimulationImportOptions,
) -> Result<(DssExtractedSimulation, Vec<Diagnostic>), Error> {
    let raw = parse_raw_from_source(source, options.read_limits).map_err(|err| {
        Error::new(err.code(), err.to_string())
            .with_cause(err)
            .with_source(source.clone())
    })?;

    if raw.circuit_name.is_none() {
        // The circuit declaration can live in a refused redirect.
        let missing = "OpenDSS simulation source declares no `New Circuit`";
        let error = match raw
            .diagnostics
            .iter()
            .find(|d| d.severity() == powerio_core::DiagnosticSeverity::Error)
        {
            Some(cause) => sim_err(format!("{missing} ({})", render_cause(cause))),
            None => sim_err(missing),
        };
        return Err(error
            .with_diagnostics(raw.diagnostics)
            .with_source(source.clone()));
    }

    // A read cut short by its budgets, or a value it clamped, describes a
    // different circuit from the script (a dropped `kw=` runs at the default
    // kW). The static reader warns; the sequential importer refuses.
    let truncation: Vec<Diagnostic> = raw
        .diagnostics
        .iter()
        .filter(|d| {
            d.code() == C::READ_DSS_VALUE_CLAMPED.code
                || d.code() == C::READ_DSS_INCLUDE_BUDGET.code
        })
        .cloned()
        .collect();
    if raw.halted || !truncation.is_empty() {
        return Err(sim_err(
            "the OpenDSS read was truncated or clamped at its limits; the sequential importer reads only complete scripts",
        )
        .with_diagnostics(truncation)
        .with_source(source.clone()));
    }

    if let Some(location) = &raw.repeated_circuit {
        return Err(sim_err(format!(
            "{location}: a second `New Circuit` without `Clear` is unsupported; the restricted importer reads one circuit"
        ))
        .with_source(source.clone()));
    }

    // Check ordered command sequence and replay simulation options.
    let mut state = OrderedOptionState::default();
    let mut solve_location: Option<String> = None;
    let mut diagnostics = Vec::new();

    for event in &raw.sim_events {
        match event {
            RawSimEvent::Mutation { command, location } => {
                if let Some(ref first_solve) = solve_location {
                    return Err(sim_err(format!(
                        "{location}: `{command}` appears after `Solve` at {first_solve}; interleaved Solve/Edit programs and setup solves are unsupported"
                    ))
                    .with_diagnostics(diagnostics)
                    .with_source(source.clone()));
                }
            }
            RawSimEvent::CalcVoltageBases { location } => {
                if let Some(ref first_solve) = solve_location {
                    return Err(sim_err(format!(
                        "{location}: `CalcVoltageBases` appears after `Solve` at {first_solve}"
                    ))
                    .with_diagnostics(diagnostics)
                    .with_source(source.clone()));
                }
            }
            RawSimEvent::SetOption {
                position,
                name,
                text,
                f64_val,
                vec_val,
                location,
            } => {
                if let Some(ref first_solve) = solve_location {
                    return Err(sim_err(format!(
                        "{location}: `Set {name}={text}` appears after `Solve` at {first_solve}; multi-stage Solve scripts are unsupported"
                    ))
                    .with_diagnostics(diagnostics)
                    .with_source(source.clone()));
                }
                state
                    .apply(*position, text, *f64_val, vec_val.as_deref(), location)
                    .map_err(|e| {
                        e.with_diagnostics(diagnostics.clone())
                            .with_source(source.clone())
                    })?;
            }
            RawSimEvent::Solve {
                inline_options,
                location,
            } => {
                if let Some(ref first_solve) = solve_location {
                    return Err(sim_err(format!(
                        "{location}: multiple `Solve` commands are unsupported (previous `Solve` at {first_solve}); setup solves cannot invent settled equipment states"
                    ))
                    .with_diagnostics(diagnostics)
                    .with_source(source.clone()));
                }
                for opt in inline_options {
                    state
                        .apply(
                            opt.position,
                            &opt.text,
                            opt.f64_val,
                            opt.vec_val.as_deref(),
                            location,
                        )
                        .map_err(|e| {
                            e.with_diagnostics(diagnostics.clone())
                                .with_source(source.clone())
                        })?;
                }
                solve_location = Some(location.clone());
            }
            RawSimEvent::UnsupportedCommand { verb, location } => {
                if is_read_only_dss_command(verb) {
                    diagnostics.push(Diagnostic::of(
                        &C::READ_DSS_SIMULATION_COMMAND_IGNORED,
                        format!(
                            "{location}: read-only OpenDSS command `{verb}` has no effect on the portable simulation specification and was ignored"
                        ),
                    ));
                } else {
                    return Err(sim_err(format!(
                        "{location}: executive command `{verb}` is outside the restricted sequential simulation subset"
                    ))
                    .with_diagnostics(diagnostics)
                    .with_source(source.clone()));
                }
            }
        }
    }

    if let Some((bad_mode, loc)) = state.unsupported_mode {
        return Err(sim_err(format!(
            "{loc}: solution mode `{bad_mode}` requires native solved state and is unsupported"
        ))
        .with_diagnostics(diagnostics)
        .with_source(source.clone()));
    }

    let mode = match state.mode {
        "daily" => DssSimulationMode::Daily,
        "yearly" => DssSimulationMode::Yearly,
        "dutycycle" => DssSimulationMode::Dutycycle,
        "time" => DssSimulationMode::Time,
        other => {
            return Err(sim_err(format!(
                "effective solution mode `{other}` is not one of the sequential modes (`daily`, `yearly`, `dutycycle`, `time`)"
            ))
            .with_diagnostics(diagnostics)
            .with_source(source.clone()));
        }
    };

    let shape_class = match mode {
        DssSimulationMode::Daily => DssShapeClass::Daily,
        DssSimulationMode::Yearly => DssShapeClass::Yearly,
        DssSimulationMode::Dutycycle => DssShapeClass::Duty,
        DssSimulationMode::Time => state.loadshapeclass,
    };

    if state.stepsize.is_zero() {
        return Err(sim_err("simulation step size must be strictly positive")
            .with_diagnostics(diagnostics)
            .with_source(source.clone()));
    }
    let initial_time =
        SimulationInstant::from_hour_and_seconds(state.hour, state.sec).map_err(|e| {
            e.with_diagnostics(diagnostics.clone())
                .with_source(source.clone())
        })?;
    // Verify clock after `number` steps does not overflow.
    initial_time
        .checked_advance(state.stepsize, state.number)
        .map_err(|e| {
            e.with_diagnostics(diagnostics.clone())
                .with_source(source.clone())
        })?;

    let controllers = active_controllers(&raw);
    let control_mode_override_recorded = if state.controlmode == "off" {
        false
    } else if options.override_controls_off {
        diagnostics.push(Diagnostic::of(
            &C::READ_DSS_SIMULATION_CONTROL_OVERRIDDEN,
            format!(
                "script effective controlmode was `{}`; applied explicit caller override forcing controls off",
                state.controlmode
            ),
        ));
        true
    } else if controllers.is_empty() {
        diagnostics.push(Diagnostic::of(
            &C::READ_DSS_SIMULATION_CONTROL_MODE_UNUSED,
            format!(
                "script effective controlmode is `{}`, but the circuit has no active controller; controls are recorded as off",
                state.controlmode
            ),
        ));
        false
    } else {
        let (first, more) = (&controllers[0], controllers.len() - 1);
        let named = if more == 0 {
            format!("`{first}`")
        } else {
            format!("`{first}` and {more} more")
        };
        return Err(sim_err(format!(
            "effective controlmode is `{}` and the circuit has active controllers ({named}); sequential simulation requires `Set controlmode=off` after mode selection or an explicit controls-off override",
            state.controlmode
        ))
        .with_diagnostics(diagnostics)
        .with_source(source.clone()));
    };

    // Lower the passive multiconductor network under the sequential profile.
    let (network, lowered_diags) =
        lower_network_with_profile(&raw, LoweringProfile::SequentialSimulation);
    // A budget truncation or clamp leaves the read network different from
    // the script (a dropped `kw=` runs at the default kW), so it refuses the
    // import even though the static reader reports it as a warning.
    let cause = lowered_diags
        .iter()
        .find(|d| {
            d.severity() == powerio_core::DiagnosticSeverity::Error
                || d.code() == C::READ_DSS_VALUE_CLAMPED.code
                || d.code() == C::READ_DSS_INCLUDE_BUDGET.code
        })
        .map(render_cause);
    diagnostics.extend(lowered_diags);
    if let Some(cause) = cause {
        return Err(Error::new(
            &C::READ_DSS_SIMULATION_UNSUPPORTED,
            format!("OpenDSS electrical model contains unresolved errors ({cause})"),
        )
        .with_diagnostics(diagnostics)
        .with_source(source.clone()));
    }

    // Build per-load bindings and collect referenced profiles.
    let (bindings, load_profiles, growth_profiles) = extract_bindings_and_profiles(&raw, &network)
        .map_err(|e| {
            e.with_diagnostics(diagnostics.clone())
                .with_source(source.clone())
        })?;

    // Qualify static electrical subset & inactive controls.
    let capability_report = require_simulation_capability(&network, true, options.load_law_policy)
        .map_err(|e| {
            e.with_diagnostics(diagnostics.clone())
                .with_source(source.clone())
        })?;

    Ok((
        DssExtractedSimulation {
            network,
            load_profiles,
            growth_profiles,
            bindings,
            mode,
            shape_class,
            initial_time,
            step: state.stepsize,
            step_count: state.number,
            year: state.year,
            load_multiplier: state.loadmult,
            default_growth_percent: state.pct_growth,
            controls_off: true,
            control_mode_override_recorded,
            compatibility_engine: DEFAULT_DSS_COMPATIBILITY_ENGINE.to_owned(),
            capability_report,
        },
        diagnostics,
    ))
}

/// Renders the finding that refused an import. A refused include adds its
/// suggested action, which names the option that widens the include root.
fn render_cause(cause: &Diagnostic) -> String {
    let rendered = powerio_core::render_diagnostic(cause);
    match cause.suggested_action() {
        Some(action) if cause.code() == C::READ_DSS_INCLUDE_REFUSED.code => {
            format!("{rendered}; {action}")
        }
        _ => rendered,
    }
}

/// OpenDSS classes that act on the circuit from the control queue.
const CONTROLLER_CLASSES: [&str; 14] = [
    "regcontrol",
    "capcontrol",
    "swtcontrol",
    "invcontrol",
    "expcontrol",
    "storagecontroller",
    "storagecontroller2",
    "gendispatcher",
    "espvlcontrol",
    "upfccontrol",
    "vvcontrol",
    "relay",
    "recloser",
    "fuse",
];

/// Enabled controllers in script order, as `class.name`. With none, every
/// `controlmode` gives the same solution.
fn active_controllers(raw: &RawDss) -> Vec<String> {
    raw.objects
        .iter()
        .enumerate()
        .filter(|(index, object)| {
            CONTROLLER_CLASSES.contains(&object.class.as_str()) && !raw.disabled(*index)
        })
        .map(|(_, object)| format!("{}.{}", object.class, object.name))
        .collect()
}

type ExtractedProfiles = (
    Vec<DssLoadBinding>,
    Vec<DistLoadProfile>,
    Vec<DistGrowthProfile>,
);

fn extract_bindings_and_profiles(
    raw: &RawDss,
    network: &MulticonductorNetwork,
) -> Result<ExtractedProfiles, Error> {
    let mut needed_shapes = BTreeSet::new();
    let mut needed_growths = BTreeSet::new();
    let mut bindings = Vec::with_capacity(network.loads().len());

    for load in network.loads() {
        let power = raw.load_power(&load.name).cloned().unwrap_or_default();
        let sim = raw
            .load_sim_binding(&load.name)
            .cloned()
            .unwrap_or_default();
        if let Some(err) = sim.invalid_reference {
            return Err(sim_err(err));
        }

        // Reactive provenance for UseActual profiles that omit Q:
        // In OpenDSS Load.pas, when QMult is absent under UseActual, Q derives
        // from PF iff `PFSpecified` is true, otherwise Q = 0.
        let reactive_spec = if power.pf_specified {
            if !power.pf.is_finite() || power.pf == 0.0 || power.pf.abs() > 1.0 {
                return Err(sim_err(format!(
                    "load `{}` has invalid power factor `{}`",
                    load.name, power.pf
                )));
            }
            DssLoadReactiveSpec::PowerFactor { pf: power.pf }
        } else {
            DssLoadReactiveSpec::Kilovars { kvar: power.kvar }
        };

        let status = match sim.status {
            RawLoadStatus::Variable => DssLoadStatus::Variable,
            RawLoadStatus::Fixed => DssLoadStatus::Fixed,
            RawLoadStatus::Exempt => DssLoadStatus::Exempt,
        };

        for shape_name in [&sim.daily, &sim.yearly, &sim.duty].into_iter().flatten() {
            needed_shapes.insert(shape_name.clone());
        }
        if let Some(ref g) = sim.growth {
            needed_growths.insert(g.clone());
        }

        bindings.push(DssLoadBinding {
            load: load.name.clone(),
            enabled: sim.enabled,
            base_kw: power.kw,
            base_kvar: power.kvar,
            reactive_spec,
            status,
            daily_profile: sim.daily,
            yearly_profile: sim.yearly,
            duty_profile: sim.duty,
            growth_profile: sim.growth,
        });
    }

    // Also validate any unreferenced LoadShape/GrowthShape only when referenced,
    // plus materialize every referenced shape once (sharing Arc slices!).
    let mut load_profiles_map: BTreeMap<String, DistLoadProfile> = BTreeMap::new();
    for name in needed_shapes {
        if let Some(shape) = raw.load_shape(&name) {
            let profile = shape.to_profile(&name).map_err(|err| {
                sim_err(format!("LoadShape `{name}` cannot be materialized: {err}"))
            })?;
            load_profiles_map.insert(name, profile);
        } else if name == "default" {
            load_profiles_map.insert(name, DistLoadProfile::default_opendss_daily());
        } else {
            return Err(sim_err(format!(
                "referenced LoadShape `{name}` was not found"
            )));
        }
    }

    let mut growth_profiles_map: BTreeMap<String, DistGrowthProfile> = BTreeMap::new();
    for name in needed_growths {
        let profile = match raw.growth_shape(&name) {
            Some(shape) => shape.to_profile(&name).map_err(|err| {
                sim_err(format!(
                    "GrowthShape `{name}` cannot be materialized: {err}"
                ))
            })?,
            // DSS C-API 0.14.5 defines `GrowthShape.default` as
            // `npts=2 year=(1 20) mult=(1.025 1.025)`.
            None if name == "default" => {
                let growth = 1.0 + 2.5 / 100.0;
                DistGrowthProfile::new(
                    "default",
                    std::sync::Arc::from([1, 20]),
                    std::sync::Arc::from([growth, growth]),
                )?
            }
            None => {
                return Err(sim_err(format!(
                    "referenced GrowthShape `{name}` was not found"
                )));
            }
        };
        growth_profiles_map.insert(name, profile);
    }

    Ok((
        bindings,
        load_profiles_map.into_values().collect(),
        growth_profiles_map.into_values().collect(),
    ))
}

fn parse_stepsize(
    trimmed: &str,
    f64_val: Option<f64>,
    location: &str,
) -> Result<SimulationDuration, Error> {
    if trimmed.is_empty() {
        return Err(sim_err(format!("{location}: empty stepsize value")));
    }
    let lc = trimmed.to_ascii_lowercase();
    let (num_str, scale) = if let Some(prefix) = lc.strip_suffix("ms") {
        (prefix.trim(), 0.001_f64)
    } else if let Some(prefix) = lc.strip_suffix('s') {
        (prefix.trim(), 1.0_f64)
    } else if let Some(prefix) = lc.strip_suffix('m') {
        (prefix.trim(), 60.0_f64)
    } else if let Some(prefix) = lc.strip_suffix('h') {
        (prefix.trim(), 3_600.0_f64)
    } else {
        (trimmed, 1.0_f64)
    };

    let raw_num = if (scale - 1.0).abs() < 1e-15 && num_str.len() == trimmed.len() {
        f64_val.or_else(|| num_str.parse::<f64>().ok())
    } else {
        let mut scan = Scanner::new(num_str, None);
        scan.next_param()
            .and_then(|p| p.value.to_f64(None).ok())
            .or_else(|| num_str.parse::<f64>().ok())
    }
    .ok_or_else(|| sim_err(format!("{location}: invalid stepsize `{trimmed}`")))?;

    if !raw_num.is_finite() || raw_num <= 0.0 {
        return Err(sim_err(format!(
            "{location}: stepsize `{trimmed}` must be finite and strictly positive"
        )));
    }
    let dt = SimulationDuration::from_seconds_f64(raw_num * scale)?;
    if dt.is_zero() {
        return Err(sim_err(format!(
            "{location}: stepsize `{trimmed}` rounds to zero duration"
        )));
    }
    Ok(dt)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn parse_u64_exact(
    f64_val: Option<f64>,
    raw_text: &str,
    field: &str,
    location: &str,
) -> Result<u64, Error> {
    if let Ok(parsed) = raw_text.parse::<u64>() {
        return Ok(parsed);
    }
    let v = f64_val.ok_or_else(|| sim_err(format!("{location}: invalid `{field}={raw_text}`")))?;
    if !v.is_finite() || v < 0.0 || v >= 18_446_744_073_709_551_616.0 || v.fract() != 0.0 {
        return Err(sim_err(format!(
            "{location}: `{field}={raw_text}` must be a nonnegative integer"
        )));
    }
    Ok(v as u64)
}

#[allow(clippy::cast_possible_truncation)]
fn parse_i32_exact(
    f64_val: Option<f64>,
    raw_text: &str,
    field: &str,
    location: &str,
) -> Result<i32, Error> {
    if let Ok(parsed) = raw_text.parse::<i32>() {
        return Ok(parsed);
    }
    let v = f64_val.ok_or_else(|| sim_err(format!("{location}: invalid `{field}={raw_text}`")))?;
    if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) || v.fract() != 0.0 {
        return Err(sim_err(format!(
            "{location}: `{field}={raw_text}` must be a 32-bit integer"
        )));
    }
    Ok(v as i32)
}

fn is_read_only_dss_command(verb: &str) -> bool {
    matches!(
        verb,
        "show"
            | "export"
            | "plot"
            | "di_plot"
            | "visualize"
            | "yearlycurves"
            | "comparecases"
            | "totals"
            | "totalpowers"
            | "summary"
            | "voltages"
            | "currents"
            | "powers"
            | "seqvoltages"
            | "seqcurrents"
            | "seqpowers"
            | "losses"
            | "phaselosses"
            | "cktlosses"
            | "puvoltages"
            | "vdiff"
            | "nodediff"
            | "nodelist"
            | "allpceatbus"
            | "allpdeatbus"
            | "sample"
            | "closedi"
            | "save"
            | "dump"
            | "get"
            | "?"
            | "help"
            | "comhelp"
            | "about"
            | "classes"
            | "userclasses"
            | "varvalues"
            | "varnames"
            | "uuids"
            | "_showcontrolqueue"
            | "exportoverloads"
            | "exportvviolations"
            | "addbusmarker"
            | "clearbusmarkers"
            | "latlongcoords"
            | "giscoords"
            | "gis"
            | "calcincmatrix"
            | "calcincmatrix_o"
            | "calclaplacian"
            | "zsc"
            | "zsc10"
            | "zsc012"
            | "zscrefresh"
            | "ysc"
    )
}

fn sim_err(message: impl Into<String>) -> Error {
    Error::new(&C::READ_DSS_SIMULATION_UNSUPPORTED, message)
}

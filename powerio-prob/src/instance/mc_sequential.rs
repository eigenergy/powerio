//! Multiconductor sequential simulation specification (`McSequentialSimulation`)
//! for controls-off `Daily`, `Yearly`, `Dutycycle`, and `Time` modes.
//!
//! PowerIO decodes, validates, serializes, and evaluates effective load-branch
//! powers at supplied instants without running power flows or mutating base
//! network equipment tables.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use powerio_core::{
    Diagnostic, Error, FormatId, HistoryEntry, HistoryId, HistoryKind, IntoSource, PioModule,
    SimulationDuration, SimulationInstant,
};
use powerio_dist::electrical::{ReactiveRatioForm, calc_reactive_ratio};
use powerio_dist::{
    DEFAULT_DSS_COMPATIBILITY_ENGINE, DistGrowthProfile, DistLoadProfile, DistProfileMeaning,
    DssLoadReactiveSpec, DssLoadStatus, DssShapeClass, DssSimulationImportOptions,
    DssSimulationMode, FixedStateProjection, LoadBranch, LoadBranchId, LoadLawQualificationPolicy,
    MulticonductorNetwork, SimulationCapabilityReport, calc_default_growth_factor,
    extract_dss_simulation, project_fixed_state_network, require_simulation_capability,
    resolve_network_load_branches,
};
use serde::{Deserialize, Serialize};

use crate::diagnostics::codes;
use crate::instance::balanced::transform_discarded;
use crate::instance::multiconductor::McAcPfInstance;

/// Sequential simulation execution mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McSimulationMode {
    /// Daily mode: step advances clock first (`t0 + dt ..= t0 + N*dt`), selects `Daily` binding.
    Daily,
    /// Yearly mode: step advances clock first (`t0 + dt ..= t0 + N*dt`), selects `Yearly` binding.
    Yearly,
    /// Dutycycle mode: step advances clock first (`t0 + dt ..= t0 + N*dt`), selects `Duty` binding with `Daily` fallback.
    Dutycycle,
    /// Time mode: step samples at current clock (`t0 ..= t0 + (N-1)*dt`) and advances clock to `t0 + N*dt`, using explicit [`McShapeClass`].
    Time,
}

/// Active load-shape class for a sequential simulation run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McShapeClass {
    /// Daily profile binding.
    Daily,
    /// Yearly profile binding.
    Yearly,
    /// Dutycycle profile binding (falling back to `Daily` when `Duty` is unset).
    Duty,
    /// Explicitly unshaped (`Time` mode with `Set loadshapeclass=none`).
    None,
}

/// Per-load scaling status under sequential simulation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McLoadStatus {
    /// Scales with active profile, global `load_multiplier`, and growth (`status=variable`).
    #[default]
    Variable,
    /// Ignores active profile and global `load_multiplier`; scales only with growth (`status=fixed`).
    Fixed,
    /// Exempt from `load_multiplier` in `Daily`, `Dutycycle`, and `Time` modes while
    /// retaining profile and growth; `Yearly` mode still applies `load_multiplier`
    /// (`DSS C-API 0.14.5` compatibility).
    Exempt,
}

/// Reactive base specification on a simulated load, governing how `UseActual`
/// profiles that omit `Q` or evaluate to `Q == 0.0` derive reactive power.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum McLoadReactiveSpec {
    /// Explicit base `kvar` or unstated reactive spec (`PFSpecified = false`;
    /// absent or zero `UseActual` `Q` evaluates to `0.0`).
    Kilovars {
        /// Base reactive power in `kvar`.
        kvar: f64,
    },
    /// Explicit power-factor specification (`pf=...`, `PFSpecified = true`;
    /// absent or zero `UseActual` `Q` derives from `P` and `pf`).
    PowerFactor {
        /// Nonzero signed power factor in `[-1.0, 1.0]`.
        pf: f64,
    },
}

/// Compiled profile and base-power binding for one [`powerio_dist::DistLoad`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct McLoadSimulationBinding {
    /// Load name matching `DistLoad::name` in `network.loads()`.
    pub load: String,
    /// Whether the load is in service (`false` evaluates to `0.0 W, 0.0 var`).
    pub enabled: bool,
    /// Whole-device static base active power in `kW`.
    pub base_kw: f64,
    /// Whole-device static base reactive power in `kvar`.
    pub base_kvar: f64,
    /// Reactive specification provenance.
    pub reactive_spec: McLoadReactiveSpec,
    /// Load scaling status.
    pub status: McLoadStatus,
    /// Optional `Daily` profile name in [`McSequentialSimulation::load_profiles`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_profile: Option<String>,
    /// Optional `Yearly` profile name in [`McSequentialSimulation::load_profiles`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yearly_profile: Option<String>,
    /// Optional `Duty` profile name in [`McSequentialSimulation::load_profiles`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duty_profile: Option<String>,
    /// Optional `GrowthShape` profile name in [`McSequentialSimulation::growth_profiles`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub growth_profile: Option<String>,
}

impl McLoadSimulationBinding {
    /// Construct an enabled variable-status binding with explicit `kW` and `kvar`.
    #[must_use]
    pub fn new(load: impl Into<String>, base_kw: f64, base_kvar: f64) -> Self {
        Self {
            load: load.into(),
            enabled: true,
            base_kw,
            base_kvar,
            reactive_spec: McLoadReactiveSpec::Kilovars { kvar: base_kvar },
            status: McLoadStatus::Variable,
            daily_profile: None,
            yearly_profile: None,
            duty_profile: None,
            growth_profile: None,
        }
    }

    /// Set whether the load is enabled.
    #[must_use]
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Set the reactive specification provenance.
    #[must_use]
    pub const fn with_reactive_spec(mut self, spec: McLoadReactiveSpec) -> Self {
        self.reactive_spec = spec;
        self
    }

    /// Set the load status (`Variable`, `Fixed`, or `Exempt`).
    #[must_use]
    pub const fn with_status(mut self, status: McLoadStatus) -> Self {
        self.status = status;
        self
    }

    /// Bind a `Daily` profile name.
    #[must_use]
    pub fn with_daily_profile(mut self, profile: Option<String>) -> Self {
        self.daily_profile = profile;
        self
    }

    /// Bind a `Yearly` profile name.
    #[must_use]
    pub fn with_yearly_profile(mut self, profile: Option<String>) -> Self {
        self.yearly_profile = profile;
        self
    }

    /// Bind a `Duty` profile name.
    #[must_use]
    pub fn with_duty_profile(mut self, profile: Option<String>) -> Self {
        self.duty_profile = profile;
        self
    }

    /// Bind a `GrowthShape` profile name.
    #[must_use]
    pub fn with_growth_profile(mut self, profile: Option<String>) -> Self {
        self.growth_profile = profile;
        self
    }
}

/// Run-wide clock, scaling, and compatibility settings for [`McSequentialSimulation`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct McSimulationSettings {
    /// Solution mode (`Daily`, `Yearly`, `Dutycycle`, or `Time`).
    pub mode: McSimulationMode,
    /// Active profile class (`Daily`, `Yearly`, `Duty`, or `None` in `Time` mode).
    pub shape_class: McShapeClass,
    /// Initial clock `t0`.
    pub initial_time: SimulationInstant,
    /// Positive step duration `dt`.
    pub step: SimulationDuration,
    /// Requested number of steps `N` (`0` produces zero steps without solving).
    pub step_count: u64,
    /// OpenDSS simulation year (`<= 1` applies unit growth `1.0`).
    pub year: i32,
    /// Global `LoadMult` scaling factor (`1.0` by default).
    pub load_multiplier: f64,
    /// Default annual `%growth` applied when a load has no explicit `growth_profile` (`2.5` by default).
    pub default_growth_percent: f64,
    /// Must be `true` for controls-off sequential simulation.
    pub controls_off: bool,
    /// Whether `controls_off` came from an explicit caller override over a non-`Off` script setting.
    pub control_mode_override_recorded: bool,
    /// Load voltage-law qualification policy enforced on the network.
    pub load_law_policy: LoadLawQualificationPolicy,
    /// Compatibility reference identifier.
    pub compatibility_engine: String,
}

impl McSimulationSettings {
    /// Construct controls-off settings for `mode`, `step`, and `step_count` starting at `t = 0`.
    #[must_use]
    pub fn new(mode: McSimulationMode, step: SimulationDuration, step_count: u64) -> Self {
        let shape_class = match mode {
            McSimulationMode::Daily => McShapeClass::Daily,
            McSimulationMode::Yearly => McShapeClass::Yearly,
            McSimulationMode::Dutycycle => McShapeClass::Duty,
            McSimulationMode::Time => McShapeClass::None,
        };
        Self {
            mode,
            shape_class,
            initial_time: SimulationInstant::ZERO,
            step,
            step_count,
            year: 0,
            load_multiplier: 1.0,
            default_growth_percent: 2.5,
            controls_off: true,
            control_mode_override_recorded: false,
            load_law_policy: LoadLawQualificationPolicy::QualifiedDssSubset,
            compatibility_engine: DEFAULT_DSS_COMPATIBILITY_ENGINE.to_owned(),
        }
    }

    /// Set the explicit shape class (primarily for [`McSimulationMode::Time`]).
    #[must_use]
    pub const fn with_shape_class(mut self, shape_class: McShapeClass) -> Self {
        self.shape_class = shape_class;
        self
    }

    /// Set initial simulation time `t0`.
    #[must_use]
    pub const fn with_initial_time(mut self, initial_time: SimulationInstant) -> Self {
        self.initial_time = initial_time;
        self
    }

    /// Set the OpenDSS simulation year.
    #[must_use]
    pub const fn with_year(mut self, year: i32) -> Self {
        self.year = year;
        self
    }

    /// Set the global `LoadMult` factor.
    #[must_use]
    pub const fn with_load_multiplier(mut self, load_multiplier: f64) -> Self {
        self.load_multiplier = load_multiplier;
        self
    }

    /// Set the default annual `%growth` rate.
    #[must_use]
    pub const fn with_default_growth_percent(mut self, default_growth_percent: f64) -> Self {
        self.default_growth_percent = default_growth_percent;
        self
    }

    /// Set `controls_off`.
    #[must_use]
    pub const fn with_controls_off(mut self, controls_off: bool) -> Self {
        self.controls_off = controls_off;
        self
    }

    /// Record whether `controls_off` came from an explicit caller override.
    #[must_use]
    pub const fn with_control_mode_override_recorded(mut self, recorded: bool) -> Self {
        self.control_mode_override_recorded = recorded;
        self
    }

    /// Select the load voltage-law qualification policy.
    #[must_use]
    pub const fn with_load_law_policy(mut self, policy: LoadLawQualificationPolicy) -> Self {
        self.load_law_policy = policy;
        self
    }

    /// Set the compatibility engine identifier string.
    #[must_use]
    pub fn with_compatibility_engine(mut self, engine: impl Into<String>) -> Self {
        self.compatibility_engine = engine.into();
        self
    }
}

/// Requested observation channels for downstream simulation executors.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "channel", rename_all = "snake_case")]
#[non_exhaustive]
pub enum McObservationRequest {
    /// Record complex voltages on all network terminals.
    AllTerminalVoltages,
    /// Record complex voltages on selected `(bus, terminal)` pairs.
    TerminalVoltages {
        /// `(bus_id, terminal_name)` pairs.
        terminals: Vec<(String, String)>,
    },
    /// Record complex powers at selected physical/ideal sources.
    SourcePowers {
        /// Source names in `network.sources()`.
        sources: Vec<String>,
    },
    /// Record nominal and solved absorbed powers on selected loads.
    LoadPowers {
        /// Load names in `network.loads()`.
        loads: Vec<String>,
    },
    /// Record complex currents/powers on selected lines.
    LineFlows {
        /// Line names in `network.lines()`.
        lines: Vec<String>,
    },
    /// Record complex currents/powers on selected transformers.
    TransformerFlows {
        /// Transformer names in `network.transformers()`.
        transformers: Vec<String>,
    },
    /// Record per-step total source power, load power, loss, and rectangular energy summary.
    SummaryEnergyAndLosses,
}

/// Distinct sample instant, integration duration, and post-step clock for one
/// requested simulation step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct McStepSchedule {
    /// Zero-based step index in `0..step_count`.
    pub step_index: u64,
    /// Profile evaluation instant (`t0 + (k + 1)*dt` for `Daily`/`Yearly`/`Dutycycle`; `t0 + k*dt` for `Time`).
    pub sample_time: SimulationInstant,
    /// Step integration duration `dt`.
    pub interval_duration: SimulationDuration,
    /// Simulation clock after this step commits (`t0 + (k + 1)*dt` for all modes).
    pub next_clock: SimulationInstant,
}

/// Evaluated nominal active and reactive power for one canonical [`LoadBranchId`]
/// in SI Watts and vars.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct EffectiveLoadBranchPower {
    /// Canonical load-branch identity.
    pub branch: LoadBranchId,
    /// Nominal branch active power in Watts.
    pub p_w: f64,
    /// Nominal branch reactive power in vars.
    pub q_var: f64,
}

#[derive(Clone, Debug)]
struct CompiledLoadEntry {
    branch_range: Range<usize>,
    daily_idx: Option<usize>,
    yearly_idx: Option<usize>,
    duty_idx: Option<usize>,
    growth_factor: f64,
}

/// Portable, validated multiconductor sequential simulation specification.
///
/// Shares one [`MulticonductorNetwork`] handle across all profile evaluations,
/// pre-resolving load branches, profile indices, and annual growth factors at
/// construction time so per-step evaluation performs no string lookups, no
/// network clones, and no base-power mutations.
#[derive(Clone, Debug)]
pub struct McSequentialSimulation {
    network: MulticonductorNetwork,
    load_profiles: Vec<DistLoadProfile>,
    growth_profiles: Vec<DistGrowthProfile>,
    bindings: Vec<McLoadSimulationBinding>,
    settings: McSimulationSettings,
    observations: Vec<McObservationRequest>,
    capability_report: SimulationCapabilityReport,
    load_branches: Vec<LoadBranch>,
    branch_base_pq_w_var: Vec<(f64, f64)>,
    branch_actual_shares: Vec<(f64, f64)>,
    compiled_loads: Vec<CompiledLoadEntry>,
    final_clock: SimulationInstant,
}

impl McSequentialSimulation {
    /// Validate and compile a [`McSequentialSimulation`] over one shared
    /// [`MulticonductorNetwork`].
    ///
    /// # Errors
    /// Returns an [`Error`] if controls are not off, `step` is zero, advancing
    /// `initial_time` by `step_count` steps overflows, `mode` and `shape_class`
    /// disagree, profile names repeat or fail lookup, bindings disagree with
    /// `network.loads()`, observation targets do not exist, or the network fails
    /// electrical simulation capability qualification.
    #[allow(clippy::too_many_lines)]
    pub fn new(
        network: MulticonductorNetwork,
        load_profiles: Vec<DistLoadProfile>,
        growth_profiles: Vec<DistGrowthProfile>,
        bindings: Vec<McLoadSimulationBinding>,
        settings: McSimulationSettings,
        observations: Vec<McObservationRequest>,
    ) -> Result<Self, Error> {
        if !settings.controls_off {
            return Err(sim_invalid(
                "McSequentialSimulation requires settings.controls_off == true",
            ));
        }
        if settings.step.is_zero() {
            return Err(sim_invalid(
                "McSequentialSimulation requires a strictly positive step duration",
            ));
        }
        if !settings.load_multiplier.is_finite() {
            return Err(sim_invalid("settings.load_multiplier must be finite"));
        }
        if settings.compatibility_engine.trim().is_empty() {
            return Err(sim_invalid(
                "settings.compatibility_engine must be nonempty",
            ));
        }
        match (settings.mode, settings.shape_class) {
            (McSimulationMode::Daily, McShapeClass::Daily)
            | (McSimulationMode::Yearly, McShapeClass::Yearly)
            | (McSimulationMode::Dutycycle, McShapeClass::Duty)
            | (McSimulationMode::Time, _) => {}
            (mode, cls) => {
                return Err(sim_invalid(format!(
                    "simulation mode `{mode:?}` requires matching shape_class, got `{cls:?}`"
                )));
            }
        }

        let final_clock = settings
            .initial_time
            .checked_advance(settings.step, settings.step_count)?;
        let default_growth_factor =
            calc_default_growth_factor(settings.default_growth_percent, settings.year)?;

        let capability_report = require_simulation_capability(
            &network,
            settings.controls_off,
            settings.load_law_policy,
        )?;
        let load_branches = resolve_network_load_branches(&network)?;

        let mut profile_index: BTreeMap<String, usize> = BTreeMap::new();
        for (idx, profile) in load_profiles.iter().enumerate() {
            let key = network.identifier_key(profile.name());
            if profile_index.insert(key, idx).is_some() {
                return Err(sim_invalid(format!(
                    "duplicate load profile `{}` in registry",
                    profile.name()
                )));
            }
        }

        let mut growth_index: BTreeMap<String, (usize, f64)> = BTreeMap::new();
        for (idx, growth) in growth_profiles.iter().enumerate() {
            let key = network.identifier_key(growth.name());
            let factor = growth.factor_for_year(settings.year)?;
            if growth_index.insert(key, (idx, factor)).is_some() {
                return Err(sim_invalid(format!(
                    "duplicate growth profile `{}` in registry",
                    growth.name()
                )));
            }
        }

        // Align and validate bindings against network.loads()
        if bindings.len() != network.loads().len() {
            return Err(Error::new(
                &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                format!(
                    "simulation provides {} load bindings for {} network loads",
                    bindings.len(),
                    network.loads().len()
                ),
            ));
        }
        let mut binding_by_key: BTreeMap<String, McLoadSimulationBinding> = BTreeMap::new();
        for binding in bindings {
            let key = network.identifier_key(&binding.load);
            if binding_by_key.insert(key, binding).is_some() {
                return Err(sim_invalid("duplicate load simulation binding"));
            }
        }

        let mut ordered_bindings = Vec::with_capacity(network.loads().len());
        let mut compiled_loads = Vec::with_capacity(network.loads().len());
        let mut branch_base_pq_w_var = Vec::with_capacity(load_branches.len());
        let mut branch_actual_shares = Vec::with_capacity(load_branches.len());
        let mut branch_cursor = 0_usize;

        for load in network.loads() {
            let key = network.identifier_key(&load.name);
            let binding = binding_by_key.remove(&key).ok_or_else(|| {
                Error::new(
                    &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                    format!("missing simulation binding for load `{}`", load.name),
                )
            })?;
            if !binding.base_kw.is_finite() || !binding.base_kvar.is_finite() {
                return Err(sim_invalid(format!(
                    "load `{}` binding has nonfinite base_kw or base_kvar",
                    load.name
                )));
            }
            match binding.reactive_spec {
                McLoadReactiveSpec::Kilovars { kvar } => {
                    if !kvar.is_finite() {
                        return Err(sim_invalid(format!(
                            "load `{}` reactive_spec kvar must be finite",
                            load.name
                        )));
                    }
                }
                McLoadReactiveSpec::PowerFactor { pf } => {
                    if !pf.is_finite() || pf == 0.0 || pf.abs() > 1.0 {
                        return Err(sim_invalid(format!(
                            "load `{}` reactive_spec pf ({pf}) must be finite, nonzero, and in [-1, 1]",
                            load.name
                        )));
                    }
                }
            }

            let n_branches = load.p_nom.len();
            if load.q_nom.len() != n_branches {
                return Err(sim_invalid(format!(
                    "load `{}` q_nom length ({}) does not match p_nom length ({n_branches})",
                    load.name,
                    load.q_nom.len()
                )));
            }
            if load.p_nom.iter().any(|v| !v.is_finite())
                || load.q_nom.iter().any(|v| !v.is_finite())
            {
                return Err(sim_invalid(format!(
                    "load `{}` has nonfinite nominal branch power",
                    load.name
                )));
            }
            let net_p_w: f64 = load.p_nom.iter().sum();
            let net_q_var: f64 = load.q_nom.iter().sum();
            let bind_p_w = binding.base_kw * 1_000.0;
            let bind_q_var = binding.base_kvar * 1_000.0;
            let p_tol = 1e-6_f64.max(1e-9 * net_p_w.abs().max(bind_p_w.abs()));
            let q_tol = 1e-6_f64.max(1e-9 * net_q_var.abs().max(bind_q_var.abs()));
            if (net_p_w - bind_p_w).abs() > p_tol || (net_q_var - bind_q_var).abs() > q_tol {
                return Err(sim_invalid(format!(
                    "load `{}` binding base ({:.6} kW, {:.6} kvar) disagrees with network nominal branch sum ({:.6} kW, {:.6} kvar)",
                    load.name,
                    binding.base_kw,
                    binding.base_kvar,
                    net_p_w / 1_000.0,
                    net_q_var / 1_000.0,
                )));
            }

            let resolve_prof = |opt: &Option<String>, slot: &str| -> Result<Option<usize>, Error> {
                match opt {
                    None => Ok(None),
                    Some(name) => {
                        let p_key = network.identifier_key(name);
                        profile_index.get(&p_key).copied().map(Some).ok_or_else(|| {
                            sim_invalid(format!(
                                "load `{}` {slot} binding references unknown profile `{name}`",
                                load.name
                            ))
                        })
                    }
                }
            };

            let daily_idx = resolve_prof(&binding.daily_profile, "daily")?;
            let yearly_idx = resolve_prof(&binding.yearly_profile, "yearly")?;
            let duty_idx = resolve_prof(&binding.duty_profile, "duty")?;
            let growth_factor = match &binding.growth_profile {
                None => default_growth_factor,
                Some(g_name) => {
                    let g_key = network.identifier_key(g_name);
                    growth_index
                        .get(&g_key)
                        .map(|&(_, factor)| factor)
                        .ok_or_else(|| {
                            sim_invalid(format!(
                                "load `{}` growth binding references unknown growth profile `{g_name}`",
                                load.name
                            ))
                        })?
                }
            };

            #[allow(clippy::cast_precision_loss)]
            let even_share = 1.0 / (n_branches as f64);
            for (&p_w, &q_var) in load.p_nom.iter().zip(&load.q_nom) {
                branch_base_pq_w_var.push((p_w, q_var));
                let p_share = if net_p_w.abs() > 1e-12 {
                    p_w / net_p_w
                } else {
                    even_share
                };
                let q_share = if net_q_var.abs() > 1e-12 {
                    q_var / net_q_var
                } else {
                    even_share
                };
                branch_actual_shares.push((p_share, q_share));
            }

            let branch_range = branch_cursor..(branch_cursor + n_branches);
            debug_assert_eq!(load_branches[branch_range.clone()].len(), n_branches);
            branch_cursor += n_branches;

            compiled_loads.push(CompiledLoadEntry {
                branch_range,
                daily_idx,
                yearly_idx,
                duty_idx,
                growth_factor,
            });
            ordered_bindings.push(binding);
        }
        debug_assert_eq!(branch_cursor, load_branches.len());

        validate_observations(&network, &observations)?;

        Ok(Self {
            network,
            load_profiles,
            growth_profiles,
            bindings: ordered_bindings,
            settings,
            observations,
            capability_report,
            load_branches,
            branch_base_pq_w_var,
            branch_actual_shares,
            compiled_loads,
            final_clock,
        })
    }

    /// Import a restricted OpenDSS sequential simulation script with default options.
    ///
    /// Ordinary `powerio::parse` remains a static snapshot reader and never
    /// executes solves; this entry point decodes circuit/profile construction
    /// followed by ordered simulation settings and at most one `Solve`.
    ///
    /// # Errors
    /// Returns an [`Error`] if reading, DSS simulation extraction, or instance
    /// validation fails.
    pub fn from_dss_source(source: impl IntoSource) -> Result<PioModule<Self>, Error> {
        Self::from_dss_source_with_options(source, &DssSimulationImportOptions::default())
    }

    /// Import a restricted OpenDSS sequential simulation script with explicit
    /// [`DssSimulationImportOptions`].
    ///
    /// # Errors
    /// Returns an [`Error`] if reading, DSS simulation extraction, or instance
    /// validation fails.
    pub fn from_dss_source_with_options(
        source: impl IntoSource,
        options: &DssSimulationImportOptions,
    ) -> Result<PioModule<Self>, Error> {
        let source = source.into_source()?;
        let (extracted, diagnostics) = extract_dss_simulation(&source, options)?;
        let mode = match extracted.mode {
            DssSimulationMode::Daily => McSimulationMode::Daily,
            DssSimulationMode::Yearly => McSimulationMode::Yearly,
            DssSimulationMode::Dutycycle => McSimulationMode::Dutycycle,
            DssSimulationMode::Time => McSimulationMode::Time,
            _ => return Err(sim_invalid("unsupported extracted DSS simulation mode")),
        };
        let shape_class = match extracted.shape_class {
            DssShapeClass::Daily => McShapeClass::Daily,
            DssShapeClass::Yearly => McShapeClass::Yearly,
            DssShapeClass::Duty => McShapeClass::Duty,
            DssShapeClass::None => McShapeClass::None,
            _ => return Err(sim_invalid("unsupported extracted DSS shape class")),
        };
        let bindings = extracted
            .bindings
            .into_iter()
            .map(|b| {
                let reactive_spec = match b.reactive_spec {
                    DssLoadReactiveSpec::Kilovars { kvar } => McLoadReactiveSpec::Kilovars { kvar },
                    DssLoadReactiveSpec::PowerFactor { pf } => {
                        McLoadReactiveSpec::PowerFactor { pf }
                    }
                    _ => return Err(sim_invalid("unsupported extracted DSS reactive spec")),
                };
                let status = match b.status {
                    DssLoadStatus::Variable => McLoadStatus::Variable,
                    DssLoadStatus::Fixed => McLoadStatus::Fixed,
                    DssLoadStatus::Exempt => McLoadStatus::Exempt,
                    _ => return Err(sim_invalid("unsupported extracted DSS load status")),
                };
                Ok(McLoadSimulationBinding {
                    load: b.load,
                    enabled: b.enabled,
                    base_kw: b.base_kw,
                    base_kvar: b.base_kvar,
                    reactive_spec,
                    status,
                    daily_profile: b.daily_profile,
                    yearly_profile: b.yearly_profile,
                    duty_profile: b.duty_profile,
                    growth_profile: b.growth_profile,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;

        let settings = McSimulationSettings {
            mode,
            shape_class,
            initial_time: extracted.initial_time,
            step: extracted.step,
            step_count: extracted.step_count,
            year: extracted.year,
            load_multiplier: extracted.load_multiplier,
            default_growth_percent: extracted.default_growth_percent,
            controls_off: extracted.controls_off,
            control_mode_override_recorded: extracted.control_mode_override_recorded,
            load_law_policy: options.load_law_policy,
            compatibility_engine: extracted.compatibility_engine,
        };

        let sim = Self::new(
            extracted.network,
            extracted.load_profiles,
            extracted.growth_profiles,
            bindings,
            settings,
            vec![
                McObservationRequest::AllTerminalVoltages,
                McObservationRequest::SummaryEnergyAndLosses,
            ],
        )?;

        let source = match FormatId::new("dss") {
            Ok(fmt) => source.with_format(fmt),
            Err(_) => source,
        };
        let mut module = PioModule::parsed(sim, source, diagnostics)?;
        let history = HistoryEntry::new(
            HistoryId::new("h1")?,
            HistoryKind::Parse,
            "import_dss_sequential_simulation",
        )?
        .with_output_type("powerio.McSequentialSimulation")?;
        module.add_history_entry(history)?;
        Ok(module)
    }

    /// Borrowed shared [`MulticonductorNetwork`] handle.
    #[must_use]
    pub const fn network(&self) -> &MulticonductorNetwork {
        &self.network
    }

    /// Shared load profile registry.
    #[must_use]
    pub fn load_profiles(&self) -> &[DistLoadProfile] {
        &self.load_profiles
    }

    /// Shared growth profile registry.
    #[must_use]
    pub fn growth_profiles(&self) -> &[DistGrowthProfile] {
        &self.growth_profiles
    }

    /// Compiled per-load simulation bindings aligned to `network().loads()`.
    #[must_use]
    pub fn bindings(&self) -> &[McLoadSimulationBinding] {
        &self.bindings
    }

    /// Run-wide simulation settings.
    #[must_use]
    pub const fn settings(&self) -> &McSimulationSettings {
        &self.settings
    }

    /// Requested observation channels.
    #[must_use]
    pub fn observations(&self) -> &[McObservationRequest] {
        &self.observations
    }

    /// Electrical capability qualification report (including inactive controls
    /// and source equivalents).
    #[must_use]
    pub const fn capability_report(&self) -> &SimulationCapabilityReport {
        &self.capability_report
    }

    /// Pre-resolved canonical load branches in `network().loads()` and branch order.
    #[must_use]
    pub fn load_branches(&self) -> &[LoadBranch] {
        &self.load_branches
    }

    /// Simulation clock after all `step_count` requested steps succeed (`t0 + N * dt`).
    #[must_use]
    pub const fn clock_after_run(&self) -> SimulationInstant {
        self.final_clock
    }

    /// Replace the requested observation channels after validating all targets
    /// against `self.network()`.
    ///
    /// # Errors
    /// Returns `BUILD.INSTANCE.SHAPE_MISMATCH` if an observation names an
    /// unknown bus, terminal, source, load, line, or transformer.
    pub fn with_observations(
        mut self,
        observations: Vec<McObservationRequest>,
    ) -> Result<Self, Error> {
        validate_observations(&self.network, &observations)?;
        self.observations = observations;
        Ok(self)
    }

    /// Rebind this simulation specification onto an updated [`MulticonductorNetwork`].
    ///
    /// # Errors
    /// Returns an [`Error`] if the updated network fails capability or binding checks.
    pub fn with_network(self, network: MulticonductorNetwork) -> Result<Self, Error> {
        Self::new(
            network,
            self.load_profiles,
            self.growth_profiles,
            self.bindings,
            self.settings,
            self.observations,
        )
    }

    /// Compute the sample instant, step duration, and post-step clock for zero-based
    /// `step_index` in `0..settings().step_count`.
    ///
    /// - `Daily` / `Yearly` / `Dutycycle`: `sample_time = t0 + (step_index + 1) * dt`,
    ///   `next_clock = t0 + (step_index + 1) * dt`.
    /// - `Time`: `sample_time = t0 + step_index * dt`,
    ///   `next_clock = t0 + (step_index + 1) * dt`.
    ///
    /// # Errors
    /// Returns `BUILD.INSTANCE.SIMULATION_INVALID` if `step_index >= step_count`.
    pub fn step_schedule(&self, step_index: u64) -> Result<McStepSchedule, Error> {
        if step_index >= self.settings.step_count {
            return Err(sim_invalid(format!(
                "step_index {step_index} is outside 0..{}",
                self.settings.step_count
            )));
        }
        let next_clock = self
            .settings
            .initial_time
            .checked_advance(self.settings.step, step_index + 1)?;
        let sample_time = match self.settings.mode {
            McSimulationMode::Daily | McSimulationMode::Yearly | McSimulationMode::Dutycycle => {
                next_clock
            }
            McSimulationMode::Time => self
                .settings
                .initial_time
                .checked_advance(self.settings.step, step_index)?,
        };
        Ok(McStepSchedule {
            step_index,
            sample_time,
            interval_duration: self.settings.step,
            next_clock,
        })
    }

    /// Evaluate effective nominal load-branch `(P, Q)` in Watts and vars at
    /// `sample_time` into a caller-supplied slice aligned to [`Self::load_branches`].
    ///
    /// Performs zero heap allocations, mutates no network base powers, and
    /// preserves each branch's share of the network's nominal `p_nom`/`q_nom`
    /// distribution (falling back to an even split when a load's nominal sum is zero).
    ///
    /// # Errors
    /// Returns `BUILD.INSTANCE.SHAPE_MISMATCH` if `out_branch_pq_w_var.len() != load_branches().len()`,
    /// or `BUILD.INSTANCE.SIMULATION_INVALID` if evaluated branch power overflows to nonfinite.
    pub fn evaluate_loads_into(
        &self,
        sample_time: SimulationInstant,
        out_branch_pq_w_var: &mut [(f64, f64)],
    ) -> Result<(), Error> {
        if out_branch_pq_w_var.len() != self.load_branches.len() {
            return Err(Error::new(
                &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                format!(
                    "output buffer has length {}; expected {} load branches",
                    out_branch_pq_w_var.len(),
                    self.load_branches.len()
                ),
            ));
        }

        let active_class = self.settings.shape_class;
        for (binding, compiled) in self.bindings.iter().zip(&self.compiled_loads) {
            let range = compiled.branch_range.clone();
            if !binding.enabled {
                out_branch_pq_w_var[range].fill((0.0, 0.0));
                continue;
            }

            let effective_load_mult = match binding.status {
                McLoadStatus::Fixed => 1.0,
                McLoadStatus::Variable => self.settings.load_multiplier,
                McLoadStatus::Exempt => match self.settings.mode {
                    McSimulationMode::Yearly => self.settings.load_multiplier,
                    McSimulationMode::Daily
                    | McSimulationMode::Dutycycle
                    | McSimulationMode::Time => 1.0,
                },
            };

            let profile_idx = match active_class {
                McShapeClass::Daily => compiled.daily_idx,
                McShapeClass::Yearly => compiled.yearly_idx,
                McShapeClass::Duty => compiled.duty_idx.or(compiled.daily_idx),
                McShapeClass::None => None,
            };

            if binding.status == McLoadStatus::Fixed {
                write_scaled_branches(
                    &binding.load,
                    sample_time,
                    &self.branch_base_pq_w_var[range.clone()],
                    compiled.growth_factor,
                    compiled.growth_factor,
                    &mut out_branch_pq_w_var[range],
                )?;
            } else if let Some(p_idx) = profile_idx {
                let profile = &self.load_profiles[p_idx];
                let sample = profile.evaluate(sample_time);
                match profile.meaning() {
                    DistProfileMeaning::ActualKilowattsKilovars => {
                        let kw = sample.p;
                        // In OpenDSS Load.SetNominalLoad (`ShapeFactor.im <> 0`), both an
                        // omitted Q channel and a zero Q sample derive reactive power from
                        // PF when `PFSpecified` is true, and yield 0.0 otherwise.
                        let kvar = match sample.q {
                            Some(q) if q != 0.0 => q,
                            _ => match binding.reactive_spec {
                                McLoadReactiveSpec::PowerFactor { pf } => {
                                    kw * calc_reactive_ratio(pf, ReactiveRatioForm::OpenDss)
                                }
                                McLoadReactiveSpec::Kilovars { .. } => 0.0,
                            },
                        };
                        write_scaled_branches(
                            &binding.load,
                            sample_time,
                            &self.branch_actual_shares[range.clone()],
                            kw * 1_000.0,
                            kvar * 1_000.0,
                            &mut out_branch_pq_w_var[range],
                        )?;
                    }
                    DistProfileMeaning::Multiplier => {
                        let scale = effective_load_mult * compiled.growth_factor;
                        let p_scale = sample.p * scale;
                        let q_scale = sample.q.unwrap_or(sample.p) * scale;
                        write_scaled_branches(
                            &binding.load,
                            sample_time,
                            &self.branch_base_pq_w_var[range.clone()],
                            p_scale,
                            q_scale,
                            &mut out_branch_pq_w_var[range],
                        )?;
                    }
                    _ => {
                        return Err(sim_invalid("unsupported load profile meaning"));
                    }
                }
            } else {
                let scale = effective_load_mult * compiled.growth_factor;
                write_scaled_branches(
                    &binding.load,
                    sample_time,
                    &self.branch_base_pq_w_var[range.clone()],
                    scale,
                    scale,
                    &mut out_branch_pq_w_var[range],
                )?;
            }
        }

        Ok(())
    }

    /// Evaluate effective nominal load-branch powers in Watts and vars at `sample_time`.
    ///
    /// # Errors
    /// Returns `BUILD.INSTANCE.SIMULATION_INVALID` if any evaluated branch power
    /// overflows to nonfinite.
    pub fn evaluate_loads_at(
        &self,
        sample_time: SimulationInstant,
    ) -> Result<Vec<EffectiveLoadBranchPower>, Error> {
        let mut buf = vec![(0.0_f64, 0.0_f64); self.load_branches.len()];
        self.evaluate_loads_into(sample_time, &mut buf)?;
        Ok(self
            .load_branches
            .iter()
            .zip(buf)
            .map(|(branch, (p_w, q_var))| EffectiveLoadBranchPower {
                branch: branch.id.clone(),
                p_w,
                q_var,
            })
            .collect())
    }

    /// Construct the reversible [`FixedStateProjection`] over `self.network()`.
    ///
    /// # Errors
    /// Returns an [`Error`] if capability qualification fails.
    pub fn fixed_state_projection(&self) -> Result<(FixedStateProjection, Vec<Diagnostic>), Error> {
        project_fixed_state_network(
            &self.network,
            self.settings.controls_off,
            self.settings.load_law_policy,
        )
    }

    /// Project a single `sample_time` into a static [`McAcPfInstance`] using
    /// [`Self::fixed_state_projection`] and [`Self::evaluate_loads_into`],
    /// reporting discarded sequential schedules via `TRANSFORM.INSTANCE.DATA_DISCARDED`.
    ///
    /// # Errors
    /// Returns an [`Error`] if load evaluation, fixed-state projection, or
    /// `McAcPfInstance` construction fails.
    pub fn to_mc_ac_pf_at(
        &self,
        sample_time: SimulationInstant,
    ) -> Result<(McAcPfInstance, Vec<Diagnostic>), Error> {
        let mut pq = vec![(0.0_f64, 0.0_f64); self.load_branches.len()];
        self.evaluate_loads_into(sample_time, &mut pq)?;
        let (projection, mut diagnostics) = self.fixed_state_projection()?;
        let mut net = projection.into_network();
        for (load, compiled) in net.loads_mut().iter_mut().zip(&self.compiled_loads) {
            // The sampled P and Q vary independently, so the source power
            // factor no longer describes the load; the DSS writer would
            // otherwise prefer it over `q_nom`.
            load.extras.remove("pf");
            for (idx, &(p_w, q_var)) in pq[compiled.branch_range.clone()].iter().enumerate() {
                load.p_nom[idx] = p_w;
                load.q_nom[idx] = q_var;
            }
        }
        diagnostics.push(transform_discarded(&format!(
            "projected McSequentialSimulation at {sample_time} to a single fixed-state McAcPfInstance, discarding multi-step profiles and run settings"
        )));
        let pf = McAcPfInstance::from_network(net)?;
        Ok((pf, diagnostics))
    }
}

fn validate_observations(
    network: &MulticonductorNetwork,
    observations: &[McObservationRequest],
) -> Result<(), Error> {
    let source_keys: BTreeSet<String> = network
        .sources()
        .iter()
        .map(|s| network.identifier_key(&s.name))
        .collect();
    let load_keys: BTreeSet<String> = network
        .loads()
        .iter()
        .map(|l| network.identifier_key(&l.name))
        .collect();
    let line_keys: BTreeSet<String> = network
        .lines()
        .iter()
        .map(|l| network.identifier_key(&l.name))
        .collect();
    let xfmr_keys: BTreeSet<String> = network
        .transformers()
        .iter()
        .map(|t| network.identifier_key(&t.name))
        .collect();

    for obs in observations {
        match obs {
            McObservationRequest::AllTerminalVoltages
            | McObservationRequest::SummaryEnergyAndLosses => {}
            McObservationRequest::TerminalVoltages { terminals } => {
                for (bus_id, term) in terminals {
                    let bus = network.bus(bus_id).ok_or_else(|| {
                        Error::new(
                            &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                            format!(
                                "observation TerminalVoltages references unknown bus `{bus_id}`"
                            ),
                        )
                    })?;
                    if !bus.terminals.iter().any(|t| t == term) {
                        return Err(Error::new(
                            &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                            format!(
                                "observation TerminalVoltages references unknown terminal `{bus_id}/{term}`"
                            ),
                        ));
                    }
                }
            }
            McObservationRequest::SourcePowers { sources } => {
                for s in sources {
                    if !source_keys.contains(&network.identifier_key(s)) {
                        return Err(Error::new(
                            &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                            format!("observation SourcePowers references unknown source `{s}`"),
                        ));
                    }
                }
            }
            McObservationRequest::LoadPowers { loads } => {
                for l in loads {
                    if !load_keys.contains(&network.identifier_key(l)) {
                        return Err(Error::new(
                            &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                            format!("observation LoadPowers references unknown load `{l}`"),
                        ));
                    }
                }
            }
            McObservationRequest::LineFlows { lines } => {
                for l in lines {
                    if !line_keys.contains(&network.identifier_key(l)) {
                        return Err(Error::new(
                            &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                            format!("observation LineFlows references unknown line `{l}`"),
                        ));
                    }
                }
            }
            McObservationRequest::TransformerFlows { transformers } => {
                for t in transformers {
                    if !xfmr_keys.contains(&network.identifier_key(t)) {
                        return Err(Error::new(
                            &codes::BUILD_INSTANCE_SHAPE_MISMATCH,
                            format!(
                                "observation TransformerFlows references unknown transformer `{t}`"
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn write_scaled_branches(
    load_name: &str,
    sample_time: SimulationInstant,
    base_pq_w_var: &[(f64, f64)],
    p_scale: f64,
    q_scale: f64,
    out_pq_w_var: &mut [(f64, f64)],
) -> Result<(), Error> {
    for (slot, &(base_p_w, base_q_var)) in out_pq_w_var.iter_mut().zip(base_pq_w_var) {
        let branch_p_w = base_p_w * p_scale;
        let branch_q_var = base_q_var * q_scale;
        if !branch_p_w.is_finite() || !branch_q_var.is_finite() {
            return Err(sim_invalid(format!(
                "load `{load_name}` produced nonfinite branch power ({branch_p_w} W, {branch_q_var} var) at {sample_time}"
            )));
        }
        *slot = (branch_p_w, branch_q_var);
    }
    Ok(())
}

fn sim_invalid(message: impl Into<String>) -> Error {
    Error::new(&codes::BUILD_INSTANCE_SIMULATION_INVALID, message)
}

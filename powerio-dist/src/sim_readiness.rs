//! Sequential simulation electrical capability qualification, source
//! decomposition provenance, and reversible fixed-state network projection.

use std::collections::{BTreeMap, BTreeSet};

use powerio_core::{ComponentId, Diagnostic, Error};
use serde::{Deserialize, Serialize};

use crate::diagnostics::codes as C;
use crate::load_branch::resolve_network_load_branches;
use crate::model::{DistLoad, DistLoadVoltageModel, MulticonductorNetwork, UntypedObject};
use crate::readiness::{ReadinessSeverity, audit_electrical_readiness};

const PASSIVE_UNTYPED_CLASSES: &[&str] = &[
    "linecode",
    "loadshape",
    "tshape",
    "priceshape",
    "growthshape",
    "spectrum",
    "wiredata",
    "cndata",
    "tsdata",
    "linegeometry",
    "linespacing",
    "xfmrcode",
];

const SOURCE_BENIGN_METADATA: &[&str] = &["basekv", "angle", "pu", "basemva", "nominal_phase_kv"];

/// Load voltage-law qualification tier for multiconductor sequential simulations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LoadLawQualificationPolicy {
    /// Strict OpenDSS compatibility subset: DSS `model=1` (`BoundedZip`
    /// constant-power with finite `0 < v_low_pu < v_min_pu <= v_max_pu` and
    /// `cutoff_pu == 0`) and `model=2` (`ConstantImpedance`), each with explicit
    /// positive per-branch `v_nom`.
    #[default]
    QualifiedDssSubset,
    /// Native solver load laws (`ConstantPower`, `ConstantCurrent`,
    /// `ConstantImpedance`, `Zip`, `Exponential`, and their bounded forms) with
    /// validated per-branch parameters.
    NativeSolverLaws,
}

/// One component-scoped finding in a [`SimulationCapabilityReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct SimulationCapabilityFinding {
    /// Finding severity (`Blocker` or `Warning`).
    pub severity: ReadinessSeverity,
    /// Stable machine-readable finding code (`SIM_READINESS.*` or `READINESS.*`).
    pub code: String,
    /// Typed component identity when the finding applies to a specific element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<ComponentId>,
    /// Human-readable description.
    pub message: String,
    /// Recommended remediation when blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

impl SimulationCapabilityFinding {
    /// Construct a capability finding.
    #[must_use]
    pub fn new(
        severity: ReadinessSeverity,
        code: impl Into<String>,
        component: Option<ComponentId>,
        message: impl Into<String>,
        action: Option<String>,
    ) -> Self {
        Self {
            severity,
            code: code.into(),
            component,
            message: message.into(),
            action,
        }
    }
}

/// Retained regulator, capacitor, or switch controller definition verified
/// inactive because simulation controls are explicitly off and physical
/// equipment states are known.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct InactiveControlRecord {
    /// Lowercase OpenDSS controller class (`"regcontrol"`, `"capcontrol"`, or `"swtcontrol"`).
    pub class: String,
    /// Controller object name.
    pub name: String,
    /// Controlled physical device (`"transformer.<name>"`, `"capacitor.<name>"`, or `"line.<name>"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_element: Option<String>,
    /// Original raw controller property assignments.
    pub props: Vec<(Option<String>, String)>,
}

/// Provenance mapping from a physical source to its lowered ideal `VoltageSource`
/// and optional series Thevenin impedance branch in [`MulticonductorNetwork`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct SourceEquivalentMap {
    /// Physical source name (e.g. `"source"` for `Vsource.source`).
    pub name: String,
    /// Physical terminal bus connected to the feeder.
    pub physical_bus: String,
    /// Physical phase terminals on `physical_bus`.
    pub physical_terminals: Vec<String>,
    /// Explicit return terminal when non-ground, or `None` when earth-referenced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_terminal: Option<String>,
    /// Whether every source constraint is referenced to ground/earth.
    pub is_earth_referenced: bool,
    /// Bus hosting the lowered ideal `VoltageSource` record(s).
    pub emf_bus: String,
    /// Synthetic Thevenin impedance `DistLine` name when finite source impedance
    /// was decomposed, or `None` for a direct ideal source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance_line: Option<String>,
    /// Names of lowered `VoltageSource` records in `MulticonductorNetwork::sources()`.
    pub ideal_sources: Vec<String>,
}

/// Structured electrical capability report for multiconductor sequential simulation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct SimulationCapabilityReport {
    /// Blockers and warnings discovered while auditing the network.
    pub findings: Vec<SimulationCapabilityFinding>,
    /// Recognized inactive controllers retained as metadata under `controls_off`.
    pub inactive_controls: Vec<InactiveControlRecord>,
    /// Physical-to-lowered source provenance mappings.
    pub source_equivalents: Vec<SourceEquivalentMap>,
}

impl SimulationCapabilityReport {
    /// `true` when no `ReadinessSeverity::Blocker` findings are present.
    #[must_use]
    pub fn is_qualified(&self) -> bool {
        !self
            .findings
            .iter()
            .any(|f| f.severity == ReadinessSeverity::Blocker)
    }

    /// Iterator over blocking findings.
    pub fn blockers(&self) -> impl Iterator<Item = &SimulationCapabilityFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == ReadinessSeverity::Blocker)
    }

    /// Iterator over warning findings.
    pub fn warnings(&self) -> impl Iterator<Item = &SimulationCapabilityFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == ReadinessSeverity::Warning)
    }
}

/// Reversible fixed-state network projection for downstream fixed-operator solvers.
///
/// Separates recognized inactive controller definitions (`regcontrol`,
/// `capcontrol`, passive `swtcontrol`) out of `MulticonductorNetwork::untyped_objects()`
/// without claiming controls settled, while preserving exact indices so
/// [`Self::restore_network`] recovers the original untyped table losslessly.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FixedStateProjection {
    network: MulticonductorNetwork,
    inactive_controls: Vec<InactiveControlRecord>,
    source_equivalents: Vec<SourceEquivalentMap>,
    removed_untyped: Vec<(usize, UntypedObject)>,
}

impl FixedStateProjection {
    /// Projected fixed-state network with recognized inactive controllers moved to
    /// [`Self::inactive_controls`].
    #[must_use]
    pub const fn network(&self) -> &MulticonductorNetwork {
        &self.network
    }

    /// Consume the projection and return the projected [`MulticonductorNetwork`].
    #[must_use]
    pub fn into_network(self) -> MulticonductorNetwork {
        self.network
    }

    /// Inactive controller definitions separated during projection.
    #[must_use]
    pub fn inactive_controls(&self) -> &[InactiveControlRecord] {
        &self.inactive_controls
    }

    /// Physical-to-synthetic source mappings on the network.
    #[must_use]
    pub fn source_equivalents(&self) -> &[SourceEquivalentMap] {
        &self.source_equivalents
    }

    /// Reconstruct a [`MulticonductorNetwork`] with every separated inactive
    /// controller restored to its exact original position in `untyped_objects()`.
    #[must_use]
    pub fn restore_network(&self) -> MulticonductorNetwork {
        if self.removed_untyped.is_empty() {
            return self.network.clone();
        }
        let mut restored = self.network.clone();
        let untyped = restored.untyped_objects_mut();
        for (original_idx, obj) in &self.removed_untyped {
            let pos = (*original_idx).min(untyped.len());
            untyped.insert(pos, obj.clone());
        }
        restored
    }
}

/// Audit `network` for controls-off multiconductor sequential simulation.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn audit_simulation_capability(
    network: &MulticonductorNetwork,
    controls_off: bool,
    load_policy: LoadLawQualificationPolicy,
) -> SimulationCapabilityReport {
    let mut findings = Vec::new();
    let base = audit_electrical_readiness(network);
    for f in base.findings {
        let comp = parse_readiness_element(&f.element);
        findings.push(SimulationCapabilityFinding::new(
            f.severity, f.code, comp, f.message, None,
        ));
    }

    if !controls_off {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.CONTROL.CONTROLS_NOT_OFF",
            None,
            "sequential simulation requires controls to be explicitly off",
            Some("set controlmode=off after mode selection or pass an explicit controls-off override".into()),
        ));
    }

    // Sources and island coverage
    if network.sources().is_empty() {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.SOURCE.MISSING",
            None,
            "network declares no voltage source",
            Some("declare a fixed earth-referenced circuit or voltage source".into()),
        ));
    }
    let source_equivalents = derive_source_equivalents(network);
    for source in network.sources() {
        let comp = ComponentId::new("voltage_source", &source.name).ok();
        if let Some(ref reference) = source.reference_terminal {
            let is_grounded = reference == "0"
                || network
                    .bus(&source.bus)
                    .is_some_and(|b| b.grounded.iter().any(|g| g == reference));
            if !is_grounded {
                findings.push(SimulationCapabilityFinding::new(
                    ReadinessSeverity::Blocker,
                    "SIM_READINESS.SOURCE.FLOATING_REFERENCE",
                    comp.clone(),
                    format!(
                        "source `{}` constrains floating reference terminal `{reference}` on bus `{}`",
                        source.name, source.bus
                    ),
                    Some("connect the source return to a grounded terminal; floating voltage constraints are not grounded implicitly".into()),
                ));
            }
        }
        for key in source.extras.keys() {
            let lower = key.to_ascii_lowercase();
            if matches!(lower.as_str(), "daily" | "yearly" | "duty") {
                findings.push(SimulationCapabilityFinding::new(
                    ReadinessSeverity::Blocker,
                    "SIM_READINESS.SOURCE.TIME_VARYING_UNSUPPORTED",
                    comp.clone(),
                    format!(
                        "source `{}` specifies time-varying profile property `{key}`",
                        source.name
                    ),
                    Some("remove source daily/yearly/duty schedules; source phasors are fixed in this milestone".into()),
                ));
            } else if !SOURCE_BENIGN_METADATA.contains(&lower.as_str()) {
                findings.push(SimulationCapabilityFinding::new(
                    ReadinessSeverity::Blocker,
                    "SIM_READINESS.SOURCE.IMPEDANCE_UNNORMALIZED",
                    comp.clone(),
                    format!(
                        "source `{}` retains unnormalized property `{key}`",
                        source.name
                    ),
                    Some("lower finite source impedance to an explicit series branch before simulation".into()),
                ));
            }
        }
    }

    check_island_coverage(network, &mut findings);

    // Loads: branch mapping + load voltage law qualification
    if let Err(err) = resolve_network_load_branches(network) {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.LOAD.CONNECTION_UNSUPPORTED",
            None,
            err.to_string(),
            Some(
                "use supported single-phase, wye, explicit-neutral wye, or delta load connections"
                    .into(),
            ),
        ));
    }
    for load in network.loads() {
        qualify_load_law(load, load_policy, &mut findings);
        qualify_load_neutral_impedance(network, load, &mut findings);
    }

    // Active DER, switches, shunts, and control profiles
    for generator in network.generators() {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.DER.GENERATOR_UNSUPPORTED",
            ComponentId::new("generator", &generator.name).ok(),
            format!(
                "generator `{}` is outside the passive controls-off sequential subset",
                generator.name
            ),
            Some("omit generator dispatch objects from controls-off load simulation".into()),
        ));
    }
    for ibr in network.ibrs() {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.DER.IBR_UNSUPPORTED",
            ComponentId::new("ibr", &ibr.name).ok(),
            format!(
                "inverter-based resource `{}` is outside the passive controls-off sequential subset",
                ibr.name
            ),
            Some("omit PVSystem and inverter dispatch objects from controls-off load simulation".into()),
        ));
    }
    for profile in network.control_profiles() {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.CONTROL.ACTIVE_PROFILE_UNSUPPORTED",
            ComponentId::new("control_profile", &profile.name).ok(),
            format!(
                "active control profile `{}` cannot run when controls are off",
                profile.name
            ),
            Some("remove active inverter control profiles".into()),
        ));
    }
    for sw in network.switches() {
        if !sw.open {
            findings.push(SimulationCapabilityFinding::new(
                ReadinessSeverity::Blocker,
                "SIM_READINESS.SWITCH.CLOSED_UNSUPPORTED",
                ComponentId::new("switch", &sw.name).ok(),
                format!(
                    "closed ideal switch `{}` is outside the fixed-admittance simulation subset",
                    sw.name
                ),
                Some("represent closed links as finite-impedance lines or merge buses".into()),
            ));
        }
    }
    for shunt in network.shunts() {
        if let Some(prop) = ["states", "numsteps", "cmatrix", "cuf", "r", "xl", "harm"]
            .iter()
            .find(|p| shunt.extras.contains_key(**p))
        {
            findings.push(SimulationCapabilityFinding::new(
                ReadinessSeverity::Blocker,
                "SIM_READINESS.SHUNT.UNNORMALIZED",
                ComponentId::new("shunt", &shunt.name).ok(),
                format!(
                    "shunt `{}` retains unnormalized property `{prop}`",
                    shunt.name
                ),
                Some("normalize capacitor step parameters to fixed admittance".into()),
            ));
        }
    }

    // Untyped objects & inactive controller classification
    let mut inactive_controls = Vec::new();
    for obj in network.untyped_objects() {
        classify_untyped_object(
            network,
            obj,
            controls_off,
            &mut inactive_controls,
            &mut findings,
        );
    }

    SimulationCapabilityReport {
        findings,
        inactive_controls,
        source_equivalents,
    }
}

/// Require that `network` has zero blocking findings in [`audit_simulation_capability`].
///
/// # Errors
/// Returns `BUILD.DIST.SIMULATION_CAPABILITY_BLOCKED` describing the first blocker.
pub fn require_simulation_capability(
    network: &MulticonductorNetwork,
    controls_off: bool,
    load_policy: LoadLawQualificationPolicy,
) -> Result<SimulationCapabilityReport, Error> {
    let report = audit_simulation_capability(network, controls_off, load_policy);
    if let Some(blocker) = report.blockers().next() {
        let mut diag = Diagnostic::of(
            &C::BUILD_DIST_SIMULATION_CAPABILITY_BLOCKED,
            format!("{}: {}", blocker.code, blocker.message),
        );
        if let Some(ref action) = blocker.action {
            diag = diag.with_suggested_action(action.clone());
        }
        return Err(Error::new(
            &C::BUILD_DIST_SIMULATION_CAPABILITY_BLOCKED,
            format!("{}: {}", blocker.code, blocker.message),
        )
        .with_diagnostics(vec![diag]));
    }
    Ok(report)
}

/// Construct a reversible [`FixedStateProjection`] when `network` passes
/// [`require_simulation_capability`].
///
/// # Errors
/// Returns `BUILD.DIST.SIMULATION_CAPABILITY_BLOCKED` if `controls_off` is `false`
/// or any electrical capability blocker is present.
pub fn project_fixed_state_network(
    network: &MulticonductorNetwork,
    controls_off: bool,
    load_policy: LoadLawQualificationPolicy,
) -> Result<(FixedStateProjection, Vec<Diagnostic>), Error> {
    let report = require_simulation_capability(network, controls_off, load_policy)?;
    let mut projected = network.clone();
    let mut removed_untyped = Vec::new();

    if !report.inactive_controls.is_empty() {
        let mut retained = Vec::with_capacity(projected.untyped_objects().len());
        for (idx, obj) in projected.untyped_objects().iter().cloned().enumerate() {
            if is_recognized_inactive_controller(&obj) {
                removed_untyped.push((idx, obj));
            } else {
                retained.push(obj);
            }
        }
        *projected.untyped_objects_mut() = retained;
    }

    let mut diagnostics = Vec::new();
    if !removed_untyped.is_empty() {
        let names = report
            .inactive_controls
            .iter()
            .map(|c| format!("{}.{}", c.class, c.name))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostics.push(Diagnostic::of(
            &C::TRANSFORM_DIST_FIXED_STATE_PROJECTED,
            format!(
                "separated {} inactive controller definition(s) ({names}) into FixedStateProjection provenance without executing control actions",
                removed_untyped.len()
            ),
        ));
    }

    Ok((
        FixedStateProjection {
            network: projected,
            inactive_controls: report.inactive_controls,
            source_equivalents: report.source_equivalents,
            removed_untyped,
        },
        diagnostics,
    ))
}

fn is_disabled_untyped(obj: &UntypedObject) -> bool {
    obj.props
        .iter()
        .rev()
        .find(|(k, _)| {
            k.as_deref()
                .is_some_and(|k| k.eq_ignore_ascii_case("enabled"))
        })
        .is_some_and(|(_, v)| v.eq_ignore_ascii_case("no") || v.eq_ignore_ascii_case("false"))
}

fn is_recognized_inactive_controller(obj: &UntypedObject) -> bool {
    let cls = obj.class.to_ascii_lowercase();
    match cls.as_str() {
        // `tapnum` sets the controlled transformer's tap when assigned, a
        // physical state change the projection does not replay.
        "regcontrol" => find_prop(obj, &["tapnum"]).is_none(),
        "capcontrol" => true,
        "swtcontrol" => !obj.props.iter().any(|(k, _)| {
            k.as_deref().is_some_and(|k| {
                k.eq_ignore_ascii_case("state") || k.eq_ignore_ascii_case("action")
            })
        }),
        _ => false,
    }
}

fn find_prop<'a>(obj: &'a UntypedObject, names: &[&str]) -> Option<&'a str> {
    obj.props
        .iter()
        .rev()
        .find(|(k, _)| {
            k.as_deref().is_some_and(|key| {
                names
                    .iter()
                    .any(|candidate| key.eq_ignore_ascii_case(candidate))
            })
        })
        .map(|(_, v)| v.as_str())
}

/// Classifies a Monitor, EnergyMeter, or Sensor. Each only records the
/// solution, so it stays in the network as a source record. The exception is
/// an EnergyMeter `action=` that rescales the loads of its zone (Allocate) or
/// merges the zone's lines (Reduce) while the script is read.
fn classify_recorder(
    cls: &str,
    obj: &UntypedObject,
    comp: Option<ComponentId>,
) -> SimulationCapabilityFinding {
    if cls == "energymeter"
        && let Some((_, value)) = obj
            .props
            .iter()
            .find(|(key, value)| meter_value_may_change_circuit(key.as_deref(), value))
    {
        return SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.OBSERVATION.METER_ACTION_UNSUPPORTED",
            comp,
            format!(
                "EnergyMeter `{}` states `{value}`, which is not a known reporting action; the Allocate and Reduce actions change the circuit",
                obj.name
            ),
            Some(
                "remove the meter action and state the resulting loads and lines in the script"
                    .into(),
            ),
        );
    }
    SimulationCapabilityFinding::new(
        ReadinessSeverity::Warning,
        "SIM_READINESS.OBSERVATION.NATIVE_METER_RETAINED",
        comp,
        format!(
            "`{}.{}` is retained as a source record and produces no output; request observation channels on McSequentialSimulation instead",
            obj.class, obj.name
        ),
        None,
    )
}

/// Whether an EnergyMeter assignment can hold an action other than Clear,
/// Save, TakeSample, or ZoneDump. OpenDSS reads an abbreviated property name
/// and only the first letter of the action. An unnamed value has lost its
/// position, so it passes only as a monitored element, a terminal number, or
/// one of those actions.
fn meter_value_may_change_circuit(key: Option<&str>, value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    let reports = value.starts_with(['c', 's', 't', 'z']);
    if let Some(key) = key {
        return !key.is_empty() && "action".starts_with(&key.to_ascii_lowercase()) && !reports;
    }
    let element = value.split_once('.').is_some_and(|(class, _)| {
        matches!(
            class,
            "line" | "transformer" | "autotrans" | "reactor" | "capacitor"
        )
    });
    !(reports || element || value.parse::<u32>().is_ok())
}

#[allow(clippy::too_many_lines)]
fn classify_untyped_object(
    network: &MulticonductorNetwork,
    obj: &UntypedObject,
    controls_off: bool,
    inactive_controls: &mut Vec<InactiveControlRecord>,
    findings: &mut Vec<SimulationCapabilityFinding>,
) {
    let cls = obj.class.to_ascii_lowercase();
    if PASSIVE_UNTYPED_CLASSES.contains(&cls.as_str()) {
        return;
    }
    if cls == "line" && is_disabled_untyped(obj) {
        return;
    }
    let comp = ComponentId::new(&cls, &obj.name).ok();
    if matches!(cls.as_str(), "monitor" | "energymeter" | "sensor") {
        findings.push(classify_recorder(&cls, obj, comp));
        return;
    }
    if cls == "regcontrol" && find_prop(obj, &["tapnum"]).is_some() {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.CONTROL.TAP_ASSIGNMENT_UNSUPPORTED",
            comp,
            format!(
                "RegControl `{}` assigns `tapnum`, which moves its transformer's tap; the fixed-state projection does not replay it",
                obj.name
            ),
            Some("state the tap on the transformer with taps= and remove tapnum=".into()),
        ));
        return;
    }
    if is_recognized_inactive_controller(obj) {
        if !controls_off {
            findings.push(SimulationCapabilityFinding::new(
                ReadinessSeverity::Blocker,
                "SIM_READINESS.CONTROL.ACTIVE_CONTROLLER_UNSUPPORTED",
                comp,
                format!(
                    "controller `{}.{}` cannot execute automatically; controls must be explicitly off",
                    obj.class, obj.name
                ),
                Some("set controlmode=off with explicit fixed tap/capacitor states".into()),
            ));
            return;
        }
        // Verify controlled physical equipment exists so its fixed physical state is known.
        let target_check = match cls.as_str() {
            "regcontrol" => {
                let xfmr = find_prop(obj, &["transformer"]).or_else(|| {
                    obj.props
                        .first()
                        .and_then(|(k, v)| k.is_none().then_some(v.as_str()))
                });
                match xfmr {
                    Some(t)
                        if network
                            .transformers()
                            .iter()
                            .any(|x| x.name.eq_ignore_ascii_case(t)) =>
                    {
                        Ok(Some(format!("transformer.{t}")))
                    }
                    Some(t) => Err(format!(
                        "RegControl `{}` references missing transformer `{t}`",
                        obj.name
                    )),
                    None => Err(format!(
                        "RegControl `{}` omits controlled transformer",
                        obj.name
                    )),
                }
            }
            "capcontrol" => {
                let cap = find_prop(obj, &["capacitor"]).or_else(|| {
                    obj.props
                        .first()
                        .and_then(|(k, v)| k.is_none().then_some(v.as_str()))
                });
                match cap {
                    Some(c)
                        if network
                            .capacitors()
                            .iter()
                            .any(|x| x.name.eq_ignore_ascii_case(c))
                            || network
                                .shunts()
                                .iter()
                                .any(|x| x.name.eq_ignore_ascii_case(c)) =>
                    {
                        Ok(Some(format!("capacitor.{c}")))
                    }
                    Some(c) => Err(format!(
                        "CapControl `{}` references missing capacitor `{c}`",
                        obj.name
                    )),
                    None => Err(format!(
                        "CapControl `{}` omits controlled capacitor",
                        obj.name
                    )),
                }
            }
            "swtcontrol" => {
                let switched = find_prop(obj, &["switchedobj"]);
                match switched {
                    Some(s) => {
                        let target_name = s.split_once('.').map_or(s, |(_, n)| n);
                        if network
                            .lines()
                            .iter()
                            .any(|l| l.name.eq_ignore_ascii_case(target_name))
                            || network
                                .switches()
                                .iter()
                                .any(|sw| sw.name.eq_ignore_ascii_case(target_name))
                        {
                            Ok(Some(s.to_owned()))
                        } else {
                            Err(format!(
                                "SwtControl `{}` references missing element `{s}`",
                                obj.name
                            ))
                        }
                    }
                    None => Ok(None),
                }
            }
            _ => unreachable!(),
        };
        match target_check {
            Ok(target_element) => inactive_controls.push(InactiveControlRecord {
                class: cls,
                name: obj.name.clone(),
                target_element,
                props: obj.props.clone(),
            }),
            Err(msg) => findings.push(SimulationCapabilityFinding::new(
                ReadinessSeverity::Blocker,
                "SIM_READINESS.CONTROL.TARGET_MISSING",
                comp,
                msg,
                Some("declare the controlled physical equipment with an explicit tap or capacitor state".into()),
            )),
        }
        return;
    }

    findings.push(SimulationCapabilityFinding::new(
        ReadinessSeverity::Blocker,
        "SIM_READINESS.OBJECT.UNSUPPORTED",
        comp,
        format!(
            "untyped object `{}.{}` is outside the qualified controls-off simulation subset",
            obj.class, obj.name
        ),
        Some(
            "remove unsupported active or unmodeled equipment before sequential simulation".into(),
        ),
    ));
}

/// Blocks a wye load that grounds an otherwise ungrounded neutral through
/// `rneut`/`xneut`. OpenDSS adds that impedance between the neutral and
/// earth (rneut < 0 leaves the neutral open), but the typed load keeps it
/// only as an extra, so the simulated circuit would float the neutral.
fn qualify_load_neutral_impedance(
    network: &MulticonductorNetwork,
    load: &DistLoad,
    findings: &mut Vec<SimulationCapabilityFinding>,
) {
    if load.configuration == crate::model::Configuration::Delta {
        return;
    }
    let rneut = load.extras.get("rneut").and_then(|value| {
        value
            .as_f64()
            .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
    });
    // A missing or unparsable rneut is not a stated grounding impedance.
    if !rneut.is_some_and(|r: f64| r >= 0.0) {
        return;
    }
    let Some(neutral) = load.terminal_map.last() else {
        return;
    };
    let grounded = network
        .bus(&load.bus)
        .is_some_and(|bus| bus.grounded.iter().any(|g| g == neutral));
    if grounded {
        return;
    }
    findings.push(SimulationCapabilityFinding::new(
        ReadinessSeverity::Blocker,
        "SIM_READINESS.LOAD.NEUTRAL_IMPEDANCE_UNSUPPORTED",
        ComponentId::new("load", &load.name).ok(),
        format!(
            "load `{}` grounds its neutral terminal `{neutral}` through rneut/xneut, which the typed load does not represent",
            load.name
        ),
        Some("ground the neutral at the bus or model the grounding impedance as an explicit branch or shunt".into()),
    ));
}

/// DSS load properties that select nominal power spec types 3 and 4.
const LOAD_NOMINAL_POWER_UNSUPPORTED: [&str; 5] =
    ["xfkva", "allocationfactor", "kwh", "kwhdays", "cfactor"];

/// Blocks a load whose nominal power selects DSS spec type 3
/// (`xfkva`/`allocationfactor`) or 4 (`kwh`/`kwhdays`/`cfactor`).
/// `Load.RecalcElementData` recomputes the nominal kW from them, while the
/// decoded `p_nom`/`q_nom` ignore them, so the load would run at its
/// default kW. Returns whether the load passed.
fn qualify_load_nominal_power(
    load: &DistLoad,
    comp: Option<&ComponentId>,
    findings: &mut Vec<SimulationCapabilityFinding>,
) -> bool {
    let unsupported: Vec<&str> = LOAD_NOMINAL_POWER_UNSUPPORTED
        .iter()
        .copied()
        .filter(|key| load.extras.contains_key(*key))
        .collect();
    if unsupported.is_empty() {
        return true;
    }
    findings.push(SimulationCapabilityFinding::new(
        ReadinessSeverity::Blocker,
        "SIM_READINESS.LOAD.NOMINAL_POWER_UNSUPPORTED",
        comp.cloned(),
        format!(
            "load `{}` specifies its nominal power through `{}`, which the sequential subset does not evaluate",
            load.name,
            unsupported.join("`, `")
        ),
        Some("state the load's nominal power with kw= and kvar=, pf=, or kva=".into()),
    ));
    false
}

fn qualify_load_law(
    load: &DistLoad,
    policy: LoadLawQualificationPolicy,
    findings: &mut Vec<SimulationCapabilityFinding>,
) {
    let comp = ComponentId::new("load", &load.name).ok();
    if !qualify_load_nominal_power(load, comp.as_ref(), findings) {
        return;
    }
    let branches = load.p_nom.len();
    let v_nom = load.voltage_model.v_nom();
    let valid_v_nom = v_nom.len() == branches && v_nom.iter().all(|v| v.is_finite() && *v > 0.0);

    match policy {
        LoadLawQualificationPolicy::QualifiedDssSubset => {
            if let Some(model_raw) = load.extras.get("model") {
                let code = model_raw
                    .as_i64()
                    .or_else(|| model_raw.as_str().and_then(|s| s.parse::<i64>().ok()));
                if !matches!(code, Some(1 | 2)) {
                    findings.push(SimulationCapabilityFinding::new(
                        ReadinessSeverity::Blocker,
                        "SIM_READINESS.LOAD.MODEL_UNQUALIFIED",
                        comp,
                        format!(
                            "load `{}` specifies DSS model `{model_raw}`, outside the qualified model 1 and model 2 subset",
                            load.name
                        ),
                        Some("use DSS load model=1 or model=2 for the controls-off sequential subset".into()),
                    ));
                    return;
                }
            }
            let ok = valid_v_nom
                && match &load.voltage_model {
                    DistLoadVoltageModel::ConstantImpedance { .. } => true,
                    DistLoadVoltageModel::BoundedZip {
                        alpha_z,
                        alpha_i,
                        alpha_p,
                        beta_z,
                        beta_i,
                        beta_p,
                        v_low_pu,
                        v_min_pu,
                        v_max_pu,
                        cutoff_pu,
                        ..
                    } => {
                        let unit_power = |z: &[f64], i: &[f64], p: &[f64]| {
                            z.len() == branches
                                && i.len() == branches
                                && p.len() == branches
                                && z.iter().all(|&x| x == 0.0)
                                && i.iter().all(|&x| x == 0.0)
                                && p.iter().all(|&x| (x - 1.0).abs() <= 1e-12)
                        };
                        let bounds_ok = v_low_pu.is_finite()
                            && v_min_pu.is_finite()
                            && v_max_pu.is_finite()
                            && *v_low_pu > 0.0
                            && *v_low_pu < *v_min_pu
                            && *v_min_pu <= *v_max_pu
                            && *cutoff_pu == 0.0;
                        unit_power(alpha_z, alpha_i, alpha_p)
                            && unit_power(beta_z, beta_i, beta_p)
                            && bounds_ok
                    }
                    _ => false,
                };
            if !ok {
                findings.push(SimulationCapabilityFinding::new(
                    ReadinessSeverity::Blocker,
                    "SIM_READINESS.LOAD.MODEL_UNQUALIFIED",
                    comp,
                    format!(
                        "load `{}` does not satisfy qualified DSS model 1 or model 2 parameters (requires positive per-branch v_nom and 0 < vlowpu < vminpu <= vmaxpu)",
                        load.name
                    ),
                    Some("provide explicit positive nominal voltages and DSS model 1 or model 2 voltage bounds".into()),
                ));
            }
        }
        LoadLawQualificationPolicy::NativeSolverLaws => {
            qualify_native_load_law(load, branches, valid_v_nom, comp, findings);
        }
    }
}

/// `NativeSolverLaws` qualification: positive nominal voltages for a
/// voltage-dependent law and every coefficient the law needs.
fn qualify_native_load_law(
    load: &DistLoad,
    branches: usize,
    valid_v_nom: bool,
    comp: Option<ComponentId>,
    findings: &mut Vec<SimulationCapabilityFinding>,
) {
    let needs_vnom = !matches!(
        load.voltage_model,
        DistLoadVoltageModel::ConstantPower { .. }
    );
    if needs_vnom && !valid_v_nom {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.LOAD.VNOM_INVALID",
            comp.clone(),
            format!(
                "load `{}` omits positive per-branch v_nom required by its voltage-dependent law",
                load.name
            ),
            Some("populate one positive finite v_nom per load branch".into()),
        ));
    }
    if !native_law_coefficients_valid(&load.voltage_model, branches) {
        findings.push(SimulationCapabilityFinding::new(
            ReadinessSeverity::Blocker,
            "SIM_READINESS.LOAD.LAW_COEFFICIENTS_INVALID",
            comp,
            format!(
                "load `{}` states a voltage law whose coefficients or voltage bounds are missing, mismatched to its {branches} branch(es), or not finite",
                load.name
            ),
            Some("give one finite coefficient per load branch and finite positive voltage bounds".into()),
        ));
    }
}

/// Whether a native load law states every coefficient it needs: one finite
/// value per branch for each ZIP or exponent vector, and finite positive
/// voltage bounds.
fn native_law_coefficients_valid(model: &DistLoadVoltageModel, branches: usize) -> bool {
    let per_branch =
        |values: &[f64]| values.len() == branches && values.iter().all(|v| v.is_finite());
    let bound = |v: f64| v.is_finite() && v > 0.0;
    match model {
        DistLoadVoltageModel::ConstantPower { .. }
        | DistLoadVoltageModel::ConstantCurrent { .. }
        | DistLoadVoltageModel::ConstantImpedance { .. } => true,
        DistLoadVoltageModel::Zip {
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
            ..
        } => [alpha_z, alpha_i, alpha_p, beta_z, beta_i, beta_p]
            .into_iter()
            .all(|c| per_branch(c)),
        DistLoadVoltageModel::BoundedZip {
            alpha_z,
            alpha_i,
            alpha_p,
            beta_z,
            beta_i,
            beta_p,
            v_low_pu,
            v_min_pu,
            v_max_pu,
            cutoff_pu,
            ..
        } => {
            [alpha_z, alpha_i, alpha_p, beta_z, beta_i, beta_p]
                .into_iter()
                .all(|c| per_branch(c))
                && [*v_low_pu, *v_min_pu, *v_max_pu].into_iter().all(bound)
                && cutoff_pu.is_finite()
        }
        DistLoadVoltageModel::Exponential {
            gamma_p, gamma_q, ..
        } => per_branch(gamma_p) && per_branch(gamma_q),
        DistLoadVoltageModel::BoundedExponential {
            gamma_p,
            gamma_q,
            v_low_pu,
            v_min_pu,
            v_max_pu,
            ..
        } => {
            per_branch(gamma_p)
                && per_branch(gamma_q)
                && [*v_low_pu, *v_min_pu, *v_max_pu].into_iter().all(bound)
        }
        DistLoadVoltageModel::BoundedConstantPower {
            v_min_pu,
            v_max_pu,
            current_limit_pu,
            ..
        } => bound(*v_min_pu) && bound(*v_max_pu) && current_limit_pu.is_none_or(bound),
    }
}

fn derive_source_equivalents(network: &MulticonductorNetwork) -> Vec<SourceEquivalentMap> {
    // Group ideal VoltageSource records back to their physical source when
    // decomposed via `_pio_vsource_<name>_impedance` / `_pio_vsource_<name>_return_<k>`.
    let mut impedance_by_emf_bus: BTreeMap<String, (&str, &str, &[String])> = BTreeMap::new();
    for line in network.lines() {
        if network
            .identifier_key(&line.name)
            .starts_with("_pio_vsource_")
        {
            impedance_by_emf_bus.insert(
                network.identifier_key(&line.bus_from),
                (&line.name, &line.bus_to, &line.terminal_map_to),
            );
        }
    }

    let mut grouped: BTreeMap<String, SourceEquivalentMap> = BTreeMap::new();
    let mut order = Vec::new();
    for src in network.sources() {
        // `identifier_key` folds case only for OpenDSS sources, so distinct
        // names in a case-sensitive network stay distinct.
        let lower_name = network.identifier_key(&src.name);
        let physical_name = if let Some(rest) = lower_name.strip_prefix("_pio_vsource_")
            && let Some((base, _)) = rest.rsplit_once("_return_")
        {
            base.to_owned()
        } else {
            lower_name.clone()
        };
        let is_earth_referenced = src.reference_terminal.as_ref().is_none_or(|r| {
            r == "0"
                || network
                    .bus(&src.bus)
                    .is_some_and(|b| b.grounded.iter().any(|g| g == r))
        });

        let entry = grouped.entry(physical_name.clone()).or_insert_with(|| {
            order.push(physical_name);
            let emf_key = network.identifier_key(&src.bus);
            if let Some(&(imp_line, phys_bus, phys_terms)) = impedance_by_emf_bus.get(&emf_key) {
                SourceEquivalentMap {
                    name: src.name.clone(),
                    physical_bus: phys_bus.to_owned(),
                    physical_terminals: phys_terms.to_vec(),
                    reference_terminal: src.reference_terminal.clone(),
                    is_earth_referenced,
                    emf_bus: src.bus.clone(),
                    impedance_line: Some(imp_line.to_owned()),
                    ideal_sources: Vec::new(),
                }
            } else {
                SourceEquivalentMap {
                    name: src.name.clone(),
                    physical_bus: src.bus.clone(),
                    physical_terminals: src.terminal_map.clone(),
                    reference_terminal: src.reference_terminal.clone(),
                    is_earth_referenced,
                    emf_bus: src.bus.clone(),
                    impedance_line: None,
                    ideal_sources: Vec::new(),
                }
            }
        });
        entry.is_earth_referenced &= is_earth_referenced;
        if entry.reference_terminal.is_none() && src.reference_terminal.is_some() {
            entry.reference_terminal.clone_from(&src.reference_terminal);
        }
        entry.ideal_sources.push(src.name.clone());
    }

    order
        .into_iter()
        .filter_map(|k| grouped.remove(&k))
        .collect()
}

fn check_island_coverage(
    network: &MulticonductorNetwork,
    findings: &mut Vec<SimulationCapabilityFinding>,
) {
    if network.buses().is_empty() || network.sources().is_empty() {
        return;
    }
    let mut bus_idx: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, bus) in network.buses().iter().enumerate() {
        bus_idx.insert(network.identifier_key(&bus.id), idx);
    }
    let n = network.buses().len();
    let mut uf = powerio_core::union_find::UnionFind::new(n);
    for line in network.lines() {
        if let (Some(&a), Some(&b)) = (
            bus_idx.get(&network.identifier_key(&line.bus_from)),
            bus_idx.get(&network.identifier_key(&line.bus_to)),
        ) {
            uf.union(a, b);
        }
    }
    for sw in network.switches() {
        if !sw.open
            && let (Some(&a), Some(&b)) = (
                bus_idx.get(&network.identifier_key(&sw.bus_from)),
                bus_idx.get(&network.identifier_key(&sw.bus_to)),
            )
        {
            uf.union(a, b);
        }
    }
    for xfmr in network.transformers() {
        let mut iter = xfmr
            .windings
            .iter()
            .filter_map(|w| bus_idx.get(&network.identifier_key(&w.bus)).copied());
        if let Some(first) = iter.next() {
            for other in iter {
                uf.union(first, other);
            }
        }
    }
    let mut sourced_roots = BTreeSet::new();
    for src in network.sources() {
        if let Some(&idx) = bus_idx.get(&network.identifier_key(&src.bus)) {
            sourced_roots.insert(uf.find(idx));
        }
    }
    for (idx, bus) in network.buses().iter().enumerate() {
        if !sourced_roots.contains(&uf.find(idx)) {
            findings.push(SimulationCapabilityFinding::new(
                ReadinessSeverity::Blocker,
                "SIM_READINESS.TOPOLOGY.ISLAND_UNCOVERED",
                ComponentId::new("bus", &bus.id).ok(),
                format!("bus `{}` belongs to an unsourced island", bus.id),
                Some(
                    "connect every energized island to a voltage source or remove isolated buses"
                        .into(),
                ),
            ));
        }
    }
}

fn parse_readiness_element(element: &str) -> Option<ComponentId> {
    let (kind, id) = element.split_once('.')?;
    ComponentId::new(kind, id).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use powerio_core::Source;

    #[test]
    fn finite_impedance_dss_source_lowers_and_preserves_nominal_base_under_edited_pu() {
        let dss_text = "\
new circuit.sub basekv=12.47 pu=1.04 phases=3 bus1=src.1.2.3 r1=0.05 x1=0.20 r0=0.10 x0=0.40
new transformer.t1 phases=3 windings=2 buses=[src.1.2.3 loadbus.1.2.3.0] conns=[delta wye] kvs=[12.47 0.4156921938] kvas=[500 500] taps=[1.0 1.02] xhl=4
new regcontrol.reg1 transformer=t1 winding=2 vreg=122 band=2 ptratio=2
new load.l1 phases=3 conn=wye bus1=loadbus.1.2.3.0 kv=0.4156921938 kw=90 kvar=30 model=1 vminpu=0.90 vmaxpu=1.10 vlowpu=0.50
";
        let module =
            crate::parse(Source::from_memory("case.dss", dss_text.as_bytes()).unwrap()).unwrap();
        let net = module.value();

        // Nominal phase kV does not follow edited pu=1.04 (`12.47 / sqrt(3)`).
        let nominal_kv = net.sources()[0]
            .extras
            .get("nominal_phase_kv")
            .and_then(serde_json::Value::as_f64)
            .unwrap();
        assert!((nominal_kv - 12.47 / 3.0_f64.sqrt()).abs() < 1e-9);
        assert!(
            (net.loads()[0].voltage_model.v_nom()[0] - 0.415_692_193_8 * 1000.0 / 3.0_f64.sqrt())
                .abs()
                < 1e-4
        );

        // Controls not off -> blocked
        let blocked =
            audit_simulation_capability(net, false, LoadLawQualificationPolicy::QualifiedDssSubset);
        assert!(!blocked.is_qualified());

        // Controls off -> qualified, RegControl retained as inactive metadata, reversible projection!
        let (projection, diags) =
            project_fixed_state_network(net, true, LoadLawQualificationPolicy::QualifiedDssSubset)
                .unwrap();
        assert_eq!(projection.inactive_controls().len(), 1);
        assert_eq!(projection.inactive_controls()[0].name, "reg1");
        assert_eq!(projection.source_equivalents().len(), 1);
        assert_eq!(projection.source_equivalents()[0].physical_bus, "src");
        assert!(projection.source_equivalents()[0].is_earth_referenced);
        assert!(projection.source_equivalents()[0].impedance_line.is_some());
        assert_eq!(diags[0].code(), "TRANSFORM.DIST.FIXED_STATE_PROJECTED");
        assert_eq!(projection.network().untyped_objects().as_slice(), []);

        let restored = projection.restore_network();
        assert_eq!(restored.untyped_objects(), net.untyped_objects());
    }

    #[test]
    fn floating_source_reference_and_unqualified_load_models_are_blocked() {
        let dss_text = "\
new circuit.sub basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3
new vsource.flt phases=1 basekv=0.24 bus1=src.1 bus2=ret.4 r1=0.01 x1=0.02
new load.l3 phases=1 bus1=src.1 kv=0.24 kw=10 kvar=5 model=3
";
        let module =
            crate::parse(Source::from_memory("flt.dss", dss_text.as_bytes()).unwrap()).unwrap();
        let report = audit_simulation_capability(
            module.value(),
            true,
            LoadLawQualificationPolicy::QualifiedDssSubset,
        );
        let codes: Vec<&str> = report.blockers().map(|f| f.code.as_str()).collect();
        assert!(
            codes.contains(&"SIM_READINESS.SOURCE.FLOATING_REFERENCE"),
            "{codes:?}"
        );
        assert!(
            codes.contains(&"SIM_READINESS.LOAD.MODEL_UNQUALIFIED"),
            "{codes:?}"
        );
    }

    #[test]
    fn positional_regcontrol_resolves_target_transformer() {
        let dss_text = "\
new circuit.sub basekv=12.47 pu=1.0 phases=3 bus1=src.1.2.3
new transformer.t1 phases=3 windings=2 buses=[src.1.2.3 loadbus.1.2.3.0] conns=[delta wye] kvs=[12.47 0.4156921938] kvas=[500 500] taps=[1.0 1.01] xhl=4
";
        let mut net =
            crate::parse(Source::from_memory("pos_reg.dss", dss_text.as_bytes()).unwrap())
                .unwrap()
                .into_value();
        net.untyped_objects_mut().push(crate::model::UntypedObject {
            class: "regcontrol".to_owned(),
            name: "r1".to_owned(),
            props: vec![
                (None, "t1".to_owned()),
                (Some("winding".to_owned()), "2".to_owned()),
            ],
        });
        let report =
            audit_simulation_capability(&net, true, LoadLawQualificationPolicy::QualifiedDssSubset);
        assert!(report.is_qualified(), "{:?}", report.findings);
        assert_eq!(report.inactive_controls.len(), 1);
        assert_eq!(
            report.inactive_controls[0].target_element.as_deref(),
            Some("transformer.t1")
        );
    }

    #[test]
    fn native_laws_need_their_coefficients() {
        let dss_text = "\
new circuit.sub basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3
new load.l1 phases=1 bus1=src.1 kv=0.24 kw=10 kvar=5 model=1
";
        let mut net = crate::parse(Source::from_memory("zip.dss", dss_text.as_bytes()).unwrap())
            .unwrap()
            .into_value();
        let codes = |net: &MulticonductorNetwork| -> Vec<String> {
            audit_simulation_capability(net, true, LoadLawQualificationPolicy::NativeSolverLaws)
                .blockers()
                .map(|f| f.code.clone())
                .collect()
        };
        assert!(codes(&net).is_empty(), "{:?}", codes(&net));
        let v_nom = net.loads()[0].voltage_model.v_nom().to_vec();
        net.loads_mut()[0].voltage_model = DistLoadVoltageModel::Zip {
            v_nom: v_nom.clone(),
            alpha_z: Vec::new(),
            alpha_i: vec![0.0],
            alpha_p: vec![1.0],
            beta_z: vec![0.0],
            beta_i: vec![0.0],
            beta_p: vec![1.0],
        };
        assert!(codes(&net).contains(&"SIM_READINESS.LOAD.LAW_COEFFICIENTS_INVALID".to_owned()));
        net.loads_mut()[0].voltage_model = DistLoadVoltageModel::Exponential {
            v_nom,
            gamma_p: vec![f64::NAN],
            gamma_q: vec![2.0],
        };
        assert!(codes(&net).contains(&"SIM_READINESS.LOAD.LAW_COEFFICIENTS_INVALID".to_owned()));
    }

    #[test]
    fn source_grouping_keeps_case_distinct_names_outside_opendss() {
        let dss_text = "new circuit.sub basekv=0.4156921938 pu=1.0 phases=3 bus1=src.1.2.3\n";
        let mut net = crate::parse(Source::from_memory("case.dss", dss_text.as_bytes()).unwrap())
            .unwrap()
            .into_value();
        let mut upper = net.sources()[0].clone();
        upper.name = upper.name.to_ascii_uppercase();
        upper.bus = upper.bus.to_ascii_uppercase();
        net.sources_mut().push(upper);
        // OpenDSS names are case insensitive: one physical source.
        assert_eq!(derive_source_equivalents(&net).len(), 1);
        // Elsewhere `source` and `SOURCE` are two sources.
        *net.source_format_mut() = None;
        assert_eq!(derive_source_equivalents(&net).len(), 2);
    }
}

//! `.dss` raw objects into the canonical [`MulticonductorNetwork`].
//!
//! Every OpenDSS default materializes into an explicit model value, recorded
//! in [`MulticonductorNetwork::defaulted`] under the `"class.name"` key. Specified
//! properties the typed fields do not capture go into the element's `extras`
//! verbatim (string values), so a later writer can reproduce them. Bus specs
//! resolve with the engine's fill rule: phase conductors default to nodes
//! `1..=phases`, every remaining conductor to ground (node 0), and the
//! written dot list overrides from the left. Ground connections become an
//! explicit perfectly grounded neutral terminal on the bus, named
//! `max(4, highest node + 1)` to match PowerModelsDistribution and the
//! public BMOPF examples.

use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostics::codes as C;

use super::defaults as dd;
use super::lex::{BusSpec, Value, VarMap};
use super::load_power::LoadPower;
use super::raw::{RawDss, RawObject};
use crate::error::Result;
use crate::geo::{CoordinateSpace, DistCoordsKind, DistGeoMeta, DistLocation};
use crate::model::{
    ActivePowerReference, ActivePowerUnit, ConductorMatrix, Configuration, ControlVoltageReference,
    DistBus, DistControlProfile, DistGenerator, DistIbr, DistLine, DistLineCode, DistLoad,
    DistLoadVoltageModel, DistShunt, DistSourceFormat, DistTransformer, DistWinding,
    DistWindingConn, Extras, IbrPrimeMover, IbrTopology, MulticonductorNetwork,
    MulticonductorNetworkTables, PowerFactorControl, ReactivePowerReference, ReactivePowerUnit,
    UntypedObject, VoltVarControl, VoltWattControl, VoltageSource, open_delta_connection,
    open_delta_pairable, pair_keys, winding_phase_pair,
};

mod autotrans;
mod capacitors;
mod lines;
mod motors;
mod open_lines;
mod open_transformers;
mod reactors;
mod sources;
mod storage;

/// Upper bound on any count property (`phases`, conductors, `windings`, tap
/// counts). `phases` sizes a dense n×n matrix and the winding count drives a
/// per-winding vector, so an unbounded value from a few bytes of input could
/// demand gigabytes. No physical distribution element comes near this bound;
/// it matches the winding and matrix-index caps in the BMOPF reader. A larger
/// value is clamped to it with a warning.
const MAX_COUNT: usize = 64;

/// Calculation constructs the static circuit profile deliberately leaves
/// uninterpreted: time schedules, monitoring and metering output requests,
/// and protection sequencing. Their presence is reported once per class.
const CALCULATION_DSS_CLASSES: [&str; 9] = [
    "loadshape",
    "tshape",
    "priceshape",
    "growthshape",
    "monitor",
    "energymeter",
    "sensor",
    "relay",
    "recloser",
];

const TYPED_DSS_CLASSES: &[&str] = &[
    "linecode",
    "vsource",
    "line",
    "transformer",
    "autotrans",
    "load",
    "capacitor",
    "reactor",
    "generator",
    "pvsystem",
    "storage",
    "xycurve",
    "invcontrol",
    "swtcontrol",
    "regcontrol",
];

/// Parses one `.dss` source into the typed model, following includes through
/// the source's acquisition policy; see
/// [`parse_raw_from_source`](super::raw::parse_raw_from_source) for the
/// confinement rules.
pub(crate) struct ReplayContext {
    pub absolute_dependency: bool,
    pub dependencies: Vec<powerio_core::SourceId>,
}

pub(crate) fn parse_dss_collecting(
    source: &powerio_core::Source,
    diags: &mut crate::collect::Diagnostics,
    replay: &mut Option<ReplayContext>,
    limits: super::raw::DssReadLimits,
) -> Result<MulticonductorNetwork> {
    let raw = super::raw::parse_raw_from_source(source, limits)?;
    *replay = Some(ReplayContext {
        absolute_dependency: raw.absolute_dependency,
        dependencies: raw.dependencies.clone(),
    });
    let (net, found) = snapshot_network(&raw);
    let fatal = found.iter().find(|d| {
        d.severity() == powerio_core::DiagnosticSeverity::Error
            && d.code() != C::READ_DSS_GEOMETRY_UNRESOLVED.code
    });
    // A read that stopped at a limit says so in the error itself: the first
    // such diagnostic names the limit, and `DssReadLimits` raises two of them.
    let result = if let Some(cause) = fatal {
        let message = match found
            .iter()
            .find(|d| d.code() == C::READ_DSS_INCLUDE_BUDGET.code)
        {
            Some(limit) => format!(
                "the read stopped at a limit: {}. `DssReadLimits` raises the include byte \
                 and property limits",
                limit.message()
            ),
            None => format!(
                "the static electrical snapshot could not be materialized ({})",
                powerio_core::render_diagnostic(cause)
            ),
        };
        Err(crate::error::Error::FormatRead {
            format: "OpenDSS",
            message,
        })
    } else {
        Ok(net)
    };
    diags.absorb(found);
    result
}

/// Lowers an executed raw script into the typed model, returning the network
/// beside the parse findings: the raw layer's own, then the lowering's.
// One pass per object class in script order; splitting the class dispatch
// would scatter a list that reads end to end.
#[allow(clippy::too_many_lines)]
pub fn to_network_from_raw(
    raw: &RawDss,
) -> (MulticonductorNetwork, Vec<crate::diagnostics::Diagnostic>) {
    snapshot_network(raw)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LoweringProfile {
    StaticSnapshot,
    SequentialSimulation,
}

fn snapshot_network(raw: &RawDss) -> (MulticonductorNetwork, Vec<crate::diagnostics::Diagnostic>) {
    lower_network_with_profile(raw, LoweringProfile::StaticSnapshot)
}

#[allow(clippy::too_many_lines)]
pub(super) fn lower_network_with_profile(
    raw: &RawDss,
    profile: LoweringProfile,
) -> (MulticonductorNetwork, Vec<crate::diagnostics::Diagnostic>) {
    let mut diags = crate::collect::Diagnostics::new();
    diags.absorb(raw.diagnostics.iter().cloned());
    let mut rd = Reader {
        net: MulticonductorNetwork::from_tables(MulticonductorNetworkTables {
            name: raw.circuit_name.clone(),
            base_frequency: raw.snapshot_frequency(),
            source_format: Some(DistSourceFormat::Dss),
            ..MulticonductorNetworkTables::default()
        }),
        diags,
        buses: BTreeMap::new(),
        bus_order: Vec::new(),
        xycurves: BTreeMap::new(),
        regulated: BTreeSet::new(),
        vars: &raw.vars,
    };

    for (name, value) in &raw.options {
        rd.net
            .options_mut()
            .push((name.clone(), value.text.clone()));
    }
    for cmd in &raw.commands {
        rd.net
            .commands_mut()
            .push((cmd.verb.clone(), cmd.args.clone()));
    }

    if let Err(error) = rd.resolved_lines(raw) {
        rd.warn(&C::READ_DSS_LINE_UNRESOLVED, error);
    }
    for (index, obj) in raw.active_elements("transformer") {
        match rd.transformer(&obj, raw, index) {
            Ok(t) => rd.net.transformers_mut().push(t),
            Err(e) => rd.warn(
                &C::READ_DSS_TRANSFORMER_UNRESOLVED,
                format!("Transformer.{}: {e}", obj.name),
            ),
        }
    }
    rd.autotrans_objects(raw);
    if profile == LoweringProfile::SequentialSimulation {
        // Sequential simulation keeps the load table aligned with its
        // explicit enabled bindings, including disabled loads.
        for obj in raw.of_class("load") {
            let load = rd.load(obj, raw);
            rd.net.loads_mut().push(load);
        }
    } else {
        for (_, obj) in raw.active_elements("load") {
            let load = rd.load(&obj, raw);
            rd.net.loads_mut().push(load);
        }
    }
    for (_, obj) in raw.active_elements("capacitor") {
        rd.capacitor(&obj, raw);
    }
    for (_, obj) in raw.active_elements("reactor") {
        rd.reactor(&obj, raw);
    }
    for (_, obj) in raw.active_elements("generator") {
        if rd.fixed_motor(&obj, raw) {
            continue;
        }
        let g = rd.generator(&obj);
        rd.net.generators_mut().push(g);
    }
    read_ibr_objects(&mut rd, raw);
    rd.static_storage_objects(raw);
    for (_, obj) in raw.active_elements("swtcontrol") {
        rd.swtcontrol(&obj);
    }
    for (_, obj) in raw.active_elements("regcontrol") {
        rd.regcontrol(&obj);
    }
    rd.classify_regulators();
    // Register all original terminals before allocating virtual source nodes.
    if let Err(error) = rd.resolved_sources(raw, profile) {
        rd.warn(&C::READ_DSS_SOURCE_UNRESOLVED, error);
    }
    let mut outside_profile: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::new();
    for (index, obj) in raw.objects.iter().enumerate() {
        if raw.disabled(index)
            && !(profile == LoweringProfile::SequentialSimulation && obj.class == "load")
        {
            // SwtControl.State changes the controlled terminals immediately.
            // A disabled controller leaves that side effect in place.
            if obj.class == "swtcontrol" && obj.get("state").is_some() {
                rd.warn(&C::READ_DSS_LINE_UNRESOLVED,format!("swtcontrol {} changed line terminals through explicit State before the snapshot",obj.name));
            }
            let mut retained = UntypedObject::from(obj);
            retained.props.push((Some("enabled".into()), "no".into()));
            rd.net.untyped_objects_mut().push(retained);
            rd.warn(
                &C::READ_DSS_RETAINED_SOURCE_ONLY,
                format!(
                    "{}.{} is disabled and retained without an active electrical element",
                    obj.class, obj.name
                ),
            );
        } else if !TYPED_DSS_CLASSES.contains(&obj.class.as_str()) {
            if let Some(class) = CALCULATION_DSS_CLASSES
                .iter()
                .find(|class| **class == obj.class)
            {
                let interpreted_in_sim = profile == LoweringProfile::SequentialSimulation
                    && matches!(*class, "loadshape" | "growthshape");
                if !interpreted_in_sim {
                    *outside_profile.entry(class).or_default() += 1;
                }
            }
            if !(profile == LoweringProfile::SequentialSimulation
                && matches!(obj.class.as_str(), "loadshape" | "growthshape"))
            {
                rd.net.untyped_objects_mut().push(UntypedObject::from(obj));
            }
        }
    }
    // The static circuit profile: equipment and topology. Schedules,
    // calculation instructions, and output requests are distinct source
    // concepts — retained for exact same format writing and named here, so a
    // parse cannot present itself as having interpreted a time series or a
    // solve. A `.dss` script parse never claims a solve occurred.
    for (class, count) in outside_profile {
        if class == "loadshape" {
            let count = rd
                .net
                .untyped_objects()
                .iter()
                .filter(|u| u.class == "loadshape" && u.regular_load_shape().is_none())
                .count();
            if count == 0 {
                continue;
            }
            rd.diags.push(&C::READ_DSS_RETAINED_SOURCE_ONLY, format!(
                "{count} `loadshape` object(s): static Load UseActual assignments are resolved when referenced; time-varying simulation remains source-only"
            ));
            continue;
        }
        rd.diags.push(
            &C::READ_DSS_RETAINED_SOURCE_ONLY,
            format!(
                "{count} `{class}` object(s) are outside the static circuit profile \
                 (schedules, calculation instructions, and output requests are not \
                 interpreted); retained for exact same format writing"
            ),
        );
    }

    // A dangling linecode reference otherwise surfaces only at write time,
    // as a `linecode=` naming nothing. Naming it here puts it next to the
    // reason it usually dangles: a refused or missing redirect, whose own
    // warning is already in this list. The line keeps the reference verbatim
    // either way; the reader does not substitute a default impedance.
    let known: std::collections::BTreeSet<String> = rd
        .net
        .line_codes()
        .iter()
        .map(|c| c.name.to_ascii_lowercase())
        .collect();
    let missing: Vec<String> = rd
        .net
        .lines()
        .iter()
        .filter(|l| !known.contains(&l.linecode.to_ascii_lowercase()))
        .map(|l| {
            format!(
                "line {} references unknown linecode `{}`",
                l.name, l.linecode
            )
        })
        .collect();
    for message in missing {
        rd.diags.push(
            &crate::diagnostics::codes::READ_DSS_LINECODE_UNKNOWN,
            message,
        );
    }

    finish_buses(rd, raw)
}

/// Builds the buses from accumulated properties, ground markers, and coordinates.
///
/// Element processing records ground connections (node 0) verbatim; here
/// each grounded bus gains an explicit perfectly grounded neutral terminal
/// named `max(4, highest node + 1)`, the number PowerModelsDistribution
/// and the public BMOPF examples give the materialized neutral, and every
/// element terminal map is rewritten from "0" to it.
fn finish_buses(
    mut rd: Reader,
    raw: &RawDss,
) -> (MulticonductorNetwork, Vec<crate::diagnostics::Diagnostic>) {
    let mut coords: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for c in &raw.buscoords {
        coords.insert(c.bus.to_ascii_lowercase(), (c.x, c.y));
    }
    let buses = std::mem::take(&mut rd.bus_order);
    let states = std::mem::take(&mut rd.buses);
    let mut net = rd.net;
    let mut diags = rd.diags;
    let mut neutral_names: BTreeMap<String, String> = BTreeMap::new();
    for id in buses {
        let st = &states[&id];
        let mut terminals: Vec<i32> = st.nodes.iter().copied().filter(|&n| n != 0).collect();
        terminals.sort_unstable();
        let mut bus = DistBus {
            id: st.display.clone(),
            terminals: terminals.iter().map(ToString::to_string).collect(),
            ..DistBus::default()
        };
        if st.nodes.contains(&0) {
            let neutral = terminals.last().map_or(4, |&n| n.max(3) + 1);
            bus.terminals.push(neutral.to_string());
            bus.grounded.push(neutral.to_string());
            neutral_names.insert(id.clone(), neutral.to_string());
        }
        if let Some((x, y)) = coords.get(&id) {
            bus.location = Some(DistLocation {
                x: *x,
                y: *y,
                kind: None,
            });
        }
        net.buses_mut().push(bus);
    }
    if !coords.is_empty() {
        *net.geo_mut() = Some(DistGeoMeta {
            space: CoordinateSpace::Unknown,
            kind: Some(DistCoordsKind::Source),
        });
        if coords
            .values()
            .all(|(x, y)| (-180.0..=180.0).contains(x) && (-90.0..=90.0).contains(y))
        {
            diags.push(
                &crate::diagnostics::codes::READ_DSS_COORDINATE_SPACE_UNKNOWN,
                "OpenDSS buscoords fit longitude/latitude ranges; coordinate space remains unknown because Buscoords does not declare a CRS",
            );
        }
    }

    let rewrite = |bus: &str, map: &mut [String]| {
        if let Some(neutral) = neutral_names.get(&bus.to_ascii_lowercase()) {
            for t in map.iter_mut().filter(|t| *t == "0") {
                t.clone_from(neutral);
            }
        }
    };
    for l in net.lines_mut() {
        rewrite(&l.bus_from, &mut l.terminal_map_from);
        rewrite(&l.bus_to, &mut l.terminal_map_to);
    }
    for s in net.switches_mut() {
        rewrite(&s.bus_from, &mut s.terminal_map_from);
        rewrite(&s.bus_to, &mut s.terminal_map_to);
    }
    for l in net.loads_mut() {
        rewrite(&l.bus, &mut l.terminal_map);
    }
    for g in net.generators_mut() {
        rewrite(&g.bus, &mut g.terminal_map);
    }
    for s in net.shunts_mut() {
        rewrite(&s.bus, &mut s.terminal_map);
    }
    for v in net.sources_mut() {
        rewrite(&v.bus, &mut v.terminal_map);
        if let Some(reference) = &mut v.reference_terminal {
            rewrite(&v.bus, std::slice::from_mut(reference));
        }
    }
    for t in net.transformers_mut() {
        for w in &mut t.windings {
            rewrite(&w.bus, &mut w.terminal_map);
        }
    }
    (net, diags.into_records())
}

fn read_ibr_objects(rd: &mut Reader<'_>, raw: &RawDss) {
    for (_, obj) in raw.active_elements("pvsystem") {
        rd.pvsystem(&obj);
    }
    for obj in raw.of_class("xycurve") {
        rd.xycurve(obj);
    }
    for (_, obj) in raw.active_elements("invcontrol") {
        rd.invcontrol(&obj);
    }
}

impl From<&RawObject> for UntypedObject {
    fn from(obj: &RawObject) -> Self {
        UntypedObject {
            class: obj.class.clone(),
            name: obj.name.clone(),
            props: obj
                .props
                .iter()
                .map(|p| (p.name.clone(), p.value.text.clone()))
                .collect(),
        }
    }
}

struct BusState {
    display: String,
    nodes: std::collections::BTreeSet<i32>,
}

struct Reader<'a> {
    net: MulticonductorNetwork,
    diags: crate::collect::Diagnostics,
    buses: BTreeMap<String, BusState>,
    bus_order: Vec<String>,
    xycurves: BTreeMap<String, XyCurveRaw>,
    /// Transformer names (lowercase) a regcontrol targets, for the BMOPF
    /// regulator subtype classification pass.
    regulated: BTreeSet<String>,
    vars: &'a VarMap,
}

/// Last-wins view of an object's resolved properties, plus the set of names
/// actually written (for provenance and extras).
struct Props<'a> {
    by_name: BTreeMap<&'a str, &'a Value>,
    consumed: std::cell::RefCell<Vec<&'a str>>,
}

impl<'a> Props<'a> {
    fn new(obj: &'a RawObject) -> Self {
        let mut by_name = BTreeMap::new();
        for p in &obj.props {
            if let Some(n) = &p.name {
                by_name.insert(n.as_str(), &p.value);
            }
        }
        Props {
            by_name,
            consumed: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn get(&self, name: &'a str) -> Option<&'a Value> {
        self.consumed.borrow_mut().push(name);
        self.by_name.get(name).copied()
    }

    /// Specified properties the typed fields did not consume, for extras.
    fn leftovers(&self) -> Vec<(&str, &Value)> {
        let consumed = self.consumed.borrow();
        self.by_name
            .iter()
            .filter(|(k, _)| !consumed.contains(*k) && **k != "like")
            .map(|(k, v)| (*k, *v))
            .collect()
    }
}

/// Reactor impedance inputs that the legacy kvar-only path cannot interpret.
/// R alone does not select a new SpecType; rated banks with R are resolved
/// separately. Competing mode setters require ordered specification replay.
/// `parallel` (series vs parallel R-X) and `rp` (a parallel damping
/// resistance) are modifiers, not a SpecType of their own: a `kvar` reactor
/// that also sets them is still a kvar shunt, so they are not listed here.
const REACTOR_IMPEDANCE_FORMS: &[&str] = &[
    "rmatrix", "xmatrix", "r", "x", "z1", "z2", "z0", "z", "rcurve", "lcurve", "lmh",
];

#[derive(Clone, Copy)]
struct KvarShuntSpec {
    class: &'static str,
    series_name: &'static str,
    default_phases: usize,
    default_kvar: f64,
    default_kv: f64,
    b_sign: f64,
}

const CAPACITOR_KVAR_SHUNT: KvarShuntSpec = KvarShuntSpec {
    class: "capacitor",
    series_name: "capacitors",
    default_phases: dd::capacitor::PHASES,
    default_kvar: dd::capacitor::KVAR,
    default_kv: dd::capacitor::KV,
    b_sign: 1.0,
};

const REACTOR_KVAR_SHUNT: KvarShuntSpec = KvarShuntSpec {
    class: "reactor",
    series_name: "reactors",
    default_phases: dd::reactor::PHASES,
    default_kvar: dd::reactor::KVAR,
    default_kv: dd::reactor::KV,
    b_sign: -1.0,
};

#[derive(Clone, Debug)]
struct XyCurveRaw {
    x: Vec<f64>,
    y: Vec<f64>,
}

impl Reader<'_> {
    fn warn(&mut self, info: &'static crate::diagnostics::DiagnosticInfo, msg: impl Into<String>) {
        self.diags.push(info, msg);
    }

    fn defaulted(&mut self, class: &str, name: &str, field: &'static str) {
        let fields = self
            .net
            .defaulted_mut()
            .entry(format!("{class}.{name}"))
            .or_default();
        if !fields.contains(&field) {
            fields.push(field);
        }
    }

    fn f64_prop(&mut self, p: Option<&Value>) -> Option<f64> {
        p.and_then(|v| v.to_f64(Some(self.vars)).ok())
    }

    fn usize_prop(&mut self, p: Option<&Value>) -> Option<usize> {
        p.and_then(|v| v.to_i64(Some(self.vars)).ok()).map(|i| {
            let n = usize::try_from(i).unwrap_or(0);
            if n > MAX_COUNT {
                self.diags.push(
                    &crate::diagnostics::codes::READ_DSS_VALUE_CLAMPED,
                    format!(
                        "count property {n} exceeds the supported maximum of {MAX_COUNT}; clamped"
                    ),
                );
                MAX_COUNT
            } else {
                n
            }
        })
    }

    /// Extras value for a written numeric token: the literal text when it
    /// is already a plain number, otherwise the evaluated value — RPN or
    /// `@var` text is no use to the dss writer, which needs an argument the
    /// engine can read back.
    fn stash_numeric(&self, v: &Value) -> serde_json::Value {
        if v.text.parse::<f64>().is_ok() {
            v.text.clone().into()
        } else {
            match v.to_f64(Some(self.vars)) {
                Ok(n) => n.into(),
                Err(_) => v.text.clone().into(),
            }
        }
    }

    /// `kv` and `phases` for the dss writer: the written token (evaluated
    /// when not a plain number), the materialized default otherwise.
    fn stash_kv_and_phases(&self, props: &Props, extras: &mut Extras, kv: f64, phases: usize) {
        let kv_value = match props.by_name.get("kv") {
            Some(written) => self.stash_numeric(written),
            None => kv.into(),
        };
        extras.insert("kv".into(), kv_value);
        let phases_value = match props.by_name.get("phases") {
            Some(written) => self.stash_numeric(written),
            None => (phases as u64).into(),
        };
        extras.insert("phases".into(), phases_value);
        // A 1 phase delta types as SinglePhase, indistinguishable from a wye
        // spot load without the written token; the writer reads this stash to
        // re-emit conn=delta.
        if let Some(written) = props.by_name.get("conn") {
            extras.insert("conn".into(), written.text.clone().into());
        }
    }

    /// The property's value, or the class default recorded with provenance.
    fn f64_or(
        &mut self,
        props: &Props,
        key: &'static str,
        class: &str,
        name: &str,
        default: f64,
    ) -> f64 {
        if let Some(v) = self.f64_prop(props.get(key)) {
            v
        } else {
            self.defaulted(class, name, key);
            default
        }
    }

    fn usize_or(
        &mut self,
        props: &Props,
        key: &'static str,
        class: &str,
        name: &str,
        default: usize,
    ) -> usize {
        if let Some(v) = self.usize_prop(props.get(key)) {
            v
        } else {
            self.defaulted(class, name, key);
            default
        }
    }

    /// Registers a bus connection and returns the terminal names for the
    /// element. `phases` conductors default to nodes 1..=phases; conductors
    /// beyond that default to ground. `keep` limits how many conductors the
    /// terminal map lists (delta maps exclude the unused trailing conductor).
    fn terminals(
        &mut self,
        spec: &BusSpec,
        phases: usize,
        nconds: usize,
        keep: usize,
    ) -> Vec<String> {
        let mut nodes: Vec<i32> = (1..=i32::try_from(nconds).unwrap_or(i32::MAX)).collect();
        for n in nodes.iter_mut().skip(phases) {
            *n = 0;
        }
        for (i, &n) in spec.nodes.iter().enumerate().take(nconds) {
            nodes[i] = n.max(0); // parser marks bad nodes -1; treat as ground
        }
        let key = spec.name.to_ascii_lowercase();
        let state = self.buses.entry(key.clone()).or_insert_with(|| {
            self.bus_order.push(key.clone());
            BusState {
                display: spec.name.clone(),
                nodes: std::collections::BTreeSet::new(),
            }
        });
        for &n in nodes.iter().take(keep) {
            state.nodes.insert(n);
        }
        nodes.truncate(keep);
        nodes.iter().map(ToString::to_string).collect()
    }

    // ----- load ----------------------------------------------------------

    /// Final (kWBase, kvarBase, PFNominal, LoadSpecType) after the last
    /// edit boundary, with write provenance for kw and pf.
    ///
    /// Load.cpp runs RecalcElementData at the end of EVERY Edit (~773), so
    /// kw/kvar/pf fold per edit, not flat. Within an edit, kw (case 4,
    /// ~691) sets LoadSpecType 0 (kW + PF), kvar (case 12, ~753) sets 1
    /// (kW + kvar), and pf (case 5, ~699) updates PFNominal without
    /// touching the spec. The boundary recalc (~1342) rederives kvar from
    /// kW and PF under spec 0, and PFNominal from kW and kvar under spec 1
    /// (~1352-1360). like= splices the source's boundaries in the raw
    /// layer, matching MakeLike's copy of the recalculated values.
    fn load_power(&mut self, obj: &RawObject) -> LoadPower {
        let mut s = LoadPower::default();
        let mut start = 0;
        for end in obj.edit_bounds() {
            for p in &obj.props[start..end] {
                if let Some(key @ ("kw" | "kvar" | "kva" | "pf")) = p.name.as_deref() {
                    s.property(key, &p.value, Some(self.vars));
                }
            }
            start = end;
            s.finish();
        }
        s
    }

    fn load_voltage_model(
        &mut self,
        props: &Props<'_>,
        phases: usize,
        model: i64,
        v_nom: Vec<f64>,
        (v_low_pu, v_min_pu, v_max_pu): (f64, f64, f64),
    ) -> DistLoadVoltageModel {
        if model == 2 {
            return DistLoadVoltageModel::ConstantImpedance { v_nom };
        }
        if matches!(model, 3 | 4) {
            let (p, q) = if model == 3 {
                (0.0, 2.0)
            } else {
                (
                    self.f64_prop(props.get("cvrwatts")).unwrap_or(1.0),
                    self.f64_prop(props.get("cvrvars")).unwrap_or(2.0),
                )
            };
            return DistLoadVoltageModel::BoundedExponential {
                v_nom,
                gamma_p: vec![p; phases],
                gamma_q: vec![q; phases],
                v_low_pu,
                v_min_pu,
                v_max_pu,
            };
        }
        if !matches!(model, 1 | 5 | 8) {
            return DistLoadVoltageModel::ConstantPower { v_nom };
        }
        let coefficients = match model {
            1 => vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            5 => vec![0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            _ => props
                .get("zipv")
                .and_then(|v| v.to_vector(Some(self.vars)).ok())
                .unwrap_or_default(),
        };
        let repeated = |index| {
            coefficients
                .get(index)
                .map_or_else(Vec::new, |v| vec![*v; phases])
        };
        DistLoadVoltageModel::BoundedZip {
            v_nom,
            alpha_z: repeated(0),
            alpha_i: repeated(1),
            alpha_p: repeated(2),
            beta_z: repeated(3),
            beta_i: repeated(4),
            beta_p: repeated(5),
            v_low_pu,
            v_min_pu,
            v_max_pu,
            cutoff_pu: coefficients.get(6).copied().unwrap_or(0.0),
        }
    }

    fn load(&mut self, obj: &RawObject, raw: &RawDss) -> DistLoad {
        let props = Props::new(obj);
        let phases = self.usize_or(&props, "phases", "load", &obj.name, dd::load::PHASES);
        let conn_delta = props.get("conn").is_some_and(|v| {
            v.text.to_ascii_lowercase().starts_with('d') || v.text.eq_ignore_ascii_case("ll")
        });
        let kv = self.f64_or(&props, "kv", "load", &obj.name, dd::load::KV);
        let LoadPower {
            kw,
            kvar: q_total,
            pf,
            spec_kvar,
            kw_written,
            pf_written,
            ..
        } = raw
            .load_power(&obj.name)
            .cloned()
            .unwrap_or_else(|| self.load_power(obj));
        if !kw_written {
            self.defaulted("load", &obj.name, "kw");
        }
        // Mark the walked properties consumed so they stay out of extras.
        let _ = (
            props.get("kw"),
            props.get("kvar"),
            props.get("pf"),
            props.get("kva"),
        );
        // When the final spec is 0, q derives from the power factor; the
        // source pf rides in extras so the dss writer can emit pf= and let
        // the engine do its own trigonometry — transcendental rounding
        // across implementations would otherwise leak into regenerated
        // cases. Under spec 1 the writer emits kvar=.
        let mut pf_source: Option<f64> = None;
        if !spec_kvar {
            if !pf_written {
                self.defaulted("load", &obj.name, "pf");
            }
            pf_source = Some(pf);
        }
        let model = self
            .usize_prop(props.get("model"))
            .map_or(dd::load::MODEL, |m| i64::try_from(m).unwrap_or(i64::MAX));

        let spec = bus_spec(props.get("bus1"), "");
        let nconds = if conn_delta && phases == 3 {
            phases
        } else {
            phases + 1
        };
        let map = self.terminals(&spec, phases, nconds, nconds);

        let configuration = if phases == 1 {
            Configuration::SinglePhase
        } else if conn_delta {
            Configuration::Delta
        } else {
            Configuration::Wye
        };

        // kv is the load's own base and model its dss load model code;
        // both ride in extras for the writers (the kv default materializes
        // here like every other constructor default), while the typed
        // fields hold explicit power per phase. phases rides too: a 2
        // phase delta load also has 3 conductors, so the terminal map
        // alone cannot reconstruct `phases=`.
        let (v_low_pu, v_min_pu, v_max_pu) = if matches!(model, 1 | 3 | 4 | 5 | 8) {
            (
                self.f64_prop(props.get("vlowpu")).unwrap_or(0.5),
                self.f64_prop(props.get("vminpu")).unwrap_or(0.95),
                self.f64_prop(props.get("vmaxpu")).unwrap_or(1.05),
            )
        } else {
            (0.5, 0.95, 1.05)
        };
        let mut extras = extras_from_leftovers(&props);
        self.stash_kv_and_phases(&props, &mut extras, kv, phases);
        if let Some(pf) = pf_source {
            extras.insert("pf".into(), pf.into());
        }
        if model != 1 {
            extras.insert("model".into(), model.into());
        }
        let v_phase = if phases >= 2 && configuration == Configuration::Wye {
            crate::electrical::calc_wye_phase_voltage(kv * 1e3)
        } else {
            kv * 1e3
        };
        let v_nom = vec![v_phase; phases];
        let voltage_model =
            self.load_voltage_model(&props, phases, model, v_nom, (v_low_pu, v_min_pu, v_max_pu));
        if model == 4 {
            extras.remove("cvrwatts");
            extras.remove("cvrvars");
        }
        DistLoad {
            name: obj.name.clone(),
            bus: spec.name,
            terminal_map: map,
            configuration,
            p_nom: vec![kw * 1e3 / phases as f64; phases],
            q_nom: vec![q_total * 1e3 / phases as f64; phases],
            voltage_model,
            extras,
        }
    }

    // ----- transformer ---------------------------------------------------

    #[allow(clippy::too_many_lines)] // OpenDSS transformer edits must be replayed in order
    fn transformer(
        &mut self,
        obj: &RawObject,
        raw: &RawDss,
        index: usize,
    ) -> std::result::Result<DistTransformer, String> {
        // Order matters: wdg= switches the winding under edit, windings=
        // reallocates. Walk assignments sequentially.
        let mut phases = dd::transformer::PHASES;
        let mut n_windings = dd::transformer::WINDINGS;
        let mut windings = vec![WindingRaw::default(); n_windings];
        let mut active = 0usize;
        let mut xhl = dd::transformer::XHL;
        let mut xht = dd::transformer::XHT;
        let mut xlt = dd::transformer::XLT;
        let mut xhl_specified = false;
        let mut xsc_pct = vec![dd::transformer::XHL];
        let mut extras = Extras::new();
        let conn_is_delta =
            |t: &str| t.to_ascii_lowercase().starts_with('d') || t.eq_ignore_ascii_case("ll");
        let mut begin = 0;
        for end in obj.edit_bounds() {
            let mut scalar_reactance_changed = false;
            for (offset, p) in obj.props.iter().enumerate().take(end).skip(begin) {
                let Some(name) = &p.name else { continue };
                let v = &p.value;
                match name.as_str() {
                    "xfmrcode" => {
                        let point = raw.line_history[&index].xfmrcodes.get(&offset)
                            .ok_or("missing XfmrCode binding")?
                            .ok_or("XfmrCode did not exist at assignment")?;
                        let code = super::xfmrcode::resolve(raw, point)?;
                        phases = code.phases;
                        n_windings = code.windings.len();
                        let buses: Vec<_> = windings.iter().map(|w| w.bus.clone()).collect();
                        windings = code.windings.iter().enumerate().map(|(i, w)| WindingRaw {
                            bus: buses.get(i).cloned().flatten(),
                            conn_delta: w.delta, kv: w.kv, kva: w.kva, tap: w.tap,
                            r_pct: w.r, r_neutral: Some(w.rneut), x_neutral: Some(w.xneut),
                            kv_specified: true, kva_specified: true,
                        }).collect();
                        if active >= n_windings { return Err("XfmrCode leaves an invalid winding selector".into()); }
                        [xhl, xht, xlt] = code.x;
                        xsc_pct = code.xsc;
                        xhl_specified = true;
                        // FetchXfmrCode immediately calls RecalcElementData.
                        if scalar_reactance_changed && n_windings <= 3 {
                            let count = xsc_pct.len();
                            xsc_pct.clone_from_slice(&code.x[..count]);
                        }
                        scalar_reactance_changed = false;
                        for (key, value) in code.extras {
                            extras.insert(key, value.into());
                        }
                    }

                    "phases" => {
                        phases = self.usize_prop(Some(v)).unwrap_or(phases);
                    }
                    "windings" => {
                        n_windings = self.usize_prop(Some(v)).unwrap_or(n_windings).max(1);
                        windings = vec![WindingRaw::default(); n_windings];
                        active = 0;
                    }
                    "wdg" => {
                        let k = self.usize_prop(Some(v)).unwrap_or(1).max(1);
                        grow(
                            &mut windings,
                            k,
                            &mut n_windings,
                            &obj.name,
                            &mut self.diags,
                        );
                        active = k - 1;
                    }
                    "bus" => windings[active].bus = Some(v.to_bus_spec()),
                    "conn" => windings[active].conn_delta = conn_is_delta(&v.text),
                    "kv" | "kva" | "tap" | "%r" | "rneut" | "xneut" => {
                        let parsed = self.f64_prop(Some(v));
                        let w = &mut windings[active];
                        match name.as_str() {
                            "kv" => {
                                w.kv = parsed.unwrap_or(w.kv);
                                w.kv_specified = true;
                            }
                            "kva" => {
                                let rating = parsed.unwrap_or(w.kva);
                                w.kva = rating;
                                w.kva_specified = true;
                                // Native scalar setters synchronize all windings
                                // from winding1, or winding1 from winding2 on a
                                // two-winding unit. The kvas array does not.
                                if active == 0 {
                                    for other in &mut windings[1..] {
                                        other.kva = rating;
                                        other.kva_specified = true;
                                    }
                                } else if n_windings == 2 {
                                    windings[0].kva = rating;
                                    windings[0].kva_specified = true;
                                }
                            }
                            "tap" => w.tap = parsed.unwrap_or(w.tap),
                            "%r" => w.r_pct = parsed.unwrap_or(w.r_pct),
                            "rneut" => w.r_neutral = parsed,
                            "xneut" => w.x_neutral = parsed,
                            _ => unreachable!("matched transformer scalar property"),
                        }
                    }
                    "buses" | "conns" => {
                        let items = v.to_string_list(Some(self.vars));
                        grow(
                            &mut windings,
                            items.len(),
                            &mut n_windings,
                            &obj.name,
                            &mut self.diags,
                        );
                        apply_winding_strings(&mut windings, name, &items);
                        // Native array setters visit every winding, including
                        // omitted entries, and leave the final one selected.
                        active = n_windings - 1;
                    }
                    "kvs" | "kvas" | "taps" | "%rs" => match v.to_vector(Some(self.vars)) {
                        Ok(items) => {
                            grow(
                                &mut windings,
                                items.len(),
                                &mut n_windings,
                                &obj.name,
                                &mut self.diags,
                            );
                            apply_winding_numbers(&mut windings, name, &items);
                            active = n_windings - 1;
                        }
                        Err(e) => self.warn(
                            &C::READ_DSS_VALUE_DEFAULTED,
                            format!("transformer {}: {name}: {e}", obj.name),
                        ),
                    },
                    "%loadloss" => {
                        // The engine splits load loss across the first two
                        // windings: %R each = %loadloss / 2 (Transformer.cpp,
                        // property 26). The written value also rides in extras
                        // for the canonical echo.
                        if let Some(ll) = self.f64_prop(Some(v)) {
                            for w in windings.iter_mut().take(2) {
                                w.r_pct = ll / 2.0;
                            }
                        }
                        extras.insert("%loadloss".to_string(), v.text.clone().into());
                    }
                    "xhl" | "x12" => {
                        xhl = self.f64_prop(Some(v)).unwrap_or(xhl);
                        if xhl == 0.0 { xhl = dd::transformer::XHL; }
                        xhl_specified = true;
                        scalar_reactance_changed = true;
                    }
                    "xht" | "x13" => {
                        xht = self.f64_prop(Some(v)).unwrap_or(xht);
                        if xht == 0.0 { xht = dd::transformer::XHT; }
                        scalar_reactance_changed = true;
                    }
                    "xlt" | "x23" => {
                        xlt = self.f64_prop(Some(v)).unwrap_or(xlt);
                        if xlt == 0.0 { xlt = dd::transformer::XLT; }
                        scalar_reactance_changed = true;
                    }
                    "xscarray" => match v.to_vector(Some(self.vars)) {
                        Ok(items) if items.len() == n_windings * (n_windings - 1) / 2 => {
                            xsc_pct = items;
                            xhl_specified = true;
                        }
                        Ok(items) => self.warn(
                            &C::READ_DSS_VALUE_DEFAULTED,
                            format!(
                                "transformer {}: xscarray has {} values; expected {} for {n_windings} windings; retained reactances apply",
                                obj.name, items.len(), n_windings * (n_windings - 1) / 2,
                            ),
                        ),
                        Err(e) => self.warn(
                            &C::READ_DSS_VALUE_DEFAULTED,
                            format!("transformer {}: xscarray: {e}", obj.name),
                        ),
                    },
                    other if x_pair_key(other).is_some() => {
                        if let Some((i, j)) = x_pair_key(other) {
                            let x = self.f64_prop(Some(v)).unwrap_or(0.0);
                            if let Some(index) = pair_keys(n_windings).iter().position(|pair| *pair == (i, j)) {
                                xsc_pct[index] = x;
                            }
                        }
                    }
                    other => {
                        extras.insert(other.to_string(), v.text.clone().into());
                    }
                }
                xsc_pct.resize(n_windings * (n_windings - 1) / 2, dd::transformer::XLT);
            }
            // OpenDSS reapplies all scalar reactances at the end of an edit.
            if scalar_reactance_changed && (2..=3).contains(&n_windings) {
                xsc_pct[0] = xhl;
                if n_windings == 3 {
                    xsc_pct[1] = xht;
                    xsc_pct[2] = xlt;
                }
            }
            begin = end;
        }

        if !xhl_specified {
            self.defaulted("transformer", &obj.name, "xhl");
        }
        let native_ports: Vec<Vec<String>> = if raw.line_history[&index]
            .events
            .iter()
            .any(|e| e.terminal_state.is_some())
        {
            windings
                .iter()
                .enumerate()
                .map(|(i, w)| {
                    let spec = w.bus.clone().unwrap_or_else(|| {
                        Value::new(format!("{}_w{}", obj.name, i + 1)).to_bus_spec()
                    });
                    self.terminals(&spec, phases, phases + 1, phases + 1)
                })
                .collect()
        } else {
            Vec::new()
        };
        let out = self.finish_windings(&windings, phases, &obj.name);

        self.transformer_terminal_state(
            obj,
            raw,
            index,
            DistTransformer {
                name: obj.name.clone(),
                windings: out,
                xsc_pct,
                phases,
                extras,
            },
            &native_ports,
        )
    }

    /// Resolves winding bus specs, terminal maps, and SI ratings, recording
    /// provenance for defaulted kv/kva.
    fn finish_windings(
        &mut self,
        windings: &[WindingRaw],
        phases: usize,
        name: &str,
    ) -> Vec<DistWinding> {
        let mut out = Vec::with_capacity(windings.len());
        for (i, w) in windings.iter().enumerate() {
            if !w.kv_specified {
                self.defaulted("transformer", name, "kv");
            }
            if !w.kva_specified {
                self.defaulted("transformer", name, "kva");
            }
            let spec = w
                .bus
                .clone()
                .unwrap_or_else(|| Value::new(format!("{name}_w{}", i + 1)).to_bus_spec());
            // Each winding terminal has phases + 1 conductors; wye keeps its
            // neutral in the map. Delta with one or two phases uses an open
            // chain: it needs the
            // additional hot terminal. Only a closed three-phase delta has
            // an unused trailing conductor.
            let keep = if w.conn_delta && phases >= 3 {
                phases
            } else {
                phases + 1
            };
            let map = self.terminals(&spec, phases, phases + 1, keep);
            out.push(DistWinding {
                bus: spec.name,
                terminal_map: map,
                conn: if w.conn_delta {
                    DistWindingConn::Delta
                } else {
                    DistWindingConn::Wye
                },
                v_ref: w.kv * 1e3,
                s_rating: w.kva * 1e3,
                r_pct: w.r_pct,
                tap: w.tap,
                r_neutral: w.r_neutral,
                x_neutral: w.x_neutral,
            });
        }
        out
    }

    // ----- capacitor → shunt ---------------------------------------------

    fn capacitor(&mut self, obj: &RawObject, raw: &RawDss) {
        if !self.common_return_capacitor(obj, raw) {
            self.kvar_shunt(obj, CAPACITOR_KVAR_SHUNT);
        }
    }

    // ----- reactor → shunt -----------------------------------------------

    /// A grounding (shunt) reactor specified by `kvar`/`kv` maps to a shunt
    /// with inductive (negative) susceptance, the sign mirror of a capacitor.
    /// A reactor from a bus terminal to the same bus's node 0 is also a shunt;
    /// when it uses `r`/`x`, store the equivalent conductance and susceptance.
    /// Explicit scalar series reactors use a conductor-resolved impedance branch.
    fn reactor(&mut self, obj: &RawObject, raw: &RawDss) {
        if self.rated_resistive_reactor(obj, raw) {
            return;
        }
        let props = Props::new(obj);
        let phases = self.usize_or(&props, "phases", "reactor", &obj.name, dd::reactor::PHASES);
        if phases == 0 {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "reactor {}: nonpositive `phases` value is not a typed shunt; kept untyped",
                    obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        let bus = bus_spec(props.get("bus1"), "");
        let bus2 = props.get("bus2").map(super::lex::Value::to_bus_spec);
        let explicit_single_grounding = bus2
            .as_ref()
            .is_some_and(|return_bus| explicit_single_terminal_ground_return(&bus, return_bus));
        let grounding_return = explicit_single_grounding
            || bus2
                .as_ref()
                .is_some_and(|return_bus| same_bus_ground_return(&bus, return_bus, phases));

        if let Some(bus2) = bus2.as_ref().filter(|_| !grounding_return) {
            if let Err(reason) = self.series_reactor(obj, &props, &bus, bus2, phases, raw) {
                self.warn(
                    &C::READ_DSS_OBJECT_UNTYPED,
                    format!("reactor {}: {reason}; kept untyped", obj.name),
                );
                self.net
                    .untyped_objects_mut()
                    .push(UntypedObject::from(obj));
            }
            return;
        }

        if let Some(form) = REACTOR_IMPEDANCE_FORMS
            .iter()
            .find(|k| !matches!(**k, "r" | "x") && props.by_name.contains_key(**k))
        {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "reactor {}: impedance form (`{form}`) is not typed yet; kept untyped",
                    obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        let has_rx = props.by_name.contains_key("r") || props.by_name.contains_key("x");
        if has_rx {
            if grounding_return {
                let grounding_phases = if explicit_single_grounding { 1 } else { phases };
                self.grounding_impedance_reactor(obj, &props, &bus, grounding_phases);
            } else {
                let form = if props.by_name.contains_key("r") {
                    "r"
                } else {
                    "x"
                };
                self.warn(
                    &C::READ_DSS_OBJECT_UNTYPED,
                    format!(
                        "reactor {}: impedance form (`{form}`) is not typed yet; kept untyped",
                        obj.name
                    ),
                );
                self.net
                    .untyped_objects_mut()
                    .push(UntypedObject::from(obj));
            }
            return;
        }

        self.kvar_shunt_with_props(obj, &props, REACTOR_KVAR_SHUNT);
    }

    fn grounding_impedance_reactor(
        &mut self,
        obj: &RawObject,
        props: &Props<'_>,
        bus: &BusSpec,
        phases: usize,
    ) {
        // An absent `r`/`x` key defaults to 0, but a key whose token fails to
        // evaluate keeps the object untyped instead of silently substituting 0,
        // which would emit a lossless grounding reactor with no warning that
        // the resistance was dropped.
        let term = |v: Option<&Value>| v.map_or(Ok(0.0), |val| val.to_f64(Some(self.vars)));
        let (Ok(resistance), Ok(reactance)) = (term(props.get("r")), term(props.get("x"))) else {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "reactor {}: `r`/`x` does not evaluate to a number; kept untyped",
                    obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        };
        let denom = resistance * resistance + reactance * reactance;
        if !denom.is_finite() || denom <= 0.0 {
            self.warn(&C::READ_DSS_OBJECT_UNTYPED, format!(
                "reactor {}: zero impedance grounding reactor is not a typed shunt; kept untyped",
                obj.name
            ));
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        let map = self.terminals(bus, phases, phases + 1, phases);
        let dim = map.len();
        let mut conductance = vec![vec![0.0; dim]; dim];
        let mut susceptance = vec![vec![0.0; dim]; dim];
        let y_g = resistance / denom;
        let y_b = -reactance / denom;
        for idx in 0..dim {
            conductance[idx][idx] = y_g;
            susceptance[idx][idx] = y_b;
        }
        self.net.shunts_mut().push(DistShunt {
            name: obj.name.clone(),
            bus: bus.name.clone(),
            terminal_map: map,
            g: conductance,
            b: susceptance,
            extras: extras_from_leftovers(props),
        });
    }

    fn kvar_shunt(&mut self, obj: &RawObject, spec: KvarShuntSpec) {
        let props = Props::new(obj);
        self.kvar_shunt_with_props(obj, &props, spec);
    }

    // One block per object field; splitting it would scatter a list that
    // reads end to end.
    #[expect(clippy::too_many_lines)]
    fn kvar_shunt_with_props(&mut self, obj: &RawObject, props: &Props<'_>, spec: KvarShuntSpec) {
        let phases = self.usize_or(props, "phases", spec.class, &obj.name, spec.default_phases);
        if phases == 0 {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "{} {}: nonpositive `phases` value is not a typed shunt; kept untyped",
                    spec.class, obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        // InterpretConnection: `d*` and `ll` are delta for both Capacitor and
        // Reactor. Delta banks are line to line shunts represented by a nodal
        // admittance matrix.
        let conn_delta = props.get("conn").is_some_and(|v| {
            v.text.to_ascii_lowercase().starts_with('d') || v.text.eq_ignore_ascii_case("ll")
        });
        let bus = bus_spec(props.get("bus1"), "");
        if let Some(return_bus) = props.get("bus2").map(super::lex::Value::to_bus_spec)
            && !same_bus_ground_return(&bus, &return_bus, phases)
        {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "{} {}: series {} (bus2) are not typed yet; kept untyped",
                    spec.class, obj.name, spec.series_name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }

        if conn_delta && phases == 1 && bus.nodes.len() < 2 {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "{} {}: single phase delta shunt needs two bus nodes; kept untyped",
                    spec.class, obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        // Read the first kvar array entry, as the DSS engine does for a
        // grounding shunt bank.
        let kvar = props
            .get("kvar")
            .and_then(|v| v.to_vector(Some(self.vars)).ok())
            .and_then(|v| v.first().copied())
            .unwrap_or_else(|| {
                self.defaulted(spec.class, &obj.name, "kvar");
                spec.default_kvar
            });
        let kv = self.f64_or(props, "kv", spec.class, &obj.name, spec.default_kv);
        let v_ref = bank_coil_voltage(kv, phases, conn_delta);
        // `kvar_shunt_matrix` divides by `v_ref * v_ref`; a positive but tiny
        // `v_ref` can square to zero (or a non-finite) and turn the admittance
        // into an infinity, so reject the squared value here too.
        let v_sq = v_ref * v_ref;
        if !v_ref.is_finite() || v_ref <= 0.0 || !v_sq.is_finite() || v_sq == 0.0 {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "{} {}: invalid `kv` value is not a typed shunt; kept untyped",
                    spec.class, obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }

        let (nconds, keep) = if conn_delta {
            let keep = match phases {
                1 => 2,
                2 => 3,
                _ => phases,
            };
            (keep, keep)
        } else {
            // The default return is the same bus's ground; register the ground
            // connection but keep the map and matrices phase only, the shape a
            // shunt-to-ground admittance has downstream.
            (phases + 1, phases)
        };
        let map = self.terminals(&bus, phases, nconds, keep);
        let Some(susceptance) =
            kvar_shunt_matrix(&map, phases, conn_delta, kvar, v_ref, spec.b_sign)
        else {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "{} {}: delta shunt terminal map is not typed; kept untyped",
                    spec.class, obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        };
        let mut extras = extras_from_leftovers(props);
        self.stash_kv_and_phases(props, &mut extras, kv, phases);
        extras.insert("kvar".into(), kvar.into());
        if conn_delta {
            extras.insert("conn".into(), "delta".into());
        }
        self.net.shunts_mut().push(DistShunt {
            name: obj.name.clone(),
            bus: bus.name,
            terminal_map: map,
            g: vec![vec![0.0; susceptance.len()]; susceptance.len()],
            b: susceptance,
            extras,
        });
    }

    // ----- generator -----------------------------------------------------

    fn retain_generator_model(&mut self, obj: &RawObject, extras: &mut Extras) {
        if obj
            .get("model")
            .is_some_and(|v| v.to_i64(Some(self.vars)) == Ok(6))
        {
            // Resolve expressions now; readiness cannot reconstruct source variables.
            extras.insert("model".into(), 6.into());
            self.warn(&C::READ_DSS_RETAINED_SOURCE_ONLY, format!(
                "generator {}: model 6 user-library voltage/current behavior is source-only; nominal P/Q is not a typed electrical equivalent", obj.name));
        }
    }

    fn generator(&mut self, obj: &RawObject) -> DistGenerator {
        let props = Props::new(obj);
        let phases = self.usize_or(
            &props,
            "phases",
            "generator",
            &obj.name,
            dd::generator::PHASES,
        );
        // InterpretConnection (generator.cpp ~299): `d*` and `ll` are delta.
        let conn_delta = props.get("conn").is_some_and(|v| {
            v.text.to_ascii_lowercase().starts_with('d') || v.text.eq_ignore_ascii_case("ll")
        });
        // generator.cpp: kw and pf writes (props 4-5, side effect ~588)
        // call SyncUpPowerQuantities (~3879), rederiving kvar from kW and
        // PF; a kvar write (Set_Presentkvar, ~3857) stores kvar and
        // rederives PF from kW and kvar. The state carries across writes
        // in source order, seeded by the constructor values. Verified
        // asymmetry with Load: the generator resyncs eagerly AT each write
        // and has no end-of-edit recalc, so a flat fold over all writes is
        // correct here while loads need the per edit boundary walk above.
        let mut kw = dd::generator::KW;
        let mut kvar = dd::generator::KVAR;
        let mut pf = dd::generator::PF;
        let (mut kw_written, mut q_written) = (false, false);
        for p in &obj.props {
            let Some(key @ ("kw" | "kvar" | "pf")) = p.name.as_deref() else {
                continue;
            };
            let Some(v) = self.f64_prop(Some(&p.value)) else {
                continue;
            };
            match key {
                "kw" | "pf" => {
                    if key == "kw" {
                        kw = v;
                        kw_written = true;
                    } else {
                        pf = v;
                        q_written = true;
                    }
                    if pf != 0.0 {
                        kvar = kw
                            * powerio_core::electrical::calc_reactive_ratio(
                                pf,
                                powerio_core::electrical::ReactiveRatioForm::OpenDss,
                            );
                    }
                }
                _ => {
                    kvar = v;
                    q_written = true;
                    let kva = kw.hypot(kvar);
                    pf = if kva == 0.0 { 1.0 } else { kw / kva };
                    if kw * kvar < 0.0 {
                        pf = -pf;
                    }
                }
            }
        }
        if !kw_written {
            self.defaulted("generator", &obj.name, "kw");
        }
        if !q_written {
            self.defaulted("generator", &obj.name, "kvar");
        }
        // Mark the walked properties consumed so they stay out of extras.
        let _ = (props.get("kw"), props.get("kvar"), props.get("pf"));
        let kv = self.f64_or(&props, "kv", "generator", &obj.name, dd::generator::KV);
        let maxkvar = self.f64_prop(props.get("maxkvar"));
        let minkvar = self.f64_prop(props.get("minkvar"));

        let spec = bus_spec(props.get("bus1"), "");
        let nconds = if conn_delta && phases == 3 {
            phases
        } else {
            phases + 1
        };
        let map = self.terminals(&spec, phases, nconds, nconds);

        let per_phase = |total_kw: f64| vec![total_kw * 1e3 / phases as f64; phases];
        let mut extras = extras_from_leftovers(&props);
        self.stash_kv_and_phases(&props, &mut extras, kv, phases);
        self.retain_generator_model(obj, &mut extras);
        // Preserve native voltage-law defaults when a parsed generator is
        // subsequently emitted from the typed value or restored from IR.
        extras
            .entry("vminpu".into())
            .or_insert_with(|| dd::generator::VMINPU.to_string().into());
        extras
            .entry("vmaxpu".into())
            .or_insert_with(|| dd::generator::VMAXPU.to_string().into());
        DistGenerator {
            name: obj.name.clone(),
            bus: spec.name,
            terminal_map: map,
            configuration: if phases == 1 {
                Configuration::SinglePhase
            } else if conn_delta {
                Configuration::Delta
            } else {
                Configuration::Wye
            },
            p_nom: per_phase(kw),
            q_nom: per_phase(kvar),
            p_min: None,
            p_max: None,
            q_min: minkvar.map(per_phase),
            q_max: maxkvar.map(per_phase),
            cost: None,
            s_max: None,
            i_max: None,
            extras,
        }
    }

    // ----- PVSystem / InvControl ----------------------------------------

    fn pvsystem(&mut self, obj: &RawObject) {
        let props = Props::new(obj);
        let phases = self.usize_or(
            &props,
            "phases",
            "pvsystem",
            &obj.name,
            dd::pvsystem::PHASES,
        );
        if phases == 0 {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "pvsystem {}: nonpositive `phases` value is not typed; kept untyped",
                    obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        let conn_delta = props.get("conn").is_some_and(|v| {
            v.text.to_ascii_lowercase().starts_with('d') || v.text.eq_ignore_ascii_case("ll")
        });
        let spec = bus_spec(props.get("bus1"), "");
        let nconds = if conn_delta && phases == 3 {
            phases
        } else {
            phases + 1
        };
        let map = self.terminals(&spec, phases, nconds, nconds);
        let kv = self.f64_or(&props, "kv", "pvsystem", &obj.name, dd::pvsystem::KV);
        let irradiance = self.f64_or(
            &props,
            "irradiance",
            "pvsystem",
            &obj.name,
            dd::pvsystem::IRRADIANCE,
        );
        let pmpp = self.f64_or(&props, "pmpp", "pvsystem", &obj.name, dd::pvsystem::PMPP);
        let pct_pmpp = self
            .f64_prop(props.get("%pmpp"))
            .or_else(|| self.f64_prop(props.get("pctpmpp")))
            .unwrap_or(dd::pvsystem::PCT_PMPP);
        let kva = self
            .f64_prop(props.get("kva"))
            .unwrap_or(pmpp.max(f64::EPSILON));
        let per_phase = |total_kw: f64| vec![total_kw * 1e3 / phases as f64; phases];
        let p_avail = pmpp * irradiance * pct_pmpp / 100.0 * 1e3;
        let q_max = self
            .f64_prop(props.get("kvarmax"))
            .map(per_phase)
            .or_else(|| Some(vec![kva * 1e3 / phases as f64; phases]));
        let q_min = self
            .f64_prop(props.get("kvarmaxabs"))
            .map(|v| vec![-v * 1e3 / phases as f64; phases])
            .or_else(|| q_max.as_ref().map(|v| v.iter().map(|x| -*x).collect()));
        let topology = if phases == 1 {
            IbrTopology::SinglePhase
        } else if conn_delta {
            IbrTopology::ThreeLeg
        } else {
            IbrTopology::FourLeg
        };
        let pf = self.f64_prop(props.get("pf"));
        let mut extras = extras_from_leftovers(&props);
        self.stash_kv_and_phases(&props, &mut extras, kv, phases);
        extras.remove("conn");
        let mut ibr = DistIbr {
            name: obj.name.clone(),
            bus: spec.name,
            terminal_map: map,
            topology,
            prime_mover: IbrPrimeMover::Pv,
            s_max: vec![kva * 1e3 / phases as f64; phases],
            i_max: None,
            p_avail: Some(p_avail),
            p_min: Some(vec![0.0; phases]),
            p_max: Some(per_phase(pmpp * pct_pmpp / 100.0)),
            q_min,
            q_max,
            control_profile: None,
            voltage_aggregation: None,
            extras,
        };
        if let Some(pf) = pf {
            let profile = format!("{}_pf", obj.name);
            ibr.control_profile = Some(profile.clone());
            self.net.control_profiles_mut().push(DistControlProfile {
                name: profile,
                power_factor: Some(PowerFactorControl { pf }),
                volt_var: None,
                volt_watt: None,
                extras: Extras::new(),
            });
        }
        self.net.ibrs_mut().push(ibr);
    }

    fn xycurve(&mut self, obj: &RawObject) {
        let props = Props::new(obj);
        let x = props
            .get("xarray")
            .and_then(|v| v.to_vector(Some(self.vars)).ok())
            .unwrap_or_default();
        let y = props
            .get("yarray")
            .and_then(|v| v.to_vector(Some(self.vars)).ok())
            .unwrap_or_default();
        if x.is_empty() || y.is_empty() {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "xycurve {}: xarray/yarray are incomplete; kept untyped",
                    obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        self.xycurves
            .insert(obj.name.to_ascii_lowercase(), XyCurveRaw { x, y });
    }

    fn invcontrol(&mut self, obj: &RawObject) {
        let props = Props::new(obj);
        let derlist = props
            .get("derlist")
            .map(|v| dss_name_list(&v.text))
            .unwrap_or_default();
        let mode = props
            .get("mode")
            .map(|v| v.text.to_ascii_lowercase())
            .unwrap_or_default();
        let combimode = props
            .get("combimode")
            .map(|v| v.text.to_ascii_lowercase())
            .unwrap_or_default();
        let mon = props
            .get("monvoltagecalc")
            .map(|v| v.text.to_ascii_lowercase())
            .unwrap_or_default();
        let voltage_reference = if mon.contains("avg") {
            ControlVoltageReference::PgAveraged
        } else {
            ControlVoltageReference::PgPerPhase
        };
        let mut profile = DistControlProfile::new(obj.name.clone());
        profile.volt_var =
            self.invcontrol_volt_var(obj, &props, &derlist, voltage_reference, &mode, &combimode);
        profile.volt_watt =
            self.invcontrol_volt_watt(&props, &derlist, voltage_reference, &mode, &combimode);
        if profile.power_factor.is_none()
            && profile.volt_var.is_none()
            && profile.volt_watt.is_none()
        {
            self.warn(
                &C::READ_DSS_OBJECT_UNTYPED,
                format!(
                    "invcontrol {}: control mode is not typed; kept untyped",
                    obj.name
                ),
            );
            self.net
                .untyped_objects_mut()
                .push(UntypedObject::from(obj));
            return;
        }
        for der in derlist {
            let name = der.rsplit_once('.').map_or(der.as_str(), |(_, name)| name);
            if let Some(ibr) = self
                .net
                .ibrs_mut()
                .iter_mut()
                .find(|ibr| ibr.name.eq_ignore_ascii_case(name))
            {
                ibr.control_profile = Some(profile.name.clone());
                if profile.volt_var.is_some() {
                    ibr.extras.remove("%pminnovars");
                    ibr.extras.remove("%pminkvarmax");
                }
            } else {
                self.warn(
                    &C::READ_DSS_REFERENCE_DROPPED,
                    format!(
                        "invcontrol {}: DER `{der}` does not match a typed PVSystem",
                        obj.name
                    ),
                );
            }
        }
        self.net.control_profiles_mut().push(profile);
    }

    fn invcontrol_volt_var(
        &mut self,
        obj: &RawObject,
        props: &Props<'_>,
        derlist: &[String],
        voltage_reference: ControlVoltageReference,
        mode: &str,
        combimode: &str,
    ) -> Option<VoltVarControl> {
        if !(mode.contains("voltvar") || combimode.contains("vv")) {
            return None;
        }
        let curve_name = props.get("vvc_curve1").map(|v| v.text.clone())?;
        let curve = self
            .xycurves
            .get(&curve_name.to_ascii_lowercase())
            .cloned()?;
        let base_v = self.control_base_voltage(derlist).unwrap_or_else(|| {
            self.warn(
                &C::READ_DSS_VALUE_DEFAULTED,
                format!(
                    "invcontrol {}: no rated voltage found for vvc_curve1; using 1 pu as 1 V",
                    obj.name
                ),
            );
            1.0
        });
        let q_ref = props
            .get("refreactivepower")
            .map(|v| v.text.to_ascii_uppercase())
            .filter(|s| s.contains("VARAVAL"))
            .map_or(ReactivePowerReference::VarMax, |_| {
                ReactivePowerReference::VarAvailable
            });
        let p_min_for_q = self
            .ibr_extra_f64(derlist, "%pminnovars")
            .or_else(|| self.f64_prop(props.get("%pminnovars")));
        let p_min_for_q_max = self
            .ibr_extra_f64(derlist, "%pminkvarmax")
            .or_else(|| self.f64_prop(props.get("%pminkvarmax")));
        Some(VoltVarControl {
            voltage_reference: Some(voltage_reference),
            breakpoints: curve.x.iter().map(|x| x * base_v).collect(),
            q_limits: if curve.y.len() >= 4 {
                vec![curve.y[3], curve.y[0]]
            } else {
                curve.y
            },
            q_unit: Some(ReactivePowerUnit::VaFraction),
            q_ref: Some(q_ref),
            p_min_for_q,
            p_min_for_q_max,
        })
    }

    fn invcontrol_volt_watt(
        &mut self,
        props: &Props<'_>,
        derlist: &[String],
        voltage_reference: ControlVoltageReference,
        mode: &str,
        combimode: &str,
    ) -> Option<VoltWattControl> {
        if !(mode.contains("voltwatt") || combimode.contains("vw")) {
            return None;
        }
        let curve_name = props
            .get("voltwatt_curve")
            .or_else(|| props.get("volt_watt_curve"))
            .map(|v| v.text.clone())?;
        let curve = self
            .xycurves
            .get(&curve_name.to_ascii_lowercase())
            .cloned()?;
        let base_v = self.control_base_voltage(derlist).unwrap_or(1.0);
        let p_ref = props
            .get("voltwattyaxis")
            .map(|v| v.text.to_ascii_uppercase())
            .map_or(ActivePowerReference::SMax, |s| {
                if s.contains("PAVAILABLE") {
                    ActivePowerReference::PAvailable
                } else if s.contains("PMPP") {
                    ActivePowerReference::PMax
                } else {
                    ActivePowerReference::SMax
                }
            });
        Some(VoltWattControl {
            voltage_reference: Some(voltage_reference),
            breakpoints: curve.x.iter().map(|x| x * base_v).collect(),
            p_limits: if curve.y.len() >= 2 {
                vec![curve.y[1], curve.y[0]]
            } else {
                curve.y
            },
            p_unit: Some(ActivePowerUnit::VaFraction),
            p_ref: Some(p_ref),
        })
    }

    fn ibr_extra_f64(&self, derlist: &[String], key: &str) -> Option<f64> {
        derlist.iter().find_map(|der| {
            let name = der.rsplit_once('.').map_or(der.as_str(), |(_, name)| name);
            self.net
                .ibrs()
                .iter()
                .find(|ibr| ibr.name.eq_ignore_ascii_case(name))
                .and_then(|ibr| ibr.extras.get(key))
                .and_then(json_value_f64)
        })
    }

    fn control_base_voltage(&self, derlist: &[String]) -> Option<f64> {
        let der = derlist.first()?;
        let name = der.rsplit_once('.').map_or(der.as_str(), |(_, name)| name);
        let ibr = self
            .net
            .ibrs()
            .iter()
            .find(|ibr| ibr.name.eq_ignore_ascii_case(name))?;
        let kv = ibr
            .extras
            .get("kv")
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .unwrap_or(dd::pvsystem::KV);
        Some(match ibr.topology {
            IbrTopology::FourLeg => crate::electrical::calc_wye_phase_voltage(kv * 1e3),
            IbrTopology::SinglePhase | IbrTopology::ThreeLeg => kv * 1e3,
        })
    }

    // ----- controls ------------------------------------------------------

    fn swtcontrol(&mut self, obj: &RawObject) {
        let props = Props::new(obj);
        let target = props.get("switchedobj").map_or("", |v| v.text.as_str());
        let line_name = target.split_once('.').map_or(target, |(_, name)| name);
        if !self
            .net
            .lines()
            .iter()
            .any(|line| line.name.eq_ignore_ascii_case(line_name))
        {
            self.warn(
                &C::READ_DSS_REFERENCE_DROPPED,
                format!(
                    "swtcontrol {}: switched object `{target}` has no typed line",
                    obj.name,
                ),
            );
        }
        if props.get("state").is_some() {
            self.warn(&C::READ_DSS_LINE_UNRESOLVED, format!(
                "swtcontrol {}: explicit State changes line terminals; fixed open/close state lowering is unfinished", obj.name,
            ));
        } else {
            self.warn(&C::READ_DSS_RETAINED_SOURCE_ONLY, format!(
                "swtcontrol {}: active control execution is excluded; Action and Normal do not set the initial line state, so its fixed circuit state is retained", obj.name,
            ));
        }
        self.net
            .untyped_objects_mut()
            .push(UntypedObject::from(obj));
    }

    fn regcontrol(&mut self, obj: &RawObject) {
        let props = Props::new(obj);
        let target = props
            .get("transformer")
            .map_or_else(String::new, |v| v.text.clone());
        let target_exists = self
            .net
            .transformers()
            .iter()
            .any(|transformer| transformer.name.eq_ignore_ascii_case(&target));
        if target_exists {
            self.warn(&C::READ_DSS_CONTROL_NOT_EXECUTED, format!(
                "regcontrol {} is retained without running it; transformer `{target}` keeps its written taps", obj.name
            ));
        } else {
            self.warn(
                &C::READ_DSS_REFERENCE_DROPPED,
                format!(
                    "regcontrol {} names undeclared transformer `{target}`",
                    obj.name
                ),
            );
        }
        if !target.is_empty() {
            self.regulated.insert(target.to_ascii_lowercase());
        }
        self.net
            .untyped_objects_mut()
            .push(UntypedObject::from(obj));
    }

    /// Marks regcontrol targeted transformers with the BMOPF regulator
    /// subtype the writer emits (`bmopf_subtype` in extras), tracking the
    /// BMOPFTools schema extension. Only the unambiguous shapes classify: a
    /// series single phase unit with equal winding voltages and ratings, and
    /// a pair of identical line to line legs spelling one of the three open
    /// delta connections. Anything else keeps today's typing.
    fn classify_regulators(&mut self) {
        let regulated = std::mem::take(&mut self.regulated);
        if regulated.is_empty() {
            return;
        }
        let mut legs: Vec<usize> = Vec::new();
        for (idx, t) in self.net.transformers_mut().iter_mut().enumerate() {
            if !regulated.contains(&t.name.to_ascii_lowercase()) || !is_series_regulator(t) {
                continue;
            }
            t.extras.insert(
                "bmopf_subtype".into(),
                "single_phase_autotransformer".into(),
            );
            if winding_phase_pair(&t.windings[0]).is_some() {
                legs.push(idx);
            }
        }
        let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for &idx in &legs {
            let t = &self.net.transformers()[idx];
            let key = (
                t.windings[0].bus.to_ascii_lowercase(),
                t.windings[1].bus.to_ascii_lowercase(),
            );
            groups.entry(key).or_default().push(idx);
        }
        for idxs in groups.into_values() {
            let [a, b] = idxs[..] else { continue };
            let (ta, tb) = (&self.net.transformers()[a], &self.net.transformers()[b]);
            let pair = |t: &DistTransformer| winding_phase_pair(&t.windings[0]);
            let (Some(pa), Some(pb)) = (pair(ta), pair(tb)) else {
                continue;
            };
            if open_delta_connection(pa, pb).is_none() || !open_delta_pairable(ta, tb) {
                continue;
            }
            for idx in [a, b] {
                self.net.transformers_mut()[idx]
                    .extras
                    .insert("bmopf_subtype".into(), "open_delta_regulator".into());
            }
        }
    }
}

/// A regcontrol target that reads as a series regulator: one phase, two
/// windings of the same connection, voltage, and rating, on distinct buses,
/// spanning the same phase conductors on both sides.
fn is_series_regulator(t: &DistTransformer) -> bool {
    let [a, b] = t.windings.as_slice() else {
        return false;
    };
    let positive = |v: f64| v.is_finite() && v > 0.0;
    let phase_terms = |w: &DistWinding| -> Vec<String> {
        w.terminal_map
            .iter()
            .filter(|t| *t != "0")
            .cloned()
            .collect()
    };
    let phases = phase_terms(a);
    t.phases == 1
        && a.conn == b.conn
        && a.v_ref.to_bits() == b.v_ref.to_bits()
        && positive(a.v_ref)
        && a.s_rating.to_bits() == b.s_rating.to_bits()
        && positive(a.s_rating)
        && !a.bus.eq_ignore_ascii_case(&b.bus)
        && phases == phase_terms(b)
        && matches!(phases.len(), 1 | 2)
        && (phases.len() < 2 || phases[0] != phases[1])
}

/// Every entry times `k`.
fn scale_mat(m: &ConductorMatrix, k: f64) -> ConductorMatrix {
    m.iter()
        .map(|row| row.iter().map(|v| v * k).collect())
        .collect()
}

fn filled_phase_nodes(spec: &BusSpec, phases: usize) -> Vec<i32> {
    let mut nodes: Vec<i32> = (1..=i32::try_from(phases).unwrap_or(i32::MAX)).collect();
    for (idx, &node) in spec.nodes.iter().enumerate().take(phases) {
        nodes[idx] = node.max(0);
    }
    nodes
}

fn same_bus_ground_return(bus: &BusSpec, return_bus: &BusSpec, phases: usize) -> bool {
    bus.name.eq_ignore_ascii_case(&return_bus.name)
        && !return_bus.nodes.is_empty()
        && filled_phase_nodes(return_bus, phases)
            .iter()
            .all(|&n| n <= 0)
}

fn explicit_single_terminal_ground_return(bus: &BusSpec, return_bus: &BusSpec) -> bool {
    bus.name.eq_ignore_ascii_case(&return_bus.name)
        && bus.nodes.len() == 1
        && return_bus.nodes.len() == 1
        && return_bus.nodes[0] <= 0
}

fn dss_name_list(text: &str) -> Vec<String> {
    text.trim_matches(|c: char| matches!(c, '[' | ']' | '(' | ')'))
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn json_value_f64(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

/// The line to line branches of a delta bank over `n` terminals: a closed
/// ring for a 3+ phase bank, an open chain otherwise. Shared with the writer
/// so the reader and writer cannot disagree on the branch topology.
pub(super) fn delta_edges(n: usize, phases: usize) -> Vec<(usize, usize)> {
    if n < 2 {
        Vec::new()
    } else if phases >= 3 && n >= 3 {
        (0..n).map(|i| (i, (i + 1) % n)).collect()
    } else {
        let branches = phases.max(1).min(n - 1);
        (0..branches).map(|i| (i, i + 1)).collect()
    }
}

/// The coil voltage, volts, of an OpenDSS capacitor or reactor bank rated
/// `kv`: [`bank_coil_rating`] of `kv · 1e3`. The shunt and common return
/// bank readers and the matching writers read it.
pub(super) fn bank_coil_voltage(kv: f64, phases: usize, conn_delta: bool) -> f64 {
    bank_coil_rating(kv * 1e3, phases, conn_delta)
}

/// The coil voltage of an OpenDSS capacitor or reactor bank rated
/// `voltage`, in the unit of `voltage`: a WYE bank's rating is line to line
/// for 2 or 3 phases and its coil voltage is `voltage / √3`; otherwise (one
/// phase, more than three, or any DELTA bank, whose rating is across each
/// branch) the coil voltage is the rating. The one OpenDSS bank voltage
/// rule: [`bank_coil_voltage`] states it in volts, and the rated `Reactor`
/// reader in kilovolts, as `Reactor.pas` forms `PhasekV`.
pub(super) fn bank_coil_rating(voltage: f64, phases: usize, conn_delta: bool) -> f64 {
    if !conn_delta && matches!(phases, 2 | 3) {
        crate::electrical::calc_wye_phase_voltage(voltage)
    } else {
        voltage
    }
}

/// The susceptance matrix of an OpenDSS shunt bank of `kvar` at coil voltage
/// `v_ref` over `map`: each coil (a DELTA branch of [`delta_edges`], or a
/// WYE phase to ground) carries an equal share of the rated power,
/// `calc_rated_admittance(b_sign · kvar · 1e3 / coils, v_ref)`, stamped by
/// [`crate::connection::calc_coil_susceptance_matrix`].
pub(super) fn kvar_shunt_matrix(
    map: &[String],
    phases: usize,
    conn_delta: bool,
    kvar: f64,
    v_ref: f64,
    b_sign: f64,
) -> Option<ConductorMatrix> {
    let dim = map.len();
    let coils: Vec<crate::connection::ConnectionChannel> = if conn_delta {
        let edges = delta_edges(dim, phases);
        if edges.is_empty() || map.iter().any(|t| t == "0") {
            return None;
        }
        edges
            .into_iter()
            .map(|(from, to)| crate::connection::ConnectionChannel { from, to: Some(to) })
            .collect()
    } else {
        (0..phases.min(dim))
            .map(|from| crate::connection::ConnectionChannel { from, to: None })
            .collect()
    };
    let b =
        crate::electrical::calc_rated_admittance(b_sign * kvar * 1e3 / coils.len() as f64, v_ref);
    Some(crate::connection::calc_coil_susceptance_matrix(
        dim,
        &coils,
        &vec![b; coils.len()],
    ))
}

fn bus_spec(v: Option<&Value>, fallback: &str) -> BusSpec {
    v.map_or_else(
        || Value::new(fallback).to_bus_spec(),
        super::lex::Value::to_bus_spec,
    )
}

fn extras_from_leftovers(props: &Props) -> Extras {
    let mut extras = Extras::new();
    for (k, v) in props.leftovers() {
        extras.insert(k.to_string(), v.text.clone().into());
    }
    extras
}

/// `buses=(...)` / `conns=(...)` applied across windings.
fn apply_winding_strings(windings: &mut [WindingRaw], name: &str, items: &[String]) {
    let conn_is_delta =
        |t: &str| t.to_ascii_lowercase().starts_with('d') || t.eq_ignore_ascii_case("ll");
    // Zip over windings so a list longer than the (clamped) winding count is
    // bounded rather than indexing past the vector.
    for (w, item) in windings.iter_mut().zip(items) {
        if name == "buses" {
            w.bus = Some(Value::new(item.clone()).to_bus_spec());
        } else {
            w.conn_delta = conn_is_delta(item);
        }
    }
}

/// A numeric transformer array (`kvs=(...)`, RPN entries included) applied
/// across windings.
fn apply_winding_numbers(windings: &mut [WindingRaw], name: &str, items: &[f64]) {
    for (w, &item) in windings.iter_mut().zip(items) {
        match name {
            "kvs" => {
                w.kv = item;
                w.kv_specified = true;
            }
            "kvas" => {
                w.kva = item;
                w.kva_specified = true;
            }
            "taps" => w.tap = item,
            _ => w.r_pct = item,
        }
    }
}

fn x_pair_key(name: &str) -> Option<(usize, usize)> {
    let rest = name.strip_prefix('x')?;
    if rest.len() != 2 || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut chars = rest.chars();
    let i = chars.next()?.to_digit(10)? as usize;
    let j = chars.next()?.to_digit(10)? as usize;
    if i == 0 || j == 0 || i == j {
        return None;
    }
    Some((i.min(j) - 1, i.max(j) - 1))
}

#[derive(Clone)]
struct WindingRaw {
    bus: Option<BusSpec>,
    conn_delta: bool,
    kv: f64,
    kva: f64,
    tap: f64,
    r_pct: f64,
    r_neutral: Option<f64>,
    x_neutral: Option<f64>,
    kv_specified: bool,
    kva_specified: bool,
}

impl Default for WindingRaw {
    fn default() -> Self {
        WindingRaw {
            bus: None,
            conn_delta: false,
            kv: dd::transformer::KV,
            kva: dd::transformer::KVA,
            tap: dd::transformer::TAP,
            r_pct: dd::transformer::PCT_R,
            r_neutral: None,
            x_neutral: None,
            kv_specified: false,
            kva_specified: false,
        }
    }
}

/// Grows the winding list to at least `n`, tracking the winding count.
fn grow(
    windings: &mut Vec<WindingRaw>,
    requested: usize,
    count: &mut usize,
    name: &str,
    diags: &mut crate::collect::Diagnostics,
) {
    // The winding count also arrives as the length of a token list (`buses=`,
    // `conns=`, `kvs=`, ...), which never passes through the scalar `usize_prop`
    // cap. Clamp here, the single point every winding-growth path funnels
    // through, so a long list cannot drive the O(n^2) `pair_keys` fanout.
    let n = if requested > MAX_COUNT {
        diags.push(
            &C::READ_DSS_VALUE_CLAMPED,
            format!(
                "transformer {name}: winding count {requested} exceeds the supported maximum \
                 of {MAX_COUNT}; clamped"
            ),
        );
        MAX_COUNT
    } else {
        requested
    };
    if n > windings.len() {
        windings.resize(n, WindingRaw::default());
        *count = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Parsed, parse_dss_str};

    fn has_warning(net: &Parsed, needle: &str) -> bool {
        net.warnings.iter().any(|w| w.contains(needle))
    }

    #[test]
    fn terminal_commands_materialize_fixed_electrical_states() {
        for command in ["Open", "Close"] {
            let source = powerio_core::Source::from_memory(
                "state.dss",
                format!("New Circuit.c\nNew Line.l bus1=sourcebus bus2=load\n{command} Line.l 1 2")
                    .into_bytes(),
            )
            .unwrap();
            let mut diagnostics = crate::collect::Diagnostics::new();
            let net = parse_dss_collecting(
                &source,
                &mut diagnostics,
                &mut None,
                crate::dss::DssReadLimits::default(),
            )
            .unwrap();
            assert_eq!(net.shunts().len(), usize::from(command == "Open"));
            assert_eq!(
                net.lines().iter().any(|l| l.name == "l"),
                command == "Close"
            );
        }
    }

    #[test]
    fn vsource_magnitude_is_the_polygon_chord() {
        // VSource.cpp ~999-1002: one phase takes basekv outright, n > 1
        // divides by 2 sin(pi/n); sqrt(3) is the n = 3 special case.
        let net = parse_dss_str(
            "New Circuit.c basekv=12.47 pu=1.05 phases=2 bus1=src.1.2\n\
             New Vsource.aux basekv=12.47 phases=4 bus1=b2\n\
             New Vsource.solo basekv=2.4 phases=1 bus1=b3.1",
        );
        let two = &net.sources()[0];
        assert!((two.v_magnitude[0] - 12.47e3 * 1.05 / 2.0).abs() < 1e-9);
        // The second phase is opposite the first; either sign of pi denotes
        // the same phasor at the argument branch cut.
        assert!((two.v_angle[1].cos() + 1.0).abs() < 1e-12);
        assert!(
            (two.v_angle[1].sin() - (180.0 / crate::dss::source::NATIVE_DEGREES_PER_RADIAN).sin())
                .abs()
                < 1e-12
        );
        let four = &net.sources()[1];
        let chord = 2.0 * (std::f64::consts::PI / 4.0).sin();
        assert!((four.v_magnitude[0] - 12.47e3 / chord).abs() < 1e-9);
        let solo = &net.sources()[2];
        assert!((solo.v_magnitude[0] - 2.4e3).abs() < 1e-9);
    }

    #[test]
    fn vsource_defaults_are_recorded() {
        let net = parse_dss_str("New Circuit.c1");
        let fields = net.defaulted().get("vsource.source").expect("entry");
        for key in ["phases", "pu", "angle", "basekv", "bus1"] {
            assert!(fields.contains(&key), "missing {key}");
        }
    }

    /// One single phase linecode + line; (r per meter, length meters).
    fn r_and_length(lc_tail: &str, line_tail: &str) -> (f64, f64) {
        let net = parse_dss_str(&format!(
            "New Circuit.c\n\
             New Linecode.lc nphases=1 rmatrix=(0.5){lc_tail}\n\
             New Line.l1 bus1=a.1 bus2=b.1 phases=1 linecode=lc{line_tail}"
        ));
        let line = net.lines().iter().find(|l| l.name == "l1").unwrap();
        let code = net.linecode(&line.linecode).unwrap();
        (code.r_series[0][0], line.length)
    }

    #[test]
    fn unitless_line_length_is_in_linecode_units() {
        // ConvertLineUnits is 1.0 when the line has no units, so the
        // engine reads `length=2` against a km linecode as 2 km:
        // 0.5 ohm/km * 2 km = 1 ohm total.
        let (r, len) = r_and_length(" units=km", " length=2");
        assert!((len - 2000.0).abs() < 1e-9);
        assert!((r * len - 1.0).abs() < 1e-12);
    }

    #[test]
    fn unitless_linecode_is_per_line_unit() {
        // A unitless linecode is per line length unit. Physical length is
        // retained in metres while the total remains 1 ohm.
        let (r, len) = r_and_length("", " length=2 units=km");
        assert!((len - 2000.0).abs() < 1e-12);
        assert!((r * len - 1.0).abs() < 1e-12);
    }

    #[test]
    fn written_units_on_both_sides_convert() {
        // 0.5 ohm/km over 500 m = 0.25 ohm.
        let (r, len) = r_and_length(" units=km", " length=500 units=m");
        assert!((len - 500.0).abs() < 1e-9);
        assert!((r * len - 0.25).abs() < 1e-12);
    }

    #[test]
    fn one_phase_inline_sequence_values_stay_positive_sequence() {
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Line.l1 bus1=a.1 bus2=b.1 phases=1 length=0.5 units=km r1=0.5 x1=0.2 c1=3",
        );
        let line = net.lines().iter().find(|l| l.name == "l1").unwrap();
        let code = net.linecode(&line.linecode).unwrap();
        // The later sequence setters reset native units. The typed line is
        // a one-metre electrical equivalent, with no inferred distance.
        assert!((line.length - 1.0).abs() < 1e-9);
        assert!((code.r_series[0][0] * line.length - 0.25).abs() < 1e-12);
        assert!((code.x_series[0][0] * line.length - 0.1).abs() < 1e-12);
    }

    #[test]
    fn no_units_anywhere_takes_the_raw_product() {
        let (r, len) = r_and_length("", " length=2");
        assert!((len - 1.0).abs() < 1e-12);
        assert!((r * len - 1.0).abs() < 1e-12);
    }

    #[test]
    fn two_phase_wye_capacitor_kv_is_line_to_line() {
        // Capacitor.cpp ~621-630: PhasekV = kv/sqrt(3) for 2 AND 3 phase
        // wye banks, kv outright otherwise.
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Capacitor.c2 bus1=b.1.2 phases=2 kv=12.47 kvar=600\n\
             New Capacitor.c1 bus1=b.3 phases=1 kv=7.2 kvar=300",
        );
        let c2 = net.shunts().iter().find(|s| s.name == "c2").unwrap();
        let v2 = 12.47e3 / 3f64.sqrt();
        assert!((c2.b[0][0] * v2 * v2 / 300e3 - 1.0).abs() < 1e-12);
        let c1 = net.shunts().iter().find(|s| s.name == "c1").unwrap();
        let v1 = 7.2e3;
        assert!((c1.b[0][0] * v1 * v1 / 300e3 - 1.0).abs() < 1e-12);
    }

    #[test]
    fn capacitor_and_reactor_kvar_shunts_share_magnitude_with_opposite_sign() {
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Capacitor.cap bus1=b.1 phases=1 kv=7.2 kvar=300\n\
             New Reactor.rea bus1=b.2 phases=1 kv=7.2 kvar=300",
        );
        let cap = net.shunts().iter().find(|s| s.name == "cap").unwrap();
        let rea = net.shunts().iter().find(|s| s.name == "rea").unwrap();
        assert!(cap.b[0][0] > 0.0);
        assert!(rea.b[0][0] < 0.0);
        assert!((cap.b[0][0] + rea.b[0][0]).abs() < 1e-18);
    }

    #[test]
    fn kvar_shunts_with_nonpositive_phases_stay_untyped() {
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Capacitor.cap bus1=b.1 phases=0 kv=7.2 kvar=300\n\
             New Reactor.rea bus1=b.2 phases=0 kv=7.2 kvar=300",
        );
        assert_eq!(net.shunts().as_slice(), []);
        assert!(
            net.untyped_objects()
                .iter()
                .any(|u| u.class.eq_ignore_ascii_case("capacitor") && u.name == "cap")
        );
        assert!(
            net.untyped_objects()
                .iter()
                .any(|u| u.class.eq_ignore_ascii_case("reactor") && u.name == "rea")
        );
        assert!(
            net.warnings
                .iter()
                .any(|w| w.contains("capacitor cap: nonpositive `phases`"))
        );
        assert!(
            net.warnings
                .iter()
                .any(|w| w.contains("reactor rea: nonpositive `phases`"))
        );
    }

    #[test]
    fn ll_connection_means_delta() {
        // InterpretConnection maps `ll` to delta for every class.
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Generator.g bus1=b.1.2.3 phases=3 conn=ll kw=90 kvar=30 kv=4.16\n\
             New Capacitor.cap bus1=b.1.2.3 phases=3 conn=ll kvar=600 kv=4.16",
        );
        assert_eq!(net.generators()[0].configuration, Configuration::Delta);
        // `ll` capacitor banks use the delta shunt path.
        assert_eq!(net.shunts().len(), 1);
        let sh = &net.shunts()[0];
        assert!(sh.b[0][1] < 0.0, "{:?}", sh.b);
        assert_eq!(sh.terminal_map, vec!["1", "2", "3"]);
        assert!(
            net.untyped_objects()
                .iter()
                .all(|u| !(u.class.eq_ignore_ascii_case("capacitor") && u.name == "cap"))
        );
    }

    #[test]
    fn load_kw_after_kvar_reverts_to_pf() {
        // Load.cpp: kw flips LoadSpecType back to 0 (kW + PF), so the
        // earlier kvar is discarded and q comes from the default pf 0.88.
        let net =
            parse_dss_str("New Circuit.c\nNew Load.l bus1=b.1 phases=1 kv=2.4 kvar=20 kw=100");
        let l = &net.loads()[0];
        let q: f64 = l.q_nom.iter().sum();
        assert!((q - 100e3 * 0.88f64.acos().tan()).abs() < 1e-6);
        assert_eq!(
            l.extras.get("pf").and_then(serde_json::Value::as_f64),
            Some(0.88)
        );
        assert!(
            net.defaulted()
                .get("load.l")
                .is_some_and(|f| f.contains(&"pf"))
        );
    }

    #[test]
    fn load_like_replays_the_sources_recalced_pf() {
        // Load.a ends its New under spec 1: recalc derives
        // PFNominal = 10/sqrt(10² + 20²) = 0.4472 (kw still the constructor
        // 10). MakeLike copies those recalculated values, so b's kw=100 flips to
        // spec 0 and the end-of-edit recalc lands kvar =
        // 100·tan(acos(0.4472)) = 200, not the 53.97 a flat walk against
        // pf 0.88 would give. Confirmed against opendssdirect.
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Load.a bus1=b.1 phases=1 kv=2.4 kvar=20\n\
             New Load.b like=a kw=100",
        );
        let b = net.loads().iter().find(|l| l.name == "b").unwrap();
        let q: f64 = b.q_nom.iter().sum();
        assert!((q - 200e3).abs() < 1e-6);
        // Final spec is 0: the writer emits pf=, the recalced 0.4472.
        let pf = b.extras.get("pf").and_then(serde_json::Value::as_f64);
        assert!((pf.unwrap() - 0.447_213_595_499_957_9).abs() < 1e-12);
        // The source itself keeps its written kvar.
        let a = net.loads().iter().find(|l| l.name == "a").unwrap();
        let qa: f64 = a.q_nom.iter().sum();
        assert!((qa - 20e3).abs() < 1e-9);
    }

    #[test]
    fn load_tilde_continuation_recalcs_at_each_edit() {
        // Same numbers via `~`: the New line's recalc fixes pf at 0.4472,
        // the continuation's kw=100 reverts to spec 0 and its own recalc
        // gives kvar = 200. A flat last-write walk would say 53.97.
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Load.l bus1=b.1 phases=1 kv=2.4 kvar=20\n\
             ~ kw=100",
        );
        let q: f64 = net.loads()[0].q_nom.iter().sum();
        assert!((q - 200e3).abs() < 1e-6);
    }

    #[test]
    fn load_pf_between_kvar_and_kw_applies() {
        // pf (case 5) updates PFNominal without touching the spec; the
        // later kw sets spec 0, so the single recalc uses pf 0.95:
        // q = 100·tan(acos(0.95)) = 32.868. Confirmed against
        // opendssdirect.
        let net = parse_dss_str(
            "New Circuit.c\nNew Load.l bus1=b.1 phases=1 kv=2.4 kvar=20 pf=0.95 kw=100",
        );
        let l = &net.loads()[0];
        let q: f64 = l.q_nom.iter().sum();
        assert!((q - 100e3 * 0.95f64.acos().tan()).abs() < 1e-6);
        assert_eq!(
            l.extras.get("pf").and_then(serde_json::Value::as_f64),
            Some(0.95)
        );
        assert!(
            !net.defaulted()
                .get("load.l")
                .is_some_and(|f| f.contains(&"pf"))
        );
    }

    #[test]
    fn load_kvar_after_kw_stays() {
        let net =
            parse_dss_str("New Circuit.c\nNew Load.l bus1=b.1 phases=1 kv=2.4 kw=100 kvar=20");
        let l = &net.loads()[0];
        let q: f64 = l.q_nom.iter().sum();
        assert!((q - 20e3).abs() < 1e-9);
        // The writer must emit kvar=, not pf=.
        assert!(!l.extras.contains_key("pf"));
    }

    #[test]
    fn load_kva_and_pf_decode_and_round_trip_without_stale_kva_extra() {
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Load.pos bus1=b.1 phases=1 kv=7.2 kva=20 pf=0.9\n\
             New Load.neg bus1=b.2 phases=1 kv=7.2 kva=20 pf=-0.9\n\
             New Load.def bus1=b.3 phases=1 kv=7.2 kva=20",
        );
        let pos = &net.loads()[0];
        let neg = &net.loads()[1];
        let def = &net.loads()[2];
        assert!((pos.p_nom[0] - 18_000.0).abs() < 1e-9);
        assert!((pos.q_nom[0] - 8_717.797_887_081_348).abs() < 1e-6);
        assert!(!pos.extras.contains_key("kva"));
        assert!((neg.p_nom[0] - 18_000.0).abs() < 1e-9);
        assert!((neg.q_nom[0] + 8_717.797_887_081_348).abs() < 1e-6);
        assert!((def.p_nom[0] - 17_600.0).abs() < 1e-9);

        // Fresh DSS emission carries kw= and pf=, and respects typed p_nom edits
        // without a leftover kva= extra overriding them on readback.
        let mut edited = net.clone();
        edited.loads_mut()[0].p_nom[0] = 27_000.0;
        let emitted = crate::dss::write::emit_dss_text(&edited).text;
        assert!(!emitted.to_ascii_lowercase().contains("kva="), "{emitted}");
        let reparsed = parse_dss_str(&emitted);
        assert!((reparsed.loads()[0].p_nom[0] - 27_000.0).abs() < 1e-9);
    }

    #[test]
    fn generator_kw_after_kvar_resyncs_q() {
        // Set_Presentkvar rederives PF from kW and kvar; the later kw
        // write resyncs kvar from that PF. Constructor kW is 1000, so
        // kvar=20 kw=100 scales q to 100 * 20/1000 = 2 kvar.
        let net =
            parse_dss_str("New Circuit.c\nNew Generator.g bus1=b.1 phases=1 kv=2.4 kvar=20 kw=100");
        let q: f64 = net.generators()[0].q_nom.iter().sum();
        assert!((q - 2e3).abs() < 1e-6);
    }

    #[test]
    fn generator_kvar_after_kw_stays() {
        let net =
            parse_dss_str("New Circuit.c\nNew Generator.g bus1=b.1 phases=1 kv=2.4 kw=100 kvar=20");
        let q: f64 = net.generators()[0].q_nom.iter().sum();
        assert!((q - 20e3).abs() < 1e-9);
    }

    #[test]
    fn generator_pf_after_kvar_wins() {
        // pf calls SyncUpPowerQuantities: kvar = kW tan(acos(pf)) with the
        // constructor kW 1000.
        let net = parse_dss_str(
            "New Circuit.c\nNew Generator.g bus1=b.1.2.3 phases=3 kv=4.16 kvar=20 pf=0.9",
        );
        let q: f64 = net.generators()[0].q_nom.iter().sum();
        assert!((q - 1000e3 * 0.9f64.acos().tan()).abs() < 1e-3);
    }

    #[test]
    fn malformed_matrix_refuses_a_partial_electrical_network() {
        let source = powerio_core::Source::from_memory(
            "bad.dss",
            b"New Circuit.c\nNew Line.l2 bus1=a.1.2 bus2=b.1.2 phases=2 rmatrix=(bogus) length=10"
                .as_slice(),
        )
        .unwrap();
        let error = crate::parse(source).unwrap_err();
        assert!(
            error
                .diagnostics()
                .iter()
                .any(|d| d.code() == C::READ_DSS_LINE_UNRESOLVED.code)
        );
    }

    #[test]
    fn switch_action_does_not_change_fixed_line_state() {
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Line.sw1 bus1=a.1 bus2=b.1 phases=1 switch=y\n\
             New SwtControl.s1 SwitchedObj=LINE.sw1 Action=open",
        );
        assert_eq!(net.switches().as_slice(), []);
        assert!(net.lines().iter().any(|line| line.name == "sw1"));
        assert!(has_warning(&net, "active control execution is excluded"));
        assert!(!has_warning(&net, "has no typed line"));
    }

    #[test]
    fn phases_token_rides_in_extras() {
        // A 2 phase delta load has 3 conductors, indistinguishable from a
        // 3 phase delta by terminal map alone.
        let net = parse_dss_str(
            "New Circuit.c\n\
             New Load.l bus1=b.1.2 phases=2 conn=delta kw=50 kvar=10 kv=4.8\n\
             New Generator.g bus1=b.1.2.3 kw=10 kvar=2 kv=4.16\n\
             New Capacitor.cap bus1=b.1.2.3 phases=3 kvar=600 kv=4.16",
        );
        let l = &net.loads()[0];
        assert_eq!(l.terminal_map.len(), 3);
        assert_eq!(
            l.extras.get("phases").and_then(serde_json::Value::as_str),
            Some("2")
        );
        // An unwritten phases= materializes the class default.
        assert_eq!(
            net.generators()[0]
                .extras
                .get("phases")
                .and_then(serde_json::Value::as_u64),
            Some(3)
        );
        assert_eq!(
            net.shunts()[0]
                .extras
                .get("phases")
                .and_then(serde_json::Value::as_str),
            Some("3")
        );
    }

    #[test]
    fn rpn_kv_token_stashes_the_evaluated_value() {
        // The writer needs a number; RPN text would not read back.
        let net = parse_dss_str("New Circuit.c\nNew Load.l bus1=b.1 phases=1 kw=10 kv={4.8 2 /}");
        assert_eq!(
            net.loads()[0]
                .extras
                .get("kv")
                .and_then(serde_json::Value::as_f64),
            Some(2.4)
        );
    }

    #[test]
    fn string_input_reads_no_filesystem_includes() {
        // Untrusted string input must not read local files: an in-memory
        // source has no filesystem, so an absolute include is refused as an
        // escape and a relative one finds no named buffer. Both are loud.
        let input = "New Circuit.c basekv=12.47\nRedirect /etc/passwd\nBuscoords /etc/hosts\n\
             Redirect extra.dss\n";
        let error =
            crate::parse(powerio_core::Source::from_memory("case.dss", input.as_bytes()).unwrap())
                .unwrap_err();
        let findings = error.diagnostics();
        assert_eq!(
            findings
                .iter()
                .filter(|d| d.code() == C::READ_DSS_INCLUDE_REFUSED.code)
                .count(),
            2,
            "absolute includes are refused as escapes: {findings:?}"
        );
        assert_eq!(
            findings
                .iter()
                .filter(|d| d.code() == C::READ_DSS_INCLUDE_LOAD_FAILED.code)
                .count(),
            1,
            "a relative include finds no named buffer: {findings:?}"
        );
    }

    #[test]
    fn oversized_count_properties_are_clamped() {
        // `phases` sizes an n×n matrix and `windings` a per-winding vector; a
        // huge value must clamp with a warning, never allocate gigabytes. This
        // test completing quickly is the assertion that no huge alloc happened.
        let net = parse_dss_str(
            "New Circuit.c basekv=12.47\nNew Transformer.t phases=1000000 windings=999999\n",
        );
        assert!(
            net.warnings
                .iter()
                .any(|w| w.contains("exceeds the supported maximum")),
            "warnings: {:?}",
            net.warnings
        );
    }

    #[test]
    fn oversized_winding_list_is_clamped() {
        // The winding count also arrives as a token list length (`buses=`),
        // which bypasses the scalar `phases`/`windings` cap and would drive the
        // O(n^2) pair_keys fanout. That path must clamp too.
        let buses = (0..5000)
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let net = parse_dss_str(&format!(
            "New Circuit.c basekv=12.47\nNew Transformer.t buses=({buses})\n"
        ));
        assert!(
            net.warnings
                .iter()
                .any(|w| w.contains("winding count") && w.contains("clamped")),
            "warnings: {:?}",
            net.warnings
        );
    }
}

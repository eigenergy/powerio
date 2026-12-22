//! Read and write Surge native `surge-json` network documents.
//!
//! Surge JSON is a versioned wrapper around a richer network body. The reader
//! maps the electrical core into `BalancedNetwork`, retains the original source for byte
//! exact same format writes, and reports source sections that stay only in the
//! retained document.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::{TargetFormat, TextEmission, element_map, finish, jnum, warn_extra_branch_rating_sets};
use crate::diagnostics::codes::EMIT_SURGE as F;
use crate::diagnostics::{Diagnostics, codes};
use crate::network::{
    BalancedNetwork, BalancedNetworkTables, Branch, BranchCharging, BranchCurrentRatings,
    BranchSolution, Bus, BusId, BusType, Extras, GEN_EXTRA_KEYS, GenCaps, GenCost, Generator,
    GeneratorEnergySource, Hvdc, Load, LoadVoltageModel, Shunt, SourceFormat, Storage,
};
use crate::normalize;
use crate::{Error, Result};
use powerio_core::__implementation::ElementMapBuilder;
use powerio_core::RowRef;

const FMT: &str = "Surge JSON";
const FORMAT_VALUE: &str = "surge-json";
const SCHEMA_VERSION: &str = "0.1.0";
const EPS: f64 = 1e-12;

fn three_winding_transformer_identity(
    name: Option<&str>,
    uid: Option<&str>,
    ordinal: usize,
) -> String {
    name.filter(|value| !value.is_empty())
        .or_else(|| uid.filter(|value| !value.is_empty()))
        .map_or_else(|| format!("transformer {ordinal}"), str::to_owned)
}

#[must_use]
pub fn write_surge_json(net: &BalancedNetwork) -> TextEmission {
    let mut warnings = Diagnostics::new();
    let mut network = Map::new();
    // Buses are keyed on their number, generators on their written id;
    // branches carry no id of their own.
    let mut map = element_map::builder(net, TargetFormat::SurgeJson);

    network.insert("name".into(), Value::String(net.name().clone()));
    network.insert("base_mva".into(), jnum(net.base_mva()));
    network.insert("freq_hz".into(), jnum(net.base_frequency()));

    let bus_shunts = bus_shunt_totals(net);
    network.insert(
        "buses".into(),
        Value::Array(
            net.buses()
                .iter()
                .enumerate()
                .map(|(index, bus)| {
                    map.bus(
                        index,
                        RowRef::new("buses", index).with_key(bus.id.to_string()),
                    );
                    bus_obj(bus, bus_shunts.get(&bus.id).copied())
                })
                .collect(),
        ),
    );
    network.insert(
        "loads".into(),
        Value::Array(net.loads().iter().enumerate().map(load_obj).collect()),
    );
    network.insert("fixed_shunts".into(), Value::Array(fixed_shunt_objs(net)));
    network.insert("branches".into(), Value::Array(branch_objs(net, &mut map)));

    // Surge's network profile has no three-winding transformer record. Report
    // the specific equipment that cannot cross this format boundary rather
    // than silently losing it (or emitting only an aggregate count).
    if !net.transformers_3w().is_empty() {
        let dropped = net
            .transformers_3w()
            .iter()
            .enumerate()
            .map(|(index, transformer)| {
                let identity = three_winding_transformer_identity(
                    transformer.name.as_deref(),
                    transformer.uid.as_deref(),
                    index + 1,
                );
                format!(
                    "{identity} (buses {}, {}, {})",
                    transformer.windings[0].bus,
                    transformer.windings[1].bus,
                    transformer.windings[2].bus
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        warnings.push(
            &F.record_dropped,
            format!(
                "{} 3-winding transformer(s) dropped: Surge JSON has no 3-winding transformer record; {dropped}",
                net.transformers_3w().len()
            ),
        );
    }

    network.insert(
        "generators".into(),
        Value::Array(generator_objs(net, &mut map, &mut warnings)),
    );

    if !net.hvdc().is_empty() {
        let links = net
            .hvdc()
            .iter()
            .enumerate()
            .map(|(i, dc)| hvdc_link_obj(dc, i, &mut warnings))
            .collect();
        let mut hvdc = Map::new();
        hvdc.insert("links".into(), Value::Array(links));
        network.insert("hvdc".into(), Value::Object(hvdc));
    }

    network.insert("metadata".into(), Value::Object(Map::new()));
    network.insert("market_data".into(), Value::Object(Map::new()));
    network.insert("controls".into(), Value::Object(Map::new()));
    network.insert("cim".into(), Value::Object(Map::new()));

    let mut meta = Map::new();
    meta.insert("producer".into(), Value::String("surge".into()));
    meta.insert("profile".into(), Value::String("network".into()));

    let mut root = Map::new();
    root.insert("format".into(), Value::String(FORMAT_VALUE.into()));
    root.insert(
        "schema_version".into(),
        Value::String(SCHEMA_VERSION.into()),
    );
    root.insert("meta".into(), Value::Object(meta));
    root.insert("network".into(), Value::Object(network));

    warn_extra_branch_rating_sets(&F, FMT, net, &mut warnings);
    super::warn_dropped_areas(&F, FMT, true, net, &mut warnings);
    finish(&F, root, warnings).with_element_map(map)
}

/// The generator records: every generator, keyed on its written id, then
/// every storage unit, which has no generator element behind it.
fn generator_objs(
    net: &BalancedNetwork,
    map: &mut ElementMapBuilder,
    warnings: &mut Diagnostics,
) -> Vec<Value> {
    let mut gen_counts: BTreeMap<BusId, usize> = BTreeMap::new();
    let mut generators = Vec::new();
    for (index, generator) in net.generators().iter().enumerate() {
        let written = gen_obj(generator, &mut gen_counts, warnings);
        let mut row = RowRef::new("generators", index);
        if let Some(id) = written.get("id").and_then(Value::as_str) {
            row = row.with_key(id);
        }
        map.generator(index, row);
        generators.push(written);
    }
    for storage in net.storage() {
        generators.push(storage_gen_obj(storage, &mut gen_counts));
    }
    generators
}

fn bus_type(kind: BusType) -> &'static str {
    match kind {
        BusType::Pq => "PQ",
        BusType::Pv => "PV",
        BusType::Ref => "Slack",
        BusType::Isolated => "Isolated",
    }
}

/// The shunt admittance `(g MW, b MVAr)` each bus states: the sum of every in
/// service shunt on it.
///
/// Surge puts a bus's shunt admittance on the bus record, as its MATPOWER and
/// PSS/E readers do, and solves with that total; `fixed_shunts` only keeps the
/// identity of equipment whose admittance is already in the total. So every in
/// service shunt counts here, including one that also gets a `fixed_shunts`
/// record from [`fixed_shunt_objs`]. A switched shunt counts at its present
/// susceptance; Surge JSON output states no switching control, as before.
fn bus_shunt_totals(net: &BalancedNetwork) -> BTreeMap<BusId, (f64, f64)> {
    let mut totals: BTreeMap<BusId, (f64, f64)> = BTreeMap::new();
    for shunt in net.shunts().iter().filter(|shunt| shunt.in_service) {
        let total = totals.entry(shunt.bus).or_default();
        total.0 += shunt.g;
        total.1 += shunt.b;
    }
    totals
}

/// Whether a shunt is equipment with an identity of its own: a source uid
/// (such as a Surge `fixed_shunts` id), a PSS/E shunt id, switching control,
/// or an out of service status, which the in service total on the bus cannot
/// carry.
fn has_own_identity(net: &BalancedNetwork, shunt: &Shunt) -> bool {
    !shunt.in_service
        || shunt.control.is_some()
        || shunt.extras.contains_key("id")
        || shunt
            .uid
            .as_deref()
            .is_some_and(|uid| !uid.is_empty() && !net.uid_is_generated(Some(uid)))
}

/// The `fixed_shunts` records: one per shunt with an identity of its own (see
/// [`has_own_identity`]), and one per further anonymous shunt on a bus that
/// already has one, so that two shunts on one bus stay two. The first
/// anonymous in service shunt on a bus, such as a MATPOWER bus `GS`/`BS`, lives
/// on the bus alone; [`resolve_shunts`] reads it back from what the bus total
/// leaves over after the records.
///
/// A bus whose in service shunts sum to exactly zero states zero, so every
/// shunt on it gets a record. Otherwise shunts that cancel could leave every
/// bus in the document at zero with a nonzero record, which
/// [`resolve_shunts`] takes for the 0.12.4 layout: the shunt left on the bus
/// would be lost. With a record each, both readings give every shunt back.
fn fixed_shunt_objs(net: &BalancedNetwork) -> Vec<Value> {
    let totals = bus_shunt_totals(net);
    let mut on_bus: BTreeSet<BusId> = BTreeSet::new();
    net.shunts()
        .iter()
        .enumerate()
        .filter(|(_, shunt)| {
            // A zero shunt on the bus would leave nothing to read back.
            has_own_identity(net, shunt)
                || (shunt.g == 0.0 && shunt.b == 0.0)
                || totals
                    .get(&shunt.bus)
                    .is_some_and(|&(g, b)| g == 0.0 && b == 0.0)
                || !on_bus.insert(shunt.bus)
        })
        .map(|(i, shunt)| shunt_obj(net, i, shunt))
        .collect()
}

fn bus_obj(bus: &Bus, shunt: Option<(f64, f64)>) -> Value {
    let mut obj = Map::new();
    obj.insert("number".into(), Value::from(bus.id.0 as u64));
    obj.insert(
        "name".into(),
        Value::String(bus.name.clone().unwrap_or_default()),
    );
    obj.insert("bus_type".into(), Value::String(bus_type(bus.kind).into()));
    obj.insert("base_kv".into(), jnum(bus.base_kv));
    obj.insert("voltage_magnitude_pu".into(), jnum(bus.vm));
    obj.insert("voltage_angle_rad".into(), jnum(bus.va.to_radians()));
    obj.insert("voltage_min_pu".into(), jnum(bus.vmin));
    obj.insert("voltage_max_pu".into(), jnum(bus.vmax));
    let (g, b) = shunt.unwrap_or_default();
    obj.insert("shunt_conductance_mw".into(), jnum(g));
    obj.insert("shunt_susceptance_mvar".into(), jnum(b));
    obj.insert("area".into(), Value::from(bus.area as u64));
    obj.insert("zone".into(), Value::from(bus.zone as u64));
    obj.insert("island_id".into(), Value::from(0_u64));
    Value::Object(obj)
}

fn frac(value: f64, total: f64, default: f64) -> f64 {
    if total.abs() > EPS {
        value / total
    } else {
        default
    }
}

fn load_obj((i, load): (usize, &Load)) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(format!("load_{}", i + 1)));
    obj.insert("bus".into(), Value::from(load.bus.0 as u64));
    obj.insert("active_power_demand_mw".into(), jnum(load.p));
    obj.insert("reactive_power_demand_mvar".into(), jnum(load.q));
    obj.insert("in_service".into(), Value::Bool(load.in_service));
    obj.insert("conforming".into(), Value::Bool(true));
    obj.insert("connection".into(), Value::String("WyeGrounded".into()));

    let (pz, pi, pp, qz, qi, qp) = match &load.voltage_model {
        Some(LoadVoltageModel::Zip {
            p_constant_power,
            q_constant_power,
            p_constant_current,
            q_constant_current,
            p_constant_impedance,
            q_constant_impedance,
            ..
        }) => (
            frac(*p_constant_impedance, load.p, 0.0),
            frac(*p_constant_current, load.p, 0.0),
            frac(*p_constant_power, load.p, 1.0),
            frac(*q_constant_impedance, load.q, 0.0),
            frac(*q_constant_current, load.q, 0.0),
            frac(*q_constant_power, load.q, 1.0),
        ),
        _ => (0.0, 0.0, 1.0, 0.0, 0.0, 1.0),
    };
    obj.insert("zip_p_impedance_frac".into(), jnum(pz));
    obj.insert("zip_p_current_frac".into(), jnum(pi));
    obj.insert("zip_p_power_frac".into(), jnum(pp));
    obj.insert("zip_q_impedance_frac".into(), jnum(qz));
    obj.insert("zip_q_current_frac".into(), jnum(qi));
    obj.insert("zip_q_power_frac".into(), jnum(qp));
    Value::Object(obj)
}

fn shunt_obj(net: &BalancedNetwork, i: usize, shunt: &Shunt) -> Value {
    let id = shunt
        .uid
        .as_deref()
        .filter(|uid| !uid.is_empty() && !net.uid_is_generated(Some(uid)))
        .map_or_else(|| format!("shunt_{}", i + 1), str::to_owned);
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(id));
    obj.insert("bus".into(), Value::from(shunt.bus.0 as u64));
    obj.insert("g_mw".into(), jnum(shunt.g));
    obj.insert("b_mvar".into(), jnum(shunt.b));
    obj.insert("in_service".into(), Value::Bool(shunt.in_service));
    obj.insert(
        "shunt_type".into(),
        Value::String(
            if shunt.b < 0.0 {
                "Reactor"
            } else {
                "Capacitor"
            }
            .into(),
        ),
    );
    Value::Object(obj)
}

/// The branch records, each with a circuit of its own.
///
/// Surge keys a branch on its bus pair and circuit, so parallel branches need
/// distinct circuits. A captured source circuit wins, as in the PSS/E writer;
/// otherwise each pair hands out "1", "2", ... The pair is taken unordered so
/// a reversed parallel branch (20-10 beside 10-20) also gets a circuit of its
/// own.
fn branch_objs(net: &BalancedNetwork, map: &mut ElementMapBuilder) -> Vec<Value> {
    let mut circuit_ids: BTreeMap<(BusId, BusId), BTreeSet<String>> = BTreeMap::new();
    net.branches()
        .iter()
        .enumerate()
        .map(|(index, branch)| {
            // A branch row keeps the element's from and to buses.
            map.branch(index, RowRef::new("branches", index), false);
            let pair = if branch.from <= branch.to {
                (branch.from, branch.to)
            } else {
                (branch.to, branch.from)
            };
            let circuit = super::allocate_circuit_id(
                branch
                    .extras
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty()),
                pair,
                &mut circuit_ids,
            );
            branch_obj(branch, circuit)
        })
        .collect()
}

fn branch_obj(branch: &Branch, circuit: String) -> Value {
    let charging = branch.calc_terminal_charging();
    let mut obj = Map::new();
    obj.insert("from_bus".into(), Value::from(branch.from.0 as u64));
    obj.insert("to_bus".into(), Value::from(branch.to.0 as u64));
    obj.insert("circuit".into(), Value::String(circuit));
    obj.insert("r".into(), jnum(branch.r));
    obj.insert("x".into(), jnum(branch.x));
    // Surge's pi model puts `b/2` and `g_pi/2` at each end and adds
    // `{g,b}_shunt_{from,to}` on top, so the end fields state only the part of
    // each end's charging beyond the even split: zero for a symmetric branch.
    let (b, g_pi) = (charging.calc_total_b(), charging.calc_total_g());
    obj.insert("b".into(), jnum(b));
    obj.insert("g_shunt_from".into(), jnum(charging.g_fr - g_pi / 2.0));
    obj.insert("b_shunt_from".into(), jnum(charging.b_fr - b / 2.0));
    obj.insert("g_shunt_to".into(), jnum(charging.g_to - g_pi / 2.0));
    obj.insert("b_shunt_to".into(), jnum(charging.b_to - b / 2.0));
    obj.insert("tap".into(), jnum(branch.calc_effective_tap()));
    obj.insert("phase_shift_rad".into(), jnum(branch.shift.to_radians()));
    obj.insert(
        "rating_a_mva".into(),
        jnum(crate::thermal_limit::to_zero_unlimited(branch.rate_a)),
    );
    obj.insert(
        "rating_b_mva".into(),
        jnum(crate::thermal_limit::to_zero_unlimited(branch.rate_b)),
    );
    obj.insert(
        "rating_c_mva".into(),
        jnum(crate::thermal_limit::to_zero_unlimited(branch.rate_c)),
    );
    if let Some(ratings) = branch.current_ratings {
        obj.insert("current_rating_a".into(), jnum(ratings.c_rating_a));
        obj.insert("current_rating_b".into(), jnum(ratings.c_rating_b));
        obj.insert("current_rating_c".into(), jnum(ratings.c_rating_c));
    }
    obj.insert("in_service".into(), Value::Bool(branch.in_service));
    obj.insert(
        "branch_type".into(),
        Value::String(
            if branch.is_transformer() {
                "Transformer"
            } else {
                "Line"
            }
            .into(),
        ),
    );
    obj.insert(
        "angle_diff_min_rad".into(),
        jnum(branch.angmin.to_radians()),
    );
    obj.insert(
        "angle_diff_max_rad".into(),
        jnum(branch.angmax.to_radians()),
    );
    if let Some(solution) = branch.solution {
        obj.insert("pf_mw".into(), jnum(solution.pf));
        obj.insert("qf_mvar".into(), jnum(solution.qf));
        obj.insert("pt_mw".into(), jnum(solution.pt));
        obj.insert("qt_mvar".into(), jnum(solution.qt));
    }
    obj.insert("g_pi".into(), jnum(g_pi));
    obj.insert("g_mag".into(), jnum(0.0));
    obj.insert("b_mag".into(), jnum(0.0));
    Value::Object(obj)
}

fn next_id(prefix: &str, counts: &mut BTreeMap<BusId, usize>, bus: BusId) -> String {
    let count = counts.entry(bus).or_insert(0);
    *count += 1;
    format!("{prefix}_{}_{}", bus.0, *count)
}

fn gen_obj(
    generator: &Generator,
    counts: &mut BTreeMap<BusId, usize>,
    warnings: &mut Diagnostics,
) -> Value {
    let mut obj = Map::new();
    obj.insert(
        "id".into(),
        Value::String(next_id("gen", counts, generator.bus)),
    );
    obj.insert("bus".into(), Value::from(generator.bus.0 as u64));
    if let Some(regulated_bus) = generator.regulated_bus {
        obj.insert("reg_bus".into(), Value::from(regulated_bus.0 as u64));
    }
    obj.insert("p".into(), jnum(generator.pg));
    obj.insert("q".into(), jnum(generator.qg));
    obj.insert("pmax".into(), jnum(generator.pmax));
    obj.insert("pmin".into(), jnum(generator.pmin));
    obj.insert("qmax".into(), jnum(generator.qmax));
    obj.insert("qmin".into(), jnum(generator.qmin));
    obj.insert("voltage_setpoint_pu".into(), jnum(generator.vg));
    obj.insert("machine_base_mva".into(), jnum(generator.mbase));
    obj.insert("in_service".into(), Value::Bool(generator.in_service));
    obj.insert("gen_type".into(), Value::String("Synchronous".into()));
    obj.insert("pfr_eligible".into(), Value::Bool(true));
    obj.insert("quick_start".into(), Value::Bool(false));
    obj.insert(
        "voltage_regulated".into(),
        Value::Bool(generator.voltage_regulation_on),
    );
    if let Some(cost) = &generator.cost
        && let Some(cost) = cost_obj(cost, warnings)
    {
        obj.insert("cost".into(), cost);
    }
    if generator.has_caps() {
        warnings.push(&F.field_dropped, format!(
            "generator at bus {} has MATPOWER capability or ramp columns not represented in Surge JSON",
            generator.bus
        ));
    }
    Value::Object(obj)
}

fn cost_obj(cost: &GenCost, warnings: &mut Diagnostics) -> Option<Value> {
    match cost.model {
        2 => {
            let count = cost.ncost.min(cost.coeffs.len());
            let coeffs = cost.coeffs[..count].iter().copied().map(jnum).collect();
            let mut curve = Map::new();
            curve.insert("coeffs".into(), Value::Array(coeffs));
            curve.insert("startup".into(), jnum(cost.startup));
            curve.insert("shutdown".into(), jnum(cost.shutdown));

            let mut wrapper = Map::new();
            wrapper.insert("Polynomial".into(), Value::Object(curve));
            Some(Value::Object(wrapper))
        }
        1 => {
            // saturating_mul: `ncost` comes from input, so an oversized count
            // must clamp to the coefficient length instead of overflowing.
            let count = cost.ncost.saturating_mul(2).min(cost.coeffs.len());
            if !count.is_multiple_of(2) {
                warnings.push(
                    &F.field_dropped,
                    "piecewise generator cost has an odd coefficient count; cost dropped",
                );
                return None;
            }
            let mut points = Vec::new();
            for pair in cost.coeffs[..count].chunks(2) {
                points.push(Value::Array(vec![jnum(pair[0]), jnum(pair[1])]));
            }
            let mut curve = Map::new();
            curve.insert("points".into(), Value::Array(points));
            curve.insert("startup".into(), jnum(cost.startup));
            curve.insert("shutdown".into(), jnum(cost.shutdown));

            let mut wrapper = Map::new();
            wrapper.insert("PiecewiseLinear".into(), Value::Object(curve));
            Some(Value::Object(wrapper))
        }
        _ => {
            warnings.push(
                &F.field_dropped,
                format!(
                    "unsupported generator cost model {} dropped in Surge JSON",
                    cost.model
                ),
            );
            None
        }
    }
}

fn storage_gen_obj(storage: &Storage, counts: &mut BTreeMap<BusId, usize>) -> Value {
    let mut obj = storage
        .extras
        .get("surge_generator")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if !obj.contains_key("id") {
        obj.insert(
            "id".into(),
            Value::String(next_id("storage", counts, storage.bus)),
        );
    }
    obj.insert("bus".into(), Value::from(storage.bus.0 as u64));
    // Surge states storage as a generator, output positive. Storage.ps, qs,
    // qmin and qmax are withdrawal positive. `0.0 - x` keeps a zero at +0.0.
    obj.insert("p".into(), jnum(0.0 - storage.ps));
    obj.insert("q".into(), jnum(0.0 - storage.qs));
    obj.insert("pmax".into(), jnum(storage.discharge_rating));
    obj.insert("pmin".into(), jnum(-storage.charge_rating));
    obj.insert("qmax".into(), jnum(0.0 - storage.qmin));
    obj.insert("qmin".into(), jnum(0.0 - storage.qmax));
    obj.insert("voltage_setpoint_pu".into(), jnum(1.0));
    obj.insert(
        "machine_base_mva".into(),
        jnum(storage.thermal_rating.max(1.0)),
    );
    obj.insert("in_service".into(), Value::Bool(storage.in_service));
    obj.entry("gen_type")
        .or_insert_with(|| Value::String("Synchronous".into()));
    obj.entry("pfr_eligible").or_insert(Value::Bool(true));
    obj.entry("quick_start").or_insert(Value::Bool(false));
    obj.entry("voltage_regulated").or_insert(Value::Bool(false));

    let mut storage_obj = storage
        .extras
        .get("surge_storage")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // A typed edit can clear the limit as well as change it.
    storage_obj.remove("current_rating");
    if let Some(rating) = storage.current_rating {
        storage_obj.insert("current_rating".into(), jnum(rating));
    }
    storage_obj.insert("energy_capacity_mwh".into(), jnum(storage.energy_rating));
    storage_obj.insert("soc_initial_mwh".into(), jnum(storage.energy));
    storage_obj.insert("soc_min_mwh".into(), jnum(0.0));
    storage_obj.insert("soc_max_mwh".into(), jnum(storage.energy_rating));
    storage_obj.insert("charge_efficiency".into(), jnum(storage.charge_efficiency));
    storage_obj.insert(
        "discharge_efficiency".into(),
        jnum(storage.discharge_efficiency),
    );
    storage_obj
        .entry("variable_cost_per_mwh")
        .or_insert_with(|| jnum(0.0));
    storage_obj
        .entry("degradation_cost_per_mwh")
        .or_insert_with(|| jnum(0.0));
    storage_obj
        .entry("dispatch_mode")
        .or_insert_with(|| Value::String("CostMinimization".into()));
    obj.insert("storage".into(), Value::Object(storage_obj));

    Value::Object(obj)
}

/// The converter detail a Surge link states that [`Hvdc`] does not model, and
/// the value that stands for "nothing stated".
///
/// [`read_hvdc_link`] drops every one of these, so the reader warns for a link
/// that sets any of them to something else. This writer has no converter model
/// to draw on, so it emits exactly these values: the link it writes reads back
/// whole, and says so.
const LCC_TERMINAL_DEFAULTS: [(&str, f64); 11] = [
    ("n_bridges", 1.0),
    ("alpha_min", 5.0),
    ("alpha_max", 90.0),
    ("base_voltage_kv", 0.0),
    ("commutation_reactance_ohm", 0.0),
    ("commutation_resistance_ohm", 0.0),
    ("tap", 1.0),
    ("tap_min", 0.9),
    ("tap_max", 1.1),
    ("tap_step", 0.006_25),
    ("turns_ratio", 1.0),
];

/// As [`LCC_TERMINAL_DEFAULTS`], for the fields the link itself carries.
const LCC_LINK_DEFAULTS: [(&str, f64); 2] =
    [("scheduled_voltage_kv", 0.0), ("resistance_ohm", 0.0)];

fn hvdc_link_obj(dc: &Hvdc, i: usize, warnings: &mut Diagnostics) -> Value {
    // The reactive limits, the loss model, and both terminal voltage setpoints
    // ride the converter terminals below. What a Surge link states nowhere is
    // the terminal reactive flow, the cost curve, and a received power that
    // disagrees with the loss model: the link carries a scheduled setpoint, and
    // the reader derives the far end from it.
    if dc.qf != 0.0 || dc.qt != 0.0 || dc.cost.is_some() || !dc.pt_matches_loss_model(1e-9) {
        warnings.push(&F.field_dropped, format!(
            "dcline {} terminal reactive flow, received power, or cost dropped: a Surge link states the scheduled setpoint and the loss model only",
            i + 1
        ));
    }

    let mut obj = Map::new();
    obj.insert("technology".into(), Value::String("lcc".into()));
    obj.insert("name".into(), Value::String(format!("dcl_{}", i + 1)));
    obj.insert(
        "mode".into(),
        Value::String(
            if dc.in_service {
                "PowerControl"
            } else {
                "Blocked"
            }
            .into(),
        ),
    );
    // The reader sums both terminals' loss terms back into `loss0`/`loss1`, so
    // the whole loss model rides the rectifier and the inverter states none.
    obj.insert(
        "rectifier".into(),
        lcc_terminal_obj(
            dc.from,
            dc.in_service,
            dc.vf,
            dc.qminf,
            dc.qmaxf,
            dc.loss0,
            dc.loss1,
        ),
    );
    obj.insert(
        "inverter".into(),
        lcc_terminal_obj(dc.to, dc.in_service, dc.vt, dc.qmint, dc.qmaxt, 0.0, 0.0),
    );
    obj.insert("scheduled_setpoint".into(), jnum(dc.pf));
    obj.insert("p_dc_min_mw".into(), jnum(dc.pmin));
    obj.insert("p_dc_max_mw".into(), jnum(dc.pmax));
    for (key, value) in LCC_LINK_DEFAULTS {
        obj.insert(key.into(), jnum(value));
    }
    Value::Object(obj)
}

fn lcc_terminal_obj(
    bus: BusId,
    in_service: bool,
    ac_setpoint: f64,
    q_min: f64,
    q_max: f64,
    loss_constant: f64,
    loss_linear: f64,
) -> Value {
    let mut obj = Map::new();
    obj.insert("bus".into(), Value::from(bus.0 as u64));
    obj.insert("in_service".into(), Value::Bool(in_service));
    obj.insert("ac_setpoint".into(), jnum(ac_setpoint));
    obj.insert("q_min_mvar".into(), jnum(q_min));
    obj.insert("q_max_mvar".into(), jnum(q_max));
    obj.insert("loss_constant_mw".into(), jnum(loss_constant));
    obj.insert("loss_linear".into(), jnum(loss_linear));
    for (key, value) in LCC_TERMINAL_DEFAULTS {
        obj.insert(key.into(), jnum(value));
    }
    Value::Object(obj)
}

pub(crate) fn parse_surge_source(
    source: &str,
    name_hint: Option<&str>,
    warnings: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    let root_value: Value = serde_json::from_str(source).map_err(|e| Error::FormatRead {
        format: FMT,
        message: e.to_string(),
    })?;
    let root = object(&root_value, "top level")?;
    validate_wrapper(root)?;
    let network = object_field(root, "network")?;

    warnings.absorb(source_loss_warnings_from_root(root, network));

    let mut buses = Vec::new();
    let mut bus_shunts = Vec::new();
    for value in array_field(network, "buses", true)? {
        let (bus, bus_shunt) = read_bus(value)?;
        buses.push(bus);
        bus_shunts.push(bus_shunt);
    }
    let fixed_shunts = array_field(network, "fixed_shunts", false)?
        .into_iter()
        .map(read_fixed_shunt)
        .collect::<Result<Vec<_>>>()?;
    let shunts = resolve_shunts(&buses, bus_shunts, fixed_shunts, warnings);

    let branch_values = array_field(network, "branches", false)?;
    let legacy_charging = is_legacy_charging(&branch_values)?;
    if legacy_charging {
        warnings.push(
            &codes::READ_SURGE_LEGACY_LAYOUT,
            "every charged branch states `b_shunt_from + b_shunt_to == b`, the layout PowerIO \
             0.12.4 and earlier wrote: the end shunts were read as each end's whole charging \
             rather than as additions to `b/2`",
        );
    }
    let branches = branch_values
        .into_iter()
        .map(|value| read_branch(value, legacy_charging))
        .collect::<Result<Vec<_>>>()?;

    let mut generators = Vec::new();
    let mut storage = Vec::new();
    for value in array_field(network, "generators", false)? {
        let (generator, storage_record) = read_generator(value)?;
        if let Some(generator) = generator {
            generators.push(generator);
        }
        if let Some(storage_record) = storage_record {
            storage.push(storage_record);
        }
    }

    let name = string_map(network, "name")
        .filter(|name| !name.is_empty())
        .or(name_hint)
        .unwrap_or("case")
        .to_string();

    let net = BalancedNetwork::from_tables(BalancedNetworkTables {
        name,
        base_mva: f_map_or(network, "base_mva", 100.0)?,
        base_frequency: f_map_or(network, "freq_hz", crate::network::DEFAULT_BASE_FREQUENCY)?,
        geo: None,
        case_metadata: crate::network::CaseMetadata::default(),
        ac_dc_equivalent: None,
        detailed_connectivity: None,
        generated_uids: std::sync::Arc::default(),
        buses: buses.into(),
        loads: array_field(network, "loads", false)?
            .into_iter()
            .map(read_load)
            .collect::<Result<Vec<_>>>()?
            .into(),
        shunts: shunts.into(),
        static_var_compensators: Vec::new().into(),
        branches: branches.into(),
        switches: Vec::new().into(),
        generators: generators.into(),
        storage: storage.into(),
        hvdc: read_hvdc(network)?.into(),
        transformers_3w: Vec::new().into(),
        areas: Vec::new().into(),
        solver: None,
        source_format: SourceFormat::SurgeJson,
    });
    net.check_references(FMT)?;
    Ok(net)
}

fn validate_wrapper(root: &Map<String, Value>) -> Result<()> {
    let format = required_string_map(root, "format")?;
    if format != FORMAT_VALUE {
        return Err(format_error(format!(
            "unsupported `format` value `{format}`; expected `{FORMAT_VALUE}`"
        )));
    }
    let schema_version = required_string_map(root, "schema_version")?;
    if schema_version != SCHEMA_VERSION {
        return Err(format_error(format!(
            "unsupported `schema_version` value `{schema_version}`; expected `{SCHEMA_VERSION}`"
        )));
    }
    let meta = object_field(root, "meta")?;
    if let Some(producer) = string_map(meta, "producer")
        && producer != "surge"
    {
        return Err(format_error(format!(
            "unsupported `meta.producer` value `{producer}`"
        )));
    }
    if let Some(profile) = string_map(meta, "profile")
        && !matches!(profile, "network" | "dispatch" | "results")
    {
        return Err(format_error(format!(
            "unsupported `meta.profile` value `{profile}`"
        )));
    }
    if !root.contains_key("network") {
        return Err(format_error("missing object `network`"));
    }
    Ok(())
}

/// The shunts a Surge document states, from each bus's shunt admittance and
/// the `fixed_shunts` records.
///
/// Surge keeps a bus's whole shunt admittance on the bus; an in service
/// `fixed_shunts` record names equipment whose admittance is already in that
/// total. Each record becomes a shunt of its own, and the bus keeps only what
/// its records leave over, so nothing counts twice.
///
/// PowerIO 0.12.4 and earlier wrote every bus with zero shunt admittance and
/// each shunt as a `fixed_shunts` record. A document whose buses all state zero
/// while an in service record states some is read that way, with
/// [`codes::READ_SURGE_LEGACY_LAYOUT`]: the records carry the admittance.
fn resolve_shunts(
    buses: &[Bus],
    bus_shunts: Vec<(f64, f64)>,
    fixed_shunts: Vec<Shunt>,
    warnings: &mut Diagnostics,
) -> Vec<Shunt> {
    let all_buses_zero = bus_shunts.iter().all(|&(g, b)| g == 0.0 && b == 0.0);
    let legacy = all_buses_zero
        && fixed_shunts
            .iter()
            .any(|shunt| shunt.in_service && (shunt.g != 0.0 || shunt.b != 0.0));
    if legacy {
        warnings.push(
            &codes::READ_SURGE_LEGACY_LAYOUT,
            "every bus states zero shunt admittance while `fixed_shunts` state some, the layout \
             PowerIO 0.12.4 and earlier wrote: the `fixed_shunts` records were read as the bus \
             shunts",
        );
        // Those records were the writer's own numbering, not source identity.
        return fixed_shunts
            .into_iter()
            .map(|mut shunt| {
                shunt.uid = None;
                shunt
            })
            .collect();
    }

    let mut in_records: BTreeMap<BusId, (f64, f64)> = BTreeMap::new();
    for shunt in fixed_shunts.iter().filter(|shunt| shunt.in_service) {
        let total = in_records.entry(shunt.bus).or_default();
        total.0 += shunt.g;
        total.1 += shunt.b;
    }
    let mut shunts = Vec::new();
    for (bus, (g, b)) in buses.iter().zip(bus_shunts) {
        let (g_rec, b_rec) = in_records.get(&bus.id).copied().unwrap_or_default();
        let g = residual(g, g_rec);
        let b = residual(b, b_rec);
        if g != 0.0 || b != 0.0 {
            shunts.push(Shunt::new(bus.id, g, b));
        }
    }
    shunts.extend(fixed_shunts);
    shunts
}

/// `total - part`, or zero when the difference is only rounding in the sum a
/// writer formed.
fn residual(total: f64, part: f64) -> f64 {
    let rest = total - part;
    if rest.abs() <= 1e-9 * total.abs().max(part.abs()).max(1.0) {
        0.0
    } else {
        rest
    }
}

fn read_bus(value: &Value) -> Result<(Bus, (f64, f64))> {
    let obj = object(value, "bus record")?;
    let id = BusId(required_usize(obj, "number")?);
    let g = f_map_or(obj, "shunt_conductance_mw", 0.0)?;
    let b = f_map_or(obj, "shunt_susceptance_mvar", 0.0)?;
    let bus = Bus {
        id,
        kind: read_bus_type(string_map(obj, "bus_type").unwrap_or("PQ"))?,
        vm: f_map_or(obj, "voltage_magnitude_pu", 1.0)?,
        va: f_map_or(obj, "voltage_angle_rad", 0.0)? * normalize::RAD_TO_DEG,
        base_kv: f_map_or(obj, "base_kv", 0.0)?,
        vmax: f_map_or(obj, "voltage_max_pu", 1.1)?,
        vmin: f_map_or(obj, "voltage_min_pu", 0.9)?,
        evhi: None,
        evlo: None,
        area: usize_map_or(obj, "area", 1)?,
        zone: usize_map_or(obj, "zone", 1)?,
        name: string_map(obj, "name")
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        uid: None,
        location: None,
        extras: Extras::new(),
    };
    Ok((bus, (g, b)))
}

fn read_bus_type(value: &str) -> Result<BusType> {
    match value {
        "PQ" => Ok(BusType::Pq),
        "PV" => Ok(BusType::Pv),
        "Slack" | "REF" | "Ref" => Ok(BusType::Ref),
        "Isolated" => Ok(BusType::Isolated),
        other => Err(format_error(format!("unknown bus_type `{other}`"))),
    }
}

fn read_load(value: &Value) -> Result<Load> {
    let obj = object(value, "load record")?;
    let p = f_map_or(obj, "active_power_demand_mw", 0.0)?;
    let q = f_map_or(obj, "reactive_power_demand_mvar", 0.0)?;
    Ok(Load {
        bus: BusId(required_usize(obj, "bus")?),
        p,
        q,
        voltage_model: read_load_voltage_model(obj, p, q)?,
        in_service: bool_map_or(obj, "in_service", true)?,
        uid: None,
        extras: Extras::new(),
    })
}

fn read_load_voltage_model(
    obj: &Map<String, Value>,
    p: f64,
    q: f64,
) -> Result<Option<LoadVoltageModel>> {
    let pz = f_map_or(obj, "zip_p_impedance_frac", 0.0)?;
    let pi = f_map_or(obj, "zip_p_current_frac", 0.0)?;
    let pp = f_map_or(obj, "zip_p_power_frac", 1.0)?;
    let qz = f_map_or(obj, "zip_q_impedance_frac", 0.0)?;
    let qi = f_map_or(obj, "zip_q_current_frac", 0.0)?;
    let qp = f_map_or(obj, "zip_q_power_frac", 1.0)?;
    let is_default = (pz.abs() <= EPS)
        && (pi.abs() <= EPS)
        && ((pp - 1.0).abs() <= EPS)
        && (qz.abs() <= EPS)
        && (qi.abs() <= EPS)
        && ((qp - 1.0).abs() <= EPS);
    if is_default {
        Ok(None)
    } else {
        Ok(Some(LoadVoltageModel::Zip {
            p_constant_power: p * pp,
            q_constant_power: q * qp,
            p_constant_current: p * pi,
            q_constant_current: q * qi,
            p_constant_impedance: p * pz,
            q_constant_impedance: q * qz,
            v_nom: None,
            load_type: None,
            scaling: None,
        }))
    }
}

fn read_fixed_shunt(value: &Value) -> Result<Shunt> {
    let obj = object(value, "fixed_shunt record")?;
    Ok(Shunt {
        bus: BusId(required_usize(obj, "bus")?),
        g: f_map_alias_or(obj, &["g_mw", "conductance_mw"], 0.0)?,
        b: f_map_alias_or(obj, &["b_mvar", "susceptance_mvar"], 0.0)?,
        in_service: bool_map_or(obj, "in_service", true)?,
        section_count: None,
        control: None,
        // The record's id is the equipment's identity; the writer gives a
        // shunt with one its own `fixed_shunts` record again.
        uid: string_map(obj, "id")
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
        extras: Extras::new(),
    })
}

/// Whether a branch list is in the charging layout PowerIO 0.12.4 and earlier
/// wrote: `b` the total charging and `b_shunt_from` / `b_shunt_to` each end's
/// whole charging, so the two end shunts sum to `b` exactly on every charged
/// branch.
///
/// Surge reads the end shunts as additions on top of `b/2`, under which such a
/// file would double its charging. The layout is recognized for the whole
/// document, not branch by branch: it needs at least one branch with nonzero
/// `b`, and every branch with nonzero `b` must state both end shunts summing to
/// it. A Surge file whose end shunt additions happen to sum to `b` on every
/// charged branch reads the old way too; that coincidence is the accepted cost
/// of keeping 0.12.4 files readable. A file this writer produces now states end
/// shunts that sum to zero, so it never matches.
fn is_legacy_charging(branches: &[&Value]) -> Result<bool> {
    let mut charged = 0usize;
    for value in branches {
        let obj = object(value, "branch record")?;
        let b = f_map_or(obj, "b", 0.0)?;
        if b == 0.0 {
            continue;
        }
        let (Some(from), Some(to)) = (
            f_map_opt(obj, "b_shunt_from")?,
            f_map_opt(obj, "b_shunt_to")?,
        ) else {
            return Ok(false);
        };
        #[allow(clippy::float_cmp)]
        if from + to != b {
            return Ok(false);
        }
        charged += 1;
    }
    Ok(charged > 0)
}

fn read_branch(value: &Value, legacy_charging: bool) -> Result<Branch> {
    let obj = object(value, "branch record")?;
    let branch_type = string_map(obj, "branch_type").unwrap_or("Line");
    let tap_value = f_map_or(obj, "tap", 1.0)?;
    let shift = f_map_or(obj, "phase_shift_rad", 0.0)? * normalize::RAD_TO_DEG;
    let tap = if branch_type == "Line" && (tap_value - 1.0).abs() < EPS {
        0.0
    } else {
        tap_value
    };
    let b = f_map_or(obj, "b", 0.0)?;
    let charging = read_branch_charging(obj, b, legacy_charging)?;
    Ok(Branch {
        name: None,
        from: BusId(required_usize(obj, "from_bus")?),
        to: BusId(required_usize(obj, "to_bus")?),
        r: f_map_or(obj, "r", 0.0)?,
        x: f_map_or(obj, "x", 0.0)?,
        b: charging.map_or(b, BranchCharging::calc_total_b),
        charging,
        rate_a: crate::thermal_limit::from_zero_unlimited(f_map_or(obj, "rating_a_mva", 0.0)?)?,
        rate_b: crate::thermal_limit::from_zero_unlimited(f_map_or(obj, "rating_b_mva", 0.0)?)?,
        rate_c: crate::thermal_limit::from_zero_unlimited(f_map_or(obj, "rating_c_mva", 0.0)?)?,
        rating_sets: Vec::new(),
        current_ratings: read_current_ratings(obj)?,
        tap,
        shift,
        in_service: bool_map_or(obj, "in_service", true)?,
        angmin: f_map_or(obj, "angle_diff_min_rad", -std::f64::consts::TAU)?
            * normalize::RAD_TO_DEG,
        angmax: f_map_or(obj, "angle_diff_max_rad", std::f64::consts::TAU)? * normalize::RAD_TO_DEG,
        control: None,
        solution: read_branch_solution(obj)?,
        uid: None,
        route: None,
        extras: read_branch_circuit(obj),
    })
}

/// Capture a branch circuit into its extras under `"id"`, the key the PSS/E
/// reader uses, so the writer (and the PSS/E and PSLF writers) replay it. A
/// circuit of `1` is the positional default the writer allocates when none is
/// retained, so it is not kept, as in the PSS/E reader.
fn read_branch_circuit(obj: &Map<String, Value>) -> Extras {
    let mut extras = Extras::new();
    if let Some(circuit) = string_map(obj, "circuit")
        .map(str::trim)
        .filter(|circuit| !circuit.is_empty() && *circuit != "1")
    {
        extras.insert("id".into(), Value::String(circuit.to_owned()));
    }
    extras
}

/// Each end's charging: Surge's pi model puts `b/2` and `g_pi/2` at each end
/// and adds `{g,b}_shunt_{from,to}` on top. `g_fr` / `b_fr` / `g_to` / `b_to`,
/// read when the Surge end shunt fields are absent, state an end's whole
/// charging. Under `legacy_charging` (see [`is_legacy_charging`]) the
/// `b_shunt_*` fields are each end's whole susceptance, as PowerIO 0.12.4 and
/// earlier wrote them; that writer stated `g_pi = 0`, so conductance reads the
/// same either way.
///
/// `None` for a plain symmetric pi branch, which the total `b` states whole.
fn read_branch_charging(
    obj: &Map<String, Value>,
    b: f64,
    legacy_charging: bool,
) -> Result<Option<BranchCharging>> {
    let has_terminal = [
        "g_pi",
        "g_shunt_from",
        "b_shunt_from",
        "g_shunt_to",
        "b_shunt_to",
        "g_fr",
        "b_fr",
        "g_to",
        "b_to",
    ]
    .iter()
    .any(|key| obj.contains_key(*key));
    if !has_terminal {
        return Ok(None);
    }
    let g_pi = f_map_or(obj, "g_pi", 0.0)?;
    let end = |surge: &str, whole: &str, half: f64, legacy: bool| -> Result<f64> {
        match f_map_opt(obj, surge)? {
            Some(value) if legacy => Ok(value),
            Some(value) => Ok(half + value),
            None => f_map_or(obj, whole, half),
        }
    };
    let charging = BranchCharging {
        g_fr: end("g_shunt_from", "g_fr", g_pi / 2.0, false)?,
        b_fr: end("b_shunt_from", "b_fr", b / 2.0, legacy_charging)?,
        g_to: end("g_shunt_to", "g_to", g_pi / 2.0, false)?,
        b_to: end("b_shunt_to", "b_to", b / 2.0, legacy_charging)?,
    };
    #[allow(clippy::float_cmp)]
    let plain_pi = charging.g_fr == 0.0
        && charging.g_to == 0.0
        && charging.b_fr == b / 2.0
        && charging.b_to == b / 2.0;
    Ok((!plain_pi).then_some(charging))
}

fn read_current_ratings(obj: &Map<String, Value>) -> Result<Option<BranchCurrentRatings>> {
    let has_rating = [
        "current_rating_a",
        "current_rating_b",
        "current_rating_c",
        "c_rating_a",
        "c_rating_b",
        "c_rating_c",
    ]
    .iter()
    .any(|key| obj.contains_key(*key));
    if !has_rating {
        return Ok(None);
    }
    Ok(Some(BranchCurrentRatings {
        c_rating_a: f_map_alias_or(obj, &["current_rating_a", "c_rating_a"], 0.0)?,
        c_rating_b: f_map_alias_or(obj, &["current_rating_b", "c_rating_b"], 0.0)?,
        c_rating_c: f_map_alias_or(obj, &["current_rating_c", "c_rating_c"], 0.0)?,
    }))
}

fn read_branch_solution(obj: &Map<String, Value>) -> Result<Option<BranchSolution>> {
    let has_solution = [
        "pf_mw", "qf_mvar", "pt_mw", "qt_mvar", "pf", "qf", "pt", "qt",
    ]
    .iter()
    .any(|key| obj.contains_key(*key));
    if !has_solution {
        return Ok(None);
    }
    Ok(Some(BranchSolution {
        pf: f_map_alias_or(obj, &["pf_mw", "pf"], 0.0)?,
        qf: f_map_alias_or(obj, &["qf_mvar", "qf"], 0.0)?,
        pt: f_map_alias_or(obj, &["pt_mw", "pt"], 0.0)?,
        qt: f_map_alias_or(obj, &["qt_mvar", "qt"], 0.0)?,
    }))
}

fn read_generator(value: &Value) -> Result<(Option<Generator>, Option<Storage>)> {
    let obj = object(value, "generator record")?;
    let mut caps: GenCaps = [None; GEN_EXTRA_KEYS.len()];
    if let Some(apf) = obj.get("agc_participation_factor").and_then(Value::as_f64)
        && let Some(slot) = GEN_EXTRA_KEYS.iter().position(|key| *key == "apf")
    {
        caps[slot] = Some(apf);
    }

    let bus = BusId(required_usize(obj, "bus")?);
    let pg = f_map_alias_or(obj, &["p", "pg"], 0.0)?;
    let qg = f_map_alias_or(obj, &["q", "qg"], 0.0)?;
    let pmax = f_map_or(obj, "pmax", 0.0)?;
    let pmin = f_map_or(obj, "pmin", 0.0)?;
    let qmax = f_map_or(obj, "qmax", 0.0)?;
    let qmin = f_map_or(obj, "qmin", 0.0)?;
    let in_service = bool_map_or(obj, "in_service", true)?;

    let generator = Generator {
        bus,
        energy_source: GeneratorEnergySource::default(),
        pg,
        qg,
        pmax,
        pmin,
        qmax,
        qmin,
        vg: f_map_or(obj, "voltage_setpoint_pu", 1.0)?,
        mbase: f_map_or(obj, "machine_base_mva", 0.0)?,
        in_service,
        cost: match obj.get("cost") {
            Some(Value::Null) | None => None,
            Some(value) => Some(read_cost(value)?),
        },
        caps,
        voltage_regulation_on: bool_map_or(obj, "voltage_regulated", true)?,
        regulating_terminal: None,
        regulated_bus: optional_usize(obj, "reg_bus")?.map(BusId),
        active_power_control: None,
        uid: None,
    };

    let storage = match obj.get("storage") {
        Some(Value::Null) | None => None,
        Some(value) => {
            let mut storage = read_storage(value, bus, pg, qg, pmax, pmin, qmax, qmin, in_service)?;
            retain_storage_generator_metadata(&mut storage, obj);
            Some(storage)
        }
    };

    if storage.is_some() {
        Ok((None, storage))
    } else {
        Ok((Some(generator), None))
    }
}

fn retain_storage_generator_metadata(storage: &mut Storage, generator: &Map<String, Value>) {
    let mut metadata = generator.clone();
    metadata.remove("storage");
    if !metadata.is_empty() {
        storage
            .extras
            .insert("surge_generator".to_owned(), Value::Object(metadata));
    }
}

fn read_cost(value: &Value) -> Result<GenCost> {
    let obj = object(value, "generator cost")?;
    if let Some(poly) = obj.get("Polynomial") {
        let poly = object(poly, "Polynomial cost")?;
        let coeffs = number_array(poly, "coeffs")?;
        return Ok(GenCost {
            model: 2,
            startup: f_map_or(poly, "startup", 0.0)?,
            shutdown: f_map_or(poly, "shutdown", 0.0)?,
            ncost: coeffs.len(),
            coeffs,
        });
    }
    if let Some(piecewise) = obj.get("PiecewiseLinear").or_else(|| obj.get("Piecewise")) {
        let piecewise = object(piecewise, "PiecewiseLinear cost")?;
        let points = array_field(piecewise, "points", true)?;
        let ncost = points.len();
        let mut coeffs = Vec::with_capacity(points.len() * 2);
        for point in &points {
            let pair = point
                .as_array()
                .ok_or_else(|| format_error("piecewise cost point must be a two element array"))?;
            if pair.len() != 2 {
                return Err(format_error("piecewise cost point must have two elements"));
            }
            coeffs.push(value_to_f64(&pair[0], "piecewise cost MW")?);
            coeffs.push(value_to_f64(&pair[1], "piecewise cost value")?);
        }
        return Ok(GenCost {
            model: 1,
            startup: f_map_or(piecewise, "startup", 0.0)?,
            shutdown: f_map_or(piecewise, "shutdown", 0.0)?,
            ncost,
            coeffs,
        });
    }
    Err(format_error("unsupported generator cost curve"))
}

#[allow(clippy::too_many_arguments)]
fn read_storage(
    storage: &Value,
    bus: BusId,
    pg: f64,
    qg: f64,
    pmax: f64,
    pmin: f64,
    qmax: f64,
    qmin: f64,
    in_service: bool,
) -> Result<Storage> {
    let obj = object(storage, "storage params")?;
    let efficiency = f_map_or(obj, "efficiency", 1.0)?;
    let split_efficiency = if efficiency >= 0.0 {
        efficiency.sqrt()
    } else {
        1.0
    };
    let energy_rating = f_map_alias_or(obj, &["energy_capacity_mwh", "soc_max_mwh"], 0.0)?;
    let mut out = Storage {
        bus,
        // The generator's output positive p and q, as withdrawal.
        ps: 0.0 - pg,
        qs: 0.0 - qg,
        energy: f_map_or(obj, "soc_initial_mwh", 0.0)?,
        energy_rating,
        charge_rating: if pmin < 0.0 { -pmin } else { 0.0 },
        discharge_rating: pmax.max(0.0),
        charge_efficiency: f_map_or(obj, "charge_efficiency", split_efficiency)?,
        discharge_efficiency: f_map_or(obj, "discharge_efficiency", split_efficiency)?,
        thermal_rating: pmax.abs().max(pmin.abs()),
        current_rating: f_map_opt(obj, "current_rating")?,
        qmin: 0.0 - qmax,
        qmax: 0.0 - qmin,
        r: 0.0,
        x: 0.0,
        p_loss: 0.0,
        q_loss: 0.0,
        in_service,
        active_power_control: None,
        uid: None,
        extras: Extras::new(),
    };
    out.extras
        .insert("surge_storage".to_owned(), Value::Object(obj.clone()));
    Ok(out)
}

fn read_hvdc(network: &Map<String, Value>) -> Result<Vec<Hvdc>> {
    let Some(hvdc) = network.get("hvdc") else {
        return Ok(Vec::new());
    };
    if hvdc.is_null() {
        return Ok(Vec::new());
    }
    let hvdc = object(hvdc, "hvdc")?;
    let mut out = Vec::new();
    for link in array_field(hvdc, "links", false)? {
        out.push(read_hvdc_link(link)?);
    }
    Ok(out)
}

fn read_hvdc_link(value: &Value) -> Result<Hvdc> {
    let obj = object(value, "hvdc link")?;
    let tech = string_map(obj, "technology").unwrap_or("lcc");
    let (from_terminal, to_terminal) = match tech {
        "lcc" | "Lcc" | "LCC" => (
            object_field(obj, "rectifier")?,
            object_field(obj, "inverter")?,
        ),
        "vsc" | "Vsc" | "VSC" => (
            object_field(obj, "converter1")?,
            object_field(obj, "converter2")?,
        ),
        other => {
            return Err(format_error(format!(
                "unsupported hvdc technology `{other}`"
            )));
        }
    };
    let from = BusId(required_usize(from_terminal, "bus")?);
    let to = BusId(required_usize(to_terminal, "bus")?);
    let setpoint = f_map_alias_or(
        obj,
        &["scheduled_setpoint", "scheduled_setpoint_mw"],
        f_map_or(from_terminal, "dc_setpoint", 0.0)?,
    )?;
    let pmin = f_map_or(obj, "p_dc_min_mw", setpoint.min(0.0))?;
    let pmax = f_map_or(obj, "p_dc_max_mw", setpoint.max(0.0))?;
    let in_service = string_map(obj, "mode").unwrap_or("PowerControl") != "Blocked"
        && bool_map_or(from_terminal, "in_service", true)?
        && bool_map_or(to_terminal, "in_service", true)?;

    let loss0 = f_map_or(from_terminal, "loss_constant_mw", 0.0)?
        + f_map_or(to_terminal, "loss_constant_mw", 0.0)?;
    let loss1 =
        f_map_or(from_terminal, "loss_linear", 0.0)? + f_map_or(to_terminal, "loss_linear", 0.0)?;

    Ok(Hvdc {
        from,
        to,
        in_service,
        pf: setpoint,
        // A Surge link states the sending end and the loss model, not the
        // received power, so derive it. [`Hvdc::pt`] is MATPOWER's PT column:
        // power arriving at the to end, positive, the sign every other reader
        // here stores.
        pt: Hvdc::calc_delivered_power(setpoint, loss0, loss1),
        qf: 0.0,
        qt: 0.0,
        vf: f_map_or(from_terminal, "ac_setpoint", 1.0)?,
        vt: f_map_or(to_terminal, "ac_setpoint", 1.0)?,
        pmin,
        pmax,
        qminf: f_map_or(from_terminal, "q_min_mvar", 0.0)?,
        qmaxf: f_map_or(from_terminal, "q_max_mvar", 0.0)?,
        qmint: f_map_or(to_terminal, "q_min_mvar", 0.0)?,
        qmaxt: f_map_or(to_terminal, "q_max_mvar", 0.0)?,
        loss0,
        loss1,
        resistance_ohm: None,
        nominal_voltage_kv: None,
        converters_mode: None,
        converter1: None,
        converter2: None,
        cost: None,
        uid: None,
        extras: Extras::new(),
    })
}

fn source_loss_warnings_from_root(
    root: &Map<String, Value>,
    network: &Map<String, Value>,
) -> Diagnostics {
    let mut warnings = Diagnostics::new();

    let profile = root
        .get("meta")
        .and_then(Value::as_object)
        .and_then(|meta| string_map(meta, "profile"));
    if matches!(profile, Some("dispatch" | "results")) || has_nonempty(root, "dispatch") {
        warnings.push(
            &codes::READ_SURGE_RETAINED_SOURCE_ONLY,
            "Surge dispatch profile data retained only in source text",
        );
    }
    if matches!(profile, Some("results")) || has_nonempty(root, "solution") {
        warnings.push(
            &codes::READ_SURGE_RETAINED_SOURCE_ONLY,
            "Surge solution profile data retained only in source text",
        );
    }

    let top = [
        "facts_devices",
        "topology",
        "controls",
        "area_schedules",
        "interfaces",
        "flowgates",
        "market_data",
        "pumped_hydro_units",
        "combined_cycle_plants",
        "dispatchable_loads",
        "induction_machines",
        "power_injections",
        "breaker_ratings",
        "conditional_limits",
        "nomograms",
        "cim",
        "metadata",
    ];
    let retained_top: Vec<&str> = top
        .into_iter()
        .filter(|key| has_nonempty(network, key))
        .collect();
    if !retained_top.is_empty() {
        warnings.push(
            &codes::READ_SURGE_RETAINED_SOURCE_ONLY,
            format!(
                "Surge network sections retained only in source text: {}",
                retained_top.join(", ")
            ),
        );
    }

    warn_count(
        &mut warnings,
        network,
        "loads",
        "load composition, frequency, classification, or ownership fields retained only in source text",
        load_has_source_only_fields,
    );
    warn_count(
        &mut warnings,
        network,
        "branches",
        "branch control, phase shifter bounds, sequence, thermal, or cost metadata retained only in source text",
        branch_has_source_only_fields,
    );
    warn_count(
        &mut warnings,
        network,
        "generators",
        "generator commitment, ramping, fuel, market, reserve, emission, classification, or richer storage fields retained only in source text",
        generator_has_source_only_fields,
    );
    warn_count_in(
        &mut warnings,
        network.get("hvdc").and_then(Value::as_object),
        "links",
        "HVDC link(s) state converter or control detail (firing angles, converter transformer taps, commutation impedance, DC voltage schedule) the balanced model does not carry",
        states_converter_detail,
    );

    warnings
}

/// Whether a Surge HVDC link states converter or control detail that
/// [`read_hvdc_link`] drops.
///
/// A field left out, or set to the value [`LCC_TERMINAL_DEFAULTS`] and
/// [`LCC_LINK_DEFAULTS`] name, states nothing this model could have held, so it
/// is not a loss.
fn states_converter_detail(link: &Map<String, Value>) -> bool {
    if LCC_LINK_DEFAULTS
        .into_iter()
        .any(|(key, default)| num_not_default(link, key, default))
    {
        return true;
    }
    ["rectifier", "inverter", "converter1", "converter2"]
        .into_iter()
        .filter_map(|key| link.get(key).and_then(Value::as_object))
        .any(|terminal| {
            LCC_TERMINAL_DEFAULTS
                .into_iter()
                .any(|(key, default)| num_not_default(terminal, key, default))
        })
}

fn warn_count(
    warnings: &mut Diagnostics,
    network: &Map<String, Value>,
    section: &str,
    message: &str,
    predicate: fn(&Map<String, Value>) -> bool,
) {
    warn_count_in(warnings, Some(network), section, message, predicate);
}

/// [`warn_count`] over a section that sits inside `parent` rather than at the
/// top of the network body; `None` counts nothing, for a parent that is absent.
fn warn_count_in(
    warnings: &mut Diagnostics,
    parent: Option<&Map<String, Value>>,
    section: &str,
    message: &str,
    predicate: fn(&Map<String, Value>) -> bool,
) {
    let count = parent
        .and_then(|parent| parent.get(section))
        .and_then(Value::as_array)
        .map_or(0, |items| {
            items
                .iter()
                .filter_map(Value::as_object)
                .filter(|item| predicate(item))
                .count()
        });
    if count > 0 {
        warnings.push(
            &codes::READ_SURGE_RETAINED_SOURCE_ONLY,
            format!("{count} Surge {message}"),
        );
    }
}

fn load_has_source_only_fields(load: &Map<String, Value>) -> bool {
    num_not_default(load, "freq_sensitivity_p_pct_per_hz", 0.0)
        || num_not_default(load, "freq_sensitivity_q_pct_per_hz", 0.0)
        || num_not_default(load, "frac_static", 1.0)
        || num_not_default(load, "frac_motor_a", 0.0)
        || num_not_default(load, "frac_motor_b", 0.0)
        || num_not_default(load, "frac_motor_c", 0.0)
        || num_not_default(load, "frac_motor_d", 0.0)
        || num_not_default(load, "frac_electronic", 0.0)
        || bool_not_default(load, "conforming", true)
        || string_not_default(load, "connection", "WyeGrounded")
        || has_nonempty(load, "owners")
        || has_nonempty(load, "load_class")
        || has_nonempty(load, "classification")
}

fn branch_has_source_only_fields(branch: &Map<String, Value>) -> bool {
    [
        "g_mag",
        "b_mag",
        "bi0",
        "bj0",
        "gi0",
        "gj0",
        "r_temp_coeff",
        "skin_effect_alpha",
        "cost_startup",
        "cost_shutdown",
        "tap_step",
        "phase_step_rad",
    ]
    .into_iter()
    .any(|key| num_not_default(branch, key, 0.0))
        || has_nonempty(branch, "phase_min_rad")
        || has_nonempty(branch, "phase_max_rad")
        || num_not_default(branch, "tap_min", 1.0)
        || num_not_default(branch, "tap_max", 1.0)
        || bool_not_default(branch, "bypassed", false)
        || bool_not_default(branch, "delta_connected", false)
        || string_not_default(branch, "phase_mode", "fixed")
        || string_not_default(branch, "tap_mode", "fixed")
        || has_nonempty(branch, "opf_control")
        || has_nonempty(branch, "owners")
        || has_nonempty(branch, "zero_sequence")
}

fn generator_has_source_only_fields(generator: &Map<String, Value>) -> bool {
    [
        "commitment",
        "ramping",
        "market",
        "reserve_offers",
        "qualifications",
        "emission_rates",
        "fuel_type",
        "machine_id",
        "commitment_status",
        "ramp_down_curve",
        "ramp_up_curve",
        "min_down_time_hr",
        "min_up_time_hr",
        "hours_offline",
        "hours_online",
    ]
    .into_iter()
    .any(|key| has_nonempty(generator, key))
        || bool_not_default(generator, "quick_start", false)
        || bool_not_default(generator, "grid_forming", false)
        || bool_not_default(generator, "curtailable", false)
        || generator
            .get("gen_type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind != "Synchronous")
        || generator
            .get("storage")
            .and_then(Value::as_object)
            .is_some_and(storage_has_source_only_fields)
}

fn storage_has_source_only_fields(storage: &Map<String, Value>) -> bool {
    num_not_default(storage, "variable_cost_per_mwh", 0.0)
        || num_not_default(storage, "degradation_cost_per_mwh", 0.0)
        || num_not_default(storage, "self_schedule_mw", 0.0)
        || has_nonempty(storage, "chemistry")
        || string_not_default(storage, "dispatch_mode", "CostMinimization")
}

fn format_error(message: impl Into<String>) -> Error {
    Error::FormatRead {
        format: FMT,
        message: message.into(),
    }
}

fn object<'a>(value: &'a Value, context: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| format_error(format!("{context} is not a JSON object")))
}

fn object_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>> {
    let value = obj
        .get(key)
        .ok_or_else(|| format_error(format!("missing object `{key}`")))?;
    object(value, key)
}

fn array_field<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    required: bool,
) -> Result<Vec<&'a Value>> {
    match obj.get(key) {
        Some(Value::Array(items)) => Ok(items.iter().collect()),
        Some(Value::Null) | None if !required => Ok(Vec::new()),
        None => Err(format_error(format!("missing array `{key}`"))),
        Some(_) => Err(format_error(format!("`{key}` must be an array"))),
    }
}

fn required_string_map<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    string_map(obj, key).ok_or_else(|| format_error(format!("missing string `{key}`")))
}

fn string_map<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn required_usize(obj: &Map<String, Value>, key: &str) -> Result<usize> {
    let value = obj
        .get(key)
        .ok_or_else(|| format_error(format!("missing integer `{key}`")))?;
    value_to_usize(value, key)
}

fn optional_usize(obj: &Map<String, Value>, key: &str) -> Result<Option<usize>> {
    match obj.get(key) {
        Some(Value::Null) | None => Ok(None),
        Some(value) => value_to_usize(value, key).map(Some),
    }
}

fn usize_map_or(obj: &Map<String, Value>, key: &str, default: usize) -> Result<usize> {
    match obj.get(key) {
        Some(Value::Null) | None => Ok(default),
        Some(value) => value_to_usize(value, key),
    }
}

fn f_map_or(obj: &Map<String, Value>, key: &str, default: f64) -> Result<f64> {
    match obj.get(key) {
        Some(Value::Null) | None => Ok(default),
        Some(value) => value_to_f64(value, key),
    }
}

fn f_map_opt(obj: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    match obj.get(key) {
        Some(Value::Null) | None => Ok(None),
        Some(value) => value_to_f64(value, key).map(Some),
    }
}

fn f_map_alias_or(obj: &Map<String, Value>, keys: &[&str], default: f64) -> Result<f64> {
    for key in keys {
        if let Some(value) = obj.get(*key) {
            return if value.is_null() {
                Ok(default)
            } else {
                value_to_f64(value, key)
            };
        }
    }
    Ok(default)
}

fn bool_map_or(obj: &Map<String, Value>, key: &str, default: bool) -> Result<bool> {
    match obj.get(key) {
        Some(Value::Null) | None => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(Value::Number(value)) => value
            .as_f64()
            .map(|value| value != 0.0)
            .ok_or_else(|| format_error(format!("`{key}` is not a finite bool-like number"))),
        Some(Value::String(value)) => match value.as_str() {
            "true" | "True" | "1" => Ok(true),
            "false" | "False" | "0" => Ok(false),
            _ => Err(format_error(format!("`{key}` is not a bool"))),
        },
        Some(_) => Err(format_error(format!("`{key}` is not a bool"))),
    }
}

fn number_array(obj: &Map<String, Value>, key: &str) -> Result<Vec<f64>> {
    let values = array_field(obj, key, true)?;
    values
        .iter()
        .enumerate()
        .map(|(i, value)| value_to_f64(value, &format!("{key}[{i}]")))
        .collect()
}

fn value_to_f64(value: &Value, key: &str) -> Result<f64> {
    match value {
        Value::Number(number) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format_error(format!("`{key}` is not a finite f64"))),
        Value::String(value) => {
            let parsed = value
                .parse::<f64>()
                .map_err(|_| format_error(format!("`{key}` string is not a f64")))?;
            if parsed.is_finite() {
                Ok(parsed)
            } else {
                Err(format_error(format!("`{key}` string is not a finite f64")))
            }
        }
        Value::Object(obj) if obj.contains_key("$surge_float") => Err(format_error(format!(
            "`{key}` uses Surge tagged non-finite float values, which powerio does not support"
        ))),
        _ => Err(format_error(format!("`{key}` is not a number"))),
    }
}

fn value_to_usize(value: &Value, key: &str) -> Result<usize> {
    match value {
        Value::Number(number) => {
            if let Some(value) = number.as_u64() {
                if value <= BusId::MAX.0 as u64 {
                    Ok(value as usize)
                } else {
                    Err(format_error(format!("`{key}` integer is too large")))
                }
            } else if number.as_i64().is_some() {
                // as_u64 failed, so the integer is negative.
                Err(format_error(format!("`{key}` must be nonnegative")))
            } else if let Some(value) = number.as_f64() {
                if value.is_finite() && value.fract() != 0.0 {
                    Err(format_error(format!("`{key}` must be an integer")))
                } else {
                    // The shared range policy: a float beyond the id ceiling
                    // must not saturate into a confusing unknown-bus reference.
                    crate::format::id_from_f64(value, key).map_err(format_error)
                }
            } else {
                Err(format_error(format!("`{key}` is not an integer")))
            }
        }
        Value::String(value) => {
            let parsed = value
                .parse::<usize>()
                .map_err(|_| format_error(format!("`{key}` string is not an integer")))?;
            if parsed <= BusId::MAX.0 {
                Ok(parsed)
            } else {
                Err(format_error(format!("`{key}` integer is too large")))
            }
        }
        _ => Err(format_error(format!("`{key}` is not an integer"))),
    }
}

fn has_nonempty(obj: &Map<String, Value>, key: &str) -> bool {
    obj.get(key).is_some_and(value_nonempty)
}

fn value_nonempty(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|value| value != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(values) => !values.is_empty(),
        Value::Object(values) => !values.is_empty(),
    }
}

fn num_not_default(obj: &Map<String, Value>, key: &str, default: f64) -> bool {
    obj.get(key)
        .and_then(|value| value_to_f64(value, key).ok())
        .is_some_and(|value| (value - default).abs() > EPS)
}

fn bool_not_default(obj: &Map<String, Value>, key: &str, default: bool) -> bool {
    obj.get(key)
        .and_then(|value| match value {
            Value::Bool(value) => Some(*value),
            Value::Number(number) => number.as_f64().map(|value| value != 0.0),
            _ => None,
        })
        .is_some_and(|value| value != default)
}

fn string_not_default(obj: &Map<String, Value>, key: &str, default: &str) -> bool {
    obj.get(key)
        .and_then(Value::as_str)
        .is_some_and(|value| value != default)
}

#[cfg(test)]
mod tests {
    fn parse_surge_json(content: &str) -> Result<BalancedNetwork> {
        let mut warnings = Diagnostics::new();
        parse_surge_source(content, None, &mut warnings)
    }

    use super::*;

    #[test]
    fn float_index_beyond_the_id_ceiling_is_rejected() {
        // 1e20 backs into the f64 branch (too large for as_u64) and would
        // saturate under `as usize`; the shared range policy refuses it with
        // the column name.
        let err = value_to_usize(&serde_json::json!(1e20), "from_bus").unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("`from_bus`") && text.contains("outside the id range"),
            "got: {err}"
        );
        assert_eq!(
            value_to_usize(&serde_json::json!(3.0), "from_bus").unwrap(),
            3
        );
    }

    #[test]
    fn rejects_bad_wrapper() {
        let err = parse_surge_json(
            r#"{"format":"surge-json","schema_version":"9","meta":{},"network":{}}"#,
        )
        .unwrap_err();
        assert!(matches!(err, Error::FormatRead { .. }));
    }

    #[test]
    fn bus_type_mapping() {
        assert_eq!(read_bus_type("PQ").unwrap(), BusType::Pq);
        assert_eq!(read_bus_type("PV").unwrap(), BusType::Pv);
        assert_eq!(read_bus_type("Slack").unwrap(), BusType::Ref);
        assert_eq!(read_bus_type("Isolated").unwrap(), BusType::Isolated);
    }

    #[test]
    fn cost_mapping() {
        let cost = read_cost(&serde_json::json!({
            "Polynomial": {"coeffs": [1.0, 2.0, 3.0], "startup": 4.0, "shutdown": 5.0}
        }))
        .unwrap();
        assert_eq!(cost.model, 2);
        assert_eq!(cost.coeffs, vec![1.0, 2.0, 3.0]);

        let cost = read_cost(&serde_json::json!({
            "PiecewiseLinear": {"points": [[0.0, 0.0], [10.0, 20.0]]}
        }))
        .unwrap();
        assert_eq!(cost.model, 1);
        assert_eq!(cost.coeffs, vec![0.0, 0.0, 10.0, 20.0]);
    }

    #[test]
    fn branch_tap_convention() {
        let branch = read_branch(
            &serde_json::json!({
                "from_bus": 1,
                "to_bus": 2,
                "branch_type": "Line",
                "tap": 1.0
            }),
            false,
        )
        .unwrap();
        assert!(branch.tap.abs() < EPS);

        let branch = read_branch(
            &serde_json::json!({
                "from_bus": 1,
                "to_bus": 2,
                "branch_type": "Line",
                "tap": 1.0,
                "phase_shift_rad": 0.1
            }),
            false,
        )
        .unwrap();
        assert!(branch.tap.abs() < EPS);
        assert!((branch.shift - 0.1 * normalize::RAD_TO_DEG).abs() < EPS);

        let branch = read_branch(
            &serde_json::json!({
                "from_bus": 1,
                "to_bus": 2,
                "branch_type": "Transformer",
                "tap": 1.0
            }),
            false,
        )
        .unwrap();
        assert!((branch.tap - 1.0).abs() < EPS);
    }

    #[test]
    fn preserves_branch_terminal_charging() {
        let branch = read_branch(
            &serde_json::json!({
                "from_bus": 1,
                "to_bus": 2,
                "g_shunt_from": 0.1,
                "b_shunt_from": 0.2,
                "g_shunt_to": 0.3,
                "b_shunt_to": 0.4
            }),
            false,
        )
        .unwrap();
        let charging = branch.charging.unwrap();
        assert!((charging.g_fr - 0.1).abs() < EPS);
        assert!((charging.b_fr - 0.2).abs() < EPS);
        assert!((charging.g_to - 0.3).abs() < EPS);
        assert!((charging.b_to - 0.4).abs() < EPS);
    }

    #[test]
    fn three_winding_transformer_identity_skips_empty_name_and_uid() {
        assert_eq!(
            three_winding_transformer_identity(Some(""), Some(""), 1),
            "transformer 1"
        );
        assert_eq!(
            three_winding_transformer_identity(None, Some(""), 2),
            "transformer 2"
        );
        assert_eq!(
            three_winding_transformer_identity(Some(""), Some("UID-3W"), 3),
            "UID-3W"
        );
    }

    #[test]
    fn reports_each_dropped_three_winding_transformer() {
        let source = powerio_core::Source::from_memory(
            "case3_3w_v33.raw",
            include_bytes!("../../../tests/data/psse/case3_3w_v33.raw").to_vec(),
        )
        .unwrap();
        let module = super::super::parse(source).unwrap();
        assert_eq!(module.value().transformers_3w().len(), 1);

        let emitted = write_surge_json(module.value());
        let diagnostics = emitted.render_diagnostics();
        assert!(
            diagnostics.iter().any(|line| {
                line.contains("EMIT.SURGE.RECORD_DROPPED")
                    && line.contains("T3W")
                    && line.contains("buses 1, 2, 3")
            }),
            "expected a record-loss diagnostic naming the dropped transformer, got {diagnostics:?}"
        );
    }

    #[test]
    fn rejects_nonfinite_numeric_strings() {
        let err = parse_surge_json(
            r#"{
              "format": "surge-json",
              "schema_version": "0.1.0",
              "meta": {},
              "network": {
                "buses": [
                  {"number": 1, "voltage_angle_rad": "NaN"}
                ]
              }
            }"#,
        )
        .unwrap_err();
        assert!(matches!(err, Error::FormatRead { .. }));
    }
}

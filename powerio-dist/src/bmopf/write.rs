//! [`MulticonductorNetwork`] into strict BMOPF JSON.
//!
//! Output is schema valid wherever the schema permits the data.
//!
//! Numbers serialize through serde_json (shortest round trip form).
//! Nonfinite values cannot appear in JSON; they emit as 0 with a warning
//! naming the element and field.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use serde_json::{Map, Value, json};

use super::profile;
use super::validate::strictly_positive;
use crate::convert::TextEmission;
use crate::diagnostics::codes as C;
use crate::diagnostics::{Diagnostic, DiagnosticInfo};
use crate::model::{
    ActivePowerReference, ActivePowerUnit, ConductorMatrix, Configuration, ControlVoltageReference,
    DistControlProfile, DistGenerator, DistIbr, DistLoadVoltageModel, DistTransformer, DistWinding,
    DistWindingConn, Extras, MulticonductorNetwork, ReactivePowerReference, ReactivePowerUnit,
    VoltVarControl, VoltWattControl, VoltageSource, open_delta_connection, open_delta_pairable,
    pair_keys, winding_phase_pair,
};

/// Untyped classes that belong to the BMOPF ecosystem. The schema declares
/// all but `capacitor` at the top level; [`Writer::raw_table_at_top_level`]
/// answers which, and the rest re-emit under the free-form `extras` object.
const RAW_BMOPF_EXTRAS_TABLES: &[&str] = &[
    "ibr",
    "control_profile",
    "dc_bus",
    "dc_branch",
    "dc_grounding",
    "dc_load",
    "dc_source",
    "time_series",
    // An OpenDSS capacitor the dss reader could not type (a nonpositive
    // phase count) stays an untyped object. The typed `capacitor` table is
    // strict, so the raw properties cannot go there; they re-emit under
    // `extras`, which the schema leaves free-form.
    "capacitor",
];

/// The reader's verbatim stash of a source document's own `extras` object.
const BMOPF_EXTRAS_STASH: &str = "bmopf_extras";

/// The reader's verbatim stash of a source document's `meta` object.
const BMOPF_META_STASH: &str = "bmopf_meta";

/// The reader's verbatim stash of a source document's `terminal_conventions`.
const BMOPF_TERMINAL_CONVENTIONS_STASH: &str = "bmopf_terminal_conventions";

const IBR_EXTRA_FIELDS: &[&str] = &[
    "dc_link_coupled",
    "p_dc_min",
    "p_dc_max",
    "dc_bus",
    "dc_terminal_map",
    "dc_control",
    "dc_v_set",
    "dc_p_ref",
    "dc_droop",
    "dc_deadband",
    "r_filter",
    "x_filter",
    "b_filter_shunt",
    "grid_forming",
    "v_ref_internal",
    "cost",
    "energy_cost_rate",
    "time_series",
];

const BMOPF_DELTA_ROLLS_EXTRA: &str = "bmopf_delta_rolls";

/// Upper bound on the model-driven dimensions this writer expands
/// quadratically: the winding count feeding the `x_sc` pair table and the
/// conductor count an absent matrix is materialized at as zeros. The BMOPF
/// and DSS readers cap the same quantities at 64 on their way in, but callers
/// can construct a `MulticonductorNetwork` without those caps, and a
/// linear-size model could otherwise demand O(n²) memory here. No physical
/// element comes near this bound.
const MAX_DIM: usize = 64;

const TRANSFORMER_NO_LOAD_ALLOWED_EXTRAS: [&str; 8] = [
    "bmopf_power_base",
    "bmopf_winding_metadata",
    "g_no_load",
    "b_no_load",
    "no_load_shunt",
    "%noloadloss",
    "%imag",
    BMOPF_DELTA_ROLLS_EXTRA,
];
/// The BMOPFTools schema extension fields the regulator subtypes carry
/// beyond the shared transformer shape; read into extras verbatim and
/// re-emitted verbatim.
const REGULATOR_EXTENSION_EXTRAS: [&str; 5] = [
    "tap_ratio_min",
    "tap_ratio_max",
    "regulator_type",
    "i_max_from",
    "i_max_to",
];

/// The stated regulator ohm fields a BMOPF read stashes verbatim so a round
/// trip reproduces exactly the fields the source stated.
const REGULATOR_STATED_OHMS: [&str; 4] = [
    "r_series_from",
    "r_series_to",
    "x_series_from",
    "x_series_to",
];

const TRANSFORMER_TWO_WINDING_ALLOWED_EXTRAS: [&str; 19] = [
    "tap_min",
    "tap_max",
    "mintap",
    "maxtap",
    "numtaps",
    "pmd_tm_set",
    "pmd_tm_lb",
    "pmd_tm_ub",
    "pmd_tm_fix",
    "pmd_tm_step",
    "g_no_load",
    "b_no_load",
    "no_load_shunt",
    "r_neutral_from",
    "x_neutral_from",
    "r_neutral_to",
    "x_neutral_to",
    "%noloadloss",
    "%imag",
];

/// The regulator subtypes keep both the shared allowed extras and the
/// extension fields.
fn regulator_allowed_extras() -> Vec<&'static str> {
    TRANSFORMER_TWO_WINDING_ALLOWED_EXTRAS
        .iter()
        .chain(REGULATOR_EXTENSION_EXTRAS.iter())
        .chain(REGULATOR_STATED_OHMS.iter())
        .chain(["bmopf_open_delta"].iter())
        .copied()
        .collect()
}

/// Options for BMOPF JSON output. PowerIO writes one BMOPF, so there is
/// nothing to choose yet; the type is `#[non_exhaustive]` so options can be
/// added without breaking callers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct BmopfEmitOptions {}

/// Emits the strict BMOPF document. Every field the schema cannot carry
/// is reported in the warnings. [The module docs](crate::bmopf) state when
/// the emitted `terminal_conventions` block stops being valid.
///
/// # Panics
///
/// Never in practice: the document is maps, strings, and finite numbers,
/// which always serialize.
#[cfg(test)]
pub(crate) fn emit_bmopf_json_text(net: &MulticonductorNetwork) -> TextEmission {
    emit_bmopf_json_text_with_options(net, BmopfEmitOptions::default()).unwrap()
}

/// Emits BMOPF JSON with explicit options.
///
/// # Panics
///
/// Never in practice: the document is maps, strings, and finite numbers,
/// which always serialize.
pub(crate) fn emit_bmopf_json_text_with_options(
    net: &MulticonductorNetwork,
    BmopfEmitOptions {}: BmopfEmitOptions,
) -> Result<TextEmission, powerio_core::Error> {
    let mut w = Writer {
        warnings: crate::diagnostics::Diagnostics::new(),
        dropped_extras: BTreeMap::new(),
        time_series_profiles: BTreeMap::new(),
        geometry_embedded: false,
    };
    let projected = split_open_delta_loads(net, &mut w)?;
    let doc = w.document(projected.as_ref().unwrap_or(net));
    w.flush_dropped_extras();
    Ok(TextEmission::new(
        serde_json::to_string_pretty(&doc).expect("maps and finite numbers") + "\n",
        Vec::new(),
        w.warnings,
    ))
}

/// A BMOPF DELTA with three terminals always closes the ring. A pair of
/// SINGLE_PHASE loads also permits an explicit earth return on the last coil.
/// Preserve the original identity for coil 1 and report the other identity.
fn split_open_delta_loads(
    net: &MulticonductorNetwork,
    writer: &mut Writer,
) -> Result<Option<MulticonductorNetwork>, powerio_core::Error> {
    let open = |load: &crate::DistLoad| {
        load.configuration == Configuration::Delta
            && load.terminal_map.len() == 3
            && (load.p_nom.len() == 2 || load.q_nom.len() == 2)
    };
    if !net.loads().iter().any(open) {
        return Ok(None);
    }
    let mut names: BTreeSet<_> = net
        .loads()
        .iter()
        .map(|load| load.name.to_lowercase())
        .collect();
    let mut projected = net.clone();
    let mut additional = Vec::new();
    for load in projected.loads_mut().iter_mut().filter(|load| open(load)) {
        let invalid = |reason: String| {
            powerio_core::Error::new(
                &C::EMIT_BMOPF_OPEN_DELTA_INVALID,
                format!("load {}: {reason}", load.name),
            )
        };
        let branches =
            crate::resolve_load_branches(net, load).map_err(|error| invalid(error.to_string()))?;
        crate::load_branch::validate_voltage_arrays(load).map_err(invalid)?;
        let mut second = format!("{}__coil2", load.name);
        let mut suffix = 2;
        while !names.insert(second.to_lowercase()) {
            second = format!("{}__coil2_{suffix}", load.name);
            suffix += 1;
        }
        let coil = |index: usize| {
            let mut part = load.clone();
            let branch = &branches[index];
            part.configuration = Configuration::SinglePhase;
            part.terminal_map = vec![
                branch.id.from_terminal().to_owned(),
                branch
                    .id
                    .to_terminal()
                    .expect("each delta coil has two ends")
                    .to_owned(),
            ];
            part.p_nom = vec![load.p_nom[index]];
            part.q_nom = vec![load.q_nom[index]];
            part.voltage_model = crate::load_branch::phase_model(&load.voltage_model, index);
            part
        };
        let mut other = coil(1);
        other.name = second;
        writer.warn(&C::EMIT_BMOPF_OPEN_DELTA_LOAD, format!(
            "load {} has two adjacent coils. BMOPF single-phase loads {} and {} preserve their order",
            load.name, load.name, other.name
        ));
        additional.push(other);
        *load = coil(0);
    }
    projected.loads_mut().extend(additional);
    Ok(Some(projected))
}

struct Writer {
    warnings: crate::diagnostics::Diagnostics,
    /// Passthrough extras with no schema slot, keyed by field name with the
    /// elements that carried them, flushed as one aggregated finding per
    /// field: on a real feeder one warning per field per element buried
    /// every finding a consumer would act on (#377).
    dropped_extras: BTreeMap<String, Vec<String>>,
    /// Normalized, schema-compatible profiles prepared once for this emission.
    time_series_profiles: BTreeMap<String, (Value, Option<Value>)>,
    /// Whether a bus or line of this emission carries a typed `geo` field, so
    /// `meta.crs` (and, when the schema cannot name the space, the
    /// `extras.powerio_geo` record) must describe its coordinate system.
    geometry_embedded: bool,
}

impl Writer {
    fn prepare_time_series_profiles(&mut self, net: &MulticonductorNetwork) {
        // Retained PMD provenance also survives canonical values whose source
        // format hint was cleared. MATHEMATICAL/unknown PMD profiles have no
        // supported ENGINEERING hour-axis interpretation here.
        let engineering_marker = net
            .extras()
            .get("pmd_data_model")
            .and_then(Value::as_str)
            .is_some_and(|model| model.eq_ignore_ascii_case("ENGINEERING"));
        let is_pmd = *net.source_format() == Some(crate::model::DistSourceFormat::PmdJson)
            || engineering_marker;
        let foreign_pmd = *net.source_format() == Some(crate::model::DistSourceFormat::PmdMathJson)
            || net.extras().contains_key("pmd_math_top_level")
            || net.extras().contains_key("pmd_data_model") && !is_pmd;
        self.time_series_profiles = net
            .untyped_objects()
            .iter()
            .filter(|object| object.class == "time_series" && !foreign_pmd)
            .filter_map(|object| {
                let mut unplaced = Vec::new();
                raw_bmopf_value(object, &mut unplaced)
                    .filter(|_| unplaced.is_empty())
                    .and_then(|value| normalized_bmopf_time_series_for_source(&value, is_pmd))
                    .map(|normalized| (object.name.clone(), normalized))
            })
            .collect();

        // Only load p/q references are activated by this writer. Compare each
        // referenced profile once; BMOPF cannot resample different step axes.
        let referenced: BTreeSet<&str> = net
            .loads()
            .iter()
            .filter_map(|load| load.extras.get("time_series").and_then(Value::as_object))
            .flat_map(|refs| refs.iter())
            .filter(|(field, _)| matches!(field.as_str(), "pd_nom" | "p_nom" | "qd_nom" | "q_nom"))
            .filter_map(|(_, value)| value.as_str())
            .filter(|name| self.time_series_profiles.contains_key(*name))
            .collect();
        let incompatible_steps = {
            let mut profiles = referenced
                .iter()
                .filter_map(|name| self.time_series_profiles.get(*name));
            profiles.next().is_some_and(|(first, _)| {
                profiles.any(|(other, _)| !bmopf_profiles_share_steps(first, other))
            })
        };
        if incompatible_steps {
            self.warn(
                &C::EMIT_BMOPF_RETAINED_SOURCE_ONLY,
                "referenced time_series profiles have different step counts or time axes; \
                 retained under extras.time_series with inactive load references",
            );
            self.time_series_profiles
                .retain(|name, _| !referenced.contains(name.as_str()));
        }
    }

    // A DSS name is unique within its class. Two source classes can
    // share a BMOPF table and a generated coil can match a real unit.
    // Reserve all declared names before assigning any suffix. Keep the
    // next unused suffix per stem so repeated names take one scan in all.
    fn distinct_row<'a>(
        &mut self,
        names: &mut Option<BTreeMap<String, usize>>,
        declared: impl Iterator<Item = &'a str>,
        table: &str,
        candidate: &str,
    ) -> String {
        let reserved =
            names.get_or_insert_with(|| declared.map(|id| (id.to_lowercase(), 2)).collect());
        let key = candidate.to_lowercase();
        let Some(&start) = reserved.get(&key) else {
            reserved.insert(key, 2);
            return candidate.to_owned();
        };
        let mut next = start;
        let name = loop {
            let name = format!("{candidate}__{next}");
            next += 1;
            if let std::collections::btree_map::Entry::Vacant(slot) =
                reserved.entry(name.to_lowercase())
            {
                slot.insert(2);
                break name;
            }
        };
        reserved.insert(key, next);
        self.warn(
            &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
            format!(
                "{table} {candidate} emitted as {name} to preserve both records with the same name"
            ),
        );
        name
    }

    fn warn(&mut self, info: &'static DiagnosticInfo, msg: impl Into<String>) {
        self.warnings.push(info, msg);
    }

    fn diagnostic(
        &mut self,
        code: &'static DiagnosticInfo,
        element_path: impl Into<String>,
        message: impl Into<String>,
        details: Map<String, Value>,
    ) {
        let mut diagnostic = Diagnostic::of(code, message)
            .with_details(details)
            .expect("writer-built details stay within the record bounds");
        crate::diagnostics::attach_target(&mut diagnostic, element_path.into());
        self.warnings.record(diagnostic);
    }

    fn transformer_diagnostic(
        &mut self,
        t: &DistTransformer,
        code: &'static DiagnosticInfo,
        message: impl Into<String>,
        mut details: Map<String, Value>,
    ) {
        details.insert("transformer".into(), json!(&t.name));
        self.diagnostic(code, format!("transformer {}", t.name), message, details);
    }

    /// Finite number guard (the jnum pattern): JSON has no Inf/NaN.
    fn num(&mut self, v: f64, what: &str) -> Value {
        if v.is_finite() {
            json!(v)
        } else {
            self.warn(
                &C::EMIT_BMOPF_VALUE_DEFAULTED,
                format!("{what}: nonfinite value emitted as 0"),
            );
            json!(0.0)
        }
    }

    fn nums(&mut self, vs: &[f64], what: &str) -> Value {
        Value::Array(vs.iter().map(|&v| self.num(v, what)).collect())
    }

    /// A rating/bound array. PMD spells an unbounded phase as JSON null,
    /// which restores as ±Inf; BMOPF has no unbounded spelling, and the
    /// `num` zero fallback would turn "no limit" into a zero limit. Drop
    /// the whole field with a warning instead.
    /// BMOPF semantic rules on bus bounds: `vng_max` and `vpn_*` need a
    /// neutral terminal, `vpp_*` two phases, and the sequence bounds exactly
    /// three. A bound the bus cannot carry is dropped and reported rather
    /// than written into a document that would not conform.
    fn drop_bounds_the_bus_cannot_carry(
        &mut self,
        b: &crate::model::DistBus,
        o: &mut Map<String, Value>,
        conventions: Option<&Value>,
    ) {
        let phases = b.phase_indices(conventions).len();
        // The one terminal classification: an earth `0` is not a neutral.
        let neutral = !b.neutral_indices(conventions).is_empty();
        let mut rules: Vec<(&str, bool, &str)> = Vec::new();
        for key in ["vng_max", "vpn_min", "vpn_max"] {
            rules.push((key, neutral, "needs a neutral terminal"));
        }
        for key in ["vpp_min", "vpp_max"] {
            rules.push((key, phases >= 2, "needs at least two phase terminals"));
        }
        for key in ["vpos_min", "vpos_max", "vneg_max", "vzero_max"] {
            rules.push((key, phases == 3, "needs exactly three phase terminals"));
        }
        for (key, allowed, why) in rules {
            if !allowed && o.remove(key).is_some() {
                self.warn(
                    &C::EMIT_BMOPF_FIELD_DROPPED,
                    format!(
                        "bus {}: {key} {why} under the BMOPF semantic rules; dropped",
                        b.id
                    ),
                );
            }
        }
    }

    /// Whether a limit array has one entry per conductor, as the schema
    /// states line and linecode `s_max`. Any other length is dropped and
    /// reported rather than padded: a missing conductor's limit is unknown.
    fn per_conductor(&mut self, vs: &[f64], conductors: usize, what: &str) -> bool {
        if vs.len() == conductors {
            return true;
        }
        self.warn(
            &C::EMIT_BMOPF_FIELD_DROPPED,
            format!(
                "{what}: {} entries for {conductors} conductors; the BMOPF schema states one \
                 per conductor, and the missing limits are unknown; field dropped",
                vs.len()
            ),
        );
        false
    }

    fn bounds(&mut self, vs: &[f64], what: &str) -> Option<Value> {
        if vs.iter().all(|v| v.is_finite()) {
            Some(json!(vs))
        } else {
            self.warn(
                &C::EMIT_BMOPF_FIELD_DROPPED,
                format!(
                    "{what}: nonfinite entries (an unbounded phase) have no BMOPF spelling; \
                 field dropped"
                ),
            );
            None
        }
    }

    fn extras_dropped(&mut self, extras: &crate::model::Extras, what: &str) {
        for key in extras.keys() {
            // `bmopf_subtype` is reader bookkeeping; `conn` marks a delta shunt
            // whose geometry already lives in the off diagonal B matrix, so it
            // is preserved, not dropped.
            if key == "bmopf_subtype" || key == "conn" {
                continue;
            }
            self.dropped_extras
                .entry(key.clone())
                .or_default()
                .push(what.to_owned());
        }
    }

    /// The elements a details list names before it collapses to a count: the
    /// record stays attributable without one details value growing with the
    /// case.
    const DROPPED_ELEMENT_LIST_CAP: usize = 100;

    /// One aggregated finding per dropped field name, carrying the count and
    /// the element list in details and, for a single element, the target.
    fn flush_dropped_extras(&mut self) {
        for (key, elements) in std::mem::take(&mut self.dropped_extras) {
            let count = elements.len();
            let mut details = Map::new();
            details.insert("field".into(), json!(key));
            details.insert("count".into(), json!(count));
            details.insert(
                "elements".into(),
                json!(elements[..count.min(Self::DROPPED_ELEMENT_LIST_CAP)]),
            );
            if count > Self::DROPPED_ELEMENT_LIST_CAP {
                details.insert("elements_truncated".into(), json!(true));
            }
            let message = if count == 1 {
                format!(
                    "{}: `{key}` has no place in the BMOPF schema; dropped from the output",
                    elements[0]
                )
            } else {
                format!("`{key}` has no place in the BMOPF schema; dropped from {count} elements")
            };
            let mut diagnostic = Diagnostic::of(&C::EMIT_BMOPF_FIELD_DROPPED, message)
                .with_details(details)
                .expect("writer-built details stay within the record bounds");
            if count == 1 {
                crate::diagnostics::attach_target(&mut diagnostic, elements[0].clone());
            }
            self.warnings.record(diagnostic);
        }
    }

    /// Provenance + schema-vintage self-identification (the BMOPF `meta` object):
    /// "generated by powerio vX, targeting BMOPF schema vintage Y." The writer
    /// owns `schema_version`, `frequency`, and `case_study_generator`, and
    /// drops the earlier `$schema` key, which the current schema removed; every other
    /// schema `meta` field of a BMOPF source (title, authors, license, ...)
    /// folds back from the reader's stash, so a round trip keeps the case
    /// provenance. Deterministic and round-trip stable — no generated
    /// timestamp, and nothing that depends on the immediate source format
    /// (which a round trip would change) — so canonical output is idempotent.
    /// `meta.schema_version` is the document's one version identifier; the
    /// schema's `$id`, where the exact bytes were retrieved from, and their
    /// digest are the provenance record's job.
    fn meta(&mut self, net: &MulticonductorNetwork) -> Value {
        let mut m = Map::new();
        m.insert("schema_version".into(), json!(profile::release()));
        // The schema requires a strictly positive frequency.
        let frequency = net.base_frequency();
        if frequency.is_finite() && frequency > 0.0 {
            m.insert("frequency".into(), json!(frequency));
        } else {
            self.warn(
                &C::EMIT_BMOPF_FIELD_DROPPED,
                format!(
                    "meta frequency {frequency} is not a positive finite frequency, which the \
                     BMOPF schema requires; dropped"
                ),
            );
        }
        m.insert(
            "case_study_generator".into(),
            json!({"tool": "powerio", "version": env!("CARGO_PKG_VERSION")}),
        );
        if let Some(Value::Object(stash)) = net.extras().get(BMOPF_META_STASH) {
            for (key, value) in stash {
                match key.as_str() {
                    // Writer-owned: this document is powerio's emission, at
                    // the model's frequency, against the version above. A
                    // source `schema_version` names the version that document
                    // was written against, not this one, and `crs` is stated
                    // from the network's geometry by `geometry`.
                    "$schema" | "schema_version" | "frequency" | "case_study_generator" | "crs" => {
                    }
                    "title" | "description" | "license" | "authors" | "data_sources"
                    | "created" | "modified" | "provenance" | "version" => {
                        m.insert(key.clone(), value.clone());
                    }
                    other => self.warn(
                        &C::EMIT_BMOPF_FIELD_DROPPED,
                        format!("meta `{other}` has no slot in the BMOPF schema; dropped"),
                    ),
                }
            }
        }
        proposal_provenance(&mut m);
        Value::Object(m)
    }

    fn document(&mut self, net: &MulticonductorNetwork) -> Value {
        self.prepare_time_series_profiles(net);
        let mut doc = Map::new();
        if let Some(name) = &net.name() {
            doc.insert("name".into(), json!(name));
        }
        let meta = self.meta(net);
        doc.insert("meta".into(), meta);
        if let Some(Value::Object(tc)) = net.extras().get(BMOPF_TERMINAL_CONVENTIONS_STASH) {
            doc.insert("terminal_conventions".into(), Value::Object(tc.clone()));
        } else if let Some(tc) = authored_terminal_conventions(net) {
            doc.insert("terminal_conventions".into(), tc);
        }
        self.buses(net, &mut doc);
        self.line_codes(net, &mut doc);

        self.branches(net, &mut doc);
        self.injections(net, &mut doc);
        self.capacitors(net, &mut doc);

        let transformers = self.transformers(net);
        if !transformers.is_empty() {
            doc.insert("transformer".into(), Value::Object(transformers));
        }

        let mut extras = Map::new();
        if let Some(Value::Object(stash)) = net.extras().get(BMOPF_EXTRAS_STASH) {
            extras.extend(stash.clone());
        }
        self.control_profiles(net, &mut doc);
        self.ibrs(net, &mut doc);
        self.untyped_bmopf_tables(net, &mut doc, &mut extras);
        rename_cost_fields(&mut doc);
        self.enforce_positive_values(&mut doc);
        self.component_geometry(net, &mut doc);
        self.geometry(net, &mut doc, &mut extras);
        if !extras.is_empty() {
            doc.insert("extras".into(), Value::Object(extras));
        }
        self.warn_unemitted_untyped(net);
        Value::Object(doc)
    }

    /// The schema requires ratings, nominal voltages, taps and ratios to be
    /// strictly positive. A value outside that is dropped and reported rather
    /// than written: an optional field leaves the record, and a record whose
    /// required rating or nominal voltage is not positive is dropped whole,
    /// since it cannot be stated validly without it.
    fn enforce_positive_values(&mut self, doc: &mut Map<String, Value>) {
        let drop_fields = |o: &mut Map<String, Value>, keys: &[&str], what: &str, w: &mut Self| {
            for key in keys {
                if o.get(*key).is_some_and(|v| !strictly_positive(v)) {
                    let value = o.remove(*key).unwrap_or(Value::Null);
                    w.warn(
                        &C::EMIT_BMOPF_FIELD_DROPPED,
                        format!(
                            "{what}: {key} {value} is not strictly positive, which the BMOPF \
                             schema requires; dropped"
                        ),
                    );
                }
            }
        };
        let mut drop_records = Vec::new();
        if let Some(Value::Object(subtypes)) = doc.get_mut("transformer") {
            for (subtype, table) in subtypes.iter_mut() {
                let (required, optional): (&[&str], &[&str]) = match subtype.as_str() {
                    "single_phase" | "center_tap" | "wye_delta" | "delta_wye" => (
                        &["s_rating", "v_nom_from", "v_nom_to"],
                        &["tap_ratio", "tap_ratio_min", "tap_ratio_max"],
                    ),
                    "single_phase_autotransformer" | "open_delta_regulator" => (
                        &[],
                        &[
                            "s_rating",
                            "voltage_ratio",
                            "voltage_ratio_min",
                            "voltage_ratio_max",
                        ],
                    ),
                    "n_winding" => (&["s_rating"], &[]),
                    _ => continue,
                };
                let Value::Object(table) = table else {
                    continue;
                };
                for (name, record) in table.iter_mut() {
                    let Value::Object(o) = record else { continue };
                    let what = format!("transformer {name}");
                    drop_fields(o, optional, &what, self);
                    let mut invalid = required
                        .iter()
                        .find(|key| o.get(**key).is_some_and(|v| !strictly_positive(v)))
                        .map(|key| (*key).to_owned());
                    if let Some(Value::Array(windings)) = o.get_mut("windings") {
                        for (idx, winding) in windings.iter_mut().enumerate() {
                            let Value::Object(w) = winding else { continue };
                            let what = format!("transformer {name} winding {idx}");
                            drop_fields(
                                w,
                                &["s_rating", "tap_ratio", "tap_ratio_min", "tap_ratio_max"],
                                &what,
                                self,
                            );
                            if w.get("v_nom").is_some_and(|v| !strictly_positive(v)) {
                                invalid.get_or_insert_with(|| format!("winding {idx} v_nom"));
                            }
                        }
                    }
                    if let Some(key) = invalid {
                        drop_records.push((subtype.clone(), name.clone(), key));
                    }
                }
            }
            for (subtype, name, key) in drop_records.drain(..) {
                if let Some(Value::Object(table)) = subtypes.get_mut(&subtype) {
                    table.remove(&name);
                }
                self.warn(
                    &C::EMIT_BMOPF_RECORD_DROPPED,
                    format!(
                        "transformer {name}: {key} is not strictly positive, which the BMOPF \
                         schema requires; the {subtype} record is dropped from the output"
                    ),
                );
            }
            subtypes.retain(|_, table| table.as_object().is_none_or(|t| !t.is_empty()));
        }
        self.drop_nonpositive_capacitors(doc);
    }

    /// A capacitor's `v_nom` is required and strictly positive in the
    /// schema; a capacitor without a positive one is dropped and reported.
    fn drop_nonpositive_capacitors(&mut self, doc: &mut Map<String, Value>) {
        if let Some(Value::Object(capacitors)) = doc.get_mut("capacitor") {
            let invalid: Vec<String> = capacitors
                .iter()
                .filter(|(_, c)| c.get("v_nom").is_some_and(|v| !strictly_positive(v)))
                .map(|(name, _)| name.clone())
                .collect();
            for name in invalid {
                capacitors.remove(&name);
                self.warn(
                    &C::EMIT_BMOPF_RECORD_DROPPED,
                    format!(
                        "capacitor {name}: v_nom is not strictly positive, which the BMOPF schema \
                         requires; dropped from the output"
                    ),
                );
            }
        }
    }

    /// The component locations as the `geo` Point of the element each one
    /// attaches to: a voltage source, load, generator, IBR, shunt, capacitor,
    /// switch or transformer. A component location is geographic degrees, so
    /// it is written only into a document whose geometry is WGS84 (no
    /// `meta.crs`), with both axes stated and a WGS84 datum or none. The rest,
    /// bus and line points included (their `geo` slots carry the bus location
    /// and the line route), are reported as dropped. BMOPF `geo` has no datum
    /// or origin of its own, so a point stating no datum, or an origin other
    /// than the source data, reads back as WGS84 source coordinates, which is
    /// reported too.
    fn component_geometry(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        let locations = net.component_locations();
        if locations.is_empty() {
            return;
        }
        let document_wgs84 = !self.geometry_embedded
            || matches!(
                &super::geo::meta_or_default(net).space,
                crate::geo::CoordinateSpace::Geographic { crs }
                    if crs.as_deref().is_none_or(super::geo::is_wgs84)
            );
        let (mut dropped, mut restated) = (0usize, 0usize);
        for location in locations {
            let point = &location.point;
            let (Some(latitude), Some(longitude)) = (point.latitude, point.longitude) else {
                dropped += 1;
                continue;
            };
            if !document_wgs84
                || point
                    .datum
                    .as_deref()
                    .is_some_and(|d| !super::geo::is_wgs84(d))
            {
                dropped += 1;
                continue;
            }
            let Some(element) = super::geo::component_element(doc, location.target, &location.name)
            else {
                dropped += 1;
                continue;
            };
            element.insert("geo".into(), super::geo::lon_lat_point(longitude, latitude));
            if point.datum.is_none()
                || !matches!(
                    location.kind,
                    None | Some(crate::geo::DistCoordsKind::Source)
                )
            {
                restated += 1;
            }
        }
        if dropped > 0 {
            self.warn(
                &C::EMIT_DIST_COMPONENT_COORDINATES_DROPPED,
                format!(
                    "{dropped} component point(s) dropped: BMOPF carries a component point as \
                     the WGS84 `geo` Point of a located element, and these state a partial axis \
                     or another datum, sit in a projected document, or attach to a bus, line or \
                     element this document does not write under that name"
                ),
            );
        }
        if restated > 0 {
            self.warn(
                &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                format!(
                    "{restated} component point(s) written as `geo` read back as WGS84 source \
                     coordinates: they state no datum, or an origin other than the source data, \
                     which BMOPF `geo` cannot carry"
                ),
            );
        }
    }

    /// The document level geometry record. The geometry travels in the
    /// typed `bus.*.geo` and `line.*.geo` slots the element writers filled,
    /// and `meta.crs` names their coordinate system (absent means WGS84); a
    /// space the schema cannot name, or coordinates not from the source data,
    /// are also recorded as `extras.powerio_geo` so a read gets the same
    /// metadata back.
    fn geometry(
        &mut self,
        net: &MulticonductorNetwork,
        doc: &mut Map<String, Value>,
        extras: &mut Map<String, Value>,
    ) {
        if !self.geometry_embedded {
            return;
        }
        let meta = super::geo::meta_or_default(net);
        if let Some(crs) = super::geo::declared_crs(&meta)
            && let Some(Value::Object(m)) = doc.get_mut("meta")
        {
            m.insert("crs".into(), json!(crs));
        }
        if super::geo::needs_declared_meta(&meta) {
            extras.insert("powerio_geo".into(), json!(meta));
        }
    }

    fn buses(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        let mut buses = Map::new();
        for b in net.buses() {
            let mut o = Map::new();
            o.insert("terminal_names".into(), json!(b.terminals));
            if !b.grounded.is_empty() {
                o.insert("perfectly_grounded_terminals".into(), json!(b.grounded));
            }
            // Phase to ground bounds: `vpg_min`/`vpg_max` since the revised draft;
            // The schema rejects the first draft's spelling `v_*`.
            for (key, scalar, phases) in [
                ("vpg_min", b.v_min, &b.v_min_phase),
                ("vpg_max", b.v_max, &b.v_max_phase),
            ] {
                if let Some(v) = scalar {
                    o.insert(
                        key.into(),
                        Value::Array(vec![
                            self.num(v, key);
                            b.phase_indices(doc.get("terminal_conventions")).len()
                        ]),
                    );
                } else if let Some(values) = phases {
                    o.insert(key.into(), self.nums(values, key));
                }
            }
            for (key, bound) in [
                ("vpn_min", &b.vpn_min),
                ("vpn_max", &b.vpn_max),
                ("vpp_min", &b.vpp_min),
                ("vpp_max", &b.vpp_max),
            ] {
                if let Some(v) = bound {
                    o.insert(key.into(), self.nums(v, &format!("bus {key}")));
                }
            }
            for (key, bound) in [
                ("vpos_min", b.vpos_min),
                ("vpos_max", b.vpos_max),
                ("vneg_max", b.vneg_max),
                ("vzero_max", b.vzero_max),
                // The neutral to ground cap, `vng_max` since the schema.
                ("vng_max", b.vn_max),
            ] {
                if let Some(v) = bound {
                    o.insert(key.into(), self.num(v, &format!("bus {key}")));
                }
            }
            self.drop_bounds_the_bus_cannot_carry(b, &mut o, doc.get("terminal_conventions"));
            self.bus_location(b);
            if let Some(geo) = super::geo::bus_geo(b) {
                o.insert("geo".into(), geo);
                self.geometry_embedded = true;
            }
            // Other extras have no bus fields in the schema.
            self.extras_dropped(&b.extras, &format!("bus {}", b.id));
            buses.insert(b.id.clone(), Value::Object(o));
        }
        doc.insert("bus".into(), Value::Object(buses));
    }

    fn line_codes(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        if !net.line_codes().is_empty() {
            let mut codes = Map::new();
            for c in net.line_codes() {
                let mut o = Map::new();
                // The schema requires R_series_1_1 and X_series_1_1; an
                // empty matrix would drop them and invalidate the output.
                let dim = c.r_series.len().max(c.x_series.len()).max(1);
                if c.r_series.is_empty() && c.x_series.is_empty() {
                    self.warn(
                        &C::EMIT_BMOPF_VALUE_DEFAULTED,
                        format!(
                            "linecode {}: no series matrix; emitted as 1 conductor \
                         zero impedance",
                            c.name
                        ),
                    );
                } else if c.r_series.is_empty() || c.x_series.is_empty() {
                    self.warn(
                        &C::EMIT_BMOPF_VALUE_DEFAULTED,
                        format!(
                            "linecode {}: R_series and X_series sizes disagree; the \
                         empty one emitted as zeros",
                            c.name
                        ),
                    );
                }
                self.required_matrix(&mut o, "R_series", &c.r_series, dim, &c.name);
                self.required_matrix(&mut o, "X_series", &c.x_series, dim, &c.name);
                self.flat_matrix(&mut o, "G_from", &c.g_from, &c.name);
                self.flat_matrix(&mut o, "G_to", &c.g_to, &c.name);
                self.flat_matrix(&mut o, "B_from", &c.b_from, &c.name);
                self.flat_matrix(&mut o, "B_to", &c.b_to, &c.name);
                if let Some(i_max) = &c.i_max
                    && let Some(v) = self.bounds(i_max, &format!("linecode {} i_max", c.name))
                {
                    o.insert("i_max".into(), v);
                }
                if let Some(s_max) = &c.s_max
                    && self.per_conductor(s_max, dim, &format!("linecode {} s_max", c.name))
                    && let Some(v) = self.bounds(s_max, &format!("linecode {} s_max", c.name))
                {
                    o.insert("s_max".into(), v);
                }
                if let Some(source) = &c.source {
                    o.insert("source".into(), json!(source));
                }
                self.extras_dropped(&c.extras, &format!("linecode {}", c.name));
                codes.insert(c.name.clone(), Value::Object(o));
            }
            doc.insert("linecode".into(), Value::Object(codes));
        }
    }

    fn bus_location(&mut self, b: &crate::model::DistBus) {
        if let Some(location) = b.location
            && (!location.x.is_finite() || !location.y.is_finite())
        {
            self.diagnostic(
                &C::EMIT_BMOPF_BUS_LOCATION_DROPPED,
                format!("bus {}", b.id),
                format!(
                    "bus {}: nonfinite location cannot be written to GeoJSON",
                    b.id
                ),
                json!({ "bus": b.id, "x": location.x, "y": location.y })
                    .as_object()
                    .expect("object literal")
                    .clone(),
            );
        }
    }

    fn warn_unemitted_untyped(&mut self, net: &MulticonductorNetwork) {
        for u in net.untyped_objects() {
            if Self::is_emitted_untyped(u) {
                continue;
            }
            if u.is_disabled_dss_element() {
                self.warn(
                    &C::EMIT_BMOPF_RECORD_DROPPED,
                    format!("{}.{} is disabled and omitted from BMOPF", u.class, u.name),
                );
                continue;
            }
            let message = format!(
                "{} {}: class is not represented in BMOPF; dropped from the output",
                u.class, u.name
            );
            if u.class == "regcontrol" || u.class == "autotrans" {
                let mut details = Map::new();
                details.insert("class".into(), json!(&u.class));
                details.insert("name".into(), json!(&u.name));
                let code = if u.class == "regcontrol" {
                    &C::EMIT_BMOPF_REGCONTROL_DROPPED
                } else {
                    &C::EMIT_BMOPF_AUTOTRANSFORMER_DROPPED
                };
                self.diagnostic(code, format!("{} {}", u.class, u.name), message, details);
            } else {
                self.warn(&C::EMIT_BMOPF_RECORD_DROPPED, message);
            }
        }
    }

    fn is_emitted_untyped(u: &crate::model::UntypedObject) -> bool {
        !u.is_disabled_dss_element()
            && (RAW_BMOPF_EXTRAS_TABLES.contains(&u.class.as_str())
                || u.class.starts_with("transformer."))
    }

    /// Map PMD load-shape references onto BMOPF's numeric load fields.
    /// Only profiles whose PMD-only options are at their neutral defaults can
    /// be represented by BMOPF's multiplicative profile semantics.
    fn load_time_series_refs(
        &mut self,
        extras: &crate::model::Extras,
        out: &mut Map<String, Value>,
        what: &str,
    ) {
        let Some(value) = extras.get("time_series") else {
            return;
        };
        let Some(refs) = value.as_object() else {
            self.warn(
                &C::EMIT_BMOPF_FIELD_DROPPED,
                format!("{what}: malformed `time_series` references have no BMOPF mapping"),
            );
            return;
        };
        let mut mapped = Map::new();
        for (field, value) in refs {
            let target = match field.as_str() {
                "pd_nom" | "p_nom" => "p_nom",
                "qd_nom" | "q_nom" => "q_nom",
                _ => {
                    self.warn(
                        &C::EMIT_BMOPF_FIELD_DROPPED,
                        format!("{what}: time-series field `{field}` has no BMOPF mapping"),
                    );
                    continue;
                }
            };
            let Some(name) = value.as_str() else {
                self.warn(
                    &C::EMIT_BMOPF_FIELD_DROPPED,
                    format!("{what}: time-series reference `{field}` is not a profile name"),
                );
                continue;
            };
            if !self.time_series_profiles.contains_key(name) {
                self.warn(
                    &C::EMIT_BMOPF_FIELD_DROPPED,
                    format!(
                        "{what}: time-series profile `{name}` cannot be represented by BMOPF; `{field}` reference dropped"
                    ),
                );
                continue;
            }
            mapped.insert(target.to_string(), Value::String(name.to_owned()));
        }
        if !mapped.is_empty() {
            out.insert("time_series".into(), Value::Object(mapped));
        }
    }

    fn stash_named_extra(
        &mut self,
        extras: &mut Map<String, Value>,
        table_name: &str,
        name: &str,
        value: Value,
    ) {
        if extras.get(table_name).is_some_and(|v| !v.is_object()) {
            self.warn(
                &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                format!(
                    "extras.`{table_name}` is not a table; replaced to retain time-series metadata"
                ),
            );
            extras.insert(table_name.to_string(), Value::Object(Map::new()));
        }
        let collision = extras
            .get(table_name)
            .and_then(Value::as_object)
            .is_some_and(|table| table.contains_key(name));
        if collision {
            self.warn(
                &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                format!(
                    "extras.`{table_name}.{name}` was replaced by retained time-series metadata"
                ),
            );
        }
        extras
            .entry(table_name.to_string())
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .expect("the writer creates a table for retained time-series metadata")
            .insert(name.to_string(), value);
    }

    fn normalize_time_series_for_emit(
        &mut self,
        name: &str,
        value: Value,
        extras: &mut Map<String, Value>,
    ) -> Value {
        let Some((profile, metadata)) = self.time_series_profiles.get(name).cloned() else {
            self.warn(
                &C::EMIT_BMOPF_RETAINED_SOURCE_ONLY,
                format!(
                    "time_series {name}: profile is not representable by BMOPF; retained verbatim under extras.time_series"
                ),
            );
            return value;
        };
        if let Some(metadata) = metadata {
            self.stash_named_extra(extras, "pmd_time_series_metadata", name, metadata);
        }
        profile
    }

    /// Untyped BMOPF ecosystem objects, one pass: the classes with a
    /// top-level table emit there, the rest re-emit under `extras`, and
    /// untyped transformer subtypes keep their place under `transformer`.
    fn untyped_bmopf_tables(
        &mut self,
        net: &MulticonductorNetwork,
        doc: &mut Map<String, Value>,
        extras: &mut Map<String, Value>,
    ) {
        self.clear_non_table_extras_slots(net, extras);
        for u in net.untyped_objects() {
            let subtype = u.class.strip_prefix("transformer.");
            if !Self::is_emitted_untyped(u) {
                continue;
            }
            let mut unplaced = Vec::new();
            let Some(value) = raw_bmopf_value(u, &mut unplaced) else {
                self.warn(
                    &C::EMIT_BMOPF_RECORD_DROPPED,
                    format!(
                        "{} {}: the untyped BMOPF object carries no field this writer can \
                     place; dropped from the output",
                        u.class, u.name
                    ),
                );
                continue;
            };
            for text in unplaced {
                self.diagnostic(
                    &C::EMIT_BMOPF_FIELD_DROPPED,
                    format!("{} {}", u.class, u.name),
                    format!(
                        "{} {}: the value `{text}` has no field name; dropped from the \
                     output, the named fields beside it are kept",
                        u.class, u.name
                    ),
                    Map::new(),
                );
            }
            // A profile only gets an active BMOPF slot when its complete
            // semantics are representable in the schema. Otherwise preserve
            // the original profile under extras.time_series.
            let top_level = subtype.is_none() && self.raw_object_at_top_level(u);
            let value = if u.class == "time_series" && top_level {
                self.normalize_time_series_for_emit(&u.name, value, extras)
            } else {
                if u.class == "time_series" {
                    self.warn(
                        &C::EMIT_BMOPF_RETAINED_SOURCE_ONLY,
                        format!(
                            "time_series {}: profile is not representable in the BMOPF schema; retained verbatim under extras.time_series",
                            u.name
                        ),
                    );
                }
                value
            };
            // An untyped transformer subtype lands in the top-level
            // `transformer` table, not under `extras`. Name the slot the
            // object really went to, so a warning points at the part of the
            // document a reader must look at.
            let slot_path = match subtype {
                Some(sub) => format!("transformer.{sub}"),
                None if top_level => u.class.clone(),
                None => format!("extras.{}", u.class),
            };
            let slot = match subtype {
                Some(sub) => doc
                    .entry("transformer")
                    .or_insert_with(|| Value::Object(Map::new()))
                    .as_object_mut()
                    .expect("the writer builds the transformer table as an object")
                    .entry(sub.to_string())
                    .or_insert_with(|| Value::Object(Map::new())),
                None if top_level => doc
                    .entry(u.class.clone())
                    .or_insert_with(|| Value::Object(Map::new())),
                None => extras
                    .entry(u.class.clone())
                    .or_insert_with(|| Value::Object(Map::new())),
            };
            // `clear_non_table_extras_slots` makes this hold, and every slot
            // the writer creates is a table. The path still runs on untrusted
            // input, so a surprise drops the object instead of the process.
            let Some(table) = slot.as_object_mut() else {
                self.warn(
                    &C::EMIT_BMOPF_RECORD_DROPPED,
                    format!(
                        "{} {}: the `{slot_path}` slot is not a table; dropped from the output",
                        u.class, u.name
                    ),
                );
                continue;
            };
            if table.insert(u.name.clone(), value).is_some() {
                self.warn(
                    &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                    format!(
                        "{} {}: the source `{slot_path}` carried an entry of the same name; \
                     the top-level object replaced it",
                        u.class, u.name
                    ),
                );
            }
        }
    }

    /// Whether this untyped BMOPF class has a top-level table.
    ///
    /// The schema declares every class in [`RAW_BMOPF_EXTRAS_TABLES`] except
    /// `capacitor`, whose top-level table is strict, so a capacitor too
    /// malformed to type has no slot in it and keeps its raw properties under
    /// `extras`.
    fn raw_table_at_top_level(class: &str) -> bool {
        class != "capacitor"
    }

    /// A raw object is top-level only when the schema declares its
    /// table and, for time series, the profile has BMOPF multiplicative
    /// semantics and satisfies the schema's required-values constraint.
    fn raw_object_at_top_level(&self, object: &crate::model::UntypedObject) -> bool {
        if !Self::raw_table_at_top_level(&object.class) {
            return false;
        }
        if object.class != "time_series" {
            return true;
        }
        self.time_series_profiles.contains_key(&object.name)
    }

    /// `extras` is seeded from the source document's own `extras` object, so
    /// a value under one of the relocated table names is input, not something
    /// this writer built. A value that is not a table has no slot for a named
    /// entry; warn once per name and replace it with an empty table, which
    /// the untyped objects of that class then fill.
    fn clear_non_table_extras_slots(
        &mut self,
        net: &MulticonductorNetwork,
        extras: &mut Map<String, Value>,
    ) {
        let classes: BTreeSet<&str> = net
            .untyped_objects()
            .iter()
            .filter(|u| {
                !u.is_disabled_dss_element() && RAW_BMOPF_EXTRAS_TABLES.contains(&u.class.as_str())
            })
            .filter(|u| !self.raw_object_at_top_level(u))
            .map(|u| u.class.as_str())
            .collect();
        for class in classes {
            if extras.get(class).is_some_and(|v| !v.is_object()) {
                self.warn(
                    &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                    format!(
                        "extras `{class}`: the source value is not a table; replaced by the \
                     top-level `{class}` objects"
                    ),
                );
                extras.insert(class.to_string(), Value::Object(Map::new()));
            }
        }
    }

    /// Lines and switches.
    fn branches(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        if !net.lines().is_empty() {
            let mut lines = Map::new();
            for l in net.lines() {
                let mut o = Map::new();
                o.insert("length".into(), self.num(l.length, "line length"));
                o.insert("linecode".into(), json!(l.linecode));
                o.insert("bus_from".into(), json!(l.bus_from));
                o.insert("bus_to".into(), json!(l.bus_to));
                o.insert("terminal_map_from".into(), json!(l.terminal_map_from));
                o.insert("terminal_map_to".into(), json!(l.terminal_map_to));
                let what = format!("line {}", l.name);
                if let Some(i_max) = &l.i_max
                    && let Some(v) = self.bounds(i_max, &format!("{what} i_max"))
                {
                    o.insert("i_max".into(), v);
                }
                if let Some(s_max) = &l.s_max
                    && self.per_conductor(
                        s_max,
                        l.terminal_map_from.len(),
                        &format!("{what} s_max"),
                    )
                    && let Some(v) = self.bounds(s_max, &format!("{what} s_max"))
                {
                    o.insert("s_max".into(), v);
                }
                if let Some(geo) = super::geo::line_geo(l) {
                    o.insert("geo".into(), geo);
                    self.geometry_embedded = true;
                } else if l.route.is_some() {
                    self.warn(
                        &C::EMIT_MULTICONDUCTOR_ROUTE_DROPPED,
                        format!(
                            "{what}: the route has fewer than two finite vertices, so it has no \
                             `geo` LineString; dropped"
                        ),
                    );
                }
                self.extras_dropped(&l.extras, &what);
                lines.insert(l.name.clone(), Value::Object(o));
            }
            doc.insert("line".into(), Value::Object(lines));
        }
        if !net.switches().is_empty() {
            let mut switches = Map::new();
            for s in net.switches() {
                let mut o = Map::new();
                o.insert("bus_from".into(), json!(s.bus_from));
                o.insert("bus_to".into(), json!(s.bus_to));
                o.insert("terminal_map_from".into(), json!(s.terminal_map_from));
                o.insert("terminal_map_to".into(), json!(s.terminal_map_to));
                o.insert("open_switch".into(), json!(s.open));
                if let Some(i_max) = &s.i_max
                    && let Some(v) = self.bounds(i_max, &format!("switch {} i_max", s.name))
                {
                    o.insert("i_max".into(), v);
                }
                self.extras_dropped(&s.extras, &format!("switch {}", s.name));
                switches.insert(s.name.clone(), Value::Object(o));
            }
            doc.insert("switch".into(), Value::Object(switches));
        }
    }

    /// Rated capacitor banks (the schema's `capacitor`), distinct from the
    /// raw admittance `shunt` table.
    fn capacitors(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        if net.capacitors().is_empty() {
            return;
        }
        let mut caps = Map::new();
        for c in net.capacitors() {
            let mut o = Map::new();
            o.insert("bus".into(), json!(c.bus));
            o.insert("terminal_map".into(), json!(c.terminal_map));
            o.insert("configuration".into(), json!(config_str(c.configuration)));
            o.insert("q_rated".into(), self.num(c.q_rated, "capacitor q_rated"));
            o.insert("v_nom".into(), self.num(c.v_nom, "capacitor v_nom"));
            self.extras_dropped(&c.extras, &format!("capacitor {}", c.name));
            caps.insert(c.name.clone(), Value::Object(o));
        }
        doc.insert("capacitor".into(), Value::Object(caps));
    }

    /// Loads, generators, shunts, and the voltage sources.
    fn injections(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        let mut loads = Map::new();
        for l in net.loads() {
            let mut o = Map::new();
            o.insert("configuration".into(), json!(config_str(l.configuration)));
            o.insert("p_nom".into(), self.nums(&l.p_nom, "load p_nom"));
            o.insert("q_nom".into(), self.nums(&l.q_nom, "load q_nom"));
            o.insert("bus".into(), json!(l.bus));
            o.insert("terminal_map".into(), json!(l.terminal_map));
            let what = format!("load {}", l.name);
            self.load_time_series_refs(&l.extras, &mut o, &what);
            self.load_voltage_model(&mut o, &l.voltage_model, &what);
            let mut extras = l.extras.clone();
            extras.remove("time_series");
            self.extras_dropped(&extras, &what);
            loads.insert(l.name.clone(), Value::Object(o));
        }
        let mut gens = Map::new();
        for g in net.generators() {
            gens.insert(
                g.name.clone(),
                self.generator(g, doc.get("terminal_conventions")),
            );
        }
        if !loads.is_empty() {
            doc.insert("load".into(), Value::Object(loads));
        }
        if !gens.is_empty() {
            doc.insert("generator".into(), Value::Object(gens));
        }
        if !net.shunts().is_empty() {
            let mut shunts = Map::new();
            let mut reserved = None;
            for s in net.shunts() {
                let mut o = Map::new();
                o.insert("bus".into(), json!(s.bus));
                o.insert("terminal_map".into(), json!(s.terminal_map));
                // The schema requires G_1_1 and B_1_1.
                let dim = s.g.len().max(s.b.len()).max(1);
                if s.g.is_empty() && s.b.is_empty() {
                    self.warn(
                        &C::EMIT_BMOPF_VALUE_DEFAULTED,
                        format!(
                            "shunt {}: no admittance matrix; emitted as 1 conductor \
                         zero admittance",
                            s.name
                        ),
                    );
                } else if s.g.is_empty() || s.b.is_empty() {
                    self.warn(
                        &C::EMIT_BMOPF_VALUE_DEFAULTED,
                        format!(
                            "shunt {}: G and B sizes disagree; the empty one emitted \
                         as zeros",
                            s.name
                        ),
                    );
                }
                self.required_matrix(&mut o, "G", &s.g, dim, &s.name);
                self.required_matrix(&mut o, "B", &s.b, dim, &s.name);
                let name = if shunts.contains_key(&s.name) {
                    self.distinct_row(
                        &mut reserved,
                        net.shunts().iter().map(|row| row.name.as_str()),
                        "shunt",
                        &s.name,
                    )
                } else {
                    s.name.clone()
                };
                self.extras_dropped(&s.extras, &format!("shunt {name}"));
                shunts.insert(name, Value::Object(o));
            }
            doc.insert("shunt".into(), Value::Object(shunts));
        }
        self.voltage_sources(net, doc);
    }

    fn voltage_sources(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        let emitted_sources = bmopf_voltage_sources(net);
        let mut sources = Map::new();
        if emitted_sources.is_empty() {
            self.warn(
                &C::EMIT_BMOPF_SOURCE_COUNT,
                "network has no voltage source; BMOPF requires exactly one",
            );
        }
        for (i, vs) in emitted_sources.iter().enumerate() {
            if i > 0 {
                self.warn(
                    &C::EMIT_BMOPF_SOURCE_COUNT,
                    format!(
                        "voltage source {}: the BMOPF formulation expects exactly one source; \
                     this network has {}",
                        vs.name,
                        emitted_sources.len()
                    ),
                );
            }
            let mut o = Map::new();
            o.insert(
                "v_magnitude".into(),
                self.nums(&vs.v_magnitude, "voltage_source v_magnitude"),
            );
            o.insert(
                "v_angle".into(),
                self.nums(&vs.v_angle, "voltage_source v_angle"),
            );
            o.insert("bus".into(), json!(&vs.bus));
            o.insert("terminal_map".into(), json!(&vs.terminal_map));
            let mut extras = vs.extras.clone();
            if let Some(rates) = &vs.energy_cost_rate {
                o.insert(
                    "energy_cost_rate".into(),
                    self.nums(rates, "voltage source energy cost rate"),
                );
                extras.remove("energy_cost_rate");
                extras.remove("cost");
            }
            if let Some(cost) = extras.remove("cost") {
                o.insert("cost".into(), cost);
            }
            self.extras_dropped(&extras, &format!("voltage source {}", vs.name));
            for (name, extras) in &vs.dropped_extras {
                self.extras_dropped(extras, &format!("voltage source {name}"));
            }
            sources.insert(vs.name.clone(), Value::Object(o));
        }
        doc.insert("voltage_source".into(), Value::Object(sources));
    }

    fn control_profiles(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        if net.control_profiles().is_empty() {
            return;
        }
        let mut profiles = Map::new();
        for profile in net.control_profiles() {
            profiles.insert(profile.name.clone(), self.control_profile(profile));
        }
        doc.insert("control_profile".into(), Value::Object(profiles));
    }

    fn control_profile(&mut self, profile: &DistControlProfile) -> Value {
        let mut o = Map::new();
        // The schema enforces the control laws' shapes: 0 < |pf| <= 1,
        // four non-decreasing volt-var breakpoints with `q_limits`
        // `[q_absorb <= 0, q_inject >= 0]`, and two non-decreasing volt-watt
        // breakpoints with `p_limits` `[p_low, p_high]`, both nonnegative. A
        // law outside that shape is dropped and reported, not written.
        let invalid = |law: &str, why: &str, w: &mut Self| {
            w.warn(
                &C::EMIT_BMOPF_FIELD_DROPPED,
                format!(
                    "control_profile {}: {law} {why}, which the BMOPF schema rejects; dropped",
                    profile.name
                ),
            );
        };
        if let Some(pf) = &profile.power_factor {
            if pf.pf.is_finite() && pf.pf != 0.0 && pf.pf.abs() <= 1.0 {
                o.insert("power_factor".into(), json!({ "pf": pf.pf }));
            } else {
                invalid(
                    "power_factor",
                    &format!("pf {} is not in 0 < |pf| <= 1", pf.pf),
                    self,
                );
            }
        }
        if let Some(vv) = &profile.volt_var {
            let limits = &vv.q_limits;
            if vv.voltage_reference.is_none() {
                invalid("volt_var", "states no voltage_reference", self);
            } else if vv.breakpoints.len() != 4 || !non_decreasing(&vv.breakpoints) {
                invalid(
                    "volt_var",
                    "states other than four non-decreasing breakpoints",
                    self,
                );
            } else if limits.len() != 2 || !(limits[0] <= 0.0 && limits[1] >= 0.0) {
                invalid(
                    "volt_var",
                    "q_limits is not [q_absorb <= 0, q_inject >= 0]",
                    self,
                );
            } else {
                o.insert("volt_var".into(), self.volt_var(vv));
            }
        }
        if let Some(vw) = &profile.volt_watt {
            let limits = &vw.p_limits;
            if vw.voltage_reference.is_none() {
                invalid("volt_watt", "states no voltage_reference", self);
            } else if vw.breakpoints.len() != 2 || !non_decreasing(&vw.breakpoints) {
                invalid(
                    "volt_watt",
                    "states other than two non-decreasing breakpoints",
                    self,
                );
            } else if limits.len() != 2 || !(0.0 <= limits[0] && limits[0] <= limits[1]) {
                invalid(
                    "volt_watt",
                    "p_limits is not [p_low, p_high] with 0 <= p_low <= p_high",
                    self,
                );
            } else {
                o.insert("volt_watt".into(), self.volt_watt(vw));
            }
        }
        for (key, value) in &profile.extras {
            if value.is_object() {
                o.insert(key.clone(), value.clone());
            } else {
                self.warn(&C::EMIT_BMOPF_FIELD_DROPPED, format!(
                    "control_profile {}: extra `{key}` is not an object; dropped from the output",
                    profile.name
                ));
            }
        }
        Value::Object(o)
    }

    fn volt_var(&mut self, vv: &VoltVarControl) -> Value {
        let mut o = Map::new();
        if let Some(v) = vv.voltage_reference {
            o.insert("voltage_reference".into(), json_enum(v));
        }
        o.insert(
            "breakpoints".into(),
            self.nums(&vv.breakpoints, "volt_var breakpoints"),
        );
        o.insert(
            "q_limits".into(),
            self.nums(&vv.q_limits, "volt_var q_limits"),
        );
        if let Some(v) = vv.q_unit {
            o.insert(
                "q_unit".into(),
                unit_token(json_enum::<ReactivePowerUnit>(v)),
            );
        }
        if let Some(v) = vv.q_ref {
            o.insert("q_ref".into(), json_enum::<ReactivePowerReference>(v));
        }
        if let Some(v) = vv.p_min_for_q {
            o.insert("p_min_for_q".into(), self.num(v, "volt_var p_min_for_q"));
        }
        if let Some(v) = vv.p_min_for_q_max {
            o.insert(
                "p_min_for_q_max".into(),
                self.num(v, "volt_var p_min_for_q_max"),
            );
        }
        Value::Object(o)
    }

    fn volt_watt(&mut self, vw: &VoltWattControl) -> Value {
        let mut o = Map::new();
        if let Some(v) = vw.voltage_reference {
            o.insert(
                "voltage_reference".into(),
                json_enum::<ControlVoltageReference>(v),
            );
        }
        o.insert(
            "breakpoints".into(),
            self.nums(&vw.breakpoints, "volt_watt breakpoints"),
        );
        o.insert(
            "p_limits".into(),
            self.nums(&vw.p_limits, "volt_watt p_limits"),
        );
        if let Some(v) = vw.p_unit {
            o.insert("p_unit".into(), unit_token(json_enum::<ActivePowerUnit>(v)));
        }
        if let Some(v) = vw.p_ref {
            o.insert("p_ref".into(), json_enum::<ActivePowerReference>(v));
        }
        Value::Object(o)
    }

    fn ibrs(&mut self, net: &MulticonductorNetwork, doc: &mut Map<String, Value>) {
        if net.ibrs().is_empty() {
            return;
        }
        let mut ibrs = Map::new();
        for ibr in net.ibrs() {
            ibrs.insert(ibr.name.clone(), self.ibr(ibr));
        }
        doc.insert("ibr".into(), Value::Object(ibrs));
    }

    fn ibr(&mut self, ibr: &DistIbr) -> Value {
        let mut o = Map::new();
        o.insert("bus".into(), json!(ibr.bus));
        o.insert("terminal_map".into(), json!(ibr.terminal_map));
        o.insert("topology".into(), json_enum(ibr.topology));
        if ibr.prime_mover == crate::model::IbrPrimeMover::Dstatcom {
            // The schema removed DSTATCOM, a synonym of STATCOM.
            self.warn(
                &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                format!(
                    "ibr {}: prime_mover DSTATCOM is written as STATCOM, the one spelling the \
                     BMOPF schema keeps for it",
                    ibr.name
                ),
            );
            o.insert("prime_mover".into(), json!("STATCOM"));
        } else {
            o.insert("prime_mover".into(), json_enum(ibr.prime_mover));
        }
        o.insert("s_max".into(), self.nums(&ibr.s_max, "ibr s_max"));
        if let Some(v) = &ibr.i_max {
            o.insert("i_max".into(), self.nums(v, "ibr i_max"));
        }
        if let Some(v) = ibr.p_avail {
            o.insert("p_avail".into(), self.num(v, "ibr p_avail"));
        }
        if let Some(v) = &ibr.p_min {
            o.insert("p_min".into(), self.nums(v, "ibr p_min"));
        }
        if let Some(v) = &ibr.p_max {
            o.insert("p_max".into(), self.nums(v, "ibr p_max"));
        }
        if let Some(v) = &ibr.q_min {
            o.insert("q_min".into(), self.nums(v, "ibr q_min"));
        }
        if let Some(v) = &ibr.q_max {
            o.insert("q_max".into(), self.nums(v, "ibr q_max"));
        }
        if let Some(v) = &ibr.control_profile {
            o.insert("control_profile".into(), json!(v));
        }
        if let Some(v) = ibr.voltage_aggregation {
            o.insert("voltage_aggregation".into(), json_enum(v));
        }
        for (key, value) in &ibr.extras {
            if key == "dc_control"
                && let Some(mode) = value.as_str()
                && matches!(mode.to_ascii_uppercase().as_str(), "P" | "V" | "DROOP")
            {
                // The schema spells every enum UPPER_SNAKE (was `droop`).
                o.insert(key.clone(), json!(mode.to_ascii_uppercase()));
            } else if IBR_EXTRA_FIELDS.contains(&key.as_str()) {
                o.insert(key.clone(), value.clone());
            } else {
                self.warn(&C::EMIT_BMOPF_FIELD_DROPPED, format!(
                    "ibr {}: extra `{key}` has no place in the BMOPF schema; dropped from the output",
                    ibr.name
                ));
            }
        }
        // The schema requires `dc_terminal_map` beside `dc_bus`: without it
        // the DC coupling names no DC terminals, so it cannot be written.
        if o.contains_key("dc_bus") && !o.contains_key("dc_terminal_map") {
            o.remove("dc_bus");
            self.warn(
                &C::EMIT_BMOPF_FIELD_DROPPED,
                format!(
                    "ibr {}: `dc_bus` states no `dc_terminal_map`, which the BMOPF schema \
                     requires beside it; `dc_bus` dropped from the output",
                    ibr.name
                ),
            );
        }
        Value::Object(o)
    }

    fn load_voltage_model(
        &mut self,
        o: &mut Map<String, Value>,
        model: &DistLoadVoltageModel,
        what: &str,
    ) {
        match model {
            DistLoadVoltageModel::BoundedZip { .. }
            | DistLoadVoltageModel::BoundedExponential { .. }
            | DistLoadVoltageModel::BoundedConstantPower { .. } => {
                self.warn(&C::EMIT_BMOPF_VALUE_SUBSTITUTED, format!("{what}: voltage-band transitions, current limits and dropout have no BMOPF load-law field; emitted the nominal law"));
                self.load_voltage_model(o, &model.without_voltage_bounds(), what);
            }

            DistLoadVoltageModel::ConstantPower { v_nom } => {
                o.insert("model".into(), json!("CONSTANT_POWER"));
                if !v_nom.is_empty() {
                    o.insert("v_nom".into(), self.nums(v_nom, &format!("{what} v_nom")));
                }
            }
            DistLoadVoltageModel::ConstantCurrent { v_nom } => {
                o.insert("model".into(), json!("CONSTANT_CURRENT"));
                o.insert("v_nom".into(), self.nums(v_nom, &format!("{what} v_nom")));
            }
            DistLoadVoltageModel::ConstantImpedance { v_nom } => {
                o.insert("model".into(), json!("CONSTANT_IMPEDANCE"));
                o.insert("v_nom".into(), self.nums(v_nom, &format!("{what} v_nom")));
            }
            DistLoadVoltageModel::Zip {
                v_nom,
                alpha_z,
                alpha_i,
                alpha_p,
                beta_z,
                beta_i,
                beta_p,
            } => {
                o.insert("model".into(), json!("ZIP"));
                o.insert("v_nom".into(), self.nums(v_nom, &format!("{what} v_nom")));
                o.insert(
                    "alpha_z".into(),
                    self.nums(alpha_z, &format!("{what} alpha_z")),
                );
                o.insert(
                    "alpha_i".into(),
                    self.nums(alpha_i, &format!("{what} alpha_i")),
                );
                o.insert(
                    "alpha_p".into(),
                    self.nums(alpha_p, &format!("{what} alpha_p")),
                );
                o.insert(
                    "beta_z".into(),
                    self.nums(beta_z, &format!("{what} beta_z")),
                );
                o.insert(
                    "beta_i".into(),
                    self.nums(beta_i, &format!("{what} beta_i")),
                );
                o.insert(
                    "beta_p".into(),
                    self.nums(beta_p, &format!("{what} beta_p")),
                );
            }
            DistLoadVoltageModel::Exponential {
                v_nom,
                gamma_p,
                gamma_q,
            } => {
                o.insert("model".into(), json!("EXPONENTIAL"));
                o.insert("v_nom".into(), self.nums(v_nom, &format!("{what} v_nom")));
                o.insert(
                    "gamma_p".into(),
                    self.nums(gamma_p, &format!("{what} gamma_p")),
                );
                o.insert(
                    "gamma_q".into(),
                    self.nums(gamma_q, &format!("{what} gamma_q")),
                );
            }
        }
    }

    fn generator(&mut self, g: &DistGenerator, conventions: Option<&Value>) -> Value {
        let mut o = Map::new();
        // BMOPF generators carry bounds and cost, no dispatch setpoint: a
        // fixed injection becomes pinned bounds. Explicit source bounds win
        // over the setpoint, which then has nowhere to go.
        let what = format!("generator {}", g.name);
        for (key_lo, key_hi, lo, hi, nom) in [
            ("p_min", "p_max", &g.p_min, &g.p_max, &g.p_nom),
            ("q_min", "q_max", &g.q_min, &g.q_max, &g.q_nom),
        ] {
            if lo.is_some() || hi.is_some() {
                // Pinned bounds ARE the setpoint; only a setpoint that
                // differs from the bounds has nowhere to go.
                let pinned = lo.as_deref() == Some(nom) && hi.as_deref() == Some(nom);
                if !nom.is_empty() && !nom.iter().all(|&v| v == 0.0) && !pinned {
                    self.diagnostic(
                        &C::EMIT_BMOPF_FIELD_DROPPED,
                        what.clone(),
                        format!(
                            "{what}: explicit {key_lo}/{key_hi} bounds win over the setpoint, \
                         which has no BMOPF field"
                        ),
                        Map::new(),
                    );
                }
                if let Some(v) = lo
                    && let Some(v) = self.bounds(v, &format!("{what} {key_lo}"))
                {
                    o.insert(key_lo.into(), v);
                }
                if let Some(v) = hi
                    && let Some(v) = self.bounds(v, &format!("{what} {key_hi}"))
                {
                    o.insert(key_hi.into(), v);
                }
            } else if !nom.is_empty() {
                // A fixed injection becomes pinned bounds.
                o.insert(key_lo.into(), self.nums(nom, key_lo));
                o.insert(key_hi.into(), self.nums(nom, key_hi));
            }
        }
        // BMOPF generation cost is per phase conductor. The model stores the
        // stated array exactly; a one-entry statement broadcasts to the
        // phase count, and an absent cost defaults to zero with a warning.
        let n_phase = g.stated_power_channels().unwrap_or_else(|| {
            if g.configuration == Configuration::SinglePhase {
                1
            } else {
                g.terminal_map
                    .iter()
                    .filter(|t| {
                        crate::calc_terminal_role(&g.terminal_map, t, conventions)
                            == crate::TerminalRole::Phase
                    })
                    .count()
                    .max(1)
            }
        });
        let cost = match &g.cost {
            Some(stated) if stated.len() == 1 => vec![stated[0]; n_phase],
            Some(stated) => {
                if stated.len() != n_phase {
                    self.warnings.push(
                        &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                        format!(
                            "{what}: cost states {} entries for {n_phase} phases; \
                             emitted as stated",
                            stated.len()
                        ),
                    );
                }
                stated.clone()
            }
            None => {
                self.warnings.push(
                    &C::EMIT_BMOPF_VALUE_DEFAULTED,
                    format!("{what}: no generation cost in the source; emitted cost 0"),
                );
                vec![0.0; n_phase]
            }
        };
        o.insert("cost".into(), self.nums(&cost, "generator cost"));
        if let Some(s_max) = &g.s_max
            && let Some(v) = self.bounds(s_max, &format!("{what} s_max"))
        {
            o.insert("s_max".into(), v);
        }
        if let Some(i_max) = &g.i_max
            && let Some(v) = self.bounds(i_max, &format!("{what} i_max"))
        {
            o.insert("i_max".into(), v);
        }
        o.insert("bus".into(), json!(g.bus));
        o.insert("configuration".into(), json!(config_str(g.configuration)));
        o.insert("terminal_map".into(), json!(g.terminal_map));
        if g.configuration == Configuration::Delta {
            self.warn(
                &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
                format!(
                    "{what}: the BMOPF formulation covers WYE generators; DELTA emitted as written"
                ),
            );
        }
        self.extras_dropped(&g.extras, &what);
        Value::Object(o)
    }

    /// Transformers keyed by subtype; wye-wye three phase units decompose
    /// into one single_phase entry per phase, the convention the public
    /// example networks use.
    fn transformers(&mut self, net: &MulticonductorNetwork) -> Map<String, Value> {
        let mut by_subtype: Map<String, Value> = Map::new();
        let merged = self.open_delta_pairs(net, &mut by_subtype);
        let mut reserved = None;
        for t in net.transformers() {
            if merged.contains(&t.name) {
                continue;
            }
            self.warn_nonuniform_per_phase_taps(t);
            match classify(t) {
                Kind::SinglePhase => {
                    if t.windings.iter().any(|w| w.conn == DistWindingConn::Delta) {
                        // An open wye / open delta leg. The single_phase shape
                        // carries the terminals and impedance faithfully, but
                        // has no field for the wye/delta connection, so a
                        // consumer that models the subtype literally reads it
                        // as a wye-wye unit. Flag it; the line to line topology
                        // survives in the terminal map.
                        let connection = match (t.windings[0].conn, t.windings[1].conn) {
                            (DistWindingConn::Wye, DistWindingConn::Delta) => "wye/delta",
                            (DistWindingConn::Delta, DistWindingConn::Wye) => "delta/wye",
                            _ => "delta",
                        };
                        let mut details = Map::new();
                        details.insert("connection".into(), json!(connection));
                        details.insert("emitted_subtype".into(), json!("single_phase"));
                        self.transformer_diagnostic(
                            t,
                            &C::EMIT_BMOPF_TRANSFORMER_CONNECTION_LOSSY,
                            format!(
                                "transformer {}: single phase wye/delta emitted as single_phase; \
                                 the wye/delta connection is not encoded in the subtype, only the \
                                 line to line terminal map",
                                t.name
                            ),
                            details,
                        );
                    }
                    let v = self.two_winding(t, &t.windings[0], &t.windings[1], 1.0, true, true);
                    insert_transformer("single_phase", t.name.clone(), v, &mut by_subtype);
                }
                Kind::SinglePhaseShape(sub) => {
                    let v = self.two_winding(t, &t.windings[0], &t.windings[1], 1.0, true, true);
                    insert_transformer(sub, t.name.clone(), v, &mut by_subtype);
                }
                kind @ (Kind::Autotransformer | Kind::OpenDeltaLeg) => {
                    // A lone Kind::OpenDeltaLeg is a leg whose partner is
                    // missing or no longer identical: still a single phase
                    // autotransformer on its own.
                    if matches!(kind, Kind::OpenDeltaLeg) {
                        self.warn_unpaired_open_delta_leg(t);
                    }
                    let v = self.autotransformer(t);
                    insert_transformer(
                        "single_phase_autotransformer",
                        t.name.clone(),
                        v,
                        &mut by_subtype,
                    );
                }
                Kind::CenterTap => {
                    let v = self.center_tap(t);
                    insert_transformer("center_tap", t.name.clone(), v, &mut by_subtype);
                }
                Kind::WyeDelta => {
                    let v = self.three_phase(t, 0);
                    insert_transformer("wye_delta", t.name.clone(), v, &mut by_subtype);
                }
                Kind::DeltaWye => {
                    let v = self.three_phase(t, 1);
                    insert_transformer("delta_wye", t.name.clone(), v, &mut by_subtype);
                }
                Kind::WyeWye3 => {
                    for (k, v) in self.decompose_wye_wye(t) {
                        let name = self.distinct_row(
                            &mut reserved,
                            net.transformers().iter().map(|row| row.name.as_str()),
                            "transformer.single_phase",
                            &k,
                        );
                        insert_transformer("single_phase", name, v, &mut by_subtype);
                    }
                }
                Kind::NWinding => {
                    let v = self.n_winding(t);
                    insert_transformer("n_winding", t.name.clone(), v, &mut by_subtype);
                }
                Kind::Unsupported(why) => {
                    let mut details = Map::new();
                    details.insert("reason".into(), json!(&why));
                    details.insert("phases".into(), json!(t.phases));
                    details.insert("windings".into(), json!(t.windings.len()));
                    self.transformer_diagnostic(
                        t,
                        &C::EMIT_BMOPF_TRANSFORMER_UNSUPPORTED,
                        format!(
                            "transformer {}: {why}; not representable in the BMOPF transformer \
                             subtypes, dropped from the output",
                            t.name
                        ),
                        details,
                    );
                }
            }
        }
        rename_tap_fields(&mut by_subtype);
        rename_regulator_ratio_fields(&mut by_subtype);
        by_subtype
    }

    fn warn_unpaired_open_delta_leg(&mut self, t: &DistTransformer) {
        self.transformer_diagnostic(
            t,
            &C::EMIT_BMOPF_VALUE_SUBSTITUTED,
            format!(
                "transformer {}: open delta leg has no matching partner leg; \
                 emitted as single_phase_autotransformer",
                t.name
            ),
            Map::new(),
        );
    }

    /// Merges classified open delta leg pairs into single
    /// `open_delta_regulator` objects and returns the merged transformer
    /// names. Legs are paired by shared bus pair; the pair must spell one of
    /// the three connections and stay electrically identical, else each leg
    /// falls back to `single_phase_autotransformer` in the main loop.
    fn open_delta_pairs(
        &mut self,
        net: &MulticonductorNetwork,
        by_subtype: &mut Map<String, Value>,
    ) -> BTreeSet<String> {
        let mut merged = BTreeSet::new();
        let mut groups: BTreeMap<(String, String), Vec<&DistTransformer>> = BTreeMap::new();
        for t in net.transformers() {
            if !matches!(classify(t), Kind::OpenDeltaLeg) {
                continue;
            }
            let key = (
                t.windings[0].bus.to_ascii_lowercase(),
                t.windings[1].bus.to_ascii_lowercase(),
            );
            groups.entry(key).or_default().push(t);
        }
        for legs in groups.into_values() {
            let [a, b] = legs[..] else { continue };
            let pair = |t: &DistTransformer| {
                if let Some(meta) = t.extras.get("bmopf_open_delta") {
                    let pairs = match meta["connection"].as_str()? {
                        "ABBC" => [(1, 2), (2, 3)],
                        "BCAC" => [(2, 3), (1, 3)],
                        "CABA" => [(3, 1), (2, 1)],
                        _ => return None,
                    };
                    let pair = *pairs.get(usize::try_from(meta["leg"].as_u64()?).ok()?)?;
                    for (winding, key) in t.windings.iter().zip(["from", "to"]) {
                        let map = meta[key].as_array()?;
                        let expected = [
                            map.get(pair.0 - 1)?.as_str()?,
                            map.get(pair.1 - 1)?.as_str()?,
                        ];
                        if winding.terminal_map.iter().map(String::as_str).ne(expected) {
                            return None;
                        }
                    }
                    Some((u8::try_from(pair.0).ok()?, u8::try_from(pair.1).ok()?))
                } else {
                    winding_phase_pair(&t.windings[0])
                }
            };
            let (Some(pa), Some(pb)) = (pair(a), pair(b)) else {
                continue;
            };
            let Some((connection, swapped)) = open_delta_connection(pa, pb) else {
                continue;
            };
            let metadata_agrees = match (
                a.extras.get("bmopf_open_delta"),
                b.extras.get("bmopf_open_delta"),
            ) {
                (Some(a), Some(b)) => ["from", "to", "connection"]
                    .iter()
                    .all(|key| a[*key] == b[*key]),
                (None, None) => true,
                _ => false,
            };
            if !metadata_agrees || !open_delta_pairable(a, b) {
                continue;
            }
            let (first, second) = if swapped { (b, a) } else { (a, b) };
            self.warn_nonuniform_per_phase_taps(first);
            self.warn_nonuniform_per_phase_taps(second);
            let mut details = Map::new();
            details.insert("merged_leg".into(), json!(&second.name));
            details.insert("connection".into(), json!(connection));
            self.transformer_diagnostic(
                first,
                &C::EMIT_BMOPF_TRANSFORMER_OPEN_DELTA_MERGED,
                format!(
                    "transformer {}: legs {} and {} emitted as one open_delta_regulator \
                     `{}` (connection {connection})",
                    first.name, first.name, second.name, first.name
                ),
                details,
            );
            let v = self.open_delta_regulator(first, second, connection);
            by_subtype
                .entry("open_delta_regulator".to_string())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .expect("subtype maps are objects")
                .insert(first.name.clone(), v);
            merged.insert(first.name.clone());
            merged.insert(second.name.clone());
        }
        merged
    }

    /// The `single_phase_autotransformer` shape of the BMOPFTools schema
    /// extension: a step voltage regulator as series plus common winding.
    /// No `v_nom` fields; the ratio is `tap_ratio` (regulated over source).
    fn autotransformer(&mut self, t: &DistTransformer) -> Value {
        let from = &t.windings[0];
        let to = &t.windings[1];
        let mut o = self.regulator_fields(t, from, to);
        o.insert("terminal_map_from".into(), json!(from.terminal_map));
        o.insert("terminal_map_to".into(), json!(to.terminal_map));
        if let Some(ratio) = self.regulator_tap_ratio(t, from, to)
            && (ratio - 1.0).abs() > 1e-12
        {
            o.insert("tap_ratio".into(), self.num(ratio, "transformer tap_ratio"));
        }
        for key in REGULATOR_EXTENSION_EXTRAS {
            if let Some(v) = t.extras.get(key) {
                o.insert(key.into(), v.clone());
            }
        }
        self.warn_unrepresented_neutral_fields(t, "single_phase_autotransformer");
        self.transformer_extras_dropped(t, &regulator_allowed_extras());
        o.into()
    }

    /// The `open_delta_regulator` shape of the BMOPFTools schema extension:
    /// two identical line to line regulating legs stated once, with the
    /// phase pairing carried by `connection` and per leg `tap_ratio` entries.
    fn open_delta_regulator(
        &mut self,
        first: &DistTransformer,
        second: &DistTransformer,
        connection: &'static str,
    ) -> Value {
        let from = &first.windings[0];
        let to = &first.windings[1];
        let mut o = self.regulator_fields(first, from, to);
        // The pairing check pins the legs to phases {1, 2, 3}; the object
        // spans the whole phase set on both sides.
        let meta = first.extras.get("bmopf_open_delta");
        o.insert(
            "terminal_map_from".into(),
            meta.and_then(|v| v.get("from"))
                .cloned()
                .unwrap_or_else(|| json!(["1", "2", "3"])),
        );
        o.insert(
            "terminal_map_to".into(),
            meta.and_then(|v| v.get("to"))
                .cloned()
                .unwrap_or_else(|| json!(["1", "2", "3"])),
        );
        o.insert("connection".into(), json!(connection));
        let a1 = self.regulator_tap_ratio(first, from, to);
        let a2 = self.regulator_tap_ratio(second, &second.windings[0], &second.windings[1]);
        if let (Some(a1), Some(a2)) = (a1, a2)
            && ((a1 - 1.0).abs() > 1e-12 || (a2 - 1.0).abs() > 1e-12)
        {
            o.insert(
                "tap_ratio".into(),
                self.nums(&[a1, a2], "transformer tap_ratio"),
            );
        }
        for key in REGULATOR_EXTENSION_EXTRAS {
            if let Some(v) = first.extras.get(key) {
                o.insert(key.into(), v.clone());
            }
        }
        for t in [first, second] {
            self.warn_unrepresented_neutral_fields(t, "open_delta_regulator");
            self.transformer_extras_dropped(t, &regulator_allowed_extras());
        }
        o.into()
    }

    /// The fields the two regulator subtypes share: buses, rating, and the
    /// series impedance in referred ohms, leakage on the from side.
    fn regulator_fields(
        &mut self,
        t: &DistTransformer,
        from: &DistWinding,
        to: &DistWinding,
    ) -> Map<String, Value> {
        let s = from.s_rating;
        let zb_from = base_impedance(from.v_ref, s);
        let zb_to = base_impedance(to.v_ref, s);
        let mut o = Map::new();
        o.insert("bus_from".into(), json!(from.bus));
        o.insert("bus_to".into(), json!(to.bus));
        o.insert("s_rating".into(), self.num(s, "transformer s_rating"));
        // A network read from BMOPF stashed the stated ohm fields verbatim
        // (the g_no_load pattern), including which of them the source stated
        // at all; prefer those so a round trip reproduces the object exactly.
        let stated = [
            "r_series_from",
            "r_series_to",
            "x_series_from",
            "x_series_to",
        ]
        .iter()
        .any(|key| t.extras.contains_key(*key));
        if stated {
            for key in [
                "r_series_from",
                "r_series_to",
                "x_series_from",
                "x_series_to",
            ] {
                if let Some(v) = t.extras.get(key) {
                    o.insert(key.into(), v.clone());
                }
            }
        } else {
            self.referred_ohms(&mut o, "r_series_from", from.r_pct, zb_from, t, "from");
            self.referred_ohms(&mut o, "r_series_to", to.r_pct, zb_to, t, "to");
            if t.xsc_pct.is_empty() {
                self.transformer_diagnostic(
                    t,
                    &C::EMIT_BMOPF_TRANSFORMER_MISSING_XSC,
                    format!(
                        "transformer {}: xsc_pct is empty; emitted x_series_from=0",
                        t.name
                    ),
                    Map::new(),
                );
            }
            let xhl = t.xsc_pct.first().copied().unwrap_or(0.0);
            self.referred_ohms(&mut o, "x_series_from", xhl, zb_from, t, "from");
            o.insert("x_series_to".into(), json!(0.0));
        }
        self.transformer_no_load_fields(&mut o, t, from, s);
        o
    }

    /// The regulation ratio (regulated over source): the to side tap over
    /// the from side tap. `None` (with a warning) when the taps cannot form
    /// a nonnegative finite ratio.
    fn regulator_tap_ratio(
        &mut self,
        t: &DistTransformer,
        from: &DistWinding,
        to: &DistWinding,
    ) -> Option<f64> {
        let ratio = to.tap / from.tap;
        if ratio.is_finite() && ratio >= 0.0 {
            return Some(ratio);
        }
        let mut details = Map::new();
        details.insert("from_tap".into(), json!(from.tap));
        details.insert("to_tap".into(), json!(to.tap));
        self.transformer_diagnostic(
            t,
            &C::EMIT_BMOPF_TRANSFORMER_TAP_DROPPED,
            format!(
                "transformer {}: taps ({}, {}) cannot form a nonnegative finite \
                 BMOPF tap_ratio; dropped",
                t.name, from.tap, to.tap
            ),
            details,
        );
        None
    }

    /// Shared single_phase / center_tap shape. `to_scale` rescales the to
    /// side ratings (used by the wye-wye decomposition).
    fn two_winding(
        &mut self,
        t: &DistTransformer,
        from: &DistWinding,
        to: &DistWinding,
        s_scale: f64,
        emit_no_load: bool,
        warn_extras: bool,
    ) -> Value {
        let s = from.s_rating * s_scale;
        let zb_from = base_impedance(from.v_ref, s);
        let zb_to = base_impedance(to.v_ref, s);
        let mut o = Map::new();
        o.insert("bus_from".into(), json!(from.bus));
        o.insert("bus_to".into(), json!(to.bus));
        o.insert("s_rating".into(), self.num(s, "transformer s_rating"));
        o.insert(
            "v_nom_from".into(),
            self.num(from.v_ref, "transformer v_nom_from"),
        );
        o.insert(
            "v_nom_to".into(),
            self.num(to.v_ref, "transformer v_nom_to"),
        );
        self.referred_ohms(&mut o, "r_series_from", from.r_pct, zb_from, t, "from");
        self.referred_ohms(&mut o, "r_series_to", to.r_pct, zb_to, t, "to");
        // The whole leakage reactance rides on the from side, the
        // convention the public example uses.
        if t.xsc_pct.is_empty() {
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_MISSING_XSC,
                format!(
                    "transformer {}: xsc_pct is empty; emitted x_series_from=0",
                    t.name
                ),
                Map::new(),
            );
        }
        let xhl = t.xsc_pct.first().copied().unwrap_or(0.0);
        self.referred_ohms(&mut o, "x_series_from", xhl, zb_from, t, "from");
        o.insert("x_series_to".into(), json!(0.0));
        o.insert("terminal_map_from".into(), json!(from.terminal_map));
        o.insert("terminal_map_to".into(), json!(to.terminal_map));
        self.transformer_neutral_fields(&mut o, t, from, to);
        self.transformer_tap_fields(&mut o, t, from, to);
        if emit_no_load {
            self.transformer_no_load_fields(&mut o, t, from, s);
        }
        if warn_extras {
            self.transformer_extras_dropped(t, &TRANSFORMER_TWO_WINDING_ALLOWED_EXTRAS);
        }
        o.into()
    }

    fn center_tap(&mut self, t: &DistTransformer) -> Value {
        let from = &t.windings[0];
        let (w2, w3) = (&t.windings[1], &t.windings[2]);
        let common = center_tap_common_terminal(w2, w3);
        let r_neutral = self.center_tap_neutral(t, "r_neutral", w2.r_neutral, w3.r_neutral);
        let x_neutral = self.center_tap_neutral(t, "x_neutral", w2.x_neutral, w3.x_neutral);
        if (w2.tap - w3.tap).abs() > 1e-9 {
            let mut details = Map::new();
            details.insert("from_tap".into(), json!(from.tap));
            details.insert("secondary_taps".into(), json!([w2.tap, w3.tap]));
            details.insert("emitted_secondary_tap".into(), json!(w2.tap));
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_CENTER_TAP_TAP_COLLAPSED,
                format!(
                    "transformer {}: center tap secondary half winding taps ({}, {}) differ; emitted the first half tap",
                    t.name, w2.tap, w3.tap
                ),
                details,
            );
        }
        let to = center_tap_to_winding(w2, w3, &common, from.s_rating, r_neutral, x_neutral);
        if w2.s_rating.to_bits() != from.s_rating.to_bits()
            || w3.s_rating.to_bits() != from.s_rating.to_bits()
        {
            let mut details = Map::new();
            details.insert("from_s_rating".into(), json!(from.s_rating));
            details.insert("half_s_ratings".into(), json!([w2.s_rating, w3.s_rating]));
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_CENTER_TAP_RATING_COLLAPSED,
                format!(
                    "transformer {}: center tap half winding s_ratings ({}, {}) differ \
                     from the primary's {}; BMOPF carries one transformer rating, and \
                     the first secondary half rating is used for the to-side impedance base",
                    t.name, w2.s_rating, w3.s_rating, from.s_rating
                ),
                details,
            );
        }
        let s = from.s_rating;
        let zb_from = winding_base(from);
        let zb_to = winding_base(w2);
        if t.xsc_pct.is_empty() {
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_MISSING_XSC,
                format!(
                    "transformer {}: xsc_pct is empty; emitted x_series_from=0",
                    t.name
                ),
                Map::new(),
            );
        }
        let (x_from_pct, x_to_pct) = self.center_tap_leakage_percentages(t);

        let mut o = Map::new();
        o.insert("bus_from".into(), json!(from.bus));
        o.insert("bus_to".into(), json!(to.bus));
        o.insert("s_rating".into(), self.num(s, "transformer s_rating"));
        o.insert(
            "v_nom_from".into(),
            self.num(from.v_ref, "transformer v_nom_from"),
        );
        o.insert(
            "v_nom_to".into(),
            self.num(to.v_ref, "transformer v_nom_to"),
        );
        self.referred_ohms(&mut o, "r_series_from", from.r_pct, zb_from, t, "from");
        self.referred_ohms(&mut o, "r_series_to", w2.r_pct, zb_to, t, "to");
        self.referred_ohms(&mut o, "x_series_from", x_from_pct, zb_from, t, "from");
        self.referred_ohms(&mut o, "x_series_to", x_to_pct, zb_to, t, "to");
        o.insert("terminal_map_from".into(), json!(from.terminal_map));
        o.insert("terminal_map_to".into(), json!(to.terminal_map));
        self.transformer_neutral_fields(&mut o, t, from, &to);
        self.transformer_tap_fields(&mut o, t, from, &to);
        self.transformer_no_load_fields(&mut o, t, from, s);
        self.transformer_extras_dropped(t, &TRANSFORMER_TWO_WINDING_ALLOWED_EXTRAS);
        o.into()
    }

    /// The lumped series resistance on the wye base, in ohms. Each winding
    /// holds its percent resistance on its own rating base, so each term is
    /// `r_pct / 100 * v_wye^2 / s_rating`. A rating that is not positive
    /// makes its term undefined; that term drops with a warning, so the
    /// output keeps the resistance of the other winding instead of an
    /// infinity that `num` would then emit as a lossless zero.
    fn referred_resistance(
        &mut self,
        t: &DistTransformer,
        from: &DistWinding,
        to: &DistWinding,
        v_wye2: f64,
    ) -> f64 {
        let mut total = 0.0;
        for (side, w) in [("from", from), ("to", to)] {
            if w.s_rating > 0.0 && w.s_rating.is_finite() {
                total += w.r_pct / w.s_rating;
            } else if w.r_pct != 0.0 {
                self.diagnostic(
                    &C::EMIT_BMOPF_FIELD_DROPPED,
                    format!("transformer {}", t.name),
                    format!(
                        "transformer {}: the `{side}` winding rating is not positive, so its \
                     resistance has no base to refer to; the term is dropped from r_series",
                        t.name
                    ),
                    Map::new(),
                );
            }
        }
        total / 100.0 * v_wye2
    }

    /// Emit one series impedance field from a percent on `base`, or drop the
    /// field with a warning when the rating leaves that base undefined.
    fn referred_ohms(
        &mut self,
        o: &mut Map<String, Value>,
        key: &str,
        pct: f64,
        base: Option<f64>,
        t: &DistTransformer,
        side: &str,
    ) {
        match base {
            Some(zb) => {
                let value = self.num(pct / 100.0 * zb, key);
                o.insert(key.into(), value);
            }
            None => self.diagnostic(
                &C::EMIT_BMOPF_FIELD_DROPPED,
                format!("transformer {}", t.name),
                format!(
                    "transformer {}: the `{side}` winding rating is not positive, so its \
                 percent impedance has no base to refer to; `{key}` is dropped from \
                 the output",
                    t.name
                ),
                Map::new(),
            ),
        }
    }

    fn center_tap_leakage_percentages(&mut self, t: &DistTransformer) -> (f64, f64) {
        let (x_from_pct, x_to_pct) = center_tap_star_percentages(&t.xsc_pct);
        if x_from_pct.is_finite()
            && x_to_pct.is_finite()
            && x_from_pct >= -1e-12
            && x_to_pct >= -1e-12
        {
            return (x_from_pct.max(0.0), x_to_pct.max(0.0));
        }
        let xhl = t.xsc_pct.first().copied().unwrap_or(0.0);
        let emitted_from = if xhl.is_finite() { xhl.max(0.0) } else { 0.0 };
        let mut details = Map::new();
        details.insert("xsc_pct".into(), json!(&t.xsc_pct));
        details.insert("star_percentages".into(), json!([x_from_pct, x_to_pct]));
        details.insert("emitted_percentages".into(), json!([emitted_from, 0.0]));
        self.transformer_diagnostic(
            t,
            &C::EMIT_BMOPF_TRANSFORMER_CENTER_TAP_LEAKAGE_UNREPRESENTABLE,
            format!(
                "transformer {}: center tap leakage star arms ({x_from_pct}, {x_to_pct}) \
                 are not representable as nonnegative BMOPF fields; emitted xhl on the \
                 from side and zero on the to side",
                t.name
            ),
            details,
        );
        (emitted_from, 0.0)
    }

    /// Both three phase subtypes use the schema's lumped form: one
    /// `r_series`/`x_series` pair referred to the wye winding's base (the
    /// schema has no split `_from`/`_to` fields for them).
    fn three_phase(&mut self, t: &DistTransformer, wye_idx: usize) -> Value {
        let from = &t.windings[0];
        let to = &t.windings[1];
        let s = from.s_rating;
        let mut o = Map::new();
        o.insert("bus_from".into(), json!(from.bus));
        o.insert("bus_to".into(), json!(to.bus));
        o.insert("s_rating".into(), self.num(s, "transformer s_rating"));
        o.insert(
            "v_nom_from".into(),
            self.num(from.v_ref, "transformer v_nom_from"),
        );
        o.insert(
            "v_nom_to".into(),
            self.num(to.v_ref, "transformer v_nom_to"),
        );
        if t.xsc_pct.is_empty() {
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_MISSING_XSC,
                format!(
                    "transformer {}: xsc_pct is empty; emitted x_series=0",
                    t.name,
                ),
                Map::new(),
            );
        }
        let xhl = t.xsc_pct.first().copied().unwrap_or(0.0);
        let wye = &t.windings[wye_idx];
        let v_wye2 = wye.v_ref * wye.v_ref;
        // Each winding's percent resistance is on its own rating base; refer
        // both to the wye side before lumping (identical to the plain sum
        // when the ratings match). XHL is on the first winding's base.
        let r_series = self.referred_resistance(t, from, to, v_wye2);
        o.insert(
            "r_series".into(),
            self.num(r_series, "transformer r_series"),
        );
        // XHL is a percent on the first winding's rating base. That base is
        // the same one `referred_resistance` guards, so guard it here too: an
        // unusable rating must not reach the output as a zero reactance.
        let x_base = base_impedance(wye.v_ref, s);
        self.referred_ohms(&mut o, "x_series", xhl, x_base, t, "from");
        o.insert("terminal_map_from".into(), json!(from.terminal_map));
        o.insert("terminal_map_to".into(), json!(to.terminal_map));
        self.transformer_neutral_fields(&mut o, t, from, to);
        self.transformer_tap_fields(&mut o, t, from, to);
        self.transformer_no_load_fields(&mut o, t, from, s);
        self.transformer_extras_dropped(t, &TRANSFORMER_TWO_WINDING_ALLOWED_EXTRAS);
        o.into()
    }

    fn n_winding(&mut self, t: &DistTransformer) -> Value {
        let s = t
            .extras
            .get("bmopf_power_base")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| t.windings.first().map_or(f64::NAN, |w| w.s_rating));
        let mut o = Map::new();
        o.insert("s_rating".into(), self.num(s, "transformer s_rating"));
        let windings: Vec<Value> = t
            .windings
            .iter()
            .enumerate()
            .map(|(idx, w)| {
                let mut wj = Map::new();
                wj.insert("bus".into(), json!(w.bus));
                wj.insert("terminal_map".into(), json!(w.terminal_map));
                wj.insert(
                    "v_nom".into(),
                    self.num(
                        crate::transformer::calc_coil_voltage(t, idx),
                        "transformer winding v_nom",
                    ),
                );
                wj.insert(
                    "configuration".into(),
                    json!(match w.conn {
                        DistWindingConn::Wye => "WYE",
                        DistWindingConn::Delta => "DELTA",
                    }),
                );
                let zbase = crate::transformer::calc_winding_impedance_base(t, idx, w.s_rating)
                    .unwrap_or(f64::NAN);
                wj.insert(
                    "r_winding".into(),
                    self.num(w.r_pct / 100.0 * zbase, "transformer winding r_winding"),
                );
                wj.insert("s_rating".into(), self.num(w.s_rating, "winding s_rating"));
                wj.insert("tap_ratio".into(), self.num(w.tap, "winding tap_ratio"));
                if crate::transformer::calc_stated_neutral_grounding(w)
                    == crate::transformer::WindingNeutralGrounding::Floating
                {
                    self.warn(&C::EMIT_BMOPF_FIELD_DROPPED, format!("transformer {} winding {idx}: open OpenDSS neutral has no internal impedance branch; neutral impedance fields omitted", t.name));
                } else {
                    // The schema takes nonnegative winding neutral fields,
                    // as the two-winding subtypes do.
                    for (key, value) in [("r_neutral", w.r_neutral), ("x_neutral", w.x_neutral)] {
                        let Some(value) = value else { continue };
                        if value.is_finite() && value >= 0.0 {
                            wj.insert(key.into(), json!(value));
                        } else {
                            let mut details = Map::new();
                            details.insert("field".into(), json!(key));
                            details.insert("winding".into(), json!(idx));
                            details.insert("value".into(), json!(value));
                            self.transformer_diagnostic(
                                t,
                                &C::EMIT_BMOPF_TRANSFORMER_NEUTRAL_DROPPED,
                                format!(
                                    "transformer {} winding {idx}: {key}={value} is not a nonnegative finite BMOPF neutral impedance; dropped",
                                    t.name
                                ),
                                details,
                            );
                        }
                    }
                }
                if let Some(metadata) = t.extras.get("bmopf_winding_metadata").and_then(|v| v.get(idx.to_string())).and_then(Value::as_object) {
                    for (key, value) in metadata { wj.insert(key.clone(), value.clone()); }
                }
                if let Some(delta_roll) = bmopf_delta_roll(t, idx, w) {
                    wj.insert("delta_roll".into(), json!(delta_roll));
                }
                Value::Object(wj)
            })
            .collect();
        o.insert("windings".into(), Value::Array(windings));
        let base_z = (!t.windings.is_empty())
            .then(|| crate::transformer::calc_winding_impedance_base(t, 0, s))
            .flatten()
            .unwrap_or(f64::NAN);
        let x_sc = self.n_winding_x_sc(t, base_z);
        o.insert("x_sc".into(), Value::Object(x_sc));
        if let Some(first) = t.windings.first() {
            self.transformer_no_load_fields(&mut o, t, first, s);
        }
        self.transformer_extras_dropped(t, &TRANSFORMER_NO_LOAD_ALLOWED_EXTRAS);
        o.into()
    }

    /// The `x_sc` pair table for an n_winding transformer. The winding count
    /// is model input, so the quadratic pair expansion is capped at
    /// [`MAX_DIM`] with a diagnostic.
    fn n_winding_x_sc(&mut self, t: &DistTransformer, base_z: f64) -> Map<String, Value> {
        let mut x_sc = Map::new();
        let n_windings = t.windings.len();
        if n_windings > MAX_DIM {
            let mut details = Map::new();
            details.insert("windings".into(), json!(n_windings));
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_WINDINGS_CLAMPED,
                format!(
                    "transformer {}: {n_windings} windings exceed the supported \
                     maximum of {MAX_DIM}; x_sc pairs beyond it are dropped",
                    t.name
                ),
                details,
            );
        }
        for (idx, (i, j)) in pair_keys(n_windings.min(MAX_DIM)).into_iter().enumerate() {
            let x_pct = t.xsc_pct.get(idx).copied().unwrap_or_else(|| {
                let mut details = Map::new();
                details.insert("winding_pair".into(), json!(format!("{}_{}", i + 1, j + 1)));
                self.transformer_diagnostic(
                    t,
                    &C::EMIT_BMOPF_TRANSFORMER_MISSING_XSC,
                    format!(
                        "transformer {}: missing x_sc for winding pair {}_{}; emitted 0",
                        t.name,
                        i + 1,
                        j + 1
                    ),
                    details,
                );
                0.0
            });
            x_sc.insert(
                format!("{}_{}", i + 1, j + 1),
                self.num(x_pct / 100.0 * base_z, "transformer x_sc"),
            );
        }
        x_sc
    }

    /// A three phase wye-wye unit becomes one single_phase entry per phase
    /// (`name_1`..), each at line to neutral voltage and a third of the
    /// rating. That keeps the impedance base v^2/s, so the percent values
    /// carry over unchanged. The public IEEE13 example records the line to
    /// line voltage on its decomposed units instead; both are self
    /// consistent, they differ in the v_ref convention.
    fn decompose_wye_wye(&mut self, t: &DistTransformer) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        let (from, to) = (&t.windings[0], &t.windings[1]);
        for k in 0..t.phases {
            let per = |w: &DistWinding| {
                let neutral = w.terminal_map.last().cloned().unwrap_or_default();
                DistWinding {
                    bus: w.bus.clone(),
                    terminal_map: vec![w.terminal_map[k].clone(), neutral],
                    conn: DistWindingConn::Wye,
                    v_ref: crate::electrical::calc_wye_phase_voltage(w.v_ref),
                    s_rating: w.s_rating / 3.0,
                    r_pct: w.r_pct,
                    tap: w.tap,
                    r_neutral: if k == 0 { w.r_neutral } else { None },
                    x_neutral: if k == 0 { w.x_neutral } else { None },
                }
            };
            let f = per(from);
            let to_1 = per(to);
            let mut t1 = t.clone();
            t1.windings = vec![f.clone(), to_1.clone()];
            t1.phases = 1;
            split_no_load_extras(&mut t1, t.phases);
            let v = self.two_winding(&t1, &f, &to_1, 1.0, true, false);
            out.push((format!("{}_{}", t.name, k + 1), v));
        }
        let mut details = Map::new();
        details.insert("emitted_subtype".into(), json!("single_phase"));
        details.insert("units".into(), json!(t.phases));
        self.transformer_diagnostic(
            t,
            &C::EMIT_BMOPF_TRANSFORMER_WYE_WYE_DECOMPOSED,
            format!(
                "transformer {}: three phase wye-wye decomposed into {} single_phase units",
                t.name, t.phases
            ),
            details,
        );
        self.transformer_extras_dropped(t, &TRANSFORMER_TWO_WINDING_ALLOWED_EXTRAS);
        out
    }

    fn transformer_tap_fields(
        &mut self,
        o: &mut Map<String, Value>,
        t: &DistTransformer,
        from: &DistWinding,
        to: &DistWinding,
    ) {
        if to.tap.abs() <= 1e-12 {
            if (from.tap - 1.0).abs() > 1e-12 || (to.tap - 1.0).abs() > 1e-12 {
                let mut details = Map::new();
                details.insert("from_tap".into(), json!(from.tap));
                details.insert("to_tap".into(), json!(to.tap));
                self.transformer_diagnostic(
                    t,
                    &C::EMIT_BMOPF_TRANSFORMER_TAP_DROPPED,
                    format!(
                        "transformer {}: to-side tap {} cannot form a finite BMOPF ratio; dropped",
                        t.name, to.tap
                    ),
                    details,
                );
            }
        } else {
            let tap = from.tap / to.tap;
            if (tap - 1.0).abs() > 1e-12 || t.extras.contains_key("tap") {
                o.insert("tap".into(), self.num(tap, "transformer tap"));
            }
        }
        for key in ["tap_min", "tap_max"] {
            if let Some(v) = extras_number(&t.extras, key) {
                o.insert(key.into(), self.num(v, &format!("transformer {key}")));
            }
        }
    }

    fn warn_nonuniform_per_phase_taps(&mut self, t: &DistTransformer) {
        let Some(tm_set) = t.extras.get("pmd_tm_set").and_then(Value::as_array) else {
            return;
        };
        for (idx, raw) in tm_set.iter().enumerate() {
            let Some(taps) = tap_values(raw) else {
                continue;
            };
            let Some(first) = taps.first().copied() else {
                continue;
            };
            if taps.iter().any(|tap| (tap - first).abs() > 1e-9) {
                let mut details = Map::new();
                details.insert("winding".into(), json!(idx + 1));
                details.insert("source_taps".into(), json!(taps));
                details.insert("emitted_winding_tap".into(), json!(first));
                self.transformer_diagnostic(
                    t,
                    &C::EMIT_BMOPF_TRANSFORMER_PER_PHASE_TAP_COLLAPSED,
                    format!(
                        "transformer {}: winding {} has non-uniform per phase taps; emitted the first phase tap",
                        t.name,
                        idx + 1
                    ),
                    details,
                );
            }
        }
    }

    fn transformer_neutral_fields(
        &mut self,
        o: &mut Map<String, Value>,
        t: &DistTransformer,
        from: &DistWinding,
        to: &DistWinding,
    ) {
        for (side, winding) in [("from", from), ("to", to)] {
            let resistance = format!("r_neutral_{side}");
            let reactance = format!("x_neutral_{side}");
            self.transformer_neutral_field(o, t, &resistance, winding.r_neutral);
            if crate::transformer::calc_stated_neutral_grounding(winding)
                == crate::transformer::WindingNeutralGrounding::Floating
            {
                if let Some(x) = winding.x_neutral {
                    self.warn(&C::EMIT_BMOPF_TRANSFORMER_NEUTRAL_DROPPED,
                        format!("transformer {}: {reactance}={x} omitted with the open neutral encoded by negative {resistance}", t.name));
                }
            } else {
                self.transformer_neutral_field(o, t, &reactance, winding.x_neutral);
            }
        }
    }

    fn transformer_neutral_field(
        &mut self,
        o: &mut Map<String, Value>,
        t: &DistTransformer,
        key: &str,
        value: Option<f64>,
    ) {
        let Some(v) = value else {
            return;
        };
        if v.is_finite() && v >= 0.0 {
            o.insert(key.into(), json!(v));
        } else {
            let mut details = Map::new();
            details.insert("field".into(), json!(key));
            details.insert("value".into(), json!(v));
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_NEUTRAL_DROPPED,
                format!(
                    "transformer {}: {key}={v} is not a nonnegative finite BMOPF neutral impedance; dropped",
                    t.name
                ),
                details,
            );
        }
    }

    fn center_tap_neutral(
        &mut self,
        t: &DistTransformer,
        field: &str,
        a: Option<f64>,
        b: Option<f64>,
    ) -> Option<f64> {
        if let (Some(a), Some(b)) = (a, b) {
            let mut details = Map::new();
            details.insert("field".into(), json!(field));
            details.insert("values".into(), json!([a, b]));
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_CENTER_TAP_NEUTRAL_COLLAPSED,
                format!(
                    "transformer {}: center tap secondary has two {field} values ({a}, {b}); emitted the first",
                    t.name
                ),
                details,
            );
        }
        a.or(b)
    }

    fn warn_unrepresented_neutral_fields(&mut self, t: &DistTransformer, target: &str) {
        for (idx, w) in t.windings.iter().enumerate() {
            if w.r_neutral.is_some() || w.x_neutral.is_some() {
                let mut details = Map::new();
                details.insert("target".into(), json!(target));
                details.insert("winding".into(), json!(idx + 1));
                self.transformer_diagnostic(
                    t,
                    &C::EMIT_BMOPF_TRANSFORMER_NEUTRAL_DROPPED,
                    format!(
                        "transformer {} winding {}: neutral impedance has no {target} field; dropped",
                        t.name,
                        idx + 1
                    ),
                    details,
                );
            }
        }
    }

    fn transformer_no_load_fields(
        &mut self,
        o: &mut Map<String, Value>,
        t: &DistTransformer,
        _from: &DistWinding,
        s: f64,
    ) {
        if let Some(shunt) = t.extras.get("no_load_shunt") {
            o.insert("no_load_shunt".into(), shunt.clone());
            return;
        }
        if t.extras.contains_key("g_no_load") || t.extras.contains_key("b_no_load") {
            for key in ["g_no_load", "b_no_load"] {
                if let Some(value) = t.extras.get(key) {
                    o.insert(key.into(), value.clone());
                }
            }
            return;
        }
        let loss = extras_number(&t.extras, "%noloadloss");
        let imag = extras_number(&t.extras, "%imag");
        if loss.is_none() && imag.is_none() {
            return;
        }
        // OpenDSS places the exciting branch on physical winding 2. Its
        // terminal admittance includes the winding tap and the per-coil base.
        let voltage = t
            .windings
            .get(1)
            .map(|w| crate::transformer::calc_coil_voltage(t, 1) * w.tap);
        if let Some(voltage) = voltage
            && let Some(y_base) =
                crate::electrical::calc_admittance_base(voltage, s / t.phases.max(1) as f64)
            && loss.is_none_or(|v| v >= 0.0)
            && imag.is_none_or(|v| v >= 0.0)
        {
            o.insert(
                "no_load_shunt".into(),
                json!({
                    "winding": 2,
                    "g": loss.unwrap_or(0.0) / 100.0 * y_base,
                    "b": -imag.unwrap_or(0.0) / 100.0 * y_base,
                }),
            );
        } else {
            let details = Map::from_iter([("field".into(), json!("no_load_shunt"))]);
            self.transformer_diagnostic(t, &C::EMIT_BMOPF_TRANSFORMER_NO_LOAD_SHUNT_UNCONVERTIBLE,
                format!("transformer {}: no-load percentages require nonnegative values, a positive power base and a positive winding-2 coil voltage", t.name), details);
        }
    }

    fn transformer_extras_dropped(&mut self, t: &DistTransformer, allowed: &[&str]) {
        for key in t.extras.keys() {
            if key == "bmopf_subtype" || key == "tap" || allowed.contains(&key.as_str()) {
                continue;
            }
            let mut details = Map::new();
            details.insert("field".into(), json!(key));
            self.transformer_diagnostic(
                t,
                &C::EMIT_BMOPF_TRANSFORMER_EXTRA_DROPPED,
                format!(
                    "transformer {}: `{key}` has no place in the BMOPF schema; dropped from the output",
                    t.name
                ),
                details,
            );
        }
    }

    /// Emits a matrix whose `_1_1` entry the schema requires; an empty one
    /// becomes `dim` by `dim` zeros so the required key exists. `dim` derives
    /// from a sibling matrix's row count, which model input controls, so the
    /// dense zero fill is capped at [`MAX_DIM`].
    fn required_matrix(
        &mut self,
        o: &mut Map<String, Value>,
        prefix: &str,
        m: &ConductorMatrix,
        dim: usize,
        name: &str,
    ) {
        if m.is_empty() {
            let dim = if dim > MAX_DIM {
                self.warn(
                    &C::EMIT_BMOPF_VALUE_CLAMPED,
                    format!(
                        "{name}: {prefix} dimension {dim} exceeds the supported \
                     maximum of {MAX_DIM}; zero matrix clamped"
                    ),
                );
                MAX_DIM
            } else {
                dim
            };
            self.flat_matrix(o, prefix, &vec![vec![0.0; dim]; dim], name);
        } else {
            self.flat_matrix(o, prefix, m, name);
        }
    }

    fn flat_matrix(
        &mut self,
        o: &mut Map<String, Value>,
        prefix: &str,
        m: &ConductorMatrix,
        name: &str,
    ) {
        for (i, row) in m.iter().enumerate() {
            for (j, &v) in row.iter().enumerate() {
                o.insert(
                    format!("{prefix}_{}_{}", i + 1, j + 1),
                    self.num(v, &format!("{name} {prefix}")),
                );
            }
        }
    }
}

fn insert_transformer(sub: &str, name: String, v: Value, map: &mut Map<String, Value>) {
    map.entry(sub.to_string())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .expect("subtype maps are objects")
        .insert(name, v);
}

/// Spells the two-winding tap ratio the way the schema names it.
///
/// The emitters spell it `tap`; the schema declares `tap_ratio` on the two-winding
/// subtypes and on both regulator subtypes, so one name covers every
/// transformer that has a ratio. The value is unchanged: it is the multiplier
/// on the nameplate turns ratio in both spellings.
fn rename_tap_fields(by_subtype: &mut Map<String, Value>) {
    const RENAMED: [(&str, &str); 3] = [
        ("tap", "tap_ratio"),
        ("tap_min", "tap_ratio_min"),
        ("tap_max", "tap_ratio_max"),
    ];
    for subtype in ["single_phase", "center_tap", "wye_delta", "delta_wye"] {
        let Some(Value::Object(table)) = by_subtype.get_mut(subtype) else {
            continue;
        };
        for entry in table.values_mut() {
            let Value::Object(o) = entry else { continue };
            for (from, to) in RENAMED {
                if let Some(value) = o.remove(from) {
                    o.insert(to.to_string(), value);
                }
            }
        }
    }
}

/// Spell the generator, IBR and voltage source cost `energy_cost_rate`, the
/// name the schema declares; the model reads the older `cost` spelling too.
fn rename_cost_fields(doc: &mut Map<String, Value>) {
    for class in ["generator", "ibr", "voltage_source"] {
        let Some(table) = doc.get_mut(class).and_then(Value::as_object_mut) else {
            continue;
        };
        for record in table.values_mut().filter_map(Value::as_object_mut) {
            if let Some(cost) = record.remove("cost") {
                record.entry("energy_cost_rate").or_insert(cost);
            }
        }
    }
}

/// Spells the regulators' ratio the way the schema names it:
/// `voltage_ratio`, `voltage_ratio_min` and `voltage_ratio_max`, the regulated
/// over source voltage, in the record and in its `time_series` references.
/// The model keeps the ratio as `tap_ratio`, the name earlier BMOPF used.
fn rename_regulator_ratio_fields(by_subtype: &mut Map<String, Value>) {
    const RENAMED: [(&str, &str); 3] = [
        ("tap_ratio", "voltage_ratio"),
        ("tap_ratio_min", "voltage_ratio_min"),
        ("tap_ratio_max", "voltage_ratio_max"),
    ];
    for subtype in ["single_phase_autotransformer", "open_delta_regulator"] {
        let Some(Value::Object(table)) = by_subtype.get_mut(subtype) else {
            continue;
        };
        for entry in table.values_mut() {
            let Value::Object(o) = entry else { continue };
            for (from, to) in RENAMED {
                if let Some(value) = o.remove(from) {
                    o.insert(to.to_string(), value);
                }
                if let Some(Value::Object(refs)) = o.get_mut("time_series")
                    && let Some(value) = refs.remove(from)
                {
                    refs.insert(to.to_string(), value);
                }
            }
        }
    }
}

#[derive(Clone)]
struct SourceEmit {
    name: String,
    bus: String,
    terminal_map: Vec<String>,
    v_magnitude: Vec<f64>,
    v_angle: Vec<f64>,
    energy_cost_rate: Option<Vec<f64>>,
    extras: Extras,
    dropped_extras: Vec<(String, Extras)>,
}

impl From<&VoltageSource> for SourceEmit {
    fn from(source: &VoltageSource) -> Self {
        Self {
            name: source.name.clone(),
            bus: source.bus.clone(),
            terminal_map: source.terminal_map.clone(),
            v_magnitude: source.v_magnitude.clone(),
            v_angle: source.v_angle.clone(),
            energy_cost_rate: source.energy_cost_rate.clone(),
            extras: source.extras.clone(),
            dropped_extras: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct PhaseSource {
    label: String,
    magnitude: f64,
    angle: f64,
    neutral: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PhaseArrangement {
    Zero,
    Quadrature,
    Positive,
    Negative,
    AntiPhase,
    Incoherent,
}

fn bmopf_voltage_sources(net: &MulticonductorNetwork) -> Vec<SourceEmit> {
    let emitted: Vec<SourceEmit> = net.sources().iter().map(SourceEmit::from).collect();
    let bus_ids: BTreeMap<String, String> = net
        .buses()
        .iter()
        .map(|bus| (bus.id.to_ascii_lowercase(), bus.id.clone()))
        .collect();
    let mut by_bus: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, source) in emitted.iter().enumerate() {
        by_bus
            .entry(source.bus.to_ascii_lowercase())
            .or_default()
            .push(i);
    }

    let mut replacements = BTreeMap::new();
    let mut removed = BTreeSet::new();
    for (bus_key, indices) in by_bus.iter().filter(|(_, indices)| indices.len() > 1) {
        if let Some((keep, merged)) =
            merge_voltage_source_group(&emitted, indices, bus_ids.get(bus_key))
        {
            replacements.insert(keep, merged);
            removed.extend(indices.iter().copied().filter(|i| *i != keep));
        }
    }

    emitted
        .into_iter()
        .enumerate()
        .filter_map(|(i, source)| {
            if removed.contains(&i) {
                None
            } else {
                Some(replacements.remove(&i).unwrap_or(source))
            }
        })
        .collect()
}

fn merge_voltage_source_group(
    sources: &[SourceEmit],
    indices: &[usize],
    bus_id: Option<&String>,
) -> Option<(usize, SourceEmit)> {
    let mut sorted = indices.to_vec();
    sorted.sort_by(|a, b| sources[*a].name.cmp(&sources[*b].name));

    let mut phases = Vec::new();
    let mut seen = BTreeSet::new();
    for index in &sorted {
        let source = &sources[*index];
        if source.energy_cost_rate.is_some() || source_has_bounds_or_cost(&source.extras) {
            return None;
        }
        let (rank, phase) = single_phase_source(source)?;
        if !seen.insert(rank) {
            return None;
        }
        phases.push((rank, phase));
    }

    if phases.len() < 2 {
        return None;
    }
    phases.sort_by_key(|(rank, _)| *rank);

    let neutral = phases.first()?.1.neutral.clone();
    if phases.iter().any(|(_, phase)| phase.neutral != neutral) {
        return None;
    }

    match phase_arrangement(phases.iter().map(|(_, phase)| phase.angle)) {
        PhaseArrangement::Zero | PhaseArrangement::Positive | PhaseArrangement::Negative => {}
        PhaseArrangement::Quadrature
        | PhaseArrangement::AntiPhase
        | PhaseArrangement::Incoherent => {
            return None;
        }
    }

    let keep = sorted
        .iter()
        .copied()
        .find(|i| sources[*i].name == "source")
        .unwrap_or(sorted[0]);
    let mut merged = sources[keep].clone();
    if let Some(bus_id) = bus_id {
        merged.bus.clone_from(bus_id);
    }
    merged.terminal_map = phases
        .iter()
        .map(|(_, phase)| phase.label.clone())
        .collect();
    merged.v_magnitude = phases.iter().map(|(_, phase)| phase.magnitude).collect();
    merged.v_angle = phases.iter().map(|(_, phase)| phase.angle).collect();
    if let Some(neutral) = neutral {
        merged.terminal_map.push(neutral);
        merged.v_magnitude.push(0.0);
        merged.v_angle.push(0.0);
    }
    merged.dropped_extras = sorted
        .iter()
        .copied()
        .filter(|i| *i != keep)
        .map(|i| (sources[i].name.clone(), sources[i].extras.clone()))
        .collect();
    Some((keep, merged))
}

fn source_has_bounds_or_cost(extras: &Extras) -> bool {
    [
        "p_min",
        "p_max",
        "q_min",
        "q_max",
        "cost",
        "energy_cost_rate",
    ]
    .iter()
    .any(|key| extras.contains_key(*key))
}

fn single_phase_source(source: &SourceEmit) -> Option<(usize, PhaseSource)> {
    let mut phase = None;
    let mut neutral = None;
    for (i, label) in source.terminal_map.iter().enumerate() {
        if let Some(rank) = phase_rank(label) {
            if phase.replace((rank, label.clone(), i)).is_some() {
                return None;
            }
        } else if neutral.replace(label.clone()).is_some() {
            return None;
        }
    }
    let (rank, label, index) = phase?;
    Some((
        rank,
        PhaseSource {
            label,
            magnitude: *source.v_magnitude.get(index)?,
            angle: *source.v_angle.get(index)?,
            neutral,
        },
    ))
}

fn phase_rank(label: &str) -> Option<usize> {
    match label {
        "1" | "a" | "A" => Some(0),
        "2" | "b" | "B" => Some(1),
        "3" | "c" | "C" => Some(2),
        _ => None,
    }
}

fn phase_arrangement(angles: impl IntoIterator<Item = f64>) -> PhaseArrangement {
    let angles: Vec<f64> = angles.into_iter().collect();
    if angles.len() < 2 {
        return PhaseArrangement::Incoherent;
    }
    if angles.len() == 2 {
        return separation_of_diff(angles[0] - angles[1]);
    }
    let mut arrangement = None;
    for i in 0..angles.len() {
        let next = (i + 1) % angles.len();
        let current = separation_of_diff(angles[i] - angles[next]);
        if current == PhaseArrangement::Incoherent {
            return PhaseArrangement::Incoherent;
        }
        if let Some(previous) = arrangement {
            if previous != current {
                return PhaseArrangement::Incoherent;
            }
        } else {
            arrangement = Some(current);
        }
    }
    arrangement.unwrap_or(PhaseArrangement::Incoherent)
}

fn separation_of_diff(diff: f64) -> PhaseArrangement {
    let diff = wrap_pi(diff);
    let adiff = diff.abs();
    if adiff <= PI / 6.0 {
        PhaseArrangement::Zero
    } else if (adiff - FRAC_PI_2).abs() <= PI / 12.0 {
        PhaseArrangement::Quadrature
    } else if (adiff - TAU / 3.0).abs() <= PI / 6.0 {
        if diff > 0.0 {
            PhaseArrangement::Positive
        } else {
            PhaseArrangement::Negative
        }
    } else if (adiff - PI).abs() <= PI / 12.0 {
        PhaseArrangement::AntiPhase
    } else {
        PhaseArrangement::Incoherent
    }
}

fn wrap_pi(angle: f64) -> f64 {
    let wrapped = (angle + PI).rem_euclid(TAU) - PI;
    if (wrapped + PI).abs() < f64::EPSILON {
        PI
    } else {
        wrapped
    }
}

enum Kind {
    SinglePhase,
    /// Two windings already in the shared single_phase/center_tap shape,
    /// emitted under the named subtype.
    SinglePhaseShape(&'static str),
    /// A dss classified step voltage regulator, emitted under the
    /// `single_phase_autotransformer` subtype of the BMOPFTools schema
    /// extension.
    Autotransformer,
    /// One line to line leg of a dss classified open delta regulator bank;
    /// two legs merge into one `open_delta_regulator` object.
    OpenDeltaLeg,
    CenterTap,
    WyeDelta,
    DeltaWye,
    WyeWye3,
    NWinding,
    Unsupported(String),
}

fn classify(t: &DistTransformer) -> Kind {
    // A network read from BMOPF records its subtype; trust it so writing
    // back reproduces the grouping (center tap reads as two windings).
    // An unknown or shape mismatched subtype falls through to the shape
    // based classification below.
    if let Some(sub) = t.extras.get("bmopf_subtype").and_then(|v| v.as_str()) {
        if t.windings.len() == 2 {
            match sub {
                "single_phase" => return Kind::SinglePhase,
                "center_tap" => return Kind::SinglePhaseShape("center_tap"),
                "wye_delta" => return Kind::WyeDelta,
                "delta_wye" => return Kind::DeltaWye,
                "single_phase_autotransformer" => return Kind::Autotransformer,
                "open_delta_regulator" => return Kind::OpenDeltaLeg,
                _ => {}
            }
        }
        if sub == "n_winding" && t.windings.len() >= 2 {
            return Kind::NWinding;
        }
    }
    let conns: Vec<DistWindingConn> = t.windings.iter().map(|w| w.conn).collect();
    match (t.phases, conns.as_slice()) {
        // single_phase covers the plain 1-phase unit in every conn pairing:
        // a delta winding here is one wired line to line (an open wye or
        // open delta leg, or both legs of a fixed tap open delta bank). The
        // single_phase shape holds it: two phase terminals, no conn
        // discriminator, and the line to line v_ref makes the per winding
        // impedance base v^2/s already right — which reads the same for one
        // delta winding or two.
        (
            1,
            [
                DistWindingConn::Wye | DistWindingConn::Delta,
                DistWindingConn::Wye | DistWindingConn::Delta,
            ],
        ) => Kind::SinglePhase,
        (
            1,
            [
                DistWindingConn::Wye,
                DistWindingConn::Wye,
                DistWindingConn::Wye,
            ],
        ) => {
            // The compact center-tap subtype has one shared secondary
            // leakage arm, so its two primary-to-secondary tests must
            // agree. Keep unequal tests (including explicit zero) in the
            // general pair table instead of silently symmetrizing them.
            let xhl = t.xsc_pct.first().copied().unwrap_or(0.0);
            let xht = t.xsc_pct.get(1).copied().unwrap_or(xhl);
            // Reconstructing the two equal tests from a PMD star network
            // can separate them by a few rounding units. Use only a relative
            // allowance so even a very small nonzero test differs from zero.
            if (xhl - xht).abs() > 8.0 * f64::EPSILON * xhl.abs().max(xht.abs()) {
                Kind::NWinding
            } else {
                Kind::CenterTap
            }
        }
        (3, [DistWindingConn::Wye, DistWindingConn::Delta]) => Kind::WyeDelta,
        (3, [DistWindingConn::Delta, DistWindingConn::Wye]) => Kind::DeltaWye,
        // A closed delta pair needs both coil rings and their shared orientation.
        (3, [DistWindingConn::Delta, DistWindingConn::Delta]) => Kind::NWinding,
        // The decomposition indexes terminal_map[phase] and takes the last
        // entry as the neutral; anything else is not safely decomposable.
        (3, [DistWindingConn::Wye, DistWindingConn::Wye])
            if t.windings
                .iter()
                .all(|w| w.terminal_map.len() == t.phases + 1) =>
        {
            Kind::WyeWye3
        }
        (3, [DistWindingConn::Wye, DistWindingConn::Wye]) => Kind::Unsupported(
            "three phase wye-wye whose terminal maps do not list each phase plus a neutral".into(),
        ),
        (_, _) if t.windings.len() >= 3 => Kind::NWinding,
        _ => Kind::Unsupported(format!(
            "{} phase with {} windings ({:?})",
            t.phases,
            t.windings.len(),
            conns
        )),
    }
}

/// Normalize a raw profile into BMOPF's multiplicative time-series shape.
/// PMD's source ID is provenance, while nonzero offset and `replace=true`
/// change profile semantics and cannot be represented by BMOPF.
#[cfg(test)]
fn normalized_bmopf_time_series(value: &Value) -> Option<(Value, Option<Value>)> {
    normalized_bmopf_time_series_for_source(value, false)
}

fn normalized_bmopf_time_series_for_source(
    value: &Value,
    is_pmd: bool,
) -> Option<(Value, Option<Value>)> {
    let mut profile = value.as_object()?.clone();
    // Only complete, finite factors can become active BMOPF profiles.
    // Invalid or unsupported records remain verbatim in extras.
    let values = profile.get("values")?.as_array()?;
    if values.is_empty()
        || values
            .iter()
            .any(|value| value.as_f64().is_none_or(|value| !value.is_finite()))
        || profile
            .get("description")
            .is_some_and(|value| !value.is_string())
    {
        return None;
    }
    let steps = values.len();
    let source_id = profile.remove("source_id");
    let offset = profile.remove("offset");
    let replace = profile.remove("replace");

    let offset_is_default = offset
        .as_ref()
        .is_none_or(|value| value.as_f64() == Some(0.0));
    // PMD defines replace=true when omitted, even if source_id and offset
    // are absent. Require an explicit false for every PMD-origin profile.
    let replace_is_default = if is_pmd {
        replace.as_ref().and_then(Value::as_bool) == Some(false)
    } else {
        match replace.as_ref() {
            Some(value) => value.as_bool() == Some(false),
            None => source_id.is_none() && offset.is_none(),
        }
    };
    // BMOPF accepts numeric offsets in seconds. PMD numeric axes are
    // expressed in hours; timestamp/string axes cannot be represented and
    // therefore make the complete profile source-only. Keep integer axes
    // exact where possible instead of routing them through f64.
    if let Some(time) = profile.get("time").cloned() {
        let normalized = normalize_bmopf_time_axis(&time, is_pmd)?;
        if normalized.as_array()?.len() != steps {
            return None;
        }
        profile.insert("time".into(), normalized);
    }
    let allowed = ["values", "time", "description"];
    if !offset_is_default
        || !replace_is_default
        || profile.keys().any(|key| !allowed.contains(&key.as_str()))
    {
        return None;
    }

    let mut metadata = Map::new();
    if let Some(value) = source_id {
        metadata.insert("source_id".into(), value);
    }
    if let Some(value) = offset {
        metadata.insert("offset".into(), value);
    }
    if let Some(value) = replace {
        metadata.insert("replace".into(), value);
    }
    Some((
        Value::Object(profile),
        (!metadata.is_empty()).then_some(Value::Object(metadata)),
    ))
}

/// Convert a profile time axis to the numeric-seconds representation used
/// by BMOPF. The time axis is optional; when present it must be a numeric array.
/// PMD axes are in hours, while native BMOPF axes are already in seconds.
fn normalize_bmopf_time_axis(time: &Value, from_pmd: bool) -> Option<Value> {
    let values = time.as_array()?;
    if values.is_empty() {
        return None;
    }
    let mut normalized = Vec::with_capacity(values.len());
    for value in values {
        let number = value.as_number()?;
        let seconds = if from_pmd {
            if let Some(hours) = number.as_u64() {
                serde_json::Number::from(hours.checked_mul(3_600)?)
            } else if let Some(hours) = number.as_i64() {
                serde_json::Number::from(hours.checked_mul(3_600)?)
            } else {
                let seconds = number.as_f64()? * 3_600.0;
                serde_json::Number::from_f64(seconds)?
            }
        } else {
            // Validate native BMOPF seconds without changing their JSON
            // representation or introducing a floating-point round trip.
            if !number.as_f64()?.is_finite() {
                return None;
            }
            number.clone()
        };
        if !seconds.as_f64()?.is_finite() {
            return None;
        }
        normalized.push(Value::Number(seconds));
    }
    // Conversion can collapse adjacent floating-point steps. Check the
    // emitted axis, keeping integer comparisons exact above f64's ceiling.
    let increasing = normalized
        .windows(2)
        .all(|pair| compare_time_steps(&pair[0], &pair[1]) == Some(std::cmp::Ordering::Less));
    increasing.then_some(Value::Array(normalized))
}

fn bmopf_profiles_share_steps(left: &Value, right: &Value) -> bool {
    let count = |profile: &Value| {
        profile
            .get("values")
            .and_then(Value::as_array)
            .map(Vec::len)
    };
    count(left) == count(right)
        && match (left.get("time"), right.get("time")) {
            (None, None) => true,
            (Some(Value::Array(left)), Some(Value::Array(right))) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| same_time_step(left, right))
            }
            _ => false,
        }
}

// Time steps are identities, so use exact numeric comparisons, never a tolerance.
fn same_time_step(left: &Value, right: &Value) -> bool {
    compare_time_steps(left, right) == Some(std::cmp::Ordering::Equal)
}

fn compare_time_steps(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    if let (Some(left), Some(right)) = (left.as_i64(), right.as_i64()) {
        return Some(left.cmp(&right));
    }
    if let (Some(left), Some(right)) = (left.as_u64(), right.as_u64()) {
        return Some(left.cmp(&right));
    }
    let left_real = left.as_f64().filter(|value| value.is_finite())?;
    let right_real = right.as_f64().filter(|value| value.is_finite())?;
    let signed_real = |integer: i64, real: f64| {
        if integer < 0 {
            compare_unsigned_integer_real(integer.unsigned_abs(), -real).reverse()
        } else {
            compare_unsigned_integer_real(integer as u64, real)
        }
    };
    if let Some(left) = left.as_i64() {
        Some(signed_real(left, right_real))
    } else if let Some(left) = left.as_u64() {
        Some(compare_unsigned_integer_real(left, right_real))
    } else if let Some(right) = right.as_i64() {
        Some(signed_real(right, left_real).reverse())
    } else if let Some(right) = right.as_u64() {
        Some(compare_unsigned_integer_real(right, left_real).reverse())
    } else {
        left_real.partial_cmp(&right_real)
    }
}

fn compare_unsigned_integer_real(integer: u64, real: f64) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    if real < 0.0 {
        return Ordering::Greater;
    }
    // u64::MAX rounds to the exclusive upper bound 2^64 as f64. Check
    // before casting so a saturating conversion cannot make them equal.
    if real >= u64::MAX as f64 {
        return Ordering::Less;
    }
    match integer.cmp(&(real as u64)) {
        Ordering::Equal if real.fract() > 0.0 => Ordering::Less,
        order => order,
    }
}

/// Rebuild the value of an untyped object. One unnamed property alone is the
/// whole object as JSON text. Otherwise each named property is one field.
///
/// An unnamed property beside named ones has no field name, so this writer
/// cannot place it. It goes to `unplaced` for the caller to report, and the
/// named fields still reach the output; dropping the whole object over one
/// positional token would lose every field beside it.
fn raw_bmopf_value(u: &crate::model::UntypedObject, unplaced: &mut Vec<String>) -> Option<Value> {
    if let [(None, text)] = u.props.as_slice() {
        return serde_json::from_str(text).ok();
    }
    let mut o = Map::new();
    for (key, text) in &u.props {
        let Some(key) = key.as_ref() else {
            unplaced.push(text.clone());
            continue;
        };
        let value = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()));
        o.insert(key.clone(), value);
    }
    (!o.is_empty()).then_some(Value::Object(o))
}

fn extras_number(extras: &crate::model::Extras, key: &str) -> Option<f64> {
    let v = extras.get(key)?;
    v.as_f64()
        .or_else(|| v.as_i64().map(|v| v as f64))
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .filter(|v| v.is_finite())
}

fn tap_values(v: &Value) -> Option<Vec<f64>> {
    if let Some(items) = v.as_array() {
        let out: Vec<f64> = items.iter().filter_map(value_number).collect();
        Some(out)
    } else {
        value_number(v).map(|tap| vec![tap])
    }
}

fn value_number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_i64().map(|v| v as f64))
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .filter(|v| v.is_finite())
}

fn split_no_load_extras(t: &mut DistTransformer, phases: usize) {
    let phases = phases.max(1) as f64;
    for key in ["g_no_load", "b_no_load"] {
        if let Some(v) = extras_number(&t.extras, key) {
            t.extras.insert(key.into(), json!(v / phases));
        }
    }
}

fn center_tap_common_terminal(w2: &DistWinding, w3: &DistWinding) -> String {
    w2.terminal_map
        .iter()
        .find(|term| w3.terminal_map.contains(term))
        .cloned()
        .unwrap_or_default()
}

fn center_tap_to_winding(
    w2: &DistWinding,
    w3: &DistWinding,
    common: &str,
    s_rating: f64,
    r_neutral: Option<f64>,
    x_neutral: Option<f64>,
) -> DistWinding {
    let terminal_map = center_tap_terminal_map(w2, w3, common);
    DistWinding {
        bus: w2.bus.clone(),
        terminal_map,
        conn: DistWindingConn::Wye,
        v_ref: w2.v_ref,
        s_rating,
        r_pct: w2.r_pct,
        tap: w2.tap,
        r_neutral,
        x_neutral,
    }
}

fn center_tap_terminal_map(w2: &DistWinding, w3: &DistWinding, common: &str) -> Vec<String> {
    let mut hots: Vec<String> = Vec::new();
    for term in w2.terminal_map.iter().chain(&w3.terminal_map) {
        if term != common && !hots.contains(term) {
            hots.push(term.clone());
        }
    }
    let first = hots.first().cloned().unwrap_or_default();
    let second = hots.get(1).cloned().unwrap_or_default();
    vec![first, common.to_string(), second]
}

fn center_tap_star_percentages(xsc_pct: &[f64]) -> (f64, f64) {
    let xhl = xsc_pct.first().copied().unwrap_or(0.0);
    let xht = xsc_pct.get(1).copied().unwrap_or(xhl);
    let xlt = xsc_pct.get(2).copied().unwrap_or(0.0);
    ((xhl + xht - xlt) / 2.0, (xhl + xlt - xht) / 2.0)
}

fn winding_base(w: &DistWinding) -> Option<f64> {
    base_impedance(w.v_ref, w.s_rating)
}

/// Base impedance `v^2 / s` in ohms, or None when the rating gives the
/// percent quantities no base. Dividing by a rating that is not positive
/// yields an infinity, and `num` then emits that infinity as a zero: a
/// zero-resistance and, worse, a zero-reactance transformer reads as a short
/// circuit. The schema leaves every series impedance field optional, so the
/// caller drops the field instead, and an absent field reads as unknown.
fn base_impedance(v_ref: f64, s: f64) -> Option<f64> {
    powerio_core::electrical::calc_impedance_base(v_ref, s)
}

/// The `delta_roll` of a DELTA winding: the one delta orientation
/// ([`crate::transformer::calc_delta_direction`]), so a unit that states no
/// roll writes the orientation it has (`+1` for a BMOPF n-winding unit, as
/// BMOPFTools defaults it) and reads back unchanged. `None` for a WYE
/// winding or an orientation the model cannot state.
fn bmopf_delta_roll(t: &DistTransformer, idx: usize, w: &DistWinding) -> Option<i64> {
    if w.conn != DistWindingConn::Delta {
        return None;
    }
    crate::transformer::calc_delta_direction(t, idx)
        .ok()
        .map(i64::from)
}

/// The phase and neutral label lists, from the bus terminal names. The rule
/// is the one the schema prescribes for an absent `terminal_conventions`
/// block: an `n` or `N` label is neutral, every other label is a phase.
/// Add deterministic producer provenance without replacing source metadata:
/// the proposal commit, the SHA-256 of the exact schema bytes, and the
/// immutable permalink they were retrieved from (`schema_retrieval_url`;
/// `schema_upstream_url` is the same permalink, kept for readers of 0.11
/// output), beside the canonical identity `meta.$schema` carries.
fn proposal_provenance(meta: &mut Map<String, Value>) {
    let record = json!({
        "producer": "powerio", "producer_version": env!("CARGO_PKG_VERSION"),
        "schema_status": "proposal",
        "schema_commit": super::BMOPF_PROPOSAL_COMMIT,
        "schema_sha256": super::BMOPF_PROPOSAL_SHA256,
        "schema_id": super::BMOPF_SCHEMA_ID,
        "schema_retrieval_url": super::bmopf_proposal_url(),
        "schema_upstream_url": super::bmopf_proposal_url()
    });
    let provenance = meta.entry("provenance").or_insert_with(|| json!({}));
    let Some(provenance) = provenance.as_object_mut() else {
        return;
    };
    let mut index = 0;
    loop {
        let key = if index == 0 {
            "powerio_bmopf".to_owned()
        } else {
            format!("powerio_bmopf_{index}")
        };
        match provenance.get(&key) {
            Some(existing) if existing == &record => break,
            Some(_) => index += 1,
            None => {
                provenance.insert(key, record);
                break;
            }
        }
    }
}

/// Labels keep first-seen order and case-sensitive identity. Each label
/// takes the role the one terminal classification
/// ([`crate::model::DistBus::terminal_role`], over the network's terminal
/// conventions: the CIM wire convention for a network read from CIM or
/// MG-RAVENS) gives it: neutral when it is a
/// neutral on any bus, else earth when it is earth on any bus, else phase.
/// The `earth` list is written only when some label is earth.
fn authored_terminal_conventions(net: &MulticonductorNetwork) -> Option<Value> {
    use crate::model::TerminalRole;
    let named = |role: TerminalRole| -> BTreeSet<&String> {
        net.buses()
            .iter()
            .flat_map(|bus| {
                bus.terminals
                    .iter()
                    .filter(move |name| bus.terminal_role(name, net.terminal_conventions()) == role)
            })
            .collect()
    };
    let (neutral_names, earth_names) = (named(TerminalRole::Neutral), named(TerminalRole::Earth));
    let mut phase = Vec::new();
    let mut neutral = Vec::new();
    let mut earth = Vec::new();
    for bus in net.buses() {
        for term in &bus.terminals {
            let labels = if neutral_names.contains(term) {
                &mut neutral
            } else if earth_names.contains(term) {
                &mut earth
            } else {
                &mut phase
            };
            if !labels.contains(&term) {
                labels.push(term);
            }
        }
    }
    if phase.is_empty() && neutral.is_empty() && earth.is_empty() {
        return None;
    }
    let mut conventions = json!({"phase": phase, "neutral": neutral});
    if !earth.is_empty() {
        conventions["earth"] = json!(earth);
    }
    Some(conventions)
}

fn config_str(c: Configuration) -> &'static str {
    match c {
        Configuration::Wye => "WYE",
        Configuration::Delta => "DELTA",
        Configuration::SinglePhase => "SINGLE_PHASE",
    }
}

/// The schema's token for a limit stated per unit of its base: `PU`. The
/// model's `VA_FRACTION` names the same unit.
fn unit_token(token: Value) -> Value {
    if token == "VA_FRACTION" {
        json!("PU")
    } else {
        token
    }
}

/// Whether a breakpoint list never decreases.
fn non_decreasing(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite()) && values.windows(2).all(|w| w[0] <= w[1])
}

fn json_enum<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("enum serializes to a string")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DistLoadVoltageModel, IbrPrimeMover, IbrTopology};
    use crate::testkit::parse_bmopf_str;

    #[test]
    fn pmd_time_series_normalization_requires_neutral_options() {
        let source = json!({
            "values": [1.0, 0.5],
            "time": [0.0, 60.0],
            "source_id": "loadshape.ls1",
            "offset": 0.0,
            "replace": false
        });
        let (profile, metadata) = normalized_bmopf_time_series(&source).unwrap();
        assert_eq!(profile, json!({"values": [1.0, 0.5], "time": [0.0, 60.0]}));
        assert_eq!(
            metadata,
            Some(json!({
                "source_id": "loadshape.ls1",
                "offset": 0.0,
                "replace": false
            }))
        );

        assert!(
            normalized_bmopf_time_series(&json!({
                "values": [1.0],
                "offset": 0.25
            }))
            .is_none(),
            "a nonzero offset changes profile semantics"
        );
        assert!(
            normalized_bmopf_time_series(&json!({
                "values": [1.0],
                "replace": true
            }))
            .is_none(),
            "replace=true cannot be represented by a multiplicative profile"
        );

        assert!(
            normalized_bmopf_time_series(&json!({
                "source_id": "loadshape.ls1",
                "values": [1.0],
                "time": [0.0],
                "offset": 0.0
            }))
            .is_none(),
            "an omitted replace on a PMD loadshape inherits PMD's true default"
        );
        assert!(
            normalized_bmopf_time_series(&json!({
                "values": [1.0],
                "time": [0.0]
            }))
            .is_some(),
            "a native BMOPF profile without PMD-only options remains multiplicative"
        );
        assert!(
            normalized_bmopf_time_series_for_source(
                &json!({"values": [0.5, 1.0], "time": [0.0, 1.0]}),
                true,
            )
            .is_none(),
            "PMD defaults replace to true even when optional metadata is absent"
        );
        assert!(
            normalized_bmopf_time_series_for_source(
                &json!({"values": [0.5, 1.0], "time": [0.0, 1.0], "replace": false}),
                true,
            )
            .is_some(),
            "PMD profiles activate only with explicit replace=false"
        );
        assert!(
            normalized_bmopf_time_series_for_source(
                &json!({"values": [0.5, 1.0], "time": [0.0, 1.0], "replace": true}),
                true,
            )
            .is_none(),
            "PMD replace=true cannot be represented by BMOPF multiplicative profiles"
        );
        assert!(
            normalized_bmopf_time_series(&json!({"time": [0.0, 1.0]})).is_none(),
            "BMOPF requires the schema-mandated values property"
        );
        assert!(
            normalized_bmopf_time_series(&json!({
                "values": [1.0],
                "unrecognized": "field"
            }))
            .is_none(),
            "unknown profile properties must not leak into strict BMOPF JSON"
        );
    }

    #[test]
    fn pmd_time_axis_normalization_is_exact_and_rejects_overflow() {
        assert_eq!(
            normalize_bmopf_time_axis(&json!([0, 1, 24]), true),
            Some(json!([0, 3600, 86400]))
        );
        assert_eq!(
            normalize_bmopf_time_axis(&json!([0.5, 1.25]), true),
            Some(json!([1800.0, 4500.0]))
        );
        assert_eq!(
            normalize_bmopf_time_axis(&json!([0, 3600]), false),
            Some(json!([0, 3600]))
        );
        // Preserve exact integer seconds beyond f64's integer precision and
        // beyond i64::MAX when the converted result still fits in u64.
        let hours = 3_000_000_000_000_001_u64;
        assert_eq!(
            normalize_bmopf_time_axis(&json!([0, hours]), true),
            Some(json!([0, hours * 3_600]))
        );
        let native = json!([9_007_199_254_740_992_u64, 9_007_199_254_740_993_u64]);
        assert_eq!(normalize_bmopf_time_axis(&native, false), Some(native));
        let mixed = json!([9_007_199_254_740_992.0, 9_007_199_254_740_993_u64]);
        assert_eq!(normalize_bmopf_time_axis(&mixed, false), Some(mixed));
        assert_eq!(
            normalize_bmopf_time_axis(&json!([-1, 0, 1]), true),
            Some(json!([-3600, 0, 3600]))
        );
        assert!(normalize_bmopf_time_axis(&json!([i64::MIN]), true).is_none());
        assert!(normalize_bmopf_time_axis(&json!([1e308]), true).is_none());
        assert!(
            normalize_bmopf_time_axis(&json!([u64::MAX]), true).is_none(),
            "overflowing hour-to-second conversion must remain source-only"
        );
        assert!(
            normalize_bmopf_time_axis(&json!(["2026-01-01T00:00:00Z"]), true).is_none(),
            "timestamp axes have no numeric BMOPF representation"
        );
    }

    #[test]
    fn pmd_time_axes_are_normalized_to_bmopf_numeric_seconds() {
        let numeric = json!({
            "values": [0.5, 1.0],
            "time": [0.0, 1.0],
            "replace": false
        });
        let normalized = normalized_bmopf_time_series_for_source(&numeric, true).unwrap();
        assert_eq!(normalized.0["time"], json!([0.0, 3600.0]));

        let timestamps = json!({
            "values": [0.5, 1.0],
            "time": ["2026-01-01T00:00:00Z"],
            "replace": false
        });
        assert!(
            normalized_bmopf_time_series_for_source(&timestamps, true).is_none(),
            "string PMD axes must remain source-only"
        );
        assert!(
            normalized_bmopf_time_series(&timestamps).is_none(),
            "BMOPF time axes must be numeric for non-PMD sources too"
        );
    }

    #[test]
    fn profile_step_comparison_keeps_exact_integer_identity() {
        for (left, right) in [
            (json!(0), json!(0.0)),
            (json!(3600), json!(3600.0)),
            (
                json!(9_007_199_254_740_992_u64),
                json!(9_007_199_254_740_992.0),
            ),
            (json!(i64::MIN), json!(i64::MIN as f64)),
        ] {
            assert!(same_time_step(&left, &right), "{left} != {right}");
            assert!(same_time_step(&right, &left), "{right} != {left}");
        }
        for (left, right) in [
            (json!(0), json!(0.5)),
            (
                json!(9_007_199_254_740_992_u64),
                json!(9_007_199_254_740_993_u64),
            ),
            (
                json!(9_007_199_254_740_993_u64),
                json!(9_007_199_254_740_992.0),
            ),
            (json!(i64::MAX), json!(i64::MAX as f64)),
            (json!(u64::MAX), json!(u64::MAX as f64)),
        ] {
            assert!(!same_time_step(&left, &right), "{left} == {right}");
            assert!(!same_time_step(&right, &left), "{right} == {left}");
        }
    }

    /// A dropped field's diagnostic code must never claim the field was
    /// kept, and a kept-under-extras diagnostic must never claim the field
    /// was dropped. Exercises the writer's own field-dropped and
    /// retained-source-only call sites directly, since the two only differ
    /// by which paths trigger each one.
    #[test]
    fn dropped_and_retained_bmopf_diagnostics_do_not_contradict_their_own_message() {
        let mut w = Writer {
            warnings: crate::diagnostics::Diagnostics::new(),
            dropped_extras: BTreeMap::new(),
            time_series_profiles: BTreeMap::new(),
            geometry_embedded: false,
        };

        // A non-object control_profile extra and an ibr extra outside the
        // allowed set both take the field-dropped path.
        let mut profile = DistControlProfile::new("cp1");
        profile.extras.insert("weird".into(), json!(42));
        w.control_profile(&profile);

        let mut ibr = DistIbr::new(
            "pv1",
            "b1",
            vec!["1".into(), "2".into(), "3".into()],
            IbrTopology::ThreeLeg,
            IbrPrimeMover::Pv,
            vec![1.0, 1.0, 1.0],
        );
        ibr.extras.insert("not_a_schema_field".into(), json!(1));
        w.ibr(&ibr);

        // A time series profile BMOPF cannot represent takes the
        // retained-under-extras path.
        let mut extras = Map::new();
        w.normalize_time_series_for_emit("ts1", json!({"values": [1.0]}), &mut extras);

        let records = w.warnings.records();
        let dropped: Vec<_> = records
            .iter()
            .filter(|d| d.code() == "EMIT.BMOPF.FIELD_DROPPED")
            .collect();
        let retained: Vec<_> = records
            .iter()
            .filter(|d| d.code() == "EMIT.BMOPF.RETAINED_SOURCE_ONLY")
            .collect();
        assert!(!dropped.is_empty(), "{records:?}");
        assert!(!retained.is_empty(), "{records:?}");
        for d in dropped {
            assert!(
                !d.message().contains("kept under extras"),
                "FIELD_DROPPED message claims the field was kept: {}",
                d.message()
            );
        }
        for d in retained {
            assert!(
                !d.message().contains("dropped"),
                "RETAINED_SOURCE_ONLY message claims the field was dropped: {}",
                d.message()
            );
        }
    }

    #[test]
    fn load_voltage_models_round_trip_through_bmopf() {
        let text = r#"{
            "bus": {
                "b1": {"terminal_names": ["1", "2", "3", "4"], "perfectly_grounded_terminals": ["4"]}
            },
            "voltage_source": {
                "source": {
                    "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                    "v_magnitude": [7200.0, 7200.0, 7200.0, 0.0],
                    "v_angle": [0.0, -120.0, 120.0, 0.0]
                }
            },
            "load": {
                "zip": {
                    "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                    "configuration": "WYE", "p_nom": [1.0, 2.0, 3.0], "q_nom": [0.1, 0.2, 0.3],
                    "model": "zip", "v_nom": [7200.0, 7200.0, 7200.0],
                    "alpha_z": [0.2, 0.2, 0.2], "alpha_i": [0.3, 0.3, 0.3], "alpha_p": [0.5, 0.5, 0.5],
                    "beta_z": [0.1, 0.1, 0.1], "beta_i": [0.4, 0.4, 0.4], "beta_p": [0.5, 0.5, 0.5]
                },
                "exp": {
                    "bus": "b1", "terminal_map": ["1", "2", "3", "4"],
                    "configuration": "WYE", "p_nom": [1.0, 1.0, 1.0], "q_nom": [0.0, 0.0, 0.0],
                    "model": "exponential", "v_nom": [7200.0, 7200.0, 7200.0],
                    "gamma_p": [1.2, 1.2, 1.2], "gamma_q": [2.1, 2.1, 2.1]
                }
            }
        }"#;
        let net = parse_bmopf_str(text).unwrap();
        let zip = net.loads().iter().find(|l| l.name == "zip").unwrap();
        let exp = net.loads().iter().find(|l| l.name == "exp").unwrap();
        assert!(matches!(
            &zip.voltage_model,
            DistLoadVoltageModel::Zip { alpha_z, .. } if alpha_z == &vec![0.2, 0.2, 0.2]
        ));
        assert!(matches!(
            &exp.voltage_model,
            DistLoadVoltageModel::Exponential { gamma_q, .. } if gamma_q == &vec![2.1, 2.1, 2.1]
        ));

        let out = emit_bmopf_json_text(&net);
        assert!(
            out.render_diagnostics().is_empty(),
            "{:?}",
            out.render_diagnostics()
        );
        let v: Value = serde_json::from_str(&out.text).unwrap();
        assert_eq!(
            v["load"]["zip"]["alpha_i"],
            serde_json::json!([0.3, 0.3, 0.3])
        );
        assert_eq!(
            v["load"]["exp"]["gamma_p"],
            serde_json::json!([1.2, 1.2, 1.2])
        );
    }

    /// A model built without the reader caps must not force quadratic
    /// allocation out of linear-size input.
    #[test]
    fn oversized_model_dimensions_are_clamped_not_expanded() {
        use crate::model::{
            DistLineCode, DistShunt, DistTransformer, DistWinding, DistWindingConn,
        };

        let mut net = crate::model::MulticonductorNetwork::default();
        // A linecode whose R rows imply a huge dimension while X is empty
        // would materialize dim x dim zeros for X.
        let mut lc = DistLineCode::new("big", Vec::new(), Vec::new());
        lc.r_series = vec![Vec::new(); 100_000];
        net.line_codes_mut().push(lc);
        // Same shape for a shunt's G/B pair.
        net.shunts_mut().push(DistShunt::new(
            "big",
            "b",
            Vec::new(),
            vec![Vec::new(); 100_000],
            Vec::new(),
        ));
        // A winding count beyond the cap would expand to ~n²/2 x_sc pairs.
        let winding = DistWinding::new("b", Vec::new(), DistWindingConn::Wye, 1.0, 1.0);
        net.transformers_mut().push(DistTransformer::new(
            "many",
            vec![winding; MAX_DIM + 6],
            Vec::new(),
            3,
        ));

        let out = emit_bmopf_json_text(&net);
        let v: Value = serde_json::from_str(&out.text).unwrap();
        let count_keys = |m: &Value, prefix: &str| {
            m.as_object()
                .unwrap()
                .keys()
                .filter(|k| k.starts_with(prefix))
                .count()
        };
        assert_eq!(
            count_keys(&v["linecode"]["big"], "X_series_"),
            MAX_DIM * MAX_DIM
        );
        assert_eq!(count_keys(&v["shunt"]["big"], "B_"), MAX_DIM * MAX_DIM);
        assert_eq!(
            v["transformer"]["n_winding"]["many"]["x_sc"]
                .as_object()
                .unwrap()
                .len(),
            MAX_DIM * (MAX_DIM - 1) / 2
        );
        assert!(
            out.render_diagnostics()
                .iter()
                .any(|w| w.contains("exceeds the supported maximum")),
            "{:?}",
            out.render_diagnostics()
        );
    }
}
